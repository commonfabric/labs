/**
 * This repository, as the continuous-integration machinery sees it: the one
 * `Repository` value `tasks/ci.ts` hands the lane runner, the planner and
 * publisher, the coverage gate and report, and the drift guard. Everything
 * here is particular to this repository; the machinery reads none of it any
 * other way.
 */

import * as path from "@std/path";
import type { TestRecord } from "@commonfabric/test-support/records";
import { isCoverageIgnoredFile } from "@commonfabric/ci/coverage-metrics";
import type { HandRecorded, Repository } from "@commonfabric/ci/repository";
import {
  budgetInside,
  type ChosenDials,
} from "@commonfabric/ci/selection/policy";
import { CAPABILITIES } from "./ci-capabilities.ts";
import {
  commandWords,
  withoutComments,
  withoutContinuations,
} from "./ci-workflow.ts";
import {
  COVERAGE_ROOTS,
  coverageGroup,
  EXCLUDED_DIRECTORIES,
  isPatternCoverageTestName,
  isTrackedSourcePath,
} from "./coverage-paths.ts";
import { hasExecutableCode } from "./executable-source.ts";
import { ALL_PACKAGES, integrationRerun } from "./integration.ts";
import { repositoryFiles } from "./repository-files.ts";
import { CI_WORKFLOW, LABS_RECORDS } from "./test-records-config.ts";
import { allCoverageMembers, loadTopology } from "./test-topology.ts";
import { DENO_TEST_FILE } from "./test-topology/deno-task.ts";
import {
  EXCLUDED_FROM_COVERAGE_GATE,
  FROZEN_CELL_PACKAGES,
} from "./test-topology/unit.ts";
import {
  getPackageName,
  readWorkspaceMembers,
  unitRerun,
} from "./workspace-tests.ts";

/**
 * A pull request's lane, as this repository sets it: five minutes, which is
 * about as long as anybody waits for a first answer.
 */
const defaultLane = {
  LANE_BOUND_SECONDS: 300,
  LANE_PROLOGUE_SECONDS: 40,
  LANE_SAFETY_SECONDS: 30,
};

/**
 * This repository's dials. `base/ci/src/test-selection/policy.ts` says what
 * each one does and which way to move it; the comments here say why this
 * repository chose the values it did.
 */
export const LABS_DIALS: ChosenDials = {
  ...defaultLane,
  // Thirty minutes, chosen for how many jobs the full run takes.
  FULL_LANE_BOUND_SECONDS: 1800,
  // Seven and a half lanes' budget, so that it moves with
  // `LANE_BUDGET_SECONDS`. A change with nothing mandatory takes eight
  // lanes. Eight lanes hold half a lane's budget more than this, so a
  // ninth opens only once mandatory work is charged more than that.
  DISCRETIONARY_SECONDS: 7.5 *
    budgetInside(defaultLane.LANE_BOUND_SECONDS, defaultLane),
  // Half the sixty runners GitHub gives the organization at once, so that
  // one run leaves room for the lanes of whatever runs beside it.
  // `tasks/ci-workflow.test.ts` holds this, and the first wave of a run,
  // to the same half.
  LANES_MAX: 30,
  // GitHub's job-matrix limit.
  FULL_LANES_MAX: 256,
  // Charged only where a suite has no measured unit at all, since one with
  // any charges an unmeasured unit what its measured units take. Near the 27
  // seconds a file of the native suite took when nothing had measured it.
  UNMEASURED_COST_SECONDS: 30,
  VALUE_FLOOR: 0.05,
  WEIGHT_PROVEN: 0.55,
  WEIGHT_BREADTH: 0.25,
  WEIGHT_CHURN: 0.15,
  PROVEN_SATURATION: 2,
  FRESHNESS_HALF_LIFE_DAYS: 120,
  FRESHNESS_FLOOR: 0.3,
  NEW_REAL_TEST_FAILURE_WEIGHT_LOCAL: 2.0,
  NEW_REAL_TEST_FAILURE_WEIGHT_PR: 1.0,
  NEW_REAL_TEST_FAILURE_WEIGHT_MAIN: 1.5,
  BREADTH_SATURATION: 2,
  ENVIRONMENTAL_MIN_SOURCES: 5,
  MASS_FAILURE_MIN_IDENTITIES: 50,
  CHURN_HALF_LIFE_DAYS: 14,
  // Past four half-lives of `CHURN_HALF_LIFE_DAYS`, so what it leaves out
  // weighs under one part in sixteen.
  CHURN_WINDOW_DAYS: 60,
  FLAKE_HALF_LIFE_RUNS: 200,
  FLAKE_WINDOW_DAYS: 60,
  COST_WINDOW_DAYS: 7,
  FILL_VALUE_SHARE: 0.60,
  FILL_DENSITY_SHARE: 0.25,
  FILL_EXPLORATION_SHARE: 0.15,
  MIN_CORRECTION_SAMPLES: 3,
  // A suite whose fixed charge passes the lane's bound moves the count of
  // identities too long for any lane by hundreds or thousands, where tests
  // growing slow one at a time move it by a dozen at the most. [Knowing
  // when the cost model is
  // wrong](../docs/history/plans/pull-request-test-selection.md#knowing-when-the-cost-model-is-wrong)
  // has the manifests this was read from.
  HEALTH_TOO_LONG_FACTOR: 2,
  HEALTH_TOO_LONG_JUMP: 20,
  // About one pull-request lane in ten packed near its budget spends past
  // the safety margin while the cost model holds.
  HEALTH_OVERRUN_SHARE: 0.15,
  HEALTH_MIN_LANES: 20,
  // The ninetieth percentile is below two for every suite that ten
  // batches have measured.
  HEALTH_DRIFT_FACTOR: 2,
  HEALTH_MIN_BATCHES: 10,
  FLAKE_EXCLUSION_RATE: 0.005,
  FLAKE_MIN_EXECUTIONS: 2,
  FLAKE_ANCHOR_RATE: 0.01,
  FLAKE_ANCHOR_EXECUTIONS: 5,
  MAX_EXECUTIONS: 10,
  RERUN_EXECUTIONS: 3,
  RERUN_BUDGET_SECONDS: 300,
  COVERAGE_COMMENT_LINES: 25,
  LOCAL_COVERAGE_MAX_SECONDS: 30,
  LOCAL_COVERAGE_BASELINE_DAYS: 7,
  NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS: 2,
  // Every identity runs at nearly every commit: over 21 days of the store
  // that is 63.8 million identity-and-commit pairs, past what a `Map` can
  // hold at all. Keeping only the identities the failure witness names
  // brings 21 days to 4.2 million, and two days to 40 thousand.
  SAME_COMMIT_REACH_DAYS: 2,
  // One measured day of the store holds 2.6 million identity-and-commit
  // pairs, of which 23 carry a failure and 13 carry both a pass and a
  // failure. Remembering all of them costs 442MB for one day, which is
  // more than a string can hold.
  FLAKE_COMMIT_REACH: 8,
  COMMIT_REACH_DAYS: 30,
  RENAME_SIMILARITY: 0.7,
  RENAME_MARGIN: 0.1,
  RENAME_SUGGESTIONS: 5,
  NAMED_UNSCHEDULABLE: 10,
};

/**
 * Every file in the repository that looks like a test surface. A test beside
 * a module no workspace member owns, such as a hook script under `.claude/`,
 * counts as much as one inside a package. The rule for a Deno test is the
 * one the topology enumerates a member's tests by, so a file one of them
 * treats as a test cannot be a file the other passes over.
 */
export async function candidateSurfaces(root: string): Promise<string[]> {
  return (await repositoryFiles(root)).filter((file) =>
    DENO_TEST_FILE.test(file) ||
    (file.endsWith(".sh") && path.dirname(file).endsWith("/integration"))
  );
}

/**
 * Test-shaped files outside the lanes. The drift guard rejects an entry
 * that matches no candidate or covers a test a suite claims.
 */
const NOT_A_TEST_SURFACE: ReadonlyArray<{ path: string; reason: string }> = [
  ...Array.from(FROZEN_CELL_PACKAGES, (member) => ({
    path: `${member}/`,
    reason: "tests of frozen workspace members kept for porting",
  })),
  {
    path: "patterns-legacy/",
    reason:
      "read-only Cell pattern porting reference kept outside the workspace",
  },
  {
    path: "runtime/core/cf/tests/fixtures/",
    reason: "pattern test modules run by the native CLI tests",
  },
  {
    path: "runtime/core/compiler/tests/fixtures/",
    reason: "authored modules compiled by the native compiler tests",
  },
  {
    path: "runtime/deno-web-test/test/broken-config-project/pass.test.ts",
    reason: "a project the harness runs to prove it reports a bad config",
  },
  {
    path: "runtime/deno-web-test/test/bundle-project/bundled.test.ts",
    reason: "a project the harness runs to prove it bundles before serving",
  },
  {
    path: "runtime/deno-web-test/test/commands-project/press.test.ts",
    reason: "a project the harness runs to prove a test can press trusted keys",
  },
  {
    path: "runtime/deno-web-test/test/focus-project/",
    reason: "a project the harness runs to prove its page keeps focus for " +
      "every file of a run",
  },
  {
    path: "runtime/deno-web-test/test/late-registration-project/late.test.ts",
    reason: "a project the harness runs to prove a run with a test it never " +
      "ran claims nothing",
  },
  {
    path: "runtime/deno-web-test/test/load-error-project/",
    reason: "a project the harness runs to prove a run with a file that " +
      "failed to load claims nothing",
  },
  {
    path: "runtime/deno-web-test/test/project-with-config/ed25519.test.ts",
    reason: "a project the harness runs to prove it reads a project config",
  },
  {
    path: "runtime/deno-web-test/test/success-project/add.test.ts",
    reason: "a project the harness runs to prove a passing run reports green",
  },
  {
    path: "runtime/deno-web-test/test/timeout-project/hang.test.ts",
    reason: "a project the harness runs to prove it reports a wedged test",
  },
];

/**
 * A command that runs a test a lane ran again on a developer's machine,
 * where its kind of test has one. `members` maps the scope of a unit test
 * to the directory of the workspace member it belongs to.
 */
export function laneRerun(
  record: TestRecord,
  members: ReadonlyMap<string, string>,
): string | undefined {
  const { k, s, n, v } = record.test;
  const member = members.get(s);
  if (k === "unit" && member !== undefined) return unitRerun(member, n);
  if (k === "pattern") return integrationRerun("pattern-tests", n);
  if (k === "integration" && ALL_PACKAGES.includes(s)) {
    return integrationRerun(s, record.file, v);
  }
  return undefined;
}

/**
 * What gives a record the command `laneRerun()` says runs it again. The
 * workspace's members are read from the tree at `root` the first time a
 * unit test needs one, and a failure to read them costs only the unit
 * tests' commands.
 */
function rerunCommand(
  root: string,
): (record: TestRecord) => Promise<string | undefined> {
  let members: Map<string, string> | undefined;
  return async (record) => {
    if (members === undefined && record.test.k === "unit") {
      try {
        members = new Map(
          (await readWorkspaceMembers(path.join(root, "deno.jsonc"))).map(
            (member) => [getPackageName(member), member],
          ),
        );
      } catch (error) {
        members = new Map();
        console.warn("could not look up unit-test rerun commands:", error);
      }
    }
    return laneRerun(record, members ?? new Map());
  };
}

/** The words that introduce a recording step, in the order they read. */
const RUN_RECORDED = ["deno", "task", "run-recorded"];

/**
 * The identities the words of one file record. `deno task run-recorded`
 * is followed by the three parts of an identity, so the three words
 * after it are the identity. A step whose parts are quoted, or whose
 * identity holds a workflow expression the run resolves, gives an
 * identity no suite claims, and the check that reads it fails.
 */
function recordedIdentities(text: string, where: string): HandRecorded[] {
  const words = commandWords(withoutContinuations(withoutComments(text)));
  const found: HandRecorded[] = [];
  for (let at = 0; at + RUN_RECORDED.length <= words.length; at++) {
    if (RUN_RECORDED.some((word, index) => words[at + index] !== word)) {
      continue;
    }
    const [k, s, n] = words.slice(at + RUN_RECORDED.length).slice(0, 3);
    if (k === undefined || s === undefined || n === undefined) {
      throw new Error(`${where} ends in the middle of a recording step`);
    }
    found.push({ test: { k, s, n }, where });
  }
  return found;
}

/**
 * Every identity a step under `.github` records by hand: one that wraps a
 * command in `deno task run-recorded`, whose three words after it are the
 * identity every record the command writes carries.
 */
export async function workflowRecords(root: string): Promise<HandRecorded[]> {
  const found: HandRecorded[] = [];
  for (const at of await repositoryFiles(root)) {
    if (!/^\.github\/.*\.ya?ml$/.test(at)) continue;
    const text = await Deno.readTextFile(path.join(root, at));
    for (const identity of recordedIdentities(text, at)) found.push(identity);
  }
  return found;
}

/** This repository. */
export const LABS = {
  ...LABS_RECORDS,
  workflow: CI_WORKFLOW,
  defaultBranch: "main",
  dials: LABS_DIALS,
  ownLabels: [],
  topology: loadTopology,
  capabilities: CAPABILITIES,
  coverage: {
    members: allCoverageMembers,
    excluded: EXCLUDED_FROM_COVERAGE_GATE,
    // A file with no record in a report owes nothing where it opts out of
    // Deno's coverage, which leaves it out of every report, or where it
    // compiles to no executable code; the compile happens only for files a
    // report leaves out. A Rust file with a function that no measured binary
    // compiled owes every line, since its tests did not reach it.
    sources: {
      roots: COVERAGE_ROOTS,
      skippedDirectories: EXCLUDED_DIRECTORIES,
      tracks: isTrackedSourcePath,
      group: coverageGroup,
      instrumented: isPatternCoverageTestName,
      owes: (content, absolutePath) =>
        !isCoverageIgnoredFile(content) &&
        hasExecutableCode(content, absolutePath),
    },
  },
  candidateSurfaces,
  notTestSurfaces: NOT_A_TEST_SURFACE,
  recordedByHand: workflowRecords,
  rerunCommand,
} satisfies Repository;
