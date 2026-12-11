const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { chromium } = require("playwright");

const { owner, peer, today, longTitle } = JSON.parse(
  fs.readFileSync(0, "utf8"),
);
const origin = process.argv[2];
const output = process.env.ROW_LUNCH_HISTORY_ARTIFACTS;
const calendar = new Date(today + "T00:00:00Z").getTime() - 2 * 86_400_000;
const date = new Date(calendar).toISOString().slice(0, 10);
const label = new Intl.DateTimeFormat("en-US", {
  dateStyle: "medium",
  timeZone: "UTC",
}).format(calendar);

async function open(browser, cookie, timezoneId) {
  const context = await browser.newContext({ timezoneId });
  const [name, value] = cookie.split("=");
  await context.addCookies([{ name, value, url: origin }]);
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(new URL("/#lunch_poll", origin).href);
  await page.locator('#content[data-view-source="authoritative"]').waitFor();
  return page;
}

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const host = await open(browser, owner, "America/Los_Angeles");
    const watching = await open(browser, peer, "Pacific/Auckland");
    const form = host.locator(".poll-backdate");
    const field = form.getByLabel("Visit date");
    await field.waitFor();
    assert.equal(await field.getAttribute("max"), today);
    assert.equal(await watching.locator(".poll-backdate").count(), 0);
    await form.getByLabel("Restaurant").selectOption("pizza");
    await field.fill(date);
    const sent = host.waitForResponse((response) =>
      response.request().postDataJSON()?.action === "logVisitOn"
    );
    await form.getByRole("button", { name: "Record dated visit" }).press(
      "Enter",
    );
    const reply = await sent;
    assert.equal(reply.status(), 200);
    assert.deepEqual(reply.request().postDataJSON().args, {
      optionId: "pizza",
      day: calendar / 86_400_000,
    });
    for (const page of [host, watching]) {
      const recent = page.getByRole("region", { name: "Recent visits" });
      await recent.getByText(label, { exact: true }).waitFor();
      const oldest = recent.locator("li").last();
      const oldestDay = Number(
        await oldest.locator("[data-visit-day]")
          .getAttribute("data-visit-day"),
      );
      assert.ok(oldestDay < calendar / 86_400_000);
      await page.getByRole("region", { name: "Lunch stats" }).getByText("Pizza")
        .waitFor();
    }
    await host.getByText("Saved", { exact: true }).waitFor();
    const participants = watching.getByRole("list", {
      name: "Participants",
      exact: true,
    });
    const riley = participants.getByText("Riley", { exact: true });
    const retainedName = await riley.elementHandle();
    const duplicate = await browser.newPage();
    await duplicate.goto(new URL("/#lunch_poll", origin).href);
    const join = duplicate.locator(".poll-join");
    await join.getByRole("textbox").fill("Morgan");
    await join.getByRole("button", { name: "Join", exact: true }).click();
    const morgan = participants.getByText("Morgan", { exact: true });
    await morgan.nth(1).waitFor();
    assert.equal(await morgan.count(), 2);
    assert.equal(
      await riley.evaluate((node, before) => node === before, retainedName),
      true,
    );
    await retainedName.dispose();
    const view = await watching.request.get(
      new URL("/api/view?workload=lunch_poll", origin).href,
    );
    const published = (await view.json()).view.participants;
    assert.deepEqual(
      published.map((row) => Object.keys(row)),
      [["name"], ["name"], ["name"]],
    );

    assert.equal(await field.inputValue(), "");
    await host.setViewportSize({ width: 390, height: 650 });
    const ballot = host.locator(".poll-ballot");
    const pizza = ballot.locator('[data-option="pizza"]');
    const geometry = () =>
      pizza.evaluate((card) => {
        const y = (element) =>
          element.getBoundingClientRect().top + globalThis.scrollY;
        return {
          ballot: y(card.closest(".poll-ballot")),
          tallyHeight:
            document.querySelector(".poll-leader").getBoundingClientRect()
              .height,
          cardHeight: card.getBoundingClientRect().height,
          controls: Array.from(card.querySelectorAll("cf-button.vote"), y),
          clearHeight:
            card.querySelector(".poll-clear-slot").getBoundingClientRect()
              .height,
        };
      });
    const pollMeta = host.locator(".poll-meta");
    const confirmedDay = await pollMeta.locator("[data-poll-period]")
      .innerText();
    assert.match(confirmedDay, /Asia\/Tokyo$/);
    assert.match(await pollMeta.innerText(), /0 votes today$/);
    const neutral = host.getByRole("heading", { name: "No votes yet" });
    const winner = host.getByRole("region", { name: "Top choice" });
    await neutral.waitFor();
    const before = await geometry();
    assert.equal(before.controls.length, 3);
    for (
      const [button, action, heading] of [
        [
          pizza.getByRole("button", { name: "Like Pizza" }),
          "cast",
          winner.getByRole("heading", { name: "Pizza", exact: true }),
        ],
        [
          pizza.getByRole("button", { name: "Clear my green vote" }),
          "clearMyVote",
          neutral,
        ],
        [
          ballot.getByRole("button", {
            name: "Like " + longTitle,
            exact: true,
          }),
          "cast",
          winner.getByRole("heading", { name: longTitle, exact: true }),
        ],
      ]
    ) {
      let sendVote;
      const voteReleased = new Promise((resolve) => sendVote = resolve);
      const hold = async (route) => {
        if (route.request().postDataJSON()?.action === action) {
          await voteReleased;
        }
        await route.continue();
      };
      await host.route("**/api/event", hold);
      try {
        await button.press("Enter");
        await host.locator('#content[data-view-source="prediction"]').waitFor();
        assert.ok(
          Number(
            await host.locator("#content")
              .getAttribute("data-wasm-evaluations"),
          ) > 0,
        );
        await heading.waitFor();
        assert.equal(
          await pollMeta.locator("[data-poll-period]").innerText(),
          confirmedDay,
        );
        assert.equal(await field.getAttribute("max"), today);
        assert.match(
          await pollMeta.innerText(),
          action === "cast" ? /1 vote today$/ : /0 votes today$/,
        );
        assert.deepEqual(await geometry(), before);
        await host.getByRole("region", { name: "Lunch stats" }).getByText(
          "Pizza",
        ).waitFor();
      } finally {
        sendVote();
      }
      await host.locator('#content[data-view-source="authoritative"]')
        .waitFor();
      await host.getByText("Saved", { exact: true }).waitFor();
      assert.deepEqual(await geometry(), before);
      await host.unroute("**/api/event", hold);
    }
    assert.ok(
      await winner.getByRole("heading", { name: longTitle, exact: true })
        .evaluate((heading) => heading.scrollWidth > heading.clientWidth),
    );
    if (output) {
      for (
        const [width, height, screen] of [
          [390, 844, "phone"],
          [1280, 900, "desktop"],
        ]
      ) {
        await host.setViewportSize({ width, height });
        await host.getByRole("region", { name: "Lunch stats" })
          .scrollIntoViewIfNeeded();
        await host.screenshot({
          path: path.join(output, "lunch-stats-" + screen + ".png"),
        });
        await form.scrollIntoViewIfNeeded();
        await host.screenshot({
          path: path.join(output, "lunch-visit-host-" + screen + ".png"),
        });
      }
    }
    console.log(
      "Two browser timezones agree on the dated visit and cumulative history",
    );
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
