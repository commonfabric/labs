const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const owner = await browser.newPage();
    const guest = await browser.newPage();
    const url = new URL("?plan=poll-option-controls", origin).href;
    for (const page of [owner, guest]) {
      page.setDefaultTimeout(8000);
      await page.goto(url);
      await page.locator('#content[data-template="authored"]').waitFor();
    }
    const card = (page, title) =>
      page.getByRole("article").filter({
        has: page.getByRole("heading", { name: title, exact: true }),
      });
    for (const title of ["Noodles", "Salad"]) {
      await owner.getByLabel("Option", { exact: true }).fill(title);
      await owner.getByRole("button", { name: "Add option" }).click();
      await card(owner, title).getByText("No vote").waitFor();
    }
    const first = card(owner, "Noodles");
    const second = card(owner, "Salad");
    const like = first.getByRole("button", { name: "Like" });
    const clear = first.getByRole("button", { name: "Clear my vote" });
    assert.equal(await clear.isDisabled(), true);
    await like.click();
    await first.getByText("Liked", { exact: true }).waitFor();
    await second.getByText("No vote").waitFor();
    await owner.reload();
    await first.getByText("Liked", { exact: true }).waitFor();
    await clear.click();
    await first.getByText("No vote").waitFor();
    await second.getByText("No vote").waitFor();
    assert.equal(await guest.getByRole("article").count(), 0);
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
