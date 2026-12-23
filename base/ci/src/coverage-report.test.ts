import { expect } from "@std/expect";
import * as path from "@std/path";
import { stub } from "@std/testing/mock";
import {
  type CoverageFigures,
  coverageFiguresOf,
  readSpool,
} from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import {
  collectReports,
  main,
  measuredSetFigures,
  parseReportArgs,
  report,
  type ReportOptions,
  repositoryFigures,
  summarize,
} from "./coverage-report.ts";
import { collectSetReports } from "./coverage-gate.ts";
import {
  collectSourceFiles,
  isCoverageIgnoredFile,
  parseLcov,
} from "./coverage-metrics.ts";
import {
  COVERAGE_FAILURE_MARKER,
  COVERAGE_INCOMPARABLE_FILE,
  COVERAGE_REPORT_DIR,
  COVERAGE_REPORT_FILE,
} from "./ci-lane.ts";
import type { CoverageSources, Repository } from "./repository.ts";
import { testRepository } from "./test-selection/testing.ts";
import {
  measuredSetDirectory,
  measuredSets,
} from "./test-topology/coverage-gates.ts";
import type { Suite } from "./test-topology/suite.ts";

/** The coverage member the measured-set tests write a set report for. */
const MEMBER = "runtime/bakery";

/** The suite whose units measure that member. */
const SUITE = "workspace-unit";

/** The suites of the fixture repository: one, measuring `MEMBER`. */
const SUITES: Suite[] = [{
  id: SUITE,
  recordSurfaces: [{ kind: "unit", scope: SUITE }],
  needs: [],
  units: [`${MEMBER}/one.test.ts`],
  unavailable: [],
  whole: [],
  measured: [{
    member: MEMBER,
    reachedBy: [`${MEMBER}/`],
    units: [`${MEMBER}/one.test.ts`],
  }],
  locate: () => undefined,
  command: () => Promise.resolve([]),
}];

/**
 * The coverage sources of the fixture repository: every `.ts` file other
 * than a `.test.ts` file anywhere in the tree, grouped by the first two
 * directories of its path, read with no instrumenting producer, and owing
 * its lines unless it opts out of coverage.
 */
const SOURCES: CoverageSources = {
  roots: ["."],
  skippedDirectories: new Set(),
  tracks: (relativePath) =>
    relativePath.endsWith(".ts") && !relativePath.endsWith(".test.ts"),
  group: (relativePath) =>
    relativePath.split("/").slice(0, -1).slice(0, 2).join("/") || undefined,
  instrumented: () => false,
  owes: (content) => !isCoverageIgnoredFile(content),
};

/**
 * The fixture repository: `SUITES`, and two coverage members, `MEMBER`
 * and a pantry beside it.
 */
const REPOSITORY: Repository = testRepository({
  topology: () => Promise.resolve(SUITES),
  coverage: {
    members: () =>
      Promise.resolve([
        { name: MEMBER, scope: "bakery", sources: [MEMBER] },
        {
          name: "runtime/pantry",
          scope: "pantry",
          sources: ["runtime/pantry"],
        },
      ]),
    excluded: new Map(),
    sources: SOURCES,
  },
});

/** A directory holding one file per entry, at a path relative to its root. */
async function directoryOf(files: Record<string, string>): Promise<string> {
  const root = await Deno.makeTempDir({ prefix: "coverage-report-" });
  for (const [at, content] of Object.entries(files)) {
    const file = path.join(root, at);
    await Deno.mkdir(path.dirname(file), { recursive: true });
    await Deno.writeTextFile(file, content);
  }
  return root;
}

/**
 * A checkout of the fixture repository, whose members each hold one source
 * file of three statements and a test file, and the absolute path of
 * `MEMBER`'s source file.
 */
async function checkout(): Promise<{ root: string; source: string }> {
  const statements = "const a = 1;\nconst b = 2;\nconst c = 3;\n";
  const root = await directoryOf({
    [`${MEMBER}/src/index.ts`]: statements,
    [`${MEMBER}/one.test.ts`]: statements,
    "runtime/pantry/src/mod.ts": statements,
  });
  return { root, source: path.join(root, MEMBER, "src/index.ts") };
}

/** The rest of a command line, for a run over `root` reading `reports`. */
function optionsFor(root: string, reports: string): ReportOptions {
  return { reports, root };
}

/**
 * Runs `report()` over `reports` against the checkout at `root` with a
 * fresh spool as the run's, and returns the coverage figures it left there
 * alongside its summary, and how many records hold them.
 */
async function reportInto(
  root: string,
  reports: string,
): Promise<{ summary: string; coverage: CoverageFigures; records: number }> {
  const spool = await Deno.makeTempDir({ prefix: "coverage-spool-" });
  try {
    const summary = await report(
      optionsFor(root, reports),
      REPOSITORY,
      (name) => name === "CF_TEST_RECORDS_DIR" ? spool : undefined,
    );
    const { records } = await readSpool(spool);
    return {
      summary,
      coverage: coverageFiguresOf(records),
      records: records.length,
    };
  } finally {
    await Deno.remove(spool, { recursive: true });
  }
}

/**
 * A workspace of two members, each holding one source file of one covered
 * line and one uncovered line, and the absolute path of the first file.
 */
async function workspaceOfTwo(): Promise<{ root: string; alpha: string }> {
  const source = ["export const covered = 1;", "export const uncovered = 2;"]
    .join("\n");
  const root = await directoryOf({
    "runtime/alpha/src/mod.ts": source,
    "runtime/beta/src/mod.ts": source,
  });
  return { root, alpha: path.join(root, "runtime/alpha/src/mod.ts") };
}

/**
 * Where a lane writes `MEMBER`'s set report, under the artifact named.
 *
 * The directory comes from the topology rather than from a name written
 * here, because the topology is where the lane that writes one gets it
 * and a second answer could disagree with the first.
 */
function reportPathIn(lane: string): string {
  const ref = measuredSets(SUITES).find((candidate) =>
    candidate.suite === SUITE && candidate.set.member === MEMBER
  );
  if (ref === undefined) throw new Error(`no ${SUITE} set for ${MEMBER}`);
  return path.join(
    lane,
    COVERAGE_REPORT_DIR,
    measuredSetDirectory(ref),
    COVERAGE_REPORT_FILE,
  );
}

/**
 * Where a lane marks `MEMBER`'s set as measured through a failing test,
 * under the artifact named. Beside the report rather than inside it, and
 * named from the topology for the same reason the report path is.
 */
function markerPathIn(lane: string): string {
  return path.join(path.dirname(reportPathIn(lane)), COVERAGE_FAILURE_MARKER);
}

/**
 * A report holding a record for every file the repository-wide figure
 * charges in the checkout at `root`, each with one line covered and one
 * line not.
 */
async function everyFileReport(root: string): Promise<string> {
  return (await collectSourceFiles(root, SOURCES))
    .map((file) => `SF:${file.absolutePath}\nDA:1,1\nDA:2,0\nend_of_record\n`)
    .join("");
}

/** The measured-set figures a reports directory yields over `root`. */
function setFiguresFrom(
  root: string,
  reports: string,
): Promise<Map<string, number>> {
  return measuredSetFigures(optionsFor(root, reports), REPOSITORY);
}

describe("coverage-report", () => {
  describe("parseReportArgs()", () => {
    it("returns the defaults for the flags a command line omits", () => {
      expect(parseReportArgs([], "/root")).toEqual({
        reports: "coverage-artifacts",
        root: "/root",
      });
      expect(parseReportArgs(["--reports", "at"], "/root")?.reports)
        .toBe("at");
    });

    it("returns `undefined` for a flag with no value", () => {
      expect(parseReportArgs(["--reports"], "/root")).toBeUndefined();
    });

    it("returns `undefined` for a flag nothing reads", () => {
      expect(parseReportArgs(["--nonsense", "1"], "/root")).toBeUndefined();
    });
  });

  describe("collectReports()", () => {
    it("returns every LCOV report under the directory it is given", async () => {
      const root = await directoryOf({
        "lane-1/lcov/sets/workspace-unit/packages_memory/coverage.lcov":
          "SF:/a.ts\nend_of_record\n",
        "lane-2/lcov/sets/runner-unit/packages_runner/coverage.lcov":
          "SF:/b.ts\nend_of_record\n",
        "lane-2/notes.txt": "not a report",
      });
      try {
        const reports = await collectReports(
          root,
          "/repo",
          SOURCES.instrumented,
        );
        expect([...reports.coverage.keys()].sort()).toEqual(["/a.ts", "/b.ts"]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("returns a relative source path resolved against the root", async () => {
      const root = await directoryOf({
        "lane-1/lcov/sets/workspace-unit/packages_memory/coverage.lcov":
          "SF:runtime/memory/a.ts\nend_of_record\n",
      });
      try {
        const reports = await collectReports(
          root,
          "/repo",
          SOURCES.instrumented,
        );
        expect([...reports.coverage.keys()]).toEqual([
          "/repo/runtime/memory/a.ts",
        ]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("merges what two lanes measured of one file, line by line", async () => {
      // Each report is read into the merge on its own rather than joined
      // with the others: a full run's reports joined are past the longest
      // string a process can hold.

      const root = await directoryOf({
        "lane-1/lcov/sets/workspace-unit/packages_memory/coverage.lcov":
          "SF:/a.ts\nDA:1,1\nDA:2,0\nend_of_record\n",
        "lane-2/lcov/sets/runner-unit/packages_runner/coverage.lcov":
          "SF:/a.ts\nDA:1,0\nDA:2,3\nend_of_record\n",
      });
      try {
        const reports = await collectReports(
          root,
          "/repo",
          SOURCES.instrumented,
        );
        expect([...reports.coverage.get("/a.ts")!.lineHits]).toEqual([
          [1, 1],
          [2, 3],
        ]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("returns the coverage incomparable where any lane recorded why", async () => {
      // The artifact carries the record at its top, beside `sets`.

      const root = await directoryOf({
        [`lane-1/lcov/${COVERAGE_INCOMPARABLE_FILE}`]: "compile-cache: cold\n",
        "lane-2/lcov/sets/workspace-unit/packages_memory/coverage.lcov":
          "SF:/a.ts\nend_of_record\n",
      });
      try {
        expect(
          (await collectReports(root, "/repo", SOURCES.instrumented))
            .incomparable,
        ).toBe(true);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("returns the coverage comparable where no lane recorded it incomparable", async () => {
      const root = await directoryOf({
        "lane-1/lcov/sets/workspace-unit/packages_memory/coverage.lcov":
          "SF:/a.ts\nend_of_record\n",
        "lane-1/lcov/notes.txt": "compile-cache: cold\n",
      });
      try {
        expect(
          (await collectReports(root, "/repo", SOURCES.instrumented))
            .incomparable,
        ).toBe(false);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("returns nothing for a directory nothing was downloaded into", async () => {
      expect(
        await collectReports(
          "/nonexistent-coverage-artifacts",
          "/repo",
          SOURCES.instrumented,
        ),
      )
        .toEqual({
          coverage: new Map(),
          incomparable: false,
        });
    });

    it("throws where a report it finds cannot be read", async () => {
      // Leaving the report out would publish the lines its lane covered as
      // uncovered.

      const root = await directoryOf({
        "lane-1/coverage.lcov": "SF:/a.ts\nDA:1,1\nend_of_record\n",
      });
      const collected = () =>
        collectReports(root, "/repo", SOURCES.instrumented);
      try {
        expect([...(await collected()).coverage.keys()]).toEqual(["/a.ts"]);
        await Deno.symlink(
          path.join(root, "absent"),
          path.join(root, "lane-1/unreadable.lcov"),
        );
        await expect(collected()).rejects.toThrow(Deno.errors.NotFound);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("throws where the path names a file rather than a directory", async () => {
      // An absent directory is a run whose lanes uploaded nothing. A
      // path that is something other than a directory is a caller
      // pointed at the wrong thing, and reading it as an empty artifact
      // would publish that mistake as a measurement.

      const file = await Deno.makeTempFile({ prefix: "coverage-report-" });
      try {
        await expect(collectReports(file, "/repo", SOURCES.instrumented))
          .rejects.toThrow();
      } finally {
        await Deno.remove(file);
      }
    });
  });

  describe("repositoryFigures()", () => {
    it("returns the workspace total and a figure for each source group", async () => {
      const { root, alpha } = await workspaceOfTwo();
      try {
        // Alpha's second line ran nowhere, and beta has no record at all,
        // so both of its lines are charged.

        expect(
          await repositoryFigures(optionsFor(root, "artifacts"), {
            coverage: parseLcov(
              `SF:${alpha}\nDA:1,1\nDA:2,0\nend_of_record\n`,
              root,
              SOURCES.instrumented,
            ),
            incomparable: false,
          }, SOURCES),
        ).toEqual(
          new Map([
            ["workspace", 3],
            ["runtime/alpha", 1],
            ["runtime/beta", 2],
          ]),
        );
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("returns no figure at all where every report is empty", async () => {
      // A lane writes a report for a profile directory whatever that
      // directory holds, so an empty one says a lane got as far as
      // converting rather than that it measured.

      const { root } = await workspaceOfTwo();
      try {
        expect(
          await repositoryFigures(optionsFor(root, "artifacts"), {
            coverage: parseLcov(
              "TN:\nend_of_record\n",
              root,
              SOURCES.instrumented,
            ),
            incomparable: false,
          }, SOURCES),
        ).toEqual(new Map());
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("returns no figure at all where no lane reported", async () => {
      // Scoring an empty report charges every tracked line as uncovered,
      // which states a measurement the run did not make. The dashboard
      // charts this series, so the spike and the recovery after it would
      // both be invented.

      const { root } = await workspaceOfTwo();
      try {
        expect(
          await repositoryFigures(optionsFor(root, "artifacts"), {
            coverage: new Map(),
            incomparable: false,
          }, SOURCES),
        ).toEqual(new Map());
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("collectSetReports()", () => {
    it("finds a marker the lane wrote no report beside", async () => {
      // A lane that ran a set's unit and saw it fail may have collected
      // no profile for it, so the marker is walked for by the set's own
      // directory. Another lane's report for that set must still not
      // become the baseline.
      const root = await directoryOf({
        [reportPathIn("lane-1")]: "SF:/a.ts\nend_of_record\n",
        [markerPathIn("lane-2")]: `${MEMBER}/one.test.ts\n`,
        "lane-2/notes.txt": "not under the layout at all",
      });
      try {
        const { marked } = await collectSetReports(root);
        expect(marked.size).toBe(1);
        expect([...marked][0]).toContain(SUITE);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("marks nothing where nothing was downloaded", async () => {
      expect([...(await collectSetReports("/nonexistent")).marked])
        .toEqual([]);
    });

    it("refuses a reports directory it cannot walk", async () => {
      // An absent directory is a run whose lanes uploaded nothing, which
      // is ordinary. Anything else is a failure worth ending on rather
      // than reading as a run that marked nothing.
      const root = await Deno.makeTempDir({ prefix: "coverage-report-" });
      const at = path.join(root, "not-a-directory");
      await Deno.writeTextFile(at, "");
      try {
        await expect(collectSetReports(at)).rejects.toThrow();
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("measuredSetFigures()", () => {
    it("returns a figure for the set a lane reported and for no other", async () => {
      // Every other set the topology declares went unreported, and a set
      // with no report is left out. The gate reads the newest baseline
      // the branch holds, so leaving it out leaves the previous run's
      // figure standing, where publishing one would tell every later
      // pull request that the member's whole source had gone uncovered.

      const { root: repository, source } = await checkout();
      const root = await directoryOf({
        [reportPathIn("lane-1")]:
          `SF:${source}\nDA:1,1\nDA:2,0\nend_of_record\n`,
      });
      try {
        expect([...(await setFiguresFrom(repository, root)).keys()])
          .toEqual([`${SUITE}/${MEMBER}`]);
      } finally {
        await Deno.remove(root, { recursive: true });
        await Deno.remove(repository, { recursive: true });
      }
    });

    it("publishes nothing for a set a lane measured through a failure", async () => {
      // A run that excused a flaky failure stayed green, and the number
      // is short by whatever the failing test would have reached, so
      // publishing it holds every later pull request to a bar this run
      // did not clear either.
      //
      // The same report is scored both ways round, because the absence
      // on its own would also hold for a set the topology has dropped or
      // a report naming no line of the member.
      const { root: repository, source } = await checkout();
      const report = `SF:${source}\nDA:1,1\nDA:2,0\nend_of_record\n`;
      const named = async (marked: boolean) => {
        const root = await directoryOf({
          [reportPathIn("lane-1")]: report,
          ...(marked
            ? { [markerPathIn("lane-1")]: `${MEMBER}/one.test.ts\n` }
            : {}),
        });
        try {
          return [...(await setFiguresFrom(repository, root)).keys()];
        } finally {
          await Deno.remove(root, { recursive: true });
        }
      };
      try {
        expect(await named(false)).toEqual([`${SUITE}/${MEMBER}`]);
        expect(await named(true)).toEqual([]);
      } finally {
        await Deno.remove(repository, { recursive: true });
      }
    });

    it("returns a figure counting every lane that reported the set", async () => {
      // The packer spreads one set's units over as many lanes as it
      // likes, so a figure taken from one lane's report alone would
      // charge whatever the other lanes covered.

      const { root: repository, source } = await checkout();
      const first = `SF:${source}\nDA:1,1\nDA:2,0\nend_of_record\n`;
      const second = `SF:${source}\nDA:1,0\nDA:2,1\nend_of_record\n`;
      const alone = await directoryOf({
        [reportPathIn("lane-1")]: first,
      });
      const both = await directoryOf({
        [reportPathIn("lane-1")]: first,
        [reportPathIn("lane-2")]: second,
      });
      try {
        const [one] = (await setFiguresFrom(repository, alone)).values();
        const [joined] = (await setFiguresFrom(repository, both)).values();
        expect(one).toBeGreaterThan(0);
        expect(joined).toBe(one! - 1);
      } finally {
        await Deno.remove(alone, { recursive: true });
        await Deno.remove(both, { recursive: true });
        await Deno.remove(repository, { recursive: true });
      }
    });

    it("returns a figure counting every line Deno's coverage names where each lane's report ends in an open test name", async () => {
      // A test name no record follows says nothing about the next report,
      // whose own record carries no name and so is Deno's.

      const { root: repository, source } = await checkout();
      const root = await directoryOf({
        [reportPathIn("lane-1")]:
          `SF:${source}\nDA:1,1\nDA:2,0\nend_of_record\nTN:oven\n`,
        [reportPathIn("lane-2")]:
          `SF:${source}\nDA:1,1\nDA:3,0\nend_of_record\nTN:oven\n`,
      });
      try {
        const figures = await measuredSetFigures(optionsFor(repository, root), {
          ...REPOSITORY,
          coverage: {
            ...REPOSITORY.coverage,
            sources: { ...SOURCES, instrumented: (name) => name === "oven" },
          },
        });
        expect(figures).toEqual(new Map([[`${SUITE}/${MEMBER}`, 2]]));
      } finally {
        await Deno.remove(root, { recursive: true });
        await Deno.remove(repository, { recursive: true });
      }
    });

    it("returns no figure where the report reached none of the member's files", async () => {
      // A report with a record for none of the member's files measured
      // nothing, whatever it says about the lines it does carry, and a
      // baseline from it is one no run of the set stands behind.

      const { root: repository } = await checkout();
      const root = await directoryOf({
        [reportPathIn("lane-1")]: "SF:/elsewhere.ts\nDA:1,1\nend_of_record\n",
      });
      try {
        expect(await setFiguresFrom(repository, root)).toEqual(new Map());
      } finally {
        await Deno.remove(root, { recursive: true });
        await Deno.remove(repository, { recursive: true });
      }
    });
  });

  describe("summarize()", () => {
    it("returns a summary naming the workspace figure", () => {
      const summary = summarize({
        groups: new Map([["workspace", 12], ["runtime/memory", 3]]),
        sets: new Map(),
        cold: false,
      });
      expect(summary).toContain("12 uncovered lines");
      expect(summary).toContain("2 figures published");
    });

    it("returns a summary saying so where no lane reported", () => {
      expect(summarize({ groups: new Map(), sets: new Map(), cold: false }))
        .toContain("No lane reported coverage");
    });
  });

  describe("report()", () => {
    it("publishes every figure as a measurement in the run's spool", async () => {
      const { root } = await checkout();
      const reports = await directoryOf({
        [reportPathIn("lane-1")]: await everyFileReport(root),
      });
      try {
        const { summary, coverage } = await reportInto(root, reports);
        expect([...coverage.sets.keys()]).toEqual([`${SUITE}/${MEMBER}`]);
        // Each file's record leaves exactly one of its lines uncovered.
        const files = await collectSourceFiles(root, SOURCES);
        expect(coverage.groups.get("workspace")).toBe(files.length);
        expect(coverage.groups.get(MEMBER)).toBe(
          files.filter((file) => file.metricGroup === MEMBER).length,
        );
        expect(summary).toContain("uncovered lines");
      } finally {
        await Deno.remove(reports, { recursive: true });
        await Deno.remove(root, { recursive: true });
      }
    });

    it("publishes whether a capability made the coverage incomparable", async () => {
      // The dashboard leaves such a run out of the repository-wide trend,
      // and reads that from here.

      const { root } = await checkout();
      const lcov = await everyFileReport(root);
      try {
        for (const incomparable of [true, false]) {
          const reports = await directoryOf({
            [reportPathIn("lane-1")]: lcov,
            ...(incomparable
              ? {
                [`lane-1/lcov/${COVERAGE_INCOMPARABLE_FILE}`]:
                  "compile-cache: cold\n",
              }
              : {}),
          });
          try {
            const { coverage } = await reportInto(root, reports);
            expect(coverage.cold).toBe(incomparable);
          } finally {
            await Deno.remove(reports, { recursive: true });
          }
        }
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("publishes nothing where no lane reported", async () => {
      const { root } = await checkout();
      try {
        expect((await reportInto(root, "/nonexistent-artifacts")).records)
          .toBe(0);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("publishes nothing where a lane reported only that its coverage was incomparable", async () => {
      // A mark with no figure beside it qualifies nothing.

      const { root } = await checkout();
      const reports = await directoryOf({
        [`lane-1/lcov/${COVERAGE_INCOMPARABLE_FILE}`]: "compile-cache: cold\n",
      });
      try {
        expect((await reportInto(root, reports)).records).toBe(0);
      } finally {
        await Deno.remove(reports, { recursive: true });
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("main()", () => {
    it("returns zero having published nothing where no lane reported", async () => {
      // The run this reports on has already decided whether it passed.
      // Coverage is a trend on the default branch, so however the
      // figures came out, and however few of them there are, this exits
      // zero.

      const summaryFile = await Deno.makeTempFile({ prefix: "step-summary-" });
      const before = Deno.env.get("GITHUB_STEP_SUMMARY");
      Deno.env.set("GITHUB_STEP_SUMMARY", summaryFile);
      try {
        using _log = stub(console, "log");
        const status = await main(["--reports", "/nonexistent-artifacts"], {
          repository: REPOSITORY,
          root: "/nonexistent-checkout",
          env: () => undefined,
        });
        expect(status).toBe(0);
        expect(await Deno.readTextFile(summaryFile)).toContain(
          "No lane reported coverage",
        );
      } finally {
        if (before === undefined) Deno.env.delete("GITHUB_STEP_SUMMARY");
        else Deno.env.set("GITHUB_STEP_SUMMARY", before);
        await Deno.remove(summaryFile);
      }
    });

    it("returns two for a command line it cannot read", async () => {
      using error = stub(console, "error");
      expect(
        await main(["--nonsense", "1"], {
          repository: REPOSITORY,
          root: "/nonexistent-checkout",
          env: () => undefined,
        }),
      )
        .toBe(2);
      expect(error.calls[0]?.args).toEqual([
        "usage: coverage-report [--reports <dir>]",
      ]);
    });
  });
});
