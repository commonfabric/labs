import { expect } from "@std/expect";
import ts from "typescript";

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
import { Symbols, walk } from "../src/check/symbols.ts";
import {
  lowerView,
  type ViewLowerContext,
  type ViewScope,
} from "../src/lower/views/mod.ts";
import {
  type Binding,
  type Constant,
  decodeExecutablePlan,
  encodeExecutablePlan,
  type EventArgument,
  type EventBinding,
  type ExecutablePlan,
  type FieldType,
  type QueryDef,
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

const types: readonly TypeDef[] = [
  { variant: "String" },
  { variant: "Bool" },
  { variant: "Number" },
  { variant: "Unit" },
];
const literalTypes = { string: 0, bool: 1, number: 2 };

/** Declares the empty argument and dependency sections of a fixture event. */
function gesture(
  handler: number,
  args = new Map<number, EventArgument>(),
): EventBinding {
  return {
    target: { variant: "Handler", handler },
    argumentRowType: 3,
    arguments: args,
    lookups: [],
    sessionReads: new Set(),
    prediction: { variant: "ConfirmedOnly" },
  };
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
  const valueUses: { expr: string; scope: ViewScope; field: number }[] = [];
  const listUses: { expr: string; scope: ViewScope; callback: string }[] = [];
  const eventUses: { name: string; expr: string; scope: ViewScope }[] = [];
  const patternUses: { tag: string; props: string[]; scope: ViewScope }[] = [];

  const internConstant = (constant: Constant) => constants.push(constant) - 1;
  const key = { variant: "Input", from: 0 } as const;
  const allocateView = () => {
    const view = queries.size;
    const fields = new Map<number, FieldType>();
    const rowType = rowTypes.push({ variant: "Row", fields }) - 1;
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
      const row = rows.get(scope.view)!;
      const field = row.size;
      row.set(field, { ty, optional: false, requiresIntegrity: undefined });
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
      eventUses.push({ name, expr: expr.getText(), scope });
      const type = checker.getTypeAtLocation(expr);
      if (type.getCallSignatures().length === 0 && !name.startsWith("$")) {
        return;
      }
      return gesture(eventUses.length - 1);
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
      const subPlan = subPlans.size;
      const bindings: ReadonlyMap<number, Binding> = new Map();
      subPlans.set(subPlan, {
        site: new Uint8Array(32).fill(subPlan),
        target: dynamic
          ? { variant: "Reference", interface: 0 }
          : { variant: "Plan", hash: new Uint8Array(32) },
        mode: query === undefined
          ? { variant: "Once" }
          : { variant: "PerRow", query },
        bindings,
      });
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

  const plan = (): ExecutablePlan => ({
    header: {
      formatVersion: 1,
      languageVersion: 1,
      executionProfile: new Uint8Array(32),
      lineage: new Uint8Array(32),
    },
    types: rowTypes,
    constants,
    queries,
    views,
    templates,
    subPlans,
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
  });

  return {
    file,
    lower,
    plan,
    templates,
    context,
    valueUses,
    listUses,
    eventUses,
    patternUses,
  };
}

/** Lowers a fixture's single returned view. */
function lowerFixture(source: string, overrides?: Partial<ViewLowerContext>) {
  const setup = fixture(source);
  const result = setup.lower(viewsOf(setup.file)[0], overrides);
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
    const { root, eventUses } = lowerFixture(`
      declare const claimHere: () => void, castHere: (arg: object) => void,
        addHere: () => void, setOptionDraft: (s: object) => () => void;
      declare const option: object, color: string, state: object;
      const output = { [UI]: <form onSubmit={claimHere}>
        <button onClick={claimHere} onKeyDown={() => castHere({ option, color })} />
        <cf-vstack><cf-input aria-label="Option" oncf-input={setOptionDraft(state)}
          oncf-submit={addHere} /></cf-vstack>
      </form> };
    `);
    const form = variant(root, "Element");
    expect([...form.events.keys()]).toEqual(["submit"]);
    expect([...variant(form.children[0], "Element").events.keys()]).toEqual([
      "click",
      "keydown",
    ]);
    const control = variant(
      variant(form.children[1], "Component").children[0],
      "Component",
    );
    expect([...control.events.keys()]).toEqual(["cf-input", "cf-submit"]);
    expect(control.properties.get("ariaLabel")?.variant).toBe("Constant");
    expect(eventUses.map(({ name, expr }) => [name, expr])).toEqual([
      ["onSubmit", "claimHere"],
      ["onClick", "claimHere"],
      ["onKeyDown", "() => castHere({ option, color })"],
      ["oncf-input", "setOptionDraft(state)"],
      ["oncf-submit", "addHere"],
    ]);

    const argument = new Map<number, EventArgument>([[7, {
      variant: "Compute",
      function: 9,
    }]]);
    const { root: button } = lowerFixture(
      `
      declare const castHere: (arg: object) => void, option: object, color: string;
      const output = { [UI]: <button onClick={() => castHere({ option, color })} /> };
    `,
      { bindEventHandler: () => gesture(4, argument) },
    );
    expect(variant(button, "Element").events.get("click")).toEqual(
      gesture(4, argument),
    );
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
    const { root, templates, plan, patternUses } = lowerFixture(`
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
    expect(patternUses.map(({ tag, props, scope }) => [tag, props, scope.view]))
      .toEqual([
        ["Child", ['flavor="plain"'], 0],
        ["Child", ["flavor={row.flavor}"], item.view],
        ["row.kind", ["flavor={row.flavor}"], item.view],
      ]);
  });

  it("mounts a member value through its declared interface", () => {
    const { root, holes } = lowerFixture(
      `
      import type { InstanceRef } from "@commonfabric/pattern-language";
      declare const member: InstanceRef<{ title: string }>;
      const output = { [UI]: <article>{member}</article> };
    `,
      {
        bindMemberView: () => ({ field: 8, ty: 12, interface: 2, view: 3 }),
      },
    );
    expect(variant(root, "Element").children).toEqual([
      { variant: "MemberView", member: 0, interface: 2, view: 3 },
    ]);
    expect(holes.get(0)).toEqual({
      field: 8,
      ty: 12,
      sink: { variant: "Text" },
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
    expect(eventUses.map(({ name, expr }) => [name, expr])).toEqual([[
      "$value",
      "draft",
    ]]);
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
      ]
    ) {
      it(`reports the source span in ${expression}`, () => {
        const prefix = "const output = { [UI]: ";
        const source = `// view\n${prefix}${expression} };`;
        const { file, lower } = fixture(source);
        const result = lower(viewsOf(file)[0]);
        const [problem] = result.diagnostics;
        expect(problem?.message).toContain(message);
        const offset = source.indexOf(
          span,
          source.indexOf(prefix) + prefix.length,
        );
        expect(problem).toMatchObject({
          file: file.fileName,
          rule,
          start: { offset, line: 2, column: offset - 7 },
          end: {
            offset: offset + span.length,
            line: 2,
            column: offset - 7 + span.length,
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
        const { file, lower, plan } = fixture(source, `/${name}/main.tsx`);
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
