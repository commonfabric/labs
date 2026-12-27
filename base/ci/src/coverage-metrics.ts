/**
 * Counting uncovered lines: the repository-wide figure, one per source
 * group and their total, and a measured set's figure over one member. A
 * repository's `CoverageSources` says which files count and how they are
 * charged, and the counting here is the same for every repository.
 */

import { parseArgs } from "@std/cli/parse-args";
import * as path from "@std/path";
import * as posix from "@std/path/posix";
import {
  addLcovReport,
  type LcovFileCoverage,
  parseLcovReports,
} from "./lcov.ts";
import { normalizeLcovInstancePaths } from "./write-coverage-lcov.ts";
import type {
  CoverageMember,
  CoverageSources,
  Repository,
} from "./repository.ts";
import { workingTreeRoot } from "./working-tree.ts";
import { coverageMetricForGroup, WORKSPACE_GROUP } from "./ci-check-lib.ts";

/** One counted file, as a figure charges it. */
export interface SourceFile {
  absolutePath: string;
  relativePath: string;
  metricGroup: string;
  trackedLineCount: number;
}

/**
 * The uncovered lines of every metric group in coverage already read,
 * keyed the way `parseLcov()` keys it, as `groupDebt()` sums them.
 *
 * A file the coverage has no record for is charged by
 * `debtWithoutCoverageRecord()`, which reads the absence as a file no test
 * loaded. That reading holds only where every package ran.
 */
export async function collectGroupDebt(options: {
  rootDir: string;
  coverage: ReadonlyMap<string, LcovFileCoverage>;
  sources: CoverageSources;
}): Promise<Map<string, number>> {
  return groupDebt(
    await collectFileCoverageDebt({
      sourceFiles: await collectSourceFiles(options.rootDir, options.sources),
      coverage: options.coverage,
      sources: options.sources,
    }),
  );
}

/**
 * The uncovered lines of a set of files by metric group: their sum over
 * all of them under `WORKSPACE_GROUP` first, and then each group's sum, in
 * name order.
 */
function groupDebt(files: readonly FileCoverageDebt[]): Map<string, number> {
  let workspace = 0;
  const groups = new Map<string, number>();
  for (const file of files) {
    workspace += file.uncoveredLines;
    groups.set(
      file.metricGroup,
      (groups.get(file.metricGroup) ?? 0) + file.uncoveredLines,
    );
  }
  return new Map([
    [WORKSPACE_GROUP, workspace],
    ...[...groups].sort(([a], [b]) => a < b ? -1 : 1),
  ]);
}

/** One tracked source file's share of the debt metrics. */
export interface FileCoverageDebt {
  relativePath: string;
  metricGroup: string;
  uncoveredLines: number;

  /**
   * Whether the report has a record naming at least one line of the
   * file. A file without one was charged by `debtWithoutCoverageRecord()`.
   */
  hasRecord: boolean;
}

/**
 * The uncovered line count of each of `sourceFiles`, in the order given,
 * by the rules the debt metrics use, which are sums of these counts.
 */
export async function collectFileCoverageDebt(options: {
  sourceFiles: readonly SourceFile[];
  coverage: ReadonlyMap<string, LcovFileCoverage>;
  sources: CoverageSources;
}): Promise<FileCoverageDebt[]> {
  const files: FileCoverageDebt[] = [];
  for (const source of options.sourceFiles) {
    const coverage = lineRecord(options.coverage, source.absolutePath);
    files.push({
      relativePath: source.relativePath,
      metricGroup: source.metricGroup,
      uncoveredLines: coverage
        ? countUncoveredProfileLines(coverage)
        : await debtWithoutCoverageRecord(source, options.sources),
      hasRecord: coverage !== undefined,
    });
  }
  return files;
}

/**
 * The files of `sourceFiles`, which `collectSourceFiles()` returned,
 * at or below `under`, a path taken relative to `rootDir`. A path that
 * holds none of them is an error, so that a misspelled one is not read as
 * one that owes nothing.
 */
export function sourceFilesUnder(
  rootDir: string,
  sourceFiles: readonly SourceFile[],
  under: string,
): SourceFile[] {
  const prefix = toPosix(path.relative(
    path.resolve(rootDir),
    path.resolve(rootDir, under),
  ));
  const files = sourceFiles.filter((source) =>
    prefix === "" || source.relativePath === prefix ||
    source.relativePath.startsWith(`${prefix}/`)
  );
  if (files.length === 0) {
    throw new Error(`no tracked source file under ${under}`);
  }
  return files;
}

/** What one measured set's figure is read from. */
export interface MeasuredSetDebtOptions {
  rootDir: string;

  /**
   * What the set's units covered, over every report they produced, keyed
   * the way `parseLcov()` keys it.
   */
  coverage: ReadonlyMap<string, LcovFileCoverage>;

  /** Which files count, and which of their lines. */
  sources: CoverageSources;

  /** The name of the member whose lines are counted. */
  member: string;

  /**
   * Every coverage member, so that a file another member lists a longer
   * path holding is charged to that member's set instead of to this one. A
   * line belongs to one member rather than to two.
   */
  members: readonly CoverageMember[];
}

/** What one measured set's coverage came to over its member's lines. */
export interface MeasuredSetDebt {
  /** Tracked source lines of the member that nothing covered. */
  uncoveredLines: number;

  /**
   * How many of the member's files the coverage has a record for. Zero
   * says the set measured nothing rather than that it covered
   * nothing, which are different things and call for different
   * treatment.
   */
  files: number;
}

/**
 * What one measured set's coverage says about its member: the tracked
 * source lines of `member` that the coverage has no covering record for,
 * and how many of the member's files it has a record for at all.
 *
 * A file the coverage leaves out is charged by the same rule the
 * repository-wide metric uses, which reads the absence as a file no test
 * in this set loaded. That reading holds here whatever else the run did,
 * because a measured set runs every one of its units.
 */
export async function collectMeasuredSetDebt(
  options: MeasuredSetDebtOptions,
): Promise<MeasuredSetDebt> {
  const sourceFiles = await collectMemberSourceFiles(options);
  const scored = await collectFileCoverageDebt({
    sourceFiles,
    coverage: options.coverage,
    sources: options.sources,
  });
  return {
    uncoveredLines: scored.reduce((sum, file) => sum + file.uncoveredLines, 0),
    files: scored.filter((file) => file.hasRecord).length,
  };
}

/**
 * Helper for `collectMeasuredSetDebt()`, which returns the counted files
 * the member owns: each whose longest listed path holding it, among every
 * member's, is the member's own.
 *
 * @throws where two members list one path, which would charge its lines
 * to both, or where the member lists a path the tree lacks or a file
 * `sources` does not count, either of which would score nothing.
 */
async function collectMemberSourceFiles(
  options: MeasuredSetDebtOptions,
): Promise<SourceFile[]> {
  const { rootDir, members, sources } = options;
  const member = members.find((candidate) => candidate.name === options.member);
  if (member === undefined) {
    throw new Error(`no coverage member named ${options.member}`);
  }
  const listers = new Map<string, CoverageMember>();
  for (const lister of members) {
    for (const listed of lister.sources.map(posixPath)) {
      const earlier = listers.get(listed);
      if (earlier !== undefined) {
        throw new Error(
          `${listed} is listed by both ${earlier.name} and ${lister.name}`,
        );
      }
      listers.set(listed, lister);
    }
  }
  const owned = member.sources.map(posixPath);
  for (const listed of owned) {
    // A member always has its source paths. Scoring an absent one, or a
    // file that is not counted, as nothing uncovered would pass a gate over
    // a name that measures nothing, which is the failure a count of zero
    // cannot be told apart from.
    const info = await statOf(path.join(rootDir, listed));
    if (info === undefined) {
      throw new Error(
        `no file or directory ${listed} for the member ${member.name}`,
      );
    }
    if (!info.isDirectory && !sources.tracks(listed)) {
      throw new Error(
        `${listed} is listed for the member ${member.name} and not counted`,
      );
    }
  }
  const ownerOf = (file: string): CoverageMember | undefined => {
    for (let at = file;; at = posix.dirname(at)) {
      const lister = listers.get(at);
      if (lister !== undefined || at === ".") return lister;
    }
  };
  const files = (await countedFiles(rootDir, sources, owned)).filter((file) =>
    ownerOf(file) === member
  );
  return await Promise.all(
    files.map((file) => sourceFile(rootDir, file, sources)),
  );
}

/**
 * Every file `sources` counts at or under the repository-relative paths
 * `within` of the tree at `rootDir`, or under its roots, each
 * repository-relative and slash-separated, in path order. A path may name
 * a file or a directory. The walk enters no directory
 * `sources.skippedDirectories` names. A path the tree lacks holds none; a
 * directory that cannot be read throws.
 */
async function countedFiles(
  rootDir: string,
  sources: CoverageSources,
  within: readonly string[] = sources.roots,
): Promise<string[]> {
  const files = new Set<string>();
  const count = (full: string) => {
    const relativePath = toPosix(path.relative(rootDir, full));
    if (sources.tracks(relativePath)) files.add(relativePath);
  };
  const visit = async (directory: string): Promise<void> => {
    for await (const entry of Deno.readDir(directory)) {
      const full = path.join(directory, entry.name);
      if (!entry.isDirectory) count(full);
      else if (!sources.skippedDirectories.has(entry.name)) await visit(full);
    }
  };
  for (const listed of within) {
    const full = path.join(rootDir, listed);
    const info = await statOf(full);
    if (info?.isDirectory) await visit(full);
    else if (info !== undefined) count(full);
  }
  return [...files].sort((a, b) => a.localeCompare(b));
}

/**
 * A repository-relative path, slash-separated and normalized, with no
 * trailing slash. The whole tree, however it is written, is `.`.
 */
function posixPath(listed: string): string {
  return posix.normalize(toPosix(listed)).replace(/(.)\/+$/, "$1");
}

/**
 * The counted file at `relativePath` under `rootDir`, read for its line
 * count and charged to the group `sources` gives it.
 *
 * @throws where `sources` counts the file and gives it no group, or gives
 * it the group of the repository-wide figure.
 */
async function sourceFile(
  rootDir: string,
  relativePath: string,
  sources: CoverageSources,
): Promise<SourceFile> {
  const metricGroup = sources.group(relativePath);
  if (metricGroup === undefined) {
    throw new Error(`${relativePath} is counted and belongs to no group`);
  }
  if (metricGroup === WORKSPACE_GROUP) {
    throw new Error(
      `${relativePath} is counted in the group \`${WORKSPACE_GROUP}\`, ` +
        "which is the name of the repository-wide figure",
    );
  }
  const absolutePath = path.normalize(path.join(rootDir, relativePath));
  return {
    absolutePath,
    relativePath,
    metricGroup,
    trackedLineCount: trackedSourceLineNumbers(
      await Deno.readTextFile(absolutePath),
    ).length,
  };
}

/**
 * Helper for `collectFileCoverageDebt()`, which returns the debt
 * charged to a file the report has no record for. Three different things
 * produce a missing record, and they owe different amounts.
 *
 * A file no test ever loaded owes every tracked line: that is the case this
 * rule exists to catch.
 *
 * A file its producer leaves out of every report whether or not a test
 * loaded it owes nothing, since its absence says nothing about what ran; so
 * does a file holding no code a test could run, since loading it leaves the
 * report exactly as not loading it does. `sources.owes()` says which these
 * are, and is asked only of files the report leaves out.
 */
async function debtWithoutCoverageRecord(
  source: SourceFile,
  sources: CoverageSources,
): Promise<number> {
  const content = await Deno.readTextFile(source.absolutePath);
  return sources.owes(content, source.absolutePath)
    ? source.trackedLineCount
    : 0;
}

/**
 * Returns whether `content` opts its file out of Deno's coverage, which a
 * `// deno-coverage-ignore-file` line comment does when it is the file's first
 * line, or the line after a shebang. Those are the lines Deno reads it from:
 * the same comment anywhere later leaves the file in the report, and so
 * leaves it charged here. Text may follow the directive after whitespace, as
 * in `// deno-coverage-ignore-file -- runs only in a browser`.
 */
export function isCoverageIgnoredFile(content: string): boolean {
  const lines = content.split(/\r?\n/, 2);
  const first = lines[0] ?? "";
  const line = first.startsWith("#!") ? lines[1] ?? "" : first;
  return /^\s*\/\/\s*deno-coverage-ignore-file(?:\s|$)/.test(line);
}

/** Every file `sources` counts in the tree at `rootDir`, in path order. */
export async function collectSourceFiles(
  rootDir: string,
  sources: CoverageSources,
): Promise<SourceFile[]> {
  return await Promise.all(
    (await countedFiles(rootDir, sources)).map((file) =>
      sourceFile(rootDir, file, sources)
    ),
  );
}

/**
 * The numbers of the lines of JavaScript or TypeScript source `content`
 * that carry code: every line but a blank one and one holding only a
 * comment. These are the lines of a counted file that count.
 */
export function trackedSourceLineNumbers(content: string): number[] {
  const lineNumbers: number[] = [];
  let inBlockComment = false;

  for (const [index, line] of content.split(/\r?\n/).entries()) {
    let text = line.trim();
    if (text.length === 0) continue;

    while (text.length > 0) {
      if (inBlockComment) {
        const end = text.indexOf("*/");
        if (end < 0) {
          text = "";
          break;
        }
        text = text.slice(end + 2).trim();
        inBlockComment = false;
        continue;
      }

      if (text.startsWith("//")) {
        text = "";
        break;
      }

      if (text.startsWith("/*")) {
        const end = text.indexOf("*/", 2);
        if (end < 0) {
          text = "";
          inBlockComment = true;
          break;
        }
        text = text.slice(end + 2).trim();
        continue;
      }

      lineNumbers.push(index + 1);
      break;
    }
  }

  return lineNumbers;
}

/**
 * The key a coverage record of `sourcePath` is filed under: the path itself
 * when it is absolute, and the path joined to `rootDir` when it is relative,
 * as a lane's report names a file of the repository. The source files a
 * reader looks up are keyed by joining to `rootDir` as well.
 */
function lcovKey(rootDir: string, sourcePath: string): string {
  return path.isAbsolute(sourcePath)
    ? path.normalize(sourcePath)
    : path.join(rootDir, sourcePath);
}

/**
 * Read one `deno coverage --lcov` report, keyed by {@linkcode lcovKey},
 * with records named as `instrumented` accepts read as an instrumenting
 * producer's.
 *
 * Per-instance suffixes (`?testRun=<uuid>` cache-busting imports) are
 * normalized away at LCOV GENERATION (write-coverage-lcov.ts,
 * `normalizeLcovInstancePaths` — CT-1861), so records arriving here already
 * share one path per physical file; duplicate `SF:` sections accumulate into
 * the same entry.
 */
export function parseLcov(
  lcov: string,
  rootDir: string,
  instrumented: CoverageSources["instrumented"],
): Map<string, LcovFileCoverage> {
  return parseLcovReports([lcov], {
    instrumented,
    mapPath: (sourcePath) => lcovKey(rootDir, sourcePath),
  });
}

/**
 * Reads the LCOV reports in the files at `paths`, each the way
 * {@linkcode parseLcov} reads one, into one map. Records of one source file
 * accumulate into the same entry whether one report holds them or several
 * do, and the order of `paths` changes nothing.
 *
 * @throws where a file cannot be read.
 */
export async function readLcovReports(
  paths: Iterable<string>,
  rootDir: string,
  instrumented: CoverageSources["instrumented"],
): Promise<Map<string, LcovFileCoverage>> {
  // We hold the text of one report at a time, because a run's reports joined
  // can be longer than the longest string a process can hold.
  const coverage = new Map<string, LcovFileCoverage>();
  for (const at of paths) {
    addLcovReport(coverage, await Deno.readTextFile(at), {
      instrumented,
      mapPath: (sourcePath) => lcovKey(rootDir, sourcePath),
    });
  }
  return coverage;
}

/**
 * The record `coverage` holds for `absolutePath`, when it names at least
 * one line. A record naming a file and carrying no line says nothing
 * about it, so it is read as the absence of a record rather than as a
 * file every line of which ran.
 */
function lineRecord(
  coverage: ReadonlyMap<string, LcovFileCoverage>,
  absolutePath: string,
): LcovFileCoverage | undefined {
  const record = coverage.get(absolutePath);
  return record?.lineHits.size ? record : undefined;
}

/** How many of the lines `coverage` names no test ran. */
export function countUncoveredProfileLines(coverage: LcovFileCoverage): number {
  return [...coverage.lineHits.values()].filter((hits) => hits === 0).length;
}

/**
 * Run `deno coverage --lcov` over a profile directory and return the report.
 */
export async function lcovFromCoverageProfile(
  coverageProfileDir: string,
): Promise<string> {
  const result = await new Deno.Command(Deno.execPath(), {
    args: ["coverage", "--lcov", coverageProfileDir],
    stdout: "piped",
    stderr: "piped",
  }).output();

  if (!result.success) {
    const stderr = new TextDecoder().decode(result.stderr);
    throw new Error(`deno coverage failed: ${stderr.trim()}`);
  }

  // Same generation-point normalization the CI artifact writer applies
  // (write-coverage-lcov.ts) — this is the LOCAL generation path.
  return normalizeLcovInstancePaths(new TextDecoder().decode(result.stdout));
}

/** What is at `at`, or undefined where nothing is. */
async function statOf(at: string): Promise<Deno.FileInfo | undefined> {
  try {
    return await Deno.stat(at);
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return undefined;
    throw error;
  }
}

function toPosix(filePath: string): string {
  return filePath.split(path.SEPARATOR).join("/");
}

const USAGE =
  `Usage: coverage-metrics [--root=<dir>] (--profile-dir=<dir> | --lcov=<file>) \\
  [--by-file [--under=<path>]]`;

/** What {@linkcode main} scores against. */
export interface CoverageMetricsDeps {
  /** The repository whose coverage sources say what counts. */
  repository: Repository;
}

/**
 * Run the command-line interface, print the debt metrics as JSON, or with
 * `--by-file` one line per file that owes anything, giving its uncovered
 * line count, whether the report has a record for it, and its path,
 * largest count first and then in UTF-16 code unit order of path, and
 * return the status to exit with: 2 for a command line it cannot read, 0
 * otherwise. The report is scored against the working tree at `--root`, or
 * `workingTreeRoot()` where none is named. A report that has no line of any
 * tracked source file the root holds, which is what a report of nothing, or
 * one read against the wrong root, looks like, throws.
 */
export async function main(
  args: readonly string[],
  deps: CoverageMetricsDeps,
): Promise<number> {
  const usage = (problem: string) => {
    console.error(`${problem}\n${USAGE}`);
    return 2;
  };
  let unknown: string | undefined;
  const parsed = parseArgs([...args], {
    string: ["root", "profile-dir", "lcov", "under"],
    boolean: ["by-file"],
    unknown: (arg) => {
      unknown ??= arg;
      return false;
    },
  });
  if (unknown !== undefined) return usage(`unknown argument ${unknown}`);
  if (parsed.under !== undefined && !parsed["by-file"]) {
    return usage("--under needs --by-file");
  }
  for (const name of ["root", "profile-dir", "lcov", "under"] as const) {
    if (parsed[name] === "") return usage(`--${name} needs a value`);
  }
  const { "profile-dir": profileDir, lcov: lcovPath } = parsed;
  let lcov: string;
  if (profileDir !== undefined && lcovPath === undefined) {
    lcov = await lcovFromCoverageProfile(profileDir);
  } else if (lcovPath !== undefined && profileDir === undefined) {
    lcov = await Deno.readTextFile(lcovPath);
  } else {
    return usage("give one of --profile-dir and --lcov");
  }

  const sources = deps.repository.coverage.sources;
  const rootDir = path.resolve(parsed.root ?? workingTreeRoot());
  const coverage = parseLcov(lcov, rootDir, sources.instrumented);
  const sourceFiles = await collectSourceFiles(rootDir, sources);
  if (
    !sourceFiles.some((source) => lineRecord(coverage, source.absolutePath))
  ) {
    throw new Error(
      `the report has no line of a tracked source file under ${rootDir}`,
    );
  }
  if (!parsed["by-file"]) {
    const debt = groupDebt(
      await collectFileCoverageDebt({ sourceFiles, coverage, sources }),
    );
    const metrics = [...debt].map(([group, uncoveredLines]) => ({
      name: coverageMetricForGroup(group),
      uncoveredLines,
    }));
    console.log(JSON.stringify({ metrics }, null, 2));
    return 0;
  }

  const files = await collectFileCoverageDebt({
    sourceFiles: parsed.under === undefined
      ? sourceFiles
      : sourceFilesUnder(rootDir, sourceFiles, parsed.under),
    coverage,
    sources,
  });
  console.log(
    files
      .filter((file) => file.uncoveredLines > 0)
      .sort((a, b) =>
        b.uncoveredLines - a.uncoveredLines ||
        (a.relativePath < b.relativePath ? -1 : 1)
      )
      .map((file) =>
        `${file.uncoveredLines}\t${
          file.hasRecord ? "record" : "no-record"
        }\t${file.relativePath}`
      )
      .join("\n"),
  );
  return 0;
}
