/** Declaration bindings and diagnostics shared by expression and query lowering. */

import ts from "typescript";

import { type CheckDiagnostic, diagnostic } from "../../check/diagnostic.ts";
import { symbolAt, type Symbols } from "../../check/symbols.ts";
import type {
  CollectionRead,
  Constant,
  ConstantId,
  FieldId,
  Function as PlanFunction,
  FunctionId,
  HandlerId,
  IndexDef,
  InputId,
  MinimumInterface,
  Operation,
  Parameter,
  ParameterSource,
  PolicyId,
  QueryDef,
  QueryId,
  RelationDef,
  RelationId,
  SearchIndexId,
  SiteId,
  SubPlanUseId,
  TypeDef,
  TypeId,
  WorkCounts,
} from "../../plan/schema.ts";

/** A typed field at its permanent location in a record or row. */
export interface FieldBinding {
  readonly fieldId: FieldId;
  readonly typeId: TypeId;
  readonly optional?: boolean;
  readonly finite?: boolean;
}

/** A collection backed by a stored or kept relation. */
export interface RelationBinding {
  readonly relation: RelationId;
  readonly rowType: TypeId;
  readonly fields: ReadonlyMap<string, FieldBinding>;
  readonly bound?: number;
  readonly scope?: "Space" | "User" | "Session";
  readonly inputOrder?: boolean;
}

/** A collection binding or a scalar supplied to a query parameter. */
export interface ExpressionInput {
  readonly input: InputId;
  readonly element: TypeId;
  readonly singleton?: boolean;
  readonly negated?: boolean;
  readonly parameters?: readonly Parameter[];
  readonly source?: ParameterSource;
  readonly requiresIntegrity?: PolicyId;
  readonly bound?: number;
}

/** A statically linked pattern use and the contract of its bindings. */
export interface PatternBinding {
  readonly subPlan: SubPlanUseId;
  readonly type: TypeId;
  readonly inputs: ReadonlyMap<string, FieldBinding>;
  /** Interns the residual contract without renumbering the remaining inputs. */
  bind?(bindings: ReadonlyMap<number, number>): TypeId;
}

/**
 * Supplies stable IDs and layouts from declaration lowering. The compilation
 * owns these tables and discards them when a lowering error aborts the plan.
 */
export interface ExpressionLowerContext {
  readonly origins?: Map<Operation, ts.Node>;
  readonly folds?: ReadonlyMap<ts.Symbol, readonly ts.Statement[]>;
  readonly program: ts.Program;
  readonly checker: ts.TypeChecker;
  readonly symbols: Symbols;
  internType(type: ts.Type): TypeId;
  internTypeDef(definition: TypeDef): TypeId;
  typeDef(id: TypeId): TypeDef;
  internConstant(constant: Constant): ConstantId;
  resolveRelation(node: ts.Symbol | ts.Expression): RelationBinding | undefined;
  relationDef?(relation: RelationId): RelationDef | undefined;
  /** Minimum exports known to the caller of a member verb. */
  readonly contracts?: ReadonlyMap<number, MinimumInterface>;
  resolveSend?(
    node: ts.Expression,
  ): { readonly handler: HandlerId; readonly event: TypeId } | undefined;
  resolveSiteId(node: ts.Node, kind: string): SiteId;
  addFunction(body: PlanFunction): FunctionId;
  addQuery(definition: QueryDef): QueryId;
  addSearchIndex(relation: RelationId, index: IndexDef): SearchIndexId;
  recordCollectionRead(site: SiteId, read: CollectionRead): void;
  recordWork(site: SiteId, work: WorkCounts): void;
  copyLayout?(source: TypeId, target: TypeId, names: string[]): void;
  resolveField?(type: TypeId, name: string): FieldBinding | undefined;
  relationsForType?(row: TypeId): readonly RelationBinding[];
  resolveInput?(node: ts.Expression): ExpressionInput | undefined;
  resolvePattern?(
    node: ts.Expression,
    reference?: number,
  ): PatternBinding | undefined;
  addPerRowRef?(
    element: ts.JsxElement | ts.JsxSelfClosingElement,
    owner: QueryDef,
    site: SiteId,
    reference: FieldBinding,
  ): { readonly subPlan: SubPlanUseId; readonly rowType: TypeId };

  resolveIntegrity?(node: ts.CallExpression): PolicyId | undefined;
  resolveContext?(
    node: ts.Expression,
  ):
    | "issuer"
    | "sessionKey"
    | "viewer"
    | "time"
    | "utcDay"
    | "random"
    | undefined;
  /** Locked target layout of a kept maintenance query. */
  readonly keptLayout?: {
    rowType: TypeId;
    fields: ReadonlyMap<string, FieldId>;
  };
  addKeptRelation?(
    query: QueryId,
    definition: QueryDef,
    site: SiteId,
  ): RelationId;
}

/** A refusal or cost notice located in the authored source. */
export interface LowerDiagnostic extends CheckDiagnostic {
  readonly severity: "error" | "notice";
  readonly construct: string;
  readonly searchFallback?: {
    readonly reason: string;
    readonly keptAccepted: boolean;
  };
}

/** A successful lowering or a source-located refusal. */
export type LowerResult<T> =
  | { readonly value: T; readonly diagnostics: readonly LowerDiagnostic[] }
  | {
    readonly value: undefined;
    readonly diagnostics: readonly LowerDiagnostic[];
  };

/** Carries an authored refusal through nested lowering without publishing a body. */
export class LoweringError extends Error {
  /** Constructs an instance with the source diagnostic. */
  constructor(readonly diagnostic: LowerDiagnostic) {
    super(diagnostic.message);
  }
}

/** Locates a diagnostic in the original TypeScript program. */
export function report(
  node: ts.Node,
  detail: string,
  severity: LowerDiagnostic["severity"] = "error",
  rule = "PLAN-31",
  construct = ts.SyntaxKind[node.kind],
): LowerDiagnostic {
  return {
    ...diagnostic(
      node.getSourceFile(),
      node.getStart(),
      node.getEnd(),
      rule,
      `\`${construct}\`: ${detail}`,
      "Use an expression supported by the compiled-row execution profile.",
    ),
    severity,
    construct,
  };
}

/** Refuses a construct whose meaning cannot be encoded by the current profile. */
export function refuse(
  node: ts.Node,
  detail: string,
  construct?: string,
): never {
  throw new LoweringError(report(node, detail, "error", "PLAN-31", construct));
}

/** Resolves an authored collection by expression and then by its symbol. */
export function relationAt(
  context: ExpressionLowerContext,
  node: ts.Expression,
): RelationBinding | undefined {
  const symbol = symbolAt(context.checker, node);
  return context.resolveRelation(node) ??
    (symbol && context.resolveRelation(symbol));
}

/** Resolves a member against the receiver's plan layout. */
export function fieldAt(
  context: ExpressionLowerContext,
  type: TypeId,
  name: string,
): FieldBinding | undefined {
  return context.resolveField?.(type, name) ??
    context.relationsForType?.(type).map((binding) => binding.fields.get(name))
      .find((field) => field !== undefined);
}
