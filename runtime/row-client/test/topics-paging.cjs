const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const more = (page) =>
  page.getByRole("button", { name: "Show more…", exact: true });
const fewer = (page) =>
  page.getByRole("button", { name: "Show fewer", exact: true });
const cards = (page, count) =>
  page.waitForFunction(
    (count) => document.querySelectorAll(".topic-card").length === count,
    count,
  );

async function run(origin) {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const account = await browser.newContext();
    await account.addInitScript(() => {
      const EventStream = globalThis.EventSource;
      globalThis.topicPagingFrames = [];
      globalThis.EventSource = class extends EventStream {
        constructor(url, options) {
          super(url, options);
          if (url.startsWith("api/subscribe?workload=topics")) {
            this.addEventListener("message", ({ data }) => {
              const frame = JSON.parse(data);
              globalThis.topicPagingFrames.push({
                kind: frame.kind,
                paging: frame.view?.windowPaging ?? frame.view?.topicPaging,
              });
            });
          }
        }
      };
    });
    const viewer = await account.newPage();
    const other = await browser.newPage();
    await viewer.goto(origin + "?role=reader#topics");
    await cards(viewer, 50);
    const sibling = await account.newPage();
    await Promise.all([
      other.goto(origin + "#topics"),
      sibling.goto(origin + "#topics"),
    ]);
    for (const page of [viewer, sibling, other]) {
      await cards(page, 50);
      await page.locator('#connection[data-transport="scoped"]').waitFor();
      assert.equal(
        await page.locator(".topic-badge").first().innerText(),
        "#125",
      );
      assert.equal(
        await page.locator(".topic-card .topic-badge").last().innerText(),
        "#76",
      );
    }

    const viewerFullReads = [];
    await other.evaluate(() => {
      const events = new EventSource("api/subscribe?workload=topics");
      globalThis.pagingObserverFrames = [];
      events.onmessage = ({ data }) =>
        globalThis.pagingObserverFrames.push(JSON.parse(data));
    });
    await other.waitForFunction(() =>
      globalThis.pagingObserverFrames.length >= 1
    );
    const offset = await other.evaluate(() =>
      globalThis.pagingObserverFrames.length
    );
    viewer.on("request", (request) => {
      if (new URL(request.url()).pathname.endsWith("/api/view")) {
        viewerFullReads.push(request.url());
      }
    });

    const commit = viewer.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith("/api/activity/page")
    );
    await more(viewer).click();
    assert.equal((await commit).status(), 200);
    try {
      await Promise.all([cards(viewer, 100), cards(sibling, 100)]);
    } catch (error) {
      const evidence = await Promise.all(
        [viewer, sibling].map((page) =>
          page.evaluate(() => ({
            frames: globalThis.topicPagingFrames,
            rendered: document.querySelectorAll(".topic-card").length,
          }))
        ),
      );
      throw new Error(JSON.stringify(evidence), { cause: error });
    }
    await more(viewer).click();
    await Promise.all([cards(viewer, 125), cards(sibling, 125)]);
    assert.equal(await more(viewer).count(), 0);
    assert.equal(
      await viewer.locator(".topic-card .topic-badge").last().innerText(),
      "#1",
    );
    assert.equal(await other.locator(".topic-card").count(), 50);
    assert.deepEqual(viewerFullReads, []);
    const delivered = await viewer.evaluate(() =>
      globalThis.topicPagingFrames
        .filter(({ kind }) => kind === "snapshot")
        .map(({ paging }) => paging?.shown)
    );
    assert.deepEqual(delivered.slice(-2), [100, 150]);
    assert.equal(
      await other.evaluate(() => globalThis.pagingObserverFrames.length),
      offset,
    );

    await viewer.reload();
    await cards(viewer, 125);
    await fewer(viewer).click();
    await Promise.all([cards(viewer, 50), cards(sibling, 50)]);
    assert.equal(await fewer(viewer).count(), 0);
    assert.equal(await other.locator(".topic-card").count(), 50);
    console.log(
      "Topics paged 50/100/125 in two tabs of one reader, kept the other actor at 50, and reset after reload.",
    );
  } finally {
    await browser.close();
  }
}

run(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
