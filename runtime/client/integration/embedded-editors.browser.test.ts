/** Checks where text typed into an editor of a shown instance is stored. */

import { expect } from "@std/expect";

import type { Locator, Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "./browser.ts";
import { board, call, show, withBoard } from "./board.ts";

const textArgument = 4;

/** Shows one of two texts, and one of them again in each item of a list. */
const conditional = `
import {handler,pattern,UI,type Default,type PatternState,type Text} from "@commonfabric/pattern-language";
type State = {left: Default<Text,"">; right: Default<Text,"">; turned: Default<boolean,false>; items: Default<{name: string}[],[]>};
const add = handler<void,Pick<State,"items">>((_,s)=>{s.items.push({name:"Item"});});
const turn = handler<void,Pick<State,"turned">>((_,s)=>{s.turned=!s.turned;});
export const Pages = pattern((s: PatternState<State>)=>({
  add: add(s), turn: turn(s),
  [UI]: <main>
    <button onClick={turn(s)}>Turn</button><button onClick={add(s)}>Add</button>
    <header>{s.turned ? <cf-code-editor $value={s.right}/> : <cf-code-editor $value={s.left}/>}</header>
    {s.items.map((item)=><section><p>{item.name}</p><cf-code-editor $value={s.right}/></section>)}
  </main>
}));
`;

/** Editors of the page's own card. Those of a shown card are in a section. */
const own = (page: Page) =>
  page.locator("cf-code-editor:not(section cf-code-editor)");

/** Waits until both editors of a card hold `texts` and saved them. */
async function saved(card: Locator, version: number, texts: string[]) {
  const ready = `[data-version="${version}"][data-pending="false"]`;
  for (const [n, text] of texts.entries()) {
    const editor = card.nth(n);
    await editor.and(editor.page().locator(ready)).waitFor();
    expect(await editor.locator("textarea").inputValue()).toBe(text);
  }
}

/**
 * Waits until editor `n` in `place` shows `text`, saved it and accepts typing.
 * The page can replace the editor while this waits, so `place` has to be an
 * element that stays.
 */
async function shows(place: Locator, n: number, text: string) {
  await place.evaluate((place, { n, text }) => {
    return new Promise<void>((resolve, reject) => {
      const observer = new MutationObserver(check);
      const timer = setTimeout(() => {
        observer.disconnect();
        reject(
          new Error(
            `Editor ${n} in ${place.tagName} did not show the saved text`,
          ),
        );
      }, 30_000);
      function check() {
        const editor = place.querySelectorAll<HTMLElement>("cf-code-editor")[n];
        const input = editor?.shadowRoot?.querySelector("textarea");
        if (
          input?.value === text && !input.readOnly &&
          editor.dataset.pending === "false"
        ) {
          observer.disconnect();
          clearTimeout(timer);
          resolve();
        }
      }
      observer.observe(place, {
        childList: true,
        subtree: true,
        attributeFilter: ["data-pending", "data-version", "readonly"],
      });
      check();
    });
  }, { n, text });
}

/** Places the caret at the end on platforms where End scrolls the page. */
async function append(input: Locator, text: string) {
  await input.focus();
  await input.evaluate((node: HTMLTextAreaElement) =>
    node.setSelectionRange(node.value.length, node.value.length)
  );
  await input.pressSequentially(text);
}

describe("A page with editors that shows other cards", {
  ignore: unitOnly,
}, () => {
  it("saves its own texts beside a cycle and the editors of another space", () =>
    withBoard(
      async ({ url, identity, person, own: { driver, root }, open }) => {
        const other = await board(url, identity, person);
        await other.driver.close();
        await show(driver, root, root);
        await show(driver, root, other.root, other.space);
        await chrome(async (page) => {
          const { errors } = await open(page);
          await saved(own(page), 0, ["", ""]);
          await page.locator("cf-part a").waitFor();
          await saved(page.locator("cf-part cf-code-editor"), 0, ["", ""]);
          const texts = ["for everyone", "for me"];
          for (const [n, text] of texts.entries()) {
            await own(page).nth(n).locator("textarea").fill(text);
          }
          await saved(own(page), 1, texts);
          const again = await page.context().newPage();
          await open(again);
          await saved(own(again), 1, texts);
          expect(errors).toEqual([]);
        });
      },
    ));

  it("saves in another card what a person types into it", () =>
    withBoard(async ({ own: { driver, root, create }, open }) => {
      const card = await create(false);
      await call(driver, card, "write", (w) => {
        w.u8(textArgument);
        w.text("Bring plates");
      });
      await show(driver, root, card);
      await show(driver, root, card);
      await chrome(async (page) => {
        const { errors } = await open(page);
        const sections = page.locator("main > section");
        const [upper, lower] = [0, 1].map((n) =>
          sections.nth(n).locator("cf-code-editor")
        );
        /** Types at the end of both texts of one card on the page. */
        const type = async (card: Locator, texts: string[]) => {
          for (const [n, text] of texts.entries()) {
            await append(card.nth(n).locator("textarea"), text);
          }
        };
        /** Waits until both places on `page` show `texts`. */
        const bothShow = async (page: Page, texts: string[]) => {
          for (const place of [0, 1]) {
            const section = page.locator("main > section").nth(place);
            for (const [n, text] of texts.entries()) {
              await shows(section, n, text);
            }
          }
        };

        await bothShow(page, ["Bring plates", ""]);
        await type(upper!, [" and cups", "for me"]);
        await bothShow(page, ["Bring plates and cups", "for me"]);
        await type(lower!, [" today", " alone"]);
        const both = ["Bring plates and cups today", "for me alone"];
        await bothShow(page, both);
        await saved(own(page), 0, ["", ""]);

        await sections.first().locator("cf-input input").fill("Ada");
        await sections.last().locator("em", { hasText: "Ada" }).waitFor();
        const texts = ["for everyone", "for the page"];
        for (const [n, text] of texts.entries()) {
          await own(page).nth(n).locator("textarea").fill(text);
        }
        await saved(own(page), 1, texts);

        const again = await page.context().newPage();
        await open(again);
        await saved(own(again), 1, texts);
        await bothShow(again, both);
        expect(await again.locator("em").allInnerTexts())
          .toEqual(["", "Ada", "Ada"]);
        expect(errors).toEqual([]);
      });
    }));

  it("saves each text of a conditional part and of a list", () =>
    withBoard(async ({ open }) => {
      await chrome(async (page) => {
        const { errors } = await open(page);
        const turn = page.getByRole("button", { name: "Turn" });
        const header = page.locator("header");
        const part = header.locator("textarea");
        // An editor has a section of its own inside.
        const sections = page.locator("main > section");
        const items = sections.locator("textarea");

        for (const count of [1, 2]) {
          await page.getByRole("button", { name: "Add" }).click();
          await items.nth(count - 1).waitFor();
        }
        // The button can close the part before the letters are confirmed.
        await shows(header, 0, "");
        await part.pressSequentially("left");
        await turn.click();
        await shows(header, 0, "");
        await part.pressSequentially("right");
        await turn.click();
        await shows(header, 0, "left");
        for (const n of [0, 1]) await shows(sections.nth(n), 0, "right");
        await append(items.last(), "!");
        await shows(sections.first(), 0, "right!");
        await turn.click();
        await shows(header, 0, "right!");
        expect(errors).toEqual([]);
      });
    }, conditional));
});
