const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const address = process.env.ROW_SMOKE_PORT;
assert.ok(address, "A disposable row server port is required");
const origin = "http://127.0.0.1:" + address;
const screens = [
  ["lunch_poll", /^(?:Ranked lunch options|Vote on lunch options)$/, true],
  ["fabrichat", "General", true, true],
  ["home", "My Spaces", true],
  ["topics", "Board", true, true],
];

async function firstScreen(
  browser,
  [workload, heading, authored, adapter = false],
) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const session = await context.newCDPSession(page);
    await session.send("Network.enable");
    await session.send("Network.setCacheDisabled", { cacheDisabled: true });
    const requests = new Map();
    session.on(
      "Network.requestWillBeSent",
      ({ requestId, request, type, wallTime }) => {
        requests.set(requestId, {
          path: new URL(request.url).pathname,
          type,
          loaded: Promise.withResolvers(),
          startedAt: wallTime * 1000,
        });
      },
    );
    session.on("Network.responseReceived", ({ requestId, response }) => {
      const request = requests.get(requestId);
      if (request) {
        request.headers = Object.fromEntries(
          Object.entries(response.headers)
            .map(([key, value]) => [key.toLowerCase(), value]),
        );
      }
    });
    session.on("Network.loadingFailed", ({ requestId, errorText }) => {
      requests.get(requestId)?.loaded.resolve({ errorText });
    });
    session.on(
      "Network.loadingFinished",
      ({ requestId, encodedDataLength }) => {
        const request = requests.get(requestId);
        request?.loaded.resolve({ encodedDataLength });
      },
    );
    await page.addInitScript(() => {
      globalThis.firstTemplateFrame = new Promise((resolve) => {
        const observer = new MutationObserver(() => {
          if (
            document.querySelector('#content[data-view-source="authoritative"]')
          ) {
            observer.disconnect();
            requestAnimationFrame(() => {
              document.querySelector("#content").getBoundingClientRect();
              resolve({
                elapsed: performance.now(),
                epoch: performance.timeOrigin + performance.now(),
              });
            });
          }
        });
        observer.observe(document, {
          attributes: true,
          childList: true,
          subtree: true,
        });
      });
    });
    await page.goto(origin + "?plan=" + workload);
    await page.getByRole("heading", { name: heading, exact: true }).waitFor();
    const first = await page.evaluate(() => globalThis.firstTemplateFrame);
    assert.equal(
      await page.locator("#content").getAttribute("data-template"),
      authored ? "authored" : "built-in",
    );
    const javascript = [];
    const beforeLayout = [...requests].filter(([, request]) =>
      request.type === "Script" && request.startedAt <= first.epoch
    );
    for (const [requestId, request] of beforeLayout) {
      const { path } = request;
      const { encodedDataLength: encodedBytes, errorText } = await request
        .loaded.promise;
      assert.equal(errorText, undefined, path);
      const encoding = request.headers["content-encoding"] ?? "identity";
      if (process.env.ROW_REQUIRE_GZIP === "1") {
        assert.equal(encoding, "gzip", path);
      }
      const { body, base64Encoded } = await session.send(
        "Network.getResponseBody",
        { requestId },
      );
      const bytes = Buffer.from(body, base64Encoded ? "base64" : "utf8");
      const bodyBytes = Number(request.headers["content-length"]);
      assert.ok(bodyBytes > 0 && encodedBytes >= bodyBytes, path);
      javascript.push({
        path,
        sourceBytes: bytes.length,
        encoding,
        bodyBytes,
        encodedBytes,
      });
    }
    assert.ok(
      javascript.some(({ path }) => path === "/src/render/template.js"),
    );
    assert.equal(
      javascript.some(({ path }) => path === "/src/render/workloads.js"),
      !authored,
    );
    assert.equal(
      javascript.some(({ path }) => path === "/src/render/presentation.js"),
      adapter,
    );
    const api = [...requests.values()].filter(({ path, startedAt }) =>
      path.startsWith("/api/") && startedAt <= first.epoch
    ).map(({ path }) => path);
    assert.deepEqual(api, ["/api/first"]);
    return {
      workload,
      authored,
      adapter,
      firstFrameMs: first.elapsed,
      endpoint:
        "First authoritative template layout inside requestAnimationFrame",
      api,
      javascript,
      eligibility:
        "cold local profile, no byte-ceiling approval, no matched RTT, no first-screen Wasm entry",
    };
  } finally {
    await context.close();
  }
}

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    for (const screen of screens) {
      console.log(JSON.stringify(await firstScreen(browser, screen)));
    }
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
