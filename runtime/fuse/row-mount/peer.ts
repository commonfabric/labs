/** A single ordered row connection with request and event correlation. */

import {
  type Bytes,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  decodeSettled,
  type Described,
  encodeDescription,
  encodeMessage,
  encodeOutcomeQuery,
  encodeResolution,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  type FrameMessage,
  outcomeQuery,
  type RefusalMessage,
  type ResolvedMessage,
  type SavePattern,
  type SavePatternResult,
  SETTLED,
  type Settled,
  type SourceReply,
  type SubscribeMessage,
} from "@commonfabric/client/protocol";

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
  | "EFBIG"
  | "ENOTSUP";

/**
 * POSIX failure with the corresponding wire outcome when one arrived. Its
 * message is the reason the server gave, or the code when there is none.
 */
export class MountError extends Error {
  readonly #code: Code;
  readonly #outcome?: EventOutcome;
  readonly #retryAt: number;

  /** `retryAt` is the time before which no new session may be opened. */
  constructor(
    code: Code,
    outcome?: EventOutcome,
    reason: string = code,
    retryAt = 0,
  ) {
    super(reason);
    this.#code = code;
    this.#outcome = outcome;
    this.#retryAt = retryAt;
  }
  /** Symbolic errno, independent of the host's numbering. */
  get code() {
    return this.#code;
  }
  /** The server's disposition or admission response. */
  get outcome() {
    return this.#outcome;
  }
  /** When a new session may be opened, in milliseconds since the epoch. */
  get retryAt() {
    return this.#retryAt;
  }
}

/** A subscription ended with a reason from the server. */
export class ViewRefused extends MountError {}

/** Maps a subscription failure to the error of the affected path. */
export function viewError(message: RefusalMessage) {
  if (message.reason === "busy") return new ViewRefused("EAGAIN");
  switch (message.code) {
    case "not-found":
    case "no-view":
      return new ViewRefused("ENOENT");
    case "unavailable":
    case "budget":
      return new ViewRefused("EAGAIN");
    case "not-supported":
      return new ViewRefused("ENOTSUP");
    default:
      return new ViewRefused("EACCES");
  }
}

/** One authenticated protocol peer. The binding includes the principal and read scope. */
export interface RowPeer {
  readonly binding: string;
  readonly bootstrap?: {
    spaceId: string;
    root: { instanceId: string; rootViewId: number };
  };
  /** Signs logical writes at the authenticated socket boundary. */
  sign?(
    request: EventMessage | SavePattern,
    signal: AbortSignal,
  ): Promise<Bytes>;

  send(bytes: Bytes): void;
  /** `close` receives the reason when the server gave one. */
  listen(
    deliver: (bytes: Bytes) => void,
    close: (error?: MountError) => void,
    consumed?: (seq: bigint) => void,
  ): void;
  close(): void;
}

type Reply =
  | ResolvedMessage
  | Described
  | FirstMessage
  | Settled
  | SourceReply
  | SavePatternResult;
type Delivery = FirstMessage | FrameMessage | RefusalMessage;
type Awaiting<T> = PromiseWithResolvers<T>;

/** Multiplexes C.6 and address replies on the same socket as event outcomes. */
export class MountSession {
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
    peer.listen(
      (bytes) => {
        try {
          this.#receive(bytes);
        } catch {
          this.close(new MountError("EIO"));
        }
      },
      (error) => this.close(error),
      (seq) => {
        if (seq !== ++this.#seq) this.close(new MountError("EIO"));
      },
    );
  }

  /**
   * Whether the session ended in a way that a new one can repair: a lost
   * connection, or an end for which the server lets a client connect again.
   */
  get disconnected() {
    return this.#error?.code === "EAGAIN";
  }

  /** Whether the server stated a time to wait that has not passed yet. */
  get early() {
    return this.#error !== undefined && Date.now() < this.#error.retryAt;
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
    cursor: Bytes = new Uint8Array(),
    parameters: Bytes = new Uint8Array(),
    once = false,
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
          parameters,
          once,
          window: { count, cursor },
          heldPlanHashes: [],
          includeChanges: false,
        }),
      );
      if (reply.kind !== "first" || reply.subId !== id) {
        throw new MountError("EIO");
      }
      if (once) this.#streams.delete(id);
      return id;
    } catch (error) {
      this.#streams.delete(id);
      throw error;
    }
  }

  /** Drops a window whose continuation is no longer current. */
  unsubscribe(subId: number) {
    if (this.#streams.delete(subId)) {
      this.#send(encodeMessage({ kind: "unsubscribe", subId }));
    }
  }

  /** Reads an exact bundle and the revision used for the replacement guard. */
  async source(space: string, planHash: string) {
    const requestId = ++this.#id;
    const reply = await this.#request(
      requestId,
      encodeMessage({ kind: "source", space, planHash, requestId }),
    );
    if (reply.kind !== "bundle" || reply.result.planHash !== planHash) {
      throw new MountError("EIO");
    }
    if (reply.result.kind !== "found") {
      throw new MountError(
        reply.result.kind === "refused" ? "EACCES" : "ENOENT",
      );
    }
    return { bundle: reply.result, revision: reply.revision };
  }

  /** Reuses the save identity across sessions and only refreshes request correlation. */
  async save(input: SavePattern) {
    const requestId = ++this.#id;
    const request = { ...input, requestId };
    const result = await this.#exchange(this.#requests, requestId, request);
    if (
      result.kind !== "saved" ||
      result.clientEventId !== undefined &&
        result.clientEventId !== input.clientEventId
    ) throw new MountError("EIO");
    return result;
  }

  /** Checks a journaled invocation without resubmitting its arguments. */
  async outcome(event: EventMessage) {
    const query = await outcomeQuery(++this.#id, event);
    const reply = await this.#request(
      query.requestId,
      encodeOutcomeQuery(query),
    );
    if (
      reply.kind !== "settled" ||
      reply.state.kind === "found" &&
        reply.state.outcome.clientEventId !== query.clientEventId
    ) throw new MountError("EIO");
    return reply.state;
  }

  /** Waits for the matching outcome even when unrelated frames arrive. */
  async invoke(event: EventMessage) {
    return await this.#exchange(this.#events, event.clientEventId, event);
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

  /** Records why the session that was to replace this one was not opened. */
  refuse(error: MountError) {
    if (this.disconnected) this.#error = error;
  }

  #request(id: number, bytes: Bytes) {
    return this.#exchange(this.#requests, id, bytes);
  }

  /** One deadline covers signing, transmission and the correlated reply. */
  async #exchange<K, T>(
    waits: Map<K, Awaiting<T>>,
    id: K,
    request: Bytes | EventMessage | SavePattern,
  ) {
    this.check();
    if (waits.has(id)) throw new MountError("EAGAIN");
    const pending = Promise.withResolvers<T>();
    waits.set(id, pending);
    const signing = new AbortController();
    const timeout = setTimeout(() => {
      const error = new MountError("EAGAIN");
      pending.reject(error);
      signing.abort(error);
    }, 30000);
    try {
      if (request instanceof Uint8Array) {
        this.#send(request);
      } else if (
        !this.#peer.sign || (request.kind === "save" && request.check)
      ) {
        this.#send(encodeMessage(request));
      } else {
        this.#peer.sign(request, signing.signal).then(
          (bytes) => {
            if (!signing.signal.aborted && !this.#error) this.#send(bytes);
          },
          (error) =>
            pending.reject(
              error instanceof MountError ? error : new MountError("EIO"),
            ),
        );
      }
      return await pending.promise;
    } finally {
      clearTimeout(timeout);
      signing.abort(this.#error);
      waits.delete(id);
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
    const m = bytes[5] === SETTLED
      ? decodeSettled(bytes)
      : bytes[5] === 21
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
          this.#requests.get(m.requestId)?.reject(viewError(m));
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
      case "settled":
      case "bundle":
      case "saved":
      case "described":
      case "resolved":
        this.#requests.get(m.requestId)?.resolve(m);
        return;
      case "frame":
        for (const r of m.refusals ?? []) {
          this.#streams.get(r.subId)?.({
            ...r,
            kind: "refusal",
            seq: m.seq,
            reason: "refused",
          });
          this.#streams.delete(r.subId);
        }
        for (const d of m.deltas) this.#streams.get(d.subId)?.(m);
        for (const result of m.outcomes) {
          this.#events.get(result.clientEventId)?.resolve(result);
        }
    }
  }
}
