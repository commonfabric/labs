const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function run(origin) {
  const browser = await chromium.launch({
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage({
      viewport: { width: 1280, height: 860 },
    });
    await page.goto(origin + "#topics");
    const oldCard = page.locator(".topic-card").filter({
      hasText: "Neighborhood plan",
    });
    await oldCard.waitFor();
    assert.match(await oldCard.locator(".topic-badge").innerText(), /#1/);
    assert.match(
      await oldCard.locator(".topic-card-copy").innerText(),
      /Gather workshop ideas/,
    );
    assert.match(
      await oldCard.locator(".topic-caption").innerText(),
      /1 comment · by Ada Example/,
    );
    // The board supplies summaries. Full archived comments are fetched on Open.
    assert.equal(await page.getByText("Please include a ramp.").count(), 0);
    const archiveLoaded = page.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/topic")
    );
    await oldCard.getByRole("button", { name: "#1 Neighborhood plan" }).click();
    assert.equal((await archiveLoaded).status(), 200);
    await page.getByRole("heading", { name: "#1 Neighborhood plan" }).waitFor();
    await page.getByText("Started by Ada Example", { exact: false }).waitFor();
    await page.getByText("Please include a ramp.", { exact: true }).waitFor();
    await page.getByText("Quinn Example", { exact: true }).waitFor();
    assert.ok(await page.locator(".topic-comment .topic-caption").innerText());
    const link = page.getByRole("link", { name: "Agenda", exact: true });
    assert.equal(
      await link.getAttribute("href"),
      "https://example.test/agenda",
    );
    assert.equal(await link.getAttribute("rel"), "noopener noreferrer");
    await page.getByText("Untrusted link", { exact: true }).waitFor();
    assert.equal(
      await page.getByRole("link", { name: "Untrusted link" }).count(),
      0,
    );
    const backwards = page.getByRole("button", { name: "#2 Follow-up" }).last();
    await page.getByRole("heading", { name: "Referenced by" }).waitFor();
    await backwards.click();
    await page.getByRole("heading", { name: "#2 Follow-up" }).waitFor();

    assert.equal(new URL(page.url()).hash, "#topics?number=2");
    await page.reload();
    await page.locator(".topic-detail").getByRole("heading", {
      name: "#2 Follow-up",
    }).waitFor();
    await page.goBack();
    await page.getByText("Please include a ramp.", { exact: true }).waitFor();

    const observer = await browser.newPage();
    await observer.goto(origin + "?role=reader#topics?number=1");
    await observer.getByText("Please include a ramp.", { exact: true })
      .waitFor();
    assert.equal(
      await observer.getByRole("button", { name: "Post comment" }).count(),
      0,
    );

    const discussion = page.getByRole("textbox", { name: "Comment" });
    await discussion.fill("A new writer comment");
    await page.getByRole("button", { name: "Post comment" }).click();
    await page.getByText("A new writer comment", { exact: true }).waitFor();
    await observer.getByText("A new writer comment", { exact: true }).waitFor();
    await page.getByText("Please include a ramp.", { exact: true }).waitFor();
    assert.match(
      await oldCard.locator(".topic-caption").innerText(),
      /2 comments · by Ada Example/,
    );
    assert.match(await page.locator(".topic-card").first().innerText(), /#1/);
    await page.reload();
    await page.getByText("A new writer comment", { exact: true }).waitFor();

    await page.setViewportSize({ width: 390, height: 844 });
    await oldCard.getByRole("button", { name: "#1 Neighborhood plan" }).click();
    await page.getByRole("heading", { name: "#1 Neighborhood plan" }).waitFor();
    assert.equal(
      await page.locator(".topics-editorial").evaluate((element) =>
        getComputedStyle(element).gridTemplateColumns.split(" ").length
      ),
      1,
    );
    assert.equal(
      await page.evaluate(() =>
        document.documentElement.scrollWidth > globalThis.innerWidth
      ),
      false,
    );
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
