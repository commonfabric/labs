/**
 * What the continuous-integration machinery needs to know about the
 * repository it serves, as one value. Every entry point is handed a whole
 * `Repository`, or the record tools its `RecordsRepository` part, and reads
 * nothing about a particular repository any other way. This module holds
 * only types, so a light script that imports it loads nothing.
 */

import type {
  TestIdentity,
  TestRecord,
} from "@commonfabric/test-support/records";
import type { Capability } from "./ci-capabilities.ts";
import type { RecordsRepository } from "./record-store.ts";
import type {
  ChosenDials,
  CoverageExclusion,
} from "./test-selection/policy.ts";
import type { Suite } from "./test-topology/suite.ts";

/**
 * One body of source a measured set may be declared over. It counts the
 * lines of the files whose longest listed path, among every member's
 * `sources`, is one of its own.
 */
export interface CoverageMember {
  /** What a measured set calls it, such as `base/text`. */
  name: string;

  /**
   * The identity scope its gate records under, which is the scope of the
   * tests that measure it. Several members may share one scope; a
   * measured set lies within one.
   */
  scope: string;

  /**
   * The files and directories holding its source, repository-relative, `.`
   * naming the whole tree. A file belongs to the member listing the longest
   * path holding it, the file itself or a directory above it. No two
   * members list one path, and a listed file is one the coverage sources
   * count.
   */
  sources: readonly string[];
}

/**
 * Which files the coverage figures count, and how their lines are charged.
 * A counted file is one under `roots` that `tracks()` accepts; the lines
 * of it that count are those `trackedSourceLineNumbers()` in
 * `./coverage-metrics` names. Every path a member takes is
 * repository-relative and slash-separated, but for the absolute one
 * `owes()` takes.
 */
export interface CoverageSources {
  /** The directories every counted file lies under. */
  roots: readonly string[];

  /**
   * Names of directories the walk of `roots` does not enter, wherever they
   * lie, such as `node_modules`. `tracks()` accepts no file below one, so
   * skipping them changes nothing counted and spares the walk the trees
   * that builds and dependency installs write.
   */
  skippedDirectories: ReadonlySet<string>;

  /** Whether the figures count the file at `path`. */
  tracks(path: string): boolean;

  /**
   * The source group whose figure a change to `path` moves, or undefined
   * for a path no group counts. `path` need not be counted itself: a
   * change to a test moves the figure of the group the test measures.
   * Never `workspace`, the group of the repository-wide figure: reading a
   * counted file whose group is that name throws.
   */
  group(path: string): string | undefined;

  /**
   * Whether `testName`, the `TN:` name of an LCOV record, is one a producer
   * that instruments code of its own writes. Deno's records carry no name,
   * so reading a record named otherwise throws rather than guessing which
   * lines it means.
   */
  instrumented(testName: string): boolean;

  /**
   * Whether a counted file that a report holds no record of owes its
   * lines: false where its producer leaves it out of every report, or it
   * holds no code a test could run. `path` is absolute.
   */
  owes(content: string, path: string): boolean;
}

/** What the coverage gate and its reports know about the repository. */
export interface CoverageScope {
  /** The members of the working tree at `root`, sorted by name. */
  members(root: string): Promise<CoverageMember[]>;

  /** Members that carry no measured set, each with why. */
  excluded: ReadonlyMap<string, CoverageExclusion>;

  /** Which files the figures count, and which of their lines. */
  sources: CoverageSources;
}

/**
 * One identity a continuous-integration step records outside every suite,
 * and the repository-relative file defining that step.
 */
export interface HandRecorded {
  test: TestIdentity;
  where: string;
}

/** What the continuous-integration machinery knows about one repository. */
export interface Repository extends RecordsRepository {
  /** The workflow running the lanes, by file name under `.github/workflows`. */
  workflow: string;

  /**
   * The branch whose head the full run tests and whose runs are the
   * baselines, such as `main`. A record's run is of it when the record's
   * context names it (`isMainRun()` in `@commonfabric/test-support/records`).
   */
  defaultBranch: string;

  /** The dials it chooses, which entry points complete with `deriveDials()`. */
  dials: ChosenDials;

  /**
   * Labels beginning `ci:` that it gives a meaning of its own, exactly as
   * spelled, which the check of a pull request's run-size labels passes
   * over. None may be a run-size label.
   */
  ownLabels: readonly string[];

  /** Every suite the working tree at `root` holds. */
  topology(root: string): Promise<Suite[]>;

  /** Every capability a suite may name, by name. */
  capabilities: ReadonlyMap<string, Capability>;

  coverage: CoverageScope;

  /**
   * Every path in the working tree at `root` that looks like a test
   * surface, which the drift guard expects some suite to claim.
   */
  candidateSurfaces(root: string): Promise<string[]>;

  /**
   * Paths `candidateSurfaces()` returns that are not tests, each with why.
   * An entry ending in `/` covers everything under it.
   */
  notTestSurfaces: ReadonlyArray<{ path: string; reason: string }>;

  /**
   * Every identity a step of the working tree at `root` records outside the
   * lanes, on each of which the drift guard fails, since a lane never runs
   * or selects it.
   */
  recordedByHand(root: string): Promise<HandRecorded[]>;

  /**
   * What gives a record of a test run in the working tree at `root` the
   * command a developer runs it again with, where its kind of test has
   * one. Called once per run.
   */
  rerunCommand(
    root: string,
  ): (record: TestRecord) => Promise<string | undefined>;
}
