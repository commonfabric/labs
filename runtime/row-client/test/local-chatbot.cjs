const assert = require("node:assert/strict");
const { createInterface } = require("node:readline");
const { chromium } = require("playwright");

function report(kind, detail = {}) {
  console.log(JSON.stringify({ kind, ...detail }));
}

async function pageFor(browser, origin, cookie) {
  const context = await browser.newContext();
  const separator = cookie.indexOf("=");
  await context.addCookies([{
    url: origin,
    name: cookie.slice(0, separator),
    value: cookie.slice(separator + 1),
  }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(origin + "/default/local-chatbot");
  await page.getByRole("heading", { name: "Untitled Chat", level: 1 })
    .waitFor();
  await page.getByRole("heading", { name: "Untitled Chat", level: 2 })
    .waitFor();
  await page.getByRole("button", { name: "Clear" }).waitFor();
  return page;
}

async function run(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const controls = createInterface({ input: process.stdin })
    [Symbol.asyncIterator]();
  try {
    const { writer, outsider } = JSON.parse((await controls.next()).value);
    const page = await pageFor(browser, origin, writer);
    const mirror = await pageFor(browser, origin, writer);
    const independent = await pageFor(browser, origin, outsider);
    const dialog = page.getByRole("region", { name: "Dialog" });
    const messages = dialog.getByRole("list", { name: "Messages" });
    const status = dialog.getByRole("status");
    const input = page.getByRole("textbox", {
      name: "Ask the local test assistant",
    });
    const send = page.getByRole("button", { name: "Send" });
    const clear = dialog.getByRole("button", { name: "Clear" });
    const stop = dialog.getByRole("button", { name: "Stop" });
    const assistant = dialog.locator('[data-speaker="assistant"]');
    const user = dialog.locator('[data-speaker="user"]');
    const observerMessages = independent.getByRole("list", {
      name: "Messages",
    });
    const mirrorMessages = mirror.getByRole("list", { name: "Messages" });
    const assertEmpty = async () => {
      for (const list of [messages, mirrorMessages]) {
        await list.getByRole("listitem").first().waitFor({ state: "detached" });
      }
      assert.equal(await status.textContent(), "Ready");
    };
    report("ready");
    for (let step; !(step = await controls.next()).done;) {
      const { name, prompt, reopen, stopText } = JSON.parse(step.value);
      if (reopen) {
        for (const list of [messages, mirrorMessages]) {
          await list.getByText("After Clear", { exact: false }).waitFor();
          await list.getByText("Still here after restart", { exact: false })
            .waitFor();
          assert.equal(await list.getByRole("listitem").count(), 2);
        }
        assert.equal(await observerMessages.getByRole("listitem").count(), 0);
        report("reopened");
        continue;
      }
      if (name === "error") {
        await input.fill("Summarize ");
        await input.press("End");
        await page.keyboard.insertText("the pasted words");
        assert.equal(await input.inputValue(), prompt);
      } else {
        await input.fill(prompt);
      }
      await messages.evaluate((node) => {
        globalThis.timing?.observer.disconnect();
        const marks = {};
        const observer = new MutationObserver(() => {
          if (node.textContent.includes("<b>literal</b>")) {
            marks.chunk ??= performance.now();
          }
          if (
            node.textContent.includes("<b>literal</b> result") ||
            node.textContent.includes("The assistant is unavailable.")
          ) {
            marks.terminal ??= performance.now();
          }
        });
        observer.observe(node, {
          subtree: true,
          childList: true,
          characterData: true,
        });
        globalThis.timing = { observer, marks };
        document.addEventListener("submit", () => {
          marks.submit = performance.now();
        }, { capture: true, once: true });
      });
      const [response] = await Promise.all([
        page.waitForResponse((reply) =>
          new URL(reply.url()).pathname.endsWith("/api/event")
        ),
        send.click(),
      ]);
      assert.equal(response.status(), 200);
      const receipt = await response.json();
      await status.getByText("Generating...", { exact: true }).waitFor();
      await user.getByText(prompt, { exact: false }).waitFor();
      report("pending", { receipt, event: response.request().postDataJSON() });
      if (name === "error") {
        await assistant.getByText("The assistant is unavailable.", {
          exact: false,
        }).waitFor();
        await status.getByText("Ready", { exact: true }).waitFor();
        assert.equal(await messages.getByRole("listitem").count(), 2);
        const elapsedMs = await page.evaluate(() => {
          const { submit, terminal } = globalThis.timing.marks;
          return terminal - submit;
        });
        assert.ok(Number.isFinite(elapsedMs));
        await mirrorMessages.getByText("The assistant is unavailable.", {
          exact: false,
        }).waitFor();
        assert.deepEqual(JSON.parse((await controls.next()).value), {
          settled: true,
        });
        await clear.click();
        await assertEmpty();
        report("verified", { elapsedMs });
      } else if (name === "stream") {
        await assistant.getByText("<b>literal</b>", { exact: false }).waitFor();
        assert.equal(await assistant.locator("b").count(), 0);
        const elapsedMs = await page.evaluate(() => {
          const { submit, chunk } = globalThis.timing.marks;
          return chunk - submit;
        });
        assert.ok(Number.isFinite(elapsedMs));
        report("chunk", { elapsedMs });
        await assistant.getByText("<b>literal</b> result", { exact: false })
          .waitFor();
        await status.getByText("Ready", { exact: true }).waitFor();
        await mirrorMessages.getByText("<b>literal</b> result", {
          exact: false,
        }).waitFor();
        assert.deepEqual(JSON.parse((await controls.next()).value), {
          settled: true,
        });
        report("verified");
      } else if (name === "stop") {
        assert.deepEqual(JSON.parse((await controls.next()).value), {
          allowStop: true,
        });
        const [response] = await Promise.all([
          page.waitForResponse((reply) =>
            new URL(reply.url()).pathname.endsWith("/api/dialog/stop")
          ),
          stop.click(),
        ]);
        assert.equal(response.status(), 200);
        report("stopped", { status: response.status() });
        assert.deepEqual(JSON.parse((await controls.next()).value), {
          settled: true,
        });
        const text = stopText ?? "Stopped waiting for the reply.";
        await assistant.getByText(text, { exact: false }).waitFor();
        await mirrorMessages.getByText(text, { exact: false }).waitFor();
        await status.getByText("Ready", { exact: true }).waitFor();
        assert.equal(await stop.count(), 0);
        report("verified");
      } else {
        await mirrorMessages.getByText(prompt, { exact: false }).waitFor();
        let releaseStop;
        const holdStop = new Promise((resolve) => releaseStop = resolve);
        let stopStarted;
        const started = new Promise((resolve) => stopStarted = resolve);
        await page.route("**/api/dialog/stop", async (route) => {
          stopStarted();
          await holdStop;
          await route.continue();
        });
        const staleStop = page.waitForResponse((reply) =>
          new URL(reply.url()).pathname.endsWith("/api/dialog/stop")
        );
        await stop.click();
        await started;
        const [cleared] = await Promise.all([
          mirror.waitForResponse((reply) =>
            new URL(reply.url()).pathname.endsWith("/api/event")
          ),
          mirror.getByRole("button", { name: "Clear" }).click(),
        ]);
        assert.equal(cleared.status(), 200);
        await assertEmpty();
        report("cleared", {
          receipt: await cleared.json(),
          event: cleared.request().postDataJSON(),
        });
        assert.deepEqual(JSON.parse((await controls.next()).value), {
          resumeStop: true,
        });
        releaseStop();
        report("stale-stop", { status: (await staleStop).status() });
        await page.unroute("**/api/dialog/stop");
        assert.deepEqual(JSON.parse((await controls.next()).value), {
          settled: true,
        });
        await page.evaluate(() => new Promise(requestAnimationFrame));
        await assertEmpty();
        report("verified");
      }
      assert.equal(await observerMessages.getByRole("listitem").count(), 0);
    }
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
