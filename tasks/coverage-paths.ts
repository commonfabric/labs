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

const SOURCE_EXTENSIONS = new Set([".ts", ".tsx", ".js", ".jsx", ".rs"]);

/** The Cargo workspace whose crates coverage measures. */
const RUST_WORKSPACE = "runtime/core";

/**
 * The crates of that workspace whose code is all for wasm32. The host's
 * build of such a crate, which is what a lane's tests run and measure, holds
 * none of it, so nothing counts their lines and no measured set holds them.
 */
export const WASM_ONLY_CRATES: readonly string[] = ["runtime/core/wasm"];

/**
 * The names of the directories, and of the files, nothing in which a Rust
 * crate counts: what Cargo builds, examples and benchmarks, and the build
 * script, none of which is the crate's code that its tests measure.
 */
const RUST_EXCLUDED: ReadonlySet<string> = new Set([
  "target",
  "examples",
  "benches",
  "build.rs",
]);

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
 * repository root: TypeScript, JavaScript or Rust source under a root,
 * outside tests, fixtures, and generated trees.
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

  // Only the runtime's workspace builds Rust that coverage measures, so a
  // Rust file anywhere else, such as a fixture a test compiles, is not
  // counted, and nor is a crate built only for wasm32. Nor is a module of
  // tests, `tests.rs` or `*_tests.rs`, which is to a crate what a `.test.ts`
  // file is to a package.
  if (
    path.extname(relativePath) === ".rs" &&
    (!relativePath.startsWith(`${RUST_WORKSPACE}/`) ||
      WASM_ONLY_CRATES.some((crate) => relativePath.startsWith(`${crate}/`)) ||
      parts.some((part) => RUST_EXCLUDED.has(part)) ||
      /(^|_)tests\.rs$/.test(parts.at(-1)!))
  ) {
    return false;
  }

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
 * package or `tasks` holding a JavaScript, TypeScript or Rust file, test
 * files included, since a change to a test moves what its package's figure
 * measures. A counted file's lines are charged to the same group.
 */
export function coverageGroup(relativePath: string): string | undefined {
  if (!SOURCE_EXTENSIONS.has(path.extname(relativePath))) return undefined;
  return packageDirOf(relativePath) ??
    (relativePath.startsWith("tasks/") ? "tasks" : undefined);
}

/**
 * Identifies instrumented pattern records in archived LCOV reports.
 */
export function isPatternCoverageTestName(testName: string): boolean {
  return testName === "pattern-runtime" ||
    testName.startsWith("pattern-runtime-");
}
