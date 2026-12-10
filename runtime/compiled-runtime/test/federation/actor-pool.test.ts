import { afterEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { join } from "@std/path";
import { cfcAtom } from "@commonfabric/api/cfc";

import {
  ConfClassInterner,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import {
  CoHostedActorPool,
  SimulatedRttTransport,
  SpaceActor,
} from "../../src/federation/mod.ts";
import { AutonomousRuleEngine, InMemoryTupleStore } from "../../src/ivm/mod.ts";
import { SqliteTupleStore } from "../../src/store/mod.ts";
import {
  type CapabilityRef,
  type ConfClassId,
  createWorkCounters,
  type RelationId,
  type RelationSchema,
  type ScalarValue,
  type StoredTuple,
  type TypedSsaFunction,
} from "../../src/types.ts";
import { encodeBinaryTuple, isCapabilityRef } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";
const SPACE_A = "did:key:z6MkSpaceA";
const SPACE_B = "did:key:z6MkSpaceB";

function makeTwoColSchema(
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
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      {
        slotId: 1,
        fieldUid: 2,
        name: "payload",
        kind: "utf8",
        nullable: false,
      },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: sharedMaxConfId,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE, BOB],
  };
}

function makeCapSchema(relationId: RelationId, name: string): RelationSchema {
  return {
    relationId,
    descriptorId: 1,
    name,
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "target", kind: "cap", nullable: false },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };
}

function makeTuple(
  relationId: RelationId,
  primaryKey: string,
  values: readonly ScalarValue[],
  confId: ConfClassId = PUBLIC_CONF_ID,
  seq = 1,
): StoredTuple {
  const header = createRowLabelHeader({
    declaredConfId: confId,
    derivedConfId: confId,
    shapeConfId: confId,
  });
  const slots = values.map((_, slotId) => ({
    slotId,
    confId,
    integId: EMPTY_INTEG_ID,
    lastSlotWriteSeq: seq,
  }));
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header,
    slots,
    values,
  };
  return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
}

function makeRuleHandler(
  name: string,
  targetRelationId: RelationId,
  targetMaxConfId: ConfClassId,
): TypedSsaFunction {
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
      { op: "const_utf8", dst: 1, value: "cascaded-ok" },
      {
        op: "write_tuple",
        relationId: targetRelationId,
        keyReg: 0,
        slotValues: [
          { slotId: 0, reg: 0 },
          { slotId: 1, reg: 1 },
        ],
        targetMaxConfId,
      },
      { op: "const_i64", dst: 2, value: 1n },
      { op: "ret", src: 2 },
    ],
  };
}

describe("actor-pool", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0, tempDirs.length)) {
      Deno.removeSync(dir, { recursive: true });
    }
  });

  describe("SimulatedRttTransport", () => {
    it("bills 0.5 RTT for one-way push, 1.0 RTT for RPC, and 1.0 parallel RTT across K concurrent calls", async () => {
      const counters = createWorkCounters();
      const wan = new SimulatedRttTransport({
        oneWayLatencyMs: 25,
        target: "wan",
        counters,
      });

      const oneWay = await wan.sendOneWay(() => "pushed");
      expect(oneWay.value).toBe("pushed");
      expect(oneWay.simulatedNetworkMs).toBe(25);
      expect(oneWay.roundTripsAdded).toBe(0.5);
      expect(counters.interServerRoundTripCount).toBe(0.5);

      const rpc = await wan.callRpc(() => 42);
      expect(rpc.value).toBe(42);
      expect(rpc.simulatedNetworkMs).toBe(50);
      expect(rpc.roundTripsAdded).toBe(1);
      expect(counters.interServerRoundTripCount).toBe(1.5);

      const parallel = await wan.callParallelRpcs([
        () => "s1",
        () => "s2",
        () => "s3",
        () => "s4",
      ]);
      expect(parallel.value).toEqual(["s1", "s2", "s3", "s4"]);
      expect(parallel.simulatedNetworkMs).toBe(50);
      expect(parallel.roundTripsAdded).toBe(1);
      expect(counters.interServerRoundTripCount).toBe(2.5);

      const empty = await wan.callParallelRpcs([]);
      expect(empty.value).toEqual([]);
      expect(empty.simulatedNetworkMs).toBe(0);
      expect(counters.interServerRoundTripCount).toBe(2.5);
    });
  });

  describe("CoHostedActorPool", () => {
    describe("readCoHostedForeignJoin()", () => {
      it("performs zero-copy 2-space foreign join under 1 ms warm and enforces grants, receipt freshness, and CFC clearance", () => {
        const pool = new CoHostedActorPool();
        const storeA = new InMemoryTupleStore(SPACE_A);
        const storeB = new InMemoryTupleStore(SPACE_B);

        const cfcA = new SplitCfcEngine();
        const cfcB = new SplitCfcEngine();
        const bobSecretB = cfcB.confInterner.intern([cfcAtom.user(BOB)]);

        const actorA = new SpaceActor({
          spaceDid: SPACE_A,
          store: storeA,
          cfcEngine: cfcA,
        });
        const actorB = new SpaceActor({
          spaceDid: SPACE_B,
          store: storeB,
          cfcEngine: cfcB,
        });
        pool.registerActor(actorA);
        pool.registerActor(actorB);

        storeA.registerSchema(makeCapSchema(1, "links"));
        storeB.registerSchema(makeTwoColSchema(2, "profiles", bobSecretB));

        const capPublic: CapabilityRef = {
          kind: "cap",
          right: "read",
          handleId: "prof-alice",
          targetSpaceDid: SPACE_B,
          grantId: "grant-1",
          linkConfId: PUBLIC_CONF_ID,
          linkIntegId: EMPTY_INTEG_ID,
        };
        const capSecret: CapabilityRef = {
          kind: "cap",
          right: "read",
          handleId: "prof-bob",
          targetSpaceDid: SPACE_B,
          grantId: "grant-1",
          linkConfId: PUBLIC_CONF_ID,
          linkIntegId: EMPTY_INTEG_ID,
        };

        storeA.commitWave({
          eventId: "seed-a",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [
            {
              relationId: 1,
              tuple: makeTuple(1, "link-1", ["link-1", capPublic]),
              weight: 1,
            },
            {
              relationId: 1,
              tuple: makeTuple(1, "link-2", ["link-2", capSecret]),
              weight: 1,
            },
          ],
          stagedOutboxIntents: [],
        });

        const publicProfile = makeTuple(2, "prof-alice", [
          "prof-alice",
          "Alice Public Bio",
        ], PUBLIC_CONF_ID);
        const bobSecretProfile = makeTuple(2, "prof-bob", [
          "prof-bob",
          "Bob Private Bio",
        ], bobSecretB);

        const commitB = storeB.commitWave({
          eventId: "seed-b",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [
            { relationId: 2, tuple: publicProfile, weight: 1 },
            { relationId: 2, tuple: bobSecretProfile, weight: 1 },
          ],
          stagedOutboxIntents: [],
        });

        actorB.securityPlane.addGrant({
          grantId: "grant-1",
          granteeDid: ALICE,
          resource: "profiles",
        });

        // Warm the join once, then measure warm zero-copy read.
        const aliceCtx = {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 1000,
        };
        pool.readCoHostedForeignJoin({
          localSpaceDid: SPACE_A,
          localRelationId: 1,
          foreignSpaceDid: SPACE_B,
          foreignRelationId: 2,
          localJoinSlotId: 1,
          viewerContext: aliceCtx,
          grantId: "grant-1",
          projectionSlotIds: [1],
        });

        const counters = createWorkCounters();
        const warmRes = pool.readCoHostedForeignJoin({
          localSpaceDid: SPACE_A,
          localRelationId: 1,
          foreignSpaceDid: SPACE_B,
          foreignRelationId: 2,
          localJoinSlotId: 1,
          viewerContext: aliceCtx,
          grantId: "grant-1",
          receiptGuards: [{
            relationId: 2,
            primaryKey: "prof-alice",
            expectedUpdatedSeq: commitB.committedSeq,
            grantId: "grant-1",
          }],
          projectionSlotIds: [1],
          counters,
        });

        expect(warmRes.status).toBe("ok");
        expect(warmRes.jsonSerializationsPerformed).toBe(0);
        expect(warmRes.jsonSchemaWalksPerformed).toBe(0);
        expect(warmRes.elapsedMs).toBeLessThan(1.0);
        expect(warmRes.matches).toHaveLength(1);
        expect(warmRes.matches[0].projectedForeignValues).toEqual([
          "Alice Public Bio",
        ]);
        expect(warmRes.matches[0].foreignTuple).toBe(
          storeB.getTuple(2, "prof-alice"),
        );

        // Stale receipt guard refuses without returning matches.
        const staleRes = pool.readCoHostedForeignJoin({
          localSpaceDid: SPACE_A,
          localRelationId: 1,
          foreignSpaceDid: SPACE_B,
          foreignRelationId: 2,
          localJoinSlotId: 1,
          viewerContext: aliceCtx,
          receiptGuards: [{
            relationId: 2,
            primaryKey: "prof-alice",
            expectedUpdatedSeq: commitB.committedSeq + 99,
          }],
        });
        expect(staleRes.status).toBe("refused");

        // Revoking the grant immediately blocks co-hosted foreign join.
        actorB.securityPlane.revokeGrant("grant-1");
        const revokedRes = pool.readCoHostedForeignJoin({
          localSpaceDid: SPACE_A,
          localRelationId: 1,
          foreignSpaceDid: SPACE_B,
          foreignRelationId: 2,
          localJoinSlotId: 1,
          viewerContext: aliceCtx,
          grantId: "grant-1",
        });
        expect(revokedRes.status).toBe("refused");

        // Public tuples (`joinedConf === PUBLIC_CONF_ID`) still undergo `checkBoundary`
        // so `boundary.requiredIntegAtoms` integrity floors are enforced.
        const floorForcedRes = pool.readCoHostedForeignJoin({
          localSpaceDid: SPACE_A,
          localRelationId: 1,
          foreignSpaceDid: SPACE_B,
          foreignRelationId: 2,
          localJoinSlotId: 1,
          viewerContext: aliceCtx,
          boundary: {
            boundaryProfileId: "display:strict-floor",
            sinkClass: "display",
            ceilingConfId: PUBLIC_CONF_ID,
            requiredIntegAtoms: ["verified-profile-floor"],
          },
        });
        expect(floorForcedRes.status).toBe("ok");
        expect(floorForcedRes.matches).toEqual([]);
      });

      it("translates foreign `IntegRecordId`s into the local table, invalidates cached source translations on actor replacement/removal, and treats `expectedHeadSeq` as a minimum watermark", () => {
        const pool = new CoHostedActorPool();
        const storeA = new InMemoryTupleStore(SPACE_A);
        const storeB = new InMemoryTupleStore(SPACE_B);

        const cfcA = new SplitCfcEngine();
        const cfcB = new SplitCfcEngine();

        // Populate `cfcA.integTable` and `cfcB.integTable` in different orders
        // so the same integer `IntegRecordId` means different atoms in each space.
        cfcA.integTable.internRecord({ hereditary: ["local-unrelated-1"] });
        cfcA.integTable.internRecord({ hereditary: ["local-unrelated-2"] });
        const foreignVerifiedIntegB = cfcB.integTable.internRecord({
          hereditary: ["foreign-verified-profile"],
        });
        const aliceConfB = cfcB.confInterner.intern([cfcAtom.user(ALICE)]);

        const actorA = new SpaceActor({
          spaceDid: SPACE_A,
          store: storeA,
          cfcEngine: cfcA,
        });
        const actorB = new SpaceActor({
          spaceDid: SPACE_B,
          store: storeB,
          cfcEngine: cfcB,
        });
        pool.registerActor(actorA);
        pool.registerActor(actorB);

        storeA.registerSchema(makeCapSchema(1, "links"));
        storeB.registerSchema(makeTwoColSchema(2, "profiles", aliceConfB));

        const capRef: CapabilityRef = {
          kind: "cap",
          right: "read",
          handleId: "prof-1",
          targetSpaceDid: SPACE_B,
          linkConfId: PUBLIC_CONF_ID,
          linkIntegId: EMPTY_INTEG_ID,
        };
        storeA.commitWave({
          eventId: "a-1",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "l-1", ["l-1", capRef]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });

        const baseTupleB = makeTuple(
          2,
          "prof-1",
          ["prof-1", "Verified Foreign Bio"],
          aliceConfB,
        );
        const verifiedTupleB = {
          ...baseTupleB,
          header: {
            ...baseTupleB.header,
            derivedIntegId: foreignVerifiedIntegB,
          },
        };
        const firstCommitB = storeB.commitWave({
          eventId: "b-1",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [{ relationId: 2, tuple: verifiedTupleB, weight: 1 }],
          stagedOutboxIntents: [],
        });

        // Unrelated second commit in Space B advances `headSeq` past `firstCommitB.committedSeq`.
        storeB.commitWave({
          eventId: "b-2",
          actorDid: ALICE,
          timeSec: 1001,
          partition: { kind: "space" },
          deltas: [{
            relationId: 2,
            tuple: makeTuple(2, "prof-2", ["prof-2", "Other"], PUBLIC_CONF_ID),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });

        const aliceCtx = {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 1002,
        };

        const joinOk = pool.readCoHostedForeignJoin({
          localSpaceDid: SPACE_A,
          localRelationId: 1,
          foreignSpaceDid: SPACE_B,
          foreignRelationId: 2,
          localJoinSlotId: 1,
          viewerContext: aliceCtx,
          receiptGuards: [{
            relationId: 2,
            primaryKey: "prof-1",
            expectedUpdatedSeq: firstCommitB.committedSeq,
            expectedHeadSeq: firstCommitB.committedSeq,
          }],
          boundary: {
            boundaryProfileId: "display:foreign-verified",
            sinkClass: "display",
            ceilingConfId: cfcA.confInterner.intern([cfcAtom.user(ALICE)]),
            requiredIntegAtoms: ["foreign-verified-profile"],
          },
        });
        expect(joinOk.status).toBe("ok");
        expect(joinOk.matches).toHaveLength(1);
        expect(
          cfcA.integTable.hereditaryAtomsOf(joinOk.matches[0].effectiveIntegId),
        ).toEqual(["foreign-verified-profile"]);

        // Watermark above live `headSeq` fails closed.
        const behindWatermark = actorB.verifyReceiptFresh(
          {
            relationId: 2,
            primaryKey: "prof-1",
            expectedHeadSeq: storeB.headSeq() + 1,
          },
          1002,
        );
        expect(behindWatermark.fresh).toBe(false);

        // Replacing `actorB` with a fresh interner where `ConfClassId 1` is
        // `User(BOB)` instead of `User(ALICE)` must invalidate `actorA`'s
        // cached source translation for `SPACE_B`.
        const storeBReplaced = new InMemoryTupleStore(SPACE_B);
        const cfcBReplaced = new SplitCfcEngine();
        const bobConfId1 = cfcBReplaced.confInterner.intern([
          cfcAtom.user(BOB),
        ]);
        expect(bobConfId1).toBe(aliceConfB);
        storeBReplaced.registerSchema(
          makeTwoColSchema(2, "profiles", bobConfId1),
        );
        storeBReplaced.commitWave({
          eventId: "b-replaced-1",
          actorDid: BOB,
          timeSec: 1003,
          partition: { kind: "space" },
          deltas: [{
            relationId: 2,
            tuple: makeTuple(
              2,
              "prof-1",
              ["prof-1", "Bob Replacement Secret"],
              bobConfId1,
            ),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });

        pool.unregisterActor(SPACE_B);
        pool.registerActor(
          new SpaceActor({
            spaceDid: SPACE_B,
            store: storeBReplaced,
            cfcEngine: cfcBReplaced,
          }),
        );

        const afterReplace = pool.readCoHostedForeignJoin({
          localSpaceDid: SPACE_A,
          localRelationId: 1,
          foreignSpaceDid: SPACE_B,
          foreignRelationId: 2,
          localJoinSlotId: 1,
          viewerContext: aliceCtx,
        });
        expect(afterReplace.status).toBe("ok");
        expect(afterReplace.matches).toEqual([]);
      });
    });

    describe("deliverCrossSpaceCascade()", () => {
      it("commits cross-space Rule cascades to SqliteTupleStore under 8 ms with §4.6.4.1 redaction, cycle breaking, and maxHops = 8", () => {
        const dir = Deno.makeTempDirSync({ prefix: "cf-cascade-" });
        tempDirs.push(dir);

        const storeA = new SqliteTupleStore({
          spaceDid: SPACE_A,
          dbPath: join(dir, "space-a.sqlite"),
        });
        const storeB = new SqliteTupleStore({
          spaceDid: SPACE_B,
          dbPath: join(dir, "space-b.sqlite"),
        });

        try {
          const confA = new ConfClassInterner();
          const cfcA = new SplitCfcEngine({ confInterner: confA });
          const aliceConfA = confA.intern([cfcAtom.user(ALICE)]);
          const actorA = new SpaceActor({
            spaceDid: SPACE_A,
            store: storeA,
            cfcEngine: cfcA,
          });

          const confB = new ConfClassInterner();
          const cfcB = new SplitCfcEngine({ confInterner: confB });
          const ruleEngineB = new AutonomousRuleEngine(storeB, cfcB);
          ruleEngineB.authorizeSponsor(ALICE);

          const expectedRedactedSrc = confA.redactForCrossSpace(
            aliceConfA,
            "reference",
          );
          const expectedRedactedB = confB.intern(
            confA.clausesOf(expectedRedactedSrc),
          );
          const targetSchemaB = makeTwoColSchema(
            20,
            "cascade_out",
            expectedRedactedB,
          );
          ruleEngineB.registerRule(
            {
              ruleId: "r:on-notice",
              sponsorDid: ALICE,
              triggerSourceId: "10",
              wakeMode: "on_event",
              handlerFn: "h_cascade",
              maxHops: 8,
              fuelBudgetPerWindow: 200,
            },
            makeRuleHandler("h_cascade", 20, expectedRedactedB),
            {
              targetRelationSchemas: [targetSchemaB],
              sharedPartitionMaxConfId: expectedRedactedB,
            },
          );

          const actorB = new SpaceActor({
            spaceDid: SPACE_B,
            store: storeB,
            cfcEngine: cfcB,
            ruleEngine: ruleEngineB,
          });

          const pool = new CoHostedActorPool();
          pool.registerActor(actorA);
          pool.registerActor(actorB);

          const sourceTuple = makeTuple(
            10,
            "msg-1",
            ["msg-1", "hello"],
            aliceConfA,
          );

          const cascadeRes = pool.deliverCrossSpaceCascade({
            sourceSpaceDid: SPACE_A,
            targetSpaceDid: SPACE_B,
            sourceTuple,
            targetRelationId: 20,
            kind: "rule-write",
            hopCount: 1,
            visitedSpaceDids: [SPACE_A],
            maxHops: 8,
            redactionMode: "reference",
            targetRuleId: "r:on-notice",
            nowSec: 1000,
          });

          expect(cascadeRes.status).toBe("delivered");
          expect(cascadeRes.elapsedMs).toBeLessThan(8.0);
          expect(cascadeRes.committedSeq).toBe(1);
          expect(cascadeRes.visitedSpaceDids).toEqual([SPACE_A, SPACE_B]);
          expect(cascadeRes.redactedConfId).toBe(expectedRedactedB);

          // Raw `User(Alice)` atom must not leak across spaces in reference mode.
          const targetClausesJson = JSON.stringify(
            confB.clausesOf(cascadeRes.redactedConfId),
          );
          expect(targetClausesJson).toContain("CrossSpaceReference");
          expect(targetClausesJson).not.toContain(ALICE);

          const written = storeB.getTuple(20, "msg-1");
          expect(written?.values).toEqual(["msg-1", "cascaded-ok"]);

          // Cycle detection prevents re-entering an already-visited space.
          const cycleRes = pool.deliverCrossSpaceCascade({
            sourceSpaceDid: SPACE_A,
            targetSpaceDid: SPACE_B,
            sourceTuple,
            targetRelationId: 20,
            kind: "rule-write",
            hopCount: 2,
            visitedSpaceDids: [SPACE_A, SPACE_B],
            targetRuleId: "r:on-notice",
            nowSec: 1000,
          });
          expect(cycleRes.status).toBe("circuit-broken-cycle");

          // Hop limit breaks cascades exceeding maxHops <= 8.
          const maxHopRes = pool.deliverCrossSpaceCascade({
            sourceSpaceDid: SPACE_A,
            targetSpaceDid: SPACE_B,
            sourceTuple,
            targetRelationId: 20,
            kind: "rule-write",
            hopCount: 9,
            visitedSpaceDids: [SPACE_A],
            maxHops: 12,
            targetRuleId: "r:on-notice",
            nowSec: 1000,
          });
          expect(maxHopRes.status).toBe("circuit-broken-max-hops");
        } finally {
          storeA.close();
          storeB.close();
        }
      });

      it("recursively redacts embedded `CapabilityRef` labels and validates statement-notice target schema, `announcedAcrossSpaces`, `writeAuthorizedPrincipals`, and CFC existence ceilings", () => {
        const storeA = new InMemoryTupleStore(SPACE_A);
        const storeB = new InMemoryTupleStore(SPACE_B);

        const confA = new ConfClassInterner();
        const cfcA = new SplitCfcEngine({ confInterner: confA });
        const aliceSecretA = confA.intern([cfcAtom.user(ALICE)]);
        const sourceIntegA = cfcA.integTable.internAtoms(["source-only-integ"]);
        const actorA = new SpaceActor({
          spaceDid: SPACE_A,
          store: storeA,
          cfcEngine: cfcA,
        });

        const confB = new ConfClassInterner();
        const cfcB = new SplitCfcEngine({ confInterner: confB });
        const expectedRedactedSrc = confA.redactForCrossSpace(
          aliceSecretA,
          "reference",
        );
        const expectedRedactedB = confB.intern(
          confA.clausesOf(expectedRedactedSrc),
        );
        const actorB = new SpaceActor({
          spaceDid: SPACE_B,
          store: storeB,
          cfcEngine: cfcB,
        });

        const pool = new CoHostedActorPool();
        pool.registerActor(actorA);
        pool.registerActor(actorB);

        const embeddedCap: CapabilityRef = {
          kind: "cap",
          right: "read",
          handleId: "item-99",
          targetSpaceDid: SPACE_B,
          linkConfId: aliceSecretA,
          linkIntegId: sourceIntegA,
        };
        const sourceTuple = makeTuple(
          10,
          "stmt-1",
          ["stmt-1", embeddedCap],
          aliceSecretA,
        );

        // 1. Unregistered target relation is refused.
        const missingRel = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 999,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          actorDid: ALICE,
          nowSec: 1000,
        });
        expect(missingRel.status).toBe("refused");
        expect(storeB.headSeq()).toBe(0);

        // 2. Owned relation (`tableKind === "relation"`) is refused for statement-notice.
        storeB.registerSchema(
          makeTwoColSchema(30, "owned_rel", expectedRedactedB),
        );
        const wrongKind = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 30,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          actorDid: ALICE,
          nowSec: 1000,
        });
        expect(wrongKind.status).toBe("refused");
        expect(storeB.headSeq()).toBe(0);

        // 3. Statement relation with `announcedAcrossSpaces: false` is refused.
        storeB.registerSchema({
          ...makeCapSchema(31, "unannounced_stmt"),
          tableKind: "statement",
          announcedAcrossSpaces: false,
          sharedPartitionMaxExistenceConfId: expectedRedactedB,
          writeAuthorizedPrincipals: [ALICE],
        });
        const unannounced = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 31,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          actorDid: ALICE,
          nowSec: 1000,
        });
        expect(unannounced.status).toBe("refused");

        // 4. Statement relation with public ceiling refuses confidential notice.
        storeB.registerSchema({
          ...makeCapSchema(32, "public_only_stmt"),
          tableKind: "statement",
          announcedAcrossSpaces: true,
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          writeAuthorizedPrincipals: [ALICE],
        });
        const ceilingExceeded = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 32,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          actorDid: ALICE,
          nowSec: 1000,
        });
        expect(ceilingExceeded.status).toBe("refused");

        // 5. Unauthorized principal is refused; authorized principal delivers with redacted embedded CapabilityRef.
        storeB.registerSchema({
          ...makeCapSchema(33, "announced_stmt"),
          tableKind: "statement",
          announcedAcrossSpaces: true,
          sharedPartitionMaxExistenceConfId: expectedRedactedB,
          writeAuthorizedPrincipals: [ALICE],
        });
        const unauthActor = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 33,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          actorDid: BOB,
          nowSec: 1000,
        });
        expect(unauthActor.status).toBe("refused");
        expect(storeB.headSeq()).toBe(0);

        const delivered = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 33,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          redactionMode: "reference",
          actorDid: ALICE,
          nowSec: 1000,
        });
        expect(delivered.status).toBe("delivered");
        const storedStmt = storeB.getTuple(33, "stmt-1")!;
        expect(isCapabilityRef(storedStmt.values[1])).toBe(true);
        if (isCapabilityRef(storedStmt.values[1])) {
          expect(storedStmt.values[1].linkConfId).toBe(expectedRedactedB);
          expect(storedStmt.values[1].linkIntegId).toBe(EMPTY_INTEG_ID);
          expect(
            JSON.stringify(confB.clausesOf(storedStmt.values[1].linkConfId)),
          ).not.toContain(ALICE);
        }

        // 6. Statement relation with empty `writeAuthorizedPrincipals: []`
        // admits any authenticated principal (matching `verifyCommitAttempt`),
        // while refusing an empty principal DID.
        storeB.registerSchema({
          ...makeCapSchema(34, "open_announced_stmt"),
          tableKind: "statement",
          announcedAcrossSpaces: true,
          sharedPartitionMaxExistenceConfId: expectedRedactedB,
          writeAuthorizedPrincipals: [],
        });
        const emptyActorRefused = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 34,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          actorDid: "",
          nowSec: 1000,
        });
        expect(emptyActorRefused.status).toBe("refused");

        const openDelivered = pool.deliverCrossSpaceCascade({
          sourceSpaceDid: SPACE_A,
          targetSpaceDid: SPACE_B,
          sourceTuple,
          targetRelationId: 34,
          kind: "statement-notice",
          hopCount: 1,
          visitedSpaceDids: [SPACE_A],
          actorDid: BOB,
          nowSec: 1000,
        });
        expect(openDelivered.status).toBe("delivered");
      });
    });

    describe("fanOutRootSummaryPull()", () => {
      it("pulls 100 warm InMemoryTupleStore spaces within 15 ms and enforces CFC boundary filtering", () => {
        const pool = new CoHostedActorPool();
        const spaceDids: string[] = [];

        for (let i = 0; i < 100; i++) {
          const spaceDid = `did:key:z6MkMemSpace${i}`;
          spaceDids.push(spaceDid);
          const store = new InMemoryTupleStore(spaceDid);
          const cfc = new SplitCfcEngine();
          const bobSecret = cfc.confInterner.intern([cfcAtom.user(BOB)]);
          store.registerSchema(makeTwoColSchema(1, "summary", bobSecret));
          store.commitWave({
            eventId: `seed-${i}`,
            actorDid: ALICE,
            timeSec: 1000,
            partition: { kind: "space" },
            deltas: [
              {
                relationId: 1,
                tuple: makeTuple(
                  1,
                  `pub-${i}`,
                  [`pub-${i}`, `Space ${i}`],
                  PUBLIC_CONF_ID,
                ),
                weight: 1,
              },
              {
                relationId: 1,
                tuple: makeTuple(
                  1,
                  `sec-${i}`,
                  [`sec-${i}`, `Secret ${i}`],
                  bobSecret,
                ),
                weight: 1,
              },
            ],
            stagedOutboxIntents: [],
          });
          pool.registerActor(
            new SpaceActor({ spaceDid, store, cfcEngine: cfc }),
          );
        }

        const aliceCtx = {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 1000,
        };

        const warmOut = pool.fanOutRootSummaryPull(spaceDids, 1, aliceCtx);
        expect(warmOut.totalSpaces).toBe(100);
        expect(warmOut.wokenColdSpaces).toBe(0);
        expect(warmOut.elapsedMs).toBeLessThan(15);
        expect(warmOut.results).toHaveLength(100);
        expect(warmOut.results[0].summaries).toHaveLength(1);
        expect(warmOut.results[0].refusedRowCount).toBe(1);
        expect(warmOut.results[99].summaries[0].primaryKey).toBe("pub-99");
      });

      it("wakes 100 COLD SqliteTupleStore spaces on disk within 250 ms", () => {
        const dir = Deno.makeTempDirSync({ prefix: "cf-weaver-100-" });
        tempDirs.push(dir);

        const pool = new CoHostedActorPool();
        const stores: SqliteTupleStore[] = [];
        const spaceDids: string[] = [];

        try {
          for (let i = 0; i < 100; i++) {
            const spaceDid = `did:key:z6MkSqlSpace${i}`;
            spaceDids.push(spaceDid);
            const store = new SqliteTupleStore({
              spaceDid,
              dbPath: join(dir, `space-${i}.sqlite`),
            });
            stores.push(store);
            store.registerSchema(makeTwoColSchema(1, "summary"));
            store.commitWave({
              eventId: `seed-${i}`,
              actorDid: ALICE,
              timeSec: 1000,
              partition: { kind: "space" },
              deltas: [{
                relationId: 1,
                tuple: makeTuple(1, `root-${i}`, [`root-${i}`, `Title ${i}`]),
                weight: 1,
              }],
              stagedOutboxIntents: [],
            });
            store.parkCold();
            pool.registerActor(new SpaceActor({ spaceDid, store }));
          }

          expect(stores.every((s) => s.isParkedCold())).toBe(true);

          const aliceCtx = {
            viewerPrincipal: ALICE,
            trustsFlowPrecisionVerifier: true,
            viewerEpoch: 1,
            policyEpoch: 1,
            grantEpoch: 1,
            nowSec: 1000,
          };

          const coldOut = pool.fanOutRootSummaryPull(spaceDids, 1, aliceCtx);
          expect(coldOut.totalSpaces).toBe(100);
          expect(coldOut.wokenColdSpaces).toBe(100);
          expect(coldOut.elapsedMs).toBeLessThan(250);
          expect(coldOut.results.every((r) => r.status === "ok")).toBe(true);
          expect(coldOut.results[42].summaries[0].values[1]).toBe("Title 42");
          expect(stores.every((s) => !s.isParkedCold())).toBe(true);
        } finally {
          for (const store of stores) {
            store.close();
          }
        }
      });
    });
  });
});
