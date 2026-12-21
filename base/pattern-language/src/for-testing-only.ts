/** Search fixtures and independent plan checks for tests and benchmarks. */

export { createEmbedReference as createEmbedForTestingOnly } from "./search.ts";
export { tokenize as tokenizeForTestingOnly } from "./tokenizer.ts";

export {
  createPlanLock as createPlanLockForTestingOnly,
  decodeExecutablePlan as decodeExecutablePlanForTestingOnly,
  encodeExecutablePlan as encodeExecutablePlanForTestingOnly,
  type ExecutablePlan,
  parsePlanLock as parsePlanLockForTestingOnly,
  serializePlanLock as serializePlanLockForTestingOnly,
} from "../test/plan/mod.ts";
