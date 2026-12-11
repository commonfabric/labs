const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin, number) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const writer = await browser.newPage({
      viewport: { width: 440, height: 820 },
    });
    const peer = await browser.newPage();
    const url = new URL("/default/top/" + number, origin).href;
    const peerDetailRequests = [];
    peer.on("request", (request) => {
      if (new URL(request.url()).pathname.endsWith("/api/topic")) {
        peerDetailRequests.push(request.url());
      }
    });
    for (const page of [writer, peer]) {
      page.setDefaultTimeout(8000);
      await page.goto(url);
    }
    await peer.getByRole("form", { name: "Add a link" }).waitFor();
    const initialDetailRequests = peerDetailRequests.length;
    const composer = writer.getByRole("form", { name: "Add a link" });
    await composer.getByLabel("Kind").selectOption("pr");
    await composer.getByLabel("URL").fill(
      "https://example.test/changes/22#review",
    );
    await composer.getByLabel("Label", { exact: false }).fill("Review notes");
    const reply = writer.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/event") &&
      response.request().postDataJSON()?.action === "addLink"
    );
    await composer.getByRole("button", { name: "Add link" }).click();
    assert.equal((await reply).status(), 200);
    const saved = peer.getByRole("link", { name: "Review notes" });
    await saved.waitFor();
    assert.equal(
      await saved.getAttribute("href"),
      "https://example.test/changes/22#review",
    );
    assert.equal(await saved.getAttribute("rel"), "noopener noreferrer");
    assert.equal(await saved.getAttribute("target"), "_blank");
    assert.equal(
      await peer.getByRole("button", { name: "Retract Review notes" }).count(),
      0,
    );
    assert.equal(await composer.getByLabel("URL").inputValue(), "");
    await writer.reload();
    const retract = writer.getByRole("button", {
      name: "Retract Review notes",
    });
    await retract.evaluate((button) => button.click());
    await writer.locator("#notice").filter({
      hasText: "Activate this control directly with your keyboard or pointer.",
    }).waitFor();
    await saved.waitFor();
    await retract.press("Enter");
    await saved.waitFor({ state: "detached" });
    assert.equal(peerDetailRequests.length, initialDetailRequests);
    assert.equal(
      await writer.evaluate(() => document.documentElement.scrollWidth),
      440,
    );
  } finally {
    await browser.close();
  }
}

check(process.argv[2], process.argv[3]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
