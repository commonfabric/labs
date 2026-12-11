import { shuffleFlag, shuffleSeed } from "@commonfabric/test-support/shuffle";
import { expect } from "@std/expect";
import {
  parseSkipList,
  SKIP_LIST_VARIABLE,
} from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import {
  coverageMemberDirectory,
  denoTestCommand,
  fileSuite,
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
    const { excluded, unavailable } = unavailableFrom([
      { file: "a.test.ts", phase: "phase-3", reason: "not landed" },
      {
        file: "b.test.ts",
        step: "bakes > slowly",
        phase: "phase-4",
        reason: "that step is not landed",
      },
    ], "runtime/oven");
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

  it("tells its runner the unscored coverage directory through the variable it names", async () => {
    const reporting = fileSuite({
      id: "reporting",
      needs: ["deno"],
      unscoredCoverageVariable: "OVEN_LCOV_DIR",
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
      unscoredCoverageDir: "/cov/unscored/reporting",
    });
    expect(handed!.env?.OVEN_LCOV_DIR).toBe("/cov/unscored/reporting");
    // A run that collects no unscored coverage names no directory.
    const [unasked] = await reporting.command(requests, context);
    expect(unasked!.env).not.toHaveProperty("OVEN_LCOV_DIR");
    // A runner that writes no reports of its own is told nothing.
    const [silent] = await twoParts().command(
      [{ unit: "runtime/mill/integration/grind.test.ts", skip: [] }],
      { ...context, unscoredCoverageDir: "/cov/unscored/package" },
    );
    expect(Object.values(silent!.env ?? {}))
      .not.toContain("/cov/unscored/package");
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
