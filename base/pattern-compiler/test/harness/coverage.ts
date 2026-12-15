/** Collects the sources shared by plain evaluation and native type agreement. */

import { plainAuthoringMatrix } from "./authoring-matrix.ts";
import type { FixtureCase } from "./fixtures.ts";
import { generatedPrograms } from "./generated.ts";
import { stdlibContexts, stdlibMatrix } from "./stdlib-matrix.ts";
import { surveyWorkloads } from "./survey.ts";
import { syntaxMatrix } from "./syntax-matrix.ts";

/** Names each corpus entry so regressions identify the construct under test. */
export function* fixtureCases(): Iterable<readonly [string, FixtureCase]> {
  for (const { kinds, test } of syntaxMatrix) yield [kinds.join(", "), test];
  for (const { owner, member, test } of stdlibMatrix) {
    yield [`${owner}.${member}`, test];
  }
  for (const { exports, test } of plainAuthoringMatrix) yield [exports, test];
  yield* Object.entries(stdlibContexts);
  yield* Object.entries(surveyWorkloads);
  let index = 0;
  for (const test of generatedPrograms()) {
    yield [`generated program ${++index}`, test];
  }
}
