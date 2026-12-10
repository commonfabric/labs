const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { createServer } = require("node:http");
const { readFile } = require("node:fs/promises");
const { performance } = require("node:perf_hooks");

const samples = Number(process.argv[2] ?? 300);
assert.ok(Number.isInteger(samples) && samples >= 300, "at least 300 samples");
const rows = Array.from({ length: 50 }, (_, i) => `row-${i}`);
const changes = (sample) =>
  rows.map((_, row) => [row, `sample-${sample}-row-${row}`]);

function result(floor, values, endpoint) {
  const ranked = values.toSorted((a, b) => a - b);
  console.log(JSON.stringify({
    floor,
    samples: values,
    count: values.length,
    medianMs: (ranked[Math.floor((ranked.length - 1) / 2)] +
      ranked[Math.floor(ranked.length / 2)]) / 2,
    p95Ms: ranked[Math.ceil(values.length * .95) - 1],
    endpoint,
    eligibility:
      "local diagnostic, reference hardware and target conditions unqualified",
  }));
}

const fixture = `<!DOCTYPE html><meta charset="utf-8">
<ul id="rows"></ul>
<script>
  const target = document.querySelector("#rows");
  const initial = ${JSON.stringify(rows)};
  const start = performance.now();
  const fragment = document.createDocumentFragment();
  for (const value of initial) {
    const row = document.createElement("li");
    row.textContent = value;
    fragment.append(row);
  }
  target.append(fragment);
  target.getBoundingClientRect();
  globalThis.firstScreenMs = performance.now() - start;
  if (target.children.length !== 50 || [...target.children].some((child, i) =>
      child.textContent !== initial[i])) throw new Error("Fixture first screen mismatch");
  globalThis.applyRows = (changes) => {
    const before = performance.now();
    for (const [row, value] of changes) target.children[row].textContent = value;
    target.getBoundingClientRect();
    const ended = performance.now();
    if (changes.some(([row, value]) => target.children[row].textContent !== value)) {
      throw new Error("Fixture delta mismatch");
    }
    return { endpoint: performance.timeOrigin + ended, renderMs: ended - before };
  };
  const probe = new URLSearchParams(location.search).get("feed");
  if (probe !== null) {
    const stream = new EventSource("/feed?id=" + probe);
    stream.onmessage = async ({ data }) => {
      const { sequence, changes } = JSON.parse(data);
      const observation = globalThis.applyRows(changes);
      await fetch("/observed?id=" + probe, {
        method: "POST",
        body: JSON.stringify({ sequence, ...observation })
      });
    };
  }
</script>`;

async function main() {
  const feeds = new Map();
  let ready;
  let receive;
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, "http://127.0.0.1");
    const id = url.searchParams.get("id");
    if (url.pathname === "/feed") {
      response.writeHead(200, { "Content-Type": "text/event-stream" });
      response.flushHeaders();
      feeds.set(id, response);
      if (feeds.size === 3) ready();
    } else if (url.pathname === "/observed" && request.method === "POST") {
      let text = "";
      for await (const part of request) text += part;
      receive(id, JSON.parse(text));
      response.writeHead(204).end();
    } else {response.writeHead(200, { "Content-Type": "text/html" }).end(
        fixture,
      );}
  });
  const browsers = [];
  try {
    await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
    const address = `http://127.0.0.1:${server.address().port}`;
    const allFeeds = new Promise((resolve) => {
      ready = resolve;
    });
    const pages = await Promise.all([0, 1, 2].map(async (index) => {
      const browser = await chromium.launch({
        executablePath: process.env.CHROME_PATH,
        args: ["--use-mock-keychain", "--password-store=basic"],
      });
      browsers.push(browser);
      const page = await browser.newPage();
      await page.goto(`${address}/?feed=${index}`);
      return page;
    }));
    await allFeeds;
    const local = [];
    const fanout = [];
    const summed = [];
    for (let sequence = 0; sequence < samples; sequence++) {
      const values = changes(sequence);
      const observations = new Map();
      const started = performance.timeOrigin + performance.now();
      const observed = new Promise((resolve, reject) => {
        const timer = setTimeout(
          () => reject(new Error("Missing fan-out observation")),
          5000,
        );
        receive = (id, observation) => {
          assert.equal(observation.sequence, sequence);
          assert.equal(observations.has(id), false);
          observations.set(id, observation);
          if (observations.size === 3) {
            clearTimeout(timer);
            resolve([...observations.values()]);
          }
        };
        const frame = `data: ${
          JSON.stringify({ sequence, changes: values })
        }\n\n`;
        for (const connection of feeds.values()) connection.write(frame);
      });
      const timings = await observed;
      const timeToLast = timings.reduce((last, { endpoint }) =>
        Math.max(last, endpoint), 0) -
        started;
      assert.ok(timeToLast >= 0);
      fanout.push(timeToLast);
      local.push(timings[0].renderMs);
      summed.push(timings.reduce((total, { renderMs }) => total + renderMs, 0));
    }
    result(
      "F15",
      local,
      "Apply 50 hand-written DOM text updates and force layout",
    );
    result(
      "F15c",
      fanout,
      "One SSE fan-out over loopback until the last of three browser processes finishes layout",
    );
    result(
      "F15c-summed",
      summed,
      "Sum of the three browser render costs per fan-out",
    );

    if (process.argv[3]) {
      const wasm = (await readFile(process.argv[3])).toString("base64");
      const eventTimes = await pages[0].evaluate(async ({ wasm, samples }) => {
        const { instance } = await WebAssembly.instantiate(
          Uint8Array.from(atob(wasm), (char) => char.charCodeAt(0)),
        );
        const event = instance.exports.floor_event;
        const results = [];
        const batch = 20000;
        if (event(2, 3, 0) !== 2n << 32n) {
          throw new Error("Label denial changed the row");
        }
        for (let sample = 0; sample < samples; sample++) {
          let last;
          const start = performance.now();
          for (let index = 0; index < batch; index++) {
            last = event(index, sample + index, 65535);
          }
          results.push((performance.now() - start) / batch);
          if (last !== (BigInt(sample + batch - 1) << 32n) + 3n) {
            throw new Error("Event floor result mismatch");
          }
        }
        return results;
      }, { wasm, samples });
      result(
        "F5-wasm",
        eventTimes,
        "Browser-to-Wasm event calls, amortized over 20,000 calls; setup excluded",
      );
    }

    const firstScreen = [];
    for (let sample = 0; sample < samples; sample++) {
      await pages[0].goto(`${address}/?first=${sample}`);
      firstScreen.push(await pages[0].evaluate(() => globalThis.firstScreenMs));
    }
    result(
      "F17",
      firstScreen,
      "Build 50 elements from one HTML response and force layout, excluding transmission",
    );
  } finally {
    for (const feed of feeds.values()) feed.end();
    await Promise.all(browsers.map((browser) => browser.close()));
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
