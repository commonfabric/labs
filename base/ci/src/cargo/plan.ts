/**
 * What a suite of Rust tests hands the driver that runs one batch of it:
 * the targets to build and run, how to build them, and where coverage goes.
 * The suite writes it as JSON into the batch's own directory, and the driver
 * reads it back.
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { isTargetKind } from "./manifest.ts";
import type { CargoTarget } from "./targets.ts";

/** Which tests marked `#[ignore]` a batch runs. */
export type IgnoredTests = "skip" | "only";

/** One target a batch runs, as `CargoTarget` describes it. */
export type PlannedTarget = Pick<
  CargoTarget,
  "unit" | "package" | "kind" | "name" | "harness"
>;

/** One `cargo build` a batch runs first, and the units it is run for. */
export interface PlannedBuild {
  /** What follows `cargo build`. */
  args: string[];

  /** The batch's units whose tests need what it builds. */
  units: string[];
}

/** One command a batch runs before anything is built. */
export interface PlannedPreparation {
  program: string;
  args: string[];
}

/** One coverage member a batch measures, and the targets measuring it. */
export interface PlannedCoverage {
  /** Where its LCOV report goes, absolute. */
  directory: string;

  /** The units whose tests' coverage the report holds. */
  units: string[];
}

/** One batch of a suite of Rust tests. */
export interface CargoPlan {
  /** The repository root, absolute. */
  root: string;

  /** The directory holding the workspace manifest, absolute. */
  workspace: string;

  /**
   * Every package of the suite, which the batch's build selects whatever
   * targets it runs, so that every batch resolves features alike.
   */
  packages: string[];

  /** Arguments every `cargo` command takes, such as `--locked`. */
  cargoArgs: string[];

  /** The features the batch's tests are built with. */
  features: string[];

  /** Variables every command and every test is run with. */
  env: Record<string, string>;

  /** `cargo build` arguments run before the tests are built. */
  builds: PlannedBuild[];

  /**
   * The commands run from the root before anything is built, such as one
   * writing fixtures some tests read.
   */
  prepares: PlannedPreparation[];

  ignored: IgnoredTests;

  targets: PlannedTarget[];

  /** The members measured; empty where the batch measures nothing. */
  coverage: PlannedCoverage[];

  /** How many tests run at once. */
  jobs: number;
}

/**
 * The plan `text` holds.
 *
 * @throws where `text` is not a plan, since a batch run from part of one
 * runs something nobody asked for.
 */
export function parsePlan(text: string): CargoPlan {
  const plan: unknown = JSON.parse(text);
  if (
    !isObjectNotArray(plan) || typeof plan.root !== "string" ||
    typeof plan.workspace !== "string" || !isStringList(plan.packages) ||
    !isStringList(plan.cargoArgs) || !isStringList(plan.features) ||
    !isObjectNotArray(plan.env) || !Array.isArray(plan.builds) ||
    !Array.isArray(plan.prepares) ||
    !isIgnored(plan.ignored) ||
    !Array.isArray(plan.targets) || !Array.isArray(plan.coverage) ||
    typeof plan.jobs !== "number" || !Number.isInteger(plan.jobs) ||
    plan.jobs < 1
  ) {
    throw new Error("the Rust test plan is not one the driver can run");
  }
  const env: Record<string, string> = {};
  for (const [name, value] of Object.entries(plan.env)) {
    if (typeof value !== "string") {
      throw new Error(`the Rust test plan gives \`${name}\` no string value`);
    }
    env[name] = value;
  }
  return {
    root: plan.root,
    workspace: plan.workspace,
    packages: plan.packages,
    cargoArgs: plan.cargoArgs,
    features: plan.features,
    env,
    builds: plan.builds.map(buildOf),
    prepares: plan.prepares.map(preparationOf),
    ignored: plan.ignored,
    targets: plan.targets.map(targetOf),
    coverage: plan.coverage.map(coverageOf),
    jobs: plan.jobs,
  };
}

/** Helper for `parsePlan()`, which reads one target. */
function targetOf(target: unknown): PlannedTarget {
  if (
    !isObjectNotArray(target) || typeof target.unit !== "string" ||
    typeof target.package !== "string" || typeof target.name !== "string" ||
    !isTargetKind(target.kind) || typeof target.harness !== "boolean"
  ) {
    throw new Error("the Rust test plan names a target it does not describe");
  }
  return {
    unit: target.unit,
    package: target.package,
    kind: target.kind,
    name: target.name,
    harness: target.harness,
  };
}

/** Helper for `parsePlan()`, which reads one build step. */
function buildOf(build: unknown): PlannedBuild {
  if (
    !isObjectNotArray(build) || !isStringList(build.args) ||
    !isStringList(build.units)
  ) {
    throw new Error("the Rust test plan has a build step it does not describe");
  }
  return { args: build.args, units: build.units };
}

/** Helper for `parsePlan()`, which reads one preparation. */
function preparationOf(step: unknown): PlannedPreparation {
  if (
    !isObjectNotArray(step) || typeof step.program !== "string" ||
    !isStringList(step.args)
  ) {
    throw new Error(
      "the Rust test plan has a preparation it does not describe",
    );
  }
  return { program: step.program, args: step.args };
}

/** Helper for `parsePlan()`, which reads one measured member. */
function coverageOf(coverage: unknown): PlannedCoverage {
  if (
    !isObjectNotArray(coverage) || typeof coverage.directory !== "string" ||
    !isStringList(coverage.units)
  ) {
    throw new Error("the Rust test plan measures a member it does not name");
  }
  return { directory: coverage.directory, units: coverage.units };
}

/** Whether `value` says which ignored tests run. */
function isIgnored(value: unknown): value is IgnoredTests {
  return value === "skip" || value === "only";
}

/** Whether `value` is a list of strings. */
export function isStringList(value: unknown): value is string[] {
  return Array.isArray(value) &&
    value.every((item) => typeof item === "string");
}
