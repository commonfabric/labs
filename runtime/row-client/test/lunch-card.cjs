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
  await page.getByRole("heading", { name: "Ranked lunch options" }).waitFor();
  return page;
}

function intent(page, action) {
  return page.waitForResponse((response) => {
    const request = response.request();
    return new URL(request.url()).pathname.endsWith("/api/event") &&
      request.postDataJSON()?.action === action;
  });
}

async function click(page, button, action, args) {
  const response = intent(page, action);
  await button.click();
  const saved = await response;
  assert.equal(saved.status(), 200);
  assert.deepEqual(saved.request().postDataJSON().args, args);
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

    await click(
      guest,
      guestNoodles.getByRole("button", { name: "Rule out Noodles" }),
      "cast",
      { color: "red", optionId: "noodles" },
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
