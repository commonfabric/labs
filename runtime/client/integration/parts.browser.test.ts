/** A page opens instance references over its own session (CLIENT-41). */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import {
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
} from "../src/protocol/mod.ts";
import { board, show, withBoard } from "./board.ts";
import { chrome, type Page, unitOnly } from "./browser.ts";

/** Every row has a known height, including before the card opens. */
function cards(count = 1, gap = 0) {
  const add = count === 1
    ? "s.cards.push({card})"
    : `for (const n of [${
      Array.from({ length: count }, (_, i) => i)
    }]) {s.cards.push({card});}`;
  return `
import {handler,pattern,TITLE,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Entry = {card: InstanceRef<{title: string}>};
type State = {title: Default<string,"Card">; cards: Default<Entry[],[]>};
const add = handler<Entry,State>(({card},s)=>{${add};});
export const Card = pattern((s: PatternState<State>)=>({
  title: s.title, add: add(s), [TITLE]: s.title,
  [UI]: <main>
    <input aria-label="Draft"/>
    <div style="height: ${gap}px"/>
    {s.cards.map((entry)=><section style="height: 120px; contain: paint">{entry.card}</section>)}
  </main>
}));
`;
}

/** Records every page subscription, including a request which never gets a reply. */
function openings(page: Page, plans?: number[]) {
  const ids: string[] = [];
  page.on("websocket", (socket) => {
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string" || payload[5] !== 0) return;
      const message = decodeClientMessage(new Uint8Array(payload));
      if (message.kind === "subscribe" && message.page) {
        ids.push(message.space);
        plans?.push(message.heldPlanHashes.length);
      }
    });
  });
  return ids;
}

/**
 * Holds the first part at the wire or replaces its reply. The server test
 * a_subscription_to_the_page_of_an_instance_gets_its_view checks the real
 * reply from a directory connected to a second server.
 */
async function intercept(page: Page, refusal?: "not-supported") {
  const arrived = Promise.withResolvers<void>();
  const resume = Promise.withResolvers<void>();
  let first = true;
  await page.routeWebSocket(/.*/, (socket) => {
    const server = socket.connectToServer();
    server.onMessage(async (bytes) => {
      if (first && typeof bytes !== "string" && bytes[5] === 4) {
        const message = decodeServerMessage(new Uint8Array(bytes));
        if (message.kind === "first" && message.subId !== 1) {
          first = false;
          arrived.resolve();
          if (refusal) {
            const { seq, subId, requestId } = message;
            socket.send(Buffer.from(encodeMessage({
              kind: "refusal",
              seq,
              subId,
              requestId,
              reason: "refused",
              code: refusal,
            })));
            return;
          }
          await resume.promise;
        }
      }
      socket.send(bytes);
    });
  });
  return { arrived: arrived.promise, resume: resume.resolve };
}

describe("A page opens its parts", { ignore: unitOnly }, () => {
  for (
    const where of [
      "the same instance",
      "the same space",
      "another space",
      "another server",
    ]
  ) {
    it(
      "opens a reference to " + where,
      () =>
        withBoard(async ({ own, open, url, identity, person }) => {
          const other = where.startsWith("another")
            ? await board(url, identity, person, cards())
            : undefined;
          await other?.driver.close();
          const card = other?.root ??
            (where === "the same instance"
              ? own.root
              : await own.create(false));
          await show(own.driver, own.root, card, other?.space);
          await chrome(async (page) => {
            const remote = where === "another server";
            if (remote) await intercept(page, "not-supported");
            const plans: number[] = [];
            const opened = openings(page, plans);
            const { errors, sockets } = await open(page);
            const part = page.locator("cf-part");
            if (remote) await part.getByText(/not supported yet/).waitFor();
            else if (where === "the same instance") {
              await part.getByRole("link").waitFor();
            } else await part.locator("input").waitFor();
            expect(await part.count()).toBe(1);
            expect(sockets.length).toBe(1);
            expect(opened).toEqual(
              where === "the same instance" ? [] : [other?.space ?? own.space],
            );
            // Only a place in this space can name the page's pinned plan.
            if (where === "the same space") expect(plans).toEqual([1]);
            if (other) expect(plans).toEqual([0]);
            expect(errors).toEqual([]);
          });
        }, cards()),
    );
  }

  it("keeps the other part and the page usable after a refusal", () =>
    withBoard(async ({ own, openAsWriter, url, identity, person }) => {
      const other = await board(url, identity, person, cards());
      await other.driver.close();
      await show(own.driver, own.root, other.root, other.space);
      await show(own.driver, own.root, await own.create(false));
      await chrome(async (page) => {
        const { errors } = await openAsWriter(page);
        await page.locator("cf-part").getByText(/cannot open/).waitFor();
        await page.locator("cf-part input").fill("still here");
        expect(await page.locator("input").count()).toBe(2);
        expect(errors).toEqual([]);
      });
    }, cards()));

  it("links back to the page at the end of a cycle", () =>
    withBoard(async ({ own, open }) => {
      const second = await own.create(false);
      await show(own.driver, own.root, second);
      await show(own.driver, second, own.root);
      await chrome(async (page) => {
        const opened = openings(page);
        const { errors } = await open(page);
        await page.locator("cf-part cf-part a").waitFor();
        expect(opened).toEqual([own.space]);
        expect(errors).toEqual([]);
      });
    }, cards()));

  it("opens a distant place on Tab and goes into it on the next Tab", () =>
    withBoard(async ({ own, open }) => {
      await show(own.driver, own.root, await own.create(false));
      await chrome(async (page) => {
        const { errors } = await open(page);
        const place = page.locator("cf-part");
        await place.and(page.locator('[tabindex="0"]')).waitFor();
        await page.locator("input").first().press("Tab");
        await place.locator("input").waitFor();
        expect(await place.evaluate((el) => el.matches(":focus"))).toBe(true);
        await page.keyboard.press("Tab");
        expect(await place.locator("input:focus").count()).toBe(1);
        expect(errors).toEqual([]);
      });
    }, cards(1, 3000)));

  it("keeps the caret and draft when a part arrives", () =>
    withBoard(async ({ own, open }) => {
      await show(own.driver, own.root, await own.create(false));
      await chrome(async (page) => {
        const reply = await intercept(page);
        const { errors } = await open(page);
        await page.getByText("Loading…").waitFor();
        await reply.arrived;
        const draft = page.locator("input").first();
        await draft.fill("ab");
        await draft.press("ArrowLeft");
        reply.resume();
        await page.locator("cf-part input").waitFor();
        await page.keyboard.type("x");
        expect(await draft.inputValue()).toBe("axb");
        expect(errors).toEqual([]);
      });
    }, cards()));

  it("opens only the cards within a screen of the viewport out of 200", () =>
    withBoard(async ({ own, open }) => {
      await show(own.driver, own.root, await own.create(false));
      await chrome(async (page) => {
        const opened = openings(page);
        const { errors } = await open(page);
        const places = page.locator("cf-part");
        await places.nth(199).waitFor({ state: "attached" });
        const near = await places.evaluateAll((nodes) =>
          nodes.filter((el) =>
            el.getBoundingClientRect().top <= 2 * innerHeight
          ).length
        );
        expect(near).toBeGreaterThan(1);
        expect(near).toBeLessThan(20);
        await places.nth(near - 1).locator("input").waitFor();
        expect(opened.length).toBe(near);
        await places.last().scrollIntoViewIfNeeded();
        await places.last().locator("input").waitFor();
        expect(await places.first().locator("input").count()).toBe(1);
        expect(opened.length).toBeLessThan(40);
        expect(errors).toEqual([]);
      });
    }, cards(200)));

  for (const form of [false, true]) {
    it(
      "draws a note made by a handler " +
        (form ? "beside a draft" : "without fields"),
      () =>
        withBoard(
          async ({ open }) => {
            await chrome(async (page) => {
              const { errors } = await open(page);
              await page.getByRole("button", { name: "Make" }).click();
              await page.locator("cf-part b", { hasText: "made" }).waitFor();
              expect(errors).toEqual([]);
            });
          },
          `
import {pattern,handler,UI,type Default,type PerSession,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type State = {notes: Default<{note: InstanceRef<{name:string}>}[],[]>};
export const Note = pattern((_:PatternState<{}>)=>({name:"Note",[UI]:<b>made</b>}));
const make = handler<void,State>((_,s)=>{
  const note: InstanceRef<{name:string}> = Note({});
  s.notes.push({note});
});
${
            form
              ? 'const Form = pattern((s:PatternState<{draft:PerSession<Default<string,"">>}>)=>({[UI]:<i>{s.draft}</i>}));'
              : ""
          }
export default pattern((s:PatternState<State>)=>({
  [UI]:<main><button onClick={make(s)}>Make</button>${form ? "<Form/>" : ""}
  {s.notes.map(row=><section>{row.note}</section>)}</main>
}));
`,
        ),
    );
  }
});
