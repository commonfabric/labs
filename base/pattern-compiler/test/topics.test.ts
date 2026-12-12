/** Exercises the unmodified Topics survey against a supplied embedding snapshot. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { createPatternProgram } from "../src/lower/source.ts";
import { compilePatternSource } from "../src/mod.ts";
import { runNativePlan } from "./harness/native.ts";
import { runPlainProbe } from "./harness/plain-module.ts";
import { topicsPlan } from "./harness/topics-scale.ts";

type Fields = Record<string, unknown>;
type Ref = { relation: number; id: string };
type Run = {
  fault: string | null;
  queries: Record<number, Record<number, unknown>[]>;
  changes: (Fields & { create?: string })[];
};

/** Converts plain records to the fixture's ordered columns, preserving row identity. */
function encoded(value: unknown, references: Map<object, Ref>): unknown {
  if (Array.isArray(value)) {
    return value.map((item) => encoded(item, references));
  }
  if (value === null || typeof value !== "object") return value;
  const reference = references.get(value);
  if (reference) return reference;
  const record = value as Fields;
  const payload = Object.fromEntries(
    Object.keys(record).sort().map((
      key,
      i,
    ) => [i, encoded(record[key], references)]),
  );
  if (record.kind === "agent" || record.kind === "profile") {
    return { tag: record.kind === "agent" ? 0 : 1, payload };
  }
  return payload;
}

describe("Topics", () => {
  it("edits the first, middle and last of 4,000 topics by identity in both engines", async () => {
    const { result, relation, fields } = topicsPlan();
    const { plan, lock } = result;
    for (
      const entry of [
        ...plan.interface.queries.values(),
        ...plan.interface.verbs.values(),
      ]
    ) {
      expect(entry.work.firstResultRoundTrips).toBe(1);
    }
    const update = [...plan.interface.verbs.values()].find((v) =>
      v.name.current === "updateTopic"
    )!;
    expect(update.work.relationsScanned.size).toBe(0);
    expect(update.work.referenceHops).toBeGreaterThan(0);
    const space = lock.relations.active["entry#Topics/PerSpace"];
    const rows = Array.from({ length: 4000 }, (_, i) => ({
      relation,
      id: i + 1,
      fields: {
        [fields.number]: i + 1,
        [fields.title]: `Topic ${i + 1}`,
        [fields.body]: "",
        [fields.filed]: {
          0: i + 1,
          1: { tag: 0, payload: { 0: "agent", 1: "Alice", 2: "alice" } },
        },
      },
    }));
    const targets = [1, 2000, 4000, 4001];
    const handlerRuns = targets.map((id, index) => ({
      handler: update.handler,
      fuel: 1_000_000,
      issuer: "alice",
      time: 5000 + index,
      ingress: index + 1,
      args: [{
        0: { tag: 1, payload: { 0: "title", 1: `Edited ${id}` } },
        1: { tag: 0, payload: { 0: "agent", 1: "Alice" } },
        2: { relation, id },
      }, { relation: space, id: 1, field: lock.fields[space].active.profile }],
    }));
    for (const engine of ["exec", "reference"] as const) {
      const runs = await runNativePlan<Run[]>({
        plan: result.planBytes.toHex(),
        rows: [...rows, {
          relation: space,
          id: 1,
          fields: {
            [lock.fields[space].active.profile]: { 0: "Alice", 1: "alice" },
          },
          integrity: {
            [lock.fields[space].active.profile]: [{
              represents_principal: { subject: "alice" },
            }],
          },
        }],
        handlerRuns,
      }, engine);
      expect(runs.length).toBe(targets.length);
      for (const [index, id] of targets.entries()) {
        const { fault, changes } = runs[index];
        if (id === 4001) {
          expect(fault).toBe("Topic unavailable.");
          expect(changes).toEqual([]);
          continue;
        }
        expect(fault).toBeNull();
        expect(changes).toHaveLength(2);
        const set = "cfrow1:" + id.toString(16).padStart(64, "0");
        expect(changes[0]).toEqual({
          relation,
          set,
          field: fields.title,
          value: `Edited ${id}`,
        });
        expect(changes[1].set).toBe(set);
        expect(changes[1].field).toBe(fields.titleEdit);
      }
    }
  });

  it("returns the newest 50 of 4,000 topics under the browser budget in both engines", async () => {
    const result = await new Deno.Command("cargo", {
      args: [
        "test",
        "--locked",
        "-p",
        "commonfabric-core-exec",
        "--test",
        "topics_scale",
        "compiled_topics_activity_at_browser_budget",
        "--",
        "--exact",
      ],
      cwd: new URL("../../../runtime/core/", import.meta.url),
    }).output();
    const log = new TextDecoder().decode(result.stdout) +
      new TextDecoder().decode(result.stderr);
    if (!result.success) throw new Error(log);
    expect(log).toContain("1 passed");
  });

  it("verifies and executes filing, activity, backlinks and both demand-driven searches", async () => {
    const entry = "/survey/topics/main.ts";
    const files = {
      [entry]: Deno.readTextFileSync(
        new URL("../../pattern-language" + entry, import.meta.url),
      ),
    };
    const result = compilePatternSource(files, entry);
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const { plan, lock } = result;
    expect(plan.handlers.size).toBe(8);
    const bindings: Record<
      number,
      { relation: number; id: number; field: number }
    > = {};
    const rows = [];
    const singletons = new Map<string, number>();
    for (const scope of ["PerSpace", "PerUser", "PerSession"]) {
      const relation = lock.relations.active["entry#Topics/" + scope];
      const fields: Record<number, unknown> = {};
      for (
        const [name, field] of Object.entries(lock.fields[relation].active)
      ) {
        singletons.set(name, relation);
        for (const prefix of ["input", "state"]) {
          bindings[lock.exports.active[prefix + ":entry#Topics." + name]] = {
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
      ["setSearch", { 0: 0, 1: "" }],
      ["updateTopic", {
        0: { tag: 1, payload: { 0: "title", 1: " Brunch " } },
        1: agent,
        2: first,
      }],
      ["link", {
        0: {
          tag: 0,
          payload: {
            0: "Menu",
            1: "add",
            2: "doc",
            3: "https://example.test/menu",
          },
        },
        1: agent,
        2: first,
      }],
      ["changeWindow", { 0: 1 }],
      ["file", { 1: agent, 2: "   " }],
      ["updateTopic", {
        0: { tag: 1, payload: { 0: "title", 1: " " } },
        1: agent,
        2: second,
      }],
    ] as const;
    const handlerRuns = events.map(([name, event, save], index) => {
      const handler = lock.handlers.active["entry#" + name];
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
    const runs = await runNativePlan<Run[]>({
      plan: result.planBytes.toHex(),
      rows,
      handlerRuns,
    });
    expect(new Set(handlerRuns.map(({ handler }) => handler))).toEqual(
      new Set(plan.handlers.keys()),
    );
    expect(runs.length).toBe(events.length);
    runPlainProbe(createPatternProgram(files, entry), entry, {
      name: "Topics",
      inputs: () => ({
        args: [],
        embeddings: [
          ...["Lunch\n", "Plans\n", "food"].map((text) => ({
            sink: "embedder",
            text,
            response: {
              status: "ready" as const,
              modelDigest: "01".repeat(32),
              values: text.startsWith("Plans") ? [0, 1] : [1, 0],
            },
          })),
          {
            sink: "embedder",
            text: "pending",
            response: { status: "pending" },
          },
          {
            sink: "embedder",
            text: "error",
            response: { status: "error", message: "Unavailable" },
          },
        ],
      }),
      observe(exports) {
        const references = new Map<object, Ref>();
        const wire = (value: unknown) => encoded(value, references);
        const changes: Fields[] = [];
        const singleton = "cfrow1:" + "1".padStart(64, "0");
        const modes = ["activity", "meaning", "words"];
        const watch = (target: Fields, row?: Ref) =>
          new Proxy(target, {
            set(object, name: string, value) {
              const relation = row?.relation ?? singletons.get(name)!;
              changes.push({
                set: row?.id ?? singleton,
                relation,
                field: lock.fields[relation].active[name],
                value: name === "mode" ? modes.indexOf(value) : wire(value),
              });
              return Reflect.set(object, name, value);
            },
          });
        let current: Run;
        // Pair freshly allocated source objects with their native row IDs.
        const collection = (name: string) => {
          const relation = lock.relations.active["entry#Topics." + name];
          const items: Fields[] = [];
          items.push = (value: Fields) => {
            const id = current.changes[changes.length]?.create;
            if (!id) throw new Error("Missing creation of " + name);
            const ref = { relation, id };
            const item = watch(value, ref);
            references.set(item, ref);
            const fields = Object.fromEntries(
              Object.entries(value).map((
                [key, v],
              ) => [lock.fields[relation].active[key], wire(v)]),
            );
            changes.push({ create: id, relation, fields });
            return Array.prototype.push.call(items, item);
          };
          return items;
        };
        const topics = collection("topics");
        const state = watch({
          topics,
          comments: collection("comments"),
          links: collection("links"),
          mentions: collection("mentions"),
          filedCount: 0,
          lastNumber: 0,
          shown: 50,
          mode: "activity",
          query: "",
          profile: { displayName: "Alice", principal: "alice" },
        });
        const evaluate = exports.Topics as (state: Fields) => Fields;
        const signature = { kind: "agent", name: "Alice" };
        const plainEvents = [
          () => ({ title: "Lunch", signature }),
          () => ({ title: "Plans", signature: { kind: "profile" } }),
          () => ({
            topic: topics[0],
            signature,
            action: { kind: "add", text: "Pizza" },
          }),
          () => ({ source: topics[1], target: topics[0], include: true }),
          () => ({ number: 1 }),
          () => ({ mode: "words", text: " Lunch " }),
          () => ({ mode: "meaning", text: "food" }),
          () => ({ mode: "meaning", text: "pending" }),
          () => ({ mode: "meaning", text: "error" }),
          () => ({ mode: "activity", text: "" }),
          () => ({
            topic: topics[0],
            signature,
            action: { kind: "title", text: " Brunch " },
          }),
          () => ({
            topic: topics[0],
            signature,
            action: {
              kind: "add",
              url: "https://example.test/menu",
              linkKind: "doc",
              caption: "Menu",
            },
          }),
          () => ({ direction: "more" }),
          () => ({ title: "   ", signature }),
          () => ({
            topic: topics[1],
            signature,
            action: { kind: "title", text: " " },
          }),
        ];
        expect(plainEvents.length).toBe(events.length);
        for (const [index, [name]] of events.entries()) {
          current = runs[index];
          changes.length = 0;
          const invoke = evaluate(state)[name] as (
            event: Fields,
            context: Fields,
          ) => void;
          let fault: string | null = null;
          try {
            invoke(plainEvents[index](), { issuer: "alice", time: index + 1 });
          } catch (error) {
            if (!(error instanceof Error)) throw error;
            fault = error.message;
          }
          expect({ index, name, fault: current.fault }).toEqual({
            index,
            name,
            fault,
          });
          expect({ index, name, changes: current.changes }).toEqual({
            index,
            name,
            changes,
          });
          const plain = evaluate(state);
          for (
            const { name: { current: key }, query } of plan.interface.queries
              .values()
          ) {
            expect({ index, key, rows: current.queries[query] }).toEqual({
              index,
              key,
              rows: wire(plain[key]),
            });
          }
          for (const [id, output] of plan.interface.outputs) {
            const key = output.name.current;
            const actual = current.queries[plan.views.get(id)!.query][0][0];
            const value = plain[key];
            let expected = wire(value);
            if (key === "vectorQuery" && value) {
              const { pending, error, result } = value as Fields;
              expected = {
                1: pending,
                ...(error ? { 0: error } : {}),
                ...(result ? { 2: [1, 0] } : {}),
              };
            }
            expect({ index, key, actual: actual ?? undefined }).toEqual({
              index,
              key,
              actual: expected,
            });
          }
        }
      },
    });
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
      plan.views.get(lock.exports.active["output:entry#Topics.vectorQuery"])!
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
