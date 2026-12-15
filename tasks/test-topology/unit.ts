/**
 * The workspace's unit tests, which is where almost all of the
 * repository's identities live.
 *
 * The half read is a member's `deno-test` task where it declares one and
 * its `test` task otherwise, followed by that half's own dependencies,
 * taking the first that reads as a single `deno test` or as the batch
 * runner's wrapper around one. A dependency of a dependency is not
 * reached. A member with one is
 * enumerated a file at a time, so a lane can be asked for a few files out
 * of a package holding hundreds. A member with none — a runner script of its
 * own, two commands joined by `&&`, its own import map — is one unit that runs
 * whole, provided {@link RUNS_WHOLE} lists it, and a member whose only test
 * task announces it has no tests is left out of the enumeration. A unit that
 * runs whole runs every test of the member whatever a lane asks for. It is
 * listed in `whole`, because the skip list is keyed by the file that
 * registered a test, and a member's directory is not such a file.
 *
 * A lane runs such a member's task as it stands, without the permissions
 * its tests need to record, so no `deno test` the task starts records
 * anything there unless the member's own runner writes records. That is why running whole
 * is a decision listed with its reason rather than a shape a task can fall
 * into unnoticed.
 *
 * `runtime/runner` is a suite of its own rather than one more member.
 * Nothing about how it runs differs; what differs is what its
 * measurements mean. In the reference build the workspace members
 * recorded about one and a half seconds of measured tests for every
 * second of test step, and the runner package about seven tenths, so one
 * fitted correction cannot describe both.
 */

import * as path from "@std/path";
import {
  memberTasks,
  memberTestFiles,
  type ParsedTestTask,
  testBatches,
  unmatchedGlobs,
} from "./deno-task.ts";
import {
  claimsIdentity,
  type CommandContext,
  denoTestCommand,
  type Invocation,
  type LocatableRecord,
  type Location,
  type MeasuredSet,
  measuringInto,
  type Suite,
  type UnitRequest,
  writeBatchSkipList,
} from "@commonfabric/ci/suite";
import { skipListOf } from "@commonfabric/test-support/records";
import type { CoverageMember } from "@commonfabric/ci/repository";
import type { CoverageExclusion } from "@commonfabric/ci/selection/policy";
import { packageDirOf, withoutPackageParent } from "../package-layout.ts";
import { readWorkspaceMembers } from "../workspace-tests.ts";

/** The member the runner suite owns; every other member is the other one. */
const RUNNER_MEMBER = "./runtime/runner";

/** How a browser half is named as a unit, so it cannot be read as a file. */
const BROWSER_SUFFIX = "#browser-test";

/**
 * The members whose Deno-only half a lane cannot hand a file list, each with
 * the reason it is written that way. Loading the suites fails on a member of
 * that shape this does not list, and on an entry for any other member.
 */
export const RUNS_WHOLE: ReadonlyMap<string, string> = new Map();

/**
 * Workspace members that carry no measured set, each with why. A list
 * rather than a rule that measures each member and decides, because such a
 * rule can take a member's gate away for a change nobody meant as a change
 * to coverage, and a gate that silently stops gating is worse than no gate.
 */
export const EXCLUDED_FROM_COVERAGE_GATE: ReadonlyMap<
  string,
  CoverageExclusion
> = new Map([
  ["runtime/generated-patterns", {
    kind: "source",
    reason: "Its test task defines no tests. Its test files run in the " +
      "`generated-patterns` suite.",
  }],
  ["base/home-schemas", { kind: "source", reason: "It has no tests." }],
  ["patterns", {
    kind: "source",
    reason: "Authored pattern code is measured by transformer " +
      "instrumentation in the pattern unit and integration suites. The " +
      "package's own `deno test` ignores the pattern files deliberately.",
  }],
  ["runtime/runner", {
    kind: "size",
    reason: "Its whole set is past what the most lanes a run may take " +
      "hold together.",
  }],
  ["runtime/cli", {
    kind: "source",
    reason: "The command line's real coverage comes from the integration " +
      "script rather than from these tests, so a gate on them would fail " +
      "a change whose lines only the integration script runs.",
  }],
  ["runtime/deno-web-test", {
    kind: "source",
    reason: "Its tests drive the browser harness end to end.",
  }],
  ["runtime/toolshed", {
    kind: "source",
    reason: "Its tests want the service's own environment and its " +
      "initialized database.",
  }],
  ["runtime/integration", {
    kind: "source",
    reason: "The coverage metric counts none of its lines, since it " +
      "leaves out every path with an `integration` directory in it, so a " +
      "set over it would measure nothing.",
  }],
]);

/** What one member contributes to a unit suite. */
interface Member {
  /** As the workspace lists it, leading `./` included. */
  memberPath: string;

  /** The record scope its tests carry. */
  scope: string;

  /**
   * Repository-relative test files of the Deno-only half. Each is a unit of
   * its own where the member is read one at a time, and the whole member is
   * one unit otherwise.
   */
  files: string[];

  /** The task taken apart, when its files are selectable. */
  run?: ParsedTestTask;

  /** The task that runs the Deno-only half, for a member that runs whole. */
  denoTestTask: string;

  /** Whether the member has a Deno-only half to run at all. */
  denoHalf: boolean;

  /** Whether the member also names a browser half. */
  browserTest: boolean;

  /**
   * The test files the browser half runs. The browser half is one unit
   * whatever it holds, so these are files the topology accounts for
   * without enumerating.
   */
  browserFiles: string[];
}

/** The record scope of a member: its path below its package's parent. */
export function memberScope(memberPath: string): string {
  return withoutPackageParent(memberPath.replace(/^\.\//, ""));
}

/**
 * The members a measured set may be declared over in the tree at `root`:
 * the workspace members inside a package directory, since `tasks` is one
 * coverage group rather than a tree of them and `scripts` is outside
 * coverage accounting. Each is named by its path, owns that one directory,
 * and records under its own scope.
 */
export async function coverageMembers(root: string): Promise<CoverageMember[]> {
  return (await readWorkspaceMembers(path.join(root, "deno.jsonc")))
    .map((member) => member.replace(/^\.\//, ""))
    .filter((member) => packageDirOf(member) !== undefined)
    .sort()
    .map((name) => ({ name, scope: memberScope(name), sources: [name] }));
}

/**
 * Reads one member, or nothing where the member has no tests. `runsWhole` is
 * the members allowed a Deno-only half a lane cannot hand a file list.
 */
async function readMember(
  root: string,
  memberPath: string,
  runsWhole: ReadonlyMap<string, string>,
  memberPaths: readonly string[],
): Promise<Member | undefined> {
  const memberDir = path.resolve(root, memberPath);
  const tasks = await memberTasks(memberDir);
  if (tasks.browserTest && tasks.browserPaths.length === 0) {
    throw new Error(
      `\`${memberPath}\`'s \`browser-test\` task names no files the ` +
        `topology can read. Write it as a \`deno run\` of its runner followed ` +
        `by the paths or globs it runs.`,
    );
  }
  const whole = tasks.present && tasks.denoHalf &&
    tasks.denoTest === undefined;
  if (whole !== runsWhole.has(memberPath)) {
    throw new Error(
      whole
        ? `A lane cannot hand \`${memberPath}\`'s tests a file list, so it ` +
          `would run the member whole, passing it none of the permissions ` +
          `its tests need to record. Write the task that runs them as a single ` +
          `\`deno test\`, or list the member in \`RUNS_WHOLE\` in ` +
          `tasks/test-topology/unit.ts with the reason it cannot be one.`
        : `\`${memberPath}\` is listed in \`RUNS_WHOLE\`, and a lane can ` +
          `hand its tests a file list.`,
    );
  }
  if (!tasks.present) return undefined;
  const member: Member = {
    memberPath,
    scope: memberScope(memberPath),
    files: [],
    denoTestTask: tasks.denoTestTask ?? "test",
    denoHalf: tasks.denoHalf,
    browserTest: tasks.browserTest,
    browserFiles: [],
  };
  // Normalized against the repository root, because a member's task may
  // name a file outside its own directory and a unit is a path anyone
  // else can resolve.
  const relative = (file: string) =>
    path.relative(root, path.resolve(memberDir, file));
  if (tasks.browserTest) {
    // The browser unit is one unit rather than one per file, so without
    // this a member that splits its halves by a name — `*.browser.test.ts`
    // — is a member whose browser files no suite claims. They are the
    // files the browser half's task names, rather than every file the
    // Deno-only half ignores, because the Deno-only half may also ignore
    // files that another suite runs.
    member.browserFiles = (await memberTestFiles(memberDir, {
      paths: tasks.browserPaths,
      ignores: [],
    })).map(relative);
  }
  if (tasks.denoTest === undefined) {
    if (!tasks.denoHalf) return member;
    // The member runs whole, so its unit holds every test file under it
    // that neither its browser half nor a member nested inside it runs.
    const browser = new Set(member.browserFiles);
    const own = relative(".");
    const nested = memberPaths
      .map((other) => other.replace(/^\.\//, ""))
      .filter((other) => other.startsWith(`${own}/`));
    member.files =
      (await memberTestFiles(memberDir, { paths: [], ignores: [] }))
        .map(relative)
        .filter((file) =>
          !browser.has(file) &&
          !nested.some((other) => file.startsWith(`${other}/`))
        );
    return member;
  }
  // A glob giving files flags of their own that names no file would leave
  // a renamed file running under the flags of the rest.
  const unmatched = await unmatchedGlobs(memberDir, tasks.denoTest.paths, [
    ...tasks.denoTest.serial,
    ...tasks.denoTest.allAccess,
  ]);
  if (unmatched.length > 0) {
    throw new Error(
      `No test file in \`${memberPath}\` matches ${
        unmatched.map((glob) => `\`${glob}\``).join(", ")
      }.`,
    );
  }
  member.files = (await memberTestFiles(memberDir, tasks.denoTest))
    .map(relative);
  member.run = tasks.denoTest;
  return member;
}

/** A member's own unit, which is the whole of it. */
function wholeUnit(member: Member): string {
  return member.memberPath.replace(/^\.\//, "");
}

/**
 * The measured set one member carries, or nothing where it carries none.
 *
 * A set holds the units of the member's Deno-only half and never its
 * browser unit, so that adding a test needing a browser costs a member
 * nothing here. The browser unit therefore writes no coverage into the
 * set's directory either: it is not one of the set's units, so counting
 * what it reached would make the set's number depend on whether a lane
 * selected it.
 *
 * The paths that reach the set are the member's own tree, less the trees
 * of any member nested inside it, which belong to that member's set
 * instead.
 */
function measuredSetOf(
  member: Member,
  members: readonly Member[],
): MeasuredSet | undefined {
  const memberPath = wholeUnit(member);
  // The gate is over the packages. `tasks` is one coverage group rather
  // than a tree of them, and `scripts` is outside coverage accounting.
  if (packageDirOf(memberPath) === undefined) return undefined;
  if (EXCLUDED_FROM_COVERAGE_GATE.has(memberPath)) return undefined;
  const units = member.run !== undefined
    ? member.files
    : member.denoHalf
    ? [memberPath]
    : [];
  if (units.length === 0) return undefined;
  const nested = members
    .map(wholeUnit)
    .filter((other) => other.startsWith(`${memberPath}/`))
    .map((other) => `!${other}/`);
  return {
    member: memberPath,
    reachedBy: [`${memberPath}/`, ...nested],
    units,
  };
}

/**
 * Builds a suite over a set of members. The two unit suites differ only
 * in which members they hold and what they are called, so they are one
 * implementation with two callers.
 */
function unitSuite(
  id: string,
  needs: readonly string[],
  members: readonly Member[],
): Suite {
  const byUnit = new Map<string, Member>();
  const byScope = new Map<string, Member>();
  const units: string[] = [];
  const whole: string[] = [];
  for (const member of members) {
    byScope.set(member.scope, member);
    if (member.run !== undefined) {
      for (const file of member.files) {
        units.push(file);
        byUnit.set(file, member);
      }
    } else if (member.denoHalf) {
      // A member with no Deno-only half has nothing for a `deno task
      // test` to run, so it contributes only its browser unit below.
      units.push(wholeUnit(member));
      byUnit.set(wholeUnit(member), member);
      whole.push(wholeUnit(member));
    }
    if (member.browserTest) {
      const unit = `${wholeUnit(member)}${BROWSER_SUFFIX}`;
      units.push(unit);
      byUnit.set(unit, member);
      whole.push(unit);
    }
  }

  const recordSurfaces = members.flatMap(({ scope }) => [
    { kind: "unit", scope },
    { kind: "browser", scope },
  ]);

  const sources = members.flatMap((member) => member.browserFiles);
  const measured = members
    .map((member) => measuredSetOf(member, members))
    .filter((set): set is MeasuredSet => set !== undefined);

  return {
    id,
    recordSurfaces,
    needs,
    units,
    unavailable: [],
    whole,
    ...(sources.length === 0 ? {} : { sources }),
    ...(measured.length === 0 ? {} : { measured }),

    sourcesOf(unit) {
      const member = byUnit.get(unit);
      if (member === undefined) return [];
      if (unit.endsWith(BROWSER_SUFFIX)) return member.browserFiles;
      return member.run === undefined ? member.files : [];
    },

    locate(record: LocatableRecord): Location | undefined {
      if (!claimsIdentity({ recordSurfaces }, record.test)) return undefined;
      // Every surface this suite claims names a member's scope, so a
      // record it claims always has one.
      const member = byScope.get(record.test.s)!;
      // The browser half records under its own kind, and it is one unit
      // whether or not the Deno-only half is read a file at a time.
      if (record.test.k === "browser" && member.browserTest) {
        return { level: "unit", unit: `${wholeUnit(member)}${BROWSER_SUFFIX}` };
      }
      if (member.run === undefined) {
        return member.denoHalf
          ? { level: "unit", unit: wholeUnit(member) }
          : undefined;
      }
      // A file the store carries but the tree no longer holds is a test
      // that moved. It is not this suite's to place, and the identity is
      // unknown, which is what makes it run.
      if (record.file !== undefined && byUnit.has(record.file)) {
        return { level: "unit", unit: record.file };
      }
      return undefined;
    },

    async command(
      requests: readonly UnitRequest[],
      context: CommandContext,
    ): Promise<Invocation[]> {
      const byMember = Map.groupBy(
        requests,
        (request) => byUnit.get(request.unit),
      );
      const invocations: Invocation[] = [];
      for (const [member, group] of byMember) {
        if (member === undefined) continue;
        const memberDir = path.resolve(context.root, member.memberPath);
        const slug = member.scope.replaceAll("/", "__");
        const whole = wholeUnit(member);
        const env: Record<string, string> = { ENV: "test", ...member.run?.env };
        // Only the Deno-only half writes into the member's measured-set
        // directory. The browser unit is not one of the set's units, so
        // its profiles would make the set's number depend on whether a
        // lane happened to select it, which is the one thing the set
        // exists to rule out.
        const measured = measuringInto(context, whole);
        const denoEnv = measured === undefined
          ? env
          : { ...env, DENO_COVERAGE_DIR: measured };
        const files: UnitRequest[] = [];
        let runsWhole = false;
        let runsBrowser = false;
        for (const request of group) {
          if (request.unit === whole) runsWhole = true;
          else if (request.unit === `${whole}${BROWSER_SUFFIX}`) {
            runsBrowser = true;
          } else files.push(request);
        }
        if (runsWhole) {
          // A member whose task cannot be handed a file list runs the task,
          // which runs every test of the member. This unit is the member's own
          // directory, so no skip list keyed by test file can name anything in
          // it.
          invocations.push({
            command: [Deno.execPath(), "task", member.denoTestTask],
            cwd: memberDir,
            env: denoEnv,
          });
        }
        if (files.length > 0 && member.run !== undefined) {
          // Keyed by the path the member's own task would name the file by,
          // which is what the batches are drawn up over.
          const byFile = new Map(files.map((request) => [
            path.relative(memberDir, path.resolve(context.root, request.unit)),
            request,
          ]));
          const batches = testBatches(member.run, [...byFile.keys()]);
          for (const [index, batch] of batches.entries()) {
            const name = index === 0 ? slug : `${slug}.${index}`;
            const requests = batch.files.map((file) => byFile.get(file)!);
            const skipList = await writeBatchSkipList(
              context,
              name,
              skipListOf(requests),
            );
            invocations.push({
              command: denoTestCommand(
                batch.flags,
                context,
                batch.files,
                skipList.path,
              ),
              cwd: memberDir,
              env: { ...denoEnv, ...skipList.env },
              results: { kind: "unit", scope: member.scope },
            });
          }
        }
        if (runsBrowser) {
          invocations.push({
            command: [Deno.execPath(), "task", "browser-test"],
            cwd: memberDir,
            env,
          });
        }
      }
      return invocations;
    },
  };
}

/**
 * The two unit suites, read from the working tree. `runsWhole` is the members
 * allowed a Deno-only half a lane cannot hand a file list, which for this
 * repository is {@link RUNS_WHOLE}. Every member it lists has to be one of the
 * workspace's.
 */
export async function loadUnitSuites(
  root: string,
  runsWhole: ReadonlyMap<string, string> = new Map(),
): Promise<Suite[]> {
  const memberPaths = await readWorkspaceMembers(path.join(root, "deno.jsonc"));
  const strays = [...runsWhole.keys()]
    .filter((memberPath) => !memberPaths.includes(memberPath));
  if (strays.length > 0) {
    throw new Error(
      `\`RUNS_WHOLE\` lists members the workspace does not hold: ${
        strays.map((memberPath) => `\`${memberPath}\``).join(", ")
      }.`,
    );
  }
  const members: Member[] = [];
  let runner: Member | undefined;
  for (const memberPath of memberPaths) {
    const member = await readMember(
      root,
      memberPath,
      runsWhole,
      memberPaths,
    );
    if (member === undefined) continue;
    if (memberPath === RUNNER_MEMBER) runner = member;
    else members.push(member);
  }
  const suites = [
    unitSuite("workspace-unit", ["deno", "fuse", "browser"], members),
  ];
  if (runner !== undefined) {
    suites.push(unitSuite("runner-unit", ["deno"], [runner]));
  }
  return suites;
}
