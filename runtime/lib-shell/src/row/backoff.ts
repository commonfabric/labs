/** Intervals between attempts to reach a server. */

import { ServerUnavailable } from "../../../client/src/driver/connection.ts";

export { ServerUnavailable };

/** The first and the longest wait of a series, in milliseconds. */
const SHORTEST = 250;
const LONGEST = 10_000;

/** The longest random time that a wait gets in addition. */
const LONGEST_RANDOM = 60_000;

/** The longest delay of a timer. A longer one would end at once. */
const LONGEST_TIMER = 2 ** 31 - 1;

/** A connection that lasted this long was not part of a failing series. */
const LASTED = 30_000;

/**
 * Spaces out the attempts to connect again after a first one, which starts when
 * an instance is constructed (CONN-27). A connection that closes soon after it
 * opened counts as a failed attempt. Each interval is up to twice as long at
 * random, so that clients that lost one server return at different times.
 */
export class Backoff {
  readonly #now: () => number;
  readonly #random: () => number;
  #delay = 0;
  #least = 0;
  #started: number;

  /**
   * Constructs an instance that reads the time in milliseconds from `now`,
   * and numbers from 0 up to 1 from `random`.
   */
  constructor(now = () => performance.now(), random = Math.random) {
    this.#now = now;
    this.#random = random;
    this.#started = now();
  }

  /**
   * Makes the next wait at least `delay` milliseconds long. Of several calls
   * before that wait, the longest delay counts.
   */
  postpone(delay = 0) {
    this.#least = Math.max(this.#least, delay);
  }

  /**
   * Returns how long to wait before the next attempt, and counts it. When
   * `opened` is false, the last connection has shown nothing, and it counts as
   * a failed attempt however long it lasted.
   */
  next(opened = true): number {
    const now = this.#now();
    const again = !opened || now - this.#started <= LASTED;
    this.#delay = again
      ? Math.min(LONGEST, this.#delay * 2 || SHORTEST)
      : SHORTEST;
    const least = Math.max(this.#delay, this.#least);
    const wait = Math.min(
      LONGEST_TIMER,
      Math.round(least + Math.min(least, LONGEST_RANDOM) * this.#random()),
    );
    this.#least = 0;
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
  while (true) {
    try {
      return await open();
    } catch (error) {
      if (!(error instanceof ServerUnavailable) || !wanted()) throw error;
      backoff.postpone(error.retryAfterMs);
      await pause(backoff.next());
      if (!wanted()) throw error;
    }
  }
}
