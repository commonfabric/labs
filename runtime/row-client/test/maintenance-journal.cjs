const assert = require("node:assert/strict");
const { randomUUID } = require("node:crypto");
const { chromium } = require("playwright");

async function run({ origin, reader, writer, remove }) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const [name, value] = reader.split("=", 2);
    const context = await browser.newContext();
    await context.addCookies([{ name, value, url: origin }]);
    const page = await context.newPage();
    await page.goto(origin + "/default/maintenance-journal");
    await page.getByRole("link", { name: "Turner's bench" }).click();
    await page.getByText("First fitting", { exact: true }).waitFor();
    await page.getByRole("button", { name: "Next records" }).click();
    await page.getByText("Adjusted belt", { exact: true }).waitFor();
    await page.getByText("Edited", { exact: true }).waitFor();
    assert.equal(await page.getByText("First fitting").count(), 0);
    const result = await page.request.post(origin + "/api/event", {
      headers: { Cookie: writer },
      data: {
        id: randomUUID(),
        workload: "maintenance-journal",
        action: "correct",
        args: remove,
      },
    });
    assert.ok(result.ok(), await result.text());
    await page.getByText("Adjusted belt", { exact: true }).waitFor({
      state: "detached",
    });
    await page.getByText("Calibrated stops", { exact: true }).waitFor();
    await page.getByRole("button", { name: "Previous records" }).click();
    await page.getByText("First fitting", { exact: true }).waitFor();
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
