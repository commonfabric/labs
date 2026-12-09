/**
 * Autonomous background `Rule` execution engine (`AutonomousRuleEngine`) with
 * sponsor-revocation auto-halt, `on_event` vs. `coalesce` wake modes,
 * eviction-proof CFC §8.9.2 trigger activation journals, partitioned
 * `(ruleId, ceilingConfId)` fuel budgets, confidential `userSeq` routing, and
 * bounded cross-space cascade hop limits (`<= 8`).
 */

import {
  type ActorContext,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import type {
  CommitWaveInput,
  ConfClassId,
  IntegRecordId,
  RelationId,
  RelationSchema,
  RuleManifest,
  SeqNo,
  StagedOutboxIntent,
  StoredTuple,
  TupleStore,
  TypedSsaFunction,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import {
  ByteReader,
  ByteWriter,
  encodeBinaryTuple,
  executeSsaFunctionReference,
  verifySsaFunctionReference,
  type VmLatticeConfig,
  type VmSidecarValue,
} from "../vm/mod.ts";

const MAX_SYSTEM_CASCADE_HOPS = 8;
const DEFAULT_FUEL_WINDOW_SEC = 60;
const TEXT_ENCODER = new TextEncoder();
const TEXT_DECODER = new TextDecoder("utf-8", { fatal: true });

/** Lifecycle status of a registered autonomous `Rule`. */
export type RuleStatus = "active" | "halted-sponsor-revoked";

/** Trigger delta input delivered to `AutonomousRuleEngine`. */
export interface RuleTriggerDelta {
  /** Triggering relation or statement ID. */
  readonly relationId: RelationId;

  /** Triggered row primary key. */
  readonly primaryKey: string;

  /** Signed Z-set delta weight (`+1` insert/update, `-1` retraction). */
  readonly weight: 1 | -1;

  /** Pre-image tuple before the commit, if any. */
  readonly preImage?: StoredTuple;

  /** Post-image tuple after the commit, if any. */
  readonly postImage?: StoredTuple;

  /** Commit sequence number at which this trigger occurred. */
  readonly seq?: SeqNo;
}

/**
 * Eviction-proof CFC §8.9.2 trigger activation record persisted in the
 * activation journal so warm and cold/evicted wakes enforce identical PC bounds.
 */
export interface TriggerActivationRecord {
  /** Unique activation entry identifier. */
  readonly activationId: string;

  /** Target rule identifier. */
  readonly ruleId: string;

  /** Triggering relation ID. */
  readonly triggerRelationId: RelationId;

  /** Triggering row primary key. */
  readonly primaryKey: string;

  /** Pre-image confidentiality class (`PUBLIC_CONF_ID` if none). */
  readonly preImageConfId: ConfClassId;

  /** Pre-image integrity record (`EMPTY_INTEG_ID` if none). */
  readonly preImageIntegId: IntegRecordId;

  /** Post-image confidentiality class (`PUBLIC_CONF_ID` if none). */
  readonly postImageConfId: ConfClassId;

  /** Post-image integrity record (`EMPTY_INTEG_ID` if none). */
  readonly postImageIntegId: IntegRecordId;

  /** Net Z-set weight after `on_event` or `coalesce` reduction. */
  readonly netWeight: number;

  /** Sequence number at which the trigger was recorded. */
  readonly recordedAtSeq: SeqNo;

  /** Cross-space cascade hop depth (`0` for root trigger). */
  readonly hopCount: number;

  /** Whether this activation is pending, fired, cancelled, halted, or refused. */
  status:
    | "pending"
    | "fired"
    | "coalesced-cancelled"
    | "halted-sponsor-revoked"
    | "refused";
}

/** Options passed when registering a rule and its verified handler. */
export interface RegisterRuleOptions {
  /** Schemas of relations written by `handler` for §8.10.2.1 & partition routing. */
  readonly targetRelationSchemas?: readonly RelationSchema[];

  /** Shared-partition existence ceiling (`PUBLIC_CONF_ID` default). */
  readonly sharedPartitionMaxConfId?: ConfClassId;

  /** Fuel budget window width in seconds (`60` default). */
  readonly fuelWindowSec?: number;

  /** Optional outbox target ceiling overrides keyed by `sinkName`. */
  readonly outboxMaxConfBySink?: Readonly<Record<string, ConfClassId>>;
}

/** Result produced by firing one pending activation record. */
export interface RuleFireResult {
  /** Activation ID processed. */
  readonly activationId: string;

  /** Rule ID. */
  readonly ruleId: string;

  /** Outcome status. */
  readonly status:
    | "fired"
    | "halted-sponsor-revoked"
    | "refused"
    | "faulted";

  /** `initialPcConfId` enforced from the §8.9.2 activation record. */
  readonly initialPcConfId: ConfClassId;

  /** `initialPcIntegId` enforced from the §8.9.2 activation record. */
  readonly initialPcIntegId: IntegRecordId;

  /** Partition chosen for committed rule outputs, if fired. */
  readonly partition?:
    | { readonly kind: "space" }
    | { readonly kind: "user"; readonly ownerDid: string };

  /** Committed sequence number (`headSeq` or `userHeadSeq`), if fired. */
  readonly committedSeq?: number;

  /** Exact instruction fuel consumed by this turn. */
  readonly fuelUsed: number;

  /** Committed Z-set deltas produced by this rule firing. */
  readonly outputDeltas: readonly ZSetDelta[];

  /** Staged outbox intents emitted by this rule firing. */
  readonly stagedOutbox: readonly StagedOutboxIntent[];

  /** Diagnostic refusal or fault reason when not `"fired"`. */
  readonly reason?: string;
}

interface RegisteredRule {
  readonly manifest: RuleManifest;
  readonly handler: TypedSsaFunction;
  readonly schemasByRelation: Map<RelationId, RelationSchema>;
  readonly sharedPartitionMaxConfId: ConfClassId;
  readonly fuelWindowSec: number;
  readonly outboxMaxConfBySink: Readonly<Record<string, ConfClassId>>;
  status: RuleStatus;
}

interface FuelWindowBucket {
  windowStartSec: number;
  fuelUsed: number;
}

const ACTIVATION_CHECKPOINT_PLAN = "blake3:rule-activation-journal-v1";

/**
 * Autonomous background `Rule` engine enforcing sponsor revocation checks,
 * `on_event` vs. `coalesce` wakes, eviction-proof §8.9.2 activation journals,
 * partitioned `(ruleId, ceilingConfId)` fuel budgets, confidential `userSeq`
 * routing, and bounded cascade hops (`<= 8`).
 */
export class AutonomousRuleEngine {
  readonly #store: TupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #rules = new Map<string, RegisteredRule>();
  readonly #authorizedSponsors = new Set<string>();
  readonly #activationJournal: TriggerActivationRecord[] = [];
  readonly #fuelBuckets = new Map<string, FuelWindowBucket>();
  #warmRowCache = new Map<string, StoredTuple>();
  #nextActivationId = 1;
  #nextSeqCounter = 1;

  /** Constructs an autonomous rule engine over `store` and `cfcEngine`. */
  constructor(store: TupleStore, cfcEngine: SplitCfcEngine) {
    this.#store = store;
    this.#cfcEngine = cfcEngine;
  }

  //
  // Instance members
  //

  /** Authorizes `sponsorDid` to sponsor active rules. */
  authorizeSponsor(sponsorDid: string): void {
    this.#authorizedSponsors.add(sponsorDid);
  }

  /** Revokes `sponsorDid`, causing any future firing of its rules to halt. */
  revokeSponsor(sponsorDid: string): void {
    this.#authorizedSponsors.delete(sponsorDid);
  }

  /** Returns whether `sponsorDid` currently holds sponsor authorization. */
  isSponsorAuthorized(sponsorDid: string): boolean {
    return this.#authorizedSponsors.has(sponsorDid);
  }

  /** Registers an autonomous rule manifest and its verified `TypedSSA` handler. */
  registerRule(
    manifest: RuleManifest,
    handler: TypedSsaFunction,
    options: RegisterRuleOptions = {},
  ): void {
    if (handler.role !== "handler") {
      throw new Error(
        `Rule ${manifest.ruleId} handler ${handler.name} must have role "handler"`,
      );
    }
    const verifyRes = verifySsaFunctionReference(handler);
    if (!verifyRes.ok) {
      throw new Error(
        `Invalid rule handler ${handler.name}: ${verifyRes.code} (${verifyRes.message})`,
      );
    }
    const schemasByRelation = new Map<RelationId, RelationSchema>();
    for (const s of options.targetRelationSchemas ?? []) {
      schemasByRelation.set(s.relationId, s);
      this.#store.registerSchema(s);
    }
    this.#rules.set(manifest.ruleId, {
      manifest,
      handler,
      schemasByRelation,
      sharedPartitionMaxConfId: options.sharedPartitionMaxConfId ??
        PUBLIC_CONF_ID,
      fuelWindowSec: options.fuelWindowSec ?? DEFAULT_FUEL_WINDOW_SEC,
      outboxMaxConfBySink: options.outboxMaxConfBySink ?? {},
      status: "active",
    });
  }

  /** Returns the current lifecycle status of `ruleId`. */
  ruleStatus(ruleId: string): RuleStatus {
    return this.#requireRule(ruleId).status;
  }

  /** Returns all recorded §8.9.2 trigger activation journal entries. */
  activationJournal(): readonly TriggerActivationRecord[] {
    return this.#activationJournal.map((r) => ({ ...r }));
  }

  /** Returns the fuel consumed in the current window for `(ruleId, ceilingConfId)`. */
  fuelUsedInWindow(
    ruleId: string,
    ceilingConfId: ConfClassId,
    nowSec: number,
  ): number {
    const rule = this.#requireRule(ruleId);
    const windowStart = Math.floor(nowSec / rule.fuelWindowSec) *
      rule.fuelWindowSec;
    const key = `${ruleId}\0${ceilingConfId}`;
    const bucket = this.#fuelBuckets.get(key);
    if (bucket === undefined || bucket.windowStartSec !== windowStart) {
      return 0;
    }
    return bucket.fuelUsed;
  }

  /**
   * Simulates evicting all in-memory caches (`SplitCfcEngine` caches and warm
   * trigger row cache) while preserving the durable §8.9.2 activation journal.
   */
  evictCaches(): void {
    this.#cfcEngine.clearCaches();
    this.#warmRowCache.clear();
  }

  /**
   * Enqueues trigger deltas for `ruleId`, applying `on_event` vs. `coalesce`
   * semantics and persisting durable §8.9.2 `TriggerActivationRecord`s.
   */
  enqueueTriggerDeltas(
    ruleId: string,
    deltas: readonly RuleTriggerDelta[],
    options: { readonly hopCount?: number } = {},
  ): readonly TriggerActivationRecord[] {
    const rule = this.#requireRule(ruleId);
    const hopCount = options.hopCount ?? 0;
    const confInterner = this.#cfcEngine.confInterner;
    const recorded: TriggerActivationRecord[] = [];

    if (rule.manifest.wakeMode === "on_event") {
      for (const d of deltas) {
        const entry = this.#appendActivationRecord({
          ruleId,
          triggerRelationId: d.relationId,
          primaryKey: d.primaryKey,
          preImageConfId: d.preImage !== undefined
            ? this.#tupleConf(d.preImage)
            : PUBLIC_CONF_ID,
          preImageIntegId: d.preImage !== undefined
            ? d.preImage.header.derivedIntegId
            : EMPTY_INTEG_ID,
          postImageConfId: d.postImage !== undefined
            ? this.#tupleConf(d.postImage)
            : PUBLIC_CONF_ID,
          postImageIntegId: d.postImage !== undefined
            ? d.postImage.header.derivedIntegId
            : EMPTY_INTEG_ID,
          netWeight: d.weight,
          recordedAtSeq: d.seq ?? this.#store.headSeq(),
          hopCount,
          status: "pending",
        });
        if (d.postImage !== undefined) {
          this.#warmRowCache.set(
            `${d.relationId}\0${d.primaryKey}`,
            d.postImage,
          );
        }
        recorded.push(entry);
      }
      this.#persistJournalCheckpoint();
      return recorded;
    }

    // Coalesce mode: reduce opposing +1 / -1 deltas on the same key before firing.
    const grouped = new Map<
      string,
      {
        readonly relationId: RelationId;
        readonly primaryKey: string;
        preImageConfId: ConfClassId;
        preImageIntegId: IntegRecordId;
        hasPre: boolean;
        postImageConfId: ConfClassId;
        postImageIntegId: IntegRecordId;
        hasPost: boolean;
        netWeight: number;
        recordedAtSeq: SeqNo;
      }
    >();

    for (const d of deltas) {
      const k = `${d.relationId}\0${d.primaryKey}`;
      let agg = grouped.get(k);
      if (agg === undefined) {
        agg = {
          relationId: d.relationId,
          primaryKey: d.primaryKey,
          preImageConfId: d.preImage !== undefined
            ? this.#tupleConf(d.preImage)
            : PUBLIC_CONF_ID,
          preImageIntegId: d.preImage !== undefined
            ? d.preImage.header.derivedIntegId
            : EMPTY_INTEG_ID,
          hasPre: d.preImage !== undefined,
          postImageConfId: d.postImage !== undefined
            ? this.#tupleConf(d.postImage)
            : PUBLIC_CONF_ID,
          postImageIntegId: d.postImage !== undefined
            ? d.postImage.header.derivedIntegId
            : EMPTY_INTEG_ID,
          hasPost: d.postImage !== undefined,
          netWeight: 0,
          recordedAtSeq: d.seq ?? this.#store.headSeq(),
        };
        grouped.set(k, agg);
      } else {
        if (d.preImage !== undefined) {
          agg.preImageConfId = confInterner.joinConf(
            agg.preImageConfId,
            this.#tupleConf(d.preImage),
          );
          agg.preImageIntegId = agg.hasPre
            ? this.#cfcEngine.integTable.meetBranchPc(
              agg.preImageIntegId,
              d.preImage.header.derivedIntegId,
            )
            : d.preImage.header.derivedIntegId;
          agg.hasPre = true;
        }
        if (d.postImage !== undefined) {
          agg.postImageConfId = confInterner.joinConf(
            agg.postImageConfId,
            this.#tupleConf(d.postImage),
          );
          agg.postImageIntegId = agg.hasPost
            ? this.#cfcEngine.integTable.meetBranchPc(
              agg.postImageIntegId,
              d.postImage.header.derivedIntegId,
            )
            : d.postImage.header.derivedIntegId;
          agg.hasPost = true;
        }
        agg.recordedAtSeq = Math.max(
          agg.recordedAtSeq,
          d.seq ?? this.#store.headSeq(),
        );
      }
      agg.netWeight += d.weight;
      if (d.postImage !== undefined) {
        this.#warmRowCache.set(k, d.postImage);
      }
    }

    for (const agg of grouped.values()) {
      const entry = this.#appendActivationRecord({
        ruleId,
        triggerRelationId: agg.relationId,
        primaryKey: agg.primaryKey,
        preImageConfId: agg.preImageConfId,
        preImageIntegId: agg.preImageIntegId,
        postImageConfId: agg.postImageConfId,
        postImageIntegId: agg.postImageIntegId,
        netWeight: agg.netWeight,
        recordedAtSeq: agg.recordedAtSeq,
        hopCount,
        status: agg.netWeight === 0 ? "coalesced-cancelled" : "pending",
      });
      recorded.push(entry);
    }
    this.#persistJournalCheckpoint();
    return recorded;
  }

  /**
   * Fires all pending activation records (optionally filtered to `ruleId`),
   * checking sponsor authorization, §8.9.2 activation PC bounds, partitioned
   * fuel budgets, and `maxHops <= 8`.
   */
  firePending(
    options: {
      readonly ruleId?: string;
      readonly nowSec?: number;
      readonly args?: readonly VmSidecarValue[];
      readonly counters?: WorkCounters;
    } = {},
  ): readonly RuleFireResult[] {
    const nowSec = options.nowSec ?? 1000;
    const results: RuleFireResult[] = [];
    this.#restoreJournalFromCheckpointIfNeeded();

    for (const record of this.#activationJournal) {
      if (record.status !== "pending") continue;
      if (options.ruleId !== undefined && record.ruleId !== options.ruleId) {
        continue;
      }
      const res = this.#fireOneRecord(
        record,
        nowSec,
        options.args,
        options.counters,
      );
      results.push(res);
    }
    this.#persistJournalCheckpoint();
    return results;
  }

  /**
   * Executes a multi-hop cascade from `sourceRuleId` through `downstreamRuleIds`,
   * enforcing `hopCount <= Math.min(maxHops, 8)` as a cycle circuit breaker.
   */
  runCascadeStep(
    ruleId: string,
    deltas: readonly RuleTriggerDelta[],
    hopCount: number,
    nowSec = 1000,
    counters?: WorkCounters,
  ): readonly RuleFireResult[] {
    this.enqueueTriggerDeltas(ruleId, deltas, { hopCount });
    return this.firePending({ ruleId, nowSec, counters });
  }

  /** Helper executing one `TriggerActivationRecord`. */
  #fireOneRecord(
    record: TriggerActivationRecord,
    nowSec: number,
    explicitArgs?: readonly VmSidecarValue[],
    counters?: WorkCounters,
  ): RuleFireResult {
    const rule = this.#requireRule(record.ruleId);
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;

    // Derive handler initial PC directly from the §8.9.2 activation record.
    const initialPcConfId = confInterner.joinConf(
      record.preImageConfId,
      record.postImageConfId,
      counters,
    );
    const initialPcIntegId = this.#initialPcInteg(record);

    // 1. Check sponsor authorization before every firing.
    if (!this.isSponsorAuthorized(rule.manifest.sponsorDid)) {
      rule.status = "halted-sponsor-revoked";
      record.status = "halted-sponsor-revoked";
      return {
        activationId: record.activationId,
        ruleId: record.ruleId,
        status: "halted-sponsor-revoked",
        initialPcConfId,
        initialPcIntegId,
        fuelUsed: 0,
        outputDeltas: [],
        stagedOutbox: [],
        reason: `sponsor ${rule.manifest.sponsorDid} revoked`,
      };
    }

    // 2. Enforce cross-space cascade hop limit <= Math.min(maxHops, 8).
    const maxAllowedHops = Math.min(
      rule.manifest.maxHops,
      MAX_SYSTEM_CASCADE_HOPS,
    );
    if (record.hopCount > maxAllowedHops) {
      record.status = "refused";
      return {
        activationId: record.activationId,
        ruleId: record.ruleId,
        status: "refused",
        initialPcConfId,
        initialPcIntegId,
        fuelUsed: 0,
        outputDeltas: [],
        stagedOutbox: [],
        reason:
          `MAX_HOPS_EXCEEDED: hop ${record.hopCount} exceeds limit ${maxAllowedHops}`,
      };
    }

    // 3. Check partitioned (ruleId, ceilingConfId) fuel budget.
    const fuelKey = `${record.ruleId}\0${initialPcConfId}`;
    const windowStart = Math.floor(nowSec / rule.fuelWindowSec) *
      rule.fuelWindowSec;
    let fuelBucket = this.#fuelBuckets.get(fuelKey);
    if (fuelBucket === undefined || fuelBucket.windowStartSec !== windowStart) {
      fuelBucket = { windowStartSec: windowStart, fuelUsed: 0 };
      this.#fuelBuckets.set(fuelKey, fuelBucket);
    }
    if (fuelBucket.fuelUsed >= rule.manifest.fuelBudgetPerWindow) {
      record.status = "refused";
      return {
        activationId: record.activationId,
        ruleId: record.ruleId,
        status: "refused",
        initialPcConfId,
        initialPcIntegId,
        fuelUsed: 0,
        outputDeltas: [],
        stagedOutbox: [],
        reason:
          `FUEL_BUDGET_EXCEEDED for (${record.ruleId}, ${initialPcConfId})`,
      };
    }

    // 4. Prepare baseTuples and args for ReferenceInterpreter.
    const baseTuples: StoredTuple[] = [];
    for (const relId of rule.handler.declaredReadRelations) {
      for (
        const t of this.#store.scanRelation(relId, {
          includeUserPartitionDid: rule.manifest.sponsorDid,
          counters,
        })
      ) {
        baseTuples.push(t);
      }
    }

    const args = this.#resolveHandlerArgs(
      rule.handler,
      record,
      initialPcConfId,
      initialPcIntegId,
      explicitArgs,
    );

    const exec = executeSsaFunctionReference({
      func: rule.handler,
      eventId: `rule:${record.ruleId}:${record.activationId}`,
      commitSeq: this.#nextSeqCounter++,
      args,
      baseTuples,
      lattice: this.#buildLatticeForRule(
        baseTuples,
        initialPcConfId,
        initialPcIntegId,
        rule,
        counters,
      ),
    });

    if (!exec.ok) {
      record.status = "refused";
      const isCfcRefusal = exec.fault?.code === "ConfidentialControlFlowLeak";
      return {
        activationId: record.activationId,
        ruleId: record.ruleId,
        status: isCfcRefusal ? "refused" : "faulted",
        initialPcConfId,
        initialPcIntegId,
        fuelUsed: exec.fuelUsed,
        outputDeltas: [],
        stagedOutbox: [],
        reason: isCfcRefusal
          ? `CFC_FLOW_VIOLATION: ${exec.fault?.message ?? "flow refused"}`
          : `${exec.fault?.code ?? "Fault"}: ${
            exec.fault?.message ?? "handler faulted"
          }`,
      };
    }

    if (
      fuelBucket.fuelUsed + exec.fuelUsed > rule.manifest.fuelBudgetPerWindow
    ) {
      record.status = "refused";
      return {
        activationId: record.activationId,
        ruleId: record.ruleId,
        status: "refused",
        initialPcConfId,
        initialPcIntegId,
        fuelUsed: exec.fuelUsed,
        outputDeltas: [],
        stagedOutbox: [],
        reason:
          `FUEL_BUDGET_EXCEEDED for (${record.ruleId}, ${initialPcConfId})`,
      };
    }
    fuelBucket.fuelUsed += exec.fuelUsed;

    // 5. Enforce §8.9.2 initialPcConfId & initialPcIntegId across all writes and outbox.
    const actorContext: ActorContext = {
      viewerPrincipal: rule.manifest.sponsorDid,
      trustsFlowPrecisionVerifier: true,
      viewerEpoch: 1,
      policyEpoch: 1,
      grantEpoch: 1,
      nowSec,
    };

    const stampedTuples: StoredTuple[] = [];
    for (const wt of exec.writtenTuples) {
      const effectiveConf = confInterner.joinConf(
        initialPcConfId,
        wt.header.derivedConfId,
        counters,
      );
      const effectiveShape = confInterner.joinConf(
        initialPcConfId,
        wt.header.shapeConfId,
        counters,
      );
      const effectiveInteg = initialPcIntegId === EMPTY_INTEG_ID
        ? wt.header.derivedIntegId
        : integTable.meetBranchPc(wt.header.derivedIntegId, initialPcIntegId);

      const schema = rule.schemasByRelation.get(wt.relationId);
      const targetCeiling = schema?.sharedPartitionMaxExistenceConfId ??
        wt.header.declaredConfId;

      if (
        !confInterner.canFlowStructural(
          effectiveConf,
          targetCeiling,
          nowSec,
          counters,
        )
      ) {
        record.status = "refused";
        return {
          activationId: record.activationId,
          ruleId: record.ruleId,
          status: "refused",
          initialPcConfId,
          initialPcIntegId,
          fuelUsed: exec.fuelUsed,
          outputDeltas: [],
          stagedOutbox: [],
          reason:
            `CFC_FLOW_VIOLATION: rule PC (${initialPcConfId}) cannot flow to target ceiling (${targetCeiling})`,
        };
      }

      if (schema !== undefined) {
        const verdict = this.#cfcEngine.verifyCommitAttempt(
          {
            actorContext,
            pcConfId: initialPcConfId,
            pcIntegId: initialPcIntegId,
            writes: [{
              relation: schema,
              writtenConfId: wt.header.derivedConfId,
              writtenIntegId: wt.header.derivedIntegId,
              targetMaxConfId: targetCeiling,
            }],
          },
          counters,
        );
        if (!verdict.permitted) {
          record.status = "refused";
          return {
            activationId: record.activationId,
            ruleId: record.ruleId,
            status: "refused",
            initialPcConfId,
            initialPcIntegId,
            fuelUsed: exec.fuelUsed,
            outputDeltas: [],
            stagedOutbox: [],
            reason: verdict.refusedReasons.join("; "),
          };
        }
      }

      const logical: Omit<StoredTuple, "encodedBytes"> = {
        ...wt,
        header: {
          ...wt.header,
          derivedConfId: effectiveConf,
          shapeConfId: effectiveShape,
          derivedIntegId: effectiveInteg,
        },
      };
      stampedTuples.push({
        ...logical,
        encodedBytes: encodeBinaryTuple(logical),
      });
    }

    const stampedOutbox: StagedOutboxIntent[] = [];
    for (const intent of exec.stagedOutbox) {
      const effectiveOutboxConf = confInterner.joinConf(
        initialPcConfId,
        intent.payloadConfId,
        counters,
      );
      const sinkCeiling = rule.outboxMaxConfBySink[intent.sinkName] ??
        PUBLIC_CONF_ID;
      if (
        !confInterner.canFlowStructural(
          effectiveOutboxConf,
          sinkCeiling,
          nowSec,
          counters,
        )
      ) {
        record.status = "refused";
        return {
          activationId: record.activationId,
          ruleId: record.ruleId,
          status: "refused",
          initialPcConfId,
          initialPcIntegId,
          fuelUsed: exec.fuelUsed,
          outputDeltas: [],
          stagedOutbox: [],
          reason:
            `CFC_FLOW_VIOLATION: rule PC (${initialPcConfId}) cannot flow to outbox sink ${intent.sinkName} ceiling (${sinkCeiling})`,
        };
      }
      stampedOutbox.push({
        ...intent,
        payloadConfId: effectiveOutboxConf,
        payloadIntegId: initialPcIntegId === EMPTY_INTEG_ID
          ? intent.payloadIntegId
          : integTable.meetBranchPc(intent.payloadIntegId, initialPcIntegId),
      });
    }

    // 6. Route confidential rules onto sponsorDid's isolated user partition.
    const flowsToShared = confInterner.canFlowStructural(
      initialPcConfId,
      rule.sharedPartitionMaxConfId,
      nowSec,
      counters,
    );
    const partition: CommitWaveInput["partition"] = flowsToShared
      ? { kind: "space" }
      : { kind: "user", ownerDid: rule.manifest.sponsorDid };

    const deltas: ZSetDelta[] = [];
    for (const t of stampedTuples) {
      deltas.push({ relationId: t.relationId, tuple: t, weight: 1 });
    }
    for (const del of exec.deletedKeys) {
      const existing = this.#store.getTuple(del.relationId, del.primaryKey, {
        userPartitionDid: partition.kind === "user"
          ? partition.ownerDid
          : undefined,
        counters,
      });
      if (existing !== undefined) {
        deltas.push({
          relationId: del.relationId,
          tuple: existing,
          weight: -1,
        });
      }
    }

    const commitRes = this.#store.commitWave(
      {
        eventId: `rule-fire:${record.ruleId}:${record.activationId}`,
        actorDid: rule.manifest.sponsorDid,
        timeSec: nowSec,
        partition,
        deltas,
        stagedOutboxIntents: stampedOutbox,
      },
      counters,
    );

    record.status = "fired";
    return {
      activationId: record.activationId,
      ruleId: record.ruleId,
      status: "fired",
      initialPcConfId,
      initialPcIntegId,
      partition,
      committedSeq: commitRes.committedSeq,
      fuelUsed: exec.fuelUsed,
      outputDeltas: deltas,
      stagedOutbox: stampedOutbox,
    };
  }

  /** Helper returning `RegisteredRule` or throwing if unknown. */
  #requireRule(ruleId: string): RegisteredRule {
    const rule = this.#rules.get(ruleId);
    if (rule === undefined) {
      throw new Error(`Unknown rule ${ruleId}`);
    }
    return rule;
  }

  /** Helper extracting full row confidentiality class. */
  #tupleConf(tuple: StoredTuple): ConfClassId {
    const confInterner = this.#cfcEngine.confInterner;
    return confInterner.joinConf(
      tuple.header.derivedConfId,
      confInterner.joinConf(
        tuple.header.shapeConfId,
        tuple.header.linkCarriedConfId,
      ),
    );
  }

  /** Helper computing initial PC integrity from §8.9.2 activation record. */
  #initialPcInteg(record: TriggerActivationRecord): IntegRecordId {
    if (
      record.preImageIntegId !== EMPTY_INTEG_ID &&
      record.postImageIntegId !== EMPTY_INTEG_ID
    ) {
      return this.#cfcEngine.integTable.meetBranchPc(
        record.preImageIntegId,
        record.postImageIntegId,
      );
    }
    return record.postImageIntegId !== EMPTY_INTEG_ID
      ? record.postImageIntegId
      : record.preImageIntegId;
  }

  /** Helper appending one activation record to the durable journal. */
  #appendActivationRecord(
    fields: Omit<TriggerActivationRecord, "activationId">,
  ): TriggerActivationRecord {
    const entry: TriggerActivationRecord = {
      activationId: `act:${this.#nextActivationId++}`,
      ...fields,
    };
    this.#activationJournal.push(entry);
    return entry;
  }

  /** Helper preparing handler positional arguments matching `paramTypes`. */
  #resolveHandlerArgs(
    handler: TypedSsaFunction,
    record: TriggerActivationRecord,
    initialPcConfId: ConfClassId,
    initialPcIntegId: IntegRecordId,
    explicitArgs?: readonly VmSidecarValue[],
  ): readonly VmSidecarValue[] {
    if (explicitArgs !== undefined) {
      return explicitArgs;
    }
    if (handler.paramTypes.length === 0) {
      return [];
    }
    if (
      handler.paramTypes.length === 1 &&
      handler.paramTypes[0] === "utf8"
    ) {
      return [{
        confId: initialPcConfId,
        integId: initialPcIntegId,
        value: record.primaryKey,
      }];
    }
    return [];
  }

  /** Helper building `VmLatticeConfig` over known confidentiality/integrity IDs. */
  #buildLatticeForRule(
    baseTuples: readonly StoredTuple[],
    initialPcConfId: ConfClassId,
    initialPcIntegId: IntegRecordId,
    rule: RegisteredRule,
    counters?: WorkCounters,
  ): VmLatticeConfig {
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const confSet = new Set<ConfClassId>([
      PUBLIC_CONF_ID,
      initialPcConfId,
      rule.sharedPartitionMaxConfId,
    ]);
    const integSet = new Set<IntegRecordId>([
      EMPTY_INTEG_ID,
      initialPcIntegId,
    ]);
    for (const s of rule.schemasByRelation.values()) {
      confSet.add(s.sharedPartitionMaxExistenceConfId);
      for (const col of s.columns) {
        if (col.declaredConfId !== undefined) confSet.add(col.declaredConfId);
      }
    }
    for (const inst of rule.handler.instructions) {
      if ("targetMaxConfId" in inst) {
        confSet.add(inst.targetMaxConfId);
      }
    }
    for (const t of baseTuples) {
      confSet.add(t.header.derivedConfId);
      confSet.add(t.header.shapeConfId);
      confSet.add(t.header.declaredConfId);
      integSet.add(t.header.derivedIntegId);
    }

    const confs = [...confSet];
    const integs = [...integSet];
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

  /** Helper persisting the activation journal into `TupleStore` checkpoint. */
  #persistJournalCheckpoint(): void {
    if (this.#store.isParkedCold()) return;
    const w = new ByteWriter(256);
    const bytes = TEXT_ENCODER.encode(JSON.stringify(this.#activationJournal));
    w.writeBytes(bytes);
    this.#store.saveMatCheckpoint(
      "__rule_activation_journal__",
      ACTIVATION_CHECKPOINT_PLAN,
      this.#store.headSeq(),
      w.toUint8Array(),
    );
  }

  /** Helper restoring activation journal if memory was cleared while checkpointed. */
  #restoreJournalFromCheckpointIfNeeded(): void {
    if (this.#activationJournal.length > 0 || this.#store.isParkedCold()) {
      return;
    }
    const cp = this.#store.loadMatCheckpoint(
      "__rule_activation_journal__",
      ACTIVATION_CHECKPOINT_PLAN,
    );
    if (cp === undefined) return;
    const r = new ByteReader(cp.payload);
    const jsonBytes = r.readBytes();
    const parsed = JSON.parse(
      TEXT_DECODER.decode(jsonBytes),
    ) as TriggerActivationRecord[];
    for (const item of parsed) {
      this.#activationJournal.push(item);
    }
  }
}
