const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const url = process.argv[2];

async function check() {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const owner = await browser.newPage();
    const member = await browser.newPage();
    for (const page of [owner, member]) {
      page.setDefaultTimeout(8000);
      await page.goto(url);
      await page.locator('#content[data-template="authored"]').waitFor();
    }
    await owner.getByLabel("Item", { exact: true }).fill("Shared task");
    await owner.getByRole("button", { name: "Add", exact: true }).click();
    const ownerCard = owner.getByRole("article");
    const memberCard = member.getByRole("article");
    await memberCard.getByRole("heading", { name: "Shared task" }).waitFor();
    await memberCard.getByRole("button", { name: "Complete" }).click();
    await memberCard.getByText("Completed", { exact: true }).waitFor();
    await memberCard.getByText("Shared task", { exact: true }).last().waitFor();
    assert.equal(
      await memberCard.locator("p").last().textContent(),
      "Shared task",
    );
    await ownerCard.getByText("Open", { exact: true }).waitFor();
    assert.equal(await ownerCard.locator("p").last().textContent(), "");
    await member.reload();
    await memberCard.getByText("Completed", { exact: true }).waitFor();
  } finally {
    await browser.close();
  }
}

check().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
