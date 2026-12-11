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
    const legacyRequests = [];
    page.on("request", (request) => {
      if (new URL(request.url()).pathname.endsWith("/render/presentation.js")) {
        legacyRequests.push(request.url());
      }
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
    const boardCaption = await oldCard.locator(".topic-caption").innerText();
    await page.getByRole("textbox", { name: "Search topics" }).fill("workshop");
    await page.getByRole("button", { name: "Search", exact: true }).click();
    await page.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    await oldCard.waitFor();
    assert.equal(await page.locator(".topic-card").count(), 1);
    assert.equal(
      await oldCard.locator(".topic-caption").innerText(),
      boardCaption,
    );
    // The board supplies summaries. Full archived comments are fetched on Open.
    assert.equal(await page.getByText("Please include a ramp.").count(), 0);
    const archiveLoaded = page.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/item")
    );
    const opener = oldCard.getByRole("link", { name: "#1 Neighborhood plan" });
    assert.equal(await opener.getAttribute("href"), "#topics?number=1");
    const [newTab] = await Promise.all([
      page.context().waitForEvent("page"),
      opener.click({
        modifiers: [process.platform === "darwin" ? "Meta" : "Control"],
      }),
    ]);
    await newTab.getByRole("heading", { name: "#1 Neighborhood plan" })
      .waitFor();
    assert.equal(
      await newTab.getByRole("region", { name: "Topic board" }).count(),
      0,
    );
    await newTab.close();

    // Pause the detail request to test the intermediate authorized preview.
    let releaseDetail;
    const detailAllowed = new Promise((resolve) => {
      releaseDetail = resolve;
    });
    const delayDetail = async (route) => {
      await detailAllowed;
      await route.continue();
    };
    await page.route("**/api/item?**", delayDetail, { times: 1 });
    try {
      await opener.click();
      await page.getByRole("heading", { name: "#1 Neighborhood plan" })
        .waitFor();
      await page.locator(".topic-detail .message-text").filter({
        hasText: "Gather workshop ideas",
      }).waitFor();
      assert.equal(await page.getByText("Loading topic…").count(), 0);
      assert.equal(await page.getByText("Please include a ramp.").count(), 0);
      assert.equal(
        await page.getByRole("button", { name: "Post comment" }).count(),
        0,
      );
    } finally {
      releaseDetail();
    }
    assert.equal((await archiveLoaded).status(), 200);
    await page.getByRole("heading", { name: "#1 Neighborhood plan" }).waitFor();
    assert.equal(
      await page.getByRole("region", { name: "Topic board" }).count(),
      0,
    );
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
    const archivedLinks = page.getByRole("region", { name: "Archived links" });
    assert.equal(
      await archivedLinks.getByRole("link", { name: "Archived source 51" })
        .count(),
      0,
    );
    await archivedLinks.getByRole("button", { name: "Next records" }).click();
    await archivedLinks.getByRole("link", { name: "Archived source 51" })
      .waitFor();
    await page.getByText("Please include a ramp.", { exact: true }).waitFor();
    await archivedLinks.getByRole("button", { name: "Previous records" })
      .click();
    await archivedLinks.getByRole("link", { name: "Agenda" }).waitFor();
    const backwards = page.getByRole("link", { name: "#2 Follow-up" });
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
    await page.locator("p.message-text").filter({
      hasText: "A new writer comment",
    }).waitFor();
    await observer.getByText("A new writer comment", { exact: true }).waitFor();
    await page.getByText("Please include a ramp.", { exact: true }).waitFor();
    await page.getByRole("link", { name: "Back to board" }).click();
    await oldCard.waitFor();
    assert.match(
      await oldCard.locator(".topic-caption").innerText(),
      /2 comments · by Ada Example/,
    );
    assert.match(await page.locator(".topic-card").first().innerText(), /#1/);
    await page.goBack();
    await page.reload();
    await page.locator("p.message-text").filter({
      hasText: "A new writer comment",
    }).waitFor();

    const management = page.locator(".topic-comment").filter({
      hasText: "A new writer comment",
    });
    await management.getByText("Manage comment", { exact: true }).click();
    const edit = management.getByRole("textbox", { name: "Edit comment" });
    assert.equal(await edit.inputValue(), "A new writer comment");
    await edit.fill("Revised writer comment");
    await management.getByRole("button", { name: "Save comment" }).click();
    await observer.getByText("Revised writer comment", { exact: true })
      .waitFor();
    assert.equal(
      await observer.getByText("Manage comment", { exact: true }).count(),
      0,
    );
    await page.getByRole("button", { name: "Retract comment" }).click();
    await observer.getByText("Revised writer comment", { exact: true })
      .waitFor({ state: "detached" });
    await page.getByText("Please include a ramp.", { exact: true }).waitFor();
    await page.getByRole("link", { name: "Back to board" }).click();
    await oldCard.waitFor();
    assert.match(
      await oldCard.locator(".topic-caption").innerText(),
      /1 comment · by Ada Example/,
    );

    await page.setViewportSize({ width: 390, height: 844 });
    await oldCard.getByRole("link", { name: "#1 Neighborhood plan" }).click();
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
    await page.getByRole("link", { name: "Back to board" }).click();
    await oldCard.waitFor();
    await page.route(
      "**/api/item?**",
      (route) =>
        route.fulfill({
          status: 404,
          json: { ok: false, error: { message: "Unknown topic" } },
        }),
      {
        times: 1,
      },
    );
    await opener.click();
    await page.getByRole("status").filter({ hasText: /^Unknown topic$/ })
      .waitFor();
    assert.equal(
      await page.getByRole("heading", { name: "#1 Neighborhood plan" }).count(),
      0,
    );
    await page.getByRole("link", { name: "Back to board" }).click();
    await oldCard.waitFor();
    for (const number of ["99999", "bad"]) {
      await page.goto(origin + "#topics?number=" + number);
      await page.getByRole("status").filter({ hasText: /^Unknown topic$/ })
        .waitFor();
      assert.equal(await page.locator(".topic-card").count(), 0);
      await page.getByRole("link", { name: "Back to board" }).click();
      await oldCard.waitFor();
    }

    const query = page.getByRole("textbox", { name: "Search topics" });
    await query.fill("workshop");
    await page.getByRole("button", { name: "Search", exact: true }).click();
    await page.getByRole("status").filter({ hasText: /^1 match$/ }).waitFor();
    await oldCard.waitFor();
    assert.equal(await query.inputValue(), "workshop");
    const filingTitle = page.getByLabel("Title", { exact: true });
    const fileTopic = page.getByRole("button", { name: "File topic" });
    await filingTitle.fill("   ");
    const refused = page.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/event") &&
      response.request().postDataJSON()?.action === "file"
    );
    await fileTopic.click();
    assert.equal((await refused).status(), 422);
    await page.locator("#content:not([aria-busy])").waitFor();
    await oldCard.waitFor();
    assert.equal(await query.inputValue(), "workshop");
    await filingTitle.fill("Local cedar");
    await page.getByLabel("Description").fill("Initial local text");
    await page.getByRole("button", { name: "File topic" }).click();
    const cedar = page.getByRole("link", { name: "#3 Local cedar" });
    await cedar.waitFor();
    assert.equal(await query.inputValue(), "");
    assert.equal(
      await page.getByRole("button", { name: "Clear search" }).count(),
      0,
    );
    const address = await cedar.getAttribute("href");
    await cedar.click();
    await page.getByRole("heading", { name: "#3 Local cedar" }).waitFor();
    await page.getByText("Started by you", { exact: false }).waitFor();
    await observer.goto(origin + "?role=reader" + address);
    await observer.getByRole("heading", { name: "#3 Local cedar" }).waitFor();
    assert.equal(
      await observer.getByText("Rename", { exact: true }).count(),
      0,
    );

    const rename = page.getByText("Rename", { exact: true });
    await rename.click();
    const title = page.getByRole("textbox", { name: "Topic title" }).locator(
      "input",
    );
    assert.equal(await title.inputValue(), "Local cedar");
    await title.fill("Unsaved title");
    await page.getByRole("button", { name: "Cancel", exact: true }).click();
    await title.waitFor({ state: "hidden" });
    await page.getByRole("heading", { name: "#3 Local cedar" }).waitFor();
    await rename.click();
    assert.equal(await title.inputValue(), "Local cedar");
    await title.fill("Renamed cedar");
    await page.getByRole("button", { name: "Save title" }).click();
    await observer.getByRole("heading", { name: "#3 Renamed cedar" }).waitFor();
    await title.waitFor({ state: "hidden" });
    assert.equal(new URL(page.url()).hash, address);

    await page.getByText("Edit body", { exact: true }).click();
    const body = page.getByRole("textbox", { name: "Topic body" });
    assert.equal(await body.inputValue(), "Initial local text");
    await body.fill("Durable edited text");
    await page.getByRole("button", { name: "Save body" }).click();
    await observer.getByText("Durable edited text", { exact: true }).waitFor();
    await body.waitFor({ state: "hidden" });
    const referenceChoices = page.getByLabel("Related topic");
    await referenceChoices.selectOption({ label: "#2 Follow-up" });
    await page.getByRole("button", { name: "Add reference" }).click();
    const reference = observer.getByRole("link", { name: "#2 Follow-up" });
    await reference.waitFor();
    assert.equal(
      await referenceChoices.getByRole("option", { name: "#2 Follow-up" })
        .count(),
      0,
    );
    assert.equal(
      await observer.getByRole("button", { name: "Add reference" }).count(),
      0,
    );
    await reference.click();
    await observer.getByRole("heading", { name: "#2 Follow-up" }).waitFor();
    assert.deepEqual(legacyRequests, []);
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
