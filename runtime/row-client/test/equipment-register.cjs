const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function run({ origin, reader }) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const [name, value] = reader.split("=", 2);
    const context = await browser.newContext();
    await context.addCookies([{ name, value, url: origin }]);
    const page = await context.newPage();
    await page.goto(origin + "/default/equipment-register");
    await page.getByRole("link", { name: "Bench lathe" }).click();
    await page.getByText("Gasket received 20", { exact: true }).waitFor();
    await page.getByText("Old gear received 10", { exact: true }).waitFor();
    assert.equal(await page.getByText("Bearing received 30").count(), 0);
    await page.getByRole("link", { name: "Back to register" }).click();
    await page.getByRole("link", { name: "Shop press" }).click();
    await page.getByText("Stock part 63 received 163", { exact: true })
      .waitFor();
    assert.equal(await page.getByText("Gasket received 20").count(), 0);
  } finally {
    await browser.close();
  }
}

const chunks = [];
process.stdin.on("data", (data) => chunks.push(data));
process.stdin.on("end", () => {
  run(JSON.parse(Buffer.concat(chunks))).catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
});
