/** Times browser primitives against a separate HTTP process with a delay proxy. */

// deno-lint-ignore no-external-import
import { spawn, spawnSync } from "node:child_process";
// deno-lint-ignore no-external-import
import { once } from "node:events";
// deno-lint-ignore no-external-import
import { mkdtemp, readFile, rm } from "node:fs/promises";
// deno-lint-ignore no-external-import
import { createServer, request } from "node:http";
// deno-lint-ignore no-external-import
import { tmpdir } from "node:os";
// deno-lint-ignore no-external-import
import { join } from "node:path";
// deno-lint-ignore no-external-import
import { createInterface } from "node:readline";
// deno-lint-ignore no-external-import
import { setTimeout as delay } from "node:timers/promises";
// deno-lint-ignore no-external-import
import { fileURLToPath } from "node:url";

const [mode, option] = process.argv.slice(2);
const width = 50;

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

async function endpoint(handler) {
  const server = createServer(handler).listen(0, "127.0.0.1");
  await once(server, "listening");
  return `http://127.0.0.1:${server.address().port}`;
}

async function serve(wasmPath) {
  const wasm = await readFile(wasmPath);
  const backend = await endpoint((req, res) => {
    const url = new URL(req.url, "http://local");
    if (url.pathname === "/empty") {
      res.writeHead(204).end();
    } else if (url.pathname === "/wasm") {
      res.writeHead(200, { "Content-Type": "application/wasm" }).end(wasm);
    } else if (url.pathname === "/screen") {
      const sample = Number(url.searchParams.get("sample"));
      const rows = Array.from(
        { length: width },
        (_, row) => `row ${row} revision ${sample}`,
      );
      res.writeHead(200, { "Content-Type": "application/json" }).end(
        JSON.stringify({
          tag: "li",
          rows,
        }),
      );
    } else {
      res.writeHead(200, { "Content-Type": "text/html" }).end(
        "<!DOCTYPE html><ul></ul>",
      );
    }
  });
  const observations = new Map();
  const proxy = await endpoint(async (req, res) => {
    const url = new URL(req.url, "http://local");
    if (url.pathname !== "/empty") {
      const upstream = request(backend + req.url, (response) => {
        res.writeHead(response.statusCode, {
          ...response.headers,
          connection: "close",
        });
        response.pipe(res);
      });
      req.pipe(upstream);
      return;
    }
    // A fresh downstream TCP socket isolates the bytes for each empty exchange.
    const start = req.socket.bytesWritten;
    const socket = req.socket;
    await delay(25);
    const upstream = request(
      backend + req.url,
      { method: req.method },
      async (response) => {
        response.resume();
        await delay(25);
        res.writeHead(response.statusCode, { Connection: "close" });
        res.end(() =>
          observations.set(url.searchParams.get("id"), {
            roundTrips: 1,
            wireBytes: socket.bytesRead + socket.bytesWritten - start,
          })
        );
      },
    );
    upstream.end();
  });
  process.stdout.write(JSON.stringify({ proxy }) + "\n");
  for await (const id of createInterface({ input: process.stdin })) {
    const observation = observations.get(id);
    assert(observation, `No transport observation for ${id}`);
    observations.delete(id);
    process.stdout.write(JSON.stringify(observation) + "\n");
  }
}

function lineReader(stream) {
  const lines = createInterface({ input: stream })[Symbol.asyncIterator]();
  return async () => {
    const { done, value } = await lines.next();
    if (done) {
      throw new Error("Child process exited before sending its response");
    }
    return value;
  };
}

function useChild(resources, binary, args, stdio) {
  const child = spawn(binary, args, { stdio });
  const exited = Promise.race([once(child, "exit"), once(child, "error")]);
  // The caller awaits the child's startup or response before recording any sample.
  exited.catch(() => {});
  resources.push(async () => {
    if (child.pid && child.exitCode === null) child.kill();
    child.stdin?.destroy();
    child.stdout?.destroy();
    child.stderr?.destroy();
    await exited;
  });
  return child;
}

async function connectBrowser(resources, chromium, base) {
  const profile = await mkdtemp(join(tmpdir(), "crr-floor-browser-"));
  resources.push(() => rm(profile, { recursive: true, force: true }));
  const browser = useChild(resources, chromium, [
    "--headless",
    "--remote-debugging-port=0",
    "--no-first-run",
    "--disable-background-networking",
    "--disable-background-timer-throttling",
    "--use-mock-keychain",
    "--password-store=basic",
    `--user-data-dir=${profile}`,
    "about:blank",
  ], ["ignore", "ignore", "pipe"]);
  let origin;
  const logs = createInterface({ input: browser.stderr });
  for await (const line of logs) {
    const match = line.match(/DevTools listening on (ws:\/\/[^/]+)/);
    if (match) {
      origin = match[1].replace("ws:", "http:");
      break;
    }
  }
  assert(origin, "Chromium did not start DevTools");
  const targets = await (await fetch(origin + "/json/list")).json();
  const page = targets.find((target) => target.type === "page");
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  resources.push(() => socket.close());
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve, { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  let id = 0;
  const pending = new Map();
  let didLoad;
  socket.addEventListener("message", ({ data }) => {
    const response = JSON.parse(data);
    if (response.method === "Page.loadEventFired") didLoad?.();
    if (pending.has(response.id)) {
      pending.get(response.id)(response);
      pending.delete(response.id);
    }
  });
  socket.addEventListener("close", () => {
    for (const receive of pending.values()) {
      receive({ error: "DevTools disconnected" });
    }
    pending.clear();
  });
  const send = async (method, params) => {
    const result = await new Promise((resolve) => {
      const key = ++id;
      pending.set(key, resolve);
      socket.send(JSON.stringify({ id: key, method, params }));
    });
    if (result.error || result.result.exceptionDetails) {
      throw new Error(
        JSON.stringify(result.error ?? result.result.exceptionDetails),
      );
    }
    return result.result;
  };
  const evaluate = async (expression) => {
    const result = await send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    return result.result.value;
  };
  await send("Page.enable");
  const loaded = new Promise((resolve) => {
    didLoad = resolve;
  });
  const navigation = await send("Page.navigate", { url: base });
  assert(!navigation.errorText, navigation.errorText);
  await loaded;
  await evaluate(`(${browserOperations})()`);
  return evaluate;
}

async function browserOperations() {
  // The fixture has its own HTML document. Its measurements start after navigation.
  if (document.readyState !== "complete") {
    await new Promise((resolve) =>
      globalThis.addEventListener("load", resolve, { once: true })
    );
  }
  const list = document.querySelector("ul");
  const draw = (tag, rows) => {
    const fragment = document.createDocumentFragment();
    for (const row of rows) {
      const child = document.createElement(tag);
      child.textContent = row;
      fragment.append(child);
    }
    list.replaceChildren(fragment);
  };
  const initial = Array.from({ length: 50 }, () => "initial");
  draw("li", initial);
  const observer = new MutationObserver(() => {});
  observer.observe(list, { childList: true, subtree: true });
  const wasm = await WebAssembly.instantiateStreaming(fetch("/wasm"));
  globalThis.floors = {
    delta(sample, suppliedRows) {
      const rows = suppliedRows ??
        initial.map((_, i) => `row ${i} revision ${sample}`);
      observer.takeRecords();
      const start = performance.now();
      for (const [index, text] of rows.entries()) {
        list.children[index].textContent = text;
      }
      list.getBoundingClientRect();
      const elapsed = performance.now() - start;
      const changed = new Set(
        observer.takeRecords().map((record) => record.target),
      );
      return {
        elapsed,
        count: changed.size,
        actual: Array.from(list.children, (el) => el.textContent),
      };
    },
    async screen(sample) {
      const response = await fetch("/screen?sample=" + sample);
      const body = await response.text();
      observer.takeRecords();
      const start = performance.now();
      const { tag, rows } = JSON.parse(body);
      draw(tag, rows);
      list.getBoundingClientRect();
      const elapsed = performance.now() - start;
      const count = observer.takeRecords().reduce(
        (sum, record) => sum + record.addedNodes.length,
        0,
      );
      return {
        elapsed,
        count,
        actual: Array.from(list.children, (el) => el.textContent),
      };
    },
    async empty(id) {
      const start = performance.now();
      const response = await fetch("/empty?id=" + id);
      return {
        elapsed: performance.now() - start,
        status: response.status,
        empty: (await response.text()) === "",
      };
    },
    event(sample) {
      const entries = [];
      const start = performance.now();
      for (let index = 0; index < 1024; index++) {
        const previous = sample * 1024 + index;
        entries.push(
          wasm.instance.exports.floor_event(previous, previous + 4, 0x8421),
        );
      }
      const elapsed = (performance.now() - start) / entries.length;
      return { elapsed, entries: entries.map(String) };
    },
  };
}

function emit(floor, endpoint, raw, evidence, revision) {
  if (raw.length < 300) return;
  const rank = raw.toSorted((a, b) => a - b);
  const counts = {};
  for (const name of Object.keys(evidence[0])) {
    let min = Infinity;
    let max = 0;
    for (const item of evidence) {
      min = Math.min(min, item[name]);
      max = Math.max(max, item[name]);
    }
    counts[name] = { min, max };
  }
  process.stdout.write(
    JSON.stringify({
      floor,
      revision,
      count: raw.length,
      medianMs: (rank[Math.floor((rank.length - 1) / 2)] +
        rank[Math.floor(rank.length / 2)]) / 2,
      p95Ms: rank[Math.ceil(rank.length * 0.95) - 1],
      samples: raw,
      naiveCheck: true,
      counts,
      endpoint,
      scope:
        "Synthetic browser or HTTP primitive. Chromium headless, no compiled plans.",
      hardware: process.platform + "/" + process.arch,
    }) + "\n",
  );
}

async function drive(samples, chromium, wasmPath) {
  const resources = [];
  try {
    const revision = spawnSync("git", ["rev-parse", "HEAD"], {
      cwd: new URL(".", import.meta.url),
      encoding: "utf8",
    }).stdout?.trim() || null;
    const script = fileURLToPath(import.meta.url);
    const server = useChild(resources, process.execPath, [
      script,
      "--serve",
      wasmPath,
    ], ["pipe", "pipe", "inherit"]);
    const readServer = lineReader(server.stdout);
    const { proxy } = JSON.parse(await readServer());
    const peer = useChild(resources, process.execPath, [
      script,
      "--peer",
      proxy,
    ], ["pipe", "pipe", "inherit"]);
    const readPeer = lineReader(peer.stdout);
    const transport = async (id) => {
      server.stdin.write(id + "\n");
      return JSON.parse(await readServer());
    };
    const clients = [];
    for (let index = 0; index < 3; index++) {
      clients.push(await connectBrowser(resources, chromium, proxy));
    }
    const [browser] = clients;
    const definitions = [
      [
        "F5-wasm",
        "One accepted browser-to-Wasm event call, amortized over 1,024 distinct inputs",
        async (sample) => {
          const { elapsed, entries } = await browser(`floors.event(${sample})`);
          assert(entries.length === 1024, "Missing Wasm call observations");
          for (const [index, packed] of entries.entries()) {
            const previous = sample * 1024 + index;
            const expected = (BigInt(previous + 4) << 32n) | 3n;
            assert(
              BigInt(packed) === expected,
              "Wasm event differs from its policy oracle",
            );
          }
          return [elapsed, { wasmEntries: entries.length }];
        },
      ],
      ["F15", "Apply 50 DOM deltas and flush layout", async (sample) => {
        const result = await browser(`floors.delta(${sample})`);
        verifyRows(result, sample);
        return [result.elapsed, { domRows: result.count }];
      }],
      [
        "F15c",
        "Fan out one list delta to three browser processes through last layout completion",
        async (sample) => {
          const rows = Array.from(
            { length: width },
            (_, i) => `row ${i} revision ${sample}`,
          );
          const expression = `floors.delta(${sample},${JSON.stringify(rows)})`;
          const start = performance.now();
          const results = await Promise.all(
            clients.map((evaluate) => evaluate(expression)),
          );
          const elapsed = performance.now() - start;
          for (const result of results) {
            verifyRows(result, sample);
          }
          return [elapsed, {
            domRows: results.reduce((sum, result) => sum + result.count, 0),
            viewers: results.length,
          }, results.reduce((sum, result) => sum + result.elapsed, 0)];
        },
      ],
      [
        "F16-browser",
        "Empty browser HTTP exchange with 25 ms socket delay in each direction",
        async (sample) => {
          const id = `browser-${sample}`;
          const result = await browser(`floors.empty("${id}")`);
          assert(
            result.status === 204 && result.empty,
            "Expected an empty browser response",
          );
          return [result.elapsed, await transport(id)];
        },
      ],
      [
        "F16-servers",
        "Empty HTTP exchange between separate Node processes with 25 ms socket delay each way",
        async (sample) => {
          const id = `peer-${sample}`;
          peer.stdin.write(id + "\n");
          const result = JSON.parse(await readPeer());
          assert(
            result.status === 204 && result.empty,
            "Expected an empty peer response",
          );
          return [result.elapsed, await transport(id)];
        },
      ],
      [
        "F17",
        "Parse one received template/rows response, build 50 rows and flush layout",
        async (sample) => {
          const result = await browser(`floors.screen(${sample})`);
          verifyRows(result, sample);
          return [result.elapsed, { domRows: result.count }];
        },
      ],
    ];
    for (const [floor, description, operation] of definitions) {
      const times = [];
      const evidence = [];
      const summed = [];
      for (let sample = 1; sample <= samples; sample++) {
        const [elapsed, counts, work] = await operation(sample);
        times.push(elapsed);
        evidence.push(counts);
        if (work !== undefined) summed.push(work);
      }
      emit(floor, description, times, evidence, revision);
      if (summed.length) {
        emit(
          "F15c-summed",
          "Sum of the three individual renderer timings per fan-out",
          summed,
          evidence,
          revision,
        );
      }
    }
    if (samples < 300) {
      process.stderr.write(
        "Six browser/transport operations passed their oracles.\n",
      );
    }
  } finally {
    for (const release of resources.reverse()) await release();
  }
}

function verifyRows({ count, actual }, sample) {
  assert(
    count === width && actual.length === width &&
      actual.every((text, index) => text === `row ${index} revision ${sample}`),
    "Browser state differs from the 50-row reconstruction",
  );
}

if (mode === "--serve") {
  await serve(option);
} else if (mode === "--peer") {
  for await (const id of createInterface({ input: process.stdin })) {
    const start = performance.now();
    const response = await fetch(option + "/empty?id=" + id);
    process.stdout.write(
      JSON.stringify({
        elapsed: performance.now() - start,
        status: response.status,
        empty: (await response.text()) === "",
      }) + "\n",
    );
  }
} else {
  const testing = mode === "--test";
  const [chromium, wasm, raw = "300"] = process.argv.slice(testing ? 3 : 2);
  const samples = testing ? 2 : Number(raw);
  assert(
    chromium && wasm && Number.isSafeInteger(samples) &&
      (testing || samples >= 300),
    "Usage: node browser.mjs [--test] CHROMIUM WASM [SAMPLES >= 300]",
  );
  await drive(samples, chromium, wasm);
}
