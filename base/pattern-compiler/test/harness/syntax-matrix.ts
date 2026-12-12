/** Authored TypeScript and JSX syntax cases, keyed by the syntax they exercise. */

import ts from "typescript";

import {
  admitted,
  expression,
  type FixtureCase,
  rejected,
  rejectedByLowering,
} from "./fixtures.ts";

/** One fixture can cover multiple nodes that occur together in authored source. */
export interface SyntaxCase {
  readonly kinds: readonly string[];
  readonly test: FixtureCase;
}

const syntax = (names: string, test: FixtureCase): SyntaxCase => ({
  kinds: names.split(" "),
  test,
});

const moduleOptions = {
  modules: {
    "/helper.ts":
      "export interface Value { n: number } export const value: Value = { n: 2 }; export default value;",
  },
};

const classDeclaration =
  "class Box extends Parent { ; #n = 1; static {} constructor() { super(); } }";
const decoratedClass = "@mark class Box {}";

/** Each authored node appears in a fixture with a behavior or diagnostic. */
export const syntaxMatrix: readonly SyntaxCase[] = [
  syntax(
    "SourceFile FunctionDeclaration Parameter Block ReturnStatement Identifier",
    admitted("export function probe(x = 4) { return x; }", 4),
  ),
  syntax(
    "NumericLiteral BigIntLiteral StringLiteral FalseKeyword TrueKeyword",
    expression('[1 + 0.5, 2n, "x", false, true]', [1.5, 2n, "x", false, true]),
  ),
  syntax("RegularExpressionLiteral", expression('/a+/u.test("baa")', true)),
  syntax("NoSubstitutionTemplateLiteral", expression("`literal`", "literal")),
  syntax(
    "TemplateExpression TemplateSpan TemplateHead TemplateMiddle TemplateTail",
    expression("`a${1}b${2}c`", "a1b2c"),
  ),
  syntax(
    "NullKeyword LiteralType UnionType ConditionalExpression",
    admitted(
      "export function probe() { const value: number | null = null; return value === null ? 9 : 0; }",
      9,
    ),
  ),
  syntax(
    "VariableStatement VariableDeclarationList VariableDeclaration ObjectLiteralExpression PropertyAssignment ShorthandPropertyAssignment SpreadAssignment ComputedPropertyName PropertyAccessExpression",
    expression('({ n, ...{ ["m"]: 7 }, zero: 0 }).m', 7, "const n = 2;"),
  ),
  syntax(
    "ArrayLiteralExpression ElementAccessExpression SpreadElement ParenthesizedExpression",
    expression("([1, ...[2, 3]][1])", 2),
  ),
  syntax(
    "ObjectBindingPattern ArrayBindingPattern BindingElement",
    expression(
      "n + first + rest.length",
      5,
      "const { n } = { n: 2 }; const [first, ...rest] = [1, 3, 4];",
    ),
  ),
  syntax(
    "ArrowFunction FunctionExpression CallExpression",
    expression("[1, 2].map(function (n) { return n * 2; }).map((n) => n + 1)", [
      3,
      5,
    ]),
  ),
  syntax(
    "PrefixUnaryExpression PostfixUnaryExpression BinaryExpression ExpressionStatement",
    expression("[n, n++, n]", [2, 2, 3], "let n = 1; ++n; n *= 1;"),
  ),
  syntax(
    "QuestionDotToken",
    admitted(
      `function read(row: { value: number } | undefined) { return row?.value; }
      export function probe() { return [read({ value: 0 }), read(undefined)]; }`,
      [0, undefined],
    ),
  ),
  syntax(
    "QuestionQuestionToken",
    admitted(
      `function fallback(): never { throw new Error("unreachable"); }
      function keep(value: number | null) { return value ?? fallback(); }
      function replace(value: number | null) { return value ?? 7; }
      export function probe() { return [keep(0), replace(null)]; }`,
      [0, 7],
    ),
  ),
  syntax(
    "AmpersandAmpersandToken",
    admitted(
      `function fallback(): never { throw new Error("unreachable"); }
      function skip(value: boolean) { return value && fallback(); }
      function take(value: boolean) { return value && 7; }
      export function probe() { return [skip(false), take(true)]; }`,
      [false, 7],
    ),
  ),
  syntax(
    "BarBarToken",
    admitted(
      `function fallback(): never { throw new Error("unreachable"); }
      function skip(value: boolean) { return value || fallback(); }
      function take(value: number) { return value || 7; }
      export function probe() { return [skip(true), take(0)]; }`,
      [true, 7],
    ),
  ),
  syntax(
    "QuestionQuestionEqualsToken",
    admitted(
      `function assign(input: number | undefined) {
        let value = input;
        value ??= 7;
        return value;
      }
      export function probe() { return [assign(0), assign(undefined)]; }`,
      [0, 7],
    ),
  ),
  syntax(
    "AmpersandAmpersandEqualsToken",
    admitted(
      `function assign(input: boolean) {
        let value: boolean | number = input;
        value &&= 7;
        return value;
      }
      export function probe() { return [assign(false), assign(true)]; }`,
      [false, 7],
    ),
  ),
  syntax(
    "BarBarEqualsToken",
    admitted(
      `function assign(input: number) {
        let value = input;
        value ||= 7;
        return value;
      }
      export function probe() { return [assign(2), assign(0)]; }`,
      [2, 7],
    ),
  ),
  syntax(
    "TypeOfExpression VoidExpression",
    expression("[typeof 1, void 1]", ["number", undefined]),
  ),
  syntax(
    "IfStatement EmptyStatement",
    admitted(
      "function pick(n: number) { ; if (n < 2) return 8; return 3; } export function probe() { return [pick(1), pick(2)]; }",
      [8, 3],
    ),
  ),
  syntax(
    "DoStatement WhileStatement ForStatement ContinueStatement BreakStatement ForOfStatement",
    admitted(
      `export function probe() {
      let n = 0;
      do { n++; } while (n < 2);
      while (n < 3) n++;
      for (let i = 0; i < 4; i++) { if (i === 0) continue; if (i === 2) break; n += i; }
      for (const value of [1, 2]) n += value;
      return n;
    }`,
      7,
    ),
  ),
  syntax(
    "SwitchStatement CaseBlock CaseClause DefaultClause",
    admitted(
      `type Choice = { kind: "add"; n: number } | { kind: "clear" };
      function choose(choice: Choice): number {
        switch (choice.kind) {
          case "add": return choice.n;
          case "clear": return 0;
          default: { const exhaustive: never = choice; return exhaustive; }
        }
      }
      export function probe() { return [choose({ kind: "add", n: 3 }), choose({ kind: "clear" })]; }`,
      [3, 0],
    ),
  ),
  syntax(
    "ThrowStatement NewExpression",
    admitted(`export function probe() { throw new Error("refusal"); }`, {
      refused: "refusal",
    }, {
      probes: [{
        name: "refusal",
        observe: ({ probe }) => {
          if (typeof probe !== "function") {
            throw new Error("Missing refusal probe");
          }
          try {
            probe();
          } catch (error) {
            if (error instanceof Error) return { refused: error.message };
            throw error;
          }
          throw new Error("Expected the authored function to refuse");
        },
      }],
    }),
  ),
  syntax(
    "InterfaceDeclaration HeritageClause ExpressionWithTypeArguments PropertySignature TypeAliasDeclaration TypeReference TypeParameter TypeLiteral IntersectionType ParenthesizedType",
    admitted(
      `interface Base { value: number }
      interface Named extends Base { name: string }
      type Pair<T> = ({ payload: T } & { active: boolean });
      export function probe() { const result: Pair<Named> = { payload: { value: 7, name: "set" }, active: true }; return result; }`,
      { payload: { value: 7, name: "set" }, active: true },
    ),
  ),
  syntax(
    "ArrayType TupleType OptionalType RestType NamedTupleMember TypeOperator",
    admitted(
      `type WithRest = readonly [head: number, ...tail: number[]];
      type WithOptional = [number?, ...number[]];
      export function probe() { const a: WithRest = [2, 7]; const b: WithOptional = []; return a[1] + b.length; }`,
      7,
    ),
  ),
  syntax(
    "ConditionalType InferType TypeQuery IndexedAccessType MappedType",
    admitted(
      `const initial = { rows: [4] };
      type ElementOf<T> = T extends (infer Item)[] ? Item : never;
      type Fields = { [K in keyof typeof initial]: ElementOf<(typeof initial)[K]> };
      export function probe() { const fields: Fields = { rows: initial.rows[0] }; return fields.rows; }`,
      4,
    ),
  ),
  syntax(
    "TemplateLiteralType TemplateLiteralTypeSpan AsExpression SatisfiesExpression",
    admitted(
      'type Key = `row-${number}`; export function probe() { const key = "row-3" as const; return key satisfies Key; }',
      "row-3",
    ),
  ),
  syntax(
    "TypeAssertionExpression",
    admitted("export function probe() { return <number>4; }", 4, {
      file: "/fixture.ts",
    }),
  ),
  syntax(
    "FunctionType CallSignature TypePredicate",
    admitted(
      `interface Predicate { (x: string | number): boolean }
      function text(x: string | number): x is string { return typeof x === "string"; }
      const pred: Predicate = text;
      export function probe() { const map: (x: number) => number = (x) => x * 2; return pred("x") ? map(3) : 0; }`,
      6,
    ),
  ),
  syntax(
    "IndexSignature",
    admitted(
      "interface Flags { [key: string]: boolean } export function probe() { const flags: Flags = { on: true }; return flags.on; }",
      true,
    ),
  ),
  syntax(
    "MethodSignature MethodDeclaration",
    rejected(
      "interface Reading { read(): number } export function probe() { const source: Reading = { read() { return 8; } }; return source.read(); }",
      "LANG-70",
      "source.read",
    ),
  ),
  syntax(
    "ImportDeclaration ImportClause NamespaceImport NamedImports ImportSpecifier QualifiedName ImportType",
    admitted(
      `import original, { value as other } from "./helper.ts";
      import * as helpers from "./helper.ts";
      export function probe() { const value: helpers.Value = original; const third: import("./helper.ts").Value = helpers.value; return value.n + other.n + third.n; }`,
      6,
      moduleOptions,
    ),
  ),
  syntax(
    "ExportAssignment ExportDeclaration NamedExports NamespaceExport ExportSpecifier",
    admitted(
      `export { value as renamed } from "./helper.ts"; export * as helpers from "./helper.ts";
      export default 7; export function probe() { return 3; }`,
      [3, 7, { n: 2 }, { n: 2 }],
      {
        ...moduleOptions,
        probes: [{
          name: "exports",
          observe: (exports) => [
            typeof exports.probe === "function" ? exports.probe() : undefined,
            exports.default,
            exports.renamed,
            Object.getOwnPropertyDescriptor(exports.helpers as object, "value")
              ?.value,
          ],
        }],
      },
    ),
  ),
  syntax(
    "JsxElement JsxOpeningElement JsxClosingElement JsxSelfClosingElement JsxFragment JsxOpeningFragment JsxClosingFragment JsxAttribute JsxAttributes JsxExpression JsxText JsxSpreadAttribute",
    admitted(
      'export function probe() { const props = { title: "tip" }; return <><div>Hello {3}</div><button {...props} disabled /></>; }',
      {
        tag: "fragment",
        props: {
          children: [
            { tag: "div", props: { children: ["Hello ", 3] } },
            { tag: "button", props: { title: "tip", disabled: true } },
          ],
        },
      },
    ),
  ),
  syntax(
    "Decorator",
    rejected(
      `function mark(_: unknown) {} ${decoratedClass}`,
      "LANG-35",
      decoratedClass,
    ),
  ),
  syntax(
    "ClassDeclaration ClassStaticBlockDeclaration Constructor HeritageClause SemicolonClassElement PrivateIdentifier SuperKeyword",
    rejected(
      `class Parent {} ${classDeclaration}`,
      "LANG-35",
      classDeclaration,
    ),
  ),
  syntax(
    "ClassExpression PropertyDeclaration ThisKeyword",
    rejected(
      "const Box = class { value = 1; read() { return this.value; } };",
      "LANG-35",
      "class { value = 1; read() { return this.value; } }",
    ),
  ),
  syntax(
    "ConstructorType ConstructSignature",
    admitted(
      `
      type Build = new () => { answer: number };
      interface Factory { new (): { answer: number } }
      export function probe() {
        const result: InstanceType<Build> & InstanceType<Factory> = { answer: 7 };
        return result.answer;
      }
    `,
      7,
    ),
  ),
  syntax(
    "ThisType",
    rejected(
      "class Box { self(): this { return this; } }",
      "LANG-35",
      "class Box { self(): this { return this; } }",
    ),
  ),
  syntax(
    "GetAccessor",
    rejected(
      "const box = { get value() { return 1; } };",
      "LANG-35",
      "get value() { return 1; }",
    ),
  ),
  syntax(
    "SetAccessor",
    rejected(
      "const box = { set value(n: number) {} };",
      "LANG-35",
      "set value(n: number) {}",
    ),
  ),
  syntax(
    "AwaitExpression AwaitKeyword AsyncKeyword",
    rejected(
      "async function read() { for await (const n of [4]) return await n; }",
      "LANG-41",
      "await n",
    ),
  ),
  syntax(
    "YieldExpression",
    rejected("function* read() { yield 4; }", "LANG-35", "yield 4"),
  ),
  syntax(
    "DeleteExpression",
    rejected(
      "function remove(row: { value?: number }) { delete row.value; }",
      "LANG-17",
      "delete row.value",
    ),
  ),
  syntax(
    "AnyKeyword",
    rejected("function read(value: any) { return 4; }", "LANG-69", "any"),
  ),
  syntax(
    "NonNullExpression",
    rejected(
      "function read(value?: number) { return value!; }",
      "LANG-69",
      "value!",
    ),
  ),
  syntax(
    "OmittedExpression",
    rejected("function read() { return [, 2]; }", "LANG-9", "", {}, {
      offset: 26,
    }),
  ),
  syntax(
    "MetaProperty",
    rejected("export const url = import.meta.url;", "LANG-35", "import.meta"),
  ),
  syntax(
    "ForInStatement",
    rejected(
      "function read() { const row = { a: 1 }; for (const key in row) {} }",
      "LANG-35",
      "for (const key in row) {}",
    ),
  ),
  syntax(
    "WithStatement",
    rejected(
      "function read() { with ({ value: 3 }) {} }",
      "LANG-35",
      "with ({ value: 3 }) {}",
    ),
  ),
  syntax(
    "LabeledStatement",
    rejected(
      "function read() { outer: for (;;) { break outer; } }",
      "LANG-35",
      "outer: for (;;) { break outer; }",
    ),
  ),
  syntax(
    "TryStatement CatchClause",
    rejected(
      "function read() { try { return 1; } catch { return 2; } finally {} }",
      "LANG-40",
      "try { return 1; } catch { return 2; } finally {}",
    ),
  ),
  syntax(
    "DebuggerStatement",
    rejected("function read() { debugger; }", "LANG-35", "debugger;"),
  ),
  syntax(
    "EnumDeclaration EnumMember",
    rejected("enum Size { Small }", "LANG-35", "enum Size { Small }"),
  ),
  syntax(
    "ModuleDeclaration ModuleBlock",
    rejected(
      "namespace Box { export const size = 5; }",
      "LANG-35",
      "namespace Box { export const size = 5; }",
    ),
  ),
  syntax(
    "ImportEqualsDeclaration ExternalModuleReference",
    rejected(
      'import helper = require("./helper.ts");',
      "LANG-35",
      'import helper = require("./helper.ts");',
      moduleOptions,
    ),
  ),
  syntax(
    "NamespaceExportDeclaration",
    rejected(
      "export as namespace Box; export const size = 5;",
      "TS1315",
      "export as namespace Box;",
    ),
  ),
  syntax(
    "ImportAttributes ImportAttribute",
    rejectedByLowering(
      'import { value } from "./helper.ts" with { type: "json" }; export function probe() { return value.n; }',
      "ImportAttributes",
      'with { type: "json" }',
      moduleOptions,
    ),
  ),
  syntax(
    "JsxNamespacedName",
    rejected("export const view = <unknown:tag />;", "TS2786", "unknown:tag"),
  ),
  syntax(
    "TaggedTemplateExpression",
    rejectedByLowering(
      "function tag(parts: TemplateStringsArray) { return parts[0]; } export function probe() { return tag`x`; }",
      "TaggedTemplateExpression",
      "tag`x`",
    ),
  ),
  syntax(
    "NumberKeyword BigIntKeyword BooleanKeyword StringKeyword UndefinedKeyword VoidKeyword UnknownKeyword ObjectKeyword NeverKeyword",
    admitted(
      `
      function opaque(value: unknown): boolean { return value === undefined; }
      function remember<T extends object>(payload: T): T { return payload; }
      function touch(): void {}
      function impossible(): never { throw new Error("unreachable"); }
      export function probe() {
        touch();
        const n: number = 3;
        const big: bigint = 4n;
        const text: string = "typed";
        const missing: undefined = undefined;
        return remember({ n, big, text, missing: opaque(missing) });
      }
    `,
      { n: 3, big: 4n, text: "typed", missing: true },
    ),
  ),
  syntax(
    "ReadonlyKeyword SymbolKeyword UniqueKeyword",
    admitted(
      `
      import { UI } from "@commonfabric/pattern-language";
      interface Entry { readonly title: string }
      type Key = symbol;
      type Member = { readonly key: unique symbol };
      export function probe() { const row: Entry = { title: "entry" }; const key: Key = UI; return row.title; }
    `,
      "entry",
    ),
  ),
  syntax(
    "AssertsKeyword",
    admitted(
      `function prove(value: number | undefined): asserts value is number {
      if (value === undefined) throw new Error("missing");
    }
    export function probe() { const value: number | undefined = 3; prove(value); return value + 1; }`,
      4,
    ),
  ),
  syntax(
    "IntrinsicKeyword",
    rejected("type Custom = intrinsic;", "TS2795", "intrinsic"),
  ),
  syntax(
    "ExportKeyword DefaultKeyword",
    admitted("export default function probe() { return 3; }", 3, {
      probes: [{
        name: "defaulted function",
        observe: ({ default: fn }) => {
          if (typeof fn !== "function") {
            throw new Error("Missing default function");
          }
          return fn();
        },
      }],
    }),
  ),
  syntax(
    "DeclareKeyword",
    rejected(
      "declare function missing(): number; export function probe() { return missing(); }",
      "LANG-70",
      "missing",
      {},
      { offset: 69 },
    ),
  ),
  syntax(
    "ImportKeyword",
    rejected(
      'function probe() { return import("./helper.ts"); }',
      "LANG-70",
      "import",
      moduleOptions,
    ),
  ),
];

const nonAuthored = new Map<string, string>([
  ["SyntheticExpression", "checker synthesis"],
  [
    "ImportTypeAssertionContainer",
    "legacy factory syntax; parsed source uses ImportAttributes",
  ],
  ["MissingDeclaration", "parser recovery after an invalid declaration"],
  ["JsxTextAllWhiteSpaces", "scanner token represented by JsxText in the AST"],
  ["Bundle", "emitter output"],
  ["SyntaxList", "parser child-list wrapper"],
  ["NotEmittedStatement", "emitter output"],
  ["NotEmittedTypeElement", "emitter output"],
  ["PartiallyEmittedExpression", "emitter output"],
  ["CommaListExpression", "emitter output; source uses BinaryExpression"],
  ["SyntheticReferenceExpression", "emitter output"],
]);

/** The relevant enum values, with aliases collapsed to their authored names. */
export function authoredSyntaxKinds(): ReadonlySet<string> {
  const seen = new Set<number>();
  const kinds = new Set<string>();
  for (const [name, value] of Object.entries(ts.SyntaxKind)) {
    if (
      typeof value !== "number" || /^(First|Last|Count)/u.test(name) ||
      seen.has(value)
    ) continue;
    seen.add(value);
    const isNode = value >= ts.SyntaxKind.FirstNode;
    const isJsDoc = value >= ts.SyntaxKind.FirstJSDocNode &&
      value <= ts.SyntaxKind.LastJSDocNode;
    const isAuthoredToken = (value >= ts.SyntaxKind.FirstLiteralToken &&
      value <= ts.SyntaxKind.LastTemplateToken) ||
      [
        "Identifier",
        "QuestionDotToken",
        "QuestionQuestionToken",
        "AmpersandAmpersandToken",
        "BarBarToken",
        "QuestionQuestionEqualsToken",
        "AmpersandAmpersandEqualsToken",
        "BarBarEqualsToken",
        "PrivateIdentifier",
        "AnyKeyword",
        "AwaitKeyword",
        "AsyncKeyword",
        "FalseKeyword",
        "NullKeyword",
        "SuperKeyword",
        "ThisKeyword",
        "TrueKeyword",
        "NumberKeyword",
        "BigIntKeyword",
        "BooleanKeyword",
        "StringKeyword",
        "UndefinedKeyword",
        "VoidKeyword",
        "UnknownKeyword",
        "ObjectKeyword",
        "NeverKeyword",
        "ReadonlyKeyword",
        "SymbolKeyword",
        "UniqueKeyword",
        "AssertsKeyword",
        "IntrinsicKeyword",
        "ExportKeyword",
        "DefaultKeyword",
        "DeclareKeyword",
        "ImportKeyword",
      ].includes(name);
    if ((isNode && !isJsDoc || isAuthoredToken) && !nonAuthored.has(name)) {
      kinds.add(name);
    }
  }
  return kinds;
}
