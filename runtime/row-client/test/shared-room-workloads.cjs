const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function run(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const owner = await browser.newPage();
    const member = await browser.newPage();
    const workloadPanel = async (page, route) => {
      await page.goto(new URL(route, origin).href);
      const panel = page.locator("#shared-chat");
      await panel.locator("summary").click();
      await panel.getByLabel("Your member address").waitFor();
      return panel;
    };
    const [ownerChat, memberChat] = await Promise.all([
      workloadPanel(owner, "#fabrichat"),
      workloadPanel(member, "#fabrichat"),
    ]);
    const memberAddress = await memberChat.getByLabel("Your member address")
      .inputValue();
    assert.notEqual(
      memberAddress,
      await ownerChat.getByLabel("Your member address").inputValue(),
    );
    await ownerChat.getByLabel("Room name").fill("Shared study");
    await ownerChat.getByRole("button", { name: "Create shared room" }).click();
    const chatLink = ownerChat.getByRole("link", { name: "Shared study" });
    await chatLink.waitFor();
    const room = new URLSearchParams(
      (await chatLink.getAttribute("href")).split("?")[1],
    ).get("instance");
    assert.ok(room.startsWith("shared:"));
    await ownerChat.getByLabel("Member address", { exact: true }).fill(
      memberAddress,
    );
    await ownerChat.getByRole("button", { name: "Add member" }).click();
    await ownerChat.getByRole("button", { name: "Remove member" }).waitFor();
    await chatLink.click();
    const message = owner.getByLabel("Message Shared study");
    await message.fill("Chat remains a separate partition");
    await message.press("Enter");
    await owner.getByText("Chat remains a separate partition", { exact: true })
      .waitFor();

    const [ownerNotebook, memberNotebook] = await Promise.all([
      workloadPanel(owner, "/default/room-notebook"),
      workloadPanel(member, "/default/room-notebook"),
    ]);
    assert.equal(
      await ownerNotebook.getByRole("link", { name: "Shared study" }).count(),
      0,
    );
    assert.equal(
      await memberNotebook.getByRole("button", { name: "Use Shared study" })
        .count(),
      0,
    );
    await ownerNotebook.getByRole("button", { name: "Use Shared study" })
      .click();
    await ownerNotebook.getByRole("link", { name: "Shared study" }).waitFor();
    await memberNotebook.locator("summary").click();
    await memberNotebook.locator("summary").click();
    const notebookLink = memberNotebook.getByRole("link", {
      name: "Shared study",
    });
    const address = await notebookLink.getAttribute("href");
    assert.equal(address, "/default/room-notebook/" + room.replace(":", "-"));
    const scoped = member.waitForResponse((response) => {
      const url = new URL(response.url());
      return url.pathname.endsWith("/api/subscribe") &&
        url.searchParams.get("workload") === "room-notebook" &&
        url.searchParams.get("instance") === room;
    });
    await notebookLink.click();
    assert.equal(new URL(member.url()).pathname, address);
    assert.equal((await scoped).status(), 200);
    const record = member.locator('#content[data-view-source="authoritative"]')
      .getByRole("form", { name: "Record", exact: true });
    await record.getByLabel("Label").fill("Notebook entry");
    const posted = member.waitForResponse((response) => {
      const request = response.request();
      if (
        request.method() !== "POST" ||
        new URL(response.url()).pathname !== "/api/event"
      ) return false;
      const submitted = request.postDataJSON();
      return submitted.workload === "room-notebook" &&
        submitted.instance === room && submitted.action === "record";
    });
    await record.getByRole("button", { name: "Record", exact: true }).click();
    const admitted = await posted;
    assert.equal(admitted.status(), 200);
    assert.equal(
      admitted.request().postDataJSON().args.label,
      "Notebook entry",
    );
    await member.getByText("Notebook entry", { exact: true }).waitFor();
    assert.equal(
      await member.getByText("Chat remains a separate partition", {
        exact: true,
      }).count(),
      0,
    );

    const revoke = ownerNotebook.getByRole("button", { name: "Remove member" });
    await revoke.evaluate((button) => button.click());
    await ownerNotebook.locator("#shared-chat-status").getByText(/activate/i)
      .waitFor();
    assert.equal(
      await member.getByText("Notebook entry", { exact: true }).count(),
      1,
    );
    await revoke.click();
    await member.locator("#notice").getByText("Unknown instance", {
      exact: true,
    }).waitFor();
    await notebookLink.waitFor({ state: "detached" });
    assert.equal(
      await member.getByText("Notebook entry", { exact: true }).count(),
      0,
    );
    await member.goto(
      new URL("#fabrichat?" + new URLSearchParams({ instance: room }), origin)
        .href,
    );
    await member.locator("#notice").getByText("Unknown instance", {
      exact: true,
    }).waitFor();
    assert.equal(await member.getByLabel("Message Shared study").count(), 0);
    await member.goto(new URL("#room-notebook", origin).href);
    const panel = member.locator("#shared-chat");
    const endpoint = (url) =>
      url.pathname.endsWith("/api/chat-rooms") &&
      url.searchParams.get("workload") === "room-notebook";
    let recordFetch;
    const fetched = new Promise((resolve) => recordFetch = resolve);
    let release;
    const resume = new Promise((resolve) => release = resolve);
    let recordDelivery;
    const delivered = new Promise((resolve) => recordDelivery = resolve);
    await member.route(endpoint, async (route) => {
      const response = await route.fetch();
      recordFetch(response.status());
      await resume;
      await route.fulfill({ response });
      recordDelivery();
    }, { times: 1 });
    try {
      await panel.locator("summary").click();
      assert.equal(await fetched, 200);
      await member.evaluate(() => location.hash = "#ordinary-notebook");
      await member.getByRole("heading", { name: "Ordinary Notebook" })
        .waitFor();
      await panel.waitFor({ state: "hidden" });
    } finally {
      release();
    }
    await delivered;
    assert.equal(await panel.getByLabel("Your member address").count(), 0);
    console.log(
      "Rendered scoped directories admit, bind and revoke across two workloads",
    );
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
