const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function open(browser, origin, cookie) {
  const context = await browser.newContext();
  const separator = cookie.indexOf("=");
  await context.addCookies([{
    url: origin,
    name: cookie.slice(0, separator),
    value: cookie.slice(separator + 1),
  }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(new URL("/#lunch_poll", origin).href);
  await page.getByRole("heading", {
    name: /^(?:Ranked lunch options|Vote on lunch options)$/,
  }).waitFor();
  return page;
}

function intent(page, action) {
  return page.waitForResponse((response) => {
    const request = response.request();
    return new URL(request.url()).pathname.endsWith("/api/event") &&
      request.postDataJSON()?.action === action;
  });
}

async function click(page, button, action, args, keyboard = false) {
  const response = intent(page, action);
  if (keyboard) await button.press("Enter");
  else await button.click();
  const saved = await response;
  assert.equal(saved.status(), 200);
  assert.deepEqual(saved.request().postDataJSON().args, args);
}

async function recastWhilePending(page, card) {
  const target = card.getByRole("button", { name: "Rule out Noodles" });
  await target.focus();
  await page.evaluate(() => globalThis.scrollTo(0, 160));
  const button = await target.elementHandle();
  const at = () =>
    button.evaluate((element) => {
      const ballot = document.querySelector(".poll-ballot");
      return {
        disabled:
          Array.from(ballot.querySelectorAll("cf-button.vote")).filter((b) =>
            b.disabled
          ).length,
        focused: element.matches(":focus-within"),
        connected: element.isConnected,
        y: element.getBoundingClientRect().top,
        scroll: globalThis.scrollY,
        top: document.querySelector("#content").getBoundingClientRect().top +
          globalThis.scrollY,
        count: ballot.querySelectorAll("[data-option]").length,
      };
    });
  let release;
  const hold = new Promise((resolve) => release = resolve);
  let posts = 0;
  const handler = async (route) => {
    posts++;
    await hold;
    await route.continue();
  };
  await page.route("**/api/event", handler);
  const before = await at();
  const submitted = page.waitForRequest((req) =>
    new URL(req.url()).pathname === "/api/event" &&
    req.postDataJSON().action === "cast"
  );
  const saved = intent(page, "cast");
  let pending, busy;
  try {
    await target.press("Enter");
    await submitted;
    await page.locator('#content[data-view-source="prediction"]').waitFor();
    pending = await at();
    busy = await page.locator("#content").getAttribute("aria-busy");
    await page.keyboard.press("Enter");
  } finally {
    release();
  }
  const response = await saved;
  assert.equal(response.status(), 200);
  assert.deepEqual(response.request().postDataJSON().args, {
    color: "red",
    optionId: "noodles",
  });
  await page.locator('#content[data-view-source="authoritative"]').waitFor();
  await page.getByText("Saved", { exact: true }).waitFor();
  await page.unroute("**/api/event", handler);
  const confirmed = await at();
  assert.ok(before.focused && before.connected && before.scroll > 0);
  assert.equal(before.disabled, 0);
  assert.deepEqual(pending, before);
  assert.deepEqual(confirmed, before);
  assert.equal(busy, "true");
  assert.equal(await page.locator("#content").getAttribute("aria-busy"), null);
  assert.equal(posts, 1);
}

async function denied(page, origin, action, args) {
  const response = await page.request.post(new URL("/api/event", origin).href, {
    data: {
      id: crypto.randomUUID(),
      workload: "lunch_poll",
      action,
      args,
    },
  });
  assert.equal(response.status(), 422);
  assert.equal((await response.json()).error.code, "refused");
}

async function read(page, origin) {
  const result = await page.request.get(
    new URL("/api/view?workload=lunch_poll", origin).href,
  );
  assert.equal(result.status(), 200);
  return result.json();
}

async function check(origin, cookies) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const host = await open(browser, origin, cookies.host);
    const guest = await open(browser, origin, cookies.guest);
    const source = await host.context().newPage();
    await source.goto(new URL("/source/lunch_poll", origin).href);
    const module = "lunch-poll-option-card.child.tsx";
    await source.getByRole("link", { name: module }).click();
    assert.equal(new URL(source.url()).hash, "#" + module);
    assert.equal(await source.locator(":target h2").textContent(), module);
    assert.match(
      await source.locator(":target pre").textContent(),
      /forwardChildPattern/,
    );
    await source.close();
    const noodles = (page) => page.locator('[data-option="noodles"]');
    const hostNoodles = noodles(host);
    const guestNoodles = noodles(guest);
    await hostNoodles.getByText("1 liked · 1 neutral · 0 ruled out").waitFor();
    assert.equal(
      await hostNoodles.getByRole("button", { name: "Like Noodles" })
        .getAttribute("aria-pressed"),
      "true",
    );
    assert.equal(
      await guestNoodles.getByRole("button", { name: "Neutral Noodles" })
        .getAttribute("aria-pressed"),
      "true",
    );

    const announcedHost = (await read(host, origin)).actor.id;
    await denied(guest, origin, "cast", {
      optionId: JSON.stringify([announcedHost, "noodles"]),
      color: "red",
    });
    await denied(guest, origin, "removeOption", { optionId: "noodles" });
    await denied(guest, origin, "logVisit", { optionId: "noodles" });
    assert.equal(
      await guestNoodles.getByRole("button", { name: /Log that we went/ })
        .count(),
      0,
    );

    const originalBallot = await guest.locator(".poll-ballot [data-option]")
      .evaluateAll((cards) => cards.map((card) => card.dataset.option));
    assert.deepEqual(originalBallot, [
      "noodles",
      "salad",
      "tacos",
      "pizza",
      "sushi",
      "dumplings",
      "soup",
      "curry",
      "sandwiches",
      "falafel",
    ]);
    await guest.setViewportSize({ width: 320, height: 760 });
    for (const choice of ["Like", "Neutral", "Rule out"]) {
      const target = guestNoodles.getByRole("button", {
        name: choice + " Noodles",
      });
      const bounds = await target.boundingBox();
      assert.ok(
        bounds && bounds.y < 760 && bounds.x + bounds.width <= 320,
        choice,
      );
    }
    assert.equal(
      await guest.evaluate(() => document.documentElement.scrollWidth),
      320,
    );
    const retained = await guestNoodles.elementHandle();

    await recastWhilePending(guest, guestNoodles);
    await guestNoodles.getByLabel("Rank 10", { exact: true }).waitFor();
    assert.ok(
      await retained.evaluate((element) =>
        element === document.querySelector('[data-option="noodles"]')
      ),
    );
    assert.deepEqual(
      await guest.locator(".poll-ballot [data-option]")
        .evaluateAll((cards) => cards.map((card) => card.dataset.option)),
      originalBallot,
    );
    await hostNoodles.getByText("1 liked · 0 neutral · 1 ruled out").waitFor();
    await click(
      guest,
      guestNoodles.getByRole("button", { name: "Clear my red vote" }),
      "clearMyVote",
      { optionId: "noodles" },
    );
    await hostNoodles.getByText("1 liked · 0 neutral · 0 ruled out").waitFor();
    assert.deepEqual((await read(host, origin)).view.ownVotes, [
      { optionId: "noodles", color: "green" },
    ]);

    await click(
      host,
      hostNoodles.getByRole("button", {
        name: "Log that we went to Noodles (host)",
      }),
      "logVisit",
      { optionId: "noodles" },
    );
    const visits = guest.getByRole("region", { name: "Recent visits" });
    await visits.getByRole("heading", { name: "Noodles" }).waitFor();
    const taco = host.locator('[data-option="tacos"]');
    await taco.getByText("Remove Tacos", { exact: true }).click();
    const remove = taco.getByRole("button", { name: "Yes, remove" });
    await remove.evaluate((button) => button.click());
    await host.locator("#notice").filter({
      hasText: "Activate this control directly with your keyboard or pointer.",
    }).waitFor();
    await taco.waitFor();
    await click(
      host,
      remove,
      "removeOption",
      { optionId: "tacos" },
    );
    await guest.locator('[data-option="tacos"]').waitFor({ state: "detached" });
    const observed = await browser.newPage({
      viewport: { width: 320, height: 760 },
    });
    await observed.goto(new URL("/?plan=lunch_poll&role=reader", origin).href);
    await observed.locator('#content[data-view-source="authoritative"]')
      .waitFor();
    assert.equal(
      await observed.getByRole("button", { name: "Join" }).count(),
      0,
    );
    assert.equal(
      await observed.getByRole("button", { name: /^(Like|Neutral|Rule out) / })
        .count(),
      0,
    );
    assert.equal(
      await observed.getByRole("region", { name: "Poll host" }).count(),
      0,
    );
    const existing = await host.locator(".poll-ballot [data-option]")
      .evaluateAll((cards) => cards.map((card) => card.dataset.option));
    for (const optionId of existing) {
      const response = await host.request.post(
        new URL("/api/event", origin).href,
        {
          data: {
            id: crypto.randomUUID(),
            workload: "lunch_poll",
            action: "removeOption",
            args: { optionId },
          },
        },
      );
      assert.equal(response.status(), 200);
    }
    await observed.getByText("No options yet.", { exact: true }).waitFor();
    await host.getByText("Add the first option in the host controls.", {
      exact: true,
    }).waitFor();
    assert.equal(
      await observed.getByRole("region", { name: "Top choice" }).count(),
      0,
    );
    await observed.close();
  } finally {
    await browser.close();
  }
}

let input = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => input += chunk);
process.stdin.on("end", () => {
  check(process.argv[2], JSON.parse(input)).catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
});
