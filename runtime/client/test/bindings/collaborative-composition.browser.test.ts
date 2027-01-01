import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../../integration/browser.ts";
import { buildShell } from "../../src/boot/assets.ts";
import type * as Fixture from "./collaborative-composition.fixture.ts";

type Page = Parameters<Parameters<typeof chrome>[0]>[0];

declare const fixture: typeof Fixture;

let script: Promise<string> | undefined;

/** Builds the page's script once for all cases that run. */
const build = () =>
  script ??= buildShell("test/bindings/collaborative-composition.fixture.ts")
    .then(({ js }) => new TextDecoder().decode(js));

/** Shows one editor with the text "Bring cups", and the caret at its end. */
async function withEditor(run: (page: Page) => Promise<void>) {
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
              '<!doctype html><cf-code-editor></cf-code-editor><button type=button>Next</button><script type=module>import * as fixture from "/main.js";globalThis.fixture = fixture;document.body.dataset.ready = ""</script>',
          }),
    );
    await page.goto("https://shop.example");
    await page.locator("body[data-ready]").waitFor();
    await run(page);
  });
}

/** Waits until the editor has applied everything up to `version`. */
const reached = (page: Page, version: number) =>
  page.locator(`cf-code-editor[data-version="${version}"]`).waitFor();

const state = (page: Page) =>
  page.evaluate(() => ({
    value: fixture.input().value,
    taken: fixture.taken,
    edits: fixture.edits.map((e) => e.changes),
  }));

describe("collaborative-composition", { ignore: unitOnly }, () => {
  it("takes a change during a composition and shows it afterwards", () =>
    withEditor(async (page) => {
      // Chrome itself makes the events here, in the order of Android.
      const ime = await page.context().newCDPSession(page);
      for (const text of [" a", " an"]) {
        await ime.send("Input.imeSetComposition", {
          text,
          selectionStart: text.length,
          selectionEnd: text.length,
        });
      }
      await page.evaluate(() => {
        fixture.insert(5, 0, "Please. ");
        fixture.insert(6, 0, "Hi! ");
      });
      expect(await state(page)).toEqual({
        value: "Bring cups an",
        taken: ["Please. ", "Hi! "],
        edits: [],
      });
      await ime.send("Input.insertText", { text: " and" });
      await reached(page, 6);
      expect(await state(page)).toEqual({
        value: "Hi! Please. Bring cups and",
        taken: ["Please. ", "Hi! "],
        edits: [[{ from: 10, to: 10, insert: " and" }]],
      });
      expect(await page.evaluate(() => fixture.input().selectionStart))
        .toBe(26);
    }));

  it("reports a composition whose text the input method replaces at its end", () =>
    withEditor(async (page) => {
      // Safari on iOS deletes the composed text and inserts the final one
      // before it ends the composition.
      await page.evaluate(() => {
        fixture.compose("k", "か");
        fixture.insert(5, 0, "Please. ");
        const node = fixture.input();
        for (
          const [inputType, text] of [
            ["deleteCompositionText", ""],
            ["insertFromComposition", "下"],
          ]
        ) {
          const init = { inputType, data: text || null, isComposing: true };
          node.dispatchEvent(new InputEvent("beforeinput", init));
          node.value = "Bring cups" + text;
          node.dispatchEvent(new InputEvent("input", init));
        }
        node.dispatchEvent(
          new CompositionEvent("compositionend", { data: "下" }),
        );
      });
      await reached(page, 5);
      expect(await state(page)).toEqual({
        value: "Please. Bring cups下",
        taken: ["Please. "],
        edits: [[{ from: 10, to: 10, insert: "下" }]],
      });
    }));

  it("shows a change when the field loses focus without `compositionend`", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
      });
      await page.getByRole("button").focus();
      await reached(page, 5);
      const { value, edits } = await state(page);
      expect(value).toBe("Please. Bring cups an");
      expect(edits).toEqual([[{ from: 10, to: 10, insert: " an" }]]);
    }));

  for (const name of ["disabled", "readonly"]) {
    it(`shows a change when the editor becomes \`${name}\``, () =>
      withEditor(async (page) => {
        await page.evaluate((name) => {
          fixture.compose(" an");
          fixture.insert(5, 0, "Please. ");
          fixture.property(name, true);
        }, name);
        await reached(page, 5);
        expect((await state(page)).value).toBe("Please. Bring cups an");
      }));
  }

  it("holds a change back when a composition starts while it is mapped", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.mapping.step = () => fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
      });
      expect(await state(page)).toEqual({
        value: "Bring cups an",
        taken: ["Please. "],
        edits: [],
      });
      await page.getByRole("button").focus();
      await reached(page, 5);
      expect((await state(page)).value).toBe("Please. Bring cups an");
    }));

  it("keeps the ranges of highlights in step with the changes before them", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
        fixture.property("highlights", [
          { range: { from: 8, to: 13 }, active: true },
        ]);
        fixture.input().dispatchEvent(new CompositionEvent("compositionend"));
      });
      await reached(page, 5);
      await page.locator("mark[data-from='8'][data-to='13']").waitFor();
      expect(await page.locator("mark").allTextContents()).toEqual(["Bring"]);
    }));

  it("resumes at an earlier saved version after the server restores a text", () =>
    withEditor(async (page) => {
      await page.evaluate(async () => {
        fixture.editor.disconnect();
        fixture.editor.connect(fixture.address);
        await fixture.snapshot(2, "Restored");
        fixture.insert(3, 8, "!");
      });
      await reached(page, 3);
      expect((await state(page)).value).toBe("Restored!");
    }));

  it("resumes after the last change that it holds", () =>
    withEditor(async (page) => {
      const base = await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
        fixture.editor.disconnect();
        fixture.editor.connect(fixture.address);
        const message = fixture.sent.findLast((m) => m.action === "resume");
        return message?.action === "resume" && Number(message.base);
      });
      expect(base).toBe(5);
    }));

  it("shows the composed text beside a refusal and after the end of access", () =>
    withEditor(async (page) => {
      await page.keyboard.type("!");
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.editor.settle({
          kind: "refused",
          clientEventId: fixture.ids[0]!,
          reason: { class: "policy" },
          generation: 0n,
        });
      });
      const copy = page.getByRole("alert").locator("p");
      expect(await copy.count()).toBe(0);
      await page.evaluate(() => fixture.editor.close("withheld"));
      expect(await copy.textContent()).toBe("! an");
    }));

  it("reports a refusal once the composition has ended", () =>
    withEditor(async (page) => {
      await page.keyboard.type("!");
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.editor.settle({
          kind: "refused",
          clientEventId: fixture.ids[0]!,
          reason: { class: "policy" },
          generation: 0n,
        });
        fixture.input().dispatchEvent(new CompositionEvent("compositionend"));
      });
      const copy = page.getByRole("alert").locator("p");
      await copy.waitFor();
      expect(await copy.textContent()).toBe("! an");
    }));

  it("keeps what the person types between two copies of the saved text", () =>
    withEditor(async (page) => {
      await page.keyboard.type("!");
      await page.evaluate(async () => {
        fixture.compose(" an");
        fixture.refused(fixture.ids[0]!);
        const first = fixture.snapshot(4, "Bring cups");
        fixture.input().dispatchEvent(new CompositionEvent("compositionend"));
        await first;
      });
      await page.locator('cf-code-editor[data-pending="false"]').waitFor();
      await page.keyboard.press("End");
      await page.keyboard.type(" and");
      await page.evaluate(() => fixture.snapshot(4, "Bring cups"));
      expect((await state(page)).value).toBe("Bring cups and");
    }));

  it("leaves an edit out that arrives between a refusal and the saved text", () =>
    withEditor(async (page) => {
      await page.keyboard.press("ControlOrMeta+A");
      await page.keyboard.press("Delete");
      const value = await page.evaluate(async () => {
        fixture.refused(fixture.ids[0]!);
        fixture.insert(5, 10, " and tea");
        await fixture.snapshot(5, "Bring cups and tea");
        return fixture.input().value;
      });
      expect(value).toBe("Bring cups and tea");
      expect((await state(page)).taken).toEqual([" and tea"]);
    }));

  it("shows the changes when too many wait for a composition", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.compose(" an");
        for (let i = 0; i < 256; i++) fixture.insert(5 + i, 0, "-");
      });
      expect((await state(page)).value).toBe("Bring cups an");
      await page.evaluate(() => fixture.insert(261, 0, "-"));
      await reached(page, 261);
      expect((await state(page)).value).toBe("-".repeat(257) + "Bring cups an");
    }));

  it("ends a composition when the changes that wait hold too much text", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 0, "-".repeat(2 ** 20));
      });
      expect((await state(page)).value).toBe("Bring cups an");
      await page.evaluate(() => fixture.insert(6, 0, "-"));
      await reached(page, 6);
      expect((await state(page)).edits).toHaveLength(1);
    }));

  it("lets new highlights replace the ones that wait, without ending a composition", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
        for (let i = 0; i < 300; i++) {
          fixture.property("highlights", [
            { range: { from: i < 299 ? 0 : 8, to: 13 }, active: true },
          ]);
        }
        fixture.insert(6, 0, "Hi! ");
      });
      expect((await state(page)).value).toBe("Bring cups an");
      await page.evaluate(() =>
        fixture.input().dispatchEvent(new CompositionEvent("compositionend"))
      );
      await reached(page, 6);
      expect(await page.locator("mark").allTextContents()).toEqual(["Bring"]);
    }));

  it("keeps the changes that wait when the editor reaches the limit", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
        fixture.insert(6, 0, "Hi! ");
        fixture.editor.close("limit");
      });
      expect((await state(page)).value).toBe("Hi! Please. Bring cups");
      expect(await page.getByRole("alert").locator("p").textContent())
        .toBe(" an");
    }));

  it("asks for the saved text again when a refusal is applied without a connection", () =>
    withEditor(async (page) => {
      await page.keyboard.type("!");
      const actions = await page.evaluate(() => {
        fixture.compose(" an");
        fixture.editor.settle({
          kind: "refused",
          clientEventId: fixture.ids[0]!,
          reason: { class: "policy" },
          generation: 0n,
        });
        fixture.connection.open = false;
        fixture.input().dispatchEvent(new CompositionEvent("compositionend"));
        return Promise.resolve().then(() => {
          fixture.connection.open = true;
          const before = fixture.sent.length;
          fixture.editor.connect(fixture.address);
          return fixture.sent.slice(before).map((m) => m.action);
        });
      });
      expect(actions).toEqual(["snapshot", "join"]);
    }));

  it("takes the confirmation of its own edit during a composition", () =>
    withEditor(async (page) => {
      await page.keyboard.type("!");
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 10, "!", fixture.ids[0]!);
        fixture.insert(6, 0, "Hi! ");
        fixture.input().dispatchEvent(new CompositionEvent("compositionend"));
      });
      await reached(page, 6);
      expect(await state(page)).toEqual({
        value: "Hi! Bring cups! an",
        taken: ["!", "Hi! "],
        edits: [
          [{ from: 10, to: 10, insert: "!" }],
          [{ from: 11, to: 11, insert: " an" }],
        ],
      });
    }));

  it("shows the changes that arrive after a new connection", () =>
    withEditor(async (page) => {
      await page.evaluate(() => {
        fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
        fixture.editor.disconnect();
        fixture.editor.connect(fixture.address);
        fixture.insert(6, 0, "Hi! ");
        fixture.input().dispatchEvent(new CompositionEvent("compositionend"));
      });
      await reached(page, 6);
      expect((await state(page)).value).toBe("Hi! Please. Bring cups an");
    }));

  it("submits the composed text when the page removes the editor", () =>
    withEditor(async (page) => {
      const { unsaved, edits } = await page.evaluate(async () => {
        fixture.compose(" an");
        fixture.insert(5, 0, "Please. ");
        const released = Promise.withResolvers<void>();
        fixture.editor.dispose(released.resolve);
        fixture.insert(6, 18, " an", fixture.ids[0]!);
        await released.promise;
        return {
          unsaved: fixture.unsaved,
          edits: fixture.edits.map((e) => e.changes),
        };
      });
      expect(unsaved).toEqual([]);
      expect(edits).toEqual([[{ from: 10, to: 10, insert: " an" }]]);
    }));
});
