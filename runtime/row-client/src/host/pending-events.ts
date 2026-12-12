/** Ordered retention and retransmission of core-produced events. */

import {
  type Bytes,
  encodeMessage,
  type EventMessage,
  type EventOutcome,
} from "../protocol/mod.ts";

interface Pending {
  readonly subId: number;
  readonly space: string;
  readonly dependencies: readonly string[];
  readonly bytes: Bytes;
  sent: boolean;
  retryAt?: number;
}

/** Tracks unacknowledged events and their transmission state for one session. */
export class PendingEvents {
  readonly #events = new Map<string, Pending>();
  #replaying = false;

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
      bytes: encodeMessage(event),
      sent: false,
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
      if (outcome.kind === "busy") {
        pending.retryAt = Math.max(
          pending.retryAt ?? 0,
          now + outcome.retryAfterMs,
        );
      } else {
        removed.add(outcome.clientEventId);
        if (outcome.kind !== "committed") failed.add(outcome.clientEventId);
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
      if (removed.has(id) || failed.has(id)) {
        this.#events.delete(id);
        continue;
      }
      if (pending.retryAt !== undefined) retrying.add(pending.space);
      if (retrying.has(pending.space)) pending.sent = false;
    }
    return reload;
  }

  /** Marks all outstanding events for retransmission. */
  resend(): void {
    this.#replaying = true;
    for (const pending of this.#events.values()) pending.sent = false;
  }

  /** Drops the events and retry deadlines owned by a retired view. */
  retire(subId: number): void {
    for (const [id, pending] of this.#events) {
      if (pending.subId === subId) this.#events.delete(id);
    }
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
      const space = pending.space;
      if (pending.sent || waiting.has(space)) continue;
      if (pausedSpaces.has(space)) {
        if (this.#replaying) return nextRetry;
        continue;
      }
      if (pending.retryAt !== undefined && pending.retryAt > now) {
        if (this.#replaying) return pending.retryAt;
        waiting.add(space);
        nextRetry = Math.min(nextRetry ?? Infinity, pending.retryAt);
        continue;
      }
      if (!send(pending.bytes)) return nextRetry;
      pending.sent = true;
      pending.retryAt = undefined;
    }
    this.#replaying = false;
    return nextRetry;
  }

  /** Drops the session's cached events. */
  clear(): void {
    this.#events.clear();
  }
}
