/**
 * What a test surface has to say about itself to join the topology, and
 * the parts every `deno test` suite says the same way.
 *
 * The interface is deliberately small. A suite lists what its runner can
 * be pointed at, recognizes its own records, and builds the command for a
 * chosen subset; everything else — scoring, packing, which lane runs what
 * — is somebody else's problem and stays that way.
 */

import * as path from "@std/path";
import { globToRegExp } from "@std/path/posix/glob-to-regexp";
import {
  qualifiedName,
  recordingArguments,
  type ResultsDeclaration,
  serializeSkipList,
  SKIP_LIST_VARIABLE,
  type SkipList,
  skipListOf,
  type TestIdentity,
} from "@commonfabric/test-support/records";
import { shuffleFlag, shuffleSeed } from "@commonfabric/test-support/shuffle";

/** A kind and scope a suite's records may carry. */
export interface RecordSurface {
  kind: string;
  scope: string;
}

/**
 * The smallest thing a suite's runner can be asked to run: a
 * repository-relative test file, a dispatch arm of a shell script, a
 * workspace member whose test task cannot be handed a subset. It holds
 * one identity or many.
 */
export type Unit = string;

/** A unit or exact leaf this configuration deliberately does not run. */
export interface Unavailable {
  unit: Unit;

  /** The one identity inside the unit, when the rest of it still runs. */
  leafName?: string;

  /** Which part of the work it is unavailable for. */
  phase?: string;

  /** Why, in words a person reads. */
  reason: string;
}

/** Whether a record belongs to one unit or to the suite as a whole. */
export type Location = { level: "unit"; unit: Unit } | { level: "suite" };

/** A record as the topology reads it: its identity and where it came from. */
export interface LocatableRecord {
  test: TestIdentity;

  /** The repository-relative source file, where the producer knew it. */
  file?: string;
}

/** One unit, and the identities inside it this invocation is not to run. */
export interface UnitRequest {
  unit: Unit;

  /**
   * Names inside the unit to register as ignored. Empty means run all of
   * them, which is what a unit selected whole asks for.
   */
  skip: readonly string[];
}

/**
 * One command a suite runs, and what it leaves behind: either results its
 * tests write into the spool, or an exit status that is itself the
 * outcome, never both.
 */
export type Invocation =
  & {
    command: readonly string[];
    cwd: string;
    env?: Record<string, string>;
  }
  & ({
    /**
     * How the results its tests write into the spool are recorded, where
     * they write any, as `readResults()` reads them back.
     */
    results?: ResultsDeclaration;
    exitStatus?: never;
  } | {
    /**
     * The identity this command's exit status is recorded as, for a
     * command that is itself a check: passing where it exits with status
     * zero and failing otherwise, with the time it took.
     */
    exitStatus: TestIdentity;
    results?: never;
  });

/** What a suite is given when it builds its commands. */
export interface CommandContext {
  /** The repository root, absolute. */
  root: string;

  /**
   * A directory this batch owns. Reports and skip lists go here, and the
   * lane runner gives every execution of a batch a fresh one so a repeat
   * cannot read the previous run's report.
   */
  outputDir: string;

  /**
   * Where coverage goes: one directory per coverage member measured, which
   * {@link measuringInto} names, or one named for the suite where its
   * command runs over no one member. A directory holds V8 profiles, LCOV
   * reports a runner writes itself as files ending `.lcov`, or both, which
   * the lane joins into one report. Absent where this batch is not being
   * measured, which is every batch outside the coverage gate and the full
   * run.
   */
  coverageDir?: string;

  /**
   * The workspace members to measure, where only some of them are. A
   * member outside the set runs unmeasured, because coverage costs time
   * and nothing reads a profile no measured set is scored from. Absent
   * means every member this batch runs, which is what the full run asks
   * for.
   */
  measuredMembers?: ReadonlySet<string>;

  /**
   * What this change is measured against, as a git revision. The gates
   * that hold a file to being appended to compare against it.
   */
  baseRef?: string;

  /**
   * The spool this batch's records go in, absolute. A `deno test` an
   * invocation runs is permitted to write here, which is where its tests
   * write their results.
   */
  spoolDir: string;
}

/** One test surface. */
export interface Suite {
  /** Stable identifier. Appears in manifests, logs, and timing records. */
  id: string;

  /**
   * Every kind and scope this suite's records may carry. Other suites may
   * carry one of them too: `locate()` gives each record to one suite.
   */
  recordSurfaces: readonly RecordSurface[];

  /** The non-default configuration every one of its units runs in. */
  variant?: string;

  /** Setup this suite needs before it can run. */
  needs: readonly string[];

  /**
   * Every unit available in this working tree. Read when the topology is
   * loaded rather than on demand, because `locate` answers from the same
   * reading and has to answer without waiting.
   */
  units: readonly Unit[];

  /** Every unit or exact leaf this configuration deliberately does not run. */
  unavailable: readonly Unavailable[];

  /**
   * The units whose runner runs every identity in them, whatever a lane asks
   * for. Examples are a workspace member whose test task takes no file list, a
   * browser half, a section of a script that brings one environment up for
   * several phases, and a gate that is a single identity.
   *
   * A lane writes no skip list for one of these, because its runner reads none.
   * Every other unit is a file that `deno test` is pointed at, and the test
   * module reads the skip list under that file's repository-relative path.
   *
   * So a unit left out of it has to be such a file, and a unit named in it has
   * to be one its suite writes no skip list for. A repository's own tests of
   * its topology are what hold it to both.
   */
  whole: readonly Unit[];

  /**
   * Tree paths this suite accounts for beyond its units. A suite whose
   * units are files needs none; a suite whose units are dispatch arms
   * names the scripts those arms run, so the drift guard can tell that
   * the script is registered rather than missed.
   */
  sources?: readonly string[];

  /**
   * Which units a change makes mandatory. Absent where a unit is a path
   * and the diff naming that path is the whole of the question. A
   * suite whose units are not paths — a type-check group, a repository
   * gate, a binary — answers it here, from a {@link ReachedBy} for each
   * of them. So does a suite with a test that reads files it does not
   * import, such as the sources of a program it starts. A suite that answers it wrongly runs too much or too
   * little rather than reporting anything, so the answer errs toward
   * running.
   *
   * It is absent too where what a unit covers is a large part of the
   * repository, since a declaration for such a unit comes to most changes and
   * places it in most lanes by declaration rather than by its new real test
   * failures. Such a unit reaches a lane on what it is worth, or because
   * nothing has a record of it. The type check is the exception: a change
   * reaches every type-check group importing what it touches, however many that
   * is, since no `deno test` checks types.
   */
  unitsForChange?(changed: ReadonlySet<string>): readonly Unit[];

  /**
   * The repository files a unit runs, for a unit that is not itself one
   * file: the test files of a unit that holds a directory's tests, the files
   * a shell suite's step can source, call or deploy, or the source a named
   * unit judges. A change reaches the unit through what
   * reaches them. Absent, or empty for a unit, a unit is the file it is
   * named for where it is named for one, and stands for no file otherwise.
   */
  sourcesOf?(unit: Unit): readonly string[];

  /**
   * How many steps each unit is from a change to `changed` through what the
   * unit is built from, for a suite whose units are built from more than the
   * files `sourcesOf` declares, as a Rust test is from the crates it uses. A
   * unit the change does not reach so is absent. This makes no unit
   * mandatory: `deno task test-gap` reads it, to find the tests that a pull
   * request leaves out.
   */
  stepsFrom?(changed: ReadonlySet<string>): ReadonlyMap<Unit, number>;

  /**
   * The shell commands that run every test of `units` without the lanes, in
   * order, each from the repository root, for a suite that has them. `deno
   * task test-gap` prints them for the units that it names and does not run.
   */
  byHand?(units: readonly Unit[]): readonly string[];

  /**
   * The repository files `test`, one of the tests of `unit`, is written in,
   * for a suite whose units hold tests written in different files, as a
   * Rust target's tests are written in its modules' files. A change
   * touching such a unit makes mandatory only its tests written in a file
   * the change names, unless `unitsForChange` maps the change onto the unit,
   * which makes all its tests mandatory. Absent, a change touching a unit
   * makes all its tests mandatory.
   */
  filesOfTest?(unit: Unit, test: TestIdentity): readonly string[];

  /**
   * The repository files of `unit` that hold a test, for a suite that says
   * `filesOfTest`. A change to one of them in which no recorded test of the
   * unit is written may bring tests nothing has recorded, which run only
   * where the unit does, so it makes the unit's cheapest recorded test
   * mandatory too.
   */
  filesHoldingTests?(unit: Unit): readonly string[];

  /**
   * What this suite's coverage is gated on: one entry per workspace
   * member whose lines a subset of these units is scored over. Absent
   * where nothing here is measured, which is every suite whose runner
   * writes no coverage profile.
   */
  measured?: readonly MeasuredSet[];

  /**
   * What each unit judges, for a suite whose units are verdicts over other
   * suites' units rather than anything a lane runs. Choosing such a unit
   * runs every unit it judges, whole, and something outside the lanes
   * reaches the verdict from what they produced and records it under the
   * unit's identity. Absent for every suite a lane runs.
   */
  judges?: ReadonlyMap<Unit, Judged>;

  /** Whether a record belongs to one of this suite's units, or to it. */
  locate(record: LocatableRecord): Location | undefined;

  /**
   * The commands that run exactly these units, and their reports. Each
   * unit goes to one command, so that what a command recorded is the
   * whole of what was recorded of the units it ran.
   */
  command(
    units: readonly UnitRequest[],
    context: CommandContext,
  ): Promise<Invocation[]>;
}

/** The units of another suite one verdict is reached over, and its name. */
export interface Judged {
  suite: string;
  units: readonly Unit[];

  /** The identity the verdict is recorded under. */
  identity: TestIdentity;
}

/**
 * The paths a change reaches something by: a unit whose runner cannot be
 * pointed at a path, a repository gate, a package whose coverage is being
 * measured. Everything a change makes mandatory beyond the diff naming a
 * unit, or a test file a unit runs, outright is decided from one of these,
 * so that one vocabulary answers the question wherever it comes up.
 *
 * An entry is a glob over repository-relative paths, as `@std/path` reads
 * one: `*` stands for any run of characters within one segment of a path,
 * and `**` for any run of whole segments, so `**` alone names every path
 * of the tree. An entry ending in a slash is a directory and covers
 * everything under it. An entry opening with `!` takes what it names back
 * out.
 *
 * A declaration is bounded rather than exhaustive, and the bounds are
 * what keep this a fraction of what a lane runs rather than the bulk of
 * it: nothing may be reached by a significant share of the tree, and no
 * one file may reach a significant share of the things declaring. So what
 * reads a large part of the repository declares the small and specific
 * part of it, or declares nothing and is left to the score. Declaring too
 * little costs only that; declaring too much spends part of every lane's
 * budget forever.
 */
export type ReachedBy = readonly string[];

/**
 * One suite's units over one workspace member's lines, measured together
 * and gated together.
 *
 * The pair is the unit of the coverage gate because it is the one
 * measurement selection cannot skew: run every unit here and what those
 * tests reached in that member is complete, whatever was chosen anywhere
 * else in the run. Two sets over one member are two numbers and are never
 * added together, since a line one suite covers says nothing about
 * whether the other does.
 */
export interface MeasuredSet {
  /** The workspace member whose lines are counted, repository-relative. */
  member: string;

  /**
   * The paths a change reaches this set by. Reaching it lets a plan choose
   * the set's coverage gate, which runs every unit below. It is the same
   * declaration vocabulary that reaches a unit no diff can name, so one
   * mechanism answers "what did this change touch" wherever the question
   * comes up.
   */
  reachedBy: ReachedBy;

  /** Every unit that measures it. */
  units: readonly Unit[];
}

/**
 * The directory one member's coverage profiles go in, under whatever
 * directory a batch was given. Derived rather than declared, so that the
 * suite writing the profiles and the conversion reading them cannot
 * disagree about where they are.
 *
 * A member already holding the separator is refused rather than encoded,
 * because two members would then share one directory and their coverage
 * would be added together silently. No member in the tree has such a
 * name, and the refusal is what keeps that from becoming a measurement
 * nobody can explain.
 */
export function coverageMemberDirectory(member: string): string {
  const path = member.replace(/^\.\//, "");
  if (path.includes("__")) {
    throw new Error(
      `the workspace member ${path} cannot be measured: its name holds ` +
        `the separator that stands for a slash in a coverage directory, ` +
        `so it would share a directory with another member`,
    );
  }
  return path.replaceAll("/", "__");
}

/**
 * Where an invocation over `member` writes its coverage, profiles or LCOV
 * reports of a runner's own, or nothing where it writes none. A batch with
 * no coverage directory measures nothing, and one measuring only some
 * members measures none of the others.
 *
 * The directory rather than a yes or no, so that a caller cannot ask
 * whether it is measuring and then build the path from a directory the
 * answer said nothing about.
 */
export function measuringInto(
  context: Pick<CommandContext, "coverageDir" | "measuredMembers">,
  member: string,
): string | undefined {
  if (context.coverageDir === undefined) return undefined;
  const normalized = member.replace(/^\.\//, "");
  if (context.measuredMembers?.has(normalized) === false) return undefined;
  return path.join(context.coverageDir, coverageMemberDirectory(normalized));
}

/**
 * The environment that has an invocation over `member` measure into the
 * directory {@link measuringInto} gives it: V8 profiles through
 * `DENO_COVERAGE_DIR`, and the LCOV reports a runner writes itself through
 * `lcovVariable`, where it writes any. Empty where it measures nothing.
 */
export function coverageEnv(
  context: Pick<CommandContext, "coverageDir" | "measuredMembers">,
  member: string,
  lcovVariable?: string,
): Record<string, string> {
  const measuring = measuringInto(context, member);
  if (measuring === undefined) return {};
  return {
    DENO_COVERAGE_DIR: measuring,
    ...(lcovVariable === undefined ? {} : { [lcovVariable]: measuring }),
  };
}

/** Whether one entry names a path. */
export function entryNames(entry: string, at: string): boolean {
  return entryPattern(entry).test(at);
}

/** One entry as the expression its paths match. */
function entryPattern(entry: string): RegExp {
  return globToRegExp(entry.endsWith("/") ? `${entry}**` : entry, {
    extended: false,
  });
}

/** Whether a declaration comes to any of the changed paths. */
export function reachedByChange(
  reachedBy: ReachedBy,
  changed: ReadonlySet<string>,
): boolean {
  const taken = reachedBy.filter((entry) => !entry.startsWith("!"))
    .map(entryPattern);
  const dropped = reachedBy.filter((entry) => entry.startsWith("!"))
    .map((entry) => entryPattern(entry.slice(1)));
  return [...changed].some((at) =>
    !dropped.some((entry) => entry.test(at)) &&
    taken.some((entry) => entry.test(at))
  );
}

/**
 * The units of `suite` a change touches: each one the suite maps the change
 * onto, and each one whose own path, or one of the files `sourcesOf` says it
 * runs, the change names. A unit that holds a directory's tests is touched
 * by a change to any of those tests, as a unit that is one test file is
 * touched by a change to that file.
 */
export function unitsTouched(
  suite: Pick<Suite, "units" | "unitsForChange" | "sourcesOf">,
  changed: ReadonlySet<string>,
): Set<Unit> {
  const touched = new Set<Unit>(suite.unitsForChange?.(changed) ?? []);
  for (const unit of suite.units) {
    if (
      changed.has(unit) ||
      (suite.sourcesOf?.(unit) ?? []).some((file) => changed.has(file))
    ) {
      touched.add(unit);
    }
  }
  return touched;
}

/**
 * Whether an identity is one this suite could have produced: its kind and
 * scope are among the declared surfaces, and its variant is exactly the
 * suite's. An unmarked record therefore reaches only a default suite, and
 * a marked one only the suite carrying that marker.
 */
export function claimsIdentity(
  suite: Pick<Suite, "recordSurfaces" | "variant">,
  test: TestIdentity,
): boolean {
  if (test.v !== suite.variant) return false;
  return suite.recordSurfaces.some(
    (surface) => surface.kind === test.k && surface.scope === test.s,
  );
}

/**
 * The units a configuration does not run at all. An entry naming a leaf
 * leaves its unit available, because every other identity in that unit
 * still runs; only an entry naming no leaf takes the unit out.
 */
export function unavailableUnits(
  suite: Pick<Suite, "unavailable">,
): Set<Unit> {
  return new Set(
    suite.unavailable
      .filter((entry) => entry.leafName === undefined)
      .map((entry) => entry.unit),
  );
}

/** One entry of a configuration's skip registry, as the topology reads it. */
export interface ConfiguredSkip {
  /** The file, relative to the package the suite runs in. */
  file: string;

  /** The one leaf inside it that does not run, where only one does not. */
  step?: string;

  /** Which part of the work it is unavailable for. */
  phase?: string;

  /** Why, in words a person reads. */
  reason: string;
}

/**
 * What a configuration's skip registry says, as units and leaves.
 *
 * A whole-file entry leaves the file out of the variant suite's units. A
 * step-level entry leaves the file in and names the one leaf that does
 * not run, so that leaf is excluded from the unknown-identity rule while
 * every other identity in the file behaves normally. `records` is how the
 * suite's tests are recorded, which says how a leaf is named.
 */
export function unavailableFrom(
  skips: readonly ConfiguredSkip[],
  packageDir: string,
  records: ResultsDeclaration,
): { excluded: Set<Unit>; unavailable: Unavailable[] } {
  const excluded = new Set<Unit>();
  const unavailable: Unavailable[] = [];
  for (const skip of skips) {
    const unit = `${packageDir}/${skip.file}`;
    if (skip.step === undefined) excluded.add(unit);
    unavailable.push({
      unit,
      ...(skip.step === undefined ? {} : {
        leafName: records.qualifiedByFile
          ? qualifiedName(unit, skip.step)
          : skip.step,
      }),
      ...(skip.phase === undefined ? {} : { phase: skip.phase }),
      reason: skip.reason,
    });
  }
  return { excluded, unavailable };
}

/** A batch's skip list, as the invocation running the batch takes it. */
export interface BatchSkipList {
  /** The file holding the list, where the batch skips anything. */
  path?: string;

  /** The variable naming that file, where there is one. */
  env: Record<string, string>;
}

/**
 * Writes a batch's skip list into the batch's own directory as
 * `<slug>.skip.json`, where it names anything. One naming nothing is not
 * written, since the absence of the file is what tells the invocation to
 * run everything.
 */
export async function writeBatchSkipList(
  context: CommandContext,
  slug: string,
  skips: SkipList,
): Promise<BatchSkipList> {
  if (Object.keys(skips).length === 0) return { env: {} };
  const skipList = path.join(context.outputDir, `${slug}.skip.json`);
  await Deno.mkdir(context.outputDir, { recursive: true });
  await Deno.writeTextFile(skipList, serializeSkipList(skips));
  return { path: skipList, env: { [SKIP_LIST_VARIABLE]: skipList } };
}

/**
 * The command that runs `deno test` over `files` under `flags`, recording
 * and shuffling as every suite's `deno test` does. Its tests may write into
 * the batch's spool and read `skipList`, where the batch has one.
 *
 * It never type-checks. A repository's type check covers every file a test
 * loads, so a test process checking its module graph again repeats that
 * work in every process a lane starts. Whatever `flags` say about checking
 * is replaced by one `--no-check`.
 */
export function denoTestCommand(
  flags: readonly string[],
  context: CommandContext,
  files: readonly string[],
  skipList?: string,
): string[] {
  const unchecked = [
    "--no-check",
    ...flags.filter((flag) => !/^--(no-)?check(=|$)/.test(flag)),
  ];
  return [
    Deno.execPath(),
    "test",
    ...unchecked,
    shuffleFlag(shuffleSeed()),
    ...recordingArguments(unchecked, {
      spool: context.spoolDir,
      ...(skipList === undefined ? {} : { skipList }),
    }),
    ...files,
  ];
}

/** One package's share of a `deno test` suite. */
export interface FilePart {
  /** Where `deno test` runs, repository-relative. */
  packageDir: string;

  /** Flags between `deno test` and the file list. */
  flags: readonly string[];

  env?: Record<string, string>;

  /** What this part's tests are recorded as. */
  records: ResultsDeclaration;

  /** Every available test file of this part, repository-relative. */
  files: readonly string[];

  /** Every file or leaf this configuration deliberately does not run. */
  unavailable?: readonly Unavailable[];

  /**
   * The unit a record belongs to, where that is not the `file` the
   * producer recorded, as for a test whose identity is the path of what it
   * tests, which its suite reads from the name instead.
   */
  unitOf?: (record: LocatableRecord) => string | undefined;
}

/** What a suite of `deno test` files is built from. */
export interface FileSuiteOptions {
  id: string;
  variant?: string;
  needs: readonly string[];

  /**
   * The packages it spans. One runner does not imply one scope: a suite
   * may span several packages, each with its own directory and its own
   * record scope.
   */
  parts: readonly FilePart[];

  /**
   * The variable naming the directory a runner writes its own LCOV reports
   * into, as {@link coverageEnv} sets it. Absent for a runner that writes
   * none.
   */
  lcovVariable?: string;

  /** What this suite's coverage is gated on, where anything is. */
  measured?: readonly MeasuredSet[];
}

/**
 * A suite whose runner is `deno test` over a set of files. Most of the
 * topology is this shape, and what differs between them is the files, the
 * flags, and what their records are called.
 */
export function fileSuite(options: FileSuiteOptions): Suite {
  const units: string[] = [];
  const partOf = new Map<string, FilePart>();
  const recordSurfaces: RecordSurface[] = [];
  const unavailable: Unavailable[] = [];
  for (const part of options.parts) {
    recordSurfaces.push({ kind: part.records.kind, scope: part.records.scope });
    for (const file of part.files) {
      units.push(file);
      partOf.set(file, part);
    }
    for (const entry of part.unavailable ?? []) unavailable.push(entry);
  }
  const leavesOf = (unit: Unit) =>
    unavailable.flatMap((entry) =>
      entry.unit === unit ? entry.leafName ?? [] : []
    );
  const suite: Suite = {
    id: options.id,
    recordSurfaces,
    ...(options.variant === undefined ? {} : { variant: options.variant }),
    needs: options.needs,
    units,
    unavailable,
    // Every unit here is a file the command names. The test module reads the
    // skip list under the same path.
    whole: [],
    ...(options.measured === undefined ? {} : { measured: options.measured }),

    locate(record) {
      if (!claimsIdentity(suite, record.test)) return undefined;
      for (const part of options.parts) {
        if (part.records.scope !== record.test.s) continue;
        if (part.records.kind !== record.test.k) continue;
        const unit = (part.unitOf ?? ((r: LocatableRecord) => r.file))(record);
        if (unit !== undefined && partOf.get(unit) === part) {
          return { level: "unit", unit };
        }
      }
      return undefined;
    },

    async command(requests, context) {
      const byPart = Map.groupBy(
        requests,
        (request) => partOf.get(request.unit),
      );
      const invocations: Invocation[] = [];
      for (const [part, group] of byPart) {
        if (part === undefined) continue;
        const cwd = path.resolve(context.root, part.packageDir);
        const slug = `${options.id}-${
          part.records.scope.replaceAll("/", "__")
        }`;
        // A leaf this configuration declares unavailable does not run,
        // whether or not the packer chose the rest of its unit. Saying so
        // in the skip list is what makes the declaration the thing that
        // stops it, rather than the test file remembering to guard
        // itself.
        const skips = skipListOf(
          group.map(({ unit, skip }) => ({
            unit,
            skip: [...new Set([...skip, ...leavesOf(unit)])],
          })),
          part.records,
        );
        const skipList = await writeBatchSkipList(context, slug, skips);
        invocations.push({
          command: denoTestCommand(
            part.flags,
            context,
            group.map((request) =>
              path.relative(cwd, path.resolve(context.root, request.unit))
            ),
            skipList.path,
          ),
          cwd,
          env: {
            ...part.env,
            ...skipList.env,
            ...coverageEnv(context, part.packageDir, options.lcovVariable),
          },
          results: part.records,
        });
      }
      return invocations;
    },
  };
  return suite;
}

/**
 * What `units` holds for `unit`, one of the units of the suite `suite`.
 *
 * @throws where the suite holds no such unit.
 */
function ownUnit<T>(
  suite: string,
  units: ReadonlyMap<Unit, T>,
  unit: Unit,
): T {
  const value = units.get(unit);
  if (value === undefined) {
    throw new Error(`the suite ${suite} holds no unit ${unit}`);
  }
  return value;
}

/** One check a command suite runs: a command that is itself the check. */
export interface Check {
  /** The name of its one identity, which is also its unit. */
  name: string;

  /** The kind its identity is recorded under. */
  kind: string;

  /** The paths a change reaches it by, which may be none. */
  reachedBy: ReachedBy;

  /** The command that runs it, given the batch's context. */
  command(context: CommandContext): readonly string[];

  /** Where it runs, repository-relative, when that is not the root. */
  cwd?: string;
}

/** What a suite of checks is built from. */
export interface CommandSuiteOptions {
  id: string;
  needs: readonly string[];

  /** The scope every check's identity is recorded under. */
  scope: string;

  checks: readonly Check[];
}

/**
 * A suite of checks, each one unit holding one identity, which a lane runs
 * whole and records from the command's exit status. What a change reaches
 * is what each check declares.
 */
export function commandSuite(options: CommandSuiteOptions): Suite {
  const names = options.checks.map((check) => check.name);
  const twice = names.find((name, at) => names.indexOf(name) !== at);
  if (twice !== undefined) {
    throw new Error(
      `the suite ${options.id} has two checks named ${twice}, which would ` +
        "be one identity",
    );
  }
  const byName = new Map(options.checks.map((check) => [check.name, check]));
  const suite: Suite = {
    id: options.id,
    recordSurfaces: [...new Set(options.checks.map((check) => check.kind))]
      .map((kind) => ({ kind, scope: options.scope })),
    needs: options.needs,
    units: names,
    unavailable: [],
    // Each check is one identity, so a unit holds nothing to leave out.
    whole: names,
    unitsForChange(changed) {
      return options.checks
        .filter((check) => reachedByChange(check.reachedBy, changed))
        .map((check) => check.name);
    },
    locate({ test }): Location | undefined {
      return claimsIdentity(suite, test) && byName.get(test.n)?.kind === test.k
        ? { level: "unit", unit: test.n }
        : undefined;
    },
    command(requests, context): Promise<Invocation[]> {
      return Promise.try(() =>
        requests.map(({ unit }) => {
          const check = ownUnit(options.id, byName, unit);
          return {
            command: check.command(context),
            cwd: path.join(context.root, check.cwd ?? "."),
            exitStatus: { k: check.kind, s: options.scope, n: check.name },
          };
        })
      );
    },
  };
  return suite;
}

/** What a suite of paths is built from. */
export interface PathSuiteOptions {
  id: string;
  needs: readonly string[];

  /**
   * The command, run in the repository root, that runs the tests at `paths`,
   * each repository-relative, and records each as one identity under
   * `records`, named by its path.
   */
  command(paths: readonly string[]): readonly string[];

  /** Every path the command can be given, repository-relative. */
  units: readonly string[];

  /** The kind and scope the command records each test under. */
  records: RecordSurface;

  /** As {@link FileSuiteOptions.lcovVariable}. */
  lcovVariable?: string;
}

/**
 * A suite whose units are paths, each one test recorded under its own path,
 * run by the command the repository gives it, such as `cf test` over pattern
 * tests. The command is handed the paths to run on its command line. It
 * measures into the directory {@link measuringInto} gives the suite's id.
 */
export function pathSuite(options: PathSuiteOptions): Suite {
  const known = new Map(options.units.map((unit) => [unit, unit]));
  const { kind, scope } = options.records;
  return {
    id: options.id,
    recordSurfaces: [{ kind, scope }],
    needs: options.needs,
    units: options.units,
    unavailable: [],
    // Each path is one identity, so a unit holds nothing to leave out.
    whole: options.units,
    locate(record): Location | undefined {
      const { k, s, n, v } = record.test;
      return v === undefined && k === kind && s === scope && known.has(n)
        ? { level: "unit", unit: n }
        : undefined;
    },
    command(requests, context): Promise<Invocation[]> {
      return Promise.try(() => {
        const paths = requests.map(({ unit }) =>
          ownUnit(options.id, known, unit)
        );
        if (paths.length === 0) return [];
        return [{
          command: options.command(paths),
          cwd: context.root,
          env: coverageEnv(context, options.id, options.lcovVariable),
        }];
      });
    },
  };
}
