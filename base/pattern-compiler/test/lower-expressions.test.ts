import { expect } from "@std/expect";
import ts from "typescript";

import { describe, it } from "@commonfabric/test-support/test";

import { type Body, isBody, symbolAt, Symbols } from "../src/check/symbols.ts";
import {
  type ExpressionInput,
  type ExpressionLowerContext,
  type FieldBinding,
  lowerFunction,
  lowerQuery,
  type LowerResult,
  type PatternBinding,
  type RelationBinding,
} from "../src/lower/expressions/mod.ts";
import {
  decodeExecutablePlan,
  encodeExecutablePlan,
} from "../src/plan/codec.ts";
import type {
  Block,
  Constant,
  ExecutablePlan,
  Function as PlanFunction,
  IndexDef,
  InputDef,
  MinimumInterface,
  Operation,
  PolicyDef,
  QueryDef,
  RelationDef,
  SubPlanUse,
  TypeDef,
} from "../src/plan/schema.ts";
import lunchPoll from "../../pattern-language/survey/lunch-poll/main.tsx" with {
  type: "text",
};
// @ts-types="./fixtures/source-text.d.ts"
import es from "../../static/assets/types/es2023.d.ts" with { type: "text" };

const api = `
  export type Kept<T> = T;
  export type Available<T> = T | {readonly state: "pending" | "refused"};
  export type Vector<Source extends string = "numbers"> = {readonly source: Source};
  export type Principal = string & { readonly principalBrand: unique symbol };
  export type Collection<T> = readonly T[];
  export type PatternState<T> = T;
  export interface PatternRef<I, O> { bind<T extends Partial<I>>(x: T): PatternRef<Omit<I, keyof T>, O>; (x: I): O }
  export type Pattern<I, O> = PatternRef<I, O>;
  export type PerUser<T> = T;
  export type PerSpace<T> = T;
  export type Confidential<T, _R = unknown> = T;
  export type Default<T, _Initial = unknown> = T;
  export type RequiresIntegrity<T, _R = unknown> = T;
  export type WriteAuthorizedBy<T, _Handler = unknown> = T;
  export type AuthoredByCurrentUser<T> = T;
  export type RepresentsCurrentUser<T> = T;
  export type CurrentPrincipal = Principal;
  export type PerSession<T> = T;
  export type Statement = { at: number };
  export function pattern<I, O>(f: (state: I, ctx: {viewer: Principal; utcDay: number}) => O): O;
  export function handler<E, S>(f: Function): (state: S) => (event: E) => void;
  export function isPending<T>(input: Available<T>): boolean;
  export function isRefused<T>(input: Available<T>): boolean;
  export function isUnavailable<T>(input: Available<T>): boolean;
  export function hasIntegrity<T>(input: T): boolean;
  export function searchText<T>(rows: readonly T[], query: string, options: {
    fields: (row: T) => string[]; weights?: number[]; match?: "all" | "any"; prefix?: boolean;
  }): { row: T; score: number }[];
  export function nearest<T>(rows: readonly T[], key: (row: T) => Vector | undefined, target: Vector,
    options?: {metric?: "cosine" | "euclidean"}): { row: T; distance: number }[];
  export const UI: unique symbol;
`;

const packageName = "@commonfabric/pattern-language";
const searchImports =
  `import { type Vector, searchText, nearest } from "${packageName}";
  interface Item { title: string; live: boolean; vector: Vector }
  declare const items: Item[], other: Item[], target: Vector;
`;

/** A stand-alone declaration adapter with real TypeScript symbols and plan tables. */
function fixture(source: string) {
  const files = new Map([["/fixture.tsx", source], ["/lib.d.ts", es], [
    "/authoring.d.ts",
    api,
  ]]);
  const options: ts.CompilerOptions = {
    strict: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    jsx: ts.JsxEmit.Preserve,
    types: [],
    paths: { [packageName]: ["/authoring.d.ts"] },
  };
  const program = ts.createProgram(["/fixture.tsx"], options, {
    getSourceFile: (file, version) =>
      files.has(file)
        ? ts.createSourceFile(file, files.get(file)!, version, true)
        : undefined,
    getDefaultLibFileName: () => "/lib.d.ts",
    writeFile: () => {},
    getCurrentDirectory: () => "/",
    getCanonicalFileName: (file) => file,
    useCaseSensitiveFileNames: () => true,
    getNewLine: () => "\n",
    fileExists: (file) => files.has(file),
    readFile: (file) => files.get(file),
  });
  const file = program.getSourceFile("/fixture.tsx")!;
  const symbols = new Symbols(program);
  const checker = program.getTypeChecker();
  const types: TypeDef[] = [];
  const typeIds = new Map<string, number>();
  const translated = new Map<ts.Type, number>();
  const layouts = new Map<number, Map<string, FieldBinding>>();
  const fieldIds = new Map<string, number>();
  const constants: Constant[] = [];
  const functions: PlanFunction[] = [];
  const queries = new Map<number, QueryDef>();
  const relations = new Map<number, RelationDef>();
  const policies = new Map<number, PolicyDef>();
  const contracts = new Map<number, MinimumInterface>();
  const subPlans = new Map<number, SubPlanUse>();
  const referenceRows: RelationBinding[] = [];
  const bindings = new Map<ts.Symbol, RelationBinding>();
  const inputs = new Map<number, InputDef>();
  const inputBindings = new Map<ts.Symbol, ExpressionInput>();
  const patterns = new Map<ts.Symbol, PatternBinding>();
  const work: { site: Uint8Array; read?: string; scans?: number }[] = [];
  const sites = new Map<string, Uint8Array>();
  const names = new Map<
    string,
    ts.VariableDeclaration | Body | ts.BindingElement
  >();

  /** Interns canonical type shapes across the test declaration and body passes. */
  function internTypeDef(definition: TypeDef): number {
    const key = JSON.stringify(
      definition,
      (_name, value) => value instanceof Map ? [...value] : value,
    );
    const prior = typeIds.get(key);
    if (prior !== undefined) return prior;
    const id = types.push(definition) - 1;
    typeIds.set(key, id);
    return id;
  }

  /** Assigns stable field IDs for this fixture's record layout. */
  function fields(type: ts.Type): Map<string, FieldBinding> {
    return new Map(
      type.getProperties().map((symbol) => {
        const field = checker.getTypeOfSymbolAtLocation(
          symbol,
          symbol.valueDeclaration ?? symbol.declarations?.[0] ?? file,
        );
        const name = symbol.name;
        const fieldId = fieldIds.get(name) ?? fieldIds.size + 10;
        fieldIds.set(name, fieldId);
        const optional = Boolean(symbol.flags & ts.SymbolFlags.Optional);
        return [name, {
          fieldId,
          typeId: internType(
            optional ? checker.getNonNullableType(field) : field,
          ),
          optional,
        }];
      }),
    );
  }

  /** Converts the subset of TypeScript fixture types used by these plans. */
  function internType(type: ts.Type): number {
    const prior = translated.get(type);
    if (prior !== undefined) return prior;
    const flags = type.flags;
    let def: TypeDef;
    if (symbols.isType(type, "PatternRef")) {
      const id = internTypeDef({
        variant: "Reference",
        kind: { variant: "PatternRef", interface: 0 },
      });
      translated.set(type, id);
      return id;
    }
    if (symbols.isNamed(type.aliasSymbol, "Principal")) {
      def = { variant: "Principal" };
    } else if (symbols.isType(type, "Vector")) {
      def = { variant: "Vector", source: { variant: "Numbers" } };
    } else if (symbols.isNamed(type.aliasSymbol, "Available")) {
      def = {
        variant: "Available",
        value: internType(type.aliasTypeArguments![0]),
      };
    } else if (flags & ts.TypeFlags.BooleanLike) def = { variant: "Bool" };
    else if (flags & ts.TypeFlags.NumberLike) def = { variant: "Number" };
    else if (flags & ts.TypeFlags.BigIntLike) def = { variant: "Int" };
    else if (flags & ts.TypeFlags.StringLike) def = { variant: "String" };
    else if (flags & (ts.TypeFlags.Undefined | ts.TypeFlags.Void)) {
      def = { variant: "Unit" };
    } else if (flags & ts.TypeFlags.Null) {
      def = { variant: "FunctionLocal", ty: { variant: "Null" } };
    } else if (type.isUnion()) {
      const rest = type.types.filter((part) =>
        !(part.flags & ts.TypeFlags.Undefined)
      );
      if (rest.length === 1 && rest.length !== type.types.length) {
        def = { variant: "Optional", value: internType(rest[0]) };
      } else if (rest.every((part) => part.isStringLiteral())) {
        def = {
          variant: "Enum",
          cases: new Map(rest.map((part, tag) => [tag, part.value])),
        };
      } else if (rest.every((part) => part.flags & ts.TypeFlags.BooleanLike)) {
        def = { variant: "Bool" };
      } else if (rest.every((part) => part.flags & ts.TypeFlags.NumberLike)) {
        def = { variant: "Number" };
      } else {throw new Error(
          `Unhandled fixture union ${checker.typeToString(type)}`,
        );}
    } else if (checker.isArrayType(type)) {
      def = {
        variant: "Array",
        element: internType(
          checker.getTypeArguments(type as ts.TypeReference)[0],
        ),
      };
    } else if (flags & ts.TypeFlags.Object) {
      const layout = fields(type);
      def = {
        variant: "Record",
        fields: new Map(
          [...layout.values()].map((
            { fieldId, typeId, optional },
          ) => [fieldId, {
            ty: typeId,
            optional: optional ?? false,
            requiresIntegrity: undefined,
          }]),
        ),
      };
      const result = internTypeDef(def);
      layouts.set(result, layout);
    } else {throw new Error(
        `Unhandled fixture type ${checker.typeToString(type)}`,
      );}
    const id = internTypeDef(def);
    translated.set(type, id);
    return id;
  }

  /** Finds named source declarations without reproducing their initializers. */
  function visit(node: ts.Node): void {
    if (
      (ts.isVariableDeclaration(node) || ts.isBindingElement(node) ||
        isBody(node)) &&
      node.name && ts.isIdentifier(node.name)
    ) names.set(node.name.text, node);
    ts.forEachChild(node, visit);
  }
  visit(file);

  /** Defines a permanent relation with fields that match its row type. */
  function relationDef(
    rowType: number,
    source: RelationDef["source"],
  ): RelationDef {
    const row = types[rowType];
    if (row.variant !== "Row") throw new TypeError("Expected a row");
    return {
      rowType,
      source,
      kind: { variant: "Record" },
      scope: { variant: "PerSpace" },
      allowSkip: false,
      ownerColumn: undefined,
      indexes: new Map(),
      policies: {
        existence: undefined,
        declaredFloor: undefined,
        writeCeiling: undefined,
        authorship: undefined,
        representedPrincipal: undefined,
        authorizedWriters: undefined,
      },
      fields: new Map(
        [...row.fields].map((
          [field, ty],
        ) => [field, {
          ty,
          nestedPath: undefined,
          storage: { variant: "Column" },
          default: undefined,
          floor: undefined,
          writeCeiling: undefined,
        }]),
      ),
    };
  }

  /** Registers a standalone stored row with the fixture catalog. */
  function storedRow(type: ts.Type): RelationBinding {
    const layout = fields(type);
    const rowType = internTypeDef({
      variant: "Row",
      fields: new Map([...layout.values()].map(
        (
          { fieldId, typeId, optional },
        ) => [fieldId, {
          ty: typeId,
          optional: optional ?? false,
          requiresIntegrity: undefined,
        }],
      )),
    });
    layouts.set(rowType, layout);
    const relation = relations.size;
    relations.set(relation, relationDef(rowType, { variant: "Stored" }));
    return { relation, rowType, fields: layout };
  }

  const context: ExpressionLowerContext = {
    program,
    checker,
    symbols,
    internType,
    internTypeDef,
    typeDef: (id) => types[id],
    internConstant: (constant) => constants.push(constant) - 1,
    resolveRelation(node) {
      const symbol = "flags" in node && "getName" in node
        ? node
        : symbolAt(checker, node);
      return symbol && bindings.get(symbol);
    },
    resolveField: (type, name) => layouts.get(type)?.get(name),
    relationsForType: (row) =>
      [...bindings.values(), ...referenceRows].filter(({ rowType }) =>
        rowType === row
      ),
    resolveInput(node) {
      const symbol = symbolAt(checker, node);
      return symbol && inputBindings.get(symbol);
    },
    resolvePattern(node) {
      const symbol = symbolAt(checker, node);
      return symbol && patterns.get(symbol);
    },
    resolveSiteId(node, kind) {
      const key = `${node.getStart()}:${kind}`;
      let site = sites.get(key);
      if (!site) {
        site = new Uint8Array(32);
        new DataView(site.buffer).setUint32(0, sites.size + 1);
        sites.set(key, site);
      }
      return site;
    },
    addFunction: (body) => functions.push(body) - 1,
    addQuery(definition) {
      const id = queries.size;
      queries.set(id, definition);
      return id;
    },
    addSearchIndex(relation, index) {
      const definition = relations.get(relation)!;
      const id = definition.indexes.size;
      relations.set(relation, {
        ...definition,
        indexes: new Map([...definition.indexes, [id, index]]),
      });
      return id;
    },
    recordCollectionRead(site, read) {
      work.push({ site, read: read.variant });
    },
    recordWork(site, counts) {
      work.push({ site, scans: counts.relationsScanned.size });
    },
    addKeptRelation(query, definition) {
      const id = relations.size;
      relations.set(
        id,
        relationDef(definition.output.rowType, {
          variant: "Derived",
          query,
          kind: { variant: "Kept" },
          key: [],
        }),
      );
      return id;
    },
  };

  return {
    context,
    functions,
    types,
    constants,
    queries,
    relations,
    work,
    patterns,
    policies,
    contracts,
    subPlans,
    names,
    checker,
    /** Adds a scan source tied to a particular authored binding. */
    relation(name: string) {
      const node = names.get(name)!;
      const symbol = symbolAt(checker, node.name!)!;
      const type = checker.getTypeAtLocation(node.name!);
      const element = checker.getTypeArguments(type as ts.TypeReference)[0];
      const binding = storedRow(element);
      translated.set(element, binding.rowType);
      bindings.set(symbol, binding);
    },
    /** Declares the target relation of an authored row reference. */
    reference(name: string) {
      const declaration = file.statements.find((
        node,
      ): node is ts.InterfaceDeclaration =>
        ts.isInterfaceDeclaration(node) && node.name.text === name
      )!;
      const type = checker.getTypeAtLocation(declaration.name);
      const binding = storedRow(type);
      referenceRows.push(binding);
      translated.set(
        type,
        internTypeDef({
          variant: "Reference",
          kind: { variant: "RowRef", rowType: binding.rowType },
        }),
      );
    },
    /** Supplies a collection or singleton through a typed plan input. */
    input(name: string, singleton = true, source?: ExpressionInput["source"]) {
      const node = names.get(name)!;
      const type = checker.getTypeAtLocation(node.name!);
      const element = internType(
        singleton
          ? type
          : checker.getTypeArguments(type as ts.TypeReference)[0],
      );
      const input = inputs.size;
      inputs.set(input, {
        ty: internTypeDef({ variant: "Array", element }),
        kind: { variant: "Value" },
        default: undefined,
        requiresIntegrity: undefined,
      });
      inputBindings.set(symbolAt(checker, node.name!)!, {
        input,
        element,
        singleton,
        source,
      });
    },
    /** Lowers a fixture function and registers its body in the encoded plan. */
    function(name: string, options?: Parameters<typeof lowerFunction>[2]) {
      const entry = names.get(name)!;
      if (!isBody(entry)) throw new TypeError(`Expected function ${name}`);
      const body = success(lowerFunction(context, entry, options));
      functions.push(body);
      return body;
    },
    /** Finds an authored declaration and runs the same entry point as M7.2. */
    query(name: string, options?: Parameters<typeof lowerQuery>[2]) {
      const entry = names.get(name)!;
      if (!ts.isVariableDeclaration(entry)) {
        throw new TypeError(`Expected variable ${name}`);
      }
      return lowerQuery(context, entry, options);
    },
    /** Encodes and decodes the complete plan assembled by the test. */
    roundTrip(): ExecutablePlan {
      const plan: ExecutablePlan = {
        header: {
          formatVersion: 1,
          languageVersion: 1,
          executionProfile: Uint8Array.fromHex(
            "daf07afa2a354e67bfcdc648703a7c000d24e0a5acef4da99a783cc0ab9e49ef",
          ),
          lineage: new Uint8Array(32).fill(1),
        },
        types,
        constants,
        functions,
        relations,
        inputs,
        queries,
        views: new Map(),
        handlers: new Map(),
        rules: new Map(),
        effects: new Map(),
        templates: new Map(),
        subPlans,
        policies,
        labels: new Map(),
        interface: {
          outputs: new Map(),
          queries: new Map(),
          verbs: new Map(),
          provides: new Map(),
          requires: contracts,
          relationWork: new Map(),
          collectionReads: new Map(),
        },
      };
      const encoded = encodeExecutablePlan(plan);
      const decoded = decodeExecutablePlan(encoded.bytes);
      expect(encodeExecutablePlan(decoded).bytes).toEqual(encoded.bytes);
      return decoded;
    },
  };
}

/** Extracts a succeeded lowering, showing authored diagnostics when it fails. */
function success<T>(result: LowerResult<T>): T {
  if (result.value === undefined) {
    throw new Error(JSON.stringify(result.diagnostics));
  }
  return result.value;
}

/** Visits the operations in dependency order, including structured arms. */
function operations(block: Block): Operation[] {
  // The interpreter only allocates slots for results. A resultless
  // instruction must follow the final slot consumed by a block.
  for (const instruction of block.instructions.slice(0, -1)) {
    expect(instruction.result).toBeDefined();
  }
  return block.instructions.flatMap(({ operation }) => {
    const arms = operation.variant === "If"
      ? [operation.yes.body, operation.no.body]
      : operation.variant === "Block"
      ? [operation.arm.body]
      : operation.variant === "Loop"
      ? [operation.body]
      : operation.variant === "Switch"
      ? [...operation.arms.values()].map((arm) => arm.body)
      : [];
    return [operation, ...arms.flatMap(operations)];
  });
}

describe("compiled-row expression lowering", () => {
  it("emits structured blocks for assignments, optionals, switch and loops", () => {
    const test = fixture(`
      function sum(xs: number[], extra?: {n: number}): number {
        let total = extra?.n ?? 0;
        for (const x of xs) {
          if (x < 0) continue;
          if (x === 99) break;
          total += x;
        }
        for (let i = 0; i < 2; i++) total += i;
        while (total < 8) total++;
        switch (total) {
          case 8: total += 2; break;
          default: total -= 2;
        }
        return total;
      }
    `);
    const body = test.function("sum");
    expect(operations(body.body).filter(({ variant }) => variant === "Loop"))
      .toHaveLength(3);
    expect(
      operations(body.body).some(({ variant }) => variant === "OptionalGet"),
    ).toBe(true);
    expect(body.body.exit.variant).toBe("Return");
    test.roundTrip();
  });

  it("uses the bootstrap library IDs and native mutable-array operations", () => {
    const test = fixture(`
      function parse(text: string): string {
        const clean = text.trim().toLowerCase().slice(0, 4);
        return /ab/i.test(clean) && clean.startsWith("a") && clean.includes("b")
          ? clean : String(Math.max(Math.abs(-3), 2));
      }
      function numbers(xs: number[]): number {
        const local = xs.map((x) => x * 2).filter((x) => x > 0);
        local.push(8);
        local.pop();
        return local.slice(0, 3).at(-1) ?? local.length;
      }
    `);
    const parse = test.function("parse");
    expect(
      operations(parse.body).flatMap((op) =>
        op.variant === "Library" ? [op.op] : []
      ),
    )
      .toEqual([24, 27, 17, 3, 22, 21, 48, 61, 42]);
    const numbers = operations(test.function("numbers").body);
    expect(numbers.filter((op) => op.variant === "Library").map((op) => op.op))
      .toEqual([79]);
    expect(numbers.some(({ variant }) => variant === "ArrayPush")).toBe(true);
    expect(numbers.some(({ variant }) => variant === "ArrayPop")).toBe(true);
    expect(numbers.some(({ variant }) => variant === "ArraySlice")).toBe(true);
    test.roundTrip();
  });

  it("emits indexed text and vector search for direct, projected and filtered rows", () => {
    const test = fixture(
      searchImports + `
      const text = searchText(items, "breakfast", {fields: (row) => [row.title]});
      const mapped = searchText(items.map(row => ({text: row.title})), "breakfast", {fields: row => [row.text]}).slice(0, 3);
      const near = nearest(items.filter(row => row.live === true), row => row.vector, target, {metric: "euclidean"});
      const projected = nearest(items.map(row => ({key: row.vector})), row => row.key, target).slice(0, 2);
    `,
    );
    test.relation("items");
    for (
      const [name, expected] of [
        ["text", ["Scan", "TextSearch"]],
        ["mapped", ["Scan", "TextSearch", "Map", "Window"]],
        ["near", ["Scan", "Nearest"]],
        ["projected", ["Scan", "Nearest", "Map", "Window"]],
      ] as const
    ) {
      expect(
        success(test.query(name, { searchCandidates: true })).definition.nodes
          .map(({ operator }) => operator.variant),
      ).toEqual(expected);
    }
    expect(test.query("text").diagnostics[0].message).toContain("A scored hit");
    const indexes = [...test.relations.get(0)!.indexes.values()] as IndexDef[];
    expect(indexes.map(({ variant }) => variant)).toEqual([
      "Text",
      "Text",
      "Vector",
      "Vector",
    ]);
    expect(indexes[2]).toMatchObject({
      variant: "Vector",
      filter: expect.any(Number),
    });
    expect(test.work.filter(({ scans }) => scans === 0)).toHaveLength(4);
    test.roundTrip();
  });

  it("reports unavailable search recomputation with Kept guidance at the authored call", () => {
    const test = fixture(
      searchImports + `
      const hits = searchText(items.slice(0, 10), "breakfast", {fields: row => [row.title]});
      const union = nearest([...items, ...other], row => row.vector, target);
    `,
    );
    test.relation("items");
    test.relation("other");
    for (const name of ["hits", "union"]) {
      const result = test.query(name);
      expect(result.value).toBeUndefined();
      expect(result.diagnostics[0]).toMatchObject({
        rule: "SEARCH-40",
        severity: "notice",
        file: "/fixture.tsx",
      });
      expect(result.diagnostics[0].message).toContain("Kept");
      expect(result.diagnostics[1].message).toContain(
        "no pure recomputing search operation",
      );
    }
  });

  it("keeps a traced incremental query and refuses a stored collection or scalar", () => {
    const test = fixture(
      searchImports + `
      import type { Kept } from "${packageName}";
      const kept: Kept<Item[]> = items.flatMap(row => [row]);
      const stored: Kept<Item[]> = items;
      const scalar: Kept<number> = 1;
    `,
    );
    test.relation("items");
    const result = success(test.query("kept"));
    expect(result.definition.evaluation.variant).toBe("Incremental");
    expect(result.definition.identity.variant).toBe("SubKey");
    expect(result.definition.nodes[1].operator).toMatchObject({
      variant: "Map",
      subKey: expect.any(Object),
    });
    expect(test.relations.get(result.kept!)?.source).toMatchObject({
      variant: "Derived",
      kind: { variant: "Kept" },
    });
    expect(test.query("stored").diagnostics.at(-1)?.message).toContain(
      "already stored",
    );
    expect(test.query("scalar").diagnostics.at(-1)?.message).toContain(
      "requires a collection",
    );
    test.roundTrip();
  });

  it("lowers explicit integrity and availability tests using typed plan operands", () => {
    const test = fixture(`
      import {hasIntegrity, isPending, isRefused, isUnavailable, type Available} from "${packageName}";
      function inspect(input: Available<string>): boolean {
        return isPending(input) || isRefused(input) || hasIntegrity(input);
      }
    `);
    const { functions, names, context } = test;
    const body = names.get("inspect")!;
    if (!isBody(body)) throw new TypeError("Expected inspect");
    const result = success(
      lowerFunction({ ...context, resolveIntegrity: () => 3 }, body),
    );
    functions.push(result);
    test.policies.set(3, {
      confidentiality: { clauses: new Set() },
      integrity: { variant: "None" },
      authorship: undefined,
      representedPrincipal: undefined,
      authorizedWriters: undefined,
    });
    const ops = operations(result.body);
    expect(ops.filter(({ variant }) => variant === "ReasonOf")).toEqual([
      { variant: "ReasonOf", input: 0 },
      { variant: "ReasonOf", input: 0 },
    ]);
    expect(ops.find(({ variant }) => variant === "LabelMeets")).toMatchObject({
      variant: "LabelMeets",
      requirement: 3,
    });
    test.roundTrip();
  });

  it("lowers the Lunch Poll derived declarations and selected profile helper from the survey", () => {
    const test = fixture(lunchPoll);
    test.reference("Profile");
    test.reference("Option");
    test.relation("votes");
    test.relation("people");
    test.input("options", false);
    test.input("profile");
    test.input("host");
    test.input("viewer", true, { variant: "Viewer" });
    test.input("utcDay", true, { variant: "CurrentDate" });
    const helper = test.function("selectedProfile");
    const ops = operations(helper.body);
    expect(ops.some(({ variant }) => variant === "SetHas")).toBe(true);
    expect(ops.some(({ variant }) => variant === "Query")).toBe(true);
    const own = success(test.query("own"));
    expect(own.definition.viewerDependent).toBe(true);
    for (
      const name of ["joined", "isHost", "today", "tallies", "ranked", "winner"]
    ) {
      const result = success(test.query(name));
      expect(
        result.definition.nodes[result.definition.output.node].operator.variant,
      ).toBe("Apply");
    }
    test.roundTrip();
  });

  it("keeps pattern binding separate from a reference-target creation site", () => {
    const test = fixture(`
      import type {PatternRef} from "${packageName}";
      type Child = PatternRef<{text: string}, { title: string }>;
      function bound(child: Child) { return child.bind({text: "lunch"}); }
      function create(child: Child) { return child({text: "lunch"}); }
    `);
    const text = test.context.internTypeDef({ variant: "String" });
    const pattern = test.context.internTypeDef({
      variant: "Reference",
      kind: { variant: "PatternRef", interface: 0 },
    });
    const instance = test.context.internTypeDef({
      variant: "Reference",
      kind: { variant: "Instance", interface: 0 },
    });
    const inputs = new Map([["text", { fieldId: 4, typeId: text }]]);
    test.contracts.set(0, {
      inputs: new Map([[4, {
        name: { current: "text", former: new Set() },
        ty: { ty: text, optional: false, requiresIntegrity: undefined },
      }]]),
      outputs: new Map(),
      queries: new Map(),
      verbs: new Map(),
      allowSkip: false,
    });
    test.subPlans.set(1, {
      site: new Uint8Array(32).fill(1),
      target: { variant: "Reference", interface: 0 },
      bindings: new Map(),
      mode: { variant: "Once" },
    });
    for (const name of ["bound", "create"]) {
      const body = test.names.get(name)!;
      if (!isBody(body)) throw new TypeError("Expected a helper");
      const lowered = success(lowerFunction(
        {
          ...test.context,
          resolvePattern: (node) => ({
            subPlan: ts.isCallExpression(node) ? 1 : 0,
            type: pattern,
            inputs,
          }),
        },
        body,
        {
          parameters: [pattern],
          result: name === "bound" ? pattern : instance,
          kind: { variant: name === "bound" ? "Pure" : "Handler" },
        },
      ));
      test.functions.push(lowered);
      expect(operations(lowered.body).at(-1)).toMatchObject(
        name === "bound"
          ? { variant: "PatternBind", reference: 0 }
          : { variant: "InstanceCreateRef", reference: 0, subPlan: 1 },
      );
    }
    test.roundTrip();
  });

  it("links a per-row pattern element to its stable owner query", () => {
    const test = fixture(`
      import type {PatternRef} from "${packageName}";
      declare global { namespace JSX { interface Element { title: string } } }
      interface Owner { child: PatternRef<{}, {title: string}> }
      declare const owners: Owner[];
      const children = owners.map(row => <row.child />);
    `);
    test.relation("owners");
    test.contracts.set(0, {
      inputs: new Map(),
      outputs: new Map(),
      queries: new Map(),
      verbs: new Map(),
      allowSkip: false,
    });
    const declaration = test.names.get("children")!;
    if (!ts.isVariableDeclaration(declaration)) {
      throw new TypeError("Expected a derived declaration");
    }
    const output = test.context.internTypeDef({
      variant: "Reference",
      kind: { variant: "Instance", interface: 0 },
    });
    const query = success(lowerQuery({
      ...test.context,
      addPerRowRef(_element, owner, site) {
        test.subPlans.set(0, {
          site,
          target: { variant: "Reference", interface: 0 },
          bindings: new Map(),
          mode: { variant: "PerRow", query: owner },
        });
        return { subPlan: 0, rowType: output };
      },
    }, declaration));
    expect(query.definition.nodes.map(({ operator }) => operator.variant))
      .toEqual(["Scan", "PerRowRef"]);
    expect(test.queries.get(0)?.identity).toEqual({
      variant: "Input",
      from: 0,
    });
    expect(query.definition.output.rowType).toBe(output);
    test.roundTrip();
  });

  it("emits a reference to the named subplan use without calling it", () => {
    const test = fixture(`
      import type {PatternRef} from "${packageName}";
      declare const Child: PatternRef<{}, {title: string}>;
      function reference() { return Child; }
    `);
    const declaration = test.names.get("reference")!;
    if (!isBody(declaration)) throw new TypeError("Expected a function");
    const type = test.context.internTypeDef({
      variant: "Reference",
      kind: { variant: "PatternRef", interface: 0 },
    });
    const body = success(
      lowerFunction(
        {
          ...test.context,
          resolvePattern: () => ({ subPlan: 4, type, inputs: new Map() }),
        },
        declaration,
        { result: type },
      ),
    );
    expect(operations(body.body)).toEqual([{
      variant: "PatternRef",
      subPlan: 4,
    }]);
  });

  it("declares the query parameter and consumer used by a pending guard", () => {
    const test = fixture(`
      import {isPending, type Available} from "${packageName}";
      declare const input: Available<string>;
      const pending = isPending(input);
    `);
    test.input("input");
    const query = success(test.query("pending"));
    expect(query.definition.guards).toEqual([{
      parameter: 0,
      path: [],
      consumer: 0,
    }]);
    expect(query.arguments.get(0)?.getText()).toBe("input");
    test.roundTrip();
  });

  it("reports unsupported syntax and host methods with exact end-exclusive spans", () => {
    const source = `
      declare function hostFetch(): number;
      async function run(): Promise<number> { return 1; }
      function unknown(): number { return hostFetch(); }
      function generator(): number { return yield 1; }
    `;
    const test = fixture(source);
    for (
      const [name, construct, text] of [["run", "AsyncKeyword", "async"], [
        "unknown",
        "hostFetch",
        "hostFetch()",
      ], ["generator", "YieldExpression", "yield 1"]] as const
    ) {
      const node = test.names.get(name)!;
      if (!isBody(node)) throw new TypeError("Expected a body");
      const result = lowerFunction(test.context, node);
      expect(result.value).toBeUndefined();
      const [diagnostic] = result.diagnostics;
      expect(diagnostic).toMatchObject({
        construct,
        file: "/fixture.tsx",
        severity: "error",
      });
      expect(source.slice(diagnostic.start.offset, diagnostic.end.offset)).toBe(
        text,
      );
    }
    expect(test.functions).toHaveLength(0);
  });
});
