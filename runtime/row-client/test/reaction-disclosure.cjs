const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, owner, reader } = JSON.parse(fs.readFileSync(0, "utf8"));
const layout = '#content[data-view-source="authoritative"]';
const marker = "details[data-mount-on-open]";

async function open(browser, cookie, pattern) {
  const [name, value] = cookie.split("=");
  const context = await browser.newContext();
  await context.addCookies([{ name, value, url: origin }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(origin + "/?plan=" + pattern);
  await page.locator(layout).waitFor();
  return page;
}

function row(page, text) {
  return page.locator("[data-message]").filter({
    has: page.getByText(text, { exact: true }),
  });
}

async function submit(page, button, verb, before) {
  const request = page.waitForRequest((request) =>
    request.method() === "POST" &&
    new URL(request.url()).pathname === "/api/event" &&
    request.postDataJSON()?.action === verb
  );
  const response = page.waitForResponse(async (response) =>
    response.request() === await request
  );
  await button.press("Enter");
  const body = (await request).postDataJSON();
  await before?.(body);
  const receipt = await (await response).json();
  assert.equal(receipt.ok, true);
  return { body, receipt };
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const host = await open(browser, owner, "fabrichat");
    const guest = await open(browser, reader, "fabrichat");
    assert.equal(await host.locator(marker + " form").count(), 0);
    assert.equal(
      await guest.getByLabel("Add reaction", { exact: true }).filter({
        visible: true,
      }).count(),
      0,
    );
    const first = row(host, "Primary discussion");
    const neighbor = row(host, "Other message");
    const summary = first.getByLabel("Add reaction", { exact: true });
    const other = neighbor.getByLabel("Add reaction", { exact: true });
    await summary.press("Space");
    await first.getByRole("button", { name: "Add 👍 reaction", exact: true })
      .waitFor();
    await other.press("Enter");
    await neighbor.getByRole("button", { name: "Add 👍 reaction", exact: true })
      .waitFor();
    await first.locator("details form").first().waitFor({ state: "detached" });
    await summary.press("Enter");
    const mark = first.getByRole("button", {
      name: "Add 👍 reaction",
      exact: true,
    });
    const reaction = await submit(host, mark, "setReaction");
    await first.locator("details[open]").waitFor({ state: "detached" });
    await host.waitForFunction(() =>
      document.activeElement?.localName === "summary"
    );
    await row(guest, "Primary discussion").getByText("👍 1", { exact: true })
      .waitFor();
    assert.equal(
      await row(guest, "Primary discussion").getByText("👍 1", { exact: true })
        .isDisabled(),
      true,
    );

    await first.locator(".chat-reply-link").press("Enter");
    const thread = host.getByRole("region", { name: "Message thread" });
    await thread.getByText("Reply in thread", { exact: true }).waitFor();
    const reply = row(host, "Reply in thread");
    await reply.getByLabel("Add reaction", { exact: true }).press("Enter");
    const replyReaction = await submit(
      host,
      reply.getByRole("button", { name: "Add 🎉 reaction", exact: true }),
      "setReaction",
    );
    await reply.getByText("🎉 1", { exact: true }).waitFor();
    await reply.locator("details[open]").waitFor({ state: "detached" });

    const tasks = await open(browser, owner, "workshop-tasks");
    const check = tasks.locator("details").filter({ hasText: "Finish task" });
    assert.equal(await check.locator("form").count(), 0);
    await check.getByText("Finish task", { exact: true }).press("Enter");
    const task = await submit(
      tasks,
      check.getByRole("button", { name: "Done", exact: true }),
      "check",
    );
    await check.locator("form").waitFor({ state: "detached" });
    await tasks.getByText("Completed", { exact: true }).waitFor();
    console.log(JSON.stringify([reaction, replyReaction, task]));
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
