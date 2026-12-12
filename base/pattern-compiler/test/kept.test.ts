import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { lowerDeclarations } from "../src/lower/declarations/mod.ts";
import { createPatternProgram } from "../src/lower/source.ts";
import { compilePatternSource } from "../src/mod.ts";

const entry = "/kept.ts";
const fixture = `
  import {
    pattern, searchText, type Default, type Kept, type PatternState,
    type PerSession, type PerSpace,
  } from "@commonfabric/pattern-language";

  interface Note { title: string; tags: string[]; rank: number }
  interface Tag { tag: string; title: string }
  interface State {
    notes: PerSpace<Default<Note[], []>>;
    threshold: PerSession<Default<number, 0>>;
  }
`;

function source(body: string) {
  return {
    [entry]: fixture + `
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
