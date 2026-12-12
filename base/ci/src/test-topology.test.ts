import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { platform } from "./ci-capabilities.ts";
import { coverageGateSuite } from "./test-topology/coverage-gates.ts";
import type { Suite } from "./test-topology/suite.ts";
import { platformProblem, platformShares } from "./test-topology.ts";

/** A suite on `on` whose one unit is measured over `member`. */
function measuring(id: string, on: string, member: string): Suite {
  const unit = `${member}/${id}.test.ts`;
  return {
    id,
    recordSurfaces: [{ kind: "unit", scope: id }],
    needs: ["deno", on],
    units: [unit],
    unavailable: [],
    whole: [],
    measured: [{ member, units: [unit], reachedBy: [`${member}/`] }],
    locate: (record) =>
      record.test.s === id ? { level: "unit", unit } : undefined,
    command: () => Promise.resolve([]),
  };
}

describe("test-topology", () => {
  const registry = new Map([
    ["hearth", platform("hearth", "the bakery's runners", "every-push")],
    ["kiln", platform("kiln", "the kiln's runners", "nightly")],
  ]);
  const bread = measuring("bread", "hearth", "runtime/bread");
  const pots = measuring("pots", "kiln", "runtime/pots");
  const gates = coverageGateSuite([bread, pots], [
    { name: "runtime/bread", scope: "bread", sources: ["runtime/bread"] },
    { name: "runtime/pots", scope: "pots", sources: ["runtime/pots"] },
  ]);
  const shares = platformShares([bread, pots, gates], registry);

  describe("platformShares()", () => {
    it("gives each platform its policy and its own suites, in the order of their names", () => {
      expect([...shares].map(([name, share]) => [
        name,
        share.fullRun,
        share.suites.map((suite) => suite.id),
      ])).toEqual([
        ["hearth", "every-push", ["bread", "coverage-gate"]],
        ["kiln", "nightly", ["pots", "coverage-gate"]],
      ]);
    });

    it("cuts a verdict suite down to the verdicts over the platform's suites", () => {
      const kilnGates = shares.get("kiln")!.suites[1]!;
      expect(kilnGates.units).toEqual(["pots/runtime/pots"]);
      expect(kilnGates.whole).toEqual(["pots/runtime/pots"]);
      expect([...kilnGates.judges!.keys()]).toEqual(["pots/runtime/pots"]);
      // A change reaches only the platform's own verdicts.
      const both = new Set(["runtime/bread/a.ts", "runtime/pots/a.ts"]);
      expect(kilnGates.unitsForChange!(both)).toEqual(["pots/runtime/pots"]);
      expect(gates.unitsForChange!(both)).toHaveLength(2);
      // Nor does it claim the other platform's verdict.
      const record = (scope: string) => ({
        test: {
          k: "gate",
          s: scope,
          n: `coverage-gate ${scope}/runtime/${scope}`,
        },
      });
      expect(kilnGates.locate(record("pots"))).toEqual({
        level: "unit",
        unit: "pots/runtime/pots",
      });
      expect(kilnGates.locate(record("bread"))).toBeUndefined();
      expect(gates.locate(record("bread"))).toBeDefined();
    });

    it("throws on a suite a lane runs naming no platform, or two", () => {
      const loose = { ...bread, id: "loose", needs: ["deno"] };
      expect(() => platformShares([loose], registry)).toThrow(
        "loose names no platform among its needs",
      );
      const torn = { ...bread, id: "torn", needs: ["hearth", "kiln"] };
      expect(() => platformShares([torn], registry)).toThrow(
        "torn names the platforms hearth, kiln among its needs",
      );
    });
  });

  describe("platformProblem()", () => {
    it("finds nothing wrong with a suite naming one platform, or a verdict suite naming none", () => {
      expect(platformProblem(bread, registry)).toBeUndefined();
      expect(platformProblem(gates, registry)).toBeUndefined();
      expect(platformProblem({ ...bread, needs: [] }, registry)).toBeDefined();
    });
  });
});
