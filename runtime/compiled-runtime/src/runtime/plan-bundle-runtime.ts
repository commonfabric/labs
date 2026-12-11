/**
 * Pattern-agnostic runtime engine (`PlanBundleRuntime`) executing ahead-of-time
 * compiled `PlanBundle` artifacts with zero privileged host pattern code:
 * load-time WASM verification, `<TrustedSurface>` attestation and `< 50 µs`
 * point-witness verification, declarative CFC confidentiality/integrity gates,
 * Safe-Rust `.wasm` `SsaVm` handler execution with `O(1)` `tupleResolver` and
 * clearance-filtered `relationKeysResolver` lookups, cross-space `wish`
 * `foreignSource` projection, `DemandIvmEngine` `.wasm` view evaluation, and
 * atomic WAL commits.
 */

import type { CfcAtom } from "@commonfabric/api/cfc";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { utf8Compare } from "@commonfabric/text/utf8";

import {
  type ActorContext,
  type AttemptedWriteSpec,
  type BoundaryProfile,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import {
  type AcceptScopeConfig,
  DemandIvmEngine,
  type QuarantinedRowRecord,
  type SkipAuditRecord,
  StatementUniverseManager,
  type ViewDefinition,
  type ViewOutputRow,
  type ViewPullOptions,
} from "../ivm/mod.ts";
import { SqliteTupleStore } from "../store/mod.ts";
import {
  type CapabilityRef,
  type ColumnDescriptor,
  type CommitWaveInput,
  type ConfClassId,
  type ContentDigest,
  createWorkCounters,
  type DemandState,
  type GraphOperator,
  type HandlerManifest,
  type HandlerParamDescriptor,
  type IntegRecordId,
  type PlanBundle,
  type RelationId,
  type RelationSchema,
  type RowMode,
  type ScalarValue,
  type SeqNo,
  type SkipPolicy,
  type SlotId,
  type SsaValueType,
  type StoredTuple,
  type TupleSlotMeta,
  type TupleStore,
  type TypedSsaFunction,
  type UiSurfaceManifest,
  type ViewManifest,
  type WorkCounters,
  type ZSetDelta,
} from "../types.ts";
import {
  type DisclosedSlotSnapshot,
  type TrustedChromeVisualState,
  TrustedSurfaceHostChrome,
  TrustedSurfacePolicyError,
  TrustedSurfaceVerifier,
} from "../ui/mod.ts";
import {
  encodeBinaryTuple,
  isCapabilityRef,
  type VmLatticeConfig,
  type VmRelationKeyScanResult,
  type VmSidecarValue,
  WasmCoreEngine,
} from "../vm/mod.ts";
import {
  authoredByAtom,
  readPrincipalClaimFromInteg,
  representsPrincipalAtom,
} from "./entity-id.ts";

const SEED_WAVE_CHUNK_SIZE = 512;

/**
 * Optional `<TrustedSurface>` gesture overrides supporting negative security
 * tests against chrome, freshness, endorsement, and single-use nonce policies.
 */
export interface TrustedGestureOverride {
  /** Override `surfaceId` presented in the gesture attestation. */
  readonly surfaceId?: string;

  /** Override `actionId` presented by the caller. */
  readonly actionId?: string;

  /** Override `planHash` presented in the gesture attestation. */
  readonly planHash?: ContentDigest;

  /** Override `sourceState` (`"confirmed"` by default). */
  readonly sourceState?: "confirmed" | "optimistic";

  /** Override `guardScope` (`"space"` by default). */
  readonly guardScope?: "space" | "user" | "session";

  /** Override `containsIframe` (`false` by default). */
  readonly containsIframe?: boolean;

  /** Override visual chrome properties (`dwellMs`, `opacity`, etc.). */
  readonly visualState?: Partial<TrustedChromeVisualState>;

  /** Override single-use `gestureNonce` (e.g. for replay rejection tests). */
  readonly gestureNonce?: string;

  /** Override render sequence number (`store.headSeq()` by default). */
  readonly renderSeq?: SeqNo;

  /** Override gesture timestamp in epoch seconds. */
  readonly gestureTimeSec?: number;

  /** Override disclosed slot snapshots hashed into `disclosureDigest`. */
  readonly disclosedSlots?: readonly DisclosedSlotSnapshot[];

  /** When `true`, omits `<TrustedSurface>` attestation and fails closed. */
  readonly bypassTrustedSurface?: boolean;
}

/** Configuration options accepted by `PlanBundleRuntime.create()`. */
export interface PlanBundleRuntimeOptions {
  /** Ahead-of-time compiled `PlanBundle` artifact to verify and execute. */
  readonly bundle: PlanBundle;

  /**
   * Space DID hosting this runtime (`"did:key:space:" +
   * bundle.patternName.toLowerCase()` by default).
   */
  readonly spaceDid?: string;

  /** On-disk SQLite database path or `":memory:"` (`":memory:"` by default). */
  readonly dbPath?: string;

  /** Optional pre-instantiated safe-Rust WASM core engine. */
  readonly wasmEngine?: WasmCoreEngine;

  /** Optional pre-configured split CFC engine. */
  readonly cfcEngine?: SplitCfcEngine;

  /** Companion `PlanBundleRuntime` spaces keyed by symbolic space alias. */
  readonly companionSpaces?: Readonly<Record<string, PlanBundleRuntime>>;

  /**
   * Whether `bundle.legacyNodes.length > 0` fails closed at load (`true` by
   * default).
   */
  readonly strictWasmIsolation?: boolean;

  /**
   * Optional mapping from declarative `ConfClassId` (`>= 1`) to confidentiality
   * atom strings interned into `cfcEngine.confInterner` at load time,
   * supplementing or overriding `bundle.confClasses`.
   */
  readonly confidentialityAtomsById?: Readonly<
    Record<number, readonly string[]>
  >;

  /** Default wall-clock timestamp in milliseconds (`Date.now()` by default). */
  readonly nowMs?: number;
}

/** Input contract passed to `PlanBundleRuntime.dispatchHandler()`. */
export interface DispatchHandlerInput {
  /** Authenticated acting principal DID invoking the handler. */
  readonly callerDid: string;

  /** Named user arguments bound against `HandlerManifest.params`. */
  readonly args?: Readonly<Record<string, ScalarValue>>;

  /** Optional execution timestamp in milliseconds. */
  readonly nowMs?: number;

  /** Optional IANA timezone identifier for `tzOffsetMin` system bindings. */
  readonly timeZone?: string;

  /** Optional explicit UTC offset in minutes overriding `timeZone`. */
  readonly tzOffsetMin?: number;

  /** Optional deterministic event identifier for `seeded_rand_u64` / `mint_cap`. */
  readonly eventId?: string;

  /** Optional additional integrity claim atoms held by the caller. */
  readonly callerIntegAtoms?: readonly string[];

  /** Optional additional confidentiality clearance atoms held by the caller. */
  readonly callerClearanceAtoms?: readonly string[];

  /** Optional `<TrustedSurface>` gesture overrides for negative security tests. */
  readonly gestureOverride?: TrustedGestureOverride;

  /** Optional deterministic work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Outcome returned from `PlanBundleRuntime.dispatchHandler()`. */
export interface DispatchHandlerResult {
  /** Always `true` on completion (faults throw with zero WAL writes). */
  readonly ok: true;

  /** Scalar or `StoredTuple` return value emitted by `.wasm` `ret`. */
  readonly returnValue: ScalarValue | StoredTuple | undefined;

  /** Exact deterministic SSA instruction fuel consumed in `.wasm`. */
  readonly fuelUsed: number;

  /** `.wasm` execution duration in microseconds. */
  readonly wasmExecUs: number;

  /** Durable SQLite WAL commit duration in milliseconds. */
  readonly walCommitMs: number;

  /** Shared-partition head sequence number after commit. */
  readonly committedSeq: SeqNo;

  /** Deterministic work counters accumulated during the turn. */
  readonly counters: WorkCounters;
}

/** Input contract passed to `PlanBundleRuntime.queryView()`. */
export interface QueryViewInput {
  /** Acting viewer principal DID (`undefined` for anonymous reads). */
  readonly viewerDid?: string;

  /** Optional additional confidentiality clearance atoms held by the viewer. */
  readonly viewerClearanceAtoms?: readonly string[];

  /** Optional explicit `ActorContext` override. */
  readonly actorContext?: ActorContext;

  /** Optional explicit `BoundaryProfile` override. */
  readonly boundary?: BoundaryProfile;

  /** Reader evaluation mode for uncleared strata (`"fail"` or `"cleared"`). */
  readonly rowMode?: RowMode;

  /** Quantized viewer timezone bucket (`"UTC"` by default). */
  readonly viewerTzBucket?: string;

  /** Named parameter bindings aligned with `ViewManifest.params`. */
  readonly params?: Readonly<Record<string, ScalarValue>>;

  /** Optional IANA timezone identifier for `tzOffsetMin` system bindings. */
  readonly timeZone?: string;

  /** Optional explicit UTC offset in minutes overriding `timeZone`. */
  readonly tzOffsetMin?: number;

  /** Optional point-lookup key for keyed view queries. */
  readonly lookupKey?: string;

  /** Optional isolated `.uhot` user partition DID to merge into reads. */
  readonly includeUserPartitionDid?: string;

  /** Optional `AcceptScopeConfig` overrides keyed by `left_aspect_join` ID. */
  readonly acceptFilters?: Readonly<Record<string, AcceptScopeConfig>>;

  /** Optional evaluation timestamp in milliseconds. */
  readonly nowMs?: number;

  /**
   * When `true`, inspects backing base tuples on relations declaring
   * `ownerPrincipalSlot` and sets any slot whose per-slot `integId` lacks
   * `authored-by(rowOwnerDid)` to `null`.
   */
  readonly verifyOwnerSlotIntegrity?: boolean;

  /** Optional query identifier for CFC §8.17.2 skip audit records. */
  readonly queryId?: string;

  /** Optional deterministic work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Outcome returned from `PlanBundleRuntime.queryView()`. */
export interface QueryViewResult {
  /** Evaluation status (`"ok"` or `"refused"`). */
  readonly status: "ok" | "refused";

  /** Refusal diagnostic reason when `status === "refused"`. */
  readonly reason?: string;

  /** Raw Tier-2 viewer-cleared output rows. */
  readonly rows: readonly ViewOutputRow[];

  /** Named column objects projected from `ViewManifest.outputColumns`. */
  readonly records: readonly Readonly<Record<string, ScalarValue>>[];

  /** Server demand state that served the pull. */
  readonly demandState: DemandState;

  /** Whether a `"Maintained"` or `"Parked"` freshness frontier cache hit occurred. */
  readonly frontierHit: boolean;

  /** Rows quarantined due to per-tuple kernel faults (`FuelExhausted`, etc.). */
  readonly quarantinedRows: readonly QuarantinedRowRecord[];

  /** Optional CFC §8.17.2 skip audit record emitted when strata were withheld. */
  readonly skipAuditRecord?: SkipAuditRecord;

  /** Deterministic work counters accumulated during evaluation. */
  readonly counters: WorkCounters;
}

/** Single row specification accepted by `PlanBundleRuntime.seedTuples()`. */
export interface SeedTupleEntry {
  /** Target relation symbolic name or numeric `RelationId`. */
  readonly relation: string | RelationId;

  /** Canonical primary key string. */
  readonly primaryKey: string;

  /** Positional slot values or named column record. */
  readonly values:
    | readonly ScalarValue[]
    | Readonly<Record<string, ScalarValue>>;

  /** Acting writer/issuer principal DID (`spaceDid` by default). */
  readonly actorDid?: string;

  /** Optional additional integrity claim atoms stamped onto the writer record. */
  readonly actorIntegAtoms?: readonly string[];

  /** Optional per-slot writer DID overrides for mixed-authorship fixtures. */
  readonly slotAuthorDids?: Readonly<Record<number, string>>;

  /** Optional row confidentiality class override (`PUBLIC_CONF_ID` by default). */
  readonly confId?: ConfClassId;

  /** Optional per-slot confidentiality class overrides. */
  readonly slotConfIds?: Readonly<Record<number, ConfClassId>>;

  /** Optional existence/shape confidentiality class override. */
  readonly shapeConfId?: ConfClassId;

  /** Optional commit timestamp in milliseconds. */
  readonly nowMs?: number;
}

/** Result returned from `PlanBundleRuntime.seedTuples()`. */
export interface SeedTuplesResult {
  /** Number of entries committed across shared and user partitions. */
  readonly committedCount: number;

  /** Shared-partition head sequence number after seeding. */
  readonly committedSeq: SeqNo;

  /** Deterministic work counters accumulated during seeding. */
  readonly counters: WorkCounters;
}

/** Options accepted by `getProjectedTuple()` and `scanProjectedRelation()`. */
export interface ProjectedReadOptions {
  /** Acting viewer principal DID (`undefined` for anonymous reads). */
  readonly viewerDid?: string;

  /** Optional additional confidentiality clearance atoms held by the viewer. */
  readonly viewerClearanceAtoms?: readonly string[];

  /** Optional isolated user partition DID (must equal `viewerDid` when set). */
  readonly includeUserPartitionDid?: string;

  /** Optional exclusive primary-key lower bound for `scanProjectedRelation()`. */
  readonly afterPrimaryKey?: string;

  /** Optional maximum row count for `scanProjectedRelation()`. */
  readonly limit?: number;

  /**
   * When `true`, sets unverified slots on `ownerPrincipalSlot` relations to
   * `null`.
   */
  readonly verifyOwnerSlotIntegrity?: boolean;

  /** Optional evaluation timestamp in milliseconds. */
  readonly nowMs?: number;

  /** Optional deterministic work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Projected, clearance-checked relation row returned by direct inspection. */
export interface ProjectedRelationTuple {
  /** Owning relation identifier. */
  readonly relationId: RelationId;

  /** Canonical primary key string. */
  readonly primaryKey: string;

  /** Projected slot metadata aligned with `schema.columns`. */
  readonly slots: readonly TupleSlotMeta[];

  /** Projected scalar values aligned with `schema.columns`. */
  readonly values: readonly ScalarValue[];

  /** Named column record mapping `column.name -> value`. */
  readonly record: Readonly<Record<string, ScalarValue>>;

  /** Creation sequence number. */
  readonly createdSeq: SeqNo;

  /** Latest update sequence number. */
  readonly updatedSeq: SeqNo;
}

interface HydratedIntegClaim {
  readonly principalDid: string;
  readonly represents: boolean;
}

interface CachedVmLattice {
  readonly confCount: number;
  readonly integCount: number;
  readonly nowSec: number;
  readonly config: VmLatticeConfig;
}

/**
 * Computes the signed local-minus-UTC offset in minutes at `epochMs` for an
 * IANA `timeZone` identifier (`-480` for `"America/Los_Angeles"` in winter,
 * `540` for `"Asia/Tokyo"`, `0` for `"UTC"` or unrecognized identifiers).
 */
export function computeTimeZoneOffsetMinutes(
  epochMs: number,
  timeZone: string | undefined,
): number {
  if (
    timeZone === undefined ||
    timeZone.length === 0 ||
    timeZone === "UTC" ||
    timeZone === "Etc/UTC" ||
    timeZone === "Z"
  ) {
    return 0;
  }
  try {
    const truncatedMs = Math.floor(epochMs / 1000) * 1000;
    const parts = new Intl.DateTimeFormat("en-US", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    }).formatToParts(new Date(truncatedMs));
    let year = 1970;
    let month = 1;
    let day = 1;
    let hour = 0;
    let minute = 0;
    let second = 0;
    for (const part of parts) {
      switch (part.type) {
        case "year":
          year = Number(part.value);
          break;
        case "month":
          month = Number(part.value);
          break;
        case "day":
          day = Number(part.value);
          break;
        case "hour":
          hour = Number(part.value) % 24;
          break;
        case "minute":
          minute = Number(part.value);
          break;
        case "second":
          second = Number(part.value);
          break;
      }
    }
    const localAsUtcMs = Date.UTC(year, month - 1, day, hour, minute, second);
    return Math.round((localAsUtcMs - truncatedMs) / 60_000);
  } catch {
    return 0;
  }
}

/** Maps an SSA capability parameter type to its corresponding capability right. */
function capRightForSsaType(kind: SsaValueType): CapabilityRef["right"] {
  switch (kind) {
    case "cap_compare":
      return "compare";
    case "cap_write":
      return "write";
    case "cap_stream":
      return "stream";
    default:
      return "read";
  }
}

/** Extracts a principal DID string from a string or `CapabilityRef` value. */
function extractPrincipalDid(
  value: ScalarValue | undefined,
): string | undefined {
  if (typeof value === "string" && value.length > 0) {
    return value;
  }
  if (isCapabilityRef(value) && value.handleId.length > 0) {
    return value.handleId;
  }
  return undefined;
}

/** Coerces a caller-supplied scalar to match `expectedKind` when compatible. */
function coerceScalarForKind(
  candidate: ScalarValue,
  expectedKind: SsaValueType,
): ScalarValue {
  if (expectedKind === "i64") {
    if (typeof candidate === "number" && Number.isInteger(candidate)) {
      return BigInt(candidate);
    }
    if (typeof candidate === "string" && /^-?\d+$/.test(candidate.trim())) {
      return BigInt(candidate.trim());
    }
  } else if (expectedKind === "f64") {
    if (typeof candidate === "bigint") {
      return Number(candidate);
    }
    if (
      typeof candidate === "string" &&
      candidate.trim().length > 0 &&
      Number.isFinite(Number(candidate))
    ) {
      return Number(candidate);
    }
  } else if (expectedKind === "bool") {
    if (candidate === "true") return true;
    if (candidate === "false") return false;
  } else if (expectedKind === "utf8") {
    if (
      typeof candidate === "number" ||
      typeof candidate === "bigint" ||
      typeof candidate === "boolean"
    ) {
      return String(candidate);
    }
  }
  return candidate;
}

/** Compares two `ScalarValue`s structurally, handling `Uint8Array` and `bigint`. */
function scalarValuesEqual(
  a: ScalarValue | undefined,
  b: ScalarValue | undefined,
): boolean {
  if (Object.is(a, b)) {
    return true;
  }
  if (a === undefined || b === undefined || a === null || b === null) {
    return false;
  }
  if (a instanceof Uint8Array && b instanceof Uint8Array) {
    if (a.byteLength !== b.byteLength) return false;
    for (let i = 0; i < a.byteLength; i++) {
      if (a[i] !== b[i]) return false;
    }
    return true;
  }
  if (typeof a === "object" && typeof b === "object") {
    return deepEqual(a, b);
  }
  return false;
}

/** Type guard narrowing `SeedTupleEntry.values` to a positional scalar array. */
function isPositionalValues(
  values: readonly ScalarValue[] | Readonly<Record<string, ScalarValue>>,
): values is readonly ScalarValue[] {
  return Array.isArray(values);
}

/** Collects the upstream `GraphOperator` DAG reachable from `rootOperatorId`. */
function collectReachableOperators(
  allOperators: readonly GraphOperator[],
  rootOperatorId: string,
): readonly GraphOperator[] {
  const byId = new Map<string, GraphOperator>();
  for (const op of allOperators) {
    byId.set(op.operatorId, op);
  }
  const visited = new Set<string>();
  const collected: GraphOperator[] = [];

  const visit = (opId: string): void => {
    if (visited.has(opId)) return;
    const op = byId.get(opId);
    if (op === undefined) {
      throw new Error(`Unknown GraphIr operatorId ${opId} in PlanBundle`);
    }
    visited.add(opId);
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
    collected.push(op);
  };

  visit(rootOperatorId);
  return collected;
}

/**
 * Checks whether `operators` forms a linear `scan(baseRelationId) ->
 * (filter|map_project)* -> left_aspect_join?` pipeline amenable to Magic-Sets
 * single-key pushdown.
 */
function isLinearKeyLookupPipeline(
  operators: readonly GraphOperator[],
  baseRelationId: RelationId,
): boolean {
  if (operators.length === 0) return false;
  const first = operators[0];
  if (first.kind !== "scan" || first.relationId !== baseRelationId) {
    return false;
  }
  for (let i = 1; i < operators.length; i++) {
    const kind = operators[i].kind;
    if (kind === "filter" || kind === "map_project") {
      continue;
    }
    if (i === operators.length - 1 && kind === "left_aspect_join") {
      continue;
    }
    return false;
  }
  return true;
}

/**
 * Pattern-agnostic runtime engine driving verified `PlanBundle` handlers inside
 * the `#![forbid(unsafe_code)]` Rust `.wasm` `SsaVm` and evaluating `GraphIr`
 * views through `DemandIvmEngine`, `StatementUniverseManager`,
 * `SplitCfcEngine`, and `<TrustedSurface>`.
 */
export class PlanBundleRuntime {
  readonly #bundle: PlanBundle;
  readonly #spaceDid: string;
  readonly #store: SqliteTupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #wasmEngine: WasmCoreEngine;
  readonly #ivmEngine: DemandIvmEngine;
  readonly #universeManager: StatementUniverseManager;
  readonly #hostChrome: TrustedSurfaceHostChrome;
  readonly #surfaceVerifier: TrustedSurfaceVerifier;
  readonly #companionSpaces: Readonly<Record<string, PlanBundleRuntime>>;
  readonly #relationsById = new Map<RelationId, RelationSchema>();
  readonly #relationsByName = new Map<string, RelationSchema>();
  readonly #functionsByName = new Map<string, TypedSsaFunction>();
  readonly #handlersByName = new Map<string, HandlerManifest>();
  readonly #viewsByName = new Map<string, ViewManifest>();
  readonly #foreignRelIdsByView = new Map<string, readonly RelationId[]>();
  readonly #viewsUsingCallerClearance = new Set<string>();
  readonly #viewsReadingUserPartitions = new Set<string>();
  readonly #keyedViewIds = new Set<string>();
  readonly #trustedSurfacesById = new Map<string, UiSurfaceManifest>();
  readonly #confIdMap = new Map<ConfClassId, ConfClassId>([
    [PUBLIC_CONF_ID, PUBLIC_CONF_ID],
  ]);

  #nowMs: number;
  #nonceCounter = 0;
  #opCounter = 0;
  #persistedConfSize = 1;
  #persistedIntegCount = 1;
  #cachedLattice: CachedVmLattice | undefined;

  /**
   * Constructs an instance from pre-verified `PlanBundle` components. Prefer
   * `PlanBundleRuntime.create()` to load and verify a bundle asynchronously.
   */
  constructor(init: {
    readonly bundle: PlanBundle;
    readonly spaceDid: string;
    readonly store: SqliteTupleStore;
    readonly cfcEngine: SplitCfcEngine;
    readonly wasmEngine: WasmCoreEngine;
    readonly companionSpaces: Readonly<Record<string, PlanBundleRuntime>>;
    readonly confIdMap: ReadonlyMap<ConfClassId, ConfClassId>;
    readonly nowMs: number;
  }) {
    this.#bundle = init.bundle;
    this.#spaceDid = init.spaceDid;
    this.#store = init.store;
    this.#cfcEngine = init.cfcEngine;
    this.#wasmEngine = init.wasmEngine;
    this.#companionSpaces = init.companionSpaces;
    this.#nowMs = init.nowMs;
    this.#restorePersistedCfcCatalog();
    this.#nonceCounter = this.#store.currentEventNonce();

    for (const [declId, actualId] of init.confIdMap) {
      this.#confIdMap.set(declId, actualId);
    }

    for (const fn of init.bundle.functions) {
      this.#functionsByName.set(fn.name, fn);
    }

    const universeId = `universe:${init.spaceDid}`;
    this.#universeManager = new StatementUniverseManager(
      this.#store,
      this.#cfcEngine,
    );
    this.#universeManager.registerUniverse({
      universeId,
      spaceDid: init.spaceDid,
      relationIds: init.bundle.relations.map((r) => r.relationId),
    });

    const skipPolicies: Record<number, SkipPolicy> = {};
    const statementKeyLayouts: NonNullable<
      ViewDefinition["statementKeyLayouts"]
    > extends Readonly<Record<number, infer V>> ? Record<number, V>
      : never = {};

    for (const rawSchema of init.bundle.relations) {
      const schema = this.#remapSchemaConfIds(rawSchema);
      this.#relationsById.set(schema.relationId, schema);
      this.#relationsByName.set(schema.name, schema);
      skipPolicies[schema.relationId] = schema.skipPolicy;
      if (schema.tableKind === "statement") {
        this.#universeManager.registerAspect({
          relationId: schema.relationId,
          aspectName: schema.name,
          universeId,
          schema,
        });
        if (schema.statementKeyLayout !== undefined) {
          const targetCol =
            schema.columns[schema.statementKeyLayout.targetSlot];
          statementKeyLayouts[schema.relationId] = {
            ...schema.statementKeyLayout,
            ...(targetCol !== undefined ? { targetKind: targetCol.kind } : {}),
          };
        }
      } else {
        this.#universeManager.registerRelation(universeId, schema);
      }
    }

    this.#ivmEngine = new DemandIvmEngine(this.#store, this.#cfcEngine, {
      wasmEngine: this.#wasmEngine,
      tupleResolver: (relId, pk, callerDid, counters) =>
        this.#resolveTupleForActor(relId, pk, callerDid, counters),
    });

    for (const view of init.bundle.views ?? []) {
      const viewOps = collectReachableOperators(
        init.bundle.operators,
        view.rootOperatorId,
      );
      const kernelNames = new Set<string>();
      const foreignRelIdsSet = new Set<RelationId>();
      let readsUserPartitions = false;

      const viewOpById = new Map<string, GraphOperator>();
      for (const op of viewOps) {
        viewOpById.set(op.operatorId, op);
      }

      for (const op of viewOps) {
        if (op.kind === "filter") {
          kernelNames.add(op.predicateFn);
          if (op.indexEqDisjuncts !== undefined) {
            const inputOp = viewOpById.get(op.inputId);
            const scanRel = inputOp?.kind === "scan"
              ? this.#relationsById.get(inputOp.relationId)
              : undefined;
            for (const disj of op.indexEqDisjuncts) {
              kernelNames.add(disj.keyFn);
              if (
                scanRel !== undefined &&
                scanRel.foreignSource === undefined &&
                !disj.primaryKeyIsSlot0
              ) {
                this.#store.registerSecondaryIndex?.({
                  indexName: `slot_${disj.slot}`,
                  relationId: scanRel.relationId,
                  slotId: disj.slot,
                });
              }
            }
          }
        } else if (op.kind === "map_project") {
          kernelNames.add(op.projectFn);
        } else if (op.kind === "scan") {
          const rel = this.#relationsById.get(op.relationId);
          if (rel?.foreignSource !== undefined) {
            foreignRelIdsSet.add(op.relationId);
          }
          if (rel?.recipientPrincipalSlot !== undefined) {
            readsUserPartitions = true;
          }
        } else if (op.kind === "left_aspect_join") {
          if (
            this.#relationsById.get(op.statementRelationId)?.foreignSource !==
              undefined
          ) {
            foreignRelIdsSet.add(op.statementRelationId);
          }
        }
      }

      const viewFns: TypedSsaFunction[] = [];
      let usesCallerClearance = false;
      for (const fnName of kernelNames) {
        const fn = this.#functionsByName.get(fnName);
        if (fn === undefined) {
          throw new Error(
            `View ${view.name} references unknown TypedSsaFunction ${fnName}`,
          );
        }
        for (const relId of fn.declaredReadRelations) {
          const rel = this.#relationsById.get(relId);
          if (rel?.foreignSource !== undefined) {
            foreignRelIdsSet.add(relId);
          }
          if (
            rel !== undefined &&
            (rel.recipientPrincipalSlot !== undefined ||
              rel.ownerPrincipalSlot !== undefined ||
              rel.tableKind === "statement")
          ) {
            readsUserPartitions = true;
          }
        }
        if (
          fn.instructions.some((inst) => inst.op === "caller_has_clearance")
        ) {
          usesCallerClearance = true;
        }
        viewFns.push(this.#remapFunctionConfIds(fn));
      }

      if (foreignRelIdsSet.size > 0) {
        this.#foreignRelIdsByView.set(view.name, [...foreignRelIdsSet]);
      }
      if (usesCallerClearance) {
        this.#viewsUsingCallerClearance.add(view.name);
      }
      if (readsUserPartitions) {
        this.#viewsReadingUserPartitions.add(view.name);
      }

      this.#ivmEngine.registerView({
        viewId: view.name,
        planHash: init.bundle.planHash,
        rootOperatorId: view.rootOperatorId,
        operators: viewOps,
        functions: viewFns,
        skipPolicies,
        statementKeyLayouts,
      });

      if (
        view.keyLookupSlot === 0 &&
        isLinearKeyLookupPipeline(viewOps, view.baseRelationId)
      ) {
        const keyedViewId = `${view.name}__by_key`;
        this.#ivmEngine.registerView({
          viewId: keyedViewId,
          planHash: init.bundle.planHash,
          rootOperatorId: view.rootOperatorId,
          operators: viewOps,
          functions: viewFns,
          skipPolicies,
          statementKeyLayouts,
          keyLookupParam: {
            relationId: view.baseRelationId,
            key: "",
          },
        });
        this.#keyedViewIds.add(keyedViewId);
      }

      this.#viewsByName.set(view.name, view);
    }

    for (const handler of init.bundle.handlers ?? []) {
      const fn = this.#functionsByName.get(handler.ssaFunctionName);
      if (fn === undefined) {
        throw new Error(
          `Handler ${handler.name} references unknown TypedSsaFunction ${handler.ssaFunctionName}`,
        );
      }
      if (handler.params.length !== fn.paramTypes.length) {
        throw new Error(
          `Handler ${handler.name} declares ${handler.params.length} params, expected ${fn.paramTypes.length} for ${fn.name}`,
        );
      }
      this.#handlersByName.set(handler.name, handler);
    }

    this.#hostChrome = new TrustedSurfaceHostChrome();
    this.#surfaceVerifier = new TrustedSurfaceVerifier();
    for (const surface of init.bundle.surfaces) {
      if (surface.trusted) {
        this.#trustedSurfacesById.set(surface.surfaceId, surface);
      }
    }

    if (this.#store.headSeq() > 0) {
      this.#hydrateFromExistingStore();
    }
  }

  //
  // Instance members
  //

  /** Verified `PlanBundle` executed by this runtime instance. */
  get bundle(): PlanBundle {
    return this.#bundle;
  }

  /** Content-addressed BLAKE3 digest of `bundle`. */
  get planHash(): ContentDigest {
    return this.#bundle.planHash;
  }

  /** Space DID hosted by this runtime instance. */
  get spaceDid(): string {
    return this.#spaceDid;
  }

  /** Underlying durable SQLite `TupleStore` backing this space. */
  get tupleStore(): TupleStore {
    return this.#store;
  }

  /** Split CFC interning and two-stage boundary engine backing this space. */
  get cfcEngine(): SplitCfcEngine {
    return this.#cfcEngine;
  }

  /** Safe-Rust WASM core engine executing all handlers and view kernels. */
  get wasmEngine(): WasmCoreEngine {
    return this.#wasmEngine;
  }

  /** Clearance-sound Tier-1 / Tier-2 Demand IVM engine for `bundle.views`. */
  get ivmEngine(): DemandIvmEngine {
    return this.#ivmEngine;
  }

  /**
   * Verifies every `TypedSsaFunction` in `targetBundle` (defaulting to this
   * runtime's `bundle`) against the Rust `.wasm` `PlanVerifier` and ensures
   * zero `LegacyCompartmentNode`s are present.
   */
  verifyBundleFunctions(targetBundle: PlanBundle = this.#bundle): boolean {
    if (targetBundle.legacyNodes.length > 0) {
      return false;
    }
    for (const fn of targetBundle.functions) {
      if (!this.#wasmEngine.verifyFunction(fn).ok) {
        return false;
      }
    }
    return true;
  }

  /**
   * Dispatches a compiled handler by name: enforces `<TrustedSurface>`,
   * declarative CFC clearance and integrity preconditions, executes the handler
   * inside Safe-Rust `.wasm` `SsaVm` with `O(1)` `tupleResolver` and
   * clearance-filtered `relationKeysResolver` lookups, runs §8.10.2.1 commit
   * verification, routes shared vs. per-user partitions, and commits deltas
   * atomically to the WAL.
   */
  dispatchHandler(
    handlerName: string,
    input: DispatchHandlerInput,
  ): DispatchHandlerResult {
    const manifest = this.#handlersByName.get(handlerName);
    if (manifest === undefined) {
      throw new Error(
        `Unknown handler ${handlerName} in PlanBundle ${this.#bundle.patternName}`,
      );
    }
    const func = this.#functionsByName.get(manifest.ssaFunctionName);
    if (func === undefined) {
      throw new Error(
        `Missing TypedSsaFunction ${manifest.ssaFunctionName} for handler ${handlerName}`,
      );
    }

    if (this.#store.isParkedCold()) {
      this.#store.wakeFromCold();
    }
    const nowMs = input.nowMs ?? this.#nowMs;
    const nowSec = Math.floor(nowMs / 1000);
    const tzOffsetMin = input.tzOffsetMin ??
      computeTimeZoneOffsetMinutes(nowMs, input.timeZone);
    const eventId = input.eventId ??
      `ev:${this.#bundle.patternName}:${handlerName}:${this.#store.allocateEventNonce()}`;
    const counters = input.counters ?? createWorkCounters();
    const countersSnapshot = { ...counters };
    const rawArgs = input.args ?? {};

    // Step 1: `<TrustedSurface>` attestation and `< 50 µs` live witness check.
    let verifiedBoundArgs: Readonly<Record<string, ScalarValue>> = {};
    if (manifest.trustedSurface !== undefined) {
      verifiedBoundArgs = this.#verifyTrustedGesture(
        manifest.trustedSurface,
        input.callerDid,
        nowSec,
        input.gestureOverride,
        counters,
      );
    }

    // Step 2: Declarative CFC clearance, ownership, and integrity preconditions.
    if (manifest.ownerKeyParam !== undefined) {
      const providedOwner = verifiedBoundArgs[manifest.ownerKeyParam] ??
        rawArgs[manifest.ownerKeyParam];
      const effectiveOwner = providedOwner === undefined
        ? input.callerDid
        : providedOwner;
      if (
        typeof effectiveOwner !== "string" ||
        effectiveOwner !== input.callerDid
      ) {
        throw new Error(
          `CFC_OWNER_PROTECTED_WRITE: parameter ${manifest.ownerKeyParam} must equal callerDid ${input.callerDid}`,
        );
      }
    }

    const clearedConfIds = this.#computeClearedBundleConfIds(
      input.callerDid,
      input.callerClearanceAtoms,
      nowSec,
      counters,
    );
    if (
      manifest.requiredClearanceConfId !== undefined &&
      manifest.requiredClearanceConfId !== PUBLIC_CONF_ID
    ) {
      const requiredConfId = this.#resolveConfId(
        manifest.requiredClearanceConfId,
      );
      if (!clearedConfIds.includes(requiredConfId)) {
        throw new Error(
          `CFC_CLEARANCE_DENIED: caller lacks required clearance for handler ${handlerName}`,
        );
      }
    }

    const callerIntegId = this.#buildAndVerifyCallerIntegrity(
      manifest,
      input.callerDid,
      input.callerIntegAtoms,
    );

    if (manifest.authoredByTupleChecks !== undefined) {
      for (const check of manifest.authoredByTupleChecks) {
        const keyVal = verifiedBoundArgs[check.keyParam] ??
          rawArgs[check.keyParam];
        const keyStr = extractPrincipalDid(keyVal);
        if (keyStr === undefined) {
          throw new Error(
            `CFC_AUTHORSHIP_VIOLATION: missing key argument ${check.keyParam} for relation ${check.relationId}`,
          );
        }
        const existing = this.#resolveTupleForActor(
          check.relationId,
          keyStr,
          input.callerDid,
          counters,
          input.callerClearanceAtoms,
          nowMs,
        );
        const author = existing !== undefined
          ? this.#authoredPrincipalOfTuple(existing)
          : undefined;
        if (author !== input.callerDid) {
          throw new Error(
            `CFC_AUTHORSHIP_VIOLATION: tuple (${check.relationId}, ${keyStr}) requires authored-by ${input.callerDid}, found ${
              author ?? "none"
            }`,
          );
        }
      }
    }

    // Step 3: Bind arguments and execute deterministically inside `.wasm`.
    const boundArgs = this.#bindHandlerArgs(
      manifest,
      input.callerDid,
      callerIntegId,
      nowMs,
      tzOffsetMin,
      eventId,
      rawArgs,
      verifiedBoundArgs,
    );

    const remappedFunc = this.#remapFunctionConfIds(func);
    const lattice = this.#exportVmLattice(nowSec, counters);
    const nextSpaceSeq = this.#store.headSeq() + 1;

    const readConfIdsInTurn = new Set<ConfClassId>();
    const recordTupleReadConf = (tuple: StoredTuple | undefined): void => {
      if (tuple === undefined) return;
      if (tuple.header.declaredConfId !== PUBLIC_CONF_ID) {
        readConfIdsInTurn.add(tuple.header.declaredConfId);
      }
      if (tuple.header.derivedConfId !== PUBLIC_CONF_ID) {
        readConfIdsInTurn.add(tuple.header.derivedConfId);
      }
      if (tuple.header.shapeConfId !== PUBLIC_CONF_ID) {
        readConfIdsInTurn.add(tuple.header.shapeConfId);
      }
      for (const s of tuple.slots) {
        if (s.confId !== PUBLIC_CONF_ID) {
          readConfIdsInTurn.add(s.confId);
        }
      }
    };

    const actorContext = this.#makeActorContext(input.callerDid, nowSec);
    const callerBoundary = this.#buildDisplayBoundary(
      input.callerDid,
      input.callerClearanceAtoms,
    );
    const callerCanObserveConf = (confId: ConfClassId): boolean => {
      if (confId === PUBLIC_CONF_ID) return true;
      if (clearedConfIds.includes(confId)) return true;
      return this.#cfcEngine.checkBoundary({
        exchangedConfId: confId,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: callerBoundary,
        actorContext,
      }).permitted;
    };
    const refuseConfidentialTurn = (): never => {
      Object.assign(counters, countersSnapshot);
      throw new Error(
        "CFC_CONFIDENTIAL_TURN_REFUSED: caller lacks clearance for confidential handler outcome",
      );
    };

    const t0 = performance.now();
    const vmOut = this.#wasmEngine.executeFunction({
      func: remappedFunc,
      eventId,
      commitSeq: nextSpaceSeq,
      args: boundArgs,
      lattice,
      callerDid: input.callerDid,
      clearedConfIds,
      tupleResolver: (relId, pk) => {
        const tuple = this.#resolveTupleForActor(
          relId,
          pk,
          input.callerDid,
          counters,
          input.callerClearanceAtoms,
          nowMs,
        );
        recordTupleReadConf(tuple);
        return tuple;
      },
      relationKeysResolver: (relId, prefix, limit) => {
        const res = this.#resolveRelationKeysForActor(
          relId,
          prefix,
          limit,
          input.callerDid,
          input.callerClearanceAtoms,
          nowMs,
          counters,
        );
        if (res.confId !== undefined && res.confId !== PUBLIC_CONF_ID) {
          readConfIdsInTurn.add(res.confId);
        }
        return res;
      },
    });
    const wasmExecUs = (performance.now() - t0) * 1000;

    if (!vmOut.ok) {
      const faultConfId = vmOut.fault !== undefined &&
          "confId" in vmOut.fault &&
          typeof (vmOut.fault as { confId?: unknown }).confId === "number"
        ? ((vmOut.fault as { confId: number }).confId)
        : PUBLIC_CONF_ID;
      if (!callerCanObserveConf(faultConfId)) {
        refuseConfidentialTurn();
      }
      for (const readConf of readConfIdsInTurn) {
        if (!callerCanObserveConf(readConf)) {
          refuseConfidentialTurn();
        }
      }
      throw new Error(
        `${vmOut.fault?.code ?? "VmFault"}: ${
          vmOut.fault?.message ?? "handler faulted"
        }`,
      );
    }

    // Enforce caller display clearance on any confidential return value.
    if (
      vmOut.returnValue !== undefined &&
      vmOut.returnValue.confId !== PUBLIC_CONF_ID
    ) {
      const retCheck = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: vmOut.returnValue.confId,
          derivedIntegId: vmOut.returnValue.integId,
          boundary: callerBoundary,
          actorContext,
        },
        counters,
      );
      if (!retCheck.permitted) {
        refuseConfidentialTurn();
      }
    }

    // Step 4: CFC commit verification, per-slot stamping, routing & WAL commit.
    const spaceDeltas: ZSetDelta[] = [];
    const userDeltasByOwner = new Map<string, ZSetDelta[]>();

    const appendDelta = (
      partition: CommitWaveInput["partition"],
      delta: ZSetDelta,
    ): void => {
      if (partition.kind === "space") {
        spaceDeltas.push(delta);
      } else {
        let list = userDeltasByOwner.get(partition.ownerDid);
        if (list === undefined) {
          list = [];
          userDeltasByOwner.set(partition.ownerDid, list);
        }
        list.push(delta);
      }
    };

    for (const rawWritten of vmOut.writtenTuples) {
      const schema = this.#relationsById.get(rawWritten.relationId);
      if (schema === undefined) {
        throw new Error(
          `Unknown relationId ${rawWritten.relationId} written by handler ${handlerName}`,
        );
      }
      if (schema.foreignSource !== undefined) {
        throw new Error(
          `CFC_FOREIGN_WRITE_FORBIDDEN: relation ${schema.name} is a read-only foreign wish source`,
        );
      }

      const partition = this.#routeWritePartition(
        schema,
        rawWritten,
        input.callerDid,
        nowSec,
        counters,
      );
      const targetSeq = partition.kind === "space"
        ? nextSpaceSeq
        : this.#store.userHeadSeq(partition.ownerDid) + 1;

      const existing = this.#store.getTuple(
        schema.relationId,
        rawWritten.primaryKey,
        partition.kind === "user"
          ? { userPartitionDid: partition.ownerDid, counters }
          : { counters },
      );

      const paddedValues: ScalarValue[] = [];
      for (let slotIdx = 0; slotIdx < schema.columns.length; slotIdx++) {
        if (slotIdx < rawWritten.values.length) {
          paddedValues.push(rawWritten.values[slotIdx]);
        } else if (existing !== undefined && slotIdx < existing.values.length) {
          paddedValues.push(existing.values[slotIdx]);
        } else {
          paddedValues.push(schema.columns[slotIdx].defaultValue ?? null);
        }
      }

      if (schema.ownerPrincipalSlot !== undefined) {
        const ownerVal = paddedValues[schema.ownerPrincipalSlot];
        if (typeof ownerVal !== "string" || ownerVal !== input.callerDid) {
          throw new Error(
            `CFC_OWNER_PROTECTED_WRITE: relation ${schema.name} slot ${schema.ownerPrincipalSlot} requires owner ${input.callerDid}, got ${
              String(ownerVal)
            }`,
          );
        }
        if (existing !== undefined) {
          const prevOwner = existing.values[schema.ownerPrincipalSlot];
          if (typeof prevOwner !== "string" || prevOwner !== input.callerDid) {
            throw new Error(
              `CFC_OWNER_PROTECTED_WRITE: existing row in ${schema.name} is owned by ${
                String(prevOwner)
              }`,
            );
          }
        }
      }

      const writerSlotIntegId = schema.stampRepresentsCaller
        ? this.#internWriterInteg(input.callerDid, input.callerIntegAtoms, true)
        : callerIntegId;

      const confInterner = this.#cfcEngine.confInterner;
      let derivedConfId = rawWritten.header.shapeConfId;
      let linkCarriedConfId = rawWritten.header.linkCarriedConfId;
      const stampedSlots: TupleSlotMeta[] = [];
      const writeSpecs: AttemptedWriteSpec[] = [];

      for (let slotIdx = 0; slotIdx < schema.columns.length; slotIdx++) {
        const col = schema.columns[slotIdx];
        const val = paddedValues[slotIdx];
        const rawSlot = slotIdx < rawWritten.slots.length
          ? rawWritten.slots[slotIdx]
          : undefined;
        const isUnchanged = existing !== undefined &&
          slotIdx < existing.values.length &&
          scalarValuesEqual(val, existing.values[slotIdx]);

        const slotConfId = confInterner.joinConf(
          rawWritten.header.declaredConfId,
          confInterner.joinConf(
            rawSlot?.confId ?? existing?.slots[slotIdx]?.confId ??
              PUBLIC_CONF_ID,
            col.declaredConfId ?? PUBLIC_CONF_ID,
            counters,
          ),
          counters,
        );
        const slotIntegId = isUnchanged && existing !== undefined &&
            slotIdx < existing.slots.length
          ? existing.slots[slotIdx].integId
          : writerSlotIntegId;
        const lastSlotWriteSeq = isUnchanged && existing !== undefined &&
            slotIdx < existing.slots.length
          ? existing.slots[slotIdx].lastSlotWriteSeq
          : targetSeq;
        const expiryEpochSec = rawSlot?.expiryEpochSec ??
          existing?.slots[slotIdx]?.expiryEpochSec;

        derivedConfId = confInterner.joinConf(
          derivedConfId,
          slotConfId,
          counters,
        );
        if (isCapabilityRef(val)) {
          linkCarriedConfId = confInterner.joinConf(
            linkCarriedConfId,
            val.linkConfId,
            counters,
          );
        }

        stampedSlots.push({
          slotId: col.slotId,
          confId: slotConfId,
          integId: slotIntegId,
          lastSlotWriteSeq,
          ...(expiryEpochSec !== undefined ? { expiryEpochSec } : {}),
        });

        const slotTargetMaxConf = partition.kind === "space"
          ? confInterner.joinConf(
            col.declaredConfId ?? PUBLIC_CONF_ID,
            schema.sharedPartitionMaxExistenceConfId,
            counters,
          )
          : confInterner.joinConf(
            col.declaredConfId ?? PUBLIC_CONF_ID,
            slotConfId,
            counters,
          );
        writeSpecs.push({
          relation: schema,
          slotId: col.slotId,
          writtenConfId: slotConfId,
          writtenIntegId: isUnchanged ? writerSlotIntegId : slotIntegId,
          targetMaxConfId: slotTargetMaxConf,
          ...(col.requiredIntegFloor !== undefined
            ? { requiredIntegFloor: col.requiredIntegFloor }
            : {}),
          isNoOp: isUnchanged,
        });
      }

      const commitVerdict = this.#cfcEngine.verifyCommitAttempt(
        {
          actorContext,
          pcConfId: PUBLIC_CONF_ID,
          pcIntegId: callerIntegId,
          writes: writeSpecs,
        },
        counters,
      );
      if (!commitVerdict.permitted) {
        const joinedReasons = commitVerdict.refusedReasons.join("; ");
        const prefix = joinedReasons.includes("integrity floor")
          ? "CFC_INTEGRITY_FLOOR_UNMET"
          : "CFC_COMMIT_REFUSED";
        throw new Error(`${prefix}: ${joinedReasons}`);
      }

      const header = createRowLabelHeader({
        declaredConfId: rawWritten.header.declaredConfId,
        declaredIntegId: writerSlotIntegId,
        derivedConfId: confInterner.joinConf(
          derivedConfId,
          linkCarriedConfId,
          counters,
        ),
        derivedIntegId: writerSlotIntegId,
        shapeConfId: rawWritten.header.shapeConfId,
        linkCarriedConfId,
      });

      const logicalTuple: Omit<StoredTuple, "encodedBytes"> = {
        relationId: schema.relationId,
        descriptorId: schema.descriptorId,
        primaryKey: rawWritten.primaryKey,
        createdSeq: existing !== undefined ? existing.createdSeq : targetSeq,
        opIdx: existing !== undefined ? existing.opIdx : this.#opCounter++,
        updatedSeq: targetSeq,
        header,
        slots: stampedSlots,
        values: paddedValues,
        issuerDid: input.callerDid,
        writerPlanHash: this.#bundle.planHash,
      };
      const fullTuple: StoredTuple = {
        ...logicalTuple,
        encodedBytes: encodeBinaryTuple(logicalTuple, schema.columns),
      };

      if (existing !== undefined) {
        appendDelta(partition, {
          relationId: schema.relationId,
          tuple: existing,
          weight: -1,
        });
      }
      appendDelta(partition, {
        relationId: schema.relationId,
        tuple: fullTuple,
        weight: 1,
      });
    }

    for (const del of vmOut.deletedKeys) {
      const schema = this.#relationsById.get(del.relationId);
      if (schema === undefined) {
        throw new Error(
          `Unknown relationId ${del.relationId} deleted by handler ${handlerName}`,
        );
      }
      if (schema.foreignSource !== undefined) {
        throw new Error(
          `CFC_FOREIGN_WRITE_FORBIDDEN: relation ${schema.name} is a read-only foreign wish source`,
        );
      }

      let partition: CommitWaveInput["partition"] = { kind: "space" };
      let existing = this.#store.getTuple(del.relationId, del.primaryKey, {
        counters,
      });
      if (existing === undefined) {
        existing = this.#store.getTuple(del.relationId, del.primaryKey, {
          userPartitionDid: input.callerDid,
          counters,
        });
        if (existing !== undefined) {
          partition = { kind: "user", ownerDid: input.callerDid };
        }
      }
      if (existing === undefined) {
        continue;
      }

      if (schema.ownerPrincipalSlot !== undefined) {
        const ownerVal = existing.values[schema.ownerPrincipalSlot];
        if (typeof ownerVal !== "string" || ownerVal !== input.callerDid) {
          throw new Error(
            `CFC_OWNER_PROTECTED_WRITE: principal ${input.callerDid} cannot delete row owned by ${
              String(ownerVal)
            }`,
          );
        }
      }

      appendDelta(partition, {
        relationId: schema.relationId,
        tuple: existing,
        weight: -1,
      });
    }

    const tCommit0 = performance.now();
    if (spaceDeltas.length > 0 || vmOut.stagedOutbox.length > 0) {
      this.#ivmEngine.commitWave(
        {
          eventId,
          actorDid: input.callerDid,
          timeSec: nowSec,
          partition: { kind: "space" },
          deltas: spaceDeltas,
          stagedOutboxIntents: vmOut.stagedOutbox,
        },
        counters,
      );
    }
    for (const [ownerDid, userDeltas] of userDeltasByOwner) {
      if (userDeltas.length === 0) continue;
      this.#store.commitWave(
        {
          eventId: `${eventId}:user:${ownerDid}`,
          actorDid: input.callerDid,
          timeSec: nowSec,
          partition: { kind: "user", ownerDid },
          deltas: userDeltas,
          stagedOutboxIntents: [],
        },
        counters,
      );
    }
    const walCommitMs = performance.now() - tCommit0;
    this.#persistCfcCatalogIfNeeded();

    let reportOpaqueTurnMetrics = false;
    for (const readConf of readConfIdsInTurn) {
      if (!callerCanObserveConf(readConf)) {
        reportOpaqueTurnMetrics = true;
        break;
      }
    }

    return {
      ok: true,
      returnValue: vmOut.returnValue?.value,
      fuelUsed: reportOpaqueTurnMetrics ? 0 : vmOut.fuelUsed,
      wasmExecUs: reportOpaqueTurnMetrics ? 0 : wasmExecUs,
      walCommitMs,
      committedSeq: this.#store.headSeq(),
      counters,
    };
  }

  /**
   * Evaluates a compiled `ViewManifest` through `DemandIvmEngine.pull()`,
   * binding typed view parameters and system bindings, importing cleared
   * cross-space `foreignSource` relations, projecting named output records, and
   * enforcing optional per-slot `ownerPrincipalSlot` writer integrity.
   */
  queryView(viewName: string, options: QueryViewInput = {}): QueryViewResult {
    const viewManifest = this.#viewsByName.get(viewName);
    if (viewManifest === undefined) {
      throw new Error(
        `Unknown view ${viewName} in PlanBundle ${this.#bundle.patternName}`,
      );
    }

    const counters = options.counters ?? createWorkCounters();
    const nowMs = options.nowMs ?? this.#nowMs;
    const nowSec = Math.floor(nowMs / 1000);
    const viewerPrincipal = options.actorContext?.viewerPrincipal ??
      options.viewerDid;

    if (
      options.includeUserPartitionDid !== undefined &&
      options.includeUserPartitionDid !== viewerPrincipal
    ) {
      return {
        status: "refused",
        reason: "USER_PARTITION_ISOLATION_VIOLATION",
        rows: [],
        records: [],
        demandState: "Cold",
        frontierHit: false,
        quarantinedRows: [],
        counters,
      };
    }

    const baseSchema = this.#relationsById.get(viewManifest.baseRelationId);
    const effectiveUserPartitionDid = options.includeUserPartitionDid ??
      (baseSchema?.recipientPrincipalSlot !== undefined
        ? viewerPrincipal
        : undefined);

    const actorContext = options.actorContext ??
      this.#makeActorContext(viewerPrincipal, nowSec);
    const boundary = options.boundary ??
      this.#buildDisplayBoundary(
        viewerPrincipal,
        options.viewerClearanceAtoms,
      );

    const tzOffsetMin = options.tzOffsetMin ??
      computeTimeZoneOffsetMinutes(
        nowMs,
        options.timeZone ?? options.viewerTzBucket,
      );
    const effectiveTzBucket = options.viewerTzBucket ??
      (options.timeZone !== undefined
        ? `${options.timeZone}:${tzOffsetMin}`
        : options.tzOffsetMin !== undefined
        ? `offset:${options.tzOffsetMin}`
        : undefined);

    const kernelArgs = this.#bindViewParams(
      viewManifest,
      viewerPrincipal,
      nowMs,
      tzOffsetMin,
      options.params,
    );

    const foreignRelIds = this.#foreignRelIdsByView.get(viewName);
    let externalRelations:
      | Record<number, readonly StoredTuple[]>
      | undefined;
    let remoteFrontiers: Record<string, SeqNo> | undefined;

    if (foreignRelIds !== undefined && foreignRelIds.length > 0) {
      externalRelations = {};
      remoteFrontiers = {};
      for (const relId of foreignRelIds) {
        const schema = this.#relationsById.get(relId);
        if (schema?.foreignSource === undefined) continue;
        externalRelations[relId] = this.#fetchForeignRelationTuples(
          schema,
          viewerPrincipal,
          options.viewerClearanceAtoms,
          nowMs,
          counters,
        );
        const companion = this.#companionSpaces[
          schema.foreignSource.spaceAlias
        ];
        if (companion !== undefined) {
          remoteFrontiers[companion.spaceDid] = companion.tupleStore.headSeq();
        }
      }
    }

    const usesCallerClearance = this.#viewsUsingCallerClearance.has(viewName);
    const readsUserPartitions = this.#viewsReadingUserPartitions.has(viewName);
    const needsCallerInKernel = usesCallerClearance || readsUserPartitions;
    const clearedConfIds = usesCallerClearance
      ? this.#computeClearedBundleConfIds(
        viewerPrincipal,
        options.viewerClearanceAtoms,
        nowSec,
        counters,
        actorContext,
        boundary,
      )
      : undefined;

    const keyedViewId = `${viewName}__by_key`;
    const useKeyedSubView = options.lookupKey !== undefined &&
      viewManifest.keyLookupSlot === 0 &&
      this.#keyedViewIds.has(keyedViewId);
    const targetViewId = useKeyedSubView ? keyedViewId : viewName;

    const pullRes = this.#ivmEngine.pull(targetViewId, {
      actorContext,
      boundary,
      ...(effectiveTzBucket !== undefined
        ? { viewerTzBucket: effectiveTzBucket }
        : {}),
      ...(remoteFrontiers !== undefined ? { remoteFrontiers } : {}),
      ...(effectiveUserPartitionDid !== undefined
        ? { includeUserPartitionDid: effectiveUserPartitionDid }
        : {}),
      ...(options.acceptFilters !== undefined
        ? { acceptFilters: options.acceptFilters }
        : {}),
      ...(options.rowMode !== undefined
        ? { rowModeOverride: options.rowMode }
        : {}),
      ...(useKeyedSubView && options.lookupKey !== undefined
        ? { lookupKey: options.lookupKey }
        : {}),
      ...(options.queryId !== undefined ? { queryId: options.queryId } : {}),
      ...(kernelArgs !== undefined ? { kernelArgs } : {}),
      ...(externalRelations !== undefined ? { externalRelations } : {}),
      ...(needsCallerInKernel && viewerPrincipal !== undefined
        ? { callerDid: viewerPrincipal }
        : {}),
      ...(clearedConfIds !== undefined ? { clearedConfIds } : {}),
      counters,
    });

    if (pullRes.status === "refused") {
      return {
        status: "refused",
        reason: pullRes.reason,
        rows: [],
        records: [],
        demandState: pullRes.demandState,
        frontierHit: pullRes.frontierHit,
        quarantinedRows: pullRes.quarantinedRows,
        counters,
      };
    }

    let sourceRows = pullRes.rows;
    if (options.lookupKey !== undefined) {
      const slot = viewManifest.keyLookupSlot ?? 0;
      const targetKey = options.lookupKey;
      sourceRows = sourceRows.filter(
        (r) =>
          (slot === 0 &&
            (r.primaryKey === targetKey ||
              r.primaryKey.startsWith(`${targetKey}\0`))) ||
          extractPrincipalDid(r.values[slot]) === targetKey ||
          String(r.values[slot] ?? "") === targetKey,
      );
    }

    const outRows: ViewOutputRow[] = [];
    const records: Readonly<Record<string, ScalarValue>>[] = [];

    for (const row of sourceRows) {
      let effectiveValues: readonly ScalarValue[] = row.values;

      if (
        options.verifyOwnerSlotIntegrity === true &&
        baseSchema?.ownerPrincipalSlot !== undefined &&
        baseSchema.foreignSource === undefined
      ) {
        effectiveValues = this.#filterRowByOwnerSlotIntegrity(
          baseSchema,
          viewManifest.outputColumns,
          row.primaryKey,
          row.values,
          effectiveUserPartitionDid,
          counters,
        );
      }

      const record: Record<string, ScalarValue> = {};
      for (let i = 0; i < viewManifest.outputColumns.length; i++) {
        const col = viewManifest.outputColumns[i];
        if (i < effectiveValues.length) {
          record[col.name] = effectiveValues[i];
        } else if (
          i === effectiveValues.length &&
          (row.aspectMatch !== undefined || row.aspectMatches !== undefined)
        ) {
          record[col.name] = row.aspectMatch !== undefined
            ? (row.aspectMatch?.value ?? null)
            : (row.aspectMatches ?? []).map((m) => m.value);
        } else if (col.slotId < effectiveValues.length) {
          record[col.name] = effectiveValues[col.slotId];
        } else {
          record[col.name] = null;
        }
      }

      outRows.push(
        effectiveValues === row.values
          ? row
          : { ...row, values: effectiveValues },
      );
      records.push(record);
    }

    return {
      status: "ok",
      rows: outRows,
      records,
      demandState: pullRes.demandState,
      frontierHit: pullRes.frontierHit,
      quarantinedRows: pullRes.quarantinedRows,
      ...(pullRes.skipAuditRecord !== undefined
        ? { skipAuditRecord: pullRes.skipAuditRecord }
        : {}),
      counters,
    };
  }

  /**
   * Validates, stamps CFC §8.12.8 headers and `CFT1` binary encodings, and
   * commits a batch of base/statement rows through `commitGroup()`.
   */
  seedTuples(
    entries: readonly SeedTupleEntry[],
    counters?: WorkCounters,
  ): SeedTuplesResult {
    const work = counters ?? createWorkCounters();
    if (entries.length === 0) {
      return {
        committedCount: 0,
        committedSeq: this.#store.headSeq(),
        counters: work,
      };
    }

    const spaceDeltas: ZSetDelta[] = [];
    const userDeltasByOwner = new Map<string, ZSetDelta[]>();
    const pendingSpaceByKey = new Map<string, StoredTuple>();
    const pendingUserByKey = new Map<string, StoredTuple>();
    const confInterner = this.#cfcEngine.confInterner;
    let simulatedSpaceSeq = this.#store.headSeq() + 1;
    let committedCount = 0;

    for (const entry of entries) {
      const schema = this.#requireRelationSchema(entry.relation);
      const actorDid = entry.actorDid ?? this.#spaceDid;
      const nowMs = entry.nowMs ?? this.#nowMs;
      const nowSec = Math.floor(nowMs / 1000);

      const positional: ScalarValue[] = [];
      if (isPositionalValues(entry.values)) {
        for (let i = 0; i < schema.columns.length; i++) {
          positional.push(
            i < entry.values.length
              ? entry.values[i]
              : (schema.columns[i].defaultValue ?? null),
          );
        }
      } else {
        for (const col of schema.columns) {
          const val = Object.hasOwn(entry.values, col.name)
            ? entry.values[col.name]
            : (col.defaultValue ?? null);
          positional.push(val);
        }
      }

      for (const col of schema.columns) {
        if (!col.nullable && positional[col.slotId] === null) {
          throw new Error(
            `Non-nullable column ${schema.name}.${col.name} cannot be seeded with null`,
          );
        }
      }

      if (schema.ownerPrincipalSlot !== undefined) {
        const ownerVal = positional[schema.ownerPrincipalSlot];
        if (typeof ownerVal !== "string" || ownerVal !== actorDid) {
          throw new Error(
            `CFC_OWNER_PROTECTED_WRITE: seeded row on ${schema.name} requires actorDid === slot ${schema.ownerPrincipalSlot}`,
          );
        }
      }

      const rowConfId = this.#resolveConfId(entry.confId ?? PUBLIC_CONF_ID);
      const shapeConfId = this.#resolveConfId(
        entry.shapeConfId ?? PUBLIC_CONF_ID,
      );
      const defaultIntegId = this.#internWriterInteg(
        actorDid,
        entry.actorIntegAtoms,
        schema.stampRepresentsCaller === true,
      );

      let partition: CommitWaveInput["partition"];
      if (schema.recipientPrincipalSlot !== undefined) {
        const recipientDid = extractPrincipalDid(
          positional[schema.recipientPrincipalSlot],
        );
        if (recipientDid === undefined) {
          throw new Error(
            `Missing recipient DID in slot ${schema.recipientPrincipalSlot} on ${schema.name}`,
          );
        }
        partition = { kind: "user", ownerDid: recipientDid };
      } else if (
        !confInterner.canFlowStructural(
          shapeConfId,
          schema.sharedPartitionMaxExistenceConfId,
          nowSec,
          work,
        )
      ) {
        partition = { kind: "user", ownerDid: actorDid };
      } else {
        partition = { kind: "space" };
      }

      const targetSeq = partition.kind === "space"
        ? simulatedSpaceSeq
        : this.#store.userHeadSeq(partition.ownerDid) + 1;
      const cacheKey = partition.kind === "space"
        ? `${schema.relationId}\0${entry.primaryKey}`
        : `${partition.ownerDid}\0${schema.relationId}\0${entry.primaryKey}`;
      const existing = partition.kind === "space"
        ? (pendingSpaceByKey.get(cacheKey) ??
          this.#store.getTuple(schema.relationId, entry.primaryKey, {
            counters: work,
          }))
        : (pendingUserByKey.get(cacheKey) ??
          this.#store.getTuple(schema.relationId, entry.primaryKey, {
            userPartitionDid: partition.ownerDid,
            counters: work,
          }));

      let derivedConfId = confInterner.joinConf(rowConfId, shapeConfId, work);
      let linkCarriedConfId = PUBLIC_CONF_ID;
      const slots: TupleSlotMeta[] = [];

      for (const col of schema.columns) {
        const overrideConf = entry.slotConfIds?.[col.slotId];
        const slotConf = confInterner.joinConf(
          rowConfId,
          confInterner.joinConf(
            overrideConf !== undefined
              ? this.#resolveConfId(overrideConf)
              : PUBLIC_CONF_ID,
            col.declaredConfId ?? PUBLIC_CONF_ID,
            work,
          ),
          work,
        );
        const slotAuthor = entry.slotAuthorDids?.[col.slotId];
        const slotInteg = slotAuthor !== undefined
          ? this.#internWriterInteg(slotAuthor, undefined, false)
          : defaultIntegId;
        derivedConfId = confInterner.joinConf(derivedConfId, slotConf, work);
        const val = positional[col.slotId];
        if (isCapabilityRef(val)) {
          linkCarriedConfId = confInterner.joinConf(
            linkCarriedConfId,
            val.linkConfId,
            work,
          );
        }
        slots.push({
          slotId: col.slotId,
          confId: slotConf,
          integId: slotInteg,
          lastSlotWriteSeq: targetSeq,
        });
      }

      const header = createRowLabelHeader({
        declaredConfId: rowConfId,
        declaredIntegId: defaultIntegId,
        derivedConfId: confInterner.joinConf(
          derivedConfId,
          linkCarriedConfId,
          work,
        ),
        derivedIntegId: defaultIntegId,
        shapeConfId,
        linkCarriedConfId,
      });

      const logicalTuple: Omit<StoredTuple, "encodedBytes"> = {
        relationId: schema.relationId,
        descriptorId: schema.descriptorId,
        primaryKey: entry.primaryKey,
        createdSeq: existing !== undefined ? existing.createdSeq : targetSeq,
        opIdx: existing !== undefined ? existing.opIdx : this.#opCounter++,
        updatedSeq: targetSeq,
        header,
        slots,
        values: positional,
        issuerDid: actorDid,
        writerPlanHash: this.#bundle.planHash,
      };
      const fullTuple: StoredTuple = {
        ...logicalTuple,
        encodedBytes: encodeBinaryTuple(logicalTuple, schema.columns),
      };

      if (partition.kind === "space") {
        if (existing !== undefined) {
          spaceDeltas.push({
            relationId: schema.relationId,
            tuple: existing,
            weight: -1,
          });
        }
        spaceDeltas.push({
          relationId: schema.relationId,
          tuple: fullTuple,
          weight: 1,
        });
        pendingSpaceByKey.set(cacheKey, fullTuple);
        if (spaceDeltas.length % SEED_WAVE_CHUNK_SIZE === 0) {
          simulatedSpaceSeq += 1;
        }
      } else {
        let userList = userDeltasByOwner.get(partition.ownerDid);
        if (userList === undefined) {
          userList = [];
          userDeltasByOwner.set(partition.ownerDid, userList);
        }
        if (existing !== undefined) {
          userList.push({
            relationId: schema.relationId,
            tuple: existing,
            weight: -1,
          });
        }
        userList.push({
          relationId: schema.relationId,
          tuple: fullTuple,
          weight: 1,
        });
        pendingUserByKey.set(cacheKey, fullTuple);
      }
      committedCount += 1;
    }

    const timeSec = Math.floor(this.#nowMs / 1000);
    if (this.#store.isParkedCold()) {
      this.#store.wakeFromCold();
    }
    if (spaceDeltas.length > 0) {
      const spaceWaves: CommitWaveInput[] = [];
      for (let i = 0; i < spaceDeltas.length; i += SEED_WAVE_CHUNK_SIZE) {
        spaceWaves.push({
          eventId:
            `seed:${this.#bundle.patternName}:${this.#store.allocateEventNonce()}`,
          actorDid: this.#spaceDid,
          timeSec,
          partition: { kind: "space" },
          deltas: spaceDeltas.slice(i, i + SEED_WAVE_CHUNK_SIZE),
          stagedOutboxIntents: [],
        });
      }
      this.#ivmEngine.commitGroup(spaceWaves, work);
    }

    const userWaves: CommitWaveInput[] = [];
    for (const [ownerDid, deltas] of userDeltasByOwner) {
      if (deltas.length === 0) continue;
      userWaves.push({
        eventId:
          `seed:${this.#bundle.patternName}:user:${ownerDid}:${this.#store.allocateEventNonce()}`,
        actorDid: ownerDid,
        timeSec,
        partition: { kind: "user", ownerDid },
        deltas,
        stagedOutboxIntents: [],
      });
    }
    if (userWaves.length > 0) {
      this.#store.commitGroup(userWaves, work);
    }
    this.#persistCfcCatalogIfNeeded();

    return {
      committedCount,
      committedSeq: this.#store.headSeq(),
      counters: work,
    };
  }

  /**
   * Point-reads and projects a single tuple by primary key, enforcing viewer
   * confidentiality clearance and per-user partition isolation.
   */
  getProjectedTuple(
    relationName: string,
    primaryKey: string,
    options: ProjectedReadOptions = {},
  ): ProjectedRelationTuple | undefined {
    const schema = this.#requireRelationSchema(relationName);
    const counters = options.counters;
    const viewerDid = options.viewerDid;

    if (
      options.includeUserPartitionDid !== undefined &&
      options.includeUserPartitionDid !== viewerDid
    ) {
      throw new Error(
        `CFC_USER_PARTITION_ISOLATION: viewer ${
          viewerDid ?? "anonymous"
        } cannot inspect partition of ${options.includeUserPartitionDid}`,
      );
    }

    if (schema.foreignSource !== undefined) {
      const foreignTuple = this.#fetchForeignRelationTuples(
        schema,
        viewerDid,
        options.viewerClearanceAtoms,
        options.nowMs ?? this.#nowMs,
        counters,
        primaryKey,
      )[0];
      if (foreignTuple === undefined) {
        return undefined;
      }
      return this.#projectTupleForViewer(schema, foreignTuple, options);
    }

    let tuple: StoredTuple | undefined;
    if (schema.recipientPrincipalSlot !== undefined) {
      if (viewerDid === undefined) {
        return undefined;
      }
      tuple = this.#store.getTuple(schema.relationId, primaryKey, {
        userPartitionDid: viewerDid,
        counters,
      });
    } else {
      tuple = this.#store.getTuple(schema.relationId, primaryKey, { counters });
      if (
        tuple === undefined &&
        options.includeUserPartitionDid !== undefined
      ) {
        tuple = this.#store.getTuple(schema.relationId, primaryKey, {
          userPartitionDid: options.includeUserPartitionDid,
          counters,
        });
      }
    }

    if (tuple === undefined) {
      return undefined;
    }

    return this.#projectTupleForViewer(schema, tuple, options);
  }

  /**
   * Scans and projects all viewer-cleared tuples in `relationName`, enforcing
   * confidentiality boundaries and per-user partition isolation.
   */
  scanProjectedRelation(
    relationName: string,
    options: ProjectedReadOptions = {},
  ): readonly ProjectedRelationTuple[] {
    const schema = this.#requireRelationSchema(relationName);
    const counters = options.counters;
    const viewerDid = options.viewerDid;

    if (
      options.includeUserPartitionDid !== undefined &&
      options.includeUserPartitionDid !== viewerDid
    ) {
      throw new Error(
        `CFC_USER_PARTITION_ISOLATION: viewer ${
          viewerDid ?? "anonymous"
        } cannot scan partition of ${options.includeUserPartitionDid}`,
      );
    }

    let rawTuples: readonly StoredTuple[];
    if (schema.foreignSource !== undefined) {
      rawTuples = this.#fetchForeignRelationTuples(
        schema,
        viewerDid,
        options.viewerClearanceAtoms,
        options.nowMs ?? this.#nowMs,
        counters,
      );
    } else if (schema.recipientPrincipalSlot !== undefined) {
      if (viewerDid === undefined) {
        return [];
      }
      rawTuples = this.#store.scanUserPartition(
        schema.relationId,
        viewerDid,
        counters,
      );
    } else {
      rawTuples = this.#store.scanRelation(schema.relationId, {
        ...(options.afterPrimaryKey !== undefined
          ? { afterPrimaryKey: options.afterPrimaryKey }
          : {}),
        ...(options.limit !== undefined ? { limit: options.limit } : {}),
        ...(options.includeUserPartitionDid !== undefined
          ? { includeUserPartitionDid: options.includeUserPartitionDid }
          : {}),
        ...(counters !== undefined ? { counters } : {}),
      });
    }

    const out: ProjectedRelationTuple[] = [];
    for (const tuple of rawTuples) {
      if (
        options.afterPrimaryKey !== undefined &&
        tuple.primaryKey <= options.afterPrimaryKey
      ) {
        continue;
      }
      const projected = this.#projectTupleForViewer(schema, tuple, options);
      if (projected !== undefined) {
        out.push(projected);
        if (options.limit !== undefined && out.length >= options.limit) {
          break;
        }
      }
    }
    return out;
  }

  /**
   * Returns the kernel-attested `authored-by` principal DID for `(relationName,
   * primaryKey)` (or for a specific `slotId` when provided), or `undefined`.
   */
  authoredPrincipalOf(
    relationName: string,
    primaryKey: string,
    slotId?: SlotId,
  ): string | undefined {
    const schema = this.#requireRelationSchema(relationName);
    const tuple = this.#lookupTupleAnyActor(schema, primaryKey);
    if (tuple === undefined) {
      return undefined;
    }
    const integId = slotId !== undefined
      ? (tuple.slots[slotId]?.integId ?? EMPTY_INTEG_ID)
      : tuple.header.derivedIntegId;
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      integId,
      "authored-by",
    ) ?? (slotId === undefined ? tuple.issuerDid : undefined);
  }

  /**
   * Returns the kernel-attested `represents-principal` DID for `(relationName,
   * primaryKey)` from `cfcEngine.integTable`, or `undefined`.
   */
  representedPrincipalOf(
    relationName: string,
    primaryKey: string,
  ): string | undefined {
    const schema = this.#requireRelationSchema(relationName);
    const tuple = this.#lookupTupleAnyActor(schema, primaryKey);
    if (tuple === undefined) {
      return undefined;
    }
    return this.#representedPrincipalOfTuple(schema, tuple);
  }

  /** Acquires a `"Maintained"` incremental subscription lease on `viewName`. */
  acquireViewLease(viewName: string, counters?: WorkCounters): void {
    this.#ivmEngine.acquireLease(viewName, counters);
  }

  /** Releases a subscription lease on `viewName`, parking it at refcount `0`. */
  releaseViewLease(viewName: string): void {
    this.#ivmEngine.releaseLease(viewName);
  }

  /** Flushes optional `mat` checkpoints and parks the SQLite handle `COLD`. */
  parkCold(): void {
    this.#ivmEngine.evictToCold({ saveCheckpoints: true });
    this.#store.parkCold();
  }

  /** Wakes the runtime's SQLite store from `COLD` zero-FD state. */
  wakeFromCold(): void {
    this.#store.wakeFromCold();
  }

  /** Permanently closes the underlying `SqliteTupleStore` handle. */
  close(): void {
    this.#store.close();
  }

  /**
   * Helper for constructor and `dispatchHandler()`, which maps declarative
   * `ConfClassId`s onto interned runtime IDs.
   */
  #resolveConfId(declId: ConfClassId): ConfClassId {
    if (declId === PUBLIC_CONF_ID) {
      return PUBLIC_CONF_ID;
    }
    const mapped = this.#confIdMap.get(declId);
    if (mapped !== undefined) {
      return mapped;
    }
    while (this.#cfcEngine.confInterner.size <= declId) {
      const nextSlot = this.#cfcEngine.confInterner.size;
      const minted = this.#cfcEngine.confInterner.intern([
        `cfc-bundle-conf:${nextSlot}`,
      ]);
      this.#confIdMap.set(nextSlot, minted);
    }
    return this.#confIdMap.get(declId) ?? declId;
  }

  /**
   * Helper for constructor, which remaps declarative `ConfClassId`s on a
   * `RelationSchema`.
   */
  #remapSchemaConfIds(schema: RelationSchema): RelationSchema {
    const sharedMax = this.#resolveConfId(
      schema.sharedPartitionMaxExistenceConfId,
    );
    const declaredRowConf = schema.declaredConfId !== undefined
      ? this.#resolveConfId(schema.declaredConfId)
      : undefined;
    const columns: ColumnDescriptor[] = schema.columns.map((col) =>
      col.declaredConfId !== undefined
        ? { ...col, declaredConfId: this.#resolveConfId(col.declaredConfId) }
        : col
    );
    return {
      ...schema,
      ...(declaredRowConf !== undefined
        ? { declaredConfId: declaredRowConf }
        : {}),
      sharedPartitionMaxExistenceConfId: sharedMax,
      columns,
    };
  }

  /**
   * Helper for constructor and `dispatchHandler()`, which remaps declarative
   * `ConfClassId`s inside `TypedSsaFunction` instructions.
   */
  #remapFunctionConfIds(func: TypedSsaFunction): TypedSsaFunction {
    let changed = false;
    const remapped = func.instructions.map((inst) => {
      if (
        inst.op === "write_tuple" ||
        inst.op === "delete_tuple" ||
        inst.op === "stage_outbox"
      ) {
        const mapped = this.#resolveConfId(inst.targetMaxConfId);
        if (mapped !== inst.targetMaxConfId) {
          changed = true;
          return { ...inst, targetMaxConfId: mapped };
        }
      } else if (inst.op === "caller_has_clearance") {
        const mapped = this.#resolveConfId(inst.confId);
        if (mapped !== inst.confId) {
          changed = true;
          return { ...inst, confId: mapped };
        }
      }
      return inst;
    });
    return changed ? { ...func, instructions: remapped } : func;
  }

  /**
   * Helper for `seedTuples()` and projected reads, which resolves a
   * `RelationSchema` by symbolic name or numeric ID.
   */
  #requireRelationSchema(nameOrId: string | RelationId): RelationSchema {
    const schema = typeof nameOrId === "number"
      ? this.#relationsById.get(nameOrId)
      : this.#relationsByName.get(nameOrId);
    if (schema === undefined) {
      throw new Error(
        `Unknown relation ${
          String(nameOrId)
        } in PlanBundle ${this.#bundle.patternName}`,
      );
    }
    return schema;
  }

  /** Helper building a standard `ActorContext` at `nowSec`. */
  #makeActorContext(
    viewerPrincipal: string | undefined,
    nowSec: number,
  ): ActorContext {
    return {
      viewerPrincipal,
      trustsFlowPrecisionVerifier: true,
      viewerEpoch: 1,
      policyEpoch: this.#ivmEngine.policyEpoch,
      grantEpoch: 1,
      nowSec,
    };
  }

  /** Helper building a viewer's display `BoundaryProfile` with extra clearances. */
  #buildDisplayBoundary(
    viewerPrincipal: string | undefined,
    clearanceAtoms?: readonly string[],
  ): BoundaryProfile {
    const base = this.#cfcEngine.createDisplayBoundaryProfile(viewerPrincipal);
    if (clearanceAtoms === undefined || clearanceAtoms.length === 0) {
      return base;
    }
    const extraConfId = this.#cfcEngine.confInterner.intern(
      clearanceAtoms,
      undefined,
      { boundaryCeilingOnly: true },
    );
    const ceilingConfId = this.#cfcEngine.confInterner.joinConf(
      base.ceilingConfId ?? PUBLIC_CONF_ID,
      extraConfId,
    );
    return {
      ...base,
      boundaryProfileId: `${base.boundaryProfileId}:clearance:${ceilingConfId}`,
      ceilingConfId,
    };
  }

  /**
   * Helper for `dispatchHandler()` and `queryView()`, which computes the sorted
   * list of `ConfClassId`s cleared for `(principalDid, clearanceAtoms)`.
   */
  #computeClearedBundleConfIds(
    principalDid: string | undefined,
    clearanceAtoms: readonly string[] | undefined,
    nowSec: number,
    counters?: WorkCounters,
    actorContextOverride?: ActorContext,
    boundaryOverride?: BoundaryProfile,
  ): readonly ConfClassId[] {
    const actorContext = actorContextOverride ??
      this.#makeActorContext(principalDid, nowSec);
    const displayBoundary = boundaryOverride ??
      this.#buildDisplayBoundary(principalDid, clearanceAtoms);
    const dataClasses = this.#cfcEngine.confInterner.dataClassIds;
    const permittedActual = new Set<ConfClassId>([PUBLIC_CONF_ID]);

    for (const actualId of dataClasses) {
      if (actualId === PUBLIC_CONF_ID) continue;
      const verdict = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: actualId,
          derivedIntegId: EMPTY_INTEG_ID,
          boundary: displayBoundary,
          actorContext,
        },
        counters,
      );
      if (verdict.permitted) {
        permittedActual.add(actualId);
      }
    }

    const cleared = new Set<ConfClassId>(permittedActual);
    const confCount = this.#cfcEngine.confInterner.size;
    for (const [declId, actualId] of this.#confIdMap) {
      if (declId <= PUBLIC_CONF_ID) continue;
      if (
        permittedActual.has(actualId) &&
        (declId >= confCount || permittedActual.has(declId))
      ) {
        cleared.add(declId);
      }
    }

    return [...cleared].sort((a, b) => a - b);
  }

  /**
   * Helper for `dispatchHandler()`, which executes `<TrustedSurface>` chrome
   * rendering attestation and `< 50 µs` server live witness cone verification.
   */
  #verifyTrustedGesture(
    spec: NonNullable<HandlerManifest["trustedSurface"]>,
    actorDid: string,
    nowSec: number,
    override: TrustedGestureOverride | undefined,
    counters: WorkCounters,
  ): Readonly<Record<string, ScalarValue>> {
    if (override?.bypassTrustedSurface === true) {
      throw new TrustedSurfacePolicyError(
        `Unreviewed write refused: ${spec.surfaceId}/${spec.actionId} requires a <TrustedSurface> attestation`,
      );
    }
    if (!this.#trustedSurfacesById.has(spec.surfaceId)) {
      throw new TrustedSurfacePolicyError(
        `Surface ${spec.surfaceId} is not registered as trusted in PlanBundle ${this.#bundle.patternName}`,
      );
    }
    const actualSurfaceId = override?.surfaceId ?? spec.surfaceId;
    const actualActionId = override?.actionId ?? spec.actionId;
    if (
      actualSurfaceId !== spec.surfaceId ||
      actualActionId !== spec.actionId
    ) {
      throw new TrustedSurfacePolicyError(
        `TrustedSurface mismatch: expected ${spec.surfaceId}/${spec.actionId}, received ${actualSurfaceId}/${actualActionId}`,
      );
    }

    const gestureTimeSec = override?.gestureTimeSec ?? nowSec;
    const attestation = this.#hostChrome.renderAndAttest({
      planHash: override?.planHash ?? this.#bundle.planHash,
      surfaceId: actualSurfaceId,
      sourceState: override?.sourceState ?? "confirmed",
      guardScope: override?.guardScope ?? "space",
      containsIframe: override?.containsIframe ?? false,
      visualState: {
        chromeMode: override?.visualState?.chromeMode ?? "inline-action",
        isTrusted: override?.visualState?.isTrusted ?? true,
        dwellMs: override?.visualState?.dwellMs ?? 420,
        opacity: override?.visualState?.opacity ?? 1,
        hasAncestorTransformOrFilter:
          override?.visualState?.hasAncestorTransformOrFilter ?? false,
        boundingRectStationary: override?.visualState?.boundingRectStationary ??
          true,
        ...(override?.visualState?.isTopLayerDialog !== undefined
          ? { isTopLayerDialog: override.visualState.isTopLayerDialog }
          : {}),
      },
      renderSeq: override?.renderSeq ?? this.#store.headSeq(),
      gestureTimeSec,
      actorDid,
      policyEpoch: this.#ivmEngine.policyEpoch,
      grantEpoch: 1,
      gestureNonce: override?.gestureNonce ??
        `nonce:${this.#spaceDid}:${++this
          .#nonceCounter}:${this.#store.allocateEventNonce()}`,
      disclosedSlots: override?.disclosedSlots ?? [],
    });

    const verified = this.#surfaceVerifier.verifyGestureAtHead({
      attestation,
      store: this.#store,
      commitTimeSec: nowSec,
      livePolicyEpoch: this.#ivmEngine.policyEpoch,
      liveGrantEpoch: 1,
      endorsedPlanHashes: new Set([this.#bundle.planHash]),
      counters,
    });
    return verified.verifiedBoundArgs;
  }

  /**
   * Helper for `dispatchHandler()`, which interns the caller's `IntegRecordId`
   * and enforces `manifest.requiredIntegFloor`.
   */
  #buildAndVerifyCallerIntegrity(
    manifest: HandlerManifest,
    callerDid: string,
    callerIntegAtoms: readonly string[] | undefined,
  ): IntegRecordId {
    const hereditary: CfcAtom[] = [...(callerIntegAtoms ?? [])];
    const callerIntegId = this.#cfcEngine.integTable.internRecord({
      ...(hereditary.length > 0 ? { hereditary } : {}),
      valueBound: [authoredByAtom(callerDid)],
    });

    if (
      manifest.requiredIntegFloor !== undefined &&
      manifest.requiredIntegFloor.length > 0
    ) {
      const ok = this.#cfcEngine.integTable.satisfiesRequiredFloor(
        callerIntegId,
        manifest.requiredIntegFloor,
      );
      if (!ok) {
        throw new Error(
          `CFC_INTEGRITY_FLOOR_UNMET: caller ${callerDid} does not satisfy requiredIntegFloor [${
            manifest.requiredIntegFloor.join(", ")
          }] for handler ${manifest.name}`,
        );
      }
    }

    return callerIntegId;
  }

  /** Helper interning `authored-by` (and optional `represents-principal`). */
  #internWriterInteg(
    principalDid: string,
    extraHereditary: readonly string[] | undefined,
    includeRepresents: boolean,
  ): IntegRecordId {
    const valueBound: CfcAtom[] = includeRepresents
      ? [representsPrincipalAtom(principalDid), authoredByAtom(principalDid)]
      : [authoredByAtom(principalDid)];
    return this.#cfcEngine.integTable.internRecord({
      ...(extraHereditary !== undefined && extraHereditary.length > 0
        ? { hereditary: extraHereditary }
        : {}),
      valueBound,
    });
  }

  /**
   * Helper for `dispatchHandler()`, which binds `HandlerManifest.params` into
   * positional `VmSidecarValue[]` while enforcing unforgeable system bindings.
   */
  #bindHandlerArgs(
    manifest: HandlerManifest,
    callerDid: string,
    callerIntegId: IntegRecordId,
    nowMs: number,
    tzOffsetMin: number,
    eventId: string,
    rawArgs: Readonly<Record<string, ScalarValue>>,
    verifiedBoundArgs: Readonly<Record<string, ScalarValue>>,
  ): readonly VmSidecarValue[] {
    const out: VmSidecarValue[] = [];
    for (const param of manifest.params) {
      if (param.systemBinding !== undefined) {
        out.push({
          confId: PUBLIC_CONF_ID,
          integId: callerIntegId,
          value: this.#resolveSystemBinding(
            param,
            callerDid,
            callerIntegId,
            nowMs,
            tzOffsetMin,
            eventId,
          ),
        });
        continue;
      }

      const candidate = Object.hasOwn(verifiedBoundArgs, param.name)
        ? verifiedBoundArgs[param.name]
        : Object.hasOwn(rawArgs, param.name)
        ? rawArgs[param.name]
        : param.name === manifest.ownerKeyParam
        ? callerDid
        : undefined;

      if (param.optional && (candidate === undefined || candidate === null)) {
        out.push({
          confId: PUBLIC_CONF_ID,
          integId: callerIntegId,
          value: null,
        });
        continue;
      }

      if (candidate === undefined) {
        throw new Error(
          `Missing required argument ${param.name} for handler ${manifest.name}`,
        );
      }

      const coerced = coerceScalarForKind(candidate, param.kind);
      const argConfId = isCapabilityRef(coerced)
        ? coerced.linkConfId
        : PUBLIC_CONF_ID;
      out.push({
        confId: argConfId,
        integId: callerIntegId,
        value: coerced,
      });
    }
    return out;
  }

  /**
   * Helper for `queryView()`, which binds `ViewManifest.params` into positional
   * `ViewPullOptions["kernelArgs"]`.
   */
  #bindViewParams(
    viewManifest: ViewManifest,
    viewerPrincipal: string | undefined,
    nowMs: number,
    tzOffsetMin: number,
    rawParams: Readonly<Record<string, ScalarValue>> | undefined,
  ): ViewPullOptions["kernelArgs"] {
    const paramSpecs = viewManifest.params;
    if (paramSpecs === undefined || paramSpecs.length === 0) {
      return undefined;
    }

    const viewerDid = viewerPrincipal ?? "";
    const out: {
      readonly confId?: ConfClassId;
      readonly integId?: IntegRecordId;
      readonly value: ScalarValue;
    }[] = [];

    for (const param of paramSpecs) {
      if (param.systemBinding !== undefined) {
        out.push({
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          value: this.#resolveSystemBinding(
            param,
            viewerDid,
            EMPTY_INTEG_ID,
            nowMs,
            tzOffsetMin,
            `view:${viewManifest.name}`,
          ),
        });
        continue;
      }

      const candidate = rawParams !== undefined &&
          Object.hasOwn(rawParams, param.name)
        ? rawParams[param.name]
        : undefined;

      if (param.optional && (candidate === undefined || candidate === null)) {
        out.push({
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          value: null,
        });
        continue;
      }

      if (candidate === undefined) {
        throw new Error(
          `Missing required parameter ${param.name} for view ${viewManifest.name}`,
        );
      }

      const coerced = coerceScalarForKind(candidate, param.kind);
      out.push({
        confId: isCapabilityRef(coerced) ? coerced.linkConfId : PUBLIC_CONF_ID,
        integId: isCapabilityRef(coerced)
          ? coerced.linkIntegId
          : EMPTY_INTEG_ID,
        value: coerced,
      });
    }

    return out;
  }

  /** Helper computing an unforgeable kernel `systemBinding` value. */
  #resolveSystemBinding(
    param: HandlerParamDescriptor,
    principalDid: string,
    principalIntegId: IntegRecordId,
    nowMs: number,
    tzOffsetMin: number,
    eventId: string,
  ): ScalarValue {
    switch (param.systemBinding) {
      case "callerDid":
      case "viewerDid":
        return principalDid;
      case "callerCap":
        return {
          kind: "cap",
          right: capRightForSsaType(param.kind),
          handleId: principalDid,
          targetSpaceDid: this.#spaceDid,
          linkConfId: PUBLIC_CONF_ID,
          linkIntegId: principalIntegId,
        };
      case "spaceDid":
        return this.#spaceDid;
      case "nowMs":
        return param.kind === "f64"
          ? nowMs
          : param.kind === "utf8"
          ? String(nowMs)
          : BigInt(nowMs);
      case "nowNsec":
        return BigInt(nowMs) * 1_000_000n;
      case "nowIso":
        return new Date(nowMs).toISOString();
      case "tzOffsetMin":
        return param.kind === "f64"
          ? tzOffsetMin
          : param.kind === "utf8"
          ? String(tzOffsetMin)
          : BigInt(tzOffsetMin);
      case "eventId":
        return eventId;
      case undefined:
        return null;
    }
  }

  /**
   * Helper for cross-space `wish` imports, which evaluates a companion space's
   * view under `(viewerDid, viewerClearanceAtoms)` and projects cleared rows
   * into `StoredTuple`s conforming to `schema`.
   */
  #fetchForeignRelationTuples(
    schema: RelationSchema,
    viewerDid: string | undefined,
    viewerClearanceAtoms: readonly string[] | undefined,
    nowMs: number,
    counters?: WorkCounters,
    lookupKey?: string,
  ): readonly StoredTuple[] {
    if (schema.foreignSource === undefined) {
      return [];
    }
    const companion = this.#companionSpaces[schema.foreignSource.spaceAlias];
    if (companion === undefined) {
      return [];
    }

    const res = companion.queryView(schema.foreignSource.viewName, {
      viewerDid,
      viewerClearanceAtoms,
      ...(lookupKey !== undefined ? { lookupKey } : {}),
      verifyOwnerSlotIntegrity: true,
      rowMode: "cleared",
      nowMs,
      counters,
    });
    if (res.status !== "ok") {
      return [];
    }

    const companionView = companion.bundle.views?.find(
      (v) => v.name === schema.foreignSource!.viewName,
    );
    const companionBaseRel = companionView !== undefined
      ? companion.bundle.relations.find(
        (r) => r.relationId === companionView.baseRelationId,
      )
      : companion.bundle.relations[0];

    const pkUid = schema.primaryKeyFieldUids[0];
    const pkCol =
      (pkUid !== undefined
        ? schema.columns.find((c) => c.fieldUid === pkUid)
        : undefined) ?? schema.columns[0];

    const confInterner = this.#cfcEngine.confInterner;
    const out: StoredTuple[] = [];

    for (let rowIdx = 0; rowIdx < res.rows.length; rowIdx++) {
      const viewRow = res.rows[rowIdx];
      const record = res.records[rowIdx] ?? {};

      const mappedConfId = viewRow.confId === PUBLIC_CONF_ID
        ? PUBLIC_CONF_ID
        : confInterner.intern(
          companion.cfcEngine.confInterner.clausesOf(viewRow.confId),
          counters,
        );

      const values: ScalarValue[] = [];
      for (const col of schema.columns) {
        let val: ScalarValue;
        if (Object.hasOwn(record, col.name)) {
          val = record[col.name];
        } else if (col.slotId < viewRow.values.length) {
          val = viewRow.values[col.slotId];
        } else {
          val = col.defaultValue ?? null;
        }
        if (
          col.kind === "i64" &&
          typeof val === "number" &&
          Number.isInteger(val)
        ) {
          val = BigInt(val);
        }
        values.push(val);
      }

      const rawPkVal = pkCol !== undefined ? values[pkCol.slotId] : undefined;
      const extractedPk = extractPrincipalDid(rawPkVal) ??
        (rawPkVal !== null && rawPkVal !== undefined
          ? String(rawPkVal)
          : undefined);
      const tuplePk = lookupKey !== undefined &&
          (extractedPk === lookupKey ||
            viewRow.primaryKey === lookupKey ||
            viewRow.primaryKey.startsWith(`${lookupKey}\0`))
        ? lookupKey
        : extractedPk !== undefined && extractedPk.length > 0
        ? extractedPk
        : viewRow.primaryKey;

      const representedDid = readPrincipalClaimFromInteg(
        companion.cfcEngine.integTable,
        viewRow.integId,
        "represents-principal",
      ) ??
        (companionBaseRel !== undefined
          ? (companion.representedPrincipalOf(companionBaseRel.name, tuplePk) ??
            (viewRow.primaryKey !== tuplePk
              ? companion.representedPrincipalOf(
                companionBaseRel.name,
                viewRow.primaryKey,
              )
              : undefined))
          : undefined);

      const authoredDid = readPrincipalClaimFromInteg(
        companion.cfcEngine.integTable,
        viewRow.integId,
        "authored-by",
      ) ??
        (companionBaseRel !== undefined
          ? (companion.authoredPrincipalOf(companionBaseRel.name, tuplePk) ??
            (viewRow.primaryKey !== tuplePk
              ? companion.authoredPrincipalOf(
                companionBaseRel.name,
                viewRow.primaryKey,
              )
              : undefined))
          : undefined);

      const issuerDid = representedDid ?? authoredDid;
      const mappedIntegId = issuerDid !== undefined
        ? this.#internWriterInteg(
          issuerDid,
          undefined,
          representedDid !== undefined,
        )
        : EMPTY_INTEG_ID;

      let linkCarriedConfId = PUBLIC_CONF_ID;
      const slots: TupleSlotMeta[] = [];
      for (const col of schema.columns) {
        const slotVal = values[col.slotId];
        const slotConf = confInterner.joinConf(
          mappedConfId,
          col.declaredConfId ?? PUBLIC_CONF_ID,
          counters,
        );
        if (isCapabilityRef(slotVal)) {
          linkCarriedConfId = confInterner.joinConf(
            linkCarriedConfId,
            slotVal.linkConfId,
            counters,
          );
        }
        slots.push({
          slotId: col.slotId,
          confId: slotConf,
          integId: mappedIntegId,
          lastSlotWriteSeq: viewRow.createdSeq,
        });
      }

      const derivedConfId = confInterner.joinConf(
        mappedConfId,
        linkCarriedConfId,
        counters,
      );
      const header = createRowLabelHeader({
        declaredConfId: mappedConfId,
        declaredIntegId: mappedIntegId,
        derivedConfId,
        derivedIntegId: mappedIntegId,
        shapeConfId: mappedConfId,
        linkCarriedConfId,
      });

      const logicalTuple: Omit<StoredTuple, "encodedBytes"> = {
        relationId: schema.relationId,
        descriptorId: schema.descriptorId,
        primaryKey: tuplePk,
        createdSeq: viewRow.createdSeq,
        opIdx: viewRow.opIdx,
        updatedSeq: viewRow.createdSeq,
        header,
        slots,
        values,
        ...(issuerDid !== undefined ? { issuerDid } : {}),
        writerPlanHash: companion.planHash,
      };

      out.push({
        ...logicalTuple,
        encodedBytes: encodeBinaryTuple(logicalTuple, schema.columns),
      });
    }

    return out;
  }

  /**
   * Helper for `.wasm` `tupleResolver`, which ensures `tuple.issuerDid` and its
   * `CFT1` binary header carry the kernel-attested `authored-by` principal DID.
   */
  #hydrateTupleIssuerDid(
    schema: RelationSchema | undefined,
    tuple: StoredTuple,
  ): StoredTuple {
    if (tuple.issuerDid !== undefined && tuple.issuerDid.length > 0) {
      return tuple;
    }
    const derivedAuthor = this.#authoredPrincipalOfTuple(tuple);
    if (derivedAuthor === undefined || derivedAuthor.length === 0) {
      return tuple;
    }
    const withIssuer: Omit<StoredTuple, "encodedBytes"> = {
      relationId: tuple.relationId,
      descriptorId: tuple.descriptorId,
      primaryKey: tuple.primaryKey,
      createdSeq: tuple.createdSeq,
      opIdx: tuple.opIdx,
      updatedSeq: tuple.updatedSeq,
      header: tuple.header,
      slots: tuple.slots,
      values: tuple.values,
      issuerDid: derivedAuthor,
      ...(tuple.writerPlanHash !== undefined
        ? { writerPlanHash: tuple.writerPlanHash }
        : {}),
    };
    return {
      ...withIssuer,
      encodedBytes: encodeBinaryTuple(withIssuer, schema?.columns),
    };
  }

  /**
   * Helper for `dispatchHandler()`, which performs `O(1)` point-read resolution
   * across `foreignSource`, the shared space partition, and `actorDid`'s
   * isolated `.uhot` partition when applicable.
   */
  #resolveTupleForActor(
    relationId: RelationId,
    primaryKey: string,
    actorDid: string | undefined,
    counters?: WorkCounters,
    actorClearanceAtoms?: readonly string[],
    nowMs?: number,
  ): StoredTuple | undefined {
    const schema = this.#relationsById.get(relationId);
    if (schema?.foreignSource !== undefined) {
      return this.#fetchForeignRelationTuples(
        schema,
        actorDid,
        actorClearanceAtoms,
        nowMs ?? this.#nowMs,
        counters,
        primaryKey,
      )[0];
    }
    if (schema?.recipientPrincipalSlot !== undefined) {
      if (actorDid === undefined) {
        return undefined;
      }
      const userTuple = this.#store.getTuple(relationId, primaryKey, {
        userPartitionDid: actorDid,
        counters,
      });
      if (userTuple === undefined) {
        return undefined;
      }
      this.#ensureTupleLabelsHydrated(schema, userTuple);
      return this.#hydrateTupleIssuerDid(schema, userTuple);
    }
    const shared = this.#store.getTuple(relationId, primaryKey, { counters });
    if (shared !== undefined) {
      if (schema !== undefined) {
        this.#ensureTupleLabelsHydrated(schema, shared);
      }
      return this.#hydrateTupleIssuerDid(schema, shared);
    }
    if (actorDid === undefined) {
      return undefined;
    }
    const fallback = this.#store.getTuple(relationId, primaryKey, {
      userPartitionDid: actorDid,
      counters,
    });
    if (fallback === undefined) {
      return undefined;
    }
    if (schema !== undefined) {
      this.#ensureTupleLabelsHydrated(schema, fallback);
    }
    return this.#hydrateTupleIssuerDid(schema, fallback);
  }

  /**
   * Helper for `.wasm` `relationKeysResolver`, which enumerates primary keys
   * matching `prefix` in UTF-8 order while filtering out any rows for which
   * `actorDid` lacks display clearance.
   */
  #resolveRelationKeysForActor(
    relationId: RelationId,
    prefix: string,
    limit: number,
    actorDid: string | undefined,
    actorClearanceAtoms: readonly string[] | undefined,
    nowMs: number,
    counters: WorkCounters,
  ): VmRelationKeyScanResult {
    const schema = this.#relationsById.get(relationId);
    if (schema === undefined) {
      return { keys: [] };
    }

    const seeksBefore = counters.indexSeeks;
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;

    if (schema.foreignSource !== undefined) {
      const foreignTuples = this.#fetchForeignRelationTuples(
        schema,
        actorDid,
        actorClearanceAtoms,
        nowMs,
        counters,
      );
      if (counters.indexSeeks === seeksBefore) {
        counters.indexSeeks += 1;
      }
      if (limit <= 0) {
        return { keys: [], confId: PUBLIC_CONF_ID, integId: EMPTY_INTEG_ID };
      }
      const matched = foreignTuples
        .filter((t) => t.primaryKey.startsWith(prefix))
        .sort((a, b) => utf8Compare(a.primaryKey, b.primaryKey));

      const keys: string[] = [];
      let joinedConf = PUBLIC_CONF_ID;
      let metInteg: IntegRecordId | undefined;
      for (const tuple of matched) {
        if (keys.length >= limit) break;
        if (
          keys.length > 0 &&
          keys[keys.length - 1] === tuple.primaryKey
        ) {
          continue;
        }
        keys.push(tuple.primaryKey);
        joinedConf = confInterner.joinConf(
          joinedConf,
          tuple.header.derivedConfId,
          counters,
        );
        metInteg = metInteg === undefined
          ? tuple.header.derivedIntegId
          : integTable.meetBranchPc(metInteg, tuple.header.derivedIntegId);
      }
      return {
        keys,
        confId: joinedConf,
        integId: metInteg ?? EMPTY_INTEG_ID,
      };
    }

    let candidates: readonly StoredTuple[];
    if (schema.recipientPrincipalSlot !== undefined) {
      if (actorDid === undefined) {
        candidates = [];
      } else {
        candidates = this.#store.scanUserPartition(
          relationId,
          actorDid,
          counters,
        );
      }
    } else {
      const includeUserDid = actorDid !== undefined &&
          this.#store.userHeadSeq(actorDid) > 0
        ? actorDid
        : undefined;
      candidates = this.#store.scanRelation(relationId, {
        ...(includeUserDid !== undefined
          ? { includeUserPartitionDid: includeUserDid }
          : {}),
        counters,
      });
    }

    if (counters.indexSeeks === seeksBefore) {
      counters.indexSeeks += 1;
    }
    if (limit <= 0) {
      return { keys: [], confId: PUBLIC_CONF_ID, integId: EMPTY_INTEG_ID };
    }

    const sortedCandidates = [...candidates].sort((a, b) =>
      utf8Compare(a.primaryKey, b.primaryKey)
    );
    const readOptions: ProjectedReadOptions = {
      viewerDid: actorDid,
      viewerClearanceAtoms: actorClearanceAtoms,
      nowMs,
      counters,
    };

    const keys: string[] = [];
    let joinedConf = PUBLIC_CONF_ID;
    let metInteg: IntegRecordId | undefined;

    for (const tuple of sortedCandidates) {
      if (keys.length >= limit) break;
      if (!tuple.primaryKey.startsWith(prefix)) continue;
      if (
        this.#projectTupleForViewer(schema, tuple, readOptions) === undefined
      ) {
        continue;
      }
      keys.push(tuple.primaryKey);
      const existenceConf = confInterner.joinConf(
        tuple.header.declaredConfId,
        confInterner.joinConf(
          tuple.header.shapeConfId,
          tuple.header.linkCarriedConfId,
          counters,
        ),
        counters,
      );
      const rowConf = confInterner.joinConf(
        existenceConf,
        tuple.header.derivedConfId,
        counters,
      );
      joinedConf = confInterner.joinConf(joinedConf, rowConf, counters);
      metInteg = metInteg === undefined
        ? tuple.header.derivedIntegId
        : integTable.meetBranchPc(metInteg, tuple.header.derivedIntegId);
    }

    return {
      keys,
      confId: joinedConf,
      integId: metInteg ?? EMPTY_INTEG_ID,
    };
  }

  /** Helper reading a tuple from foreign, shared, or key-derived user storage. */
  #lookupTupleAnyActor(
    schema: RelationSchema,
    primaryKey: string,
  ): StoredTuple | undefined {
    if (schema.foreignSource !== undefined) {
      return this.#fetchForeignRelationTuples(
        schema,
        undefined,
        undefined,
        this.#nowMs,
        undefined,
        primaryKey,
      )[0];
    }
    const shared = this.#store.getTuple(schema.relationId, primaryKey);
    if (shared !== undefined) {
      return shared;
    }
    if (primaryKey.startsWith("did:")) {
      return this.#store.getTuple(schema.relationId, primaryKey, {
        userPartitionDid: primaryKey,
      });
    }
    return undefined;
  }

  /** Helper deciding target storage partition for a written tuple. */
  #routeWritePartition(
    schema: RelationSchema,
    tuple: StoredTuple,
    callerDid: string,
    nowSec: number,
    counters: WorkCounters,
  ): CommitWaveInput["partition"] {
    if (schema.recipientPrincipalSlot !== undefined) {
      const rawRecipient = tuple.values[schema.recipientPrincipalSlot];
      const recipientDid = extractPrincipalDid(rawRecipient);
      if (recipientDid === undefined) {
        throw new Error(
          `Missing recipient principal DID in slot ${schema.recipientPrincipalSlot} of relation ${schema.name}`,
        );
      }
      return { kind: "user", ownerDid: recipientDid };
    }
    const existenceConfId = this.#cfcEngine.confInterner.joinConf(
      tuple.header.declaredConfId,
      tuple.header.shapeConfId,
      counters,
    );
    if (
      !this.#cfcEngine.confInterner.canFlowStructural(
        existenceConfId,
        schema.sharedPartitionMaxExistenceConfId,
        nowSec,
        counters,
      )
    ) {
      return { kind: "user", ownerDid: callerDid };
    }
    return { kind: "space" };
  }

  /**
   * Helper exporting memoized `VmLatticeConfig` (`confJoins`, `confFlows`, and
   * non-empty `integMeets` via inverted atom index) for `.wasm` execution.
   */
  #exportVmLattice(nowSec: number, counters?: WorkCounters): VmLatticeConfig {
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const dataClasses = confInterner.dataClassIds;
    const dataConfCount = dataClasses.length;
    const integCount = integTable.recordCount;

    if (
      this.#cachedLattice !== undefined &&
      this.#cachedLattice.confCount === dataConfCount &&
      this.#cachedLattice.integCount === integCount &&
      this.#cachedLattice.nowSec === nowSec
    ) {
      return this.#cachedLattice.config;
    }

    // Close `dataClassIds` under `joinConf` without touching viewer boundary ceilings.
    const closedSet = new Set<ConfClassId>(dataClasses);
    const closedList = [...dataClasses];
    for (let i = 0; i < closedList.length; i++) {
      if (closedList[i] === PUBLIC_CONF_ID) continue;
      for (let j = 0; j < i; j++) {
        if (closedList[j] === PUBLIC_CONF_ID) continue;
        const joined = confInterner.joinConf(
          closedList[i],
          closedList[j],
          counters,
        );
        if (!closedSet.has(joined)) {
          closedSet.add(joined);
          closedList.push(joined);
        }
      }
    }

    const confJoins: [ConfClassId, ConfClassId, ConfClassId][] = [];
    const confFlows: [ConfClassId, ConfClassId, boolean][] = [];
    for (let i = 0; i < closedList.length; i++) {
      const a = closedList[i];
      if (a === PUBLIC_CONF_ID) continue;
      for (let j = i + 1; j < closedList.length; j++) {
        const b = closedList[j];
        if (b === PUBLIC_CONF_ID) continue;
        confJoins.push([a, b, confInterner.joinConf(a, b, counters)]);
      }
      for (const dst of closedList) {
        if (a === dst) continue;
        confFlows.push([
          a,
          dst,
          confInterner.canFlowStructural(a, dst, nowSec, counters),
        ]);
      }
    }

    // Inverted atom->recordIds index computes all non-zero meets in O(atoms).
    const recordsByAtom = new Map<number, IntegRecordId[]>();
    for (let id = 1; id < integCount; id++) {
      const rec = integTable.recordOf(id);
      const addSlice = (slice: Uint32Array): void => {
        for (let i = 0; i < slice.length; i++) {
          const atomId = slice[i];
          let bucket = recordsByAtom.get(atomId);
          if (bucket === undefined) {
            bucket = [];
            recordsByAtom.set(atomId, bucket);
          }
          bucket.push(id);
        }
      };
      addSlice(rec.hereditary);
      addSlice(rec.valueBound);
      addSlice(rec.provenance);
    }

    const candidatePairs = new Set<string>();
    const integMeets: [IntegRecordId, IntegRecordId, IntegRecordId][] = [];
    for (const bucket of recordsByAtom.values()) {
      for (let i = 0; i < bucket.length; i++) {
        for (let j = i + 1; j < bucket.length; j++) {
          const lo = bucket[i] < bucket[j] ? bucket[i] : bucket[j];
          const hi = bucket[i] < bucket[j] ? bucket[j] : bucket[i];
          if (lo === hi) continue;
          const pairKey = `${lo}:${hi}`;
          if (candidatePairs.has(pairKey)) continue;
          candidatePairs.add(pairKey);
          const met = integTable.meetBranchPc(lo, hi);
          if (met !== EMPTY_INTEG_ID) {
            integMeets.push([lo, hi, met]);
          }
        }
      }
    }

    const config: VmLatticeConfig = { confJoins, confFlows, integMeets };
    this.#cachedLattice = {
      confCount: confInterner.dataClassIds.length,
      integCount,
      nowSec,
      config,
    };
    return config;
  }

  /** Helper reading the `authored-by` principal claim from `tuple`. */
  #authoredPrincipalOfTuple(tuple: StoredTuple): string | undefined {
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      tuple.header.derivedIntegId,
      "authored-by",
    ) ?? tuple.issuerDid;
  }

  /** Helper reading the `represents-principal` claim from `tuple`. */
  #representedPrincipalOfTuple(
    schema: RelationSchema,
    tuple: StoredTuple,
  ): string | undefined {
    const fromHeader = readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      tuple.header.derivedIntegId,
      "represents-principal",
    );
    if (fromHeader !== undefined) {
      return fromHeader;
    }
    if (
      schema.ownerPrincipalSlot !== undefined &&
      schema.ownerPrincipalSlot < tuple.slots.length
    ) {
      return readPrincipalClaimFromInteg(
        this.#cfcEngine.integTable,
        tuple.slots[schema.ownerPrincipalSlot].integId,
        "represents-principal",
      );
    }
    return undefined;
  }

  /**
   * Helper for `queryView()`, which sets any output slot on an
   * `ownerPrincipalSlot` relation whose per-slot `integId` lacks
   * `authored-by(rowOwnerDid)` to `null`.
   */
  #filterRowByOwnerSlotIntegrity(
    baseSchema: RelationSchema,
    outputColumns: readonly ColumnDescriptor[],
    primaryKey: string,
    rowValues: readonly ScalarValue[],
    userPartitionDid: string | undefined,
    counters: WorkCounters,
  ): readonly ScalarValue[] {
    if (baseSchema.ownerPrincipalSlot === undefined) {
      return rowValues;
    }
    const basePk = primaryKey.includes("\0")
      ? primaryKey.slice(0, primaryKey.indexOf("\0"))
      : primaryKey;
    const stored = this.#store.getTuple(baseSchema.relationId, basePk, {
      ...(userPartitionDid !== undefined ? { userPartitionDid } : {}),
      counters,
    });
    if (stored === undefined) {
      return rowValues;
    }
    const ownerVal = stored.values[baseSchema.ownerPrincipalSlot];
    const ownerDid = typeof ownerVal === "string" ? ownerVal : undefined;
    const copy = [...rowValues];

    for (let outIdx = 0; outIdx < outputColumns.length; outIdx++) {
      if (outIdx >= copy.length) break;
      const outCol = outputColumns[outIdx];
      const baseCol = baseSchema.columns.find(
        (c) => c.fieldUid === outCol.fieldUid,
      ) ?? baseSchema.columns.find((c) => c.name === outCol.name);
      if (baseCol === undefined || baseCol.slotId >= stored.slots.length) {
        continue;
      }
      if (baseCol.slotId === baseSchema.ownerPrincipalSlot) {
        continue;
      }
      const slotIntegId = stored.slots[baseCol.slotId].integId;
      const slotAuthor = readPrincipalClaimFromInteg(
        this.#cfcEngine.integTable,
        slotIntegId,
        "authored-by",
      );
      if (ownerDid === undefined || slotAuthor !== ownerDid) {
        copy[outIdx] = null;
      }
    }
    return copy;
  }

  /** Helper checking viewer clearance and projecting one `StoredTuple`. */
  #projectTupleForViewer(
    schema: RelationSchema,
    tuple: StoredTuple,
    options: ProjectedReadOptions,
  ): ProjectedRelationTuple | undefined {
    this.#ensureTupleLabelsHydrated(schema, tuple);
    const nowSec = Math.floor((options.nowMs ?? this.#nowMs) / 1000);
    const actorContext = this.#makeActorContext(options.viewerDid, nowSec);
    const boundary = this.#buildDisplayBoundary(
      options.viewerDid,
      options.viewerClearanceAtoms,
    );
    const confInterner = this.#cfcEngine.confInterner;
    const existenceConf = confInterner.joinConf(
      tuple.header.declaredConfId,
      confInterner.joinConf(
        tuple.header.shapeConfId,
        tuple.header.linkCarriedConfId,
        options.counters,
      ),
      options.counters,
    );
    const rowConf = confInterner.joinConf(
      existenceConf,
      tuple.header.derivedConfId,
      options.counters,
    );
    const rowCheck = this.#cfcEngine.checkBoundary(
      {
        exchangedConfId: rowConf,
        derivedIntegId: tuple.header.derivedIntegId,
        boundary,
        actorContext,
      },
      options.counters,
    );
    if (!rowCheck.permitted) {
      return undefined;
    }

    const ownerDid = schema.ownerPrincipalSlot !== undefined &&
        typeof tuple.values[schema.ownerPrincipalSlot] === "string"
      ? tuple.values[schema.ownerPrincipalSlot]
      : undefined;
    const ownerDidStr = typeof ownerDid === "string" ? ownerDid : undefined;

    const values: ScalarValue[] = [];
    const slots: TupleSlotMeta[] = [];
    const record: Record<string, ScalarValue> = {};

    for (const col of schema.columns) {
      const slotMeta = tuple.slots[col.slotId] ?? {
        slotId: col.slotId,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: tuple.updatedSeq,
      };
      let val = col.slotId < tuple.values.length
        ? tuple.values[col.slotId]
        : (col.defaultValue ?? null);

      if (
        options.verifyOwnerSlotIntegrity === true &&
        schema.ownerPrincipalSlot !== undefined &&
        col.slotId !== schema.ownerPrincipalSlot
      ) {
        const slotAuthor = readPrincipalClaimFromInteg(
          this.#cfcEngine.integTable,
          slotMeta.integId,
          "authored-by",
        );
        if (ownerDidStr === undefined || slotAuthor !== ownerDidStr) {
          val = null;
        }
      }

      slots.push(slotMeta);
      values.push(val);
      record[col.name] = val;
    }

    return {
      relationId: schema.relationId,
      primaryKey: tuple.primaryKey,
      slots,
      values,
      record,
      createdSeq: tuple.createdSeq,
      updatedSeq: tuple.updatedSeq,
    };
  }

  /**
   * Helper ensuring any persisted `ConfClassId` / `IntegRecordId` on `tuple`
   * (including isolated `user_cur` rows after cold reopen) is registered.
   */
  #ensureTupleLabelsHydrated(
    schema: RelationSchema,
    tuple: StoredTuple,
  ): void {
    let maxConfId = Math.max(
      tuple.header.declaredConfId,
      tuple.header.derivedConfId,
      tuple.header.shapeConfId,
      tuple.header.linkCarriedConfId,
    );
    let maxIntegId = Math.max(
      tuple.header.declaredIntegId,
      tuple.header.derivedIntegId,
    );
    for (const s of tuple.slots) {
      if (s.confId > maxConfId) maxConfId = s.confId;
      if (s.integId > maxIntegId) maxIntegId = s.integId;
    }
    while (this.#cfcEngine.confInterner.size <= maxConfId) {
      const nextSlot = this.#cfcEngine.confInterner.size;
      const minted = this.#cfcEngine.confInterner.intern([
        `cfc-hydrated-conf:${nextSlot}`,
      ]);
      this.#confIdMap.set(nextSlot, minted);
    }
    const integTable = this.#cfcEngine.integTable;
    if (integTable.recordCount <= maxIntegId) {
      const ownerVal = schema.ownerPrincipalSlot !== undefined
        ? tuple.values[schema.ownerPrincipalSlot]
        : undefined;
      const fallbackDid = tuple.issuerDid ??
        (typeof ownerVal === "string" ? ownerVal : undefined);
      while (integTable.recordCount <= maxIntegId) {
        const nextId = integTable.recordCount;
        const principalDid = nextId === tuple.header.derivedIntegId &&
            fallbackDid !== undefined && fallbackDid.length > 0
          ? fallbackDid
          : `did:key:hydrated-integ-${nextId}`;
        const atoms: CfcAtom[] = schema.stampRepresentsCaller === true &&
            nextId === tuple.header.derivedIntegId
          ? [
            representsPrincipalAtom(principalDid),
            authoredByAtom(principalDid),
          ]
          : [authoredByAtom(principalDid)];
        integTable.internRecord({ valueBound: atoms });
        if (integTable.recordCount === nextId) {
          integTable.internRecord({
            valueBound: [...atoms, `cfc-hydrated-record:${nextId}`],
          });
        }
      }
    }
  }

  /**
   * Restores any persisted `ConfClassId` and `IntegRecordId` catalog from
   * `this.#store` so dynamically joined labels retain their exact semantics
   * across SQLite restarts.
   */
  #restorePersistedCfcCatalog(): void {
    const blob = this.#store.loadMetadataBlob("cfc_catalog_v1");
    if (blob === undefined || blob.byteLength === 0) {
      return;
    }
    try {
      const parsed = JSON.parse(new TextDecoder().decode(blob)) as {
        readonly conf?: Parameters<
          SplitCfcEngine["confInterner"]["importCatalog"]
        >[0];
        readonly integ?: Parameters<
          SplitCfcEngine["integTable"]["importCatalog"]
        >[0];
      };
      if (parsed.conf !== undefined) {
        this.#cfcEngine.confInterner.importCatalog(parsed.conf);
      }
      if (parsed.integ !== undefined) {
        this.#cfcEngine.integTable.importCatalog(parsed.integ);
      }
      this.#persistedConfSize = this.#cfcEngine.confInterner.size;
      this.#persistedIntegCount = this.#cfcEngine.integTable.recordCount;
    } catch {
      // Ignore malformed legacy metadata blobs and fall back to row hydration.
    }
  }

  /**
   * Persists newly interned `ConfClassId` and `IntegRecordId` definitions into
   * `this.#store` whenever the runtime's label catalog grows.
   */
  #persistCfcCatalogIfNeeded(): void {
    const confSize = this.#cfcEngine.confInterner.size;
    const integCount = this.#cfcEngine.integTable.recordCount;
    if (
      confSize <= this.#persistedConfSize &&
      integCount <= this.#persistedIntegCount
    ) {
      return;
    }
    const payload = new TextEncoder().encode(
      JSON.stringify({
        conf: this.#cfcEngine.confInterner.exportCatalog(),
        integ: this.#cfcEngine.integTable.exportCatalog(),
      }),
    );
    this.#store.saveMetadataBlob("cfc_catalog_v1", payload);
    this.#persistedConfSize = confSize;
    this.#persistedIntegCount = integCount;
  }

  /**
   * Helper re-hydrating persisted `ConfClassId`s and `authored-by` /
   * `represents-principal` `IntegRecordId`s when reopening an existing on-disk
   * SQLite database (`headSeq() > 0`).
   */
  #hydrateFromExistingStore(): void {
    let maxConfId = 0;
    let maxIntegId = 0;
    const claimsByIntegId = new Map<IntegRecordId, HydratedIntegClaim>();

    for (const schema of this.#relationsById.values()) {
      if (schema.foreignSource !== undefined) continue;
      const rows = this.#store.scanRelation(schema.relationId);
      for (const tuple of rows) {
        maxConfId = Math.max(
          maxConfId,
          tuple.header.declaredConfId,
          tuple.header.derivedConfId,
          tuple.header.shapeConfId,
          tuple.header.linkCarriedConfId,
        );
        maxIntegId = Math.max(
          maxIntegId,
          tuple.header.declaredIntegId,
          tuple.header.derivedIntegId,
        );
        for (const s of tuple.slots) {
          if (s.confId > maxConfId) maxConfId = s.confId;
          if (s.integId > maxIntegId) maxIntegId = s.integId;
        }

        const ownerDid = schema.ownerPrincipalSlot !== undefined &&
            typeof tuple.values[schema.ownerPrincipalSlot] === "string"
          ? tuple.values[schema.ownerPrincipalSlot]
          : undefined;
        const primaryPrincipal = tuple.issuerDid ??
          (typeof ownerDid === "string" ? ownerDid : undefined);

        if (
          primaryPrincipal !== undefined &&
          primaryPrincipal.length > 0 &&
          tuple.header.derivedIntegId !== EMPTY_INTEG_ID
        ) {
          const prev = claimsByIntegId.get(tuple.header.derivedIntegId);
          claimsByIntegId.set(tuple.header.derivedIntegId, {
            principalDid: prev?.principalDid ?? primaryPrincipal,
            represents: (prev?.represents ?? false) ||
              schema.stampRepresentsCaller === true,
          });
        }
      }
    }

    while (this.#cfcEngine.confInterner.size <= maxConfId) {
      const nextSlot = this.#cfcEngine.confInterner.size;
      const minted = this.#cfcEngine.confInterner.intern([
        `cfc-hydrated-conf:${nextSlot}`,
      ]);
      this.#confIdMap.set(nextSlot, minted);
    }

    const integTable = this.#cfcEngine.integTable;
    while (integTable.recordCount <= maxIntegId) {
      const nextId = integTable.recordCount;
      const claim = claimsByIntegId.get(nextId);
      const principalDid = claim?.principalDid ??
        `did:key:hydrated-integ-${nextId}`;
      const baseAtoms: CfcAtom[] = claim?.represents === true
        ? [representsPrincipalAtom(principalDid), authoredByAtom(principalDid)]
        : [authoredByAtom(principalDid)];
      integTable.internRecord({ valueBound: baseAtoms });
      if (integTable.recordCount === nextId) {
        integTable.internRecord({
          valueBound: [...baseAtoms, `cfc-hydrated-record:${nextId}`],
        });
      }
    }
  }

  //
  // Static members
  //

  /**
   * Verifies `options.bundle` fail-closed (compile error diagnostics,
   * `strictWasmIsolation` `legacyNodes` check, and Rust `.wasm` `PlanVerifier`
   * across every `TypedSsaFunction`) and instantiates a `PlanBundleRuntime`.
   */
  static async create(
    options: PlanBundleRuntimeOptions,
  ): Promise<PlanBundleRuntime> {
    const { bundle } = options;

    // 1. Fail-closed diagnostic error gate.
    const errorDiags = bundle.diagnostics.filter((d) => d.severity === "error");
    if (errorDiags.length > 0) {
      const summary = errorDiags
        .map((d) => `${d.code} (${d.file}:${d.line}): ${d.message}`)
        .join("; ");
      throw new Error(
        `PlanBundle ${bundle.patternName} rejected due to compile error diagnostics: ${summary}`,
      );
    }

    // 2. Fail-closed strict WASM isolation gate (zero LegacyCompartmentNodes).
    const strictWasmIsolation = options.strictWasmIsolation ?? true;
    if (strictWasmIsolation && bundle.legacyNodes.length > 0) {
      const summary = bundle.legacyNodes
        .map((n) => `${n.nodeId} (${n.reason})`)
        .join(", ");
      throw new Error(
        `PlanBundle ${bundle.patternName} rejected under strictWasmIsolation: contains ${bundle.legacyNodes.length} LegacyCompartmentNode(s): ${summary}`,
      );
    }

    // 3. Verify every TypedSsaFunction via the `#![forbid(unsafe_code)]` Rust WASM verifier.
    const wasmEngine = options.wasmEngine ?? await WasmCoreEngine.create();
    for (const fn of bundle.functions) {
      const verdict = wasmEngine.verifyFunction(fn);
      if (!verdict.ok) {
        throw new Error(
          `WASM PlanVerifier rejected TypedSsaFunction ${fn.name} in PlanBundle ${bundle.patternName}: ${verdict.code} (${verdict.message})`,
        );
      }
    }

    const spaceDid = options.spaceDid ??
      `did:key:space:${bundle.patternName.toLowerCase()}`;
    const dbPath = options.dbPath ?? ":memory:";
    const cfcEngine = options.cfcEngine ?? new SplitCfcEngine();
    const store = new SqliteTupleStore({ spaceDid, dbPath });

    try {
      // Restore any persisted dynamic CFC catalog BEFORE interning static bundle
      // classes so every stored ConfClassId / IntegRecordId retains its exact slot.
      const existingCatalogBlob = store.loadMetadataBlob("cfc_catalog_v1");
      if (
        existingCatalogBlob !== undefined && existingCatalogBlob.byteLength > 0
      ) {
        try {
          const parsed = JSON.parse(
            new TextDecoder().decode(existingCatalogBlob),
          ) as {
            readonly conf?: Parameters<
              SplitCfcEngine["confInterner"]["importCatalog"]
            >[0];
            readonly integ?: Parameters<
              SplitCfcEngine["integTable"]["importCatalog"]
            >[0];
          };
          if (parsed.conf !== undefined) {
            cfcEngine.confInterner.importCatalog(parsed.conf);
          }
          if (parsed.integ !== undefined) {
            cfcEngine.integTable.importCatalog(parsed.integ);
          }
        } catch {
          // Ignore malformed legacy catalog blobs.
        }
      }

      // Merge declarative `bundle.confClasses` with `options.confidentialityAtomsById`
      // overrides and intern in ascending ID order.
      const confIdMap = new Map<ConfClassId, ConfClassId>([
        [PUBLIC_CONF_ID, PUBLIC_CONF_ID],
      ]);
      const mergedConfAtoms = new Map<number, readonly string[]>();
      for (const spec of bundle.confClasses ?? []) {
        if (spec.id > PUBLIC_CONF_ID) {
          mergedConfAtoms.set(spec.id, spec.atoms);
        }
      }
      if (options.confidentialityAtomsById !== undefined) {
        for (
          const [k, atoms] of Object.entries(options.confidentialityAtomsById)
        ) {
          const declId = Number(k);
          if (declId > PUBLIC_CONF_ID) {
            mergedConfAtoms.set(declId, atoms);
          }
        }
      }

      if (mergedConfAtoms.size > 0) {
        const sortedEntries = [...mergedConfAtoms.entries()].sort(
          ([a], [b]) => a - b,
        );
        for (const [declId, atoms] of sortedEntries) {
          while (cfcEngine.confInterner.size < declId) {
            const padSlot = cfcEngine.confInterner.size;
            const padded = cfcEngine.confInterner.intern([
              `cfc-bundle-conf:${padSlot}`,
            ]);
            confIdMap.set(padSlot, padded);
          }
          const internedId = cfcEngine.confInterner.intern(atoms);
          confIdMap.set(declId, internedId);
        }
      }

      let maxDeclaredConfId = PUBLIC_CONF_ID;
      for (const rel of bundle.relations) {
        if (rel.sharedPartitionMaxExistenceConfId > maxDeclaredConfId) {
          maxDeclaredConfId = rel.sharedPartitionMaxExistenceConfId;
        }
        for (const col of rel.columns) {
          if (
            col.declaredConfId !== undefined &&
            col.declaredConfId > maxDeclaredConfId
          ) {
            maxDeclaredConfId = col.declaredConfId;
          }
        }
      }
      for (const handler of bundle.handlers ?? []) {
        if (
          handler.requiredClearanceConfId !== undefined &&
          handler.requiredClearanceConfId > maxDeclaredConfId
        ) {
          maxDeclaredConfId = handler.requiredClearanceConfId;
        }
      }
      for (const fn of bundle.functions) {
        for (const inst of fn.instructions) {
          if (
            (inst.op === "write_tuple" ||
              inst.op === "delete_tuple" ||
              inst.op === "stage_outbox") &&
            inst.targetMaxConfId > maxDeclaredConfId
          ) {
            maxDeclaredConfId = inst.targetMaxConfId;
          } else if (
            inst.op === "caller_has_clearance" &&
            inst.confId > maxDeclaredConfId
          ) {
            maxDeclaredConfId = inst.confId;
          }
        }
      }
      while (cfcEngine.confInterner.size <= maxDeclaredConfId) {
        const nextSlot = cfcEngine.confInterner.size;
        const minted = cfcEngine.confInterner.intern([
          `cfc-bundle-conf:${nextSlot}`,
        ]);
        if (!confIdMap.has(nextSlot)) {
          confIdMap.set(nextSlot, minted);
        }
      }

      return new PlanBundleRuntime({
        bundle,
        spaceDid,
        store,
        cfcEngine,
        wasmEngine,
        companionSpaces: options.companionSpaces ?? {},
        confIdMap,
        nowMs: options.nowMs ?? Date.now(),
      });
    } catch (err) {
      store.close();
      throw err;
    }
  }
}
