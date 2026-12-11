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
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
