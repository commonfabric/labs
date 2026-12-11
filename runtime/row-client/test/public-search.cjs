const assert = require("node:assert/strict");
const { randomUUID } = require("node:crypto");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const reader = await browser.newPage();
    const writer = await browser.newPage();
    const primary = "workshop-handbook";
    const other = "equipment-bulletins";
    const session = await writer.request.get(
      new URL("api/session", origin).href,
    );
    assert.equal(session.status(), 200);
    const mutate = async (workload, action, args) => {
      const response = await writer.request.post(
        new URL("api/event", origin).href,
        { data: { id: randomUUID(), workload, action, args } },
      );
      assert.equal(response.status(), 200);
    };
    for (
      const [workload, headline] of [
        [primary, "Amber hexagonal jig"],
        [other, "Blue hexagonal gauge"],
      ]
    ) {
      await mutate(workload, "put", {
        position: 431,
        headline,
        notes: "Precision tooling",
        key: "customer-tool",
      });
    }
    const search = async (workload, canonical = false) => {
      const path = canonical
        ? `/default/${workload}?role=reader`
        : `?role=reader#${workload}`;
      await reader.goto(new URL(path, origin).href);
      await reader.locator('#content[data-view-source="authoritative"]')
        .waitFor();
      const catalog = reader.getByRole("region", { name: "Handbook catalog" });
      await catalog.getByRole("heading", {
        name: workload === primary
          ? "Amber hexagonal jig"
          : "Blue hexagonal gauge",
      }).waitFor();
      await reader.getByRole("textbox", { name: "Search the handbook" })
        .fill("hexagonal");
      const scope = reader.waitForResponse((response) => {
        const url = new URL(response.url());
        return url.pathname === "/api/search/subscribe" &&
          url.searchParams.get("workload") === workload;
      });
      await reader.getByRole("button", { name: "Find entries" }).click();
      assert.equal((await scope).status(), 200);
      await reader.getByRole("status").filter({ hasText: "1 match" }).waitFor();
    };
    await search(primary);
    const status = reader.locator('[data-public-search="status"]');
    const outlet = reader.getByRole("region", { name: "Handbook matches" });
    await outlet.getByText("Amber hexagonal jig", { exact: true }).waitFor();
    assert.equal(await outlet.getByText("Blue hexagonal gauge").count(), 0);
    await outlet.getByText("Entry 431", { exact: true }).waitFor();
    await outlet.getByText("Paper catalog", { exact: true }).waitFor();
    assert.equal(await outlet.getByText("Detail only").count(), 0);
    await outlet.getByText("Precision tooling", { exact: true }).waitFor();
    const hit = outlet.getByRole("link", { name: "Read entry" });
    assert.equal(
      await hit.getAttribute("href"),
      "#workshop-handbook?item=customer-tool",
    );
    const detail = reader.waitForResponse((response) => {
      const url = new URL(response.url());
      return url.pathname === "/api/item" &&
        url.searchParams.get("workload") === primary &&
        url.searchParams.get("key") === "customer-tool";
    });
    await hit.click();
    const opened = await detail;
    assert.equal(opened.status(), 200);
    const firstPage = await opened.json();
    assert.deepEqual(firstPage.childPage, { index: 0, pageSize: 2, total: 3 });
    assert.equal(firstPage.item.provenance.annotations.length, 2);
    assert.equal(
      Object.hasOwn(firstPage.item.provenance.annotations[0], "unused"),
      false,
    );
    const handbook = reader.getByRole("region", { name: "Handbook entry" });
    assert.equal(
      await handbook.getByRole("link", { name: "Edition source" }).getAttribute(
        "href",
      ),
      "https://example.test/catalog",
    );
    await handbook.getByText("Unsafe edition: 8", { exact: true }).waitFor();
    assert.equal(
      await handbook.getByRole("link", { name: "Unsafe edition source" })
        .count(),
      0,
    );
    await handbook.getByText("Catalog: Paper catalog", { exact: true })
      .waitFor();
    assert.equal(await handbook.getByText("Discarded edition: 9").count(), 0);
    await handbook.getByText("Note 1", { exact: true }).waitFor();
    await handbook.getByText("Note 2", { exact: true }).waitFor();
    assert.equal(
      await handbook.getByText("Note 3", { exact: true }).count(),
      0,
    );
    const nextPage = reader.waitForResponse((response) => {
      const url = new URL(response.url());
      return url.pathname === "/api/item" &&
        url.searchParams.get("childPage") === "1";
    });
    const pageStream = reader.waitForResponse((response) => {
      const url = new URL(response.url());
      return url.pathname === "/api/item/subscribe" &&
        url.searchParams.get("childPage") === "1";
    });
    await handbook.getByRole("button", { name: "Next records" }).click();
    assert.equal((await nextPage).status(), 200);
    assert.equal((await pageStream).status(), 200);
    await handbook.getByText("Note 3", { exact: true }).waitFor();
    await handbook.getByRole("link", { name: "Edition source" }).waitFor();
    await mutate(primary, "put", {
      position: 431,
      headline: "Amber hexagonal jig",
      notes: "Updated while viewing this annotation page",
      key: "customer-tool",
    });
    await handbook.getByText("Updated while viewing this annotation page", {
      exact: true,
    }).waitFor();
    await handbook.getByText("Note 3", { exact: true }).waitFor();
    assert.equal(
      await handbook.getByText("Note 1", { exact: true }).count(),
      0,
    );
    await handbook.getByRole("button", { name: "Previous records" }).click();
    await handbook.getByText("Note 1", { exact: true }).waitFor();
    await reader.getByRole("link", { name: "Back to records" }).click();
    await outlet.getByText("Amber hexagonal jig", { exact: true }).waitFor();
    await mutate(primary, "put", {
      position: 431,
      headline: "Revised hexagonal jig",
      notes: "Precision tooling",
      key: "customer-tool",
    });
    await outlet.getByText("Revised hexagonal jig", { exact: true }).waitFor();
    await mutate(primary, "erase", { key: "customer-tool" });
    await status.getByText("0 matches", { exact: true }).waitFor();
    assert.equal(await outlet.getByText("Revised hexagonal jig").count(), 0);

    const removed = new URL("api/item", origin);
    removed.search = new URLSearchParams({
      workload: primary,
      key: "customer-tool",
    });
    assert.equal((await reader.request.get(removed.href)).status(), 404);

    await search(other, true);
    await outlet.getByText("Blue hexagonal gauge", { exact: true }).waitFor();
    assert.equal(await outlet.getByText("Revised hexagonal jig").count(), 0);
    assert.equal(await outlet.getByText("Paper catalog").count(), 0);
    const namedLink = new URL(await hit.getAttribute("href"), reader.url());
    assert.equal(namedLink.pathname, "/default/equipment-bulletins");
    assert.equal(namedLink.searchParams.get("item"), "customer-tool");
    await hit.click();
    const authored = reader.getByRole("region", { name: "Handbook entry" });
    await authored.getByRole("heading", { name: "Blue hexagonal gauge" })
      .waitFor();
    await authored.getByText("Precision tooling", { exact: true }).waitFor();
    assert.equal(await reader.locator("[data-installed-item]").count(), 0);
    await reader.getByRole("link", { name: "Back to records" }).click();
    await outlet.getByText("Blue hexagonal gauge", { exact: true }).waitFor();
    await reader.getByRole("button", { name: "Clear matches" }).click();
    assert.equal(await outlet.innerText(), "");
    assert.equal(
      await reader.getByRole("textbox", { name: "Search the handbook" })
        .inputValue(),
      "",
    );
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
