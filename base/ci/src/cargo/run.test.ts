import {
  readRegistered,
  readResults,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import type { CargoPlan, PlannedTarget } from "./plan.ts";
import { type DriverProcess, LIVE, main, type RunDeps } from "./run.ts";

const LIB = "core/sums/src/lib.rs";
const WHOLE = "core/sums/tests/figures.rs";
const OTHER = "core/other/src/lib.rs";

/** One process the scripted machine was asked to start. */
interface Started {
  command: string;
  args: string[];
  env: Record<string, string>;
}

/** How a scripted test binary answers being asked for one test. */
type Answer =
  | "pass"
  | "fail"
  | "none"
  | "killed"
  | { waits: true };

/** What the scripted machine holds: its binaries and how each test goes. */
interface Machine {
  root: string;
  work: string;
  tests: Record<string, string[]>;
  ignored?: Record<string, string[]>;
  answers?: Record<string, Answer>;
  failing?: Set<string>;
  coverage?: string;

  /** Whether `cargo metadata` names no target directory. */
  noTargetDirectory?: true;

  /** Whether the plan's `cargo build` steps fail. */
  buildFails?: true;

  /** Whether the plan's preparations fail. */
  prepareFails?: true;

  /** What Cargo prints as linked paths, where not the usual ones. */
  linked?: unknown[];

  /** What Cargo prints as linked paths in the plan's `cargo build` steps. */
  stepLinked?: string[];

  /** A line the build prints among its messages that is not one. */
  stray?: string;

  /** Whether the toolchain has no Cargo of its own. */
  noCargo?: true;

  /** A signal arrives while the batch asks a binary for its tests. */
  stopsListing?: true;

  /** The units whose binaries cannot list their tests. */
  unlistable?: Set<string>;

  /** The variables the driver is started with beyond the recording ones. */
  variables?: Record<string, string>;

  os?: typeof Deno.build.os;
}

const encoder = new TextEncoder();

/** A process that has ended with `code` after printing `stdout`. */
function ended(
  code: number,
  stdout = "",
  signal: Deno.Signal | null = null,
): DriverProcess {
  return {
    output: () =>
      Promise.resolve({
        success: code === 0 && signal === null,
        code,
        signal,
        stdout: encoder.encode(stdout),
        stderr: encoder.encode(""),
      }),
    kill: () => {},
  };
}

/** The test binary the scripted machine builds for `unit`. */
const binaryOf = (unit: string) =>
  `/target/debug/deps/${unit.replaceAll("/", "_")}`;

/** The programs that the scripted machine builds beside its test binaries. */
const PROGRAMS = ["build-script", "helper", "other-server", "server"];

/** Where the scripted `machine` builds the program `name`. */
const programOf = (machine: Machine, name: string) =>
  path.join(machine.work, "bin", name);

/** The dependencies of a driver running on the scripted `machine`. */
function scripted(machine: Machine, signal?: (stop: () => void) => void) {
  const started: Started[] = [];
  const logged: string[] = [];
  const diagnosed: string[] = [];
  const listeners = new Map<string, () => void>();
  const variables: Record<string, string> = {
    CF_TEST_RECORDS_DIR: path.join(machine.work, "spool"),
    CF_TEST_ROOT: machine.root,
    CF_TEST_SHUFFLE_SEED: "7",
    ...machine.variables,
  };
  const deps: RunDeps = {
    env: (name) => variables[name],
    os: machine.os ?? "linux",
    listen(name, listener) {
      listeners.set(name, listener);
      return () => listeners.delete(name);
    },
    log: (line) => logged.push(line),
    diagnose: (line) => diagnosed.push(line),
    spawn(command, options) {
      const args = [...options.args ?? []];
      started.push({ command, args, env: { ...options.env } });
      if (command === "cargo") return cargo(machine, args);
      if (command === "prepare") {
        return ended(machine.prepareFails ? 2 : 0, "prepared\n");
      }
      if (command === "rustc") {
        const printed = args[1] === "sysroot"
          ? `${machine.work}/toolchains/stable-h\n`
          : args[1] === "target-libdir"
          ? `${machine.work}/toolchains/stable-h/lib/rustlib/h/lib\n`
          : "host: h\n";
        return ended(0, printed);
      }
      if (command.endsWith("llvm-cov")) return ended(0, machine.coverage);
      if (command.endsWith("llvm-profdata")) return ended(0);
      if (command.endsWith("llvm-objdump")) return ended(0, " 3 __llvm_covmap");
      const unit = Object.keys(machine.tests).find((u) =>
        binaryOf(u) === command
      );
      if (unit === undefined) throw new Error(`no binary ${command}`);
      if (args[0] === "--list") {
        if (machine.unlistable?.has(unit)) return ended(101, "no listing");
        if (machine.stopsListing) listeners.get("SIGTERM")?.();
        const names = args.includes("--ignored")
          ? machine.ignored?.[unit] ?? []
          : machine.tests[unit]!;
        return ended(0, names.map((name) => `${name}: test\n`).join(""));
      }
      const answer = machine.answers?.[`${unit}::${args[0] ?? ""}`] ?? "pass";
      if (answer === "fail") return ended(101, "assertion failed");
      if (answer === "none") return ended(0, "test result: ok. 0 passed;");
      if (answer === "killed") return ended(1, "", "SIGSEGV");
      if (answer === "pass") {
        return ended(0, "running 1 test\ntest result: ok. 1 passed; 0 failed;");
      }
      let killed: (signal: Deno.Signal) => void = () => {};
      const exited = new Promise<Deno.CommandOutput>((resolve) => {
        killed = (signal) =>
          resolve({
            success: false,
            code: 1,
            signal,
            stdout: new Uint8Array(),
            stderr: new Uint8Array(),
          });
      });
      signal?.(() => listeners.get("SIGTERM")?.());
      return { output: () => exited, kill: killed };
    },
  };
  return { deps, started, logged, diagnosed };
}

/** The processes started for `cargo <subcommand>`, in order. */
function cargoRuns(started: readonly Started[], subcommand: string) {
  return started.filter(({ command, args }) =>
    command === "cargo" && args[0] === subcommand
  );
}

/** What `cargo` prints on the scripted machine for `args`. */
function cargo(machine: Machine, args: readonly string[]): DriverProcess {
  if (args[0] === "metadata") {
    return ended(
      0,
      JSON.stringify(
        machine.noTargetDirectory
          ? {}
          : { target_directory: path.join(machine.work, "target") },
      ),
    );
  }
  if (args[0] === "build") {
    if (machine.buildFails) {
      return ended(
        101,
        JSON.stringify({
          reason: "compiler-message",
          target: { src_path: `${machine.root}/core/tools/src/main.rs` },
          message: { level: "error", rendered: "error in tools" },
        }),
      );
    }
    const lines = [
      {
        reason: "compiler-artifact",
        executable: programOf(machine, "helper"),
        manifest_path: `${machine.root}/core/tools/Cargo.toml`,
        target: {
          kind: ["bin"],
          src_path: `${machine.root}/core/tools/src/main.rs`,
          name: "helper",
        },
        profile: { test: false },
      },
      {
        reason: "build-script-executed",
        linked_paths: machine.stepLinked ?? [],
      },
    ];
    return ended(0, lines.map((line) => JSON.stringify(line)).join("\n"));
  }
  // The driver selects the whole workspace: every package the machine holds.
  const packages = args.includes("--workspace")
    ? Object.keys(machine.tests).map((unit) => unit.split("/")[1]!)
    : [];
  const lines: string[] = [];
  for (const unit of Object.keys(machine.tests)) {
    const name = unit.split("/")[1]!;
    if (!packages.includes(name)) continue;
    if (machine.failing?.has(name)) {
      lines.push(JSON.stringify({
        reason: "compiler-message",
        target: { src_path: `${machine.root}/${unit}` },
        message: { level: "error", rendered: `error in ${name}` },
      }));
      continue;
    }
    lines.push(JSON.stringify({
      reason: "compiler-artifact",
      executable: binaryOf(unit),
      manifest_path: `${machine.root}/core/${name}/Cargo.toml`,
      target: { kind: ["test"], src_path: `${machine.root}/${unit}`, name },
      profile: { test: true },
    }));
    lines.push(JSON.stringify({
      reason: "compiler-message",
      target: { src_path: `${machine.root}/${unit}` },
      message: { level: "warning", rendered: "a warning" },
    }));
  }
  // A diagnostic carrying no rendering is not one the driver prints.
  lines.push(JSON.stringify({
    reason: "compiler-message",
    target: { src_path: `${machine.root}/core/sums/src/lib.rs` },
    message: { level: "note", rendered: null },
  }));
  if (machine.stray !== undefined) lines.push(machine.stray);
  // A library is an artifact with no binary to run.
  lines.push(JSON.stringify({ reason: "compiler-artifact", executable: null }));
  lines.push(JSON.stringify({
    reason: "compiler-artifact",
    executable: programOf(machine, "build-script"),
    manifest_path: `${machine.root}/core/sums/Cargo.toml`,
    target: {
      kind: ["custom-build"],
      src_path: `${machine.root}/core/sums/build.rs`,
      name: "build-script-build",
    },
    profile: { test: false },
  }));
  lines.push(JSON.stringify({
    reason: "build-script-executed",
    linked_paths: machine.linked ?? [
      "native=/opt/native",
      `${machine.work}/target/debug/build/sums/out`,
    ],
  }));

  lines.push(JSON.stringify({
    reason: "compiler-artifact",
    executable: programOf(machine, "server"),
    manifest_path: `${machine.root}/core/sums/Cargo.toml`,
    target: {
      kind: ["bin"],
      src_path: `${machine.root}/core/sums/src/main.rs`,
      name: "sums",
    },
    profile: { test: false },
  }));
  if (packages.includes("other")) {
    lines.push(JSON.stringify({
      reason: "compiler-artifact",
      executable: programOf(machine, "other-server"),
      manifest_path: `${machine.root}/core/other/Cargo.toml`,
      target: {
        kind: ["bin"],
        src_path: `${machine.root}/core/other/src/main.rs`,
        name: "other",
      },
      profile: { test: false },
    }));
  }
  const failed = packages.some((name) => machine.failing?.has(name));
  return ended(failed ? 101 : 0, `${lines.join("\n")}\n\n`);
}

/** Gives the scripted machine's toolchain its coverage tools. */
async function withCoverageTools(machine: Machine): Promise<void> {
  const bin = path.join(machine.work, "toolchains/stable-h/lib/rustlib/h/bin");
  await Deno.mkdir(bin, { recursive: true });
  await Deno.writeTextFile(path.join(bin, "llvm-profdata"), "");
  await Deno.writeTextFile(path.join(bin, "llvm-cov"), "");
  await Deno.writeTextFile(path.join(bin, "llvm-objdump"), "");
}

/** A planned target of the scripted machine. */
function planned(
  unit: string,
  overrides: Partial<PlannedTarget> = {},
): PlannedTarget {
  const name = unit.split("/")[1]!;
  return {
    unit,
    package: name,
    kind: "lib",
    name,
    harness: true,
    ...overrides,
  };
}

/** Writes `plan`, filled in for `machine`, and returns its path. */
async function planFile(
  machine: Machine,
  plan: Partial<CargoPlan>,
): Promise<string> {
  const file = path.join(machine.work, "plan.json");
  const targets = plan.targets ?? [planned(LIB)];
  const full: CargoPlan = {
    root: machine.root,
    workspace: `${machine.root}/core`,
    cargoArgs: ["--locked"],
    features: [],
    env: { CARGO_PROFILE_DEV_DEBUG: "0" },
    builds: [],
    prepares: [],
    ignored: "skip",
    targets,
    coverage: [],
    jobs: 1,
    ...plan,
  };
  await Deno.writeTextFile(file, JSON.stringify(full));
  return file;
}

/** What the driver recorded on the scripted machine. */
async function recorded(machine: Machine) {
  const spool = path.join(machine.work, "spool");
  const results = await readResults(spool, {
    place: () => ({ kind: "unit", scope: "core", qualifiedByFile: true }),
  });
  const outcome = (record: TestRecord) =>
    [record.test.n, record.outcome] as const;
  return {
    ...results,
    outcomes: Object.fromEntries(
      [...results.records, ...results.listed].map(outcome),
    ),
    registered: await readRegistered(spool, { qualifiedByFile: true }),
  };
}

describe("run", () => {
  const made: string[] = [];

  /** A scripted machine whose files live in a directory of its own. */
  async function machineWith(
    machine: Omit<Machine, "root" | "work">,
  ): Promise<Machine> {
    const work = await Deno.makeTempDir();
    made.push(work);
    await Deno.mkdir(path.join(work, "toolchains/stable-h/bin"), {
      recursive: true,
    });
    if (!machine.noCargo) {
      await Deno.writeTextFile(
        path.join(work, "toolchains/stable-h/bin/cargo"),
        "",
      );
    }
    const full = { root: `${work}/repository`, work, ...machine };
    await Deno.mkdir(path.join(work, "bin"));
    for (const name of PROGRAMS) {
      await Deno.writeTextFile(programOf(full, name), name);
    }
    return full;
  }

  afterEach(async () => {
    for (const dir of made.splice(0)) await removeDirectory(dir);
  });

  describe("LIVE", () => {
    it("starts processes and listens for signals on this machine", async () => {
      const process = LIVE.spawn(Deno.execPath(), {
        args: ["eval", "console.log(1)"],
        stdout: "piped",
        env: { LIVE_VARIABLE: "1" },
      });
      process.kill("SIGCONT");
      const output = await process.output();
      expect(new TextDecoder().decode(output.stdout)).toBe("1\n");
      const remove = LIVE.listen("SIGINT", () => {});
      remove();
      expect(LIVE.env("PATH")).toBe(Deno.env.get("PATH"));
    });
  });

  describe("main()", () => {
    it("records each test's outcome, and skips what the list or the code asks", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds", "slow", "broken", "late", "empty"] },
        ignored: { [LIB]: ["late"] },
        answers: { [`${LIB}::broken`]: "fail", [`${LIB}::empty`]: "none" },
      });
      const skipList = path.join(machine.work, "skip.json");
      await Deno.writeTextFile(skipList, JSON.stringify({ [LIB]: ["slow"] }));
      const { deps, started, logged, diagnosed } = scripted(machine);
      const env = deps.env;
      deps.env = (name) => name === "CF_TEST_SKIP_LIST" ? skipList : env(name);
      expect(await main([await planFile(machine, {})], deps)).toBe(1);
      const results = await recorded(machine);
      expect(results.outcomes).toEqual({
        [`${LIB}::adds`]: "pass",
        [`${LIB}::slow`]: "skip",
        [`${LIB}::broken`]: "fail",
        [`${LIB}::late`]: "skip",
        [`${LIB}::empty`]: "fail",
      });
      expect(results.listed.map((record) => record.test.n)).toEqual([
        `${LIB}::slow`,
      ]);
      expect([...results.failures.values()].sort()).toEqual([
        `${binaryOf(LIB)} ran no test named empty\ntest result: ok. 0 passed;`,
        "assertion failed",
      ]);
      expect(results.registered.get(LIB)?.size).toBe(5);
      const run = started.filter(({ command, args }) =>
        command === binaryOf(LIB) && args[0] !== "--list"
      );
      expect(run.map(({ args }) => args)).toContainEqual([
        "adds",
        "--exact",
        "--test-threads=1",
      ]);
      expect(run[0]!.env).toMatchObject({
        CARGO_PROFILE_DEV_DEBUG: "0",
        CARGO_MANIFEST_DIR: `${machine.root}/core/sums`,
        CARGO_PKG_NAME: "sums",
        CARGO_CRATE_NAME: "sums",
      });
      expect(logged).toContain("1 passed, 2 failed, 2 skipped");
      // What the compiler said goes where the compiler would have said it.
      expect(diagnosed).toEqual(["a warning"]);
      expect(logged).not.toContain("a warning");
    });

    it("records a target whose binary lists no tests as one skipped test", async () => {
      const machine = await machineWith({ tests: { [LIB]: [] } });
      const { deps, started } = scripted(machine);
      expect(await main([await planFile(machine, {})], deps)).toBe(0);
      expect((await recorded(machine)).outcomes).toEqual({
        [`${LIB}::sums`]: "skip",
      });
      expect(started.filter(({ args }) => args.includes("--exact")))
        .toEqual([]);
    });

    it("runs a binary without Rust's test harness whole, as one test", async () => {
      const machine = await machineWith({
        tests: { [WHOLE]: [] },
        answers: { [`${WHOLE}::`]: "fail" },
      });
      const { deps, started } = scripted(machine);
      const plan = await planFile(machine, {
        targets: [planned(WHOLE, {
          kind: "test",
          name: "figures",
          harness: false,
        })],
      });
      expect(await main([plan], deps)).toBe(1);
      expect((await recorded(machine)).outcomes).toEqual({
        [`${WHOLE}::figures`]: "fail",
      });
      expect(started.filter(({ command }) => command === binaryOf(WHOLE)))
        .toEqual([expect.objectContaining({ args: [] })]);
    });

    it("fails a test whose process a signal ended", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["crashes"] },
        answers: { [`${LIB}::crashes`]: "killed" },
      });
      const { deps } = scripted(machine);
      expect(await main([await planFile(machine, {})], deps)).toBe(1);
      const results = await recorded(machine);
      expect([...results.failures.values()]).toEqual(["killed by SIGSEGV"]);
    });

    it("runs the ignored tests where the plan asks for them", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds", "late"] },
        ignored: { [LIB]: ["late"] },
      });
      const only = scripted(machine);
      expect(
        await main([await planFile(machine, { ignored: "only" })], only.deps),
      ).toBe(0);
      expect(
        only.started.filter(({ args }) => args.includes("--exact")).map((
          { args },
        ) => args),
      ).toEqual([["late", "--exact", "--test-threads=1", "--ignored"]]);
    });

    it("fails the targets that do not build, with Cargo's errors, and runs the rest", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"], [OTHER]: ["works"] },
        failing: new Set(["sums"]),
      });
      const { deps } = scripted(machine);
      const plan = await planFile(machine, {
        targets: [planned(LIB), planned(OTHER)],
      });
      expect(await main([plan], deps)).toBe(1);
      const results = await recorded(machine);
      expect(results.outcomes).toEqual({
        [LIB]: "fail",
        [`${OTHER}::works`]: "pass",
      });
      expect([...results.failures.values()]).toEqual([
        `Cargo built no test binary for ${LIB}\n` +
        "`cargo test --no-run --no-fail-fast --lib --workspace --locked` " +
        "exited 101\nerror in sums",
      ]);
    });

    it("runs the plan's builds before its tests, with its arguments", async () => {
      const machine = await machineWith({ tests: { [LIB]: ["adds"] } });
      const { deps, started } = scripted(machine);
      const plan = await planFile(machine, {
        builds: [{ bins: ["helper"], units: [LIB] }],
      });
      expect(await main([plan], deps)).toBe(0);
      const [build] = cargoRuns(started, "build");
      const [test] = cargoRuns(started, "test");
      expect(build!.args).toEqual([
        "build",
        "--workspace",
        "--bin",
        "helper",
        "--locked",
        "--message-format=json",
      ]);
      expect(test!.args).toEqual([
        "test",
        "--no-run",
        "--no-fail-fast",
        "--lib",
        "--workspace",
        "--locked",
        "--message-format=json",
      ]);
      expect(started.indexOf(build!)).toBeLessThan(started.indexOf(test!));
      expect(test!.env.LLVM_PROFILE_FILE).toBeUndefined();
      expect(test!.env.RUSTC_WORKSPACE_WRAPPER).toBeUndefined();
    });

    it("measures the planned units' tests and writes their coverage", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"], [OTHER]: ["works"] },
        coverage: "SF:/outside/lib.rs\nDA:1,1\nend_of_record\n",
      });
      await withCoverageTools(machine);
      const { deps, started } = scripted(machine);
      const profiles = path.join(
        machine.work,
        "cargo-run/profiles/core__sums__src__lib.rs",
      );
      const reported: string[] = [];
      deps.spawn = ((spawn) => (command, options) => {
        // An instrumented test binary writes its profile as it runs. This one
        // also builds a program again, as Cargo does it, and removes another.
        if (command === binaryOf(LIB) && options.args?.[0] === "adds") {
          Deno.mkdirSync(profiles, { recursive: true });
          Deno.writeTextFileSync(path.join(profiles, "1.profraw"), "");
          Deno.removeSync(programOf(machine, "server"));
          Deno.writeTextFileSync(programOf(machine, "server"), "server again");
          Deno.removeSync(programOf(machine, "helper"));
        }
        if (command.endsWith("llvm-cov")) {
          for (const arg of options.args?.slice(-7) ?? []) {
            const program = arg.startsWith(machine.work);
            reported.push(program ? Deno.readTextFileSync(arg) : arg);
          }
        }
        return spawn(command, options);
      })(deps.spawn);
      const directory = path.join(machine.work, "coverage/core__sums");
      const plan = await planFile(machine, {
        targets: [planned(LIB), planned(OTHER)],
        coverage: [{ directory, units: [LIB] }],
        // Two steps can build the same program.
        builds: [1, 2].map(() => ({ bins: ["helper"], units: [LIB] })),
      });
      expect(await main([plan], deps)).toBe(0);
      const wrapper = path.join(machine.work, "target/instrument-coverage");
      const unmeasured = path.join(
        machine.work,
        "cargo-run/unmeasured/%p-%m.profraw",
      );
      // It hands rustc every variable Cargo gave it, one whose name holds a
      // hyphen included, and the flag that instruments the crate.
      const printedFor = async (...args: string[]) => {
        const { stdout } = await new Deno.Command(wrapper, {
          args: [
            "python3",
            "-c",
            'import os, sys; print(os.environ["CARGO_BIN_EXE_a-b"], *sys.argv[1:])',
            ...args,
          ],
          env: { "CARGO_BIN_EXE_a-b": "/bin/a-b" },
        }).output();
        return new TextDecoder().decode(stdout);
      };
      expect(await printedFor("--target", "x86_64-unknown-linux-gnu")).toBe(
        "/bin/a-b --target x86_64-unknown-linux-gnu -C instrument-coverage\n",
      );
      expect(await printedFor("--target", "wasm32-unknown-unknown")).toBe(
        "/bin/a-b --target wasm32-unknown-unknown\n",
      );
      const tests = started.filter(({ args }) => args.includes("--exact"));
      expect(
        tests.map(({ command, env }) => [command, env.LLVM_PROFILE_FILE]),
      ).toEqual(expect.arrayContaining([
        [binaryOf(LIB), path.join(profiles, "%p-%m.profraw")],
        [binaryOf(OTHER), unmeasured],
      ]));
      // A program that a test builds itself is instrumented too.
      for (const { env } of tests) {
        expect(env.RUSTC_WORKSPACE_WRAPPER).toBe(wrapper);
      }
      // A measured unit's listing counts its lines unrun, and what else no
      // measured test starts writes its profile out of the checkout.
      for (const { command, args, env } of started) {
        if (
          command === binaryOf(LIB) &&
          args.join(" ") === "--list --format terse"
        ) {
          expect(env.LLVM_PROFILE_FILE).toBe(
            path.join(profiles, "%p-%m.profraw"),
          );
        } else if (command === "cargo" || args[0] === "--list") {
          expect(env.LLVM_PROFILE_FILE).toBe(unmeasured);
        }
      }
      expect(
        started.find(({ args }) => args[0] === "test")?.env
          .RUSTC_WORKSPACE_WRAPPER,
      ).toBe(wrapper);
      // The program from before a test built it again ran the other tests.
      // Another package's binary compiles the same code apart.
      expect(reported).toEqual([
        binaryOf(LIB),
        "-object",
        "server",
        "-object",
        "server again",
        "-object",
        "helper",
      ]);
      const reports = [...Deno.readDirSync(directory)];
      expect(reports.length).toBe(1);
      // The scripted report names only a file outside the checkout.
      expect(
        Deno.readTextFileSync(path.join(directory, reports[0]!.name)),
      ).toBe("");
    });

    it("writes no coverage for a member none of whose tests ran", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"], [OTHER]: ["works"] },
        failing: new Set(["other"]),
      });
      await withCoverageTools(machine);
      const { deps, started } = scripted(machine);
      const directory = path.join(machine.work, "coverage/core__sums");
      const plan = await planFile(machine, {
        targets: [planned(LIB), planned(OTHER)],
        coverage: [{ directory, units: [LIB, OTHER] }],
        ignored: "only",
      });
      expect(await main([plan], deps)).toBe(1);
      expect(started.some(({ command }) => command.endsWith("llvm-cov")))
        .toBe(false);
      expect(
        await Deno.stat(directory).then(() => true, () => false),
      ).toBe(false);
    });

    it("throws where `cargo metadata` names no target directory to measure in", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"] },
        noTargetDirectory: true,
      });
      await withCoverageTools(machine);
      const { deps } = scripted(machine);
      const plan = await planFile(machine, {
        coverage: [{ directory: "/nowhere", units: [LIB] }],
      });
      await expect(main([plan], deps)).rejects.toThrow(
        "named no target directory",
      );
    });

    it("throws before building where a measuring batch's toolchain has no coverage tools", async () => {
      const machine = await machineWith({ tests: { [LIB]: ["adds"] } });
      const { deps, started } = scripted(machine);
      const plan = await planFile(machine, {
        coverage: [{ directory: "/nowhere", units: [LIB] }],
      });
      await expect(main([plan], deps)).rejects.toThrow(
        "`rustup component add llvm-tools`",
      );
      expect(started.map(({ command }) => command)).toEqual(["rustc", "rustc"]);
    });

    it("keeps a coverage wrapper that is already as it should be", async () => {
      const machine = await machineWith({ tests: { [LIB]: ["adds"] } });
      await withCoverageTools(machine);
      const wrapper = path.join(machine.work, "target/instrument-coverage");
      const plan = await planFile(machine, {
        coverage: [{ directory: path.join(machine.work, "c"), units: [LIB] }],
      });
      expect(await main([plan], scripted(machine).deps)).toBe(0);
      const before = (await Deno.stat(wrapper)).ino;
      expect(await main([plan], scripted(machine).deps)).toBe(0);
      expect((await Deno.stat(wrapper)).ino).toBe(before);
      expect([...Deno.readDirSync(path.dirname(wrapper))].map((e) => e.name))
        .toEqual(["instrument-coverage"]);
    });

    it("runs the plan's preparations first, and fails every target where one fails", async () => {
      const machine = await machineWith({ tests: { [LIB]: ["adds"] } });
      const { deps, started, logged } = scripted(machine);
      const plan = await planFile(machine, {
        prepares: [{ program: "prepare", args: ["fixtures"] }],
      });
      expect(await main([plan], deps)).toBe(0);
      const prepared = started.findIndex(({ command }) =>
        command === "prepare"
      );
      expect(started[prepared]).toMatchObject({
        args: ["fixtures"],
        env: { CARGO_PROFILE_DEV_DEBUG: "0" },
      });
      expect(prepared).toBeLessThan(
        started.indexOf(cargoRuns(started, "test")[0]!),
      );
      expect(logged).toContain("prepared");
      const failing = await machineWith({
        tests: { [LIB]: ["adds"] },
        prepareFails: true,
      });
      const broken = scripted(failing);
      const again = await planFile(failing, {
        prepares: [{ program: "prepare", args: ["fixtures"] }],
      });
      expect(await main([again], broken.deps)).toBe(1);
      expect([...(await recorded(failing)).failures.values()]).toEqual([
        "`prepare fixtures` exited 2\nprepared",
      ]);
      expect(cargoRuns(broken.started, "test")).toEqual([]);
    });

    it("fails every target where a build the tests need fails", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"], [OTHER]: ["works"] },
        buildFails: true,
      });
      const { deps, started } = scripted(machine);
      const plan = await planFile(machine, {
        targets: [planned(LIB), planned(OTHER)],
        builds: [{ bins: ["helper"], units: [LIB] }],
      });
      expect(await main([plan], deps)).toBe(1);
      const results = await recorded(machine);
      expect(results.outcomes).toEqual({ [LIB]: "fail", [OTHER]: "fail" });
      expect([...results.failures.values()][0]).toBe(
        "`cargo build --workspace --bin helper --locked` exited 101\n" +
          "error in tools",
      );
      expect(cargoRuns(started, "test")).toEqual([]);
    });

    it("fails a target whose binary cannot list its tests, and runs the rest", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"], [OTHER]: ["works"] },
        unlistable: new Set([LIB]),
      });
      const { deps } = scripted(machine);
      const plan = await planFile(machine, {
        targets: [planned(LIB), planned(OTHER)],
      });
      expect(await main([plan], deps)).toBe(1);
      const results = await recorded(machine);
      expect(results.outcomes).toEqual({
        [LIB]: "fail",
        [`${OTHER}::works`]: "pass",
      });
      expect(results.registered.has(LIB)).toBe(false);
    });

    it("runs each test with the library search path Cargo would give it", async () => {
      let work = "";
      const search = async (
        os: typeof Deno.build.os,
        variables: Record<string, string>,
        env: Record<string, string> = {},
      ) => {
        const machine = await machineWith({
          tests: { [LIB]: ["adds"] },
          os,
          variables,
        });
        work = machine.work;
        const { deps, started } = scripted(machine);
        await main([await planFile(machine, { env })], deps);
        return started.find(({ args }) => args.includes("--exact"))!.env;
      };
      // The build's own directories, the build script's directory inside the
      // target directory and not the system one, and the toolchain's.
      const ours = () =>
        `/target/debug/deps:/target/debug:${work}/target/debug/build/sums/out:` +
        `${work}/toolchains/stable-h/lib/rustlib/h/lib`;
      const linux = await search("linux", { LD_LIBRARY_PATH: "/usr/lib/x" });
      expect(linux.LD_LIBRARY_PATH).toBe(`${ours()}:/usr/lib/x`);
      expect(linux.CARGO).toBe(`${work}/toolchains/stable-h/bin/cargo`);
      // As rustup does for what `cargo test` starts, so that a test starting
      // Cargo builds with the same toolchain wherever it runs.
      expect(linux.RUSTUP_TOOLCHAIN).toBe("stable-h");
      const planned = await search("linux", { LD_LIBRARY_PATH: "/usr/lib/x" }, {
        LD_LIBRARY_PATH: "/suite/lib",
      });
      expect(planned.LD_LIBRARY_PATH).toBe(`${ours()}:/suite/lib`);
      const darwin = await search("darwin", { HOME: "/Users/me" });
      expect(darwin.DYLD_FALLBACK_LIBRARY_PATH).toBe(
        `${ours()}:/Users/me/lib:/usr/local/lib:/usr/lib`,
      );
      const emptied = await search("darwin", { HOME: "/Users/me" }, {
        DYLD_FALLBACK_LIBRARY_PATH: "",
      });
      expect(emptied.DYLD_FALLBACK_LIBRARY_PATH).toBe(
        `${ours()}:/Users/me/lib:/usr/local/lib:/usr/lib`,
      );
      expect((await search("freebsd", {})).LD_LIBRARY_PATH).toBe(ours());
    });

    it("searches the libraries that a build step's program was linked with", async () => {
      const machine = await machineWith({ tests: { [LIB]: ["adds"] } });
      const library = path.join(machine.work, "target/debug/build/tools/out");
      machine.stepLinked = [`native=${library}`];
      machine.os = "linux";
      const { deps, started } = scripted(machine);
      const plan = await planFile(machine, {
        builds: [{ bins: ["helper"], units: [LIB] }],
      });
      expect(await main([plan], deps)).toBe(0);
      const { env } = started.find(({ args }) => args.includes("--exact"))!;
      expect(env.LD_LIBRARY_PATH!.split(":")).toContain(library);
    });

    it("stops the tests it is running when a signal arrives, and records none of them", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["waits"] },
        answers: { [`${LIB}::waits`]: { waits: true } },
      });
      const { deps } = scripted(machine, (stop) => queueMicrotask(stop));
      expect(await main([await planFile(machine, {})], deps)).toBe(143);
      expect((await recorded(machine)).records).toEqual([]);
    });

    it("stops a build a signal arrives during", async () => {
      const machine = await machineWith({ tests: { [LIB]: ["adds"] } });
      const { deps } = scripted(machine);
      deps.spawn = ((spawn) => (command, options) => {
        if (command !== "cargo" || options.args?.[0] !== "test") {
          return spawn(command, options);
        }
        let killed: (signal: Deno.Signal) => void = () => {};
        const exited = new Promise<Deno.CommandOutput>((resolve) => {
          killed = (signal) =>
            resolve({
              success: false,
              code: 1,
              signal,
              stdout: new Uint8Array(),
              stderr: new Uint8Array(),
            });
        });
        queueMicrotask(() => stopping());
        return { output: () => exited, kill: killed };
      })(deps.spawn);
      let stopping = () => {};
      const listen = deps.listen;
      deps.listen = (signal, listener) => {
        if (signal === "SIGINT") stopping = listener;
        return listen(signal, listener);
      };
      expect(await main([await planFile(machine, {})], deps)).toBe(130);
      expect((await recorded(machine)).records).toEqual([]);
    });

    it("exits with an error when run as a script without a plan", async () => {
      const output = await new Deno.Command(Deno.execPath(), {
        args: ["run", "-A", "--frozen", "run.ts"],
        cwd: path.dirname(path.fromFileUrl(import.meta.url)),
        stdout: "null",
        stderr: "piped",
      }).output();
      expect(output.success).toBe(false);
      expect(new TextDecoder().decode(output.stderr)).toContain(
        "usage: run.ts <plan>",
      );
    });

    it("stops before asking a binary anything more once a signal arrives", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"] },
        stopsListing: true,
      });
      const { deps, started } = scripted(machine);
      expect(await main([await planFile(machine, {})], deps)).toBe(143);
      expect(started.filter(({ args }) => args[0] === "--list").length)
        .toBe(1);
      expect((await recorded(machine)).records).toEqual([]);
    });

    it("throws for a toolchain without Cargo, or Cargo output it cannot read", async () => {
      const bare = await machineWith({
        tests: { [LIB]: ["adds"] },
        noCargo: true,
      });
      await expect(
        main([await planFile(bare, {})], scripted(bare).deps),
      ).rejects.toThrow("has no Cargo");
      const odd = await machineWith({
        tests: { [LIB]: ["adds"] },
        linked: [3],
      });
      await expect(main([await planFile(odd, {})], scripted(odd).deps)).rejects
        .toThrow("a linked path that is not a path");
      for (const stray of ["[]", "not json"]) {
        const machine = await machineWith({
          tests: { [LIB]: ["adds"] },
          stray,
        });
        await expect(
          main([await planFile(machine, {})], scripted(machine).deps),
        )
          .rejects.toThrow(`Cargo printed a message that is not one: ${stray}`);
      }
    });

    it("writes no coverage for a member whose targets did not build", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"] },
        failing: new Set(["sums"]),
      });
      await withCoverageTools(machine);
      const { deps, started } = scripted(machine);
      const directory = path.join(machine.work, "coverage/core__sums");
      const plan = await planFile(machine, {
        coverage: [{ directory, units: [LIB] }],
      });
      expect(await main([plan], deps)).toBe(1);
      expect(started.some(({ command }) => command.endsWith("llvm-cov")))
        .toBe(false);
    });

    it("throws for a usage it does not take, and a skip list it cannot read", async () => {
      const machine = await machineWith({ tests: { [LIB]: ["adds"] } });
      const { deps } = scripted(machine);
      await expect(main([], deps)).rejects.toThrow("usage: run.ts <plan>");
      const skipList = path.join(machine.work, "skip.json");
      await Deno.writeTextFile(skipList, "[]");
      deps.env = (name) => name === "CF_TEST_SKIP_LIST" ? skipList : undefined;
      await expect(main([await planFile(machine, {})], deps)).rejects.toThrow(
        "is not one",
      );
    });

    it("selects the whole workspace and each target kind once", async () => {
      const machine = await machineWith({
        tests: { [LIB]: ["adds"], [WHOLE]: [], [OTHER]: ["works"] },
      });
      const { deps, started } = scripted(machine);
      const plan = await planFile(machine, {
        features: ["sums/search", "verbose"],
        targets: [
          planned(LIB),
          planned(OTHER),
          planned(WHOLE, { kind: "test", name: "figures", harness: false }),
        ],
      });
      expect(await main([plan], deps)).toBe(0);
      expect(cargoRuns(started, "test")[0]!.args).toEqual([
        "test",
        "--no-run",
        "--no-fail-fast",
        "--lib",
        "--test",
        "figures",
        "--workspace",
        "--features",
        "sums/search,verbose",
        "--locked",
        "--message-format=json",
      ]);
    });

    it("fails a target Cargo builds no test binary for, though it exits cleanly", async () => {
      const machine = await machineWith({ tests: {} });
      const { deps } = scripted(machine);
      expect(await main([await planFile(machine, {})], deps)).toBe(1);
      expect([...(await recorded(machine)).failures.values()]).toEqual([
        `Cargo built no test binary for ${LIB}`,
      ]);
    });
  });
});
