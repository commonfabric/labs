/** One authenticated engine transcript shared by directory reads and mounted views. */

import {
  bindBootstrapKey,
  onSigningLookup,
  sendInOrder,
} from "../host/transport.ts";
import { signingQueue } from "../host/signing-queue.ts";
import {
  type Bytes,
  type Described,
  type Designation,
  encodeMessage,
  type EventOutcome,
  type FirstMessage,
  type FrameMessage,
  interfaceExport,
  type SubscribeMessage,
  viewRefusalMessage,
} from "../protocol/mod.ts";
import { replaceField } from "../protocol/binary.ts";
import { type Delivery, RowDisconnected } from "./connection.ts";

// A busy receipt waits for the worker just like a terminal one. Once the
// worker acknowledges it, the journal owns the delay until the next send.
type Attempt = "sent" | "retry" | EventOutcome;

// Directory panels use low fixed subscriptions and numbers near i32::MAX.
// One-shot reads count down from u32::MAX. Mounts and parts have disjoint
// ranges in between and never recycle a number on this lease.
const firstMount = 0x10000;
const lastMount = 0x3fff_ffff;
const lastPart = 0x5fff_ffff;

/** Preserve the journal result if the worker cannot consume the rejection. */
function rejection(
  message: Extract<Delivery, { kind: "interaction-failure" }>,
): EventOutcome {
  return {
    clientEventId: message.clientEventId.toHex(),
    kind: "rejected",
    reason: {
      class: message.reason === "stale-render" || message.reason === "unknown"
        ? message.reason
        : "invalid",
    },
  };
}

interface OpeningView {
  address?: string;
  target?: { space: string; instance: string; designation: Designation };
  describing?: boolean;
  ui?: number;
  view: EngineView;
  screen: Promise<FirstMessage>;
  callbacks: { settle?: (outcome: EventOutcome) => void };
}

/** The plans that the `open` of a session named. */
export interface NamedPlans {
  /** Returns the table with the bytes of each plan that it only names. */
  fill(table: Bytes): Bytes;

  /**
   * Called when the server refuses a mounted view, except for a bound. Without
   * `space`, the view is one that moved here from an earlier session.
   */
  refused(space?: string): void;
}

/** Whether the person may not read the view, or it is not there to read. */
function withdraws(message: Delivery) {
  return message.kind === "refusal" && message.reason === "refused" &&
    message.code !== "budget";
}

/** Routes the ordered wire stream before a view or directory consumes it. */
export class EngineSession {
  readonly #socket: WebSocket;
  readonly #kept?: NamedPlans;
  readonly #views = new Map<number, EngineView>();
  readonly #detached = new Map<string, (outcome: EventOutcome) => void>();
  #subscription = firstMount;
  #seq = 0n;
  #request = 0;
  #opening?: OpeningView;

  /** Constructs an instance on a socket whose `open` named the kept plans. */
  constructor(socket: WebSocket, kept?: NamedPlans) {
    this.#socket = socket;
    this.#kept = kept;
    onSigningLookup(socket, (seq) => this.#advance(seq));
    socket.addEventListener("close", () => {
      for (const view of this.#views.values()) view.close();
      this.#detached.clear();
    }, { once: true });
  }

  /** Reserve the three requests in Open before any Home work can use this lease. */
  prepareFirstView(address: string) {
    if (this.#request || this.#subscription !== firstMount) {
      throw new Error("Engine session already in use");
    }
    this.#request = 3;
    const callbacks: OpeningView["callbacks"] = {};
    const view = this.mount(
      undefined,
      (outcome) => callbacks.settle?.(outcome),
    );
    const screen = view.expectFirst(3);
    // Enrollment can still be persisting the device when a refusal arrives.
    screen.catch(() => {});
    this.#opening = { address, view, screen, callbacks };
  }

  /** Home can start recording a new grant as soon as the baseline arrives. */
  get firstScreen() {
    return this.#opening?.screen;
  }

  /** Claim the directory replies only for the navigation that requested them. */
  resolveFirst(address: string) {
    const opening = this.#opening;
    if (!opening || opening.address !== address) return false;
    opening.address = undefined;
    return true;
  }

  /** A missing address has no pending description or subscription. */
  resolvedFirst(target?: OpeningView["target"]) {
    if (!this.#opening) return;
    if (target) this.#opening.target = target;
    else this.abandonFirst();
  }

  /** Only the first description of the resolved instance was sent by Open. */
  describeFirst(space: string, instance: string) {
    const opening = this.#opening;
    if (!opening || opening.describing) return false;
    const target = opening.target;
    if (!target || target.space !== space || target.instance !== instance) {
      return false;
    }
    opening.describing = true;
    return true;
  }

  /** Limit adoption to the UI advertised by this description. */
  describedFirst(reply: Described) {
    const opening = this.#opening;
    if (!opening?.target) return;
    const ui = interfaceExport(opening.target.designation, reply);
    if (!ui) return this.abandonFirst();
    opening.ui = ui.id;
    if (ui.origin) opening.target.instance = ui.origin.instance;
  }

  /** Release the reserved slot when address resolution cannot lead to a UI. */
  abandonFirst() {
    const opening = this.#opening;
    this.#opening = undefined;
    opening?.view.cancelOpening();
  }

  /** Adopt the buffered stream on the first main mount only. */
  takeFirst(
    sub: Omit<
      SubscribeMessage,
      "kind" | "requestId" | "heldPlanHashes" | "positions"
    >,
    settle: (outcome: EventOutcome) => void,
  ) {
    const opening = this.#opening;
    if (
      !opening || opening.ui !== sub.view ||
      opening.target?.space !== sub.space ||
      opening.target.instance !== sub.instance || sub.branch !== undefined ||
      sub.parameters.length || sub.window.cursor.length ||
      sub.window.count !== 65536
    ) return;
    this.#opening = undefined;
    opening.callbacks.settle = settle;
    opening.view.repeatWith({ ...sub, requestId: 3, heldPlanHashes: [] });
    return { view: opening.view, screen: opening.screen };
  }

  /** A renewed lease must advance the retained worker's last request. */
  continueAfter(previous: EngineSession) {
    this.#request = Math.max(this.#request, previous.#request);
  }

  /**
   * Allocates a fresh view, or restores the same view on a new lease. `unsettled`
   * are the events that the view sent on its earlier leases. Their outcomes go to
   * it together with the changes that belong to them.
   */
  mount(
    restore?: number,
    settleDetached?: (outcome: EventOutcome) => void,
    unsettled: Iterable<string> = [],
  ) {
    const id = restore ?? this.#subscription;
    if (id < this.#subscription || id > lastMount) {
      throw new Error("Invalid engine subscription");
    }
    this.#subscription = id + 1;
    const view = new EngineView(
      this.#socket,
      id,
      () => this.nextRequest(),
      () => {
        let count = 0;
        for (const view of this.#views.values()) count += view.subscriptions;
        return count < 256;
      },
      (attempts) => {
        this.#views.delete(id);
        if (!settleDetached) return;
        for (const [event, attempt] of attempts) {
          if (attempt === "sent") this.#detached.set(event, settleDetached);
          else if (attempt !== "retry") settleDetached(attempt);
        }
      },
      (outcome) => this.#settleDetached(outcome),
    );
    for (const event of unsettled) view.track(event);
    this.#views.set(id, view);
    return view;
  }

  /** Allocates across both projected reads and browser requests. */
  nextRequest() {
    return ++this.#request;
  }

  /** The one order of exported verbs and rendered gestures. */
  get signing() {
    return signingQueue(this.#socket);
  }

  /** Makes verified directory coordinates available to gestures in any view. */
  learn(space: string, key: Bytes) {
    bindBootstrapKey(this.#socket, { spaceId: space, spaceKey: key.toHex() });
  }

  /** Checks the wire sequence once. Only directory deliveries enter its history. */
  receive(message: Delivery, bytes: Bytes): Delivery | undefined {
    this.#advance(message.seq);
    if (message.kind === "first" && this.#kept) {
      // Every later reader finds the plans as if the server had sent them.
      const plans = this.#kept.fill(message.plans);
      if (plans !== message.plans) {
        bytes = replaceField(bytes, message.plans, plans);
        message = { ...message, plans };
      }
    }
    if (message.kind === "interaction-failure") {
      if (this.#settleDetached(rejection(message))) return;
    }
    if (message.kind === "frame") {
      const deltas = message.deltas.filter((d) => !this.#mounted(d.subId));
      const refusals = message.refusals?.filter((r) => !this.#mounted(r.subId));
      for (const { subId } of message.refusals ?? []) {
        const view = this.#owner(subId);
        if (view) this.#kept?.refused(view.spaceOf(subId));
      }
      const outcomes = message.outcomes.filter((o) =>
        !this.#settleDetached(o) && !this.#owned(o.clientEventId)
      );
      for (const view of this.#views.values()) view.frame(message, bytes);
      if (!deltas.length && !refusals?.length && !outcomes.length) return;
      return { ...message, deltas, refusals, outcomes };
    }
    if (message.kind === "editors") {
      // One message can hold texts for several views. Each host picks out
      // the updates for its own editors.
      const ids = message.updates.flatMap((u) => u.editors.map((e) => e.subId));
      for (const view of this.#views.values()) {
        if (ids.some((id) => view.includes(id))) view.receive(message, bytes);
      }
      return;
    }
    // Only these fields find the view below. A kind that has none of them
    // needs a branch of its own, or its views never get it.
    message satisfies
      | { subId: number }
      | { requestId: number }
      | { clientEventId: Bytes };
    if ("subId" in message && message.subId && this.#mounted(message.subId)) {
      const view = this.#owner(message.subId);
      if (view) {
        if (withdraws(message)) {
          this.#kept?.refused(view.spaceOf(message.subId));
        }
        view.receive(message, bytes);
      }
      return;
    }
    for (const view of this.#views.values()) {
      if (view.accepts(message)) {
        view.receive(message, bytes);
        return;
      }
    }
    return message;
  }

  /** Forwards unsequenced presence to the hosts matching that room. */
  presence(bytes: Bytes) {
    for (const view of this.#views.values()) {
      try {
        view.presence(bytes);
      } catch {
        /* A transient room cannot interrupt another view or the directory. */
      }
    }
  }

  // The worker can disappear before a receipt. Only retain the journal
  // callback until that attempt completes. A busy retry gets a new owner.
  #settleDetached(outcome: EventOutcome) {
    const settle = this.#detached.get(outcome.clientEventId);
    if (!settle) return false;
    this.#detached.delete(outcome.clientEventId);
    settle(outcome);
    return true;
  }

  #owner(subId: number) {
    if (subId <= lastMount) return this.#views.get(subId);
    for (const view of this.#views.values()) {
      if (view.includes(subId)) return view;
    }
  }

  #owned(id: string) {
    for (const view of this.#views.values()) {
      if (view.owns(id)) return true;
    }
    return false;
  }

  #mounted(id: number) {
    return (id >= firstMount && id < this.#subscription) ||
      (id > lastMount && id <= lastPart);
  }

  #advance(seq: bigint) {
    if (seq !== this.#seq + 1n) {
      throw new Error("Unexpected engine sequence " + seq);
    }
    this.#seq = seq;
  }
}

/** A renderer's subscription and receipts within an engine session. */
export class EngineView {
  readonly #socket: WebSocket;
  readonly #id: number;
  readonly #next: () => number;
  readonly #room: () => boolean;
  readonly #release: (attempts: ReadonlyMap<string, Attempt>) => void;

  /** Gives the journal an outcome of an event that a closed view sent. */
  readonly settleDetached: (outcome: EventOutcome) => void;
  readonly #parts = new Map<number, string | undefined>();
  readonly #requests = new Set<number>();
  readonly #events = new Map<string, Attempt>();
  #opening?: PromiseWithResolvers<FirstMessage>;
  #initial?: number;
  #early?: Bytes[];

  /** The opening subscription, encoded so that it can be sent again. */
  #subscribe?: Bytes;
  #space?: string;

  /** The server's delay is over, and the subscription is not sent again yet. */
  #repeatDue = false;
  #repeating?: ReturnType<typeof setTimeout>;
  #listener?: (bytes: Bytes) => void;
  #closed = false;

  constructor(
    socket: WebSocket,
    id: number,
    next: () => number,
    room: () => boolean,
    release: (attempts: ReadonlyMap<string, Attempt>) => void,
    settleDetached: (outcome: EventOutcome) => void,
  ) {
    this.#socket = socket;
    this.#id = id;
    this.#next = next;
    this.#room = room;
    this.#release = release;
    this.settleDetached = settleDetached;
  }

  /** The same subscription number appears in the core and on the wire. */
  get subId() {
    return this.#id;
  }

  /** The page and each of its parts can name different spaces. */
  spaceOf(id: number) {
    return id === this.#id ? this.#space : this.#parts.get(id);
  }

  /** Buffers ordered deliveries until the worker takes ownership of the baseline. */
  expectFirst(requestId: number) {
    if (
      this.#closed || this.#early || this.#socket.readyState !== WebSocket.OPEN
    ) {
      throw new RowDisconnected("Engine connection closed");
    }
    this.#initial = requestId;
    this.#early = [];
    this.#opening = Promise.withResolvers<FirstMessage>();
    return this.#opening.promise;
  }

  /** Starts loading a baseline before the host knows its session ID. */
  open(sub: Omit<SubscribeMessage, "kind" | "requestId" | "heldPlanHashes">) {
    const requestId = this.nextRequest();
    const ready = this.expectFirst(requestId);
    this.repeatWith({ ...sub, requestId, heldPlanHashes: [] });
    sendInOrder(this.#socket, this.#subscribe!);
    return ready;
  }

  /** Names the subscription to send again while the server is too busy for it. */
  repeatWith(sub: Omit<SubscribeMessage, "kind">) {
    this.#space = sub.space;
    this.#subscribe = encodeMessage({
      ...sub,
      kind: "subscribe",
      subId: this.#id,
    });
    this.#repeat();
  }

  /** Sends the opening subscription again when it is due and known. */
  #repeat() {
    if (!this.#repeatDue || !this.#subscribe) return;
    this.#repeatDue = false;
    if (this.#socket.readyState === WebSocket.OPEN) {
      sendInOrder(this.#socket, this.#subscribe);
    }
  }

  /** Reserves a session-wide request ID for this host. */
  nextRequest() {
    if (this.#initial !== undefined) {
      const request = this.#initial;
      this.#initial = undefined;
      return request;
    }
    const request = this.#next();
    this.#requests.add(request);
    return request;
  }

  /** Counts the page and all its parts against the session's limit. */
  get subscriptions() {
    return 1 + this.#parts.size;
  }

  /** Allocates a subscription across all pages, including after a renewal. */
  nextPart() {
    if (!this.#room()) return;
    const id = lastMount + this.#next();
    if (id > lastPart) return;
    this.#parts.set(id, undefined);
    return id;
  }

  /** Returns whether this worker draws the subscription. */
  includes(id: number) {
    return id === this.#id || this.#parts.has(id);
  }

  /** Ends the routing of a part that the page removed. */
  forget(id: number) {
    this.#parts.delete(id);
  }

  /** Attaches the transport, retaining early messages until its first subscribe. */
  listen(listener: (bytes: Bytes) => void) {
    if (this.#closed) throw new RowDisconnected("Engine connection closed");
    this.#listener = listener;
  }

  /** The initial subscription was sent before creating the worker. */
  adopt(request: SubscribeMessage) {
    if (!this.#early) {
      if (request.subId === this.#id) this.#space = request.space;
      else if (request.page) this.#parts.set(request.subId, request.space);
      return false;
    }
    if (request.subId !== this.#id) {
      throw new Error("Wrong engine subscription");
    }
    const early = this.#early;
    this.#early = undefined;
    for (const bytes of early) this.deliver(bytes);
    return true;
  }

  /** Presence is transient and never competes with the opening baseline. */
  presence(bytes: Bytes) {
    if (!this.#early) this.#listener?.(bytes);
  }

  /** A save reuses its encoded request on a busy retry or after recovery. */
  trackSave(requestId: number) {
    this.#requests.add(requestId);
  }

  /** Tracks the host responsible for a journaled gesture. */
  track(id: string) {
    this.#events.set(id, "sent");
  }

  /** Retain receipts until the asynchronous worker has applied them. */
  acknowledge(id: string, kind: EventOutcome["kind"]) {
    const attempt = this.#events.get(id);
    if (!attempt || typeof attempt === "string" || attempt.kind !== kind) {
      return;
    }
    if (attempt.kind === "busy") this.#events.set(id, "retry");
    else this.#events.delete(id);
  }

  /** Identifies a pending event, including retries. */
  owns(id: string) {
    const attempt = this.#events.get(id);
    return typeof attempt === "string" || attempt?.kind === "busy";
  }

  /** Matches a non-subscription reply to its issuing host. */
  accepts(message: Delivery) {
    if (message.kind === "interaction-failure") {
      return this.owns(message.clientEventId.toHex());
    }
    return "requestId" in message && this.#requests.has(message.requestId);
  }

  /** Keeps the full policy dictionaries when splitting a mixed delivery. */
  frame(message: FrameMessage, bytes: Bytes) {
    const deltas = message.deltas.filter((d) => this.includes(d.subId));
    const outcomes = message.outcomes.filter((o) => this.owns(o.clientEventId));
    const refusals = message.refusals?.filter((r) => this.includes(r.subId));
    if (!deltas.length && !outcomes.length && !refusals?.length) return false;
    for (const d of deltas) {
      if (d.requestId !== undefined) this.#requests.delete(d.requestId);
    }
    for (const r of refusals ?? []) this.#requests.delete(r.requestId);
    for (const o of outcomes) this.#events.set(o.clientEventId, o);
    if (this.#opening && refusals?.length) {
      this.#opening.reject(
        new Error(viewRefusalMessage(undefined, refusals[0].code)),
      );
    }
    this.deliver(
      deltas.length === message.deltas.length &&
        outcomes.length === message.outcomes.length &&
        refusals?.length === message.refusals?.length
        ? bytes
        : encodeMessage({
          ...message,
          deltas,
          outcomes,
          refusals,
          identifiers: deltas.length ? message.identifiers : new Uint8Array(),
        }),
    );
    return true;
  }

  /** Receives a reply with a subscription, event or request owner. */
  receive(message: Delivery, bytes: Bytes) {
    if ("requestId" in message) this.#requests.delete(message.requestId);
    if (message.kind === "interaction-failure") {
      const outcome = rejection(message);
      this.#events.set(outcome.clientEventId, outcome);
    }
    if (this.#opening) {
      if (message.kind === "first" && message.requestId === this.#initial) {
        this.#opening.resolve(message);
        this.#opening = undefined;
      } else if (message.kind === "refusal" && message.reason === "busy") {
        // No worker has seen the request yet, so the view repeats it itself.
        this.#repeating = setTimeout(() => {
          this.#repeatDue = true;
          this.#repeat();
        }, message.retryAfterMs);
        return;
      } else if (message.kind === "refusal") {
        const bound = message.reason === "refused" && message.code === "budget"
          ? message.bound
          : undefined;
        this.#opening.reject(
          new Error(viewRefusalMessage(bound, message.code)),
        );
      } else if (message.kind === "first") {
        this.#opening.reject(new Error("Unexpected engine request"));
      }
    }
    this.deliver(bytes);
  }

  /** Delivers in wire order even while the host is being installed. */
  deliver(bytes: Bytes) {
    if (this.#early) {
      if (this.#early.length >= 256) throw new Error("Too many early frames");
      this.#early.push(bytes);
    } else this.#listener?.(bytes);
  }

  /** Resolution stopped before the server created a subscription. */
  cancelOpening() {
    this.#closed = true;
    clearTimeout(this.#repeating);
    this.#release(this.#events);
    this.#early = undefined;
    this.#opening?.reject(new Error("No opening view"));
  }

  /** Releases only this view. The identity owns the connection. */
  close() {
    if (this.#closed) return;
    this.#closed = true;
    clearTimeout(this.#repeating);
    this.#release(this.#events);
    this.#events.clear();
    this.#early = undefined;
    this.#listener = undefined;
    this.#opening?.reject(new RowDisconnected("Engine connection closed"));
    if (this.#socket.readyState === WebSocket.OPEN) {
      for (const subId of [this.#id, ...this.#parts.keys()]) {
        sendInOrder(
          this.#socket,
          encodeMessage({ kind: "unsubscribe", subId }),
        );
      }
    }
  }
}
