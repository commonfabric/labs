const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin, date, zone) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const label = new Intl.DateTimeFormat("en-US", {
      dateStyle: "full",
      timeZone: "UTC",
    }).format(new Date(date + "T00:00:00Z"));
    for (const timezoneId of ["America/Los_Angeles", "Asia/Tokyo"]) {
      const page = await browser.newPage({ timezoneId });
      await page.goto(origin + "/?plan=equipment-checkouts");
      const calendar = page.getByRole("region", { name: "Equipment calendar" });
      await calendar.getByText(label, { exact: true }).waitFor({
        timeout: 8_000,
      });
      assert.equal(await calendar.getByText(zone, { exact: true }).count(), 1);
      await page.close();
    }
    console.log(
      "Installed equipment template formats its civil day in two browser timezones",
    );
  } finally {
    await browser.close();
  }
}

check(...process.argv.slice(2)).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
