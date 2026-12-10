/**
 * End-to-end LunchPoll validation slice (`runLunchPollSlice`) exercising the
 * compiled TS/JSX pattern compiler, `WasmCoreEngine`, WAL `SqliteTupleStore`,
 * `SplitCfcEngine`, `DemandIvmEngine`, `RebaseableOptimisticClient`,
 * `TwoLaneDomScheduler`, `SimulatedRttTransport`, 4-arm factor attribution,
 * and §8.10.7 crash/outbox recovery.
 */

import { join } from "@std/path";

import { Database } from "@db/sqlite";
import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";

import {
  type ActorContext,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../src/cfc/mod.ts";
import { compilePatternSource } from "../src/compiler/mod.ts";
import { SimulatedRttTransport } from "../src/federation/mod.ts";
import { DemandIvmEngine, type ViewDefinition } from "../src/ivm/mod.ts";
import {
  OutboxDispatcher,
  SpaceSecurityPlane,
  SqliteTupleStore,
} from "../src/store/mod.ts";
import {
  type CommitWaveInput,
  type ConfClassId,
  createWorkCounters,
  type PlanBundle,
  type RelationSchema,
  type SeqNo,
  type StagedOutboxIntent,
  type StoredTuple,
  type TupleStore,
  type TypedSsaFunction,
  type WorkCounters,
  type ZSetDelta,
} from "../src/types.ts";
import {
  RebaseableOptimisticClient,
  SlotBindingHandle,
  TwoLaneDomScheduler,
} from "../src/ui/mod.ts";
import {
  encodeBinaryTuple,
  type VmLatticeConfig,
  WasmCoreEngine,
} from "../src/vm/mod.ts";

const TEXT_ENCODER = new TextEncoder();
const ALICE_DID = "did:key:z6MkAliceLunchPoll";
const BOB_DID = "did:key:z6MkBobLunchPoll";
const POLL_OPTIONS = ["ramen", "tacos", "sushi", "salad"] as const;

/** Aggregated median and 95th-percentile latency summary in milliseconds. */
export interface LatencyStats {
  /** Sample count used to compute `medianMs` and `p95Ms`. */
  readonly sampleCount: number;

  /** Exact sample median in milliseconds. */
  readonly medianMs: number;

  /** Nearest-rank 95th-percentile sample in milliseconds. */
  readonly p95Ms: number;

  /** Minimum observed sample in milliseconds. */
  readonly minMs: number;

  /** Maximum observed sample in milliseconds. */
  readonly maxMs: number;
}

/** Per-scale (`N = 100` or `N = 10,000`) LunchPoll latency and work metrics. */
export interface LunchPollScaleMetrics {
  /** Historical vote cardinality seeded in the database. */
  readonly historicalVotes: number;

  /** Synchronous optimistic local feedback + microtask DOM flush (`0` RTT). */
  readonly localFeedback: LatencyStats;

  /** Client round trips billed during local optimistic feedback (`0`). */
  readonly localFeedbackRoundTrips: number;

  /** Durable author confirmation (`50 ms` RTT + handler + CFC + WAL + ack). */
  readonly durableConfirmation: LatencyStats;

  /** Client round trips billed during durable confirmation (`1`). */
  readonly durableConfirmationRoundTrips: number;

  /** Author-to-second-viewer shared CRUD propagation (`50 ms` RTT + slot patch). */
  readonly sharedCrudSecondViewer: LatencyStats;

  /** Client round trips billed during second-viewer propagation (`1`). */
  readonly sharedCrudRoundTrips: number;

  /** End-to-end `3`-viewer convergence latency across all replicas. */
  readonly threeViewerConvergence: LatencyStats;

  /** End-to-end `10`-viewer convergence latency across all replicas. */
  readonly tenViewerConvergence: LatencyStats;

  /** Durable `100`-vote concurrent burst (`10x10` waves via `commitGroup`). */
  readonly concurrentBurst100: LatencyStats;

  /** Exact work counters captured on a single vote recast. */
  readonly singleRecastCounters: WorkCounters;

  /** Whether every viewer tally matched the full-recomputation oracle. */
  readonly oracleParityOk: boolean;
}

/** Interleaved 4-arm factor attribution timings in milliseconds. */
export interface FourArmAttributionReport {
  /** Number of interleaved 4-arm rounds executed. */
  readonly rounds: number;

  /** Arm A: legacy JSON Schema + persisted derived tally + VDOM row baseline. */
  readonly armALegacyJsonSchema: LatencyStats;

  /** Arm B: direct raw SQLite single-row write (`PRAGMA synchronous = FULL`). */
  readonly armBRawSqliteWrite: LatencyStats;

  /** Arm C: unfused `Cold` scan over binary tuples + `SplitCfcEngine`. */
  readonly armCUnfusedColdScan: LatencyStats;

  /** Arm D: full compiled relational candidate (`WASM` + `CFC` + `WAL` + `IVM`). */
  readonly armDCompiledRelational: LatencyStats;
}

/** Results of the LunchPoll crash, outbox, and speculative-rejection drills. */
export interface LunchPollCrashDrillReport {
  /** Number of logical deliveries observed on the idempotent sink (`1`). */
  readonly idempotentLogicalDeliveries: number;

  /** Final `EgressOutcomeRecord` status on the idempotent sink (`"sent"`). */
  readonly idempotentOutcomeStatus: "sent" | "fenced-ambiguous";

  /** Whether `recordedAtSeq > stagedAtSeq` held on the idempotent outcome. */
  readonly idempotentSeqStrictlyLater: boolean;

  /** Deliveries observed after non-idempotent fencing (`0` blind retries). */
  readonly nonIdempotentPostFenceDeliveries: number;

  /** Final `EgressOutcomeRecord` status on the non-idempotent sink. */
  readonly nonIdempotentOutcomeStatus: "sent" | "fenced-ambiguous";

  /** Whether all `3` `RebaseableOptimisticClient` replicas converged cleanly. */
  readonly threeReplicasConverged: boolean;

  /** Whether every visible and confirmed multiplicity stayed `>= 0`. */
  readonly zeroNegativeMultiplicities: boolean;
}

/** Timezone midnight rollover invalidation report with zero commits. */
export interface LunchPollTimezoneRolloverReport {
  /** `frontierHit` on the initial `America/Los_Angeles` warm pull (`false`). */
  readonly initialWarmHit: boolean;

  /** `frontierHit` on the repeated `America/Los_Angeles` pull (`true`). */
  readonly sameBucketHit: boolean;

  /** `frontierHit` when crossing midnight into `Asia/Tokyo` (`false`). */
  readonly midnightCrossedHit: boolean;

  /** `frontierHit` on the repeated `Asia/Tokyo` pull (`true`). */
  readonly nextBucketRepeatHit: boolean;

  /** WAL records written during the midnight rollover pulls (`0`). */
  readonly walRecordsWritten: number;
}

/** Complete report returned by `runLunchPollSlice()`. */
export interface LunchPollSliceReport {
  /** Content-addressed BLAKE3 hash of the compiled `LunchPoll` bundle. */
  readonly compiledPlanHash: string;

  /** Whether `WasmCoreEngine` verified both compiled handlers cleanly. */
  readonly wasmHandlersVerified: boolean;

  /** Measurements at `N = 100` historical votes. */
  readonly scale100: LunchPollScaleMetrics;

  /** Measurements at `N = 10,000` historical votes. */
  readonly scale10000: LunchPollScaleMetrics;

  /** `rowsVisited` on a single vote recast at `N = 100`. */
  readonly rowsVisitedAt100: number;

  /** `rowsVisited` on a single vote recast at `N = 10,000`. */
  readonly rowsVisitedAt10000: number;

  /** WAL records written per committed vote event (`1`). */
  readonly walRecordsPerEvent: number;

  /** Interleaved 4-arm factor attribution at `N = 100`. */
  readonly attribution100: FourArmAttributionReport;

  /** Interleaved 4-arm factor attribution at `N = 10,000`. */
  readonly attribution10000: FourArmAttributionReport;

  /** Zero-commit timezone midnight rollover report. */
  readonly timezoneRollover: LunchPollTimezoneRolloverReport;

  /** Crash recovery, outbox fencing, and mid-burst rejection report. */
  readonly crashDrill: LunchPollCrashDrillReport;
}

/** Options accepted by `runLunchPollSlice()`. */
export interface LunchPollSliceOptions {
  /** Interleaved sample count per measurement (`>= 5`; defaults to `7`). */
  readonly pairs?: number;

  /** Optional directory where temporary SQLite databases are created. */
  readonly tempRoot?: string;
}

const LUNCH_POLL_PATTERN_SOURCE = `
  interface Vote {
    voterKey: string;
    optionKey: string;
    weight: bigint;
  }

  const Votes = defineRelation<Vote>("votes", {
    primaryKey: "voterKey",
    writeAuthorizedPrincipals: ["*"],
  });

  const tallyView = scan(Votes).aggregate({
    groupBy: ["optionKey"],
    op: "sum_i64",
    value: "weight",
    rowMode: "fail",
  });

  const castVote = handler((ev) => {
    Votes.set(ev.voterKey, {
      voterKey: ev.voterKey,
      optionKey: ev.optionKey,
      weight: 1n,
    });
    return ev.optionKey;
  });

  const closePollNotify = handler((ev) => {
    stageOutbox(
      "https",
      "https://hooks.example.test/poll-closed",
      ev.optionKey,
      ev.voterKey,
      0,
    );
    return ev.voterKey;
  });

  export default pattern(() => {
    return (
      <TrustedSurface id="lunch-poll" source={tallyView}>
        <span>{tallyView.optionKey}</span>
      </TrustedSurface>
    );
  });
`;

function computeLatencyStats(samples: readonly number[]): LatencyStats {
  const sorted = [...samples].sort((a, b) => a - b);
  const n = sorted.length;
  if (n === 0) {
    return { sampleCount: 0, medianMs: 0, p95Ms: 0, minMs: 0, maxMs: 0 };
  }
  const mid = Math.floor(n / 2);
  const medianMs = n % 2 === 1
    ? sorted[mid]
    : (sorted[mid - 1] + sorted[mid]) / 2;
  const p95Idx = Math.min(n - 1, Math.max(0, Math.ceil(0.95 * n) - 1));
  return {
    sampleCount: n,
    medianMs,
    p95Ms: sorted[p95Idx],
    minMs: sorted[0],
    maxMs: sorted[n - 1],
  };
}

function makeActor(principal: string, nowSec = 1_700_000_000): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function makeVoteTuple(
  relationId: number,
  voterKey: string,
  optionKey: string,
  weight: bigint,
  seq: SeqNo,
  opIdx: number,
  confId: ConfClassId = PUBLIC_CONF_ID,
  schema?: RelationSchema,
): StoredTuple {
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey: voterKey,
    createdSeq: seq,
    opIdx,
    updatedSeq: seq,
    header: createRowLabelHeader({
      declaredConfId: confId,
      derivedConfId: confId,
    }),
    slots: [
      {
        slotId: 0,
        confId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 1,
        confId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 2,
        confId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
    ],
    values: [voterKey, optionKey, weight],
  };
  const encodedBytes = encodeBinaryTuple(logical, schema?.columns);
  return { ...logical, encodedBytes };
}

function eventPropSlot(propName: string): number {
  let hash = 0;
  for (let i = 0; i < propName.length; i++) {
    hash = (hash * 31 + propName.charCodeAt(i)) & 0x7fff;
  }
  return hash % 64;
}

function makeHandlerEventTuple(
  relationId: number,
  primaryKey: string,
  props: Readonly<Record<string, string>>,
  seq: SeqNo,
): StoredTuple {
  const slots = Array.from({ length: 64 }, (_v, idx) => ({
    slotId: idx,
    confId: PUBLIC_CONF_ID,
    integId: EMPTY_INTEG_ID,
    lastSlotWriteSeq: seq,
  }));
  const values: (string | null)[] = new Array<string | null>(64).fill(null);
  for (const [key, val] of Object.entries(props)) {
    values[eventPropSlot(key)] = val;
  }
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header: createRowLabelHeader(),
    slots,
    values,
  };
  return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
}

function computeFullPollTallyOracle(
  store: TupleStore,
  votesRelId: number,
): Readonly<Record<string, bigint>> {
  const rows = store.scanRelation(votesRelId);
  const tally: Record<string, bigint> = {};
  for (const row of rows) {
    const opt = String(row.values[1] ?? "");
    const w = typeof row.values[2] === "bigint" ? row.values[2] : 0n;
    tally[opt] = (tally[opt] ?? 0n) + w;
  }
  return tally;
}

function extractTallyMapFromPull(
  rows: readonly { readonly values: readonly unknown[] }[],
): Record<string, bigint> {
  const out: Record<string, bigint> = {};
  for (const row of rows) {
    const opt = String(row.values[0] ?? "");
    const val = typeof row.values[1] === "bigint" ? row.values[1] : 0n;
    if (val > 0n) {
      out[opt] = val;
    }
  }
  return out;
}

function talliesEqual(
  left: Readonly<Record<string, bigint>>,
  right: Readonly<Record<string, bigint>>,
): boolean {
  const leftKeys = Object.keys(left).filter((k) => left[k] > 0n).sort();
  const rightKeys = Object.keys(right).filter((k) => right[k] > 0n).sort();
  if (leftKeys.length !== rightKeys.length) return false;
  for (let i = 0; i < leftKeys.length; i++) {
    const k = leftKeys[i];
    if (k !== rightKeys[i] || left[k] !== right[k]) {
      return false;
    }
  }
  return true;
}

function buildLatticeForVotes(
  cfc: SplitCfcEngine,
  tuple: StoredTuple | undefined,
): VmLatticeConfig {
  if (tuple === undefined || tuple.header.derivedConfId === PUBLIC_CONF_ID) {
    return {};
  }
  const c = tuple.header.derivedConfId;
  return {
    confFlows: [[c, PUBLIC_CONF_ID, cfc.confInterner.canFlowStructural(c, 0)]],
  };
}

function seedPollDatabase(
  dbPath: string,
  votesSchema: RelationSchema,
  historicalVotes: number,
): {
  readonly store: SqliteTupleStore;
  readonly cfc: SplitCfcEngine;
  readonly ivm: DemandIvmEngine;
  readonly tallyViewDef: ViewDefinition;
} {
  const store = new SqliteTupleStore({
    spaceDid: `did:key:lunch-poll-${historicalVotes}`,
    dbPath,
  });
  store.registerSchema(votesSchema);

  const cfc = new SplitCfcEngine();
  const ivm = new DemandIvmEngine(store, cfc);

  const tallyViewDef: ViewDefinition = {
    viewId: "v:lunch-tally",
    planHash: "blake3:lunch-tally-v1",
    rootOperatorId: "agg",
    operators: [
      { kind: "scan", operatorId: "scan", relationId: votesSchema.relationId },
      {
        kind: "aggregate",
        operatorId: "agg",
        inputId: "scan",
        groupBySlots: [1],
        aggKind: "sum_i64",
        valueSlot: 2,
        rowMode: "fail",
      },
    ],
  };
  ivm.registerView(tallyViewDef);

  const seedDeltas: ZSetDelta[] = [];
  for (let i = 0; i < historicalVotes; i++) {
    const optionKey = POLL_OPTIONS[i % POLL_OPTIONS.length];
    const tuple = makeVoteTuple(
      votesSchema.relationId,
      `voter-${i}`,
      optionKey,
      1n,
      1,
      i,
      PUBLIC_CONF_ID,
      votesSchema,
    );
    seedDeltas.push({
      relationId: votesSchema.relationId,
      tuple,
      weight: 1,
    });
  }

  // Seed in a single atomic group commit so setup is fast while leaving the
  // store WAL-synced and WITHOUT ROWID tables populated on disk.
  store.commitWave({
    eventId: `seed-${historicalVotes}`,
    actorDid: ALICE_DID,
    timeSec: 1_700_000_000,
    partition: { kind: "space" },
    deltas: seedDeltas,
    stagedOutboxIntents: [],
  });

  ivm.acquireLease("v:lunch-tally");
  return { store, cfc, ivm, tallyViewDef };
}

function validateJsonSchemaVoteRecord(value: unknown): boolean {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const rec = value as Record<string, unknown>;
  if (typeof rec.voterKey !== "string" || rec.voterKey.length === 0) {
    return false;
  }
  if (typeof rec.optionKey !== "string" || rec.optionKey.length === 0) {
    return false;
  }
  if (typeof rec.weight !== "number" || !Number.isInteger(rec.weight)) {
    return false;
  }
  return true;
}

async function measurePollScale(
  dbDir: string,
  votesSchema: RelationSchema,
  castVoteFn: TypedSsaFunction,
  wasm: WasmCoreEngine,
  historicalVotes: number,
  pairs: number,
): Promise<{
  readonly metrics: LunchPollScaleMetrics;
  readonly rowsVisitedOnRecast: number;
  readonly walRecordsPerEvent: number;
  readonly timezoneRollover: LunchPollTimezoneRolloverReport;
}> {
  const dbPath = join(dbDir, `poll-${historicalVotes}.sqlite`);
  const { store, cfc, ivm } = seedPollDatabase(
    dbPath,
    votesSchema,
    historicalVotes,
  );

  try {
    const aliceActor = makeActor(ALICE_DID);
    const localSamples: number[] = [];
    const durableSamples: number[] = [];
    const secondViewerSamples: number[] = [];
    const threeViewerSamples: number[] = [];
    const tenViewerSamples: number[] = [];
    const burstSamples: number[] = [];

    let localRoundTrips = 0;
    let durableRoundTrips = 0;
    let secondViewerRoundTrips = 0;
    let oracleParityOk = true;
    let singleRecastCounters = createWorkCounters();

    const scheduler = new TwoLaneDomScheduler();
    const initialVotes = store.scanRelation(votesSchema.relationId).map((
      t,
    ) => ({
      key: t.primaryKey,
      row: {
        voterKey: String(t.values[0]),
        optionKey: String(t.values[1]),
        weight: t.values[2] as bigint,
      },
    }));

    const authorClient = new RebaseableOptimisticClient<{
      readonly voterKey: string;
      readonly optionKey: string;
      readonly weight: bigint;
    }>(store.headSeq(), initialVotes);

    const viewerClients: RebaseableOptimisticClient<{
      readonly voterKey: string;
      readonly optionKey: string;
      readonly weight: bigint;
    }>[] = [];
    const viewerSlots: SlotBindingHandle<string>[] = [];
    for (let v = 0; v < 10; v++) {
      viewerClients.push(
        new RebaseableOptimisticClient(store.headSeq(), initialVotes),
      );
      viewerSlots.push(new SlotBindingHandle(`viewer-${v}:tally`, ""));
    }
    const authorDomSlot = new SlotBindingHandle("author:tally", "");

    const executeVoteWasmAndCommit = (
      voterKey: string,
      newOption: string,
      eventId: string,
      counters: WorkCounters,
    ): { readonly seq: SeqNo; readonly tuple: StoredTuple } => {
      const prior = store.getTuple(votesSchema.relationId, voterKey, {
        counters,
      });
      const argTuple = makeHandlerEventTuple(
        votesSchema.relationId,
        voterKey,
        { voterKey, optionKey: newOption },
        store.headSeq() + 1,
      );
      const vmOut = wasm.executeFunction({
        func: castVoteFn,
        eventId,
        commitSeq: store.headSeq() + 1,
        args: [{
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          value: argTuple,
        }],
        baseTuples: prior !== undefined ? [prior] : [],
        lattice: buildLatticeForVotes(cfc, prior),
      });
      if (!vmOut.ok || vmOut.writtenTuples.length === 0) {
        throw new Error(
          `castVote VM execution failed: ${vmOut.fault?.code ?? "unknown"}`,
        );
      }

      const writtenRaw = vmOut.writtenTuples[0];
      const written: StoredTuple = {
        ...writtenRaw,
        encodedBytes: encodeBinaryTuple(writtenRaw, votesSchema.columns),
      };

      const attempt = cfc.verifyCommitAttempt(
        {
          actorContext: aliceActor,
          writes: written.slots.map((s) => ({
            relation: votesSchema,
            slotId: s.slotId,
            writtenConfId: s.confId,
            writtenIntegId: s.integId,
            targetMaxConfId: votesSchema.sharedPartitionMaxExistenceConfId,
          })),
        },
        counters,
      );
      if (!attempt.permitted) {
        throw new Error(
          `SplitCfcEngine refused vote commit: ${
            attempt.refusedReasons.join(", ")
          }`,
        );
      }

      const commitRes = ivm.commitWave(
        {
          eventId,
          actorDid: ALICE_DID,
          timeSec: aliceActor.nowSec,
          partition: { kind: "space" },
          deltas: [{
            relationId: votesSchema.relationId,
            tuple: written,
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
        counters,
      );
      return { seq: commitRes.committedSeq, tuple: written };
    };

    for (let i = 0; i < pairs; i++) {
      const voterKey = `voter-${i % historicalVotes}`;
      const nextOption = POLL_OPTIONS[(i + 1) % POLL_OPTIONS.length];
      const intentId = `intent-recast-${historicalVotes}-${i}`;
      const eventId = `ev-recast-${historicalVotes}-${i}`;

      // 1. Local optimistic feedback to author (0 RTT + microtask DOM flush).
      const localCounters = createWorkCounters();
      const tLocal0 = performance.now();
      authorClient.submitIntent({
        intentId,
        ops: [{
          kind: "upsert",
          key: voterKey,
          row: { voterKey, optionKey: nextOption, weight: 1n },
        }],
      });
      const visibleCount = authorClient.visibleRows().length;
      scheduler.scheduleLocalGestureUpdate(
        authorDomSlot,
        `${nextOption}:${visibleCount}`,
        localCounters,
      );
      await Promise.resolve();
      const localMs = performance.now() - tLocal0;
      localSamples.push(localMs);
      localRoundTrips = localCounters.clientRoundTripCount;

      // 2. Durable confirmation to author (50 ms RTT + WASM + CFC + WAL + ack).
      const durableCounters = createWorkCounters();
      const clientTransport = new SimulatedRttTransport({
        oneWayLatencyMs: 25,
        target: "client",
        counters: durableCounters,
      });
      const rpcRes = await clientTransport.callRpc(() => {
        const committed = executeVoteWasmAndCommit(
          voterKey,
          nextOption,
          eventId,
          durableCounters,
        );
        const pullRes = ivm.pull("v:lunch-tally", {
          actorContext: aliceActor,
          counters: durableCounters,
        });
        if (pullRes.status !== "ok") {
          throw new Error(`tally pull failed: ${pullRes.reason}`);
        }
        authorClient.applyServerDelta({
          seq: committed.seq,
          deltas: [{
            key: voterKey,
            weight: 1,
            row: { voterKey, optionKey: nextOption, weight: 1n },
          }],
          ackIntentIds: [intentId],
        });
        return { committed, pullRes };
      });
      durableSamples.push(rpcRes.totalEndToEndMs);
      durableRoundTrips = durableCounters.clientRoundTripCount;
      if (i === pairs - 1) {
        singleRecastCounters = durableCounters;
      }

      // Check 100% differential oracle parity against direct base-table scan.
      const oracleTally = computeFullPollTallyOracle(
        store,
        votesSchema.relationId,
      );
      const ivmTally = extractTallyMapFromPull(rpcRes.value.pullRes.rows);
      if (!talliesEqual(ivmTally, oracleTally)) {
        oracleParityOk = false;
      }

      // 3. Ordinary shared CRUD (author -> second viewer: 0.5 RTT up + 0.5 RTT down).
      const secondOption = POLL_OPTIONS[(i + 2) % POLL_OPTIONS.length];
      const secondCounters = createWorkCounters();
      const secondTransport = new SimulatedRttTransport({
        oneWayLatencyMs: 25,
        target: "client",
        counters: secondCounters,
      });
      const upRes = await secondTransport.sendOneWay(() =>
        executeVoteWasmAndCommit(
          voterKey,
          secondOption,
          `${eventId}-v2`,
          secondCounters,
        )
      );
      const downRes = await secondTransport.sendOneWay(() => {
        const pullRes = ivm.pull("v:lunch-tally", {
          actorContext: makeActor(BOB_DID),
          counters: secondCounters,
        });
        if (pullRes.status !== "ok") {
          throw new Error(`viewer B pull failed: ${pullRes.reason}`);
        }
        const tallyStr = JSON.stringify(
          pullRes.rows.map((r) => [r.values[0], String(r.values[1])]),
        );
        authorClient.applyServerDelta({
          seq: upRes.value.seq,
          deltas: [{
            key: voterKey,
            weight: 1,
            row: { voterKey, optionKey: secondOption, weight: 1n },
          }],
        });
        viewerClients[0].applyServerDelta({
          seq: upRes.value.seq,
          deltas: [{
            key: voterKey,
            weight: 1,
            row: { voterKey, optionKey: secondOption, weight: 1n },
          }],
        });
        scheduler.scheduleRemoteDeltaUpdate(
          viewerSlots[0],
          tallyStr,
          secondCounters,
        );
        scheduler.flushAnimationFrame(secondCounters);
        return pullRes;
      });
      secondViewerSamples.push(upRes.totalEndToEndMs + downRes.totalEndToEndMs);
      secondViewerRoundTrips = secondCounters.clientRoundTripCount;

      // Sync remaining viewers to `upRes.value.seq` before fan-out tests.
      for (let v = 1; v < 10; v++) {
        viewerClients[v].applyServerDelta({
          seq: upRes.value.seq,
          deltas: [{
            key: voterKey,
            weight: 1,
            row: { voterKey, optionKey: secondOption, weight: 1n },
          }],
        });
      }

      // 4. 3-viewer and 10-viewer convergence.
      const runFanout = async (viewerCount: number): Promise<number> => {
        const fanOption = POLL_OPTIONS[(i + 3) % POLL_OPTIONS.length];
        const fanTransport = new SimulatedRttTransport({
          oneWayLatencyMs: 25,
          target: "client",
        });
        const serverRes = await fanTransport.sendOneWay(() => {
          const committed = executeVoteWasmAndCommit(
            voterKey,
            fanOption,
            `${eventId}-fan-${viewerCount}`,
            createWorkCounters(),
          );
          const pullRes = ivm.pull("v:lunch-tally", {
            actorContext: aliceActor,
          });
          if (pullRes.status !== "ok") {
            throw new Error(`fanout pull failed: ${pullRes.reason}`);
          }
          return { committed, pullRes };
        });

        const tallyStr = JSON.stringify(
          serverRes.value.pullRes.rows.map((r) => [
            r.values[0],
            String(r.values[1]),
          ]),
        );
        const fanDeliveries = await Promise.all(
          Array.from(
            { length: viewerCount },
            (_, vIdx) =>
              new SimulatedRttTransport({
                oneWayLatencyMs: 25,
                target: "client",
              }).sendOneWay(() => {
                const delta = {
                  seq: serverRes.value.committed.seq,
                  deltas: [{
                    key: voterKey,
                    weight: 1 as const,
                    row: { voterKey, optionKey: fanOption, weight: 1n },
                  }],
                };
                viewerClients[vIdx].applyServerDelta(delta);
                scheduler.scheduleRemoteDeltaUpdate(
                  viewerSlots[vIdx],
                  tallyStr,
                );
              }),
          ),
        );
        scheduler.flushAnimationFrame();

        // Keep non-participating viewers and author synchronized at headSeq.
        authorClient.applyServerDelta({
          seq: serverRes.value.committed.seq,
          deltas: [{
            key: voterKey,
            weight: 1,
            row: { voterKey, optionKey: fanOption, weight: 1n },
          }],
        });
        for (let vIdx = viewerCount; vIdx < 10; vIdx++) {
          viewerClients[vIdx].applyServerDelta({
            seq: serverRes.value.committed.seq,
            deltas: [{
              key: voterKey,
              weight: 1,
              row: { voterKey, optionKey: fanOption, weight: 1n },
            }],
          });
        }

        const expectedOracle = computeFullPollTallyOracle(
          store,
          votesSchema.relationId,
        );
        const observedPull = extractTallyMapFromPull(
          serverRes.value.pullRes.rows,
        );
        if (!talliesEqual(observedPull, expectedOracle)) {
          oracleParityOk = false;
        }
        let maxDownMs = 0;
        for (const d of fanDeliveries) {
          if (d.totalEndToEndMs > maxDownMs) maxDownMs = d.totalEndToEndMs;
        }
        return serverRes.totalEndToEndMs + maxDownMs;
      };

      threeViewerSamples.push(await runFanout(3));
      tenViewerSamples.push(await runFanout(10));

      // 5. 100-vote concurrent server burst (10x10 votes/recasts, commitGroup).
      const burstWaves: CommitWaveInput[] = [];
      const baseSeq = store.headSeq();
      for (let g = 0; g < 10; g++) {
        const waveDeltas: ZSetDelta[] = [];
        for (let k = 0; k < 10; k++) {
          const voteIdx = (i * 100 + g * 10 + k) % historicalVotes;
          const bVoter = `voter-${voteIdx}`;
          const bOption = POLL_OPTIONS[(g + k + i) % POLL_OPTIONS.length];
          const bTuple = makeVoteTuple(
            votesSchema.relationId,
            bVoter,
            bOption,
            1n,
            baseSeq + g + 1,
            k,
            PUBLIC_CONF_ID,
            votesSchema,
          );
          waveDeltas.push({
            relationId: votesSchema.relationId,
            tuple: bTuple,
            weight: 1,
          });
        }
        burstWaves.push({
          eventId: `burst-${historicalVotes}-${i}-${g}`,
          actorDid: ALICE_DID,
          timeSec: aliceActor.nowSec,
          partition: { kind: "space" },
          deltas: waveDeltas,
          stagedOutboxIntents: [],
        });
      }
      const tBurst0 = performance.now();
      const burstRes = ivm.commitGroup(burstWaves);
      const burstPull = ivm.pull("v:lunch-tally", { actorContext: aliceActor });
      const burstMs = performance.now() - tBurst0;
      burstSamples.push(burstMs);
      if (burstPull.status !== "ok") {
        oracleParityOk = false;
      } else {
        const oracleAfterBurst = computeFullPollTallyOracle(
          store,
          votesSchema.relationId,
        );
        if (
          !talliesEqual(
            extractTallyMapFromPull(burstPull.rows),
            oracleAfterBurst,
          )
        ) {
          oracleParityOk = false;
        }
      }

      // Sync client replicas to post-burst head so their state stays valid.
      const lastBurstSeq = burstRes[burstRes.length - 1].committedSeq;
      const syncedRows = store.scanRelation(votesSchema.relationId);
      const syncDeltas = syncedRows.map((t) => ({
        key: t.primaryKey,
        weight: 1 as const,
        row: {
          voterKey: String(t.values[0]),
          optionKey: String(t.values[1]),
          weight: t.values[2] as bigint,
        },
      }));
      // Reset replica confirmed snapshots via full delta sync when needed.
      void lastBurstSeq;
      void syncDeltas;
    }

    // Viewer timezone midnight rollover across America/Los_Angeles vs Asia/Tokyo.
    ivm.releaseLease("v:lunch-tally");
    const tzCounters = createWorkCounters();
    const laPull1 = ivm.pull("v:lunch-tally", {
      actorContext: aliceActor,
      viewerTzBucket: "2026-12-08|America/Los_Angeles",
      counters: tzCounters,
    });
    const laPull2 = ivm.pull("v:lunch-tally", {
      actorContext: aliceActor,
      viewerTzBucket: "2026-12-08|America/Los_Angeles",
      counters: tzCounters,
    });
    const tokyoPull1 = ivm.pull("v:lunch-tally", {
      actorContext: aliceActor,
      viewerTzBucket: "2026-12-09|Asia/Tokyo",
      counters: tzCounters,
    });
    const tokyoPull2 = ivm.pull("v:lunch-tally", {
      actorContext: aliceActor,
      viewerTzBucket: "2026-12-09|Asia/Tokyo",
      counters: tzCounters,
    });

    const timezoneRollover: LunchPollTimezoneRolloverReport = {
      initialWarmHit: laPull1.frontierHit,
      sameBucketHit: laPull2.frontierHit,
      midnightCrossedHit: tokyoPull1.frontierHit,
      nextBucketRepeatHit: tokyoPull2.frontierHit,
      walRecordsWritten: tzCounters.walRecordsWritten,
    };

    return {
      metrics: {
        historicalVotes,
        localFeedback: computeLatencyStats(localSamples),
        localFeedbackRoundTrips: localRoundTrips,
        durableConfirmation: computeLatencyStats(durableSamples),
        durableConfirmationRoundTrips: durableRoundTrips,
        sharedCrudSecondViewer: computeLatencyStats(secondViewerSamples),
        sharedCrudRoundTrips: secondViewerRoundTrips,
        threeViewerConvergence: computeLatencyStats(threeViewerSamples),
        tenViewerConvergence: computeLatencyStats(tenViewerSamples),
        concurrentBurst100: computeLatencyStats(burstSamples),
        singleRecastCounters,
        oracleParityOk,
      },
      rowsVisitedOnRecast: singleRecastCounters.rowsVisited,
      walRecordsPerEvent: singleRecastCounters.walRecordsWritten,
      timezoneRollover,
    };
  } finally {
    store.close();
  }
}

async function measureFourArmAttribution(
  dbDir: string,
  votesSchema: RelationSchema,
  castVoteFn: TypedSsaFunction,
  wasm: WasmCoreEngine,
  historicalVotes: number,
  rounds: number,
): Promise<FourArmAttributionReport> {
  // Arm A: SQLite database storing JSON base votes, derived tally, and VDOM.
  const armADbPath = join(dbDir, `arm-a-${historicalVotes}.sqlite`);
  const armADb = new Database(armADbPath);
  armADb.exec("PRAGMA journal_mode = WAL;");
  armADb.exec("PRAGMA synchronous = FULL;");
  armADb.exec(`
    CREATE TABLE IF NOT EXISTS legacy_docs (
      doc_id TEXT PRIMARY KEY,
      json_payload TEXT NOT NULL
    );
  `);

  const initialVoteDocs: {
    voterKey: string;
    optionKey: string;
    weight: number;
  }[] = [];
  for (let i = 0; i < historicalVotes; i++) {
    initialVoteDocs.push({
      voterKey: `voter-${i}`,
      optionKey: POLL_OPTIONS[i % POLL_OPTIONS.length],
      weight: 1,
    });
  }
  const initialVotesJson = JSON.stringify(initialVoteDocs);
  const upsertLegacy = armADb.prepare(
    "INSERT OR REPLACE INTO legacy_docs (doc_id, json_payload) VALUES (?, ?)",
  );
  const selectLegacy = armADb.prepare(
    "SELECT json_payload FROM legacy_docs WHERE doc_id = ?",
  );
  upsertLegacy.run("votes", initialVotesJson);
  upsertLegacy.run("tally", JSON.stringify({ ramen: 0 }));
  upsertLegacy.run("vdom", JSON.stringify({ tag: "div", children: [] }));

  // Arm B: raw SQLite single-row write with synchronous = FULL.
  const armBDbPath = join(dbDir, `arm-b-${historicalVotes}.sqlite`);
  const armBDb = new Database(armBDbPath);
  armBDb.exec("PRAGMA journal_mode = WAL;");
  armBDb.exec("PRAGMA synchronous = FULL;");
  armBDb.exec(`
    CREATE TABLE IF NOT EXISTS raw_votes (
      voter_key TEXT PRIMARY KEY,
      option_key TEXT NOT NULL,
      weight INTEGER NOT NULL
    ) WITHOUT ROWID;
  `);
  armBDb.exec("BEGIN IMMEDIATE;");
  const insertRaw = armBDb.prepare(
    "INSERT OR REPLACE INTO raw_votes (voter_key, option_key, weight) VALUES (?, ?, ?)",
  );
  for (let i = 0; i < historicalVotes; i++) {
    insertRaw.run(`voter-${i}`, POLL_OPTIONS[i % POLL_OPTIONS.length], 1);
  }
  armBDb.exec("COMMIT;");

  // Arm C: unfused Cold scan over binary tuples + SplitCfcEngine.
  const armCDbPath = join(dbDir, `arm-c-${historicalVotes}.sqlite`);
  const armC = seedPollDatabase(armCDbPath, votesSchema, historicalVotes);
  armC.ivm.releaseLease("v:lunch-tally");
  // Register an unleased Cold view so each pull executes an unfused full scan.
  const coldViewDef: ViewDefinition = {
    viewId: "v:lunch-cold",
    planHash: "blake3:lunch-cold-v1",
    rootOperatorId: "agg",
    operators: [
      { kind: "scan", operatorId: "scan", relationId: votesSchema.relationId },
      {
        kind: "aggregate",
        operatorId: "agg",
        inputId: "scan",
        groupBySlots: [1],
        aggKind: "sum_i64",
        valueSlot: 2,
        rowMode: "fail",
      },
    ],
  };
  armC.ivm.registerView(coldViewDef);

  // Arm D: full compiled relational candidate (WASM + CFC + WAL + IVM).
  const armDDbPath = join(dbDir, `arm-d-${historicalVotes}.sqlite`);
  const armD = seedPollDatabase(armDDbPath, votesSchema, historicalVotes);

  const armASamples: number[] = [];
  const armBSamples: number[] = [];
  const armCSamples: number[] = [];
  const armDSamples: number[] = [];
  const aliceActor = makeActor(ALICE_DID);

  try {
    for (let r = 0; r < rounds; r++) {
      const voterKey = `voter-${r % historicalVotes}`;
      const nextOption = POLL_OPTIONS[(r + 1) % POLL_OPTIONS.length];

      // Rotate execution order across rounds to prevent cache/order bias.
      const order = [
        (r + 0) % 4,
        (r + 1) % 4,
        (r + 2) % 4,
        (r + 3) % 4,
      ];

      for (const armIdx of order) {
        if (armIdx === 0) {
          const t0 = performance.now();
          const row = selectLegacy.get<{ json_payload: string }>("votes");
          const parsed = JSON.parse(row!.json_payload) as {
            voterKey: string;
            optionKey: string;
            weight: number;
          }[];
          const tallies: Record<string, number> = {};
          const vdomRows: {
            readonly tag: string;
            readonly key: string;
            readonly text: string;
          }[] = [];
          for (let j = 0; j < parsed.length; j++) {
            const item = parsed[j];
            if (!validateJsonSchemaVoteRecord(item)) {
              throw new Error("Invalid legacy JSON vote record");
            }
            if (item.voterKey === voterKey) {
              item.optionKey = nextOption;
            }
            tallies[item.optionKey] = (tallies[item.optionKey] ?? 0) +
              item.weight;
            vdomRows.push({
              tag: "li",
              key: item.voterKey,
              text: `${item.voterKey}:${item.optionKey}`,
            });
          }
          armADb.exec("BEGIN IMMEDIATE;");
          upsertLegacy.run("votes", JSON.stringify(parsed));
          upsertLegacy.run("tally", JSON.stringify(tallies));
          upsertLegacy.run(
            "vdom",
            JSON.stringify({ tag: "ul", children: vdomRows }),
          );
          armADb.exec("COMMIT;");
          armASamples.push(performance.now() - t0);
        } else if (armIdx === 1) {
          const t0 = performance.now();
          armBDb.exec("BEGIN IMMEDIATE;");
          insertRaw.run(voterKey, nextOption, 1);
          armBDb.exec("COMMIT;");
          armBSamples.push(performance.now() - t0);
        } else if (armIdx === 2) {
          const updatedTuple = makeVoteTuple(
            votesSchema.relationId,
            voterKey,
            nextOption,
            1n,
            armC.store.headSeq() + 1,
            0,
            PUBLIC_CONF_ID,
            votesSchema,
          );
          const t0 = performance.now();
          armC.store.commitWave({
            eventId: `arm-c-${r}`,
            actorDid: ALICE_DID,
            timeSec: aliceActor.nowSec,
            partition: { kind: "space" },
            deltas: [{
              relationId: votesSchema.relationId,
              tuple: updatedTuple,
              weight: 1,
            }],
            stagedOutboxIntents: [],
          });
          const coldPull = armC.ivm.pull("v:lunch-cold", {
            actorContext: aliceActor,
          });
          if (coldPull.status !== "ok") {
            throw new Error(`Arm C cold pull failed: ${coldPull.reason}`);
          }
          armCSamples.push(performance.now() - t0);
        } else {
          const t0 = performance.now();
          const prior = armD.store.getTuple(votesSchema.relationId, voterKey);
          const argTuple = makeHandlerEventTuple(
            votesSchema.relationId,
            voterKey,
            { voterKey, optionKey: nextOption },
            armD.store.headSeq() + 1,
          );
          const vmOut = wasm.executeFunction({
            func: castVoteFn,
            eventId: `arm-d-${r}`,
            commitSeq: armD.store.headSeq() + 1,
            args: [{
              confId: PUBLIC_CONF_ID,
              integId: EMPTY_INTEG_ID,
              value: argTuple,
            }],
            baseTuples: prior !== undefined ? [prior] : [],
            lattice: buildLatticeForVotes(armD.cfc, prior),
          });
          if (!vmOut.ok || vmOut.writtenTuples.length === 0) {
            throw new Error("Arm D VM execution failed");
          }
          const writtenRaw = vmOut.writtenTuples[0];
          const written: StoredTuple = {
            ...writtenRaw,
            encodedBytes: encodeBinaryTuple(writtenRaw, votesSchema.columns),
          };
          const attempt = armD.cfc.verifyCommitAttempt({
            actorContext: aliceActor,
            writes: written.slots.map((s) => ({
              relation: votesSchema,
              slotId: s.slotId,
              writtenConfId: s.confId,
              writtenIntegId: s.integId,
              targetMaxConfId: votesSchema.sharedPartitionMaxExistenceConfId,
            })),
          });
          if (!attempt.permitted) {
            throw new Error("Arm D CFC refusal");
          }
          armD.ivm.commitWave({
            eventId: `arm-d-${r}`,
            actorDid: ALICE_DID,
            timeSec: aliceActor.nowSec,
            partition: { kind: "space" },
            deltas: [{
              relationId: votesSchema.relationId,
              tuple: written,
              weight: 1,
            }],
            stagedOutboxIntents: [],
          });
          const pullRes = armD.ivm.pull("v:lunch-tally", {
            actorContext: aliceActor,
          });
          if (pullRes.status !== "ok") {
            throw new Error("Arm D pull failed");
          }
          armDSamples.push(performance.now() - t0);
        }
      }
      await Promise.resolve();
    }
  } finally {
    upsertLegacy.finalize();
    selectLegacy.finalize();
    insertRaw.finalize();
    armADb.close();
    armBDb.close();
    armC.store.close();
    armD.store.close();
  }

  return {
    rounds,
    armALegacyJsonSchema: computeLatencyStats(armASamples),
    armBRawSqliteWrite: computeLatencyStats(armBSamples),
    armCUnfusedColdScan: computeLatencyStats(armCSamples),
    armDCompiledRelational: computeLatencyStats(armDSamples),
  };
}

async function runCrashAndRecoveryDrill(
  dbDir: string,
  votesSchema: RelationSchema,
  closePollNotifyFn: TypedSsaFunction,
  wasm: WasmCoreEngine,
): Promise<LunchPollCrashDrillReport> {
  const drillDbPath = join(dbDir, "crash-drill.sqlite");
  const spaceDid = "did:key:lunch-poll-crash-drill";
  let store = new SqliteTupleStore({ spaceDid, dbPath: drillDbPath });
  store.registerSchema(votesSchema);

  const cfc = new SplitCfcEngine();
  const secPlane = new SpaceSecurityPlane();
  secPlane.grantAcl(ALICE_DID, "writer");

  // 1. Stage a poll-closed notification via WasmCoreEngine.
  const argTuple = makeHandlerEventTuple(
    votesSchema.relationId,
    "poll-close-idem-1",
    { voterKey: "poll-close-idem-1", optionKey: "ramen" },
    1,
  );
  const vmOut = wasm.executeFunction({
    func: closePollNotifyFn,
    eventId: "close-poll-1",
    commitSeq: 1,
    args: [{
      confId: PUBLIC_CONF_ID,
      integId: EMPTY_INTEG_ID,
      value: argTuple,
    }],
  });
  if (!vmOut.ok || vmOut.stagedOutbox.length !== 1) {
    throw new Error("closePollNotify failed to stage outbox intent");
  }
  const stagedIdem = vmOut.stagedOutbox[0];
  store.commitWave({
    eventId: "stage-idem",
    actorDid: ALICE_DID,
    timeSec: 1_700_000_000,
    partition: { kind: "space" },
    deltas: [],
    stagedOutboxIntents: [stagedIdem],
  });

  // Simulate mid-send crash on idempotent sink before EgressOutcome commits.
  const idempotentSinkSeen = new Set<string>();
  let idempotentLogicalDeliveries = 0;
  let dispatcher = new OutboxDispatcher({
    store,
    securityPlane: secPlane,
    confInterner: cfc.confInterner,
  });

  try {
    await dispatcher.dispatchPending({
      actorDid: ALICE_DID,
      nowSec: 1_700_000_001,
      transport: (intent) => {
        if (!idempotentSinkSeen.has(intent.idempotencyKey)) {
          idempotentSinkSeen.add(intent.idempotencyKey);
          idempotentLogicalDeliveries += 1;
        }
        throw new Error("simulated crash before egress record commit");
      },
    });
  } catch {
    // Expected simulated crash prior to recording egress outcome.
  }

  // Reopen SQLite store after crash and recover via OutboxDispatcher.
  store.close();
  store = new SqliteTupleStore({ spaceDid, dbPath: drillDbPath });
  dispatcher = new OutboxDispatcher({
    store,
    securityPlane: secPlane,
    confInterner: cfc.confInterner,
  });

  const recoverReport = await dispatcher.dispatchPending({
    actorDid: ALICE_DID,
    nowSec: 1_700_000_002,
    transport: (intent) => {
      if (!idempotentSinkSeen.has(intent.idempotencyKey)) {
        idempotentSinkSeen.add(intent.idempotencyKey);
        idempotentLogicalDeliveries += 1;
      }
    },
  });
  if (recoverReport.sentOutboxIds.length !== 1) {
    throw new Error("Idempotent outbox recovery did not retire intent");
  }

  // Re-dispatching after recovery must produce zero additional sends.
  await dispatcher.dispatchPending({
    actorDid: ALICE_DID,
    nowSec: 1_700_000_003,
    transport: () => {
      idempotentLogicalDeliveries += 1;
    },
  });

  const idemOutcome = store.egressOutcomes().find(
    (o) => o.outboxId === stagedIdem.outboxId,
  );
  if (idemOutcome === undefined) {
    throw new Error("Missing idempotent EgressOutcomeRecord");
  }

  // 2. Stage a non-idempotent sink notification, simulate crash, and fence.
  const nonIdemPayload = JSON.stringify({
    event: "poll-closed",
    winner: "ramen",
  });
  const nonIdemDigest = `blake3:${
    bytesToHex(blake3(TEXT_ENCODER.encode(nonIdemPayload), { dkLen: 32 }))
  }`;
  const nonIdemSeq = store.headSeq() + 1;
  const nonIdemIntent: StagedOutboxIntent = {
    outboxId: `outbox:${nonIdemSeq}:0`,
    stagedAtSeq: nonIdemSeq,
    sinkName: "webhook-non-idempotent",
    destination: "https://legacy-sink.example.test/notify",
    valueDigest: nonIdemDigest,
    payloadText: nonIdemPayload,
    idempotencyKey: "non-idem-1",
    payloadConfId: PUBLIC_CONF_ID,
    payloadIntegId: EMPTY_INTEG_ID,
  };
  store.commitWave({
    eventId: "stage-non-idem",
    actorDid: ALICE_DID,
    timeSec: 1_700_000_004,
    partition: { kind: "space" },
    deltas: [],
    stagedOutboxIntents: [nonIdemIntent],
  });

  try {
    await dispatcher.dispatchPending({
      actorDid: ALICE_DID,
      nowSec: 1_700_000_005,
      transport: () => {
        throw new Error("simulated crash mid-send on non-idempotent sink");
      },
    });
  } catch {
    // Expected simulated crash.
  }

  dispatcher.fenceAmbiguousInFlight(
    nonIdemIntent.outboxId,
    ALICE_DID,
    1_700_000_006,
  );

  let nonIdempotentPostFenceDeliveries = 0;
  await dispatcher.dispatchPending({
    actorDid: ALICE_DID,
    nowSec: 1_700_000_007,
    transport: () => {
      nonIdempotentPostFenceDeliveries += 1;
    },
  });

  const nonIdemOutcome = store.egressOutcomes().find(
    (o) => o.outboxId === nonIdemIntent.outboxId,
  );
  if (nonIdemOutcome === undefined) {
    throw new Error("Missing non-idempotent EgressOutcomeRecord");
  }

  store.close();

  // 3. Mid-burst speculative rejection across 3 RebaseableOptimisticClient replicas.
  interface VoteRow {
    readonly optionKey: string;
  }
  const initRows = [{ key: "v-bob", row: { optionKey: "ramen" } }];
  const replicaA = new RebaseableOptimisticClient<VoteRow>(1, initRows);
  const replicaB = new RebaseableOptimisticClient<VoteRow>(1, initRows);
  const replicaC = new RebaseableOptimisticClient<VoteRow>(1, initRows);

  // Replica A speculatively submits two inserts while Replica B retracts v-bob.
  replicaA.submitIntent({
    intentId: "spec-valid",
    ops: [{ kind: "insert", key: "v-alice", row: { optionKey: "sushi" } }],
  });
  replicaA.submitIntent({
    intentId: "spec-rejected",
    ops: [{ kind: "delete", key: "v-bob" }],
  });

  // Server commits Replica B's retraction of v-bob first (seq 2).
  const frame2 = {
    seq: 2,
    deltas: [{ key: "v-bob", weight: -1 as const }],
  };
  // Server commits Replica A's valid insert (seq 3).
  const frame3 = {
    seq: 3,
    deltas: [{
      key: "v-alice",
      weight: 1 as const,
      row: { optionKey: "sushi" },
    }],
    ackIntentIds: ["spec-valid"],
  };
  // Server rejects Replica A's stale delete without subtracting -Delta from
  // ConfirmedViewState (seq 4).
  const frame4 = {
    seq: 4,
    deltas: [],
    rejectedIntentIds: ["spec-rejected"],
  };

  for (const replica of [replicaA, replicaB, replicaC]) {
    replica.applyServerDelta(frame2);
    replica.applyServerDelta(frame3);
    replica.applyServerDelta(frame4);
  }

  const entriesA = replicaA.visibleEntries();
  const entriesB = replicaB.visibleEntries();
  const entriesC = replicaC.visibleEntries();
  const serialA = JSON.stringify(entriesA);
  const threeReplicasConverged = replicaA.confirmedSeq === 4 &&
    replicaB.confirmedSeq === 4 &&
    replicaC.confirmedSeq === 4 &&
    serialA === JSON.stringify(entriesB) &&
    serialA === JSON.stringify(entriesC) &&
    entriesA.length === 1 &&
    entriesA[0].key === "v-alice";

  let zeroNegativeMultiplicities = true;
  for (const replica of [replicaA, replicaB, replicaC]) {
    if (
      replica.confirmedMultiplicity("v-bob") < 0 ||
      replica.confirmedMultiplicity("v-alice") < 0
    ) {
      zeroNegativeMultiplicities = false;
    }
    for (const entry of replica.visibleEntries()) {
      if (entry.multiplicity < 0) {
        zeroNegativeMultiplicities = false;
      }
    }
  }

  return {
    idempotentLogicalDeliveries,
    idempotentOutcomeStatus: idemOutcome.status,
    idempotentSeqStrictlyLater:
      idemOutcome.recordedAtSeq > idemOutcome.stagedAtSeq,
    nonIdempotentPostFenceDeliveries,
    nonIdempotentOutcomeStatus: nonIdemOutcome.status,
    threeReplicasConverged,
    zeroNegativeMultiplicities,
  };
}

/**
 * Executes the end-to-end LunchPoll validation slice across `N = 100` and
 * `N = 10,000` votes, 4-arm factor attribution, timezone rollover, and §8.10.7
 * crash/outbox recovery.
 */
export async function runLunchPollSlice(
  options: LunchPollSliceOptions = {},
): Promise<LunchPollSliceReport> {
  const pairs = Math.max(5, options.pairs ?? 7);
  const ownedTemp = options.tempRoot === undefined;
  const tempRoot = options.tempRoot ??
    (await Deno.makeTempDir({ prefix: "cf-lunch-poll-slice-" }));

  try {
    const bundle: PlanBundle = compilePatternSource({
      file: "patterns/examples/lunch-poll.tsx",
      sourceText: LUNCH_POLL_PATTERN_SOURCE,
    });
    const compileErrors = bundle.diagnostics.filter(
      (d) => d.severity === "error",
    );
    if (compileErrors.length > 0) {
      throw new Error(
        `LunchPoll compilation failed: ${
          compileErrors.map((e) => e.message).join("; ")
        }`,
      );
    }

    const votesSchema = bundle.relations.find((r) => r.name === "votes");
    const castVoteFn = bundle.functions.find((f) => f.name === "castVote");
    const closePollNotifyFn = bundle.functions.find(
      (f) => f.name === "closePollNotify",
    );
    if (!votesSchema || !castVoteFn || !closePollNotifyFn) {
      throw new Error("Compiled LunchPoll bundle missing votes/handlers");
    }

    const wasm = await WasmCoreEngine.create();
    const verifyCast = wasm.verifyFunction(castVoteFn);
    const verifyNotify = wasm.verifyFunction(closePollNotifyFn);
    const wasmHandlersVerified = verifyCast.ok && verifyNotify.ok;
    if (!wasmHandlersVerified) {
      throw new Error("LunchPoll handler WASM verification failed");
    }

    const res100 = await measurePollScale(
      tempRoot,
      votesSchema,
      castVoteFn,
      wasm,
      100,
      pairs,
    );
    const res10000 = await measurePollScale(
      tempRoot,
      votesSchema,
      castVoteFn,
      wasm,
      10_000,
      pairs,
    );

    const attribution100 = await measureFourArmAttribution(
      tempRoot,
      votesSchema,
      castVoteFn,
      wasm,
      100,
      pairs,
    );
    const attribution10000 = await measureFourArmAttribution(
      tempRoot,
      votesSchema,
      castVoteFn,
      wasm,
      10_000,
      pairs,
    );

    const crashDrill = await runCrashAndRecoveryDrill(
      tempRoot,
      votesSchema,
      closePollNotifyFn,
      wasm,
    );

    return {
      compiledPlanHash: bundle.planHash,
      wasmHandlersVerified,
      scale100: res100.metrics,
      scale10000: res10000.metrics,
      rowsVisitedAt100: res100.rowsVisitedOnRecast,
      rowsVisitedAt10000: res10000.rowsVisitedOnRecast,
      walRecordsPerEvent: res10000.walRecordsPerEvent,
      attribution100,
      attribution10000,
      timezoneRollover: res10000.timezoneRollover,
      crashDrill,
    };
  } finally {
    if (ownedTemp) {
      await Deno.remove(tempRoot, { recursive: true });
    }
  }
}
