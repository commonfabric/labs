/**
 * What the full run publishes about coverage.
 *
 * Two quantities come out of the same reports the lanes wrote. The
 * repository-wide uncovered-line count is the merge of every report,
 * scored over every tracked source file, and it is a trend: the dashboard
 * shows it and nothing gates on it. Each measured set's count is one
 * suite's units over one workspace member's lines, and it is the baseline
 * the coverage gate compares a pull request against.
 *
 * Both go into the record store as measurements in the run's spool, which
 * the job's shipping step gathers and the relay stores under the job's
 * context. That context names the commit and the run, so the measurements
 * carry neither. `docs/development/COVERAGE.md` says who reads them.
 *
 * Nothing here fails a run. A rise in the repository-wide figure reaches
 * the change that caused it through the run report on its pull request,
 * and a rise in a measured set reaches it through the gate before it
 * lands.
 *
 * Its command line is `[--reports <dir>]`, the directory the lanes'
 * coverage artifacts were downloaded to.
 */

import * as path from "@std/path";
import { walk } from "@std/fs/walk";
import {
  type CoverageFigures,
  coverageRecords,
  type Environment,
} from "@commonfabric/test-support/records";
import { WORKSPACE_GROUP } from "./ci-check-lib.ts";
import {
  collectGroupDebt,
  collectMeasuredSetDebt,
  lcovKey,
} from "./coverage-metrics.ts";
import { addLcovReport, type LcovFileCoverage } from "./lcov.ts";
import { collectSetReports, recordInSpool } from "./coverage-gate.ts";
import { appendSummary } from "./step-summary.ts";
import type { CoverageSources, Repository } from "./repository.ts";
import { workingTreeRoot } from "./working-tree.ts";
import {
  measuredSetDirectory,
  measuredSetName,
  measuredSets,
} from "./test-topology/coverage-gates.ts";
import { COVERAGE_INCOMPARABLE_FILE } from "./ci-lane.ts";

/** What the command line asked for. */
export interface ReportOptions {
  /** Where the lanes' coverage reports were downloaded to. */
  reports: string;

  /** The tree the reports are scored against. */
  root: string;
}

/**
 * Reads the command line, or returns undefined for one this cannot act
 * on.
 */
export function parseReportArgs(
  args: readonly string[],
  root: string,
): ReportOptions | undefined {
  let reports = "coverage-artifacts";
  for (let index = 0; index < args.length; index += 2) {
    const value = args[index + 1];
    if (args[index] !== "--reports" || value === undefined) return undefined;
    reports = value;
  }
  return { reports, root };
}

/**
 * Where the lanes' reports were downloaded to, resolved against the tree
 * being scored rather than against the working directory, which is what
 * the coverage gate does with the same argument.
 */
function reportsDirectory(options: ReportOptions): string {
  return path.resolve(options.root, options.reports);
}

/** What the lanes' artifacts hold. */
export interface LaneReports {
  /**
   * The line coverage of every LCOV report found, merged by source file.
   * Read one report at a time, because a full run's reports joined are
   * past the longest string a process can hold.
   */
  coverage: Map<string, LcovFileCoverage>;

  /**
   * Whether a capability some lane opened said the coverage measured under
   * it cannot be compared with a run that found it as most runs do. False
   * where none said so.
   */
  incomparable: boolean;
}

/**
 * Every LCOV report under a directory, keyed by {@linkcode lcovKey} against
 * `root` and read with `instrumented` saying which named records an
 * instrumenting producer wrote, and whether any lane recorded that a
 * capability made its coverage incomparable.
 */
export async function collectReports(
  at: string,
  root: string,
  instrumented: CoverageSources["instrumented"],
): Promise<LaneReports> {
  const coverage = new Map<string, LcovFileCoverage>();
  let incomparable = false;
  try {
    for await (const entry of walk(at, { includeDirs: false })) {
      if (path.extname(entry.path) === ".lcov") {
        addLcovReport(coverage, await Deno.readTextFile(entry.path), {
          instrumented,
          mapPath: (sourcePath) => lcovKey(root, sourcePath),
        });
      } else if (path.basename(entry.path) === COVERAGE_INCOMPARABLE_FILE) {
        incomparable = true;
      }
    }
  } catch (error) {
    // Nothing was downloaded, which the caller reads as a run that
    // reported nothing rather than as a run that covered nothing.
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  return { coverage, incomparable };
}

/**
 * Whether a report measured anything, which is one file record carrying
 * at least one line.
 *
 * A lane writes a report for a profile directory whatever that directory
 * holds, so a report file says that a lane got as far as converting and
 * not that it measured. A record naming a file and carrying no line says
 * nothing about that file either, which is the rule the measured sets are
 * scored by.
 */
function measuresAnything(
  coverage: ReadonlyMap<string, LcovFileCoverage>,
): boolean {
  return coverage.values().some((record) => record.lineHits.size > 0);
}

/**
 * The repository-wide figures: every metric group's uncovered lines and
 * the workspace total, by group, scored over the merge of every report.
 *
 * Every report merges rather than only the ones a measured set names,
 * because this is the figure for the whole repository and every lane's
 * work contributes to it.
 *
 * A run that measured nothing publishes nothing. Scoring a report that
 * holds no record charges every tracked line as uncovered, which states a
 * measurement the run did not make; the dashboard charts this series, so
 * one run's spike and the next run's recovery would both be invented.
 */
export async function repositoryFigures(
  options: ReportOptions,
  reports: LaneReports,
  sources: CoverageSources,
): Promise<Map<string, number>> {
  if (!measuresAnything(reports.coverage)) return new Map();
  return await collectGroupDebt({
    rootDir: options.root,
    coverage: reports.coverage,
    sources,
  });
}

/**
 * The figure of each measured set `repository` declares, by set name: its
 * member's lines measured by that suite's units alone.
 *
 * A set with no report is left out rather than published as a complete
 * measurement of nothing. The gate reads the newest baseline the branch
 * contains, so a run that lost a set's report leaves the previous run's
 * figure standing, where a zero-coverage figure would tell every later
 * pull request that the member's whole source had gone uncovered.
 *
 * So is a set a lane marked as measured through a failing test. That
 * run stayed green because a flake rate excused the failure, and the
 * number is short by whatever the failing test would have reached, so
 * publishing it holds every later pull request to a bar this run did not
 * clear either.
 */
export async function measuredSetFigures(
  options: ReportOptions,
  repository: Repository,
): Promise<Map<string, number>> {
  const suites = await repository.topology(options.root);
  const members = await repository.coverage.members(options.root);
  const { reports, marked } = await collectSetReports(
    reportsDirectory(options),
  );
  const figures = new Map<string, number>();
  for (const ref of measuredSets(suites)) {
    if (marked.has(measuredSetDirectory(ref))) continue;
    const found = reports.get(measuredSetDirectory(ref));
    if (found === undefined || found.length === 0) continue;
    // A set's units are spread over as many lanes as the packer liked, so
    // its figure is the union of what each of them reached.
    const lcov = (await Promise.all(found.map((at) => Deno.readTextFile(at))))
      .join("\n");
    const debt = await collectMeasuredSetDebt({
      rootDir: options.root,
      lcov,
      member: ref.set.member,
      members,
      sources: repository.coverage.sources,
    });
    // A report with a record for none of the member's files measured
    // nothing, whatever it says about the lines. Publishing it would
    // hand the gate a baseline no run of the set stands behind.
    if (debt.files === 0) continue;
    figures.set(measuredSetName(ref), debt.uncoveredLines);
  }
  return figures;
}

/** Says what this run measured, in the job summary. */
export function summarize(figures: CoverageFigures): string {
  const workspace = figures.groups.get(WORKSPACE_GROUP);
  const lines = ["## Coverage", ""];
  if (workspace !== undefined) {
    lines.push(`The workspace holds ${workspace} uncovered lines.`);
  } else {
    lines.push("No lane reported coverage.");
  }
  const published = figures.groups.size + figures.sets.size;
  lines.push("", `${published} figures published.`);
  return `${lines.join("\n")}\n`;
}

/**
 * Records what this run measured of `repository` in the spool `env` names,
 * and says what it published.
 */
export async function report(
  options: ReportOptions,
  repository: Repository,
  env: Environment,
): Promise<string> {
  const { sources } = repository.coverage;
  const at = reportsDirectory(options);
  const reports = await collectReports(at, options.root, sources.instrumented);
  const figures: CoverageFigures = {
    groups: await repositoryFigures(options, reports, sources),
    sets: await measuredSetFigures(options, repository),
    // The figures name the incomparable mark `cold`, as the records already
    // in the store do, so that those records read the same as these.
    cold: reports.incomparable,
  };
  // A mark with no figure beside it qualifies nothing.
  if (figures.groups.size > 0 || figures.sets.size > 0) {
    recordInSpool(coverageRecords(figures), env);
  }
  return summarize(figures);
}

/** What {@linkcode main} reports on, and where it records. */
export interface CoverageReportDeps {
  /** The repository whose coverage is reported. */
  repository: Repository;

  /** The root of the working tree; `workingTreeRoot()` where not given. */
  root?: string;

  /** Where the run's spool is looked up; `Deno.env.get` where not given. */
  env?: Environment;
}

/**
 * Runs the report the way the job runs it, and answers with the status it
 * would exit with: two for a command line this cannot read, zero
 * otherwise.
 *
 * Zero whatever the figures came to. Coverage is a trend on the default
 * branch, and a landed change that added an uncovered line must not turn
 * anything red for it.
 */
export async function main(
  args: readonly string[],
  deps: CoverageReportDeps,
): Promise<number> {
  const { repository, env = Deno.env.get } = deps;
  const options = parseReportArgs(args, deps.root ?? workingTreeRoot());
  if (options === undefined) {
    console.error("usage: coverage-report [--reports <dir>]");
    return 2;
  }
  const summary = await report(options, repository, env);
  console.log(summary);
  appendSummary(summary);
  return 0;
}
