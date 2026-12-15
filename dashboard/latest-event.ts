/**
 * Follows a stream of server-sent events, each of which carries the whole of
 * what the stream describes as it then stands, as the first event of a
 * connection does. So the newest event is all there is to keep, and a
 * connection that ends can be replaced without losing anything.
 *
 * A connection whose far end has gone can stay open and carry nothing, so a
 * stream is expected to carry something, such as a comment, more often than
 * every `QUIET_MS`.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";

/** How long a connection can carry nothing before it is replaced. */
export const QUIET_MS = 60_000;

/**
 * How long after one connection was opened the next may be. Whoever is told of
 * a change may call `follow()` at once, and a stream can end or fail as soon as
 * it is opened.
 */
export const REOPEN_MS = 20_000;

/** Opens the stream, until the signal ends the connection. */
export type OpenStream = (signal: AbortSignal) => Promise<Response>;

/** The newest event of a stream, or why there is none. */
export class LatestEvent {
  #open: OpenStream;
  #changed: () => void;
  #connection: AbortController | undefined;
  #openedAt = -Infinity;

  /**
   * When `data` was last known to be current, or, while there is none, when the
   * connection was opened.
   */
  #heardAt = 0;

  #data: string | undefined;
  #problem: string | undefined;

  /**
   * Constructs an instance which opens its connections through `open`, and
   * calls `changed` whenever `data` or `problem` changes. Nothing is opened
   * until `follow()` is called.
   */
  constructor(open: OpenStream, changed: () => void) {
    this.#open = open;
    this.#changed = changed;
  }

  /**
   * The newest event's data, or `undefined` while the stream cannot be read.
   * Once a connection ends, this stays until the next one carries an event or
   * fails, or until `follow()` finds that nothing has renewed it for
   * `QUIET_MS`.
   */
  get data(): string | undefined {
    return this.#data;
  }

  /**
   * Why the stream cannot be read, or `undefined` while it can be, or before
   * the first connection has either carried an event or failed.
   */
  get problem(): string | undefined {
    return this.#problem;
  }

  /**
   * Opens a connection unless one is opening or open, and replaces one that
   * has carried nothing for `QUIET_MS`, or that has brought no event by the
   * time `data` is that old. Does nothing within `REOPEN_MS` of opening the last one. To be called regularly,
   * since a connection is opened only here.
   */
  follow(): void {
    const now = Date.now();
    const silent = this.#connection !== undefined;
    if (
      now - this.#openedAt < REOPEN_MS ||
      silent && now - this.#heardAt < QUIET_MS
    ) return;
    this.#openedAt = now;
    this.close();
    if (silent) this.#fail("timed out");
    void this.#hear();
  }

  /** Ends the connection, if there is one, and leaves `data` as it is. */
  close(): void {
    this.#connection?.abort();
    this.#connection = undefined;
  }

  /**
   * Helper for `follow()`, which opens a connection and reads it until it ends
   * or is replaced.
   */
  async #hear(): Promise<void> {
    const connection = this.#connection = new AbortController();
    if (this.#data === undefined) this.#heardAt = Date.now();
    let spoke = false;
    const held = () => this.#connection === connection;
    let problem = "the stream ended";
    try {
      const response = await this.#open(connection.signal);
      if (!response.ok || response.body === null) {
        await response.body?.cancel();
        throw new Error(`HTTP ${response.status}`);
      }
      const data: string[] = [];
      for await (const line of linesOf(response.body)) {
        if (!held()) return;
        if (line.startsWith("data:")) {
          data.push(line.slice("data:".length).replace(/^ /, ""));
        } else if (line === "" && data.length > 0) {
          spoke = true;
          this.#data = data.splice(0).join("\n");
          this.#problem = undefined;
          this.#changed();
        }
        if (spoke) this.#heardAt = Date.now();
      }
    } catch (error) {
      problem = describeFailure(error);
    }
    if (!held()) return;
    this.#connection = undefined;
    if (!spoke) this.#fail(problem);
  }

  /**
   * Records that the stream cannot be read because of `problem`, unless that
   * is what was wrong already.
   */
  #fail(problem: string): void {
    if (this.#data === undefined && this.#problem === problem) return;
    this.#data = undefined;
    this.#problem = problem;
    this.#changed();
  }
}

/** Yields each line of `body` as it is completed, without its line ending. */
async function* linesOf(
  body: ReadableStream<Uint8Array<ArrayBuffer>>,
): AsyncGenerator<string> {
  let rest = "";
  for await (const text of body.pipeThrough(new TextDecoderStream())) {
    // A carriage return that ends the text may be half of a line ending.
    const lines = (rest + text).split(/\r\n|\n|\r(?!$)/);
    rest = lines.pop() ?? "";
    yield* lines;
  }
}
