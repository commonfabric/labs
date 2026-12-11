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
    const member = await authenticated(memberCookie);
    const owner = await (await authenticated(ownerCookie)).newPage();
    const first = await member.newPage();
    const second = await member.newPage();
    const route = new URL(
      "/default/room-draft/" + instance.replace(":", "-"),
      origin,
    ).href;
    const draft = (page, value) =>
      page.locator("#current-draft").filter({ hasText: value }).waitFor();
    const note = (page, value) =>
      page.getByRole("listitem").filter({ hasText: value }).waitFor();
    const keep = async (page, value) => {
      await page.getByRole("textbox", { name: "Draft" }).fill(value);
      await draft(page, value);
    };
    const send = (page) =>
      page.getByRole("button", { name: "Send saved draft" }).click();
    for (const page of [first, second, owner]) {
      await page.goto(route);
      assert.equal(page.url(), route);
      await draft(page, "No draft");
      await page.locator('#connection[data-transport="scoped"]').waitFor();
    }

    const editor = first.getByRole("textbox", { name: "Draft" });
    await editor.dispatchEvent("compositionstart");
    let draftWrites = 0;
    first.on("request", (request) => {
      if (
        request.url().endsWith("/api/event") &&
        request.postDataJSON()?.action === "keepDraft"
      ) draftWrites++;
    });
    await editor.fill("Earlier saved edit");
    await draft(second, "No draft");
    await editor.dispatchEvent("compositionend");
    await draft(first, "Earlier saved edit");
    assert.equal(draftWrites, 1);
    await draft(second, "Earlier saved edit");
    await draft(owner, "No draft");
    const seen = Promise.withResolvers();
    const resume = Promise.withResolvers();
    const intercept = async (route) => {
      seen.resolve(route.request().postDataJSON());
      await resume.promise;
      await route.continue();
    };
    await first.route("**/api/event", intercept, { times: 1 });
    await send(first);
    const stale = await seen.promise;
    assert.equal(stale.instance, instance);
    assert.equal(stale.args.value, "Earlier saved edit");
    assert.match(stale.args.revision, /^cfrow1:[a-f0-9]{64}$/);
    await keep(second, "Newer saved edit");
    resume.resolve();
    await note(owner, "Earlier saved edit");
    await draft(first, "Newer saved edit");
    await draft(second, "Newer saved edit");
    await draft(owner, "No draft");

    await send(second);
    await note(owner, "Newer saved edit");
    await draft(first, "No draft");
    await draft(second, "No draft");

    await keep(first, "Refuse this edit");
    await send(first);
    await first.getByText("Event precondition failed").waitFor();
    await draft(first, "Refuse this edit");
    await draft(second, "Refuse this edit");
    await draft(owner, "No draft");
    await first.reload();
    await draft(first, "Refuse this edit");
  } finally {
    await browser.close();
  }
}

check(...process.argv.slice(2)).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
