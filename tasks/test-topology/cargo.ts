/**
 * The suites that need Cargo: the runtime's Rust tests in `runtime/core`, and
 * the CI library's tests of its Rust support, which build and run a fixture
 * workspace of their own.
 *
 * The runtime's tests are one suite over every package of the workspace.
 * Two more suites run what that one cannot: the tests marked `#[ignore]`
 * that are meant to run in continuous integration, and the harness's fault
 * tests, which need a feature turned on. Every batch of every suite selects
 * the whole workspace, so each builds each dependency with the features
 * `cargo test --workspace` turns on, and the fault tests build again only
 * what that feature reaches. The runtime's checks, its formatting, lints,
 * WebAssembly builds and Python checks among them, are checks of suites of
 * their own.
 */

import {
  type CargoCrate,
  cargoCrates,
  cargoSuite,
  type CargoTarget,
  cargoTargets,
  crateReach,
  featuresOff,
  sourceReads,
} from "@commonfabric/ci/cargo";
import type { CoverageMember } from "@commonfabric/ci/repository";
import {
  type Check,
  commandSuite,
  fileSuite,
  type MeasuredSet,
  type ReachedBy,
  type Suite,
} from "@commonfabric/ci/suite";
import { existsSync } from "@std/fs/exists";
import { walk } from "@std/fs/walk";
import * as path from "@std/path";
import { isTrackedSourcePath } from "../coverage-paths.ts";
import { filesIn } from "./deno-task.ts";
import { memberScope } from "./unit.ts";

/** Where the CI library keeps its tests that drive Cargo. */
const LIBRARY_TESTS = "base/ci/test/cargo";

/** The runtime's Cargo workspace. */
export const CORE = "runtime/core";

/**
 * The crates whose code is all for wasm32. The host's build of such a crate,
 * which is what a lane's tests run and measure, holds none of it, so no
 * measured set can hold it, and its lines are owed in the figures.
 */
const WASM_ONLY_CRATES: readonly string[] = [`${CORE}/wasm`];

/** A file of the runtime's workspace, repository-relative. */
const core = (file: string) => `${CORE}/${file}`;

/** The harness test that drives the Fabric provider through `cf`. */
const FABRIC = core("harness/cf-harness/tests/fabric.rs");

/** The harness test that builds a release of the harness. */
const RELEASE = core("harness/cf-harness/tests/release.rs");

/**
 * The harness's targets that test something more where the feature
 * `faults` builds it with defects: one that requires it, and two that run
 * without it too.
 */
const FAULTS = [
  core("harness/cf-harness/src/lib.rs"),
  core("harness/cf-harness/tests/faults.rs"),
  core("harness/cf-harness/tests/providers.rs"),
];

/**
 * The test of the harness's own time, which needs the `faults` feature too.
 * It holds the harness to leaving out the time it waits on its services, and
 * where other tests share the processors, waking from each wait takes time
 * the harness then counts, so it runs with nothing beside it.
 */
const CLOCK = core("harness/cf-harness/tests/clock.rs");

/** The exec test that reads the Topics scale fixtures. */
const TOPICS_SCALE = core("exec/tests/topics_scale.rs");

/**
 * The crates whose integration tests a change to the crate does not make
 * mandatory, because running them all takes a lane more than a minute. The
 * score chooses among them, and `deno task test-gap` lists those it leaves
 * out. The integration tests of any other crate take at most half a minute.
 */
const SLOW_CRATES: readonly string[] = [
  "cf",
  "compiler",
  "exec",
  "harness/cf-harness",
  "server",
  "store",
  "workloads",
].map(core);

/**
 * What makes the integration tests of a crate mandatory beside the crate's
 * own files, by the crate. The plan generator's tests are the tests of other
 * crates: they hold the verifier to rejecting each kind of invalid plan, and
 * compare the reference interpreter with the executor. The generator also
 * reads the operations it has to generate from the source declaring them.
 */
const TESTED_FROM: ReadonlyMap<string, ReachedBy> = new Map([
  [core("testgen"), [
    core("verify/"),
    core("reference/"),
    core("ir/src/plan/function.rs"),
  ]],
]);

/** What every suite of the runtime's tests shares. */
const RUNTIME = {
  needs: ["deno", "cargo"],
  workspace: CORE,
  records: { kind: "unit", scope: memberScope(CORE) },
  cargoArgs: ["--locked"],
} as const;

/** The build of `cf`, which the Fabric test starts beside the harness. */
const CF = {
  bins: ["cf"],
  packages: ["commonfabric-core-cf"],
  for: [FABRIC],
};

/**
 * The directory of the crate holding `unit`, repository-relative: the
 * nearest directory above it holding a manifest.
 */
function crateOf(root: string, unit: string): string {
  for (let dir = path.dirname(unit); dir !== "."; dir = path.dirname(dir)) {
    if (existsSync(path.join(root, dir, "Cargo.toml"))) return dir;
  }
  throw new Error(`no crate holds ${unit}`);
}

/** The runtime's crates, each the directory holding one, and their targets. */
async function crates(root: string): Promise<Map<string, CargoTarget[]>> {
  const targets = await cargoTargets(root, CORE);
  return Map.groupBy(targets, ({ unit }) => crateOf(root, unit));
}

/**
 * The runtime's crates as coverage members, each over the Rust files the
 * figures count in its own directory, and recorded under the workspace's
 * scope. A crate's directory may also hold TypeScript, which its tests do
 * not run, so the member lists its Rust files rather than its directory. A
 * tree without the runtime's workspace has none.
 */
export async function crateMembers(root: string): Promise<CoverageMember[]> {
  if (!existsSync(path.join(root, CORE, "Cargo.toml"))) return [];
  const names = [...(await crates(root)).keys()];
  return await Promise.all(names.map(async (name) => {
    const nested = names.filter((other) => other.startsWith(`${name}/`));
    const files = await Array.fromAsync(
      walk(path.join(root, name), {
        exts: [".rs"],
        includeDirs: false,
        skip: [/[\\/]target$/],
      }),
    );
    return {
      name,
      scope: memberScope(CORE),
      sources: files.map((file) => path.relative(root, file.path))
        .filter((file) =>
          isTrackedSourcePath(file) &&
          !nested.some((other) => file.startsWith(`${other}/`))
        ).sort(),
    };
  }));
}

/**
 * What makes every test of each integration test of `crates` mandatory, by
 * the target's unit, but for the crates that {@link SLOW_CRATES} names: a file
 * of the crate, a file of the target that is outside the crate, and what
 * {@link TESTED_FROM} adds. A Markdown file reaches none of them, and neither
 * does an example, a benchmark or the root file of another integration test,
 * since no other target is built from those.
 *
 * @throws where a constant here names a directory that holds no crate.
 */
function integrationReach(
  crates: ReadonlyMap<string, readonly CargoTarget[]>,
): Map<string, ReachedBy> {
  for (const crate of [...SLOW_CRATES, ...TESTED_FROM.keys()]) {
    if (!crates.has(crate)) throw new Error(`${crate} holds no crate`);
  }
  return new Map(
    [...crates].filter(([crate]) => !SLOW_CRATES.includes(crate))
      .flatMap(([crate, targets]) =>
        targets.filter(({ kind }) => kind === "test").map((target) => [
          target.unit,
          [
            `${crate}/`,
            ...target.sources.filter((file) => !file.startsWith(`${crate}/`)),
            ...TESTED_FROM.get(crate) ?? [],
            "!**/*.md",
            `!${crate}/tests/*.rs`,
            `!${crate}/examples/`,
            `!${crate}/benches/`,
          ],
        ])
      ),
  );
}

/** A check of the runtime's, run in its workspace. */
function inCore(
  name: string,
  kind: string,
  command: readonly string[],
  reachedBy: readonly string[],
  cwd = CORE,
): Check {
  return { name, kind, reachedBy, cwd, command: () => command };
}

/**
 * The pattern language's Unicode data, outside the workspace, which the
 * operation library's build script compiles in.
 */
const UNICODE_DATA = "base/pattern-language/src/unicode-data.json";

/** The arguments of a `cargo clippy` that fails on any warning. */
const clippy = (...args: string[]) => [
  "cargo",
  "clippy",
  "--locked",
  ...args,
  "--",
  "-D",
  "warnings",
];

/** The arguments that run the Deno script `script` with every permission. */
const denoRun = (script: string, ...args: string[]): [string, ...string[]] => [
  Deno.execPath(),
  "run",
  "-A",
  "--frozen",
  script,
  ...args,
];

/** The WebAssembly target the runtime's browser and sandbox builds use. */
const WASM = ["--target", "wasm32-unknown-unknown"];

/**
 * The directories a change to which reaches a build of `packages`: each
 * one's crate and every crate of the workspace it depends on, as the type
 * check is reached through the modules its files import.
 */
type Built = (...packages: string[]) => string[];

/**
 * The runtime's checks that need Cargo. Its formatting, like Deno's, is
 * reached by no path and chosen by its history; its lints by the Rust
 * files and manifests they read; its builds, like the type check, by the
 * crates they build. The lints' findings, and the size budget's and the
 * two builds' bytes, are a function of the lockfile and the toolchain as
 * well as of the code, so those reach them too.
 */
function cargoChecks(built: Built): Check[] {
  const pins = [`${CORE}/Cargo.lock`, `${CORE}/rust-toolchain.toml`];
  const linted = [`${CORE}/**/*.rs`, `${CORE}/**/Cargo.toml`, ...pins];
  return [
    inCore("cargo-fmt", "format", ["cargo", "fmt", "--all", "--check"], []),
    inCore(
      "cargo-clippy",
      "lint",
      clippy("--workspace", "--all-targets"),
      linted,
    ),
    inCore(
      "cargo-clippy-wasm",
      "lint",
      clippy("--workspace", ...WASM, "--all-targets"),
      [...linted, `${CORE}/.cargo/`],
    ),
    inCore(
      "cargo-clippy-abi-wasm",
      "lint",
      clippy(
        "--package",
        "commonfabric-core-abi",
        "--no-default-features",
        ...WASM,
        "--all-targets",
      ),
      [
        ...built("commonfabric-core-abi"),
        `${CORE}/Cargo.toml`,
        `${CORE}/.cargo/`,
        ...pins,
      ],
    ),
    // The mutant build copies the Unicode data and the tokenizer beside it.
    inCore("abi-two-builds", "gate", ["bash", "tests/two_builds/run.sh"], [
      ...built(
        "commonfabric-core-abi",
        "commonfabric-core-workloads",
        "commonfabric-core-wasm",
      ),
      ...pins,
      `${CORE}/.cargo/`,
      `${CORE}/tests/two_builds/`,
      UNICODE_DATA,
      "base/pattern-language/src/tokenizer.ts",
    ]),
    inCore(
      "wasm-abi-tests",
      "gate",
      [
        "cargo",
        "test",
        "--locked",
        "--package",
        "commonfabric-core-abi",
        "--no-default-features",
        ...WASM,
        "--lib",
      ],
      [
        ...built("commonfabric-core-abi"),
        `${CORE}/run-wasm-tests.mjs`,
        `${CORE}/.cargo/`,
      ],
    ),
    inCore(
      "wasm-library-tests",
      "gate",
      ["cargo", "test", "--locked", "--workspace", ...WASM, "--lib"],
      [...built(), `${CORE}/run-wasm-tests.mjs`, `${CORE}/.cargo/`],
    ),
    inCore(
      "cargo-targets",
      "gate",
      denoRun("base/ci/src/cargo/metadata.ts", CORE),
      [
        `${CORE}/**/Cargo.toml`,
        `${CORE}/**/tests/`,
        `${CORE}/**/src/bin/`,
        `${CORE}/**/examples/`,
        `${CORE}/**/benches/`,
        `${CORE}/**/src/lib.rs`,
        `${CORE}/**/src/main.rs`,
        "base/ci/src/cargo/manifest.ts",
        "base/ci/src/cargo/metadata.ts",
      ],
      ".",
    ),
    // The client's browser tests build a package outside the workspace, whose
    // own lockfile has to follow the dependencies of the crates it uses.
    inCore(
      "review-lockfile",
      "gate",
      [
        "cargo",
        "tree",
        "--locked",
        "--depth=0",
        "--manifest-path=../client/integration/native/Cargo.toml",
      ],
      [
        `${CORE}/**/Cargo.toml`,
        "runtime/client/integration/native/Cargo.lock",
        "runtime/client/integration/native/Cargo.toml",
        "runtime/client/src/trusted/native/Cargo.toml",
      ],
    ),
    inCore(
      "check-row-patterns",
      "gate",
      [Deno.execPath(), "task", "check-row-patterns"],
      [
        ...built("commonfabric-core-compiler"),
        "patterns/",
        "tasks/check-row-patterns.ts",
      ],
      ".",
    ),
    inCore(
      "work-limits",
      "gate",
      [Deno.execPath(), "task", "work-limits"],
      [
        ...built("commonfabric-core-server", "commonfabric-core-compiler"),
        ...pins,
        `${CORE}/Cargo.toml`,
        `${CORE}/.cargo/`,
        `${CORE}/browser-support.json`,
        "deno.jsonc",
        "deno.lock",
        "base/pattern-language/",
        "patterns/apps/topics/",
        "patterns/apps/lunch-poll/",
        "patterns/system/fabrichat/",
        "patterns/system/fabrifile/",
        "patterns/system/home/",
        "patterns/system/profile/",
        "patterns/system/proposals/",
        // Everything but the client's tests, because the script reaches most
        // of the client through its imports.
        "runtime/client/deno.jsonc",
        "runtime/client/bench/",
        "runtime/client/demo/",
        "runtime/client/integration/",
        "runtime/client/scripts/",
        "runtime/client/src/",
      ],
      ".",
    ),
    inCore(
      "compare-row-plans",
      "gate",
      [Deno.execPath(), "task", "compare-row-plans"],
      [
        ...compilerInputs(built),
        "tasks/check-row-patterns.ts",
        "tasks/compare-row-plans.ts",
        "tasks/test-topology/cargo.ts", // Names the compiler's sources.
      ],
      ".",
    ),
    inCore(
      "check-system-patterns",
      "gate",
      [Deno.execPath(), "task", "check-system-patterns"],
      [
        ...systemPatternInputs(built),
        "tasks/check-row-patterns.ts",
        "tasks/check-system-patterns.ts",
        "tasks/compare-row-plans.ts",
        "tasks/test-topology/cargo.ts", // Names the patterns' sources.
      ],
      ".",
    ),
    inCore(
      "native-compiler-agreement",
      "gate",
      denoRun("base/pattern-language/test/harness/agreement.ts"),
      [...built("commonfabric-core-compiler"), "base/pattern-language/"],
      ".",
    ),
    inCore("browser-startup-budget", "gate", [
      "bash",
      "wasm/check-browser-budget.sh",
    ], [
      ...built("commonfabric-core-wasm"),
      ...pins,
      `${CORE}/.cargo/`,
      `${CORE}/wasm/`,
      `${CORE}/check-wasm-size.sh`,
      `${CORE}/wasm-size-ceiling.txt`,
      UNICODE_DATA,
      ".github/row-binaryen/",
      // The test of collaborative editing it runs resolves its imports
      // through the root's configuration and lockfile.
      "deno.jsonc",
      "deno.lock",
    ]),
  ];
}

/**
 * Where a change reaches a build of some of the runtime's packages, given
 * its crates, or of every crate where it names none.
 */
export function builtFrom(crates: readonly CargoCrate[]): Built {
  const byPackage = new Map(crates.map((crate) => [crate.package, crate]));
  const byDirectory = new Map(crates.map((crate) => [crate.directory, crate]));
  return (...packages) => {
    const reached = new Set<string>();
    const pending = (packages.length === 0 ? crates : packages.map((name) => {
      const crate = byPackage.get(name);
      if (crate === undefined) {
        throw new Error(`the runtime's workspace has no package ${name}`);
      }
      return crate;
    })).map(({ directory }) => directory);
    for (let at = pending.pop(); at !== undefined; at = pending.pop()) {
      if (reached.has(at)) continue;
      reached.add(at);
      for (const dependency of byDirectory.get(at)?.dependsOn ?? []) {
        pending.push(dependency);
      }
    }
    return [...reached].sort().map((directory) => `${directory}/`);
  };
}

/**
 * What decides the plan that the compiler makes of a source: the crates the
 * compiler is built from, the versions it is built with, and the pattern
 * language's data and types that are compiled into it.
 */
function compilerInputs(built: Built): string[] {
  return [
    ...built("commonfabric-core-compiler"),
    `${CORE}/Cargo.toml`,
    `${CORE}/Cargo.lock`,
    `${CORE}/rust-toolchain.toml`,
    "base/pattern-language/src/",
  ];
}

/**
 * What decides whether a server saves its own patterns again at its start: the
 * patterns, the compiler, and the code that saves them. Where these are the
 * same, the plans are the installed ones, and the start saves nothing.
 */
function systemPatternInputs(built: Built): string[] {
  return [
    ...compilerInputs(built),
    `${CORE}/server/src/directory/source.rs`,
    `${CORE}/server/src/directory/system.rs`,
    `${CORE}/server/src/directory/system/`,
    `${CORE}/server/tests/system_update.rs`,
    "patterns/system/home/",
    "patterns/system/profile/",
    "patterns/system/proposals/",
  ];
}

/** {@link systemPatternInputs} of the repository at `root`. */
export async function systemPatternSources(root: string): Promise<string[]> {
  return systemPatternInputs(builtFrom(await cargoCrates(root, CORE)));
}

/** {@link compilerInputs} of the repository at `root`. */
export async function compilerSources(root: string): Promise<string[]> {
  return compilerInputs(builtFrom(await cargoCrates(root, CORE)));
}

/**
 * The runtime's checks written in Python, with binaryen's tools and
 * `wasm-tools`, which `wasm/test_layout.py` reads modules with.
 */
const PYTHON_CHECKS: readonly Check[] = [
  inCore("test-catalog", "gate", ["python3", "-B", "check-test-catalog.py"], [
    `${CORE}/check-test-catalog.py`,
    "docs/specs/compiled-row-runtime/",
    `${CORE}/**/*.rs`,
  ]),
  inCore(
    "core-python-tests",
    "gate",
    [
      "python3",
      "-B",
      "-m",
      "unittest",
      "test_results.py",
      "floors/test_check_test_catalog.py",
      "wasm/test_layout.py",
      "wasm/test_panics.py",
    ],
    [`${CORE}/*.py`, `${CORE}/floors/`, `${CORE}/wasm/*.py`],
  ),
  inCore(
    "document-control-record",
    "gate",
    ["python3", "-B", "-m", "unittest", "document_control.test_record"],
    [`${CORE}/workloads/document_control/`],
    `${CORE}/workloads`,
  ),
  inCore(
    "harness-record-examples",
    "gate",
    ["python3", "-B", "harness/records/read_examples.py"],
    [`${CORE}/harness/records/`],
  ),
];

/**
 * Every suite needing Cargo, read from the tree at `root`.
 *
 * @throws where the CI library's tests of its Rust support are missing,
 * which would take them out of the topology without a word, or where a
 * target a suite here names is missing from the workspace.
 */
export async function loadCargoSuites(root: string): Promise<Suite[]> {
  const files = await filesIn(root, LIBRARY_TESTS);
  if (files.length === 0) throw new Error(`${LIBRARY_TESTS} holds no tests`);
  const byCrate = await crates(root);
  const graph = await cargoCrates(root, CORE);
  const checks = cargoChecks(builtFrom(graph));
  const isBudget = ({ name }: Check) => name === "browser-startup-budget";
  const targets = [...byCrate.values()].flat();
  const runtime = {
    ...RUNTIME,
    reach: crateReach({
      workspace: CORE,
      crates: graph,
      targets,
      reads: (changed) =>
        sourceReads({ root, workspace: CORE, crates: graph, targets, changed }),
    }),
  };
  const named = (units: readonly string[]): CargoTarget[] =>
    units.map((unit) => {
      const target = targets.find((candidate) => candidate.unit === unit);
      if (target === undefined) {
        throw new Error(`the runtime's workspace has no target ${unit}`);
      }
      return target;
    });
  // `cargo test` builds no target missing a feature it requires.
  const builds = (target: CargoTarget) => featuresOff(target, []).length === 0;
  const built = targets.filter(builds);
  const server = built.filter(({ package: name }) =>
    name === "commonfabric-core-server"
  );
  // Each crate's lines, measured by its own targets' tests, but for a crate
  // the host's build holds none of.
  const measured: MeasuredSet[] = [...byCrate]
    .filter(([crate]) => !WASM_ONLY_CRATES.includes(crate))
    .map(([crate, own]) => ({
      member: crate,
      reachedBy: [`${crate}/`],
      units: own.filter(builds).map(({ unit }) => unit),
    })).filter(({ units }) => units.length > 0);
  return [
    fileSuite({
      id: "ci-cargo",
      needs: ["deno", "cargo"],
      parts: [{
        packageDir: "base/ci",
        flags: ["-A", "--frozen=true"],
        records: { kind: "unit", scope: memberScope("base/ci") },
        files,
      }],
    }),
    cargoSuite({
      id: "cargo",
      ...runtime,
      targets: built,
      reachedBy: integrationReach(
        Map.groupBy(built, ({ unit }) => crateOf(root, unit)),
      ),
      measured,
      builds: [
        // The server's paired worker fixtures start the harness built
        // beside them.
        {
          bins: ["cf-harness"],
          packages: ["harness-binary"],
          for: server.map(({ unit }) => unit),
        },
        CF,
      ],
      prepares: [{
        command: denoRun(
          "base/pattern-language/test/harness/topics-scale.ts",
          "--prepare",
        ),
        for: [TOPICS_SCALE],
      }],
    }),
    cargoSuite({
      id: "cargo-ignored",
      variant: "ignored",
      ...runtime,
      targets: named([FABRIC, RELEASE]),
      ignored: "only",
      builds: [CF],
    }),
    commandSuite({
      id: "cargo-checks",
      needs: ["deno", "cargo"],
      scope: memberScope(CORE),
      checks: checks.filter((check) => !isBudget(check)),
    }),
    commandSuite({
      id: "runtime-python",
      needs: ["deno", "binaryen", "wasm-tools"],
      scope: memberScope(CORE),
      checks: PYTHON_CHECKS,
    }),
    {
      ...commandSuite({
        id: "browser-budget",
        needs: ["deno", "cargo", "binaryen"],
        scope: memberScope(CORE),
        checks: checks.filter(isBudget),
      }),
      // The check runs the collaborative editing test over what it built.
      sources: [`${CORE}/wasm/collaborative.test.mjs`],
    },
    cargoSuite({
      id: "cargo-faults",
      variant: "faults",
      ...runtime,
      targets: named(FAULTS),
      features: ["harness-binary/faults"],
    }),
    cargoSuite({
      id: "cargo-clock",
      variant: "faults",
      ...runtime,
      targets: named([CLOCK]),
      features: ["harness-binary/faults"],
      jobs: 1,
    }),
  ];
}
