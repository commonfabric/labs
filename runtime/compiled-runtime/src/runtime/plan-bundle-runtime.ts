/**
 * Pattern-agnostic runtime engine (`PlanBundleRuntime`) executing ahead-of-time
 * compiled `PlanBundle` artifacts with zero privileged host pattern code:
 * load-time WASM verification, `<TrustedSurface>` attestation and `< 50 µs`
 * point-witness verification, declarative CFC access and integrity gates,
 * Safe-Rust `.wasm` `SsaVm` handler execution with `O(1)` `tupleResolver`
 * lookups, `DemandIvmEngine` `.wasm` view evaluation, and atomic WAL commits.
 */

import type { CfcAtom } from "@commonfabric/api/cfc";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  type ActorContext,
  type AttemptedWriteSpec,
  type BoundaryProfile,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  type IntegRecordTable,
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
  type VmSidecarValue,
  WasmCoreEngine,
} from "../vm/mod.ts";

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
   * atom strings interned into `cfcEngine.confInterner` at load time.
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

/** Constructs the canonical `authored-by` kernel integrity claim atom. */
function authoredByAtom(principalDid: string): CfcAtom {
  return {
    kind: "authored-by",
    subject: principalDid,
  };
}

/** Constructs the canonical `represents-principal` kernel integrity claim atom. */
function representsPrincipalAtom(principalDid: string): CfcAtom {
  return {
    kind: "represents-principal",
    subject: principalDid,
  };
}

/** Constructs an `is-admin` kernel integrity claim atom scoped to `spaceDid`. */
function isAdminAtom(spaceDid: string, hostPrincipalDid: string): CfcAtom {
  return {
    kind: "is-admin",
    space: spaceDid,
    subject: hostPrincipalDid,
  };
}

/**
 * Extracts the unique principal `subject` of a two-key `{ kind, subject }`
 * integrity claim atom from `integTable.atomsOf(integId)`, or `undefined`.
 */
function readPrincipalClaimFromInteg(
  integTable: IntegRecordTable,
  integId: IntegRecordId,
  kind: "authored-by" | "represents-principal",
): string | undefined {
  if (integId === EMPTY_INTEG_ID) {
    return undefined;
  }
  let matchedSubject: string | undefined;
  for (const atom of integTable.atomsOf(integId)) {
    if (!isObjectNotArray(atom)) {
      continue;
    }
    if (Object.keys(atom).length !== 2) {
      continue;
    }
    if (
      atom.kind === kind &&
      typeof atom.subject === "string" &&
      atom.subject.length > 0
    ) {
      if (matchedSubject !== undefined && matchedSubject !== atom.subject) {
        return undefined;
      }
      matchedSubject = atom.subject;
    }
  }
  return matchedSubject;
}

/** Maps a room/space access level string to its monotonic numeric rank. */
function accessLevelRank(level: ScalarValue | undefined): number {
  if (level === "OWNER") return 3;
  if (level === "WRITE") return 2;
  if (level === "READ") return 1;
  return 0;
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

/** Formats a companion column name under `targetPrefix`. */
function formatCompanionColumnKey(
  targetPrefix: string,
  columnName: string,
): string {
  if (targetPrefix.length === 0) {
    return columnName;
  }
  if (
    targetPrefix.endsWith("_") ||
    targetPrefix.endsWith(".") ||
    targetPrefix.endsWith(":")
  ) {
    return `${targetPrefix}${columnName}`;
  }
  const head = columnName.charAt(0).toUpperCase();
  return `${targetPrefix}${head}${columnName.slice(1)}`;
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
  readonly #keyedViewIds = new Set<string>();
  readonly #trustedSurfacesById = new Map<string, UiSurfaceManifest>();
  readonly #confIdMap = new Map<ConfClassId, ConfClassId>([
    [PUBLIC_CONF_ID, PUBLIC_CONF_ID],
  ]);

  #nowMs: number;
  #eventCounter = 0;
  #nonceCounter = 0;
  #opCounter = 0;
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
    });

    for (const view of init.bundle.views ?? []) {
      const viewOps = collectReachableOperators(
        init.bundle.operators,
        view.rootOperatorId,
      );
      const kernelNames = new Set<string>();
      for (const op of viewOps) {
        if (op.kind === "filter") {
          kernelNames.add(op.predicateFn);
        } else if (op.kind === "map_project") {
          kernelNames.add(op.projectFn);
        }
      }
      const viewFns: TypedSsaFunction[] = [];
      for (const fnName of kernelNames) {
        const fn = this.#functionsByName.get(fnName);
        if (fn === undefined) {
          throw new Error(
            `View ${view.name} references unknown TypedSsaFunction ${fnName}`,
          );
        }
        viewFns.push(fn);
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
   * declarative CFC access/integrity preconditions, executes the handler inside
   * Safe-Rust `.wasm` `SsaVm` with `O(1)` `tupleResolver` point lookups, runs
   * §8.10.2.1 commit verification, routes shared vs. per-user partitions, and
   * commits deltas atomically to the WAL.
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

    const nowMs = input.nowMs ?? this.#nowMs;
    const nowSec = Math.floor(nowMs / 1000);
    const eventId = input.eventId ??
      `ev:${this.#bundle.patternName}:${handlerName}:${++this.#eventCounter}`;
    const counters = input.counters ?? createWorkCounters();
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

    // Step 2: Declarative CFC & access preconditions.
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

    if (manifest.representsCallerCheck !== undefined) {
      this.#verifyRepresentsCaller(
        manifest.representsCallerCheck.companionProfileSpace,
        input.callerDid,
        counters,
      );
    }

    if (manifest.spaceAccessCheck !== undefined) {
      this.#verifySpaceAccess(
        manifest.spaceAccessCheck,
        input.callerDid,
        rawArgs,
        verifiedBoundArgs,
        counters,
      );
    }

    const callerIntegId = this.#buildAndVerifyCallerIntegrity(
      manifest,
      func,
      input.callerDid,
      input.callerIntegAtoms,
      nowSec,
      counters,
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
      eventId,
      rawArgs,
      verifiedBoundArgs,
    );

    const remappedFunc = this.#remapFunctionConfIds(func);
    const lattice = this.#exportVmLattice(nowSec, counters);
    const nextSpaceSeq = this.#store.headSeq() + 1;

    const t0 = performance.now();
    const vmOut = this.#wasmEngine.executeFunction({
      func: remappedFunc,
      eventId,
      commitSeq: nextSpaceSeq,
      args: boundArgs,
      lattice,
      tupleResolver: (relId, pk) =>
        this.#resolveTupleForActor(relId, pk, input.callerDid, counters),
    });
    const wasmExecUs = (performance.now() - t0) * 1000;

    if (!vmOut.ok) {
      throw new Error(
        `${vmOut.fault?.code ?? "VmFault"}: ${
          vmOut.fault?.message ?? "handler faulted"
        }`,
      );
    }

    // Enforce caller display clearance on any confidential return value.
    const actorContext = this.#makeActorContext(input.callerDid, nowSec);
    if (
      vmOut.returnValue !== undefined &&
      vmOut.returnValue.confId !== PUBLIC_CONF_ID
    ) {
      const callerBoundary = this.#buildDisplayBoundary(
        input.callerDid,
        input.callerClearanceAtoms,
      );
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
        throw new Error(
          `CFC_CLEARANCE_DENIED: caller ${input.callerDid} lacks clearance for handler return value`,
        );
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
          rawSlot?.confId ?? existing?.slots[slotIdx]?.confId ?? PUBLIC_CONF_ID,
          col.declaredConfId ?? PUBLIC_CONF_ID,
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
          ? (col.declaredConfId ?? schema.sharedPartitionMaxExistenceConfId)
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
        declaredConfId: rawWritten.header.declaredConfId !== PUBLIC_CONF_ID
          ? rawWritten.header.declaredConfId
          : schema.sharedPartitionMaxExistenceConfId,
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
      if (
        schema.stampAuthoredByCaller === true &&
        manifest.adminMetaCheck === undefined &&
        manifest.spaceAccessCheck?.minLevel !== "OWNER"
      ) {
        const author = this.#authoredPrincipalOfTuple(existing);
        if (author !== input.callerDid) {
          throw new Error(
            `CFC_AUTHORSHIP_VIOLATION: principal ${input.callerDid} cannot delete tuple authored by ${
              author ?? "none"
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

    return {
      ok: true,
      returnValue: vmOut.returnValue?.value,
      fuelUsed: vmOut.fuelUsed,
      wasmExecUs,
      walCommitMs,
      committedSeq: this.#store.headSeq(),
      counters,
    };
  }

  /**
   * Evaluates a compiled `ViewManifest` through `DemandIvmEngine.pull()`,
   * projecting named output records, enforcing optional per-slot
   * `ownerPrincipalSlot` writer integrity (`profileFace`), and resolving
   * `companionProfileSlots` across `companionSpaces`.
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

    const keyedViewId = `${viewName}__by_key`;
    const useKeyedSubView = options.lookupKey !== undefined &&
      this.#keyedViewIds.has(keyedViewId);
    const targetViewId = useKeyedSubView ? keyedViewId : viewName;

    const pullRes = this.#ivmEngine.pull(targetViewId, {
      actorContext,
      boundary,
      ...(options.viewerTzBucket !== undefined
        ? { viewerTzBucket: options.viewerTzBucket }
        : {}),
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
    if (
      options.lookupKey !== undefined &&
      viewManifest.keyLookupSlot !== undefined
    ) {
      const slot = viewManifest.keyLookupSlot;
      sourceRows = sourceRows.filter(
        (r) =>
          (slot === 0 && r.primaryKey === options.lookupKey) ||
          extractPrincipalDid(r.values[slot]) === options.lookupKey ||
          String(r.values[slot] ?? "") === options.lookupKey,
      );
    }

    const outRows: ViewOutputRow[] = [];
    const records: Readonly<Record<string, ScalarValue>>[] = [];

    for (const row of sourceRows) {
      let effectiveValues: readonly ScalarValue[] = row.values;

      if (
        options.verifyOwnerSlotIntegrity === true &&
        baseSchema?.ownerPrincipalSlot !== undefined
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

      if (viewManifest.companionProfileSlots !== undefined) {
        for (const companionSpec of viewManifest.companionProfileSlots) {
          const targetDid = extractPrincipalDid(
            effectiveValues[companionSpec.didOrCapSlot],
          );
          if (targetDid !== undefined) {
            this.#populateCompanionProfileFields(
              record,
              targetDid,
              companionSpec.targetPrefix,
              viewerPrincipal,
              options.viewerClearanceAtoms,
              nowMs,
              counters,
            );
          }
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
        declaredConfId: rowConfId !== PUBLIC_CONF_ID
          ? rowConfId
          : schema.sharedPartitionMaxExistenceConfId,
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
    if (spaceDeltas.length > 0) {
      const spaceWaves: CommitWaveInput[] = [];
      for (let i = 0; i < spaceDeltas.length; i += SEED_WAVE_CHUNK_SIZE) {
        spaceWaves.push({
          eventId: `seed:${this.#bundle.patternName}:${++this.#eventCounter}`,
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
        eventId: `seed:${this.#bundle.patternName}:user:${ownerDid}:${++this
          .#eventCounter}`,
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
    if (schema.recipientPrincipalSlot !== undefined) {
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
    );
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

  /** Helper mapping declarative `ConfClassId`s onto interned runtime IDs. */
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

  /** Helper remapping declarative `ConfClassId`s on a `RelationSchema`. */
  #remapSchemaConfIds(schema: RelationSchema): RelationSchema {
    const sharedMax = this.#resolveConfId(
      schema.sharedPartitionMaxExistenceConfId,
    );
    const columns: ColumnDescriptor[] = schema.columns.map((col) =>
      col.declaredConfId !== undefined
        ? { ...col, declaredConfId: this.#resolveConfId(col.declaredConfId) }
        : col
    );
    return {
      ...schema,
      sharedPartitionMaxExistenceConfId: sharedMax,
      columns,
    };
  }

  /** Helper remapping `targetMaxConfId` fields inside an SSA function if needed. */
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
      }
      return inst;
    });
    return changed ? { ...func, instructions: remapped } : func;
  }

  /** Helper resolving a `RelationSchema` by symbolic name or numeric ID. */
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
    const extraConfId = this.#cfcEngine.confInterner.intern(clearanceAtoms);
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
   * Helper executing `<TrustedSurface>` chrome rendering attestation and
   * `< 50 µs` server live witness cone verification.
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
        `nonce:${this.#spaceDid}:${++this.#nonceCounter}`,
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
   * Helper verifying that `callerDid` holds a `represents-principal` profile
   * record inside the named companion space.
   */
  #verifyRepresentsCaller(
    companionSpaceKey: string,
    callerDid: string,
    counters: WorkCounters,
  ): void {
    const companion = this.#companionSpaces[companionSpaceKey];
    if (companion === undefined) {
      throw new Error(
        `CFC_REPRESENTATION_REQUIRED: companion space ${companionSpaceKey} is not connected`,
      );
    }
    for (const rel of companion.bundle.relations) {
      const direct = companion.tupleStore.getTuple(rel.relationId, callerDid, {
        counters,
      });
      if (
        direct !== undefined &&
        companion.#representedPrincipalOfTuple(rel, direct) === callerDid
      ) {
        return;
      }
      if (rel.stampRepresentsCaller === true) {
        for (
          const row of companion.tupleStore.scanRelation(rel.relationId, {
            counters,
          })
        ) {
          if (companion.#representedPrincipalOfTuple(rel, row) === callerDid) {
            return;
          }
        }
      }
    }
    throw new Error(
      `CFC_REPRESENTATION_REQUIRED: caller ${callerDid} lacks a verified represents-principal record in companion space ${companionSpaceKey}`,
    );
  }

  /**
   * Helper checking `spaceAccessCheck` membership and minimum access level
   * (`OWNER > WRITE > READ`) in `O(1)` point lookups.
   */
  #verifySpaceAccess(
    check: NonNullable<HandlerManifest["spaceAccessCheck"]>,
    callerDid: string,
    rawArgs: Readonly<Record<string, ScalarValue>>,
    verifiedBoundArgs: Readonly<Record<string, ScalarValue>>,
    counters: WorkCounters,
  ): void {
    const roomVal = verifiedBoundArgs[check.roomIdParam] ??
      rawArgs[check.roomIdParam];
    const roomId = extractPrincipalDid(roomVal);
    const candidateKeys: string[] = [];
    if (roomId !== undefined) {
      candidateKeys.push(
        `${roomId}\0${callerDid}`,
        `${roomId}:${callerDid}`,
        JSON.stringify([roomId, callerDid]),
      );
    }
    candidateKeys.push(callerDid);

    let memberTuple: StoredTuple | undefined;
    for (const pk of candidateKeys) {
      memberTuple = this.#resolveTupleForActor(
        check.memberRelationId,
        pk,
        callerDid,
        counters,
      );
      if (memberTuple !== undefined) {
        break;
      }
    }
    if (memberTuple === undefined) {
      throw new Error(
        `CFC_SPACE_ACCESS_DENIED: principal ${callerDid} has no membership in relation ${check.memberRelationId}`,
      );
    }
    const actualLevel = memberTuple.values[check.accessSlotId];
    if (accessLevelRank(actualLevel) < accessLevelRank(check.minLevel)) {
      throw new Error(
        `CFC_SPACE_ACCESS_DENIED: principal ${callerDid} access ${
          String(actualLevel)
        } is below required ${check.minLevel}`,
      );
    }
  }

  /**
   * Helper interning the caller's `IntegRecordId` and enforcing
   * `adminMetaCheck` (`IsAdmin`) and `requiredIntegFloor`.
   */
  #buildAndVerifyCallerIntegrity(
    manifest: HandlerManifest,
    func: TypedSsaFunction,
    callerDid: string,
    callerIntegAtoms: readonly string[] | undefined,
    nowSec: number,
    counters: WorkCounters,
  ): IntegRecordId {
    const hereditary: CfcAtom[] = [];
    for (const atom of callerIntegAtoms ?? []) {
      if (
        manifest.adminMetaCheck !== undefined &&
        (atom === "IsAdmin" ||
          atom === "is-admin" ||
          atom.startsWith("cfc-is-admin:"))
      ) {
        // Admin authority under `adminMetaCheck` is kernel-minted only.
        continue;
      }
      hereditary.push(atom);
    }

    let hostDid: string | undefined;
    let adminStructAtom: CfcAtom | undefined;
    let adminScopedTag: string | undefined;

    if (manifest.adminMetaCheck !== undefined) {
      const metaCheck = manifest.adminMetaCheck;
      const metaTuple = this.#resolveTupleForActor(
        metaCheck.relationId,
        metaCheck.metaKey,
        callerDid,
        counters,
      );
      const rawHost = metaTuple?.values[metaCheck.slotId];
      hostDid = typeof rawHost === "string" && rawHost.length > 0
        ? rawHost
        : undefined;
      const targetHost = hostDid ?? "__no_host__";
      adminStructAtom = isAdminAtom(this.#spaceDid, targetHost);
      adminScopedTag = `cfc-is-admin:${this.#spaceDid}:${targetHost}`;

      if (hostDid !== undefined && callerDid === hostDid) {
        hereditary.push(
          adminStructAtom,
          adminScopedTag,
          "IsAdmin",
          "is-admin",
        );
      }
    }

    const callerIntegId = this.#cfcEngine.integTable.internRecord({
      hereditary,
      valueBound: [authoredByAtom(callerDid)],
    });

    if (
      manifest.adminMetaCheck !== undefined &&
      adminStructAtom !== undefined &&
      adminScopedTag !== undefined
    ) {
      const floorSatisfied = this.#cfcEngine.integTable.satisfiesRequiredFloor(
        callerIntegId,
        [adminStructAtom, adminScopedTag],
      );
      const targetRelId = func.declaredWriteRelations[0] ??
        manifest.adminMetaCheck.relationId;
      const targetSchema = this.#relationsById.get(targetRelId) ??
        this.#bundle.relations[0];
      const commitVerdict = targetSchema !== undefined
        ? this.#cfcEngine.verifyCommitAttempt(
          {
            actorContext: this.#makeActorContext(callerDid, nowSec),
            pcConfId: PUBLIC_CONF_ID,
            pcIntegId: callerIntegId,
            writes: [{
              relation: targetSchema,
              slotId: 0,
              writtenConfId: PUBLIC_CONF_ID,
              writtenIntegId: callerIntegId,
              targetMaxConfId: targetSchema.sharedPartitionMaxExistenceConfId,
              requiredIntegFloor: [adminScopedTag],
            }],
          },
          counters,
        )
        : { permitted: floorSatisfied };

      if (!floorSatisfied || !commitVerdict.permitted) {
        throw new Error(
          `CFC_INTEGRITY_FLOOR_UNMET: handler ${manifest.name} requires IsAdmin for host ${
            hostDid ?? "none"
          } (caller=${callerDid})`,
        );
      }
    }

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
   * Helper binding `HandlerManifest.params` into positional `VmSidecarValue[]`,
   * enforcing unforgeable kernel system bindings.
   */
  #bindHandlerArgs(
    manifest: HandlerManifest,
    callerDid: string,
    callerIntegId: IntegRecordId,
    nowMs: number,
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

      const coerced = param.kind === "i64" &&
          typeof candidate === "number" &&
          Number.isInteger(candidate)
        ? BigInt(candidate)
        : candidate;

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

  /** Helper computing an unforgeable kernel `systemBinding` value. */
  #resolveSystemBinding(
    param: HandlerParamDescriptor,
    callerDid: string,
    callerIntegId: IntegRecordId,
    nowMs: number,
    eventId: string,
  ): ScalarValue {
    switch (param.systemBinding) {
      case "callerDid":
        return callerDid;
      case "callerCap":
        return {
          kind: "cap",
          right: capRightForSsaType(param.kind),
          handleId: callerDid,
          targetSpaceDid: this.#spaceDid,
          linkConfId: PUBLIC_CONF_ID,
          linkIntegId: callerIntegId,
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
      case "eventId":
        return eventId;
      case undefined:
        return null;
    }
  }

  /**
   * Helper performing `O(1)` point-read resolution across the shared space
   * partition and `actorDid`'s isolated `.uhot` partition when applicable.
   */
  #resolveTupleForActor(
    relationId: RelationId,
    primaryKey: string,
    actorDid: string | undefined,
    counters?: WorkCounters,
  ): StoredTuple | undefined {
    const schema = this.#relationsById.get(relationId);
    if (schema?.recipientPrincipalSlot !== undefined) {
      if (actorDid === undefined) {
        return undefined;
      }
      const userTuple = this.#store.getTuple(relationId, primaryKey, {
        userPartitionDid: actorDid,
        counters,
      });
      if (userTuple !== undefined) {
        this.#ensureTupleLabelsHydrated(schema, userTuple);
      }
      return userTuple;
    }
    const shared = this.#store.getTuple(relationId, primaryKey, { counters });
    if (shared !== undefined) {
      if (schema !== undefined) {
        this.#ensureTupleLabelsHydrated(schema, shared);
      }
      return shared;
    }
    if (actorDid === undefined) {
      return undefined;
    }
    const fallback = this.#store.getTuple(relationId, primaryKey, {
      userPartitionDid: actorDid,
      counters,
    });
    if (fallback !== undefined && schema !== undefined) {
      this.#ensureTupleLabelsHydrated(schema, fallback);
    }
    return fallback;
  }

  /** Helper reading a tuple from shared storage (or key-derived user partition). */
  #lookupTupleAnyActor(
    schema: RelationSchema,
    primaryKey: string,
  ): StoredTuple | undefined {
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
    if (
      schema.sharedPartitionMaxExistenceConfId !== PUBLIC_CONF_ID &&
      tuple.header.shapeConfId > schema.sharedPartitionMaxExistenceConfId
    ) {
      return { kind: "user", ownerDid: callerDid };
    }
    if (
      !this.#cfcEngine.confInterner.canFlowStructural(
        tuple.header.shapeConfId,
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
    const confCount = confInterner.size;
    const integCount = integTable.recordCount;

    if (
      this.#cachedLattice !== undefined &&
      this.#cachedLattice.confCount === confCount &&
      this.#cachedLattice.integCount === integCount &&
      this.#cachedLattice.nowSec === nowSec
    ) {
      return this.#cachedLattice.config;
    }

    const confJoins: [ConfClassId, ConfClassId, ConfClassId][] = [];
    const confFlows: [ConfClassId, ConfClassId, boolean][] = [];
    for (let a = 1; a < confCount; a++) {
      for (let b = a + 1; b < confCount; b++) {
        confJoins.push([a, b, confInterner.joinConf(a, b, counters)]);
      }
      for (let dst = 0; dst < confCount; dst++) {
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
    this.#cachedLattice = { confCount, integCount, nowSec, config };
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
   * Helper setting any output slot on an `ownerPrincipalSlot` relation whose
   * per-slot `integId` lacks `authored-by(rowOwnerDid)` to `null`.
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
    const stored = this.#store.getTuple(baseSchema.relationId, primaryKey, {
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

  /**
   * Helper populating `companionProfileSlots` onto `record` from connected
   * `companionSpaces` under viewer clearance and `authored-by` verification.
   */
  #populateCompanionProfileFields(
    record: Record<string, ScalarValue>,
    targetDid: string,
    targetPrefix: string,
    viewerDid: string | undefined,
    viewerClearanceAtoms: readonly string[] | undefined,
    nowMs: number,
    counters: WorkCounters,
  ): void {
    for (const companion of Object.values(this.#companionSpaces)) {
      for (const rel of companion.bundle.relations) {
        if (
          rel.ownerPrincipalSlot === undefined &&
          rel.stampRepresentsCaller !== true
        ) {
          continue;
        }
        const projected = companion.getProjectedTuple(rel.name, targetDid, {
          viewerDid,
          viewerClearanceAtoms,
          verifyOwnerSlotIntegrity: rel.ownerPrincipalSlot !== undefined,
          nowMs,
          counters,
        });
        if (projected === undefined) {
          continue;
        }
        for (const col of rel.columns) {
          const outKey = formatCompanionColumnKey(targetPrefix, col.name);
          if (!Object.hasOwn(record, outKey)) {
            record[outKey] = projected.values[col.slotId] ?? null;
          }
        }
        return;
      }
    }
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
   * Helper re-hydrating persisted `ConfClassId`s and `authored-by` /
   * `represents-principal` `IntegRecordId`s when reopening an existing on-disk
   * SQLite database (`headSeq() > 0`).
   */
  #hydrateFromExistingStore(): void {
    let maxConfId = 0;
    let maxIntegId = 0;
    const claimsByIntegId = new Map<IntegRecordId, HydratedIntegClaim>();

    for (const schema of this.#relationsById.values()) {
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

    // Intern declarative confidentiality class mappings in ascending ID order.
    const confIdMap = new Map<ConfClassId, ConfClassId>([
      [PUBLIC_CONF_ID, PUBLIC_CONF_ID],
    ]);
    if (options.confidentialityAtomsById !== undefined) {
      const sortedEntries = Object.entries(options.confidentialityAtomsById)
        .map(([k, atoms]): readonly [number, readonly string[]] => [
          Number(k),
          atoms,
        ])
        .sort(([a], [b]) => a - b);
      for (const [declId, atoms] of sortedEntries) {
        if (declId <= PUBLIC_CONF_ID) continue;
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
    for (const fn of bundle.functions) {
      for (const inst of fn.instructions) {
        if (
          (inst.op === "write_tuple" ||
            inst.op === "delete_tuple" ||
            inst.op === "stage_outbox") &&
          inst.targetMaxConfId > maxDeclaredConfId
        ) {
          maxDeclaredConfId = inst.targetMaxConfId;
        }
      }
    }
    while (cfcEngine.confInterner.size <= maxDeclaredConfId) {
      const nextSlot = cfcEngine.confInterner.size;
      const minted = cfcEngine.confInterner.intern([
        `cfc-bundle-conf:${nextSlot}`,
      ]);
      confIdMap.set(nextSlot, minted);
    }

    const store = new SqliteTupleStore({ spaceDid, dbPath });
    try {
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
