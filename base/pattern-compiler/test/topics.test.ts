/** Exercises the unmodified Topics survey against a supplied embedding snapshot. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { compilePatternSource } from "../src/mod.ts";
import { runNativePlan } from "./harness/native.ts";

describe("Topics", () => {
  it("verifies and executes filing, activity, backlinks and both demand-driven searches", async () => {
    const entry = "/survey/topics/main.ts";
    const result = compilePatternSource({
      [entry]: Deno.readTextFileSync(
        new URL("../../pattern-language" + entry, import.meta.url),
      ),
    }, entry);
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const { plan, lock } = result;
    expect(plan.handlers.size).toBe(8);
    const bindings: Record<
      number,
      { relation: number; id: number; field: number }
    > = {};
    const rows = [];
    for (const scope of ["PerSpace", "PerUser", "PerSession"]) {
      const relation = lock.relations.active["main.ts#Topics/" + scope];
      const fields: Record<number, unknown> = {};
      for (
        const [name, field] of Object.entries(lock.fields[relation].active)
      ) {
        for (const prefix of ["input", "state"]) {
          bindings[lock.exports.active[prefix + ":main.ts#Topics." + name]] = {
            relation,
            id: 1,
            field,
          };
        }
        if (name !== "selectedNumber") {
          fields[field] = name === "profile"
            ? { 0: "Alice", 1: "alice" }
            : name === "shown"
            ? 50
            : name === "query"
            ? ""
            : 0;
        }
      }
      rows.push({
        relation,
        id: 1,
        fields,
        integrity: scope === "PerSpace"
          ? {
            [lock.fields[relation].active.profile]: [{
              represents_principal: { subject: "alice" },
            }],
          }
          : {},
      });
    }
    const agent = { tag: 0, payload: { 0: "agent", 1: "Alice" } };
    const profile = { tag: 1, payload: { 0: "profile" } };
    const first = { created: "first" }, second = { created: "second" };
    const events = [
      ["file", { 1: agent, 2: "Lunch" }, "first"],
      ["file", { 1: profile, 2: "Plans" }, "second"],
      ["comment", {
        0: { tag: 0, payload: { 0: "add", 1: "Pizza" } },
        1: agent,
        2: first,
      }],
      ["mention", { 0: true, 1: second, 2: first }],
      ["selectTopic", { 0: 1 }],
      ["setSearch", { 0: 2, 1: " Lunch " }],
      ["setSearch", { 0: 1, 1: "food" }],
      ["setSearch", { 0: 1, 1: "pending" }],
      ["setSearch", { 0: 1, 1: "error" }],
    ] as const;
    const handlerRuns = events.map(([name, event, save], index) => {
      const handler = lock.handlers.active["main.ts#" + name];
      const args = [
        event,
        ...[...plan.handlers.get(handler)!.state].sort(([a], [b]) => a - b).map(
          ([, input]) => bindings[input],
        ),
      ];
      return {
        handler,
        args,
        issuer: "alice",
        time: index + 1,
        ingress: index + 1,
        bindings,
        save,
        embeddings: index === 6
          ? { embedder: { "Lunch\n": [1, 0], "Plans\n": [0, 1], food: [1, 0] } }
          : index >= 7
          ? { embedder: { pending: null, error: "Unavailable" } }
          : {},
      };
    });
    type RecordRow = Record<number, unknown>;
    const runs = await runNativePlan<
      { fault: string | null; queries: Record<number, RecordRow[]> }[]
    >({ plan: result.planBytes.toHex(), rows, handlerRuns });
    for (const run of runs) expect(run.fault).toBeNull();
    const query = (i: number, name: string) =>
      runs[i].queries[
        [...plan.interface.queries.values()].find((q) =>
          q.name.current === name
        )!.query
      ];
    expect(query(2, "activity")[0][0]).toBe(1);
    expect(query(2, "activity")[0][1]).toBe(3);
    expect(query(4, "mentionedBy").length).toBe(1);
    expect(query(4, "comments").length).toBe(1);
    expect(query(5, "textHits").length).toBe(1);
    expect(query(5, "vectors").length).toBe(0);
    expect(query(6, "vectors").map((item) => item[0])).toEqual([0, 1]);
    const vector =
      plan.views.get(lock.exports.active["output:main.ts#Topics.vectorQuery"])!
        .query;
    expect(runs[7].queries[vector][0][0]).toEqual({ 1: true });
    expect(runs[8].queries[vector][0][0]).toEqual({
      0: "Unavailable",
      1: false,
    });
    expect(query(7, "vectors")).toEqual([]);
    expect(query(8, "vectors")).toEqual([]);
  });
});
