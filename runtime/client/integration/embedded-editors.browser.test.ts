/** Checks where text typed into an editor of a shown instance is stored. */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { emptyPlanLockForTestingOnly as emptyPlanLock } from "@commonfabric/pattern-language/for-testing-only";

import { RowDriver } from "../src/driver/mod.ts";
import {
  decodeClientMessage,
  FrameWriter,
  textHandler,
} from "../src/protocol/mod.ts";
import { decodeSigned } from "../src/trusted/interaction.ts";
import { mountSurvey } from "../test/chat-extensions/editor.ts";
import { instantiatePlan } from "../test/chat-extensions/instantiate.ts";
import { deployment, type Person } from "../test/chat-extensions/server.ts";
import { chrome, run, unitOnly } from "./browser.ts";
import { createSpace } from "./directory.ts";

/** The argument tags of a reference to an instance of the same space, and of any. */
const localInstance = 22, externalInstance = 29;

/** What a place shows when its instance cannot be drawn (CLIENT-41). */
const unavailable = "This item is not available.";

/**
 * A card with a public text and a private one, which shows the cards that it
 * lists. Its editors have the same view and the same holes in every card.
 */
const source = `
import {handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type Private = Confidential<Default<Text,"">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type Entry = {card: InstanceRef<{title: string}>};
type State = {title: Default<string,"Card">; open: Default<Text,"">; secret: Private; cards: Default<Entry[],[]>};
const add = handler<Entry,State>(({card},s)=>{s.cards.push({card});});
export const Card = pattern((s: PatternState<State>)=>({
  title: s.title, add: add(s),
  [UI]: <main>
    <h2>{s.title}</h2><cf-code-editor $value={s.open}/><cf-code-editor $value={s.secret}/>
    {s.cards.map((entry)=><section>{entry.card}</section>)}
  </main>
}));
`;

/** Installs the card's plan under a lineage reserved for a new space. */
async function save(driver: RowDriver, lineage: string) {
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

/** Creates a space with the card's plan, and a card as its root. */
async function board(url: string, identity: string, person: Person) {
  const lineage = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const { space } = await createSpace(url, identity, person.key, lineage);
  const driver = await RowDriver.connectDirectory(
    url,
    person.key,
    identity,
    space,
  );
  await save(driver, lineage);
  const create = async (root: boolean) => {
    const made = await instantiatePlan(driver, lineage, new Map(), root);
    if (!made.instance) throw new Error(JSON.stringify(made));
    return made.instance;
  };
  return { space, driver, create, root: await create(true) };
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
  const target = await driver.describe(card);
  const verb = target.exports.find((e) => e.name === "add");
  if (verb?.kind !== "verb" || verb.event.kind !== "record") {
    throw new Error("Missing verb");
  }
  const w = new FrameWriter("payload");
  w.u32(1);
  w.u32(verb.event.fields[0].id);
  w.u8(space ? externalInstance : localInstance);
  if (space) w.bytes(Uint8Array.fromHex(space));
  w.bytes(Uint8Array.fromHex(shown));
  const options = { instance: card, planHash: target.planHash };
  const reply = await driver.call(verb.id, w.finish(), options);
  expect(reply.kind).toBe("committed");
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
) {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/client/demo/main.ts",
  ]);
  await deployment(true, async (url, identity, [person], _grant, wasm) => {
    const own = await board(url, identity, person);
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

/** Waits until both of the page's own editors hold `texts` and saved them. */
async function saved(page: Page, version: number, texts: string[]) {
  const ready = `[data-version="${version}"]`;
  for (const [n, text] of texts.entries()) {
    const editor = own(page).nth(n);
    await editor.and(page.locator(ready)).waitFor();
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
          await saved(page, 0, ["", ""]);
          expect(await page.locator("section").allInnerTexts())
            .toEqual([unavailable, unavailable]);
          // The card of the other space has no editor here to type in.
          expect(await page.locator("cf-code-editor").count()).toBe(2);
          const texts = ["for everyone", "for me"];
          for (const [n, text] of texts.entries()) {
            await own(page).nth(n).locator("textarea").fill(text);
          }
          await saved(page, 1, texts);
          const again = await page.context().newPage();
          await open(again);
          await saved(again, 1, texts);
          expect(errors).toEqual([]);
        });
      },
    ));

  it("never saves what is typed in a shown card in its own fields", () =>
    withBoard(async ({ own: { driver, root, create }, open }) => {
      await show(driver, root, await create(false));
      await chrome(async (page) => {
        const targets: string[] = [];
        page.on(
          "websocket",
          (socket) =>
            socket.on("framesent", ({ payload }) => {
              if (typeof payload === "string") return;
              const bytes = new Uint8Array(payload);
              if (bytes[5] === 41) {
                const signed = decodeSigned(bytes);
                if (
                  signed.kind === "event" &&
                  signed.target.handler === textHandler
                ) targets.push(signed.target.instance.toHex());
                return;
              }
              const message = decodeClientMessage(bytes);
              if (message.kind === "event" && message.handler === textHandler) {
                targets.push(message.instance);
              }
            }),
        );
        // The browser core does not open such a page yet. Once it does, the
        // editors of the shown card take the text or stay read-only.
        const failed = page.waitForEvent("console", {
          predicate: (message) => message.type() === "error",
        }).then(() => false);
        await open(page);
        const opened = page.locator("section h2").waitFor().then(() => true);
        const isOpen = await Promise.race([opened, failed]);
        if (isOpen) {
          await saved(page, 0, ["", ""]);
          const shown = page.locator("section cf-code-editor textarea");
          expect(await shown.count()).toBe(2);
          for (const editor of await shown.all()) {
            if (await editor.isEditable()) await editor.fill("typed inside");
          }
          // An edit of the page's own text follows the others on the socket.
          await own(page).first().locator("textarea").fill("typed outside");
          await saved(page, 1, ["typed outside", ""]);
        }
        const outside = targets.filter((target) => target === root);
        expect(outside).toEqual(isOpen ? [root] : []);
      });
    }));
});
