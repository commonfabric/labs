const assert = require("node:assert/strict");
const fs = require("node:fs");
const { randomUUID } = require("node:crypto");
const { chromium, request } = require("playwright");

const { origin, owner, member, reader, room, grant, historical } = JSON.parse(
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
      await archive.getByRole("button", { name: "Edit message", exact: true })
        .click();
      await archive.getByLabel("Edit message body").fill(
        "Archived display edit",
      );
      await archive.getByRole("button", { name: "Save edit", exact: true })
        .click();
      await archive.getByText("Archived display edit", { exact: true })
        .waitFor();
      await archive.getByText("Edited", { exact: true }).waitFor();
      await archive.getByText("You", { exact: true }).waitFor();
      await archive.getByRole("button", { name: "Reply", exact: true }).click();
      const oldThread = archive.getByRole("region", { name: "Message thread" });
      await oldThread.getByText("Replying to: Archived display edit").waitFor();
      await oldThread.getByRole("button", { name: "Close thread" }).click();
      await oldThread.waitFor({ state: "detached" });
      assert.deepEqual(indexedReads, []);
      return;
    }
    const scopedRowsPage = await archive.context().newPage();
    await scopedRowsPage.goto(origin + "/default/scope-checklist");
    await scopedRowsPage.getByRole("heading", { name: "First open" }).waitFor();
    await scopedRowsPage.getByRole("button", { name: "Done", exact: true })
      .click();
    await scopedRowsPage.getByRole("heading", { name: "First checked" })
      .waitFor();
    await scopedRowsPage.close();
    await archive.goto(origin + "/default/field-specimens");
    await archive.getByText("Recorded by you", { exact: true }).first()
      .waitFor();
    assert.equal(
      await archive.getByText("Recorded by you", { exact: true }).count(),
      2,
    );
    await archive.getByRole("heading", { name: "Field specimens", level: 2 })
      .waitFor();
    await archive.getByText("Photograph directory available", { exact: true })
      .waitFor();
    const namedNotebook = await archive.context().newPage();
    await namedNotebook.goto(
      origin + "/#field-specimens?instance=" +
        encodeURIComponent("shared:" + room),
    );
    await namedNotebook.getByRole("heading", { name: "Showcase" }).waitFor();
    await namedNotebook.getByText("Photograph directory available", {
      exact: true,
    }).waitFor();
    await namedNotebook.close();
    await archive.getByText("Writer mode", { exact: true }).waitFor();
    await archive.getByText("Quartz is visible", { exact: true }).waitFor();
    await archive.getByText("Specimen 💙 · 2", { exact: true }).waitFor();
    await archive.getByText("Quartz count 0", { exact: true }).waitFor();
    assert.match(
      await archive.locator("[data-test-badge]").first().innerText(),
      /^[A-Z0-9_-]{2}$/,
    );
    await archive.getByText("💙 Δ", { exact: true }).waitFor();
    await archive.getByText("💙 …", { exact: true }).waitFor();
    const [readerContext, readOnly] = await session(browser, reader);
    await readOnly.goto(origin + "/default/field-specimens");
    await readOnly.getByText("Reader mode", { exact: true }).waitFor();
    assert.equal(
      await readOnly.getByText("Recorded by you", { exact: true }).count(),
      0,
    );
    assert.equal(
      await readOnly.getByText("Recorded by another visitor", { exact: true })
        .count(),
      2,
    );
    await readerContext.close();
    const granite = archive.getByRole("button", {
      name: "Granite",
      exact: true,
    });
    const quartz = archive.getByRole("button", { name: "Quartz", exact: true });
    const related = archive.getByRole("region", { name: "Related records" });
    await granite.click();
    await related.getByText("Granite seam", { exact: true }).waitFor();
    await archive.getByText("Selected specimen Granite", { exact: true })
      .waitFor();
    await archive.getByText("Seam present in selection", { exact: true })
      .waitFor();
    assert.equal(await granite.getAttribute("aria-expanded"), "true");
    assert.equal(await quartz.getAttribute("aria-expanded"), "false");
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
    await archive.getByText("Selected specimen Quartz", { exact: true })
      .waitFor();
    assert.equal(
      await archive.getByText("Seam present in selection", { exact: true })
        .count(),
      0,
    );
    assert.equal(await granite.getAttribute("aria-expanded"), "false");
    assert.equal(await quartz.getAttribute("aria-expanded"), "true");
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
    const legacyPresentation = [];
    chat.on("request", (req) => {
      if (new URL(req.url()).pathname.endsWith("/render/presentation.js")) {
        legacyPresentation.push(req.url());
      }
    });
    await chat.goto(origin + "/default/fabrichat/shared-" + room);
    await chat.getByRole("heading", { name: "Showcase", level: 2 }).waitFor();
    await chat.getByLabel("Message Showcase").waitFor();
    await chat.locator("[data-row-file-directory]").waitFor();
    const message = chat.locator("article.chat-message");
    await message.getByText("React", { exact: true }).click();
    await message.getByRole("button", { name: "Add 👍 reaction", exact: true })
      .click();
    await message.getByRole("button", {
      name: "Remove 👍 reaction, 1 reaction",
      exact: true,
    }).waitFor();
    const opener = chat.getByRole("button", { name: "Reply", exact: true });
    await opener.press("Enter");
    const panel = chat.getByRole("region", { name: "Message thread" });
    const composer = panel.getByLabel("Your reply");
    await composer.waitFor();
    assert.equal(await opener.getAttribute("aria-expanded"), "true");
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
    assert.equal(
      await chat.locator("article.chat-message").getByRole("button", {
        name: "Edit message",
      }).count(),
      0,
    );
    await panel.getByRole("button", { name: "Edit message" }).click();
    const editor = panel.getByLabel("Edit message body");
    await editor.fill("Unsaved temporary text");
    await panel.getByRole("button", { name: "Cancel edit" }).click();
    await panel.getByRole("button", { name: "Edit message" }).click();
    assert.equal(await editor.inputValue(), "First reply");
    await editor.fill("   ");
    const refused = chat.waitForResponse((response) =>
      response.status() === 422 &&
      response.request().postDataJSON()?.action === "editMessage"
    );
    await panel.getByRole("button", { name: "Save edit" }).click();
    await refused;
    assert.equal(await editor.inputValue(), "   ");
    await editor.fill("Revised reply");
    await panel.getByRole("button", { name: "Save edit" }).click();
    await panel.getByText("Revised reply", { exact: true }).waitFor();
    await panel.getByText("Edited", { exact: true }).waitFor();
    assert.equal(await panel.locator('[data-own-message="true"]').count(), 1);
    const reply = panel.locator(".chat-reply");
    await reply.getByText("React", { exact: true }).click();
    await reply.getByRole("button", { name: "Add 🎉 reaction", exact: true })
      .click();
    await reply.getByRole("button", {
      name: "Remove 🎉 reaction, 1 reaction",
      exact: true,
    }).waitFor();
    const [viewerContext, viewer] = await session(browser, owner);
    await viewer.goto(origin + "/default/fabrichat/shared-" + room);
    await viewer.getByRole("button", { name: "1 reply", exact: true }).click();
    const peerReply = viewer.getByRole("region", { name: "Message thread" })
      .locator(".chat-reply");
    await peerReply.getByRole("button", {
      name: "Add 🎉 reaction, 1 reaction",
      exact: true,
    }).waitFor();
    await viewerContext.close();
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
    assert.deepEqual(legacyPresentation, []);
    await panel.waitFor({ state: "detached" });
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
