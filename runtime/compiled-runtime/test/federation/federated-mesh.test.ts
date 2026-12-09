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
  DemandConfidentialityLeakError,
  FederatedMesh,
  FederatedServerNode,
  SimulatedRttTransport,
  SpaceActor,
  StaleRemoteReceiptError,
} from "../../src/federation/mod.ts";
import { AutonomousRuleEngine, InMemoryTupleStore } from "../../src/ivm/mod.ts";
import { SqliteTupleStore } from "../../src/store/mod.ts";
import {
  type ConfClassId,
  createWorkCounters,
  type RelationId,
  type RelationSchema,
  type ScalarValue,
  type StoredTuple,
  type TypedSsaFunction,
} from "../../src/types.ts";
import { encodeBinaryTuple } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";

function makeRelationSchema(
  relationId: RelationId,
  name: string,
  colNames: readonly string[],
  sharedMaxConfId: ConfClassId = PUBLIC_CONF_ID,
): RelationSchema {
  return {
    relationId,
    descriptorId: 1,
    name,
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: colNames.map((colName, idx) => ({
      slotId: idx,
      fieldUid: idx + 1,
      name: colName,
      kind: "utf8" as const,
      nullable: false,
    })),
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: sharedMaxConfId,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE, BOB],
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

function makeMirrorRuleHandler(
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
      { op: "const_utf8", dst: 1, value: "mirror-rule-committed" },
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
      { op: "allocate_seq", dst: 2, counterKey: "mirror" },
      { op: "ret", src: 2 },
    ],
  };
}

function actorCtx(viewerPrincipal: string, nowSec = 1000) {
  return {
    viewerPrincipal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

describe("federated-mesh", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0, tempDirs.length)) {
      Deno.removeSync(dir, { recursive: true });
    }
  });

  describe("lease-backed projection mirrors", () => {
    it("reads Maintained mirrors in 0 WAN RTTs (< 1.5 ms) with pinned witness and fails closed on lease expiry", async () => {
      const wan = new SimulatedRttTransport({
        oneWayLatencyMs: 25,
        target: "wan",
      });
      const mesh = new FederatedMesh(wan);

      const server1 = new FederatedServerNode({ serverId: "server-1" });
      const server2 = new FederatedServerNode({ serverId: "server-2" });
      mesh.registerServer(server1);
      mesh.registerServer(server2);

      const spaceA = "did:key:z6MkSpaceA";
      const spaceB = "did:key:z6MkSpaceB";

      const storeA = new InMemoryTupleStore(spaceA);
      storeA.registerSchema(
        makeRelationSchema(1, "local_refs", ["id", "refKey"]),
      );
      storeA.commitWave({
        eventId: "seed-a",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "ref-1", ["ref-1", "item-b1"]),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      server1.registerSpace(
        new SpaceActor({ spaceDid: spaceA, store: storeA }),
      );

      const storeB = new InMemoryTupleStore(spaceB);
      storeB.registerSchema(
        makeRelationSchema(2, "remote_items", ["id", "title"]),
      );
      const commitB = storeB.commitWave({
        eventId: "seed-b",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 2,
          tuple: makeTuple(2, "item-b1", ["item-b1", "Remote Item One"]),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      const actorB = new SpaceActor({ spaceDid: spaceB, store: storeB });
      actorB.securityPlane.addGrant({
        grantId: "grant-mirror-1",
        granteeDid: ALICE,
        resource: "remote_items",
      });
      server2.registerSpace(actorB);

      const setupCounters = createWorkCounters();
      const leaseRes = await mesh.establishProjectionLease({
        consumerServerId: "server-1",
        providerServerId: "server-2",
        sourceSpaceDid: spaceB,
        relationId: 2,
        granteePrincipal: ALICE,
        grantId: "grant-mirror-1",
        ttlSec: 60,
        nowSec: 1000,
        counters: setupCounters,
      });

      expect(setupCounters.interServerRoundTripCount).toBe(1);
      expect(leaseRes.snapshotRowCount).toBe(1);
      expect(leaseRes.lease.pinnedSeq).toBe(commitB.committedSeq);
      expect(leaseRes.lease.pinnedMmrRootHex).toBe(commitB.mmrRootHex);

      // Measure 0-RTT local mirror join with fresh counters.
      const readCounters = createWorkCounters();
      const readRes = mesh.readLeasedMirrorJoin({
        consumerServerId: "server-1",
        localSpaceDid: spaceA,
        localRelationId: 1,
        remoteSpaceDid: spaceB,
        remoteRelationId: 2,
        localJoinSlotId: 1,
        nowSec: 1020,
        viewerContext: actorCtx(ALICE, 1020),
        counters: readCounters,
      });

      expect(readCounters.interServerRoundTripCount).toBe(0);
      expect(readRes.simulatedNetworkMs).toBe(0);
      expect(readRes.totalEndToEndMs).toBeLessThan(1.5);
      expect(readRes.remoteState).toBe("available");
      if (readRes.remoteState === "available") {
        expect(readRes.matches).toHaveLength(1);
        expect(readRes.matches[0].mirroredTuple.values[1]).toBe(
          "Remote Item One",
        );
        expect(readRes.witness).toEqual({
          spaceDid: spaceB,
          seq: commitB.committedSeq,
          mmrRootHex: commitB.mmrRootHex,
        });
      }

      // Expired lease fails closed as unavailable without hitting the WAN.
      const expiredRes = mesh.readLeasedMirrorJoin({
        consumerServerId: "server-1",
        localSpaceDid: spaceA,
        localRelationId: 1,
        remoteSpaceDid: spaceB,
        remoteRelationId: 2,
        localJoinSlotId: 1,
        nowSec: 1060,
        viewerContext: actorCtx(ALICE, 1060),
        counters: readCounters,
      });
      expect(readCounters.interServerRoundTripCount).toBe(0);
      expect(expiredRes.remoteState).toBe("unavailable");
      expect(expiredRes.matches).toHaveLength(0);
    });

    it("pushes 0.5-RTT redacted ZSetDeltas to trigger durable Rule commits (<= 30 ms) and purges mirrors on instant push revocation", async () => {
      const dir = Deno.makeTempDirSync({ prefix: "cf-fed-push-" });
      tempDirs.push(dir);

      const wan = new SimulatedRttTransport({
        oneWayLatencyMs: 25,
        target: "wan",
      });
      const mesh = new FederatedMesh(wan);

      const server1 = new FederatedServerNode({ serverId: "server-1" });
      const server2 = new FederatedServerNode({ serverId: "server-2" });
      mesh.registerServer(server1);
      mesh.registerServer(server2);

      const spaceA = "did:key:z6MkSpaceA";
      const spaceB = "did:key:z6MkSpaceB";

      const storeA = new SqliteTupleStore({
        spaceDid: spaceA,
        dbPath: join(dir, "space-a.sqlite"),
      });
      const storeB = new InMemoryTupleStore(spaceB);

      try {
        const confA = new ConfClassInterner();
        const cfcA = new SplitCfcEngine({ confInterner: confA });
        const ruleEngineA = new AutonomousRuleEngine(storeA, cfcA);
        ruleEngineA.authorizeSponsor(ALICE);

        const confB = new ConfClassInterner();
        const cfcB = new SplitCfcEngine({ confInterner: confB });
        const aliceTeamB = confB.intern([cfcAtom.user(ALICE)]);
        const redactedSrc = confB.redactForCrossSpace(aliceTeamB, "reference");
        const redactedInA = confA.intern(confB.clausesOf(redactedSrc));

        const targetSchemaA = makeRelationSchema(
          10,
          "mirror_reactions",
          ["id", "status"],
          redactedInA,
        );
        ruleEngineA.registerRule(
          {
            ruleId: "r:on-remote-delta",
            sponsorDid: ALICE,
            triggerSourceId: "2",
            wakeMode: "on_event",
            handlerFn: "h_mirror",
            maxHops: 4,
            fuelBudgetPerWindow: 200,
          },
          makeMirrorRuleHandler("h_mirror", 10, redactedInA),
          {
            targetRelationSchemas: [targetSchemaA],
            sharedPartitionMaxConfId: redactedInA,
          },
        );
        server1.registerSpace(
          new SpaceActor({
            spaceDid: spaceA,
            store: storeA,
            cfcEngine: cfcA,
            ruleEngine: ruleEngineA,
          }),
        );
        server1.subscribeMirrorRule({
          remoteSpaceDid: spaceB,
          remoteRelationId: 2,
          localSpaceDid: spaceA,
          localRuleId: "r:on-remote-delta",
        });

        storeB.registerSchema(
          makeRelationSchema(2, "events", ["id", "body"], aliceTeamB),
        );
        const actorB = new SpaceActor({
          spaceDid: spaceB,
          store: storeB,
          cfcEngine: cfcB,
        });
        actorB.securityPlane.addGrant({
          grantId: "grant-push-1",
          granteeDid: ALICE,
          resource: "events",
        });
        server2.registerSpace(actorB);

        await mesh.establishProjectionLease({
          consumerServerId: "server-1",
          providerServerId: "server-2",
          sourceSpaceDid: spaceB,
          relationId: 2,
          granteePrincipal: ALICE,
          grantId: "grant-push-1",
          grantCeilingClauses: [cfcAtom.user(ALICE)],
          redactionMode: "reference",
          ttlSec: 120,
          nowSec: 1000,
        });

        const pushCounters = createWorkCounters();
        const pushRes = await mesh.commitAndPushFederatedDeltas({
          providerServerId: "server-2",
          sourceSpaceDid: spaceB,
          nowSec: 1005,
          counters: pushCounters,
          wave: {
            eventId: "remote-write-1",
            actorDid: ALICE,
            timeSec: 1005,
            partition: { kind: "space" },
            deltas: [{
              relationId: 2,
              tuple: makeTuple(2, "evt-1", ["evt-1", "payload"], aliceTeamB, 1),
              weight: 1,
            }],
            stagedOutboxIntents: [],
          },
        });

        expect(pushCounters.interServerRoundTripCount).toBe(0.5);
        expect(pushRes.simulatedNetworkMs).toBe(25);
        expect(pushRes.totalEndToEndMs).toBeLessThanOrEqual(30);
        expect(pushRes.pushedLeasesCount).toBe(1);
        expect(pushRes.ruleFireResults).toHaveLength(1);
        expect(pushRes.ruleFireResults[0].status).toBe("fired");
        expect(storeA.getTuple(10, "evt-1")?.values).toEqual([
          "evt-1",
          "mirror-rule-committed",
        ]);
        expect(server1.accessForTestingOnly.mirrorRowCount(spaceB, 2)).toBe(1);

        // Instant mid-lease revocation immediately purges Server 1's mirror.
        const revCounters = createWorkCounters();
        const revRes = await mesh.revokeGrantAndPushInvalidation({
          providerServerId: "server-2",
          sourceSpaceDid: spaceB,
          grantId: "grant-push-1",
          nowSec: 1010,
          counters: revCounters,
        });
        expect(revCounters.interServerRoundTripCount).toBe(0.5);
        expect(revRes.revokedLeaseIds).toHaveLength(1);
        expect(server1.accessForTestingOnly.mirrorRowCount(spaceB, 2)).toBe(0);
        expect(
          server1.accessForTestingOnly.getMirrorLease(spaceB, 2)?.revoked,
        ).toBe(true);
      } finally {
        storeA.close();
      }
    });
  });

  describe("shipSubPlanPull()", () => {
    it("batches K = 4 remote servers including a 3-hop intra-server join in 1.0 parallel WAN RTT (<= 55 ms warm, <= 70 ms COLD) with < 100 B frontier hits and demand-leak confinement", async () => {
      const dir = Deno.makeTempDirSync({ prefix: "cf-subplan-" });
      tempDirs.push(dir);

      const wan = new SimulatedRttTransport({
        oneWayLatencyMs: 25,
        target: "wan",
      });
      const mesh = new FederatedMesh(wan);

      const server1 = new FederatedServerNode({ serverId: "server-1" });
      const server2 = new FederatedServerNode({ serverId: "server-2" });
      const server3 = new FederatedServerNode({ serverId: "server-3" });
      const server4 = new FederatedServerNode({ serverId: "server-4" });
      const server5 = new FederatedServerNode({
        serverId: "server-5",
        authorityCeilingClauses: [],
      });
      for (const s of [server1, server2, server3, server4, server5]) {
        mesh.registerServer(s);
      }

      // Server 2 hosts 3-hop intra-server join: messages -> reactions -> author profiles.
      const msgSpace = "did:key:z6MkMsgSpaceB";
      const profileSpace = "did:key:z6MkProfileSpaceC";
      const storeMsg = new InMemoryTupleStore(msgSpace);
      const storeProfile = new InMemoryTupleStore(profileSpace);
      storeMsg.registerSchema(
        makeRelationSchema(1, "messages", ["msgId", "authorId", "text"]),
      );
      storeMsg.registerSchema(
        makeRelationSchema(2, "reactions", ["msgId", "emoji"]),
      );
      storeProfile.registerSchema(
        makeRelationSchema(3, "profiles", ["authorId", "displayName"]),
      );
      storeMsg.commitWave({
        eventId: "seed-msg",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeTuple(1, "m1", ["m1", "u-alice", "Hello mesh"]),
            weight: 1,
          },
          {
            relationId: 2,
            tuple: makeTuple(2, "m1", ["m1", "rocket"]),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });
      storeProfile.commitWave({
        eventId: "seed-prof",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 3,
          tuple: makeTuple(3, "u-alice", ["u-alice", "Alice (Verified)"]),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      server2.registerSpace(
        new SpaceActor({ spaceDid: msgSpace, store: storeMsg }),
      );
      server2.registerSpace(
        new SpaceActor({ spaceDid: profileSpace, store: storeProfile }),
      );

      // Server 3, 4, 5 host independent spaces (Server 5 parked COLD on SQLite).
      const space3 = "did:key:z6MkSpace3";
      const store3 = new InMemoryTupleStore(space3);
      store3.registerSchema(makeRelationSchema(1, "notes", ["id", "body"]));
      const s3Commit = store3.commitWave({
        eventId: "seed-3",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "n1", ["n1", "Note 3"]),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      server3.registerSpace(
        new SpaceActor({ spaceDid: space3, store: store3 }),
      );

      const space4 = "did:key:z6MkSpace4";
      const store4 = new InMemoryTupleStore(space4);
      store4.registerSchema(makeRelationSchema(1, "tasks", ["id", "title"]));
      store4.commitWave({
        eventId: "seed-4",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "t1", ["t1", "Task 4"]),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      server4.registerSpace(
        new SpaceActor({ spaceDid: space4, store: store4 }),
      );

      const space5 = "did:key:z6MkSpace5Cold";
      const store5 = new SqliteTupleStore({
        spaceDid: space5,
        dbPath: join(dir, "space-5-cold.sqlite"),
      });

      try {
        store5.registerSchema(makeRelationSchema(1, "cold_rel", ["id", "val"]));
        store5.commitWave({
          eventId: "seed-5",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "c1", ["c1", "Woken from disk"]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
        store5.parkCold();
        server5.registerSpace(
          new SpaceActor({ spaceDid: space5, store: store5 }),
        );

        // 1. Cold-wake pull across K = 4 servers (including 3-hop join on server-2).
        const coldCounters = createWorkCounters();
        const coldPull = await mesh.shipSubPlanPull({
          consumerServerId: "server-1",
          nowSec: 1000,
          viewerContext: actorCtx(ALICE),
          counters: coldCounters,
          targets: [
            {
              subPlanId: "3hop",
              remoteServerId: "server-2",
              rootSpaceDid: msgSpace,
              rootRelationId: 1,
              joins: [
                {
                  targetSpaceDid: msgSpace,
                  targetRelationId: 2,
                  leftJoinSlotId: 0,
                  appendSlotIds: [1],
                },
                {
                  targetSpaceDid: profileSpace,
                  targetRelationId: 3,
                  leftJoinSlotId: 1,
                  appendSlotIds: [1],
                },
              ],
              projectedSlots: [0, 2, 3, 4],
            },
            {
              subPlanId: "frontier-hit",
              remoteServerId: "server-3",
              rootSpaceDid: space3,
              rootRelationId: 1,
              frontierCursor: {
                spaceDid: space3,
                relationId: 1,
                headSeq: s3Commit.committedSeq,
                policyEpoch: 1,
              },
            },
            {
              subPlanId: "s4-scan",
              remoteServerId: "server-4",
              rootSpaceDid: space4,
              rootRelationId: 1,
            },
            {
              subPlanId: "s5-cold",
              remoteServerId: "server-5",
              rootSpaceDid: space5,
              rootRelationId: 1,
            },
          ],
        });

        expect(coldCounters.interServerRoundTripCount).toBe(1);
        expect(coldPull.remoteServerCount).toBe(4);
        expect(coldPull.wokenColdSpaces).toBe(1);
        expect(coldPull.simulatedNetworkMs).toBe(50);
        expect(coldPull.totalEndToEndMs).toBeLessThanOrEqual(70);

        const threeHopResp = coldPull.responses[0];
        expect(threeHopResp.status).toBe("full-projection");
        if (threeHopResp.status === "full-projection") {
          expect(threeHopResp.rows).toHaveLength(1);
          expect(threeHopResp.rows[0].values).toEqual([
            "m1",
            "Hello mesh",
            "rocket",
            "Alice (Verified)",
          ]);
        }

        const frontierResp = coldPull.responses[1];
        expect(frontierResp.status).toBe("frontier-unchanged");
        expect(frontierResp.wireBytes).toBeLessThan(100);

        const s5Resp = coldPull.responses[3];
        expect(s5Resp.status).toBe("full-projection");
        if (s5Resp.status === "full-projection") {
          expect(s5Resp.rows[0].values).toEqual(["c1", "Woken from disk"]);
        }

        // 2. Warm pull across K = 4 servers completes <= 55 ms in 1.0 parallel RTT.
        const warmCounters = createWorkCounters();
        const warmPull = await mesh.shipSubPlanPull({
          consumerServerId: "server-1",
          nowSec: 1001,
          viewerContext: actorCtx(ALICE, 1001),
          counters: warmCounters,
          targets: [
            {
              subPlanId: "3hop",
              remoteServerId: "server-2",
              rootSpaceDid: msgSpace,
              rootRelationId: 1,
              joins: [
                {
                  targetSpaceDid: msgSpace,
                  targetRelationId: 2,
                  leftJoinSlotId: 0,
                  appendSlotIds: [1],
                },
                {
                  targetSpaceDid: profileSpace,
                  targetRelationId: 3,
                  leftJoinSlotId: 1,
                  appendSlotIds: [1],
                },
              ],
            },
            {
              subPlanId: "frontier-hit",
              remoteServerId: "server-3",
              rootSpaceDid: space3,
              rootRelationId: 1,
              frontierCursor: {
                spaceDid: space3,
                relationId: 1,
                headSeq: s3Commit.committedSeq,
                policyEpoch: 1,
              },
            },
            {
              subPlanId: "s4-scan",
              remoteServerId: "server-4",
              rootSpaceDid: space4,
              rootRelationId: 1,
            },
            {
              subPlanId: "s5-warm",
              remoteServerId: "server-5",
              rootSpaceDid: space5,
              rootRelationId: 1,
            },
          ],
        });
        expect(warmCounters.interServerRoundTripCount).toBe(1);
        expect(warmPull.wokenColdSpaces).toBe(0);
        expect(warmPull.totalEndToEndMs).toBeLessThanOrEqual(55);

        // 3. Stale frontierCursor streams O(|Delta|) aspect deltas only.
        store3.commitWave({
          eventId: "s3-delta",
          actorDid: ALICE,
          timeSec: 1002,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "n2", ["n2", "Note 3b"], PUBLIC_CONF_ID, 2),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
        const deltaPull = await mesh.shipSubPlanPull({
          consumerServerId: "server-1",
          nowSec: 1002,
          viewerContext: actorCtx(ALICE, 1002),
          targets: [{
            subPlanId: "s3-delta",
            remoteServerId: "server-3",
            rootSpaceDid: space3,
            rootRelationId: 1,
            frontierCursor: {
              spaceDid: space3,
              relationId: 1,
              headSeq: s3Commit.committedSeq,
              policyEpoch: 1,
            },
          }],
        });
        expect(deltaPull.responses[0].status).toBe("aspect-deltas");
        if (deltaPull.responses[0].status === "aspect-deltas") {
          expect(deltaPull.responses[0].deltas).toHaveLength(1);
          expect(deltaPull.responses[0].deltas[0].tuple.primaryKey).toBe("n2");
        }

        // 4. Demand-leak confinement refuses secret lookup predicates with 0 WAN RTTs.
        const leakCounters = createWorkCounters();
        await expect(
          mesh.shipSubPlanPull({
            consumerServerId: "server-1",
            nowSec: 1003,
            viewerContext: actorCtx(BOB, 1003),
            counters: leakCounters,
            targets: [{
              subPlanId: "leak-pred",
              remoteServerId: "server-5",
              rootSpaceDid: space5,
              rootRelationId: 1,
              predicateConfClauses: [cfcAtom.user(BOB)],
            }],
          }),
        ).rejects.toThrow(DemandConfidentialityLeakError);
        expect(leakCounters.interServerRoundTripCount).toBe(0);
      } finally {
        store5.close();
      }
    });
  });

  describe("commitWithFederatedReceiptFence()", () => {
    it("verifies VerifyReceiptFresh guards across 3 remote servers in 1.0 parallel WAN RTT (<= 55 ms) and aborts on revocation", async () => {
      const wan = new SimulatedRttTransport({
        oneWayLatencyMs: 25,
        target: "wan",
      });
      const mesh = new FederatedMesh(wan);

      const s1 = new FederatedServerNode({ serverId: "server-1" });
      const s2 = new FederatedServerNode({ serverId: "server-2" });
      const s3 = new FederatedServerNode({ serverId: "server-3" });
      const s4 = new FederatedServerNode({ serverId: "server-4" });
      for (const s of [s1, s2, s3, s4]) mesh.registerServer(s);

      const localSpace = "did:key:z6MkLocal";
      const localStore = new InMemoryTupleStore(localSpace);
      localStore.registerSchema(
        makeRelationSchema(1, "local_log", ["id", "v"]),
      );
      s1.registerSpace(
        new SpaceActor({ spaceDid: localSpace, store: localStore }),
      );

      const setupRemote = (
        node: FederatedServerNode,
        spaceDid: string,
        grantId: string,
      ) => {
        const store = new InMemoryTupleStore(spaceDid);
        store.registerSchema(makeRelationSchema(1, "receipts", ["id", "v"]));
        const res = store.commitWave({
          eventId: `seed-${spaceDid}`,
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "rcpt-1", ["rcpt-1", "valid"]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
        const actor = new SpaceActor({ spaceDid, store });
        actor.securityPlane.addGrant({
          grantId,
          granteeDid: ALICE,
          resource: "receipts",
        });
        node.registerSpace(actor);
        return { actor, seq: res.committedSeq };
      };

      const r2 = setupRemote(s2, "did:key:z6MkR2", "g-2");
      const r3 = setupRemote(s3, "did:key:z6MkR3", "g-3");
      const r4 = setupRemote(s4, "did:key:z6MkR4", "g-4");

      const counters = createWorkCounters();
      const fenceRes = await mesh.commitWithFederatedReceiptFence({
        localServerId: "server-1",
        localSpaceDid: localSpace,
        nowSec: 1005,
        counters,
        remoteGuards: [
          {
            remoteServerId: "server-2",
            spaceDid: "did:key:z6MkR2",
            relationId: 1,
            primaryKey: "rcpt-1",
            expectedUpdatedSeq: r2.seq,
            grantId: "g-2",
          },
          {
            remoteServerId: "server-3",
            spaceDid: "did:key:z6MkR3",
            relationId: 1,
            primaryKey: "rcpt-1",
            expectedUpdatedSeq: r3.seq,
            grantId: "g-3",
          },
          {
            remoteServerId: "server-4",
            spaceDid: "did:key:z6MkR4",
            relationId: 1,
            primaryKey: "rcpt-1",
            expectedUpdatedSeq: r4.seq,
            grantId: "g-4",
          },
        ],
        wave: {
          eventId: "fenced-commit-1",
          actorDid: ALICE,
          timeSec: 1005,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "out-1", ["out-1", "fenced-ok"]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
      });

      expect(counters.interServerRoundTripCount).toBe(1);
      expect(fenceRes.verifiedGuardCount).toBe(3);
      expect(fenceRes.simulatedNetworkMs).toBe(50);
      expect(fenceRes.totalEndToEndMs).toBeLessThanOrEqual(55);
      expect(fenceRes.commitResult.committedSeq).toBe(1);
      expect(localStore.getTuple(1, "out-1")?.values).toEqual([
        "out-1",
        "fenced-ok",
      ]);

      // Revoking one remote grant causes clean abort without writing locally.
      r3.actor.securityPlane.revokeGrant("g-3");
      await expect(
        mesh.commitWithFederatedReceiptFence({
          localServerId: "server-1",
          localSpaceDid: localSpace,
          nowSec: 1010,
          remoteGuards: [
            {
              remoteServerId: "server-2",
              spaceDid: "did:key:z6MkR2",
              relationId: 1,
              primaryKey: "rcpt-1",
              expectedUpdatedSeq: r2.seq,
              grantId: "g-2",
            },
            {
              remoteServerId: "server-3",
              spaceDid: "did:key:z6MkR3",
              relationId: 1,
              primaryKey: "rcpt-1",
              expectedUpdatedSeq: r3.seq,
              grantId: "g-3",
            },
          ],
          wave: {
            eventId: "fenced-commit-2",
            actorDid: ALICE,
            timeSec: 1010,
            partition: { kind: "space" },
            deltas: [{
              relationId: 1,
              tuple: makeTuple(1, "out-2", ["out-2", "must-not-write"]),
              weight: 1,
            }],
            stagedOutboxIntents: [],
          },
        }),
      ).rejects.toThrow(StaleRemoteReceiptError);

      expect(localStore.headSeq()).toBe(1);
      expect(localStore.getTuple(1, "out-2")).toBeUndefined();
    });
  });
});
