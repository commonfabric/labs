const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { forwarding } = require("./delay-relay.cjs");

const { origin, delayed, cookie, actor, messages } = JSON.parse(
  fs.readFileSync(0),
);

async function measure(browser) {
  const context = await browser.newContext();
  try {
    const [name, value] = cookie.split("=");
    await context.addCookies([{
      name,
      value,
      domain: new URL(origin).hostname,
      path: "/spaces/trial/",
      httpOnly: true,
      sameSite: "Strict",
    }]);
    const page = await context.newPage();
    // Establish the socket without fetching the shell or touching the space.
    const warm = await page.goto(origin + "spaces/trial/api/protocol");
    assert.equal(warm.status(), 200);
    await page.addInitScript(() => {
      globalThis.roomInput = new Promise((resolve) => {
        document.addEventListener("input", (event) => {
          if (
            event.isTrusted && event.target.matches('textarea[name="text"]')
          ) {
            resolve(performance.now());
          }
        }, true);
      });
      globalThis.roomReady = new Promise((resolve) => {
        const observer = new MutationObserver(() => {
          const field = document.querySelector(
            '#content[data-view-source="authoritative"] textarea[name="text"]:enabled',
          );
          if (!field) return;
          observer.disconnect();
          field.focus();
          resolve(performance.now());
        });
        observer.observe(document, {
          childList: true,
          attributes: true,
          subtree: true,
        });
      });
    });
    const firstResponse = page.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/first")
    );
    await page.goto(origin + "trial/fabrichat", { waitUntil: "commit" });
    const ready = await page.evaluate(() => globalThis.roomReady);
    await page.keyboard.insertText("Test draft");
    const input = await page.evaluate(() => globalThis.roomInput);
    const frame = await (await firstResponse).json();
    assert.equal(frame.actor.id, actor);
    const composer = page.locator('textarea[name="text"]');
    assert.equal(await composer.inputValue(), "Test draft");
    await page.getByText("Message " + messages, { exact: true }).waitFor();
    const requests = await page.evaluate(
      (end) =>
        performance.getEntriesByType("resource")
          .filter(({ startTime, responseEnd }) =>
            startTime < end && responseEnd > 0
          )
          .map(({ name, startTime, responseEnd, encodedBodySize }) => ({
            path: new URL(name).pathname,
            startTime,
            responseEnd,
            encodedBodySize,
          })),
      input,
    );
    return { messages, readyMs: ready, inputMs: input, requests };
  } finally {
    await context.close();
  }
}

(async () => {
  const { proxy } = forwarding(new URL(origin), new URL(delayed));
  await new Promise((resolve) => proxy.listen(0, "127.0.0.1", resolve));
  try {
    const browser = await chromium.launch({
      proxy: {
        server: "http://127.0.0.1:" + proxy.address().port,
        bypass: "<-loopback>",
      },
      args: ["--use-mock-keychain", "--password-store=basic"],
    });
    try {
      console.log(JSON.stringify(await measure(browser)));
    } finally {
      await browser.close();
    }
  } finally {
    proxy.closeAllConnections();
    await new Promise((resolve) => proxy.close(resolve));
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
