import { expect } from "@std/expect";
import { dirname, fromFileUrl } from "@std/path";
import { describe, it } from "@commonfabric/test-support/test";
import { readPatternTestList } from "../integration.ts";
import { loadPatternSuites } from "./patterns.ts";
import { loadPackageIntegrationSuites } from "./package-integration.ts";
import type { Suite } from "./suite.ts";

const root = dirname(dirname(dirname(fromFileUrl(import.meta.url))));
const suites = [
  ...await loadPatternSuites(root),
  ...await loadPackageIntegrationSuites(root),
];
const pick = (from: readonly Suite[], id: string): Suite =>
  from.find((suite) => suite.id === id)!;
const byId = (id: string): Suite => pick(suites, id);

/** A directory each case writes its lists into. */
async function outputDir(): Promise<string> {
  return await Deno.makeTempDir({ prefix: "patterns-suite-" });
}

describe("the pattern and package suites", () => {
  it("runs one invocation per package the suite spans", async () => {
    // The three packages share a command shape and a server, and each
    // records under its own scope, so a batch holding files from two of
    // them runs twice and records twice.
    const suite = byId("package-integration");
    const runner = suite.units.find((u) => u.startsWith("runtime/runner/"))!;
    const shell = suite.units.find((u) => u.startsWith("runtime/shell/"))!;
    const made = await suite.command(
      [{ unit: runner, skip: [] }, { unit: shell, skip: [] }],
      { root, outputDir: await outputDir(), spoolDir: "/spool" },
    );
    expect(made.length).toBe(2);
    expect(made.map((i) => i.results?.scope).toSorted())
      .toEqual(["runner", "shell"]);
  });

  it("owns the deployed-topology posture gate", async () => {
    const suite = byId("deployed-topology");
    expect(suite.units).toEqual([
      "runtime/cf-harness/integration/fabric-session-posture-gate.test.ts",
    ]);
    expect(suite.needs).toContain("toolshed");
    const made = await suite.command(
      suite.units.map((unit) => ({ unit, skip: [] })),
      { root, outputDir: await outputDir(), spoolDir: "/spool" },
    );
    expect(made.map((invocation) => invocation.results?.scope)).toEqual([
      "cf-harness",
    ]);
  });

  it("hands the pattern unit tests the files it was given", async () => {
    // A selected set is a list of unrelated paths and no substring
    // filter expresses one, so the files travel in a file.
    const suite = byId("pattern-unit");
    const out = await outputDir();
    const chosen = suite.units.slice(0, 2);
    const [invocation] = await suite.command(
      chosen.map((unit) => ({ unit, skip: [] })),
      { root, outputDir: out, spoolDir: "/spool" },
    );
    const flag = invocation!.command.find((arg) => arg.startsWith("--files="))!;
    const listed = await Deno.readTextFile(flag.slice("--files=".length));
    expect(listed.trim().split("\n")).toEqual(chosen);
  });

  it("hands the pattern unit tests the files they are to run", async () => {
    const suite = byId("pattern-unit");
    const out = await outputDir();
    const [first, second] = suite.units;
    const [invocation] = await suite.command(
      [{ unit: first!, skip: [] }, { unit: "no/such.test.tsx", skip: [] }, {
        unit: second!,
        skip: [],
      }],
      { root, outputDir: out, spoolDir: "/spool" },
    );
    const flag = invocation!.command.find((arg) => arg.startsWith("--files="))!;
    expect(
      readPatternTestList(
        await Deno.readTextFile(flag.slice("--files=".length)),
      ),
    ).toEqual([first, second]);
  });

  it("names a pattern test by its own path", () => {
    const suite = byId("pattern-unit");
    const unit = suite.units[0]!;
    expect(suite.locate({ test: { k: "pattern", s: "patterns", n: unit } }))
      .toEqual({ level: "unit", unit });
    expect(
      suite.locate({
        test: { k: "pattern", s: "patterns", n: "gone.test.tsx" },
      }),
    ).toBeUndefined();
  });

  it("builds nothing for a suite asked for no units", async () => {
    for (const id of ["pattern-unit", "generated-patterns"]) {
      expect(
        await byId(id).command([], {
          root,
          outputDir: "/out",
          spoolDir: "/spool",
        }),
      )
        .toEqual([]);
    }
  });
});

describe("enumerating a tree that cannot be read", () => {
  /** A root where a directory the suites walk is a file instead. */
  async function obstructed(at: string): Promise<string> {
    const root = await Deno.makeTempDir({ prefix: "obstructed-" });
    const parent = at.slice(0, at.lastIndexOf("/"));
    await Deno.mkdir(`${root}/${parent}`, { recursive: true });
    await Deno.writeTextFile(`${root}/${at}`, "not a directory");
    return root;
  }

  it("raises for a package integration directory it cannot read", async () => {
    const root = await obstructed("runtime/runner/integration");
    await expect(loadPackageIntegrationSuites(root)).rejects.toThrow();
    await Deno.remove(root, { recursive: true });
  });

  it("reports no files for a directory the tree does not hold", async () => {
    // The other half of the same judgement: a package without
    // integration tests contributes nothing and fails nothing.
    const root = await Deno.makeTempDir({ prefix: "bare-" });
    const suites = await loadPackageIntegrationSuites(root);
    expect(suites.flatMap((suite) => suite.units)).toEqual([]);
    await Deno.remove(root, { recursive: true });
  });
});

describe("a tree holding no patterns at all", () => {
  it("enumerates nothing rather than failing", async () => {
    const root = await Deno.makeTempDir({ prefix: "no-patterns-" });
    try {
      const suites = await loadPatternSuites(root);
      const unit = suites.find((suite) => suite.id === "pattern-unit")!;
      expect(unit.units).toEqual([]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});
