const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await browser.newContext();
    const first = await context.newPage();
    const second = await context.newPage();
    const outsider = await browser.newPage();
    const board = "?role=reader#service-history";
    const open = async (page, route = board) => {
      await page.goto(new URL(route, origin).href);
      await page.locator('#content[data-view-source="authoritative"]')
        .waitFor();
    };
    await open(first);
    await open(second);
    await open(outsider);
    const rows = (page) =>
      page.getByRole("region", { name: "Maintenance history" })
        .getByRole("listitem");
    assert.equal(await rows(first).count(), 2);
    const expanded = rows(second).nth(2);
    const browse = first.waitForResponse((response) => {
      const request = response.request();
      return new URL(request.url()).pathname === "/api/activity/page" &&
        request.postDataJSON()?.workload === "service-history";
    });
    await first.getByRole("button", { name: "Older records" }).click();
    assert.equal((await browse).status(), 200);
    await expanded.waitFor();
    assert.equal(await rows(first).count(), 3);
    assert.equal(await rows(outsider).count(), 2);
    await first.reload();
    await rows(first).nth(2).waitFor();
    await first.getByRole("button", { name: "Latest only" }).click();
    await expanded.waitFor({ state: "detached" });
    await open(first, "?role=reader#backup-cabinet");
    assert.equal(await rows(first).count(), 1);
    assert.equal(
      await first.getByRole("button", { name: "Latest only" }).count(),
      0,
    );
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
