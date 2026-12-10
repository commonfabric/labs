import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import {
  COVERAGE_GATE_SUITE,
  coverageGateIdentity,
  measuredSets,
} from "@commonfabric/ci/coverage-gates";
import { claimsFor } from "@commonfabric/ci/topology";
import { describe, it } from "@commonfabric/test-support/test";
import { loadTopology } from "../test-topology.ts";
import { coverageMembers } from "./unit.ts";

const root = fromFileUrl(new URL("../..", import.meta.url)).replace(/\/$/, "");

describe("coverage-gates", () => {
  // The library's own tests build the coverage-gate suite from fixtures;
  // this one holds it to the suites and members of this repository.

  describe("the coverage gates in the repository's own topology", () => {
    it("holds a gate for every measured set, and one suite claims each", async () => {
      const suites = await loadTopology(root);
      const members = await coverageMembers(root);
      const gates = suites.find((one) => one.id === COVERAGE_GATE_SUITE)!;
      const sets = measuredSets(suites);
      expect(sets.length).toBeGreaterThan(0);
      expect(gates.units).toHaveLength(sets.length);
      for (const ref of sets) {
        const claims = claimsFor(suites, {
          test: coverageGateIdentity(ref, members),
        });
        expect(claims.map((claim) => claim.suite.id)).toEqual([
          COVERAGE_GATE_SUITE,
        ]);
      }
    });
  });
});
