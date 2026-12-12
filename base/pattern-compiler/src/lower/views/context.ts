/** Connects template lowering to the tables and projections of one plan. */

import type ts from "typescript";

import type { CheckDiagnostic } from "../../check/diagnostic.ts";
import type { Symbols } from "../../check/symbols.ts";
import type {
  Binding,
  Constant,
  ConstantId,
  ElementIdentity,
  EventBinding,
  FieldId,
  Hole,
  InputId,
  InterfaceId,
  QueryId,
  SinkClass,
  SubPlanUseId,
  TemplateDef,
  TemplateId,
  TypeId,
  ViewDef,
  ViewId,
  Window,
} from "../../plan/schema.ts";

/** A lowering error with the authored file and an end-exclusive source span. */
export type LowerDiagnostic = CheckDiagnostic;

/** A branch active at a template site, in outer-to-inner order. */
export interface ViewGuard {
  readonly condition: ts.Expression;
  readonly when: boolean;
}

/** The projected row and lexical bindings visible at a template site. */
export interface ViewScope {
  readonly view: ViewId;
  readonly literal?: {
    parameter: ts.ParameterDeclaration;
    value: ts.Expression;
  };
  readonly guards: readonly ViewGuard[];
  readonly item?: {
    readonly parent: ViewScope;
    readonly query: QueryId;
    readonly callback: ts.ArrowFunction | ts.FunctionExpression;
  };
}

/** A request for a column in the current view's projection. */
export type ViewValueUse =
  | { readonly variant: "Text" }
  | {
    readonly variant: "Attribute";
    readonly tag: string;
    readonly name: string;
    readonly sink: SinkClass;
    /** Presence attributes project absence when the expression is false. */
    readonly presence: boolean;
  }
  | { readonly variant: "Constant"; readonly constant: ConstantId }
  | { readonly variant: "Selector" };

/** The projected column and its plan type, including any coercion for the use. */
export type LoweredHoleExpr = Pick<Hole, "field" | "ty">;

/** A bounded collection view and the identity trace of its query's output. */
export interface LoweredListBinding {
  readonly view: ViewId;
  readonly query: QueryId;
  readonly window: Window;
  readonly key: ElementIdentity;
}

/** The core event target, arguments, lookups, and prediction for a gesture. */
export type LoweredEventBinding = EventBinding;

/** An application whose mode is registered on its sub-plan use or query. */
export type LoweredSubPatternBinding = {
  readonly variant: "Once" | "PerRow" | "PerRowRef";
  readonly subPlan: SubPlanUseId;
  readonly bindings: ReadonlyMap<InputId, Binding>;
};

/** A row column holding an instance and the view it exposes at its interface. */
export interface LoweredMemberBinding {
  readonly field: FieldId;
  readonly ty: TypeId;
  readonly interface: InterfaceId;
  readonly view: ViewId;
}

/**
 * Binds authored expressions using the plan's type, query, and function
 * tables. Return undefined when a binding cannot be lowered. Bindings and
 * interns belong to the current compilation, which is discarded on error.
 */
export interface ViewLowerContext {
  readonly program: ts.Program;
  readonly checker: ts.TypeChecker;
  readonly symbols: Symbols;
  readonly literalTypes: {
    readonly string: TypeId;
    readonly bool: TypeId;
    readonly number: TypeId;
  };
  /** Interns a typed literal in the plan constant table. */
  internConstant(constant: Constant): ConstantId;
  /** Assigns an ID to a self-contained template. */
  internTemplate(def: TemplateDef): TemplateId;
  /** Describes a view after all of its projections and branches are bound. */
  describeView(view: ViewId): Omit<ViewDef, "template">;
  /**
   * Projects a scalar, sink-compatible attribute, or Boolean selector into
   * scope.view. Selectors use false = arm 0 and true = arm 1. Constant
   * requests project the already-interned literal at the attribute site.
   */
  bindValueExpr(
    expr: ts.Expression,
    scope: ViewScope,
    use: ViewValueUse,
  ): LoweredHoleExpr | undefined;
  /** Reserves an item view and binds its collection, order, and identity. */
  bindListSource(
    expr: ts.Expression,
    scope: ViewScope,
    callback: ts.ArrowFunction | ts.FunctionExpression,
  ): LoweredListBinding | undefined;
  /**
   * Resolves an authored event attribute to its core target. For a component's
   * two-way attribute, the expression is the writable field. Use Payload
   * for scalar event fields and Handle for references supplied by the host.
   */
  bindEventHandler(
    eventAttrName: string,
    expr: ts.Expression,
    scope: ViewScope,
  ): LoweredEventBinding | undefined;
  /** Resolves the tag and binds all inputs, including their reference modes. */
  bindSubPattern(
    tagExpr: ts.JsxTagNameExpression,
    props: readonly ts.JsxAttribute[],
    scope: ViewScope,
  ): LoweredSubPatternBinding | undefined;
  /** Projects an instance reference and resolves its exported view. */
  bindMemberView?(
    expr: ts.Expression,
    scope: ViewScope,
  ): LoweredMemberBinding | undefined;
}
