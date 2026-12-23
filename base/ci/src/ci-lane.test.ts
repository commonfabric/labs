import { expect } from "@std/expect";
import { exists } from "@std/fs";
import { parse as parseJsonc } from "@std/jsonc";
import { basename, fromFileUrl, relative, resolve } from "@std/path";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { shuffleNotice } from "@commonfabric/test-support/shuffle";
import {
  isLaneMeasurement,
  parseSkipList,
  type RegisteredLine,
  type ResultLine,
  RESULTS_PREFIX,
  RESULTS_SUFFIX,
  type ResultsDeclaration,
  SKIP_LIST_VARIABLE,
  type TestIdentity,
  testIdentityKey,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import { maxOf } from "@commonfabric/collections/math";
import {
  type Capability,
  CAPABILITY_LOG_TAIL_LINES,
  COMMON_CAPABILITIES,
  exported,
  platform,
} from "./ci-capabilities.ts";
import { capabilitiesBySuite, wholeUnits } from "./test-topology.ts";

import {
  accountFor,
  addLaneResults,
  ANNOTATED_FAILURES,
  annotateLaneFailures,
  annotateNotRun,
  batchCoverage,
  batchesOf,
  batchRepeats,
  changedFiles,
  convertCoverage,
  COVERAGE_FAILURE_MARKER,
  COVERAGE_INCOMPARABLE_FILE,
  COVERAGE_PROFILE_SUFFIX,
  COVERAGE_REPORT_DIR,
  COVERAGE_REPORT_FILE,
  describeAccounting,
  describeCapabilityLogs,
  describeConflicts,
  describeCoverage,
  describePlan,
  describeWithheld,
  errorAnnotation,
  type Execution,
  gainedSince,
  landedFiles,
  LANE_CAPABILITIES_OUTPUT,
  type LaneDeps,
  type LaneExit,
  type LaneOptions,
  lanePlan,
  LaneStop,
  main,
  manifestMoment,
  markMeasuredFailures,
  measuredSetOfReport,
  type Missed,
  parseLaneArgs,
  planOver,
  repeatSettled,
  reportLane,
  requestedRun,
  rerunCommands,
  rerunFailures,
  runBatch,
  runInvocation,
  runLane as runLaneAsked,
  runLanes,
  RUNNER_REPORT_DIR,
  shapeOf,
  spoolRecords,
  stopOnSignals,
  unitsForRun,
  unsettled,
} from "./ci-lane.ts";
import {
  batchMeasurement,
  type BatchMeasurementKind,
  batchMeasurementName,
  excusedMeasurement,
  hooksMeasurementName,
  type LaneMeasurementKind,
  laneMeasurementName,
  MEASURED_BATCH_SUFFIX,
  PARTIAL_MEASUREMENT_NAME,
  RERUN_MEASUREMENT_NAME,
} from "./lane-measurement.ts";
import {
  census,
  pricedForRun,
  type PricedManifest,
  standIn,
} from "./test-selection/census.ts";
import type { CoverageGateSelection } from "./test-selection/coverage.ts";
import type { CheckoutState } from "./clean-tree.ts";
import { coverageGateSuite } from "./test-topology/coverage-gates.ts";
import {
  type CommandContext,
  commandSuite,
  fileSuite,
  type Invocation,
  type Suite,
  type UnitRequest,
} from "./test-topology/suite.ts";
import {
  plan,
  type Selection,
  type SelectionReason,
} from "./test-selection/plan.ts";
import {
  type Manifest,
  MANIFEST_SCHEMA_VERSION,
  type ManifestEntry,
} from "./test-selection/manifest.ts";
import {
  repositoryCommittedAt,
  TEST_DIALS,
  TEST_PLATFORM,
  testRepository,
} from "./test-selection/testing.ts";
import { duration } from "./test-selection/duration.ts";
import { FULL_RUN_LABEL } from "./test-selection/policy.ts";
import { shellQuote, type TestResult } from "./test-summary.ts";

/**
 * The checkout holding this package, found from this file rather than from
 * the process's own directory: a package's tests run with that package as
 * the working directory, and a lane reads its commit, its changes, and its
 * lockfile from the root of the checkout.
 */
const REPOSITORY = resolve(fromFileUrl(new URL("../../..", import.meta.url)));

/**
 * A lane over a root that is no checkout, whose tracked files are as their
 * commit has them unless `deps` says otherwise.
 */
function runLane(
  options: Parameters<typeof runLaneAsked>[0],
  deps: Parameters<typeof runLaneAsked>[1],
): ReturnType<typeof runLaneAsked> {
  return runLaneAsked(options, {
    checkout: () => Promise.resolve({ status: "", diff: "" }),
    ...deps,
  });
}

/**
 * How the fixture repository runs a failing unit test again: from the
 * workspace member whose directory its scope names, read from the
 * `deno.jsonc` at the root of the tree the first time a unit test needs
 * one. A tree that cannot be read that way costs only the unit tests'
 * commands, and says so.
 */
function bakeryRerun(
  root: string,
): (record: TestRecord) => Promise<string | undefined> {
  let members: Map<string, string> | undefined;
  return async (record) => {
    if (record.test.k !== "unit") return undefined;
    if (members === undefined) {
      try {
        const manifest = parseJsonc(
          await Deno.readTextFile(`${root}/deno.jsonc`),
        );
        const workspace = typeof manifest === "object" && manifest !== null &&
            "workspace" in manifest && Array.isArray(manifest.workspace)
          ? manifest.workspace
          : [];
        members = new Map(
          workspace.filter((member) => typeof member === "string")
            .map((member) => [basename(member), member]),
        );
      } catch (error) {
        members = new Map();
        console.warn("could not look up unit-test rerun commands:", error);
      }
    }
    const member = members.get(record.test.s);
    return member === undefined
      ? undefined
      : `bake --member ${member} --test ${shellQuote(record.test.n)}`;
  };
}

/**
 * An empty alias directory outside every tree a lane here runs over, so
 * that no case's manifest is read through an alias line. It is removed
 * when this file's tests end.
 */
const NO_ALIASES = await Deno.makeTempDir({ prefix: "bakery-aliases-" });
globalThis.addEventListener("unload", () => {
  Deno.removeSync(NO_ALIASES, { recursive: true });
});

/** `NO_ALIASES` as a lane over the tree at `root` names it. */
function noAliasesFrom(root: string): string {
  return relative(root, NO_ALIASES);
}

/**
 * The repository the lanes here run, where a case does not say otherwise:
 * the dials the selection tooling's tests are written against, no suites,
 * the library's common capabilities, coverage counting the TypeScript
 * sources under `runtime/`, and no alias line in this checkout. A case over
 * another tree names `NO_ALIASES` from that tree's root.
 */
const BAKERY = testRepository({
  aliases: noAliasesFrom(REPOSITORY),
  capabilities: new Map(
    [...COMMON_CAPABILITIES, TEST_PLATFORM].map((capability) => [
      capability.id,
      capability,
    ]),
  ),
  coverage: {
    members: () => Promise.resolve([]),
    excluded: new Map(),
    sources: {
      roots: ["runtime"],
      tracks: (path) => path.startsWith("runtime/") && /\.tsx?$/.test(path),
      group: () => undefined,
      instrumented: () => false,
      owes: () => true,
      skippedDirectories: new Set(),
    },
  },
  rerunCommand: bakeryRerun,
});

/**
 * A command that writes `lines` into the spool it is handed as one test
 * file's results, as a test process does, and then exits with `code`.
 */
function writingResults(
  lines: readonly (RegisteredLine | ResultLine)[],
  code = 0,
): string[] {
  const text = lines.map((line) => JSON.stringify(line) + "\n").join("");
  return [
    Deno.execPath(),
    "eval",
    `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
     Deno.mkdirSync(dir, { recursive: true });
     Deno.writeTextFileSync(
       \`\${dir}/${RESULTS_PREFIX}\${crypto.randomUUID()}${RESULTS_SUFFIX}\`,
       ${JSON.stringify(text)},
     );
     Deno.exit(${code});`,
  ];
}

/** How many lanes `runLanes` counts for a run on `TEST_PLATFORM`. */
async function lanesOf(options: LaneOptions, deps: LaneDeps): Promise<number> {
  return (await runLanes(options, deps))[TEST_PLATFORM.id]?.of ?? NaN;
}

/** A suite holding exactly what a case describes. */
function suite(partial: Partial<Suite> & { id: string }): Suite {
  return {
    recordSurfaces: [{ kind: "unit", scope: "bakery" }],
    needs: ["deno", TEST_PLATFORM.id],
    units: [],
    unavailable: [],
    whole: [],
    locate: () => undefined,
    command: () => Promise.resolve([]),
    ...partial,
  };
}

/** A manifest carrying exactly these entries. */
function manifestOf(entries: readonly Partial<ManifestEntry>[]): Manifest {
  return {
    schema: MANIFEST_SCHEMA_VERSION,
    generatedAt: "2026-09-01T00:00:00.000Z",
    seed: "seed",
    commit: "c".repeat(40),
    runs: 1,
    dials: {},
    calibration: { setupCost: {}, suites: {}, prologue: 40 },
    entries: entries.map((entry) => ({
      test: { k: "unit", s: "bakery", n: "glaze > sets" },
      suite: "workspace-unit",
      unit: "runtime/bakery/glaze.test.ts",
      cost: 1,
      score: 0.5,
      inputs: { catches: 0, sources: 0, churn: 0 },
      flakeRate: 0,
      repeats: 1,
      ...entry,
    })),
    withheld: [],
    unavailable: [],
    unschedulable: [],
    lanes: [],
    known: { count: 0, digest: "" },
    coverageBaselines: [],
  };
}

/**
 * `manifest` as a run over `suites` prices it, where the run measures
 * every suite if it is the full run and none otherwise.
 */
function pricedFor(
  suites: readonly Suite[],
  manifest: Manifest,
  full = false,
): PricedManifest {
  return pricedForRun(
    {
      manifest,
      mandatory: new Map(),
      unmeasured: 0,
      gates: [],
    },
    suites,
    () => full,
  ).manifest;
}

/**
 * Sets the named variables, or unsets those given as `undefined`, and
 * returns a function that puts all of them back.
 */
function setEnv(env: Record<string, string | undefined>): () => void {
  const set = (values: Record<string, string | undefined>) => {
    for (const [name, value] of Object.entries(values)) {
      if (value === undefined) Deno.env.delete(name);
      else Deno.env.set(name, value);
    }
  };
  const previous = Object.fromEntries(
    Object.keys(env).map((name) => [name, Deno.env.get(name)]),
  );
  set(env);
  return () => set(previous);
}

/**
 * Makes a lane run by a test behave as it does outside a
 * continuous-integration job, and returns a function that undoes that.
 * Inside a job, a lane that fails keeps its work directory under the
 * job's temporary directory, which here is that of the job running the
 * tests.
 */
function outsideJob(): () => void {
  return setEnv({ RUNNER_TEMP: undefined });
}

/** The work directories lanes left in `temp`, a job's temporary directory. */
async function laneDirectoriesIn(temp: string): Promise<string[]> {
  return (await Array.fromAsync(Deno.readDir(temp)))
    .map((entry) => entry.name)
    .filter((name) => name.startsWith("ci-lane-"));
}

describe("reading the lane's command line", () => {
  it("names the seed it settled on even when it refuses the command line", async () => {
    // The lane settles one seed for every command it builds, and says
    // which before it reads anything, so a log that stops early still
    // names the order its tests would have run in. Settling it sets the
    // process's environment, so the lane runs in a process of its own,
    // with the seed it settles by default.
    const program = `
      import { main } from ${
      JSON.stringify(import.meta.resolve("./ci-lane.ts"))
    };
      import { testRepository } from ${
      JSON.stringify(import.meta.resolve("./test-selection/testing.ts"))
    };
      Deno.exitCode = await main(["--bogus"], {
        repository: testRepository(),
        root: ${JSON.stringify(REPOSITORY)},
      });`;
    const result = await runDenoCommandWithTemporaryLock({
      root: REPOSITORY,
      args: (lock) => ["eval", `--lock=${lock}`, program],
      env: { CF_TEST_SHUFFLE_SEED: "7" },
    });
    expect(result.code).toBe(2);
    const stderr = new TextDecoder().decode(result.stderr);
    expect(stderr).toContain(shuffleNotice(7));
    expect(stderr).toContain("usage: lane ");
    expect(stderr.indexOf(shuffleNotice(7))).toBeLessThan(
      stderr.indexOf("usage: lane "),
    );
  });

  it("takes the lane, its share, and the moment to resolve at", () => {
    const options = parseLaneArgs([
      "--lane",
      "3",
      "--of",
      "5",
      "--base",
      "origin/main",
      "--at",
      "2026-09-01T12:00:00Z",
    ], "/repo");
    expect(options?.lane).toBe(3);
    expect(options?.of).toBe(5);
    expect(options?.base).toBe("origin/main");
    expect(options?.at).toBe("2026-09-01T12:00:00Z");
  });

  it("refuses a lane outside the run it belongs to", () => {
    expect(parseLaneArgs(["--lane", "6", "--of", "5"], "/repo"))
      .toBeUndefined();
    expect(parseLaneArgs(["--lane", "0", "--of", "5"], "/repo"))
      .toBeUndefined();
  });

  it("counts the lanes of a pull request's run as well as a full one", () => {
    expect(parseLaneArgs(["--lane-count"], "/repo")?.laneCount).toBe(true);
    expect(parseLaneArgs(["--full", "--lane-count"], "/repo")?.laneCount).toBe(
      true,
    );
  });

  it("leaves the lane count to the plan where none is named", () => {
    expect(parseLaneArgs(["--lane", "7"], "/repo")?.of).toBeUndefined();
    expect(parseLaneArgs(["--lane", "7", "--of", "9"], "/repo")?.of).toBe(9);
  });

  it("takes a non-negative scale for a run that is not the full one", () => {
    expect(parseLaneArgs(["--scale", "2.5"], "/repo")?.scale).toBe(2.5);
    expect(parseLaneArgs(["--scale", "0"], "/repo")?.scale).toBe(0);
    expect(parseLaneArgs([], "/repo")?.scale).toBeUndefined();
    for (const scale of ["-1", "", "two", "Infinity"]) {
      expect(parseLaneArgs(["--scale", scale], "/repo")).toBeUndefined();
    }
    // A full run chooses nothing by score, so nothing would honor it.
    expect(parseLaneArgs(["--full", "--scale", "2"], "/repo")).toBeUndefined();
  });

  it("takes labels only for a count, and only where they decide the run", () => {
    expect(
      parseLaneArgs(
        ["--lane-count", "--label", "ci: 2x", "--label", "bug"],
        "/repo",
      )
        ?.labels,
    ).toEqual(["ci: 2x", "bug"]);
    // A lane is handed what the labels decided, never the labels.
    expect(parseLaneArgs(["--label", "ci: 2x"], "/repo")).toBeUndefined();
    // The labels say what `--full` and `--scale` would.
    expect(parseLaneArgs(["--lane-count", "--full", "--label", "bug"], "/repo"))
      .toBeUndefined();
    expect(
      parseLaneArgs(
        ["--lane-count", "--scale", "2", "--label", "bug"],
        "/repo",
      ),
    ).toBeUndefined();
  });

  it("refuses a flag it does not know", () => {
    expect(parseLaneArgs(["--shard", "1/5"], "/repo")).toBeUndefined();
  });

  it("takes a plan described already only for a lane that runs", () => {
    expect(parseLaneArgs(["--described"], "/repo")?.described).toBe(true);
    expect(parseLaneArgs(["--dry-run"], "/repo")?.described).toBeUndefined();
    // A dry run does nothing but describe.
    expect(parseLaneArgs(["--described", "--dry-run"], "/repo"))
      .toBeUndefined();
  });

  it("takes the platform a lane runs, which the count names for itself", () => {
    expect(parseLaneArgs(["--platform", "kiln"], "/repo")?.platform)
      .toBe("kiln");
    expect(parseLaneArgs([], "/repo")?.platform).toBeUndefined();
    expect(parseLaneArgs(["--lane-count", "--platform", "kiln"], "/repo"))
      .toBeUndefined();
  });

  it("takes a push only to count, beside the commit before it", () => {
    const push = ["--lane-count", "--push", "--base", "b".repeat(40)];
    expect(parseLaneArgs(push, "/repo")?.push).toBe(true);
    expect(parseLaneArgs(["--lane-count", "--full"], "/repo")?.push)
      .toBeUndefined();
    for (
      const refused of [
        push.slice(1),
        push.slice(0, 2),
        [...push, "--full"],
        [...push, "--scale", "1"],
        [...push, "--label", "ci: full"],
      ]
    ) {
      expect(parseLaneArgs(refused, "/repo")).toBeUndefined();
    }
  });
  it("takes a lane running part of its platform's share only where it plans a change", () => {
    expect(parseLaneArgs(["--base", "b", "--partial"], "/repo")?.partial)
      .toBe(true);
    expect(parseLaneArgs(["--base", "b"], "/repo")?.partial).toBeUndefined();
    for (
      const refused of [
        ["--partial"],
        ["--base", "b", "--full", "--partial"],
        ["--lane-count", "--base", "b", "--partial"],
      ]
    ) {
      expect(parseLaneArgs(refused, "/repo")).toBeUndefined();
    }
  });
});

describe("what a pull request's labels ask of its run", () => {
  it("asks for the default where no label says otherwise", () => {
    expect(requestedRun([], [])).toEqual({
      ok: true,
      full: false,
      scale: 1,
    });
    expect(requestedRun(["bug", "dependencies"], []))
      .toEqual({ ok: true, full: false, scale: 1 });
  });

  it("asks for everything under `ci: full`", () => {
    expect(requestedRun(["bug", "ci: full"], []))
      .toEqual({ ok: true, full: true, scale: 1 });
  });

  it("asks for everything under the full-run label alone", () => {
    expect(requestedRun([FULL_RUN_LABEL], []))
      .toEqual({ ok: true, full: true, scale: 1 });

    const other = requestedRun(["ci: everything"], []);
    expect(other.ok).toBe(false);
    expect(other.ok ? "" : other.problem).toContain(
      `\`${FULL_RUN_LABEL}\` runs`,
    );
  });

  it("multiplies the tests chosen by score by any non-negative decimal", () => {
    for (
      const [label, scale] of [
        ["ci: 2.2x", 2.2],
        ["ci: 10x", 10],
        ["ci: 0.1x", 0.1],
        ["ci: .5x", 0.5],
        ["ci: 0x", 0],
        ["ci: 1x", 1],
      ] as const
    ) {
      expect(requestedRun([label], [])).toEqual({
        ok: true,
        full: false,
        scale,
      });
    }
  });

  it("refuses a label in its namespace it cannot read", () => {
    for (
      const label of [
        "ci: 2",
        "ci: x",
        "ci: -1x",
        "ci: 2X",
        "ci:2x",
        "CI: 2x",
        "ci: 1.x",
        "ci: 1e3x",
        "ci: fast",
      ]
    ) {
      expect(requestedRun([label], [])).toEqual({
        ok: false,
        problem: expect.stringContaining(`\`${label}\``),
      });
    }
  });

  it("passes over the repository's own labels in its namespace", () => {
    const own = ["ci:red-main-fix"];
    expect(requestedRun(["ci:red-main-fix", "ci: 2x"], own))
      .toEqual({ ok: true, full: false, scale: 2 });
    expect(requestedRun(["ci:red-main-fix"], own))
      .toEqual({ ok: true, full: false, scale: 1 });
    // Only the names it gives, exactly: another repository's own label,
    // or a near miss of its own, is still refused.
    const refused: [string, string[]][] = [
      ["ci:red-main-fix", []],
      ["ci:red-main-fixes", own],
      ["CI:red-main-fix", own],
    ];
    for (const [label, own] of refused) {
      expect(requestedRun([label], own)).toEqual({
        ok: false,
        problem: expect.stringContaining(`\`${label}\``),
      });
    }
  });

  it("throws at an own label outside the namespace or that is a run size", () => {
    for (const label of ["red-main-fix", "ci: full", "ci: 2x"]) {
      expect(() => requestedRun([], [label])).toThrow(`\`${label}\``);
    }
  });

  it("refuses two labels saying how much to run, even where they agree", () => {
    for (
      const labels of [
        ["ci: 2x", "ci: full"],
        ["ci: 2x", "ci: 3x"],
        ["ci: 2x", "ci: 2.0x"],
        ["ci: 2x", "ci: two"],
      ]
    ) {
      for (const label of labels) {
        expect(requestedRun(labels, [])).toEqual({
          ok: false,
          problem: expect.stringContaining(`\`${label}\``),
        });
      }
    }
  });
});

describe("the moment a lane resolves its manifest at", () => {
  const lane = {
    lane: 1,
    of: 5,
    full: false,
    dryRun: false,
    laneCount: false,
  };
  const roots: string[] = [];

  afterEach(async () => {
    for (const root of roots.splice(0)) {
      await Deno.remove(root, { recursive: true });
    }
  });

  /** A repository whose one commit was made at a moment a case chose. */
  async function repository(committed: string): Promise<string> {
    const root = await repositoryCommittedAt(committed);
    roots.push(root);
    return root;
  }

  it("takes the commit's date, normalized to UTC", async () => {
    // Git writes the committer's own offset and manifest names carry
    // UTC, so the two are only comparable once this one is normalized.
    const root = await repository("2026-09-01T10:41:59-07:00");
    expect(manifestMoment({ ...lane, root })).toBe(
      "2026-09-01T17:41:59.000Z",
    );
  });

  it("takes the same moment however many times a run is attempted", async () => {
    // The property the whole thing turns on: nothing about the moment
    // comes from the run, so a re-run resolves what the first attempt
    // resolved.
    const root = await repository("2026-09-01T10:41:59-07:00");
    const first = manifestMoment({ ...lane, root });
    const again = manifestMoment({ ...lane, root });
    expect(again).toBe(first);
  });

  it("lets a caller ask about a moment that is not this tree's", async () => {
    const root = await repository("2026-09-01T10:41:59-07:00");
    const moment = manifestMoment({
      ...lane,
      root,
      at: "2026-08-01T00:00:00.000Z",
    });
    expect(moment).toBe("2026-08-01T00:00:00.000Z");
  });

  it("throws where there is no commit to read the date of", async () => {
    // Reading the date can fail in one lane of a run and not in the
    // next, and no other moment is one the lanes would all share.

    const root = await Deno.makeTempDir({ prefix: "ci-lane-nogit-" });
    roots.push(root);
    expect(() => manifestMoment({ ...lane, root })).toThrow(
      `cannot read the date of the commit checked out at \`${root}\``,
    );
  });

  describe("as the lanes resolve it", () => {
    /** A topology of one unit, and a store noting each moment asked of it. */
    function recorded(root: string) {
      const asked: string[] = [];
      return {
        asked,
        deps: {
          repository: {
            ...BAKERY,
            aliases: noAliasesFrom(root),
            topology: () =>
              Promise.resolve([
                suite({ id: "workspace-unit", units: ["a.test.ts"] }),
              ]),
          },
          manifest: ({ at }: { at: string }) => {
            asked.push(at);
            return Promise.resolve({
              manifest: manifestOf([{ unit: "a.test.ts" }]),
              objectName: "manifest-fixture.json.gz",
            });
          },
        },
      };
    }
    const count = { ...lane, of: 1, full: true, laneCount: true };

    it("asks the store for the manifest of the commit's moment", async () => {
      const root = await repository("2026-09-01T10:41:59-07:00");
      const { asked, deps } = recorded(root);
      expect(await lanesOf({ ...count, root }, deps)).toBe(1);
      expect(asked).toEqual(["2026-09-01T17:41:59.000Z"]);
    });

    it("rejects a lane count without asking the store where there is no commit", async () => {
      const root = await Deno.makeTempDir({ prefix: "ci-lane-nogit-" });
      roots.push(root);
      const { asked, deps } = recorded(root);
      await expect(lanesOf({ ...count, root }, deps)).rejects.toThrow(
        "cannot read the date of the commit",
      );
      expect(asked).toEqual([]);
    });

    it("rejects a lane without asking the store where there is no commit", async () => {
      const root = await Deno.makeTempDir({ prefix: "ci-lane-nogit-" });
      roots.push(root);
      const { asked, deps } = recorded(root);
      await expect(runLane({ ...lane, dryRun: true, root }, deps)).rejects
        .toThrow("cannot read the date of the commit");
      expect(asked).toEqual([]);
    });
  });
});

describe("turning a lane's selections into batches", () => {
  const bakery = suite({
    id: "workspace-unit",
    units: ["runtime/bakery/glaze.test.ts"],
  });

  it("skips the identities inside a chosen unit that were not chosen", () => {
    const manifest = manifestOf([
      { cost: 3 },
      { test: { k: "unit", s: "bakery", n: "glaze > browns" }, cost: 5 },
    ]);
    const batches = batchesOf([bakery], pricedFor([bakery], manifest), [{
      entry: manifest.entries[0]!,
      reason: "value",
      repeats: 1,
    }]);
    expect(batches.length).toBe(1);
    expect(batches[0]!.units).toEqual([{
      unit: "runtime/bakery/glaze.test.ts",
      skip: ["glaze > browns"],
    }]);
  });

  it("keeps the describes around a chosen test off the skip list", () => {
    // A describe that failed as a whole is recorded under its title. The
    // test module skips the outermost describe by that title, which would
    // ignore every test inside it, the chosen ones included.
    const manifest = manifestOf([
      { test: { k: "unit", s: "bakery", n: "glaze" }, cost: 1 },
      { test: { k: "unit", s: "bakery", n: "glaze > sets" }, cost: 2 },
      { test: { k: "unit", s: "bakery", n: "glaze > browns" }, cost: 4 },
      { test: { k: "unit", s: "bakery", n: "glazed" }, cost: 8 },
      { test: { k: "unit", s: "bakery", n: "icing" }, cost: 16 },
      { test: { k: "unit", s: "bakery", n: "icing > sets" }, cost: 32 },
      { test: { k: "unit", s: "bakery", n: "icing > browns" }, cost: 64 },
    ]);
    const unitFor = (...chosen: string[]) =>
      batchesOf(
        [bakery],
        pricedFor([bakery], manifest),
        chosen.map((n) => ({
          entry: manifest.entries.find((entry) => entry.test.n === n)!,
          reason: "changed" as const,
          repeats: 1,
        })),
      )[0]!.units[0]!;
    // A name sharing only its first characters encloses nothing, and a
    // chosen describe runs its hooks without the tests inside it. The
    // describe around a chosen test runs its hooks too.
    expect(unitFor("glaze > sets", "icing")).toEqual({
      unit: "runtime/bakery/glaze.test.ts",
      skip: ["glaze > browns", "glazed", "icing > sets", "icing > browns"],
    });
  });

  it("skips nothing inside a unit its suite declares whole", () => {
    // The runner of such a unit reads no skip list. The batch therefore carries
    // none, and the lane's report of what it ran lists every test in the unit.

    const member = suite({
      id: "workspace-unit",
      units: ["runtime/bakery"],
      whole: ["runtime/bakery"],
    });
    const manifest = manifestOf([
      { unit: "runtime/bakery", cost: 2 },
      {
        test: { k: "unit", s: "bakery", n: "glaze > browns" },
        unit: "runtime/bakery",
        cost: 7,
      },
    ]);
    const batches = batchesOf([member], pricedFor([member], manifest), [{
      entry: manifest.entries[0]!,
      reason: "value",
      repeats: 1,
    }]);
    expect(batches[0]!.units).toEqual([
      { unit: "runtime/bakery", skip: [] },
    ]);
  });

  it("skips nothing when every identity of a unit was chosen", () => {
    const manifest = manifestOf([{}]);
    const batches = batchesOf([bakery], pricedFor([bakery], manifest), [{
      entry: manifest.entries[0]!,
      reason: "value",
      repeats: 1,
    }]);
    expect(batches[0]!.units[0]!.skip).toEqual([]);
  });

  it("takes the most runs any identity in the batch asked for", () => {
    const manifest = manifestOf([{}]);
    const batches = batchesOf([bakery], pricedFor([bakery], manifest), [{
      entry: manifest.entries[0]!,
      reason: "value",
      repeats: 3,
    }]);
    expect(batchRepeats(batches[0]!)).toBe(3);
  });

  it("holds the most runs when a later identity asks for fewer", () => {
    // The count answers for every identity in the unit, so one asking
    // for a single run after another asked for three still gets three.
    const manifest = manifestOf([
      {},
      { test: { k: "unit", s: "bakery", n: "glaze > browns" } },
    ]);
    const batches = batchesOf([bakery], pricedFor([bakery], manifest), [
      { entry: manifest.entries[0]!, reason: "value", repeats: 3 },
      { entry: manifest.entries[1]!, reason: "value", repeats: 1 },
    ]);
    expect(batchRepeats(batches[0]!)).toBe(3);
  });

  it("runs each unit of a batch as many times as that unit asked for", () => {
    // A unit that asked for fewer runs stops when it has had them: one
    // flaky unit is not a reason to run the rest of the batch again.
    const twoUnits = suite({
      id: "workspace-unit",
      units: ["runtime/bakery/glaze.test.ts", "runtime/bakery/ice.test.ts"],
    });
    const manifest = manifestOf([
      {},
      {
        test: { k: "unit", s: "bakery", n: "ice > sets" },
        unit: "runtime/bakery/ice.test.ts",
      },
    ]);
    const batches = batchesOf([twoUnits], pricedFor([twoUnits], manifest), [
      { entry: manifest.entries[0]!, reason: "value", repeats: 4 },
      { entry: manifest.entries[1]!, reason: "value", repeats: 2 },
    ]);
    expect(batches.length).toBe(1);
    expect(batchRepeats(batches[0]!)).toBe(4);
    const round = (run: number) =>
      unitsForRun(batches[0]!, run).map((request) => request.unit);
    expect(round(1)).toEqual([
      "runtime/bakery/glaze.test.ts",
      "runtime/bakery/ice.test.ts",
    ]);
    expect(round(2)).toEqual([
      "runtime/bakery/glaze.test.ts",
      "runtime/bakery/ice.test.ts",
    ]);
    expect(round(3)).toEqual(["runtime/bakery/glaze.test.ts"]);
    expect(round(4)).toEqual(["runtime/bakery/glaze.test.ts"]);
  });

  it("runs a unit nothing asked to repeat exactly once", () => {
    const manifest = manifestOf([{}]);
    const batches = batchesOf([bakery], pricedFor([bakery], manifest), [{
      entry: manifest.entries[0]!,
      reason: "coverage-gate",
      repeats: 1,
    }]);
    expect(batchRepeats(batches[0]!)).toBe(1);
    expect(unitsForRun(batches[0]!, 2)).toEqual([]);
  });

  it("skips nothing in a later pass of a unit its suite declares whole", () => {
    // Its runner reads no skip list and runs every test in it on every
    // pass, so what its first pass registered changes nothing after it.

    const member = suite({
      id: "workspace-unit",
      units: ["runtime/bakery"],
      whole: ["runtime/bakery"],
    });
    const manifest = manifestOf([{ unit: "runtime/bakery" }]);
    const batches = batchesOf([member], pricedFor([member], manifest), [{
      entry: manifest.entries[0]!,
      reason: "value",
      repeats: 2,
    }]);
    const first = new Map([
      ["runtime/bakery", new Set(["glaze > sets", "glaze > cools"])],
    ]);
    expect(unitsForRun(batches[0]!, 2, first)).toEqual([
      { unit: "runtime/bakery", skip: [] },
    ]);
  });
});

/** Every unit each lane of a plan would run, in lane order. */
function unitsPerLane(
  suites: readonly Suite[],
  manifest: Manifest | undefined,
  lanes: number,
  policy?: "everything",
): string[][] {
  const seen = census(
    suites,
    manifest,
    new Set(),
    new Set(),
    TEST_DIALS,
    new Map(),
  );
  const laid = plan({
    dials: TEST_DIALS,
    manifest: seen.manifest,
    mandatory: seen.mandatory,
    capabilities: capabilitiesBySuite(suites),
    wholeUnits: wholeUnits(suites),
    lanes,
    ...(policy === undefined ? {} : { policy }),
  });
  return laid.lanes.map((lane) =>
    batchesOf(suites, pricedFor(suites, seen.manifest), lane.selections)
      .flatMap((batch) => batch.units.map((unit) => unit.unit))
      .toSorted()
  );
}

describe("what the passes a batch made are charged by", () => {
  const prices = new Map([["a.test.ts", 5], ["b.test.ts", 3]]);

  it("counts each pass whole: its units, their prices, and its longest unit", () => {
    expect(
      shapeOf(
        [{ units: ["a.test.ts", "b.test.ts"] }, { units: ["a.test.ts"] }],
        prices,
      ),
    ).toEqual({ passes: 2, units: 3, tests: 5 + 3 + 5, floor: 5 + 5 });
  });

  it("throws for a unit the batch has no price for", () => {
    expect(() => shapeOf([{ units: ["c.test.ts"] }], prices)).toThrow(
      "c.test.ts has no price",
    );
  });
});

describe("the order a runner is handed its work in", () => {
  const bakery = [
    suite({
      id: "workspace-unit",
      units: ["c.test.ts", "a.test.ts", "b.test.ts"],
    }),
    suite({
      id: "repo-gates",
      recordSurfaces: [{ kind: "gate", scope: "repo" }],
      units: ["deno-fmt"],
    }),
  ];

  /** The units of one batch, in the order `batchesOf` returns them. */
  function handed(selections: readonly Selection[]): string[] {
    const seen = census(
      bakery,
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      new Map(),
    );
    return batchesOf(bakery, pricedFor(bakery, seen.manifest), selections)
      .flatMap((batch) => batch.units.map((unit) => unit.unit));
  }

  it("hands the units over in the order the suite enumerates them", () => {
    const seen = census(
      bakery,
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      new Map(),
    );
    const entries = seen.manifest.entries.filter((entry) =>
      entry.suite === "workspace-unit"
    );
    const selections = entries.map((entry) => ({
      entry,
      reason: "value" as const,
      repeats: 1,
    }));
    expect(handed(selections)).toEqual(["c.test.ts", "a.test.ts", "b.test.ts"]);
    // The same set chosen in a different order is handed over the same
    // way, which is what stops the two runs ordering one batch's work
    // differently from each other.
    expect(handed([...selections].reverse())).toEqual(handed(selections));
  });

  it("puts the batches themselves in one order whatever chose them", () => {
    const seen = census(
      bakery,
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      new Map(),
    );
    const selections = seen.manifest.entries.map((entry) => ({
      entry,
      reason: "value" as const,
      repeats: 1,
    }));
    const suiteIds = (chosen: readonly Selection[]) =>
      batchesOf(bakery, pricedFor(bakery, seen.manifest), chosen).map((batch) =>
        batch.suite.id
      );
    expect(suiteIds(selections).toSorted()).toEqual([
      "repo-gates",
      "workspace-unit",
    ]);
    expect(suiteIds([...selections].reverse())).toEqual(suiteIds(selections));
  });
});

describe("the order a lane runs its batches in", () => {
  // A lane that the step timeout or a cancellation stops part way
  // through leaves its later batches unrun and unmeasured, so the order
  // decides which suites the cost model can learn. Each case turns on one
  // ordering key, and its second assertion shows that key is what decides
  // it.

  /**
   * What each of one suite's identities costs, what the suite is
   * corrected by, and how many times each identity repeats.
   */
  interface Share {
    costs?: readonly number[];
    correction?: number;
    repeats?: number;
  }

  /**
   * The suites a lane would run, in the order it would run them, of
   * `alpha` and `zebra` (one identity costing a second each unless
   * `shares` says otherwise), with the `fitted` ones measured without
   * coverage and the `covered` ones with it, and the selections listed
   * in reverse where `reversed` says. The lane belongs to a pull request
   * measuring nothing, or to the full run, which measures everything.
   */
  function order(
    fitted: readonly string[],
    shares: Readonly<Record<string, Share>> = {},
    reversed = false,
    { full = false, covered = [] }: {
      full?: boolean;
      covered?: readonly string[];
    } = {},
  ): string[] {
    const made = manifestOf(
      ["zebra", "alpha"].flatMap((id) =>
        (shares[id]?.costs ?? [1]).map((cost, n) => ({
          test: { k: "unit", s: id, n: `test ${n}` },
          suite: id,
          unit: `${id}.ts`,
          cost,
        }))
      ),
    );
    const fit = (id: string) => ({
      overhead: 5,
      correction: shares[id]?.correction ?? 1,
      unitOverhead: 0,
    });
    made.calibration.suites = Object.fromEntries(
      fitted.map((id) => [id, fit(id)]),
    );
    made.calibration.suitesWithCoverage = Object.fromEntries(
      covered.map((id) => [id, fit(id)]),
    );
    const topology = ["zebra", "alpha"].map((id) =>
      suite({
        id,
        units: [`${id}.ts`],
        locate: () => ({ level: "unit" as const, unit: `${id}.ts` }),
      })
    );
    const selections = made.entries.map((entry) => ({
      entry,
      reason: "value" as const,
      repeats: shares[entry.suite]?.repeats ?? 1,
    }));
    return batchesOf(
      topology,
      pricedFor(topology, made, full),
      reversed ? selections.toReversed() : selections,
    ).map((batch) => batch.suite.id);
  }

  it("runs a suite nothing has measured before one something has", () => {
    // The measured suite is the larger, so only this key puts it second.
    expect(order(["alpha"], { alpha: { costs: [90] } }))
      .toEqual(["zebra", "alpha"]);
    expect(order(["alpha", "zebra"], { alpha: { costs: [90] } }))
      .toEqual(["alpha", "zebra"]);
  });

  it("runs a suite the full run has not measured with coverage on first", () => {
    // Both suites have been measured without coverage, which says
    // nothing about what they cost with it on, and only `alpha` has been
    // run that way.
    const both = ["alpha", "zebra"];
    const shares = { alpha: { costs: [90] } };
    expect(order(both, shares, false, { full: true, covered: ["alpha"] }))
      .toEqual(["zebra", "alpha"]);
    expect(order(both, shares, false, { full: true, covered: both }))
      .toEqual(["alpha", "zebra"]);
    expect(order(both, shares, false, { full: true }))
      .toEqual(["alpha", "zebra"]);
  });

  it("runs the largest share of the lane first within a group", () => {
    expect(order([], { zebra: { costs: [90] } })).toEqual(["zebra", "alpha"]);
    expect(order([], { alpha: { costs: [90] } })).toEqual(["alpha", "zebra"]);
  });

  it("counts every selected identity of a suite in its share", () => {
    // Two thirty-second tests of `zebra` are more of the lane than one
    // fifty-second test of `alpha`.
    expect(order([], {
      alpha: { costs: [50] },
      zebra: { costs: [30, 30] },
    })).toEqual(["zebra", "alpha"]);
    expect(order([], {
      alpha: { costs: [50] },
      zebra: { costs: [30] },
    })).toEqual(["alpha", "zebra"]);
  });

  it("counts a suite's correction in its share", () => {
    // Thirty seconds of `zebra` measured, running at twice that, is more
    // of the lane than fifty seconds of `alpha`.
    expect(order(["alpha", "zebra"], {
      alpha: { costs: [50] },
      zebra: { costs: [30], correction: 2 },
    })).toEqual(["zebra", "alpha"]);
    expect(order(["alpha", "zebra"], {
      alpha: { costs: [50] },
      zebra: { costs: [30] },
    })).toEqual(["alpha", "zebra"]);
  });

  it("counts a selection's repeats in its share", () => {
    // Thirty seconds run three times is more of the lane than sixty run
    // once.
    expect(order([], {
      alpha: { costs: [60] },
      zebra: { costs: [30], repeats: 3 },
    })).toEqual(["zebra", "alpha"]);
    expect(order([], {
      alpha: { costs: [60] },
      zebra: { costs: [30] },
    })).toEqual(["alpha", "zebra"]);
  });

  it("orders suites whose shares differ by rounding alone the same way whatever order the plan listed", () => {
    // Added up in the order listed, a tenth, a fifth and three tenths come
    // to exactly six tenths one way round and a rounding step more the
    // other, which is a tie with `alpha` one way and not the other.
    const shares = {
      alpha: { costs: [0.6] },
      zebra: { costs: [0.1, 0.2, 0.3] },
    };
    expect(order([], shares)).toEqual(order([], shares, true));
  });

  it("settles a tie by the suite's identifier whatever order the plan listed", () => {
    expect(order([])).toEqual(["alpha", "zebra"]);
    expect(order([], {}, true)).toEqual(["alpha", "zebra"]);
  });
});

describe("running everything", () => {
  const four = [
    suite({
      id: "workspace-unit",
      units: ["a.test.ts", "b.test.ts", "c.test.ts", "d.test.ts"],
    }),
  ];

  it("gives each lane its own share and no unit twice", () => {
    const lanes = unitsPerLane(four, undefined, 3, "everything");
    expect(lanes.flat().toSorted()).toEqual([
      "a.test.ts",
      "b.test.ts",
      "c.test.ts",
      "d.test.ts",
    ]);
  });

  it("spreads the units rather than piling them into one lane", () => {
    // Nothing has measured any of these, so they cost the same as one
    // another. Costing them nothing would make every lane after the
    // first look more expensive than the one already holding the suite,
    // and the whole suite would land in lane one.
    const lanes = unitsPerLane(four, undefined, 4, "everything");
    expect(lanes.map((units) => units.length)).toEqual([1, 1, 1, 1]);
  });

  it("leaves out a unit a configuration declares unavailable", () => {
    const suites = [
      suite({
        id: "package-integration-on",
        units: ["a.test.ts", "b.test.ts"],
        unavailable: [{ unit: "a.test.ts", reason: "not landed yet" }],
      }),
    ];
    expect(unitsPerLane(suites, undefined, 1, "everything")[0])
      .toEqual(["b.test.ts"]);
  });

  it("keeps a unit whose unavailability names only one leaf", () => {
    const suites = [
      suite({
        id: "package-integration-on",
        units: ["a.test.ts", "b.test.ts"],
        unavailable: [{
          unit: "a.test.ts",
          leafName: "bakes > slowly",
          reason: "that step's surface has not landed",
        }],
      }),
    ];
    expect(unitsPerLane(suites, undefined, 1, "everything")[0])
      .toEqual(["a.test.ts", "b.test.ts"]);
  });
});

describe("how many lanes a run asks for", () => {
  const options = {
    lane: 1,
    of: 1,
    full: true,
    dryRun: true,
    laneCount: true,
    root: REPOSITORY,
  };

  /** A topology holding `count` units of one suite, each costing `cost`. */
  function corpus(count: number, cost: number) {
    const units = Array.from({ length: count }, (_, i) => `unit-${i}.test.ts`);
    return {
      repository: {
        ...BAKERY,
        topology: () =>
          Promise.resolve([suite({ id: "workspace-unit", units })]),
      },
      manifest: () =>
        Promise.resolve({
          manifest: manifestOf(units.map((unit, i) => ({
            test: { k: "unit", s: "bakery", n: `case ${i}` },
            unit,
            cost,
          }))),
          objectName: "manifest-fixture.json.gz",
        }),
    };
  }

  it("asks for one lane for work that fits in one", async () => {
    expect(await lanesOf(options, corpus(10, 1))).toBe(1);
  });

  describe("for a pull request", () => {
    // Nothing the change touched, so nothing is mandatory and the lanes
    // hold what the scale asks for and no more.
    const change = { ...options, full: false, base: "HEAD" };

    it("asks for as many lanes as its tests chosen by score need", async () => {
      const deps = corpus(TEST_DIALS.LANE_BUDGET_SECONDS * 20, 1);
      const lanes = (scale: number) => lanesOf({ ...change, scale }, deps);
      const unscaled = Math.ceil(
        TEST_DIALS.DISCRETIONARY_SECONDS / TEST_DIALS.LANE_BUDGET_SECONDS,
      );
      expect(await lanesOf(change, deps)).toBe(unscaled);
      expect(await lanes(1)).toBe(unscaled);
      expect(await lanes(2)).toBe(
        Math.ceil(
          2 * TEST_DIALS.DISCRETIONARY_SECONDS /
            TEST_DIALS.LANE_BUDGET_SECONDS,
        ),
      );
      // None where there is nothing to run, so that a workflow starts none.
      expect(await lanes(0)).toBe(0);
    });

    it("says what its tests chosen by score lose where the cap binds", async () => {
      const deps = corpus(
        TEST_DIALS.LANE_BUDGET_SECONDS * (TEST_DIALS.LANES_MAX + 10),
        1,
      );
      const error = console.error;
      const said: string[] = [];
      console.error = (line: string) => said.push(line);
      let lanes: number;
      try {
        lanes = await lanesOf({ ...change, scale: 100 }, deps);
      } finally {
        console.error = error;
      }
      expect(lanes).toBe(TEST_DIALS.LANES_MAX);
      const told = said.join("\n");
      expect(told).toContain(
        `needs more than ${TEST_DIALS.LANES_MAX} lanes`,
      );
      expect(told).toContain("its tests chosen by score get");
      expect(told).not.toContain("a lane may run past its budget");
    });

    it("hands the lanes its base and its scale", async () => {
      const words = ["--base", "HEAD"];
      expect(await runLanes({ ...change, scale: 2.5 }, corpus(10, 1)))
        .toEqual({
          [TEST_PLATFORM.id]: { of: 1, args: [...words, "--scale", "2.5"] },
        });
      expect(await runLanes(change, corpus(10, 1)))
        .toEqual({
          [TEST_PLATFORM.id]: { of: 1, args: [...words, "--scale", "1"] },
        });
    });

    /** What `main` printed and returned, and whether it read the store. */
    function counted(...labels: string[]) {
      return countedOwning([], ...labels);
    }

    /** `counted` for a repository with labels of its own. */
    async function countedOwning(own: string[], ...labels: string[]) {
      const out: string[] = [];
      const err: string[] = [];
      const log = console.log;
      const error = console.error;
      console.log = (line: string) => out.push(line);
      console.error = (line: string) => err.push(line);
      let asked = false;
      const deps = corpus(TEST_DIALS.LANE_BUDGET_SECONDS * 20, 1);
      try {
        const status = await main(
          [
            "--lane-count",
            "--base",
            "HEAD",
            ...labels.flatMap((label) => ["--label", label]),
          ],
          {
            ...deps,
            repository: { ...deps.repository, ownLabels: own },
            root: REPOSITORY,
            manifest: () => {
              asked = true;
              return deps.manifest();
            },
            pinSeed: () => {},
          },
        );
        return { status, out, err: err.join("\n"), asked };
      } finally {
        console.log = log;
        console.error = error;
      }
    }

    it("runs what its labels ask for", async () => {
      const doubled = await counted("ci: 2x", "bug");
      expect(doubled.status).toBe(0);
      expect(doubled.out.map((line) => JSON.parse(line))).toEqual([{
        [TEST_PLATFORM.id]: {
          of: Math.ceil(
            2 * TEST_DIALS.DISCRETIONARY_SECONDS /
              TEST_DIALS.LANE_BUDGET_SECONDS,
          ),
          args: ["--base", "HEAD", "--scale", "2"],
        },
      }]);
      const full = await counted("ci: full");
      expect(full.status).toBe(0);
      // The base goes on, for the job that judges which gates the change
      // reaches.
      expect(JSON.parse(full.out[0]!)[TEST_PLATFORM.id].args).toEqual([
        "--base",
        "HEAD",
        "--full",
      ]);
    });

    it("passes over the repository's own labels", async () => {
      const own = await countedOwning(["ci:own"], "ci:own", "ci: 2x");
      expect(own.status).toBe(0);
      expect(JSON.parse(own.out[0]!)[TEST_PLATFORM.id].args)
        .toContain("2");
      expect((await counted("ci:own", "ci: 2x")).status).toBe(1);
    });

    it("throws at a wrong own label even where the run has no labels", async () => {
      await expect(countedOwning(["ci: full"])).rejects.toThrow("`ci: full`");
    });

    it("stops before reading anything at a label it cannot read", async () => {
      for (const labels of [["ci: two"], ["ci: 2x", "ci: full"]]) {
        const refused = await counted(...labels);
        expect(refused.status).toBe(1);
        expect(refused.out).toEqual([]);
        expect(refused.err).toMatch(/^::error::/);
        expect(refused.err).toContain(`\`${labels[0]}\``);
        expect(refused.asked).toBe(false);
      }
    });
  });

  it("asks for enough lanes that none of them runs long", async () => {
    const deps = corpus(TEST_DIALS.FULL_LANE_BUDGET_SECONDS * 4, 1);
    expect(await lanesOf(options, deps)).toBe(4);
  });

  it("splits a full run past forty lanes without overfilling them", async () => {
    const deps = corpus(120, TEST_DIALS.FULL_LANE_BUDGET_SECONDS * 0.45);
    const full = await saying(deps);
    expect(full.lanes).toBe(60);
    expect(full.said).not.toContain("needs more than");
    const { laid } = await lanePlan(
      {
        ...options,
        laneCount: false,
        of: full.lanes,
      },
      await deps.repository.topology(),
      deps,
      TEST_DIALS,
    );
    const placed = laid.lanes.flatMap((lane) =>
      lane.selections.map((selection) => testIdentityKey(selection.entry.test))
    );
    expect(placed.length).toBe(120);
    expect(new Set(placed).size).toBe(120);
    expect(laid.overBudgetSeconds).toBe(0);
    // A pull request can hold none of these, so it starts no lane.
    const selected = await saying(deps, { ...options, full: false });
    expect(selected.lanes).toBe(0);
    expect(selected.said).not.toContain("needs more than");
  });

  /**
   * What `lanesOf` answers for the full run, or for `run`, and what it said
   * on the error stream.
   */
  async function saying(deps: LaneDeps, run: LaneOptions = options) {
    const error = console.error;
    const said: string[] = [];
    console.error = (line: string) => said.push(line);
    try {
      return { lanes: await lanesOf(run, deps), said: said.join("\n") };
    } finally {
      console.error = error;
    }
  }

  it("says when the cap holds back a measured run", async () => {
    // Two tests to a lane, and two lanes more than the full run's cap allows.
    const capped = await saying(
      corpus(
        (TEST_DIALS.FULL_LANES_MAX + 2) * 2,
        TEST_DIALS.FULL_LANE_BUDGET_SECONDS * 0.45,
      ),
    );
    expect(capped.lanes).toBe(TEST_DIALS.FULL_LANES_MAX);
    expect(capped.said).toContain(
      `needs more than ${TEST_DIALS.FULL_LANES_MAX} lanes on ` +
        `${TEST_PLATFORM.id} and takes ${TEST_DIALS.FULL_LANES_MAX}, ` +
        "the most FULL_LANES_MAX allows",
    );
    // And says nothing of the cap where the run fits under it.
    const fits = await saying(
      corpus(
        TEST_DIALS.FULL_LANES_MAX * 2,
        TEST_DIALS.FULL_LANE_BUDGET_SECONDS * 0.45,
      ),
    );
    expect(fits.lanes).toBe(TEST_DIALS.FULL_LANES_MAX);
    expect(fits.said).not.toContain("needs more than");
  });

  /**
   * A corpus with the shapes that make packing hard: several suites, the
   * measured skew the plan document records with a tenth of the tests
   * holding most of the time, capabilities whose setup a lane pays once,
   * fitted overheads, and one identity larger than a whole lane.
   */
  function awkward() {
    const suites = [
      suite({ id: "workspace-unit", needs: ["deno"], units: [] }),
      suite({
        id: "pattern-integration",
        needs: ["deno", "browser"],
        units: [],
      }),
      suite({ id: "cli-core", needs: ["deno", "toolshed"], units: [] }),
    ].map((s, i) => ({
      ...s,
      needs: [...s.needs, TEST_PLATFORM.id],
      units: Array.from({ length: 40 }, (_, u) => `s${i}/unit-${u}.test.ts`),
    }));
    const entries = suites.flatMap((s, i) =>
      s.units.map((unit, u) => ({
        test: { k: "unit", s: "bakery", n: `s${i} case ${u}` },
        suite: s.id,
        unit,
        // A tenth of them hold most of the time, and one is larger than
        // any lane can hold.
        cost: u === 0 && i === 0
          ? TEST_DIALS.FULL_LANE_BUDGET_SECONDS * 2
          : u % 10 === 0
          ? 40
          : 0.4,
      }))
    );
    const manifest = manifestOf(entries);
    manifest.calibration = {
      setupCost: { deno: 15, browser: 60, toolshed: 45 },
      suites: Object.fromEntries(
        suites.map((
          s,
        ) => [s.id, { overhead: 12, correction: 1.3, unitOverhead: 0 }]),
      ),
      prologue: 40,
    };
    return {
      repository: {
        ...BAKERY,
        topology: () => Promise.resolve(suites),
      },
      suites,
      manifest: () =>
        Promise.resolve({ manifest, objectName: "manifest-fixture.json.gz" }),
    };
  }

  it("gives every unit a lane at the count it asked for", async () => {
    // The integer is the whole of what the job ahead of the full run
    // emits, so it has to be a count the lanes can honor. Every identity
    // placed exactly once is the property that matters: what the full
    // run does not run, nothing runs.
    const deps = awkward();
    const lanes = await lanesOf(options, deps);
    const seen = census(
      deps.suites,
      (await deps.manifest()).manifest,
      new Set(),
      new Set(),
      TEST_DIALS,
      new Map(),
    );
    const laid = plan({
      dials: TEST_DIALS,
      manifest: seen.manifest,
      mandatory: seen.mandatory,
      capabilities: capabilitiesBySuite(deps.suites),
      wholeUnits: wholeUnits(deps.suites),
      policy: "everything",
      lanes,
    });
    const placed = laid.lanes.flatMap((lane) =>
      lane.selections.map((s) => testIdentityKey(s.entry.test))
    );
    expect(placed.length).toBe(seen.manifest.entries.length);
    expect(new Set(placed).size).toBe(seen.manifest.entries.length);
    // The lanes the count was chosen for hold what it promised, save the
    // one carrying an identity larger than any lane, which carries it
    // alone because nothing else would fit beside it.
    const over = laid.lanes.filter((lane) =>
      lane.projectedSeconds > laid.budgetSeconds
    );
    expect(over.length).toBe(1);
    expect(over[0]!.selections.length).toBe(1);
  });

  it("gives every unit a lane when nothing has been measured", async () => {
    // The same property down the fallback path, where the count comes
    // from the shape of the topology rather than from a cost model.
    const deps = awkward();
    const lanes = await lanesOf(options, {
      repository: {
        ...BAKERY,
        topology: deps.repository.topology,
      },
      manifest: () =>
        Promise.resolve({ absent: "the store holds no manifest" }),
    });
    const seen = census(
      deps.suites,
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      new Map(),
    );
    const laid = plan({
      dials: TEST_DIALS,
      manifest: seen.manifest,
      mandatory: seen.mandatory,
      capabilities: capabilitiesBySuite(deps.suites),
      wholeUnits: wholeUnits(deps.suites),
      policy: "everything",
      lanes,
    });
    const placed = laid.lanes.flatMap((lane) =>
      lane.selections.map((s) => testIdentityKey(s.entry.test))
    );
    expect(placed.length).toBe(120);
    expect(new Set(placed).size).toBe(120);
    expect(laid.overBudgetSeconds).toBe(0);
  });

  it("takes the topology's shape when a manifest knows none of it", async () => {
    // A manifest that arrived is not the question. One published before
    // this tree existed arrives and still knows none of it, and a cost
    // model reading it is as blind as one reading nothing.
    const suites = [
      suite({ id: "workspace-unit", units: ["a.test.ts", "b.test.ts"] }),
      suite({ id: "repo-gates", units: ["deno-fmt"] }),
    ];
    const errors: string[] = [];
    const error = console.error;
    console.error = (line: string) => errors.push(line);
    let lanes: number;
    try {
      lanes = await lanesOf(options, {
        repository: {
          ...BAKERY,
          topology: () => Promise.resolve(suites),
        },
        manifest: () =>
          Promise.resolve({
            manifest: manifestOf([{ unit: "somewhere/else.test.ts" }]),
            objectName: "manifest-fixture.json.gz",
          }),
      });
    } finally {
      console.error = error;
    }
    expect(lanes).toBe(2);
    expect(errors.join("\n")).toContain("measured");
  });

  it("allocates fallback lanes for test work rather than coverage verdicts", async () => {
    const suites = [
      suite({ id: "workspace-unit", units: ["a.test.ts"] }),
      suite({
        id: "coverage-gates",
        units: ["bakery"],
        judges: new Map([["bakery", {
          suite: "workspace-unit",
          units: ["a.test.ts"],
          identity: { k: "gate", s: "bakery", n: "coverage" },
        }]]),
      }),
    ];
    const { lanes, said } = await saying({
      repository: {
        ...BAKERY,
        topology: () => Promise.resolve(suites),
      },
      manifest: () =>
        Promise.resolve({ absent: "the store holds no manifest" }),
    });
    expect(lanes).toBe(1);
    expect(said).toContain("1 suites with anything to run");
  });

  it("grows the fallback with the units, not only with the suites", async () => {
    // A repository can gain units without gaining a suite, and the suite
    // count alone would not notice. Two suites here hold more units than
    // two lanes can, so the count comes from packing them instead.
    const perLane = Math.floor(
      TEST_DIALS.FULL_LANE_BUDGET_SECONDS /
        TEST_DIALS.UNMEASURED_COST_SECONDS,
    );
    const suites = [0, 1].map((i) =>
      suite({
        id: `suite-${i}`,
        units: Array.from(
          { length: perLane + 40 },
          (_, u) => `s${i}/unit-${u}.test.ts`,
        ),
      })
    );
    const lanes = await lanesOf(options, {
      repository: {
        ...BAKERY,
        topology: () => Promise.resolve(suites),
      },
      manifest: () =>
        Promise.resolve({ absent: "the store holds no manifest" }),
    });
    expect(lanes).toBeGreaterThan(suites.length);
    expect(lanes).toBe(Math.ceil((perLane + 40) * 2 / perLane));
  });

  it("takes no more lanes than LANES_MAX however many it needs", async () => {
    // A lane per suite is the floor with nothing measured, and a tree with
    // more suites than the cap would otherwise ask for a runner apiece.
    const suites = Array.from(
      { length: TEST_DIALS.FULL_LANES_MAX + 10 },
      (_, i) => suite({ id: `suite-${i}`, units: [`s${i}/one.test.ts`] }),
    );
    const { lanes, said } = await saying(
      {
        repository: {
          ...BAKERY,
          topology: () => Promise.resolve(suites),
        },
        manifest: () => Promise.resolve({ absent: "the store is gone" }),
      },
      { ...options, full: false, base: "HEAD" },
    );
    expect(lanes).toBe(TEST_DIALS.LANES_MAX);
    expect(said).toContain(
      `needs more than ${TEST_DIALS.LANES_MAX} lanes on ${TEST_PLATFORM.id} ` +
        `and takes ${TEST_DIALS.LANES_MAX}`,
    );
  });

  it("takes no more lanes than FULL_LANES_MAX for the full run, however many it needs", async () => {
    // A lane per suite is the floor with nothing measured, and a tree with
    // more suites than the cap would otherwise ask for a runner apiece. The
    // run is the full one, so the cap is the full run's.
    const suites = Array.from(
      { length: TEST_DIALS.FULL_LANES_MAX + 10 },
      (_, i) => suite({ id: `suite-${i}`, units: [`s${i}/one.test.ts`] }),
    );
    const { lanes, said } = await saying({
      repository: {
        ...BAKERY,
        topology: () => Promise.resolve(suites),
      },
      manifest: () => Promise.resolve({ absent: "the store is gone" }),
    });
    expect(lanes).toBe(TEST_DIALS.FULL_LANES_MAX);
    expect(said).toContain(
      `needs more than ${TEST_DIALS.FULL_LANES_MAX} lanes on ` +
        `${TEST_PLATFORM.id} and takes ${TEST_DIALS.FULL_LANES_MAX}`,
    );
  });

  it("charges a stand-in what the census charged it, not the dial", async () => {
    // A suite whose measured units have all been renamed away carries
    // what the units it lost cost onto every stand-in, so the units cost
    // far more than the bare unmeasured figure. A count that assumed the
    // figure would be out by that whole multiple, and each lane would
    // run past the bound it is packed to finish inside.
    const units = Array.from({ length: 300 }, (_, i) => `new/u-${i}.test.ts`);
    const suites = [suite({ id: "pattern-integration", units })];
    const renamed = manifestOf(
      Array.from({ length: 50 }, (_, i) => ({
        test: { k: "unit", s: "bakery", n: `old ${i}` },
        suite: "pattern-integration",
        unit: `old/u-${i}.test.ts`,
        cost: 40,
      })),
    );
    const lanes = await lanesOf(options, {
      repository: {
        ...BAKERY,
        topology: () => Promise.resolve(suites),
      },
      manifest: () =>
        Promise.resolve({ manifest: renamed, objectName: "m.json.gz" }),
    });
    const seen = census(
      suites,
      renamed,
      new Set(),
      new Set(),
      TEST_DIALS,
      new Map(),
    );
    expect(seen.unmeasured).toBe(seen.manifest.entries.length);
    expect(seen.manifest.entries[0]!.cost).toBe(40);
    const laid = plan({
      dials: TEST_DIALS,
      manifest: seen.manifest,
      mandatory: seen.mandatory,
      capabilities: capabilitiesBySuite(suites),
      wholeUnits: wholeUnits(suites),
      policy: "everything",
      lanes,
    });
    expect(laid.overBudgetSeconds).toBe(0);
  });

  it("takes the topology's shape when there is no manifest", async () => {
    // Nothing has a measured cost, so a projection from costs would be
    // arithmetic over an invented figure, and being wrong downward means
    // every lane runs past the bound it is packed to finish inside.
    const suites = [
      suite({ id: "workspace-unit", units: ["a.test.ts", "b.test.ts"] }),
      suite({ id: "repo-gates", units: ["deno-fmt"] }),
      suite({
        id: "package-integration-opposite",
        units: ["c.test.ts"],
        unavailable: [{ unit: "c.test.ts", reason: "not in this posture" }],
      }),
    ];
    const errors: string[] = [];
    const error = console.error;
    console.error = (line: string) => errors.push(line);
    let lanes: number;
    try {
      lanes = await lanesOf(options, {
        repository: {
          ...BAKERY,
          topology: () => Promise.resolve(suites),
        },
        manifest: () =>
          Promise.resolve({ absent: "the store holds no manifest" }),
      });
    } finally {
      console.error = error;
    }
    // A lane for each suite with anything to run, so the suite whose
    // every unit this configuration declares unavailable takes none.
    expect(lanes).toBe(2);
    expect(errors.join("\n")).toContain("measured");
  });

  it("answers with the count and the lanes' arguments, and exits zero", async () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    let status: number;
    try {
      status = await main(["--full", "--lane-count"], {
        ...corpus(10, 1),
        root: REPOSITORY,
        pinSeed: () => {},
      });
    } finally {
      console.log = log;
    }
    expect(status).toBe(0);
    expect(lines).toEqual([
      JSON.stringify({
        [TEST_PLATFORM.id]: { of: 1, args: ["--full"] },
      }),
    ]);
  });

  it("says what each lane it asks for is projected to take, off the answer", async () => {
    // The integer is read by the job ahead of the full run, so the table
    // goes to the error stream and the summary. Its figures are the ones
    // the lanes will project for themselves, so the plan here is packed
    // the way a lane packs it, at the count the answer gives.
    const deps = awkward();
    const summary = await Deno.makeTempFile({ prefix: "summary-" });
    const previous = Deno.env.get("GITHUB_STEP_SUMMARY");
    Deno.env.set("GITHUB_STEP_SUMMARY", summary);
    const out: string[] = [];
    const err: string[] = [];
    const log = console.log;
    const error = console.error;
    console.log = (line: string) => out.push(line);
    console.error = (line: string) => err.push(line);
    let status: number;
    try {
      status = await main(["--full", "--lane-count"], {
        ...deps,
        root: REPOSITORY,
        pinSeed: () => {},
      });
    } finally {
      console.log = log;
      console.error = error;
      if (previous === undefined) Deno.env.delete("GITHUB_STEP_SUMMARY");
      else Deno.env.set("GITHUB_STEP_SUMMARY", previous);
    }
    const held = await Deno.readTextFile(summary);
    await Deno.remove(summary);
    expect(status).toBe(0);
    expect(out).toHaveLength(1);
    const lanes = JSON.parse(out[0]!)[TEST_PLATFORM.id].of;
    expect(Number.isInteger(lanes)).toBe(true);

    const seen = pricedForRun(
      census(
        deps.suites,
        (await deps.manifest()).manifest,
        new Set(),
        new Set(),
        TEST_DIALS,
        new Map(),
      ),
      deps.suites,
      () => true,
    );
    const laid = plan({
      dials: TEST_DIALS,
      manifest: seen.manifest,
      mandatory: seen.mandatory,
      capabilities: capabilitiesBySuite(deps.suites),
      wholeUnits: wholeUnits(deps.suites),
      policy: "everything",
      lanes,
    });
    const prologue = seen.manifest.calibration.prologue;
    // Without a prologue the two columns would agree, and a table that
    // left it out would pass.
    expect(prologue).toBeGreaterThan(0);
    expect(laid.lanes).toHaveLength(lanes);
    const expected = laid.lanes.map((lane) => [
      String(lane.lane),
      String(lane.selections.length),
      duration(lane.projectedSeconds),
      duration(lane.projectedSeconds + prologue),
    ]);

    const drawn = err.join("\n").split("\n")
      .filter((line) => line.startsWith("│"))
      .map((line) => line.split("│").slice(1, -1).map((cell) => cell.trim()));
    expect(drawn).toEqual([
      ["Lane", "Tests", "Projected work", "Projected job"],
      ...expected,
    ]);
    const longest = maxOf(laid.lanes.map((l) => l.projectedSeconds));
    const told = err.join("\n");
    expect(told).toContain(`## The run's ${lanes} lane(s)`);
    expect(told).toContain(
      `The longest is projected to take ${duration(longest + prologue)}`,
    );
    // The summary renders Markdown, so it holds the table undrawn.
    expect(held).toContain(`## The run's ${lanes} lane(s)`);
    for (const row of expected) {
      expect(held).toContain(`| ${row.join(" | ")} |`);
    }
  });

  it("charges each lane the policy's prologue where there is no manifest", async () => {
    // Nothing was calibrated, so the calibration's prologue is zero; the
    // lanes' budget was still derived from the policy's, which is what a
    // job pays around its lane.
    const deps = awkward();
    const err: string[] = [];
    const error = console.error;
    console.error = (text: string) => err.push(text);
    let lanes: number;
    try {
      lanes = await lanesOf(options, {
        repository: {
          ...BAKERY,
          topology: deps.repository.topology,
        },
        manifest: () =>
          Promise.resolve({ absent: "the store holds no manifest" }),
      });
    } finally {
      console.error = error;
    }
    const seen = pricedForRun(
      census(
        deps.suites,
        undefined,
        new Set(),
        new Set(),
        TEST_DIALS,
        new Map(),
      ),
      deps.suites,
      () => true,
    );
    expect(seen.manifest.calibration.prologue).toBe(0);
    const laid = plan({
      dials: TEST_DIALS,
      manifest: seen.manifest,
      mandatory: seen.mandatory,
      capabilities: capabilitiesBySuite(deps.suites),
      wholeUnits: wholeUnits(deps.suites),
      policy: "everything",
      lanes,
    });
    const told = err.join("\n");
    expect(told).toContain(
      `takes about ${duration(TEST_DIALS.LANE_PROLOGUE_SECONDS)} more`,
    );
    for (const lane of laid.lanes) {
      expect(told).toMatch(
        new RegExp(
          `│ ${lane.lane} +│ ${lane.selections.length} +│ ` +
            `${duration(lane.projectedSeconds)} +│ ` +
            `${
              duration(
                lane.projectedSeconds + TEST_DIALS.LANE_PROLOGUE_SECONDS,
              )
            } +│`,
        ),
      );
    }
  });
});

describe("a run over two platforms", () => {
  // The bakery's suite runs on the hearth, whole on every push, and the
  // kiln's on the kiln, whole only in the nightly run. The kiln's slow unit
  // is more than a pull request's lane can hold, and its quick one is not.
  const KILN = platform("kiln", "the kiln's runners", "nightly");
  const bakeryUnits = ["runtime/bakery/a.test.ts", "runtime/bakery/b.test.ts"];
  const [quick, slow] = [
    "runtime/kiln/quick.test.ts",
    "runtime/kiln/slow.test.ts",
  ];
  const suites = [
    suite({ id: "workspace-unit", units: bakeryUnits }),
    suite({
      id: "kiln-unit",
      needs: ["deno", KILN.id],
      units: [quick!, slow!],
    }),
  ];
  const deps: LaneDeps = {
    repository: {
      ...BAKERY,
      capabilities: new Map([...BAKERY.capabilities, [KILN.id, KILN]]),
      topology: () => Promise.resolve(suites),
    },
    manifest: () =>
      Promise.resolve({
        manifest: manifestOf([
          ...bakeryUnits.map((unit) => ({
            test: { k: "unit", s: "bakery", n: unit },
            unit,
          })),
          {
            test: { k: "unit", s: "kiln", n: "quick" },
            suite: "kiln-unit",
            unit: quick!,
          },
          {
            test: { k: "unit", s: "kiln", n: "slow" },
            suite: "kiln-unit",
            unit: slow!,
            cost: TEST_DIALS.FULL_LANE_BUDGET_SECONDS * 0.45,
          },
        ]),
        objectName: "manifest-fixture.json.gz",
      }),
  };
  const run: LaneOptions = {
    lane: 1,
    full: true,
    dryRun: true,
    laneCount: true,
    root: REPOSITORY,
  };

  /** The units a plan of `options` places, in order. */
  async function placed(options: LaneOptions): Promise<string[]> {
    const { laid } = await lanePlan(
      { ...options, laneCount: false },
      suites,
      deps,
      TEST_DIALS,
    );
    return laid.lanes.flatMap((lane) =>
      lane.selections.map((selection) => selection.entry.unit)
    ).sort();
  }

  /** What `body` resolves to, with the lanes' tables kept off the console. */
  async function quietly<T>(body: () => Promise<T>): Promise<T> {
    const error = console.error;
    console.error = () => {};
    try {
      return await body();
    } finally {
      console.error = error;
    }
  }

  it("counts each platform's lanes, and plans one run whole only nightly as a pull request would on a push", async () => {
    // The push brought nothing, measured against the commit it names.
    const push = { ...run, full: false, push: true, base: "HEAD" };
    expect(await quietly(() => runLanes(push, deps))).toEqual({
      [TEST_PLATFORM.id]: { of: 1, args: ["--full"] },
      kiln: { of: 0, args: ["--base", "HEAD", "--scale", "1", "--partial"] },
    });
  });

  it("starts no lane for a change that makes nothing mandatory on one run whole only nightly, whatever its scale", async () => {
    // The hearth's units cost what the kiln's quick one does, and are
    // chosen by score in the same run.
    for (const scale of [1, 5]) {
      const change = { ...run, full: false, base: "HEAD", scale };
      const counted = await quietly(() => runLanes(change, deps));
      expect([counted[TEST_PLATFORM.id]?.of, counted["kiln"]?.of]).toEqual([
        1,
        0,
      ]);
      expect(await placed({ ...change, platform: TEST_PLATFORM.id })).toEqual(
        bakeryUnits,
      );
      expect(await placed({ ...change, platform: "kiln" })).toEqual([]);
    }
  });

  it("runs every unit of each platform where there is no manifest", async () => {
    const without = {
      ...deps,
      manifest: () => Promise.resolve({ absent: "none was published" }),
    };
    const change = { ...run, full: false, base: "HEAD" };
    const counted = await quietly(() => runLanes(change, without));
    expect([counted[TEST_PLATFORM.id]?.of, counted["kiln"]?.of]).toEqual([
      1,
      1,
    ]);
    const { laid } = await quietly(() =>
      lanePlan(
        { ...change, laneCount: false, platform: "kiln" },
        suites,
        without,
        TEST_DIALS,
      )
    );
    expect(
      laid.lanes.flatMap((lane) =>
        lane.selections.map(({ entry, reason }) => [entry.unit, reason])
      ).sort(),
    ).toEqual([[quick, "unknown"], [slow, "unknown"]]);
  });

  it("plans one run whole only nightly whole on a push whose before commit it cannot measure against", async () => {
    // A first or forced push names a commit that is not an ancestor, or
    // none at all, and so does a checkout too shallow to hold it.
    for (const base of ["0".repeat(40), "no-such-ref"]) {
      const push = { ...run, full: false, push: true, base };
      expect(await quietly(() => runLanes(push, deps))).toEqual({
        [TEST_PLATFORM.id]: { of: 1, args: ["--full"] },
        kiln: { of: 1, args: ["--full"] },
      });
    }
    // A force push leaves a commit the repository holds that the pushed
    // one does not descend from; the commit it does descend from is
    // measured against.
    const repo = await Deno.makeTempDir({ prefix: "lane-forced-" });
    const git = async (...args: string[]) =>
      new TextDecoder().decode(
        (await new Deno.Command("git", {
          args: ["-c", "commit.gpgsign=false", ...args],
          cwd: repo,
          env: {
            ...Deno.env.toObject(),
            GIT_AUTHOR_NAME: "A",
            GIT_AUTHOR_EMAIL: "a@example.com",
            GIT_COMMITTER_NAME: "A",
            GIT_COMMITTER_EMAIL: "a@example.com",
          },
          stdout: "piped",
          stderr: "null",
        }).output()).stdout,
      ).trim();
    try {
      await git("init", "-q");
      await git("commit", "-q", "--allow-empty", "-m", "root");
      const root = await git("rev-parse", "HEAD");
      await git("commit", "-q", "--allow-empty", "-m", "pushed, then forced");
      const forced = await git("rev-parse", "HEAD");
      await git("checkout", "-q", "--detach", root);
      await git("commit", "-q", "--allow-empty", "-m", "forced over it");
      const counted = (base: string) =>
        quietly(() =>
          runLanes({ ...run, root: repo, full: false, push: true, base }, deps)
        );
      expect((await counted(forced))["kiln"]).toEqual({
        of: 1,
        args: ["--full"],
      });
      expect((await counted(root))["kiln"]?.args).toContain("--partial");
    } finally {
      await Deno.remove(repo, { recursive: true });
    }
  });

  it("plans every platform whole in a full run, the nightly one or a pull request's asking for it", async () => {
    expect(await quietly(() => runLanes(run, deps))).toEqual({
      [TEST_PLATFORM.id]: { of: 1, args: ["--full"] },
      kiln: { of: 1, args: ["--full"] },
    });
    const labelled = await quietly(() =>
      runLanes({ ...run, base: "HEAD" }, deps)
    );
    expect(labelled["kiln"]).toEqual({
      of: 1,
      args: ["--base", "HEAD", "--full"],
    });
    expect(await placed({ ...run, platform: "kiln" })).toEqual([quick, slow]);
  });

  it("gives each lane its own platform's share and nothing of the other's", async () => {
    expect(await placed({ ...run, platform: TEST_PLATFORM.id })).toEqual(
      bakeryUnits,
    );
    // A lane opens its own platform and nothing of the other's.
    const output = await Deno.makeTempFile({ prefix: "lane-output-" });
    const restore = setEnv({ GITHUB_OUTPUT: output });
    const log = console.log;
    console.log = () => {};
    try {
      expect(
        await runLane({
          ...run,
          laneCount: false,
          of: 1,
          platform: "kiln",
        }, deps),
      ).toBe(true);
    } finally {
      console.log = log;
      restore();
    }
    expect(await Deno.readTextFile(output)).toBe(
      `${LANE_CAPABILITIES_OUTPUT}=["deno","kiln"]\n`,
    );
    await Deno.remove(output);
  });

  it("starts no lane on a platform with nothing to run", async () => {
    // Nothing is mandatory, and the scale leaves nothing to choose.
    const idle = { ...run, full: false, base: "HEAD", scale: 0 };
    const counted = await quietly(() => runLanes(idle, deps));
    expect([counted[TEST_PLATFORM.id]?.of, counted["kiln"]?.of]).toEqual([
      0,
      0,
    ]);
    // A lane packed again at the one lane counted holds nothing.
    expect(await placed({ ...idle, platform: "kiln", of: 1 })).toEqual([]);
  });

  it("refuses to plan where the platform is not named, or names none the suites run on", async () => {
    await expect(placed(run)).rejects.toThrow(
      `ci-lane: the suites run on the platforms ${TEST_PLATFORM.id}, kiln, ` +
        "so a lane names the one it runs with --platform",
    );
    await expect(placed({ ...run, platform: "attic" })).rejects.toThrow(
      `no suite runs on attic; the platforms are ${TEST_PLATFORM.id}, kiln`,
    );
  });

  it("refuses a suite a lane runs naming no platform, or two", async () => {
    for (const needs of [["deno"], [TEST_PLATFORM.id, KILN.id]]) {
      await expect(
        lanePlan(
          { ...run, laneCount: false, platform: "kiln" },
          [...suites, suite({ id: "loose", needs })],
          deps,
          TEST_DIALS,
        ),
      ).rejects.toThrow("loose names");
    }
  });
});

describe("what the two runs agree about", () => {
  const bakery = [
    suite({
      id: "workspace-unit",
      units: ["runtime/bakery/glaze.test.ts", "runtime/bakery/proof.test.ts"],
      unavailable: [{
        unit: "runtime/bakery/gone.test.ts",
        reason: "not in this configuration",
      }],
    }),
  ];

  /**
   * A manifest naming a unit this tree does not have and one it declares
   * unavailable, which is what a manifest published before the tree
   * changed looks like.
   */
  const stale = manifestOf([
    { unit: "runtime/bakery/glaze.test.ts" },
    {
      test: { k: "unit", s: "bakery", n: "gone > entirely" },
      unit: "runtime/bakery/gone.test.ts",
    },
    {
      test: { k: "unit", s: "bakery", n: "deleted > long ago" },
      unit: "runtime/bakery/deleted.test.ts",
    },
  ]);

  it("runs the same units in both, since both read the same tree", () => {
    const full = unitsPerLane(bakery, stale, 1, "everything")[0];
    const budgeted = unitsPerLane(bakery, stale, 1)[0];
    expect(full).toEqual([
      "runtime/bakery/glaze.test.ts",
      "runtime/bakery/proof.test.ts",
    ]);
    expect(budgeted).toEqual(full);
  });

  it("selects the same set as a full run when nothing is scarce", () => {
    // The one difference between the two policies is what a run can
    // afford. Given a budget nothing exhausts and a corpus nothing is
    // withheld from, they must choose the same tests; if they ever stop
    // doing so, something has been added to one and not the other.
    const suites = [
      suite({
        id: "workspace-unit",
        units: Array.from({ length: 12 }, (_, i) => `unit-${i}.test.ts`),
      }),
    ];
    const seen = census(
      suites,
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      new Map(),
    );
    const shared = {
      dials: TEST_DIALS,
      manifest: seen.manifest,
      mandatory: new Map<string, SelectionReason>(),
      capabilities: capabilitiesBySuite(suites),
      wholeUnits: wholeUnits(suites),
      lanes: 3,
      budgetSeconds: 1_000_000,
    };
    const full = plan({
      ...shared,
      policy: "everything" as const,
    });
    const budgeted = plan(shared);
    const keys = (result: ReturnType<typeof plan>) =>
      result.lanes.flatMap((lane) =>
        lane.selections.map((s) => testIdentityKey(s.entry.test))
      ).toSorted();
    expect(keys(budgeted)).toEqual(keys(full));
  });
});

describe("running a lane's work", () => {
  const lane = {
    lane: 1,
    of: 5,
    full: false,
    dryRun: false,
    laneCount: false,
    root: REPOSITORY,
  };

  /** A suite that runs the command a case gives it. */
  function runnable(command: readonly string[], id = "probe"): Suite {
    return suite({
      id,
      units: ["one"],
      command: (_units, context) =>
        Promise.resolve([{ command: [...command], cwd: context.root }]),
    });
  }

  it("reports what an invocation cost and whether it passed", async () => {
    const ok = await runInvocation(
      { command: [Deno.execPath(), "eval", "0"], cwd: Deno.cwd() },
      {},
    );
    expect(ok.ok).toBe(true);
    expect(ok.seconds).toBeGreaterThan(0);
    const bad = await runInvocation(
      { command: [Deno.execPath(), "eval", "Deno.exit(3)"], cwd: Deno.cwd() },
      {},
    );
    expect(bad.ok).toBe(false);
  });

  it("hands a measured batch the directory and members to measure", async () => {
    // The suite decides where under that directory each member's
    // profiles land, so what the lane passes is the directory and which
    // members are being scored.
    const workDir = await Deno.makeTempDir({ prefix: "lane-batch-" });
    let given: CommandContext | undefined;
    const recording: Suite = {
      id: "workspace-unit",
      recordSurfaces: [{ kind: "unit", scope: "bakery" }],
      needs: [TEST_PLATFORM.id],
      units: ["runtime/bakery/glaze.test.ts"],
      unavailable: [],
      whole: [],
      locate: () => undefined,
      command: (_units, context) => {
        given = context;
        return Promise.resolve([]);
      },
    };
    await runBatch(
      {
        suite: recording,
        units: [{ unit: "runtime/bakery/glaze.test.ts", skip: [] }],
        runs: new Map([["runtime/bakery/glaze.test.ts", 1]]),
        projected: 0,
      },
      lane,
      workDir,
      undefined,
      {},
      {
        coverageDir: "/cov/workspace-unit",
        measuredMembers: new Set(["runtime/bakery"]),
      },
    );
    expect(given?.coverageDir).toBe("/cov/workspace-unit");
    expect([...(given?.measuredMembers ?? [])]).toEqual(["runtime/bakery"]);
    await Deno.remove(workDir, { recursive: true });
  });

  it("measures every member a full run's batch holds", async () => {
    const workDir = await Deno.makeTempDir({ prefix: "lane-batch-" });
    let given: CommandContext | undefined;
    const recording: Suite = {
      id: "workspace-unit",
      recordSurfaces: [{ kind: "unit", scope: "bakery" }],
      needs: [TEST_PLATFORM.id],
      units: ["runtime/bakery/glaze.test.ts"],
      unavailable: [],
      whole: [],
      locate: () => undefined,
      command: (_units, context) => {
        given = context;
        return Promise.resolve([]);
      },
    };
    await runBatch(
      {
        suite: recording,
        units: [{ unit: "runtime/bakery/glaze.test.ts", skip: [] }],
        runs: new Map([["runtime/bakery/glaze.test.ts", 1]]),
        projected: 0,
      },
      { ...lane, full: true },
      workDir,
      undefined,
      {},
      { coverageDir: "/cov/workspace-unit" },
    );
    expect(given?.coverageDir).toBe("/cov/workspace-unit");
    expect(given?.measuredMembers).toBeUndefined();
    await Deno.remove(workDir, { recursive: true });
  });

  it("records a check from its command's exit status", async () => {
    const workDir = await Deno.makeTempDir({ prefix: "lane-batch-" });
    const checks = commandSuite({
      id: "checks",
      needs: [],
      scope: "repo",
      checks: [
        {
          name: "green",
          kind: "gate",
          reachedBy: [],
          command: () => [Deno.execPath(), "eval", "Deno.exit(0)"],
        },
        {
          name: "red",
          kind: "lint",
          reachedBy: [],
          command: () => [Deno.execPath(), "eval", "Deno.exit(3)"],
        },
      ],
    });
    const result = await runBatch(
      {
        suite: checks,
        units: [{ unit: "green", skip: [] }, { unit: "red", skip: [] }],
        runs: new Map([["green", 1], ["red", 1]]),
        projected: 0,
      },
      lane,
      workDir,
      undefined,
      {},
    );
    expect(result.ok).toBe(false);
    expect(
      result.records.map(({ test, outcome }) => [test.k, test.n, outcome]),
    ).toEqual([["gate", "green", "pass"], ["lint", "red", "fail"]]);
    // The failure is the check's own, so nothing is left unexplained.
    expect(result.unexplained).toBe(0);
    await Deno.remove(workDir, { recursive: true });
  });

  it("records nothing for a check a stop cut short, and records one that exited first", async () => {
    // A command a stop ended neither passed nor failed its check, whatever
    // it exited with. One that had exited by itself before the stop arrived
    // did.
    class StoppingOnStart extends LaneStop {
      override wait(child: Deno.ChildProcess): Promise<LaneExit> {
        const waiting = super.wait(child);
        this.receive("SIGTERM");
        return waiting;
      }
    }
    class StoppingOnExit extends LaneStop {
      override async wait(child: Deno.ChildProcess): Promise<LaneExit> {
        const exit = await super.wait(child);
        this.receive("SIGTERM");
        return exit;
      }
    }
    const workDir = await Deno.makeTempDir({ prefix: "lane-batch-" });
    const checks = commandSuite({
      id: "checks",
      needs: [],
      scope: "repo",
      checks: [{
        name: "green",
        kind: "gate",
        reachedBy: [],
        command: () => [Deno.execPath(), "eval", "Deno.exit(0)"],
      }],
    });
    const run = async (stop: LaneStop) =>
      (await runBatch(
        {
          suite: checks,
          units: [{ unit: "green", skip: [] }],
          runs: new Map([["green", 1]]),
          projected: 0,
        },
        lane,
        workDir,
        undefined,
        {},
        undefined,
        stop,
      )).records.map(({ test, outcome }) => [test.n, outcome]);
    expect(await run(new StoppingOnStart())).toEqual([]);
    expect(await run(new StoppingOnExit())).toEqual([["green", "pass"]]);
    expect(await run(new LaneStop())).toEqual([["green", "pass"]]);
    await Deno.remove(workDir, { recursive: true });
  });

  it("runs a batch once per repeat, and every one must pass", async () => {
    // A repeat is not a retry: three runs of a test is strictly stricter
    // than one, so a batch that fails once has failed.
    const workDir = await Deno.makeTempDir({ prefix: "lane-batch-" });
    const passing = await runBatch(
      {
        suite: runnable([Deno.execPath(), "eval", "0"]),
        units: [{ unit: "a-unit", skip: [] }],
        runs: new Map([["a-unit", 3]]),
        projected: 0,
      },
      lane,
      workDir,
      undefined,
      {},
    );
    expect(passing.ok).toBe(true);

    const failing = await runBatch(
      {
        suite: runnable([Deno.execPath(), "eval", "Deno.exit(1)"], "red"),
        units: [{ unit: "a-unit", skip: [] }],
        runs: new Map([["a-unit", 2]]),
        projected: 0,
      },
      lane,
      workDir,
      undefined,
      {},
    );
    expect(failing.ok).toBe(false);
    await Deno.remove(workDir, { recursive: true });
  });

  it("skips in every pass after the first each name the first pass registered and the manifest does not hold", async () => {
    // The packer charges a repeated unit's passes for the identities the
    // manifest holds in it, and has no cost for a test it has not seen. So
    // such a test runs once, in the first pass, as a test that has never
    // disagreed with itself does. A `describe` around a test the manifest
    // holds is not new, and stays as the first pass had it.

    const workDir = await Deno.makeTempDir({ prefix: "lane-repeats-" });
    const file = "runtime/bakery/glaze.test.ts";
    const registered: RegisteredLine = {
      line: "registered",
      file,
      names: [
        ["glaze"],
        ["glaze", "sets"],
        ["glaze", "browns"],
        ["glaze", "cools"],
        ["proof"],
        ["proof", "rises"],
      ],
    };
    const handed: (readonly string[])[] = [];
    const bakery = suite({
      id: "workspace-unit",
      units: [file],
      command: (units, context) => {
        for (const unit of units) handed.push(unit.skip);
        return Promise.resolve([{
          command: writingResults([registered]),
          cwd: context.root,
        }]);
      },
    });
    const manifest = manifestOf([
      {},
      { test: { k: "unit", s: "bakery", n: "glaze > browns" } },
    ]);
    const [batch] = batchesOf([bakery], pricedFor([bakery], manifest), [{
      entry: manifest.entries[0]!,
      reason: "value",
      repeats: 3,
    }]);
    await runBatch(batch!, lane, workDir, undefined, {});
    const later = ["glaze > browns", "glaze > cools", "proof", "proof > rises"];
    expect(handed).toEqual([["glaze > browns"], later, later]);
    await Deno.remove(workDir, { recursive: true });
  });

  it("keeps the records a batch's producers wrote", async () => {
    // Each execution writes into a spool of its own and is gathered
    // before another can reuse a runner-owned path.
    const workDir = await Deno.makeTempDir({ prefix: "lane-records-" });
    const written = JSON.stringify({
      line: "record",
      test: { k: "gate", s: "repo", n: "probe" },
      outcome: "pass",
      durationMs: 1,
    });
    const result = await runBatch(
      {
        suite: runnable([
          Deno.execPath(),
          "eval",
          `Deno.writeTextFileSync(
            Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
            ${JSON.stringify(written + "\n")},
          )`,
        ]),
        units: [{ unit: "a-unit", skip: [] }],
        runs: new Map([["a-unit", 1]]),
        projected: 0,
      },
      lane,
      workDir,
      undefined,
      {},
    );
    expect(result.records.map((record) => record.test.n)).toEqual(["probe"]);
    await Deno.remove(workDir, { recursive: true });
  });

  it("passes a signal on to the command it is waiting for", async () => {
    const stop = new LaneStop();
    const hanging = () =>
      new Deno.Command(Deno.execPath(), {
        args: ["eval", "setInterval(() => {}, 1000)"],
      }).spawn();
    const waited = stop.wait(hanging());
    stop.receive("SIGTERM");
    expect(await waited).toMatchObject({ signal: "SIGTERM", stopped: true });
    expect(stop.signal).toBe("SIGTERM");
    // A command started once the lane was told to stop is sent the
    // signal the lane was sent, and a later signal changes nothing.
    stop.receive("SIGINT");
    expect((await stop.wait(hanging())).signal).toBe("SIGTERM");
    expect(stop.signal).toBe("SIGTERM");
    // A command that has exited already has nothing left to stop.
    const exited = new Deno.Command(Deno.execPath(), { args: ["eval", "0"] })
      .spawn();
    await exited.status;
    expect(await stop.wait(exited)).toEqual({
      success: true,
      code: 0,
      signal: null,
      stopped: false,
    });
  });

  it("fails a batch told to stop before it starts, having run nothing", async () => {
    // What a batch measured is read as its cost only where it passed, and
    // a batch that stopped part way measured only part of itself.
    const workDir = await Deno.makeTempDir({ prefix: "lane-batch-" });
    const stop = new LaneStop();
    stop.receive("SIGINT");
    const result = await runBatch(
      {
        suite: runnable([
          Deno.execPath(),
          "eval",
          `Deno.writeTextFileSync(${JSON.stringify(`${workDir}/ran`)}, "")`,
        ]),
        units: [{ unit: "a-unit", skip: [] }],
        runs: new Map([["a-unit", 1]]),
        projected: 0,
      },
      lane,
      workDir,
      undefined,
      {},
      undefined,
      stop,
    );
    expect(result.ok).toBe(false);
    expect(await exists(`${workDir}/ran`)).toBe(false);
    await Deno.remove(workDir, { recursive: true });
  });

  it("keeps what a stopped execution recorded, and starts nothing after it", async () => {
    // A lane that reaches its step's bound is sent SIGINT and passes it on.
    // The results a test process wrote before then are kept, the test it
    // was in the middle of wrote none, and the invocation after it never
    // starts.
    const workDir = await Deno.makeTempDir({ prefix: "lane-stop-" });
    // The hanging process connects here once its first test has finished.
    const started = Deno.listen({
      transport: "unix",
      path: `${workDir}/started`,
    });
    const after = `${workDir}/after`;
    const [execPath, evalWord, writing] = writingResults([
      {
        line: "result",
        file: "hang.test.ts",
        name: ["probe", "passes"],
        outcome: "pass",
        durationMs: 1,
      },
    ]);
    const hanging = writing!.replace(
      /Deno\.exit\(0\);$/,
      `await Deno.connect({
         transport: "unix",
         path: ${JSON.stringify(`${workDir}/started`)},
       });
       await new Promise(() => setInterval(() => {}, 1000));`,
    );
    const stop = new LaneStop();
    const result = runBatch(
      {
        suite: suite({
          id: "probe",
          recordSurfaces: [{ kind: "unit", scope: "probe" }],
          units: ["hang.test.ts"],
          locate: () => ({ level: "unit", unit: "hang.test.ts" }),
          command: () =>
            Promise.resolve([{
              command: [execPath!, evalWord!, hanging],
              cwd: workDir,
              results: { kind: "unit", scope: "probe" },
            }, {
              command: [
                Deno.execPath(),
                "eval",
                `Deno.writeTextFileSync(${JSON.stringify(after)}, "")`,
              ],
              cwd: workDir,
            }]),
        }),
        units: [{ unit: "hang.test.ts", skip: [] }],
        runs: new Map([["hang.test.ts", 2]]),
        projected: 0,
      },
      lane,
      workDir,
      undefined,
      {},
      undefined,
      stop,
    );
    const connection = await started.accept();
    stop.receive("SIGINT");
    const { ok, records } = await result;
    expect(ok).toBe(false);
    expect(records.map((record) => [record.test.n, record.outcome])).toEqual([
      ["probe > passes", "pass"],
    ]);
    expect(await exists(after)).toBe(false);
    connection.close();
    started.close();
    await Deno.remove(workDir, { recursive: true });
  });

  it("says which manifest it read and what it will run", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describePlan(
        lane,
        [{
          suite: runnable(["true"], "workspace-unit"),
          units: [{ unit: "a-unit", skip: [] }],
          runs: new Map([["a-unit", 2]]),
          projected: 0,
        }],
        ["deno", "toolshed"],
        { objectName: "manifest-x.json.gz" },
        [{
          test: { k: "unit", s: "toolshed", n: "build-binary toolshed" },
          suite: "binaries",
          cost: 900,
        }],
        [],
        { manifest: manifestOf([]), selections: [], projectedSeconds: 0 },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
    }
    const printed = lines.join("\n");
    expect(printed).toContain("manifest-x.json.gz");
    expect(printed).toContain("deno, toolshed");
    expect(printed).toContain("workspace-unit");
    // What no lane can hold is named rather than left silently absent.
    expect(printed).toContain("build-binary toolshed");
  });

  it("names a suite no lane can hold instead of each test in it", () => {
    // Thousands of identities of one suite are all past the bound by the
    // suite's fixed charge and by nothing about themselves. The summary
    // names the costliest few, so left in they are all it has room for,
    // and every one of them names a test that is not the problem while
    // the suite that is goes unnamed.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describePlan(
        lane,
        [],
        [],
        { objectName: "manifest-x.json.gz" },
        [{
          test: { k: "unit", s: "bakery", n: "glaze > sets" },
          suite: "workspace-unit",
          cost: 706,
        }, {
          test: { k: "unit", s: "toolshed", n: "build-binary toolshed" },
          suite: "binaries",
          cost: 900,
        }],
        [{
          suite: "workspace-unit",
          fixed: 705,
          identities: 21889,
          heldNowhere: 21889,
        }],
        { manifest: manifestOf([]), selections: [], projectedSeconds: 0 },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
    }
    const printed = lines.join("\n");
    expect(printed).toContain("workspace-unit costs 11m45s before it runs");
    expect(printed).toContain("21889 tests");
    expect(printed).not.toContain("glaze > sets");
    // A suite a lane can hold still names the test that cannot fit in it.
    expect(printed).toContain("build-binary toolshed");
  });

  it("says a suite is taking a lane per test where it is", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describePlan(
        lane,
        [],
        [],
        { objectName: "manifest-x.json.gz" },
        [],
        [{
          suite: "workspace-unit",
          fixed: 250,
          identities: 12,
          heldNowhere: 0,
        }],
        { manifest: manifestOf([]), selections: [], projectedSeconds: 0 },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
    }
    expect(lines.join("\n"))
      .toContain(
        "each of the 12 tests it can still run takes a lane to itself",
      );
  });

  it("says what each batch costs and why each test is in it", () => {
    // "Why did my test not run" is the question a selected run provokes,
    // and a summary naming only the suites cannot begin to answer it.
    const entry: ManifestEntry = {
      test: { k: "unit", s: "bakery", n: "glaze > sets" },
      suite: "workspace-unit",
      unit: "runtime/bakery/glaze.test.ts",
      cost: 1.5,
      score: 0.5,
      inputs: { catches: 0, sources: 0, churn: 0 },
      flakeRate: 0,
      repeats: 1,
    };
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describePlan(
        lane,
        [{
          suite: runnable(["true"], "workspace-unit"),
          units: [{ unit: "runtime/bakery/glaze.test.ts", skip: [] }],
          runs: new Map([["runtime/bakery/glaze.test.ts", 2]]),
          projected: 0,
        }],
        ["deno"],
        { objectName: "manifest-x.json.gz" },
        [],
        [],
        {
          manifest: manifestOf([]),
          selections: [{ entry, reason: "value", repeats: 2 }],
          projectedSeconds: 96,
        },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
    }
    const printed = lines.join("\n");
    expect(printed).toContain("Projected: 1m36s");
    expect(printed).toContain("│ 3s ");
    expect(printed).toContain("value 1");
    // Every cost in this lane was measured, so the projection stands on
    // nothing but measurements and the line says only what it comes to.
    expect(printed).not.toContain("nothing has measured");
  });

  it("counts a test in its batch's own time once for each run of its unit", () => {
    // The unit runs twice because one of its tests asks for two runs, and
    // every test in it runs each time: 1.5 and 2.5 seconds, twice over.
    const [repeated, once] = manifestOf([
      { test: { k: "unit", s: "bakery", n: "glaze > sets" }, cost: 1.5 },
      { test: { k: "unit", s: "bakery", n: "glaze > cracks" }, cost: 2.5 },
    ]).entries;
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describePlan(
        lane,
        [{
          suite: runnable(["true"], "workspace-unit"),
          units: [{ unit: "runtime/bakery/glaze.test.ts", skip: [] }],
          runs: new Map([["runtime/bakery/glaze.test.ts", 2]]),
          projected: 0,
        }],
        ["deno"],
        { objectName: "manifest-x.json.gz" },
        [],
        [],
        {
          manifest: manifestOf([]),
          selections: [
            { entry: repeated!, reason: "value", repeats: 2 },
            { entry: once!, reason: "value", repeats: 1 },
          ],
          projectedSeconds: 96,
        },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
    }
    expect(lines.join("\n")).toContain("│ 8s ");
  });

  /**
   * What `describePlan` prints for a lane holding these selections
   * against a suite whose correction is `correction`, projected at 96
   * seconds.
   */
  function projectionLine(
    selections: readonly Selection[],
    correction: number,
  ): string {
    const manifest = manifestOf([]);
    manifest.calibration.suites["workspace-unit"] = {
      overhead: 0,
      correction,
      unitOverhead: 0,
    };
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describePlan(
        lane,
        [],
        ["deno"],
        { objectName: "manifest-x.json.gz" },
        [],
        [],
        { manifest, selections, projectedSeconds: 96 },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
    }
    return lines.join("\n").split("\n")
      .find((line) => line.startsWith("Projected:")) ?? "";
  }

  /** A measured entry of the workspace unit suite, costing `cost`. */
  function measured(unit: string, cost: number): ManifestEntry {
    return {
      test: { k: "unit", s: "bakery", n: `${unit} > sets` },
      suite: "workspace-unit",
      unit: `runtime/bakery/${unit}.test.ts`,
      cost,
      score: 0.5,
      inputs: { catches: 0, sources: 0, churn: 0 },
      flakeRate: 0,
      repeats: 1,
    };
  }

  /** A stand-in of that suite, charged what a suite of `costs` gives it. */
  function unmeasured(unit: string, costs: readonly number[]): ManifestEntry {
    return standIn(
      runnable(["true"], "workspace-unit"),
      `runtime/bakery/${unit}.test.ts`,
      costs,
      TEST_DIALS,
    );
  }

  it("says how much of the projection stands on unmeasured units", () => {
    // Two stand-ins beside a measured entry: one at 30 seconds run
    // twice, one at 25 run once, which is 85 of the 96 seconds
    // projected. The measured entry's own 4 are not in that figure.
    expect(
      projectionLine([
        { entry: measured("glaze", 4), reason: "value", repeats: 1 },
        { entry: unmeasured("proof", [30]), reason: "unknown", repeats: 2 },
        { entry: unmeasured("knead", [25]), reason: "unknown", repeats: 1 },
      ], 1),
    ).toBe(
      `Projected: 1m36s of ${duration(TEST_DIALS.LANE_BUDGET_SECONDS)}, ` +
        "1m25s of it charged to 2 units " +
        "nothing has measured",
    );
  });

  it("reads stand-ins' seconds through their suite's correction", () => {
    // A suite whose batches run their files in parallel has a correction
    // below one, and the packer charged the five stand-ins at that.
    // Reading their bare cost instead would report 200 seconds of a
    // 96-second projection that holds 50.
    expect(projectionLine(
      ["proof", "knead", "shape", "rise", "bake"].map((unit) => ({
        entry: unmeasured(unit, [40]),
        reason: "unknown" as const,
        repeats: 1,
      })),
      0.25,
    )).toBe(
      `Projected: 1m36s of ${duration(TEST_DIALS.LANE_BUDGET_SECONDS)}, ` +
        "50s of it charged to 5 units " +
        "nothing has measured",
    );
  });

  it("charges a stand-in only what it adds past the measured tests beside it", () => {
    // The measured unit takes 100 seconds on its own, which is more than
    // the suite's loads come to, so the stand-in beside it runs within
    // that time and the lane is charged nothing more for it.
    expect(projectionLine([
      { entry: measured("glaze", 100), reason: "value", repeats: 1 },
      { entry: unmeasured("proof", [40]), reason: "unknown", repeats: 1 },
    ], 0.25)).toBe(
      `Projected: 1m36s of ${duration(TEST_DIALS.LANE_BUDGET_SECONDS)}, ` +
        "0s of it charged to 1 unit " +
        "nothing has measured",
    );
  });

  it("reads a lone stand-in's seconds as no less than its own time", () => {
    // The correction shares a batch's tests out among its units, and a
    // batch holding one unit, run twice, takes that unit's whole time
    // twice over.
    expect(projectionLine([
      { entry: unmeasured("proof", [40]), reason: "unknown", repeats: 2 },
    ], 0.25)).toBe(
      `Projected: 1m36s of ${duration(TEST_DIALS.LANE_BUDGET_SECONDS)}, ` +
        "1m20s of it charged to 1 unit " +
        "nothing has measured",
    );
  });

  it("says it is running unselected when there is no manifest", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describePlan(
        lane,
        [],
        [],
        { absent: "the store holds no manifest" },
        [],
        [],
        { manifest: manifestOf([]), selections: [], projectedSeconds: 0 },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
    }
    expect(lines.join("\n")).toContain("the store holds no manifest");
  });

  it("names what the manifest withheld, and what came back", () => {
    const touched = { k: "unit", s: "bakery", n: "glaze > sets" };
    const untouched = { k: "unit", s: "bakery", n: "proof > rises" };
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeWithheld(
        [
          { test: touched, suite: "workspace-unit", reason: "flaky" },
          { test: untouched, suite: "workspace-unit", reason: "flaky" },
        ],
        new Map([[testIdentityKey(touched), "changed"]]),
      );
    } finally {
      console.log = log;
    }
    const printed = lines.join("\n");
    expect(printed).toContain("too noisy to judge a change by");
    // The change reaches one of them, which is very likely a fix, so it
    // runs in spite of being withheld.
    expect(printed).toContain("yes, the change reaches it");
    expect(printed).toMatch(/│ no +│/);
  });

  it("prints the end of a capability's log, saying what it dropped", async () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    const written = Array.from(
      { length: CAPABILITY_LOG_TAIL_LINES + 30 },
      (_unused, index) => `line ${index}`,
    );
    try {
      await describeCapabilityLogs(
        [{ capability: "toolshed", path: "/tmp/toolshed-1.log" }],
        () => Promise.resolve(`${written.join("\n")}\n`),
      );
    } finally {
      console.log = log;
    }
    const printed = lines.join("\n");
    expect(printed).toContain("--- toolshed log ---");
    expect(printed).toContain(
      `last ${CAPABILITY_LOG_TAIL_LINES} of ${written.length} ` +
        "line(s); 30 earlier dropped",
    );
    // The end is what a run that went wrong wrote last, so it is the end
    // that is kept.
    expect(printed).toContain(`line ${written.length - 1}`);
    expect(printed).not.toContain("line 29\n");
  });

  it("reports a log it could not read rather than throwing", async () => {
    // The lane is already failing when this runs, and a report that threw
    // would replace the failure it was printed beside.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      await describeCapabilityLogs(
        [{ capability: "toolshed", path: "/tmp/never-written.log" }],
        () => Promise.reject(new Error("no such file")),
      );
    } finally {
      console.log = log;
    }
    expect(lines.join("\n")).toContain("--- toolshed log ---");
    expect(lines.join("\n")).toContain("(unreadable:");
    expect(lines.join("\n")).toContain("no such file");
  });

  it("names the records no suite describes", () => {
    // The only report they get before the store half of the drift guard
    // fails on them on the next run on `main`.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeConflicts([{
        line: "record",
        test: { k: "integration", s: "runner", n: "attaches" },
        outcome: "pass",
        durationMs: 1,
      }]);
    } finally {
      console.log = log;
    }
    expect(lines.join("\n")).toContain(
      testIdentityKey({ k: "integration", s: "runner", n: "attaches" }),
    );
    expect(lines.join("\n")).toContain("kept as written");
  });

  it("says nothing when every record was one its suite describes", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeConflicts([]);
    } finally {
      console.log = log;
    }
    expect(lines).toEqual([]);
  });

  it("says nothing about a manifest that withheld nothing", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeWithheld([], new Map());
    } finally {
      console.log = log;
    }
    expect(lines).toEqual([]);
  });
});

describe("repeatSettled()", () => {
  it("returns why for a test that passed and failed", () => {
    expect(repeatSettled(["pass", "fail"])).toBe("it passed and failed");
    expect(repeatSettled(["fail", "pass"])).toBe("it passed and failed");
    expect(repeatSettled(["pass", "none", "fail"])).toBe(
      "it passed and failed",
    );
  });

  it("returns why for a test that failed twice running", () => {
    expect(repeatSettled(["fail", "fail"])).toBe("it failed twice running");
    expect(repeatSettled(["none", "fail", "fail"])).toBe(
      "it failed twice running",
    );
  });

  it("returns `undefined` for a test that has only passed", () => {
    expect(repeatSettled(["pass", "pass", "pass"])).toBeUndefined();
  });

  it("returns `undefined` for one failure, or two failures apart", () => {
    expect(repeatSettled(["fail"])).toBeUndefined();
    expect(repeatSettled(["fail", "none", "fail"])).toBeUndefined();
  });

  it("returns `undefined` for passes that recorded nothing", () => {
    expect(repeatSettled(["none", "none"])).toBeUndefined();
  });
});

describe("a unit's repeats", () => {
  const unit = "runtime/bakery/glaze.test.ts";
  const lane = {
    lane: 1,
    of: 1,
    full: false,
    dryRun: false,
    laneCount: false,
    root: REPOSITORY,
  };

  /**
   * A command that records, for each test of `script`, the outcome its list
   * gives for the number of times the command has run, which it counts in
   * `counter`, and exits as those records say.
   */
  function scripted(
    counter: string,
    script: Record<string, readonly ("pass" | "fail" | "none")[]>,
  ): string[] {
    return [
      Deno.execPath(),
      "eval",
      `const at = ${JSON.stringify(counter)};
       const run = Number(Deno.readTextFileSync(at) || "0");
       Deno.writeTextFileSync(at, String(run + 1));
       const script = ${JSON.stringify(script)};
       const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
       let failed = false;
       for (const [n, outcomes] of Object.entries(script)) {
         const outcome = outcomes[run] ?? "pass";
         if (outcome === "none") continue;
         failed ||= outcome === "fail";
         Deno.writeTextFileSync(
           \`\${dir}/fragment-\${crypto.randomUUID()}.ndjson\`,
           JSON.stringify({
             line: "record",
             test: { k: "unit", s: "bakery", n },
             outcome,
             durationMs: 1,
           }) + "\\n",
         );
       }
       if (failed) Deno.exit(1);`,
    ];
  }

  /**
   * Runs one batch of the unit, with each test of `script` asking for the
   * repeats `repeats` gives it, and returns how many passes ran, what the
   * batch says it left out, the outcomes it recorded by test, and the number
   * of passes it measured.
   */
  async function batchOf(
    script: Record<string, readonly ("pass" | "fail" | "none")[]>,
    repeats: Record<string, number>,
  ) {
    const counter = await Deno.makeTempFile({ prefix: "repeats-" });
    const workDir = await Deno.makeTempDir({ prefix: "repeats-work-" });
    const spool = await Deno.makeTempDir({ prefix: "repeats-spool-" });
    const log = console.log;
    console.log = () => {};
    try {
      const glaze = suite({
        id: "workspace-unit",
        units: [unit],
        locate: () => ({ level: "unit" as const, unit }),
        command: (_units, context) =>
          Promise.resolve([{
            command: scripted(counter, script),
            cwd: context.root,
          }]),
      });
      const names = Object.keys(script);
      const manifest = manifestOf(
        names.map((n) => ({ test: { k: "unit", s: "bakery", n }, unit })),
      );
      const [batch] = batchesOf(
        [glaze],
        pricedFor([glaze], manifest),
        manifest.entries.map((entry) => ({
          entry,
          reason: "value" as const,
          repeats: repeats[entry.test.n] ?? 1,
        })),
      );
      const result = await runBatch(batch!, lane, workDir, spool, {});
      const spooled: TestRecord[] = [];
      for await (const file of Deno.readDir(spool)) {
        const text = await Deno.readTextFile(`${spool}/${file.name}`);
        for (const line of text.split("\n")) {
          if (line.startsWith("{")) spooled.push(JSON.parse(line));
        }
      }
      const outcomes: Record<string, string[]> = {};
      for (const record of result.records) {
        (outcomes[record.test.n] ??= []).push(record.outcome);
      }
      return {
        passes: Number(await Deno.readTextFile(counter)),
        settled: result.settled,
        outcomes,
        measuredPasses: spooled.find((record) =>
          record.test.n ===
            batchMeasurementName("workspace-unit", false, "passes")
        )?.durationMs,
      };
    } finally {
      console.log = log;
      await Deno.remove(counter);
      await Deno.remove(workDir, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
  }

  it("stops once the test asking for them has passed and failed", async () => {
    const { passes, settled } = await batchOf(
      { "glaze > sets": ["pass", "fail"] },
      { "glaze > sets": 5 },
    );
    expect(passes).toBe(2);
    expect(settled).toEqual([{
      unit,
      skipped: 3,
      why: ["glaze > sets: it passed and failed"],
    }]);
  });

  it("stops once the test asking for them has failed twice running", async () => {
    const { passes, settled } = await batchOf(
      { "glaze > sets": ["fail", "fail", "fail", "fail", "fail"] },
      { "glaze > sets": 5 },
    );
    expect(passes).toBe(2);
    expect(settled).toEqual([{
      unit,
      skipped: 3,
      why: ["glaze > sets: it failed twice running"],
    }]);
  });

  it("makes every repeat of a test that only passes", async () => {
    const { passes, settled } = await batchOf(
      { "glaze > sets": [] },
      { "glaze > sets": 5 },
    );
    expect(passes).toBe(5);
    expect(settled).toEqual([]);
  });

  it("keeps repeating while another test asking for them has not settled", async () => {
    const { passes, settled } = await batchOf(
      { "glaze > sets": ["pass", "fail"], "glaze > browns": [] },
      { "glaze > sets": 4, "glaze > browns": 4 },
    );
    expect(passes).toBe(4);
    expect(settled).toEqual([]);
  });

  it("keeps a test settled through later passes that record nothing for it", async () => {
    // `sets` settles by failing twice and then records nothing, while
    // `browns` keeps the unit repeating until it disagrees in the fourth.
    const { passes, settled } = await batchOf(
      {
        "glaze > sets": ["fail", "fail", "none", "none", "none"],
        "glaze > browns": ["pass", "pass", "pass", "fail"],
      },
      { "glaze > sets": 5, "glaze > browns": 5 },
    );
    expect(passes).toBe(4);
    expect(settled).toEqual([{
      unit,
      skipped: 1,
      why: [
        "glaze > sets: it failed twice running",
        "glaze > browns: it passed and failed",
      ],
    }]);
  });

  it("stops for the tests that asked, whatever the others in the unit do", async () => {
    // `browns` asked for one run, so what it comes to says nothing about
    // whether `sets` needs more.
    const { passes } = await batchOf(
      { "glaze > sets": ["fail", "fail"], "glaze > browns": [] },
      { "glaze > sets": 4 },
    );
    expect(passes).toBe(2);
  });

  it("records every pass it made, with its outcome, and counts those passes", async () => {
    const { outcomes, measuredPasses } = await batchOf(
      { "glaze > sets": ["pass", "fail"] },
      { "glaze > sets": 5 },
    );
    expect(outcomes).toEqual({ "glaze > sets": ["pass", "fail"] });
    expect(measuredPasses).toBe(2);
  });

  it("names what it left out in the lane's summary, as no failure of its own", async () => {
    const root = await Deno.makeTempDir({ prefix: "lane-repeats-" });
    const counter = await Deno.makeTempFile({ prefix: "repeats-" });
    const lines: string[] = [];
    const log = console.log;
    const restore = setEnv({
      RUNNER_TEMP: undefined,
      GITHUB_ACTIONS: undefined,
      GITHUB_STEP_SUMMARY: undefined,
    });
    console.log = (line: string) => lines.push(line);
    try {
      const glaze = suite({
        id: "workspace-unit",
        units: [unit],
        locate: () => ({ level: "unit" as const, unit }),
        command: (_units, context) =>
          Promise.resolve([{
            command: scripted(counter, { "glaze > sets": ["pass", "fail"] }),
            cwd: context.root,
          }]),
      });
      const manifest = manifestOf([{ repeats: 5, flakeRate: 0.5 }]);
      const ok = await runLane({
        lane: 1,
        of: 1,
        full: true,
        dryRun: false,
        laneCount: false,
        root,
        at: "2026-09-01T00:00:00Z",
      }, {
        repository: {
          ...BAKERY,
          aliases: noAliasesFrom(root),
          topology: () => Promise.resolve([glaze]),
        },
        manifest: () =>
          Promise.resolve({ manifest, objectName: "manifest-fixture.json.gz" }),
        spool: () => undefined,
      });
      const printed = lines.join("\n");
      expect(printed).toContain("Left out, which is not a failure:");
      expect(printed).toContain(
        `workspace-unit ${unit}: 3 of 5 runs not needed, because ` +
          "glaze > sets: it passed and failed",
      );
      expect(Number(await Deno.readTextFile(counter))).toBe(2);
      // The lane fails for the failure the test recorded, which nothing
      // excuses here, and for nothing else.
      expect(ok).toBe(false);
      expect(printed).not.toContain("ran no test");
    } finally {
      console.log = log;
      restore();
      await Deno.remove(counter);
      await Deno.remove(root, { recursive: true });
    }
  });
});

describe("a lane told to stop", () => {
  /** What one pass of a suite records: a test passing or failing, or none. */
  type Outcome = "pass" | "fail" | "nothing";

  /**
   * A suite of one unit, each of whose passes records what `outcome` says
   * for the number of times the suite has been asked to run.
   */
  function recording(
    id: string,
    passes: string[],
    stop: () => void,
    outcome: (asked: number) => Outcome = () => "pass",
  ): Suite {
    const unit = `runtime/bakery/${id}.test.ts`;
    let asked = 0;
    return suite({
      id,
      needs: [TEST_PLATFORM.id],
      units: [unit],
      locate: () => ({ level: "unit" as const, unit }),
      command: (_units, context) => {
        passes.push(id);
        stop();
        asked += 1;
        const recorded = outcome(asked);
        if (recorded === "nothing") {
          return Promise.resolve([{
            command: [Deno.execPath(), "eval", "0"],
            cwd: context.root,
          }]);
        }
        const record = JSON.stringify({
          line: "record",
          test: { k: "unit", s: "bakery", n: `${id} > sets` },
          outcome: recorded,
          durationMs: 1,
        });
        return Promise.resolve([{
          command: [
            Deno.execPath(),
            "eval",
            `Deno.writeTextFileSync(
              Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
              ${JSON.stringify(record + "\n")},
            );
            Deno.exit(${recorded === "fail" ? 1 : 0});`,
          ],
          cwd: context.root,
        }]);
      },
    });
  }

  /**
   * Runs a lane of three suites, in descending order of cost, sending it a
   * signal as the pass numbered `stopAt` begins. `first` runs `repeats` times,
   * and records what `outcome` says. Returns whether it passed, the passes it
   * began, what it printed, and what it spooled about itself.
   */
  async function lane(
    stopAt: number,
    { repeats = 1, outcome }: {
      repeats?: number;
      outcome?: (asked: number) => Outcome;
    } = {},
  ) {
    const root = await Deno.makeTempDir({ prefix: "lane-stop-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-stop-spool-" });
    const passes: string[] = [];
    const stop = new LaneStop();
    const stopping = () => {
      if (passes.length === stopAt) stop.receive("SIGINT");
    };
    const lines: string[] = [];
    const log = console.log;
    const restore = setEnv({
      RUNNER_TEMP: undefined,
      GITHUB_ACTIONS: undefined,
      GITHUB_STEP_SUMMARY: undefined,
    });
    console.log = (line: string) => lines.push(line);
    try {
      const entry = (id: string, cost: number, repeats = 1) => ({
        test: { k: "unit", s: "bakery", n: `${id} > sets` },
        suite: id,
        unit: `runtime/bakery/${id}.test.ts`,
        cost,
        repeats,
      });
      const ok = await runLane({
        lane: 1,
        of: 1,
        full: true,
        dryRun: false,
        laneCount: false,
        root,
        at: "2026-09-01T00:00:00Z",
      }, {
        repository: {
          ...BAKERY,
          aliases: noAliasesFrom(root),
          topology: () =>
            Promise.resolve([
              recording("first", passes, stopping, outcome),
              recording("second", passes, stopping),
              recording("third", passes, stopping),
            ]),
        },
        manifest: () =>
          Promise.resolve({
            manifest: manifestOf([
              entry("first", 30, repeats),
              entry("second", 20),
              entry("third", 10),
            ]),
            objectName: "manifest-fixture.json.gz",
          }),
        spool: () => spool,
        stop: () => stop,
      });
      const measured = (await Promise.all(
        (await Array.fromAsync(Deno.readDir(spool)))
          .filter((entry) => entry.isFile)
          .map((entry) => Deno.readTextFile(`${spool}/${entry.name}`)),
      )).join("").split("\n").filter((line) => line.length > 0)
        .map((line) => JSON.parse(line) as TestRecord)
        .filter((record) => isLaneMeasurement(record.test));
      return { ok, passes, printed: lines.join("\n"), measured };
    } finally {
      console.log = log;
      restore();
      await Deno.remove(root, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
  }

  it("fails, and its summary names the pass it was running", async () => {
    const { ok, printed } = await lane(2);
    expect(ok).toBe(false);
    expect(printed).toContain("Stopped by SIGINT before finishing its plan.");
    expect(printed).toContain("It was running second, pass 1 of 1.");
  });

  it("records, for a batch it cut short, how long it had run and the part of its plan it reached", async () => {
    // A full run measures coverage. `first` was to run twice, at thirty
    // seconds a run. Its first pass recorded nothing, which leaves it
    // asking for the second, and the stop came as that one was set up,
    // before it started a command, so the part it reached is the first
    // pass.
    const { measured } = await lane(2, {
      repeats: 2,
      outcome: (asked) => asked === 1 ? "nothing" : "pass",
    });
    const figure = (kind: BatchMeasurementKind) =>
      measured.find((record) =>
        record.test.n === batchMeasurementName("first", true, kind)
      );
    // Its own figures describe only what it ran, and pass nothing on; the
    // floor beside them says they bound the pass it made.
    expect(
      (["units", "passes", "priced", "spent", "stoppedFloor"] as const)
        .map((kind) => [kind, figure(kind)?.outcome]),
    ).toEqual([
      ["units", "fail"],
      ["passes", "fail"],
      ["priced", "fail"],
      ["spent", "fail"],
      ["stoppedFloor", "pass"],
    ]);
    expect(
      (["units", "passes", "priced", "stoppedFloor"] as const)
        .map((kind) => figure(kind)?.durationMs),
    ).toEqual([1, 1, 30_000, 30_000]);
  });

  it("records the bound of a batch it cut short as failed where a pass of it failed", async () => {
    // A batch that waited out a failing test says nothing of what running
    // the suite costs, as a measurement of one would not.
    const { measured } = await lane(2, {
      repeats: 2,
      outcome: (asked) => asked === 1 ? "fail" : "pass",
    });
    const floor = measured.find((record) =>
      record.test.n === batchMeasurementName("first", true, "stoppedFloor")
    );
    expect(floor?.outcome).toBe("fail");
  });

  it("records no bound for a batch the stop did not cut short", async () => {
    const { measured } = await lane(2);
    expect(
      measured.some((record) =>
        record.test.n === batchMeasurementName("first", true, "stoppedFloor")
      ),
    ).toBe(false);
  });

  it("names the batches it did not start", async () => {
    const { passes, printed } = await lane(2);
    expect(passes).toEqual(["first", "second"]);
    expect(printed).toContain("It did not start: third.");
  });

  it("names no batch as unstarted where it began them all", async () => {
    const { printed } = await lane(3);
    expect(printed).not.toContain("It did not start");
  });

  it("reports nothing it stopped as having run no test", async () => {
    const { printed } = await lane(2);
    expect(printed).not.toContain("ran no test");
  });

  it("reports a unit that ran no test in a pass the stop did not cut short", async () => {
    const { printed } = await lane(2, {
      repeats: 2,
      outcome: (asked) => asked === 1 ? "nothing" : "pass",
    });
    expect(printed).toContain("It was running first, pass 2 of 2.");
    expect(printed).toContain(
      "FAIL first runtime/bakery/first.test.ts: ran no test",
    );
  });

  it("says it was stopped while rerunning failures, once every batch had run", async () => {
    // A test failing in its one pass is run again after every batch, which
    // is the fourth time a suite here is asked to run.
    const { ok, passes, printed } = await lane(4, { outcome: () => "fail" });
    expect(passes).toEqual(["first", "second", "third", "first"]);
    expect(ok).toBe(false);
    expect(printed).toContain(
      "Stopped by SIGINT while rerunning failures, with every batch run.",
    );
    expect(printed).not.toContain("before finishing its plan");
  });
});

describe("what a lane's dry run names for its job", () => {
  it("names every capability its share opens, and none it does not, as a step output", async () => {
    // The oven is built on Deno, so a lane opening it opens both. The suite
    // needing jq has nothing to run, so no lane opens jq.
    const oven: Capability = {
      id: "oven",
      description: "an oven",
      needs: ["deno"],
      open: () => Promise.resolve(exported({})),
    };
    const output = await Deno.makeTempFile({ prefix: "lane-output-" });
    const restore = setEnv({ GITHUB_OUTPUT: output });
    const log = console.log;
    console.log = () => {};
    try {
      expect(
        await runLane({
          lane: 1,
          of: 1,
          full: true,
          dryRun: true,
          laneCount: false,
          root: REPOSITORY,
          at: "2026-09-01T00:00:00Z",
        }, {
          repository: {
            ...BAKERY,
            capabilities: new Map([...BAKERY.capabilities, ["oven", oven]]),
            topology: () =>
              Promise.resolve([
                suite({
                  id: "workspace-unit",
                  needs: ["oven", TEST_PLATFORM.id],
                  units: ["runtime/bakery/glaze.test.ts"],
                }),
                suite({ id: "jq-checks", needs: ["jq", TEST_PLATFORM.id] }),
              ]),
          },
          manifest: () => Promise.resolve({ manifest: manifestOf([{}]) }),
        }),
      ).toBe(true);
    } finally {
      console.log = log;
      restore();
    }
    expect(await Deno.readTextFile(output)).toBe(
      `${LANE_CAPABILITIES_OUTPUT}=["${TEST_PLATFORM.id}","deno","oven"]\n`,
    );
    await Deno.remove(output);
  });
});

describe("annotateNotRun()", () => {
  /** What it prints, inside a job or not, with `annotated` raised already. */
  function annotating(
    reason: string,
    inJob: boolean,
    annotated = new Set<string>(),
  ): string[] {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      annotateNotRun(
        "cli-fuse",
        reason,
        annotated,
        (name) => inJob && name === "GITHUB_ACTIONS" ? "true" : undefined,
      );
    } finally {
      console.log = log;
    }
    return lines;
  }

  it("prints an annotation naming the suite, with its reason on one line", () => {
    expect(annotating("did not run, because\nit stalled", true)).toEqual([
      "::error title=cli-fuse::did not run, because%0Ait stalled",
    ]);
  });

  it("prints nothing outside a job", () => {
    expect(annotating("did not run", false)).toEqual([]);
  });

  it("counts itself among what the lane has annotated", () => {
    const annotated = new Set<string>();
    annotating("did not run", true, annotated);
    expect(annotated.size).toBe(1);
  });

  it("prints nothing once the lane has annotated all it may", () => {
    const annotated = new Set(
      Array.from({ length: ANNOTATED_FAILURES }, (_, i) => `test ${i}`),
    );
    expect(annotating("did not run", true, annotated)).toEqual([]);
  });
});

describe("planning a lane the manifest chose", () => {
  const root = REPOSITORY;

  /**
   * A tree of two suites of units, one of which declares a file and a
   * leaf unavailable and measures its member, and a suite of gates.
   */
  const units = (directory: string, count: number) =>
    Array.from({ length: count }, (_, i) => `${directory}/t${i}.test.ts`);
  const bakery = units("runtime/bakery", 12);
  const lanesTree = [
    suite({
      id: "workspace-unit",
      units: bakery,
      unavailable: [
        { unit: bakery[0]!, reason: "it needs an oven nobody has" },
        { unit: bakery[1]!, leafName: "sets twice", reason: "it is slow" },
      ],
      measured: [{
        member: "runtime/bakery",
        reachedBy: ["runtime/bakery/"],
        units: bakery,
      }],
    }),
    suite({ id: "runner-unit", units: units("runtime/oven", 8) }),
    suite({
      id: "repo-gates",
      units: ["deno-fmt", "deno-lint"],
      whole: ["deno-fmt", "deno-lint"],
    }),
  ];
  const tree = [
    ...lanesTree,
    coverageGateSuite(lanesTree, [
      { name: "runtime/bakery", scope: "bakery", sources: ["runtime/bakery"] },
    ]),
  ];
  const repository = { ...BAKERY, topology: () => Promise.resolve(tree) };

  /** What a lane prints, with the store answering as a case describes. */
  async function planned(
    entries: readonly Partial<ManifestEntry>[],
    lane = 1,
  ): Promise<string> {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      await runLane(
        {
          lane,
          of: 5,
          full: false,
          dryRun: true,
          laneCount: false,
          root,
          at: "2026-09-01T00:00:00Z",
        },
        {
          repository,
          manifest: () =>
            Promise.resolve({
              manifest: manifestOf(entries),
              objectName: "manifest-fixture.json.gz",
            }),
        },
      );
    } finally {
      console.log = log;
    }
    return lines.join("\n");
  }

  it("refuses a lane the plan has no share for", async () => {
    // Taking an empty share instead would run nothing and exit zero,
    // reporting a pass over a set no lane ran.
    await expect(runLane(
      {
        lane: 3,
        of: 2,
        full: false,
        dryRun: true,
        laneCount: false,
        root,
        at: "2026-09-01T00:00:00Z",
      },
      {
        repository,
        manifest: () =>
          Promise.resolve({
            manifest: manifestOf([{}]),
            objectName: "manifest-fixture.json.gz",
          }),
      },
    )).rejects.toThrow("lane 3 has no share of a plan for 2 lanes");
  });

  it("names the manifest it planned from", async () => {
    const printed = await planned([]);
    expect(printed).toContain("manifest-fixture.json.gz");
  });

  it("gives the five lanes the whole corpus, and no unit twice", async () => {
    // Every lane packs the same manifest over the same inputs and takes
    // its own share, so the five partition the work by construction
    // rather than by anything coordinating them.
    const counted = (printed: string): number =>
      printed.split("\n")
        .map((line) => /^│ \S+ +│ (\d+) +│ /.exec(line))
        .reduce((total, row) => total + (row === null ? 0 : Number(row[1])), 0);
    let placed = 0;
    for (const lane of [1, 2, 3, 4, 5]) {
      placed += counted(await planned([], lane));
    }
    // A gate is a verdict rather than lane work, so no lane places one.
    const suites = tree.filter((suite) => suite.judges === undefined);
    const available = suites.reduce(
      (total, suite) =>
        total + suite.units.length -
        suite.unavailable.filter((entry) => entry.leafName === undefined)
          .length,
      0,
    );
    expect(placed).toBe(available);
  });

  it("runs everything when the store has no manifest to give", async () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      await runLane(
        {
          lane: 1,
          of: 5,
          full: false,
          dryRun: true,
          laneCount: false,
          root,
        },
        {
          repository,
          manifest: () =>
            Promise.resolve({ absent: "the store holds no manifest" }),
        },
      );
    } finally {
      console.log = log;
    }
    // A lane with no manifest runs the mandatory set plus a
    // deterministic slice rather than failing, so pull requests keep
    // flowing while the store holds nothing to read. Every lane of a run
    // gets that answer from the store alike, so they pack alike.
    const printed = lines.join("\n");
    expect(printed).toContain("the store holds no manifest");
    expect(printed).toContain("workspace-unit");
  });

  /** A store no listing or read could reach. */
  const unreachable: LaneDeps = {
    repository,
    manifest: () =>
      Promise.resolve({
        absent: "listing failed: connection reset",
        unreachable: true,
      }),
  };

  it("refuses to pack when the store could not be read", async () => {
    // A store one lane could not reach is one the lane beside it may have
    // read, and a lane packing without the manifest its siblings packed
    // from lays out a different plan: a test each plan puts in the
    // other's lanes runs in neither.
    const refused = runLane(
      {
        lane: 1,
        of: 5,
        full: false,
        dryRun: true,
        laneCount: false,
        root,
      },
      unreachable,
    );
    await expect(refused).rejects.toThrow(
      "the manifest store could not be read",
    );
    await expect(refused).rejects.toThrow("connection reset");
  });

  it("refuses to count a full run's lanes when the store could not be read", async () => {
    // The full run's count is planned from the same reading, so it
    // refuses too rather than counting lanes for a plan no lane follows.
    const refused = main(["--full", "--lane-count"], {
      ...unreachable,
      root,
      pinSeed: () => {},
    });
    await expect(refused).rejects.toThrow(
      "the manifest store could not be read",
    );
    await expect(refused).rejects.toThrow("connection reset");
  });
});

describe("the lane's own housekeeping", () => {
  const root = REPOSITORY;

  it("reads the manifest from the repository's own store where none is given", async () => {
    // The lane runs in a process of its own that is refused the network,
    // so the store it asks is the one the refusal it reports names, and
    // nothing reaches a real store.
    const program = `
      import { main } from ${
      JSON.stringify(import.meta.resolve("./ci-lane.ts"))
    };
      import { TEST_PLATFORM, testRepository } from ${
      JSON.stringify(import.meta.resolve("./test-selection/testing.ts"))
    };
      await Deno.permissions.revoke({ name: "net" });
      Deno.exitCode = await main(["--full", "--lane-count"], {
        repository: testRepository({
          // A platform to count lanes on, whose plan reads the manifest.
          topology: () => Promise.resolve([{
            id: "probe",
            recordSurfaces: [],
            needs: [TEST_PLATFORM.id],
            units: [],
            unavailable: [],
            whole: [],
            locate: () => undefined,
            command: () => Promise.resolve([]),
          }]),
          store: {
            bucket: "oven-bucket",
            records: "oven/test-records",
            selection: "oven/test-selection",
          },
        }),
        root: ${JSON.stringify(REPOSITORY)},
      });`;
    const result = await runDenoCommandWithTemporaryLock({
      root: REPOSITORY,
      args: (lock) => ["eval", `--lock=${lock}`, program],
    });
    const stderr = new TextDecoder().decode(result.stderr);
    expect(result.code).toBe(1);
    expect(stderr).toContain("the manifest store could not be read");
    expect(stderr).toContain("listing oven/test-selection/");
    expect(stderr).toContain("storage.googleapis.com");
  });

  it("answers with the status the job would exit with", async () => {
    const log = console.log;
    const err = console.error;
    console.log = () => {};
    console.error = () => {};
    try {
      // A command line this cannot read is a usage error rather than a
      // lane that ran nothing and reported success, and nothing asks
      // where the manifest is on the way there.
      let asked = 0;
      expect(
        await main(["--shard", "1/5"], {
          repository: BAKERY,
          root: REPOSITORY,
          manifest: () => {
            asked += 1;
            return Promise.resolve({ manifest: manifestOf([{}]) });
          },
          pinSeed: () => {},
        }),
      ).toBe(2);
      expect(asked).toBe(0);
      expect(
        await main(
          ["--lane", "1", "--of", "1", "--full", "--dry-run"],
          {
            root: REPOSITORY,
            pinSeed: () => {},
            repository: {
              ...BAKERY,
              topology: () =>
                Promise.resolve([
                  suite({
                    id: "workspace-unit",
                    units: ["runtime/bakery/glaze.test.ts"],
                  }),
                ]),
            },
            manifest: () => Promise.resolve({ manifest: manifestOf([{}]) }),
          },
        ),
      ).toBe(0);
    } finally {
      console.log = log;
      console.error = err;
    }
  });

  it("reads the two flags that carry no value", () => {
    const options = parseLaneArgs(
      ["--platform", "kiln", "--full", "--dry-run", "--lane", "2"],
      "/repo",
    );
    expect(options?.full).toBe(true);
    expect(options?.dryRun).toBe(true);
    expect(parseLaneArgs(["--base"], "/repo")).toBeUndefined();
  });

  /** An empty repository, and a way to run git in it. */
  async function scratchRepository() {
    const repo = await Deno.makeTempDir({ prefix: "lane-diff-" });
    const git = (...args: string[]) =>
      new Deno.Command("git", {
        args,
        cwd: repo,
        env: {
          ...Deno.env.toObject(),
          GIT_AUTHOR_NAME: "A",
          GIT_AUTHOR_EMAIL: "a@example.com",
          GIT_COMMITTER_NAME: "A",
          GIT_COMMITTER_EMAIL: "a@example.com",
        },
        stdout: "null",
        stderr: "null",
      }).output();
    await git("init", "-q");
    return { repo, git };
  }

  it("takes the files a change touched from the diff", async () => {
    const { repo, git } = await scratchRepository();
    await Deno.writeTextFile(`${repo}/kept.ts`, "a");
    await git("add", ".");
    await git("commit", "-q", "-m", "first");
    await git("branch", "base");
    await Deno.writeTextFile(`${repo}/added.test.ts`, "b");
    await git("add", ".");
    await git("commit", "-q", "-m", "second");
    expect([...await changedFiles(repo, "base")]).toEqual(["added.test.ts"]);
    // With no base there is no change to speak of, which is what the
    // full run on `main` asks for.
    expect([...await changedFiles(repo, undefined)]).toEqual([]);
    // A diff that cannot be taken is not a change-free pull request:
    // reading it as one would drop every changed unit without a word.
    await expect(changedFiles(repo, "no-such-ref")).rejects.toThrow(
      "cannot diff",
    );
    await Deno.remove(repo, { recursive: true });
  });

  it("takes both paths of a file the change moved", async () => {
    // A declaration naming the directory a file left reaches the change,
    // so the path it left is one the change touched.
    const { repo, git } = await scratchRepository();
    await Deno.mkdir(`${repo}/declared`);
    await Deno.writeTextFile(`${repo}/declared/kept.jsonl`, "a line\n");
    await git("add", ".");
    await git("commit", "-q", "-m", "first");
    await git("branch", "base");
    await git("mv", "declared/kept.jsonl", "moved.jsonl");
    await git("commit", "-q", "-m", "second");
    expect([...await changedFiles(repo, "base")].sort()).toEqual([
      "declared/kept.jsonl",
      "moved.jsonl",
    ]);
    await Deno.remove(repo, { recursive: true });
  });

  it("takes the files the default branch gained since the manifest's commit", async () => {
    // A pull request is tested as its merge into the default branch, so
    // the tree holds what the default branch gained since the branch was
    // cut as well as what the change added. Of those, only what the
    // default branch gained after the manifest's commit is a file the
    // manifest is too old to know.

    const { repo, git } = await scratchRepository();
    await Deno.writeTextFile(`${repo}/kept.ts`, "a");
    await Deno.writeTextFile(`${repo}/gone.test.ts`, "d");
    await git("add", ".");
    await git("commit", "-q", "-m", "first");
    await git("tag", "published");
    await git("branch", "base");
    await Deno.writeTextFile(`${repo}/added.test.ts`, "b");
    await git("add", ".");
    await git("commit", "-q", "-m", "the change");
    await git("checkout", "-q", "base");
    await Deno.writeTextFile(`${repo}/landed.test.ts`, "c");
    await Deno.remove(`${repo}/gone.test.ts`);
    await git("add", "-A", ".");
    await git("commit", "-q", "-m", "on the default branch");
    await git("checkout", "-q", "-");
    await git("merge", "-q", "--no-edit", "base");
    const commitOf = async (ref: string) =>
      new TextDecoder().decode(
        (await new Deno.Command("git", {
          args: ["rev-parse", ref],
          cwd: repo,
          stdout: "piped",
        }).output()).stdout,
      ).trim();
    const published = await commitOf("published");
    expect([...await landedFiles(repo, "base", published)]).toEqual([
      "landed.test.ts",
    ]);
    expect([...await landedFiles(repo, "base", published.toUpperCase())])
      .toEqual(["landed.test.ts"]);
    // A change branched off before the manifest's commit gained nothing
    // from after it, and a file the default branch deleted since is not
    // one it gained.
    expect([...await landedFiles(repo, "published", await commitOf("base"))])
      .toEqual([]);
    // With no base there is no change, and with no manifest's commit
    // nothing is known to have landed since it.
    expect([...await landedFiles(repo, undefined, published)]).toEqual([]);
    expect([...await landedFiles(repo, "base", undefined)]).toEqual([]);
    expect([...await landedFiles(repo, "base", "unknown")]).toEqual([]);
    expect([...await landedFiles(repo, "base", "f".repeat(40))]).toEqual([]);
    // A manifest is untrusted, so what it names as its commit reaches git
    // only as an object id, and never as anything git reads as an option.
    expect([...await landedFiles(repo, "base", "--output=written")])
      .toEqual([]);
    expect([...await landedFiles(repo, "base", "published")]).toEqual([]);
    expect(await exists(`${repo}/written`)).toBe(false);
    // A lane that read fewer files than its siblings would pack a plan
    // they are not following, so a git that failed is not read as one
    // that found no such commit.
    await expect(
      gainedSince(() => Promise.reject(new Error("git died")), published, "x"),
    ).rejects.toThrow("git died");
    await expect(landedFiles(repo, "no-such-ref", published)).rejects
      .toThrow(`cannot list the files no-such-ref gained after ${published}`);
    await Deno.remove(repo, { recursive: true });
  });

  it("writes the plan into the job summary as well as the log", async () => {
    const summary = await Deno.makeTempFile({ prefix: "summary-" });
    const previous = Deno.env.get("GITHUB_STEP_SUMMARY");
    Deno.env.set("GITHUB_STEP_SUMMARY", summary);
    const log = console.log;
    console.log = () => {};
    try {
      describePlan(
        {
          lane: 1,
          of: 5,
          full: false,
          dryRun: true,
          laneCount: false,
          root,
        },
        [],
        [],
        { objectName: "manifest-x.json.gz" },
        [],
        [],
        { manifest: manifestOf([]), selections: [], projectedSeconds: 0 },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
      if (previous === undefined) Deno.env.delete("GITHUB_STEP_SUMMARY");
      else Deno.env.set("GITHUB_STEP_SUMMARY", previous);
    }
    expect(await Deno.readTextFile(summary)).toContain("manifest-x.json.gz");
    await Deno.remove(summary);
  });

  it("names the costliest of what no lane can run, and counts the rest", async () => {
    // A cost model charging a whole suite more than a lane can hold puts
    // every test in that suite on this list. A bullet each is more than
    // a job summary holds, and GitHub drops a summary past its bound
    // whole rather than shortening it.
    const summary = await Deno.makeTempFile({ prefix: "summary-" });
    const previous = Deno.env.get("GITHUB_STEP_SUMMARY");
    Deno.env.set("GITHUB_STEP_SUMMARY", summary);
    const log = console.log;
    console.log = () => {};
    // Cheapest first, so an order the summary keeps as given would show.
    const tooSlow = Array.from({ length: 25 }, (_, at) => ({
      test: { k: "unit" as const, s: "memory", n: `test ${at}` },
      suite: "workspace-unit",
      cost: 900 + at,
    }));
    try {
      describePlan(
        {
          lane: 1,
          of: 5,
          full: false,
          dryRun: true,
          laneCount: false,
          root,
        },
        [],
        [],
        { objectName: "manifest-x.json.gz" },
        tooSlow,
        [],
        { manifest: manifestOf([]), selections: [], projectedSeconds: 0 },
        TEST_DIALS.LANE_BUDGET_SECONDS,
        TEST_DIALS,
      );
    } finally {
      console.log = log;
      if (previous === undefined) Deno.env.delete("GITHUB_STEP_SUMMARY");
      else Deno.env.set("GITHUB_STEP_SUMMARY", previous);
    }
    const held = await Deno.readTextFile(summary);
    const named = held.split("\n").filter((line) => line.startsWith("- work"));
    const count = TEST_DIALS.NAMED_UNSCHEDULABLE;
    expect(named).toHaveLength(count);
    expect(named[0]).toContain("test 24");
    expect(named[0]).toContain("15m24s");
    expect(named.at(-1)).toContain(`test ${tooSlow.length - count}`);
    expect(held).toContain(`- and ${tooSlow.length - count} more`);
    await Deno.remove(summary);
  });

  it("fails a lane whose coverage would not convert", async () => {
    // A conversion that lost a tracked file leaves a report every line
    // of which reads as uncovered, so a gate scored from it would fail
    // somebody for a report that was never complete.
    const root = await Deno.makeTempDir({ prefix: "lane-convert-" });
    const temp = await Deno.makeTempDir({ prefix: "lane-tmp-" });
    const restore = setEnv({ TMPDIR: temp, RUNNER_TEMP: undefined });
    const dir =
      `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/workspace-unit/runtime__bakery`;
    await Deno.mkdir(dir, { recursive: true });
    await Deno.writeTextFile(`${dir}/broken.json`, "this is not a profile");
    const bare: Suite = {
      id: "workspace-unit",
      recordSurfaces: [{ kind: "unit", scope: "bakery" }],
      needs: [TEST_PLATFORM.id],
      units: [],
      unavailable: [],
      whole: [],
      locate: () => undefined,
      command: () => Promise.resolve([]),
    };
    const log = console.log;
    console.log = () => {};
    let ok: boolean;
    try {
      ok = await runLane({
        lane: 1,
        of: 1,
        full: true,
        dryRun: false,
        laneCount: false,
        root,
        at: "2026-09-01T00:00:00Z",
      }, {
        repository: {
          ...BAKERY,
          topology: () => Promise.resolve([bare]),
        },
        manifest: ({ at }) =>
          Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
        // The lane ends red, and what it records about itself would
        // otherwise land in the spool of the run testing it, as a failure
        // of that run.
        spool: () => undefined,
      });
    } finally {
      console.log = log;
      restore();
    }
    expect(ok).toBe(false);
    await Deno.remove(temp, { recursive: true });
    await Deno.remove(root, { recursive: true });
  });

  it("gives its work directory back when a capability will not open", async () => {
    // The directory belongs to the lane from the moment it exists, so a
    // capability that refuses is not a reason to leave one behind.
    const root = await Deno.makeTempDir({ prefix: "lane-caps-" });
    const temp = await Deno.makeTempDir({ prefix: "lane-tmp-" });
    const restore = setEnv({ TMPDIR: temp, RUNNER_TEMP: undefined });
    const wanting: Suite = {
      id: "wanting",
      recordSurfaces: [{ kind: "unit", scope: "wanting" }],
      needs: ["nothing-opens-this", TEST_PLATFORM.id],
      units: ["runtime/bakery/glaze.test.ts"],
      unavailable: [],
      whole: [],
      locate: () => undefined,
      command: () => Promise.resolve([]),
    };
    const log = console.log;
    console.log = () => {};
    try {
      await expect(runLane({
        lane: 1,
        of: 1,
        full: true,
        dryRun: false,
        laneCount: false,
        root,
        at: "2026-09-01T00:00:00Z",
      }, {
        repository: {
          ...BAKERY,
          topology: () => Promise.resolve([wanting]),
        },
        manifest: ({ at }) =>
          Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
      })).rejects.toThrow("no such capability: nothing-opens-this");
    } finally {
      console.log = log;
      restore();
    }
    expect([...Deno.readDirSync(temp)]).toEqual([]);
    await Deno.remove(temp, { recursive: true });
    await Deno.remove(root, { recursive: true });
  });

  describe("a capability that fails to open", () => {
    /**
     * Runs a lane over a suite needing `cf`, opening or refusing as `cf` says,
     * and one needing nothing. Each records a passing test and notes that it
     * was asked to run, so that all that can fail the lane is the refusal.
     */
    async function laneWithCf(cf: Capability["open"]): Promise<{
      ok: boolean;
      ran: string[];
      printed: string;
    }> {
      const root = await Deno.makeTempDir({ prefix: "lane-refused-" });
      const ran: string[] = [];
      const running = (id: string, needs: string[]) => {
        const unit = `runtime/bakery/${id}.test.ts`;
        return suite({
          id,
          needs: [...needs, TEST_PLATFORM.id],
          units: [unit],
          locate: () => ({ level: "unit" as const, unit }),
          command: (_units, context) => {
            ran.push(id);
            const record = JSON.stringify({
              line: "record",
              test: { k: "unit", s: "bakery", n: `${id} > sets` },
              outcome: "pass",
              durationMs: 1,
            });
            return Promise.resolve([{
              command: [
                Deno.execPath(),
                "eval",
                `Deno.writeTextFileSync(
                  Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
                  ${JSON.stringify(record + "\n")},
                )`,
              ],
              cwd: context.root,
            }]);
          },
        });
      };
      const lines: string[] = [];
      const log = console.log;
      const restore = setEnv({
        RUNNER_TEMP: undefined,
        GITHUB_ACTIONS: undefined,
        GITHUB_STEP_SUMMARY: undefined,
      });
      console.log = (line: string) => lines.push(line);
      try {
        const ok = await runLane({
          lane: 1,
          of: 1,
          full: true,
          dryRun: false,
          laneCount: false,
          root,
          at: "2026-09-01T00:00:00Z",
        }, {
          repository: {
            ...BAKERY,
            topology: () =>
              Promise.resolve([
                running("wanting", ["cf"]),
                running("needing-nothing", []),
              ]),
            capabilities: new Map<string, Capability>([[
              TEST_PLATFORM.id,
              TEST_PLATFORM,
            ], ["cf", {
              id: "cf",
              description: "a capability a case decides about",
              open: cf,
            }]]),
          },
          manifest: ({ at }) =>
            Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
          spool: () => undefined,
        });
        return { ok, ran, printed: lines.join("\n") };
      } finally {
        console.log = log;
        restore();
        await Deno.remove(root, { recursive: true });
      }
    }

    const refusing = () => Promise.reject(new Error("the mirror stalled"));

    it("runs the batches that do not need it, and none that do", async () => {
      const { ran } = await laneWithCf(refusing);
      expect(ran).toEqual(["needing-nothing"]);
    });

    it("fails the lane, and its summary names the batch and why", async () => {
      const { ok, printed } = await laneWithCf(refusing);
      expect(ok).toBe(false);
      expect(printed).toContain(
        "wanting: did not run, because cf did not open: the mirror stalled",
      );
    });

    it("passes the same lane where it opens", async () => {
      const { ok, ran, printed } = await laneWithCf(() =>
        Promise.resolve({ env: {}, close: () => Promise.resolve() })
      );
      expect(ran.toSorted()).toEqual(["needing-nothing", "wanting"]);
      expect(ok).toBe(true);
      expect(printed).not.toContain("did not run");
    });
  });

  describe("the repository it is handed", () => {
    /**
     * Runs a lane over a repository whose topology is one suite needing
     * `needs`, and whose only capability is `kiln`, which no repository
     * declares. The suite records a passing test and notes that it ran;
     * `kiln` notes that it opened.
     */
    async function laneOver(needs: string[]): Promise<{
      ok: Promise<boolean>;
      ran: string[];
      opened: string[];
    }> {
      const root = await Deno.makeTempDir({ prefix: "lane-repository-" });
      const ran: string[] = [];
      const opened: string[] = [];
      const unit = "runtime/bakery/firing.test.ts";
      const firing = suite({
        id: "firing",
        needs: [...needs, TEST_PLATFORM.id],
        units: [unit],
        locate: () => ({ level: "unit" as const, unit }),
        command: (_units, context) => {
          ran.push("firing");
          const record = JSON.stringify({
            line: "record",
            test: { k: "unit", s: "bakery", n: "firing > sets" },
            outcome: "pass",
            durationMs: 1,
          });
          return Promise.resolve([{
            command: [
              Deno.execPath(),
              "eval",
              `Deno.writeTextFileSync(
                Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
                ${JSON.stringify(record + "\n")},
              )`,
            ],
            cwd: context.root,
          }]);
        },
      });
      const kiln = "kiln";
      const restore = setEnv({
        RUNNER_TEMP: undefined,
        GITHUB_ACTIONS: undefined,
        GITHUB_STEP_SUMMARY: undefined,
      });
      const log = console.log;
      console.log = () => {};
      const ok = runLane({
        lane: 1,
        of: 1,
        full: true,
        dryRun: false,
        laneCount: false,
        root,
        at: "2026-09-01T00:00:00Z",
      }, {
        repository: {
          ...BAKERY,
          topology: () => Promise.resolve([firing]),
          capabilities: new Map<string, Capability>([[
            TEST_PLATFORM.id,
            TEST_PLATFORM,
          ], [kiln, {
            id: kiln,
            description: "a capability only this repository declares",
            open: () => {
              opened.push(kiln);
              return Promise.resolve({
                env: {},
                close: () => Promise.resolve(),
              });
            },
          }]]),
        },
        manifest: ({ at }) =>
          Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
        spool: () => undefined,
      }).finally(async () => {
        console.log = log;
        restore();
        await Deno.remove(root, { recursive: true });
      });
      return { ok, ran, opened };
    }

    it("runs the suites of its topology, opening the capabilities of its registry", async () => {
      const { ok, ran, opened } = await laneOver(["kiln"]);

      expect(await ok).toBe(true);
      expect(ran).toEqual(["firing"]);
      expect(opened).toEqual(["kiln"]);
    });

    it("refuses a capability its registry lacks, though this repository declares it", async () => {
      expect(BAKERY.capabilities.has("deno")).toBe(true);
      const { ok, ran, opened } = await laneOver(["deno"]);

      await expect(ok).rejects.toThrow("no such capability: deno");
      expect(ran).toEqual([]);
      expect(opened).toEqual([]);
    });
  });

  it("fails a lane whose capability fails to close", async () => {
    // A server that did not stop cleanly may have left its work undone,
    // and its log is the one place that says so.
    const root = await Deno.makeTempDir({ prefix: "lane-close-" });
    const suites = [suite({
      id: "workspace-unit",
      needs: ["cf", TEST_PLATFORM.id],
      units: ["packages/bakery/glaze.test.ts"],
      locate: () => ({
        level: "unit" as const,
        unit: "packages/bakery/glaze.test.ts",
      }),
      command: (_units, context) => {
        const record = JSON.stringify({
          line: "record",
          test: { k: "unit", s: "bakery", n: "glaze > sets" },
          outcome: "pass",
          durationMs: 1,
        });
        return Promise.resolve([{
          command: [
            Deno.execPath(),
            "eval",
            `Deno.writeTextFileSync(
              Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
              ${JSON.stringify(record + "\n")},
            )`,
          ],
          cwd: context.root,
        }]);
      },
    })];
    const closing = (close: () => Promise<void>) =>
      new Map<string, Capability>([[TEST_PLATFORM.id, TEST_PLATFORM], ["cf", {
        id: "cf",
        description: "a capability that closes as told",
        open: () => Promise.resolve({ env: {}, close }),
      }]]);
    try {
      expect(await onlyLane(root, suites, {}, closing(() => Promise.resolve())))
        .toBe(true);
      expect(
        await onlyLane(
          root,
          suites,
          {},
          closing(() => Promise.reject(new Error("still running"))),
        ),
      ).toBe(false);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  describe("a lane closing what it opened", () => {
    /**
     * Runs a lane over one suite needing `cf`, which records a passing test,
     * with `cf` closing as `close` says, given the lane's stop. Returns the
     * lane's verdict and what it printed. The lane runs in `checkout`, which
     * the caller removes, or else in a directory of its own.
     */
    async function closingLane(
      close: (stop: LaneStop) => Promise<void>,
      checkout?: string,
    ): Promise<{ ok: boolean; printed: string }> {
      const root = checkout ??
        await Deno.makeTempDir({ prefix: "lane-closing-" });
      const unit = "runtime/bakery/glaze.test.ts";
      const stop = new LaneStop();
      const lines: string[] = [];
      const log = console.log;
      const restore = setEnv({
        RUNNER_TEMP: undefined,
        GITHUB_ACTIONS: undefined,
        GITHUB_OUTPUT: undefined,
        GITHUB_STEP_SUMMARY: undefined,
      });
      console.log = (line: string) => lines.push(line);
      try {
        const ok = await runLane({
          lane: 1,
          of: 1,
          full: false,
          dryRun: false,
          laneCount: false,
          root,
          at: "2026-09-01T00:00:00Z",
        }, {
          repository: {
            ...BAKERY,
            topology: () =>
              Promise.resolve([suite({
                id: "workspace-unit",
                needs: ["cf", TEST_PLATFORM.id],
                units: [unit],
                locate: () => ({ level: "unit" as const, unit }),
                command: (_units, context) => {
                  const record = JSON.stringify({
                    line: "record",
                    test: { k: "unit", s: "bakery", n: "glaze > sets" },
                    outcome: "pass",
                    durationMs: 1,
                  });
                  return Promise.resolve([{
                    command: [
                      Deno.execPath(),
                      "eval",
                      `Deno.writeTextFileSync(
                        Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
                        ${JSON.stringify(record + "\n")},
                      )`,
                    ],
                    cwd: context.root,
                  }]);
                },
              })]),
            capabilities: new Map<string, Capability>([[
              TEST_PLATFORM.id,
              TEST_PLATFORM,
            ], ["cf", {
              id: "cf",
              description: "a capability that closes as a case says",
              open: () =>
                Promise.resolve({ env: {}, close: () => close(stop) }),
            }]]),
          },
          manifest: ({ at }) =>
            Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
          spool: () => undefined,
          stop: () => stop,
        });
        return { ok, printed: lines.join("\n") };
      } finally {
        console.log = log;
        restore();
        if (checkout === undefined) {
          await Deno.remove(root, { recursive: true });
        }
      }
    }

    it("passes where every capability closes", async () => {
      const { ok, printed } = await closingLane(() => Promise.resolve());
      expect(ok).toBe(true);
      expect(printed).not.toContain("Stopped by");
    });

    it("fails, and its summary says what did not close", async () => {
      const { ok, printed } = await closingLane(() =>
        Promise.reject(new Error("still running"))
      );
      expect(ok).toBe(false);
      expect(printed).toContain("ci-lane: cf failed to close: still running");
      expect(printed).toMatch(
        /test summary[^]*cf failed to close: still running/,
      );
    });

    it("fails, and its summary names the signal, when told to stop once every batch has run", async () => {
      const { ok, printed } = await closingLane((stop) => {
        stop.receive("SIGTERM");
        return Promise.resolve();
      });
      expect(ok).toBe(false);
      expect(printed).toMatch(
        /test summary[^]*Stopped by SIGTERM after every batch had run\./,
      );
      expect(printed).not.toContain("before finishing its plan");
    });

    it("names no late signal for a lane that had failed already", async () => {
      const { ok, printed } = await closingLane((stop) => {
        stop.receive("SIGTERM");
        return Promise.reject(new Error("still running"));
      });
      expect(ok).toBe(false);
      expect(printed).toContain("cf failed to close: still running");
      expect(printed).not.toContain("Stopped by SIGTERM");
    });

    describe("a runner's own report", () => {
      /**
       * A checkout holding `tool/a.py`, and a report a runner wrote of it
       * among the lane's profiles, naming it by its absolute path.
       */
      async function checkoutWithReport(): Promise<string> {
        const root = await Deno.makeTempDir({ prefix: "lane-closing-" });
        await Deno.mkdir(`${root}/tool`);
        await Deno.writeTextFile(`${root}/tool/a.py`, "a = 1\n");
        const dir = `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/pytest/tool`;
        await Deno.mkdir(dir, { recursive: true });
        await Deno.writeTextFile(
          `${dir}/one.lcov`,
          `SF:${root}/tool/a.py\nDA:1,1\nend_of_record\n`,
        );
        return root;
      }

      it("stays in the uploaded directory, named relative to the checkout, when the lane is told to stop", async () => {
        // A lane told to stop converts nothing, and the job uploads the
        // coverage directory however the lane ends.
        const root = await checkoutWithReport();
        try {
          const { ok } = await closingLane((stop) => {
            stop.receive("SIGTERM");
            return Promise.resolve();
          }, root);
          expect(ok).toBe(false);
          expect(
            await Deno.readTextFile(
              `${root}/coverage/${RUNNER_REPORT_DIR}/pytest/tool/one.lcov`,
            ),
          ).toBe("SF:tool/a.py\nDA:1,1\nend_of_record\n");
          expect(await exists(`${root}/coverage/${COVERAGE_REPORT_DIR}`))
            .toBe(false);
        } finally {
          await Deno.remove(root, { recursive: true });
        }
      });

      it("joins the set's report, and is not kept apart, where the lane converts", async () => {
        const root = await checkoutWithReport();
        try {
          const { ok } = await closingLane(() => Promise.resolve(), root);
          expect(ok).toBe(true);
          expect(
            await Deno.readTextFile(
              `${root}/coverage/${COVERAGE_REPORT_DIR}/pytest/tool/` +
                COVERAGE_REPORT_FILE,
            ),
          ).toBe("SF:tool/a.py\nDA:1,1\nend_of_record\n");
          expect(await exists(`${root}/coverage/${RUNNER_REPORT_DIR}`))
            .toBe(false);
        } finally {
          await Deno.remove(root, { recursive: true });
        }
      });

      it("fails the lane, naming its line, and the lane still sums up, where it names a file the checkout does not hold", async () => {
        const root = await checkoutWithReport();
        const at = `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/pytest/tool/` +
          "two.lcov";
        await Deno.writeTextFile(
          at,
          `SF:${root}/tool/a.py\nDA:1,1\nend_of_record\n` +
            "SF:/elsewhere/b.py\nDA:1,1\nend_of_record\n",
        );
        try {
          const { ok, printed } = await closingLane(
            () => Promise.resolve(),
            root,
          );
          expect(ok).toBe(false);
          expect(printed).toContain(
            `ci-lane: ${at}:4 names /elsewhere/b.py, which is not a file`,
          );
          expect(printed).toMatch(
            /test summary[^]*two\.lcov:4 names \/elsewhere\/b\.py/,
          );
          expect(printed).toContain("FAILED: 0 failed, 1 passed");
          expect(
            await Deno.readTextFile(
              `${root}/coverage/${COVERAGE_REPORT_DIR}/pytest/tool/` +
                COVERAGE_REPORT_FILE,
            ),
          ).toBe("SF:tool/a.py\nDA:1,1\nend_of_record\n");
        } finally {
          await Deno.remove(root, { recursive: true });
        }
      });

      it("fails the lane, and says why, where it cannot be read", async () => {
        const root = await Deno.makeTempDir({ prefix: "lane-closing-" });
        const dir = `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/pytest/tool`;
        await Deno.mkdir(dir, { recursive: true });
        await Deno.symlink(`${dir}/loop.lcov`, `${dir}/loop.lcov`);
        try {
          const { ok, printed } = await closingLane((stop) => {
            stop.receive("SIGTERM");
            return Promise.resolve();
          }, root);
          expect(ok).toBe(false);
          expect(printed).toMatch(
            /ci-lane: Too many levels of symbolic links[^\n]*loop\.lcov/,
          );
          expect(printed).toMatch(
            /test summary[^]*Too many levels of symbolic links[^\n]*loop\.lcov/,
          );
        } finally {
          await Deno.remove(root, { recursive: true });
        }
      });
    });
  });

  it("runs a lane that was given no share of the work", async () => {
    // The whole path, with nothing in it: no capability is opened, no
    // batch runs, and the directory the lane made for itself goes.
    //
    // The lane is given a temporary root of its own to make that in.
    // The shared one is a namespace every test file writes to at once,
    // so a check over it would answer about its neighbours rather than
    // about this lane.
    // The spool is made before the temporary root is redirected, so it
    // does not end up inside the directory this then checks and clears.
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    const temp = await Deno.makeTempDir({ prefix: "lane-tmp-" });
    // The spool is what makes the lane reach the point where it would
    // record what its setup cost. It opened nothing, so there is
    // nothing to record.
    const restore = setEnv({
      TMPDIR: temp,
      RUNNER_TEMP: undefined,
      CF_TEST_RECORDS_DIR: spool,
    });
    const log = console.log;
    console.log = () => {};
    let ok: boolean;
    try {
      ok = await runLane({
        lane: 2,
        of: 2,
        full: true,
        dryRun: false,
        laneCount: false,
        root,
        coverageDir: `${spool}/coverage`,
      }, {
        repository: {
          ...BAKERY,
          // One unit fills the first lane, leaving this lane empty.
          topology: () =>
            Promise.resolve([
              suite({
                id: "workspace-unit",
                units: ["runtime/bakery/glaze.test.ts"],
                command: () => {
                  throw new Error("an empty lane must run no batch");
                },
              }),
            ]),
        },
        manifest: ({ at }) =>
          Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
      });
    } finally {
      console.log = log;
      restore();
    }
    expect(ok).toBe(true);
    // Named rather than counted: the private root keeps other test
    // files out, and anything else this process makes a temporary
    // directory for lands here too.
    const left = (await Array.fromAsync(Deno.readDir(temp)))
      .map((entry) => entry.name)
      .filter((name) => name.startsWith("ci-lane-"));
    expect(left).toEqual([]);
    // Narrower than an empty spool: anything else in this process that
    // records writes there too once the variable is set.
    const spooled = (await Promise.all(
      (await Array.fromAsync(Deno.readDir(spool)))
        .filter((entry) => entry.isFile)
        .map((entry) => Deno.readTextFile(`${spool}/${entry.name}`)),
    )).join("");
    expect(spooled).not.toContain("ci-lane setup");
    await Deno.remove(temp, { recursive: true });
    await Deno.remove(spool, { recursive: true });
  });

  it("records that it ran part of its platform's share, and only when told so", async () => {
    // A reader takes a run of the default branch whose lane records this
    // as one that did not run everything, so neither a lane that ran its
    // share whole nor a pull request's lane, whose run is not the default
    // branch's, records it.
    const spooled = async (full: boolean, partial?: true) => {
      const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
      const log = console.log;
      console.log = () => {};
      try {
        expect(
          await runLane({
            lane: 1,
            of: 1,
            full,
            ...(partial === undefined ? {} : { partial, base: "HEAD" }),
            dryRun: false,
            laneCount: false,
            root,
            coverageDir: `${spool}/coverage`,
          }, {
            repository: {
              ...BAKERY,
              topology: () => Promise.resolve([suite({ id: "idle" })]),
            },
            manifest: ({ at }) =>
              Promise.resolve({ absent: `no manifest at ${at}: held out` }),
            spool: () => spool,
          }),
        ).toBe(true);
        return {
          records: (await Promise.all(
            (await Array.fromAsync(Deno.readDir(spool)))
              .filter((entry) => entry.isFile)
              .map((entry) => Deno.readTextFile(`${spool}/${entry.name}`)),
          )).join(""),
          incomparable: await Deno.readTextFile(
            `${spool}/coverage/lcov/${COVERAGE_INCOMPARABLE_FILE}`,
          ).catch(() => undefined),
        };
      } finally {
        console.log = log;
        await Deno.remove(spool, { recursive: true });
      }
    };
    const marker = JSON.stringify(PARTIAL_MEASUREMENT_NAME);
    const partial = await spooled(false, true);
    const change = await spooled(false);
    const whole = await spooled(true);
    expect(partial.records).toContain(marker);
    expect(change.records).not.toContain(marker);
    expect(whole.records).not.toContain(marker);
    // Only a capability says coverage is incomparable, and none did.
    expect(partial.incomparable).toBeUndefined();
    expect(change.incomparable).toBeUndefined();
    expect(whole.incomparable).toBeUndefined();
  });

  it("fails when its batches changed a tracked file the checkout held as it began", async () => {
    // Read before the batches and after them, so that a checkout changed
    // before the lane began is no failure of the lane's, and a change the
    // batches made to a file already changed is.
    const lane = async (states: CheckoutState[]) => {
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      try {
        const asked: string[] = [];
        const ok = await runLane({
          lane: 1,
          of: 1,
          full: false,
          dryRun: false,
          laneCount: false,
          root,
        }, {
          repository: {
            ...BAKERY,
            topology: () => Promise.resolve([suite({ id: "idle" })]),
          },
          manifest: ({ at }) =>
            Promise.resolve({ absent: `no manifest at ${at}: held out` }),
          spool: () => undefined,
          checkout: (at) => {
            asked.push(at);
            return Promise.resolve(states[asked.length - 1]!);
          },
        });
        return { ok, asked, printed: lines.join("\n") };
      } finally {
        console.log = log;
      }
    };
    const clean = { status: "", diff: "" };
    const edited = { status: " M deno.lock\0", diff: "-a\n+b\n" };
    const untouched = await lane([clean, clean]);
    expect(untouched.ok).toBe(true);
    expect(untouched.asked).toEqual([root, root]);
    expect((await lane([edited, edited])).ok).toBe(true);
    const changed = await lane([clean, edited]);
    expect(changed.ok).toBe(false);
    expect(changed.printed).toContain(
      "The lane changed 1 tracked file(s), which a test run must not: " +
        "deno.lock.",
    );
    const further = await lane([edited, { ...edited, diff: "-a\n+c\n" }]);
    expect(further.ok).toBe(false);
    expect(further.printed).toContain("must not: deno.lock.");
  });

  it("reads a real checkout's tracked files through git, and passes a lane that left them as it found them", async () => {
    // A tracked file the checkout had changed before the lane began.
    const checkout = await Deno.makeTempDir({ prefix: "lane-checkout-" });
    const git = (...args: string[]) =>
      new Deno.Command("git", { args: ["-C", checkout, ...args] }).output();
    const log = console.log;
    console.log = () => {};
    try {
      await git("init", "-q");
      await Deno.writeTextFile(`${checkout}/kept.txt`, "as committed\n");
      await git("add", "kept.txt");
      await git(
        "-c",
        "user.name=lane",
        "-c",
        "user.email=lane@example.com",
        "commit",
        "-qm",
        "kept",
      );
      await Deno.writeTextFile(`${checkout}/kept.txt`, "changed before\n");
      const ok = await runLaneAsked({
        lane: 1,
        of: 1,
        full: false,
        dryRun: false,
        laneCount: false,
        root: checkout,
      }, {
        repository: {
          ...BAKERY,
          aliases: noAliasesFrom(checkout),
          topology: () => Promise.resolve([suite({ id: "idle" })]),
        },
        manifest: ({ at }) =>
          Promise.resolve({ absent: `no manifest at ${at}: held out` }),
        spool: () => undefined,
      });
      expect(ok).toBe(true);
    } finally {
      console.log = log;
      await Deno.remove(checkout, { recursive: true });
    }
  });

  it("fails, rather than stopping short, when it cannot read the checkout", async () => {
    // A root that is no checkout, so git refuses to read it.
    const bare = await Deno.makeTempDir({ prefix: "lane-no-checkout-" });
    const log = console.log;
    const lines: string[] = [];
    console.log = (line: string) => lines.push(line);
    try {
      const ok = await runLaneAsked({
        lane: 1,
        of: 1,
        full: false,
        dryRun: false,
        laneCount: false,
        root: bare,
        at: "2026-09-01T00:00:00Z",
      }, {
        repository: {
          ...BAKERY,
          aliases: noAliasesFrom(bare),
          topology: () => Promise.resolve([suite({ id: "idle" })]),
        },
        manifest: ({ at }) =>
          Promise.resolve({ absent: `no manifest at ${at}: held out` }),
        spool: () => undefined,
      });
      expect(ok).toBe(false);
      expect(lines.join("\n")).toContain("cannot read the checkout's status");
    } finally {
      console.log = log;
      await Deno.remove(bare, { recursive: true });
    }
  });

  /**
   * Runs the only lane of a full run over `suites` in `root`, quietly,
   * and says whether it passed. It runs as it would outside a job unless
   * `env` sets `RUNNER_TEMP`, with the other variables `env` names set
   * around it (or unset, for `undefined`). It writes no step output or
   * summary unless `env` names a file for it, so a lane run here inside a
   * job never writes into the job's own step.
   */
  async function onlyLane(
    root: string,
    suites: Suite[],
    env: Record<string, string | undefined> = {},
    capabilities: ReadonlyMap<string, Capability> = BAKERY.capabilities,
  ): Promise<boolean> {
    const restore = setEnv({
      RUNNER_TEMP: undefined,
      GITHUB_OUTPUT: undefined,
      GITHUB_STEP_SUMMARY: undefined,
      ...env,
    });
    const log = console.log;
    console.log = () => {};
    try {
      return await runLane(
        {
          lane: 1,
          of: 1,
          full: true,
          dryRun: false,
          laneCount: false,
          root,
          at: "2026-09-01T00:00:00Z",
        },
        {
          repository: {
            ...BAKERY,
            topology: () => Promise.resolve(suites),
            capabilities,
          },
          manifest: ({ at }) =>
            Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
          spool: () => undefined,
        },
      );
    } finally {
      console.log = log;
      restore();
    }
  }

  /**
   * The fixture's capabilities, and `proofer` and `kiln` beside them, each
   * saying its coverage cannot be compared where a case gives it a reason,
   * and a suite needing both.
   */
  function proving(
    reasons: { proofer?: string; kiln?: string },
  ): { suites: Suite[]; capabilities: ReadonlyMap<string, Capability> } {
    const opening = (id: "proofer" | "kiln"): Capability => {
      const why = reasons[id];
      return {
        id,
        description: "a capability a case says compares or not",
        open: () =>
          Promise.resolve({
            env: {},
            ...(why === undefined ? {} : { incomparable: why }),
            close: () => Promise.resolve(),
          }),
      };
    };
    return {
      suites: [suite({
        id: "workspace-unit",
        needs: ["deno", "proofer", "kiln", TEST_PLATFORM.id],
        units: ["runtime/bakery/glaze.test.ts"],
      })],
      capabilities: new Map([
        ...BAKERY.capabilities,
        ["proofer", opening("proofer")],
        ["kiln", opening("kiln")],
      ]),
    };
  }

  it("records what each capability it opened said makes its coverage incomparable", async () => {
    // The record goes where the coverage artifact carries it, one line for
    // each capability that said so, and none for one that did not.
    const root = await Deno.makeTempDir({ prefix: "lane-incomparable-" });
    const { suites, capabilities } = proving({ proofer: "cold" });
    try {
      await onlyLane(root, suites, {}, capabilities);
      expect(
        await Deno.readTextFile(
          `${root}/coverage/lcov/${COVERAGE_INCOMPARABLE_FILE}`,
        ),
      ).toBe("proofer: cold\n");
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("records nothing where no capability it opened said its coverage is incomparable", async () => {
    const root = await Deno.makeTempDir({ prefix: "lane-incomparable-" });
    const { suites, capabilities } = proving({});
    try {
      await onlyLane(root, suites, {}, capabilities);
      expect(
        await exists(`${root}/coverage/lcov/${COVERAGE_INCOMPARABLE_FILE}`),
      )
        .toBe(false);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("keeps a failed lane's work directory only where a job will upload it", async () => {
    // Outside a job nothing collects it, and the end of each capability's
    // log has been printed by then; inside one, a workflow step can
    // upload what is under the job's temporary directory.

    const root = await Deno.makeTempDir({ prefix: "lane-kept-" });
    const temp = await Deno.makeTempDir({ prefix: "lane-tmp-" });
    const failing = [suite({
      id: "workspace-unit",
      units: ["runtime/bakery/glaze.test.ts"],
      command: (_units, context) =>
        Promise.resolve([{
          command: [Deno.execPath(), "eval", "Deno.exit(1)"],
          cwd: context.root,
        }]),
    })];
    const refusing = [suite({
      id: "workspace-unit",
      needs: ["nothing-opens-this", TEST_PLATFORM.id],
      units: ["runtime/bakery/glaze.test.ts"],
    })];
    const throwing = [suite({
      id: "workspace-unit",
      units: ["runtime/bakery/glaze.test.ts"],
      command: () =>
        Promise.reject(new Error("the command could not be built")),
    })];
    // A batch that records a pass, and leaves a coverage profile no
    // conversion can read where `broken`.
    const passing = (broken: boolean) => [suite({
      id: "workspace-unit",
      units: ["runtime/bakery/glaze.test.ts"],
      locate: () => ({
        level: "unit" as const,
        unit: "runtime/bakery/glaze.test.ts",
      }),
      command: async (_units, context) => {
        const profiles = `${context.root}/coverage-raw/workspace-unit/bakery`;
        await Deno.remove(profiles, { recursive: true }).catch(() => {});
        if (broken) {
          await Deno.mkdir(profiles, { recursive: true });
          await Deno.writeTextFile(`${profiles}/broken.json`, "{");
        }
        const record = JSON.stringify({
          line: "record",
          test: { k: "unit", s: "bakery", n: "glaze > sets" },
          outcome: "pass",
          durationMs: 1,
        });
        return [{
          command: [
            Deno.execPath(),
            "eval",
            `Deno.writeTextFileSync(
              Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
              ${JSON.stringify(record + "\n")},
            )`,
          ],
          cwd: context.root,
        }];
      },
    })];
    const lanes = () => laneDirectoriesIn(temp);
    try {
      expect(
        await onlyLane(root, [suite({ id: "idle" })], { RUNNER_TEMP: temp }),
      ).toBe(true);
      expect(await lanes()).toEqual([]);
      expect(
        await onlyLane(root, failing, { TMPDIR: temp }),
      ).toBe(false);
      expect(await lanes()).toEqual([]);
      // An empty value is no directory at all. Taken as one, it would put
      // the directory under the current one, so that is `temp` here too.
      const cwd = Deno.cwd();
      Deno.chdir(temp);
      try {
        expect(
          await onlyLane(root, failing, { TMPDIR: temp, RUNNER_TEMP: "" }),
        ).toBe(false);
      } finally {
        Deno.chdir(cwd);
      }
      expect(await lanes()).toEqual([]);
      expect(await onlyLane(root, failing, { RUNNER_TEMP: temp })).toBe(false);
      expect(await lanes()).toHaveLength(1);
      // A lane that ended by throwing failed as well, whether a capability
      // would not open or a batch could not be run.
      await expect(onlyLane(root, refusing, { RUNNER_TEMP: temp })).rejects
        .toThrow("no such capability: nothing-opens-this");
      expect(await lanes()).toHaveLength(2);
      await expect(onlyLane(root, throwing, { RUNNER_TEMP: temp })).rejects
        .toThrow("the command could not be built");
      expect(await lanes()).toHaveLength(3);
      // Converting coverage comes after every batch, and can still fail a
      // lane whose batches all passed.
      expect(await onlyLane(root, passing(false), { RUNNER_TEMP: temp }))
        .toBe(true);
      expect(await lanes()).toHaveLength(3);
      expect(await onlyLane(root, passing(true), { RUNNER_TEMP: temp }))
        .toBe(false);
      expect(await lanes()).toHaveLength(4);
    } finally {
      await Deno.remove(temp, { recursive: true });
      await Deno.remove(root, { recursive: true });
    }
  });

  /**
   * Runs the only lane of a pull request's run over `suites` in a root
   * holding a workspace of `runtime/bakery`, and returns whether it
   * passed and the block it ended with.
   */
  async function closingSummary(
    suites: Suite[],
  ): Promise<{ ok: boolean; summary: string[] }> {
    const root = await Deno.makeTempDir({ prefix: "lane-summary-" });
    await Deno.writeTextFile(
      `${root}/deno.jsonc`,
      JSON.stringify({ workspace: ["./runtime/bakery"] }),
    );
    const lines: string[] = [];
    const log = console.log;
    // As it runs outside a job, whatever job runs this test.
    const restore = setEnv({
      RUNNER_TEMP: undefined,
      GITHUB_ACTIONS: undefined,
      GITHUB_STEP_SUMMARY: undefined,
    });
    console.log = (line: string) => lines.push(line);
    try {
      const ok = await runLane(
        {
          lane: 1,
          of: 1,
          full: false,
          dryRun: false,
          laneCount: false,
          root,
          at: "2026-09-01T00:00:00Z",
        },
        {
          repository: {
            ...BAKERY,
            topology: () => Promise.resolve(suites),
          },
          manifest: ({ at }) =>
            Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
          spool: () => undefined,
        },
      );
      return {
        ok,
        summary: lines.slice(
          lines.findIndex((line) => line.includes("test summary")) + 1,
        ),
      };
    } finally {
      console.log = log;
      restore();
      await Deno.remove(root, { recursive: true });
    }
  }

  const unit = "runtime/bakery/glaze.test.ts";

  it("ends with each failing test, its error, and how to run it again", async () => {
    const { ok, summary } = await closingSummary([suite({
      id: "workspace-unit",
      units: [unit],
      locate: () => ({ level: "unit" as const, unit }),
      command: (_units, context) =>
        Promise.resolve([{
          command: writingResults([
            {
              line: "result",
              file: unit,
              name: ["glaze", "sets"],
              outcome: "fail",
              durationMs: 1,
              failure: "Error: still runny",
            },
            {
              line: "result",
              file: unit,
              name: ["glaze"],
              outcome: "pass",
              durationMs: 2,
              container: true,
            },
          ], 1),
          cwd: context.root,
          results: { kind: "unit", scope: "bakery" },
        }]),
    })]);

    expect(ok).toBe(false);
    expect(summary[0]).toMatch(/^FAILED: 1 failed, 0 passed, 0 skipped \(/);
    expect(summary.slice(1)).toEqual([
      "",
      "FAIL unit/bakery: glaze > sets",
      "  file:  runtime/bakery/glaze.test.ts",
      "  rerun: bake --member ./runtime/bakery --test 'glaze > sets'",
      "  | Error: still runny",
      "",
      "Logs: the output above",
    ]);
  });

  it("ends by saying why it failed where no test failed", async () => {
    const { ok, summary } = await closingSummary([suite({
      id: "workspace-unit",
      units: [unit],
      locate: () => ({ level: "unit" as const, unit }),
      command: async (_units, context) => {
        // A pass, and a coverage profile no conversion can read.
        const profiles = `${context.root}/coverage-raw/workspace-unit/bakery`;
        await Deno.mkdir(profiles, { recursive: true });
        await Deno.writeTextFile(`${profiles}/broken.json`, "{");
        const record = JSON.stringify({
          line: "record",
          test: { k: "unit", s: "bakery", n: "glaze > sets" },
          outcome: "pass",
          durationMs: 1,
        });
        return [{
          command: [
            Deno.execPath(),
            "eval",
            `Deno.writeTextFileSync(
              Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
              ${JSON.stringify(record + "\n")},
            )`,
          ],
          cwd: context.root,
        }];
      },
    })]);

    expect(ok).toBe(false);
    expect(summary[0]).toMatch(/^FAILED: 0 failed, 1 passed, 0 skipped \(/);
    expect(summary.slice(1)).toEqual([
      "",
      "Converting a coverage profile lost a tracked file.",
      "",
      "Logs: the output above",
    ]);
  });

  it("ends a passing lane with one line", async () => {
    const { ok, summary } = await closingSummary([suite({ id: "idle" })]);

    expect(ok).toBe(true);
    expect(summary).toHaveLength(1);
    expect(summary[0]).toMatch(/^PASSED: 0 failed, 0 passed, 0 skipped \(/);
  });
});

describe("what a lane records about itself", () => {
  const lane = {
    lane: 1,
    of: 5,
    full: false,
    dryRun: false,
    laneCount: false,
    root: REPOSITORY,
  };

  it("records what each batch cost, beside the records it gathered", async () => {
    // The publisher fits the suite overheads and corrections from these,
    // so they travel as ordinary records rather than a pipeline of their
    // own — and they stay unmarked, because they measure the lane rather
    // than an alternate execution of a test.
    const workDir = await Deno.makeTempDir({ prefix: "lane-timing-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    const suiteUnderTest = suite({
      id: "workspace-unit",
      units: ["one"],
      command: (_units, context) =>
        Promise.resolve([{
          command: writingResults([{
            line: "result",
            file: "runtime/bakery/test/bake.test.ts",
            name: ["bakes"],
            outcome: "pass",
            durationMs: 250,
          }]),
          cwd: context.root,
          results: { kind: "unit", scope: "bakery" },
        }]),
    });
    const result = await runBatch(
      { suite: suiteUnderTest, units: [], runs: new Map(), projected: 0 },
      lane,
      workDir,
      spool,
      {},
    );
    expect(result.ok).toBe(true);
    // The test's result reaches the lane's records with its file.
    expect(result.records.map((record) => record.test.n)).toEqual(["bakes"]);
    expect(result.records[0]!.file).toBe("runtime/bakery/test/bake.test.ts");

    const spooled: string[] = [];
    for await (const entry of Deno.readDir(spool)) {
      if (entry.isFile) {
        spooled.push(await Deno.readTextFile(`${spool}/${entry.name}`));
      }
    }
    const written = spooled.join("");
    expect(written).toContain("ci-lane batch workspace-unit");
    expect(written).toContain('"s":"ci"');
    await Deno.remove(workDir, { recursive: true });
    await Deno.remove(spool, { recursive: true });
  });

  it("records a test holding others where the manifest knows it in that unit", async () => {
    // Its own outcome is a pass when nothing but what it holds failed. Only
    // an identity the manifest holds in the unit that ran is kept, since a
    // name the store has never seen would make every describe an identity,
    // and one it knows from another unit is another test.
    const recorded = async (bakeIn?: string) => {
      const workDir = await Deno.makeTempDir({ prefix: "lane-known-" });
      const suiteUnderTest = suite({
        id: "workspace-unit",
        units: ["one", "two"],
        locate: (record: { test: { s: string } }) =>
          record.test.s === "bakery"
            ? { level: "unit" as const, unit: "one" }
            : undefined,
        command: (_units, context) =>
          Promise.resolve([{
            command: writingResults([{
              line: "result",
              file: "test/bake.test.ts",
              name: ["bake", "rises"],
              outcome: "pass",
              durationMs: 250,
            }, {
              line: "result",
              file: "test/bake.test.ts",
              name: ["bake"],
              outcome: "pass",
              durationMs: 750,
              container: true,
            }]),
            cwd: context.root,
            results: { kind: "unit", scope: "bakery" },
          }]),
      });
      const manifest = manifestOf([
        { test: { k: "unit", s: "bakery", n: "bake > rises" }, unit: "one" },
        ...(bakeIn === undefined
          ? []
          : [{ test: { k: "unit", s: "bakery", n: "bake" }, unit: bakeIn }]),
      ]);
      const [batch] = batchesOf(
        [suiteUnderTest],
        pricedFor([suiteUnderTest], manifest),
        [{ entry: manifest.entries[0]!, reason: "value", repeats: 1 }],
      );
      try {
        const result = await runBatch(batch!, lane, workDir, undefined, {});
        return result.records.map((record) =>
          `${record.test.n}: ${record.outcome} in ${record.durationMs}ms`
        ).sort();
      } finally {
        await Deno.remove(workDir, { recursive: true });
      }
    };
    expect(await recorded("one")).toEqual([
      "bake > rises: pass in 250ms",
      "bake: pass in 500ms",
    ]);
    expect(await recorded("two")).toEqual(["bake > rises: pass in 250ms"]);
    expect(await recorded()).toEqual(["bake > rises: pass in 250ms"]);
  });

  it("reads back the suite and the coverage a batch measurement names", () => {
    // One place composes the name and one place takes it apart, so a
    // reader that took it apart itself could not part company with the
    // writer.
    expect(batchMeasurement(batchMeasurementName("workspace-unit", false)))
      .toEqual({ suite: "workspace-unit", measured: false, kind: "spent" });
    expect(batchMeasurement(batchMeasurementName("workspace-unit", true)))
      .toEqual({ suite: "workspace-unit", measured: true, kind: "spent" });
    expect(batchMeasurement("ci-lane setup deno")).toBeUndefined();
    expect(batchMeasurement("ci-lane batch ")).toBeUndefined();
  });

  it("names what a measured batch cost apart from an unmeasured one", async () => {
    // Instrumenting a run costs it time, and how much is a property of
    // the suite rather than a constant, so the name records which kind of
    // run the measurement came from.
    const spooledNames = async (coverage?: { coverageDir: string }) => {
      const workDir = await Deno.makeTempDir({ prefix: "lane-measured-" });
      const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
      try {
        await runBatch(
          {
            suite: suite({ id: "workspace-unit", units: ["one"] }),
            units: [],
            runs: new Map(),
            projected: 0,
          },
          lane,
          workDir,
          spool,
          {},
          coverage,
        );
        const written: string[] = [];
        for await (const entry of Deno.readDir(spool)) {
          if (entry.isFile) {
            written.push(await Deno.readTextFile(`${spool}/${entry.name}`));
          }
        }
        return written.join("");
      } finally {
        await Deno.remove(workDir, { recursive: true });
        await Deno.remove(spool, { recursive: true });
      }
    };
    expect(await spooledNames()).toContain('ci-lane batch workspace-unit"');
    expect(await spooledNames({ coverageDir: "/coverage" })).toContain(
      `ci-lane batch workspace-unit${MEASURED_BATCH_SUFFIX}`,
    );
  });

  it("writes what a batch spent beside what the tests of its units took", async () => {
    // The publisher fits a suite's cost beyond its tests from the pair,
    // and reads a batch only where both halves are there. The tests' own
    // time is summed as the batch runs rather than read back afterwards,
    // because a reader of the report cannot tell which of its records
    // came from which batch.
    const workDir = await Deno.makeTempDir({ prefix: "lane-ran-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    // Only the first is a test of a unit, which is what a manifest holds
    // and the packer charges by. The second is the record a wrapper
    // writes for the whole invocation, which the suite places in no unit
    // and which holds the first's time again. The third is off the
    // suite's declared surfaces, so it belongs to no suite at all.
    const records = [
      { k: "unit", s: "workspace", n: "takes 250ms", durationMs: 250 },
      { k: "unit", s: "workspace", n: "workspace", durationMs: 600 },
      { k: "unit", s: "elsewhere", n: "takes 1750ms", durationMs: 1750 },
    ].map(({ durationMs, ...test }) =>
      JSON.stringify({ line: "record", test, outcome: "pass", durationMs })
    ).join("\n");
    try {
      await runBatch(
        {
          suite: suite({
            id: "workspace-unit",
            units: ["one"],
            recordSurfaces: [{ kind: "unit", scope: "workspace" }],
            locate: (record) =>
              record.test.s !== "workspace"
                ? undefined
                : record.test.n === "workspace"
                ? { level: "suite" }
                : { level: "unit", unit: "one" },
            command: (_units, context) =>
              Promise.resolve([{
                command: [
                  Deno.execPath(),
                  "eval",
                  `Deno.writeTextFileSync(
                    Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
                    ${JSON.stringify(records + "\n")},
                  )`,
                ],
                cwd: context.root,
              }]),
          }),
          units: [{ unit: "one", skip: [] }],
          runs: new Map([["one", 1]]),
          projected: 0,
        },
        lane,
        workDir,
        spool,
        {},
      );
      const written: string[] = [];
      for await (const entry of Deno.readDir(spool)) {
        if (entry.isFile) {
          written.push(await Deno.readTextFile(`${spool}/${entry.name}`));
        }
      }
      const spooled = written.join("");
      expect(spooled).toContain('ci-lane batch workspace-unit"');
      expect(spooled).toContain('ci-lane ran batch workspace-unit"');
      // The unit's test's own time and nothing else. The figure travels
      // as a duration, so it arrives in milliseconds.
      expect(spooled).toContain(
        '"n":"ci-lane ran batch workspace-unit"},"outcome":"pass"' +
          ',"durationMs":250',
      );
    } finally {
      await Deno.remove(workDir, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
  });

  it("counts what each unit's hooks took with its tests, and writes it for the unit", async () => {
    // The describe took five seconds and its one test a second and a half,
    // so its hooks took the other three and a half. The packer charges
    // them with the unit's tests, so the batch's tests-took figure holds
    // them, and the publisher reads them by unit from a record of their own.
    const workDir = await Deno.makeTempDir({ prefix: "lane-hooks-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    try {
      await runBatch(
        {
          suite: suite({
            id: "pattern-integration",
            units: ["runtime/bakery/oven.test.ts"],
            recordSurfaces: [{ kind: "integration", scope: "bakery" }],
            locate: (record) =>
              record.file === undefined
                ? undefined
                : { level: "unit", unit: record.file },
            command: (_units, context) =>
              Promise.resolve([{
                command: writingResults([{
                  line: "result",
                  file: "runtime/bakery/oven.test.ts",
                  name: ["oven", "bakes"],
                  outcome: "pass",
                  durationMs: 1500,
                }, {
                  line: "result",
                  file: "runtime/bakery/oven.test.ts",
                  name: ["oven"],
                  outcome: "pass",
                  durationMs: 5000,
                  container: true,
                }]),
                cwd: context.root,
                results: { kind: "integration", scope: "bakery" },
              }]),
          }),
          units: [{ unit: "runtime/bakery/oven.test.ts", skip: [] }],
          runs: new Map([["runtime/bakery/oven.test.ts", 1]]),
          projected: 0,
        },
        lane,
        workDir,
        spool,
        {},
      );
      const written: string[] = [];
      for await (const entry of Deno.readDir(spool)) {
        if (entry.isFile) {
          written.push(await Deno.readTextFile(`${spool}/${entry.name}`));
        }
      }
      const spooled = written.join("").trim().split("\n").map((line) =>
        JSON.parse(line)
      );
      const took = (name: string) =>
        spooled.find((record) => record.test?.n === name)?.durationMs;
      expect(took("ci-lane ran batch pattern-integration")).toBe(5000);
      expect(
        took(
          hooksMeasurementName(
            "pattern-integration",
            false,
            "runtime/bakery/oven.test.ts",
          ),
        ),
      ).toBe(3500);
      // What the hooks took is not a test, so no record names the describe.
      expect(took("oven")).toBeUndefined();
    } finally {
      await Deno.remove(workDir, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
  });

  it("writes nothing for the hooks of a file its suite places in no unit", async () => {
    // `stray.test.ts` reports a describe and a test inside it like
    // `oven.test.ts` does, but the suite places it in none of its units, so
    // there is no unit to charge what its hooks took to.
    const workDir = await Deno.makeTempDir({ prefix: "lane-hooks-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    const oven = "runtime/bakery/oven.test.ts";
    try {
      await runBatch(
        {
          suite: suite({
            id: "pattern-integration",
            units: [oven],
            recordSurfaces: [{ kind: "integration", scope: "bakery" }],
            locate: (record) =>
              record.file === oven ? { level: "unit", unit: oven } : undefined,
            command: (_units, context) =>
              Promise.resolve([{
                command: writingResults([{
                  line: "result",
                  file: "runtime/bakery/oven.test.ts",
                  name: ["oven", "bakes"],
                  outcome: "pass",
                  durationMs: 1500,
                }, {
                  line: "result",
                  file: "runtime/bakery/oven.test.ts",
                  name: ["oven"],
                  outcome: "pass",
                  durationMs: 5000,
                  container: true,
                }, {
                  line: "result",
                  file: "runtime/bakery/stray.test.ts",
                  name: ["stray", "rises"],
                  outcome: "pass",
                  durationMs: 1000,
                }, {
                  line: "result",
                  file: "runtime/bakery/stray.test.ts",
                  name: ["stray"],
                  outcome: "pass",
                  durationMs: 4000,
                  container: true,
                }]),
                cwd: context.root,
                results: { kind: "integration", scope: "bakery" },
              }]),
          }),
          units: [{ unit: oven, skip: [] }],
          runs: new Map([[oven, 1]]),
          projected: 0,
        },
        lane,
        workDir,
        spool,
        {},
      );
      const written: string[] = [];
      for await (const entry of Deno.readDir(spool)) {
        if (entry.isFile) {
          written.push(await Deno.readTextFile(`${spool}/${entry.name}`));
        }
      }
      const hooks = written.join("").trim().split("\n")
        .map((line) => JSON.parse(line) as TestRecord)
        .filter((record) => record.test.n.startsWith("ci-lane hooks "))
        .map((record) => [record.test.n, record.durationMs]);
      expect(hooks).toEqual([
        [hooksMeasurementName("pattern-integration", false, oven), 3500],
      ]);
    } finally {
      await Deno.remove(workDir, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
  });

  it("writes the units its passes opened and the passes it made", async () => {
    // `slow` runs once and `quick` three times, so the first pass opens
    // both units and the other two open `quick`, and the tests take six
    // seconds over every run.
    const workDir = await Deno.makeTempDir({ prefix: "lane-passes-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    const took: Record<string, number> = { slow: 3000, quick: 1000 };
    try {
      await runBatch(
        {
          suite: suite({
            id: "pattern-unit",
            units: ["slow", "quick"],
            recordSurfaces: [{ kind: "pattern", scope: "patterns" }],
            locate: (record) => ({ level: "unit", unit: record.test.n }),
            command: (units, context) => {
              const records = units.map(({ unit }) =>
                JSON.stringify({
                  line: "record",
                  test: { k: "pattern", s: "patterns", n: unit },
                  outcome: "pass",
                  durationMs: took[unit],
                })
              ).join("\n");
              return Promise.resolve([{
                command: [
                  Deno.execPath(),
                  "eval",
                  `Deno.writeTextFileSync(
                    Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
                    ${JSON.stringify(records + "\n")},
                  )`,
                ],
                cwd: context.root,
              }]);
            },
          }),
          units: [{ unit: "slow", skip: [] }, { unit: "quick", skip: [] }],
          runs: new Map([["slow", 1], ["quick", 3]]),
          projected: 0,
        },
        lane,
        workDir,
        spool,
        {},
      );
      const written: string[] = [];
      for await (const entry of Deno.readDir(spool)) {
        if (entry.isFile) {
          written.push(await Deno.readTextFile(`${spool}/${entry.name}`));
        }
      }
      const spooled = written.join("");
      expect(spooled).not.toContain("ci-lane longest batch");
      expect(spooled).toContain(
        '"n":"ci-lane units batch pattern-unit"},"outcome":"pass"' +
          ',"durationMs":4',
      );
      expect(spooled).toContain(
        '"n":"ci-lane passes batch pattern-unit"},"outcome":"pass"' +
          ',"durationMs":3',
      );
      expect(spooled).toContain(
        '"n":"ci-lane ran batch pattern-unit"},"outcome":"pass"' +
          ',"durationMs":6000',
      );
    } finally {
      await Deno.remove(workDir, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
  });

  /**
   * A batch whose one invocation spools exactly this record, run against
   * a suite declaring the surface and variant given.
   */
  async function spooling(
    record: TestIdentity,
    declared: Partial<Suite>,
  ): Promise<{
    ok: boolean;
    records: TestRecord[];
    conflicts: TestRecord[];
  }> {
    const workDir = await Deno.makeTempDir({ prefix: "lane-variant-" });
    const written = JSON.stringify({
      line: "record",
      test: record,
      outcome: "pass",
      durationMs: 1,
    });
    try {
      return await runBatch(
        {
          suite: suite({
            id: "package-integration-on",
            units: ["one"],
            command: (_units, context) =>
              Promise.resolve([{
                command: [
                  Deno.execPath(),
                  "eval",
                  `Deno.writeTextFileSync(
                    Deno.env.get("CF_TEST_RECORDS_DIR") + "/fragment-a.ndjson",
                    ${JSON.stringify(written + "\n")},
                  )`,
                ],
                cwd: context.root,
              }]),
            ...declared,
          }),
          units: [{ unit: "a-unit", skip: [] }],
          runs: new Map([["a-unit", 1]]),
          projected: 0,
        },
        lane,
        workDir,
        undefined,
        {},
      );
    } finally {
      await Deno.remove(workDir, { recursive: true });
    }
  }

  it("marks a batch's records with the variant its suite declares", async () => {
    // A variant belongs to the suite that ran, not to the producer that
    // reported, so it is written on regardless of what the producer said.
    const result = await spooling(
      { k: "integration", s: "runner", n: "attaches" },
      {
        variant: "server-execution",
        recordSurfaces: [{ kind: "integration", scope: "runner" }],
      },
    );
    expect(result.records[0]!.test.v).toBe("server-execution");
    expect(result.conflicts).toEqual([]);
  });

  it("leaves a record off the suite's surfaces as its producer wrote it", async () => {
    const result = await spooling(
      { k: "integration", s: "runner", n: "attaches" },
      {
        variant: "server-execution",
        recordSurfaces: [{ kind: "integration", scope: "shell" }],
      },
    );
    expect(result.records[0]!.test.v).toBeUndefined();
    expect(result.conflicts.length).toBe(1);
    expect(result.ok).toBe(true);
  });

  it("ships no record of a test its own skip list named, and still hears the unit", async () => {
    // A unit the lane opened for one test registers the rest of it as
    // ignored. Those tests are another lane's share, so only the skip a
    // test registers itself, or one a configuration declares, reaches the
    // store.
    const workDir = await Deno.makeTempDir({ prefix: "lane-skips-" });
    const result = (
      name: string[],
      outcome: ResultLine["outcome"],
      listed = false,
    ): ResultLine => ({
      line: "result",
      file: "a.test.ts",
      name,
      outcome,
      durationMs: 1,
      ...(listed ? { listed: true as const } : {}),
    });
    try {
      const batch = {
        suite: suite({
          id: "workspace-unit",
          units: ["a-unit"],
          locate: () => ({ level: "unit", unit: "a-unit" }),
          command: (_units, context) =>
            Promise.resolve([{
              command: writingResults([
                result(["bakes"], "pass"),
                result(["glazes"], "skip", true),
                result(["pantry", "stocks"], "skip", true),
                result(["frosts"], "skip"),
                result(["proofs"], "skip", true),
                // A step runs with its test even where the list names it.
                result(["delivery", "drives"], "pass", true),
              ]),
              cwd: context.root,
              results: { kind: "unit", scope: "bakery" },
            }]),
        }),
        units: [{
          unit: "a-unit",
          skip: ["glazes", "pantry", "delivery > drives"],
        }],
        runs: new Map([["a-unit", 1]]),
        projected: 0,
      };
      const result_ = await runBatch(batch, lane, workDir, undefined, {});
      // `proofs` is on the list but not in the plan's skips: a leaf the
      // configuration declares unavailable.
      expect(result_.records.map((kept) => kept.test.n).sort()).toEqual([
        "bakes",
        "frosts",
        "proofs",
      ]);
      // What the lane skipped stays in the pass's records, for accounting.
      expect(result_.executions[0]!.records.map((kept) => kept.test.n).sort())
        .toEqual([
          "bakes",
          "delivery > drives",
          "frosts",
          "glazes",
          "pantry > stocks",
          "proofs",
        ]);
      expect(accountFor(batch, [], result_.executions, new Set()).silent)
        .toEqual([]);
    } finally {
      await Deno.remove(workDir, { recursive: true });
    }
  });

  it("counts no time for a test its own skip list named in what the batch's tests took", async () => {
    // A skip the lane registered is another lane's share, so its time is
    // not a test this batch ran. A skip a test registers itself is.
    const workDir = await Deno.makeTempDir({ prefix: "lane-skip-ran-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    const result = (
      name: string,
      outcome: ResultLine["outcome"],
      durationMs: number,
      listed = false,
    ): ResultLine => ({
      line: "result",
      file: "a.test.ts",
      name: [name],
      outcome,
      durationMs,
      ...(listed ? { listed: true as const } : {}),
    });
    try {
      await runBatch(
        {
          suite: suite({
            id: "workspace-unit",
            units: ["a-unit"],
            locate: () => ({ level: "unit", unit: "a-unit" }),
            command: (_units, context) =>
              Promise.resolve([{
                command: writingResults([
                  result("bakes", "pass", 250),
                  result("glazes", "skip", 4000, true),
                  result("frosts", "skip", 30),
                ]),
                cwd: context.root,
                results: { kind: "unit", scope: "bakery" },
              }]),
          }),
          units: [{ unit: "a-unit", skip: ["glazes"] }],
          runs: new Map([["a-unit", 1]]),
          projected: 0,
        },
        lane,
        workDir,
        spool,
        {},
      );
      const written: string[] = [];
      for await (const entry of Deno.readDir(spool)) {
        if (entry.isFile) {
          written.push(await Deno.readTextFile(`${spool}/${entry.name}`));
        }
      }
      expect(written.join("")).toContain(
        '"n":"ci-lane ran batch workspace-unit"},"outcome":"pass"' +
          ',"durationMs":280',
      );
    } finally {
      await Deno.remove(workDir, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
  });

  it("reports a producer's own variant in a default batch", async () => {
    // The execution was a default one, so a marker on its record
    // describes a configuration that did not run.
    const result = await spooling(
      {
        k: "integration",
        s: "runner",
        n: "attaches",
        v: "server-execution",
      },
      { recordSurfaces: [{ kind: "integration", scope: "runner" }] },
    );
    expect(result.records[0]!.test.v).toBe("server-execution");
    expect(result.conflicts.length).toBe(1);
  });

  it("says how far past a lane's budget the mandatory set went", async () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      await runLane(
        {
          lane: 1,
          of: 5,
          full: false,
          dryRun: true,
          laneCount: false,
          root: REPOSITORY,
          at: "2026-09-01T00:00:00Z",
        },
        {
          repository: {
            ...BAKERY,
            // A gate, and more units than five lanes' budgets hold.
            topology: () =>
              Promise.resolve([
                suite({ id: "repo-gates", units: ["deno-fmt"] }),
                suite({
                  id: "workspace-unit",
                  units: Array.from(
                    { length: 2000 },
                    (_, i) => `runtime/bakery/t${i}.test.ts`,
                  ),
                }),
              ]),
          },
          manifest: () =>
            Promise.resolve({
              // A manifest that knows one gate, which leaves every
              // other unit in the tree unknown and therefore mandatory.
              // The lane takes them all and says what that cost rather
              // than dropping work.
              manifest: manifestOf([{
                test: { k: "format", s: "repo", n: "deno-fmt" },
                suite: "repo-gates",
                unit: "deno-fmt",
                // Past a lane's budget and inside its bound, so it is
                // placed and reported rather than being unschedulable.
                cost: (TEST_DIALS.LANE_BUDGET_SECONDS +
                  TEST_DIALS.LANE_BOUND_SECONDS) / 2,
              }]),
              objectName: "manifest-fixture.json.gz",
            }),
        },
      );
    } finally {
      console.log = log;
    }
    expect(lines.join("\n")).toContain("past its");
  });
});

describe("the last corners of a lane's bookkeeping", () => {
  it("puts two identities of one unit in one batch, and skips neither", () => {
    const manifest = manifestOf([
      { cost: 3 },
      { test: { k: "unit", s: "bakery", n: "glaze > browns" }, cost: 5 },
    ]);
    const bakery = suite({
      id: "workspace-unit",
      units: ["runtime/bakery/glaze.test.ts"],
    });
    const batches = batchesOf(
      [bakery],
      pricedFor([bakery], manifest),
      manifest.entries.map((entry) => ({
        entry,
        reason: "value" as const,
        repeats: 1,
      })),
    );
    expect(batches.length).toBe(1);
    expect(batches[0]!.units).toEqual([{
      unit: "runtime/bakery/glaze.test.ts",
      skip: [],
    }]);
  });

  it("drops a selection whose suite the topology no longer has", () => {
    // A manifest naming a suite this tree does not declare is a
    // manifest written before the suite was renamed or removed.
    const manifest = manifestOf([{ suite: "a-suite-that-left" }]);
    expect(
      batchesOf([], pricedFor([], manifest), [{
        entry: manifest.entries[0]!,
        reason: "value",
        repeats: 1,
      }]),
    ).toEqual([]);
  });
});

describe("unsettled()", () => {
  it("returns the batch's units holding a failure, and leaves out a failure placed in none of them", () => {
    const record = (n: string, outcome: TestRecord["outcome"]): TestRecord => ({
      line: "record",
      test: { k: "unit", s: "bakery", n },
      outcome,
      durationMs: 1,
    });
    const batch = {
      suite: suite({
        id: "workspace-unit",
        units: ["held.test.ts", "elsewhere.test.ts"],
        locate: (placed: { test: TestIdentity }) => {
          const unit = placed.test.n.split(" > ")[0];
          return unit === "nowhere"
            ? undefined
            : { level: "unit" as const, unit: `${unit}.test.ts` };
        },
      }),
      units: [{ unit: "held.test.ts", skip: [] }],
      runs: new Map([["held.test.ts", 1]]),
      projected: 0,
    };
    const failing = unsettled(batch, [
      record("held > fails", "fail"),
      record("held > passes", "pass"),
      record("elsewhere > fails", "fail"),
      record("nowhere > fails", "fail"),
    ]);
    expect(failing).toEqual(
      new Map([[
        "held.test.ts",
        new Set([
          testIdentityKey({ k: "unit", s: "bakery", n: "held > fails" }),
        ]),
      ]]),
    );
  });
});

describe("stopOnSignals()", () => {
  it("returns a stop that receives SIGINT or SIGTERM once it is sent", () => {
    for (const sent of ["SIGINT", "SIGTERM"] as const) {
      const handlers = new Map<Deno.Signal, () => void>();
      const stop = stopOnSignals((signal, handler) => {
        handlers.set(signal, handler);
      });
      expect([...handlers.keys()]).toEqual(["SIGINT", "SIGTERM"]);
      expect(stop.signal).toBeUndefined();
      handlers.get(sent)!();
      expect(stop.signal).toBe(sent);
    }
  });
});

describe("writing the lane's records into its spool", () => {
  it("writes nothing when there is nothing to write", async () => {
    // A lane that opened no capability and ran no batch has nothing to
    // say about either, and an empty fragment would be a report of a
    // run that did not happen.
    const spool = await Deno.makeTempDir({ prefix: "lane-empty-" });
    spoolRecords(spool, []);
    expect(await Array.fromAsync(Deno.readDir(spool))).toEqual([]);
    await Deno.remove(spool, { recursive: true });
  });

  it("says nothing where the spool cannot be written", async () => {
    // Recording is telemetry: a spool this process cannot write costs
    // the run its records and must not cost it the run.
    //
    // The spool is a path underneath a file, which no user can make a
    // directory of, so the case occurs whoever the suite runs as. A
    // path that merely does not exist would not do: the superuser
    // creates it and the case never happens.
    const file = await Deno.makeTempFile({ prefix: "lane-not-a-dir-" });
    try {
      expect(() =>
        spoolRecords(`${file}/spool`, [{
          line: "record",
          test: { k: "gate", s: "ci", n: "ci-lane setup deno" },
          outcome: "pass",
          durationMs: 1,
        }])
      ).not.toThrow();
    } finally {
      await Deno.remove(file);
    }
  });
});

describe("reading a batch's records against what it was asked to run", () => {
  const UNIT = "runtime/bakery/glaze.test.ts";

  /**
   * A batch of one unit run `runs` times, over a suite that locates by
   * scope.
   */
  function batch(runs = 1) {
    return {
      suite: suite({
        id: "workspace-unit",
        units: [UNIT],
        locate: (record: { test: { k: string; s: string } }) =>
          record.test.s === "bakery"
            ? { level: "unit" as const, unit: UNIT }
            : undefined,
      }),
      units: [{ unit: UNIT, skip: [] }],
      runs: new Map([[UNIT, runs]]),
      projected: 0,
    };
  }

  /** One record, as a runner writes it. */
  function record(n: string, outcome: "pass" | "fail"): TestRecord {
    return {
      line: "record",
      test: { k: "unit", s: "bakery", n },
      outcome,
      durationMs: 1,
    };
  }

  /** One pass over that unit, recording `records`, registering `registered`. */
  function once(
    records: TestRecord[],
    registered = new Map<string, Set<string>>(),
  ): Execution[] {
    return [{ units: [UNIT], records, registered }];
  }

  /** The names of what the passes missed. */
  const names = (missed: readonly Missed[]) => missed.map(({ name }) => name);

  /** The selections that ask for one identity of that unit. */
  function asked(n: string) {
    return [{
      entry: {
        test: { k: "unit", s: "bakery", n },
        suite: "workspace-unit",
        unit: UNIT,
        cost: 1,
        score: 0.5,
        inputs: { catches: 0, sources: 0, churn: 0 },
        flakeRate: 0,
        repeats: 1,
      },
      reason: "value" as const,
      repeats: 1,
    }];
  }

  it("says a unit that recorded something ran", () => {
    const found = accountFor(
      batch(),
      asked("glaze > sets"),
      once([record("glaze > sets", "pass")]),
      new Set(),
    );
    expect(found).toEqual({
      gating: [],
      excused: [],
      unaccounted: [],
      absent: [],
      silent: [],
      failedUnits: [],
    });
  });

  it("keeps a failure the run fails for apart from one it excuses", () => {
    const excused = testIdentityKey({ k: "unit", s: "bakery", n: "flaky" });
    const found = accountFor(
      batch(),
      asked("flaky"),
      once([record("flaky", "fail"), record("glaze > sets", "fail")]),
      new Set([excused]),
    );
    expect(found.excused).toEqual([excused]);
    expect(found.gating).toEqual([
      testIdentityKey({ k: "unit", s: "bakery", n: "glaze > sets" }),
    ]);
  });

  it("counts one identity once, however many times it failed", () => {
    // A repeated identity fails once per execution, and the lane has one
    // thing to say about it.
    const found = accountFor(
      batch(),
      asked("glaze > sets"),
      once([record("glaze > sets", "fail"), record("glaze > sets", "fail")]),
      new Set(),
    );
    expect(found.gating.length).toBe(1);
  });

  it("names the unit a failure was seen in, excused or not", () => {
    // A measured set holding that unit measured its member through a
    // failing test, so its number is short by whatever that test would
    // have reached.
    const excused = testIdentityKey({ k: "unit", s: "bakery", n: "flaky" });
    const found = accountFor(
      batch(),
      asked("flaky"),
      once([record("flaky", "fail")]),
      new Set([excused]),
    );
    expect(found.failedUnits).toEqual([UNIT]);
  });

  it("names an identity no record accounts for", () => {
    // A manifest is hours old by construction, so an identity it names
    // and the tree has since renamed records under the new name. That
    // costs an excusal rather than the run.
    const found = accountFor(
      batch(),
      asked("glaze > sets"),
      once([record("glaze > sets under its new name", "pass")]),
      new Set(),
    );
    expect(names(found.unaccounted)).toEqual([
      testIdentityKey({ k: "unit", s: "bakery", n: "glaze > sets" }),
    ]);
  });

  it("accounts for a describe by a record of a test inside it", () => {
    // Ingestion drops the case a describe reports for itself wherever a
    // test inside it reports, skipped or not, so a describe that passed
    // leaves no record under its own title.
    const key = (n: string) => testIdentityKey({ k: "unit", s: "bakery", n });
    const found = accountFor(
      batch(),
      [
        ...asked("glaze"),
        ...asked("glaze > icing"),
        ...asked("glazed"),
        ...asked("glaze > icing > sets > firmly"),
      ],
      once([record("glaze > icing > sets", "pass")]),
      new Set(),
    );
    // A name sharing only its first characters encloses nothing, and a
    // test inside the one recorded is not accounted for by it.
    expect(names(found.unaccounted)).toEqual(
      [key("glaze > icing > sets > firmly"), key("glazed")].sort(),
    );
  });

  it("reads only the selections its own suite was given", () => {
    // A lane hands every batch the whole lane's selections. Another
    // suite's identity is not this batch's to account for, and counting
    // it would withdraw the excusal of every batch in a mixed lane.
    const elsewhere = asked("pantry > stocks");
    elsewhere[0]!.entry.suite = "runner-unit";
    const found = accountFor(
      batch(),
      [...asked("glaze > sets"), ...elsewhere],
      once([record("glaze > sets", "pass")]),
      new Set(),
    );
    expect(names(found.unaccounted)).toEqual([]);
  });

  it("says what an excusal turned on, either way round", () => {
    // A reader of a green run needs to know a failure went by, and a
    // reader of a red one needs to know which rule turned it red.
    const said = (excusing: boolean): string => {
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      try {
        describeAccounting(
          "workspace-unit",
          {
            gating: [],
            excused: ["unit\tbakery\tflaky"],
            unaccounted: [],
            absent: [],
            silent: [{ name: UNIT, passes: [1], of: 1 }],
            failedUnits: [],
          },
          excusing,
        );
      } finally {
        console.log = log;
      }
      return lines.join("\n");
    };
    expect(said(true)).toContain("do not fail this run");
    expect(said(false)).toContain("did not account for everything");
    expect(said(true)).toContain(`- ${UNIT}`);
    expect(said(true)).toContain("recorded nothing");
  });

  it("names every list its verdict turns on", () => {
    // The excusal turns on the unaccounted list, and a summary saying a
    // batch left something unaccounted for without saying what is a
    // message nobody can act on. The same goes for what the lane failed
    // for: the runner's own output is buried in a log, and the summary
    // is where a reader looks.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeAccounting(
        "workspace-unit",
        {
          gating: ["unit\tbakery\tglaze > burns"],
          excused: ["unit\tbakery\tflaky"],
          unaccounted: [{
            name: "unit\tbakery\tglaze > sets",
            passes: [1],
            of: 1,
          }],
          absent: ["unit\tbakery\tglaze > cools"],
          silent: [{ name: UNIT, passes: [1], of: 1 }],
          failedUnits: [UNIT],
        },
        false,
      );
    } finally {
      console.log = log;
    }
    const text = lines.join("\n");
    for (
      const named of [
        "unit\tbakery\tglaze > burns",
        "unit\tbakery\tflaky",
        "unit\tbakery\tglaze > sets",
        "unit\tbakery\tglaze > cools",
        UNIT,
      ]
    ) {
      expect([named, text.includes(`- ${named}`)]).toEqual([named, true]);
    }
  });

  it("says which passes missed what only some of them missed", () => {
    // A rename leaves an identity missing from every pass, and a pass
    // that stopped part way leaves it missing from that pass alone. The
    // reader needs to know which of the two it is.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeAccounting(
        "workspace-unit",
        {
          gating: [],
          excused: [],
          unaccounted: [
            { name: "unit\tbakery\trenamed", passes: [1, 2, 3], of: 3 },
            { name: "unit\tbakery\tstopped", passes: [2], of: 3 },
          ],
          absent: [],
          silent: [{ name: UNIT, passes: [1, 3], of: 3 }],
          failedUnits: [],
        },
        false,
      );
    } finally {
      console.log = log;
    }
    const text = lines.join("\n");
    expect(text).toContain("- unit\tbakery\trenamed\n");
    expect(text).toContain("- unit\tbakery\tstopped (pass 2 of 3)");
    expect(text).toContain(`- ${UNIT} (passes 1 and 3 of 3)`);
  });

  it("says nothing about a batch that did everything asked of it", () => {
    // A lane that found nothing to say adds nothing to the summary. The
    // batch's own measurement is what says it ran.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeAccounting(
        "workspace-unit",
        {
          gating: [],
          excused: [],
          unaccounted: [],
          absent: [],
          silent: [],
          failedUnits: [UNIT],
        },
        true,
      );
    } finally {
      console.log = log;
    }
    expect(lines).toEqual([]);
  });

  it("accounts for a stand-in by its unit having recorded", () => {
    // No record will ever carry a stand-in's name: a real record is
    // named for a test and a stand-in is named for a file.
    const standIn = asked(`unrecorded ${UNIT}`);
    const found = accountFor(
      batch(),
      standIn,
      once([record("glaze > sets", "pass")]),
      new Set(),
    );
    expect(names(found.unaccounted)).toEqual([]);
  });

  describe("over several passes", () => {
    /** A pass that recorded `records` and said nothing it registered. */
    const pass = (...records: TestRecord[]) => ({
      units: [UNIT],
      records,
      registered: new Map<string, Set<string>>(),
    });

    it("names an identity one pass missed that another recorded", () => {
      // The second pass stopped part way, so it did not run what it was
      // asked to however much the first pass recorded.
      const found = accountFor(
        batch(3),
        [...asked("glaze > sets"), ...asked("glaze > cools")],
        [
          pass(record("glaze > sets", "fail"), record("glaze > cools", "pass")),
          pass(record("glaze > sets", "fail")),
          pass(record("glaze > sets", "fail"), record("glaze > cools", "pass")),
        ],
        new Set(),
      );
      expect(found.unaccounted).toEqual([{
        name: testIdentityKey({ k: "unit", s: "bakery", n: "glaze > cools" }),
        passes: [2],
        of: 3,
      }]);
    });

    it("counts the passes that ran, where the lane stopped before the rest", () => {
      // A lane told to stop starts no further pass, so the one pass that
      // ran is every pass that could have recorded the identity.
      const found = accountFor(
        batch(3),
        [...asked("glaze > sets"), ...asked("glaze > cools")],
        [pass(record("glaze > sets", "fail"))],
        new Set(),
      );
      expect(found.unaccounted).toEqual([{
        name: testIdentityKey({ k: "unit", s: "bakery", n: "glaze > cools" }),
        passes: [1],
        of: 1,
      }]);
    });

    it("names a unit one pass recorded nothing for", () => {
      const found = accountFor(
        batch(2),
        asked("glaze > sets"),
        [pass(record("glaze > sets", "pass")), pass()],
        new Set(),
      );
      expect(found.silent).toEqual([{ name: UNIT, passes: [2], of: 2 }]);
    });

    it("asks a pass only for the units it was asked to run", () => {
      // The unit runs once, so the batch's second pass is another unit's.
      const found = accountFor(
        batch(),
        asked("glaze > sets"),
        [
          pass(record("glaze > sets", "pass")),
          {
            units: [],
            records: [],
            registered: new Map<string, Set<string>>(),
          },
        ],
        new Set(),
      );
      expect(found.unaccounted).toEqual([]);
      expect(found.silent).toEqual([]);
    });

    it("names the units a failure was seen in over every pass", () => {
      // Coverage is measured through every pass, so a failure in any of
      // them leaves the unit's number short.
      const found = accountFor(
        batch(2),
        asked("glaze > sets"),
        [
          pass(record("glaze > sets", "pass")),
          pass(record("glaze > sets", "fail")),
        ],
        new Set(),
      );
      expect(found.failedUnits).toEqual([UNIT]);
      expect(found.gating).toEqual([
        testIdentityKey({ k: "unit", s: "bakery", n: "glaze > sets" }),
      ]);
    });

    it("judges each pass by what that pass registered", () => {
      // The first pass's processes said the tree holds no `glaze > cools`.
      // The second pass wrote no registered names, as a process that stopped
      // before its module loaded writes none, so it cannot say the same.
      const found = accountFor(
        batch(2),
        [...asked("glaze > sets"), ...asked("glaze > cools")],
        [
          {
            units: [UNIT],
            records: [record("glaze > sets", "fail")],
            registered: new Map([[UNIT, new Set(["glaze > sets"])]]),
          },
          pass(record("glaze > sets", "fail")),
        ],
        new Set(),
      );
      expect([found.unaccounted, found.absent]).toEqual([
        [{
          name: testIdentityKey({ k: "unit", s: "bakery", n: "glaze > cools" }),
          passes: [2],
          of: 2,
        }],
        [],
      ]);
    });
  });

  describe("an identity no record accounts for, read against what its unit registered", () => {
    const key = (n: string) => testIdentityKey({ k: "unit", s: "bakery", n });

    /** What the batch found for `name`, given its unit's registrations. */
    function reading(name: string, registered: readonly string[] | undefined) {
      return accountFor(
        batch(),
        asked(name),
        once(
          [record("glaze > sets", "pass")],
          registered === undefined
            ? new Map()
            : new Map([[UNIT, new Set(registered)]]),
        ),
        new Set(),
      );
    }

    it("sets it apart as absent where its unit registered no test by that name", () => {
      // The manifest carries a test the tree does not hold, renamed since
      // or only ever run on a branch. No run of this tree records it.
      const found = reading("glaze > cools", ["glaze", "glaze > sets"]);
      expect([names(found.unaccounted), found.absent]).toEqual([
        [],
        [key("glaze > cools")],
      ]);
    });

    it("keeps it unaccounted for where its unit registered it", () => {
      // The tree holds the test and nothing recorded it, which is what an
      // invocation that stopped part way through leaves.
      const found = reading("glaze > cools", [
        "glaze",
        "glaze > sets",
        "glaze > cools",
      ]);
      expect([names(found.unaccounted), found.absent]).toEqual([
        [key("glaze > cools")],
        [],
      ]);
    });

    it("keeps it unaccounted for where its unit registered nothing", () => {
      // A process that stopped before its module loaded wrote no
      // registrations, and a suite whose tests write no results writes none
      // at all.
      const found = reading("glaze > cools", undefined);
      expect([names(found.unaccounted), found.absent]).toEqual([
        [key("glaze > cools")],
        [],
      ]);
    });

    it("keeps a describe unaccounted for where its unit registered a test inside it", () => {
      // Registrations hold each leaf's whole chain and not the describes
      // along it, so a nested describe is known by the leaves inside it.
      const found = reading("glaze > icing", [
        "glaze",
        "glaze > sets",
        "glaze > icing > sets",
      ]);
      expect([names(found.unaccounted), found.absent]).toEqual([
        [key("glaze > icing")],
        [],
      ]);
    });

    it("keeps a leaf unaccounted for where its unit registered its describe and no leaf at all", () => {
      // A process whose bdd re-export recorded no leaves registered each
      // outermost describe and nothing beneath it, which says nothing
      // about any leaf.
      const found = reading("glaze > cools", ["glaze"]);
      expect([names(found.unaccounted), found.absent]).toEqual([
        [key("glaze > cools")],
        [],
      ]);
    });

    it("sets a leaf apart as absent where its unit never registered its outermost describe", () => {
      const found = reading("glaze > cools", ["proof", "proof > rises"]);
      expect([names(found.unaccounted), found.absent]).toEqual([
        [],
        [key("glaze > cools")],
      ]);
    });

    it("keeps a step unaccounted for beneath a test its unit registered", async () => {
      // A test names its steps as its body runs, so a test process
      // registers the test and none of its steps. Here the first step is
      // withheld as flaky and fails, the test returns before the second,
      // and the second is still in the tree. A sibling the tree does not
      // hold is asked for beside it.
      const dir = await Deno.makeTempDir({ prefix: "lane-registrations-" });
      const file = "glaze.test.ts";
      try {
        const real = {
          suite: suite({
            id: "workspace-unit",
            units: [file],
            locate: (record) =>
              record.test.s === "bakery" && record.file === file
                ? { level: "unit" as const, unit: file }
                : undefined,
            command: () =>
              Promise.resolve([{
                command: writingResults([
                  {
                    line: "registered",
                    file,
                    names: [["glaze"], ["glaze", "sets"]],
                  },
                  {
                    line: "result",
                    file,
                    name: ["glaze", "sets", "first"],
                    outcome: "fail",
                    durationMs: 1,
                    failure: "Error: flaky first step",
                  },
                  {
                    line: "result",
                    file,
                    name: ["glaze", "sets"],
                    outcome: "pass",
                    durationMs: 2,
                    container: true,
                  },
                  {
                    line: "result",
                    file,
                    name: ["glaze"],
                    outcome: "pass",
                    durationMs: 3,
                    container: true,
                  },
                ], 1),
                cwd: dir,
                results: { kind: "unit", scope: "bakery" },
              }]),
          }),
          units: [{ unit: file, skip: [] }],
          runs: new Map([[file, 1]]),
          projected: 0,
        };
        const log = console.log;
        console.log = () => {};
        let result;
        try {
          result = await runBatch(
            real,
            { root: dir } as LaneOptions,
            dir,
            undefined,
            {},
          );
        } finally {
          console.log = log;
        }
        const asking = (n: string) =>
          asked(n).map((selection) => ({
            ...selection,
            entry: { ...selection.entry, unit: file },
          }));
        const found = accountFor(
          real,
          [
            ...asking("glaze > sets > first"),
            ...asking("glaze > sets > second"),
            ...asking("glaze > cools"),
          ],
          result.executions,
          new Set([key("glaze > sets > first")]),
        );
        expect(found).toEqual({
          gating: [],
          excused: [key("glaze > sets > first")],
          unaccounted: [{
            name: key("glaze > sets > second"),
            passes: [1],
            of: 1,
          }],
          absent: [key("glaze > cools")],
          silent: [],
          failedUnits: [file],
        });
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });
});

describe("what a batch reads of what a whole run registered", () => {
  const UNIT = "runtime/bakery#browser-test";

  /**
   * Runs a batch of one unit that holds every file of a package's browser
   * tests, whose process leaves the mark `run` describes and whose results
   * `results` declares.
   */
  async function registeredBy(
    run: Record<string, unknown>,
    results?: ResultsDeclaration,
  ) {
    const dir = await Deno.makeTempDir({ prefix: "lane-whole-run-" });
    const mark = JSON.stringify(run);
    const batch = {
      suite: suite({
        id: "workspace-unit",
        units: [UNIT],
        locate: (record) =>
          record.test.k === "browser" && record.test.s === "bakery"
            ? { level: "unit" as const, unit: UNIT }
            : undefined,
        command: (_units, context) =>
          Promise.resolve([{
            command: [
              Deno.execPath(),
              "eval",
              `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
               Deno.mkdirSync(dir, { recursive: true });
               Deno.writeTextFileSync(\`\${dir}/whole-run-fixture.json\`, ${
                JSON.stringify(mark)
              });`,
            ],
            cwd: context.root,
            ...(results === undefined ? {} : { results }),
          }]),
      }),
      units: [{ unit: UNIT, skip: [] }],
      runs: new Map([[UNIT, 1]]),
      projected: 0,
    };
    const log = console.log;
    console.log = () => {};
    try {
      return (await runBatch(
        batch,
        { root: REPOSITORY } as LaneOptions,
        dir,
        undefined,
        {},
      )).executions[0]!.registered;
    } finally {
      console.log = log;
      await Deno.remove(dir, { recursive: true });
    }
  }

  it("gives the unit its records belong to every name the mark holds", async () => {
    // One process runs every file of the unit, so its mark says what the
    // whole unit registered.
    expect(
      await registeredBy({
        kind: "browser",
        scope: "bakery",
        tests: {
          "runtime/bakery/a.browser.test.ts": ["renders"],
          "runtime/bakery/b.browser.test.ts": ["clicks"],
        },
      }),
    ).toEqual(new Map([[UNIT, new Set(["renders", "clicks"])]]));
  });

  it("gives the unit an empty set where its files registered nothing", async () => {
    // A run that registered no test at all still says its unit holds none,
    // so every name the manifest lists for it reads as one the tree does
    // not hold.
    expect(
      await registeredBy({
        kind: "browser",
        scope: "bakery",
        tests: { "runtime/bakery/a.browser.test.ts": [] },
      }),
    ).toEqual(new Map([[UNIT, new Set()]]));
  });

  it("qualifies the names a mark holds by their files where the results are", async () => {
    // The records of such a unit are qualified by file, so a name the mark
    // left bare would read as one the unit never registered.
    const tests = {
      "runtime/bakery/a.browser.test.ts": ["renders"],
      "runtime/bakery/b.browser.test.ts": ["renders"],
    };
    const mark = { kind: "browser", scope: "bakery", tests };
    expect(
      await registeredBy(mark, {
        kind: "browser",
        scope: "bakery",
        qualifiedByFile: true,
      }),
    ).toEqual(
      new Map([[
        UNIT,
        new Set([
          "runtime/bakery/a.browser.test.ts::renders",
          "runtime/bakery/b.browser.test.ts::renders",
        ]),
      ]]),
    );
    expect(await registeredBy(mark, { kind: "browser", scope: "bakery" }))
      .toEqual(new Map([[UNIT, new Set(["renders"])]]));
  });

  it("gives no unit a mark whose records would belong to none", async () => {
    expect(
      await registeredBy({
        kind: "browser",
        scope: "pantry",
        tests: { "runtime/pantry/a.browser.test.ts": ["renders"] },
      }),
    ).toEqual(new Map());
  });
});

describe("two files of one scope whose tests share a name", () => {
  it("records, registers and skips each test under its own file", async () => {
    // The purpose of qualifying names by file: two files of one scope may
    // name a test alike and still be two identities, from the results the
    // runner writes through the records and registrations the lane reads
    // to the skip list it hands the runner back.
    const dir = await Deno.makeTempDir({ prefix: "lane-qualified-" });
    const [a, b] = ["tools/test/a.test.ts", "tools/test/b.test.ts"];
    const real = fileSuite({
      id: "tools",
      needs: ["deno"],
      parts: [{
        packageDir: "tools",
        flags: [],
        records: { kind: "unit", scope: "tools", qualifiedByFile: true },
        files: [a, b],
      }],
    });
    const handed: Invocation[] = [];
    const lines: (RegisteredLine | ResultLine)[] = [a, b].flatMap((file) => [
      {
        line: "registered" as const,
        file,
        names: [["parse"], ["parse", "empty"], ["parse", "slowly"]],
      },
      {
        line: "result" as const,
        file,
        name: ["parse", "empty"],
        outcome: file === a ? "pass" as const : "fail" as const,
        durationMs: 1,
      },
    ]);
    const batch = {
      suite: {
        ...real,
        // The suite's own invocation, with a process standing in for
        // `deno test` that writes what the two files would.
        command: async (
          units: readonly UnitRequest[],
          context: CommandContext,
        ) =>
          (await real.command(units, context)).map((invocation) => {
            handed.push(invocation);
            return { ...invocation, command: writingResults(lines), cwd: dir };
          }),
      },
      units: [
        { unit: a, skip: [] },
        { unit: b, skip: [`${b}::parse > slowly`] },
      ],
      runs: new Map([[a, 1], [b, 1]]),
      projected: 0,
    };
    const log = console.log;
    console.log = () => {};
    try {
      const [execution] = (await runBatch(
        batch,
        { root: dir } as LaneOptions,
        dir,
        undefined,
        {},
      )).executions;
      expect(
        execution!.records.map((record) => [record.test.n, record.outcome]),
      ).toEqual(
        expect.arrayContaining([
          [`${a}::parse > empty`, "pass"],
          [`${b}::parse > empty`, "fail"],
        ]),
      );
      expect(execution!.registered.get(b)).toEqual(
        new Set([`${b}::parse`, `${b}::parse > empty`, `${b}::parse > slowly`]),
      );
      expect(
        parseSkipList(
          await Deno.readTextFile(handed[0]!.env![SKIP_LIST_VARIABLE]!),
        ),
      ).toEqual({ [b]: ["parse > slowly"] });
    } finally {
      console.log = log;
      await Deno.remove(dir, { recursive: true });
    }
  });
});

describe("what a lane does with the batches it was given", () => {
  const UNIT = "runtime/bakery/test/glaze.test.ts";

  /**
   * A command that records the unit having run, and then does whatever
   * the case asked for. Every real suite records what it ran, and a lane
   * reads the records to decide what its batches came to, so a fixture
   * that recorded nothing would be testing the lane against a runner
   * shaped like nothing in the tree.
   */
  function recording(then: string, outcome = "pass"): string[] {
    return [
      Deno.execPath(),
      "eval",
      `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
       Deno.mkdirSync(dir, { recursive: true });
       Deno.writeTextFileSync(
         \`\${dir}/fragment-fixture-\${crypto.randomUUID()}.ndjson\`,
         JSON.stringify({
           line: "record",
           test: { k: "unit", s: "bakery", n: "glaze > sets" },
           outcome: ${JSON.stringify(outcome)},
           durationMs: 1,
         }) + "\\n",
       );
       ${then}`,
    ];
  }

  /** A topology of one suite running the command a case names. */
  function topology(command: readonly string[]) {
    return () =>
      Promise.resolve([
        suite({
          id: "workspace-unit",
          units: [UNIT],
          locate: (record) =>
            record.test.k === "unit" && record.test.s === "bakery"
              ? { level: "unit" as const, unit: UNIT }
              : undefined,
          command: (_units, context) =>
            Promise.resolve([{ command: [...command], cwd: context.root }]),
        }),
      ]);
  }

  /** A manifest selecting that suite's one unit. */
  function selecting(manifest: Manifest = manifestOf([{ unit: UNIT }])) {
    return () =>
      Promise.resolve({
        manifest,
        objectName: "manifest-fixture.json.gz",
      });
  }

  /** The manifest above, holding that one identity back as flaky. */
  function withholding(): Manifest {
    const manifest = manifestOf([{ unit: UNIT, flakeRate: 0.9 }]);
    manifest.withheld = [{
      test: manifest.entries[0]!.test,
      suite: "workspace-unit",
      reason: "flaky",
    }];
    return manifest;
  }

  /**
   * Runs a lane over that suite, and returns its verdict beside the
   * measurements it wrote. The spool is the lane's own, so what it
   * records about itself stays here rather than reaching the spool of
   * the run testing it. Its coverage directory is private too: the lane
   * converts every profile it finds there, including an enclosing CI
   * run's profiles if it shares that run's directory. It runs as it would
   * outside a job unless `runnerTemp` names the job's temporary directory,
   * writes step outputs only to `githubOutput`, and writes no step summary,
   * so that a lane run here inside a job never writes into the job's own
   * step.
   */
  async function run(
    command: readonly string[],
    over: {
      full?: boolean;
      manifest?: Manifest;
      stop?: LaneStop;
      runnerTemp?: string;
      githubOutput?: string;
    } = {},
  ): Promise<{
    ok: boolean;
    measured: TestRecord[];
    annotations: string[];
    printed: string[];
  }> {
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    const { stop, runnerTemp, githubOutput } = over;
    const restore = setEnv({
      RUNNER_TEMP: runnerTemp,
      GITHUB_OUTPUT: githubOutput,
      GITHUB_STEP_SUMMARY: undefined,
    });
    const log = console.log;
    const annotations: string[] = [];
    const printed: string[] = [];
    console.log = (line: string) => {
      printed.push(line);
      if (line.startsWith("::error")) annotations.push(line);
    };
    try {
      const ok = await runLane(
        {
          lane: 1,
          of: 1,
          full: over.full ?? false,
          dryRun: false,
          laneCount: false,
          root: REPOSITORY,
          at: "2026-09-01T00:00:00Z",
          coverageDir: `${spool}/coverage`,
        },
        {
          repository: {
            ...BAKERY,
            topology: topology(command),
          },
          manifest: selecting(over.manifest),
          spool: () => spool,
          ...(stop === undefined ? {} : { stop: () => stop }),
        },
      );
      const written = (await Promise.all(
        (await Array.fromAsync(Deno.readDir(spool)))
          .filter((entry) => entry.isFile)
          .map((entry) => Deno.readTextFile(`${spool}/${entry.name}`)),
      )).join("");
      const measured = written.split("\n")
        .filter((line) => line.length > 0)
        .map((line) => JSON.parse(line) as TestRecord);
      return { ok, measured, annotations, printed };
    } finally {
      console.log = log;
      restore();
      await Deno.remove(spool, { recursive: true });
    }
  }

  /**
   * The outcome the lane recorded for its one batch, whether or not that
   * batch ran with coverage on.
   */
  function batchOutcome(measured: readonly TestRecord[]): string | undefined {
    return measured.find((record) =>
      batchMeasurement(record.test.n)?.suite === "workspace-unit"
    )?.outcome;
  }

  /** The identities the lane recorded excusing. */
  function excusedIn(measured: readonly TestRecord[]): string[] {
    return measured.flatMap((record) => {
      const key = excusedMeasurement(record.test.n);
      return key === undefined ? [] : [key];
    });
  }

  /** The one identity the manifests here hold, as a canonical key. */
  const glaze = testIdentityKey({ k: "unit", s: "bakery", n: "glaze > sets" });

  it("passes when every batch passed", async () => {
    const { ok, measured } = await run(recording(""));
    expect(ok).toBe(true);
    // The measurement says what the lane says. A batch recorded green
    // while the lane reports red, or the other way about, is one commit
    // carrying both outcomes for the identity.
    expect(batchOutcome(measured)).toBe("pass");
  });

  it("leaves excused failures out of the live annotations", async () => {
    const restore = setEnv({
      GITHUB_ACTIONS: "true",
      GITHUB_STEP_SUMMARY: undefined,
    });
    try {
      const { ok, annotations } = await run(recording("", "fail"), {
        full: true,
        manifest: withholding(),
      });
      expect(ok).toBe(true);
      expect(annotations).toEqual([]);
    } finally {
      restore();
    }
  });

  for (const missingManifest of [false, true]) {
    const title = missingManifest
      ? "keeps later batches running when rerun-command lookup cannot read the workspace manifest"
      : "annotates a gating failure before starting the next batch and keeps running the lane";
    it(title, async () => {
      const spool = await Deno.makeTempDir({ prefix: "lane-early-failure-" });
      const lines: string[] = [];
      const entries = ["first", "second"].map((name, index) => ({
        test: { k: "unit" as const, s: "bakery", n: `${name} > runs` },
        suite: name,
        unit: `packages/bakery/${name}.test.ts`,
        cost: 2 - index,
      }));
      let secondRan = false;
      const reporting = (index: number) => {
        const entry = entries[index]!;
        return suite({
          id: entry.suite,
          units: [entry.unit],
          locate: (record) =>
            record.test.n === entry.test.n
              ? { level: "unit", unit: entry.unit }
              : undefined,
          command: (_units, context) => {
            if (index === 1) {
              expect(lines.filter((line) => line.startsWith("::error")))
                .toHaveLength(1);
              expect(lines.some((line) => line.startsWith("FAILED:")))
                .toBe(false);
              secondRan = true;
            }
            return Promise.resolve([{
              command: [
                Deno.execPath(),
                "eval",
                `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
               Deno.mkdirSync(dir, { recursive: true });
               Deno.writeTextFileSync(
                 dir + "/fragment-fixture.ndjson",
                 JSON.stringify(${
                  JSON.stringify({
                    line: "record",
                    test: entry.test,
                    outcome: index === 0 ? "fail" : "pass",
                    durationMs: 1,
                  })
                }) + "\\n",
               );`,
              ],
              cwd: context.root,
            }]);
          },
        });
      };
      const restore = setEnv({
        RUNNER_TEMP: undefined,
        GITHUB_ACTIONS: "true",
        GITHUB_STEP_SUMMARY: undefined,
      });
      const warnings: unknown[][] = [];
      const warn = console.warn;
      console.warn = (...args: unknown[]) => warnings.push(args);
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      try {
        const ok = await runLane({
          lane: 1,
          of: 1,
          full: true,
          dryRun: false,
          laneCount: false,
          root: missingManifest ? spool : REPOSITORY,
          at: "2026-09-01T00:00:00Z",
          coverageDir: `${spool}/coverage`,
        }, {
          repository: {
            ...BAKERY,
            aliases: noAliasesFrom(missingManifest ? spool : REPOSITORY),
            topology: () => Promise.resolve([reporting(0), reporting(1)]),
          },
          manifest: () =>
            Promise.resolve({
              manifest: manifestOf(entries),
              objectName: "manifest-fixture.json.gz",
            }),
          spool: () => spool,
        });
        expect(ok).toBe(false);
        expect(secondRan).toBe(true);
        expect(warnings).toHaveLength(missingManifest ? 1 : 0);
        expect(lines.filter((line) => line.startsWith("::error")))
          .toHaveLength(1);
        expect(lines.some((line) => line.startsWith("FAILED:"))).toBe(true);
      } finally {
        console.log = log;
        console.warn = warn;
        restore();
        await Deno.remove(spool, { recursive: true });
      }
    });
  }

  it("fails a lane told to stop, runs nothing more, and says what it spent", async () => {
    const stop = new LaneStop();
    stop.receive("SIGINT");
    const { ok, measured } = await run(recording(""), { stop });
    expect(ok).toBe(false);
    expect(batchOutcome(measured)).toBeUndefined();
    // A stopped lane has failed, and what it measured about itself says
    // so.
    expect(
      measured.find((record) => record.test.n === laneMeasurementName("spent"))
        ?.outcome,
    ).toBe("fail");
  });

  describe("what a lane records about itself as a whole", () => {
    /**
     * The manifest the lane selects by, charging the suite twelve
     * seconds to hold, three to open the unit, and the identity's own
     * second: sixteen in all, and nothing to open `deno`.
     */
    function charging(): Manifest {
      const manifest = manifestOf([{ unit: UNIT }]);
      manifest.calibration.suites["workspace-unit"] = {
        overhead: 12,
        correction: 1,
        unitOverhead: 3,
      };
      return manifest;
    }

    /** The figure one of the lane's own measurements holds. */
    function figure(
      measured: readonly TestRecord[],
      kind: LaneMeasurementKind,
    ): TestRecord | undefined {
      return measured.find((record) =>
        record.test.n === laneMeasurementName(kind)
      );
    }

    it("records what its batch was charged beside what it spent", async () => {
      const { measured } = await run(recording(""), { manifest: charging() });
      const named = (kind: "spent" | "projected" | "priced") =>
        measured.find((record) =>
          record.test.n === batchMeasurementName("workspace-unit", false, kind)
        );
      expect(named("projected")?.durationMs).toBe(16_000);
      expect(named("projected")?.outcome).toBe("pass");
      expect(named("spent")?.outcome).toBe("pass");
      // Its one unit, run once, holds the identity's own second.
      expect(named("priced")?.durationMs).toBe(1_000);
    });

    it("records its work, its projection and its bound", async () => {
      const { measured } = await run(recording(""), { manifest: charging() });
      // The lane holds one batch and opens nothing with a cost, so its
      // projection is the batch's charge.
      expect(figure(measured, "projected")?.durationMs).toBe(16_000);
      expect(figure(measured, "bound")?.durationMs).toBe(
        (TEST_DIALS.LANE_BOUND_SECONDS -
          TEST_DIALS.LANE_PROLOGUE_SECONDS) * 1000,
      );
      const spent = figure(measured, "spent");
      expect(spent?.outcome).toBe("pass");
      expect(spent!.durationMs).toBeGreaterThan(0);
    });

    it("records a lane of the full run against the full run's bound", async () => {
      const { measured } = await run(recording(""), {
        full: true,
        manifest: charging(),
      });
      expect(figure(measured, "bound")?.durationMs).toBe(
        (TEST_DIALS.FULL_LANE_BOUND_SECONDS -
          TEST_DIALS.LANE_PROLOGUE_SECONDS) * 1000,
      );
    });

    it("records a lane whose batch failed as having failed", async () => {
      // A batch that failed stopped at its first failure, so the lane's
      // time reads short, and a reader of the figures passes over it.
      const { ok, measured } = await run(recording("", "fail"), {
        manifest: charging(),
      });
      expect(ok).toBe(false);
      expect(figure(measured, "spent")?.outcome).toBe("fail");
    });
  });

  it("gives each batch the environment its own suite asked for", async () => {
    // `oven` exports the root it was opened in, and `deno` exports
    // nothing. A lane opens the union of what its batches asked for, so
    // both suites here run in a lane that opened `oven`, and only the one
    // that asked for it may see what it exports.
    const dir = await Deno.makeTempDir({ prefix: "lane-env-" });
    const reporting = (id: string, needs: readonly string[]) =>
      suite({
        id,
        needs: [...needs, TEST_PLATFORM.id],
        units: [`runtime/bakery/${id}.test.ts`],
        command: (_units, context) =>
          Promise.resolve([{
            command: [
              Deno.execPath(),
              "eval",
              `Deno.writeTextFileSync(${
                JSON.stringify(`${dir}/${id}`)
              }, Deno.env.get("OVEN_ROOT") ?? "");`,
            ],
            cwd: context.root,
          }]),
      });
    const restore = outsideJob();
    const log = console.log;
    console.log = () => {};
    try {
      await runLane(
        {
          lane: 1,
          of: 1,
          full: false,
          dryRun: false,
          laneCount: false,
          root: REPOSITORY,
          at: "2026-09-01T00:00:00Z",
          coverageDir: `${dir}/coverage`,
        },
        {
          repository: {
            ...BAKERY,
            capabilities: new Map([...BAKERY.capabilities, ["oven", {
              id: "oven",
              description: "a capability exporting the root it opened in",
              open: (context) =>
                Promise.resolve({
                  env: { OVEN_ROOT: context.root },
                  close: () => Promise.resolve(),
                }),
            }]]),
            topology: () =>
              Promise.resolve([
                reporting("asked", ["deno", "oven"]),
                reporting("did-not", ["deno"]),
              ]),
          },
          manifest: () =>
            Promise.resolve({
              manifest: manifestOf([
                {
                  test: { k: "unit", s: "bakery", n: "asked > runs" },
                  suite: "asked",
                  unit: "runtime/bakery/asked.test.ts",
                },
                {
                  test: { k: "unit", s: "bakery", n: "did-not > runs" },
                  suite: "did-not",
                  unit: "runtime/bakery/did-not.test.ts",
                },
              ]),
              objectName: "manifest-fixture.json.gz",
            }),
          // What this case reads is the environment each batch ran in,
          // so the lane records nothing about itself.
          spool: () => undefined,
        },
      );
      expect(await Deno.readTextFile(`${dir}/asked`)).toBe(REPOSITORY);
      expect(await Deno.readTextFile(`${dir}/did-not`)).toBe("");
    } finally {
      console.log = log;
      restore();
      await Deno.remove(dir, { recursive: true }).catch(() => {});
    }
  });

  it("names to each batch's commands the root of the working tree it tests", async () => {
    // The test module names each test file relative to this root, which is
    // the lane's and not that of the checkout the module was loaded from.
    const dir = await Deno.makeTempDir({ prefix: "lane-root-" });
    const root = `${dir}/tree`;
    const restore = outsideJob();
    const log = console.log;
    console.log = () => {};
    try {
      await runLane(
        {
          lane: 1,
          of: 1,
          full: false,
          dryRun: false,
          laneCount: false,
          root,
          at: "2026-09-01T00:00:00Z",
        },
        {
          repository: {
            ...BAKERY,
            aliases: noAliasesFrom(root),
            topology: () =>
              Promise.resolve([suite({
                id: "asked",
                units: ["runtime/bakery/asked.test.ts"],
                command: () =>
                  Promise.resolve([{
                    command: [
                      Deno.execPath(),
                      "eval",
                      `Deno.writeTextFileSync(${
                        JSON.stringify(`${dir}/seen`)
                      }, Deno.env.get("CF_TEST_ROOT") ?? "");`,
                    ],
                    cwd: dir,
                  }]),
              })]),
          },
          manifest: () =>
            Promise.resolve({
              manifest: manifestOf([{
                test: { k: "unit", s: "bakery", n: "asked > runs" },
                suite: "asked",
                unit: "runtime/bakery/asked.test.ts",
              }]),
              objectName: "manifest-fixture.json.gz",
            }),
          spool: () => undefined,
        },
      );
      expect(await Deno.readTextFile(`${dir}/seen`)).toBe(root);
      expect(root).not.toBe(REPOSITORY);
    } finally {
      console.log = log;
      restore();
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("fails on the way out when running a batch throws", async () => {
    // A lane whose loop threw has failed, whatever the batches before it
    // said, and it is the one that most needs what its capabilities
    // wrote: the teardown reads their logs out of the work directory
    // before removing it, and a lane still holding `ok` true would have
    // removed them unread.
    const restore = outsideJob();
    const log = console.log;
    console.log = () => {};
    let thrown: unknown;
    try {
      await runLane(
        {
          lane: 1,
          of: 1,
          full: false,
          dryRun: false,
          laneCount: false,
          root: REPOSITORY,
          at: "2026-09-01T00:00:00Z",
        },
        {
          repository: {
            ...BAKERY,
            topology: () =>
              Promise.resolve([
                suite({
                  id: "workspace-unit",
                  units: [UNIT],
                  locate: () => ({ level: "unit" as const, unit: UNIT }),
                  command: () =>
                    Promise.reject(new Error("the command could not be built")),
                }),
              ]),
          },
          manifest: selecting(),
          spool: () => undefined,
        },
      );
    } catch (error) {
      thrown = error;
    } finally {
      console.log = log;
      restore();
    }
    expect(thrown).toBeInstanceOf(Error);
    expect((thrown as Error).message).toContain(
      "the command could not be built",
    );
  });

  it("fails when a batch failed, having run it", async () => {
    // A lane reports what it measured: the batch ran and went red, so
    // the lane is red, and nothing about that is a crash or a timeout.
    const { ok, measured } = await run(recording("Deno.exit(1);"));
    expect(ok).toBe(false);
    expect(batchOutcome(measured)).toBe("fail");
  });

  it("stays green for a failure too flaky to judge a change by", async () => {
    // The default branch runs a test a pull request holds back, because
    // what this run learns about it is the whole of what says whether
    // the exclusion should reverse. Going red for it would redden the
    // branch for something no change caused.
    const { ok, measured } = await run(
      recording("Deno.exit(1);", "fail"),
      { full: true, manifest: withholding() },
    );
    expect(ok).toBe(true);
    // And the batch still recorded what it saw.
    expect(batchOutcome(measured)).toBe("fail");
    // And that it excused the failure, which is what a report of the run
    // reads to say the run was not failed by it.
    expect(excusedIn(measured)).toEqual([glaze]);
  });

  it("keeps its work directory for a failure too flaky to judge a change by", async () => {
    // The servers' logs are the only account of why such a test failed,
    // and the run does not fail, so the lane keeps them and tells the job's
    // upload step through its `kept` output. A lane whose withheld test
    // passed keeps nothing and says nothing.

    const temp = await Deno.makeTempDir({ prefix: "lane-tmp-" });
    const outputs = `${temp}/github-output`;
    const said = () => Deno.readTextFile(outputs).catch(() => "");
    try {
      const passing = await run(recording(""), {
        full: true,
        manifest: withholding(),
        runnerTemp: temp,
        githubOutput: outputs,
      });
      expect(passing.ok).toBe(true);
      expect(await laneDirectoriesIn(temp)).toEqual([]);
      expect(await said()).toBe("");
      const failing = await run(recording("Deno.exit(1);", "fail"), {
        full: true,
        manifest: withholding(),
        runnerTemp: temp,
        githubOutput: outputs,
      });
      expect(failing.ok).toBe(true);
      expect(excusedIn(failing.measured)).toEqual([glaze]);
      expect(await laneDirectoriesIn(temp)).toHaveLength(1);
      expect(await said()).toBe("kept=true\n");
    } finally {
      await Deno.remove(temp, { recursive: true });
    }
  });

  it("fails for that same failure on a pull request", async () => {
    // A pull request has no excused set at all: a test this flaky is
    // held back rather than run, so a failure reaching a lane here is
    // one nothing excuses.
    const { ok, measured } = await run(
      recording("Deno.exit(1);", "fail"),
      { manifest: manifestOf([{ unit: UNIT }]) },
    );
    expect(ok).toBe(false);
    expect(excusedIn(measured)).toEqual([]);
  });

  it("fails when one execution of a repeated unit died having run nothing", async () => {
    // An excusal is a statement about one invocation. A repeat that
    // recorded the flaky failure sits in the same list of records as a
    // repeat that died before recording anything, and a reader taking
    // the batch's records as one list cannot tell that from a batch
    // where every execution ran. Repeats are what a flaky identity is
    // given, so this is the shape rather than an exotic one.
    const counter = await Deno.makeTempFile({ prefix: "lane-execution-" });
    const manifest = withholding();
    manifest.entries[0]!.repeats = 2;
    try {
      const { ok } = await run([
        Deno.execPath(),
        "eval",
        `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
         const at = ${JSON.stringify(counter)};
         const before = Number(Deno.readTextFileSync(at) || "0");
         Deno.writeTextFileSync(at, String(before + 1));
         if (before === 0) {
           Deno.mkdirSync(dir, { recursive: true });
           Deno.writeTextFileSync(
             \`\${dir}/fragment-\${crypto.randomUUID()}.ndjson\`,
             JSON.stringify({
               line: "record",
               test: { k: "unit", s: "bakery", n: "glaze > sets" },
               outcome: "fail",
               durationMs: 1,
             }) + "\\n",
           );
         }
         Deno.exit(1);`,
      ], { full: true, manifest });
      expect(ok).toBe(false);
      // Both executions ran, so this is not the batch being cut short,
      // and then every rerun of the failure the first one recorded.
      expect(Deno.readTextFileSync(counter)).toBe(
        String(2 + TEST_DIALS.RERUN_EXECUTIONS),
      );
    } finally {
      await Deno.remove(counter);
    }
  });

  it("fails when a later execution ran nothing and said so with a zero", async () => {
    // The exit status cannot answer this one: the second execution
    // reports success having run none of its unit, and the first
    // execution's record of that unit sits in the same list. Only a
    // reader that keeps the executions apart sees that one of them ran
    // nothing, and a repeated unit is exactly what a flaky identity is
    // given.
    const counter = await Deno.makeTempFile({ prefix: "lane-quiet-" });
    const manifest = withholding();
    manifest.entries[0]!.repeats = 2;
    try {
      const { ok } = await run([
        Deno.execPath(),
        "eval",
        `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
         const at = ${JSON.stringify(counter)};
         const before = Number(Deno.readTextFileSync(at) || "0");
         Deno.writeTextFileSync(at, String(before + 1));
         if (before === 0) {
           Deno.mkdirSync(dir, { recursive: true });
           Deno.writeTextFileSync(
             \`\${dir}/fragment-\${crypto.randomUUID()}.ndjson\`,
             JSON.stringify({
               line: "record",
               test: { k: "unit", s: "bakery", n: "glaze > sets" },
               outcome: "pass",
               durationMs: 1,
             }) + "\\n",
           );
         }`,
      ], { full: true, manifest });
      expect(ok).toBe(false);
      expect(Deno.readTextFileSync(counter)).toBe("2");
    } finally {
      await Deno.remove(counter);
    }
  });

  it("fails when a later execution stopped part way through its unit", async () => {
    // The second execution records the flaky failure and stops before
    // its unit's other test. The first execution recorded that test, so
    // the batch's records taken as one list account for everything,
    // while the second execution did not run what it was asked to.
    const counter = await Deno.makeTempFile({ prefix: "lane-stopped-" });
    const manifest = withholding();
    manifest.entries.push({
      ...manifest.entries[0]!,
      test: { k: "unit", s: "bakery", n: "glaze > cools" },
    });
    manifest.withheld.push({
      test: manifest.entries[1]!.test,
      suite: "workspace-unit",
      reason: "flaky",
    });
    for (const entry of manifest.entries) entry.repeats = 2;
    try {
      const { ok, measured } = await run([
        Deno.execPath(),
        "eval",
        `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
         const at = ${JSON.stringify(counter)};
         const before = Number(Deno.readTextFileSync(at) || "0");
         Deno.writeTextFileSync(at, String(before + 1));
         const write = (n, outcome) => {
           Deno.mkdirSync(dir, { recursive: true });
           Deno.writeTextFileSync(
             \`\${dir}/fragment-\${crypto.randomUUID()}.ndjson\`,
             JSON.stringify({
               line: "record",
               test: { k: "unit", s: "bakery", n },
               outcome,
               durationMs: 1,
             }) + "\\n",
           );
         };
         write("glaze > sets", "fail");
         if (before === 0) write("glaze > cools", "pass");
         Deno.exit(1);`,
      ], { full: true, manifest });
      expect(ok).toBe(false);
      expect(excusedIn(measured)).toEqual([]);
      // Both executions ran, and then every rerun of the failure.
      expect(Deno.readTextFileSync(counter)).toBe(
        String(2 + TEST_DIALS.RERUN_EXECUTIONS),
      );
    } finally {
      await Deno.remove(counter);
    }
  });

  it("fails for an excused failure beside an identity nothing accounts for", async () => {
    // An invocation that recorded a withheld failure and then stopped
    // has run almost nothing while satisfying any weaker test, so the
    // excusal is withdrawn.
    const manifest = withholding();
    manifest.entries.push({
      ...manifest.entries[0]!,
      test: { k: "unit", s: "bakery", n: "glaze > cools" },
      flakeRate: 0,
    });
    const { ok, measured } = await run(
      recording("Deno.exit(1);", "fail"),
      { full: true, manifest },
    );
    expect(ok).toBe(false);
    // So nothing says the run did not fail for it.
    expect(excusedIn(measured)).toEqual([]);
  });

  describe("an excused failure beside an identity its unit's registrations speak to", () => {
    /**
     * The manifest that withholds the one identity as flaky, and asks for
     * another in the same unit that nothing records.
     */
    function askingForCools(): Manifest {
      const manifest = withholding();
      manifest.entries.push({
        ...manifest.entries[0]!,
        test: { k: "unit", s: "bakery", n: "glaze > cools" },
        flakeRate: 0,
      });
      return manifest;
    }

    /**
     * Writes the names a test process of the unit registers once its
     * module has loaded, `names`, and then exits as a failing run does.
     */
    function registering(names: readonly string[]): string {
      const line: RegisteredLine = {
        line: "registered",
        file: UNIT,
        names: names.map((name) => name.split(" > ")),
      };
      return `Deno.writeTextFileSync(
         \`\${dir}/${RESULTS_PREFIX}\${crypto.randomUUID()}${RESULTS_SUFFIX}\`,
         ${JSON.stringify(JSON.stringify(line) + "\n")},
       );
       Deno.exit(1);`;
    }

    it("stays green where the unit registered no test by that name", async () => {
      // The manifest carries a test the tree does not hold, renamed since
      // or only ever run on a branch, and no run of this tree records it.
      const { ok, measured } = await run(
        recording(registering(["glaze", "glaze > sets"]), "fail"),
        { full: true, manifest: askingForCools() },
      );
      expect(ok).toBe(true);
      expect(excusedIn(measured)).toEqual([glaze]);
    });

    it("fails where the unit registered that test and nothing recorded it", async () => {
      // The tree holds the test, so the invocation that recorded the
      // withheld failure stopped before it.
      const { ok, measured } = await run(
        recording(
          registering(["glaze", "glaze > sets", "glaze > cools"]),
          "fail",
        ),
        { full: true, manifest: askingForCools() },
      );
      expect(ok).toBe(false);
      expect(excusedIn(measured)).toEqual([]);
    });
  });

  it("fails when a unit it was asked to run recorded nothing", async () => {
    // A unit runs its tests or it does not. Nothing recorded is a runner
    // that ran none of it, and an exit status of zero says otherwise.
    const { ok } = await run([Deno.execPath(), "eval", "0"]);
    expect(ok).toBe(false);
  });

  describe("running again what failed every time", () => {
    /**
     * A command that records the one identity failing the first `fails`
     * times it runs and passing after that, exiting as its record says,
     * and counts its runs in `counter`.
     */
    function failingFirst(counter: string, fails: number): string[] {
      return [
        Deno.execPath(),
        "eval",
        `const at = ${JSON.stringify(counter)};
         const before = Number(Deno.readTextFileSync(at) || "0");
         Deno.writeTextFileSync(at, String(before + 1));
         const outcome = before < ${fails} ? "fail" : "pass";
         const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
         Deno.mkdirSync(dir, { recursive: true });
         Deno.writeTextFileSync(
           \`\${dir}/fragment-\${crypto.randomUUID()}.ndjson\`,
           JSON.stringify({
             line: "record",
             test: { k: "unit", s: "bakery", n: "glaze > sets" },
             outcome,
             durationMs: 1,
           }) + "\\n",
         );
         if (outcome === "fail") Deno.exit(1);`,
      ];
    }

    /**
     * Runs a lane over `failingFirst`, and returns its verdict, how many
     * times the command ran, and the outcomes the lane recorded for the
     * one identity, sorted.
     */
    async function lane(
      fails: number,
      over: { full?: boolean; manifest?: Manifest } = {},
    ): Promise<{
      ok: boolean;
      runs: number;
      outcomes: string[];
      measured: TestRecord[];
    }> {
      const counter = await Deno.makeTempFile({ prefix: "lane-rerun-" });
      try {
        const { ok, measured } = await run(
          failingFirst(counter, fails),
          { full: true, ...over },
        );
        return {
          ok,
          runs: Number(await Deno.readTextFile(counter)),
          outcomes: measured
            .filter((record) => testIdentityKey(record.test) === glaze)
            .map((record) => record.outcome).sort(),
          measured,
        };
      } finally {
        await Deno.remove(counter);
      }
    }

    /** The seconds the lane recorded spending on reruns, if it did. */
    function rerunFigure(measured: readonly TestRecord[]): number | undefined {
      return measured.find((record) => record.test.n === RERUN_MEASUREMENT_NAME)
        ?.durationMs;
    }

    it("runs a failure again until it passes, and ships every outcome", async () => {
      // The pass beside the failure at one commit is what the publisher
      // reads as the test disagreeing with itself, which a test run once
      // per commit can never do.
      const { runs, outcomes, measured } = await lane(1);
      expect(runs).toBe(2);
      expect(outcomes).toEqual(["fail", "pass"]);
      expect(rerunFigure(measured)).toBeGreaterThan(0);
    });

    it("fails the lane for a failure that passed when run again", async () => {
      // What the lane fails for is settled from its batches, so a rerun
      // that passes gathers evidence without turning the run green.
      const { ok } = await lane(1);
      expect(ok).toBe(false);
    });

    it("runs a failure that never passes as many times as it may", async () => {
      const { ok, runs, outcomes } = await lane(Infinity);
      expect(ok).toBe(false);
      expect(runs).toBe(1 + TEST_DIALS.RERUN_EXECUTIONS);
      expect(outcomes).toEqual(
        new Array(1 + TEST_DIALS.RERUN_EXECUTIONS).fill("fail"),
      );
    });

    it("keeps an excused failure excused whatever its reruns record", async () => {
      const { ok, runs, measured } = await lane(Infinity, {
        manifest: withholding(),
      });
      expect(ok).toBe(true);
      expect(runs).toBe(1 + TEST_DIALS.RERUN_EXECUTIONS);
      expect(excusedIn(measured)).toEqual([glaze]);
    });

    it("runs nothing again for a test that already passed beside its failure", async () => {
      // A repeated unit that passed and failed has disagreed with itself
      // at this commit already.
      const manifest = withholding();
      manifest.entries[0]!.repeats = 2;
      const { runs, outcomes } = await lane(1, { manifest });
      expect(runs).toBe(2);
      expect(outcomes).toEqual(["fail", "pass"]);
    });

    it("runs nothing again in a lane outside the full run", async () => {
      const { runs, outcomes, measured } = await lane(1, { full: false });
      expect(runs).toBe(1);
      expect(outcomes).toEqual(["fail"]);
      expect(rerunFigure(measured)).toBeUndefined();
    });

    it("runs nothing again whose charge is past the budget", async () => {
      const { runs, outcomes } = await lane(1, {
        manifest: manifestOf([{
          unit: UNIT,
          cost: TEST_DIALS.RERUN_BUDGET_SECONDS + 1,
        }]),
      });
      expect(runs).toBe(1);
      expect(outcomes).toEqual(["fail"]);
    });

    it("gives every failing unit a rerun where the budget holds each but not both", async () => {
      // Each unit fits the budget on its own and the two do not fit
      // together, so a round that ran the first has to leave the second
      // for a later round rather than dropping it.
      const SECOND = "runtime/bakery/test/cools.test.ts";
      const names: Record<string, string> = {
        [UNIT]: "glaze > sets",
        [SECOND]: "glaze > cools",
      };
      const spool = await Deno.makeTempDir({ prefix: "lane-two-units-" });
      const restore = outsideJob();
      const log = console.log;
      console.log = () => {};
      try {
        const two = suite({
          id: "workspace-unit",
          units: [UNIT, SECOND],
          locate: (record) => {
            const unit = Object.keys(names).find((unit) =>
              names[unit] === record.test.n
            );
            return unit === undefined
              ? undefined
              : { level: "unit" as const, unit };
          },
          command: (units, context) =>
            Promise.resolve([{
              command: [
                Deno.execPath(),
                "eval",
                `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
                 Deno.mkdirSync(dir, { recursive: true });
                 for (const n of ${
                  JSON.stringify(units.map(({ unit }) => names[unit]))
                }) {
                   Deno.writeTextFileSync(
                     \`\${dir}/fragment-\${crypto.randomUUID()}.ndjson\`,
                     JSON.stringify({
                       line: "record",
                       test: { k: "unit", s: "bakery", n },
                       outcome: "fail",
                       durationMs: 1,
                     }) + "\\n",
                   );
                 }
                 Deno.exit(1);`,
              ],
              cwd: context.root,
            }]),
        });
        const cost = TEST_DIALS.RERUN_BUDGET_SECONDS * 0.6;
        await runLane(
          {
            lane: 1,
            of: 1,
            full: true,
            dryRun: false,
            laneCount: false,
            root: REPOSITORY,
            at: "2026-09-01T00:00:00Z",
            coverageDir: `${spool}/coverage`,
          },
          {
            repository: {
              ...BAKERY,
              topology: () => Promise.resolve([two]),
            },
            manifest: selecting(manifestOf([
              { unit: UNIT, cost },
              {
                unit: SECOND,
                cost,
                test: { k: "unit", s: "bakery", n: "glaze > cools" },
              },
            ])),
            spool: () => spool,
          },
        );
        const written = (await Promise.all(
          (await Array.fromAsync(Deno.readDir(spool)))
            .filter((entry) => entry.isFile)
            .map((entry) => Deno.readTextFile(`${spool}/${entry.name}`)),
        )).join("").split("\n").filter((line) => line.length > 0)
          .map((line) => JSON.parse(line) as TestRecord);
        const runsOf = (n: string) =>
          written.filter((record) => record.test.n === n).length;
        expect(runsOf("glaze > sets")).toBe(1 + TEST_DIALS.RERUN_EXECUTIONS);
        expect(runsOf("glaze > cools")).toBe(
          1 + TEST_DIALS.RERUN_EXECUTIONS,
        );
      } finally {
        console.log = log;
        restore();
        await Deno.remove(spool, { recursive: true });
      }
    });

    it("runs nothing again once the lane is told to stop", async () => {
      const manifest = manifestOf([{ unit: UNIT }]);
      const workDir = await Deno.makeTempDir({ prefix: "lane-stopped-rerun-" });
      const ran = `${workDir}/ran`;
      const marking = suite({
        id: "workspace-unit",
        units: [UNIT],
        locate: () => ({ level: "unit" as const, unit: UNIT }),
        command: (_units, context) =>
          Promise.resolve([{
            command: [
              Deno.execPath(),
              "eval",
              `Deno.writeTextFileSync(${JSON.stringify(ran)}, "")`,
            ],
            cwd: context.root,
          }]),
      });
      const stop = new LaneStop();
      stop.receive("SIGINT");
      try {
        const reruns = await rerunFailures(
          [{
            batch: {
              suite: marking,
              units: [{ unit: UNIT, skip: [] }],
              runs: new Map([[UNIT, 1]]),
              projected: 1,
            },
            env: {},
            failing: new Map([[UNIT, new Set([glaze])]]),
          }],
          manifest,
          [{ entry: manifest.entries[0]!, reason: "full", repeats: 1 }],
          {
            lane: 1,
            of: 1,
            full: true,
            dryRun: false,
            laneCount: false,
            root: REPOSITORY,
          },
          workDir,
          undefined,
          TEST_DIALS,
          stop,
        );
        expect(reruns.unrun).toEqual([glaze]);
        expect(await exists(ran)).toBe(false);
      } finally {
        await Deno.remove(workDir, { recursive: true });
      }
    });

    it("tells a rerun that recorded nothing from one that failed", async () => {
      // A rerun that crashed before recording anything says nothing about
      // the test, so it is not reported as the test failing again.
      const manifest = manifestOf([{ unit: UNIT }]);
      const quiet = suite({
        id: "workspace-unit",
        units: [UNIT],
        locate: () => ({ level: "unit" as const, unit: UNIT }),
        command: (_units, context) =>
          Promise.resolve([{
            command: [Deno.execPath(), "eval", "Deno.exit(1);"],
            cwd: context.root,
          }]),
      });
      const workDir = await Deno.makeTempDir({ prefix: "lane-quiet-rerun-" });
      const log = console.log;
      console.log = () => {};
      try {
        const reruns = await rerunFailures(
          [{
            batch: {
              suite: quiet,
              units: [{ unit: UNIT, skip: [] }],
              runs: new Map([[UNIT, 1]]),
              projected: 1,
            },
            env: {},
            failing: new Map([[UNIT, new Set([glaze])]]),
          }],
          manifest,
          [{ entry: manifest.entries[0]!, reason: "full", repeats: 1 }],
          {
            lane: 1,
            of: 1,
            full: true,
            dryRun: false,
            laneCount: false,
            root: REPOSITORY,
          },
          workDir,
          undefined,
          TEST_DIALS,
        );
        expect(reruns.unrecorded).toEqual([glaze]);
        expect(reruns.failed).toEqual([]);
        expect(reruns.passed).toEqual([]);
        expect(reruns.unrun).toEqual([]);
      } finally {
        console.log = log;
        await Deno.remove(workDir, { recursive: true });
      }
    });

    it("runs a unit its suite runs whole again, as its batch ran it", async () => {
      // The suite hands over no skip list for such a unit, so the rerun
      // runs every test in it, as its batch did.
      const asked: UnitRequest[][] = [];
      const counter = await Deno.makeTempFile({ prefix: "lane-whole-" });
      const restore = outsideJob();
      const log = console.log;
      console.log = () => {};
      try {
        const whole = suite({
          id: "workspace-unit",
          units: [UNIT],
          whole: [UNIT],
          locate: () => ({ level: "unit" as const, unit: UNIT }),
          command: (units, context) => {
            asked.push(units.map((unit) => ({ ...unit })));
            return Promise.resolve([{
              command: failingFirst(counter, 1),
              cwd: context.root,
            }]);
          },
        });
        const manifest = manifestOf([
          { unit: UNIT },
          { unit: UNIT, test: { k: "unit", s: "bakery", n: "glaze > cools" } },
        ]);
        await runLane(
          {
            lane: 1,
            of: 1,
            full: true,
            dryRun: false,
            laneCount: false,
            root: REPOSITORY,
            at: "2026-09-01T00:00:00Z",
            coverageDir: `${counter}-coverage`,
          },
          {
            repository: {
              ...BAKERY,
              topology: () => Promise.resolve([whole]),
            },
            manifest: selecting(manifest),
            spool: () => undefined,
          },
        );
        expect(asked.length).toBe(2);
        expect(asked[1]).toEqual(asked[0]);
        expect(asked[1]![0]!.skip).toEqual([]);
      } finally {
        console.log = log;
        restore();
        await Deno.remove(counter);
        await Deno.remove(`${counter}-coverage`, { recursive: true })
          .catch(() => {});
      }
    });

    it("names the records off the suite's surfaces that its batches and its reruns kept", async () => {
      // Each pass fails the one identity, so its unit runs again, and
      // records a `pastry` identity the suite does not declare, named for
      // whether the pass is a rerun.
      const { printed } = await run([
        Deno.execPath(),
        "eval",
        `const dir = Deno.env.get("CF_TEST_RECORDS_DIR");
         Deno.mkdirSync(dir, { recursive: true });
         const write = (test, outcome) => Deno.writeTextFileSync(
           \`\${dir}/fragment-\${crypto.randomUUID()}.ndjson\`,
           JSON.stringify({ line: "record", test, outcome, durationMs: 1 }) +
             "\\n",
         );
         write({ k: "unit", s: "bakery", n: "glaze > sets" }, "fail");
         write({
           k: "unit",
           s: "pastry",
           n: dir.includes("/rerun-") ? "flakes again" : "flakes",
         }, "pass");
         Deno.exit(1);`,
      ], { full: true });
      const said = printed.join("\n");
      expect(said).toContain(
        "These records name a surface the suite that ran them does not " +
          "declare",
      );
      expect(said).toContain('- ["unit","pastry","flakes"]');
      expect(said).toContain('- ["unit","pastry","flakes again"]');
    });
  });
});

describe("what a lane measures", () => {
  const options = {
    lane: 1,
    of: 5,
    full: false,
    dryRun: false,
    laneCount: false,
    root: "/repo",
  };

  /** What a plan choosing the gate over `member`'s set measures. */
  const gated = (member: string): CoverageGateSelection => {
    const ref = {
      suite: "workspace-unit",
      set: {
        member,
        reachedBy: [`${member}/`],
        units: [`${member}/one.test.ts`],
      },
    };
    return { sets: [ref], reached: [ref] };
  };

  it("measures the members of the sets whose gates the plan chose", () => {
    const coverage = batchCoverage(
      options,
      "workspace-unit",
      gated("runtime/bakery"),
    );
    expect(coverage?.coverageDir)
      .toBe(`/repo/coverage${COVERAGE_PROFILE_SUFFIX}/workspace-unit`);
    expect([...coverage!.measuredMembers!]).toEqual(["runtime/bakery"]);
  });

  it("measures nothing in a suite whose gates the plan did not choose", () => {
    expect(batchCoverage(options, "runner-unit", gated("runtime/bakery")))
      .toBeUndefined();
  });

  it("measures every member of every suite in a full run", () => {
    const coverage = batchCoverage(
      { ...options, full: true },
      "runner-unit",
      gated("runtime/bakery"),
    );
    expect(coverage?.measuredMembers).toBeUndefined();
    expect(coverage?.coverageDir)
      .toBe(`/repo/coverage${COVERAGE_PROFILE_SUFFIX}/runner-unit`);
  });

  it("puts coverage where the command line said", () => {
    const coverage = batchCoverage(
      { ...options, full: true, coverageDir: "elsewhere" },
      "runner-unit",
      gated("runtime/bakery"),
    );
    expect(coverage?.coverageDir)
      .toBe(`/repo/elsewhere${COVERAGE_PROFILE_SUFFIX}/runner-unit`);
  });

  describe("what it charges a suite it measures", () => {
    const WITHOUT = { overhead: 5, correction: 1, unitOverhead: 0 };
    const WITH = { overhead: 20, correction: 2, unitOverhead: 0 };
    const units = [
      suite({
        id: "workspace-unit",
        units: ["runtime/bakery/one.test.ts"],
        measured: [{
          member: "runtime/bakery",
          reachedBy: ["runtime/bakery/"],
          units: ["runtime/bakery/one.test.ts"],
        }],
      }),
      suite({ id: "runner-unit", units: ["runtime/oven/one.test.ts"] }),
    ];
    const suites = [
      ...units,
      coverageGateSuite(units, [{
        name: "runtime/bakery",
        scope: "bakery",
        sources: ["runtime/bakery"],
      }]),
    ];
    const gate = {
      k: "gate",
      s: "bakery",
      n: "coverage-gate workspace-unit/runtime/bakery",
    };
    const manifest = manifestOf([
      {
        test: gate,
        suite: "coverage-gate",
        unit: "workspace-unit/runtime/bakery",
        cost: 0,
        score: 0.9,
      },
      {
        test: { k: "unit", s: "bakery", n: "one" },
        unit: "runtime/bakery/one.test.ts",
        cost: 10,
      },
      {
        test: { k: "unit", s: "oven", n: "one" },
        suite: "runner-unit",
        unit: "runtime/oven/one.test.ts",
        cost: 10,
      },
    ]);
    manifest.calibration.suites = {
      "workspace-unit": WITHOUT,
      "runner-unit": WITHOUT,
    };
    manifest.calibration.suitesWithCoverage = {
      "workspace-unit": WITH,
      "runner-unit": WITH,
    };
    const deps = {
      repository: { ...BAKERY, aliases: noAliasesFrom(options.root) },
      manifest: () => Promise.resolve({ manifest }),
    };
    const planning = {
      ...options,
      of: 1,
      dryRun: true,
      at: "2026-09-01T00:00:00.000Z",
    };

    it("charges every suite of a full run what it costs with coverage on", async () => {
      const { seen, laid } = await lanePlan(
        { ...planning, full: true },
        suites,
        deps,
        TEST_DIALS,
      );
      expect(seen.manifest.calibration.suites["workspace-unit"]).toEqual(WITH);
      expect(seen.manifest.calibration.suites["runner-unit"]).toEqual(WITH);
      // Each suite's overhead and twice its one test's ten seconds.
      expect(laid.lanes[0]!.projectedSeconds).toBe(80);
    });

    /**
     * A repository whose second commit touches `runtime/bakery`, and the
     * plan a pull request of it packs from `manifest`.
     */
    async function reaching(manifest: Manifest) {
      const repo = await Deno.makeTempDir({ prefix: "lane-charged-" });
      const git = (...args: string[]) =>
        new Deno.Command("git", {
          args,
          cwd: repo,
          env: {
            ...Deno.env.toObject(),
            GIT_AUTHOR_NAME: "A",
            GIT_AUTHOR_EMAIL: "a@example.com",
            GIT_COMMITTER_NAME: "A",
            GIT_COMMITTER_EMAIL: "a@example.com",
          },
          stdout: "null",
          stderr: "null",
        }).output();
      try {
        await git("init", "-q");
        await Deno.writeTextFile(`${repo}/kept.ts`, "a");
        await git("add", ".");
        await git("-c", "commit.gpgsign=false", "commit", "-q", "-m", "one");
        await git("branch", "base");
        await Deno.mkdir(`${repo}/runtime/bakery`, { recursive: true });
        await Deno.writeTextFile(`${repo}/runtime/bakery/glaze.ts`, "b");
        await git("add", ".");
        await git("-c", "commit.gpgsign=false", "commit", "-q", "-m", "two");
        return await lanePlan(
          { ...planning, root: repo, base: "base" },
          suites,
          {
            repository: { ...BAKERY, aliases: noAliasesFrom(repo) },
            manifest: () => Promise.resolve({ manifest }),
          },
          TEST_DIALS,
        );
      } finally {
        await Deno.remove(repo, { recursive: true });
      }
    }

    it("charges a suite whose gate the plan chose with coverage on, and the rest without", async () => {
      const { seen, laid, coverage } = await reaching(manifest);
      expect(laid.gates.map((chosen) => chosen.entry.test)).toEqual([gate]);
      expect(coverage.sets.map((ref) => ref.set.member))
        .toEqual(["runtime/bakery"]);
      expect(seen.manifest.calibration.suites["workspace-unit"])
        .toEqual(WITH);
      expect(seen.manifest.calibration.suites["runner-unit"])
        .toEqual(WITHOUT);
    });

    it("charges a suite whose gate the plan passed over what it costs without", async () => {
      // Packed with the suite priced as measured, the plan chooses none of
      // its gates, so it is packed again with the suite priced the way the
      // lanes will then run it.

      const { seen, laid, coverage } = await reaching({
        ...manifest,
        withheld: [{ test: gate, suite: "coverage-gate", reason: "flaky" }],
      });
      expect(laid.gates).toEqual([]);
      expect(coverage.sets).toEqual([]);
      expect(coverage.reached.map((ref) => ref.set.member))
        .toEqual(["runtime/bakery"]);
      expect(seen.manifest.calibration.suites["workspace-unit"])
        .toEqual(WITHOUT);
    });

    it("charges a pull request that measures nothing what it costs without", async () => {
      const { seen, laid } = await lanePlan(planning, suites, deps, TEST_DIALS);
      expect(seen.manifest.calibration.suites["workspace-unit"])
        .toEqual(WITHOUT);
      // Each suite's overhead and its one test's ten seconds.
      expect(laid.lanes[0]!.projectedSeconds).toBe(30);
    });
  });
});

describe("planOver()", () => {
  const suites = [
    suite({ id: "workspace-unit", units: ["runtime/bakery/glaze.test.ts"] }),
  ];

  /** A manifest holding its one identity back as too flaky. */
  function withholding(): Manifest {
    const manifest = manifestOf([{ flakeRate: 0.9 }]);
    manifest.withheld = [{
      test: manifest.entries[0]!.test,
      suite: "workspace-unit",
      reason: "flaky",
    }];
    return manifest;
  }

  const over = (full: boolean, lanes: number) =>
    planOver({
      dials: TEST_DIALS,
      excluded: new Map(),
      suites,
      manifest: withholding(),
      changed: new Set(),
      landed: new Set(),
      full,
      fullRun: "every-push",
      lanes,
    });

  it("runs of a platform run whole only nightly what the change makes mandatory, and no test or gate chosen by score", () => {
    // The gate's set is both units, and the change reaches it. The second
    // unit costs nothing, so it fits whatever there is to spend.
    const [glaze, proof] = [
      "runtime/bakery/glaze.test.ts",
      "runtime/bakery/proof.test.ts",
    ];
    const measured = suite({
      id: "workspace-unit",
      units: [glaze, proof],
      measured: [{
        member: "runtime/bakery",
        reachedBy: ["runtime/bakery/"],
        units: [glaze, proof],
      }],
    });
    const chosen = (
      fullRun: "every-push" | "nightly",
      changed: readonly string[],
      { full = false, published = true } = {},
    ) => {
      const { laid, coverage } = planOver({
        dials: TEST_DIALS,
        excluded: new Map(),
        suites: [
          measured,
          coverageGateSuite([measured], [{
            name: "runtime/bakery",
            scope: "bakery",
            sources: ["runtime/bakery"],
          }]),
        ],
        manifest: !published ? undefined : manifestOf([
          { test: { k: "unit", s: "bakery", n: "glaze" }, unit: glaze },
          {
            test: { k: "unit", s: "bakery", n: "proof" },
            unit: proof,
            cost: 0,
          },
        ]),
        changed: new Set(changed),
        landed: new Set(),
        full,
        fullRun,
      });
      return {
        units: laid.lanes.flatMap((lane) =>
          lane.selections.map((selection) => selection.entry.unit)
        ).sort(),
        gates: coverage.sets.length,
      };
    };
    const everything = { units: [glaze, proof], gates: 1 };
    expect(chosen("nightly", [glaze])).toEqual({ units: [glaze], gates: 0 });
    expect(chosen("nightly", ["runtime/bakery/oven.ts"])).toEqual({
      units: [],
      gates: 0,
    });
    expect(chosen("nightly", [], { full: true })).toEqual(everything);
    // Without a manifest every unit is mandatory, so the gate's whole set
    // runs, and its gate is still not chosen.
    const bare = { published: false };
    expect(chosen("nightly", [glaze], bare)).toEqual({
      units: [glaze, proof],
      gates: 0,
    });
    expect(chosen("every-push", [glaze], bare)).toEqual(everything);
    expect(chosen("every-push", [glaze])).toEqual(everything);
    expect(chosen("every-push", ["runtime/bakery/oven.ts"])).toEqual(
      everything,
    );
  });

  it("packs into as many lanes as it is given", () => {
    expect(over(false, 3).laid.lanes.length).toBe(3);
    expect(over(false, 1).laid.lanes.length).toBe(1);
  });

  it("forces in a unit nothing has measured only where the change brought it", () => {
    // Nothing has measured `proof.test.ts`, and the change's own edit to
    // `glaze.test.ts` takes the whole budget. A unit the change brought
    // runs whatever it costs. One that was on the default branch before
    // the change runs where there is room for it, and here there is none.

    const glaze = "runtime/bakery/glaze.test.ts";
    const proof = "runtime/bakery/proof.test.ts";
    const reasons = (landed: ReadonlySet<string>) =>
      planOver({
        dials: TEST_DIALS,
        excluded: new Map(),
        suites: [suite({ id: "workspace-unit", units: [glaze, proof] })],
        manifest: manifestOf([{ cost: 10_000 }]),
        changed: new Set([glaze]),
        landed,
        full: false,
        fullRun: "every-push",
        lanes: 1,
      }).laid.lanes.flatMap((lane) =>
        lane.selections
          .filter((selection) => selection.entry.unit === proof)
          .map((selection) => selection.reason)
      );
    expect(reasons(new Set())).toEqual(["unknown"]);
    expect(reasons(new Set([glaze, proof]))).toEqual([]);
  });

  it("holds a flaky test back from a pull request, which excuses nothing", () => {
    const { laid } = over(false, 5);
    expect(laid.withheld.map((held) => held.test.n)).toEqual(["glaze > sets"]);
    expect(laid.nonGating).toEqual([]);
  });

  it("runs a flaky test in the full run without failing for it", () => {
    const { laid } = over(true, 5);
    expect(laid.withheld).toEqual([]);
    expect(laid.nonGating.map((held) => held.test.n)).toEqual([
      "glaze > sets",
    ]);
  });
});

describe("converting what a lane collected", () => {
  /** A lane's coverage directory holding one profile per named set. */
  async function collected(sets: readonly string[]): Promise<string> {
    const root = await Deno.makeTempDir({ prefix: "lane-coverage-" });
    for (const set of sets) {
      const dir = `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/${set}`;
      await Deno.mkdir(dir, { recursive: true });
      // An empty profile directory converts to an empty report, which is
      // enough to prove the walk found it and named it.
      await Deno.writeTextFile(`${dir}/empty.json`, "");
    }
    return root;
  }

  it("writes one report per profile directory, named for the set", async () => {
    const root = await collected([
      "workspace-unit/runtime__bakery",
      "runner-unit/runtime__runner",
    ]);
    const converted = await convertCoverage(
      options(root),
      BAKERY.coverage.sources.tracks,
    );
    expect(converted.ok).toBe(true);
    expect(converted.reports).toEqual([
      "runner-unit/runtime__runner",
      "workspace-unit/runtime__bakery",
    ]);
    const at = `${root}/coverage/${COVERAGE_REPORT_DIR}/workspace-unit/` +
      `runtime__bakery/${COVERAGE_REPORT_FILE}`;
    expect((await Deno.stat(at)).isFile).toBe(true);
  });

  it("puts a runner's own report in the set's report, named relative to the checkout", async () => {
    // The jobs that read the reports run from the workspace, which is not
    // the directory the lane ran from, so a report naming a file by its
    // absolute path names a file they do not have.

    const root = await collected([]);
    const dir = `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/pytest/tool`;
    await Deno.mkdir(dir, { recursive: true });
    await Deno.mkdir(`${root}/tool`);
    await Deno.writeTextFile(`${root}/tool/a.py`, "a = 1\n");
    await Deno.writeTextFile(`${root}/tool/b.py`, "b = 1\n");
    await Deno.writeTextFile(
      `${dir}/one.lcov`,
      `SF:${root}/tool/a.py\nDA:1,1\nend_of_record\n`,
    );
    await Deno.writeTextFile(
      `${dir}/two.lcov`,
      "SF:tool/b.py\nDA:1,0\nend_of_record\n",
    );
    const converted = await convertCoverage(
      options(root),
      BAKERY.coverage.sources.tracks,
    );
    expect(converted)
      .toEqual({ ok: true, reports: ["pytest/tool"], refused: [] });
    expect(
      await Deno.readTextFile(
        `${root}/coverage/${COVERAGE_REPORT_DIR}/pytest/tool/` +
          COVERAGE_REPORT_FILE,
      ),
    ).toBe(
      "SF:tool/a.py\nDA:1,1\nend_of_record\n" +
        "SF:tool/b.py\nDA:1,0\nend_of_record\n",
    );
  });

  it("refuses a runner's report naming a file the checkout does not hold, and writes the rest", async () => {
    // A report naming such a file would charge or credit a file no reader
    // of the set's report can find. The sets after it are converted too.
    const root = await collected(["workspace-unit/runtime__bakery"]);
    const dir = `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/pytest/tool`;
    await Deno.mkdir(dir, { recursive: true });
    await Deno.writeTextFile(
      `${dir}/one.lcov`,
      "SF:/elsewhere/b.py\nDA:1,0\nend_of_record\n",
    );
    const converted = await convertCoverage(
      options(root),
      BAKERY.coverage.sources.tracks,
    );
    expect(converted.reports).toEqual([
      "pytest/tool",
      "workspace-unit/runtime__bakery",
    ]);
    expect(converted.refused).toEqual([
      expect.stringContaining("names /elsewhere/b.py, which is not a file"),
    ]);
    for (const name of converted.reports) {
      const at = `${root}/coverage/${COVERAGE_REPORT_DIR}/${name}/` +
        COVERAGE_REPORT_FILE;
      expect(await Deno.readTextFile(at)).toBe("");
    }
  });

  it("converts a directory no measured set names", async () => {
    // The repository-wide figure the full run publishes is the merge of
    // every report, so a directory the gate will not score is still
    // converted.
    const root = await collected(["cli-core/runtime__cli"]);
    const converted = await convertCoverage(
      options(root),
      BAKERY.coverage.sources.tracks,
    );
    expect(converted.reports).toEqual(["cli-core/runtime__cli"]);
  });

  it("takes the directory its coverage goes under from the command line", () => {
    const options = parseLaneArgs(
      ["--platform", "kiln", "--coverage-dir", "/somewhere/coverage"],
      "/repo",
    );
    expect(options?.coverageDir).toBe("/somewhere/coverage");
  });

  it("refuses a profile directory it cannot walk", async () => {
    // An absent directory is a lane that measured nothing, which is
    // ordinary. Anything else is a failure worth ending on.
    const root = await Deno.makeTempDir({ prefix: "lane-coverage-" });
    const at = `${root}/coverage${COVERAGE_PROFILE_SUFFIX}`;
    await Deno.writeTextFile(at, "");
    await expect(convertCoverage(options(root), BAKERY.coverage.sources.tracks))
      .rejects.toThrow();
  });

  it("fails the lane when a conversion loses what it was given", async () => {
    // Every line of a file the report lost reads as uncovered
    // downstream, so a gate scored from it would fail somebody for a
    // report that was never complete.
    const root = await Deno.makeTempDir({ prefix: "lane-coverage-" });
    const dir =
      `${root}/coverage${COVERAGE_PROFILE_SUFFIX}/workspace-unit/runtime__bakery`;
    await Deno.mkdir(dir, { recursive: true });
    await Deno.writeTextFile(`${dir}/broken.json`, "this is not a profile");
    const converted = await convertCoverage(
      options(root),
      BAKERY.coverage.sources.tracks,
    );
    expect(converted.ok).toBe(false);
    expect(converted.reports).toEqual(["workspace-unit/runtime__bakery"]);
  });

  it("writes nothing where the lane measured nothing", async () => {
    const root = await Deno.makeTempDir({ prefix: "lane-coverage-" });
    const converted = await convertCoverage(
      options(root),
      BAKERY.coverage.sources.tracks,
    );
    expect(converted).toEqual({ ok: true, reports: [], refused: [] });
  });

  function options(root: string) {
    return {
      lane: 1,
      of: 5,
      full: false,
      dryRun: false,
      laneCount: false,
      root,
    };
  }

  /** A suite declaring one measured set over the units named. */
  function measuring(id: string, member: string, units: string[]): Suite {
    return suite({ id, units, measured: [{ member, units, reachedBy: [] }] });
  }

  it("belongs to no set where the path is outside the report layout", () => {
    // Every reader of a downloaded artifact walks files the lanes never
    // wrote, so saying which set a path is under has to have an answer
    // for "none of them".
    expect(measuredSetOfReport("lane-1/notes.txt")).toBeUndefined();
    expect(measuredSetOfReport(`lane-1/${COVERAGE_REPORT_DIR}/a/b/c/d.lcov`))
      .toBeUndefined();
    expect(measuredSetOfReport(`x/${COVERAGE_REPORT_DIR}/suite/member/r.lcov`))
      .toBe("suite/member");
  });

  it("marks a set whose unit the lane saw fail", async () => {
    // A run that excused a flaky failure stays green, so nothing
    // downstream would otherwise know the number is short by whatever
    // the failing test would have reached.
    const root = await Deno.makeTempDir({ prefix: "lane-coverage-" });
    try {
      const marked = await markMeasuredFailures(
        options(root),
        [
          measuring("workspace-unit", "runtime/bakery", [
            "runtime/bakery/glaze.test.ts",
          ]),
          measuring("runner-unit", "runtime/runner", [
            "runtime/runner/park.test.ts",
          ]),
        ],
        new Set(["workspace-unit\truntime/bakery/glaze.test.ts"]),
      );
      expect(marked).toEqual(["workspace-unit/runtime/bakery"]);
      const at = `${root}/coverage/${COVERAGE_REPORT_DIR}/workspace-unit/` +
        `runtime__bakery/${COVERAGE_FAILURE_MARKER}`;
      expect(await Deno.readTextFile(at)).toBe(
        "runtime/bakery/glaze.test.ts\n",
      );
      // And nothing beside the set whose unit passed.
      await expect(
        Deno.stat(
          `${root}/coverage/${COVERAGE_REPORT_DIR}/runner-unit/` +
            `runtime__runner/${COVERAGE_FAILURE_MARKER}`,
        ),
      ).rejects.toThrow();
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("marks a set the same lane wrote no report for", async () => {
    // A lane that ran a set's unit and saw it fail may have collected no
    // profile at all, and another lane's report for that set must still
    // not become the baseline. So the marker goes in the set's own
    // directory whether or not a report is there.
    const root = await Deno.makeTempDir({ prefix: "lane-coverage-" });
    try {
      await markMeasuredFailures(
        options(root),
        [measuring("workspace-unit", "runtime/bakery", ["one.test.ts"])],
        new Set(["workspace-unit\tone.test.ts"]),
      );
      const dir =
        `${root}/coverage/${COVERAGE_REPORT_DIR}/workspace-unit/runtime__bakery`;
      expect(
        (await Array.fromAsync(Deno.readDir(dir))).map((entry) => entry.name),
      ).toEqual([COVERAGE_FAILURE_MARKER]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("writes nothing where no unit failed", async () => {
    const root = await Deno.makeTempDir({ prefix: "lane-coverage-" });
    try {
      expect(
        await markMeasuredFailures(
          options(root),
          [measuring("workspace-unit", "runtime/bakery", ["one.test.ts"])],
          new Set(),
        ),
      ).toEqual([]);
      await expect(Deno.stat(`${root}/coverage`)).rejects.toThrow();
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});

describe("what a lane says about coverage", () => {
  it("says nothing where the change reaches no set and nothing measured", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeCoverage({ sets: [], reached: [] }, []);
    } finally {
      console.log = log;
    }
    expect(lines).toEqual([]);
  });

  it("names the sets whose gates the plan chose, and the reports it wrote", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeCoverage({
        sets: [{
          suite: "workspace-unit",
          set: {
            member: "runtime/bakery",
            reachedBy: ["runtime/bakery/"],
            units: ["runtime/bakery/one.test.ts"],
          },
        }],
        reached: [],
      }, ["workspace-unit/runtime__bakery"]);
    } finally {
      console.log = log;
    }
    const text = lines.join("\n");
    // The set is named once among those chosen and once as the set its
    // report belongs to, and its directory is not spelled out.
    expect(
      text.split("\n").filter((line) =>
        line === "- workspace-unit/runtime/bakery"
      ),
    ).toHaveLength(2);
    expect(text).toContain("Reports this lane wrote");
    expect(text).not.toContain("runtime__bakery");
  });

  it("names a set whose number this run did not stand behind", () => {
    // A run that excused a flaky failure stays green, so a reader of a
    // green run would otherwise have nothing saying the set's number is
    // short by whatever the failing test would have reached.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      describeCoverage({ sets: [], reached: [] }, [], [
        "workspace-unit/runtime/bakery",
      ]);
    } finally {
      console.log = log;
    }
    const text = lines.join("\n");
    expect(text).toContain("no baseline is published");
    expect(text).toContain("- workspace-unit/runtime/bakery");
  });

  it("names a report by its set where the change reached that set", () => {
    // A report belonging to a set is named as the set, so one summary
    // does not spell one thing two ways.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    const ref = {
      suite: "workspace-unit",
      set: {
        member: "runtime/bakery",
        reachedBy: ["runtime/bakery/"],
        units: ["runtime/bakery/one.test.ts"],
      },
    };
    try {
      describeCoverage(
        { sets: [ref], reached: [ref] },
        ["workspace-unit/runtime__bakery", "workspace-unit/runtime__cellar"],
      );
    } finally {
      console.log = log;
    }
    const text = lines.join("\n");
    expect(text).toContain("- workspace-unit/runtime/bakery");
    // A directory no set is scored from keeps the name the suite wrote.
    expect(text).toContain("- workspace-unit/runtime__cellar");
    expect(text).not.toContain("- workspace-unit/runtime__bakery");
  });

  it("names the sets whose gates the plan chose apart from those it did not", () => {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    const ref = (member: string) => ({
      suite: "workspace-unit",
      set: {
        member,
        reachedBy: [`${member}/`],
        units: [`${member}/one.test.ts`],
      },
    });
    try {
      describeCoverage({
        sets: [ref("runtime/cellar")],
        reached: [ref("runtime/bakery"), ref("runtime/cellar")],
      }, []);
    } finally {
      console.log = log;
    }
    const text = lines.join("\n");
    const chosen = text.indexOf("whose gates the plan chose");
    const passedOver = text.indexOf("did not choose");
    expect(chosen).toBeGreaterThanOrEqual(0);
    expect(passedOver).toBeGreaterThan(chosen);
    expect(text.slice(chosen, passedOver)).toContain(
      "workspace-unit/runtime/cellar",
    );
    expect(text.slice(chosen, passedOver)).not.toContain("runtime/bakery");
    expect(text.slice(passedOver)).toContain("workspace-unit/runtime/bakery");
    expect(text.slice(passedOver)).not.toContain("runtime/cellar");
  });
});

describe("what a lane hands the children it spawns", () => {
  /**
   * A suite of one unit, whose command writes what the child saw each
   * GitHub token variable as into a file named for the suite.
   */
  function reporting(id: string, needs: string[], at: string): Suite {
    return suite({
      id,
      needs,
      units: [id],
      command: () =>
        Promise.resolve([{
          command: [
            Deno.execPath(),
            "eval",
            `Deno.writeTextFileSync(${JSON.stringify(`${at}/${id}`)}, ` +
            `JSON.stringify([Deno.env.get("GITHUB_TOKEN") ?? "", ` +
            `Deno.env.get("GH_TOKEN") ?? ""]))`,
          ],
          cwd: REPOSITORY,
        }]),
    });
  }

  /** What the child of `id` reported seeing, one entry per variable. */
  async function saw(at: string, id: string): Promise<string[]> {
    return JSON.parse(await Deno.readTextFile(`${at}/${id}`)) as string[];
  }

  /** A manifest selecting the one unit of each of those suites. */
  function selecting(ids: readonly string[]): Manifest {
    return manifestOf(ids.map((id) => ({
      test: { k: "unit", s: "bakery", n: `glaze > ${id}` },
      suite: id,
      unit: id,
    })));
  }

  it("gives the token to a declaring suite's child and to no other", async () => {
    // Read off the children rather than off what the lane exported to
    // them: `runInvocation` merges this process's own environment
    // underneath every command it spawns, so a token the lane was still
    // holding would reach both of these whatever either declared.
    const at = await Deno.makeTempDir({ prefix: "lane-token-" });
    const spool = await Deno.makeTempDir({ prefix: "lane-spool-" });
    // Handed under the name the `gh` command line reads, with the other
    // cleared: the capability exports both, so this covers either name a
    // lane may be handed one under. Both are named here rather than left
    // to the ambient environment, since a token a developer exported is
    // exactly what this reads.
    const names = ["GITHUB_TOKEN", "GH_TOKEN"] as const;
    const restore = setEnv({
      GITHUB_TOKEN: undefined,
      GH_TOKEN: "a-token",
      RUNNER_TEMP: undefined,
    });
    const log = console.log;
    console.log = () => {};
    let heldAfter: (string | undefined)[] = [];
    let reported: Record<string, string[]> = {};
    try {
      await runLane({
        lane: 1,
        of: 1,
        full: false,
        dryRun: false,
        laneCount: false,
        root: REPOSITORY,
        at: "2026-09-01T00:00:00Z",
        coverageDir: `${at}/coverage`,
      }, {
        repository: {
          ...BAKERY,
          topology: () =>
            Promise.resolve([
              reporting(
                "repo-gates",
                ["deno", "github-api", TEST_PLATFORM.id],
                at,
              ),
              reporting("workspace-unit", ["deno", TEST_PLATFORM.id], at),
            ]),
        },
        manifest: () =>
          Promise.resolve({
            manifest: selecting(["repo-gates", "workspace-unit"]),
            objectName: "manifest-fixture.json.gz",
          }),
        spool: () => spool,
      });
      heldAfter = names.map((name) => Deno.env.get(name));
      // Read here rather than beside the assertions, so that the
      // directories holding it can go in the `finally` and a failing
      // assertion leaves nothing behind.
      reported = {
        "repo-gates": await saw(at, "repo-gates"),
        "workspace-unit": await saw(at, "workspace-unit"),
      };
    } finally {
      console.log = log;
      restore();
      await Deno.remove(at, { recursive: true });
      await Deno.remove(spool, { recursive: true });
    }
    expect(reported["repo-gates"]).toEqual(["a-token", "a-token"]);
    expect(reported["workspace-unit"]).toEqual(["", ""]);
    // The lane itself holds nothing for a child to inherit, which is
    // what leaves the declaration as the only way one gets a token.
    expect(heldAfter).toEqual([undefined, undefined]);
  });

  describe("the signals a child sees", () => {
    /**
     * A script that has a shell send itself SIGINT, and another SIGTERM,
     * and writes into the file it is given each signal's name beside that
     * shell's status: 130 and 143 where the signal ended it, which is the
     * default, and 0 where the shell outlived it.
     */
    const PROBE = `for signal in INT TERM; do
  sh -c 'kill -'"$signal"' $$'
  echo "$signal $?"
done > "$1"
`;

    /**
     * Runs `command` from the root of this checkout, in a shell started
     * ignoring SIGINT and SIGTERM, recording into no spool.
     */
    function ignoring(command: string[]) {
      return new Deno.Command("sh", {
        args: ["-c", 'trap "" INT TERM; exec "$@"', "sh", ...command],
        cwd: REPOSITORY,
        env: { CF_TEST_RECORDS_DIR: "", CF_TEST_SKIP_LIST: "" },
        stdout: "piped",
        stderr: "piped",
      }).output();
    }

    it("leaves both at their defaults in a child of a lane started ignoring them", async () => {
      // A job's shell can hand a step's process either signal ignored, and
      // a test process that inherited that would outlive the stop a job
      // sends it at its bound. The lane listens for both before it starts
      // anything, its planning's `git` included, and a signal a process
      // handles is at its default in the processes it starts.
      const dir = await Deno.makeTempDir({ prefix: "lane-signals-" });
      try {
        await Deno.writeTextFile(`${dir}/probe.sh`, PROBE);
        const program = `
          import { main } from ${
          JSON.stringify(import.meta.resolve("./ci-lane.ts"))
        };
          import { TEST_PLATFORM, testRepository } from ${
          JSON.stringify(import.meta.resolve("./test-selection/testing.ts"))
        };
          Deno.exitCode = await main(
            ["--lane", "1", "--of", "1", "--full", "--described", "--at",
              "2026-09-01T00:00:00Z", "--coverage-dir",
              ${JSON.stringify(`${dir}/coverage`)}],
            {
              repository: testRepository({
                topology: () => Promise.resolve([{
                  id: "probe",
                  recordSurfaces: [{ kind: "unit", scope: "probe" }],
                  needs: [TEST_PLATFORM.id],
                  units: ["probe.sh"],
                  unavailable: [],
                  whole: [],
                  locate: () => undefined,
                  command: () => Promise.resolve([{
                    command: ["sh", "probe.sh", "lane.out"],
                    cwd: ${JSON.stringify(dir)},
                  }]),
                }]),
              }),
              root: ${JSON.stringify(dir)},
              manifest: () => Promise.resolve({ absent: "held out here" }),
              pinSeed: () => {},
              spool: () => undefined,
            },
          );`;
        // A copy of the lock file, so that nothing the program resolves
        // writes into this checkout's.
        await Deno.copyFile(`${REPOSITORY}/deno.lock`, `${dir}/deno.lock`);
        const lane = await ignoring([
          Deno.execPath(),
          "eval",
          `--lock=${dir}/deno.lock`,
          program,
        ]);
        const said = new TextDecoder().decode(lane.stderr) +
          new TextDecoder().decode(lane.stdout);
        expect(
          await Deno.readTextFile(`${dir}/lane.out`).catch(() => said),
        ).toBe("INT 130\nTERM 143\n");
        // On Linux the described line says what the shell handed the lane:
        // both ignored, which are bits 2 and 15 of the mask.
        if (Deno.build.os === "linux") {
          const ignored = said.match(/SigIgn:([0-9a-f]+)/)?.[1];
          expect(BigInt(`0x${ignored}`) & 0x4002n, said).toBe(0x4002n);
          expect(said).toMatch(/SigBlk:[0-9a-f]+/);
        }

        // Started the same way without the lane between, the probe inherits
        // both ignored, so the lane is what made the difference.
        const bare = await ignoring([
          "sh",
          `${dir}/probe.sh`,
          `${dir}/bare.out`,
        ]);
        expect(bare.code).toBe(0);
        expect(await Deno.readTextFile(`${dir}/bare.out`)).toBe(
          "INT 0\nTERM 0\n",
        );
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });
});

describe("the summary a lane ends with", () => {
  /** A record of a test of `kind` in `scope`. */
  const record = (
    kind: string,
    scope: string,
    name: string,
    outcome: TestRecord["outcome"],
    file?: string,
  ): TestRecord => ({
    line: "record",
    test: { k: kind, s: scope, n: name },
    outcome,
    durationMs: 1,
    ...(file === undefined ? {} : { file }),
  });
  it("gives each failing test the command its lookup returns, and leaves passing tests alone", async () => {
    const asked: string[] = [];
    const lookup = (record: TestRecord) => {
      asked.push(record.test.n);
      return Promise.resolve(
        record.test.n === "local" ? `rerun ${record.test.n}` : undefined,
      );
    };
    const local = { record: record("unit", "runner", "local", "fail") };
    const remote = { record: record("unit", "runner", "remote", "fail") };
    const passing: TestResult = {
      record: record("unit", "runner", "passed", "pass"),
    };

    const failing = await rerunCommands(lookup)([local, passing, remote]);

    expect(failing).toEqual([
      { record: local.record, rerun: "rerun local" },
      { record: remote.record },
    ]);
    expect(passing.rerun).toBeUndefined();
    expect(asked).toEqual(["local", "remote"]);
  });

  it("returns every failing test without a command, and warns, when the lookup throws", async () => {
    const lookup = () => Promise.reject(new Error("no workspace"));
    const first = { record: record("unit", "runner", "first", "fail") };
    const second = { record: record("pattern", "runner", "second", "fail") };
    const passing: TestResult = {
      record: record("unit", "runner", "passed", "pass"),
    };
    const warnings: unknown[][] = [];
    const warn = console.warn;
    console.warn = (...args: unknown[]) => warnings.push(args);
    let failing: TestResult[];
    try {
      failing = await rerunCommands(lookup)([first, passing, second]);
    } finally {
      console.warn = warn;
    }

    expect(failing).toEqual([
      { record: first.record },
      { record: second.record },
    ]);
    expect(passing).toEqual({
      record: record("unit", "runner", "passed", "pass"),
    });
    expect(warnings).toHaveLength(2);
    expect(String(warnings[0]![0])).toContain(
      testIdentityKey(first.record.test),
    );
  });

  it("clips a test's name too long for a log line in the warning", async () => {
    const long = {
      record: record("unit", "runner", `t[${"x".repeat(1024 * 1024)}]`, "fail"),
    };
    const warnings: unknown[][] = [];
    const warn = console.warn;
    console.warn = (...args: unknown[]) => warnings.push(args);
    try {
      await rerunCommands(() => Promise.reject(new Error("no")))([long]);
    } finally {
      console.warn = warn;
    }
    expect(String(warnings[0]![0]).length).toBeLessThan(1100);
  });

  it("keeps a failure the lane fails for over any other outcome of its test", () => {
    const tests = new Map();
    const failed = record("unit", "runner", "flaps", "fail");
    const failing = new Set([JSON.stringify(["unit", "runner", "flaps"])]);
    addLaneResults(
      tests,
      [record("unit", "runner", "flaps", "pass"), failed],
      new Map([[failed, "Uncaught Error: no"]]),
      failing,
    );
    addLaneResults(
      tests,
      [record("unit", "runner", "flaps", "pass")],
      new Map(),
      failing,
    );

    expect([...tests.values()]).toEqual([{
      record: failed,
      message: "Uncaught Error: no",
    }]);
  });

  it("takes a failure's message from whichever of its records carries one", () => {
    // A producer's spool can record a failure its test's results record
    // again, and only the results' record carries the message.
    const tests = new Map();
    const spooled = record("unit", "runner", "breaks", "fail");
    const reported = record("unit", "runner", "breaks", "fail");
    addLaneResults(
      tests,
      [spooled, reported],
      new Map([[reported, "Uncaught Error: broke"]]),
      new Set([JSON.stringify(["unit", "runner", "breaks"])]),
    );

    expect([...tests.values()]).toEqual([{
      record: spooled,
      message: "Uncaught Error: broke",
    }]);
  });

  it("leaves out a failure the lane excused", () => {
    const tests = new Map();
    addLaneResults(
      tests,
      [record("unit", "runner", "flaky", "fail")],
      new Map(),
      new Set(),
    );

    expect([...tests.values()]).toEqual([]);
  });

  it("annotates a failing test with a long name, clipping each line", () => {
    const name = `t[${"x".repeat(1024 * 1024)}]`;
    const annotation = errorAnnotation({
      record: record(
        "unit",
        "runner",
        name,
        "fail",
        `${"d/".repeat(5000)}t.ts`,
      ),
      message: "broken",
      rerun: `deno task test --filter '${name}'`,
    });
    expect(annotation.length).toBeLessThan(5000);
    expect(annotation).toContain("characters)");
  });

  it("annotates a failing test with its file, name, rerun command and error", () => {
    expect(errorAnnotation({
      record: record(
        "unit",
        "runner",
        "a, b: c",
        "fail",
        "runtime/runner/t.ts",
      ),
      message: "Uncaught Error: 100%\nbroken",
      rerun: "cd runtime/runner && deno task test --filter 'a, b: c'",
    })).toBe(
      "::error file=runtime/runner/t.ts,title=unit/runner%3A a%2C b%3A c::" +
        "rerun: cd runtime/runner && deno task test --filter 'a, b: c'" +
        "%0AError: 100%25%0Abroken",
    );
  });

  it("annotates each failing identity once across batches and the closing summary, within one lane limit", () => {
    const lines: string[] = [];
    const annotated = new Set<string>();
    const first = { record: record("unit", "runner", "first", "fail") };
    const second = { record: record("unit", "runner", "second", "fail") };
    const passing = { record: record("unit", "runner", "passed", "pass") };
    const actions = (name: string) =>
      name === "GITHUB_ACTIONS" ? "true" : undefined;
    const log = console.log;
    const restore = setEnv({ GITHUB_STEP_SUMMARY: undefined });
    console.log = (line: string) => lines.push(line);
    try {
      annotateLaneFailures([passing, first, first], annotated, actions);
      expect(lines).toEqual([errorAnnotation(first)]);
      annotateLaneFailures([first, second], annotated, actions);
      expect(lines).toEqual([errorAnnotation(first), errorAnnotation(second)]);
      const rest = Array.from({ length: ANNOTATED_FAILURES }, (_, index) => ({
        record: record("unit", "runner", `rest-${index}`, "fail"),
      }));
      annotateLaneFailures(rest, annotated, actions);
      reportLane(
        {
          tests: [first, second, ...rest],
          commands: [],
          seconds: 1,
        },
        actions,
        annotated,
      );
      expect(lines.filter((line) => line.startsWith("::error")))
        .toHaveLength(ANNOTATED_FAILURES);
      expect(annotated.size).toBe(ANNOTATED_FAILURES);
    } finally {
      console.log = log;
      restore();
    }
  });

  it("prints the summary last, annotating only inside GitHub Actions", () => {
    const failing = Array.from(
      { length: ANNOTATED_FAILURES + 2 },
      (_unused, index) => ({
        record: record("unit", "runner", `t${index}`, "fail"),
      }),
    );
    const printedUnder = (env: Record<string, string>): string[] => {
      const lines: string[] = [];
      const log = console.log;
      console.log = (line: string) => lines.push(line);
      try {
        reportLane(
          { tests: failing, commands: [], seconds: 1 },
          (name) => env[name],
        );
      } finally {
        console.log = log;
      }
      return lines;
    };

    const stepSummary = Deno.makeTempFileSync({ prefix: "lane-step-" });
    // The step summary of whatever job runs this test is not written to.
    const outsideJob = setEnv({ GITHUB_STEP_SUMMARY: undefined });
    let local: string[];
    let actions: string[];
    try {
      local = printedUnder({});
      actions = printedUnder({ GITHUB_ACTIONS: "true" });
    } finally {
      outsideJob();
    }
    expect(local.some((line) => line.startsWith("::error"))).toBe(false);
    expect(local).toContain("FAIL unit/runner: t0");
    expect(actions.filter((line) => line.startsWith("::error")).length)
      .toBe(ANNOTATED_FAILURES);
    // The step summary holds the block, fenced so that it renders as the
    // log shows it.
    const restore = setEnv({ GITHUB_STEP_SUMMARY: stepSummary });
    try {
      printedUnder({});
    } finally {
      restore();
    }
    const written = Deno.readTextFileSync(stepSummary);
    Deno.removeSync(stepSummary);
    expect(written).toMatch(/^```text\nFAILED: 12 failed/);
    expect(written).toContain("FAIL unit/runner: t0\n");
    expect(written.endsWith("```\n")).toBe(true);
  });

  it("writes a failure with a name too long for a line to the step summary clipped, and closes its block", () => {
    const stepSummary = Deno.makeTempFileSync({ prefix: "lane-step-" });
    const name = `t[${"x".repeat(2 * 1024 * 1024)}]`;
    const restore = setEnv({ GITHUB_STEP_SUMMARY: stepSummary });
    const log = console.log;
    console.log = () => {};
    try {
      reportLane(
        {
          tests: [
            { record: record("unit", "runner", name, "fail") },
            { record: record("unit", "runner", "after", "fail") },
          ],
          commands: [],
          seconds: 1,
        },
        () => undefined,
      );
    } finally {
      console.log = log;
      restore();
    }
    const written = Deno.readTextFileSync(stepSummary);
    Deno.removeSync(stepSummary);
    expect(written.length).toBeLessThan(5000);
    expect(written).toContain("FAIL unit/runner: after\n");
    expect(written.endsWith("```\n")).toBe(true);
  });
});
