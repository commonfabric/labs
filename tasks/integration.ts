#!/usr/bin/env -S deno run --allow-read --allow-write --allow-run --allow-env --allow-net

/** Runs row browser suites against their own servers and records the results. */
import * as path from "@std/path";
import { packageDirNamed } from "./package-layout.ts";
import {
  type Environment,
  FragmentWriter,
  readResults,
  RECORDS_DIR_VARIABLE,
  recordsDir,
  resultsFiles,
} from "@commonfabric/test-support/records";
import {
  pinShuffleSeed,
  shuffleFlag,
} from "@commonfabric/test-support/shuffle";
import {
  finishRunRecording,
  type RunRecording,
  startRunRecording,
} from "@commonfabric/ci/records-local";
import {
  type FailedCommand,
  passed,
  printSummary,
  shellQuote,
  type TestResult,
  testResults,
} from "@commonfabric/ci/test-summary";
import { LABS_LOCAL } from "./local-recording.ts";

export const ALL_PACKAGES = [
  "shell",
  "row-client",
  "cf-harness",
  "generated-patterns",
  "pattern-tests",
];
/**
 * Runs `cmd` to completion with this process's environment and `env` on top
 * of it, capturing what it prints unless `inheritStdio` hands it this
 * process's own output.
 */
export async function runCommand(
  cmd: string[],
  options: {
    cwd?: string;
    env?: Record<string, string>;
    inheritStdio?: boolean;
  } = {},
): Promise<
  { success: boolean; code: number; stdout?: string; stderr?: string }
> {
  const command = new Deno.Command(cmd[0], {
    args: cmd.slice(1),
    cwd: options.cwd,
    env: { ...Deno.env.toObject(), ...options.env },
    stdout: options.inheritStdio ? "inherit" : "piped",
    stderr: options.inheritStdio ? "inherit" : "piped",
  });

  const result = await command.output();
  const decoder = new TextDecoder();

  return {
    success: result.success,
    code: result.code,
    stdout: options.inheritStdio ? undefined : decoder.decode(result.stdout),
    stderr: options.inheritStdio ? undefined : decoder.decode(result.stderr),
  };
}

/**
 * What an integration run reads from, and does to, the process it runs in.
 * {@link DENO_HOST} is the process itself.
 */
export interface IntegrationHost {
  /** The working directory, which is the repository's root. */
  cwd: () => string;

  /** The process's environment, which every command it runs inherits. */
  env: Pick<Deno.Env, "get" | "set">;

  run: typeof runCommand;

  /** Settles the seed this process and its children shuffle by. */
  pinShuffleSeed: () => number;

  startRecording: (env: Environment) => Promise<RunRecording>;
  finishRecording: (recording: RunRecording) => Promise<void>;
}

/** The {@link IntegrationHost} that is this Deno process. */
const DENO_HOST: IntegrationHost = {
  cwd: Deno.cwd,
  env: Deno.env,
  run: runCommand,
  pinShuffleSeed,
  startRecording: (env) => startRunRecording(LABS_LOCAL, env),
  finishRecording: finishRunRecording,
};

/** `host`'s environment, as the readers that take one as a function want it. */
function hostEnvironment(host: IntegrationHost): Environment {
  return (name) => host.env.get(name);
}

/** Browser tests in the shell live alongside its other row tests. */
export function integrationTestDir(pkg: string): string {
  if (pkg === "shell") return "test";
  return pkg === "generated-patterns" ? "integration/patterns" : "integration";
}

/**
 * Select the integration test files whose name matches a filter.
 *
 * Keeps the names ending in `.test.ts` whose name contains the filter
 * substring, sorted so the order is stable.
 */
export function selectIntegrationTestFiles(
  fileNames: string[],
  filter: string,
): string[] {
  const testFiles = fileNames
    .filter((name) => name.endsWith(".test.ts"));
  const exactName = filter.endsWith(".test.ts") ? filter : `${filter}.test.ts`;
  if (testFiles.includes(exactName)) return [exactName];
  return testFiles
    .filter((name) => name.includes(filter))
    .sort();
}

/**
 * List the integration test files in a directory whose name matches a filter.
 *
 * Reads the directory one level deep and returns the matching file names. A
 * missing directory yields an empty list. Nested directories such as
 * `integration/reload/` are not descended into, matching the single-level set
 * the package's `integration` task runs.
 */
export async function findIntegrationTestFiles(
  integrationDir: string,
  filter: string,
): Promise<string[]> {
  const fileNames: string[] = [];
  try {
    for await (const entry of Deno.readDir(integrationDir)) {
      if (entry.isFile) {
        fileNames.push(entry.name);
      }
    }
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) {
      throw error;
    }
  }
  return selectIntegrationTestFiles(fileNames, filter);
}

/**
 * Build the `deno test` command for a name-filtered integration run. The
 * matching files are passed as explicit paths under `relDir`. Deno does not
 * filter explicitly-passed paths through a package `test` config's `exclude`,
 * so they run even where that config drops the `integration/` directory.
 * The files run in the order `seed` shuffles them into.
 */
export function filteredTestCommand(
  pkg: string,
  relDir: string,
  testFiles: string[],
  seed: number,
): string[] {
  const args = ["deno", "test", "--no-check", "-A", shuffleFlag(seed)];

  if (pkg === "generated-patterns") {
    args.push("--trace-leaks", "--parallel");
  }

  for (const name of testFiles) {
    args.push(`./${relDir}/${name}`);
  }

  return args;
}

/**
 * Run a package's integration tests filtered by name.
 *
 * Enumerates the matching test files and passes them to `deno test` as explicit
 * paths. A glob string handed to `deno test` is expanded and then filtered
 * through the package's `test` config; that config's `exclude` drops the
 * `integration/` directory, leaving no modules to run. Explicit file paths skip
 * that filtering, so the files are enumerated here instead of passing a glob.
 * Returns a failing result, without running anything, when no file matches.
 * The files run in the order `seed` shuffles them into.
 */
export async function runFilteredIntegration(
  pkg: string,
  packageDir: string,
  env: Record<string, string>,
  filter: string,
  seed: number,
  run: typeof runCommand,
): Promise<{ success: boolean; code: number }> {
  const relDir = integrationTestDir(pkg);
  const testFiles = await findIntegrationTestFiles(
    path.join(packageDir, relDir),
    filter,
  );

  if (testFiles.length === 0) {
    console.error(
      `No integration test files in ${pkg} match filter "${filter}".`,
    );
    return { success: false, code: 1 };
  }

  const command = filteredTestCommand(pkg, relDir, testFiles, seed);
  return await run(command, {
    cwd: packageDir,
    env,
    inheritStdio: true,
  });
}

/** How one package's integration tests went. */
export interface PackageOutcome {
  success: boolean;
  code: number;

  /** The tests its results, or the pattern runner, reported. */
  tests: TestResult[];
}

/** Reproduces a file or a package with the local runner. */
export function integrationRerun(
  pkg: string,
  file?: string,
  _variant?: string,
): string {
  const command = `deno task integration ${pkg}`;
  if (file === undefined) return command;
  const name = pkg === "pattern-tests"
    ? file
    : path.basename(file).replace(/\.test\.ts$/, "");
  return `${command} ${shellQuote(name)}`;
}
/** What a package's integration tests run against, and how they are chosen. */
export interface PackageRun {
  rootDir: string;

  /**
   * A directory of the run's own, absolute, which a package's tests write
   * their results into where the run has no spool.
   */
  scratch: string;

  /**
   * Whether this run owns its spool, and so turns what a package's tests
   * wrote into records there. A run that joined another's spool leaves the
   * results for that run, which reads them under the kind and scope it
   * knows them by.
   */
  records?: boolean;

  /** The seed the run shuffles its test files by. */
  seed: number;

  host: IntegrationHost;

  /** The name filter the run was given, if any. */
  filter?: string;
}

/** Runs one suite, collecting reports emitted by its command. */
export async function runPackageIntegration(
  pkg: string,
  run: PackageRun,
): Promise<PackageOutcome> {
  const { rootDir, host } = run;
  if (pkg === "pattern-tests") {
    const target = run.filter ?? "patterns/";
    if (
      !path.resolve(rootDir, target).startsWith(
        path.join(rootDir, "patterns") + path.SEPARATOR,
      ) &&
      path.resolve(rootDir, target) !== path.join(rootDir, "patterns")
    ) {
      throw new Error("Expected a source under patterns/");
    }
    const { success, code } = await host.run([
      "bin/cf",
      "test",
      target,
      "--seed",
      String(run.seed),
    ], { cwd: rootDir, inheritStdio: true });
    return { success, code, tests: [] };
  }
  const packageDir = path.join(rootDir, packageDirNamed(rootDir, pkg));
  const env: Record<string, string> = { LOG_LEVEL: "warn" };
  const spool = recordsDir(hostEnvironment(host)) ?? run.scratch;
  const earlier = new Set(await resultsFiles(spool));
  env[RECORDS_DIR_VARIABLE] = spool;
  const result = pkg === "generated-patterns" && !run.filter
    ? await host.run(["deno", "task", "integration"], {
      cwd: packageDir,
      env,
      inheritStdio: true,
    })
    : await runFilteredIntegration(
      pkg,
      packageDir,
      env,
      run.filter ?? "",
      run.seed,
      host.run,
    );
  if (result.success) {
    console.log(`✅ ${pkg} integration tests passed`);
  } else {
    console.error(
      `❌ ${pkg} integration tests failed (exit code: ${result.code})`,
    );
  }
  const report = await readResults(spool, {
    place: (_file, variant) => ({
      kind: "integration",
      scope: pkg,
      ...(variant === undefined ? {} : { variant }),
    }),
    ignoring: earlier,
  });
  for (const warning of report.warnings) {
    console.warn(`test records: ${warning}`);
  }
  if (run.records === true) {
    const fragment = FragmentWriter.openForRun(hostEnvironment(host));
    for (const record of report.records) fragment?.append(record);
    fragment?.close();
  }
  const tests = testResults(
    report.records,
    report.failures,
    (record) => integrationRerun(pkg, record.file),
  );
  return { success: result.success, code: result.code, tests };
}

/** Executes selected integration suites from the checkout root. */
export async function runIntegration(
  args: readonly string[],
  host: IntegrationHost,
): Promise<number> {
  // Settled before any package's task starts, so every runner this run
  // reaches shuffles the same way.
  const seed = host.pinShuffleSeed();
  try {
    return await integrate(args, seed, host);
  } catch (error) {
    console.error("Integration run failed:", error);
    return 1;
  }
}

/** Helper for `runIntegration()`, which runs everything after the seed. */
async function integrate(
  args: readonly string[],
  seed: number,
  host: IntegrationHost,
): Promise<number> {
  // Handle --help
  if (args.includes("--help") || args.includes("-h")) {
    console.log(
      "deno task integration [" + ALL_PACKAGES.join("|") + "] [file filter]",
    );
    return 0;
  }
  const [pkg, filter] = args;
  if (args.length > 2 || (pkg && !ALL_PACKAGES.includes(pkg))) {
    console.error(
      "Expected one of " + ALL_PACKAGES.join(", ") +
        " and an optional file filter.",
    );
    return 1;
  }
  // This entry point owns the run for test recording when a personal key
  // is present, joins the enclosing spool inside CI, and stays inert with
  // neither. Producers in this process and its children find the spool
  // through the environment.
  const env = hostEnvironment(host);
  const recording = await host.startRecording(env);
  if (recording.mode === "own" && recordsDir(env) === undefined) {
    host.env.set(RECORDS_DIR_VARIABLE, recording.spool.dir);
  }

  const tests: TestResult[] = [];
  const commands: FailedCommand[] = [];
  const unreported: string[] = [];
  const startedAt = Date.now();
  try {
    const scratch = await Deno.makeTempDir({ prefix: "row-integration-" });
    try {
      const rootDir = host.cwd();
      const packages = pkg ? [pkg] : ALL_PACKAGES;
      if (packages.some((name) => name === "shell" || name === "row-client")) {
        const built = await host.run([
          "cargo",
          "build",
          "--locked",
          "--bin",
          "commonfabric-row-server",
          "--bin",
          "cf",
          "--bin",
          "commonfabric-compiler",
        ], { cwd: path.join(rootDir, "runtime/core"), inheritStdio: true });
        if (!built.success) return built.code;
        const assets = await host.run(["deno", "task", "row-assets"], {
          cwd: rootDir,
          inheritStdio: true,
        });
        if (!assets.success) return assets.code;
      }
      for (const name of packages) {
        const outcome = await runPackageIntegration(name, {
          rootDir,
          scratch,
          seed,
          host,
          filter,
          records: recording.mode === "own",
        });
        for (const test of outcome.tests) tests.push(test);
        if (!outcome.tests.length && outcome.success) unreported.push(name);
        if (
          !outcome.success &&
          outcome.tests.every(({ record }) => record.outcome !== "fail")
        ) {
          commands.push({ label: `${name} (exit code ${outcome.code})` });
        }
      }
    } finally {
      await Deno.remove(scratch, { recursive: true });
    }
  } finally {
    await host.finishRecording(recording);
  }
  const summary = {
    tests,
    commands,
    unreported,
    notes: [],
    logs: "the output above",
    seconds: (Date.now() - startedAt) / 1000,
  };
  printSummary(summary);
  return passed(summary) ? 0 : 1;
}
if (import.meta.main) Deno.exit(await runIntegration(Deno.args, DENO_HOST));
