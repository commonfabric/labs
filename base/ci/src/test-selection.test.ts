import { expect } from "@std/expect";
import { fromFileUrl, join, resolve } from "@std/path";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import {
  coverageLines,
  dialLines,
  type ExplainDeps,
  explainLines,
  laneArgument,
  main,
  momentArgument,
  parseIdentityArgument,
  planLines,
  platformArgument,
  verdictFor,
} from "./test-selection.ts";
import type { TestIdentity } from "@commonfabric/test-support/records";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import {
  type LaneDeps,
  type LanePlan,
  lanePlan,
  manifestMoment,
} from "./ci-lane.ts";
import {
  freeCalibration,
  repositoryCommittedAt,
  sampleEntry,
  sampleManifest,
  TEST_DIALS,
  TEST_PLATFORM,
  testRepository,
} from "./test-selection/testing.ts";
import type { Manifest, ManifestEntry } from "./test-selection/manifest.ts";
import { alarms } from "./test-selection/health.ts";
import type { Suite } from "./test-topology/suite.ts";
import { platform } from "./ci-capabilities.ts";
import { coverageGateSuite } from "./test-topology/coverage-gates.ts";
import {
  type CoverageExclusion,
  deriveDials,
  type Dials,
  dialTable,
} from "./test-selection/policy.ts";
import type { CoverageMember, CoverageSources } from "./repository.ts";

const TEST = { k: "unit", s: "memory", n: "space > writes" };

/**
 * The checkout holding this package, whose lockfile a program run in a
 * process of its own resolves its imports by.
 */
const CHECKOUT = resolve(fromFileUrl(new URL("../../..", import.meta.url)));

/** Where the fixture repository keeps its alias files, which hold none. */
const ALIASES = "ci/test-identity-aliases";

/** `root`, given the fixture repository's alias directory, empty. */
async function withAliases(root: string): Promise<string> {
  await Deno.mkdir(join(root, ALIASES), { recursive: true });
  return root;
}

/**
 * The working tree a case reads where it names no other: one commit, and
 * the fixture repository's empty alias directory. It is removed when this
 * file's tests end.
 */
const TREE = await withAliases(
  await repositoryCommittedAt("2026-09-01T00:00:00Z"),
);
globalThis.addEventListener("unload", () => {
  Deno.removeSync(TREE, { recursive: true });
});

/** The coverage member the fixture topology measures. */
const MEMORY: CoverageMember = {
  name: "runtime/memory",
  scope: "memory",
  sources: ["runtime/memory"],
};

/** A coverage member that carries no measured set in the fixtures. */
function member(name: string): CoverageMember {
  return { name, scope: "memory", sources: [name] };
}

/** Coverage rules that count no file, which no mode here reads. */
const NO_SOURCES: CoverageSources = {
  roots: [],
  tracks: () => false,
  group: () => undefined,
  instrumented: () => false,
  owes: () => false,
  skippedDirectories: new Set(),
};

/** The members the fixture repository leaves out of the coverage gate. */
const EXCLUDED: ReadonlyMap<string, CoverageExclusion> = new Map([
  ["runtime/runner", {
    kind: "size",
    reason: "Its whole set is past what the whole run holds.",
  }],
  ["runtime/generated", {
    kind: "source",
    reason: "Its tests run in another suite.",
  }],
]);

/**
 * One suite enumerating exactly these units. The manifest fixtures put
 * their entries under `workspace-unit`, so a topology naming that suite
 * is what the two are compared through.
 */
function suiteHolding(units: readonly string[]): Suite {
  return {
    id: "workspace-unit",
    recordSurfaces: [{ kind: "unit", scope: "memory" }],
    needs: ["deno", TEST_PLATFORM.id],
    units: [...units],
    unavailable: [],
    whole: [],
    locate: () => undefined,
    command: () => Promise.resolve([]),
  };
}

const TOPOLOGY: Suite[] = [
  {
    ...suiteHolding(["runtime/memory/test/memory.test.ts"]),
    measured: [{
      member: "runtime/memory",
      reachedBy: ["runtime/memory/"],
      units: ["runtime/memory/test/memory.test.ts"],
    }],
  },
];

/**
 * What the lanes plan over `suites` when `manifest` is the manifest they
 * resolve, as the full run plans it where `full` is set. The moment is
 * named, so no checkout is read for one.
 */
function planned(
  manifest: Manifest,
  suites: readonly Suite[] = TOPOLOGY,
  of?: number,
  full = false,
): Promise<LanePlan> {
  return lanePlan(
    {
      lane: 1,
      ...(of === undefined ? {} : { of }),
      full,
      dryRun: true,
      laneCount: false,
      root: TREE,
      at: "2026-09-01T00:00:00.000Z",
    },
    suites,
    {
      repository: testRepository({ aliases: ALIASES }),
      manifest: () => Promise.resolve({ manifest }),
    },
    TEST_DIALS,
  );
}

describe("test-selection", () => {
  describe("parseIdentityArgument()", () => {
    it("takes the three-part key and the four-part one", () => {
      expect(parseIdentityArgument('["unit","memory","a"]')).toEqual({
        k: "unit",
        s: "memory",
        n: "a",
      });
      expect(parseIdentityArgument('["unit","memory","a","on"]')).toEqual({
        k: "unit",
        s: "memory",
        n: "a",
        v: "on",
      });
    });

    it("refuses anything that is not an identity", () => {
      // An empty part is what the manifest validator refuses too, so
      // accepting one here would report a test as unknown and mandatory
      // when the argument was the problem.
      for (
        const argument of [
          "not json",
          "{}",
          '["unit","memory"]',
          '["unit","memory","a","on","extra"]',
          '["","memory","a"]',
          '["unit","","a"]',
          '["unit","memory",""]',
          '["unit","memory","a",""]',
          '["unit","memory",7]',
        ]
      ) {
        expect(parseIdentityArgument(argument)).toBeUndefined();
      }
    });
  });

  describe("explainLines()", () => {
    const manifest = () =>
      sampleManifest({ entries: [sampleEntry(TEST, { cost: 2, score: 0.4 })] });

    it("says an identity with no records is mandatory", () => {
      const lines = explainLines(manifest(), { ...TEST, n: "never seen" });
      expect(lines.join("\n")).toContain(
        "An available unit no manifest knows is mandatory",
      );
    });

    it("says what does not run rather than only what does", () => {
      // The name reaches the same branch a new test's does, and nothing
      // in an identity tells any of them apart, so the answer has to
      // cover them all rather than assert one for every case. A unit a
      // configuration declares unavailable gets no stand-in, so nothing
      // in it is mandatory either.
      const lines = explainLines(manifest(), { ...TEST, n: "never seen" });
      expect(lines.join("\n")).toContain(
        "Nothing runs a test the tree no longer holds",
      );
      expect(lines.join("\n")).toContain("declares unavailable");
    });

    it("does not claim the store or the tree holds nothing for it", () => {
      // The store holds every record it ever took, and the tree holds
      // every identity whose records do not say which unit they are in.
      // What has no entry is the manifest.
      const lines = explainLines(manifest(), { ...TEST, n: "never seen" });
      expect(lines.join("\n")).toContain("The manifest has no entry for it");
    });

    it("prints the new real test failures behind a score", () => {
      const held = manifest();
      held.entries[0]!.inputs = {
        catches: 3,
        sources: 2,
        churn: 0.5,
        lastCatch: "2026-08-20",
      };
      const text = explainLines(held, TEST, { selected: true }).join("\n");
      expect(text).toContain("3.0 weighted new real test failures");
      expect(text).toContain("2 sources");
      expect(text).toContain("2026-08-20");
      expect(text).toContain("selects it");
    });

    it("says a test has never had a new real test failure", () => {
      expect(explainLines(manifest(), TEST).join("\n")).toContain(
        "never had a new real test failure",
      );
    });

    it("says why an identity was withheld", () => {
      const held = manifest();
      held.withheld = [{
        test: TEST,
        suite: "workspace-unit",
        reason: "flaky",
      }];
      expect(explainLines(held, TEST).join("\n")).toContain(
        "too flaky to judge a change by",
      );
    });

    it("says how many runs a withheld identity a change reaches gets", () => {
      // The three answers do not partition: a withheld identity the
      // change reaches is selected, and has a repeat count like any
      // other.
      const held = manifest();
      held.withheld = [{
        test: TEST,
        suite: "workspace-unit",
        reason: "flaky",
      }];
      const text = explainLines(held, TEST, { selected: true, repeats: 3 })
        .join("\n");
      expect(text).toContain("withheld");
      expect(text).toContain("run 3 times");
      expect(text).toContain("this commit's manifest selects it");
      // And nothing that contradicts the line above it: a change that
      // reaches a withheld test runs it here.
      expect(text).not.toContain("not here");
    });

    it("reports the repeat count the packing settled on", () => {
      const held = manifest();
      held.entries[0]!.repeats = 3;
      const text = explainLines(held, TEST, { selected: true, repeats: 2 })
        .join("\n");
      expect(text).toContain("run 2 times");
    });

    it("separates a test no lane can hold from one the budget missed", () => {
      const held = manifest();
      expect(
        explainLines(held, TEST, { selected: false, unschedulable: true })
          .join("\n"),
      ).toContain("no lane can hold it");
      expect(explainLines(held, TEST, { selected: false }).join("\n"))
        .toContain(
          "does not reach it",
        );
    });
  });

  describe("dialLines()", () => {
    it("prints every dial with its value, unit, source, and reason", () => {
      // Three lines per dial, in `dialTable()` order: the name with its value,
      // the reason to move it, and a blank line.

      const lines = dialLines(dialTable(TEST_DIALS, EXCLUDED));
      dialTable(TEST_DIALS, EXCLUDED).forEach(
        (dial, index) => {
          expect(lines[index * 3]).toContain(dial.name);
          expect(lines[index * 3]).toContain(
            `${dial.value} ${dial.unit} (${dial.setBy})`,
          );
          expect(lines[index * 3 + 1]).toContain(dial.why);
        },
      );
    });

    it("prints the value of the dials it is given, not the defaults", () => {
      const raised = deriveDials({
        ...TEST_DIALS,
        LANES_MAX: TEST_DIALS.LANES_MAX + 7,
      });
      const printed = (dials: Dials) =>
        dialLines(dialTable(dials, EXCLUDED)).find((line) =>
          line.startsWith("LANES_MAX ")
        );

      expect(printed(raised)).toContain(`  ${raised.LANES_MAX} `);
      expect(printed(TEST_DIALS)).not.toContain(`  ${raised.LANES_MAX} `);
      expect(printed(TEST_DIALS)).toContain(`  ${TEST_DIALS.LANES_MAX} `);
    });

    it("prints the size of the exclusions it is given", () => {
      const printed = (excluded: ReadonlyMap<string, CoverageExclusion>) =>
        dialLines(dialTable(TEST_DIALS, excluded)).find((line) =>
          line.startsWith("EXCLUDED_FROM_COVERAGE_GATE ")
        );

      expect(
        printed(new Map([["runtime/bakery", EXCLUDED.get("runtime/runner")!]])),
      ).toContain("  1 ");
      expect(printed(EXCLUDED)).toContain(
        `  ${EXCLUDED.size} `,
      );
      expect(printed(EXCLUDED)).not.toContain("  1 ");
    });
  });

  describe("planLines()", () => {
    it("summarizes what each lane would run", async () => {
      const manifest = sampleManifest({
        entries: [
          sampleEntry({ k: "unit", s: "memory", n: "one" }, { cost: 1 }),
          sampleEntry({ k: "unit", s: "memory", n: "two" }, { cost: 1 }),
        ],
      });
      const plan = await planned(manifest);
      const text = planLines(plan, undefined, TEST_DIALS).join("\n");
      expect(text).toContain("2 identities in this tree");
      expect(text).toContain(`\n${plan.laid.lanes.length} lanes, `);
      expect(text).toContain("lane 1:");
    });

    it("counts the corpus the lanes were packed from", async () => {
      // The manifest's own entries are not that corpus: one of these
      // names a unit this tree does not have, and no lane can run it.
      const manifest = sampleManifest({
        entries: [
          sampleEntry({ k: "unit", s: "memory", n: "here" }, {
            unit: "runtime/memory/test/memory.test.ts",
          }),
          sampleEntry({ k: "unit", s: "memory", n: "gone" }, {
            unit: "runtime/memory/test/deleted.test.ts",
          }),
        ],
      });
      const text = planLines(await planned(manifest), undefined, TEST_DIALS)
        .join("\n");
      expect(text).toContain("1 identities in this tree");
    });

    it("prints one lane when asked for one", async () => {
      const manifest = sampleManifest({
        entries: [sampleEntry({ k: "unit", s: "memory", n: "one" })],
      });
      const text = planLines(
        await planned(manifest, TOPOLOGY, 5),
        3,
        TEST_DIALS,
      )
        .join("\n");
      expect(text).toContain("lane 3:");
      expect(text).not.toContain("lane 1:");
    });

    it("names a suite no lane can hold, and not the tests inside it", async () => {
      // Every identity of such a suite is past the bound by the suite's
      // charge, so the report names the suite and drops the identities
      // that would otherwise repeat it once each.
      const manifest = sampleManifest({
        entries: [
          sampleEntry({ k: "unit", s: "memory", n: "cheap" }, {
            cost: 0.001,
            unit: "runtime/memory/test/memory.test.ts",
          }),
        ],
        calibration: {
          setupCost: {},
          suites: {
            "workspace-unit": { overhead: 400, correction: 1, unitOverhead: 0 },
          },
          prologue: 0,
        },
      });
      const text = planLines(await planned(manifest), undefined, TEST_DIALS)
        .join("\n");
      expect(text).toContain(
        "workspace-unit costs 6m40s before it runs anything",
      );
      expect(text).toContain("none of its 1 tests ran");
      expect(text).not.toContain("unschedulable");
    });

    it("says how far the mandatory set alone puts a lane past its budget", async () => {
      // A unit no manifest has seen is mandatory, and is charged what its
      // suite's measured units cost. Ten of them at 150 seconds each are
      // more than the lanes together can hold; one is not.
      const tree = (added: number) =>
        suiteHolding([
          "runtime/memory/test/memory.test.ts",
          ...Array.from(
            { length: added },
            (_, n) => `runtime/memory/test/new-${n}.test.ts`,
          ),
        ]);
      const manifest = sampleManifest({
        entries: [sampleEntry({ k: "unit", s: "memory", n: "measured" }, {
          cost: 150,
          unit: "runtime/memory/test/memory.test.ts",
        })],
      });
      expect(
        planLines(
          await planned(manifest, [tree(10)], 5),
          undefined,
          TEST_DIALS,
        )
          .join("\n"),
      ).toMatch(
        /the mandatory set alone puts a lane (\d+(\.\d)?[hms])+ past its budget/,
      );
      expect(
        planLines(
          await planned(manifest, [tree(1)], 5),
          undefined,
          TEST_DIALS,
        )
          .join("\n"),
      ).not
        .toContain("the mandatory set alone");
    });

    it("names each gate the plan chose, and why", async () => {
      // The full run chooses every gate, and reads no change to do it.
      const manifest = sampleManifest({
        entries: [sampleEntry(TEST, {
          unit: "runtime/memory/test/memory.test.ts",
        })],
      });
      const suites = [...TOPOLOGY, coverageGateSuite(TOPOLOGY, [MEMORY])];
      expect(
        planLines(
          await planned(manifest, suites, 1, true),
          undefined,
          TEST_DIALS,
        ),
      )
        .toContain(
          'gate ["gate","memory","coverage-gate workspace-unit/runtime/memory"] ' +
            "by full, " +
            "run in whatever lanes hold what it judges",
        );
      expect(
        planLines(
          await planned(manifest, TOPOLOGY, 1, true),
          undefined,
          TEST_DIALS,
        )
          .join("\n"),
      ).not.toContain("gate ");
    });

    it("names an identity no lane can hold", async () => {
      const manifest = sampleManifest({
        entries: [sampleEntry({ k: "unit", s: "memory", n: "huge" }, {
          cost: 10_000,
        })],
      });
      const text = planLines(await planned(manifest), undefined, TEST_DIALS)
        .join("\n");
      expect(text).toContain("unschedulable");
    });
  });
});

describe("coverageLines()", () => {
  const workspaceUnit = {
    suite: "workspace-unit",
    set: {
      member: "runtime/memory",
      reachedBy: ["runtime/memory/"],
      units: ["runtime/memory/one.test.ts", "runtime/memory/two.test.ts"],
    },
  };
  const first = (commits: readonly string[]) => Promise.resolve(commits[0]);

  it("names the baseline a measured set is compared against", async () => {
    const manifest = sampleManifest({
      coverageBaselines: [{
        suite: "workspace-unit",
        member: "runtime/memory",
        commit: "abcdef0",
        createdAt: "2026-08-20T00:00:00.000Z",
        uncoveredLines: 41,
      }],
    });
    expect(
      await coverageLines(
        manifest,
        [workspaceUnit],
        [MEMORY],
        EXCLUDED,
        first,
      ),
    ).toEqual([
      "workspace-unit/runtime/memory  2 units, against 41 uncovered lines " +
      "at abcdef0; its gate has no record yet",
    ]);
    expect(
      (await coverageLines(
        manifest,
        [{
          suite: "workspace-unit",
          set: { ...workspaceUnit.set, units: ["runtime/memory/one.test.ts"] },
        }],
        [MEMORY],
        EXCLUDED,
        first,
      ))[0],
    ).toContain("1 unit,");
  });

  it("keeps two sets over one member apart", async () => {
    const manifest = sampleManifest({
      coverageBaselines: [
        {
          suite: "workspace-unit",
          member: "runtime/memory",
          commit: "abcdef0",
          createdAt: "2026-08-20T00:00:00.000Z",
          uncoveredLines: 41,
        },
        {
          suite: "memory-integration",
          member: "runtime/memory",
          commit: "abcdef0",
          createdAt: "2026-08-20T00:00:00.000Z",
          uncoveredLines: 900,
        },
      ],
    });
    const lines = await coverageLines(
      manifest,
      [
        workspaceUnit,
        { suite: "memory-integration", set: workspaceUnit.set },
      ],
      [MEMORY],
      EXCLUDED,
      first,
    );
    expect(lines[0]).toContain("41 uncovered lines");
    expect(lines[1]).toContain("900 uncovered lines");
  });

  it("names the baseline at the newest commit the checkout holds", async () => {
    const at = (commit: string, uncoveredLines: number) => ({
      suite: "workspace-unit",
      member: "runtime/memory",
      commit,
      createdAt: "2026-08-20T00:00:00.000Z",
      uncoveredLines,
    });
    // Newest first, as the publisher orders them: "ahead" is a commit the
    // checkout does not hold, "near" its newest that it does.
    const manifest = sampleManifest({
      coverageBaselines: [at("ahead", 10), at("near", 20), at("far", 30)],
    });
    const history = ["near", "far"];
    const asked: (readonly string[])[] = [];
    const lines = await coverageLines(
      manifest,
      [workspaceUnit],
      [MEMORY],
      EXCLUDED,
      (commits) => {
        asked.push(commits);
        return Promise.resolve(
          history.find((commit) => commits.includes(commit)),
        );
      },
    );
    expect(lines).toEqual([
      "workspace-unit/runtime/memory  2 units, against 20 uncovered lines " +
      "at near; its gate has no record yet",
    ]);
    expect(asked).toEqual([["ahead", "near", "far"]]);
    expect(
      await coverageLines(
        manifest,
        [workspaceUnit],
        [MEMORY],
        EXCLUDED,
        () => Promise.resolve(undefined),
      ),
    ).toEqual([
      "workspace-unit/runtime/memory  2 units, against no baseline yet; " +
      "its gate has no record yet",
    ]);
  });

  it("says so when a set has no baseline yet", async () => {
    const lines = await coverageLines(
      sampleManifest(),
      [workspaceUnit],
      [MEMORY],
      EXCLUDED,
      first,
    );
    expect(lines).toEqual([
      "workspace-unit/runtime/memory  2 units, against no baseline yet; " +
      "its gate has no record yet",
    ]);
  });

  it("names the score of a set's gate", async () => {
    const manifest = sampleManifest({
      entries: [sampleEntry(
        {
          k: "gate",
          s: "memory",
          n: "coverage-gate workspace-unit/runtime/memory",
        },
        {
          suite: "coverage-gate",
          unit: "workspace-unit/runtime/memory",
          score: 0.4,
        },
      )],
    });
    expect(
      (await coverageLines(
        manifest,
        [workspaceUnit],
        [MEMORY],
        EXCLUDED,
        first,
      ))[0],
    )
      .toContain("its gate scores 0.400");
  });

  it("gives the reason for a member that carries no set", async () => {
    const name = [...EXCLUDED.keys()][0]!;
    const lines = await coverageLines(
      sampleManifest(),
      [],
      [member(name)],
      EXCLUDED,
      first,
    );
    expect(lines[0]).toContain("no measured set: ");
    expect(lines[0]).toContain(EXCLUDED.get(name)!.reason);
  });

  it("gives the reason the exclusions it is given give, and no other", async () => {
    const excluded = new Map([
      ["runtime/bakery", {
        kind: "source" as const,
        reason: "Baked elsewhere.",
      }],
    ]);
    const lines = await coverageLines(
      sampleManifest(),
      [],
      [member("runtime/bakery"), member("runtime/cellar")],
      excluded,
      first,
    );
    expect(lines[0]).toContain("runtime/bakery");
    expect(lines[0]).toContain("no measured set: Baked elsewhere.");
    expect(lines[1]).toContain("runtime/cellar");
    expect(lines[1]).toContain("no measured set: no suite declares one for it");
  });

  it("says no suite declares a set for a member outside the list", async () => {
    const lines = await coverageLines(
      sampleManifest(),
      [],
      [member("runtime/nowhere")],
      EXCLUDED,
      first,
    );
    expect(lines[0]).toContain("no measured set: no suite declares one for it");
  });

  it("leaves a member that carries a set out of the ungated half", async () => {
    const lines = await coverageLines(
      sampleManifest(),
      [workspaceUnit],
      [MEMORY],
      EXCLUDED,
      first,
    );
    expect(lines).toHaveLength(1);
  });

  it("reads a manifest that is missing the same as one with no baselines", async () => {
    expect(
      await coverageLines(
        undefined,
        [workspaceUnit],
        [MEMORY, member("runtime/runner")],
        EXCLUDED,
        first,
      ),
    )
      .toEqual(
        await coverageLines(
          sampleManifest(),
          [workspaceUnit],
          [MEMORY, member("runtime/runner")],
          EXCLUDED,
          first,
        ),
      );
  });

  it("pads every name to one width, so the column lines up", async () => {
    const lines = await coverageLines(
      undefined,
      [],
      [member("runtime/a"), member("runtime/longer")],
      EXCLUDED,
      first,
    );
    const at = lines.map((line) => line.indexOf("no measured set"));
    expect(at[0]).toBe(at[1]);
  });
});

describe("momentArgument()", () => {
  it("is nothing at all when the flag is absent", () => {
    expect(momentArgument(["plan", "--dry-run"])).toBeUndefined();
  });

  it("returns the moment in UTC, whatever offset it was written with", () => {
    expect(momentArgument(["coverage", "--at", "2026-09-01T10:41:59-07:00"]))
      .toBe("2026-09-01T17:41:59.000Z");
  });

  it("rejects what is not a moment, including a missing value", () => {
    expect(momentArgument(["coverage", "--at", "soon"])).toBe("invalid");
    expect(momentArgument(["coverage", "--at"])).toBe("invalid");
  });
});

describe("platformArgument()", () => {
  it("is the name after the flag, nothing without the flag, and invalid without a name", () => {
    expect(platformArgument(["plan", "--platform", "kiln"])).toBe("kiln");
    expect(platformArgument(["plan"])).toBeUndefined();
    expect(platformArgument(["plan", "--platform"])).toBe("invalid");
    expect(platformArgument(["plan", "--platform", "--lane"])).toBe("invalid");
  });
});

describe("laneArgument()", () => {
  it("is nothing at all when the flag is absent", () => {
    expect(laneArgument(["plan", "--dry-run"])).toBeUndefined();
  });

  it("takes any lane from one up, which the plan then holds to its count", () => {
    expect(laneArgument(["plan", "--lane", "1"])).toBe(1);
    expect(laneArgument(["plan", "--lane", "40"])).toBe(40);
  });

  it("rejects a lane below one", () => {
    expect(laneArgument(["plan", "--lane", "0"])).toBe("invalid");
    expect(laneArgument(["plan", "--lane", "-1"])).toBe("invalid");
  });

  it("rejects what is not a whole number, including a missing value", () => {
    for (const value of ["1.5", "two", "", "-1"]) {
      expect(laneArgument(["plan", "--lane", value])).toBe("invalid");
    }
    expect(laneArgument(["plan", "--lane"])).toBe("invalid");
  });
});

describe("verdictFor()", () => {
  const entry = (name: string, seconds: number) =>
    sampleEntry({ k: "unit", s: "memory", n: name }, { cost: seconds });
  const manifestOf = (...entries: ManifestEntry[]) =>
    sampleManifest({ entries, calibration: freeCalibration() });

  it("reports a test the packer takes, and how often it takes it", async () => {
    const manifest = sampleManifest({ entries: [entry("cheap", 0.1)] });
    const verdict = verdictFor(await planned(manifest), {
      k: "unit",
      s: "memory",
      n: "cheap",
    });
    expect(verdict.selected).toBe(true);
    expect(verdict.repeats).toBeGreaterThanOrEqual(1);
    expect(verdict.unschedulable).toBeUndefined();
  });

  it("carries the cost the bound was compared against", async () => {
    const manifest = sampleManifest({
      entries: [sampleEntry({ k: "unit", s: "memory", n: "heavy" }, {
        cost: 200,
        unit: "runtime/memory/test/memory.test.ts",
      })],
      calibration: {
        setupCost: {},
        suites: {
          "workspace-unit": { overhead: 400, correction: 1, unitOverhead: 0 },
        },
        prologue: 0,
      },
    });
    const test = { k: "unit", s: "memory", n: "heavy" };
    const verdict = verdictFor(await planned(manifest), test);
    expect(verdict.unschedulable).toBe(true);
    expect(verdict.loneSeconds).toBeCloseTo(600, 5);
    // What `explain` prints is that figure, not the entry's own 200: a
    // reader told "3m20s is past the bound" would go looking for a bound
    // below 3m20s that does not exist.
    const said = explainLines(manifest, test, verdict).join("\n");
    expect(said).toContain("10m is past the bound");
    expect(said).not.toContain("3m20s is past the bound");
  });

  it("says whether the plan placed anything beyond what had to run", async () => {
    const test = { k: "unit", s: "memory", n: "space > writes" };
    const roomy = await planned(manifestOf(entry("space > writes", 0.1)));
    expect(verdictFor(roomy, test).crowded).toBeUndefined();
    const crowded = verdictFor(
      { ...roomy, laid: { ...roomy.laid, lanes: [] } },
      test,
    );
    expect(crowded.crowded).toBe(true);
    const manifest = crowded.corpus;
    const passedOver = explainLines(manifest, test, { selected: false });
    expect(passedOver.join("\n")).toContain(
      "leave of their budget with other tests",
    );
    expect(passedOver.join("\n")).not.toContain("only the tests");
    expect(explainLines(manifest, test, crowded).join("\n")).toContain(
      "the lanes hold only the tests that must run",
    );
  });

  it("says a test was held back with its unit", async () => {
    const test = { k: "unit", s: "memory", n: "space > writes" };
    const roomy = await planned(manifestOf(entry("space > writes", 0.1)));
    expect(verdictFor(roomy, test).heldWithUnit).toBeUndefined();
    const verdict = verdictFor({
      ...roomy,
      laid: { ...roomy.laid, lanes: [], heldWithUnit: [test] },
    }, test);
    expect(verdict.heldWithUnit).toBe(true);
    const text = explainLines(verdict.corpus, test, verdict).join("\n");
    expect(text).toContain("held back with its unit");
    expect(text).not.toContain("no room");
  });

  it("reports a test no lane could hold as unschedulable, not selected", async () => {
    const verdict = verdictFor(
      await planned(manifestOf(entry("enormous", 100_000))),
      {
        k: "unit",
        s: "memory",
        n: "enormous",
      },
    );
    expect(verdict.selected).toBe(false);
    expect(verdict.unschedulable).toBe(true);
  });

  it("reports a test the manifest has never heard of as unselected", async () => {
    const manifest = manifestOf(entry("cheap", 0.1));
    const verdict = verdictFor(await planned(manifest), {
      k: "unit",
      s: "memory",
      n: "absent",
    });
    expect(verdict.selected).toBe(false);
    expect(verdict.repeats).toBeUndefined();
    expect(verdict.unschedulable).toBeUndefined();
  });

  it("hands back the corpus its verdict was reached over", async () => {
    // Whatever explains an identity has to explain it against the set
    // the verdict came from. The published manifest is a different set:
    // it names units this tree has dropped and misses units it has
    // gained, so a reader given that one is told there is no record of a
    // test the verdict beside it says a lane runs.
    const manifest = manifestOf(
      sampleEntry({ k: "unit", s: "memory", n: "gone" }, {
        unit: "runtime/memory/test/deleted.test.ts",
      }),
    );
    const verdict = verdictFor(await planned(manifest), {
      k: "unit",
      s: "memory",
      n: "gone",
    });
    const units = verdict.corpus.entries.map((e) => e.unit);
    expect(units).not.toContain("runtime/memory/test/deleted.test.ts");
    expect(units).toContain("runtime/memory/test/memory.test.ts");
  });

  it("tells two configurations of one name apart", async () => {
    const manifest = manifestOf(
      sampleEntry({ k: "unit", s: "memory", n: "both", v: "on" }, {
        cost: 0.1,
      }),
    );
    expect(
      verdictFor(await planned(manifest), {
        k: "unit",
        s: "memory",
        n: "both",
        v: "on",
      })
        .selected,
    ).toBe(true);
    expect(
      verdictFor(await planned(manifest), { k: "unit", s: "memory", n: "both" })
        .selected,
    ).toBe(false);
  });
});

describe("main()", () => {
  /** The repository every case reads, but where one says otherwise. */
  const REPOSITORY = testRepository({
    aliases: ALIASES,
    topology: () => Promise.resolve(TOPOLOGY),
    coverage: {
      members: () => Promise.resolve([MEMORY, member("runtime/runner")]),
      excluded: EXCLUDED,
      sources: NO_SOURCES,
    },
  });

  /**
   * Everything `main()` printed, and the code it gave back, run the way the
   * command line runs it, so a stop reads as the code it names and the
   * message it prints. The tree read is the one at `root`, or `TREE`, or
   * the one the current directory is in where `root` is null.
   */
  async function ran(
    args: readonly string[],
    deps: Partial<ExplainDeps> = {},
    root: string | null = TREE,
  ): Promise<{ code: number; out: string; err: string }> {
    const out: string[] = [];
    const err: string[] = [];
    const log = console.log;
    const warn = console.error;
    console.log = (...parts: unknown[]) => out.push(parts.join(" "));
    console.error = (...parts: unknown[]) => err.push(parts.join(" "));
    try {
      const code = await main(args, {
        manifest: () => Promise.resolve({ manifest: sampleManifest() }),
        repository: REPOSITORY,
        aliases: () =>
          Promise.resolve({ resolve: (test: TestIdentity) => test }),
        nearest: () => (commits: readonly string[]) =>
          Promise.resolve(commits[0]),
        ...deps,
        ...(root === null ? {} : { root }),
      });
      return { code, out: out.join("\n"), err: err.join("\n") };
    } finally {
      console.log = log;
      console.error = warn;
    }
  }

  describe("the manifest it reads", () => {
    // What every mode reads is the manifest the lanes testing this
    // checkout's commit read: the newest the store holds at or before
    // the commit was made, not the newest there is.

    const roots: string[] = [];

    afterEach(async () => {
      for (const root of roots.splice(0)) {
        await Deno.remove(root, { recursive: true });
      }
    });

    /** A repository whose one commit was made at `committed`. */
    async function committedAt(committed: string): Promise<string> {
      const root = await repositoryCommittedAt(committed);
      roots.push(root);
      return await withAliases(root);
    }

    /**
     * A store holding a manifest generated on each of `days`, which
     * resolves a moment the way the real one does, and records every
     * moment it was asked about.
     */
    function storeOf(days: readonly string[]) {
      const asked: string[] = [];
      const manifest: LaneDeps["manifest"] = ({ at }) => {
        asked.push(at);
        const newest = days.filter((day) => day <= at).sort().at(-1);
        return Promise.resolve(
          newest === undefined ? { absent: `nothing at or before ${at}` } : {
            manifest: sampleManifest({ generatedAt: newest }),
            objectName: newest,
          },
        );
      };
      return { asked, manifest };
    }

    it("reads the one the commit was made against, not the newest", async () => {
      const store = storeOf([
        "2026-08-31T00:00:00.000Z",
        "2026-09-02T00:00:00.000Z",
      ]);
      const root = await committedAt("2026-09-01T10:41:59-07:00");
      const result = await ran(["plan", "--dry-run"], store, root);
      expect(result.code).toBe(0);
      expect(result.out).toContain("manifest of 2026-08-31T00:00:00.000Z");
      expect(result.out).not.toContain("2026-09-02");

      const later = await committedAt("2026-09-03T00:00:00Z");
      const newer = await ran(["plan", "--dry-run"], store, later);
      expect(newer.out).toContain("manifest of 2026-09-02T00:00:00.000Z");
    });

    it("asks for the moment a lane of the commit asks for, in every mode", async () => {
      const root = await committedAt("2026-09-01T10:41:59-07:00");
      const lane = manifestMoment({ root });
      expect(lane).toBe("2026-09-01T17:41:59.000Z");
      for (
        const args of [
          ["coverage"],
          ["explain", '["unit","memory","one"]'],
          ["plan", "--dry-run"],
          ["plan", "--verify"],
        ]
      ) {
        const store = storeOf(["2026-08-31T00:00:00.000Z"]);
        await ran(args, store, root);
        expect({ args, asked: store.asked }).toEqual({ args, asked: [lane] });
      }
    });

    it("reads the one current at a moment `--at` names, in every mode", async () => {
      const root = await committedAt("2026-09-01T10:41:59-07:00");
      for (
        const args of [
          ["coverage"],
          ["explain", '["unit","memory","one"]'],
          ["plan", "--dry-run"],
          ["plan", "--verify"],
        ]
      ) {
        const store = storeOf(["2026-08-31T00:00:00.000Z"]);
        await ran([...args, "--at", "2026-09-03T00:00:00+02:00"], store, root);
        expect({ args, asked: store.asked }).toEqual({
          args,
          asked: ["2026-09-02T22:00:00.000Z"],
        });
      }

      const store = storeOf([
        "2026-08-31T00:00:00.000Z",
        "2026-09-02T00:00:00.000Z",
      ]);
      const result = await ran(
        ["plan", "--dry-run", "--at", "2026-09-03T00:00:00Z"],
        store,
        root,
      );
      expect(result.out).toContain("manifest of 2026-09-02T00:00:00.000Z");
    });

    it("stops on an `--at` it cannot read, without reading anything", async () => {
      const store = storeOf(["2026-08-31T00:00:00.000Z"]);
      const result = await ran(["plan", "--dry-run", "--at", "soon"], store);
      expect(result.code).toBe(2);
      expect(result.err).toContain("--at takes a moment");
      expect(store.asked).toEqual([]);
    });

    it("stops outside a repository without asking the store, in every mode", async () => {
      // With no commit to read a date from, the manifest its lanes would
      // read is unknown, and any other answer would describe a plan
      // those lanes are not following.

      const root = await Deno.makeTempDir({ prefix: "test-selection-" });
      roots.push(root);
      for (
        const args of [
          ["coverage"],
          ["explain", '["unit","memory","one"]'],
          ["plan", "--dry-run"],
          ["plan", "--verify"],
        ]
      ) {
        const store = storeOf(["2026-08-31T00:00:00.000Z"]);
        await expect(ran(args, store, root)).rejects.toThrow(
          `cannot read the date of the commit checked out at \`${root}\``,
        );
        expect({ args, asked: store.asked }).toEqual({ args, asked: [] });
      }
    });

    it("reads the one current at a moment `--at` names outside a repository", async () => {
      const root = await Deno.makeTempDir({ prefix: "test-selection-" });
      roots.push(root);
      await withAliases(root);
      const store = storeOf(["2026-08-31T00:00:00.000Z"]);
      const result = await ran(
        ["plan", "--dry-run", "--at", "2026-09-01T00:00:00Z"],
        store,
        root,
      );
      expect(result.code).toBe(0);
      expect(result.out).toContain("manifest of 2026-08-31T00:00:00.000Z");
      expect(store.asked).toEqual(["2026-09-01T00:00:00.000Z"]);
    });
  });

  it("prints the usage for no mode, and for either help flag", async () => {
    for (const args of [[], ["--help"], ["-h"]]) {
      const result = await ran(args);
      expect(result.code).toBe(0);
      expect(result.out).toContain("usage: explain <mode>");
    }
  });

  it("stops with the usage code on a mode it does not have", async () => {
    const result = await ran(["wat"]);
    expect(result.code).toBe(2);
    expect(result.err).toContain("unknown mode wat");
  });

  it("prints every dial without reading anything", async () => {
    const result = await ran(["dials"], {
      manifest: () => {
        throw new Error("dials must not read a manifest");
      },
    });
    expect(result.code).toBe(0);
    expect(result.out).toContain(dialTable(TEST_DIALS, EXCLUDED)[0]!.name);
  });

  it("prints every dial outside every working tree, where a mode reading the tree throws", async () => {
    const cwd = Deno.cwd();
    const outside = await Deno.makeTempDir({ prefix: "explain-outside-" });
    Deno.chdir(outside);
    try {
      const result = await ran(["dials"], {}, null);
      expect(result.code).toBe(0);
      expect(result.out).toContain(dialTable(TEST_DIALS, EXCLUDED)[0]!.name);
      await expect(ran(["plan"], {}, null)).rejects.toThrow(
        "is inside no working tree",
      );
    } finally {
      Deno.chdir(cwd);
      await Deno.remove(outside, { recursive: true });
    }
  });

  it("prints the dials of the repository it is given", async () => {
    const dials = { ...TEST_DIALS, LANES_MAX: TEST_DIALS.LANES_MAX + 3 };
    const result = await ran(["dials"], {
      repository: { ...REPOSITORY, dials },
    });
    expect(result.code).toBe(0);
    const lanes = result.out.split("\n")
      .find((line) => line.startsWith("LANES_MAX "));
    expect(lanes).toContain(`  ${dials.LANES_MAX} `);
    expect(lanes).not.toContain(`  ${TEST_DIALS.LANES_MAX} `);
  });

  it("reads manifests from the repository's own store where none is given", async () => {
    // The program runs in a process of its own that is refused the
    // network, so the store it asks is the one the refusal it reports
    // names, and nothing reaches a real store.
    const program = `
      import { main } from ${
      JSON.stringify(import.meta.resolve("./test-selection.ts"))
    };
      import { testRepository } from ${
      JSON.stringify(import.meta.resolve("./test-selection/testing.ts"))
    };
      await Deno.permissions.revoke({ name: "net" });
      Deno.exitCode = await main(["health"], {
        repository: testRepository({
          store: {
            bucket: "oven-bucket",
            records: "oven/test-records",
            selection: "oven/test-selection",
          },
        }),
        root: ${JSON.stringify(TREE)},
      });`;
    const result = await runDenoCommandWithTemporaryLock({
      root: CHECKOUT,
      args: (lock) => ["eval", `--lock=${lock}`, program],
    });
    const stderr = new TextDecoder().decode(result.stderr);
    expect(result.code).toBe(1);
    expect(stderr).toContain("listing oven/test-selection/");
    expect(stderr).toContain("storage.googleapis.com");
  });

  it("names the measured sets, and carries on with no manifest", async () => {
    const result = await ran(["coverage"], {
      manifest: () => Promise.resolve({ absent: "the store holds none" }),
    });
    expect(result.code).toBe(0);
    expect(result.out).toContain("workspace-unit/runtime/memory");
    expect(result.out).toContain("no baseline yet");
    expect(result.out).not.toContain("with coverage on");
  });

  it("says what the measured sets cost with coverage on, as far as it can", async () => {
    // The manifest has fitted no suite's batches with coverage on, so
    // what the set costs is something it cannot say yet.
    const result = await ran(["coverage"]);
    expect(result.code).toBe(0);
    expect(result.out).toContain(
      "no lane has run workspace-unit with coverage on",
    );
  });

  it("names a member that carries no set beside the sets", async () => {
    const result = await ran(["coverage"]);
    expect(result.out).toContain("workspace-unit/runtime/memory");
    expect(result.out).toContain("no measured set: Its whole set is past");
  });

  it("stops when explain is given no identity, or a bad one", async () => {
    expect((await ran(["explain"])).code).toBe(2);
    const bad = await ran(["explain", "not a key"]);
    expect(bad.code).toBe(2);
    expect(bad.err).toContain("not an identity key");
  });

  it("says there is no manifest to plan from, or to verify, where the store holds none", async () => {
    for (const args of [["plan"], ["plan", "--verify"]]) {
      const result = await ran(args, {
        manifest: () => Promise.resolve({ absent: "the store holds none" }),
      });
      expect({ args, code: result.code, out: result.out }).toEqual({
        args,
        code: 1,
        out: "",
      });
      expect(result.err).toContain("no manifest: the store holds none");
    }
  });

  it("explains one test, through the alias file", async () => {
    const asked: TestIdentity[] = [];
    const result = await ran(["explain", '["unit","memory","old name"]'], {
      manifest: () =>
        Promise.resolve({
          manifest: sampleManifest({
            entries: [sampleEntry({ k: "unit", s: "memory", n: "new name" })],
          }),
        }),
      aliases: () =>
        Promise.resolve({
          resolve: (test: TestIdentity) => {
            asked.push(test);
            return { ...test, n: "new name" };
          },
        }),
    });
    expect(result.code).toBe(0);
    expect(asked[0]?.n).toBe("old name");
    expect(result.out).toContain("new name");
    expect(result.out).toContain("this commit's manifest selects it");
  });

  it(
    "reports a missing manifest as a failure, not as an empty answer",
    async () => {
      // Printing nothing and exiting zero reads as "no test would run".
      for (const args of [["explain", '["unit","memory","a"]'], ["plan"]]) {
        const result = await ran(args, {
          manifest: () => Promise.resolve({ absent: "the store holds none" }),
        });
        expect(result.code).toBe(1);
      }
    },
  );

  it("prints the plan, and only the lane asked for", async () => {
    // Enough work chosen by score to take several lanes.
    const units = Array.from(
      { length: 12 },
      (_, i) => `runtime/memory/test/case-${i}.test.ts`,
    );
    const manifest = sampleManifest({
      entries: units.map((unit, i) =>
        sampleEntry({ k: "unit", s: "memory", n: `case ${i}` }, {
          unit,
          cost: 100,
        })
      ),
    });
    const sources = {
      manifest: () => Promise.resolve({ manifest }),
      repository: {
        ...REPOSITORY,
        topology: () => Promise.resolve([suiteHolding(units)]),
      },
    };
    const all = await ran(["plan", "--dry-run"], sources);
    expect(all.code).toBe(0);
    const lanes = (await planned(manifest, [suiteHolding(units)])).laid
      .lanes.length;
    expect(lanes).toBeGreaterThan(1);
    expect(all.out.match(/^ {2}lane \d+:/gm)?.length).toBe(lanes);

    const one = await ran(["plan", "--dry-run", "--lane", "2"], sources);
    expect(one.out.match(/^ {2}lane \d+:/gm)?.length).toBe(1);
    expect(one.out).toContain("  lane 2:");
  });

  it("stops on a lane number no lane has", async () => {
    const result = await ran(["plan", "--lane", "9"]);
    expect(result.code).toBe(2);
    expect(result.err).toContain(
      "--lane names lane 9, and this plan has 1",
    );
    const zero = await ran(["plan", "--lane", "0"]);
    expect(zero.code).toBe(2);
    expect(zero.err).toContain("whole number from 1");
  });

  it("plans the platform named, and stops on one named badly", async () => {
    const named = await ran(["plan", "--platform", TEST_PLATFORM.id]);
    expect(named.code).toBe(0);
    expect(named.out).toEqual((await ran(["plan"])).out);
    const bare = await ran(["plan", "--platform"]);
    expect(bare.code).toBe(2);
    expect(bare.err).toContain("--platform takes a platform's name");
    await expect(ran(["plan", "--platform", "kiln"])).rejects.toThrow(
      "no suite runs on kiln",
    );
  });

  it("plans the only platform unnamed, and no platform where there are several", async () => {
    const kiln = platform("kiln", "the kiln's runners", "nightly");
    const two = {
      repository: {
        ...REPOSITORY,
        capabilities: new Map([...REPOSITORY.capabilities, ["kiln", kiln]]),
        topology: () =>
          Promise.resolve([
            ...TOPOLOGY,
            { ...suiteHolding([]), id: "pots", needs: ["deno", "kiln"] },
          ]),
      },
    };
    expect((await ran(["plan", "--platform", "kiln"], two)).code).toBe(0);
    await expect(ran(["plan"], two)).rejects.toThrow(
      `the suites run on the platforms ${TEST_PLATFORM.id}, kiln, so a lane ` +
        "names the one it runs with --platform",
    );
  });

  it("verifies the manifest against the tree", async () => {
    const result = await ran(["plan", "--verify"]);
    expect(result.code).toBe(0);
    expect(result.out).toContain("accounts for every unit");
  });

  it("passes over a unit the configuration declares unavailable", async () => {
    // A manifest holding nothing for a test that does not run is the
    // manifest being right, so it is not something to fail on.
    const suite = suiteHolding([
      "runtime/memory/test/memory.test.ts",
      "runtime/memory/test/skipped.test.ts",
    ]);
    const result = await ran(["plan", "--verify"], {
      repository: {
        ...REPOSITORY,
        topology: () =>
          Promise.resolve([{
            ...suite,
            unavailable: [{
              unit: "runtime/memory/test/skipped.test.ts",
              phase: "phase-2",
              reason: "the server-execution arm cannot run it yet",
            }],
          }]),
      },
    });
    expect(result.code).toBe(0);
    expect(result.out).not.toContain("skipped.test.ts");
  });

  it("reports a manifest entry the tree no longer enumerates", async () => {
    // Nothing can be asked to run it, and the packer drops it without a
    // word, so reporting it is the only place it is ever mentioned. It
    // does not fail: a manifest is hours old, so a unit deleted since it
    // was published is expected to linger in it.
    const result = await ran(["plan", "--verify"], {
      repository: {
        ...REPOSITORY,
        topology: () =>
          Promise.resolve([suiteHolding(["runtime/memory/x.ts"])]),
      },
    });
    expect(result.out).toContain(
      "no longer enumerates runtime/memory/test/memory.test.ts",
    );
  });

  it("fails --verify on a unit the manifest holds nothing for", async () => {
    // Every lane treats such a unit as unknown and therefore mandatory,
    // so a manifest missing many of them is a run that selects nothing
    // and tests everything.
    const result = await ran(["plan", "--verify"], {
      repository: {
        ...REPOSITORY,
        topology: () =>
          Promise.resolve([
            suiteHolding([
              "runtime/memory/test/memory.test.ts",
              "unrun.test.ts",
            ]),
          ]),
      },
    });
    expect(result.code).toBe(1);
    expect(result.out).toContain("no identity for workspace-unit: unrun");
  });

  it("fails --verify on a gate nothing has recorded, which no lane runs", async () => {
    const memory: Suite = {
      ...suiteHolding(["runtime/memory/test/memory.test.ts"]),
      measured: [{
        member: "runtime/memory",
        reachedBy: ["runtime/memory/"],
        units: ["runtime/memory/test/memory.test.ts"],
      }],
    };
    const result = await ran(["plan", "--verify"], {
      repository: {
        ...REPOSITORY,
        topology: () =>
          Promise.resolve([memory, coverageGateSuite([memory], [MEMORY])]),
      },
    });
    expect(result.code).toBe(1);
    expect(result.out).toContain(
      "no record of the gate coverage-gate: workspace-unit/runtime/memory, " +
        "so a change is offered it at the floor of the score",
    );
    expect(result.out).not.toContain("runs it as unknown");
  });

  describe("health", () => {
    /**
     * A manifest carrying health that says `pattern-unit` costs `fixed`,
     * judged as the publisher judges it.
     */
    function carrying(fixed: number): Manifest {
      const figures = {
        suites: { "pattern-unit": { fixed, tooLong: 0, batches: 0 } },
        lanes: { observed: 0, pastBound: 0, projectedInside: 0, overran: 0 },
      };
      return sampleManifest({
        health: { ...figures, alarms: alarms(figures, TEST_DIALS) },
      });
    }

    it("reads the newest manifest rather than the commit's", async () => {
      const asked: string[] = [];
      const before = new Date().toISOString();
      const result = await ran(["health"], {
        manifest: ({ at }) => {
          asked.push(at);
          return Promise.resolve({ manifest: carrying(10) });
        },
      });
      expect(result.code).toBe(0);
      expect(asked).toHaveLength(1);
      expect(asked[0]! >= before).toBe(true);
    });

    it("reads the manifest current at --at", async () => {
      const asked: string[] = [];
      await ran(["health", "--at", "2026-09-25T20:45:00Z"], {
        manifest: ({ at }) => {
          asked.push(at);
          return Promise.resolve({ manifest: carrying(10) });
        },
      });
      expect(asked).toEqual(["2026-09-25T20:45:00.000Z"]);
    });

    it("passes and says so for a model that holds", async () => {
      const result = await ran(["health"], {
        manifest: () => Promise.resolve({ manifest: carrying(10) }),
      });
      expect(result.code).toBe(0);
      expect(result.out).toContain("the cost model holds");
    });

    it("fails naming the suite and the figure for a model that broke", async () => {
      const result = await ran(["health"], {
        manifest: () => Promise.resolve({ manifest: carrying(351) }),
      });
      expect(result.code).toBe(1);
      expect(result.out).toContain(
        "the cost model is broken: pattern-unit: a lane pays 5m51s before " +
          "it runs any of it",
      );
    });

    it("measures a manifest carrying no health against the one before it", async () => {
      // A manifest published before the publisher measured its model is
      // judged on what it and its predecessor hold.
      const asked: string[] = [];
      const newest = sampleManifest({
        generatedAt: "2026-09-25T20:25:44.885Z",
        unschedulable: Array.from({ length: 30 }, (_, i) => ({
          test: { k: "unit", s: "memory", n: `slow ${i}` },
          suite: "workspace-unit",
          cost: 400,
        })),
      });
      const result = await ran(["health"], {
        manifest: ({ at }) => {
          asked.push(at);
          return Promise.resolve({
            manifest: asked.length === 1
              ? newest
              : sampleManifest({ generatedAt: "2026-09-25T16:30:32.893Z" }),
          });
        },
      });
      expect(asked[1]).toBe("2026-09-25T20:25:44.885Z");
      expect(result.code).toBe(1);
      expect(result.out).toContain(
        "30 tests are too long for any lane, up from 0: workspace-unit 30",
      );
    });

    it("fails where there is no manifest to judge", async () => {
      const result = await ran(["health"], {
        manifest: () => Promise.resolve({ absent: "the store holds none" }),
      });
      expect(result.code).toBe(1);
      expect(result.err).toContain("the store holds none");
    });

    it("fails where the manifest before one carrying no health cannot be read", async () => {
      let calls = 0;
      const result = await ran(["health"], {
        manifest: () =>
          Promise.resolve(
            calls++ === 0 ? { manifest: sampleManifest() } : {
              absent: "listing failed",
              unreachable: true as const,
            },
          ),
      });
      expect(result.code).toBe(1);
      expect(result.err).toContain("no previous manifest: listing failed");
    });
  });
});
