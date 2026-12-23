/** Repeats a request that the server could not answer yet. */

import type { EventMessage, EventOutcome } from "@commonfabric/client/protocol";

import { DirectoryBusy, type RowDriver } from "./device-identity.ts";

/**
 * How long a request is repeated. A server already waits up to five seconds
 * for another server's instance before it answers (XSPACE-66). Giving up early
 * is safe, because a space action resumes from Home under the same event IDs.
 */
const BUDGET_MS = 15_000;
const FIRST_DELAY_MS = 250;
const LONGEST_DELAY_MS = 2_000;

/**
 * Asks again until `delay` finds an answer that settles the request, and
 * returns that answer. Once the budget is spent, it returns the last answer it
 * got, so that a caller handles a lasting failure as it would a first one.
 *
 * `delay` returns the server's hint in milliseconds, zero if it gave none, or
 * `undefined` for an answer that asking again would not change.
 */
async function settled<T>(
  ask: () => Promise<T>,
  delay: (answer: T) => number | undefined,
  budgetMs: number,
): Promise<T> {
  const deadline = Date.now() + budgetMs;
  for (let backoff = FIRST_DELAY_MS;; backoff *= 2) {
    const answer = await ask();
    const hint = delay(answer);
    if (hint === undefined) return answer;
    const wait = Math.min(hint || backoff, LONGEST_DELAY_MS);
    if (Date.now() + wait >= deadline) return answer;
    await new Promise((resolve) => setTimeout(resolve, wait));
  }
}

/**
 * Sends one event until the server settles it. Every attempt carries the same
 * event ID, so the event commits at most once.
 *
 * An event is unsettled if the server was busy or could not read an instance
 * on another server in time. A `refused` receipt is final even where its
 * reason is `unavailable`, because the server recorded it under the event ID.
 */
export function invokeSettled(
  driver: Pick<RowDriver, "invoke">,
  event: EventMessage,
  budgetMs = BUDGET_MS,
): Promise<EventOutcome> {
  return settled(
    () => driver.invoke(event),
    (outcome) =>
      outcome.kind === "busy"
        ? outcome.retryAfterMs
        : outcome.kind === "rejected" && outcome.reason.class === "unavailable"
        ? 0
        : undefined,
    budgetMs,
  );
}

/**
 * Resolves an address, waiting while its space is moving or waking and while
 * the server is too busy to look it up. Throws if the server is still too busy
 * once the budget is spent.
 */
export async function resolveSettled(
  driver: Pick<RowDriver, "resolve">,
  address: string,
  budgetMs = BUDGET_MS,
): ReturnType<RowDriver["resolve"]> {
  const target = await settled(
    () =>
      driver.resolve(address).catch((error: unknown) => {
        if (error instanceof DirectoryBusy) return error;
        throw error;
      }),
    (target) =>
      target instanceof DirectoryBusy
        ? 0
        : target.kind === "unavailable"
        ? target.retryAfterMs
        : undefined,
    budgetMs,
  );
  if (target instanceof DirectoryBusy) throw target;
  return target;
}
