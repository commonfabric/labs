const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const port = process.env.ROW_SMOKE_PORT || 17364;
const url =
  new URL(process.env.ROW_SMOKE_PATH || "/", "http://127.0.0.1:" + port).href;
const out = process.env.ROW_SMOKE_ARTIFACTS;
if (out) fs.mkdirSync(out, { recursive: true });
const source = (page, value) =>
  page.waitForFunction(
    (value) => document.querySelector("#content").dataset.viewSource === value,
    value,
  );
const shot = (page, name) =>
  out && page.screenshot({ path: out + "/" + name + ".png" });
const open = (page, key) =>
  page.locator("nav [data-workload=" + key + "]").click();
const btn = (page, name) => page.getByRole("button", { name, exact: true });
const matchesTally = (page, option, text) =>
  page.waitForFunction(
    ([option, text]) =>
      document.querySelector("[data-option=" + option + "] .meta")?.textContent
        .includes(text),
    [option, text],
  );
const scoped = (page) =>
  page.locator('#connection[data-transport="scoped"]').waitFor();
const frames = (page) => page.evaluate(() => globalThis.scopedFrames);
const first = (page, title) =>
  page.waitForFunction(
    (title) => document.querySelector(".option h3")?.textContent === title,
    title,
  );
const eventMatches = (request, action) =>
  new URL(request.url()).pathname.endsWith("/api/event") &&
  request.method() === "POST" && request.postDataJSON().action === action;

async function joinConfirmed(page, name) {
  await page.getByLabel("Your name").fill(name);
  const [response] = await Promise.all([
    page.waitForResponse((response) =>
      eventMatches(response.request(), "join")
    ),
    btn(page, "Join").press("Space"),
  ]);
  assert.equal(response.status(), 200);
  const receipt = await response.json();
  assert.equal(receipt.ok, true);
  await page.getByRole("status").filter({ hasText: /^Saved$/ }).waitFor();
  await page.waitForFunction((revision) => {
    const view = document.querySelector("#content");
    return view.dataset.viewSource === "authoritative" &&
      Number(view.dataset.revision) >= revision &&
      !view.querySelector('[aria-label="Like Salad"]').disabled;
  }, receipt.revision);
}

async function heldCast(page, label, color) {
  // A held write can replace its button before a locator click finishes.
  const [request] = await Promise.all([
    page.waitForRequest((request) => {
      if (!eventMatches(request, "cast")) return false;
      const { args } = request.postDataJSON();
      return args.optionId === "salad" && args.color === color;
    }),
    btn(page, label).press("Space"),
  ]);
  return request.postDataJSON().id;
}

function observeScopedFrames() {
  globalThis.scopedFrames = [];
  const BrowserEventSource = globalThis.EventSource;
  globalThis.EventSource = class extends BrowserEventSource {
    constructor(url, options) {
      super(url, options);
      if (new URL(url, location.href).pathname.endsWith("/api/subscribe")) {
        globalThis.lastScopedSource = this;
        this.addEventListener("message", ({ data }) => {
          globalThis.scopedFrames.push(JSON.parse(data));
        });
      }
    }
  };
}

async function verifySharedProfileBootstrap(browser) {
  const context = await browser.newContext();
  const first = await context.newPage();
  const second = await context.newPage();
  first.setDefaultTimeout(8000);
  second.setDefaultTimeout(8000);
  let requests = 0;
  let release;
  const hold = new Promise((resolve) => {
    release = resolve;
  });
  await context.addInitScript(observeScopedFrames);
  await context.route("**/api/session", async (route) => {
    requests++;
    if (requests === 1) await hold;
    return route.continue();
  });
  try {
    await Promise.all([
      first.waitForRequest("**/api/session"),
      first.goto(url),
    ]);
    await second.goto(url);
    await second.waitForFunction(async () => {
      const { pending } = await navigator.locks.query();
      return pending.some(({ name }) => name === "commonfabric-row-session");
    });
    assert.equal(requests, 1);
    release();
    await Promise.all([first, second].map(scoped));
    assert.equal(requests, 2);
    const [firstFeed, secondFeed] = await Promise.all(
      [first, second].map(frames),
    );
    const cookieActor = await first.evaluate(async () =>
      (await (await fetch("api/session")).json()).actor.id
    );
    assert.equal(firstFeed[0].prediction.actor.id, cookieActor);
    assert.equal(secondFeed[0].prediction.actor.id, cookieActor);
    console.log(
      "Concurrent first tabs share one session actor and scoped identity",
    );
  } finally {
    release();
    await context.close();
  }
}

async function verifyReader(browser) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(new URL("?plan=topics&role=reader", url).href);
    await scoped(page);
    assert.equal(await btn(page, "File topic").count(), 0);
    await page.getByLabel("Search topics", { exact: true }).fill("collect sug");
    await btn(page, "Search").click();
    await page.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    assert.deepEqual(await page.locator(".topic-link").allTextContents(), [
      "#1 Lunch venue shortlist",
    ]);
    await open(page, "fabrichat");
    await page.getByText("Lunch at twelve?", { exact: true }).waitFor();
    assert.equal(await btn(page, "Send message").count(), 0);
    await btn(page, "2 replies").click();
    await page.getByText("Yes, see you there.", { exact: true }).waitFor();
    assert.equal(await btn(page, "Send reply").count(), 0);
    await open(page, "home");
    await page.getByRole("link", { name: "Open room" }).waitFor();
    assert.equal(await btn(page, "Save profile").count(), 0);
    assert.equal(await btn(page, "Create private room").count(), 0);
    await open(page, "lunch_poll");
    await page.getByRole("heading", { name: "Ranked lunch options" }).waitFor();
    assert.equal(await btn(page, "Join").count(), 0);
    assert.equal(await btn(page, "Like Noodles").isDisabled(), true);
    console.log(
      "Reader can search and view each workload with write controls unavailable",
    );
  } finally {
    await context.close();
  }
}

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const failures = [];
  try {
    const pages = await Promise.all(
      [browser.newContext(), browser.newContext(), browser.newContext()].map(
        async (context) => (await context).newPage(),
      ),
    );
    const [a, b, c] = pages;
    const viewRequests = new Map(pages.map((page) => [page, []]));
    for (const page of pages) {
      await page.addInitScript(observeScopedFrames);
      page.on("request", (request) => {
        if (new URL(request.url()).pathname.endsWith("/api/view")) {
          viewRequests.get(page).push(request.url());
        }
      });
      page.setDefaultTimeout(8000);
      page.on("pageerror", (error) => failures.push(error.toString()));
    }
    await Promise.all(pages.map((p) => p.goto(url)));
    await Promise.all(pages.map(scoped));
    const ids = await Promise.all(
      pages.map((p) =>
        p.evaluate(() =>
          fetch("api/session").then((r) => r.json()).then((d) => d.actor.id)
        )
      ),
    );
    assert.equal(new Set(ids).size, 3);
    for (const [index, page] of pages.entries()) {
      const initial = (await frames(page))[0];
      assert.equal(initial.kind, "snapshot");
      assert.equal(initial.prediction.actor.id, ids[index]);
    }
    const observerReads = pages.map((page) => viewRequests.get(page).length);
    console.log("Three distinct browser actors");
    await joinConfirmed(a, "Rina");
    let releaseCast;
    const holdCast = new Promise((resolve) => {
      releaseCast = resolve;
    });
    let committedCastId;
    await a.route("**/api/event", async (route) => {
      const event = route.request().postDataJSON();
      if (event.action === "cast") {
        await holdCast;
      }
      return route.continue();
    });
    try {
      committedCastId = await heldCast(a, "Like Salad", "green");
      await source(a, "prediction");
      await first(a, "Salad");
      const wasm = Number(
        await a.locator("#content").getAttribute("data-wasm-evaluations"),
      );
      assert.ok(wasm > 0);
      console.log("Rust Wasm predicted Salad first while the POST was held");
    } finally {
      releaseCast();
    }
    await Promise.all(pages.map(async (p) => {
      await source(p, "authoritative");
      await first(p, "Salad");
      await matchesTally(p, "salad", "1 liked");
    }));
    for (const [index, observer] of [[1, b], [2, c]]) {
      const feed = await frames(observer);
      assert.equal(feed[0].kind, "snapshot");
      assert.ok(
        feed.some(({ kind, changes }) =>
          kind === "delta" && changes.some(({ path }) => path[0] === "view")
        ),
      );
      assert.equal(viewRequests.get(observer).length, observerReads[index]);
    }
    console.log(
      "Remote browser votes converged from scoped deltas without a view GET",
    );
    await a.unroute("**/api/event");
    const settledRevision = await a.locator("#content").getAttribute(
      "data-revision",
    );
    assert.ok(committedCastId);
    let releaseRefusal;
    const holdRefusal = new Promise((resolve) => {
      releaseRefusal = resolve;
    });
    let refusalStatus;
    await a.route("**/api/event", async (route) => {
      const event = route.request().postDataJSON();
      if (event.action !== "cast") return route.continue();
      await holdRefusal;
      // Reuse a committed receipt with different input to get a real server refusal.
      const response = await route.fetch({
        postData: { ...event, id: committedCastId },
      });
      refusalStatus = response.status();
      await route.fulfill({ response });
    });
    try {
      await heldCast(a, "Rule out Salad", "red");
      await source(a, "prediction");
      await first(a, "Noodles");
      await matchesTally(a, "salad", "1 ruled out");
    } finally {
      releaseRefusal();
    }
    await a.getByRole("status").filter({
      hasText: "Event ID was already used with different input",
    }).waitFor();
    assert.equal(refusalStatus, 409);
    assert.equal(await btn(a, "Retry").count(), 0);
    await Promise.all(pages.map(async (p) => {
      await source(p, "authoritative");
      await first(p, "Salad");
      await matchesTally(p, "salad", "1 liked");
      assert.equal(
        await p.locator("#content").getAttribute("data-revision"),
        settledRevision,
      );
    }));
    console.log(
      "Real server refusal rolled back the Wasm prediction at the same revision",
    );
    await a.unroute("**/api/event");
    await btn(a, "Rule out Salad").click();
    await Promise.all(pages.map(async (p) => {
      await source(p, "authoritative");
      await first(p, "Noodles");
      await matchesTally(p, "salad", "1 ruled out");
    }));
    await c.goto("about:blank");
    const attempts = [];
    let originalReceiptRevision;
    await a.route("**/api/event", async (route) => {
      attempts.push(route.request().postDataJSON());
      if (attempts.length > 1) return route.continue();
      const response = await route.fetch();
      assert.equal(response.status(), 200);
      originalReceiptRevision = (await response.json()).revision;
      await route.abort("connectionreset");
    });
    await btn(a, "Neutral Salad").click();
    await btn(a, "Retry").waitFor();
    await joinConfirmed(b, "Ben");
    await btn(b, "Like Noodles").click();
    await matchesTally(a, "noodles", "1 liked");
    await btn(a, "Retry").click();
    await a.getByText("Saved", { exact: true }).waitFor();
    await a.unroute("**/api/event");
    assert.equal(attempts.length, 2);
    assert.deepEqual(attempts[0], attempts[1]);
    assert.ok(
      Number(await a.locator("#content").getAttribute("data-revision")) >
        originalReceiptRevision,
    );
    await matchesTally(a, "noodles", "1 liked");
    const beforeReconnect = viewRequests.get(c).length;
    await c.goto(url);
    await scoped(c);
    await matchesTally(c, "noodles", "1 liked");
    await matchesTally(c, "salad", "1 neutral · 0 ruled out");
    assert.equal(
      await c.evaluate(async () =>
        (await (await fetch("api/session")).json()).actor.id
      ),
      ids[2],
    );
    assert.equal((await frames(c))[0].kind, "snapshot");
    assert.equal(viewRequests.get(c).length, beforeReconnect);
    console.log(
      "Third browser reconnected as the same observer and caught up from a snapshot",
    );
    await Promise.all(
      pages.map((p) => matchesTally(p, "salad", "1 neutral · 0 ruled out")),
    );
    const beforeDivergence = viewRequests.get(c).length;
    const badFrameRendered = await c.evaluate(() => {
      const revision = Number(
        document.querySelector("#content").dataset.revision,
      );
      const original =
        document.querySelector("[data-option=noodles] .meta").textContent;
      globalThis.lastScopedSource.dispatchEvent(
        new MessageEvent("message", {
          data: JSON.stringify({
            kind: "delta",
            base: revision,
            revision: revision + 1,
            changes: [
              { path: ["view", "ranking", 0, "green"], value: 999 },
              { path: ["view", "missing", "field"], value: true },
            ],
          }),
        }),
      );
      return document.querySelector("[data-option=noodles] .meta")
        .textContent !== original;
    });
    assert.equal(badFrameRendered, false);
    await scoped(c);
    await matchesTally(c, "noodles", "1 liked");
    assert.equal((await frames(c)).at(-1).kind, "snapshot");
    assert.equal(viewRequests.get(c).length, beforeDivergence);
    console.log(
      "Malformed delta stayed off-screen and recovery reopened the scoped feed",
    );
    const salad = a.locator('[data-option="salad"]');
    const saladNode = await salad.elementHandle();
    await btn(a, "Neutral Salad").focus();
    await btn(b, "Rule out Noodles").click();
    await matchesTally(a, "noodles", "1 ruled out");
    await first(a, "Salad");
    assert.equal(
      await salad.evaluate((row, original) => row === original, saladNode),
      true,
    );
    assert.equal(
      await btn(a, "Neutral Salad").evaluate((button) =>
        button === document.activeElement &&
        button.getAttribute("aria-pressed") === "true"
      ),
      true,
    );
    await saladNode.dispose();
    console.log(
      "A remote ranking reorder preserves the focused keyed option and its own mark",
    );
    await shot(a, "lunch-poll");
    console.log(
      "Three browsers agree after recast and an exact-ID retry of a committed neutral vote",
    );
    await Promise.all(pages.map((p) => open(p, "fabrichat")));
    await Promise.all(pages.map(scoped));
    const chatReads = viewRequests.get(c).length;
    const chatFrameOffset = (await frames(c)).length;
    await a.getByLabel("Message General").fill("Lunch at twelve?");
    await btn(a, "Send message").click();
    await Promise.all(
      pages.map((p) =>
        p.getByText("Lunch at twelve?", { exact: true }).waitFor()
      ),
    );
    await btn(b, "Reply").click();
    await b.getByLabel("Your reply").fill("Yes, see you there.");
    await btn(b, "Send reply").click();
    await btn(c, "1 reply").click();
    await c.getByText("Yes, see you there.", { exact: true }).waitFor();
    assert.equal(viewRequests.get(c).length, chatReads);
    const messageDeltas = (await frames(c)).slice(chatFrameOffset).filter((
      { kind },
    ) => kind === "delta");
    assert.equal(messageDeltas.length, 2);
    assert.ok(
      messageDeltas.every(({ changes }) =>
        changes.some(({ path, splice }) =>
          path.join("/") === "view/messages" && splice?.items.length === 1
        )
      ),
    );
    await shot(c, "fabrichat");
    console.log("Send and reply observed across browsers");
    const reply = c.getByLabel("Your reply");
    await reply.focus();
    await reply.dispatchEvent("compositionstart");
    await reply.fill("Draft while composing");
    const composerNode = await reply.elementHandle();
    await reply.evaluate((input) => input.form.requestSubmit());
    await a.getByLabel("Message General").fill("An unrelated message");
    await btn(a, "Send message").click();
    await c.getByText("An unrelated message", { exact: true }).waitFor();
    assert.equal(
      await reply.evaluate((input, original) =>
        input === original &&
        input === document.activeElement &&
        input.value === "Draft while composing", composerNode),
      true,
    );
    assert.equal(
      await c.getByText("Draft while composing", { exact: true }).count(),
      0,
    );
    await reply.dispatchEvent("compositionend");
    const submitted = c.waitForRequest((request) =>
      eventMatches(request, "reply")
    );
    await btn(c, "Send reply").press("Space");
    assert.equal(
      (await submitted).postDataJSON().args.text,
      "Draft while composing",
    );
    await c.getByText("Draft while composing", { exact: true }).waitFor();
    await c.waitForFunction(() =>
      document.querySelector(".thread textarea")?.value === ""
    );
    await composerNode.dispose();
    console.log(
      "Remote update preserves the composing reply and one send clears its field",
    );
    await Promise.all([open(a, "home"), open(b, "home")]);
    await a.getByLabel("Name", { exact: true }).fill("Rina");
    await a.getByLabel("Bio").fill("Testing the compiled workspace.");
    await btn(a, "Save profile").click();
    await a.getByText("Saved", { exact: true }).waitFor();
    await a.getByLabel("Private room name").fill("Rina room");
    await btn(a, "Create private room").click();
    const room = a.locator(".room").filter({ hasText: "Rina room" });
    await btn(room, "Select").click();
    await btn(room, "Selected").waitFor();
    assert.equal(await b.getByLabel("Name", { exact: true }).inputValue(), "");
    assert.equal(await b.getByText("Rina room", { exact: true }).count(), 0);
    await shot(a, "home");
    const link = room.getByRole("link", { name: "Open room" });
    const hash = await link.getAttribute("href");
    await link.click();
    await a.getByLabel("Message Rina room").fill("Private hello");
    await btn(a, "Send message").click();
    await a.getByText("Private hello", { exact: true }).waitFor();
    await a.reload();
    await a.getByRole("heading", { name: "Rina room", exact: true }).waitFor();
    await a.getByLabel("Message Rina room").waitFor();
    await a.getByText("Private hello", { exact: true }).waitFor();
    await b.goto(url + hash);
    await b.locator("#notice.error").waitFor();
    assert.equal(
      await b.getByText("Private hello", { exact: true }).count(),
      0,
    );
    assert.equal(
      await b.getByRole("button", { name: "Send message" }).count(),
      0,
    );
    const outsiderFrames = JSON.stringify(await frames(b));
    assert.equal(outsiderFrames.includes("Private hello"), false);
    assert.equal(outsiderFrames.includes("Rina room"), false);
    console.log(
      "Home profile/room private, private Chat works for owner and is denied to outsider",
    );
    await Promise.all(pages.map((p) => open(p, "topics")));
    await a.getByLabel("Title", { exact: true }).fill("Lunch venue shortlist");
    await a.getByLabel("Description").fill(
      "Collect suggestions before Friday.",
    );
    await btn(a, "File topic").click();
    await Promise.all(
      pages.map((p) =>
        p.getByRole("button", { name: /Lunch venue shortlist/ }).waitFor()
      ),
    );
    await b.getByLabel("Title", { exact: true }).fill("Friday team schedule");
    await b.getByLabel("Description").fill("Check calendar conflicts.");
    await btn(b, "File topic").click();
    await b.getByRole("button", { name: /Friday team schedule/ }).click();
    await b.getByLabel("Related topic").selectOption({
      label: "#1 Lunch venue shortlist",
    });
    await btn(b, "Add reference").click();
    await c.getByRole("button", { name: /Friday team schedule/ }).click();
    await c.locator(".text-button").filter({ hasText: "Lunch venue shortlist" })
      .waitFor();
    await shot(c, "topics");
    console.log("Two topics and reference converge on third browser");
    await c.getByLabel("Search topics", { exact: true }).fill("collect sug");
    await btn(c, "Search").click();
    await c.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    assert.deepEqual(await c.locator(".topic-link").allTextContents(), [
      "#1 Lunch venue shortlist",
    ]);
    await btn(c, "Clear search").click();
    await c.getByRole("button", { name: /Friday team schedule/ }).waitFor();
    console.log(
      "Topics search matches an indexed body prefix and restores the board",
    );

    await c.route(
      (requestUrl) => requestUrl.pathname.endsWith("/api/subscribe"),
      (route) => route.fulfill({ status: 404, body: "Not found" }),
    );
    const beforeLegacy = viewRequests.get(c).length;
    await c.reload();
    await c.locator('#connection[data-transport="legacy"]').waitFor();
    await c.getByRole("button", { name: /Friday team schedule/ }).waitFor();
    assert.ok(viewRequests.get(c).length > beforeLegacy);
    console.log(
      "Hosts without scoped subscriptions still load via the legacy feed",
    );
    assert.deepEqual(failures, []);
    await verifySharedProfileBootstrap(browser);
    await verifyReader(browser);
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
