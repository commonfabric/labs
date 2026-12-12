import { expect } from "@std/expect";
import ts from "typescript";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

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
import cfc from "../../static/assets/types/cfc.ts" with { type: "text" };
// @ts-types="./fixtures/source-text.d.ts"
import api from "../../static/assets/types/commonfabric.d.ts" with {
  type: "text",
};
// @ts-types="./fixtures/source-text.d.ts"
import dom from "../../static/assets/types/dom.d.ts" with { type: "text" };
// @ts-types="./fixtures/source-text.d.ts"
import es from "../../static/assets/types/es2023.d.ts" with { type: "text" };
import { resolveValue, symbolAt, Symbols, walk } from "../src/check/symbols.ts";
import {
  lowerView,
  type ViewLowerContext,
  type ViewScope,
} from "../src/lower/views/mod.ts";
import {
  type Binding,
  type Constant,
  type ContractField,
  decodeExecutablePlan,
  type EffectSummary,
  encodeExecutablePlan,
  type EventArgument,
  type EventBinding,
  type ExecutablePlan,
  type FieldType,
  type Function,
  type HandlerDef,
  type InputDef,
  type MinimumInterface,
  type QueryDef,
  type RelationDef,
  type SubPlanUse,
  type TemplateDef,
  type TemplateNode,
  type TypeDef,
  type ViewDef,
} from "../src/plan/mod.ts";

const jsxDeclarations = `
  declare namespace JSX {
    type Binding = (event: never) => void;
    type Content = { children?: import("@commonfabric/api").RenderNode };
    type TextControl = {
      value?: string;
      "$value"?: object;
      placeholder?: string;
      "aria-label"?: string;
      "aria-hidden"?: boolean;
      tabIndex?: -1 | 0 | 1;
      "oncf-input"?: Binding;
      "oncf-submit"?: Binding;
    };
    interface IntrinsicElements extends Record<
      "article" | "aside" | "blockquote" | "div" | "h1" | "h2" | "h3" |
      "li" | "nav" | "ol" | "p" | "section" | "span" | "ul", Content
    > {
      button: Content & {
        type?: "button" | "submit" | "reset";
        "aria-pressed"?: boolean;
        disabled?: boolean;
        onClick?: Binding;
      };
      form: Content;
      textarea: TextControl;
      img: { alt: string; src: string };
      "cf-vstack": Content;
      "cf-input": TextControl;
      "cf-textarea": TextControl;
      "cf-drag-source": Content & { type: string; $cell: object; disabled?: boolean };
      "cf-drop-zone": Content & { accept: string; "oncf-drop"?: Binding };
    }
  }
`;

/** Loads the survey's real authoring types without filesystem permissions. */
function sourceProgram(source: string, fileName: string): ts.Program {
  const files = new Map(Object.entries({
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
    "/jsx.d.ts": jsxDeclarations,
    [fileName]: source,
  }));
  const host: ts.CompilerHost = {
    fileExists: (name) => files.has(name),
    readFile: (name) => files.get(name),
    getSourceFile(name, options) {
      const text = files.get(name);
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
  return ts.createProgram([fileName, "/jsx.d.ts"], {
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
    paths: {
      "@commonfabric/pattern-language": ["/mod.ts"],
      "@commonfabric/pattern-language/jsx-runtime": ["/jsx-runtime.ts"],
      "@commonfabric/api": ["/api.d.ts"],
      "@commonfabric/api/cfc-authoring": ["/cfc.ts"],
      commonfabric: ["/api.d.ts"],
    },
  }, host);
}

/** Locates each authored view assignment, including helper and early returns. */
function viewsOf(file: ts.SourceFile): ts.Expression[] {
  const views: ts.Expression[] = [];
  walk(file, (node) => {
    if (ts.isPropertyAssignment(node) && node.name.getText() === "[UI]") {
      views.push(node.initializer);
    }
  });
  return views;
}

const unit = 3;
const int = 4;
const emptyRow = 5;
const rowRef = 6;
const types: readonly TypeDef[] = [
  { variant: "String" },
  { variant: "Bool" },
  { variant: "Number" },
  { variant: "Unit" },
  { variant: "Int" },
  { variant: "Row", fields: new Map() },
  { variant: "Reference", kind: { variant: "RowRef", rowType: emptyRow } },
];
const literalTypes = { string: 0, bool: 1, number: 2 };
const header: ExecutablePlan["header"] = {
  formatVersion: 1,
  languageVersion: 1,
  executionProfile: sha256(
    new TextEncoder().encode("commonfabric.compiled-row.bootstrap.v1"),
  ),
  lineage: new Uint8Array(32),
};

const noEffects: EffectSummary = {
  reads: {
    relations: new Set(),
    fields: new Set(),
    throughParameters: new Map(),
    queries: new Set(),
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
};

/** Defines an empty plan whose tables can be populated by a fixture. */
function emptyPlan(): ExecutablePlan {
  return {
    header,
    types,
    constants: [],
    queries: new Map(),
    views: new Map(),
    templates: new Map(),
    subPlans: new Map(),
    relations: new Map(),
    inputs: new Map(),
    functions: [],
    handlers: new Map(),
    rules: new Map(),
    effects: new Map(),
    policies: new Map(),
    labels: new Map(),
    interface: {
      outputs: new Map(),
      queries: new Map(),
      verbs: new Map(),
      provides: new Map(),
      requires: new Map(),
      relationWork: new Map(),
      collectionReads: new Map(),
    },
  };
}

function gesture(
  target: EventBinding["target"],
  argumentRowType: number,
  args: ReadonlyMap<number, EventArgument>,
): EventBinding {
  return {
    target,
    argumentRowType,
    arguments: args,
    lookups: [],
    sessionReads: new Set(),
    prediction: { variant: "ConfirmedOnly" },
  };
}

/** Maps authored scalar and row-reference values to fixture plan types. */
function fixtureType(type: ts.Type): number {
  const types = type.isUnion()
    ? type.types.filter((part) => !(part.flags & ts.TypeFlags.Undefined))
    : [type];
  for (
    const [flags, ty] of [
      [ts.TypeFlags.BooleanLike, literalTypes.bool],
      [ts.TypeFlags.NumberLike, literalTypes.number],
      [ts.TypeFlags.BigIntLike, int],
      [ts.TypeFlags.StringLike, literalTypes.string],
    ] as const
  ) {
    if (
      types.length > 0 && types.every((part) =>
        (part.flags & flags) !== 0 ||
        (part.isIntersection() &&
          part.types.some((member) => (member.flags & flags) !== 0))
      )
    ) return ty;
  }
  return rowRef;
}

function field(ty: number): FieldType {
  return { ty, optional: false, requiresIntegrity: undefined };
}

/** Stands in for storage underlying one projected query row. */
function relation(
  rowType: number,
  fields: ReadonlyMap<number, FieldType>,
): RelationDef {
  return {
    rowType,
    kind: { variant: "Record" },
    scope: { variant: "PerSpace" },
    fields: new Map([...fields].map(([id, ty]) => [id, {
      ty,
      storage: { variant: "Column" },
      nestedPath: undefined,
      default: undefined,
      floor: undefined,
      writeCeiling: undefined,
    }])),
    ownerColumn: undefined,
    policies: {
      existence: undefined,
      declaredFloor: undefined,
      writeCeiling: undefined,
      authorship: undefined,
      representedPrincipal: undefined,
      authorizedWriters: undefined,
    },
    allowSkip: false,
    indexes: new Map(),
    source: { variant: "Stored" },
  };
}

/** Declares the input contract used by a child application. */
function contract(
  inputs: MinimumInterface["inputs"] = new Map(),
  queries: MinimumInterface["queries"] = new Map(),
): MinimumInterface {
  return {
    inputs,
    queries,
    outputs: new Map(),
    verbs: new Map(),
    allowSkip: false,
  };
}

/**
 * Finds arguments supplied by an inline call or by a component's typed detail.
 * Direct detail handlers use one argument column per detail field.
 */
function eventFields(checker: ts.TypeChecker, expr: ts.Expression) {
  const value = resolveValue(checker, expr);
  if (ts.isArrowFunction(value) && ts.isCallExpression(value.body)) {
    const [argument] = value.body.arguments;
    const parameter = value.parameters[0];
    if (argument && ts.isObjectLiteralExpression(argument)) {
      return argument.properties.flatMap((property) => {
        if (ts.isShorthandPropertyAssignment(property)) {
          return [{
            type: checker.getTypeAtLocation(property.name),
            name: undefined,
          }];
        }
        if (!ts.isPropertyAssignment(property)) return [];
        const input = property.initializer;
        const name = parameter && ts.isPropertyAccessExpression(input) &&
            ts.isPropertyAccessExpression(input.expression) &&
            input.expression.name.text === "detail" &&
            symbolAt(checker, input.expression.expression) ===
              symbolAt(checker, parameter.name)
          ? input.name.text
          : undefined;
        return [{ type: checker.getTypeAtLocation(input), name }];
      });
    }
  }
  const parameter = checker.getTypeAtLocation(expr).getCallSignatures()[0]
    ?.parameters[0];
  const detail = parameter &&
    checker.getTypeOfSymbolAtLocation(parameter, expr).getProperty("detail");
  return detail
    ? checker.getTypeOfSymbolAtLocation(detail, expr).getProperties().map((
      member,
    ) => ({
      name: member.name,
      type: checker.getTypeOfSymbolAtLocation(member, expr),
    }))
    : [];
}

/**
 * Stands in for the query and expression passes. It allocates real plan IDs
 * and records what was requested at each original AST site and scope.
 */
function fixture(source: string, fileName = "/fixture.tsx") {
  const program = sourceProgram(source, fileName);
  const checker = program.getTypeChecker();
  const symbols = new Symbols(program);
  const file = program.getSourceFile(fileName)!;
  const templates = new Map<number, TemplateDef>();
  const views = new Map<number, ViewDef>();
  const constants: Constant[] = [];
  const queries = new Map<number, QueryDef>();
  const rowTypes: TypeDef[] = [...types];
  const rows = new Map<number, Map<number, FieldType>>();
  const subPlans = new Map<number, SubPlanUse>();
  const functions: Function[] = [];
  const handlers = new Map<number, HandlerDef>();
  const inputs = new Map<number, InputDef>();
  const interfaces = new Map<number, MinimumInterface>();
  const imports: ExecutablePlan[] = [];
  const valueUses: { expr: string; scope: ViewScope; field: number }[] = [];
  const listUses: { expr: string; scope: ViewScope; callback: string }[] = [];
  const eventUses: {
    name: string;
    expr: string;
    scope: ViewScope;
    binding: EventBinding;
  }[] = [];
  const patternUses: { tag: string; props: string[]; scope: ViewScope }[] = [];

  const internConstant = (constant: Constant) => constants.push(constant) - 1;
  const key = { variant: "Input", from: 0 } as const;
  const internType = (type: TypeDef) => rowTypes.push(type) - 1;
  const project = (view: number, ty: number) => {
    const row = rows.get(view)!;
    const id = row.size;
    row.set(id, field(ty));
    return id;
  };
  const allocateView = () => {
    const view = queries.size;
    const fields = new Map<number, FieldType>();
    const rowType = internType({ variant: "Row", fields });
    rows.set(view, fields);
    queries.set(view, {
      parameters: [],
      nodes: [{ rowType, operator: { variant: "Scan", relation: view } }],
      output: { node: 0, rowType },
      viewerDependent: false,
      inputs: new Set([{ variant: "Relation", relation: view }]),
      identity: key,
      rowSetMode: { variant: "Strict" },
      evaluation: { variant: "Recompute" },
      guards: [],
    });
    return view;
  };

  const context: ViewLowerContext = {
    program,
    checker,
    symbols,
    literalTypes,
    internConstant,
    internTemplate(definition) {
      const id = templates.size;
      templates.set(id, definition);
      return id;
    },
    describeView(query) {
      const { inputs, output } = queries.get(query)!;
      return {
        query,
        rowType: output.rowType,
        demand: { variant: "Cold" },
        inputs,
        kept: undefined,
        label: { variant: "Dynamic" },
      };
    },
    bindValueExpr(expr, scope, use) {
      const type = checker.getNonNullableType(checker.getTypeAtLocation(expr));
      const constant = use.variant === "Constant"
        ? constants[use.constant]
        : undefined;
      const ty = constant?.variant === "Value"
        ? constant.ty
        : use.variant === "Selector" || type.flags & ts.TypeFlags.BooleanLike
        ? literalTypes.bool
        : type.flags & ts.TypeFlags.NumberLike
        ? literalTypes.number
        : literalTypes.string;
      const field = project(scope.view, ty);
      valueUses.push({ expr: expr.getText(), scope, field });
      return { field, ty };
    },
    bindListSource(expr, scope, callback) {
      listUses.push({
        expr: expr.getText(),
        scope,
        callback: callback.getText(),
      });
      const view = allocateView();
      return {
        query: view,
        view,
        key,
        window: {
          order: [{
            column: { variant: "RowIdentity" },
            direction: { variant: "Ascending" },
          }],
          anchor: { variant: "Start" },
          direction: { variant: "Ascending" },
          offset: undefined,
          count: {
            variant: "Constant",
            id: internConstant({
              variant: "Value",
              ty: literalTypes.number,
              value: { variant: "Number", value: 20 },
            }),
          },
        },
      };
    },
    bindEventHandler(name, expr, scope) {
      const type = checker.getTypeAtLocation(expr);
      if (type.getCallSignatures().length === 0 && !name.startsWith("$")) {
        return;
      }
      const fields = new Map<number, FieldType>();
      const args = new Map<number, EventArgument>();
      let target: EventBinding["target"];
      const argumentRowType = internType({ variant: "Row", fields });
      if (name.startsWith("$")) {
        const ty = name === "$checked"
          ? literalTypes.bool
          : literalTypes.string;
        fields.set(0, field(ty));
        args.set(0, { variant: "Payload", name: name.slice(1) });
        const input = inputs.size;
        inputs.set(input, {
          ty: internType({
            variant: "Reference",
            kind: { variant: "Writable", rowType: argumentRowType, field: 0 },
          }),
          kind: {
            variant: "Reference",
            reads: new Set(),
            writes: new Set([0]),
          },
          default: undefined,
          requiresIntegrity: undefined,
        });
        target = {
          variant: "FieldRef",
          reference: { variant: "Input", input },
        };
      } else {
        for (const { type, name } of eventFields(checker, expr)) {
          const ty = fixtureType(type);
          const id = fields.size;
          fields.set(id, field(ty));
          args.set(
            id,
            name === undefined
              ? { variant: "Column", field: project(scope.view, ty) }
              : ty === rowRef
              ? { variant: "Handle", name }
              : { variant: "Payload", name },
          );
        }
        const handler = handlers.size;
        const parameters = [argumentRowType];
        handlers.set(handler, {
          function: functions.length,
          argumentRowType,
          result: unit,
          state: new Map(),
          exportedVerb: undefined,
          effects: noEffects,
        });
        functions.push({
          signature: internType({
            variant: "Signature",
            parameters,
            result: unit,
          }),
          kind: { variant: "Handler" },
          locals: [],
          body: {
            parameters,
            result: undefined,
            instructions: [],
            exit: { variant: "Return", value: undefined },
          },
          effects: noEffects,
          calls: new Set(),
          resultLabel: { variant: "Dynamic" },
        });
        target = { variant: "Handler", handler };
      }
      const binding = gesture(target, argumentRowType, args);
      eventUses.push({ name, expr: expr.getText(), scope, binding });
      return binding;
    },
    bindSubPattern(tag, props, scope) {
      patternUses.push({
        tag: tag.getText(),
        props: props.map((prop) => prop.getText()),
        scope,
      });
      const type = checker.getTypeAtLocation(tag);
      if (!symbols.isType(type, "PatternRef")) return;
      const dynamic = ts.isPropertyAccessExpression(tag);
      const query = scope.item?.query;
      if (dynamic && query === undefined) return;
      const subPlan = subPlans.size;
      const interfaceId = interfaces.size;
      const bindings = new Map<number, Binding>();
      const childInputs = new Map<number, InputDef>();
      const childContract = new Map<number, ContractField>();
      for (const [id, prop] of props.entries()) {
        const initializer = prop.initializer;
        const expr = initializer && ts.isJsxExpression(initializer)
          ? initializer.expression
          : undefined;
        const ty = expr
          ? fixtureType(checker.getTypeAtLocation(expr))
          : initializer
          ? literalTypes.string
          : literalTypes.bool;
        const definition: InputDef = {
          ty,
          kind: ty === rowRef
            ? { variant: "Reference", reads: new Set(), writes: new Set() }
            : { variant: "Value" },
          default: undefined,
          requiresIntegrity: undefined,
        };
        childInputs.set(id, definition);
        childContract.set(id, {
          name: { current: prop.name.getText(), former: new Set() },
          ty: field(ty),
        });
        if (query === undefined) {
          const input = inputs.size;
          inputs.set(input, definition);
          bindings.set(id, { variant: "Input", input });
        } else {
          bindings.set(id, {
            variant: "Column",
            field: project(scope.view, ty),
          });
        }
      }
      const minimum = contract(childContract);
      interfaces.set(interfaceId, minimum);
      let target: SubPlanUse["target"];
      if (dynamic) {
        target = { variant: "Reference", interface: interfaceId };
      } else {
        const child = emptyPlan();
        const imported = {
          ...child,
          inputs: childInputs,
          interface: {
            ...child.interface,
            provides: new Map([[interfaceId, minimum]]),
          },
        };
        imports.push(imported);
        target = {
          variant: "Plan",
          hash: encodeExecutablePlan(imported).planHash,
        };
      }
      subPlans.set(subPlan, {
        site: new Uint8Array(32).fill(subPlan),
        target,
        mode: query === undefined
          ? { variant: "Once" }
          : { variant: "PerRow", query },
        bindings,
      });
      if (query !== undefined) {
        const owner = queries.get(query)!;
        const ownerRef = internType({
          variant: "Reference",
          kind: { variant: "RowRef", rowType: owner.output.rowType },
        });
        const instance = internType({
          variant: "Reference",
          kind: {
            variant: "PerRowRef",
            interface: interfaceId,
            owner: ownerRef,
          },
        });
        const from = owner.output;
        let operator: QueryDef["nodes"][number]["operator"];
        if (dynamic) {
          const pattern = project(
            query,
            internType({
              variant: "Reference",
              kind: { variant: "PatternRef", interface: interfaceId },
            }),
          );
          operator = { variant: "PerRowRef", from, pattern, subPlan };
        } else {
          operator = { variant: "PerRow", from, subPlan };
        }
        queries.set(queries.size, {
          ...owner,
          nodes: [...owner.nodes, { rowType: instance, operator }],
          output: { node: owner.nodes.length, rowType: instance },
          identity: { variant: "Untraced" },
        });
      }
      return {
        variant: dynamic
          ? "PerRowRef"
          : query === undefined
          ? "Once"
          : "PerRow",
        subPlan,
        bindings,
      };
    },
    bindMemberView(_expr, scope) {
      const interfaceId = interfaces.size;
      const view = 0;
      interfaces.set(
        interfaceId,
        contract(
          new Map(),
          new Map([[view, {
            name: { current: "view", former: new Set() },
            parameters: [],
            rowType: emptyRow,
          }]]),
        ),
      );
      const ty = internType({
        variant: "Reference",
        kind: { variant: "Instance", interface: interfaceId },
      });
      return {
        field: project(scope.view, ty),
        ty,
        interface: interfaceId,
        view,
      };
    },
  };

  const lower = (
    expr: ts.Expression,
    overrides: Partial<ViewLowerContext> = {},
  ) => {
    const result = lowerView(expr, allocateView(), {
      ...context,
      ...overrides,
    });
    if ("views" in result) {
      for (const [id, view] of result.views) views.set(id, view);
    }
    return result;
  };

  const skeleton = emptyPlan();
  const plan = (): ExecutablePlan => ({
    ...skeleton,
    types: rowTypes,
    constants,
    queries,
    views,
    templates,
    subPlans,
    relations: new Map([...rows].map(([id, fields]) => [
      id,
      relation(queries.get(id)!.output.rowType, fields),
    ])),
    inputs,
    functions,
    handlers,
    interface: { ...skeleton.interface, requires: interfaces },
  });

  return {
    file,
    lower,
    plan,
    imports,
    templates,
    context,
    valueUses,
    listUses,
    eventUses,
    patternUses,
  };
}

/** Lowers a fixture's single returned view. */
function lowerFixture(source: string) {
  const setup = fixture(source);
  const result = setup.lower(viewsOf(setup.file)[0]);
  expect(result.diagnostics).toEqual([]);
  if (!("template" in result)) throw new Error("Expected a template");
  const template = setup.templates.get(result.template)!;
  return { ...setup, ...result, root: template.root, holes: template.holes };
}

/** Reads a typed node in a template assertion. */
function variant<K extends TemplateNode["variant"]>(
  node: TemplateNode,
  kind: K,
): Extract<TemplateNode, { variant: K }> {
  expect(node.variant).toBe(kind);
  if (node.variant !== kind) throw new Error(`Expected a ${kind} node`);
  return node as Extract<TemplateNode, { variant: K }>;
}

describe("lower-views", () => {
  it("preserves fragments, JSX whitespace, and static attributes without holes", () => {
    const { root, holes, plan } = lowerFixture(`
      const output = { [UI]: <>
        <section className="panel" title="Rock &amp; roll">
          Hello &amp;
          goodbye <br /> again
        </section>
        <input disabled required={false} />
      </> };
    `);
    const [section, input] = variant(root, "Fragment").children;
    expect(variant(section, "Element").children).toEqual([
      { variant: "Text", value: "Hello & goodbye " },
      {
        variant: "Element",
        tag: "br",
        attributes: new Map(),
        events: new Map(),
        children: [],
      },
      { variant: "Text", value: " again" },
    ]);
    expect(variant(input, "Element").attributes).toEqual(
      new Map([
        ["disabled", { variant: "Constant", value: 2 }],
      ]),
    );
    expect(holes.size).toBe(0);
    expect(
      plan().constants.map((constant) =>
        constant.variant === "Value" && constant.value
      ),
    )
      .toEqual([
        { variant: "String", value: "panel" },
        { variant: "String", value: "Rock & roll" },
        { variant: "Bool", value: true },
      ]);
  });

  it("assigns text, URL, property, ARIA, class, and style sinks", () => {
    const { root, holes, valueUses } = lowerFixture(`
      declare const question: string, imageUrl: string, pressed: boolean,
        draft: string, disabled: boolean, classes: string, css: string;
      const output = { [UI]: <section class={classes} style={css}>
        {question}<img src={imageUrl} alt="" />
        <input value={draft} disabled={disabled} aria-pressed={pressed} />
      </section> };
    `);
    expect(variant(root, "Element").attributes).toEqual(
      new Map([
        ["class", { variant: "Hole", hole: 0 }],
        ["style", { variant: "Hole", hole: 1 }],
      ]),
    );
    expect([...holes.values()].map(({ sink }) => sink)).toEqual([
      { variant: "Attribute" },
      { variant: "Style" },
      { variant: "Text" },
      { variant: "Url" },
      { variant: "ComponentProperty", property: "value" },
      { variant: "ComponentProperty", property: "disabled" },
      { variant: "Attribute" },
    ]);
    expect(valueUses.map(({ expr }) => expr)).toEqual([
      "classes",
      "css",
      "question",
      "imageUrl",
      "draft",
      "disabled",
      "pressed",
    ]);
  });

  it("lowers nested && and ternary arms in their guarded row", () => {
    const { root, templates, valueUses, views } = lowerFixture(`
      declare const host: boolean, confirm: boolean, joined: boolean;
      const output = { [UI]: <div>
        {host && confirm && <p>Reset</p>}
        {joined ? <button>Claim</button> : <button>Join</button>}
      </div> };
    `);
    const [reset, join] = variant(root, "Element").children;
    const outer = variant(reset, "Region");
    const inactive = templates.get(outer.arms.get(0)!)!;
    expect(inactive.root).toEqual({ variant: "Fragment", children: [] });
    const inner = variant(templates.get(outer.arms.get(1)!)!.root, "Region");
    expect(inner.selector).toBe(0);
    expect(templates.get(inner.arms.get(1)!)?.root.variant).toBe("Element");
    expect([...variant(join, "Region").arms.keys()]).toEqual([0, 1]);
    expect(
      valueUses.map(({ expr, scope }) => [
        expr,
        scope.guards.map(({ when }) => when),
      ]),
    )
      .toEqual([["host", []], ["confirm", [true]], ["joined", []]]);
    expect(views.size).toBe(1);
    expect(
      [...templates.values()].every((template) =>
        template.view === inactive.view
      ),
    ).toBe(true);
  });

  it("keys nested maps by the collection and keeps destructured item scopes", () => {
    const { root, views, templates, listUses, valueUses } = lowerFixture(`
      declare const ranked: { option: string; colors: string[] }[];
      const output = { [UI]: <ol>{ranked.map(({ option, colors }) => {
        return <li>{option}{colors.map((color) => <b>{color} {option}</b>)}</li>;
      })}</ol> };
    `);
    const list = variant(variant(root, "Element").children[0], "List");
    const item = templates.get(list.item)!;
    const nested = variant(variant(item.root, "Element").children[1], "List");
    expect(list.key).toEqual({ variant: "Input", from: 0 });
    expect(nested.key).toEqual(list.key);
    expect(views.get(list.view)?.template).toBe(list.item);
    expect(views.get(nested.view)?.template).toBe(nested.item);
    expect(listUses.map(({ expr, scope }) => [expr, scope.view])).toEqual([
      ["ranked", 0],
      ["colors", list.view],
    ]);
    expect(valueUses.map(({ expr, scope }) => [expr, scope.view])).toEqual([
      ["option", list.view],
      ["color", nested.view],
      ["option", nested.view],
    ]);
    expect(
      valueUses[1].scope.item?.parent.item?.callback.parameters[0].name
        .getText(),
    )
      .toBe("{ option, colors }");
  });

  it("emits native and component events with the binder's arguments", () => {
    const { root, eventUses, holes } = lowerFixture(`
      declare const claimHere: () => void, castHere: (arg: object) => void,
        addHere: () => void, setOptionDraft: (s: object) => () => void;
      declare const option: object, color: string, state: object;
      const output = { [UI]: <form onSubmit={claimHere}>
        <button onClick={claimHere} onDoubleClick={claimHere} onFocus={claimHere}
          onBlur={claimHere} onChange={claimHere} onInput={claimHere}
          onKeyDown={() => castHere({ option, color })} onKeyUp={claimHere}
          onPointerDown={claimHere} onMouseDown={claimHere}
          onGotPointerCapture={claimHere} onLostPointerCapture={claimHere} />
        <cf-vstack><cf-input aria-label="Option" oncf-input={setOptionDraft(state)}
          oncf-submit={addHere} /></cf-vstack>
      </form> };
    `);
    const form = variant(root, "Element");
    expect([...form.events.keys()]).toEqual(["submit"]);
    const button = variant(form.children[0], "Element");
    expect([...button.events.keys()]).toEqual([
      "click",
      "dblclick",
      "focus",
      "blur",
      "change",
      "input",
      "keydown",
      "keyup",
      "pointerdown",
      "mousedown",
      "gotpointercapture",
      "lostpointercapture",
    ]);
    const control = variant(
      variant(form.children[1], "Component").children[0],
      "Component",
    );
    expect([...control.events.keys()]).toEqual(["cf-input", "cf-submit"]);
    expect(control.properties.get("aria-label")).toEqual({
      variant: "Hole",
      hole: 0,
    });
    expect(holes.get(0)?.sink).toEqual({ variant: "Attribute" });
    expect(
      eventUses.filter(({ expr }) => expr !== "claimHere")
        .map(({ name, expr }) => [name, expr]),
    ).toEqual([
      ["onKeyDown", "() => castHere({ option, color })"],
      ["oncf-input", "setOptionDraft(state)"],
      ["oncf-submit", "addHere"],
    ]);

    const keyDown = eventUses.find(({ name }) => name === "onKeyDown")!.binding;
    expect(button.events.get("keydown")).toEqual(keyDown);
    expect([...keyDown.arguments.values()]).toEqual([
      { variant: "Column", field: 0 },
      { variant: "Column", field: 1 },
    ]);
  });

  it("mounts the listener only in the enabled branch of a conditional event", () => {
    const { root, templates, eventUses } = lowerFixture(`
      declare const allowed: boolean, drop: () => void;
      const output = { [UI]: <cf-drop-zone accept="card"
        oncf-drop={allowed ? drop : undefined}><p>Drop</p></cf-drop-zone> };
    `);
    const region = variant(root, "Region");
    const off = variant(templates.get(region.arms.get(0)!)!.root, "Component");
    const on = variant(templates.get(region.arms.get(1)!)!.root, "Component");
    expect(off.events.size).toBe(0);
    expect(on.events.has("cf-drop")).toBe(true);
    expect(off.children).toEqual(on.children);
    expect(eventUses.map(({ expr, scope }) => [expr, scope.guards[0].when]))
      .toEqual([["drop", true]]);
  });

  it("mounts declared patterns once and pattern references per owning row", () => {
    const { root, templates, plan, patternUses, imports } = lowerFixture(`
      import type { PatternRef } from "@commonfabric/pattern-language";
      declare const Child: PatternRef<{ flavor: string }, object>;
      declare const rows: { kind: typeof Child; flavor: string }[];
      const output = { [UI]: <>
        <Child flavor="plain" />
        {rows.map((row) => <><Child flavor={row.flavor} /><row.kind flavor={row.flavor} /></>)}
      </> };
    `);
    const [child, list] = variant(root, "Fragment").children;
    const item = templates.get(variant(list, "List").item)!;
    const applications = [child, ...variant(item.root, "Fragment").children]
      .map((node) =>
        plan().subPlans.get(variant(node, "Application").subPlan)!
      );
    expect(
      applications.map(({ mode, target }) => [mode.variant, target.variant]),
    ).toEqual([
      ["Once", "Plan"],
      ["PerRow", "Plan"],
      ["PerRow", "Reference"],
    ]);
    expect(applications.map(({ bindings }) => [...bindings.values()])).toEqual([
      [{ variant: "Input", input: 0 }],
      [{ variant: "Column", field: 0 }],
      [{ variant: "Column", field: 1 }],
    ]);
    expect(imports.map(({ inputs }) => inputs.size)).toEqual([1, 1]);
    expect(
      [...plan().queries.values()].flatMap(({ nodes }) =>
        nodes.map(({ operator }) => operator.variant)
      ),
    ).toEqual(["Scan", "Scan", "Scan", "PerRow", "Scan", "PerRowRef"]);
    expect(patternUses.map(({ tag, props, scope }) => [tag, props, scope.view]))
      .toEqual([
        ["Child", ['flavor="plain"'], 0],
        ["Child", ["flavor={row.flavor}"], item.view],
        ["row.kind", ["flavor={row.flavor}"], item.view],
      ]);
  });

  it("mounts a member value through its declared interface", () => {
    const { root, holes, plan } = lowerFixture(`
      import type { InstanceRef } from "@commonfabric/pattern-language";
      declare const member: InstanceRef<{ title: string }>;
      const output = { [UI]: <article>{member}</article> };
    `);
    expect(variant(root, "Element").children).toEqual([
      { variant: "MemberView", member: 0, interface: 0, view: 0 },
    ]);
    expect(holes.get(0)?.field).toBe(0);
    expect(plan().types[holes.get(0)!.ty]).toEqual({
      variant: "Reference",
      kind: { variant: "Instance", interface: 0 },
    });
  });

  it("binds component properties and their writable field event", () => {
    const { root, holes, eventUses } = lowerFixture(`
      declare const draft: { set(value: string): void }, card: object;
      const output = { [UI]: <cf-drag-source type="card" $cell={card}>
        <cf-input $value={draft} />
      </cf-drag-source> };
    `);
    const drag = variant(root, "Component");
    const input = variant(drag.children[0], "Component");
    expect(drag.properties.get("cell")).toEqual({ variant: "Hole", hole: 0 });
    expect(input.properties.get("value")).toEqual({ variant: "Hole", hole: 1 });
    expect(holes.get(0)?.sink).toEqual({
      variant: "ComponentProperty",
      property: "cell",
    });
    expect(input.events.has("cf-input")).toBe(true);
    expect([...input.events.get("cf-input")!.arguments.values()]).toEqual([
      { variant: "Payload", name: "value" },
    ]);
    expect(eventUses.map(({ name, expr }) => [name, expr])).toEqual([[
      "$value",
      "draft",
    ]]);
  });

  it("keeps signed numbers static and projects HTML attributes through attribute sinks", () => {
    const { root, holes, plan } = lowerFixture(`
      const output = { [UI]: <>
        <cf-input tabIndex={-1} aria-label="Name" aria-hidden={false} data-mode="edit" role="searchbox" />
        <cf-input tabIndex={+1} />
        <cf-input tabIndex={-0} />
      </> };
    `);
    const controls = variant(root, "Fragment").children.map((node) =>
      variant(node, "Component")
    );
    const constants = plan().constants;
    expect(controls.map(({ properties }) => {
      const property = properties.get("tabIndex");
      const constant = property?.variant === "Constant" &&
        constants[property.value];
      return constant && constant.variant === "Value" && constant.value;
    })).toEqual([
      { variant: "Number", value: -1 },
      { variant: "Number", value: 1 },
      { variant: "Number", value: -0 },
    ]);
    for (
      const [index, name] of ["aria-label", "aria-hidden", "data-mode", "role"]
        .entries()
    ) {
      expect(controls[0].properties.get(name)).toEqual({
        variant: "Hole",
        hole: index,
      });
      expect(holes.get(index)?.sink).toEqual({ variant: "Attribute" });
    }
    expect(holes.get(1)?.ty).toBe(literalTypes.bool);
  });

  it("renders Boolean and undefined children as empty and preserves optional object guards", () => {
    const { root, templates, valueUses } = lowerFixture(`
      declare const ready: boolean, optional: boolean | undefined,
        missing: undefined, row: { title: string } | undefined;
      const output = { [UI]: <div>{ready}{optional}{missing}{row && <b>{row.title}</b>}</div> };
    `);
    const children = variant(root, "Element").children;
    expect(children.slice(0, 3)).toEqual(
      Array.from({ length: 3 }, () => ({ variant: "Fragment", children: [] })),
    );
    const region = variant(children[3], "Region");
    expect(templates.get(region.arms.get(0)!)!.root).toEqual(
      { variant: "Fragment", children: [] },
    );
    expect(valueUses.map(({ expr }) => expr)).toEqual(["row", "row.title"]);
  });

  it("recognizes readonly arrays, tuples, and pattern collections by their map declarations", () => {
    const { listUses } = lowerFixture(`
      import type { Collection } from "@commonfabric/pattern-language";
      declare const rows: readonly { title: string }[];
      declare const tuple: readonly [string, string];
      declare const collection: Collection<{ title: string }>;
      const output = { [UI]: <>
        {rows["map"](row => <b>{row.title}</b>)}
        {tuple.map(title => <b>{title}</b>)}
        {collection.map(row => <b>{row.title}</b>)}
      </> };
    `);
    expect(listUses.map(({ expr }) => expr)).toEqual([
      "rows",
      "tuple",
      "collection",
    ]);
  });

  describe("diagnostics", () => {
    for (
      const [expression, span, rule, message] of [
        ["<script />", "script", "LANG-55", "<script>"],
        ["<iframe />", "iframe", "LANG-55", "<iframe>"],
        ["<style />", "style", "LANG-55", "<style>"],
        ["<meta />", "meta", "LANG-55", "<meta>"],
        [
          "<div dangerouslySetInnerHTML={{ __html: 'x' }} />",
          "dangerouslySetInnerHTML",
          "PLAN-65",
          "dangerouslySetInnerHTML",
        ],
        ["<div innerHTML='a' />", "innerHTML", "PLAN-65", "innerHTML"],
        ["<div outerHTML='a' />", "outerHTML", "PLAN-65", "outerHTML"],
        ["<div key='a' />", "key", "LANG-53", "key"],
        ["<div {...props} />", "{...props}", "PLAN-65", "spread attribute"],
        ["<div>{...rows}</div>", "{...rows}", "PLAN-65", "spread child"],
        [
          "<a href='jav&#97;script:alert(1)' />",
          "'jav&#97;script:alert(1)'",
          "PLAN-65",
          "href",
        ],
        [
          "<div style='color: red; background-image: url(https://example.com)' />",
          "'color: red; background-image: url(https://example.com)'",
          "PLAN-65",
          "style",
        ],
        ["<form action='/send' />", "action", "PLAN-65", "action"],
        [
          "<button formAction='/send' />",
          "formAction",
          "PLAN-65",
          "formAction",
        ],
        ["<button onClick='run' />", "onClick", "LANG-56", "onClick"],
        ["<button onClick={42} />", "42", "LANG-56", "onClick"],
        [
          "<button onClickCapture={action} />",
          "onClickCapture",
          "LANG-56",
          "capture event onClickCapture",
        ],
        [
          "<cf-input oncf-inputCapture={action} />",
          "oncf-inputCapture",
          "LANG-56",
          "capture event oncf-inputCapture",
        ],
        [
          "<cf-input value={true} />",
          "value={true}",
          "PLAN-65",
          "Invalid JSX prop value",
        ],
        [
          '<cf-input tabIndex="1" />',
          'tabIndex="1"',
          "PLAN-65",
          "Invalid JSX prop tabIndex",
        ],
        [
          "<cf-input value />",
          "value",
          "PLAN-65",
          "Invalid JSX prop value",
        ],
        ["<cf-unknown />", "cf-unknown", "LANG-55", "<cf-unknown>"],
        ["<Unknown />", "Unknown", "LANG-55", "<Unknown>"],
        ["<svg:rect />", "svg:rect", "LANG-55", "<svg:rect>"],
        [
          "<div>{{ x: 1 }}</div>",
          "{ x: 1 }",
          "PLAN-65",
          "ObjectLiteralExpression",
        ],
        [
          "<div>{rows.map(render)}</div>",
          "rows.map(render)",
          "LANG-53",
          "map call",
        ],
        [
          "<div>{custom.map(() => <b />)}</div>",
          "custom.map(() => <b />)",
          "LANG-53",
          "standard Array or ReadonlyArray",
        ],
        [
          '<div>{custom["map"](() => <b />)}</div>',
          'custom["map"](() => <b />)',
          "LANG-53",
          "standard Array or ReadonlyArray",
        ],
        [
          "<div>{count && <b />}</div>",
          "count && <b />",
          "PLAN-65",
          "renderable falsy value",
        ],
        [
          "<div>{bigCount && <b />}</div>",
          "bigCount && <b />",
          "PLAN-65",
          "renderable falsy value",
        ],
        [
          "<div>{mixed}</div>",
          "mixed",
          "PLAN-65",
          "mixes Boolean and renderable values",
        ],
      ]
    ) {
      it(`reports the source span in ${expression}`, () => {
        const prefix = "const output = { [UI]: ";
        const source =
          `declare const rows: string[], custom: { map(callback: () => unknown): unknown }, count: number, bigCount: 0n | 1n, mixed: string | boolean;
${prefix}${expression} };`;
        const { file, lower } = fixture(source);
        const result = lower(viewsOf(file)[0]);
        const [problem] = result.diagnostics;
        expect(problem?.message).toContain(message);
        const offset = source.indexOf(
          span,
          source.indexOf(prefix) + prefix.length,
        );
        const lineStart = source.indexOf("\n") + 1;
        expect(problem).toMatchObject({
          file: file.fileName,
          rule,
          start: { offset, line: 2, column: offset - lineStart + 1 },
          end: {
            offset: offset + span.length,
            line: 2,
            column: offset - lineStart + 1 + span.length,
          },
        });
        expect("template" in result).toBe(false);
      });
    }

    it("refuses a list whose query yields untraced identity", () => {
      const { file, lower, context } = fixture(`
        declare const rows: string[];
        const output = { [UI]: <ul>{rows.map(row => <li>{row}</li>)}</ul> };
      `);
      const result = lower(viewsOf(file)[0], {
        bindListSource(expr, scope, callback) {
          const binding = context.bindListSource(expr, scope, callback)!;
          return { ...binding, key: { variant: "Untraced" } };
        },
      });
      expect(result.diagnostics[0]?.message).toContain("row identity");
    });
  });

  describe("survey views", () => {
    for (
      const [name, source, count] of [
        ["lunch-poll", lunchPoll, 1],
        ["fabrichat", fabrichat, 3],
        ["home", home, 4],
        ["mixed-list", mixedList, 3],
        ["mixed-board", mixedBoard, 4],
      ] as const
    ) {
      it(`lowers and round-trips all ${name} views`, () => {
        const { file, lower, plan, eventUses } = fixture(
          source,
          `/${name}/main.tsx`,
        );
        const expressions = viewsOf(file);
        expect(expressions.length).toBe(count);
        for (const expression of expressions) {
          expect(lower(expression).diagnostics).toEqual([]);
        }
        const executable = plan();
        const encoded = encodeExecutablePlan(executable).bytes;
        const decoded = decodeExecutablePlan(encoded);
        expect(decoded.templates).toEqual(executable.templates);
        expect(decoded.views).toEqual(executable.views);
        expect(encodeExecutablePlan(decoded).bytes).toEqual(encoded);
        for (const { binding, scope } of eventUses) {
          const argRow = decoded.types[binding.argumentRowType];
          expect(argRow.variant).toBe("Row");
          if (argRow.variant !== "Row") {
            throw new Error("Expected an argument row");
          }
          expect(binding.arguments.size).toBe(argRow.fields.size);
          if (binding.target.variant === "Handler") {
            const handler = decoded.handlers.get(binding.target.handler)!;
            expect(handler.argumentRowType).toBe(binding.argumentRowType);
            expect(decoded.functions[handler.function].kind.variant).toBe(
              "Handler",
            );
          }
          const row = decoded.types[decoded.views.get(scope.view)!.rowType];
          if (row.variant !== "Row") throw new Error("Expected a view row");
          for (const [id, arg] of binding.arguments) {
            const ty = argRow.fields.get(id)!.ty;
            if (arg.variant === "Handle") {
              expect(decoded.types[ty].variant).toBe("Reference");
            } else if (arg.variant === "Payload") {
              expect(["String", "Bool", "Number", "Int"]).toContain(
                decoded.types[ty].variant,
              );
            } else if (arg.variant === "Column") {
              expect(row.fields.get(arg.field)?.ty).toBe(ty);
            }
          }
        }
        if (
          name === "lunch-poll" || name === "fabrichat" ||
          name === "mixed-board"
        ) {
          const inputs = eventUses.filter(({ name }) => name === "oncf-input");
          expect(inputs.length).toBeGreaterThan(0);
          for (const { binding } of inputs) {
            expect([...binding.arguments.values()]).toEqual([
              { variant: "Payload", name: "value" },
            ]);
          }
        }
        if (name === "mixed-board") {
          const rename = eventUses.find(({ name }) => name === "oncf-submit")!;
          expect([...rename.binding.arguments.values()]).toEqual([
            { variant: "Column", field: expect.any(Number) },
            { variant: "Payload", name: "value" },
          ]);
          const drops = eventUses.filter(({ name }) => name === "oncf-drop");
          expect(drops.length).toBeGreaterThan(0);
          for (const { binding } of drops) {
            expect([...binding.arguments.values()]).toEqual([
              { variant: "Handle", name: "sourceCell" },
            ]);
          }
        }
        for (const [id, view] of decoded.views) {
          expect(decoded.templates.get(view.template!)?.view).toBe(id);
          expect(decoded.queries.get(view.query)?.output.rowType).toBe(
            view.rowType,
          );
        }
        for (const template of decoded.templates.values()) {
          const row = decoded.types[decoded.views.get(template.view)!.rowType];
          expect(row.variant).toBe("Row");
          if (row.variant !== "Row") throw new Error("Expected a row type");
          for (const hole of template.holes.values()) {
            expect(row.fields.get(hole.field)?.ty).toBe(hole.ty);
          }
        }
      });
    }
  });
});
