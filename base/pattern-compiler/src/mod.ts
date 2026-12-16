/** Plain JavaScript evaluation, binary plan codecs and permanent ID locks. */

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
