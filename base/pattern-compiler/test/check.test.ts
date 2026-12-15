import { expect } from "@std/expect";
import ts from "typescript";

import {
  checkPattern,
  type PatternCheckResult,
} from "@commonfabric/pattern-compiler";
import { describe, it } from "@commonfabric/test-support/test";

import unicode from "../../pattern-language/src/unicode-data.json" with {
  type: "json",
};

const authoring = Deno.readTextFileSync(
  new URL("../../pattern-language/src/authoring.ts", import.meta.url),
);
const jsxRuntime = Deno.readTextFileSync(
  new URL("../../pattern-language/src/jsx-runtime.ts", import.meta.url),
);
const entry = Deno.readTextFileSync(
  new URL("../../pattern-language/src/mod.ts", import.meta.url),
);
const plainEval = Deno.readTextFileSync(
  new URL("../../pattern-language/src/plain-eval.ts", import.meta.url),
);
const searchLog = Deno.readTextFileSync(
  new URL("../../pattern-language/src/search-log.ts", import.meta.url),
);
const search = Deno.readTextFileSync(
  new URL("../../pattern-language/src/search.ts", import.meta.url),
);
const tokenizer = Deno.readTextFileSync(
  new URL("../../pattern-language/src/tokenizer.ts", import.meta.url),
);
const fabrichat = Deno.readTextFileSync(
  new URL("../../pattern-language/survey/fabrichat/main.tsx", import.meta.url),
);
const home = Deno.readTextFileSync(
  new URL("../../pattern-language/survey/home/main.tsx", import.meta.url),
);
const lunchPoll = Deno.readTextFileSync(
  new URL("../../pattern-language/survey/lunch-poll/main.tsx", import.meta.url),
);
const mixedBoard = Deno.readTextFileSync(
  new URL(
    "../../pattern-language/survey/mixed-board/main.tsx",
    import.meta.url,
  ),
);
const mixedList = Deno.readTextFileSync(
  new URL("../../pattern-language/survey/mixed-list/main.tsx", import.meta.url),
);
const topics = Deno.readTextFileSync(
  new URL("../../pattern-language/survey/topics/main.ts", import.meta.url),
);
const cfc = Deno.readTextFileSync(
  new URL("../../static/assets/types/cfc.ts", import.meta.url),
);
const api = Deno.readTextFileSync(
  new URL("../../static/assets/types/commonfabric.d.ts", import.meta.url),
);
const dom = Deno.readTextFileSync(
  new URL("../../static/assets/types/dom.d.ts", import.meta.url),
);
const es = Deno.readTextFileSync(
  new URL("../../static/assets/types/es2023.d.ts", import.meta.url),
);

const jsx = `
  declare namespace JSX {
    type Child = import("@commonfabric/api").RenderNode;
    type Binding = (event: never) => void;
    type Content = { children?: Child };
    type TextControl = {
      value?: string;
      placeholder?: string;
      "aria-label"?: string;
      "oncf-input"?: Binding;
      "oncf-submit"?: Binding;
    };
    interface IntrinsicElements extends Record<
      "article" | "aside" | "blockquote" | "div" | "h1" | "h2" | "h3" |
      "li" | "nav" | "ol" | "p" | "section" | "span" | "ul", Content
    > {
      button: Content & {
        type?: "button" | "submit" | "reset";
        "aria-label"?: string;
        "aria-pressed"?: boolean;
        disabled?: boolean;
        title?: string;
        onClick?: Binding;
      };
      form: Content;
      textarea: TextControl;
      img: { alt: string; src: string };
      "cf-input": TextControl;
      "cf-textarea": TextControl;
      "cf-drag-source": Content & { type: string; $cell: object; disabled?: boolean };
      "cf-drop-zone": Content & { accept: string; "oncf-drop"?: Binding };
    }
  }
`;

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

function diagnosticSpans(source: string, rule: string): string[] {
  return check(source).diagnostics
    .filter((diagnostic) => diagnostic.rule === rule)
    .map(({ start, end }) => source.slice(start.offset, end.offset));
}

const imports = `
  import {
    type Collection, type Confidential, type Default, type Kept, type Members,
    type PatternRef, type PatternState, type PerRowRef, type PerSession, type HandlerContext,
    type RequiresIntegrity, type WriteAuthorizedBy,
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

  describe("binding and declaration invariance", () => {
    it("reports context projections nested in event type arguments", () => {
      for (
        const event of [
          'HandlerContext["time"][]',
          'Box<HandlerContext["time"]>',
          'readonly [stamp: HandlerContext["time"] | string]',
          '{ label: string } & Box<HandlerContext["time"]>',
        ]
      ) {
        const source = imports + `
          interface Box<T> { value: T }
          handler<${event}, {}>(() => {});
        `;
        expect(diagnosticSpans(source, "LANG-32")).toEqual([
          'HandlerContext["time"]',
        ]);
        expect(
          check(source.replace('HandlerContext["time"]', "number"))
            .diagnostics,
        ).toEqual([]);
      }
    });

    it("reports context projections in generic members and default arguments", () => {
      const source = imports + `
        interface Box<T = HandlerContext["time"]> { value: T }
        type Clock<C extends { time: number }> = { value: C["time"] };
        handler<Box, {}>(() => {});
        handler<Clock<HandlerContext>, {}>(() => {});
      `;
      expect(diagnosticSpans(source, "LANG-32")).toEqual([
        'HandlerContext["time"]',
        'C["time"]',
      ]);
      expect(
        check(
          source
            .replace('HandlerContext["time"]', "number")
            .replace("Clock<HandlerContext>", "Clock<{ time: number }>"),
        ).diagnostics,
      )
        .toEqual([]);
    });

    it("checks both handler declarations when event types resolve to the same scalar", () => {
      const handlers = [
        'handler<HandlerContext["time"], {}>(() => {});',
        "handler<number, {}>(() => {});",
      ];
      for (const order of [handlers, [...handlers].reverse()]) {
        const source = imports + order.join("\n");
        expect(
          check(source).diagnostics.map(({ rule, start, end }) => [
            rule,
            source.slice(start.offset, end.offset),
          ]),
        ).toEqual([["LANG-32", 'HandlerContext["time"]']]);
      }
    });

    it("treats user-defined set and read methods alike even on a collection", () => {
      for (const method of ["set", "read"]) {
        const source = imports + `
          type Row = { count: number };
          type Rows = Collection<Row> & { ${method}: (count: number) => number[] };
          export default pattern<{ rows: Rows }>(({ rows }) => ({
            values: rows.${method}(1),
          }));
        `;
        expect(check(source).diagnostics).toEqual([]);
      }
      const source = imports + `
        export default pattern<{ rows: Collection<{ count: number }>; field: Writable<number> }>(
          ({ rows, field }) => {
            rows.push({ count: 1 });
            rows.insertBefore({ count: 2 }, rows[0]);
            rows.remove(rows[0]);
            field.set(1);
            return {};
          },
        );
      `;
      expect(diagnosticSpans(source, "LANG-46")).toEqual([
        "rows.push({ count: 1 })",
        "rows.insertBefore({ count: 2 }, rows[0])",
        "rows.remove(rows[0])",
        "field.set(1)",
      ]);
    });

    it("accepts key and caption as ordinary typed sub-pattern and component inputs", () => {
      for (const field of ["key", "caption"]) {
        const source = imports + `
          const Panel = pattern<{ ${field}: string }>((props) => ({ text: props.${field} }));
          function Label(props: { ${field}: string }) {
            return <span>{props.${field}}</span>;
          }
          export default pattern<{}>(() => ({
            [UI]: <div><Panel ${field}="title" /><Label ${field}="title" /></div>,
          }));
        `;
        expect(check(source).diagnostics).toEqual([]);
      }
    });
  });

  describe("stored schemas", () => {
    it("checks an indexed access against the concrete wrapper argument", () => {
      const source = (value: string) =>
        imports + `
        type Box<T extends { value: unknown }> = Collection<{ value: T["value"] }>;
        pattern<{ rows: Box<{ value: ${value}; unrelated: null }> }>(() => ({}));
      `;
      expect(diagnosticSpans(source("string | null"), "LANG-96")).toEqual([
        'T["value"]',
      ]);
      expect(check(source("string")).diagnostics).toEqual([]);
    });

    it("checks chained indexed access against the concrete wrapper argument", () => {
      const source = (value: string) =>
        imports + `
        type Box<T extends { inner: { value: unknown } }> = Collection<{ value: T["inner"]["value"] }>;
        pattern<{ rows: Box<{ inner: { value: ${value}; unrelated: null } }> }>(() => ({}));
      `;
      expect(diagnosticSpans(source("string | null"), "LANG-96")).toEqual([
        'T["inner"]["value"]',
      ]);
      expect(check(source("string")).diagnostics).toEqual([]);
    });

    it("checks erased generic helper returns inside an inferred callable output", () => {
      const source = (value: string, load: string) =>
        imports + `
        type Item = { value: ${value} };
        function rows<T extends object>(sample?: T): Collection<T> {
          throw new Error("unavailable");
        }
        function item(): Item { return { value: "label" }; }
        function forward<T extends object>() { return rows<T>(); }
        pattern<{}>(() => ({ load: ${load} }));
      `;
      for (
        const load of [
          "() => rows<Item>()",
          "() => { return rows(item()); }",
          "() => forward<Item>()",
        ]
      ) {
        expect(diagnosticSpans(source("string | null", load), "LANG-97"))
          .toEqual(["string | null"]);
        expect(check(source("string", load)).diagnostics).toEqual([]);
      }
    });

    it("checks the instantiated return type of a closure from a generic helper", () => {
      const source = (value: string) =>
        imports + `
        function make<T>(value: T) { return () => value; }
        pattern<{}>(() => ({ load: make({ value: ${value} }) }));
      `;
      expect(diagnosticSpans(source("null"), "LANG-97")).toEqual(["null"]);
      expect(check(source('"text"')).diagnostics).toEqual([]);
    });

    it("reports an instantiated generic return once at its return expression", () => {
      const source = imports + `
        function load<T>(value: T) { return value; }
        pattern<{}>(() => ({ load: load<null> }));
      `;
      expect(diagnosticSpans(source, "LANG-97")).toEqual(["value"]);
    });

    it("reports a nullable return branch at the branch expression", () => {
      const source = imports + `
        pattern<{}>(() => ({ load: (present: boolean) => present ? "text" : null }));
      `;
      expect(diagnosticSpans(source, "LANG-97")).toEqual(["null"]);
    });

    for (
      const [form, load] of [
        ["conditional", '(cond: boolean) => cond ? rows<Nullable>() : "ok"'],
        [
          "block",
          '(cond: boolean) => { if (cond) return rows<Nullable>(); return "ok"; }',
        ],
      ]
    ) {
      it(`checks erased returns in a ${form} with a string branch`, () => {
        const source = (value: string) =>
          imports + `
          type Nullable = { value: ${value} };
          function rows<T extends object>(): Collection<T> {
            throw new Error("unavailable");
          }
          pattern<{}>(() => ({ load: ${load} }));
        `;
        expect(diagnosticSpans(source("string | null"), "LANG-97")).toEqual([
          "string | null",
        ]);
        expect(check(source("string")).diagnostics).toEqual([]);
      });
    }

    const wrappers = {
      Collection: "Collection<Row>",
      Default: 'Default<Row, { value: "" }>',
      PerSpace: "PerSpace<Row>",
      PerUser: "PerUser<Row>",
      PerSession: "PerSession<Row>",
      Writable: "Writable<Row>",
      Members: "Members<Row>",
      Verb: "Verb<Row>",
    };
    for (const [name, wrapper] of Object.entries(wrappers)) {
      it(`checks ${name} arguments through aliases and instantiated interfaces`, () => {
        const source = (value: string) =>
          imports + `
          type Row = { value: ${value} };
          type Wrapped = ${wrapper};
          interface Box<T> { nested: T }
          export default pattern<{ rows: Box<Wrapped> }>(() => ({}));
        `;
        expect(check(source("string")).diagnostics).toEqual([]);
        expect(
          diagnosticSpans(
            source("string | null"),
            name === "Verb" ? "LANG-98" : "LANG-96",
          ),
        ).toContain("string | null");
      });
    }

    it("checks erased wrapper arguments at output and event boundaries", () => {
      const source = imports + `
        interface Value { text: string | null }
        type InvalidRows<T extends object> = Collection<T>;
        type Rows = InvalidRows<Value>;
        pattern<{}, { rows?: Rows }>(() => ({}));
        handler<{ payload?: Rows }, {}>(() => {});
      `;
      expect(diagnosticSpans(source, "LANG-97")).toContain("string | null");
      expect(diagnosticSpans(source, "LANG-98")).toContain("string | null");
    });

    it("recovers an erased wrapper from a helper's declared return type", () => {
      const source = imports + `
        type Rows = Collection<{ text: string | null }>;
        function rows(): Rows { throw new Error("unavailable"); }
        pattern<{}>(() => ({ value: rows() }));
      `;
      expect(diagnosticSpans(source, "LANG-97")).toContain("string | null");
    });

    it("accepts wrapper arguments whose resolved data shape has no null", () => {
      const source = imports + `
        type Present<T> = T extends null ? string : T;
        type Note = { text: Present<null> };
        pattern<{ notes: Collection<Note> }>(() => ({}));
      `;
      expect(check(source).diagnostics).toEqual([]);
    });

    it("checks return values of declared and inferred callable outputs", () => {
      const source = (value: string) =>
        imports + `
        const render = (value: string) => ({ value: ${value} });
        const declared = pattern<{}, { render: (text: string) => { value: ${
          value === "null" ? "null" : "string"
        } } }>(
          () => ({ render }),
        );
        const inferred = pattern<{}>(() => ({ output: () => ({ inferred: ${value} }) }));
      `;
      expect(check(source('"text"')).diagnostics).toEqual([]);
      expect(diagnosticSpans(source("null"), "LANG-97")).toEqual([
        "null",
        "null",
        "null",
      ]);
    });
  });

  describe("policy constants", () => {
    it("requires type queries in interface members to name policy constants", () => {
      const source = (role: string) =>
        imports + `
        ${role}
        interface Atom { role: typeof role }
        pattern<{ title: Confidential<string, readonly [Atom]> }>(() => ({}));
      `;
      expect(
        diagnosticSpans(source('declare const role: "member";'), "LANG-27"),
      )
        .toEqual(["readonly [Atom]"]);
      expect(check(source('const role = "member";')).diagnostics).toEqual([]);
    });

    it("tracks assignments that destructure aliases of a policy atom", () => {
      for (
        const assignment of [
          "({ current } = { current: atom });",
          "({ alias: current } = { alias: atom });",
          "[current] = [atom];",
        ]
      ) {
        const source = imports + `
          type Atom = { role: "member" };
          const atom: Atom = { role: "member" };
          const readers: readonly [Atom] = [atom];
          pattern<{ title: Confidential<string, typeof readers> }>(() => ({}));
          function update() {
            let current: Atom;
            ${assignment}
            current.role = "member";
          }
        `;
        expect(diagnosticSpans(source, "LANG-27")).toEqual(["current.role"]);
        expect(
          check(source.replace(
            assignment,
            assignment.replace("atom", '{ role: "member" }'),
          )).diagnostics,
        ).toEqual([]);
      }
    });

    it("validates policies in concrete generic interfaces and their bases", () => {
      const source = (reader: string, writer: string) =>
        imports + `
        type Reader = { kind: "reader"; role: "member" };
        ${reader}
        ${writer}
        interface Access<T, Readers extends readonly unknown[]> {
          allowed: Confidential<T, Readers>;
          proof: RequiresIntegrity<T, Readers>;
          edit: WriteAuthorizedBy<T, typeof writer>;
        }
        interface Document<T> extends Access<T, typeof readers> {}
        export default pattern<Document<string>>(() => ({}));
      `;
      expect(
        check(source(
          'const readers: readonly [Reader] = [{ kind: "reader", role: "member" }];',
          "const writer = handler<void, {}>(() => {});",
        )).diagnostics,
      ).toEqual([]);
      const rejected = source(
        "declare const readers: readonly [Reader];",
        "declare const writer: Verb<void>;",
      );
      expect(diagnosticSpans(rejected, "LANG-27")).toContain(
        "Document<string>",
      );
      expect(diagnosticSpans(rejected, "LANG-27")).toContain("typeof writer");
    });

    it("requires every part of a policy value to stay immutable throughout the module", () => {
      const prefix = imports + `
        type Reader = { kind: "reader"; target: { role: "member" } };
        const target: Reader["target"] = { role: "member" };
        const atom: Reader = { kind: "reader", target };
        const readers: [Reader] = [atom];
        export default pattern<{ text: Confidential<string, typeof readers> }>(() => ({}));
      `;
      expect(
        check(
          prefix + `function copy() {
        const local: Reader["target"] = { ...target };
        local.role = "member";
      }`,
        ).diagnostics,
      ).toEqual([]);
      const source = prefix + `
        atom.target.role = "member";
        function replace() { readers[0] = atom; }
        function update(value: Reader) { Object.assign(value.target, { role: "member" }); }
        function unused() {
          const alias = readers[0];
          update(alias);
        }
        function iterate() {
          readers.forEach((reader) => { reader.target.role = "member"; });
        }
      `;
      expect(diagnosticSpans(source, "LANG-27")).toEqual([
        "atom.target.role",
        "readers[0]",
        "value.target",
        "reader.target.role",
      ]);
    });
  });

  describe("writes through aliases", () => {
    it("reports writes through the targets of for-of and for-in loops", () => {
      const source = imports + `
        pattern<{ row: string; rows: string[] }>((state) => {
          for (state.row of state.rows) {}
          for (state.row in state.rows) {}
          return {};
        });
      `;
      expect(diagnosticSpans(source, "LANG-46")).toEqual([
        "for (state.row of state.rows) {}",
        "for (state.row in state.rows) {}",
      ]);
    });

    it("tracks stored row aliases assigned through local object properties", () => {
      const source = imports + `
        type Row = { count: number };
        pattern<{ rows: Row[] }>(({ rows }) => {
          const alias = { row: { count: 0 }, local: { count: 0 } };
          alias.row = rows[0];
          alias.row.count++;
          alias.local.count++;
          return {};
        });
      `;
      expect(diagnosticSpans(source, "LANG-46")).toEqual(["alias.row.count++"]);
    });

    it("reports a stored row write after repeated field self-assignments", () => {
      const source = imports + `
        type Row = { count: number };
        pattern<{ rows: Row[] }>(({ rows }) => {
          const holder = { row: { count: 0 } };
          holder.row = rows[0];
          ${"holder.row = holder.row;\n".repeat(16)}
          holder.row.count++;
          return {};
        });
      `;
      const start = performance.now();
      const spans = diagnosticSpans(source, "LANG-46");
      const elapsed = performance.now() - start;
      expect(spans).toEqual(["holder.row.count++"]);
      expect(elapsed).toBeLessThan(2_000);
    });

    it("reports a stored row write through sixteen pairs of field rebindings", () => {
      const fields = Array.from(
        { length: 17 },
        (_, index) => `row${index}: { count: 0 }`,
      );
      const rebindings = Array.from({ length: 16 }, (_, index) => {
        const assignment = `holder.row${index + 1} = holder.row${index};`;
        return `${assignment}\n${assignment}`;
      });
      const source = imports + `
        type Row = { count: number };
        pattern<{ rows: Row[] }>(({ rows }) => {
          const holder = { ${fields.join(", ")} };
          holder.row0 = rows[0];
          ${rebindings.join("\n")}
          holder.row16.count++;
          return {};
        });
      `;
      const start = performance.now();
      const spans = diagnosticSpans(source, "LANG-46");
      const elapsed = performance.now() - start;
      expect(spans).toEqual(["holder.row16.count++"]);
      expect(elapsed).toBeLessThan(500);
    });

    it("tracks property rebindings shared by aliases of a local object", () => {
      const source = imports + `
        type Row = { count: number };
        pattern<{ rows: Row[] }>(({ rows }) => {
          const holder = { row: { count: 0 } };
          const alias = holder;
          alias.row = rows[0];
          holder.row.count++;
          const another = { row: { count: 0 } };
          another.row.count++;
          return {};
        });
      `;
      expect(diagnosticSpans(source, "LANG-46")).toEqual([
        "holder.row.count++",
      ]);
    });

    it("tracks a stored row moved between fields of an aliased object", () => {
      const source = imports + `
        type Row = { count: number };
        pattern<{ rows: Row[] }>(({ rows }) => {
          const holder = { row: { count: 0 }, saved: rows[0] };
          const alias = holder;
          alias.row = holder.saved;
          alias.row.count++;
          holder.row.count++;
          return {};
        });
      `;
      expect(diagnosticSpans(source, "LANG-46")).toEqual([
        "alias.row.count++",
        "holder.row.count++",
      ]);
    });

    it("requires a writable reference for inputs passed through a pattern bind", () => {
      const source = (writable: boolean) =>
        imports + `
        type Input = { row: { details: { count: ${
          writable ? "Writable<number>" : "number"
        } } } };
        const update = handler<void, Input>((_, { row }) => {
          ${writable ? "row.details.count.set(1);" : "row.details.count++;"}
        });
        const Panel = pattern<Input, { update: Verb<void> }>((state) => ({
          update: update(state),
        }));
        pattern<Input>(({ row }) => {
          const Bound = Panel.bind({ row });
          return { update: Bound({}).update };
        });
      `;
      expect(diagnosticSpans(source(false), "LANG-16")).toEqual([
        "row.details.count",
      ]);
      expect(check(source(true)).diagnostics).toEqual([]);
    });

    it("tracks for-of rows, including destructuring, and later reassignments", () => {
      const source = imports + `
        type Row = { details: { count: number } };
        export default pattern<{ rows: Row[] }>(({ rows }) => {
          for (const row of rows) { row.details.count++; }
          for (const { details } of rows) { details.count++; }
          for (const [, row] of rows.entries()) { row.details.count += 2; }
          let alias: Row = { details: { count: 0 } };
          alias = rows[0];
          alias.details.count++;
          let another: Row;
          [another] = rows;
          another.details.count++;
          return {};
        });
      `;
      expect(diagnosticSpans(source, "LANG-46")).toEqual([
        "row.details.count++",
        "details.count++",
        "row.details.count += 2",
        "alias.details.count++",
        "another.details.count++",
      ]);
    });

    it("tracks callbacks, both comparator arguments, and rows carried by copied arrays", () => {
      const methods = [
        "map",
        "flatMap",
        "filter",
        "find",
        "findLast",
        "findIndex",
        "findLastIndex",
        "some",
        "every",
        "forEach",
      ];
      const callbacks = methods.map((method) =>
        `rows.${method}((row) => { row.count++; return true; })`
      );
      const extra = [
        "rows.reduce((sum, row) => { row.count++; return sum + row.count; }, 0)",
        "rows.reduceRight((left, right) => { left.count++; right.count++; return left; })",
        "rows.slice().sort((left, right) => { right.count++; return left.count - right.count; })",
        "Array.from(rows, (row) => { row.count++; return row; })",
      ];
      const source = imports + `
        export default pattern<{ rows: { count: number }[] }>(({ rows }) => {
          ${[...callbacks, ...extra].join(";\n")};
          const result = [...rows].filter((row) => row.count > 0).map((row) => ({ row }));
          result[0].row.count++;
          const local = rows.map((row) => ({ count: row.count }));
          local[0].count++;
          const total = rows.reduce((sum, row) => {
            sum.count += row.count;
            return sum;
          }, { count: 0 });
          return { count: local[0].count + total.count };
        });
      `;
      expect(diagnosticSpans(source, "LANG-46")).toEqual([
        ...callbacks,
        ...extra,
        "result[0].row.count++",
      ]);
    });

    it("reports unresolved pattern, handler, and array callback bodies", () => {
      const source = imports + `
        type State = { count: number };
        function write(state: State) { state.count++; return {}; }
        function change(_: void, state: State) { state.count++; }
        pattern<State>(true ? write : write);
        handler<void, State>(true ? change : change);
        pattern<{ states: State[] }>(({ states }) => ({
          results: states.map(true ? write : write),
        }));
      `;
      expect(diagnosticSpans(source, "LANG-70")).toEqual([
        "true ? write : write",
        "true ? change : change",
        "true ? write : write",
      ]);
    });

    it("requires a writable reference for writes at any depth in a passed record", () => {
      const source = (writable: boolean) =>
        imports + `
        type Input = { row: { details: { count: ${
          writable ? "Writable<number>" : "number"
        } } } };
        const update = handler<void, Input>((_, { row }) => {
          const detail = row.details;
          ${
          writable
            ? "detail.count.set(1)"
            : "detail.count = 1; Object.assign(detail, { count: 2 })"
        };
        });
        const Panel = pattern<Input>((state) => ({ update: update(state) }));
        export default pattern<{ rows: Input["row"][] }>(({ rows }) => ({
          [UI]: <div>{rows.map((row) => <Panel row={row} />)}</div>,
        }));
      `;
      expect(check(source(true)).diagnostics).toEqual([]);
      expect(diagnosticSpans(source(false), "LANG-16")).toEqual([
        "detail.count",
        "detail",
      ]);
    });
  });

  describe("excluded operations", () => {
    it("reports computed prototype keys in a helper with a narrower return type", () => {
      const source = imports + `
        function patch(): { title: string } {
          return { title: "updated", ...{ ["__proto__"]: {} } };
        }
        handler<void, { title: string }>((_, row) => {
          Object.assign(row, patch());
        });
      `;
      expect(diagnosticSpans(source, "LANG-70")).toEqual(['["__proto__"]']);
      expect(check(source.replace('"__proto__"', '"extra"')).diagnostics)
        .toEqual([]);
    });

    it("reports dynamic object literal keys while accepting constant keys", () => {
      const source = imports + `
        function fields(key: string) {
          return { [key]: "dynamic", ["title"]: "static", [0]: "index" };
        }
      `;
      expect(diagnosticSpans(source, "LANG-9")).toEqual(["[key]"]);
    });

    it("checks library calls against inferred and explicit generic arguments", () => {
      const source = imports + `
        function join<T>(values: T[]) { return values.join(","); }
        function forward<T>(value: T) { return join([value]); }
        function stringify<T>(value: T) { return JSON.stringify({ value }); }
        function convert<T>(value: T) { return String(value); }
        pattern<{}>((_, { viewer }) => ({
          text: join(["label"]),
          nestedText: forward("label"),
          json: stringify("label"),
          converted: convert("label"),
          inferred: join([viewer]),
          explicit: join<Principal>([viewer]),
          nested: forward(viewer),
          opaque: stringify(viewer),
          primitive: convert(viewer),
        }));
      `;
      expect(diagnosticSpans(source, "LANG-81")).toEqual([
        "join([viewer])",
        "join<Principal>([viewer])",
        "forward(viewer)",
        "stringify(viewer)",
        "convert(viewer)",
      ]);
      expect(
        check(
          source.replaceAll("[viewer]", '["label"]')
            .replace("join<Principal>", "join<string>")
            .replaceAll("(viewer)", '("label")'),
        ).diagnostics,
      ).toEqual([]);
    });

    it("requires known, ordinary keys in Object.assign patches", () => {
      const source = imports + `
        handler<void, { title: string; constructor: string; prototype: string }>((_, row) => {
          const field = "title";
          const patch = { [field]: "changed" };
          Object.assign(row, { title: "allowed" });
          Object.assign(row, patch);
          Object.assign(row, { ...patch });
          Object.assign(row, { constructor: "" });
          Object.assign(row, { prototype: "" });
          Object.assign({}, { "__proto__": {} });
        });
      `;
      expect(diagnosticSpans(source, "LANG-19")).toEqual([
        "patch",
        "{ ...patch }",
        '{ constructor: "" }',
        '{ prototype: "" }',
        '{ "__proto__": {} }',
      ]);
    });

    it("rejects joining opaque values, including unions and nested arrays", () => {
      const source = imports + `
        export default pattern<{ row: PatternRef<{}, {}> }>((state, { viewer }) => {
          const choices: readonly (string | Principal)[] = ["label", viewer];
          const ordinary = ["a", "b"].join(",");
          const direct = [viewer].join(",");
          const mixed = choices.join(",");
          const nested = [[viewer]].join(",");
          const reference = [state.row].join(",");
          return { ordinary, direct, mixed, nested, reference };
        });
      `;
      expect(diagnosticSpans(source, "LANG-81")).toEqual([
        "[viewer]",
        "choices",
        "[[viewer]]",
        "[state.row]",
      ]);
    });

    it("uses the pinned Unicode regular expression properties in literals and constructors", () => {
      const source = imports + String.raw`
        export default pattern<{}>(() => {
          const accepted = /[\p{ASCII}\p{ASCII_Hex_Digit}\p{AHex}\p{Any}\p{White_Space}\p{space}]/u;
          const emoji = /^\p{RGI_Emoji}$/v;
          const nested = /[[a-z]--[aeiou]]/v;
          const negated = /\P{White_Space}/u;
          const escaped = /\\p{Script=Greek}/;
          const wrongFlag = /\p{RGI_Emoji}/u;
          const both = /x/uv;
          const host = /\p{Script=Greek}/u;
          const unpinned = /[\P{Letter}]/u;
          const folded = /\P{ASCII}/iu;
          const dynamic = new RegExp("\\p{Emoji}", "u");
          return { ok: accepted.test("x") && negated.test("x") && escaped.test("x") };
        });
      `;
      expect(diagnosticSpans(source, "CORE-88")).toEqual([
        String.raw`/\p{RGI_Emoji}/u`,
        "/x/uv",
        String.raw`/\p{Script=Greek}/u`,
        String.raw`/[\P{Letter}]/u`,
        String.raw`/\P{ASCII}/iu`,
        String.raw`new RegExp("\\p{Emoji}", "u")`,
      ]);
    });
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
    const result = check(source, "/fixture.tsx", {
      "/lib.d.ts": `${library["/lib.d.ts"]}
        declare var Proxy: ProxyConstructor;
        declare function setTimeout(callback: () => void, milliseconds?: number): number;
      `,
    });
    expect(result.accepted).toBe(false);
    const rewrites = new Map(
      result.diagnostics.filter(({ rule }) => !rule.startsWith("TS")).map((
        { start, end, rewrite },
      ) => [
        source.slice(start.offset, end.offset),
        rewrite,
      ]),
    );
    for (
      const [operation, replacement] of [
        ["eval", "switch (command.kind)"],
        ["Function", "function apply(row: Row): Result"],
        ["Proxy", "const view: Summary = { title: row.title }"],
        ["Reflect", "row.title"],
        ["globalThis", "context.viewer"],
        ["setTimeout", "context.utcDay"],
        ['"text".substr', "text.slice(start, start + length)"],
        ["new RegExp(String(offset))", "/^[a-z]+$/u"],
        ["/text/y", "gimsu"],
        ["/text/y.lastIndex", "text.search(regexp)"],
        [
          "Object.setPrototypeOf",
          "const result: Row = { title: source.title }",
        ],
      ]
    ) {
      expect(rewrites.get(operation)).toContain(replacement);
    }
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
    expect(
      result.diagnostics.map(({ file, rule, rewrite }) => ({
        file,
        rule,
        rewrite,
      })),
    )
      .toEqual([
        {
          file: "/support.ts",
          rule: "PLAN-63",
          rewrite:
            "Compare strings using `a < b ? -1 : a > b ? 1 : 0` in a typed comparator.",
        },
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
