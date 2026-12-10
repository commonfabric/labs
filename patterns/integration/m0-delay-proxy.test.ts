import { deadline } from "@std/async/deadline";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { startDelayProxy } from "./m0-delay-proxy.ts";

const roundTripMs = 50;
const toleranceMs = 15;
const socketDeadlineMs = 5_000;

const echoServer = `
  const sockets = new Set();
  const server = Deno.serve({
    hostname: "127.0.0.1",
    port: 0,
    onListen: ({ port }) => console.log(port),
  }, (request) => {
    const url = new URL(request.url);
    if (url.pathname !== "/echo" || url.search !== "?transport=ws") {
      return new Response("Unknown endpoint", { status: 404 });
    }
    const { response, socket } = Deno.upgradeWebSocket(request, {
      protocol: "m0-echo",
      idleTimeout: 0,
    });
    sockets.add(socket);
    socket.addEventListener("message", ({ data }) => socket.send(data));
    socket.addEventListener("close", () => sockets.delete(socket));
    return response;
  });

  await Deno.stdin.read(new Uint8Array(1));
  for (const socket of sockets) socket.close();
  await server.shutdown();
`;

async function withEchoServer(run: (upstream: URL) => Promise<void>) {
  // The inline server has no imports or repository configuration.
  const child = new Deno.Command(Deno.execPath(), {
    args: ["eval", "--no-config", "--no-lock", echoServer],
    stdin: "piped",
    stdout: "piped",
    stderr: "inherit",
  }).spawn();
  const output = child.stdout.pipeThrough(new TextDecoderStream()).getReader();
  try {
    let line = "";
    while (!line.includes("\n")) {
      const { value, done } = await deadline(output.read(), socketDeadlineMs);
      if (done) {
        throw new Error("Echo server exited before announcing its port");
      }
      line += value;
    }
    const port = Number(line.trim());
    expect(port).toBeGreaterThan(0);
    await run(new URL(`http://127.0.0.1:${port}`));
  } finally {
    await child.stdin.close();
    await output.cancel();
    expect((await child.status).success).toBe(true);
  }
}

function openSocket(origin: URL) {
  const url = new URL("/echo?transport=ws", origin);
  url.protocol = "ws:";
  const socket = new WebSocket(url, "m0-echo");
  const closed = new Promise<CloseEvent>((resolve) => {
    socket.addEventListener("close", resolve, { once: true });
  });
  const opened = new Promise<void>((resolve, reject) => {
    socket.addEventListener("open", () => resolve(), { once: true });
    void closed.then(({ code }) => {
      reject(new Error(`WebSocket closed before opening (code ${code})`));
    });
  });
  return { socket, opened, closed };
}

async function exchange(
  socket: WebSocket,
  messages: readonly string[],
): Promise<string[]> {
  const received: string[] = [];
  const events = new AbortController();
  try {
    const echoed = new Promise<string[]>((resolve, reject) => {
      socket.addEventListener("message", ({ data }: MessageEvent<unknown>) => {
        if (typeof data !== "string") {
          reject(new Error("Echo was not a text message"));
          return;
        }
        received.push(data);
        if (received.length === messages.length) resolve(received);
      }, { signal: events.signal });
      socket.addEventListener("close", () => {
        reject(new Error("WebSocket closed before the echo arrived"));
      }, { signal: events.signal, once: true });
      for (const message of messages) socket.send(message);
    });
    return await deadline(echoed, socketDeadlineMs);
  } finally {
    events.abort();
  }
}

async function timedEcho(socket: WebSocket) {
  const start = performance.now();
  const echoed = await exchange(socket, [""]);
  const elapsed = performance.now() - start;
  expect(echoed).toEqual([""]);
  return elapsed;
}

describe("startDelayProxy()", () => {
  it("adds 50 ms within 15 ms to an empty WebSocket round trip (T-TGT-4)", async () => {
    await withEchoServer(async (upstream) => {
      const proxy = await startDelayProxy(upstream, roundTripMs);
      const direct = openSocket(upstream);
      const delayed = openSocket(proxy.url);
      try {
        await deadline(
          Promise.all([direct.opened, delayed.opened]),
          socketDeadlineMs,
        );
        // Warm both connections before measuring steady-state frame delivery.
        await Promise.all([
          timedEcho(direct.socket),
          timedEcho(delayed.socket),
        ]);
        const added: number[] = [];
        for (let sample = 0; sample < 5; sample++) {
          const baseline = await timedEcho(direct.socket);
          added.push(await timedEcho(delayed.socket) - baseline);
        }
        added.sort((a, b) => a - b);
        const median = added[2];
        expect(median).toBeGreaterThanOrEqual(roundTripMs - toleranceMs);
        expect(median).toBeLessThanOrEqual(roundTripMs + toleranceMs);
      } finally {
        direct.socket.close();
        delayed.socket.close();
        await proxy.close();
        await deadline(
          Promise.all([direct.closed, delayed.closed]),
          socketDeadlineMs,
        );
      }
    });
  });

  it("preserves the WebSocket upgrade and the order of back-to-back messages", async () => {
    await withEchoServer(async (upstream) => {
      const proxy = await startDelayProxy(upstream, roundTripMs);
      const client = openSocket(proxy.url);
      try {
        await deadline(client.opened, socketDeadlineMs);
        expect(client.socket.protocol).toBe("m0-echo");
        const messages = ["first".repeat(32_768), "second", "", "fourth"];
        expect(await exchange(client.socket, messages)).toEqual(messages);
      } finally {
        client.socket.close();
        await proxy.close();
        await deadline(client.closed, socketDeadlineMs);
      }
    });
  });

  it("closes established sockets and stops accepting connections", async () => {
    await withEchoServer(async (upstream) => {
      const proxy = await startDelayProxy(upstream, roundTripMs);
      const client = openSocket(proxy.url);
      try {
        await deadline(client.opened, socketDeadlineMs);
        expect(await exchange(client.socket, ["connected"])).toEqual([
          "connected",
        ]);
      } finally {
        await proxy.close();
      }
      try {
        await deadline(client.closed, socketDeadlineMs);
        await expect(
          Deno.connect({
            hostname: proxy.url.hostname,
            port: Number(proxy.url.port),
          }).then((connection) => connection.close()),
        ).rejects.toThrow(
          Deno.errors.ConnectionRefused,
        );
      } finally {
        client.socket.close();
      }
    });
  });
});
