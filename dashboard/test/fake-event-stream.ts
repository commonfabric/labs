/**
 * A stream of server-sent events that a test drives by hand, for what follows
 * one through `LatestEvent`.
 */

import type { OpenStream } from "../latest-event.ts";

/** One connection that was opened, from the server's end. */
export interface FakeConnection {
  /** What ends the connection from the reader's end. */
  readonly signal: AbortSignal;

  /** Answers with a stream that carries what `send()` is given. */
  accept(): void;

  /** Answers with `status`, and no stream. */
  refuse(status: number): void;

  /** Fails to connect. */
  fail(message: string): void;

  /** Sends `text`, as it stands, down the stream. */
  send(text: string): void;

  /** Ends the stream. */
  end(): void;
}

/** A server whose every connection is answered by the test. */
export class FakeEventStream {
  #connections: FakeConnection[] = [];

  /** Every connection opened, oldest first. */
  get connections(): readonly FakeConnection[] {
    return this.#connections;
  }

  /** The newest connection. */
  get latest(): FakeConnection {
    const connection = this.#connections.at(-1);
    if (connection === undefined) throw new Error("nothing connected");
    return connection;
  }

  /** Opens a connection, as `fetch()` would. */
  readonly open: OpenStream = (signal) => {
    const answer = Promise.withResolvers<Response>();
    const { readable, writable } = new TransformStream<
      Uint8Array<ArrayBuffer>,
      Uint8Array<ArrayBuffer>
    >(undefined, { highWaterMark: 100 }, { highWaterMark: 100 });
    const writer = writable.getWriter();
    const abort = () => {
      answer.reject(signal.reason);
      writer.abort(signal.reason).catch(() => {});
    };
    signal.addEventListener("abort", abort, { once: true });
    this.#connections.push({
      signal,
      accept: () => answer.resolve(new Response(readable)),
      refuse: (status) => answer.resolve(new Response("No.", { status })),
      fail: (message) => answer.reject(new TypeError(message)),
      send: (text) => void writer.write(new TextEncoder().encode(text)),
      end: () => void writer.close(),
    });
    return answer.promise;
  };
}
