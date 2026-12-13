/** A signed row session for driving a live server without prediction. */

import {
  authenticateSocket,
  discontinuity,
  sessionSocket,
} from "../host/transport.ts";
import type { SigningKey } from "../identity/mod.ts";
import {
  type Bytes,
  decodeServerMessage,
  decodeSettled,
  encodeMessage,
  encodeOutcomeQuery,
  type EventMessage,
  type KnownClientMessage,
  type KnownServerMessage,
  type LockMode,
  type OutcomeQuery,
  outcomeQuery,
  type Positions,
  SETTLED,
  type Settled,
  type SourceBundle,
  type SubscribeMessage,
  type ViewWindow,
} from "../protocol/mod.ts";

interface Root {
  instanceId: string;
  planHash: string;
  rootViewId: number;
}

/** Deliveries recorded in the authenticated session transcript. */
type Delivery = KnownServerMessage | Settled;

const digest = /^[a-f0-9]{64}$/;

/** Resolves a configured plan to the instance minted for this space. */
async function bootstrap(base: string, token: string, planHash?: string) {
  const response = await fetch(base + "/api/bootstrap", {
    headers: { Authorization: "Bearer " + token },
  });
  if (!response.ok) throw new Error("Bootstrap failed with " + response.status);
  const { spaceId, instances }: { spaceId: string; instances: Root[] } =
    await response.json();
  const root = planHash === undefined
    ? instances[0]
    : instances.find((item) => item.planHash === planHash);
  if (
    !root || !digest.test(spaceId) || !digest.test(root.planHash) ||
    !digest.test(root.instanceId) || !Number.isInteger(root.rootViewId)
  ) {
    throw new Error("Missing or invalid bootstrap root");
  }
  return { spaceId, root };
}

/** One connection, one selected root, and a transcript in CLIENT-14 order. */
export class RowDriver {
  readonly #socket: WebSocket;
  readonly #space: string;
  readonly #root: Root;
  readonly #messages: Delivery[] = [];
  readonly #closed = Promise.withResolvers<void>();
  #changed = Promise.withResolvers<void>();
  #failure?: Error;
  #request = 0;

  private constructor(socket: WebSocket, space: string, root: Root) {
    this.#socket = socket;
    this.#space = space;
    this.#root = root;
    socket.onclose = () => {
      this.#failure ??= new Error("Row session closed");
      this.#changed.resolve();
      this.#closed.resolve();
    };
    socket.onmessage = ({ data }) => {
      try {
        if (!(data instanceof ArrayBuffer)) {
          throw new Error("Expected binary reply");
        }
        const bytes = new Uint8Array(data);
        const message = bytes[5] === SETTLED
          ? decodeSettled(bytes)
          : decodeServerMessage(bytes);
        if (message.kind === "unknown") return;
        if (message.seq !== BigInt(this.#messages.length + 1)) {
          throw new Error("Unexpected session sequence " + message.seq);
        }
        this.#messages.push(message);
        this.#changed.resolve();
        this.#changed = Promise.withResolvers<void>();
      } catch (error) {
        this.#failure = new Error("Invalid row delivery", { cause: error });
        this.#changed.resolve();
        socket.close();
      }
    };
  }

  //
  // Instance members
  //

  /** The selected root and the executable currently installed there. */
  get root(): Readonly<Root> {
    return this.#root;
  }

  /** All known deliveries, including streams and unrelated deltas. */
  get messages(): readonly Delivery[] {
    return this.#messages;
  }

  /** Subscribes from a baseline or resumes using retained positions. */
  async subscribe(subId: number, positions?: Positions, options: Partial<
    Pick<
      SubscribeMessage,
      "view" | "window" | "parameters" | "includeChanges" | "heldPlanHashes"
    >
  > = {}) {
    const request: SubscribeMessage = {
      kind: "subscribe",
      subId,
      requestId: ++this.#request,
      space: this.#space,
      instance: this.root.instanceId,
      view: this.root.rootViewId,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 50 },
      heldPlanHashes: positions ? [this.root.planHash] : [],
      includeChanges: false,
      positions,
      ...options,
    };
    const reply = await this.#view(request);
    const next = reply.kind === "first"
      ? reply.positions
      : reply.kind === "frame"
      ? reply.deltas.find((d) => d.subId === subId)?.positions
      : undefined;
    const reason = next && discontinuity(positions, next);
    if (reason) {
      if (reason === "regression") {
        console.error("Server position regressed within one generation");
      }
      return this.#view({
        ...request,
        requestId: ++this.#request,
        positions: undefined,
        heldPlanHashes: [],
      });
    }
    return reply;
  }

  /** Moves a window and waits for the corresponding delivery. */
  window(subId: number, window: ViewWindow) {
    return this.#view({
      kind: "window",
      subId,
      requestId: ++this.#request,
      window,
    });
  }

  /** Releases a subscription without waiting for an acknowledgment. */
  unsubscribe(subId: number) {
    this.#send({ kind: "unsubscribe", subId });
  }

  /** Builds a retryable invocation with a fixed creation time and event ID. */
  event(
    handler: number,
    args: Bytes,
    clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex(),
  ): EventMessage {
    return {
      kind: "event",
      clientEventId,
      space: this.#space,
      instance: this.root.instanceId,
      planHash: this.root.planHash,
      handler,
      createdAtMs: Date.now(),
      arguments: args,
      sessionValues: new Uint8Array(),
      dependencies: [],
    };
  }

  /** Returns the full receipt or admission response for this event. */
  invoke(event: EventMessage) {
    return this.#exchange(
      event,
      (message) =>
        message.kind === "frame"
          ? message.outcomes.find((item) =>
            item.clientEventId === event.clientEventId
          )
          : undefined,
    );
  }

  /** Looks up an invocation on any session of its principal. */
  async queryOutcome(event: EventMessage) {
    const requestId = ++this.#request;
    const query = await outcomeQuery(requestId, event);
    return this.#exchange(
      query,
      (message) => {
        if (
          message.kind === "refusal" && message.requestId === requestId &&
          message.reason === "refused" && message.code === "not-found"
        ) {
          return { kind: "rejected", reason: { class: "not-found" } } as const;
        }
        if (message.kind !== "settled" || message.requestId !== requestId) {
          return;
        }
        if (
          message.state.kind === "found" &&
          message.state.outcome.clientEventId !== query.clientEventId
        ) {
          throw new Error("Mismatched outcome identifier");
        }
        if (message.state.kind !== "found") return message.state;
        return {
          kind: "found",
          outcome: {
            ...message.state.outcome,
            clientEventId: event.clientEventId,
          },
        } as const;
      },
    );
  }

  /** Compiles and installs a source bundle. */
  save(bundle: SourceBundle, lockMode: LockMode, expectedPlanHash?: string) {
    const requestId = ++this.#request;
    return this.#exchange(
      {
        kind: "save",
        requestId,
        space: this.#space,
        bundle,
        lockMode,
        expectedPlanHash,
      },
      (message) =>
        message.kind === "saved" && message.requestId === requestId
          ? message
          : undefined,
    );
  }

  /** Requests source for a delivered plan. */
  source(planHash = this.root.planHash) {
    const requestId = ++this.#request;
    return this.#exchange(
      {
        kind: "source",
        requestId,
        space: this.#space,
        planHash,
      },
      (message) =>
        message.kind === "bundle" && message.requestId === requestId
          ? message
          : undefined,
    );
  }

  /** Waits for the next delivery, including unsolicited frames and streams. */
  async receive(index = this.#messages.length): Promise<Delivery> {
    if (!Number.isSafeInteger(index) || index < 0) {
      throw new RangeError("Invalid transcript index");
    }
    while (index >= this.#messages.length) {
      if (this.#failure) throw this.#failure;
      await this.#changed.promise;
    }
    return this.#messages[index];
  }

  /** Waits for the socket to finish closing. */
  close() {
    this.#socket.close();
    return this.#closed.promise;
  }

  #send(request: KnownClientMessage | OutcomeQuery) {
    if (this.#failure) throw this.#failure;
    if (this.#socket.readyState !== WebSocket.OPEN) {
      throw new Error("Row session closed");
    }
    this.#socket.send(
      request.kind === "outcome"
        ? encodeOutcomeQuery(request)
        : encodeMessage(request),
    );
  }

  /** Matches window and resume deltas by both subscription and request. */
  #view(
    request: Extract<KnownClientMessage, { kind: "subscribe" | "window" }>,
  ) {
    const matches = (item: { subId: number; requestId?: number }) =>
      item.subId === request.subId && item.requestId === request.requestId;
    return this.#exchange(request, (message) => {
      if (message.kind === "frame" && message.deltas.some(matches)) {
        return message;
      }
      if (
        (message.kind === "first" || message.kind === "refusal") &&
        matches(message)
      ) return message;
    });
  }

  /** Each caller scans only deliveries received after its own send. */
  async #exchange<T>(
    request: KnownClientMessage | OutcomeQuery,
    select: (message: Delivery) => T | undefined,
  ): Promise<T> {
    let index = this.#messages.length;
    this.#send(request);
    while (true) {
      const match = select(await this.receive(index++));
      if (match !== undefined) return match;
    }
  }

  //
  // Static members
  //

  /** Opens a space URL and signs the challenge for the pinned server DID. */
  static async connect(
    url: string,
    key: SigningKey,
    server: string,
    planHash?: string,
  ) {
    const base = url.replace(/\/$/, "");
    const socket = await sessionSocket(base, server);
    try {
      const welcome = await authenticateSocket(socket, {
        key,
        identity: server,
      });
      const { spaceId, root } = await bootstrap(
        base,
        welcome.token.toHex(),
        planHash,
      );
      if (socket.readyState !== WebSocket.OPEN) {
        throw new Error("Row session closed during bootstrap");
      }
      return new RowDriver(socket, spaceId, root);
    } catch (error) {
      socket.close();
      throw error;
    }
  }
}
