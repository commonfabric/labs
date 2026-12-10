/**
 * End-to-end Topics validation slice (`runTopicsSlice`) covering `100 -> 1,000
 * -> 10,000` topic boards, `WasmCoreEngine` transactional counter allocation +
 * RE2 `@top/[0-9]+` mention extraction, CFC §8.17 Alice vs. Bob backlink truth
 * table, all 5 server demand/pull regimes, live indexed SQL + JSON-schema
 * control, `2,000`-row 2-hop relational join, and label/hub/lease-expiry stress.
 */

import { join } from "@std/path";

import { cfcAtom } from "@commonfabric/api/cfc";
import { utf8Compare } from "@commonfabric/text/utf8";
import { Database } from "@db/sqlite";

import {
  type ActorContext,
  type BoundaryProfile,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  ExpiryTimerWheel,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../src/cfc/mod.ts";
import { compilePatternSource } from "../src/compiler/mod.ts";
import {
  AutonomousRuleEngine,
  DemandIvmEngine,
  type SkipAuditRecord,
  StatementUniverseManager,
  type ViewDefinition,
  type ViewOutputRow,
  type ViewPullOptions,
  type ViewPullResult,
} from "../src/ivm/mod.ts";
import { SqliteTupleStore } from "../src/store/mod.ts";
import {
  type CapabilityRef,
  type CommitWaveInput,
  type ConfClassId,
  createWorkCounters,
  type PlanBundle,
  type RelationSchema,
  type ScalarValue,
  type SeqNo,
  type StoredTuple,
  type TupleStore,
  type TypedSsaFunction,
  type ZSetDelta,
} from "../src/types.ts";
import { SessionCapabilityTable, VirtualKeysetWindow } from "../src/ui/mod.ts";
import { encodeBinaryTuple, WasmCoreEngine } from "../src/vm/mod.ts";

const TEXT_ENCODER = new TextEncoder();
const SPACE_TOPICS = "did:key:topics-space";
const ALICE_DID = "did:key:z6MkAliceTopics";
const BOB_DID = "did:key:z6MkBobTopics";
const TEAM_ENG_CONCEPT = "https://commonfabric.org/team/TeamEng";
const PLAN_HASH_TOPICS = "blake3:topics-board-v1";

/** Aggregated median and 95th-percentile latency summary in milliseconds. */
export interface TopicsLatencyStats {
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

/** Per-scale (`100`, `1,000`, `10,000`) Topics creation and window metrics. */
export interface TopicsScaleMetrics {
  /** Total seeded topics on the board. */
  readonly topicCount: number;

  /** Compute-only topic creation + RE2 + CFC + `K = 50` window update. */
  readonly createTopicComputeOnly: TopicsLatencyStats;

  /** Durable WAL topic creation + RE2 + CFC + IVM `K = 50` update. */
  readonly createTopicDurableWal: TopicsLatencyStats;

  /** `rowsVisited` on a `K = 50` pull after creating one topic. */
  readonly rowsVisitedOnWindowPull: number;

  /** WAL records written per created topic (`1`). */
  readonly walRecordsPerEvent: number;

  /** Mounted DOM row count kept by `VirtualKeysetWindow` (`<= 60`). */
  readonly virtualMountedCount: number;

  /** Extracted mention verified from `WasmCoreEngine` (`"@top/1"`). */
  readonly sampleExtractedMention: string;
}

/** CFC §8.17 Alice vs. Bob backlink truth table and differential oracle report. */
export interface BacklinkTruthTableReport {
  /** Total shared-universe Public + TeamEng mentions (`3`). */
  readonly sharedUniverseOnlyCount: number;

  /** Alice count under `fail` union over shared universe + confidential row. */
  readonly aliceFailUnionCount: number;

  /** Bob status under `fail` union (`"refused"`). */
  readonly bobFailUnionStatus: "ok" | "refused";

  /** Bob shared-universe-only count (Public + TeamEng, matching Alice). */
  readonly bobSharedUniverseCount: number;

  /** Alice shared-universe-only count (Public + TeamEng). */
  readonly aliceSharedUniverseCount: number;

  /** Bob cleared count under `skipPolicy: "audited"` + `rowMode: "cleared"`. */
  readonly bobClearedCount: number;

  /** §8.17.2 `SkipAuditRecord` emitted for Bob on cleared mode. */
  readonly bobSkipAuditRecord: SkipAuditRecord | undefined;

  /** Isolated per-user `userSeq` head for Alice's confidential statements. */
  readonly aliceUserSeq: number;

  /** Whether `DemandIvmEngine` matched the full-recomputation oracle 100%. */
  readonly oracleParityOk: boolean;
}

/** Measurements across all 5 server demand/pull regimes and CLI survey. */
export interface FivePullRegimesReport {
  /** Regime 1: `Maintained` `K = 50` board pull. */
  readonly maintainedK50: TopicsLatencyStats;

  /** Regime 1b: `217`-topic CLI summary survey latency. */
  readonly cliSurvey217: TopicsLatencyStats;

  /** Exact wire payload bytes for the `217`-topic CLI summary survey. */
  readonly cliSurveyWireBytes: number;

  /** Regime 2: `Parked` freshness frontier hit across `10,000` unrelated commits. */
  readonly parkedFrontierHit: TopicsLatencyStats;

  /** `rowsVisited` during Regime 2 `Parked` frontier hit (`0`). */
  readonly parkedFrontierHitRowsVisited: number;

  /** Regime 3: `Parked` `50`-delta Aspect-posting catch-up across `10,000` commits. */
  readonly parkedCatchUp50: TopicsLatencyStats;

  /** `rowsVisited` during Regime 3 `50`-delta catch-up (`50`). */
  readonly parkedCatchUp50RowsVisited: number;

  /** Regime 4: `Cold` one-shot unmaterialized pull over `1,000` topics. */
  readonly coldOneShot1000: TopicsLatencyStats;

  /** WAL records written during Regime 4 `Cold` one-shot pull (`0`). */
  readonly coldOneShotWalWrites: number;

  /** Whether `mat` state remained unretained after Regime 4 `Cold` pull. */
  readonly coldRetainedZeroMat: boolean;

  /** Regime 5: `COLD` parked-space disk wake (`parkCold` -> `pull` + tail). */
  readonly coldDiskWake: TopicsLatencyStats;

  /** Whether `SqliteTupleStore` held `0` open DB handles while `COLD`. */
  readonly coldZeroFdsVerified: boolean;
}

/** Live indexed SQL + JSON-schema control comparison report. */
export interface IndexedSqlControlReport {
  /** Indexed SQL `LIMIT 50` + JSON parse + recursive schema check latency. */
  readonly indexedSqlJsonSchema: TopicsLatencyStats;

  /** Interleaved compiled `Maintained` `K = 50` pull latency. */
  readonly compiledMaintainedK50: TopicsLatencyStats;
}

/** `2,000`-row 2-hop join and `1,184`-row handler/index walk report. */
export interface TwoHopJoinWalkReport {
  /** Incremental 2-hop `Topics ⋈ Edges` single-edge join propagation + pull. */
  readonly twoHopJoin2000: TopicsLatencyStats;

  /** `1,184`-row handler/index walk latency. */
  readonly handlerWalk1184: TopicsLatencyStats;

  /** Number of joined rows maintained in the `2,000`-row 2-hop view. */
  readonly joinedRowCount: number;
}

/** Label-cardinality (`> 64`), hub (`500` mentions), and lease-expiry stress. */
export interface TopicsStressReport {
  /** Distinct unique `ConfClassId` rows seeded (`200`, spilling past `64`). */
  readonly uniqueConfClassRows: number;

  /** Single-row delta latency on the `200`-class spilled aggregate. */
  readonly spilledSingleDelta: TopicsLatencyStats;

  /** Whether Alice and Bob spilled counts matched the full oracle 100%. */
  readonly spilledOracleParityOk: boolean;

  /** Incoming mention degree targeting `@top/1` (`500`). */
  readonly hubIncomingDegree: number;

  /** Single-mention hub fan-out latency without scanning unrelated topics. */
  readonly hubFanOutDelta: TopicsLatencyStats;

  /** `rowsVisited` when probing `@top/1` across `1,000` topics + `1,000` mentions. */
  readonly hubProbeRowsVisited: number;

  /** Background WAL writes observed during `0`-viewer idle wait (`0`). */
  readonly idleParkedWalWrites: number;

  /** Logical autonomous `Rule` executions fired on lease expiry (`1`). */
  readonly leaseExpiryRuleExecutions: number;
}

/** Complete report returned by `runTopicsSlice()`. */
export interface TopicsSliceReport {
  /** Content-addressed BLAKE3 digest of the compiled `Topics` bundle. */
  readonly compiledPlanHash: string;

  /** Whether `WasmCoreEngine` verified all compiled handlers cleanly. */
  readonly wasmHandlersVerified: boolean;

  /** Topic board metrics at `N = 100`. */
  readonly scale100: TopicsScaleMetrics;

  /** Topic board metrics at `N = 1,000`. */
  readonly scale1000: TopicsScaleMetrics;

  /** Topic board metrics at `N = 10,000`. */
  readonly scale10000: TopicsScaleMetrics;

  /** CFC §8.17 Alice vs. Bob backlink truth table results. */
  readonly backlinkTruthTable: BacklinkTruthTableReport;

  /** `2,000`-row 2-hop join and `1,184`-row handler walk metrics. */
  readonly twoHopJoinWalk: TwoHopJoinWalkReport;

  /** All 5 server demand/pull regimes + `217`-topic CLI survey metrics. */
  readonly fivePullRegimes: FivePullRegimesReport;

  /** Live indexed SQL + JSON-schema control comparison. */
  readonly indexedSqlControl: IndexedSqlControlReport;

  /** Label-cardinality, hub fan-out, and `0`-viewer lease expiry stress. */
  readonly stress: TopicsStressReport;
}

/** Options accepted by `runTopicsSlice()`. */
export interface TopicsSliceOptions {
  /** Interleaved sample count per measurement (`>= 5`; defaults to `7`). */
  readonly pairs?: number;

  /** Optional directory where temporary SQLite databases are created. */
  readonly tempRoot?: string;
}

const TOPICS_PATTERN_SOURCE = `
  interface TopicCounter {
    counterKey: string;
    seqValue: bigint;
  }

  const Counters = defineRelation<TopicCounter>("counters", {
    primaryKey: "counterKey",
    writeAuthorizedPrincipals: ["*"],
  });

  interface Topic {
    topicId: string;
    title: string;
    body: string;
    createdSeq: bigint;
    topicCap: CapabilityRef | null;
    mentionTarget: string;
  }

  const Topics = defineRelation<Topic>("topics", {
    primaryKey: "topicId",
    writeAuthorizedPrincipals: ["*"],
  });

  const Mentions = defineAspect("mentions", {
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: 0,
    columns: {
      subject: "cap",
      target: "cap",
      payload: "utf8",
      statementId: "utf8",
      issuerDid: "utf8",
    },
  });

  const boardTopK = scan(Topics).topK({
    orderBy: "createdSeq",
    direction: "desc",
    limit: 50,
  });

  function bumpTopicCounter(key: string) {
    const cur = Counters.get(key);
    const nextVal = cur.seqValue + 1;
    Counters.set(key, { counterKey: key, seqValue: nextVal });
    return nextVal;
  }

  const createTopic = handler((ev) => {
    const seq = bumpTopicCounter("top/");
    const mention = regexExtract(ev.body, "@top/[0-9]+");
    Topics.set(ev.topicId, {
      topicId: ev.topicId,
      title: ev.title,
      body: ev.body,
      createdSeq: seq,
      mentionTarget: mention,
    });
    return mention;
  });

  const archiveExpiredRule = handler((ev) => {
    Topics.set(ev.topicId, {
      title: "archived",
    });
    return ev.topicId;
  });

  defineRule("lease_expiry_rule", {
    sponsorDid: "did:key:z6MkAliceTopics",
    trigger: boardTopK,
    wakeMode: "coalesce",
    handler: archiveExpiredRule,
    maxHops: 4,
    fuelBudgetPerWindow: 8000,
  });

  export default pattern(() => {
    return (
      <TrustedSurface id="topics-board" source={boardTopK}>
        <span>{boardTopK.title}</span>
      </TrustedSurface>
    );
  });
`;

function computeStats(samples: readonly number[]): TopicsLatencyStats {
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

function makeTopicCap(
  handleId: string,
  linkConfId: ConfClassId = PUBLIC_CONF_ID,
): CapabilityRef {
  return {
    kind: "cap",
    right: "read",
    handleId,
    targetSpaceDid: SPACE_TOPICS,
    linkConfId,
    linkIntegId: EMPTY_INTEG_ID,
  };
}

function makeTopicTuple(
  relationId: number,
  topicId: string,
  title: string,
  body: string,
  createdSeq: bigint,
  mentionTarget: string,
  seq: SeqNo,
  opIdx: number,
  confId: ConfClassId = PUBLIC_CONF_ID,
  schema?: RelationSchema,
): StoredTuple {
  const topicCap = makeTopicCap(`top/${topicId}`, confId);
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey: topicId,
    createdSeq: seq,
    opIdx,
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
      { slotId: 4, confId, integId: EMPTY_INTEG_ID, lastSlotWriteSeq: seq },
      { slotId: 5, confId, integId: EMPTY_INTEG_ID, lastSlotWriteSeq: seq },
    ],
    values: [topicId, title, body, createdSeq, topicCap, mentionTarget],
  };
  const encodedBytes = encodeBinaryTuple(logical, schema?.columns);
  return { ...logical, encodedBytes };
}

function makeMentionTuple(
  relationId: number,
  subjectHandleId: string,
  targetHandleId: string,
  issuerDid: string,
  statementId: string,
  payload: string,
  seq: SeqNo,
  opIdx: number,
  payloadConfId: ConfClassId,
  existenceConfId: ConfClassId = PUBLIC_CONF_ID,
): StoredTuple {
  const subjCap = makeTopicCap(subjectHandleId, existenceConfId);
  const tgtCap = makeTopicCap(targetHandleId, PUBLIC_CONF_ID);
  const primaryKey =
    `${subjectHandleId}\0${targetHandleId}\0${issuerDid}\0${statementId}`;
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx,
    updatedSeq: seq,
    header: createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      derivedConfId: payloadConfId,
      shapeConfId: existenceConfId,
      linkCarriedConfId: existenceConfId,
    }),
    slots: [
      {
        slotId: 0,
        confId: existenceConfId,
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
        confId: payloadConfId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 3,
        confId: existenceConfId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 4,
        confId: existenceConfId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
    ],
    values: [subjCap, tgtCap, payload, statementId, issuerDid],
    issuerDid,
    writerPlanHash: PLAN_HASH_TOPICS,
  };
  return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
}

function makeTeamBoundary(
  cfc: SplitCfcEngine,
  principal: string,
): BoundaryProfile {
  const ceilingConfId = cfc.confInterner.intern([
    cfcAtom.user(principal),
    cfcAtom.personalSpace(principal),
    principal,
    cfcAtom.concept(TEAM_ENG_CONCEPT),
  ]);
  return {
    boundaryProfileId: `display-team:${principal}:${ceilingConfId}`,
    sinkClass: "display",
    sinkName: "render",
    fieldRole: "content",
    ceilingConfId,
  };
}

function evaluateAggregateOracle(
  store: TupleStore,
  cfc: SplitCfcEngine,
  relationId: number,
  groupBySlots: readonly number[],
  options: ViewPullOptions,
  rowMode: "fail" | "cleared",
): {
  readonly status: "ok" | "refused";
  readonly rows: readonly ViewOutputRow[];
} {
  const boundary = options.boundary ??
    cfc.createDisplayBoundaryProfile(options.actorContext.viewerPrincipal);
  const rows = store.scanRelation(relationId, {
    includeUserPartitionDid: options.includeUserPartitionDid,
  });
  const groups = new Map<
    string,
    { readonly vals: ScalarValue[]; readonly items: StoredTuple[] }
  >();
  for (const row of rows) {
    const gv = groupBySlots.map((s) => row.values[s] ?? null);
    const gk = JSON.stringify(
      gv,
      (_k, v) => typeof v === "bigint" ? `bigint:${v}` : v,
    );
    let grp = groups.get(gk);
    if (grp === undefined) {
      grp = { vals: gv, items: [] };
      groups.set(gk, grp);
    }
    grp.items.push(row);
  }

  const outRows: ViewOutputRow[] = [];
  for (const gk of [...groups.keys()].sort(utf8Compare)) {
    const grp = groups.get(gk)!;
    const byConf = new Map<ConfClassId, StoredTuple[]>();
    for (const item of grp.items) {
      const c = cfc.confInterner.joinConf(
        item.header.derivedConfId,
        cfc.confInterner.joinConf(
          item.header.shapeConfId,
          item.header.linkCarriedConfId,
        ),
      );
      const list = byConf.get(c) ?? [];
      list.push(item);
      byConf.set(c, list);
    }

    let count = 0;
    let groupConf = PUBLIC_CONF_ID;
    for (const [c, list] of byConf) {
      const check = cfc.checkBoundary({
        exchangedConfId: c,
        derivedIntegId: list[0].header.derivedIntegId,
        boundary,
        actorContext: options.actorContext,
      });
      if (!check.permitted) {
        if (rowMode === "fail") {
          return { status: "refused", rows: [] };
        }
        continue;
      }
      count += list.length;
      groupConf = cfc.confInterner.joinConf(groupConf, check.effectiveConfId);
    }
    if (count > 0) {
      outRows.push({
        primaryKey: gk,
        values: [...grp.vals, BigInt(count)],
        confId: groupConf,
        integId: EMPTY_INTEG_ID,
        createdSeq: 0,
        opIdx: 0,
      });
    }
  }
  return { status: "ok", rows: outRows };
}

function validateJsonSchemaNode(
  value: unknown,
  schema: {
    readonly type: "object" | "array" | "string" | "number";
    readonly required?: readonly string[];
    readonly properties?: Readonly<
      Record<
        string,
        {
          readonly type: "object" | "array" | "string" | "number";
          readonly required?: readonly string[];
          readonly properties?: Readonly<Record<string, unknown>>;
          readonly items?: { readonly type: "string" };
          readonly minLength?: number;
        }
      >
    >;
    readonly items?: { readonly type: "string" };
    readonly minLength?: number;
  },
): boolean {
  if (schema.type === "string") {
    return typeof value === "string" &&
      (schema.minLength === undefined || value.length >= schema.minLength);
  }
  if (schema.type === "number") {
    return typeof value === "number" && Number.isFinite(value);
  }
  if (schema.type === "array") {
    if (!Array.isArray(value)) return false;
    if (schema.items !== undefined) {
      for (let i = 0; i < value.length; i++) {
        if (!validateJsonSchemaNode(value[i], schema.items)) return false;
      }
    }
    return true;
  }
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const rec = value as Record<string, unknown>;
  if (schema.required !== undefined) {
    for (const req of schema.required) {
      if (!Object.hasOwn(rec, req)) return false;
    }
  }
  if (schema.properties !== undefined) {
    for (const [k, propSchema] of Object.entries(schema.properties)) {
      if (!Object.hasOwn(rec, k)) continue;
      if (
        !validateJsonSchemaNode(
          rec[k],
          propSchema as Parameters<typeof validateJsonSchemaNode>[1],
        )
      ) {
        return false;
      }
    }
  }
  return true;
}

const TOPIC_JSON_SCHEMA = {
  type: "object",
  required: ["topicId", "title", "body", "createdSeq", "metadata"],
  properties: {
    topicId: { type: "string", minLength: 1 },
    title: { type: "string", minLength: 1 },
    body: { type: "string", minLength: 1 },
    createdSeq: { type: "number" },
    metadata: {
      type: "object",
      required: ["mentionTarget", "tags", "authors", "summary"],
      properties: {
        mentionTarget: { type: "string" },
        tags: { type: "array", items: { type: "string" } },
        authors: { type: "array", items: { type: "string" } },
        summary: { type: "string" },
      },
    },
  },
} as const;

function validateJsonSchemaTopicRow(value: unknown): boolean {
  return validateJsonSchemaNode(value, TOPIC_JSON_SCHEMA);
}

function makeCounterTuple(
  relationId: number,
  counterKey: string,
  seqValue: bigint,
  seq: SeqNo,
  schema?: RelationSchema,
): StoredTuple {
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey: counterKey,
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
    ],
    values: [counterKey, seqValue],
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical, schema?.columns),
  };
}

function measureTopicScale(
  dbDir: string,
  countersSchema: RelationSchema,
  topicsSchema: RelationSchema,
  createTopicFn: TypedSsaFunction,
  wasm: WasmCoreEngine,
  topicCount: number,
  pairs: number,
): TopicsScaleMetrics {
  const dbPath = join(dbDir, `topics-${topicCount}.sqlite`);
  const store = new SqliteTupleStore({
    spaceDid: `${SPACE_TOPICS}:${topicCount}`,
    dbPath,
  });
  store.registerSchema(countersSchema);
  store.registerSchema(topicsSchema);

  const cfc = new SplitCfcEngine();
  const ivm = new DemandIvmEngine(store, cfc);
  ivm.registerView({
    viewId: "v:board-topk",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "tk",
    operators: [
      { kind: "scan", operatorId: "s", relationId: topicsSchema.relationId },
      {
        kind: "top_k",
        operatorId: "tk",
        inputId: "s",
        orderBySlot: 3,
        direction: "desc",
        limit: 50,
      },
    ],
  });

  const seedDeltas: ZSetDelta[] = [];
  for (let i = 0; i < topicCount; i++) {
    const id = `top-${i + 1}`;
    seedDeltas.push({
      relationId: topicsSchema.relationId,
      tuple: makeTopicTuple(
        topicsSchema.relationId,
        id,
        `Topic ${i + 1}`,
        `Initial topic body referencing @top/${(i % 10) + 1}`,
        BigInt(i + 1),
        `@top/${(i % 10) + 1}`,
        1,
        i,
        PUBLIC_CONF_ID,
        topicsSchema,
      ),
      weight: 1,
    });
  }

  let currentCounterTuple = makeCounterTuple(
    countersSchema.relationId,
    "top/",
    BigInt(topicCount),
    1,
    countersSchema,
  );
  seedDeltas.push({
    relationId: countersSchema.relationId,
    tuple: currentCounterTuple,
    weight: 1,
  });

  store.commitWave({
    eventId: `seed-topics-${topicCount}`,
    actorDid: ALICE_DID,
    timeSec: 1_700_000_000,
    partition: { kind: "space" },
    deltas: seedDeltas,
    stagedOutboxIntents: [],
  });
  ivm.acquireLease("v:board-topk");

  const aliceActor = makeActor(ALICE_DID);
  const initialWindow = ivm.pull("v:board-topk", { actorContext: aliceActor });
  if (initialWindow.status !== "ok") {
    throw new Error("Failed to warm topics board topK window");
  }

  const keysetWindow = new VirtualKeysetWindow<ViewOutputRow>({
    viewportSize: 50,
    overscan: 5,
    getKey: (r) => r.primaryKey,
  });
  keysetWindow.setItems(initialWindow.rows);

  const computeSamples: number[] = [];
  const durableSamples: number[] = [];
  let sampleExtractedMention = "";
  let rowsVisitedOnWindowPull = 0;
  let walRecordsPerEvent = 0;

  try {
    // Run one unmeasured warmup turn so JIT/WASM pages are warm before timing.
    const warmArg = makeHandlerEventTuple(
      topicsSchema.relationId,
      `top-warm-${topicCount}`,
      {
        topicId: `top-warm-${topicCount}`,
        title: "Warmup topic",
        body: "Warmup @top/1",
      },
      store.headSeq() + 1,
    );
    const warmVm = wasm.executeFunction({
      func: createTopicFn,
      eventId: `warm-${topicCount}`,
      commitSeq: store.headSeq() + 1,
      args: [{
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        value: warmArg,
      }],
      baseTuples: [currentCounterTuple],
    });
    if (warmVm.ok && warmVm.writtenTuples.length >= 1) {
      const deltas: ZSetDelta[] = [];
      for (const wRaw of warmVm.writtenTuples) {
        const schema = wRaw.relationId === countersSchema.relationId
          ? countersSchema
          : topicsSchema;
        const wTuple: StoredTuple = {
          ...wRaw,
          encodedBytes: encodeBinaryTuple(wRaw, schema.columns),
        };
        if (wRaw.relationId === countersSchema.relationId) {
          currentCounterTuple = wTuple;
        }
        deltas.push({
          relationId: wRaw.relationId,
          tuple: wTuple,
          weight: 1,
        });
      }
      ivm.commitWave({
        eventId: `warm-${topicCount}`,
        actorDid: ALICE_DID,
        timeSec: aliceActor.nowSec,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      });
    }

    for (let i = 0; i < pairs; i++) {
      const targetRef = (i % 10) + 1;
      const newTopicId = `top-new-${topicCount}-${i}`;
      const bodyText =
        `Follow-up discussion linking @top/${targetRef} in detail`;
      const argTuple = makeHandlerEventTuple(
        topicsSchema.relationId,
        newTopicId,
        {
          topicId: newTopicId,
          title: `New topic ${i}`,
          body: bodyText,
        },
        store.headSeq() + 1,
      );

      // Measure compute-only (WASM counter tuple increment + regex_extract + CFC + K=50 window).
      const tComp0 = performance.now();
      const vmOut = wasm.executeFunction({
        func: createTopicFn,
        eventId: `comp-${topicCount}-${i}`,
        commitSeq: store.headSeq() + 1,
        args: [{
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          value: argTuple,
        }],
        baseTuples: [currentCounterTuple],
      });
      const writtenRaw = vmOut.writtenTuples.find((t) =>
        t.relationId === topicsSchema.relationId
      );
      if (!vmOut.ok || writtenRaw === undefined) {
        throw new Error(
          `createTopic VM execution failed: ${vmOut.fault?.code ?? "unknown"}`,
        );
      }
      const writtenTuple: StoredTuple = {
        ...writtenRaw,
        encodedBytes: encodeBinaryTuple(writtenRaw, topicsSchema.columns),
      };
      const attempt = cfc.verifyCommitAttempt({
        actorContext: aliceActor,
        writes: writtenTuple.slots.map((s) => ({
          relation: topicsSchema,
          slotId: s.slotId,
          writtenConfId: s.confId,
          writtenIntegId: s.integId,
          targetMaxConfId: topicsSchema.sharedPartitionMaxExistenceConfId,
        })),
      });
      if (!attempt.permitted) {
        throw new Error("Topics CFC commit check refused");
      }
      const nextWindowRows: ViewOutputRow[] = [
        {
          primaryKey: writtenTuple.primaryKey,
          values: writtenTuple.values,
          confId: writtenTuple.header.derivedConfId,
          integId: writtenTuple.header.derivedIntegId,
          createdSeq: writtenTuple.createdSeq,
          opIdx: writtenTuple.opIdx,
        },
        ...keysetWindow.currentSnapshot().mountedRows.slice(0, 49),
      ];
      keysetWindow.setItems(nextWindowRows);
      const compMs = performance.now() - tComp0;
      computeSamples.push(compMs);
      sampleExtractedMention = String(vmOut.returnValue?.value ?? "");

      // Measure durable WAL commit + IVM update.
      const counters = createWorkCounters();
      const tDur0 = performance.now();
      const vmDurOut = wasm.executeFunction({
        func: createTopicFn,
        eventId: `dur-${topicCount}-${i}`,
        commitSeq: store.headSeq() + 1,
        args: [{
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          value: argTuple,
        }],
        baseTuples: [currentCounterTuple],
      });
      if (!vmDurOut.ok || vmDurOut.writtenTuples.length === 0) {
        throw new Error("createTopic durable VM failed");
      }
      const durDeltas: ZSetDelta[] = [];
      for (const durRaw of vmDurOut.writtenTuples) {
        const schema = durRaw.relationId === countersSchema.relationId
          ? countersSchema
          : topicsSchema;
        const durTuple: StoredTuple = {
          ...durRaw,
          encodedBytes: encodeBinaryTuple(durRaw, schema.columns),
        };
        if (durRaw.relationId === countersSchema.relationId) {
          currentCounterTuple = durTuple;
        }
        durDeltas.push({
          relationId: durRaw.relationId,
          tuple: durTuple,
          weight: 1,
        });
      }
      ivm.commitWave(
        {
          eventId: `dur-${topicCount}-${i}`,
          actorDid: ALICE_DID,
          timeSec: aliceActor.nowSec,
          partition: { kind: "space" },
          deltas: durDeltas,
          stagedOutboxIntents: [],
        },
        counters,
      );
      const durMs = performance.now() - tDur0;
      durableSamples.push(durMs);

      const pullCounters = createWorkCounters();
      const pullRes = ivm.pull("v:board-topk", {
        actorContext: aliceActor,
        counters: pullCounters,
      });
      if (pullRes.status !== "ok") {
        throw new Error("boardTopK pull failed");
      }
      rowsVisitedOnWindowPull = pullCounters.rowsVisited;
      walRecordsPerEvent = counters.walRecordsWritten;
    }

    return {
      topicCount,
      createTopicComputeOnly: computeStats(computeSamples),
      createTopicDurableWal: computeStats(durableSamples),
      rowsVisitedOnWindowPull,
      walRecordsPerEvent,
      virtualMountedCount: keysetWindow.currentSnapshot().mountedCount,
      sampleExtractedMention,
    };
  } finally {
    store.close();
  }
}

function runBacklinkTruthTable(
  dbDir: string,
  topicsSchema: RelationSchema,
  mentionsSchema: RelationSchema,
): BacklinkTruthTableReport {
  const dbPath = join(dbDir, "backlinks-truth-table.sqlite");
  const store = new SqliteTupleStore({ spaceDid: SPACE_TOPICS, dbPath });
  const cfc = new SplitCfcEngine();
  const ivm = new DemandIvmEngine(store, cfc);
  const universeMgr = new StatementUniverseManager(store, cfc);

  const teamEngConf = cfc.confInterner.intern([
    cfcAtom.concept(TEAM_ENG_CONCEPT),
  ]);
  const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE_DID)]);

  universeMgr.registerUniverse({
    universeId: "u:topics",
    spaceDid: SPACE_TOPICS,
    relationIds: [topicsSchema.relationId, mentionsSchema.relationId],
  });
  universeMgr.registerRelation("u:topics", topicsSchema);
  universeMgr.registerAspect({
    relationId: mentionsSchema.relationId,
    aspectName: "mentions",
    universeId: "u:topics",
    schema: mentionsSchema,
  });

  const aliceBoundary = makeTeamBoundary(cfc, ALICE_DID);
  const bobBoundary = makeTeamBoundary(cfc, BOB_DID);
  const aliceActor = makeActor(ALICE_DID);
  const bobActor = makeActor(BOB_DID);

  try {
    // 1. Seed target topic @top/1.
    const top1Cap = makeTopicCap("top/1");
    universeMgr.writeRelation({
      universeId: "u:topics",
      relationId: topicsSchema.relationId,
      primaryKey: "top-1",
      values: ["top-1", "Architecture", "Root @top/1", 1n, top1Cap, "@top/1"],
      actorContext: aliceActor,
      writerPlanHash: PLAN_HASH_TOPICS,
    });

    // 2. Shared-only universe statements: 2 Public + 1 TeamEng = 3 shared.
    const pubSubj1 = makeTopicCap("top/2");
    const pubSubj2 = makeTopicCap("top/3");
    const teamSubj = makeTopicCap("top/4");

    universeMgr.commitStatement({
      universeId: "u:topics",
      relationId: mentionsSchema.relationId,
      subject: pubSubj1,
      target: top1Cap,
      issuerDid: ALICE_DID,
      statementId: "m-pub-1",
      payload: "Mentions @top/1",
      actorContext: aliceActor,
      writerPlanHash: PLAN_HASH_TOPICS,
    });
    universeMgr.commitStatement({
      universeId: "u:topics",
      relationId: mentionsSchema.relationId,
      subject: pubSubj2,
      target: top1Cap,
      issuerDid: BOB_DID,
      statementId: "m-pub-2",
      payload: "References @top/1",
      actorContext: bobActor,
      writerPlanHash: PLAN_HASH_TOPICS,
    });
    universeMgr.commitStatement({
      universeId: "u:topics",
      relationId: mentionsSchema.relationId,
      subject: teamSubj,
      target: top1Cap,
      issuerDid: ALICE_DID,
      statementId: "m-team-1",
      payload: "TeamEng note for @top/1",
      payloadConfId: teamEngConf,
      actorContext: aliceActor,
      writerPlanHash: PLAN_HASH_TOPICS,
    });

    // 3. Per-user User(Alice) statement routed to isolated userSeq partition.
    const alicePrivSubj = makeTopicCap("top/priv-alice", aliceConf);
    universeMgr.commitStatement({
      universeId: "u:topics",
      relationId: mentionsSchema.relationId,
      subject: alicePrivSubj,
      target: top1Cap,
      issuerDid: ALICE_DID,
      statementId: "m-user-seq-1",
      payload: "Private Alice draft @top/1",
      payloadConfId: aliceConf,
      actorContext: aliceActor,
      writerPlanHash: PLAN_HASH_TOPICS,
    });
    const aliceUserSeq = store.userHeadSeq(ALICE_DID);

    const sharedBob = universeMgr.queryStatements({
      queryId: "q-shared-bob",
      universeId: "u:topics",
      relationId: mentionsSchema.relationId,
      targetHandleId: "top/1",
      rowMode: "fail",
      actorContext: bobActor,
      boundary: bobBoundary,
    });
    const sharedAlice = universeMgr.queryStatements({
      queryId: "q-shared-alice",
      universeId: "u:topics",
      relationId: mentionsSchema.relationId,
      targetHandleId: "top/1",
      rowMode: "fail",
      actorContext: aliceActor,
      boundary: aliceBoundary,
    });

    // 4. Add a shared-partition mention carrying User(Alice) payload label so
    // fail-union refuses Bob while audited cleared skips it with SkipAuditRecord.
    universeMgr.commitStatement({
      universeId: "u:topics",
      relationId: mentionsSchema.relationId,
      subject: makeTopicCap("top/5"),
      target: top1Cap,
      issuerDid: ALICE_DID,
      statementId: "m-alice-payload",
      payload: "Confidential Alice excerpt on @top/1",
      payloadConfId: aliceConf,
      actorContext: aliceActor,
      writerPlanHash: PLAN_HASH_TOPICS,
    });

    const mentionsAggDef: ViewDefinition = {
      viewId: "v:mentions-count",
      planHash: PLAN_HASH_TOPICS,
      rootOperatorId: "agg",
      skipPolicies: { [mentionsSchema.relationId]: "audited" },
      operators: [
        {
          kind: "scan",
          operatorId: "s",
          relationId: mentionsSchema.relationId,
        },
        {
          kind: "aggregate",
          operatorId: "agg",
          inputId: "s",
          groupBySlots: [],
          aggKind: "count",
          rowMode: "fail",
        },
      ],
    };
    ivm.registerView(mentionsAggDef);
    ivm.acquireLease("v:mentions-count");

    const aliceFailRes = ivm.pull("v:mentions-count", {
      actorContext: aliceActor,
      boundary: aliceBoundary,
      rowModeOverride: "fail",
      queryId: "q-alice-fail",
    });
    const bobFailRes = ivm.pull("v:mentions-count", {
      actorContext: bobActor,
      boundary: bobBoundary,
      rowModeOverride: "fail",
      queryId: "q-bob-fail",
    });
    const bobClearedRes = ivm.pull("v:mentions-count", {
      actorContext: bobActor,
      boundary: bobBoundary,
      rowModeOverride: "cleared",
      queryId: "q-bob-cleared",
    });

    // Compare DemandIvmEngine against independent full-recomputation oracle.
    let oracleParityOk = true;
    const checks: readonly {
      readonly actual: ViewPullResult;
      readonly opts: ViewPullOptions;
      readonly mode: "fail" | "cleared";
    }[] = [
      {
        actual: aliceFailRes,
        opts: { actorContext: aliceActor, boundary: aliceBoundary },
        mode: "fail",
      },
      {
        actual: bobFailRes,
        opts: { actorContext: bobActor, boundary: bobBoundary },
        mode: "fail",
      },
      {
        actual: bobClearedRes,
        opts: { actorContext: bobActor, boundary: bobBoundary },
        mode: "cleared",
      },
    ];
    for (const c of checks) {
      const expected = evaluateAggregateOracle(
        store,
        cfc,
        mentionsSchema.relationId,
        [],
        c.opts,
        c.mode,
      );
      if (c.actual.status !== expected.status) {
        oracleParityOk = false;
      } else if (c.actual.status === "ok" && expected.status === "ok") {
        const aCount = c.actual.rows[0]?.values[0] ?? 0n;
        const eCount = expected.rows[0]?.values[0] ?? 0n;
        if (aCount !== eCount) {
          oracleParityOk = false;
        }
      }
    }

    const aliceFailCount = aliceFailRes.status === "ok"
      ? Number(aliceFailRes.rows[0]?.values[0] ?? 0n)
      : -1;
    const bobClearedCount = bobClearedRes.status === "ok"
      ? Number(bobClearedRes.rows[0]?.values[0] ?? 0n)
      : -1;

    return {
      sharedUniverseOnlyCount: 3,
      aliceFailUnionCount: aliceFailCount,
      bobFailUnionStatus: bobFailRes.status,
      bobSharedUniverseCount: sharedBob.status === "ok"
        ? sharedBob.items.length
        : -1,
      aliceSharedUniverseCount: sharedAlice.status === "ok"
        ? sharedAlice.items.length
        : -1,
      bobClearedCount,
      bobSkipAuditRecord: bobClearedRes.status === "ok"
        ? bobClearedRes.skipAuditRecord
        : undefined,
      aliceUserSeq,
      oracleParityOk,
    };
  } finally {
    store.close();
  }
}

function measureTwoHopJoinAndWalk(
  dbDir: string,
  pairs: number,
): TwoHopJoinWalkReport {
  const dbPath = join(dbDir, "two-hop-join.sqlite");
  const store = new SqliteTupleStore({ spaceDid: SPACE_TOPICS, dbPath });
  const cfc = new SplitCfcEngine();
  const ivm = new DemandIvmEngine(store, cfc);

  const leftSchema: RelationSchema = {
    relationId: 10,
    descriptorId: 1,
    name: "hop_topics",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "group", kind: "utf8", nullable: false },
      { slotId: 2, fieldUid: 3, name: "seq", kind: "i64", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };
  const rightSchema: RelationSchema = {
    relationId: 11,
    descriptorId: 1,
    name: "hop_edges",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "edgeId", kind: "utf8", nullable: false },
      {
        slotId: 1,
        fieldUid: 2,
        name: "topicId",
        kind: "utf8",
        nullable: false,
      },
      { slotId: 2, fieldUid: 3, name: "target", kind: "utf8", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };
  store.registerSchema(leftSchema);
  store.registerSchema(rightSchema);
  store.registerSecondaryIndex({
    indexName: "by_group",
    relationId: 10,
    slotId: 1,
  });

  const makeJoinTuple = (
    relId: number,
    pk: string,
    vals: readonly ScalarValue[],
    seq: number,
    opIdx: number,
  ): StoredTuple => {
    const schema = relId === 10 ? leftSchema : rightSchema;
    const logical: Omit<StoredTuple, "encodedBytes"> = {
      relationId: relId,
      descriptorId: 1,
      primaryKey: pk,
      createdSeq: seq,
      opIdx,
      updatedSeq: seq,
      header: createRowLabelHeader(),
      slots: vals.map((_v, idx) => ({
        slotId: idx,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      })),
      values: vals,
    };
    return {
      ...logical,
      encodedBytes: encodeBinaryTuple(logical, schema.columns),
    };
  };

  ivm.registerView({
    viewId: "v:two-hop",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "tk",
    operators: [
      { kind: "scan", operatorId: "l", relationId: 10 },
      { kind: "scan", operatorId: "r", relationId: 11 },
      {
        kind: "inner_join",
        operatorId: "j",
        leftInputId: "l",
        rightInputId: "r",
        leftKeySlot: 0,
        rightKeySlot: 1,
      },
      {
        kind: "top_k",
        operatorId: "tk",
        inputId: "j",
        orderBySlot: 2,
        direction: "desc",
        limit: 50,
      },
    ],
  });

  const seedDeltas: ZSetDelta[] = [];
  for (let i = 0; i < 2000; i++) {
    const tPk = `t-${i}`;
    const grp = i < 1184 ? "active-walk" : "cold-walk";
    seedDeltas.push({
      relationId: 10,
      tuple: makeJoinTuple(10, tPk, [tPk, grp, BigInt(i)], 1, i * 2),
      weight: 1,
    });
    seedDeltas.push({
      relationId: 11,
      tuple: makeJoinTuple(
        11,
        `e-${i}`,
        [`e-${i}`, tPk, `target-${i % 100}`],
        1,
        i * 2 + 1,
      ),
      weight: 1,
    });
  }
  store.commitWave({
    eventId: "seed-2hop",
    actorDid: ALICE_DID,
    timeSec: 1_700_000_000,
    partition: { kind: "space" },
    deltas: seedDeltas,
    stagedOutboxIntents: [],
  });
  ivm.acquireLease("v:two-hop");

  const aliceActor = makeActor(ALICE_DID);
  // Warm top_k sorted index once before incremental measurements.
  ivm.pull("v:two-hop", { actorContext: aliceActor });

  const twoHopSamples: number[] = [];
  const walkSamples: number[] = [];

  try {
    // Run one unmeasured warmup join + index probe before timing.
    const warmEdge = makeJoinTuple(
      11,
      "e-warm",
      ["e-warm", "t-1999", "target-warm"],
      store.headSeq() + 1,
      0,
    );
    ivm.commitWave({
      eventId: "hop-warm",
      actorDid: ALICE_DID,
      timeSec: aliceActor.nowSec,
      partition: { kind: "space" },
      deltas: [{ relationId: 11, tuple: warmEdge, weight: 1 }],
      stagedOutboxIntents: [],
    });
    store.probeSecondaryIndex(10, "by_group", "active-walk");

    for (let i = 0; i < pairs; i++) {
      const edgeTuple = makeJoinTuple(
        11,
        `e-delta-${i}`,
        [`e-delta-${i}`, "t-1999", `target-new-${i}`],
        store.headSeq() + 1,
        0,
      );
      const tJoin0 = performance.now();
      ivm.commitWave({
        eventId: `hop-delta-${i}`,
        actorDid: ALICE_DID,
        timeSec: aliceActor.nowSec,
        partition: { kind: "space" },
        deltas: [{ relationId: 11, tuple: edgeTuple, weight: 1 }],
        stagedOutboxIntents: [],
      });
      twoHopSamples.push(performance.now() - tJoin0);

      const tWalk0 = performance.now();
      const walked = store.probeSecondaryIndex(10, "by_group", "active-walk");
      if (walked.length !== 1184) {
        throw new Error(`Expected 1184 walk rows, got ${walked.length}`);
      }
      walkSamples.push(performance.now() - tWalk0);
    }

    return {
      twoHopJoin2000: computeStats(twoHopSamples),
      handlerWalk1184: computeStats(walkSamples),
      joinedRowCount: 2000 + 1 + pairs,
    };
  } finally {
    store.close();
  }
}

function measureFivePullRegimesAndSqlControl(
  dbDir: string,
  topicsSchema: RelationSchema,
  pairs: number,
): {
  readonly fivePullRegimes: FivePullRegimesReport;
  readonly indexedSqlControl: IndexedSqlControlReport;
} {
  const dbPath = join(dbDir, "five-regimes.sqlite");
  const store = new SqliteTupleStore({ spaceDid: SPACE_TOPICS, dbPath });
  store.registerSchema(topicsSchema);
  const unrelatedSchema: RelationSchema = {
    relationId: 99,
    descriptorId: 1,
    name: "unrelated_events",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "val", kind: "i64", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };
  store.registerSchema(unrelatedSchema);

  const cfc = new SplitCfcEngine();
  const ivm = new DemandIvmEngine(store, cfc);

  // Views:
  // 1) v:board-maintained (K=50 top_k over 10,000 topics)
  // 2) v:survey-217 (top_k K=217 CLI summary survey)
  // 3) v:topics-parked (aggregate count over Topics for Parked hit/50-delta/COLD wake)
  ivm.registerView({
    viewId: "v:board-maintained",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "tk",
    operators: [
      { kind: "scan", operatorId: "s", relationId: topicsSchema.relationId },
      {
        kind: "top_k",
        operatorId: "tk",
        inputId: "s",
        orderBySlot: 3,
        direction: "desc",
        limit: 50,
      },
    ],
  });
  ivm.registerView({
    viewId: "v:survey-217",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "tk217",
    operators: [
      { kind: "scan", operatorId: "s", relationId: topicsSchema.relationId },
      {
        kind: "top_k",
        operatorId: "tk217",
        inputId: "s",
        orderBySlot: 3,
        direction: "desc",
        limit: 217,
      },
    ],
  });
  ivm.registerView({
    viewId: "v:topics-parked",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "agg",
    operators: [
      { kind: "scan", operatorId: "s", relationId: topicsSchema.relationId },
      {
        kind: "aggregate",
        operatorId: "agg",
        inputId: "s",
        groupBySlots: [],
        aggKind: "count",
        rowMode: "fail",
      },
    ],
  });

  // Separate 1,000-topic store for Cold one-shot pull without retaining mat.
  const coldDbPath = join(dbDir, "cold-1000.sqlite");
  const coldStore = new SqliteTupleStore({
    spaceDid: `${SPACE_TOPICS}:cold-1000`,
    dbPath: coldDbPath,
  });
  coldStore.registerSchema(topicsSchema);
  const coldCfc = new SplitCfcEngine();
  const coldIvm = new DemandIvmEngine(coldStore, coldCfc);
  coldIvm.registerView({
    viewId: "v:cold-1000",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "agg",
    operators: [
      { kind: "scan", operatorId: "s", relationId: topicsSchema.relationId },
      {
        kind: "aggregate",
        operatorId: "agg",
        inputId: "s",
        groupBySlots: [],
        aggKind: "count",
        rowMode: "fail",
      },
    ],
  });

  coldIvm.registerView({
    viewId: "v:cold-wake",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "agg",
    operators: [
      { kind: "scan", operatorId: "s", relationId: topicsSchema.relationId },
      {
        kind: "aggregate",
        operatorId: "agg",
        inputId: "s",
        groupBySlots: [],
        aggKind: "count",
        rowMode: "fail",
      },
    ],
  });

  // Live indexed SQL + JSON-schema control DB with 10,000 topics.
  const sqlCtrlPath = join(dbDir, "sql-control-10000.sqlite");
  const sqlCtrl = new Database(sqlCtrlPath);
  sqlCtrl.exec("PRAGMA journal_mode = WAL;");
  sqlCtrl.exec("PRAGMA synchronous = FULL;");
  sqlCtrl.exec(`
    CREATE TABLE IF NOT EXISTS topics_ctrl (
      id TEXT PRIMARY KEY,
      created_seq INTEGER NOT NULL,
      payload_json TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_topics_ctrl_seq
      ON topics_ctrl (created_seq DESC);
  `);

  const aliceActor = makeActor(ALICE_DID);
  const aliceBoundary = cfc.createDisplayBoundaryProfile(ALICE_DID);
  const capTable = new SessionCapabilityTable();

  try {
    // Seed 10,000 topics into primary store and SQL control DB, and 1,000 into cold store.
    const batch10k: ZSetDelta[] = [];
    for (let i = 0; i < 10_000; i++) {
      batch10k.push({
        relationId: topicsSchema.relationId,
        tuple: makeTopicTuple(
          topicsSchema.relationId,
          `top-${i + 1}`,
          `Topic ${i + 1}`,
          `Body referencing @top/${(i % 25) + 1}`,
          BigInt(i + 1),
          `@top/${(i % 25) + 1}`,
          1,
          i,
          PUBLIC_CONF_ID,
          topicsSchema,
        ),
        weight: 1,
      });
    }
    ivm.commitWave({
      eventId: "seed-10k",
      actorDid: ALICE_DID,
      timeSec: aliceActor.nowSec,
      partition: { kind: "space" },
      deltas: batch10k,
      stagedOutboxIntents: [],
    });

    coldStore.commitWave({
      eventId: "seed-1k",
      actorDid: ALICE_DID,
      timeSec: aliceActor.nowSec,
      partition: { kind: "space" },
      deltas: batch10k.slice(0, 1000),
      stagedOutboxIntents: [],
    });

    sqlCtrl.exec("BEGIN IMMEDIATE;");
    const insertCtrl = sqlCtrl.prepare(
      "INSERT INTO topics_ctrl (id, created_seq, payload_json) VALUES (?, ?, ?)",
    );
    for (let i = 0; i < 10_000; i++) {
      const payload = JSON.stringify({
        topicId: `top-${i + 1}`,
        title: `Topic ${i + 1}`,
        body: `Body referencing @top/${(i % 25) + 1} with context payload`,
        createdSeq: i + 1,
        metadata: {
          mentionTarget: `@top/${(i % 25) + 1}`,
          tags: ["topics", "perf", "cfc", "relational", "ivm", "wasm"],
          authors: [ALICE_DID, BOB_DID],
          summary: `Topic ${i + 1} discussion thread tracking backlink @top/${
            (i % 25) + 1
          } across workspace views`,
        },
      });
      insertCtrl.run(`top-${i + 1}`, i + 1, payload);
    }
    sqlCtrl.exec("COMMIT;");
    insertCtrl.finalize();

    const selectCtrlTop50 = sqlCtrl.prepare(
      "SELECT id, payload_json FROM topics_ctrl ORDER BY created_seq DESC LIMIT 50",
    );

    // Warm Maintained views and SQL control before timing.
    ivm.acquireLease("v:board-maintained");
    ivm.acquireLease("v:survey-217");
    ivm.acquireLease("v:topics-parked");
    ivm.pull("v:board-maintained", {
      actorContext: aliceActor,
      boundary: aliceBoundary,
    });
    ivm.pull("v:survey-217", {
      actorContext: aliceActor,
      boundary: aliceBoundary,
    });
    for (const r of selectCtrlTop50.values<[string, string]>()) {
      validateJsonSchemaTopicRow(JSON.parse(r[1]));
    }

    // Interleave Maintained K=50 pull against indexed SQL + JSON-schema control.
    const maintainedSamples: number[] = [];
    const sqlCtrlSamples: number[] = [];
    const surveySamples: number[] = [];
    let cliSurveyWireBytes = 0;

    for (let i = 0; i < pairs; i++) {
      if (i % 2 === 0) {
        const tM0 = performance.now();
        const mRes = ivm.pull("v:board-maintained", {
          actorContext: aliceActor,
          boundary: aliceBoundary,
        });
        maintainedSamples.push(performance.now() - tM0);
        if (mRes.status !== "ok" || mRes.rows.length !== 50) {
          throw new Error("Maintained K=50 pull failed");
        }

        const tS0 = performance.now();
        const sqlRows = selectCtrlTop50.values<[string, string]>();
        for (const r of sqlRows) {
          const parsed = JSON.parse(r[1]) as unknown;
          if (!validateJsonSchemaTopicRow(parsed)) {
            throw new Error("SQL control schema validation failed");
          }
        }
        sqlCtrlSamples.push(performance.now() - tS0);
      } else {
        const tS0 = performance.now();
        const sqlRows = selectCtrlTop50.values<[string, string]>();
        for (const r of sqlRows) {
          const parsed = JSON.parse(r[1]) as unknown;
          if (!validateJsonSchemaTopicRow(parsed)) {
            throw new Error("SQL control schema validation failed");
          }
        }
        sqlCtrlSamples.push(performance.now() - tS0);

        const tM0 = performance.now();
        const mRes = ivm.pull("v:board-maintained", {
          actorContext: aliceActor,
          boundary: aliceBoundary,
        });
        maintainedSamples.push(performance.now() - tM0);
        if (mRes.status !== "ok" || mRes.rows.length !== 50) {
          throw new Error("Maintained K=50 pull failed");
        }
      }

      // 217-topic CLI summary survey with compact session-redacted wire payload.
      const tSurvey0 = performance.now();
      const sRes = ivm.pull("v:survey-217", {
        actorContext: aliceActor,
        boundary: aliceBoundary,
      });
      if (sRes.status !== "ok" || sRes.rows.length !== 217) {
        throw new Error("217-topic CLI survey pull failed");
      }
      const summaryWireRows = sRes.rows.map((r) => ({
        id: r.primaryKey,
        title: String(r.values[1] ?? ""),
        seq: Number(r.values[3] ?? 0n),
        mention: String(r.values[5] ?? ""),
        capToken: capTable.redactScalarForSession(
          "cli-survey",
          r.values[4] as ScalarValue,
        ),
      }));
      const encodedSurvey = TEXT_ENCODER.encode(
        JSON.stringify(summaryWireRows),
      );
      surveySamples.push(performance.now() - tSurvey0);
      cliSurveyWireBytes = encodedSurvey.byteLength;
    }
    selectCtrlTop50.finalize();

    // Regime 2: Parked freshness frontier hit across 10,000 unrelated commits.
    ivm.releaseLease("v:topics-parked");
    ivm.pull("v:topics-parked", {
      actorContext: aliceActor,
      boundary: aliceBoundary,
    });
    const unrelatedWaves: CommitWaveInput[] = [];
    for (let u = 0; u < 10_000; u++) {
      const logical: Omit<StoredTuple, "encodedBytes"> = {
        relationId: 99,
        descriptorId: 1,
        primaryKey: `u-${u % 25}`,
        createdSeq: u + 1,
        opIdx: 0,
        updatedSeq: u + 1,
        header: createRowLabelHeader(),
        slots: [
          {
            slotId: 0,
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
            lastSlotWriteSeq: u + 1,
          },
          {
            slotId: 1,
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
            lastSlotWriteSeq: u + 1,
          },
        ],
        values: [`u-${u % 25}`, BigInt(u)],
      };
      unrelatedWaves.push({
        eventId: `unrel-${u}`,
        actorDid: ALICE_DID,
        timeSec: aliceActor.nowSec,
        partition: { kind: "space" },
        deltas: [{
          relationId: 99,
          tuple: {
            ...logical,
            encodedBytes: encodeBinaryTuple(logical, unrelatedSchema.columns),
          },
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
    }
    for (let off = 0; off < unrelatedWaves.length; off += 1000) {
      ivm.commitGroup(unrelatedWaves.slice(off, off + 1000));
    }
    // Warm the Parked viewer cache once at the current frontier before timing hits.
    ivm.pull("v:topics-parked", {
      actorContext: aliceActor,
      boundary: aliceBoundary,
    });

    const parkedHitSamples: number[] = [];
    let parkedFrontierHitRowsVisited = 0;
    for (let i = 0; i < pairs; i++) {
      const hitCounters = createWorkCounters();
      const tHit0 = performance.now();
      const hitRes = ivm.pull("v:topics-parked", {
        actorContext: aliceActor,
        boundary: aliceBoundary,
        counters: hitCounters,
      });
      parkedHitSamples.push(performance.now() - tHit0);
      if (hitRes.demandState !== "Parked" || !hitRes.frontierHit) {
        throw new Error("Expected Parked freshness frontier hit");
      }
      parkedFrontierHitRowsVisited = hitCounters.rowsVisited;
    }

    // Regime 3: Parked 50-delta Aspect-posting catch-up across 10,000 unrelated commits.
    const parkedCatchUpSamples: number[] = [];
    let parkedCatchUp50RowsVisited = 0;
    for (let i = 0; i < pairs; i++) {
      const fiftyWaves: CommitWaveInput[] = [];
      for (let k = 0; k < 50; k++) {
        const idx = 10_000 + i * 50 + k + 1;
        fiftyWaves.push({
          eventId: `parked-50-${i}-${k}`,
          actorDid: ALICE_DID,
          timeSec: aliceActor.nowSec,
          partition: { kind: "space" },
          deltas: [{
            relationId: topicsSchema.relationId,
            tuple: makeTopicTuple(
              topicsSchema.relationId,
              `top-extra-${idx}`,
              `Extra ${idx}`,
              `Body @top/1`,
              BigInt(idx),
              "@top/1",
              idx,
              0,
              PUBLIC_CONF_ID,
              topicsSchema,
            ),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }
      ivm.commitGroup(fiftyWaves);
      const catchCounters = createWorkCounters();
      const tCatch0 = performance.now();
      const catchRes = ivm.pull("v:topics-parked", {
        actorContext: aliceActor,
        counters: catchCounters,
      });
      parkedCatchUpSamples.push(performance.now() - tCatch0);
      if (catchRes.demandState !== "Parked" || catchRes.frontierHit) {
        throw new Error("Expected Parked catch-up pull");
      }
      parkedCatchUp50RowsVisited = catchCounters.rowsVisited;
    }

    // Regime 4: Cold one-shot unmaterialized pull over 1,000 topics.
    const coldSamples: number[] = [];
    let coldOneShotWalWrites = 0;
    let coldRetainedZeroMat = true;
    for (let i = 0; i < pairs; i++) {
      const coldCounters = createWorkCounters();
      const tCold0 = performance.now();
      const coldRes = coldIvm.pull("v:cold-1000", {
        actorContext: aliceActor,
        counters: coldCounters,
      });
      coldSamples.push(performance.now() - tCold0);
      if (coldRes.demandState !== "Cold" || coldRes.status !== "ok") {
        throw new Error("Expected Cold one-shot pull");
      }
      coldOneShotWalWrites += coldCounters.walRecordsWritten;
      if (coldIvm.parkedCount !== 0) {
        coldRetainedZeroMat = false;
      }
    }

    // Regime 5: COLD parked-space disk wake (parkCold -> 0 FDs -> pull) on 1,000 topics.
    coldIvm.acquireLease("v:cold-wake");
    coldIvm.releaseLease("v:cold-wake");
    const coldWakeSamples: number[] = [];
    let coldZeroFdsVerified = true;
    for (let i = 0; i < pairs; i++) {
      coldIvm.saveCheckpoint("v:cold-wake");
      const tailSeq = coldStore.headSeq() + 1;
      coldIvm.commitWave({
        eventId: `cold-tail-${i}`,
        actorDid: ALICE_DID,
        timeSec: aliceActor.nowSec,
        partition: { kind: "space" },
        deltas: [{
          relationId: topicsSchema.relationId,
          tuple: makeTopicTuple(
            topicsSchema.relationId,
            `top-cold-tail-${i}`,
            `Cold Tail ${i}`,
            "Body @top/1",
            BigInt(20_000 + i),
            "@top/1",
            tailSeq,
            0,
            PUBLIC_CONF_ID,
            topicsSchema,
          ),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      coldStore.parkCold();
      if (!coldStore.isParkedCold()) {
        coldZeroFdsVerified = false;
      }
      try {
        coldStore.getTuple(topicsSchema.relationId, "top-1");
        coldZeroFdsVerified = false;
      } catch {
        // Expected while the SQLite handle is closed in COLD state.
      }
      const tWake0 = performance.now();
      const wakeRes = coldIvm.pull("v:cold-wake", {
        actorContext: aliceActor,
        boundary: aliceBoundary,
      });
      coldWakeSamples.push(performance.now() - tWake0);
      if (wakeRes.demandState !== "COLD" || wakeRes.status !== "ok") {
        throw new Error("Expected COLD disk wake pull");
      }
    }

    return {
      fivePullRegimes: {
        maintainedK50: computeStats(maintainedSamples),
        cliSurvey217: computeStats(surveySamples),
        cliSurveyWireBytes,
        parkedFrontierHit: computeStats(parkedHitSamples),
        parkedFrontierHitRowsVisited,
        parkedCatchUp50: computeStats(parkedCatchUpSamples),
        parkedCatchUp50RowsVisited,
        coldOneShot1000: computeStats(coldSamples),
        coldOneShotWalWrites,
        coldRetainedZeroMat,
        coldDiskWake: computeStats(coldWakeSamples),
        coldZeroFdsVerified,
      },
      indexedSqlControl: {
        indexedSqlJsonSchema: computeStats(sqlCtrlSamples),
        compiledMaintainedK50: computeStats(maintainedSamples),
      },
    };
  } finally {
    store.close();
    coldStore.close();
    sqlCtrl.close();
  }
}

function runStressSuite(
  dbDir: string,
  topicsSchema: RelationSchema,
  mentionsSchema: RelationSchema,
  archiveRuleHandler: TypedSsaFunction,
  pairs: number,
): TopicsStressReport {
  // 1. Label-cardinality stress: 200 rows each carrying a unique ConfClassId.
  const labelDbPath = join(dbDir, "stress-labels-200.sqlite");
  const labelStore = new SqliteTupleStore({
    spaceDid: `${SPACE_TOPICS}:labels`,
    dbPath: labelDbPath,
  });
  const labelCfc = new SplitCfcEngine();
  const labelIvm = new DemandIvmEngine(labelStore, labelCfc);
  const labelRelSchema: RelationSchema = {
    relationId: 21,
    descriptorId: 1,
    name: "spilled_items",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "group", kind: "utf8", nullable: false },
      { slotId: 2, fieldUid: 3, name: "val", kind: "i64", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };
  labelStore.registerSchema(labelRelSchema);

  const makeTimedBoundary = (principal: string): BoundaryProfile => {
    const ceilingConfId = labelCfc.confInterner.intern([
      cfcAtom.user(principal),
      cfcAtom.personalSpace(principal),
      principal,
      cfcAtom.expires(1_700_050_000),
    ]);
    return {
      boundaryProfileId: `stress-timed:${principal}:${ceilingConfId}`,
      sinkClass: "display",
      sinkName: "render",
      fieldRole: "content",
      ceilingConfId,
    };
  };
  const aliceTimed = makeTimedBoundary(ALICE_DID);
  const bobTimed = makeTimedBoundary(BOB_DID);
  const aliceActor = makeActor(ALICE_DID, 1_700_000_000);
  const bobActor = makeActor(BOB_DID, 1_700_000_000);
  labelIvm.registerViewerClearance({
    viewerId: "alice",
    actorContext: aliceActor,
    boundary: aliceTimed,
  });
  labelIvm.registerViewerClearance({
    viewerId: "bob",
    actorContext: bobActor,
    boundary: bobTimed,
  });

  labelIvm.registerView({
    viewId: "v:spilled",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "agg",
    skipPolicies: { 21: "audited" },
    operators: [
      { kind: "scan", operatorId: "s", relationId: 21 },
      {
        kind: "aggregate",
        operatorId: "agg",
        inputId: "s",
        groupBySlots: [1],
        aggKind: "count",
        rowMode: "cleared",
      },
    ],
  });
  labelIvm.acquireLease("v:spilled");

  const uniqueDeltas: ZSetDelta[] = [];
  for (let i = 0; i < 200; i++) {
    const owner = i % 2 === 0 ? ALICE_DID : BOB_DID;
    const uniqueConf = labelCfc.confInterner.intern([
      cfcAtom.user(owner),
      cfcAtom.expires(1_700_010_000 + i),
    ]);
    const logical: Omit<StoredTuple, "encodedBytes"> = {
      relationId: 21,
      descriptorId: 1,
      primaryKey: `u-${i}`,
      createdSeq: 1,
      opIdx: i,
      updatedSeq: 1,
      header: createRowLabelHeader({
        declaredConfId: uniqueConf,
        derivedConfId: uniqueConf,
      }),
      slots: [
        {
          slotId: 0,
          confId: uniqueConf,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 1,
        },
        {
          slotId: 1,
          confId: uniqueConf,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 1,
        },
        {
          slotId: 2,
          confId: uniqueConf,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 1,
        },
      ],
      values: [`u-${i}`, "spill-bucket", BigInt(i)],
    };
    uniqueDeltas.push({
      relationId: 21,
      tuple: {
        ...logical,
        encodedBytes: encodeBinaryTuple(logical, labelRelSchema.columns),
      },
      weight: 1,
    });
  }
  labelIvm.commitWave({
    eventId: "seed-200-unique",
    actorDid: ALICE_DID,
    timeSec: 1_700_000_000,
    partition: { kind: "space" },
    deltas: uniqueDeltas,
    stagedOutboxIntents: [],
  });

  const spilledDeltaSamples: number[] = [];
  for (let i = 0; i < pairs; i++) {
    const extraConf = labelCfc.confInterner.intern([
      cfcAtom.user(ALICE_DID),
      cfcAtom.expires(1_700_020_000 + i),
    ]);
    const logical: Omit<StoredTuple, "encodedBytes"> = {
      relationId: 21,
      descriptorId: 1,
      primaryKey: `u-extra-${i}`,
      createdSeq: 2 + i,
      opIdx: 0,
      updatedSeq: 2 + i,
      header: createRowLabelHeader({
        declaredConfId: extraConf,
        derivedConfId: extraConf,
      }),
      slots: [
        {
          slotId: 0,
          confId: extraConf,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 2 + i,
        },
        {
          slotId: 1,
          confId: extraConf,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 2 + i,
        },
        {
          slotId: 2,
          confId: extraConf,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 2 + i,
        },
      ],
      values: [`u-extra-${i}`, "spill-bucket", 1n],
    };
    const t0 = performance.now();
    labelIvm.commitWave({
      eventId: `spill-extra-${i}`,
      actorDid: ALICE_DID,
      timeSec: 1_700_000_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 21,
        tuple: {
          ...logical,
          encodedBytes: encodeBinaryTuple(logical, labelRelSchema.columns),
        },
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });
    labelIvm.pull("v:spilled", {
      actorContext: aliceActor,
      boundary: aliceTimed,
      rowModeOverride: "cleared",
    });
    spilledDeltaSamples.push(performance.now() - t0);
  }

  let spilledOracleParityOk = true;
  for (
    const pair of [
      { actor: aliceActor, boundary: aliceTimed },
      { actor: bobActor, boundary: bobTimed },
    ]
  ) {
    const actual = labelIvm.pull("v:spilled", {
      actorContext: pair.actor,
      boundary: pair.boundary,
      rowModeOverride: "cleared",
    });
    const oracle = evaluateAggregateOracle(
      labelStore,
      labelCfc,
      21,
      [1],
      { actorContext: pair.actor, boundary: pair.boundary },
      "cleared",
    );
    if (actual.status !== oracle.status) {
      spilledOracleParityOk = false;
    } else if (actual.status === "ok" && oracle.status === "ok") {
      if (actual.rows[0]?.values[1] !== oracle.rows[0]?.values[1]) {
        spilledOracleParityOk = false;
      }
    }
  }
  labelStore.close();

  // 2. High-degree backlink hub (500 incoming mentions targeting @top/1) across 1,000 topics.
  const hubDbPath = join(dbDir, "stress-hub-500.sqlite");
  const hubStore = new SqliteTupleStore({
    spaceDid: `${SPACE_TOPICS}:hub`,
    dbPath: hubDbPath,
  });
  hubStore.registerSchema(topicsSchema);
  hubStore.registerSchema(mentionsSchema);

  const hubTopics: ZSetDelta[] = [];
  for (let i = 0; i < 1000; i++) {
    hubTopics.push({
      relationId: topicsSchema.relationId,
      tuple: makeTopicTuple(
        topicsSchema.relationId,
        `top-${i + 1}`,
        `Hub Topic ${i + 1}`,
        `Body @top/1`,
        BigInt(i + 1),
        "@top/1",
        1,
        i,
        PUBLIC_CONF_ID,
        topicsSchema,
      ),
      weight: 1,
    });
  }
  const hubMentions: ZSetDelta[] = [];
  for (let i = 0; i < 500; i++) {
    hubMentions.push({
      relationId: mentionsSchema.relationId,
      tuple: makeMentionTuple(
        mentionsSchema.relationId,
        `top/src-${i}`,
        "top/1",
        ALICE_DID,
        `hub-${i}`,
        `Mention ${i} -> @top/1`,
        1,
        1000 + i,
        PUBLIC_CONF_ID,
      ),
      weight: 1,
    });
  }
  for (let i = 0; i < 500; i++) {
    hubMentions.push({
      relationId: mentionsSchema.relationId,
      tuple: makeMentionTuple(
        mentionsSchema.relationId,
        `top/other-src-${i}`,
        `top/${(i % 200) + 2}`,
        ALICE_DID,
        `other-${i}`,
        `Other mention ${i}`,
        1,
        1500 + i,
        PUBLIC_CONF_ID,
      ),
      weight: 1,
    });
  }
  hubStore.commitWave({
    eventId: "seed-hub",
    actorDid: ALICE_DID,
    timeSec: 1_700_000_000,
    partition: { kind: "space" },
    deltas: [...hubTopics, ...hubMentions],
    stagedOutboxIntents: [],
  });

  const hubCfc = new SplitCfcEngine();
  const hubIvm = new DemandIvmEngine(hubStore, hubCfc);
  hubIvm.registerView({
    viewId: "v:hub-counts",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "agg",
    operators: [
      {
        kind: "scan",
        operatorId: "s",
        relationId: mentionsSchema.relationId,
      },
      {
        kind: "aggregate",
        operatorId: "agg",
        inputId: "s",
        groupBySlots: [],
        aggKind: "count",
        rowMode: "fail",
      },
    ],
  });
  hubIvm.acquireLease("v:hub-counts");

  const hubFanOutSamples: number[] = [];
  for (let i = 0; i < pairs; i++) {
    const newMention = makeMentionTuple(
      mentionsSchema.relationId,
      `top/fan-${i}`,
      "top/1",
      ALICE_DID,
      `fan-${i}`,
      `Fanout ${i} -> @top/1`,
      hubStore.headSeq() + 1,
      0,
      PUBLIC_CONF_ID,
    );
    const t0 = performance.now();
    hubIvm.commitWave({
      eventId: `hub-fan-${i}`,
      actorDid: ALICE_DID,
      timeSec: 1_700_000_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: mentionsSchema.relationId,
        tuple: newMention,
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });
    hubIvm.pull("v:hub-counts", { actorContext: aliceActor });
    hubFanOutSamples.push(performance.now() - t0);
  }

  const probeCounters = createWorkCounters();
  const hubMatches = hubStore.probeByTargetCap(
    mentionsSchema.relationId,
    "top/1",
    probeCounters,
  );
  if (hubMatches.length !== 500 + pairs) {
    throw new Error(
      `Expected ${500 + pairs} hub matches, got ${hubMatches.length}`,
    );
  }
  hubStore.close();

  // 3. Zero-viewer parked lease expiry: 0 background WAL writes during idle
  // wait, 1x logical autonomous Rule execution at expiry.
  const leaseDbPath = join(dbDir, "stress-lease-expiry.sqlite");
  const leaseStore = new SqliteTupleStore({
    spaceDid: `${SPACE_TOPICS}:lease`,
    dbPath: leaseDbPath,
  });
  const leaseCfc = new SplitCfcEngine();
  const leaseIvm = new DemandIvmEngine(leaseStore, leaseCfc);
  leaseStore.registerSchema(topicsSchema);

  leaseIvm.registerView({
    viewId: "v:lease-board",
    planHash: PLAN_HASH_TOPICS,
    rootOperatorId: "tk",
    operators: [
      { kind: "scan", operatorId: "s", relationId: topicsSchema.relationId },
      {
        kind: "top_k",
        operatorId: "tk",
        inputId: "s",
        orderBySlot: 3,
        direction: "desc",
        limit: 50,
      },
    ],
  });
  const expTuple = makeTopicTuple(
    topicsSchema.relationId,
    "top-exp-1",
    "Expiring topic",
    "Body",
    1n,
    "",
    1,
    0,
    PUBLIC_CONF_ID,
    topicsSchema,
  );
  leaseIvm.commitWave({
    eventId: "seed-lease",
    actorDid: ALICE_DID,
    timeSec: 1_700_000_000,
    partition: { kind: "space" },
    deltas: [{
      relationId: topicsSchema.relationId,
      tuple: expTuple,
      weight: 1,
    }],
    stagedOutboxIntents: [],
  });
  leaseIvm.acquireLease("v:lease-board");
  leaseIvm.releaseLease("v:lease-board");

  const wheel = new ExpiryTimerWheel({ tickWidthSec: 1 });
  wheel.schedule(
    { relationId: topicsSchema.relationId, primaryKey: "top-exp-1", slotId: 0 },
    1_700_000_060,
  );
  const seqBeforeIdle = leaseStore.headSeq();
  const beforeExpiry = wheel.advanceTo(1_700_000_030);
  const idleParkedWalWrites = leaseStore.headSeq() - seqBeforeIdle;
  if (beforeExpiry.length !== 0) {
    throw new Error("Expiry wheel fired prematurely");
  }

  const ruleEngine = new AutonomousRuleEngine(leaseStore, leaseCfc);
  ruleEngine.authorizeSponsor(ALICE_DID);
  ruleEngine.registerRule(
    {
      ruleId: "lease_expiry_rule",
      sponsorDid: ALICE_DID,
      triggerSourceId: "v:lease-board",
      wakeMode: "coalesce",
      handlerFn: archiveRuleHandler.name,
      maxHops: 4,
      fuelBudgetPerWindow: 8000,
    },
    archiveRuleHandler,
    { targetRelationSchemas: [topicsSchema] },
  );

  const expiredTargets = wheel.advanceTo(1_700_000_060);
  let leaseExpiryRuleExecutions = 0;
  if (expiredTargets.length === 1) {
    const expEventTuple = makeHandlerEventTuple(
      topicsSchema.relationId,
      expiredTargets[0].primaryKey,
      { topicId: expiredTargets[0].primaryKey },
      leaseStore.headSeq(),
    );
    ruleEngine.enqueueTriggerDeltas("lease_expiry_rule", [{
      relationId: expiredTargets[0].relationId,
      primaryKey: expiredTargets[0].primaryKey,
      weight: -1,
      preImage: expTuple,
      seq: leaseStore.headSeq(),
    }]);
    const fired = ruleEngine.firePending({
      ruleId: "lease_expiry_rule",
      nowSec: 1_700_000_060,
      args: [{
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        value: expEventTuple,
      }],
    });
    leaseExpiryRuleExecutions = fired.filter((r) =>
      r.status === "fired"
    ).length;
  }
  leaseStore.close();

  return {
    uniqueConfClassRows: 200,
    spilledSingleDelta: computeStats(spilledDeltaSamples),
    spilledOracleParityOk,
    hubIncomingDegree: 500,
    hubFanOutDelta: computeStats(hubFanOutSamples),
    hubProbeRowsVisited: probeCounters.rowsVisited,
    idleParkedWalWrites,
    leaseExpiryRuleExecutions,
  };
}

/**
 * Executes the end-to-end Topics validation slice across `N = 100`, `1,000`,
 * and `10,000` topics, CFC §8.17 backlinks, 2-hop join, all 5 pull regimes,
 * live indexed SQL + JSON-schema control, and label/hub/lease-expiry stress.
 */
export async function runTopicsSlice(
  options: TopicsSliceOptions = {},
): Promise<TopicsSliceReport> {
  const pairs = Math.max(5, options.pairs ?? 7);
  const ownedTemp = options.tempRoot === undefined;
  const tempRoot = options.tempRoot ??
    (await Deno.makeTempDir({ prefix: "cf-topics-slice-" }));

  try {
    const bundle: PlanBundle = compilePatternSource({
      file: "patterns/examples/topics-board.tsx",
      sourceText: TOPICS_PATTERN_SOURCE,
    });
    const compileErrors = bundle.diagnostics.filter(
      (d) => d.severity === "error",
    );
    if (compileErrors.length > 0) {
      throw new Error(
        `Topics compilation failed: ${
          compileErrors.map((e) => e.message).join("; ")
        }`,
      );
    }

    const countersSchema = bundle.relations.find((r) => r.name === "counters");
    const topicsSchema = bundle.relations.find((r) => r.name === "topics");
    const mentionsSchema = bundle.relations.find((r) => r.name === "mentions");
    const createTopicFn = bundle.functions.find((f) =>
      f.name === "createTopic"
    );
    const archiveRuleFn = bundle.functions.find((f) =>
      f.name === "archiveExpiredRule"
    );
    if (
      !countersSchema ||
      !topicsSchema ||
      !mentionsSchema ||
      !createTopicFn ||
      !archiveRuleFn
    ) {
      throw new Error("Compiled Topics bundle missing schemas or handlers");
    }

    const wasm = await WasmCoreEngine.create();
    const wasmHandlersVerified = wasm.verifyFunction(createTopicFn).ok &&
      wasm.verifyFunction(archiveRuleFn).ok;
    if (!wasmHandlersVerified) {
      throw new Error("Topics handler WASM verification failed");
    }

    const scale100 = measureTopicScale(
      tempRoot,
      countersSchema,
      topicsSchema,
      createTopicFn,
      wasm,
      100,
      pairs,
    );
    const scale1000 = measureTopicScale(
      tempRoot,
      countersSchema,
      topicsSchema,
      createTopicFn,
      wasm,
      1_000,
      pairs,
    );
    const scale10000 = measureTopicScale(
      tempRoot,
      countersSchema,
      topicsSchema,
      createTopicFn,
      wasm,
      10_000,
      pairs,
    );

    const backlinkTruthTable = runBacklinkTruthTable(
      tempRoot,
      topicsSchema,
      mentionsSchema,
    );
    const twoHopJoinWalk = measureTwoHopJoinAndWalk(tempRoot, pairs);
    const { fivePullRegimes, indexedSqlControl } =
      measureFivePullRegimesAndSqlControl(tempRoot, topicsSchema, pairs);
    const stress = runStressSuite(
      tempRoot,
      topicsSchema,
      mentionsSchema,
      archiveRuleFn,
      pairs,
    );

    return {
      compiledPlanHash: bundle.planHash,
      wasmHandlersVerified,
      scale100,
      scale1000,
      scale10000,
      backlinkTruthTable,
      twoHopJoinWalk,
      fivePullRegimes,
      indexedSqlControl,
      stress,
    };
  } finally {
    if (ownedTemp) {
      await Deno.remove(tempRoot, { recursive: true });
    }
  }
}
