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

    await ownerPanel.getByRole("button", { name: "Remove member" }).click();
    await member.locator("#notice").getByText("Unknown instance", {
      exact: true,
    }).waitFor();
    assert.equal(
      await member.getByText("Only shared with the group", {
        exact: true,
      }).count(),
      0,
    );
    assert.equal(await member.getByLabel("Message Study group").count(), 0);
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
