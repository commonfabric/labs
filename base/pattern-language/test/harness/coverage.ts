/** Collects the fixtures whose compiled form the comparison runs. */

import { allAuthoringMatrix } from "./authoring-matrix.ts";
import type { FixtureCase } from "./fixtures.ts";
import { generatedPrograms } from "./generated.ts";
import { renameAndReorderCases } from "./invariance.ts";
import { stdlibContexts, stdlibMatrix } from "./stdlib-matrix.ts";
import { syntaxMatrix } from "./syntax-matrix.ts";

/** Names each corpus entry so regressions identify the construct under test. */
export function* fixtureCases(): Iterable<readonly [string, FixtureCase]> {
  for (const { kinds, test } of syntaxMatrix) yield [kinds.join(" "), test];
  for (const { owner, member, test } of stdlibMatrix) {
    yield [`${owner}.${member}`, test];
  }
  for (const { exports, test } of allAuthoringMatrix) yield [exports, test];
  yield* Object.entries(stdlibContexts);
  let index = 0;
  for (const test of generatedPrograms()) {
    yield [`branch program ${++index}`, test];
  }
  yield* renameAndReorderCases();
}
