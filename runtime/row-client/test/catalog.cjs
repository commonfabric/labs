const assert = require("node:assert/strict");
const { once } = require("node:events");
const { chromium } = require("playwright");

async function run() {
  const [origin, mode] = process.argv.slice(2);
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(origin);
    const nav = page.getByRole("navigation", {
      name: "Workspace",
      exact: true,
    });
    if (mode === "empty") {
      await page.getByText("No patterns installed.", { exact: true }).waitFor();
      assert.equal(await nav.getByRole("link").count(), 0);
      const installed = once(process.stdin, "data");
      process.stdout.write("Ready for installation\n");
      await installed;
      process.stdin.pause();
      await page.getByRole("button", { name: "Refresh" }).click();
    } else {
      assert.deepEqual(await nav.getByRole("link").allTextContents(), [
        "Lab list",
      ]);
    }
    await page.getByRole("heading", { name: "Lab list", exact: true })
      .waitFor();
    await page.locator('#content[data-view-source="authoritative"]').waitFor();
    const source = page.getByRole("link", { name: "Pattern source" });
    assert.equal(await source.getAttribute("href"), "./source/lab-list");
    const field = page.getByRole("textbox", { name: "Item", exact: true });
    await field.click();
    await page.keyboard.type("From the startup screen");
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await page.getByText("From the startup screen", { exact: true }).waitFor();
    await page.reload();
    await page.getByText("From the startup screen", { exact: true }).waitFor();
  } finally {
    await browser.close();
  }
}
run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
