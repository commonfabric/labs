/** Exercises a loopback Topics board with two development principals. */

import { expect } from "@std/expect";
// deno-lint-ignore no-external-import -- Matches the row client's pinned Chrome driver without a workspace manifest change.
import { chromium, type Page } from "npm:playwright-core@1.66.1";

import { when } from "./time.ts";

const [origin, mode, snapshot] = Deno.args;
const screenshots = mode === "--snapshot" ? undefined : mode;
if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(origin)) {
  throw new Error("Pass the fresh development shell's loopback origin.");
}

// A complete Gregorian cycle includes the leap and non-leap centuries.
for (let day = 0; day < 146097; day++) {
  const seconds = day * 86400 + (day * 97) % 86400;
  const date = new Date(seconds * 1000).toUTCString();
  const expected = date.slice(8, 11) + " " + date.slice(5, 7) + ", " +
    date.slice(17, 22) + " UTC";
  if (when(seconds) !== expected) {
    throw new Error("Incorrect UTC caption for " + date);
  }
}

const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: ["--use-mock-keychain", "--password-store=basic"],
});
const errors: string[] = [];
const pages: Page[] = [];

/** Waits for worker adoption before editing the prerendered controls. */
async function open(viewer: number) {
  console.log("Opening", viewer);
  const page = await browser.newPage({ viewport: { width: 960, height: 980 } });
  pages.push(page);
  page.setDefaultTimeout(15000);
  // Opening the checkpoint also loads the imported board on a cold server.
  if (mode === "--snapshot") page.setDefaultNavigationTimeout(120000);
  page.on("pageerror", (err) => errors.push(err.message));
  page.on("console", (m) => {
    if (m.type() === "error" || m.text() === "Action refused") {
      errors.push(m.text());
    }
  });
  page.on("websocket", (ws) => {
    ws.on("close", () => errors.push("Disconnected"));
    ws.on("socketerror", (error) => errors.push(String(error)));
  });
  await page.goto(origin + "/?viewer=" + viewer);
  await page.locator("body[data-ready]").waitFor();
  await page.getByRole("heading", { name: "Topics", exact: true }).waitFor();
  return page;
}

const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
const field = (page: Page, name: string) =>
  page.locator(`[aria-label="${name}"] input,[aria-label="${name}"] textarea`);
const card = (page: Page, title: string) =>
  page.locator("article").filter({ hasText: title });

/** Waits for the new member to reach the board. */
async function file(page: Page, title: string) {
  await field(page, "Title").fill(title);
  await button(page, "Start").click();
  await card(page, title).waitFor();
}

/** Measures only the pattern, excluding the host's principal switcher. */
async function capture(page: Page, name: string) {
  const board = page.locator("section").first();
  const dimensions = await board.evaluate((
    node,
  ) => [node.clientWidth, node.scrollWidth]);
  console.log(name, dimensions);
  expect(dimensions[1]).toBe(dimensions[0]);
  if (screenshots) {
    await board.screenshot({ path: screenshots + "/" + name + ".png" });
  }
}

/** Checks the imported filing order, live window and a real reference pair. */
async function checkSnapshot(a: Page, b: Page) {
  for (const page of [a, b]) {
    await page.locator("header").filter({ hasText: "4222 topics" }).waitFor();
    if (await button(page, "Show fewer").isVisible()) {
      await button(page, "Show fewer").click();
      await page.locator("article").nth(50).waitFor({ state: "detached" });
    }
    expect(await page.locator("article").count()).toBe(50);
  }
  await button(a, "First filed").click();
  const cards = a.locator("article");
  await cards.first().locator("span").filter({ hasText: /^1$/ }).waitFor();
  await button(a, "Show more…").click();
  await cards.nth(99).waitFor();
  expect(await b.locator("article").count()).toBe(50);
  await button(a, "Show fewer").click();
  await cards.nth(50).waitFor({ state: "detached" });
  await cards.nth(2).getByRole("button", { name: "Open" }).click();
  await button(a, "Remove link").first().waitFor();
  await a.getByRole("button", { name: /^#389 / }).click();
  await a.getByRole("button", { name: /^#3 / }).click();
  await button(a, "← Topics").click();
  await cards.first().getByRole("button", { name: "Open" }).click();
  await a.locator("article cf-markdown").waitFor();
  await button(a, "Remove comment").first().waitFor();
  await field(b, "Search").fill("sqlite");
  await b.getByText("Matches by relevance · title and body").waitFor();
  await b.locator("article").first().filter({ hasText: /sqlite/i }).waitFor();
  expect(await a.locator("article h2").count()).toBe(1);
  if (snapshot) await checkLongText(b, snapshot);
  return "4,222 imported topics, paging, links, references, thread and search";
}

/** Checks the document tail and a continuation on the largest thread by text. */
async function checkLongText(page: Page, path: string) {
  const { topics }: {
    topics: { numericId: number; title: string; body: string }[];
  } = JSON.parse(await Deno.readTextFile(path));
  const topic = topics.find((t) => t.numericId === 3788);
  if (!topic) throw new Error("Missing long document fixture.");
  const words = topic.title.match(/[A-Za-z0-9]+/g) ?? [];
  const needle = words.sort((a, b) => b.length - a.length).slice(0, 3).join(
    " ",
  );
  await field(page, "Search").fill(needle);
  const target = page.locator("article").filter({
    has: page.locator("span").filter({ hasText: /^3788$/ }),
  });
  await target.getByRole("button").click();
  await button(page, "Next section").click();
  await button(page, "Previous section").waitFor();
  await button(page, "Next section").click();
  await button(page, "Next section").waitFor({ state: "detached" });
  expect(
    (await page.locator("article").innerText()).includes(topic.body.slice(-60)),
  ).toBe(true);
  await button(page, "Continue reading").first().click();
  await button(page, "Next part").click();
  await button(page, "Previous part").waitFor();
  console.log("Verified long document and reply sections");
}

/** Runs the chosen scenario with separate browser storage for each viewer. */
async function exercise() {
  const a = await open(0), b = await open(1);
  expect(await a.locator("select").inputValue()).not.toEqual(
    await b.locator("select").inputValue(),
  );
  if (mode === "--snapshot") return await checkSnapshot(a, b);
  const click = async (name: string) => await button(a, name).click();
  const fill = async (name: string, text: string) =>
    await field(a, name).fill(text);
  const visible = async (text: string) =>
    await a.getByText(text, { exact: true }).waitFor();
  const board = a.locator("section").first();
  const theme = await board.evaluate((node) => {
    const style = getComputedStyle(node);
    return [style.fontFamily, style.backgroundColor, style.boxShadow];
  });
  expect(theme[0]).toContain("Iowan Old Style");
  expect(theme[1]).toEqual("rgb(253, 252, 248)");
  expect(theme[2]).not.toEqual("none");
  await visible("No topics yet. Start the first one below.");
  await fill("Agent name", "");
  await visible("Enter an agent name to sign your changes.");
  await fill("Agent name", "Sol");
  await fill("Title", "   ");
  await visible("A topic needs a title.");
  await file(a, "Garden meeting");
  await card(b, "Garden meeting").waitFor();
  expect(await a.locator("article time").innerText()).toMatch(
    /^[A-Z][a-z]{2} \d{2}, \d{2}:\d{2} UTC$/,
  );
  expect(
    await button(a, "Open").evaluate((node) => getComputedStyle(node).cursor),
  ).toEqual("pointer");
  await click("Open");
  await click("Edit title");
  await button(a, "Save").waitFor();
  expect(await field(a, "Edit title").inputValue()).toEqual("Garden meeting");
  await fill("Edit title", "Discard this");
  await click("Close editor");
  await visible("Garden meeting");
  await click("Edit title");
  await fill("Edit title", "Garden plans");
  await click("Save");
  await card(b, "Garden plans").waitFor();
  await click("Close editor");
  await click("Edit body");
  const body = "Bring **basil** and mint.\n\n- Meet at the greenhouse at noon.";
  expect(await field(a, "Body").evaluate((node) => node.getAttribute("rows")))
    .toBe("3");
  await fill("Body", body);
  await click("Save");
  await card(b, "greenhouse").waitFor();
  expect(await a.locator("article cf-markdown strong").innerText()).toBe(
    "basil",
  );
  expect(await a.locator("article cf-markdown ul li").innerText()).toBe(
    "Meet at the greenhouse at noon.",
  );
  await click("Close editor");
  await click("Edit body");
  await button(a, "Save").waitFor();
  // The control can mount before the saved draft reaches it.
  await a.waitForFunction(
    (expected) =>
      document.querySelector<{ value: string } & Element>(
        'cf-textarea[aria-label="Body"]',
      )?.value === expected,
    body,
  );
  expect(await field(a, "Body").inputValue()).toEqual(body);
  await click("Close editor");
  await fill("URL", "invalid");
  await visible("Enter an HTTP or HTTPS URL.");
  await click("PR");
  await visible("Links · pr");
  await fill("URL", "https://example.org/garden");
  await fill("Label", "Planting guide");
  await button(a, "Add link").and(a.locator('[title="Planting guide"]'))
    .click();
  // The button passes a URL that the page kept. LABEL-109 opens only a URL from
  // the event of the control in which the person entered it.
  // CLIENT-110 keeps the caption and removes the interactive anchor.
  const checkResource = async (page: Page, present = true) => {
    // With the anchor withheld, the caption and author share a container.
    await page.getByText("Planting guide").waitFor({
      state: present ? "visible" : "detached",
    });
    const links = page.locator("strong").filter({ hasText: /^Links · / })
      .locator("..");
    await links.waitFor();
    expect(await links.locator('a, [role="link"], [href]').count()).toBe(0);
    expect(await links.innerHTML()).not.toContain("https://example.org/garden");
  };
  await checkResource(a);
  expect(
    await field(a, "Comment").evaluate((node) => node.getAttribute("rows")),
  ).toBe("3");
  await fill("Comment", "   ");
  await visible("A comment needs text.");
  await fill("Comment", "Who can bring *pots*?");
  await click("Send");
  await a.locator("cf-markdown em").filter({ hasText: "pots" }).waitFor();
  await button(b, "Open").click();
  await b.locator("cf-markdown em").filter({ hasText: "pots" }).waitFor();
  expect(await b.locator("article cf-markdown strong").innerText()).toBe(
    "basil",
  );
  await checkResource(b);
  expect(await field(b, "Comment").inputValue()).toEqual("");
  await field(b, "Agent name").fill("Luna");
  await field(b, "Comment").fill("I have six.");
  await button(b, "Send").click();
  await b.getByText("I have six.", { exact: true }).waitFor();
  await visible("I have six.");
  await visible("Luna");
  await click("Clear drafts");
  await a.locator("article h2").scrollIntoViewIfNeeded();
  await capture(a, "detail");
  await a.setViewportSize({ width: 390, height: 844 });
  await capture(a, "narrow");
  await a.setViewportSize({ width: 960, height: 980 });
  await click("Remove link");
  for (const page of [a, b]) {
    await button(page, "Remove link").waitFor({ state: "detached" });
    await checkResource(page, false);
  }
  await button(a, "Remove comment").first().click();
  await b.locator("cf-markdown em").filter({ hasText: "pots" }).waitFor({
    state: "detached",
  });
  await click("Edit body");
  const image = "![Basil](https://example.org/basil.png)";
  await fill("Body", image);
  await click("Save");
  await visible(image);
  expect(await a.locator("article img").count()).toBe(0);
  await fill("Body", body);
  await click("Save");
  await a.locator("article cf-markdown strong").waitFor();
  await click("Close editor");
  await click("← Topics");
  await file(a, "Saturday market");
  await card(a, "Saturday market").getByRole("button").click();
  await fill("Find topic", "gard");
  await click("Mention #1 Garden plans");
  await click("#1 Garden plans");
  await click("#2 Saturday market");
  await click("Remove reference");
  await button(a, "#1 Garden plans").waitFor({ state: "detached" });
  await click("← Topics");
  await click("First filed");
  await a.locator("article").first().filter({ hasText: "Garden plans" })
    .waitFor();
  expect(
    await button(a, "✓ First filed").locator("span").evaluate((node) =>
      getComputedStyle(node).fontWeight
    ),
  ).toBe("700");
  await capture(a, "board");
  await fill("Search", "greenh");
  await card(a, "Saturday market").waitFor({ state: "detached" });
  await card(a, "Garden plans").waitFor();
  await fill("Search", "unmatched");
  await a.locator("article").waitFor({ state: "detached" });
  await fill("Search", "");
  await card(a, "Saturday market").waitFor();
  await button(b, "← Topics").click();
  for (let i = 3; i <= 50; i++) await file(a, "Seed packet " + i + ".");
  await fill("Title", "Seed packet 51.");
  await click("Start");
  await click("Show more…");
  await card(a, "Seed packet 51.").waitFor();
  expect(await a.locator("article").count()).toBe(51);
  await button(b, "Show more…").waitFor();
  expect(await b.locator("article").count()).toBe(50);
  await click("Show fewer");
  await card(a, "Seed packet 51.").waitFor({ state: "detached" });
  expect(await a.locator("article").count()).toBe(50);
  await click("Activity");
  await a.locator("article").first().filter({ hasText: "Seed packet" })
    .waitFor();
  return "51 topics, 50 → 51 → 50";
}

try {
  const result = await exercise();
  expect(errors).toEqual([]);
  console.log("PASS", browser.version(), "two viewers,", result);
} catch (error) {
  console.error(errors);
  if (mode !== "--snapshot") {
    for (const page of pages) {
      console.error((await page.locator("body").innerText()).slice(-800));
    }
  }
  throw error;
} finally {
  await browser.close();
}
