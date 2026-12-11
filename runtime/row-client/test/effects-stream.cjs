const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function run(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await browser.newContext();
    const outsiderContext = await browser.newContext();
    const writer = await context.newPage();
    const outsider = await outsiderContext.newPage();
    for (const page of [writer, outsider]) {
      page.setDefaultTimeout(8000);
      await page.goto(origin + "?plan=loopback-effect");
      await page.locator('#content[data-template="authored"]').waitFor();
    }

    const output = writer.getByRole("status", { name: "Loopback response" });
    const send = async (text) => {
      await writer.getByLabel("Message").fill(text);
      const [response] = await Promise.all([
        writer.waitForResponse((response) =>
          new URL(response.url()).pathname.endsWith("/api/event")
        ),
        writer.getByRole("button", { name: "Send" }).click(),
      ]);
      assert.equal(response.status(), 200);
      return (await response.json()).effectId;
    };

    const id = await send("authored stream");
    await output.getByText("<b>literal</b>", { exact: true }).waitFor();
    assert.equal(await output.locator("b").count(), 0);
    const denied = await outsider.evaluate(async (id) => {
      const answer = await fetch(
        "api/effects/" + encodeURIComponent(id) + "/stream",
      );
      return { status: answer.status, body: await answer.text() };
    }, id);
    assert.equal(denied.status, 404);
    assert.ok(!denied.body.includes("literal"));
    assert.equal(
      await outsider.getByRole("status", { name: "Loopback response" })
        .textContent(),
      "",
    );
    console.log("received markup");
    await output.getByText("<b>literal</b> settled", { exact: true }).waitFor();
    assert.equal(await output.locator("b").count(), 0);

    const actor = await writer.evaluate(async () =>
      (await (await fetch("api/session")).json()).actor.id
    );
    await send("authored revoke");
    await output.getByText("first", { exact: true }).waitFor();
    await output.evaluate((node) => {
      globalThis.effectTextAfterRevocation = [];
      new MutationObserver(() => {
        globalThis.effectTextAfterRevocation.push(node.textContent);
      }).observe(node, { subtree: true, characterData: true, childList: true });
    });
    console.log(JSON.stringify({ actor }));
    await writer.waitForFunction(() =>
      globalThis.effectTextAfterRevocation.includes("")
    );
    assert.deepEqual(
      await writer.evaluate(() => globalThis.effectTextAfterRevocation),
      [""],
    );
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
