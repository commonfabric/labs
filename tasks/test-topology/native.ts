/**
 * The tests that start the runtime's native binaries or its browser build,
 * and the pattern tests `cf test` runs. Each builds what it needs from this
 * checkout, in Cargo's debug profile, unless `CF_TEST_BIN_DIR` names
 * prebuilt binaries, so a lane runs them with a Rust toolchain and nothing
 * built beforehand.
 */

import { cargoCrates } from "@commonfabric/ci/cargo";
import {
  type Check,
  commandSuite,
  type FilePart,
  fileSuite,
  reachedByChange,
  type Suite,
} from "@commonfabric/ci/suite";
import { shuffleSeed } from "@commonfabric/test-support/shuffle";
import { repositoryFiles } from "../repository-files.ts";
import { builtFrom, CORE } from "./cargo.ts";
import { DENO_TEST_FILE } from "./deno-task.ts";
import { memberScope } from "./unit.ts";

/**
 * Each group of such tests: `packageDir` is where `deno test` runs them,
 * `scope` the directory whose records scope they are kept under where that is
 * not `packageDir`, and `tests` the tests, each a file, a directory ending in
 * `/` holding every test file under it, or a pattern every file it matches.
 */
const PARTS: readonly {
  packageDir: string;
  scope?: string;
  tests: readonly (string | RegExp)[];
}[] = [
  {
    packageDir: "base/pattern-language",
    tests: [
      "base/pattern-language/test/table-parity.test.ts",
      "base/pattern-language/test/harness/",
    ],
  },
  {
    packageDir: "runtime/client",
    tests: ["runtime/client/"],
  },
  {
    packageDir: "runtime/shell",
    tests: [
      "runtime/shell/test/row-assets.test.ts",
      "runtime/shell/test/row-auth-browser.test.ts",
      "runtime/shell/test/row-entry.test.ts",
      "runtime/shell/test/row-history-scrubber.test.ts",
      "runtime/shell/test/row-host-browser.test.ts",
      "runtime/shell/test/row-shell-browser.test.ts",
      "runtime/shell/test/row-shell-live.test.ts",
    ],
  },
  {
    packageDir: "runtime/state-inspector",
    tests: ["runtime/state-inspector/row/"],
  },
  {
    packageDir: "runtime/fuse",
    tests: ["runtime/fuse/row-mount/live.test.ts"],
  },
  {
    packageDir: ".",
    scope: "runtime/core/workloads",
    tests: ["runtime/core/workloads/tests/"],
  },
  {
    packageDir: ".",
    scope: "patterns",
    tests: [
      /^patterns\/showcase\/.*\.test\.mts$/,
    ],
  },
];

/** The tests that drive WebKit as well as Chrome. */
const WEBKIT = [
  "runtime/client/src/guest/t-client-16.browser.test.ts",
  "runtime/client/src/identity/device-key.browser.test.ts",
  "runtime/client/test/bindings/controls.browser.test.ts",
  "runtime/shell/test/row-entry.test.ts",
  "runtime/shell/test/row-host-browser.test.ts",
];

/**
 * The tests that start the compiler and compare what it says with a record or
 * with the declarations of the pattern language, and the paths that each reads
 * besides the sources of the compiler. A change to those sources reaches both.
 * The first test also runs the compiled programs, but a change to the executor
 * alone does not reach it.
 */
export const COMPILER_TESTS: Readonly<Record<string, readonly string[]>> = {
  "base/pattern-language/test/harness/compare.test.ts": [
    "base/pattern-language/deno.jsonc",
    "base/pattern-language/guest/",
    "base/pattern-language/src/",
    "base/pattern-language/test/harness/",
    "base/static/assets/types/",
    "patterns/apps/lunch-poll/main.tsx",
  ],
  "base/pattern-language/test/table-parity.test.ts": [
    "base/api/cfc-authoring.ts",
    "base/api/cfc.ts",
    "base/pattern-language/src/",
    "runtime/client/src/bindings/controls.ts",
    "runtime/client/src/bindings/tabs.ts",
    "runtime/client/src/render/sinks.ts",
    "runtime/ui/src/v2/row-components.ts",
  ],
};

/**
 * The directories of the message, address and identity vectors that the Rust
 * and TypeScript implementations share, and the tests here that read each. A
 * change to a vector reaches them.
 */
export const VECTOR_TESTS: Readonly<Record<string, readonly string[]>> = {
  "runtime/core/abi/vectors/": [
    "runtime/client/conformance/vectors.test.ts",
    "runtime/client/src/address/address.test.ts",
    "runtime/client/src/driver/vectors.test.ts",
    "runtime/client/src/protocol/codec.test.ts",
    "runtime/client/src/protocol/describe.test.ts",
    "runtime/client/src/protocol/resolve.test.ts",
    "runtime/client/test/identity/handshake.test.ts",
    "runtime/client/test/protocol/session.test.ts",
    "runtime/client/test/trusted/interaction.test.ts",
  ],
  "runtime/core/identity/tests/vectors/": [
    "runtime/client/conformance/vectors.test.ts",
    "runtime/client/src/identity/delegation.test.ts",
    "runtime/client/src/identity/device-key.test.ts",
    "runtime/client/src/identity/releases.test.ts",
    "runtime/client/test/identity/earlier-records.test.ts",
    "runtime/client/test/protocol/jose.test.ts",
    "runtime/client/test/trusted/review.test.ts",
  ],
};

/** The test of the harness console, which its own task builds for. */
const HARNESS_CONSOLE = "runtime/harness-console/test/console.browser.test.ts";

/** The pattern test of the mail workload, which `cf test` runs. */
const MAIL = "runtime/core/workloads/mail/main.test.ts";

/** The test of collaborative editing the browser budget's check runs. */
const COLLABORATIVE = "runtime/core/wasm/collaborative.test.mjs";

/** Whether `file` is one of a part's tests. */
function holds(tests: readonly (string | RegExp)[], file: string): boolean {
  return DENO_TEST_FILE.test(file) &&
    tests.some((entry) =>
      typeof entry !== "string"
        ? entry.test(file)
        : entry.endsWith("/")
        ? file.startsWith(entry)
        : file === entry
    );
}

/** Whether `file` is a pattern test, which `cf test` runs. */
function patternTest(file: string): boolean {
  return file.startsWith("patterns/") && /\.test\.tsx?$/.test(file);
}

/**
 * Whether `file`, repository-relative, is a test this module's suites run,
 * or one a check here or in `./cargo.ts` runs, which the package's own
 * suite therefore leaves out.
 */
export function nativeTest(file: string): boolean {
  return patternTest(file) ||
    [HARNESS_CONSOLE, MAIL, COLLABORATIVE].includes(file) ||
    PARTS.some(({ tests }) => holds(tests, file));
}

/** The part of each package holding some of `files`. */
function partsOf(files: readonly string[]): FilePart[] {
  return PARTS.flatMap(({ packageDir, scope, tests }) => {
    const held = files.filter((file) => holds(tests, file));
    return held.length === 0 ? [] : [{
      packageDir,
      flags: ["-A", "--frozen=true"],
      records: { kind: "unit", scope: memberScope(scope ?? packageDir) },
      files: held,
    }];
  });
}

/** The command that runs the pattern test `file` with `cf`. */
const cfTest = (file: string) => () => [
  "bin/cf",
  "test",
  file,
  "--seed",
  String(shuffleSeed()),
];

/** The checks that run a test through the command its package gives it. */
const CHECKS: readonly Check[] = [
  {
    name: "harness-console-browser",
    kind: "browser",
    reachedBy: ["runtime/harness-console/", "runtime/core/harness/"],
    cwd: "runtime/harness-console",
    command: () => [Deno.execPath(), "task", "console-browser-test"],
  },
  {
    name: "workloads-mail-pattern",
    kind: "pattern",
    reachedBy: ["runtime/core/workloads/mail/"],
    command: cfTest(MAIL),
  },
];

/** Every suite of tests that need the runtime built. */
export async function loadNativeSuites(root: string): Promise<Suite[]> {
  const files = await repositoryFiles(root);
  const built = builtFrom(await cargoCrates(root, CORE));
  const compiler = built("commonfabric-core-compiler");
  return [
    {
      ...fileSuite({
        id: "native",
        needs: ["deno", "browser", "cargo", "binaryen"],
        parts: partsOf(files.filter((file) => !WEBKIT.includes(file))),
      }),
      unitsForChange: (changed) => [
        ...Object.entries(COMPILER_TESTS)
          .filter(([, paths]) =>
            reachedByChange([...compiler, ...paths], changed)
          )
          .map(([test]) => test),
        ...Object.entries(VECTOR_TESTS)
          .filter(([directory]) => reachedByChange([directory], changed))
          .flatMap(([, tests]) => tests),
      ],
    },
    fileSuite({
      id: "native-webkit",
      needs: ["deno", "browser", "cargo", "binaryen", "webkit"],
      parts: partsOf(files.filter((file) => WEBKIT.includes(file))),
    }),
    commandSuite({
      id: "patterns",
      needs: ["deno", "cargo"],
      scope: "patterns",
      // Each test is a unit of its own, which a change to its file reaches.
      checks: files.filter(patternTest).map((name) => ({
        name,
        kind: "pattern",
        reachedBy: [],
        command: cfTest(name),
      })),
    }),
    {
      ...commandSuite({
        id: "native-checks",
        needs: ["deno", "browser", "cargo"],
        scope: memberScope("runtime/core"),
        checks: CHECKS,
      }),
      sources: [HARNESS_CONSOLE, MAIL],
    },
  ];
}
