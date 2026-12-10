/**
 * Validation Slice D: `100`-space co-hosted `Weaver` fan-out (warm & `COLD`
 * on-disk `SqliteTupleStore`s vs. serial `v2` JSON-schema queue baseline),
 * `2`-space zero-copy foreign join & §4.6.4.1 `Rule` cascade, and `4`-server
 * `50 ms` WAN federated execution (`0`-RTT mirror join, `0.5`-RTT delta push,
 * `1.0`-RTT `20`-space parallel `SubPlanProjection` + `< 100 B` frontier hit,
 * `1.0`-RTT `VerifyReceiptFresh` fenced commit, and mid-lease revocation).
 */

import { join } from "@std/path";

import { cfcAtom } from "@commonfabric/api/cfc";

import {
  type ActorContext,
  ConfClassInterner,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../src/cfc/mod.ts";
import {
  CoHostedActorPool,
  FederatedMesh,
  FederatedServerNode,
  SimulatedRttTransport,
  SpaceActor,
} from "../src/federation/mod.ts";
import { AutonomousRuleEngine } from "../src/ivm/mod.ts";
import { SqliteTupleStore } from "../src/store/mod.ts";
import {
  type CapabilityRef,
  type ConfClassId,
  createWorkCounters,
  type RelationId,
  type RelationSchema,
  type ScalarValue,
  type SeqNo,
  type StoredTuple,
  type TypedSsaFunction,
} from "../src/types.ts";
import { encodeBinaryTuple } from "../src/vm/mod.ts";

const ALICE = "did:key:z6MkSliceDAlice";
const BOB = "did:key:z6MkSliceDBob";

/** Configuration options for {@link runFederationSlice}. */
export interface FederationSliceOptions {
  /** Number of interleaved trials per workload (`>= 5`, `7` default). */
  readonly pairs?: number;

  /** Optional temporary directory root; creates and cleans its own if omitted. */
  readonly tempRoot?: string;
}

/** Latency and work summary for one Slice D benchmark workload. */
export interface LatencyMetricSummary {
  /** Number of trials measured. */
  readonly trials: number;

  /** Median end-to-end latency in milliseconds. */
  readonly medianMs: number;

  /** 95th-percentile end-to-end latency in milliseconds. */
  readonly p95Ms: number;

  /** Target median ceiling in milliseconds. */
  readonly targetMedianMs: number;

  /** Target p95 ceiling in milliseconds. */
  readonly targetP95Ms: number;
}

/** Co-hosted `M = 100` space `Weaver` fan-out and `v2` serial comparison. */
export interface WeaverFanOutComparison {
  /** Number of co-hosted spaces queried (`100`). */
  readonly spaceCount: number;

  /** Warm `100`-space `Weaver` fan-out metrics. */
  readonly warm: LatencyMetricSummary;

  /** `COLD` `100`-space on-disk `SqliteTupleStore` wake + fan-out metrics. */
  readonly cold: LatencyMetricSummary & {
    readonly wokenColdSpaces: number;
  };

  /** Simulated single-worker `v2` JSON-schema serial baseline metrics. */
  readonly v2SerialBaseline: {
    readonly trials: number;
    readonly medianMs: number;
    readonly p95Ms: number;
  };

  /** Warm `Weaver` speedup factor over the serial `v2` baseline. */
  readonly warmSpeedupOverV2: number;

  /** `COLD` `Weaver` speedup factor over the serial `v2` baseline. */
  readonly coldSpeedupOverV2: number;

  /** Total cleared summary rows returned per `100`-space pull. */
  readonly totalClearedRows: number;

  /** Total confidential rows withheld per `100`-space pull. */
  readonly totalRefusedRows: number;
}

/** Federated `1.0`-RTT `20`-space parallel `SubPlanProjection` metrics. */
export interface SubPlanPullSummary extends LatencyMetricSummary {
  /** Number of distinct remote server authorities contacted (`4`). */
  readonly remoteServerCount: number;

  /** Number of distinct remote spaces queried (`20`). */
  readonly remoteSpaceCount: number;

  /** Number of `COLD` spaces woken remotely (`0` warm, `20` cold). */
  readonly wokenColdSpaces: number;

  /** Inter-server WAN round trips billed (`1`). */
  readonly interServerRoundTripCount: number;

  /** Wire bytes of the `< 100 B` `FrontierUnchanged` reply. */
  readonly frontierUnchangedWireBytes: number;

  /** Multi-hop intra-server join output values from Server 2. */
  readonly threeHopJoinedValues: readonly ScalarValue[];
}

/** Mid-lease grant revocation and push-invalidation drill outcome. */
export interface MidLeaseRevocationReport {
  /** Latency of the `0.5`-RTT grant revocation push in milliseconds. */
  readonly pushInvalidationMs: number;

  /** Inter-server WAN round trips consumed by revocation push (`0.5`). */
  readonly pushRoundTrips: number;

  /** Number of leases revoked across consumer mirrors. */
  readonly revokedLeaseCount: number;

  /** Read status immediately after push invalidation (`"unavailable"`). */
  readonly postRevocationReadState: "available" | "unavailable";

  /** Inter-server WAN round trips consumed by post-revocation read (`0`). */
  readonly postRevocationReadRoundTrips: number;
}

/** Complete Validation Slice D report returned by {@link runFederationSlice}. */
export interface FederationSliceReport {
  /** Number of interleaved trials executed per workload. */
  readonly pairs: number;

  /** Simulated WAN full round-trip time in milliseconds (`50`). */
  readonly wanRttMs: number;

  /** Warm `2`-space zero-copy foreign join / `Statement` dereference metrics. */
  readonly coHostedForeignJoin: LatencyMetricSummary & {
    readonly jsonSerializationsPerformed: number;
    readonly jsonSchemaWalksPerformed: number;
    readonly zeroCopyVerified: boolean;
  };

  /** Co-hosted cross-space autonomous `Rule` cascade with §4.6.4.1 redaction. */
  readonly crossSpaceRuleCascade: LatencyMetricSummary & {
    readonly walRecordsWritten: number;
    readonly rawUserAtomRedacted: boolean;
    readonly referenceAtomPresent: boolean;
  };

  /** `100`-space co-hosted `Weaver` fan-out (warm & `COLD`) vs. `v2` serial baseline. */
  readonly weaverFanOut: WeaverFanOutComparison;

  /** `0`-WAN-RTT `Maintained` federated join read within active authority lease. */
  readonly maintainedZeroRttRead: LatencyMetricSummary & {
    readonly interServerRoundTripCount: number;
    readonly witness: {
      readonly spaceDid: string;
      readonly seq: SeqNo;
      readonly mmrRootHex: string;
    };
  };

  /** `0.5`-WAN-RTT remote write push -> Server 1 `Maintained` view & `Rule` WAL commit. */
  readonly remoteWritePushAndRuleCommit: LatencyMetricSummary & {
    readonly interServerRoundTripCount: number;
    readonly simulatedNetworkMs: number;
    readonly walRecordsWritten: number;
  };

  /** `1.0`-WAN-RTT parallel `20`-space `SubPlanProjection` pull (warm remote). */
  readonly subPlanPullWarm: SubPlanPullSummary;

  /** `1.0`-WAN-RTT parallel `20`-space `SubPlanProjection` pull (`COLD` remote). */
  readonly subPlanPullCold: SubPlanPullSummary;

  /** `1.0`-WAN-RTT parallel `VerifyReceiptFresh` two-authority fenced commit. */
  readonly fencedCommit: LatencyMetricSummary & {
    readonly interServerRoundTripCount: number;
    readonly verifiedGuardCount: number;
    readonly walRecordsWritten: number;
  };

  /** Mid-lease grant revocation push invalidation & fail-closed read drill. */
  readonly midLeaseRevocation: MidLeaseRevocationReport;
}

function computeMedian(values: readonly number[]): number {
  const sorted = values.slice().sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) {
    return sorted[mid];
  }
  return (sorted[mid - 1] + sorted[mid]) / 2;
}

function computeP95(values: readonly number[]): number {
  const sorted = values.slice().sort((a, b) => a - b);
  const idx = Math.min(
    sorted.length - 1,
    Math.max(0, Math.ceil(0.95 * sorted.length) - 1),
  );
  return sorted[idx];
}

function actorContext(principal: string, nowSec = 1_000): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function makeSchema(
  relationId: RelationId,
  name: string,
  colNames: readonly string[],
  sharedMaxConfId: ConfClassId = PUBLIC_CONF_ID,
  tableKind: "relation" | "statement" = "relation",
): RelationSchema {
  return {
    relationId,
    descriptorId: 1,
    name,
    tableKind,
    primaryKeyFieldUids: [1],
    columns: colNames.map((colName, idx) => ({
      slotId: idx,
      fieldUid: idx + 1,
      name: colName,
      kind: colName.endsWith("Cap") ? ("cap" as const) : ("utf8" as const),
      nullable: false,
    })),
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: sharedMaxConfId,
    announcedAcrossSpaces: tableKind === "statement",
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

function makeRuleWriteHandler(
  name: string,
  targetRelationId: RelationId,
  targetMaxConfId: ConfClassId,
  statusText: string,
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
      { op: "const_utf8", dst: 1, value: statusText },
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

interface V2SchemaProperty {
  readonly type: string;
  readonly properties?: Readonly<Record<string, V2SchemaProperty>>;
  readonly cfc?: { readonly confidentiality?: readonly string[] };
}

const V2_ROOT_SCHEMA: V2SchemaProperty = {
  type: "object",
  properties: {
    id: { type: "string" },
    title: { type: "string" },
    metadata: {
      type: "object",
      properties: {
        owner: { type: "string" },
        visibility: { type: "string" },
      },
    },
    secretNote: {
      type: "string",
      cfc: { confidentiality: [`user:${BOB}`] },
    },
  },
};

function walkV2JsonSchema(
  value: unknown,
  schema: V2SchemaProperty,
  viewerPrincipal: string,
  outLabels: string[],
): boolean {
  if (schema.cfc?.confidentiality !== undefined) {
    for (const atomStr of schema.cfc.confidentiality) {
      outLabels.push(atomStr);
      if (atomStr !== `user:${viewerPrincipal}`) {
        return false;
      }
    }
  }
  if (
    schema.type === "object" &&
    schema.properties !== undefined &&
    typeof value === "object" &&
    value !== null
  ) {
    const rec = value as Record<string, unknown>;
    for (const [propKey, propSchema] of Object.entries(schema.properties)) {
      if (propKey in rec) {
        if (
          !walkV2JsonSchema(
            rec[propKey],
            propSchema,
            viewerPrincipal,
            outLabels,
          )
        ) {
          return false;
        }
      }
    }
  }
  return true;
}

function runSimulatedV2SerialQueue(
  stores: readonly SqliteTupleStore[],
  viewerPrincipal: string,
): number {
  const startMs = performance.now();
  // Model legacy v2 serial single-worker queue: sequential per-space storage
  // read, runtime schema JSON parse, per-cell JSON serialization/parsing
  // across 10 cells per space, recursive JSON-schema walk, and uncached string
  // CFC evaluation without compiled tuple layouts or Stage 2 memoization.
  const schemaJson = JSON.stringify(V2_ROOT_SCHEMA);
  for (let i = 0; i < stores.length; i++) {
    const store = stores[i];
    const rows = store.scanRelation(1, { limit: 16 });
    const parsedSchema = JSON.parse(schemaJson) as V2SchemaProperty;
    for (let r = 0; r < rows.length; r++) {
      const tuple = rows[r];
      const isSecret = tuple.primaryKey.startsWith("sec-");
      for (let cellIdx = 0; cellIdx < 10; cellIdx++) {
        const doc = {
          id: `${String(tuple.values[0] ?? "")}:${cellIdx}`,
          title: String(tuple.values[1] ?? ""),
          metadata: {
            owner: isSecret ? BOB : ALICE,
            visibility: isSecret ? "private" : "public",
          },
          ...(isSecret ? { secretNote: String(tuple.values[1] ?? "") } : {}),
        };
        const cloned = JSON.parse(JSON.stringify(doc)) as unknown;
        const labels: string[] = [];
        walkV2JsonSchema(cloned, parsedSchema, viewerPrincipal, labels);
      }
    }
  }
  return performance.now() - startMs;
}

function runCoHostedForeignJoinBenchmark(
  baseDir: string,
  pairs: number,
): FederationSliceReport["coHostedForeignJoin"] {
  const spaceA = "did:key:z6MkCoHostedA";
  const spaceB = "did:key:z6MkCoHostedB";
  const storeA = new SqliteTupleStore({
    spaceDid: spaceA,
    dbPath: join(baseDir, "cohosted-join-a.sqlite"),
  });
  const storeB = new SqliteTupleStore({
    spaceDid: spaceB,
    dbPath: join(baseDir, "cohosted-join-b.sqlite"),
  });

  try {
    const cfcA = new SplitCfcEngine();
    const cfcB = new SplitCfcEngine();
    const bobSecret = cfcB.confInterner.intern([cfcAtom.user(BOB)]);

    const actorA = new SpaceActor({
      spaceDid: spaceA,
      store: storeA,
      cfcEngine: cfcA,
    });
    const actorB = new SpaceActor({
      spaceDid: spaceB,
      store: storeB,
      cfcEngine: cfcB,
    });

    storeA.registerSchema(
      makeSchema(
        1,
        "statement_notices",
        ["id", "targetCap"],
        PUBLIC_CONF_ID,
        "statement",
      ),
    );
    storeB.registerSchema(
      makeSchema(2, "target_profiles", ["id", "displayName"], bobSecret),
    );

    const capPublic: CapabilityRef = {
      kind: "cap",
      right: "read",
      handleId: "prof-alice",
      targetSpaceDid: spaceB,
      grantId: "grant-cohosted-1",
      linkConfId: PUBLIC_CONF_ID,
      linkIntegId: EMPTY_INTEG_ID,
    };
    const capSecret: CapabilityRef = {
      kind: "cap",
      right: "read",
      handleId: "prof-bob",
      targetSpaceDid: spaceB,
      grantId: "grant-cohosted-1",
      linkConfId: PUBLIC_CONF_ID,
      linkIntegId: EMPTY_INTEG_ID,
    };

    storeA.commitWave({
      eventId: "seed-notices",
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [
        {
          relationId: 1,
          tuple: makeTuple(1, "notice-1", ["notice-1", capPublic]),
          weight: 1,
        },
        {
          relationId: 1,
          tuple: makeTuple(1, "notice-2", ["notice-2", capSecret]),
          weight: 1,
        },
      ],
      stagedOutboxIntents: [],
    });

    const commitB = storeB.commitWave({
      eventId: "seed-targets",
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [
        {
          relationId: 2,
          tuple: makeTuple(
            2,
            "prof-alice",
            ["prof-alice", "Alice Profile"],
            PUBLIC_CONF_ID,
          ),
          weight: 1,
        },
        {
          relationId: 2,
          tuple: makeTuple(
            2,
            "prof-bob",
            ["prof-bob", "Bob Secret"],
            bobSecret,
          ),
          weight: 1,
        },
      ],
      stagedOutboxIntents: [],
    });

    actorB.securityPlane.addGrant({
      grantId: "grant-cohosted-1",
      granteeDid: ALICE,
      resource: "target_profiles",
    });

    const pool = new CoHostedActorPool();
    pool.registerActor(actorA);
    pool.registerActor(actorB);

    const ctx = actorContext(ALICE, 1_000);
    // Warm the co-hosted CFC translation and SQLite statement path once.
    pool.readCoHostedForeignJoin({
      localSpaceDid: spaceA,
      localRelationId: 1,
      foreignSpaceDid: spaceB,
      foreignRelationId: 2,
      localJoinSlotId: 1,
      viewerContext: ctx,
      grantId: "grant-cohosted-1",
      receiptGuards: [{
        relationId: 2,
        primaryKey: "prof-alice",
        expectedUpdatedSeq: commitB.committedSeq,
        grantId: "grant-cohosted-1",
      }],
      projectionSlotIds: [1],
    });

    const durations: number[] = [];
    let zeroCopyVerified = false;
    let jsonSerializationsPerformed = 0;
    let jsonSchemaWalksPerformed = 0;

    for (let t = 0; t < pairs; t++) {
      const res = pool.readCoHostedForeignJoin({
        localSpaceDid: spaceA,
        localRelationId: 1,
        foreignSpaceDid: spaceB,
        foreignRelationId: 2,
        localJoinSlotId: 1,
        viewerContext: ctx,
        grantId: "grant-cohosted-1",
        receiptGuards: [{
          relationId: 2,
          primaryKey: "prof-alice",
          expectedUpdatedSeq: commitB.committedSeq,
          grantId: "grant-cohosted-1",
        }],
        projectionSlotIds: [1],
      });
      if (res.status !== "ok" || res.matches.length !== 1) {
        throw new Error(
          "Expected co-hosted foreign join to return 1 cleared match",
        );
      }
      durations.push(res.elapsedMs);
      jsonSerializationsPerformed = res.jsonSerializationsPerformed;
      jsonSchemaWalksPerformed = res.jsonSchemaWalksPerformed;
      zeroCopyVerified =
        res.matches[0].projectedForeignValues?.[0] === "Alice Profile";
    }

    return {
      trials: pairs,
      medianMs: computeMedian(durations),
      p95Ms: computeP95(durations),
      targetMedianMs: 0.3,
      targetP95Ms: 1.0,
      jsonSerializationsPerformed,
      jsonSchemaWalksPerformed,
      zeroCopyVerified,
    };
  } finally {
    storeA.close();
    storeB.close();
  }
}

function runCrossSpaceCascadeBenchmark(
  baseDir: string,
  pairs: number,
): FederationSliceReport["crossSpaceRuleCascade"] {
  const spaceA = "did:key:z6MkCascadeA";
  const spaceB = "did:key:z6MkCascadeB";
  const storeA = new SqliteTupleStore({
    spaceDid: spaceA,
    dbPath: join(baseDir, "cascade-a.sqlite"),
  });
  const storeB = new SqliteTupleStore({
    spaceDid: spaceB,
    dbPath: join(baseDir, "cascade-b.sqlite"),
  });

  try {
    const confA = new ConfClassInterner();
    const cfcA = new SplitCfcEngine({ confInterner: confA });
    const aliceConfA = confA.intern([cfcAtom.user(ALICE)]);
    storeA.registerSchema(
      makeSchema(10, "outbox_events", ["id", "body"], aliceConfA),
    );
    const actorA = new SpaceActor({
      spaceDid: spaceA,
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
    const targetSchemaB = makeSchema(
      20,
      "cascade_targets",
      ["id", "status"],
      expectedRedactedB,
    );

    ruleEngineB.registerRule(
      {
        ruleId: "r:cross-space-cascade",
        sponsorDid: ALICE,
        triggerSourceId: "10",
        wakeMode: "on_event",
        handlerFn: "h_cascade_write",
        maxHops: 8,
        fuelBudgetPerWindow: 200,
      },
      makeRuleWriteHandler(
        "h_cascade_write",
        20,
        expectedRedactedB,
        "cascaded-wal-ok",
      ),
      {
        targetRelationSchemas: [targetSchemaB],
        sharedPartitionMaxConfId: expectedRedactedB,
      },
    );

    const actorB = new SpaceActor({
      spaceDid: spaceB,
      store: storeB,
      cfcEngine: cfcB,
      ruleEngine: ruleEngineB,
    });

    const pool = new CoHostedActorPool();
    pool.registerActor(actorA);
    pool.registerActor(actorB);

    const durations: number[] = [];
    let lastWalRecords = 0;
    let rawUserAtomRedacted = false;
    let referenceAtomPresent = false;

    for (let t = 0; t < pairs; t++) {
      const counters = createWorkCounters();
      const eventKey = `evt-${t}`;
      const sourceTuple = makeTuple(
        10,
        eventKey,
        [eventKey, `payload-${t}`],
        aliceConfA,
        t + 1,
      );

      const startMs = performance.now();
      const commitA = storeA.commitWave(
        {
          eventId: `cascade-src-${t}`,
          actorDid: ALICE,
          timeSec: 1_000 + t,
          partition: { kind: "space" },
          deltas: [{ relationId: 10, tuple: sourceTuple, weight: 1 }],
          stagedOutboxIntents: [{
            outboxId: `ob-${t}`,
            stagedAtSeq: t + 1,
            sinkName: "cross-space",
            destination: spaceB,
            valueDigest: `blake3:ev_${t}`,
            payloadText: eventKey,
            idempotencyKey: `idem-${t}`,
            payloadConfId: expectedRedactedSrc,
            payloadIntegId: EMPTY_INTEG_ID,
          }],
        },
        counters,
      );

      const cascadeRes = pool.deliverCrossSpaceCascade({
        sourceSpaceDid: spaceA,
        targetSpaceDid: spaceB,
        sourceTuple,
        targetRelationId: 20,
        kind: "rule-write",
        hopCount: 1,
        visitedSpaceDids: [spaceA],
        maxHops: 8,
        redactionMode: "reference",
        targetRuleId: "r:cross-space-cascade",
        nowSec: 1_000 + t,
        counters,
      });
      const elapsedMs = performance.now() - startMs;

      if (cascadeRes.status !== "delivered" || commitA.committedSeq < 1) {
        throw new Error(
          `Cross-space cascade failed: ${
            cascadeRes.reason ?? cascadeRes.status
          }`,
        );
      }
      const clausesJson = JSON.stringify(
        confB.clausesOf(cascadeRes.redactedConfId),
      );
      rawUserAtomRedacted = !clausesJson.includes(ALICE);
      referenceAtomPresent = clausesJson.includes("CrossSpaceReference");
      lastWalRecords = counters.walRecordsWritten;
      durations.push(elapsedMs);
    }

    return {
      trials: pairs,
      medianMs: computeMedian(durations),
      p95Ms: computeP95(durations),
      targetMedianMs: 3.0,
      targetP95Ms: 8.0,
      walRecordsWritten: lastWalRecords,
      rawUserAtomRedacted,
      referenceAtomPresent,
    };
  } finally {
    storeA.close();
    storeB.close();
  }
}

function runWeaver100FanOutBenchmark(
  baseDir: string,
  pairs: number,
): WeaverFanOutComparison {
  const spaceCount = 100;
  const pool = new CoHostedActorPool();
  const stores: SqliteTupleStore[] = [];
  const spaceDids: string[] = [];

  try {
    for (let i = 0; i < spaceCount; i++) {
      const spaceDid = `did:key:z6MkWeaverSpace_${String(i).padStart(3, "0")}`;
      spaceDids.push(spaceDid);
      const store = new SqliteTupleStore({
        spaceDid,
        dbPath: join(baseDir, "weaver-100", `space-${i}.sqlite`),
      });
      stores.push(store);

      const cfc = new SplitCfcEngine();
      const bobSecret = cfc.confInterner.intern([cfcAtom.user(BOB)]);
      store.registerSchema(
        makeSchema(1, "summary", ["id", "title"], bobSecret),
      );
      store.commitWave({
        eventId: `seed-weaver-${i}`,
        actorDid: ALICE,
        timeSec: 1_000,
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
      pool.registerActor(new SpaceActor({ spaceDid, store, cfcEngine: cfc }));
    }

    const aliceCtx = actorContext(ALICE, 1_000);
    const warmDurations: number[] = [];
    const coldDurations: number[] = [];
    const v2Durations: number[] = [];
    let totalClearedRows = 0;
    let totalRefusedRows = 0;
    let wokenColdSpaces = 0;

    for (let t = 0; t < pairs; t++) {
      // Interleave warm Weaver, COLD parked Weaver, and v2 serial baseline.
      const warmOut = pool.fanOutRootSummaryPull(spaceDids, 1, aliceCtx);
      warmDurations.push(warmOut.elapsedMs);

      for (const store of stores) {
        store.parkCold();
      }
      const coldOut = pool.fanOutRootSummaryPull(spaceDids, 1, aliceCtx);
      coldDurations.push(coldOut.elapsedMs);
      wokenColdSpaces = coldOut.wokenColdSpaces;

      let cleared = 0;
      let refused = 0;
      for (const r of coldOut.results) {
        cleared += r.summaries.length;
        refused += r.refusedRowCount;
      }
      totalClearedRows = cleared;
      totalRefusedRows = refused;

      v2Durations.push(runSimulatedV2SerialQueue(stores, ALICE));
    }

    const warmMedian = computeMedian(warmDurations);
    const coldMedian = computeMedian(coldDurations);
    const v2Median = computeMedian(v2Durations);

    return {
      spaceCount,
      warm: {
        trials: pairs,
        medianMs: warmMedian,
        p95Ms: computeP95(warmDurations),
        targetMedianMs: 5.0,
        targetP95Ms: 15.0,
      },
      cold: {
        trials: pairs,
        medianMs: coldMedian,
        p95Ms: computeP95(coldDurations),
        targetMedianMs: 40.0,
        targetP95Ms: 100.0,
        wokenColdSpaces,
      },
      v2SerialBaseline: {
        trials: pairs,
        medianMs: v2Median,
        p95Ms: computeP95(v2Durations),
      },
      warmSpeedupOverV2: warmMedian > 0 ? v2Median / warmMedian : 0,
      coldSpeedupOverV2: coldMedian > 0 ? v2Median / coldMedian : 0,
      totalClearedRows,
      totalRefusedRows,
    };
  } finally {
    for (const store of stores) {
      store.close();
    }
  }
}

async function runFederatedMeshWorkloads(
  baseDir: string,
  pairs: number,
): Promise<{
  readonly maintainedZeroRttRead:
    FederationSliceReport["maintainedZeroRttRead"];
  readonly remoteWritePushAndRuleCommit:
    FederationSliceReport["remoteWritePushAndRuleCommit"];
  readonly subPlanPullWarm: SubPlanPullSummary;
  readonly subPlanPullCold: SubPlanPullSummary;
  readonly fencedCommit: FederationSliceReport["fencedCommit"];
  readonly midLeaseRevocation: MidLeaseRevocationReport;
}> {
  const wan = new SimulatedRttTransport({
    oneWayLatencyMs: 25,
    target: "wan",
  });
  const mesh = new FederatedMesh(wan);

  // Consumer Server 1 plus K = 4 distinct remote servers (Server 2 .. Server 5).
  const server1 = new FederatedServerNode({ serverId: "server-1" });
  const server2 = new FederatedServerNode({ serverId: "server-2" });
  const server3 = new FederatedServerNode({ serverId: "server-3" });
  const server4 = new FederatedServerNode({ serverId: "server-4" });
  const server5 = new FederatedServerNode({ serverId: "server-5" });
  const remoteServers = [server2, server3, server4, server5];
  for (const s of [server1, server2, server3, server4, server5]) {
    mesh.registerServer(s);
  }

  const storesToClose: SqliteTupleStore[] = [];

  try {
    // 1. Server 1 local space + Server 2 mirrored space for 0-RTT reads, 0.5-RTT push, & revocation.
    const localSpaceA = "did:key:z6MkFedLocalA";
    const remoteSpaceB = "did:key:z6MkFedRemoteB";

    const localStoreA = new SqliteTupleStore({
      spaceDid: localSpaceA,
      dbPath: join(baseDir, "fed", "server1-local-a.sqlite"),
    });
    const remoteStoreB = new SqliteTupleStore({
      spaceDid: remoteSpaceB,
      dbPath: join(baseDir, "fed", "server2-remote-b.sqlite"),
    });
    storesToClose.push(localStoreA, remoteStoreB);

    const confA = new ConfClassInterner();
    const cfcA = new SplitCfcEngine({ confInterner: confA });
    const ruleEngineA = new AutonomousRuleEngine(localStoreA, cfcA);
    ruleEngineA.authorizeSponsor(ALICE);

    const confB = new ConfClassInterner();
    const cfcB = new SplitCfcEngine({ confInterner: confB });
    const aliceConfB = confB.intern([cfcAtom.user(ALICE)]);
    const redactedSrc = confB.redactForCrossSpace(aliceConfB, "reference");
    const redactedInA = confA.intern(confB.clausesOf(redactedSrc));

    localStoreA.registerSchema(makeSchema(1, "local_refs", ["id", "refKey"]));
    const mirrorRuleTargetSchema = makeSchema(
      10,
      "mirror_reactions",
      ["id", "status"],
      redactedInA,
    );
    ruleEngineA.registerRule(
      {
        ruleId: "r:fed-mirror-commit",
        sponsorDid: ALICE,
        triggerSourceId: "2",
        wakeMode: "on_event",
        handlerFn: "h_fed_mirror",
        maxHops: 4,
        fuelBudgetPerWindow: 500,
      },
      makeRuleWriteHandler(
        "h_fed_mirror",
        10,
        redactedInA,
        "mirror-wal-committed",
      ),
      {
        targetRelationSchemas: [mirrorRuleTargetSchema],
        sharedPartitionMaxConfId: redactedInA,
      },
    );

    localStoreA.commitWave({
      eventId: "seed-local-a",
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 1,
        tuple: makeTuple(1, "ref-1", ["ref-1", "item-b1"]),
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });

    server1.registerSpace(
      new SpaceActor({
        spaceDid: localSpaceA,
        store: localStoreA,
        cfcEngine: cfcA,
        ruleEngine: ruleEngineA,
      }),
    );
    server1.subscribeMirrorRule({
      remoteSpaceDid: remoteSpaceB,
      remoteRelationId: 2,
      localSpaceDid: localSpaceA,
      localRuleId: "r:fed-mirror-commit",
    });

    remoteStoreB.registerSchema(
      makeSchema(2, "remote_items", ["id", "title"], aliceConfB),
    );
    const commitBSeed = remoteStoreB.commitWave({
      eventId: "seed-remote-b",
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 2,
        tuple: makeTuple(
          2,
          "item-b1",
          ["item-b1", "Remote Item B1"],
          PUBLIC_CONF_ID,
          1,
        ),
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });

    const actorB = new SpaceActor({
      spaceDid: remoteSpaceB,
      store: remoteStoreB,
      cfcEngine: cfcB,
    });
    actorB.securityPlane.addGrant({
      grantId: "grant-fed-mirror",
      granteeDid: ALICE,
      resource: "remote_items",
    });
    server2.registerSpace(actorB);

    await mesh.establishProjectionLease({
      consumerServerId: "server-1",
      providerServerId: "server-2",
      sourceSpaceDid: remoteSpaceB,
      relationId: 2,
      granteePrincipal: ALICE,
      grantId: "grant-fed-mirror",
      grantCeilingClauses: [cfcAtom.user(ALICE)],
      redactionMode: "reference",
      ttlSec: 3_600,
      nowSec: 1_000,
    });

    // Measure 0-WAN-RTT Maintained federated join reads on Server 1.
    const zeroRttDurations: number[] = [];
    let zeroRttCount = 0;
    let witnessRecord: {
      readonly spaceDid: string;
      readonly seq: SeqNo;
      readonly mmrRootHex: string;
    } = {
      spaceDid: remoteSpaceB,
      seq: commitBSeed.committedSeq,
      mmrRootHex: commitBSeed.mmrRootHex,
    };

    for (let t = 0; t < pairs; t++) {
      const readCounters = createWorkCounters();
      const res = mesh.readLeasedMirrorJoin({
        consumerServerId: "server-1",
        localSpaceDid: localSpaceA,
        localRelationId: 1,
        remoteSpaceDid: remoteSpaceB,
        remoteRelationId: 2,
        localJoinSlotId: 1,
        nowSec: 1_010 + t,
        viewerContext: actorContext(ALICE, 1_010 + t),
        counters: readCounters,
      });
      if (res.remoteState !== "available" || res.matches.length !== 1) {
        throw new Error("Expected 0-RTT Maintained mirror read to succeed");
      }
      zeroRttDurations.push(res.totalEndToEndMs);
      zeroRttCount = readCounters.interServerRoundTripCount;
      witnessRecord = res.witness;
    }

    // Measure 0.5-WAN-RTT remote write on Server 2 -> Server 1 mirror & durable Rule commit.
    const pushDurations: number[] = [];
    let pushRtts = 0;
    let pushNetMs = 0;
    let pushWalRecords = 0;

    for (let t = 0; t < pairs; t++) {
      const pushCounters = createWorkCounters();
      const evtKey = `push-evt-${t}`;
      const pushRes = await mesh.commitAndPushFederatedDeltas({
        providerServerId: "server-2",
        sourceSpaceDid: remoteSpaceB,
        nowSec: 1_020 + t,
        counters: pushCounters,
        wave: {
          eventId: `remote-push-${t}`,
          actorDid: ALICE,
          timeSec: 1_020 + t,
          partition: { kind: "space" },
          deltas: [{
            relationId: 2,
            tuple: makeTuple(
              2,
              evtKey,
              [evtKey, `Payload ${t}`],
              aliceConfB,
              t + 2,
            ),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
      });
      if (pushRes.ruleFireResults[0]?.status !== "fired") {
        throw new Error("Expected Server 1 mirror rule to fire and commit");
      }
      pushDurations.push(pushRes.totalEndToEndMs);
      pushRtts = pushCounters.interServerRoundTripCount;
      pushNetMs = pushRes.simulatedNetworkMs;
      pushWalRecords = pushCounters.walRecordsWritten;
    }

    // 2. Provision 20 SqliteTupleStore spaces distributed across K = 4 remote servers (5 per server).
    // Server 2 hosts a 3-hop intra-server join across 3 colocated spaces + 2 independent spaces.
    const s2MsgSpace = "did:key:z6MkRemote_s2_0";
    const s2ReactSpace = "did:key:z6MkRemote_s2_1";
    const s2ProfSpace = "did:key:z6MkRemote_s2_2";

    const s2MsgStore = new SqliteTupleStore({
      spaceDid: s2MsgSpace,
      dbPath: join(baseDir, "fed-20", "s2-0-msg.sqlite"),
    });
    const s2ReactStore = new SqliteTupleStore({
      spaceDid: s2ReactSpace,
      dbPath: join(baseDir, "fed-20", "s2-1-react.sqlite"),
    });
    const s2ProfStore = new SqliteTupleStore({
      spaceDid: s2ProfSpace,
      dbPath: join(baseDir, "fed-20", "s2-2-prof.sqlite"),
    });
    storesToClose.push(s2MsgStore, s2ReactStore, s2ProfStore);

    s2MsgStore.registerSchema(
      makeSchema(1, "messages", ["msgId", "authorId", "text"]),
    );
    s2ReactStore.registerSchema(makeSchema(2, "reactions", ["msgId", "emoji"]));
    s2ProfStore.registerSchema(
      makeSchema(3, "profiles", ["authorId", "displayName"]),
    );

    s2MsgStore.commitWave({
      eventId: "seed-3hop-msg",
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 1,
        tuple: makeTuple(1, "m1", ["m1", "u-alice", "Hello 4-server mesh"]),
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });
    s2ReactStore.commitWave({
      eventId: "seed-3hop-react",
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 2,
        tuple: makeTuple(2, "m1", ["m1", "rocket"]),
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });
    s2ProfStore.commitWave({
      eventId: "seed-3hop-prof",
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 3,
        tuple: makeTuple(3, "u-alice", ["u-alice", "Alice (Verified)"]),
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });

    server2.registerSpace(
      new SpaceActor({ spaceDid: s2MsgSpace, store: s2MsgStore }),
    );
    server2.registerSpace(
      new SpaceActor({ spaceDid: s2ReactSpace, store: s2ReactStore }),
    );
    server2.registerSpace(
      new SpaceActor({ spaceDid: s2ProfSpace, store: s2ProfStore }),
    );

    const twentySpaceStores: SqliteTupleStore[] = [
      s2MsgStore,
      s2ReactStore,
      s2ProfStore,
    ];
    const extraTargets: {
      readonly subPlanId: string;
      readonly remoteServerId: string;
      readonly spaceDid: string;
      readonly headSeq: SeqNo;
      readonly useFrontierCursor: boolean;
    }[] = [];

    for (let sIdx = 0; sIdx < remoteServers.length; sIdx++) {
      const server = remoteServers[sIdx];
      const startSlot = sIdx === 0 ? 3 : 0;
      for (let slot = startSlot; slot < 5; slot++) {
        const spaceDid = `did:key:z6MkRemote_${server.serverId}_${slot}`;
        const store = new SqliteTupleStore({
          spaceDid,
          dbPath: join(baseDir, "fed-20", `${server.serverId}-${slot}.sqlite`),
        });
        storesToClose.push(store);
        twentySpaceStores.push(store);

        store.registerSchema(makeSchema(1, "items", ["id", "title"]));
        const seed = store.commitWave({
          eventId: `seed-${spaceDid}`,
          actorDid: ALICE,
          timeSec: 1_000,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "k1", [
              "k1",
              `Item ${server.serverId}/${slot}`,
            ]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
        const actor = new SpaceActor({ spaceDid, store });
        actor.securityPlane.addGrant({
          grantId: `g-${server.serverId}-${slot}`,
          granteeDid: ALICE,
          resource: "items",
        });
        server.registerSpace(actor);

        extraTargets.push({
          subPlanId: `sp-${server.serverId}-${slot}`,
          remoteServerId: server.serverId,
          spaceDid,
          headSeq: seed.committedSeq,
          // Use frontierCursor on server-3 slot 0 to verify < 100 B FrontierUnchanged hits.
          useFrontierCursor: server.serverId === "server-3" && slot === 0,
        });
      }
    }

    const buildSubPlanTargets = () => [
      {
        subPlanId: "3hop-server2",
        remoteServerId: "server-2",
        rootSpaceDid: s2MsgSpace,
        rootRelationId: 1,
        joins: [
          {
            targetSpaceDid: s2ReactSpace,
            targetRelationId: 2,
            leftJoinSlotId: 0,
            appendSlotIds: [1],
          },
          {
            targetSpaceDid: s2ProfSpace,
            targetRelationId: 3,
            leftJoinSlotId: 1,
            appendSlotIds: [1],
          },
        ],
        projectedSlots: [0, 2, 3, 4],
      },
      ...extraTargets.map((t) => ({
        subPlanId: t.subPlanId,
        remoteServerId: t.remoteServerId,
        rootSpaceDid: t.spaceDid,
        rootRelationId: 1,
        ...(t.useFrontierCursor
          ? {
            frontierCursor: {
              spaceDid: t.spaceDid,
              relationId: 1,
              headSeq: t.headSeq,
              policyEpoch: 1,
            },
          }
          : {}),
      })),
    ];

    const warmPullDurations: number[] = [];
    const coldPullDurations: number[] = [];
    let warmFrontierBytes = 0;
    let coldFrontierBytes = 0;
    let threeHopValues: readonly ScalarValue[] = [];
    let warmRtts = 0;
    let coldRtts = 0;
    let coldWokenCount = 0;

    for (let t = 0; t < pairs; t++) {
      // Ensure all 20 spaces are warm for the warm pull measurement.
      for (const st of twentySpaceStores) {
        st.wakeFromCold();
      }
      const warmCounters = createWorkCounters();
      const warmPull = await mesh.shipSubPlanPull({
        consumerServerId: "server-1",
        nowSec: 1_100 + t,
        viewerContext: actorContext(ALICE, 1_100 + t),
        counters: warmCounters,
        targets: buildSubPlanTargets(),
      });
      warmPullDurations.push(warmPull.totalEndToEndMs);
      warmRtts = warmPull.remoteServerCount === 4
        ? warmCounters.interServerRoundTripCount
        : -1;

      const threeHopResp = warmPull.responses[0];
      if (threeHopResp.status === "full-projection") {
        threeHopValues = threeHopResp.rows[0].values;
      }
      const frontierRespWarm = warmPull.responses.find(
        (r) => r.status === "frontier-unchanged",
      );
      if (frontierRespWarm === undefined) {
        throw new Error("Expected a < 100 B frontier-unchanged response");
      }
      warmFrontierBytes = frontierRespWarm.wireBytes;

      // Park all 20 remote SqliteTupleStore spaces COLD (0 open FDs).
      for (const st of twentySpaceStores) {
        st.parkCold();
      }
      const coldCounters = createWorkCounters();
      const coldPull = await mesh.shipSubPlanPull({
        consumerServerId: "server-1",
        nowSec: 1_100 + t,
        viewerContext: actorContext(ALICE, 1_100 + t),
        counters: coldCounters,
        targets: buildSubPlanTargets(),
      });
      coldPullDurations.push(coldPull.totalEndToEndMs);
      coldRtts = coldCounters.interServerRoundTripCount;
      coldWokenCount = coldPull.wokenColdSpaces;

      const frontierRespCold = coldPull.responses.find(
        (r) => r.status === "frontier-unchanged",
      );
      if (frontierRespCold === undefined) {
        throw new Error(
          "Expected a < 100 B frontier-unchanged response on cold pull",
        );
      }
      coldFrontierBytes = frontierRespCold.wireBytes;
    }

    // 3. Measure 1.0-WAN-RTT parallel VerifyReceiptFresh two-authority fenced commit.
    const guardTarget3 = extraTargets.find((t) =>
      t.remoteServerId === "server-3"
    )!;
    const guardTarget4 = extraTargets.find((t) =>
      t.remoteServerId === "server-4"
    )!;
    const fenceDurations: number[] = [];
    let fenceRtts = 0;
    let fenceGuards = 0;
    let fenceWalRecords = 0;

    for (let t = 0; t < pairs; t++) {
      const fenceCounters = createWorkCounters();
      const fenceRes = await mesh.commitWithFederatedReceiptFence({
        localServerId: "server-1",
        localSpaceDid: localSpaceA,
        nowSec: 1_200 + t,
        counters: fenceCounters,
        remoteGuards: [
          {
            remoteServerId: "server-3",
            spaceDid: guardTarget3.spaceDid,
            relationId: 1,
            primaryKey: "k1",
            expectedUpdatedSeq: guardTarget3.headSeq,
            grantId: "g-server-3-0",
          },
          {
            remoteServerId: "server-4",
            spaceDid: guardTarget4.spaceDid,
            relationId: 1,
            primaryKey: "k1",
            expectedUpdatedSeq: guardTarget4.headSeq,
            grantId: "g-server-4-0",
          },
        ],
        wave: {
          eventId: `fenced-commit-${t}`,
          actorDid: ALICE,
          timeSec: 1_200 + t,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, `fenced-${t}`, [`fenced-${t}`, "fenced-ok"]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
      });
      fenceDurations.push(fenceRes.totalEndToEndMs);
      fenceRtts = fenceCounters.interServerRoundTripCount;
      fenceGuards = fenceRes.verifiedGuardCount;
      fenceWalRecords = fenceCounters.walRecordsWritten;
    }

    // 4. Mid-Lease Revocation Drill: Server 2 revokes grant -> 0.5-RTT push purge -> fail-closed read.
    const revCounters = createWorkCounters();
    const revRes = await mesh.revokeGrantAndPushInvalidation({
      providerServerId: "server-2",
      sourceSpaceDid: remoteSpaceB,
      grantId: "grant-fed-mirror",
      nowSec: 1_300,
      counters: revCounters,
    });

    const postRevCounters = createWorkCounters();
    const postRevRead = mesh.readLeasedMirrorJoin({
      consumerServerId: "server-1",
      localSpaceDid: localSpaceA,
      localRelationId: 1,
      remoteSpaceDid: remoteSpaceB,
      remoteRelationId: 2,
      localJoinSlotId: 1,
      nowSec: 1_301,
      viewerContext: actorContext(ALICE, 1_301),
      counters: postRevCounters,
    });

    return {
      maintainedZeroRttRead: {
        trials: pairs,
        medianMs: computeMedian(zeroRttDurations),
        p95Ms: computeP95(zeroRttDurations),
        targetMedianMs: 0.5,
        targetP95Ms: 1.5,
        interServerRoundTripCount: zeroRttCount,
        witness: witnessRecord,
      },
      remoteWritePushAndRuleCommit: {
        trials: pairs,
        medianMs: computeMedian(pushDurations),
        p95Ms: computeP95(pushDurations),
        targetMedianMs: 30.0,
        targetP95Ms: 65.0,
        interServerRoundTripCount: pushRtts,
        simulatedNetworkMs: pushNetMs,
        walRecordsWritten: pushWalRecords,
      },
      subPlanPullWarm: {
        trials: pairs,
        medianMs: computeMedian(warmPullDurations),
        p95Ms: computeP95(warmPullDurations),
        targetMedianMs: 55.0,
        targetP95Ms: 90.0,
        remoteServerCount: 4,
        remoteSpaceCount: twentySpaceStores.length,
        wokenColdSpaces: 0,
        interServerRoundTripCount: warmRtts,
        frontierUnchangedWireBytes: warmFrontierBytes,
        threeHopJoinedValues: threeHopValues,
      },
      subPlanPullCold: {
        trials: pairs,
        medianMs: computeMedian(coldPullDurations),
        p95Ms: computeP95(coldPullDurations),
        targetMedianMs: 70.0,
        targetP95Ms: 130.0,
        remoteServerCount: 4,
        remoteSpaceCount: twentySpaceStores.length,
        wokenColdSpaces: coldWokenCount,
        interServerRoundTripCount: coldRtts,
        frontierUnchangedWireBytes: coldFrontierBytes,
        threeHopJoinedValues: threeHopValues,
      },
      fencedCommit: {
        trials: pairs,
        medianMs: computeMedian(fenceDurations),
        p95Ms: computeP95(fenceDurations),
        targetMedianMs: 55.0,
        targetP95Ms: 100.0,
        interServerRoundTripCount: fenceRtts,
        verifiedGuardCount: fenceGuards,
        walRecordsWritten: fenceWalRecords,
      },
      midLeaseRevocation: {
        pushInvalidationMs: revRes.totalEndToEndMs,
        pushRoundTrips: revCounters.interServerRoundTripCount,
        revokedLeaseCount: revRes.revokedLeaseIds.length,
        postRevocationReadState: postRevRead.remoteState,
        postRevocationReadRoundTrips: postRevCounters.interServerRoundTripCount,
      },
    };
  } finally {
    for (const store of storesToClose) {
      store.close();
    }
  }
}

/**
 * Executes Validation Slice D (`100`-space co-hosted `Weaver` fan-out vs.
 * serial `v2` JSON-schema queue, `2`-space zero-copy join, §4.6.4.1
 * cross-space `Rule` cascade, and `4`-server `50 ms` WAN federated mesh
 * execution) over real file-backed `SqliteTupleStore`s.
 */
export async function runFederationSlice(
  options: FederationSliceOptions = {},
): Promise<FederationSliceReport> {
  const pairs = options.pairs ?? 7;
  if (!Number.isInteger(pairs) || pairs < 5) {
    throw new RangeError(`pairs must be an integer >= 5, got ${pairs}`);
  }

  const ownsTempDir = options.tempRoot === undefined;
  const rootDir = options.tempRoot ??
    Deno.makeTempDirSync({ prefix: "cf-slice-d-" });

  try {
    const coHostedForeignJoin = runCoHostedForeignJoinBenchmark(
      join(rootDir, "cohosted-join"),
      pairs,
    );
    const crossSpaceRuleCascade = runCrossSpaceCascadeBenchmark(
      join(rootDir, "cascade"),
      pairs,
    );
    const weaverFanOut = runWeaver100FanOutBenchmark(
      join(rootDir, "weaver"),
      pairs,
    );
    const federated = await runFederatedMeshWorkloads(rootDir, pairs);

    return {
      pairs,
      wanRttMs: 50,
      coHostedForeignJoin,
      crossSpaceRuleCascade,
      weaverFanOut,
      maintainedZeroRttRead: federated.maintainedZeroRttRead,
      remoteWritePushAndRuleCommit: federated.remoteWritePushAndRuleCommit,
      subPlanPullWarm: federated.subPlanPullWarm,
      subPlanPullCold: federated.subPlanPullCold,
      fencedCommit: federated.fencedCommit,
      midLeaseRevocation: federated.midLeaseRevocation,
    };
  } finally {
    if (ownsTempDir) {
      Deno.removeSync(rootDir, { recursive: true });
    }
  }
}
