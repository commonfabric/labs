/** A single ordered row connection with request and event correlation. */

import {
  type Bytes,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  type Described,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  type FrameMessage,
  type RefusalMessage,
  type ResolvedMessage,
  type SubscribeMessage,
} from "@commonfabric/row-client/protocol";

import type { RowDriver } from "../../row-client/src/driver/mod.ts";

type Code =
  | "ENOENT"
  | "ENODATA"
  | "EAGAIN"
  | "EACCES"
  | "EINVAL"
  | "EIO"
  | "EROFS"
  | "ENOTDIR"
  | "EISDIR"
  | "EFBIG";

/** POSIX failure with the corresponding wire outcome when one arrived. */
export class MountError extends Error {
  readonly #code: Code;
  readonly #outcome?: EventOutcome;
  constructor(code: Code, outcome?: EventOutcome) {
    super(code);
    this.#code = code;
    this.#outcome = outcome;
  }
  /** Symbolic errno, independent of the host's numbering. */
  get code() {
    return this.#code;
  }
  /** The server's disposition or admission response. */
  get outcome() {
    return this.#outcome;
  }
}

/** One authenticated protocol peer. The binding includes the principal and read scope. */
export interface RowPeer {
  readonly binding: string;
  readonly bootstrap?: { spaceId: string; root: RowDriver["root"] };
  send(bytes: Bytes): void;
  listen(deliver: (bytes: Bytes) => void, close: () => void): void;
  close(): void;
}

type Reply = ResolvedMessage | Described | FirstMessage;
type Delivery = FirstMessage | FrameMessage | RefusalMessage;
type Awaiting<T> = PromiseWithResolvers<T>;

/** Multiplexes C.6 and address replies on the same socket as event outcomes. */
export class MountSession implements Pick<RowDriver, "invoke"> {
  readonly #peer: RowPeer;
  readonly #requests = new Map<number, Awaiting<Reply>>();
  readonly #events = new Map<string, Awaiting<EventOutcome>>();
  readonly #streams = new Map<number, (message: Delivery) => void>();
  readonly #lost: () => void;
  #id = 0;
  #seq = 0n;
  #error?: MountError;

  constructor(peer: RowPeer, lost: () => void) {
    this.#peer = peer;
    this.#lost = lost;
    peer.listen((bytes) => {
      try {
        this.#receive(bytes);
      } catch {
        this.close(new MountError("EIO"));
      }
    }, () => this.close());
  }

  /** Only transport loss permits an automatic reconnect. */
  get disconnected() {
    return this.#error?.code === "EAGAIN";
  }

  /** Fences all cached views as soon as the session ends. */
  check() {
    if (this.#error) throw this.#error;
  }

  /** Returns a canonical designation, preserving the distinction between absence and outage. */
  async resolve(address: string) {
    const requestId = ++this.#id;
    const reply = await this.#request(
      requestId,
      encodeResolution({ kind: "resolve", requestId, address }),
    );
    if (reply.kind !== "resolved") throw new MountError("EIO");
    if (reply.result.kind === "unavailable") throw new MountError("EAGAIN");
    if (reply.result.kind === "notFound") throw new MountError("ENOENT");
    return reply.result;
  }

  /** Reads only the interface released for this instance. */
  async describe(space: string, instance: string) {
    const requestId = ++this.#id;
    const reply = await this.#request(
      requestId,
      encodeDescription({ kind: "describe", requestId, space, instance }),
    );
    if (reply.kind !== "described") throw new MountError("EIO");
    return reply;
  }

  /** Installs the consumer before sending so a delta can follow the baseline immediately. */
  async subscribe(
    target: Pick<SubscribeMessage, "space" | "instance" | "view">,
    receive: (message: Delivery, id: number) => void,
    count = 65536,
  ) {
    const id = ++this.#id;
    this.#streams.set(id, (m) => receive(m, id));
    try {
      const reply = await this.#request(
        id,
        encodeMessage({
          kind: "subscribe",
          requestId: id,
          subId: id,
          ...target,
          parameters: new Uint8Array(),
          window: { count, cursor: new Uint8Array() },
          heldPlanHashes: [],
          includeChanges: false,
        }),
      );
      if (reply.kind !== "first" || reply.subId !== id) {
        throw new MountError("EIO");
      }
      return id;
    } catch (error) {
      this.#streams.delete(id);
      throw error;
    }
  }

  /** Waits for the matching outcome even when unrelated frames arrive. */
  async invoke(event: EventMessage) {
    this.check();
    const id = event.clientEventId;
    if (this.#events.has(id)) throw new MountError("EAGAIN");
    const pending = Promise.withResolvers<EventOutcome>();
    this.#events.set(id, pending);
    try {
      this.#send(encodeMessage(event));
      return await pending.promise;
    } finally {
      this.#events.delete(id);
    }
  }

  /** Releases the connection and every pending wait. */
  close(error = new MountError("EAGAIN")) {
    if (this.#error) return;
    this.#error = error;
    for (const pending of this.#requests.values()) pending.reject(error);
    for (const pending of this.#events.values()) pending.reject(error);
    this.#streams.clear();
    this.#lost();
    this.#peer.close();
  }

  async #request(id: number, bytes: Bytes) {
    this.check();
    const pending = Promise.withResolvers<Reply>();
    this.#requests.set(id, pending);
    try {
      this.#send(bytes);
      return await pending.promise;
    } finally {
      this.#requests.delete(id);
    }
  }

  #send(bytes: Bytes) {
    try {
      this.#peer.send(bytes);
    } catch {
      this.close();
    }
  }

  #receive(bytes: Bytes) {
    if (this.#error) return;
    const m = bytes[5] === 21
      ? decodeResolution(bytes)
      : bytes[5] === 23
      ? decodeDescription(bytes)
      : decodeServerMessage(bytes);
    if (m.kind === "unknown") return;
    if (!("seq" in m) || m.seq !== ++this.#seq) {
      throw new Error("Out of order row message");
    }
    switch (m.kind) {
      case "first":
      case "refusal": {
        const stream = this.#streams.get(m.subId);
        if (m.kind === "refusal") {
          const error = new MountError(
            m.reason === "busy" ? "EAGAIN" : "EACCES",
          );
          this.#requests.get(m.requestId)?.reject(error);
          this.#streams.delete(m.subId);
          stream?.(m);
          return;
        }
        if (
          m.requestId !== m.subId &&
          (this.#requests.has(m.requestId) || this.#requests.has(m.subId))
        ) {
          throw new MountError("EIO");
        }
        stream?.(m);
        this.#requests.get(m.requestId)?.resolve(m);
        return;
      }
      case "described":
      case "resolved":
        this.#requests.get(m.requestId)?.resolve(m);
        return;
      case "frame":
        for (const d of m.deltas) this.#streams.get(d.subId)?.(m);
        for (const result of m.outcomes) {
          this.#events.get(result.clientEventId)?.resolve(result);
        }
    }
  }
}
