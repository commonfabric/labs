import { expect } from "@std/expect";
import * as path from "@std/path";
import { readSpool } from "@commonfabric/test-support/records";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import {
  collectSetReports,
  type GateDeps,
  gateFindings,
  type GateInput,
  gateRecords,
  main,
  nearestBaseline,
  nearestOnBranch,
  onlyAt,
  parentCommit,
  parentRunBaselines,
  type ParentRuns,
  parseGateArgs,
  recordInSpool,
  runGate,
  type SetVerdict,
} from "./coverage-gate.ts";
import { platform } from "./ci-capabilities.ts";
import { COVERAGE_SUGGESTION_MARKER } from "./ci-check-lib.ts";
import type { CoverageGateSelection } from "./test-selection/coverage.ts";
import {
  coverageGateSuite,
  reachedSets,
} from "./test-topology/coverage-gates.ts";
import type { MeasuredSet, Suite } from "./test-topology/suite.ts";
import type { CoverageBaseline } from "./test-selection/manifest.ts";
import type { ManifestFetch } from "./test-selection/store.ts";
import {
  sampleEntry,
  sampleManifest,
  TEST_PLATFORM,
  testRepository,
} from "./test-selection/testing.ts";
import { isCoverageIgnoredFile } from "./coverage-metrics.ts";
import type { CoverageMember, CoverageSources } from "./repository.ts";

/** The directories no file the fixture's figures count sits under. */
const EXCLUDED_DIRECTORIES = new Set([
  "test",
  "fixtures",
  "node_modules",
  "build",
  "coverage",
]);

/**
 * Whether the fixture's figures count `relativePath`: a `.ts`, `.tsx` or
 * `.js` file outside the directories above, other than a `.test.ts` file.
 */
function tracks(relativePath: string): boolean {
  return /\.(tsx?|js)$/.test(relativePath) &&
    !relativePath.endsWith(".test.ts") &&
    !relativePath.split("/").some((part) => EXCLUDED_DIRECTORIES.has(part));
}

/**
 * The coverage sources of the repositories these tests build: the files
 * anywhere in the tree that `tracks()` accepts, grouped by the first two
 * directories of their path, with no named LCOV record, and owing their
 * lines unless they opt out of coverage.
 */
const SOURCES: CoverageSources = {
  roots: ["."],
  skippedDirectories: EXCLUDED_DIRECTORIES,
  tracks,
  group: (relativePath) =>
    relativePath.split("/").slice(0, -1).slice(0, 2).join("/") || undefined,
  instrumented: () => false,
  owes: (content) => !isCoverageIgnoredFile(content),
};

/**
 * The alias directory of the repositories these tests build, which a tree
 * the gate reads a manifest in holds empty: no alias line renames anything
 * here.
 */
const ALIASES = "test-identity-aliases";

/**
 * The coverage member `name`, whose source is the directory of that name
 * and whose gate records under the last part of it, as `bakery` for
 * `runtime/bakery`.
 */
function coverageMember(name: string): CoverageMember {
  return { name, scope: name.split("/").at(-1)!, sources: [name] };
}

/**
 * The repository these tests judge the gates of, whose suites are `suites`
 * and whose coverage members are `members`.
 */
function bakeryRepository(
  suites: Suite[],
  members: readonly string[] = ["runtime/bakery"],
): GateDeps["repository"] {
  return testRepository({
    workflow: "ci.yml",
    aliases: ALIASES,
    topology: () => Promise.resolve(suites),
    coverage: {
      members: () => Promise.resolve(members.map(coverageMember)),
      excluded: new Map(),
      sources: SOURCES,
    },
  });
}

/** A suite carrying only what the gate reads. */
function suite(id: string, measured: MeasuredSet[]): Suite {
  return {
    id,
    recordSurfaces: [{ kind: "unit", scope: id }],
    needs: [TEST_PLATFORM.id],
    units: measured.flatMap((set) => set.units),
    unavailable: [],
    whole: [],
    measured,
    locate: () => undefined,
    command: () => Promise.resolve([]),
  };
}

/**
 * The `--count` the job counting a run's lanes hands the gate: `of` lanes on
 * the tests' platform, each told `words`.
 */
function counted(of: number, ...words: string[]): string[] {
  return [
    "--count",
    JSON.stringify({
      [TEST_PLATFORM.id]: {
        of,
        args: [...words],
      },
    }),
  ];
}

/** A pull request's count. */
const PR = counted(3, "--base", "origin/main", "--scale", "1");

/** The default branch's count. */
const MAIN = counted(30, "--full");

/**
 * A tree holding the source of the member `member`, one file of `lines`
 * statements, and the LCOV covering `covered` of them.
 */
async function workspace(
  member: string,
  lines: number,
  covered: number,
): Promise<{ root: string; lcov: string }> {
  const root = await Deno.makeTempDir({ prefix: "coverage-gate-" });
  const dir = path.join(root, member, "src");
  await Deno.mkdir(dir, { recursive: true });
  const file = path.join(dir, "main.ts");
  const body = Array.from(
    { length: lines },
    (_, at) => `const v${at} = ${at};`,
  );
  await Deno.writeTextFile(file, `${body.join("\n")}\n`);
  const records = body.map((_, at) => `DA:${at + 1},${at < covered ? 1 : 0}`);
  const lcov = `SF:${file}\n${records.join("\n")}\nend_of_record\n`;
  return { root, lcov };
}

/** Every field the gate reads, with one report and no acceptance. */
function gateInput(
  over: Partial<GateInput> & Pick<GateInput, "root" | "gate">,
): GateInput {
  return {
    excused: new Set(),
    reports: new Map(),
    marked: new Set(),
    members: [],
    sources: SOURCES,
    measured: over.members?.map((member) => member.name) ?? [],
    baselines: [],
    nearest: (commits) => Promise.resolve(commits[0]),
    accepted: new Map(),
    testsFailed: false,
    defaultBranch: false,
    ...over,
  };
}

/** What the store answers with: a manifest carrying these baselines. */
function withBaselines(
  coverageBaselines: CoverageBaseline[],
): Promise<ManifestFetch> {
  return Promise.resolve({ manifest: sampleManifest({ coverageBaselines }) });
}

/** A parent whose run has uploaded no coverage figures. */
const NO_RUNS: ParentRuns = {
  firstCoverageAt: () => Promise.resolve(undefined),
};

/** A parent whose push run at `commit` measured the bakery set at `uncoveredLines`. */
function runsMeasuring(commit: string, uncoveredLines: number): ParentRuns {
  return {
    firstCoverageAt: (asked) =>
      Promise.resolve(
        asked === commit
          ? {
            figures: {
              groups: new Map(),
              sets: new Map([[
                "workspace-unit/runtime/bakery",
                uncoveredLines,
              ]]),
              cold: false,
            },
            startedAt: "2026-09-01T00:00:00Z",
          }
          : undefined,
      ),
  };
}

/** A plan that chose the gate of every set `changed` reaches. */
function chosen(
  suites: readonly Suite[],
  changed: ReadonlySet<string>,
): CoverageGateSelection {
  const reached = reachedSets(suites, changed);
  return { sets: reached, reached };
}

/** A set over `member`, and the suites declaring it. */
function bakery(member = "runtime/bakery"): {
  suites: Suite[];
  changed: Set<string>;
} {
  return {
    suites: [suite("workspace-unit", [{
      member,
      reachedBy: [`${member}/`],
      units: [`${member}/one.test.ts`],
    }])],
    changed: new Set([`${member}/src/main.ts`]),
  };
}

/** Writes one lane's report for a set, and answers with the reports map. */
async function reportsFor(
  entries: readonly (readonly [string, string])[],
): Promise<{ dir: string; reports: Map<string, string[]> }> {
  const dir = await Deno.makeTempDir({ prefix: "coverage-reports-" });
  for (const [at, lcov] of entries) {
    const full = path.join(dir, at);
    await Deno.mkdir(path.dirname(full), { recursive: true });
    await Deno.writeTextFile(full, lcov);
  }
  return { dir, reports: (await collectSetReports(dir)).reports };
}

describe("coverage-gate", () => {
  describe("reading the lanes' reports", () => {
    it("joins the reports several lanes wrote for one set", async () => {
      const { reports } = await reportsFor([
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          "a",
        ],
        [
          "lane-3/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          "b",
        ],
      ]);
      expect(reports.get("workspace-unit/runtime__bakery")).toHaveLength(2);
    });

    it("keeps two suites' reports over one member apart", async () => {
      const { reports } = await reportsFor([
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          "a",
        ],
        [
          "lane-1/coverage/lcov/sets/bakery-e2e/runtime__bakery/coverage.lcov",
          "b",
        ],
      ]);
      expect([...reports.keys()].sort()).toEqual([
        "bakery-e2e/runtime__bakery",
        "workspace-unit/runtime__bakery",
      ]);
    });

    it("names a report by the directory the suite wrote it under", async () => {
      // The suite that wrote the directory is the one that names it, so
      // nothing here works a member back out of the name.
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/" +
        "connectors__github/coverage.lcov",
        "a",
      ]]);
      expect([...reports.keys()])
        .toEqual(["workspace-unit/connectors__github"]);
    });

    it("scores a set from the directory its own suite names", async () => {
      const { root, lcov } = await workspace(
        "connectors/github",
        4,
        1,
      );
      const suites = [suite("workspace-unit", [{
        member: "connectors/github",
        reachedBy: ["connectors/github/"],
        units: ["connectors/github/one.test.ts"],
      }])];
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/" +
        "connectors__github/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(
          suites,
          new Set(["connectors/github/src/main.ts"]),
        ),
        reports,
        members: [coverageMember("connectors/github")],
      }));
      expect(report.verdicts[0]?.uncoveredLines).toBe(3);
    });

    it("passes over a report that is not one of a set's", async () => {
      const { reports } = await reportsFor([
        ["lane-1/coverage/lcov/workspace.lcov", "a"],
        ["lane-1/coverage/lcov/sets/deeper/than/expected/coverage.lcov", "b"],
      ]);
      expect([...reports.keys()]).toEqual([]);
    });

    it("refuses a report directory it cannot walk", async () => {
      // An absent directory is a lane that uploaded nothing, which the
      // gate reports. Anything else is a failure worth ending on.
      const dir = await Deno.makeTempDir({ prefix: "coverage-reports-" });
      const file = path.join(dir, "not-a-directory");
      await Deno.writeTextFile(file, "");
      await expect(collectSetReports(file)).rejects.toThrow();
    });

    it("finds nothing where no lane uploaded anything", async () => {
      const dir = await Deno.makeTempDir({ prefix: "coverage-reports-" });
      expect(await collectSetReports(path.join(dir, "gone"))).toEqual({
        reports: new Map(),
        marked: new Set(),
      });
    });
  });

  describe("the baseline walk", () => {
    const baselines: CoverageBaseline[] = [
      {
        suite: "workspace-unit",
        member: "runtime/bakery",
        commit: "newest",
        createdAt: "2026-09-03T00:00:00.000Z",
        uncoveredLines: 5,
      },
      {
        suite: "workspace-unit",
        member: "runtime/bakery",
        commit: "older",
        createdAt: "2026-09-01T00:00:00.000Z",
        uncoveredLines: 9,
      },
      {
        suite: "bakery-e2e",
        member: "runtime/bakery",
        commit: "newest",
        createdAt: "2026-09-03T00:00:00.000Z",
        uncoveredLines: 900,
      },
    ];

    /** The nearest of `held`, in that order, among the ones asked about. */
    const onBranch = (...held: string[]) => (commits: readonly string[]) =>
      Promise.resolve(held.find((commit) => commits.includes(commit)));

    it("takes the one the branch holds most recently", async () => {
      const found = await nearestBaseline(
        baselines,
        "workspace-unit",
        "runtime/bakery",
        onBranch("newest", "older"),
      );
      expect(found?.commit).toBe("newest");
    });

    it("takes a commit the branch holds over one it does not", async () => {
      const found = await nearestBaseline(
        baselines,
        "workspace-unit",
        "runtime/bakery",
        onBranch("older"),
      );
      expect(found?.uncoveredLines).toBe(9);
    });

    it("goes by the branch's history and not by when a run was made", async () => {
      // A re-run of an older commit is created after the run of a newer
      // one. Taking the newer commit is what the branch's own order
      // says, whatever order the runs arrived in.
      const reversed: CoverageBaseline[] = [
        {
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "older",
          createdAt: "2026-09-09T00:00:00.000Z",
          uncoveredLines: 9,
        },
        {
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "newest",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 5,
        },
      ];
      const found = await nearestBaseline(
        reversed,
        "workspace-unit",
        "runtime/bakery",
        onBranch("newest", "older"),
      );
      expect(found?.commit).toBe("newest");
    });

    it("finds nothing where the branch holds none of them", async () => {
      expect(
        await nearestBaseline(
          baselines,
          "workspace-unit",
          "runtime/bakery",
          () => Promise.resolve(undefined),
        ),
      ).toBeUndefined();
    });

    it("never takes another suite's baseline over the same member", async () => {
      const found = await nearestBaseline(
        baselines,
        "bakery-e2e",
        "runtime/bakery",
        onBranch("newest", "older"),
      );
      expect(found?.uncoveredLines).toBe(900);
    });
  });

  describe("the coverage gate", () => {
    it("passes a set that covers as much as the baseline did", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 4,
        }],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("passed");
      expect(report.verdicts[0]?.uncoveredLines).toBe(4);
    });

    it("fails a set that covers less than the baseline did", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(report.ok).toBe(false);
      expect(report.verdicts[0]?.outcome).toBe("rose");
      const lines = gateFindings(report).join("\n");
      expect(lines).toContain("coverage failure rather than a test failure");
      expect(lines).toContain("other uncovered lines of the same package");
      expect(lines).not.toContain("ACCEPT_COVERAGE_DEBT");
    });

    it("accepts a rise the description allows", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        accepted: new Map([["runtime/bakery", 3]]),
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("accepted");
      expect(gateFindings(report).join("\n"))
        .not.toContain("coverage failure");
    });

    it("fails a rise larger than the description allows", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        accepted: new Map([["runtime/bakery", 1]]),
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(report.ok).toBe(false);
      expect(report.verdicts[0]?.outcome).toBe("rose");
    });

    it("reports rather than fails a set with no baseline", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("no-baseline");
    });

    it("reports rather than fails against a tree the branch lacks", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        nearest: () => Promise.resolve(undefined),
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("no-baseline");
    });

    it("reports rather than fails when the run has a failing test", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        testsFailed: true,
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("not-scored");
    });

    it("fails a chosen gate whose report names no line of the member", async () => {
      // An empty report is a lane that measured nothing, so a rise in
      // the set cannot be ruled out.
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        "",
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
      }));
      expect(report.ok).toBe(false);
      expect(report.verdicts[0]?.outcome).toBe("nothing-measured");
      expect(gateFindings(report).join("\n"))
        .toContain("no lane's report measured");
    });

    it("scores a chosen gate's set one of whose reports names no line of the member", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          lcov,
        ],
        [
          "lane-2/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          "",
        ],
      ]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 4,
        }],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("passed");
      expect(report.verdicts[0]?.uncoveredLines).toBe(4);
    });

    it("fails a chosen gate whose report names no line of the member in a run with a failing test", async () => {
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        "",
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        testsFailed: true,
      }));
      expect(report.ok).toBe(false);
      expect(report.verdicts[0]?.outcome).toBe("nothing-measured");
    });

    it("reports rather than fails a gate the plan did not choose", async () => {
      // A gate the plan passed over forced nothing, so nothing measured
      // its set, and a report a lane left for it is not read.
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        "",
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: { sets: [], reached: reachedSets(suites, changed) },
        reports,
        members: [coverageMember("runtime/bakery")],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts.map((verdict) => verdict.outcome))
        .toEqual(["not-chosen"]);
      const lines = gateFindings(report).join("\n");
      expect(lines).toContain("the plan did not choose this gate");
      expect(lines).not.toContain("no lane's report measured");
    });

    it("reports rather than fails a set measured through an excused failure", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        marked: new Set(["workspace-unit/runtime__bakery"]),
        members: [coverageMember("runtime/bakery")],
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("not-scored");
    });

    it("fails an acceptance that names neither a member nor a group", async () => {
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        members: [coverageMember("runtime/bakery")],
        accepted: new Map([["runtime/bakery/src/oven", 3]]),
      }));
      expect(report.ok).toBe(false);
      expect(report.unknownAcceptances).toEqual(["runtime/bakery/src/oven"]);
      expect(gateFindings(report).join("\n"))
        .toContain("nothing would ever consult them");
    });

    it("fails an acceptance naming anything but a workspace member", async () => {
      // A name shaped like a directory the repository-wide figure rolls up
      // to is read by nothing, so it has no effect, and says so.
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        members: [coverageMember("runtime/bakery")],
        accepted: new Map([["tasks", 3], ["runtime/bakery", 4]]),
      }));
      expect(report.ok).toBe(false);
      expect(report.unknownAcceptances).toEqual(["tasks"]);
    });
    it("fails an acceptance naming a member no measured set scores", async () => {
      // A workspace member whose rise nothing gates is read by nothing, so
      // an acceptance naming it has no effect, and says so.
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        members: ["runtime/bakery", "runtime/pantry"].map(coverageMember),
        measured: ["runtime/bakery"],
        accepted: new Map([["runtime/pantry", 3]]),
      }));
      expect(report.ok).toBe(false);
      expect(report.unknownAcceptances).toEqual(["runtime/pantry"]);
    });

    it("fails a chosen gate whose set no lane wrote a report for", async () => {
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        members: [coverageMember("runtime/bakery")],
      }));
      expect(report.ok).toBe(false);
      expect(report.verdicts[0]?.outcome).toBe("no-report");
      expect(gateFindings(report).join("\n"))
        .toContain("no lane's report measured");
    });

    it("fails a chosen gate with no report in a run with a failing test", async () => {
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        members: [coverageMember("runtime/bakery")],
        testsFailed: true,
      }));
      expect(report.ok).toBe(false);
      expect(report.verdicts[0]?.outcome).toBe("no-report");
    });

    it("records a rise in a set the change does not reach, and fails nothing", async () => {
      // A run of every test chooses every gate, and the change reached
      // only one of them; the rest are judged for their records alone.
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const members = ["runtime/bakery", "runtime/cellar"];
      const suites = [suite(
        "workspace-unit",
        members.map((member) => ({
          member,
          reachedBy: [`${member}/`],
          units: [`${member}/one.test.ts`],
        })),
      )];
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/" +
        "coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: {
          sets: reachedSets(suites, new Set(members.map((m) => `${m}/x.ts`))),
          reached: reachedSets(suites, new Set(["runtime/cellar/x.ts"])),
        },
        reports,
        members: members.map(coverageMember),
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(
        report.verdicts.map((verdict) => [verdict.member, verdict.outcome]),
      )
        .toEqual([
          ["runtime/bakery", "rose"],
          ["runtime/cellar", "no-report"],
        ]);
      // The set the change reached had no report, which fails; the rise
      // in the one it did not reach fails nothing.
      expect(report.ok).toBe(false);
      expect(report.verdicts.map((verdict) => verdict.gating))
        .toEqual([false, true]);
      expect(gateFindings(report).join("\n"))
        .toContain("rose; recorded, and fails nothing here");
    });

    it("fails nothing on the default branch, whatever it finds", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([[
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
        lcov,
      ]]);
      const report = await runGate(gateInput({
        root,
        gate: { sets: reachedSets(suites, changed), reached: [] },
        reports,
        members: [coverageMember("runtime/bakery")],
        accepted: new Map([["runtime/pantry", 3]]),
        defaultBranch: true,
        baselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit: "abc",
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 1,
        }],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts[0]?.outcome).toBe("rose");
      expect(report.unknownAcceptances).toEqual(["runtime/pantry"]);
    });

    it("fails nothing for a gate the run excuses as too flaky to judge by", async () => {
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        excused: new Set([
          JSON.stringify([
            "gate",
            "bakery",
            "coverage-gate workspace-unit/runtime/bakery",
          ]),
        ]),
        members: [coverageMember("runtime/bakery")],
      }));
      expect(report.verdicts[0]?.outcome).toBe("no-report");
      expect(report.verdicts[0]?.gating).toBe(false);
      expect(report.ok).toBe(true);
    });

    it("judges only the sets whose gates the plan chose", async () => {
      // A lane may write a report for a member it sampled a few tests
      // from. Its gate was not chosen, so such a report is not one of its
      // numbers.
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/" +
          "coverage.lcov",
          lcov,
        ],
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__cellar/" +
          "coverage.lcov",
          lcov,
        ],
      ]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
      }));
      expect(report.verdicts.map((verdict) => verdict.set))
        .toEqual(["workspace-unit/runtime/bakery"]);
    });

    it("says there is nothing to compare when the change reaches no set", async () => {
      const { root } = await workspace("runtime/bakery", 10, 6);
      const { suites } = bakery();
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, new Set(["docs/README.md"])),
      }));
      expect(report.verdicts).toEqual([]);
      expect(report.ok).toBe(true);
      expect(gateFindings(report).join("\n"))
        .toContain("reaches no measured set");
    });

    it("adds up what several lanes measured for one set", async () => {
      const { root } = await workspace("runtime/bakery", 4, 0);
      const file = path.join(root, "runtime/bakery/src/main.ts");
      // Two lanes ran different halves of the set, so a line either of them
      // covered is covered.
      const first =
        `SF:${file}\nDA:1,1\nDA:2,0\nDA:3,0\nDA:4,0\nend_of_record\n`;
      const second =
        `SF:${file}\nDA:1,0\nDA:2,1\nDA:3,0\nDA:4,0\nend_of_record\n`;
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          first,
        ],
        [
          "lane-2/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          second,
        ],
      ]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
      }));
      expect(report.verdicts[0]?.uncoveredLines).toBe(2);
    });

    it("counts every line Deno's coverage names where each lane's report ends in an open test name", async () => {
      // A test name no record follows says nothing about the next report,
      // whose own record carries no name and so is Deno's.

      const { root } = await workspace("runtime/bakery", 4, 0);
      const file = path.join(root, "runtime/bakery/src/main.ts");
      const { suites, changed } = bakery();
      const { reports } = await reportsFor([
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          `SF:${file}\nDA:1,1\nDA:2,0\nend_of_record\nTN:oven\n`,
        ],
        [
          "lane-2/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          `SF:${file}\nDA:1,1\nDA:3,0\nend_of_record\nTN:oven\n`,
        ],
      ]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, changed),
        reports,
        members: [coverageMember("runtime/bakery")],
        sources: { ...SOURCES, instrumented: (name) => name === "oven" },
      }));
      expect(report.verdicts[0]?.uncoveredLines).toBe(2);
    });
  });

  describe("the figures a parent's run measured", () => {
    /** What `parentRunBaselines()` says, and what it finds. */
    async function reading(commit: string, runs: ParentRuns) {
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      try {
        return {
          found: await parentRunBaselines(commit, runs),
          said: lines.join("\n"),
        };
      } finally {
        console.log = log;
      }
    }

    it("reads them from the run at the parent", async () => {
      const { found, said } = await reading("abc", runsMeasuring("abc", 4));
      expect(found).toEqual([{
        suite: "workspace-unit",
        member: "runtime/bakery",
        commit: "abc",
        createdAt: "2026-09-01T00:00:00Z",
        uncoveredLines: 4,
      }]);
      expect(said).toBe("");
    });

    it("says it read nothing where the parent's run uploaded no figures", async () => {
      // A run whose Status has not shipped yet, and nothing waits for it.

      const { found, said } = await reading("abc", runsMeasuring("def", 4));
      expect(found).toEqual([]);
      expect(said).toContain("parent commit abc");
    });

    it("says why it read nothing where the run cannot be read", async () => {
      const { found, said } = await reading("abc", {
        firstCoverageAt: () => Promise.reject(new Error("rate limited")),
      });
      expect(found).toEqual([]);
      expect(said).toContain("rate limited");
    });
  });

  describe("the records it leaves", () => {
    const members = ["runtime/a", "runtime/b", "runtime/c", "runtime/d"];
    const suites = [suite(
      "workspace-unit",
      members.map((member) => ({
        member,
        reachedBy: [`${member}/`],
        units: [`${member}/one.test.ts`],
      })),
    )];
    const verdict = (
      member: string,
      outcome: SetVerdict["outcome"],
      durationMs?: number,
    ): SetVerdict => ({
      set: `workspace-unit/${member}`,
      member,
      gating: true,
      outcome,
      ...(durationMs === undefined ? {} : { durationMs }),
    });

    it("fails a rise, passes a comparison that found none, and skips an accepted rise", () => {
      const records = gateRecords(suites, members.map(coverageMember), {
        verdicts: [
          verdict("runtime/a", "rose", 3),
          verdict("runtime/b", "passed", 4),
          verdict("runtime/c", "accepted", 5),
          verdict("runtime/d", "no-baseline", 6),
        ],
        unknownAcceptances: [],
        ok: false,
      });
      expect(records.map((record) => [record.test.s, record.outcome]))
        .toEqual([["a", "fail"], ["b", "pass"], ["c", "skip"], ["d", "skip"]]);
      expect(records.map((record) => record.durationMs)).toEqual([3, 4, 5, 6]);
      expect(records[0]?.test).toEqual({
        k: "gate",
        s: "a",
        n: "coverage-gate workspace-unit/runtime/a",
      });
    });

    it("skips a gate that measured nothing or measured through a failure", () => {
      const records = gateRecords(suites, members.map(coverageMember), {
        verdicts: [
          verdict("runtime/a", "no-report", 1),
          verdict("runtime/b", "nothing-measured", 1),
          verdict("runtime/c", "not-scored", 1),
        ],
        unknownAcceptances: [],
        ok: false,
      });
      expect(records.map((record) => record.outcome))
        .toEqual(["skip", "skip", "skip"]);
    });

    it("records nothing for a gate the plan did not choose", () => {
      expect(gateRecords(suites, members.map(coverageMember), {
        verdicts: [verdict("runtime/a", "not-chosen")],
        unknownAcceptances: [],
        ok: true,
      })).toEqual([]);
    });

    it("writes nothing to the process's own spool where the environment it is given names none", async () => {
      // The process's own spool is the one a recording run names, and a
      // fixture's records filed there would read as that run's. Where this
      // process names none, one is named for the case. The scope is the
      // case's own, so records the run itself writes cannot be mistaken
      // for it.

      const named = Deno.env.get("CF_TEST_RECORDS_DIR");
      const spool = named ??
        await Deno.makeTempDir({ prefix: "coverage-gate-spool-" });
      if (named === undefined) Deno.env.set("CF_TEST_RECORDS_DIR", spool);
      try {
        recordInSpool([{
          line: "record",
          test: { k: "gate", s: "coverage-gate-fixture", n: "fixture" },
          outcome: "pass",
          durationMs: 1,
        }], () => undefined);
        const { records } = await readSpool(spool);
        expect(
          records.some((record) => record.test.s === "coverage-gate-fixture"),
        )
          .toBe(false);
      } finally {
        if (named === undefined) {
          Deno.env.delete("CF_TEST_RECORDS_DIR");
          await Deno.remove(spool, { recursive: true });
        }
      }
    });
  });

  describe("asking git what the branch contains", () => {
    const roots: string[] = [];

    // Each fixture here builds a repository of its own, and the largest of
    // them is a megabyte of git objects.
    afterEach(async () => {
      for (const root of roots.splice(0)) {
        await Deno.remove(root, { recursive: true });
      }
    });

    /** A directory for a repository, removed once the case has run. */
    async function temporaryRoot(prefix: string): Promise<string> {
      const root = await Deno.makeTempDir({ prefix });
      roots.push(root);
      return root;
    }

    /**
     * Runs git in `root` under `env`, returning what it wrote to its output
     * stream. The variables given are added to the ones this process holds.
     */
    function gitIn(
      root: string,
      env: Record<string, string> = {},
    ): (...args: string[]) => Promise<string> {
      return async (...args: string[]) => {
        const result = await new Deno.Command("git", {
          args,
          cwd: root,
          env,
          stdout: "piped",
          stderr: "piped",
        }).output();
        return new TextDecoder().decode(result.stdout).trim();
      };
    }

    /** A repository with two commits on one branch and one beside it. */
    async function repository(): Promise<
      { root: string; contained: string; newer: string; apart: string }
    > {
      const root = await temporaryRoot("coverage-gate-git-");
      const git = gitIn(root);
      await git("init", "-q", "-b", "main");
      await git("config", "user.email", "tests@example.com");
      await git("config", "user.name", "Tests");
      await Deno.writeTextFile(path.join(root, "one.txt"), "one");
      await git("add", "-A");
      await git("commit", "-qm", "one");
      const contained = await git("rev-parse", "HEAD");
      await Deno.writeTextFile(path.join(root, "two.txt"), "two");
      await git("add", "-A");
      await git("commit", "-qm", "two");
      const newer = await git("rev-parse", "HEAD");
      await git("checkout", "-q", "-b", "apart");
      await Deno.writeTextFile(path.join(root, "three.txt"), "three");
      await git("add", "-A");
      await git("commit", "-qm", "three");
      const apart = await git("rev-parse", "HEAD");
      await git("checkout", "-q", "main");
      return { root, contained, newer, apart };
    }

    /**
     * A repository whose history is longer than one read of `git rev-list`,
     * with the commits at either end of it. `git fast-import` builds the whole
     * of it in one pass.
     */
    async function longHistory(): Promise<
      { root: string; tip: string; oldest: string }
    > {
      // A commit identifier and the newline after it take 41 bytes, and a
      // pipe holds at most 64 KiB. Four times that leaves the history longer
      // than the read the walk takes plus whatever git buffers behind it.
      const commits = Math.ceil((4 * 64 * 1024) / 41);
      const root = await temporaryRoot("coverage-gate-long-");
      const git = gitIn(root);
      await git("init", "-q", "-b", "main");
      const stream: string[] = [];
      for (let index = 0; index < commits; index++) {
        const message = `commit ${index}`;
        stream.push(
          "commit refs/heads/main",
          `committer Tests <tests@example.com> ${index} +0000`,
          `data ${message.length}`,
          message,
        );
      }
      stream.push("done", "");
      const child = new Deno.Command("git", {
        args: ["fast-import", "--quiet", "--done"],
        cwd: root,
        stdin: "piped",
        stdout: "null",
        stderr: "piped",
      }).spawn();
      const complaints = new Response(child.stderr).text();
      const writer = child.stdin.getWriter();
      await writer.write(new TextEncoder().encode(stream.join("\n")));
      await writer.close();
      const built = await child.status;
      if (!built.success) {
        throw new Error(`git fast-import: ${await complaints}`);
      }
      const length = await git("rev-list", "--count", "HEAD");
      if (length !== String(commits)) {
        throw new Error(`history is ${length} commits, not ${commits}`);
      }
      return {
        root,
        tip: await git("rev-parse", "HEAD"),
        oldest: await git("rev-list", "--max-parents=0", "HEAD"),
      };
    }

    /**
     * A repository holding a commit whose own descendant carries an older
     * date, reachable through a merge, and both of those commits.
     */
    async function datedHistory(): Promise<
      { root: string; ancestor: string; descendant: string }
    > {
      const root = await temporaryRoot("coverage-gate-dates-");
      const git = gitIn(root);
      const at = (when: number) => ({
        GIT_AUTHOR_DATE: `@${when} +0000`,
        GIT_COMMITTER_DATE: `@${when} +0000`,
      });
      const commit = async (name: string, when: number) => {
        await Deno.writeTextFile(path.join(root, `${name}.txt`), name);
        await git("add", "-A");
        await gitIn(root, at(when))("commit", "-qm", name);
        return await git("rev-parse", "HEAD");
      };
      await git("init", "-q", "-b", "main");
      await git("config", "user.email", "tests@example.com");
      await git("config", "user.name", "Tests");
      const ancestor = await commit("one", 500);
      await git("checkout", "-q", "-b", "beside");
      const descendant = await commit("two", 300);
      await git("checkout", "-q", "main");
      await commit("three", 900);
      await gitIn(root, at(1500))(
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "four",
        "beside",
      );
      return { root, ancestor, descendant };
    }

    it("names the parent alone for a commit on the default branch", async () => {
      // A default-branch verdict compares a commit with its parent and with
      // nothing else, neither the commit itself nor anything further back.

      const { root, contained, newer } = await repository();
      expect(await parentCommit(root)).toBe(contained);
      const parent = onlyAt(await parentCommit(root));
      expect(await parent([newer])).toBeUndefined();
      expect(await parent([newer, contained])).toBe(contained);
      const tip = await temporaryRoot("coverage-gate-root-");
      const git = gitIn(tip);
      await git("init", "-q", "-b", "main");
      await git("config", "user.email", "tests@example.com");
      await git("config", "user.name", "Tests");
      await Deno.writeTextFile(path.join(tip, "one.txt"), "one");
      await git("add", "-A");
      await git("commit", "-qm", "one");
      expect(await parentCommit(tip)).toBeUndefined();
      expect(await onlyAt(undefined)([await git("rev-parse", "HEAD")]))
        .toBeUndefined();
    });

    it("names no parent where git runs and cannot name one", async () => {
      const plain = await temporaryRoot("coverage-gate-plain-");
      expect(await parentCommit(plain)).toBeUndefined();
    });

    it("throws where git cannot be started in the root", async () => {
      const root = await temporaryRoot("coverage-gate-closed-");
      await expect(parentCommit(path.join(root, "missing"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      const closed = path.join(root, "closed");
      await Deno.mkdir(closed, { mode: 0o000 });
      try {
        await expect(parentCommit(closed)).rejects.toThrow(
          Deno.errors.PermissionDenied,
        );
      } finally {
        await Deno.chmod(closed, 0o700);
      }
    });

    it("names a commit the tree under test descends from", async () => {
      const { root, contained } = await repository();
      expect(await nearestOnBranch(root)([contained])).toBe(contained);
    });

    it("takes the commit further down the branch's own history", async () => {
      // Both are on the branch, and the newer one is the answer whatever
      // order they are offered in.
      const { root, contained, newer } = await repository();
      expect(await nearestOnBranch(root)([contained, newer])).toBe(newer);
      expect(await nearestOnBranch(root)([newer, contained])).toBe(newer);
    });

    it("takes the commit further down the branch when its date is older", async () => {
      // A merge puts a commit and its own descendant in the list at once,
      // and the descendant here is the older of the two by date.

      const { root, ancestor, descendant } = await datedHistory();
      expect(await nearestOnBranch(root)([ancestor, descendant]))
        .toBe(descendant);
    });

    it("passes over a commit on a branch beside it", async () => {
      const { root, apart, contained } = await repository();
      expect(await nearestOnBranch(root)([apart])).toBeUndefined();
      expect(await nearestOnBranch(root)([apart, contained]))
        .toBe(contained);
    });

    it("names nothing for a commit the checkout does not hold", async () => {
      // A checkout too shallow to answer reports every set as having no
      // baseline rather than failing anything.
      const { root } = await repository();
      expect(await nearestOnBranch(root)(["0".repeat(40)])).toBeUndefined();
    });

    it("names nothing when asked about no commits at all", async () => {
      const { root } = await repository();
      expect(await nearestOnBranch(root)([])).toBeUndefined();
    });

    it("names a commit at the tip of a history longer than one read", async () => {
      // The answer is the first line git writes, and the rest of a history
      // this long is still to come when the walk stops reading. Closing the
      // read is what ends git.

      const { root, tip } = await longHistory();
      expect(await nearestOnBranch(root)([tip])).toBe(tip);
    });

    it("names a commit at the root of a history longer than one read", async () => {
      // The answer is the last identifier git writes, so the walk has to
      // read the list out across every chunk it arrives in.

      const { root, oldest } = await longHistory();
      expect(await nearestOnBranch(root)([oldest])).toBe(oldest);
    });
  });

  describe("running the gate the way the job runs it", () => {
    /**
     * A repository holding one member whose source is `lines` statements,
     * a commit on the branch, and a report covering `covered` of them.
     * `extra` maps each further file the first commit holds to its
     * contents, which no report covers.
     */
    async function job(
      lines: number,
      covered: number,
      extra: Record<string, string> = {},
    ): Promise<
      { root: string; commit: string; reports: string; suites: Suite[] }
    > {
      const root = await Deno.makeTempDir({ prefix: "coverage-gate-job-" });
      await Deno.mkdir(path.join(root, ALIASES));
      const member = "runtime/bakery";
      const dir = path.join(root, member, "src");
      await Deno.mkdir(dir, { recursive: true });
      const file = path.join(dir, "main.ts");
      const body = Array.from(
        { length: lines },
        (_, at) => `const v${at} = ${at};`,
      );
      await Deno.writeTextFile(file, `${body.join("\n")}\n`);
      for (const [at, content] of Object.entries(extra)) {
        await Deno.mkdir(path.dirname(path.join(root, at)), {
          recursive: true,
        });
        await Deno.writeTextFile(path.join(root, at), content);
      }
      const git = async (...args: string[]) => {
        const result = await new Deno.Command("git", {
          args,
          cwd: root,
          stdout: "piped",
          stderr: "piped",
        }).output();
        return new TextDecoder().decode(result.stdout).trim();
      };
      await git("init", "-q", "-b", "main");
      await git("config", "user.email", "tests@example.com");
      await git("config", "user.name", "Tests");
      await git("add", "-A");
      await git("commit", "-qm", "one");
      const commit = await git("rev-parse", "HEAD");
      // The change the gate measures: a second commit touching the
      // member's tree, which is what reaches its set. A test file, so
      // that what the member is scored over does not move with it.
      await Deno.writeTextFile(
        path.join(root, member, "one.test.ts"),
        "// the change under test\n",
      );
      await git("add", "-A");
      await git("commit", "-qm", "two");

      const records = body.map((_, at) =>
        `DA:${at + 1},${at < covered ? 1 : 0}`
      );
      const reports = path.join(root, "artifacts");
      const at = path.join(
        reports,
        "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery",
      );
      await Deno.mkdir(at, { recursive: true });
      await Deno.writeTextFile(
        path.join(at, "coverage.lcov"),
        `SF:${file}\n${records.join("\n")}\nend_of_record\n`,
      );
      const unit = suite("workspace-unit", [{
        member,
        reachedBy: [`${member}/`],
        units: [`${member}/one.test.ts`],
      }]);
      // The set's one unit is the file the change edited, so it runs
      // whatever else is chosen, and choosing the gate over it costs the
      // plan nothing.
      return {
        root,
        commit,
        reports,
        suites: [unit, coverageGateSuite([unit], [coverageMember(member)])],
      };
    }

    it("passes, and says what it compared", async () => {
      const { root, commit, reports, suites } = await job(10, 6);
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      let status: number;
      try {
        status = await main(
          [...counted(1, "--base", "HEAD~1"), "--reports", reports],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            manifest: () =>
              withBaselines([{
                suite: "workspace-unit",
                member: "runtime/bakery",
                commit,
                createdAt: "2026-09-01T00:00:00.000Z",
                uncoveredLines: 4,
              }]),
          },
        );
      } finally {
        console.log = log;
      }
      expect(status).toBe(0);
      const said = lines.join("\n");
      expect(said).toContain("workspace-unit/runtime/bakery");
      expect(said).toContain("no rise");
    });

    it("judges every platform's chosen gates, each planned from its own words, at the lanes' moment", async () => {
      const { root, commit, reports, suites } = await job(10, 6);
      const kiln = platform("kiln", "the kiln's runners", "nightly");
      const fired = {
        ...suite("kiln-unit", [{
          member: "runtime/bakery",
          units: ["runtime/bakery/fire.test.ts"],
          reachedBy: [],
        }]),
        needs: [kiln.id],
      };
      const asked: string[] = [];
      const said = async (kilnWords: string[]) => {
        const lines: string[] = [];
        const log = console.log;
        console.log = (line: string) => lines.push(line);
        try {
          const status = await main([
            "--count",
            JSON.stringify({
              [TEST_PLATFORM.id]: {
                of: 1,
                args: ["--base", "HEAD~1"],
              },
              kiln: { of: 1, args: [...kilnWords] },
            }),
            "--reports",
            reports,
          ], {
            root,
            env: () => undefined,
            repository: {
              ...bakeryRepository([
                suites[0]!,
                fired,
                coverageGateSuite([suites[0]!, fired], [
                  coverageMember("runtime/bakery"),
                ]),
              ]),
              capabilities: new Map([
                [TEST_PLATFORM.id, TEST_PLATFORM],
                [kiln.id, kiln],
              ]),
            },
            manifest: ({ at }) => {
              asked.push(at);
              return withBaselines([{
                suite: "workspace-unit",
                member: "runtime/bakery",
                commit,
                createdAt: "2026-09-01T00:00:00.000Z",
                uncoveredLines: 4,
              }]);
            },
          });
          return { status, lines: lines.join("\n") };
        } finally {
          console.log = log;
        }
      };
      // The kiln run whole, as only the nightly run runs it, chooses its
      // gate, and a pull request's run of it that reaches nothing and
      // chooses nothing by score does not.
      const whole = await said([
        "--base",
        "HEAD~1",
        "--full",
        "--at",
        "2026-09-02T00:00:00.000Z",
      ]);
      expect(whole.lines).toContain("workspace-unit/runtime/bakery");
      expect(whole.lines).toContain("kiln-unit/runtime/bakery");
      const idle = await said(["--base", "HEAD~1", "--scale", "0"]);
      expect(idle.status).toBe(0);
      expect(idle.lines).toContain("workspace-unit/runtime/bakery");
      expect(idle.lines).not.toContain("kiln-unit/runtime/bakery");
      expect(asked[0]).toBe("2026-09-02T00:00:00.000Z");
      expect(asked[1]).not.toBe("2026-09-02T00:00:00.000Z");
    });

    it("judges only the gates the plan the lanes were handed chose", async () => {
      // The set also holds a unit the change does not reach, which runs only
      // where the gate is chosen. At a scale of nothing the plan chooses
      // nothing by score, so it chooses no gate and there is nothing to
      // compare; at a scale of one it chooses the gate.
      const { root, commit, reports, suites } = await job(10, 6);
      const other = "runtime/bakery/two.test.ts";
      await Deno.writeTextFile(path.join(root, other), "// another\n");
      const unit = suite("workspace-unit", [{
        member: "runtime/bakery",
        reachedBy: ["runtime/bakery/"],
        units: [...suites[0]!.units, other],
      }]);
      const topology = [
        unit,
        coverageGateSuite([unit], [coverageMember("runtime/bakery")]),
      ];
      const manifest = sampleManifest({
        coverageBaselines: [{
          suite: "workspace-unit",
          member: "runtime/bakery",
          commit,
          createdAt: "2026-09-01T00:00:00.000Z",
          uncoveredLines: 4,
        }],
        entries: [
          sampleEntry({ k: "unit", s: "workspace-unit", n: "two" }, {
            suite: "workspace-unit",
            unit: other,
            cost: 10,
          }),
        ],
      });
      const said = async (...extra: string[]) => {
        const lines: string[] = [];
        const log = console.log;
        console.log = (line: string) => lines.push(line);
        try {
          const status = await main(
            [...counted(1, "--base", "HEAD~1", ...extra), "--reports", reports],
            {
              root,
              env: () => undefined,
              repository: bakeryRepository(topology),
              manifest: () => Promise.resolve({ manifest }),
            },
          );
          return { status, lines: lines.join("\n") };
        } finally {
          console.log = log;
        }
      };
      const none = await said("--scale", "0");
      expect(none.status).toBe(0);
      expect(none.lines).not.toContain("no rise");
      const chosen = await said("--scale", "1");
      expect(chosen.status).toBe(0);
      expect(chosen.lines).toContain("no rise");
    });

    it("counts a set's lines over the members the repository names", async () => {
      // The bakery's report covers every line of its own source, and a
      // directory nested inside it holds three lines no report covers.
      // Named as a member of its own, those lines are its own rather than
      // the bakery's; left unnamed, they are the bakery's, and a rise.

      const { root, commit, reports, suites } = await job(10, 10, {
        "runtime/bakery/cellar/src/main.ts":
          "const a = 1;\nconst b = 2;\nconst c = 3;\n",
      });
      const gate = async (members: string[]) => {
        const lines: string[] = [];
        const log = console.log;
        console.log = (line: string) => lines.push(line);
        try {
          const status = await main(
            [...counted(1, "--base", "HEAD~1"), "--reports", reports],
            {
              root,
              env: () => undefined,
              repository: bakeryRepository(suites, members),
              manifest: () =>
                withBaselines([{
                  suite: "workspace-unit",
                  member: "runtime/bakery",
                  commit,
                  createdAt: "2026-09-01T00:00:00.000Z",
                  uncoveredLines: 0,
                }]),
            },
          );
          return { status, said: lines.join("\n") };
        } finally {
          console.log = log;
        }
      };
      const nested = await gate(["runtime/bakery", "runtime/bakery/cellar"]);
      expect(nested.status).toBe(0);
      expect(nested.said).toContain("no rise");
      const flat = await gate(["runtime/bakery"]);
      expect(flat.status).toBe(1);
      expect(flat.said).toContain(
        "coverage failure rather than a test failure",
      );
    });

    it("fails a rise, and asks for tests", async () => {
      const { root, commit, reports, suites } = await job(10, 6);
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      let status: number;
      try {
        status = await main(
          [...counted(1, "--base", "HEAD~1"), "--reports", reports],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            manifest: () =>
              withBaselines([{
                suite: "workspace-unit",
                member: "runtime/bakery",
                commit,
                createdAt: "2026-09-01T00:00:00.000Z",
                uncoveredLines: 1,
              }]),
          },
        );
      } finally {
        console.log = log;
      }
      expect(status).toBe(1);
      expect(lines.join("\n"))
        .toContain("coverage failure rather than a test failure");
      expect(lines.join("\n")).not.toContain("ACCEPT_COVERAGE_DEBT");
    });

    it("takes the acceptance from the description", async () => {
      const { root, commit, reports, suites } = await job(10, 6);
      const log = console.log;
      console.log = () => {};
      let status: number;
      try {
        status = await main(
          [
            ...counted(1, "--base", "HEAD~1"),
            "--reports",
            reports,
            "--body",
            "ACCEPT_COVERAGE_DEBT: runtime/bakery +3 lines",
          ],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            manifest: () =>
              withBaselines([{
                suite: "workspace-unit",
                member: "runtime/bakery",
                commit,
                createdAt: "2026-09-01T00:00:00.000Z",
                uncoveredLines: 1,
              }]),
          },
        );
      } finally {
        console.log = log;
      }
      expect(status).toBe(0);
    });

    it("stops on a marker it cannot read", async () => {
      const { root, reports, suites } = await job(10, 6);
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      let status: number;
      try {
        status = await main(
          [
            ...counted(1, "--base", "HEAD~1"),
            "--reports",
            reports,
            "--body",
            "ACCEPT_COVERAGE_DEBT: runtime/bakery 3 lines",
          ],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            manifest: () => withBaselines([]),
          },
        );
      } finally {
        console.log = log;
      }
      expect(status).toBe(1);
      expect(lines.join("\n")).toContain("ACCEPT_COVERAGE_DEBT");
    });

    it("writes what it says into the job's summary", async () => {
      const { root, reports, suites } = await job(10, 6);
      const summary = await Deno.makeTempFile({ prefix: "step-summary-" });
      const before = Deno.env.get("GITHUB_STEP_SUMMARY");
      Deno.env.set("GITHUB_STEP_SUMMARY", summary);
      const log = console.log;
      console.log = () => {};
      try {
        await main([...counted(1, "--base", "HEAD~1"), "--reports", reports], {
          root,
          env: () => undefined,
          repository: bakeryRepository(suites),
          manifest: () => withBaselines([]),
        });
      } finally {
        console.log = log;
        if (before === undefined) Deno.env.delete("GITHUB_STEP_SUMMARY");
        else Deno.env.set("GITHUB_STEP_SUMMARY", before);
      }
      expect(await Deno.readTextFile(summary))
        .toContain("workspace-unit/runtime/bakery");
      await Deno.remove(summary);
    });

    it("records each gate it judged into the spool it is given", async () => {
      const { root, commit, reports, suites } = await job(10, 6);
      const spool = await Deno.makeTempDir({ prefix: "coverage-gate-spool-" });
      const log = console.log;
      console.log = () => {};
      try {
        await main([...counted(1, "--base", "HEAD~1"), "--reports", reports], {
          root,
          repository: bakeryRepository(suites),
          manifest: () =>
            withBaselines([{
              suite: "workspace-unit",
              member: "runtime/bakery",
              commit,
              createdAt: "2026-09-01T00:00:00.000Z",
              uncoveredLines: 1,
            }]),
          env: (name) => name === "CF_TEST_RECORDS_DIR" ? spool : undefined,
        });
      } finally {
        console.log = log;
      }
      const records = (await readSpool(spool)).records;
      await Deno.remove(spool, { recursive: true });
      expect(records.map((record) => [record.test, record.outcome])).toEqual([[
        {
          k: "gate",
          s: "bakery",
          n: "coverage-gate workspace-unit/runtime/bakery",
        },
        "fail",
      ]]);
    });

    it("refuses on a pull request where the store cannot be read", async () => {
      // The lanes refused to pack without the manifest, so which gates
      // they would have chosen cannot be worked out here either.
      const { root, reports, suites } = await job(10, 6);
      const log = console.log;
      console.log = () => {};
      let status: number;
      try {
        status = await main([
          ...counted(1, "--base", "HEAD~1"),
          "--reports",
          reports,
        ], {
          root,
          env: () => undefined,
          repository: bakeryRepository(suites),
          manifest: () =>
            Promise.resolve({ unreachable: true, absent: "the store is down" }),
        });
      } finally {
        console.log = log;
      }
      expect(status).toBe(1);
    });

    it("judges every gate on the default branch, and fails for none", async () => {
      const { root, commit, reports, suites } = await job(10, 6);
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      let status: number;
      try {
        status = await main(
          [...counted(1, "--full"), "--default-branch", "--reports", reports],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            parentRuns: NO_RUNS,
            manifest: () =>
              withBaselines([{
                suite: "workspace-unit",
                member: "runtime/bakery",
                commit,
                createdAt: "2026-09-01T00:00:00.000Z",
                uncoveredLines: 1,
              }]),
          },
        );
      } finally {
        console.log = log;
      }
      expect(status).toBe(0);
      expect(lines.join("\n")).toContain("rose; recorded, and fails nothing");
    });

    it("judges every gate on the default branch whatever its marker says", async () => {
      // The default branch has no change for an unreadable marker to stop,
      // so it judges the gates as though nothing were accepted.
      const { root, reports, suites } = await job(10, 6);
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      let status: number;
      try {
        status = await main(
          [
            ...counted(1, "--full"),
            "--default-branch",
            "--reports",
            reports,
            "--body",
            "ACCEPT_COVERAGE_DEBT: runtime/bakery 3 lines",
          ],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            manifest: () =>
              Promise.resolve({
                unreachable: true,
                absent: "the store is down",
              }),
            parentRuns: NO_RUNS,
          },
        );
      } finally {
        console.log = log;
      }
      expect(status).toBe(0);
      const text = lines.join("\n");
      expect(text).toContain("ACCEPT_COVERAGE_DEBT");
      expect(text).toContain("no baseline on the default branch yet");
    });

    it("compares the default branch against its parent's own run", async () => {
      // The manifest carries no figure at the parent, as it usually does
      // not for hours after the parent's run, and the parent's run measured
      // one.

      const { root, commit, reports, suites } = await job(10, 6);
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      try {
        await main(
          [...counted(1, "--full"), "--default-branch", "--reports", reports],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            manifest: () => withBaselines([]),
            parentRuns: runsMeasuring(commit, 1),
          },
        );
      } finally {
        console.log = log;
      }
      expect(lines.join("\n")).toContain("rose; recorded, and fails nothing");
    });

    it("prefers the parent's own run over the manifest at the parent", async () => {
      // Both hold the parent, and disagree: the run's 1 makes this run's 4 a
      // rise, where the manifest's 9 would have passed it.

      const { root, commit, reports, suites } = await job(10, 6);
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      try {
        await main(
          [...counted(1, "--full"), "--default-branch", "--reports", reports],
          {
            root,
            env: () => undefined,
            repository: bakeryRepository(suites),
            manifest: () =>
              withBaselines([{
                suite: "workspace-unit",
                member: "runtime/bakery",
                commit,
                createdAt: "2026-09-01T00:00:00.000Z",
                uncoveredLines: 9,
              }]),
            parentRuns: runsMeasuring(commit, 1),
          },
        );
      } finally {
        console.log = log;
      }
      expect(lines.join("\n")).toContain("rose; recorded, and fails nothing");
    });

    it("never reads the parent's run for a pull request", async () => {
      const { root, reports, suites } = await job(10, 6);
      const asked: string[] = [];
      const log = console.log;
      console.log = () => {};
      try {
        await main([...counted(1, "--base", "HEAD~1"), "--reports", reports], {
          root,
          env: () => undefined,
          repository: bakeryRepository(suites),
          manifest: () => withBaselines([]),
          parentRuns: {
            firstCoverageAt: (commit) => {
              asked.push(commit);
              return Promise.resolve(undefined);
            },
          },
        });
      } finally {
        console.log = log;
      }
      expect(asked).toEqual([]);
    });

    it("refuses a command line it cannot read", async () => {
      const { root } = await job(10, 6);
      const error = console.error;
      console.error = () => {};
      try {
        expect(
          await main([], {
            root,
            env: () => undefined,
            repository: bakeryRepository([]),
            manifest: () => withBaselines([]),
          }),
        ).toBe(2);
      } finally {
        console.error = error;
      }
    });

    it("refuses a count naming other platforms than the suites run on", async () => {
      // Judging nothing would pass, and a gate of a platform the count
      // leaves out would go unjudged.
      const { root, suites } = await job(10, 6);
      const lane = { of: 1, args: ["--base", "HEAD~1"] };
      const told: string[] = [];
      const error = console.error;
      console.error = (line: string) => told.push(line);
      try {
        for (
          const count of [{}, {
            [TEST_PLATFORM.id]: lane,
            kiln: lane,
          }]
        ) {
          expect(
            await main(["--count", JSON.stringify(count)], {
              root,
              env: () => undefined,
              repository: bakeryRepository(suites),
              manifest: () => withBaselines([]),
            }),
          ).toBe(2);
        }
      } finally {
        console.error = error;
      }
      expect(told).toEqual([
        "coverage-gate: the count names the platforms none, and the suites " +
        `run on ${TEST_PLATFORM.id}`,
        `coverage-gate: the count names the platforms ` +
        `${[TEST_PLATFORM.id, "kiln"].sort().join(", ")}, and the suites ` +
        `run on ${TEST_PLATFORM.id}`,
      ]);
    });

    describe("the pull-request comment", () => {
      /**
       * Runs the gate over `job(10, 6)`, held to a baseline of `baseline`
       * uncovered lines, with `extra` on its command line. Returns its
       * status and the comment file, or undefined where it wrote none.
       */
      async function comment(
        baseline: number,
        extra: readonly string[],
      ): Promise<{ status: number; written: unknown }> {
        const { root, commit, reports, suites } = await job(10, 6);
        const log = console.log;
        console.log = () => {};
        let status: number;
        try {
          status = await main(
            [...counted(1, "--base", "HEAD~1"), "--reports", reports, ...extra],
            {
              root,
              env: () => undefined,
              repository: bakeryRepository(suites),
              manifest: () =>
                withBaselines([{
                  suite: "workspace-unit",
                  member: "runtime/bakery",
                  commit,
                  createdAt: "2026-09-01T00:00:00.000Z",
                  uncoveredLines: baseline,
                }]),
            },
          );
        } finally {
          console.log = log;
        }
        const at = path.join(root, "coverage-comment.json");
        let written: unknown;
        try {
          written = JSON.parse(await Deno.readTextFile(at));
        } catch (error) {
          if (!(error instanceof Deno.errors.NotFound)) throw error;
        }
        return { status, written };
      }

      /** The body of a comment the gate wrote. */
      function bodyOf(written: unknown): string {
        if (
          typeof written !== "object" || written === null ||
          !("body" in written) || typeof written.body !== "string"
        ) {
          throw new Error("The gate wrote a comment with no body.");
        }
        return written.body;
      }

      const asked = ["--comment", "coverage-comment.json", "--pr", "4211"];

      it("writes the report as a regressed comment when the gate fails", async () => {
        const { status, written } = await comment(1, asked);
        expect(status).toBe(1);
        expect(written).toMatchObject({ prNumber: 4211, state: "regressed" });
        const body = bodyOf(written);
        expect(
          body.startsWith(`${COVERAGE_SUGGESTION_MARKER}\n## Coverage gate\n`),
        )
          .toBe(true);
        expect(body).toContain(
          "| workspace-unit/runtime/bakery | 1 | 4 | +3 | rose |",
        );
        expect(body).toContain("other uncovered lines of the same package");
      });

      it("writes a collapsed resolved comment when the gate passes", async () => {
        const { status, written } = await comment(4, asked);
        expect(status).toBe(0);
        expect(written).toMatchObject({ prNumber: 4211, state: "resolved" });
        const body = bodyOf(written);
        expect(body.startsWith(`${COVERAGE_SUGGESTION_MARKER}\n<details>\n`))
          .toBe(true);
        expect(body).toContain(
          "The coverage gate in the <strong>Status</strong> job passes.",
        );
        expect(body).toContain(
          "| workspace-unit/runtime/bakery | 4 | 4 | +0 | no rise |",
        );
        expect(body.trimEnd().endsWith("</details>")).toBe(true);
      });

      it("writes a regressed comment when it cannot read an acceptance", async () => {
        const { status, written } = await comment(4, [
          ...asked,
          "--body",
          "ACCEPT_COVERAGE_DEBT: runtime/bakery 3 lines",
        ]);
        expect(status).toBe(1);
        expect(written).toMatchObject({ prNumber: 4211, state: "regressed" });
        expect(bodyOf(written))
          .toContain("Invalid ACCEPT_COVERAGE_DEBT acceptance");
      });

      it("leaves the comment as it was when the run's tests failed", async () => {
        // The gate scored nothing, so a pass would claim a rise it never
        // looked at had gone away.
        const { status, written } = await comment(1, [
          ...asked,
          "--tests-failed",
        ]);
        expect(status).toBe(0);
        expect(written).toBeUndefined();
      });

      it("still writes a failure it found in a run whose tests failed", async () => {
        const { status, written } = await comment(4, [
          ...asked,
          "--tests-failed",
          "--body",
          "ACCEPT_COVERAGE_DEBT: runtime/bakery 3 lines",
        ]);
        expect(status).toBe(1);
        expect(written).toMatchObject({ state: "regressed" });
      });

      it("writes no comment where none was asked for", async () => {
        const { status, written } = await comment(1, []);
        expect(status).toBe(1);
        expect(written).toBeUndefined();
      });
    });
  });

  describe("the gate's command line", () => {
    it("returns 2, and says its usage, where it cannot read the line", async () => {
      // The line is refused before the store or the working tree is read,
      // so neither the repository's own store, which reads a manifest where
      // none is given, nor a tree at the root is reached.

      const said: string[] = [];
      const error = console.error;
      console.error = (line: string) => said.push(line);
      try {
        expect(
          await main(["--base"], {
            repository: bakeryRepository([]),
            root: "/nonexistent",
            env: () => undefined,
          }),
        ).toBe(2);
      } finally {
        console.error = error;
      }
      expect(said.join("\n")).toContain("usage: coverage-gate --count <json>");
    });

    it("refuses a command line with no count", () => {
      // Without one nothing says what any lane was told, and a pull
      // request's base is among it.
      expect(parseGateArgs([], "/tmp/root")).toBeUndefined();
    });

    it("defaults to the artifact directory and a passing run", () => {
      const options = parseGateArgs(PR, "/tmp/root");
      expect(options?.reports).toBe("coverage-artifacts");
      expect(options?.testsFailed).toBe(false);
      expect(options?.body).toBe("");
    });

    it("takes the reports, the body, and the failure flag", () => {
      const options = parseGateArgs([
        ...PR,
        "--reports",
        "downloaded",
        "--body",
        "ACCEPT_COVERAGE_DEBT: runtime/bakery +3 lines",
        "--tests-failed",
      ], "/tmp/root");
      expect(options?.reports).toBe("downloaded");
      expect(options?.body).toContain("ACCEPT_COVERAGE_DEBT");
      expect(options?.testsFailed).toBe(true);
    });

    it("takes the comment file and the pull request it is for", () => {
      expect(
        parseGateArgs([
          ...PR,
          "--comment",
          "coverage-comment.json",
          "--pr",
          "4211",
        ], "/tmp/root")?.comment,
      ).toEqual({ path: "coverage-comment.json", prNumber: 4211 });
      expect(parseGateArgs(PR, "/tmp/root")?.comment)
        .toBeUndefined();
    });

    it("refuses a comment file without a pull request, and the reverse", () => {
      expect(
        parseGateArgs(
          [...PR, "--comment", "coverage-comment.json"],
          "/tmp/root",
        ),
      ).toBeUndefined();
      expect(
        parseGateArgs([...PR, "--pr", "4211"], "/tmp/root"),
      ).toBeUndefined();
    });

    it("refuses a pull request that is not a positive whole number", () => {
      for (const pr of ["0", "-3", "1.5", "12a", ""]) {
        expect(
          parseGateArgs([
            ...PR,
            "--comment",
            "coverage-comment.json",
            "--pr",
            pr,
          ], "/tmp/root"),
        ).toBeUndefined();
      }
    });

    it("takes each platform's count and the words its lanes were handed", () => {
      const count = {
        [TEST_PLATFORM.id]: {
          of: 7,
          args: [
            "--base",
            "b",
            "--scale",
            "2.5",
          ],
        },
        kiln: { of: 0, args: ["--base", "b"] },
      };
      const options = parseGateArgs(
        ["--count", JSON.stringify(count)],
        "/tmp/root",
      );
      // A platform counted at no lane is packed into the one it counted.
      expect(options?.lanes).toEqual(
        new Map([
          [
            TEST_PLATFORM.id,
            expect.objectContaining({
              of: 7,
              platform: TEST_PLATFORM.id,
              base: "b",
              scale: 2.5,
              full: false,
            }),
          ],
          [
            "kiln",
            expect.objectContaining({ of: 1, platform: "kiln", base: "b" }),
          ],
        ]),
      );
    });

    it("refuses a count it cannot read, or words a lane would refuse", () => {
      const refused = (count: unknown) =>
        expect(
          parseGateArgs(["--count", JSON.stringify(count)], "/tmp/root"),
        ).toBeUndefined();
      const words = ["--base", "b"];
      expect(parseGateArgs(["--count", "{"], "/tmp/root")).toBeUndefined();
      refused(null);
      refused([]);
      refused({ [TEST_PLATFORM.id]: [] });
      refused({ [TEST_PLATFORM.id]: { of: 1, args: words.join(" ") } });
      refused({ [TEST_PLATFORM.id]: { of: -1, args: words } });
      refused({ [TEST_PLATFORM.id]: { of: 1.5, args: words } });
      refused({ [TEST_PLATFORM.id]: { args: words } });
      refused({ [TEST_PLATFORM.id]: { of: 1, args: [...words, 3] } });
      // The count names each platform once, as the key its words are under.
      refused({ kiln: { of: 1, args: ["--platform", "kiln", ...words] } });
      // A full run chooses nothing by score, so nothing would honor it.
      refused({
        [TEST_PLATFORM.id]: {
          of: 1,
          args: [...words, "--full", "--scale", "2"],
        },
      });
    });

    it("takes a lane run in part only in the default branch's count", () => {
      // A pull request's run runs nothing whole that it ran in part, so a
      // count saying so is one from some other run.
      const partial = counted(
        1,
        "--base",
        "parent",
        "--scale",
        "1",
        "--partial",
      );
      expect(parseGateArgs(partial, "/tmp/root")).toBeUndefined();
      expect(
        parseGateArgs([...partial, "--default-branch"], "/tmp/root")?.lanes
          .get(TEST_PLATFORM.id)?.partial,
      ).toBe(true);
    });

    it("takes a run of every test, on a pull request or the default branch", () => {
      expect(
        parseGateArgs(
          counted(1, "--base", "origin/main", "--full"),
          "/tmp/root",
        ),
      ).toMatchObject({ defaultBranch: false });
      expect(
        parseGateArgs([...MAIN, "--default-branch"], "/tmp/root"),
      ).toMatchObject({ defaultBranch: true });
      // A platform the default branch runs as a pull request would names the
      // change it measures.
      expect(
        parseGateArgs([
          ...counted(1, "--base", "parent", "--scale", "1"),
          "--default-branch",
        ], "/tmp/root"),
      ).toMatchObject({ defaultBranch: true });
    });

    it("refuses a pull request with no base, and the default branch with one over every test", () => {
      // A pull request's run, and the default branch's run of a platform it
      // runs whole, are each a count from some other run with the base the
      // other way.
      expect(parseGateArgs(MAIN, "/tmp/root")).toBeUndefined();
      expect(
        parseGateArgs(
          [
            ...counted(1, "--base", "origin/main", "--full"),
            "--default-branch",
          ],
          "/tmp/root",
        ),
      ).toBeUndefined();
      expect(
        parseGateArgs(
          [...counted(1, "--scale", "1"), "--default-branch"],
          "/tmp/root",
        ),
      ).toBeUndefined();
      expect(
        parseGateArgs([
          ...MAIN,
          "--default-branch",
          "--comment",
          "coverage-comment.json",
          "--pr",
          "4211",
        ], "/tmp/root"),
      ).toBeUndefined();
    });

    it("refuses a flag it does not know, and one with no value", () => {
      expect(parseGateArgs(["--nonsense", "x"], "/tmp/root")).toBeUndefined();
      expect(parseGateArgs(["--count"], "/tmp/root")).toBeUndefined();
    });
  });

  describe("two sets over one member", () => {
    it("accepts both sets over one member from one marker", async () => {
      const { root, lcov } = await workspace("runtime/bakery", 10, 6);
      const member = "runtime/bakery";
      const suites = [
        suite("workspace-unit", [{
          member,
          reachedBy: [`${member}/`],
          units: [`${member}/one.test.ts`],
        }]),
        suite("bakery-e2e", [{
          member,
          reachedBy: [`${member}/`],
          units: [`${member}/two.test.ts`],
        }]),
      ];
      const { reports } = await reportsFor([
        [
          "lane-1/coverage/lcov/sets/workspace-unit/runtime__bakery/coverage.lcov",
          lcov,
        ],
        [
          "lane-1/coverage/lcov/sets/bakery-e2e/runtime__bakery/coverage.lcov",
          lcov,
        ],
      ]);
      const report = await runGate(gateInput({
        root,
        gate: chosen(suites, new Set([`${member}/src/main.ts`])),
        reports,
        members: [coverageMember(member)],
        accepted: new Map([[member, 3]]),
        baselines: [
          {
            suite: "workspace-unit",
            member,
            commit: "abc",
            createdAt: "2026-09-01T00:00:00.000Z",
            uncoveredLines: 3,
          },
          {
            suite: "bakery-e2e",
            member,
            commit: "abc",
            createdAt: "2026-09-01T00:00:00.000Z",
            uncoveredLines: 1,
          },
        ],
      }));
      expect(report.ok).toBe(true);
      expect(report.verdicts.map((verdict) => verdict.outcome))
        .toEqual(["accepted", "accepted"]);
    });
  });
});
