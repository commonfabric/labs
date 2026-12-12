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
import { evaluatePlainSource } from "../src/plain-eval/source.ts";
import type {
  Block,
  CollectionRead,
  Constant,
  ExecutablePlan,
  Function as PlanFunction,
  InputDef,
  MinimumInterface,
  Operation,
  PolicyDef,
  QueryDef,
  RelationDef,
  SubPlanUse,
  TypeDef,
  WorkCounts,
} from "../src/plan/schema.ts";

const lunchPoll = Deno.readTextFileSync(
  new URL("../../pattern-language/survey/lunch-poll/main.tsx", import.meta.url),
);
const es = Deno.readTextFileSync(
  new URL("../../static/assets/types/es2023.d.ts", import.meta.url),
);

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
  export function isSyncing<T>(input: Available<T>): boolean;
  export function isObsolete<T>(input: Available<T>): boolean;
  export function hasError<T>(input: Available<T>): boolean;
  export function isUnavailable<T>(input: Available<T>): boolean;
  export function isReady<T>(input: Available<T>): boolean;
  export function hasIntegrity<T>(input: T): boolean;
  export function searchText<T>(rows: readonly T[], query: string, options: {
    fields: (row: T) => string[]; weights?: number[]; match?: "all" | "any"; prefix?: boolean;
  }): { item: T; score: number; spans: { field: number; start: number; end: number }[] }[];
  export function toVector(numbers: number[]): Vector;
  export function nearest<T>(rows: readonly T[], key: (row: T) => Vector | undefined, target: Vector | number[] | undefined,
    options?: {metric?: "cosine" | "euclidean"}): { item: T; distance: number }[];
  export const UI: unique symbol;
`;

const packageName = "@commonfabric/pattern-language";
const searchImports =
  `import { type Vector, searchText, nearest } from "${packageName}";
  interface Item { title: string; live: boolean; vector: Vector }
  declare const items: Item[], other: Item[], target: Vector, selected: boolean;
`;

interface NativeRun {
  readonly query: number;
  readonly arguments?: readonly unknown[];
  readonly bound?: Readonly<Record<number, unknown>>;
  readonly inputs?: Readonly<Record<number, unknown>>;
  readonly rows?: readonly {
    readonly relation: number;
    readonly id: number;
    readonly order?: number;
    readonly fields: Readonly<Record<number, unknown>>;
  }[];
  readonly saveCursor?: boolean;
}

/** Runs the same canonical plan bytes through Rust verification and execution. */
async function runNative(
  plan: ExecutablePlan,
  runs: readonly (NativeRun & { entry: number })[],
): Promise<readonly { value?: unknown; fault?: string }[]> {
  const process = new Deno.Command("cargo", {
    args: [
      "run",
      "--quiet",
      "--locked",
      "-p",
      "commonfabric-core-reference",
      "--example",
      "compiler-query-fixture",
    ],
    cwd: new URL("../../../runtime/core/", import.meta.url),
    stdin: "piped",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const write = async () => {
    const input = process.stdin.getWriter();
    try {
      await input.write(new TextEncoder().encode(JSON.stringify({
        plan: encodeExecutablePlan(plan).bytes.toHex(),
        runs,
      })));
    } finally {
      await input.close();
    }
  };
  const [result] = await Promise.all([process.output(), write()]);
  const decoder = new TextDecoder();
  if (!result.success) throw new Error(decoder.decode(result.stderr));
  return JSON.parse(decoder.decode(result.stdout));
}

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
  const integrityFields = new Map<string, number>();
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
  const collectionReads = new Map<Uint8Array, CollectionRead>();
  const relationWork = new Map<Uint8Array, WorkCounts>();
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
        const declaration = symbol.valueDeclaration;
        const optionalPayload =
          declaration && ts.isPropertySignature(declaration) &&
            declaration.type
            ? checker.getTypeFromTypeNode(declaration.type)
            : checker.getNonNullableType(field);
        return [name, {
          fieldId,
          typeId: internType(optional ? optionalPayload : field),
          optional,
          finite: name === "rank",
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
    } else if (!type.isUnion() && symbols.isType(type, "Vector")) {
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
          [...layout].map((
            [name, { fieldId, typeId, optional }],
          ) => [fieldId, {
            ty: typeId,
            optional: optional ?? false,
            requiresIntegrity: integrityFields.get(name),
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
      fields: new Map([...layout].map(
        (
          [name, { fieldId, typeId, optional }],
        ) => [fieldId, {
          ty: typeId,
          optional: optional ?? false,
          requiresIntegrity: integrityFields.get(name),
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
      collectionReads.set(site, read);
      work.push({ site, read: read.variant });
    },
    recordWork(site, counts) {
      relationWork.set(site, counts);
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
    interface: { collectionReads, relationWork },
    integrityFields,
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
    input(
      name: string,
      singleton = true,
      source?: ExpressionInput["source"],
      requiresIntegrity?: number,
    ) {
      const node = names.get(name)!;
      const type = checker.getTypeAtLocation(node.name!);
      const element = internType(
        singleton
          ? type
          : checker.getTypeArguments(type as ts.TypeReference)[0],
      );
      const input = inputs.size;
      if (!source) {
        inputs.set(input, {
          ty: singleton
            ? element
            : internTypeDef({ variant: "Array", element }),
          kind: { variant: "Value" },
          default: undefined,
          requiresIntegrity,
        });
      }
      inputBindings.set(symbolAt(checker, node.name!)!, {
        input,
        element,
        singleton,
        source,
        requiresIntegrity,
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
    query(name: string) {
      const entry = names.get(name)!;
      if (!ts.isVariableDeclaration(entry)) {
        throw new TypeError(`Expected variable ${name}`);
      }
      return lowerQuery(context, entry);
    },
    /** Maps authored names to the field identifiers in this test plan. */
    record(value: Readonly<Record<string, unknown>>) {
      return Object.fromEntries(
        Object.entries(value).map(([key, item]) => {
          const id = fieldIds.get(key);
          if (id === undefined) {
            throw new TypeError(`Unknown fixture field ${key}`);
          }
          return [id, item];
        }),
      );
    },
    /** Registers an explicit native query entry and verifies the complete executable. */
    execute(runs: readonly NativeRun[]) {
      const entries = new Map<number, number>();
      const requests = runs.map((run) => {
        let entry = entries.get(run.query);
        if (entry === undefined) {
          const query = queries.get(run.query)!;
          const parameters = query.parameters.filter(({ source }) =>
            source.variant === "Caller"
          ).map(({ ty }) => ty);
          const result = internTypeDef({
            variant: "Array",
            element: query.output.rowType,
          });
          const signature = internTypeDef({
            variant: "Signature",
            parameters,
            result,
          });
          entry = functions.push({
            kind: { variant: "Pure" },
            signature,
            locals: [],
            body: {
              parameters,
              result: undefined,
              instructions: [{
                result,
                operation: {
                  variant: "Query",
                  query: run.query,
                  arguments: parameters.map((_, slot) => slot),
                  cardinality: { variant: "Many" },
                },
              }],
              exit: { variant: "Return", value: parameters.length },
            },
            effects: {
              reads: {
                queries: new Set([run.query]),
                relations: new Set(),
                fields: new Set(),
                throughParameters: new Map(),
                inputs: new Set(),
              },
              writes: new Set(),
              writesThroughParameters: new Map(),
              creates: new Set(),
              createsInstances: new Set(),
              removes: new Set(),
              sends: new Set(),
              effects: new Set(),
              context: new Set(),
            },
            calls: new Set(),
            resultLabel: { variant: "Dynamic" },
          }) - 1;
          entries.set(run.query, entry);
        }
        return { ...run, entry };
      });
      return runNative(this.roundTrip(), requests);
    },
    /** Adds a cursor read with the total order emitted for the original slice. */
    nextPage(query: number) {
      const original = queries.get(query)!;
      const { output } = original;
      const node = original.nodes[output.node];
      if (node.operator.variant !== "Window") {
        throw new TypeError("Expected a window");
      }
      const id = original.parameters.length;
      const count = node.operator.spec.anchor.variant === "Slice" &&
          node.operator.spec.count.variant === "Constant"
        ? {
          variant: "Constant" as const,
          id: constants.push({
            variant: "Value",
            ty: internTypeDef({ variant: "Int" }),
            value: { variant: "Int", value: 10n },
          }) - 1,
        }
        : node.operator.spec.count;
      const next = queries.size;
      queries.set(next, {
        ...original,
        parameters: [...original.parameters, {
          id,
          ty: internTypeDef({ variant: "Opaque" }),
          source: { variant: "Caller" },
        }],
        nodes: [...original.nodes.slice(0, output.node), {
          ...node,
          operator: {
            ...node.operator,
            spec: {
              ...node.operator.spec,
              anchor: {
                variant: "Cursor",
                value: { variant: "Parameter", id },
              },
              count,
              offset: undefined,
            },
          },
        }],
      });
      return next;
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
          collectionReadSites: collectionReads,
          relationWorkSites: relationWork,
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

  it("keeps ranked search hits through projections, partition filters, unions and windows", () => {
    const test = fixture(
      searchImports + `
      const text = searchText(items, "breakfast", {fields: row => [row.title]});
      const mapped = searchText(items.filter(row => row.live === selected)
        .map(row => { const title = row.title.trim(); return {title}; }), "breakfast", {fields: row => [row.title]}).slice(0, 3);
      const near = nearest(items.filter(row => row.live === true), row => row.vector, target, {metric: "euclidean"});
      const neighbors = nearest([...items, ...other], row => row.vector, target).slice(0, 2);
      const union = searchText(items.concat(other), "breakfast", {fields: row => [row.title]});
      const nested = searchText(items, "breakfast", {fields: row => [row.title]}).length > 0;
    `,
    );
    test.relation("items");
    test.relation("other");
    for (
      const [name, expected] of [
        ["text", ["Scan", "IndexedSearch"]],
        ["mapped", ["Scan", "IndexedSearch", "Window"]],
        ["near", ["Scan", "IndexedSearch"]],
        ["neighbors", ["Scan", "Scan", "IndexedSearch", "Window"]],
        ["union", ["Scan", "Scan", "IndexedSearch"]],
        ["nested", ["Scan", "IndexedSearch", "Apply"]],
      ] as const
    ) {
      const result = test.query(name);
      expect(result.diagnostics.some(({ rule }) => rule === "SEARCH-40")).toBe(
        false,
      );
      expect(
        success(result).definition.nodes.map(({ operator }) =>
          operator.variant
        ),
      )
        .toEqual(expected);
      const search = success(result).definition.nodes.find(({ operator }) =>
        operator.variant === "IndexedSearch"
      )!.operator;
      if (search.variant !== "IndexedSearch") {
        throw new TypeError("Expected search");
      }
      expect(
        operations(test.functions[search.function].body).find(({ variant }) =>
          variant === "SearchRanks"
        ),
      ).toBeDefined();
      if (name === "mapped") {
        expect(search.sources[0]).toMatchObject({
          project: expect.any(Number),
          parts: [{ variant: "Parameter", id: 0 }],
        });
      }
    }
    const { interface: planInterface } = test.roundTrip();
    const reads = [...planInterface.collectionReadSites!];
    expect(reads.map(([, read]) => read)).toContainEqual({
      variant: "TextSearch",
      indexed: true,
      relations: new Set([0, 1]),
    });
    expect(reads.map(([, read]) => read)).toContainEqual({
      variant: "VectorSearch",
      indexed: true,
      relations: new Set([0, 1]),
    });
    for (const [site, read] of reads) {
      if (read.variant === "TextSearch" || read.variant === "VectorSearch") {
        const work = [...planInterface.relationWorkSites!].find(([key]) =>
          key.every((byte, index) => byte === site[index])
        )?.[1];
        expect(work).toMatchObject({
          rowsReturned: true,
          relationsScanned: new Set(),
        });
      }
    }
  });

  it("recomputes non-indexable text and vector searches and reports Kept eligibility at the call", () => {
    const test = fixture(
      searchImports + `
      const hits = searchText(items.slice(0, 10), "breakfast", {fields: row => [row.title]});
      const flat = nearest(items.flatMap(row => [row]), row => row.vector, target);
      declare const lowerBound: string;
      const ranged = searchText(items.filter(row => row.title > lowerBound), "breakfast", {fields: row => [row.title]});
    `,
    );
    test.relation("items");
    test.input("lowerBound");
    for (
      const [name, construct, keptAccepted, reason] of [
        [
          "hits",
          "searchText",
          true,
          "The search input is a window or reordered collection.",
        ],
        [
          "flat",
          "nearest",
          true,
          "The search input is a flatMap, which can emit several elements per source row.",
        ],
        [
          "ranged",
          "searchText",
          false,
          "The filter cannot select search partitions by row-only tests and parameter equality.",
        ],
      ] as const
    ) {
      const result = test.query(name);
      const { definition } = success(result);
      expect(definition.nodes[definition.output.node].operator.variant).toBe(
        "RecomputedSearch",
      );
      const notices = result.diagnostics.filter(({ rule }) =>
        rule === "SEARCH-40"
      );
      expect(notices).toHaveLength(1);
      expect(notices[0]).toMatchObject({
        rule: "SEARCH-40",
        severity: "notice",
        file: "/fixture.tsx",
        construct,
        message: `\`${construct}\`: ${reason} Search recomputes. Kept would ${
          keptAccepted ? "be accepted" : "be refused"
        }.`,
        searchFallback: {
          reason,
          keptAccepted,
        },
      });
    }
    expect([...test.interface.collectionReads.values()]).toContainEqual({
      variant: "VectorSearch",
      indexed: false,
      relations: new Set([0]),
    });
    test.roundTrip();
  });

  it("attributes fallback work to the receiver and reports indexed access separately", async () => {
    const test = fixture(
      searchImports + `
      const combined = other.length + items.length +
        searchText(items.slice(0, 10), "breakfast", {fields: row => [row.title]}).length;
      const indexed = searchText(items, "breakfast", {fields: row => [row.title]});
      declare const shown: number;
      const nested = { matches: indexed.slice(0, shown) };
    `,
    );
    test.relation("items");
    test.relation("other");
    const fallback = success(test.query("combined"));
    const indexed = success(test.query("indexed"));
    const nested = success(test.query("nested"));
    expect(nested.definition.nodes.map(({ operator }) => operator.variant))
      .toEqual(["Scan", "IndexedSearch", "Window", "Apply"]);
    for (const [site, read] of test.interface.collectionReads) {
      if (read.variant !== "TextSearch") continue;
      expect(read.relations).toEqual(new Set([0]));
      expect(test.interface.relationWork.get(site)?.relationsScanned)
        .toEqual(read.indexed ? new Set() : new Set([0]));
    }
    const operator =
      indexed.definition.nodes[indexed.definition.output.node].operator;
    if (operator.variant !== "IndexedSearch") {
      throw new TypeError("Expected indexed search");
    }
    expect(operator.sources).toHaveLength(1);
    const [{ from, index, parts }] = operator.sources;
    expect(indexed.definition.nodes[from.node].operator)
      .toEqual({ variant: "Scan", relation: 0 });
    expect(parts).toEqual([]);
    expect(test.relations.get(0)?.indexes.get(index)).toMatchObject({
      variant: "Search",
      site: operator.site,
      spec: { variant: "Text" },
    });
    expect(test.relations.get(1)?.indexes.size).toBe(0);
    const rows = [
      {
        relation: 0,
        id: 1,
        fields: test.record({ title: "breakfast", live: true, vector: [1] }),
      },
      {
        relation: 1,
        id: 2,
        fields: test.record({ title: "other", live: true, vector: [1] }),
      },
      {
        relation: 0,
        id: 3,
        fields: test.record({
          title: "breakfast breakfast",
          live: true,
          vector: [1],
        }),
      },
    ];
    const [combined, hits, nestedResult] = await test.execute([
      { query: fallback.query, rows },
      { query: indexed.query, rows },
      { query: nested.query, rows, arguments: [1] },
    ]);
    expect(combined).toEqual({ value: [5] });
    const ranked = hits.value as readonly Readonly<Record<number, unknown>>[];
    expect(ranked).toHaveLength(2);
    expect(ranked[0]).toMatchObject(test.record({ item: rows[2].fields }));
    expect(nestedResult).toEqual({
      value: [test.record({ matches: ranked.slice(0, 1) })],
    });
  });

  it("verifies absent vector targets and returns an empty hit list", async () => {
    const test = fixture(
      searchImports + `
      import { toVector } from "${packageName}";
      declare const absent: undefined;
      declare const maybeVector: Vector | undefined;
      declare const maybeNumbers: number[] | undefined;
      const literal = nearest(items, r => r.vector, undefined, {metric: "euclidean"});
      const expression = nearest(items, r => r.vector, absent, {metric: "euclidean"});
      const typed = nearest(items, r => r.vector, maybeVector, {metric: "euclidean"});
      const skippedKey = nearest(items, r => toVector([1 / 0]), undefined);
      const skippedFallbackKey = nearest(items.slice(0, 10), r => toVector([1 / 0]), maybeVector);
      const numbers = nearest(items.slice(0, 10), r => r.vector, maybeNumbers, {metric: "euclidean"});
    `,
    );
    test.relation("items");
    const [
      literal,
      expression,
      typed,
      skippedKey,
      skippedFallbackKey,
      numbers,
    ] = [
      "literal",
      "expression",
      "typed",
      "skippedKey",
      "skippedFallbackKey",
      "numbers",
    ].map((name) => success(test.query(name)));
    const rows = [{
      relation: 0,
      id: 1,
      fields: test.record({ title: "a", live: true, vector: [1] }),
    }];
    const results = await test.execute([
      { query: literal.query, rows },
      { query: expression.query, rows, arguments: [null] },
      { query: typed.query, rows, arguments: [null] },
      { query: skippedKey.query, rows },
      { query: skippedFallbackKey.query, rows, arguments: [null] },
      { query: numbers.query, rows, arguments: [null] },
      { query: numbers.query, rows, arguments: [[0]] },
    ]);
    expect(results.slice(0, 6)).toEqual(
      Array.from({ length: 6 }, () => ({ value: [] })),
    );
    expect(results[6]).toEqual({
      value: [test.record({
        item: rows[0].fields,
        distance: 1,
      })],
    });
  });

  for (const fallback of [false, true]) {
    it(`pages ${fallback ? "recomputed" : "indexed"} search windows across a change in hit ranks`, async () => {
      const receiver = fallback ? "items.flatMap(row => [row])" : "items";
      const test = fixture(
        searchImports + `
        declare const shown: number;
        const hits = nearest(${receiver}, r => r.vector, target, {metric: "euclidean"});
        const skipped = hits.slice(1);
        const limited = hits.slice(0, shown);
      `,
      );
      test.relation("items");
      const skipped = success(test.query("skipped"));
      const limited = success(test.query("limited"));
      for (const { definition } of [skipped, limited]) {
        expect(definition.nodes[definition.output.node].operator.variant).toBe(
          "Window",
        );
        expect(
          definition.nodes.some(({ operator }) =>
            operator.variant === "Apply" ||
            operator.variant === "ApplyWithArguments"
          ),
        ).toBe(false);
      }
      const row = (
        id: number,
        order: number,
        distance: number,
        title: string,
      ) => ({
        relation: 0,
        id,
        order,
        fields: test.record({ title, live: true, vector: [distance] }),
      });
      const a = row(1, 10, 1, "A");
      const b = row(4, 20, 2, "B");
      const c = row(2, 30, 2, "C");
      const d = row(3, 5, 0, "D");
      const initial = [a, b];
      const changed = [d, a, b, c];
      const results = await test.execute([
        {
          query: skipped.query,
          arguments: [[0]],
          rows: initial,
          saveCursor: true,
        },
        {
          query: test.nextPage(skipped.query),
          arguments: [[0], "page"],
          rows: changed,
        },
        {
          query: limited.query,
          arguments: [[0], 2],
          rows: initial,
          saveCursor: true,
        },
        {
          query: test.nextPage(limited.query),
          arguments: [[0], 2, "page"],
          rows: changed,
        },
        { query: limited.query, arguments: [[0], -1.2], rows: changed },
      ]);
      const hit = (row: typeof a, distance: number) =>
        test.record({ item: row.fields, distance });
      expect(results).toEqual([
        { value: [hit(b, 2)] },
        { value: [hit(c, 2)] },
        { value: [hit(a, 1), hit(b, 2)] },
        { value: [hit(c, 2)] },
        { value: [hit(d, 0), hit(a, 1), hit(b, 2)] },
      ]);
    });
  }

  it("uses the upstream sequence for a window whose projection discarded the sort column", () => {
    const test = fixture(`
      declare const rows: { rank: number; title: string }[];
      const titles = rows.toSorted((a, b) => a.rank - b.rank).slice(0, 10)
        .map(row => ({ title: row.title })).slice(0, 2);
    `);
    test.relation("rows");
    const { definition } = success(test.query("titles"));
    const windows = definition.nodes.flatMap(({ operator }) =>
      operator.variant === "Window"
        ? [operator.spec.order.map(({ column }) => column.variant)]
        : []
    );
    expect(windows).toEqual([["Field", "InputOrder", "RowIdentity"], [
      "InputOrder",
      "RowIdentity",
    ]]);
    test.roundTrip();
  });

  it("recomputes a spread flatMap and refuses to keep its untraced rows", () => {
    const test = fixture(`
      import type { Kept } from "${packageName}";
      declare const rows: { items: string[] }[];
      const spread = rows.flatMap(row => [...row.items]);
      const kept: Kept<string[]> = rows.flatMap(row => [...row.items]);
    `);
    test.relation("rows");
    const { definition } = success(test.query("spread"));
    expect(definition.identity).toEqual({ variant: "Untraced" });
    expect(definition.nodes.map(({ operator }) => operator.variant)).toEqual([
      "Scan",
      "Apply",
    ]);
    expect(test.query("kept").diagnostics.at(-1)).toMatchObject({
      rule: "LANG-83",
    });
    test.roundTrip();
  });

  it("reads the live length of a for-of iterator and resolves Math by its receiver symbol", () => {
    const test = fixture(`
      function append(): number {
        const xs = [1, 2];
        let total = 0;
        for (const x of xs) {
          total += x;
          if (x === 1) xs.push(4);
        }
        return total;
      }
      function builtin(x: number) { return Math.abs(x); }
      function parameter(math: Math, x: number) { return math.abs(x); }
      function shadow(Math: typeof globalThis.Math, x: number) { return Math.abs(x); }
    `);
    const loop = test.function("append").body;
    expect(
      loop.instructions.some(({ operation }) =>
        operation.variant === "ArrayLen"
      ),
    ).toBe(false);
    expect(operations(loop).filter(({ variant }) => variant === "ArrayLen"))
      .toHaveLength(1);
    expect(operations(test.function("builtin").body)).toContainEqual(
      expect.objectContaining({ variant: "Library", op: 48 }),
    );
    const numeric = test.context.internTypeDef({ variant: "Number" });
    for (const name of ["parameter", "shadow"]) {
      const result = lowerFunction(test.context, test.names.get(name) as Body, {
        parameters: [numeric, numeric],
      });
      expect(result.value).toBeUndefined();
      expect(result.diagnostics[0].construct).toBe("abs");
    }
    test.roundTrip();
  });

  it("lowers a correlated join, first-occurrence distinct, and scalar groups", () => {
    const test = fixture(`
      declare const tallies: { participant: string; amount: bigint; count: number }[];
      declare const visits: { participant: string; place: string }[];
      const bare = visits;
      const joined = tallies.flatMap(tally => visits.filter(visit => visit.participant === tally.participant));
      const places = [...new Set(visits.map(visit => visit.place))];
      const sum = tallies.reduce((sum, row) => sum + row.amount, (0_0n));
      const float = tallies.reduce((sum, row) => sum + row.count, 0);
      const size = tallies.length;
      const min = Math.min(...tallies.map(row => row.count));
      const max = Math.max(...tallies.map(row => row.count));
    `);
    test.relation("tallies");
    test.relation("visits");
    expect(success(test.query("bare")).definition.nodes[0].operator.variant)
      .toBe("Scan");
    const [bare] = test.interface.relationWork.values();
    expect(bare.relationsScanned).toEqual(new Set([1]));
    expect(success(test.query("joined")).definition.identity.variant).toBe(
      "Join",
    );
    expect(success(test.query("places")).definition.identity.variant).toBe(
      "Distinct",
    );
    const { definition: floating } = success(test.query("float"));
    expect(floating.nodes[floating.output.node].operator.variant).toBe("Apply");
    const { definition: checked } = success(test.query("sum"));
    expect(checked.nodes[checked.output.node].operator.variant).toBe("Apply");
    for (
      const [name, kind] of [
        ["size", "Count"],
        ["min", "Min"],
        ["max", "Max"],
      ]
    ) {
      const { definition } = success(test.query(name));
      const group = definition.nodes.find(({ operator }) =>
        operator.variant === "Group"
      )!.operator;
      expect(group.variant === "Group" && group.aggregates.get(1)?.kind.variant)
        .toBe(kind);
    }
    test.roundTrip();
  });

  it("registers nested and aliased availability guards on their bound field paths", () => {
    const test = fixture(`
      import {isUnavailable, isSyncing, hasError, isObsolete, type Available} from "${packageName}";
      declare const input: { status: Available<string>; detail: number };
      const status = input.status;
      const ready = (!isUnavailable(status) && !isSyncing(input.status))
        || (hasError(input.detail) ? false : isObsolete(input.detail));
    `);
    test.input("input");
    const { definition } = success(test.query("ready"));
    expect(definition.parameters.map(({ source }) => source)).toEqual([{
      variant: "Input",
      input: 0,
    }]);
    expect(definition.guards.map(({ parameter, path }) => [parameter, path]))
      .toEqual([[0, [10]], [0, [11]]]);
    const ops = operations(test.functions[definition.guards[0].consumer].body);
    expect(
      new Set(
        ops.flatMap((op) =>
          op.variant === "ReasonIs" ? [op.reason.variant] : []
        ),
      ),
    )
      .toEqual(new Set(["Pending", "Syncing", "Refused", "Error", "Obsolete"]));
    test.roundTrip();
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

  it("checks required integrity when reading a bound input or row field", () => {
    const test = fixture(`
      import type { RequiresIntegrity } from "${packageName}";
      declare const token: RequiresIntegrity<string>;
      declare const rows: { reviewed: RequiresIntegrity<number> }[];
      const bound = token.length;
      const reviewed = rows.map(row => row.reviewed);
    `);
    test.policies.set(0, {
      confidentiality: { clauses: new Set() },
      integrity: { variant: "None" },
      authorship: undefined,
      representedPrincipal: undefined,
      authorizedWriters: undefined,
    });
    test.integrityFields.set("reviewed", 0);
    test.input("token", true, undefined, 0);
    test.relation("rows");
    for (const name of ["bound", "reviewed"]) {
      const { definition } = success(test.query(name));
      const operator = definition.nodes[definition.output.node].operator;
      if (!("function" in operator)) {
        throw new TypeError("Expected a query evaluator");
      }
      const ops = operations(test.functions[operator.function].body);
      expect(ops).toContainEqual(
        expect.objectContaining({ variant: "LabelMeets", requirement: 0 }),
      );
      expect(ops.some(({ variant }) => variant === "RequireIntegrity")).toBe(
        true,
      );
    }
    test.roundTrip();
  });

  it("binds a time bucket without requiring a caller argument or collection input", () => {
    const test = fixture(`
      declare const time: number;
      const later = time + 1;
    `);
    test.input("time", true, { variant: "TimeBucket", seconds: 60n });
    const result = success(test.query("later"));
    expect(result.definition.parameters.map(({ source }) => source))
      .toEqual([{ variant: "TimeBucket", seconds: 60n }]);
    expect(result.definition.viewerDependent).toBe(false);
    expect(result.arguments.size).toBe(0);
    expect(result.definition.nodes.map(({ operator }) => operator.variant))
      .toEqual(["ApplyWithArguments"]);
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
    for (const name of ["own", "joined", "isHost"]) {
      const { definition } = success(test.query(name));
      expect(definition.viewerDependent).toBe(true);
      expect(definition.parameters.map(({ source }) => source)).toContainEqual({
        variant: "Viewer",
      });
      expect(
        definition.nodes.some(({ operator }) => operator.variant === "Input"),
      ).toBe(false);
    }
    const { definition: today } = success(test.query("today"));
    expect(today.viewerDependent).toBe(false);
    expect(today.parameters.map(({ source }) => source)).toEqual([{
      variant: "CurrentDate",
    }]);
    expect(today.nodes.some(({ operator }) => operator.variant === "Input"))
      .toBe(false);
    for (const name of ["tallies", "ranked", "winner"]) {
      success(test.query(name));
    }
    test.roundTrip();
  });

  it("groups the Lunch Poll survey's tallies and left joins options in input order", async () => {
    const test = fixture(lunchPoll);
    test.reference("Profile");
    test.reference("Option");
    test.relation("votes");
    test.input("options", false);
    test.input("utcDay", true, { variant: "CurrentDate" });
    const { query, definition } = success(test.query("tallies"));
    const group = definition.nodes.find(({ operator }) =>
      operator.variant === "Group"
    )?.operator;
    const join = definition.nodes.find(({ operator }) =>
      operator.variant === "Join"
    )?.operator;
    if (group?.variant !== "Group" || join?.variant !== "Join") {
      throw new TypeError("Expected a group and join");
    }
    expect(join.kind.variant).toBe("Left");
    expect(definition.nodes[join.right.node].operator).toBe(group);
    const apply = definition.nodes.filter(({ operator }) =>
      operator.variant === "Apply" || operator.variant === "ApplyWithArguments"
    );
    expect(apply).toEqual([definition.nodes[group.from.node]]);
    const today = apply[0].operator;
    expect(today).toMatchObject({
      variant: "ApplyWithArguments",
      sources: [{
        node: definition.nodes.findIndex(({ operator }) =>
          operator.variant === "Scan" && operator.relation === 2
        ),
      }],
    });
    const options = [{ relation: 1, id: 1 }, { relation: 1, id: 2 }, {
      relation: 1,
      id: 3,
    }];
    const voter = { relation: 0, id: 1 };
    const votes = [
      { option: options[1], voter, mark: { color: "red", day: 10, at: 5 } },
      { option: options[0], voter, mark: { color: "green", day: 9, at: 6 } },
      { option: options[1], voter, mark: { color: "yellow", day: 10, at: 7 } },
      { option: options[0], voter, mark: { color: "green", day: 10, at: 8 } },
      { option: options[1], voter, mark: { color: "green", day: 10, at: 9 } },
    ];
    const declaration = (name: string) => {
      const node = test.names.get(name);
      if (!node || !ts.isVariableDeclaration(node)) throw new TypeError(name);
      return node.getText();
    };
    const plain = evaluatePlainSource(
      [options, votes, 10],
      `
      (options, votes, utcDay) => {
        const ${declaration("today")};
        const ${declaration("tallies")};
        return tallies;
      }
    `,
    ) as {
      option: typeof options[number];
      marks: typeof votes;
      red: number;
      yellow: number;
      green: number;
    }[];
    const color = test.types.find((type) =>
      type.variant === "Enum" &&
      [...type.cases.values()].includes("yellow")
    );
    if (color?.variant !== "Enum") throw new TypeError("Expected color enum");
    const encodeVote = ({ mark, ...fields }: typeof votes[number]) =>
      test.record({
        ...fields,
        mark: test.record({
          ...mark,
          color: [...color.cases].find(([, value]) => value === mark.color)![0],
        }),
      });
    const rows = votes.map((vote, i) => ({
      relation: 2,
      id: votes.length - i,
      order: i,
      fields: encodeVote(vote),
    }));
    const [actual] = await test.execute([{
      query,
      rows,
      inputs: { 0: options },
      bound: { 0: 10 },
    }]);
    expect(plain.map(({ red, yellow, green }) => [red, yellow, green])).toEqual(
      [
        [0, 0, 1],
        [1, 1, 1],
        [0, 0, 0],
      ],
    );
    expect(actual).toEqual({
      value: plain.map(({ marks, ...fields }) =>
        test.record({ ...fields, marks: marks.map(encodeVote) })
      ),
    });
  });

  it("verifies optional input paths and availability checks inside row callbacks", async () => {
    const test = fixture(`
      import {isPending, isUnavailable, isReady, type Available} from "${packageName}";
      declare const input: { detail?: Available<string> };
      declare const rows: { detail: Available<string> }[];
      const pending = isPending(input.detail);
      const states = rows.map(row => ({
        pending: isPending(row.detail),
        unavailable: isUnavailable(row.detail),
        ready: isReady(row.detail),
      }));
    `);
    test.input("input");
    test.input("rows", false);
    const pending = success(test.query("pending"));
    const states = success(test.query("states"));
    expect(pending.definition.guards[0].path).toEqual(
      Object.keys(test.record({ detail: 0 })).map(Number),
    );
    expect(states.definition.nodes.map(({ operator }) => operator.variant))
      .toEqual(["Input", "Map"]);
    const [absent, present, withheld, records] = await test.execute([
      { query: pending.query, bound: { 0: {} } },
      { query: pending.query, bound: { 0: test.record({ detail: "ready" }) } },
      {
        query: pending.query,
        bound: { 0: test.record({ detail: { reason: "pending" } }) },
      },
      {
        query: states.query,
        inputs: {
          1: [
            test.record({ detail: { reason: "pending" } }),
            test.record({ detail: { reason: "refused" } }),
            test.record({ detail: "ready" }),
          ],
        },
      },
    ]);
    expect(absent).toEqual({ value: [false] });
    expect(present).toEqual({ value: [false] });
    expect(withheld).toEqual({ value: [true] });
    expect(records).toEqual({
      value: [
        test.record({ pending: true, unavailable: true, ready: false }),
        test.record({ pending: false, unavailable: true, ready: false }),
        test.record({ pending: false, unavailable: false, ready: true }),
      ],
    });
  });

  it("preserves a checked bigint reduce fault even when the final sum fits", async () => {
    const test = fixture(`
      declare const rows: { amount: bigint }[];
      const sum = rows.reduce((sum, row) => sum + row.amount, 0n);
    `);
    test.relation("rows");
    const { query, definition } = success(test.query("sum"));
    expect(definition.nodes.map(({ operator }) => operator.variant)).toEqual([
      "Scan",
      "Apply",
    ]);
    const values = [9223372036854775807n, 1n, -1n];
    const rows = (values: bigint[]) =>
      values.map((amount, i) => ({
        relation: 0,
        id: i + 1,
        fields: test.record({ amount: amount.toString() }),
      }));
    const plain = (values: bigint[]) =>
      evaluatePlainSource(
        [values.map((amount) => ({ amount }))],
        "(rows) => rows.reduce((sum, row) => sum + row.amount, 0n)",
      );
    const fitting = [values[0], values[2], values[1]];
    expect(() => plain(values)).toThrow(new RangeError("IntegerOverflow"));
    expect(
      await test.execute([{ query, rows: rows(values) }, {
        query,
        rows: rows(fitting),
      }]),
    )
      .toEqual([{ fault: "IntegerOverflow" }, {
        value: [String(plain(fitting))],
      }]);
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
    expect(query.arguments.size).toBe(0);
    expect(query.definition.parameters[0].source).toEqual({
      variant: "Input",
      input: 0,
    });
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
