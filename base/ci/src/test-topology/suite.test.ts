import { shuffleFlag, shuffleSeed } from "@commonfabric/test-support/shuffle";
import { expect } from "@std/expect";
import {
  parseSkipList,
  SKIP_LIST_VARIABLE,
} from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import {
  commandSuite,
  coverageMemberDirectory,
  denoTestCommand,
  entryNames,
  fileSuite,
  type Invocation,
  pathSuite,
  reachedByChange,
  type Suite,
  unavailableFrom,
  unavailableUnits,
  writeBatchSkipList,
} from "./suite.ts";

/** A suite over two packages, one of which skips a leaf. */
function twoParts() {
  return fileSuite({
    id: "package-integration-on",
    variant: "server-execution",
    needs: ["deno"],
    parts: [
      {
        packageDir: "runtime/oven",
        flags: ["-A"],
        env: { HEADLESS: "1" },
        records: { kind: "integration", scope: "oven" },
        files: ["runtime/oven/integration/bake.test.ts"],
        unavailable: [{
          unit: "runtime/oven/integration/bake.test.ts",
          leafName: "bakes > slowly",
          reason: "the surface that step exercises has not landed",
        }],
      },
      {
        packageDir: "runtime/mill",
        flags: ["-A"],
        records: { kind: "integration", scope: "mill" },
        files: ["runtime/mill/integration/grind.test.ts"],
      },
    ],
  });
}

describe("reading a configuration's skip registry", () => {
  it("takes a whole-file entry out and leaves a step entry's file in", () => {
    const { excluded, unavailable } = unavailableFrom(
      [
        { file: "a.test.ts", phase: "phase-3", reason: "not landed" },
        {
          file: "b.test.ts",
          step: "bakes > slowly",
          phase: "phase-4",
          reason: "that step is not landed",
        },
      ],
      "runtime/oven",
      { kind: "integration", scope: "oven" },
    );
    expect([...excluded]).toEqual(["runtime/oven/a.test.ts"]);
    expect(unavailable.map((entry) => entry.leafName)).toEqual([
      undefined,
      "bakes > slowly",
    ]);
    expect(unavailable[0]!.phase).toBe("phase-3");
  });

  it("tells a unit that does not run from a leaf that does not", () => {
    const suite = twoParts();
    // Every other identity in that file still runs, so the file is a
    // unit and only the leaf is unavailable.
    expect([...unavailableUnits(suite)]).toEqual([]);
    expect(suite.unavailable.map(({ unit, leafName }) => [unit, leafName]))
      .toEqual([["runtime/oven/integration/bake.test.ts", "bakes > slowly"]]);
  });
});

describe("a suite of deno test files over several packages", () => {
  const context = { root: "/repo", outputDir: "/out", spoolDir: "/spool" };

  it("runs one invocation per package, each recorded under its own scope", async () => {
    // A real directory, because the leaf this configuration skips means
    // there is a skip list to write.
    const outputDir = await Deno.makeTempDir({ prefix: "file-suite-" });
    const made = await twoParts().command([
      { unit: "runtime/oven/integration/bake.test.ts", skip: [] },
      { unit: "runtime/mill/integration/grind.test.ts", skip: [] },
    ], { ...context, outputDir });
    expect(made.map((i) => i.cwd)).toEqual([
      "/repo/runtime/oven",
      "/repo/runtime/mill",
    ]);
    expect(made.map((i) => i.results?.scope)).toEqual(["oven", "mill"]);
    expect(made[0]!.env?.HEADLESS).toBe("1");
    await Deno.remove(outputDir, { recursive: true });
  });

  it("skips a leaf its configuration declares unavailable", async () => {
    // The declaration is what stops the leaf running, rather than the
    // test file remembering to guard itself.
    const outputDir = await Deno.makeTempDir({ prefix: "file-suite-" });
    const [invocation] = await twoParts().command(
      [{ unit: "runtime/oven/integration/bake.test.ts", skip: [] }],
      { ...context, outputDir },
    );
    const listed = invocation!.env?.[SKIP_LIST_VARIABLE];
    expect(listed).toBeDefined();
    expect(JSON.parse(await Deno.readTextFile(listed!))).toEqual({
      "runtime/oven/integration/bake.test.ts": ["bakes > slowly"],
    });
    await Deno.remove(outputDir, { recursive: true });
  });

  it("writes the runner's own names in the skip list of a suite whose names its files qualify", async () => {
    // The identities hold the file, and the runner reading the list knows
    // each test by the rest of its name, a leaf its registry declares
    // unavailable included.
    const outputDir = await Deno.makeTempDir({ prefix: "file-suite-" });
    const unit = "tools/test/parse.test.ts";
    const registry = [{
      file: "test/parse.test.ts",
      step: "parse > slowly",
      reason: "the parser it needs has not landed",
    }];
    const suiteRecording = (qualifying: { qualifiedByFile?: boolean }) => {
      const records = { kind: "unit", scope: "tools", ...qualifying };
      return fileSuite({
        id: "tools",
        needs: ["deno"],
        parts: [{
          packageDir: "tools",
          flags: [],
          records,
          files: [unit],
          unavailable: unavailableFrom(registry, "tools", records).unavailable,
        }],
      });
    };
    const qualified = suiteRecording({ qualifiedByFile: true });
    expect(qualified.unavailable.map(({ leafName }) => leafName)).toEqual([
      `${unit}::parse > slowly`,
    ]);
    const [invocation] = await qualified.command(
      [{ unit, skip: [`${unit}::parse > empty`] }],
      { ...context, outputDir },
    );
    expect(invocation!.results?.qualifiedByFile).toBe(true);
    expect(
      parseSkipList(
        await Deno.readTextFile(invocation!.env![SKIP_LIST_VARIABLE]!),
      ),
    ).toEqual({ [unit]: ["parse > empty", "parse > slowly"] });
    // A name the file does not qualify is no identity of the unit's.
    await expect(
      qualified.command(
        [{ unit, skip: ["parse > empty"] }],
        { ...context, outputDir },
      ),
    ).rejects.toThrow("is not qualified by");
    // Unqualified, the names go into the list as the plan and the registry
    // gave them.
    const [plain] = await suiteRecording({}).command(
      [{ unit, skip: ["parse > empty"] }],
      { ...context, outputDir },
    );
    expect(
      parseSkipList(await Deno.readTextFile(plain!.env![SKIP_LIST_VARIABLE]!)),
    ).toEqual({ [unit]: ["parse > empty", "parse > slowly"] });
    await Deno.remove(outputDir, { recursive: true });
  });

  it("recognizes a record only under its own scope and variant", () => {
    const suite = twoParts();
    const file = "runtime/oven/integration/bake.test.ts";
    expect(
      suite.locate({
        test: {
          k: "integration",
          s: "oven",
          n: "bakes",
          v: "server-execution",
        },
        file,
      }),
    ).toEqual({ level: "unit", unit: file });
    // The right variant but the wrong scope for the part holding it.
    expect(
      suite.locate({
        test: {
          k: "integration",
          s: "mill",
          n: "bakes",
          v: "server-execution",
        },
        file,
      }),
    ).toBeUndefined();
    // The right scope but no variant, which belongs to the default suite.
    expect(
      suite.locate({ test: { k: "integration", s: "oven", n: "bakes" }, file }),
    ).toBeUndefined();
  });

  it("grants the batch's spool to a part that cannot already write it", async () => {
    // Each test file the invocation runs writes its results there.

    const narrow = fileSuite({
      id: "narrow",
      needs: ["deno"],
      parts: [{
        packageDir: "runtime/oven",
        flags: ["--allow-read", "--allow-write=/tmp"],
        records: { kind: "unit", scope: "oven" },
        files: ["runtime/oven/a.test.ts"],
      }],
    });
    const [invocation] = await narrow.command(
      [{ unit: "runtime/oven/a.test.ts", skip: [] }],
      context,
    );
    expect(invocation!.command).toContain("--allow-write=/spool");
  });

  it("grants nothing to a part that already writes anywhere", async () => {
    // This one runs under `-A`, which Deno refuses to take beside an
    // `--allow-write` path list at all, ending the run before it starts.
    const [blanket] = await twoParts().command(
      [{ unit: "runtime/mill/integration/grind.test.ts", skip: [] }],
      context,
    );
    expect(blanket!.command).not.toContain("--allow-write=/spool");
    expect(blanket!.command).toContain("-A");
  });

  it("grants a part that reads nothing the spool to write and nothing to read", async () => {
    // A test file finds its own repository-relative name without reading
    // anything, so a part with no skip list needs no read granted.

    const unreadable = fileSuite({
      id: "unreadable",
      needs: ["deno"],
      parts: [{
        packageDir: "runtime/oven",
        flags: ["--no-check", "--allow-env", "--allow-run", "--allow-net"],
        records: { kind: "integration", scope: "oven" },
        files: ["runtime/oven/a.test.ts"],
      }],
    });
    const [invocation] = await unreadable.command(
      [{ unit: "runtime/oven/a.test.ts", skip: [] }],
      context,
    );
    expect(invocation!.command).toContain("--allow-write=/spool");
    expect(
      invocation!.command.filter((word) => word.startsWith("--allow-read")),
    ).toEqual([]);
  });

  it("hands the run's seed to every `deno test` it builds", async () => {
    const [invocation] = await twoParts().command(
      [{ unit: "runtime/mill/integration/grind.test.ts", skip: [] }],
      context,
    );
    expect(invocation!.command).toContain(shuffleFlag(shuffleSeed()));
  });

  /** A part whose flags say three things about checking. */
  function checking() {
    return fileSuite({
      id: "checking",
      needs: ["deno"],
      parts: [{
        packageDir: "runtime/mill",
        flags: ["--check=all", "-A", "--no-check=remote"],
        records: { kind: "unit", scope: "mill" },
        files: ["runtime/mill/grind.test.ts"],
      }],
    });
  }

  /** What a suite's command says about checking, for its one file. */
  async function checkFlags(
    suite: Suite,
    unit: string,
  ): Promise<string[]> {
    const [invocation] = await suite.command([{ unit, skip: [] }], context);
    expect(invocation!.command).toContain("-A");
    return invocation!.command.filter((word) => /^--(no-)?check/.test(word));
  }

  it("replaces whatever a part says about checking with `--no-check`", async () => {
    expect(await checkFlags(checking(), "runtime/mill/grind.test.ts"))
      .toEqual(["--no-check"]);
    expect(
      await checkFlags(twoParts(), "runtime/mill/integration/grind.test.ts"),
    ).toEqual(["--no-check"]);
  });

  it("builds nothing for a unit it does not hold", async () => {
    expect(await twoParts().command([{ unit: "elsewhere", skip: [] }], context))
      .toEqual([]);
  });

  it("tells its runner the member's coverage directory through the variable it names", async () => {
    const reporting = fileSuite({
      id: "reporting",
      needs: ["deno"],
      lcovVariable: "OVEN_LCOV_DIR",
      parts: [{
        packageDir: "runtime/oven",
        flags: ["-A"],
        records: { kind: "unit", scope: "oven" },
        files: ["runtime/oven/a.test.ts"],
      }],
    });
    const requests = [{ unit: "runtime/oven/a.test.ts", skip: [] }];
    const [handed] = await reporting.command(requests, {
      ...context,
      coverageDir: "/cov/reporting",
    });
    // Its reports go beside the profiles of the member they measure.
    expect(handed!.env?.OVEN_LCOV_DIR).toBe("/cov/reporting/runtime__oven");
    expect(handed!.env?.DENO_COVERAGE_DIR).toBe("/cov/reporting/runtime__oven");
    // A run that measures nothing, or not this member, names no directory.
    const [unasked] = await reporting.command(requests, context);
    expect(unasked!.env).not.toHaveProperty("OVEN_LCOV_DIR");
    const [elsewhere] = await reporting.command(requests, {
      ...context,
      coverageDir: "/cov/reporting",
      measuredMembers: new Set(["runtime/mill"]),
    });
    expect(elsewhere!.env).not.toHaveProperty("OVEN_LCOV_DIR");
    // A runner that writes no reports of its own is told nothing more.
    const [silent] = await twoParts().command(
      [{ unit: "runtime/mill/integration/grind.test.ts", skip: [] }],
      { ...context, coverageDir: "/cov/package" },
    );
    expect(Object.keys(silent!.env ?? {})).not.toContain("OVEN_LCOV_DIR");
  });
});

describe("the parts of a suite that answer no", () => {
  it("holds no leaf for a configuration that skips whole files only", async () => {
    const whole = fileSuite({
      id: "whole",
      needs: ["deno"],
      parts: [{
        packageDir: "runtime/oven",
        flags: ["-A"],
        records: { kind: "unit", scope: "oven" },
        files: ["runtime/oven/b.test.ts"],
        unavailable: [{ unit: "runtime/oven/a.test.ts", reason: "not landed" }],
      }],
    });
    expect([...unavailableUnits(whole)]).toEqual(["runtime/oven/a.test.ts"]);
    // No leaf to skip, so the invocation is handed no skip list.
    const [invocation] = await whole.command(
      [{ unit: "runtime/oven/b.test.ts", skip: [] }],
      { root: "/repo", outputDir: "/out", spoolDir: "/spool" },
    );
    expect(invocation!.env).not.toHaveProperty(SKIP_LIST_VARIABLE);
  });

  it("writes no skip list where nothing inside a unit is skipped", async () => {
    // The absence of the file is what tells the invocation to run
    // everything, so writing an empty one would be a different
    // instruction.

    const outputDir = await Deno.makeTempDir({ prefix: "skip-" });
    try {
      const context = { root: "/repo", outputDir, spoolDir: "/spool" };
      const skipList = await writeBatchSkipList(context, "oven", {});
      expect(skipList).toEqual({ env: {} });
      expect(await Array.fromAsync(Deno.readDir(outputDir))).toEqual([]);
      expect(
        denoTestCommand(
          ["--allow-env"],
          context,
          [],
        )
          .filter((word) => word.startsWith("--allow-read")),
      ).toEqual([]);
    } finally {
      await Deno.remove(outputDir, { recursive: true });
    }
  });

  it("names a skip list it writes and grants the invocation its read", async () => {
    const outputDir = await Deno.makeTempDir({ prefix: "skip-" });
    try {
      const context = { root: "/repo", outputDir, spoolDir: "/spool" };
      const skips = { "runtime/oven/a.test.ts": ["bakes"] };
      const skipList = await writeBatchSkipList(context, "oven", skips);
      const written = `${outputDir}/oven.skip.json`;
      expect(skipList).toEqual({
        path: written,
        env: { [SKIP_LIST_VARIABLE]: written },
      });
      expect(parseSkipList(await Deno.readTextFile(written))).toEqual(skips);
      expect(
        denoTestCommand(
          ["--allow-env"],
          context,
          [],
          written,
        ),
      ).toContain(`--allow-read=${written}`);
    } finally {
      await Deno.remove(outputDir, { recursive: true });
    }
  });

  it("declines a record whose kind is not the part's own", () => {
    // A part is a kind and a scope together: a `browser` record under a
    // scope some part covers still belongs to whatever suite runs the
    // browser half, not to this one.
    const suite = twoParts();
    expect(
      suite.locate({
        test: { k: "browser", s: "oven", n: "bakes", v: "server-execution" },
        file: "runtime/oven/integration/bake.test.ts",
      }),
    ).toBeUndefined();
  });
});

describe("grouping a batch across the packages it spans", () => {
  it("puts two files of one package in one invocation", async () => {
    // The second file of a package joins the invocation the first
    // opened rather than starting another, because the package's
    // startup is what an invocation costs.
    const suite = fileSuite({
      id: "package-integration",
      needs: ["deno"],
      parts: [{
        packageDir: "runtime/oven",
        flags: ["-A"],
        records: { kind: "integration", scope: "oven" },
        files: ["runtime/oven/a.test.ts", "runtime/oven/b.test.ts"],
      }],
    });
    const made = await suite.command([
      { unit: "runtime/oven/a.test.ts", skip: [] },
      { unit: "runtime/oven/b.test.ts", skip: [] },
    ], { root: "/repo", outputDir: "/out", spoolDir: "/spool" });
    expect(made.length).toBe(1);
    expect(made[0]!.command.filter((arg) => arg.endsWith(".test.ts")))
      .toEqual(["a.test.ts", "b.test.ts"]);
  });
});

describe("two parts of one suite under one scope", () => {
  it("gives a record to the part whose kind it carries", () => {
    // A package can record under more than one kind — its Deno tests
    // and its browser tests — and the parts are told apart by kind as
    // well as by scope, so a record goes to the one that produced it.
    const suite = fileSuite({
      id: "workspace-unit",
      needs: ["deno"],
      parts: [
        {
          packageDir: "runtime/oven",
          flags: [],
          records: { kind: "unit", scope: "oven" },
          files: ["runtime/oven/a.test.ts"],
        },
        {
          packageDir: "runtime/oven",
          flags: [],
          records: { kind: "browser", scope: "oven" },
          files: ["runtime/oven/b.test.ts"],
        },
      ],
    });
    expect(
      suite.locate({
        test: { k: "browser", s: "oven", n: "heats" },
        file: "runtime/oven/b.test.ts",
      }),
    ).toEqual({ level: "unit", unit: "runtime/oven/b.test.ts" });
    // The same file under the other kind belongs to neither: the part
    // that holds it records under `browser`.
    expect(
      suite.locate({
        test: { k: "unit", s: "oven", n: "heats" },
        file: "runtime/oven/b.test.ts",
      }),
    ).toBeUndefined();
  });
});

describe("naming a member's coverage directory", () => {
  it("stands a slash up as a separator a directory name can hold", () => {
    expect(coverageMemberDirectory("connectors/github"))
      .toBe("connectors__github");
  });

  it("names the same directory whether or not the member leads with ./", () => {
    expect(coverageMemberDirectory("./runtime/memory"))
      .toBe(coverageMemberDirectory("runtime/memory"));
  });

  it("refuses a member whose own name holds the separator", () => {
    // Two members would otherwise share one directory, and their
    // coverage would be added together with nothing saying so.
    expect(() => coverageMemberDirectory("runtime/one__two")).toThrow(
      "cannot be measured",
    );
  });
});

describe("what a change reaches a declaration by", () => {
  const reaches = (reachedBy: readonly string[], at: string) =>
    reachedByChange(reachedBy, new Set([at]));

  it("reaches a file entry by that file alone", () => {
    expect(reaches(["src/a.ts"], "src/a.ts")).toBe(true);
    expect(reaches(["src/a.ts"], "src/a.tsx")).toBe(false);
    expect(reaches(["src/a.ts"], "lib/src/a.ts")).toBe(false);
  });

  it("reaches a directory entry by everything under it, and not a lookalike", () => {
    expect(reaches(["src/lib/"], "src/lib/a/b.ts")).toBe(true);
    expect(reaches(["src/lib/"], "src/library.ts")).toBe(false);
    expect(reaches(["src/lib/"], "src/lib")).toBe(false);
  });

  it("reaches a `*` entry by any name within its one segment", () => {
    const entry = ["src/lib/search/eval_*.py"];
    expect(reaches(entry, "src/lib/search/eval_recall.py")).toBe(true);
    expect(reaches(entry, "src/lib/search/eval_.py")).toBe(true);
    // A lookalike by name, and one a directory deeper.
    expect(reaches(entry, "src/lib/search/evaluate.py")).toBe(false);
    expect(reaches(entry, "src/lib/search/eval_x/run.py")).toBe(false);
    expect(reaches(entry, "src/lib/search/eval_recall.pyc")).toBe(false);
  });

  it("reaches a `**` entry by any run of directories, none included", () => {
    expect(reaches(["src/**/test/"], "src/test/a.ts")).toBe(true);
    expect(reaches(["src/**/test/"], "src/a/b/test/c/d.ts")).toBe(true);
    expect(reaches(["src/**/test/"], "src/a/contest/d.ts")).toBe(false);
    expect(reaches(["**/deno.json"], "deno.json")).toBe(true);
    expect(reaches(["**/deno.json"], "a/b/deno.json")).toBe(true);
    expect(reaches(["**/deno.json"], "a/b/deno.jsonc")).toBe(false);
  });

  it("reaches `**` alone by every path of the tree", () => {
    for (const at of ["README.md", ".github/workflows/ci.yml", "a/b/c/d"]) {
      expect(reaches(["**"], at)).toBe(true);
    }
    expect(reachedByChange(["**"], new Set())).toBe(false);
  });

  it("takes back out what an entry opening with `!` names", () => {
    const entry = ["docs/", "!docs/history/"];
    expect(reaches(entry, "docs/a.md")).toBe(true);
    expect(reaches(entry, "docs/history/a.md")).toBe(false);
    expect(
      reachedByChange(entry, new Set(["docs/history/a.md", "docs/b.md"])),
    ).toBe(true);
    expect(reaches(["**", "!*.md"], "README.md")).toBe(false);
    expect(reaches(["**", "!*.md"], "docs/a.md")).toBe(true);
  });

  it("says whether one entry names a path, by the rules a change reaches it by", () => {
    expect(entryNames("src/lib/", "src/lib/a/b.ts")).toBe(true);
    expect(entryNames("src/lib/", "src/library.ts")).toBe(false);
    expect(entryNames("src/**/test/", "src/a/test/c.ts")).toBe(true);
    expect(entryNames("src/a.ts", "src/a.tsx")).toBe(false);
  });
});

describe("a suite of checks", () => {
  const checks = commandSuite({
    id: "repo-checks",
    needs: ["deno"],
    scope: "repo",
    checks: [
      {
        name: "deno-lint",
        kind: "lint",
        reachedBy: ["**/*.ts"],
        command: () => ["deno", "lint"],
      },
      {
        name: "check-aliases",
        kind: "gate",
        reachedBy: ["aliases/"],
        cwd: "tools",
        command: (
          context,
        ) => ["deno", "task", "aliases", context.baseRef ?? ""],
      },
    ],
  });
  const context = { root: "/repo", outputDir: "/out", spoolDir: "/spool" };

  it("makes each check one whole unit on its kind's surface", () => {
    expect(checks.units).toEqual(["deno-lint", "check-aliases"]);
    expect(checks.whole).toEqual(checks.units);
    expect(checks.recordSurfaces).toEqual([
      { kind: "lint", scope: "repo" },
      { kind: "gate", scope: "repo" },
    ]);
  });

  it("reaches the checks a change touches what they declare, and no others", () => {
    expect(checks.unitsForChange!(new Set(["aliases/a.jsonl"]))).toEqual([
      "check-aliases",
    ]);
    expect(checks.unitsForChange!(new Set(["README.md"]))).toEqual([]);
  });

  it("locates a record only under its own check's kind, scope and no variant", () => {
    const lint = { k: "lint", s: "repo", n: "deno-lint" };
    expect(checks.locate({ test: lint })).toEqual({
      level: "unit",
      unit: "deno-lint",
    });
    expect(checks.locate({ test: { ...lint, k: "gate" } })).toBeUndefined();
    expect(checks.locate({ test: { ...lint, s: "runner" } })).toBeUndefined();
    expect(checks.locate({ test: { ...lint, v: "slow" } })).toBeUndefined();
    expect(checks.locate({ test: { ...lint, n: "deno-fmt" } }))
      .toBeUndefined();
  });

  it("asks the lane to record each check from its command's exit status", async () => {
    const made = await checks.command([
      { unit: "check-aliases", skip: [] },
    ], { ...context, baseRef: "origin/main" });
    expect(made).toEqual([{
      command: ["deno", "task", "aliases", "origin/main"],
      cwd: "/repo/tools",
      exitStatus: { k: "gate", s: "repo", n: "check-aliases" },
    }]);
    const [lint] = await checks.command(
      [{ unit: "deno-lint", skip: [] }],
      context,
    );
    expect(lint!.cwd).toBe("/repo");
  });

  it("refuses a unit that is none of its checks rather than leaving it unrun", async () => {
    await expect(
      checks.command([
        { unit: "deno-lint", skip: [] },
        { unit: "elsewhere", skip: [] },
      ], context),
    ).rejects.toThrow("the suite repo-checks holds no unit elsewhere");
  });

  it("refuses two checks of one name, and takes two of different names", () => {
    const check = {
      name: "deno-lint",
      kind: "lint",
      reachedBy: [],
      command: () => ["deno", "lint"],
    };
    expect(() =>
      commandSuite({
        id: "twice",
        needs: [],
        scope: "repo",
        checks: [check, { ...check, kind: "gate" }],
      })
    ).toThrow("the suite twice has two checks named deno-lint");
    expect(
      commandSuite({
        id: "once",
        needs: [],
        scope: "repo",
        checks: [check, { ...check, name: "deno-lint-again" }],
      }).units,
    ).toEqual(["deno-lint", "deno-lint-again"]);
  });

  it("types an invocation as recording either its results or its exit status", () => {
    // An exit status is the outcome itself, so results read beside it would
    // record the one check twice.
    const exit: Invocation = {
      command: ["deno", "task", "aliases"],
      cwd: "/repo",
      exitStatus: { k: "gate", s: "repo", n: "check-aliases" },
    };
    const results: Invocation = {
      command: ["deno", "test"],
      cwd: "/repo",
      results: { kind: "unit", scope: "repo" },
    };
    // @ts-expect-error: an invocation records one way or the other.
    const both: Invocation = {
      ...exit,
      results: { kind: "unit", scope: "repo" },
    };
    expect([exit.results, results.exitStatus, both.command]).toEqual([
      undefined,
      undefined,
      exit.command,
    ]);
  });
});

describe("a suite of paths", () => {
  const units = ["patterns/a/a.test.tsx", "patterns/b/b.test.tsx"];
  const patterns = pathSuite({
    id: "pattern-unit",
    needs: ["deno"],
    command: (paths) => ["run-patterns", ...paths, "--root", "."],
    units,
    records: { kind: "pattern", scope: "patterns" },
    lcovVariable: "PATTERN_LCOV",
  });
  const context = { root: "/repo", outputDir: "/out", spoolDir: "/spool" };

  it("runs its command over exactly the paths it was given", async () => {
    const [invocation] = await patterns.command(
      [{ unit: units[1]!, skip: [] }],
      context,
    );
    expect(invocation!.command).toEqual([
      "run-patterns",
      units[1],
      "--root",
      ".",
    ]);
    expect(invocation!.cwd).toBe("/repo");
    // Unmeasured, it is told nowhere to write coverage.
    expect(invocation!.env).toEqual({});
    expect(await patterns.command([], context)).toEqual([]);
  });

  it("refuses a path it does not hold rather than leaving it unrun", async () => {
    await expect(
      patterns.command([
        { unit: units[0]!, skip: [] },
        { unit: "patterns/gone.test.tsx", skip: [] },
      ], context),
    ).rejects.toThrow(
      "the suite pattern-unit holds no unit patterns/gone.test.tsx",
    );
  });

  it("writes both kinds of coverage into one directory of its own", async () => {
    const [invocation] = await patterns.command(
      [{ unit: units[0]!, skip: [] }],
      {
        root: "/repo",
        outputDir: "/out",
        spoolDir: "/spool",
        coverageDir: "/cov",
      },
    );
    expect(invocation!.env).toEqual({
      DENO_COVERAGE_DIR: "/cov/pattern-unit",
      PATTERN_LCOV: "/cov/pattern-unit",
    });
  });

  it("runs unmeasured where the batch measures only members it is not", async () => {
    const run = (measuredMembers: ReadonlySet<string>) =>
      patterns.command([{ unit: units[0]!, skip: [] }], {
        root: "/repo",
        outputDir: "/out",
        spoolDir: "/spool",
        coverageDir: "/cov",
        measuredMembers,
      });
    const [unmeasured] = await run(new Set(["runtime/bakery"]));
    expect(unmeasured!.env).toEqual({});
    const [measured] = await run(new Set(["pattern-unit"]));
    expect(measured!.env?.DENO_COVERAGE_DIR).toBe("/cov/pattern-unit");
  });

  it("locates a record named for one of its files, on its surface, with no variant", () => {
    const test = { k: "pattern", s: "patterns", n: units[0]! };
    expect(patterns.locate({ test })).toEqual({
      level: "unit",
      unit: units[0],
    });
    expect(patterns.locate({ test: { ...test, n: "patterns/gone.test.tsx" } }))
      .toBeUndefined();
    expect(patterns.locate({ test: { ...test, k: "unit" } })).toBeUndefined();
    expect(patterns.locate({ test: { ...test, v: "slow" } })).toBeUndefined();
    expect(patterns.whole).toEqual(units);
  });
});
