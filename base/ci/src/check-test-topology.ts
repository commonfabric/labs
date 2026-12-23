/**
 * Whether the topology still accounts for everything.
 *
 * The topology is only worth having if it stays complete: a test surface
 * nobody registered would vanish from the full run, which is a worse
 * failure than the workflow edit it replaced. A surface goes missing in
 * three ways, and a check answers each.
 *
 * Beside them, every capability a suite needs has to be one the
 * repository's registry declares. A lane opens what its batches need
 * before it runs any of them, so a suite needing a capability nobody
 * declared fails every lane it is packed into, and none of them says which
 * test it was there for. And no suite id may hold a space, which the names
 * of a lane's measurements of the suite are read back at.
 *
 * The tree half needs no store and runs on every pull request. It reads
 * every file the repository holds for things that look like tests, and
 * fails on any that no suite accounts for, or that two suites of the same
 * variant claim. This is what catches a pull
 * request adding a test surface nobody registered, at the moment it is
 * added.
 *
 * The workflow half runs beside it. A continuous-integration step can
 * record a command by hand, outside the lanes, under an identity of its
 * own, which the repository's `recordedByHand()` finds. The lanes run every
 * test and gate the topology declares, so such a step is either one the
 * topology already holds, which records that check twice against one
 * commit, or one it does not, which no lane will ever run or select.
 * Either way the step fails. Nothing in the tree carries such an identity,
 * which is what puts it out of the tree half's reach.
 *
 * The store half runs over the records of the run that checked this tree
 * out, and fails on any identity no suite recognizes,
 * or that more than one suite claims. This catches the subtler case: a
 * surface that is registered and whose files enumerate, but whose
 * recorded names or configuration do not map back to the topology, which
 * would leave those tests running in the full run and never selectable
 * on a pull request. Records from another commit are refused rather than
 * judged, because a tree disagrees with an earlier run's records over
 * every test deleted or renamed since.
 *
 * The reverse direction is reported rather than failed. A unit the
 * topology holds that the run's records never reached is either a test
 * that never runs or a mapping that is wrong, and both are worth knowing
 * about without blocking anybody.
 *
 * Its command line is empty for the tree and workflow halves, and
 * `--commit <sha> --records <path>...` to run the store half as well. Each
 * path is a file of records or a directory holding them, walked for
 * every `.ndjson` under it, so a run's downloaded record artifacts are
 * named as the one directory they arrive in. Of a job that was re-run,
 * only the latest attempt's artifact is read, because the run as it
 * stands is what that attempt recorded. A directory a job gathered
 * carries the commit its records are from in the facts beside them, and
 * a path holding no records fails rather than being read as a part of
 * the run that had none.
 */

import * as path from "@std/path";
import {
  type AliasResolver,
  isLaneMeasurement,
  parseReportGroups,
  shippedArtifact,
  type TestIdentity,
  testIdentityKey,
} from "@commonfabric/test-support/records";

import type { Capability } from "./ci-capabilities.ts";
import { dayOf } from "./test-selection/build.ts";
import type { HandRecorded, Repository } from "./repository.ts";
import { loadAliases, workingTreeRoot } from "./working-tree.ts";
import { claimsFor, platformProblem } from "./test-topology.ts";
import { type Suite, unavailableUnits } from "./test-topology/suite.ts";

/** What the command line takes, for a command line it cannot act on. */
export const USAGE = `usage:
  check-topology                                      tree and workflows
  check-topology --commit <sha> --records <path>...   and the store

each <path> is a file of records or a directory of them, an artifact a run
gathered among them`;

/** One thing the check found. */
export interface Finding {
  /** Whether it fails the check or is only reported. */
  fails: boolean;
  message: string;
}

/**
 * Every path a suite accounts for exactly, and every one it contains. A
 * unit that is itself one of the `candidates` is an exact claim on it.
 */
function claimsOf(
  suite: Suite,
  candidates: ReadonlySet<string>,
): { exact: Set<string>; containers: string[] } {
  const exact = new Set<string>(suite.sources ?? []);
  const containers: string[] = [];
  // The units of a suite answering `unitsForChange()` are single files or
  // are not paths — a type-check scope, a gate — so none of them contains
  // anything, even where a name such as `tasks` is spelled like a directory.
  const paths = suite.unitsForChange === undefined;
  for (const unit of suite.units) {
    if (candidates.has(unit)) exact.add(unit);
    else if (paths) containers.push(unit);
  }
  for (const entry of suite.unavailable) exact.add(entry.unit);
  return { exact, containers };
}

/**
 * Every capability a suite needs that `registry` does not declare, and every
 * suite a lane runs that names no platform or more than one.
 */
export function checkCapabilities(
  suites: readonly Suite[],
  registry: ReadonlyMap<string, Capability>,
): Finding[] {
  return suites.flatMap((suite) =>
    [
      ...suite.needs.filter((need) => !registry.has(need)).map((need) =>
        `${suite.id} needs ${need}, which the registry does not declare, ` +
        "so every lane it is packed into fails before running it"
      ),
      ...[platformProblem(suite, registry) ?? []].flat(),
    ].map((message) => ({ fails: true, message }))
  );
}

/**
 * Every suite whose id holds a space. A lane's measurements name a suite
 * between words that hold spaces, the coverage marker among them, so such
 * an id could be read back as another suite's, or as another suite's run
 * with coverage on; holding every id to no space is cheaper than escaping
 * each one.
 */
export function checkSuiteIds(suites: readonly Suite[]): Finding[] {
  return suites.filter((suite) => suite.id.includes(" ")).map((suite) => ({
    fails: true,
    message: `the suite id \`${suite.id}\` holds a space, so a lane's ` +
      "measurements of it could be read as another suite's",
  }));
}

/**
 * The tree half: everything that looks like a test is claimed by some
 * suite, and no two suites claim one path under the same variant.
 */
export function checkTree(
  suites: readonly Suite[],
  candidates: readonly string[],
  fixtures: ReadonlyArray<{ path: string; reason: string }> = [],
): Finding[] {
  const findings: Finding[] = [];
  const candidateSet = new Set(candidates);
  const claims = suites.map((suite) => ({
    suite,
    ...claimsOf(suite, candidateSet),
  }));
  const reasons = new Map(
    fixtures.map((entry) => [entry.path, entry.reason]),
  );
  // The entry covering a path: the path itself, or a directory above it.
  const fixtureOf = (candidate: string): string | undefined =>
    [...reasons.keys()].find((entry) =>
      entry === candidate ||
      (entry.endsWith("/") && candidate.startsWith(entry))
    );
  const held = new Set<string>();
  for (const candidate of candidates) {
    const exact = claims.filter((claim) => claim.exact.has(candidate));
    // A default suite and a non-default suite may claim one source
    // file: they are distinct execution surfaces with separate
    // histories. Two suites sharing a variant may not.
    const byVariant = Map.groupBy(exact, (claim) => claim.suite.variant ?? "");
    for (const [variant, sharing] of byVariant) {
      if (sharing.length > 1) {
        findings.push({
          fails: true,
          message: `${candidate} is claimed by ${
            sharing.map((claim) => claim.suite.id).join(" and ")
          }` + (variant === "" ? "" : ` under variant ${variant}`),
        });
      }
    }
    const fixture = fixtureOf(candidate);
    if (fixture !== undefined) held.add(fixture);
    if (exact.length > 0) {
      if (fixture !== undefined) {
        findings.push({
          fails: true,
          message: `${candidate} is claimed by a suite and is still listed ` +
            `as a fixture: ${reasons.get(fixture)}`,
        });
      }
      continue;
    }
    if (fixture !== undefined) continue;
    // A suite whose units are coarser than a file — a workspace member
    // that runs whole, a directory one task owns — accounts for what it
    // contains.
    const containing = claims.filter((claim) =>
      claim.containers.some((unit) => candidate.startsWith(`${unit}/`))
    );
    // Containment is coarse and legitimately overlapping: a workspace
    // member that runs whole contains a directory another suite owns.
    // Only an exact claim is exclusive.
    if (containing.length > 0) continue;
    findings.push({
      fails: true,
      message: `${candidate} is claimed by no suite`,
    });
  }
  for (const path of reasons.keys()) {
    if (held.has(path)) continue;
    findings.push({
      fails: true,
      message: `${path} is listed as a fixture and the tree no longer holds it`,
    });
  }
  return findings;
}

/**
 * The workflow half: no step records by hand. Each identity is named once,
 * however many steps write it, and the message says whether a suite
 * already holds it.
 */
export function checkWorkflows(
  suites: readonly Suite[],
  records: readonly HandRecorded[],
): Finding[] {
  const findings: Finding[] = [];
  const seen = new Set<string>();
  for (const record of records) {
    const key = testIdentityKey(record.test);
    if (seen.has(key)) continue;
    seen.add(key);
    const claims = claimsFor(suites, record).map((claim) => claim.suite.id);
    findings.push({
      fails: true,
      message: claims.length === 0
        ? `${record.where} records ${key} by hand, and no suite claims ` +
          "it, so no lane will ever run or select it: declare it in the " +
          "topology and take the step out"
        : `${record.where} records ${key} by hand, which ` +
          `${claims.join(" and ")} already runs in the lanes, so the ` +
          "step records that check a second time: take the step out",
    });
  }
  return findings;
}

/** A record as the store half reads one. */
export interface StoredIdentity {
  test: TestIdentity;
  file?: string;

  /** The commit the run that recorded it was checked out at. */
  commit?: string;

  /**
   * What the record was read from, named the way the run names it: the
   * artifact a job shipped, or the file when a path was given directly.
   * A failing identity is one somebody has to go and find, and this is
   * the job that produced it.
   */
  from?: string;
}

/**
 * The store half: every recorded identity is claimed by exactly one
 * suite, and every unit some run recorded is reported when no run did.
 *
 * The records have to be the ones this tree produced, which is what the
 * commit says. A tree judged against an earlier run's records disagrees
 * with them for every test the change between the two deleted, since the
 * topology has no unit for a test the tree no longer holds; the same
 * goes for a rename, whose alias reaches records from earlier days and
 * not records from today. Both are the repository working as intended,
 * and a guard that fails on them is a guard that fails on deleting a
 * test. So a record from another commit is refused rather than judged,
 * and so is one that names no commit, which is a record whose group
 * carried no context and which nothing can hold to this tree.
 */
export function checkStore(
  suites: readonly Suite[],
  records: readonly StoredIdentity[],
  commit: string,
): Finding[] {
  const findings: Finding[] = [];
  const elsewhere = new Set<string>();
  const nameless = new Set<string>();
  for (const record of records) {
    if (record.commit === undefined) nameless.add(record.from ?? "a record");
    else if (record.commit !== commit) {
      elsewhere.add(
        record.from === undefined
          ? record.commit
          : `${record.commit} (${record.from})`,
      );
    }
  }
  if (elsewhere.size > 0 || nameless.size > 0) {
    const named = [...elsewhere].sort();
    if (nameless.size > 0) {
      // Naming what carried no commit is what says which producer to go
      // to; a count alone leaves that to a search.
      named.push(`no commit at all from ${[...nameless].sort().join(", ")}`);
    }
    return [{
      fails: true,
      message: `the records name ${named.join(", ")} and this tree is ` +
        `${commit}: the store half judges a tree by the records that tree ` +
        `produced`,
    }];
  }
  const seen = new Set<string>();
  const recorded = new Set<string>();
  /**
   * Where a failing identity came from, for a reader who has to go and
   * find it. The identity alone says what disagreed; this says which job
   * wrote it down and which file it named, where either is known.
   */
  const whence = (record: StoredIdentity): string => {
    const parts = [
      ...(record.from === undefined ? [] : [`recorded by ${record.from}`]),
      ...(record.file === undefined ? [] : [`from ${record.file}`]),
    ];
    return parts.length === 0 ? "" : `, ${parts.join(" ")}`;
  };
  /**
   * One way a test's record comes to name no file. A suite of test files
   * finds a record by its file, and the file comes from the name each
   * file registers; two files in one run registering one name leave the
   * name naming neither, which reads here as a test no suite runs. A
   * harness that recorded no file is another way, and the record alone
   * cannot say which.
   */
  const fileless = (record: StoredIdentity): string =>
    record.file === undefined &&
      (record.test.k === "unit" || record.test.k === "integration")
      ? ". It names no file, which is what a test comes to when two " +
        "files in one run register tests of its name, among other ways"
      : "";
  for (const record of records) {
    const key = testIdentityKey(record.test);
    if (seen.has(key)) continue;
    seen.add(key);
    // The lane measures its own setup and batches through the same
    // record machinery every test uses. Those are not test surfaces —
    // nothing enumerates them and no lane can be asked to run one — so
    // no suite claims them and none should.
    if (isLaneMeasurement(record.test)) continue;
    const claims = claimsFor(suites, record);
    if (claims.length === 0) {
      findings.push({
        fails: true,
        message: `no suite claims the recorded identity ${key}` +
          whence(record) + fileless(record),
      });
      continue;
    }
    if (claims.length > 1) {
      findings.push({
        fails: true,
        message: `${claims.map((claim) => claim.suite.id).join(" and ")} ` +
          `both claim the recorded identity ${key}` + whence(record),
      });
      continue;
    }
    const claim = claims[0]!;
    if (claim.unit !== undefined) {
      recorded.add(`${claim.suite.id}\t${claim.unit}`);
    }
  }
  for (const suite of suites) {
    // A gate's verdict is recorded by the job this check runs in, after it
    // reads the lanes' records, so no gate is among them.
    if (suite.judges !== undefined) continue;
    // A leaf declared unavailable leaves its unit expected to record,
    // because every other identity in that unit still runs.
    const unavailable = unavailableUnits(suite);
    for (const unit of suite.units) {
      if (unavailable.has(unit)) continue;
      if (recorded.has(`${suite.id}\t${unit}`)) continue;
      findings.push({
        fails: false,
        message: `${suite.id} enumerates ${unit}, which this run never ` +
          "recorded: either it never runs or its mapping is wrong",
      });
    }
  }
  return findings;
}

/** One file of records, and what is known about where it came from. */
interface RecordFile {
  path: string;

  /**
   * What to call it in a finding: the artifact directory a walk found it
   * in, or the path itself where the caller named the file.
   */
  from: string;

  /**
   * The commit the job that wrote this file was checked out at, where a
   * `job.json` beside it names one. A report carrying its own context
   * says so itself and does not need this.
   */
  commit?: string;
}

/**
 * Every record file a named path holds. A directory is walked, which is
 * what lets one name stand for a run's downloaded record artifacts: each
 * arrives as a directory of its own holding the records a job gathered
 * and the facts that job knew, and a run that produced a single one
 * arrives flattened into the directory above.
 *
 * A gathered artifact is a run's records without the context a report
 * opens with, which the relay composes when it ships them to the store.
 * The commit is the part of that context the store half holds a tree to,
 * and the job wrote it down in `job.json`, so that is where this reads
 * it rather than asking the caller to vouch for records that name none.
 */
async function recordFiles(at: string): Promise<RecordFile[]> {
  let info: Deno.FileInfo;
  try {
    info = await Deno.stat(at);
  } catch (error) {
    // A path that is not there holds no records, which the caller
    // already fails on, and in a sentence rather than a stack trace.
    if (error instanceof Deno.errors.NotFound) return [];
    throw error;
  }
  if (!info.isDirectory) return [{ path: at, from: at }];
  const found: RecordFile[] = [];
  const commit = await gatheredCommit(at);
  const from = path.basename(at);
  for await (const entry of Deno.readDir(at)) {
    const child = path.join(at, entry.name);
    if (entry.isDirectory) {
      for (const file of await recordFiles(child)) found.push(file);
    } else if (entry.isFile && entry.name.endsWith(".ndjson")) {
      found.push({
        path: child,
        from,
        ...(commit === undefined ? {} : { commit }),
      });
    }
  }
  return found.sort((left, right) => left.path.localeCompare(right.path));
}

/**
 * The record files of `files`, less every one in an artifact that a later
 * attempt at the same job superseded. A job that is re-run ships its
 * artifact under the new attempt, beside the one the attempt before it
 * shipped, and the run as it stands is each job's latest attempt. A file
 * belongs to the artifact named by the directory it sits in, however the
 * file was found.
 */
function latestAttempts(files: readonly RecordFile[]): RecordFile[] {
  const shippedIn = (file: RecordFile) =>
    shippedArtifact(path.basename(path.dirname(file.path)));
  const latest = new Map<string, number>();
  for (const file of files) {
    const shipped = shippedIn(file);
    if (shipped === undefined) continue;
    latest.set(
      shipped.artifact,
      Math.max(latest.get(shipped.artifact) ?? 0, shipped.attempt),
    );
  }
  return files.filter((file) => {
    const shipped = shippedIn(file);
    return shipped === undefined ||
      shipped.attempt === latest.get(shipped.artifact);
  });
}

/** The commit a gathered artifact's own facts name, where it holds them. */
async function gatheredCommit(dir: string): Promise<string | undefined> {
  let facts: unknown;
  try {
    facts = JSON.parse(await Deno.readTextFile(path.join(dir, "job.json")));
  } catch {
    // A directory that is not a gathered artifact, or one whose facts
    // cannot be read, leaves its records to say what commit they are
    // from. The store half is what refuses them when they say nothing.
    return undefined;
  }
  if (typeof facts !== "object" || facts === null || !("commit" in facts)) {
    return undefined;
  }
  const commit = facts.commit;
  return typeof commit === "string" && commit.length > 0 ? commit : undefined;
}

/**
 * Reads a run's records out of the paths named on the command line, each
 * a file of records or a directory holding them, their identities resolved
 * through `aliases`, and names the paths that held none.
 *
 * Each path is read on its own, because a path holding nothing is a part
 * of the run the store half did not see, and summing them first would let
 * one path's records answer for another's. Which attempt at a job stands
 * is decided across every path, and a path whose artifacts a later attempt
 * superseded arrived all the same.
 */
export async function readRecords(
  paths: readonly string[],
  aliases: AliasResolver,
): Promise<{ records: StoredIdentity[]; empty: string[] }> {
  const named: { at: string; files: RecordFile[] }[] = [];
  for (const at of paths) named.push({ at, files: await recordFiles(at) });
  const standing = new Set(
    latestAttempts(named.flatMap(({ files }) => files)).map((file) =>
      file.path
    ),
  );
  // A run's records can outnumber the arguments one function call takes.
  const records: StoredIdentity[] = [];
  const empty: string[] = [];
  for (const { at, files } of named) {
    const current = files.filter((file) => standing.has(file.path));
    const read = await readFiles(current, aliases);
    const superseded = files.length > 0 && current.length === 0;
    if (read.length === 0 && !superseded) empty.push(at);
    for (const record of read) records.push(record);
  }
  return { records, empty };
}

/** The records in `files`, their identities resolved through `resolver`. */
async function readFiles(
  files: readonly RecordFile[],
  resolver: AliasResolver,
): Promise<StoredIdentity[]> {
  const records: StoredIdentity[] = [];
  for (const file of files) {
    const text = await Deno.readTextFile(file.path);
    for (const group of parseReportGroups(text)) {
      // An alias applies only to records from days before the rename, so
      // the day the report was written is what resolution is asked
      // against. A report with no context is one this cannot date, and
      // its identities resolve as written.
      const day = group.context === undefined
        ? "9999-12-31"
        : dayOf(group.context.startedAt);
      // A report opening with a context says which commit it is from. One
      // gathered into an artifact does not, and the facts beside it do.
      const commit = group.context?.commit ?? file.commit;
      for (const record of group.records) {
        // A lane measuring itself is read as the lane wrote it. What
        // decides that a record is one of those is the written identity,
        // so a line in the alias file names a test or it names nothing.
        const resolved = isLaneMeasurement(record.test)
          ? record.test
          : resolver.resolve(record.test, day);
        records.push({
          test: resolved,
          ...(record.file === undefined ? {} : { file: record.file }),
          ...(commit === undefined ? {} : { commit }),
          from: file.from,
        });
      }
    }
  }
  return records;
}

/** What the command line asked the check to do. */
export interface CheckOptions {
  /**
   * What the store half is to judge: a run's records, and the commit
   * that run checked out. The two travel together, so neither can be
   * given without the other.
   */
  store?: { records: readonly string[]; commit: string };
}

/** A command line the check cannot act on. */
export class UsageError extends Error {
  override name = "UsageError";
}

/**
 * Reads the command line into what the check should do, or into the
 * reason it cannot. An argument it does not understand is refused,
 * rather than being passed over: a dropped record file leaves the store
 * half judging part of a run and reporting that the topology accounts
 * for everything.
 */
export function parseCheckArgs(
  args: readonly string[],
): CheckOptions | UsageError {
  const records: string[] = [];
  let commit: string | undefined;
  let asked = false;
  for (let at = 0; at < args.length; at++) {
    const arg = args[at]!;
    if (arg === "--commit") {
      if (commit !== undefined) return new UsageError("--commit twice");
      const named = args[at + 1];
      if (named === undefined || named.length === 0 || named.startsWith("-")) {
        return new UsageError("--commit takes the commit the records name");
      }
      commit = named;
      at += 1;
      continue;
    }
    if (arg === "--records") {
      if (asked) return new UsageError("--records twice");
      asked = true;
      continue;
    }
    if (!asked || arg.startsWith("-")) {
      return new UsageError(`unknown argument ${arg}`);
    }
    records.push(arg);
  }
  if (!asked && commit === undefined) return {};
  if (!asked) {
    return new UsageError("--commit names the commit --records were made at");
  }
  if (records.length === 0) {
    return new UsageError("--records takes a file or a directory of them");
  }
  if (commit === undefined) {
    return new UsageError("--records needs --commit, the commit they name");
  }
  return { store: { records, commit } };
}

/** What the check reads besides its command line. */
export interface CheckDeps {
  /** The repository whose suites, surfaces, and registry are checked. */
  repository: Repository;

  /** The working tree checked; `workingTreeRoot()` where not given. */
  root?: string;

  /**
   * The resolver of the repository's test-identity aliases, which the store
   * half reads the run's records through; `loadAliases()` over the working
   * tree where not given.
   */
  aliases?: AliasResolver;
}

/**
 * Runs whichever halves the options ask for, over the repository's suites,
 * surfaces, and registry. The suite id, capability, tree, and workflow
 * checks always run, because they need nothing but the checkout; the store half runs when
 * a run's records and their commit are named.
 */
export async function check(
  options: CheckOptions,
  deps: CheckDeps,
): Promise<{ findings: Finding[]; suites: number }> {
  const { repository } = deps;
  const root = deps.root ?? workingTreeRoot();
  const suites = await repository.topology(root);
  const findings = [
    ...checkSuiteIds(suites),
    ...checkCapabilities(suites, repository.capabilities),
    ...checkTree(
      suites,
      await repository.candidateSurfaces(root),
      repository.notTestSurfaces,
    ),
    ...checkWorkflows(suites, await repository.recordedByHand(root)),
  ];
  if (options.store !== undefined) {
    const { records, empty } = await readRecords(
      options.store.records,
      deps.aliases ?? await loadAliases(repository, root),
    );
    if (empty.length > 0) {
      // This is said alone: judging the part that did arrive is the guard
      // reporting on a corpus it only partly read, and every unit the
      // topology holds would report as never recorded, burying it under
      // thousands.
      findings.push({
        fails: true,
        message: `${empty.join(", ")} hold no records, so the store half ` +
          "read nothing of what they were to carry",
      });
      return { findings, suites: suites.length };
    }
    // The findings can outnumber the arguments one function call takes.
    const found = checkStore(suites, records, options.store.commit);
    for (const finding of found) findings.push(finding);
  }
  // The count travels with the findings because loading the topology
  // walks every workspace member and every test file, and doing that a
  // second time to print one number is the enumeration twice over.
  return { findings, suites: suites.length };
}

/** Prints what was found, and says whether anything failed. */
export function report(
  findings: readonly Finding[],
  suites: number,
  write: { out: (line: string) => void; err: (line: string) => void } = {
    out: console.log,
    err: console.error,
  },
): boolean {
  for (const finding of findings) {
    const line = `${
      finding.fails ? "topology" : "topology (reported)"
    }: ${finding.message}`;
    if (finding.fails) write.err(line);
    else write.out(line);
  }
  const failures = findings.filter((finding) => finding.fails).length;
  if (failures === 0) {
    write.out(
      `Topology accounts for every test surface (${suites} suites).`,
    );
    return true;
  }
  write.err(
    `${failures} test surface(s) the topology does not account for.`,
  );
  return false;
}

/**
 * Runs the check the way the command line runs it, and answers with the
 * status it would exit with. Zero when the topology accounts for
 * everything, and one when it does not: a surface nobody registered has
 * to stop a build, or the guard is a log line nobody reads.
 */
export async function main(
  args: readonly string[],
  deps: CheckDeps,
): Promise<number> {
  const options = parseCheckArgs(args);
  if (options instanceof UsageError) {
    console.error(`${options.message}\n${USAGE}`);
    return 2;
  }
  const { findings, suites } = await check(options, deps);
  return report(findings, suites) ? 0 : 1;
}
