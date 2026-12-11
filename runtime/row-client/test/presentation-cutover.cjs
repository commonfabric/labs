const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { chromium } = require("playwright");

async function run(origin) {
  const { cookie, denied, tab } = JSON.parse(readFileSync(0, "utf8"));
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await browser.newContext();
    const [name, value] = cookie.split("=");
    await context.addCookies([{ name, value, url: origin }]);
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(new URL("/#home?tab=favorites", origin).href);
    const favorites = page.getByRole("region", { name: "Favorites" });
    if (denied) {
      await page.getByText(/This screen requires a newer presentation/)
        .waitFor();
      assert.equal(await favorites.count(), 0);
      assert.equal(
        await page.getByRole("link", { name: "Favorites" }).count(),
        0,
      );
      return;
    }
    await favorites.getByRole("heading", { name: "Display cutover room" })
      .waitFor();
    await page.locator("a[" + tab + "='spaces']").click();
    await page.getByRole("region", { name: "Spaces" }).waitFor();
    await page.goBack();
    await favorites.getByRole("heading", { name: "Display cutover room" })
      .waitFor();
    if (tab === "data-shell-tab") {
      await page.goto(new URL("/#route-checklist?tab=summary", origin).href);
      await page.getByRole("heading", { name: "Checklist summary" }).waitFor();
      await page.getByRole("link", { name: "Items", exact: true }).click();
      await page.getByText("Kept checklist item", { exact: true }).waitFor();
    }
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
