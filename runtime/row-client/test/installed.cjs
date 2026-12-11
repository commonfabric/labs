const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const origin = process.argv[2];
const patternTitle =
  process.argv.slice(3).find((arg) => !arg.startsWith("--")) ??
    "Checklist";
const authored = !process.argv.includes("--generic");
if (!origin) {
  throw new Error(
    "Pass the URL of a disposable server with Checklist installed.",
  );
}

const launch = () =>
  chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
const source = (page) =>
  page.locator('#content[data-view-source="authoritative"]').waitFor();
const feed = (page) =>
  page.locator('#connection[data-transport="scoped"]').waitFor();
const view = (page) => page.getByRole("region", { name: "Pattern view" });
const action = (page, name) => page.getByRole("form", { name, exact: true });

async function checkAuthored(writer, reader) {
  const evaluations = async () =>
    Number(
      await writer.locator("#content").getAttribute("data-wasm-evaluations"),
    );
  const before = await evaluations();
  const title = "Check the compiled template";
  const component = writer.locator("cf-input[name=title]");
  await writer.waitForFunction(() =>
    document.querySelector("cf-input[name=title]")?.textHandle
  );
  await component.evaluate((element) => {
    globalThis.checklistInput = element;
    globalThis.enterGestures = 0;
    element.addEventListener("cf-submit", () => globalThis.enterGestures++);
    const original = element.textHandle;
    element.textHandle = {
      read: original.read,
      write: original.write,
      reset: original.reset,
      subscribe(listener) {
        globalThis.notifyChecklist = () => listener();
        return original.subscribe(listener);
      },
    };
  });
  await writer.waitForFunction(() => globalThis.notifyChecklist);
  const item = component.locator("input");
  const submissions = [];
  writer.on("request", (request) => {
    if (
      request.method() === "POST" &&
      new URL(request.url()).pathname.endsWith("/api/event")
    ) submissions.push(request.postDataJSON().action);
  });
  await item.evaluate((input) => {
    const event = { bubbles: true, composed: true };
    input.dispatchEvent(new CompositionEvent("compositionstart", event));
    input.value = "partial IME composition";
    input.dispatchEvent(
      new KeyboardEvent("keydown", {
        ...event,
        key: "Enter",
        isComposing: true,
      }),
    );
    globalThis.checklistInput.closest("form").requestSubmit();
    globalThis.checklistInput.closest("form").reset();
  });
  assert.equal(await item.inputValue(), "partial IME composition");
  assert.deepEqual(submissions, []);
  await item.evaluate((input) =>
    input.dispatchEvent(
      new CompositionEvent("compositionend", {
        bubbles: true,
        composed: true,
      }),
    )
  );
  assert.equal(await item.inputValue(), "");
  await item.evaluate((input) => {
    input.value = "Before composition";
    input.dispatchEvent(new InputEvent("input", { bubbles: true }));
    if (globalThis.checklistInput.textHandle.read() === input.value) {
      throw new Error("Expected a local write still in debounce");
    }
    globalThis.notifyChecklist();
  });
  await writer.waitForFunction(() =>
    globalThis.checklistInput.textHandle.read() === "Before composition"
  );
  await item.evaluate((input) => {
    const event = { bubbles: true, composed: true };
    input.dispatchEvent(new CompositionEvent("compositionstart", event));
    input.value = "Partial input";
    globalThis.notifyChecklist();
    input.dispatchEvent(
      new KeyboardEvent("keydown", { ...event, key: "Enter" }),
    );
    const form = globalThis.checklistInput.closest("form");
    if (!form.checkValidity()) throw new Error("Expected valid text");
    form.requestSubmit();
    input.dispatchEvent(new CompositionEvent("compositionend", event));
  });
  await writer.waitForFunction(() =>
    globalThis.checklistInput.textHandle.read() === "Partial input"
  );
  assert.equal(await writer.evaluate(() => globalThis.enterGestures), 0);
  assert.deepEqual(submissions, []);
  await item.fill(title);
  await item.press("Enter");
  const row = (page) =>
    view(page).getByRole("listitem").filter({ hasText: title });
  await row(reader).waitFor();
  await row(writer).waitFor();
  await writer.waitForFunction(() =>
    globalThis.checklistInput.shadowRoot.querySelector("input").value === ""
  );
  assert.equal(
    await component.evaluate((element) =>
      element === globalThis.checklistInput
    ),
    true,
  );
  assert.deepEqual(submissions, ["add"]);
  assert.equal(await row(reader).getByRole("button").count(), 0);
  assert.equal(await evaluations(), before);
  let release;
  const held = new Promise((resolve) => release = resolve);
  const check = (request) =>
    request.method() === "POST" &&
    new URL(request.url()).pathname.endsWith("/api/event") &&
    request.postDataJSON().action === "check";
  await writer.route("**/api/event", async (route) => {
    if (check(route.request())) await held;
    await route.continue();
  });
  const sent = writer.waitForRequest(check);
  try {
    await row(writer).getByRole("button", { name: "Done", exact: true })
      .click();
    const { id, done } = (await sent).postDataJSON().args;
    assert.equal(typeof id, "string");
    assert.ok(id.length > 0);
    assert.equal(done, true);
    await writer.locator('#content[data-view-source="prediction"]').waitFor();
    await row(writer).getByText("Completed", { exact: true }).waitFor();
    await row(reader).getByText("Open", { exact: true }).waitFor();
  } finally {
    release();
  }
  await row(reader).getByText("Completed", { exact: true }).waitFor();
  await source(writer);
  assert.equal(await evaluations(), before + 1);
  await reader.reload();
  await row(reader).getByText("Completed", { exact: true }).waitFor();
  console.log(
    "The authored template bound a keyed action and projected its update to an independent reader after reload.",
  );
}

async function checkStalePrediction(browser, writer, pattern) {
  const page = await browser.newPage();
  page.setDefaultTimeout(8000);
  await page.addInitScript(() => {
    globalThis.predictionReplies = 0;
    const Worker = globalThis.Worker;
    globalThis.Worker = class extends Worker {
      constructor(...args) {
        super(...args);
        this.addEventListener("message", (event) => {
          if (event.data.view) globalThis.predictionReplies++;
        });
      }
    };
  });
  const direct = new URL(origin);
  direct.searchParams.set("plan", pattern);
  await page.goto(direct.href);
  await feed(page);
  const row = view(page).getByRole("listitem").filter({
    hasText: "Check the compiled template",
  });
  let allowPlan;
  let allowEvent;
  const planHeld = new Promise((resolve) => allowPlan = resolve);
  const eventHeld = new Promise((resolve) => allowEvent = resolve);
  const isPlan = (url) =>
    url.pathname === `/plans/${pattern}.json` &&
    url.searchParams.has("digest");
  await page.route(isPlan, async (route) => {
    await planHeld;
    await route.continue();
  });
  await page.route("**/api/event", async (route) => {
    await eventHeld;
    await route.continue();
  });
  try {
    const requested = page.waitForRequest((request) =>
      isPlan(new URL(request.url()))
    );
    await row.getByRole("button", { name: "Reopen", exact: true }).click();
    await requested;
    await writer.evaluate(async (workload) => {
      const response = await fetch("/api/event", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          id: crypto.randomUUID(),
          workload,
          action: "add",
          args: { title: "New authoritative revision" },
        }),
      });
      if (!response.ok) throw new Error(await response.text());
    }, pattern);
    await view(page).getByText("New authoritative revision", { exact: true })
      .waitFor();
    allowPlan();
    await page.waitForFunction(() => globalThis.predictionReplies === 1);
    assert.equal(
      await page.locator("#content").getAttribute("data-wasm-evaluations"),
      null,
    );
    await source(page);
    await row.getByText("Completed", { exact: true }).waitFor();
    allowEvent();
    await row.getByText("Open", { exact: true }).waitFor();
  } finally {
    allowPlan();
    allowEvent();
    await page.close();
  }
}

async function checkBindingRetry(browser, pattern) {
  for (const module of ["text-field.js", "cf-input.js"]) {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    const path = `/src/bindings/${module}`;
    const initial = (url) => url.pathname === path && !url.search;
    await page.route(initial, (route) => route.abort());
    const direct = new URL(origin);
    direct.searchParams.set("plan", pattern);
    await page.goto(direct.href);
    const message = page.getByText(
      "The text input could not load. Reopen this view to retry.",
      {
        exact: true,
      },
    );
    await message.waitFor();
    const field = page.locator("cf-input[name=title]");
    assert.notEqual(await field.getAttribute("aria-invalid"), "true");
    assert.equal(await field.getAttribute("data-text-input"), "unavailable");
    let submitted = false;
    page.on("request", (request) => {
      if (new URL(request.url()).pathname.endsWith("/api/event")) {
        submitted = true;
      }
    });
    await field.evaluate((element) => element.closest("form").requestSubmit());
    await page.unroute(initial);
    await page.getByRole("navigation", { name: "Workspace" }).getByRole(
      "link",
      { name: "Home", exact: true },
    ).click();
    await page.getByRole("heading", { level: 1, name: "Home" }).waitFor();
    await page.getByText("Installed patterns", { exact: true }).click();
    const retry = page.waitForRequest((request) => {
      const url = new URL(request.url());
      return url.pathname === path && url.searchParams.has("retry");
    });
    await page.locator(`nav [data-workload="${pattern}"]`).click();
    await retry;
    await field.locator("input").waitFor();
    await page.waitForFunction(() =>
      document.querySelector("cf-input[name=title]")?.textHandle !== undefined
    );
    assert.equal(submitted, false);
    await page.close();
  }
}

async function checkExternalLink(writer) {
  assert.deepEqual(
    await writer.evaluate(async () => {
      // deno-lint-ignore cf-imports/no-inline-module-import -- Load the served renderer inside the browser page.
      const { mountTemplate } = await import("/src/render/template.js");
      const parent = document.createElement("div");
      const attrs = {
        href: "https://example.test/order",
        target: "_blank",
        rel: "noopener noreferrer",
        "data-external-link": "",
      };
      const mount = (attrs, scope) =>
        mountTemplate(
          parent,
          [{ tag: "a", attrs, children: ["Link"] }],
          scope,
          {},
        );
      const fixed = mount(attrs, {});
      const fixedHref = parent.querySelector("a").href;
      fixed.dispose();
      const bound = mount({ ...attrs, href: { slot: "url" } }, {
        url: attrs.href,
      });
      const boundHref = parent.querySelector("a").href;
      bound.dispose();
      let refused = false;
      try {
        mount({ ...attrs, href: "https://user@example.test/order" }, {});
      } catch {
        refused = true;
      }
      return [fixedHref, boundHref, refused];
    }),
    ["https://example.test/order", "https://example.test/order", true],
  );
}

async function run() {
  const browser = await launch();
  try {
    const writer = await browser.newPage();
    const reader = await browser.newPage();
    writer.setDefaultTimeout(8000);
    reader.setDefaultTimeout(8000);
    const componentRequests = [];
    writer.on("request", (request) => {
      const pathname = new URL(request.url()).pathname;
      if (pathname.includes("/src/bindings/")) componentRequests.push(pathname);
    });
    await writer.goto(origin);
    for (const name of ["Lunch Poll", "FabriChat", "Home", "Topics"]) {
      await writer.getByRole("navigation", { name: "Workspace" })
        .getByRole("link", { name, exact: true }).click();
      await writer.getByRole("heading", { level: 1, name }).waitFor();
      await source(writer);
      if (name === "Lunch Poll") {
        const join = writer.getByRole("button", { name: "Join", exact: true });
        await join.waitFor();
        assert.deepEqual(componentRequests, []);
        await writer.getByLabel("Your name").fill("Component test");
        await join.click();
        await writer.locator("cf-button.vote").first().waitFor();
        await writer.evaluate(() =>
          customElements.whenDefined("cf-button").then(() => true)
        );
      }
    }

    assert.deepEqual(componentRequests, ["/src/bindings/cf-button.js"]);
    componentRequests.length = 0;
    await writer.getByText("Installed patterns", { exact: true }).click();
    const installed = writer.getByRole("navigation", {
      name: "Installed patterns",
    });
    const patternLink = installed.getByRole("link", {
      name: patternTitle,
      exact: true,
    });
    const idInCatalog = await patternLink.getAttribute("data-workload");
    assert.ok(idInCatalog);
    await patternLink.click();
    await writer.getByRole("heading", { level: 1, name: patternTitle })
      .waitFor();
    await source(writer);
    await feed(writer);
    const [sourceTab] = await Promise.all([
      writer.waitForEvent("popup"),
      writer.getByRole("link", { name: "Pattern source" }).click(),
    ]);
    await sourceTab.locator("pre").getByText(/compareRowKeys/).waitFor();
    await sourceTab.close();
    // The writer arrived through the catalog. A separate reader deep-links.
    const readerUrl = new URL(origin);
    readerUrl.searchParams.set("plan", idInCatalog);
    readerUrl.searchParams.set("role", "reader");
    await reader.goto(readerUrl.href);
    await reader.getByRole("heading", { level: 1, name: patternTitle })
      .waitFor();
    await source(reader);
    await feed(reader);
    assert.equal(
      await reader.getByRole("button", { name: "Add", exact: true }).count(),
      0,
    );
    if (authored) {
      await checkAuthored(writer, reader);
      assert.deepEqual(componentRequests.sort(), [
        "/src/bindings/cf-input.js",
        "/src/bindings/text-field.js",
      ]);
      await checkExternalLink(writer);
      await checkStalePrediction(browser, writer, idInCatalog);
      await checkBindingRetry(browser, idInCatalog);
      return;
    }
    await view(reader).getByText("No items yet.", { exact: true }).waitFor();
    assert.equal(
      await reader.getByRole("button", { name: "Check", exact: true }).count(),
      0,
    );

    const title = "Check the compiler artifact";
    await action(writer, "Add").getByLabel("Title").fill(title);
    await action(writer, "Add").getByRole("button", { name: "Add" }).click();
    const row = (page) =>
      view(page).getByRole("listitem").filter({ hasText: title });
    await row(reader).getByText("No", { exact: true }).waitFor();
    await row(writer).getByText("No", { exact: true }).waitFor();
    const id = await row(writer).getByText("Row ID", { exact: true })
      .locator("xpath=following-sibling::dd[1]").textContent();
    assert.ok(id);
    const check = action(writer, "Check");
    await check.getByLabel("ID", { exact: true }).fill(id);
    await check.getByLabel("Done").selectOption("true");
    const sent = writer.waitForRequest((request) =>
      request.method() === "POST" &&
      new URL(request.url()).pathname.endsWith("/api/event") &&
      request.postDataJSON().action === "check"
    );
    await check.getByRole("button", { name: "Check" }).click();
    assert.deepEqual((await sent).postDataJSON().args, { id, done: true });
    await row(writer).getByText("Yes", { exact: true }).waitFor();
    await row(reader).getByText("Yes", { exact: true }).waitFor();
    await reader.reload();
    await row(reader).getByText("Yes", { exact: true }).waitFor();
    console.log(
      "Four built-ins and an installed Checklist loaded; typed edits converged for an independent reader and after reload.",
    );
  } finally {
    await browser.close();
  }
}

run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
