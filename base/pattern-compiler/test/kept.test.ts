import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { lowerDeclarations } from "../src/lower/declarations/mod.ts";
import { createPatternProgram } from "../src/lower/source.ts";
import { runNativePlan } from "./harness/native.ts";
import { compilePatternSource } from "../src/mod.ts";

const entry = "/kept.ts";
const fixture = `
  import {
    handler, pattern, searchText, type Default, type Kept, type PatternState,
    type PerSession, type PerSpace,
  } from "@commonfabric/pattern-language";

  interface Note { title: string; tags: string[]; rank: number }
  interface Tag { tag: string; title: string }
  interface State {
    notes: PerSpace<Default<Note[], []>>;
    threshold: PerSession<Default<number, 0>>;
  }
`;

function source(body: string, declarations = "") {
  return {
    [entry]: fixture + `
      ${declarations}
      export const Notes = pattern((state: PatternState<State>) => {
        ${body}
      });
    `,
  };
}

describe("kept", () => {
  it("allocates a relation layout for the erased Kept annotation", () => {
    const program = createPatternProgram(
      source(`
      const tags: Kept<Tag[]> = state.notes.flatMap(
        note => note.tags.map(tag => ({ tag, title: note.title })),
      );
      return { tags };
    `),
      entry,
    );
    const declarations = lowerDeclarations(program, {
      lineage: new Uint8Array(32),
      handlerState: true,
      updateLock: true,
    });
    expect(declarations.diagnostics).toEqual([]);
    const kept = [...declarations.symbols.keptByPath.values()];
    expect(kept).toHaveLength(1);
    expect(kept[0].declaration.name.getText()).toBe("tags");
    expect(kept[0].row.fields.size).toBe(2);
  });

  it("maintains flatMap occurrences and matching join pairs after each edit", async () => {
    const files = source(
      `
      const tags: Kept<Tag[]> = state.notes.flatMap(
        note => note.tags.map(tag => ({ tag, title: note.title })),
      );
      const matches: Kept<Note[]> = state.notes.flatMap(
        note => state.other.filter(row => row.title === note.title),
      );
      const positive: Kept<Note[]> = state.notes.filter(note => note.rank > 0);
      const labels: Kept<Tag[]> = state.notes.map(
        note => ({ tag: note.title, title: note.title }),
      );
      return { tags, matches, positive, labels, change: change(state) };
    `,
      `
      interface State { other: PerSpace<Default<Note[], []>> }
      const change = handler<{ step: number }, Pick<State,"notes">>(
        ({step}, state) => {
          if(step === 1) state.notes.push({title:"A",rank:1,tags:["red","red"]});
          if(step === 2) state.notes.push({title:"B",rank:0,tags:["blue"]});
          if(step === 3) {
            const row = state.notes.find(note => note.rank === 1);
            if(row !== undefined) {
              row.title = "B";
              row.tags = ["green"];
            }
          }
          if(step >= 4) {
            const row = state.notes.find(note => note.rank === step-4);
            if(row !== undefined) state.notes.remove(row);
          }
        },
      );
    `,
    );
    const result = compilePatternSource(files, entry);
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const { plan, lock } = result;
    const relation = (name: string) =>
      lock.relations.active["entry#Notes." + name];
    const queries = new Map<string, number>();
    for (
      const [name, identity] of Object.entries({
        tags: "SubKey",
        matches: "Join",
        positive: "Input",
        labels: "Input",
      })
    ) {
      const rel = lock.relations.active["entry#Notes/kept:" + name];
      const source = plan.relations.get(rel)!.source;
      if (source.variant !== "Derived") throw new Error();
      expect(source.kind.variant).toBe("Kept");
      const query = plan.queries.get(source.query)!;
      expect(query.identity.variant).toBe(identity);
      expect(query.evaluation.variant).toBe("Incremental");
      expect(
        [...plan.interface.queries.values()].find((q) =>
          q.name.current === name
        )?.query,
      ).toBe(source.query);
      queries.set(name, source.query);
    }
    const other = [{ title: "A", rank: 2, tags: ["right"] }, {
      title: "B",
      rank: 3,
      tags: [],
    }];
    const a = { title: "A", rank: 1, tags: ["red", "red"] };
    const b = { title: "B", rank: 0, tags: ["blue"] };
    const edited = { ...a, title: "B", tags: ["green"] };
    const snapshots = [[], [a], [a, b], [edited, b], [edited], []];
    const request = {
      plan: result.planBytes.toHex(),
      rows: other.map((item, i) => ({
        relation: relation("other"),
        id: i + 1,
        fields: Object.fromEntries(
          Object.entries(item).map((
            [k, v],
          ) => [lock.fields[relation("other")].active[k], v]),
        ),
      })),
      handlerRuns: snapshots.map((_, step) => ({
        handler: lock.handlers.active["entry#change"],
        args: [{ 0: step }],
        ingress: step + 1,
        bindings: {},
      })),
    };
    const runs = await runNativePlan<
      {
        fault: string | null;
        queries: Record<number, Record<number, unknown>[]>;
      }[]
    >(request);
    for (const [i, notes] of snapshots.entries()) {
      const run = runs[i];
      expect(run.fault).toBeNull();
      for (
        const [name, expected] of Object.entries({
          tags: notes.flatMap((note) =>
            note.tags.map((tag) => ({ tag, title: note.title }))
          ),
          matches: notes.flatMap((note) =>
            other.filter((row) => row.title === note.title)
          ),
          positive: notes.filter((note) => note.rank > 0),
          labels: notes.map((note) => ({ tag: note.title, title: note.title })),
        })
      ) {
        const fields =
          lock.fields[lock.relations.active["entry#Notes/kept:" + name]].active;
        expect(
          run.queries[queries.get(name)!].map((row) =>
            Object.fromEntries(
              Object.entries(fields).map(([k, id]) => [k, row[id]]),
            )
          ),
        ).toEqual(expected);
      }
    }
  });

  it("reads a kept projection through its derived relation", async () => {
    const result = compilePatternSource(
      source(`
      const tags: Kept<Tag[]> = state.notes.flatMap(
        note => note.tags.map(tag => ({ tag, title: note.title })),
      );
      return { matches: tags.filter(item => item.tag === "green") };
    `),
      entry,
    );
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const relation = result.lock.relations.active["entry#Notes/kept:tags"];
    const [query] = result.plan.interface.queries.values();
    expect(result.plan.queries.get(query.query)?.nodes[0].operator).toEqual({
      variant: "Scan",
      relation,
    });
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  it("refuses a floating-point sum inside a kept declaration", () => {
    const files = source(`
      const rows: Kept<Note[]> = state.notes.map(note => ({
        ...note, rank: note.tags.map(t => t.length / 3).reduce((a, b) => a + b, 0),
      }));
      return { rows };
    `);
    const result = compilePatternSource(files, entry);
    expect(result.accepted).toBe(false);
    const errors = result.diagnostics.filter(({ rule }) => rule === "LANG-83");
    expect(errors).toHaveLength(1);
    expect(errors[0].message).toMatch(/incremental form/i);
    const [start, end] = [errors[0].start.offset, errors[0].end.offset];
    expect(files[entry].slice(start, end)).toContain("state.notes.map(");
  });

  it("reports why a session range filter uses recomputing search", () => {
    const result = compilePatternSource(
      source(`
      const range = state.notes.filter(note => note.rank > state.threshold);
      return { hits: searchText(range, "plum", { fields: row => [row.title] }) };
    `),
      entry,
    );
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const notices = result.diagnostics.filter(({ rule }) =>
      rule === "SEARCH-40"
    );
    expect(notices).toHaveLength(1);
    expect(notices[0].message).toMatch(
      /filter.*parameter equality.*recomputes.*Kept would be refused/i,
    );
  });

  it("reports flatMap fan-out as a reason for recomputing search", () => {
    const result = compilePatternSource(
      source(`
      const tags = state.notes.flatMap(
        note => note.tags.map(tag => ({ tag, title: note.title })),
      );
      return { hits: searchText(tags, "plum", { fields: row => [row.tag] }) };
    `),
      entry,
    );
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const notices = result.diagnostics.filter(({ rule }) =>
      rule === "SEARCH-40"
    );
    expect(notices).toHaveLength(1);
    expect(notices[0].message).toMatch(
      /flatMap.*several elements.*recomputes/i,
    );
  });
});
