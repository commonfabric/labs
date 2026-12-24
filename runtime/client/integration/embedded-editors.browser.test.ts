/** Checks where text typed into an editor of a shown instance is stored. */

import { expect } from "@std/expect";

import type { Locator, Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { emptyPlanLockForTestingOnly as emptyPlanLock } from "@commonfabric/pattern-language/for-testing-only";

import { RowDriver } from "../src/driver/mod.ts";
import { FrameWriter } from "../src/protocol/mod.ts";
import { mountSurvey } from "../test/chat-extensions/editor.ts";
import { instantiatePlan } from "../test/chat-extensions/instantiate.ts";
import { deployment, type Person } from "../test/chat-extensions/server.ts";
import { chrome, run, unitOnly } from "./browser.ts";
import { createSpace } from "./directory.ts";

/** The argument tags of a string, and of a reference to an instance of the same space, and of any. */
const textArgument = 4, localInstance = 22, externalInstance = 29;

/** What a place shows when its instance cannot be drawn (CLIENT-41). */
const unavailable = "This item is not available.";

/**
 * A card with a name, a public text and a private one, which shows the cards
 * that it lists. Its editors have the same view and the same holes in every
 * card.
 */
const source = `
import {handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type Private = Confidential<Default<Text,"">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type Entry = {card: InstanceRef<{title: string}>};
type State = {title: Default<string,"Card">; name: Default<string,"">; open: Default<Text,"">; secret: Private; cards: Default<Entry[],[]>};
const add = handler<Entry,Pick<State,"cards">>(({card},s)=>{s.cards.push({card});});
const write = handler<{text: string},Pick<State,"open">>(({text},s)=>{s.open=text;});
const rename = handler<{detail: {value: string}},Pick<State,"name">>(({detail},s)=>{s.name=detail.value;});
export const Card = pattern((s: PatternState<State>)=>({
  title: s.title, add: add(s), write: write(s),
  [UI]: <main>
    <h2>{s.title}</h2><cf-input value={s.name} oncf-input={rename(s)}/><em>{s.name}</em>
    <cf-code-editor $value={s.open}/><cf-code-editor $value={s.secret}/>
    {s.cards.map((entry)=><section>{entry.card}</section>)}
  </main>
}));
`;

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

/** Installs a plan under a lineage reserved for a new space. */
async function save(driver: RowDriver, lineage: string, source: string) {
  const { result } = await driver.save(
    {
      entry: "main.tsx",
      modules: new Map([["main.tsx", new TextEncoder().encode(source)]]),
      lock: new TextEncoder().encode(emptyPlanLock(lineage)),
    },
    "update",
    undefined,
    {
      condition: { kind: "first" },
      clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
    },
  );
  expect(result.kind === "accepted" && result.outcome.kind).toBe("committed");
}

/** Creates a space with the plan of `pattern`, and an instance as its root. */
async function board(
  url: string,
  identity: string,
  person: Person,
  pattern = source,
) {
  const lineage = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const { space } = await createSpace(url, identity, person.key, lineage);
  const driver = await RowDriver.connectDirectory(
    url,
    person.key,
    identity,
    space,
  );
  await save(driver, lineage, pattern);
  const create = async (root: boolean) => {
    const made = await instantiatePlan(driver, lineage, new Map(), root);
    if (!made.instance) throw new Error(JSON.stringify(made));
    return made.instance;
  };
  return { space, driver, create, root: await create(true) };
}

/** Calls a verb whose event is a record of one field, which `write` encodes. */
async function call(
  driver: RowDriver,
  instance: string,
  name: string,
  write: (w: FrameWriter) => void,
) {
  const target = await driver.describe(instance);
  const verb = target.exports.find((e) => e.name === name);
  if (verb?.kind !== "verb" || verb.event.kind !== "record") {
    throw new Error("Missing verb");
  }
  const w = new FrameWriter("payload");
  w.u32(1);
  w.u32(verb.event.fields[0].id);
  write(w);
  const options = { instance, planHash: target.planHash };
  const reply = await driver.call(verb.id, w.finish(), options);
  expect(reply.kind).toBe("committed");
}

/** Adds the card `shown` of `space` to the cards that `card` shows. */
async function show(
  driver: RowDriver,
  card: string,
  shown: string,
  space?: string,
) {
  // The session can name an instance only after it has seen it.
  await (space ? driver.forSpace(space) : driver).describe(shown);
  await call(driver, card, "add", (w) => {
    w.u8(space ? externalInstance : localInstance);
    if (space) w.bytes(Uint8Array.fromHex(space));
    w.bytes(Uint8Array.fromHex(shown));
  });
}

/** Runs `visit` with a board and a way to open its page. */
async function withBoard(
  visit: (test: {
    url: string;
    identity: string;
    person: Person;
    own: Awaited<ReturnType<typeof board>>;
    open: (page: Page) => ReturnType<typeof mountSurvey>;
  }) => Promise<void>,
  pattern?: string,
) {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/client/demo/main.ts",
  ]);
  await deployment(true, async (url, identity, [person], _grant, wasm) => {
    const own = await board(url, identity, person, pattern);
    try {
      const open = (page: Page) =>
        mountSurvey(page, person, identity, own.space, bundle, wasm);
      await visit({ url, identity, person, own, open });
    } finally {
      await own.driver.close();
    }
  });
}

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

describe("A page with editors that shows other cards", {
  ignore: unitOnly,
}, () => {
  it("opens around cards that it cannot draw, and saves its own texts", () =>
    withBoard(
      async ({ url, identity, person, own: { driver, root }, open }) => {
        const other = await board(url, identity, person);
        await other.driver.close();
        await show(driver, root, root);
        await show(driver, root, other.root, other.space);
        await chrome(async (page) => {
          const { errors } = await open(page);
          await saved(own(page), 0, ["", ""]);
          expect(await page.locator("main > section").allInnerTexts())
            .toEqual([unavailable, unavailable]);
          // The card of the other space has no editor here to type in.
          expect(await page.locator("cf-code-editor").count()).toBe(2);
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
            const input = card.nth(n).locator("textarea");
            await input.focus();
            await input.evaluate((node: HTMLTextAreaElement) =>
              node.setSelectionRange(node.value.length, node.value.length)
            );
            await input.pressSequentially(text);
          }
        };
        /** Waits until both places show `texts` and nothing is unsaved. */
        const shows = async (page: Page, texts: string[]) => {
          const sections = page.locator("main > section");
          for (const place of [0, 1]) {
            for (const [n, text] of texts.entries()) {
              const editor = sections.nth(place).locator("cf-code-editor")
                .nth(n);
              await editor.evaluate(
                async (node: HTMLElement, text) => {
                  const input = node.shadowRoot!.querySelector("textarea")!;
                  while (
                    input.value !== text || node.dataset.pending !== "false"
                  ) await new Promise(requestAnimationFrame);
                },
                text,
              );
            }
          }
        };

        await shows(page, ["Bring plates", ""]);
        await type(upper!, [" and cups", "for me"]);
        await shows(page, ["Bring plates and cups", "for me"]);
        await type(lower!, [" today", " alone"]);
        const both = ["Bring plates and cups today", "for me alone"];
        await shows(page, both);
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
        await shows(again, both);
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
        const part = page.locator("header textarea");
        const items = page.locator("section textarea");
        /** Waits until the editor shows its saved text. */
        const text = (editor: Locator, value: string) =>
          editor.evaluate(async (node: HTMLTextAreaElement, value) => {
            while (node.value !== value || node.readOnly) {
              await new Promise(requestAnimationFrame);
            }
          }, value);

        for (const count of [1, 2]) {
          await page.getByRole("button", { name: "Add" }).click();
          await items.nth(count - 1).waitFor();
        }
        // The button can close the part before the letters are confirmed.
        await text(part, "");
        await part.pressSequentially("left");
        await turn.click();
        await text(part, "");
        await part.pressSequentially("right");
        await turn.click();
        await text(part, "left");
        for (const item of await items.all()) await text(item, "right");
        await items.last().press("End");
        await items.last().pressSequentially("!");
        await text(items.first(), "right!");
        await turn.click();
        await text(part, "right!");
        expect(errors).toEqual([]);
      });
    }, conditional));
});
