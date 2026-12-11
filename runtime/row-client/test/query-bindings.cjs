/** Exercises the authored provider and separately installed live reader. */

const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const [origin, provider, consumer] = process.argv.slice(2);
const url = (plan) => new URL(`/?plan=${plan}`, origin).href;

async function main() {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const writer = await browser.newPage();
    const first = await browser.newPage();
    const second = await browser.newPage();
    for (
      const [page, pattern] of [
        [writer, provider],
        [first, consumer],
        [second, consumer],
      ]
    ) {
      page.setDefaultTimeout(8_000);
      await page.goto(url(pattern));
      await page.locator('#content[data-template="authored"]').waitFor();
    }

    const choose = async (page, route) => {
      await page.getByRole("textbox", { name: "Route", exact: true }).fill(
        route,
      );
      await page.getByRole("button", { name: "Show departures" }).click();
    };
    const post = async (route, departure) => {
      await writer.getByRole("textbox", { name: "Route", exact: true }).fill(
        route,
      );
      await writer.getByRole("textbox", { name: "Departure", exact: true })
        .fill(departure);
      await writer.getByRole("button", { name: "Add departure" }).click();
      await writer.getByText(departure, { exact: true }).waitFor();
    };
    const matches = (page) =>
      page.getByRole("list", { name: "Matching departures" });
    const row = (page, text) => matches(page).getByText(text, { exact: true });

    await choose(first, "A");
    await choose(second, "B");
    await post("A", "Central");
    await row(first, "Central").waitFor();
    await post("B", "Harbor");
    await row(second, "Harbor").waitFor();
    assert.equal(await row(first, "Harbor").count(), 0);
    assert.equal(await row(second, "Central").count(), 0);

    await choose(first, "B");
    await row(first, "Harbor").waitFor();
    await row(first, "Central").waitFor({ state: "detached" });
    await first.reload();
    await row(first, "Harbor").waitFor();

    await post("B", "Riverside");
    await row(first, "Riverside").waitFor();
    await row(second, "Riverside").waitFor();
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
