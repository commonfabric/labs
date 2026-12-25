/** Repeats a request that the server could not answer yet. */

import type { EventMessage, EventOutcome } from "@commonfabric/client/protocol";

import { DirectoryBusy, type RowDriver } from "./device-identity.ts";

/**
 * How long a request is repeated once the server could not answer it. A parked
 * space can take more than ten seconds to load from object storage, and a
 * server waits up to five seconds for another server's instance before it
 * answers (XSPACE-66). Giving up early is safe, because a space action resumes
 * from Home under the same event IDs.
 */
export const SETTLE_BUDGET_MS = 30_000;
const FIRST_DELAY_MS = 250;
const LONGEST_DELAY_MS = 2_000;

/**
 * Asks again until `delay` finds an answer that settles the request, and
 * returns that answer. The budget runs from the first answer that did not. Once
 * it is spent, this returns the last answer it got, so that a caller handles a
 * lasting failure as it would a first one.
 *
 * `delay` returns the server's hint in milliseconds, zero if it gave none, or
 * `undefined` for an answer that asking again would not change.
 */
async function settled<T>(
  ask: () => Promise<T>,
  delay: (answer: T) => number | undefined,
  budgetMs: number,
): Promise<T> {
  let deadline: number | undefined;
  for (let backoff = FIRST_DELAY_MS;; backoff *= 2) {
    const answer = await ask();
    const hint = delay(answer);
    if (hint === undefined) return answer;
    deadline ??= Date.now() + budgetMs;
    const wait = Math.min(hint || backoff, LONGEST_DELAY_MS);
    if (Date.now() + wait >= deadline) return answer;
    await new Promise((resolve) => setTimeout(resolve, wait));
  }
}

/**
 * Sends one event until the server settles it. Every attempt carries the same
 * event ID, so the event commits at most once. Throws if the server is still
 * too busy to look up what the event needs once the budget is spent.
 *
 * An event is unsettled if the server was busy, could not read an instance on
 * another server in time, or cannot run the plan of the target. A `refused`
 * receipt is final even where its reason is `unavailable`, because the server
 * recorded it under the event ID.
 */
export function invokeSettled(
  driver: Pick<RowDriver, "invoke">,
  event: EventMessage,
  budgetMs = SETTLE_BUDGET_MS,
): Promise<EventOutcome> {
  return settledLookup(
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
 * Asks again as `settled` does, also while the server is too busy to look
 * anything up. Throws if it is still too busy once the budget is spent.
 */
async function settledLookup<T>(
  ask: () => Promise<T>,
  delay: (answer: T) => number | undefined,
  budgetMs: number,
): Promise<T> {
  const answer = await settled(
    async () => {
      try {
        return await ask();
      } catch (error) {
        if (error instanceof DirectoryBusy) return error;
        throw error;
      }
    },
    (answer) => answer instanceof DirectoryBusy ? 0 : delay(answer),
    budgetMs,
  );
  if (answer instanceof DirectoryBusy) throw answer;
  return answer;
}

/**
 * Resolves an address, waiting while its space is moving or waking and while
 * the server is too busy to look it up. Throws if the server is still too busy
 * once the budget is spent.
 */
export function resolveSettled(
  driver: Pick<RowDriver, "resolve">,
  address: string,
  budgetMs = SETTLE_BUDGET_MS,
): ReturnType<RowDriver["resolve"]> {
  return settledLookup(
    () => driver.resolve(address),
    (target) => target.kind === "unavailable" ? target.retryAfterMs : undefined,
    budgetMs,
  );
}

/**
 * Repeats any other lookup while the server is too busy to answer it. Throws if
 * the server is still too busy once the budget is spent.
 */
export function lookupSettled<T>(
  ask: () => Promise<T>,
  budgetMs = SETTLE_BUDGET_MS,
): Promise<T> {
  return settledLookup(ask, () => undefined, budgetMs);
}

/** Reads an instance's interface as `lookupSettled` does. */
export function describeSettled(
  driver: Pick<RowDriver, "describe">,
  instance: string,
  budgetMs = SETTLE_BUDGET_MS,
): ReturnType<RowDriver["describe"]> {
  return lookupSettled(() => driver.describe(instance), budgetMs);
}
