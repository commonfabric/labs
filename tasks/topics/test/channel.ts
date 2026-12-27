/** A stream a test pushes values into, as a live view delivers them. */

/**
 * Values pushed one at a time to whoever iterates, until `signal` aborts or
 * the stream is ended.
 */
export class Channel<T> implements AsyncIterable<T> {
  #queue: T[] = [];
  #wake = Promise.withResolvers<void>();
  #signal: AbortSignal;
  #ended = false;
  constructor(signal: AbortSignal) {
    this.#signal = signal;
    signal.addEventListener("abort", () => this.#wake.resolve());
  }
  get aborted() {
    return this.#signal.aborted;
  }
  push(value: T) {
    this.#queue.push(value);
    this.#wake.resolve();
  }
  /** Ends the stream once what was pushed is taken. */
  end() {
    this.#ended = true;
    this.#wake.resolve();
  }
  async *[Symbol.asyncIterator]() {
    for (;;) {
      if (this.#signal.aborted) return;
      const next = this.#queue.shift();
      if (next !== undefined) {
        yield next;
        continue;
      }
      if (this.#ended) return;
      await this.#wake.promise;
      this.#wake = Promise.withResolvers();
    }
  }
}
