const assert = require("node:assert/strict");
const { chromium } = require("playwright");

const authority = (page) =>
  page.locator('#content[data-view-source="authoritative"]').waitFor();
const headline = (page, name) =>
  page.getByRole("heading", { name, exact: true });
const notice = (page, message) =>
  page.locator("#notice.error").filter({ hasText: message });
const topicHeading = (page, title) =>
  page.locator(".topic-detail h2").filter({ hasText: title });
const card = (page, name) =>
  page.locator(".topic-card").getByRole("link", { name, exact: true });

async function checkTopics(page, origin, space) {
  await page.goto(`${origin}/${space}/top/1`);
  try {
    await topicHeading(page, `${space} path topic 1`).waitFor();
  } catch (error) {
    throw new Error(await page.locator("main").innerText(), { cause: error });
  }
  const coldRequests = [];
  const recordCold = (request) => coldRequests.push(new URL(request.url()));
  page.on("request", recordCold);
  const response = await page.reload();
  const frame = (await response.text()).match(
    /<script type="application\/json" id="row-first-document">([^<]*)<\/script>/,
  );
  if (space === "default") {
    assert.equal(JSON.parse(frame[1]).frame.itemDetail.item.key, "[1]");
  } else {
    // A named-space alias sits outside the session cookie's path.
    assert.equal(frame, null);
  }
  await topicHeading(page, `${space} path topic 1`).waitFor();
  await page.locator('#connection[data-transport="scoped"]').waitFor();
  page.off("request", recordCold);
  assert.equal(
    coldRequests.some((url) => url.pathname.endsWith("/api/first")),
    space !== "default",
  );
  assert.equal(
    coldRequests.some((url) => url.pathname.endsWith("/api/item")),
    false,
  );
  const shellRequests = [];
  const recordNavigation = (request) => {
    const path = new URL(request.url()).pathname;
    if (
      request.isNavigationRequest() || /\/api\/(first|subscribe)$/.test(path)
    ) {
      shellRequests.push(path);
    }
  };
  page.on("request", recordNavigation);
  const back = page.getByRole("link", { name: "Back to board" });
  await back.click();
  await card(page, `#2 ${space} path topic 2`).waitFor();
  assert.equal(new URL(page.url()).pathname, `/${space}/topics`);
  await card(page, `#2 ${space} path topic 2`).click();
  await page.waitForURL(`${origin}/${space}/top/2`);
  await topicHeading(page, `${space} path topic 2`).waitFor();
  await page.goBack();
  await card(page, `#2 ${space} path topic 2`).waitFor();
  assert.equal(new URL(page.url()).pathname, `/${space}/topics`);
  page.off("request", recordNavigation);
  assert.deepEqual(shellRequests, [], "A topic link restarted the board");
}

async function run(origin, mode) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const page = await browser.newPage();
    if (mode === "launch") {
      await page.goto(origin);
      await authority(page);
      await headline(page, "Routed checklist").waitFor();
      assert.equal(
        await page.locator("#description").textContent(),
        'Open "tasks" & <notes>.',
      );
      assert.equal(
        await page.locator("#pattern-source").getAttribute("href"),
        "./source/route-checklist",
      );
      await page.getByRole("navigation", { name: "Workspace" }).getByRole(
        "link",
        { name: "Lunch Poll" },
      ).click();
      await authority(page);
      await headline(page, "Lunch Poll").waitFor();
      await page.goBack();
      await authority(page);
      await headline(page, "Routed checklist").waitFor();
      assert.equal(
        await page.locator("#description").textContent(),
        'Open "tasks" & <notes>.',
      );
      return;
    }
    page.on("pageerror", (error) => console.error(error));
    page.setDefaultTimeout(8000);
    const name = mode === "single" ? "default" : "red";
    const base = mode === "single" ? "/" : "/spaces/red/";
    const requests = [];
    page.on(
      "request",
      (request) => requests.push(new URL(request.url()).pathname),
    );
    await page.goto(origin + base + "#topics");
    await authority(page);
    assert.equal(requests.includes(base + "src/address.js"), false);
    requests.length = 0;
    await checkTopics(page, origin, name);
    assert.equal(requests.includes(base + "api/first"), mode === "named");
    assert.ok(requests.includes(base + "api/item"));
    assert.ok(requests.includes(base + "src/address.js"));
    if (mode === "named") {
      assert.equal(requests.some((path) => path.startsWith("/api/")), false);
    }

    await page.goto(`${origin}/${name}/route-checklist`);
    await authority(page);
    await headline(page, "Routed checklist").waitFor();
    const summary = page.getByRole("link", { name: "Summary", exact: true });
    assert.equal(await summary.count(), 0);
    await page.locator("cf-input[name=title]").locator("input").fill(
      "Path checklist item",
    );
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await page.getByText("Path checklist item", { exact: true }).waitFor();
    await summary.click();
    await headline(page, "Checklist summary").waitFor();
    assert.equal(new URL(page.url()).search, "?tab=summary");
    assert.equal(await summary.getAttribute("aria-current"), "page");
    await page.goBack();
    await headline(page, "Shared checklist").waitFor();
    await page.goForward();
    await headline(page, "Checklist summary").waitFor();
    await page.reload();
    await headline(page, "Checklist summary").waitFor();
    await page.goto(origin + base + "#route-checklist?tab=summary");
    await headline(page, "Checklist summary").waitFor();
    await page.getByRole("link", { name: "Items", exact: true }).click();
    await page.getByText("Path checklist item", { exact: true }).waitFor();
    await page.goBack();
    await headline(page, "Checklist summary").waitFor();
    await page.goForward();
    await page.getByText("Path checklist item", { exact: true }).waitFor();

    await page.goto(`${origin}/${name}/home`);
    const spaces = page.getByRole("region", { name: "Spaces" });
    const favorites = page.getByRole("link", {
      name: "Favorites",
      exact: true,
    });
    await spaces.waitFor();
    assert.equal(
      new URL(await favorites.getAttribute("href"), page.url()).pathname,
      "/" + name + "/home",
    );
    const homeRequests = [];
    const countHomeRequests = (request) => {
      if (
        request.isNavigationRequest() ||
        new URL(request.url()).pathname.endsWith("/api/first")
      ) {
        homeRequests.push(request.url());
      }
    };
    page.on("request", countHomeRequests);
    await favorites.click();
    await page.getByRole("region", { name: "Favorites" }).waitFor();
    assert.equal(new URL(page.url()).search, "?tab=favorites");
    await page.goBack();
    await spaces.waitFor();
    page.off("request", countHomeRequests);
    assert.deepEqual(homeRequests, []);
    await page.getByLabel("Private room name").fill("Path owner room");
    await page.getByRole("button", { name: "Create private room" }).click();
    await headline(page, "Path owner room").waitFor();
    const room = page.locator(".room").filter({
      has: headline(page, "Path owner room"),
    });
    const roomLink = room.getByRole("link", { name: "Open room" });
    const privatePath =
      new URL(await roomLink.getAttribute("href"), origin).pathname;
    assert.ok(privatePath.startsWith("/" + name + "/fabrichat/cfrow1-"));
    await room.getByRole("button", { name: "Add Path owner room to favorites" })
      .click();
    await favorites.click();
    await page.getByRole("region", { name: "Favorites" })
      .getByRole("heading", { name: "Path owner room" }).waitFor();
    await page.goBack();
    await roomLink.click();
    await page.getByLabel("Message Path owner room").fill("Owner-only address");
    await page.getByRole("button", { name: "Send message" }).click();
    await page.getByText("Owner-only address", { exact: true }).waitFor();
    await page.reload();
    await page.getByText("Owner-only address", { exact: true }).waitFor();

    const outsider = await browser.newPage();
    outsider.setDefaultTimeout(8000);
    await outsider.goto(origin + base + "#home");
    await authority(outsider);
    await outsider.getByRole("link", { name: "Favorites", exact: true })
      .click();
    const deniedFavorites = outsider.getByRole("region", { name: "Favorites" });
    await deniedFavorites.getByText("No favorites yet.").waitFor();
    assert.equal(
      await deniedFavorites.getByRole("link", { name: "Open room" }).count(),
      0,
    );
    assert.equal(
      await outsider.getByRole("region", { name: "Spaces" }).count(),
      0,
    );
    const deniedFavorite = await outsider.request.post(
      origin + base + "api/event",
      {
        data: {
          workload: "home",
          id: crypto.randomUUID(),
          action: "addFavorite",
          args: { roomId: privatePath.split("/").at(-1) },
        },
      },
    );
    assert.equal(deniedFavorite.status(), 422);
    await deniedFavorites.getByText("No favorites yet.").waitFor();
    await outsider.goto(origin + privatePath);
    await notice(outsider, "Unknown instance").waitFor();
    assert.equal(
      await outsider.getByText("Owner-only address", { exact: true }).count(),
      0,
    );

    for (
      const suffix of ["/top/00", "/top/1/comments/7", "/fabrichat//general"]
    ) {
      await page.goto(origin + "/" + name + suffix);
      await notice(page, "Unknown view").waitFor();
      assert.equal(await headline(page, "View unavailable").count(), 1);
    }
    await page.goto(`${origin}/${name}/top/2884`);
    await page.getByText("Unknown topic", { exact: true }).waitFor();

    if (mode === "named") {
      await checkTopics(page, origin, "blue");
      await page.goto(origin + "/blue" + privatePath.slice("/red".length));
      await notice(page, "Unknown instance").waitFor();
      await page.goto(origin + "/blue/route-checklist");
      await notice(page, "Unknown workload").waitFor();
      const cookies = await page.context().cookies();
      assert.equal(
        cookies.filter(({ path }) => path === "/spaces/red/").length,
        1,
      );
      assert.equal(
        cookies.filter(({ path }) => path === "/spaces/blue/").length,
        1,
      );
    }
    assert.equal(
      (await page.request.get(origin + "/unknown-space/top/1")).status(),
      404,
    );
    console.log(
      `Loaded ${mode} Fabric paths, admitted room links, and Back/reload with scoped APIs.`,
    );
  } finally {
    await browser.close();
  }
}

run(process.argv[2], process.argv[3]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
