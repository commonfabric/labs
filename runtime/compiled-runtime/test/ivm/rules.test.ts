import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { cfcAtom } from "@commonfabric/api/cfc";

import {
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import { AutonomousRuleEngine, InMemoryTupleStore } from "../../src/ivm/mod.ts";
import type {
  ConfClassId,
  RelationId,
  RelationSchema,
  StoredTuple,
  TypedSsaFunction,
} from "../../src/types.ts";
import { encodeBinaryTuple } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const SPACE_MAIN = "did:key:z6MkMainSpace";

function makeSchema(
  relationId: RelationId,
  name: string,
  sharedMaxConfId: ConfClassId = PUBLIC_CONF_ID,
): RelationSchema {
  return {
    relationId,
    descriptorId: 1,
    name,
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "val", kind: "utf8", nullable: false },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: sharedMaxConfId,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };
}

function makeTriggerTuple(
  relationId: RelationId,
  primaryKey: string,
  val: string,
  confId: ConfClassId,
  integId = EMPTY_INTEG_ID,
): StoredTuple {
  const header = createRowLabelHeader({
    declaredConfId: confId,
    derivedConfId: confId,
    derivedIntegId: integId,
    shapeConfId: confId,
  });
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: 1,
    opIdx: 0,
    updatedSeq: 1,
    header,
    slots: [{
      slotId: 0,
      confId,
      integId,
      lastSlotWriteSeq: 1,
    }],
    values: [val],
  };
  return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
}

function makeWriteHandler(
  name: string,
  targetRelationId: RelationId,
  targetMaxConfId: ConfClassId,
): TypedSsaFunction {
  // Never reads the trigger row: writes a constant string using allocate_seq.
  return {
    name,
    role: "handler",
    paramTypes: ["utf8"],
    returnType: "i64",
    registerCount: 3,
    maxFuel: 20,
    declaredReadRelations: [],
    declaredWriteRelations: [targetRelationId],
    instructions: [
      { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
      { op: "const_utf8", dst: 1, value: "derived-output" },
      {
        op: "write_tuple",
        relationId: targetRelationId,
        keyReg: 0,
        slotValues: [{ slotId: 0, reg: 1 }],
        targetMaxConfId,
      },
      { op: "allocate_seq", dst: 2, counterKey: "seq" },
      { op: "ret", src: 2 },
    ],
  };
}

describe("rules", () => {
  describe("AutonomousRuleEngine", () => {
    it("fires every delta in on_event mode and cancels opposing +1/-1 deltas in coalesce mode", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const engine = new AutonomousRuleEngine(store, cfc);
      engine.authorizeSponsor(ALICE);

      const targetSchema = makeSchema(10, "out");
      const handler = makeWriteHandler("h1", 10, PUBLIC_CONF_ID);

      engine.registerRule(
        {
          ruleId: "r:on-event",
          sponsorDid: ALICE,
          triggerSourceId: "1",
          wakeMode: "on_event",
          handlerFn: "h1",
          maxHops: 4,
          fuelBudgetPerWindow: 100,
        },
        handler,
        { targetRelationSchemas: [targetSchema] },
      );

      engine.registerRule(
        {
          ruleId: "r:coalesce",
          sponsorDid: ALICE,
          triggerSourceId: "1",
          wakeMode: "coalesce",
          handlerFn: "h1",
          maxHops: 4,
          fuelBudgetPerWindow: 100,
        },
        handler,
        { targetRelationSchemas: [targetSchema] },
      );

      const row = makeTriggerTuple(1, "k1", "hello", PUBLIC_CONF_ID);
      const opposing = [
        {
          relationId: 1,
          primaryKey: "k1",
          weight: 1 as const,
          postImage: row,
        },
        {
          relationId: 1,
          primaryKey: "k1",
          weight: -1 as const,
          preImage: row,
        },
      ];

      engine.enqueueTriggerDeltas("r:on-event", opposing);
      engine.enqueueTriggerDeltas("r:coalesce", opposing);

      const onEventResults = engine.firePending({ ruleId: "r:on-event" });
      const coalesceResults = engine.firePending({ ruleId: "r:coalesce" });

      expect(onEventResults).toHaveLength(2);
      expect(onEventResults.every((r) => r.status === "fired")).toBe(true);
      expect(coalesceResults).toHaveLength(0);

      const cancelled = engine
        .activationJournal()
        .filter((e) => e.ruleId === "r:coalesce");
      expect(cancelled).toHaveLength(1);
      expect(cancelled[0].status).toBe("coalesced-cancelled");
    });

    it("preserves eviction-proof §8.9.2 initialPcConfId across cache eviction and routes confidential rules to userSeq", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const engine = new AutonomousRuleEngine(store, cfc);
      engine.authorizeSponsor(ALICE);

      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const pubSchema = makeSchema(10, "pubOut", PUBLIC_CONF_ID);
      const privSchema = makeSchema(11, "privOut", aliceConf);

      // Handler never re-reads the trigger row, yet attempts to write PUBLIC_CONF_ID.
      const leakHandler = makeWriteHandler("leak", 10, PUBLIC_CONF_ID);
      const safeHandler = makeWriteHandler("safe", 11, aliceConf);

      engine.registerRule(
        {
          ruleId: "r:leak",
          sponsorDid: ALICE,
          triggerSourceId: "1",
          wakeMode: "on_event",
          handlerFn: "leak",
          maxHops: 4,
          fuelBudgetPerWindow: 100,
        },
        leakHandler,
        {
          targetRelationSchemas: [pubSchema],
          sharedPartitionMaxConfId: PUBLIC_CONF_ID,
        },
      );

      engine.registerRule(
        {
          ruleId: "r:priv-ok",
          sponsorDid: ALICE,
          triggerSourceId: "1",
          wakeMode: "on_event",
          handlerFn: "safe",
          maxHops: 4,
          fuelBudgetPerWindow: 100,
        },
        safeHandler,
        {
          targetRelationSchemas: [privSchema],
          sharedPartitionMaxConfId: PUBLIC_CONF_ID,
        },
      );

      const secretTrigger = makeTriggerTuple(1, "sec:1", "secret", aliceConf);
      engine.enqueueTriggerDeltas("r:leak", [{
        relationId: 1,
        primaryKey: "sec:1",
        weight: 1,
        postImage: secretTrigger,
      }]);
      engine.enqueueTriggerDeltas("r:priv-ok", [{
        relationId: 1,
        primaryKey: "sec:1",
        weight: 1,
        postImage: secretTrigger,
      }]);

      // Evict all in-memory caches before firing!
      engine.evictCaches();

      const leakRes = engine.firePending({ ruleId: "r:leak" });
      expect(leakRes).toHaveLength(1);
      expect(leakRes[0].status).toBe("refused");
      expect(leakRes[0].initialPcConfId).toBe(aliceConf);
      expect(leakRes[0].reason).toContain("CFC_FLOW_VIOLATION");

      // Safe confidential rule commits to Alice's user partition without advancing shared headSeq().
      const safeRes = engine.firePending({ ruleId: "r:priv-ok" });
      expect(safeRes).toHaveLength(1);
      expect(safeRes[0].status).toBe("fired");
      expect(safeRes[0].initialPcConfId).toBe(aliceConf);
      expect(safeRes[0].partition).toEqual({ kind: "user", ownerDid: ALICE });
      expect(store.headSeq()).toBe(0);
      expect(store.userHeadSeq(ALICE)).toBe(1);
      expect(
        store.getTuple(11, "sec:1", { userPartitionDid: ALICE })?.header
          .derivedConfId,
      ).toBe(aliceConf);
    });

    it("halts immediately on sponsor revocation, isolates fuel budgets per (ruleId, ceilingConfId), and breaks cascades at maxHops <= 8", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const engine = new AutonomousRuleEngine(store, cfc);
      engine.authorizeSponsor(ALICE);

      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const targetSchema = makeSchema(10, "out", aliceConf);
      // Handler uses 5 instructions per firing (load_arg, const_utf8, write_tuple, allocate_seq, ret).
      const handler = makeWriteHandler("h", 10, aliceConf);

      engine.registerRule(
        {
          ruleId: "r:budget",
          sponsorDid: ALICE,
          triggerSourceId: "1",
          wakeMode: "on_event",
          handlerFn: "h",
          maxHops: 20,
          fuelBudgetPerWindow: 6,
        },
        handler,
        {
          targetRelationSchemas: [targetSchema],
          sharedPartitionMaxConfId: aliceConf,
        },
      );

      // 1. Public firing uses 5 fuel (< 6). Second public firing exceeds 6.
      const pubRow = makeTriggerTuple(1, "p1", "pub", PUBLIC_CONF_ID);
      engine.enqueueTriggerDeltas("r:budget", [
        { relationId: 1, primaryKey: "p1", weight: 1, postImage: pubRow },
        { relationId: 1, primaryKey: "p2", weight: 1, postImage: pubRow },
      ]);
      const pubResults = engine.firePending({
        ruleId: "r:budget",
        nowSec: 1000,
      });
      expect(pubResults[0].status).toBe("fired");
      expect(pubResults[1].status).toBe("refused");
      expect(pubResults[1].reason).toContain("FUEL_BUDGET_EXCEEDED");

      // Confidential trigger under aliceConf has an isolated fuel budget and succeeds!
      const privRow = makeTriggerTuple(1, "s1", "priv", aliceConf);
      engine.enqueueTriggerDeltas("r:budget", [{
        relationId: 1,
        primaryKey: "s1",
        weight: 1,
        postImage: privRow,
      }]);
      const privResults = engine.firePending({
        ruleId: "r:budget",
        nowSec: 1000,
      });
      expect(privResults[0].status).toBe("fired");
      expect(engine.fuelUsedInWindow("r:budget", PUBLIC_CONF_ID, 1000)).toBe(5);
      expect(engine.fuelUsedInWindow("r:budget", aliceConf, 1000)).toBe(5);

      // 2. Cascade hop limit clamps manifest.maxHops=20 at system ceiling 8.
      const hop8 = engine.runCascadeStep(
        "r:budget",
        [{ relationId: 1, primaryKey: "h8", weight: 1, postImage: pubRow }],
        8,
        2000,
      );
      expect(hop8[0].status).toBe("fired");

      const hop9 = engine.runCascadeStep(
        "r:budget",
        [{ relationId: 1, primaryKey: "h9", weight: 1, postImage: pubRow }],
        9,
        2000,
      );
      expect(hop9[0].status).toBe("refused");
      expect(hop9[0].reason).toContain("MAX_HOPS_EXCEEDED");

      // 3. Sponsor revocation halts rule immediately before next firing.
      engine.revokeSponsor(ALICE);
      engine.enqueueTriggerDeltas("r:budget", [{
        relationId: 1,
        primaryKey: "after-revoke",
        weight: 1,
        postImage: pubRow,
      }]);
      const revokedRes = engine.firePending({
        ruleId: "r:budget",
        nowSec: 2000,
      });
      expect(revokedRes[0].status).toBe("halted-sponsor-revoked");
      expect(engine.ruleStatus("r:budget")).toBe("halted-sponsor-revoked");
    });
  });
});
