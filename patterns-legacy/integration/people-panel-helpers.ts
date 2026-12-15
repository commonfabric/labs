/**
 * Drives the shell's people panel for a social space in a page: opening it,
 * filling its fields, and reading what it lists and says of its last act.
 */

import type { DID } from "@commonfabric/identity";
import { type Page, waitForCondition } from "@commonfabric/integration";

/** Sets the value of the plain input `selector` names in the page. */
export async function fill(page: Page, selector: string, value: string) {
  const input = await page.waitForSelector(selector, { strategy: "pierce" });
  await input.evaluate((el: HTMLInputElement, value: string) => {
    el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  }, { args: [value] });
}

/** Clicks the element `selector` names in the page, past shadow roots. */
async function click(page: Page, selector: string) {
  const target = await page.waitForSelector(selector, { strategy: "pierce" });
  await target.click();
}

/**
 * Opens the people panel from the header's menu, and waits until it lists
 * `principal` among the space's members. The menu's item is clicked where it
 * is rather than where it is laid out, since the menu is still sliding into
 * place as it opens, and a click at a point can land on its neighbor.
 */
export async function openPanel(page: Page, principal: DID) {
  await click(page, ".nav-picker");
  const item = await page.waitForSelector('[test-id="header-toggle-people"]', {
    strategy: "pierce",
  });
  await item.evaluate((el: HTMLElement) => el.click());
  await waitForListed(page, principal, true);
}

/** Waits until the panel lists `principal` as a member, or does not. */
export async function waitForListed(
  page: Page,
  principal: DID,
  listed: boolean,
) {
  await waitForCondition(page, (probe, principal, listed) => {
    if (probe.collect('ul[aria-label="Members of this space"]').length === 0) {
      return false;
    }
    const found = probe.collect(`li[data-principal="${principal}"]`).length > 0;
    return found === listed;
  }, { args: [principal, listed] });
}

/**
 * Waits until the panel has answered the act it was last asked for, and
 * returns what it says of it.
 */
export async function outcomeOf(page: Page): Promise<string | undefined> {
  return await waitForCondition(page, (probe) => {
    const panel = probe.collect("x-people-view")[0];
    if (panel?.shadowRoot?.querySelector("cf-button[disabled]")) return false;
    const said = probe.collect("#people-outcome")[0];
    return said === undefined ? false : probe.deepText(said).trim();
  });
}
