const assert = require("node:assert/strict");
const { createInterface } = require("node:readline");
const { chromium } = require("playwright");

async function pageFor(
  browser,
  origin,
  cookie,
  slug = "product-idea",
  heading = "GenerateObject Error Handling Test",
) {
  const context = await browser.newContext();
  const separator = cookie.indexOf("=");
  await context.addCookies([{
    url: origin,
    name: cookie.slice(0, separator),
    value: cookie.slice(separator + 1),
  }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(origin + "/default/" + slug);
  await page.getByRole("heading", {
    name: heading,
    level: 2,
  })
    .waitFor();
  return page;
}

function send(kind, fields = {}) {
  console.log(JSON.stringify({ kind, ...fields }));
}

async function run(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const controls = createInterface({ input: process.stdin })
    [Symbol.asyncIterator]();
  try {
    const cookies = JSON.parse((await controls.next()).value);
    const writer = await pageFor(browser, origin, cookies.writer);
    const outsider = await pageFor(browser, origin, cookies.outsider);
    const prompt = writer.getByRole("textbox", { name: "Product idea prompt" });
    const result = writer.getByRole("status", { name: "Product idea result" });
    const submit = writer.getByRole("button", { name: "Generate" });
    assert.equal(await prompt.inputValue(), "a self-watering plant pot");
    send("ready");
    for (let next; !(next = await controls.next()).done;) {
      const { prompt: value, availability } = JSON.parse(next.value);
      if (availability) {
        const probe = await pageFor(
          browser,
          origin,
          cookies.writer,
          "availability",
          "Availability fixture",
        );
        const [response] = await Promise.all([
          probe.waitForResponse((reply) =>
            new URL(reply.url()).pathname.endsWith("/api/event")
          ),
          probe.getByRole("button", { name: "Check" }).click(),
        ]);
        assert.equal(response.status(), 200);
        send("availability-admitted", {
          receipt: await response.json(),
          event: response.request().postDataJSON(),
        });
        await probe.getByRole("status", { name: "Availability result" })
          .getByText("Available at 0.4", { exact: true }).waitFor();
        send("availability-visible");
        continue;
      }
      const success = value === "a self-watering plant pot";
      await prompt.fill(value);
      await result.evaluate((node) => {
        globalThis.resultMarks?.observer.disconnect();
        const marks = {};
        const observer = new MutationObserver(() => {
          const message = node.textContent;
          if (message.includes("Generating...")) {
            marks.pending ??= performance.now();
          }
          if (message.includes("AquaPot") || message.includes("Error:")) {
            marks.result ??= performance.now();
          }
        });
        observer.observe(node, {
          subtree: true,
          childList: true,
          characterData: true,
        });
        globalThis.resultMarks = { marks, observer };
        document.addEventListener("submit", () => {
          marks.submitted = performance.now();
        }, { capture: true, once: true });
      });
      const [response] = await Promise.all([
        writer.waitForResponse((reply) =>
          new URL(reply.url()).pathname.endsWith("/api/event")
        ),
        submit.click(),
      ]);
      assert.equal(response.status(), 200);
      const receipt = await response.json();
      await result.getByText("Generating...", { exact: true }).waitFor();
      assert.equal(
        await result.getByText("AquaPot", { exact: true }).count(),
        0,
      );
      send("pending", { receipt, event: response.request().postDataJSON() });
      if (success) {
        await result.getByRole("heading", { name: "AquaPot" }).waitFor();
        await result.getByText("waters the plant from a hidden reservoir", {
          exact: false,
        }).waitFor();
        await result.getByText("Price: $25", { exact: true }).waitFor();
        await result.getByText("result: present", { exact: true }).waitFor();
        assert.equal(
          await result.getByText("Error:", { exact: false }).count(),
          0,
        );
      } else {
        await result.getByText("Error: The model is unavailable.", {
          exact: true,
        }).waitFor();
        assert.equal(
          await result.getByText("AquaPot", { exact: true }).count(),
          0,
        );
        assert.equal(
          await result.getByText("Do not display", { exact: true }).count(),
          0,
        );
        await result.getByText("result: null", { exact: true }).waitFor();
      }
      await result.getByText("pending: false", { exact: true }).waitFor();
      assert.equal(
        await result.getByText("Generating...", { exact: true }).count(),
        0,
      );
      assert.equal(await prompt.inputValue(), value);
      assert.equal(
        await outsider.getByText("AquaPot", { exact: true }).count(),
        0,
      );
      const { submitted, pending, result: displayed } = await writer.evaluate(
        () => globalThis.resultMarks.marks,
      );
      assert.ok(displayed >= pending && pending >= submitted, {
        submitted,
        pending,
        displayed,
      });
      send("visible", {
        pendingMs: pending - submitted,
        resultMs: displayed - submitted,
      });
    }
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
