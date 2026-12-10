const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const port = process.env.ROW_SMOKE_PORT || 17364;
const url = "http://127.0.0.1:" + port;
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
const first = (page, title) =>
  page.waitForFunction(
    (title) => document.querySelector(".option h3")?.textContent === title,
    title,
  );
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
    for (const page of pages) {
      page.setDefaultTimeout(8000);
      page.on("pageerror", (error) => failures.push(error.toString()));
    }
    await Promise.all(pages.map((p) => p.goto(url)));
    const ids = await Promise.all(
      pages.map((p) =>
        p.evaluate(() =>
          fetch("/api/session").then((r) => r.json()).then((d) => d.actor.id)
        )
      ),
    );
    assert.equal(new Set(ids).size, 3);
    console.log("Three distinct browser actors");
    await a.getByLabel("Your name").fill("Rina");
    await btn(a, "Join").click();
    await a.getByLabel("Your name").waitFor({ state: "hidden" });
    let releaseCast;
    const holdCast = new Promise((resolve) => {
      releaseCast = resolve;
    });
    let committedCastId;
    await a.route("**/api/event", async (route) => {
      const event = route.request().postDataJSON();
      if (event.action === "cast") {
        committedCastId = event.id;
        await holdCast;
      }
      return route.continue();
    });
    try {
      await btn(a, "Like Salad").click();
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
      await holdRefusal;
      const event = route.request().postDataJSON();
      // Reuse a committed receipt with different input to get a real server refusal.
      const response = await route.fetch({
        postData: { ...event, id: committedCastId },
      });
      refusalStatus = response.status();
      await route.fulfill({ response });
    });
    try {
      await btn(a, "Rule out Salad").click();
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
    const attempts = [];
    await a.route("**/api/event", async (route) => {
      attempts.push(route.request().postDataJSON());
      if (attempts.length > 1) return route.continue();
      const response = await route.fetch();
      assert.equal(response.status(), 200);
      await route.abort("connectionreset");
    });
    await btn(a, "Neutral Salad").click();
    await btn(a, "Retry").click();
    await a.getByText("Saved", { exact: true }).waitFor();
    await a.unroute("**/api/event");
    assert.equal(attempts.length, 2);
    assert.deepEqual(attempts[0], attempts[1]);
    await Promise.all(
      pages.map((p) => matchesTally(p, "salad", "1 neutral · 0 ruled out")),
    );
    await shot(a, "lunch-poll");
    console.log(
      "Three browsers agree after recast and an exact-ID retry of a committed neutral vote",
    );
    await Promise.all(pages.map((p) => open(p, "fabrichat")));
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
    await shot(c, "fabrichat");
    console.log("Send and reply observed across browsers");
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
    await b.goto(url + "/" + hash);
    await b.locator("#notice.error").waitFor();
    assert.equal(
      await b.getByText("Private hello", { exact: true }).count(),
      0,
    );
    assert.equal(
      await b.getByRole("button", { name: "Send message" }).count(),
      0,
    );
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
    assert.deepEqual(failures, []);
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
