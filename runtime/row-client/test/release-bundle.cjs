const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const wasm = page.waitForResponse((response) =>
      new URL(response.url()).pathname === "/core.wasm"
    );
    await page.goto(origin + "/#lunch_poll");
    await page.getByRole("heading", { name: "Ranked lunch options" }).waitFor();
    await page.getByLabel("Your name").fill("Release voter");
    await page.getByRole("button", { name: "Join", exact: true }).click();
    const result = await wasm;
    assert.ok(result.ok());
    assert.equal(result.headers()["content-type"], "application/wasm");
    await page.getByRole("button", { name: "Like Salad", exact: true }).click();
    await page.getByText("1 liked", { exact: false }).first().waitFor();
    await page.locator("#content[data-wasm-evaluations]").waitFor();
    await page.goto(origin + "/default/top/1");
    await page.getByRole("heading", { name: /Release launch/ }).waitFor();
    await page.goto(origin + "/source/topics");
    await page.getByRole("heading", { name: "Topics pattern source" })
      .waitFor();
    await page.getByText("export default", { exact: false }).last().waitFor();
    await page.goto(origin + "/implementation");
    assert.equal(await page.title(), "Changed without restart");
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
