const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    page.on("pageerror", (error) => console.error(error));
    await page.goto(origin + "?role=reader#service-manual");
    await page.getByRole("link", { name: "Bench setup" }).click();
    const chapter = page.getByRole("region", { name: "Manual chapter" });
    await chapter.getByRole("link", { name: "torque values" }).click();
    await chapter.getByRole("heading", { name: "Fastener table" }).waitFor();
    await chapter.getByRole("link", { name: "Bench setup" }).click();
    await chapter.getByRole("heading", { name: "Bench setup" }).waitFor();
    assert.equal(
      await chapter.getByRole("link", { name: "#2", exact: true }).count(),
      0,
    );
    await chapter.getByRole("link", { name: "soon" }).click();
    await chapter.getByRole("heading", { name: "Inspection checklist" })
      .waitFor();
    const writer = await browser.newPage();
    const events = [];
    writer.on("request", (request) => {
      if (
        new URL(request.url()).pathname === "/api/event" &&
        request.method() === "POST"
      ) {
        events.push(request.postDataJSON());
      }
    });
    await writer.goto(origin + "?role=writer#service-manual");
    const number = writer.getByRole("spinbutton", { name: "Chapter number" });
    await number.fill("9007199254740992");
    await writer.getByLabel("Title", { exact: true }).fill("Test bed");
    await writer.getByLabel("Instructions", { exact: true }).fill(
      "Record the measurement.",
    );
    const save = writer.getByRole("button", { name: "Save chapter" });
    await save.click();
    await writer.getByText("Enter a safe integer.", { exact: true }).waitFor();
    await number.fill("104");
    await save.click();
    await writer.getByRole("link", { name: "Test bed" }).click();
    await writer.getByRole("heading", { name: "Test bed" }).waitFor();
    assert.deepEqual(events.map((event) => event.args.number), [104]);
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
