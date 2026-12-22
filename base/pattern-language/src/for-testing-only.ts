/** Search fixtures and plan locks for tests and benchmarks. */

export { createEmbedReference as createEmbedForTestingOnly } from "./search.ts";
export { tokenize as tokenizeForTestingOnly } from "./tokenizer.ts";

export {
  emptyPlanLock as emptyPlanLockForTestingOnly,
  type PlanLock,
} from "../test/plan/lock.ts";
