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
  #least = 0;
  #started?: number;

  /** Constructs an instance that reads the time in milliseconds from `now`. */
  constructor(now = () => performance.now()) {
    this.#now = now;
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
    const again = this.#started !== undefined &&
      (!opened || now - this.#started < LASTED);
    this.#delay = again ? Math.min(LONGEST, this.#delay * 2 || 250) : 0;
    const wait = Math.max(this.#delay, this.#least);
    this.#least = 0;
    this.#started = now + wait;
    return wait;
  }
}
