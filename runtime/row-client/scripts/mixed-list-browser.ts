/**
 * Runs the Mixed List survey with two readers. Pass `--serve` for a
 * loopback demo on port 8094 or `--cache-assets` to check reuse on reload.
 */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import {
  commitGesture,
  launch,
  type SeedRow,
  type Sessions,
} from "./fabrichat-browser.ts";

const invitation = "Saturday work party";
const reminder = "Reminder: bring gloves";
const announcement = "Garden council minutes";

/** Seeds the readable minimum in reverse order to exercise the sorted window. */
function messages(): SeedRow[] {
  const entries = [
    [invitation, "Meet at the north gate at nine."],
    ...Array.from({ length: 28 }, (_, i) => [
      "Plot " + (i + 1),
      "The spring planting plan is ready for review.",
    ]),
    [reminder, "We will be clearing the berry patch."],
    [announcement, "The council approved the new tool shed."],
  ];
  return entries.map(([title, fallback], order) => ({
    relation: "members",
    id: "message-" + order,
    fields: { title, order, details: { 0: fallback } },
  })).reverse();
}

const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });

/** Checks the latest 30 messages in the order supplied by the pattern. */
async function checkWindow(page: Page) {
  await page.getByRole("heading", { name: "Conversation" }).waitFor();
  const titles = await page.locator("article h2").allTextContents();
  expect(titles).toHaveLength(30);
  expect(titles[0]).toBe("Plot 1");
  expect(titles.slice(-2)).toEqual([reminder, announcement]);
  expect(await page.locator("aside").count()).toBe(0);
}

/** Opens the last message through its list occurrence. */
async function openLatest(page: Page) {
  await button(page, "Open message").last().click();
  await page.locator("aside").getByRole("heading", { name: announcement })
    .waitFor();
}

/** Paging and expansion belong to the session. Seen state follows the reader. */
async function exercise({ pages, connections, reload }: Sessions) {
  const [alice, bob] = pages;
  for (const page of pages) await checkWindow(page);
  await button(alice, "Show earlier").click();
  await alice.locator("article").first().getByRole("heading", {
    name: invitation,
  }).waitFor();
  expect(await alice.locator("article").count()).toBe(31);
  await button(alice, "Show message").first().click();
  const first = alice.locator("article").first();
  await first.getByText("Meet at the north gate at nine.").waitFor();
  await first.getByRole("button", { name: "Hide message" }).click();
  await first.locator("p").waitFor({ state: "detached" });
  await checkWindow(bob);

  await openLatest(alice);
  expect(await button(alice, "Mark unseen").count()).toBe(0);
  await commitGesture(connections[0], () => button(alice, "Mark seen").click());
  await button(alice, "Mark unseen").waitFor();
  await openLatest(bob);
  expect(await button(bob, "Mark unseen").count()).toBe(0);

  await reload();
  for (const page of pages) {
    await checkWindow(page);
    await openLatest(page);
  }
  expect(await button(bob, "Mark unseen").count()).toBe(0);
  await commitGesture(
    connections[0],
    () => button(alice, "Mark unseen").click(),
  );
  await button(alice, "Mark unseen").waitFor({ state: "detached" });
  console.log(
    "Sorted windows, expansion, selection and per-reader seen state passed.",
  );
}

if (import.meta.main) {
  await launch("mixed-list", 8094, messages(), exercise, "MixedList");
}
