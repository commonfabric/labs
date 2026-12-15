import { expect } from "@std/expect";
import { dirname, fromFileUrl } from "@std/path";
import { describe, it } from "@commonfabric/test-support/test";
import { loadPatternSuites } from "./patterns.ts";
import { loadPackageIntegrationSuites } from "./package-integration.ts";
import type { Suite } from "@commonfabric/ci/suite";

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
  it("owns the deployed-topology posture gate", async () => {
    const suite = byId("deployed-topology");
    expect(suite.units).toEqual([
      "runtime/cf-harness/integration/fabric-session-posture-gate.test.ts",
    ]);
    expect(suite.needs).toEqual(["deno"]);
    const made = await suite.command(
      suite.units.map((unit) => ({ unit, skip: [] })),
      { root, outputDir: await outputDir(), spoolDir: "/spool" },
    );
    expect(made.map((invocation) => invocation.results?.scope)).toEqual([
      "cf-harness",
    ]);
  });

  it("builds nothing for a suite asked for no units", async () => {
    for (const id of ["deployed-topology", "generated-patterns"]) {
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
    const root = await obstructed("runtime/cf-harness/integration");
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
      const unit = suites.find((suite) => suite.id === "generated-patterns")!;
      expect(unit.units).toEqual([]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});
