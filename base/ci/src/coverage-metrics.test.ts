import { assert, assertEquals, assertRejects, assertThrows } from "@std/assert";
import { expect } from "@std/expect";
import * as path from "@std/path";
import {
  collectFileCoverageDebt,
  collectGroupDebt,
  collectMeasuredSetDebt,
  collectSourceFiles,
  countUncoveredProfileLines,
  isCoverageIgnoredFile,
  main,
  parseLcov,
  readLcovReports,
  sourceFilesUnder,
  trackedSourceLineNumbers,
} from "./coverage-metrics.ts";
import { normalizeLcovInstancePaths } from "./write-coverage-lcov.ts";
import { coverageMetricForGroup } from "./ci-check-lib.ts";
import type { CoverageMember, CoverageSources } from "./repository.ts";
import { testRepository } from "./test-selection/testing.ts";
import { stub } from "@std/testing/mock";
import { describe, it, test } from "@commonfabric/test-support/test";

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
 * The coverage sources of the trees these tests build: the files anywhere
 * in the tree that `tracks()` accepts, grouped by the first two
 * directories of their path, read with the pattern runtime's records as an
 * instrumenting producer's, and owing their lines unless they opt out of
 * coverage.
 */
const SOURCES: CoverageSources = {
  roots: ["."],
  skippedDirectories: EXCLUDED_DIRECTORIES,
  tracks,
  group: (relativePath) =>
    relativePath.split("/").slice(0, -1).slice(0, 2).join("/") || undefined,
  instrumented: (testName) => testName.startsWith("pattern-runtime"),
  owes: (content) => !isCoverageIgnoredFile(content),
};

/** A repository whose coverage sources are {@linkcode SOURCES}. */
const REPOSITORY = testRepository({
  coverage: {
    members: () => Promise.resolve([]),
    excluded: new Map(),
    sources: SOURCES,
  },
});

/**
 * Runs {@linkcode main} over `args` for {@linkcode REPOSITORY}, and returns
 * the status it answered with and what it printed to standard output and
 * standard error.
 */
async function runMain(
  args: string[],
): Promise<{ code: number; stdout: string; stderr: string }> {
  const stdout: string[] = [];
  const stderr: string[] = [];
  const into = (lines: string[]) => (...data: unknown[]) => {
    lines.push(data.join(" "));
  };
  using _log = stub(console, "log", into(stdout));
  using _error = stub(console, "error", into(stderr));
  const code = await main(args, { repository: REPOSITORY });
  return { code, stdout: stdout.join("\n"), stderr: stderr.join("\n") };
}

/**
 * What the report `lcov` covers of the tree at `rootDir`, by
 * {@linkcode SOURCES}.
 */
function coverageOf(rootDir: string, lcov: string) {
  return parseLcov(lcov, rootDir, SOURCES.instrumented);
}

/**
 * The debt metrics of `lcov` over the tree at `rootDir`, by
 * {@linkcode SOURCES}.
 */
async function metricsOf(rootDir: string, lcov: string) {
  const debt = await collectGroupDebt({
    rootDir,
    coverage: coverageOf(rootDir, lcov),
    sources: SOURCES,
  });
  return [...debt].map(([group, uncoveredLines]) => ({
    name: coverageMetricForGroup(group),
    uncoveredLines,
  }));
}

/** A coverage member whose source is the directory of its name. */
function member(name: string): CoverageMember {
  return { name, scope: name, sources: [name] };
}

test("parseLcov accumulates hits per source line", () => {
  const coverage = parseLcov(
    [
      "SF:/repo/runtime/example/src/mod.ts",
      "DA:1,1",
      "DA:2,0",
      "DA:2,3",
      "DA:3,0",
      "end_of_record",
    ].join("\n"),
    "/elsewhere",
    SOURCES.instrumented,
  );

  const file = coverage.get("/repo/runtime/example/src/mod.ts");
  assertEquals(file?.lineHits.get(1), 1);
  assertEquals(file?.lineHits.get(2), 3);
  assertEquals(countUncoveredProfileLines(file!), 1);
});

test("parseLcov resolves a relative source path against the root it is given", () => {
  const coverage = parseLcov(
    "SF:runtime/example/src/mod.ts\nDA:1,1\nend_of_record",
    "/repo",
    SOURCES.instrumented,
  );

  assertEquals([...coverage.keys()], ["/repo/runtime/example/src/mod.ts"]);
});

test("parseLcov keys a relative path the way a relative root's source files are keyed", () => {
  const coverage = parseLcov(
    "SF:runtime/example/src/mod.ts\nDA:1,1\nend_of_record",
    "repo",
    SOURCES.instrumented,
  );

  assertEquals([...coverage.keys()], [
    path.join("repo", "runtime/example/src/mod.ts"),
  ]);
});

test("instance-suffix normalization merges records of the same physical file", () => {
  // Deno's coverage emits one record per module INSTANCE — the same file
  // appears plain and as `?testRun=<uuid>` once per cache-busting import.
  // The suffix is stripped at LCOV GENERATION (normalizeLcovInstancePaths,
  // applied by write-coverage-lcov.ts and the local lcovFromCoverageProfile
  // path) so every consumer sees one record set per physical file, and a
  // line counts covered when ANY instance executed it. Without this the debt
  // metric counted the same physical line once per instance that skipped it,
  // flapping with test order and punishing added tests (CT-1861).
  const normalized = normalizeLcovInstancePaths([
    "SF:/repo/runtime/example/src/mod.ts",
    "DA:1,1",
    "DA:2,0",
    "end_of_record",
    "SF:/repo/runtime/example/src/mod.ts?testRun=aaaa-1111",
    "DA:1,0",
    "DA:2,2",
    "DA:3,0",
    "end_of_record",
    "SF:/repo/runtime/example/src/mod.ts?testRun=bbbb-2222",
    "DA:3,0",
    "end_of_record",
  ].join("\n"));
  const coverage = parseLcov(normalized, "/repo", SOURCES.instrumented);

  assertEquals(coverage.size, 1);
  const file = coverage.get("/repo/runtime/example/src/mod.ts");
  // Line 1 covered by the plain instance, line 2 by testRun aaaa; line 3 by
  // neither — the ONLY genuinely uncovered line.
  assertEquals(file?.lineHits.get(1), 1);
  assertEquals(file?.lineHits.get(2), 2);
  assertEquals(file?.lineHits.get(3), 0);
  assertEquals(countUncoveredProfileLines(file!), 1);
});

test("trackedSourceLineNumbers skips every line of a block comment", () => {
  assertEquals(
    trackedSourceLineNumbers([
      "/* opening", // 1
      " * middle", // 2
      " */", // 3
      "/* inline */ const value = 1;", // 4
      "/* only a comment */", // 5
    ].join("\n")),
    [4],
  );
});

test("trackedSourceLineNumbers reports the executable line numbers", () => {
  assertEquals(
    trackedSourceLineNumbers([
      "", // 1
      "// comment", // 2
      "const value = 1;", // 3
      "/* block", // 4
      "comment */", // 5
      "export const next = value + 1;", // 6
      "const inline = 2; // comment", // 7
    ].join("\n")),
    [3, 6, 7],
  );
});

test("main scores the profiles a directory holds", async () => {
  // The profiles are generated by the Deno running this test, from the working
  // directory this test runs in, which is also the one reporting them: one
  // Deno version cannot read the transpiled sources another cached, and the
  // cache key covers the configuration in scope where a file was compiled.
  const rootDir = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "coverage-profile-dir-" }),
  );
  try {
    const sourceDir = path.join(rootDir, "runtime", "example", "src");
    await Deno.mkdir(sourceDir, { recursive: true });
    await Deno.writeTextFile(
      path.join(sourceDir, "mod.ts"),
      "export const add = (a: number, b: number): number => a + b;\n",
    );
    const testPath = path.join(rootDir, "sample.test.ts");
    await Deno.writeTextFile(
      testPath,
      [
        'import { add } from "./runtime/example/src/mod.ts";',
        'Deno.test("add", () => {',
        '  if (add(1, 2) !== 3) throw new Error("wrong");',
        "});",
        "",
      ].join("\n"),
    );
    const coverageProfileDir = path.join(rootDir, "raw");
    const generated = await new Deno.Command(Deno.execPath(), {
      args: [
        "test",
        "--no-check",
        "--no-lock",
        `--coverage=${coverageProfileDir}`,
        testPath,
      ],
      stdout: "null",
      stderr: "null",
    }).output();
    assert(generated.success, "generating the sample coverage profile failed");

    const run = await runMain([
      `--root=${rootDir}`,
      `--profile-dir=${coverageProfileDir}`,
    ]);
    expect(run.code).toBe(0);
    expect(JSON.parse(run.stdout).metrics).toEqual([
      { name: "coverage-debt: workspace uncovered lines", uncoveredLines: 0 },
      {
        name: "coverage-debt: runtime/example uncovered lines",
        uncoveredLines: 0,
      },
    ]);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

test("a file that opts out of coverage carries no debt", async () => {
  const rootDir = await Deno.makeTempDir({ prefix: "coverage-ignore-test-" });
  try {
    const writeSourceFile = async (relativePath: string, content: string) => {
      const fullPath = path.join(rootDir, ...relativePath.split("/"));
      await Deno.mkdir(path.dirname(fullPath), { recursive: true });
      await Deno.writeTextFile(fullPath, content);
    };

    // Opted out on the first line, which is where Deno reads the comment, with
    // a reason after the directive: no test loaded it, and it owes nothing.
    await writeSourceFile(
      "runtime/example/src/browser-only.js",
      [
        "// deno-coverage-ignore-file -- runs only in a browser",
        "// @ts-check",
        "export function browserOnly() {",
        "  return 1;",
        "}",
      ].join("\n"),
    );
    // Opted out on the line after a shebang, the other line Deno reads it
    // from.
    await writeSourceFile(
      "runtime/example/src/script.ts",
      [
        "#!/usr/bin/env -S deno run",
        "// deno-coverage-ignore-file",
        "export function script() {",
        "  return 1;",
        "}",
      ].join("\n"),
    );
    // The same comment on any later line is one Deno does not read, so the
    // file stays charged in full, as it would stay in Deno's report.
    await writeSourceFile(
      "runtime/example/src/late-comment.ts",
      [
        "// @ts-check",
        "// deno-coverage-ignore-file",
        "export function late() {",
        "  return 1;",
        "}",
      ].join("\n"),
    );

    const metrics = await metricsOf(rootDir, "");

    // Comment lines are not tracked, so the charged file owes its three lines
    // of code.
    expect(
      metrics.find((metric) =>
        metric.name === "coverage-debt: runtime/example uncovered lines"
      )?.uncoveredLines,
    ).toBe(3);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

test("integration pattern coverage feeds the debt metric", async () => {
  const rootDir = await Deno.makeTempDir({ prefix: "coverage-fold-test-" });
  try {
    const sourcePath = path.join(rootDir, "patterns/main.tsx");
    await Deno.mkdir(path.dirname(sourcePath), { recursive: true });
    await Deno.writeTextFile(
      sourcePath,
      [
        "export const a = 1;",
        "export const b = 2;",
        "export const c = 3;",
      ].join("\n"),
    );

    const metricFor = async (lcov: string) =>
      (await metricsOf(rootDir, lcov)).find(
        (metric) => metric.name === "coverage-debt: patterns uncovered lines",
      )?.uncoveredLines;

    // No record: every tracked line is uncovered.
    assertEquals(await metricFor(""), 3);

    // A record from the integration stream is scored like any other: its
    // covered lines leave the debt and its unhit lines stay in it. Nothing
    // tells it apart from the unit stream, so a line only an end-to-end flow
    // exercises lowers the gated number.
    assertEquals(
      await metricFor([
        "TN:pattern-runtime-integration",
        `SF:${sourcePath}`,
        "DA:1,1",
        "DA:2,0",
        "end_of_record",
      ].join("\n")),
      1,
    );
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

test("a statement Deno's coverage counts on fewer lines than the pattern instrumentation is charged by Deno's lines", async () => {
  // Lines 3 to 5 are one statement. Deno's coverage names lines 3 and 4 of
  // it and the instrumentation names all three. The pattern tests never
  // reach it, so the instrumentation's record has it unrun.
  const rootDir = await Deno.makeTempDir({ prefix: "coverage-join-test-" });
  try {
    const sourcePath = path.join(rootDir, "patterns/showcase/model.ts");
    await Deno.mkdir(path.dirname(sourcePath), { recursive: true });
    await Deno.writeTextFile(
      sourcePath,
      [
        "export function check(n: number): void {",
        "  if (n < 0) {",
        "    throw new RangeError(",
        "      `bad ${n}`,",
        "    );",
        "  }",
        "}",
      ].join("\n"),
    );
    const report = (throwHits: number) =>
      [
        "TN:pattern-runtime",
        `SF:${sourcePath}`,
        "DA:1,1",
        "DA:2,1",
        "DA:3,0",
        "DA:4,0",
        "DA:5,0",
        "DA:6,1",
        "DA:7,1",
        "end_of_record",
        `SF:${sourcePath}`,
        "DA:1,1",
        "DA:2,2",
        `DA:3,${throwHits}`,
        `DA:4,${throwHits}`,
        "DA:6,1",
        "DA:7,1",
        "end_of_record",
      ].join("\n");
    const groupDebt = async (lcov: string) =>
      (await metricsOf(rootDir, lcov)).find(
        (metric) =>
          metric.name === "coverage-debt: patterns/showcase uncovered lines",
      )?.uncoveredLines;
    const setDebt = async (lcov: string) =>
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: coverageOf(rootDir, lcov),
        member: "patterns",
        members: [member("patterns")],
        sources: SOURCES,
      })).uncoveredLines;

    // The Deno tests ran the statement, so no line of it is charged.
    expect(await groupDebt(report(1))).toBe(0);
    expect(await setDebt(report(1))).toBe(0);

    // No test ran it, so the lines Deno names for it are charged.
    expect(await groupDebt(report(0))).toBe(2);
    expect(await setDebt(report(0))).toBe(2);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});

/**
 * Runs `body` over a tree holding one file of `lines` statements under
 * each named member, and removes the tree afterwards.
 */
async function withMembers(
  members: readonly string[],
  body: (rootDir: string) => Promise<void>,
  lines = 4,
): Promise<void> {
  const rootDir = await Deno.makeTempDir({ prefix: "measured-set-" });
  for (const member of members) {
    const dir = path.join(rootDir, member, "src");
    await Deno.mkdir(dir, { recursive: true });
    await Deno.writeTextFile(
      path.join(dir, "main.ts"),
      `${
        Array.from({ length: lines }, (_, at) => `const v${at} = ${at};`)
          .join("\n")
      }\n`,
    );
  }
  try {
    await body(rootDir);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
}

/** An LCOV record covering the first `covered` lines of one file. */
function lcovFor(file: string, lines: number, covered: number): string {
  const records = Array.from(
    { length: lines },
    (_, at) => `DA:${at + 1},${at < covered ? 1 : 0}`,
  );
  return `SF:${file}\n${records.join("\n")}\nend_of_record\n`;
}

test("collectMeasuredSetDebt counts only the member's own lines", async () => {
  await withMembers([
    "runtime/bakery",
    "runtime/cellar",
  ], async (rootDir) => {
    const bakery = path.join(rootDir, "runtime/bakery/src/main.ts");
    const cellar = path.join(rootDir, "runtime/cellar/src/main.ts");
    // The set's tests covered lines in both members. Only the member the
    // set is scored over is counted, so what the tests reached elsewhere
    // cannot pay another set's debt down.
    const lcov = lcovFor(bakery, 4, 1) + lcovFor(cellar, 4, 4);
    // A test file of the member is not charged to it.
    await Deno.writeTextFile(
      path.join(rootDir, "runtime/bakery/src/main.test.ts"),
      "const untested = 1;\n",
    );
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: coverageOf(rootDir, lcov),
        member: "runtime/bakery",
        members: [member("runtime/bakery"), member("runtime/cellar")],
        sources: SOURCES,
      })).uncoveredLines,
      3,
    );
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: "runtime/cellar",
        members: [member("runtime/bakery"), member("runtime/cellar")],
        sources: SOURCES,
      })).uncoveredLines,
      4,
    );
  });
});

test("collectMeasuredSetDebt charges a nested member to itself", async () => {
  await withMembers([
    "runtime/bakery",
    "runtime/bakery/cellar",
  ], async (rootDir) => {
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: "runtime/bakery",
        members: [member("runtime/bakery"), member("runtime/bakery/cellar")],
        sources: SOURCES,
      })).uncoveredLines,
      4,
    );
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: "runtime/bakery/cellar",
        members: [member("runtime/bakery"), member("runtime/bakery/cellar")],
        sources: SOURCES,
      })).uncoveredLines,
      4,
    );
  });
});

test("collectMeasuredSetDebt gives a listed file to its member and not its directory's", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // A flat directory split between two members: one names the directory,
    // the other a file in it, and the deeper listing owns the file.
    await Deno.writeTextFile(
      path.join(rootDir, "runtime/bakery/src/oven.ts"),
      "const a = 1;\nconst b = 2;\n",
    );
    const members: CoverageMember[] = [
      { name: "bakery", scope: "bakery", sources: ["runtime/bakery/src"] },
      {
        name: "oven",
        scope: "bakery",
        sources: ["runtime/bakery/src/oven.ts"],
      },
    ];
    const score = async (name: string) =>
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: name,
        members,
        sources: SOURCES,
      })).uncoveredLines;
    expect(await score("bakery")).toBe(4);
    expect(await score("oven")).toBe(2);
    // With no member naming the file, the directory's member owns it.
    expect(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: "bakery",
        members: [members[0]!],
        sources: SOURCES,
      })).uncoveredLines,
    ).toBe(6);
  });
});

test("collectMeasuredSetDebt gives each file to the longest listed path holding it", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // A file under one member's deeper path and another's shallower one
    // belongs to whichever listed path is longest, so every file has
    // exactly one owner.
    const sub = path.join(rootDir, "runtime/bakery/src/sub");
    await Deno.mkdir(sub);
    await Deno.writeTextFile(path.join(sub, "x.ts"), "const x = 1;\n");
    await Deno.writeTextFile(
      path.join(sub, "y.ts"),
      "const y = 1;\nconst z = 2;\n",
    );
    const members: CoverageMember[] = [
      {
        name: "outer",
        scope: "bakery",
        sources: ["runtime/bakery", "runtime/bakery/src/sub/x.ts"],
      },
      { name: "inner", scope: "bakery", sources: ["runtime/bakery/src/sub"] },
    ];
    const score = async (name: string) =>
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: name,
        members,
        sources: SOURCES,
      })).uncoveredLines;
    expect(await score("outer")).toBe(5);
    expect(await score("inner")).toBe(2);
  });
});

test("collectMeasuredSetDebt gives the whole tree to a member listing it", async () => {
  await withMembers([
    "runtime/bakery",
    "runtime/cellar",
  ], async (rootDir) => {
    // `.` holds every file, so it owns those no deeper listing holds, and
    // one written `./` is the same path rather than a path holding none.
    for (const whole of [".", "./", ""]) {
      const members: CoverageMember[] = [
        { name: "everything", scope: "bakery", sources: [whole] },
        member("runtime/cellar"),
      ];
      const score = async (name: string) =>
        (await collectMeasuredSetDebt({
          rootDir,
          coverage: new Map(),
          member: name,
          members,
          sources: SOURCES,
        })).uncoveredLines;
      expect(await score("everything")).toBe(4);
      expect(await score("runtime/cellar")).toBe(4);
    }
    await assertRejects(
      () =>
        collectMeasuredSetDebt({
          rootDir,
          coverage: new Map(),
          member: "everything",
          members: [
            { name: "everything", scope: "bakery", sources: ["."] },
            { name: "all", scope: "bakery", sources: ["./"] },
          ],
          sources: SOURCES,
        }),
      Error,
      ". is listed by both everything and all",
    );
  });
});

test("collectMeasuredSetDebt refuses a path two members list", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // Charging the path's lines to both would count each line twice.
    const score = (other: string) =>
      collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: "runtime/bakery",
        members: [
          member("runtime/bakery"),
          { name: "twin", scope: "twin", sources: [other] },
        ],
        sources: SOURCES,
      });
    await expect(score("./runtime/bakery/")).rejects.toThrow(
      "runtime/bakery is listed by both runtime/bakery and twin",
    );
    expect((await score("runtime/bakery/src")).uncoveredLines).toBe(0);
  });
});

test("collectMeasuredSetDebt refuses a listed file its sources do not count", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // The member would otherwise score nothing uncovered over a file
    // nothing measures.
    await Deno.writeTextFile(
      path.join(rootDir, "runtime/bakery/src/main.test.ts"),
      "const untested = 1;\n",
    );
    const score = (listed: string) =>
      collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: "file",
        members: [{ name: "file", scope: "file", sources: [listed] }],
        sources: SOURCES,
      });
    await expect(score("runtime/bakery/src/main.test.ts")).rejects.toThrow(
      "runtime/bakery/src/main.test.ts is listed for the member file " +
        "and not counted",
    );
    expect((await score("runtime/bakery/src/main.ts")).uncoveredLines).toBe(4);
  });
});

test("collectMeasuredSetDebt charges a file no test loaded in full", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: "runtime/bakery",
        members: [member("runtime/bakery")],
        sources: SOURCES,
      })).uncoveredLines,
      4,
    );
  });
});

test("collectMeasuredSetDebt fails on a missing record where its sources say every file is reported", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // A producer that reports every file it measures leaves none out, so a
    // file missing from its report is an error rather than a debt.
    const strict: CoverageSources = {
      ...SOURCES,
      owes(_content, at) {
        throw new Error(`no record of ${at}`);
      },
    };
    const score = (lcov: string) =>
      collectMeasuredSetDebt({
        rootDir,
        coverage: coverageOf(rootDir, lcov),
        member: "runtime/bakery",
        members: [member("runtime/bakery")],
        sources: strict,
      });
    await expect(score("")).rejects.toThrow("no record of");
    const main = path.join(rootDir, "runtime/bakery/src/main.ts");
    expect((await score(lcovFor(main, 4, 3))).uncoveredLines).toBe(1);
  });
});

test("collectMeasuredSetDebt refuses a member with no tree", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // Scoring it as nothing uncovered would pass a gate over a name that
    // measures nothing, which a count of zero cannot be told apart from.
    await assertRejects(
      () =>
        collectMeasuredSetDebt({
          rootDir,
          coverage: new Map(),
          member: "runtime/nowhere",
          members: [member("runtime/bakery"), member("runtime/nowhere")],
          sources: SOURCES,
        }),
      Error,
      "no file or directory runtime/nowhere for the member runtime/nowhere",
    );
  });
});

test("collectMeasuredSetDebt refuses a member it is not given", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    const score = (name: string) =>
      collectMeasuredSetDebt({
        rootDir,
        coverage: new Map(),
        member: name,
        members: [member("runtime/bakery")],
        sources: SOURCES,
      });
    await assertRejects(
      () => score("runtime/pantry"),
      Error,
      "no coverage member named runtime/pantry",
    );
    expect((await score("runtime/bakery")).uncoveredLines).toBe(4);
  });
});

test("collectSourceFiles refuses a counted file its sources give no group", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // The fixture groups a file by the directories above it, so a file at
    // the root of the tree belongs to none.
    expect(
      (await collectSourceFiles(rootDir, SOURCES)).map((file) =>
        file.metricGroup
      ),
    ).toEqual(["runtime/bakery"]);
    await Deno.writeTextFile(path.join(rootDir, "loose.ts"), "const a = 1;\n");
    await expect(collectSourceFiles(rootDir, SOURCES)).rejects.toThrow(
      "loose.ts is counted and belongs to no group",
    );
  });
});

test("collectSourceFiles refuses a counted file its sources give the repository-wide group", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    const named = (group: string): CoverageSources => ({
      ...SOURCES,
      group: () => group,
    });
    expect(
      (await collectSourceFiles(rootDir, named("bakery"))).map((file) =>
        file.metricGroup
      ),
    ).toEqual(["bakery"]);
    await expect(collectSourceFiles(rootDir, named("workspace"))).rejects
      .toThrow(
        "is counted in the group `workspace`, which is the name of the " +
          "repository-wide figure",
      );
  });
});

test("collectSourceFiles enters no directory its sources skip", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    expect(
      (await collectSourceFiles(rootDir, SOURCES)).map((file) =>
        file.metricGroup
      ),
    ).toEqual(["runtime/bakery"]);
    expect(
      await collectSourceFiles(rootDir, {
        ...SOURCES,
        skippedDirectories: new Set(["bakery"]),
      }),
    ).toEqual([]);
  });
});

test("collectSourceFiles walks only the roots the tree holds, each file once", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // `runtime` lies under `.` as well, and `tasks` is a root the tree
    // lacks, which holds nothing rather than failing.
    const sources = { ...SOURCES, roots: [".", "runtime", "tasks"] };
    expect(
      (await collectSourceFiles(rootDir, sources)).map((file) =>
        file.relativePath
      ),
    ).toEqual(
      (await collectSourceFiles(rootDir, SOURCES)).map((file) =>
        file.relativePath
      ),
    );
    expect(
      await collectSourceFiles(rootDir, { ...SOURCES, roots: ["tasks"] }),
    ).toEqual([]);
  });
});

test("collectMeasuredSetDebt reads a record with no line as none at all", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    // Such a record says nothing about the file, so counting it as
    // measured would let the gate score a report that measured nothing.
    const bakery = path.join(rootDir, "runtime/bakery/src/main.ts");
    const measured = await collectMeasuredSetDebt({
      rootDir,
      coverage: coverageOf(rootDir, `SF:${bakery}\nend_of_record\n`),
      member: "runtime/bakery",
      members: [member("runtime/bakery")],
      sources: SOURCES,
    });
    assertEquals(measured.files, 0);
    assertEquals(measured.uncoveredLines, 4);
    // The group total reads it the same way.
    expect(
      await metricsOf(rootDir, `SF:${bakery}\nend_of_record\n`),
    ).toContainEqual({
      name: "coverage-debt: runtime/bakery uncovered lines",
      uncoveredLines: 4,
    });
  });
});

test("collectMeasuredSetDebt counts the files the report named", async () => {
  await withMembers(["runtime/bakery"], async (rootDir) => {
    const bakery = path.join(rootDir, "runtime/bakery/src/main.ts");
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: coverageOf(rootDir, lcovFor(bakery, 4, 1)),
        member: "runtime/bakery",
        members: [member("runtime/bakery")],
        sources: SOURCES,
      })).files,
      1,
    );
    // An empty report names none of them, which says the measurement
    // produced nothing rather than that it covered nothing.
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: coverageOf(rootDir, ""),
        member: "runtime/bakery",
        members: [member("runtime/bakery")],
        sources: SOURCES,
      })).files,
      0,
    );
  });
});

describe("readLcovReports()", () => {
  it("returns coverage that scores a set as the reports' concatenation does", async () => {
    // The reports divide one file's records between them, Deno's and the
    // instrumentation's, and one report holds two records of it, so a line
    // is covered here by a record in any of them.

    await withMembers([
      "runtime/bakery",
      "runtime/cellar",
    ], async (rootDir) => {
      const bakery = path.join(rootDir, "runtime/bakery/src/main.ts");
      const cellar = path.join(rootDir, "runtime/cellar/src/main.ts");
      const reports = [
        lcovFor(bakery, 4, 0) + lcovFor(cellar, 4, 2) + lcovFor(bakery, 4, 1),
        `TN:pattern-runtime\nSF:${bakery}\nDA:2,1\nDA:9,0\nend_of_record\n`,
        "",
        `SF:runtime/bakery/src/main.ts\nDA:1,0\nDA:4,3\nend_of_record\n`,
      ];
      const paths = await Promise.all(reports.map(async (report, at) => {
        const file = path.join(rootDir, `lane-${at}.lcov`);
        await Deno.writeTextFile(file, report);
        return file;
      }));
      const score = (coverage: ReturnType<typeof coverageOf>) =>
        collectMeasuredSetDebt({
          rootDir,
          coverage,
          member: "runtime/bakery",
          members: [member("runtime/bakery"), member("runtime/cellar")],
          sources: SOURCES,
        });
      const read = (paths: string[]) =>
        readLcovReports(paths, rootDir, SOURCES.instrumented);

      const separate = await score(await read(paths));
      expect(separate).toEqual({ uncoveredLines: 1, files: 1 });
      expect(separate).toEqual(
        await score(coverageOf(rootDir, reports.join(""))),
      );
      expect(await score(await read(paths.toReversed()))).toEqual(separate);
      // The first report alone leaves the lines the others cover uncovered.
      expect(await score(await read(paths.slice(0, 1))))
        .toEqual({ uncoveredLines: 3, files: 1 });
    });
  });

  it("throws where a report cannot be read", async () => {
    await withMembers(["runtime/bakery"], async (rootDir) => {
      const report = path.join(rootDir, "lane.lcov");
      await Deno.writeTextFile(report, "");
      const read = (paths: string[]) =>
        readLcovReports(paths, rootDir, SOURCES.instrumented);
      expect(await read([report])).toEqual(new Map());
      await expect(read([report, path.join(rootDir, "absent.lcov")])).rejects
        .toThrow(Deno.errors.NotFound);
    });
  });
});

test("a measured set and its source group are two readings of one report", async () => {
  await withMembers([
    "runtime/bakery",
    "runtime/cellar",
  ], async (rootDir) => {
    const bakery = path.join(rootDir, "runtime/bakery/src/main.ts");
    const lcov = lcovFor(bakery, 4, 2);
    // The group counts every member's lines the report speaks for; the set
    // counts one member's. Neither is the other, which is why they are
    // published under different names.
    const group = (await metricsOf(rootDir, lcov))
      .find((metric) => metric.name.includes("runtime/bakery"));
    assertEquals(group?.uncoveredLines, 2);
    assertEquals(
      (await collectMeasuredSetDebt({
        rootDir,
        coverage: coverageOf(rootDir, lcov),
        member: "runtime/cellar",
        members: [member("runtime/bakery"), member("runtime/cellar")],
        sources: SOURCES,
      })).uncoveredLines,
      4,
    );
  });
});

/**
 * Runs `body` over a tree holding a source file of each kind the debt
 * rules tell apart, with an LCOV report naming two of them, and removes
 * the tree afterwards.
 */
async function withScoredTree(
  body: (rootDir: string, lcov: string) => Promise<void>,
): Promise<void> {
  const rootDir = await Deno.makeTempDir({ prefix: "coverage-by-file-" });
  const write = async (relativePath: string, lines: string[]) => {
    const fullPath = path.join(rootDir, relativePath);
    await Deno.mkdir(path.dirname(fullPath), { recursive: true });
    await Deno.writeTextFile(fullPath, lines.join("\n"));
  };
  const statements = (count: number) =>
    Array.from({ length: count }, (_, at) => `export const v${at} = ${at};`);
  // Recorded, two of its four lines uncovered.
  await write("runtime/example/src/partly.ts", statements(4));
  // Recorded, every line covered.
  await write("runtime/example/src/covered.ts", statements(2));
  // No record and executable, so charged its three lines.
  await write("runtime/example/src/unloaded.ts", statements(3));
  // No record, but opted out of coverage.
  await write("runtime/example/src/browser.js", [
    "// deno-coverage-ignore-file",
    ...statements(5),
  ]);
  // A sibling whose name extends the example's, and a file in another
  // group, both with no record.
  await write("runtime/examples/src/mod.ts", statements(6));
  await write("tasks/tool.ts", statements(3));
  const lcov = [
    lcovFor("runtime/example/src/partly.ts", 4, 2),
    lcovFor("runtime/example/src/covered.ts", 2, 2),
  ].join("");
  try {
    await body(rootDir, lcov);
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
}

test("collectFileCoverageDebt charges each file by the rules the group totals use", async () => {
  await withScoredTree(async (rootDir, lcov) => {
    const coverage = parseLcov(lcov, rootDir, SOURCES.instrumented);
    const files = await collectFileCoverageDebt({
      sourceFiles: await collectSourceFiles(rootDir, SOURCES),
      coverage,
      sources: SOURCES,
    });
    expect(files).toEqual([
      {
        relativePath: "runtime/example/src/browser.js",
        metricGroup: "runtime/example",
        uncoveredLines: 0,
        hasRecord: false,
      },
      {
        relativePath: "runtime/example/src/covered.ts",
        metricGroup: "runtime/example",
        uncoveredLines: 0,
        hasRecord: true,
      },
      {
        relativePath: "runtime/example/src/partly.ts",
        metricGroup: "runtime/example",
        uncoveredLines: 2,
        hasRecord: true,
      },
      {
        relativePath: "runtime/example/src/unloaded.ts",
        metricGroup: "runtime/example",
        uncoveredLines: 3,
        hasRecord: false,
      },
      {
        relativePath: "runtime/examples/src/mod.ts",
        metricGroup: "runtime/examples",
        uncoveredLines: 6,
        hasRecord: false,
      },
      {
        relativePath: "tasks/tool.ts",
        metricGroup: "tasks",
        uncoveredLines: 3,
        hasRecord: false,
      },
    ]);
    expect(
      await metricsOf(rootDir, lcov),
    )
      .toEqual([
        {
          name: "coverage-debt: workspace uncovered lines",
          uncoveredLines: 14,
        },
        {
          name: "coverage-debt: runtime/example uncovered lines",
          uncoveredLines: 5,
        },
        {
          name: "coverage-debt: runtime/examples uncovered lines",
          uncoveredLines: 6,
        },
        { name: "coverage-debt: tasks uncovered lines", uncoveredLines: 3 },
      ]);
  });
});

test("sourceFilesUnder keeps only the files under a path", async () => {
  await withScoredTree(async (rootDir) => {
    const sourceFiles = await collectSourceFiles(rootDir, SOURCES);
    const pathsUnder = (under: string) =>
      sourceFilesUnder(rootDir, sourceFiles, under)
        .map((file) => file.relativePath);
    // A directory takes in what is below it and not a sibling whose name
    // merely starts the same way.
    const example = [
      "runtime/example/src/browser.js",
      "runtime/example/src/covered.ts",
      "runtime/example/src/partly.ts",
      "runtime/example/src/unloaded.ts",
    ];
    expect(pathsUnder("runtime/example")).toEqual(example);
    expect(pathsUnder("./runtime/example/")).toEqual(example);
    expect(pathsUnder("runtime//example")).toEqual(example);
    expect(pathsUnder(path.join(rootDir, "runtime/example")))
      .toEqual(example);
    expect(pathsUnder(".")).toEqual(
      sourceFiles.map((file) => file.relativePath),
    );
    expect(pathsUnder("runtime/examples")).toEqual([
      "runtime/examples/src/mod.ts",
    ]);
    expect(pathsUnder("runtime/example/src/partly.ts")).toEqual([
      "runtime/example/src/partly.ts",
    ]);
    for (const under of ["runtime/exam", "../runtime/example"]) {
      assertThrows(
        () => pathsUnder(under),
        Error,
        `no tracked source file under ${under}`,
      );
    }
  });
});

test("main lists the files that owe lines, largest first", async () => {
  await withScoredTree(async (rootDir, lcov) => {
    const lcovPath = path.join(rootDir, "combined.lcov");
    await Deno.writeTextFile(lcovPath, lcov);
    const args = [`--root=${rootDir}`, `--lcov=${lcovPath}`];
    // Files with equal counts come in path order.
    const listing = [
      "6\tno-record\truntime/examples/src/mod.ts",
      "3\tno-record\truntime/example/src/unloaded.ts",
      "3\tno-record\ttasks/tool.ts",
      "2\trecord\truntime/example/src/partly.ts",
    ].join("\n");
    expect(await runMain([...args, "--by-file"])).toEqual({
      code: 0,
      stdout: listing,
      stderr: "",
    });
    // A relative root names the same tree, including for a report that
    // names its files by absolute path.
    await Deno.writeTextFile(
      lcovPath,
      lcovFor(path.join(rootDir, "runtime/example/src/partly.ts"), 4, 2) +
        lcovFor(path.join(rootDir, "runtime/example/src/covered.ts"), 2, 2),
    );
    expect(
      (await runMain([
        `--root=${path.relative(Deno.cwd(), rootDir)}`,
        `--lcov=${lcovPath}`,
        "--by-file",
        "--under=runtime/example",
      ])).stdout,
    ).toBe(
      "3\tno-record\truntime/example/src/unloaded.ts\n" +
        "2\trecord\truntime/example/src/partly.ts",
    );
    await Deno.writeTextFile(lcovPath, lcov);
    expect(
      (await runMain([...args, "--by-file", "--under=runtime/example"]))
        .stdout,
    )
      .toBe([
        "3\tno-record\truntime/example/src/unloaded.ts",
        "2\trecord\truntime/example/src/partly.ts",
      ].join("\n"));
    expect(JSON.parse((await runMain(args)).stdout).metrics).toEqual(
      await metricsOf(rootDir, lcov),
    );
  });
});

test("main refuses arguments it cannot act on", async () => {
  const refusals: [string[], string][] = [
    [["--by-file"], "give one of --profile-dir and --lcov"],
    [
      ["--lcov=a.lcov", "--profile-dir=raw"],
      "give one of --profile-dir and --lcov",
    ],
    [["--lcov=a.lcov", "--under=runtime"], "--under needs --by-file"],
    [["--lcov=a.lcov", "--by-files"], "unknown argument --by-files"],
    [
      ["--lcov=a.lcov", "--by-file", "runtime/memory"],
      "unknown argument runtime/memory",
    ],
    [["--lcov=a.lcov", "--by-file", "--under="], "--under needs a value"],
    [["--lcov="], "--lcov needs a value"],
    [["--root=", "--lcov=a.lcov"], "--root needs a value"],
  ];
  for (const [args, message] of refusals) {
    const run = await runMain(args);
    expect(run.code).toBe(2);
    expect(run.stdout).toBe("");
    expect(run.stderr).toContain(message);
    expect(run.stderr).toContain("Usage: coverage-metrics");
  }
  await assertRejects(
    () => runMain(["--profile-dir=/no-such-coverage-profile"]),
    Error,
    "deno coverage failed",
  );
});

test("main refuses a report of nothing or of another tree's files", async () => {
  await withScoredTree(async (rootDir) => {
    const lcovPath = path.join(rootDir, "combined.lcov");
    const refuse = async (lcov: string) => {
      await Deno.writeTextFile(lcovPath, lcov);
      await assertRejects(
        () => runMain([`--root=${rootDir}`, `--lcov=${lcovPath}`, "--by-file"]),
        Error,
        "the report has no line of a tracked source file",
      );
    };
    await refuse("");
    await refuse(lcovFor("/elsewhere/runtime/example/src/partly.ts", 4, 2));
    // A record of a tracked file that names no line of it.
    await refuse("SF:runtime/example/src/partly.ts\nend_of_record\n");
    // A record only of a file the metric does not track.
    await refuse(lcovFor("runtime/example/src/partly.test.ts", 4, 2));
    // A record of a tracked path the tree does not hold, as a combined
    // report names its files relative to whatever root it is given.
    await refuse(lcovFor("runtime/elsewhere/src/mod.ts", 4, 2));
  });
});

test("main lists files with equal counts in code unit order", async () => {
  const rootDir = await Deno.makeTempDir({ prefix: "coverage-by-file-" });
  try {
    await Deno.mkdir(path.join(rootDir, "tasks"));
    for (const name of ["a.ts", "B.ts", "c.ts"]) {
      await Deno.writeTextFile(
        path.join(rootDir, "tasks", name),
        "export const v = 1;\n",
      );
    }
    const lcovPath = path.join(rootDir, "combined.lcov");
    await Deno.writeTextFile(lcovPath, lcovFor("tasks/c.ts", 1, 1));
    expect(
      (await runMain([`--root=${rootDir}`, `--lcov=${lcovPath}`, "--by-file"]))
        .stdout,
    ).toBe("1\tno-record\ttasks/B.ts\n1\tno-record\ttasks/a.ts");
  } finally {
    await Deno.remove(rootDir, { recursive: true });
  }
});
