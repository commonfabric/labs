/** Measure empty WebSocket request/response through the M0 socket proxy. */
import { deadline } from "@std/async/deadline";
import { Browser } from "@commonfabric/integration";
import { startDelayProxy } from "./m0-delay-proxy.ts";

const transportBudgetMs = 50;
const samples = Number(Deno.args[0] ?? 300);
if (!Number.isSafeInteger(samples) || samples < 300) {
  throw new Error("F16 requires at least 300 samples");
}

// Both the Deno requester and the browser run the same socket observation.
async function exchange(directUrl: string, relayUrl: string, count: number) {
  async function open(url: string) {
    const socket = new WebSocket(url);
    await new Promise<void>((resolve, reject) => {
      socket.addEventListener("open", () => resolve(), { once: true });
      socket.addEventListener("error", reject, { once: true });
    });
    return socket;
  }
  function roundTrip(socket: WebSocket) {
    const started = performance.now();
    return new Promise<number>((resolve, reject) => {
      socket.addEventListener("message", ({ data }) => {
        if (data !== "") reject(new Error("The empty request did not echo"));
        else resolve(performance.now() - started);
      }, { once: true });
      socket.send("");
    });
  }
  const direct = await open(directUrl);
  const relayed = await open(relayUrl);
  try {
    await roundTrip(direct);
    await roundTrip(relayed);
    const baseline = [];
    const delayed = [];
    for (let index = 0; index < count; index++) {
      baseline.push(await roundTrip(direct));
      delayed.push(await roundTrip(relayed));
    }
    return { baseline, delayed, route: relayed.url };
  } finally {
    direct.close();
    relayed.close();
  }
}

async function startServer(source: string) {
  const process = new Deno.Command(Deno.execPath(), {
    args: ["eval", "--no-config", "--no-lock", source],
    stdin: "piped",
    stdout: "piped",
    stderr: "inherit",
  }).spawn();
  const output = process.stdout.pipeThrough(new TextDecoderStream())
    .getReader();
  let line = "";
  try {
    while (!line.includes("\n")) {
      const read = await deadline(output.read(), 5000);
      if (read.done) throw new Error("Floor server exited before startup");
      line += read.value;
    }
    const address = new URL(`http://127.0.0.1:${Number(line.trim())}`);
    return {
      process,
      address,
      async close() {
        await process.stdin.close();
        await output.cancel();
        if (!(await process.status).success) {
          throw new Error("Floor server failed");
        }
      },
    };
  } catch (error) {
    process.kill("SIGTERM");
    await process.status;
    throw error;
  }
}

type Observation = Awaited<ReturnType<typeof exchange>>;

function median(ranked: readonly number[]) {
  const center = Math.floor(ranked.length / 2);
  return ranked.length % 2 === 0
    ? (ranked[center - 1] + ranked[center]) / 2
    : ranked[center];
}
function report(name: string, result: Observation, route: string) {
  if (
    result.route !== route || result.delayed.length !== samples ||
    result.baseline.length !== samples
  ) {
    throw new Error("Unexpected socket route or sample count");
  }
  const ranked = result.delayed.toSorted((a, b) => a - b);
  const added = result.delayed.map((value, index) =>
    value - result.baseline[index]
  )
    .toSorted((a, b) => a - b);
  const medianAddedMs = median(added);
  if (Math.abs(medianAddedMs - transportBudgetMs) > 15) {
    throw new Error(
      `Median added delay ${medianAddedMs} ms is outside 50 ± 15 ms`,
    );
  }
  console.log(JSON.stringify({
    floor: name,
    count: samples,
    medianMs: median(ranked),
    p95Ms: ranked[Math.ceil(samples * .95) - 1],
    medianAddedMs,
    samples: result.delayed,
    directSamples: result.baseline,
    endpoint:
      "Empty WebSocket request and response over established TCP sockets",
    eligibility:
      "local socket floor with known injected RTT; no reference-hardware qualification",
  }));
}

const echo = await startServer(`
  const sockets = new Set();
  const server = Deno.serve({
    hostname: "127.0.0.1", port: 0, onListen: ({port}) => console.log(port)
  }, (request) => {
    if (new URL(request.url).pathname !== "/echo") {
      return new Response("<!doctype html>", {headers:{"content-type":"text/html"}});
    }
    const {response, socket} = Deno.upgradeWebSocket(request);
    sockets.add(socket);
    socket.addEventListener("message", ({data}) => socket.send(data));
    socket.addEventListener("close", () => sockets.delete(socket));
    return response;
  });
  await Deno.stdin.read(new Uint8Array(1));
  for (const socket of sockets) socket.close();
  await server.shutdown();
`);
try {
  const proxy = await startDelayProxy(echo.address, transportBudgetMs);
  try {
    const direct = new URL("/echo", echo.address);
    const delayed = new URL("/echo", proxy.url);
    direct.protocol = "ws:";
    delayed.protocol = "ws:";
    const browser = await Browser.launch({ headless: true });
    try {
      const page = await browser.newPage();
      await page.goto(echo.address.href);
      report(
        "F16-browser",
        await deadline(
          page.evaluate(exchange, {
            args: [direct.href, delayed.href, samples],
          }),
          samples * 120,
        ),
        delayed.href,
      );
    } finally {
      await browser.close();
    }
    const requester = await startServer(`
      const exchange = ${exchange.toString()};
      const server = Deno.serve({
        hostname: "127.0.0.1", port: 0, onListen: ({port}) => console.log(port)
      }, async () => Response.json(await exchange(
        ${JSON.stringify(direct.href)}, ${
      JSON.stringify(delayed.href)
    }, ${samples}
      )));
      await Deno.stdin.read(new Uint8Array(1));
      await server.shutdown();
    `);
    try {
      if (requester.process.pid === echo.process.pid) {
        throw new Error("Distinct servers required");
      }
      const response = await fetch(requester.address, {
        signal: AbortSignal.timeout(samples * 120),
      });
      if (!response.ok) throw new Error("Requester failed");
      report("F16-servers", await response.json() as Observation, delayed.href);
    } finally {
      await requester.close();
    }
  } finally {
    await proxy.close();
  }
} finally {
  await echo.close();
}
