/**
 * Which paths of this repository the coverage figures count, which group a
 * path's figure is, and which LCOV test names an instrumenting producer of
 * this repository writes. Every rule here is a function of the path or name
 * alone, and this module loads neither the runner nor TypeScript, because the
 * conversion every test job runs under a narrow permission envelope reads it.
 * `LABS.coverage.sources` in `tasks/ci-repository.ts` assembles this
 * repository's coverage sources from these rules, and states `owes()` itself.
 */

import * as path from "@std/path";
import { PACKAGE_ROOTS, packageDirOf } from "./package-layout.ts";

/** The directories every counted file lies under. */
export const COVERAGE_ROOTS: readonly string[] = [...PACKAGE_ROOTS, "tasks"];

const SOURCE_EXTENSIONS = new Set([".ts", ".tsx", ".js", ".jsx"]);

/**
 * The names of the directories nothing below which is counted, wherever they
 * lie: tests, fixtures, integration trees, and what a build, a coverage run,
 * or a dependency install writes.
 */
export const EXCLUDED_DIRECTORIES: ReadonlySet<string> = new Set([
  ".cache",
  "build",
  "coverage",
  "dist",
  "fixtures",
  "integration",
  "node_modules",
  "test",
  "tests",
]);

const EXCLUDED_RELATIVE_PREFIXES = [
  "runtime/generated-patterns/integration/",
  "patterns/dev/factory-outputs/",
  "base/static/assets/",
];

const EXCLUDED_FILE_SUFFIXES = [
  // The configuration the browser test runner reads for a package's
  // `*.browser.test.ts` files: test setup rather than source.
  "/deno-web-test.config.ts",
  ".bench.ts",
  ".bench.tsx",
  ".d.ts",
  ".spec.ts",
  ".spec.tsx",
  ".test.ts",
  ".test.tsx",
];

/**
 * Whether the figures charge for `relativePath`, a path relative to the
 * repository root: TypeScript or JavaScript source under a root, outside
 * tests, fixtures, and generated trees.
 */
export function isTrackedSourcePath(relativePath: string): boolean {
  if (!COVERAGE_ROOTS.some((root) => relativePath.startsWith(`${root}/`))) {
    return false;
  }

  if (!SOURCE_EXTENSIONS.has(path.extname(relativePath))) return false;

  if (EXCLUDED_FILE_SUFFIXES.some((suffix) => relativePath.endsWith(suffix))) {
    return false;
  }

  if (
    EXCLUDED_RELATIVE_PREFIXES.some((prefix) => relativePath.startsWith(prefix))
  ) {
    return false;
  }

  const parts = relativePath.split("/");

  // An iframe pattern's guest bundle, a `guest.js` below a directory under
  // `patterns` whose name starts `iframe-`, is generated from the guest's
  // source, which is what the figures count.
  if (
    parts[0] === "patterns" && parts.at(-1) === "guest.js" &&
    parts.slice(1, -1).some((part) => part.startsWith("iframe-"))
  ) {
    return false;
  }

  return !parts.some((part) => EXCLUDED_DIRECTORIES.has(part));
}

/**
 * The source group whose figure a change to `relativePath` moves: the
 * package or `tasks` holding a JavaScript or TypeScript file, test files
 * included, since a change to a test moves what its package's figure
 * measures. A counted file's lines are charged to the same group.
 */
export function coverageGroup(relativePath: string): string | undefined {
  if (!SOURCE_EXTENSIONS.has(path.extname(relativePath))) return undefined;
  return packageDirOf(relativePath) ??
    (relativePath.startsWith("tasks/") ? "tasks" : undefined);
}

/**
 * Whether `testName`, an LCOV record's `TN:` name, says the pattern
 * runtime's instrumentation wrote the record: the runner's
 * `PATTERN_COVERAGE_TEST_NAME`, alone or followed by a hyphen and the path
 * that collected it. It repeats the runner's constant rather than importing
 * it, which would bring the runner's module graph into every script that
 * reads a report; `coverage-metrics.test.ts` reads the runner's writer's
 * records to keep the two equal.
 */
export function isPatternCoverageTestName(testName: string): boolean {
  return testName === "pattern-runtime" ||
    testName.startsWith("pattern-runtime-");
}
