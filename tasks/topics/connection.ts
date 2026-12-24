/** Keeps a full-screen view on the board while sessions come and go. */

import { delay } from "@std/async/delay";
import { Semaphore } from "@std/async/unstable-semaphore";

import { type Board, messageOf } from "./board.ts";
import { CfFailure, type Session } from "./session.ts";

/** The longest wait between connections that keep failing, before jitter. */
const LONGEST_WAIT_MS = 60_000;

/**
 * How many follows may be waiting for their first reply at once. The server
 * ends a session with more than 32 unanswered requests, and every follow
 * starts again at once on a new session.
 */
const STARTING = 8;

/**
 * How many milliseconds to wait before opening a new connection after `error`,
 * or `undefined` when a new connection cannot help. The wait follows whatever
 * the server asked for. It is chosen at random from the upper half of a range
 * that doubles from 1 to 60 seconds with each `attempt`, the connections that
 * have failed in a row, so that clients of one server do not return together.
 * A server that cannot be reached is retried only once following has
 * `started`.
 */
export function reconnection(
  error: unknown,
  started: boolean,
  attempt: number,
) {
  if (!(error instanceof CfFailure)) return;
  const { status, reason, retry_after_ms: after } = error.reply;
  const transient = status === "closing"
    ? reason === "restart" || reason === "expired"
    : status === "refused"
    ? reason === "unavailable"
    : status === "unreachable" && started;
  if (!transient) return;
  const range = Math.min(1000 * 2 ** attempt, LONGEST_WAIT_MS);
  return Math.round(
    (typeof after === "number" ? after : 0) +
      range * (1 + Math.random()) / 2,
  );
}

/** `error` and the `wait` in milliseconds that follows it, for a person. */
export function retrying(error: unknown, wait: number) {
  return messageOf(error) + " Reconnecting in " + (wait / 1000).toFixed(1) +
    " s.";
}

type Opened =
  & Pick<Session, "board" | "connected" | "read" | "request" | "follow">
  & { [Symbol.asyncDispose](): Promise<void> };

/**
 * A session that is replaced whenever its connection is lost. Follows start
 * again on the new session, each from a whole first window, and reads are made
 * again. Any other request waits for a session that has a connection, and is
 * then sent once, since it may have arrived.
 */
export class Connection {
  readonly #open: () => Opened;
  readonly #report: (problem?: string) => void;
  readonly #ended = new AbortController();
  readonly #starting = new Semaphore(STARTING);
  #session: Opened;

  /** Settles once a new session replaces `#session`, whose connection is lost. */
  #replacing: Promise<void> | undefined;

  /** How many connections have been lost since the board last answered. */
  #lost = 0;

  /**
   * A connection whose sessions `open` opens. It calls `report` with the
   * problem and the wait each time a connection is lost, and with nothing once
   * the board answers again.
   */
  constructor(open: () => Opened, report: (problem?: string) => void) {
    this.#open = open;
    this.#report = report;
    this.#session = open();
  }

  get board(): Board {
    return this.#session.board;
  }

  async read(...args: Parameters<Session["read"]>) {
    for (;;) {
      const session = await this.#current();
      try {
        const reply = await session.read(...args);
        this.#answered(session);
        return reply;
      } catch (error) {
        await this.#replace(session, error);
      }
    }
  }

  async request(request: Record<string, unknown>) {
    const session = await this.#connected();
    try {
      const reply = await session.request(request);
      this.#answered(session);
      return reply;
    } catch (error) {
      this.#replace(session, error).catch(() => {});
      throw error;
    }
  }

  follow(...args: Parameters<Session["follow"]>) {
    return ReadableStream.from(this.#replies(args));
  }

  async [Symbol.asyncDispose]() {
    const replacing = this.#replacing !== undefined;
    this.#ended.abort();
    // A session being replaced is closed already.
    if (!replacing) await this.#session[Symbol.asyncDispose]();
  }

  async *#replies(args: Parameters<Session["follow"]>) {
    for (;;) {
      let permit: Disposable | undefined = await this.#starting.acquire();
      try {
        const session = await this.#current();
        try {
          for await (const reply of session.follow(...args)) {
            permit?.[Symbol.dispose]();
            permit = undefined;
            this.#answered(session);
            yield reply;
          }
          return;
        } catch (error) {
          await this.#replace(session, error);
        }
      } finally {
        permit?.[Symbol.dispose]();
      }
    }
  }

  /** The session in use, once any replacement under way is made. */
  async #current() {
    await this.#replacing;
    return this.#session;
  }

  /** The session in use, once it has a connection. */
  async #connected() {
    for (;;) {
      const session = await this.#current();
      try {
        await session.connected();
        return session;
      } catch (error) {
        await this.#replace(session, error);
      }
    }
  }

  /** Notes that the board answered on `session`. */
  #answered(session: Opened) {
    if (
      this.#lost === 0 || session !== this.#session ||
      this.#replacing !== undefined
    ) return;
    this.#lost = 0;
    this.#report();
  }

  /**
   * Returns once another session has replaced `session`, on which `error`
   * ended a request. Throws `error` when a new connection cannot help, or this
   * is closed.
   */
  async #replace(session: Opened, error: unknown) {
    if (this.#ended.signal.aborted) throw error;
    if (session !== this.#session) return;
    if (this.#replacing === undefined) {
      const wait = reconnection(error, true, this.#lost);
      if (wait === undefined) throw error;
      this.#lost++;
      this.#report(retrying(error, wait));
      // Closing waits for the session's outstanding requests, which nothing
      // here has to wait for.
      session[Symbol.asyncDispose]().catch(() => {});
      this.#replacing = delay(wait, { signal: this.#ended.signal })
        .then(() => {
          this.#session = this.#open();
        })
        .finally(() => {
          this.#replacing = undefined;
        });
    }
    await this.#replacing;
  }
}
