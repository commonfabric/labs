/**
 * Per-space actor isolation (`SpaceActor`), co-hosted zero-copy cross-space
 * joins & §4.6.4.1 cascades (`CoHostedActorPool`), `100`-space `Weaver` root
 * summary fan-out, and deterministic `50 ms` RTT transport accounting
 * (`SimulatedRttTransport`).
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  type ActorContext,
  type BoundaryProfile,
  type ConfClassInterner,
  createRowLabelHeader,
  type CrossSpaceRedactionMode,
  EMPTY_INTEG_ID,
  IntegRecordTable,
  type InternedConfClause,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import {
  AutonomousRuleEngine,
  DemandIvmEngine,
  type RuleFireResult,
  type RuleTriggerDelta,
  StatementUniverseManager,
} from "../ivm/mod.ts";
import { SpaceSecurityPlane } from "../store/mod.ts";
import type {
  CapabilityRef,
  CommitWaveInput,
  ConfClassId,
  IntegRecordId,
  RelationId,
  RelationSchema,
  ScalarValue,
  SeqNo,
  SlotId,
  StoredTuple,
  TupleSlotMeta,
  TupleStore,
  WorkCounters,
} from "../types.ts";
import {
  encodeBinaryTuple,
  isCapabilityRef,
  type VmSidecarValue,
} from "../vm/mod.ts";

const DEFAULT_ONE_WAY_LATENCY_MS = 25;
const MAX_FEDERATED_CASCADE_HOPS = 8;

/** Link kind tracked by {@link SimulatedRttTransport}. */
export type SimulatedTransportTarget = "client" | "wan";

/** Configuration options for {@link SimulatedRttTransport}. */
export interface SimulatedRttTransportOptions {
  /** One-way propagation delay in milliseconds (`25` ms -> `50` ms RTT). */
  readonly oneWayLatencyMs?: number;

  /** Target link whose round-trip counter increments (`"wan"` default). */
  readonly target?: SimulatedTransportTarget;

  /** Optional shared work counters accumulator incremented on every hop. */
  readonly counters?: WorkCounters;
}

/** Deterministic latency & payload result from {@link SimulatedRttTransport}. */
export interface SimulatedTransportResult<T> {
  /** Value returned by the delivered operation or RPC batch. */
  readonly value: T;

  /** Real measured compute and storage duration in milliseconds. */
  readonly computeMs: number;

  /** Virtual network propagation time (`0.5` or `1.0` RTT) in milliseconds. */
  readonly simulatedNetworkMs: number;

  /** Combined virtual network propagation plus measured compute time. */
  readonly totalEndToEndMs: number;

  /** Round trips added (`0`, `0.5`, or `1.0`). */
  readonly roundTripsAdded: number;
}

/**
 * Deterministic virtual-clock transport modeling a `50 ms` RTT (`25 ms`
 * one-way) link without `setTimeout` sleeps or polling.
 */
export class SimulatedRttTransport {
  readonly #oneWayLatencyMs: number;
  readonly #target: SimulatedTransportTarget;
  readonly #boundCounters: WorkCounters | undefined;
  #totalRoundTrips = 0;
  #totalSimulatedNetworkMs = 0;

  /** Constructs a transport with `oneWayLatencyMs` (`25` ms default). */
  constructor(options: SimulatedRttTransportOptions = {}) {
    const oneWay = options.oneWayLatencyMs ?? DEFAULT_ONE_WAY_LATENCY_MS;
    if (!Number.isFinite(oneWay) || oneWay < 0) {
      throw new RangeError(
        `oneWayLatencyMs must be a finite number >= 0, got ${oneWay}`,
      );
    }
    this.#oneWayLatencyMs = oneWay;
    this.#target = options.target ?? "wan";
    this.#boundCounters = options.counters;
  }

  //
  // Instance members
  //

  /** Configured one-way propagation latency in milliseconds. */
  get oneWayLatencyMs(): number {
    return this.#oneWayLatencyMs;
  }

  /** Configured full round-trip time (`2 * oneWayLatencyMs`) in milliseconds. */
  get rttMs(): number {
    return this.#oneWayLatencyMs * 2;
  }

  /** Counter bucket incremented by this transport (`"client"` or `"wan"`). */
  get target(): SimulatedTransportTarget {
    return this.#target;
  }

  /** Cumulative simulated round trips billed across this transport. */
  get totalRoundTrips(): number {
    return this.#totalRoundTrips;
  }

  /** Cumulative simulated network propagation time in milliseconds. */
  get totalSimulatedNetworkMs(): number {
    return this.#totalSimulatedNetworkMs;
  }

  /**
   * Executes a `0.5`-RTT one-way push (`25 ms` default), incrementing
   * round-trip counters by `0.5`.
   */
  async sendOneWay<T>(
    deliver: () => T | Promise<T>,
    counters?: WorkCounters,
  ): Promise<SimulatedTransportResult<T>> {
    const startMs = performance.now();
    const value = await deliver();
    const computeMs = Math.max(0, performance.now() - startMs);
    const simulatedNetworkMs = this.#oneWayLatencyMs;
    this.#recordRoundTrips(0.5, simulatedNetworkMs, counters);
    return {
      value,
      computeMs,
      simulatedNetworkMs,
      totalEndToEndMs: simulatedNetworkMs + computeMs,
      roundTripsAdded: 0.5,
    };
  }

  /**
   * Executes a `1.0`-RTT request/reply RPC (`50 ms` default), incrementing
   * round-trip counters by `1.0`.
   */
  async callRpc<T>(
    handler: () => T | Promise<T>,
    counters?: WorkCounters,
  ): Promise<SimulatedTransportResult<T>> {
    const startMs = performance.now();
    const value = await handler();
    const computeMs = Math.max(0, performance.now() - startMs);
    const simulatedNetworkMs = this.#oneWayLatencyMs * 2;
    this.#recordRoundTrips(1.0, simulatedNetworkMs, counters);
    return {
      value,
      computeMs,
      simulatedNetworkMs,
      totalEndToEndMs: simulatedNetworkMs + computeMs,
      roundTripsAdded: 1.0,
    };
  }

  /**
   * Executes `K` remote RPCs concurrently over `Promise.all`, billing a
   * single parallel `1.0` RTT (`50 ms`) plus max server compute latency when
   * `K > 0`.
   */
  async callParallelRpcs<T>(
    calls: readonly (() => T | Promise<T>)[],
    counters?: WorkCounters,
  ): Promise<SimulatedTransportResult<readonly T[]>> {
    if (calls.length === 0) {
      return {
        value: [],
        computeMs: 0,
        simulatedNetworkMs: 0,
        totalEndToEndMs: 0,
        roundTripsAdded: 0,
      };
    }

    const measured = await Promise.all(
      calls.map(async (call) => {
        const t0 = performance.now();
        const result = await call();
        return {
          result,
          computeMs: Math.max(0, performance.now() - t0),
        };
      }),
    );

    let maxComputeMs = 0;
    const values: T[] = [];
    for (const entry of measured) {
      values.push(entry.result);
      if (entry.computeMs > maxComputeMs) {
        maxComputeMs = entry.computeMs;
      }
    }

    const simulatedNetworkMs = this.#oneWayLatencyMs * 2;
    this.#recordRoundTrips(1.0, simulatedNetworkMs, counters);
    return {
      value: values,
      computeMs: maxComputeMs,
      simulatedNetworkMs,
      totalEndToEndMs: simulatedNetworkMs + maxComputeMs,
      roundTripsAdded: 1.0,
    };
  }

  /** Helper accumulating round trips onto bound and call-scoped counters. */
  #recordRoundTrips(
    rttDelta: number,
    networkMs: number,
    callCounters?: WorkCounters,
  ): void {
    this.#totalRoundTrips += rttDelta;
    this.#totalSimulatedNetworkMs += networkMs;
    this.#addCounterDelta(this.#boundCounters, rttDelta);
    if (callCounters !== undefined && callCounters !== this.#boundCounters) {
      this.#addCounterDelta(callCounters, rttDelta);
    }
  }

  /** Helper applying `rttDelta` to the configured counter field. */
  #addCounterDelta(counters: WorkCounters | undefined, rttDelta: number): void {
    if (counters === undefined) return;
    if (this.#target === "client") {
      counters.clientRoundTripCount += rttDelta;
    } else {
      counters.interServerRoundTripCount += rttDelta;
    }
  }
}

/** Lock-free receipt freshness guard checked against a space watermark. */
export interface ReceiptFreshGuard {
  /** Target relation ID containing the guarded row. */
  readonly relationId: RelationId;

  /** Guarded row primary key. */
  readonly primaryKey: string;

  /** Expected row `updatedSeq` at read time. */
  readonly expectedUpdatedSeq?: SeqNo;

  /** Minimum space `headSeq()` watermark required for receipt freshness. */
  readonly expectedHeadSeq?: SeqNo;

  /** Expected space `policyEpoch` when pinned. */
  readonly expectedPolicyEpoch?: number;

  /** Optional grant ID that must remain active and unrevoked. */
  readonly grantId?: string;
}

/** Result of evaluating a lock-free {@link ReceiptFreshGuard}. */
export interface ReceiptFreshVerdict {
  /** Whether the guarded receipt remains fresh and unrevoked. */
  readonly fresh: boolean;

  /** Observed live space `headSeq()`. */
  readonly observedHeadSeq: SeqNo;

  /** Observed live space `policyEpoch`. */
  readonly observedPolicyEpoch: number;

  /** Observed row `updatedSeq` if present. */
  readonly observedRowSeq?: SeqNo;

  /** Diagnostic reason when `fresh === false`. */
  readonly reason?: string;
}

/** Configuration options for constructing a {@link SpaceActor}. */
export interface SpaceActorOptions {
  /** Space DID hosted by this actor. */
  readonly spaceDid: string;

  /** Backing WAL / SQLite / memory `TupleStore`. */
  readonly store: TupleStore;

  /** Optional pre-created `SplitCfcEngine` (shares interner/integ table). */
  readonly cfcEngine?: SplitCfcEngine;

  /** Optional `ConfClassInterner` (used when `cfcEngine` is omitted). */
  readonly confInterner?: ConfClassInterner;

  /** Optional `IntegRecordTable` (used when `cfcEngine` is omitted). */
  readonly integTable?: IntegRecordTable;

  /** Optional `DemandIvmEngine` instance. */
  readonly ivmEngine?: DemandIvmEngine;

  /** Optional `StatementUniverseManager` instance. */
  readonly universeManager?: StatementUniverseManager;

  /** Optional `AutonomousRuleEngine` instance. */
  readonly ruleEngine?: AutonomousRuleEngine;

  /** Optional branch-global `SpaceSecurityPlane`. */
  readonly securityPlane?: SpaceSecurityPlane;

  /** Initial policy epoch for `Parked` and receipt freshness checks (`1` default). */
  readonly policyEpoch?: number;

  /** Default CFC §4.6.4.1 cross-space redaction mode (`"reference"` default). */
  readonly defaultRedactionMode?: CrossSpaceRedactionMode;
}

/**
 * Isolated per-space actor owning one space's store, CFC engine, IVM engine,
 * statement universe manager, autonomous rule engine, and security plane.
 */
export class SpaceActor {
  readonly #spaceDid: string;
  readonly #store: TupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #ivmEngine: DemandIvmEngine;
  readonly #universeManager: StatementUniverseManager;
  readonly #ruleEngine: AutonomousRuleEngine;
  readonly #securityPlane: SpaceSecurityPlane;
  readonly #defaultRedactionMode: CrossSpaceRedactionMode;
  #policyEpoch: number;

  /** Constructs a self-contained actor wrapping `options.store`. */
  constructor(options: SpaceActorOptions) {
    if (options.store.spaceDid !== options.spaceDid) {
      throw new Error(
        `SpaceActor spaceDid ${options.spaceDid} mismatches store.spaceDid ${options.store.spaceDid}`,
      );
    }
    this.#spaceDid = options.spaceDid;
    this.#store = options.store;
    this.#cfcEngine = options.cfcEngine ??
      new SplitCfcEngine({
        confInterner: options.confInterner,
        integTable: options.integTable ?? new IntegRecordTable(),
      });
    this.#ivmEngine = options.ivmEngine ??
      new DemandIvmEngine(this.#store, this.#cfcEngine);
    this.#universeManager = options.universeManager ??
      new StatementUniverseManager(this.#store, this.#cfcEngine);
    this.#ruleEngine = options.ruleEngine ??
      new AutonomousRuleEngine(this.#store, this.#cfcEngine);
    this.#securityPlane = options.securityPlane ?? new SpaceSecurityPlane();
    this.#policyEpoch = options.policyEpoch ?? 1;
    this.#defaultRedactionMode = options.defaultRedactionMode ?? "reference";
  }

  //
  // Instance members
  //

  /** Space DID hosted by this actor. */
  get spaceDid(): string {
    return this.#spaceDid;
  }

  /** Backing `TupleStore` owned exclusively by this actor. */
  get store(): TupleStore {
    return this.#store;
  }

  /** Space-local confidentiality CNF interner. */
  get confInterner(): ConfClassInterner {
    return this.#cfcEngine.confInterner;
  }

  /** Space-local integrity record table. */
  get integTable(): IntegRecordTable {
    return this.#cfcEngine.integTable;
  }

  /** Space-local two-stage CFC engine. */
  get cfcEngine(): SplitCfcEngine {
    return this.#cfcEngine;
  }

  /** Space-local demand IVM engine. */
  get ivmEngine(): DemandIvmEngine {
    return this.#ivmEngine;
  }

  /** Space-local statement and relation universe manager. */
  get universeManager(): StatementUniverseManager {
    return this.#universeManager;
  }

  /** Space-local autonomous background rule engine. */
  get ruleEngine(): AutonomousRuleEngine {
    return this.#ruleEngine;
  }

  /** Space-local branch-global security plane (`space.sec`). */
  get securityPlane(): SpaceSecurityPlane {
    return this.#securityPlane;
  }

  /** Current monotonic policy epoch for receipt & frontier fencing. */
  get policyEpoch(): number {
    return this.#policyEpoch;
  }

  /** Default CFC §4.6.4.1 cross-space redaction mode for outbound edges. */
  get defaultRedactionMode(): CrossSpaceRedactionMode {
    return this.#defaultRedactionMode;
  }

  /** Advances `policyEpoch` and clears stale CFC caches on policy change. */
  bumpPolicyEpoch(): number {
    this.#policyEpoch += 1;
    this.#cfcEngine.clearCaches();
    return this.#policyEpoch;
  }

  /** Wakes a `COLD` parked store if needed, returning `true` when woken. */
  wakeIfCold(): boolean {
    if (!this.#store.isParkedCold()) {
      return false;
    }
    this.#store.wakeFromCold();
    return true;
  }

  /** Parks this actor's IVM views and backing store in zero-FD `COLD` state. */
  parkCold(): void {
    this.#ivmEngine.evictToCold();
    this.#cfcEngine.clearCaches();
    this.#store.parkCold();
  }

  /**
   * Evaluates a lock-free `VerifyReceiptFresh` watermark check against the
   * space's live `headSeq()`, `policyEpoch`, row `updatedSeq`, and grant.
   */
  verifyReceiptFresh(
    guard: ReceiptFreshGuard,
    nowSec: number,
    counters?: WorkCounters,
  ): ReceiptFreshVerdict {
    this.wakeIfCold();
    const observedHeadSeq = this.#store.headSeq();
    const observedPolicyEpoch = this.#policyEpoch;

    if (
      guard.expectedPolicyEpoch !== undefined &&
      observedPolicyEpoch !== guard.expectedPolicyEpoch
    ) {
      return {
        fresh: false,
        observedHeadSeq,
        observedPolicyEpoch,
        reason:
          `policy epoch changed: expected ${guard.expectedPolicyEpoch}, got ${observedPolicyEpoch}`,
      };
    }

    if (
      guard.expectedHeadSeq !== undefined &&
      observedHeadSeq < guard.expectedHeadSeq
    ) {
      return {
        fresh: false,
        observedHeadSeq,
        observedPolicyEpoch,
        reason:
          `space headSeq behind watermark: expected >= ${guard.expectedHeadSeq}, got ${observedHeadSeq}`,
      };
    }

    if (
      guard.grantId !== undefined &&
      !this.#securityPlane.isGrantAuthorizedNow(guard.grantId, nowSec)
    ) {
      return {
        fresh: false,
        observedHeadSeq,
        observedPolicyEpoch,
        reason: `grant ${guard.grantId} is revoked or expired`,
      };
    }

    const row = this.#store.getTuple(guard.relationId, guard.primaryKey, {
      counters,
    });
    if (row === undefined) {
      return {
        fresh: false,
        observedHeadSeq,
        observedPolicyEpoch,
        reason: `guarded row (${guard.relationId}, ${guard.primaryKey}) absent`,
      };
    }

    if (
      guard.expectedUpdatedSeq !== undefined &&
      row.updatedSeq !== guard.expectedUpdatedSeq
    ) {
      return {
        fresh: false,
        observedHeadSeq,
        observedPolicyEpoch,
        observedRowSeq: row.updatedSeq,
        reason:
          `row updatedSeq changed: expected ${guard.expectedUpdatedSeq}, got ${row.updatedSeq}`,
      };
    }

    return {
      fresh: true,
      observedHeadSeq,
      observedPolicyEpoch,
      observedRowSeq: row.updatedSeq,
    };
  }
}

/** Input parameters for {@link CoHostedActorPool.readCoHostedForeignJoin}. */
export interface CoHostedForeignJoinInput {
  /** Local space DID initiating the join. */
  readonly localSpaceDid: string;

  /** Local relation ID scanned for left-hand tuples. */
  readonly localRelationId: RelationId;

  /** Co-hosted foreign space DID providing right-hand tuples. */
  readonly foreignSpaceDid: string;

  /** Foreign relation ID probed or scanned for matching tuples. */
  readonly foreignRelationId: RelationId;

  /** Slot on the local tuple holding a `CapabilityRef` or key string. */
  readonly localJoinSlotId: SlotId;

  /** Optional foreign slot to match; omits for O(1) primary-key lookup. */
  readonly foreignJoinSlotId?: SlotId;

  /** Viewer context checked against joined confidentiality & integrity. */
  readonly viewerContext: ActorContext;

  /** Optional display/egress boundary override. */
  readonly boundary?: BoundaryProfile;

  /** Optional cross-space grant ID verified lock-free on `foreignActor`. */
  readonly grantId?: string;

  /** Optional lock-free `VerifyReceiptFresh` watermarks on `foreignActor`. */
  readonly receiptGuards?: readonly ReceiptFreshGuard[];

  /** Optional subset of foreign slot indices to project without copying row. */
  readonly projectionSlotIds?: readonly SlotId[];

  /** Optional limit on scanned local rows. */
  readonly localLimit?: number;

  /** Optional isolated user partition on `localActor`. */
  readonly localUserPartitionDid?: string;

  /** Optional isolated user partition on `foreignActor`. */
  readonly foreignUserPartitionDid?: string;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Single joined match returned by {@link CoHostedActorPool.readCoHostedForeignJoin}. */
export interface CoHostedJoinMatch {
  /** Immutable reference to the local `StoredTuple` (zero copy). */
  readonly localTuple: StoredTuple;

  /** Immutable reference to the co-hosted foreign `StoredTuple` (zero copy). */
  readonly foreignTuple: StoredTuple;

  /** Optional zero-copy projected slot slice from `foreignTuple.values`. */
  readonly projectedForeignValues?: readonly ScalarValue[];

  /** Effective joined confidentiality class in `localActor.confInterner`. */
  readonly effectiveConfId: ConfClassId;

  /** Effective integrity record preserved from the foreign tuple. */
  readonly effectiveIntegId: IntegRecordId;
}

/** Result returned by {@link CoHostedActorPool.readCoHostedForeignJoin}. */
export type CoHostedForeignJoinResult =
  | {
    readonly status: "ok";
    readonly matches: readonly CoHostedJoinMatch[];
    readonly foreignHeadSeq: SeqNo;
    readonly foreignPolicyEpoch: number;
    readonly foreignMmrRootHex: string;
    readonly jsonSerializationsPerformed: 0;
    readonly jsonSchemaWalksPerformed: 0;
    readonly elapsedMs: number;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
    readonly matches: readonly [];
    readonly foreignHeadSeq: SeqNo;
    readonly foreignPolicyEpoch: number;
    readonly jsonSerializationsPerformed: 0;
    readonly jsonSchemaWalksPerformed: 0;
    readonly elapsedMs: number;
  };

/** Input parameters for {@link CoHostedActorPool.deliverCrossSpaceCascade}. */
export interface CrossSpaceCascadeInput {
  /** Originating co-hosted space DID. */
  readonly sourceSpaceDid: string;

  /** Target co-hosted space DID receiving the notice or rule trigger. */
  readonly targetSpaceDid: string;

  /** Source tuple or payload carrying CFC labels to redact across spaces. */
  readonly sourceTuple: StoredTuple;

  /** Target relation ID receiving a statement/write or rule trigger. */
  readonly targetRelationId: RelationId;

  /** Cascade mode (`"rule-write"` triggers `AutonomousRuleEngine`; `"statement-notice"` writes directly). */
  readonly kind: "rule-write" | "statement-notice";

  /** Current hop count (`1` for first cross-space step). */
  readonly hopCount: number;

  /** Ordered list of already-visited space DIDs for cycle detection. */
  readonly visitedSpaceDids: readonly string[];

  /** Maximum hop depth allowed (capped at `<= 8`). */
  readonly maxHops?: number;

  /** CFC §4.6.4.1 cross-space label redaction mode. */
  readonly redactionMode?: CrossSpaceRedactionMode;

  /** Target `AutonomousRuleEngine` rule ID when `kind === "rule-write"`. */
  readonly targetRuleId?: string;

  /** Optional target rule handler args when `kind === "rule-write"`. */
  readonly ruleArgs?: readonly VmSidecarValue[];

  /** Acting actor DID for direct `"statement-notice"` commits. */
  readonly actorDid?: string;

  /** Coarse causal timestamp in epoch seconds. */
  readonly nowSec: number;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Outcome of {@link CoHostedActorPool.deliverCrossSpaceCascade}. */
export interface CrossSpaceCascadeResult {
  /** Delivery or circuit-breaker status. */
  readonly status:
    | "delivered"
    | "circuit-broken-cycle"
    | "circuit-broken-max-hops"
    | "refused";

  /** Hop count evaluated at this step. */
  readonly hopCount: number;

  /** Updated visited space chain including `targetSpaceDid` if delivered. */
  readonly visitedSpaceDids: readonly string[];

  /** Redacted `ConfClassId` interned into `targetActor.confInterner`. */
  readonly redactedConfId: ConfClassId;

  /** Committed sequence number on `targetActor`, when committed. */
  readonly committedSeq?: number;

  /** Rule firing results when `kind === "rule-write"`. */
  readonly ruleFireResults: readonly RuleFireResult[];

  /** Measured delivery latency in milliseconds. */
  readonly elapsedMs: number;

  /** Diagnostic reason when not `"delivered"`. */
  readonly reason?: string;
}

/** Options for {@link CoHostedActorPool.fanOutRootSummaryPull}. */
export interface FanOutRootSummaryOptions {
  /** Maximum summary tuples read per space (`16` default). */
  readonly summaryLimit?: number;

  /** Optional display boundary profile override. */
  readonly boundary?: BoundaryProfile;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Per-space summary entry returned by `fanOutRootSummaryPull()`. */
export interface SpaceRootSummaryResult {
  /** Space DID queried. */
  readonly spaceDid: string;

  /** Whether the space existed and passed or failed boundary checks. */
  readonly status: "ok" | "missing";

  /** Whether this pull woke the space from `COLD` zero-FD state. */
  readonly wasCold: boolean;

  /** Live `headSeq()` of the space. */
  readonly headSeq: SeqNo;

  /** Live BLAKE3 MMR root digest of the space. */
  readonly mmrRootHex: string;

  /** Joined confidentiality class across permitted summary tuples. */
  readonly effectiveConfId: ConfClassId;

  /** Cleared root summary tuples visible to `viewerContext`. */
  readonly summaries: readonly StoredTuple[];

  /** Count of tuples withheld by the viewer's CFC boundary. */
  readonly refusedRowCount: number;
}

/** Aggregate result from {@link CoHostedActorPool.fanOutRootSummaryPull}. */
export interface FanOutRootSummaryOutput {
  /** Per-space results in the order of `spaceDids`. */
  readonly results: readonly SpaceRootSummaryResult[];

  /** Number of requested spaces. */
  readonly totalSpaces: number;

  /** Count of spaces woken from `COLD` during this pull. */
  readonly wokenColdSpaces: number;

  /** Total measured wall-clock elapsed time in milliseconds. */
  readonly elapsedMs: number;
}

/** Extracts a join key string from a slot holding a scalar or `CapabilityRef`. */
function extractJoinKey(value: ScalarValue | undefined): string | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value === "string") return value;
  if (isCapabilityRef(value)) return value.handleId;
  if (typeof value === "number" || typeof value === "bigint") {
    return String(value);
  }
  return undefined;
}

function hasSchemaOf(
  store: TupleStore,
): store is TupleStore & {
  schemaOf(id: RelationId): RelationSchema | undefined;
} {
  return "schemaOf" in store && typeof store.schemaOf === "function";
}

function hasRegisteredSchemas(
  store: TupleStore,
): store is TupleStore & {
  registeredSchemas(): readonly RelationSchema[];
} {
  return (
    "registeredSchemas" in store &&
    typeof store.registeredSchemas === "function"
  );
}

function isScalarRecord(
  value: ScalarValue,
): value is { readonly [key: string]: ScalarValue } {
  return (
    isObjectNotArray(value) &&
    !(value instanceof Uint8Array) &&
    !isCapabilityRef(value)
  );
}

/** Resolves a registered `RelationSchema` from any `TupleStore` implementation. */
function lookupStoreRelationSchema(
  store: TupleStore,
  relationId: RelationId,
): RelationSchema | undefined {
  if (hasSchemaOf(store)) {
    return store.schemaOf(relationId);
  }
  if (hasRegisteredSchemas(store)) {
    return store.registeredSchemas().find((s) => s.relationId === relationId);
  }
  return undefined;
}

/**
 * Recursively redacts embedded `CapabilityRef` labels inside `value` for
 * cross-space delivery so source-local `linkConfId` / `linkIntegId` values
 * never leak unredacted into a target space.
 */
function redactScalarValueForCrossSpace(
  value: ScalarValue,
  sourceInterner: ConfClassInterner,
  targetInterner: ConfClassInterner,
  mode: CrossSpaceRedactionMode,
  counters?: WorkCounters,
): ScalarValue {
  if (isCapabilityRef(value)) {
    const redactedSrcConf = sourceInterner.redactForCrossSpace(
      value.linkConfId,
      mode,
      counters,
    );
    const targetLinkConf = redactedSrcConf === PUBLIC_CONF_ID
      ? PUBLIC_CONF_ID
      : targetInterner.intern(
        sourceInterner.clausesOf(redactedSrcConf),
        counters,
      );
    return {
      ...value,
      linkConfId: targetLinkConf,
      linkIntegId: EMPTY_INTEG_ID,
    };
  }
  if (Array.isArray(value)) {
    let changed = false;
    const mapped = value.map((item) => {
      const next = redactScalarValueForCrossSpace(
        item,
        sourceInterner,
        targetInterner,
        mode,
        counters,
      );
      if (next !== item) changed = true;
      return next;
    });
    return changed ? mapped : value;
  }
  if (isScalarRecord(value)) {
    let changed = false;
    const out: Record<string, ScalarValue> = {};
    for (const [k, fieldVal] of Object.entries(value)) {
      const next = redactScalarValueForCrossSpace(
        fieldVal,
        sourceInterner,
        targetInterner,
        mode,
        counters,
      );
      if (next !== fieldVal) changed = true;
      out[k] = next;
    }
    return changed ? out : value;
  }
  return value;
}

/**
 * Translates a `ConfClassId` from `sourceInterner` to `targetInterner` via
 * canonical `InternedConfClause`s, caching per `(sourceSpaceDid, sourceConfId)`.
 */
function translateConfIdWithCache(
  cacheBySpace: Map<string, Map<ConfClassId, ConfClassId>>,
  sourceSpaceDid: string,
  sourceConfId: ConfClassId,
  sourceInterner: ConfClassInterner,
  targetInterner: ConfClassInterner,
  counters?: WorkCounters,
): ConfClassId {
  if (sourceConfId === PUBLIC_CONF_ID) {
    return PUBLIC_CONF_ID;
  }
  let perSpace = cacheBySpace.get(sourceSpaceDid);
  if (perSpace !== undefined) {
    const hit = perSpace.get(sourceConfId);
    if (hit !== undefined) {
      return hit;
    }
  } else {
    perSpace = new Map();
    cacheBySpace.set(sourceSpaceDid, perSpace);
  }
  const clauses = sourceInterner.clausesOf(sourceConfId);
  const translated = targetInterner.intern(clauses, counters);
  perSpace.set(sourceConfId, translated);
  return translated;
}

/**
 * Translates an `IntegRecordId` from `sourceTable` into `targetTable` by
 * re-interning its `hereditary`, `valueBound`, and `provenance` atom slices,
 * caching per `(sourceSpaceDid, sourceIntegId)`.
 */
function translateIntegIdWithCache(
  cacheBySpace: Map<string, Map<IntegRecordId, IntegRecordId>>,
  sourceSpaceDid: string,
  sourceIntegId: IntegRecordId,
  sourceTable: IntegRecordTable,
  targetTable: IntegRecordTable,
): IntegRecordId {
  if (sourceIntegId === EMPTY_INTEG_ID || sourceTable === targetTable) {
    return sourceIntegId;
  }
  let perSpace = cacheBySpace.get(sourceSpaceDid);
  if (perSpace !== undefined) {
    const hit = perSpace.get(sourceIntegId);
    if (hit !== undefined) {
      return hit;
    }
  } else {
    perSpace = new Map();
    cacheBySpace.set(sourceSpaceDid, perSpace);
  }
  const rec = sourceTable.recordOf(sourceIntegId);
  const hereditary = sourceTable.hereditaryAtomsOf(sourceIntegId);
  const valueBound = Array.from(
    rec.valueBound,
    (atomId) => sourceTable.atomOf(atomId),
  );
  const provenance = sourceTable.provenanceAtomsOf(sourceIntegId);
  const translated = targetTable.internRecord({
    hereditary,
    valueBound,
    provenance,
  });
  perSpace.set(sourceIntegId, translated);
  return translated;
}

/**
 * In-process pool sharding independent {@link SpaceActor}s, providing
 * zero-copy co-hosted foreign joins, CFC §4.6.4.1 cross-space cascades, and
 * `100`-space `Weaver` root summary fan-out.
 */
export class CoHostedActorPool {
  readonly #actors = new Map<string, SpaceActor>();
  readonly #confTranslationCache = new Map<
    string,
    Map<string, Map<ConfClassId, ConfClassId>>
  >();
  readonly #integTranslationCache = new Map<
    string,
    Map<string, Map<IntegRecordId, IntegRecordId>>
  >();

  //
  // Instance members
  //

  /** Number of registered co-hosted `SpaceActor`s. */
  get size(): number {
    return this.#actors.size;
  }

  /** Registers `actor` under `actor.spaceDid`. */
  registerActor(actor: SpaceActor): void {
    this.#actors.set(actor.spaceDid, actor);
    this.#invalidateTranslationsForSpace(actor.spaceDid);
  }

  /** Removes a space actor from this pool, returning `true` if present. */
  unregisterActor(spaceDid: string): boolean {
    this.#invalidateTranslationsForSpace(spaceDid);
    return this.#actors.delete(spaceDid);
  }

  /** Returns the registered `SpaceActor` for `spaceDid`, or `undefined`. */
  getActor(spaceDid: string): SpaceActor | undefined {
    return this.#actors.get(spaceDid);
  }

  /** Returns the registered `SpaceActor` for `spaceDid`, throwing if absent. */
  requireActor(spaceDid: string): SpaceActor {
    const actor = this.#actors.get(spaceDid);
    if (actor === undefined) {
      throw new Error(`Unknown SpaceActor ${spaceDid} in CoHostedActorPool`);
    }
    return actor;
  }

  /** Lists all registered space DIDs in insertion order. */
  listSpaceDids(): readonly string[] {
    return [...this.#actors.keys()];
  }

  /**
   * Executes a zero-copy in-process foreign join between two co-hosted
   * `SpaceActor`s (`0` JSON serialization, `0` JSON Schema walks), checking
   * lock-free `VerifyReceiptFresh` watermarks and CFC clearance.
   */
  readCoHostedForeignJoin(
    input: CoHostedForeignJoinInput,
  ): CoHostedForeignJoinResult {
    const startMs = performance.now();
    const localActor = this.requireActor(input.localSpaceDid);
    const foreignActor = this.requireActor(input.foreignSpaceDid);
    localActor.wakeIfCold();
    foreignActor.wakeIfCold();

    const foreignHeadSeq = foreignActor.store.headSeq();
    const foreignPolicyEpoch = foreignActor.policyEpoch;

    if (
      input.grantId !== undefined &&
      !foreignActor.securityPlane.isGrantAuthorizedNow(
        input.grantId,
        input.viewerContext.nowSec,
      )
    ) {
      return {
        status: "refused",
        reason: `foreign grant ${input.grantId} is not active`,
        matches: [],
        foreignHeadSeq,
        foreignPolicyEpoch,
        jsonSerializationsPerformed: 0,
        jsonSchemaWalksPerformed: 0,
        elapsedMs: performance.now() - startMs,
      };
    }

    if (input.receiptGuards !== undefined) {
      for (const guard of input.receiptGuards) {
        const verdict = foreignActor.verifyReceiptFresh(
          guard,
          input.viewerContext.nowSec,
          input.counters,
        );
        if (!verdict.fresh) {
          return {
            status: "refused",
            reason: verdict.reason ?? "receipt freshness check failed",
            matches: [],
            foreignHeadSeq,
            foreignPolicyEpoch,
            jsonSerializationsPerformed: 0,
            jsonSchemaWalksPerformed: 0,
            elapsedMs: performance.now() - startMs,
          };
        }
      }
    }

    const localRows = localActor.store.scanRelation(input.localRelationId, {
      limit: input.localLimit,
      includeUserPartitionDid: input.localUserPartitionDid,
      counters: input.counters,
    });

    let foreignIndex: Map<string, StoredTuple[]> | undefined;
    if (input.foreignJoinSlotId !== undefined) {
      foreignIndex = new Map();
      const foreignRows = foreignActor.store.scanRelation(
        input.foreignRelationId,
        {
          includeUserPartitionDid: input.foreignUserPartitionDid,
          counters: input.counters,
        },
      );
      for (const fRow of foreignRows) {
        const fKey = extractJoinKey(fRow.values[input.foreignJoinSlotId]);
        if (fKey === undefined) continue;
        let bucket = foreignIndex.get(fKey);
        if (bucket === undefined) {
          bucket = [];
          foreignIndex.set(fKey, bucket);
        }
        bucket.push(fRow);
      }
    }

    const boundary = input.boundary ??
      localActor.cfcEngine.createDisplayBoundaryProfile(
        input.viewerContext.viewerPrincipal,
      );
    let translationByTarget = this.#confTranslationCache.get(
      localActor.spaceDid,
    );
    if (translationByTarget === undefined) {
      translationByTarget = new Map();
      this.#confTranslationCache.set(localActor.spaceDid, translationByTarget);
    }
    let integTranslationByTarget = this.#integTranslationCache.get(
      localActor.spaceDid,
    );
    if (integTranslationByTarget === undefined) {
      integTranslationByTarget = new Map();
      this.#integTranslationCache.set(
        localActor.spaceDid,
        integTranslationByTarget,
      );
    }

    const matches: CoHostedJoinMatch[] = [];
    for (const localTuple of localRows) {
      const joinSlotVal = localTuple.values[input.localJoinSlotId];
      const joinKey = extractJoinKey(joinSlotVal);
      if (joinKey === undefined) continue;

      const capLinkConfId = isCapabilityRef(joinSlotVal)
        ? translateConfIdWithCache(
          translationByTarget,
          localActor.spaceDid,
          (joinSlotVal as CapabilityRef).linkConfId,
          localActor.confInterner,
          localActor.confInterner,
          input.counters,
        )
        : PUBLIC_CONF_ID;

      const foreignCandidates: readonly StoredTuple[] =
        foreignIndex !== undefined
          ? (foreignIndex.get(joinKey) ?? [])
          : (() => {
            const hit = foreignActor.store.getTuple(
              input.foreignRelationId,
              joinKey,
              {
                userPartitionDid: input.foreignUserPartitionDid,
                counters: input.counters,
              },
            );
            return hit !== undefined ? [hit] : [];
          })();

      for (const foreignTuple of foreignCandidates) {
        const translatedForeignConf = translateConfIdWithCache(
          translationByTarget,
          foreignActor.spaceDid,
          foreignTuple.header.derivedConfId,
          foreignActor.confInterner,
          localActor.confInterner,
          input.counters,
        );
        const joinedConf = localActor.confInterner.joinConf(
          localActor.confInterner.joinConf(
            localTuple.header.derivedConfId,
            capLinkConfId,
            input.counters,
          ),
          translatedForeignConf,
          input.counters,
        );

        const translatedForeignInteg = translateIntegIdWithCache(
          integTranslationByTarget,
          foreignActor.spaceDid,
          foreignTuple.header.derivedIntegId,
          foreignActor.integTable,
          localActor.integTable,
        );

        const check = localActor.cfcEngine.checkBoundary(
          {
            exchangedConfId: joinedConf,
            derivedIntegId: translatedForeignInteg,
            boundary,
            actorContext: input.viewerContext,
          },
          input.counters,
        );
        if (!check.permitted) {
          continue;
        }

        let projectedForeignValues: ScalarValue[] | undefined;
        if (input.projectionSlotIds !== undefined) {
          projectedForeignValues = [];
          for (const slotId of input.projectionSlotIds) {
            projectedForeignValues.push(foreignTuple.values[slotId] ?? null);
          }
        }

        matches.push({
          localTuple,
          foreignTuple,
          ...(projectedForeignValues !== undefined
            ? { projectedForeignValues }
            : {}),
          effectiveConfId: check.effectiveConfId,
          effectiveIntegId: translatedForeignInteg,
        });
      }
    }

    return {
      status: "ok",
      matches,
      foreignHeadSeq,
      foreignPolicyEpoch,
      foreignMmrRootHex: foreignActor.store.currentMmrRootHex(),
      jsonSerializationsPerformed: 0,
      jsonSchemaWalksPerformed: 0,
      elapsedMs: performance.now() - startMs,
    };
  }

  /**
   * Delivers a cross-space `Statement` notice or `Rule` write from
   * `sourceSpaceDid` to co-hosted `targetSpaceDid`, enforcing CFC §4.6.4.1
   * label redaction, `maxHops <= 8`, and `visitedSpaceDids` cycle detection.
   */
  deliverCrossSpaceCascade(
    input: CrossSpaceCascadeInput,
  ): CrossSpaceCascadeResult {
    const startMs = performance.now();
    const sourceActor = this.requireActor(input.sourceSpaceDid);
    const targetActor = this.requireActor(input.targetSpaceDid);

    const effectiveMaxHops = Math.min(
      input.maxHops ?? MAX_FEDERATED_CASCADE_HOPS,
      MAX_FEDERATED_CASCADE_HOPS,
    );
    if (input.hopCount > effectiveMaxHops) {
      return {
        status: "circuit-broken-max-hops",
        hopCount: input.hopCount,
        visitedSpaceDids: input.visitedSpaceDids,
        redactedConfId: PUBLIC_CONF_ID,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason:
          `hopCount ${input.hopCount} exceeds maxHops ceiling ${effectiveMaxHops}`,
      };
    }

    if (input.visitedSpaceDids.includes(input.targetSpaceDid)) {
      return {
        status: "circuit-broken-cycle",
        hopCount: input.hopCount,
        visitedSpaceDids: input.visitedSpaceDids,
        redactedConfId: PUBLIC_CONF_ID,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason:
          `cycle detected: ${input.targetSpaceDid} already in visitedSpaceDids`,
      };
    }

    sourceActor.wakeIfCold();
    targetActor.wakeIfCold();

    const mode = input.redactionMode ?? sourceActor.defaultRedactionMode;
    const sourceConf = sourceActor.confInterner.joinConf(
      input.sourceTuple.header.derivedConfId,
      sourceActor.confInterner.joinConf(
        input.sourceTuple.header.shapeConfId,
        input.sourceTuple.header.linkCarriedConfId,
        input.counters,
      ),
      input.counters,
    );
    const sourceRedactedConfId = sourceActor.confInterner.redactForCrossSpace(
      sourceConf,
      mode,
      input.counters,
    );
    const redactedClauses: readonly InternedConfClause[] = sourceActor
      .confInterner
      .clausesOf(sourceRedactedConfId);
    const targetRedactedConfId = targetActor.confInterner.intern(
      redactedClauses,
      input.counters,
    );

    const nextVisited = [...input.visitedSpaceDids, input.targetSpaceDid];
    const redactedSlots: TupleSlotMeta[] = input.sourceTuple.slots.map((s) => {
      const slotRedactedSrc = sourceActor.confInterner.redactForCrossSpace(
        s.confId,
        mode,
        input.counters,
      );
      const slotRedactedTarget = targetActor.confInterner.intern(
        sourceActor.confInterner.clausesOf(slotRedactedSrc),
        input.counters,
      );
      return {
        slotId: s.slotId,
        confId: slotRedactedTarget,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: targetActor.store.headSeq() + 1,
        ...(s.expiryEpochSec !== undefined
          ? { expiryEpochSec: s.expiryEpochSec }
          : {}),
      };
    });

    const redactedValues: ScalarValue[] = input.sourceTuple.values.map((v) =>
      redactScalarValueForCrossSpace(
        v,
        sourceActor.confInterner,
        targetActor.confInterner,
        mode,
        input.counters,
      )
    );

    const logicalTargetTuple: Omit<StoredTuple, "encodedBytes"> = {
      relationId: input.targetRelationId,
      descriptorId: input.sourceTuple.descriptorId,
      primaryKey: input.sourceTuple.primaryKey,
      createdSeq: targetActor.store.headSeq() + 1,
      opIdx: 0,
      updatedSeq: targetActor.store.headSeq() + 1,
      header: createRowLabelHeader({
        declaredConfId: targetRedactedConfId,
        declaredIntegId: EMPTY_INTEG_ID,
        derivedConfId: targetRedactedConfId,
        derivedIntegId: EMPTY_INTEG_ID,
        shapeConfId: targetRedactedConfId,
        linkCarriedConfId: PUBLIC_CONF_ID,
      }),
      slots: redactedSlots,
      values: redactedValues,
      ...(input.sourceTuple.issuerDid !== undefined
        ? { issuerDid: input.sourceTuple.issuerDid }
        : {}),
      ...(input.sourceTuple.writerPlanHash !== undefined
        ? { writerPlanHash: input.sourceTuple.writerPlanHash }
        : {}),
    };
    const encodedTargetTuple: StoredTuple = {
      ...logicalTargetTuple,
      encodedBytes: encodeBinaryTuple(logicalTargetTuple),
    };

    if (input.kind === "rule-write") {
      if (input.targetRuleId === undefined) {
        throw new Error(
          `targetRuleId is required for cross-space "rule-write" cascade`,
        );
      }
      const delta: RuleTriggerDelta = {
        relationId: input.targetRelationId,
        primaryKey: encodedTargetTuple.primaryKey,
        weight: 1,
        postImage: encodedTargetTuple,
        seq: targetActor.store.headSeq(),
      };
      targetActor.ruleEngine.enqueueTriggerDeltas(input.targetRuleId, [delta], {
        hopCount: input.hopCount,
      });
      const fireResults = targetActor.ruleEngine.firePending({
        ruleId: input.targetRuleId,
        nowSec: input.nowSec,
        args: input.ruleArgs,
        counters: input.counters,
      });
      const firstResult = fireResults[0];
      if (firstResult !== undefined && firstResult.status !== "fired") {
        return {
          status: "refused",
          hopCount: input.hopCount,
          visitedSpaceDids: nextVisited,
          redactedConfId: targetRedactedConfId,
          ruleFireResults: fireResults,
          elapsedMs: performance.now() - startMs,
          reason: firstResult.reason,
        };
      }
      return {
        status: "delivered",
        hopCount: input.hopCount,
        visitedSpaceDids: nextVisited,
        redactedConfId: targetRedactedConfId,
        committedSeq: firstResult?.committedSeq,
        ruleFireResults: fireResults,
        elapsedMs: performance.now() - startMs,
      };
    }

    const effectiveActorDid = input.actorDid ?? input.sourceSpaceDid;
    const targetSchema = lookupStoreRelationSchema(
      targetActor.store,
      input.targetRelationId,
    );
    if (targetSchema === undefined) {
      return {
        status: "refused",
        hopCount: input.hopCount,
        visitedSpaceDids: nextVisited,
        redactedConfId: targetRedactedConfId,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason:
          `target relation ${input.targetRelationId} is not registered in ${input.targetSpaceDid}`,
      };
    }
    if (targetSchema.tableKind !== "statement") {
      return {
        status: "refused",
        hopCount: input.hopCount,
        visitedSpaceDids: nextVisited,
        redactedConfId: targetRedactedConfId,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason:
          `target relation ${input.targetRelationId} must have tableKind "statement", got "${targetSchema.tableKind}"`,
      };
    }
    if (!targetSchema.announcedAcrossSpaces) {
      return {
        status: "refused",
        hopCount: input.hopCount,
        visitedSpaceDids: nextVisited,
        redactedConfId: targetRedactedConfId,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason:
          `target statement relation ${input.targetRelationId} does not admit cross-space notices`,
      };
    }
    const writeAuth = targetSchema.writeAuthorizedPrincipals;
    const principalAuthorized = writeAuth.includes("*") ||
      (writeAuth.length > 0
        ? effectiveActorDid.length > 0 &&
          writeAuth.includes(effectiveActorDid)
        : targetSchema.tableKind === "statement" &&
          effectiveActorDid.length > 0);
    if (!principalAuthorized) {
      return {
        status: "refused",
        hopCount: input.hopCount,
        visitedSpaceDids: nextVisited,
        redactedConfId: targetRedactedConfId,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason:
          `principal ${effectiveActorDid} is not authorized to write statement relation ${input.targetRelationId}`,
      };
    }
    if (
      !targetActor.confInterner.canFlowStructural(
        targetRedactedConfId,
        targetSchema.sharedPartitionMaxExistenceConfId,
        input.nowSec,
        input.counters,
      )
    ) {
      return {
        status: "refused",
        hopCount: input.hopCount,
        visitedSpaceDids: nextVisited,
        redactedConfId: targetRedactedConfId,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason:
          `statement notice confidentiality (${targetRedactedConfId}) exceeds sharedPartitionMaxExistenceConfId (${targetSchema.sharedPartitionMaxExistenceConfId})`,
      };
    }
    const commitVerdict = targetActor.cfcEngine.verifyCommitAttempt(
      {
        actorContext: {
          viewerPrincipal: effectiveActorDid,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: targetActor.policyEpoch,
          grantEpoch: 1,
          nowSec: input.nowSec,
        },
        writes: [{
          relation: targetSchema,
          writtenConfId: targetRedactedConfId,
          writtenIntegId: EMPTY_INTEG_ID,
          targetMaxConfId: targetSchema.sharedPartitionMaxExistenceConfId,
        }],
      },
      input.counters,
    );
    if (!commitVerdict.permitted) {
      return {
        status: "refused",
        hopCount: input.hopCount,
        visitedSpaceDids: nextVisited,
        redactedConfId: targetRedactedConfId,
        ruleFireResults: [],
        elapsedMs: performance.now() - startMs,
        reason: commitVerdict.refusedReasons.join("; "),
      };
    }

    const wave: CommitWaveInput = {
      eventId:
        `cross-space-notice:${input.sourceSpaceDid}:${input.targetSpaceDid}:${input.hopCount}`,
      actorDid: effectiveActorDid,
      timeSec: input.nowSec,
      partition: { kind: "space" },
      deltas: [{
        relationId: input.targetRelationId,
        tuple: encodedTargetTuple,
        weight: 1,
      }],
      stagedOutboxIntents: [],
    };
    const commitRes = targetActor.store.commitWave(wave, input.counters);
    return {
      status: "delivered",
      hopCount: input.hopCount,
      visitedSpaceDids: nextVisited,
      redactedConfId: targetRedactedConfId,
      committedSeq: commitRes.committedSeq,
      ruleFireResults: [],
      elapsedMs: performance.now() - startMs,
    };
  }

  /**
   * Executes a `Weaver`-style root summary and CFC boundary label pull across
   * `M` independent `SpaceActor`s, waking any `COLD` stores on demand.
   */
  fanOutRootSummaryPull(
    spaceDids: readonly string[],
    relationId: RelationId,
    viewerContext: ActorContext,
    options: FanOutRootSummaryOptions = {},
  ): FanOutRootSummaryOutput {
    const startMs = performance.now();
    const limit = options.summaryLimit ?? 16;
    const counters = options.counters;
    const results: SpaceRootSummaryResult[] = [];
    let wokenColdSpaces = 0;

    for (let i = 0; i < spaceDids.length; i++) {
      const spaceDid = spaceDids[i];
      const actor = this.#actors.get(spaceDid);
      if (actor === undefined) {
        results.push({
          spaceDid,
          status: "missing",
          wasCold: false,
          headSeq: 0,
          mmrRootHex: "",
          effectiveConfId: PUBLIC_CONF_ID,
          summaries: [],
          refusedRowCount: 0,
        });
        continue;
      }

      const wasCold = actor.wakeIfCold();
      if (wasCold) {
        wokenColdSpaces += 1;
      }

      const rows = actor.store.scanRelation(relationId, {
        limit,
        counters,
      });

      const boundary = options.boundary ??
        actor.cfcEngine.createDisplayBoundaryProfile(
          viewerContext.viewerPrincipal,
        );
      const summaries: StoredTuple[] = [];
      let effectiveConfId = PUBLIC_CONF_ID;
      let refusedRowCount = 0;

      for (let r = 0; r < rows.length; r++) {
        const tuple = rows[r];
        const rowConf = tuple.header.derivedConfId;
        if (
          rowConf === PUBLIC_CONF_ID &&
          (boundary.requiredIntegAtoms?.length ?? 0) === 0 &&
          viewerContext.trustsFlowPrecisionVerifier
        ) {
          summaries.push(tuple);
          continue;
        }
        const check = actor.cfcEngine.checkBoundary(
          {
            exchangedConfId: rowConf,
            derivedIntegId: tuple.header.derivedIntegId,
            boundary,
            actorContext: viewerContext,
          },
          counters,
        );
        if (check.permitted) {
          summaries.push(tuple);
          effectiveConfId = actor.confInterner.joinConf(
            effectiveConfId,
            check.effectiveConfId,
            counters,
          );
        } else {
          refusedRowCount += 1;
        }
      }

      results.push({
        spaceDid,
        status: "ok",
        wasCold,
        headSeq: actor.store.headSeq(),
        mmrRootHex: actor.store.currentMmrRootHex(),
        effectiveConfId,
        summaries,
        refusedRowCount,
      });
    }

    return {
      results,
      totalSpaces: spaceDids.length,
      wokenColdSpaces,
      elapsedMs: performance.now() - startMs,
    };
  }

  /** Clears cached target and source label translations referencing `spaceDid`. */
  #invalidateTranslationsForSpace(spaceDid: string): void {
    this.#confTranslationCache.delete(spaceDid);
    for (const bySource of this.#confTranslationCache.values()) {
      bySource.delete(spaceDid);
    }
    this.#integTranslationCache.delete(spaceDid);
    for (const bySource of this.#integTranslationCache.values()) {
      bySource.delete(spaceDid);
    }
  }
}
