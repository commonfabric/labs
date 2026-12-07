/**
 * Tells the thread that started worker threads when each one's runtime has
 * been torn down, after which nothing of the thread runs again.
 *
 * Neither kind of worker thread says so itself. `terminate()` and the `exit`
 * event of a `node:worker_threads` thread come as the thread is told to end,
 * and Deno releases its Web Locks then too, while a thread in synchronous work
 * runs on to the end of it. A Deno `Worker` releases its Web Locks once it has
 * been torn down (`@commonfabric/platform/worker-lifetime`), but only for a
 * lock it took, which a thread that failed early never did. What does come at
 * teardown, for both kinds, is the closing of the resources the thread's
 * runtime holds. So each thread connects to a loopback port this side listens
 * on and holds the connection open, and the end of that connection is the
 * thread's teardown. The thread names itself with a random token, and a
 * connection with any other token is closed, so another process on the host
 * that connects settles nothing.
 *
 * A thread that stalls for good never reaches its teardown, and its
 * connection stays open for as long as the process runs.
 */

import { getLogger } from "@commonfabric/logger";

const logger = getLogger("thread-teardown");

/** What a thread is handed, to connect with {@link holdTeardownConnection}. */
export type TeardownAddress = {
  /** The loopback port the starting thread listens on. */
  port: number;

  /** The token the thread sends first, which names it to the listener. */
  token: string;
};

/** One thread's watch, from {@link TeardownWatch.expect}. */
export type ExpectedTeardown = {
  /** What the thread connects with. */
  address: TeardownAddress;

  /**
   * Settles once the thread's connection has ended, which is once its runtime
   * has been torn down. Never settles for a thread that never connected, nor
   * once the watch has closed.
   */
  tornDown: Promise<void>;
};

/** The address the watch listens on and threads connect to. */
const LOOPBACK = "127.0.0.1";

/** A token's length: a UUID's, which is what {@link TeardownWatch} issues. */
const TOKEN_LENGTH = 36;

/**
 * The starting thread's side: one listener, which every thread it watches
 * connects to.
 */
export class TeardownWatch {
  #listener: Deno.TcpListener;
  #expected = new Map<string, () => void>();
  #connections = new Set<Deno.Conn>();
  #closed = false;

  /** A watch over `listener`, which listens on a loopback address. */
  constructor(listener: Deno.TcpListener) {
    this.#listener = listener;
    // The listener's accept stays pending for as long as the watch is open,
    // and is not what keeps the process running.
    this.#listener.unref();
    this.#accept();
  }

  /** Starts watching a thread about to start. */
  expect(): ExpectedTeardown {
    const token = crypto.randomUUID();
    const { promise, resolve } = Promise.withResolvers<void>();
    if (!this.#closed) this.#expected.set(token, resolve);
    return {
      address: { port: this.#listener.addr.port, token },
      tornDown: promise,
    };
  }

  /**
   * Stops watching: closes the listener and every connection, and settles no
   * `tornDown` from here on.
   */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#expected.clear();
    this.#listener.close();
    for (const connection of this.#connections) closeQuietly(connection);
    this.#connections.clear();
  }

  /** Helper for the constructor, which takes connections until the close. */
  async #accept(): Promise<void> {
    for (;;) {
      let connection: Deno.Conn;
      try {
        connection = await this.#listener.accept();
      } catch (error) {
        if (!this.#closed) {
          logger.warn("accept-failed", () => [
            "the thread teardown listener stopped accepting",
            error,
          ]);
        }
        return;
      }
      if (this.#closed) {
        closeQuietly(connection);
        return;
      }
      this.#follow(connection);
    }
  }

  /**
   * Helper for `#accept()`, which reads `connection`'s token, and settles
   * the thread's `tornDown` once the connection ends.
   */
  async #follow(connection: Deno.Conn): Promise<void> {
    this.#connections.add(connection);
    connection.unref();
    let ended: () => void = () => {};
    try {
      const token = await readToken(connection);
      const torn = token === undefined ? undefined : this.#expected.get(token);
      if (torn === undefined) return;
      this.#expected.delete(token!);
      ended = torn;
      // The thread writes nothing after its token, so the first read to
      // return is the end of the connection.
      const rest = new Uint8Array(1);
      while (await connection.read(rest) !== null) {
        // A byte past the token is ignored.
      }
    } catch {
      // A connection that failed has ended too.
    } finally {
      this.#connections.delete(connection);
      closeQuietly(connection);
      if (!this.#closed) ended();
    }
  }

  /** A watch over a port of its own on the loopback address. */
  static open(): TeardownWatch {
    return new TeardownWatch(
      Deno.listen({ hostname: LOOPBACK, port: 0, transport: "tcp" }),
    );
  }
}

/**
 * The thread's side: connects to `address` and holds the connection for the
 * rest of the thread's life, so that it ends with the thread's runtime.
 * Settles once the token is sent. Throws when the connection cannot be made.
 */
export async function holdTeardownConnection(
  address: TeardownAddress,
): Promise<void> {
  const connection = await Deno.connect({
    hostname: LOOPBACK,
    port: address.port,
    transport: "tcp",
  });
  try {
    const token = new TextEncoder().encode(address.token);
    let written = 0;
    while (written < token.length) {
      written += await connection.write(token.subarray(written));
    }
  } catch (error) {
    closeQuietly(connection);
    throw error;
  }
  // Nothing reads from it, so no pending operation keeps the thread's event
  // loop running for it.
  connection.unref();
}

/** Helper for {@link TeardownWatch}, which reads a connection's token. */
async function readToken(connection: Deno.Conn): Promise<string | undefined> {
  const token = new Uint8Array(TOKEN_LENGTH);
  let read = 0;
  while (read < TOKEN_LENGTH) {
    const count = await connection.read(token.subarray(read));
    if (count === null) return undefined;
    read += count;
  }
  return new TextDecoder().decode(token);
}

/** Closes `connection`, which may have been closed already. */
function closeQuietly(connection: Deno.Conn): void {
  try {
    connection.close();
  } catch {
    // Already closed.
  }
}
