/** Socket-level delay and byte observations for HTTP and WebSocket tests. */

export type Direction = "toServer" | "toClient";

export interface TransportChunk {
  connection: number;
  direction: Direction;
  receivedAt: number;
  forwardedAt: number;
  bytes: number;
}

function close(socket: Deno.Conn | Deno.Listener): void {
  try {
    socket.close();
  } catch (error) {
    if (!(error instanceof Deno.errors.BadResource)) throw error;
  }
}

/**
 * Delays bytes independently in each direction, without interpreting HTTP,
 * WebSocket, or TLS frames. Timestamps use the driver's monotonic clock.
 */
export class DelayProxy implements AsyncDisposable {
  #listener: Deno.TcpListener;
  #stopped: Promise<void>;
  #controller = new AbortController();
  #sockets = new Set<Deno.Conn>();
  #connections = new Set<Promise<void>>();
  #errors: unknown[] = [];
  #url: URL;

  private constructor(
    upstream: URL,
    rttMs: number,
    observe?: (chunk: TransportChunk) => void,
  ) {
    this.#listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
    const address = this.#listener.addr;
    this.#url = new URL(upstream);
    this.#url.hostname = address.hostname;
    this.#url.port = String(address.port);
    this.#stopped = this.#accept(upstream, rttMs / 2, observe);
  }

  /** The address clients connect to in place of the upstream. */
  get url(): URL {
    return new URL(this.#url);
  }

  /** Starts a loopback listener. The default adds 25 ms per direction. */
  static start(
    upstream: URL,
    options: {
      rttMs?: number;
      observe?: (chunk: TransportChunk) => void;
    } = {},
  ): DelayProxy {
    const rttMs = options.rttMs ?? 50;
    if (!Number.isFinite(rttMs) || rttMs < 0 || rttMs > 2 ** 31 - 1) {
      throw new RangeError("Invalid socket delay in milliseconds");
    }
    if (
      !["http:", "https:", "ws:", "wss:", "tcp:"].includes(upstream.protocol) ||
      !upstream.hostname || (upstream.protocol === "tcp:" && !upstream.port)
    ) {
      throw new TypeError("Expected a TCP, HTTP, or WebSocket upstream");
    }
    return new DelayProxy(upstream, rttMs, options.observe);
  }

  async close(): Promise<void> {
    this.#controller.abort();
    close(this.#listener);
    for (const socket of this.#sockets) close(socket);
    await this.#stopped;
    await Promise.all(this.#connections);
    if (this.#errors.length) {
      throw new AggregateError(this.#errors, "Delay proxy forwarding failed");
    }
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  async #accept(
    upstream: URL,
    delayMs: number,
    observe: ((chunk: TransportChunk) => void) | undefined,
  ): Promise<void> {
    let connection = 0;
    try {
      for await (const client of this.#listener) {
        const id = ++connection;
        this.#sockets.add(client);
        const served = this.#serve(client, upstream, delayMs, id, observe)
          .catch((error: unknown) => {
            if (!this.#controller.signal.aborted) this.#errors.push(error);
          }).finally(() => this.#connections.delete(served));
        this.#connections.add(served);
      }
    } catch (error) {
      if (!this.#controller.signal.aborted) this.#errors.push(error);
    }
  }

  async #serve(
    client: Deno.TcpConn,
    upstream: URL,
    delayMs: number,
    connection: number,
    observe: ((chunk: TransportChunk) => void) | undefined,
  ): Promise<void> {
    let server: Deno.TcpConn | undefined;
    const lifetime = new AbortController();
    const signal = AbortSignal.any([
      lifetime.signal,
      this.#controller.signal,
    ]);
    try {
      server = await Deno.connect({
        hostname: upstream.hostname,
        signal,
        port: Number(
          upstream.port ||
            (["https:", "wss:"].includes(upstream.protocol) ? 443 : 80),
        ),
      });
      signal.throwIfAborted();
      this.#sockets.add(server);
      client.setNoDelay(true);
      server.setNoDelay(true);
      const directions = [
        forward(
          client,
          server,
          delayMs,
          signal,
          connection,
          "toServer",
          observe,
        ),
        forward(
          server,
          client,
          delayMs,
          signal,
          connection,
          "toClient",
          observe,
        ),
      ];
      try {
        await Promise.all(directions);
      } finally {
        lifetime.abort();
        close(client);
        close(server);
        await Promise.allSettled(directions);
      }
    } finally {
      close(client);
      this.#sockets.delete(client);
      if (server) {
        close(server);
        this.#sockets.delete(server);
      }
    }
  }
}

function delayUntil(deadline: number, signal: AbortSignal): Promise<void> {
  const remaining = deadline - performance.now();
  if (remaining <= 0 || signal.aborted) return Promise.resolve();
  return new Promise((resolve) => {
    const wake = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", wake);
      resolve();
    };
    const timer = setTimeout(wake, Math.ceil(remaining));
    signal.addEventListener("abort", wake, { once: true });
  });
}

async function forward(
  source: Deno.TcpConn,
  destination: Deno.TcpConn,
  delayMs: number,
  signal: AbortSignal,
  connection: number,
  direction: Direction,
  observe: ((chunk: TransportChunk) => void) | undefined,
): Promise<void> {
  const pending = new Set<Promise<void>>();
  let tail = Promise.resolve();
  let failure: unknown;
  try {
    while (!signal.aborted) {
      const buffer = new Uint8Array(64 * 1024);
      const bytes = await source.read(buffer);
      if (bytes === null) break;
      if (bytes === 0) continue;
      const receivedAt = performance.now();
      const chunk = tail.then(async () => {
        await delayUntil(receivedAt + delayMs, signal);
        signal.throwIfAborted();
        const forwardedAt = performance.now();
        const data = buffer.subarray(0, bytes);
        let offset = 0;
        while (offset < data.length) {
          offset += await destination.write(data.subarray(offset));
        }
        observe?.({ connection, direction, receivedAt, forwardedAt, bytes });
      }).catch((error: unknown) => {
        failure ??= error;
        close(source);
      }).finally(() => pending.delete(chunk));
      tail = chunk;
      pending.add(chunk);
      // Limit this direction to four MiB of queued input.
      if (pending.size === 64) await Promise.race(pending);
      if (failure !== undefined) throw failure;
    }
    await tail;
    if (failure !== undefined) throw failure;
    if (!signal.aborted) await destination.closeWrite();
  } catch (error) {
    await tail;
    if (
      !signal.aborted && !(error instanceof Deno.errors.ConnectionReset) &&
      !(error instanceof Deno.errors.BrokenPipe) &&
      !(error instanceof Deno.errors.NotConnected)
    ) throw failure ?? error;
  }
}
