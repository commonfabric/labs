const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await browser.newContext();
    await context.addInitScript(() => {
      const Worker = globalThis.Worker;
      globalThis.tabTransfers = [];
      globalThis.Worker = class extends Worker {
        postMessage(message, ...rest) {
          if (message.kind === "session") {
            globalThis.tabTransfers.push({
              plan: Boolean(message.plan),
              inputs: Object.keys(message.inputs ?? {}),
            });
          }
          super.postMessage(message, ...rest);
        }
      };
    });
    const first = await context.newPage();
    const second = await context.newPage();
    const route = new URL("/default/tab-board", origin).href;
    const wasm = [];
    context.on("request", (request) => {
      if (new URL(request.url()).pathname.endsWith("/core.wasm")) {
        wasm.push(request.url());
      }
    });
    const title = (page, name) =>
      page.getByRole("listitem").filter({ hasText: name });
    const group = (page, name) =>
      page.getByText("Showing " + name, { exact: true });
    const choose = (page, name) =>
      page.getByRole("button", { name: "Show " + name }).click();
    const identifier = (page) =>
      page.evaluate(async () =>
        (await (await fetch("./api/session")).json()).actor.id
      );
    await first.goto(route);
    await title(first, "Northern seed").waitFor();
    const firstActor = await identifier(first);
    await second.goto(route);
    await title(second, "Northern seed").waitFor();
    assert.equal(await identifier(second), firstActor);
    for (const page of [first, second]) {
      await page.locator('#connection[data-transport="scoped"]').waitFor();
    }
    assert.deepEqual(wasm, []);

    const writes = [];
    context.on("request", (request) => {
      if (request.method() !== "GET") writes.push(request.postDataJSON());
    });
    await choose(first, "South");
    await title(first, "Southern seed").waitFor();
    assert(wasm.length > 0);
    await group(second, "North").waitFor();
    await title(second, "Southern seed").waitFor({ state: "detached" });
    assert.deepEqual(writes, []);
    await choose(first, "North");
    await title(first, "Northern seed").waitFor();
    await choose(first, "South");
    await title(first, "Southern seed").waitFor();
    assert.deepEqual(await first.evaluate(() => globalThis.tabTransfers), [
      { plan: true, inputs: ["records"] },
      { plan: false, inputs: [] },
      { plan: false, inputs: [] },
    ]);

    await second.getByRole("textbox", { name: "Record title" }).fill(
      "New on both tabs",
    );
    await second.getByRole("textbox", { name: "Group" }).fill("South");
    await second.getByRole("button", { name: "File record" }).click();
    await title(first, "New on both tabs").waitFor();
    assert.deepEqual(
      await first.evaluate(() => globalThis.tabTransfers.at(-1)),
      {
        plan: true,
        inputs: ["records"],
      },
    );
    await group(second, "North").waitFor();
    await title(second, "New on both tabs").waitFor({ state: "detached" });
    await choose(second, "South");
    await title(second, "New on both tabs").waitFor();
    assert.equal(writes.length, 1);
    assert.equal(writes[0].action, "file");
    assert.deepEqual(writes[0].args, {
      title: "New on both tabs",
      group: "South",
    });

    await first.reload();
    await group(first, "North").waitFor();
    await title(first, "Northern seed").waitFor();
    await title(second, "New on both tabs").waitFor();

    const observer = await browser.newPage();
    const observerWrites = [];
    observer.on("request", (request) => {
      if (request.method() !== "GET") observerWrites.push(request.url());
    });
    await observer.goto(origin + "?role=reader#tab-board");
    await title(observer, "Northern seed").waitFor();
    assert.equal(
      await observer.getByRole("button", { name: "File record" }).count(),
      0,
    );
    await choose(observer, "South");
    await title(observer, "New on both tabs").waitFor();
    assert.deepEqual(observerWrites, []);
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
