/**
 * Runs the survey Home with labeled fixtures on the shared development host.
 * Pass --serve --port 8093 to listen on loopback or --verify to run Chrome.
 */

import { expect } from "@std/expect";

import { runNativePlan } from "../../../base/pattern-compiler/test/harness/native.ts";

import {
  absent,
  bindings,
  launch,
  type SeedRow,
  type Sessions,
} from "./fabrichat-browser.ts";

const favorite = "Orchard notebook";
const group = "Garden stewards";
const space = "Greenhouse";
const summary = "Seed inventory";

/** Keeps the owner column public so the pattern can choose its unavailable arm. */
const rows: SeedRow[] = [
  {
    relation: "/PerSpace",
    fields: { owner: { principal: true }, defaultAppUrl: "" },
  },
  {
    relation: "directory.items",
    id: "item",
    private: true,
    fields: { title: favorite, summary },
  },
  {
    relation: "directory",
    id: "space",
    private: true,
    fields: { title: space, summary, items: [{ ref: "item" }] },
  },
  {
    relation: "favorites",
    private: true,
    fields: {
      item: { ref: "item" },
      discoveryTags: [],
      userTags: [],
      spaceName: group,
    },
  },
];

/** Exercises the compiled actions independently of the browser transport. */
async function checkActions({ compiled, owner, pages }: Sessions) {
  const { lock, plan, planBytes } = compiled;
  const visitor = await pages[1].locator("select").inputValue();
  expect(visitor).not.toBe(owner);
  const inputs = Object.fromEntries(
    bindings(compiled).map((
      [input, relation, field],
    ) => [input, { relation, id: 1, field }]),
  );
  const relation = lock.relations.active["entry#Home.directory.items"];
  const fields = lock.fields[relation].active;
  const rows: {
    relation: number;
    id: number;
    fields: Record<number, unknown>;
  }[] = [{
    relation,
    id: 2,
    fields: { [fields.title]: favorite, [fields.summary]: summary },
  }];
  const values: Record<string, unknown> = { owner, tab: 1, defaultAppUrl: "" };
  for (const [key, id] of Object.entries(lock.relations.active)) {
    if (!key.startsWith("entry#Home/")) continue;
    rows.push({
      relation: id,
      id: 1,
      fields: Object.fromEntries(
        Object.entries(lock.fields[id].active).map((
          [name, f],
        ) => [f, values[name]]),
      ),
    });
  }
  const item = { 0: { relation, id: 2 } };
  function turn(name: string, issuer: string, ingress: number, event: object) {
    const handler = lock.handlers.active["entry#" + name];
    const args = [
      event,
      ...[...plan.handlers.get(handler)!.state].sort(([a], [b]) => a - b).map((
        [, id],
      ) => inputs[id]),
    ];
    return { handler, args, bindings: inputs, issuer, ingress };
  }
  const handlerRuns = [
    ...[1, 0, 2].map((tab, i) => turn("selectTab", owner, i + 1, { 0: tab })),
    turn("addFavorite", owner, 4, item),
    turn("removeFavorite", owner, 5, item),
    turn("addFavorite", visitor, 6, item),
  ];
  const results = await runNativePlan<
    {
      fault: string | null;
      changes: { create?: string; remove?: string; relation?: number }[];
    }[]
  >({ plan: planBytes.toHex(), rows, handlerRuns }, "exec");
  for (const { fault } of results.slice(0, 5)) expect(fault).toBeNull();
  const added = results[3].changes[0];
  expect(added.relation).toBe(lock.relations.active["entry#Home.favorites"]);
  expect(added.create).toBeDefined();
  expect(results[4].changes[0].remove).toBe(added.create);
  expect(results[5].fault).toBe("Only the Home owner can make this change.");
  expect(results[5].changes).toEqual([]);
  console.log(
    "Native exec passed three owner tab actions, favorite creation and removal, and a refused visitor write.",
  );
}

/** Requires the actual owner before exercising the owner's controls. */
async function exercise(sessions: Sessions) {
  const [alice, bob] = sessions.pages;
  await bob.getByText("Home unavailable", { exact: true }).waitFor();
  const withheld = async () => {
    expect(await bob.locator("#app button").count()).toBe(0);
    for (const value of [favorite, group, space, summary]) {
      await absent(sessions, 1, value);
    }
  };
  await withheld();
  console.log(
    "Viewer 1 received Home unavailable. Four private fixture strings absent.",
  );
  await checkActions(sessions);
  if (await alice.locator("select").inputValue() !== sessions.owner) {
    throw new Error(
      "Viewer 0 is not the seeded owner. The server generates fresh development signers after installation.",
    );
  }
  const button = (name: string) =>
    alice.getByRole("button", { name, exact: true });
  await button("overview").click();
  await alice.getByText(favorite, { exact: true }).waitFor();
  await button("spaces").click();
  await alice.getByText("Managed spaces").waitFor();
  await alice.getByText("Shared directory").waitFor();
  await button("favorites").click();
  await button("Remove favorite").click();
  await alice.getByText(favorite).waitFor({ state: "detached" });
  await withheld();
  throw new Error(
    "The Home template has no add favorite control. Browser add and denied write remain unverified.",
  );
}

if (import.meta.main) await launch("home", 8093, rows, exercise);
