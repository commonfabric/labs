import { expect } from "@std/expect";
import { testIdentityKey } from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";

import { census, pricedForRun, unknownIdentity } from "./census.ts";
import {
  dialSnapshot,
  type Manifest,
  MANIFEST_SCHEMA_VERSION,
  type ManifestEntry,
} from "./manifest.ts";
import type { Suite } from "../test-topology/suite.ts";
import { coverageGateSuite } from "../test-topology/coverage-gates.ts";
import { TEST_DIALS } from "./testing.ts";
import type { CoverageExclusion } from "./policy.ts";

/** A repository's coverage exclusion list that names no member. */
const NONE: ReadonlyMap<string, CoverageExclusion> = new Map();

/** A suite holding exactly what a case describes. */
function suite(partial: Partial<Suite> & { id: string }): Suite {
  return {
    recordSurfaces: [{ kind: "unit", scope: "bakery" }],
    needs: ["deno"],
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

describe("what a lane must run whatever the score says", () => {
  const bakery = suite({
    id: "workspace-unit",
    units: ["runtime/bakery/glaze.test.ts", "runtime/bakery/proof.test.ts"],
  });

  it("runs a unit no manifest has ever seen", () => {
    const manifest = manifestOf([{}]);
    const { mandatory, manifest: seen } = census(
      [bakery],
      manifest,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    const key = testIdentityKey(
      unknownIdentity(bakery, "runtime/bakery/proof.test.ts"),
    );
    expect(mandatory.get(key)).toBe("unknown");
    // It carries a stand-in entry, since the packer cannot place an
    // identity the manifest it was handed does not hold.
    const standing = seen.entries.find((entry) =>
      testIdentityKey(entry.test) === key
    );
    expect(standing?.unit).toBe("runtime/bakery/proof.test.ts");
    expect(standing?.suite).toBe("workspace-unit");
  });

  it("leaves a unit the default branch already held to the score", () => {
    // The default branch's full run runs every unit it holds, so a unit
    // that landed there has records the manifest has not caught up with.

    const proof = "runtime/bakery/proof.test.ts";
    const seen = census(
      [bakery],
      manifestOf([{}]),
      new Set(),
      new Set([proof]),
      TEST_DIALS,
      NONE,
    );
    const key = testIdentityKey(unknownIdentity(bakery, proof));
    expect(seen.mandatory.has(key)).toBe(false);
    // It keeps its stand-in, so a discretionary pass can still place it.
    expect(seen.manifest.entries.map((entry) => testIdentityKey(entry.test)))
      .toContain(key);
    expect(seen.unmeasured).toBe(1);
  });

  it("runs a unit the change touched, whatever the default branch held", () => {
    const proof = "runtime/bakery/proof.test.ts";
    const seen = census(
      [bakery],
      manifestOf([{}]),
      new Set([proof]),
      new Set([proof]),
      TEST_DIALS,
      NONE,
    );
    expect(seen.mandatory.get(testIdentityKey(unknownIdentity(bakery, proof))))
      .toBe("changed");
  });

  it("runs a unit whose name is no path the default branch held", () => {
    // A gate is named rather than found at a path, so whether the
    // change brought it is not something a listing of files can say.

    const gates = suite({
      id: "repo-gates",
      recordSurfaces: [{ kind: "gate", scope: "repo" }],
      units: ["deno-fmt"],
    });
    const seen = census(
      [gates],
      undefined,
      new Set(),
      new Set(["runtime/bakery/proof.test.ts"]),
      TEST_DIALS,
      NONE,
    );
    expect([...seen.mandatory.values()]).toEqual(["unknown"]);
  });

  it("runs every unit when there is no manifest at all", () => {
    const { mandatory } = census(
      [bakery],
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(mandatory.size).toBe(2);
    expect([...mandatory.values()]).toEqual(["unknown", "unknown"]);
  });

  it("runs the identities of a unit the change touched", () => {
    const manifest = manifestOf([
      {},
      { test: { k: "unit", s: "bakery", n: "glaze > browns" } },
    ]);
    const { mandatory } = census(
      [bakery],
      manifest,
      new Set(["runtime/bakery/glaze.test.ts"]),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(
      mandatory.get(
        testIdentityKey({ k: "unit", s: "bakery", n: "glaze > sets" }),
      ),
    ).toBe("changed");
    expect(
      mandatory.get(
        testIdentityKey({ k: "unit", s: "bakery", n: "glaze > browns" }),
      ),
    ).toBe("changed");
  });

  it("asks a suite which of its units a change reaches", () => {
    // A unit that is not a path — a type-check group, a binary — is one
    // only its suite can map the diff onto, so the suite is asked rather
    // than the diff being matched against the unit's name.
    const binaries = suite({
      id: "binaries",
      recordSurfaces: [{ kind: "gate", scope: "repo" }],
      units: ["toolshed", "cf"],
      unitsForChange: (changed) =>
        changed.has("runtime/shell/index.ts") ? ["toolshed"] : [],
    });
    const manifest = manifestOf([
      {
        test: { k: "gate", s: "repo", n: "build-binary toolshed" },
        suite: "binaries",
        unit: "toolshed",
      },
      {
        test: { k: "gate", s: "repo", n: "build-binary cf" },
        suite: "binaries",
        unit: "cf",
      },
    ]);
    const { mandatory } = census(
      [binaries],
      manifest,
      new Set(["runtime/shell/index.ts"]),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(
      mandatory.get(
        testIdentityKey({ k: "gate", s: "repo", n: "build-binary toolshed" }),
      ),
    ).toBe("changed");
    expect(
      mandatory.get(
        testIdentityKey({ k: "gate", s: "repo", n: "build-binary cf" }),
      ),
    ).toBeUndefined();
  });

  it("runs a unit holding a directory's tests when the change edits one of them", () => {
    // A browser half is one unit named for no file, whose runner runs every
    // test file it holds. Its suite says which files those are.

    const browser = suite({
      id: "workspace-unit",
      units: ["runtime/bakery#browser-test"],
      whole: ["runtime/bakery#browser-test"],
      sourcesOf: (unit) =>
        unit === "runtime/bakery#browser-test"
          ? ["runtime/bakery/test/oven.browser.test.ts"]
          : [],
    });
    const manifest = manifestOf([{
      test: { k: "browser", s: "bakery", n: "oven > heats" },
      unit: "runtime/bakery#browser-test",
    }]);
    const key = testIdentityKey({
      k: "browser",
      s: "bakery",
      n: "oven > heats",
    });
    const of = (changed: string[]) =>
      census(
        [browser],
        manifest,
        new Set(changed),
        new Set(),
        TEST_DIALS,
        NONE,
      ).mandatory.get(key);
    expect(of(["runtime/bakery/test/oven.browser.test.ts"])).toBe("changed");
    expect(of(["runtime/bakery/src/oven.ts"])).toBeUndefined();
  });

  it("runs only the tests of a touched unit written in a file the change edits, where its suite says which those are", () => {
    // A Rust target is one unit whose tests are written in its modules'
    // files.
    const lib = "core/sums/src/lib.rs";
    const extra = "core/sums/src/extra.rs";
    const rust = suite({
      id: "cargo",
      units: [lib],
      sourcesOf: () => [lib, extra],
      filesOfTest: (_unit, test) =>
        test.n.startsWith(`${lib}::extra::`) ? [extra] : [lib],
    });
    const named = (n: string) => ({ k: "unit", s: "bakery", n });
    const manifest = manifestOf([
      { test: named(`${lib}::tests::adds`), suite: "cargo", unit: lib },
      { test: named(`${lib}::extra::tests::adds`), suite: "cargo", unit: lib },
    ]);
    const mandatory = (changed: string[]) => [
      ...census(
        [rust],
        manifest,
        new Set(changed),
        new Set(),
        TEST_DIALS,
        NONE,
      ).mandatory.keys(),
    ];
    expect(mandatory([extra])).toEqual([
      testIdentityKey(named(`${lib}::extra::tests::adds`)),
    ]);
    expect(mandatory([lib])).toEqual([
      testIdentityKey(named(`${lib}::tests::adds`)),
    ]);
    expect(mandatory(["core/sums/src/other.rs"])).toEqual([]);
  });

  it("runs every test of a unit its suite maps the change onto, whichever files they are written in", () => {
    const program = "core/sums/tests/figures.rs";
    const rust = suite({
      id: "cargo",
      units: [program],
      sourcesOf: () => [program],
      filesOfTest: () => [program],
      unitsForChange: (changed) =>
        changed.has("core/sums/src/lib.rs") ? [program] : [],
    });
    const named = (n: string) => ({ k: "unit", s: "bakery", n });
    const tests = [named(`${program}::adds`), named(`${program}::rounds`)];
    const mandatory = (changed: string) => [
      ...census(
        [rust],
        manifestOf(
          tests.map((test) => ({ test, suite: "cargo", unit: program })),
        ),
        new Set([changed]),
        new Set(),
        TEST_DIALS,
        NONE,
      ).mandatory.keys(),
    ];
    expect(mandatory("core/sums/src/lib.rs")).toEqual(
      tests.map(testIdentityKey),
    );
    expect(mandatory("core/other/src/lib.rs")).toEqual([]);
  });

  it("runs the cheapest test of a touched unit where a changed file holds tests none of its recorded tests is written in", () => {
    // Running any test of the unit runs the tests no record names, which
    // the new file may hold.

    const lib = "core/sums/src/lib.rs";
    const added = "core/sums/src/added.rs";
    const plain = "core/sums/src/plain.rs";
    const rust = suite({
      id: "cargo",
      units: [lib],
      sourcesOf: () => [lib, added, plain],
      filesOfTest: () => [lib],
      filesHoldingTests: () => [lib, added],
    });
    const named = (n: string) => ({ k: "unit", s: "bakery", n });
    const manifest = manifestOf([
      {
        test: named(`${lib}::tests::slow`),
        suite: "cargo",
        unit: lib,
        cost: 9,
      },
      {
        test: named(`${lib}::tests::quick`),
        suite: "cargo",
        unit: lib,
        cost: 2,
      },
    ]);
    const mandatory = (changed: string[]) => [
      ...census(
        [rust],
        manifest,
        new Set(changed),
        new Set(),
        TEST_DIALS,
        NONE,
      ).mandatory.keys(),
    ];
    expect(mandatory([added])).toEqual([
      testIdentityKey(named(`${lib}::tests::quick`)),
    ]);
    expect(mandatory([plain])).toEqual([]);
    expect(mandatory([added, lib])).toHaveLength(2);
  });

  it("leaves a gate the corpus already knows to the score", () => {
    // A gate is a test of the tree like any other: what it is worth is
    // what decides, so a gate that has no new real test failures stops
    // being paid for.

    const gates = suite({
      id: "repo-gates",
      recordSurfaces: [{ kind: "gate", scope: "repo" }],
      units: ["deno-fmt"],
    });
    const manifest = manifestOf([{
      test: { k: "gate", s: "repo", n: "deno-fmt" },
      suite: "repo-gates",
      unit: "deno-fmt",
    }]);
    expect(
      census([gates], manifest, new Set(), new Set(), TEST_DIALS, NONE)
        .mandatory
        .size,
    ).toBe(
      0,
    );
    // A gate's unit is a name rather than a path and its suite maps no
    // change onto its units, so the rule that reaches it is the corpus
    // having no record of it.
    expect([
      ...census([gates], undefined, new Set(), new Set(), TEST_DIALS, NONE)
        .mandatory.values(),
    ]).toEqual(["unknown"]);
  });

  it("says nothing about a unit a configuration declares unavailable", () => {
    const on = suite({
      id: "package-integration-on",
      variant: "server-execution",
      units: ["runtime/oven/a.test.ts"],
      unavailable: [{
        unit: "runtime/oven/a.test.ts",
        reason: "the surface it exercises has not landed",
      }],
    });
    const seen = census(
      [on],
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.mandatory.size).toBe(0);
    expect(seen.manifest.entries).toEqual([]);
  });

  it("keeps a unit whose unavailability names only one leaf", () => {
    // Every other identity in the file still runs, so taking the file
    // out would stop far more than the configuration asked to stop.
    const on = suite({
      id: "package-integration-on",
      variant: "server-execution",
      units: ["runtime/oven/a.test.ts"],
      unavailable: [{
        unit: "runtime/oven/a.test.ts",
        leafName: "bakes > slowly",
        reason: "the surface that step exercises has not landed",
      }],
    });
    expect(
      census([on], undefined, new Set(), new Set(), TEST_DIALS, NONE).mandatory
        .size,
    ).toBe(
      1,
    );
  });
});

describe("the identity a unit nothing has recorded stands on", () => {
  const unit = "runtime/oven/bakes.test.ts";
  const on = suite({
    id: "package-integration-opposite",
    variant: "server-execution",
    units: [unit],
  });
  const off = suite({ id: "package-integration", units: [unit] });

  it("carries the configuration its suite runs in", () => {
    expect(unknownIdentity(on, unit).v).toBe("server-execution");
    expect(unknownIdentity(off, unit).v).toBeUndefined();
  });

  it("keeps two configurations of one unit apart", () => {
    // A source file belongs to one default suite and one suite for each
    // non-default configuration, and those are separate execution
    // surfaces with separate histories. Were the stand-ins to collide,
    // one entry would stand for both, one of the two would be placed in
    // no lane, and the lane would exit zero having never run it.
    const seen = census(
      [off, on],
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.manifest.entries.length).toBe(2);
    expect(new Set(seen.mandatory.keys()).size).toBe(2);
    expect(seen.manifest.entries.map((entry) => entry.suite).toSorted())
      .toEqual(["package-integration", "package-integration-opposite"]);
  });

  it("refuses a stand-in whose name a real test already has", () => {
    // Vanishingly unlikely and cheap to refuse. What it costs to ignore
    // is a unit that goes into no lane while everything downstream
    // counts as though it had, which is a test that quietly stops
    // running.
    const collides = manifestOf([{
      test: {
        k: "unit",
        s: "bakery",
        n: `unrecorded ${"runtime/oven/bakes.test.ts"}`,
      },
      unit: "runtime/oven/somewhere-else.test.ts",
    }]);
    expect(() =>
      census([off], collides, new Set(), new Set(), TEST_DIALS, NONE)
    )
      .toThrow(
        "run nowhere",
      );
  });
});

describe("what the tree says and the manifest does not", () => {
  const bakery = suite({
    id: "workspace-unit",
    units: ["runtime/bakery/glaze.test.ts", "runtime/bakery/proof.test.ts"],
    unavailable: [{
      unit: "runtime/bakery/gone.test.ts",
      reason: "not in this configuration",
    }],
  });

  it("records the dials and exclusions it is given where there is no manifest", () => {
    const excluded: ReadonlyMap<string, CoverageExclusion> = new Map([
      ["runtime/oven", { kind: "source", reason: "Its tests run elsewhere." }],
    ]);
    const read = (exclusions: ReadonlyMap<string, CoverageExclusion>) =>
      census([bakery], undefined, new Set(), new Set(), TEST_DIALS, exclusions)
        .manifest.dials;
    expect(read(excluded)).toEqual(dialSnapshot(TEST_DIALS, excluded));
    expect(read(excluded).EXCLUDED_FROM_COVERAGE_GATE).toBe(1);
    expect(read(NONE).EXCLUDED_FROM_COVERAGE_GATE).toBe(0);
  });

  it("drops an entry naming a unit this tree does not have", () => {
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
    const seen = census(
      [bakery],
      stale,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.manifest.entries.map((entry) => entry.unit).toSorted())
      .toEqual([
        "runtime/bakery/glaze.test.ts",
        "runtime/bakery/proof.test.ts",
      ]);
  });

  it("says nothing about an identity withheld that it cannot run", () => {
    const stale = manifestOf([{ unit: "runtime/bakery/glaze.test.ts" }]);
    stale.withheld = [
      {
        test: { k: "unit", s: "bakery", n: "glaze > sets" },
        suite: "workspace-unit",
        reason: "flaky",
      },
      {
        test: { k: "unit", s: "bakery", n: "gone > entirely" },
        suite: "workspace-unit",
        reason: "flaky",
      },
    ];
    const seen = census(
      [bakery],
      stale,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.manifest.withheld.map((held) => held.test.n))
      .toEqual(["glaze > sets"]);
  });

  /**
   * A suite of `measured` units costing what the numbers say, plus one
   * more the manifest has never seen, and what that one is charged.
   */
  function standInCostOf(measured: readonly number[]): number | undefined {
    const units = measured.map((_, at) => `runtime/bakery/u${at}.test.ts`);
    const wide = suite({
      id: "workspace-unit",
      units: [...units, "runtime/bakery/rest.test.ts"],
    });
    const manifest = manifestOf(measured.map((cost, at) => ({
      test: { k: "unit", s: "bakery", n: `u${at} > sets` },
      unit: units[at]!,
      cost,
    })));
    return census([wide], manifest, new Set(), new Set(), TEST_DIALS, NONE)
      .manifest.entries.find(
        (entry) => entry.unit === "runtime/bakery/rest.test.ts",
      )?.cost;
  }

  it("charges an unmeasured unit the ninetieth percentile of its suite", () => {
    // Eight units at a second, one at two and one at three. The
    // ninetieth percentile of those is 2 and their mean is 1.3, so the
    // percentile is what stands. A figure at the mean, or at the middle
    // of 1, leaves a lane no time for the unit it drew.
    expect(standInCostOf([1, 1, 1, 1, 1, 1, 1, 1, 2, 3])).toBe(2);
  });

  it("charges the suite's mean where its tail carries that above the percentile", () => {
    // Nine units at a second and one at a hundred. The ninetieth
    // percentile of those is 1, and twenty such units come to 218 rather
    // than to 20, so the mean is what holds a lane's total.
    expect(standInCostOf([1, 1, 1, 1, 1, 1, 1, 1, 1, 100])).toBe(10.9);
  });

  it("charges an unmeasured unit what a whole unit costs, not one test", () => {
    // Three units holding one, three and one test: 2 seconds, three
    // tests of 70, and 50. What a stand-in stands for is a whole unit,
    // so the figures are 2, 210 and 50, whose ninetieth percentile is
    // 210. Read from the five tests instead, the same five costs give
    // 70, which is a third of what running the file takes.
    const wide = suite({
      id: "workspace-unit",
      units: [
        "runtime/bakery/glaze.test.ts",
        "runtime/bakery/proof.test.ts",
        "runtime/bakery/knead.test.ts",
        "runtime/bakery/rest.test.ts",
      ],
    });
    const manifest = manifestOf([
      { unit: "runtime/bakery/glaze.test.ts", cost: 2 },
      {
        test: { k: "unit", s: "bakery", n: "proof > rises" },
        unit: "runtime/bakery/proof.test.ts",
        cost: 70,
      },
      {
        test: { k: "unit", s: "bakery", n: "proof > doubles" },
        unit: "runtime/bakery/proof.test.ts",
        cost: 70,
      },
      {
        test: { k: "unit", s: "bakery", n: "proof > slumps" },
        unit: "runtime/bakery/proof.test.ts",
        cost: 70,
      },
      {
        test: { k: "unit", s: "bakery", n: "knead > folds" },
        unit: "runtime/bakery/knead.test.ts",
        cost: 50,
      },
    ]);
    const seen = census(
      [wide],
      manifest,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    const standing = seen.manifest.entries.find((entry) =>
      entry.unit === "runtime/bakery/rest.test.ts"
    );
    expect(standing?.cost).toBe(210);
  });

  it("charges every unmeasured unit of a suite the same figure", () => {
    // What the packer is told about one of them cannot depend on how
    // many others the tree holds, since none of them is measured.
    const wide = suite({
      id: "workspace-unit",
      units: [
        "runtime/bakery/glaze.test.ts",
        "runtime/bakery/rest.test.ts",
        "runtime/bakery/knead.test.ts",
      ],
    });
    const manifest = manifestOf([
      { unit: "runtime/bakery/glaze.test.ts", cost: 7 },
    ]);
    const seen = census(
      [wide],
      manifest,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(
      seen.manifest.entries.filter((entry) =>
        entry.unit !== "runtime/bakery/glaze.test.ts"
      ).map((entry) => entry.cost),
    ).toEqual([7, 7]);
  });

  it("replaces what the publisher's own tree said, and its packing", () => {
    const published = manifestOf([{ unit: "runtime/bakery/glaze.test.ts" }]);
    published.unavailable = [{
      suite: "workspace-unit",
      unit: "runtime/bakery/somewhere-else.test.ts",
      reason: "unavailable in the tree the publisher read",
    }];
    published.lanes = [{ lane: 1, projectedSeconds: 12, batches: [] }];
    published.unschedulable = [{
      test: { k: "unit", s: "bakery", n: "gone > entirely" },
      suite: "workspace-unit",
      cost: 900,
    }];
    const seen = census(
      [bakery],
      published,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.manifest.unavailable.map((entry) => entry.unit))
      .toEqual(["runtime/bakery/gone.test.ts"]);
    // A packing over a corpus this is not answers a different question.
    expect(seen.manifest.lanes).toEqual([]);
    expect(seen.manifest.unschedulable).toEqual([]);
    // What the store has seen is the store's figure, not this tree's.
    expect(seen.manifest.known).toEqual(published.known);
    expect(seen.manifest.calibration).toEqual(published.calibration);
    expect(seen.manifest.seed).toBe(published.seed);
  });

  it("charges a suite with nothing measured the unmeasured figure", () => {
    const seen = census(
      [bakery],
      undefined,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.manifest.entries.map((entry) => entry.cost))
      .toEqual([
        TEST_DIALS.UNMEASURED_COST_SECONDS,
        TEST_DIALS.UNMEASURED_COST_SECONDS,
      ]);
  });
});

describe("an entry whose unit its suite has re-grained", () => {
  // A suite that splits one unit into many leaves every entry it
  // published naming the unit that is gone. Read as stored, the history
  // covers nothing and each unit that replaced it is charged as new.

  const split = suite({
    id: "workspace-unit",
    units: ["runtime/bakery/glaze.test.ts", "runtime/bakery/proof.test.ts"],
    locate: (record) =>
      record.test.n.startsWith("glaze")
        ? { level: "unit", unit: "runtime/bakery/glaze.test.ts" }
        : record.test.n === "the whole bakery"
        ? { level: "suite" }
        : undefined,
  });

  it("reads it against the unit its suite gives it now", () => {
    const before = manifestOf([
      { test: { k: "unit", s: "bakery", n: "glaze > sets" }, unit: "bakery" },
    ]);

    const seen = census(
      [split],
      before,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );

    // Placed, so the unit it belongs to is recorded rather than new, and
    // nothing about it is mandatory.
    expect(seen.manifest.entries.map((entry) => entry.unit).toSorted())
      .toEqual([
        "runtime/bakery/glaze.test.ts",
        "runtime/bakery/proof.test.ts",
      ]);
    expect(seen.unmeasured).toBe(1);
    expect(
      seen.manifest.entries.find((entry) =>
        entry.unit === "runtime/bakery/glaze.test.ts"
      )?.test.n,
    ).toBe("glaze > sets");
  });

  it("leaves one its suite cannot place where the manifest put it", () => {
    // A suite answering for the suite rather than for a unit, and one
    // answering not at all, each keep the stored unit and drop out with
    // it. Reading the suite can only place an entry the stored value
    // would have lost, never lose one it would have kept.
    const before = manifestOf([
      { test: { k: "unit", s: "bakery", n: "the whole bakery" }, unit: "gone" },
      { test: { k: "unit", s: "bakery", n: "proof > rises" }, unit: "gone" },
    ]);

    const seen = census(
      [split],
      before,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );

    expect(seen.unmeasured).toBe(2);
    expect(
      seen.manifest.entries.every((entry) =>
        entry.test.n.startsWith("unrecorded ")
      ),
    ).toBe(true);
  });
});

describe("what a measured set's gate offers a change", () => {
  const measured = suite({
    id: "workspace-unit",
    units: [
      "runtime/bakery/glaze.test.ts",
      "runtime/bakery/proof.test.ts",
      "runtime/cellar/rack.test.ts",
    ],
    measured: [{
      member: "runtime/bakery",
      reachedBy: ["runtime/bakery/"],
      units: [
        "runtime/bakery/glaze.test.ts",
        "runtime/bakery/proof.test.ts",
      ],
    }],
  });
  const suites = [
    measured,
    coverageGateSuite([measured], [
      { name: "runtime/bakery", scope: "bakery", sources: ["runtime/bakery"] },
    ]),
  ];
  const gateIdentity = {
    k: "gate",
    s: "bakery",
    n: "coverage-gate workspace-unit/runtime/bakery",
  };

  const manifest = manifestOf([
    {
      unit: "runtime/bakery/glaze.test.ts",
      test: { k: "unit", s: "bakery", n: "glaze" },
    },
    {
      unit: "runtime/bakery/proof.test.ts",
      test: { k: "unit", s: "bakery", n: "proof" },
    },
    {
      unit: "runtime/cellar/rack.test.ts",
      test: { k: "unit", s: "bakery", n: "rack" },
    },
  ]);

  it("offers the gate of a set the change reaches, and forces nothing", () => {
    const seen = census(
      suites,
      manifest,
      new Set(["runtime/bakery/src/oven.ts"]),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.mandatory.size).toBe(0);
    expect(seen.gates).toHaveLength(1);
    expect(seen.gates[0]!.reached).toBe(true);
    expect(seen.gates[0]!.judges).toBe("workspace-unit");
    expect([...seen.gates[0]!.members].sort()).toEqual([
      testIdentityKey({ k: "unit", s: "bakery", n: "glaze" }),
      testIdentityKey({ k: "unit", s: "bakery", n: "proof" }),
    ]);
  });

  it("does not offer the gate of a set the change does not reach", () => {
    const seen = census(
      suites,
      manifest,
      new Set(["docs/README.md"]),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.mandatory.size).toBe(0);
    expect(seen.gates.map((gate) => gate.reached)).toEqual([false]);
  });

  it("requires a changed test file inside a set, and nothing beside it", () => {
    const seen = census(
      suites,
      manifest,
      new Set(["runtime/bakery/glaze.test.ts"]),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect([...seen.mandatory]).toEqual([
      [testIdentityKey({ k: "unit", s: "bakery", n: "glaze" }), "changed"],
    ]);
    expect(seen.gates[0]!.reached).toBe(true);
  });

  it("keeps a gate out of the entries the lanes are packed from", () => {
    const recorded = manifestOf([...manifest.entries, {
      suite: "coverage-gate",
      unit: "workspace-unit/runtime/bakery",
      test: gateIdentity,
      score: 0.6,
    }]);
    const seen = census(
      suites,
      recorded,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(
      seen.manifest.entries.some((entry) => entry.suite === "coverage-gate"),
    ).toBe(false);
    expect(seen.gates[0]!.entry.test).toEqual(gateIdentity);
    expect(seen.gates[0]!.entry.score).toBe(0.6);
  });

  it("throws where a gate's unit carries two entries, naming both", () => {
    const recorded = manifestOf([
      ...manifest.entries,
      ...["one", "two"].map((n) => ({
        suite: "coverage-gate",
        unit: "workspace-unit/runtime/bakery",
        test: { ...gateIdentity, n },
      })),
    ]);
    expect(() =>
      census(suites, recorded, new Set(), new Set(), TEST_DIALS, NONE)
    )
      .toThrow(
        "the gate coverage-gate workspace-unit/runtime/bakery carries 2 " +
          `entries, ${testIdentityKey({ ...gateIdentity, n: "one" })}, ` +
          `${testIdentityKey({ ...gateIdentity, n: "two" })}, and a gate is ` +
          "one verdict",
      );
  });

  it("offers a gate nothing has recorded at the floor, under its identity", () => {
    const seen = census(
      suites,
      manifest,
      new Set(),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.gates[0]!.entry.test).toEqual(gateIdentity);
    expect(seen.gates[0]!.entry.score).toBe(TEST_DIALS.VALUE_FLOOR);
    expect(seen.unmeasured).toBe(0);
  });

  it("offers every gate a change reaches, however many there are", () => {
    const many = suite({
      id: "workspace-unit",
      units: [
        "runtime/a/one.test.ts",
        "runtime/b/one.test.ts",
        "runtime/c/one.test.ts",
      ],
      measured: ["a", "b", "c"].map((name) => ({
        member: `runtime/${name}`,
        reachedBy: [`runtime/${name}/`],
        units: [`runtime/${name}/one.test.ts`],
      })),
    });
    const seen = census(
      [
        many,
        coverageGateSuite(
          [many],
          ["a", "b", "c"].map((name) => ({
            name: `runtime/${name}`,
            scope: name,
            sources: [`runtime/${name}`],
          })),
        ),
      ],
      manifestOf(["a", "b", "c"].map((name) => ({
        unit: `runtime/${name}/one.test.ts`,
        test: { k: "unit", s: name, n: name },
      }))),
      new Set(["runtime/a/x.ts", "runtime/b/x.ts", "runtime/c/x.ts"]),
      new Set(),
      TEST_DIALS,
      NONE,
    );
    expect(seen.mandatory.size).toBe(0);
    expect(seen.gates.map((gate) => gate.reached)).toEqual([true, true, true]);
  });
});

describe("what a run charges a suite it measures", () => {
  const plain = { overhead: 2, correction: 1, unitOverhead: 0.1 };
  const instrumented = { overhead: 5, correction: 3, unitOverhead: 0.4 };
  const oven = suite({ id: "oven-unit" });
  const glaze = suite({ id: "glaze-unit" });

  /** A census of no tests, under the fits above. */
  function seenGating() {
    const manifest = manifestOf([]);
    return {
      manifest: {
        ...manifest,
        calibration: {
          ...manifest.calibration,
          suites: { "oven-unit": plain, "glaze-unit": plain },
          suitesWithCoverage: { "oven-unit": instrumented },
        },
      },
      mandatory: new Map(),
      unmeasured: 0,
      gates: [],
    };
  }

  it("charges a suite the run measures what it costs with coverage on", () => {
    const priced = pricedForRun(
      seenGating(),
      [oven, glaze],
      (id) => id === "oven-unit",
    );
    expect(priced.manifest.calibration.suites["oven-unit"]).toEqual(
      instrumented,
    );
    expect(priced.manifest.calibration.suites["glaze-unit"]).toEqual(plain);
    expect([...priced.manifest.fitted].sort()).toEqual([
      "glaze-unit",
      "oven-unit",
    ]);
  });

  it("charges a suite the run does not measure what it costs without", () => {
    const priced = pricedForRun(seenGating(), [oven, glaze], () => false);
    expect(priced.manifest.calibration.suites["oven-unit"]).toEqual(plain);
  });

  it("carries no coverage fits for a reader to apply a second time", () => {
    const priced = pricedForRun(seenGating(), [oven, glaze], () => true);
    expect(priced.manifest.calibration.suitesWithCoverage).toBeUndefined();
  });

  it("charges every suite the full run measures its coverage-on cost", () => {
    const priced = pricedForRun(seenGating(), [oven, glaze], () => true);
    expect(priced.manifest.calibration.suites["oven-unit"]).toEqual(
      instrumented,
    );
    // A suite no lane has run with coverage on keeps what it costs
    // without, which is all anything knows about it, and is not counted
    // among the charges this run measured.
    expect(priced.manifest.calibration.suites["glaze-unit"]).toEqual(plain);
    expect([...priced.manifest.fitted]).toEqual(["oven-unit"]);
  });
});
