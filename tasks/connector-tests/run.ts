/** Runs Cell connector tests in the test process selected by the integration task. */

import { parseArgs } from "@std/cli/parse-args";
import { compileTestPatterns, runTests } from "./test-runner.ts";

const { root, _, "compile-only": compile } = parseArgs(Deno.args, {
  string: ["root"],
  boolean: ["compile-only"],
});
const files = _.map(String);
if (!root || !files.length) {
  throw new Error("Expected a root and connector tests");
}
Deno.exitCode = compile
  ? Number((await compileTestPatterns(files, { root })).failed.length > 0)
  : Number((await runTests(files, { root })).failed > 0);
