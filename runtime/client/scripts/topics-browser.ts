/**
 * Exercises two signed Chrome sessions on the generic row host. Pass
 * --snapshot FILE and --limit N to choose the board export and prefix.
 * Use --out DIR to retain the install and database for inspection.
 */

import { searchText } from "@commonfabric/pattern-language";
import { parseArgs } from "@std/cli/parse-args";
import { expect } from "@std/expect";
import { resolve } from "@std/path";

import { chromium, type Page } from "playwright-core";

import { decodeServerMessage } from "../src/protocol/mod.ts";
import {
  importTopics,
  readTopics,
  type SnapshotTopic,
} from "./import-topics-snapshot.ts";

/** Supplies deterministic threads for machines without a local snapshot. */
function synthetic(count: number): SnapshotTopic[] {
  const author = { name: "Taylor" };
  return Array.from({ length: count }, (_, i) => ({
    numericId: i + 1,
    id: "top/" + (i + 1),
    confidentiality: "public",
    author,
    title: (i % 2 ? "Topics" : "Notes") + " meeting " + (i + 1),
    body: "Agenda for meeting " + (i + 1),
    comments: [{ author, body: "Reply " + (i + 1) }],
    links: [{
      addedBy: author,
      url: "https://example.org/" + i,
      kind: "doc",
      label: "Agenda",
    }],
    mentions: i ? ["top/" + i] : [],
  }));
}

const cards = (page: Page) => page.locator("aside li button");
const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
const input = (page: Page, label: string) =>
  page.locator(`cf-input[aria-label="${label}"] input`);
const title = (t: SnapshotTopic) => "#" + t.numericId + " " + t.title.trim();

/** Records DOM readiness on the page clock, including the first core delivery. */
async function open(page: Page, url: string, topics: SnapshotTopic[]) {
  const frame = Promise.withResolvers<number>();
  page.on("websocket", (socket) => {
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload === "string") return;
      const { kind } = decodeServerMessage(new Uint8Array(payload));
      if (kind === "first") frame.resolve(payload.byteLength);
      if (kind === "frame") console.log({ deltaBytes: payload.byteLength });
    });
  });
  await page.addInitScript(() => {
    const observer = new MutationObserver(() => {
      if (document.querySelectorAll("aside li button").length === 50) {
        performance.mark("activity-ready");
        observer.disconnect();
      }
    });
    observer.observe(document, { childList: true, subtree: true });
  });
  const failed = Promise.withResolvers<never>();
  page.once("pageerror", failed.reject);
  try {
    await Promise.race([page.goto(url), failed.promise]);
    await Promise.race([cards(page).nth(49).waitFor(), failed.promise]);
  } finally {
    page.off("pageerror", failed.reject);
  }
  const timing = await page.evaluate(() => {
    const ready = performance.getEntriesByName("activity-ready")[0].startTime;
    return {
      coldLoadMs: ready,
      activityRenderMs: ready -
        performance.getEntriesByName("row-deliver")[0].startTime,
    };
  });
  const firstBytes = await frame.promise;
  console.log(url, { firstBytes, ...timing });
  expect(firstBytes).toBeLessThan(256 * 1024);
  await page.getByText(topics.length + " filed", { exact: true }).waitFor();
  const labels = await cards(page).allTextContents();
  expect(labels.length).toBe(50);
  for (const label of labels) {
    const topic = topics[Number(label.match(/^#(\d+)/)?.[1]) - 1];
    const count = topic.comments.filter((c) => !c.removedAt).length;
    expect(label).toBe(title(topic) + " · " + count + " comments");
  }
}

/** Checks stored detail and follows an incoming edge to its source. */
async function discussion(page: Page, topics: SnapshotTopic[]) {
  const labels = await cards(page).allTextContents();
  const target = labels.map((label) =>
    topics[Number(label.match(/^#(\d+)/)?.[1]) - 1]
  ).find((t) =>
    t.comments.some((c) => !c.removedAt) && t.links.some((l) => !l.removedAt) &&
    topics.some((s) => s.mentions.includes(t.id))
  );
  if (!target) {
    throw new Error("No visible discussion with comments, links and backlinks");
  }
  const article = page.locator("article");
  const start = performance.now();
  await cards(page).filter({ hasText: title(target) }).first().click();
  await article.getByText(title(target), { exact: true }).waitFor();
  console.log({ selectMs: performance.now() - start });
  expect(await article.locator("div > p").first().textContent()).toBe(
    target.body,
  );
  expect(await article.locator("ol li p").allTextContents()).toEqual(
    target.comments.filter((c) => !c.removedAt).map((c) => c.body.trim()),
  );
  expect(await article.locator("code").allTextContents()).toEqual(
    target.links.filter((l) => !l.removedAt).map((l) => l.url.trim()),
  );
  const sources = topics.filter((t) => t.mentions.includes(target.id));
  expect(await article.locator("li button").allTextContents()).toEqual(
    sources.map(title),
  );
  await article.getByRole("button", { name: title(sources[0]), exact: true })
    .click();
  await article.getByRole("heading", { name: title(sources[0]), exact: true })
    .waitFor();
}

/** Checks session isolation and live convergence without a reload or reconnect. */
async function exercise(origin: string, topics: SnapshotTopic[]) {
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const errors: string[] = [];
  try {
    const pages = await Promise.all([browser.newPage(), browser.newPage()]);
    const loads = [0, 0], sockets = [0, 0];
    for (const [i, page] of pages.entries()) {
      page.setDefaultTimeout(15000);
      page.on("console", (m) => {
        if (m.type() === "error" || m.text() === "Action refused") {
          errors.push(m.text());
        }
      });
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("load", () => loads[i]++);
      page.on("websocket", (s) => {
        sockets[i]++;
        s.on("close", () => errors.push("Disconnected " + i));
        s.on("socketerror", (e) => errors.push(String(e)));
      });
    }
    const initial = await Promise.allSettled(
      pages.map((page, i) => open(page, origin + "/?viewer=" + i, topics)),
    );
    for (const result of initial) {
      if (result.status === "rejected") throw result.reason;
    }
    const [alice, bob] = pages;
    const principals = await Promise.all(
      pages.map((p) => p.locator("select").inputValue()),
    );
    expect(new Set(principals).size).toBe(2);
    await discussion(alice, topics);
    await button(alice, "Show More (+50)").click();
    await cards(alice).nth(99).waitFor();
    expect(await cards(alice).count()).toBe(100);
    expect(await cards(bob).count()).toBe(50);
    expect(await bob.locator("article h2").count()).toBe(0);
    await button(alice, "Show Fewer (-50)").click();
    await cards(alice).nth(50).waitFor({ state: "detached" });
    expect(await cards(alice).count()).toBe(50);
    await button(alice, "Words").click();
    const term = topics.some((t) => t.body.toLowerCase().includes("sqlite"))
      ? "sqlite"
      : "topics";
    const expected = searchText(topics, term, {
      fields: (row) => [row.title, row.body],
      weights: [2, 1],
      prefix: true,
    }).slice(0, 50);
    expect(expected.length).toBeGreaterThan(0);
    const search = performance.now();
    await input(alice, "Search").fill(term);
    await cards(alice).first().filter({ hasText: title(expected[0].row) })
      .waitFor();
    const hits = await cards(alice).allTextContents();
    expect(hits.map((label) => Number(label.match(/^#(\d+)/)?.[1]))).toEqual(
      expected.map((hit) => hit.row.numericId),
    );
    const bodyOnly = expected.filter((hit) =>
      hit.spans.every((span) => span.field === 1)
    ).length;
    const inTitle = expected.filter((hit) =>
      hit.spans.some((span) => span.field === 0)
    ).length;
    console.log({ searchMs: performance.now() - search, bodyOnly, inTitle });
    if (snapshot && topics.length === 4222) {
      expect(bodyOnly).toBeGreaterThan(0);
      expect(inTitle).toBeGreaterThan(0);
    }
    await button(alice, "Activity").click();
    await cards(alice).nth(49).waitFor();
    await alice.locator("summary").click();
    const subject = "Seed exchange " + crypto.randomUUID().replaceAll("-", "");
    const body = "Which seeds should we bring on Saturday?";
    await input(alice, "Display name").fill("Alex");
    await input(alice, "Title").fill(subject);
    await input(alice, "Body").fill(body);
    const start = performance.now();
    await button(alice, "File Topic").click();
    const number = topics.length + 1;
    await Promise.all(pages.map(async (page) => {
      await page.getByText(number + " filed", { exact: true }).waitFor();
      await cards(page).filter({ hasText: "#" + number + " " + subject })
        .waitFor();
    }));
    console.log({ fileBothMs: performance.now() - start });
    for (const page of pages) {
      await cards(page).filter({ hasText: subject }).click();
      await page.locator("article").getByText(body, { exact: true }).waitFor();
      await page.locator("article").getByText("Alex", { exact: true })
        .waitFor();
    }
    const reply = "I can bring basil.";
    await input(bob, "Display name").fill("Blair");
    await input(bob, "Comment").fill(reply);
    await button(bob, "Post Comment").click();
    for (const page of pages) {
      await page.locator("article ol").getByText(reply, { exact: true })
        .waitFor();
      await page.locator("article ol").getByText("Blair", { exact: true })
        .waitFor();
    }
    await button(alice, "Words").click();
    await input(alice, "Search").fill(subject.split(" ").at(-1)!);
    await cards(alice).nth(1).waitFor({ state: "detached" });
    await cards(alice).filter({ hasText: subject }).waitFor();
    expect(await cards(alice).count()).toBe(1);
    expect(loads).toEqual([1, 1]);
    expect(sockets).toEqual([1, 1]);
    expect(errors).toEqual([]);
    console.log("Both viewers received the filing and reply live.");
  } catch (e) {
    console.error(errors);
    throw e;
  } finally {
    await browser.close();
  }
}

const { snapshot, limit, out } = parseArgs(Deno.args, {
  string: ["snapshot", "limit", "out"],
  default: { limit: "200" },
});
const count = Number(limit);
if (!Number.isSafeInteger(count) || count < 100) {
  throw new Error("Choose at least 100 topics for the window test");
}
const path = snapshot ??
  resolve(
    Deno.env.get("HOME") ?? ".",
    "cf-snapshots/topics-board-snapshot.json",
  );
const topics = await readTopics(path, count).catch((e) => {
  if (snapshot || !(e instanceof Deno.errors.NotFound)) throw e;
  console.log("Using synthetic threads");
  return synthetic(count);
});
console.log(path, topics.length);
const dir = out ?? await Deno.makeTempDir();
try {
  await importTopics(dir, topics, (origin) => exercise(origin, topics));
} finally {
  if (!out) await Deno.remove(dir, { recursive: true });
}
