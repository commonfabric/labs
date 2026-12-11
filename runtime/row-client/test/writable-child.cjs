const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(url) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const owner = await browser.newPage();
    const other = await browser.newPage();
    for (const page of [owner, other]) {
      await page.goto(url);
      await page.locator('#content[data-template="authored"]').waitFor();
    }
    await owner.getByLabel("Item", { exact: true }).fill("Inventory");
    await owner.getByRole("button", { name: "Add", exact: true }).click();
    const reset = owner.getByRole("button", { name: "Reset Inventory" });
    await reset.waitFor();
    assert.equal(await reset.isDisabled(), true);
    await owner.getByRole("button", { name: "Inventory is open" }).click();
    await owner.getByRole("button", { name: "Inventory is complete" })
      .waitFor();
    await owner.reload();
    await owner.getByRole("button", { name: "Inventory is complete" })
      .waitFor();
    assert.equal(await reset.isEnabled(), true);
    await reset.click();
    await owner.getByRole("button", { name: "Inventory is open" }).waitFor();
    assert.equal(await reset.isDisabled(), true);
    assert.equal(
      await other.getByRole("button", { name: /Inventory/ }).count(),
      0,
    );
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
