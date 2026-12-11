const assert = require("node:assert/strict");
const readline = require("node:readline/promises");
const { chromium } = require("playwright");

const origin = process.argv[2];
const main = "occurrence-items";
const other = "other-occurrence";

const card = (page, title) =>
  page.getByRole("article").filter({
    has: page.getByRole("heading", { name: title, exact: true }),
  });
const button = (page, name) => page.getByRole("button", { name, exact: true });
const view = (page, workload) =>
  page.evaluate(
    async (workload) =>
      (await (await fetch("api/view?workload=" + workload)).json()).view,
    workload,
  );

function submit(page, workload, action, args) {
  return page.evaluate(async ({ workload, action, args }) => {
    const response = await fetch("api/event", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ id: crypto.randomUUID(), workload, action, args }),
    });
    return { status: response.status, body: await response.json() };
  }, { workload, action, args });
}

async function open(page, workload) {
  await page.goto(origin + "?plan=" + workload);
  await page.locator('#content[data-template="authored"]').waitFor();
}

async function add(page, title) {
  await page.getByLabel("Item", { exact: true }).fill(title);
  await button(page, "Add").click();
  await card(page, title).getByText("Open", { exact: true }).waitFor();
  await page.getByText("Saved", { exact: true }).waitFor();
}

async function run() {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const input = readline.createInterface({
    input: process.stdin,
    output: process.stdout,
  });
  try {
    const owner = await browser.newPage();
    const outsider = await browser.newPage();
    const reader = await browser.newPage();
    const readerSession = await reader.request.get(
      new URL("api/session?role=reader", origin).href,
    );
    assert.equal((await readerSession.json()).actor.role, "reader");
    await reader.goto(origin);
    for (const page of [owner, outsider]) {
      page.setDefaultTimeout(8000);
      await open(page, main);
    }
    await add(owner, "Ada");
    await add(owner, "Bea");
    const first = await view(owner, main);
    assert.equal(first.shown.length, 2);
    assert.ok(first.shown.every(({ done }) => done === false));
    assert.deepEqual((await view(outsider, main)).shown, []);
    assert.deepEqual((await view(reader, main)).shown, []);
    assert.equal(await input.question("defaults\n"), "continue");
    const target = first.shown.at(-1);
    const key = target.$key;
    const title = target.title;
    const token = { site: "Card", key, token: target.$childBindings.Card };
    const denied = async (page, args, workload = main) => {
      const result = await submit(page, workload, "setDone", args);
      assert.equal(result.status, 403);
      assert.equal(result.body.error.message, "Child owner binding refused");
    };
    await denied(owner, { id: key, done: true });
    await denied(owner, {
      $child: { ...token, key: first.shown[0].$key },
      done: true,
    });
    await denied(outsider, { $child: token, done: true });
    const readOnly = await submit(reader, main, "setDone", {
      $child: token,
      done: true,
    });
    assert.equal(readOnly.status, 403);
    assert.equal(
      readOnly.body.error.message,
      "This local session is read-only",
    );

    const checkbox = card(owner, title).getByRole("checkbox", {
      name: "Completed " + title,
      exact: true,
    });
    const checkedCheckbox = (checked) =>
      card(owner, title).getByRole("checkbox", {
        name: "Completed " + title,
        exact: true,
        checked,
      });
    await checkedCheckbox(false).waitFor();
    const checkboxElement = await checkbox.elementHandle();
    const moved = await card(owner, title).elementHandle();
    const complete = card(owner, title).getByRole("button", {
      name: "Complete",
    });
    await complete.click();
    await card(owner, title).getByText("Completed", { exact: true }).waitFor();
    await button(owner, "Move " + title).click();
    await owner.waitForFunction(
      (title) =>
        document.querySelector('[aria-label="Items"] article h3')
          ?.textContent === title,
      title,
    );
    assert.equal(
      await card(owner, title).evaluate(
        (node, previous) => node === previous,
        moved,
      ),
      true,
    );
    await moved.dispose();

    await checkedCheckbox(true).waitFor();
    const check = async (done, activate) => {
      const confirmed = owner.waitForResponse((response) => {
        const request = response.request();
        if (
          request.method() !== "POST" || !response.url().endsWith("/api/event")
        ) {
          return false;
        }
        return request.postDataJSON()?.action === "setDone";
      });
      await activate();
      const response = await confirmed;
      assert.equal(response.status(), 200);
      assert.deepEqual(response.request().postDataJSON().args, {
        $child: token,
        done,
      });
      await card(owner, title).getByText(done ? "Completed" : "Open", {
        exact: true,
      }).waitFor();
      await checkedCheckbox(done).waitFor();
      assert.deepEqual(
        (await view(owner, main)).shown.map(({ done }) => done),
        [done, false],
      );
    };
    await check(false, () => checkbox.press("Space"));
    await check(true, () => checkbox.click());
    assert.equal(
      await checkbox.evaluate(
        (element, previous) => element === previous,
        checkboxElement,
      ),
      true,
    );
    await checkboxElement.dispose();

    await button(owner, "Hide " + title).click();
    await card(owner, title).waitFor({ state: "detached" });
    await denied(owner, { $child: token, done: false });
    await button(owner, "Show " + title).click();
    await card(owner, title).getByText("Completed", { exact: true }).waitFor();
    assert.deepEqual(
      (await view(owner, main)).shown[0].$childBindings,
      target.$childBindings,
    );

    await open(owner, other);
    await add(owner, "Independent parent");
    const otherRow = (await view(owner, other)).shown[0];
    await denied(owner, {
      $child: { ...token, key: otherRow.$key },
      done: true,
    }, other);
    const linked = card(owner, "Independent parent");
    await linked.getByRole("button", { name: "Complete" }).click();
    await linked.getByText("Completed", { exact: true }).waitFor();
    assert.deepEqual((await view(owner, main)).shown.map(({ done }) => done), [
      true,
      false,
    ]);
    await open(owner, main);
    await card(owner, title).getByText("Completed", { exact: true }).waitFor();
    assert.equal(await input.question("restart\n"), "continue");
    await owner.reload();
    await card(owner, title).getByText("Completed", { exact: true }).waitFor();
    await checkedCheckbox(true).waitFor();
    const restarted = (await view(owner, main)).shown[0];
    assert.equal(restarted.$key, key);
    assert.deepEqual(restarted.$childBindings, target.$childBindings);
    await button(owner, "Remove " + title).click();
    await card(owner, title).waitFor({ state: "detached" });
    await denied(owner, { $child: token, done: false });
    await open(owner, other);
    await card(owner, "Independent parent").getByText("Completed", {
      exact: true,
    }).waitFor();
    await card(owner, "Independent parent").getByRole("button", {
      name: "Reopen",
    }).click();
    await card(owner, "Independent parent").getByText("Open", { exact: true })
      .waitFor();
  } finally {
    input.close();
    await browser.close();
  }
}

run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
