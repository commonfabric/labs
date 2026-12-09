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
  type VmLatticeConfig,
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
}

/** Custom error recognized as a per-tuple `FuelExhausted` fault by native kernels. */
export class KernelFuelExhaustedError extends Error {
  /** Constructs a fuel-exhaustion error with diagnostic `message`. */
  constructor(message = "kernel fuel exhausted") {
    super(message);
    this.name = "KernelFuelExhaustedError";
  }
}

interface StratAccumulator {
  rowCount: number;
  sumI64: bigint;
  sumDecimalMantissa: bigint;
  sumDecimalScale: number;
  readonly contribIntegCounts: Map<IntegRecordId, number>;
}

interface SpilledBucketAccumulator {
  readonly maskId: string;
  readonly viewerDecisions: Map<string, boolean>;
  minValidUntilSec: number;
  rowCount: number;
  sumI64: bigint;
  sumDecimalMantissa: bigint;
  sumDecimalScale: number;
  readonly confCounts: Map<ConfClassId, number>;
  readonly contribIntegCounts: Map<IntegRecordId, number>;
}

interface AggregateGroupState {
  readonly groupKey: string;
  readonly groupValues: readonly ScalarValue[];
  readonly strata: Map<ConfClassId, StratAccumulator>;
  readonly spilledBuckets: Map<string, SpilledBucketAccumulator>;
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

interface LeftAspectJoinState {
  readonly leftRows: Map<string, StoredTuple>;
}

interface TopKState {
  readonly rowsByPk: Map<string, StoredTuple>;
  sortedRows: StoredTuple[];
  dirty: boolean;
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
  | { readonly kind: "left_aspect_join"; readonly state: LeftAspectJoinState }
  | {
    readonly kind: "aggregate";
    readonly groups: Map<string, AggregateGroupState>;
    readonly activeDirectClasses: Set<ConfClassId>;
  }
  | { readonly kind: "top_k"; readonly state: TopKState }
  | { readonly kind: "distinct"; readonly keys: Map<string, DistinctKeyState> };

interface MaterializedViewState {
  readonly operatorStates: Map<string, OperatorState>;
  frontier: FreshnessFrontier;
  readonly viewerCache: Map<string, ViewPullResult>;
}

interface ViewRecord {
  readonly def: ViewDefinition;
  readonly opById: Map<string, GraphOperator>;
  readonly topoOrder: readonly GraphOperator[];
  readonly boundRelations: readonly RelationId[];
  readonly relationToOps: Map<RelationId, string[]>;
  readonly fnByName: Map<string, TypedSsaFunction>;
  demandState: DemandState;
  leaseRefCount: number;
  mat: MaterializedViewState | undefined;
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
        return outerThis.#views.get(viewId)?.mat !== undefined;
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

    this.#views.set(def.viewId, {
      def,
      opById,
      topoOrder,
      boundRelations: [...boundSet],
      relationToOps,
      fnByName,
      demandState: "Cold",
      leaseRefCount: 0,
      mat: undefined,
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
    if (view.demandState === "Maintained" && view.mat !== undefined) {
      return;
    }
    this.#removeFromParkedLru(viewId);
    if (view.mat === undefined) {
      view.mat = this.#buildInitialMat(view, counters);
    } else {
      this.#catchUpMat(view, "UTC", undefined, counters);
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
    if (view.leaseRefCount === 0 && view.mat !== undefined) {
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
      view.leaseRefCount = 0;
      view.mat = undefined;
      view.demandState = "Cold";
      view.magicSetsPromoted = false;
    }
    this.#parkedLru.length = 0;
    this.#magicActiveKeys.clear();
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
    const rootOp = view.opById.get(view.def.rootOperatorId);
    let allowedTopKPks: Set<string> | undefined;
    if (
      rootOp?.kind === "top_k" &&
      view.topoOrder.every(
        (op) =>
          op.kind === "scan" ||
          op.kind === "filter" ||
          op.kind === "map_project" ||
          op.operatorId === rootOp.operatorId,
      )
    ) {
      const topState = view.mat.operatorStates.get(rootOp.operatorId);
      if (topState?.kind === "top_k") {
        if (topState.state.dirty) {
          topState.state.sortedRows = [...topState.state.rowsByPk.values()]
            .sort((a, b) =>
              compareTopKTuples(a, b, rootOp.orderBySlot, rootOp.direction)
            );
          topState.state.dirty = false;
        }
        const cap = Math.max(4 * rootOp.limit, 256);
        if (topState.state.sortedRows.length > cap) {
          allowedTopKPks = new Set();
          for (let i = 0; i < cap; i++) {
            allowedTopKPks.add(topState.state.sortedRows[i].primaryKey);
          }
        }
      }
    }

    const scanTuples: StoredTuple[] = [];
    for (const op of view.topoOrder) {
      if (op.kind === "scan") {
        const st = view.mat.operatorStates.get(op.operatorId);
        if (st?.kind === "scan") {
          for (const tuple of st.rows.values()) {
            if (
              allowedTopKPks === undefined ||
              allowedTopKPks.has(tuple.primaryKey)
            ) {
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
        this.#catchUpMat(
          view,
          viewerTzBucket,
          remoteFrontiers,
          options.counters,
        );
      } else {
        view.mat = this.#buildInitialMat(view, options.counters);
      }
      view.demandState = view.leaseRefCount > 0 ? "Maintained" : "Parked";
      if (view.demandState === "Parked") {
        this.#touchParkedLru(viewId);
      }
      const res = this.#evaluateTier2(
        view,
        view.mat,
        "COLD",
        false,
        options,
        boundary,
      );
      view.mat.viewerCache.set(
        this.#viewerResultCacheKey(viewerKey, options),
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
      if (
        tableCount > 0 &&
        activeKeys.size > MAGIC_SETS_PROMOTE_RATIO * tableCount
      ) {
        view.magicSetsPromoted = true;
        this.acquireLease(viewId, options.counters);
        const res = this.#evaluateTier2(
          view,
          view.mat!,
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
    if (view.leaseRefCount > 0 && view.mat !== undefined) {
      const frontier = view.mat.frontier;
      const relationsUnchanged = this.#relationsMatchFrontier(
        view.boundRelations,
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
      const cacheKey = this.#viewerResultCacheKey(viewerKey, options);

      if (
        relationsUnchanged &&
        remoteUnchanged &&
        policyUnchanged &&
        tzUnchanged &&
        notExpired &&
        cacheableActor
      ) {
        const cached = view.mat.viewerCache.get(cacheKey);
        if (cached !== undefined) {
          return {
            ...cached,
            demandState: "Maintained",
            frontierHit: true,
          };
        }
      }

      this.#catchUpMat(view, viewerTzBucket, remoteFrontiers, options.counters);
      const res = this.#evaluateTier2(
        view,
        view.mat,
        "Maintained",
        false,
        options,
        boundary,
      );
      if (cacheableActor) {
        view.mat.viewerCache.set(cacheKey, res);
      }
      return res;
    }

    // Regimes 2 & 3: Parked (`leaseRefCount === 0`, bounded LRU grace cache).
    if (view.demandState === "Parked" && view.mat !== undefined) {
      this.#touchParkedLru(viewId);
      const frontier = view.mat.frontier;
      const relationsUnchanged = this.#relationsMatchFrontier(
        view.boundRelations,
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

      const cacheKey = this.#viewerResultCacheKey(viewerKey, options);
      if (
        relationsUnchanged &&
        remoteUnchanged &&
        policyUnchanged &&
        tzUnchanged &&
        notExpired &&
        options.includeUserPartitionDid === undefined
      ) {
        const cached = view.mat.viewerCache.get(cacheKey);
        if (cached !== undefined) {
          return {
            ...cached,
            demandState: "Parked",
            frontierHit: true,
          };
        }
      }

      if (!relationsUnchanged) {
        this.#catchUpMat(
          view,
          viewerTzBucket,
          remoteFrontiers,
          options.counters,
        );
      } else {
        view.mat.viewerCache.clear();
        view.mat.frontier = {
          boundRelationSeqs: frontier.boundRelationSeqs,
          remoteFrontiers: { ...remoteFrontiers },
          policyEpoch: this.#policyEpoch,
          viewerTzBucket,
          validUntilSec: this.#computeViewValidUntil(view, view.mat),
        };
      }

      const res = this.#evaluateTier2(
        view,
        view.mat,
        "Parked",
        false,
        options,
        boundary,
      );
      if (options.includeUserPartitionDid === undefined) {
        view.mat.viewerCache.set(cacheKey, res);
      }
      return res;
    }

    // Regime 4: Cold one-shot unmaterialized pull (0 WAL writes, 0 retained mat).
    const fastCold = this.#tryEvaluateColdStreaming(
      view,
      options,
      boundary,
    );
    if (fastCold !== undefined) {
      return fastCold;
    }
    const ephemeralMat = this.#buildInitialMat(view, options.counters);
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
   * `scan -> (filter | map_project)*` pulls (`0` intermediate `Map`s, `0` WAL
   * writes, `0` retained `mat` state).
   */
  #tryEvaluateColdStreaming(
    view: ViewRecord,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
  ): ViewPullResult | undefined {
    if (options.includeUserPartitionDid !== undefined) {
      return undefined;
    }
    if (view.topoOrder.length === 0 || view.topoOrder[0].kind !== "scan") {
      return undefined;
    }
    for (let i = 1; i < view.topoOrder.length; i++) {
      const k = view.topoOrder[i].kind;
      if (k !== "filter" && k !== "map_project") {
        return undefined;
      }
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
        quarantinedRows: [],
      };
    }

    const scanOp = view.topoOrder[0];
    const baseTuples = this.#store.scanRelation(scanOp.relationId, {
      counters: options.counters,
    });
    const quarantinedRows: QuarantinedRowRecord[] = [];
    const rows: ViewOutputRow[] = [];
    const confInterner = this.#cfcEngine.confInterner;
    let effectiveConfId = PUBLIC_CONF_ID;
    let effectiveIntegId: IntegRecordId | undefined;
    let skippedCount = 0;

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
      for (let step = 1; step < view.topoOrder.length; step++) {
        const op = view.topoOrder[step];
        if (op.kind === "filter") {
          const pred = this.#evalPredicate(view, op, current, options.counters);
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
          const proj = this.#evalProject(view, op, current, options.counters);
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

      if (outRowConf !== effectiveConfId) {
        effectiveConfId = confInterner.joinConf(
          effectiveConfId,
          outRowConf,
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

      rows.push({
        primaryKey: current.primaryKey,
        values: current.values,
        confId: outRowConf,
        integId: rowInteg,
        createdSeq: current.createdSeq,
        opIdx: current.opIdx,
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
    if (this.#store instanceof InMemoryTupleStore) {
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
      let list = deltasByRel.get(delta.relationId);
      if (list === undefined) {
        list = [];
        deltasByRel.set(delta.relationId, list);
      }
      list.push(delta);
    }

    const updatedViews = new Set<string>();
    for (const view of this.#views.values()) {
      // Commits perform zero work on Parked or Cold views.
      if (view.demandState !== "Maintained" || view.mat === undefined) {
        continue;
      }
      let viewTouched = false;
      const nextFrontierSeqs: Record<number, SeqNo> = {
        ...view.mat.frontier.boundRelationSeqs,
      };
      for (const [relId, relDeltas] of deltasByRel) {
        if (!view.relationToOps.has(relId)) {
          continue;
        }
        viewTouched = true;
        this.#applyRelationDeltasToMat(
          view,
          view.mat,
          relId,
          relDeltas,
          counters,
        );
        nextFrontierSeqs[relId] = committedSeq;
      }
      if (viewTouched) {
        view.mat.viewerCache.clear();
        view.mat.frontier = {
          ...view.mat.frontier,
          boundRelationSeqs: nextFrontierSeqs,
          validUntilSec: this.#computeViewValidUntil(view, view.mat),
        };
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

  /** Helper building initial `mat` state from `TupleStore` scans. */
  #buildInitialMat(
    view: ViewRecord,
    counters?: WorkCounters,
  ): MaterializedViewState {
    const frontierSeqs: Record<number, SeqNo> = {};
    for (const relId of view.boundRelations) {
      frontierSeqs[relId] = this.#currentRelationSeq(relId);
    }
    const mat = this.#createEmptyMat(view, frontierSeqs);
    for (const op of view.topoOrder) {
      if (op.kind === "scan") {
        const tuples = this.#store.scanRelation(op.relationId, { counters });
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
    const mat = this.#createEmptyMat(view, checkpointRelSeqs);
    for (const [relId, deltas] of deltasByRel) {
      this.#applyRelationDeltasToMat(view, mat, relId, deltas, counters);
    }
    return mat;
  }

  /** Helper catching up `mat` using `readAspectDeltasSince` for changed relations. */
  #catchUpMat(
    view: ViewRecord,
    viewerTzBucket: string,
    remoteFrontiers: Readonly<Record<string, SeqNo>> | undefined,
    counters?: WorkCounters,
  ): void {
    const mat = view.mat;
    if (mat === undefined) return;
    const nextSeqs: Record<number, SeqNo> = {
      ...mat.frontier.boundRelationSeqs,
    };
    let changed = false;

    for (const relId of view.boundRelations) {
      const parkedSeq = nextSeqs[relId] ?? 0;
      const currentSeq = this.#currentRelationSeq(relId);
      if (parkedSeq < currentSeq) {
        const deltas = this.#store.readAspectDeltasSince(
          relId,
          parkedSeq,
          counters,
        );
        if (deltas.length > 0) {
          this.#applyRelationDeltasToMat(view, mat, relId, deltas, counters);
        }
        nextSeqs[relId] = currentSeq;
        changed = true;
      }
    }

    if (changed) {
      mat.viewerCache.clear();
    }
    mat.frontier = {
      boundRelationSeqs: nextSeqs,
      remoteFrontiers: remoteFrontiers !== undefined
        ? { ...remoteFrontiers }
        : mat.frontier.remoteFrontiers,
      policyEpoch: this.#policyEpoch,
      viewerTzBucket,
      validUntilSec: this.#computeViewValidUntil(view, mat),
    };
  }

  /** Helper propagating `deltas` for `relId` through `view.topoOrder`. */
  #applyRelationDeltasToMat(
    view: ViewRecord,
    mat: MaterializedViewState,
    relId: RelationId,
    deltas: readonly ZSetDelta[],
    counters?: WorkCounters,
  ): void {
    if (deltas.length === 0) return;
    const outDeltasByOp = new Map<string, ZSetDelta[]>();

    for (const op of view.topoOrder) {
      if (op.kind === "scan" && op.relationId === relId) {
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "scan") {
          const out: ZSetDelta[] = [];
          for (const d of deltas) {
            if (d.weight === 1) {
              const prev = state.rows.get(d.tuple.primaryKey);
              if (prev !== undefined) {
                out.push({ relationId: relId, tuple: prev, weight: -1 });
              }
              state.rows.set(d.tuple.primaryKey, d.tuple);
              out.push(d);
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

      if (op.kind === "filter") {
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
          );
          outDeltasByOp.set(op.operatorId, out);
        }
      } else if (op.kind === "map_project") {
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
          );
          outDeltasByOp.set(op.operatorId, out);
        }
      } else if (op.kind === "inner_join") {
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
      } else if (op.kind === "left_aspect_join") {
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
          outDeltasByOp.set(op.operatorId, leftDeltas);
        }
      } else if (op.kind === "aggregate") {
        const inDeltas = outDeltasByOp.get(op.inputId);
        if (inDeltas === undefined || inDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "aggregate") {
          this.#applyAggregateDeltas(op, state, inDeltas, counters);
        }
      } else if (op.kind === "top_k") {
        const inDeltas = outDeltasByOp.get(op.inputId);
        if (inDeltas === undefined || inDeltas.length === 0) continue;
        const state = mat.operatorStates.get(op.operatorId)!;
        if (state.kind === "top_k") {
          for (const d of inDeltas) {
            if (d.weight === 1) {
              state.state.rowsByPk.set(d.tuple.primaryKey, d.tuple);
            } else {
              state.state.rowsByPk.delete(d.tuple.primaryKey);
            }
          }
          state.state.dirty = true;
        }
      } else if (op.kind === "distinct") {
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

      const evalRes = this.#evalPredicate(view, op, d.tuple, counters);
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

      const evalRes = this.#evalProject(view, op, d.tuple, counters);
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

  /** Helper evaluating `inner_join` deltas incrementally with key-indexed probe. */
  #applyInnerJoinDeltas(
    op: Extract<GraphOperator, { readonly kind: "inner_join" }>,
    state: InnerJoinState,
    leftDeltas: readonly ZSetDelta[],
    rightDeltas: readonly ZSetDelta[],
    counters?: WorkCounters,
  ): ZSetDelta[] {
    const out: ZSetDelta[] = [];

    const indexSide = (
      side: JoinSideState,
      keySlot: SlotId,
      tuple: StoredTuple,
      weight: 1 | -1,
    ): string => {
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
    };

    const combineJoin = (
      leftTuple: StoredTuple,
      rightTuple: StoredTuple,
    ): StoredTuple => {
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
      return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
    };

    for (const d of leftDeltas) {
      const joinKey = indexSide(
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
          const joined = combineJoin(d.tuple, rightTuple);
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
      const joinKey = indexSide(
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
          const joined = combineJoin(leftTuple, d.tuple);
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

  /** Helper folding deltas into stratified `(groupKey, ConfClassId)` or spilled buckets. */
  #applyAggregateDeltas(
    op: Extract<GraphOperator, { readonly kind: "aggregate" }>,
    state: Extract<OperatorState, { readonly kind: "aggregate" }>,
    inDeltas: readonly ZSetDelta[],
    counters?: WorkCounters,
  ): void {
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
        };
        state.groups.set(groupKey, group);
      }

      const confId = this.#rowEffectiveConf(d.tuple, counters);
      const integId = d.tuple.header.derivedIntegId;
      let numericDelta:
        | { readonly kind: "i64"; readonly value: bigint }
        | {
          readonly kind: "decimal128";
          readonly mantissa: bigint;
          readonly scale: number;
        }
        | undefined;
      if (op.aggKind !== "count") {
        const slotVal = op.valueSlot !== undefined
          ? d.tuple.values[op.valueSlot] ?? null
          : null;
        numericDelta = parseExactNumericValue(slotVal, op.aggKind);
      }

      const existingStratum = group.strata.get(confId);
      const useDirect = existingStratum !== undefined ||
        state.activeDirectClasses.has(confId) ||
        state.activeDirectClasses.size < MAX_DIRECT_STRATA;

      if (useDirect) {
        state.activeDirectClasses.add(confId);
        let stratum = existingStratum;
        if (stratum === undefined) {
          if (d.weight === -1) continue;
          stratum = {
            rowCount: 0,
            sumI64: 0n,
            sumDecimalMantissa: 0n,
            sumDecimalScale: 0,
            contribIntegCounts: new Map(),
          };
          group.strata.set(confId, stratum);
        }
        stratum.rowCount += d.weight;
        adjustRefCount(stratum.contribIntegCounts, integId, d.weight);
        if (numericDelta !== undefined) {
          if (numericDelta.kind === "i64") {
            stratum.sumI64 += d.weight === 1
              ? numericDelta.value
              : -numericDelta.value;
          } else {
            const nextDec = accumulateDecimal(
              stratum.sumDecimalMantissa,
              stratum.sumDecimalScale,
              numericDelta.mantissa,
              numericDelta.scale,
              d.weight,
            );
            stratum.sumDecimalMantissa = nextDec.mantissa;
            stratum.sumDecimalScale = nextDec.scale;
          }
        }
        if (stratum.rowCount <= 0) {
          group.strata.delete(confId);
        }
      } else {
        // Spill into EffectiveMask(u, Op) bucket so > 64 classes stay O(1).
        const { maskId, viewerDecisions, validUntilSec } = this
          .#computeEffectiveMask(confId, integId, counters);
        let bucket = group.spilledBuckets.get(maskId);
        if (bucket === undefined) {
          if (d.weight === -1) continue;
          bucket = {
            maskId,
            viewerDecisions,
            minValidUntilSec: validUntilSec,
            rowCount: 0,
            sumI64: 0n,
            sumDecimalMantissa: 0n,
            sumDecimalScale: 0,
            confCounts: new Map(),
            contribIntegCounts: new Map(),
          };
          group.spilledBuckets.set(maskId, bucket);
        } else if (validUntilSec < bucket.minValidUntilSec) {
          bucket.minValidUntilSec = validUntilSec;
        }
        bucket.rowCount += d.weight;
        adjustRefCount(bucket.confCounts, confId, d.weight);
        adjustRefCount(bucket.contribIntegCounts, integId, d.weight);
        if (numericDelta !== undefined) {
          if (numericDelta.kind === "i64") {
            bucket.sumI64 += d.weight === 1
              ? numericDelta.value
              : -numericDelta.value;
          } else {
            const nextDec = accumulateDecimal(
              bucket.sumDecimalMantissa,
              bucket.sumDecimalScale,
              numericDelta.mantissa,
              numericDelta.scale,
              d.weight,
            );
            bucket.sumDecimalMantissa = nextDec.mantissa;
            bucket.sumDecimalScale = nextDec.scale;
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

  /** Helper executing Tier-2 clearance-sound evaluation over `mat`. */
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

    if (rootOp.kind === "aggregate" && state.kind === "aggregate") {
      return this.#evalAggregateTier2(
        view,
        rootOp,
        state,
        demandState,
        frontierHit,
        options,
        boundary,
        quarantinedRows,
      );
    }

    if (rootOp.kind === "top_k" && state.kind === "top_k") {
      return this.#evalTopKTier2(
        view,
        rootOp,
        state,
        demandState,
        frontierHit,
        options,
        boundary,
        quarantinedRows,
      );
    }

    if (rootOp.kind === "distinct" && state.kind === "distinct") {
      return this.#evalDistinctTier2(
        view,
        rootOp,
        state,
        demandState,
        frontierHit,
        options,
        boundary,
        quarantinedRows,
      );
    }

    if (
      rootOp.kind === "left_aspect_join" && state.kind === "left_aspect_join"
    ) {
      return this.#evalLeftAspectJoinTier2(
        view,
        rootOp,
        state.state,
        demandState,
        frontierHit,
        options,
        boundary,
        quarantinedRows,
      );
    }

    // Standard row-emitting operators: scan, filter, map_project, inner_join.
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
      const skipPolicy = this.#resolveSkipPolicy(view);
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

  /** Helper evaluating Tier-2 aggregate strata + spilled `EffectiveMask` buckets. */
  #evalAggregateTier2(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "aggregate" }>,
    state: Extract<OperatorState, { readonly kind: "aggregate" }>,
    demandState: DemandState,
    frontierHit: boolean,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
    quarantinedRows: readonly QuarantinedRowRecord[],
  ): ViewPullResult {
    const rowMode = options.rowModeOverride ?? op.rowMode;
    if (rowMode === "cleared" && this.#resolveSkipPolicy(view) !== "audited") {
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

    const confInterner = this.#cfcEngine.confInterner;
    const viewerKey = this.#viewerProfileKey(
      options.actorContext,
      boundary,
      options.rowModeOverride,
    );
    const rows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;
    let skippedCount = 0;

    const sortedGroupKeys = [...state.groups.keys()].sort(utf8Compare);
    for (const gKey of sortedGroupKeys) {
      const group = state.groups.get(gKey)!;
      let groupCount = 0;
      let groupSumI64 = 0n;
      let groupDecMantissa = 0n;
      let groupDecScale = 0;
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
        groupCount += stratum.rowCount;
        groupSumI64 += stratum.sumI64;
        if (op.aggKind === "sum_decimal128") {
          const acc = accumulateDecimal(
            groupDecMantissa,
            groupDecScale,
            stratum.sumDecimalMantissa,
            stratum.sumDecimalScale,
            1,
          );
          groupDecMantissa = acc.mantissa;
          groupDecScale = acc.scale;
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
          // Fallback check for an unregistered viewer or expired mask bucket.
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
        groupCount += bucket.rowCount;
        groupSumI64 += bucket.sumI64;
        if (op.aggKind === "sum_decimal128") {
          const acc = accumulateDecimal(
            groupDecMantissa,
            groupDecScale,
            bucket.sumDecimalMantissa,
            bucket.sumDecimalScale,
            1,
          );
          groupDecMantissa = acc.mantissa;
          groupDecScale = acc.scale;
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

      const groupInteg = meetActiveIntegs(this.#cfcEngine, contribIntegMaps);
      let aggValue: ScalarValue;
      if (op.aggKind === "count") {
        aggValue = BigInt(groupCount);
      } else if (op.aggKind === "sum_i64") {
        aggValue = groupSumI64;
      } else {
        aggValue = {
          kind: "decimal128",
          mantissa: groupDecMantissa,
          scale: groupDecScale,
        };
      }

      overallConf = confInterner.joinConf(
        overallConf,
        groupConf,
        options.counters,
      );
      overallInteg = overallInteg === undefined
        ? groupInteg
        : this.#cfcEngine.integTable.meetBranchPc(overallInteg, groupInteg);

      rows.push({
        primaryKey: gKey,
        values: [...group.groupValues, aggValue],
        confId: groupConf,
        integId: groupInteg,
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
      demandState,
      frontierHit,
      rows,
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
      quarantinedRows,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
    };
  }

  /**
   * Helper evaluating clearance-sound `top_k`: walks Tier-1 sorted index plus
   * sparse personal `.uhot` merge until `K` viewer-cleared rows are collected.
   */
  #evalTopKTier2(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "top_k" }>,
    state: Extract<OperatorState, { readonly kind: "top_k" }>,
    demandState: DemandState,
    frontierHit: boolean,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
    quarantinedRows: readonly QuarantinedRowRecord[],
  ): ViewPullResult {
    const rowMode = options.rowModeOverride ?? "fail";
    if (rowMode === "cleared" && this.#resolveSkipPolicy(view) !== "audited") {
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

    if (state.state.dirty) {
      state.state.sortedRows = [...state.state.rowsByPk.values()].sort((a, b) =>
        compareTopKTuples(a, b, op.orderBySlot, op.direction)
      );
      state.state.dirty = false;
    }

    const personalRows = options.includeUserPartitionDid !== undefined
      ? this.#collectUserPartitionRowsForOperator(
        view,
        op.inputId,
        options.includeUserPartitionDid,
      ).sort((a, b) => compareTopKTuples(a, b, op.orderBySlot, op.direction))
      : [];

    const sharedRows = state.state.sortedRows;
    const rows: ViewOutputRow[] = [];
    const seenPks = new Set<string>();
    const confInterner = this.#cfcEngine.confInterner;
    let effectiveConfId = PUBLIC_CONF_ID;
    let effectiveIntegId: IntegRecordId | undefined;
    let skippedCount = 0;

    let si = 0;
    let pi = 0;
    while (
      rows.length < op.limit &&
      (si < sharedRows.length || pi < personalRows.length)
    ) {
      let nextTuple: StoredTuple;
      if (pi >= personalRows.length) {
        nextTuple = sharedRows[si++];
      } else if (si >= sharedRows.length) {
        nextTuple = personalRows[pi++];
      } else {
        const cmp = compareTopKTuples(
          personalRows[pi],
          sharedRows[si],
          op.orderBySlot,
          op.direction,
        );
        nextTuple = cmp <= 0 ? personalRows[pi++] : sharedRows[si++];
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
        ? nextTuple.header.derivedIntegId
        : this.#cfcEngine.integTable.meetBranchPc(
          effectiveIntegId,
          nextTuple.header.derivedIntegId,
        );

      rows.push({
        primaryKey: nextTuple.primaryKey,
        values: nextTuple.values,
        confId: check.effectiveConfId,
        integId: nextTuple.header.derivedIntegId,
        createdSeq: nextTuple.createdSeq,
        opIdx: nextTuple.opIdx,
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

  /** Helper evaluating clearance-sound `distinct` across viewer-cleared strata. */
  #evalDistinctTier2(
    view: ViewRecord,
    _op: Extract<GraphOperator, { readonly kind: "distinct" }>,
    state: Extract<OperatorState, { readonly kind: "distinct" }>,
    demandState: DemandState,
    frontierHit: boolean,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
    quarantinedRows: readonly QuarantinedRowRecord[],
  ): ViewPullResult {
    const rowMode = options.rowModeOverride ?? "fail";
    if (rowMode === "cleared" && this.#resolveSkipPolicy(view) !== "audited") {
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

    const confInterner = this.#cfcEngine.confInterner;
    const rows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;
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

      overallConf = confInterner.joinConf(
        overallConf,
        keyConf,
        options.counters,
      );
      overallInteg = overallInteg === undefined
        ? keyInteg
        : this.#cfcEngine.integTable.meetBranchPc(overallInteg, keyInteg!);

      rows.push({
        primaryKey: dKey,
        values: entry.keyValues,
        confId: keyConf,
        integId: keyInteg ?? EMPTY_INTEG_ID,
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
      demandState,
      frontierHit,
      rows,
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
      quarantinedRows,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
    };
  }

  /**
   * Helper evaluating clearance-sound `left_aspect_join` so right-hand
   * `User(Alice)` matches never hide `(left, null)` from Bob.
   */
  #evalLeftAspectJoinTier2(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "left_aspect_join" }>,
    state: LeftAspectJoinState,
    demandState: DemandState,
    frontierHit: boolean,
    options: ViewPullOptions,
    boundary: BoundaryProfile,
    quarantinedRows: readonly QuarantinedRowRecord[],
  ): ViewPullResult {
    const rowMode = options.rowModeOverride ?? op.rowMode;
    const stmtSkipPolicy = view.def.skipPolicies?.[op.statementRelationId] ??
      this.#resolveRelationSkipPolicy(op.statementRelationId);
    if (rowMode === "cleared" && stmtSkipPolicy !== "audited") {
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

    const acceptConfig: AcceptScopeConfig =
      options.acceptFilters?.[op.operatorId] ??
        view.def.acceptFilters?.[op.operatorId] ?? {
        scope: op.acceptScope,
        viewerPrincipal: options.actorContext.viewerPrincipal,
      };

    const confInterner = this.#cfcEngine.confInterner;
    const rows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;
    let skippedCount = 0;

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
        )
        : [];

      const clearedMatches: Provenanced<ScalarValue>[] = [];
      let rowConf = leftCheck.effectiveConfId;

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

      overallConf = confInterner.joinConf(
        overallConf,
        rowConf,
        options.counters,
      );
      overallInteg = overallInteg === undefined
        ? leftTuple.header.derivedIntegId
        : this.#cfcEngine.integTable.meetBranchPc(
          overallInteg,
          leftTuple.header.derivedIntegId,
        );

      rows.push({
        primaryKey: leftTuple.primaryKey,
        values: leftTuple.values,
        confId: rowConf,
        // Base record columns retain their original untouched integrity.
        integId: leftTuple.header.derivedIntegId,
        createdSeq: leftTuple.createdSeq,
        opIdx: leftTuple.opIdx,
        ...(op.cardinality === "one"
          ? { aspectMatch: clearedMatches[0] ?? null }
          : { aspectMatches: clearedMatches }),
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
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
      quarantinedRows,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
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
    const tuple = this.#store.getTuple(relationId, lookupKey, {
      counters: options.counters,
    }) ??
      (options.includeUserPartitionDid !== undefined
        ? this.#store.getTuple(relationId, lookupKey, {
          userPartitionDid: options.includeUserPartitionDid,
          counters: options.counters,
        })
        : undefined);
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

    // Run through any filter/map_project operators above scan(relationId).
    let currentTuples: StoredTuple[] = [tuple];
    const quarantinedRows: QuarantinedRowRecord[] = [];
    for (const op of view.topoOrder) {
      if (op.kind === "filter") {
        const next: StoredTuple[] = [];
        for (const t of currentTuples) {
          const res = this.#evalPredicate(view, op, t, options.counters);
          if (!res.ok) {
            quarantinedRows.push({
              operatorId: op.operatorId,
              primaryKey: t.primaryKey,
              confId: t.header.derivedConfId,
              faultCode: res.faultCode,
              message: res.message,
            });
          } else if (res.passed) {
            next.push(t);
          }
        }
        currentTuples = next;
      } else if (op.kind === "map_project") {
        const next: StoredTuple[] = [];
        for (const t of currentTuples) {
          const res = this.#evalProject(view, op, t, options.counters);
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
      return this.#evalLeftAspectJoinTier2(
        view,
        rootOp,
        singleKeyState,
        "Cold",
        false,
        options,
        boundary,
        quarantinedRows,
      );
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

  /** Helper evaluating a `filter` operator's SSA kernel or native predicate. */
  #evalPredicate(
    view: ViewRecord,
    op: Extract<GraphOperator, { readonly kind: "filter" }>,
    tuple: StoredTuple,
    counters?: WorkCounters,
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
      const vmInput = {
        func: fn,
        eventId: `ivm:${op.operatorId}:${tuple.primaryKey}`,
        commitSeq: tuple.updatedSeq,
        args: [{
          confId: tuple.header.derivedConfId,
          integId: tuple.header.derivedIntegId,
          value: tuple,
        }],
        lattice: this.#buildLatticeConfig(tuple, counters),
      };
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
  ):
    | { readonly ok: true; readonly tuple: StoredTuple }
    | {
      readonly ok: false;
      readonly faultCode: string;
      readonly message: string;
    } {
    const fn = view.fnByName.get(op.projectFn);
    if (fn !== undefined) {
      const vmInput = {
        func: fn,
        eventId: `ivm:${op.operatorId}:${tuple.primaryKey}`,
        commitSeq: tuple.updatedSeq,
        args: [{
          confId: tuple.header.derivedConfId,
          integId: tuple.header.derivedIntegId,
          value: tuple,
        }],
        lattice: this.#buildLatticeConfig(tuple, counters),
      };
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
        const needsRebuild = projected.encodedBytes.length === 0 ||
          projected.createdSeq !== tuple.createdSeq ||
          projected.opIdx !== tuple.opIdx ||
          projected.updatedSeq !== tuple.updatedSeq;
        if (!needsRebuild) {
          return { ok: true, tuple: projected };
        }
        const rebuiltLogical: Omit<StoredTuple, "encodedBytes"> = {
          relationId: projected.relationId,
          descriptorId: projected.descriptorId,
          primaryKey: projected.primaryKey,
          createdSeq: tuple.createdSeq,
          opIdx: tuple.opIdx,
          updatedSeq: tuple.updatedSeq,
          header: projected.header,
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

  /** Helper assembling `VmLatticeConfig` over tuple labels for SSA execution. */
  #buildLatticeConfig(
    tuple: StoredTuple,
    counters?: WorkCounters,
  ): VmLatticeConfig {
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const confSet = new Set<ConfClassId>([
      PUBLIC_CONF_ID,
      tuple.header.derivedConfId,
      tuple.header.shapeConfId,
      tuple.header.linkCarriedConfId,
    ]);
    const integSet = new Set<IntegRecordId>([
      EMPTY_INTEG_ID,
      tuple.header.derivedIntegId,
    ]);
    for (const s of tuple.slots) {
      confSet.add(s.confId);
      integSet.add(s.integId);
    }
    for (const v of tuple.values) {
      if (isCapabilityRef(v)) {
        confSet.add(v.linkConfId);
        integSet.add(v.linkIntegId);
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
    for (const a of confs) {
      for (const b of confs) {
        confJoins.push([a, b, confInterner.joinConf(a, b, counters)]);
      }
    }
    const integMeets: [IntegRecordId, IntegRecordId, IntegRecordId][] = [];
    for (const a of integs) {
      for (const b of integs) {
        integMeets.push([a, b, integTable.meetBranchPc(a, b)]);
      }
    }
    return { confJoins, integMeets };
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

  /** Helper loading right-hand statement matches across shared and user partitions. */
  #loadStatementMatches(
    statementRelationId: RelationId,
    targetHandleId: string,
    includeUserPartitionDid: string | undefined,
    counters?: WorkCounters,
    explicitTargetSlot?: SlotId,
    targetKind?: RelationSchema["columns"][number]["kind"],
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
      // Only tuples residing strictly in userPartitionDid (not shared).
      const all = this.#store.scanRelation(op.relationId, {
        includeUserPartitionDid: userPartitionDid,
      });
      const sharedSet = new Set(
        this.#store.scanRelation(op.relationId).map((t) => t.primaryKey),
      );
      return all.filter((t) => !sharedSet.has(t.primaryKey));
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
          out.push(t);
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
    for (const op of view.topoOrder) {
      const state = mat.operatorStates.get(op.operatorId);
      if (state === undefined) continue;
      if (
        state.kind === "scan" ||
        state.kind === "filter" ||
        state.kind === "map_project"
      ) {
        for (const tuple of state.rows.values()) {
          minExpiry = Math.min(
            minExpiry,
            this.#tupleMinExpiry(
              tuple,
              interner.coarseExpiryBucketSec(
                this.#rowEffectiveConf(tuple),
              ),
            ),
          );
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

  /** Helper resolving the effective `SkipPolicy` for `view`. */
  #resolveSkipPolicy(view: ViewRecord): SkipPolicy {
    for (const relId of view.boundRelations) {
      const override = view.def.skipPolicies?.[relId];
      if (override !== undefined) {
        if (override === "forbidden") return "forbidden";
        continue;
      }
      if (this.#resolveRelationSkipPolicy(relId) === "forbidden") {
        return "forbidden";
      }
    }
    return view.boundRelations.length > 0 ? "audited" : "forbidden";
  }

  /** Helper resolving `SkipPolicy` for one relation from `InMemoryTupleStore`. */
  #resolveRelationSkipPolicy(relationId: RelationId): SkipPolicy {
    if (this.#store instanceof InMemoryTupleStore) {
      return this.#store.schemaOf(relationId)?.skipPolicy ?? "forbidden";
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

  /** Helper building a cache key for `Parked` viewer cache entries. */
  #viewerResultCacheKey(
    viewerKey: string,
    options: ViewPullOptions,
  ): string {
    return `${viewerKey}|${
      options.viewerTzBucket ?? "UTC"
    }|${options.actorContext.viewerEpoch}|${options.actorContext.grantEpoch}`;
  }
}

/** Helper checking `RelationSchema` exists in a store if needed externally. */
export type { RelationSchema };
