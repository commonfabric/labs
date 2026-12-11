const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, writer, reader, alternate, archived, instance } = JSON.parse(
  fs.readFileSync(0, "utf8"),
);

async function profile(browser, cookie, server = origin) {
  const context = await browser.newContext();
  if (cookie) {
    const [name, value] = cookie.split("=");
    await context.addCookies([{ name, value, url: server }]);
  }
  return context;
}

const projection = '#content[data-view-source="authoritative"]';

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await profile(browser, writer);
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const writes = [];
    page.on("request", (request) => {
      if (
        request.method() === "POST" &&
        new URL(request.url()).pathname.endsWith("/api/event")
      ) {
        writes.push(request.url());
      }
    });

    for (
      const [id, text] of [
        ["home", "Private offline sentinel"],
        ["fabrichat", "Offline chat sentinel"],
        ["topics", "Offline topic sentinel"],
        ["generated-checklist", "Offline installed sentinel"],
      ]
    ) {
      await page.goto(origin + "/?plan=" + id);
      await page.locator(projection).waitFor();
      if (id === "home") {
        await page.getByRole("link", { name: "Profile", exact: true }).click();
      }
      await page.locator("#content").getByText(text, { exact: true }).waitFor();
      await context.setOffline(true);
      await page.getByText("Reconnect to see this view.", { exact: true })
        .waitFor();
      assert.equal(
        await page.locator("#content").getByText(text, { exact: true }).count(),
        0,
      );
      await context.setOffline(false);
      await page.locator(projection).waitFor();
    }

    await page.goto(
      origin + "/?plan=fabrichat&instance=" + encodeURIComponent(instance),
    );
    await page.locator(projection).waitFor();
    await page.getByText("Scoped offline sentinel", { exact: true }).waitFor();
    await context.setOffline(true);
    await page.getByText("Reconnect to see this view.", { exact: true })
      .waitFor();
    assert.equal(
      await page.getByText("Scoped offline sentinel", { exact: true }).count(),
      0,
    );
    await context.setOffline(false);
    await page.locator(projection).waitFor();

    await page.goto(origin + "/?plan=lunch_poll");
    await page.locator(projection).waitFor();
    const vote = page.getByRole("button", { name: "Like Salad", exact: true });
    await vote.waitFor();
    await context.setOffline(true);
    await page.locator('#content[data-view-source="stale"]').waitFor();
    assert.equal(await vote.isDisabled(), true);
    assert.deepEqual(writes, []);
    await page.evaluate(() => globalThis.location.hash = "home");
    await page.getByText("Reconnect to see this view.", { exact: true })
      .waitFor();
    await page.evaluate(() => globalThis.location.hash = "lunch_poll");
    await page.getByText("Reconnect to see this view.", { exact: true })
      .waitFor();
    assert.equal(await page.locator("#content .poll-compact").count(), 0);

    const readerContext = await profile(browser, reader);
    const readerPage = await readerContext.newPage();
    await readerPage.goto(origin + "/?plan=lunch_poll");
    await readerPage.locator(projection).waitFor();
    await readerContext.setOffline(true);
    await readerPage.getByText("Reconnect to see this view.", { exact: true })
      .waitFor();
    assert.equal(await readerPage.locator("#content .poll-compact").count(), 0);

    const startup = await (await profile(browser, undefined, alternate))
      .newPage();
    await startup.goto(alternate + "/");
    await startup.locator(projection).waitFor();
    await startup.locator('#content[data-template="generated"]').waitFor();
    assert.equal(
      await startup.locator("#title").textContent(),
      "Harbor Operations",
    );
    assert.equal(
      await startup.locator("#description").textContent(),
      "Operator-declared startup fixture",
    );

    const retired = await (await profile(browser, undefined, archived))
      .newPage();
    await retired.goto(archived + "/?plan=lunch_poll");
    await retired.getByText(/This screen requires a newer presentation/)
      .waitFor();
    assert.equal(await retired.locator("#content .poll-compact").count(), 0);
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
