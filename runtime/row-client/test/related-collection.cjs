const assert = require("node:assert/strict");
const fs = require("node:fs");
const { randomUUID } = require("node:crypto");
const { chromium, request } = require("playwright");

const { origin, owner, member, room, grant, historical } = JSON.parse(
  fs.readFileSync(0),
);

async function session(browser, cookie) {
  const context = await browser.newContext();
  const [name, value] = cookie.split("=");
  await context.addCookies([{ name, value, url: origin }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  return [context, page];
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const [ownerContext, archive] = await session(browser, owner);
    if (historical) {
      const indexedReads = [];
      archive.on("request", (event) => {
        if (new URL(event.url()).pathname.endsWith("/api/collection-thread")) {
          indexedReads.push(event.url());
        }
      });
      await archive.goto(origin + "/default/fabrichat");
      await archive.getByRole("button", { name: "Reply", exact: true }).click();
      const oldThread = archive.getByRole("region", { name: "Message thread" });
      await oldThread.getByText("Replying to: Archived display root").waitFor();
      await oldThread.getByRole("button", { name: "Close thread" }).click();
      await oldThread.waitFor({ state: "detached" });
      assert.deepEqual(indexedReads, []);
      return;
    }
    await archive.goto(origin + "/default/field-specimens");
    const granite = archive.getByRole("button", {
      name: "Granite",
      exact: true,
    });
    const quartz = archive.getByRole("button", { name: "Quartz", exact: true });
    const related = archive.getByRole("region", { name: "Related records" });
    await granite.click();
    await related.getByText("Granite seam", { exact: true }).waitFor();
    const parent = await granite.getAttribute("data-related-select");
    const offWindow = await archive.request.post(origin + "/api/event", {
      data: {
        id: randomUUID(),
        workload: "field-specimens",
        action: "recordPhotographed",
        args: { label: "Live off-board inclusion", parent },
      },
    });
    assert.ok(offWindow.ok(), await offWindow.text());
    await related.getByText("Live off-board inclusion", { exact: true })
      .waitFor();
    assert.equal(
      await archive.getByRole("button", {
        name: "Live off-board inclusion",
        exact: true,
      }).count(),
      0,
    );
    await quartz.click();
    await related.getByText("Quartz", { exact: true }).waitFor();
    assert.equal(await related.getByText("Granite seam").count(), 0);
    await related.getByRole("button", { name: "Close related records" })
      .click();
    assert.equal(
      await quartz.evaluate((button) => document.activeElement === button),
      true,
    );

    let releaseOld;
    let receivedOld;
    let finishedOld;
    const held = new Promise((resolve) => releaseOld = resolve);
    const received = new Promise((resolve) => receivedOld = resolve);
    const finished = new Promise((resolve) => finishedOld = resolve);
    const pattern = "**/api/collection-thread?**";
    const holdFirst = async (route) => {
      const response = await route.fetch();
      receivedOld();
      await held;
      try {
        await route.fulfill({ response });
      } catch {
        // The superseded browser request may already have been aborted.
      } finally {
        finishedOld();
      }
    };
    await archive.route(pattern, holdFirst, { times: 1 });
    await granite.click();
    await received;
    await quartz.click();
    await related.getByText("Quartz", { exact: true }).waitFor();
    releaseOld();
    await finished;
    assert.equal(await related.getByText("Granite seam").count(), 0);
    await related.getByRole("button", { name: "Close related records" })
      .click();

    await archive.route(pattern, async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      body.binding.actor.id = "a different principal";
      await route.fulfill({ response, json: body });
    });
    await granite.click();
    await related.getByText("The related records could not be verified.")
      .waitFor();
    assert.equal(await related.getByText("Granite seam").count(), 0);
    await archive.unroute("**/api/collection-thread?**");
    await archive.getByRole("link", { name: "Home", exact: true }).click();
    await archive.goBack();
    await granite.waitFor();
    assert.equal(await related.count(), 0);
    await ownerContext.close();

    const [memberContext, chat] = await session(browser, member);
    await chat.goto(origin + "/default/fabrichat/shared-" + room);
    const opener = chat.getByRole("button", { name: "Reply", exact: true });
    await opener.press("Enter");
    const panel = chat.getByRole("region", { name: "Message thread" });
    const composer = panel.getByLabel("Your reply");
    await composer.waitFor();
    assert.equal(
      await composer.evaluate((node) => document.activeElement === node),
      true,
    );
    await composer.fill("First reply");
    const sent = chat.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/event") &&
      response.request().postDataJSON()?.action === "postReply"
    );
    await panel.getByRole("button", { name: "Send reply" }).click();
    const receipt = await sent;
    assert.equal(receipt.status(), 200, await receipt.text());
    await panel.getByText("First reply", { exact: true }).waitFor();
    await panel.getByRole("button", { name: "Edit message" }).click();
    const editor = panel.locator('textarea[name="text"]').first();
    await editor.fill("Revised reply");
    await panel.getByRole("button", { name: "Save edit" }).click();
    await panel.getByText("Revised reply", { exact: true }).waitFor();
    await memberContext.setOffline(true);
    await panel.waitFor({ state: "detached" });
    await memberContext.setOffline(false);
    await chat.getByRole("button", { name: "1 reply", exact: true }).click();
    await panel.getByText("Revised reply", { exact: true }).waitFor();
    const result = await request.newContext({
      extraHTTPHeaders: { Cookie: owner },
    });
    const revoked = await result.post(origin + "/api/chat-rooms", {
      data: { ...grant, action: "revoke" },
    });
    assert.ok(revoked.ok());
    await panel.waitFor({ state: "detached" });
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
