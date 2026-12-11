const assert = require("node:assert/strict");
const { chromium } = require("playwright");

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const writer = await browser.newPage();
    const reader = await browser.newPage();
    const origin = process.argv[2];
    const route = new URL("/default/delivery-estimate", origin);
    await writer.goto(route.href);
    await reader.goto(new URL("/?role=reader#delivery-estimate", origin).href);
    await reader.locator('#connection[data-transport="scoped"]').waitFor();
    assert.equal(
      await reader.getByRole("button", { name: "Estimate delivery" }).count(),
      0,
    );
    await writer.getByRole("button", { name: "Estimate delivery" }).click();
    for (const page of [writer, reader]) {
      await page.getByText(
        "North dock: 212 to 262 hundredths of an hour",
        { exact: true },
      ).waitFor();
    }
    await writer.reload();
    await writer.getByText(
      "North dock: 212 to 262 hundredths of an hour",
      { exact: true },
    ).waitFor();
    console.log(
      "Authored browser estimate persisted and converged for an independent reader",
    );
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
