/**
 * Fixtures the continuous-integration machinery's own tests are written
 * against. The shapes come from the shared format's own fixtures; what is
 * added here is the dials, which are a repository's policy rather than
 * part of the format, and a repository that describes no real one.
 */

import {
  type AliasResolver,
  parseReportGroups,
  sampleEntry as bareEntry,
  sampleManifest as bareManifest,
  type StoredReport,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { type Capability, platform } from "../ci-capabilities.ts";
import { commonfabricStore } from "../record-store.ts";
import type { Repository } from "../repository.ts";
import { type AggregateState, Fold, type FoldResult } from "./build.ts";
import {
  laneObservations,
  laneObservationsOf,
  type Observations,
} from "./calibrate.ts";
import { dialSnapshot, type Manifest } from "./manifest.ts";
import { deriveDials, type Dials } from "./policy.ts";

export { freeCalibration } from "@commonfabric/test-support/records";
export const sampleEntry = bareEntry;

/** A pull request's lane, as the tests set it. */
const testLane = {
  LANE_BOUND_SECONDS: 200,
  LANE_PROLOGUE_SECONDS: 25,
  LANE_SAFETY_SECONDS: 15,
};

/**
 * The dials the selection tooling's own tests are written against. No
 * repository runs with them, and they are chosen unlike any repository's,
 * so that code building some repository's value in, rather than reading
 * the dials it is given, fails its tests. A test that needs another value
 * spreads these and passes the result back through `deriveDials()`.
 */
export const TEST_DIALS: Dials = deriveDials({
  ...testLane,
  FULL_LANE_BOUND_SECONDS: 1500,
  DISCRETIONARY_SECONDS: 1000,
  LANES_MAX: 24,
  FULL_LANES_MAX: 200,
  UNMEASURED_COST_SECONDS: 2,
  VALUE_FLOOR: 0.1,
  WEIGHT_PROVEN: 0.5,
  WEIGHT_BREADTH: 0.2,
  WEIGHT_CHURN: 0.2,
  PROVEN_SATURATION: 3,
  FRESHNESS_HALF_LIFE_DAYS: 90,
  FRESHNESS_FLOOR: 0.25,
  NEW_REAL_TEST_FAILURE_WEIGHT_LOCAL: 2.5,
  NEW_REAL_TEST_FAILURE_WEIGHT_PR: 1.25,
  NEW_REAL_TEST_FAILURE_WEIGHT_MAIN: 1.75,
  BREADTH_SATURATION: 3,
  ENVIRONMENTAL_MIN_SOURCES: 4,
  MASS_FAILURE_MIN_IDENTITIES: 40,
  CHURN_HALF_LIFE_DAYS: 10,
  CHURN_WINDOW_DAYS: 45,
  FLAKE_HALF_LIFE_RUNS: 150,
  FLAKE_WINDOW_DAYS: 50,
  COST_WINDOW_DAYS: 5,
  FILL_VALUE_SHARE: 0.5,
  FILL_DENSITY_SHARE: 0.3,
  FILL_EXPLORATION_SHARE: 0.2,
  MIN_CORRECTION_SAMPLES: 4,
  HEALTH_TOO_LONG_FACTOR: 3,
  HEALTH_TOO_LONG_JUMP: 15,
  HEALTH_OVERRUN_SHARE: 0.2,
  HEALTH_MIN_LANES: 16,
  HEALTH_DRIFT_FACTOR: 2.5,
  HEALTH_MIN_BATCHES: 12,
  FLAKE_EXCLUSION_RATE: 0.004,
  FLAKE_MIN_EXECUTIONS: 3,
  FLAKE_ANCHOR_RATE: 0.02,
  FLAKE_ANCHOR_EXECUTIONS: 6,
  MAX_EXECUTIONS: 9,
  RERUN_EXECUTIONS: 4,
  RERUN_BUDGET_SECONDS: 240,
  COVERAGE_COMMENT_LINES: 20,
  LOCAL_COVERAGE_MAX_SECONDS: 45,
  LOCAL_COVERAGE_BASELINE_DAYS: 5,
  NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS: 3,
  SAME_COMMIT_REACH_DAYS: 3,
  FLAKE_COMMIT_REACH: 6,
  COMMIT_REACH_DAYS: 21,
  RENAME_SIMILARITY: 0.72,
  RENAME_MARGIN: 0.15,
  RENAME_SUGGESTIONS: 4,
  NAMED_UNSCHEDULABLE: 8,
});

/** The platform the tests' suites run on, whole on every push. */
export const TEST_PLATFORM: Capability = platform(
  "hearth",
  "the bakery's runners",
  "every-push",
);

/**
 * A repository named `commonfabric/bakery`, with the tests' dials, whose
 * tree holds no suite, member, or test surface, and whose capabilities are
 * `TEST_PLATFORM` alone, as `overrides` does not say otherwise. A test
 * spreads it and replaces what its case is about.
 */
export function testRepository(
  overrides: Partial<Repository> = {},
): Repository {
  const name = overrides.name ?? "commonfabric/bakery";
  return {
    name,
    store: commonfabricStore(name),
    workflow: "bakery.yml",
    defaultBranch: "main",
    dials: TEST_DIALS,
    ownLabels: [],
    aliases: "bakery-aliases",
    topology: () => Promise.resolve([]),
    capabilities: new Map([[TEST_PLATFORM.id, TEST_PLATFORM]]),
    coverage: {
      members: () => Promise.resolve([]),
      excluded: new Map(),
      sources: {
        roots: [],
        skippedDirectories: new Set(),
        tracks: () => false,
        group: () => undefined,
        instrumented: () => false,
        owes: () => false,
      },
    },
    candidateSurfaces: () => Promise.resolve([]),
    notTestSurfaces: [],
    recordedByHand: () => Promise.resolve([]),
    rerunCommand: () => () => Promise.resolve(undefined),
    ...overrides,
  };
}

/**
 * A small, valid manifest, carrying the tests' dials and the test
 * repository's empty coverage exclusion list.
 */
export function sampleManifest(fields: Partial<Manifest> = {}): Manifest {
  return bareManifest({
    dials: dialSnapshot(TEST_DIALS, new Map()),
    ...fields,
  });
}

/**
 * A new repository in a temporary directory, made under `parent` where one
 * is given, whose one commit was made at `committed`, for a case about which
 * manifest a commit resolves. The caller removes the directory. Throws where
 * git refuses a step, having removed the directory, since a repository with
 * no commit would read as one whose date cannot be read.
 */
export async function repositoryCommittedAt(
  committed: string,
  parent?: string,
): Promise<string> {
  const root = await Deno.makeTempDir({
    prefix: "committed-at-",
    ...(parent === undefined ? {} : { dir: parent }),
  });
  const git = async (...args: string[]) => {
    const result = await new Deno.Command("git", {
      args,
      cwd: root,
      env: {
        GIT_AUTHOR_DATE: committed,
        GIT_COMMITTER_DATE: committed,
        GIT_AUTHOR_NAME: "A",
        GIT_AUTHOR_EMAIL: "a@example.com",
        GIT_COMMITTER_NAME: "A",
        GIT_COMMITTER_EMAIL: "a@example.com",
      },
      stdout: "null",
      stderr: "piped",
    }).output();
    if (!result.success) {
      throw new Error(
        `git ${args.join(" ")} failed: ` +
          new TextDecoder().decode(result.stderr).trim(),
      );
    }
  };
  try {
    await git("init", "-q");
    await Deno.writeTextFile(`${root}/a.txt`, "a");
    await git("add", "a.txt");
    await git("-c", "commit.gpgsign=false", "commit", "-q", "-m", "one");
  } catch (error) {
    await Deno.remove(root, { recursive: true });
    throw error;
  }
  return root;
}

/** Folds a whole set of reports at once, as one batch. */
export async function foldReports(
  aggregate: AggregateState,
  reports: readonly StoredReport[],
  resolver: AliasResolver,
  today: string,
  dials: Dials,
  defaultBranch: string,
): Promise<FoldResult> {
  const fold = new Fold(aggregate, resolver, today, dials, defaultBranch);
  await fold.addUnordered(ReadableStream.from(reports));
  return fold.finish();
}

/** Parses object text the way the store's reader does. */
export function reportFromText(
  objectName: string,
  text: string,
): StoredReport {
  const reports = parseReportGroups(text);
  return {
    objectName,
    context: reports[0]?.context,
    records: reports.flatMap((report) => report.records),
    reports,
  };
}

/** What the lanes of several runs measured about themselves. */
export function observationsOf(
  runs: Iterable<{ run: string; records: Iterable<TestRecord> }>,
): Observations {
  return laneObservations(
    [...runs].flatMap(({ run, records }) =>
      laneObservationsOf(run, records, "2026-01-01")
    ),
  );
}
