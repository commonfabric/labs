/** Lowers authored JSX to the plan's declarative templates and views. */

import ts from "typescript";

import { diagnostic } from "../../check/diagnostic.ts";
import {
  memberKey,
  resolveValue,
  symbolAt,
  unwrap,
} from "../../check/symbols.ts";
import type {
  Attribute,
  ConstantId,
  EventBinding,
  Hole,
  HoleId,
  QueryId,
  TemplateId,
  TemplateNode,
  ViewDef,
  ViewId,
} from "../../plan/schema.ts";
import { brand } from "../declarations/source.ts";
import { nameOf, projectionResult } from "../expressions/syntax.ts";
import type {
  LowerDiagnostic,
  LoweredHoleExpr,
  ViewLowerContext,
  ViewScope,
} from "./context.ts";
import {
  acceptsPaint,
  acceptsStatic,
  activeTag,
  attributeTarget,
  captureEvent,
  eventName,
  nativeTag,
} from "./surface.ts";
import { jsxText } from "./text.ts";

export type {
  LowerDiagnostic,
  LoweredEventBinding,
  LoweredHoleExpr,
  LoweredListBinding,
  LoweredMemberBinding,
  LoweredSubPatternBinding,
  ViewGuard,
  ViewLowerContext,
  ViewScope,
  ViewValueUse,
} from "./context.ts";

/** The entry template and the view definitions it creates, or a source error. */
export type LowerViewResult =
  | {
    readonly template: TemplateId;
    readonly views: ReadonlyMap<ViewId, ViewDef>;
    readonly diagnostics: readonly [];
  }
  | { readonly diagnostics: readonly [LowerDiagnostic] };

/**
 * Lowers a view expression in the projected row of a caller-allocated view.
 * The context allocates a fresh view for each list item template.
 */
export function lowerView(
  expression: ts.Expression,
  view: ViewId,
  context: ViewLowerContext,
  gate?: { condition: ts.Expression; fallback: ts.Expression },
): LowerViewResult {
  try {
    return new ViewLowerer(context).lower(expression, view, gate);
  } catch (error) {
    if (!(error instanceof LowerFailure)) throw error;
    return { diagnostics: [error.diagnostic] };
  }
}

/** Carries a source error out of a recursive lowering pass. */
class LowerFailure extends Error {
  constructor(readonly diagnostic: LowerDiagnostic) {
    super(diagnostic.message);
  }
}

type Holes = Map<HoleId, Hole>;
type Opening = ts.JsxOpeningElement | ts.JsxSelfClosingElement;
type Scalar = string | boolean | number;

const emptyChildTypes = ts.TypeFlags.BooleanLike | ts.TypeFlags.Undefined |
  ts.TypeFlags.Null | ts.TypeFlags.Never;
const textChildTypes = ts.TypeFlags.StringLike | ts.TypeFlags.NumberLike |
  ts.TypeFlags.BigIntLike | ts.TypeFlags.Undefined | ts.TypeFlags.Null |
  ts.TypeFlags.Never;

/** An intrinsic attribute and its selected expression in an event region. */
interface Prop {
  readonly attribute: ts.JsxAttribute;
  readonly event?: string;
  readonly expression?: ts.Expression;
  readonly choices?: ReadonlySet<ts.Expression>;
}

/** Lowers one template closure and keeps hole IDs local to each template. */
class ViewLowerer {
  readonly #context: ViewLowerContext;
  readonly #active = new Set<ts.Expression>();
  readonly #views = new Map<ViewId, ViewDef>();

  constructor(context: ViewLowerContext) {
    this.#context = context;
  }

  /** Describes each projected view after lowering has bound its columns. */
  lower(
    expression: ts.Expression,
    view: ViewId,
    gate?: { condition: ts.Expression; fallback: ts.Expression },
  ): LowerViewResult {
    const scope: ViewScope = { view, guards: [] };
    const template = this.#template(
      scope,
      (holes) =>
        gate
          ? this.#region(
            gate.condition,
            scope,
            holes,
            (when, arm, holes) =>
              this.#expression(when ? expression : gate.fallback, arm, holes),
          )
          : this.#expression(expression, scope, holes),
    );
    this.#finishView(view, template);
    return { template, views: this.#views, diagnostics: [] };
  }

  /** Associates the view's entry template with its finalized projection. */
  #finishView(view: ViewId, template: TemplateId, query?: QueryId): void {
    const definition = this.#context.describeView(view);
    if (
      this.#views.has(view) ||
      (query !== undefined && definition.query !== query)
    ) {
      throw new Error(`Inconsistent projection for view ${view}`);
    }
    this.#views.set(view, { ...definition, template });
  }

  /** Interns a template with its own hole namespace. */
  #template(
    scope: ViewScope,
    root: (holes: Holes) => TemplateNode,
  ): TemplateId {
    const holes: Holes = new Map();
    return this.#context.internTemplate({
      view: scope.view,
      root: root(holes),
      holes,
    });
  }

  /** Resolves aliases of authored JSX without passing an AST to a DOM sink. */
  #expression(
    expr: ts.Expression,
    scope: ViewScope,
    holes: Holes,
  ): TemplateNode {
    const value = resolveValue(this.#context.checker, expr);
    if (this.#active.has(value)) {
      return fail(
        expr,
        "PLAN-65",
        "Cyclic JSX value.",
        "Use a non-recursive view.",
      );
    }
    this.#active.add(value);
    try {
      return this.#renderValue(expr, value, scope, holes);
    } finally {
      this.#active.delete(value);
    }
  }

  /** Lowers structural expressions before asking for a projected text value. */
  #renderValue(
    expr: ts.Expression,
    value: ts.Expression,
    scope: ViewScope,
    holes: Holes,
  ): TemplateNode {
    if (ts.isJsxElement(value)) {
      return this.#element(value.openingElement, value.children, scope, holes);
    }
    if (ts.isJsxSelfClosingElement(value)) {
      return this.#element(value, [], scope, holes);
    }
    if (ts.isJsxFragment(value)) {
      return {
        variant: "Fragment",
        children: this.#children(value.children, scope, holes),
      };
    }
    if (ts.isConditionalExpression(value)) {
      return this.#region(
        value.condition,
        scope,
        holes,
        (when, arm, armHoles) =>
          this.#expression(
            when ? value.whenTrue : value.whenFalse,
            arm,
            armHoles,
          ),
      );
    }
    if (conjunction(value)) {
      return this.#whenTrue(
        value.left,
        value,
        scope,
        holes,
        (arm, armHoles) => this.#expression(value.right, arm, armHoles),
      );
    }
    if (ts.isCallExpression(value)) {
      const callee = unwrap(value.expression);
      if (
        (ts.isPropertyAccessExpression(callee) ||
          ts.isElementAccessExpression(callee)) &&
        memberKey(callee, this.#context.checker) === "map"
      ) {
        return this.#list(value, callee, scope, holes);
      }
    }
    if (
      absent(value, this.#context.checker) ||
      value.kind === ts.SyntaxKind.NullKeyword
    ) {
      return empty();
    }
    const scalar = literal(value);
    if (scalar !== undefined) {
      return typeof scalar === "boolean"
        ? empty()
        : { variant: "Text", value: String(scalar) };
    }

    const { checker, symbols } = this.#context;
    const type = checker.getTypeAtLocation(expr);
    if (scalarType(type, emptyChildTypes)) return empty();
    if (
      type.isUnion() &&
      type.types.some((part) => scalarType(part, ts.TypeFlags.BooleanLike))
    ) {
      return fail(
        expr,
        "PLAN-65",
        "JSX child mixes Boolean and renderable values.",
        "Use a conditional expression that renders only the renderable values.",
      );
    }
    if (brand(type, "instance", symbols)) {
      const member = this.#context.bindMemberView?.(expr, scope);
      if (!member) {
        return fail(
          expr,
          "LANG-84",
          "Unresolved JSX member view.",
          "Use a member with an exported view interface.",
        );
      }
      return {
        variant: "MemberView",
        member: addHole(holes, member, { variant: "Text" }),
        interface: member.interface,
        view: member.view,
      };
    }
    if (!scalarType(type, textChildTypes) && !brand(type, "wish", symbols)) {
      return fail(
        expr,
        "PLAN-65",
        `Unsupported JSX child ${ts.SyntaxKind[value.kind]}.`,
        "Use a scalar, JSX, or a collection map.",
      );
    }
    const binding = this.#context.bindValueExpr(expr, scope, {
      variant: "Text",
    });
    if (!binding) {
      return fail(
        expr,
        "PLAN-65",
        "Unbound JSX text expression.",
        "Project a scalar from the view's row.",
      );
    }
    return {
      variant: "Hole",
      hole: addHole(holes, binding, { variant: "Text" }),
    };
  }

  /** Preserves the guards and short-circuit order in a conjunction. */
  #whenTrue(
    condition: ts.Expression,
    conjunctionSite: ts.BinaryExpression,
    scope: ViewScope,
    holes: Holes,
    yes: (scope: ViewScope, holes: Holes) => TemplateNode,
  ): TemplateNode {
    const left = unwrap(condition);
    if (conjunction(left)) {
      return this.#whenTrue(
        left.left,
        conjunctionSite,
        scope,
        holes,
        (arm, armHoles) =>
          this.#whenTrue(left.right, conjunctionSite, arm, armHoles, yes),
      );
    }
    if (!emptyWhenFalsy(this.#context.checker.getTypeAtLocation(condition))) {
      return fail(
        conjunctionSite,
        "PLAN-65",
        "The left operand of JSX && can produce a renderable falsy value.",
        "Use an explicit Boolean condition or render the falsy value in a conditional expression.",
      );
    }
    return this.#region(
      condition,
      scope,
      holes,
      (when, arm, armHoles) => when ? yes(arm, armHoles) : empty(),
    );
  }

  /** Selects one of two child templates with a Boolean projection. */
  #region(
    condition: ts.Expression,
    scope: ViewScope,
    holes: Holes,
    root: (when: boolean, scope: ViewScope, holes: Holes) => TemplateNode,
  ): TemplateNode {
    const binding = this.#context.bindValueExpr(condition, scope, {
      variant: "Selector",
    });
    if (!binding || binding.ty !== this.#context.literalTypes.bool) {
      return fail(
        condition,
        "PLAN-65",
        "Unbound Boolean JSX selector.",
        "Project the condition as a Boolean.",
      );
    }
    const selector = addHole(holes, binding, { variant: "Text" });
    const arms = new Map<number, TemplateId>();
    for (const when of [false, true]) {
      const arm = { ...scope, guards: [...scope.guards, { condition, when }] };
      arms.set(
        Number(when),
        this.#template(arm, (holes) => root(when, arm, holes)),
      );
    }
    return { variant: "Region", selector, arms, default: undefined };
  }

  /** Mounts a separate item template using the collection's identity trace. */
  #list(
    call: ts.CallExpression,
    callee: ts.PropertyAccessExpression | ts.ElementAccessExpression,
    scope: ViewScope,
    holes: Holes,
  ): TemplateNode {
    const { checker, symbols } = this.#context;
    const declarations = symbolAt(checker, callee)?.declarations;
    if (
      !declarations?.length ||
      !declarations.every((declaration) =>
        symbols.isLibraryDeclaration(declaration) &&
        ts.isInterfaceDeclaration(declaration.parent) &&
        ["Array", "ReadonlyArray"].includes(declaration.parent.name.text)
      )
    ) {
      return fail(
        call,
        "LANG-53",
        "JSX map requires the standard Array or ReadonlyArray map method.",
        "Map a collection with a traceable element identity.",
      );
    }
    const callback = call.arguments[0] && unwrap(call.arguments[0]);
    if (
      ts.isOptionalChain(call) || ts.isOptionalChain(callee) ||
      call.arguments.length !== 1 || !callback ||
      (!ts.isArrowFunction(callback) && !ts.isFunctionExpression(callback)) ||
      callback.modifiers?.some((modifier) =>
        modifier.kind === ts.SyntaxKind.AsyncKeyword
      ) ||
      (ts.isFunctionExpression(callback) && callback.asteriskToken)
    ) {
      return fail(
        call,
        "LANG-53",
        "Unsupported JSX map call.",
        "Pass one synchronous inline callback to the collection's map.",
      );
    }
    const result = projectionResult(callback.body, symbols);
    if (!result) {
      return fail(
        callback.body,
        "LANG-53",
        "Unsupported JSX map callback body.",
        "Use pure const bindings followed by one return expression.",
      );
    }
    const values = resolveValue(checker, callee.expression);
    if (
      ts.isArrayLiteralExpression(values) && callback.parameters.length === 1 &&
      values.elements.every(ts.isStringLiteralLike)
    ) {
      return {
        variant: "Fragment",
        children: values.elements.map((value) =>
          this.#expression(result, {
            ...scope,
            literal: { parameter: callback.parameters[0], value },
          }, holes)
        ),
      };
    }
    const source = this.#context.bindListSource(
      callee.expression,
      scope,
      callback,
    );
    if (!source || source.key.variant === "Untraced") {
      return fail(
        callee.expression,
        "LANG-53",
        "JSX map source has no bound row identity.",
        "Map a collection with a traceable element identity.",
      );
    }
    const itemScope: ViewScope = {
      view: source.view,
      guards: scope.guards,
      item: { parent: scope, query: source.query, callback },
    };
    const item = this.#template(
      itemScope,
      (holes) => this.#expression(result, itemScope, holes),
    );
    this.#finishView(source.view, item, source.query);
    return {
      variant: "List",
      view: source.view,
      window: source.window,
      item,
      key: source.key,
    };
  }

  /** Lowers children in authored order, including isolated JSX whitespace. */
  #children(
    children: readonly ts.JsxChild[],
    scope: ViewScope,
    holes: Holes,
  ): TemplateNode[] {
    const nodes: TemplateNode[] = [];
    for (const child of children) {
      if (ts.isJsxText(child)) {
        const value = jsxText(child);
        if (value) nodes.push({ variant: "Text", value });
      } else if (ts.isJsxExpression(child)) {
        if (child.dotDotDotToken) {
          return fail(
            child,
            "PLAN-65",
            "Unsupported JSX spread child.",
            "Render the collection with a keyed map.",
          );
        }
        if (child.expression) {
          nodes.push(this.#expression(child.expression, scope, holes));
        }
      } else {
        nodes.push(this.#expression(child, scope, holes));
      }
    }
    return nodes;
  }

  /** Resolves an element to a native element, component, or pattern application. */
  #element(
    opening: Opening,
    children: readonly ts.JsxChild[],
    scope: ViewScope,
    holes: Holes,
  ): TemplateNode {
    const { tagName } = opening;
    const tag = tagName.getText();
    if (activeTag(tag) || ts.isJsxNamespacedName(tagName)) {
      return fail(
        tagName,
        "LANG-55",
        `Forbidden JSX element <${tag}>.`,
        "Use a permitted HTML element or a declared component.",
      );
    }
    const attributes: ts.JsxAttribute[] = [];
    const names = new Set<string>();
    for (const property of opening.attributes.properties) {
      if (ts.isJsxSpreadAttribute(property)) {
        return fail(
          property,
          "PLAN-65",
          "Unsupported JSX spread attribute.",
          "Write each attribute explicitly.",
        );
      }
      const name = property.name.getText();
      if (name.toLowerCase() === "key") {
        return fail(
          property.name,
          "LANG-53",
          "Author-supplied JSX attribute key is forbidden.",
          "Use the collection's row identity.",
        );
      }
      if (ts.isJsxNamespacedName(property.name)) {
        return fail(
          property.name,
          "PLAN-65",
          `Unsupported JSX attribute ${name}.`,
          "Use an unqualified attribute.",
        );
      }
      if (names.has(name)) {
        return fail(
          property.name,
          "PLAN-65",
          `Duplicate JSX attribute ${name}.`,
          "Supply the attribute once.",
        );
      }
      names.add(name);
      attributes.push(property);
    }

    if (!ts.isIdentifier(tagName) || !/^[a-z]/.test(tag)) {
      if (
        children.some((child) =>
          !(ts.isJsxText(child) && !jsxText(child)) &&
          !(ts.isJsxExpression(child) && !child.expression &&
            !child.dotDotDotToken)
        )
      ) {
        return fail(
          opening,
          "LANG-54",
          `Unsupported children of sub-pattern <${tag}>.`,
          "Pass sub-pattern inputs as attributes.",
        );
      }
      const pattern = this.#context.bindSubPattern(tagName, attributes, scope);
      if (
        !pattern || (pattern.variant === "Once") !== (scope.item === undefined)
      ) {
        return fail(
          tagName,
          "LANG-55",
          `Unbound JSX sub-pattern <${tag}>.`,
          "Use a declared pattern or a pattern reference in its owning row.",
        );
      }
      return {
        variant: "Application",
        subPlan: pattern.subPlan,
        bindings: pattern.bindings,
      };
    }

    const component = tag.startsWith("cf-")
      ? this.#context.checker.getJsxIntrinsicTagNamesAt(opening).find((
        symbol,
      ) => symbol.name === tag)
      : undefined;
    if (!component && !nativeTag(tag)) {
      return fail(
        tagName,
        "LANG-55",
        `Unknown JSX element <${tag}>.`,
        "Use a known HTML element, component, or pattern.",
      );
    }
    const props = attributes.map((attribute): Prop => {
      const name = attribute.name.getText();
      if (captureEvent(name)) {
        return fail(
          attribute.name,
          "LANG-56",
          `JSX capture event ${name} is unsupported.`,
          "Bind the event without a capture phase.",
        );
      }
      const event = eventName(name, component !== undefined);
      if (!event) return { attribute };
      const initializer = attribute.initializer;
      if (
        !initializer || !ts.isJsxExpression(initializer) ||
        !initializer.expression
      ) {
        return fail(
          attribute.name,
          "LANG-56",
          `JSX event ${attribute.name.getText()} needs an expression.`,
          "Bind the event to a typed verb or field reference.",
        );
      }
      return { attribute, event, expression: initializer.expression };
    });
    const declaredProps = component &&
      this.#context.checker.getTypeOfSymbolAtLocation(component, opening);
    return this.#intrinsic(tag, declaredProps, props, children, scope, holes);
  }

  /** Represents conditional listener presence by mounting distinct templates. */
  #intrinsic(
    tag: string,
    component: ts.Type | undefined,
    props: readonly Prop[],
    children: readonly ts.JsxChild[],
    scope: ViewScope,
    holes: Holes,
  ): TemplateNode {
    for (const [index, prop] of props.entries()) {
      if (!prop.expression) continue;
      const expr = resolveValue(this.#context.checker, prop.expression);
      if (!ts.isConditionalExpression(expr) && !conjunction(expr)) continue;
      if (prop.choices?.has(expr)) {
        return fail(
          prop.expression,
          "LANG-56",
          `Cyclic JSX event ${prop.attribute.name.getText()}.`,
          "Bind a non-recursive event handler.",
        );
      }
      const choices = new Set(prop.choices).add(expr);
      const condition = ts.isConditionalExpression(expr)
        ? expr.condition
        : expr.left;
      return this.#region(condition, scope, holes, (when, arm, armHoles) => {
        const branch = ts.isConditionalExpression(expr)
          ? when ? expr.whenTrue : expr.whenFalse
          : when
          ? expr.right
          : undefined;
        const selected = props.slice();
        selected[index] = { ...prop, choices, expression: branch };
        return this.#intrinsic(
          tag,
          component,
          selected,
          children,
          arm,
          armHoles,
        );
      });
    }

    const attributes = new Map<string, Attribute>();
    const events = new Map<string, EventBinding>();
    for (const { attribute, event, expression } of props) {
      if (event) {
        if (
          expression &&
          !absent(
            resolveValue(this.#context.checker, expression),
            this.#context.checker,
          )
        ) {
          this.#event(events, attribute, event, expression, scope);
        }
      } else {
        this.#attribute(
          tag,
          component,
          attribute,
          attributes,
          events,
          scope,
          holes,
        );
      }
    }
    const nodes = this.#children(children, scope, holes);
    return component
      ? {
        variant: "Component",
        component: tag,
        properties: attributes,
        children: nodes,
        events,
      }
      : { variant: "Element", tag, attributes, children: nodes, events };
  }

  /** Lowers one checked intrinsic attribute or a component's two-way binding. */
  #attribute(
    tag: string,
    component: ts.Type | undefined,
    attribute: ts.JsxAttribute,
    attributes: Map<string, Attribute>,
    events: Map<string, EventBinding>,
    scope: ViewScope,
    holes: Holes,
  ): void {
    const authored = attribute.name.getText();
    const target = attributeTarget(tag, authored, component !== undefined);
    if (!target || !/^[a-z_][a-z0-9_.-]*$/i.test(target.name)) {
      return fail(
        attribute.name,
        "PLAN-65",
        `Forbidden or unsupported JSX attribute ${authored} on <${tag}>.`,
        "Use a permitted attribute, property, or event.",
      );
    }
    if (attributes.has(target.name)) {
      return fail(
        attribute.name,
        "PLAN-65",
        `Duplicate JSX destination ${target.name}.`,
        "Bind the destination once.",
      );
    }
    const initializer = attribute.initializer;
    const expr = initializer && ts.isJsxExpression(initializer)
      ? initializer.expression
      : undefined;
    const resolved = expr && resolveValue(this.#context.checker, expr);
    const value = !initializer
      ? true
      : ts.isStringLiteral(initializer)
      ? jsxText(initializer)
      : target.sink.variant === "Style" && resolved &&
          ts.isObjectLiteralExpression(resolved)
      ? objectStyle(resolved, this.#context.checker)
      : resolved && literal(resolved);
    if (!acceptsPaint(tag, target.name, value)) {
      return fail(
        attribute,
        "PLAN-65",
        "Unsupported SVG paint.",
        "Use a static color or a theme token.",
      );
    }
    if (
      component && (value !== undefined || (resolved &&
        (resolved.kind === ts.SyntaxKind.NullKeyword ||
          absent(resolved, this.#context.checker))))
    ) {
      const { checker } = this.#context;
      const declared = checker.getPropertyOfType(component, authored);
      if (declared) {
        const expected = checker.getTypeOfSymbolAtLocation(declared, attribute);
        const actual = staticPropType(checker, value, resolved);
        if (!checker.isTypeAssignableTo(actual, expected)) {
          return fail(
            attribute,
            "PLAN-65",
            `Invalid JSX prop ${authored} on <${tag}>: ${
              checker.typeToString(actual)
            } is not assignable to ${checker.typeToString(expected)}.`,
            "Supply a value of the declared prop type.",
          );
        }
      }
    }
    if (target.event) {
      if (!expr) {
        return fail(
          attribute,
          "LANG-56",
          `Two-way JSX attribute ${authored} needs a writable expression.`,
          "Bind a writable field.",
        );
      }
      this.#event(events, attribute, target.event, expr, scope);
    }
    if (value !== undefined && !target.event) {
      if (!acceptsStatic(target.sink, value)) {
        return fail(
          initializer ?? attribute.name,
          "PLAN-65",
          `Unsafe JSX value for ${authored} on <${tag}>.`,
          "Use a value accepted by the destination's sink.",
        );
      }
      if (target.presence && value === false) return;
      const constant = this.#constant(value);
      if (target.constant) {
        attributes.set(target.name, { variant: "Constant", value: constant });
        return;
      }
      // Component constants are always written as properties by the browser.
      // Attribute and style sinks on a component instead read a projected column.
      if (!ts.isIdentifier(attribute.name)) {
        return fail(
          attribute.name,
          "PLAN-65",
          `Unsupported JSX attribute ${authored}.`,
          "Use an unqualified attribute.",
        );
      }
      const binding = this.#context.bindValueExpr(
        expr ??
          (initializer && ts.isStringLiteral(initializer)
            ? initializer
            : attribute.name),
        scope,
        {
          variant: "Constant",
          constant,
        },
      );
      if (binding) {
        attributes.set(target.name, {
          variant: "Hole",
          hole: addHole(holes, binding, target.sink),
        });
        return;
      }
    }
    if (resolved && !target.event && absent(resolved, this.#context.checker)) {
      return;
    }
    if (expr && (value === undefined || target.event)) {
      const type = this.#context.checker.getTypeAtLocation(expr);
      if (
        (target.sink.variant === "Style" || target.sink.variant === "Url") &&
        !scalarType(
          type,
          ts.TypeFlags.StringLike | ts.TypeFlags.Undefined | ts.TypeFlags.Never,
        )
      ) {
        return fail(
          expr,
          "PLAN-65",
          `Unsupported value type for JSX attribute ${authored} on <${tag}>.`,
          "Use a string accepted by the destination's sink.",
        );
      }
      const binding = this.#context.bindValueExpr(expr, scope, {
        variant: "Attribute",
        tag,
        name: authored,
        sink: target.sink,
        presence: target.presence && target.sink.variant === "Attribute",
      });
      if (binding) {
        attributes.set(target.name, {
          variant: "Hole",
          hole: addHole(holes, binding, target.sink),
        });
        return;
      }
    }
    return fail(
      expr ?? initializer ?? attribute.name,
      "PLAN-65",
      `Unbound JSX attribute ${authored} on <${tag}>.`,
      "Use a value the destination's sink accepts.",
    );
  }

  /** Interns the plan literal for a static attribute. */
  #constant(value: Scalar): ConstantId {
    const { literalTypes } = this.#context;
    switch (typeof value) {
      case "string":
        return this.#context.internConstant({
          variant: "Value",
          ty: literalTypes.string,
          value: { variant: "String", value },
        });
      case "boolean":
        return this.#context.internConstant({
          variant: "Value",
          ty: literalTypes.bool,
          value: { variant: "Bool", value },
        });
      case "number":
        return this.#context.internConstant({
          variant: "Value",
          ty: literalTypes.number,
          value: { variant: "Number", value },
        });
    }
  }

  /** Binds one normalized event on its owning row. */
  #event(
    events: Map<string, EventBinding>,
    attribute: ts.JsxAttribute,
    event: string,
    expression: ts.Expression,
    scope: ViewScope,
  ): void {
    const name = attribute.name.getText();
    if (events.has(event)) {
      return fail(
        attribute.name,
        "LANG-56",
        `Duplicate JSX event ${event}.`,
        "Bind the event once.",
      );
    }
    const binding = this.#context.bindEventHandler(name, expression, scope);
    if (!binding) {
      return fail(
        expression,
        "LANG-56",
        `Unbound JSX event ${name}.`,
        "Bind a typed verb or field reference.",
      );
    }
    events.set(event, binding);
  }
}

/** Keeps source order because shorthands can reset earlier declarations. */
function objectStyle(
  object: ts.ObjectLiteralExpression,
  checker: ts.TypeChecker,
): string {
  return object.properties.map((property) => {
    if (
      ts.isPropertyAssignment(property) ||
      ts.isShorthandPropertyAssignment(property)
    ) {
      const key = nameOf(property.name);
      const expr = ts.isPropertyAssignment(property)
        ? property.initializer
        : property.name;
      const value = literal(resolveValue(checker, expr));
      if (
        key && /^[a-zA-Z-]+$/.test(key) &&
        (typeof value === "string" && !value.includes(";") ||
          typeof value === "number" && Number.isFinite(value))
      ) {
        return key.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()) + ":" +
          String(value).trim();
      }
    }
    return fail(
      property,
      "PLAN-65",
      "Unsupported JSX style declaration.",
      "Use a static property with a string or number value.",
    );
  }).join(";");
}

/** Reads a literal scalar without evaluating authored code. */
function literal(expr: ts.Expression): Scalar | undefined {
  if (ts.isStringLiteralLike(expr)) return expr.text;
  if (ts.isNumericLiteral(expr)) return Number(expr.text);
  if (ts.isPrefixUnaryExpression(expr) && ts.isNumericLiteral(expr.operand)) {
    if (expr.operator === ts.SyntaxKind.MinusToken) {
      return -Number(expr.operand.text);
    }
    if (expr.operator === ts.SyntaxKind.PlusToken) {
      return Number(expr.operand.text);
    }
  }
  if (expr.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (expr.kind === ts.SyntaxKind.FalseKeyword) return false;
}

/** Types the literal actually emitted for a static component property. */
function staticPropType(
  checker: ts.TypeChecker,
  value: Scalar | undefined,
  resolved: ts.Expression | undefined,
): ts.Type {
  switch (typeof value) {
    case "string":
      return checker.getStringLiteralType(value);
    case "number":
      return checker.getNumberLiteralType(value);
    case "boolean":
      return value ? checker.getTrueType() : checker.getFalseType();
    case "undefined":
      return resolved
        ? checker.getTypeAtLocation(resolved)
        : checker.getUndefinedType();
  }
}

/** Recognizes a short-circuit conjunction in a view child or event. */
function conjunction(expr: ts.Expression): expr is ts.BinaryExpression {
  return ts.isBinaryExpression(expr) &&
    expr.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken;
}

/** Recognizes the global undefined value. */
function absent(expr: ts.Expression, checker: ts.TypeChecker): boolean {
  return ts.isIdentifier(expr) && expr.text === "undefined" &&
    !checker.getSymbolAtLocation(expr)?.valueDeclaration;
}

/** Checks whether a falsy guard can disappear from JSX without losing text. */
function emptyWhenFalsy(type: ts.Type): boolean {
  if (type.isUnion()) return type.types.every(emptyWhenFalsy);
  if (type.isIntersection()) {
    const primitive = type.types.find((part) =>
      (part.flags & (ts.TypeFlags.StringLike | ts.TypeFlags.NumberLike |
        ts.TypeFlags.BigIntLike | ts.TypeFlags.BooleanLike)) !== 0
    );
    return primitive
      ? emptyWhenFalsy(primitive)
      : type.types.every(emptyWhenFalsy);
  }
  if (type.isNumberLiteral()) return type.value !== 0;
  if (type.isLiteral() && typeof type.value === "object") {
    return type.value.base10Value !== "0";
  }
  return (type.flags &
    (emptyChildTypes | ts.TypeFlags.Object | ts.TypeFlags.StringLike)) !== 0;
}

/** Checks scalar types through optional and branded values. */
function scalarType(type: ts.Type, flags: ts.TypeFlags): boolean {
  if (type.isUnion()) {
    return type.types.every((part) => scalarType(part, flags));
  }
  if (type.isIntersection()) {
    return type.types.some((part) => scalarType(part, flags));
  }
  return (type.flags & flags) !== 0;
}

/** Represents intentionally empty authored content and inactive branches. */
function empty(): TemplateNode {
  return { variant: "Fragment", children: [] };
}

/** Allocates a sink within the current template's hole namespace. */
function addHole(
  holes: Holes,
  value: LoweredHoleExpr,
  sink: Hole["sink"],
): HoleId {
  const id = holes.size;
  holes.set(id, { field: value.field, ty: value.ty, sink });
  return id;
}

/** Stops lowering at an authored construct with its exact source span. */
function fail(
  node: ts.Node,
  rule: string,
  message: string,
  rewrite: string,
): never {
  const file = node.getSourceFile();
  throw new LowerFailure(
    diagnostic(
      file,
      node.getStart(file),
      node.getEnd(),
      rule,
      message,
      rewrite,
    ),
  );
}
