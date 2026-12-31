/** Builds a board of instance references in a temporary directory server. */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { emptyPlanLockForTestingOnly as emptyPlanLock } from "@commonfabric/pattern-language/for-testing-only";

import { RowDriver } from "../src/driver/mod.ts";
import { FrameWriter } from "../src/protocol/mod.ts";
import { mountSurvey } from "../test/chat-extensions/editor.ts";
import { instantiatePlan } from "../test/chat-extensions/instantiate.ts";
import { deployment, type Person } from "../test/chat-extensions/server.ts";
import { run } from "./browser.ts";
import { createSpace } from "./directory.ts";

/** The argument tags of a reference to an instance of the same space, and of any. */
const localInstance = 22, externalInstance = 29;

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
export async function board(
  url: string,
  identity: string,
  person: Pick<Person, "key">,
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
export async function call(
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
export async function show(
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
export async function withBoard(
  visit: (test: {
    url: string;
    identity: string;
    person: Person;
    own: Awaited<ReturnType<typeof board>>;
    open: (page: Page) => ReturnType<typeof mountSurvey>;
    openAsWriter: (page: Page) => ReturnType<typeof mountSurvey>;
  }) => Promise<void>,
  pattern?: string,
) {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/client/demo/main.ts",
  ]);
  await deployment(
    true,
    async (url, identity, [person, writer], grant, wasm) => {
      const own = await board(url, identity, person, pattern);
      try {
        const open = (page: Page) =>
          mountSurvey(page, person, identity, own.space, bundle, wasm);
        const openAsWriter = async (page: Page) => {
          await grant(own.space, writer);
          return mountSurvey(page, writer, identity, own.space, bundle, wasm);
        };
        await visit({ url, identity, person, own, open, openAsWriter });
      } finally {
        await own.driver.close();
      }
    },
  );
}
