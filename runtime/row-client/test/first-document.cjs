const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, scope, canonical, writer, reader, routes, markup } = JSON.parse(
  fs.readFileSync(0, "utf8"),
);

async function profile(browser, cookie) {
  const context = await browser.newContext();
  if (cookie) {
    const [name, value] = cookie.split("=");
    await context.addCookies([{
      name,
      value,
      domain: new URL(origin).hostname,
      path: scope + "/",
      httpOnly: true,
      sameSite: "Strict",
    }]);
  }
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  const first = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (path.endsWith("/api/first")) first.push(path);
  });
  const open = async (slug, expected = 0) => {
    const before = first.length;
    await page.goto(origin + canonical + "/" + slug);
    await page.locator('#content[data-view-source="authoritative"]').waitFor();
    await page.locator('#connection[data-transport="scoped"]').waitFor();
    assert.equal(first.length - before, expected);
  };
  return { page, context, open, first };
}

async function check(browser) {
  const saved = await profile(browser, writer);
  for (const [slug, workload] of Object.entries(routes)) {
    await saved.open(slug);
    const content = saved.page.locator("#content");
    switch (workload) {
      case "row-id-checklist":
        await content.getByRole("heading", { name: "Shared checklist" })
          .waitFor();
        break;
      case "home":
        await content.getByRole("heading", { name: "General", exact: true })
          .waitFor();
        break;
      case "fabrichat":
        await content.locator(".chat-composer textarea:enabled").waitFor();
        break;
      case "topics":
        await content.getByText("First document topic", { exact: true })
          .waitFor();
        break;
      case "lunch_poll":
        await content.getByRole("heading", {
          name: /^(?:Ranked lunch options|Vote on lunch options)$/,
        })
          .waitFor();
        break;
    }
  }
  const observer = await profile(browser, reader);
  await observer.open("top/1");
  await observer.page.getByRole("region", { name: "Topic detail" }).getByRole(
    "heading",
    { name: /First document topic/ },
  ).waitFor();
  await observer.open("fabrichat");
  await observer.page.getByText(markup, { exact: true }).waitFor();
  assert.equal(await observer.page.locator("#untrusted-document").count(), 0);
  assert.equal(
    await observer.page.locator(".chat-composer textarea:enabled:visible")
      .count(),
    0,
  );
  await observer.context.close();

  const missing = await profile(browser);
  await missing.open("home?role=reader", 1);
  assert.equal((await missing.context.cookies(origin + scope + "/")).length, 1);
  await missing.context.close();

  const stale = await profile(browser, writer.split("=")[0] + "=expired");
  await stale.open("row-id-6c756e63685f706f6c6c", 1);
  await stale.context.close();

  const race = await profile(browser, writer);
  const revisions = [];
  await race.page.exposeFunction("observedFirstRevision", (rev) => {
    revisions.push(Number(rev));
  });
  await race.page.addInitScript(() => {
    const inspect = () => {
      const revision = document.querySelector(
        '#content[data-view-source="authoritative"]',
      )?.dataset.revision;
      if (revision !== undefined) globalThis.observedFirstRevision(revision);
    };
    new MutationObserver(inspect).observe(document, {
      attributes: true,
      attributeFilter: ["data-view-source", "data-revision"],
      subtree: true,
    });
  });
  let releaseAsset;
  const held = new Promise((resolve) => releaseAsset = resolve);
  let assetArrived;
  const waiting = new Promise((resolve) => assetArrived = resolve);
  await race.page.route("**/app.js", async (route) => {
    assetArrived();
    await held;
    await route.continue();
  });
  const opening = race.open("fabrichat");
  await waiting;
  const posted = await saved.page.request.post(origin + scope + "/api/event", {
    data: {
      id: crypto.randomUUID(),
      workload: "fabrichat",
      action: "send",
      args: { text: "Committed after document delivery" },
    },
  });
  releaseAsset();
  assert.equal(posted.status(), 200);
  await opening;
  await race.page.getByText("Committed after document delivery").waitFor();
  assert.ok(revisions.length >= 2);
  assert.ok(revisions.at(-1) > revisions[0], String(revisions));
  assert.deepEqual(revisions, [...revisions].sort((a, b) => a - b));

  await race.page.unroute("**/app.js");
  await race.open("topics");
  await race.page.goBack();
  await race.page.getByText("Committed after document delivery").waitFor();
  await race.context.close();
  await saved.context.close();
  console.log("Authenticated first documents hand off to their scoped stream");
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    await check(browser);
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
