const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const { origin, redCookie, redActor, encoded } = JSON.parse(fs.readFileSync(0));
const room = origin + "/red/fabrichat";
const authority = (page) =>
  page.locator('#content[data-view-source="authoritative"]').waitFor();
const isFirst = (url) => new URL(url).pathname === "/spaces/red/api/first";

function cookie(name, value) {
  return {
    name,
    value,
    domain: new URL(origin).hostname,
    path: "/spaces/red/",
    sameSite: "Strict",
    httpOnly: true,
  };
}

async function scopedBootstrap(browser, scenario) {
  const context = await browser.newContext();
  try {
    if (scenario === "stale") {
      const [name] = redCookie.split("=");
      await context.addCookies([cookie(name, "00".repeat(32))]);
    }
    const seen = [];
    const successful = [];
    const page = await context.newPage();
    page.on("response", (response) => {
      if (isFirst(response.url())) {
        const url = new URL(response.url());
        seen.push([url.searchParams.get("existing"), response.status()]);
        if (response.status() === 200) successful.push(response);
      }
    });
    await page.goto(room + (scenario === "reader" ? "?role=reader" : ""));
    await authority(page);
    assert.deepEqual(
      seen,
      scenario === "reader" ? [[null, 200]] : [["true", 401], [null, 200]],
    );
    const frame = await successful[0].json();
    assert.equal(
      frame.actor.role,
      scenario === "reader" ? "reader" : "writer",
    );
    assert.deepEqual((await context.cookies()).map(({ path }) => path), [
      "/spaces/red/",
    ]);
    if (scenario === "reader") {
      const status = await page.evaluate(async () => {
        const response = await fetch("api/event", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            id: crypto.randomUUID(),
            workload: "fabrichat",
            action: "send",
            args: { text: "Refused probe" },
          }),
        });
        return response.status;
      });
      assert.equal(status, 403);
    } else {
      await page.locator(".chat-composer textarea:enabled").waitFor();
    }
  } finally {
    await context.close();
  }
}

async function navigation(browser) {
  const context = await browser.newContext();
  try {
    await context.addCookies([cookie(...redCookie.split("="))]);
    const page = await context.newPage();
    await page.addInitScript(() => {
      globalThis.firstFetches = [];
      const fetch = globalThis.fetch;
      globalThis.fetch = (input, ...args) => {
        const url = new URL(input, document.baseURI);
        if (url.pathname.endsWith("/api/first")) {
          globalThis.firstFetches.push(url.searchParams.has("existing"));
        }
        return fetch(input, ...args);
      };
    });
    await page.goto(room);
    await authority(page);
    assert.deepEqual(await page.evaluate(() => firstFetches), [true]);

    await page.goto(origin + "/red/lunch_poll");
    await page.getByRole("heading", { name: "View unavailable" }).waitFor();
    assert.deepEqual(await page.evaluate(() => firstFetches), []);

    await page.goto(origin + "/red/" + encoded);
    await authority(page);
    await page.getByRole("heading", { name: "Lunch Poll" }).waitFor();
    assert.deepEqual(await page.evaluate(() => firstFetches), [false]);

    await page.goBack();
    await page.getByRole("heading", { name: "View unavailable" }).waitFor();
    const fresh = page.waitForResponse((response) =>
      isFirst(response.url()) &&
      !new URL(response.url()).searchParams.has("existing")
    );
    await page.goBack();
    assert.equal((await (await fresh).json()).actor.id, redActor);
    await authority(page);
    assert.deepEqual(await page.evaluate(() => firstFetches), [false]);
  } finally {
    await context.close();
  }
}

async function reconnect(browser) {
  const context = await browser.newContext();
  try {
    await context.addCookies([cookie(...redCookie.split("="))]);
    const page = await context.newPage();
    await page.addInitScript(() => {
      const fetch = globalThis.fetch;
      const released = new Promise((resolve) => {
        globalThis.releaseFirstPreload = resolve;
      });
      globalThis.firstFetches = [];
      globalThis.fetch = async (input, ...args) => {
        const url = new URL(input, document.baseURI);
        const first = url.pathname.endsWith("/api/first");
        const existing = first && url.searchParams.has("existing");
        if (first) globalThis.firstFetches.push(existing);
        const response = await fetch(input, ...args);
        if (existing) {
          globalThis.firstPreloadHeld = true;
          await released;
        }
        return response;
      };
    });
    await page.goto(room);
    await page.waitForFunction(() => globalThis.firstPreloadHeld);
    await context.setOffline(true);
    await page.waitForFunction(() => !navigator.onLine);
    const fresh = page.waitForResponse((response) =>
      isFirst(response.url()) &&
      !new URL(response.url()).searchParams.has("existing")
    );
    await context.setOffline(false);
    assert.equal((await (await fresh).json()).actor.id, redActor);
    await page.evaluate(() => globalThis.releaseFirstPreload());
    await authority(page);
    assert.deepEqual(await page.evaluate(() => firstFetches), [true, false]);
  } finally {
    await context.close();
  }
}

(async () => {
  const browser = await chromium.launch({
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    for (const scenario of ["fresh", "stale", "reader"]) {
      await scopedBootstrap(browser, scenario);
    }
    await navigation(browser);
    await reconnect(browser);
  } finally {
    await browser.close();
  }
  console.log(
    "Scoped bootstrap, canonical navigation, Back and reconnect passed",
  );
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
