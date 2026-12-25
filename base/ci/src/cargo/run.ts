/**
 * Runs one batch of a suite of Rust tests, as `cargoSuite()` planned it, and
 * records each test as the test module records a Deno test.
 *
 * Rust's test harness offers no stable way to write results as they happen,
 * to run tests in an order a seed decides, or to time each test, so this
 * builds the batch's targets with Cargo, asks each test binary for its
 * tests, and runs each test in a process of its own: in the order the run's
 * seed shuffles them into, a number at a time, writing each one's result
 * into the spool as it finishes. A test named in the skip list is recorded
 * as skipped without running.
 *
 * A test process is started as `cargo test` starts it: from its package's
 * directory, with `CARGO`, `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_PATH`,
 * `CARGO_PKG_NAME` and `CARGO_CRATE_NAME` set, and with the library search
 * path holding the build's own output, the native library directories inside
 * the target directory that build scripts named, and the toolchain's own
 * libraries.
 *
 * Usage: deno run -A base/ci/src/cargo/run.ts <plan>
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  type Environment,
  type Outcome,
  parseSkipList,
  readEnv,
  type ResultLine,
  ResultsWriter,
  SKIP_LIST_VARIABLE,
  type SkipList,
} from "@commonfabric/test-support/records";
import {
  commitMoment,
  parseSeed,
  SHUFFLE_SEED_VARIABLE,
  shuffled,
  shuffleNotice,
} from "@commonfabric/test-support/shuffle";
import { exists } from "@std/fs/exists";
import * as path from "@std/path";
import type { Exec } from "../ci-capabilities.ts";
import { signalChild } from "../child-signal.ts";
import { type CoverageTools, coverageTools, lcovOf } from "./coverage.ts";
import { type CargoPlan, parsePlan, type PlannedTarget } from "./plan.ts";

/** A process the driver started. */
export interface DriverProcess {
  output(): Promise<Deno.CommandOutput>;
  kill(signal: Deno.Signal): void;
}

/** The signals that stop a batch. */
export type StopSignal = "SIGINT" | "SIGTERM";

/** What the driver reaches outside itself, which a test replaces. */
export interface RunDeps {
  /** Starts a process, as `new Deno.Command(command, options).spawn()` does. */
  spawn(command: string, options: Deno.CommandOptions): DriverProcess;

  /** The environment the driver was started with. */
  env: Environment;

  /**
   * Calls `listener` each time `signal` arrives, until the function returned
   * is called.
   */
  listen(signal: StopSignal, listener: () => void): () => void;

  /** Where the driver says what it is doing. */
  log(line: string): void;

  /** Where the driver prints what the compiler said. */
  diagnose(line: string): void;

  /** The operating system the tests run on, which names the search path. */
  os: typeof Deno.build.os;
}

/** The driver's dependencies on this machine. */
export const LIVE: RunDeps = {
  spawn: (command, options) => new Deno.Command(command, options).spawn(),
  env: (name) => Deno.env.get(name),
  listen(signal, listener) {
    Deno.addSignalListener(signal, listener);
    return () => Deno.removeSignalListener(signal, listener);
  },
  log: (line) => console.log(line),
  diagnose: (line) => console.error(line),
  os: Deno.build.os,
};

/**
 * Runs the batch `args` names, and returns the status to exit with: zero
 * where every test passed or skipped, 128 plus the signal's number where a
 * signal stopped it, and one otherwise.
 *
 * @throws where the plan, the skip list, or what Cargo prints cannot be read,
 * or where a measuring batch's toolchain has no coverage tools, since running
 * part of what was asked would be mistaken for running all of it.
 */
export async function main(
  args: readonly string[],
  deps: RunDeps = LIVE,
): Promise<number> {
  const [planFile] = args;
  if (planFile === undefined || args.length !== 1) {
    throw new Error("usage: run.ts <plan>");
  }
  const plan = parsePlan(await Deno.readTextFile(planFile));
  const scratch = path.join(path.dirname(planFile), "cargo-run");
  await Deno.mkdir(scratch, { recursive: true });
  const batch = new Batch(plan, deps, scratch, await readSkipList(deps.env));
  const removers = (["SIGINT", "SIGTERM"] as const).map((signal) =>
    deps.listen(signal, () => batch.stop(signal))
  );
  try {
    return await batch.run();
  } finally {
    for (const remove of removers) remove();
    batch.close();
  }
}

/**
 * The skip list the environment names, or an empty one where it names none.
 *
 * @throws where the list cannot be read, since running everything is not
 * what was asked.
 */
async function readSkipList(env: Environment): Promise<SkipList> {
  const file = readEnv(SKIP_LIST_VARIABLE, env);
  if (file === undefined || file === "") return {};
  const skips = parseSkipList(await Deno.readTextFile(file));
  if (skips === undefined) {
    throw new Error(`the skip list at ${file} is not one`);
  }
  return skips;
}

/** One target as its build left it, ready to be asked for its tests. */
interface Built {
  target: PlannedTarget;
  executable: string;

  /** Where its tests run, and what Cargo would have told them. */
  cwd: string;
  env: Record<string, string>;
}

/** What building the batch's targets left. */
interface Build {
  /** Each target Cargo built a test binary for. */
  built: Built[];

  /** Each target it built none for, and why, in what Cargo said. */
  failed: { target: PlannedTarget; failure: string }[];

  /**
   * The binaries the builds wrote to run as themselves, such as one a test
   * starts, which the coverage of the tests is reported over too, each with
   * the units it may serve: those of its own package, or those a build step
   * was run for.
   */
  started: Program[];
}

/** A binary that a build wrote to run as itself. */
interface Program {
  executable: string;
  serves: ReadonlySet<string>;

  /**
   * Another link to the binary as the build left it, where the batch measures
   * anything. A later build, by the plan or by a test, can put a different
   * binary at `executable`.
   */
  kept?: string;
}

/** One test a batch accounts for. */
interface Test {
  built: Built;
  name: string;

  /**
   * The arguments that run it and nothing else, or none for an ignored test
   * the batch does not run.
   */
  args?: string[];
}

/** One binary Cargo said it built. */
interface Artifact {
  unit: string;
  executable: string;

  /** Whether Cargo built it to test its target, not to run as itself. */
  test: boolean;

  manifest: string;
  crate: string;
}

/** What one Cargo command printed, read. */
interface CargoMessages {
  artifacts: Artifact[];

  /** The errors compiling each target, by its root source file. */
  errors: Map<string, Set<string>>;

  /** Every directory a build script named for native libraries. */
  linked: string[];
}

/** Where the workspace builds, and what its toolchain holds. */
interface Toolchain {
  targetDirectory: string;
  sysroot: string;

  /** The directory of the libraries a test built to prefer them loads. */
  libraries: string;
}

/** What a test's outcome adds to. */
const TALLIED = { pass: "passed", fail: "failed", skip: "skipped" } as const;

/** How a test's outcome is printed. */
const PRINTED = { pass: "ok", fail: "FAILED", skip: "skipped" } as const;

/** The number of each signal that stops a batch, for its exit status. */
const SIGNAL_NUMBERS = { SIGINT: 2, SIGTERM: 15 } as const;

/**
 * The `rustc` wrapper that instruments the crates it compiles. Not a shell
 * script: a POSIX shell such as dash drops each variable whose name is not
 * one of its own, and Cargo names a binary an integration test starts in
 * such a variable, `CARGO_BIN_EXE_<name>`, whose name may hold a hyphen.
 * A test that builds for wasm uses it too, and no toolchain has a profiler
 * runtime for that target.
 */
const WRAPPER = "#!/usr/bin/env perl\n" +
  "my $wasm = grep { /^wasm32-/ } @ARGV;\n" +
  'exec { $ARGV[0] } @ARGV, $wasm ? () : ("-C", "instrument-coverage")\n' +
  '  or die "cannot run $ARGV[0]: $!\\n";\n';

/** The variable a loader searches for libraries in, as Cargo sets it. */
interface SearchPath {
  variable: string;
  delimiter: string;

  /** Where the loader searches when the variable is empty, given the home. */
  unset?: (home: string) => string;
}

/** The search path of macOS, whose loader reads another variable. */
const DARWIN_LIBRARY_PATH: SearchPath = {
  variable: "DYLD_FALLBACK_LIBRARY_PATH",
  delimiter: ":",
  unset: (home) => `${home}/lib:/usr/local/lib:/usr/lib`,
};

/** The search path of Linux and the other systems Cargo treats alike. */
const LIBRARY_PATH: SearchPath = {
  variable: "LD_LIBRARY_PATH",
  delimiter: ":",
};

/** One batch being run: what it was asked, and what it has done. */
class Batch {
  readonly #plan: CargoPlan;
  readonly #deps: RunDeps;
  readonly #scratch: string;
  readonly #listed: SkipList;
  readonly #writer: ResultsWriter | undefined;
  readonly #running = new Set<DriverProcess>();
  readonly #tally = { passed: 0, failed: 0, skipped: 0 };
  #stopped: StopSignal | undefined;

  /**
   * Where an instrumented process that no measured test started writes its
   * profile, where the batch measures anything: a build script, a procedural
   * macro inside `rustc`, a binary asked for its tests, or the test binary of
   * a target no measured member counts. Without one, each would write it in
   * its working directory, which for most is in the checkout.
   */
  #unmeasured: string | undefined;

  /** The links `#keep()` made, by the file each names, and their directory. */
  readonly #kept = new Map<string, string>();
  #keptIn: string | undefined;

  /** How the batch runs a command to completion, as an `Exec` does. */
  readonly #exec: Exec = async (command, args, options = {}) => {
    const result = await this.#output(command, {
      args: [...args],
      ...(options.cwd === undefined ? {} : { cwd: options.cwd }),
      env: { ...this.#plan.env, ...options.env },
      stderr: "inherit",
    });
    if (!result.success) {
      throw new Error(
        `\`${[command, ...args].join(" ")}\` exited ${result.code}; what it ` +
          "said is above",
      );
    }
    return new TextDecoder().decode(result.stdout);
  };

  /** Constructs an instance which runs `plan` with `deps`. */
  constructor(
    plan: CargoPlan,
    deps: RunDeps,
    scratch: string,
    listed: SkipList,
  ) {
    this.#plan = plan;
    this.#deps = deps;
    this.#scratch = scratch;
    this.#listed = listed;
    this.#writer = ResultsWriter.openForRun(deps.env);
  }

  /** Stops every process running, and starts none after. */
  stop(signal: StopSignal): void {
    this.#stopped ??= signal;
    for (const process of this.#running) signalChild(process, signal);
  }

  /** Closes the results file. */
  close(): void {
    this.#writer?.close();
  }

  /** Runs the batch, and returns the status `main()` exits with. */
  async run(): Promise<number> {
    try {
      const tools = this.#plan.coverage.length === 0
        ? undefined
        : await coverageTools(this.#plan.workspace, this.#exec);
      if (tools !== undefined) {
        this.#unmeasured = path.join(
          this.#scratch,
          "unmeasured",
          "%p-%m.profraw",
        );
      }
      const toolchain = await this.#toolchain();
      const wrapper = tools === undefined
        ? undefined
        : await this.#instrumentingWrapper(toolchain);
      const build = await this.#build(wrapper, toolchain);
      const tests = await this.#testsToRun(build);
      const seed = parseSeed(
        readEnv(SHUFFLE_SEED_VARIABLE, this.#deps.env),
        commitMoment(this.#plan.root) ?? new Date(),
      );
      this.#deps.log(shuffleNotice(seed));
      await this.#runAll(shuffled(tests, seed));
      if (this.#stopped === undefined && tools !== undefined) {
        await this.#writeCoverage(build, tools);
      }
    } catch (error) {
      if (this.#stopped === undefined) throw error;
    } finally {
      if (this.#keptIn !== undefined) {
        await Deno.remove(this.#keptIn, { recursive: true });
      }
    }
    if (this.#stopped !== undefined) return 128 + SIGNAL_NUMBERS[this.#stopped];
    const { passed, failed, skipped } = this.#tally;
    this.#deps.log(`${passed} passed, ${failed} failed, ${skipped} skipped`);
    return failed === 0 ? 0 : 1;
  }

  /** Writes one test's result, and says how it went. */
  #record(line: Omit<ResultLine, "line">): void {
    this.#writer?.write({ line: "result", ...line });
    this.#tally[TALLIED[line.outcome]] += 1;
    this.#deps.log(
      `test ${line.file}::${line.name.join("::")} ... ` +
        `${PRINTED[line.outcome]} (${Math.round(line.durationMs)}ms)`,
    );
    if (line.failure !== undefined) this.#deps.log(line.failure);
  }

  /** Records `target` as failing as a whole, saying `failure`. */
  #fail(target: PlannedTarget, failure: string): void {
    this.#record({
      file: target.unit,
      name: [target.unit],
      outcome: "fail",
      durationMs: 0,
      container: true,
      failure,
    });
  }

  /**
   * Runs `command` as one of the batch's processes, so that a signal
   * stopping the batch reaches it, and returns what it printed.
   *
   * @throws where a signal has stopped the batch, before starting anything.
   */
  async #output(
    command: string,
    options: Deno.CommandOptions,
  ): Promise<Deno.CommandOutput> {
    if (this.#stopped !== undefined) {
      throw new Error(`the batch was stopped by ${this.#stopped}`);
    }
    const process = this.#deps.spawn(command, {
      ...options,
      env: {
        ...(this.#unmeasured === undefined
          ? {}
          : { LLVM_PROFILE_FILE: this.#unmeasured }),
        ...options.env,
      },
      stdin: "null",
      stdout: "piped",
    });
    this.#running.add(process);
    try {
      return await process.output();
    } finally {
      this.#running.delete(process);
    }
  }

  /**
   * Runs `cargo` in the workspace with `args` and the wrapper where there is
   * one, asking for its messages as JSON, and returns them read, with the
   * status it exited with in words where it failed. Cargo hands the
   * compiler's diagnostics back as messages, which the driver prints as they
   * would have been printed.
   */
  async #cargo(
    args: readonly string[],
    wrapper: string | undefined,
  ): Promise<{ messages: CargoMessages; exited?: string }> {
    const result = await this.#output("cargo", {
      args: [...args, "--message-format=json"],
      cwd: this.#plan.workspace,
      env: {
        ...this.#plan.env,
        ...instrumented(wrapper),
      },
      stderr: "inherit",
    });
    // A build a signal stopped neither built nor failed to build anything.
    if (this.#stopped !== undefined) {
      throw new Error(`the build was stopped by ${this.#stopped}`);
    }
    const messages = messagesOf(
      this.#plan.root,
      new TextDecoder().decode(result.stdout),
      (rendered) => this.#deps.diagnose(rendered),
    );
    return result.success ? { messages } : {
      messages,
      exited: `\`cargo ${args.join(" ")}\` exited ${result.code}`,
    };
  }

  /** Where the workspace builds, and where its toolchain is. */
  async #toolchain(): Promise<Toolchain> {
    const metadata: unknown = JSON.parse(
      await this.#exec("cargo", [
        "metadata",
        "--no-deps",
        "--format-version",
        "1",
      ], { cwd: this.#plan.workspace }),
    );
    if (
      !isObjectNotArray(metadata) ||
      typeof metadata.target_directory !== "string"
    ) {
      throw new Error("`cargo metadata` named no target directory");
    }
    const print = async (what: string) =>
      (await this.#exec("rustc", ["--print", what], {
        cwd: this.#plan.workspace,
      })).trim();
    return {
      targetDirectory: metadata.target_directory,
      sysroot: await print("sysroot"),
      libraries: await print("target-libdir"),
    };
  }

  /**
   * Writes the `rustc` wrapper that instruments the workspace's own crates
   * and returns its path. Cargo starts it only for workspace members, so
   * every dependency is built as an uninstrumented build builds it, and the
   * two builds share it. Cargo tells builds apart by the wrapper's path, so
   * it is kept at one place in the workspace's target directory, where every
   * batch's instrumented build finds what an earlier one built. It is put
   * there whole, so that a build another batch runs at the same time never
   * starts a wrapper half written.
   */
  async #instrumentingWrapper(toolchain: Toolchain): Promise<string> {
    const { targetDirectory } = toolchain;
    const wrapper = path.join(targetDirectory, "instrument-coverage");
    if (await readOrNothing(wrapper) !== WRAPPER) {
      await Deno.mkdir(targetDirectory, { recursive: true });
      const written = `${wrapper}.${crypto.randomUUID()}`;
      await Deno.writeTextFile(written, WRAPPER, { mode: 0o755 });
      await Deno.rename(written, wrapper);
    }
    return wrapper;
  }

  /**
   * Runs the plan's preparations, then its `cargo build` steps, then builds
   * every target of the plan in one `cargo test --no-run` that turns on the
   * suite's features. Every one of these commands selects the whole
   * workspace. Cargo resolves features over the packages a command selects,
   * so a command selecting fewer packages builds dependencies again with
   * other features. Selecting them all, the test build resolves features as
   * `cargo test --workspace` does, plus the suite's own features, and the
   * build steps as a plain `cargo build --workspace` does. Stable Cargo chooses
   * targets by kind and name over every package it selects, so a batch also
   * builds, without running, the targets of other packages that share a
   * chosen kind and name, such as every library's tests where it runs one.
   * Cargo keeps going past a target that does not compile, so the others
   * still run, and that target fails with the errors Cargo reported in it, or
   * every error the build reported where it reported none in the target
   * itself, which is how a target whose library does not compile fails. A
   * preparation or build step that fails fails every target, since the tests
   * need what it makes.
   */
  async #build(
    wrapper: string | undefined,
    toolchain: Toolchain,
  ): Promise<Build> {
    const failAll = (failure: string): Build => ({
      built: [],
      failed: this.#plan.targets.map((target) => ({ target, failure })),
      started: [],
    });
    for (const { program, args } of this.#plan.prepares) {
      const result = await this.#output(program, {
        args,
        cwd: this.#plan.root,
        env: this.#plan.env,
        stderr: "inherit",
      });
      const said = new TextDecoder().decode(result.stdout).trim();
      if (said !== "") this.#deps.log(said);
      if (!result.success) {
        const ended = result.signal === null
          ? `exited ${result.code}`
          : `was killed by ${result.signal}`;
        return failAll(
          [`\`${[program, ...args].join(" ")}\` ${ended}`, said]
            .filter(Boolean).join("\n"),
        );
      }
    }
    const { features } = this.#plan;
    const selection = [
      "--workspace",
      ...features.length === 0 ? [] : ["--features", features.join(",")],
      ...this.#plan.cargoArgs,
    ];
    const started: Program[] = [];
    // The binaries a build step makes are started by the tests, so the
    // native libraries their build scripts named are searched for too.
    const linked: string[] = [];
    for (const step of this.#plan.builds) {
      const { messages, exited } = await this.#cargo(
        [
          "build",
          "--workspace",
          ...step.bins.flatMap((bin) => ["--bin", bin]),
          ...this.#plan.cargoArgs,
        ],
        wrapper,
      );
      if (exited !== undefined) {
        return failAll([exited, ...allErrors(messages)].join("\n"));
      }
      for (const directory of messages.linked) linked.push(directory);
      const serves = new Set(step.units);
      for (const { executable } of messages.artifacts) {
        started.push({
          executable,
          serves,
          ...wrapper === undefined
            ? {}
            : { kept: await this.#keep(executable, toolchain) },
        });
      }
    }
    // Each kind and name once: two targets of one name in two packages are
    // both chosen by it.
    const chosen = new Set(this.#plan.targets.map(targetArgs));
    const { messages, exited } = await this.#cargo([
      "test",
      "--no-run",
      "--no-fail-fast",
      ...[...chosen].flatMap((args) => args.split(" ")),
      ...selection,
    ], wrapper);
    const cargo = path.join(toolchain.sysroot, "bin", "cargo");
    if (!await exists(cargo, { isFile: true })) {
      throw new Error(`the toolchain at ${toolchain.sysroot} has no Cargo`);
    }
    const build = builtFrom(this.#plan.targets, messages, exited, {
      CARGO: cargo,
      // A program that a test builds itself is instrumented too, so the report
      // can read it where the batch built one there before.
      ...instrumented(wrapper),
      ...rustupToolchain(toolchain.sysroot),
      ...this.#searchPath(
        { ...messages, linked: [...linked, ...messages.linked] },
        toolchain,
      ),
    });
    if (wrapper !== undefined) {
      for (const program of build.started) {
        program.kept = await this.#keep(program.executable, toolchain);
      }
    }
    for (const step of started) build.started.push(step);
    return build;
  }

  /**
   * Links to `executable` as it is now, for the coverage report, and returns
   * the link's path. Cargo replaces a binary by removing it, so the link goes
   * on naming this one. It is in the target directory, because no link reaches
   * across file systems, or across two mounts of one.
   */
  async #keep(executable: string, toolchain: Toolchain): Promise<string> {
    const { ino, dev } = await Deno.stat(executable);
    const known = this.#kept.get(`${dev}/${ino}`);
    if (known !== undefined) return known;
    this.#keptIn ??= await Deno.makeTempDir({
      dir: toolchain.targetDirectory,
      prefix: "kept-programs-",
    });
    const kept = path.join(this.#keptIn, String(this.#kept.size));
    await Deno.link(executable, kept);
    this.#kept.set(`${dev}/${ino}`, kept);
    return kept;
  }

  /**
   * The library search path a test runs with, as Cargo sets it: the build's
   * own output directories, the native library directories inside the target
   * directory that build scripts named, and the toolchain's libraries, before
   * whatever the suite or the driver was started with.
   */
  #searchPath(
    messages: CargoMessages,
    toolchain: Toolchain,
  ): Record<string, string> {
    const search = this.#deps.os === "darwin"
      ? DARWIN_LIBRARY_PATH
      : LIBRARY_PATH;
    const directories = new Set<string>();
    // Every test binary is in its profile's `deps` or `examples` directory.
    const tested = messages.artifacts.find(({ test }) => test);
    if (tested !== undefined) {
      const profile = path.dirname(path.dirname(tested.executable));
      directories.add(path.join(profile, "deps"));
      directories.add(profile);
    }
    for (const directory of messages.linked) {
      // Cargo links against a directory outside its own output, such as a
      // system one, but leaves it to the loader's own search.
      if (
        directory.startsWith(`${toolchain.targetDirectory}${path.SEPARATOR}`)
      ) {
        directories.add(directory);
      }
    }
    directories.add(toolchain.libraries);
    const inherited = (this.#plan.env[search.variable] ??
      readEnv(search.variable, this.#deps.env)) ||
      search.unset?.(readEnv("HOME", this.#deps.env) ?? "");
    return {
      [search.variable]: [...directories, ...inherited ? [inherited] : []]
        .join(search.delimiter),
    };
  }

  /**
   * The tests of `build` to run, after recording each target that did not
   * build or list its tests as failing, each target's tests as registered,
   * and each test the skip list names or the batch does not run as skipped.
   */
  async #testsToRun(build: Build): Promise<Test[]> {
    for (const { target, failure } of build.failed) this.#fail(target, failure);
    const tests: Test[] = [];
    for (const built of build.built) {
      let own: Test[];
      try {
        own = await this.#testsOf(built);
      } catch (error) {
        if (this.#stopped !== undefined) throw error;
        this.#fail(built.target, describeFailure(error));
        continue;
      }
      this.#writer?.write({
        line: "registered",
        file: built.target.unit,
        names: own.map((test) => [test.name]),
      });
      const listed = new Set(this.#listed[built.target.unit] ?? []);
      for (const test of own) {
        if (listed.has(test.name) || test.args === undefined) {
          this.#record({
            file: built.target.unit,
            name: [test.name],
            outcome: "skip",
            durationMs: 0,
            ...(listed.has(test.name) ? { listed: true } : {}),
          });
        } else {
          tests.push(test);
        }
      }
    }
    return tests;
  }

  /**
   * The tests of `built` this batch accounts for. A binary that is not
   * Rust's test harness is one test, named for the target and run whole, and
   * one that lists no tests is one named for the target and skipped.
   *
   * @throws where the binary cannot list its tests.
   */
  async #testsOf(built: Built): Promise<Test[]> {
    if (!built.target.harness) {
      return [{ built, name: built.target.name, args: [] }];
    }
    const list = async (
      more: readonly string[],
      env: Record<string, string> = {},
    ): Promise<string[]> =>
      (await this.#exec(
        built.executable,
        ["--list", "--format", "terse", ...more],
        { cwd: built.cwd, env: { ...built.env, ...env } },
      )).split("\n").flatMap((line) =>
        line.endsWith(": test") ? [line.slice(0, -": test".length)] : []
      );
    const ignored = new Set(await list(["--ignored"]));
    const { ignored: asked } = this.#plan;
    // Listing runs none of the target's own code, so the profile it leaves
    // counts every line of it unrun. A measured target whose tests all go
    // unrun, or that has none, is then measured as covering nothing, rather
    // than not measured at all.
    const { unit } = built.target;
    const measured = this.#plan.coverage.some(({ units }) =>
      units.includes(unit)
    );
    const listed = await list(
      [],
      measured
        ? {
          LLVM_PROFILE_FILE: path.join(this.#profiles(unit), "%p-%m.profraw"),
        }
        : {},
    );
    // A target with no tests, such as most binaries, is one test named for
    // it and skipped: it built, and there was nothing to run.
    if (listed.length === 0) return [{ built, name: built.target.name }];
    return listed
      .filter((name) => asked !== "only" || ignored.has(name))
      .map((name) => {
        const alone = [name, "--exact", "--test-threads=1"];
        if (asked === "only") {
          return { built, name, args: [...alone, "--ignored"] };
        }
        return ignored.has(name)
          ? { built, name }
          : { built, name, args: alone };
      });
  }

  /** Where the profiles of `unit`'s tests go. */
  #profiles(unit: string): string {
    return path.join(this.#scratch, "profiles", unit.replaceAll("/", "__"));
  }

  /**
   * Runs `tests` in their order, the plan's number at a time, recording each
   * as it ends. A test a signal stopped is not recorded, since it neither
   * passed nor failed.
   */
  async #runAll(tests: readonly Test[]): Promise<void> {
    const measured = new Set(this.#plan.coverage.flatMap(({ units }) => units));
    let next = 0;
    const worker = async (): Promise<void> => {
      while (this.#stopped === undefined && next < tests.length) {
        const test = tests[next++]!;
        const { unit } = test.built.target;
        const started = performance.now();
        const result = await this.#output(test.built.executable, {
          args: test.args ?? [],
          cwd: test.built.cwd,
          env: {
            ...this.#plan.env,
            ...test.built.env,
            ...(measured.has(unit)
              ? {
                LLVM_PROFILE_FILE: path.join(
                  this.#profiles(unit),
                  "%p-%m.profraw",
                ),
              }
              : {}),
          },
          stderr: "piped",
        });
        if (this.#stopped !== undefined) return;
        this.#record({
          file: unit,
          name: [test.name],
          durationMs: performance.now() - started,
          ...verdictOf(test, result),
        });
      }
    };
    await Promise.all(
      Array.from({ length: Math.min(this.#plan.jobs, tests.length) }, worker),
    );
  }

  /**
   * Writes an LCOV report into each measured member's directory, over the
   * profiles of the tests of the units measuring it, their test binaries,
   * the binaries their packages built for tests to start, and the binaries
   * the build steps wrote. Another target's test binary compiles the same
   * code apart, and its counts are not this set's.
   */
  async #writeCoverage(build: Build, tools: CoverageTools): Promise<void> {
    for (const { directory, units } of this.#plan.coverage) {
      const objects = new Set<string>();
      for (const { target, executable } of build.built) {
        if (units.includes(target.unit)) objects.add(executable);
      }
      if (objects.size === 0) continue;
      for (const { executable, serves, kept } of build.started) {
        // A batch that measures anything kept every program.
        if (kept === undefined || !units.some((unit) => serves.has(unit))) {
          continue;
        }
        objects.add(kept);
        if (await replaced(executable, kept)) objects.add(executable);
      }
      const written: string[] = [];
      for (const unit of units) {
        // A unit whose binary was never listed, such as one without Rust's
        // test harness that did not run, wrote no profile.
        if (!await exists(this.#profiles(unit))) continue;
        for await (const entry of Deno.readDir(this.#profiles(unit))) {
          written.push(path.join(this.#profiles(unit), entry.name));
        }
      }
      if (written.length === 0) continue;
      await Deno.mkdir(directory, { recursive: true });
      await Deno.writeTextFile(
        path.join(directory, `cargo-${crypto.randomUUID()}.lcov`),
        await lcovOf(
          tools,
          written,
          [...objects],
          this.#plan.root,
          this.#scratch,
          this.#exec,
        ),
      );
    }
  }
}

/** What the file at `at` holds, or nothing where there is no file there. */
async function readOrNothing(at: string): Promise<string | undefined> {
  return await exists(at, { isFile: true })
    ? await Deno.readTextFile(at)
    : undefined;
}

/**
 * What rustup gives everything `cargo test` starts: the name of the
 * toolchain it chose, so that a test starting Cargo itself builds with that
 * toolchain wherever it runs, rather than with the one its directory would
 * choose. Rustup keeps each toolchain in a directory of that name under its
 * `toolchains` directory; a toolchain it does not manage gives nothing.
 */
function rustupToolchain(sysroot: string): Record<string, string> {
  return path.basename(path.dirname(sysroot)) === "toolchains"
    ? { RUSTUP_TOOLCHAIN: path.basename(sysroot) }
    : {};
}

/**
 * Whether `executable` is there and is another file than `kept`. A test that
 * was stopped while Cargo built can leave none.
 */
async function replaced(executable: string, kept: string): Promise<boolean> {
  if (!await exists(executable, { isFile: true })) return false;
  const [now, before] = await Promise.all([
    Deno.stat(executable),
    Deno.stat(kept),
  ]);
  return now.ino !== before.ino || now.dev !== before.dev;
}

/** What makes Cargo instrument the workspace's crates, where there is a wrapper. */
function instrumented(wrapper: string | undefined): Record<string, string> {
  return wrapper === undefined ? {} : { RUSTC_WORKSPACE_WRAPPER: wrapper };
}

/**
 * The arguments that choose `target` from the packages a command selects,
 * written as one string, since no target's name holds a space.
 */
function targetArgs(target: PlannedTarget): string {
  return target.kind === "lib" ? "--lib" : `--${target.kind} ${target.name}`;
}

/**
 * The message `line` is.
 *
 * @throws where it is not JSON, or not an object.
 */
function parsedMessage(line: string): Record<string, unknown> {
  let message: unknown;
  try {
    message = JSON.parse(line);
  } catch (error) {
    throw new Error(`Cargo printed a message that is not one: ${line}`, {
      cause: error,
    });
  }
  if (!isObjectNotArray(message)) {
    throw new Error(`Cargo printed a message that is not one: ${line}`);
  }
  return message;
}

/**
 * Reads what a Cargo command printed: the binaries it built, the errors it
 * reported in each target, which each go to `say` as the compiler rendered
 * them, as every other diagnostic does, and the directories build scripts
 * named for native libraries.
 */
function messagesOf(
  root: string,
  printed: string,
  say: (rendered: string) => void,
): CargoMessages {
  const messages: CargoMessages = {
    artifacts: [],
    errors: new Map(),
    linked: [],
  };
  for (const line of printed.split("\n")) {
    if (line.trim() === "") continue;
    // `--message-format=json` makes every line Cargo prints a message.
    const message = parsedMessage(line);
    const artifact = artifactOf(root, message);
    if (artifact !== undefined) messages.artifacts.push(artifact);
    if (
      message.reason === "build-script-executed" &&
      Array.isArray(message.linked_paths)
    ) {
      for (const linked of message.linked_paths) {
        if (typeof linked !== "string") {
          throw new Error("Cargo printed a linked path that is not a path");
        }
        // A path a build script names may say what it holds: `native=/lib`.
        messages.linked.push(linked.replace(/^[a-z]+=/, ""));
      }
    }
    const diagnostic = diagnosticOf(root, message);
    if (diagnostic === undefined) continue;
    say(diagnostic.rendered);
    if (diagnostic.level === "error") {
      messages.errors.getOrInsertComputed(diagnostic.unit, () => new Set())
        .add(diagnostic.rendered);
    }
  }
  return messages;
}

/**
 * Helper for `Batch.#build()`, which reads which binary is each target's from
 * what Cargo printed: the one built to test it. A binary target is also built
 * plainly where tests start it, and that build runs no tests. A target Cargo
 * built no test binary for fails with the errors Cargo reported in it, and
 * with `exited`, what the command's status said, where there is that. Each
 * test runs with `env` beside the variables naming its package.
 */
function builtFrom(
  targets: readonly PlannedTarget[],
  messages: CargoMessages,
  exited: string | undefined,
  env: Record<string, string>,
): Build {
  const build: Build = { built: [], failed: [], started: [] };
  for (const target of targets) {
    const chosen = messages.artifacts.find((artifact) =>
      artifact.unit === target.unit && artifact.test
    );
    if (chosen === undefined) {
      build.failed.push({
        target,
        failure: [
          `Cargo built no test binary for ${target.unit}`,
          ...exited === undefined ? [] : [exited],
          ...messages.errors.get(target.unit) ?? allErrors(messages),
        ].join("\n"),
      });
      continue;
    }
    const directory = path.dirname(chosen.manifest);
    build.built.push({
      target,
      executable: chosen.executable,
      cwd: directory,
      env: {
        CARGO_MANIFEST_DIR: directory,
        CARGO_MANIFEST_PATH: chosen.manifest,
        CARGO_PKG_NAME: target.package,
        CARGO_CRATE_NAME: chosen.crate,
        ...env,
      },
    });
  }
  const byPackage = Map.groupBy(build.built, ({ cwd }) => cwd);
  for (const { executable, test, manifest } of messages.artifacts) {
    if (test) continue;
    const own = byPackage.get(path.dirname(manifest)) ?? [];
    build.started.push({
      executable,
      serves: new Set(own.map(({ target }) => target.unit)),
    });
  }
  return build;
}

/** Every error a Cargo command reported, each once. */
function allErrors(messages: CargoMessages): string[] {
  return [...new Set([...messages.errors.values()].flatMap((set) => [...set]))];
}

/**
 * Helper for `messagesOf()`, which reads one message Cargo printed as a
 * diagnostic of compiling a target, where it is one.
 */
function diagnosticOf(
  root: string,
  message: Record<string, unknown>,
): { unit: string; level: string; rendered: string } | undefined {
  if (
    message.reason !== "compiler-message" ||
    !isObjectNotArray(message.message) || !isObjectNotArray(message.target)
  ) {
    return undefined;
  }
  const { level, rendered } = message.message;
  const { src_path: source } = message.target;
  if (
    typeof level !== "string" || typeof rendered !== "string" ||
    typeof source !== "string"
  ) {
    return undefined;
  }
  return { unit: unitOf(root, source), level, rendered };
}

/** The repository-relative, slash-separated path of `source`. */
function unitOf(root: string, source: string): string {
  return path.relative(root, source).split(path.SEPARATOR).join("/");
}

/**
 * Helper for `messagesOf()`, which reads one message Cargo printed as the
 * binary it built, where it is one. A build script is built to run during the
 * build, and is neither a test nor something a test starts.
 */
function artifactOf(
  root: string,
  message: Record<string, unknown>,
): Artifact | undefined {
  if (
    message.reason !== "compiler-artifact" ||
    typeof message.executable !== "string" ||
    typeof message.manifest_path !== "string"
  ) {
    return undefined;
  }
  const { target, profile } = message;
  if (
    !isObjectNotArray(target) || typeof target.src_path !== "string" ||
    typeof target.name !== "string" || !Array.isArray(target.kind) ||
    target.kind.includes("custom-build") || !isObjectNotArray(profile) ||
    typeof profile.test !== "boolean"
  ) {
    return undefined;
  }
  return {
    unit: unitOf(root, target.src_path),
    executable: message.executable,
    test: profile.test,
    manifest: message.manifest_path,
    crate: target.name.replaceAll("-", "_"),
  };
}

/** How one test's process ended, as its result line says it. */
function verdictOf(
  test: Test,
  result: Deno.CommandOutput,
): { outcome: Outcome; failure?: string } {
  const decoder = new TextDecoder();
  const said = `${decoder.decode(result.stdout)}${
    decoder.decode(result.stderr)
  }`.trim();
  if (result.signal !== null) {
    return {
      outcome: "fail",
      failure: [`killed by ${result.signal}`, said].filter(Boolean).join("\n"),
    };
  }
  if (!result.success) return { outcome: "fail", failure: said };
  if (
    !test.built.target.harness || /^test result: ok\. 1 passed;/m.test(said)
  ) {
    return { outcome: "pass" };
  }
  return {
    outcome: "fail",
    failure: `${test.built.executable} ran no test named ${test.name}\n${said}`,
  };
}

if (import.meta.main) Deno.exit(await main(Deno.args));
