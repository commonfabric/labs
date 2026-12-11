const assert = require("node:assert/strict");
const { randomUUID } = require("node:crypto");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, writer } = JSON.parse(fs.readFileSync(0));
const workload = "quantified-inventory";

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await browser.newContext();
    const [name, value] = writer.split("=");
    await context.addCookies([{ url: origin, name, value }]);
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(origin + "/default/" + workload);
    const ledger = page.getByRole("region", { name: "Instrument inventory" });
    const wait = (label) => ledger.getByText(label, { exact: true }).waitFor();
    await wait("No instrument available");
    await wait("All reviewed");
    const put = async (key, status, reviewed) => {
      const result = await page.request.post(origin + "/api/event", {
        data: {
          id: randomUUID(),
          workload,
          action: "put",
          args: { key, status, reviewed },
        },
      });
      assert.ok(result.ok(), await result.text());
    };
    await put("gauge", "available", false);
    await wait("Instrument available");
    await wait("Review outstanding");
    await put("scale", "in use", true);
    await put("gauge", "in use", true);
    await wait("No instrument available");
    await wait("All reviewed");
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
