const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, reader } = JSON.parse(fs.readFileSync(0, "utf8"));

async function select(form, name) {
  await form.getByRole("textbox").fill(name);
  await form.getByLabel("Attach files").setInputFiles({
    name: name + ".bin",
    mimeType: "application/octet-stream",
    buffer: Buffer.from(name),
  });
  await form.getByRole("button", { name: "Remove " + name + ".bin" }).waitFor();
}

async function save(page, form) {
  const response = page.waitForResponse((reply) =>
    reply.url().endsWith("/api/chat-compose") &&
    reply.request().method() === "POST"
  );
  await form.locator('[type="submit"]').click();
  assert.equal((await response).status(), 200);
  await form.getByRole("button", { name: /^Remove / }).waitFor({
    state: "detached",
  });
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    await page.goto(origin + "/?plan=authored-specimens");
    const bench = page.getByRole("form", { name: "Bench" });
    const field = page.getByRole("form", { name: "Field" });
    await select(bench, "Bench");
    await select(field, "Field");
    await save(page, field);
    await bench.getByRole("button", { name: "Remove Bench.bin" }).waitFor();
    await save(page, bench);
    await page.goto(origin + "/?plan=generated-specimens");
    const record = page.getByRole("form", { name: "Record", exact: true });
    await select(record, "Record");
    assert.equal(await page.getByLabel("Attach files").count(), 1);
    // Lose the HTTP response after the server has committed the bundle.
    const bodies = [];
    let acceptedReceipt;
    await page.route("**/api/chat-compose", async (route) => {
      bodies.push(route.request().postDataBuffer());
      if (bodies.length === 2) return route.continue();
      const reply = await route.fetch();
      assert.equal(reply.status(), 200);
      acceptedReceipt = await reply.json();
      await route.abort("connectionfailed");
    }, { times: 2 });
    await record.locator('[type="submit"]').click();
    const retried = page.waitForResponse((reply) =>
      reply.url().endsWith("/api/chat-compose")
    );
    await page.locator("#notice-retry").click();
    const replay = await retried;
    assert.deepEqual(await replay.json(), acceptedReceipt);
    assert(bodies[0]?.length);
    assert.deepEqual(bodies[1], bodies[0]);
    await record.getByRole("button", { name: "Remove Record.bin" }).waitFor({
      state: "detached",
    });
    const readerPage = await browser.newPage();
    const [name, value] = reader.split("=");
    await readerPage.context().addCookies([{ name, value, url: origin }]);
    await readerPage.goto(origin + "/?plan=authored-specimens");
    await readerPage.locator('#content[data-view-source="authoritative"]')
      .waitFor({ state: "attached" });
    assert.equal(
      await readerPage.locator('input[type="file"]:visible').count(),
      0,
    );
    console.log(
      "Independent authored and generated forms submitted their own checked attachments",
    );
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
