import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, type CfcAtom, cfcAtom } from "@commonfabric/api/cfc";
import {
  buildCfcTrustConfig,
  createTrustResolver,
} from "@commonfabric/runner/cfc";

import {
  classifyIntegrityAtom,
  EMPTY_INTEG_ID,
  IntegRecordTable,
  ValueWitnessRegistry,
} from "../../src/cfc/integ-record.ts";

const ALICE = "did:key:z6MkAlice";
const VERIFIER = "did:key:z6MkVerifier";
const CONCEPT_TRUSTED = "https://example.org/concepts/TrustedScreener";

describe("integ-record", () => {
  describe("IntegRecordTable", () => {
    describe("constructor()", () => {
      it("initializes `EMPTY_INTEG_ID` (`0`) with empty sorted `Uint32Array` slices", () => {
        const table = new IntegRecordTable();
        const empty = table.recordOf(EMPTY_INTEG_ID);
        expect(empty.id).toBe(EMPTY_INTEG_ID);
        expect(empty.hereditary.length).toBe(0);
        expect(empty.valueBound.length).toBe(0);
        expect(empty.provenance.length).toBe(0);
      });
    });

    describe("instance members", () => {
      describe("internAtom() and internRecord()", () => {
        it("supports more than 100 distinct parameterized integrity atoms without a 64-bit bitmask ceiling", () => {
          const registry = new ValueWitnessRegistry();
          const table = new IntegRecordTable(registry);
          const atoms: string[] = [];
          for (let i = 0; i < 140; i++) {
            atoms.push(`param-atom:${i}`);
          }
          const fullId = table.internRecord({
            hereditary: atoms.slice(0, 70),
            valueBound: atoms.slice(70, 120),
            provenance: atoms.slice(120, 140),
          });
          expect(table.atomCount).toBe(140);
          const rec = table.recordOf(fullId);
          expect(rec.hereditary.length).toBe(70);
          expect(rec.valueBound.length).toBe(50);
          expect(rec.provenance.length).toBe(20);
          expect(
            table.satisfiesRequiredFloor(fullId, [
              "param-atom:0",
              "param-atom:69",
            ]),
          ).toBe(true);
          expect(
            table.satisfiesRequiredFloor(fullId, ["param-atom:70"]),
          ).toBe(false);
          for (const atomId of rec.valueBound) {
            registry.bind("row-1", 0, 1, atomId);
          }
          expect(
            table.satisfiesRequiredFloor(
              fullId,
              [
                "param-atom:0",
                "param-atom:69",
                "param-atom:70",
                "param-atom:119",
              ],
              {
                entityKey: "row-1",
                slotId: 0,
                currentSlotWriteSeq: 1,
              },
            ),
          ).toBe(true);
          expect(
            table.satisfiesRequiredFloor(fullId, ["param-atom:120"], {
              entityKey: "row-1",
              slotId: 0,
              currentSlotWriteSeq: 1,
            }),
          ).toBe(false);
        });

        it("throws when re-interning an atom under a conflicting `propagationClass`", () => {
          const table = new IntegRecordTable();
          const id = table.internAtom("domain-claim", "hereditary");
          expect(table.internAtom("domain-claim", "hereditary")).toBe(id);
          expect(table.internAtom("domain-claim")).toBe(id);
          expect(() => table.internAtom("domain-claim", "value-bound")).toThrow(
            /propagationClass/,
          );
          expect(() => table.internAtom("domain-claim", "provenance")).toThrow(
            /propagationClass/,
          );
        });

        it("classifies `CfcAtom` families into `hereditary`, `value-bound`, and `provenance`", () => {
          const table = new IntegRecordTable();
          const policyCertified: CfcAtom = {
            type: CFC_ATOM_TYPE.PolicyCertified,
            policy: "strict",
          };
          const screened = cfcAtom.caveatScreened({
            kind: "prompt-injection",
            source: "https://example.org/src",
            stage: "value",
            detector: { name: "det" },
            verdict: "pass",
            valueRef: "ref-1",
          });
          const hasRole = cfcAtom.hasRole(ALICE, "did:key:z6MkSpace", "reader");

          expect(classifyIntegrityAtom(policyCertified)).toBe("hereditary");
          expect(classifyIntegrityAtom(screened)).toBe("value-bound");
          expect(classifyIntegrityAtom(hasRole)).toBe("provenance");

          const id = table.internAtoms([policyCertified, screened, hasRole]);
          expect(table.hereditaryAtomsOf(id)).toEqual([policyCertified]);
          expect(table.valueBoundAtomsOf(id)).toEqual([screened]);
          expect(table.provenanceAtomsOf(id)).toEqual([hasRole]);
        });
      });

      describe("recordOf()", () => {
        it("returns defensive `Uint32Array` copies so caller mutations cannot corrupt interned records", () => {
          const table = new IntegRecordTable();
          const id = table.internRecord({
            hereditary: ["h-safe"],
            valueBound: ["v-safe"],
            provenance: ["p-safe"],
          });
          const leaked = table.recordOf(id);
          leaked.hereditary[0] = 999_999;
          leaked.valueBound[0] = 999_999;
          leaked.provenance[0] = 999_999;

          const fresh = table.recordOf(id);
          expect(fresh.hereditary[0]).not.toBe(999_999);
          expect(fresh.valueBound[0]).not.toBe(999_999);
          expect(fresh.provenance[0]).not.toBe(999_999);
          expect(table.hereditaryAtomsOf(id)).toEqual(["h-safe"]);
          expect(table.valueBoundAtomsOf(id)).toEqual(["v-safe"]);
          expect(table.provenanceAtomsOf(id)).toEqual(["p-safe"]);
          expect(table.satisfiesRequiredFloor(id, ["h-safe"])).toBe(true);
          expect(table.satisfiesRequiredFloor(id, ["v-safe"])).toBe(false);
        });
      });

      describe("exactCopy(), projectGraphIr(), transformValue(), and meetBranchPc()", () => {
        it("applies all four CFC integrity transitions accurately", () => {
          const table = new IntegRecordTable();
          const recA = table.internRecord({
            hereditary: ["h1", "h2"],
            valueBound: ["v1", "v2"],
            provenance: ["p1", "p2"],
          });
          const recB = table.internRecord({
            hereditary: ["h2", "h3"],
            valueBound: ["v2", "v3"],
            provenance: ["p2", "p3"],
          });

          // 1. exactCopy retains all three slices.
          expect(table.exactCopy(recA)).toBe(recA);

          // 2. projectGraphIr retains hereditary + projected valueBound, drops provenance.
          const projectedAll = table.projectGraphIr(recA);
          expect(table.hereditaryAtomsOf(projectedAll)).toEqual(["h1", "h2"]);
          expect(table.valueBoundAtomsOf(projectedAll)).toEqual(["v1", "v2"]);
          expect(table.provenanceAtomsOf(projectedAll)).toEqual([]);

          const projectedFiltered = table.projectGraphIr(
            recA,
            (atom) => atom === "v2",
          );
          expect(table.hereditaryAtomsOf(projectedFiltered)).toEqual([
            "h1",
            "h2",
          ]);
          expect(table.valueBoundAtomsOf(projectedFiltered)).toEqual(["v2"]);
          expect(table.provenanceAtomsOf(projectedFiltered)).toEqual([]);

          // 3. transformValue intersects hereditary across non-empty inputs and drops valueBound + provenance.
          expect(table.transformValue([])).toBe(EMPTY_INTEG_ID);
          const transformed = table.transformValue([recA, recB]);
          expect(table.hereditaryAtomsOf(transformed)).toEqual(["h2"]);
          expect(table.valueBoundAtomsOf(transformed)).toEqual([]);
          expect(table.provenanceAtomsOf(transformed)).toEqual([]);
          expect(table.transformValue([recA, EMPTY_INTEG_ID])).toBe(
            EMPTY_INTEG_ID,
          );

          // 4. meetBranchPc intersects all three slices pairwise and commutes.
          const metAB = table.meetBranchPc(recA, recB);
          const metBA = table.meetBranchPc(recB, recA);
          expect(metAB).toBe(metBA);
          expect(table.hereditaryAtomsOf(metAB)).toEqual(["h2"]);
          expect(table.valueBoundAtomsOf(metAB)).toEqual(["v2"]);
          expect(table.provenanceAtomsOf(metAB)).toEqual(["p2"]);
        });
      });

      describe("satisfiesRequiredFloor()", () => {
        it("checks `hereditary` and witness-validated `valueBound` while rejecting unvalidated `valueBound`, `provenance`, and smuggled `Concept` atoms", () => {
          const registry = new ValueWitnessRegistry();
          const table = new IntegRecordTable(registry);
          const gps = { type: "https://example.org/atoms/GPSMeasurement" };
          const trustConfig = buildCfcTrustConfig({
            statements: [{
              concrete: gps,
              implements: CONCEPT_TRUSTED,
              verifier: VERIFIER,
            }],
            delegations: [{
              delegator: ALICE,
              verifier: VERIFIER,
              concepts: [CONCEPT_TRUSTED],
            }],
          });
          const trustResolver = createTrustResolver(trustConfig);

          const gpsAtomId = table.internAtom(gps, "value-bound");
          const validId = table.internRecord({
            hereditary: ["h-ok"],
            valueBound: [gps],
            provenance: ["prov-only"],
          });
          expect(table.satisfiesRequiredFloor(validId, ["prov-only"])).toBe(
            false,
          );
          // Without a bound witness or without `liveContext`, `valueBound`
          // atoms do not satisfy integrity floors.
          expect(
            table.satisfiesRequiredFloor(
              validId,
              [{ type: CFC_ATOM_TYPE.Concept, uri: CONCEPT_TRUSTED }],
            ),
          ).toBe(false);
          expect(
            table.satisfiesRequiredFloor(
              validId,
              [{ type: CFC_ATOM_TYPE.Concept, uri: CONCEPT_TRUSTED }],
              {
                entityKey: "e1",
                slotId: 0,
                currentSlotWriteSeq: 1,
                trustResolver,
                actingPrincipal: ALICE,
              },
            ),
          ).toBe(false);
          const unbackedTable = new IntegRecordTable();
          const unbackedId = unbackedTable.internRecord({
            valueBound: [gps],
          });
          expect(
            unbackedTable.satisfiesRequiredFloor(
              unbackedId,
              [gps],
              {
                entityKey: "e1",
                slotId: 0,
                currentSlotWriteSeq: 1,
              },
            ),
          ).toBe(false);

          registry.bind("e1", 0, 1, gpsAtomId);
          expect(
            table.satisfiesRequiredFloor(
              validId,
              [{ type: CFC_ATOM_TYPE.Concept, uri: CONCEPT_TRUSTED }],
              {
                entityKey: "e1",
                slotId: 0,
                currentSlotWriteSeq: 1,
                trustResolver,
                actingPrincipal: ALICE,
              },
            ),
          ).toBe(true);

          // Smuggled literal Concept atom in carried integrity never satisfies a Concept floor.
          const smuggledAtom = {
            type: CFC_ATOM_TYPE.Concept,
            uri: CONCEPT_TRUSTED,
          };
          const smuggledAtomId = table.internAtom(smuggledAtom, "value-bound");
          const smuggledId = table.internRecord({
            valueBound: [smuggledAtom],
          });
          registry.bind("e1", 0, 1, smuggledAtomId);
          expect(
            table.satisfiesRequiredFloor(
              smuggledId,
              [{ type: CFC_ATOM_TYPE.Concept, uri: CONCEPT_TRUSTED }],
              {
                entityKey: "e1",
                slotId: 0,
                currentSlotWriteSeq: 1,
                trustResolver,
                actingPrincipal: ALICE,
              },
            ),
          ).toBe(false);
        });
      });
    });
  });

  describe("ValueWitnessRegistry", () => {
    describe("instance members", () => {
      describe("bind() and isValid()", () => {
        it("invalidates stale value-bound witnesses in `O(1)` when `currentSlotWriteSeq` advances", () => {
          const registry = new ValueWitnessRegistry();
          const table = new IntegRecordTable(registry);

          const gpsAtomId = table.internAtom(
            "GPSMeasurement(family)",
            "value-bound",
          );
          const caveatAtomId = table.internAtom(
            "CaveatScreened(family)",
            "value-bound",
          );
          const integId = table.internRecord({
            hereditary: ["PolicyCertified(base)"],
            valueBound: ["GPSMeasurement(family)", "CaveatScreened(family)"],
          });

          // Bind witnesses to slot 2 at write sequence 5 without minting per-value atom IDs.
          registry.bind("entity-42", 2, 5, gpsAtomId);
          registry.bind("entity-42", 2, 5, caveatAtomId);
          expect(registry.size).toBe(2);

          expect(
            table.satisfiesRequiredFloor(
              integId,
              ["PolicyCertified(base)", "GPSMeasurement(family)"],
              {
                entityKey: "entity-42",
                slotId: 2,
                currentSlotWriteSeq: 5,
              },
            ),
          ).toBe(true);

          // A later write advances slot 2 to sequence 6: value-bound witnesses
          // become stale immediately while hereditary claims remain valid.
          expect(registry.isValid("entity-42", 2, gpsAtomId, 6)).toBe(false);
          expect(
            table.satisfiesRequiredFloor(
              integId,
              ["GPSMeasurement(family)"],
              {
                entityKey: "entity-42",
                slotId: 2,
                currentSlotWriteSeq: 6,
              },
            ),
          ).toBe(false);
          expect(
            table.satisfiesRequiredFloor(
              integId,
              ["PolicyCertified(base)"],
              {
                entityKey: "entity-42",
                slotId: 2,
                currentSlotWriteSeq: 6,
              },
            ),
          ).toBe(true);

          expect(registry.invalidateSlot("entity-42", 2)).toBe(true);
          expect(registry.size).toBe(0);
        });
      });
    });
  });
});
