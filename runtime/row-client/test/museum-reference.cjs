const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    await page.goto(new URL("?role=reader#museum-display", origin).href);
    await page.getByRole("link", { name: "Stone carving" }).click();
    const exhibit = page.getByRole("region", { name: "Exhibit", exact: true });
    const related = exhibit.getByRole("region", { name: "Related exhibits" });
    const choices = exhibit.getByRole("list", { name: "Available placements" });
    await exhibit.getByRole("heading", { name: "Stone carving" }).waitFor();
    await choices.getByText("Bronze casting").waitFor();
    assert.equal(await choices.getByText("Stone carving").count(), 0);
    const offWindow = related.getByRole("link", { name: "Painted vessel" });
    await offWindow.click();
    await exhibit.getByRole("heading", { name: "Painted vessel" }).waitFor();
    await related.getByRole("link", { name: "Bronze casting" }).waitFor();
    await choices.getByText("Stone carving").waitFor();
    assert.equal(await choices.getByText("Bronze casting").count(), 0);
    await page.goBack();
    await exhibit.getByRole("heading", { name: "Stone carving" }).waitFor();
    await offWindow.waitFor();
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
