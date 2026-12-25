import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, type Page, unitOnly } from "../../integration/browser.ts";
import { buildShell } from "../../src/boot/assets.ts";
import type * as Fixture from "./left-composition.fixture.ts";

declare const fixture: typeof Fixture;

let script: Promise<string> | undefined;

/** Builds the page's script once for all cases that run. */
const build = () =>
  script ??= buildShell("test/render/left-composition.fixture.ts")
    .then(({ js }) => new TextDecoder().decode(js));

const kinds = [
  "an `input` with `onInput`",
  "an `input` with `onChange`",
  "a `cf-input` with `cf-input`",
  "a `cf-input` with `cf-change`",
  "a `cf-textarea` with `cf-input`",
  "a `cf-textarea` with `cf-change`",
].entries();

/** Shows the fields. Those of one kind are the numbers `2 * kind` and the next. */
async function withFields(run: (page: Page) => Promise<void>) {
  const body = await build();
  await chrome(async (page) => {
    await page.route(
      "**/*",
      (route) =>
        new URL(route.request().url()).pathname === "/main.js"
          ? route.fulfill({ contentType: "text/javascript", body })
          : route.fulfill({
            contentType: "text/html",
            body:
              '<!doctype html><button>Next</button><script type=module>import * as fixture from "/main.js";globalThis.fixture = fixture;document.body.dataset.ready = ""</script>',
          }),
    );
    await page.goto("https://shop.example");
    await page.locator("body[data-ready]").waitFor();
    await run(page);
  });
}

/** The native field with this number, also inside a component. */
function field(page: Page, index: number) {
  const outer = page.locator("main > *").nth(index);
  return outer.locator("css=input, textarea")
    .or(outer.and(page.locator("input")));
}

const dispatch = (page: Page, index: number, type: string) =>
  field(page, index).dispatchEvent(type, { bubbles: true, composed: true });

const sent = (page: Page) => page.evaluate(() => fixture.sent);
const show = (page: Page, index: number, text: string) =>
  page.evaluate(([i, text]) => fixture.show(i, text), [index, text] as const);

describe("a composition that a person leaves", { ignore: unitOnly }, () => {
  for (const [kind, name] of kinds) {
    const first = kind * 2, second = first + 1;

    // Chrome itself always ends a composition, so only its start is sent.
    it(`does not hold back the texts of ${name}`, () =>
      withFields(async (page) => {
        await field(page, first).focus();
        await dispatch(page, first, "compositionstart");
        await page.keyboard.type("ka");

        // The value waits for the end of the composition.
        await show(page, first, "rice");
        await field(page, second).focus();
        await dispatch(page, first, "compositionend");
        await page.keyboard.type("Milk");
        await page.getByRole("button").focus();

        const reports = await sent(page);
        expect([reports[first], reports[second]?.at(-1)])
          .toEqual([["ka"], "Milk"]);

        // A later value of the server is shown again, and an input method that
        // is late does not report it as typed.
        await show(page, first, "tea");
        await show(page, second, "bread");
        await dispatch(page, first, "compositionend");
        expect([
          await field(page, first).inputValue(),
          await field(page, second).inputValue(),
        ]).toEqual(["tea", "bread"]);
        expect(await sent(page)).toEqual(reports);
      }));

    it(`sends the text of ${name} after a visit to another window`, () =>
      withFields(async (page) => {
        const ime = await page.context().newCDPSession(page);
        await ime.send("Emulation.setFocusEmulationEnabled", {
          enabled: false,
        });
        await field(page, first).focus();
        await ime.send("Input.imeSetComposition", {
          text: "ka",
          selectionStart: 2,
          selectionEnd: 2,
        });
        const left = page.evaluate(() =>
          new Promise((resolve) =>
            addEventListener("blur", resolve, { once: true })
          ).then(() => {})
        );
        const other = await page.context().newPage();
        await other.bringToFront();
        await left;
        await page.bringToFront();
        await field(page, second).focus();
        expect((await sent(page))[first]).toEqual(["ka"]);
      }));
  }

  it("goes on when the field reports a change meanwhile", () =>
    withFields(async (page) => {
      await field(page, 0).focus();
      await dispatch(page, 0, "compositionstart");
      await page.keyboard.type("ka");
      await dispatch(page, 0, "change");
      await dispatch(page, 0, "compositionupdate");
      await show(page, 0, "rice");
      await page.keyboard.type("na");
      expect(await field(page, 0).inputValue()).toBe("kana");
      await dispatch(page, 0, "compositionend");
      expect((await sent(page))[0]).toEqual(["ka", "kana"]);
    }));
});
