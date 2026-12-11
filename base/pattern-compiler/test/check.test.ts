import { expect } from "@std/expect";
import ts from "typescript";

import {
  checkPattern,
  type PatternCheckResult,
} from "@commonfabric/pattern-compiler";
import { describe, it } from "@commonfabric/test-support/test";

import authoring from "../../pattern-language/src/authoring.ts" with {
  type: "text",
};
import jsxRuntime from "../../pattern-language/src/jsx-runtime.ts" with {
  type: "text",
};
import entry from "../../pattern-language/src/mod.ts" with { type: "text" };
import plainEval from "../../pattern-language/src/plain-eval.ts" with {
  type: "text",
};
import searchLog from "../../pattern-language/src/search-log.ts" with {
  type: "text",
};
import search from "../../pattern-language/src/search.ts" with { type: "text" };
import tokenizer from "../../pattern-language/src/tokenizer.ts" with {
  type: "text",
};
import unicode from "../../pattern-language/src/unicode-data.json" with {
  type: "json",
};
import fabrichat from "../../pattern-language/survey/fabrichat/main.tsx" with {
  type: "text",
};
import home from "../../pattern-language/survey/home/main.tsx" with {
  type: "text",
};
import lunchPoll from "../../pattern-language/survey/lunch-poll/main.tsx" with {
  type: "text",
};
import mixedBoard from "../../pattern-language/survey/mixed-board/main.tsx" with {
  type: "text",
};
import mixedList from "../../pattern-language/survey/mixed-list/main.tsx" with {
  type: "text",
};
import topics from "../../pattern-language/survey/topics/main.ts" with {
  type: "text",
};
import cfc from "../../static/assets/types/cfc.ts" with { type: "text" };
// @ts-types="./fixtures/source-text.d.ts"
import api from "../../static/assets/types/commonfabric.d.ts" with {
  type: "text",
};
// @ts-types="./fixtures/source-text.d.ts"
import dom from "../../static/assets/types/dom.d.ts" with { type: "text" };
// @ts-types="./fixtures/source-text.d.ts"
import es from "../../static/assets/types/es2023.d.ts" with { type: "text" };
// @ts-types="./fixtures/source-text.d.ts"
import jsx from "../../../runtime/html/src/jsx.d.ts" with { type: "text" };

const library = {
  "/authoring.ts": authoring,
  "/jsx-runtime.ts": jsxRuntime,
  "/mod.ts": entry,
  "/plain-eval.ts": plainEval,
  "/search-log.ts": searchLog,
  "/search.ts": search,
  "/tokenizer.ts": tokenizer,
  "/unicode-data.json": JSON.stringify(unicode),
  "/cfc.ts": cfc,
  "/api.d.ts": api,
  "/lib.d.ts": `${es}\n${dom}`,
  "/jsx.d.ts": jsx,
};

const paths: Record<string, string> = {
  "@commonfabric/pattern-language": "/mod.ts",
  "@commonfabric/pattern-language/jsx-runtime": "/jsx-runtime.ts",
  "@commonfabric/api": "/api.d.ts",
  "@commonfabric/api/cfc-authoring": "/cfc.ts",
  "commonfabric": "/api.d.ts",
};

const defaultOptions: ts.CompilerOptions = {
  strict: true,
  target: ts.ScriptTarget.ESNext,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  allowImportingTsExtensions: true,
  resolveJsonModule: true,
  noEmit: true,
  skipLibCheck: true,
  types: [],
  jsx: ts.JsxEmit.ReactJSX,
  jsxImportSource: "@commonfabric/pattern-language",
  paths: Object.fromEntries(
    Object.entries(paths).map(([key, path]) => [key, [path]]),
  ),
};

function check(
  source: string,
  file = "/fixture.tsx",
  helpers = {},
): PatternCheckResult {
  const files = new Map(
    Object.entries({ ...library, ...helpers, [file]: source }),
  );
  const readFile = (name: string) => files.get(name);
  const fileExists = (name: string) => files.has(name);
  const host: ts.CompilerHost = {
    fileExists,
    readFile,
    getSourceFile: (name, options) => {
      const text = readFile(name);
      return text === undefined
        ? undefined
        : ts.createSourceFile(name, text, options, true);
    },
    getDefaultLibFileName: () => "/lib.d.ts",
    getCurrentDirectory: () => "/",
    getCanonicalFileName: (name) => name,
    getNewLine: () => "\n",
    useCaseSensitiveFileNames: () => true,
    writeFile: () => {},
  };
  return checkPattern(
    ts.createProgram([file, "/jsx.d.ts"], defaultOptions, host),
  );
}

const imports = `
  import {
    type Confidential, type Default, type Kept, type Members,
    type PatternRef, type PatternState, type PerRowRef, type PerSession, type HandlerContext,
    type PerSpace, type PerUser, type Principal, type Statement,
    type Verb, type Writable, handler, pattern, UI, cfcAtom, toVector,
  } from "@commonfabric/pattern-language";
`;

interface Case {
  readonly rule: string;
  readonly behavior: string;
  readonly accepted: string;
  readonly rejected: string;
  readonly span: string;
}

const cases: readonly Case[] = [
  {
    rule: "LANG-96",
    behavior: "rejects nulls in nested stored rows",
    accepted:
      `interface Row { details: { kind: "ok"; values: (string | undefined)[] } | { kind: "empty" } }
      export default pattern<{ rows: PerSpace<Row[]> }>(() => ({}));`,
    rejected:
      `interface Row { details: { kind: "ok"; values: (string | null)[] } | { kind: "empty" } }
      export default pattern<{ rows: PerSpace<Row[]> }>(() => ({}));`,
    span: "(string | null)[]",
  },
  {
    rule: "LANG-96",
    behavior: "rejects nulls in inputs even when a wrapper erases them",
    accepted:
      `export default pattern<{ slot: PerSpace<Default<string, "">> }>(() => ({}));`,
    rejected:
      `export default pattern<{ slot: PerSpace<Default<string | null, "">> }>(() => ({}));`,
    span: "string | null",
  },
  {
    rule: "LANG-97",
    behavior: "rejects null in explicit and inferred outputs",
    accepted: `export default pattern<{}, { label?: string }>(() => {
      const external: string | null = JSON.parse('"pear"');
      return { label: external ?? undefined };
    });`,
    rejected: `export default pattern<{}>(() => ({ label: null }));`,
    span: "null",
  },
  {
    rule: "LANG-98",
    behavior: "rejects null in event and query parameters",
    accepted:
      `const update = handler<{ next?: string }, { value?: string }>((event, state) => { state.value = event.next; });
      export default pattern<{ query: (key?: string) => string[]; value?: string }>(
        (state) => ({ update: update(state), values: state.query(undefined) }),
      );`,
    rejected: `const update = handler<{ next: string | null }, {}>(() => {});
      export default pattern<{ query: (key: string | null) => string[] }>(() => ({}));`,
    span: "string | null",
  },
  {
    rule: "LANG-9",
    behavior: "rejects a Map as a stored field",
    accepted:
      `export default pattern<{ entries: { key: string; value: number }[] }>(
      ({ entries }) => {
        const values = new Map<string, number>();
        for (const { key, value } of entries) values.set(key, value);
        return { size: values.size };
      },
    );`,
    rejected:
      `export default pattern<{ values: Map<string, number> }>(() => ({}));`,
    span: "Map<string, number>",
  },
  {
    rule: "LANG-10",
    behavior: "requires row references to originate in the runtime",
    accepted: `interface Row { label: string }
      export default pattern<{ rows: Row[] }, { row?: Row }>(({ rows }) => ({ row: rows.find(() => true) }));`,
    rejected: `interface Row { label: string }
      export default pattern<{ rows: Row[] }, { row?: Row }>(() => ({ row: "chosen" as unknown as Row }));`,
    span: '"chosen" as unknown as Row',
  },
  {
    rule: "LANG-12",
    behavior: "rejects multiple scope wrappers through an alias",
    accepted: `type Scoped<T extends object> = PerUser<T>;
      export default pattern<{ row: Scoped<{ value: number }>; selected?: PerSession<number> }>(() => ({}));`,
    rejected: `type Scoped<T extends object> = PerUser<T>;
      export default pattern<{ row: PerSpace<Scoped<{ value: number }>> }>(() => ({}));`,
    span: "PerSpace<Scoped<{ value: number }>>",
  },
  {
    rule: "LANG-14",
    behavior: "requires an exact default value",
    accepted:
      `export default pattern<{ total: Default<number, 0> }>(() => ({}));`,
    rejected:
      `export default pattern<{ total: Default<number, number> }>(() => ({}));`,
    span: "number",
  },
  {
    rule: "LANG-16",
    behavior: "requires a writable reference for a passed field",
    accepted: `type Child = { value: Writable<number> };
      const update = handler<void, Child>((_, state) => { state.value.set(1); });
      const Panel = pattern<Child>((state) => ({ update: update(state) }));
      export default pattern<Child>((state) => ({ [UI]: <Panel value={state.value} /> }));`,
    rejected: `type Child = { value: number };
      const update = handler<void, Child>((_, state) => { state.value = 1; });
      const Panel = pattern<Child>((state) => ({ update: update(state) }));
      export default pattern<Child>((state) => ({ [UI]: <Panel value={state.value} /> }));`,
    span: "state.value",
  },
  {
    rule: "LANG-15",
    behavior: "rejects assignment to a statement issuer",
    accepted: `interface Entry extends Statement { value: number }
      const add = handler<void, { rows: Entry[] }>((_, { rows }) => { rows.push({ value: 1 }); });
      export default pattern<{ rows: Entry[] }>((state) => ({ add: add(state) }));`,
    rejected: `interface Entry extends Statement { value: number }
      const check = handler<void, { rows: Entry[] }>((_, { rows }, ctx) => {
        const row = rows[0]; row.issuer = ctx.issuer;
      });
      export default pattern<{ rows: Entry[] }>((state) => ({ check: check(state) }));`,
    span: "row.issuer",
  },
  {
    rule: "LANG-17",
    behavior: "requires an explicit undefined instead of a field deletion",
    accepted:
      `handler<void, { field?: string }>((_, row) => { row.field = undefined; });`,
    rejected:
      `handler<void, { field?: string }>((_, row) => { delete row.field; });`,
    span: "delete row.field",
  },
  {
    rule: "LANG-18",
    behavior: "distinguishes absent rows from absent fields",
    accepted:
      `export default pattern<{ rows: { field?: string }[] }>(({ rows }) => {
      const row = rows.find(() => true);
      return { text: row === undefined ? undefined : row.field };
    });`,
    rejected:
      `export default pattern<{ rows: { field?: string }[] }>(({ rows }) => {
      const row = rows.find(() => true); return { text: row?.field };
    });`,
    span: "row?.field",
  },
  {
    rule: "LANG-19",
    behavior: "checks Object.assign against the target row's field types",
    accepted: `handler<void, { count: number }>((_, state) => {
      const changes: Partial<{ count: number }> = { count: 1 };
      Object.assign(state, changes);
    });`,
    rejected: `handler<void, { count: number }>((_, state) => {
      Object.assign(state, { invented: 1 });
      Object.assign(state, { count: "wrong" });
    });`,
    span: "{ invented: 1 }",
  },
  {
    rule: "LANG-21",
    behavior: "requires a declared decoding boundary",
    accepted: `export default pattern<{ text: string }>(({ text }) => {
      const decoded: { label: string | null } = JSON.parse(text);
      return { label: decoded.label ?? undefined };
    });`,
    rejected: `export default pattern<{ text: string }>(({ text }) => {
      const decoded = JSON.parse(text); return { size: 1 };
    });`,
    span: "JSON.parse(text)",
  },
  {
    rule: "LANG-23",
    behavior: "requires structured policy atoms rather than bare strings",
    accepted: `type Reader = { kind: "reader"; role: "member" };
      export default pattern<{ value: Confidential<string, readonly [Reader]> }>(() => ({}));`,
    rejected:
      `export default pattern<{ value: Confidential<string, readonly ["member"]> }>(() => ({}));`,
    span: 'readonly ["member"]',
  },
  {
    rule: "LANG-27",
    behavior: "rejects a policy alias whose constant uses a runtime call",
    accepted: `const clauses = [{ kind: "reader", role: "member" }] as const;
      type Policy<T, A extends readonly unknown[]> = Confidential<T, A>;
      export default pattern<{ text: Policy<string, typeof clauses> }>(() => ({}));`,
    rejected: `function classify(): "member" { return "member"; }
      const clauses = [{ kind: "reader", role: classify() }] as const;
      type Policy<T, A extends readonly unknown[]> = Confidential<T, A>;
      export default pattern<{ text: Policy<string, typeof clauses> }>(() => ({}));`,
    span: "Policy<string, typeof clauses>",
  },
  {
    rule: "LANG-32",
    behavior:
      "rejects caller-supplied opaque authority regardless of the field name",
    accepted: `handler<{ claimedLabel: string }, {}>((_, __, context) => {
      const actor: Principal = context.issuer;
    });`,
    rejected: `type Authority = Principal;
      handler<{ nested: { claimedLabel: Authority } }, {}>(() => {});`,
    span: "Authority",
  },
  {
    rule: "LANG-32",
    behavior: "reserves a projected context type independently of field names",
    accepted: `handler<{ date: number }, {}>((event, _, context) => {
      const entered = event.date; const executed = context.time;
    });`,
    rejected: `type RuntimeTime = HandlerContext["time"];
      handler<{ date: RuntimeTime }, {}>(() => {});`,
    span: "RuntimeTime",
  },
  {
    rule: "LANG-33",
    behavior: "rejects a runtime context mutation through Object.assign",
    accepted:
      `handler<void, { count: number }>((_, state, context) => { state.count = context.time + 1; });`,
    rejected:
      `handler<void, {}>((_, __, context) => { Object.assign(context, { time: 0 }); });`,
    span: "context",
  },
  {
    rule: "LANG-35",
    behavior: "admits functions and rejects classes and generators",
    accepted:
      `function total(values: number[]): number { return values.reduce((acc, n) => acc + n, 0); }
      export default pattern<{}>(() => ({ total: total([1, 2]) }));`,
    rejected:
      `class Counter { value = 1; get count(): number { return this.value; } }
      function* values(): Generator<number> { yield 1; }`,
    span: "this",
  },
  {
    rule: "LANG-36",
    behavior: "rejects writes to a copy of a destructured field",
    accepted:
      `handler<void, { count: number }>((_, state) => { state.count += 1; });`,
    rejected: `handler<void, { count: number }>((_, state) => {
      let { count } = state; count += 1;
    });`,
    span: "count",
  },
  {
    rule: "LANG-37",
    behavior:
      "rejects bulk collection rewrites while admitting local array operations",
    accepted: `interface Entry { count: number }
      handler<void, { entries: Entry[] }>((_, { entries }) => {
        const ordered = entries.slice(); ordered.reverse();
        const first = ordered[0]; if (first !== undefined) entries.remove(first);
      });`,
    rejected: `interface Entry { count: number }
      handler<void, { entries: Entry[] }>((_, { entries }) => { entries.reverse(); });`,
    span: "entries.reverse()",
  },
  {
    rule: "LANG-40",
    behavior: "rejects catching a refusal",
    accepted: `handler<{ value: number }, {}>(({ value }) => {
      if (value < 0) throw new Error("outside range");
    });`,
    rejected:
      `handler<void, {}>(() => { try { throw new Error("stop"); } catch {} });`,
    span: 'try { throw new Error("stop"); } catch {}',
  },
  {
    rule: "LANG-41",
    behavior: "rejects async functions and awaits",
    accepted:
      `handler<void, { time: number }>((_, state, ctx) => { state.time = ctx.time; });`,
    rejected: `handler<void, {}>(async () => { await Promise.resolve(1); });`,
    span: "async",
  },
  {
    rule: "LANG-42",
    behavior: "requires a handler export to be a bound verb",
    accepted:
      `const increment = handler<void, { count: number }>((_, state) => { state.count++; });
      export default pattern<{ count: number }>((state) => ({ increment: increment(state) }));`,
    rejected:
      `export const increment = handler<void, { count: number }>((_, state) => { state.count++; });`,
    span: "handler<void, { count: number }>((_, state) => { state.count++; })",
  },
  {
    rule: "LANG-45",
    behavior: "identifies legacy wrappers through their import binding",
    accepted: `function computed(read: () => number) { return 1; }
      export default pattern<{}>(() => ({ result: computed(() => 2) }));`,
    rejected: `import { computed as deriveView } from "commonfabric";
      const result = deriveView(() => 2);`,
    span: "deriveView(() => 2)",
  },
  {
    rule: "LANG-46",
    behavior: "reports a derived write through two helpers at the outer call",
    accepted: `function read(row: { count: number }) { return row.count + 1; }
      function project(row: { count: number }) { return read(row); }
      export default pattern<{ count: number }>((state) => ({ next: project(state) }));`,
    rejected: `function change(row: { count: number }) { row.count++; }
      function project(row: { count: number }) { change(row); }
      export default pattern<{ count: number }>((state) => { project(state); return {}; });`,
    span: "project(state)",
  },
  {
    rule: "LANG-47",
    behavior: "requires time and randomness from context",
    accepted:
      `handler<void, { n: number }>((_, state, ctx) => { state.n = ctx.time + ctx.random(); });
      export default pattern<{}>((_, ctx) => ({ day: ctx.utcDay }));`,
    rejected:
      `export default pattern<{}>(() => ({ day: Date["now"](), n: Math.random(), other: new Date() }));`,
    span: 'Date["now"]',
  },
  {
    rule: "LANG-53",
    behavior: "rejects author-supplied JSX keys",
    accepted: `export default pattern<{}>(() => ({ [UI]: <span>Hi</span> }));`,
    rejected:
      `export default pattern<{}>(() => ({ [UI]: <span key="made-up">Hi</span> }));`,
    span: 'key="made-up"',
  },
  {
    rule: "LANG-56",
    behavior: "checks a native event binding against its admitted target type",
    accepted: `const save = handler<void, {}>(() => {});
      export default pattern<{}>((state) => ({ [UI]: <button onClick={save(state)}>Save</button> }));`,
    rejected:
      `export default pattern<{}>(() => ({ [UI]: <button onClick={7}>Save</button> }));`,
    span: "7",
  },
  {
    rule: "LANG-67",
    behavior: "requires the language's bigint width",
    accepted:
      `export default pattern<{}>(() => ({ n: BigInt.asIntN(64, 3n) }));`,
    rejected:
      `export default pattern<{}>(() => ({ n: BigInt.asIntN(32, 3n) }));`,
    span: "BigInt.asIntN(32, 3n)",
  },
  {
    rule: "LANG-68",
    behavior: "rejects mixed number arithmetic",
    accepted: `export default pattern<{}>(() => ({ n: 1 + Number(2n) }));`,
    rejected: `export default pattern<{}>(() => ({ n: 1 + 2n }));`,
    span: "+",
  },
  {
    rule: "LANG-69",
    behavior: "requires proof for assertions and a static type",
    accepted: `function read(value: { label?: string }): string {
      const label = value.label; return label !== undefined ? label : "";
    }`,
    rejected: `function read(value: any): string {
      const item: { label?: string } = value; return item.label!;
    }`,
    span: "item.label!",
  },
  {
    rule: "LANG-70",
    behavior: "rejects host capabilities and unresolved callback calls",
    accepted: `function Reflect(value: number): number { return value + 1; }
      export default pattern<{}>(() => ({ value: Reflect(1) }));`,
    rejected:
      `function select(callback: (n: number) => number) { return callback(1); }
      export default pattern<{}>(() => ({ value: eval("1") }));`,
    span: "callback",
  },
  {
    rule: "LANG-71",
    behavior: "rejects a captured binding that changes",
    accepted: `export default pattern<{}>(() => {
      let number = 1; number++;
      const fixed = number;
      const snapshot = () => fixed;
      return { value: snapshot() };
    });`,
    rejected: `export default pattern<{}>(() => {
      let number = 1;
      const snapshot = () => number;
      number++;
      return { value: snapshot() };
    });`,
    span: "number",
  },
  {
    rule: "LANG-72",
    behavior: "checks exhaustiveness of a typed switch",
    accepted:
      `function report(t: "hot" | "cold") { switch (t) { case "hot": return 1; case "cold": return 0; } }`,
    rejected:
      `function report(t: "hot" | "cold") { switch (t) { case "hot": return 1; } }`,
    span: "t",
  },
  {
    rule: "LANG-82",
    behavior: "keeps vector components opaque",
    accepted: `export default pattern<{}>(() => {
      const sample = toVector([1, 0]);
      return {};
    });`,
    rejected: `export default pattern<{}>(() => {
      const sample = toVector([1, 0]);
      return { first: sample[0] };
    });`,
    span: "sample[0]",
  },
  {
    rule: "LANG-83",
    behavior: "checks that kept values are derived collections",
    accepted:
      `export default pattern<{ rows: { quantity: number }[] }>(({ rows }) => {
      const recent: Kept<{ quantity: number }[]> = rows.filter((row) => row.quantity > 0);
      return { recent };
    });`,
    rejected:
      `export default pattern<{ rows: { quantity: number }[] }>(({ rows }, { utcDay }) => {
      const total: Kept<number> = rows.length;
      const recent: Kept<{ quantity: number }[]> = rows.filter((row) => row.quantity > utcDay);
      return { total, recent };
    });`,
    span: "Kept<number>",
  },
  {
    rule: "CORE-88",
    behavior:
      "rejects regular expression flags and forms outside the linear subset",
    accepted:
      `export default pattern<{}>(() => ({ matches: /[()](?<letter>[a-z]+?)/iu.test("a") }));`,
    rejected: String
      .raw`export default pattern<{}>(() => ({ matches: /(a)\1/u.test("aa"), split: /(?<=a)b/.test("ab") }));`,
    span: String.raw`/(a)\1/u`,
  },
  {
    rule: "PLAN-63",
    behavior: "checks pinned members by their resolved library symbols",
    accepted:
      `function localeCompare(a: string, b: string) { return a < b ? -1 : a > b ? 1 : 0; }
      export default pattern<{}>(() => ({ order: localeCompare("a", "b") }));`,
    rejected:
      `export default pattern<{}>(() => ({ order: "a".localeCompare("b") }));`,
    span: '"a".localeCompare',
  },
];

describe("checkPattern()", () => {
  describe("strict rules", () => {
    for (const fixture of cases) {
      it(fixture.behavior, () => {
        const accepted = check(imports + fixture.accepted);
        expect(accepted.diagnostics).toEqual([]);
        expect(accepted.accepted).toBe(true);

        const source = imports + fixture.rejected;
        const rejected = check(source);
        expect(rejected.accepted).toBe(false);
        const expected = rejected.diagnostics.filter((error) =>
          error.rule === fixture.rule
        );
        expect(
          expected.map(({ start, end }) =>
            source.slice(start.offset, end.offset)
          ),
        ).toContain(fixture.span);
        for (const error of expected) {
          const line = source.slice(0, error.start.offset).split("\n").length;
          expect(error.file).toBe("/fixture.tsx");
          expect(error.start.line).toBe(line);
          expect(error.start.column).toBe(
            error.start.offset -
              source.lastIndexOf("\n", error.start.offset - 1),
          );
          expect(error.end.offset).toBeGreaterThan(error.start.offset);
          expect(error.rewrite.length).toBeGreaterThan(0);
        }
      });
    }
  });

  describe("T-LANG-17", () => {
    it("accepts an opaque principal in a row and reference-free JSON projections", () => {
      const result = check(
        imports + `
        interface RecordRow { owner: Principal; title: string }
        export default pattern<{ rows: RecordRow[] }>(({ rows }, { viewer }) => ({
          owns: rows.some((row) => row.owner === viewer),
          text: JSON.stringify(rows.map((row) => ({ title: row.title }))),
        }));
      `,
      );
      expect(result.diagnostics).toEqual([]);
    });

    it("rejects converting or constructing principals and serializing principals or row references", () => {
      const source = imports + `
        interface RecordRow { owner: Principal; title: string }
        export default pattern<{ rows: RecordRow[] }>(({ rows }, { viewer }) => ({
          rendered: String(viewer),
          made: "name" as unknown as Principal,
          wrapped: JSON.stringify({ nested: [viewer] }),
          row: JSON.stringify({ nested: [rows[0]] }),
        }));
      `;
      const result = check(source);
      expect(result.accepted).toBe(false);
      expect(
        result.diagnostics.filter(({ rule }) => rule === "LANG-81").map(
          ({ start, end }) => source.slice(start.offset, end.offset),
        ),
      ).toEqual([
        "viewer",
        '"name" as unknown as Principal',
        "{ nested: [viewer] }",
        "{ nested: [rows[0]] }",
      ]);
    });
  });

  it("keeps the diagnostic set under binding renaming and declaration reordering", () => {
    const parts = [
      'import { handler, pattern, type Confidential } from "@commonfabric/pattern-language";',
      "type Main = { items: Row[]; total: number };",
      "interface Row { title?: string }",
      'function numberFor(value: string): number { return value.localeCompare("x"); }',
      'function mutate(data: Main) { data.total += numberFor("item"); }',
      "const edit = handler<{ row: Row }, Main>((event, data) => { data.items.push(event.row); });",
      "export default pattern<Main>((input) => { mutate(input); const result = input.items.find(() => true); return { title: result?.title, edit: edit(input) }; });",
    ];
    const renames = new Map([
      ["handler", "declareAction"],
      ["pattern", "declareView"],
      ["Main", "Table"],
      ["Row", "Entity"],
      ["items", "records"],
      ["total", "count"],
      ["title", "caption"],
      ["numberFor", "ordinal"],
      ["value", "word"],
      ["mutate", "updateCount"],
      ["data", "state"],
      ["edit", "append"],
      ["event", "payload"],
      ["row", "selected"],
      ["input", "initial"],
      ["result", "match"],
    ]);
    const rename = (part: string) =>
      part.replace(/\b[a-zA-Z]+\b/gu, (name) => renames.get(name) ?? name);
    const renamed = [
      'import { handler as declareAction, pattern as declareView } from "@commonfabric/pattern-language";',
      ...parts.slice(1).reverse().map(rename),
    ].join("\n");
    const normalize = (result: PatternCheckResult) =>
      result.diagnostics.map(({ rule, message, rewrite }) =>
        JSON.stringify([rule, message, rewrite])
      ).sort();
    const original = normalize(check(parts.join("\n")));
    expect(original).toHaveLength(3);
    expect(normalize(check(renamed, "/renamed.ts"))).toEqual(original);
  });

  it("checks nested reference schemas while allowing bound verbs and member interfaces", () => {
    const result = check(
      imports + `
      type Fields = { title: string; rename: Verb<{ title: string }> };
      type Card = PatternRef<{ pinned?: boolean }, Fields>;
      type Tile = PerRowRef<{ pinned?: boolean }, Fields>;
      export default pattern<{
        cards: PerSpace<Card[]>;
        tile: Tile;
        members: Members<Fields>;
      }>(() => ({}));
    `,
    );
    expect(result.diagnostics).toEqual([]);

    const rejected = check(
      imports + `
      type Card = PatternRef<{ pinned: boolean | null }, { title: string }>;
      type Tile = PerRowRef<{ pinned?: boolean }, { title: string | null }>;
      export default pattern<{
        cards: PerSpace<Card[]>;
        tile: Tile;
        members: Members<{ title: string; rename: Verb<{ title: string | null }> }>;
      }>(() => ({}));
    `,
    );
    expect(rejected.accepted).toBe(false);
    expect(
      rejected.diagnostics.filter(({ rule }) => rule.startsWith("LANG-9"))
        .length,
    ).toBeGreaterThanOrEqual(3);
  });

  it("reports each excluded host operation in one run", () => {
    const source = imports + `
      export default pattern<{}>(() => {
        const evaluate = eval;
        const create = Function;
        const proxy = Proxy;
        const reflect = Reflect;
        const host = globalThis;
        const timer = setTimeout;
        const offset = "text".substr(1);
        const pattern = new RegExp(String(offset));
        const index = /text/y.lastIndex;
        Object.setPrototypeOf({}, {});
        return { index };
      });
    `;
    const result = check(source);
    expect(result.accepted).toBe(false);
    const spans = result.diagnostics.map(({ start, end }) =>
      source.slice(start.offset, end.offset)
    );
    expect(spans).toEqual(expect.arrayContaining([
      "eval",
      "Function",
      "Proxy",
      "Reflect",
      "globalThis",
      "setTimeout",
      '"text".substr',
      "new RegExp(String(offset))",
      "/text/y",
      "/text/y.lastIndex",
      "Object.setPrototypeOf",
    ]));
  });

  it("accepts an exact atom constructor and ignores a local policy name that shadows the authoring type", () => {
    const result = check(
      imports + `
      const atom = cfcAtom.user("did:example:reader");
      const clauses = [atom] as const;
      type Protected = Confidential<string, typeof clauses>;
      function unrelated() {
        type Confidential<T> = T;
        const local: Confidential<string> = "local data";
        return local;
      }
      export default pattern<{ label: Protected }>(() => ({ text: unrelated() }));
    `,
    );
    expect(result.diagnostics).toEqual([]);
  });

  it("follows a static relative import and reports the diagnostic in the helper", () => {
    const result = check(
      `
      import { render } from "./support.ts";
      export const output = render("text");
    `,
      "/entry.ts",
      {
        "/support.ts":
          'export function render(text: string) { return text.localeCompare("x"); }',
      },
    );
    expect(result.diagnostics.map(({ file, rule }) => ({ file, rule })))
      .toEqual([
        { file: "/support.ts", rule: "PLAN-63" },
      ]);
  });

  describe("the language survey", () => {
    for (
      const [name, source, extension] of [
        ["fabrichat", fabrichat, "tsx"],
        ["home", home, "tsx"],
        ["lunch-poll", lunchPoll, "tsx"],
        ["mixed-board", mixedBoard, "tsx"],
        ["mixed-list", mixedList, "tsx"],
        ["topics", topics, "ts"],
      ]
    ) {
      it(`accepts the ${name} survey source with zero diagnostics`, () => {
        const result = check(source, `/${name}/main.${extension}`);
        expect(result.diagnostics).toEqual([]);
        expect(result.accepted).toBe(true);
        expect(result.bodyCount).toBeGreaterThan(0);
      });
    }
  });
});
