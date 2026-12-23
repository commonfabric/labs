/** Intervals between attempts to reach a server. */

/** The longest wait before an attempt, in milliseconds. */
const LONGEST = 10_000;

/** A connection that lasted this long was not part of a failing series. */
const LASTED = 30_000;

/**
 * Spaces out attempts to connect. A connection that closes soon after it
 * opened counts as a failed attempt.
 */
export class Backoff {
  readonly #now: () => number;
  #delay = 0;
  #started?: number;

  /** Constructs an instance that reads the time in milliseconds from `now`. */
  constructor(now = () => performance.now()) {
    this.#now = now;
  }

  /** Returns how long to wait before the next attempt, and counts it. */
  next(): number {
    const now = this.#now();
    const again = this.#started !== undefined && now - this.#started < LASTED;
    this.#delay = again ? Math.min(LONGEST, this.#delay * 2 || 250) : 0;
    this.#started = now + this.#delay;
    return this.#delay;
  }
}
