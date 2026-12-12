/** The shared lowering entry points for derived expressions and handler bodies. */

import type ts from "typescript";

import type { Body } from "../../check/symbols.ts";
import type { Function as PlanFunction } from "../../plan/schema.ts";
import { buildFunction, type FunctionOptions } from "./body.ts";
import {
  type ExpressionLowerContext,
  type LowerDiagnostic,
  LoweringError,
  type LowerResult,
} from "./context.ts";
import { buildQuery, type LoweredQuery, type QueryOptions } from "./query.ts";

export type { FunctionOptions } from "./body.ts";
export type {
  ExpressionInput,
  ExpressionLowerContext,
  FieldBinding,
  LowerDiagnostic,
  LowerResult,
  PatternBinding,
  RelationBinding,
} from "./context.ts";
export type { LoweredQuery, QueryOptions } from "./query.ts";

/** Builds a verified-shape body for a checked helper, predicate, or handler. */
export function lowerFunction(
  context: ExpressionLowerContext,
  body: Body,
  options?: FunctionOptions,
): LowerResult<PlanFunction> {
  return capture(() => buildFunction(context, body, options));
}

/** Builds and registers the query for a checked derived value. */
export function lowerQuery(
  context: ExpressionLowerContext,
  expression: ts.Expression | ts.VariableDeclaration,
  options: QueryOptions = {},
): LowerResult<LoweredQuery> {
  return capture((diagnostics) =>
    buildQuery(context, expression, diagnostics, options)
  );
}

/** Turns a lowering refusal into the result the caller can report. */
function capture<T>(
  run: (diagnostics: LowerDiagnostic[]) => T,
): LowerResult<T> {
  const diagnostics: LowerDiagnostic[] = [];
  try {
    return { value: run(diagnostics), diagnostics };
  } catch (error) {
    if (!(error instanceof LoweringError)) throw error;
    return {
      value: undefined,
      diagnostics: [...diagnostics, error.diagnostic],
    };
  }
}
