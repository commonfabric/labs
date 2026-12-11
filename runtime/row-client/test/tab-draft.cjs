const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await browser.newContext();
    const first = await context.newPage();
    const second = await context.newPage();
    const route = new URL("/default/tab-draft", origin).href;
    const heading = (page) =>
      page.getByRole("heading", { name: "Tab draft", level: 2 });
    const toggle = (page) =>
      page.getByRole("button", { name: "Toggle preview" });
    const preview = (page) => page.locator("#draft-preview");
    const wasmRequests = [];
    context.on("request", (request) => {
      if (new URL(request.url()).pathname.endsWith("/core.wasm")) {
        wasmRequests.push(request);
      }
    });
    await first.goto(route);
    await heading(first).waitFor();
    assert.equal(first.url(), route);
    const firstActor = await first.evaluate(async () =>
      (await (await fetch("./api/session")).json()).actor.id
    );
    await second.goto(route);
    await heading(second).waitFor();
    assert.equal(second.url(), route);
    const secondActor = await second.evaluate(async () =>
      (await (await fetch("./api/session")).json()).actor.id
    );
    assert.equal(firstActor, secondActor);
    assert.equal(wasmRequests.length, 0);

    const requests = [];
    const track = (request) =>
      requests.push({
        method: request.method(),
        path: new URL(request.url()).pathname,
        body: request.postData(),
      });
    context.on("request", track);
    await first.getByRole("textbox", { name: "Draft" }).fill("First tab only");
    await first.getByRole("button", { name: "Keep draft" }).click();
    await toggle(first).click();
    await preview(first).filter({ hasText: "First tab only" }).waitFor();
    await second.getByText("Preview closed").waitFor();
    await toggle(second).click();
    await preview(second).filter({ hasText: "Empty draft" }).waitFor();
    await second.getByRole("textbox", { name: "Draft" }).fill(
      "Second tab only",
    );
    await second.getByRole("button", { name: "Keep draft" }).click();
    await preview(second).filter({ hasText: "Second tab only" }).waitFor();
    await preview(first).filter({ hasText: "First tab only" }).waitFor();
    assert.ok(wasmRequests.length > 0);
    assert.deepEqual(requests.filter(({ method }) => method !== "GET"), []);
    assert(requests.every(({ body }) => body === null));
    context.off("request", track);

    await first.reload();
    await heading(first).waitFor();
    await toggle(first).click();
    await preview(first).filter({ hasText: "Empty draft" }).waitFor();
    await preview(second).filter({ hasText: "Second tab only" }).waitFor();
    await first.locator('#content[data-view-source="session"]').waitFor();
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
