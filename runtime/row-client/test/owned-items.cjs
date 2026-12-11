const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { chromium } = require("playwright");

const origin = process.argv[2];
const workload = "owned-items";
if (!origin) {
  throw new Error(
    "Pass a disposable row server URL with Owned items installed.",
  );
}

async function event(page, action, args, target = workload) {
  return await page.evaluate(async ({ workload, action, args }) => {
    const response = await fetch("api/event", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ id: crypto.randomUUID(), workload, action, args }),
    });
    return { status: response.status, body: await response.json() };
  }, { workload: target, action, args });
}

async function rows(page, target = workload) {
  return await page.evaluate(async (workload) => {
    const response = await fetch(`api/view?workload=${workload}`);
    return (await response.json()).view.items;
  }, target);
}

const items = (page) => page.locator('[aria-label="Items"] article');
const item = (page, title) => items(page).filter({ hasText: title });
const titles = (page) => items(page).locator("h3").allTextContents();

async function add(page, title) {
  await page.getByLabel("Item", { exact: true }).fill(title);
  const [response] = await Promise.all([
    page.waitForResponse((response) =>
      response.request().method() === "POST" &&
      new URL(response.url()).pathname.endsWith("/api/event")
    ),
    page.getByRole("button", { name: "Add", exact: true }).click(),
  ]);
  assert.equal(response.status(), 200, await response.text());
  await item(page, title).waitFor();
  await page.getByText("Saved", { exact: true }).waitFor();
}

async function refused(page, args) {
  const response = await event(page, "setDone", args);
  assert.equal(response.status, 403);
  assert.equal(response.body.error.message, "Child owner binding refused");
}

async function run() {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const [owner, outsider] = await Promise.all([
      browser.newPage(),
      browser.newPage(),
    ]);
    const url = new URL(origin);
    url.searchParams.set("plan", workload);
    for (const page of [owner, outsider]) {
      page.setDefaultTimeout(8000);
      page.on("pageerror", (error) => console.error(error.message));
      await page.goto(url.href);
      await page.locator('#content[data-template="authored"]').waitFor();
    }
    const [source] = await Promise.all([
      owner.waitForEvent("popup"),
      owner.getByRole("link", { name: "Pattern source" }).click(),
    ]);
    const child = source.locator("pre[data-source-module] code");
    const expected = fs.readFileSync(
      path.resolve(
        __dirname,
        "../../../row-patterns/samples/owned-item.child.tsx",
      ),
      "utf8",
    );
    assert.equal(await child.textContent(), expected);
    await source.close();
    await add(owner, "First task");
    await add(owner, "Second task");
    assert.deepEqual(await rows(outsider), []);
    const order = await titles(owner);
    assert.equal(order.length, 2);
    const [stay, move] = await rows(owner);
    const movedNode = await item(owner, move.title).elementHandle();
    await owner.getByRole("button", { name: `Move ${move.title}`, exact: true })
      .click();
    await owner.waitForFunction(
      (title) =>
        document.querySelector('[aria-label="Items"] article h3')
          ?.textContent === title,
      move.title,
    );
    await owner.getByText("Saved", { exact: true }).waitFor();
    assert.deepEqual(await titles(owner), order.toReversed());
    assert.equal(
      await item(owner, move.title).evaluate(
        (node, first) => node === first,
        movedNode,
      ),
      true,
    );
    await movedNode.dispose();

    const target = {
      site: "Item",
      key: move.$key,
      token: move.$childBindings.Item,
    };
    await refused(owner, { done: true, id: move.$key });
    await refused(owner, { done: true, id: stay.$key, $child: target });
    await refused(owner, { done: true, $child: { ...target, key: stay.$key } });
    await refused(outsider, { done: true, $child: target });
    assert.ok((await rows(owner)).every(({ done }) => done === false));

    const sent = owner.waitForRequest((request) =>
      request.method() === "POST" &&
      new URL(request.url()).pathname.endsWith("/api/event") &&
      request.postDataJSON().action === "setDone"
    );
    await item(owner, move.title).getByRole("button", { name: "Complete" })
      .click();
    assert.deepEqual((await sent).postDataJSON().args, {
      done: true,
      $child: target,
    });
    await item(owner, move.title).getByText("Completed", { exact: true })
      .waitFor();
    await owner.getByText("Saved", { exact: true }).waitFor();
    await owner.reload();
    await item(owner, move.title).getByText("Completed", { exact: true })
      .waitFor();
    await item(owner, stay.title).getByText("Open", { exact: true }).waitFor();
    assert.deepEqual(await rows(outsider), []);
    if (process.argv.includes("--reuse")) {
      const other = new URL(origin);
      other.searchParams.set("plan", "personal-queue");
      await owner.goto(other.href);
      await owner.locator('#content[data-template="authored"]').waitFor();
      await add(owner, "Queue item");
      const [queue] = await rows(owner, "personal-queue");
      assert.equal(queue.done, false);
      const wrong = await event(owner, "finishItem", {
        done: true,
        $child: { ...target, key: queue.$key },
      }, "personal-queue");
      assert.equal(wrong.status, 403);
      const request = owner.waitForRequest((request) =>
        request.method() === "POST" &&
        new URL(request.url()).pathname.endsWith("/api/event") &&
        request.postDataJSON().action === "finishItem"
      );
      await item(owner, "Queue item").getByRole("button", { name: "Complete" })
        .click();
      assert.equal((await request).postDataJSON().args.$child.key, queue.$key);
      await item(owner, "Queue item").getByText("Completed").waitFor();
      assert.equal((await rows(owner, "personal-queue"))[0].done, true);
      assert.deepEqual((await rows(owner)).map(({ done }) => done), [
        true,
        false,
      ]);
      console.log(
        "The same imported child dispatched to a differently named verb in a second isolated parent.",
      );
    }
    console.log(
      "Two keyed children survived reordering; only the bound child changed, and both cross-owner and substituted neighbor bindings were refused.",
    );
  } finally {
    await browser.close();
  }
}

run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
