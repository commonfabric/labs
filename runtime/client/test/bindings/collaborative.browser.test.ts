import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../../integration/browser.ts";
import type {
  CollaborativeEditor,
  EditorHost,
  editorProperty,
} from "../../src/bindings/collaborative.ts";
import { buildShell } from "../../src/boot/assets.ts";
import type { EditorRequest, TextEdit } from "../../src/protocol/mod.ts";

const origin = "https://shop.example";

/** What a person reads next to a text that they cannot edit. */
const reasons = {
  withheld: "This text is not shown to you, or it does not exist any more.",
  limit:
    "You have 1024 texts open for editing, which is the most. This text cannot be edited, and it does not show later changes.",
  changed: "This page has changed. Reload it to edit this text.",
  unsupported:
    "Editing this text here does not work yet. If the text has a page of its own, open that page to edit it.",
  unavailable:
    "The server cannot open this text now. Reload the page to try again.",
  unknown: "This text cannot be edited here.",
};

/** What the page of a test holds beside its editor. */
interface Fixture {
  readonly CollaborativeEditor: typeof CollaborativeEditor;
  readonly editorProperty: typeof editorProperty;
  editor: CollaborativeEditor;
  readonly sent: EditorRequest[];
  readonly edits: TextEdit[];

  /** The identifiers of the events that carry `edits`. */
  readonly ids: string[];
  host: EditorHost;
  readonly notices: string[];
  released: number;
}

type Page = Parameters<Parameters<typeof chrome>[0]>[0];

/** The address of the editor, whose number in its tab is 9. */
const address = {
  subId: 1,
  view: 2,
  hole: 3,
  at: {
    space: "a1".repeat(32),
    instance: "a2".repeat(32),
    path: [],
    planHash: "a3".repeat(32),
    template: 4,
    mount: 9,
  },
};

/** Shows one editor with the text and the title that its template passes. */
async function withEditor(run: (page: Page) => Promise<void>) {
  const { js } = await buildShell("src/bindings/collaborative.ts");
  const body = new TextDecoder().decode(js);
  await chrome(async (page) => {
    await page.route(
      "**/*",
      (route) =>
        new URL(route.request().url()).pathname === "/main.js"
          ? route.fulfill({ contentType: "text/javascript", body })
          : route.fulfill({
            contentType: "text/html",
            body:
              '<!doctype html><cf-code-editor></cf-code-editor><script type=module>import * as module from "/main.js";globalThis.fixture = { ...module, sent: [], edits: [], ids: [], notices: [], released: 0 }</script>',
          }),
    );
    await page.goto(origin);
    await page.evaluate(() => {
      const f: Fixture = Reflect.get(globalThis, "fixture");
      const element = document.querySelector<HTMLElement>("cf-code-editor")!;
      const refuse = () => {
        throw new Error("These tests need no offsets from the core");
      };
      f.host = {
        core: {
          deliver: refuse,
          submit: refuse,
          tick: refuse,
          unsubscribe: refuse,
        },
        send: (message) => !!f.sent.push(message),
        submit: (edit, id) => {
          f.edits.push(edit);
          f.ids.push(id);
        },
        unsaved: (notice) => f.notices.push(notice.textContent!),
      };
      f.editor = new f.CollaborativeEditor(element, f.host);
      f.editorProperty(element, "value")!("Bring plates");
      f.editorProperty(element, "title")!("Picnic");
    });
    await run(page);
  });
}

/** Opens the stream of the editor at version 4 of its text. */
async function open(page: Page) {
  await page.evaluate(async (address) => {
    const { editor }: Fixture = Reflect.get(globalThis, "fixture");
    editor.connect(address);
    await editor.receive({
      kind: "snapshot",
      seq: 1n,
      ...address,
      version: 4n,
      text: "Bring cups",
    });
  }, address);
}

/** Types two batches. The second waits for the answer to the first. */
async function type(page: Page) {
  const input = page.locator("textarea");
  await input.focus();
  await page.keyboard.press("End");
  await page.keyboard.type(" and");
}

describe("CollaborativeEditor", { ignore: unitOnly }, () => {
  it("shows the text, its highlights and why a person cannot change it", () =>
    withEditor(async (page) => {
      const element = page.locator("cf-code-editor");
      const input = element.locator("textarea");
      // Nothing says that the text is closed while its address is on the way.
      expect(await input.inputValue()).toBe("Bring plates");
      expect(await input.getAttribute("readonly")).toBe("");
      expect(await element.getByRole("note").innerText()).toBe("");
      await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        const element = document.querySelector<HTMLElement>("cf-code-editor")!;
        f.editorProperty(element, "highlights")!([
          { range: { from: 6, to: 12 }, active: true },
        ]);
        f.editor.close("unsupported");
      });
      await input.focus();
      await page.keyboard.type("!");
      expect(await input.inputValue()).toBe("Bring plates");
      expect(await element.getAttribute("title")).toBe("Picnic");
      expect(await element.getByRole("note").innerText())
        .toBe(reasons.unsupported);
      const mark = element.locator("mark.active");
      expect(await mark.allTextContents()).toEqual(["plates"]);
      await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        const element = document.querySelector<HTMLElement>("cf-code-editor")!;
        f.editorProperty(element, "value")!("Bring forks");
        f.editorProperty(element, "disabled")!(true);
      });
      expect(await input.inputValue()).toBe("Bring forks");
      expect(await input.isDisabled()).toBe(true);
      const bound = await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        f.editor.dispose(() => f.released++);
        const element = document.querySelector<HTMLElement>("cf-code-editor")!;
        return [
          f.released,
          f.sent.length,
          !!f.editorProperty(element, "value"),
        ];
      });
      expect(bound).toEqual([1, 0, false]);
      expect(await input.count()).toBe(0);
    }));

  it("edits the text at its address", () =>
    withEditor(async (page) => {
      await open(page);
      const input = page.locator("textarea");
      expect(await input.inputValue()).toBe("Bring cups");
      await type(page);
      const { actions, edits } = await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        return {
          actions: f.sent.map(({ action, at }) => ({ action, at })),
          edits: f.edits.map(({ base, ...edit }) => ({
            ...edit,
            base: String(base),
          })),
        };
      });
      const { at } = address;
      expect(actions).toEqual([
        { action: "snapshot", at },
        { action: "join", at },
      ]);
      expect(edits).toEqual([{
        ...address,
        base: "4",
        changes: [{ from: 10, to: 10, insert: " " }],
      }]);
    }));

  it("shows a text without its changes where the session has too many", () =>
    withEditor(async (page) => {
      await open(page);
      await page.evaluate(() => {
        const { editor }: Fixture = Reflect.get(globalThis, "fixture");
        editor.close("limit");
      });
      const input = page.locator("textarea");
      expect(await input.inputValue()).toBe("Bring cups");
      expect(await input.getAttribute("readonly")).toBe("");
      expect(await page.getByRole("note").innerText()).toBe(reasons.limit);
    }));

  const closing = ["withheld", "changed", "unavailable", "unknown"] as const;
  for (const reason of closing) {
    it(`says why a text is closed when the server answers "${reason}"`, () =>
      withEditor(async (page) => {
        await open(page);
        await page.evaluate((reason) => {
          const { editor }: Fixture = Reflect.get(globalThis, "fixture");
          editor.close(reason);
        }, reason);
        expect(await page.locator("textarea").inputValue())
          .toBe("Bring plates");
        expect(await page.getByRole("note").innerText()).toBe(reasons[reason]);
      }));
  }

  it("keeps what the person typed on the page after a refusal", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      await page.evaluate(() => {
        const { editor, ids }: Fixture = Reflect.get(globalThis, "fixture");
        editor.settle({
          kind: "refused",
          clientEventId: ids[0]!,
          reason: { class: "policy" },
          generation: 0n,
        });
      });
      const alert = page.getByRole("alert");
      expect(await alert.innerText()).toContain("This text was not saved:");
      expect(await alert.locator("p").textContent()).toBe(" and");
      // The page shows the report once the editor is gone.
      const notices = await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        f.editor.dispose(() => f.released++);
        return f.notices;
      });
      expect(notices).toEqual(["This text was not saved: and"]);
    }));

  it("keeps what the person typed on the page when the text closes", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      await page.evaluate(() => {
        const { editor }: Fixture = Reflect.get(globalThis, "fixture");
        editor.close("changed");
      });
      const input = page.locator("textarea");
      expect(await input.inputValue()).toBe("Bring plates");
      expect(await page.getByRole("note").innerText()).toBe(reasons.changed);
      // No answer has told whether the server stored the first letter.
      const alert = page.getByRole("alert");
      expect(await alert.innerText()).toContain(
        "This text may not have been saved:",
      );
      expect(await alert.locator("p").textContent()).toBe(" and");
    }));

  it("sends the last letters of an editor that the page has removed", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      const steps = await page.evaluate(async (address) => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        const steps: [number, string[], number][] = [];
        const step = () =>
          steps.push([
            f.edits.length,
            f.sent.slice(2).map((m) => m.action),
            f.released,
          ]);
        f.editor.dispose(() => f.released++);
        step();
        for (const version of [5n, 6n]) {
          await f.editor.receive({
            kind: "edit",
            seq: 2n,
            ...address,
            version,
            clientEventId: f.ids.at(-1),
            changes: version === 5n
              ? [{ from: 10, to: 10, insert: " " }]
              : [{ from: 11, to: 11, insert: "and" }],
          });
          step();
        }
        return steps;
      }, address);
      expect(steps).toEqual([[1, [], 0], [2, [], 0], [2, ["leave"], 1]]);
    }));

  it("sends the letters that an earlier page could not send", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      const result = await page.evaluate(async (address) => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        const typed = structuredClone(f.editor.unsaved()!);
        f.editor.drop();
        for (const list of [f.sent, f.edits]) list.length = 0;
        const [first] = f.ids.splice(0);
        const later = new f.CollaborativeEditor(
          document.createElement("div"),
          f.host,
        );
        later.finish(typed, address, () => f.released++);
        const opened = f.sent.map((m) => [
          m.action,
          m.action === "resume" && m.clientEventId === first &&
          Number(m.base),
        ]);
        const edits = [
          { version: 5n, clientEventId: first, insert: " " },
          { version: 6n, clientEventId: typed.next, insert: "and" },
        ];
        for (const { insert, ...edit } of edits) {
          const { from } = f.edits.at(-1)!.changes[0]!;
          await later.receive({
            kind: "edit",
            seq: 2n,
            ...address,
            ...edit,
            changes: [{ from, to: from, insert }],
          });
        }
        return {
          opened,
          same: f.ids[0] === first && f.ids[1] === typed.next,
          edits: f.edits.map((e) => [Number(e.base), ...e.changes]),
          released: f.released,
          notices: f.notices,
        };
      }, address);
      expect(result).toEqual({
        // Nobody sees this editor, so it shows no caret to others.
        opened: [["resume", 4]],
        same: true,
        edits: [
          [4, { from: 10, to: 10, insert: " " }],
          [5, { from: 11, to: 11, insert: "and" }],
        ],
        released: 1,
        notices: [],
      });
    }));

  it("shows letters of an earlier page that the server refuses", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      const result = await page.evaluate((address) => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        const typed = f.editor.unsaved()!;
        f.editor.drop();
        const later = new f.CollaborativeEditor(
          document.createElement("div"),
          f.host,
        );
        const settled: boolean[] = [];
        f.host.settled = (saved) => settled.push(saved);
        later.finish(typed, address, () => f.released++);
        // The person has lost the right to edit the text in between.
        later.settle({
          kind: "refused",
          clientEventId: f.ids[0]!,
          reason: { class: "policy" },
          generation: 0n,
        });
        return [f.notices, f.released, settled[0]];
      }, address);
      expect(result).toEqual([["This text was not saved: and"], 1, false]);
    }));

  it("stops waiting when an input method inserts nothing", () =>
    withEditor(async (page) => {
      await open(page);
      const result = await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        let settled = 0;
        f.host.settled = () => settled++;
        const input = document.querySelector("cf-code-editor")!.shadowRoot!
          .querySelector("textarea")!;
        input.dispatchEvent(new CompositionEvent("compositionstart"));
        const composing = f.editor.waits;
        input.dispatchEvent(new CompositionEvent("compositionend"));
        return [composing, f.editor.waits, settled];
      });
      expect(result).toEqual([true, false, 1]);
    }));

  it("shows letters of an earlier page that belong to a former history", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      const result = await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        const typed = f.editor.unsaved()!;
        f.editor.drop();
        for (const list of [f.sent, f.edits]) list.length = 0;
        const later = new f.CollaborativeEditor(
          document.createElement("div"),
          f.host,
        );
        later.lose(typed, () => f.released++);
        return [f.sent.length, f.edits.length, f.notices, f.released];
      });
      expect(result).toEqual([
        0,
        0,
        ["This text may not have been saved: and"],
        1,
      ]);
    }));

  it("reports lost letters of an editor that the page has removed", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      const result = await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        f.editor.dispose(() => f.released++);
        f.editor.settle({
          kind: "refused",
          clientEventId: f.ids[0]!,
          reason: { class: "policy" },
          generation: 0n,
        });
        return [f.notices, f.released];
      });
      expect(result).toEqual([["This text was not saved: and"], 1]);
    }));

  it("needs no stream to end after its last letters are saved", () =>
    withEditor(async (page) => {
      await open(page);
      await type(page);
      const result = await page.evaluate(async (address) => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        f.editor.dispose(() => f.released++);
        await f.editor.receive({
          kind: "edit",
          seq: 2n,
          ...address,
          version: 5n,
          clientEventId: f.ids[0],
          changes: [{ from: 10, to: 10, insert: " " }],
        });
        const before = f.released;
        f.editor.settle({
          kind: "committed",
          clientEventId: f.ids[1]!,
          generation: 0n,
          positions: { space: 1n },
          result: { kind: "withheld" },
          minted: [],
        });
        return [before, f.released, f.notices];
      }, address);
      expect(result).toEqual([0, 1, []]);
    }));

  it("asks a person to stay while the page holds letters it has not sent", () =>
    withEditor(async (page) => {
      await open(page);
      await page.locator("textarea").focus();
      await page.keyboard.type("!");
      const asks = await page.evaluate(() => {
        const f: Fixture = Reflect.get(globalThis, "fixture");
        const asks = () => {
          const leave = new Event("beforeunload", { cancelable: true });
          return !globalThis.dispatchEvent(leave);
        };
        // The only letter is on its way, until the connection drops.
        const sent = asks();
        f.editor.disconnect();
        const offline = asks();
        // The page goes, and the next one sends the letter.
        f.host.handsOver = () => true;
        const handsOver = asks();
        f.host.handsOver = () => false;
        const again = asks();
        f.editor.dispose();
        return [sent, offline, handsOver, again, asks()];
      });
      expect(asks).toEqual([false, true, false, true, false]);
    }));
});
