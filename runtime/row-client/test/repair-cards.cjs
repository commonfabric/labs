const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin, cookie) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const owner = await browser.newContext();
    const [name, value] = cookie.split("=", 2);
    await owner.addCookies([{ name, value, url: origin }]);
    const editor = await owner.newPage();
    const visitor = await browser.newPage();
    await editor.goto(origin + "/#repair-cards");
    await editor.getByRole("link", { name: "Hydraulic lift" }).click();
    await visitor.goto(origin + "/?role=reader#repair-cards?item=lift");
    const title = visitor.getByRole("heading", { name: "Hydraulic lift" });
    await title.waitFor();
    assert.equal(
      await visitor.getByRole("button", { name: "Rename repair" }).count(),
      0,
    );
    await editor.getByRole("textbox", { name: "Repair name" }).fill(
      "Verified lift",
    );
    await editor.getByRole("button", { name: "Rename repair" }).click();
    await visitor.getByRole("heading", { name: "Verified lift" }).waitFor();
  } finally {
    await browser.close();
  }
}

let input = "";
process.stdin.on("data", (chunk) => input += chunk);
process.stdin.on("end", () => {
  const { origin, cookie } = JSON.parse(input);
  check(origin, cookie).catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
});
