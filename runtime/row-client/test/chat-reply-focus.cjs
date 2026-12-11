const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, cookie, readerCookie, cases } = JSON.parse(fs.readFileSync(0));

async function visibleFocus(target) {
  const state = await target.evaluate((element) => {
    const bounds = element.getBoundingClientRect();
    return {
      focused: element === document.activeElement,
      visible: bounds.top >= 0 && bounds.bottom <= innerHeight,
      y: bounds.top,
    };
  });
  assert.ok(state.focused && state.visible, JSON.stringify(state));
}

async function checkRoom(browser, test, reader = false) {
  const context = await browser.newContext({
    viewport: { width: 390, height: 800 },
  });
  try {
    const [name, value] = (reader ? readerCookie : cookie).split("=");
    await context.addCookies([{
      name,
      value,
      domain: new URL(origin).hostname,
      path: "/spaces/trial/",
      sameSite: "Strict",
      httpOnly: true,
    }]);
    const page = await context.newPage();
    await page.goto(origin + test.path);
    await page.locator('#content[data-view-source="authoritative"]').waitFor();
    const opener = page.locator("article.chat-message")
      .filter({ has: page.getByText(test.root, { exact: true }) })
      .locator("button.chat-reply-link");
    await opener.click();
    const thread = page.getByRole("region", { name: "Message thread" });
    const heading = thread.getByRole("heading", { name: "Thread" });
    await heading.waitFor();
    if (reader) {
      await visibleFocus(heading);
      await thread.getByRole("button", { name: "Close thread" }).click();
      await thread.waitFor({ state: "detached" });
      assert.equal(
        await opener.evaluate((control) => control === document.activeElement),
        true,
      );
      return;
    }

    const reply = thread.getByLabel("Your reply");
    await visibleFocus(reply);
    await reply.fill(test.reply);
    await thread.getByRole("button", { name: "Close thread" }).click();
    await thread.waitFor({ state: "detached" });
    assert.equal(
      await opener.evaluate((control) => control === document.activeElement),
      true,
    );
    await opener.press("Enter");
    await visibleFocus(reply);
    assert.equal(await reply.inputValue(), test.reply);

    const receipt = page.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/event") &&
      response.request().postDataJSON()?.action === "postReply"
    );
    await thread.getByRole("button", { name: "Send reply" }).click();
    const result = await receipt;
    assert.equal(result.status(), 200);
    const request = result.request().postDataJSON();
    assert.equal(request.instance ?? null, test.instance);
    assert.equal(request.args.rootId, test.rootId);
    assert.equal(request.args.text, test.reply);
    await thread.getByText(test.reply, { exact: true }).waitFor();
    await thread.getByRole("button", { name: "Close thread" }).click();
    await thread.waitFor({ state: "detached" });
    await opener.click();
    await heading.waitFor();
    await visibleFocus(heading);
  } finally {
    await context.close();
  }
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    for (const test of cases) {
      await checkRoom(browser, test, true);
      await checkRoom(browser, test);
    }
  } finally {
    await browser.close();
  }
  console.log(
    "Trusted Reply focused the visible thread and sent in General and shared rooms",
  );
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
