const assert = require("node:assert/strict");
const fs = require("node:fs");
const { randomUUID } = require("node:crypto");
const { chromium } = require("playwright");

const { url, writer, reader } = JSON.parse(fs.readFileSync(0));

async function pageFor(browser, cookie) {
  const context = await browser.newContext();
  const [name, value] = cookie.split("=");
  await context.addCookies([{ name, value, url: new URL(url).origin }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(url);
  return [context, page];
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const [session, page] = await pageFor(browser, writer);
    const first = page.getByRole("region", { name: "Bench one" });
    const second = page.getByRole("region", { name: "Bench two" });
    const toggle = first.getByRole("button", { name: "Rename instrument" });
    await page.locator("#content[data-view-source=authoritative]").waitFor();
    await toggle.press("Enter");
    const input = first.getByRole("textbox", { name: "Instrument name" });
    await input.waitFor();
    assert.equal(
      await input.evaluate((node) => node === document.activeElement),
      true,
    );
    assert.equal(await second.getByRole("textbox").count(), 0);
    await input.fill("Discarded ruler");
    await first.getByRole("button", { name: "Discard changes" }).click();
    assert.equal(
      await toggle.evaluate((node) => node === document.activeElement),
      true,
    );
    await second.getByRole("button", { name: "Rename instrument" }).click();
    const other = second.getByRole("textbox");
    assert.equal(await other.inputValue(), "Seeded caliper");
    await other.fill("Verified micrometer");
    await second.getByRole("button", { name: "Confirm instrument" }).click();
    await first.getByText("Verified micrometer", { exact: true }).waitFor();
    await second.getByText("Verified micrometer", { exact: true }).waitFor();
    assert.equal(await other.count(), 0);

    const event = async (action, args) => {
      const response = await page.request.post(
        new URL("/api/event", url).href,
        {
          data: {
            workload: "instrument-ledger",
            action,
            args,
            id: randomUUID(),
          },
        },
      );
      assert.ok(response.ok(), await response.text());
    };
    await toggle.click();
    await input.fill("Draft from a discarded window");
    await event("put", {
      key: "Other",
      position: 2,
      headline: "Higher instrument",
      notes: "",
    });
    await first.getByText("Higher instrument", { exact: true }).waitFor();
    await input.waitFor({ state: "detached" });
    await event("erase", { key: "Other" });
    await first.getByText("Verified micrometer", { exact: true }).waitFor();
    await toggle.click();
    assert.equal(await input.inputValue(), "Verified micrometer");

    await input.fill("Private temporary draft");
    await session.setOffline(true);
    await input.waitFor({ state: "detached" });
    await session.setOffline(false);
    await toggle.click();
    assert.equal(await input.inputValue(), "Verified micrometer");

    const [, readOnly] = await pageFor(browser, reader);
    await readOnly.getByText("Verified micrometer", { exact: true }).first()
      .waitFor();
    assert.equal(
      await readOnly.getByRole("button", { name: "Rename instrument" }).count(),
      0,
    );
    assert.equal(await readOnly.getByRole("textbox").count(), 0);
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
