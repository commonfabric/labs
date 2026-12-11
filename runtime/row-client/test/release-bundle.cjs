const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin, arrayKernel) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    let allowButton;
    const holdButton = new Promise((resolve) => {
      allowButton = resolve;
    });
    await page.route("**/src/bindings/cf-button.js", async (route) => {
      await holdButton;
      await route.continue();
    });
    let casts = 0;
    page.on("request", (request) => {
      if (
        request.method() === "POST" &&
        new URL(request.url()).pathname === "/api/event" &&
        request.postDataJSON()?.action === "cast"
      ) casts++;
    });
    const wasm = page.waitForResponse((response) =>
      new URL(response.url()).pathname === "/core.wasm"
    );
    const plan = page.waitForRequest((request) =>
      new URL(request.url()).pathname === "/plans/lunch_poll.json"
    );
    await page.goto(origin + "/#lunch_poll");
    await page.getByRole("heading", {
      name: /^(?:Ranked lunch options|Vote on lunch options)$/,
    }).waitFor();
    await page.getByLabel("Your name").fill("Release voter");
    await page.getByRole("button", { name: "Join", exact: true }).click();
    const result = await wasm;
    assert.ok(result.ok());
    assert.equal(result.headers()["content-type"], "application/wasm");
    const like = page.getByRole("button", { name: "Like Salad", exact: true });
    assert.equal(await like.evaluate((el) => el.localName), "button");
    const descriptor = await page.request.get(
      origin + "/api/descriptor?workload=lunch_poll",
    );
    const digest = (await descriptor.json()).digest;
    assert.equal(
      new URL((await plan).url()).searchParams.get("digest"),
      digest,
    );
    const before = Number(
      await page.locator("#content").getAttribute("data-wasm-evaluations"),
    );
    let releaseCast;
    const castHeld = new Promise((resolve) => releaseCast = resolve);
    const holdCast = async (route) => {
      if (route.request().postDataJSON()?.action === "cast") await castHeld;
      await route.continue();
    };
    await page.route("**/api/event", holdCast);
    try {
      await like.click();
      await page.locator('#content[data-view-source="prediction"]').waitFor();
      await page.getByText("1 liked", { exact: false }).first().waitFor();
      assert.equal(
        Number(
          await page.locator("#content").getAttribute("data-wasm-evaluations"),
        ),
        before + 1,
      );
    } finally {
      releaseCast();
      await page.unroute("**/api/event", holdCast);
    }
    const neutral = page.getByRole("button", {
      name: "Neutral Salad",
      exact: true,
    });
    await page.locator("#notice").filter({ hasText: /^Saved$/ }).waitFor();
    await neutral.focus();
    allowButton();
    await page.locator('cf-button[aria-label="Neutral Salad"]').waitFor();
    assert.equal(
      await neutral.evaluate((el) => el === el.ownerDocument.activeElement),
      true,
    );
    await neutral.press("Space");
    await page.locator(
      'cf-button[aria-label="Neutral Salad"][aria-pressed="true"]',
    ).waitFor();
    await page.locator("#notice").filter({ hasText: /^Saved$/ }).waitFor();
    await like.press("Enter");
    await page.locator(
      'cf-button[aria-label="Like Salad"][aria-pressed="true"]',
    ).waitFor();
    assert.equal(casts, 3);
    await page.goto(origin + "/default/top/1");
    await page.getByRole("heading", { name: /Release launch/ }).waitFor();
    let searchAssets = 0;
    let textAssets = 0;
    page.on("request", (request) => {
      const { pathname } = new URL(request.url());
      if (pathname === "/search.wasm") searchAssets++;
      if (pathname === "/text.wasm") textAssets++;
    });
    await page.goto(origin + "/#topics");
    await page.getByRole("heading", { name: "Board" }).waitFor();
    const input = page.getByLabel("Search topics", { exact: true });
    await input.waitFor();
    assert.equal(
      searchAssets,
      0,
      "No search module on the Topics first screen",
    );

    let release;
    const hold = new Promise((resolve) => {
      release = resolve;
    });
    let requested;
    const searchRequest = new Promise((resolve) => {
      requested = resolve;
    });
    let routed;
    const forwarded = new Promise((resolve) => {
      routed = resolve;
    });
    await page.route("**/api/search/subscribe?**", async (request) => {
      requested();
      await hold;
      await request.continue();
      routed();
    }, { times: 1 });
    const lazy = page.waitForResponse((response) =>
      new URL(response.url()).pathname === "/search.wasm"
    );
    try {
      await input.fill("!!!");
      await page.getByRole("button", { name: "Search", exact: true }).click();
      await searchRequest;
      const sidecar = await lazy;
      assert.ok(sidecar.ok());
      assert.equal(sidecar.headers()["content-type"], "application/wasm");
      // The authority response has not arrived. Only the local tokenizer can
      // recognize this query as empty while its request is held.
      await page.getByText("0 matches", { exact: true }).waitFor();
    } finally {
      release();
    }
    await forwarded;
    await input.fill("release");
    await page.getByRole("button", { name: "Search", exact: true }).click();
    await page.getByText("1 match", { exact: true }).waitFor();
    assert.equal(searchAssets, 1, "The normal query reuses the lazy worker");
    assert.equal(textAssets, 0, "Ordinary search needs no normalization data");
    const [normalized, summed, selected] = await page.evaluate(
      (kernel) =>
        new Promise((resolve, reject) => {
          const worker = new Worker("/wasm-worker.js", { type: "module" });
          const replies = new Map();
          const onFailure = (error) => {
            clearTimeout(timeout);
            worker.terminate();
            reject(error);
          };
          const timeout = setTimeout(
            () => onFailure("Operation worker timed out"),
            5000,
          );
          worker.onerror = (error) => onFailure(error.message);
          worker.onmessage = ({ data }) => {
            replies.set(data.id, data.reply);
            if (replies.size === 3) {
              clearTimeout(timeout);
              worker.terminate();
              resolve([
                replies.get("normalize"),
                replies.get("sum"),
                replies.get("select"),
              ]);
            }
          };
          const send = (id, family, operation, inputs) =>
            worker.postMessage({
              kind: "operation",
              id,
              request: { version: 1, family, operation, inputs, fuel: 32768 },
            });
          const utf16 = (value) => ({ kind: "utf16", value });
          const number = (value) => ({ kind: "f64", value });
          send("normalize", "text", "normalize", [
            utf16([0x65, 0x0301, 0xd800]),
            utf16([78, 70, 67]),
          ]);
          // CRSF for a closed verified Number × Number → Number add function.
          const module = "435253460101020202020202020102030000010302";
          send("sum", "callback", "reduce", [
            {
              kind: "array",
              value: [number("3ff0000000000000"), number("4000000000000000")],
            },
            utf16(Array.from(module, (digit) => digit.charCodeAt(0))),
            { kind: "int", value: "0" },
            number("0000000000000000"),
          ]);
          send("select", "callback", "structured", [
            {
              kind: "array",
              value: [number("3ff0000000000000"), number("4008000000000000")],
            },
            utf16(Array.from(kernel, (unit) => unit.charCodeAt(0))),
          ]);
        }),
      arrayKernel,
    );
    assert.deepEqual(normalized.output, {
      kind: "utf16",
      value: [0xe9, 0xd800],
    });
    assert.deepEqual(summed.output, { kind: "f64", value: "4008000000000000" });
    assert.deepEqual(selected.output, {
      kind: "array",
      value: [
        { kind: "f64", value: "3ff0000000000000" },
        { kind: "f64", value: "4008000000000000" },
      ],
    });
    assert.equal(textAssets, 1);
    assert.equal(searchAssets, 1);
    await page.goto(origin + "/source/topics");
    await page.getByRole("heading", { name: "Topics pattern source" })
      .waitFor();
    await page.getByText("export default", { exact: false }).last().waitFor();
    await page.goto(origin + "/implementation");
    assert.equal(await page.title(), "Changed without restart");
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
}

check(process.argv[2], process.argv[3]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
