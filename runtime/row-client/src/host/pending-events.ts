/** Ordered retention and retransmission of core-produced events. */

import {
  type Bytes,
  encodeMessage,
  type EventMessage,
  type EventOutcome,
} from "../protocol/mod.ts";

/** Event identity and dependencies retained until settlement. */
interface Pending {
  /** Subscription that produced the event. */
  readonly subId: number;

  /** Space where the server evaluates the event. */
  readonly space: string;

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

  /** Earliest time the server permits another attempt. */
  retryAt?: number;
}

/** Tracks unacknowledged events and their transmission state for one session. */
export class PendingEvents {
  readonly #events = new Map<string, Pending>();
  #replaying = false;

  /** Returns the target space of an event retained for settlement. */
  spaceFor(clientEventId: string): string | undefined {
    return this.#events.get(clientEventId)?.space;
  }

  /** Retains the canonical copy of an event the core has produced. */
  add(subId: number, event: EventMessage): void {
    const id = event.clientEventId;
    if (this.#events.has(id) || event.dependencies.includes(id)) {
      throw new TypeError("Invalid pending event identity");
    }
    this.#events.set(id, {
      subId,
      space: event.space,
      dependencies: [...event.dependencies],
      outstandingSends: 0,
      transmission: {
        bytes: encodeMessage(event),
        sent: false,
      },
    });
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
        if (outcome.kind === "plan-changed") {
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
      if (!transmission || transmission.sent || waiting.has(space)) continue;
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
