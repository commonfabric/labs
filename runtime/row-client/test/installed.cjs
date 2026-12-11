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
  const title = "Check the compiled template";
  const component = writer.locator("cf-input[name=title]");
  await writer.waitForFunction(() =>
    document.querySelector("cf-input[name=title]")?.textHandle
  );
  await component.evaluate((element) => {
    globalThis.checklistInput = element;
    globalThis.enterGestures = 0;
    element.addEventListener("cf-submit", () => globalThis.enterGestures++);
  });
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
  await item.fill("Before composition");
  await item.evaluate((input) => {
    const event = { bubbles: true, composed: true };
    input.dispatchEvent(new CompositionEvent("compositionstart", event));
    input.value = "Partial input";
    input.dispatchEvent(
      new KeyboardEvent("keydown", { ...event, key: "Enter" }),
    );
    const form = globalThis.checklistInput.closest("form");
    if (!form.checkValidity()) throw new Error("Expected valid text");
    form.requestSubmit();
    input.dispatchEvent(new CompositionEvent("compositionend", event));
  });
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
  const sent = writer.waitForRequest((request) =>
    request.method() === "POST" &&
    new URL(request.url()).pathname.endsWith("/api/event") &&
    request.postDataJSON().action === "check"
  );
  await row(writer).getByRole("button", { name: "Done", exact: true }).click();
  const { id, done } = (await sent).postDataJSON().args;
  assert.equal(typeof id, "string");
  assert.ok(id.length > 0);
  assert.equal(done, true);
  await row(reader).getByText("Completed", { exact: true }).waitFor();
  await reader.reload();
  await row(reader).getByText("Completed", { exact: true }).waitFor();
  console.log(
    "The authored template bound a keyed action and projected its update to an independent reader after reload.",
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
    }

    assert.deepEqual(componentRequests, []);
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
