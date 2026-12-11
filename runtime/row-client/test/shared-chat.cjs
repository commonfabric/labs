const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function run(origin) {
  const browser = await chromium.launch({
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const owner = await browser.newPage();
    const member = await browser.newPage();
    const [ownerPanel, memberPanel] = await Promise.all(
      [owner, member].map(async (page) => {
        await page.goto(origin + "#fabrichat");
        await page.getByLabel("Message General").waitFor();
        const panel = page.locator("#shared-chat");
        await panel.locator("summary").click();
        await panel.getByLabel("Your member address").waitFor();
        return panel;
      }),
    );
    const address = await memberPanel.getByLabel("Your member address")
      .inputValue();
    assert.notEqual(
      address,
      await ownerPanel.getByLabel("Your member address").inputValue(),
    );
    await ownerPanel.getByLabel("Room name").fill("Study group");
    await ownerPanel.getByRole("button", { name: "Create shared room" })
      .click();
    await ownerPanel.getByLabel("Member address", { exact: true }).fill(
      address,
    );
    await ownerPanel.getByRole("button", { name: "Add member" }).click();
    await ownerPanel.getByRole("button", { name: "Remove member" }).waitFor();
    await memberPanel.locator("summary").click();
    await memberPanel.locator("summary").click();
    for (const panel of [ownerPanel, memberPanel]) {
      await panel.getByRole("link", { name: "Study group" }).click();
    }

    const entry = owner.getByLabel("Message Study group");
    await entry.fill("Only shared with the group");
    await entry.press("Enter");
    await member.getByText("Only shared with the group", { exact: true })
      .waitFor();
    await member.getByRole("button", { name: "Reply", exact: true }).click();
    const reply = member.getByLabel("Your reply");
    await reply.fill("I can write here");
    await reply.press("Enter");
    await owner.getByRole("button", { name: /Reply/ }).first().click();
    await owner.getByText("I can write here", { exact: true }).waitFor();

    const checkbox = (page) =>
      page.getByRole("checkbox", { name: "Also send to the conversation" });
    assert.equal(
      await owner.locator(".chat-message").getByText("I can write here", {
        exact: true,
      }).count(),
      0,
    );
    const prefWrites = [];
    member.on("request", (req) => {
      if (
        req.url().endsWith("/api/event") &&
        req.postDataJSON()?.action === "setReplyPlacement"
      ) prefWrites.push(req);
    });
    const memberBox = checkbox(member);
    await memberBox.waitFor();
    await memberBox.evaluate((box) =>
      box.shadowRoot.querySelector(".checkbox").dispatchEvent(
        new CustomEvent("cf-change", {
          bubbles: true,
          composed: true,
          detail: { checked: true },
        }),
      )
    );
    const pref = member.waitForResponse((r) =>
      r.url().endsWith("/api/event") &&
      r.request().postDataJSON().action === "setReplyPlacement"
    );
    await checkbox(member).press("Space");
    assert.equal((await pref).status(), 200);
    assert.equal(prefWrites.length, 1);
    await member.locator('cf-checkbox[aria-checked="true"]').waitFor();
    assert.equal(await checkbox(owner).getAttribute("aria-checked"), "false");
    await reply.fill("Visible in both places");
    await reply.press("Enter");
    for (const page of [owner, member]) {
      const main = page.locator(".chat-message").filter({
        hasText: "Visible in both places",
      });
      const thread = page.locator(".chat-reply").filter({
        hasText: "Visible in both places",
      });
      await Promise.all([main.waitFor(), thread.waitFor()]);
      assert.equal(
        await main.locator("[data-message]").getAttribute("data-message"),
        await thread.getAttribute("data-message"),
      );
    }
    await member.reload();
    await member.getByRole("button", { name: "Open thread", exact: true })
      .click();
    await member.locator('cf-checkbox[aria-checked="true"]').waitFor();
    await member.locator(".chat-reply").getByText("Visible in both places", {
      exact: true,
    }).waitFor();
    console.log(
      "Thread placement is private, survives reload, and shares a single reply across both room views",
    );

    const roomFiles = (page) => page.locator("[data-chat-file-directory]");
    const directories = [];
    for (const page of [owner, member]) {
      page.on("request", (request) => {
        if (
          request.method() === "GET" &&
          new URL(request.url()).pathname.endsWith("/api/chat-files")
        ) {
          directories.push(page);
        }
      });
      await roomFiles(page).locator("summary").waitFor();
    }

    const rootComposer = owner.locator(".chat-composer");
    const mainFile = rootComposer.getByLabel("Attach files");
    const file = (name, body) => ({
      name,
      mimeType: "text/plain",
      buffer: Buffer.from(body),
    });
    await mainFile.setInputFiles(file("cancelled.txt", "Never sent"));
    await rootComposer.getByRole("button", { name: "Remove cancelled.txt" })
      .click();
    assert.equal(await member.getByText("cancelled.txt").count(), 0);

    const lostResponse = async (route) => {
      const response = await route.fetch();
      assert.equal(response.status(), 200);
      await route.abort();
    };
    await owner.route("**/api/chat-compose", lostResponse, { times: 1 });
    await mainFile.setInputFiles([
      file("only-file.txt", "Attachment without message text"),
      file("second-file.txt", "Another attachment"),
    ]);
    assert.equal(await member.getByText("only-file.txt").count(), 0);
    await rootComposer.getByRole("button", { name: "Send message" }).click();
    await member.getByRole("link", { name: "only-file.txt" }).waitFor();
    await member.getByRole("link", { name: "second-file.txt" }).waitFor();
    // A file selection can complete after the form becomes inert for retry.
    await mainFile.setInputFiles(
      file("next-message.txt", "New draft after send"),
    );
    await owner.getByRole("button", { name: "Retry" }).click();
    await rootComposer.getByRole("button", { name: "Remove only-file.txt" })
      .waitFor({ state: "detached" });
    assert.equal(
      await member.getByRole("link", { name: "only-file.txt" }).count(),
      1,
    );

    await rootComposer.getByRole("button", { name: "Remove second-file.txt" })
      .waitFor({ state: "detached" });
    await rootComposer.getByRole("button", { name: "Remove next-message.txt" })
      .waitFor();
    assert.equal(
      await member.getByRole("link", { name: "next-message.txt" }).count(),
      0,
    );

    assert.deepEqual(directories, []);
    await roomFiles(owner).locator("summary").click();
    const ownerDirectory = roomFiles(owner).getByRole("list", {
      name: "Room files",
    });
    await ownerDirectory.getByRole("link", { name: "second-file.txt" })
      .waitFor();
    assert.deepEqual(directories, [owner]);
    assert.equal(await roomFiles(member).getByRole("list").count(), 0);

    const threadComposer = member.locator(".chat-thread-composer");
    await threadComposer.getByLabel("Attach files").setInputFiles(
      file("thread-file.txt", "Attachment-only reply"),
    );
    await threadComposer.getByRole("button", { name: "Send reply" }).click();
    await ownerDirectory.getByRole("link", { name: "thread-file.txt" })
      .waitFor();
    assert.equal(
      await member.getByRole("link", { name: "thread-file.txt" }).count(),
      2,
    );
    const download = await ownerDirectory.getByRole("link", {
      name: "thread-file.txt",
    }).getAttribute("href");
    await roomFiles(member).locator("summary").click();
    const memberDirectory = roomFiles(member).getByRole("list", {
      name: "Room files",
    });
    await memberDirectory.getByRole("link", { name: "thread-file.txt" })
      .waitFor();
    assert.deepEqual(directories, [owner, owner, member]);
    await roomFiles(owner).locator("summary").click();
    await ownerDirectory.waitFor({ state: "detached" });
    assert.equal(
      await owner.evaluate(
        async (href) => (await fetch(href)).text(),
        download,
      ),
      "Attachment-only reply",
    );
    await member.locator(".chat-composer").getByLabel("Attach files")
      .setInputFiles(file("revoked-draft.txt", "Never sent"));

    let releaseDirectory;
    const pendingDirectory = new Promise((resolve) =>
      releaseDirectory = resolve
    );
    let authorizedDirectory;
    const receivedDirectory = new Promise((resolve) =>
      authorizedDirectory = resolve
    );
    let deliveredDirectory;
    const finishedDirectory = new Promise((resolve) =>
      deliveredDirectory = resolve
    );
    await member.route(
      (url) => url.pathname.endsWith("/api/chat-files"),
      async (route) => {
        const response = await route.fetch();
        authorizedDirectory(response.status());
        await pendingDirectory;
        await route.fulfill({ response });
        deliveredDirectory();
      },
      { times: 1 },
    );
    try {
      await roomFiles(member).getByRole("button", { name: "Refresh files" })
        .click();
      assert.equal(await receivedDirectory, 200);
      await ownerPanel.getByRole("button", { name: "Remove member" }).click();
      await member.locator("#notice").getByText("Unknown instance", {
        exact: true,
      }).waitFor();
    } finally {
      releaseDirectory();
    }
    await finishedDirectory;
    assert.equal(
      await member.getByText("Only shared with the group", {
        exact: true,
      }).count(),
      0,
    );
    assert.equal(await memberDirectory.count(), 0);
    assert.equal(await member.getByLabel("Message Study group").count(), 0);
    assert.equal(await member.getByText("revoked-draft.txt").count(), 0);
    assert.equal(await owner.getByText("revoked-draft.txt").count(), 0);
    assert.equal(
      await member.evaluate(
        async (href) => (await fetch(href)).status,
        download,
      ),
      404,
    );
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
