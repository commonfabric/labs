/** Ordered retention and retransmission of core-produced events. */

import { browserFrameScheduler } from "./scheduler.ts";
import { binaryRecords, recordBytes } from "./records.ts";
import {
  type Bytes,
  decodeClientMessage,
  deliveryOf,
  encodeMessage,
  type EventMessage,
  type EventOutcome,
  type SettledState,
  withDelivery,
  withoutDelivery,
} from "../protocol/mod.ts";

/**
 * Events a session sends ahead of the server. The server holds 32 unread
 * messages for a session and ends the session at the next one, so half of them
 * stay free for other requests.
 */
export const EVENT_WINDOW = 16;

/**
 * The larger window of a tab that closes. It leaves two places free, and one
 * more for each subscription the page then releases.
 */
const LAST_WINDOW = 30;

/**
 * How long the later events of a space wait with one that was answered `busy`,
 * also if they can run first. The server holds them back for as long
 * (SERVER-21), and a short delay then changes no order.
 */
const ORDER_MS = 5000;

/** The last part of a delay, in which no later event is sent any more. */
const LAST_MS = 1000;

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

/** Terminal recovery failures reported to the original caller. */
export type RecoveryProblem =
  | "fresh-gesture-required"
  | "unknowable"
  | "not-found";

/** Converts a recovery failure into a rollback the core can apply. */
export function recoveryRejection(
  clientEventId: string,
  problem: RecoveryProblem,
): EventOutcome {
  return {
    kind: "rejected",
    clientEventId,
    reason: {
      class: problem === "fresh-gesture-required"
        ? "evidence"
        : problem === "not-found"
        ? "not-found"
        : "invalid",
    },
  };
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

  /**
   * Earlier events that this event is given up with. The wire image names them
   * all, also one with an unclear outcome, which is left out here.
   */
  dependencies: readonly string[];

  /** Earlier events that this one can run before (CLIENT-139). */
  readonly independentOf: ReadonlySet<string>;

  /**
   * Whether the event names earlier ones whose changes the page did not know.
   * The core can still replace its message (CLIENT-53).
   */
  unanswered?: boolean;

  /** When this page took on the event, in milliseconds. */
  readonly since: number;

  /** Number of send attempts whose replies still need to settle. */
  outstandingSends: number;

  /** Retry state for a mounted view. */
  transmission?: Transmission;
}

/** Encoded event and retry state. */
interface Transmission {
  /**
   * Canonical event bytes reused across sends. On another connection, they name
   * no delivery.
   */
  bytes: Bytes;

  /** Whether the current send pass has transmitted the event. */
  sent: boolean;
  attempted?: boolean;

  /** A lookup is in flight on this connection. */
  querying?: symbol;

  /** A lookup left the action waiting for another status check. */
  held?: boolean;

  /**
   * The server gave an answer that this client does not know. The event is
   * neither sent nor asked about again in this session (CONN-28).
   */
  unclear?: boolean;

  /** Earliest time the server permits another attempt. */
  retryAt?: number;

  /** When the server last answered `busy`. */
  busyAt?: number;
}

/** Whether an event waits for an answer, or to be sent, in this session. */
function waits(
  transmission: Transmission | undefined,
): transmission is Transmission {
  return transmission !== undefined && !transmission.unclear;
}

/** The events of one space that wait during a flush. */
interface Waiting {
  readonly ids: Set<string>;

  /** When a later event can be sent, if it can run before all of them. */
  until: number;
}

/** The actions of one space that have no final answer yet. */
export interface WaitingActions {
  /** The space whose server decides about them. */
  readonly space: string;

  /** The oldest action. */
  readonly first: UnconfirmedAction;

  /** How many there are, with the first. */
  readonly count: number;

  /** When this page took on the first one, in milliseconds. */
  readonly since: number;
}

/**
 * An answer to a question about one invocation. `busy` says that its space
 * cannot answer now, and when to ask again.
 */
type Recovered =
  | SettledState
  | { kind: "rejected"; reason: { class: "not-found" } }
  | { kind: "busy"; retryAfterMs: number };

/** How long to wait before asking about an admitted invocation again. */
const ADMITTED_MS = 100;

/** Tracks unacknowledged events and their transmission state for one session. */
export class PendingEvents {
  readonly #events = new Map<string, Pending>();

  /**
   * Events that the server may not have read, one entry for each send, oldest
   * first. The server reads a session's messages in order, so a reply to one
   * shows that it has read all before it, and a slow space cannot keep the
   * window full. The transport holds a space's events back while it looks up
   * the space's key, and only a reply from the space shows that this is over.
   * Until then, `ordered` is false and other spaces' replies do not count.
   */
  #unread: { id: string; space: string; ordered: boolean }[] = [];

  /** Whether the server reads an event that names earlier ones (CLIENT-53). */
  #readsNames = true;

  /** Spaces that have replied to an event on this connection. */
  readonly #answered = new Set<string>();

  /**
   * Whether an invocation still needs a terminal reply in this session,
   * including retries.
   */
  get pending() {
    for (const { transmission } of this.#events.values()) {
      if (!transmission?.unclear) return true;
    }
    return false;
  }

  /** Returns the target space of an event retained for settlement. */
  spaceFor(clientEventId: string): string | undefined {
    return this.#events.get(clientEventId)?.space;
  }

  /** Returns the subscription whose view made an event that is retained. */
  subscriptionOf(clientEventId: string): number | undefined {
    return this.#events.get(clientEventId)?.subId;
  }

  /**
   * Whether an event still waits for an answer in this session. Canceled
   * sends can still have an ID while a reply is in flight.
   */
  hasTransmission(id: string): boolean {
    return waits(this.#events.get(id)?.transmission);
  }

  /**
   * Retains the canonical copy of an event the core has produced. It can be
   * sent while an earlier one of its space waits only if `independentOf` names
   * that one. `unanswered` says that the message names an earlier event whose
   * answer the page did not have, so the core can still replace it.
   */
  add(
    subId: number,
    event: EventMessage,
    label?: string,
    generation?: bigint,
    independentOf?: readonly string[],
    unanswered?: boolean,
  ): void {
    const bytes = encodeMessage(event);
    this.#add(subId, event, bytes, label, generation, independentOf);
    const pending = this.#events.get(event.clientEventId)!;
    pending.unanswered = unanswered;
    if (unanswered && !this.#readsNames) {
      pending.transmission!.retryAt = Infinity;
    }
  }

  /**
   * Says whether the server of this connection reads an event that names
   * earlier ones. If not, each such event waits until the core has stated all
   * its values. Returns the identifiers of the events that wait for this reason.
   */
  nameOthers(reads: boolean): string[] {
    this.#readsNames = reads;
    if (reads) return [];
    const ids = [];
    for (const [id, { unanswered, transmission }] of this.#events) {
      if (!unanswered || !transmission) continue;
      transmission.retryAt = Infinity;
      ids.push(id);
    }
    return ids;
  }

  /**
   * How the page takes an outcome. If the server lacked a value for an event
   * that names earlier ones, the event waits until the core states the value.
   */
  read(outcome: EventOutcome): EventOutcome {
    const { clientEventId } = outcome;
    const pending = this.#events.get(clientEventId);
    return pending?.unanswered && pending.transmission &&
        outcome.kind === "rejected" && outcome.reason.class === "dependency"
      ? { kind: "busy", clientEventId, retryAfterMs: Infinity }
      : outcome;
  }

  /**
   * Replaces the message of an event by the one that states all its values, and
   * sends it again. Returns false if the event no longer waits.
   */
  restate(event: EventMessage): boolean {
    const pending = this.#events.get(event.clientEventId);
    if (!pending?.transmission) return false;
    const { transmission } = pending;
    const earlier = decodeClientMessage(transmission.bytes);
    if (earlier.kind !== "event") throw new TypeError("Invalid pending event");
    const { branch, evidence } = earlier;
    transmission.bytes = encodeMessage({
      ...withDelivery(event, deliveryOf(earlier)),
      ...(branch === undefined ? {} : { branch }),
      ...(evidence === undefined ? {} : { evidence }),
    });
    transmission.sent = false;
    transmission.retryAt = undefined;
    pending.unanswered = false;
    return true;
  }

  /** Preserves sends made while storage was opening, after the saved prefix. */
  append(live: PendingEvents) {
    for (const [id, pending] of live.#events) {
      if (this.#events.has(id)) throw new TypeError("Duplicate stored event");
      this.#events.set(id, pending);
    }
    this.#unread = [...this.#unread, ...live.#unread];
  }

  /** The wire images of the events that were never sent, in order. */
  get neverSent(): Bytes[] {
    const images = [];
    for (const { transmission } of this.#events.values()) {
      if (transmission && !transmission.attempted && !transmission.held) {
        images.push(transmission.bytes);
      }
    }
    return images;
  }

  /**
   * Imports an exact wire image, including fields unknown to this build. The
   * event keeps its place among those of its space. The delivery
   * it names belongs to an earlier connection.
   */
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
    this.#add(
      0,
      event,
      withoutDelivery(bytes),
      action.label,
      action.sentGeneration,
    );
    if (
      action.held || event.evidence !== undefined ||
      event.instance.length === 64
    ) {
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

  /**
   * The actions that wait for an answer in this session, grouped by space,
   * oldest first.
   */
  get waiting(): WaitingActions[] {
    const spaces = new Map<string, WaitingActions>();
    for (
      const { action, transmission, space, since } of this.#events.values()
    ) {
      if (!action || !waits(transmission)) continue;
      const known = spaces.get(space);
      spaces.set(
        space,
        known
          ? { ...known, count: known.count + 1 }
          : { space, first: { ...action }, count: 1, since },
      );
    }
    return [...spaces.values()];
  }

  /**
   * The events that the server may not have read on this connection, and the
   * later ones that depend on them. If the server ended the session because it
   * could not read an event, that event is one of these.
   */
  get unread(): Set<string> {
    const unread = new Set(this.#unread.map(({ id }) => id));
    const ids = new Set<string>();
    for (const [id, { dependencies }] of this.#events) {
      if (unread.has(id) || dependencies.some((d) => ids.has(d))) ids.add(id);
    }
    return ids;
  }

  /** Whether an action still has to be sent, for the first time or again. */
  get hasUnsent(): boolean {
    for (const { action, transmission } of this.#events.values()) {
      if (action && transmission && !transmission.sent) return true;
    }
    return false;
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
    const busy = new Set<string>();
    const unclear = new Set<string>();

    for (const outcome of outcomes) {
      // A second send of an event can be answered after the event is gone.
      this.#read(outcome.clientEventId);
      const pending = this.#events.get(outcome.clientEventId);
      if (!pending) continue;
      pending.outstandingSends = Math.max(0, pending.outstandingSends - 1);
      const { transmission } = pending;
      if (outcome.kind === "busy") {
        if (transmission) {
          transmission.retryAt = Math.max(
            transmission.retryAt ?? 0,
            now + outcome.retryAfterMs,
          );
          transmission.busyAt = now;
          busy.add(outcome.clientEventId);
        } else if (pending.outstandingSends === 0) {
          removed.add(outcome.clientEventId);
        }
      } else if (outcome.kind === "unknown" && transmission) {
        transmission.sent = true;
        transmission.held = false;
        transmission.unclear = true;
        unclear.add(outcome.clientEventId);
      } else {
        removed.add(outcome.clientEventId);
        if (
          outcome.kind !== "committed" && outcome.kind !== "undisclosed" &&
          outcome.kind !== "unknown"
        ) {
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

    const again = new Map<string, string[]>();
    // A core-produced dependency always points to an earlier event.
    for (const [id, pending] of this.#events) {
      // The page's core forgets the dependency too. From here on only the
      // server decides whether the later event can run.
      pending.dependencies = pending.dependencies.filter((dependency) =>
        !unclear.has(dependency)
      );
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
      if (!waits(transmission)) continue;
      const { space, independentOf } = pending;
      const earlier = again.get(space) ?? [];
      // An event that names others is not sent twice. It gets an answer, and a
      // second one would count as the answer to the message that replaces it.
      const behind = !pending.unanswered &&
        !earlier.every((other) => independentOf.has(other));
      if (busy.has(id) || behind) {
        transmission.sent = false;
        again.set(space, [...earlier, id]);
      }
    }
    return reload;
  }

  /** Drops the sends that a reply to this event shows as read. */
  #read(id: string): void {
    const index = this.#unread.findIndex((send) => send.id === id);
    if (index < 0) return;
    const { space } = this.#unread[index];
    this.#answered.add(space);
    this.#unread = this.#unread.filter((send, i) =>
      i > index || (send.space !== space && !send.ordered)
    );
  }

  /** Forgets the last send of an event that never left the page. */
  unsent(id: string): void {
    // The outcome made for it here says nothing about the events before it.
    const index = this.#unread.findLastIndex((send) => send.id === id);
    if (index >= 0) this.#unread = this.#unread.toSpliced(index, 1);
  }

  /** Finds the journaled invocation without copying the rest of the queue. */
  beginQuery(id: string) {
    const attempt = this.#events.get(id)?.transmission;
    if (!attempt || attempt.querying) return;
    const event = decodeClientMessage(attempt.bytes.slice());
    if (event.kind !== "event") throw new TypeError("Invalid pending event");
    const token = attempt.querying = Symbol();
    return {
      event,
      finish: () => {
        if (attempt.querying !== token) return false;
        attempt.querying = undefined;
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

  /** Whether the page waits for the stored outcome of an event that it sent. */
  isHeld(id: string): boolean {
    return this.#events.get(id)?.transmission?.held ?? false;
  }

  /** Fences old gestures and leaves journaled attempts to their recovery owner. */
  uncertain(journaled = false) {
    const events: EventMessage[] = [];
    const failures = new Map<string, RecoveryProblem>();
    for (const [id, pending] of this.#events) {
      const tx = pending.transmission;
      if (!waits(tx)) continue;
      if (!tx.attempted) {
        if (pending.reviewed) {
          tx.held = true;
          failures.set(id, "fresh-gesture-required");
        }
        continue;
      }
      if (journaled) {
        tx.held = true;
        continue;
      }
      const event = decodeClientMessage(tx.bytes);
      if (event.kind !== "event") throw new TypeError("Invalid invocation");
      // CALL-18 can only address main with a fixed-width target.
      if (
        event.branch !== undefined || event.instance.length !== 64 ||
        event.space.length !== 64
      ) {
        if (pending.reviewed) {
          tx.held = true;
          failures.set(id, "unknowable");
        }
        continue;
      }
      tx.held = true;
      events.push(event);
    }
    return { events, failures };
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

  /** Fences uncertain sends before the journal starts checking receipts. */
  recoveryIds(restored: ReadonlySet<string>, query: boolean) {
    const ids = [];
    const unsent = new Set<string>();
    for (const [id, pending] of this.#events) {
      const tx = pending.transmission;
      if (!waits(tx)) continue;
      if (!tx.attempted && !restored.has(id)) {
        if (!pending.reviewed) continue;
        unsent.add(id);
      }
      tx.querying = undefined;
      if (query || pending.reviewed || pending.action?.instance.length === 64) {
        tx.held = true;
        ids.push(id);
      }
    }
    return { ids, unsent };
  }

  /** Forgets which events the lost connection carried. */
  disconnected(): void {
    this.#unread = [];
    this.#answered.clear();
  }

  /** Lets a new session ask about the events that the last one left unclear. */
  nextSession(): void {
    for (const { transmission } of this.#events.values()) {
      if (transmission) transmission.unclear = false;
    }
  }

  /**
   * Marks all events that wait for an answer for retransmission. The delays
   * that the server stated on the last connection end with it, because the
   * server can have been restarted to repair what they waited for. An event
   * whose message the core replaces still waits for the new one.
   */
  resend(): void {
    this.disconnected();
    for (const { transmission } of this.#events.values()) {
      if (!waits(transmission)) continue;
      transmission.sent = false;
      transmission.bytes = withoutDelivery(transmission.bytes);
      if (transmission.retryAt !== Infinity) transmission.retryAt = undefined;
      transmission.busyAt = undefined;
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

  /** Forgets an event that another sender takes over. */
  drop(id: string): void {
    this.#events.delete(id);
  }

  /** Stops retries when local reconciliation rejects an event or its cause. */
  cancel(event: string): void {
    this.#cancel((id) => id === event);
  }

  /**
   * Sends ready events in order until the server may have `limit` of them
   * unread, and returns the next retry deadline. An event that waits keeps
   * back the later ones of its space, except those that can run before it once
   * its delay has lasted for a while (CLIENT-24). A reply makes room for more,
   * so the caller flushes again after it settles one.
   */
  flush(
    now: number,
    pausedSpaces: ReadonlyMap<string, ReadonlySet<number>>,
    send: (
      bytes: Bytes,
      independentOf: readonly string[],
      unanswered?: boolean,
    ) => boolean,
    { only, limit = EVENT_WINDOW }: {
      only?: ReadonlySet<string>;
      limit?: number;
    } = {},
  ): number | undefined {
    const waiting = new Map<string, Waiting>();
    let nextRetry: number | undefined;
    const retry = (at: number) => {
      if (at < Infinity) nextRetry = Math.min(nextRetry ?? Infinity, at);
    };
    for (const [id, pending] of this.#events) {
      if (only && !only.has(id)) continue;
      const { space, transmission, independentOf } = pending;
      if (!transmission) continue;
      const wait = (until: number) => {
        const known = waiting.get(space);
        if (known) {
          known.ids.add(id);
          known.until = Math.max(known.until, until);
        } else waiting.set(space, { ids: new Set([id]), until });
      };
      if (transmission.held || transmission.querying) {
        wait(Infinity);
        continue;
      }
      if (transmission.sent || pausedSpaces.has(space)) continue;
      const earlier = waiting.get(space);
      if (earlier) {
        const first = earlier.ids.isSubsetOf(independentOf);
        if (!first || earlier.until > now) {
          if (first) retry(earlier.until);
          wait(earlier.until);
          continue;
        }
      }
      const { retryAt, busyAt = -Infinity } = transmission;
      if (retryAt !== undefined && retryAt > now) {
        retry(retryAt);
        wait(retryAt - now > LAST_MS ? busyAt + ORDER_MS : retryAt);
        continue;
      }
      if (this.#unread.length >= limit) return nextRetry;
      const { unanswered } = pending;
      if (!send(transmission.bytes, [...independentOf], unanswered)) {
        return nextRetry;
      }
      this.#unread.push({ id, space, ordered: this.#answered.has(space) });
      transmission.sent = true;
      transmission.attempted = true;
      pending.outstandingSends++;
      transmission.retryAt = undefined;
    }
    return nextRetry;
  }

  /** Removes events that are not to be sent again, whatever becomes of them. */
  forget(ids: ReadonlySet<string>): void {
    for (const id of ids) this.#events.delete(id);
  }

  /** Drops the session's cached events. */
  clear(): void {
    this.#events.clear();
    this.#unread = [];
    this.#answered.clear();
  }

  #add(
    subId: number,
    event: EventMessage,
    bytes: Bytes,
    label?: string,
    generation?: bigint,
    independentOf?: readonly string[],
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
      independentOf: new Set(independentOf),
      action: label === undefined ? undefined : {
        clientEventId: id,
        space: event.space,
        instance: event.instance,
        ...(generation === undefined ? {} : { sentGeneration: generation }),
        label,
      },
      since: Date.now(),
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
  /** Replaces a record by what `change` returns for it, in one transaction. */
  update(key: string, change: (records: unknown) => unknown): unknown;
}

/** A failed read leaves the session usable but prevents replacing its queue. */
export class StorageUnavailable extends Error {}

/** Retains the original event bytes across a change of engine build. */
export class PendingEventsStore {
  readonly #key: string;
  readonly #storage?: EventStorage;
  #queue = new PendingEvents();
  #restored = new Set<string>();
  /** The actions whose removal from storage has begun. */
  readonly #forgetting = new Set<string>();
  #cancelCheck?: () => void;
  #epoch = 0;
  #loaded = false;
  #loading?: Promise<void>;
  #saved = false;
  #writing: Promise<unknown> = Promise.resolve();

  readonly #dropped?: (clientEventId: string) => void;

  /**
   * Constructs an instance scoped to one deployment, principal and tab. It
   * calls `dropped` for each action that goes because an earlier one, on which
   * it depends, did not commit.
   */
  constructor(
    deployment: string,
    principal: string,
    tab: string,
    storage?: EventStorage,
    dropped?: (clientEventId: string) => void,
  ) {
    if (!deployment || !principal || !tab) {
      throw new TypeError("Missing event scope");
    }
    this.#key = "cf.pending." + JSON.stringify([deployment, principal, tab]);
    this.#storage = storage;
    this.#dropped = dropped;
  }

  /** Whether recovery still holds this event instead of sending it again. */
  isHeld(id: string): boolean {
    return this.#queue.isHeld(id);
  }

  /** Returns the exact ordered list for a storage failure prompt. */
  get actions(): UnconfirmedAction[] {
    return this.#queue.actions;
  }

  /**
   * The actions that wait for an answer in this session, grouped by space,
   * oldest first.
   */
  get waiting(): WaitingActions[] {
    return this.#queue.waiting;
  }

  /**
   * The actions that the server may not have read on this connection, and the
   * later ones that depend on them.
   */
  get unread(): UnconfirmedAction[] {
    const ids = this.#queue.unread;
    return this.actions.filter((action) => ids.has(action.clientEventId));
  }

  /** The actions that no earlier page has stored. */
  get unsaved(): UnconfirmedAction[] {
    return this.actions.filter((action) =>
      !this.#restored.has(action.clientEventId)
    );
  }

  /** Whether an earlier page made the action, so that no view here did. */
  restored(clientEventId: string): boolean {
    return this.#restored.has(clientEventId);
  }

  /** Whether an action still has to be sent, for the first time or again. */
  get hasUnsent(): boolean {
    return this.#queue.hasUnsent;
  }

  /**
   * Records a gesture before transport, including events paused for a plan.
   * `independentOf` names the earlier events that it can run before.
   * `unanswered` says that the core can still replace the message.
   */
  track(
    event: EventMessage,
    label: string,
    generation?: bigint,
    independentOf?: readonly string[],
    unanswered?: boolean,
  ): void {
    if (!label.trim()) throw new TypeError("Invalid pending action");
    this.#queue.add(0, event, label, generation, independentOf, unanswered);
  }

  /** Replaces the message of an action, in storage too if it is stored. */
  async restate(event: EventMessage) {
    if (this.#queue.restate(event) && this.#saved) await this.#saveQueue();
  }

  /** Removes an edit handed to another sender, even during a journal write. */
  async drop(id: string): Promise<void> {
    this.#queue.drop(id);
    // A replacement can submit the same ID while storage is still busy.
    if (this.#restored.delete(id) || this.#saved) {
      await this.#serialize(() => this.#removeStored(new Set([id])));
    }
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
        const bytes = migrate
          ? Uint8Array.fromBase64(record.bytes)
          : record.bytes;
        if (!recordBytes(bytes)) throw new TypeError("Invalid event bytes");
        queue.restore(record, bytes);
      }
    }
    const restored = new Set(
      queue.actions.map((action) => action.clientEventId),
    );
    if (migrate) await this.#write(queue.snapshot());
    queue.append(this.#queue);
    if (text !== null) localStorage.removeItem(this.#key);
    this.#restored = restored;
    this.#queue = queue;
    this.#loaded = true;
  }

  /** Writes an ordered snapshot or returns every action requiring a decision. */
  async persist() {
    try {
      await this.load();
      this.#saved = true;
      // A host can hand an edit over while the snapshot is being written.
      let writing = this.#saveQueue();
      for (;;) {
        await writing;
        if (writing === this.#writing) break;
        writing = this.#writing;
      }
      return { saved: true } as const;
    } catch (error) {
      return { saved: false, actions: this.actions, error } as const;
    }
  }

  /**
   * Gives up the actions `ids`, in storage first. No write stores them from
   * now on, unless the removal fails. The record keeps the actions that
   * another page has stored under the same key.
   */
  async forget(ids: ReadonlySet<string>) {
    this.stopRecovery();
    for (const id of ids) this.#forgetting.add(id);
    try {
      if (this.#saved || this.#restored.size) {
        // A reload can proceed while the person gives up actions. Its
        // snapshot already excludes them.
        const remove = () => this.#removeStored(ids);
        await this.#writing.then(remove, remove);
      }
    } finally {
      for (const id of ids) this.#forgetting.delete(id);
    }
    this.#queue.forget(ids);
    for (const id of ids) this.#restored.delete(id);
  }

  /** Removes only the named wire images from the latest stored queue. */
  #removeStored(ids: ReadonlySet<string>) {
    return (this.#storage ?? binaryRecords()).update(
      this.#key,
      (records) => {
        if (!Array.isArray(records)) return records;
        const kept = records.filter((action) => !ids.has(action.clientEventId));
        return kept.length ? kept : undefined;
      },
    );
  }

  /** Recovers an uncertain action from its exact journaled invocation. */
  async recover(
    id: string,
    query: (event: EventMessage) => Promise<Recovered>,
  ) {
    if (!this.#loaded && !this.#queue.spaceFor(id)) await this.load();
    const epoch = this.#epoch;
    const queue = this.#queue;
    const attempt = queue.beginQuery(id);
    if (!attempt) return;
    const { event } = attempt;
    const hold = async (held: boolean) => {
      queue.hold(id, held);
      if (this.#restored.has(id) || this.#saved) await this.#saveQueue();
    };
    let state;
    let current;
    try {
      // CALL-18 addresses main only. An ordinary branch invocation retrieves
      // its receipt by replaying the same key on the same branch.
      if (event.branch !== undefined) {
        const reviewed = event.evidence !== undefined;
        await hold(reviewed);
        return { kind: reviewed ? "unknowable" : "not-applied" } as const;
      }
      state = await query(event);
    } finally {
      current = attempt.finish();
    }
    if (!current || epoch !== this.#epoch) return;
    switch (state.kind) {
      case "admitted":
      case "busy":
      case "rejected":
        await hold(true);
        return state;
      case "unknown":
        await this.settle({ kind: "unknown", clientEventId: id });
        return state;
      case "found":
        if (state.outcome.clientEventId !== id) {
          throw new TypeError("Mismatched receipt");
        }
        await this.settle(state.outcome);
        return state.outcome;
      case "not-recorded":
        if (
          event.createdAtMs > state.trimmedBeforeMs ||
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
        await hold(true);
        return { kind: "outside-retry-window" } as const;
    }
  }

  /**
   * Sends all saved events once per connection and returns the next retry
   * time. A page whose host sends the new events itself uses this, so no limit
   * covers both.
   */
  replay(send: (bytes: Bytes) => boolean, now = Date.now()) {
    if (!this.#loaded) throw new Error("Load the queue before replay");
    return this.#queue.flush(now, new Map(), send, {
      only: this.#restored,
      limit: Infinity,
    });
  }

  /** Forgets which events the lost connection carried. */
  disconnected(): void {
    this.#queue.disconnected();
  }

  /** Makes unsettled retries ready on the next authenticated connection. */
  reconnect(): void {
    this.nextSession();
    this.#queue.uncertain();
    this.#queue.resend();
  }

  /** Lets a new session ask about the actions that the last one left unclear. */
  nextSession(): void {
    this.#queue.nextSession();
  }

  /** Forgets a send that failed in the page, before it is settled. */
  unsent(id: string): void {
    this.#queue.unsent(id);
  }

  /** Removes terminal receipts and rejected dependencies, retaining busy events. */
  async settle(outcome: EventOutcome, now = Date.now()) {
    const id = outcome.clientEventId;
    const known = this.#queue.spaceFor(id) !== undefined;
    const before = this.actions;
    this.#queue.settle([outcome], now);
    for (const { clientEventId } of before) {
      if (clientEventId === id) continue;
      if (this.#queue.spaceFor(clientEventId) !== undefined) continue;
      this.#dropped?.(clientEventId);
    }
    if (!known) return;
    // The journal keeps an event until its answer is final.
    if (outcome.kind === "busy" || outcome.kind === "unknown") return;
    if (this.#restored.delete(id) || this.#saved) {
      await this.#saveQueue();
    }
  }

  /**
   * Sends both restored and new actions when the journal owns transmission.
   * `closing` is the number of subscriptions a closing tab then releases.
   */
  flush(send: (bytes: Bytes) => boolean, now: number, closing?: number) {
    const limit = closing === undefined ? EVENT_WINDOW : LAST_WINDOW - closing;
    return this.#queue.flush(now, new Map(), send, { limit });
  }

  /** Stops status checks when the authenticated session ends. */
  stopRecovery() {
    this.#epoch++;
    this.#cancelCheck?.();
  }

  /**
   * Checks receipts serially. An action that the server is still running is
   * asked about again and not sent. The actions of a space that cannot answer
   * now wait for it, and those of the other spaces go on.
   */
  async resume(
    query: Parameters<PendingEventsStore["recover"]>[1] | undefined,
    settled: (outcome: EventOutcome, problem?: RecoveryProblem) => void,
    flush: () => void,
    report: (error: unknown) => void,
    subscribing?: () => Promise<unknown> | undefined,
  ) {
    this.stopRecovery();
    const epoch = this.#epoch;
    const { ids, unsent } = this.#queue.recoveryIds(this.#restored, !!query);
    this.#queue.resend();
    const later = new Map<string, number>();
    // When each space that cannot answer is asked again.
    const closed = new Map<string, number>();
    const check = async (ids: string[]) => {
      for (const id of ids) {
        if (epoch !== this.#epoch) return;
        // A later lookup can belong to a view that joined during this pass.
        // While it subscribes, the connection can close or change again.
        for (;;) {
          const views = subscribing?.();
          if (!views) break;
          await views;
          if (epoch !== this.#epoch) return;
        }
        const space = this.#queue.spaceFor(id);
        const opens = space === undefined ? undefined : closed.get(space);
        if (opens !== undefined && opens > Date.now() && !unsent.has(id)) {
          later.set(id, opens);
          continue;
        }
        const result = unsent.has(id)
          ? { kind: "fresh-gesture-required" } as const
          : query
          ? await this.recover(id, query)
          : { kind: "unknowable" } as const;
        if (!result || epoch !== this.#epoch) continue;
        switch (result.kind) {
          case "admitted":
            later.set(id, Date.now() + ADMITTED_MS);
            break;
          case "busy": {
            const at = Date.now() + result.retryAfterMs;
            later.set(id, at);
            if (space !== undefined) closed.set(space, at);
            break;
          }
          case "not-applied":
            break;
          case "unknown":
            settled({ kind: "unknown", clientEventId: id });
            break;
          case "fresh-gesture-required":
          case "unknowable":
          case "outside-retry-window":
          case "rejected": {
            const problem = result.kind === "rejected"
              ? result.reason.class
              : result.kind === "outside-retry-window"
              ? "unknowable"
              : result.kind;
            const outcome = recoveryRejection(id, problem);
            await this.settle(outcome);
            settled(outcome, problem);
            break;
          }
          case "committed":
          case "undisclosed":
          case "refused":
          case "fault":
          case "plan-changed":
            // A found receipt has already retired the invocation.
            settled(result);
            break;
        }
      }
      if (epoch !== this.#epoch) return;
      flush();
      if (!later.size) return;
      let next = Infinity;
      for (const at of later.values()) next = Math.min(next, at);
      this.#cancelCheck = browserFrameScheduler.delay(() => {
        const due = [...later].flatMap(([id, at]) => at <= next ? [id] : []);
        for (const id of due) later.delete(id);
        check(due).catch(report);
      }, Math.max(0, next - Date.now()));
    };
    await check(ids);
  }

  #saveQueue() {
    return this.#write(
      this.#queue.snapshot().filter((action) =>
        !this.#forgetting.has(action.clientEventId) &&
        (this.#saved || this.#restored.has(action.clientEventId))
      ),
    );
  }

  #write(records: ReturnType<PendingEvents["snapshot"]>) {
    return this.#serialize(() =>
      (this.#storage ?? binaryRecords()).write(
        this.#key,
        records.length ? records : undefined,
      )
    );
  }

  /** A save that started before a handoff must finish before its removal. */
  #serialize(write: () => unknown) {
    this.#writing = this.#writing.then(write, write);
    return this.#writing;
  }
}
