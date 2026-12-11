const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, writer, reader, archived } = JSON.parse(
  fs.readFileSync(0, "utf8"),
);

async function profile(browser, cookie) {
  const context = await browser.newContext();
  const [name, value] = cookie.split("=");
  await context.addCookies([{ name, value, url: origin }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  return [context, page];
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const [context, page] = await profile(browser, writer);
    await page.goto(origin + "/default/trail-register");
    const marker = page.getByRole("link", { name: "Cedar crossing" });
    assert.equal(
      new URL(await marker.getAttribute("href"), page.url()).pathname,
      "/default/mile/13",
    );
    await marker.click();
    const openedMarker = page.getByRole("region", { name: "Record detail" });
    await openedMarker.getByText("Cedar crossing", { exact: true }).waitFor();
    const pointReads = [];
    const observe = (request) => {
      if (new URL(request.url()).pathname.endsWith("/api/item")) {
        pointReads.push(request.url());
      }
    };
    page.on("request", observe);
    await page.reload();
    await openedMarker.getByText("Cedar crossing", { exact: true }).waitFor();
    await page.getByRole("link", { name: "Back to records" }).click();
    await marker.waitFor();
    assert.equal(new URL(page.url()).pathname, "/default/trail-register");
    await page.goto(origin + "/default/mile/14");
    await page.getByText("Unknown item", { exact: true }).waitFor();
    page.off("request", observe);
    assert.deepEqual(pointReads, []);
    await page.goto(origin + "/default/workshop-ledger");
    const board = page.getByRole("heading", {
      name: "Workshop records",
      level: 2,
    });
    await board.waitFor();
    const selected = page.getByRole("link", { name: "Choose the gauge" });
    await selected.press("Enter");
    const detail = page.getByRole("region", { name: "Record detail" });
    await detail.getByText("Calibration retained", { exact: true }).waitFor();
    await detail.getByText("paper ledger copy", { exact: true }).waitFor();
    await detail.getByText("Historical signer", { exact: true }).waitFor();
    assert.equal(
      await detail.getByText("foreign-author", { exact: true }).count(),
      0,
    );
    assert.equal(await board.isVisible(), false);
    assert.equal(
      new URL(page.url()).searchParams.get("item"),
      "W-0041 / gauge",
    );
    await page.reload();
    await detail.getByText("Calibration retained", { exact: true }).waitFor();
    await page.goBack();
    await board.waitFor();
    assert.equal(await detail.count(), 0);
    await page.getByRole("link", { name: "Choose the gauge" }).click();
    await detail.getByText("Calibration retained", { exact: true }).waitFor();
    // A fragment navigation stays in this document but enters a different admission scope.
    const standalone = await context.newPage();
    const key = "W-0041 / gauge";
    await standalone.goto(
      origin + "/?plan=workshop-ledger&" + new URLSearchParams({ item: key }),
    );
    const oldRecord = standalone.getByText("Calibration retained", {
      exact: true,
    });
    await oldRecord.waitFor();
    const room = "shared:00000000-0000-4000-8000-000000000034";
    const denied = standalone.waitForResponse((response) => {
      const url = new URL(response.url());
      return url.pathname.endsWith("/api/first") &&
        url.searchParams.get("instance") === room;
    });
    await standalone.evaluate(({ key, room }) => {
      location.hash = "workshop-ledger?" +
        new URLSearchParams({ item: key, instance: room });
    }, { key, room });
    assert.equal((await denied).status(), 404);
    await oldRecord.waitFor({ state: "detached" });
    await standalone.goBack();
    await oldRecord.waitFor();
    const first = await standalone.request.get(
      origin + "/api/first?workload=workshop-ledger",
    )
      .then((reply) => reply.json());
    let reconnect;
    const resume = new Promise((resolve) => {
      reconnect = resolve;
    });
    let attempts = 0;
    await standalone.route("**/api/subscribe?**", async (route) => {
      if (++attempts === 1) {
        const frame = {
          kind: "snapshot",
          actor: first.actor,
          view: first.view,
          revision: first.revision,
        };
        return route.fulfill({
          contentType: "text/event-stream",
          body: "retry: 100\ndata: " + JSON.stringify(frame) + "\n\n",
        });
      }
      await resume;
      return route.continue();
    });
    await standalone.reload();
    await standalone.getByText("Reconnect to see this view.").waitFor();
    assert.equal(await oldRecord.count(), 0);
    assert.equal(await standalone.evaluate(() => navigator.onLine), true);
    reconnect();
    await oldRecord.waitFor();
    assert.equal(new URL(standalone.url()).searchParams.get("item"), key);
    await standalone.unroute("**/api/subscribe?**");
    const missing = origin + "/default/workshop-ledger?item=unknown";
    await standalone.goto(missing);
    await standalone.getByText("Unknown item", { exact: true }).waitFor();
    assert.equal(
      await standalone.getByText("paper ledger copy", { exact: true }).count(),
      0,
    );
    await standalone.close();
    await context.setOffline(true);
    await page.getByText("Reconnect to see this view.").waitFor();
    assert.equal(await detail.count(), 0);
    await context.clearCookies();
    const [name, value] = reader.split("=");
    await context.addCookies([{ name, value, url: origin }]);
    await context.setOffline(false);
    await detail.getByText("Calibration retained", { exact: true }).waitFor();
    assert.equal(
      await page.request.get(origin + "/api/session").then((response) =>
        response.json()
      ).then((reply) => reply.actor.role),
      "reader",
    );

    await page.route("**/api/first?**", async (route) => {
      const response = await route.fetch();
      const frame = await response.json();
      frame.itemDetail.workload = "other-ledger";
      frame.itemDetail.item.title = "Other ledger record";
      await route.fulfill({ response, json: frame });
    });
    await page.route("**/api/item?**", async (route) => {
      const response = await route.fetch();
      const payload = await response.json();
      await route.fulfill({
        response,
        json: { ...payload, actor: { ...payload.actor, id: "foreign-frame" } },
      });
    });
    await page.reload();
    await detail.getByText("The item could not be verified.", { exact: true })
      .waitFor();
    assert.equal(
      await page.getByText("Other ledger record", { exact: true }).count(),
      0,
    );
    assert.equal(
      await detail.getByText("Calibration retained", { exact: true }).count(),
      0,
    );

    const [, topic] = await profile(browser, reader);
    const oldUrl = origin + "/default/top/" + archived.number;
    const hits = [];
    topic.on("request", (request) => {
      if (new URL(request.url()).pathname.includes("/api/item/subscribe")) {
        hits.push(request.url());
      }
    });
    await topic.goto(oldUrl);
    const opened = topic.getByRole("region", { name: "Topic detail" });
    await opened.getByRole("heading", {
      name: `#${archived.number} ${archived.title}`,
      exact: true,
    })
      .waitFor();
    assert.equal(
      await opened.getByRole("button", { name: "Edit title", exact: true })
        .count(),
      0,
    );
    await topic.reload();
    await opened.getByRole("heading", {
      name: `#${archived.number} ${archived.title}`,
      exact: true,
    })
      .waitFor();
    await opened.getByRole("link", { name: "Back to board" }).click();
    await topic.getByRole("heading", { name: "Board", exact: true }).waitFor();
    await topic.goBack();
    await opened.getByRole("heading", {
      name: `#${archived.number} ${archived.title}`,
      exact: true,
    })
      .waitFor();
    assert.ok(
      hits.some((url) =>
        new URL(url).searchParams.get("workload") === "topics"
      ),
    );
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
