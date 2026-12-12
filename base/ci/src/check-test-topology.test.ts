import { expect } from "@std/expect";
import { join } from "@std/path";
import {
  check,
  checkCapabilities,
  type CheckDeps,
  checkStore,
  checkSuiteIds,
  checkTree,
  checkWorkflows,
  main,
  parseCheckArgs,
  readRecords,
  report,
  USAGE,
  UsageError,
} from "./check-test-topology.ts";
import { AliasResolver } from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import { type Capability, platform } from "./ci-capabilities.ts";
import { MEASURED_BATCH_SUFFIX } from "./lane-measurement.ts";
import type { HandRecorded, Repository } from "./repository.ts";
import { workingTreeRoot } from "./working-tree.ts";
import { TEST_PLATFORM, testRepository } from "./test-selection/testing.ts";
import type { Suite } from "./test-topology/suite.ts";
import { coverageGateSuite } from "./test-topology/coverage-gates.ts";

/** A suite holding exactly what a case describes. */
function suite(partial: Partial<Suite> & { id: string }): Suite {
  return {
    recordSurfaces: [{ kind: "unit", scope: "bakery" }],
    needs: [TEST_PLATFORM.id],
    units: [],
    unavailable: [],
    whole: [],
    locate: () => undefined,
    command: () => Promise.resolve([]),
    ...partial,
  };
}

/** Where the bakery's tree is said to be. Nothing the check reads is there. */
const BAKERY_ROOT = "/nonexistent/bakery";

/**
 * A repository with one suite claiming its one test file, and no step
 * recording by hand, except where `overrides` say otherwise.
 */
function bakeryRepository(overrides: Partial<Repository> = {}): Repository {
  return testRepository({
    topology: () =>
      Promise.resolve([
        suite({
          id: "workspace-unit",
          units: ["runtime/bakery/glaze.test.ts"],
        }),
      ]),
    candidateSurfaces: () => Promise.resolve(["runtime/bakery/glaze.test.ts"]),
    ...overrides,
  });
}

/**
 * What the check reads of the bakery's tree at `BAKERY_ROOT`, with no alias
 * lines, except where `overrides` say otherwise.
 */
function bakery(overrides: Partial<Repository> = {}): CheckDeps {
  return {
    repository: bakeryRepository(overrides),
    root: BAKERY_ROOT,
    aliases: new AliasResolver([]),
  };
}

describe("the tree half of the drift guard", () => {
  it("passes a file some suite enumerates", () => {
    const suites = [
      suite({ id: "workspace-unit", units: ["runtime/bakery/glaze.test.ts"] }),
    ];
    expect(checkTree(suites, ["runtime/bakery/glaze.test.ts"])).toEqual([]);
  });

  it("fails a file no suite accounts for", () => {
    const findings = checkTree([suite({ id: "workspace-unit" })], [
      "runtime/bakery/glaze.test.ts",
    ]);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain("claimed by no suite");
  });

  it("accepts a file inside a unit coarser than a file", () => {
    // A workspace member that runs whole, or a directory one task owns,
    // accounts for what it contains.
    const suites = [
      suite({ id: "workspace-unit", units: ["runtime/bakery"] }),
    ];
    expect(checkTree(suites, ["runtime/bakery/glaze.test.ts"])).toEqual([]);
  });

  it("reads no unit of a suite that maps changes itself as a directory", () => {
    // A type-check scope named after the top-level directory it checks
    // runs none of the tests in that directory.
    const suites = [
      suite({
        id: "typecheck",
        units: ["tasks"],
        unitsForChange: () => ["tasks"],
      }),
    ];
    const findings = checkTree(suites, ["tasks/glaze.test.ts"]);
    expect(findings.map((finding) => finding.message)).toEqual([
      "tasks/glaze.test.ts is claimed by no suite",
    ]);
  });

  it("lets a default suite and a variant suite claim one file", () => {
    const suites = [
      suite({ id: "package-integration", units: ["runtime/oven/a.test.ts"] }),
      suite({
        id: "package-integration-on",
        variant: "server-execution",
        units: ["runtime/oven/a.test.ts"],
      }),
    ];
    expect(checkTree(suites, ["runtime/oven/a.test.ts"])).toEqual([]);
  });

  it("fails two suites claiming one file under the same variant", () => {
    const suites = [
      suite({ id: "one", units: ["runtime/oven/a.test.ts"] }),
      suite({ id: "other", units: ["runtime/oven/a.test.ts"] }),
    ];
    const findings = checkTree(suites, ["runtime/oven/a.test.ts"]);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain("one and other");
  });

  it("accepts a file a configuration declares unavailable", () => {
    const suites = [
      suite({
        id: "package-integration-on",
        variant: "server-execution",
        unavailable: [{
          unit: "runtime/oven/a.test.ts",
          phase: "phase-3",
          reason: "the surface it exercises has not landed",
        }],
      }),
    ];
    expect(checkTree(suites, ["runtime/oven/a.test.ts"])).toEqual([]);
  });

  it("accepts a script a suite names as a source of its own", () => {
    // A suite whose units are dispatch arms names the scripts those arms
    // run, because no arm is a path.
    const suites = [
      suite({
        id: "cli-core",
        units: ["integration.sh verbs"],
        sources: ["runtime/cli/integration/integration.sh"],
      }),
    ];
    expect(checkTree(suites, ["runtime/cli/integration/integration.sh"]))
      .toEqual([]);
  });

  describe("a unit that is itself a surface", () => {
    /** A suite whose units are not paths, naming `units`. */
    function gates(id: string, units: string[]): Suite {
      return suite({ id, units, unitsForChange: () => units });
    }

    it("claims that surface exactly, whatever the suite's other units are", () => {
      // A suite whose units are not paths contains nothing, yet a unit
      // spelled as a surface is that surface, a script as much as a test
      // file.
      const surfaces = ["scripts/check-icing.sh", "tasks/glaze.test.ts"];
      expect(
        checkTree([
          gates("repo-gates", ["scripts/check-icing.sh", "check-crumb"]),
          gates("task-tests", ["tasks/glaze.test.ts"]),
        ], surfaces),
      ).toEqual([]);
      // An exact claim is exclusive, so a second suite of the same variant
      // naming the script fails where containing it would not.
      expect(
        checkTree([
          gates("repo-gates", ["scripts/check-icing.sh"]),
          gates("other-gates", ["scripts/check-icing.sh"]),
        ], ["scripts/check-icing.sh"]).map((finding) => finding.message),
      ).toEqual([
        "scripts/check-icing.sh is claimed by repo-gates and other-gates",
      ]);
    });

    it("leaves a unit that is no surface to contain what is under it, and claims nothing with one that only names a surface", () => {
      // A directory unit of a suite whose units are paths is no surface,
      // so it contains the script beneath it, and two such suites may
      // overlap.
      expect(
        checkTree([
          suite({ id: "cli-core", units: ["runtime/cli/integration"] }),
          suite({ id: "cli-fuse", units: ["runtime/cli/integration"] }),
        ], ["runtime/cli/integration/integration.sh"]),
      ).toEqual([]);
      // A dispatch arm of a script is spelled after the script and is not
      // it.
      expect(
        checkTree(
          [gates("cli-core", ["runtime/cli/integration/integration.sh verbs"])],
          ["runtime/cli/integration/integration.sh"],
        ).map((finding) => finding.message),
      ).toEqual([
        "runtime/cli/integration/integration.sh is claimed by no suite",
      ]);
    });
  });
});

describe("the suite ids the drift guard holds suites to", () => {
  it("passes ids without a space", () => {
    expect(
      checkSuiteIds([suite({ id: "bake" }), suite({ id: "cool-down" })]),
    ).toEqual([]);
  });

  it("fails each id holding a space, the coverage marker's among them", () => {
    const findings = checkSuiteIds([
      suite({ id: "bake" }),
      suite({ id: `bake${MEASURED_BATCH_SUFFIX}` }),
      suite({ id: "cool down" }),
    ]);
    expect(findings.map((finding) => [finding.fails, finding.message]))
      .toEqual([
        [
          true,
          "the suite id `bake with coverage` holds a space, so a lane's " +
          "measurements of it could be read as another suite's",
        ],
        [
          true,
          "the suite id `cool down` holds a space, so a lane's " +
          "measurements of it could be read as another suite's",
        ],
      ]);
  });
});

describe("the capabilities the drift guard holds suites to", () => {
  /** A capability that opens nothing, under `id`. */
  function capability(id: string): Capability {
    return {
      id,
      description: `the ${id}`,
      open: () => Promise.resolve({ env: {}, close: () => Promise.resolve() }),
    };
  }

  const registry = new Map([
    ["oven", capability("oven")],
    [TEST_PLATFORM.id, TEST_PLATFORM],
  ]);

  it("passes a suite needing only what the registry declares", () => {
    expect(
      checkCapabilities([
        suite({ id: "bake", needs: ["oven", TEST_PLATFORM.id] }),
      ], registry),
    ).toEqual([]);
  });

  it("fails each capability a suite needs that the registry does not declare", () => {
    const findings = checkCapabilities([
      suite({ id: "bake", needs: ["oven", "proofer", TEST_PLATFORM.id] }),
      suite({ id: "cool", needs: ["rack", TEST_PLATFORM.id] }),
    ], registry);
    expect(findings.map((finding) => [finding.fails, finding.message]))
      .toEqual([
        [
          true,
          "bake needs proofer, which the registry does not declare, so " +
          "every lane it is packed into fails before running it",
        ],
        [
          true,
          "cool needs rack, which the registry does not declare, so every " +
          "lane it is packed into fails before running it",
        ],
      ]);
  });

  it("holds the repository's own suites to the repository's own registry", async () => {
    const needing = bakery({
      topology: () =>
        Promise.resolve([
          suite({
            id: "workspace-unit",
            units: ["runtime/bakery/glaze.test.ts"],
            needs: ["oven", TEST_PLATFORM.id],
          }),
        ]),
    });
    expect(
      (await check({}, needing)).findings.map((finding) => finding.message),
    ).toEqual([
      "workspace-unit needs oven, which the registry does not declare, so " +
      "every lane it is packed into fails before running it",
    ]);
    const declaring = {
      ...needing,
      repository: { ...needing.repository, capabilities: registry },
    };
    expect((await check({}, declaring)).findings).toEqual([]);
  });

  it("fails a suite a lane runs naming no platform, or two, and no verdict suite", () => {
    const kiln = platform("kiln", "the kiln's runners", "nightly");
    const findings = checkCapabilities([
      suite({ id: "bake", needs: ["oven"] }),
      suite({ id: "cool", needs: [TEST_PLATFORM.id, "kiln"] }),
      suite({ id: "glaze" }),
      suite({ id: "gates", needs: [], judges: new Map() }),
    ], new Map([...registry, ["kiln", kiln]]));
    expect(findings.map((finding) => [finding.fails, finding.message]))
      .toEqual([
        [
          true,
          "bake names no platform among its needs, and a suite a lane runs " +
          "names exactly one",
        ],
        [
          true,
          `cool names the platforms ${TEST_PLATFORM.id}, kiln among its ` +
          "needs, and a suite a lane runs names exactly one",
        ],
      ]);
  });
});

describe("the store half of the drift guard", () => {
  /** The commit the tree under test is checked out at. */
  const HERE = "0f1e2d3c";

  const bakery = suite({
    id: "workspace-unit",
    units: ["runtime/bakery/test/glaze.test.ts"],
    locate: (record) =>
      record.file === "runtime/bakery/test/glaze.test.ts"
        ? { level: "unit", unit: record.file }
        : undefined,
  });

  it("passes a recorded identity exactly one suite claims", () => {
    const findings = checkStore([bakery], [{
      test: { k: "unit", s: "bakery", n: "glaze > sets" },
      file: "runtime/bakery/test/glaze.test.ts",
      commit: HERE,
    }], HERE);
    expect(findings.filter((finding) => finding.fails)).toEqual([]);
  });

  it("fails an identity no suite recognizes", () => {
    const findings = checkStore([bakery], [{
      test: { k: "unit", s: "bakery", n: "icing > sets" },
      file: "runtime/bakery/icing.test.ts",
      commit: HERE,
    }], HERE);
    expect(
      findings.some((finding) =>
        finding.fails && finding.message.includes("no suite claims")
      ),
    ).toBe(true);
  });

  it("fails an identity two suites claim", () => {
    const twin = suite({ ...bakery, id: "runner-unit" });
    const findings = checkStore([bakery, twin], [{
      test: { k: "unit", s: "bakery", n: "glaze > sets" },
      file: "runtime/bakery/test/glaze.test.ts",
      commit: HERE,
    }], HERE);
    expect(
      findings.some((finding) =>
        finding.fails && finding.message.includes("both claim")
      ),
    ).toBe(true);
  });

  it("passes two suites sharing one record surface that each claim their own units", () => {
    // A suite of the files that need a setup the others do not, beside
    // the suite of the rest, records on the same kind and scope. What has
    // to be one claimant is each identity, which the file settles.

    const icing = suite({
      id: "bakery-browser",
      units: ["runtime/bakery/test/icing.test.ts"],
      locate: (record) =>
        record.file === "runtime/bakery/test/icing.test.ts"
          ? { level: "unit", unit: record.file }
          : undefined,
    });
    const recorded = (file: string) => ({
      test: { k: "unit", s: "bakery", n: "sets" },
      file,
      commit: HERE,
    });
    const findings = checkStore([bakery, icing], [
      recorded("runtime/bakery/test/glaze.test.ts"),
      recorded("runtime/bakery/test/icing.test.ts"),
    ], HERE);
    expect(findings.filter((finding) => finding.fails)).toEqual([]);
    expect(
      checkTree([bakery, icing], [
        "runtime/bakery/test/glaze.test.ts",
        "runtime/bakery/test/icing.test.ts",
      ]).filter((finding) => finding.fails),
    ).toEqual([]);
    // Either claiming the other's file as well is two claimants again.
    const greedy = suite({
      ...icing,
      locate: (record) =>
        record.file?.startsWith("runtime/bakery/test/")
          ? { level: "unit", unit: record.file }
          : undefined,
    });
    expect(
      checkStore([bakery, greedy], [
        recorded("runtime/bakery/test/glaze.test.ts"),
      ], HERE).some((finding) =>
        finding.fails && finding.message.includes("both claim")
      ),
    ).toBe(true);
  });

  it("says nothing about the lane measuring its own setup and batches", () => {
    // The lane writes these through the same record machinery every test
    // uses, and no suite claims them: nothing enumerates them and no lane
    // can be asked to run one. Failing on them would fail every `main`
    // run the moment lanes exist.
    const findings = checkStore([bakery], [
      {
        test: { k: "gate", s: "ci", n: "ci-lane setup toolshed-baked-on" },
        commit: HERE,
      },
      {
        test: { k: "gate", s: "ci", n: "ci-lane batch workspace-unit" },
        commit: HERE,
      },
      {
        test: { k: "unit", s: "bakery", n: "glaze > sets" },
        file: "runtime/bakery/test/glaze.test.ts",
        commit: HERE,
      },
    ], HERE);
    expect(findings.filter((finding) => finding.fails)).toEqual([]);
  });

  it("still fails a gate-kind record that is not the lane's own", () => {
    const findings = checkStore([bakery], [
      {
        test: { k: "gate", s: "ci", n: "something nobody declared" },
        commit: HERE,
      },
    ], HERE);
    expect(
      findings.some((finding) =>
        finding.fails && finding.message.includes("no suite claims")
      ),
    ).toBe(true);
  });

  it("reports a unit the run never recorded rather than failing", () => {
    const findings = checkStore([bakery], [], HERE);
    expect(findings.map((finding) => finding.fails)).toEqual([false]);
    expect(findings[0]!.message).toContain("never recorded");
  });

  it("reports no gate as never recorded, since the job running it records them after", () => {
    const measured = suite({
      id: "workspace-unit",
      units: ["runtime/bakery/test/glaze.test.ts"],
      measured: [{
        member: "runtime/bakery",
        reachedBy: ["runtime/bakery/"],
        units: ["runtime/bakery/test/glaze.test.ts"],
      }],
    });
    const messages = checkStore(
      [
        measured,
        coverageGateSuite([measured], [{
          name: "runtime/bakery",
          scope: "bakery",
          sources: ["runtime/bakery"],
        }]),
      ],
      [],
      HERE,
    ).map((finding) => finding.message);
    expect(messages).toHaveLength(1);
    expect(messages[0]).toContain("workspace-unit enumerates");
  });

  it("names the job and the file a failing identity came from", () => {
    // The identity says what disagreed. Acting on it means finding the
    // thing that wrote it, and a reader has neither the artifact nor the
    // source unless the finding carries them.
    const findings = checkStore([bakery], [{
      test: { k: "unit", s: "bakery", n: "icing > sets" },
      file: "runtime/bakery/icing.test.ts",
      commit: HERE,
      from: "test-records-test-3-a1",
    }], HERE);
    expect(
      findings.filter((finding) => finding.fails).map((finding) =>
        finding.message
      ),
    ).toEqual([
      'no suite claims the recorded identity ["unit","bakery","icing > ' +
      'sets"], recorded by test-records-test-3-a1 from ' +
      "runtime/bakery/icing.test.ts",
    ]);
  });

  it("says a test naming no file may share its name with another", () => {
    // Two files in one run registering one name leave its records naming
    // neither file, and a suite of files cannot then find it.
    const findings = checkStore([bakery], [{
      test: { k: "unit", s: "bakery", n: "icing > sets" },
      commit: HERE,
      from: "test-records-test-3-a1",
    }], HERE);
    expect(
      findings.filter((finding) => finding.fails).map((finding) =>
        finding.message
      ),
    ).toEqual([
      'no suite claims the recorded identity ["unit","bakery","icing > ' +
      'sets"], recorded by test-records-test-3-a1. It names no file, which ' +
      "is what a test comes to when two files in one run register tests of " +
      "its name, among other ways",
    ]);
  });

  it("says what it knows when a failing identity names less", () => {
    // A record read from a path given directly carries no artifact, and
    // one a suite locates by name carries no file. The finding says
    // whichever it has and reads as a sentence either way.
    const gates = suite({
      id: "repo-gates",
      recordSurfaces: [{ kind: "gate", scope: "repo" }],
      units: ["deno-fmt"],
    });
    const findings = checkStore([gates], [{
      test: { k: "gate", s: "repo", n: "a gate nobody declares" },
      commit: HERE,
      from: "test-records-check-a1",
    }], HERE);
    expect(
      findings.filter((finding) => finding.fails).map((finding) =>
        finding.message
      ),
    ).toEqual([
      'no suite claims the recorded identity ["gate","repo","a gate nobody ' +
      'declares"], recorded by test-records-check-a1',
    ]);
  });

  it("names which artifact carried a commit that is not this tree's", () => {
    // Two artifacts of one download are two jobs. Which of them is from
    // another build is what somebody has to go and look at.
    const findings = checkStore([bakery], [
      {
        test: { k: "unit", s: "bakery", n: "glaze > sets" },
        file: "runtime/bakery/test/glaze.test.ts",
        commit: HERE,
        from: "test-records-test-1-a1",
      },
      {
        test: { k: "unit", s: "bakery", n: "glaze > clears" },
        commit: "9a8b7c6d",
        from: "test-records-test-2-a1",
      },
      { test: { k: "unit", s: "bakery", n: "glaze > melts" }, from: "stray" },
    ], HERE);
    expect(findings.map((finding) => finding.message)).toEqual([
      "the records name 9a8b7c6d (test-records-test-2-a1), no commit at " +
      `all from stray and this tree is ${HERE}: the store half judges a ` +
      "tree by the records that tree produced",
    ]);
  });

  it("refuses records from another commit rather than judging them", () => {
    // The change between the two commits deleted the test, so this tree
    // has no unit for an identity that run recorded. Reading the two as
    // a disagreement would fail the default branch for deleting a test.
    const findings = checkStore([bakery], [{
      test: { k: "unit", s: "bakery", n: "icing > sets" },
      file: "runtime/bakery/icing.test.ts",
      commit: "9a8b7c6d",
    }], HERE);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain("9a8b7c6d");
    expect(findings[0]!.message).not.toContain("no suite claims");
  });

  it("refuses a record that names no commit at all", () => {
    // A group with no context is a group nothing can hold to this tree,
    // so the guard cannot say whether it agrees with it.
    const findings = checkStore([bakery], [{
      test: { k: "unit", s: "bakery", n: "icing > sets" },
      file: "runtime/bakery/icing.test.ts",
    }], HERE);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain("no commit");
  });

  it("judges records from this commit", () => {
    const findings = checkStore([bakery], [{
      test: { k: "unit", s: "bakery", n: "icing > sets" },
      file: "runtime/bakery/icing.test.ts",
      commit: HERE,
    }], HERE);
    expect(
      findings.some((finding) =>
        finding.fails && finding.message.includes("no suite claims")
      ),
    ).toBe(true);
  });

  it("says nothing about a unit a configuration declares unavailable", () => {
    const withSkip = suite({
      ...bakery,
      unavailable: [{
        unit: "runtime/bakery/test/glaze.test.ts",
        reason: "the surface it exercises has not landed",
      }],
    });
    expect(checkStore([withSkip], [], HERE)).toEqual([]);
  });
});

describe("what the tree half looks at", () => {
  it("reports the surfaces the repository names, less those it says are not tests", async () => {
    // Everything the check reads about surfaces comes from the repository
    // it is handed, and nothing from the tree at its root.
    const failing = async (
      notTestSurfaces: { path: string; reason: string }[],
    ) =>
      (await check(
        {},
        bakery({
          candidateSurfaces: () =>
            Promise.resolve([
              "runtime/bakery/glaze.test.ts",
              "runtime/cellar/rack.test.ts",
            ]),
          notTestSurfaces,
        }),
      )).findings.filter((finding) => finding.fails)
        .map((finding) => finding.message);
    expect(await failing([])).toEqual([
      "runtime/cellar/rack.test.ts is claimed by no suite",
    ]);
    expect(
      await failing([
        { path: "runtime/cellar/rack.test.ts", reason: "a test drives it" },
      ]),
    ).toEqual([]);
  });

  it("holds a listed fixture to still being in the tree", () => {
    // A file that gets registered or deleted takes its line with it,
    // which is what stops the list describing a tree nobody has.
    const findings = checkTree([], [], [{
      path: "runtime/gone.test.ts",
      reason: "moved away",
    }]);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain("no longer holds it");
  });

  it("accepts everything under a listed directory, and nothing beside it", () => {
    const findings = checkTree(
      [],
      [
        "oven/fixtures/a.test.tsx",
        "oven/fixtures/deep/b.test.tsx",
        "oven/c.test.ts",
      ],
      [{ path: "oven/fixtures/", reason: "a test drives them" }],
    );
    expect(findings.map((finding) => finding.message)).toEqual([
      "oven/c.test.ts is claimed by no suite",
    ]);
  });

  it("holds a listed directory to still holding something", () => {
    const findings = checkTree([], ["oven/c.test.ts"], [{
      path: "oven/fixtures/",
      reason: "a test drives them",
    }]);
    expect(findings.map((finding) => finding.message)).toContain(
      "oven/fixtures/ is listed as a fixture and the tree no longer holds it",
    );
  });

  it("holds a listed directory to holding nothing a suite claims", () => {
    const claimed = suite({
      id: "workspace-unit",
      units: ["oven/fixtures/a.test.ts"],
    });
    const findings = checkTree([claimed], ["oven/fixtures/a.test.ts"], [{
      path: "oven/fixtures/",
      reason: "a test drives them",
    }]);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain("still listed as a fixture");
  });

  it("holds a listed fixture to still being unclaimed", () => {
    const claimed = suite({ id: "workspace-unit", units: ["a.test.ts"] });
    const findings = checkTree([claimed], ["a.test.ts"], [{
      path: "a.test.ts",
      reason: "a fixture a test drives",
    }]);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain("still listed as a fixture");
  });
});

describe("the workflow half of the drift guard", () => {
  const gates = suite({
    id: "repo-checks",
    units: ["check-icing"],
    locate: (record) =>
      record.test.k === "gate" && record.test.s === "repo" &&
        record.test.n === "check-icing"
        ? { level: "unit", unit: record.test.n }
        : undefined,
  });

  /** One step, written the way a workflow writes it. */
  function step(k: string, s: string, n: string): HandRecorded {
    return { test: { k, s, n }, where: ".github/workflows/ci.yml" };
  }

  it("fails the check on each step the repository says records by hand, and on nothing else", async () => {
    const recordedByHand = (root: string) =>
      Promise.resolve(
        root === BAKERY_ROOT ? [step("gate", "repo", "check-glaze")] : [],
      );
    const { findings } = await check({}, bakery({ recordedByHand }));
    expect(findings.map((finding) => [finding.fails, finding.message]))
      .toEqual([[
        true,
        '.github/workflows/ci.yml records ["gate","repo","check-glaze"] by ' +
        "hand, and no suite claims it, so no lane will ever run or select " +
        "it: declare it in the topology and take the step out",
      ]]);
    expect((await check({}, bakery())).findings).toEqual([]);
  });

  it("fails a step no suite claims", () => {
    // A gate wired into a job and into no suite is one no lane will run.
    const findings = checkWorkflows([gates], [
      step("gate", "repo", "check-glaze"),
    ]);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain(
      '.github/workflows/ci.yml records ["gate","repo","check-glaze"] ' +
        "by hand, and no suite claims it",
    );
  });

  it("fails a step a suite already runs in the lanes", () => {
    // The lanes run the gate already, so the step would record it twice
    // against one commit.
    const findings = checkWorkflows([gates], [
      step("gate", "repo", "check-icing"),
    ]);
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toContain(
      "which repo-checks already runs in the lanes",
    );
  });

  it("counts one identity once, however many steps write it", () => {
    const findings = checkWorkflows([gates], [
      step("gate", "repo", "check-glaze"),
      step("gate", "repo", "check-glaze"),
    ]);
    expect(findings.length).toBe(1);
  });
});

describe("reading a run's records", () => {
  it("takes every record of every report in a file", async () => {
    const at = await Deno.makeTempFile({ suffix: ".ndjson" });
    const context = {
      schema: 1,
      line: "context",
      reportId: "01GATHERTEST000000000000",
      repo: "commonfabric/bakery",
      commit: "c".repeat(40),
      dirty: false,
      env: "local",
      os: "linux",
      arch: "x86_64",
      denoVersion: "2.9.4",
      startedAt: "2026-08-17T21:00:00.000Z",
    };
    await Deno.writeTextFile(
      at,
      [
        JSON.stringify(context),
        JSON.stringify({
          line: "record",
          test: { k: "unit", s: "oven", n: "bakes" },
          outcome: "pass",
          durationMs: 1,
          file: "runtime/oven/test/bake.test.ts",
        }),
        JSON.stringify({
          line: "record",
          test: { k: "unit", s: "oven", n: "glazes", v: "server-execution" },
          outcome: "fail",
          durationMs: 2,
        }),
      ].join("\n") + "\n",
    );
    try {
      const { records } = await readRecords([at], new AliasResolver([]));
      expect(records.map((record) => record.test.n)).toEqual([
        "bakes",
        "glazes",
      ]);
      // The file the producer knew travels with the record, because it
      // is what locates a unit identity.
      expect(records[0]!.file).toBe("runtime/oven/test/bake.test.ts");
      expect(records[1]!.test.v).toBe("server-execution");
    } finally {
      await Deno.remove(at);
    }
  });

  it("reads a lane measuring itself as the lane wrote it", async () => {
    // A scope-wide alias line renames every identity in a scope, so one
    // covering the scope a lane measures itself on reaches the whole of
    // what a lane has ever written. The claim check asks which suite
    // claims a recorded identity, and no suite claims one of these.
    const at = await Deno.makeTempFile({ suffix: ".ndjson" });
    await Deno.writeTextFile(
      at,
      [
        JSON.stringify({
          schema: 1,
          line: "context",
          reportId: "01ALIASTEST00000000000000",
          repo: "commonfabric/bakery",
          commit: "c".repeat(40),
          dirty: false,
          env: "local",
          os: "linux",
          arch: "x86_64",
          denoVersion: "2.9.4",
          startedAt: "2026-08-17T21:00:00.000Z",
        }),
        JSON.stringify({
          line: "record",
          test: { k: "gate", s: "ci", n: "ci-lane batch workspace-unit" },
          outcome: "pass",
          durationMs: 92_000,
        }),
        JSON.stringify({
          line: "record",
          test: { k: "unit", s: "ci", n: "bakes" },
          outcome: "pass",
          durationMs: 1,
        }),
      ].join("\n") + "\n",
    );
    try {
      const { records } = await readRecords(
        [at],
        new AliasResolver([{
          date: "2026-08-18",
          from: { k: "gate", s: "ci" },
          to: { k: "unit", s: "oven" },
        }, {
          date: "2026-08-18",
          from: { k: "unit", s: "ci" },
          to: { k: "unit", s: "oven" },
        }]),
      );
      // A report whose context does not parse has no day to resolve an
      // alias against, which leaves every identity as written and would
      // pass this case without the reading under test running at all.
      expect(records[0]!.commit).toBe("c".repeat(40));
      expect(records.map((record) => [record.test.k, record.test.s])).toEqual([
        ["gate", "ci"],
        // The test beside it takes its rename, so the resolver was live
        // and the measurement is what went past it.
        ["unit", "oven"],
      ]);
    } finally {
      await Deno.remove(at);
    }
  });
});

describe("what the guard declines to fail on", () => {
  it("accepts a declared fixture and fails on anything else", () => {
    const findings = checkTree([], ["fixture.test.ts", "unrun.test.ts"], [{
      path: "fixture.test.ts",
      reason: "a test drives it",
    }]);
    // A fixture is not a test surface and says nothing. Everything else
    // is, so a suite has to account for it — a suite that runs it, or one
    // that holds it and says why this configuration does not.
    expect(findings.map((finding) => finding.fails)).toEqual([true]);
    expect(findings[0]!.message).toBe("unrun.test.ts is claimed by no suite");
  });

  it("counts one recorded identity once, however often it was run", () => {
    // Re-running a commit ten times says nothing new about whether the
    // topology claims what it produced.
    const bakery = suite({
      id: "workspace-unit",
      units: ["runtime/bakery/test/glaze.test.ts"],
      locate: () => ({
        level: "unit",
        unit: "runtime/bakery/test/glaze.test.ts",
      }),
    });
    const record = {
      test: { k: "unit", s: "bakery", n: "glaze > sets" },
      file: "runtime/bakery/test/glaze.test.ts",
      commit: "c1",
    };
    expect(checkStore([bakery], [record, record, record], "c1"))
      .toEqual([]);
  });
});

describe("reading a run's gathered artifacts", () => {
  /** One downloaded artifact: what a job gathered, and what it knew. */
  async function artifact(
    root: string,
    name: string,
    facts: unknown,
    names: readonly string[],
  ): Promise<void> {
    const dir = `${root}/${name}`;
    await Deno.mkdir(dir, { recursive: true });
    await Deno.writeTextFile(
      `${dir}/records.ndjson`,
      names.map((n) =>
        JSON.stringify({
          line: "record",
          test: { k: "unit", s: "oven", n },
          outcome: "pass",
          durationMs: 1,
        })
      ).join("\n") + "\n",
    );
    if (facts !== undefined) {
      await Deno.writeTextFile(`${dir}/job.json`, JSON.stringify(facts));
    }
  }

  it("reports every unclaimed identity of a run holding half a million records", async () => {
    // A lane's artifact holds a record for every test the lane ran, and
    // a mapping gone wrong leaves each of those unclaimed. Both are more
    // than one function call can take as arguments.
    const dir = await Deno.makeTempDir({ prefix: "large-" });
    const count = 500_000;
    try {
      await artifact(
        dir,
        "test-records-lane",
        { job: "Lane", commit: "c0ffee" },
        Array.from({ length: count }, (_, at) => `bakes ${at}`),
      );
      const { findings } = await check({
        store: { records: [dir], commit: "c0ffee" },
      }, bakery());
      const unclaimed = findings.filter((finding) =>
        finding.fails && finding.message.startsWith("no suite claims")
      );
      expect(unclaimed.length).toBe(count);
      expect(unclaimed.at(-1)?.message).toContain(`"bakes ${count - 1}"`);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("throws where a named path is there and cannot be read", async () => {
    // A path through a file is not missing, and reading it as a path that
    // holds no records would judge the run on less than it gathered.

    const root = await Deno.makeTempDir({ prefix: "artifacts-" });
    try {
      await Deno.writeTextFile(`${root}/records.ndjson`, "");
      await expect(
        readRecords([`${root}/records.ndjson/a`], new AliasResolver([])),
      ).rejects.toThrow(Deno.errors.NotADirectory);
      expect(
        await readRecords([`${root}/absent`], new AliasResolver([])),
      ).toEqual({ records: [], empty: [`${root}/absent`] });
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("holds a gathered artifact's records to the commit its job named", async () => {
    // A gathered artifact carries a run's records without the context a
    // report opens with, and the commit the store half holds a tree to is
    // beside them in the facts the job wrote.
    const root = await Deno.makeTempDir({ prefix: "artifacts-" });
    try {
      await artifact(root, "test-records-test-1", {
        job: "Test (1/8)",
        commit: "c0ffee",
      }, ["bakes"]);
      const { records } = await readRecords([root], new AliasResolver([]));
      expect(records.map((record) => record.commit)).toEqual(["c0ffee"]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("gives each artifact the commit its own facts name", async () => {
    // Two artifacts of one download are two jobs, and nothing says they
    // were the same run. The store half is what refuses a mixture.
    const root = await Deno.makeTempDir({ prefix: "artifacts-" });
    try {
      await artifact(root, "a", { job: "A", commit: "aaa" }, ["one"]);
      await artifact(root, "b", { job: "B", commit: "bbb" }, ["two"]);
      const { records } = await readRecords([root], new AliasResolver([]));
      expect(
        records.map((record) => [record.test.n, record.commit]).sort(),
      ).toEqual([["one", "aaa"], ["two", "bbb"]]);
      // The artifact each came from travels with it, because a failing
      // identity is one somebody has to go and find.
      expect(records.map((record) => record.from).sort()).toEqual(["a", "b"]);
      // A file named directly is named as itself: there is no artifact
      // around it to point at, and its directory is not one.
      const { records: named } = await readRecords(
        [`${root}/a/records.ndjson`],
        new AliasResolver([]),
      );
      expect(named.map((record) => record.from)).toEqual([
        `${root}/a/records.ndjson`,
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("leaves records nameless where the facts beside them name nothing", async () => {
    // Facts without a commit, facts that are not a record of a job, and
    // no facts at all, are each a file that cannot say which tree
    // produced it. The store half refuses those rather than reading them
    // as this tree's.
    const root = await Deno.makeTempDir({ prefix: "artifacts-" });
    try {
      await artifact(root, "no-commit", { job: "A" }, ["one"]);
      await artifact(root, "no-facts", undefined, ["two"]);
      await artifact(root, "blank", { job: "C", commit: "" }, ["three"]);
      await artifact(root, "null", null, ["four"]);
      await artifact(root, "bare", "c0ffee", ["five"]);
      const { records } = await readRecords([root], new AliasResolver([]));
      expect(records.map((record) => record.commit)).toEqual([
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads only the latest attempt at each job that was re-run", async () => {
    // A lane stopped at its bound ships what it finished, and a re-run of
    // it ships again under the next attempt. The run as it stands is the
    // re-run's records, beside those of every job that was not re-run.
    const root = await Deno.makeTempDir({ prefix: "artifacts-" });
    try {
      const facts = { job: "Lane", commit: "c0ffee" };
      await artifact(root, "test-records-tests-1-a1", facts, ["cut short"]);
      await artifact(root, "test-records-tests-1-a2", facts, ["bakes"]);
      await artifact(root, "test-records-tests-11-a1", facts, ["glazes"]);
      await artifact(root, "test-records-tests-2-a9", facts, ["burns"]);
      await artifact(root, "test-records-tests-2-a10", facts, ["cools"]);
      await artifact(root, "test-records-tests-3-a1", facts, ["rises"]);
      await artifact(root, "test-records-coverage-a1", facts, ["gate"]);
      await artifact(root, "not-shipped-a1", facts, ["proves"]);
      await artifact(root, "not-shipped-a2", facts, ["rests"]);
      const { records } = await readRecords([root], new AliasResolver([]));
      expect(
        records.map((record) => [record.from, record.test.n]).sort(),
      ).toEqual([
        ["not-shipped-a1", "proves"],
        ["not-shipped-a2", "rests"],
        ["test-records-coverage-a1", "gate"],
        ["test-records-tests-1-a2", "bakes"],
        ["test-records-tests-11-a1", "glazes"],
        ["test-records-tests-2-a10", "cools"],
        ["test-records-tests-3-a1", "rises"],
      ]);
      // The same holds where each artifact, or each file, is named on its
      // own.
      for (const tail of ["", "/records.ndjson"]) {
        const { records: named } = await readRecords(
          [
            `${root}/test-records-tests-1-a1${tail}`,
            `${root}/test-records-tests-1-a2${tail}`,
          ],
          new AliasResolver([]),
        );
        expect(named.map((record) => record.test.n)).toEqual(["bakes"]);
      }
      // And where the check is handed each artifact as a path of its own:
      // the superseded one is neither judged nor taken for a path that
      // arrived empty.
      const { findings } = await check({
        store: {
          records: [
            `${root}/test-records-tests-1-a1`,
            `${root}/test-records-tests-1-a2`,
          ],
          commit: "c0ffee",
        },
      }, bakery());
      const failing = findings.filter((finding) => finding.fails).map((
        finding,
      ) => finding.message);
      expect(failing.length).toBe(1);
      expect(failing[0]).toContain('"bakes"');
      // A latest attempt that recorded nothing leaves its path holding
      // nothing, whatever the attempt before it recorded.
      const rerun = `${root}/rerun`;
      await artifact(rerun, "test-records-tests-1-a1", facts, ["bakes"]);
      await artifact(rerun, "test-records-tests-1-a2", facts, []);
      const emptied = await check({
        store: { records: [rerun], commit: "c0ffee" },
      }, bakery());
      expect(
        emptied.findings.filter((finding) => finding.fails).map((finding) =>
          finding.message
        ),
      ).toEqual([
        `${rerun} hold no records, so the store half read nothing of what ` +
        "they were to carry",
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("walks a directory of them, however deep each one sits", async () => {
    // A run that produced a single artifact arrives flattened into the
    // directory above, and one that produced many arrives as a directory
    // apiece. One name covers both.
    const root = await Deno.makeTempDir({ prefix: "artifacts-" });
    try {
      await artifact(root, "nested/deep", { job: "A", commit: "aaa" }, ["one"]);
      await artifact(root, ".", { job: "B", commit: "bbb" }, ["two"]);
      const { records } = await readRecords([root], new AliasResolver([]));
      expect(records.map((record) => record.test.n).sort()).toEqual([
        "one",
        "two",
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("fails a path holding nothing beside one that holds records", async () => {
    // Each named path is a part of the run. One that arrived cannot
    // answer for one that did not, so summing them and asking whether
    // anything came back would validate a corpus only partly read.
    const dir = await Deno.makeTempDir({ prefix: "partial-" });
    try {
      await Deno.mkdir(`${dir}/present`);
      await Deno.writeTextFile(
        `${dir}/present/records.ndjson`,
        JSON.stringify({
          line: "record",
          test: { k: "unit", s: "oven", n: "bakes" },
          outcome: "pass",
          durationMs: 1,
        }) + "\n",
      );
      const missing = `${dir}/never-downloaded`;
      const { findings } = await check({
        store: { records: [`${dir}/present`, missing], commit: "c0ffee" },
      }, bakery());
      expect(
        findings.filter((finding) => finding.fails).map((finding) =>
          finding.message
        ),
      ).toEqual([
        `${missing} hold no records, so the store half read nothing of ` +
        "what they were to carry",
      ]);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("fails when the store half is asked for and finds no records", async () => {
    // A download that matched nothing, or a path misspelled, leaves the
    // guard with nothing to judge. It says so once: reporting every unit
    // the topology holds as never recorded would bury that line in
    // thousands of its own making.
    const empty = await Deno.makeTempDir({ prefix: "no-records-" });
    const missing = `${empty}/never-downloaded`;
    try {
      for (const at of [empty, missing]) {
        const { findings } = await check({
          store: { records: [at], commit: "c0ffee" },
        }, bakery());
        expect(
          findings.filter((finding) => finding.fails).map((finding) =>
            finding.message
          ),
        ).toEqual([
          `${at} hold no records, so the store half read nothing of what ` +
          "they were to carry",
        ]);
        expect(
          findings.filter((finding) =>
            finding.message.includes("never recorded")
          ),
        ).toEqual([]);
      }
    } finally {
      await Deno.remove(empty);
    }
  });

  it("finds nothing under a path that holds no records or is not there", async () => {
    const root = await Deno.makeTempDir({ prefix: "empty-artifacts-" });
    try {
      expect(await readRecords([root], new AliasResolver([]))).toEqual({
        records: [],
        empty: [root],
      });
      expect(
        await readRecords([`${root}/never-downloaded`], new AliasResolver([])),
      ).toEqual({ records: [], empty: [`${root}/never-downloaded`] });
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});

/**
 * One run's records: a context naming the commit, and one record of `test`,
 * a gate nobody declares where not given.
 */
function recordsAt(
  commit: string,
  test: { k: string; s: string; n: string } = {
    k: "gate",
    s: "repo",
    n: "a gate nobody declares",
  },
): string {
  return [
    JSON.stringify({
      line: "context",
      schema: 1,
      reportId: "01K3",
      repo: "commonfabric/bakery",
      commit,
      dirty: false,
      branch: "main",
      env: "ci",
      ci: {
        workflowRunId: "1",
        runAttempt: 1,
        workflow: "ci.yml",
        job: "Lane 1",
        event: "push",
      },
      os: "linux",
      arch: "x86_64",
      denoVersion: "2.9.4",
      startedAt: "2026-08-20T01:00:00.000Z",
    }),
    JSON.stringify({ line: "record", test, outcome: "pass", durationMs: 1 }),
  ].join("\n") + "\n";
}

describe("running the check and saying what it found", () => {
  it("runs the store half only when a run's records are named", () => {
    expect(parseCheckArgs([])).toEqual({});
    expect(parseCheckArgs(["--records", "a.ndjson", "b.ndjson"]))
      .toBeInstanceOf(UsageError);
  });

  it("reads the commit the named records were produced at", () => {
    expect(
      parseCheckArgs(["--commit", "0f1e2d3c", "--records", "a.ndjson"]),
    ).toEqual({
      store: { records: ["a.ndjson"], commit: "0f1e2d3c" },
    });
  });

  it("refuses records named without the commit they were produced at", () => {
    // Without it nothing says whether the records describe this tree, and
    // a tree read against an earlier run's records disagrees with them
    // over every test deleted since.
    expect(parseCheckArgs(["--records", "a.ndjson"])).toBeInstanceOf(
      UsageError,
    );
    expect(parseCheckArgs(["--commit", "c1"])).toBeInstanceOf(
      UsageError,
    );
  });

  it("refuses an argument it does not understand", () => {
    // A record file passed over leaves the store half judging part of a
    // run and reporting that the topology accounts for everything.
    expect(parseCheckArgs(["a.ndjson"])).toBeInstanceOf(UsageError);
    expect(parseCheckArgs(["--commit"])).toBeInstanceOf(UsageError);
    expect(parseCheckArgs(["--commit", "--records", "a"]))
      .toBeInstanceOf(UsageError);
  });

  it("says a record path may be a directory, wherever it says it", () => {
    // What `--records` takes is the contract a caller reads, and the
    // only place it is written down is this task's own text. Pinning the
    // wording is what stops it describing the argument it used to take.
    // The refusal and the usage text are read one after the other and
    // pinned one at a time, so neither can answer for the other.
    expect(parseCheckArgs(["--commit", "abc", "--records"]))
      .toEqual(new UsageError("--records takes a file or a directory of them"));
    expect(USAGE).toContain("--records <path>...");
    expect(USAGE).not.toContain("--records <file>...");
    expect(USAGE).toContain("a file of records or a directory of them");
  });

  it("refuses a flag given twice or with nothing after it", () => {
    // Taking the last of two commits, or reading `--records` with no
    // file as no store half at all, is the same silence in a different
    // place: the command line asked for something it did not get.
    expect(parseCheckArgs(["--records"])).toBeInstanceOf(UsageError);
    expect(
      parseCheckArgs(["--commit", "c1", "--commit", "c2", "--records", "a"]),
    ).toBeInstanceOf(UsageError);
    expect(
      parseCheckArgs(["--records", "a", "--records", "b", "--commit", "c1"]),
    ).toBeInstanceOf(UsageError);
  });

  it("keeps reading record files after the commit is named", () => {
    // The two flags may be written in either order, and a file after the
    // commit is a file the store half has to read.
    expect(
      parseCheckArgs(["--records", "a.ndjson", "--commit", "c1", "b.ndjson"]),
    ).toEqual({
      store: { records: ["a.ndjson", "b.ndjson"], commit: "c1" },
    });
  });

  it("says a tree it accounts for is accounted for", () => {
    const out: string[] = [];
    const err: string[] = [];
    const passed = report([], 20, {
      out: (line) => out.push(line),
      err: (line) => err.push(line),
    });
    expect(passed).toBe(true);
    expect(out[0]).toContain("20 suites");
    expect(err).toEqual([]);
  });

  it("separates what fails from what is only reported", () => {
    // A surface nobody registered fails; a test that runs nowhere is
    // reported, because registering one means deciding where it runs.
    const out: string[] = [];
    const err: string[] = [];
    const passed = report(
      [
        { fails: false, message: "a.test.ts runs nowhere" },
        { fails: true, message: "b.test.ts is claimed by no suite" },
      ],
      20,
      { out: (line) => out.push(line), err: (line) => err.push(line) },
    );
    expect(passed).toBe(false);
    expect(out).toEqual(["topology (reported): a.test.ts runs nowhere"]);
    expect(err[0]).toBe("topology: b.test.ts is claimed by no suite");
    expect(err[1]).toContain("1 test surface(s)");
  });

  it("runs the store half against the records it is given", async () => {
    const at = await Deno.makeTempFile({ suffix: ".ndjson" });
    await Deno.writeTextFile(
      at,
      recordsAt("c1"),
    );
    try {
      const { findings } = await check({
        store: { records: [at], commit: "c1" },
      }, bakery());
      expect(
        findings.some((finding) =>
          finding.fails && finding.message.includes("no suite claims")
        ),
      ).toBe(true);
    } finally {
      await Deno.remove(at);
    }
  });

  it("exits zero over a tree it accounts for and one over a tree it does not", async () => {
    // A surface nobody registered has to stop a build; a guard that only
    // printed would be a log line nobody reads.
    const log = console.log;
    const err = console.error;
    console.log = () => {};
    console.error = () => {};
    try {
      expect(await main([], bakery())).toBe(0);
      const at = await Deno.makeTempFile({ suffix: ".ndjson" });
      await Deno.writeTextFile(
        at,
        recordsAt("c1"),
      );
      try {
        expect(
          await main(["--commit", "c1", "--records", at], bakery()),
        )
          .toBe(1);
      } finally {
        await Deno.remove(at);
      }
    } finally {
      console.log = log;
      console.error = err;
    }
  });

  it("reads the working tree it runs in where no root is given", async () => {
    // A root handed to it is the one it reads, as every case above shows;
    // without one, it is the tree the current directory lies in.
    const read: string[] = [];
    const repository = bakeryRepository({
      recordedByHand: (root) => {
        read.push(root);
        return Promise.resolve([]);
      },
    });
    const log = console.log;
    console.log = () => {};
    try {
      expect(await main([], { repository })).toBe(0);
    } finally {
      console.log = log;
    }
    expect(read).toEqual([workingTreeRoot()]);
  });

  it("reads records through the alias lines of the tree at its root where none are handed to it", async () => {
    // The record names a test by the name it had before a rename, which
    // only the tree's alias line joins to the test the suite runs.
    const root = await Deno.makeTempDir({ prefix: "check-aliases-" });
    try {
      const records = join(root, "records.ndjson");
      await Deno.writeTextFile(
        records,
        recordsAt("c1", { k: "unit", s: "bakery", n: "glazes" }),
      );
      const repository = bakeryRepository({
        topology: () =>
          Promise.resolve([suite({
            id: "workspace-unit",
            units: ["runtime/bakery/glaze.test.ts"],
            locate: (record) =>
              record.test.n === "glazes evenly"
                ? { level: "unit", unit: "runtime/bakery/glaze.test.ts" }
                : undefined,
          })]),
      });
      const store = { records: [records], commit: "c1" };
      // A tree without an alias directory is refused rather than read as
      // one without renames.
      await expect(check({ store }, { repository, root })).rejects.toThrow(
        "is not an alias directory",
      );
      await Deno.mkdir(join(root, repository.aliases));
      await Deno.writeTextFile(
        join(root, repository.aliases, "glaze.test.ts.jsonl"),
        JSON.stringify({
          date: "2026-09-01",
          from: { k: "unit", s: "bakery", n: "glazes" },
          to: { k: "unit", s: "bakery", n: "glazes evenly" },
        }) + "\n",
      );
      expect(
        (await check({ store }, { repository, root })).findings,
      ).toEqual([]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("exits two on a command line it cannot act on, and says how", async () => {
    // A usage mistake is not a topology defect, and reporting it as one
    // sends somebody looking through the tree for a surface nobody
    // registered. The exit status is what tells the two apart.
    const said: string[] = [];
    const err = console.error;
    console.error = (line: string) => said.push(line);
    try {
      expect(
        await main(["--records", "a.ndjson"], bakery()),
      ).toBe(
        2,
      );
    } finally {
      console.error = err;
    }
    expect(said.join("\n")).toContain("--commit");
    expect(said.join("\n")).toContain("usage:");
  });
});
