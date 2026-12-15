import { assertEquals, assertRejects } from "@std/assert";
import { expect } from "@std/expect";
import type { ResultLine } from "@commonfabric/test-support/records";
import { test } from "@commonfabric/test-support/test";
import {
  ALL_PACKAGES,
  filteredTestCommand,
  findIntegrationTestFiles,
  type IntegrationHost,
  integrationTestDir,
  type PackageOutcome,
  runCommand,
  runFilteredIntegration,
  runIntegration,
  runPackageIntegration,
  selectIntegrationTestFiles,
} from "./integration.ts";
import type { RunRecording } from "@commonfabric/ci/records-local";
test("selectIntegrationTestFiles keeps .test.ts files matching the filter", () => {
  const files = [
    "home-profile.test.ts",
    "counter.test.ts",
    "home-dashboard.test.ts",
    "README.md",
  ];
  assertEquals(selectIntegrationTestFiles(files, "home"), [
    "home-dashboard.test.ts",
    "home-profile.test.ts",
  ]);
});

test("selectIntegrationTestFiles matches a single file by name", () => {
  const files = ["home-profile.test.ts", "counter.test.ts"];
  assertEquals(selectIntegrationTestFiles(files, "home-profile"), [
    "home-profile.test.ts",
  ]);
});

test("selectIntegrationTestFiles prefers an exact filename match", () => {
  const files = ["counter.test.ts", "nested-counter.test.ts"];
  assertEquals(selectIntegrationTestFiles(files, "counter"), [
    "counter.test.ts",
  ]);
  assertEquals(selectIntegrationTestFiles(files, "counter.test.ts"), [
    "counter.test.ts",
  ]);
});

test("selectIntegrationTestFiles returns empty when nothing matches", () => {
  assertEquals(
    selectIntegrationTestFiles(["counter.test.ts"], "nonexistent"),
    [],
  );
});

test("selectIntegrationTestFiles ignores non-test files containing the filter", () => {
  assertEquals(
    selectIntegrationTestFiles(
      ["home.ts", "home.test.ts", "home.test.tsx", "home.txt"],
      "home",
    ),
    ["home.test.ts"],
  );
});

test("selectIntegrationTestFiles sorts the results", () => {
  assertEquals(
    selectIntegrationTestFiles(["b.test.ts", "a.test.ts"], ".test.ts"),
    ["a.test.ts", "b.test.ts"],
  );
});

test("integrationTestDir points generated-patterns at its patterns subdir", () => {
  assertEquals(
    integrationTestDir("generated-patterns"),
    "integration/patterns",
  );
});

test("integrationTestDir defaults to the integration directory", () => {
  assertEquals(integrationTestDir("patterns"), "integration");
  assertEquals(integrationTestDir("row-client"), "integration");
  assertEquals(integrationTestDir("shell"), "test");
});

test("findIntegrationTestFiles reads one level deep and filters by name", async () => {
  const dir = await Deno.makeTempDir();
  try {
    await Deno.writeTextFile(`${dir}/home-profile.test.ts`, "");
    await Deno.writeTextFile(`${dir}/counter.test.ts`, "");
    await Deno.writeTextFile(`${dir}/notes.txt`, "");
    // A nested directory and the test file inside it are not descended into.
    await Deno.mkdir(`${dir}/reload`);
    await Deno.writeTextFile(`${dir}/reload/home-reload.test.ts`, "");

    assertEquals(await findIntegrationTestFiles(dir, "home"), [
      "home-profile.test.ts",
    ]);
    assertEquals(await findIntegrationTestFiles(dir, ""), [
      "counter.test.ts",
      "home-profile.test.ts",
    ]);
    assertEquals(await findIntegrationTestFiles(dir, "nope"), []);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

test("findIntegrationTestFiles returns empty for a missing directory", async () => {
  const dir = await Deno.makeTempDir();
  try {
    assertEquals(await findIntegrationTestFiles(`${dir}/missing`, "home"), []);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

test("findIntegrationTestFiles rethrows errors other than a missing directory", async () => {
  const file = await Deno.makeTempFile();
  try {
    // Reading a file as a directory raises NotADirectory, not NotFound.
    await assertRejects(() => findIntegrationTestFiles(file, "home"));
  } finally {
    await Deno.remove(file);
  }
});

test("filteredTestCommand passes files as explicit paths under relDir", () => {
  assertEquals(
    filteredTestCommand(
      "row-client",
      "integration",
      ["a.test.ts", "b.test.ts"],
      20260922,
    ),
    [
      "deno",
      "test",
      "--no-check",
      "-A",
      "--shuffle=20260922",
      "./integration/a.test.ts",
      "./integration/b.test.ts",
    ],
  );
});

test("filteredTestCommand uses the generated-patterns subdir and flags", () => {
  assertEquals(
    filteredTestCommand(
      "generated-patterns",
      "integration/patterns",
      ["simple-counter.test.ts"],
      20260922,
    ),
    [
      "deno",
      "test",
      "--no-check",
      "-A",
      "--shuffle=20260922",
      "--trace-leaks",
      "--parallel",
      "./integration/patterns/simple-counter.test.ts",
    ],
  );
});

test("runFilteredIntegration fails without running when no file matches", async () => {
  const pkgDir = await Deno.makeTempDir();
  try {
    await Deno.mkdir(`${pkgDir}/integration`);
    await Deno.writeTextFile(`${pkgDir}/integration/counter.test.ts`, "");
    let ran = false;
    const result = await runFilteredIntegration(
      "row-client",
      pkgDir,
      {},
      "no-such-test",
      0,
      () => {
        ran = true;
        return Promise.resolve({ success: true, code: 0 });
      },
    );
    assertEquals(result, { success: false, code: 1 });
    assertEquals(ran, false);
  } finally {
    await Deno.remove(pkgDir, { recursive: true });
  }
});

test("runFilteredIntegration runs deno test with the matching explicit paths", async () => {
  const pkgDir = await Deno.makeTempDir();
  try {
    await Deno.mkdir(`${pkgDir}/integration`);
    await Deno.writeTextFile(`${pkgDir}/integration/home-profile.test.ts`, "");
    await Deno.writeTextFile(`${pkgDir}/integration/counter.test.ts`, "");
    let captured: { cmd: string[]; cwd?: string } | undefined;
    const result = await runFilteredIntegration(
      "row-client",
      pkgDir,
      { LOG_LEVEL: "warn" },
      "home-profile",
      20260922,
      (cmd, options) => {
        captured = { cmd, cwd: options?.cwd };
        return Promise.resolve({ success: true, code: 0 });
      },
    );
    assertEquals(result, { success: true, code: 0 });
    assertEquals(captured?.cwd, pkgDir);
    assertEquals(captured?.cmd, [
      "deno",
      "test",
      "--no-check",
      "-A",
      "--shuffle=20260922",
      "./integration/home-profile.test.ts",
    ]);
  } finally {
    await Deno.remove(pkgDir, { recursive: true });
  }
});

test("runFilteredIntegration uses the generated-patterns subdir", async () => {
  const pkgDir = await Deno.makeTempDir();
  try {
    await Deno.mkdir(`${pkgDir}/integration/patterns`, { recursive: true });
    await Deno.writeTextFile(
      `${pkgDir}/integration/patterns/simple-counter.test.ts`,
      "",
    );
    let captured: string[] | undefined;
    await runFilteredIntegration(
      "generated-patterns",
      pkgDir,
      {},
      "simple-counter",
      42,
      (cmd) => {
        captured = cmd;
        return Promise.resolve({ success: true, code: 0 });
      },
    );
    assertEquals(captured, [
      "deno",
      "test",
      "--no-check",
      "-A",
      "--shuffle=42",
      "--trace-leaks",
      "--parallel",
      "./integration/patterns/simple-counter.test.ts",
    ]);
  } finally {
    await Deno.remove(pkgDir, { recursive: true });
  }
});

type CommandResult = Awaited<ReturnType<typeof runCommand>>;
type CommandOptions = NonNullable<Parameters<typeof runCommand>[1]>;

/** A command a stand-in host was asked to run. */
interface Ran {
  cmd: string[];
  options: CommandOptions;
}

/** A stand-in for the process a run happens in, and what the run did to it. */
interface FakeHost {
  host: IntegrationHost;
  ran: Ran[];

  /** The process environment, as the run left it. */
  env: Map<string, string>;

  /** The recordings the run finished. */
  finished: RunRecording[];
}

/**
 * A host whose working directory is `cwd`, whose environment holds `env`,
 * and whose commands answer as `run` says, succeeding where it says nothing.
 * Its shuffle seed is 7.
 */
function fakeHost(options: {
  cwd?: string;
  env?: Record<string, string>;
  run?: (
    cmd: string[],
    options: CommandOptions,
  ) => CommandResult | undefined | Promise<CommandResult | undefined>;
  recording?: RunRecording;
} = {}): FakeHost {
  const ran: Ran[] = [];
  const env = new Map(Object.entries(options.env ?? {}));
  const finished: RunRecording[] = [];
  const host: IntegrationHost = {
    cwd: () => options.cwd ?? "/repo",
    env: {
      get: (name) => env.get(name),
      set: (name, value) => {
        env.set(name, value);
      },
    },
    run: async (cmd, runOptions = {}) => {
      ran.push({ cmd, options: runOptions });
      return await options.run?.(cmd, runOptions) ?? { success: true, code: 0 };
    },
    pinShuffleSeed: () => 7,
    startRecording: () => Promise.resolve(options.recording ?? { mode: "off" }),
    finishRecording: (recording) => {
      finished.push(recording);
      return Promise.resolve();
    },
  };
  return { host, ran, env, finished };
}

/** Runs `fn` with the console's lines captured rather than printed. */
async function capturing<T>(
  fn: () => Promise<T>,
): Promise<{ result: T; lines: string[] }> {
  const lines: string[] = [];
  const saved = { log: console.log, error: console.error, warn: console.warn };
  console.log = console.error = console.warn = (...values: unknown[]) => {
    lines.push(values.map(String).join(" "));
  };
  try {
    return { result: await fn(), lines };
  } finally {
    Object.assign(console, saved);
  }
}

/**
 * A temporary repository root holding an empty directory for each package
 * named, where `packageDirNamed()` looks for it, every pattern tree, and
 * `scratch`, the directory a run of its own makes.
 */
async function makeRoot(packages: readonly string[]): Promise<string> {
  const rootDir = await Deno.makeTempDir();
  await Deno.mkdir(`${rootDir}/scratch`);
  for (const pkg of packages) {
    const dir = pkg === "patterns" ? pkg : `runtime/${pkg}`;
    await Deno.mkdir(`${rootDir}/${dir}`, { recursive: true });
  }
  return rootDir;
}

/** The spool a package's command was handed to write its results into. */
function spoolOf({ options }: Ran): string {
  const spool = options.env?.CF_TEST_RECORDS_DIR;
  if (spool === undefined) throw new Error("the command names no spool");
  return spool;
}

/** The names of the entries `dir` holds, sorted. */
async function entriesOf(dir: string): Promise<string[]> {
  return (await Array.fromAsync(Deno.readDir(dir)))
    .map((entry) => entry.name)
    .sort();
}

/** Runs `pkg`'s integration tests from `rootDir` on `fake`. */
function runPackage(
  pkg: string,
  rootDir: string,
  fake: FakeHost,
  extra: { filter?: string; records?: boolean } = {},
): Promise<PackageOutcome> {
  return runPackageIntegration(pkg, {
    rootDir,
    scratch: `${rootDir}/scratch`,
    seed: 7,
    host: fake.host,
    ...extra,
  });
}

test("runPackageIntegration returns false when a filtered run matches nothing", async () => {
  const rootDir = await makeRoot(["row-client"]);
  try {
    await Deno.mkdir(`${rootDir}/runtime/row-client/integration`);
    await Deno.writeTextFile(
      `${rootDir}/runtime/row-client/integration/counter.test.ts`,
      "",
    );
    const fake = fakeHost();
    const { result } = await capturing(() =>
      runPackage("row-client", rootDir, fake, { filter: "no-such-test" })
    );
    expect(result).toEqual({ success: false, code: 1, tests: [] });
    expect(fake.ran).toEqual([]);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

test("runPackageIntegration runs a matching filtered test with the run's seed", async () => {
  const rootDir = await makeRoot(["row-client"]);
  try {
    await Deno.mkdir(`${rootDir}/runtime/row-client/integration`);
    await Deno.writeTextFile(
      `${rootDir}/runtime/row-client/integration/counter.test.ts`,
      "",
    );
    const fake = fakeHost();
    await capturing(() =>
      runPackage("row-client", rootDir, fake, { filter: "counter" })
    );
    expect(fake.ran.map(({ cmd }) => cmd)).toEqual([[
      "deno",
      "test",
      "--no-check",
      "-A",
      "--shuffle=7",
      "./integration/counter.test.ts",
    ]]);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

/**
 * A host whose package command writes `lines` into the spool it is handed,
 * as one test file's results, or writes nothing for no `lines`, and fails.
 */
function reportingHost(
  lines?: readonly ResultLine[],
  env: Record<string, string> = {},
): FakeHost {
  return fakeHost({
    env,
    run: async (cmd, options) => {
      if (lines !== undefined) {
        await Deno.writeTextFile(
          `${spoolOf({ cmd, options })}/results-counter.ndjson`,
          lines.map((line) => JSON.stringify(line) + "\n").join(""),
        );
      }
      return { success: false, code: 1 };
    },
  });
}

/** One results line for `name` in the runner's counter test file. */
function counterResult(
  name: string,
  fields: Partial<ResultLine> = {},
): ResultLine {
  return {
    line: "result",
    file: "runtime/generated-patterns/integration/counter.test.ts",
    name: [name],
    outcome: "pass",
    durationMs: 1,
    ...fields,
  };
}

/** A counter test that passes and one that fails. */
const COUNTER_RESULTS = [
  counterResult("counts"),
  counterResult("resets", { outcome: "fail", failure: "Error: still 3" }),
];

test("runPackageIntegration reads each test, and how to rerun a failing one, from the results its tests wrote", async () => {
  const rootDir = await makeRoot(["generated-patterns"]);
  const spool = await Deno.makeTempDir();
  try {
    const fake = reportingHost(COUNTER_RESULTS, { CF_TEST_RECORDS_DIR: spool });
    const { result: outcome, lines } = await capturing(() =>
      runPackage("generated-patterns", rootDir, fake)
    );
    expect(fake.ran.map(({ cmd, options }) => [cmd, options.cwd])).toEqual([
      [
        ["deno", "task", "integration"],
        `${rootDir}/runtime/generated-patterns`,
      ],
    ]);
    expect(lines).toContain(
      "❌ generated-patterns integration tests failed (exit code: 1)",
    );
    expect(outcome.success).toBe(false);
    expect(
      outcome.tests.map(({ record, message, rerun }) => ({
        name: record.test.n,
        outcome: record.outcome,
        file: record.file,
        message,
        rerun,
      })),
    ).toEqual([{
      name: "counts",
      outcome: "pass",
      file: "runtime/generated-patterns/integration/counter.test.ts",
      message: undefined,
      rerun: undefined,
    }, {
      name: "resets",
      outcome: "fail",
      file: "runtime/generated-patterns/integration/counter.test.ts",
      message: "Error: still 3",
      rerun: "deno task integration generated-patterns counter",
    }]);
    expect(lines.filter((line) => line.startsWith("test records:")))
      .toEqual([]);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
    await Deno.remove(spool, { recursive: true });
  }
});

test("runPackageIntegration warns of the results it could not read and keeps the rest", async () => {
  const rootDir = await makeRoot(["generated-patterns"]);
  const spool = await Deno.makeTempDir();
  try {
    const fake = reportingHost(
      [...COUNTER_RESULTS, counterResult("counts", { outcome: "fail" })],
      { CF_TEST_RECORDS_DIR: spool },
    );
    const { result: outcome, lines } = await capturing(() =>
      runPackage("generated-patterns", rootDir, fake)
    );
    expect(lines.filter((line) => line.startsWith("test records:")))
      .toEqual([
        "test records: dropped a second result for counts in results-counter.ndjson",
      ]);
    expect(
      outcome.tests.map(({ record }) => [record.test.n, record.outcome]),
    ).toEqual([["counts", "pass"], ["resets", "fail"]]);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
    await Deno.remove(spool, { recursive: true });
  }
});

test("runPackageIntegration has the package's tests write into the run's spool", async () => {
  const rootDir = await makeRoot(["generated-patterns"]);
  const spool = await Deno.makeTempDir();
  try {
    const fake = reportingHost(COUNTER_RESULTS, { CF_TEST_RECORDS_DIR: spool });
    await capturing(() => runPackage("generated-patterns", rootDir, fake));
    expect(spoolOf(fake.ran[0]!)).toBe(spool);
    expect(await entriesOf(spool)).toEqual(["results-counter.ndjson"]);
    expect(await Deno.readTextFile(`${spool}/results-counter.ndjson`))
      .toContain('"name":["resets"]');
    expect(await entriesOf(`${rootDir}/scratch`)).toEqual([]);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
    await Deno.remove(spool, { recursive: true });
  }
});

test("runPackageIntegration has the package's tests write into its scratch directory where the run has no spool", async () => {
  const rootDir = await makeRoot(["generated-patterns"]);
  try {
    const fake = reportingHost(COUNTER_RESULTS);
    const { result: outcome } = await capturing(() =>
      runPackage("generated-patterns", rootDir, fake)
    );
    expect(outcome.tests.map(({ record }) => record.test.n)).toEqual([
      "counts",
      "resets",
    ]);
    expect(spoolOf(fake.ran[0]!)).toBe(`${rootDir}/scratch`);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

test("runPackageIntegration does not read results an earlier package left in the run's spool", async () => {
  const rootDir = await makeRoot(["generated-patterns"]);
  const spool = await Deno.makeTempDir();
  try {
    await Deno.writeTextFile(
      `${spool}/results-stale.ndjson`,
      JSON.stringify(counterResult("stale")) + "\n",
    );
    const { result: outcome } = await capturing(() =>
      runPackage(
        "generated-patterns",
        rootDir,
        reportingHost(undefined, { CF_TEST_RECORDS_DIR: spool }),
      )
    );
    expect(outcome).toEqual({ success: false, code: 1, tests: [] });
    expect(await entriesOf(spool)).toEqual(["results-stale.ndjson"]);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
    await Deno.remove(spool, { recursive: true });
  }
});

test("integration omits retired Deno suites", () => {
  for (
    const pkg of [
      "cli",
      "runner",
      "runtime-client",
      "patterns",
      "patterns-reload",
    ]
  ) {
    expect(ALL_PACKAGES).not.toContain(pkg);
  }
});

test("runs native pattern tests with the run seed and closes the recording", async () => {
  const fake = fakeHost();
  expect(
    await runIntegration([
      "pattern-tests",
      "patterns/system/home/home.test.tsx",
    ], fake.host),
  ).toBe(0);
  expect(fake.ran.map(({ cmd }) => cmd)).toEqual([[
    "bin/cf",
    "test",
    "patterns/system/home/home.test.tsx",
    "--seed",
    "7",
  ]]);
  expect(fake.finished).toHaveLength(1);
});
