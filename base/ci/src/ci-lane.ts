/**
 * What every pull-request lane runs, and what every lane of the full run
 * on the default branch runs. A repository runs it through an entry point
 * of its own that hands `main()` its `Repository`.
 *
 * Lanes call this with their own lane number, how many lanes the run has, and
 * how much it runs, and nothing else. Nothing tells a lane what to run: packing
 * is a pure function of the working tree, the manifest, the diff, and those
 * numbers, so every lane computes the same plan over the same inputs and takes
 * its own share of it. That only holds while every lane resolves the same
 * manifest, which is why the moment they resolve it at is when the commit under
 * test was made rather than anything about the run.
 *
 * The full run differs in three values: it runs the whole corpus rather than a
 * budgeted part of it, it has no diff, and it may take `FULL_LANES_MAX` lanes
 * rather than `LANES_MAX`. A pull request's labels can make its run the full
 * one, or scale how much it chooses by score. Everything else — what the tree
 * holds, what each test costs, how the work groups into lanes, which identities
 * inside a unit are skipped — is the same code, so the two runs cannot come to
 * different answers about the same tree.
 *
 * Once its plan has run and its verdict is settled, a lane of the full run
 * also runs again the units holding a test that failed every time, and
 * ships what those reruns record. That is evidence for the publisher, and
 * it changes neither the plan nor the verdict.
 *
 * No run can fix its number of lanes ahead of time, because the number
 * depends on how much work there is and the job matrix has to exist
 * before anything starts. So one job asks `--lane-count`, which reads a
 * pull request's labels and answers, for each platform the suites run on,
 * with the count and the arguments every lane of it takes, and those are
 * the whole of what passes from it to them. Each platform's lanes are
 * packed over that platform's share of the topology alone.
 *
 * A job prints its lane's plan in a step of its own, with `--dry-run`,
 * which also names the capabilities the lane will open as a step output
 * (`LANE_CAPABILITIES_OUTPUT`), and then runs the lane with `--described`,
 * which packs the same plan again and names it in one line rather than
 * printing it twice.
 */

import * as path from "@std/path";
import {
  enclosingNames,
  FragmentWriter,
  LANE_MEASUREMENT_PREFIX,
  LANE_MEASUREMENT_SURFACE,
  NAME_SEPARATOR,
  readRegistered,
  readWholeRuns,
  recordsDir,
  ROOT_VARIABLE,
  type TestIdentity,
  testIdentityKey,
  type TestRecord,
} from "@commonfabric/test-support/records";
import {
  commitMoment,
  pinShuffleSeed,
} from "@commonfabric/test-support/shuffle";
import { maxOf } from "@commonfabric/collections/math";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  type Capability,
  type FullRun,
  logTail,
  openCapabilities,
  resolveCapabilities,
  takeGithubToken,
} from "./ci-capabilities.ts";
import { signalChild } from "./child-signal.ts";
import {
  capabilitiesBySuite,
  type PlatformShare,
  platformShares,
  wholeUnits,
} from "./test-topology.ts";
import {
  type CommandContext,
  type Invocation,
  type Suite,
  unavailableUnits,
  type Unit,
  type UnitRequest,
} from "./test-topology/suite.ts";
import { collectRecords } from "./test-records-gather.ts";
import { fetchManifest, type ManifestFetch } from "./test-selection/store.ts";
import {
  aroundOf,
  costliestUnschedulable,
  crowdingLine,
  type CrowdingSuite,
  type GateChoice,
  type JoinedPlan,
  joinPlans,
  type LaneCount,
  laneCount,
  lanesMaxOf,
  type Plan,
  plan,
  type PlanInput,
  type Selection,
  type SelectionReason,
  suiteCharge,
  suiteLoad,
  type SuiteShape,
  testsOf,
  unholdableSuites,
  unitPrices,
} from "./test-selection/plan.ts";
import {
  type Census,
  census,
  isStandIn,
  type PricedCensus,
  pricedForRun,
  type PricedManifest,
} from "./test-selection/census.ts";
import {
  type CoverageGateSelection,
  coverageGateSelection,
  measuredMembersOf,
  measuresSuite,
} from "./test-selection/coverage.ts";
import {
  measuredSetDirectory,
  measuredSetName,
  measuredSets,
} from "./test-topology/coverage-gates.ts";
import {
  type Manifest,
  manifestUnderAliases,
  type UnschedulableEntry,
  type WithheldReason,
} from "./test-selection/manifest.ts";
import {
  type CoverageExclusion,
  deriveDials,
  type Dials,
  FULL_RUN_LABEL,
} from "./test-selection/policy.ts";
import { appendSummary, clipped, say, setStepOutput } from "./step-summary.ts";
import {
  changedSince,
  CHECKOUT_DIFF,
  CHECKOUT_STATUS,
  type CheckoutState,
} from "./clean-tree.ts";
import {
  errorExcerpt,
  type FailedCommand,
  printSummary,
  type RunSummary,
  summaryLines,
  type TestResult,
  testTitle,
} from "./test-summary.ts";
import type { Repository } from "./repository.ts";
import { loadAliases, workingTreeRoot } from "./working-tree.ts";
import { outcomesOf, verdictOf } from "./test-selection/report.ts";
import { duration } from "./test-selection/duration.ts";
import {
  collectCoverageFiles,
  readRunnerReport,
  writeLcovReport,
} from "./write-coverage-lcov.ts";
import {
  type BatchMeasurementKind,
  batchMeasurementName,
  excusedMeasurementName,
  hooksMeasurementName,
  laneMeasurementName,
  PARTIAL_MEASUREMENT_NAME,
  RERUN_MEASUREMENT_NAME,
} from "./lane-measurement.ts";

/** What the lane was asked to do. */
export interface LaneOptions {
  lane: number;

  /**
   * How many lanes the run has, which the job ahead of the lanes counts.
   * Where it is not given, the lane counts them itself, the same way.
   */
  of?: number;

  /**
   * The platform whose lanes this is, which the topology's suites name
   * among their needs. Where the suites run on one, a lane need not name
   * it; the count names none.
   */
  platform?: string;

  /** Run everything the platform's share of the topology holds. */
  full: boolean;

  /**
   * The run is of a push to the default branch, whose commit before the
   * push is `base`. Only the job counting the lanes reads it: it hands
   * the lanes of a platform run whole on every push `--full`, and those of
   * any other the words a pull request's change against `base` takes.
   */
  push?: boolean;

  /**
   * The lane runs part of a platform's share where the default branch's
   * run would otherwise run it whole: the count says so of a push's lanes
   * of a platform run whole only nightly. The lane records that, so no
   * reader takes the run as one that ran the platform whole. Its plan
   * chooses no coverage gate, so it measures nothing.
   */
  partial?: boolean;

  /**
   * What multiplies `DISCRETIONARY_SECONDS`, the seconds a pull request
   * spends on tests chosen by score. One where not given.
   */
  scale?: number;

  /**
   * The labels the pull request carries, one `--label` each, which say
   * whether it runs everything and how much it runs otherwise. Only the
   * job counting the lanes reads them, and it hands the lanes what they
   * decided as `--full` or `--scale`.
   */
  labels?: string[];

  /**
   * Print the plan, name the capabilities it opens as a step output, and
   * run nothing.
   */
  dryRun: boolean;

  /**
   * The plan was printed already, by a `--dry-run` of the same lane, so
   * the lane names what it runs in one line rather than printing it
   * again. A job does this so that the plan heads a step of its own,
   * where a reader of a running job finds it rather than above thousands
   * of lines of test output; the lane packs the same plan again, from the
   * same tree and manifest, the way every lane packs its siblings' plan.
   */
  described?: boolean;

  /**
   * Print how many lanes the run needs and what to tell each of them, and
   * nothing else. This is what the job ahead of the lanes asks, and it
   * asks it of this script rather than of one of its own so that the
   * number and the lanes that will honor it come from the same code.
   */
  laneCount: boolean;

  /** What the change is measured against. */
  base?: string;

  /**
   * The moment to resolve the manifest at, ISO 8601 UTC, in place of the
   * commit's own. For asking what a lane would have done at a moment
   * that is not this tree's, which is what a dry run against recorded
   * data wants.
   */
  at?: string;

  /**
   * Where the reports converted from coverage profiles go, relative to
   * the root. The job uploads what is under it. The profiles go beside it.
   */
  coverageDir?: string;

  root: string;
}

/**
 * The step output a `--dry-run` writes, under GitHub Actions, naming every
 * capability the lane's share opens as a JSON array, in the order they
 * open, so that the lane's job can run a step preparing for one only where
 * it is in the array.
 */
export const LANE_CAPABILITIES_OUTPUT = "capabilities";

/** Where coverage goes when the command line names nowhere else. */
export const DEFAULT_COVERAGE_DIR = "coverage";

/**
 * What a lane appends to its coverage directory's name to name the
 * directory it puts the profiles it collects in. The profiles sit beside
 * the directory the job uploads, not in it: one directory of them can
 * hold hundreds of thousands of files, and the upload walks every
 * directory under the path it is given, excluded or not.
 */
export const COVERAGE_PROFILE_SUFFIX = "-raw";

/** Where a lane puts the reports it converts, under its coverage directory. */
export const COVERAGE_REPORT_DIR = "lcov/sets";

/**
 * Where a lane that converts nothing keeps the reports a runner wrote
 * itself, under its coverage directory, each at the path it had among the
 * profiles. No gate scores a set from them.
 */
export const RUNNER_REPORT_DIR = "lcov/runner";

/**
 * What a lane calls each report. One directory per measured set rather
 * than one file per set in a shared directory, because the conversion
 * puts what a report does not cover beside the report, and two sets
 * sharing a directory would share that too.
 */
export const COVERAGE_REPORT_FILE = "coverage.lcov";

/**
 * The measured set a file inside a lane's report layout belongs to, named
 * by the directory the lane wrote it in, or nothing where the file is not
 * inside that layout.
 *
 * The layout is matched whole rather than by its last segment, so that a
 * suite named after one of those segments cannot be read as the layout
 * itself. Whatever the file is — the report, or a marker written beside
 * it — this is the one answer to which set it belongs to, so a reader
 * cannot part company with the lane that wrote it.
 */
export function measuredSetOfReport(at: string): string | undefined {
  const layout = COVERAGE_REPORT_DIR.split("/");
  const parts = at.replaceAll("\\", "/").split("/");
  // The last occurrence rather than the first: a lane whose coverage
  // directory itself lies under a path spelling the layout would
  // otherwise be read from the wrong one, and every report under it
  // dismissed.
  const start = parts.findLastIndex((_, index) =>
    parts.slice(index, index + layout.length).join("/") === COVERAGE_REPORT_DIR
  );
  if (start === -1) return undefined;
  const rest = parts.slice(start + layout.length);
  return rest.length === 3 ? `${rest[0]}/${rest[1]}` : undefined;
}

/** Where this lane's coverage goes, absolute. */
export function coverageRoot(options: LaneOptions): string {
  return path.resolve(
    options.root,
    options.coverageDir ?? DEFAULT_COVERAGE_DIR,
  );
}

/** Where this lane's coverage profiles go, absolute. */
export function profileRoot(options: LaneOptions): string {
  return `${coverageRoot(options)}${COVERAGE_PROFILE_SUFFIX}`;
}

/** The flags that take no value, and the option each sets. */
const SWITCHES = new Map<
  string,
  "full" | "push" | "partial" | "dryRun" | "described" | "laneCount"
>([
  ["--full", "full"],
  ["--push", "push"],
  ["--partial", "partial"],
  ["--dry-run", "dryRun"],
  ["--described", "described"],
  ["--lane-count", "laneCount"],
]);

/** Reads the command line, or returns undefined for a malformed one. */
export function parseLaneArgs(
  args: readonly string[],
  root: string,
): LaneOptions | undefined {
  const options: LaneOptions = {
    lane: 1,
    full: false,
    dryRun: false,
    laneCount: false,
    root,
  };
  const rest = [...args];
  while (rest.length > 0) {
    const flag = rest.shift()!;
    const switched = SWITCHES.get(flag);
    if (switched !== undefined) {
      options[switched] = true;
      continue;
    }
    const value = rest.shift();
    if (value === undefined) return undefined;
    switch (flag) {
      case "--lane":
        options.lane = Number(value);
        break;
      case "--of":
        options.of = Number(value);
        break;
      case "--platform":
        options.platform = value;
        break;
      case "--scale": {
        const scale = Number(value);
        if (value.trim() === "" || !Number.isFinite(scale) || scale < 0) {
          return undefined;
        }
        options.scale = scale;
        break;
      }
      case "--label":
        options.labels = [...options.labels ?? [], value];
        break;
      case "--base":
        options.base = value;
        break;
      case "--at":
        options.at = value;
        break;
      case "--coverage-dir":
        options.coverageDir = value;
        break;
      default:
        return undefined;
    }
  }
  if (!Number.isInteger(options.lane) || options.lane < 1) return undefined;
  if (
    options.of !== undefined &&
    (!Number.isInteger(options.of) || options.of < options.lane)
  ) {
    return undefined;
  }
  // The labels decide what `--full` and `--scale` say, so a command line
  // naming either beside them would be saying it twice, and only the
  // count reads them.
  if (
    options.labels !== undefined &&
    (!options.laneCount || options.full || options.scale !== undefined)
  ) {
    return undefined;
  }
  // A full run spends nothing on tests chosen by score, so a scale beside
  // it would be one nothing honored.
  if (options.full && options.scale !== undefined) return undefined;
  // A push decides for itself which platforms run whole, and measures the
  // others against the commit before it. The count answers for every
  // platform at once.
  if (
    options.push &&
    (!options.laneCount || options.full || options.scale !== undefined ||
      options.labels !== undefined || options.base === undefined)
  ) {
    return undefined;
  }
  // The count answers for every platform at once.
  if (options.laneCount && options.platform !== undefined) return undefined;
  // Only a lane of a push's run, planned as a pull request would plan the
  // change since the commit before it, runs part of what its run would
  // otherwise run whole, and the count decides which those are.
  if (
    options.partial &&
    (options.full || options.laneCount || options.base === undefined)
  ) {
    return undefined;
  }
  // A dry run does nothing but describe, so one told the plan was
  // described already has nothing to do.
  if (options.described && options.dryRun) return undefined;
  return options;
}

/** A label that says how much a pull request runs. */
const SCALE_LABEL = /^ci: (\d+(?:\.\d+)?|\.\d+)x$/;

/** A label in the namespace the run's labels are in, however spelled. */
const RUN_LABEL = /^\s*ci\s*:/i;

/**
 * What a pull request's labels ask of its run: everything, under
 * `FULL_RUN_LABEL`; `n` times `dials.DISCRETIONARY_SECONDS` of tests
 * chosen by score, under `ci: <n>x`; and the default where neither is
 * there.
 *
 * A label beginning `ci:` in any spelling is one of these, except the
 * repository's `own` labels, each matched exactly. Any such label this
 * cannot read, and more than one of them, is a problem: running the
 * default instead would run something the label did not ask for, and say
 * nothing. An `own` label outside the namespace, or one that is a run
 * size, would hide a mistake in the repository's list, so it throws.
 */
export function requestedRun(
  labels: readonly string[],
  own: readonly string[],
): { ok: true; full: boolean; scale: number } | { ok: false; problem: string } {
  for (const label of own) {
    if (
      !RUN_LABEL.test(label) || label === FULL_RUN_LABEL ||
      SCALE_LABEL.test(label)
    ) {
      throw new Error(
        `the repository's own label \`${label}\` must begin \`ci:\` and ` +
          `not be a run size`,
      );
    }
  }
  const asking = labels.filter((label) =>
    RUN_LABEL.test(label) && !own.includes(label)
  ).sort();
  if (asking.length > 1) {
    return {
      ok: false,
      problem: `the labels ${
        asking.map((label) => `\`${label}\``)
          .join(" and ")
      } each say how much this pull request runs, so ` +
        `remove all but one`,
    };
  }
  const label = asking[0];
  if (label === undefined) return { ok: true, full: false, scale: 1 };
  if (label === FULL_RUN_LABEL) return { ok: true, full: true, scale: 1 };
  const scale = SCALE_LABEL.exec(label)?.[1];
  if (scale === undefined) {
    return {
      ok: false,
      problem: `the label \`${label}\` says how much this pull request ` +
        `runs in no form this reads: \`${FULL_RUN_LABEL}\` runs ` +
        `everything, and \`ci: <n>x\`, where <n> is a non-negative ` +
        `decimal such as 0.5 or 2, runs n times the tests chosen by score ` +
        `a pull request runs by default`,
    };
  }
  return { ok: true, full: false, scale: Number(scale) };
}

/**
 * The moment a lane resolves its manifest at: when the commit it is
 * testing was made.
 *
 * What the moment has to be is stable — every lane of a run agreeing, and
 * every later attempt agreeing with the first — rather than exact. The
 * commit satisfies that by construction, where the run does not: GitHub
 * reports `run_started_at` per attempt, so a re-run half a day later
 * reports that later moment, and an attempt resolving at its own start
 * would pack the lanes differently from the attempt it is re-running. A
 * test the first attempt placed in the lane that failed could move to a
 * lane the re-run does not run, leaving `Status` green over a set no
 * attempt ran whole.
 *
 * The commit needs nothing from the service that scheduled the run: no
 * credential, no request, and no failure path where the request is
 * refused. It is the same value on a workstation as in a job, so a dry
 * run answers the question a lane would answer rather than resolving
 * against the clock. And it is the better anchor of the two on its own
 * terms — the manifest worth reading is the one that was current when
 * the tree under test came into being.
 *
 * The seed test order is shuffled by is taken from the same moment, for
 * the same reasons.
 *
 * Throws where the commit's date cannot be read. Reading it can fail in
 * one lane and not in its siblings, and no other moment is one they are
 * sure to share.
 */
export function manifestMoment(
  options: Pick<LaneOptions, "at" | "root">,
): string {
  if (options.at !== undefined) return options.at;
  const moment = commitMoment(options.root);
  if (moment === undefined) {
    throw new Error(
      `ci-lane: cannot read the date of the commit checked out at ` +
        `\`${options.root}\`, which is the moment every lane testing it ` +
        "resolves its manifest at; `--at` names another moment",
    );
  }
  // Git writes the committer's own offset, and manifest names carry UTC,
  // so the two are only comparable once this one is normalized.
  return moment.toISOString();
}

/**
 * What a git command prints in `root`, or an error opening with
 * `failure` and carrying what git said. Given `env`, that is the whole of
 * the command's environment, and otherwise it inherits this process's.
 */
export async function gitOutput(
  root: string,
  args: readonly string[],
  failure: string,
  env?: Record<string, string>,
): Promise<string> {
  const result = await new Deno.Command("git", {
    args: [...args],
    cwd: root,
    ...(env === undefined ? {} : { env, clearEnv: true }),
    stdout: "piped",
    stderr: "piped",
  }).output();
  if (!result.success) {
    throw new Error(
      `${failure}: ${new TextDecoder().decode(result.stderr).trim()}`,
    );
  }
  return new TextDecoder().decode(result.stdout);
}

/** A full git object id, in either hash a repository can use. */
const OBJECT_ID = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/i;

/** The paths in what `git … -z` printed. */
export function pathsOf(listing: string): Set<string> {
  return new Set(listing.split("\0").filter((path) => path.length > 0));
}

/**
 * The files this change touched, as the repository names them. A file the
 * change moved is both of its paths, since what reaches the path it left
 * is as touched as what reaches the path it came to.
 */
export async function changedFiles(
  root: string,
  base: string | undefined,
): Promise<Set<string>> {
  if (base === undefined) return new Set();
  // A diff that fails throws rather than reading as a change-free pull
  // request, which would drop every unit the change touched out of the
  // mandatory set without saying so, and the lane would pass having run
  // none of them.
  return pathsOf(
    await gitOutput(
      root,
      ["diff", "-z", "--name-only", "--no-renames", `${base}...HEAD`],
      `cannot diff against ${base}`,
    ),
  );
}

/**
 * The files `until` gained after `since`, through a `git` that throws
 * when git fails. Where `since` is not an ancestor of `until`, only what
 * `until` gained after the two parted counts, so a file that `until`
 * still holds and `since` deleted is not one of them.
 *
 * `since` comes from a manifest, which is untrusted, so it reaches git
 * only as a full object id. One that is not an object id, or that names
 * no commit `git` can find, gives nothing.
 */
export async function gainedSince(
  git: (...args: string[]) => Promise<string>,
  since: string,
  until: string,
): Promise<Set<string>> {
  if (!OBJECT_ID.test(since)) return new Set();
  const found = await git("rev-list", "--no-walk", "--ignore-missing", since);
  if (found.trim() === "") return new Set();
  return pathsOf(
    await git(
      "diff",
      "-z",
      "--name-only",
      "--no-renames",
      "--diff-filter=A",
      `${since}...${until}`,
    ),
  );
}

/**
 * The files the default branch gained after `since`, the commit a
 * manifest was published from, and before this change branched off from
 * it at the merge base `changedFiles` diffs against.
 *
 * A unit no manifest has seen is forced into a run unless it is one of
 * these. The default branch's full run runs every unit it holds, so a
 * unit that landed there after the manifest's commit has records the
 * manifest is too old to hold. A unit the change brings with it has none,
 * and neither does one the manifest's own commit already held.
 *
 * A manifest naming no commit this checkout holds leaves nothing known to
 * have landed since it.
 */
export async function landedFiles(
  root: string,
  base: string | undefined,
  since: string | undefined,
): Promise<Set<string>> {
  if (base === undefined || since === undefined) return new Set();
  // A lane that read fewer files than its siblings would pack a plan they
  // are not following, so a listing that fails throws.
  const git = (...args: string[]) =>
    gitOutput(
      root,
      args,
      `cannot list the files ${base} gained after ${since}`,
    );
  const mergeBase = (await git("merge-base", base, "HEAD")).trim();
  return await gainedSince(git, since, mergeBase);
}

/** One suite's share of a lane, and what runs inside it. */
export interface Batch {
  suite: Suite;

  /** Each unit, and the identities inside it that are not to run. */
  units: UnitRequest[];

  /**
   * How many times each unit runs, by unit, at most: a unit stops
   * repeating once the identities that asked for its repeats have settled,
   * as `askers` says. Every run must pass.
   *
   * Per unit rather than per batch, because what a repeat is for is
   * catching one test disagreeing with itself. One flaky unit is not a
   * reason to run the rest of the batch again, and running it again
   * would cost the lane time the packer never charged it for.
   */
  runs: Map<Unit, number>;

  /**
   * Seconds the packer charged the lane for this batch: `suiteCharge()`
   * over the selections it holds. The lane records it beside what the
   * batch spent, which is what says how far the calibration was out.
   */
  projected: number;

  /**
   * What one run of each unit is priced at, by `unitPrices()`, which is
   * what the lane records the passes it made as priced at: what the suite's
   * correction is fitted against. Absent, it records no price.
   */
  prices?: ReadonlyMap<Unit, number>;

  /**
   * Every identity the manifest holds in the batch's units, as
   * `knownKey()` names it. A test holding others is recorded on every run
   * where it is one of these, and otherwise only when it fails on its own
   * account. Absent, no such test is known.
   */
  known?: ReadonlySet<string>;

  /**
   * The names the manifest holds in each unit whose runner reads a skip
   * list, with every name enclosing one of them. A name a unit's first pass
   * registered outside these is a test the manifest has not seen, which no
   * later pass runs. A unit absent here skips the same names in every pass.
   */
  holds?: ReadonlyMap<Unit, ReadonlySet<string>>;

  /**
   * The identities in each unit that asked for more than one run, as
   * `testIdentityKey()` names them. A unit stops repeating once every one of
   * them has settled, as `repeatSettled()` decides. A unit absent here
   * repeats as many times as `runs` says.
   */
  askers?: ReadonlyMap<Unit, ReadonlySet<string>>;
}

/** What an identity came to in one pass: a pass, a failure, or no record. */
export type PassOutcome = "pass" | "fail" | "none";

/**
 * Why an identity that asked for repeats needs no more of them, given what it
 * came to in each pass so far, or undefined where it still does.
 *
 * A repeat exists to catch a test disagreeing with itself. One that has passed
 * and failed at this commit has done that, which is the evidence the publisher
 * reads a flake from. One that has failed twice running is failing at this
 * commit, and each further run of it measures how long its failure takes,
 * which can be a wait's whole safety net.
 */
export function repeatSettled(
  outcomes: readonly PassOutcome[],
): "it passed and failed" | "it failed twice running" | undefined {
  if (outcomes.includes("pass") && outcomes.includes("fail")) {
    return "it passed and failed";
  }
  if (outcomes.length >= 2 && outcomes.slice(-2).every((o) => o === "fail")) {
    return "it failed twice running";
  }
  return undefined;
}

/** Repeats of one unit a batch did not make, and why. */
export interface RepeatsSettled {
  unit: Unit;

  /** How many of the passes the unit asked for did not run. */
  skipped: number;

  /** For each identity that asked for them, why it needed no more. */
  why: string[];
}

/** How `Batch.known` names an identity in a unit. */
function knownKey(unit: Unit, test: TestIdentity): string {
  return `${unit}\t${testIdentityKey(test)}`;
}

/**
 * How many passes a batch makes: the most runs any of its units asks for.
 * Each pass is an invocation of the suite's command of its own.
 */
export function batchRepeats(batch: Batch): number {
  return Math.max(1, maxOf(batch.runs.values()));
}

/**
 * The units of a batch that are still running on the `run`th time round,
 * each with the names that pass is not to run, where `first` is what the
 * first pass registered, by unit.
 *
 * A pass after the first also skips each name the first pass registered in
 * a unit that the manifest does not hold. The packer charges each pass of a
 * unit for the identities the manifest holds in it and has no cost for one
 * it has not seen, so such a test runs once, in the first pass, which is
 * what a test that has never disagreed with itself is given.
 */
export function unitsForRun(
  batch: Batch,
  run: number,
  first: ReadonlyMap<Unit, ReadonlySet<string>> = new Map(),
): UnitRequest[] {
  return batch.units
    .filter((unit) => (batch.runs.get(unit.unit) ?? 1) >= run)
    .map((request) => {
      const holds = batch.holds?.get(request.unit);
      if (run === 1 || holds === undefined) return request;
      const unseen = [...first.get(request.unit) ?? []]
        .filter((name) => !holds.has(name))
        .toSorted();
      return unseen.length === 0
        ? request
        : { ...request, skip: [...request.skip, ...unseen] };
    });
}

/**
 * What the packer charges a batch of `suite` for the lane's `selections` of
 * it, and what one run of each of its units is priced at.
 */
function chargeOf(
  manifest: Manifest,
  suite: string,
  selections: readonly Pick<Selection, "entry" | "repeats">[],
): Pick<Batch, "projected" | "prices"> {
  const own = selections.filter(({ entry }) => entry.suite === suite);
  return {
    projected: suiteCharge(manifest, suite, own),
    prices: unitPrices(manifest, suite, own),
  };
}

/**
 * What the passes `executions` of a batch whose units are priced at
 * `prices` are charged by: each pass whole, as it was asked to run.
 */
export function shapeOf(
  executions: readonly Pick<Execution, "units">[],
  prices: ReadonlyMap<Unit, number>,
): SuiteShape {
  const priced = executions.map(({ units }) =>
    units.map((unit) => {
      const price = prices.get(unit);
      if (price === undefined) throw new Error(`${unit} has no price`);
      return price;
    })
  );
  return {
    passes: executions.length,
    units: priced.reduce((sum, pass) => sum + pass.length, 0),
    tests: priced.flat().reduce((sum, price) => sum + price, 0),
    floor: priced.reduce((sum, pass) => sum + maxOf([0, ...pass]), 0),
  };
}

/**
 * Turns a lane's selections into batches. A unit runs once carrying the
 * skip list of everything inside it that was not selected and encloses
 * nothing that was, so choosing one test out of a file leaves its
 * siblings registered as ignored rather than missing.
 *
 * A unit its suite declares whole carries no skip list, because its runner runs
 * every identity in it and reads no list.
 */
export function batchesOf(
  suites: readonly Suite[],
  manifest: PricedManifest,
  selections: readonly Selection[],
): Batch[] {
  const bySuite = new Map<string, Suite>(
    suites.map((suite) => [suite.id, suite]),
  );
  const wholeOf = new Map<Suite, ReadonlySet<Unit>>(
    suites.map((suite) => [suite, new Set(suite.whole)]),
  );
  const inUnit = Map.groupBy(
    manifest.entries,
    (entry) => `${entry.suite}\t${entry.unit}`,
  );
  const batches = new Map<string, Batch>();
  const known = new Map<string, Set<string>>();
  const holds = new Map<string, Map<Unit, ReadonlySet<string>>>();
  const askers = new Map<string, Map<Unit, Set<string>>>();
  // What each unit was selected for: the names to run, and the most
  // repeats any one of them asked for.
  const selected = new Map<string, { names: Set<string>; repeats: number }>();
  for (const { entry, repeats } of selections) {
    if (repeats > 1) {
      askers.getOrInsertComputed(entry.suite, () => new Map())
        .getOrInsertComputed(entry.unit, () => new Set())
        .add(testIdentityKey(entry.test));
    }
    const unit = selected.getOrInsertComputed(
      `${entry.suite}\t${entry.unit}`,
      () => ({ names: new Set(), repeats: 0 }),
    );
    unit.names.add(entry.test.n);
    unit.repeats = Math.max(unit.repeats, repeats);
  }
  for (const [key, { names, repeats }] of selected) {
    const [suiteId, unit] = key.split("\t") as [string, string];
    const suite = bySuite.get(suiteId);
    if (suite === undefined) continue;
    const all = inUnit.get(key) ?? [];
    // A unit declared whole runs every identity in it, chosen or not.
    const whole = wholeOf.get(suite)!.has(unit);
    // A `describe` that fails as a whole is recorded under its own title,
    // and the outermost `describe` registers one test under its title, so
    // skipping that title skips every leaf inside it. A title enclosing a
    // chosen name therefore stays off the list, and its hooks run.
    const around = new Set([...names].flatMap(enclosingNames));
    const request: UnitRequest = {
      unit,
      skip: whole ? [] : all
        .filter((entry) =>
          !names.has(entry.test.n) && !around.has(entry.test.n)
        )
        .map((entry) => entry.test.n),
    };
    const suiteKnows = known.getOrInsertComputed(suiteId, () => new Set());
    for (const entry of all) suiteKnows.add(knownKey(unit, entry.test));
    const suiteHolds = holds.getOrInsertComputed(suiteId, () => new Map());
    if (!whole) {
      suiteHolds.set(
        unit,
        new Set(
          all.flatMap(({ test }) => [test.n, ...enclosingNames(test.n)]),
        ),
      );
    }
    const batch = batches.getOrInsertComputed(suiteId, () => ({
      suite,
      units: [],
      runs: new Map(),
      ...chargeOf(manifest, suiteId, selections),
      known: suiteKnows,
      holds: suiteHolds,
      ...(askers.has(suiteId) ? { askers: askers.get(suiteId)! } : {}),
    }));
    batch.units.push(request);
    batch.runs.set(unit, repeats);
  }
  // Both orders are the tree's rather than the packer's, so what a
  // runner is handed is decided by which units are in the batch and
  // never by which pass put them there. A test that leans on running
  // after a sibling then behaves the same on the default branch as on a
  // pull request, rather than passing in whichever mode happened to order
  // them the way it wanted.
  const enumerated = new Map<string, number>();
  for (const suite of suites) {
    suite.units.forEach((unit, index) =>
      enumerated.set(`${suite.id}\t${unit}`, index)
    );
  }
  const order = (suiteId: string, unit: string): number =>
    enumerated.get(`${suiteId}\t${unit}`) ?? Number.MAX_SAFE_INTEGER;
  for (const [suiteId, batch] of batches) {
    batch.units.sort((a, b) =>
      order(suiteId, a.unit) - order(suiteId, b.unit) ||
      (a.unit < b.unit ? -1 : a.unit > b.unit ? 1 : 0)
    );
  }
  // What a lane costs beyond its tests is fitted from what its batches
  // were seen to take, and a lane that the step timeout or a
  // cancellation stops part way through leaves its later batches unrun
  // and unmeasured. So the order a lane takes its batches in decides
  // which suites the cost model can ever learn, and a suite the model
  // cannot price is one that makes lanes run past the bound they are
  // packed to finish inside. Two keys answer that, in this order.
  //
  // A suite whose charge this run did not measure goes ahead of one
  // whose charge it did, because it is the one worth measuring. That is
  // a suite no lane has run at all, and a suite no lane has run the way
  // this run runs it: what a suite costs with coverage on is unknown
  // until a lane has run it so, whatever it costs without. And within
  // each group the largest share of the lane goes first, because a lane
  // that runs out of time should have spent it on the batch most worth
  // knowing about and dropped the cheap ones. A share is read through
  // `suiteLoad`, which is what the packer charged the lane for the suite's
  // tests, so a suite whose tests run slower than they were measured at,
  // or run several times, is as large here as it was when the lane was
  // filled.
  //
  // Both keys are a function of the plan, and the identifier settles a
  // tie, so every attempt at a lane runs its batches in the same order
  // whatever order the plan listed its selections in.
  const keyed = [...batches.values()].map((batch) => ({
    batch,
    id: batch.suite.id,
    measured: manifest.fitted.has(batch.suite.id) ? 1 : 0,
    seconds: suiteLoad(
      manifest,
      batch.suite.id,
      selections.filter(({ entry }) => entry.suite === batch.suite.id),
    ),
  }));
  return keyed.sort((a, b) =>
    a.measured - b.measured || b.seconds - a.seconds ||
    (a.id < b.id ? -1 : a.id > b.id ? 1 : 0)
  ).map(({ batch }) => batch);
}

/** How a command a lane waited for exited. */
export interface LaneExit extends Deno.CommandStatus {
  /** Whether a signal the lane was sent reached the command while it ran. */
  stopped: boolean;
}

/**
 * Whether a lane has been told to stop, and the commands it passes that
 * on to.
 *
 * A job stops a step that reaches its bound by sending it SIGINT, and
 * SIGTERM if it is still running a few seconds later. The lane passes
 * each signal on to the commands it is running and starts nothing more.
 * A test writes its result as it finishes, so a lane cut off by its bound
 * keeps the records of what it finished.
 */
export class LaneStop {
  #signal: Deno.Signal | undefined;
  #running = new Set<Deno.ChildProcess>();
  // The commands a signal reached while they were running.
  #stopped = new WeakSet<Deno.ChildProcess>();

  /** The first signal the lane was sent, or undefined if none was. */
  get signal(): Deno.Signal | undefined {
    return this.#signal;
  }

  /** Stops the lane, and passes `signal` on to every command running. */
  receive(signal: Deno.Signal): void {
    this.#signal ??= signal;
    for (const child of this.#running) this.#passOn(child, signal);
  }

  /**
   * Waits for `child` to exit, passing on whatever the lane is sent
   * meanwhile, and says how it exited and whether a signal reached it
   * before it did (`stopped`). A child that starts after the lane was told
   * to stop is sent the first signal the lane was sent.
   */
  async wait(child: Deno.ChildProcess): Promise<LaneExit> {
    if (this.#signal !== undefined) this.#passOn(child, this.#signal);
    this.#running.add(child);
    try {
      return { ...await child.status, stopped: this.#stopped.has(child) };
    } finally {
      this.#running.delete(child);
    }
  }

  /** Sends `signal` to `child`, which may have exited already. */
  #passOn(child: Deno.ChildProcess, signal: Deno.Signal): void {
    if (signalChild(child, signal)) this.#stopped.add(child);
  }
}

/**
 * Runs one invocation, with the capabilities' environment around it, and
 * says whether it succeeded, how long it took, and whether the lane's stop
 * reached it (`stopped`).
 */
export async function runInvocation(
  invocation: Invocation,
  env: Record<string, string>,
  stop: LaneStop = new LaneStop(),
): Promise<{ ok: boolean; seconds: number; stopped: boolean }> {
  const [command, ...args] = invocation.command;
  const startedAt = performance.now();
  const status = await stop.wait(
    new Deno.Command(command!, {
      args,
      cwd: invocation.cwd,
      env: { ...Deno.env.toObject(), ...env, ...invocation.env },
      stdin: "null",
      stdout: "inherit",
      stderr: "inherit",
    }).spawn(),
  );
  return {
    ok: status.success,
    seconds: (performance.now() - startedAt) / 1000,
    stopped: status.stopped,
  };
}

/**
 * One figure a lane measured about itself, as a record measuring the lane
 * machinery rather than a test. The publisher reads `setupCost` from these, and
 * fits each suite's figures to them, so they travel as ordinary records through
 * the machinery that already exists and need no pipeline of their own. They
 * stay unmarked whatever variant the batch they measure carried: they measure
 * the lane, not an alternate execution of one test.
 *
 * The record format carries one number and calls it a duration, so which
 * of the lane's figures this is and what it counts are decided by the
 * name.
 */
function measurementRecord(
  name: string,
  figure: number,
  ok: boolean,
): TestRecord {
  return {
    line: "record",
    test: {
      k: LANE_MEASUREMENT_SURFACE.kind,
      s: LANE_MEASUREMENT_SURFACE.scope,
      n: name,
    },
    outcome: ok ? "pass" : "fail",
    durationMs: Math.round(figure),
  };
}

/** One span of time a lane measured about itself, in seconds. */
function timingRecord(name: string, seconds: number, ok: boolean): TestRecord {
  return measurementRecord(name, seconds * 1000, ok);
}

/** What git says of the tracked files of the checkout at `root`. */
async function readCheckout(root: string): Promise<CheckoutState> {
  return {
    status: await gitOutput(
      root,
      [...CHECKOUT_STATUS],
      "cannot read the checkout's status",
    ),
    diff: await gitOutput(
      root,
      [...CHECKOUT_DIFF],
      "cannot read the checkout's changes",
    ),
  };
}

/** Appends records to the lane's own spool, where it has one. */
export function spoolRecords(
  spool: string | undefined,
  records: readonly TestRecord[],
): void {
  if (spool === undefined || records.length === 0) return;
  const writer = FragmentWriter.open(spool);
  if (writer === undefined) return;
  for (const record of records) writer.append(record);
  writer.close();
}

/**
 * Where one batch's coverage goes, and which members write it, as the
 * suite's command is handed them.
 */
export type BatchCoverage =
  & Required<Pick<CommandContext, "coverageDir">>
  & Pick<CommandContext, "measuredMembers">;

/**
 * What a lane measures, given what the coverage gate decided.
 *
 * A pull request measures the members of the sets the gate is scoring and
 * no others: coverage costs time, and a profile no set is scored from is
 * time spent on something nothing reads. The full run measures every
 * member of every suite, because both the baselines and the
 * repository-wide trend come out of it.
 */
export function batchCoverage(
  options: LaneOptions,
  suiteId: string,
  gate: CoverageGateSelection,
): BatchCoverage | undefined {
  if (!measuresSuite(gate, suiteId, options.full)) return undefined;
  const coverageDir = path.join(profileRoot(options), suiteId);
  return options.full
    ? { coverageDir }
    : { coverageDir, measuredMembers: measuredMembersOf(gate, suiteId) };
}

/**
 * What a lane writes beside a set's report when the units it measured
 * through held a failure the run did not fail for.
 *
 * Coverage measured through a failing unit is short by whatever that
 * unit would have reached, and a run excusing a flaky failure stays
 * green, so nothing else downstream would know. The report still merges
 * into the repository-wide figure, which is a trend; what this stops is
 * the set's own number becoming the baseline every later pull request is
 * held to.
 */
export const COVERAGE_FAILURE_MARKER = "measured-through-a-failure.txt";

/**
 * What a lane writes at the top of its report directory, which its coverage
 * artifact holds, where a capability it opened said the coverage measured
 * under it cannot be compared with that of a run that found it as most runs
 * do: one line per such capability, naming it and what it said. Whatever
 * reads the repository-wide figure can then tell such a run's figure apart.
 */
export const COVERAGE_INCOMPARABLE_FILE = "coverage-incomparable.txt";

/**
 * Marks each measured set whose units a lane saw fail, beside the report
 * it wrote for that set, so that no baseline is taken from it.
 */
export async function markMeasuredFailures(
  options: LaneOptions,
  suites: readonly Suite[],
  failed: ReadonlySet<string>,
): Promise<string[]> {
  if (failed.size === 0) return [];
  const root = coverageRoot(options);
  const marked: string[] = [];
  for (const ref of measuredSets(suites)) {
    const hit = ref.set.units.filter((unit) =>
      failed.has(`${ref.suite}\t${unit}`)
    );
    if (hit.length === 0) continue;
    const at = path.join(
      root,
      COVERAGE_REPORT_DIR,
      measuredSetDirectory(ref),
      COVERAGE_FAILURE_MARKER,
    );
    await Deno.mkdir(path.dirname(at), { recursive: true });
    await Deno.writeTextFile(at, `${hit.sort().join("\n")}\n`);
    marked.push(measuredSetName(ref));
  }
  return marked.sort();
}

/**
 * Writes what the opened capabilities said makes the lane's coverage
 * incomparable, at the top of the directory the lane's coverage artifact
 * carries, and nothing where none said anything.
 */
export async function writeIncomparable(
  options: LaneOptions,
  incomparable: readonly { capability: string; why: string }[],
): Promise<void> {
  if (incomparable.length === 0) return;
  const at = path.join(
    coverageRoot(options),
    path.dirname(COVERAGE_REPORT_DIR),
    COVERAGE_INCOMPARABLE_FILE,
  );
  await Deno.mkdir(path.dirname(at), { recursive: true });
  await Deno.writeTextFile(
    at,
    incomparable.map(({ capability, why }) => `${capability}: ${why}\n`)
      .join(""),
  );
}

/**
 * Converts every coverage directory a lane wrote into one report, the
 * profiles it holds converted and the reports a runner wrote there joined
 * to them, and says whether every conversion accounted for what it was
 * given, and why each runner's report left out was refused.
 *
 * Every directory is converted rather than only the ones a measured set
 * names, because the repository-wide figure the full run publishes is the
 * merge of all of them. Which of the reports the gate scores is decided
 * from the declarations, so an unscored report costs a conversion and
 * nothing else. A conversion that loses a file `tracks` says the figures
 * count is one that did not account for what it was given.
 */
export async function convertCoverage(
  options: LaneOptions,
  tracks: (relativePath: string) => boolean,
): Promise<{ ok: boolean; reports: string[]; refused: string[] }> {
  const root = coverageRoot(options);
  const profiles = profileRoot(options);
  const reports: string[] = [];
  const refused: string[] = [];
  let ok = true;
  for (const suiteId of await directoriesIn(profiles)) {
    for (const member of await directoriesIn(path.join(profiles, suiteId))) {
      const name = `${suiteId}/${member}`;
      const outcome = await writeLcovReport(
        path.join(profiles, suiteId, member),
        path.join(root, COVERAGE_REPORT_DIR, name, COVERAGE_REPORT_FILE),
        { root: options.root, tracks },
      );
      if (!outcome.ok) ok = false;
      for (const why of outcome.refused) refused.push(why);
      reports.push(name);
    }
  }
  return { ok, reports: reports.sort(), refused };
}

/**
 * Leaves every report a runner wrote among a lane's profiles under
 * {@link RUNNER_REPORT_DIR}, each file of the checkout named relative to
 * it as a conversion would name it, for a lane that converts nothing.
 *
 * @throws where a report cannot be read or names a file the checkout does
 * not hold.
 */
export async function keepRunnerReports(options: LaneOptions): Promise<void> {
  const profiles = profileRoot(options);
  for (const at of (await collectCoverageFiles(profiles)).reports) {
    const kept = path.join(
      coverageRoot(options),
      RUNNER_REPORT_DIR,
      path.relative(profiles, at),
    );
    await Deno.mkdir(path.dirname(kept), { recursive: true });
    await Deno.writeTextFile(kept, await readRunnerReport(at, options.root));
  }
}

/** The subdirectories of a directory, or none where it does not exist. */
async function directoriesIn(at: string): Promise<string[]> {
  const names: string[] = [];
  try {
    for await (const entry of Deno.readDir(at)) {
      if (entry.isDirectory) names.push(entry.name);
    }
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return [];
    throw error;
  }
  return names.sort();
}

/** What one pass of a batch recorded, and what its processes registered. */
export interface Execution {
  /** The units the pass was asked to run. */
  units: readonly Unit[];

  /**
   * Every record the pass collected. The tests its units' skip lists
   * named are among them, which the batch's own records leave out: none
   * of those ships, but a skipped test reported inside a `describe` shows
   * that `describe` ran as far as its tests.
   */
  records: TestRecord[];

  /**
   * The names the pass's test processes registered, by unit. A unit that
   * is one file is here by the names `readRegistered()` reads for that
   * file. A unit of several files that one process runs, such as a
   * package's browser tests, is here by the mark its runner leaves on
   * running every test of every file. A unit whose processes said neither
   * is not here.
   */
  registered: Map<string, Set<string>>;
}

/**
 * Runs one batch, once per repeat, gathering each execution's records
 * before the next can reuse a path the runner owns. Every repeat must
 * pass: a repeat is not a retry, and three runs of a test is strictly
 * stricter than one. A unit makes no more repeats once each identity that
 * asked for them has settled, as `repeatSettled()` decides, and what it did
 * not make is returned as `settled`.
 *
 * A record whose kind and scope are outside the suite's declared
 * surfaces, or that a producer marked with a variant the batch did not
 * run in, is kept as its producer wrote it and reported. The batch is
 * not failed for it: the mistake is in the metadata, and the tests it
 * came with either passed or did not. The record then belongs to no
 * suite, which is what the store half of the drift guard fails on.
 *
 * A batch whose lane is told to stop gathers what the execution running
 * then recorded, and starts no other.
 */
export async function runBatch(
  batch: Batch,
  options: LaneOptions,
  workDir: string,
  spool: string | undefined,
  env: Record<string, string>,
  coverage?: BatchCoverage,
  stop: LaneStop = new LaneStop(),
): Promise<{
  ok: boolean;
  records: TestRecord[];
  conflicts: TestRecord[];
  seconds: number;
  unexplained: number;
  executions: Execution[];
  failures: Map<TestRecord, string>;
  settled: RepeatsSettled[];
}> {
  const records: TestRecord[] = [];
  // What each identity asking for repeats came to in each pass that ran its
  // unit, why each that has settled needs no more, and the units that need no
  // more repeats, with why.
  const outcomes = new Map<string, PassOutcome[]>();
  const settledAskers = new Map<string, string>();
  const settledUnits = new Map<Unit, string[]>();
  // The message each failing record's report gave it.
  const failures = new Map<TestRecord, string>();
  const conflicts: TestRecord[] = [];
  // What each pass recorded, kept apart from the other passes. Whether a
  // pass ran what it was asked to is a statement about that pass, and a
  // reader taking the batch's records as one list cannot tell a pass that
  // ran from one that stopped part way.
  const executions: Execution[] = [];
  // The passes that started a command, which a stop can leave short of
  // every pass the batch set up.
  const began = new Set<Execution>();
  let ok = true;
  // Whether a command failed by itself, as a stop does not make one fail.
  let failed = false;
  let seconds = 0;
  // Executions that ended badly having recorded no failure of their own,
  // which is a failure somewhere the records cannot see: a runner that
  // could not start, a command that died before reporting.
  //
  // Counted per execution rather than over the batch, because an excusal
  // is a statement about one invocation. A repeat that died having
  // recorded nothing sits in the same list of records as a repeat that
  // recorded a failure a flake rate excuses, and a reader taking the
  // batch's records as one list cannot tell that from a batch where
  // every execution ran.
  let unexplained = 0;
  // Seconds the records the suite places in a unit took, and what the
  // units' hooks took, over every pass.
  let ran = 0;
  // What each unit's hooks took, once for each pass that opened it.
  const hooks: { unit: string; seconds: number }[] = [];
  for (let run = 1; run <= batchRepeats(batch); run++) {
    if (stop.signal !== undefined) break;
    const due = unitsForRun(batch, run, executions[0]?.registered);
    const requests = due.filter((request) => !settledUnits.has(request.unit));
    // A pass whose every unit needs no more repeats is not made.
    if (due.length > 0 && requests.length === 0) break;
    console.log(
      `ci-lane: starting ${batch.suite.id}, run ${run} of ` +
        `${batchRepeats(batch)}`,
    );
    const outputDir = path.join(workDir, `${batch.suite.id}-${run}`);
    const batchSpool = path.join(outputDir, "spool");
    await Deno.mkdir(batchSpool, { recursive: true });
    // The tests a unit's skip list named for the plan, by unit and name.
    // Each is a test the plan gave another lane, or none, or one the
    // manifest does not hold that the first pass ran already, so the skip
    // its process registers is a fact about this lane's share rather than
    // about the test. The list's other entries are the leaves a
    // configuration declares unavailable, whose skips this lane records.
    const shared = new Set(
      requests.flatMap((request) =>
        request.skip.map((name) => `${request.unit}\t${name}`)
      ),
    );
    // What this pass's units' hooks took, summed over their reports.
    const hooked = new Map<string, number>();
    const execution: Execution = {
      units: requests.map(({ unit }) => unit),
      records: [],
      registered: new Map(),
    };
    executions.push(execution);
    /** Adds `names` to what `unit` registered in this pass. */
    const register = (unit: string, names: Iterable<string>): void => {
      const known = execution.registered.get(unit);
      if (known === undefined) execution.registered.set(unit, new Set(names));
      else for (const name of names) known.add(name);
    };
    const invocations = await batch.suite.command(requests, {
      root: options.root,
      outputDir,
      spoolDir: batchSpool,
      ...(options.base === undefined ? {} : { baseRef: options.base }),
      ...coverage,
    });
    for (const invocation of invocations) {
      if (stop.signal !== undefined) break;
      began.add(execution);
      const { results } = invocation;
      const outcome = await runInvocation(invocation, {
        ...env,
        // Each execution writes into a spool of its own, so a repeat
        // cannot read the previous run's fragments and a failure part
        // way through keeps what finished. Its tests are named relative
        // to the working tree the lane tests.
        CF_TEST_RECORDS_DIR: batchSpool,
        [ROOT_VARIABLE]: options.root,
        ...invocation.env,
      }, stop);
      seconds += outcome.seconds;
      if (!outcome.ok) ok = false;
      if (!outcome.ok && !outcome.stopped) failed = true;
      // A command a stop cut short neither passed nor failed its check. One
      // that exited by itself did, whenever the stop arrived.
      if (invocation.exitStatus !== undefined && !outcome.stopped) {
        spoolRecords(batchSpool, [{
          line: "record",
          test: invocation.exitStatus,
          outcome: outcome.ok ? "pass" : "fail",
          durationMs: Math.round(outcome.seconds * 1000),
        }]);
      }
      const collected = await collectRecords({
        spoolDir: batchSpool,
        ...(results === undefined ? {} : { results }),
        surfaces: batch.suite.recordSurfaces,
        ...(batch.suite.variant === undefined
          ? {}
          : { variant: batch.suite.variant }),
        known: (test, file) => {
          const named = batch.suite.variant === undefined
            ? test
            : { ...test, v: batch.suite.variant };
          const location = batch.suite.locate(
            file === undefined ? { test: named } : { test: named, file },
          );
          return location?.level === "unit" &&
            (batch.known?.has(knownKey(location.unit, named)) ?? false);
        },
      });
      if (
        !outcome.ok &&
        !collected.records.some((record) => record.outcome === "fail")
      ) {
        unexplained += 1;
      }
      // A skip of the plan's ships no record, and says only that the file
      // reached the test. A skip the test registers itself ships, and so
      // does one a configuration declares.
      for (const record of collected.listed) {
        execution.records.push(record);
        const location = batch.suite.locate(record);
        const planned = location?.level === "unit" &&
          [record.test.n, ...enclosingNames(record.test.n)].some((name) =>
            shared.has(`${location.unit}\t${name}`)
          );
        if (!planned) records.push(record);
      }
      for (const record of collected.records) {
        execution.records.push(record);
        if (batch.suite.locate(record)?.level === "unit") {
          ran += record.durationMs / 1000;
        }
        records.push(record);
      }
      for (const conflict of collected.conflicts) conflicts.push(conflict);
      for (const [record, message] of collected.failures) {
        failures.set(record, message);
      }
      for (const [file, names] of await readRegistered(batchSpool, results)) {
        register(file, names);
      }
      for (const marked of await readWholeRuns(batchSpool, results)) {
        for (const [file, names] of Object.entries(marked.tests)) {
          // A file is placed by the kind and scope its tests record under
          // and the file itself, so one that registered no test still says
          // its unit holds none.
          const location = batch.suite.locate({
            test: { k: marked.kind, s: marked.scope, n: names[0] ?? file },
            file,
          });
          if (location?.level === "unit") register(location.unit, names);
        }
      }
      for (const record of collected.hooks) {
        const location = batch.suite.locate(record);
        if (location?.level !== "unit") continue;
        hooked.set(
          location.unit,
          (hooked.get(location.unit) ?? 0) + record.durationMs / 1000,
        );
      }
      await Deno.remove(batchSpool, { recursive: true }).catch(() => {});
      await Deno.mkdir(batchSpool, { recursive: true });
    }
    for (const [unit, seconds] of hooked) {
      ran += seconds;
      hooks.push({ unit, seconds });
    }
    if (stop.signal === undefined) {
      settleRepeats(batch, execution, outcomes, settledAskers, settledUnits);
    }
  }
  // A batch that stopped part way measured only the part it ran, so its
  // figures fail. The cost fit reads them as a bound, and only where the
  // floor written beside them below passes.
  if (stop.signal !== undefined) ok = false;
  const measured = coverage !== undefined;
  // A pass the stop came before is no pass the batch made.
  const made = stop.signal === undefined
    ? executions
    : executions.filter((execution) => began.has(execution));
  const figures: [BatchMeasurementKind, number][] = [
    ["spent", seconds * 1000],
    ["ran", ran * 1000],
    ["units", made.reduce((sum, { units }) => sum + units.length, 0)],
    ["passes", made.length],
    ["projected", batch.projected * 1000],
  ];
  // What the passes it made are priced at, each pass whole, which is what
  // the packer multiplies a suite's correction by and so what the
  // correction is fitted against: what the tests took is a different
  // figure where the prices take no account of something, such as
  // coverage, that slows them.
  const shape = batch.prices === undefined || made.length === 0
    ? undefined
    : shapeOf(made, batch.prices);
  if (shape !== undefined) figures.push(["priced", shape.tests * 1000]);
  // A batch the stop cut short says something all the same: the passes it
  // made, the one cut short counted whole, take at least as long as the
  // batch had run. Its own figures fail, since they describe only the part
  // it ran, and one more says that they bound the passes it made from
  // below, with the floor their longest units set. That one passes only
  // where no command failed by itself, since a batch that waited out a
  // failing test says nothing of what running the suite costs. A command
  // the stop killed failed for the stop, and what its records say then is
  // unfinished: a file's own hooks are recorded as failed until they end.
  const stopped = shape !== undefined && stop.signal !== undefined;
  spoolRecords(spool, [
    ...records,
    // What the batch spent, what its tests took between them, how many
    // times its passes opened a unit, how many passes it made, what the
    // packer charged the lane for the batch, and, where it made a pass and
    // the packer priced its units, what it priced its passes' tests at. The publisher fits a
    // suite's cost from what it spent, its units, its passes and its
    // priced tests, or what its tests took where it says no price. What
    // the packer charged is not fitted from: set beside what it spent, it
    // says how far the fit the lane was packed by was out.
    //
    // The tests' own time is summed here rather than read back from the
    // records, because a reader has no way to tell which of a report's
    // records came from which batch. It is summed over the records the
    // suite places in a unit, which are the ones a manifest can hold and
    // the packer charges by. A record the suite places in no unit, such
    // as one a wrapper writes for its whole invocation, is part of what
    // the batch spent beyond its units' tests. What each unit's hooks
    // took is in it as well, since the packer charges that through the
    // same correction, and it is also written for each unit each time a
    // pass opened it, which is what the publisher reads it from.
    ...figures.map(([kind, figure]) =>
      measurementRecord(
        batchMeasurementName(batch.suite.id, measured, kind),
        figure,
        ok,
      )
    ),
    ...(stopped
      ? [
        measurementRecord(
          batchMeasurementName(batch.suite.id, measured, "stoppedFloor"),
          shape.floor * 1000,
          !failed,
        ),
      ]
      : []),
    ...hooks.map(({ unit, seconds }) =>
      timingRecord(
        hooksMeasurementName(batch.suite.id, measured, unit),
        seconds,
        ok,
      )
    ),
  ]);
  const settled: RepeatsSettled[] = [];
  for (const [unit, why] of settledUnits) {
    const made = executions.filter(({ units }) => units.includes(unit)).length;
    const skipped = (batch.runs.get(unit) ?? 1) - made;
    if (skipped > 0) settled.push({ unit, skipped, why });
  }
  return {
    ok,
    records,
    conflicts,
    seconds,
    unexplained,
    executions,
    failures,
    settled,
  };
}

/**
 * Helper for `runBatch()`, which adds what each identity asking for repeats
 * came to in `execution` to `outcomes`, adds to `askersSettled` each such
 * identity that now needs no more repeats, with why, and adds to `settled` each
 * unit of the execution whose every such identity needs no more, with why.
 *
 * An identity that has settled stays settled, whatever a later pass that its
 * unit makes for another identity comes to for it: what settled it has
 * already happened at this commit.
 */
function settleRepeats(
  batch: Batch,
  execution: Execution,
  outcomes: Map<string, PassOutcome[]>,
  askersSettled: Map<string, string>,
  settled: Map<Unit, string[]>,
): void {
  for (const unit of execution.units) {
    const askers = batch.askers?.get(unit);
    if (askers === undefined || settled.has(unit)) continue;
    const why: string[] = [];
    for (const key of askers) {
      const already = askersSettled.get(key);
      if (already !== undefined) {
        why.push(already);
        continue;
      }
      const mine = execution.records.filter((record) =>
        testIdentityKey(record.test) === key
      );
      const outcome: PassOutcome = mine.some(({ outcome }) =>
          outcome === "fail"
        )
        ? "fail"
        : mine.some(({ outcome }) => outcome === "pass")
        ? "pass"
        : "none";
      const history = [...outcomes.get(key) ?? [], outcome];
      outcomes.set(key, history);
      const reason = repeatSettled(history);
      if (reason !== undefined) {
        const said = `${mine[0]?.test.n ?? key}: ${reason}`;
        askersSettled.set(key, said);
        why.push(said);
      }
    }
    if (why.length === askers.size) {
      settled.set(unit, why);
      console.log(clipped(
        `ci-lane: not repeating ${unit} of ${batch.suite.id} again, because ` +
          why.join("; "),
      ));
    }
  }
}

/** What reading a batch's records against what it was asked to run found. */
export interface Accounting {
  /** Failing identities whose failure fails the lane. */
  gating: string[];

  /** Failing identities a flake rate excuses, where they are excused. */
  excused: string[];

  /**
   * Identities a pass was asked to run and no record of that pass
   * accounts for, which the tree holds or may hold, by key. An excused
   * failure beside one of these is not excused: an invocation that
   * recorded a failure and then stopped has run almost nothing while
   * satisfying any weaker test.
   */
  unaccounted: Missed[];

  /**
   * Identities a pass was asked to run that the tree holds no test for,
   * as the names that pass's test processes registered show, and that no
   * pass left unaccounted for. A manifest carries one for a test renamed
   * since it was published, in a file the tree still holds.
   * An invocation that stopped cannot have left one of these unrecorded,
   * since there was nothing to record, so an excusal stands beside them.
   */
  absent: string[];

  /**
   * Units a pass was asked to run and recorded nothing for. A unit runs
   * its tests or it does not, so nothing recorded is a runner that ran
   * none of it.
   */
  silent: Missed[];

  /**
   * The units a failure was seen in, whether or not it was excused. A
   * measured set holding one of these measured its member through a
   * failing test.
   */
  failedUnits: string[];
}

/** Something passes of a batch were asked to run, and which missed it. */
export interface Missed {
  /** An identity's key, or a unit. */
  name: string;

  /** The passes that missed it, counting from one. */
  passes: number[];

  /** How many passes ran its unit. */
  of: number;
}

/**
 * Reads one batch's records against what it was asked to run, a pass at
 * a time.
 *
 * Each pass is judged on its own records and its own registrations,
 * since the rule is per invocation and not per set of them: a pass that
 * stopped part way has not run what it was asked to however much the
 * other passes recorded. A suite hands each unit of a pass to one of its
 * invocations, so judging a pass judges each invocation it ran.
 *
 * An identity is accounted for by a record naming it or naming a test
 * inside it. A stand-in is accounted for by its unit recording anything
 * at all: a stand-in is what the packer places for a unit no manifest
 * has seen, and no record will ever carry its name, because a real record
 * is named for a test rather than for a file.
 *
 * An identity that went unaccounted for while its unit recorded costs an
 * excusal rather than the run, unless what the pass registered shows the
 * tree holds no such test. A manifest is hours old by construction, and it
 * holds every identity the default branch was still recording in a file the
 * tree held then, so it can name tests the tree under test does not hold,
 * such as one renamed since. Only that tree's registrations show which those
 * are. No run of the tree can record an identity they show absent, and its
 * missing record says nothing about whether an invocation stopped, so it is
 * set apart as absent and an excusal stands beside it. Where the pass's
 * registrations say nothing about a unit, as for a suite whose processes
 * write no results or a process whose module never loaded, the
 * identity stays unaccounted for.
 */
export function accountFor(
  batch: Batch,
  asked: readonly Selection[],
  executions: readonly Execution[],
  nonGating: ReadonlySet<string>,
): Accounting {
  const gating = new Set<string>();
  const excused = new Set<string>();
  const failedUnits = new Set<string>();
  const unaccounted = new Map<string, Missed>();
  const absent = new Set<string>();
  const silent = new Map<string, Missed>();
  const mine = asked.filter(({ entry }) => entry.suite === batch.suite.id);
  for (const [index, { units, records, registered }] of executions.entries()) {
    const pass = index + 1;
    /** Notes that this pass missed `name`, which `unit` holds. */
    const miss = (into: Map<string, Missed>, name: string, unit: string) => {
      const missed = into.get(name) ?? {
        name,
        passes: [],
        of: executions.filter((ran) => ran.units.includes(unit)).length,
      };
      // Once per pass, however many selections name it.
      if (missed.passes.at(-1) !== pass) missed.passes.push(pass);
      into.set(name, missed);
    };
    const heard = new Set<string>();
    const heardUnits = new Set<string>();
    for (const record of records) {
      const location = batch.suite.locate(record);
      if (location?.level === "unit") heardUnits.add(location.unit);
      const key = testIdentityKey(record.test);
      heard.add(key);
      // Ingestion drops the case a `describe` reports for itself wherever a
      // leaf inside it reports, unless the batch knows it or it failed on its
      // own account, so a leaf's record, skipped or not, is what accounts for
      // every other `describe` enclosing it.
      for (const outer of enclosingNames(record.test.n)) {
        heard.add(testIdentityKey({ ...record.test, n: outer }));
      }
      if (record.outcome !== "fail") continue;
      if (location?.level === "unit") failedUnits.add(location.unit);
      (nonGating.has(key) ? excused : gating).add(key);
    }
    for (const unit of units) {
      if (!heardUnits.has(unit)) miss(silent, unit, unit);
    }
    for (const { entry } of mine) {
      if (!units.includes(entry.unit)) continue;
      const key = testIdentityKey(entry.test);
      if (isStandIn(entry)) {
        if (!heardUnits.has(entry.unit)) miss(unaccounted, key, entry.unit);
        continue;
      }
      if (heard.has(key)) continue;
      if (registersNoSuchTest(registered.get(entry.unit), entry.test.n)) {
        absent.add(key);
      } else miss(unaccounted, key, entry.unit);
    }
  }
  /** What was missed, in order of name. */
  const byName = (missed: Map<string, Missed>): Missed[] =>
    [...missed.values()].sort((a, b) => a.name < b.name ? -1 : 1);
  return {
    gating: [...gating].sort(),
    excused: [...excused].sort(),
    unaccounted: byName(unaccounted),
    absent: [...absent].filter((key) => !unaccounted.has(key)).sort(),
    silent: byName(silent),
    failedUnits: [...failedUnits].sort(),
  };
}

/**
 * Whether the names a unit's test processes registered show its tree
 * holds no test named `name`. No registration at all shows nothing.
 *
 * A name is held where it was registered, and where it encloses a name
 * that was.
 *
 * A name is shown absent only where everything registered that encloses
 * it is a `describe`, which a registered name is where another
 * registered name lies inside it. A registered test holds more than its
 * registration says: the steps its body names as it runs are recorded
 * beneath it and registered nowhere. A `describe` registered with nothing
 * inside it reads as such a test, and a name missing from it says nothing.
 */
function registersNoSuchTest(
  registered: ReadonlySet<string> | undefined,
  name: string,
): boolean {
  if (registered === undefined) return false;
  const holdsInside = (outer: string): boolean => {
    for (const other of registered) {
      if (other.startsWith(outer + NAME_SEPARATOR)) return true;
    }
    return false;
  };
  if (registered.has(name) || holdsInside(name)) return false;
  return enclosingNames(name).every((outer) =>
    !registered.has(outer) || holdsInside(outer)
  );
}

/** What a batch's records came to, and whether it passed. */
export interface Verdict {
  passed: boolean;
  accounting: Accounting;

  /**
   * Whether the batch accounted for everything it was asked to run that the
   * tree holds, which is what lets a flake rate excuse a failure.
   */
  excusing: boolean;
}

/**
 * Judges one batch that ran `asked`, and says what its records came to.
 *
 * The records decide, rather than the command's exit status: a runner that
 * failed only on identities a flake rate excuses exits non-zero and has told
 * the run nothing it should stop for, and a runner that exited zero having
 * run none of its unit has. What the exit status is still read for is an
 * execution that ended badly having recorded no failure at all, which the
 * records by themselves cannot describe.
 *
 * An invocation is excused only when it accounted for every identity it was
 * asked to run that the tree holds: one that recorded a failure and then
 * stopped has run almost nothing while satisfying any weaker test.
 */
export function judgeBatch(
  batch: Batch,
  asked: readonly Selection[],
  result: { executions: readonly Execution[]; unexplained: number },
  nonGating: ReadonlySet<string>,
): Verdict {
  const accounting = accountFor(batch, asked, result.executions, nonGating);
  const excusing = accounting.unaccounted.length === 0;
  describeAccounting(batch.suite.id, accounting, excusing);
  return {
    passed: accounting.gating.length === 0 &&
      accounting.silent.length === 0 && result.unexplained === 0 &&
      (accounting.excused.length === 0 || excusing),
    accounting,
    excusing,
  };
}

/** Says what a batch's records came to, where they came to anything. */
export function describeAccounting(
  suite: string,
  accounting: Accounting,
  excusing: boolean,
): void {
  const lines: string[] = [];
  section(
    lines,
    `${suite}: ${accounting.gating.length} failures this run fails for:`,
    accounting.gating,
  );
  section(
    lines,
    excusing
      ? `${suite}: ${accounting.excused.length} failures too flaky to ` +
        `judge a change by, which do not fail this run:`
      : `${suite}: ${accounting.excused.length} failures a flake rate ` +
        `would excuse, which fail this run because a pass of the batch did ` +
        `not account for everything it was asked to run that the tree ` +
        `holds:`,
    accounting.excused,
  );
  // Named whenever there are any, because this is the one list that
  // decides whether an excusal holds. A summary saying the batch left
  // something unaccounted for and not saying what is a message nobody can
  // act on.
  section(
    lines,
    `${suite}: ${accounting.unaccounted.length} identities a pass has no ` +
      `record of, which the tree holds or may hold:`,
    accounting.unaccounted.map(describeMissed),
  );
  // Named as well, though they decide nothing: a rename among them keeps
  // its history under the old name until an alias joins it to the new
  // one, and this is where its author sees that it needs one.
  section(
    lines,
    `${suite}: ${accounting.absent.length} identities the tree holds no ` +
      `test for, which a rename since the manifest would explain:`,
    accounting.absent,
  );
  section(
    lines,
    `${suite}: ${accounting.silent.length} units a pass recorded nothing ` +
      `for, and so did not run:`,
    accounting.silent.map(describeMissed),
  );
  if (lines.length > 0) say(lines);
}

/**
 * Adds to `lines` a paragraph headed `head` that lists `items`, set off
 * from anything `lines` holds already, where there are any items.
 */
function section(
  lines: string[],
  head: string,
  items: readonly string[],
): void {
  if (items.length === 0) return;
  if (lines.length > 0) lines.push("");
  lines.push(head, "");
  for (const item of items) lines.push(`- ${item}`);
}

/**
 * Names what passes missed, and which passes did where only some of the
 * passes asked to run it missed it.
 */
function describeMissed({ name, passes, of }: Missed): string {
  if (passes.length === of) return name;
  const which = passes.length === 1
    ? `pass ${passes[0]}`
    : `passes ${passes.slice(0, -1).join(", ")} and ${passes.at(-1)}`;
  return `${name} (${which} of ${of})`;
}

/**
 * The units of a batch holding a test that failed every time the batch
 * ran it, each with those tests by key.
 *
 * A test that both passed and failed in the batch has disagreed with
 * itself at this commit already, so running it again adds nothing. A
 * failure the suite places in none of the batch's units is left out, since
 * a lane can run again only a unit it ran.
 */
export function unsettled(
  batch: Batch,
  records: readonly TestRecord[],
): Map<Unit, Set<string>> {
  const outcomes = outcomesOf(records);
  const held = new Set(batch.units.map(({ unit }) => unit));
  const units = new Map<Unit, Set<string>>();
  for (const record of records) {
    const key = testIdentityKey(record.test);
    if (verdictOf(outcomes.get(key)) !== "fail") continue;
    const location = batch.suite.locate(record);
    if (location?.level !== "unit" || !held.has(location.unit)) continue;
    units.set(location.unit, (units.get(location.unit) ?? new Set()).add(key));
  }
  return units;
}

/** A batch whose failures a lane of the full run runs again. */
export interface Rerun {
  batch: Batch;

  /** The environment the batch ran in. */
  env: Record<string, string>;

  /** What `unsettled()` found in the batch's records. */
  failing: ReadonlyMap<Unit, ReadonlySet<string>>;
}

/** What rerunning a lane's failures came to, with each test by key. */
export interface Reruns {
  /** Seconds the reruns took. */
  seconds: number;

  /** Tests that passed on a rerun. */
  passed: string[];

  /** Tests a rerun recorded, and that never passed. */
  failed: string[];

  /** Tests whose unit ran again, and that no rerun recorded. */
  unrecorded: string[];

  /** Tests whose unit was not run again, for want of budget. */
  unrun: string[];

  /** Records the reruns kept as written, as `runBatch()` reports them. */
  conflicts: TestRecord[];
}

/**
 * Runs again the units holding a test that failed every time its batch
 * ran it, and ships what those runs record as ordinary records.
 *
 * The publisher reads a test that passed and failed at one commit, in one
 * order, as flaky, and a test run once per commit can never do that, so
 * its failures on the full run read as commits breaking it. These reruns
 * give it the pass a flaky test needs, and a test that fails every rerun
 * goes on reading as broken. They collect evidence and decide nothing:
 * what the lane fails for is settled from the batches' own records.
 *
 * A unit runs again as its batch's first pass ran it, with the same skip
 * list, so the rerun asks the same tests the same thing. A unit its suite
 * runs whole runs whole again, and is charged for every test it holds.
 * Coverage is off, since nothing scores what a rerun would measure.
 *
 * Each rerun goes to the batch holding the unit that has run again least,
 * across every batch, and offers that batch's units the budget in the same
 * order, so the budget is spread over the lane's failures before it is
 * spent on one of them. A unit starts only where what the packer charges
 * for it fits in what the reruns have left of `dials.RERUN_BUDGET_SECONDS`, and
 * the reruns' own time is what they take off it. A lane told to stop
 * starts no rerun.
 */
export async function rerunFailures(
  reruns: readonly Rerun[],
  manifest: Manifest,
  selections: readonly Selection[],
  options: LaneOptions,
  workDir: string,
  spool: string | undefined,
  dials: Dials,
  stop: LaneStop = new LaneStop(),
): Promise<Reruns> {
  let seconds = 0;
  let passes = 0;
  const passed = new Set<string>();
  const recorded = new Set<string>();
  const reached = new Set<string>();
  const conflicts: TestRecord[] = [];
  const waiting = reruns.map(({ failing }) => new Map(failing));
  // How many times each batch's units have run again.
  const counts = reruns.map(() => new Map<Unit, number>());
  /** What the packer charges for one pass of `batch` over `requests`. */
  const chargeFor = (
    batch: Batch,
    requests: readonly UnitRequest[],
  ): number => {
    const held = new Set(requests.map(({ unit }) => unit));
    return suiteCharge(
      manifest,
      batch.suite.id,
      selections
        .filter(({ entry }) =>
          entry.suite === batch.suite.id && held.has(entry.unit)
        )
        .map(({ entry }) => ({ entry, repeats: 1 })),
    );
  };
  while (stop.signal === undefined) {
    const left = dials.RERUN_BUDGET_SECONDS - seconds;
    let next: number | undefined;
    let least = Infinity;
    for (const [index, { batch }] of reruns.entries()) {
      const pending = waiting[index]!;
      for (const request of batch.units) {
        if (!pending.has(request.unit)) continue;
        const times = counts[index]!.get(request.unit) ?? 0;
        // What is left only shrinks, so a unit that does not fit on its
        // own now never will.
        if (
          times >= dials.RERUN_EXECUTIONS || chargeFor(batch, [request]) > left
        ) {
          pending.delete(request.unit);
          continue;
        }
        if (times < least) {
          least = times;
          next = index;
        }
      }
    }
    if (next === undefined) break;
    const { batch, env } = reruns[next]!;
    const pending = waiting[next]!;
    const count = counts[next]!;
    // The first unit offered fits on its own, so something is chosen. One
    // that fits on its own but not beside those already chosen waits for
    // a later rerun, where it is offered ahead of them.
    const chosen: UnitRequest[] = [];
    let charge = 0;
    const offered = batch.units
      .filter(({ unit }) => pending.has(unit))
      .sort((a, b) => (count.get(a.unit) ?? 0) - (count.get(b.unit) ?? 0));
    for (const request of offered) {
      const charged = chargeFor(batch, [...chosen, request]);
      if (charged > left) continue;
      chosen.push(request);
      charge = charged;
    }
    // Handed over in the batch's own order, as the batch was.
    const units = batch.units.filter((request) => chosen.includes(request));
    for (const { unit } of units) count.set(unit, (count.get(unit) ?? 0) + 1);
    passes += 1;
    const startedAt = performance.now();
    const result = await runBatch(
      {
        ...batch,
        units,
        runs: new Map(units.map(({ unit }) => [unit, 1])),
        projected: charge,
      },
      options,
      path.join(workDir, `rerun-${passes}`),
      undefined,
      env,
      undefined,
      stop,
    );
    seconds += (performance.now() - startedAt) / 1000;
    spoolRecords(spool, result.records);
    for (const conflict of result.conflicts) conflicts.push(conflict);
    for (const record of result.records) {
      const key = testIdentityKey(record.test);
      recorded.add(key);
      if (record.outcome === "pass") passed.add(key);
    }
    for (const { unit } of units) {
      const keys = [...pending.get(unit)!];
      for (const key of keys) reached.add(key);
      const still = keys.filter((key) => !passed.has(key));
      if (still.length === 0) pending.delete(unit);
      else pending.set(unit, new Set(still));
    }
  }
  const failing = reruns.flatMap(({ failing }) =>
    [...failing.values()].flatMap((keys) => [...keys])
  ).sort();
  return {
    seconds,
    passed: failing.filter((key) => passed.has(key)),
    failed: failing.filter((key) => recorded.has(key) && !passed.has(key)),
    unrecorded: failing.filter((key) => reached.has(key) && !recorded.has(key)),
    unrun: failing.filter((key) => !reached.has(key)),
    conflicts,
  };
}

/** Says what rerunning a lane's failures came to, where it came to anything. */
export function describeReruns(reruns: Reruns, dials: Dials): void {
  if (
    reruns.passed.length + reruns.failed.length + reruns.unrecorded.length +
        reruns.unrun.length === 0
  ) {
    return;
  }
  const lines = [
    "## Reruns",
    "",
    `Rerunning failures took ${duration(reruns.seconds)} of ` +
    `${duration(dials.RERUN_BUDGET_SECONDS)}. What a rerun records is ` +
    "evidence for the publisher, and changes nothing about whether this " +
    "run fails.",
  ];
  section(
    lines,
    "Passed on a rerun, so this commit holds both outcomes for them:",
    reruns.passed,
  );
  section(lines, "Run again and never passed:", reruns.failed);
  section(
    lines,
    "Their unit ran again and no rerun recorded them, so nothing was " +
      "learned about them:",
    reruns.unrecorded,
  );
  section(
    lines,
    "Not run again, because their unit did not fit what was left of the " +
      "budget:",
    reruns.unrun,
  );
  say(lines);
}

/**
 * Prints the end of every log the opened capabilities named.
 *
 * A capability runs outside the test process, so a failure on its side is
 * the half no test record describes, and the directory it wrote to goes
 * when the lane ends. The lane's own output is what survives that — a
 * continuous-integration job keeps it, and a person running a lane is
 * reading it already — so the evidence goes there rather than into an
 * artifact the lane would have to invent a way to upload.
 *
 * Not through `say`: the job summary is rendered prose with a size of its
 * own to keep, and this is a log.
 */
export async function describeCapabilityLogs(
  logs: readonly { capability: string; path: string }[],
  read: (path: string) => Promise<string> = Deno.readTextFile,
): Promise<void> {
  for (const { capability, path: at } of logs) {
    console.log(`\n--- ${capability} log ---`);
    console.log(await logTail(at, read));
    console.log(`--- end of ${capability} log ---`);
  }
}

/**
 * Names the records this lane produced that no suite describes, which is
 * the only report they get before the store half of the drift guard
 * fails on them.
 */
export function describeConflicts(conflicts: readonly TestRecord[]): void {
  if (conflicts.length === 0) return;
  say([
    "These records name a surface the suite that ran them does not " +
    "declare, so they were kept as written rather than marked:",
    "",
    ...[...new Set(conflicts.map((record) => testIdentityKey(record.test)))]
      .map((key) => `- ${key}`),
  ]);
}

/** What a withheld identity is absent for, in words. */
const WITHHELD_REASONS: Record<WithheldReason, string> = {
  flaky: "too noisy to judge a change by",
};

/**
 * Names what the manifest withheld from selection, so that what a lane
 * did not run is visible rather than quietly absent.
 *
 * An identity the change made mandatory comes back in spite of being
 * withheld, since a change touching what a failing test covers is very
 * likely a fix and must be allowed to prove itself. Saying which of them
 * that happened to is the difference between "this did not run" and
 * "this ran because you touched it". An identity in `judged` comes back
 * too, because a coverage gate the plan chose runs the whole of its set.
 */
export function describeWithheld(
  withheld: Manifest["withheld"],
  mandatory: ReadonlyMap<string, SelectionReason>,
  judged: ReadonlySet<string> = new Set(),
): void {
  if (withheld.length === 0) return;
  const lines = [
    "Withheld from selection, so no lane chose them:",
    "",
    "| Identity | Suite | Withheld because | Ran anyway |",
    "| --- | --- | --- | --- |",
  ];
  for (const entry of withheld) {
    const key = testIdentityKey(entry.test);
    const back = mandatory.has(key)
      ? "yes, the change reaches it"
      : judged.has(key)
      ? "yes, a coverage gate the plan chose runs its set"
      : "no";
    lines.push(
      `| ${key} | ${entry.suite} | ${WITHHELD_REASONS[entry.reason]} | ` +
        `${back} |`,
    );
  }
  say(lines);
}

/**
 * What one suite's share of a lane was chosen for, and what it costs, the
 * tests `manifest` holds around its selections included.
 */
function chosenFor(
  manifest: Manifest,
  suite: string,
  selections: readonly Selection[],
): { identities: number; seconds: number; why: string } {
  const mine = selections.filter((s) => s.entry.suite === suite);
  const reasons = Map.groupBy(mine, ({ reason }) => reason);
  return {
    identities: mine.length,
    seconds: testsOf(mine, aroundOf(manifest, mine)).ran,
    why: [...reasons].map(([reason, held]) => `${reason} ${held.length}`)
      .sort().join(", "),
  };
}

/**
 * How much of a lane's projection stands on units nothing has measured:
 * how many of its selections are stand-ins, and the seconds of the
 * projection their own cost decides.
 *
 * Read through `suiteLoad`, which is how the packer charges a suite's
 * tests: the seconds are what each suite's charge comes to less what it
 * would come to without its stand-ins, so that they are a share of the
 * projection rather than a second reading of the same quantity. The
 * overheads a lane pays around a stand-in are measured rather than
 * guessed, and are not here.
 */
function standingOnStandIns(
  manifest: Manifest,
  selections: readonly Selection[],
): { units: number; seconds: number } {
  let units = 0;
  let seconds = 0;
  for (
    const [suite, held] of Map.groupBy(selections, ({ entry }) => entry.suite)
  ) {
    const measured = held.filter(({ entry }) => !isStandIn(entry));
    units += held.length - measured.length;
    seconds += suiteLoad(manifest, suite, held) -
      suiteLoad(manifest, suite, measured);
  }
  return { units, seconds };
}

/**
 * Prints what the lane is about to do, for the job summary.
 *
 * Where the lane is running a selection, each batch says what it is
 * expected to take and why each of its identities was chosen. "Why did
 * my test not run" is the question a selected run provokes, and a
 * summary that only names the suites cannot begin to answer it. The
 * seconds in the table are the own time of the tests and of the tests
 * around them, such as a `describe` whose `beforeAll` every run of a unit
 * runs, and not what the lane will take: the overheads the packer charged
 * on top are per lane rather than per identity, and `projectedSeconds` is
 * where the whole figure is.
 *
 * Not all of that time is measured. A unit nothing has recorded is
 * carried on a stand-in whose cost comes from the suite around it, and
 * the projection line says how many of its seconds those account for.
 */
export function describePlan(
  options: LaneOptions,
  batches: readonly Batch[],
  capabilities: readonly string[],
  fetched: { objectName?: string; absent?: string },
  unschedulable: readonly UnschedulableEntry[],
  crowding: readonly CrowdingSuite[],
  chosen: {
    /** The manifest these selections were made against and costed by. */
    manifest: Manifest;
    selections: readonly Selection[];
    projectedSeconds: number;
  },
  budget: number,
  dials: Dials,
): void {
  // A stand-in's cost is taken from the suite around it rather than from
  // the unit it stands for, so a projection resting on several says what
  // the lane would take if those figures held. Somebody reading this
  // beside a lane that ran four times as long is told as much.
  const standing = standingOnStandIns(chosen.manifest, chosen.selections);
  const lines = [
    `## Lane ${options.lane} of ${options.of}`,
    "",
    fetched.absent === undefined
      ? `Manifest: \`${fetched.objectName}\``
      : `Running unselected: ${fetched.absent}`,
    "",
    `Capabilities: ${capabilities.join(", ") || "none"}`,
    "",
    `Projected: ${duration(chosen.projectedSeconds)} of ${duration(budget)}` +
    (standing.units === 0
      ? ""
      : `, ${duration(standing.seconds)} of it charged to ` +
        `${standing.units} unit${standing.units === 1 ? "" : "s"} ` +
        `nothing has measured`),
    "",
    "| Suite | Units | Tests | Their own time | Executions | Chosen |",
    "| --- | --- | --- | --- | --- | --- |",
    ...batches.map((batch) => {
      const share = chosenFor(
        chosen.manifest,
        batch.suite.id,
        chosen.selections,
      );
      return `| ${batch.suite.id} | ${batch.units.length} | ` +
        `${share.identities} | ${duration(share.seconds)} | ` +
        `${batchRepeats(batch)} | ${share.why} |`;
    }),
  ];
  // An identity of a suite no lane can hold is past the bound by that
  // suite's fixed charge and by nothing about itself, so the suite's own
  // line below says everything naming it would.
  const unholdable = unholdableSuites(crowding);
  const expensive = unschedulable.filter((entry) =>
    !unholdable.has(entry.suite)
  );
  // A discretionary identity costing more than the bound a lane is packed
  // to finish inside runs nowhere, because no lane can hold it inside that
  // bound. Naming it is what turns that into something somebody can act
  // on; the sixty-second rule is where such a test gets split. The summary
  // has the withheld and coverage reports to hold after this one, so this
  // one takes a fixed share of it and the count says how much there is.
  const { named, rest } = costliestUnschedulable(expensive, dials);
  section(lines, "Nothing can run these, so nothing did:", [
    ...named.map((entry) =>
      `${entry.suite}: ${testIdentityKey(entry.test)} costs ` +
      `${duration(entry.cost)}, more than a lane can hold`
    ),
    ...(rest.length > 0 ? [`and ${rest.length} more`] : []),
  ]);
  // What a lane pays before it runs anything of a suite. Past a lane's
  // budget nothing can share a lane with one of that suite's tests, so the
  // suite takes a lane per test it places; past the bound no lane can hold
  // it at all. Either way the tests named above are not what is expensive,
  // and a plan that only named them would send somebody to look at the
  // wrong thing.
  section(
    lines,
    "Suites a lane cannot fill around:",
    crowding.map(crowdingLine),
  );
  say(lines);
}

/** What the lane reaches for beyond its own arguments. */
export interface LaneDeps {
  /**
   * Where the manifest comes from, read at a moment. Every caller names
   * one, and the store is named at the command line alone.
   */
  manifest: (options: { at: string }) => Promise<ManifestFetch>;

  /**
   * The repository the lane runs: the dials it plans, runs and reports
   * under, the suites its working tree holds, the capabilities they may
   * open, and how a failing test is run again. A test supplies one whose
   * suites and capabilities say what the working tree holds and what
   * opening each capability would do, which is the only way what the lane
   * does with a batch — opening its capabilities, running it, gathering
   * what it recorded — can be exercised without running the repository's
   * real suites to find out.
   */
  repository: Repository;

  /**
   * Where the lane writes what it measured about itself. The default is
   * the enclosing run's spool, which is the job the lane is. A caller
   * that supplies one is saying where those measurements go, and a lane
   * run from inside a test needs to, because the enclosing run there is
   * the run testing it and its spool ships.
   */
  spool?: () => string | undefined;

  /**
   * What tells the lane to stop part way through, made once the lane is
   * about to run anything. The command line stops it on SIGINT and
   * SIGTERM; a lane run from inside a test is stopped by the test.
   */
  stop?: () => LaneStop;

  /**
   * What git says of the tracked files of the checkout at `root`, which a
   * lane reads before its batches and after them. The default asks git; a
   * lane run from inside a test whose root is no checkout says what the
   * checkout holds.
   */
  checkout?: (root: string) => Promise<CheckoutState>;
}

/**
 * The manifest the lanes testing this checkout's commit resolve, as the
 * store gave it, or why there is none.
 *
 * Anything that reads a manifest for a checkout resolves it here. One
 * that resolved it some other way could be describing a different
 * manifest from the one those lanes read, and nothing it printed would
 * say so.
 */
export async function resolveManifest(
  options: Pick<LaneOptions, "at" | "root">,
  deps: Pick<LaneDeps, "manifest" | "repository">,
): Promise<ManifestFetch> {
  const fetched = await deps.manifest({ at: manifestMoment(options) });
  if (fetched.manifest === undefined) return fetched;
  // The checkout's alias lines are part of the tree the plan is a function
  // of: a manifest published before a line landed names what it renames by
  // the old name.
  const resolver = await loadAliases(deps.repository, options.root);
  return {
    ...fetched,
    manifest: manifestUnderAliases(fetched.manifest, resolver),
  };
}

/** What one run makes of a tree: the tree as it prices it, and packed. */
export interface PlanOver {
  /** The tree read against the manifest, before any pricing. */
  read: Census;

  /** The tree read against the manifest, priced the way the run prices it. */
  seen: PricedCensus;

  /** What the tree holds, packed into the run's lanes. */
  laid: Plan;

  /**
   * The measured sets the change reached, and those whose gates the plan
   * chose, which are the sets the lanes measure and the verdicts the job
   * joining them reaches.
   */
  coverage: CoverageGateSelection;

  /**
   * Whether the run needs more lanes than it may take, which only a run
   * counting its own lanes finds out, so never where they were given.
   */
  capped: boolean;
}

/** What a run is asked to do with a tree, beside the tree itself. */
interface RunInput {
  /** The manifest, or nothing where the store holds none for the commit. */
  manifest: Manifest | undefined;

  /** The files the change touched, and none for the full run. */
  changed: ReadonlySet<string>;

  /**
   * The files the default branch gained between the manifest's commit and
   * where the change branched off, and none for the full run.
   */
  landed: ReadonlySet<string>;

  suites: readonly Suite[];
  full: boolean;

  /**
   * When the suites' platform runs whole. A run of a `nightly` platform
   * that is not the full one chooses nothing by score, whatever `scale` is.
   */
  fullRun: FullRun;

  /** What multiplies `dials.DISCRETIONARY_SECONDS`. One where not given. */
  scale?: number | undefined;

  /** The dials the run is planned under. */
  dials: Dials;

  /** The members that carry no measured set, which the census counts. */
  excluded: ReadonlyMap<string, CoverageExclusion>;
}

/**
 * What a run packs a tree into, given the manifest it resolved, what its
 * change touched, whether it is the full run, how much it spends on tests
 * chosen by score, and how many lanes it has: where that is not given, as
 * many as the job ahead of the lanes counts. Pure: the lanes of a run and
 * anything describing what they did compute it here, so the two cannot
 * come to different answers.
 *
 * Whether the run is the full one is the whole of what the two kinds of
 * run differ by here. Under `everything` every identity is required, so
 * the exclusions and the value, density and exploration passes have
 * nothing left to act on and the packer behaves the same way for both.
 *
 * A suite is priced as measured when the run measures it, and a pull
 * request measures the suites of the gates its plan chose, which pricing
 * has to know before the plan is packed. So the plan is packed first with
 * no suite priced as measured, which is the answer wherever it chooses no
 * gate. Where it chose some, it is packed again with those gates' suites
 * priced as measured and only their gates offered, and again with fewer
 * for as long as it then chooses no gate of some of those suites. The
 * suites it may choose from shrink each time, so this ends, and it ends
 * with every suite priced the way the lanes will run it. Every packing
 * has the same number of lanes.
 */
export function planOver(input: RunInput & { lanes?: number }): PlanOver {
  const read = census(
    input.suites,
    input.manifest,
    input.changed,
    input.landed,
    input.dials,
    input.excluded,
  );
  const { lanes, capped } = input.lanes === undefined
    ? lanesNeeded(input, read)
    : { lanes: input.lanes, capped: false };
  const packed = (
    gates: readonly GateChoice[],
    measured: ReadonlySet<string>,
  ) => {
    const seen = pricedForRun(
      read,
      input.suites,
      (suite) => input.full || measured.has(suite),
    );
    return { seen, laid: plan({ ...packingOf(input, seen, gates), lanes }) };
  };
  const judging = new Map(
    read.gates.map((gate) => [testIdentityKey(gate.entry.test), gate.judges]),
  );
  let gates = read.gates;
  let measured = new Set<string>();
  let { seen, laid } = packed(gates, measured);
  for (;;) {
    const chosen = new Set(
      laid.gates.flatMap((gate) => {
        const suite = judging.get(testIdentityKey(gate.entry.test));
        return suite === undefined ? [] : [suite];
      }),
    );
    if (
      input.full ||
      (chosen.size === measured.size &&
        [...chosen].every((suite) => measured.has(suite)))
    ) {
      break;
    }
    measured = chosen;
    gates = gates.map((gate) =>
      gate.reached && !chosen.has(gate.judges)
        ? { ...gate, reached: false }
        : gate
    );
    ({ seen, laid } = packed(gates, measured));
  }
  return {
    read,
    seen,
    laid,
    coverage: coverageGateSelection(input.suites, read.gates, laid.gates),
    capped,
  };
}

/** Helper for `planOver` and the lane count: what the packer is given. */
function packingOf(
  input: RunInput,
  seen: PricedCensus,
  gates: readonly GateChoice[],
): Omit<PlanInput, "lanes"> {
  return {
    manifest: seen.manifest,
    dials: input.dials,
    mandatory: seen.mandatory,
    capabilities: capabilitiesBySuite(input.suites),
    wholeUnits: wholeUnits(input.suites),
    gates,
    ...(input.full
      ? { policy: "everything" as const }
      : input.fullRun === "nightly"
      ? { policy: "mandatory" as const }
      : {
        discretionarySeconds: (input.scale ?? 1) *
          input.dials.DISCRETIONARY_SECONDS,
      }),
  };
}

/**
 * What the lanes of every platform `suites` name run together, each
 * platform's share planned apart as `asked` says, into as many lanes as it
 * would take.
 */
export function joinedPlan(
  suites: readonly Suite[],
  capabilities: ReadonlyMap<string, Capability>,
  asked: Omit<RunInput, keyof PlatformShare>,
): JoinedPlan {
  return joinPlans(
    [...platformShares(suites, capabilities).values()].map((share) =>
      planOver({ ...share, ...asked }).laid
    ),
  );
}

/** What every lane of a run works out before taking its own share. */
export interface LanePlan extends PlanOver {
  /** The manifest as the store gave it, or why there is none. */
  fetched: ManifestFetch;
}

/**
 * The plan every lane of a platform computes over this tree: the manifest
 * this commit belongs to, the tree read against it, and the platform's
 * share of what the tree holds packed into `options.of` lanes, or into as
 * many as the job ahead of the lanes would count where that is not given,
 * under `dials`, which the caller derived once from the repository's.
 *
 * A lane runs its own share of this, and the job that counts a run's
 * lanes counts them from it. Anything that describes what a lane would do
 * computes it here rather than packing the tree again, so the description
 * and the lanes cannot disagree about what would run.
 */
export async function lanePlan(
  options: LaneOptions,
  suites: readonly Suite[],
  deps: Pick<LaneDeps, "manifest" | "repository">,
  dials: Dials,
): Promise<LanePlan> {
  // A lane names its platform where the suites run on several.
  const names = [
    ...platformShares(suites, deps.repository.capabilities).keys(),
  ];
  const platform = options.platform ??
    (names.length === 1 ? names[0] : undefined);
  if (platform === undefined) {
    throw new Error(
      `ci-lane: the suites run on the platforms ${names.join(", ") || "none"}` +
        ", so a lane names the one it runs with --platform",
    );
  }
  const fetched = await laneManifest(options, deps);
  return {
    fetched,
    ...await platformPlan(
      { ...options, platform },
      suites,
      fetched.manifest,
      deps.repository,
      dials,
    ),
  };
}

/**
 * The manifest every lane of a run reads, as `resolveManifest()` gives it.
 *
 * @throws where the store could not be read.
 */
async function laneManifest(
  options: LaneOptions,
  deps: Pick<LaneDeps, "manifest" | "repository">,
): Promise<ManifestFetch> {
  const fetched = await resolveManifest(options, deps);
  // Every lane of a run packs its share of one plan, and the plan is only
  // one plan if every lane read the same manifest. A manifest never
  // changes once created, so lanes asking about one moment get one answer
  // from the store, but a store one lane could not reach may be one the
  // next lane read. Packing without a manifest then would lay out a plan
  // its siblings are not following, and a test the two plans put in each
  // other's lanes would run in neither while the run reports a pass.
  if (fetched.unreachable) {
    throw new Error(
      `ci-lane: the manifest store could not be read (${fetched.absent}), ` +
        "and a lane that packed without it might not follow the plan the " +
        "other lanes of this run packed from",
    );
  }
  return fetched;
}

/** A lane's options once the platform it runs is settled. */
export type PlannedLane = LaneOptions & { platform: string };

/**
 * What the lanes of `options.platform` pack over `manifest`: the
 * platform's share of `suites`, planned as `options` says.
 *
 * @throws where no suite runs on that platform.
 */
export async function platformPlan(
  options: PlannedLane,
  suites: readonly Suite[],
  manifest: Manifest | undefined,
  repository: Repository,
  dials: Dials,
): Promise<PlanOver> {
  const { platform } = options;
  const shares = platformShares(suites, repository.capabilities);
  const share = shares.get(platform);
  if (share === undefined) {
    throw new Error(
      `no suite runs on ${platform}; the platforms are ` +
        ([...shares.keys()].join(", ") || "none"),
    );
  }
  return planOver({
    ...share,
    manifest,
    // A full run reads the manifest for what things cost and nothing
    // else, and a run with no diff has touched nothing.
    changed: options.full
      ? new Set()
      : await changedFiles(options.root, options.base),
    landed: options.full
      ? new Set()
      : await landedFiles(options.root, options.base, manifest?.commit),
    full: options.full,
    scale: options.scale,
    dials,
    excluded: repository.coverage.excluded,
    ...(options.of === undefined ? {} : { lanes: options.of }),
  });
}

/** What the job ahead of one platform's lanes hands them. */
export interface RunLanes {
  /**
   * How many lanes the platform takes, and none where its share of the run
   * holds nothing to run, so that a workflow skips its lanes.
   */
  of: number;

  /**
   * What every lane of the platform is told besides its own number, `of`
   * and `--platform`, as words for a command line: the base a change is
   * measured against, `--full` or the scale its labels asked for, and
   * `--partial` for a push's lanes of a platform run whole only nightly.
   */
  args: string[];
}

/**
 * How many lanes a run takes on each platform, by the platform's name, and
 * what to tell each of them: as many as the platform's share needs, up to
 * `dials.LANES_MAX`, or `dials.FULL_LANES_MAX` for a share run whole.
 *
 * This is the whole of what the job ahead of the lanes decides. The lanes
 * then read the same tree against the same manifest and take their own
 * share, so nothing about what runs passes through a job output and there
 * is no second packing to disagree with theirs. The job judging the run's
 * coverage gates is handed the whole of it.
 *
 * Everything else goes to the error stream, because this answers on the
 * standard one and a job reads the answer from there: notes about what
 * the count rests on, and what each lane at that count is projected to
 * take, which also goes to the job summary.
 */
export async function runLanes(
  options: LaneOptions,
  deps: LaneDeps,
): Promise<Record<string, RunLanes>> {
  const dials = deriveDials(deps.repository.dials);
  // The count is what this answers, so a count the command line gave is
  // not one to pack into.
  const { of: _given, ...counting } = options;
  const suites = await deps.repository.topology(options.root);
  const fetched = await laneManifest(options, deps);
  // A push measures the change it brought against the commit before it,
  // which a first or forced push, or a checkout too shallow to hold it,
  // does not have as an ancestor; a platform is run whole then.
  const before = counting.push && counting.base !== undefined &&
    await gitOutput(
      options.root,
      ["merge-base", "--is-ancestor", counting.base, "HEAD"],
      "",
    ).then(() => true, () => false);
  const count: Record<string, RunLanes> = {};
  for (
    const [platform, { fullRun }] of platformShares(
      suites,
      deps.repository.capabilities,
    )
  ) {
    // A push runs whole a platform run whole on every push, and plans any
    // other as a pull request would plan the change the push brought.
    const { base: _base, scale: _scale, ...whole } = counting;
    const planned: PlannedLane = !counting.push
      ? { ...counting, platform }
      : fullRun === "every-push" || !before
      ? { ...whole, platform, full: true }
      : { ...counting, platform, partial: true };
    const { laid, capped } = await platformPlan(
      planned,
      suites,
      fetched.manifest,
      deps.repository,
      dials,
    );
    const lanes = laid.lanes.length;
    if (capped) {
      const most = planned.full ? "FULL_LANES_MAX" : "LANES_MAX";
      const short = [
        ...(laid.overflowed > 0 ? ["a lane may run past its budget"] : []),
        ...(laid.discretionarySeconds < laid.discretionaryTargetSeconds
          ? [
            `its tests chosen by score get ` +
            `${duration(laid.discretionarySeconds)} of the ` +
            `${duration(laid.discretionaryTargetSeconds)} it asked for`,
          ]
          : []),
      ];
      console.error(
        `ci-lane: this run needs more than ${lanes} lanes on ${platform} ` +
          `and takes ${lanes}, the most ${most} allows` +
          (short.length === 0 ? "" : `, so ${short.join(", and ")}`),
      );
    }
    // Where the store gave no manifest, nothing was calibrated, and the
    // prologue is the figure the lanes' budget was derived from.
    describeLanes(
      platform,
      laid,
      fetched.manifest?.calibration.prologue ?? dials.LANE_PROLOGUE_SECONDS,
      dials,
    );
    // A plan holding nothing still packs a lane, which a workflow need not
    // start. Whoever packs the plan again from the count packs that lane.
    const idle = laid.gates.length === 0 &&
      laid.lanes.every((lane) => lane.selections.length === 0);
    count[platform] = {
      of: idle ? 0 : lanes,
      args: [
        ...(planned.base === undefined ? [] : ["--base", planned.base]),
        ...(planned.full
          ? ["--full"]
          : ["--scale", String(planned.scale ?? 1)]),
        ...(planned.partial ? ["--partial"] : []),
        ...(options.at === undefined ? [] : ["--at", options.at]),
      ],
    };
  }
  return count;
}

/**
 * What each lane of a run is projected to take, on the error stream and
 * in the job summary, since the count is the whole of what this answers
 * on the standard one. The lanes pack this same plan, so what a lane is
 * projected to take here is what it projects for itself.
 */
export function describeLanes(
  platform: string,
  laid: Plan,
  prologue: number,
  dials: Dials,
): void {
  const longest = Math.max(
    0,
    maxOf(laid.lanes.map((lane) => lane.projectedSeconds)),
  );
  say([
    `## The run's ${laid.lanes.length} lane(s) on ${platform}`,
    "",
    `Each is packed against ${duration(laid.budgetSeconds)} of work, and ` +
    `the job around it takes about ${duration(prologue)} more to set up ` +
    `and ship. The longest is projected to take ` +
    `${duration(longest + prologue)} in all. ` +
    (laid.discretionarySeconds > 0
      ? `Tests chosen by score take up to ` +
        `${duration(laid.discretionarySeconds)} of the work. `
      : "") +
    `A lane holding a test that failed every time may start up to ` +
    `${duration(dials.RERUN_BUDGET_SECONDS)} of reruns after that.`,
    "",
    "| Lane | Tests | Projected work | Projected job |",
    "| --- | --- | --- | --- |",
    ...laid.lanes.map((lane) =>
      `| ${lane.lane} | ${lane.selections.length} | ` +
      `${duration(lane.projectedSeconds)} | ` +
      `${duration(lane.projectedSeconds + prologue)} |`
    ),
  ], console.error);
}

/**
 * How many lanes a run takes, up to `lanesMaxOf()`, counted over the tree
 * priced with no suite measured, which is how its plan is first packed.
 */
function lanesNeeded(input: RunInput, read: Census): LaneCount {
  const { suites } = input;
  const seen = pricedForRun(read, suites, () => input.full);
  const packing = packingOf(input, seen, read.gates);
  if (seen.unmeasured === seen.manifest.entries.length) {
    // Nothing at all has a measured cost, so a cost model here would be
    // arithmetic over a figure this invented, and the answer would be
    // wrong by whatever that figure is wrong by. It errs in the
    // direction that breaks a run, too: too few lanes means every one of
    // them runs past the bound it is packed to finish inside, where too
    // many means some jobs finish early.
    //
    // So a lane per suite with anything to run goes in as a floor. It
    // needs no number nobody measured, and it keeps the count growing as
    // test surfaces are added.
    //
    // The packing is still asked what it would need, and the larger of
    // the two wins. Its answer is only as good as the stand-in costs
    // behind it, which is why it cannot be the whole of this — but those
    // costs are what the lanes will actually be packed against, so an
    // answer below what they imply is one the lanes cannot honor
    // whatever else is true. That matters most where a stand-in costs
    // more than the bare unmeasured figure: a suite whose measured units
    // have all been renamed away carries what the units it lost cost
    // onto every stand-in, and a count that assumed the bare figure
    // would be out by that whole multiple.
    // A suite of gates holds verdicts, which no lane runs.
    const running = suites.filter((suite) => {
      if (suite.judges !== undefined) return false;
      const unavailable = unavailableUnits(suite);
      return suite.units.some((unit) => !unavailable.has(unit));
    });
    const byCost = laneCount(packing);
    const most = lanesMaxOf(packing);
    const wanted = Math.max(1, running.length, byCost.lanes);
    console.error(
      `ci-lane: nothing in this tree has a measured cost, so the lane ` +
        `count is ${wanted} — ${running.length} suites with anything to ` +
        `run, and ${byCost.lanes} from packing the stand-ins — rather ` +
        `than a projection from costs nobody has measured`,
    );
    return {
      lanes: Math.min(wanted, most),
      capped: byCost.capped || wanted > most,
    };
  }
  return laneCount(packing);
}

/** Runs one lane, and says whether everything in it passed. */
export async function runLane(
  options: LaneOptions,
  deps: LaneDeps,
): Promise<boolean> {
  // Ahead of everything this lane reads, plans, opens or spawns, so that
  // no child of it inherits the token except through the capability.
  const githubToken = takeGithubToken();
  // Where the kernel says so, which signals the shell handed the lane
  // ignored or blocked, read before the lane's own listeners replace them.
  const signals = options.described && Deno.build.os === "linux"
    ? Deno.readTextFileSync("/proc/self/status")
      .match(/^Sig(?:Ign|Blk):\s*\S+/gm)?.join(" ").replaceAll("\t", "")
    : undefined;
  // Listening for both signals before the lane starts anything, its
  // planning's `git` included, leaves both at their defaults in everything
  // it starts. A dry run, which runs nothing, keeps what it was handed, so
  // that an interrupt ends it there and then.
  const stop = options.dryRun
    ? new LaneStop()
    : deps.stop?.() ?? new LaneStop();
  const dials = deriveDials(deps.repository.dials);
  const suites = await deps.repository.topology(options.root);
  const { seen, fetched, laid, coverage } = await lanePlan(
    options,
    suites,
    deps,
    dials,
  );
  const mine = laid.lanes.find((lane) => lane.lane === options.lane);
  if (mine === undefined) {
    // A lane outside the run it belongs to. Taking an empty share
    // instead would run nothing and exit zero, reporting a pass over
    // a set no lane ran, which is the one failure of this design
    // that would be silent.
    throw new RangeError(
      `lane ${options.lane} has no share of a plan for ` +
        `${laid.lanes.length} lanes`,
    );
  }
  const batches = batchesOf(suites, seen.manifest, mine.selections);
  const needs = new Set(batches.flatMap((batch) => batch.suite.needs));
  if (options.described) {
    // Enough to tell the plan this runs from the one described, should
    // the two ever differ, and what it was projected to take beside the
    // batches' own timings, and the signals the lane was handed ignored
    // or blocked.
    console.log(
      `ci-lane: running lane ${options.lane} of ${laid.lanes.length} as ` +
        `described: ` +
        `${batches.length} batch(es) of ` +
        `${batches.map((batch) => batch.suite.id).join(", ") || "nothing"}, ` +
        `projected at ${duration(mine.projectedSeconds)} of ` +
        `${duration(laid.budgetSeconds)}, ` +
        (fetched.absent === undefined
          ? `against ${fetched.objectName}`
          : `unselected: ${fetched.absent}`) +
        (signals === undefined ? "" : `; ${signals}`),
    );
  } else {
    // A mandatory identity is placed however much it costs, and this is
    // where a lane says it ran long.
    if (laid.overBudgetSeconds > 0) {
      console.log(
        `ci-lane: the mandatory set puts a lane ` +
          `${duration(laid.overBudgetSeconds)} past its ` +
          `${duration(laid.budgetSeconds)} budget`,
      );
    }
    describePlan(
      { ...options, of: laid.lanes.length },
      batches,
      [...needs].sort(),
      fetched,
      laid.unschedulable,
      laid.crowding,
      {
        manifest: seen.manifest,
        selections: mine.selections,
        projectedSeconds: mine.projectedSeconds,
      },
      laid.budgetSeconds,
      dials,
    );
    describeWithheld(
      laid.withheld,
      seen.mandatory,
      new Set(
        laid.lanes.flatMap((lane) =>
          lane.selections
            .filter((selection) => selection.reason === "coverage-gate")
            .map((selection) => testIdentityKey(selection.entry.test))
        ),
      ),
    );
  }
  if (options.dryRun) {
    // Every capability the share opens, those the asked-for ones are built
    // on included, so that a workflow runs a step preparing for one, such
    // as restoring a cache, only in a lane that will open it.
    setStepOutput(
      LANE_CAPABILITIES_OUTPUT,
      JSON.stringify(
        resolveCapabilities(needs, deps.repository.capabilities),
      ),
    );
    return true;
  }

  // Where the job keeps its own temporary files, where the lane runs in one.
  const temp = Deno.env.get("RUNNER_TEMP") || undefined;
  const workDir = await Deno.makeTempDir({
    prefix: "ci-lane-",
    // Under the job's own temporary directory where there is one, which
    // is where a workflow step can upload what a lane kept.
    ...(temp === undefined ? {} : { dir: temp }),
  });
  // A lane that passed with no failure excused leaves nothing behind. A
  // lane in a job that failed, or that excused a failure, keeps what its
  // capabilities wrote, because a server's log is what says why a suite
  // could not reach it or why a test failed, and a workflow step uploads
  // the directory from the job's temporary directory. Anywhere else
  // nothing would collect it, and one directory would accumulate per
  // failed run.
  // A removal that fails is reported rather than thrown, so that it never
  // replaces the error a failing lane is ending with.
  const leaveWorkDir = async (keep: boolean) => {
    if (!keep || temp === undefined) {
      await Deno.remove(workDir, { recursive: true }).catch((error) =>
        console.log(
          `ci-lane: could not remove ${workDir}: ${describeFailure(error)}`,
        )
      );
    }
  };
  const spool = (deps.spool ?? recordsDir)();
  // A lane running part of what the default branch's run would run whole
  // says so, so that no reader takes the run as one that ran everything.
  if (options.partial) {
    spoolRecords(spool, [measurementRecord(PARTIAL_MEASUREMENT_NAME, 0, true)]);
  }
  // The checkout as the lane found it, before anything it opens or runs
  // can write into it. A checkout the lane cannot read fails it, once the
  // lane is far enough along to say so.
  const checkout = (): Promise<CheckoutState | Error> =>
    (deps.checkout ?? readCheckout)(options.root).catch((error) =>
      error instanceof Error ? error : new Error(String(error))
    );
  const found = await checkout();
  // Where the work the packer projected starts: opening the capabilities
  // is part of it, and what came before is the prologue.
  const startedAt = performance.now();
  // The directory belongs to the lane from the moment it exists, and a
  // capability the registry has never heard of is one of the ways the lane
  // ends. One that fails to open costs only the batches needing it.
  let opened;
  try {
    opened = await openCapabilities(
      [...needs],
      {
        root: options.root,
        dryRun: false,
        workDir,
        ...(githubToken === undefined ? {} : { githubToken }),
        report: console.log,
      },
      deps.repository.capabilities,
      { partial: true },
    );
  } catch (error) {
    await leaveWorkDir(true);
    throw error;
  }
  spoolRecords(
    spool,
    opened.timings.map((timing) =>
      timingRecord(
        `${LANE_MEASUREMENT_PREFIX}setup ${timing.capability}`,
        timing.seconds,
        true,
      )
    ),
  );
  let ok = true;
  let threw = false;
  const conflicts: TestRecord[] = [];
  // Units a failure was seen in, as `suite\tunit` keys. A set holding one
  // of these measured its member through a failing test, so its number is
  // short by whatever that test would have reached.
  const failedUnits = new Set<string>();
  // What a failure here is allowed not to fail the run for. A pull
  // request holds these back rather than running them, unless a coverage
  // gate its plan chose runs their units, so on a pull request this is
  // only those.
  const nonGating = new Set(
    laid.nonGating.map((entry) => testIdentityKey(entry.test)),
  );
  // Identities a batch excused, and identities a batch failed that could
  // not excuse them. Only the first and not the second went without
  // failing the run.
  const excused = new Set<string>();
  const unexcused = new Set<string>();
  // The batches holding a test that failed every time, which the full run
  // runs again once every batch has run.
  const reruns: Rerun[] = [];
  let rerun: Reruns | undefined;
  // What the lane's closing summary says: every test its batches reported,
  // by identity, and what failed with no failing test to say why.
  const tests = new Map<string, TestResult>();
  const annotated = new Set<string>();
  const addReruns = rerunCommands(
    deps.repository.rerunCommand(options.root),
  );
  const commands: FailedCommand[] = [];
  const notes: string[] = [];
  // Repeats a unit did not need, which the lane names without failing for.
  const omitted: string[] = [];
  // The identities that failed and did not fail the run, once every batch
  // has run.
  let excusedFailures: string[] = [];
  // The batches the lane has not begun, and where it heard it was to stop.
  let notStarted = [...batches];
  let stoppedIn: string | undefined;
  /**
   * Fails the lane for `error`, saying why, without displacing anything the
   * lane is already ending with.
   */
  const failLane = (error: unknown) => {
    ok = false;
    notes.push(describeFailure(error));
    console.log(`ci-lane: ${describeFailure(error)}`);
  };
  try {
    for (const batch of batches) {
      // Two capabilities may export the same name and mean different
      // things by it, and the two server-execution arms can share a lane.
      const env = opened.envFor(batch.suite.needs);
      // A failure never stops the lane: one failing batch would otherwise
      // hide every batch and every repeat after it, and the point of a
      // lane is what it measured. Being told to stop does.
      if (stop.signal !== undefined) break;
      notStarted = notStarted.filter((waiting) => waiting !== batch);
      const refusals = opened.refusalsFor(batch.suite.needs);
      if (refusals.length > 0) {
        // A batch that has not run says so, rather than failing somewhere
        // unrelated for want of what it needs. Its units count as failed, so
        // that a set measuring one publishes nothing from what it did not run.
        ok = false;
        const reason = notRunReason(refusals);
        commands.push({ label: batch.suite.id, reason });
        for (const { unit } of batch.units) {
          failedUnits.add(`${batch.suite.id}\t${unit}`);
        }
        annotateNotRun(batch.suite.id, reason, annotated);
        continue;
      }
      const result = await runBatch(
        batch,
        options,
        workDir,
        spool,
        env,
        batchCoverage(options, batch.suite.id, coverage),
        stop,
      );
      // The pass the stop cut short, where it cut this batch short. Read
      // here, before anything else this loop awaits gives a signal the
      // chance to arrive after the batch had finished.
      const cutShort = stop.signal === undefined
        ? undefined
        : result.executions.length;
      if (cutShort !== undefined) {
        stoppedIn = `${batch.suite.id}, pass ${cutShort} of ` +
          `${batchRepeats(batch)}`;
      }
      for (const conflict of result.conflicts) conflicts.push(conflict);
      for (const { unit, skipped, why } of result.settled) {
        omitted.push(
          `${batch.suite.id} ${unit}: ${skipped} of ` +
            `${batch.runs.get(unit) ?? 1} runs not needed, because ` +
            why.join("; "),
        );
      }
      const { passed, accounting, excusing } = judgeBatch(
        batch,
        mine.selections,
        result,
        nonGating,
      );
      addLaneResults(
        tests,
        result.records,
        result.failures,
        new Set([
          ...accounting.gating,
          ...(excusing ? [] : accounting.excused),
        ]),
      );
      annotateLaneFailures(await addReruns(tests.values()), annotated);
      // What the stop left unrun says nothing about the tests, and the lane
      // says below where it was stopped. A unit missed in an earlier pass is
      // still reported, since that pass ran to its end. One that ran and
      // recorded nothing in the pass the stop cut short is not, because
      // nothing tells it from one the stop kept from running, and nor are the
      // commands of a batch the stop cut short that failed having recorded
      // no failing test, which are counted over the batch's passes together.
      for (const { name, passes } of accounting.silent) {
        if (passes.every((pass) => pass === cutShort)) continue;
        commands.push({
          label: `${batch.suite.id} ${name}`,
          reason: "ran no test",
        });
      }
      if (result.unexplained > 0 && cutShort === undefined) {
        commands.push({
          label: batch.suite.id,
          reason: `${result.unexplained} command(s) failed having recorded ` +
            "no failing test",
        });
      }
      if (!passed) ok = false;
      for (const unit of accounting.failedUnits) {
        failedUnits.add(`${batch.suite.id}\t${unit}`);
      }
      for (const key of accounting.excused) {
        (excusing ? excused : unexcused).add(key);
      }
      if (options.full) {
        const failing = unsettled(batch, result.records);
        if (failing.size > 0) reruns.push({ batch, env, failing });
      }
    }
    if (stop.signal !== undefined) {
      ok = false;
      notes.push(`Stopped by ${stop.signal} before finishing its plan.`);
      if (stoppedIn !== undefined) notes.push(`It was running ${stoppedIn}.`);
      if (notStarted.length > 0) {
        notes.push(
          "It did not start: " +
            notStarted.map(({ suite }) => suite.id).join(", ") + ".",
        );
      }
      console.log(
        `ci-lane: stopped by ${stop.signal} before finishing its plan; ` +
          `it passes the signal on to whatever test command is running ` +
          `and starts nothing more`,
      );
    }
    // Written once every batch has run, so that a batch that withdrew an
    // excusal is heard before any is recorded, and a report of this run
    // says what it did not fail for from what it did rather than from
    // what the manifest would have it do.
    excusedFailures = [...excused].filter((key) => !unexcused.has(key))
      .sort();
    spoolRecords(
      spool,
      excusedFailures.map((key) =>
        measurementRecord(excusedMeasurementName(key), 0, true)
      ),
    );
    // After every batch, so that a rerun never displaces the work the lane
    // was packed with, and after the lane's verdict is settled, so that
    // nothing a rerun records can change it.
    if (options.full) {
      const stoppedAlready = stop.signal !== undefined;
      rerun = await rerunFailures(
        reruns,
        seen.manifest,
        mine.selections,
        options,
        workDir,
        spool,
        dials,
        stop,
      );
      for (const conflict of rerun.conflicts) conflicts.push(conflict);
      if (!stoppedAlready && stop.signal !== undefined) {
        ok = false;
        notes.push(
          `Stopped by ${stop.signal} while rerunning failures, with every ` +
            "batch run.",
        );
      }
    }
  } catch (error) {
    // A lane whose loop threw has failed, whatever the batches it got
    // through said, and it is the one that most needs what the server
    // wrote. Recorded before the finally below reads it.
    ok = false;
    threw = true;
    throw error;
  } finally {
    // Closing a server waits for it to exit, so after this its log is
    // whole and nothing writes into the work directory.
    await opened.close().catch(failLane);
    // Only for a lane that failed -- a green run has nothing to explain,
    // and the logs are large.
    if (!ok) {
      await describeCapabilityLogs(opened.logs);
      await leaveWorkDir(true);
    }
    // A lane that threw or was told to stop converts nothing below, and
    // nothing runs between here and that decision.
    if (threw || stop.signal !== undefined) {
      await keepRunnerReports(options).catch(failLane);
    }
  }
  // A lane that has passed so far keeps its directory until its coverage
  // is converted, which can still fail it.
  const undecided = ok;
  // After every batch, and after the capabilities have closed, so that
  // nothing the lane started writes into the checkout once it has looked.
  // A lane told to stop ran only part of its plan, and says nothing.
  if (stop.signal === undefined) {
    const left = found instanceof Error ? found : await checkout();
    if (left instanceof Error || found instanceof Error) failLane(left);
    else {
      const changed = changedSince(found, left);
      if (changed.length > 0) {
        ok = false;
        // The note is clipped to one line of the summary, so the log holds
        // every file.
        console.log("ci-lane: the lane changed these tracked files:");
        for (const file of changed) console.log(`  ${file}`);
        notes.push(
          clipped(
            `The lane changed ${changed.length} tracked file(s), which a ` +
              `test run must not: ${changed.join(", ")}.`,
          ),
        );
      }
    }
  }
  describeConflicts(conflicts);
  if (rerun !== undefined) describeReruns(rerun, dials);
  // After the capabilities are closed, because a conversion is the lane's
  // own work and needs nothing a suite opened. A conversion that lost a
  // tracked file fails the lane: every line of that file reads as
  // uncovered downstream, so a gate scored from it would fail somebody
  // for a report that was never complete. A lane told to stop converts
  // nothing, keeping the reports a runner wrote above instead: the job ends
  // it seconds after asking, and a conversion takes minutes. A runner's
  // report the conversion refuses fails the lane, which still does
  // everything below.
  const converted = stop.signal === undefined
    ? await convertCoverage(options, deps.repository.coverage.sources.tracks)
      .catch((error) => {
        failLane(error);
        return undefined;
      })
    : undefined;
  if (converted?.ok === false) {
    ok = false;
    notes.push("Converting a coverage profile lost a tracked file.");
  }
  for (const why of converted?.refused ?? []) failLane(why);
  // A signal can arrive once every batch has run, while the capabilities
  // close or the conversion runs, and a lane told to stop has failed
  // whenever it was told. One that had failed already says why.
  if (stop.signal !== undefined && ok) {
    ok = false;
    notes.push(`Stopped by ${stop.signal} after every batch had run.`);
  }
  // A failure that did not fail the run is one a later run can only
  // explain from what the servers wrote, so its directory is kept too.
  const kept = !ok || excusedFailures.length > 0;
  if (undecided) await leaveWorkDir(kept);
  // What the job's upload step reads, which a lane that passed would
  // otherwise not reach.
  if (kept && temp !== undefined) setStepOutput("kept", "true");
  const marked = await markMeasuredFailures(options, suites, failedUnits);
  await writeIncomparable(options, opened.incomparable);
  // What the lane's work came to against what it was projected to come
  // to and the most it could come to inside the lane's bound, which is the
  // bound less the prologue the budget was derived with. Read last, so that
  // it holds everything the lane did after its prologue. The publisher
  // counts from these how many lanes ran past their bound, and how many of
  // those the packer had expected to. The packer charges nothing for
  // reruns, so their time is left out of the lane's work and recorded
  // apart.
  spoolRecords(spool, [
    timingRecord(
      laneMeasurementName("spent"),
      (performance.now() - startedAt) / 1000 - (rerun?.seconds ?? 0),
      ok,
    ),
    ...(rerun === undefined
      ? []
      : [timingRecord(RERUN_MEASUREMENT_NAME, rerun.seconds, ok)]),
    timingRecord(laneMeasurementName("projected"), mine.projectedSeconds, ok),
    timingRecord(
      laneMeasurementName("bound"),
      laid.boundSeconds - dials.LANE_PROLOGUE_SECONDS,
      ok,
    ),
  ]);
  describeCoverage(coverage, converted?.reports ?? [], marked);
  const summary: RunSummary = {
    tests: [...tests.values()],
    commands,
    notes,
    omitted,
    logs: "the output above" +
      (kept && temp !== undefined
        ? `, and ${workDir}, which the job uploads as its lane-kept artifact`
        : ""),
    seconds: (performance.now() - startedAt) / 1000,
  };
  reportLane(summary, Deno.env.get, annotated);
  return ok;
}

/**
 * Returns what gives each failing test among the tests it is handed the
 * command `rerun` says runs it again, where there is one, and returns
 * those failing tests. A rerun command is a hint, so a lookup that throws
 * costs only that test's hint, with a warning, and never the lane's
 * results.
 */
export function rerunCommands(
  rerun: (record: TestRecord) => Promise<string | undefined>,
): (tests: Iterable<TestResult>) => Promise<TestResult[]> {
  return async (tests) => {
    const failing = [...tests].filter(({ record }) =>
      record.outcome === "fail"
    );
    for (const test of failing) {
      try {
        const command = await rerun(test.record);
        if (command !== undefined) test.rerun = command;
      } catch (error) {
        console.warn(
          `could not look up the rerun command of ${
            clipped(testIdentityKey(test.record.test))
          }:`,
          error,
        );
      }
    }
    return failing;
  };
}

/**
 * Adds a batch's records to `tests`, by identity. A failure whose identity
 * is in `failing`, which is what the lane fails for, takes the place of
 * any other outcome of the same test, with the first message any of its
 * failing records carries. Any other failure was excused and does not
 * fail the lane, so it is left out.
 */
export function addLaneResults(
  tests: Map<string, TestResult>,
  records: readonly TestRecord[],
  failures: ReadonlyMap<TestRecord, string>,
  failing: ReadonlySet<string>,
): void {
  for (const record of records) {
    const key = testIdentityKey(record.test);
    const known = tests.get(key);
    if (record.outcome !== "fail") {
      if (known === undefined) tests.set(key, { record });
      continue;
    }
    if (!failing.has(key)) continue;
    const kept = known?.record.outcome === "fail" ? known : { record };
    const message = kept.message ?? failures.get(record);
    if (message !== undefined) kept.message = message;
    tests.set(key, kept);
  }
}

/** How many failing tests a lane raises an error annotation for. */
export const ANNOTATED_FAILURES = 10;

/**
 * Raises GitHub Actions annotations for failing identities not in `annotated`,
 * up to the lane's limit. The same set spans batches and the closing summary.
 */
export function annotateLaneFailures(
  tests: readonly TestResult[],
  annotated: Set<string>,
  env: (name: string) => string | undefined = Deno.env.get,
): void {
  if (env("GITHUB_ACTIONS") !== "true") return;
  for (const test of tests) {
    if (annotated.size >= ANNOTATED_FAILURES) break;
    if (test.record.outcome !== "fail") continue;
    const key = testIdentityKey(test.record.test);
    if (annotated.has(key)) continue;
    console.log(errorAnnotation(test));
    annotated.add(key);
  }
}

/** What a lane says of a batch it did not run for want of `refusals`. */
export function notRunReason(
  refusals: readonly { capability: string; why: string }[],
): string {
  return "did not run, because " + refusals
    .map(({ capability, why }) => `${capability} did not open: ${why}`)
    .join("; ");
}

/**
 * Raises a GitHub Actions annotation for a batch the lane did not run, which
 * has no failing test for `annotateLaneFailures()` to raise one for, within the
 * same limit on what `annotated` holds.
 */
export function annotateNotRun(
  suite: string,
  reason: string,
  annotated: Set<string>,
  env: (name: string) => string | undefined = Deno.env.get,
): void {
  if (env("GITHUB_ACTIONS") !== "true") return;
  if (annotated.size >= ANNOTATED_FAILURES) return;
  annotated.add(`not run: ${suite}`);
  console.log(
    `::error title=${annotationProperty(suite)}::${annotationData(reason)}`,
  );
}

/**
 * Ends a lane's output with its summary and adds the summary to the job's
 * step summary. Inside GitHub Actions it annotates failures the batches have
 * not already annotated, within the lane's limit.
 */
export function reportLane(
  summary: RunSummary,
  env: (name: string) => string | undefined = Deno.env.get,
  annotated: Set<string> = new Set(),
): void {
  printSummary(summary);
  appendSummary(
    [
      "```text",
      ...summaryLines(summary).map((line) => clipped(line)),
      "```",
      "",
    ]
      .join("\n"),
  );
  annotateLaneFailures(summary.tests, annotated, env);
}

/** `text` as the message of a workflow command. */
function annotationData(text: string): string {
  return text.replaceAll("%", "%25").replaceAll("\r", "%0D")
    .replaceAll("\n", "%0A");
}

/** `text` as the value of a workflow command's property. */
function annotationProperty(text: string): string {
  return annotationData(text).replaceAll(":", "%3A").replaceAll(",", "%2C");
}

/** The workflow command that raises an error annotation for a failing test. */
export function errorAnnotation(test: TestResult): string {
  const { file } = test.record;
  const properties = [
    ...(file === undefined
      ? []
      : [`file=${annotationProperty(clipped(file))}`]),
    `title=${annotationProperty(clipped(testTitle(test.record)))}`,
  ];
  const message = [
    ...(test.rerun === undefined ? [] : [`rerun: ${test.rerun}`]),
    ...errorExcerpt(test.message ?? "failed"),
  ].map((line) => clipped(line));
  return `::error ${properties.join(",")}::${
    annotationData(message.join("\n"))
  }`;
}

/**
 * Says which coverage gates the plan chose, and what this lane measured for
 * them. A gate the change reached and the plan did not choose is named
 * here too, so that a set nothing measured is visible rather than absent.
 */
export function describeCoverage(
  gate: CoverageGateSelection,
  reports: readonly string[],
  marked: readonly string[] = [],
): void {
  if (
    gate.reached.length === 0 && gate.sets.length === 0 &&
    reports.length === 0 && marked.length === 0
  ) {
    return;
  }
  const lines = ["## Coverage"];
  const chosen = new Set(gate.sets.map(measuredSetName));
  section(lines, "Measured sets whose gates the plan chose, run whole:", [
    ...chosen,
  ]);
  section(
    lines,
    "Measured sets the change reaches whose gates the plan did not " +
      "choose, which nothing measures:",
    gate.reached.map(measuredSetName).filter((name) => !chosen.has(name)),
  );
  // A report belonging to a set is named as the set, so one summary does
  // not spell one thing two ways. What is left is a directory a suite
  // wrote and no set is scored from, which only the full run's merge
  // reads.
  const named = new Map(
    [...gate.reached, ...gate.sets].map((
      ref,
    ) => [measuredSetDirectory(ref), measuredSetName(ref)]),
  );
  section(
    lines,
    "Reports this lane wrote:",
    reports.map((report) => named.get(report) ?? report),
  );
  section(
    lines,
    "Measured through a failing test, so no baseline is published:",
    marked,
  );
  say(lines);
}

/**
 * What `main()` runs a lane with: the repository, and whatever replaces
 * one of the live dependencies a job runs it with.
 */
export interface LaneMainDeps extends Omit<LaneDeps, "manifest"> {
  /**
   * The root of the working tree the lane runs over; `workingTreeRoot()`
   * where not given.
   */
  root?: string;

  /** Where the manifest comes from; the repository's own store by default. */
  manifest?: LaneDeps["manifest"];

  /**
   * Settles the seed every command the lane builds shuffles by;
   * `pinShuffleSeed()` by default.
   */
  pinSeed?: () => void;
}

/**
 * Runs the lane a command line asks for, the way a job runs it, and
 * answers with the status it would exit with: two for a command line this
 * cannot read, one for a lane that failed, zero otherwise.
 *
 * The shuffle seed is settled before any invocation is built, so that
 * every command this lane builds and every task it starts shuffles the
 * same way. Where `deps` does not say otherwise, the lane reads its
 * manifest from the repository's own store, and stops on the signals a job
 * stops a step with; a lane that only plans or counts leaves those signals
 * to end it as they would any process.
 */
export async function main(
  args: readonly string[],
  deps: LaneMainDeps,
): Promise<number> {
  (deps.pinSeed ?? pinShuffleSeed)();
  const { repository, root = workingTreeRoot() } = deps;
  const options = parseLaneArgs(args, root);
  if (options === undefined) {
    console.error(
      "usage: lane [--platform <name>] [--lane N] [--of M] " +
        "[--full | --scale <n> [--base <ref> --partial]] " +
        "[--dry-run | --described] [--base <ref>] [--at <iso>] " +
        "[--coverage-dir <dir>]\n" +
        "       lane --lane-count [--full | --push | --label <name>...] " +
        "[--scale <n>] [--base <ref>] [--at <iso>]",
    );
    return 2;
  }
  const lane: LaneDeps = {
    ...deps,
    manifest: deps.manifest ??
      (({ at }) => fetchManifest({ at, store: repository.store })),
    stop: deps.stop ?? stopOnSignals,
  };
  if (options.laneCount) {
    // A pull request's labels decide whether it is the full run and how
    // much it spends on tests chosen by score. One this cannot read stops
    // the run here, before any lane starts, and says why. The repository's
    // own labels are checked whether or not the run was given any.
    const read = requestedRun(options.labels ?? [], repository.ownLabels);
    const requested = options.labels === undefined
      ? { ok: true as const, full: options.full, scale: options.scale ?? 1 }
      : read;
    if (!requested.ok) {
      console.error(`::error::${requested.problem}`);
      return 1;
    }
    const run = await runLanes({
      ...options,
      full: requested.full,
      scale: requested.scale,
    }, lane);
    console.log(JSON.stringify(run));
    return 0;
  }
  return await runLane(options, lane) ? 0 : 1;
}

/**
 * A stop that receives SIGINT and SIGTERM: what a job stops a step with,
 * and what an interrupt at a terminal sends. `listen` is where it asks to
 * hear each signal.
 */
export function stopOnSignals(
  listen: (signal: Deno.Signal, handler: () => void) => void =
    Deno.addSignalListener,
): LaneStop {
  const stop = new LaneStop();
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    listen(signal, () => stop.receive(signal));
  }
  return stop;
}
