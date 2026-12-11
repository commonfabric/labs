const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin, instance, memberCookie, ownerCookie) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  async function authenticated(cookie) {
    const context = await browser.newContext();
    const split = cookie.indexOf("=");
    await context.addCookies([{
      name: cookie.slice(0, split),
      value: cookie.slice(split + 1),
      url: origin,
    }]);
    return context;
  }
  try {
    const context = await authenticated(memberCookie);
    const member = await context.newPage();
    const other = await context.newPage();
    const owner = await (await authenticated(ownerCookie)).newPage();
    const path = "/default/fabrichat/" + instance.replace(":", "-");
    const field = (page) => page.locator(".chat-composer textarea");
    const button = (page) =>
      page.getByRole("button", { name: "Send message", exact: true });
    const waitValue = (page, value) =>
      page.waitForFunction(
        (expected) =>
          document.querySelector(".chat-composer textarea")?.value === expected,
        value,
      );
    for (const page of [member, other, owner]) {
      await page.goto(new URL(path, origin).href);
      await field(page).waitFor();
      await page.locator('#connection[data-transport="scoped"]').waitFor();
    }
    await field(member).fill("Earlier draft");
    await waitValue(other, "Earlier draft");
    await waitValue(owner, "");
    await member.reload();
    await waitValue(member, "Earlier draft");

    const seen = Promise.withResolvers();
    const resume = Promise.withResolvers();
    await member.route("**/api/event", async (route) => {
      seen.resolve(route.request().postDataJSON());
      await resume.promise;
      await route.continue();
    }, { times: 1 });
    await button(member).click();
    const sent = await seen.promise;
    assert.equal(sent.action, "sendComposer");
    assert.equal(sent.args.text, "Earlier draft");
    assert.match(sent.args.revision, /^cfrow1:[a-f0-9]{64}$/);
    await field(other).fill("Newer draft");
    await waitValue(member, "Newer draft");
    resume.resolve();
    await owner.getByText("Earlier draft", { exact: true }).waitFor();
    await waitValue(member, "Newer draft");

    await field(member).press("Shift+Enter");
    await waitValue(other, "Newer draft\n");
    await field(other).fill("Immediate Enter");
    await field(other).press("Enter");
    await owner.getByText("Immediate Enter", { exact: true }).waitFor();
    await waitValue(member, "");
    await waitValue(other, "");

    await member.locator('.chat-composer input[type="file"]').setInputFiles({
      name: "composer-proof.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("Attachment only"),
    });
    await button(member).click();
    await owner.getByText("composer-proof.txt", { exact: false }).first()
      .waitFor();
    await waitValue(member, "");
  } finally {
    await browser.close();
  }
}

check(...process.argv.slice(2)).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
