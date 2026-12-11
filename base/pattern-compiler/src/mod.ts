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

export { evaluatePlain } from "./plain-eval/evaluate.ts";
export {
  createPlainEvalContext,
  type IntegrityCheck,
  type PlainEvalContext,
  type PlainEvalOptions,
  type PlainRow,
  type RowLabelTable,
  type RowReadOptions,
} from "./plain-eval/rows.ts";
