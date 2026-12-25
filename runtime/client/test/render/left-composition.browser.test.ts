import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../../integration/browser.ts";
import { buildShell } from "../../src/boot/assets.ts";
import type * as Fixture from "./left-composition.fixture.ts";

declare const fixture: typeof Fixture;

let script: Promise<string> | undefined;

/** Builds the page's script once for all cases that run. */
const build = () =>
  script ??= buildShell("test/render/left-composition.fixture.ts")
    .then(({ js }) => new TextDecoder().decode(js));

const names = [
  "an `input` with `onInput`",
  "an `input` with `onChange`",
  "a `cf-input` with `cf-input`",
  "a `cf-input` with `cf-change`",
];

describe("a composition that a person leaves", { ignore: unitOnly }, () => {
  for (const [kind, name] of names.entries()) {
    it(`does not hold back the texts of ${name}`, async () => {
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
        const first = kind * 2, second = first + 1;
        const field = (index: number) =>
          page.locator("main > *").nth(index).locator("css=input").or(
            page.locator("main > *").nth(index).and(page.locator("input")),
          );

        // Chrome itself always ends a composition, so only its start is sent.
        await field(first).focus();
        await field(first).dispatchEvent("compositionstart", {
          bubbles: true,
          composed: true,
        });
        await page.keyboard.type("ka");
        await field(second).focus();
        await page.keyboard.type("Milk");
        await page.getByRole("button").focus();

        // An input method that is late repeats nothing.
        await field(first).dispatchEvent("compositionend", {
          bubbles: true,
          composed: true,
        });

        const sent = await page.evaluate(() => fixture.sent);
        expect([sent[first], sent[second]?.at(-1)]).toEqual([["ka"], "Milk"]);

        // A later value of the server is shown again.
        await page.evaluate(([first, second]) => {
          fixture.show(first, "tea");
          fixture.show(second, "bread");
        }, [first, second]);
        expect([
          await field(first).inputValue(),
          await field(second).inputValue(),
        ]).toEqual(["tea", "bread"]);
      });
    });
  }
});
