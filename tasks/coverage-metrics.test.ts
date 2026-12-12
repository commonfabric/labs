/**
 * Covers what labs decides about coverage: which of its files the figures
 * count and charge, and its entry scripts for the coverage commands of
 * `@commonfabric/ci`, run as their own processes over this checkout. The
 * library's own tests use a repository of their own; these use this one.
 */

import { assertEquals } from "@std/assert";
import { expect } from "@std/expect";
import * as path from "@std/path";
import {
  PATTERN_COVERAGE_INTEGRATION_TEST_NAME,
  PATTERN_COVERAGE_MULTI_RUNTIME_TEST_NAME,
  PATTERN_COVERAGE_TEST_NAME,
  PatternCoverageCollector,
  patternCoverageReportToLcov,
} from "@commonfabric/runner";
import {
  collectGroupDebt,
  collectSourceFiles,
} from "@commonfabric/ci/coverage-metrics";
import {
  COVERAGE_REPORT_DIR,
  COVERAGE_REPORT_FILE,
} from "@commonfabric/ci/lane";
import { parseLcovReports } from "@commonfabric/ci/lcov";
import {
  measuredSetDirectory,
  measuredSets,
} from "@commonfabric/ci/coverage-gates";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import {
  coverageFiguresOf,
  readSpool,
} from "@commonfabric/test-support/records";
import { describe, it, test } from "@commonfabric/test-support/test";
import {
  coverageGroup,
  isPatternCoverageTestName,
  isTrackedSourcePath,
} from "./coverage-paths.ts";
import { LABS } from "./ci-repository.ts";
import { loadTopology } from "./test-topology.ts";

/** The root of this checkout. */
const ROOT = path.join(import.meta.dirname!, "..");

test("source inventory helpers group tracked files by package", () => {
  assertEquals(isTrackedSourcePath("runtime/runner/src/cell.ts"), true);
  assertEquals(
    isTrackedSourcePath("runtime/runner/test/cell.test.ts"),
    false,
  );
  assertEquals(isTrackedSourcePath("scripts/start-local-dev.sh"), false);
  assertEquals(isTrackedSourcePath("scripts/build.ts"), false);
  assertEquals(isTrackedSourcePath("runtime/runner/README.md"), false);
  assertEquals(isTrackedSourcePath("base/static/assets/app.js"), false);
  assertEquals(isTrackedSourcePath("base/static/src/app.js"), true);
  assertEquals(
    isTrackedSourcePath("base/static/deno-web-test.config.ts"),
    false,
  );
  assertEquals(isTrackedSourcePath("runtime/deno-web-test/config.ts"), true);
  assertEquals(
    isTrackedSourcePath("patterns/showcase/iframe-board/guest.js"),
    false,
  );
  assertEquals(
    isTrackedSourcePath("patterns/showcase/iframe-board/editor/guest.js"),
    false,
  );
  assertEquals(
    isTrackedSourcePath("patterns/showcase/iframe-board/guest.ts"),
    true,
  );
  assertEquals(
    isTrackedSourcePath("patterns/showcase/board/guest.js"),
    true,
  );
  assertEquals(
    isTrackedSourcePath("patterns/showcase/group/iframe-board/guest.js"),
    false,
  );
  assertEquals(
    isTrackedSourcePath("runtime/ui/iframe-board/guest.js"),
    true,
  );
  assertEquals(
    coverageGroup("runtime/runner/src/cell.ts"),
    "runtime/runner",
  );
  assertEquals(
    coverageGroup("runtime/runner/test/cell.test.ts"),
    "runtime/runner",
  );
  assertEquals(coverageGroup("tasks/coverage-check.ts"), "tasks");
  assertEquals(coverageGroup("runtime/runner/README.md"), undefined);
  assertEquals(coverageGroup("scripts/build.ts"), undefined);
});

test("isTrackedSourcePath counts source under a package or `tasks`, outside tests and generated trees", () => {
  const counted = [
    "runtime/a/mod.ts",
    "runtime/a/mod.tsx",
    "runtime/a/mod.js",
    "runtime/a/mod.jsx",
    "tasks/a.ts",
    "tasks/nested/deep/a.ts",
    "runtime/patterns-saves-backup/x.ts",
  ];
  const notCounted = [
    "docs/x.ts",
    "scripts/x.ts",
    "runtime/a/mod.test.ts",
    "runtime/a/mod.test.tsx",
    "runtime/a/mod.spec.ts",
    "runtime/a/mod.bench.ts",
    "runtime/a/mod.d.ts",
    "runtime/a/README.md",
    "runtime/a/mod.json",
    "runtime/a/test/helper.ts",
    "runtime/a/tests/helper.ts",
    "runtime/a/fixtures/x.ts",
    "runtime/a/integration/x.ts",
    "runtime/a/dist/x.ts",
    "runtime/a/build/x.ts",
    "runtime/a/coverage/x.ts",
    "runtime/a/.cache/x.ts",
    "runtime/a/node_modules/x/index.js",
    "runtime/generated-patterns/integration/x.ts",
    "patterns/dev/factory-outputs/x.ts",
    "base/static/assets/x.ts",
  ];
  expect(counted.filter((relativePath) => isTrackedSourcePath(relativePath)))
    .toEqual(counted);
  expect(
    notCounted.filter((relativePath) => isTrackedSourcePath(relativePath)),
  ).toEqual([]);
});

test("the coverage sources skip only directories below which no file counts", () => {
  const { skippedDirectories, tracks } = LABS.coverage.sources;
  expect(skippedDirectories.size).toBeGreaterThan(0);
  expect(
    [...skippedDirectories].filter((name) => tracks(`runtime/a/${name}/x.ts`)),
  ).toEqual([]);
  expect(tracks("runtime/a/src/x.ts")).toBe(true);
});

test("collectSourceFiles excludes generated and dependency directories", async () => {
  const rootDir = await Deno.makeTempDir({ prefix: "coverage-source-test-" });
  try {
    const writeSourceFile = async (relativePath: string) => {
      const fullPath = path.join(rootDir, ...relativePath.split("/"));
      await Deno.mkdir(path.dirname(fullPath), { recursive: true });
      await Deno.writeTextFile(fullPath, "export const value = 1;\n");
    };

    await writeSourceFile("runtime/example/src/mod.ts");
    await writeSourceFile("runtime/example/build/generated.ts");
    await writeSourceFile("runtime/example/node_modules/dep/index.ts");
    await writeSourceFile("runtime/example/coverage/report.ts");
    await writeSourceFile("runtime/example/src/test/helper.ts");
    await writeSourceFile("runtime/example/src/mod.test.ts");
    await writeSourceFile("runtime/example/src/notes.md");
    await writeSourceFile("scripts/build.ts");

    const files = await collectSourceFiles(rootDir, LABS.coverage.sources);
    assertEquals(
      files.map((file) => file.relativePath),
      ["runtime/example/src/mod.ts"],
    );
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

test("collectSourceFiles throws where a source root cannot be read, rather than counting it as absent", async () => {
  // A root whose path runs through a file is a root that exists in no
  // readable form, which is not the same as a root the checkout lacks.
  const rootDir = await Deno.makeTempFile({ prefix: "coverage-source-test-" });
  try {
    await expect(collectSourceFiles(rootDir, LABS.coverage.sources)).rejects
      .toThrow(
        Deno.errors.NotADirectory,
      );
  } finally {
    await Deno.remove(rootDir);
  }
});

test("a file that compiles to nothing carries no debt", async () => {
  const rootDir = await Deno.makeTempDir({ prefix: "coverage-types-test-" });
  try {
    const writeSourceFile = async (relativePath: string, content: string) => {
      const fullPath = path.join(rootDir, ...relativePath.split("/"));
      await Deno.mkdir(path.dirname(fullPath), { recursive: true });
      await Deno.writeTextFile(fullPath, content);
    };

    // Declarations only: no statement to run, so no test could cover a line of
    // it, and Deno's coverage reports no record for it either way.
    await writeSourceFile(
      "runtime/example/src/types.ts",
      [
        "export interface Shape {",
        "  sides: number;",
        "}",
        "export type Either = Shape | number;",
      ].join("\n"),
    );
    // Real code no test loaded: charged in full.
    await writeSourceFile(
      "runtime/example/src/untested.ts",
      ["export function untested() {", "  return 1;", "}"].join("\n"),
    );

    const debt = await collectGroupDebt({
      rootDir,
      coverage: new Map(),
      sources: LABS.coverage.sources,
    });

    expect(debt.get("runtime/example")).toBe(3);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

test("the script prints the files that owe lines, and fails on a usage error", async () => {
  // Labs' rules leave out a file that compiles to nothing, so the listing
  // names the file no test loaded and not the one holding only types.

  const rootDir = await Deno.makeTempDir({ prefix: "coverage-by-file-" });
  try {
    const write = async (relativePath: string, lines: string[]) => {
      const fullPath = path.join(rootDir, relativePath);
      await Deno.mkdir(path.dirname(fullPath), { recursive: true });
      await Deno.writeTextFile(fullPath, lines.join("\n"));
    };
    await write("runtime/example/src/partly.ts", [
      "export const a = 1;",
      "export const b = 2;",
    ]);
    await write("runtime/example/src/unloaded.ts", ["export const c = 3;"]);
    await write("runtime/example/src/types.ts", [
      "export interface Shape {",
      "  sides: number;",
      "}",
    ]);
    const lcovPath = path.join(rootDir, "combined.lcov");
    await Deno.writeTextFile(
      lcovPath,
      "SF:runtime/example/src/partly.ts\nDA:1,1\nDA:2,0\nend_of_record\n",
    );
    const run = (...args: string[]) =>
      new Deno.Command(Deno.execPath(), {
        args: [
          "run",
          "--frozen",
          "--allow-read",
          "--allow-run",
          "--allow-env",
          "--unstable-lazy-dynamic-imports",
          "tasks/ci.ts",
          "coverage-metrics",
          ...args,
        ],
        cwd: new URL("../", import.meta.url),
      }).output();
    const args = [`--root=${rootDir}`, `--lcov=${lcovPath}`, "--by-file"];
    const listed = await run(...args);
    expect(listed.code).toBe(0);
    expect(new TextDecoder().decode(listed.stdout)).toBe(
      "1\trecord\truntime/example/src/partly.ts\n" +
        "1\tno-record\truntime/example/src/unloaded.ts\n",
    );

    const refused = await run(...args, "--by-files");
    expect(refused.code).toBe(2);
    expect(new TextDecoder().decode(refused.stdout)).toBe("");
    expect(new TextDecoder().decode(refused.stderr))
      .toContain("unknown argument --by-files");
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

/**
 * Runs labs' `write-coverage-lcov` tool with the permissions a lane
 * grants it, through the lockfile-isolating helper.
 */
async function writeCoverageLcov(
  args: string[],
): Promise<{ code: number; stdout: string; stderr: string }> {
  const output = await runDenoCommandWithTemporaryLock({
    root: ROOT,
    args: (lockPath) => [
      "run",
      "--config",
      path.join(ROOT, "deno.jsonc"),
      "--lock",
      lockPath,
      "--allow-read",
      "--allow-write",
      "--allow-run",
      "--unstable-lazy-dynamic-imports",
      path.join(ROOT, "tasks/ci.ts"),
      "write-coverage-lcov",
      ...args,
    ],
  });
  return {
    code: output.code,
    stdout: new TextDecoder().decode(output.stdout),
    stderr: new TextDecoder().decode(output.stderr),
  };
}

test("the write-coverage-lcov tool exits 2 without arguments", async () => {
  const result = await writeCoverageLcov([]);
  expect(result.code).toBe(2);
  expect(result.stderr).toContain("Usage:");
});

test("the write-coverage-lcov tool fails when a file under `tasks` is left out of the report", async () => {
  // The file is one nothing has compiled, so `deno coverage` has no
  // transpiled form of it and drops it from the report. Under `tasks` it
  // is one this repository's figures count, and its loss fails the
  // conversion; the same file outside the repository costs nothing. Its
  // name is one `.gitignore` covers.

  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  const name = `.write-lcov-uncompiled.${Deno.pid}.${crypto.randomUUID()}.ts`;
  const inside = path.join(ROOT, "tasks", name);
  const outside = path.join(root, name);
  try {
    const convert = async (dropped: string) => {
      await Deno.writeTextFile(
        dropped,
        "export const double = (n: number): number => n * 2;\n",
      );
      const profiles = path.join(root, "raw");
      await Deno.mkdir(profiles, { recursive: true });
      await Deno.writeTextFile(
        path.join(profiles, "dropped.json"),
        JSON.stringify({
          scriptId: "9001",
          url: path.toFileUrl(dropped).href,
          functions: [{
            functionName: "",
            ranges: [{ startOffset: 0, endOffset: 1, count: 1 }],
            isBlockCoverage: true,
          }],
        }),
      );
      return await writeCoverageLcov([profiles, path.join(root, "out.lcov")]);
    };

    const lost = await convert(inside);
    expect(lost.code).toBe(1);
    expect(lost.stderr).toContain("tracked file(s) out of");
    expect(lost.stderr).toContain(name);

    const elsewhere = await convert(outside);
    expect(elsewhere.code).toBe(0);
    expect(elsewhere.stderr).not.toContain("tracked file(s) out of");
  } finally {
    await Deno.remove(inside).catch((error) => {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    });
    await Deno.remove(root, { recursive: true });
  }
});

describe("lcov", () => {
  describe("parseLcovReports()", () => {
    /**
     * A record from Deno's coverage of a statement on lines 3 to 5 that
     * ends with a closing `);` on line 5, which Deno's coverage does not
     * name.
     */
    function denoRecord(hits: number): string {
      return ["SF:/repo/a.ts", `DA:3,${hits}`, `DA:4,${hits}`, "end_of_record"]
        .join("\n");
    }

    it("reads the records the runner's pattern-coverage writer produces as the instrumentation's", () => {
      // The writer and this reader live in different packages, so this
      // drives one with the other, under every test name the runner writes.

      const collector = new PatternCoverageCollector();
      collector.registerSpan({
        fileName: "/repo/a.ts",
        id: 1,
        kind: "runtime",
        startLine: 3,
        endLine: 5,
        startColumn: 5,
        endColumn: 7,
      });
      for (
        const testName of [
          PATTERN_COVERAGE_TEST_NAME,
          PATTERN_COVERAGE_INTEGRATION_TEST_NAME,
          PATTERN_COVERAGE_MULTI_RUNTIME_TEST_NAME,
        ] as const
      ) {
        const pattern = patternCoverageReportToLcov(
          collector.report(),
          testName,
        );
        expect(pattern).toContain("DA:5,0");
        expect(isPatternCoverageTestName(testName)).toBe(true);

        const files = parseLcovReports([pattern, denoRecord(1)], {
          instrumented: isPatternCoverageTestName,
        });

        expect([...files.get("/repo/a.ts")!.lineHits]).toEqual([
          [3, 1],
          [4, 1],
        ]);
      }
      expect(isPatternCoverageTestName("pattern-runtimes")).toBe(false);
      expect(isPatternCoverageTestName("")).toBe(false);
    });
  });
});

describe("coverage-gate", () => {
  describe("the script run as its own process", () => {
    /**
     * Runs the script from this checkout with `args`, allowed no network,
     * and returns its status, what it wrote to standard error, and the job
     * summary it left, or undefined where it left none.
     */
    async function script(args: readonly string[]): Promise<{
      code: number;
      stderr: string;
      summary: string | undefined;
    }> {
      const dir = await Deno.makeTempDir({ prefix: "coverage-gate-cli-" });
      const summaryPath = path.join(dir, "summary.md");
      try {
        const output = await runDenoCommandWithTemporaryLock({
          root: ROOT,
          args: (lockPath) => [
            "run",
            "--config",
            path.join(ROOT, "deno.jsonc"),
            "--lock",
            lockPath,
            "--no-prompt",
            "--allow-read",
            "--allow-env",
            "--allow-run=git",
            `--allow-write=${summaryPath}`,
            "--unstable-lazy-dynamic-imports",
            path.join(ROOT, "tasks/ci.ts"),
            "coverage-gate",
            ...args,
          ],
          env: { GITHUB_STEP_SUMMARY: summaryPath },
        });
        let summary: string | undefined;
        try {
          summary = await Deno.readTextFile(summaryPath);
        } catch (error) {
          if (!(error instanceof Deno.errors.NotFound)) throw error;
        }
        return {
          code: output.code,
          stderr: new TextDecoder().decode(output.stderr),
          summary,
        };
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    }

    it("exits 2 with its usage for a command line it cannot read", async () => {
      const { code, stderr, summary } = await script([]);
      expect(code).toBe(2);
      expect(stderr).toContain("usage: coverage-gate --count <json>");
      expect(summary).toBeUndefined();
    });

    it("fails a pull request whose manifest store it cannot reach", async () => {
      // Without network access the default store's listing is refused, so
      // the plan the lanes packed cannot be reconstructed.
      const { code, stderr, summary } = await script([
        "--count",
        JSON.stringify({
          linux: {
            of: 1,
            args: ["--base", "HEAD", "--scale", "1"],
          },
        }),
      ]);
      expect(code).toBe(1);
      expect(stderr).not.toContain("usage:");
      expect(summary).toContain("## Coverage gate");
      expect(summary).toContain("The manifest store could not be read");
      expect(summary).toContain("net access");
    });
  });
});

describe("coverage-report", () => {
  /** The coverage member the command's tests write a set report for. */
  const MEMBER = "base/json";

  /** The suite whose units measure that member. */
  const SUITE = "workspace-unit";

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
   * Where a lane writes `MEMBER`'s set report, under the artifact named,
   * as this repository's topology says.
   */
  async function reportPathIn(lane: string): Promise<string> {
    const ref = measuredSets(await loadTopology(ROOT))
      .find((candidate) =>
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
   * A report holding a record for every file this repository's figures
   * charge, each with one line covered and one line not.
   *
   * Scoring compiles a counted file the report holds no record for, unless
   * the file opts out of coverage, to learn whether it holds any code, and
   * this repository has thousands of them. A report naming every one of
   * them leaves none to compile.
   */
  async function everyFileReport(): Promise<string> {
    return (await collectSourceFiles(ROOT, LABS.coverage.sources))
      .map((file) => `SF:${file.absolutePath}\nDA:1,1\nDA:2,0\nend_of_record\n`)
      .join("");
  }

  describe("the command", () => {
    /**
     * Runs the script as its own process in the repository with `args`,
     * `spool` as the run's spool and `summary` as the step summary, and
     * returns its exit status and what it wrote to standard error.
     */
    async function runScript(
      args: string[],
      spool: string,
      summary: string,
    ): Promise<{ code: number; stderr: string }> {
      const output = await runDenoCommandWithTemporaryLock({
        root: ROOT,
        args: (lockPath) => [
          "run",
          "--config",
          path.join(ROOT, "deno.jsonc"),
          "--lock",
          lockPath,
          "-A",
          "--unstable-lazy-dynamic-imports",
          path.join(ROOT, "tasks/ci.ts"),
          "coverage-report",
          ...args,
        ],
        env: { CF_TEST_RECORDS_DIR: spool, GITHUB_STEP_SUMMARY: summary },
      });
      return {
        code: output.code,
        stderr: new TextDecoder().decode(output.stderr),
      };
    }

    it("records the figures into the spool its environment names", async () => {
      const reports = await directoryOf({
        [await reportPathIn("lane-1")]: await everyFileReport(),
      });
      const spool = await Deno.makeTempDir({ prefix: "coverage-spool-" });
      const summary = await Deno.makeTempFile({ prefix: "step-summary-" });
      try {
        const run = await runScript(["--reports", reports], spool, summary);
        expect(run.code).toBe(0);
        const figures = coverageFiguresOf((await readSpool(spool)).records);
        expect([...figures.sets.keys()]).toEqual([`${SUITE}/${MEMBER}`]);
        expect(figures.groups.get("workspace")).toBe(
          (await collectSourceFiles(ROOT, LABS.coverage.sources)).length,
        );
        expect(await Deno.readTextFile(summary)).toContain("uncovered lines");
      } finally {
        await Deno.remove(reports, { recursive: true });
        await Deno.remove(spool, { recursive: true });
        await Deno.remove(summary);
      }
    });

    it("exits two, recording nothing, for a command line it cannot read", async () => {
      const spool = await Deno.makeTempDir({ prefix: "coverage-spool-" });
      const summary = await Deno.makeTempFile({ prefix: "step-summary-" });
      try {
        const run = await runScript(["--nonsense", "1"], spool, summary);
        expect(run.code).toBe(2);
        expect(run.stderr).toContain("usage: coverage-report");
        expect((await readSpool(spool)).records).toEqual([]);
        expect(await Deno.readTextFile(summary)).toBe("");
      } finally {
        await Deno.remove(spool, { recursive: true });
        await Deno.remove(summary);
      }
    });
  });
});
