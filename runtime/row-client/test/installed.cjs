const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const origin = process.argv[2];
const patternTitle = process.argv[3] ?? "Checklist";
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

async function run() {
  const browser = await launch();
  try {
    const writer = await browser.newPage();
    const reader = await browser.newPage();
    writer.setDefaultTimeout(8000);
    reader.setDefaultTimeout(8000);
    await writer.goto(origin);
    for (const name of ["Lunch Poll", "FabriChat", "Home", "Topics"]) {
      await writer.getByRole("navigation", { name: "Workspace" })
        .getByRole("link", { name, exact: true }).click();
      await writer.getByRole("heading", { level: 1, name }).waitFor();
      await source(writer);
    }

    await writer.getByText("Installed patterns", { exact: true }).click();
    const installed = writer.getByRole("navigation", {
      name: "Installed patterns",
    });
    await installed.getByRole("link", { name: patternTitle, exact: true })
      .click();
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
    await reader.goto(new URL("?plan=checklist&role=reader", origin).href);
    await reader.getByRole("heading", { level: 1, name: patternTitle })
      .waitFor();
    await source(reader);
    await feed(reader);
    await view(reader).getByText("No items yet.", { exact: true }).waitFor();
    assert.equal(
      await reader.getByRole("button", { name: "Add", exact: true }).count(),
      0,
    );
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
