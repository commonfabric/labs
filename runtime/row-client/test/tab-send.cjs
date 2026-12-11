const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const refused = "Refuse the draft with the disposable suffix 8301";
const accepted = "First accepted message";
const retried = "Accepted before the transport broke";

async function check(origin, slug) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const context = await browser.newContext();
    const first = await context.newPage();
    const second = await context.newPage();
    const route = new URL("/default/" + slug, origin).href;
    const wasm = [];
    context.on("request", (request) => {
      if (new URL(request.url()).pathname.endsWith("/core.wasm")) {
        wasm.push(request.url());
      }
    });
    const draft = (page, text) =>
      page.locator("#kept-draft").filter({ hasText: text }).waitFor();
    const sent = (page, text) =>
      page.getByRole("listitem").filter({ hasText: text });
    const go = (page) =>
      page.getByRole("button", { name: "Send draft" }).click();
    const keep = async (page, text) => {
      await page.getByRole("textbox", { name: "Draft" }).fill(text);
      await page.getByRole("button", { name: "Keep draft" }).click();
      await draft(page, text);
    };
    await first.goto(route);
    await draft(first, "No draft");
    const actorId = (page) =>
      page.evaluate(async () =>
        (await (await fetch("./api/session")).json()).actor.id
      );
    const firstActor = await actorId(first);
    await second.goto(route);
    await draft(second, "No draft");
    assert.equal(await actorId(second), firstActor);
    for (const page of [first, second]) {
      await page.locator('#connection[data-transport="scoped"]').waitFor();
    }
    assert.deepEqual(wasm, []);
    await keep(second, "Unsubmitted peer draft");
    assert(wasm.length > 0);

    const requests = [];
    const measurements = [];
    let blocked;
    let responseHeld;
    let loss = false;
    await first.route("**/api/event", async (route) => {
      const request = route.request();
      const event = request.postDataJSON();
      requests.push(event);
      if (blocked) {
        const { received, continueWhenReady } = blocked;
        blocked = undefined;
        received(event);
        await continueWhenReady;
      }
      const response = await route.fetch();
      responseHeld?.(response.status());
      if (loss) {
        loss = false;
        await route.abort();
      } else {
        await route.fulfill({ response });
      }
    });
    for (const [text, status] of [[refused, 422], [accepted, 200]]) {
      await keep(first, text);
      const start = performance.now();
      const { promise: packet, resolve: received } = Promise.withResolvers();
      const { promise: continueWhenReady, resolve: resume } = Promise
        .withResolvers();
      const { promise: serverStatus, resolve } = Promise.withResolvers();
      blocked = { received, continueWhenReady };
      responseHeld = resolve;
      await go(first);
      const event = await packet;
      assert.deepEqual(event.args, { $session: text });
      await draft(first, "No draft");
      const clearedMs = performance.now() - start;
      await draft(second, "Unsubmitted peer draft");
      assert.equal(await sent(second, text).count(), 0);
      if (status === 422) {
        const background = await second.evaluate(async (workload) => {
          const response = await fetch("./api/event", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
              id: crypto.randomUUID(),
              workload,
              action: "sendDraft",
              args: { $session: "Concurrent authorized message" },
            }),
          });
          return response.status;
        }, slug);
        assert.equal(background, 200);
        await sent(first, "Concurrent authorized message").waitFor();
        await draft(first, "No draft");
      }
      await new Promise((resolve) => setTimeout(resolve, 125));
      resume();
      assert.equal(await serverStatus, status);
      if (status === 422) {
        await draft(first, text);
        assert.equal(await sent(second, text).count(), 0);
      } else {
        await sent(second, text).waitFor();
        await draft(first, "No draft");
      }
      measurements.push({
        status,
        clearedMs: Math.round(clearedMs),
        visibleOutcomeMs: Math.round(performance.now() - start),
        eventBytes: Buffer.byteLength(JSON.stringify(event)),
      });
    }
    responseHeld = undefined;
    await keep(first, retried);
    loss = true;
    await go(first);
    await first.locator("#notice-retry").waitFor();
    await draft(first, "No draft");
    await sent(second, retried).waitFor();
    await first.locator("#notice-retry").click();
    await first.getByText("Saved", { exact: true }).waitFor();
    assert.equal(requests.length, 4);
    assert.deepEqual(requests[2], requests[3]);
    assert.equal(await sent(second, retried).count(), 1);
    await draft(second, "Unsubmitted peer draft");
    await first.reload();
    await draft(first, "No draft");
    await sent(first, retried).waitFor();
    console.log(JSON.stringify({ slug, measurements }));
  } finally {
    await browser.close();
  }
}

check(process.argv[2], process.argv[3]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
