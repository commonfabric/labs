const assert = require("node:assert/strict");
const { chromium } = require("playwright");
(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const writer = await browser.newPage();
    const observer = await browser.newPage();
    for (const page of [writer, observer]) {
      await page.goto(process.argv[2]);
      await page.locator('#content[data-template="authored"]').waitFor();
      await page.getByRole("heading", { name: "Dispatch planner", level: 2 })
        .waitFor();
    }
    const action = writer.getByRole("button", { name: "Review loads" });
    const reply = writer.waitForResponse((response) =>
      new URL(response.url()).pathname === "/api/event" &&
      response.request().postDataJSON()?.action === "dispatch"
    );
    await action.focus();
    await action.press("Enter");
    const response = await reply;
    assert.equal(response.status(), 200);
    assert.equal((await response.json()).ok, true);
    assert.equal(response.request().postDataJSON().args.loads.length, 3);
    for (const page of [writer, observer]) {
      const item = page.getByRole("listitem").filter({
        has: page.getByRole("heading", { name: "North", exact: true }),
      });
      await item.getByText("2 dispatchable", { exact: true }).waitFor();
      await item.getByText("3 remaining for the next load", { exact: true })
        .waitFor();
    }
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
