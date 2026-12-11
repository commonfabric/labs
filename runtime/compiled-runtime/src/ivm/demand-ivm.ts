/**
 * Clearance-sound Tier-1 / Tier-2 Demand IVM engine (`DemandIvmEngine`),
 * implementing `O(|Δ_in| + |Δ_out|)` incremental operators, stateless MVCC
 * join probes, stratified exact `i64`/`Decimal128` accumulators with `> 64`-class
 * `EffectiveMask(u, Op)` spill, per-tuple `FuelExhausted` quarantine, CFC §8.17
 * two-viewer evaluation, all 5 server demand/pull regimes, Magic-Sets `0.2×`
 * key push-down promotion, and gap-free `pin-snapshot + log-cursor` handoff.
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { utf8Compare } from "@commonfabric/text/utf8";

import {
  type ActorContext,
  type BoundaryProfile,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import type {
  AggregateMeasureSpec,
  CommitWaveInput,
  CommitWaveResult,
  ConfClassId,
  ContentDigest,
  DemandState,
  FreshnessFrontier,
  GraphOperator,
  IntegRecordId,
  RelationId,
  RelationSchema,
  RowMode,
  ScalarValue,
  SeqNo,
  SkipPolicy,
  SlotId,
  StoredTuple,
  TupleSlotMeta,
  TupleStore,
  TypedSsaFunction,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import {
  ByteReader,
  ByteWriter,
  decodeBinaryTuple,
  encodeBinaryTuple,
  executeSsaFunctionReference,
  isCapabilityRef,
  isDecimal128Value,
  verifySsaFunctionReference,
  type VmExecutionInput,
  type VmLatticeConfig,
  type VmSidecarValue,
  type WasmCoreEngine,
} from "../vm/mod.ts";

import {
  type AcceptScopeConfig,
  InMemoryTupleStore,
  matchesAcceptScope,
  type Provenanced,
  type SkipAuditRecord,
} from "./statements.ts";

const MAX_DIRECT_STRATA = 64;
const MAGIC_SETS_PROMOTE_RATIO = 0.2;

/** Native predicate callback accepted for `filter` operators. */
export type NativePredicateFn = (tuple: StoredTuple) => boolean;

/** Native projection callback accepted for `map_project` operators. */
export type NativeProjectFn = (tuple: StoredTuple) => StoredTuple;

/** Exact `Decimal128` input accepted in either `mantissa` or `unscaled` form. */
export interface UnscaledDecimalInput {
  /** Signed integer mantissa. */
  readonly unscaled: bigint;

  /** Base-10 fractional scale. */
  readonly scale: number;
}

/** View registration contract for `DemandIvmEngine`. */
export interface ViewDefinition {
  /** Unique view identifier. */
  readonly viewId: string;

  /** Verified `PlanBundle` content digest. */
  readonly planHash: ContentDigest;

  /** Root operator ID whose output this view serves. */
  readonly rootOperatorId: string;

  /** DAG of `GraphOperator`s composing this view. */
  readonly operators: readonly GraphOperator[];

  /** Verified `TypedSSA` scalar kernels referenced by `filter` / `map_project`. */
  readonly functions?: readonly TypedSsaFunction[];

  /** Native predicate callbacks keyed by `predicateFn`. */
  readonly nativePredicates?: Readonly<Record<string, NativePredicateFn>>;

  /** Native projection callbacks keyed by `projectFn`. */
  readonly nativeProjections?: Readonly<Record<string, NativeProjectFn>>;

  /** Explicit per-relation §8.17 `SkipPolicy` overrides. */
  readonly skipPolicies?: Readonly<Record<number, SkipPolicy>>;

  /** Default `AcceptScopeConfig` per `left_aspect_join` operator ID. */
  readonly acceptFilters?: Readonly<Record<string, AcceptScopeConfig>>;

  /** Optional statement slot layouts keyed by `statementRelationId`. */
  readonly statementKeyLayouts?: Readonly<
    Record<
      number,
      NonNullable<RelationSchema["statementKeyLayout"]> & {
        readonly targetKind?: RelationSchema["columns"][number]["kind"];
      }
    >
  >;

  /** Optional Magic-Sets parameterized point-lookup key target. */
  readonly keyLookupParam?: {
    readonly relationId: RelationId;
    readonly key: string;
    readonly tableRowCountHint?: number;
  };

  /** Optional forbidden `OFFSET` guard (must remain `undefined`). */
  readonly offset?: number;
}

/** Registered viewer profile used for `> 64`-class `EffectiveMask` bucketing. */
export interface RegisteredViewerProfile {
  /** Stable viewer identifier. */
  readonly viewerId: string;

  /** Viewer actor context. */
  readonly actorContext: ActorContext;

  /** Viewer display boundary profile. */
  readonly boundary: BoundaryProfile;
}

/** Row-level kernel fault quarantine entry under its `ConfClassId`. */
export interface QuarantinedRowRecord {
  /** Operator that caught the fault. */
  readonly operatorId: string;

  /** Primary key of the quarantined input row. */
  readonly primaryKey: string;

  /** Confidentiality class isolating the quarantine entry. */
  readonly confId: ConfClassId;

  /** Deterministic VM fault code (e.g., `"FuelExhausted"`). */
  readonly faultCode: string;

  /** Diagnostic fault message. */
  readonly message: string;
}

/** Single output row produced by Tier-2 viewer evaluation. */
export interface ViewOutputRow {
  /** Primary key or composite group/join key. */
  readonly primaryKey: string;

  /** Evaluated slot values. */
  readonly values: readonly ScalarValue[];

  /** Effective row confidentiality class. */
  readonly confId: ConfClassId;

  /** Effective row integrity record (class-aware meet; base columns preserved). */
  readonly integId: IntegRecordId;

  /** Creation sequence number for deterministic `top_k` tie-breaking. */
  readonly createdSeq: SeqNo;

  /** Intra-commit operation index for deterministic `top_k` tie-breaking. */
  readonly opIdx: number;

  /** Joined aspect matches when produced by `left_aspect_join` (`"many"`). */
  readonly aspectMatches?: readonly Provenanced<ScalarValue>[];

  /** Joined aspect match or `null` when produced by `left_aspect_join` (`"one"`). */
  readonly aspectMatch?: Provenanced<ScalarValue> | null;
}

/** Options supplied to `DemandIvmEngine.pull()`. */
export interface ViewPullOptions {
  /** Acting viewer context. */
  readonly actorContext: ActorContext;

  /** Optional display boundary profile override. */
  readonly boundary?: BoundaryProfile;

  /** Quantized viewer timezone bucket (`"UTC"` default). */
  readonly viewerTzBucket?: string;

  /** Observed remote space sequence frontier vector. */
  readonly remoteFrontiers?: Readonly<Record<string, SeqNo>>;

  /** Optional personal `.uhot` user partition DID to merge into reads. */
  readonly includeUserPartitionDid?: string;

  /** Optional `AcceptScopeConfig` overrides keyed by `left_aspect_join` ID. */
  readonly acceptFilters?: Readonly<Record<string, AcceptScopeConfig>>;

  /** Optional `rowMode` override (`"fail"` or `"cleared"`). */
  readonly rowModeOverride?: RowMode;

  /** Optional key parameter override for Magic-Sets lookup views. */
  readonly lookupKey?: string;

  /** Optional query identifier for §8.17.2 skip audit records. */
  readonly queryId?: string;

  /** Optional extra scalar arguments passed after `(row)` to parameterized `TypedSSA` kernels. */
  readonly kernelArgs?: readonly {
    readonly confId?: ConfClassId;
    readonly integId?: IntegRecordId;
    readonly value: ScalarValue;
  }[];

  /** Optional externally supplied tuples keyed by `relationId` (e.g., `foreignSource` imports). */
  readonly externalRelations?: Readonly<Record<number, readonly StoredTuple[]>>;

  /** Optional authenticated caller DID forwarded to `TypedSSA` kernel execution. */
  readonly callerDid?: string;

  /** Optional viewer-cleared `ConfClassId`s forwarded to `TypedSSA` kernel execution. */
  readonly clearedConfIds?: readonly ConfClassId[];

  /** Optional deterministic work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result returned from `DemandIvmEngine.pull()`. */
export type ViewPullResult =
  | {
    readonly status: "ok";
    readonly demandState: DemandState;
    readonly frontierHit: boolean;
    readonly rows: readonly ViewOutputRow[];
    readonly effectiveConfId: ConfClassId;
    readonly effectiveIntegId: IntegRecordId;
    readonly quarantinedRows: readonly QuarantinedRowRecord[];
    readonly skipAuditRecord?: SkipAuditRecord;
    readonly magicSetsPromoted?: boolean;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
    readonly demandState: DemandState;
    readonly frontierHit: boolean;
    readonly rows: readonly [];
    readonly effectiveConfId: ConfClassId;
    readonly effectiveIntegId: IntegRecordId;
    readonly quarantinedRows: readonly QuarantinedRowRecord[];
    readonly magicSetsPromoted?: boolean;
  };

/** Delta notification streamed after a gap-free `pin-snapshot + log-cursor` handoff. */
export interface SubscriptionDeltaEvent {
  /** Commit sequence number strictly greater than `snapshotSeq`. */
  readonly committedSeq: SeqNo;

  /** View identifier. */
  readonly viewId: string;

  /** Updated view evaluation result for the subscriber's viewer. */
  readonly result: ViewPullResult;
}

/** Active subscription handle returned by `openSubscriptionWithHandoff()`. */
export interface SubscriptionHandle {
  /** Atomic snapshot sequence pinned at subscription open. */
  readonly snapshotSeq: SeqNo;

  /** Initial query result at `snapshotSeq`. */
  readonly initialResult: ViewPullResult;

  /** Cancels the subscription and releases its lease. */
  unsubscribe(): void;
}

/** Configuration options for {@link DemandIvmEngine}. */
export interface DemandIvmEngineOptions {
  /** Maximum number of `"Parked"` views held in the bounded LRU grace cache. */
  readonly maxParkedViews?: number;

  /**
   * Optional safe-Rust WASM core engine verifying and executing `filter` and
   * `map_project` `TypedSSA` kernels.
   */
  readonly wasmEngine?: WasmCoreEngine;

  /**
   * Optional tuple lookup hook resolving `(relationId, primaryKey)` across
   * shared, per-user `.uhot`, and foreign companion relations during kernel
   * evaluation.
   */
  readonly tupleResolver?: (
    relationId: RelationId,
    primaryKey: string,
    callerDid: string | undefined,
    counters?: WorkCounters,
  ) => StoredTuple | undefined;
}

/** Custom error recognized as a per-tuple `FuelExhausted` fault by native kernels. */
export class KernelFuelExhaustedError extends Error {
  /** Constructs a fuel-exhaustion error with diagnostic `message`. */
  constructor(message = "kernel fuel exhausted") {
    super(message);
    this.name = "KernelFuelExhaustedError";
  }
}

const MAX_PARAM_MATS_PER_VIEW = 16;

interface KernelEvalContext {
  readonly kernelArgs?: ViewPullOptions["kernelArgs"];
  readonly externalRelations?: ViewPullOptions["externalRelations"];
  readonly callerDid?: string;
  readonly clearedConfIds?: readonly ConfClassId[];
}

interface ExtendedVmExecutionInput extends VmExecutionInput {
  readonly callerDid?: string;
  readonly clearedConfIds?: readonly ConfClassId[];
}

interface DecimalAcc {
  mantissa: bigint;
  scale: number;
}

interface StratAccumulator {
  rowCount: number;
  readonly measureSumsI64: bigint[];
  readonly measureDecimals: DecimalAcc[];
  readonly rowsByPk: Map<string, StoredTuple[]>;
  readonly contribIntegCounts: Map<IntegRecordId, number>;
}

interface SpilledBucketAccumulator {
  readonly maskId: string;
  readonly viewerDecisions: Map<string, boolean>;
  minValidUntilSec: number;
  rowCount: number;
  readonly measureSumsI64: bigint[];
  readonly measureDecimals: DecimalAcc[];
  readonly rowsByPk: Map<string, StoredTuple[]>;
  readonly confCounts: Map<ConfClassId, number>;
  readonly contribIntegCounts: Map<IntegRecordId, number>;
}

interface AggregateGroupState {
  readonly groupKey: string;
  readonly groupValues: readonly ScalarValue[];
  readonly strata: Map<ConfClassId, StratAccumulator>;
  readonly spilledBuckets: Map<string, SpilledBucketAccumulator>;
  readonly spilledMaskByPk: Map<string, string[]>;
}

interface DistinctKeyState {
  readonly distinctKey: string;
  readonly keyValues: readonly ScalarValue[];
  readonly strata: Map<
    ConfClassId,
    {
      count: number;
      readonly integCounts: Map<IntegRecordId, number>;
      sampleTuple: StoredTuple;
    }
  >;
}

interface JoinSideState {
  readonly rowsByPk: Map<string, StoredTuple>;
  readonly pksByJoinKey: Map<string, Set<string>>;
}

interface InnerJoinState {
  readonly left: JoinSideState;
  readonly right: JoinSideState;
  readonly outputRows: Map<string, StoredTuple>;
}

interface LeftJoinState {
  readonly left: JoinSideState;
  readonly right: JoinSideState;
}

interface LeftAspectJoinState {
  readonly leftRows: Map<string, StoredTuple>;
}

interface TopKState {
  readonly rowsByPk: Map<string, StoredTuple>;
  sortedRows: StoredTuple[];
  dirty: boolean;
  truncatedCutoffTuple?: StoredTuple;
}

type OperatorState =
  | { readonly kind: "scan"; readonly rows: Map<string, StoredTuple> }
  | {
    readonly kind: "filter";
    readonly rows: Map<string, StoredTuple>;
    readonly quarantined: Map<string, QuarantinedRowRecord>;
  }
  | {
    readonly kind: "map_project";
    readonly rows: Map<string, StoredTuple>;
    readonly quarantined: Map<string, QuarantinedRowRecord>;
  }
  | { readonly kind: "inner_join"; readonly state: InnerJoinState }
  | { readonly kind: "left_join"; readonly state: LeftJoinState }
  | { readonly kind: "left_aspect_join"; readonly state: LeftAspectJoinState }
  | {
    readonly kind: "aggregate";
    readonly groups: Map<string, AggregateGroupState>;
    readonly activeDirectClasses: Set<ConfClassId>;
  }
  | { readonly kind: "top_k"; readonly state: TopKState }
  | { readonly kind: "distinct"; readonly keys: Map<string, DistinctKeyState> };

interface IndexedDisjunctValue {
  readonly slot: SlotId;
  readonly primaryKeyIsSlot0: boolean;
  readonly value: ScalarValue;
}

interface IndexedScanBinding {
  readonly scanOpId: string;
  readonly relationId: RelationId;
  readonly filterOps: readonly Extract<
    GraphOperator,
    { readonly kind: "filter" }
  >[];
  readonly keyReadRelations: ReadonlySet<RelationId>;
  disjunctValues: readonly IndexedDisjunctValue[];
}

interface MaterializedViewState {
  readonly operatorStates: Map<string, OperatorState>;
  frontier: FreshnessFrontier;
  readonly viewerCache: Map<string, ViewPullResult>;
  readonly indexedScans?: Map<string, IndexedScanBinding>;
}

interface ParameterizedMatEntry {
  readonly paramKey: string;
  readonly mat: MaterializedViewState;
  readonly context: KernelEvalContext;
}

interface EvaluatedStreamItem {
  readonly tuple: StoredTuple;
  readonly confId: ConfClassId;
  readonly integId: IntegRecordId;
  readonly aspectMatches?: readonly Provenanced<ScalarValue>[];
  readonly aspectMatch?: Provenanced<ScalarValue> | null;
}

interface EvaluatedStream {
  readonly items: readonly EvaluatedStreamItem[];
  readonly ordered: boolean;
}

type Tier2StepOutcome =
  | {
    readonly status: "ok";
    readonly stream: EvaluatedStream;
    readonly skippedCount: number;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
  };

interface ViewRecord {
  readonly def: ViewDefinition;
  readonly opById: Map<string, GraphOperator>;
  readonly topoOrder: readonly GraphOperator[];
  readonly boundRelations: readonly RelationId[];
  readonly indirectReadRelations: ReadonlySet<RelationId>;
  readonly relationToOps: Map<RelationId, string[]>;
  readonly sourceRelationsByOp: Map<string, readonly RelationId[]>;
  readonly tier1ExactOps: ReadonlySet<string>;
  readonly tier1ConsumedRelations: ReadonlySet<RelationId>;
  readonly requiresKernelArgs: boolean;
  readonly scanIndexFilters: ReadonlyMap<
    string,
    readonly Extract<GraphOperator, { readonly kind: "filter" }>[]
  >;
  readonly fnByName: Map<string, TypedSsaFunction>;
  demandState: DemandState;
  leaseRefCount: number;
  mat: MaterializedViewState | undefined;
  readonly paramMats: Map<string, ParameterizedMatEntry>;
  magicSetsPromoted: boolean;
}

interface SubscriberCursor {
  readonly id: number;
  readonly viewId: string;
  readonly options: ViewPullOptions;
  readonly onDelta: (event: SubscriptionDeltaEvent) => void;
  lastDeliveredSeq: SeqNo;
}

/** Parses `i64` bigint or `Decimal128` value, strictly rejecting `f64` floats. */
function parseExactNumericValue(
  val: ScalarValue,
  aggKind: "count" | "sum_i64" | "sum_decimal128",
): { readonly kind: "i64"; readonly value: bigint } | {
  readonly kind: "decimal128";
  readonly mantissa: bigint;
  readonly scale: number;
} {
  if (typeof val === "number") {
    throw new TypeError(
      `f64 float value (${val}) is forbidden in ${aggKind}; use bigint i64 or Decimal128`,
    );
  }
  if (aggKind === "sum_i64") {
    if (typeof val !== "bigint") {
      throw new TypeError(`sum_i64 requires bigint value, got ${typeof val}`);
    }
    return { kind: "i64", value: val };
  }
  if (isDecimal128Value(val)) {
    return { kind: "decimal128", mantissa: val.mantissa, scale: val.scale };
  }
  if (
    isObjectNotArray(val) &&
    typeof val.unscaled === "bigint" &&
    typeof val.scale === "number"
  ) {
    return {
      kind: "decimal128",
      mantissa: val.unscaled,
      scale: val.scale,
    };
  }
  if (typeof val === "bigint") {
    return { kind: "decimal128", mantissa: val, scale: 0 };
  }
  throw new TypeError(
    `sum_decimal128 requires Decimal128 or bigint, got ${typeof val}`,
  );
}

/** Adds or subtracts an exact scaled decimal into `(mantissa, scale)`. */
function accumulateDecimal(
  accMantissa: bigint,
  accScale: number,
  deltaMantissa: bigint,
  deltaScale: number,
  weight: 1 | -1,
): { readonly mantissa: bigint; readonly scale: number } {
  const signedDelta = weight === 1 ? deltaMantissa : -deltaMantissa;
  if (accScale === deltaScale) {
    return { mantissa: accMantissa + signedDelta, scale: accScale };
  }
  if (accScale < deltaScale) {
    const factor = 10n ** BigInt(deltaScale - accScale);
    return {
      mantissa: accMantissa * factor + signedDelta,
      scale: deltaScale,
    };
  }
  const factor = 10n ** BigInt(accScale - deltaScale);
  return {
    mantissa: accMantissa + signedDelta * factor,
    scale: accScale,
  };
}

/** Encodes canonical scalar key parts without separator ambiguity. */
function canonicalKeyString(values: readonly ScalarValue[]): string {
  return JSON.stringify(values, (_k, v) => {
    if (typeof v === "bigint") return `bigint:${v}`;
    if (v instanceof Uint8Array) return `bytes:${Array.from(v).join(",")}`;
    return v;
  });
}

/** Deterministic comparator over `ScalarValue` for `top_k` order keys. */
function compareOrderValues(a: ScalarValue, b: ScalarValue): number {
  if (a === b) return 0;
  if (a === null) return -1;
  if (b === null) return 1;
  if (typeof a === "bigint" && typeof b === "bigint") {
    return a < b ? -1 : a > b ? 1 : 0;
  }
  if (typeof a === "number" && typeof b === "number") {
    return a < b ? -1 : a > b ? 1 : 0;
  }
  if (typeof a === "string" && typeof b === "string") {
    return utf8Compare(a, b);
  }
  if (typeof a === "boolean" && typeof b === "boolean") {
    return a === b ? 0 : a ? 1 : -1;
  }
  return utf8Compare(canonicalKeyString([a]), canonicalKeyString([b]));
}

/** Deterministic comparator for `top_k` using `(orderKey, createdSeq, opIdx)`. */
function compareTopKTuples(
  left: StoredTuple,
  right: StoredTuple,
  orderBySlot: SlotId,
  direction: "asc" | "desc",
): number {
  const lv = left.values[orderBySlot] ?? null;
  const rv = right.values[orderBySlot] ?? null;
  const keyCmp = compareOrderValues(lv, rv);
  if (keyCmp !== 0) {
    return direction === "asc" ? keyCmp : -keyCmp;
  }
  if (left.createdSeq !== right.createdSeq) {
    return left.createdSeq - right.createdSeq;
  }
  if (left.opIdx !== right.opIdx) {
    return left.opIdx - right.opIdx;
  }
  return utf8Compare(left.primaryKey, right.primaryKey);
}

/** Increments or decrements a refcount map entry, deleting when `0`. */
function adjustRefCount<K>(map: Map<K, number>, key: K, delta: number): void {
  const next = (map.get(key) ?? 0) + delta;
  if (next <= 0) {
    map.delete(key);
  } else {
    map.set(key, next);
  }
}

/** Computes class-aware meet across all active integrity contributors. */
function meetActiveIntegs(
  cfcEngine: SplitCfcEngine,
  integCountsList: readonly Map<IntegRecordId, number>[],
): IntegRecordId {
  let acc: IntegRecordId | undefined;
  for (const counts of integCountsList) {
    for (const [integId, count] of counts) {
      if (count <= 0) continue;
      if (acc === undefined) {
        acc = integId;
      } else {
        acc = cfcEngine.integTable.meetBranchPc(acc, integId);
      }
    }
  }
  return acc ?? EMPTY_INTEG_ID;
}

/** Type guard distinguishing a `MakeTuple` `StoredTuple` from a `ScalarValue`. */
function isStoredTupleValue(
  value: ScalarValue | StoredTuple,
): value is StoredTuple {
  return (
    isObjectNotArray(value) &&
    "relationId" in value &&
    typeof value.relationId === "number" &&
    "primaryKey" in value &&
    typeof value.primaryKey === "string" &&
    "header" in value &&
    "slots" in value &&
    Array.isArray(value.slots) &&
    "values" in value &&
    Array.isArray(value.values) &&
    "encodedBytes" in value &&
    value.encodedBytes instanceof Uint8Array
  );
}

/** Normalizes legacy single-measure and multi-measure `aggregate` specs. */
function effectiveAggregateMeasures(
  op: Extract<GraphOperator, { readonly kind: "aggregate" }>,
): readonly AggregateMeasureSpec[] {
  if (op.measures !== undefined && op.measures.length > 0) {
    return op.measures;
  }
  return [{
    name: "agg",
    kind: op.aggKind,
    ...(op.valueSlot !== undefined ? { valueSlot: op.valueSlot } : {}),
  }];
}

/** Returns `true` when any measure requires row retention (`min_*`, `max_*`, `string_agg`). */
function hasRowRetainingMeasure(
  measures: readonly AggregateMeasureSpec[],
): boolean {
  for (const m of measures) {
    if (
      m.kind === "min_i64" ||
      m.kind === "max_i64" ||
      m.kind === "min_utf8" ||
      m.kind === "max_utf8" ||
      m.kind === "string_agg"
    ) {
      return true;
    }
  }
  return false;
}

const FNV64_OFFSET = 0xcbf29ce484222325n;
const FNV64_PRIME = 0x100000001b3n;
const FNV64_MASK = 0xffffffffffffffffn;

function fnvMixU64(hash: bigint, val: bigint): bigint {
  let h = hash;
  let v = val & FNV64_MASK;
  for (let i = 0; i < 8; i++) {
    h = ((h ^ (v & 0xffn)) * FNV64_PRIME) & FNV64_MASK;
    v >>= 8n;
  }
  return h;
}

function fnvMixStr(hash: bigint, text: string): bigint {
  let h = fnvMixU64(hash, BigInt(text.length));
  for (let i = 0; i < text.length; i++) {
    const code = BigInt(text.charCodeAt(i));
    h = ((h ^ (code & 0xffn)) * FNV64_PRIME) & FNV64_MASK;
    h = ((h ^ ((code >> 8n) & 0xffn)) * FNV64_PRIME) & FNV64_MASK;
  }
  return h;
}

function fnvMixScalar(hash: bigint, val: ScalarValue): bigint {
  if (val === null) {
    return ((hash ^ 0x00n) * FNV64_PRIME) & FNV64_MASK;
  }
  if (typeof val === "boolean") {
    return ((hash ^ (val ? 0x11n : 0x10n)) * FNV64_PRIME) & FNV64_MASK;
  }
  if (typeof val === "bigint") {
    return fnvMixU64(((hash ^ 0x20n) * FNV64_PRIME) & FNV64_MASK, val);
  }
  if (typeof val === "number") {
    return fnvMixStr(
      ((hash ^ 0x30n) * FNV64_PRIME) & FNV64_MASK,
      Object.is(val, -0) ? "-0" : String(val),
    );
  }
  if (typeof val === "string") {
    return fnvMixStr(((hash ^ 0x40n) * FNV64_PRIME) & FNV64_MASK, val);
  }
  if (val instanceof Uint8Array) {
    let h = fnvMixU64(
      ((hash ^ 0x50n) * FNV64_PRIME) & FNV64_MASK,
      BigInt(val.length),
    );
    for (let i = 0; i < val.length; i++) {
      h = ((h ^ BigInt(val[i])) * FNV64_PRIME) & FNV64_MASK;
    }
    return h;
  }
  if (isCapabilityRef(val)) {
    let h = ((hash ^ 0x60n) * FNV64_PRIME) & FNV64_MASK;
    h = fnvMixStr(h, val.right);
    h = fnvMixStr(h, val.targetSpaceDid);
    h = fnvMixStr(h, val.handleId);
    h = fnvMixStr(h, val.grantId ?? "");
    h = fnvMixU64(h, BigInt(val.linkConfId));
    h = fnvMixU64(h, BigInt(val.linkIntegId));
    return h;
  }
  return fnvMixStr(
    ((hash ^ 0x70n) * FNV64_PRIME) & FNV64_MASK,
    canonicalKeyString([val]),
  );
}

/**
 * Computes a deterministic canonical fingerprint for parameterized `kernelArgs`,
 * `externalRelations` `(length + maxUpdatedSeq + primaryKeys/values/labels hash)`,
 * `callerDid`, and `clearedConfIds`. Returns `""` when none are provided.
 */
function hashExternalRelationTuples(
  relStr: string,
  tuples: readonly StoredTuple[],
): string {
  let maxUpdatedSeq = 0;
  let th = FNV64_OFFSET;
  for (const t of tuples) {
    if (t.updatedSeq > maxUpdatedSeq) {
      maxUpdatedSeq = t.updatedSeq;
    }
    th = fnvMixStr(th, t.primaryKey);
    th = fnvMixU64(th, BigInt(t.createdSeq));
    th = fnvMixU64(th, BigInt(t.opIdx));
    th = fnvMixU64(th, BigInt(t.updatedSeq));
    th = fnvMixU64(th, BigInt(t.header.derivedConfId));
    th = fnvMixU64(th, BigInt(t.header.derivedIntegId));
    th = fnvMixU64(th, BigInt(t.header.shapeConfId));
    th = fnvMixU64(th, BigInt(t.header.linkCarriedConfId));
    th = fnvMixU64(th, BigInt(t.values.length));
    for (let i = 0; i < t.values.length; i++) {
      th = fnvMixScalar(th, t.values[i]);
    }
  }
  return `ext:${relStr}:${tuples.length}:${maxUpdatedSeq}:${th.toString(16)}`;
}

function buildParameterContextKey(
  options: ViewPullOptions,
  tier1ConsumedRelations?: ReadonlySet<RelationId>,
): string {
  const hasKernelArgs = options.kernelArgs !== undefined &&
    options.kernelArgs.length > 0;
  const rawExtEntries = options.externalRelations !== undefined
    ? Object.entries(options.externalRelations)
    : [];
  const extEntries = tier1ConsumedRelations !== undefined
    ? rawExtEntries.filter(([relStr]) =>
      tier1ConsumedRelations.has(Number(relStr))
    )
    : rawExtEntries;
  const hasExternal = extEntries.length > 0;
  const hasCaller = options.callerDid !== undefined;
  const hasCleared = options.clearedConfIds !== undefined &&
    options.clearedConfIds.length > 0;

  if (!hasKernelArgs && !hasExternal && !hasCaller && !hasCleared) {
    return "";
  }

  let h = FNV64_OFFSET;
  const parts: string[] = [];

  if (hasKernelArgs) {
    let ah = FNV64_OFFSET;
    for (const arg of options.kernelArgs!) {
      ah = fnvMixU64(ah, BigInt(arg.confId ?? PUBLIC_CONF_ID));
      ah = fnvMixU64(ah, BigInt(arg.integId ?? EMPTY_INTEG_ID));
      ah = fnvMixScalar(ah, arg.value);
    }
    h = fnvMixU64(h, ah);
    parts.push(`ka:${options.kernelArgs!.length}:${ah.toString(16)}`);
  }

  if (hasExternal) {
    extEntries.sort((a, b) => Number(a[0]) - Number(b[0]));
    for (const [relStr, tuples] of extEntries) {
      const part = hashExternalRelationTuples(relStr, tuples);
      h = fnvMixStr(h, part);
      parts.push(part);
    }
  }

  if (hasCaller) {
    parts.push(`cd:${options.callerDid!}`);
  }
  if (hasCleared) {
    const sorted = [...options.clearedConfIds!].sort((a, b) => a - b);
    parts.push(`cc:${sorted.join(",")}`);
  }

  return `${h.toString(16)}|${parts.join("|")}`;
}

function hasRegisteredSchemasMethod(
  store: TupleStore,
): store is TupleStore & {
  registeredSchemas(): readonly RelationSchema[];
} {
  return (
    "registeredSchemas" in store &&
    typeof store.registeredSchemas === "function"
  );
}

/** Topological order of operators in `GraphIr` (sources before sinks). */
function topoSortOperators(
  operators: readonly GraphOperator[],
): GraphOperator[] {
  const byId = new Map<string, GraphOperator>();
  for (const op of operators) {
    byId.set(op.operatorId, op);
  }
  const visited = new Set<string>();
  const visiting = new Set<string>();
  const sorted: GraphOperator[] = [];

  const visit = (opId: string): void => {
    if (visited.has(opId)) return;
    if (visiting.has(opId)) {
      throw new Error(`Cycle detected in GraphIr at operator ${opId}`);
    }
    const op = byId.get(opId);
    if (op === undefined) {
      throw new Error(`Unknown operatorId ${opId} in GraphIr`);
    }
    visiting.add(opId);
    switch (op.kind) {
      case "scan":
        break;
      case "filter":
      case "map_project":
      case "aggregate":
      case "top_k":
      case "distinct":
        visit(op.inputId);
        break;
      case "left_aspect_join":
        visit(op.leftInputId);
        break;
      case "inner_join":
      case "left_join":
        visit(op.leftInputId);
        visit(op.rightInputId);
        break;
    }
    visiting.delete(opId);
    visited.add(opId);
    sorted.push(op);
  };

  for (const op of operators) {
    visit(op.operatorId);
  }
  return sorted;
}

/**
 * Clearance-sound Tier-1 / Tier-2 Demand IVM engine over `TupleStore` and
 * `SplitCfcEngine`.
 */
export class DemandIvmEngine {
  readonly #store: TupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #wasmEngine: WasmCoreEngine | undefined;
  readonly #tupleResolver: DemandIvmEngineOptions["tupleResolver"];
  readonly #maxParkedViews: number;
  readonly #views = new Map<string, ViewRecord>();
  readonly #parkedLru: string[] = [];
  readonly #trackedRelationSeqs = new Map<RelationId, SeqNo>();
  readonly #registeredViewers = new Map<string, RegisteredViewerProfile>();
  readonly #magicActiveKeys = new Map<RelationId, Set<string>>();
  readonly #cachedTableCounts = new Map<
    RelationId,
    { readonly seq: SeqNo; readonly count: number }
  >();
  readonly #subscribers = new Map<number, SubscriberCursor>();
  readonly #skipAuditLog: SkipAuditRecord[] = [];
  readonly #externalRelIndexCache = new WeakMap<
    Readonly<Record<number, readonly StoredTuple[]>>,
    Map<number, Map<string, StoredTuple>>
  >();
  readonly #externalRelHashCache = new WeakMap<
    Readonly<Record<number, readonly StoredTuple[]>>,
    Map<number, string>
  >();
  readonly #slotIndexByRel = new Map<
    RelationId,
    {
      builtAtSeq: SeqNo;
      readonly slots: Map<
        SlotId,
        {
          readonly byKey: Map<string, Set<string>>;
          readonly keyByPk: Map<string, string>;
        }
      >;
    }
  >();
  #cachedSmallLattice:
    | {
      readonly confSize: number;
      readonly integSize: number;
      readonly config: VmLatticeConfig;
    }
    | undefined;
  #nextSubscriberId = 1;
  #policyEpoch = 1;

  /** Constructs a Demand IVM engine backed by `store` and `cfcEngine`. */
  constructor(
    store: TupleStore,
    cfcEngine: SplitCfcEngine,
    options: DemandIvmEngineOptions = {},
  ) {
    this.#store = store;
    this.#cfcEngine = cfcEngine;
    this.#wasmEngine = options.wasmEngine;
    this.#tupleResolver = options.tupleResolver;
    this.#maxParkedViews = options.maxParkedViews ?? 64;
    if (this.#maxParkedViews < 1) {
      throw new RangeError("maxParkedViews must be >= 1");
    }
  }

  //
  // Instance members
  //

  /** Current policy epoch tracked by this IVM engine. */
  get policyEpoch(): number {
    return this.#policyEpoch;
  }

  /** Number of currently parked views in the bounded LRU grace cache. */
  get parkedCount(): number {
    return this.#parkedLru.length;
  }

  /**
   * Testing accessor exposing internal `mat` and parked-cache counts so tests
   * can verify `0` retained state on `"Cold"` one-shot queries.
   */
  get accessForTestingOnly(): {
    hasMaterializedState(viewId: string): boolean;
    readonly parkedLruOrder: readonly string[];
    readonly activeMagicKeysByRelation: ReadonlyMap<RelationId, number>;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      hasMaterializedState(viewId: string): boolean {
        const rec = outerThis.#views.get(viewId);
        return rec !== undefined &&
          (rec.mat !== undefined || rec.paramMats.size > 0);
      },
      get parkedLruOrder(): readonly string[] {
        return outerThis.#parkedLru.slice();
      },
      get activeMagicKeysByRelation(): ReadonlyMap<RelationId, number> {
        const out = new Map<RelationId, number>();
        for (const [relId, keys] of outerThis.#magicActiveKeys) {
          out.set(relId, keys.size);
        }
        return out;
      },
    };
  }

  /** Registers an active viewer clearance profile for `> 64`-class spill. */
  registerViewerClearance(profile: RegisteredViewerProfile): void {
    this.#registeredViewers.set(profile.viewerId, profile);
  }

  /** Increments `policyEpoch`, invalidating cached `Parked` freshness frontiers. */
  notifyPolicyChanged(): void {
    this.#policyEpoch += 1;
  }

  /** Returns all CFC §8.17.2 skip audit records recorded by this engine. */
  skipAuditLog(): readonly SkipAuditRecord[] {
    return this.#skipAuditLog.slice();
  }

  /** Registers a compiled view definition in `"Cold"` state (`0` RAM retained). */
  registerView(def: ViewDefinition): void {
    if (def.offset !== undefined) {
      throw new Error(
        `View ${def.viewId} declares OFFSET (${def.offset}); OFFSET is forbidden`,
      );
    }
    const topoOrder = topoSortOperators(def.operators);
    const opById = new Map<string, GraphOperator>();
    const boundSet = new Set<RelationId>();
    const relationToOps = new Map<RelationId, string[]>();

    for (const op of topoOrder) {
      opById.set(op.operatorId, op);
      if (op.kind === "scan") {
        boundSet.add(op.relationId);
        const list = relationToOps.get(op.relationId) ?? [];
        list.push(op.operatorId);
        relationToOps.set(op.relationId, list);
      } else if (op.kind === "left_aspect_join") {
        boundSet.add(op.statementRelationId);
        const list = relationToOps.get(op.statementRelationId) ?? [];
        list.push(op.operatorId);
        relationToOps.set(op.statementRelationId, list);
      }
    }

    const fnByName = new Map<string, TypedSsaFunction>();
    for (const fn of def.functions ?? []) {
      const verifyRes = this.#wasmEngine !== undefined
        ? this.#wasmEngine.verifyFunction(fn)
        : verifySsaFunctionReference(fn);
      if (!verifyRes.ok) {
        throw new Error(
          `Invalid TypedSsaFunction ${fn.name}: ${verifyRes.code} (${verifyRes.message})`,
        );
      }
      fnByName.set(fn.name, fn);
    }

    const sourceRelationsByOp = new Map<string, readonly RelationId[]>();
    const tier1ExactOps = new Set<string>();
    const indirectReadRelations = new Set<RelationId>();
    const unionRels = (
      a: readonly RelationId[],
      b: readonly RelationId[],
    ): readonly RelationId[] => {
      const set = new Set<RelationId>(a);
      for (const r of b) set.add(r);
      return [...set];
    };

    for (const op of topoOrder) {
      if (op.kind === "scan") {
        sourceRelationsByOp.set(op.operatorId, [op.relationId]);
        tier1ExactOps.add(op.operatorId);
      } else if (op.kind === "filter" || op.kind === "map_project") {
        sourceRelationsByOp.set(
          op.operatorId,
          sourceRelationsByOp.get(op.inputId) ?? [],
        );
        const fnName = op.kind === "filter" ? op.predicateFn : op.projectFn;
        const fn = fnByName.get(fnName);
        const hasExternalKernelReads = fn !== undefined &&
          fn.declaredReadRelations.length > 0;
        if (tier1ExactOps.has(op.inputId) && !hasExternalKernelReads) {
          tier1ExactOps.add(op.operatorId);
        }
        if (fn !== undefined) {
          for (const relId of fn.declaredReadRelations) {
            indirectReadRelations.add(relId);
            boundSet.add(relId);
            const list = relationToOps.get(relId) ?? [];
            if (!list.includes(op.operatorId)) {
              list.push(op.operatorId);
            }
            relationToOps.set(relId, list);
          }
        }
        if (op.kind === "filter" && op.indexEqDisjuncts !== undefined) {
          for (const disj of op.indexEqDisjuncts) {
            const keyFn = fnByName.get(disj.keyFn);
            if (keyFn !== undefined) {
              for (const relId of keyFn.declaredReadRelations) {
                indirectReadRelations.add(relId);
                boundSet.add(relId);
                const list = relationToOps.get(relId) ?? [];
                if (!list.includes(op.operatorId)) {
                  list.push(op.operatorId);
                }
                relationToOps.set(relId, list);
              }
            }
          }
        }
      } else if (op.kind === "inner_join") {
        sourceRelationsByOp.set(
          op.operatorId,
          unionRels(
            sourceRelationsByOp.get(op.leftInputId) ?? [],
            sourceRelationsByOp.get(op.rightInputId) ?? [],
          ),
        );
        if (
          tier1ExactOps.has(op.leftInputId) &&
          tier1ExactOps.has(op.rightInputId)
        ) {
          tier1ExactOps.add(op.operatorId);
        }
      } else if (op.kind === "left_join") {
        sourceRelationsByOp.set(
          op.operatorId,
          unionRels(
            sourceRelationsByOp.get(op.leftInputId) ?? [],
            sourceRelationsByOp.get(op.rightInputId) ?? [],
          ),
        );
      } else if (op.kind === "left_aspect_join") {
        sourceRelationsByOp.set(
          op.operatorId,
          unionRels(sourceRelationsByOp.get(op.leftInputId) ?? [], [
            op.statementRelationId,
          ]),
        );
      } else {
        sourceRelationsByOp.set(
          op.operatorId,
          sourceRelationsByOp.get(op.inputId) ?? [],
        );
      }
    }

    let requiresKernelArgs = false;
    const tier1ConsumedRelations = new Set<RelationId>();
    const directConsumersByOp = new Map<string, GraphOperator[]>();
    const recordConsumer = (srcId: string, consumer: GraphOperator): void => {
      let list = directConsumersByOp.get(srcId);
      if (list === undefined) {
        list = [];
        directConsumersByOp.set(srcId, list);
      }
      list.push(consumer);
    };
    const addInputScanRelations = (opId: string): void => {
      const srcOp = opById.get(opId);
      if (srcOp?.kind === "scan") {
        tier1ConsumedRelations.add(srcOp.relationId);
      }
    };

    for (const op of topoOrder) {
      if (op.kind === "filter" || op.kind === "map_project") {
        recordConsumer(op.inputId, op);
        const fnName = op.kind === "filter" ? op.predicateFn : op.projectFn;
        const fn = fnByName.get(fnName);
        if (fn !== undefined && fn.paramTypes.length > 1) {
          requiresKernelArgs = true;
        }
        if (tier1ExactOps.has(op.operatorId)) {
          addInputScanRelations(op.inputId);
        }
      } else if (
        op.kind === "aggregate" ||
        op.kind === "top_k" ||
        op.kind === "distinct"
      ) {
        recordConsumer(op.inputId, op);
        if (tier1ExactOps.has(op.inputId)) {
          addInputScanRelations(op.inputId);
        }
      } else if (op.kind === "inner_join") {
        recordConsumer(op.leftInputId, op);
        recordConsumer(op.rightInputId, op);
        if (tier1ExactOps.has(op.operatorId)) {
          addInputScanRelations(op.leftInputId);
          addInputScanRelations(op.rightInputId);
        }
      } else if (op.kind === "left_join") {
        recordConsumer(op.leftInputId, op);
        recordConsumer(op.rightInputId, op);
        if (
          tier1ExactOps.has(op.leftInputId) &&
          tier1ExactOps.has(op.rightInputId)
        ) {
          addInputScanRelations(op.leftInputId);
          addInputScanRelations(op.rightInputId);
        }
      } else if (op.kind === "left_aspect_join") {
        recordConsumer(op.leftInputId, op);
        if (tier1ExactOps.has(op.leftInputId)) {
          addInputScanRelations(op.leftInputId);
        }
      }
    }

    const scanIndexFilters = new Map<
      string,
      readonly Extract<GraphOperator, { readonly kind: "filter" }>[]
    >();
    for (const op of topoOrder) {
      if (op.kind !== "scan" || op.operatorId === def.rootOperatorId) {
        continue;
      }
      const consumers = directConsumersByOp.get(op.operatorId) ?? [];
      if (
        consumers.length > 0 &&
        consumers.every(
          (c): c is Extract<GraphOperator, { readonly kind: "filter" }> =>
            c.kind === "filter" &&
            c.indexEqDisjuncts !== undefined &&
            c.indexEqDisjuncts.length > 0 &&
            c.indexEqDisjuncts.every((d) => fnByName.has(d.keyFn)),
        )
      ) {
        scanIndexFilters.set(op.operatorId, consumers);
      }
    }

    this.#views.set(def.viewId, {
      def,
      opById,
      topoOrder,
      boundRelations: [...boundSet],
      indirectReadRelations,
      relationToOps,
      sourceRelationsByOp,
      tier1ExactOps,
      tier1ConsumedRelations,
      requiresKernelArgs,
      scanIndexFilters,
      fnByName,
      demandState: "Cold",
      leaseRefCount: 0,
      mat: undefined,
      paramMats: new Map(),
      magicSetsPromoted: false,
    });
  }

  /**
   * Acquires a view lease (`leaseRefCount += 1`), promoting `"Cold"` or
   * `"Parked"` views into `"Maintained"` incremental maintenance.
   */
  acquireLease(viewId: string, counters?: WorkCounters): void {
    const view = this.#requireView(viewId);
    view.leaseRefCount += 1;
    if (
      view.demandState === "Maintained" &&
      (view.mat !== undefined || view.requiresKernelArgs)
    ) {
      return;
    }
    this.#removeFromParkedLru(viewId);
    if (!view.requiresKernelArgs) {
      if (view.mat === undefined) {
        const checkpoint = !this.#store.isParkedCold()
          ? this.#store.loadMatCheckpoint(viewId, view.def.planHash)
          : undefined;
        if (checkpoint !== undefined) {
          view.mat = this.#buildMatFromCheckpoint(
            view,
            checkpoint.atSeq,
            checkpoint.payload,
            counters,
          );
          this.#catchUpMatTarget(view, view.mat, "UTC", undefined, counters);
        } else {
          view.mat = this.#buildInitialMat(view, counters);
        }
      } else {
        this.#catchUpMatTarget(view, view.mat, "UTC", undefined, counters);
      }
    } else if (view.mat !== undefined) {
      this.#catchUpMatTarget(view, view.mat, "UTC", undefined, counters);
    }
    for (const entry of view.paramMats.values()) {
      this.#catchUpMatTarget(
        view,
        entry.mat,
        entry.mat.frontier.viewerTzBucket,
        undefined,
        counters,
        entry.context,
      );
    }
    view.demandState = "Maintained";
  }

  /**
   * Releases a view lease (`leaseRefCount -= 1`). At `0`, parks the view into
   * the bounded LRU grace cache (`"Parked"`), performing zero work on commits.
   */
  releaseLease(viewId: string): void {
    const view = this.#requireView(viewId);
    if (view.leaseRefCount > 0) {
      view.leaseRefCount -= 1;
    }
    if (
      view.leaseRefCount === 0 &&
      (view.mat !== undefined || view.paramMats.size > 0)
    ) {
      view.demandState = "Parked";
      this.#touchParkedLru(viewId);
    }
  }

  /**
   * Flushes optional disposable `mat` checkpoints and releases all in-memory
   * materialized operator state so a space entering `"COLD"` disk park retains
   * zero materialized tuples in V8 heap.
   */
  evictToCold(options?: { readonly saveCheckpoints?: boolean }): void {
    const shouldSave = options?.saveCheckpoints ?? !this.#store.isParkedCold();
    for (const [viewId, view] of this.#views) {
      if (shouldSave && view.mat !== undefined && !this.#store.isParkedCold()) {
        this.saveCheckpoint(viewId);
      }
      view.mat = undefined;
      view.paramMats.clear();
      view.demandState = "Cold";
      view.magicSetsPromoted = false;
    }
    this.#parkedLru.length = 0;
    this.#magicActiveKeys.clear();
    this.#slotIndexByRel.clear();
  }

  /**
   * Commits one wave through `store` and incrementally updates ONLY
   * `"Maintained"` views in `O(|Δ_in| + |Δ_out|)` (zero work on `"Parked"` or
   * `"Cold"` views), notifying active gap-free subscribers.
   */
  commitWave(
    wave: CommitWaveInput,
    counters?: WorkCounters,
  ): CommitWaveResult {
    const res = this.#store.commitWave(wave, counters);
    if (wave.partition.kind === "space") {
      this.#onSharedDeltasCommitted(wave.deltas, res.committedSeq, counters);
    }
    return res;
  }

  /**
   * Commits a wave group through `store` and incrementally updates ONLY
   * `"Maintained"` views, notifying active gap-free subscribers.
   */
  commitGroup(
    waves: readonly CommitWaveInput[],
    counters?: WorkCounters,
  ): readonly CommitWaveResult[] {
    const results = this.#store.commitGroup(waves, counters);
    for (let i = 0; i < waves.length; i++) {
      if (waves[i].partition.kind === "space") {
        this.#onSharedDeltasCommitted(
          waves[i].deltas,
          results[i].committedSeq,
          counters,
        );
      }
    }
    return results;
  }

  /**
   * Saves a disposable `mat` checkpoint for `viewId` at current sequence so a
   * later `"COLD"` wake can load it and replay only tail deltas.
   */
  saveCheckpoint(viewId: string): void {
    const view = this.#requireView(viewId);
    if (view.mat === undefined) {
      return;
    }
    const w = new ByteWriter(512);
    const seqEntries = Object.entries(view.mat.frontier.boundRelationSeqs);
    w.writeU32(seqEntries.length);
    for (const [relStr, seq] of seqEntries) {
      w.writeU32(Number(relStr));
      w.writeU64(seq);
    }
    const truncSpec = this.#findCheckpointTruncatableTopK(view);
    let allowedTopKPks: Set<string> | undefined;
    let truncatedCutoffTuple: StoredTuple | undefined;
    if (truncSpec !== undefined) {
      const { topKOp } = truncSpec;
      const topState = view.mat.operatorStates.get(topKOp.operatorId);
      if (topState?.kind === "top_k") {
        if (topState.state.dirty) {
          topState.state.sortedRows = [...topState.state.rowsByPk.values()]
            .sort((a, b) =>
              compareTopKTuples(a, b, topKOp.orderBySlot, topKOp.direction)
            );
          topState.state.dirty = false;
        }
        const cap = Math.max(4 * topKOp.limit, 256);
        if (topState.state.sortedRows.length > cap) {
          allowedTopKPks = new Set();
          for (let i = 0; i < cap; i++) {
            allowedTopKPks.add(topState.state.sortedRows[i].primaryKey);
          }
          truncatedCutoffTuple = topState.state.sortedRows[cap - 1];
        } else if (topState.state.truncatedCutoffTuple !== undefined) {
          truncatedCutoffTuple = topState.state.truncatedCutoffTuple;
        }
      }
    }

    const scanTuples: StoredTuple[] = [];
    for (const op of view.topoOrder) {
      if (op.kind === "scan") {
        const st = view.mat.operatorStates.get(op.operatorId);
        if (st?.kind === "scan") {
          const filterToTopK = truncSpec !== undefined &&
            op.relationId === truncSpec.localRelationId &&
            allowedTopKPks !== undefined;
          for (const tuple of st.rows.values()) {
            if (!filterToTopK || allowedTopKPks!.has(tuple.primaryKey)) {
              scanTuples.push(tuple);
            }
          }
        }
      }
    }
    w.writeU32(scanTuples.length);
    for (const tuple of scanTuples) {
      w.writeU32(tuple.relationId);
      w.writeBytes(tuple.encodedBytes);
    }
    if (truncatedCutoffTuple !== undefined) {
      const cutoffBytes = truncatedCutoffTuple.encodedBytes.length > 0
        ? truncatedCutoffTuple.encodedBytes
        : encodeBinaryTuple(truncatedCutoffTuple);
      w.writeU8(1);
      w.writeBytes(cutoffBytes);
    } else {
      w.writeU8(0);
    }
    this.#store.saveMatCheckpoint(
      viewId,
      view.def.planHash,
      this.#store.headSeq(),
      w.toUint8Array(),
    );
  }

  /**
   * Pulls `viewId` across all 5 server demand regimes (`"Maintained"`,
   * `"Parked"` frontier hit, `"Parked"` Aspect-posting catch-up, `"Cold"`
   * one-shot unmaterialized pull, and `"COLD"` store wake + checkpoint replay).
   */
  pull(viewId: string, options: ViewPullOptions): ViewPullResult {
    const view = this.#requireView(viewId);
    const viewerTzBucket = options.viewerTzBucket ?? "UTC";
    const remoteFrontiers = options.remoteFrontiers ?? {};
    const paramKey = buildParameterContextKey(
      options,
      view.tier1ConsumedRelations,
    );
    const tier2ExtKey = this.#buildTier2ExternalRelationsKey(
      options,
      view.tier1ConsumedRelations,
    );
    const kernelContext: KernelEvalContext = {
      kernelArgs: options.kernelArgs,
      externalRelations: options.externalRelations,
      callerDid: options.callerDid,
      clearedConfIds: options.clearedConfIds,
    };
    const storeBoundRels = this.#storeBoundRelations(view, options);

    // Ensure active viewer is registered for > 64-class EffectiveMask spill.
    const boundary = options.boundary ??
      this.#cfcEngine.createDisplayBoundaryProfile(
        options.actorContext.viewerPrincipal,
      );
    const viewerKey = this.#viewerProfileKey(
      options.actorContext,
      boundary,
      options.rowModeOverride,
    );
    if (!this.#registeredViewers.has(viewerKey)) {
      this.#registeredViewers.set(viewerKey, {
        viewerId: viewerKey,
        actorContext: options.actorContext,
        boundary,
      });
    }

    // Regime 5: store is parked COLD -> wake, check checkpoint, replay tail.
    if (this.#store.isParkedCold()) {
      this.#store.wakeFromCold();
      let targetMat: MaterializedViewState;
      if (paramKey === "") {
        const checkpoint = this.#store.loadMatCheckpoint(
          viewId,
          view.def.planHash,
        );
        if (checkpoint !== undefined) {
          view.mat = this.#buildMatFromCheckpoint(
            view,
            checkpoint.atSeq,
            checkpoint.payload,
            options.counters,
          );
          this.#catchUpMatTarget(
            view,
            view.mat,
            viewerTzBucket,
            remoteFrontiers,
            options.counters,
          );
        } else {
          view.mat = this.#buildInitialMat(
            view,
            options.counters,
            undefined,
            viewerTzBucket,
            remoteFrontiers,
          );
        }
        targetMat = view.mat;
      } else {
        targetMat = this.#getOrCreateParamMat(
          view,
          paramKey,
          kernelContext,
          viewerTzBucket,
          remoteFrontiers,
          options.counters,
        );
      }
      view.demandState = view.leaseRefCount > 0 ? "Maintained" : "Parked";
      if (view.demandState === "Parked") {
        this.#touchParkedLru(viewId);
      }
      const res = this.#evaluateTier2(
        view,
        targetMat,
        "COLD",
        false,
        options,
        boundary,
      );
      targetMat.viewerCache.set(
        this.#viewerResultCacheKey(viewerKey, options, paramKey, tier2ExtKey),
        res,
      );
      return res;
    }

    // Magic-Sets key push-down for parameterized key lookups before full mat.
    if (
      view.def.keyLookupParam !== undefined &&
      !view.magicSetsPromoted &&
      view.leaseRefCount === 0
    ) {
      const param = view.def.keyLookupParam;
      const lookupKey = options.lookupKey ?? param.key;
      let activeKeys = this.#magicActiveKeys.get(param.relationId);
      if (activeKeys === undefined) {
        activeKeys = new Set();
        this.#magicActiveKeys.set(param.relationId, activeKeys);
      }
      activeKeys.add(lookupKey);
      let tableCount = param.tableRowCountHint;
      if (tableCount === undefined) {
        const extRel = options.externalRelations?.[param.relationId];
        if (extRel !== undefined) {
          tableCount = extRel.length;
        } else {
          const relSeq = this.#currentRelationSeq(param.relationId);
          const cached = this.#cachedTableCounts.get(param.relationId);
          if (cached !== undefined && cached.seq === relSeq) {
            tableCount = cached.count;
          } else {
            const counted = this.#store.scanRelation(param.relationId).length;
            this.#cachedTableCounts.set(param.relationId, {
              seq: relSeq,
              count: counted,
            });
            tableCount = counted;
          }
        }
      }
      if (
        tableCount > 0 &&
        activeKeys.size > MAGIC_SETS_PROMOTE_RATIO * tableCount
      ) {
        view.magicSetsPromoted = true;
        this.acquireLease(viewId, options.counters);
        const targetMat = paramKey === ""
          ? view.mat!
          : this.#getOrCreateParamMat(
            view,
            paramKey,
            kernelContext,
            viewerTzBucket,
            remoteFrontiers,
            options.counters,
          );
        const res = this.#evaluateTier2(
          view,
          targetMat,
          "Maintained",
          false,
          options,
          boundary,
        );
        return { ...res, magicSetsPromoted: true };
      }
      const res = this.#executeMagicKeyLookup(
        view,
        param.relationId,
        lookupKey,
        options,
        boundary,
      );
      return { ...res, magicSetsPromoted: false };
    }

    // Regime 1: Maintained (`leaseRefCount > 0`).
    if (view.leaseRefCount > 0) {
      if (view.demandState !== "Maintained") {
        this.#removeFromParkedLru(viewId);
        view.demandState = "Maintained";
      }
      let targetMat: MaterializedViewState;
      if (paramKey === "") {
        if (view.mat === undefined) {
          const checkpoint = this.#store.loadMatCheckpoint(
            viewId,
            view.def.planHash,
          );
          if (checkpoint !== undefined) {
            view.mat = this.#buildMatFromCheckpoint(
              view,
              checkpoint.atSeq,
              checkpoint.payload,
              options.counters,
            );
            this.#catchUpMatTarget(
              view,
              view.mat,
              viewerTzBucket,
              remoteFrontiers,
              options.counters,
            );
          } else {
            view.mat = this.#buildInitialMat(
              view,
              options.counters,
              undefined,
              viewerTzBucket,
              remoteFrontiers,
            );
          }
        }
        targetMat = view.mat;
      } else {
        targetMat = this.#getOrCreateParamMat(
          view,
          paramKey,
          kernelContext,
          viewerTzBucket,
          remoteFrontiers,
          options.counters,
        );
      }
      const frontier = targetMat.frontier;
      const relationsUnchanged = this.#relationsMatchFrontier(
        storeBoundRels,
        frontier.boundRelationSeqs,
      );
      const remoteUnchanged = this.#recordsEqual(
        frontier.remoteFrontiers,
        remoteFrontiers,
      );
      const policyUnchanged = frontier.policyEpoch === this.#policyEpoch &&
        frontier.policyEpoch === options.actorContext.policyEpoch;
      const tzUnchanged = frontier.viewerTzBucket === viewerTzBucket;
      const notExpired = options.actorContext.nowSec < frontier.validUntilSec;
      const cacheableActor = options.includeUserPartitionDid === undefined &&
        options.actorContext.singleUseGrants === undefined &&
        (options.actorContext.valueRefDischarges?.length ?? 0) === 0;
      const cacheKey = this.#viewerResultCacheKey(
        viewerKey,
        options,
        paramKey,
        tier2ExtKey,
      );

      if (
        relationsUnchanged &&
        remoteUnchanged &&
        policyUnchanged &&
        tzUnchanged &&
        notExpired &&
        cacheableActor
      ) {
        const cached = targetMat.viewerCache.get(cacheKey);
        if (cached !== undefined) {
          return {
            ...cached,
            demandState: "Maintained",
            frontierHit: true,
          };
        }
      }

      this.#catchUpMatTarget(
        view,
        targetMat,
        viewerTzBucket,
        remoteFrontiers,
        options.counters,
        paramKey === "" ? undefined : kernelContext,
      );
      const res = this.#evaluateTier2(
        view,
        targetMat,
        "Maintained",
        false,
        options,
        boundary,
      );
      if (cacheableActor) {
        targetMat.viewerCache.set(cacheKey, res);
      }
      return res;
    }

    // Regimes 2 & 3: Parked (`leaseRefCount === 0`, bounded LRU grace cache).
    if (
      view.demandState === "Parked" &&
      (view.mat !== undefined || view.paramMats.size > 0)
    ) {
      this.#touchParkedLru(viewId);
      const targetMat = paramKey === ""
        ? (view.mat ??
          (view.mat = this.#buildInitialMat(view, options.counters)))
        : this.#getOrCreateParamMat(
          view,
          paramKey,
          kernelContext,
          viewerTzBucket,
          remoteFrontiers,
          options.counters,
        );
      const frontier = targetMat.frontier;
      const relationsUnchanged = this.#relationsMatchFrontier(
        storeBoundRels,
        frontier.boundRelationSeqs,
      );
      const remoteUnchanged = this.#recordsEqual(
        frontier.remoteFrontiers,
        remoteFrontiers,
      );
      const policyUnchanged = frontier.policyEpoch === this.#policyEpoch &&
        frontier.policyEpoch === options.actorContext.policyEpoch;
      const tzUnchanged = frontier.viewerTzBucket === viewerTzBucket;
      const notExpired = options.actorContext.nowSec < frontier.validUntilSec;

      const cacheKey = this.#viewerResultCacheKey(
        viewerKey,
        options,
        paramKey,
        tier2ExtKey,
      );
      if (
        relationsUnchanged &&
        remoteUnchanged &&
        policyUnchanged &&
        tzUnchanged &&
        notExpired &&
        options.includeUserPartitionDid === undefined
      ) {
        const cached = targetMat.viewerCache.get(cacheKey);
        if (cached !== undefined) {
          return {
            ...cached,
            demandState: "Parked",
            frontierHit: true,
          };
        }
      }

      if (!relationsUnchanged) {
        this.#catchUpMatTarget(
          view,
          targetMat,
          viewerTzBucket,
          remoteFrontiers,
          options.counters,
          paramKey === "" ? undefined : kernelContext,
        );
      } else {
        targetMat.viewerCache.clear();
        targetMat.frontier = {
          boundRelationSeqs: frontier.boundRelationSeqs,
          remoteFrontiers: { ...remoteFrontiers },
          policyEpoch: this.#policyEpoch,
          viewerTzBucket,
          validUntilSec: this.#computeViewValidUntil(view, targetMat),
        };
      }

      const res = this.#evaluateTier2(
        view,
        targetMat,
        "Parked",
        false,
        options,
        boundary,
      );
      if (options.includeUserPartitionDid === undefined) {
        targetMat.viewerCache.set(cacheKey, res);
      }
      return res;
    }

    // Regime 4: Cold one-shot unmaterialized pull (0 WAL writes, 0 retained mat).
    const fastCold = this.#tryEvaluateColdStreaming(
      view,
      options,
      boundary,
      kernelContext,
    );
    if (fastCold !== undefined) {
      return fastCold;
    }
    const ephemeralMat = this.#buildInitialMat(
      view,
      options.counters,
      paramKey === "" ? undefined : kernelContext,
    );
    const res = this.#evaluateTier2(
      view,
      ephemeralMat,
      "Cold",
      false,
      options,
      boundary,
    );
    return res;
  }

  /**
   * Fused zero-allocation streaming evaluator for `"Cold"` one-shot linear
   * `scan -> (filter | map_project)* -> aggregate(count, [])?` pulls (`0`
   * intermediate `Map`s, `0` WAL writes, `0` retained `mat` state).
   */
  #tryEvaluateColdStreaming(
    view: ViewRecord,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
    kernelContext?: KernelEvalContext,
  ): ViewPullResult | undefined {
    if (options.includeUserPartitionDid !== undefined) {
      return undefined;
    }
    if (view.topoOrder.length === 0 || view.topoOrder[0].kind !== "scan") {
      return undefined;
    }
    const rootId = view.def.rootOperatorId;
    const lastOp = view.topoOrder[view.topoOrder.length - 1];
    if (lastOp.operatorId !== rootId) {
      return undefined;
    }
    const isTerminalCountAgg = lastOp.kind === "aggregate" &&
      lastOp.groupBySlots.length === 0 &&
      lastOp.aggKind === "count" &&
      (lastOp.measures === undefined || lastOp.measures.length === 0);
    const pipeEnd = isTerminalCountAgg
      ? view.topoOrder.length - 1
      : view.topoOrder.length;
    for (let i = 1; i < pipeEnd; i++) {
      const k = view.topoOrder[i].kind;
      if (k !== "filter" && k !== "map_project") {
        return undefined;
      }
    }
    const rowMode = options.rowModeOverride ??
      (isTerminalCountAgg ? lastOp.rowMode : "fail");
    if (rowMode === "cleared" && this.#resolveSkipPolicy(view) !== "audited") {
      return {
        status: "refused",
        reason: "SKIP_POLICY_FORBIDDEN",
        demandState: "Cold",
        frontierHit: false,
        rows: [],
        effectiveConfId: PUBLIC_CONF_ID,
        effectiveIntegId: EMPTY_INTEG_ID,
        quarantinedRows: [],
      };
    }

    const scanOp = view.topoOrder[0];
    const baseTuples = options.externalRelations?.[scanOp.relationId] ??
      this.#tryLoadIndexedScanTuples(
        view,
        scanOp,
        options.counters,
        kernelContext,
      )?.tuples ??
      this.#store.scanRelation(scanOp.relationId, {
        counters: options.counters,
      });
    const quarantinedRows: QuarantinedRowRecord[] = [];
    const rows: ViewOutputRow[] = [];
    const confInterner = this.#cfcEngine.confInterner;
    let effectiveConfId = PUBLIC_CONF_ID;
    let effectiveIntegId: IntegRecordId | undefined;
    let skippedCount = 0;
    let clearedCount = 0;

    let cachedHeaderConfKey = -1;
    let cachedHeaderIntegKey = -1;
    let cachedBoundaryPermitted = false;
    let cachedEffectiveConf = PUBLIC_CONF_ID;
    const cacheableBoundary =
      options.actorContext.singleUseGrants === undefined &&
      (options.actorContext.valueRefDischarges?.length ?? 0) === 0;

    outer:
    for (let idx = 0; idx < baseTuples.length; idx++) {
      let current = baseTuples[idx];
      for (let step = 1; step < pipeEnd; step++) {
        const op = view.topoOrder[step];
        if (op.kind === "filter") {
          const pred = this.#evalPredicate(
            view,
            op,
            current,
            options.counters,
            kernelContext,
          );
          if (!pred.ok) {
            quarantinedRows.push({
              operatorId: op.operatorId,
              primaryKey: current.primaryKey,
              confId: current.header.derivedConfId,
              faultCode: pred.faultCode,
              message: pred.message,
            });
            continue outer;
          }
          if (!pred.passed) {
            continue outer;
          }
          if (pred.extraConfId !== PUBLIC_CONF_ID) {
            current = this.#withJoinedDerivedConf(
              current,
              pred.extraConfId,
              options.counters,
            );
          }
        } else if (op.kind === "map_project") {
          const proj = this.#evalProject(
            view,
            op,
            current,
            options.counters,
            kernelContext,
          );
          if (!proj.ok) {
            quarantinedRows.push({
              operatorId: op.operatorId,
              primaryKey: current.primaryKey,
              confId: current.header.derivedConfId,
              faultCode: proj.faultCode,
              message: proj.message,
            });
            continue outer;
          }
          current = proj.tuple;
        }
      }

      const rowConf = this.#rowEffectiveConf(current, options.counters);
      const rowInteg = current.header.derivedIntegId;
      let permitted: boolean;
      let outRowConf: ConfClassId;

      if (
        cacheableBoundary &&
        rowConf === cachedHeaderConfKey &&
        rowInteg === cachedHeaderIntegKey
      ) {
        permitted = cachedBoundaryPermitted;
        outRowConf = cachedEffectiveConf;
      } else {
        const check = this.#cfcEngine.checkBoundary(
          {
            exchangedConfId: rowConf,
            derivedIntegId: rowInteg,
            boundary,
            actorContext: options.actorContext,
          },
          options.counters,
        );
        permitted = check.permitted;
        outRowConf = check.effectiveConfId;
        if (cacheableBoundary) {
          cachedHeaderConfKey = rowConf;
          cachedHeaderIntegKey = rowInteg;
          cachedBoundaryPermitted = permitted;
          cachedEffectiveConf = outRowConf;
        }
      }

      if (!permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            reason: "UNCLEARED_CONTRIBUTING_STRATUM",
            demandState: "Cold",
            frontierHit: false,
            rows: [],
            effectiveConfId: PUBLIC_CONF_ID,
            effectiveIntegId: EMPTY_INTEG_ID,
            quarantinedRows,
          };
        }
        skippedCount += 1;
        continue;
      }

      const contribConf = isTerminalCountAgg ? rowConf : outRowConf;
      if (contribConf !== effectiveConfId) {
        effectiveConfId = confInterner.joinConf(
          effectiveConfId,
          contribConf,
          options.counters,
        );
      }
      if (effectiveIntegId === undefined) {
        effectiveIntegId = rowInteg;
      } else if (effectiveIntegId !== rowInteg) {
        effectiveIntegId = this.#cfcEngine.integTable.meetBranchPc(
          effectiveIntegId,
          rowInteg,
        );
      }

      if (isTerminalCountAgg) {
        clearedCount += 1;
      } else {
        rows.push({
          primaryKey: current.primaryKey,
          values: current.values,
          confId: outRowConf,
          integId: rowInteg,
          createdSeq: current.createdSeq,
          opIdx: current.opIdx,
        });
      }
    }

    if (isTerminalCountAgg && clearedCount > 0) {
      rows.push({
        primaryKey: canonicalKeyString([]),
        values: [BigInt(clearedCount)],
        confId: effectiveConfId,
        integId: effectiveIntegId ?? EMPTY_INTEG_ID,
        createdSeq: 0,
        opIdx: 0,
      });
    }

    const skipAuditRecord = this.#maybeRecordSkipAudit(
      view,
      options,
      skippedCount,
    );
    return {
      status: "ok",
      demandState: "Cold",
      frontierHit: false,
      rows,
      effectiveConfId,
      effectiveIntegId: effectiveIntegId ?? EMPTY_INTEG_ID,
      quarantinedRows,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
    };
  }

  /**
   * Opens a gap-free subscription via atomic `pin-snapshot + log-cursor`
   * handoff so buffered and live updates strictly `> snapshotSeq` stream with
   * sequence deduplication (`0` missed or duplicated updates).
   */
  openSubscriptionWithHandoff(
    viewId: string,
    options: ViewPullOptions,
    onDelta: (event: SubscriptionDeltaEvent) => void,
    onDuringHandoff?: () => void,
  ): SubscriptionHandle {
    this.#requireView(viewId);
    const snapshotSeq = this.#store.headSeq();
    this.acquireLease(viewId, options.counters);
    const initialResult = this.pull(viewId, options);
    const subId = this.#nextSubscriberId++;
    const buffered: SubscriptionDeltaEvent[] = [];
    let buffering = onDuringHandoff !== undefined;

    this.#subscribers.set(subId, {
      id: subId,
      viewId,
      options,
      onDelta: (event) => {
        if (buffering) {
          buffered.push(event);
        } else {
          onDelta(event);
        }
      },
      lastDeliveredSeq: snapshotSeq,
    });

    if (onDuringHandoff !== undefined) {
      onDuringHandoff();
      buffering = false;
      for (const ev of buffered) {
        if (ev.committedSeq > snapshotSeq) {
          onDelta(ev);
        }
      }
    }

    return {
      snapshotSeq,
      initialResult,
      unsubscribe: () => {
        if (this.#subscribers.delete(subId)) {
          this.releaseLease(viewId);
        }
      },
    };
  }

  /** Helper returning `ViewRecord` or throwing on unknown `viewId`. */
  #requireView(viewId: string): ViewRecord {
    const view = this.#views.get(viewId);
    if (view === undefined) {
      throw new Error(`Unknown view ${viewId}`);
    }
    return view;
  }

  /** Helper returning current shared sequence for `relationId`. */
  #currentRelationSeq(relationId: RelationId): SeqNo {
    if (
      "relationHeadSeq" in this.#store &&
      typeof this.#store.relationHeadSeq === "function"
    ) {
      return this.#store.relationHeadSeq(relationId);
    }
    return this.#trackedRelationSeqs.get(relationId) ?? this.#store.headSeq();
  }

  /** Helper checking whether all bound relations match `frontierSeqs`. */
  #relationsMatchFrontier(
    boundRelations: readonly RelationId[],
    frontierSeqs: Readonly<Record<number, SeqNo>>,
  ): boolean {
    for (const relId of boundRelations) {
      if ((frontierSeqs[relId] ?? 0) !== this.#currentRelationSeq(relId)) {
        return false;
      }
    }
    return true;
  }

  /** Helper comparing two `Record<string, SeqNo>` frontier maps. */
  #recordsEqual(
    a: Readonly<Record<string, SeqNo>>,
    b: Readonly<Record<string, SeqNo>>,
  ): boolean {
    const keysA = Object.keys(a);
    const keysB = Object.keys(b);
    if (keysA.length !== keysB.length) return false;
    for (const k of keysA) {
      if (a[k] !== b[k]) return false;
    }
    return true;
  }

  /** Helper returning bound relations backed by `this.#store` (excluding `externalRelations`). */
  #storeBoundRelations(
    view: ViewRecord,
    options: ViewPullOptions,
  ): readonly RelationId[] {
    if (options.externalRelations === undefined) {
      return view.boundRelations;
    }
    return view.boundRelations.filter(
      (r) => options.externalRelations![r] === undefined,
    );
  }

  /** Helper returning or creating a bounded LRU parameterized `MaterializedViewState`. */
  #getOrCreateParamMat(
    view: ViewRecord,
    paramKey: string,
    context: KernelEvalContext,
    viewerTzBucket: string,
    remoteFrontiers: Readonly<Record<string, SeqNo>>,
    counters?: WorkCounters,
  ): MaterializedViewState {
    const existing = view.paramMats.get(paramKey);
    if (existing !== undefined) {
      view.paramMats.delete(paramKey);
      view.paramMats.set(paramKey, existing);
      return existing.mat;
    }
    const mat = this.#buildInitialMat(
      view,
      counters,
      context,
      viewerTzBucket,
      remoteFrontiers,
    );
    view.paramMats.set(paramKey, { paramKey, mat, context });
    while (view.paramMats.size > MAX_PARAM_MATS_PER_VIEW) {
      const oldestKey = view.paramMats.keys().next().value;
      if (oldestKey === undefined) break;
      view.paramMats.delete(oldestKey);
    }
    return mat;
  }

  /** Helper checking whether `relId` is only read indirectly via `declaredReadRelations`. */
  #isKernelReadOnlyRelation(view: ViewRecord, relId: RelationId): boolean {
    const ops = view.relationToOps.get(relId);
    if (ops === undefined || ops.length === 0) return false;
    for (const opId of ops) {
      const op = view.opById.get(opId);
      if (
        (op?.kind === "scan" && op.relationId === relId) ||
        (op?.kind === "left_aspect_join" && op.statementRelationId === relId)
      ) {
        return false;
      }
    }
    return true;
  }

  /** Helper updating LRU order for `"Parked"` views and evicting oldest if full. */
  #touchParkedLru(viewId: string): void {
    this.#removeFromParkedLru(viewId);
    this.#parkedLru.push(viewId);
    while (this.#parkedLru.length > this.#maxParkedViews) {
      const oldestId = this.#parkedLru.shift();
      if (oldestId !== undefined) {
        const evicted = this.#views.get(oldestId);
        if (evicted !== undefined && evicted.leaseRefCount === 0) {
          evicted.mat = undefined;
          evicted.paramMats.clear();
          evicted.demandState = "Cold";
        }
      }
    }
  }

  /** Helper removing `viewId` from `#parkedLru`. */
  #removeFromParkedLru(viewId: string): void {
    const idx = this.#parkedLru.indexOf(viewId);
    if (idx !== -1) {
      this.#parkedLru.splice(idx, 1);
    }
  }

  /** Helper propagating shared commit deltas only to `"Maintained"` views. */
  #onSharedDeltasCommitted(
    deltas: readonly ZSetDelta[],
    committedSeq: SeqNo,
    counters?: WorkCounters,
  ): void {
    const deltasByRel = new Map<RelationId, ZSetDelta[]>();
    for (const delta of deltas) {
      this.#trackedRelationSeqs.set(delta.relationId, committedSeq);
      this.#applyDeltaToSlotIndex(delta, committedSeq);
      let list = deltasByRel.get(delta.relationId);
      if (list === undefined) {
        list = [];
        deltasByRel.set(delta.relationId, list);
      }
      list.push(delta);
    }

    const applyToTarget = (
      view: ViewRecord,
      targetMat: MaterializedViewState,
      context?: KernelEvalContext,
    ): boolean => {
      let touched = false;
      let indirectKeyTouched = false;
      const nextFrontierSeqs: Record<number, SeqNo> = {
        ...targetMat.frontier.boundRelationSeqs,
      };
      for (const [relId, relDeltas] of deltasByRel) {
        if (!view.relationToOps.has(relId)) {
          continue;
        }
        if (context?.externalRelations?.[relId] !== undefined) {
          continue;
        }
        touched = true;
        if (!this.#isKernelReadOnlyRelation(view, relId)) {
          this.#applyRelationDeltasToMat(
            view,
            targetMat,
            relId,
            relDeltas,
            counters,
            context,
          );
        }
        if (targetMat.indexedScans !== undefined) {
          for (const binding of targetMat.indexedScans.values()) {
            if (binding.keyReadRelations.has(relId)) {
              indirectKeyTouched = true;
            }
          }
        }
        nextFrontierSeqs[relId] = committedSeq;
      }
      if (!touched) {
        return false;
      }
      if (indirectKeyTouched) {
        this.#refreshIndexedScansIfKeysChanged(
          view,
          targetMat,
          counters,
          context,
        );
      }
      targetMat.viewerCache.clear();
      targetMat.frontier = {
        ...targetMat.frontier,
        boundRelationSeqs: nextFrontierSeqs,
        validUntilSec: this.#computeViewValidUntil(view, targetMat),
      };
      return true;
    };

    const updatedViews = new Set<string>();
    for (const view of this.#views.values()) {
      // Commits perform zero work on Parked or Cold views.
      if (view.demandState !== "Maintained") {
        continue;
      }
      let viewTouched = false;
      if (view.mat !== undefined) {
        if (applyToTarget(view, view.mat)) {
          viewTouched = true;
        }
      }
      for (const entry of view.paramMats.values()) {
        if (applyToTarget(view, entry.mat, entry.context)) {
          viewTouched = true;
        }
      }
      if (viewTouched) {
        updatedViews.add(view.def.viewId);
      }
    }

    for (const cursor of this.#subscribers.values()) {
      if (committedSeq <= cursor.lastDeliveredSeq) {
        continue;
      }
      cursor.lastDeliveredSeq = committedSeq;
      if (updatedViews.has(cursor.viewId)) {
        const result = this.pull(cursor.viewId, cursor.options);
        cursor.onDelta({
          committedSeq,
          viewId: cursor.viewId,
          result,
        });
      }
    }
  }

  /** Helper initializing empty `MaterializedViewState`. */
  #createEmptyMat(
    view: ViewRecord,
    frontierSeqs: Record<number, SeqNo>,
    viewerTzBucket = "UTC",
    remoteFrontiers: Readonly<Record<string, SeqNo>> = {},
    indexedScans?: Map<string, IndexedScanBinding>,
  ): MaterializedViewState {
    const operatorStates = new Map<string, OperatorState>();
    for (const op of view.topoOrder) {
      operatorStates.set(op.operatorId, this.#createOperatorState(op));
    }
    return {
      operatorStates,
      frontier: {
        boundRelationSeqs: frontierSeqs,
        remoteFrontiers: { ...remoteFrontiers },
        policyEpoch: this.#policyEpoch,
        viewerTzBucket,
        validUntilSec: Infinity,
      },
      viewerCache: new Map(),
      ...(indexedScans !== undefined ? { indexedScans } : {}),
    };
  }

  /** Helper creating initial empty state for one operator. */
  #createOperatorState(op: GraphOperator): OperatorState {
    switch (op.kind) {
      case "scan":
        return { kind: "scan", rows: new Map() };
      case "filter":
        return {
          kind: "filter",
          rows: new Map(),
          quarantined: new Map(),
        };
      case "map_project":
        return {
          kind: "map_project",
          rows: new Map(),
          quarantined: new Map(),
        };
      case "inner_join":
        return {
          kind: "inner_join",
          state: {
            left: { rowsByPk: new Map(), pksByJoinKey: new Map() },
            right: { rowsByPk: new Map(), pksByJoinKey: new Map() },
            outputRows: new Map(),
          },
        };
      case "left_join":
        return {
          kind: "left_join",
          state: {
            left: { rowsByPk: new Map(), pksByJoinKey: new Map() },
            right: { rowsByPk: new Map(), pksByJoinKey: new Map() },
          },
        };
      case "left_aspect_join":
        return {
          kind: "left_aspect_join",
          state: { leftRows: new Map() },
        };
      case "aggregate":
        return {
          kind: "aggregate",
          groups: new Map(),
          activeDirectClasses: new Set(),
        };
      case "top_k":
        return {
          kind: "top_k",
          state: { rowsByPk: new Map(), sortedRows: [], dirty: false },
        };
      case "distinct":
        return { kind: "distinct", keys: new Map() };
    }
  }

  /** Helper building initial `mat` state from `TupleStore` or `externalRelations`. */
  #buildInitialMat(
    view: ViewRecord,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
    viewerTzBucket = "UTC",
    remoteFrontiers: Readonly<Record<string, SeqNo>> = {},
  ): MaterializedViewState {
    const frontierSeqs: Record<number, SeqNo> = {};
    for (const relId of view.boundRelations) {
      const ext = kernelContext?.externalRelations?.[relId];
      if (ext !== undefined) {
        let maxSeq = 0;
        for (const t of ext) {
          if (t.updatedSeq > maxSeq) maxSeq = t.updatedSeq;
        }
        frontierSeqs[relId] = maxSeq;
      } else {
        frontierSeqs[relId] = this.#currentRelationSeq(relId);
      }
    }
    const indexedScans = new Map<string, IndexedScanBinding>();
    const mat = this.#createEmptyMat(
      view,
      frontierSeqs,
      viewerTzBucket,
      remoteFrontiers,
      indexedScans,
    );
    const scannedRels = new Set<RelationId>();
    for (const op of view.topoOrder) {
      if (op.kind === "scan" && !scannedRels.has(op.relationId)) {
        scannedRels.add(op.relationId);
        const ext = kernelContext?.externalRelations?.[op.relationId];
        if (
          ext !== undefined &&
          !view.tier1ConsumedRelations.has(op.relationId) &&
          op.operatorId !== view.def.rootOperatorId
        ) {
          continue;
        }
        let tuples: readonly StoredTuple[];
        if (ext !== undefined) {
          tuples = ext;
        } else {
          const sameRelScans = view.topoOrder.filter(
            (s): s is Extract<GraphOperator, { readonly kind: "scan" }> =>
              s.kind === "scan" && s.relationId === op.relationId,
          );
          const indexed = sameRelScans.length === 1
            ? this.#tryLoadIndexedScanTuples(
              view,
              op,
              counters,
              kernelContext,
            )
            : undefined;
          if (indexed !== undefined) {
            indexedScans.set(op.operatorId, indexed.binding);
            tuples = indexed.tuples;
          } else {
            tuples = this.#store.scanRelation(op.relationId, { counters });
          }
        }
        const deltas: ZSetDelta[] = tuples.map((tuple) => ({
          relationId: op.relationId,
          tuple,
          weight: 1,
        }));
        this.#applyRelationDeltasToMat(
          view,
          mat,
          op.relationId,
          deltas,
          counters,
          kernelContext,
        );
      }
    }
    mat.frontier = {
      ...mat.frontier,
      validUntilSec: this.#computeViewValidUntil(view, mat),
    };
    return mat;
  }

  /** Helper restoring `mat` directly from a binary checkpoint payload. */
  #buildMatFromCheckpoint(
    view: ViewRecord,
    atSeq: SeqNo,
    payload: Uint8Array,
    counters?: WorkCounters,
  ): MaterializedViewState {
    const r = new ByteReader(payload);
    const seqCount = r.readU32();
    const checkpointRelSeqs: Record<number, SeqNo> = {};
    for (let i = 0; i < seqCount; i++) {
      const relId = r.readU32();
      const seq = Number(r.readU64());
      checkpointRelSeqs[relId] = seq;
    }
    for (const relId of view.boundRelations) {
      if (checkpointRelSeqs[relId] === undefined) {
        checkpointRelSeqs[relId] = atSeq;
      }
    }
    const tupleCount = r.readU32();
    const deltasByRel = new Map<RelationId, ZSetDelta[]>();
    for (let i = 0; i < tupleCount; i++) {
      const relId = r.readU32();
      const encodedBytes = r.readBytes();
      const tuple = decodeBinaryTuple(encodedBytes);
      let list = deltasByRel.get(relId);
      if (list === undefined) {
        list = [];
        deltasByRel.set(relId, list);
      }
      list.push({ relationId: relId, tuple, weight: 1 });
    }
    let truncatedCutoffTuple: StoredTuple | undefined;
    if (r.position < payload.byteLength) {
      const hasCutoff = r.readU8();
      if (hasCutoff === 1) {
        truncatedCutoffTuple = decodeBinaryTuple(r.readBytes());
      }
    }
    const mat = this.#createEmptyMat(view, checkpointRelSeqs);
    for (const [relId, deltas] of deltasByRel) {
      this.#applyRelationDeltasToMat(view, mat, relId, deltas, counters);
    }
    if (truncatedCutoffTuple !== undefined) {
      const truncSpec = this.#findCheckpointTruncatableTopK(view);
      const targetOpId = truncSpec?.topKOp.operatorId ??
        view.def.rootOperatorId;
      const topState = mat.operatorStates.get(targetOpId);
      if (topState?.kind === "top_k") {
        topState.state.truncatedCutoffTuple = truncatedCutoffTuple;
      }
    }
    return mat;
  }

  /** Helper catching up `mat` using `readAspectDeltasSince` for changed relations. */
  #catchUpMatTarget(
    view: ViewRecord,
    mat: MaterializedViewState,
    viewerTzBucket: string,
    remoteFrontiers: Readonly<Record<string, SeqNo>> | undefined,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ): void {
    const nextSeqs: Record<number, SeqNo> = {
      ...mat.frontier.boundRelationSeqs,
    };
    let changed = false;
    let indirectKeyTouched = false;

    for (const relId of view.boundRelations) {
      if (kernelContext?.externalRelations?.[relId] !== undefined) {
        continue;
      }
      const parkedSeq = nextSeqs[relId] ?? 0;
      const currentSeq = this.#currentRelationSeq(relId);
      if (parkedSeq < currentSeq) {
        if (!this.#isKernelReadOnlyRelation(view, relId)) {
          const deltas = this.#store.readAspectDeltasSince(
            relId,
            parkedSeq,
            counters,
          );
          if (deltas.length > 0) {
            this.#applyRelationDeltasToMat(
              view,
              mat,
              relId,
              deltas,
              counters,
              kernelContext,
            );
          }
        }
        if (mat.indexedScans !== undefined) {
          for (const binding of mat.indexedScans.values()) {
            if (binding.keyReadRelations.has(relId)) {
              indirectKeyTouched = true;
            }
          }
        }
        nextSeqs[relId] = currentSeq;
        changed = true;
      }
    }

    if (indirectKeyTouched) {
      this.#refreshIndexedScansIfKeysChanged(
        view,
        mat,
        counters,
        kernelContext,
      );
    }

    const nextRemoteFrontiers = remoteFrontiers !== undefined
      ? { ...remoteFrontiers }
      : mat.frontier.remoteFrontiers;
    if (
      changed ||
      !this.#recordsEqual(mat.frontier.remoteFrontiers, nextRemoteFrontiers) ||
      mat.frontier.policyEpoch !== this.#policyEpoch ||
      mat.frontier.viewerTzBucket !== viewerTzBucket
    ) {
      mat.viewerCache.clear();
    }
    mat.frontier = {
      boundRelationSeqs: nextSeqs,
      remoteFrontiers: nextRemoteFrontiers,
      policyEpoch: this.#policyEpoch,
      viewerTzBucket,
      validUntilSec: this.#computeViewValidUntil(view, mat),
    };
  }

  /** Helper propagating `deltas` for `relId` through Tier-1 operators in `view.topoOrder`. */
  #applyRelationDeltasToMat(
    view: ViewRecord,
    mat: MaterializedViewState,
    relId: RelationId,
    deltas: readonly ZSetDelta[],
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ): void {
    if (deltas.length === 0) return;
    const outDeltasByOp = new Map<string, ZSetDelta[]>();

    for (const op of view.topoOrder) {
      if (op.kind === "scan") {
        if (op.relationId !== relId) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "scan") {
          const indexedBinding = mat.indexedScans?.get(op.operatorId);
          const out: ZSetDelta[] = [];
          for (const d of deltas) {
            if (d.weight === 1) {
              const matchesIndex = indexedBinding === undefined ||
                this.#tupleMatchesIndexedDisjuncts(
                  d.tuple,
                  indexedBinding.disjunctValues,
                );
              const prev = state.rows.get(d.tuple.primaryKey);
              if (prev !== undefined) {
                if (!matchesIndex) {
                  state.rows.delete(d.tuple.primaryKey);
                }
                out.push({ relationId: relId, tuple: prev, weight: -1 });
              }
              if (matchesIndex) {
                state.rows.set(d.tuple.primaryKey, d.tuple);
                out.push(d);
              }
            } else {
              const prev = state.rows.get(d.tuple.primaryKey);
              if (prev !== undefined) {
                state.rows.delete(d.tuple.primaryKey);
                out.push({ relationId: relId, tuple: prev, weight: -1 });
              }
            }
          }
          outDeltasByOp.set(op.operatorId, out);
        }
        continue;
      }

      if (op.kind === "filter" && view.tier1ExactOps.has(op.operatorId)) {
        const inDeltas = outDeltasByOp.get(op.inputId);
        if (inDeltas === undefined || inDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "filter") {
          const out = this.#applyFilterDeltas(
            view,
            op,
            state,
            inDeltas,
            counters,
            kernelContext,
          );
          outDeltasByOp.set(op.operatorId, out);
        }
      } else if (
        op.kind === "map_project" &&
        view.tier1ExactOps.has(op.operatorId)
      ) {
        const inDeltas = outDeltasByOp.get(op.inputId);
        if (inDeltas === undefined || inDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "map_project") {
          const out = this.#applyMapProjectDeltas(
            view,
            op,
            state,
            inDeltas,
            counters,
            kernelContext,
          );
          outDeltasByOp.set(op.operatorId, out);
        }
      } else if (
        op.kind === "inner_join" &&
        view.tier1ExactOps.has(op.operatorId)
      ) {
        const leftDeltas = outDeltasByOp.get(op.leftInputId) ?? [];
        const rightDeltas = outDeltasByOp.get(op.rightInputId) ?? [];
        if (leftDeltas.length === 0 && rightDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "inner_join") {
          const out = this.#applyInnerJoinDeltas(
            op,
            state.state,
            leftDeltas,
            rightDeltas,
            counters,
          );
          outDeltasByOp.set(op.operatorId, out);
        }
      } else if (
        op.kind === "left_join" &&
        view.tier1ExactOps.has(op.leftInputId) &&
        view.tier1ExactOps.has(op.rightInputId)
      ) {
        const leftDeltas = outDeltasByOp.get(op.leftInputId) ?? [];
        const rightDeltas = outDeltasByOp.get(op.rightInputId) ?? [];
        if (leftDeltas.length === 0 && rightDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "left_join") {
          this.#applyLeftJoinDeltas(op, state.state, leftDeltas, rightDeltas);
        }
      } else if (
        op.kind === "left_aspect_join" &&
        view.tier1ExactOps.has(op.leftInputId)
      ) {
        const leftDeltas = outDeltasByOp.get(op.leftInputId) ?? [];
        if (leftDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "left_aspect_join") {
          for (const d of leftDeltas) {
            if (d.weight === 1) {
              state.state.leftRows.set(d.tuple.primaryKey, d.tuple);
            } else {
              state.state.leftRows.delete(d.tuple.primaryKey);
            }
          }
        }
      } else if (
        op.kind === "aggregate" &&
        view.tier1ExactOps.has(op.inputId)
      ) {
        const inDeltas = outDeltasByOp.get(op.inputId);
        if (inDeltas === undefined || inDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "aggregate") {
          this.#applyAggregateDeltas(op, state, inDeltas, counters);
        }
      } else if (op.kind === "top_k" && view.tier1ExactOps.has(op.inputId)) {
        const inDeltas = outDeltasByOp.get(op.inputId);
        if (inDeltas === undefined || inDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "top_k") {
          this.#applyTopKDeltas(op, state.state, inDeltas);
        }
      } else if (op.kind === "distinct" && view.tier1ExactOps.has(op.inputId)) {
        const inDeltas = outDeltasByOp.get(op.inputId);
        if (inDeltas === undefined || inDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "distinct") {
          this.#applyDistinctDeltas(op, state, inDeltas);
        }
      }
    }
  }

  /** Helper evaluating `filter` deltas with per-tuple fault quarantine. */
  #applyFilterDeltas(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "filter" }>,
    state: Extract<OperatorState, { readonly kind: "filter" }>,
    inDeltas: readonly ZSetDelta[],
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ): ZSetDelta[] {
    const out: ZSetDelta[] = [];
    for (const d of inDeltas) {
      const pk = d.tuple.primaryKey;
      if (d.weight === -1) {
        state.quarantined.delete(pk);
        const prev = state.rows.get(pk);
        if (prev !== undefined) {
          state.rows.delete(pk);
          out.push({ relationId: d.relationId, tuple: prev, weight: -1 });
        }
        continue;
      }

      const evalRes = this.#evalPredicate(
        view,
        op,
        d.tuple,
        counters,
        kernelContext,
      );
      if (!evalRes.ok) {
        state.quarantined.set(pk, {
          operatorId: op.operatorId,
          primaryKey: pk,
          confId: d.tuple.header.derivedConfId,
          faultCode: evalRes.faultCode,
          message: evalRes.message,
        });
        const prev = state.rows.get(pk);
        if (prev !== undefined) {
          state.rows.delete(pk);
          out.push({ relationId: d.relationId, tuple: prev, weight: -1 });
        }
        continue;
      }

      state.quarantined.delete(pk);
      if (evalRes.passed) {
        const stamped = evalRes.extraConfId === PUBLIC_CONF_ID
          ? d.tuple
          : this.#withJoinedDerivedConf(d.tuple, evalRes.extraConfId, counters);
        state.rows.set(pk, stamped);
        out.push({ relationId: d.relationId, tuple: stamped, weight: 1 });
      }
    }
    return out;
  }

  /** Helper evaluating `map_project` deltas with per-tuple fault quarantine. */
  #applyMapProjectDeltas(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "map_project" }>,
    state: Extract<OperatorState, { readonly kind: "map_project" }>,
    inDeltas: readonly ZSetDelta[],
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ): ZSetDelta[] {
    const out: ZSetDelta[] = [];
    for (const d of inDeltas) {
      const pk = d.tuple.primaryKey;
      if (d.weight === -1) {
        state.quarantined.delete(pk);
        const prev = state.rows.get(pk);
        if (prev !== undefined) {
          state.rows.delete(pk);
          out.push({ relationId: d.relationId, tuple: prev, weight: -1 });
        }
        continue;
      }

      const evalRes = this.#evalProject(
        view,
        op,
        d.tuple,
        counters,
        kernelContext,
      );
      if (!evalRes.ok) {
        state.quarantined.set(pk, {
          operatorId: op.operatorId,
          primaryKey: pk,
          confId: d.tuple.header.derivedConfId,
          faultCode: evalRes.faultCode,
          message: evalRes.message,
        });
        const prev = state.rows.get(pk);
        if (prev !== undefined) {
          state.rows.delete(pk);
          out.push({ relationId: d.relationId, tuple: prev, weight: -1 });
        }
        continue;
      }

      state.quarantined.delete(pk);
      state.rows.set(pk, evalRes.tuple);
      out.push({ relationId: d.relationId, tuple: evalRes.tuple, weight: 1 });
    }
    return out;
  }

  /** Helper indexing a tuple insertion or retraction into a `JoinSideState`. */
  #indexJoinSide(
    side: JoinSideState,
    keySlot: SlotId,
    tuple: StoredTuple,
    weight: 1 | -1,
  ): string {
    const joinKey = canonicalKeyString([tuple.values[keySlot] ?? null]);
    if (weight === 1) {
      side.rowsByPk.set(tuple.primaryKey, tuple);
      let pks = side.pksByJoinKey.get(joinKey);
      if (pks === undefined) {
        pks = new Set();
        side.pksByJoinKey.set(joinKey, pks);
      }
      pks.add(tuple.primaryKey);
    } else {
      side.rowsByPk.delete(tuple.primaryKey);
      const pks = side.pksByJoinKey.get(joinKey);
      if (pks !== undefined) {
        pks.delete(tuple.primaryKey);
        if (pks.size === 0) side.pksByJoinKey.delete(joinKey);
      }
    }
    return joinKey;
  }

  /** Helper combining matched left and right join tuples with joined CFC labels. */
  #combineJoinedTuples(
    leftTuple: StoredTuple,
    rightTuple: StoredTuple,
    counters?: WorkCounters,
    encodeBytes = true,
  ): StoredTuple {
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const joinedConf = confInterner.joinConf(
      leftTuple.header.derivedConfId,
      rightTuple.header.derivedConfId,
      counters,
    );
    const joinedShape = confInterner.joinConf(
      leftTuple.header.shapeConfId,
      rightTuple.header.shapeConfId,
      counters,
    );
    const joinedLink = confInterner.joinConf(
      leftTuple.header.linkCarriedConfId,
      rightTuple.header.linkCarriedConfId,
      counters,
    );
    const joinedInteg = integTable.meetBranchPc(
      leftTuple.header.derivedIntegId,
      rightTuple.header.derivedIntegId,
    );
    const pk = `${leftTuple.primaryKey}\0${rightTuple.primaryKey}`;
    const slots: TupleSlotMeta[] = [];
    const values: ScalarValue[] = [];
    for (let i = 0; i < leftTuple.slots.length; i++) {
      slots.push({ ...leftTuple.slots[i], slotId: slots.length });
      values.push(leftTuple.values[i]);
    }
    for (let i = 0; i < rightTuple.slots.length; i++) {
      slots.push({ ...rightTuple.slots[i], slotId: slots.length });
      values.push(rightTuple.values[i]);
    }
    const header = createRowLabelHeader({
      declaredConfId: confInterner.joinConf(
        leftTuple.header.declaredConfId,
        rightTuple.header.declaredConfId,
        counters,
      ),
      declaredIntegId: EMPTY_INTEG_ID,
      derivedConfId: joinedConf,
      derivedIntegId: joinedInteg,
      shapeConfId: joinedShape,
      linkCarriedConfId: joinedLink,
    });
    const logical: Omit<StoredTuple, "encodedBytes"> = {
      relationId: leftTuple.relationId,
      descriptorId: leftTuple.descriptorId,
      primaryKey: pk,
      createdSeq: leftTuple.createdSeq,
      opIdx: leftTuple.opIdx,
      updatedSeq: Math.max(leftTuple.updatedSeq, rightTuple.updatedSeq),
      header,
      slots,
      values,
    };
    return {
      ...logical,
      encodedBytes: encodeBytes
        ? encodeBinaryTuple(logical)
        : new Uint8Array(0),
    };
  }

  /** Helper building an unmatched `left_join` default row preserving left CFC labels. */
  #combineLeftDefaultTuple(
    leftTuple: StoredTuple,
    rightDefaults: readonly ScalarValue[],
    leftEffectiveConf: ConfClassId,
  ): StoredTuple {
    const pk = `${leftTuple.primaryKey}\0__null__`;
    const slots: TupleSlotMeta[] = [];
    const values: ScalarValue[] = [];
    for (let i = 0; i < leftTuple.slots.length; i++) {
      slots.push({ ...leftTuple.slots[i], slotId: slots.length });
      values.push(leftTuple.values[i]);
    }
    for (let i = 0; i < rightDefaults.length; i++) {
      slots.push({
        slotId: slots.length,
        confId: leftEffectiveConf,
        integId: leftTuple.header.derivedIntegId,
        lastSlotWriteSeq: leftTuple.updatedSeq,
      });
      values.push(rightDefaults[i]);
    }
    const header = createRowLabelHeader({
      declaredConfId: leftTuple.header.declaredConfId,
      declaredIntegId: EMPTY_INTEG_ID,
      derivedConfId: leftEffectiveConf,
      derivedIntegId: leftTuple.header.derivedIntegId,
      shapeConfId: leftTuple.header.shapeConfId,
      linkCarriedConfId: leftTuple.header.linkCarriedConfId,
    });
    const logical: Omit<StoredTuple, "encodedBytes"> = {
      relationId: leftTuple.relationId,
      descriptorId: leftTuple.descriptorId,
      primaryKey: pk,
      createdSeq: leftTuple.createdSeq,
      opIdx: leftTuple.opIdx,
      updatedSeq: leftTuple.updatedSeq,
      header,
      slots,
      values,
    };
    return { ...logical, encodedBytes: new Uint8Array(0) };
  }

  /** Helper evaluating `inner_join` deltas incrementally with key-indexed probe. */
  #applyInnerJoinDeltas(
    op: Extract<GraphOperator, { readonly kind: "inner_join" }>,
    state: InnerJoinState,
    leftDeltas: readonly ZSetDelta[],
    rightDeltas: readonly ZSetDelta[],
    counters?: WorkCounters,
  ): ZSetDelta[] {
    const out: ZSetDelta[] = [];

    for (const d of leftDeltas) {
      const joinKey = this.#indexJoinSide(
        state.left,
        op.leftKeySlot,
        d.tuple,
        d.weight,
      );
      const rightPks = state.right.pksByJoinKey.get(joinKey);
      if (rightPks === undefined) continue;
      for (const rPk of rightPks) {
        const outPk = `${d.tuple.primaryKey}\0${rPk}`;
        if (d.weight === 1) {
          const rightTuple = state.right.rowsByPk.get(rPk);
          if (rightTuple === undefined) continue;
          const joined = this.#combineJoinedTuples(
            d.tuple,
            rightTuple,
            counters,
            true,
          );
          state.outputRows.set(outPk, joined);
          out.push({ relationId: d.relationId, tuple: joined, weight: 1 });
        } else {
          const prev = state.outputRows.get(outPk);
          if (prev !== undefined) {
            state.outputRows.delete(outPk);
            out.push({ relationId: d.relationId, tuple: prev, weight: -1 });
          }
        }
      }
    }

    for (const d of rightDeltas) {
      const joinKey = this.#indexJoinSide(
        state.right,
        op.rightKeySlot,
        d.tuple,
        d.weight,
      );
      const leftPks = state.left.pksByJoinKey.get(joinKey);
      if (leftPks === undefined) continue;
      for (const lPk of leftPks) {
        const outPk = `${lPk}\0${d.tuple.primaryKey}`;
        if (d.weight === 1) {
          const leftTuple = state.left.rowsByPk.get(lPk);
          if (leftTuple === undefined) continue;
          const joined = this.#combineJoinedTuples(
            leftTuple,
            d.tuple,
            counters,
            true,
          );
          state.outputRows.set(outPk, joined);
          out.push({
            relationId: leftTuple.relationId,
            tuple: joined,
            weight: 1,
          });
        } else {
          const prev = state.outputRows.get(outPk);
          if (prev !== undefined) {
            state.outputRows.delete(outPk);
            out.push({ relationId: prev.relationId, tuple: prev, weight: -1 });
          }
        }
      }
    }

    return out;
  }

  /** Helper indexing left and right `left_join` inputs for clearance-sound Tier-2 probe. */
  #applyLeftJoinDeltas(
    op: Extract<GraphOperator, { readonly kind: "left_join" }>,
    state: LeftJoinState,
    leftDeltas: readonly ZSetDelta[],
    rightDeltas: readonly ZSetDelta[],
  ): void {
    for (const d of leftDeltas) {
      this.#indexJoinSide(state.left, op.leftKeySlot, d.tuple, d.weight);
    }
    for (const d of rightDeltas) {
      this.#indexJoinSide(state.right, op.rightKeySlot, d.tuple, d.weight);
    }
  }

  /**
   * Helper maintaining `TopKState` in `O(|Δ| log N)` via binary search for
   * small delta batches and deferring to bulk TimSort on large initial loads.
   */
  #applyTopKDeltas(
    op: Extract<GraphOperator, { readonly kind: "top_k" }>,
    topState: TopKState,
    inDeltas: readonly ZSetDelta[],
  ): void {
    if (topState.dirty || inDeltas.length > 32) {
      for (const d of inDeltas) {
        if (d.weight === 1) {
          topState.rowsByPk.set(d.tuple.primaryKey, d.tuple);
        } else {
          topState.rowsByPk.delete(d.tuple.primaryKey);
        }
      }
      topState.dirty = true;
      return;
    }

    const sorted = topState.sortedRows;
    const removeSorted = (target: StoredTuple): boolean => {
      let lo = 0;
      let hi = sorted.length - 1;
      while (lo <= hi) {
        const mid = (lo + hi) >>> 1;
        const cmp = compareTopKTuples(
          sorted[mid],
          target,
          op.orderBySlot,
          op.direction,
        );
        if (cmp === 0) {
          if (sorted[mid].primaryKey === target.primaryKey) {
            sorted.splice(mid, 1);
            return true;
          }
          break;
        }
        if (cmp < 0) {
          lo = mid + 1;
        } else {
          hi = mid - 1;
        }
      }
      return false;
    };

    const insertSorted = (target: StoredTuple): void => {
      let lo = 0;
      let hi = sorted.length;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        const cmp = compareTopKTuples(
          sorted[mid],
          target,
          op.orderBySlot,
          op.direction,
        );
        if (cmp < 0) {
          lo = mid + 1;
        } else {
          hi = mid;
        }
      }
      sorted.splice(lo, 0, target);
    };

    for (const d of inDeltas) {
      const pk = d.tuple.primaryKey;
      const prev = topState.rowsByPk.get(pk);
      if (prev !== undefined && !topState.dirty) {
        if (!removeSorted(prev)) {
          topState.dirty = true;
        }
      }
      if (d.weight === 1) {
        topState.rowsByPk.set(pk, d.tuple);
        if (!topState.dirty) {
          insertSorted(d.tuple);
        }
      } else {
        topState.rowsByPk.delete(pk);
      }
    }
  }

  /** Helper folding deltas into stratified `(groupKey, ConfClassId)` or spilled buckets. */
  #applyAggregateDeltas(
    op: Extract<GraphOperator, { readonly kind: "aggregate" }>,
    state: Extract<OperatorState, { readonly kind: "aggregate" }>,
    inDeltas: readonly ZSetDelta[],
    counters?: WorkCounters,
  ): void {
    const measures = effectiveAggregateMeasures(op);
    const retainRows = hasRowRetainingMeasure(measures);
    const hasExplicitMeasures = op.measures !== undefined &&
      op.measures.length > 0;

    const updateRowsByPk = (
      rowsByPk: Map<string, StoredTuple[]>,
      tuple: StoredTuple,
      weight: 1 | -1,
    ): void => {
      const list = rowsByPk.get(tuple.primaryKey);
      if (weight === 1) {
        if (list === undefined) {
          rowsByPk.set(tuple.primaryKey, [tuple]);
        } else {
          list.push(tuple);
        }
      } else if (list !== undefined) {
        list.pop();
        if (list.length === 0) {
          rowsByPk.delete(tuple.primaryKey);
        }
      }
    };

    for (const d of inDeltas) {
      const groupValues = op.groupBySlots.map((s) => d.tuple.values[s] ?? null);
      const groupKey = canonicalKeyString(groupValues);
      let group = state.groups.get(groupKey);
      if (group === undefined) {
        if (d.weight === -1) continue;
        group = {
          groupKey,
          groupValues,
          strata: new Map(),
          spilledBuckets: new Map(),
          spilledMaskByPk: new Map(),
        };
        state.groups.set(groupKey, group);
      }

      const confId = this.#rowEffectiveConf(d.tuple, counters);
      const integId = d.tuple.header.derivedIntegId;
      let recordedSpillMask: string | undefined;
      if (d.weight === -1) {
        const stack = group.spilledMaskByPk.get(d.tuple.primaryKey);
        if (stack !== undefined && stack.length > 0) {
          recordedSpillMask = stack.pop();
          if (stack.length === 0) {
            group.spilledMaskByPk.delete(d.tuple.primaryKey);
          }
        }
      }

      const parsedNumeric: (
        | { readonly kind: "i64"; readonly value: bigint }
        | {
          readonly kind: "decimal128";
          readonly mantissa: bigint;
          readonly scale: number;
        }
        | undefined
      )[] = new Array(measures.length);

      for (let mIdx = 0; mIdx < measures.length; mIdx++) {
        const m = measures[mIdx];
        if (m.kind === "sum_i64" || m.kind === "sum_decimal128") {
          const slotVal = m.valueSlot !== undefined
            ? d.tuple.values[m.valueSlot] ?? null
            : null;
          if (hasExplicitMeasures && slotVal === null) {
            parsedNumeric[mIdx] = m.kind === "sum_i64"
              ? { kind: "i64", value: 0n }
              : { kind: "decimal128", mantissa: 0n, scale: 0 };
          } else {
            parsedNumeric[mIdx] = parseExactNumericValue(slotVal, m.kind);
          }
        }
      }

      const existingStratum = group.strata.get(confId);
      const useDirect = recordedSpillMask === undefined && (
        existingStratum !== undefined ||
        state.activeDirectClasses.has(confId) ||
        state.activeDirectClasses.size < MAX_DIRECT_STRATA
      );

      if (useDirect) {
        state.activeDirectClasses.add(confId);
        let stratum = existingStratum;
        if (stratum === undefined) {
          if (d.weight === -1) continue;
          stratum = {
            rowCount: 0,
            measureSumsI64: new Array(measures.length).fill(0n),
            measureDecimals: Array.from(
              { length: measures.length },
              () => ({ mantissa: 0n, scale: 0 }),
            ),
            rowsByPk: new Map(),
            contribIntegCounts: new Map(),
          };
          group.strata.set(confId, stratum);
        }
        stratum.rowCount += d.weight;
        adjustRefCount(stratum.contribIntegCounts, integId, d.weight);
        if (retainRows) {
          updateRowsByPk(stratum.rowsByPk, d.tuple, d.weight);
        }
        for (let mIdx = 0; mIdx < measures.length; mIdx++) {
          const num = parsedNumeric[mIdx];
          if (num === undefined) continue;
          if (num.kind === "i64") {
            stratum.measureSumsI64[mIdx] += d.weight === 1
              ? num.value
              : -num.value;
          } else {
            const cur = stratum.measureDecimals[mIdx];
            const nextDec = accumulateDecimal(
              cur.mantissa,
              cur.scale,
              num.mantissa,
              num.scale,
              d.weight,
            );
            cur.mantissa = nextDec.mantissa;
            cur.scale = nextDec.scale;
          }
        }
        if (stratum.rowCount <= 0) {
          group.strata.delete(confId);
        }
      } else {
        // Spill into EffectiveMask(u, Op) bucket so > 64 classes stay O(1).
        let maskId: string;
        let viewerDecisions: Map<string, boolean> | undefined;
        let validUntilSec = Infinity;
        if (d.weight === -1 && recordedSpillMask !== undefined) {
          maskId = recordedSpillMask;
        } else {
          const computed = this.#computeEffectiveMask(
            confId,
            integId,
            counters,
          );
          maskId = computed.maskId;
          viewerDecisions = computed.viewerDecisions;
          validUntilSec = computed.validUntilSec;
        }
        let bucket = group.spilledBuckets.get(maskId);
        if (bucket === undefined) {
          if (d.weight === -1) continue;
          bucket = {
            maskId,
            viewerDecisions: viewerDecisions ?? new Map(),
            minValidUntilSec: validUntilSec,
            rowCount: 0,
            measureSumsI64: new Array(measures.length).fill(0n),
            measureDecimals: Array.from(
              { length: measures.length },
              () => ({ mantissa: 0n, scale: 0 }),
            ),
            rowsByPk: new Map(),
            confCounts: new Map(),
            contribIntegCounts: new Map(),
          };
          group.spilledBuckets.set(maskId, bucket);
        } else if (d.weight === 1 && validUntilSec < bucket.minValidUntilSec) {
          bucket.minValidUntilSec = validUntilSec;
        }
        if (d.weight === 1) {
          const stack = group.spilledMaskByPk.get(d.tuple.primaryKey);
          if (stack !== undefined) {
            stack.push(maskId);
          } else {
            group.spilledMaskByPk.set(d.tuple.primaryKey, [maskId]);
          }
        }
        bucket.rowCount += d.weight;
        adjustRefCount(bucket.confCounts, confId, d.weight);
        adjustRefCount(bucket.contribIntegCounts, integId, d.weight);
        if (retainRows) {
          updateRowsByPk(bucket.rowsByPk, d.tuple, d.weight);
        }
        for (let mIdx = 0; mIdx < measures.length; mIdx++) {
          const num = parsedNumeric[mIdx];
          if (num === undefined) continue;
          if (num.kind === "i64") {
            bucket.measureSumsI64[mIdx] += d.weight === 1
              ? num.value
              : -num.value;
          } else {
            const cur = bucket.measureDecimals[mIdx];
            const nextDec = accumulateDecimal(
              cur.mantissa,
              cur.scale,
              num.mantissa,
              num.scale,
              d.weight,
            );
            cur.mantissa = nextDec.mantissa;
            cur.scale = nextDec.scale;
          }
        }
        if (bucket.rowCount <= 0) {
          group.spilledBuckets.delete(maskId);
        }
      }

      if (group.strata.size === 0 && group.spilledBuckets.size === 0) {
        state.groups.delete(groupKey);
      }
    }
  }

  /** Helper updating `(distinctKey, ConfClassId)` refcounted multiset. */
  #applyDistinctDeltas(
    op: Extract<GraphOperator, { readonly kind: "distinct" }>,
    state: Extract<OperatorState, { readonly kind: "distinct" }>,
    inDeltas: readonly ZSetDelta[],
  ): void {
    for (const d of inDeltas) {
      const keyValues = op.keySlots.map((s) => d.tuple.values[s] ?? null);
      const distinctKey = canonicalKeyString(keyValues);
      let entry = state.keys.get(distinctKey);
      if (entry === undefined) {
        if (d.weight === -1) continue;
        entry = {
          distinctKey,
          keyValues,
          strata: new Map(),
        };
        state.keys.set(distinctKey, entry);
      }
      const confId = this.#rowEffectiveConf(d.tuple);
      let stratum = entry.strata.get(confId);
      if (stratum === undefined) {
        if (d.weight === -1) continue;
        stratum = {
          count: 0,
          integCounts: new Map(),
          sampleTuple: d.tuple,
        };
        entry.strata.set(confId, stratum);
      }
      stratum.count += d.weight;
      adjustRefCount(
        stratum.integCounts,
        d.tuple.header.derivedIntegId,
        d.weight,
      );
      if (d.weight === 1) {
        stratum.sampleTuple = d.tuple;
      }
      if (stratum.count <= 0) {
        entry.strata.delete(confId);
      }
      if (entry.strata.size === 0) {
        state.keys.delete(distinctKey);
      }
    }
  }

  /** Helper computing viewer-clearance `EffectiveMask` across registered viewers. */
  #computeEffectiveMask(
    confId: ConfClassId,
    integId: IntegRecordId,
    counters?: WorkCounters,
  ): {
    readonly maskId: string;
    readonly viewerDecisions: Map<string, boolean>;
    readonly validUntilSec: number;
  } {
    const viewerIds = [...this.#registeredViewers.keys()].sort(utf8Compare);
    const bits: string[] = [];
    const viewerDecisions = new Map<string, boolean>();
    let minValidUntilSec = Infinity;

    for (const vId of viewerIds) {
      const profile = this.#registeredViewers.get(vId)!;
      const check = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: confId,
          derivedIntegId: integId,
          boundary: profile.boundary,
          actorContext: profile.actorContext,
        },
        counters,
      );
      viewerDecisions.set(vId, check.permitted);
      bits.push(check.permitted ? "1" : "0");
      if (check.validUntilSec < minValidUntilSec) {
        minValidUntilSec = check.validUntilSec;
      }
    }
    return {
      maskId: bits.join(""),
      viewerDecisions,
      validUntilSec: minValidUntilSec,
    };
  }

  /** Helper executing Tier-2 clearance-sound DAG evaluation over `mat`. */
  #evaluateTier2(
    view: ViewRecord,
    mat: MaterializedViewState,
    demandState: DemandState,
    frontierHit: boolean,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): ViewPullResult {
    const rootOp = view.opById.get(view.def.rootOperatorId);
    if (rootOp === undefined) {
      throw new Error(`Missing root operator ${view.def.rootOperatorId}`);
    }

    const quarantinedRows = this.#collectQuarantinedRows(mat);
    const state = mat.operatorStates.get(rootOp.operatorId)!;
    const confInterner = this.#cfcEngine.confInterner;

    // Fast path 1: single-stage `top_k` over Tier-1 exact rows (`O(K + skipped)`).
    if (
      rootOp.kind === "top_k" &&
      state.kind === "top_k" &&
      view.tier1ExactOps.has(rootOp.inputId)
    ) {
      return this.#evalTopKTier2(
        view,
        mat,
        rootOp,
        state,
        demandState,
        frontierHit,
        options,
        boundary,
        quarantinedRows,
      );
    }

    // Fast path 2: pure Tier-1 exact root (`scan`, `filter`, `map_project`, `inner_join`).
    if (view.tier1ExactOps.has(rootOp.operatorId)) {
      const rowMode = options.rowModeOverride ?? "fail";
      const baseTuples = this.#tuplesOfState(state);
      const mergedTuples = this.#mergeUserPartitionForRoot(
        view,
        rootOp,
        baseTuples,
        options,
      );
      const rows: ViewOutputRow[] = [];
      let effectiveConfId = PUBLIC_CONF_ID;
      let effectiveIntegId: IntegRecordId | undefined;
      let skippedCount = 0;

      if (rowMode === "cleared") {
        const skipPolicy = this.#resolveSubgraphSkipPolicy(
          view,
          rootOp.operatorId,
        );
        if (skipPolicy !== "audited") {
          return {
            status: "refused",
            reason: "SKIP_POLICY_FORBIDDEN",
            demandState,
            frontierHit,
            rows: [],
            effectiveConfId: PUBLIC_CONF_ID,
            effectiveIntegId: EMPTY_INTEG_ID,
            quarantinedRows,
          };
        }
      }

      for (const tuple of mergedTuples) {
        const rowConf = this.#rowEffectiveConf(tuple, options.counters);
        const check = this.#cfcEngine.checkBoundary(
          {
            exchangedConfId: rowConf,
            derivedIntegId: tuple.header.derivedIntegId,
            boundary,
            actorContext: options.actorContext,
          },
          options.counters,
        );
        if (!check.permitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              reason: "UNCLEARED_CONTRIBUTING_STRATUM",
              demandState,
              frontierHit,
              rows: [],
              effectiveConfId: PUBLIC_CONF_ID,
              effectiveIntegId: EMPTY_INTEG_ID,
              quarantinedRows,
            };
          }
          skippedCount += 1;
          continue;
        }

        effectiveConfId = confInterner.joinConf(
          effectiveConfId,
          check.effectiveConfId,
          options.counters,
        );
        effectiveIntegId = effectiveIntegId === undefined
          ? tuple.header.derivedIntegId
          : this.#cfcEngine.integTable.meetBranchPc(
            effectiveIntegId,
            tuple.header.derivedIntegId,
          );
        rows.push({
          primaryKey: tuple.primaryKey,
          values: tuple.values,
          confId: check.effectiveConfId,
          integId: tuple.header.derivedIntegId,
          createdSeq: tuple.createdSeq,
          opIdx: tuple.opIdx,
        });
      }

      const skipAuditRecord = this.#maybeRecordSkipAudit(
        view,
        options,
        skippedCount,
      );
      return {
        status: "ok",
        demandState,
        frontierHit,
        rows,
        effectiveConfId,
        effectiveIntegId: effectiveIntegId ?? EMPTY_INTEG_ID,
        quarantinedRows,
        ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
      };
    }

    // General compositional Tier-2 DAG evaluation across arbitrary pipelines.
    const kernelContext: KernelEvalContext = {
      kernelArgs: options.kernelArgs,
      externalRelations: options.externalRelations,
      callerDid: options.callerDid,
      clearedConfIds: options.clearedConfIds,
    };
    const useTier1State = options.includeUserPartitionDid === undefined;

    const isTier1Boundary = (op: GraphOperator): boolean => {
      if (!useTier1State) {
        return op.kind === "left_aspect_join" &&
          view.tier1ExactOps.has(op.leftInputId) &&
          !this.#subgraphHasUserPartitionRows(
            view,
            op.leftInputId,
            options.includeUserPartitionDid!,
            options.externalRelations,
          );
      }
      if (
        op.kind === "scan" &&
        options.externalRelations?.[op.relationId] !== undefined &&
        !view.tier1ConsumedRelations.has(op.relationId)
      ) {
        return false;
      }
      if (view.tier1ExactOps.has(op.operatorId)) return true;
      if (
        (op.kind === "aggregate" ||
          op.kind === "distinct" ||
          op.kind === "top_k") &&
        view.tier1ExactOps.has(op.inputId)
      ) {
        return true;
      }
      if (
        op.kind === "left_join" &&
        view.tier1ExactOps.has(op.leftInputId) &&
        view.tier1ExactOps.has(op.rightInputId)
      ) {
        return true;
      }
      if (
        op.kind === "left_aspect_join" &&
        view.tier1ExactOps.has(op.leftInputId)
      ) {
        return true;
      }
      return false;
    };

    const neededOps = new Set<string>();
    const markNeeded = (opId: string): void => {
      if (neededOps.has(opId)) return;
      neededOps.add(opId);
      const op = view.opById.get(opId);
      if (op === undefined || isTier1Boundary(op)) {
        return;
      }
      switch (op.kind) {
        case "scan":
          break;
        case "filter":
        case "map_project":
        case "aggregate":
        case "top_k":
        case "distinct":
          markNeeded(op.inputId);
          break;
        case "left_aspect_join":
          markNeeded(op.leftInputId);
          break;
        case "inner_join":
        case "left_join":
          markNeeded(op.leftInputId);
          markNeeded(op.rightInputId);
          break;
      }
    };
    markNeeded(rootOp.operatorId);

    const streamsByOp = new Map<string, EvaluatedStream>();
    let totalSkippedCount = 0;

    for (const op of view.topoOrder) {
      if (!neededOps.has(op.operatorId)) continue;
      const opState = mat.operatorStates.get(op.operatorId)!;
      const boundaryOp = isTier1Boundary(op);
      const stepOutcome = this.#evalTier2OperatorStep(
        view,
        mat,
        op,
        opState,
        boundaryOp,
        streamsByOp,
        options,
        boundary,
        quarantinedRows,
        kernelContext,
      );
      if (stepOutcome.status === "refused") {
        return {
          status: "refused",
          reason: stepOutcome.reason,
          demandState,
          frontierHit,
          rows: [],
          effectiveConfId: PUBLIC_CONF_ID,
          effectiveIntegId: EMPTY_INTEG_ID,
          quarantinedRows,
        };
      }
      totalSkippedCount += stepOutcome.skippedCount;
      streamsByOp.set(op.operatorId, stepOutcome.stream);
    }

    const finalStream = streamsByOp.get(rootOp.operatorId)!;
    const finalItems = !finalStream.ordered &&
        (rootOp.kind === "filter" || rootOp.kind === "map_project")
      ? [...finalStream.items].sort((a, b) =>
        utf8Compare(a.tuple.primaryKey, b.tuple.primaryKey)
      )
      : finalStream.items;

    const rows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;

    for (const item of finalItems) {
      overallConf = confInterner.joinConf(
        overallConf,
        item.confId,
        options.counters,
      );
      overallInteg = overallInteg === undefined
        ? item.integId
        : this.#cfcEngine.integTable.meetBranchPc(overallInteg, item.integId);
      rows.push({
        primaryKey: item.tuple.primaryKey,
        values: item.tuple.values,
        confId: item.confId,
        integId: item.integId,
        createdSeq: item.tuple.createdSeq,
        opIdx: item.tuple.opIdx,
        ...(item.aspectMatch !== undefined
          ? { aspectMatch: item.aspectMatch }
          : {}),
        ...(item.aspectMatches !== undefined
          ? { aspectMatches: item.aspectMatches }
          : {}),
      });
    }

    const skipAuditRecord = this.#maybeRecordSkipAudit(
      view,
      options,
      totalSkippedCount,
    );
    return {
      status: "ok",
      demandState,
      frontierHit,
      rows,
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
      quarantinedRows,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
    };
  }

  /** Helper checking whether any `scan` in `opId`'s subgraph has `.uhot` user rows. */
  #subgraphHasUserPartitionRows(
    view: ViewRecord,
    opId: string,
    userPartitionDid: string,
    externalRelations?: Readonly<Record<number, readonly StoredTuple[]>>,
  ): boolean {
    const rels = view.sourceRelationsByOp.get(opId) ?? [];
    for (const relId of rels) {
      if (externalRelations?.[relId] !== undefined) continue;
      const userRows = this.#collectUserPartitionRowsForRelation(
        relId,
        userPartitionDid,
      );
      if (userRows.length > 0) return true;
    }
    return false;
  }

  /** Helper collecting tuples strictly in `userPartitionDid` for `relationId`. */
  #collectUserPartitionRowsForRelation(
    relationId: RelationId,
    userPartitionDid: string,
  ): StoredTuple[] {
    const all = this.#store.scanRelation(relationId, {
      includeUserPartitionDid: userPartitionDid,
    });
    const sharedSet = new Set(
      this.#store.scanRelation(relationId).map((t) => t.primaryKey),
    );
    return all.filter((t) => !sharedSet.has(t.primaryKey));
  }

  /**
   * Helper determining effective `RowMode` for `opId` when `rowModeOverride`
   * is omitted, inheriting `"cleared"` when `opId` feeds exclusively into
   * downstream `aggregate` / `left_aspect_join` operators with `rowMode: "cleared"`.
   */
  #effectiveOperatorRowMode(
    view: ViewRecord,
    opId: string,
    rowModeOverride?: RowMode,
  ): RowMode {
    if (rowModeOverride !== undefined) {
      return rowModeOverride;
    }
    const op = view.opById.get(opId);
    if (op === undefined) return "fail";
    if (op.kind === "aggregate" || op.kind === "left_aspect_join") {
      return op.rowMode;
    }
    if (opId === view.def.rootOperatorId) {
      return "fail";
    }

    // Check direct downstream consumers within the active root subgraph.
    const consumers: GraphOperator[] = [];
    for (const candidate of view.topoOrder) {
      switch (candidate.kind) {
        case "scan":
          break;
        case "filter":
        case "map_project":
        case "aggregate":
        case "top_k":
        case "distinct":
          if (candidate.inputId === opId) consumers.push(candidate);
          break;
        case "left_aspect_join":
          if (candidate.leftInputId === opId) consumers.push(candidate);
          break;
        case "inner_join":
        case "left_join":
          if (
            candidate.leftInputId === opId ||
            candidate.rightInputId === opId
          ) {
            consumers.push(candidate);
          }
          break;
      }
    }
    if (consumers.length === 0) {
      return "fail";
    }
    for (const consumer of consumers) {
      if (consumer.kind === "aggregate") {
        if (consumer.rowMode !== "cleared") return "fail";
      } else if (consumer.kind === "left_aspect_join") {
        if (consumer.rowMode !== "cleared") return "fail";
      } else if (
        this.#effectiveOperatorRowMode(
          view,
          consumer.operatorId,
          undefined,
        ) !== "cleared"
      ) {
        return "fail";
      }
    }
    return "cleared";
  }

  /** Helper evaluating a single operator step inside compositional Tier-2 DAG execution. */
  #evalTier2OperatorStep(
    view: ViewRecord,
    mat: MaterializedViewState,
    op: GraphOperator,
    state: OperatorState,
    isBoundary: boolean,
    streamsByOp: ReadonlyMap<string, EvaluatedStream>,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
    quarantinedRows: QuarantinedRowRecord[],
    kernelContext: KernelEvalContext,
  ): Tier2StepOutcome {
    if (isBoundary && view.tier1ExactOps.has(op.operatorId)) {
      return this.#evalTier1ExactBoundaryToStream(
        view,
        op,
        state,
        options,
        boundary,
      );
    }

    switch (op.kind) {
      case "scan": {
        const ext = options.externalRelations?.[op.relationId];
        let rawTuples: readonly StoredTuple[];
        if (ext !== undefined) {
          rawTuples = ext;
        } else {
          const indexed = this.#tryLoadIndexedScanTuples(
            view,
            op,
            options.counters,
            kernelContext,
            options.includeUserPartitionDid,
          );
          rawTuples = indexed !== undefined
            ? indexed.tuples
            : this.#store.scanRelation(op.relationId, {
              includeUserPartitionDid: options.includeUserPartitionDid,
              counters: options.counters,
            });
        }
        const tuples = [...rawTuples].sort((a, b) =>
          utf8Compare(a.primaryKey, b.primaryKey)
        );
        return this.#filterTuplesByClearance(
          view,
          op.operatorId,
          tuples,
          options,
          boundary,
        );
      }

      case "filter": {
        const inStream = streamsByOp.get(op.inputId)!;
        const rowMode = this.#effectiveOperatorRowMode(
          view,
          op.operatorId,
          options.rowModeOverride,
        );
        const items: EvaluatedStreamItem[] = [];
        let skippedCount = 0;

        for (const item of inStream.items) {
          const kernelTuple = this.#tupleForDownstreamKernel(item);
          const pred = this.#evalPredicate(
            view,
            op,
            kernelTuple,
            options.counters,
            kernelContext,
          );
          if (!pred.ok) {
            quarantinedRows.push({
              operatorId: op.operatorId,
              primaryKey: item.tuple.primaryKey,
              confId: item.confId,
              faultCode: pred.faultCode,
              message: pred.message,
            });
            continue;
          }
          if (!pred.passed) continue;

          if (pred.extraConfId === PUBLIC_CONF_ID) {
            items.push(item);
            continue;
          }
          const stamped = this.#withJoinedDerivedConf(
            item.tuple,
            pred.extraConfId,
            options.counters,
          );
          const rowConf = this.#rowEffectiveConf(stamped, options.counters);
          const check = this.#cfcEngine.checkBoundary(
            {
              exchangedConfId: rowConf,
              derivedIntegId: stamped.header.derivedIntegId,
              boundary,
              actorContext: options.actorContext,
            },
            options.counters,
          );
          if (!check.permitted) {
            if (rowMode === "fail") {
              return {
                status: "refused",
                reason: "UNCLEARED_CONTRIBUTING_STRATUM",
              };
            }
            if (
              this.#resolveSubgraphSkipPolicy(view, op.operatorId) !== "audited"
            ) {
              return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
            }
            skippedCount += 1;
            continue;
          }
          items.push({
            ...item,
            tuple: stamped,
            confId: check.effectiveConfId,
            integId: stamped.header.derivedIntegId,
          });
        }
        return {
          status: "ok",
          stream: { items, ordered: inStream.ordered },
          skippedCount,
        };
      }

      case "map_project": {
        const inStream = streamsByOp.get(op.inputId)!;
        const rowMode = this.#effectiveOperatorRowMode(
          view,
          op.operatorId,
          options.rowModeOverride,
        );
        const items: EvaluatedStreamItem[] = [];
        let skippedCount = 0;

        for (const item of inStream.items) {
          const kernelTuple = this.#tupleForDownstreamKernel(item);
          const proj = this.#evalProject(
            view,
            op,
            kernelTuple,
            options.counters,
            kernelContext,
          );
          if (!proj.ok) {
            quarantinedRows.push({
              operatorId: op.operatorId,
              primaryKey: item.tuple.primaryKey,
              confId: item.confId,
              faultCode: proj.faultCode,
              message: proj.message,
            });
            continue;
          }
          const rowConf = this.#rowEffectiveConf(proj.tuple, options.counters);
          const check = this.#cfcEngine.checkBoundary(
            {
              exchangedConfId: rowConf,
              derivedIntegId: proj.tuple.header.derivedIntegId,
              boundary,
              actorContext: options.actorContext,
            },
            options.counters,
          );
          if (!check.permitted) {
            if (rowMode === "fail") {
              return {
                status: "refused",
                reason: "UNCLEARED_CONTRIBUTING_STRATUM",
              };
            }
            if (
              this.#resolveSubgraphSkipPolicy(view, op.operatorId) !== "audited"
            ) {
              return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
            }
            skippedCount += 1;
            continue;
          }
          items.push({
            tuple: proj.tuple,
            confId: check.effectiveConfId,
            integId: proj.tuple.header.derivedIntegId,
            ...(item.aspectMatch !== undefined
              ? { aspectMatch: item.aspectMatch }
              : {}),
            ...(item.aspectMatches !== undefined
              ? { aspectMatches: item.aspectMatches }
              : {}),
          });
        }
        return {
          status: "ok",
          stream: { items, ordered: inStream.ordered },
          skippedCount,
        };
      }

      case "inner_join": {
        const leftStream = streamsByOp.get(op.leftInputId)!;
        const rightStream = streamsByOp.get(op.rightInputId)!;
        return this.#evalInnerJoinFromStreams(
          op,
          leftStream,
          rightStream,
          options.counters,
        );
      }

      case "left_join": {
        if (isBoundary && state.kind === "left_join") {
          return this.#evalLeftJoinFromTier1State(
            view,
            op,
            state.state,
            options,
            boundary,
          );
        }
        const leftStream = streamsByOp.get(op.leftInputId)!;
        const rightStream = streamsByOp.get(op.rightInputId)!;
        return this.#evalLeftJoinFromStreams(
          op,
          leftStream,
          rightStream,
          options.counters,
        );
      }

      case "left_aspect_join": {
        if (isBoundary && state.kind === "left_aspect_join") {
          return this.#evalLeftAspectJoinFromTier1State(
            view,
            op,
            state.state,
            options,
            boundary,
          );
        }
        const leftStream = streamsByOp.get(op.leftInputId)!;
        return this.#evalLeftAspectJoinFromStream(
          view,
          op,
          leftStream,
          options,
          boundary,
        );
      }

      case "aggregate": {
        if (isBoundary && state.kind === "aggregate") {
          return this.#evalAggregateStateToStream(
            view,
            op,
            state,
            options,
            boundary,
          );
        }
        const inStream = streamsByOp.get(op.inputId)!;
        const tempState: Extract<
          OperatorState,
          { readonly kind: "aggregate" }
        > = {
          kind: "aggregate",
          groups: new Map(),
          activeDirectClasses: new Set(),
        };
        const deltas: ZSetDelta[] = inStream.items.map((item) => ({
          relationId: item.tuple.relationId,
          tuple: item.tuple,
          weight: 1,
        }));
        this.#applyAggregateDeltas(op, tempState, deltas, options.counters);
        return this.#evalAggregateStateToStream(
          view,
          op,
          tempState,
          options,
          boundary,
        );
      }

      case "distinct": {
        if (isBoundary && state.kind === "distinct") {
          return this.#evalDistinctStateToStream(
            view,
            op,
            state,
            options,
            boundary,
          );
        }
        const inStream = streamsByOp.get(op.inputId)!;
        const tempState: Extract<OperatorState, { readonly kind: "distinct" }> =
          {
            kind: "distinct",
            keys: new Map(),
          };
        const deltas: ZSetDelta[] = inStream.items.map((item) => ({
          relationId: item.tuple.relationId,
          tuple: item.tuple,
          weight: 1,
        }));
        this.#applyDistinctDeltas(op, tempState, deltas);
        return this.#evalDistinctStateToStream(
          view,
          op,
          tempState,
          options,
          boundary,
        );
      }

      case "top_k": {
        if (isBoundary && state.kind === "top_k") {
          return this.#evalTopKStateToStream(
            view,
            mat,
            op,
            state,
            options,
            boundary,
          );
        }
        const inStream = streamsByOp.get(op.inputId)!;
        const sorted = [...inStream.items].sort((a, b) =>
          compareTopKTuples(a.tuple, b.tuple, op.orderBySlot, op.direction)
        );
        const limited = sorted.slice(0, op.limit);
        if (options.counters !== undefined) {
          options.counters.rowsVisited += limited.length;
        }
        return {
          status: "ok",
          stream: { items: limited, ordered: true },
          skippedCount: 0,
        };
      }
    }
  }

  /**
   * Helper preparing an `EvaluatedStreamItem`'s tuple for a downstream `filter`
   * or `map_project` kernel, attaching a trailing virtual slot when carrying
   * `left_aspect_join` matches so projections can inspect the aspect payload.
   */
  #tupleForDownstreamKernel(item: EvaluatedStreamItem): StoredTuple {
    if (item.aspectMatch === undefined && item.aspectMatches === undefined) {
      if (
        item.tuple.header.derivedConfId === item.confId &&
        item.tuple.header.derivedIntegId === item.integId
      ) {
        return item.tuple;
      }
      const header = {
        ...item.tuple.header,
        derivedConfId: item.confId,
        derivedIntegId: item.integId,
      };
      return {
        ...item.tuple,
        header,
        encodedBytes: new Uint8Array(0),
      };
    }

    const extraVal: ScalarValue = item.aspectMatch !== undefined
      ? (item.aspectMatch?.value ?? null)
      : BigInt(item.aspectMatches?.length ?? 0);
    const extraInteg = item.aspectMatch !== undefined &&
        item.aspectMatch !== null
      ? item.aspectMatch.payloadIntegId
      : item.integId;
    const slots: TupleSlotMeta[] = [
      ...item.tuple.slots,
      {
        slotId: item.tuple.slots.length,
        confId: item.confId,
        integId: extraInteg,
        lastSlotWriteSeq: item.tuple.updatedSeq,
      },
    ];
    const values: ScalarValue[] = [...item.tuple.values, extraVal];
    const header = {
      ...item.tuple.header,
      derivedConfId: item.confId,
      derivedIntegId: item.integId,
    };
    return {
      ...item.tuple,
      header,
      slots,
      values,
      encodedBytes: new Uint8Array(0),
    };
  }

  /** Helper converting a Tier-1 exact operator state into a viewer-cleared stream. */
  #evalTier1ExactBoundaryToStream(
    view: ViewRecord,
    op: GraphOperator,
    state: OperatorState,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const tuples = this.#tuplesOfState(state);
    return this.#filterTuplesByClearance(
      view,
      op.operatorId,
      tuples,
      options,
      boundary,
    );
  }

  /** Helper checking `tuples` against `checkBoundary` under effective `rowMode`. */
  #filterTuplesByClearance(
    view: ViewRecord,
    opId: string,
    tuples: readonly StoredTuple[],
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const rowMode = this.#effectiveOperatorRowMode(
      view,
      opId,
      options.rowModeOverride,
    );
    if (
      rowMode === "cleared" &&
      this.#resolveSubgraphSkipPolicy(view, opId) !== "audited"
    ) {
      return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
    }
    const items: EvaluatedStreamItem[] = [];
    let skippedCount = 0;

    for (const tuple of tuples) {
      const rowConf = this.#rowEffectiveConf(tuple, options.counters);
      const check = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: rowConf,
          derivedIntegId: tuple.header.derivedIntegId,
          boundary,
          actorContext: options.actorContext,
        },
        options.counters,
      );
      if (!check.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            reason: "UNCLEARED_CONTRIBUTING_STRATUM",
          };
        }
        skippedCount += 1;
        continue;
      }
      items.push({
        tuple,
        confId: check.effectiveConfId,
        integId: tuple.header.derivedIntegId,
      });
    }
    return {
      status: "ok",
      stream: { items, ordered: false },
      skippedCount,
    };
  }

  /** Helper evaluating `inner_join` over two viewer-cleared Tier-2 streams. */
  #evalInnerJoinFromStreams(
    op: Extract<GraphOperator, { readonly kind: "inner_join" }>,
    leftStream: EvaluatedStream,
    rightStream: EvaluatedStream,
    counters?: WorkCounters,
  ): Tier2StepOutcome {
    const rightByKey = new Map<string, EvaluatedStreamItem[]>();
    for (const r of rightStream.items) {
      const key = canonicalKeyString([r.tuple.values[op.rightKeySlot] ?? null]);
      let bucket = rightByKey.get(key);
      if (bucket === undefined) {
        bucket = [];
        rightByKey.set(key, bucket);
      }
      bucket.push(r);
    }

    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const items: EvaluatedStreamItem[] = [];

    for (const l of leftStream.items) {
      const key = canonicalKeyString([l.tuple.values[op.leftKeySlot] ?? null]);
      const matches = rightByKey.get(key);
      if (matches === undefined) continue;
      for (const r of matches) {
        const joinedTuple = this.#combineJoinedTuples(
          l.tuple,
          r.tuple,
          counters,
          false,
        );
        items.push({
          tuple: joinedTuple,
          confId: confInterner.joinConf(l.confId, r.confId, counters),
          integId: integTable.meetBranchPc(l.integId, r.integId),
        });
      }
    }

    items.sort((a, b) => utf8Compare(a.tuple.primaryKey, b.tuple.primaryKey));
    return {
      status: "ok",
      stream: { items, ordered: false },
      skippedCount: 0,
    };
  }

  /** Helper evaluating `left_join` directly from Tier-1 key-indexed `LeftJoinState`. */
  #evalLeftJoinFromTier1State(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "left_join" }>,
    state: LeftJoinState,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const rowMode = this.#effectiveOperatorRowMode(
      view,
      op.operatorId,
      options.rowModeOverride,
    );
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const items: EvaluatedStreamItem[] = [];
    let skippedCount = 0;

    const sortedLeftPks = [...state.left.rowsByPk.keys()].sort(utf8Compare);
    for (const lPk of sortedLeftPks) {
      const leftTuple = state.left.rowsByPk.get(lPk)!;
      const leftConf = this.#rowEffectiveConf(leftTuple, options.counters);
      const leftCheck = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: leftConf,
          derivedIntegId: leftTuple.header.derivedIntegId,
          boundary,
          actorContext: options.actorContext,
        },
        options.counters,
      );
      if (!leftCheck.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            reason: "UNCLEARED_CONTRIBUTING_STRATUM",
          };
        }
        if (
          this.#resolveSubgraphSkipPolicy(view, op.leftInputId) !== "audited"
        ) {
          return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
        }
        skippedCount += 1;
        continue;
      }

      const joinKey = canonicalKeyString([
        leftTuple.values[op.leftKeySlot] ?? null,
      ]);
      const rightPksSet = state.right.pksByJoinKey.get(joinKey);
      let matchedCleared = 0;

      if (rightPksSet !== undefined && rightPksSet.size > 0) {
        const sortedRightPks = [...rightPksSet].sort(utf8Compare);
        for (const rPk of sortedRightPks) {
          const rightTuple = state.right.rowsByPk.get(rPk);
          if (rightTuple === undefined) continue;
          const rightConf = this.#rowEffectiveConf(
            rightTuple,
            options.counters,
          );
          const rightCheck = this.#cfcEngine.checkBoundary(
            {
              exchangedConfId: rightConf,
              derivedIntegId: rightTuple.header.derivedIntegId,
              boundary,
              actorContext: options.actorContext,
            },
            options.counters,
          );
          if (!rightCheck.permitted) {
            if (rowMode === "fail") {
              return {
                status: "refused",
                reason: "UNCLEARED_CONTRIBUTING_STRATUM",
              };
            }
            if (
              this.#resolveSubgraphSkipPolicy(view, op.rightInputId) !==
                "audited"
            ) {
              return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
            }
            skippedCount += 1;
            continue;
          }

          matchedCleared += 1;
          const joinedTuple = this.#combineJoinedTuples(
            leftTuple,
            rightTuple,
            options.counters,
            false,
          );
          items.push({
            tuple: joinedTuple,
            confId: confInterner.joinConf(
              leftCheck.effectiveConfId,
              rightCheck.effectiveConfId,
              options.counters,
            ),
            integId: integTable.meetBranchPc(
              leftTuple.header.derivedIntegId,
              rightTuple.header.derivedIntegId,
            ),
          });
        }
      }

      if (matchedCleared === 0) {
        const defaultTuple = this.#combineLeftDefaultTuple(
          leftTuple,
          op.rightColumnDefaults,
          leftCheck.effectiveConfId,
        );
        items.push({
          tuple: defaultTuple,
          confId: leftCheck.effectiveConfId,
          integId: leftTuple.header.derivedIntegId,
        });
      }
    }

    return {
      status: "ok",
      stream: { items, ordered: false },
      skippedCount,
    };
  }

  /** Helper evaluating `left_join` over two viewer-cleared Tier-2 streams. */
  #evalLeftJoinFromStreams(
    op: Extract<GraphOperator, { readonly kind: "left_join" }>,
    leftStream: EvaluatedStream,
    rightStream: EvaluatedStream,
    counters?: WorkCounters,
  ): Tier2StepOutcome {
    const rightByKey = new Map<string, EvaluatedStreamItem[]>();
    const sortedRight = rightStream.ordered
      ? rightStream.items
      : [...rightStream.items].sort((a, b) =>
        utf8Compare(a.tuple.primaryKey, b.tuple.primaryKey)
      );
    for (const r of sortedRight) {
      const key = canonicalKeyString([r.tuple.values[op.rightKeySlot] ?? null]);
      let bucket = rightByKey.get(key);
      if (bucket === undefined) {
        bucket = [];
        rightByKey.set(key, bucket);
      }
      bucket.push(r);
    }

    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const items: EvaluatedStreamItem[] = [];
    const sortedLeft = leftStream.ordered
      ? leftStream.items
      : [...leftStream.items].sort((a, b) =>
        utf8Compare(a.tuple.primaryKey, b.tuple.primaryKey)
      );

    for (const l of sortedLeft) {
      const key = canonicalKeyString([l.tuple.values[op.leftKeySlot] ?? null]);
      const matches = rightByKey.get(key);
      if (matches !== undefined && matches.length > 0) {
        for (const r of matches) {
          const joinedTuple = this.#combineJoinedTuples(
            l.tuple,
            r.tuple,
            counters,
            false,
          );
          items.push({
            tuple: joinedTuple,
            confId: confInterner.joinConf(l.confId, r.confId, counters),
            integId: integTable.meetBranchPc(l.integId, r.integId),
          });
        }
      } else {
        const defaultTuple = this.#combineLeftDefaultTuple(
          l.tuple,
          op.rightColumnDefaults,
          l.confId,
        );
        items.push({
          tuple: defaultTuple,
          confId: l.confId,
          integId: l.integId,
        });
      }
    }

    return {
      status: "ok",
      stream: { items, ordered: leftStream.ordered },
      skippedCount: 0,
    };
  }

  /** Helper evaluating multi-measure `aggregate` strata + spilled buckets into a stream. */
  #evalAggregateStateToStream(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "aggregate" }>,
    state: Extract<OperatorState, { readonly kind: "aggregate" }>,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const rowMode = options.rowModeOverride ?? op.rowMode;
    if (
      rowMode === "cleared" &&
      this.#resolveSubgraphSkipPolicy(view, op.inputId) !== "audited"
    ) {
      return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
    }

    const measures = effectiveAggregateMeasures(op);
    const retainRows = hasRowRetainingMeasure(measures);
    const confInterner = this.#cfcEngine.confInterner;
    const viewerKey = this.#viewerProfileKey(
      options.actorContext,
      boundary,
      options.rowModeOverride,
    );
    const items: EvaluatedStreamItem[] = [];
    let skippedCount = 0;

    const sortedGroupKeys = [...state.groups.keys()].sort(utf8Compare);
    for (const gKey of sortedGroupKeys) {
      const group = state.groups.get(gKey)!;
      let groupCount = 0;
      const groupSumsI64: bigint[] = new Array(measures.length).fill(0n);
      const groupDecimals: DecimalAcc[] = Array.from(
        { length: measures.length },
        () => ({ mantissa: 0n, scale: 0 }),
      );
      const clearedRows: StoredTuple[] = [];
      let groupConf = PUBLIC_CONF_ID;
      const contribIntegMaps: Map<IntegRecordId, number>[] = [];

      for (const [confId, stratum] of group.strata) {
        if (stratum.rowCount <= 0) continue;
        const stratumInteg = meetActiveIntegs(this.#cfcEngine, [
          stratum.contribIntegCounts,
        ]);
        const check = this.#cfcEngine.checkBoundary(
          {
            exchangedConfId: confId,
            derivedIntegId: stratumInteg,
            boundary,
            actorContext: options.actorContext,
          },
          options.counters,
        );
        if (!check.permitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              reason: "UNCLEARED_CONTRIBUTING_STRATUM",
            };
          }
          skippedCount += 1;
          continue;
        }
        groupCount += stratum.rowCount;
        for (let mIdx = 0; mIdx < measures.length; mIdx++) {
          const kind = measures[mIdx].kind;
          if (kind === "sum_i64") {
            groupSumsI64[mIdx] += stratum.measureSumsI64[mIdx];
          } else if (kind === "sum_decimal128") {
            const cur = groupDecimals[mIdx];
            const src = stratum.measureDecimals[mIdx];
            const acc = accumulateDecimal(
              cur.mantissa,
              cur.scale,
              src.mantissa,
              src.scale,
              1,
            );
            cur.mantissa = acc.mantissa;
            cur.scale = acc.scale;
          }
        }
        if (retainRows) {
          for (const list of stratum.rowsByPk.values()) {
            for (const row of list) clearedRows.push(row);
          }
        }
        groupConf = confInterner.joinConf(
          groupConf,
          check.effectiveConfId,
          options.counters,
        );
        contribIntegMaps.push(stratum.contribIntegCounts);
      }

      for (const bucket of group.spilledBuckets.values()) {
        if (bucket.rowCount <= 0) continue;
        let bucketPermitted: boolean | undefined;
        if (
          options.actorContext.nowSec <= bucket.minValidUntilSec &&
          bucket.viewerDecisions.has(viewerKey)
        ) {
          bucketPermitted = bucket.viewerDecisions.get(viewerKey);
        }
        if (bucketPermitted === undefined) {
          bucketPermitted = true;
          const bucketInteg = meetActiveIntegs(this.#cfcEngine, [
            bucket.contribIntegCounts,
          ]);
          for (const [confId, count] of bucket.confCounts) {
            if (count <= 0) continue;
            const c = this.#cfcEngine.checkBoundary(
              {
                exchangedConfId: confId,
                derivedIntegId: bucketInteg,
                boundary,
                actorContext: options.actorContext,
              },
              options.counters,
            );
            if (!c.permitted) {
              bucketPermitted = false;
              break;
            }
          }
        }
        if (!bucketPermitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              reason: "UNCLEARED_CONTRIBUTING_STRATUM",
            };
          }
          skippedCount += 1;
          continue;
        }
        groupCount += bucket.rowCount;
        for (let mIdx = 0; mIdx < measures.length; mIdx++) {
          const kind = measures[mIdx].kind;
          if (kind === "sum_i64") {
            groupSumsI64[mIdx] += bucket.measureSumsI64[mIdx];
          } else if (kind === "sum_decimal128") {
            const cur = groupDecimals[mIdx];
            const src = bucket.measureDecimals[mIdx];
            const acc = accumulateDecimal(
              cur.mantissa,
              cur.scale,
              src.mantissa,
              src.scale,
              1,
            );
            cur.mantissa = acc.mantissa;
            cur.scale = acc.scale;
          }
        }
        if (retainRows) {
          for (const list of bucket.rowsByPk.values()) {
            for (const row of list) clearedRows.push(row);
          }
        }
        for (const [confId, count] of bucket.confCounts) {
          if (count > 0) {
            groupConf = confInterner.joinConf(
              groupConf,
              confId,
              options.counters,
            );
          }
        }
        contribIntegMaps.push(bucket.contribIntegCounts);
      }

      if (groupCount === 0 && contribIntegMaps.length === 0) {
        continue;
      }

      if (retainRows && clearedRows.length > 1) {
        clearedRows.sort((a, b) => {
          if (a.createdSeq !== b.createdSeq) return a.createdSeq - b.createdSeq;
          if (a.opIdx !== b.opIdx) return a.opIdx - b.opIdx;
          return utf8Compare(a.primaryKey, b.primaryKey);
        });
      }

      const groupInteg = meetActiveIntegs(this.#cfcEngine, contribIntegMaps);
      const measureValues: ScalarValue[] = new Array(measures.length);

      for (let mIdx = 0; mIdx < measures.length; mIdx++) {
        const m = measures[mIdx];
        switch (m.kind) {
          case "count":
            measureValues[mIdx] = BigInt(groupCount);
            break;
          case "sum_i64":
            measureValues[mIdx] = groupSumsI64[mIdx];
            break;
          case "sum_decimal128":
            measureValues[mIdx] = {
              kind: "decimal128",
              mantissa: groupDecimals[mIdx].mantissa,
              scale: groupDecimals[mIdx].scale,
            };
            break;
          case "min_i64":
          case "max_i64": {
            let best: bigint | null = null;
            for (const row of clearedRows) {
              const raw = m.valueSlot !== undefined
                ? row.values[m.valueSlot] ?? null
                : null;
              let v: bigint | undefined;
              if (typeof raw === "bigint") {
                v = raw;
              } else if (typeof raw === "number" && Number.isFinite(raw)) {
                v = BigInt(Math.trunc(raw));
              }
              if (v === undefined) continue;
              if (
                best === null ||
                (m.kind === "min_i64" ? v < best : v > best)
              ) {
                best = v;
              }
            }
            measureValues[mIdx] = best;
            break;
          }
          case "min_utf8":
          case "max_utf8": {
            let bestNonEmpty: string | undefined;
            let sawEmpty = false;
            for (const row of clearedRows) {
              const raw = m.valueSlot !== undefined
                ? row.values[m.valueSlot] ?? null
                : null;
              if (typeof raw !== "string") continue;
              if (raw.length === 0) {
                sawEmpty = true;
                continue;
              }
              if (
                bestNonEmpty === undefined ||
                (m.kind === "min_utf8"
                  ? utf8Compare(raw, bestNonEmpty) < 0
                  : utf8Compare(raw, bestNonEmpty) > 0)
              ) {
                bestNonEmpty = raw;
              }
            }
            measureValues[mIdx] = bestNonEmpty !== undefined
              ? bestNonEmpty
              : sawEmpty
              ? ""
              : null;
            break;
          }
          case "string_agg": {
            const sep = m.separator ?? ", ";
            const seen = m.distinct === true ? new Set<string>() : undefined;
            const parts: string[] = [];
            for (const row of clearedRows) {
              const raw = m.valueSlot !== undefined
                ? row.values[m.valueSlot] ?? null
                : null;
              if (typeof raw !== "string" || raw.length === 0) continue;
              if (seen !== undefined) {
                if (seen.has(raw)) continue;
                seen.add(raw);
              }
              parts.push(raw);
            }
            measureValues[mIdx] = parts.join(sep);
            break;
          }
        }
      }

      const outValues: ScalarValue[] = [...group.groupValues, ...measureValues];
      const outSlots: TupleSlotMeta[] = outValues.map((_, idx) => ({
        slotId: idx,
        confId: groupConf,
        integId: groupInteg,
        lastSlotWriteSeq: 0,
      }));
      const header = createRowLabelHeader({
        declaredConfId: groupConf,
        declaredIntegId: EMPTY_INTEG_ID,
        derivedConfId: groupConf,
        derivedIntegId: groupInteg,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      });
      const tuple: StoredTuple = {
        relationId: 0,
        descriptorId: 1,
        primaryKey: gKey,
        createdSeq: 0,
        opIdx: 0,
        updatedSeq: 0,
        header,
        slots: outSlots,
        values: outValues,
        encodedBytes: new Uint8Array(0),
      };
      items.push({
        tuple,
        confId: groupConf,
        integId: groupInteg,
      });
    }

    return {
      status: "ok",
      stream: { items, ordered: false },
      skippedCount,
    };
  }

  /**
   * Helper evaluating clearance-sound `top_k`: walks Tier-1 sorted index plus
   * sparse personal `.uhot` merge until `K` viewer-cleared rows are collected.
   */
  #evalTopKTier2(
    view: ViewRecord,
    mat: MaterializedViewState,
    op: Extract<GraphOperator, { readonly kind: "top_k" }>,
    state: Extract<OperatorState, { readonly kind: "top_k" }>,
    demandState: DemandState,
    frontierHit: boolean,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
    quarantinedRows: readonly QuarantinedRowRecord[],
  ): ViewPullResult {
    const outcome = this.#evalTopKStateToStream(
      view,
      mat,
      op,
      state,
      options,
      boundary,
    );
    if (outcome.status === "refused") {
      return {
        status: "refused",
        reason: outcome.reason,
        demandState,
        frontierHit,
        rows: [],
        effectiveConfId: PUBLIC_CONF_ID,
        effectiveIntegId: EMPTY_INTEG_ID,
        quarantinedRows,
      };
    }

    const confInterner = this.#cfcEngine.confInterner;
    const rows: ViewOutputRow[] = [];
    let effectiveConfId = PUBLIC_CONF_ID;
    let effectiveIntegId: IntegRecordId | undefined;

    for (const item of outcome.stream.items) {
      effectiveConfId = confInterner.joinConf(
        effectiveConfId,
        item.confId,
        options.counters,
      );
      effectiveIntegId = effectiveIntegId === undefined
        ? item.integId
        : this.#cfcEngine.integTable.meetBranchPc(
          effectiveIntegId,
          item.integId,
        );
      rows.push({
        primaryKey: item.tuple.primaryKey,
        values: item.tuple.values,
        confId: item.confId,
        integId: item.integId,
        createdSeq: item.tuple.createdSeq,
        opIdx: item.tuple.opIdx,
      });
    }

    const skipAuditRecord = this.#maybeRecordSkipAudit(
      view,
      options,
      outcome.skippedCount,
    );
    return {
      status: "ok",
      demandState,
      frontierHit,
      rows,
      effectiveConfId,
      effectiveIntegId: effectiveIntegId ?? EMPTY_INTEG_ID,
      quarantinedRows,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
    };
  }

  /** Helper evaluating Tier-1 `top_k` sorted index into an ordered `EvaluatedStream`. */
  #evalTopKStateToStream(
    view: ViewRecord,
    mat: MaterializedViewState,
    op: Extract<GraphOperator, { readonly kind: "top_k" }>,
    state: Extract<OperatorState, { readonly kind: "top_k" }>,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const rowMode = this.#effectiveOperatorRowMode(
      view,
      op.operatorId,
      options.rowModeOverride,
    );
    if (
      rowMode === "cleared" &&
      this.#resolveSubgraphSkipPolicy(view, op.inputId) !== "audited"
    ) {
      return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
    }

    if (state.state.dirty) {
      state.state.sortedRows = [...state.state.rowsByPk.values()].sort((a, b) =>
        compareTopKTuples(a, b, op.orderBySlot, op.direction)
      );
      state.state.dirty = false;
    }

    const cutoff = state.state.truncatedCutoffTuple;
    const personalRows = options.includeUserPartitionDid !== undefined
      ? this.#collectUserPartitionRowsForOperator(
        view,
        op.inputId,
        options.includeUserPartitionDid,
      ).sort((a, b) => compareTopKTuples(a, b, op.orderBySlot, op.direction))
      : [];

    const sharedRows = state.state.sortedRows;
    const items: EvaluatedStreamItem[] = [];
    const seenPks = new Set<string>();
    let skippedCount = 0;
    let hitTruncationCutoff = false;

    let si = 0;
    let pi = 0;
    while (
      items.length < op.limit &&
      (si < sharedRows.length || pi < personalRows.length)
    ) {
      let nextTuple: StoredTuple;
      let fromShared = false;
      if (pi >= personalRows.length) {
        nextTuple = sharedRows[si++];
        fromShared = true;
      } else if (si >= sharedRows.length) {
        nextTuple = personalRows[pi++];
      } else {
        const cmp = compareTopKTuples(
          personalRows[pi],
          sharedRows[si],
          op.orderBySlot,
          op.direction,
        );
        if (cmp <= 0) {
          nextTuple = personalRows[pi++];
        } else {
          nextTuple = sharedRows[si++];
          fromShared = true;
        }
      }

      if (
        fromShared &&
        cutoff !== undefined &&
        compareTopKTuples(nextTuple, cutoff, op.orderBySlot, op.direction) > 0
      ) {
        hitTruncationCutoff = true;
        break;
      }

      if (seenPks.has(nextTuple.primaryKey)) {
        continue;
      }
      seenPks.add(nextTuple.primaryKey);
      if (options.counters !== undefined) {
        options.counters.rowsVisited += 1;
      }

      const rowConf = this.#rowEffectiveConf(nextTuple, options.counters);
      const check = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: rowConf,
          derivedIntegId: nextTuple.header.derivedIntegId,
          boundary,
          actorContext: options.actorContext,
        },
        options.counters,
      );

      if (!check.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            reason: "UNCLEARED_CONTRIBUTING_STRATUM",
          };
        }
        skippedCount += 1;
        continue;
      }

      items.push({
        tuple: nextTuple,
        confId: check.effectiveConfId,
        integId: nextTuple.header.derivedIntegId,
      });
    }

    if (
      cutoff !== undefined &&
      (hitTruncationCutoff || items.length < op.limit)
    ) {
      const kernelContext: KernelEvalContext = {
        kernelArgs: options.kernelArgs,
        externalRelations: options.externalRelations,
        callerDid: options.callerDid,
        clearedConfIds: options.clearedConfIds,
      };
      const rebuilt = this.#buildInitialMat(
        view,
        options.counters,
        kernelContext,
        mat.frontier.viewerTzBucket,
        mat.frontier.remoteFrontiers,
      );
      mat.operatorStates.clear();
      for (const [k, v] of rebuilt.operatorStates) {
        mat.operatorStates.set(k, v);
      }
      mat.viewerCache.clear();
      const refilled = mat.operatorStates.get(op.operatorId);
      if (refilled?.kind === "top_k") {
        return this.#evalTopKStateToStream(
          view,
          mat,
          op,
          refilled,
          options,
          boundary,
        );
      }
    }

    return {
      status: "ok",
      stream: { items, ordered: true },
      skippedCount,
    };
  }

  /** Helper evaluating clearance-sound `distinct` strata into an `EvaluatedStream`. */
  #evalDistinctStateToStream(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "distinct" }>,
    state: Extract<OperatorState, { readonly kind: "distinct" }>,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const rowMode = this.#effectiveOperatorRowMode(
      view,
      op.operatorId,
      options.rowModeOverride,
    );
    if (
      rowMode === "cleared" &&
      this.#resolveSubgraphSkipPolicy(view, op.inputId) !== "audited"
    ) {
      return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
    }

    const confInterner = this.#cfcEngine.confInterner;
    const items: EvaluatedStreamItem[] = [];
    let skippedCount = 0;

    const sortedKeys = [...state.keys.keys()].sort(utf8Compare);
    for (const dKey of sortedKeys) {
      const entry = state.keys.get(dKey)!;
      let clearedCount = 0;
      let keyConf = PUBLIC_CONF_ID;
      let keyInteg: IntegRecordId | undefined;
      let sampleTuple: StoredTuple | undefined;

      for (const [confId, stratum] of entry.strata) {
        if (stratum.count <= 0) continue;
        const stratumInteg = meetActiveIntegs(this.#cfcEngine, [
          stratum.integCounts,
        ]);
        const check = this.#cfcEngine.checkBoundary(
          {
            exchangedConfId: confId,
            derivedIntegId: stratumInteg,
            boundary,
            actorContext: options.actorContext,
          },
          options.counters,
        );
        if (!check.permitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              reason: "UNCLEARED_CONTRIBUTING_STRATUM",
            };
          }
          skippedCount += 1;
          continue;
        }
        clearedCount += stratum.count;
        keyConf = confInterner.joinConf(
          keyConf,
          check.effectiveConfId,
          options.counters,
        );
        keyInteg = keyInteg === undefined
          ? stratumInteg
          : this.#cfcEngine.integTable.meetBranchPc(keyInteg, stratumInteg);
        sampleTuple = stratum.sampleTuple;
      }

      if (clearedCount <= 0 || sampleTuple === undefined) {
        continue;
      }

      const resolvedInteg = keyInteg ?? EMPTY_INTEG_ID;
      const outSlots: TupleSlotMeta[] = entry.keyValues.map((_, idx) => ({
        slotId: idx,
        confId: keyConf,
        integId: resolvedInteg,
        lastSlotWriteSeq: sampleTuple.updatedSeq,
      }));
      const header = createRowLabelHeader({
        declaredConfId: keyConf,
        declaredIntegId: EMPTY_INTEG_ID,
        derivedConfId: keyConf,
        derivedIntegId: resolvedInteg,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      });
      const tuple: StoredTuple = {
        relationId: sampleTuple.relationId,
        descriptorId: sampleTuple.descriptorId,
        primaryKey: dKey,
        createdSeq: 0,
        opIdx: 0,
        updatedSeq: sampleTuple.updatedSeq,
        header,
        slots: outSlots,
        values: entry.keyValues,
        encodedBytes: new Uint8Array(0),
      };
      items.push({
        tuple,
        confId: keyConf,
        integId: resolvedInteg,
      });
    }

    return {
      status: "ok",
      stream: { items, ordered: false },
      skippedCount,
    };
  }

  /**
   * Helper evaluating clearance-sound `left_aspect_join` from Tier-1 `leftRows`
   * so right-hand `User(Alice)` matches never hide `(left, null)` from Bob.
   */
  #evalLeftAspectJoinFromTier1State(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "left_aspect_join" }>,
    state: LeftAspectJoinState,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const rowMode = options.rowModeOverride ?? op.rowMode;
    const stmtSkipPolicy = view.def.skipPolicies?.[op.statementRelationId] ??
      this.#resolveRelationSkipPolicy(op.statementRelationId);
    if (rowMode === "cleared" && stmtSkipPolicy !== "audited") {
      return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
    }

    const leftItems: EvaluatedStreamItem[] = [];
    let skippedLeft = 0;
    const sortedPks = [...state.leftRows.keys()].sort(utf8Compare);
    for (const pk of sortedPks) {
      const leftTuple = state.leftRows.get(pk)!;
      const leftConf = this.#rowEffectiveConf(leftTuple, options.counters);
      const leftCheck = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: leftConf,
          derivedIntegId: leftTuple.header.derivedIntegId,
          boundary,
          actorContext: options.actorContext,
        },
        options.counters,
      );
      if (!leftCheck.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            reason: "UNCLEARED_CONTRIBUTING_STRATUM",
          };
        }
        if (
          this.#resolveSubgraphSkipPolicy(view, op.leftInputId) !== "audited"
        ) {
          return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
        }
        skippedLeft += 1;
        continue;
      }
      leftItems.push({
        tuple: leftTuple,
        confId: leftCheck.effectiveConfId,
        integId: leftTuple.header.derivedIntegId,
      });
    }

    const joined = this.#evalLeftAspectJoinFromStream(
      view,
      op,
      { items: leftItems, ordered: false },
      options,
      boundary,
    );
    if (joined.status === "refused") {
      return joined;
    }
    return {
      status: "ok",
      stream: joined.stream,
      skippedCount: skippedLeft + joined.skippedCount,
    };
  }

  /** Helper evaluating `left_aspect_join` over an already viewer-cleared left stream. */
  #evalLeftAspectJoinFromStream(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "left_aspect_join" }>,
    leftStream: EvaluatedStream,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): Tier2StepOutcome {
    const rowMode = options.rowModeOverride ?? op.rowMode;
    const stmtSkipPolicy = view.def.skipPolicies?.[op.statementRelationId] ??
      this.#resolveRelationSkipPolicy(op.statementRelationId);
    if (rowMode === "cleared" && stmtSkipPolicy !== "audited") {
      return { status: "refused", reason: "SKIP_POLICY_FORBIDDEN" };
    }

    const acceptConfig: AcceptScopeConfig =
      options.acceptFilters?.[op.operatorId] ??
        view.def.acceptFilters?.[op.operatorId] ?? {
        scope: op.acceptScope,
        viewerPrincipal: options.actorContext.viewerPrincipal,
      };

    const confInterner = this.#cfcEngine.confInterner;
    const items: EvaluatedStreamItem[] = [];
    let skippedCount = 0;

    for (const leftItem of leftStream.items) {
      const leftTuple = leftItem.tuple;
      const leftConf = this.#rowEffectiveConf(leftTuple, options.counters);
      const stmtLayout = view.def.statementKeyLayouts?.[op.statementRelationId];
      const capVal = leftTuple.values[op.leftCapSlot];
      const targetHandleId = isCapabilityRef(capVal)
        ? capVal.handleId
        : stmtLayout !== undefined && typeof capVal === "string" &&
            capVal.length > 0
        ? capVal
        : undefined;
      const candidates = targetHandleId !== undefined
        ? this.#loadStatementMatches(
          op.statementRelationId,
          targetHandleId,
          options.includeUserPartitionDid,
          options.counters,
          stmtLayout?.targetSlot,
          stmtLayout?.targetKind,
          options.externalRelations,
        )
        : [];

      const clearedMatches: Provenanced<ScalarValue>[] = [];
      let rowConf = leftItem.confId;

      for (const stmt of candidates) {
        const stmtIssuer = stmt.issuerDid ??
          (stmtLayout !== undefined &&
              typeof stmt.values[stmtLayout.issuerSlot] === "string"
            ? stmt.values[stmtLayout.issuerSlot]
            : undefined);
        const issuerDidStr = typeof stmtIssuer === "string"
          ? stmtIssuer
          : undefined;
        if (!matchesAcceptScope(issuerDidStr, acceptConfig)) {
          continue;
        }
        const linkConf = isCapabilityRef(capVal)
          ? capVal.linkConfId
          : PUBLIC_CONF_ID;
        const presenceConfId = confInterner.joinConf(
          leftConf,
          confInterner.joinConf(linkConf, stmt.header.shapeConfId),
          options.counters,
        );
        const evalConf = confInterner.joinConf(
          presenceConfId,
          stmt.header.derivedConfId,
          options.counters,
        );
        const stmtCheck = this.#cfcEngine.checkBoundary(
          {
            exchangedConfId: evalConf,
            derivedIntegId: stmt.header.derivedIntegId,
            boundary,
            actorContext: options.actorContext,
          },
          options.counters,
        );
        if (!stmtCheck.permitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              reason: "UNCLEARED_CONTRIBUTING_STRATUM",
            };
          }
          skippedCount += 1;
          continue;
        }
        rowConf = confInterner.joinConf(
          rowConf,
          stmtCheck.effectiveConfId,
          options.counters,
        );
        const payloadSlot = stmtLayout?.payloadSlot ?? 2;
        clearedMatches.push({
          value: stmt.values[payloadSlot] ?? null,
          issuerDid: issuerDidStr ?? "",
          planHash: stmt.writerPlanHash ?? "",
          presenceConfId,
          payloadIntegId: stmt.slots[payloadSlot]?.integId ??
            stmt.header.derivedIntegId,
        });
      }

      // Base record columns retain their original untouched integrity.
      items.push({
        tuple: leftTuple,
        confId: rowConf,
        integId: leftItem.integId,
        ...(op.cardinality === "one"
          ? { aspectMatch: clearedMatches[0] ?? null }
          : { aspectMatches: clearedMatches }),
      });
    }

    return {
      status: "ok",
      stream: { items, ordered: leftStream.ordered },
      skippedCount,
    };
  }

  /** Helper running targeted Magic-Sets key lookup without materializing the view. */
  #executeMagicKeyLookup(
    view: ViewRecord,
    relationId: RelationId,
    lookupKey: string,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): ViewPullResult {
    const extRel = options.externalRelations?.[relationId];
    const tuple = extRel !== undefined
      ? extRel.find((t) => t.primaryKey === lookupKey)
      : (this.#store.getTuple(relationId, lookupKey, {
        counters: options.counters,
      }) ??
        (options.includeUserPartitionDid !== undefined
          ? this.#store.getTuple(relationId, lookupKey, {
            userPartitionDid: options.includeUserPartitionDid,
            counters: options.counters,
          })
          : undefined));
    if (tuple === undefined) {
      return {
        status: "ok",
        demandState: "Cold",
        frontierHit: false,
        rows: [],
        effectiveConfId: PUBLIC_CONF_ID,
        effectiveIntegId: EMPTY_INTEG_ID,
        quarantinedRows: [],
      };
    }

    const kernelContext: KernelEvalContext = {
      kernelArgs: options.kernelArgs,
      externalRelations: options.externalRelations,
      callerDid: options.callerDid,
      clearedConfIds: options.clearedConfIds,
    };

    // Run through any filter/map_project operators above scan(relationId).
    let currentTuples: StoredTuple[] = [tuple];
    const quarantinedRows: QuarantinedRowRecord[] = [];
    for (const op of view.topoOrder) {
      if (op.kind === "filter") {
        const next: StoredTuple[] = [];
        for (const t of currentTuples) {
          const res = this.#evalPredicate(
            view,
            op,
            t,
            options.counters,
            kernelContext,
          );
          if (!res.ok) {
            quarantinedRows.push({
              operatorId: op.operatorId,
              primaryKey: t.primaryKey,
              confId: t.header.derivedConfId,
              faultCode: res.faultCode,
              message: res.message,
            });
          } else if (res.passed) {
            next.push(
              res.extraConfId === PUBLIC_CONF_ID
                ? t
                : this.#withJoinedDerivedConf(
                  t,
                  res.extraConfId,
                  options.counters,
                ),
            );
          }
        }
        currentTuples = next;
      } else if (op.kind === "map_project") {
        const next: StoredTuple[] = [];
        for (const t of currentTuples) {
          const res = this.#evalProject(
            view,
            op,
            t,
            options.counters,
            kernelContext,
          );
          if (!res.ok) {
            quarantinedRows.push({
              operatorId: op.operatorId,
              primaryKey: t.primaryKey,
              confId: t.header.derivedConfId,
              faultCode: res.faultCode,
              message: res.message,
            });
          } else {
            next.push(res.tuple);
          }
        }
        currentTuples = next;
      }
    }

    const rootOp = view.opById.get(view.def.rootOperatorId);
    if (rootOp?.kind === "left_aspect_join") {
      const singleKeyState: LeftAspectJoinState = {
        leftRows: new Map(currentTuples.map((t) => [t.primaryKey, t])),
      };
      const outcome = this.#evalLeftAspectJoinFromTier1State(
        view,
        rootOp,
        singleKeyState,
        options,
        boundary,
      );
      if (outcome.status === "refused") {
        return {
          status: "refused",
          reason: outcome.reason,
          demandState: "Cold",
          frontierHit: false,
          rows: [],
          effectiveConfId: PUBLIC_CONF_ID,
          effectiveIntegId: EMPTY_INTEG_ID,
          quarantinedRows,
        };
      }
      const rows: ViewOutputRow[] = [];
      let overallConf = PUBLIC_CONF_ID;
      let overallInteg: IntegRecordId | undefined;
      for (const item of outcome.stream.items) {
        overallConf = this.#cfcEngine.confInterner.joinConf(
          overallConf,
          item.confId,
          options.counters,
        );
        overallInteg = overallInteg === undefined
          ? item.integId
          : this.#cfcEngine.integTable.meetBranchPc(overallInteg, item.integId);
        rows.push({
          primaryKey: item.tuple.primaryKey,
          values: item.tuple.values,
          confId: item.confId,
          integId: item.integId,
          createdSeq: item.tuple.createdSeq,
          opIdx: item.tuple.opIdx,
          ...(item.aspectMatch !== undefined
            ? { aspectMatch: item.aspectMatch }
            : {}),
          ...(item.aspectMatches !== undefined
            ? { aspectMatches: item.aspectMatches }
            : {}),
        });
      }
      const skipAuditRecord = this.#maybeRecordSkipAudit(
        view,
        options,
        outcome.skippedCount,
      );
      return {
        status: "ok",
        demandState: "Cold",
        frontierHit: false,
        rows,
        effectiveConfId: overallConf,
        effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
        quarantinedRows,
        ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
      };
    }

    const rowMode = options.rowModeOverride ?? "fail";
    if (rowMode === "cleared" && this.#resolveSkipPolicy(view) !== "audited") {
      return {
        status: "refused",
        reason: "SKIP_POLICY_FORBIDDEN",
        demandState: "Cold",
        frontierHit: false,
        rows: [],
        effectiveConfId: PUBLIC_CONF_ID,
        effectiveIntegId: EMPTY_INTEG_ID,
        quarantinedRows,
      };
    }

    const rows: ViewOutputRow[] = [];
    let effectiveConfId = PUBLIC_CONF_ID;
    let effectiveIntegId: IntegRecordId | undefined;
    let skippedCount = 0;

    for (const t of currentTuples) {
      const rowConf = this.#rowEffectiveConf(t, options.counters);
      const check = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: rowConf,
          derivedIntegId: t.header.derivedIntegId,
          boundary,
          actorContext: options.actorContext,
        },
        options.counters,
      );
      if (!check.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            reason: "UNCLEARED_CONTRIBUTING_STRATUM",
            demandState: "Cold",
            frontierHit: false,
            rows: [],
            effectiveConfId: PUBLIC_CONF_ID,
            effectiveIntegId: EMPTY_INTEG_ID,
            quarantinedRows,
          };
        }
        skippedCount += 1;
        continue;
      }
      effectiveConfId = this.#cfcEngine.confInterner.joinConf(
        effectiveConfId,
        check.effectiveConfId,
        options.counters,
      );
      effectiveIntegId = effectiveIntegId === undefined
        ? t.header.derivedIntegId
        : this.#cfcEngine.integTable.meetBranchPc(
          effectiveIntegId,
          t.header.derivedIntegId,
        );
      rows.push({
        primaryKey: t.primaryKey,
        values: t.values,
        confId: check.effectiveConfId,
        integId: t.header.derivedIntegId,
        createdSeq: t.createdSeq,
        opIdx: t.opIdx,
      });
    }

    const skipAuditRecord = this.#maybeRecordSkipAudit(
      view,
      options,
      skippedCount,
    );
    return {
      status: "ok",
      demandState: "Cold",
      frontierHit: false,
      rows,
      effectiveConfId,
      effectiveIntegId: effectiveIntegId ?? EMPTY_INTEG_ID,
      quarantinedRows,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
    };
  }

  /** Helper building positional SSA arguments `[tupleArg, ...kernelArgs]` up to `fn.paramTypes.length`. */
  #buildKernelVmInput(
    fn: TypedSsaFunction,
    operatorId: string,
    tuple: StoredTuple,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ): ExtendedVmExecutionInput {
    const args: VmSidecarValue[] = [{
      confId: tuple.header.derivedConfId,
      integId: tuple.header.derivedIntegId,
      value: tuple,
    }];
    const extraCount = Math.max(0, fn.paramTypes.length - 1);
    const provided = kernelContext?.kernelArgs;
    for (let i = 0; i < extraCount; i++) {
      const raw = provided?.[i];
      if (raw !== undefined) {
        args.push({
          confId: raw.confId ?? PUBLIC_CONF_ID,
          integId: raw.integId ?? EMPTY_INTEG_ID,
          value: raw.value,
        });
      } else {
        args.push({
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          value: null,
        });
      }
    }

    const hasReadRelations = fn.declaredReadRelations.length > 0;
    const extRelations = kernelContext?.externalRelations;
    const customResolver = this.#tupleResolver;
    const tupleResolver = hasReadRelations
      ? (relId: RelationId, pk: string): StoredTuple | undefined => {
        if (extRelations !== undefined && Object.hasOwn(extRelations, relId)) {
          const idxMap = this.#getExternalRelationIndex(extRelations);
          return idxMap.get(relId)?.get(pk);
        }
        if (customResolver !== undefined) {
          return customResolver(relId, pk, kernelContext?.callerDid, counters);
        }
        const shared = this.#store.getTuple(relId, pk, { counters });
        if (shared !== undefined || kernelContext?.callerDid === undefined) {
          return shared;
        }
        return this.#store.getTuple(relId, pk, {
          userPartitionDid: kernelContext.callerDid,
          counters,
        });
      }
      : undefined;

    const lattice = this.#getSmallSpaceLattice() ??
      this.#buildLatticeConfig(
        tuple,
        counters,
        args,
        undefined,
        kernelContext?.clearedConfIds,
      );
    return {
      func: fn,
      eventId: `ivm:${operatorId}:${tuple.primaryKey}`,
      commitSeq: tuple.updatedSeq,
      args,
      ...(tupleResolver !== undefined
        ? { tupleResolver, onDemandReads: true }
        : {}),
      lattice,
      ...(kernelContext?.callerDid !== undefined
        ? { callerDid: kernelContext.callerDid }
        : {}),
      ...(kernelContext?.clearedConfIds !== undefined
        ? { clearedConfIds: kernelContext.clearedConfIds }
        : {}),
    };
  }

  /** Helper evaluating a `filter` operator's SSA kernel or native predicate. */
  #evalPredicate(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "filter" }>,
    tuple: StoredTuple,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ):
    | {
      readonly ok: true;
      readonly passed: boolean;
      readonly extraConfId: ConfClassId;
    }
    | {
      readonly ok: false;
      readonly faultCode: string;
      readonly message: string;
    } {
    const fn = view.fnByName.get(op.predicateFn);
    if (fn !== undefined) {
      const vmInput = this.#buildKernelVmInput(
        fn,
        op.operatorId,
        tuple,
        counters,
        kernelContext,
      );
      const exec = this.#wasmEngine !== undefined
        ? this.#wasmEngine.executeFunction(vmInput)
        : executeSsaFunctionReference(vmInput);
      if (!exec.ok) {
        return {
          ok: false,
          faultCode: exec.fault?.code ?? "KernelFault",
          message: exec.fault?.message ?? "SSA kernel fault",
        };
      }
      return {
        ok: true,
        passed: exec.returnValue?.value === true,
        extraConfId: exec.returnValue?.confId ?? PUBLIC_CONF_ID,
      };
    }

    const nativeFn = view.def.nativePredicates?.[op.predicateFn];
    if (nativeFn === undefined) {
      throw new Error(`Unknown predicateFn ${op.predicateFn}`);
    }
    try {
      return {
        ok: true,
        passed: nativeFn(tuple),
        extraConfId: PUBLIC_CONF_ID,
      };
    } catch (err) {
      const faultCode = err instanceof KernelFuelExhaustedError
        ? "FuelExhausted"
        : "KernelFault";
      return {
        ok: false,
        faultCode,
        message: err instanceof Error ? err.message : String(err),
      };
    }
  }

  /** Helper evaluating a `map_project` operator's SSA kernel or native function. */
  #evalProject(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "map_project" }>,
    tuple: StoredTuple,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ):
    | { readonly ok: true; readonly tuple: StoredTuple }
    | {
      readonly ok: false;
      readonly faultCode: string;
      readonly message: string;
    } {
    const fn = view.fnByName.get(op.projectFn);
    if (fn !== undefined) {
      const vmInput = this.#buildKernelVmInput(
        fn,
        op.operatorId,
        tuple,
        counters,
        kernelContext,
      );
      const exec = this.#wasmEngine !== undefined
        ? this.#wasmEngine.executeFunction(vmInput)
        : executeSsaFunctionReference(vmInput);
      if (!exec.ok) {
        return {
          ok: false,
          faultCode: exec.fault?.code ?? "KernelFault",
          message: exec.fault?.message ?? "SSA kernel fault",
        };
      }
      const ret = exec.returnValue!;
      if (isStoredTupleValue(ret.value)) {
        const projected = ret.value;
        const confInterner = this.#cfcEngine.confInterner;
        const mergedDerivedConf = confInterner.joinConf(
          projected.header.derivedConfId,
          tuple.header.derivedConfId,
          counters,
        );
        const mergedShapeConf = confInterner.joinConf(
          projected.header.shapeConfId,
          tuple.header.shapeConfId,
          counters,
        );
        const mergedLinkConf = confInterner.joinConf(
          projected.header.linkCarriedConfId,
          tuple.header.linkCarriedConfId,
          counters,
        );
        const headerChanged =
          mergedDerivedConf !== projected.header.derivedConfId ||
          mergedShapeConf !== projected.header.shapeConfId ||
          mergedLinkConf !== projected.header.linkCarriedConfId;
        const needsRebuild = headerChanged ||
          projected.encodedBytes.length === 0 ||
          projected.createdSeq !== tuple.createdSeq ||
          projected.opIdx !== tuple.opIdx ||
          projected.updatedSeq !== tuple.updatedSeq;
        if (!needsRebuild) {
          return { ok: true, tuple: projected };
        }
        const mergedHeader = headerChanged
          ? createRowLabelHeader({
            declaredConfId: projected.header.declaredConfId,
            declaredIntegId: projected.header.declaredIntegId,
            derivedConfId: mergedDerivedConf,
            derivedIntegId: projected.header.derivedIntegId,
            shapeConfId: mergedShapeConf,
            linkCarriedConfId: mergedLinkConf,
          })
          : projected.header;
        const rebuiltLogical: Omit<StoredTuple, "encodedBytes"> = {
          relationId: projected.relationId,
          descriptorId: projected.descriptorId,
          primaryKey: projected.primaryKey,
          createdSeq: tuple.createdSeq,
          opIdx: tuple.opIdx,
          updatedSeq: tuple.updatedSeq,
          header: mergedHeader,
          slots: projected.slots,
          values: projected.values,
          ...(projected.issuerDid !== undefined
            ? { issuerDid: projected.issuerDid }
            : tuple.issuerDid !== undefined
            ? { issuerDid: tuple.issuerDid }
            : {}),
          ...(projected.writerPlanHash !== undefined
            ? { writerPlanHash: projected.writerPlanHash }
            : tuple.writerPlanHash !== undefined
            ? { writerPlanHash: tuple.writerPlanHash }
            : {}),
        };
        return {
          ok: true,
          tuple: {
            ...rebuiltLogical,
            encodedBytes: encodeBinaryTuple(rebuiltLogical),
          },
        };
      }
      const projectedSlots: TupleSlotMeta[] = [];
      const projectedValues: ScalarValue[] = [];
      for (const sId of op.preservedSlots ?? []) {
        if (sId < tuple.slots.length) {
          projectedSlots.push({
            ...tuple.slots[sId],
            slotId: projectedSlots.length,
          });
          projectedValues.push(tuple.values[sId]);
        }
      }
      projectedSlots.push({
        slotId: projectedSlots.length,
        confId: ret.confId,
        integId: ret.integId,
        lastSlotWriteSeq: tuple.updatedSeq,
      });
      projectedValues.push(ret.value);

      const header = createRowLabelHeader({
        declaredConfId: tuple.header.declaredConfId,
        declaredIntegId: EMPTY_INTEG_ID,
        derivedConfId: this.#cfcEngine.confInterner.joinConf(
          tuple.header.derivedConfId,
          ret.confId,
          counters,
        ),
        derivedIntegId: ret.integId,
        shapeConfId: tuple.header.shapeConfId,
        linkCarriedConfId: tuple.header.linkCarriedConfId,
      });
      const logical: Omit<StoredTuple, "encodedBytes"> = {
        relationId: tuple.relationId,
        descriptorId: tuple.descriptorId,
        primaryKey: tuple.primaryKey,
        createdSeq: tuple.createdSeq,
        opIdx: tuple.opIdx,
        updatedSeq: tuple.updatedSeq,
        header,
        slots: projectedSlots,
        values: projectedValues,
      };
      return {
        ok: true,
        tuple: { ...logical, encodedBytes: encodeBinaryTuple(logical) },
      };
    }

    const nativeFn = view.def.nativeProjections?.[op.projectFn];
    if (nativeFn === undefined) {
      throw new Error(`Unknown projectFn ${op.projectFn}`);
    }
    try {
      return { ok: true, tuple: nativeFn(tuple) };
    } catch (err) {
      const faultCode = err instanceof KernelFuelExhaustedError
        ? "FuelExhausted"
        : "KernelFault";
      return {
        ok: false,
        faultCode,
        message: err instanceof Error ? err.message : String(err),
      };
    }
  }

  /** Helper assembling `VmLatticeConfig` over tuple and argument labels for SSA execution. */
  #buildLatticeConfig(
    tuple: StoredTuple | undefined,
    counters?: WorkCounters,
    extraArgs?: readonly VmSidecarValue[],
    extraTuples?: readonly StoredTuple[],
    clearedConfIds?: readonly ConfClassId[],
  ): VmLatticeConfig {
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const confSet = new Set<ConfClassId>([PUBLIC_CONF_ID]);
    const integSet = new Set<IntegRecordId>([EMPTY_INTEG_ID]);

    const addTupleLabels = (t: StoredTuple): void => {
      confSet.add(t.header.derivedConfId);
      confSet.add(t.header.shapeConfId);
      confSet.add(t.header.linkCarriedConfId);
      integSet.add(t.header.derivedIntegId);
      for (const s of t.slots) {
        confSet.add(s.confId);
        integSet.add(s.integId);
      }
      for (const v of t.values) {
        if (isCapabilityRef(v)) {
          confSet.add(v.linkConfId);
          integSet.add(v.linkIntegId);
        }
      }
    };

    if (tuple !== undefined) {
      addTupleLabels(tuple);
    }
    if (extraArgs !== undefined) {
      for (let i = tuple !== undefined ? 1 : 0; i < extraArgs.length; i++) {
        const a = extraArgs[i];
        confSet.add(a.confId);
        integSet.add(a.integId);
        if (isCapabilityRef(a.value)) {
          confSet.add(a.value.linkConfId);
          integSet.add(a.value.linkIntegId);
        }
      }
    }
    if (extraTuples !== undefined) {
      for (const t of extraTuples) {
        addTupleLabels(t);
      }
    }
    if (clearedConfIds !== undefined) {
      for (const c of clearedConfIds) {
        confSet.add(c);
      }
    }

    const confs = [...confSet];
    for (let i = 0; i < confs.length; i++) {
      for (let j = 0; j <= i; j++) {
        const joined = confInterner.joinConf(confs[i], confs[j], counters);
        if (!confSet.has(joined)) {
          confSet.add(joined);
          confs.push(joined);
        }
      }
    }
    const integs = [...integSet];
    for (let i = 0; i < integs.length; i++) {
      for (let j = 0; j <= i; j++) {
        const met = integTable.meetBranchPc(integs[i], integs[j]);
        if (!integSet.has(met)) {
          integSet.add(met);
          integs.push(met);
        }
      }
    }
    const confJoins: [ConfClassId, ConfClassId, ConfClassId][] = [];
    const confFlows: [ConfClassId, ConfClassId, boolean][] = [];
    for (const a of confs) {
      for (const b of confs) {
        confJoins.push([a, b, confInterner.joinConf(a, b, counters)]);
        confFlows.push([
          a,
          b,
          confInterner.canFlowStructural(a, b, undefined, counters),
        ]);
      }
    }
    const integMeets: [IntegRecordId, IntegRecordId, IntegRecordId][] = [];
    for (const a of integs) {
      for (const b of integs) {
        integMeets.push([a, b, integTable.meetBranchPc(a, b)]);
      }
    }
    return { confJoins, confFlows, integMeets };
  }

  /** Lazily indexes `externalRelations` by `(relationId -> primaryKey -> StoredTuple)` in `O(1)`. */
  #getExternalRelationIndex(
    extRelations: Readonly<Record<number, readonly StoredTuple[]>>,
  ): Map<number, Map<string, StoredTuple>> {
    let cached = this.#externalRelIndexCache.get(extRelations);
    if (cached !== undefined) {
      return cached;
    }
    cached = new Map<number, Map<string, StoredTuple>>();
    for (const [relKey, rows] of Object.entries(extRelations)) {
      const relId = Number(relKey);
      const byPk = new Map<string, StoredTuple>();
      for (const row of rows) {
        byPk.set(row.primaryKey, row);
      }
      cached.set(relId, byPk);
    }
    this.#externalRelIndexCache.set(extRelations, cached);
    return cached;
  }

  /**
   * Returns a cached full-space `VmLatticeConfig` when label cardinality is
   * bounded (`<= 64` confidentiality classes and `<= 128` integrity records),
   * avoiding per-tuple lattice reconstruction across multi-thousand-row scans.
   */
  #getSmallSpaceLattice(): VmLatticeConfig | undefined {
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const dataClasses = confInterner.dataClassIds;
    const integSize = integTable.recordCount;
    if (dataClasses.length > 64 || integSize > 128) {
      return undefined;
    }
    const prev = this.#cachedSmallLattice;
    if (
      prev !== undefined &&
      prev.confSize === dataClasses.length &&
      prev.integSize === integSize
    ) {
      return prev.config;
    }
    const closedSet = new Set<ConfClassId>(dataClasses);
    const closedList = [...dataClasses];
    for (let i = 0; i < closedList.length; i++) {
      if (closedList[i] === PUBLIC_CONF_ID) continue;
      for (let j = 0; j < i; j++) {
        if (closedList[j] === PUBLIC_CONF_ID) continue;
        const joined = confInterner.joinConf(closedList[i], closedList[j]);
        if (!closedSet.has(joined)) {
          closedSet.add(joined);
          closedList.push(joined);
        }
      }
    }
    const confJoins: [ConfClassId, ConfClassId, ConfClassId][] = [];
    const confFlows: [ConfClassId, ConfClassId, boolean][] = [];
    for (const a of closedList) {
      for (const b of closedList) {
        confJoins.push([a, b, confInterner.joinConf(a, b)]);
        confFlows.push([a, b, confInterner.canFlowStructural(a, b)]);
      }
    }
    const integMeets: [IntegRecordId, IntegRecordId, IntegRecordId][] = [];
    for (let a = 0; a < integSize; a++) {
      for (let b = 0; b < integSize; b++) {
        integMeets.push([a, b, integTable.meetBranchPc(a, b)]);
      }
    }
    const config: VmLatticeConfig = { confJoins, confFlows, integMeets };
    this.#cachedSmallLattice = {
      confSize: confInterner.dataClassIds.length,
      integSize,
      config,
    };
    return config;
  }

  /** Helper returning `header.derivedConfId ⊔ header.shapeConfId ⊔ linkCarried`. */
  #rowEffectiveConf(
    tuple: StoredTuple,
    counters?: WorkCounters,
  ): ConfClassId {
    const confInterner = this.#cfcEngine.confInterner;
    const withShape = confInterner.joinConf(
      tuple.header.derivedConfId,
      tuple.header.shapeConfId,
      counters,
    );
    return confInterner.joinConf(
      withShape,
      tuple.header.linkCarriedConfId,
      counters,
    );
  }

  /** Helper cloning `tuple` with `extraConfId` joined into `derivedConfId`. */
  #withJoinedDerivedConf(
    tuple: StoredTuple,
    extraConfId: ConfClassId,
    counters?: WorkCounters,
  ): StoredTuple {
    const joined = this.#cfcEngine.confInterner.joinConf(
      tuple.header.derivedConfId,
      extraConfId,
      counters,
    );
    if (joined === tuple.header.derivedConfId) {
      return tuple;
    }
    const logical: Omit<StoredTuple, "encodedBytes"> = {
      relationId: tuple.relationId,
      descriptorId: tuple.descriptorId,
      primaryKey: tuple.primaryKey,
      createdSeq: tuple.createdSeq,
      opIdx: tuple.opIdx,
      updatedSeq: tuple.updatedSeq,
      header: { ...tuple.header, derivedConfId: joined },
      slots: tuple.slots,
      values: tuple.values,
      ...(tuple.issuerDid !== undefined ? { issuerDid: tuple.issuerDid } : {}),
      ...(tuple.writerPlanHash !== undefined
        ? { writerPlanHash: tuple.writerPlanHash }
        : {}),
    };
    return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
  }

  /** Helper loading right-hand statement matches across external, shared, and user partitions. */
  #loadStatementMatches(
    statementRelationId: RelationId,
    targetHandleId: string,
    includeUserPartitionDid: string | undefined,
    counters?: WorkCounters,
    explicitTargetSlot?: SlotId,
    targetKind?: RelationSchema["columns"][number]["kind"],
    externalRelations?: Readonly<Record<number, readonly StoredTuple[]>>,
  ): StoredTuple[] {
    const matchesTarget = (t: StoredTuple): boolean => {
      if (explicitTargetSlot === undefined) {
        return true;
      }
      const val = t.values[explicitTargetSlot];
      return isCapabilityRef(val)
        ? val.handleId === targetHandleId
        : val === targetHandleId;
    };

    const ext = externalRelations?.[statementRelationId];
    if (ext !== undefined) {
      const slot = explicitTargetSlot ?? 1;
      return ext.filter((t) => {
        const val = t.values[slot];
        return isCapabilityRef(val)
          ? val.handleId === targetHandleId
          : val === targetHandleId;
      });
    }

    const shared = targetKind !== undefined && targetKind !== "cap"
      ? this.#store
        .scanRelation(statementRelationId, { counters })
        .filter(matchesTarget)
      : this.#store
        .probeByTargetCap(statementRelationId, targetHandleId, counters)
        .filter(matchesTarget);
    if (includeUserPartitionDid === undefined) {
      return [...shared];
    }
    const targetSlot = explicitTargetSlot ?? 1;
    const userMatches = this.#store instanceof InMemoryTupleStore
      ? this.#store
        .probeUserPartitionByTargetCap(
          statementRelationId,
          targetHandleId,
          includeUserPartitionDid,
          counters,
        )
        .filter(matchesTarget)
      : this.#store
        .scanRelation(statementRelationId, {
          includeUserPartitionDid,
          counters,
        })
        .filter((t) => {
          const val = t.values[targetSlot];
          return isCapabilityRef(val)
            ? val.handleId === targetHandleId
            : explicitTargetSlot !== undefined && val === targetHandleId;
        });
    const merged = new Map<string, StoredTuple>();
    for (const t of shared) merged.set(t.primaryKey, t);
    for (const t of userMatches) merged.set(t.primaryKey, t);
    return [...merged.values()];
  }

  /** Helper collecting rows from an isolated `user_cur` partition for `opId`. */
  #collectUserPartitionRowsForOperator(
    view: ViewRecord,
    opId: string,
    userPartitionDid: string,
  ): StoredTuple[] {
    const op = view.opById.get(opId);
    if (op === undefined) return [];
    if (op.kind === "scan") {
      return this.#collectUserPartitionRowsForRelation(
        op.relationId,
        userPartitionDid,
      );
    }
    if (op.kind === "filter") {
      const inputRows = this.#collectUserPartitionRowsForOperator(
        view,
        op.inputId,
        userPartitionDid,
      );
      const out: StoredTuple[] = [];
      for (const t of inputRows) {
        const res = this.#evalPredicate(view, op, t);
        if (res.ok && res.passed) {
          out.push(
            res.extraConfId === PUBLIC_CONF_ID
              ? t
              : this.#withJoinedDerivedConf(t, res.extraConfId),
          );
        }
      }
      return out;
    }
    if (op.kind === "map_project") {
      const inputRows = this.#collectUserPartitionRowsForOperator(
        view,
        op.inputId,
        userPartitionDid,
      );
      const out: StoredTuple[] = [];
      for (const t of inputRows) {
        const res = this.#evalProject(view, op, t);
        if (res.ok) {
          out.push(res.tuple);
        }
      }
      return out;
    }
    return [];
  }

  /** Helper merging optional `user_cur` tuples into standard root output. */
  #mergeUserPartitionForRoot(
    view: ViewRecord,
    rootOp: GraphOperator,
    sharedTuples: StoredTuple[],
    options: ViewPullOptions,
  ): StoredTuple[] {
    if (options.includeUserPartitionDid === undefined) {
      return sharedTuples;
    }
    const userRows = this.#collectUserPartitionRowsForOperator(
      view,
      rootOp.operatorId,
      options.includeUserPartitionDid,
    );
    if (userRows.length === 0) {
      return sharedTuples;
    }
    const merged = new Map<string, StoredTuple>();
    for (const t of sharedTuples) merged.set(t.primaryKey, t);
    for (const t of userRows) merged.set(t.primaryKey, t);
    return [...merged.values()].sort((a, b) =>
      utf8Compare(a.primaryKey, b.primaryKey)
    );
  }

  /** Helper returning sorted tuples of a row-producing `OperatorState`. */
  #tuplesOfState(state: OperatorState): StoredTuple[] {
    if (
      state.kind === "scan" ||
      state.kind === "filter" ||
      state.kind === "map_project"
    ) {
      return [...state.rows.values()].sort((a, b) =>
        utf8Compare(a.primaryKey, b.primaryKey)
      );
    }
    if (state.kind === "inner_join") {
      return [...state.state.outputRows.values()].sort((a, b) =>
        utf8Compare(a.primaryKey, b.primaryKey)
      );
    }
    return [];
  }

  /** Helper collecting all quarantined rows across `mat.operatorStates`. */
  #collectQuarantinedRows(
    mat: MaterializedViewState,
  ): QuarantinedRowRecord[] {
    const out: QuarantinedRowRecord[] = [];
    for (const state of mat.operatorStates.values()) {
      if (state.kind === "filter" || state.kind === "map_project") {
        for (const q of state.quarantined.values()) {
          out.push(q);
        }
      }
    }
    return out;
  }

  /** Helper computing earliest `Expires(t)` epoch second across `mat` rows. */
  #computeViewValidUntil(
    view: ViewRecord,
    mat: MaterializedViewState,
  ): number {
    let minExpiry = Infinity;
    const interner = this.#cfcEngine.confInterner;
    const visitTuple = (tuple: StoredTuple): void => {
      const exp = this.#tupleMinExpiry(
        tuple,
        interner.coarseExpiryBucketSec(this.#rowEffectiveConf(tuple)),
      );
      if (exp < minExpiry) minExpiry = exp;
    };

    for (const op of view.topoOrder) {
      const state = mat.operatorStates.get(op.operatorId);
      if (state === undefined) continue;
      if (
        state.kind === "scan" ||
        state.kind === "filter" ||
        state.kind === "map_project"
      ) {
        for (const tuple of state.rows.values()) {
          visitTuple(tuple);
        }
      } else if (state.kind === "inner_join") {
        for (const tuple of state.state.outputRows.values()) {
          visitTuple(tuple);
        }
      } else if (state.kind === "left_join") {
        for (const tuple of state.state.left.rowsByPk.values()) {
          visitTuple(tuple);
        }
        for (const tuple of state.state.right.rowsByPk.values()) {
          visitTuple(tuple);
        }
      } else if (state.kind === "left_aspect_join") {
        for (const tuple of state.state.leftRows.values()) {
          visitTuple(tuple);
        }
      } else if (state.kind === "distinct") {
        for (const entry of state.keys.values()) {
          for (const confId of entry.strata.keys()) {
            const c = interner.coarseExpiryBucketSec(confId);
            if (c < minExpiry) minExpiry = c;
          }
        }
      } else if (state.kind === "aggregate") {
        for (const group of state.groups.values()) {
          for (const confId of group.strata.keys()) {
            const c = interner.coarseExpiryBucketSec(confId);
            if (c < minExpiry) minExpiry = c;
          }
          for (const bucket of group.spilledBuckets.values()) {
            if (bucket.minValidUntilSec < minExpiry) {
              minExpiry = bucket.minValidUntilSec;
            }
          }
        }
      }
    }
    return minExpiry;
  }

  /** Helper computing minimum expiry across tuple header class and slot deadlines. */
  #tupleMinExpiry(tuple: StoredTuple, confExpiry: number): number {
    let minSec = confExpiry;
    for (const s of tuple.slots) {
      if (s.expiryEpochSec !== undefined && s.expiryEpochSec < minSec) {
        minSec = s.expiryEpochSec;
      }
    }
    return minSec;
  }

  /** Helper resolving the effective `SkipPolicy` across all bound relations of `view`. */
  #resolveSkipPolicy(view: ViewRecord): SkipPolicy {
    return this.#resolveRelationsSkipPolicy(view, view.boundRelations);
  }

  /** Helper resolving the effective `SkipPolicy` for an operator's source relations. */
  #resolveSubgraphSkipPolicy(view: ViewRecord, opId: string): SkipPolicy {
    const rels = view.sourceRelationsByOp.get(opId) ?? view.boundRelations;
    return this.#resolveRelationsSkipPolicy(view, rels);
  }

  /** Helper resolving `SkipPolicy` across a subset of relation IDs. */
  #resolveRelationsSkipPolicy(
    view: ViewRecord,
    relations: readonly RelationId[],
  ): SkipPolicy {
    for (const relId of relations) {
      const override = view.def.skipPolicies?.[relId];
      if (override !== undefined) {
        if (override === "forbidden") return "forbidden";
        continue;
      }
      if (this.#resolveRelationSkipPolicy(relId) === "forbidden") {
        return "forbidden";
      }
    }
    return relations.length > 0 ? "audited" : "forbidden";
  }

  /** Helper resolving `SkipPolicy` for one relation from `TupleStore`. */
  #resolveRelationSkipPolicy(relationId: RelationId): SkipPolicy {
    if (this.#store instanceof InMemoryTupleStore) {
      return this.#store.schemaOf(relationId)?.skipPolicy ?? "forbidden";
    }
    if (hasRegisteredSchemasMethod(this.#store)) {
      const schema = this.#store
        .registeredSchemas()
        .find((s) => s.relationId === relationId);
      return schema?.skipPolicy ?? "forbidden";
    }
    return "forbidden";
  }

  /** Helper creating and recording a `SkipAuditRecord` if `skippedCount >= 1`. */
  #maybeRecordSkipAudit(
    view: ViewRecord,
    options: ViewPullOptions,
    skippedCount: number,
  ): SkipAuditRecord | undefined {
    if (skippedCount < 1) {
      return undefined;
    }
    const record: SkipAuditRecord = {
      queryId: options.queryId ?? view.def.viewId,
      viewerPrincipal: options.actorContext.viewerPrincipal,
      skippedStrataCount: skippedCount,
      timestampSec: options.actorContext.nowSec,
    };
    this.#skipAuditLog.push(record);
    return record;
  }

  /** Helper building a stable viewer key for `EffectiveMask` bucketing. */
  #viewerProfileKey(
    actorContext: ActorContext,
    boundary: BoundaryProfile,
    rowModeOverride?: RowMode,
  ): string {
    return `${
      actorContext.viewerPrincipal ?? "anon"
    }|${boundary.boundaryProfileId}|${rowModeOverride ?? "default"}`;
  }

  /**
   * Locates a Tier-1 `top_k` operator whose upstream subgraph is purely
   * `scan(localRel) -> (filter | map_project)*` with no side consumers or other
   * scans of `localRel`, enabling `max(4K, 256)` checkpoint truncation.
   */
  #findCheckpointTruncatableTopK(view: ViewRecord):
    | {
      readonly topKOp: Extract<GraphOperator, { readonly kind: "top_k" }>;
      readonly localRelationId: RelationId;
    }
    | undefined {
    const candidates = view.topoOrder.filter(
      (op): op is Extract<GraphOperator, { readonly kind: "top_k" }> =>
        op.kind === "top_k" && view.tier1ExactOps.has(op.inputId),
    );
    for (const topKOp of candidates) {
      const upstreamIds = new Set<string>();
      let validUpstream = true;
      let localRelId: RelationId | undefined;
      const collectUpstream = (opId: string): void => {
        if (!validUpstream || upstreamIds.has(opId)) return;
        const op = view.opById.get(opId);
        if (op === undefined) {
          validUpstream = false;
          return;
        }
        if (op.kind === "scan") {
          if (localRelId !== undefined && localRelId !== op.relationId) {
            validUpstream = false;
            return;
          }
          localRelId = op.relationId;
          upstreamIds.add(opId);
          return;
        }
        if (op.kind === "filter" || op.kind === "map_project") {
          upstreamIds.add(opId);
          collectUpstream(op.inputId);
          return;
        }
        validUpstream = false;
      };
      collectUpstream(topKOp.inputId);
      if (
        !validUpstream ||
        localRelId === undefined ||
        view.indirectReadRelations.has(localRelId)
      ) {
        continue;
      }
      let leaked = false;
      for (const op of view.topoOrder) {
        if (
          upstreamIds.has(op.operatorId) || op.operatorId === topKOp.operatorId
        ) {
          continue;
        }
        if (op.kind === "scan" && op.relationId === localRelId) {
          leaked = true;
          break;
        }
        if (
          op.kind === "left_aspect_join" &&
          op.statementRelationId === localRelId
        ) {
          leaked = true;
          break;
        }
        if (
          (op.kind === "filter" ||
            op.kind === "map_project" ||
            op.kind === "aggregate" ||
            op.kind === "top_k" ||
            op.kind === "distinct") &&
          upstreamIds.has(op.inputId)
        ) {
          leaked = true;
          break;
        }
        if (
          (op.kind === "inner_join" || op.kind === "left_join") &&
          (upstreamIds.has(op.leftInputId) || upstreamIds.has(op.rightInputId))
        ) {
          leaked = true;
          break;
        }
        if (
          op.kind === "left_aspect_join" &&
          upstreamIds.has(op.leftInputId)
        ) {
          leaked = true;
          break;
        }
      }
      if (!leaked) {
        return { topKOp, localRelationId: localRelId };
      }
    }
    return undefined;
  }

  /** Builds a cached hash key over Tier-2-only `externalRelations` entries. */
  #buildTier2ExternalRelationsKey(
    options: ViewPullOptions,
    tier1ConsumedRelations: ReadonlySet<RelationId>,
  ): string {
    const ext = options.externalRelations;
    if (ext === undefined) return "";
    const tier2Entries = Object.entries(ext).filter(
      ([relStr]) => !tier1ConsumedRelations.has(Number(relStr)),
    );
    if (tier2Entries.length === 0) return "";
    tier2Entries.sort((a, b) => Number(a[0]) - Number(b[0]));

    let perRelCache = this.#externalRelHashCache.get(ext);
    if (perRelCache === undefined) {
      perRelCache = new Map<number, string>();
      this.#externalRelHashCache.set(ext, perRelCache);
    }
    const parts: string[] = [];
    for (const [relStr, tuples] of tier2Entries) {
      const relId = Number(relStr);
      let part = perRelCache.get(relId);
      if (part === undefined) {
        part = hashExternalRelationTuples(relStr, tuples);
        perRelCache.set(relId, part);
      }
      parts.push(part);
    }
    return parts.join("|");
  }

  /** Evaluates a row-invariant equality-index `keyFn` without a leading tuple argument. */
  #evalIndexKeyFn(
    view: ViewRecord,
    keyFnName: string,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ):
    | { readonly ok: true; readonly value: ScalarValue }
    | { readonly ok: false } {
    const fn = view.fnByName.get(keyFnName);
    if (fn === undefined) return { ok: false };
    const provided = kernelContext?.kernelArgs;
    if (
      fn.paramTypes.length > 0 &&
      (provided === undefined || provided.length < fn.paramTypes.length)
    ) {
      return { ok: false };
    }
    const args: VmSidecarValue[] = [];
    for (let i = 0; i < fn.paramTypes.length; i++) {
      const raw = provided![i];
      args.push({
        confId: raw?.confId ?? PUBLIC_CONF_ID,
        integId: raw?.integId ?? EMPTY_INTEG_ID,
        value: raw !== undefined ? raw.value : null,
      });
    }

    const hasReadRelations = fn.declaredReadRelations.length > 0;
    const extRelations = kernelContext?.externalRelations;
    const customResolver = this.#tupleResolver;
    const tupleResolver = hasReadRelations
      ? (relId: RelationId, pk: string): StoredTuple | undefined => {
        if (extRelations !== undefined && Object.hasOwn(extRelations, relId)) {
          const idxMap = this.#getExternalRelationIndex(extRelations);
          return idxMap.get(relId)?.get(pk);
        }
        if (customResolver !== undefined) {
          return customResolver(relId, pk, kernelContext?.callerDid, counters);
        }
        const shared = this.#store.getTuple(relId, pk, { counters });
        if (shared !== undefined || kernelContext?.callerDid === undefined) {
          return shared;
        }
        return this.#store.getTuple(relId, pk, {
          userPartitionDid: kernelContext.callerDid,
          counters,
        });
      }
      : undefined;

    const lattice = this.#getSmallSpaceLattice() ??
      this.#buildLatticeConfig(
        undefined,
        counters,
        args,
        undefined,
        kernelContext?.clearedConfIds,
      );
    const vmInput: ExtendedVmExecutionInput = {
      func: fn,
      eventId: `ivm:idx:${keyFnName}`,
      commitSeq: this.#store.headSeq(),
      args,
      ...(tupleResolver !== undefined
        ? { tupleResolver, onDemandReads: true }
        : {}),
      lattice,
      ...(kernelContext?.callerDid !== undefined
        ? { callerDid: kernelContext.callerDid }
        : {}),
      ...(kernelContext?.clearedConfIds !== undefined
        ? { clearedConfIds: kernelContext.clearedConfIds }
        : {}),
    };
    const exec = this.#wasmEngine !== undefined
      ? this.#wasmEngine.executeFunction(vmInput)
      : executeSsaFunctionReference(vmInput);
    if (!exec.ok || exec.returnValue === undefined) {
      return { ok: false };
    }
    return { ok: true, value: exec.returnValue.value as ScalarValue };
  }

  /** Applies a committed shared delta to any active fallback `#slotIndexByRel` entry. */
  #applyDeltaToSlotIndex(delta: ZSetDelta, committedSeq: SeqNo): void {
    const relEntry = this.#slotIndexByRel.get(delta.relationId);
    if (relEntry === undefined) return;
    if (committedSeq < relEntry.builtAtSeq) return;
    const pk = delta.tuple.primaryKey;
    for (const [slotId, slotIdx] of relEntry.slots) {
      if (delta.weight === 1) {
        const nextKey = canonicalKeyString([
          delta.tuple.values[slotId] ?? null,
        ]);
        const prevKey = slotIdx.keyByPk.get(pk);
        if (prevKey !== undefined && prevKey !== nextKey) {
          const prevSet = slotIdx.byKey.get(prevKey);
          if (prevSet !== undefined) {
            prevSet.delete(pk);
            if (prevSet.size === 0) slotIdx.byKey.delete(prevKey);
          }
        }
        slotIdx.keyByPk.set(pk, nextKey);
        let set = slotIdx.byKey.get(nextKey);
        if (set === undefined) {
          set = new Set();
          slotIdx.byKey.set(nextKey, set);
        }
        set.add(pk);
      } else {
        const prevKey = slotIdx.keyByPk.get(pk) ??
          canonicalKeyString([delta.tuple.values[slotId] ?? null]);
        slotIdx.keyByPk.delete(pk);
        const prevSet = slotIdx.byKey.get(prevKey);
        if (prevSet !== undefined) {
          prevSet.delete(pk);
          if (prevSet.size === 0) slotIdx.byKey.delete(prevKey);
        }
      }
    }
    relEntry.builtAtSeq = committedSeq;
  }

  /** Ensures the fallback `#slotIndexByRel` entry for `(relId, slotId)` is built and caught up. */
  #ensureFallbackSlotIndex(
    relId: RelationId,
    slotId: SlotId,
  ): Map<string, Set<string>> {
    const currentSeq = this.#currentRelationSeq(relId);
    let relEntry = this.#slotIndexByRel.get(relId);
    if (relEntry !== undefined && relEntry.builtAtSeq < currentSeq) {
      const tailDeltas = this.#store.readAspectDeltasSince(
        relId,
        relEntry.builtAtSeq,
      );
      if (tailDeltas.length > 0) {
        for (const d of tailDeltas) {
          this.#applyDeltaToSlotIndex(d, currentSeq);
        }
      } else {
        // Direct store writes without aspect postings require a fresh slot rebuild.
        relEntry = undefined;
        this.#slotIndexByRel.delete(relId);
      }
    }
    if (relEntry === undefined) {
      relEntry = { builtAtSeq: currentSeq, slots: new Map() };
      this.#slotIndexByRel.set(relId, relEntry);
    }
    let slotIdx = relEntry.slots.get(slotId);
    if (slotIdx === undefined) {
      const byKey = new Map<string, Set<string>>();
      const keyByPk = new Map<string, string>();
      // One-time lazy index build is intentionally not charged to a single query's WorkCounters.
      const allRows = this.#store.scanRelation(relId);
      for (const row of allRows) {
        const k = canonicalKeyString([row.values[slotId] ?? null]);
        keyByPk.set(row.primaryKey, k);
        let set = byKey.get(k);
        if (set === undefined) {
          set = new Set();
          byKey.set(k, set);
        }
        set.add(row.primaryKey);
      }
      slotIdx = { byKey, keyByPk };
      relEntry.slots.set(slotId, slotIdx);
    }
    return slotIdx.byKey;
  }

  /** Probes matching shared-partition tuples for one `(relId, slot, keyVal)` equality disjunct. */
  #probeSharedRelationBySlotEquality(
    relId: RelationId,
    slot: SlotId,
    primaryKeyIsSlot0: boolean,
    keyVal: ScalarValue,
    counters?: WorkCounters,
  ): readonly StoredTuple[] {
    if (primaryKeyIsSlot0 && slot === 0 && typeof keyVal === "string") {
      const hit = this.#store.getTuple(relId, keyVal, { counters });
      return hit !== undefined ? [hit] : [];
    }
    const indexName = `slot_${slot}`;
    if (
      this.#store.hasSecondaryIndex?.(relId, indexName) === true &&
      this.#store.probeSecondaryIndex !== undefined
    ) {
      return this.#store.probeSecondaryIndex(
        relId,
        indexName,
        keyVal,
        counters,
      );
    }
    const byKey = this.#ensureFallbackSlotIndex(relId, slot);
    if (counters !== undefined) {
      counters.indexSeeks += 1;
    }
    const pks = byKey.get(canonicalKeyString([keyVal]));
    if (pks === undefined || pks.size === 0) {
      return [];
    }
    const out: StoredTuple[] = [];
    for (const pk of pks) {
      const t = this.#store.getTuple(relId, pk, { counters });
      if (t !== undefined) {
        out.push(t);
      }
    }
    return out;
  }

  /** Evaluates all `indexEqDisjuncts` across `filterOps` for an indexed `scan`. */
  #evalScanDisjunctValues(
    view: ViewRecord,
    filterOps: readonly Extract<GraphOperator, { readonly kind: "filter" }>[],
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ): readonly IndexedDisjunctValue[] | undefined {
    const out: IndexedDisjunctValue[] = [];
    for (const fOp of filterOps) {
      if (fOp.indexEqDisjuncts === undefined) return undefined;
      for (const disj of fOp.indexEqDisjuncts) {
        const res = this.#evalIndexKeyFn(
          view,
          disj.keyFn,
          counters,
          kernelContext,
        );
        if (!res.ok) {
          return undefined;
        }
        out.push({
          slot: disj.slot,
          primaryKeyIsSlot0: Boolean(disj.primaryKeyIsSlot0),
          value: res.value,
        });
      }
    }
    return out;
  }

  /** Checks whether `tuple` matches at least one evaluated equality disjunct. */
  #tupleMatchesIndexedDisjuncts(
    tuple: StoredTuple,
    disjuncts: readonly IndexedDisjunctValue[],
  ): boolean {
    for (const d of disjuncts) {
      const tupleVal = tuple.values[d.slot] ?? null;
      if (tupleVal === d.value) {
        return true;
      }
    }
    return false;
  }

  /**
   * Loads candidate tuples for `scanOp` via primary-key point seeks or secondary
   * equality indexes whenever all direct consumers of `scanOp` carry
   * `indexEqDisjuncts`.
   */
  #tryLoadIndexedScanTuples(
    view: ViewRecord,
    scanOp: Extract<GraphOperator, { readonly kind: "scan" }>,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
    includeUserPartitionDid?: string,
  ):
    | {
      readonly tuples: readonly StoredTuple[];
      readonly binding: IndexedScanBinding;
    }
    | undefined {
    const filterOps = view.scanIndexFilters.get(scanOp.operatorId);
    if (filterOps === undefined || filterOps.length === 0) {
      return undefined;
    }
    const disjunctValues = this.#evalScanDisjunctValues(
      view,
      filterOps,
      counters,
      kernelContext,
    );
    if (disjunctValues === undefined || disjunctValues.length === 0) {
      return undefined;
    }

    const byPk = new Map<string, StoredTuple>();
    const seenProbes = new Set<string>();
    for (const d of disjunctValues) {
      const probeKey = `${d.slot}|${d.primaryKeyIsSlot0 ? 1 : 0}|${
        canonicalKeyString([d.value])
      }`;
      if (seenProbes.has(probeKey)) continue;
      seenProbes.add(probeKey);
      const matches = this.#probeSharedRelationBySlotEquality(
        scanOp.relationId,
        d.slot,
        d.primaryKeyIsSlot0,
        d.value,
        counters,
      );
      for (const t of matches) {
        byPk.set(t.primaryKey, t);
      }
    }

    if (includeUserPartitionDid !== undefined) {
      const userRows = this.#store.scanUserPartition !== undefined
        ? this.#store.scanUserPartition(
          scanOp.relationId,
          includeUserPartitionDid,
          counters,
        )
        : this.#collectUserPartitionRowsForRelation(
          scanOp.relationId,
          includeUserPartitionDid,
        );
      for (const t of userRows) {
        if (this.#tupleMatchesIndexedDisjuncts(t, disjunctValues)) {
          byPk.set(t.primaryKey, t);
        }
      }
    }

    const keyReadRelations = new Set<RelationId>();
    for (const fOp of filterOps) {
      for (const disj of fOp.indexEqDisjuncts ?? []) {
        const fn = view.fnByName.get(disj.keyFn);
        if (fn !== undefined) {
          for (const relId of fn.declaredReadRelations) {
            keyReadRelations.add(relId);
          }
        }
      }
    }

    return {
      tuples: [...byPk.values()],
      binding: {
        scanOpId: scanOp.operatorId,
        relationId: scanOp.relationId,
        filterOps,
        keyReadRelations,
        disjunctValues,
      },
    };
  }

  /**
   * Re-evaluates `indexEqDisjuncts` key functions on `mat` after an indirect
   * lookup relation changes, reloading only `scan`s whose resolved key values
   * changed.
   */
  #refreshIndexedScansIfKeysChanged(
    view: ViewRecord,
    mat: MaterializedViewState,
    counters?: WorkCounters,
    kernelContext?: KernelEvalContext,
  ): void {
    if (mat.indexedScans === undefined || mat.indexedScans.size === 0) {
      return;
    }
    for (const binding of mat.indexedScans.values()) {
      const nextDisjuncts = this.#evalScanDisjunctValues(
        view,
        binding.filterOps,
        counters,
        kernelContext,
      );
      if (nextDisjuncts === undefined) continue;
      const unchanged =
        nextDisjuncts.length === binding.disjunctValues.length &&
        nextDisjuncts.every(
          (nd, idx) =>
            nd.slot === binding.disjunctValues[idx].slot &&
            nd.value === binding.disjunctValues[idx].value,
        );
      if (unchanged) {
        continue;
      }
      binding.disjunctValues = nextDisjuncts;
      const scanOp = view.opById.get(binding.scanOpId);
      const scanState = mat.operatorStates.get(binding.scanOpId);
      if (scanOp?.kind !== "scan" || scanState?.kind !== "scan") {
        continue;
      }
      const reloaded = this.#tryLoadIndexedScanTuples(
        view,
        scanOp,
        counters,
        kernelContext,
      );
      if (reloaded === undefined) continue;
      const nextByPk = new Map<string, StoredTuple>();
      for (const t of reloaded.tuples) {
        nextByPk.set(t.primaryKey, t);
      }
      const deltas: ZSetDelta[] = [];
      for (const [pk, prevTuple] of scanState.rows) {
        if (!nextByPk.has(pk)) {
          deltas.push({
            relationId: binding.relationId,
            tuple: prevTuple,
            weight: -1,
          });
        }
      }
      for (const [pk, nextTuple] of nextByPk) {
        if (!scanState.rows.has(pk)) {
          deltas.push({
            relationId: binding.relationId,
            tuple: nextTuple,
            weight: 1,
          });
        }
      }
      if (deltas.length > 0) {
        this.#applyRelationDeltasToMat(
          view,
          mat,
          binding.relationId,
          deltas,
          counters,
          kernelContext,
        );
      }
    }
  }

  /** Helper building a cache key for `Maintained` / `Parked` viewer cache entries. */
  #viewerResultCacheKey(
    viewerKey: string,
    options: ViewPullOptions,
    paramKey = "",
    tier2ExtKey = "",
  ): string {
    const acceptKey = options.acceptFilters !== undefined
      ? JSON.stringify(options.acceptFilters)
      : "";
    const userSeq = options.actorContext.viewerPrincipal !== undefined
      ? this.#store.userHeadSeq(options.actorContext.viewerPrincipal)
      : 0;
    return `${viewerKey}|${
      options.viewerTzBucket ?? "UTC"
    }|${options.actorContext.viewerEpoch}|${options.actorContext.grantEpoch}|u:${userSeq}|${
      options.lookupKey ?? ""
    }|${acceptKey}|${paramKey}|${tier2ExtKey}`;
  }
}

/** Helper checking `RelationSchema` exists in a store if needed externally. */
export type { RelationSchema };
