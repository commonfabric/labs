/** Ordered retention and retransmission of core-produced events. */

import { binaryRecords, recordBytes } from "./records.ts";
import {
  type Bytes,
  decodeClientMessage,
  encodeMessage,
  type EventMessage,
  type EventOutcome,
  type SettledState,
} from "../protocol/mod.ts";

/** A miss proves non-execution only inside the retained, continuous history. */
export function uncertainMiss(
  created: bigint,
  sent: bigint | undefined,
  state: Extract<SettledState, { kind: "not-recorded" }>,
) {
  return created < state.trimmedBeforeMs ||
    (state.journalGapGen !== undefined &&
      (sent === undefined || sent < state.journalGapGen)) ||
    (sent !== undefined && sent > (state.generation ?? 0n));
}

/** Event identity and dependencies retained until settlement. */
interface Pending {
  readonly reviewed: boolean;
  readonly sentGeneration?: bigint;
  /** Subscription that produced the event. */
  readonly subId: number;

  /** Space where the server evaluates the event. */
  readonly space: string;

  /** Display metadata kept only by queues that survive a build change. */
  readonly action?: UnconfirmedAction;

  /** Earlier events this event depends on. */
  readonly dependencies: readonly string[];

  /** Number of send attempts whose replies still need to settle. */
  outstandingSends: number;

  /** Retry state for a mounted view. */
  transmission?: Transmission;
}

/** Encoded event and retry state. */
interface Transmission {
  /** Canonical event bytes reused across sends. */
  readonly bytes: Bytes;

  /** Whether the current send pass has transmitted the event. */
  sent: boolean;
  attempted?: boolean;

  /** A lookup is in flight on this connection. */
  querying?: boolean;

  /** A lookup left the action waiting for another status check. */
  held?: boolean;

  /** Earliest time the server permits another attempt. */
  retryAt?: number;
}

/** Tracks unacknowledged events and their transmission state for one session. */
export class PendingEvents {
  readonly #events = new Map<string, Pending>();
  #replaying = false;

  /** Whether an invocation still needs a terminal reply, including retries. */
  get pending() {
    return this.#events.size > 0;
  }

  /** Returns the target space of an event retained for settlement. */
  spaceFor(clientEventId: string): string | undefined {
    return this.#events.get(clientEventId)?.space;
  }

  /** Retains the canonical copy of an event the core has produced. */
  add(
    subId: number,
    event: EventMessage,
    label?: string,
    generation?: bigint,
  ): void {
    this.#add(subId, event, encodeMessage(event), label, generation);
  }

  /** Imports an exact wire image, including fields unknown to this build. */
  restore(action: UnconfirmedAction & { held?: true }, bytes: Bytes): void {
    const event = decodeClientMessage(bytes);
    if (
      event.kind !== "event" || event.clientEventId !== action.clientEventId ||
      event.space !== action.space || event.instance !== action.instance ||
      typeof action.label !== "string" || !action.label.trim() ||
      (action.held !== undefined && action.held !== true)
    ) {
      throw new TypeError("Invalid stored event");
    }
    if (
      action.sentGeneration !== undefined &&
      (typeof action.sentGeneration !== "bigint" || action.sentGeneration < 0n)
    ) throw new TypeError("Invalid sent generation");
    this.#add(0, event, bytes, action.label, action.sentGeneration);
    if (action.held || event.instance.length === 64) {
      this.hold(action.clientEventId, true);
    }
  }

  /** Action labels and identifiers without copying the queued wire images. */
  get actions(): UnconfirmedAction[] {
    const actions = [];
    for (const { action, transmission } of this.#events.values()) {
      if (action && transmission) actions.push({ ...action });
    }
    return actions;
  }

  /** Projects only unsettled wire images and their action labels. */
  snapshot() {
    const records = [];
    for (const { action, transmission } of this.#events.values()) {
      if (action && transmission) {
        records.push({
          ...action,
          bytes: transmission.bytes.slice(),
          ...(transmission.held ? { held: true as const } : {}),
        });
      }
    }
    return records;
  }

  /** Applies outcomes and returns the spaces and views that need new plans. */
  settle(
    outcomes: readonly EventOutcome[],
    now: number,
  ): Map<string, Set<number>> {
    const reload = new Map<string, Set<number>>();
    const removed = new Set<string>();
    const failed = new Set<string>();
    const retrying = new Set<string>();

    for (const outcome of outcomes) {
      const pending = this.#events.get(outcome.clientEventId);
      if (!pending) continue;
      pending.outstandingSends = Math.max(0, pending.outstandingSends - 1);
      if (outcome.kind === "busy") {
        const { transmission } = pending;
        if (transmission) {
          transmission.retryAt = Math.max(
            transmission.retryAt ?? 0,
            now + outcome.retryAfterMs,
          );
        } else if (pending.outstandingSends === 0) {
          removed.add(outcome.clientEventId);
        }
      } else {
        removed.add(outcome.clientEventId);
        if (outcome.kind !== "committed" && outcome.kind !== "undisclosed") {
          failed.add(outcome.clientEventId);
        }
        // A stale review requires a fresh disclosure from the subscribed view.
        if (
          outcome.kind === "plan-changed" ||
          (outcome.kind === "rejected" &&
            outcome.reason.class === "stale-render") ||
          (pending.reviewed && outcome.kind === "refused" &&
            outcome.reason.class === "evidence")
        ) {
          let subs = reload.get(pending.space);
          if (!subs) reload.set(pending.space, subs = new Set());
          subs.add(pending.subId);
        }
      }
    }

    // A core-produced dependency always points to an earlier event.
    for (const [id, pending] of this.#events) {
      if (
        pending.dependencies.some((dependency) => failed.has(dependency))
      ) {
        failed.add(id);
      }
      const { transmission } = pending;
      if (removed.has(id) || (transmission && failed.has(id))) {
        this.#events.delete(id);
        continue;
      }
      if (!transmission) continue;
      if (transmission.retryAt !== undefined) retrying.add(pending.space);
      if (retrying.has(pending.space)) transmission.sent = false;
    }
    return reload;
  }

  /** Finds the journaled invocation without copying the rest of the queue. */
  beginQuery(id: string) {
    const attempt = this.#events.get(id)?.transmission;
    if (!attempt || attempt.querying) return;
    const event = decodeClientMessage(attempt.bytes.slice());
    if (event.kind !== "event") throw new TypeError("Invalid pending event");
    attempt.querying = true;
    return {
      event,
      finish: () => {
        attempt.querying = false;
        return this.#events.get(id)?.transmission === attempt;
      },
    };
  }

  /** Pauses replay while the server may still hold an admission. */
  hold(id: string, held: boolean): void {
    const transmission = this.#events.get(id)?.transmission;
    if (!transmission) return;
    transmission.held = held;
    transmission.sent = false;
  }

  /** Fences sent invocations before any resumed subscription can flush them. */
  uncertain() {
    const events: EventMessage[] = [];
    for (const pending of this.#events.values()) {
      const tx = pending.transmission;
      if (!tx?.attempted) continue;
      const event = decodeClientMessage(tx.bytes);
      if (event.kind !== "event") throw new TypeError("Invalid invocation");
      // Only the compiled row protocol has fixed-width invocation targets.
      if (event.instance.length !== 64 || event.space.length !== 64) continue;
      tx.held = true;
      if (event.branch === undefined) events.push(event);
    }
    return events;
  }

  /** Checks a negative CALL-18 response against the original send evidence. */
  miss(
    event: EventMessage,
    state: Extract<SettledState, { kind: "not-recorded" }>,
  ) {
    const sent = this.#events.get(event.clientEventId)?.sentGeneration;
    if (uncertainMiss(BigInt(event.createdAtMs), sent, state)) {
      return "unknowable";
    }
    return event.evidence !== undefined
      ? "fresh-gesture-required"
      : "not-applied";
  }

  /** Marks all outstanding events for retransmission. */
  resend(): void {
    this.#replaying = true;
    for (const { transmission } of this.#events.values()) {
      if (transmission) transmission.sent = false;
    }
  }

  /** Expires unanswered sends while retaining replies waiting for settlement. */
  disconnect(receivedFrames: readonly (readonly EventOutcome[])[]): void {
    const received = new Map<string, number>();
    for (const outcomes of receivedFrames) {
      for (const { clientEventId } of outcomes) {
        received.set(clientEventId, (received.get(clientEventId) ?? 0) + 1);
      }
    }
    for (const [id, pending] of this.#events) {
      pending.outstandingSends = received.get(id) ?? 0;
      if (!pending.transmission && pending.outstandingSends === 0) {
        this.#events.delete(id);
      }
    }
  }

  /** Cancels retries for a retired view and retains IDs awaiting a reply. */
  retire(subId: number): void {
    this.#cancel((_, pending) => pending.subId === subId);
  }

  /** Stops retries when local reconciliation rejects an event or its cause. */
  cancel(event: string): void {
    this.#cancel((id) => id === event);
  }

  /** Sends ready events in order and returns the next retry deadline. */
  flush(
    now: number,
    pausedSpaces: ReadonlyMap<string, ReadonlySet<number>>,
    send: (bytes: Bytes) => boolean,
  ): number | undefined {
    const waiting = new Set<string>();
    let nextRetry: number | undefined;
    for (const pending of this.#events.values()) {
      const { space, transmission } = pending;
      if (!transmission || waiting.has(space)) continue;
      if (transmission.held || transmission.querying) {
        waiting.add(space);
        continue;
      }
      if (transmission.sent) continue;
      if (pausedSpaces.has(space)) {
        if (this.#replaying) return nextRetry;
        continue;
      }
      if (transmission.retryAt !== undefined && transmission.retryAt > now) {
        if (this.#replaying) return transmission.retryAt;
        waiting.add(space);
        nextRetry = Math.min(nextRetry ?? Infinity, transmission.retryAt);
        continue;
      }
      if (!send(transmission.bytes)) return nextRetry;
      transmission.sent = true;
      transmission.attempted = true;
      pending.outstandingSends++;
      transmission.retryAt = undefined;
    }
    this.#replaying = false;
    return nextRetry;
  }

  /** Drops the session's cached events. */
  clear(): void {
    this.#events.clear();
  }

  #add(
    subId: number,
    event: EventMessage,
    bytes: Bytes,
    label?: string,
    generation?: bigint,
  ): void {
    const id = event.clientEventId;
    if (this.#events.has(id) || event.dependencies.includes(id)) {
      throw new TypeError("Invalid pending event identity");
    }
    this.#events.set(id, {
      reviewed: event.evidence !== undefined,
      sentGeneration: generation,
      subId,
      space: event.space,
      dependencies: [...event.dependencies],
      action: label === undefined ? undefined : {
        clientEventId: id,
        space: event.space,
        instance: event.instance,
        ...(generation === undefined ? {} : { sentGeneration: generation }),
        label,
      },
      outstandingSends: 0,
      transmission: {
        bytes,
        sent: false,
      },
    });
  }

  /** Stops a gesture and every later gesture that depends on it. */
  #cancel(matches: (id: string, pending: Pending) => boolean): void {
    const retired = new Set<string>();
    for (const [id, pending] of this.#events) {
      const { transmission } = pending;
      if (
        !matches(id, pending) &&
        !pending.dependencies.some((id) => retired.has(id))
      ) continue;
      retired.add(id);
      if (!transmission) continue;
      if (pending.outstandingSends > 0) pending.transmission = undefined;
      else this.#events.delete(id);
    }
  }
}

/** A user-visible action still awaiting its final outcome. */
export interface UnconfirmedAction {
  /** Last confirmed generation when the invocation was sent. */
  readonly sentGeneration?: bigint;
  /** Original retry identifier. */
  readonly clientEventId: string;
  /** Destination of the event. */
  readonly space: string;
  /** Instance within the space. */
  readonly instance: string;
  /** Label captured at the gesture. */
  readonly label: string;
}

/** Storage operations needed for an atomic replacement of one tab's queue. */
export interface EventStorage {
  read(key: string): unknown;
  write(
    key: string,
    records: ReturnType<PendingEvents["snapshot"]> | undefined,
  ): unknown;
}

/** A failed read leaves the session usable but prevents replacing its queue. */
export class StorageUnavailable extends Error {}

/** Retains the original event bytes across a change of engine build. */
export class PendingEventsStore {
  readonly #key: string;
  readonly #storage?: EventStorage;
  readonly #live = new PendingEvents();
  #restored = new PendingEvents();
  #loaded = false;
  #loading?: Promise<void>;
  #saved = false;

  /** Constructs an instance scoped to one deployment, principal and tab. */
  constructor(
    deployment: string,
    principal: string,
    tab: string,
    storage?: EventStorage,
  ) {
    if (!deployment || !principal || !tab) {
      throw new TypeError("Missing event scope");
    }
    this.#key = "cf.pending." + JSON.stringify([deployment, principal, tab]);
    this.#storage = storage;
  }

  /** Returns the exact ordered list for a storage failure prompt. */
  get actions(): UnconfirmedAction[] {
    return this.#restored.actions.concat(this.#live.actions);
  }

  /** Records a gesture before transport, including events paused for a plan. */
  track(event: EventMessage, label: string, generation?: bigint): void {
    if (
      !label.trim() ||
      this.#restored.spaceFor(event.clientEventId) !== undefined
    ) {
      throw new TypeError("Invalid pending action");
    }
    this.#live.add(0, event, label, generation);
  }

  /** Validates the entire saved queue before making any event replayable. */
  load() {
    return this.#loading ??= this.#restore();
  }

  async #restore() {
    let records: unknown;
    let text: string | null = null;
    try {
      records = await (this.#storage ?? binaryRecords()).read(this.#key);
      if (!this.#storage) {
        text = globalThis.localStorage?.getItem(this.#key) ?? null;
      }
    } catch (cause) {
      throw new StorageUnavailable("Event storage unavailable", { cause });
    }
    const migrate = records === undefined && text !== null;
    if (migrate) records = JSON.parse(text!);
    const queue = new PendingEvents();
    if (records !== undefined) {
      if (!Array.isArray(records)) throw new TypeError("Invalid event queue");
      for (const record of records) {
        if (this.#live.spaceFor(record.clientEventId) !== undefined) {
          throw new TypeError("Duplicate stored event");
        }
        const bytes = migrate
          ? Uint8Array.fromBase64(record.bytes)
          : record.bytes;
        if (!recordBytes(bytes)) throw new TypeError("Invalid event bytes");
        queue.restore(record, bytes);
      }
    }
    if (migrate) await this.#write(queue.snapshot());
    if (text !== null) localStorage.removeItem(this.#key);
    this.#restored = queue;
    this.#loaded = true;
  }

  /** Writes an ordered snapshot or returns every action requiring a decision. */
  async persist() {
    try {
      await this.load();
      this.#saved = true;
      await this.#write([
        ...this.#restored.snapshot(),
        ...this.#live.snapshot(),
      ]);
      return { saved: true } as const;
    } catch (error) {
      return { saved: false, actions: this.actions, error } as const;
    }
  }

  /** Recovers an uncertain action from its exact journaled invocation. */
  async recover(
    id: string,
    query: (
      event: EventMessage,
    ) => Promise<
      SettledState | { kind: "rejected"; reason: { class: "not-found" } }
    >,
  ) {
    await this.load();
    const queue = this.#restored.spaceFor(id) !== undefined
      ? this.#restored
      : this.#live;
    const attempt = queue.beginQuery(id);
    if (!attempt) return;
    const { event } = attempt;
    const hold = async (held: boolean) => {
      queue.hold(id, held);
      if (queue === this.#restored || this.#saved) await this.#saveQueue();
    };
    let state;
    let current;
    try {
      state = await query(event);
    } finally {
      current = attempt.finish();
    }
    if (!current) return;
    switch (state.kind) {
      case "admitted":
      case "rejected":
        await hold(true);
        return state;
      case "found":
        if (state.outcome.clientEventId !== id) {
          throw new TypeError("Mismatched receipt");
        }
        await this.settle(state.outcome);
        return state.outcome;
      case "not-recorded":
        if (
          state.generation !== undefined || event.instance.length === 64 ||
          event.clientEventId.length >= 32 ||
          queue.actions.some((a) =>
            a.clientEventId === id && a.sentGeneration !== undefined
          )
        ) {
          const kind = queue.miss(event, state);
          await hold(kind !== "not-applied");
          return { kind } as const;
        }
        if (event.createdAtMs > state.trimmedBeforeMs) {
          await hold(false);
          return { kind: "not-applied" } as const;
        }
        await hold(true);
        return { kind: "outside-retry-window" } as const;
    }
  }

  /** Sends saved events once per connection and returns the next retry time. */
  replay(send: (bytes: Bytes) => boolean, now = Date.now()) {
    if (!this.#loaded) throw new Error("Load the queue before replay");
    return this.#restored.flush(now, new Map(), send);
  }

  /** Makes unsettled retries ready on the next authenticated connection. */
  reconnect(): void {
    this.#restored.uncertain();
    this.#restored.resend();
  }

  /** Removes terminal receipts and rejected dependencies, retaining busy events. */
  async settle(outcome: EventOutcome, now = Date.now()) {
    const id = outcome.clientEventId;
    const restored = this.#restored.spaceFor(id) !== undefined;
    if (!restored && this.#live.spaceFor(id) === undefined) return;
    this.#live.settle([outcome], now);
    this.#restored.settle([outcome], now);
    if (outcome.kind !== "busy" && (restored || this.#saved)) {
      await this.#saveQueue();
    }
  }

  #saveQueue() {
    return this.#write([
      ...this.#restored.snapshot(),
      ...(this.#saved ? this.#live.snapshot() : []),
    ]);
  }

  #write(records: ReturnType<PendingEvents["snapshot"]>) {
    return (this.#storage ?? binaryRecords()).write(
      this.#key,
      records.length ? records : undefined,
    );
  }
}
