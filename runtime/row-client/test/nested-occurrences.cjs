/** Checks live nesting and scoped child buttons in two independent browsers. */

const assert = require("node:assert/strict");
const { randomUUID } = require("node:crypto");
const { chromium } = require("playwright");

const url = process.argv[2];
const workload = new URL(url).searchParams.get("plan");
const caption = (title) => `Board: ${process.argv[3] ?? title}`;

async function main() {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const a = await browser.newPage();
    const b = await browser.newPage();
    for (const page of [a, b]) {
      page.setDefaultTimeout(8_000);
      await page.goto(url);
      await page.locator('#content[data-template="authored"]').waitFor({
        state: "attached",
      });
    }
    const edit = async (action, args) => {
      const response = await a.request.post(new URL("/api/event", url).href, {
        data: { id: randomUUID(), workload, action, args },
      });
      assert.equal(response.status(), 200, await response.text());
    };
    const read = async () => {
      const response = await a.request.get(
        new URL(`/api/view?workload=${workload}`, url).href,
      );
      assert.equal(response.status(), 200);
      return (await response.json()).view;
    };
    const panel = (page, name) =>
      page.getByRole("region", { name, exact: true });
    await edit("addBoard", { title: "Draft" });
    await edit("addBoard", { title: "Review" });
    const ids = Object.fromEntries(
      (await read()).sections.map((row) => [row.title, row.$key]),
    );
    await edit("addTask", { board: ids.Draft, title: "Browser task" });
    const [{ $key: id }] = (await read()).shown;
    const card = (page, name) => panel(page, name).getByRole("article");
    await card(b, "Draft").getByText(caption("Draft"), { exact: true })
      .waitFor();
    await card(b, "Draft").getByRole("button", { name: "Complete" }).click();
    await card(b, "Draft").getByText("Completed", { exact: true }).waitFor();
    await card(a, "Draft").getByText("Open", { exact: true }).waitFor();
    await card(b, "Draft").evaluate((node) => {
      node.dataset.keep = "reorder";
    });
    await edit("renameBoard", { id: ids.Draft, title: "Sent" });
    await card(b, "Sent").getByText(caption("Sent"), { exact: true }).waitFor();
    assert.equal(await card(b, "Sent").getAttribute("data-keep"), "reorder");

    await edit("moveTask", { id, board: ids.Review });
    await card(b, "Review").getByText("Completed", { exact: true }).waitFor();
    await card(b, "Review").getByText(caption("Review"), { exact: true })
      .waitFor();
    await card(b, "Sent").waitFor({ state: "detached" });
    await b.reload();
    await card(b, "Review").getByRole("button", { name: "Clear" }).click();
    await card(b, "Review").getByText("Open", { exact: true }).waitFor();
    await edit("removeBoard", { id: ids.Review });
    await card(b, "Review").waitFor({ state: "detached" });
    await edit("moveTask", { id, board: ids.Draft });
    await card(b, "Sent").getByText("Open", { exact: true }).waitFor();
    await edit("removeTask", { id });
    await card(b, "Sent").waitFor({ state: "detached" });
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
