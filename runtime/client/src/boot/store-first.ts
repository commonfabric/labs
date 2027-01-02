/** Sends the messages of a page in order, each event after it is stored. */

/** A message in its wire form. */
type Message = Uint8Array<ArrayBuffer>;

/** The most messages that can wait. */
const capacity = 256;

/** What a page supplies to send its messages. */
export interface StoreFirstOptions {
  /** Stores the events without an answer. It resolves also when it fails. */
  readonly store: () => Promise<
    { readonly saved: true } | {
      readonly saved: false;
      readonly error: unknown;
    }
  >;

  /** Receives the error of a store that failed. */
  readonly onError: (error: unknown) => void;

  /** Gives a message to the connection. False means that none is open. */
  readonly transmit: (bytes: Message) => boolean;
}

/**
 * Holds each event, and every message after it, until the event is stored and
 * the connection is open. After a failure to store, the messages go out without
 * a stored copy. While the store does not answer, they wait until the page
 * closes.
 */
export class StoreFirst {
  readonly #options: StoreFirstOptions;
  #waiting: Message[] = [];
  #storing: Promise<void> | undefined;

  constructor(options: StoreFirstOptions) {
    this.#options = options;
  }

  /**
   * Sends a message, or lets it wait. False means that it did neither. An event
   * is stored in each case.
   */
  send(bytes: Message, isEvent: boolean): boolean {
    if (isEvent) this.store();
    if (!this.#storing && this.#options.transmit(bytes)) return true;
    if (this.#waiting.length >= capacity) return false;
    this.#waiting.push(bytes);
    return true;
  }

  /**
   * Stores the events as they are now, as after a change to one of them. The
   * messages wait for it, and so does a page that closes.
   */
  store(): void {
    const current = this.#options.store().then((result) => {
      if (!result.saved) this.#options.onError(result.error);
      // A later event is not stored yet. The messages before it wait with it.
      if (this.#storing !== current) return;
      this.#storing = undefined;
      this.#release();
    });
    this.#storing = current;
  }

  /** Sends what waits for the connection, once it is open. */
  opened(): void {
    if (!this.#storing) this.#release();
  }

  /** Forgets the messages that wait, when their session has ended. */
  drop(): void {
    this.#waiting = [];
  }

  /**
   * Sends the messages that wait without their stored copy, because the page
   * can end before the store answers. Resolves when the store has answered.
   */
  async close(): Promise<void> {
    const storing = this.#storing;
    this.#storing = undefined;
    this.#release();
    await storing;
  }

  #release(): void {
    const sent = this.#waiting.findIndex((bytes) =>
      !this.#options.transmit(bytes)
    );
    this.#waiting = sent < 0 ? [] : this.#waiting.slice(sent);
  }
}
