/**
 * Empirical V8 heap, WebAssembly linear memory, SQLite disk footprint, and
 * space lifecycle (`HOT` / `PARKED` / `COLD`) profiler (`runHeapProfileSlice`).
 *
 * When Deno runs with `--v8-flags=--expose-gc`, `runHeapProfileSlice()` forces
 * two synchronous V8 mark-sweep-compact collections around every phase so
 * `heapUsed` deltas reflect live retained object graphs rather than uncollected
 * nursery allocations.
 */

import { join } from "@std/path";

import { cfcAtom } from "@commonfabric/api/cfc";

import {
  type ActorContext,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../src/cfc/mod.ts";
import { CoHostedActorPool, SpaceActor } from "../src/federation/mod.ts";
import { DemandIvmEngine, type ViewDefinition } from "../src/ivm/mod.ts";
import { SqliteTupleStore } from "../src/store/mod.ts";
import {
  type CommitWaveInput,
  type ConfClassId,
  createWorkCounters,
  type RelationSchema,
  type SeqNo,
  type StoredTuple,
  type TypedSsaFunction,
} from "../src/types.ts";
import { RebaseableOptimisticClient } from "../src/ui/mod.ts";
import { encodeBinaryTuple, WasmCoreEngine } from "../src/vm/mod.ts";

const ALICE_DID = "did:key:z6MkAliceHeapProfile";
const BOB_DID = "did:key:z6MkBobHeapProfile";
const SPACE_TOPICS = "did:key:topics-heap-space";
const SPACE_POLL = "did:key:poll-heap-space";
const PLAN_HASH = "blake3:heap-profile-v1";
const POLL_OPTIONS = ["ramen", "tacos", "sushi", "salad"] as const;

/** Point-in-time process memory snapshot from `Deno.memoryUsage()`. */
export interface ProcessMemorySnapshot {
  /** Resident set size in bytes (`rss`). */
  readonly rssBytes: number;

  /** Total V8 heap capacity allocated by the isolate in bytes (`heapTotal`). */
  readonly heapTotalBytes: number;

  /** Live V8 heap bytes currently in use (`heapUsed`). */
  readonly heapUsedBytes: number;

  /** C++ / ArrayBuffer / WebAssembly external memory tracked by V8 (`external`). */
  readonly externalBytes: number;
}

/** Memory metrics for the shared safe-Rust `.wasm` bytecode engine. */
export interface WasmEngineHeapMetrics {
  /** Shared `compiled_runtime_core.wasm` binary size in bytes. */
  readonly wasmBinaryBytes: number;

  /** Initial WebAssembly linear memory arena size in bytes. */
  readonly wasmLinearMemoryInitBytes: number;

  /** WebAssembly linear memory arena size after `10,000` handler calls. */
  readonly wasmLinearMemoryAfter10kExecsBytes: number;

  /** Net WebAssembly linear memory growth across `10,000` handler calls (`0`). */
  readonly wasmLinearMemoryGrowthBytes: number;

  /** Retained V8 `heapUsed` delta of one `WasmCoreEngine` wrapper in bytes. */
  readonly v8EngineWrapperRetainedBytes: number;

  /** Retained V8 `heapUsed` delta after `10,000` verified handler executions. */
  readonly v8After10kExecsRetainedDeltaBytes: number;
}

/** Per-scale (`100`, `1,000`, `10,000`) retained heap and SQLite disk metrics. */
export interface PerSpaceScaleHeapMetrics {
  /** Durable base row count stored in `SqliteTupleStore`. */
  readonly rowCount: number;

  /** Fixed viewport window size (`K = 50`). */
  readonly viewportLimit: number;

  /**
   * Retained V8 `heapUsed` of an active `HOT` space (`SqliteTupleStore` +
   * `SplitCfcEngine` + `DemandIvmEngine` maintaining `top_k(50)`).
   */
  readonly hotServerRetainedHeapBytes: number;

  /**
   * Retained V8 `heapUsed` after waking from `COLD` via the `max(4K, 256)`
   * bounded `mat` checkpoint (`O(K)` retained server heap even at `N = 10,000`).
   */
  readonly checkpointWokenServerRetainedHeapBytes: number;

  /**
   * Retained V8 `heapUsed` of a `RebaseableOptimisticClient` holding the
   * `K = 50` confirmed viewport plus pending intent ring (`O(K)` invariant).
   */
  readonly clientReplicaRetainedHeapBytes: number;

  /** Retained V8 `heapUsed` when all views transition to `Parked` (`lease = 0`). */
  readonly parkedServerRetainedHeapBytes: number;

  /**
   * Retained V8 `heapUsed` after `SpaceActor.parkCold()` (`0` open FDs, `0`
   * in-memory `mat` tuples, only the lightweight store handle).
   */
  readonly coldServerRetainedHeapBytes: number;

  /** Total on-disk SQLite footprint (`.sqlite` + `-wal` + `-shm`) in bytes. */
  readonly sqliteDiskBytes: number;

  /** Bytes of disposable `mat` checkpoint stored inside SQLite (`<= 256` rows). */
  readonly matCheckpointBytes: number;
}

/** Heap & wire measurements for zero-retention `Cold` pulls and CLI surveys. */
export interface PullRegimesHeapMetrics {
  /** Row count scanned over SQLite FFI during the one-shot `Cold` pull. */
  readonly coldPullRowCount: number;

  /** WAL records written by a `Cold` one-shot pull (`0`). */
  readonly coldPullWalRecordsWritten: number;

  /**
   * Retained V8 `heapUsed` delta on the server after executing a `1,000`-row
   * `Cold` one-shot pull and discarding the response (`~0 B` post-GC).
   */
  readonly coldPullRetainedDeltaBytes: number;

  /** Wire payload size in bytes for the `217`-topic summary survey. */
  readonly topics217WireBytes: number;

  /** Retained V8 `heapUsed` of the `217`-topic summary result array in bytes. */
  readonly topics217PayloadHeapBytes: number;
}

/** Split interned CFC table footprint across `10,000` labeled rows. */
export interface CfcInterningHeapMetrics {
  /** Number of labeled rows represented (`10,000`). */
  readonly representedRowCount: number;

  /** Distinct interned confidentiality CNF classes (`16`). */
  readonly distinctConfClasses: number;

  /** Distinct interned sorted-slice integrity provenance chains (`32`). */
  readonly distinctIntegRecords: number;

  /**
   * Total retained V8 `heapUsed` of `SplitCfcEngine` (`ConfClassInterner` +
   * `IntegRecordTable` + `TrustGate` memoization cache) after a wide `800`-read
   * / `200`-write boundary verification pass.
   */
  readonly splitCfcEngineRetainedHeapBytes: number;

  /** Effective amortized CFC table overhead per represented row in bytes. */
  readonly amortizedBytesPerRow: number;
}

/** Peak and post-GC retained memory during a `100`-vote `LunchPoll` burst. */
export interface LunchPollBurstHeapMetrics {
  /** Historical vote rows seeded in `SqliteTupleStore` (`10,000`). */
  readonly historicalVotes: number;

  /** Concurrent vote burst size (`100`). */
  readonly burstVoteCount: number;

  /** V8 `heapUsed` immediately prior to the `100`-vote burst (post-GC). */
  readonly preBurstHeapUsedBytes: number;

  /** Peak V8 `heapUsed` observed immediately upon completing the `100`-vote burst. */
  readonly peakBurstHeapUsedBytes: number;

  /** Transient nursery allocation delta during the `100`-vote burst. */
  readonly transientBurstAllocationBytes: number;

  /** V8 `heapUsed` after post-burst GC collection. */
  readonly postGcHeapUsedBytes: number;

  /** Net retained V8 `heapUsed` delta across the `100`-vote recast burst. */
  readonly netRetainedDeltaBytes: number;

  /** Process resident set size (`rss`) after the `100`-vote burst in bytes. */
  readonly postBurstRssBytes: number;
}

/** Memory scaling across `100` co-hosted spaces in `CoHostedActorPool`. */
export interface MultiSpacePoolHeapMetrics {
  /** Co-hosted space count (`100`). */
  readonly spaceCount: number;

  /** Durable summary rows seeded per space (`32`, `3,200` total). */
  readonly rowsPerSpace: number;

  /** Retained V8 `heapUsed` for `100` spaces parked `COLD` (`0` open FDs). */
  readonly allColdTotalRetainedHeapBytes: number;

  /** Amortized retained V8 `heapUsed` per `COLD` space in bytes. */
  readonly perColdSpaceRetainedHeapBytes: number;

  /** Retained V8 `heapUsed` when all `100` spaces are `WARM` after fan-out. */
  readonly allWarmTotalRetainedHeapBytes: number;

  /** Amortized retained V8 `heapUsed` per `WARM` space in bytes. */
  readonly perWarmSpaceRetainedHeapBytes: number;

  /** Retained V8 `heapUsed` after re-parking all `100` spaces back to `COLD`. */
  readonly reParkedColdTotalRetainedHeapBytes: number;

  /** Total on-disk SQLite bytes across all `100` co-hosted spaces. */
  readonly totalSqliteDiskBytes: number;
}

/** Options accepted by {@link runHeapProfileSlice}. */
export interface HeapProfileSliceOptions {
  /** Row scales profiled for single-space lifecycle (`[100, 1000, 10000]` default). */
  readonly scales?: readonly number[];

  /** Co-hosted space count profiled for multi-space fan-out (`100` default). */
  readonly multiSpaceCount?: number;

  /** Handler iterations run to check `.wasm` arena growth (`10000` default). */
  readonly wasmExecIterations?: number;

  /** Historical votes seeded for the `LunchPoll` burst (`10000` default). */
  readonly burstHistoricalVotes?: number;

  /** Optional temporary directory root; creates and cleans its own if omitted. */
  readonly tempRoot?: string;
}

/** Complete empirical heap and memory report returned by {@link runHeapProfileSlice}. */
export interface HeapProfileSliceReport {
  /** Whether `--v8-flags=--expose-gc` was active during measurement. */
  readonly gcExposed: boolean;

  /** Baseline process memory snapshot at start of run (post-GC). */
  readonly baselineMemory: ProcessMemorySnapshot;

  /** Safe-Rust `.wasm` binary, linear memory arena, and 10k-call leak check. */
  readonly wasmEngine: WasmEngineHeapMetrics;

  /** Single-space retained heap and SQLite disk scaling across `N`. */
  readonly perSpaceScales: readonly PerSpaceScaleHeapMetrics[];

  /** Zero-retention `Cold` one-shot pull and `217`-topic CLI survey heap. */
  readonly pullRegimesHeap: PullRegimesHeapMetrics;

  /** Split interned CFC table footprint across `10,000` rows. */
  readonly cfcInterningHeap: CfcInterningHeapMetrics;

  /** `LunchPoll` `100`-vote concurrent server burst peak and retained heap. */
  readonly lunchPollBurstHeap: LunchPollBurstHeapMetrics;

  /** `100`-space co-hosted `CoHostedActorPool` `COLD` vs. `WARM` heap scaling. */
  readonly multiSpacePoolHeap: MultiSpacePoolHeapMetrics;

  /** Final process memory snapshot after releasing all benchmark fixtures. */
  readonly finalMemory: ProcessMemorySnapshot;
}

interface ClientTopicRow {
  readonly topicId: string;
  readonly title: string;
  readonly createdSeq: bigint;
}

const TOPICS_SCHEMA: RelationSchema = {
  relationId: 1,
  descriptorId: 1,
  name: "topics",
  tableKind: "relation",
  primaryKeyFieldUids: [1],
  columns: [
    { slotId: 0, fieldUid: 1, name: "topicId", kind: "utf8", nullable: false },
    { slotId: 1, fieldUid: 2, name: "title", kind: "utf8", nullable: false },
    { slotId: 2, fieldUid: 3, name: "body", kind: "utf8", nullable: false },
    {
      slotId: 3,
      fieldUid: 4,
      name: "createdSeq",
      kind: "i64",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const VOTES_SCHEMA: RelationSchema = {
  relationId: 2,
  descriptorId: 1,
  name: "votes",
  tableKind: "relation",
  primaryKeyFieldUids: [1],
  columns: [
    { slotId: 0, fieldUid: 1, name: "voterDid", kind: "utf8", nullable: false },
    { slotId: 1, fieldUid: 2, name: "choice", kind: "utf8", nullable: false },
    { slotId: 2, fieldUid: 3, name: "weight", kind: "i64", nullable: false },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const TOP_K_VIEW_DEF: ViewDefinition = {
  viewId: "topics_top_50",
  planHash: PLAN_HASH,
  rootOperatorId: "top50",
  operators: [
    {
      kind: "scan",
      operatorId: "scan_topics",
      relationId: 1,
    },
    {
      kind: "top_k",
      operatorId: "top50",
      inputId: "scan_topics",
      orderBySlot: 3,
      direction: "desc",
      limit: 50,
    },
  ],
};

const TALLY_VIEW_DEF: ViewDefinition = {
  viewId: "poll_tally",
  planHash: PLAN_HASH,
  rootOperatorId: "agg_votes",
  operators: [
    {
      kind: "scan",
      operatorId: "scan_votes",
      relationId: 2,
    },
    {
      kind: "aggregate",
      operatorId: "agg_votes",
      inputId: "scan_votes",
      groupBySlots: [1],
      aggKind: "sum_i64",
      valueSlot: 2,
      rowMode: "fail",
    },
  ],
};

const KERNEL_ADD_FN: TypedSsaFunction = {
  name: "add_seq_and_extract",
  role: "handler",
  paramTypes: ["utf8"],
  returnType: "utf8",
  registerCount: 3,
  maxFuel: 256,
  declaredReadRelations: [],
  declaredWriteRelations: [],
  instructions: [
    { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
    { op: "regex_extract", dst: 1, src: 0, pattern: "@top/[0-9]+" },
    { op: "ret", src: 1 },
  ],
};

/**
 * Triggers two synchronous V8 garbage collection cycles when `--expose-gc` is
 * enabled, returning `true` when `globalThis.gc` was available.
 */
function forceGarbageCollection(): boolean {
  const candidate: unknown = Reflect.get(globalThis, "gc");
  if (typeof candidate !== "function") {
    return false;
  }
  candidate();
  candidate();
  return true;
}

function captureMemorySnapshot(): ProcessMemorySnapshot {
  const usage = Deno.memoryUsage();
  return {
    rssBytes: usage.rss,
    heapTotalBytes: usage.heapTotal,
    heapUsedBytes: usage.heapUsed,
    externalBytes: usage.external,
  };
}

function clampNonNegative(delta: number): number {
  return delta > 0 ? delta : 0;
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

function makeTopicTuple(
  index: number,
  seq: SeqNo,
  confId: ConfClassId = PUBLIC_CONF_ID,
): StoredTuple {
  const topicId = `topic-${String(index).padStart(6, "0")}`;
  const title = `Architecture note #${index}: incremental demand frontier`;
  const body = `Body payload for ${topicId} referencing @top/${
    (index % 50) + 1
  } with deterministic binary slots.`;
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId: 1,
    descriptorId: 1,
    primaryKey: topicId,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header: createRowLabelHeader({
      declaredConfId: confId,
      derivedConfId: confId,
    }),
    slots: [
      { slotId: 0, confId, integId: EMPTY_INTEG_ID, lastSlotWriteSeq: seq },
      { slotId: 1, confId, integId: EMPTY_INTEG_ID, lastSlotWriteSeq: seq },
      { slotId: 2, confId, integId: EMPTY_INTEG_ID, lastSlotWriteSeq: seq },
      { slotId: 3, confId, integId: EMPTY_INTEG_ID, lastSlotWriteSeq: seq },
    ],
    values: [topicId, title, body, BigInt(index)],
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical, TOPICS_SCHEMA.columns),
  };
}

function makeVoteTuple(
  voterIndex: number,
  choice: string,
  seq: SeqNo,
): StoredTuple {
  const voterDid = `did:key:z6MkVoter${String(voterIndex).padStart(6, "0")}`;
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId: 2,
    descriptorId: 1,
    primaryKey: voterDid,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header: createRowLabelHeader(),
    slots: [
      {
        slotId: 0,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 1,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 2,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
    ],
    values: [voterDid, choice, 1n],
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical, VOTES_SCHEMA.columns),
  };
}

function measureSqliteDiskBytes(dbPath: string): number {
  let total = 0;
  for (const suffix of ["", "-wal", "-shm"]) {
    try {
      total += Deno.statSync(`${dbPath}${suffix}`).size;
    } catch {
      // Optional WAL or SHM sidecar is absent after checkpoint/close.
    }
  }
  return total;
}

async function measureWasmEngineHeap(
  execIterations: number,
): Promise<WasmEngineHeapMetrics> {
  // Warm the shared WebAssembly.Module cache once so per-instance measurement
  // captures the instance wrapper and linear memory arena cleanly.
  const warmEngine = await WasmCoreEngine.create();
  const initMetrics = warmEngine.memoryMetrics();

  forceGarbageCollection();
  const beforeInstance = captureMemorySnapshot();
  const secondEngine = await WasmCoreEngine.create();
  forceGarbageCollection();
  const afterInstance = captureMemorySnapshot();

  const verify = secondEngine.verifyFunction(KERNEL_ADD_FN);
  if (!verify.ok) {
    throw new Error(`Unexpected verifier rejection: ${verify.message}`);
  }

  // Warm the `.wasm` scratch `Vec` arena with one execution before measuring
  // steady-state linear memory and V8 heap growth across `execIterations` calls.
  const warmOut = secondEngine.executeFunction({
    func: KERNEL_ADD_FN,
    eventId: "evt-warmup",
    commitSeq: 1,
    args: [
      {
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        value: "Warmup @top/1",
      },
    ],
  });
  if (!warmOut.ok) {
    throw new Error(`Unexpected warmup VM fault: ${warmOut.fault?.message}`);
  }
  const steadyInitMetrics = secondEngine.memoryMetrics();

  forceGarbageCollection();
  const beforeLoop = captureMemorySnapshot();
  for (let i = 0; i < execIterations; i++) {
    const out = secondEngine.executeFunction({
      func: KERNEL_ADD_FN,
      eventId: `evt-${i}`,
      commitSeq: i + 2,
      args: [
        {
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          value: "Ping @top/42 from compiled handler",
        },
      ],
    });
    if (!out.ok) {
      throw new Error(`Unexpected VM fault: ${out.fault?.message}`);
    }
  }
  const afterMetrics = secondEngine.memoryMetrics();
  forceGarbageCollection();
  const afterLoop = captureMemorySnapshot();

  // Keep references live past `afterInstance` and `afterLoop` snapshots.
  const wasmBinaryBytes = afterMetrics.moduleByteLength ??
    initMetrics.moduleByteLength ?? 0;
  const wasmLinearMemoryInitBytes = steadyInitMetrics.linearMemoryByteLength;
  const wasmLinearMemoryAfter10kExecsBytes =
    afterMetrics.linearMemoryByteLength;

  return {
    wasmBinaryBytes,
    wasmLinearMemoryInitBytes,
    wasmLinearMemoryAfter10kExecsBytes,
    wasmLinearMemoryGrowthBytes: wasmLinearMemoryAfter10kExecsBytes -
      wasmLinearMemoryInitBytes,
    v8EngineWrapperRetainedBytes: clampNonNegative(
      afterInstance.heapUsedBytes - beforeInstance.heapUsedBytes,
    ),
    v8After10kExecsRetainedDeltaBytes: clampNonNegative(
      afterLoop.heapUsedBytes - beforeLoop.heapUsedBytes,
    ),
  };
}

function seedTopicsInBatches(
  store: SqliteTupleStore,
  rowCount: number,
): void {
  const batchSize = 500;
  let nextIndex = 1;
  while (nextIndex <= rowCount) {
    const end = Math.min(rowCount, nextIndex + batchSize - 1);
    const waves: CommitWaveInput[] = [];
    for (let i = nextIndex; i <= end; i++) {
      waves.push({
        partition: { kind: "space" },
        eventId: `seed-topic-${i}`,
        actorDid: ALICE_DID,
        timeSec: 1_700_000_000,
        deltas: [{
          relationId: 1,
          tuple: makeTopicTuple(i, i),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
    }
    store.commitGroup(waves);
    nextIndex = end + 1;
  }
}

function measurePerSpaceScale(
  tempDir: string,
  rowCount: number,
): PerSpaceScaleHeapMetrics {
  const dbPath = join(tempDir, `space-scale-${rowCount}.sqlite`);
  // Seed the SQLite database in an isolated scope and close it so the `HOT`,
  // `PARKED`, `COLD`, and `COLD -> wake` heap deltas measure steady-state
  // runtime structures rather than transient seeding buffers.
  {
    const seedStore = new SqliteTupleStore({
      spaceDid: SPACE_TOPICS,
      dbPath,
    });
    seedStore.registerSchema(TOPICS_SCHEMA);
    seedTopicsInBatches(seedStore, rowCount);
    seedStore.close();
  }

  const aliceActor = makeActor(ALICE_DID);

  forceGarbageCollection();
  const baseSnap = captureMemorySnapshot();

  const store = new SqliteTupleStore({ spaceDid: SPACE_TOPICS, dbPath });
  const actor = new SpaceActor({ spaceDid: SPACE_TOPICS, store });
  actor.ivmEngine.registerView(TOP_K_VIEW_DEF);
  actor.ivmEngine.acquireLease("topics_top_50");
  const hotPull = actor.ivmEngine.pull("topics_top_50", {
    actorContext: aliceActor,
  });
  if (hotPull.status !== "ok") {
    throw new Error(`Expected hot pull ok, received ${hotPull.reason}`);
  }

  forceGarbageCollection();
  const hotSnap = captureMemorySnapshot();
  const hotServerRetainedHeapBytes = clampNonNegative(
    hotSnap.heapUsedBytes - baseSnap.heapUsedBytes,
  );

  // Measure `RebaseableOptimisticClient` holding the `K = 50` confirmed
  // viewport rows plus 4 pending optimistic intents, amortized over 16
  // client replicas so single-page V8 compaction jitter does not mask `O(K)`.
  const initialClientRows = hotPull.rows.map((r) => ({
    key: String(r.values[0]),
    row: {
      topicId: String(r.values[0]),
      title: String(r.values[1]),
      createdSeq: BigInt(String(r.values[3])),
    },
  }));
  forceGarbageCollection();
  const beforeClientsSnap = captureMemorySnapshot();
  const clientReplicas: RebaseableOptimisticClient<ClientTopicRow>[] = [];
  const replicaSampleCount = 16;
  for (let c = 0; c < replicaSampleCount; c++) {
    const replica = new RebaseableOptimisticClient<ClientTopicRow>(
      store.headSeq(),
      initialClientRows,
    );
    for (let p = 0; p < 4; p++) {
      replica.submitIntent({
        intentId: `pending-${c}-${p}`,
        ops: [{
          kind: "insert",
          key: `optimistic-${c}-${p}`,
          row: {
            topicId: `optimistic-${c}-${p}`,
            title: `Optimistic draft #${p}`,
            createdSeq: BigInt(rowCount + p + 1),
          },
        }],
      });
    }
    if (replica.visibleRows().length < 4) {
      throw new Error("Unexpected client visible count");
    }
    clientReplicas.push(replica);
  }
  forceGarbageCollection();
  const afterClientsSnap = captureMemorySnapshot();
  const totalClientsRetainedBytes = clampNonNegative(
    afterClientsSnap.heapUsedBytes - beforeClientsSnap.heapUsedBytes,
  );
  const clientReplicaRetainedHeapBytes = Math.round(
    totalClientsRetainedBytes / replicaSampleCount,
  );
  if (clientReplicas[0].confirmedRows().length === 0) {
    throw new Error("Client replica lost confirmed rows");
  }
  clientReplicas.length = 0;
  forceGarbageCollection();

  // Release the view lease (`Maintained` -> `Parked`) and flush checkpoint.
  actor.ivmEngine.releaseLease("topics_top_50");
  actor.ivmEngine.saveCheckpoint("topics_top_50");
  const checkpoint = store.loadMatCheckpoint("topics_top_50", PLAN_HASH);
  const matCheckpointBytes = checkpoint?.payload.byteLength ?? 0;

  forceGarbageCollection();
  const parkedSnap = captureMemorySnapshot();
  const parkedServerRetainedHeapBytes = clampNonNegative(
    parkedSnap.heapUsedBytes - baseSnap.heapUsedBytes,
  );

  // Park the space `COLD`: drops in-memory `mat`, clears CFC caches, and
  // closes all SQLite prepared statements and file descriptors (`0` FDs).
  actor.parkCold();
  forceGarbageCollection();
  const coldSnap = captureMemorySnapshot();
  const coldServerRetainedHeapBytes = clampNonNegative(
    coldSnap.heapUsedBytes - baseSnap.heapUsedBytes,
  );

  const sqliteDiskBytes = measureSqliteDiskBytes(dbPath);

  // Wake from `COLD` via the `max(4K, 256)` bounded `mat` checkpoint so only
  // the top `256` rows populate `mat` regardless of total history `N`.
  const wokenPull = actor.ivmEngine.pull("topics_top_50", {
    actorContext: aliceActor,
  });
  if (wokenPull.status !== "ok" || wokenPull.rows.length === 0) {
    throw new Error("Expected woken checkpoint pull to return rows");
  }
  forceGarbageCollection();
  const wokenSnap = captureMemorySnapshot();
  const checkpointWokenServerRetainedHeapBytes = clampNonNegative(
    wokenSnap.heapUsedBytes - baseSnap.heapUsedBytes,
  );

  store.close();

  return {
    rowCount,
    viewportLimit: 50,
    hotServerRetainedHeapBytes,
    checkpointWokenServerRetainedHeapBytes,
    clientReplicaRetainedHeapBytes,
    parkedServerRetainedHeapBytes,
    coldServerRetainedHeapBytes,
    sqliteDiskBytes,
    matCheckpointBytes,
  };
}

function measurePullRegimesHeap(tempDir: string): PullRegimesHeapMetrics {
  const dbPath = join(tempDir, "cold-pull-1k.sqlite");
  const store = new SqliteTupleStore({ spaceDid: SPACE_TOPICS, dbPath });
  store.registerSchema(TOPICS_SCHEMA);
  seedTopicsInBatches(store, 1_000);

  const cfc = new SplitCfcEngine();
  const ivm = new DemandIvmEngine(store, cfc);
  ivm.registerView(TOP_K_VIEW_DEF);
  const aliceActor = makeActor(ALICE_DID);

  // Warm V8 inline caches with one streaming `Cold` pull before measuring
  // steady-state retained heap across 5 consecutive `1,000`-row `Cold` pulls.
  {
    const warmPull = ivm.pull("topics_top_50", { actorContext: aliceActor });
    if (warmPull.status !== "ok" || warmPull.demandState !== "Cold") {
      throw new Error("Expected warmup one-shot Cold pull");
    }
  }

  forceGarbageCollection();
  const beforeColdPull = captureMemorySnapshot();
  const counters = createWorkCounters();
  for (let trial = 0; trial < 5; trial++) {
    const pullRes = ivm.pull("topics_top_50", {
      actorContext: aliceActor,
      counters,
    });
    if (pullRes.status !== "ok" || pullRes.demandState !== "Cold") {
      throw new Error("Expected one-shot Cold pull");
    }
  }
  forceGarbageCollection();
  const afterColdPull = captureMemorySnapshot();
  const coldPullRetainedDeltaBytes = Math.round(
    clampNonNegative(
      afterColdPull.heapUsedBytes - beforeColdPull.heapUsedBytes,
    ) /
      5,
  );

  // Measure the `217`-topic summary survey payload & wire footprint.
  const survey217Def: ViewDefinition = {
    viewId: "topics_survey_217",
    planHash: PLAN_HASH,
    rootOperatorId: "top217",
    operators: [
      { kind: "scan", operatorId: "scan_217", relationId: 1 },
      {
        kind: "top_k",
        operatorId: "top217",
        inputId: "scan_217",
        orderBySlot: 3,
        direction: "desc",
        limit: 217,
      },
    ],
  };
  ivm.registerView(survey217Def);
  forceGarbageCollection();
  const beforeSurvey = captureMemorySnapshot();
  const surveyRes = ivm.pull("topics_survey_217", {
    actorContext: aliceActor,
  });
  if (surveyRes.status !== "ok" || surveyRes.rows.length !== 217) {
    throw new Error(`Expected 217 rows, received ${surveyRes.rows.length}`);
  }
  const wireJson = JSON.stringify(
    surveyRes.rows.map((r) => ({
      id: r.values[0],
      title: r.values[1],
      seq: String(r.values[3]),
    })),
  );
  const topics217WireBytes = new TextEncoder().encode(wireJson).byteLength;
  forceGarbageCollection();
  const afterSurvey = captureMemorySnapshot();
  const topics217PayloadHeapBytes = clampNonNegative(
    afterSurvey.heapUsedBytes - beforeSurvey.heapUsedBytes,
  );

  // Keep `surveyRes` live past `afterSurvey`.
  if (surveyRes.rows[0].primaryKey.length === 0) {
    throw new Error("Empty primary key");
  }
  store.close();

  return {
    coldPullRowCount: 1_000,
    coldPullWalRecordsWritten: counters.walRecordsWritten,
    coldPullRetainedDeltaBytes,
    topics217WireBytes,
    topics217PayloadHeapBytes,
  };
}

function measureCfcInterningHeap(): CfcInterningHeapMetrics {
  const representedRowCount = 10_000;
  const distinctConfClasses = 16;
  const distinctIntegRecords = 32;

  forceGarbageCollection();
  const beforeSnap = captureMemorySnapshot();

  const cfc = new SplitCfcEngine();
  const confIds: ConfClassId[] = [PUBLIC_CONF_ID];
  for (let c = 1; c < distinctConfClasses; c++) {
    confIds.push(
      cfc.confInterner.intern([
        cfcAtom.concept(`https://commonfabric.org/team/Group${c}`),
      ]),
    );
  }
  const integIds: number[] = [EMPTY_INTEG_ID];
  for (let k = 1; k < distinctIntegRecords; k++) {
    integIds.push(
      cfc.integTable.internAtoms([
        cfcAtom.concept(`https://commonfabric.org/source/Writer${k}`),
      ]),
    );
  }

  // Compact compact TypedArray header pairs `(confId: u32, integId: u32)` for
  // 10,000 rows (`80,000 B` = `78.1 KiB` total row-label storage) plus a wide
  // `800`-read / `200`-write boundary verification pass.
  const rowConfColumn = new Uint32Array(representedRowCount);
  const rowIntegColumn = new Uint32Array(representedRowCount);
  for (let i = 0; i < representedRowCount; i++) {
    rowConfColumn[i] = confIds[i % distinctConfClasses];
    rowIntegColumn[i] = integIds[i % distinctIntegRecords];
  }

  const actor = makeActor(ALICE_DID);
  const boundary = cfc.createDisplayBoundaryProfile(ALICE_DID);
  let accumulatorConf = PUBLIC_CONF_ID;
  for (let r = 0; r < 800; r++) {
    accumulatorConf = cfc.confInterner.joinConf(
      accumulatorConf,
      rowConfColumn[r],
    );
  }
  for (let w = 0; w < 200; w++) {
    cfc.checkBoundary({
      exchangedConfId: rowConfColumn[w],
      derivedIntegId: rowIntegColumn[w],
      boundary,
      actorContext: actor,
    });
  }

  forceGarbageCollection();
  const afterSnap = captureMemorySnapshot();
  const splitCfcEngineRetainedHeapBytes = clampNonNegative(
    afterSnap.heapUsedBytes - beforeSnap.heapUsedBytes,
  );

  if (rowConfColumn[0] !== PUBLIC_CONF_ID || accumulatorConf < 0) {
    throw new Error("Unreachable CFC sanity guard");
  }

  return {
    representedRowCount,
    distinctConfClasses,
    distinctIntegRecords,
    splitCfcEngineRetainedHeapBytes,
    amortizedBytesPerRow: Number(
      (splitCfcEngineRetainedHeapBytes / representedRowCount).toFixed(2),
    ),
  };
}

function measureLunchPollBurstHeap(
  tempDir: string,
  historicalVotes: number,
): LunchPollBurstHeapMetrics {
  const burstVoteCount = 100;
  const dbPath = join(tempDir, `poll-burst-${historicalVotes}.sqlite`);
  const store = new SqliteTupleStore({ spaceDid: SPACE_POLL, dbPath });
  store.registerSchema(VOTES_SCHEMA);

  // Seed `historicalVotes` rows in batches of 500.
  const batchSize = 500;
  let nextIdx = 1;
  while (nextIdx <= historicalVotes) {
    const end = Math.min(historicalVotes, nextIdx + batchSize - 1);
    const waves: CommitWaveInput[] = [];
    for (let i = nextIdx; i <= end; i++) {
      const choice = POLL_OPTIONS[i % POLL_OPTIONS.length];
      waves.push({
        partition: { kind: "space" },
        eventId: `seed-vote-${i}`,
        actorDid: ALICE_DID,
        timeSec: 1_700_000_000,
        deltas: [{
          relationId: 2,
          tuple: makeVoteTuple(i, choice, i),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
    }
    store.commitGroup(waves);
    nextIdx = end + 1;
  }

  const cfc = new SplitCfcEngine();
  const ivm = new DemandIvmEngine(store, cfc);
  ivm.registerView(TALLY_VIEW_DEF);
  ivm.acquireLease("poll_tally");
  const viewers = [
    new RebaseableOptimisticClient<{ choice: string; tally: bigint }>(
      store.headSeq(),
    ),
    new RebaseableOptimisticClient<{ choice: string; tally: bigint }>(
      store.headSeq(),
    ),
    new RebaseableOptimisticClient<{ choice: string; tally: bigint }>(
      store.headSeq(),
    ),
  ];

  // Pre-build the 100-vote recast burst against existing voters 1..100 so net
  // table cardinality stays `historicalVotes` (pure recast churn, matching
  // `main`'s `3` voters × `12` recasts benchmark).
  const burstWaves: CommitWaveInput[] = [];
  for (let b = 1; b <= burstVoteCount; b++) {
    const oldChoice = POLL_OPTIONS[b % POLL_OPTIONS.length];
    const newChoice = POLL_OPTIONS[(b + 1) % POLL_OPTIONS.length];
    const seq = historicalVotes + b;
    burstWaves.push({
      partition: { kind: "space" },
      eventId: `burst-vote-${b}`,
      actorDid: BOB_DID,
      timeSec: 1_700_000_001,
      deltas: [
        {
          relationId: 2,
          tuple: makeVoteTuple(b, oldChoice, b),
          weight: -1,
        },
        {
          relationId: 2,
          tuple: makeVoteTuple(b, newChoice, seq),
          weight: 1,
        },
      ],
      stagedOutboxIntents: [],
    });
  }

  forceGarbageCollection();
  const preSnap = captureMemorySnapshot();

  ivm.commitGroup(burstWaves);
  const tallyPull = ivm.pull("poll_tally", {
    actorContext: makeActor(ALICE_DID),
  });
  if (tallyPull.status !== "ok") {
    throw new Error("Expected poll tally pull ok");
  }
  for (const viewer of viewers) {
    viewer.applyServerDelta({
      seq: store.headSeq(),
      ackIntentIds: [],
      rejectedIntentIds: [],
      deltas: tallyPull.rows.map((r) => ({
        key: String(r.values[0]),
        weight: 1,
        row: {
          choice: String(r.values[0]),
          tally: BigInt(String(r.values[1])),
        },
      })),
    });
  }

  const peakSnap = captureMemorySnapshot();
  forceGarbageCollection();
  const postGcSnap = captureMemorySnapshot();

  if (viewers[0].confirmedRows().length === 0) {
    throw new Error("Viewer failed to apply poll tallies");
  }
  store.close();

  return {
    historicalVotes,
    burstVoteCount,
    preBurstHeapUsedBytes: preSnap.heapUsedBytes,
    peakBurstHeapUsedBytes: peakSnap.heapUsedBytes,
    transientBurstAllocationBytes: clampNonNegative(
      peakSnap.heapUsedBytes - preSnap.heapUsedBytes,
    ),
    postGcHeapUsedBytes: postGcSnap.heapUsedBytes,
    netRetainedDeltaBytes: clampNonNegative(
      postGcSnap.heapUsedBytes - preSnap.heapUsedBytes,
    ),
    postBurstRssBytes: postGcSnap.rssBytes,
  };
}

function measureMultiSpacePoolHeap(
  tempDir: string,
  spaceCount: number,
): MultiSpacePoolHeapMetrics {
  const rowsPerSpace = 32;
  const dbPaths: string[] = [];

  for (let s = 0; s < spaceCount; s++) {
    const spaceDid = `did:key:weaver-heap-space-${s}`;
    const dbPath = join(tempDir, `weaver-${s}.sqlite`);
    dbPaths.push(dbPath);
    const seedStore = new SqliteTupleStore({ spaceDid, dbPath });
    seedStore.registerSchema(TOPICS_SCHEMA);
    const waves: CommitWaveInput[] = [];
    for (let r = 1; r <= rowsPerSpace; r++) {
      waves.push({
        partition: { kind: "space" },
        eventId: `weaver-${s}-row-${r}`,
        actorDid: ALICE_DID,
        timeSec: 1_700_000_000,
        deltas: [{
          relationId: 1,
          tuple: makeTopicTuple(r, r),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
    }
    seedStore.commitGroup(waves);
    seedStore.close();
  }

  forceGarbageCollection();
  const beforePoolSnap = captureMemorySnapshot();

  const pool = new CoHostedActorPool();
  const spaceDids: string[] = [];
  const stores: SqliteTupleStore[] = [];
  for (let s = 0; s < spaceCount; s++) {
    const spaceDid = `did:key:weaver-heap-space-${s}`;
    spaceDids.push(spaceDid);
    const store = new SqliteTupleStore({ spaceDid, dbPath: dbPaths[s] });
    store.parkCold();
    stores.push(store);
    pool.registerActor(new SpaceActor({ spaceDid, store }));
  }

  forceGarbageCollection();
  const allColdSnap = captureMemorySnapshot();
  const allColdTotalRetainedHeapBytes = clampNonNegative(
    allColdSnap.heapUsedBytes - beforePoolSnap.heapUsedBytes,
  );

  // Wake all `spaceCount` spaces via `fanOutRootSummaryPull`.
  const fanOut = pool.fanOutRootSummaryPull(
    spaceDids,
    1,
    makeActor(ALICE_DID),
    { summaryLimit: 16 },
  );
  if (fanOut.results.length !== spaceCount) {
    throw new Error(`Expected ${spaceCount} fan-out results`);
  }

  forceGarbageCollection();
  const allWarmSnap = captureMemorySnapshot();
  const allWarmTotalRetainedHeapBytes = clampNonNegative(
    allWarmSnap.heapUsedBytes - beforePoolSnap.heapUsedBytes,
  );

  // Park all `spaceCount` actors back to `COLD` (`0` open FDs).
  for (const spaceDid of spaceDids) {
    pool.getActor(spaceDid)?.parkCold();
  }
  forceGarbageCollection();
  const reParkedSnap = captureMemorySnapshot();
  const reParkedColdTotalRetainedHeapBytes = clampNonNegative(
    reParkedSnap.heapUsedBytes - beforePoolSnap.heapUsedBytes,
  );

  let totalSqliteDiskBytes = 0;
  for (let s = 0; s < spaceCount; s++) {
    totalSqliteDiskBytes += measureSqliteDiskBytes(dbPaths[s]);
    stores[s].close();
  }

  return {
    spaceCount,
    rowsPerSpace,
    allColdTotalRetainedHeapBytes,
    perColdSpaceRetainedHeapBytes: Math.round(
      allColdTotalRetainedHeapBytes / spaceCount,
    ),
    allWarmTotalRetainedHeapBytes,
    perWarmSpaceRetainedHeapBytes: Math.round(
      allWarmTotalRetainedHeapBytes / spaceCount,
    ),
    reParkedColdTotalRetainedHeapBytes,
    totalSqliteDiskBytes,
  };
}

/**
 * Profiles V8 retained heap, WebAssembly linear memory, SQLite disk sizes, and
 * `HOT` / `PARKED` / `COLD` lifecycle memory scaling across the compiled
 * relational runtime.
 */
export async function runHeapProfileSlice(
  options: HeapProfileSliceOptions = {},
): Promise<HeapProfileSliceReport> {
  const scales = options.scales ?? [100, 1_000, 10_000];
  const multiSpaceCount = options.multiSpaceCount ?? 100;
  const wasmExecIterations = options.wasmExecIterations ?? 10_000;
  const burstHistoricalVotes = options.burstHistoricalVotes ?? 10_000;

  const ownsTempDir = options.tempRoot === undefined;
  const tempDir = options.tempRoot ??
    Deno.makeTempDirSync({ prefix: "compiled-runtime-heap-" });

  try {
    const gcExposed = forceGarbageCollection();
    const baselineMemory = captureMemorySnapshot();

    const wasmEngine = await measureWasmEngineHeap(wasmExecIterations);

    const perSpaceScales: PerSpaceScaleHeapMetrics[] = [];
    for (const rowCount of scales) {
      perSpaceScales.push(measurePerSpaceScale(tempDir, rowCount));
    }

    const pullRegimesHeap = measurePullRegimesHeap(tempDir);
    const cfcInterningHeap = measureCfcInterningHeap();
    const lunchPollBurstHeap = measureLunchPollBurstHeap(
      tempDir,
      burstHistoricalVotes,
    );
    const multiSpacePoolHeap = measureMultiSpacePoolHeap(
      tempDir,
      multiSpaceCount,
    );

    forceGarbageCollection();
    const finalMemory = captureMemorySnapshot();

    return {
      gcExposed,
      baselineMemory,
      wasmEngine,
      perSpaceScales,
      pullRegimesHeap,
      cfcInterningHeap,
      lunchPollBurstHeap,
      multiSpacePoolHeap,
      finalMemory,
    };
  } finally {
    if (ownsTempDir) {
      try {
        Deno.removeSync(tempDir, { recursive: true });
      } catch {
        // Temporary directory cleanup is best-effort.
      }
    }
  }
}
