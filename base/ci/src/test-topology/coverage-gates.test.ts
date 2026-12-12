import { expect } from "@std/expect";
import {
  COVERAGE_GATE_SUITE,
  coverageGateIdentity,
  coverageGateSuite,
  measuredSets,
  reachedSets,
} from "./coverage-gates.ts";
import type { CoverageMember } from "../repository.ts";
import type { MeasuredSet, Suite } from "./suite.ts";
import { describe, it } from "@commonfabric/test-support/test";

/** A suite carrying only what the coverage gates are built from. */
function suite(
  id: string,
  measured: MeasuredSet[],
  unavailable: Suite["unavailable"] = [],
): Suite {
  return {
    id,
    recordSurfaces: [{ kind: "unit", scope: id }],
    needs: [],
    units: measured.flatMap((set) => set.units),
    unavailable,
    whole: [],
    measured,
    locate: () => undefined,
    command: () => Promise.resolve([]),
  };
}

const bakery: MeasuredSet = {
  member: "runtime/bakery",
  reachedBy: ["runtime/bakery/"],
  units: ["runtime/bakery/glaze.test.ts", "runtime/bakery/proof.test.ts"],
};

const cellar: MeasuredSet = {
  member: "runtime/cellar",
  reachedBy: ["runtime/cellar/"],
  units: ["runtime/cellar/rack.test.ts"],
};

/** The coverage members the sets above are declared over. */
const members: CoverageMember[] = [
  { name: "runtime/bakery", scope: "bakery", sources: ["runtime/bakery"] },
  { name: "runtime/cellar", scope: "cellar", sources: ["runtime/cellar"] },
];

describe("coverage-gates", () => {
  describe("coverageGateSuite()", () => {
    const unit = suite("workspace-unit", [bakery, cellar]);
    const gates = coverageGateSuite([unit], members);

    it("holds one gate for each measured set, each a whole unit", () => {
      expect(gates.id).toBe(COVERAGE_GATE_SUITE);
      expect(gates.units).toEqual([
        "workspace-unit/runtime/bakery",
        "workspace-unit/runtime/cellar",
      ]);
      expect(gates.whole).toEqual(gates.units);
    });

    it("is reached by the paths its set declares, and by nothing else", () => {
      expect(gates.unitsForChange!(new Set(["runtime/bakery/src/oven.ts"])))
        .toEqual(["workspace-unit/runtime/bakery"]);
      expect(gates.unitsForChange!(new Set(["docs/README.md"]))).toEqual([]);
    });

    it("keeps two suites over one member apart", () => {
      const other = suite("bakery-integration", [{
        ...bakery,
        units: ["runtime/bakery/e2e.ts"],
      }]);
      const both = coverageGateSuite([unit, other], members);
      expect(both.unitsForChange!(new Set(["runtime/bakery/src/oven.ts"])))
        .toEqual([
          "bakery-integration/runtime/bakery",
          "workspace-unit/runtime/bakery",
        ]);
      expect(both.judges!.get("bakery-integration/runtime/bakery")?.units)
        .toEqual(["runtime/bakery/e2e.ts"]);
    });

    it("throws where a suite declares one member's set twice", () => {
      expect(() =>
        coverageGateSuite([suite("workspace-unit", [
          bakery,
          { ...bakery, units: ["runtime/bakery/e2e.ts"] },
          cellar,
        ])], members)
      ).toThrow(
        "the gates of workspace-unit/runtime/bakery and " +
          "workspace-unit/runtime/bakery both record as",
      );
    });

    describe("over two members of one scope", () => {
      // A member's scope is the package its records name, and two members
      // can be counted under one, such as a package's code and its tools.
      const shared: CoverageMember[] = [
        {
          name: "runtime/bakery",
          scope: "bakery",
          sources: ["runtime/bakery"],
        },
        {
          name: "runtime/bakery/tools",
          scope: "bakery",
          sources: ["runtime/bakery/tools"],
        },
      ];
      const tools: MeasuredSet = {
        member: "runtime/bakery/tools",
        reachedBy: ["runtime/bakery/tools/"],
        units: ["runtime/bakery/tools/sift.test.ts"],
      };
      const both = coverageGateSuite(
        [suite("workspace-unit", [bakery, tools])],
        shared,
      );

      it("gives each set an identity of its own", () => {
        expect(both.units).toEqual([
          "workspace-unit/runtime/bakery",
          "workspace-unit/runtime/bakery/tools",
        ]);
        expect(both.judges!.get("workspace-unit/runtime/bakery")?.identity)
          .toEqual({
            k: "gate",
            s: "bakery",
            n: "coverage-gate workspace-unit/runtime/bakery",
          });
        expect(
          both.judges!.get("workspace-unit/runtime/bakery/tools")?.identity,
        ).toEqual({
          k: "gate",
          s: "bakery",
          n: "coverage-gate workspace-unit/runtime/bakery/tools",
        });
      });

      it("locates each set's record to that set's gate alone", () => {
        for (
          const ref of measuredSets([suite("workspace-unit", [bakery, tools])])
        ) {
          expect(both.locate({ test: coverageGateIdentity(ref, shared) }))
            .toEqual({
              level: "unit",
              unit: `workspace-unit/${ref.set.member}`,
            });
        }
        expect(
          both.locate({
            test: { k: "gate", s: "bakery", n: "coverage-gate workspace-unit" },
          }),
        ).toBeUndefined();
      });
    });

    it("judges the units of its set that this configuration runs", () => {
      const partial = coverageGateSuite([suite("workspace-unit", [bakery], [
        {
          unit: "runtime/bakery/proof.test.ts",
          reason: "it needs an oven nobody has",
        },
        {
          unit: "runtime/bakery/glaze.test.ts",
          leafName: "sets twice",
          reason: "it is slow on this configuration",
        },
      ])], members);
      expect(partial.judges!.get("workspace-unit/runtime/bakery")).toEqual({
        suite: "workspace-unit",
        units: ["runtime/bakery/glaze.test.ts"],
        identity: {
          k: "gate",
          s: "bakery",
          n: "coverage-gate workspace-unit/runtime/bakery",
        },
      });
    });

    it("holds no gate for a set nothing in this configuration runs", () => {
      const none = coverageGateSuite([suite(
        "workspace-unit",
        [cellar],
        [{ unit: "runtime/cellar/rack.test.ts", reason: "no cellar here" }],
      )], members);
      expect(none.units).toEqual([]);
    });

    it("claims the record of each gate as that gate's unit", () => {
      const ref = measuredSets([unit])[0]!;
      expect(gates.locate({ test: coverageGateIdentity(ref, members) }))
        .toEqual({
          level: "unit",
          unit: "workspace-unit/runtime/bakery",
        });
    });

    it("claims no record of another kind, scope, name or configuration", () => {
      const identity = {
        k: "gate",
        s: "bakery",
        n: "coverage-gate workspace-unit/runtime/bakery",
      };
      expect(gates.locate({ test: { ...identity, k: "unit" } }))
        .toBeUndefined();
      expect(gates.locate({ test: { ...identity, s: "oven" } }))
        .toBeUndefined();
      expect(gates.locate({ test: { ...identity, n: "coverage-gate runner" } }))
        .toBeUndefined();
      expect(
        gates.locate({
          test: { ...identity, n: "coverage-gate workspace-unit" },
        }),
      ).toBeUndefined();
      expect(gates.locate({ test: { ...identity, v: "server-execution" } }))
        .toBeUndefined();
    });

    it("refuses to build a command, since no lane runs a gate", async () => {
      await expect(
        gates.command([{ unit: "workspace-unit/runtime/bakery", skip: [] }], {
          root: "/repo",
          outputDir: "/out",
          spoolDir: "/spool",
        }),
      ).rejects.toThrow("no lane runs a gate");
    });
  });

  describe("coverageGateIdentity()", () => {
    it("records a gate under the scope of the member it counts", () => {
      const ref = { suite: "workspace-unit", set: cellar };
      expect(coverageGateIdentity(ref, members)).toEqual({
        k: "gate",
        s: "cellar",
        n: "coverage-gate workspace-unit/runtime/cellar",
      });
    });

    it("throws for a set over a member the repository does not declare", () => {
      const ref = { suite: "workspace-unit", set: cellar };
      expect(() => coverageGateIdentity(ref, [members[0]!]))
        .toThrow("runtime/cellar, which is no coverage member");
    });
  });

  describe("reachedSets()", () => {
    it("lists the sets a change reaches, in the order of every set", () => {
      const suites = [suite("z-unit", [cellar]), suite("a-unit", [bakery])];
      expect(
        reachedSets(
          suites,
          new Set(["runtime/cellar/x.ts", "runtime/bakery/y.ts"]),
        ).map((ref) => `${ref.suite}/${ref.set.member}`),
      ).toEqual(["a-unit/runtime/bakery", "z-unit/runtime/cellar"]);
    });
  });
});
