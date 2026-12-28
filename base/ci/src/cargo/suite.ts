/**
 * Suites of Rust tests: one Cargo build configuration's test targets, each a
 * unit, run by the driver in `./run.ts`, which records each test as the test
 * module records a Deno test.
 */

import {
  skipListOf,
  unqualifiedName,
} from "@commonfabric/test-support/records";
import * as path from "@std/path";
import {
  claimsIdentity,
  type MeasuredSet,
  measuringInto,
  type ReachedBy,
  reachedByChange,
  type RecordSurface,
  type Suite,
  writeBatchSkipList,
} from "../test-topology/suite.ts";
import type { CargoPlan, IgnoredTests, PlannedCoverage } from "./plan.ts";
import type { CrateReach } from "./reach.ts";
import { type CargoTarget, featuresOff } from "./targets.ts";

/** The driver a batch of a suite of Rust tests runs. */
const DRIVER = path.fromFileUrl(new URL("./run.ts", import.meta.url));

/**
 * One `cargo build` a batch runs before it builds its tests, of binaries
 * some of its tests start. It selects the whole workspace, as every build of
 * every batch does.
 */
export interface CargoBuild {
  /** The binaries it builds, by name. */
  bins: readonly string[];

  /** The packages holding them. A change that reaches one reaches `for`. */
  packages?: readonly string[];

  /**
   * The units whose tests need what it builds. A batch holding none of them
   * does not run it.
   */
  for: readonly string[];
}

/** One command a batch runs before anything is built. */
export interface CargoPreparation {
  /** The program and its arguments, run from the repository root. */
  command: readonly [string, ...string[]];

  /**
   * The units whose tests need what it makes. A batch holding none of them
   * does not run it.
   */
  for: readonly string[];
}

/** What a suite of Rust tests is built from. */
export interface CargoSuiteOptions {
  id: string;
  variant?: string;

  /** Its setup, among which the capability that provides Cargo. */
  needs: readonly string[];

  /** The directory holding the workspace manifest, repository-relative. */
  workspace: string;

  /** The targets it runs, as `cargoTargets()` reads them. */
  targets: readonly CargoTarget[];

  /**
   * The kind and scope its tests are recorded under. Every name is qualified
   * by its target's root source file, since two targets of one scope can
   * hold tests of one name.
   */
  records: RecordSurface;

  /**
   * Arguments every `cargo` command of the suite takes, such as `--locked`.
   * The targets a batch runs are chosen by kind and name from the whole
   * workspace, and nothing here may choose others.
   */
  cargoArgs?: readonly string[];

  /**
   * The features its tests are built with, as `cargo test --features` takes
   * them: `name` for that feature of each package that has it, and
   * `package/name` for one package's.
   */
  features?: readonly string[];

  /** Variables every command and every test of the suite is run with. */
  env?: Record<string, string>;

  /**
   * The `cargo build` steps a batch runs before it builds its tests, such as
   * one building a binary of another package that some of its tests start.
   */
  builds?: readonly CargoBuild[];

  /**
   * The commands a batch runs before anything is built, such as one writing
   * fixtures that some of its tests read.
   */
  prepares?: readonly CargoPreparation[];

  /** Which tests marked `#[ignore]` it runs. Absent, none of them. */
  ignored?: Exclude<IgnoredTests, "skip">;

  /** What its coverage is gated on, where anything is. */
  measured?: readonly MeasuredSet[];

  /**
   * What makes every test of a unit mandatory, by unit. Of a unit that none
   * of these names, a change makes mandatory only the tests that are written
   * in a file it changes.
   */
  reachedBy?: ReadonlyMap<string, ReachedBy>;

  /** How far a change is from the workspace's crates. */
  reach?: CrateReach;

  /** How many of its tests run at once. Absent, one for each processor. */
  jobs?: number;
}

/**
 * A suite of one Cargo build configuration's test targets, each target a
 * unit named by its root source file.
 *
 * A batch is one invocation of the driver, which builds exactly its
 * targets, runs each test in a process of its own in the order the run's
 * seed shuffles them into, and writes each one's result into the spool. A
 * target whose binary is not Rust's test harness cannot be asked for one of
 * its tests, so the driver runs it whole and records it as one test named
 * for the target.
 *
 * @throws where two targets name one file, which would be one unit; where a
 * target needs a feature the suite does not turn on, which Cargo would refuse
 * to build; and where a suite running only ignored tests holds a target
 * without Rust's test harness, which has none.
 */
export function cargoSuite(options: CargoSuiteOptions): Suite {
  const features = new Set(options.features);
  const byUnit = new Map<string, CargoTarget>();
  for (const target of options.targets) {
    if (byUnit.has(target.unit)) {
      throw new Error(
        `the suite ${options.id} holds two targets rooted at ${target.unit}`,
      );
    }
    const off = featuresOff(target, [...features], options.cargoArgs);
    if (off.length > 0) {
      throw new Error(
        `the suite ${options.id} holds ${target.unit}, which Cargo builds ` +
          `only with the features ${off.join(", ")} turned on`,
      );
    }
    if (options.ignored === "only" && !target.harness) {
      throw new Error(
        `the suite ${options.id} runs only ignored tests, and ${target.unit} ` +
          "runs without Rust's test harness, so it has none",
      );
    }
    byUnit.set(target.unit, target);
  }
  // A step for a unit the suite does not hold would never run.
  for (
    const unit of [...options.builds ?? [], ...options.prepares ?? []]
      .flatMap((step) => step.for)
  ) {
    if (!byUnit.has(unit)) {
      throw new Error(
        `the suite ${options.id} prepares for ${unit}, which it does not run`,
      );
    }
  }
  const reachedBy = options.reachedBy ?? new Map<string, ReachedBy>();
  for (const unit of reachedBy.keys()) {
    if (!byUnit.has(unit)) {
      throw new Error(
        `the suite ${options.id} says what reaches ${unit}, which it does ` +
          "not run",
      );
    }
  }
  const records = { ...options.records, qualifiedByFile: true };
  const targetOf = (unit: string): CargoTarget => {
    const target = byUnit.get(unit);
    if (target === undefined) {
      throw new Error(`the suite ${options.id} holds no unit ${unit}`);
    }
    return target;
  };
  const suite: Suite = {
    id: options.id,
    recordSurfaces: [options.records],
    ...(options.variant === undefined ? {} : { variant: options.variant }),
    needs: options.needs,
    units: [...byUnit.keys()],
    unavailable: [],
    // The driver reads the skip list under the root source file of each
    // target whose binary is Rust's test harness, and runs any other whole.
    whole: options.targets.filter(({ harness }) => !harness).map(({ unit }) =>
      unit
    ),
    ...(options.measured === undefined ? {} : { measured: options.measured }),

    unitsForChange(changed) {
      return [...reachedBy].filter(([, paths]) =>
        reachedByChange(paths, changed)
      ).map(([unit]) => unit);
    },

    sourcesOf(unit) {
      return byUnit.get(unit)?.sources ?? [];
    },

    stepsFrom(changed) {
      const reached = options.reach?.(changed);
      if (reached === undefined) return new Map();
      const { crates, units } = reached;
      const steps = new Map<string, number>();
      const reach = (unit: string, at: number | undefined) => {
        const was = steps.get(unit) ?? Infinity;
        if (at !== undefined && at < was) steps.set(unit, at);
      };
      for (const target of options.targets) {
        reach(target.unit, crates.get(target.package));
        reach(target.unit, units.get(target.unit));
      }
      for (const { packages, for: units } of options.builds ?? []) {
        for (const name of packages ?? []) {
          const at = crates.get(name);
          if (at === undefined) continue;
          for (const unit of units) reach(unit, at + 1);
        }
      }
      return steps;
    },

    // Integration tests are selected from the workspace, which builds them
    // with the features a batch does. `--lib` would select every library so.
    // The libraries and each other target are selected in their packages, with
    // the features that the rest of the workspace turns on in them.
    byHand(units) {
      const chosen = new Set(units);
      const targets = units.map(targetOf);
      const env = Object.entries(options.env ?? {}).map(([name, value]) =>
        `${name}=${value} `
      ).join("");
      const cargo = (verb: string, ...args: string[]) =>
        `(cd ${options.workspace} && ${env}${
          ["cargo", verb, ...options.cargoArgs ?? [], ...args].join(" ")
        })`;
      const needed = <Step extends { for: readonly string[] }>(
        steps: readonly Step[] | undefined,
      ) =>
        (steps ?? []).filter((step) => step.for.some((at) => chosen.has(at)));
      const test = (selection: string[], held: readonly CargoTarget[]) => {
        const on = new Set([
          ...features,
          ...held.flatMap((target) =>
            [
              ...target.requiredFeatures,
              ...selection.includes("--workspace") ? [] : target.memberFeatures,
            ].map((name) =>
              name.includes("/") ? name : `${target.package}/${name}`
            )
          ),
        ]);
        return cargo(
          "test",
          "--no-fail-fast",
          ...selection,
          ...(on.size === 0 ? [] : ["--features", [...on].join(",")]),
          ...(options.ignored === undefined ? [] : ["--", "--ignored"]),
        );
      };
      const kinds = Map.groupBy(targets, ({ kind }) => kind);
      const tests = kinds.get("test") ?? [];
      const libraries = kinds.get("lib") ?? [];
      return [
        ...needed(options.prepares).map(({ command }) =>
          `${env}${command.join(" ")}`
        ),
        ...needed(options.builds).map(({ bins }) =>
          cargo(
            "build",
            "--workspace",
            ...bins.flatMap((bin) => ["--bin", bin]),
          )
        ),
        ...(tests.length === 0 ? [] : [test(
          ["--workspace", ...tests.flatMap(({ name }) => ["--test", name])],
          tests,
        )]),
        ...(libraries.length === 0 ? [] : [test(
          [...libraries.flatMap((target) => ["-p", target.package]), "--lib"],
          libraries,
        )]),
        ...targets.filter(({ kind }) => kind !== "test" && kind !== "lib")
          .map((target) =>
            test(
              ["-p", target.package, `--${target.kind}`, target.name],
              [target],
            )
          ),
      ];
    },

    // A target run whole is one test, written in all its files. Any other
    // test is named for its module path and then its own name.
    filesOfTest(unit, test) {
      const target = targetOf(unit);
      if (!target.harness) return target.sources;
      const segments = unqualifiedName(unit, test.n).split("::").slice(0, -1);
      for (let depth = segments.length; depth >= 0; depth--) {
        const files = target.modules.get(segments.slice(0, depth).join("::"));
        if (files !== undefined) return files;
      }
      throw new Error(`the target ${unit} has no root module`);
    },

    filesHoldingTests(unit) {
      return targetOf(unit).tested;
    },

    locate(record) {
      return claimsIdentity(suite, record.test) &&
          record.file !== undefined && byUnit.has(record.file)
        ? { level: "unit", unit: record.file }
        : undefined;
    },

    async command(requests, context) {
      const targets = requests.map(({ unit }) => targetOf(unit));
      if (targets.length === 0) return [];
      const chosen = new Set(targets.map((target) => target.unit));
      const coverage: PlannedCoverage[] = [];
      for (const set of options.measured ?? []) {
        const directory = measuringInto(context, set.member);
        const units = set.units.filter((unit) => chosen.has(unit));
        if (directory !== undefined && units.length > 0) {
          coverage.push({ directory, units });
        }
      }
      const plan: CargoPlan = {
        root: context.root,
        workspace: path.join(context.root, options.workspace),
        cargoArgs: [...options.cargoArgs ?? []],
        features: [...features],
        env: { ...options.env },
        builds: (options.builds ?? []).flatMap((build) => {
          const units = build.for.filter((unit) => chosen.has(unit));
          return units.length === 0 ? [] : [{ bins: [...build.bins], units }];
        }),
        prepares: (options.prepares ?? []).flatMap((step) => {
          const [program, ...args] = step.command;
          return step.for.some((unit) => chosen.has(unit))
            ? [{ program, args }]
            : [];
        }),
        ignored: options.ignored ?? "skip",
        targets: targets.map((
          { unit, package: owner, kind, name, harness },
        ) => ({
          unit,
          package: owner,
          kind,
          name,
          harness,
        })),
        coverage,
        jobs: options.jobs ?? navigator.hardwareConcurrency,
      };
      await Deno.mkdir(context.outputDir, { recursive: true });
      const planFile = path.join(context.outputDir, `${options.id}.cargo.json`);
      await Deno.writeTextFile(planFile, JSON.stringify(plan, null, 2) + "\n");
      const skipList = await writeBatchSkipList(
        context,
        options.id,
        // A target run whole is one test, which a batch runs or does not.
        skipListOf(
          requests.filter(({ unit }) => byUnit.get(unit)?.harness === true),
          records,
        ),
      );
      return [{
        command: [Deno.execPath(), "run", "-A", "--frozen", DRIVER, planFile],
        // The driver names every path it uses absolutely, and running it
        // from its own directory finds the configuration resolving its
        // imports in whatever repository holds it.
        cwd: path.dirname(DRIVER),
        env: { ...options.env, ...skipList.env },
        results: records,
      }];
    },
  };
  return suite;
}
