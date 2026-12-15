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
    type Default, type Kept, type Members, type PerSession, type PerSpace, type PerUser,
    type Principal, type RepresentsCurrentUser, type RequiresIntegrity, type Statement,
    type Vector, type Verb, type Writable, type WriteAuthorizedBy, cfcAtom, handler, pattern,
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

  it("encodes identical Home declarations when HomeOverview and HomeItemShelf swap", () => {
    const file = "/home/main.tsx";
    const program = programFor(home, file);
    const statements = program.getSourceFile(file)!.statements;
    const declaration = (name: string) =>
      statements.find((node) =>
        ts.isVariableStatement(node) &&
        node.declarationList.declarations.some((binding) =>
          ts.isIdentifier(binding.name) && binding.name.text === name
        )
      )!;
    const overview = declaration("HomeOverview");
    const shelf = declaration("HomeItemShelf");
    const reordered = home.slice(0, overview.getFullStart()) +
      shelf.getFullText() + home.slice(overview.end, shelf.getFullStart()) +
      overview.getFullText() + home.slice(shelf.end);
    const first = lowerDeclarations(program, { lineage, updateLock: true });
    const second = lowerDeclarations(programFor(reordered, file), {
      lineage,
      lock: first.lock,
    });
    expect(first.diagnostics).toEqual([]);
    expect(second.diagnostics).toEqual([]);
    expect(encode(second)).toEqual(encode(first));
  });

  it("uses lock order for query inputs and their interned types across patterns", () => {
    const declarations = [
      `export const First = pattern<{ find: (text: string) => { name: string }[] }>(() => ({}));`,
      `export const Second = pattern<{ search: (prefix: bigint) => { quantity: number }[] }>(() => ({}));`,
    ];
    const first = lower(declarations.join("\n"));
    const second = lower(declarations.toReversed().join("\n"), {
      lock: first.lock,
      updateLock: false,
    });
    expect(first.diagnostics).toEqual([]);
    expect(second.diagnostics).toEqual([]);
    const ids = [...first.inputs.keys()].sort((a, b) => a - b);
    expect([...second.inputs.keys()]).toEqual(ids);
    expect([...second.inputs.values()].map((input) => input.kind.variant))
      .toEqual(["Query", "Query"]);
    expect(encode(second)).toEqual(encode(first));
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
      export const App = pattern<{
        items: PerSpace<Default<Item[], []>>;
        reviews: PerSpace<Review[]>;
        draft: PerUser<Default<string, "">>;
        selected?: PerSession<Item>;
        guard: RequiresIntegrity<string, readonly [{ type: "https://commonfabric.org/cfc/atom/Service"; subject: "did:web:example.test" }]>;
      }>(() => ({}));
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
    expect([...result.policies.values()].some((policy) => policy.authorship))
      .toBe(true);
    expect(
      [...result.policies.values()].some((policy) =>
        policy.representedPrincipal
      ),
    ).toBe(true);
    encode(result);
  });

  it("binds a statement subject to the real relation declared after it", () => {
    const result = lower(`
      interface Target { title: string }
      interface Rating extends Statement { subject: Target; value: number }
      export const App = pattern<{ aRatings: Rating[]; zTargets: Target[] }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([]);
    const ratings = result.symbols.relationByName.get("aRatings")!;
    const targets = result.symbols.relationByName.get("zTargets")!;
    const target = result.relations.get(targets)!;
    const field = result.lock.fields[ratings].active.subject;
    expect(result.relations.get(ratings)?.kind).toEqual({
      variant: "Statement",
      subject: field,
    });
    const subjectType = result.relations.get(ratings)!.fields.get(field)!.ty.ty;
    expect(result.types[subjectType]).toEqual({
      variant: "Reference",
      kind: { variant: "RowRef", rowType: target.rowType },
    });
    expect(result.types[target.rowType]).toMatchObject({
      variant: "Row",
      fields: new Map([[result.lock.fields[targets].active.title, {
        ty: target.fields.get(result.lock.fields[targets].active.title)!.ty.ty,
        optional: false,
      }]]),
    });
    expect(result.symbols.relationByPath.size).toBe(2);
  });

  it("diagnoses a statement subject shared by two relations", () => {
    const result = lower(`
      interface Target { title: string }
      interface Rating extends Statement { subject: Target; value: number }
      export const App = pattern<{
        aRatings: Rating[]; firstTargets: Target[]; secondTargets: Target[];
      }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([
      expect.objectContaining({
        message: expect.stringContaining(
          "Ambiguous statement subject `Target`",
        ),
      }),
    ]);
    expect(result.relations.size).toBe(0);
  });

  it("rejects a statement subject with a different instantiation of the stored row", () => {
    const result = lower(`
      type Entity<Kind extends string> = { kind: Kind; title: string };
      interface Rating extends Statement { subject: Entity<"expected">; value: number }
      export const App = pattern<{ ratings: Rating[]; entities: Entity<"actual">[] }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([expect.objectContaining({
      message: expect.stringContaining(
        'No compatible relation for statement subject `Entity<"expected">`',
      ),
    })]);
    expect(result.relations.size).toBe(0);
  });

  it("lowers Members as an input reference with its minimum interface", () => {
    const file = "/fixture.tsx";
    const program = programFor(
      authoringImports + `
      interface Item { title: string }
      type Shelf = Members<Item>;
      type DefaultShelf = Default<Shelf, Shelf>;
      export const App = pattern<{
        plain?: Shelf;
        space: PerSpace<Shelf>;
        user: PerUser<Shelf>;
        session: PerSession<Shelf>;
        optional: PerSpace<Shelf> | undefined;
      }>(() => ({}));
    `,
      file,
    );
    const checker = program.getTypeChecker();
    const source = program.getSourceFile(file)!;
    const alias = source.statements.find((
      node,
    ): node is ts.TypeAliasDeclaration =>
      ts.isTypeAliasDeclaration(node) && node.name.text === "Shelf"
    )!;
    const type = checker.getTypeFromTypeNode(alias.type);
    const result = lowerDeclarations(program, {
      lineage,
      updateLock: true,
      interfaceByType: new Map([[type, { id: 7 }]]),
    });
    expect(result.diagnostics).toEqual([]);
    expect(result.relations.size).toBe(0);
    expect(result.inputs.size).toBe(5);
    for (const input of result.inputs.values()) {
      expect(input.kind.variant).toBe("Reference");
      expect(result.types[input.ty]).toEqual({
        variant: "Reference",
        kind: { variant: "Members", interface: 7 },
      });
    }
    const defaulted = source.statements.find((
      node,
    ): node is ts.TypeAliasDeclaration =>
      ts.isTypeAliasDeclaration(node) && node.name.text === "DefaultShelf"
    )!;
    const defaultedType = result.internType(
      checker.getTypeFromTypeNode(defaulted.type),
      defaulted.type,
    );
    expect(result.types[defaultedType]).toEqual({
      variant: "Reference",
      kind: { variant: "Members", interface: 7 },
    });
  });

  it("keeps a locked declaration schema for expression lowering", () => {
    const result = lower(`
      interface Row { title: string }
      export const App = pattern<{ rows: Row[] }>((state) => {
        const kept: Kept<Row[]> = state.rows.filter((row) => row.title !== "");
        return { kept };
      });
    `);
    expect(result.diagnostics).toEqual([]);
    const [[path, kept]] = [...result.symbols.keptByPath];
    expect(kept.relation).toBe(result.lock.relations.active[path]);
    expect(kept.site).toEqual(deriveSiteId(result.lock, path));
    const field = result.lock.fields[kept.relation].active.title;
    expect(result.types[kept.row.rowType]).toEqual({
      variant: "Row",
      fields: new Map([[field, kept.row.fields.get(field)!.ty]]),
    });
    expect(result.relations.has(kept.relation)).toBe(false);
    expect(kept.declaration.initializer?.getText()).toContain(
      "state.rows.filter",
    );
    encode(result);
  });

  for (
    const [name, parameter, declaration, initializer] of [
      ["a state property", "state", "", "state.rows"],
      ["an alias", "state", 'const source = state["rows"];', "source"],
      ["destructured state", "{ rows }", "", "rows"],
    ]
  ) {
    it(`rejects Kept on ${name} that reads a stored collection`, () => {
      const result = lower(`
        interface Row { title: string }
        type Materialized<T> = Kept<T>;
        export const App = pattern<{ rows: Row[] }>((${parameter}) => {
          ${declaration}
          const kept: Materialized<Row[]> = ${initializer};
          return { kept };
        });
      `);
      expect(result.diagnostics).toEqual([
        expect.objectContaining({
          rule: "LANG-83",
          message: expect.stringContaining(
            "stored collection or collection input",
          ),
        }),
      ]);
      expect(result.symbols.keptByPath.size).toBe(0);
    });
  }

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
      "entry#Shelf.items.note",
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
    const path = "entry#Shelf/application:RowCard";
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

  it("lowers registered atoms with their exact positional parameters", () => {
    const result = lower(`
      const deadline = cfcAtom.expires(123);
      const reader = cfcAtom.user("did:key:reader");
      type Service = { type: "https://commonfabric.org/cfc/atom/Service"; subject: "did:web:service.test" };
      type Display = { type: "https://commonfabric.org/cfc/atom/DisplayableToUser"; subject: "did:key:display" };
      type Ttl = { type: "https://commonfabric.org/cfc/atom/TTL"; seconds: 60 };
      export const App = pattern<{
        text: Confidential<string, readonly [typeof reader, Service, Display, typeof deadline, Ttl]>;
      }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([]);
    const policy = [...result.policies.values()][0];
    const atoms = [...policy.confidentiality.clauses].flatMap((
      { alternatives },
    ) => [...alternatives]).sort((a, b) => a.kind - b.kind);
    expect(atoms.map(({ kind, parameters }) => ({ kind, parameters }))).toEqual(
      [
        {
          kind: 0,
          parameters: [{ variant: "Principal", value: "did:key:reader" }],
        },
        {
          kind: 1,
          parameters: [{ variant: "Principal", value: "did:web:service.test" }],
        },
        {
          kind: 2,
          parameters: [{ variant: "Principal", value: "did:key:display" }],
        },
        { kind: 3, parameters: [{ variant: "Time", ticks: 123n }] },
        { kind: 4, parameters: [{ variant: "Int", value: 60n }] },
      ],
    );
    encode(result);
  });

  it("preserves constructor parameters in constant policy tuples", () => {
    const result = lower(`
      const expiry = [cfcAtom.expires(123), cfcAtom.expires(456)] as const;
      const audience = [...expiry, cfcAtom.user("did:key:reader")] as const;
      export const App = pattern<{ text: Confidential<string, typeof audience> }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([]);
    const [policy] = result.policies.values();
    const atoms = [...policy.confidentiality.clauses].flatMap(
      ({ alternatives }) => [...alternatives],
    );
    expect(atoms.map(({ kind, parameters }) => ({ kind, parameters })))
      .toEqual([
        {
          kind: 0,
          parameters: [{ variant: "Principal", value: "did:key:reader" }],
        },
        { kind: 3, parameters: [{ variant: "Time", ticks: 456n }] },
        { kind: 3, parameters: [{ variant: "Time", ticks: 123n }] },
      ]);
    encode(result);
  });

  it("attaches the output type and each declared policy to its locked export", () => {
    const result = lower(`
      type Reader = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
      type Source = { type: "https://commonfabric.org/cfc/atom/Service"; subject: "did:web:example.test" };
      type Output = {
        secret: Confidential<string, readonly [Reader]>;
        provided: RequiresIntegrity<string, readonly [Source]>;
        author: AuthoredByCurrentUser<string>;
        profile: RepresentsCurrentUser<Principal>;
      };
      export const App = pattern<{}, Output>(() => { throw new Error("fixture"); });
    `);
    expect(result.diagnostics).toEqual([]);
    const id = (name: string) =>
      result.lock.exports.active[`output:entry#App.${name}`];
    const policies = Object.fromEntries(
      [...result.labels].flatMap(([target, label]) =>
        target.variant === "Output" && label.variant === "Declared"
          ? [[target.field, result.policies.get(label.policy)!]]
          : []
      ),
    );
    const floor = policies[id("secret")].confidentiality;
    expect([...floor.clauses].flatMap(({ alternatives }) => [...alternatives]))
      .toEqual([{
        kind: 0,
        parameters: [{ variant: "Context", value: { variant: "Principal" } }],
        guards: new Map(),
        evidence: new Map(),
      }]);
    const provided = result.outputFields.get(id("provided"))!;
    expect(result.types[provided.ty]).toEqual({ variant: "String" });
    expect(result.policies.get(provided.requiresIntegrity!)).toEqual(
      policies[id("provided")],
    );
    expect(policies[id("provided")].integrity).toMatchObject({
      variant: "Atom",
      atom: {
        kind: 1,
        parameters: [{ variant: "Principal", value: "did:web:example.test" }],
      },
    });
    expect(policies[id("author")].authorship).toMatchObject({
      kind: 6,
      parameters: [{ variant: "Context", value: { variant: "Principal" } }],
    });
    expect(policies[id("profile")].representedPrincipal).toMatchObject({
      kind: 7,
      parameters: [{ variant: "Context", value: { variant: "Principal" } }],
    });
    expect(result.types[result.outputFields.get(id("profile"))!.ty]).toEqual({
      variant: "Principal",
    });
  });

  it("diagnoses an unresolved typeof in an inferred output at the type query", () => {
    const source = `
      declare const reader: { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:reader" };
      declare const text: Confidential<string, readonly [typeof reader]>;
      export const App = pattern<{}>(() => ({ text }));
    `;
    const result = lower(source);
    expect(result.diagnostics).toEqual([
      expect.objectContaining({
        rule: "LANG-27",
        message: "Unresolved policy constant `reader`.",
      }),
    ]);
    const [problem] = result.diagnostics;
    expect(
      (authoringImports + source).slice(
        problem.start.offset,
        problem.end.offset,
      ),
    )
      .toBe("typeof reader");
    expect(result.outputFields.size).toBe(0);
  });

  it("diagnoses an unresolved policy in a helper's output type", () => {
    const result = lower(`
      declare const reader: { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:reader" };
      function read(): Confidential<string, readonly [typeof reader]> { return ""; }
      export const App = pattern<{}>(() => ({ text: read() }));
    `);
    expect(result.diagnostics).toEqual([expect.objectContaining({
      rule: "LANG-27",
      message: "Unresolved policy constant `reader`.",
    })]);
  });

  it("diagnoses an unresolved typeof in an inferred generic output", () => {
    const source = `
      type Reader = { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:reader" };
      declare const reader: Reader;
      function read<A extends Reader>(): Confidential<string, readonly [A]> { return ""; }
      export const App = pattern<{}>(() => ({ text: read<typeof reader>() }));
    `;
    const result = lower(source);
    expect(result.diagnostics).toEqual([expect.objectContaining({
      rule: "LANG-27",
      message: "Unresolved policy constant `reader`.",
    })]);
    const [problem] = result.diagnostics;
    expect((authoringImports + source).slice(
      problem.start.offset,
      problem.end.offset,
    )).toBe("typeof reader");
  });

  it("lowers a constant passed through a generic policy argument", () => {
    const result = lower(`
      const reader = cfcAtom.user("did:key:reader");
      function read<A>() { return "" as Confidential<string, readonly [A]>; }
      export const App = pattern<{}>(() => ({ text: read<typeof reader>() }));
    `);
    expect(result.diagnostics).toEqual([]);
    const [policy] = result.policies.values();
    const [clause] = policy.confidentiality.clauses;
    const [atom] = clause.alternatives;
    expect(atom.parameters).toEqual([
      { variant: "Principal", value: "did:key:reader" },
    ]);
  });

  it("encodes authorized writers with their lock-assigned handler ID", () => {
    const result = lower(`
      const another = handler<void, {}>(() => {});
      const write = handler<void, {}>(() => {});
      const bound: Verb<void> = write({});
      type Output = {
        fromHandler: WriteAuthorizedBy<string, typeof write>;
        fromVerb: WriteAuthorizedBy<string, typeof bound>;
      };
      export const App = pattern<{}, Output>(() => ({ fromHandler: "", fromVerb: "" }));
    `);
    expect(result.diagnostics).toEqual([]);
    const id = result.lock.handlers.active["entry#write"];
    expect(id).not.toBe(result.lock.handlers.active["entry#another"]);
    expect(result.policies.size).toBe(2);
    for (const policy of result.policies.values()) {
      expect(policy.authorizedWriters?.clauses).toEqual(
        new Set([{
          alternatives: new Set([{
            kind: 5,
            parameters: [{ variant: "Int", value: BigInt(id) }],
            guards: new Map(),
            evidence: new Map(),
          }]),
        }]),
      );
    }
    encode(result);
  });

  it("allows either handler in a writer union", () => {
    const result = lower(`
      const first = handler<void, {}>(() => {});
      const second = handler<void, {}>(() => {});
      type Output = { text: WriteAuthorizedBy<string, typeof first | typeof second> };
      export const App = pattern<{}, Output>(() => ({ text: "" }));
    `);
    expect(result.diagnostics).toEqual([]);
    const [policy] = result.policies.values();
    const clauses = [...policy.authorizedWriters!.clauses];
    expect(clauses).toHaveLength(1);
    expect(clauses[0].alternatives.size).toBe(2);
    encode(result);
  });

  it("diagnoses an unresolved writer at its type query", () => {
    const source = `
      declare const write: Verb<void>;
      type Output = { text: WriteAuthorizedBy<string, typeof write> };
      export const App = pattern<{}, Output>(() => ({ text: "" }));
    `;
    const result = lower(source);
    expect(result.diagnostics).toEqual([expect.objectContaining({
      rule: "LANG-27",
      message: "Unresolved WriteAuthorizedBy handler `write`.",
    })]);
    const [problem] = result.diagnostics;
    expect((authoringImports + source).slice(
      problem.start.offset,
      problem.end.offset,
    )).toBe("typeof write");
    expect(result.policies.size).toBe(0);
  });

  it("encodes both principal claims in integrity requirements", () => {
    for (
      const [name, kind] of [["authored-by", 6], [
        "represents-principal",
        7,
      ]] as const
    ) {
      for (const subject of ["Principal", "CurrentPrincipal"]) {
        const result = lower(`
          interface Input{verified:RequiresIntegrity<string,readonly [{kind:"${name}";subject:${subject}}]>}
          export const App=pattern<Input>((state)=>({verified:state.verified}));
        `);
        expect(result.diagnostics).toEqual([]);
        expect([...result.policies.values()][0].integrity).toMatchObject({
          variant: "Atom",
          atom: {
            kind,
            parameters: [{
              variant: "Context",
              value: { variant: "Principal" },
            }],
          },
        });
        encode(result);
      }
    }
  });

  it("joins union output policies independent of branch and declaration order", () => {
    const one = `
      type FirstReader = { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:first" };
      type FirstProof = { type: "https://commonfabric.org/cfc/atom/Service"; subject: "did:web:z" };
      type First = { text: RequiresIntegrity<Confidential<string, readonly [FirstReader]>, readonly [FirstProof]> };
    `;
    const two = `
      type SecondReader = { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:second" };
      type SecondProof = { type: "https://commonfabric.org/cfc/atom/Service"; subject: "did:web:alpha" };
      type Second = { text: RequiresIntegrity<Confidential<string, readonly [SecondReader]>, readonly [SecondProof]> };
    `;
    const run = (first: string, second: string, union: string) =>
      lower(`
      ${first}
      ${second}
      declare const combined: ${union};
      export const App = pattern<{}>(() => combined);
    `);
    const result = run(one, two, "First | Second");
    const reordered = run(two, one, "Second | First");
    expect(result.diagnostics).toEqual([]);
    expect(reordered.diagnostics).toEqual([]);
    const output = [...result.outputFields.values()][0];
    expect(result.types[output.ty]).toEqual({ variant: "String" });
    expect(result.policies.get(output.requiresIntegrity!)?.integrity)
      .toMatchObject({
        variant: "All",
        terms: ["did:web:z", "did:web:alpha"].map((value) => ({
          variant: "Atom",
          atom: { parameters: [{ variant: "Principal", value }] },
        })),
      });
    const floor = result.policies.get(
      result.lock.policies.active["entry#App/output.text:floor"],
    )!;
    const subjects = [...floor.confidentiality.clauses].flatMap(
      ({ alternatives }) =>
        [...alternatives].flatMap((atom) => atom.parameters),
    );
    expect(subjects).toEqual(
      ["did:key:first", "did:key:second"].map((value) => ({
        variant: "Principal",
        value,
      })),
    );
    expect(encode(result)).toEqual(encode(reordered));
  });

  it("keeps packed arrays when their elements have no nested policies", () => {
    const result = lower(`
      interface Row { values: { text: string }[] }
      export const App = pattern<{ rows: Row[] }>(() => ({}));
    `);
    expect(result.diagnostics).toEqual([]);
    const id = result.symbols.relationByName.get("rows")!;
    const fields = result.relations.get(id)!.fields;
    expect(fields.size).toBe(1);
    const field = fields.get(result.lock.fields[id].active.values)!;
    expect(field.nestedPath).toBeUndefined();
    expect(result.types[field.ty.ty].variant).toBe("Array");
    encode(result);
  });

  it("diagnoses a nested field policy across an array boundary", () => {
    const source = `
      type Reader = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
      interface Row { values: { text: Confidential<string, readonly [Reader]> }[] }
      export const App = pattern<{ rows: Row[] }>(() => ({}));
    `;
    const result = lower(source);
    expect(result.diagnostics).toEqual([expect.objectContaining({
      message: expect.stringContaining(
        "values[].text` crosses an array boundary",
      ),
    })]);
    const [problem] = result.diagnostics;
    expect(
      (authoringImports + source).slice(
        problem.start.offset,
        problem.end.offset,
      ),
    )
      .toBe("Confidential<string, readonly [Reader]>");
    expect(result.relations.size).toBe(0);
  });

  it("diagnoses a nested output policy across an array boundary", () => {
    const source = `
      type Reader = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
      declare const rows: Array<{ label: Confidential<string, readonly [Reader]> }>;
      export const App = pattern<{}>(() => ({ value: { rows } }));
    `;
    const result = lower(source);
    expect(result.diagnostics).toEqual([expect.objectContaining({
      rule: "PLAN-61",
      message: expect.stringContaining(
        "value.rows[].label` crosses an array boundary",
      ),
    })]);
    const [problem] = result.diagnostics;
    expect((authoringImports + source).slice(
      problem.start.offset,
      problem.end.offset,
    )).toBe("Confidential<string, readonly [Reader]>");
    expect(result.outputFields.size).toBe(0);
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
      ["fabrichat", fabrichat, "tsx"],
      ["home", home, "tsx"],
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

  for (
    const [source, file] of [[lunchPoll, "lunch-poll/main.tsx"], [
      topics,
      "topics/main.ts",
    ]]
  ) {
    it(`preserves the profile integrity subject in ${file}`, () => {
      const result = lowerDeclarations(programFor(source, "/" + file), {
        lineage,
        updateLock: true,
      });
      expect(result.diagnostics).toEqual([]);
      expect([...result.policies.values()].map((p) => p.integrity))
        .toContainEqual({
          variant: "Atom",
          atom: {
            kind: 7,
            parameters: [{
              variant: "Context",
              value: { variant: "Principal" },
            }],
            guards: new Map(),
            evidence: new Map(),
          },
        });
    });
  }

  for (
    const [name, source, extension, atom] of [
      ["mixed-list", mixedList, "tsx", "StoredTitle"],
    ]
  ) {
    it(`diagnoses unregistered policy atoms in the ${name} survey`, () => {
      const program = programFor(source, `/${name}/main.${extension}`);
      const result = lowerDeclarations(program, { lineage, updateLock: true });
      const diagnostic = result.diagnostics.find((problem) =>
        problem.rule === "LANG-27" &&
        problem.message.includes(atom) &&
        source.slice(problem.start.offset, problem.end.offset).includes(atom)
      );
      expect(diagnostic).toBeDefined();
      expect(
        result.diagnostics.every(({ message }) =>
          message.includes("has no registered portable representation")
        ),
      ).toBe(true);
      expect(result.policies.size).toBe(0);
      expect(result.lockChanged).toBe(false);
    });
  }
});
