import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, cfcAtom } from "@commonfabric/api/cfc";
import {
  buildCfcPolicySnapshot,
  type CfcConfClause,
  clauseSubsumes,
  commitCfcFieldValue,
  evaluateExchangeRules,
} from "@commonfabric/runner/cfc";
import {
  atomsOutsideCeiling,
  CFC_LABEL_READ_FAILED_ATOM,
} from "@commonfabric/runner/cfc/observation";

import {
  ConfClassInterner,
  CROSS_SPACE_REFERENCE_ATOM_TYPE,
  ExpiryTimerWheel,
  PUBLIC_CONF_ID,
} from "../../src/cfc/conf-interner.ts";
import { createWorkCounters } from "../../src/types.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";
const SPACE_TEAM = "did:key:z6MkTeamSpace";

describe("conf-interner", () => {
  describe("ConfClassInterner", () => {
    describe("constructor()", () => {
      it("throws when `coarseExpiryBucketSizeSec` is less than `1` or non-finite", () => {
        expect(() => new ConfClassInterner({ coarseExpiryBucketSizeSec: 0 }))
          .toThrow();
        expect(() => new ConfClassInterner({ coarseExpiryBucketSizeSec: NaN }))
          .toThrow();
      });
    });

    describe("instance members", () => {
      describe("intern()", () => {
        it("returns `PUBLIC_CONF_ID` (`0`) for an empty clause list", () => {
          const interner = new ConfClassInterner();
          expect(interner.intern([])).toBe(PUBLIC_CONF_ID);
          expect(interner.clausesOf(PUBLIC_CONF_ID)).toEqual([]);
        });

        it("returns the same `ConfClassId` for equivalent clauses regardless of alternative or clause order", () => {
          const interner = new ConfClassInterner();
          const userA = cfcAtom.user(ALICE);
          const userB = cfcAtom.user(BOB);
          const counters = createWorkCounters();

          const id1 = interner.intern(
            [{ anyOf: [userA, userB] }, userA, userA],
            counters,
          );
          const id2 = interner.intern(
            [userA, { anyOf: [userB, userA, userB] }],
            counters,
          );
          expect(id1).toBe(id2);
          expect(counters.cfcChecks).toBe(1);
        });

        it("preserves distinct `Expires` clauses and subsumed OR-clauses without §4.4.5 pre-exchange absorption", () => {
          const interner = new ConfClassInterner();
          const exp100 = cfcAtom.expires(100);
          const exp200 = cfcAtom.expires(200);
          const userA = cfcAtom.user(ALICE);
          const userB = cfcAtom.user(BOB);

          const singleExpId = interner.intern([exp100]);
          const bothExpId = interner.intern([exp100, exp200]);
          expect(bothExpId).not.toBe(singleExpId);
          expect(interner.clausesOf(bothExpId)).toHaveLength(2);

          // Selective exchange rule dropping only `Expires(200)` still finds
          // `Expires(200)` because it was not absorbed into `Expires(100)`.
          const snapshot = buildCfcPolicySnapshot([{
            id: "drop-200",
            rules: [{
              id: "drop-exp-200",
              appliesTo: exp200,
              post: { dropClause: true },
            }],
          }]);
          const exchanged = evaluateExchangeRules(
            {
              confidentiality: [
                ...interner.clausesOf(bothExpId),
              ] as CfcConfClause[],
            },
            snapshot,
          );
          expect(exchanged.label.confidentiality).toEqual([exp100]);

          const nonAbsorbedOr = interner.intern([
            userA,
            { anyOf: [userA, userB] },
          ]);
          expect(interner.clausesOf(nonAbsorbedOr)).toHaveLength(2);
        });

        it("keeps `PersonalSpace(owner)` and `User(owner)` as distinct interned classes", () => {
          const interner = new ConfClassInterner();
          const personalId = interner.intern([cfcAtom.personalSpace(ALICE)]);
          const userId = interner.intern([cfcAtom.user(ALICE)]);
          expect(personalId).not.toBe(userId);
        });
      });

      describe("coarseExpiryBucketSec()", () => {
        it("returns `Infinity` when no `Expires` atom is present and floors downward otherwise", () => {
          const interner = new ConfClassInterner({
            coarseExpiryBucketSizeSec: 60,
          });
          const noExpiryId = interner.intern([cfcAtom.user(ALICE)]);
          const expId = interner.intern([
            cfcAtom.user(ALICE),
            cfcAtom.expires(175),
          ]);
          expect(interner.coarseExpiryBucketSec(noExpiryId)).toBe(Infinity);
          expect(interner.coarseExpiryBucketSec(expId)).toBe(120);
        });
      });

      describe("joinConf()", () => {
        it("satisfies identity, idempotence, commutativity, and associativity with `O(1)` memoization", () => {
          const interner = new ConfClassInterner();
          const a = interner.intern([cfcAtom.user(ALICE)]);
          const b = interner.intern([cfcAtom.user(BOB)]);
          const c = interner.intern([cfcAtom.expires(500)]);

          expect(interner.joinConf(PUBLIC_CONF_ID, a)).toBe(a);
          expect(interner.joinConf(a, PUBLIC_CONF_ID)).toBe(a);
          expect(interner.joinConf(a, a)).toBe(a);
          expect(interner.joinConf(a, b)).toBe(interner.joinConf(b, a));
          expect(interner.joinConf(interner.joinConf(a, b), c)).toBe(
            interner.joinConf(a, interner.joinConf(b, c)),
          );

          const counters = createWorkCounters();
          const ab1 = interner.joinConf(a, b, counters);
          const ab2 = interner.joinConf(b, a, counters);
          expect(ab1).toBe(ab2);
          expect(counters.cfcChecks).toBe(0);
        });

        it("promotes cached join results into `dataClassIds` when a `boundaryCeilingOnly` operand becomes a data class", () => {
          const interner = new ConfClassInterner();
          const dataA = interner.intern([cfcAtom.user(ALICE)]);
          const ceilingB = interner.intern([cfcAtom.user(BOB)], undefined, {
            boundaryCeilingOnly: true,
          });
          expect(interner.isDataClass(dataA)).toBe(true);
          expect(interner.isDataClass(ceilingB)).toBe(false);

          const joinedWhileCeiling = interner.joinConf(dataA, ceilingB);
          expect(interner.isDataClass(joinedWhileCeiling)).toBe(false);
          expect(interner.dataClassIds).not.toContain(joinedWhileCeiling);

          const promotedB = interner.intern([cfcAtom.user(BOB)]);
          expect(promotedB).toBe(ceilingB);
          expect(interner.isDataClass(ceilingB)).toBe(true);

          const joinedAfterPromotion = interner.joinConf(dataA, promotedB);
          expect(joinedAfterPromotion).toBe(joinedWhileCeiling);
          expect(interner.isDataClass(joinedAfterPromotion)).toBe(true);
          expect(interner.dataClassIds).toContain(joinedAfterPromotion);
        });
      });

      describe("canFlowStructural()", () => {
        it("agrees with `@commonfabric/runner/cfc` `clauseSubsumes` and `atomsOutsideCeiling`", () => {
          const interner = new ConfClassInterner();
          const userA = cfcAtom.user(ALICE);
          const userB = cfcAtom.user(BOB);
          const personalA = cfcAtom.personalSpace(ALICE);
          const orAB: CfcConfClause = { anyOf: [userA, userB] };
          const emptyOr: CfcConfClause = { anyOf: [] };

          const formulas: CfcConfClause[][] = [
            [],
            [userA],
            [userB],
            [personalA],
            [orAB],
            [userA, userB],
            [emptyOr],
            [cfcAtom.expires(500)],
            [cfcAtom.expires(1000)],
            [CFC_LABEL_READ_FAILED_ATOM],
          ];
          const ids = formulas.map((f) => interner.intern(f));

          for (let i = 0; i < formulas.length; i++) {
            for (let j = 0; j < formulas.length; j++) {
              const expected = formulas[i].length === 0 ||
                atomsOutsideCeiling(formulas[i], formulas[j]).length === 0;
              expect(interner.canFlowStructural(ids[i], ids[j])).toBe(expected);
            }
          }
          expect(
            clauseSubsumes(userA, personalA) &&
              interner.canFlowStructural(
                interner.intern([personalA]),
                interner.intern([userA]),
              ),
          ).toBe(true);
        });

        it("enforces `nowSec` deadlines and memoizes repeated checks", () => {
          const interner = new ConfClassInterner();
          const exp500 = interner.intern([cfcAtom.expires(500)]);
          const exp1000 = interner.intern([cfcAtom.expires(1000)]);
          const counters = createWorkCounters();

          expect(interner.canFlowStructural(exp1000, exp500, 400, counters))
            .toBe(true);
          expect(interner.canFlowStructural(exp1000, exp500, 500, counters))
            .toBe(true);
          expect(interner.canFlowStructural(exp1000, exp500, 501, counters))
            .toBe(false);
          expect(interner.canFlowStructural(exp500, exp1000, 400, counters))
            .toBe(false);
          // Only the two distinct `(src, dst)` pairs miss the cache.
          expect(counters.cfcChecks).toBe(2);
        });
      });

      describe("redactForCrossSpace()", () => {
        it("applies §4.6.4.1 `public`, `commitment`, and `reference` modes", () => {
          const interner = new ConfClassInterner();
          const labelId = interner.intern([
            cfcAtom.user(ALICE),
            cfcAtom.space(SPACE_TEAM),
            cfcAtom.caveat("prompt-injection", {
              space: SPACE_TEAM,
              id: "of:1",
            }),
          ]);

          expect(interner.redactForCrossSpace(labelId, "public")).toBe(labelId);

          const committedId = interner.redactForCrossSpace(
            labelId,
            "commitment",
          );
          expect(committedId).not.toBe(labelId);
          const committedClauses = interner.clausesOf(committedId);
          expect(committedClauses).toContainEqual({
            type: CFC_ATOM_TYPE.User,
            subject: commitCfcFieldValue(ALICE),
          });
          expect(committedClauses).toContainEqual(cfcAtom.space(SPACE_TEAM));
          expect(
            interner.canFlowStructural(
              committedId,
              interner.intern([cfcAtom.user(ALICE), cfcAtom.space(SPACE_TEAM), {
                type: CFC_ATOM_TYPE.Caveat,
                kind: "prompt-injection",
                source: { space: SPACE_TEAM, id: "of:1" },
              }]),
            ),
          ).toBe(true);

          const refId = interner.redactForCrossSpace(labelId, "reference");
          const refClauses = interner.clausesOf(refId);
          expect(refClauses).toHaveLength(3);
          for (const clause of refClauses) {
            expect((clause as { type?: unknown }).type).toBe(
              CROSS_SPACE_REFERENCE_ATOM_TYPE,
            );
          }
          expect(
            interner.canFlowStructural(
              refId,
              interner.intern([cfcAtom.user(ALICE), cfcAtom.space(SPACE_TEAM)]),
            ),
          ).toBe(false);
        });
      });
    });
  });

  describe("ExpiryTimerWheel", () => {
    describe("constructor()", () => {
      it("throws when `tickWidthSec` is less than `1` or non-finite", () => {
        expect(() => new ExpiryTimerWheel({ tickWidthSec: 0 })).toThrow();
        expect(() => new ExpiryTimerWheel({ tickWidthSec: Infinity }))
          .toThrow();
      });
    });

    describe("instance members", () => {
      describe("schedule(), peekNextExpirySec(), cancel(), and advanceTo()", () => {
        it("orders deadlines via min-heap, updates duplicates, and retracts only expired slots on `>= 1 s` ticks", () => {
          const wheel = new ExpiryTimerWheel({ tickWidthSec: 1 });
          const slotA = { relationId: 1, primaryKey: "row-a", slotId: 0 };
          const slotB = { relationId: 1, primaryKey: "row-b", slotId: 1 };
          const slotC = { relationId: 2, primaryKey: "row-c", slotId: 0 };

          wheel.schedule(slotB, 300);
          wheel.schedule(slotA, 150);
          wheel.schedule(slotC, 200);
          expect(wheel.size).toBe(3);
          expect(wheel.peekNextExpirySec()).toBe(150);

          // Rescheduling `slotB` earlier moves it to the root without duplicating.
          wheel.schedule(slotB, 100);
          expect(wheel.size).toBe(3);
          expect(wheel.peekNextExpirySec()).toBe(100);

          expect(wheel.cancel(slotC)).toBe(true);
          expect(wheel.cancel(slotC)).toBe(false);
          expect(wheel.size).toBe(2);

          expect(wheel.advanceTo(99)).toEqual([]);
          expect(wheel.advanceTo(99.5)).toEqual([]);
          expect(wheel.advanceTo(100)).toEqual([slotB]);
          expect(wheel.size).toBe(1);
          expect(wheel.peekNextExpirySec()).toBe(150);

          // Scheduling a deadline at or below the active tick drains on a
          // repeated `advanceTo()` call at the same tick without waiting for
          // the next coarse tick.
          const slotLate = { relationId: 3, primaryKey: "row-late", slotId: 0 };
          wheel.schedule(slotLate, 100);
          expect(wheel.advanceTo(100)).toEqual([slotLate]);
          expect(wheel.size).toBe(1);

          expect(wheel.advanceTo(200)).toEqual([slotA]);
          expect(wheel.size).toBe(0);
          expect(wheel.peekNextExpirySec()).toBeUndefined();
        });
      });
    });
  });
});
