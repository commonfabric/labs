/** Entry point for the compiled-row pattern compiler's verification tools. */

export {
  type Available,
  hasError,
  isObsolete,
  isPending,
  isRefused,
  isSyncing,
  isUnavailable,
  type Unavailable,
  unavailable,
  type UnavailableReason,
} from "@commonfabric/pattern-language";
export { utf8Compare as compareCodePoints } from "@commonfabric/text/utf8";

export {
  type CheckDiagnostic,
  checkPattern,
  type CheckPosition,
  type PatternCheckResult,
} from "./check/mod.ts";

export * from "./plan/mod.ts";
export type { UnavailableReason as PlanUnavailableReason } from "./plan/schema.ts";

export { evaluatePlain } from "./plain-eval/evaluate.ts";
export { evaluatePlainSource } from "./plain-eval/source.ts";
export {
  createPlainEvalContext,
  type IntegrityCheck,
  type PlainEvalContext,
  type PlainEvalOptions,
  type PlainRow,
  type RowLabelTable,
  type RowReadOptions,
} from "./plain-eval/rows.ts";

export {
  type CompiledPattern,
  compilePattern,
  type CompilePatternOptions,
  type CompilePatternResult,
  compilePatternSource,
  type CompileWork,
  type RejectedPattern,
} from "./lower/mod.ts";
export {
  type HandlerLowerContext,
  lowerHandlers,
} from "./lower/handlers/mod.ts";

export * from "./flow/abi.ts";
export * from "./flow/mod.ts";
