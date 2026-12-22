/** Drives a fresh two-principal development build through headless Chrome. */

import { expect } from "@std/expect";

// deno-lint-ignore no-external-import -- Match the row client's Playwright pin for this standalone probe.
import { chromium, type Page } from "npm:playwright-core@1.66.1";

const origin = Deno.args[0];
if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(origin)) {
  throw new Error("Supply the loopback origin of a fresh development build");
}

const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: ["--use-mock-keychain", "--password-store=basic"],
});
const errors: string[] = [];

/** Starts a separate browser context and checks that it is an empty poll. */
async function openPoll(viewer: number) {
  const page = await browser.newPage({ viewport: { width: 850, height: 800 } });
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("websocket", (socket) => {
    socket.on("close", () => errors.push("Unexpected disconnect"));
    socket.on("socketerror", (error) => errors.push(String(error)));
  });
  await page.goto(origin + "/?viewer=" + viewer);
  await page.locator("body[data-ready]").waitFor();
  await page.getByText("First to join becomes the host.").waitFor();
  await page.getByText("No options yet").waitFor();
  const font = await page.locator("h2").evaluate((heading) =>
    getComputedStyle(heading).fontFamily
  );
  expect(font).toBe('"Avenir Next", system-ui, -apple-system, sans-serif');
  expect(
    await page.locator("header svg").evaluate((icon) =>
      icon.namespaceURI === "http://www.w3.org/2000/svg" &&
      icon.getBoundingClientRect().width === 44
    ),
  ).toBe(true);
  return page;
}

function button(page: Page, name: string) {
  return page.getByRole("button", { name, exact: true });
}

function noodles(page: Page) {
  return page.locator('article[title="Noodles"]');
}

/** Checks the CSS targets and the painted widths once the animation ends. */
async function checkBar(
  page: Page,
  expected: [number, number, number],
  option = "Noodles",
) {
  const track = page.getByRole("img", {
    name: "Vote distribution for " + option,
    exact: true,
  });
  const bars = await track.evaluate(async (element) => {
    await Promise.all(
      element.getAnimations({ subtree: true }).map((a) => a.finished),
    );
    const width = element.getBoundingClientRect().width;
    return Array.from(element.children, (wrapper) => {
      const bar = wrapper.firstElementChild!;
      const style = getComputedStyle(bar);
      return {
        target: wrapper instanceof HTMLElement ? wrapper.style.width : "",
        percent: 100 * bar.getBoundingClientRect().width / width,
        color: style.backgroundColor,
        transition: style.transitionProperty,
        duration: style.transitionDuration,
      };
    });
  });
  expect(bars.map((bar) => bar.color)).toEqual([
    "rgb(47, 138, 100)",
    "rgb(212, 168, 47)",
    "rgb(163, 59, 53)",
  ]);
  for (const [index, bar] of bars.entries()) {
    expect(bar.target).toBe(expected[index] + "%");
    expect(bar.percent).toBeCloseTo(expected[index], 1);
    expect(bar.transition).toBe("width");
    expect(bar.duration).toBe("0.24s");
  }
}

/** Checks the roster as seen by this viewer and the active rating's styling. */
async function checkCards(page: Page, viewer: string) {
  const roster = page.locator("header [title]");
  expect(await roster.count()).toBe(2);
  expect(await roster.filter({ hasText: "· you" }).getAttribute("title")).toBe(
    viewer,
  );
  const card = noodles(page);
  expect(await card.evaluate((element) => getComputedStyle(element).boxShadow))
    .not.toBe("none");
  const pressed = card.locator('[aria-pressed="true"]');
  expect(await pressed.count()).toBe(1);
  expect(await pressed.evaluate((button) => getComputedStyle(button).cursor))
    .toBe("pointer");
}

try {
  const [alice, bob] = await Promise.all([openPoll(0), openPoll(1)]);
  const viewers = await Promise.all(
    [alice, bob].map((page) =>
      page.getByLabel("Development identity").inputValue()
    ),
  );
  expect(new Set(viewers).size).toBe(2);
  for (const viewer of viewers) expect(viewer).toMatch(/^did:key:/);

  const join = "Join the poll with your profile";
  await button(alice, join).click();
  const title = alice.locator('cf-input[aria-label="Option title"] input');
  await title.fill("Noodles");
  await title.press("Enter");
  await noodles(bob).waitFor();
  expect(await title.inputValue()).toBe("");
  expect(await button(bob, "Love it").count()).toBe(0);
  await title.fill("Sushi");
  await button(alice, "Add").click();
  await alice.locator('article[title="Sushi"]').getByText("#2").waitFor();
  expect(await title.inputValue()).toBe("");
  await checkBar(alice, [0, 0, 0]);
  const transitions = await bob.evaluateHandle(() => {
    const widths: string[] = [];
    document.addEventListener("transitionrun", (event) => {
      if (
        event.propertyName === "width" && event.target instanceof HTMLElement
      ) {
        const track = event.target.closest('[role="img"]');
        if (track) widths.push(track.getAttribute("aria-label") ?? "");
      }
    });
    return widths;
  });
  await noodles(alice).getByLabel("Love it").click();
  await bob.getByText(/1 vote today/).waitFor();
  await checkBar(bob, [100, 0, 0]);
  expect(await transitions.jsonValue()).toContain(
    "Vote distribution for Noodles",
  );
  await transitions.dispose();
  await button(bob, join).click();
  await noodles(bob).getByLabel("Okay with it").click();
  for (const [index, page] of [alice, bob].entries()) {
    await page.getByText(/2 votes today/).waitFor();
    await page.getByText(/1 love it · 1 okay with it/).waitFor();
    expect(await page.getByText(/\(50%\)/).count()).toBe(2);
    await checkCards(page, viewers[index]);
    await checkBar(page, [50, 50, 0]);
    await checkBar(page, [0, 0, 0], "Sushi");
  }
  const captures = Deno.args[1];
  const poll = alice.locator("section");
  if (captures) await poll.screenshot({ path: captures + "/desktop.png" });
  await alice.setViewportSize({ width: 390, height: 840 });
  await checkBar(alice, [50, 50, 0]);
  expect(
    await poll.evaluate((element) =>
      element.scrollWidth <= element.clientWidth
    ),
  ).toBe(true);
  if (captures) await poll.screenshot({ path: captures + "/mobile.png" });
  await noodles(bob).getByLabel("Veto").click();
  await noodles(alice).getByText("#2").waitFor();
  for (const page of [alice, bob]) await checkBar(page, [50, 0, 50]);
  await noodles(bob).getByLabel("Clear my red vote").click();
  await alice.getByText(/1 vote today/).waitFor();
  for (const page of [alice, bob]) await checkBar(page, [100, 0, 0]);
  await noodles(alice).getByLabel("Log that we went here (host)").click();
  await bob.getByText(/LUNCH STATS/).waitFor();
  const date = await alice.locator("header strong").innerText();
  expect(date).toMatch(/^\d{4}-\d{2}-\d{2} UTC$/);
  await bob.getByText(date.slice(0, 10), { exact: true }).waitFor();
  await alice.locator('cf-input[aria-label="Visited place"] input').fill(
    "Noodles",
  );
  await alice.locator('input[type="date"]').fill("2026-01-08");
  await button(alice, "Log visit").click();
  await bob.getByText("2026-01-08", { exact: true }).waitFor();
  await bob.getByText(/2×.*🟢 2/).waitFor();
  await button(bob, "Take over hosting").click();
  await button(alice, "Take over hosting").waitFor();
  expect(await button(alice, "Add").count()).toBe(0);
  await button(bob, "Add").waitFor();
  await bob.locator("summary").filter({ hasText: "Reset votes" }).click();
  await button(bob, "Yes, reset").click();
  await alice.getByText(/0 votes today/).waitFor();
  for (const page of [alice, bob]) await checkBar(page, [0, 0, 0]);
  expect(await alice.getByText("TOP CHOICE").count()).toBe(0);
  await alice.getByText(/2×.*🟢 2/).waitFor();
  await button(bob, "Delete this visit (host)").first().click();
  await alice.getByText(/1×.*🟢 1/).waitFor();
  await bob.locator("summary").filter({ hasText: "clear all" }).click();
  await button(bob, "Clear all").click();
  await alice.getByText(/LUNCH STATS/).waitFor({ state: "detached" });
  await noodles(bob).getByLabel("Love it").click();
  await alice.getByText(/1 vote today/).waitFor();
  await noodles(bob).locator("summary").click();
  await button(bob, "Yes, remove").click();
  await noodles(alice).waitFor({ state: "detached" });
  await alice.getByText(/0 votes today/).waitFor();
  await alice.locator('article[title="Sushi"]').getByText("#1").waitFor();
  expect(errors).toEqual([]);
  console.log(
    "Both viewers passed the roster, styling, vote bars, visits, takeover, reset and removal checks with no errors.",
  );
} finally {
  await browser.close();
}
