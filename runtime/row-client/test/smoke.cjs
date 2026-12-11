const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const port = process.env.ROW_SMOKE_PORT;
assert.ok(port, "A disposable row server port is required");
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
const currentFabriChat = process.env.ROW_ALLOW_LEGACY_FABRICHAT !== "1";
const editedChatRoot = "Lunch moved to one";
const editedChatReply = "I can make one.";
const first = (page, title) =>
  page.waitForFunction(
    (title) => {
      const summary = document.querySelector(".poll-standing-title");
      return summary
        ? summary.textContent === "#1 " + title
        : document.querySelector(".option h3")?.textContent === title;
    },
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

async function committedCast(writer, label, viewers, tally, action = "cast") {
  const [response] = await Promise.all([
    writer.waitForResponse((response) =>
      eventMatches(response.request(), action)
    ),
    (typeof label === "string" ? btn(writer, label) : label).press("Space"),
  ]);
  assert.equal(response.status(), 200);
  const receipt = await response.json();
  for (const viewer of viewers) {
    await viewer.waitForFunction(
      ([expected, revision]) => {
        const content = document.querySelector("#content");
        return content.dataset.viewSource === "authoritative" &&
          Number(content.dataset.revision) >= revision &&
          content.querySelector("[data-option=tacos] .meta")?.textContent ===
            expected;
      },
      [tally, receipt.revision],
    );
  }
  await writer.getByRole("status").filter({ hasText: /^Saved$/ }).waitFor();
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
  await context.route(new RegExp("/api/first[?]"), async (route) => {
    requests++;
    if (requests === 1) await hold;
    return route.continue();
  });
  try {
    await Promise.all([
      first.waitForRequest(new RegExp("/api/first[?]")),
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
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.setDefaultTimeout(8000);
    await page.goto(new URL("?plan=topics&role=reader", url).href);
    try {
      await scoped(page);
    } catch (error) {
      const status = await page.locator("#connection").textContent();
      const notice = await page.locator("#notice").textContent();
      throw new Error(
        `Reader did not connect: ${status}, ${notice}, ${errors.join(", ")}`,
        { cause: error },
      );
    }
    assert.equal(await btn(page, "File topic").count(), 0);
    await page.getByLabel("Search topics", { exact: true }).fill("collect sug");
    await btn(page, "Search").click();
    await page.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    assert.deepEqual(
      await page.locator(".topic-link").evaluateAll((items) =>
        items.map((item) => item.getAttribute("aria-label"))
      ),
      [
        "#1 Lunch venue shortlist",
      ],
    );
    await open(page, "fabrichat");
    const rootText = currentFabriChat ? editedChatRoot : "Lunch at twelve?";
    const replyText = currentFabriChat
      ? editedChatReply
      : "Yes, see you there.";
    await page.getByText(rootText, { exact: true }).waitFor();
    assert.equal(await btn(page, "Send message").count(), 0);
    await btn(page, "2 replies").click();
    await page.getByText(replyText, { exact: true }).waitFor();
    assert.equal(await btn(page, "Send reply").count(), 0);
    await open(page, "home");
    await page.getByRole("link", { name: "Open room" }).waitFor();
    assert.equal(await btn(page, "Save profile").count(), 0);
    assert.equal(await btn(page, "Create private room").count(), 0);
    await homeTab(page, "Profile");
    assert.equal(await btn(page, "Create profile").count(), 0);
    await open(page, "lunch_poll");
    await page.getByRole("heading", {
      name: /^(?:Ranked lunch options|Vote on lunch options)$/,
    }).waitFor();
    assert.equal(await btn(page, "Join").count(), 0);
    const votes = page.getByRole("button", {
      name: /^(?:Like|Neutral|Rule out) Noodles$/,
    });
    if (await page.locator(".poll-compact").count()) {
      assert.equal(await votes.count(), 0);
    } else {
      assert.equal(await votes.count(), 3);
      for (const vote of await votes.all()) {
        assert.equal(await vote.isDisabled(), true);
      }
    }
    console.log(
      "Reader can search and view each workload with write controls unavailable",
    );
  } finally {
    await context.close();
  }
}

async function homeTab(page, name) {
  const tab = page.locator(".home-tabs").getByRole("link", {
    name,
    exact: true,
  });
  if (process.env.ROW_ALLOW_LEGACY_HOME !== "1" || await tab.count()) {
    await tab.click();
  }
}

async function verifyOfflineRoleChange(browser) {
  const context = await browser.newContext();
  try {
    const writer =
      await (await context.request.get(new URL("api/session", url).href))
        .json();
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(new URL("?plan=home&role=reader", url).href);
    await scoped(page);
    await homeTab(page, "Profile");
    await page.getByLabel("Name", { exact: true }).fill("Offline fixture");
    await page.getByRole("button", { name: /^(Create|Save) profile$/ }).click();
    await page.getByRole("status").filter({ hasText: /^Saved$/ }).waitFor();
    await context.setOffline(true);
    await page.getByRole("heading", { name: /Your profiles?/ }).waitFor({
      state: "hidden",
    });
    await context.clearCookies();
    await context.setOffline(false);
    await scoped(page);
    const reader =
      await (await context.request.get(new URL("api/session", url).href))
        .json();
    assert.notEqual(reader.actor.id, writer.actor.id);
    assert.equal(reader.actor.role, "reader");
    assert.equal(
      await page.getByText("Offline fixture", { exact: true }).count(),
      0,
    );
    assert.equal(await btn(page, "Save profile").count(), 0);
    console.log(
      "Reconnect reauthorizes the cookie and clears a former private profile",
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
    const viewport = out ? { width: 1024, height: 768 } : undefined;
    const pages = await Promise.all(
      ["America/Los_Angeles", "Asia/Tokyo", "UTC"].map(async (timezoneId) =>
        (await browser.newContext({ viewport, timezoneId })).newPage()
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
    if (process.env.ROW_ALLOW_LEGACY_LUNCH !== "1") {
      for (const page of pages) {
        assert.equal(
          await page.locator("#content").getAttribute("data-template"),
          "authored",
        );
      }
    }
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
    const period = (await frames(a))[0].view.period;
    if (period) {
      const format = new Intl.DateTimeFormat("en-US", {
        dateStyle: "full",
        timeZone: "UTC",
      });
      const expected = format.format(new Date(period.date + "T00:00:00Z")) +
        " · " + period.timezone;
      for (const page of pages) {
        assert.equal(
          await page.locator("[data-poll-period]").innerText(),
          expected,
        );
      }
    }

    assert.equal(
      await a.getByRole("region", { name: "Top choice" }).count(),
      0,
    );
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
      await a.getByRole("region", { name: "Top choice" })
        .getByRole("heading", { name: "Salad", exact: true }).waitFor();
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
    await a.context().setOffline(true);
    await source(a, "stale");
    assert.equal(await btn(a, "Neutral Salad").isDisabled(), true);
    await btn(b, "Like Noodles").click();
    await matchesTally(b, "noodles", "1 liked");
    await matchesTally(a, "noodles", "1 ruled out");
    await a.context().setOffline(false);
    await scoped(a);
    await source(a, "authoritative");
    await matchesTally(a, "noodles", "1 liked");
    assert.equal(await btn(a, "Neutral Salad").isEnabled(), true);
    console.log(
      "Offline browser shows stale votes with writes disabled and reconnect restores authority",
    );

    console.log(
      "A remote ranking reorder preserves the focused keyed option and its own mark",
    );
    await shot(a, "lunch-poll");
    console.log(
      "Three browsers agree after recast and an exact-ID retry of a committed neutral vote",
    );
    await joinConfirmed(c, "Cam");
    await a.getByRole("region", { name: "Poll details" })
      .getByText(/^3 joined · 10 options(?: · \d+ votes? today)?$/).waitFor();
    await committedCast(
      a,
      "Like Tacos",
      pages,
      "1 liked · 0 neutral · 0 ruled out",
    );
    await committedCast(
      b,
      "Neutral Tacos",
      pages,
      "1 liked · 1 neutral · 0 ruled out",
    );
    await committedCast(
      c,
      "Rule out Tacos",
      pages,
      "1 liked · 1 neutral · 1 ruled out",
    );
    for (
      const [viewer, mark] of [[a, "Like"], [b, "Neutral"], [c, "Rule out"]]
    ) {
      assert.equal(
        await btn(viewer, `${mark} Tacos`).getAttribute("aria-pressed"),
        "true",
      );
    }
    await committedCast(
      a,
      "Rule out Tacos",
      pages,
      "0 liked · 1 neutral · 2 ruled out",
    );
    const ownClear = a.locator("[data-option=tacos]").getByRole("button", {
      name: "Clear my red vote",
    });
    if (process.env.ROW_ALLOW_LEGACY_LUNCH === "1" && !await ownClear.count()) {
      await committedCast(
        a,
        "Rule out Tacos",
        pages,
        "0 liked · 1 neutral · 1 ruled out",
      );
    } else {
      await committedCast(
        a,
        ownClear,
        pages,
        "0 liked · 1 neutral · 1 ruled out",
        "clearMyVote",
      );
      assert.equal(await ownClear.count(), 0);
    }
    assert.equal(
      await btn(a, "Rule out Tacos").getAttribute("aria-pressed"),
      "false",
    );
    console.log(
      "Three joined profiles cast, recast and removed a mark through the authored Lunch Poll",
    );
    if (process.env.ROW_ALLOW_LEGACY_LUNCH !== "1") {
      const host = (page) => page.getByRole("region", { name: "Poll host" });
      const firstHost = host(a);
      const nextHost = host(b);
      await nextHost.getByRole("button", { name: "Claim host" }).waitFor();
      assert.equal(
        await nextHost.getByRole("button", { name: "Add option" }).count(),
        0,
      );
      await firstHost.getByLabel("New option").fill("Rice bowl");
      await firstHost.getByRole("button", { name: "Add option" }).click();
      await Promise.all(
        pages.map((page) => btn(page, "Like Rice bowl").waitFor()),
      );
      await nextHost.getByRole("button", { name: "Claim host" }).click();
      await firstHost.getByRole("button", { name: "Claim host" }).waitFor();
      await nextHost.getByLabel("Option to edit").selectOption({
        label: "Rice bowl",
      });
      await nextHost.getByLabel("Updated option title").fill("Noodle bowl");
      await nextHost.getByRole("button", { name: "Save option title" }).click();
      await Promise.all(
        pages.map((page) => btn(page, "Like Noodle bowl").waitFor()),
      );
      await b.reload();
      await scoped(b);
      await btn(b, "Like Noodle bowl").waitFor();
      await host(b).getByRole("button", { name: "Add option" }).waitFor();
      console.log(
        "Authored Lunch Poll added and renamed an option across three browsers after host takeover",
      );
      await btn(a, "Like Noodle bowl").click();
      await a.locator(".option").filter({ hasText: "Noodle bowl" }).getByText(
        "1 liked · 0 neutral · 0 ruled out",
      ).waitFor();
      assert.equal(
        await a.getByText("Remove Noodle bowl", { exact: true }).count(),
        0,
      );
      const remove = b.getByText("Remove Noodle bowl", { exact: true });
      await remove.click();
      await b.getByRole("button", { name: "Yes, remove" }).waitFor();
      await remove.click();
      await b.getByRole("button", { name: "Yes, remove" }).waitFor({
        state: "hidden",
      });
      await btn(b, "Like Noodle bowl").waitFor();
      await remove.click();
      await b.getByRole("button", { name: "Yes, remove" }).click();
      await Promise.all(
        pages.map((page) =>
          btn(page, "Like Noodle bowl").waitFor({ state: "detached" })
        ),
      );
      await btn(a, "Like Soup").click();
      await btn(c, "Neutral Curry").click();
      await a.locator('#vote-green-soup[aria-pressed="true"]').waitFor();
      await c.locator('#vote-yellow-curry[aria-pressed="true"]').waitFor();
      assert.equal(
        await a.getByText("Reset votes", { exact: true }).count(),
        0,
      );
      const reset = b.getByText("Reset votes", { exact: true });
      await reset.click();
      await b.getByRole("button", { name: "Yes, reset" }).waitFor();
      await reset.click();
      await b.getByRole("button", { name: "Yes, reset" }).waitFor({
        state: "hidden",
      });
      await a.locator('#vote-green-soup[aria-pressed="true"]').waitFor();
      await reset.click();
      await b.getByRole("button", { name: "Yes, reset" }).click();
      await a.locator('#vote-green-soup[aria-pressed="false"]').waitFor();
      await c.locator('#vote-yellow-curry[aria-pressed="false"]').waitFor();
      await btn(a, "Like Soup").click();
      await a.locator('#vote-green-soup[aria-pressed="true"]').waitFor();
      console.log(
        "Host reset cleared peer marks and the same color cast in the new round",
      );
    }
    await Promise.all(pages.map((p) => open(p, "fabrichat")));
    await Promise.all(pages.map(scoped));
    await Promise.all(
      pages.map((page) =>
        page.locator('#content[data-template="authored"]').waitFor()
      ),
    );
    const chatReads = viewRequests.get(c).length;
    const chatFrameOffset = (await frames(c)).length;
    const message = a.getByLabel("Message General");
    assert.equal(await message.getAttribute("maxlength"), null);
    await message.fill("Text with another line");
    await message.press("Shift+Enter");
    assert.equal(await message.inputValue(), "Text with another line\n");
    await message.fill("   ");
    const [refusedMessage] = await Promise.all([
      a.waitForResponse((response) =>
        eventMatches(response.request(), "sendComposer")
      ),
      message.press("Enter"),
    ]);
    assert.equal(refusedMessage.status(), 422);
    await a.waitForFunction(() =>
      document.querySelector("#content textarea")?.value === "   " &&
      document.querySelector("#content button[type=submit]")?.disabled === false
    );
    await message.fill("Lunch at twelve?");
    await message.press("Enter");
    await Promise.all(
      pages.map((p) =>
        p.getByText("Lunch at twelve?", { exact: true }).waitFor()
      ),
    );
    const localReplyRequests = [];
    const observeReply = (request) => {
      if (
        request.method() === "POST" &&
        new URL(request.url()).pathname.endsWith("/api/event")
      ) {
        localReplyRequests.push(request);
      }
    };
    b.on("request", observeReply);
    await btn(b, "Reply").click();
    await b.getByLabel("Your reply").waitFor();
    assert.equal(
      await b.getByLabel("Your reply").getAttribute("maxlength"),
      null,
    );
    b.off("request", observeReply);
    assert.equal(localReplyRequests.length, 0);
    await b.getByLabel("Your reply").fill("Yes, see you there.");
    await btn(b, "Reply").click();
    await b.getByLabel("Your reply").waitFor({ state: "detached" });
    await btn(b, "Reply").click();
    assert.equal(
      await b.getByLabel("Your reply").inputValue(),
      "Yes, see you there.",
    );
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
      eventMatches(request, currentFabriChat ? "postReply" : "reply")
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
    if (currentFabriChat) {
      const chatRow = (page, text) =>
        page.locator(".chat-message-row").filter({
          has: page.getByText(text, { exact: true }),
        });
      const rootText = "Lunch at twelve?";
      const react = (page, text) =>
        chatRow(page, text).getByLabel("Add reaction", {
          exact: true,
        });
      const count = (page, text, label) =>
        chatRow(page, text).getByText(label, { exact: true });
      await react(a, rootText).click();
      await chatRow(a, rootText).getByRole("button", {
        name: "Add 👍 reaction",
        exact: true,
      }).click();
      await count(b, rootText, "👍 1").click();
      await Promise.all(
        pages.map((page) => count(page, rootText, "👍 2").waitFor()),
      );
      assert.equal(
        await count(a, rootText, "👍 2").getAttribute("aria-pressed"),
        "true",
      );
      assert.equal(
        await count(c, rootText, "👍 2").getAttribute("aria-pressed"),
        "false",
      );
      await count(a, rootText, "👍 2").click();
      await Promise.all(
        pages.map((page) => count(page, rootText, "👍 1").waitFor()),
      );
      const responseText = "Yes, see you there.";
      await react(c, responseText).click();
      await chatRow(c, responseText).getByRole("button", {
        name: "Add 🎉 reaction",
        exact: true,
      }).click();
      await count(c, responseText, "🎉 1").waitFor();
      await a.reload();
      await count(a, rootText, "👍 1").waitFor();
      assert.equal(
        await count(a, rootText, "👍 1").getAttribute("aria-pressed"),
        "false",
      );
      await chatRow(a, rootText).getByRole("button", { name: "2 replies" })
        .click();
      await count(a, responseText, "🎉 1").waitFor();
      console.log(
        "FabriChat grouped independent reactions, removed only the reacting actor's mark, and reopened the root and reply.",
      );
      const edit = (page, text) =>
        chatRow(page, text).getByRole("button", {
          name: "Edit message",
          exact: true,
        });
      const editor = a.getByLabel("Edit message body");
      assert.equal(await edit(b, rootText).count(), 0);
      await edit(a, rootText).click();
      assert.equal(await editor.inputValue(), rootText);
      await editor.fill("Canceled edit");
      await btn(a, "Cancel edit").click();
      await editor.waitFor({ state: "detached" });
      assert.equal(
        await c.getByText("Canceled edit", { exact: true }).count(),
        0,
      );
      await edit(a, rootText).click();
      assert.equal(await editor.inputValue(), rootText);
      await editor.fill("  ");
      const refused = a.waitForResponse((response) =>
        eventMatches(response.request(), "editMessage")
      );
      await btn(a, "Save edit").click();
      assert.equal((await refused).status(), 422);
      assert.equal(await editor.inputValue(), "  ");
      const editedRoot = editedChatRoot;
      await editor.fill(editedRoot);
      await btn(a, "Save edit").click();
      await Promise.all(
        pages.map((page) => count(page, editedRoot, "👍 1").waitFor()),
      );
      assert.equal(
        await chatRow(c, editedRoot).getByText("Edited", { exact: true })
          .count(),
        1,
      );
      await edit(b, responseText).click();
      await b.getByLabel("Edit message body").fill(editedChatReply);
      await btn(b, "Save edit").click();
      await c.getByText(editedChatReply, { exact: true }).waitFor();
      await a.reload();
      await count(a, editedRoot, "👍 1").waitFor();
      await chatRow(a, editedRoot).getByRole("button", { name: "2 replies" })
        .click();
      await count(a, editedChatReply, "🎉 1").waitFor();
      const ownKey = await chatRow(a, editedRoot).getAttribute("data-message");
      const ownMessage = a.locator(
        `.chat-message-row[data-message=${JSON.stringify(ownKey)}]`,
      );
      const peerMessage = chatRow(c, editedRoot);
      assert.equal(
        await peerMessage.getByLabel("Attach a file").isVisible(),
        false,
      );
      assert.equal(await ownMessage.getByLabel("Attach a file").count(), 0);
      await edit(a, editedRoot).click();
      await ownMessage.getByLabel("Attach a file").waitFor();
      assert.equal(await peerMessage.getByLabel("Attach a file").count(), 0);
      await ownMessage.getByLabel("Attach a file").setInputFiles({
        name: "canceled.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("discard this selection"),
      });
      await btn(a, "Cancel edit").click();
      await edit(a, editedRoot).click();
      assert.equal(
        await ownMessage.getByLabel("Attach a file").inputValue(),
        "",
      );
      const image = Buffer.from(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC",
        "base64",
      );
      await ownMessage.getByLabel("Attach a file").setInputFiles({
        name: "schedule.png",
        mimeType: "image/png",
        buffer: image,
      });
      await ownMessage.getByRole("button", { name: "Upload" }).click();
      await ownMessage.getByText("File uploaded.", { exact: true }).waitFor();
      await peerMessage.getByRole("img", { name: "Preview of schedule.png" })
        .waitFor();
      await c.waitForFunction(() =>
        document.querySelector('img[alt="Preview of schedule.png"]')
          ?.naturalWidth === 1
      );
      await btn(a, "Cancel edit").click();
      assert.equal(await ownMessage.getByLabel("Attach a file").count(), 0);
      await ownMessage.getByRole("link", { name: "schedule.png" }).waitFor();
      const link = peerMessage.getByRole("link", { name: "schedule.png" });
      const [download] = await Promise.all([
        c.waitForEvent("download"),
        link.click(),
      ]);
      assert.equal(download.suggestedFilename(), "schedule.png");
      assert.deepEqual(fs.readFileSync(await download.path()), image);
      await c.reload();
      await chatRow(c, editedRoot).getByRole("link", { name: "schedule.png" })
        .waitFor();
      console.log(
        "FabriChat uploaded an authored-message image, previewed and downloaded it in another browser, and reopened it.",
      );

      console.log(
        "FabriChat authors edited the root and reply without moving the thread or dropping reactions.",
      );
    }
    await Promise.all([open(a, "home"), open(b, "home")]);
    if (process.env.ROW_ALLOW_LEGACY_HOME !== "1") {
      await a.locator('#content[data-template="authored"]').waitFor();
      await b.locator('#content[data-template="authored"]').waitFor();
    }
    await Promise.all([homeTab(a, "Profile"), homeTab(b, "Profile")]);
    if (process.env.ROW_ALLOW_LEGACY_HOME !== "1") {
      await a.getByRole("heading", { name: "Create your profile" }).waitFor();
      assert.equal(
        await a.getByRole("heading", { name: "My Spaces" }).isVisible(),
        false,
      );
    }
    await a.getByLabel("Name", { exact: true }).fill("Rina");
    await a.getByLabel("Bio", { exact: true }).fill(
      "Testing the compiled workspace.",
    );
    await a.getByRole("button", { name: /^(Create|Save) profile$/ }).first()
      .click();
    await a.getByText("Saved", { exact: true }).waitFor();
    await a.reload();
    await a.waitForFunction(() =>
      document.querySelector("#content input[name=name]")?.value === "Rina" &&
      document.querySelector("#content textarea[name=bio]")?.value ===
        "Testing the compiled workspace."
    );
    await a.getByLabel("Name", { exact: true }).fill("Unsaved Rina");
    await homeTab(a, "Spaces");
    await a.getByLabel("Private room name").fill("Rina room");
    await btn(a, "Create private room").click();
    const room = a.locator(".room").filter({ hasText: "Rina room" });
    await btn(room, "Select").click();
    await btn(room, "Selected").waitFor();
    await homeTab(a, "Profile");
    assert.equal(
      await a.getByLabel("Name", { exact: true }).inputValue(),
      "Unsaved Rina",
    );
    assert.equal(await b.getByLabel("Name", { exact: true }).inputValue(), "");
    assert.equal(await b.getByText("Rina room", { exact: true }).count(), 0);
    await homeTab(a, "Spaces");
    await shot(a, "home");
    const link = room.getByRole("link", { name: "Open room" });
    const hash = await link.getAttribute("href");
    await link.click();
    await a.getByLabel("Message Rina room").fill("Private hello");
    await btn(a, "Send message").click();
    await a.getByText("Private hello", { exact: true }).waitFor();
    let roomLabel = "Rina room";
    if (process.env.ROW_ALLOW_LEGACY_HOME !== "1") {
      await open(a, "home");
      await room.getByLabel("New room name").fill("Rina renamed room");
      await btn(room, "Rename private room").click();
      roomLabel = "Rina renamed room";
      const renamed = a.locator(".room").filter({ hasText: roomLabel });
      await btn(renamed, "Selected").waitFor();
      assert.equal(
        await renamed.getByRole("link", { name: "Open room" }).getAttribute(
          "href",
        ),
        hash,
      );
      assert.equal(await b.getByText(roomLabel, { exact: true }).count(), 0);
      await a.goto(url + hash);
    }
    await a.reload();
    await a.getByRole("heading", { name: roomLabel, exact: true }).waitFor();
    await a.getByLabel("Message " + roomLabel).waitFor();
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
    assert.equal(outsiderFrames.includes("Rina renamed room"), false);
    if (process.env.ROW_ALLOW_LEGACY_HOME !== "1") {
      await Promise.all([open(a, "home"), open(b, "home")]);
      await Promise.all([
        a.getByRole("heading", { name: "My Spaces" }).waitFor(),
        b.getByRole("heading", { name: "My Spaces" }).waitFor(),
      ]);
      await Promise.all([homeTab(a, "Profile"), homeTab(b, "Profile")]);
      const createProfile = a.getByLabel("New profile name");
      await createProfile.fill("Second local profile");
      await a.getByLabel("New profile bio").fill("Independent bio");
      await createProfile.press("Enter");
      await btn(a, "Select profile Second local profile").click();
      const editor = a.getByLabel("Name", { exact: true });
      await a.waitForFunction(() =>
        document.querySelector("#content input[name=name]")?.value ===
          "Second local profile"
      );
      assert.equal(await editor.inputValue(), "Second local profile");
      assert.equal(
        await a.getByLabel("Bio", { exact: true }).inputValue(),
        "Independent bio",
      );
      await editor.fill("Edited local profile");
      await btn(a, "Save profile").click();
      await a.getByRole("heading", {
        name: "Edited local profile",
        exact: true,
      }).waitFor();
      await a.reload();
      await a.getByRole("heading", {
        name: "Edited local profile",
        exact: true,
      }).waitFor();
      assert.equal(await editor.inputValue(), "Edited local profile");
      await btn(a, "Select original profile").click();
      await a.waitForFunction(() =>
        document.querySelector("#content input[name=name]")?.value === "Rina"
      );
      await b.getByRole("heading", { name: "Create your profile" }).waitFor();
      assert.equal(
        await b.getByRole("heading", { name: "Rina", exact: true }).count(),
        0,
      );
      assert.equal(
        await b.getByRole("heading", {
          name: "Edited local profile",
          exact: true,
        }).count(),
        0,
      );
      const otherProfileFrames = JSON.stringify(await frames(b));
      assert.equal(otherProfileFrames.includes("Edited local profile"), false);
      assert.equal(otherProfileFrames.includes("Independent bio"), false);
      console.log(
        "Home created, selected and edited a second private profile, then restored the original",
      );
    }
    console.log(
      "Home profile/room private, private Chat works for owner and is denied to outsider",
    );
    await Promise.all(pages.map((p) => open(p, "topics")));
    for (const page of pages) {
      await page.locator('#content[data-template="authored"]').waitFor();
    }
    await a.getByLabel("Title", { exact: true }).fill("Lunch venue shortlist");
    await a.getByLabel("Description").fill(
      "Collect suggestions before Friday.",
    );
    await btn(a, "File topic").click();
    await Promise.all(
      pages.map((p) =>
        p.getByRole("link", { name: /Lunch venue shortlist/ }).waitFor()
      ),
    );
    await b.getByLabel("Title", { exact: true }).fill("Friday team schedule");
    await b.getByLabel("Description").fill("Check calendar conflicts.");
    await btn(b, "File topic").click();
    await b.getByRole("link", { name: /Friday team schedule/ }).click();
    await b.getByLabel("Related topic").selectOption({
      label: "#1 Lunch venue shortlist",
    });
    await btn(b, "Add reference").click();
    await c.getByRole("link", { name: /Friday team schedule/ }).click();
    await c.locator(".text-button").filter({ hasText: "Lunch venue shortlist" })
      .waitFor();
    await shot(c, "topics");
    console.log("Two topics and reference converge on third browser");
    await c.getByRole("link", { name: "Back to board" }).click();
    await c.getByLabel("Search topics", { exact: true }).fill("collect sug");
    await btn(c, "Search").click();
    await c.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    assert.deepEqual(
      await c.locator(".topic-link").evaluateAll((items) =>
        items.map((item) => item.getAttribute("aria-label"))
      ),
      [
        "#1 Lunch venue shortlist",
      ],
    );
    await c.getByRole("link", { name: "#1 Lunch venue shortlist" }).click();
    await c.getByRole("heading", { name: "#1 Lunch venue shortlist" })
      .waitFor();
    assert.equal(await c.locator(".topic-card").count(), 0);
    await c.getByRole("link", { name: "Back to board" }).click();
    await c.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    assert.equal(
      await c.getByLabel("Search topics").inputValue(),
      "collect sug",
    );
    await btn(c, "Clear search").click();
    await c.getByRole("link", { name: /Friday team schedule/ }).waitFor();
    console.log(
      "Topics search matches an indexed body prefix and restores the board",
    );

    await a.evaluate(async () => {
      const submit = async (action, args) => {
        const response = await fetch("api/event", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            id: crypto.randomUUID(),
            workload: "topics",
            action,
            args,
          }),
        });
        if (!response.ok) throw new Error("Topic fixture event failed");
      };
      for (let number = 3; number <= 52; number++) {
        await submit("file", { title: "Window fixture " + number, body: "" });
      }
      await submit("addReference", { sourceId: "[52]", targetId: "[1]" });
    });
    await c.getByRole("link", { name: "#52 Window fixture 52" }).waitFor();
    assert.equal(await c.locator(".topic-link").count(), 50);
    assert.equal(
      await c.locator('.topic-link[aria-label="#1 Lunch venue shortlist"]')
        .count(),
      0,
    );
    await c.getByRole("link", { name: "#52 Window fixture 52" }).click();
    await c.getByRole("heading", { name: "#52 Window fixture 52" }).waitFor();
    assert.equal(await c.locator(".topic-link").count(), 0);
    await c.getByRole("link", { name: "#1 Lunch venue shortlist" }).click();
    await c.getByText("Collect suggestions before Friday.", { exact: true })
      .waitFor();
    console.log(
      "Board keeps 50 rows and follows a reference to an older topic by title",
    );

    await c.getByRole("link", { name: "Back to board" }).click();
    const lowerCard = c.getByRole("link", { name: "#20 Window fixture 20" });
    await lowerCard.scrollIntoViewIfNeeded();
    const boardScroll = await c.evaluate(() => globalThis.scrollY);
    assert.ok(boardScroll > 0);
    await lowerCard.click();
    await c.getByRole("heading", { name: "#20 Window fixture 20" }).waitFor();
    await c.getByRole("link", { name: "Back to board" }).click();
    await c.waitForFunction(
      (target) => Math.abs(globalThis.scrollY - target) <= 1,
      boardScroll,
    );
    assert.equal(
      await c.getByRole("heading", { name: "Board", exact: true })
        .evaluate((heading) => heading === document.activeElement),
      true,
    );
    const searchPaths = [];
    c.on("request", (request) => {
      const { pathname } = new URL(request.url());
      if (pathname.includes("/api/search")) searchPaths.push(pathname);
    });
    await c.getByLabel("Search topics", { exact: true }).fill("picnicnote");
    await btn(c, "Search").click();
    await c.getByRole("status").filter({ hasText: /^0 matches$/ }).waitFor();
    await a.getByLabel("Title", { exact: true }).fill(
      "Picnicnote for Saturday",
    );
    await a.getByLabel("Description").fill("Bring water.");
    await btn(a, "File topic").click();
    await c.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    assert.deepEqual(
      await c.locator(".topic-link").evaluateAll((items) =>
        items.map((item) => item.getAttribute("aria-label"))
      ),
      [
        "#53 Picnicnote for Saturday",
      ],
    );
    assert.equal(searchPaths.length, 1);
    assert.ok(searchPaths[0].endsWith("/api/search/subscribe"));
    await btn(c, "Clear search").click();
    console.log(
      "An open Topics search updates through its maintained stream with no query refetch",
    );

    await c.route(
      (requestUrl) => requestUrl.pathname.endsWith("/api/subscribe"),
      (route) => route.fulfill({ status: 404, body: "Not found" }),
    );
    const beforeLegacy = viewRequests.get(c).length;
    await c.reload();
    await c.locator('#connection[data-transport="legacy"]').waitFor();
    await c.getByRole("link", { name: /Window fixture 52/ }).waitFor();
    assert.ok(viewRequests.get(c).length > beforeLegacy);
    console.log(
      "Hosts without scoped subscriptions still load via the legacy feed",
    );
    await c.route(
      (requestUrl) => requestUrl.pathname.endsWith("/api/first"),
      (route) =>
        route.fulfill({
          status: 404,
          json: { ok: false, error: { message: "Unknown asset" } },
        }),
    );
    await c.reload();
    await c.getByRole("status").filter({ hasText: "Unknown asset" }).waitFor();
    assert.equal(await c.locator("#content[data-view-source]").count(), 0);
    console.log(
      "A host without a checked first response cannot mount a screen",
    );
    assert.deepEqual(failures, []);
    await verifySharedProfileBootstrap(browser);
    await verifyReader(browser);
    await verifyOfflineRoleChange(browser);
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
