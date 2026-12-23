/** A reproducible random sequence for generated tests. */
export class Random {
  #state: number;

  /** Equal seeds give equal sequences. */
  constructor(seed: number) {
    this.#state = Math.imul(seed, 0x9e3779b1) | 0;
  }

  /** Draws a number at least 0 and below 1. */
  next(): number {
    // Mulberry32.
    this.#state = (this.#state + 0x6d2b79f5) | 0;
    let mixed = Math.imul(this.#state ^ (this.#state >>> 15), 1 | this.#state);
    mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 2 ** 32;
  }

  /** Draws whether an event of the given probability happens. */
  chance(probability: number): boolean {
    return this.next() < probability;
  }

  /** Draws an integer at least 0 and below `limit`. */
  integer(limit: number): number {
    return Math.floor(this.next() * limit);
  }

  /** Draws one of the choices. */
  pick<T>(choices: readonly T[]): T {
    return choices[this.integer(choices.length)];
  }

  /** Makes an array of at most `limit` draws. */
  list<T>(limit: number, draw: () => T): T[] {
    return Array.from({ length: this.integer(limit + 1) }, draw);
  }
}
