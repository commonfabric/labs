/** Socket latency for HTTP and WebSocket clients of a runtime server. */

import { delay } from "@std/async/delay";

type TimedChunk = { bytes: Uint8Array; deliverAt: number };

function forward(
  source: Deno.TcpConn,
  destination: Deno.TcpConn,
  oneWayMs: number,
  signal: AbortSignal,
): Promise<void> {
  // Timestamp chunks as they enter the bounded pipeline so that consecutive
  // chunks in one direction can all be in flight at the same time.
  const incoming = new ReadableStream<Uint8Array>({
    async pull(controller) {
      const bytes = new Uint8Array(64 * 1024);
      const read = await source.read(bytes);
      if (read === null) controller.close();
      else controller.enqueue(bytes.subarray(0, read));
    },
  });
  return incoming.pipeThrough(
    new TransformStream<Uint8Array, TimedChunk>(
      {
        transform(bytes, controller) {
          controller.enqueue({
            bytes,
            deliverAt: performance.now() + oneWayMs,
          });
        },
      },
      undefined,
      { highWaterMark: 16 },
    ),
    { signal },
  ).pipeTo(
    new WritableStream<TimedChunk>({
      async write({ bytes, deliverAt }) {
        const remaining = deliverAt - performance.now();
        if (remaining > 0) await delay(Math.ceil(remaining), { signal });
        let written = 0;
        while (written < bytes.length) {
          written += await destination.write(bytes.subarray(written));
        }
      },
      close: () => destination.closeWrite(),
    }),
    { signal },
  );
}

function closeSocket(socket: Deno.TcpConn): void {
  try {
    socket.close();
  } catch (error) {
    if (!(error instanceof Deno.errors.BadResource)) throw error;
  }
}

async function relay(
  client: Deno.TcpConn,
  upstream: Deno.ConnectOptions,
  oneWayMs: number,
  shutdown: AbortSignal,
): Promise<void> {
  let server: Deno.TcpConn | undefined;
  const connection = new AbortController();
  const signal = AbortSignal.any([shutdown, connection.signal]);
  const close = () => {
    closeSocket(client);
    if (server) closeSocket(server);
  };
  signal.addEventListener("abort", close, { once: true });
  try {
    server = await Deno.connect(upstream);
    signal.throwIfAborted();
    server.setNoDelay();
    client.setNoDelay();
    const copy = (source: Deno.TcpConn, destination: Deno.TcpConn) =>
      forward(source, destination, oneWayMs, signal).catch((error) => {
        connection.abort(error);
      });
    await Promise.all([copy(client, server), copy(server, client)]);
  } catch (error) {
    connection.abort(error);
  } finally {
    signal.removeEventListener("abort", close);
    close();
  }
}

/**
 * Listen on loopback, adding half of `roundTripMs` in each direction.
 * A nonzero `listenPort` gives clients a stable proxy address.
 */
export function startDelayProxy(
  upstream: URL,
  roundTripMs: number,
  listenPort = 0,
): Promise<{ url: URL; close(): Promise<void> }> {
  return Promise.resolve().then(() => {
    if (!Number.isFinite(roundTripMs) || roundTripMs < 0) {
      throw new RangeError("Round trip delay must be finite and nonnegative");
    }
    const defaultPort = { "http:": 80, "https:": 443, "ws:": 80, "wss:": 443 };
    const port = defaultPort[upstream.protocol as keyof typeof defaultPort];
    if (port === undefined) throw new Error(`Unsupported URL: ${upstream}`);
    const target = {
      hostname: upstream.hostname.replace(/^\[|\]$/g, ""),
      port: upstream.port === "" ? port : Number(upstream.port),
    };
    const listener = Deno.listen({ hostname: "127.0.0.1", port: listenPort });
    const url = new URL(upstream);
    url.hostname = listener.addr.hostname;
    url.port = String(listener.addr.port);
    const shutdown = new AbortController();
    const active = new Set<Promise<void>>();
    const accept = (async () => {
      for await (const client of listener) {
        const done = relay(client, target, roundTripMs / 2, shutdown.signal);
        active.add(done);
        void done.then(() => active.delete(done));
      }
    })();
    let closing: Promise<void> | undefined;
    return {
      url,
      close: () =>
        closing ??= (async () => {
          shutdown.abort();
          listener.close();
          await accept;
          await Promise.all(active);
        })(),
    };
  });
}
