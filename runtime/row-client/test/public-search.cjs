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
    const search = async (workload) => {
      await reader.goto(new URL(`?role=reader#${workload}`, origin).href);
      await reader.locator('#content[data-view-source="authoritative"]')
        .waitFor();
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
    const outlet = reader.locator('[data-public-search="results"]');
    await outlet.getByText("Amber hexagonal jig", { exact: true }).waitFor();
    assert.equal(await outlet.getByText("Blue hexagonal gauge").count(), 0);
    await mutate(primary, "put", {
      position: 431,
      headline: "Revised hexagonal jig",
      notes: "Precision tooling",
      key: "customer-tool",
    });
    await outlet.getByText("Revised hexagonal jig", { exact: true }).waitFor();
    await mutate(primary, "erase", { key: "customer-tool" });
    await outlet.getByText("0 matches", { exact: true }).waitFor();
    assert.equal(await outlet.getByText("Revised hexagonal jig").count(), 0);

    await search(other);
    await outlet.getByText("Blue hexagonal gauge", { exact: true }).waitFor();
    assert.equal(await outlet.getByText("Revised hexagonal jig").count(), 0);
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
