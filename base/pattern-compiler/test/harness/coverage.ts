/** Entry point for applying the fixture corpus to a lowering implementation. */

import { authoringMatrix } from "./authoring-matrix.ts";
import type { FixtureCase } from "./fixtures.ts";
import { generatedPrograms } from "./generated.ts";
import {
  assertRenameReorderInvariance,
  requiredRejections,
} from "./invariance.ts";
import {
  type HarnessOptions,
  type PatternCompiler,
  runLoweringHarness,
} from "./mod.ts";
import { stdlibContexts, stdlibMatrix } from "./stdlib-matrix.ts";
import { surveyWorkloads } from "./survey.ts";
import { syntaxMatrix } from "./syntax-matrix.ts";

/** Names each corpus entry so regressions identify the construct under test. */
export function* loweringCases(): Iterable<readonly [string, FixtureCase]> {
  for (const { kinds, test } of syntaxMatrix) yield [kinds.join(", "), test];
  for (const { owner, member, test } of stdlibMatrix) {
    yield [`${owner}.${member}`, test];
  }
  for (const { exports, test } of authoringMatrix) yield [exports, test];
  yield* Object.entries(stdlibContexts);
  yield* Object.entries(requiredRejections);
  yield* Object.entries(surveyWorkloads);
  let index = 0;
  for (const test of generatedPrograms()) {
    yield [`generated program ${++index}`, test];
  }
}

/** Runs every T-PLAN-1 fixture and the rename/reorder comparison. */
export async function assertLoweringCorpus(
  compiler: PatternCompiler,
  options: HarnessOptions,
): Promise<void> {
  for (const [name, test] of loweringCases()) {
    try {
      await runLoweringHarness(test.fixture, compiler, options);
    } catch (cause) {
      throw new Error(`Lowering fixture failed for ${name}`, { cause });
    }
  }
  await assertRenameReorderInvariance(compiler, options);
}
