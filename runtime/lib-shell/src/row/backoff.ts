/** Intervals between attempts to reach a server. */

import { ServerUnavailable } from "../../../client/src/driver/connection.ts";

export { ServerUnavailable };

/** The longest wait before an attempt, in milliseconds. */
const LONGEST = 10_000;

/** The longest delay of a timer. A longer one would end at once. */
const LONGEST_TIMER = 2 ** 31 - 1;

/** A connection that lasted this long was not part of a failing series. */
const LASTED = 30_000;

/**
 * Spaces out attempts to connect. A connection that closes soon after it
 * opened counts as a failed attempt. Each interval is up to half longer at
 * random, so that clients that lost one server return at different times.
 */
export class Backoff {
  readonly #now: () => number;
  readonly #random: () => number;
  #delay = 0;
  #started?: number;

  /**
   * Constructs an instance that reads the time in milliseconds from `now`,
   * and numbers from 0 up to 1 from `random`.
   */
  constructor(now = () => performance.now(), random = Math.random) {
    this.#now = now;
    this.#random = random;
  }

  /**
   * Returns how long to wait before the next attempt, and counts it. The
   * interval is not shorter than `least`, which the server asked for.
   */
  next(least = 0): number {
    const now = this.#now();
    const again = this.#started !== undefined && now - this.#started < LASTED;
    this.#delay = again ? Math.min(LONGEST, this.#delay * 2 || 250) : 0;
    this.#delay = Math.max(this.#delay, least);
    const wait = Math.min(
      LONGEST_TIMER,
      Math.round(this.#delay * (1 + this.#random() / 2)),
    );
    this.#started = now + wait;
    return wait;
  }
}

/**
 * Returns what `open` opens. While the server says that it is unavailable, it
 * calls `pause` with the time to wait and opens again, until `wanted` returns
 * false.
 */
export async function whenAvailable<T>(
  open: () => Promise<T>,
  wanted: () => boolean = () => true,
  pause: (ms: number) => Promise<void> = (ms) =>
    new Promise((resolve) => setTimeout(resolve, ms)),
): Promise<T> {
  const backoff = new Backoff();
  backoff.next();
  while (true) {
    try {
      return await open();
    } catch (error) {
      if (!(error instanceof ServerUnavailable) || !wanted()) throw error;
      await pause(backoff.next(error.retryAfterMs));
      if (!wanted()) throw error;
    }
  }
}
