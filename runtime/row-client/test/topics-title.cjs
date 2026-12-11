const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const board = process.argv[2] + "/#topics";
const titleModule = "/src/bindings/cf-input.js";
const patternView = "Topic detail";

async function event(page, action, args) {
  await page.evaluate(async ({ action, args }) => {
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
    if (!response.ok) throw new Error(await response.text());
  }, { action, args });
}

async function check(browser) {
  const owner = await browser.newPage();
  const peer = await browser.newPage();
  const reader = await browser.newPage();
  for (const page of [owner, peer, reader]) page.setDefaultTimeout(8000);

  const requests = [];
  owner.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (path.startsWith("/src/bindings/")) requests.push(path);
  });
  await owner.goto(board);
  await owner.getByRole("region", { name: "Topic board" }).waitFor();
  await owner.getByLabel("Search topics", { exact: true }).waitFor();
  await owner.getByLabel("Title", { exact: true }).fill("First title");
  await owner.getByRole("button", { name: "File topic", exact: true }).click();
  await owner.getByRole("heading", { name: /First title/ })
    .waitFor();
  assert.deepEqual(requests, []);
  const filingTitle = owner.getByLabel("Title", { exact: true });
  const filingBody = owner.locator('textarea[name="body"]');
  assert.equal(await filingTitle.inputValue(), "");
  await filingTitle.fill("Unfiled topic title");
  await filingBody.fill("Unfiled description");
  await owner.getByRole("link", { name: /First title/ }).click();
  const detail = owner.getByRole("region", { name: patternView });
  await detail.getByRole("heading", { name: /First title/ })
    .waitFor();
  const rename = detail.locator("summary", { hasText: "Rename" });
  await rename.waitFor();
  assert.deepEqual(requests, []);

  const readerRoute = "/?role=reader#topics?number=1";
  await reader.goto(process.argv[2] + readerRoute);
  const visibleRead = reader.getByRole("region", { name: patternView });
  await visibleRead.getByRole("heading", { name: /First title/ })
    .waitFor();
  assert.equal(
    await visibleRead.locator("summary", { hasText: "Rename" }).count(),
    0,
  );

  let release;
  const blocked = new Promise((resolve) => release = resolve);
  await owner.route("**" + titleModule, async (route) => {
    await blocked;
    await route.continue();
  }, { times: 1 });
  const request = owner.waitForRequest(
    (request) => new URL(request.url()).pathname === titleModule,
  );
  const component = detail.locator('cf-input[name="title"]');
  try {
    await rename.click();
    await request;
    assert.equal(await component.getAttribute("data-text-input"), "loading");
    assert.equal(await component.getAttribute("aria-label"), "Topic title");
    await event(owner, "renameTopic", { topicId: "[1]", title: "New default" });
    await detail.getByRole("heading", { name: /New default/ })
      .waitFor();
  } finally {
    release();
  }
  await detail.locator('cf-input[name="title"]:not([data-text-input])')
    .waitFor();
  const input = component.locator("input");
  await input.waitFor();
  assert.equal(await input.inputValue(), "New default");

  await input.fill("My unsaved draft");
  await peer.goto(board);
  await peer.getByRole("region", { name: "Topic board" }).waitFor();
  await event(peer, "addComment", { topicId: "[1]", body: "New peer comment" });
  await detail.getByText("New peer comment", { exact: true }).waitFor();
  assert.equal(await input.inputValue(), "My unsaved draft");
  await detail.getByRole("button", { name: "Cancel", exact: true }).click();
  assert.equal(await component.isVisible(), false);
  await rename.click();
  assert.equal(await input.inputValue(), "New default");

  const saves = [];
  owner.on("request", (request) => {
    if (new URL(request.url()).pathname.endsWith("/api/event")) {
      saves.push(request.postDataJSON());
    }
  });
  await input.fill("Saved with Enter");
  await input.press("Enter");
  await detail.getByRole("heading", { name: /Saved with Enter/ })
    .waitFor();
  assert.equal(saves.length, 1);
  assert.equal(saves[0].action, "renameTopic");
  assert.deepEqual(saves[0].args, {
    topicId: "[1]",
    title: "Saved with Enter",
  });
  await visibleRead.getByRole("heading", { name: /Saved with Enter/ })
    .waitFor();
  await detail.getByRole("link", { name: "Back to board" }).click();
  await owner.getByLabel("Search topics", { exact: true }).waitFor();
  assert.equal(await filingTitle.inputValue(), "Unfiled topic title");
  assert.equal(await filingBody.inputValue(), "Unfiled description");
  await owner.getByRole("heading", { name: /Saved with Enter/ })
    .waitFor();
  assert.deepEqual(requests.sort(), [
    titleModule,
    "/src/bindings/text-field.js",
  ]);
}

async function main() {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    await check(browser);
    console.log(
      "Topics title, lazy loading, draft reset, Enter, and reader convergence passed",
    );
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
