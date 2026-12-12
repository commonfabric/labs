import { expect } from "@std/expect";
import ts from "typescript";

import { describe, it } from "@commonfabric/test-support/test";

import {
  lowerDeclarations,
  type LowerDeclarationsOptions,
  type LoweredDeclarations,
} from "../src/lower/declarations/mod.ts";
import {
  decodeExecutablePlan,
  encodeExecutablePlan,
} from "../src/plan/codec.ts";
import {
  deriveSiteId,
  reconcilePlanLock,
  serializePlanLock,
} from "../src/plan/lock.ts";
import type { ExecutablePlan } from "../src/plan/schema.ts";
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

function programFor(
  source: string,
  file = "/fixture.tsx",
  helpers = {},
): ts.Program {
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
  return ts.createProgram([file, "/jsx.d.ts"], defaultOptions, host);
}

const lineage = Uint8Array.from({ length: 32 }, (_, index) => index);
const authoringImports = `
  import {
    type AnyOf, type AuthoredByCurrentUser, type Confidential, type CurrentPrincipal,
    type Default, type Kept, type PerSession, type PerSpace, type PerUser,
    type Principal, type RepresentsCurrentUser, type RequiresIntegrity, type Statement,
    type Vector, type Writable, type WriteAuthorizedBy, handler, pattern,
  } from "@commonfabric/pattern-language";
`;

function lower(
  source: string,
  options: Partial<LowerDeclarationsOptions> = {},
) {
  return lowerDeclarations(programFor(authoringImports + source), {
    lineage,
    updateLock: true,
    ...options,
  });
}

/** Encodes the declaration sections through the production plan codec. */
function encode(result: LoweredDeclarations): Uint8Array {
  const executable: ExecutablePlan = {
    header: {
      formatVersion: 1,
      languageVersion: 1,
      executionProfile: lineage,
      lineage,
    },
    types: result.types,
    constants: result.constants,
    relations: result.relations,
    inputs: result.inputs,
    policies: result.policies,
    queries: new Map(),
    views: new Map(),
    functions: [],
    handlers: new Map(),
    rules: new Map(),
    effects: new Map(),
    templates: new Map(),
    subPlans: new Map(),
    labels: new Map(),
    interface: {
      relationWork: new Map(),
      collectionReads: new Map(),
      outputs: new Map(),
      queries: new Map(),
      verbs: new Map(),
      provides: new Map(),
      requires: new Map(),
    },
  };
  const { bytes } = encodeExecutablePlan(executable);
  expect(decodeExecutablePlan(bytes).types).toEqual(result.types);
  return bytes;
}

function renamedFixture(field: string): string {
  return `
    interface Item { ${field}: string; quantity: number }
    export const Shelf = pattern<{ items: PerSpace<Item[]> }>(() => ({}));
  `;
}

describe("lowerDeclarations", () => {
  it("requires an update and explicit field rename to retain stored identity", () => {
    const first = lower(renamedFixture("title"));
    expect(first.diagnostics).toEqual([]);
    const relation = first.symbols.relationByName.get("items")!;
    const original = first.lock.fields[relation].active.title;
    const renamed = lower(renamedFixture("label"), {
      lock: first.lock,
      updateLock: false,
    });
    expect(renamed.diagnostics.map(({ rule }) => rule)).toEqual(["PLAN-11"]);
    expect(renamed.diagnostics[0].message).toContain("requires a lock update");
    expect(renamed.lockChanged).toBe(false);
    expect(renamed.relations.size).toBe(0);
    const updated = lower(renamedFixture("label"), {
      lock: first.lock,
      renames: [{
        kind: "fields",
        relationId: relation,
        from: "title",
        to: "label",
      }],
    });
    expect(updated.diagnostics).toEqual([]);
    expect(updated.lock.fields[relation].active.label).toBe(original);
    expect(updated.relations.get(relation)?.fields.get(original)).toEqual(
      first.relations.get(relation)?.fields.get(original),
    );
    expect(encode(updated)).toEqual(encode(first));
  });

  it("retires removed IDs and assigns replacements fresh IDs", () => {
    const first = lower(renamedFixture("title"));
    const relation = first.symbols.relationByName.get("items")!;
    const original = first.lock.fields[relation].active.title;
    const ambiguous = lower(renamedFixture("caption"), { lock: first.lock });
    expect(ambiguous.diagnostics[0].message).toContain(
      "LIFE-3 ambiguous change",
    );
    const updated = lower(renamedFixture("caption"), {
      lock: first.lock,
      retire: [{ kind: "fields", relationId: relation, name: "title" }],
    });
    expect(updated.diagnostics).toEqual([]);
    expect(updated.lock.fields[relation].retired).toContain(original);
    expect(updated.lock.fields[relation].active.caption).not.toBe(original);
  });

  it("retains a relation and all its fields through an explicit relation rename", () => {
    const source = renamedFixture("title");
    const first = lower(source);
    const [from, id] = Object.entries(first.lock.relations.active)[0];
    const newSource = source.replace("items:", "records:");
    const conflict = lower(newSource, { lock: first.lock, updateLock: false });
    expect(conflict.diagnostics[0].message).toContain("requires a lock update");
    const input = Object.keys(first.lock.exports.active).find((key) =>
      key.startsWith("input:")
    )!;
    const next = lower(newSource, {
      lock: first.lock,
      renames: [
        { kind: "relations", from, to: from.replace(".items", ".records") },
        {
          kind: "exports",
          from: input,
          to: input.replace(".items", ".records"),
        },
      ],
    });
    expect(next.diagnostics).toEqual([]);
    expect(next.symbols.relationByName.get("records")).toBe(id);
    expect(next.lock.fields[id]).toEqual(first.lock.fields[id]);
    expect(encode(next)).toEqual(encode(first));
  });

  it("encodes identical declarations after reordering and reformatting", () => {
    const variants = [
      `
        interface Item { note?: Confidential<string, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>; title: string; }
        interface State { things: PerSpace<Default<Item[], []>>; open: PerSession<Default<boolean, false>> }
        export const App = pattern<State>((state) => ({ open: state.open, title: state.things[0]?.title }));
      `,
      `
        // The input declaration can move independently of the row declaration.
        interface State { open : PerSession<Default<boolean, false>>
                           things: PerSpace<Default<Item[], []>> }
        interface Item { title: string
          note?: Confidential<string, readonly [{ subject: CurrentPrincipal; type: "https://commonfabric.org/cfc/atom/User" }]>
        }
        export const App = pattern<State>((state) => ({
          title: state.things[0]?.title, open: state.open
        }));
      `,
    ];
    const results = variants.map((source) => lower(source));
    for (const result of results) expect(result.diagnostics).toEqual([]);
    expect(serializePlanLock(results[0].lock)).toBe(
      serializePlanLock(results[1].lock),
    );
    expect(encode(results[0])).toEqual(encode(results[1]));
  });

  it("carries scopes, reference kinds, statements, defaults, and nested policies", () => {
    const result = lower(`
      type Reader = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
      type Shade = "blue" | "red";
      interface Item { amount: bigint; content: Uint8Array; axes: Vector<"numbers">; shades: Shade[] }
      interface Review extends Statement {
        item: Item;
        author: RepresentsCurrentUser<Principal>;
        note: AuthoredByCurrentUser<string>;
        details: { kind: "text"; text: Confidential<string, readonly [Reader]> } | { kind: "empty" };
        previous?: Item;
      }
      const write = handler<void, { draft: string }>(() => {});
      export const App = pattern<{
        items: PerSpace<Default<Item[], []>>;
        reviews: PerSpace<Review[]>;
        draft: PerUser<WriteAuthorizedBy<Default<string, "">, typeof write>>;
        selected?: PerSession<Item>;
        guard: RequiresIntegrity<string, readonly [{ kind: "represents-principal"; subject: CurrentPrincipal }]>;
      }>((state) => {
        const kept: Kept<Item[]> = state.items.filter((item) => item.amount > 0n);
        return { kept };
      });
    `);
    expect(result.diagnostics).toEqual([]);
    const reviews = result.symbols.relationByName.get("reviews")!;
    const review = result.relations.get(reviews)!;
    expect(review.kind).toEqual({
      variant: "Statement",
      subject: result.lock.fields[reviews].active.item,
    });
    expect(
      result
        .types[
          review.fields.get(result.lock.fields[reviews].active.issuer)!.ty.ty
        ],
    ).toEqual({ variant: "Principal" });
    const previous = review.fields.get(
      result.lock.fields[reviews].active.previous,
    )!;
    expect(previous.ty.optional).toBe(true);
    expect(result.types[previous.ty.ty]).toMatchObject({
      variant: "Reference",
      kind: { variant: "RowRef" },
    });
    const note = [...review.fields.values()].find((field) => field.nestedPath);
    expect(note?.nestedPath?.members.map(({ variant }) => variant)).toEqual([
      "UnionCase",
      "RecordField",
    ]);
    expect(note?.floor).toBeDefined();
    expect(
      [
        ...new Set(
          [...result.relations.values()].map(({ scope }) => scope.variant),
        ),
      ].sort(),
    ).toEqual(["PerSession", "PerSpace", "PerUser"]);
    const draft = result.inputs.get(result.symbols.inputByName.get("draft")!)!;
    expect(result.constants[draft.default!]).toMatchObject({
      variant: "Value",
      value: { variant: "String", value: "" },
    });
    const guard = result.inputs.get(result.symbols.inputByName.get("guard")!)!;
    expect(result.policies.get(guard.requiresIntegrity!)?.integrity.variant)
      .toBe("Atom");
    const kept = [...result.symbols.keptByPath.values()][0];
    expect(kept.site.length).toBe(32);
    expect(result.relations.get(kept.relation)?.source).toEqual({
      variant: "Derived",
      kind: { variant: "Kept" },
      query: kept.query,
      key: [],
    });
    expect([...result.policies.values()].some((policy) => policy.authorship))
      .toBe(true);
    expect(
      [...result.policies.values()].some((policy) =>
        policy.representedPrincipal
      ),
    ).toBe(true);
    expect(
      [...result.policies.values()].some((policy) => policy.authorizedWriters),
    ).toBe(true);
    encode(result);
  });

  it("uses a locked field for writable references and a typed signature for query inputs", () => {
    const result = lower(`
      interface Reply { content: string; count: bigint }
      export const App = pattern<{
        write: Writable<string>;
        query: (prefix: string, limit?: number) => Reply[];
        fallback: Default<{ content: string; limit?: number }, { content: "" }>;
      }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([]);
    const writable = result.inputs.get(
      result.symbols.inputByName.get("write")!,
    )!;
    const reference = result.types[writable.ty];
    expect(reference).toMatchObject({
      variant: "Reference",
      kind: { variant: "Writable" },
    });
    if (
      reference.variant !== "Reference" || reference.kind.variant !== "Writable"
    ) {
      throw new Error("Expected a writable reference.");
    }
    const { rowType, field } = reference.kind;
    expect(
      Object.values(result.lock.fields).some(({ active }) =>
        active.value === field
      ),
    ).toBe(true);
    const row = result.types[rowType];
    expect(row.variant === "Row" && result.types[row.fields.get(field)!.ty])
      .toEqual({ variant: "String" });
    const query = result.inputs.get(result.symbols.inputByName.get("query")!)!;
    expect(query.kind).toMatchObject({
      variant: "Query",
      parameters: [{ optional: false }, { optional: true }],
    });
    expect(result.types[query.ty]).toMatchObject({
      variant: "Reference",
      kind: { variant: "Query" },
    });
    const fallback = result.inputs.get(
      result.symbols.inputByName.get("fallback")!,
    )!;
    expect(result.constants[fallback.default!]).toMatchObject({
      variant: "Value",
      value: {
        variant: "Record",
        fields: [{ field: 0, value: { variant: "String", value: "" } }],
      },
    });
    expect(result.internConstant(result.constants[fallback.default!])).toBe(
      fallback.default,
    );
    encode(result);
  });

  it("stores a per-user row field in a relation owned by the original row", () => {
    const result = lower(`
      interface Item { title: string; note: PerUser<Default<string, "">> }
      export const Shelf = pattern<{ items: Item[] }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([]);
    const items = result.relations.get(
      result.symbols.relationByName.get("items")!,
    )!;
    const note = result.symbols.fieldByPath.get(
      "fixture.tsx#Shelf.items.note",
    )!;
    const scoped = result.relations.get(note.relation)!;
    expect(scoped.scope).toEqual({ variant: "PerUser" });
    expect(scoped.ownerColumn).toBeDefined();
    expect(result.types[scoped.fields.get(scoped.ownerColumn!)!.ty.ty]).toEqual(
      {
        variant: "Reference",
        kind: { variant: "RowRef", rowType: items.rowType },
      },
    );
    expect(items.fields.has(note.field)).toBe(false);
    expect(scoped.fields.has(note.field)).toBe(true);
    encode(result);
  });

  it("keeps externally assigned site IDs when declarations are verified", () => {
    const source = renamedFixture("title");
    const first = lower(source);
    const path = "fixture.tsx#Shelf/application:RowCard";
    const { lock } = reconcilePlanLock(first.lock, {
      relations: Object.entries(first.lock.relations.active).map((
        [name, id],
      ) => ({
        name,
        fields: Object.keys(first.lock.fields[id].active),
      })),
      exports: Object.keys(first.lock.exports.active),
      derivedSites: [path],
      views: ["shelf"],
    }, { updateLock: true });
    const again = lower(source, { lock, updateLock: false });
    expect(again.diagnostics).toEqual([]);
    expect(again.lockChanged).toBe(false);
    expect(again.symbols.siteByPath.get(path)).toEqual(
      deriveSiteId(lock, path),
    );
    expect(again.lock.views).toEqual(lock.views);
  });

  it("assigns permanent slots to nested indexed fields", () => {
    const source = `
      interface Item { address?: { street: string; city: string } }
      export const Shelf = pattern<{ items: PerSpace<Item[]> }>(() => ({}));
    `;
    const first = lower(source);
    const relationName = Object.keys(first.lock.relations.active)[0];
    const field = relationName + ".address.city";
    const next = lower(source, { indexedFields: new Set([field]) });
    expect(next.diagnostics).toEqual([]);
    const slot = next.symbols.fieldByPath.get(field)!;
    const stored = next.relations.get(slot.relation)!.fields.get(slot.field)!;
    expect(next.lock.fields[slot.relation].active["address.city"]).toBe(
      slot.field,
    );
    expect(stored.storage.variant).toBe("Column");
    expect(stored.ty.optional).toBe(true);
    expect(stored.nestedPath?.members).toEqual([{
      variant: "RecordField",
      slot: 0,
    }]);
    encode(next);
  });

  it("keeps all alternatives in a confidentiality clause", () => {
    const result = lower(`
      type First = { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:first" };
      type Second = { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:second" };
      export const App = pattern<{ text: Confidential<string, readonly [AnyOf<readonly [First, Second]>]> }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([]);
    const policy = [...result.policies.values()][0];
    const clause = [...policy.confidentiality.clauses][0];
    expect([...clause.alternatives].map((atom) => atom.parameters)).toEqual([
      [{ variant: "Principal", value: "did:key:first" }],
      [{ variant: "Principal", value: "did:key:second" }],
    ]);
  });

  it("diagnoses unresolved policy atoms and points to the declaration", () => {
    const result = lower(`
      declare const reader: { type: "https://commonfabric.org/cfc/atom/User"; subject: string };
      export const App = pattern<{ text: Confidential<string, readonly [typeof reader]> }>(() => ({}));
    `);
    const problem = result.diagnostics.find(({ rule }) => rule === "LANG-27");
    expect(problem?.message).toContain("Unresolved policy constant");
    expect(problem?.file).toBe("/fixture.tsx");
    expect(problem?.start.line).toBeGreaterThan(1);
    expect(problem?.end.offset).toBeGreaterThan(problem!.start.offset);
    expect(result.policies.size).toBe(0);
  });

  for (
    const [name, source] of [
      [
        "stored field",
        "interface Item { text: (string | null)[] }; export const App = pattern<{ items: Item[] }>(() => ({}));",
      ],
      [
        "input",
        'export const App = pattern<{ text: Default<string | null, ""> }>(() => ({}));',
      ],
      ["output", "export const App = pattern<{}>(() => ({ value: null }));"],
      [
        "event",
        "const action = handler<{ value: null }, {}>(() => {}); export const App = pattern<{}>(() => ({ action: action({}) }));",
      ],
      [
        "query parameter",
        "export const App = pattern<{ query: (value: string | null) => string[] }>(() => ({}));",
      ],
    ]
  ) {
    it(`rejects null in a ${name}`, () => {
      const result = lower(source);
      expect(
        result.diagnostics.some(({ message }) => message.includes("`null`")),
      ).toBe(true);
      expect(result.types).toEqual([]);
    });
  }

  for (
    const [name, source, extension] of [
      ["lunch-poll", lunchPoll, "tsx"],
      ["topics", topics, "ts"],
      ["fabrichat", fabrichat, "tsx"],
      ["home", home, "tsx"],
      ["mixed-list", mixedList, "tsx"],
      ["mixed-board", mixedBoard, "tsx"],
    ]
  ) {
    it(`lowers and verifies the ${name} survey against its lock`, () => {
      const program = programFor(source, `/${name}/main.${extension}`);
      const first = lowerDeclarations(program, { lineage, updateLock: true });
      expect(first.diagnostics).toEqual([]);
      expect(first.types.length).toBeGreaterThan(0);
      expect(first.relations.size).toBeGreaterThan(0);
      expect(first.inputs.size).toBeGreaterThan(0);
      expect(first.policies.size).toBeGreaterThan(0);
      expect(first.constants.length).toBeGreaterThan(0);
      const again = lowerDeclarations(program, { lineage, lock: first.lock });
      expect(again.diagnostics).toEqual([]);
      expect(again.lockChanged).toBe(false);
      expect(serializePlanLock(again.lock)).toBe(serializePlanLock(first.lock));
      expect(encode(again)).toEqual(encode(first));
    });
  }
});
