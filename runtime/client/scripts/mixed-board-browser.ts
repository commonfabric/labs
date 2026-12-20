/**
 * Runs the Mixed Board survey with an owner and a reader. Pass `--serve`
 * for port 8095 or `--cache-assets` to check reuse on reload.
 */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { launch, type SeedRow, type Sessions } from "./fabrichat-browser.ts";

const topic = "Repair the greenhouse";
const checklist = "Stock the tool shed";
const finished = "Order seedlings";
const renamed = "Replace greenhouse glass";
const summary = "Measure the cracked pane.";

// The compiled status enum assigns tags in lexical order.
const status = { doing: 0, done: 1, open: 2 };

/** Seeds the readable card minimum for each column. */
function card(
  title: string,
  summary: string,
  order: number,
  tag: number,
): SeedRow {
  return {
    relation: "members",
    id: title,
    fields: { title, summary, order, status: { enum: tag } },
  };
}

const rows: SeedRow[] = [
  {
    relation: "/PerSpace",
    subject: 0,
    fields: { owner: { context: "principal" } },
  },
  card(topic, summary, 1, status.open),
  card(checklist, "2 of 5 complete", 2, status.doing),
  card(finished, "Pickup on Friday.", 3, status.done),
];

const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });

/** Waits for column counts and checks manual order within each column. */
async function checkBoard(page: Page, open: string[], doing: string[]) {
  const columns = page.locator("main section section");
  const expected = [
    ["open", open],
    ["doing", doing],
    ["done", [finished]],
  ] as const;
  for (const [index, [name, titles]] of expected.entries()) {
    const column = columns.nth(index);
    await column.getByRole("heading", {
      name: name + " (" + titles.length + ")",
      exact: true,
    }).waitFor();
    expect(await column.locator("article h3").allTextContents()).toEqual(
      titles,
    );
  }
}

/** Checks private search and shared moves and edits across two live views. */
async function exercise({ pages, reload }: Sessions) {
  const [owner, reader] = pages;
  for (const page of pages) await checkBoard(page, [topic], [checklist]);
  expect(await button(reader, "Move card").count()).toBe(0);
  const search = reader.locator('cf-input[aria-label="Search cards"] input');
  await search.fill("greenhouse");
  await reader.getByRole("heading", { name: "doing (0)" }).waitFor();
  expect(await reader.locator("article h3").allTextContents()).toEqual([topic]);
  await checkBoard(owner, [topic], [checklist]);
  await search.fill("");
  await checkBoard(reader, [topic], [checklist]);

  await button(owner, "Show summary").first().click();
  await owner.locator("article").getByText(summary).waitFor();
  expect(await reader.locator("article p").count()).toBe(0);
  await button(owner, "Move card").first().click();
  await button(owner, "Move to end of doing").click();
  for (const page of pages) await checkBoard(page, [], [checklist, topic]);

  await button(owner, "Open card").nth(1).click();
  const editor = owner.locator('cf-input[aria-label="Rename card"] input');
  expect(await editor.inputValue()).toBe(topic);
  await editor.fill(renamed);
  await editor.press("Enter");
  for (const page of pages) {
    await page.locator("article").getByRole("heading", { name: renamed })
      .waitFor();
    await checkBoard(page, [], [checklist, renamed]);
  }
  expect(await reader.locator("aside").count()).toBe(0);
  await reload();
  for (const page of pages) {
    await checkBoard(page, [], [checklist, renamed]);
    expect(await page.locator("aside").count()).toBe(0);
  }
  console.log(
    "Search, summary, live move and rename, and reload persistence passed.",
  );
}

if (import.meta.main) {
  await launch("mixed-board", 8095, rows, exercise, "MixedBoard");
}
