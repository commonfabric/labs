/**
 * Split security planes (`SpaceSecurityPlane` branch-global `space.sec`),
 * domain-gated `LinearNullifierSet`, CFC §8.10.7 `OutboxDispatcher`, `2f + 1`
 * `WitnessQuorumFence`, `TimelineBranchOverlay`, multiplayer `applyUserUndo`,
 * CFC §8.12.10 `applyOwnerSpaceRecovery`, and `SchemaEvolutionEngine`.
 */

import { CFC_ATOM_TYPE, type CfcAtom } from "@commonfabric/api/cfc";
import { deepEqual } from "@commonfabric/js-values/deep-equal";

import { blake3 } from "@noble/hashes/blake3.js";

import type {
  ColumnKind,
  CommitWaveInput,
  CommitWaveResult,
  ConfClassId,
  EgressOutcomeRecord,
  FieldUid,
  IntegRecordId,
  RelationId,
  RelationSchema,
  ScalarValue,
  SeqNo,
  StagedOutboxIntent,
  StoredTuple,
  TupleSlotMeta,
  TupleStore,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import {
  type ConfClassInterner,
  DeclaredPolicyRatchet,
  EMPTY_INTEG_ID,
  type IntegRecordTable,
  PUBLIC_CONF_ID,
} from "../cfc/mod.ts";
import {
  ByteWriter,
  encodeBinaryTuple,
  ProjectionLayoutCache,
} from "../vm/mod.ts";
import { bytesToHex } from "./mmr-slotted-store.ts";

const TEXT_ENCODER = new TextEncoder();

/** Extended `TupleStore` contract supporting historical pre-image & PITR reads. */
export interface HistoryCapableTupleStore extends TupleStore {
  /** Returns the pre-image prior to `seq` (`null` if created at `seq`, `undefined` if untouched). */
  readPreImageAtSeq(
    relationId: RelationId,
    primaryKey: string,
    seq: SeqNo,
  ): StoredTuple | null | undefined;

  /** Reconstructs the shared-partition live snapshot as of `targetSeq`. */
  readSnapshotAtSeq(targetSeq: SeqNo): readonly StoredTuple[];

  /** Returns all registered relation schemas in deterministic order. */
  registeredSchemas(): readonly RelationSchema[];
}

/** Error thrown when a low-confidentiality caller probes a protected nullifier domain. */
export class NullifierProbeDeniedError extends Error {
  /** Constructs an instance describing the denied nullifier domain access. */
  constructor(message: string) {
    super(message);
    this.name = "NullifierProbeDeniedError";
  }
}

/** Error thrown when a single-use linear nullifier is consumed more than once. */
export class LinearNullifierAlreadyConsumedError extends Error {
  /** Constructs an instance describing the double-consume violation. */
  constructor(message: string) {
    super(message);
    this.name = "LinearNullifierAlreadyConsumedError";
  }
}

/** Error thrown when mutations or outbox dispatches hit a recovery fence. */
export class RecoveryFenceError extends Error {
  /** Constructs an instance describing the active recovery fence. */
  constructor(message: string) {
    super(message);
    this.name = "RecoveryFenceError";
  }
}

/** Error thrown when `2f + 1` witness quorum verification fails. */
export class WitnessQuorumError extends Error {
  /** Constructs an instance describing the quorum verification failure. */
  constructor(message: string) {
    super(message);
    this.name = "WitnessQuorumError";
  }
}

/** Error thrown when `applyUserUndo` encounters a concurrent CAS mismatch. */
export class UndoCasMismatchError extends Error {
  /** Constructs an instance describing the CAS mismatch. */
  constructor(message: string) {
    super(message);
    this.name = "UndoCasMismatchError";
  }
}

/** Error thrown when non-owner recovery is attempted. */
export class UnauthorizedRecoveryError extends Error {
  /** Constructs an instance describing the unauthorized recovery attempt. */
  constructor(message: string) {
    super(message);
    this.name = "UnauthorizedRecoveryError";
  }
}

/** Error thrown when a PITR snapshot fails a tightened `requiredIntegFloor`. */
export class RecoveryFloorViolationError extends Error {
  /** Constructs an instance describing the integrity floor violation. */
  constructor(message: string) {
    super(message);
    this.name = "RecoveryFloorViolationError";
  }
}

/** Error thrown when a retired `fieldUid` is reused in a subsequent schema. */
export class FieldUidReuseError extends Error {
  /** Constructs an instance describing the forbidden `fieldUid` reuse. */
  constructor(message: string) {
    super(message);
    this.name = "FieldUidReuseError";
  }
}

/** Error thrown on incompatible schema lineage evolution. */
export class SchemaLineageError extends Error {
  /** Constructs an instance describing the lineage incompatibility. */
  constructor(message: string) {
    super(message);
    this.name = "SchemaLineageError";
  }
}

/** Error thrown when a reader/writer `readBasis` lags behind `pieceCodeEpoch`. */
export class ReadBasisStaleEpochError extends Error {
  /** Constructs an instance describing the stale `pieceCodeEpoch`. */
  constructor(message: string) {
    super(message);
    this.name = "ReadBasisStaleEpochError";
  }
}

/** Error thrown when pre-upgrade tuples fail tightened `requiredIntegFloor`s. */
export class IntegrityFloorLaunderingError extends Error {
  /** Constructs an instance describing the prevented floor laundering. */
  constructor(message: string) {
    super(message);
    this.name = "IntegrityFloorLaunderingError";
  }
}

/** Error thrown when breaking verb evolution lacks a `ScopedBreakCertificate`. */
export class VerbEvolutionError extends Error {
  /** Constructs an instance describing the breaking verb evolution. */
  constructor(message: string) {
    super(message);
    this.name = "VerbEvolutionError";
  }
}

//
// Branch-Global Space Security Plane (`space.sec`)
//

/** ACL membership interval tracked in `SpaceSecurityPlane`. */
export interface AclMembershipRecord {
  /** Principal DID granted the role. */
  readonly principalDid: string;

  /** Role name (`"owner"`, `"writer"`, `"reader"`, etc.). */
  readonly role: string;

  /** Inclusive security sequence where this membership became effective. */
  readonly effectiveFromSecSeq: number;

  /** Exclusive security sequence where this membership was revoked, if any. */
  revokedAtSecSeq?: number;
}

/** `CfcGrant` interval tracked in `SpaceSecurityPlane`. */
export interface SpaceCfcGrantRecord {
  /** Unique grant identifier. */
  readonly grantId: string;

  /** Principal DID receiving the grant. */
  readonly granteeDid: string;

  /** Capability or resource scope string. */
  readonly resource: string;

  /** Optional epoch second expiry deadline. */
  readonly expiresAtSec?: number;

  /** Whether the grant may only be used once. */
  readonly singleUse?: boolean;

  /** Inclusive security sequence where the grant became active. */
  readonly effectiveFromSecSeq: number;

  /** Exclusive security sequence where the grant was revoked, if any. */
  revokedAtSecSeq?: number;
}

/** Long-lived intent cancellation interval tracked in `SpaceSecurityPlane`. */
export interface LongIntentRecord {
  /** Intent identifier. */
  readonly intentId: string;

  /** Acting principal DID that registered the intent. */
  readonly actorDid: string;

  /** Inclusive security sequence where the intent started. */
  readonly effectiveFromSecSeq: number;

  /** Exclusive security sequence where the intent was cancelled, if any. */
  cancelledAtSecSeq?: number;

  /** Optional cancellation reason. */
  cancelReason?: string;
}

/** Ingest channel interval tracked in `SpaceSecurityPlane`. */
export interface IngestChannelRecord {
  /** Channel identifier. */
  readonly channelId: string;

  /** Owning principal DID for the ingest channel. */
  readonly ownerDid: string;

  /** Inclusive security sequence where the channel opened. */
  readonly effectiveFromSecSeq: number;

  /** Exclusive security sequence where the channel was revoked, if any. */
  revokedAtSecSeq?: number;

  /** Optional revocation reason. */
  revokeReason?: string;
}

/**
 * Branch-global security plane (`space.sec`) storing ACL memberships,
 * `CfcGrant`s, `LongIntent` cancellations, and `IngestChannel` revocations with
 * `(effectiveFromSecSeq, revokedAtSecSeq?)` intervals so live operations
 * enforce *now* while historical audit replay verifies *then*.
 */
export class SpaceSecurityPlane {
  #secSeq = 0;
  readonly #acls: AclMembershipRecord[] = [];
  readonly #grants = new Map<string, SpaceCfcGrantRecord>();
  readonly #longIntents = new Map<string, LongIntentRecord>();
  readonly #ingestChannels = new Map<string, IngestChannelRecord>();

  //
  // Instance members
  //

  /** Current monotonic security-plane sequence number. */
  get headSecSeq(): number {
    return this.#secSeq;
  }

  /** Grants `role` to `principalDid` and returns the effective `secSeq`. */
  grantAcl(principalDid: string, role: string): number {
    this.#secSeq += 1;
    this.#acls.push({
      principalDid,
      role,
      effectiveFromSecSeq: this.#secSeq,
    });
    return this.#secSeq;
  }

  /**
   * Revokes active `role` membership for `principalDid`, preserving historical
   * intervals for audit replay, and returns the revocation `secSeq`.
   */
  revokeAcl(principalDid: string, role: string): number | undefined {
    let revokedAny = false;
    const nextSeq = this.#secSeq + 1;
    for (const entry of this.#acls) {
      if (
        entry.principalDid === principalDid &&
        entry.role === role &&
        entry.revokedAtSecSeq === undefined
      ) {
        entry.revokedAtSecSeq = nextSeq;
        revokedAny = true;
      }
    }
    if (!revokedAny) return undefined;
    this.#secSeq = nextSeq;
    return this.#secSeq;
  }

  /** Enforces live authorization (*now*) for `(principalDid, role)`. */
  isAuthorizedNow(principalDid: string, role: string): boolean {
    return this.#acls.some(
      (entry) =>
        entry.principalDid === principalDid &&
        entry.role === role &&
        entry.revokedAtSecSeq === undefined,
    );
  }

  /** Verifies historical authorization (*then*) at `historicalSecSeq`. */
  wasAuthorizedAt(
    principalDid: string,
    role: string,
    historicalSecSeq: number,
  ): boolean {
    return this.#acls.some(
      (entry) =>
        entry.principalDid === principalDid &&
        entry.role === role &&
        entry.effectiveFromSecSeq <= historicalSecSeq &&
        (entry.revokedAtSecSeq === undefined ||
          historicalSecSeq < entry.revokedAtSecSeq),
    );
  }

  /** Registers a `CfcGrant` and returns its `effectiveFromSecSeq`. */
  addGrant(input: {
    readonly grantId: string;
    readonly granteeDid: string;
    readonly resource: string;
    readonly expiresAtSec?: number;
    readonly singleUse?: boolean;
  }): number {
    if (this.#grants.has(input.grantId)) {
      throw new Error(`Duplicate grantId ${input.grantId}`);
    }
    this.#secSeq += 1;
    this.#grants.set(input.grantId, {
      grantId: input.grantId,
      granteeDid: input.granteeDid,
      resource: input.resource,
      ...(input.expiresAtSec !== undefined
        ? { expiresAtSec: input.expiresAtSec }
        : {}),
      ...(input.singleUse !== undefined ? { singleUse: input.singleUse } : {}),
      effectiveFromSecSeq: this.#secSeq,
    });
    return this.#secSeq;
  }

  /** Revokes `grantId` and returns the revocation `secSeq`. */
  revokeGrant(grantId: string): number | undefined {
    const grant = this.#grants.get(grantId);
    if (grant === undefined || grant.revokedAtSecSeq !== undefined) {
      return undefined;
    }
    this.#secSeq += 1;
    grant.revokedAtSecSeq = this.#secSeq;
    return this.#secSeq;
  }

  /** Returns `true` when `grantId` is currently unrevoked and unexpired. */
  isGrantAuthorizedNow(grantId: string, nowSec?: number): boolean {
    const grant = this.#grants.get(grantId);
    if (grant === undefined || grant.revokedAtSecSeq !== undefined) {
      return false;
    }
    if (
      nowSec !== undefined &&
      grant.expiresAtSec !== undefined &&
      nowSec > grant.expiresAtSec
    ) {
      return false;
    }
    return true;
  }

  /** Returns `true` when `grantId` was active at `historicalSecSeq`. */
  wasGrantAuthorizedAt(grantId: string, historicalSecSeq: number): boolean {
    const grant = this.#grants.get(grantId);
    if (grant === undefined) return false;
    return (
      grant.effectiveFromSecSeq <= historicalSecSeq &&
      (grant.revokedAtSecSeq === undefined ||
        historicalSecSeq < grant.revokedAtSecSeq)
    );
  }

  /** Registers a `LongIntent` and returns its `effectiveFromSecSeq`. */
  registerLongIntent(intentId: string, actorDid: string): number {
    this.#secSeq += 1;
    this.#longIntents.set(intentId, {
      intentId,
      actorDid,
      effectiveFromSecSeq: this.#secSeq,
    });
    return this.#secSeq;
  }

  /** Cancels `intentId` and returns the cancellation `secSeq`. */
  cancelLongIntent(intentId: string, reason?: string): number | undefined {
    const entry = this.#longIntents.get(intentId);
    if (entry === undefined || entry.cancelledAtSecSeq !== undefined) {
      return undefined;
    }
    this.#secSeq += 1;
    entry.cancelledAtSecSeq = this.#secSeq;
    if (reason !== undefined) {
      entry.cancelReason = reason;
    }
    return this.#secSeq;
  }

  /** Returns `true` when `intentId` has not been cancelled. */
  isLongIntentActiveNow(intentId: string): boolean {
    const entry = this.#longIntents.get(intentId);
    return entry !== undefined && entry.cancelledAtSecSeq === undefined;
  }

  /** Returns `true` when `intentId` was active at `historicalSecSeq`. */
  wasLongIntentActiveAt(intentId: string, historicalSecSeq: number): boolean {
    const entry = this.#longIntents.get(intentId);
    if (entry === undefined) return false;
    return (
      entry.effectiveFromSecSeq <= historicalSecSeq &&
      (entry.cancelledAtSecSeq === undefined ||
        historicalSecSeq < entry.cancelledAtSecSeq)
    );
  }

  /** Registers an `IngestChannel` and returns its `effectiveFromSecSeq`. */
  registerIngestChannel(channelId: string, ownerDid: string): number {
    this.#secSeq += 1;
    this.#ingestChannels.set(channelId, {
      channelId,
      ownerDid,
      effectiveFromSecSeq: this.#secSeq,
    });
    return this.#secSeq;
  }

  /** Revokes `channelId` and returns the revocation `secSeq`. */
  revokeIngestChannel(channelId: string, reason?: string): number | undefined {
    const entry = this.#ingestChannels.get(channelId);
    if (entry === undefined || entry.revokedAtSecSeq !== undefined) {
      return undefined;
    }
    this.#secSeq += 1;
    entry.revokedAtSecSeq = this.#secSeq;
    if (reason !== undefined) {
      entry.revokeReason = reason;
    }
    return this.#secSeq;
  }

  /** Returns `true` when `channelId` is currently active and unrevoked. */
  isIngestChannelActiveNow(channelId: string): boolean {
    const entry = this.#ingestChannels.get(channelId);
    return entry !== undefined && entry.revokedAtSecSeq === undefined;
  }

  /** Returns `true` when `channelId` was active at `historicalSecSeq`. */
  wasIngestChannelActiveAt(
    channelId: string,
    historicalSecSeq: number,
  ): boolean {
    const entry = this.#ingestChannels.get(channelId);
    if (entry === undefined) return false;
    return (
      entry.effectiveFromSecSeq <= historicalSecSeq &&
      (entry.revokedAtSecSeq === undefined ||
        historicalSecSeq < entry.revokedAtSecSeq)
    );
  }
}

//
// Domain-Gated Linear Nullifier Set
//

/** Entry recorded in {@link LinearNullifierSet}. */
export interface LinearNullifierEntry {
  /** Single-use nullifier key. */
  readonly nullifierKey: string;

  /** Current linear state (`"IntentAttempt"` or `"IntentConsumed"`). */
  state: "IntentAttempt" | "IntentConsumed";

  /** Confidentiality class protecting this nullifier record. */
  readonly recordConfId: ConfClassId;

  /** Actor DID that recorded the attempt or consumption. */
  readonly actorDid: string;

  /** Commit sequence number when last updated. */
  seq: SeqNo;
}

/**
 * Domain-gated single-use nullifier set (`IntentAttempt` / `IntentConsumed`)
 * enforcing `canFlow(srcConfId, dstConfId)` on both writes and probes so low-
 * confidentiality callers cannot probe whether a high-confidentiality intent
 * consumed a nullifier.
 */
export class LinearNullifierSet {
  readonly #canFlow: (
    srcConfId: ConfClassId,
    dstConfId: ConfClassId,
  ) => boolean;
  readonly #entries = new Map<string, LinearNullifierEntry>();

  /** Constructs an instance gated by the `canFlow(src, dst)` predicate. */
  constructor(
    canFlow: (srcConfId: ConfClassId, dstConfId: ConfClassId) => boolean,
  ) {
    this.#canFlow = canFlow;
  }

  //
  // Instance members
  //

  /** Records an `"IntentAttempt"` under write confinement `callerPc ⊑ record`. */
  recordAttempt(
    nullifierKey: string,
    recordConfId: ConfClassId,
    callerPcConfId: ConfClassId,
    actorDid: string,
    seq: SeqNo,
  ): LinearNullifierEntry {
    if (!this.#canFlow(callerPcConfId, recordConfId)) {
      throw new NullifierProbeDeniedError(
        `Write confinement violation: callerPc=${callerPcConfId} cannot flow to recordConf=${recordConfId}`,
      );
    }
    const existing = this.#entries.get(nullifierKey);
    if (existing !== undefined) {
      if (!this.#canFlow(existing.recordConfId, callerPcConfId)) {
        throw new NullifierProbeDeniedError(
          `Cross-confidentiality nullifier collision denied for callerPc=${callerPcConfId}`,
        );
      }
      if (existing.state === "IntentConsumed") {
        throw new LinearNullifierAlreadyConsumedError(
          `Nullifier ${nullifierKey} already consumed at seq=${existing.seq}`,
        );
      }
      existing.seq = seq;
      return existing;
    }
    const entry: LinearNullifierEntry = {
      nullifierKey,
      state: "IntentAttempt",
      recordConfId,
      actorDid,
      seq,
    };
    this.#entries.set(nullifierKey, entry);
    return entry;
  }

  /** Transitions a nullifier linearly into `"IntentConsumed"`, rejecting reuse. */
  consume(
    nullifierKey: string,
    recordConfId: ConfClassId,
    callerPcConfId: ConfClassId,
    actorDid: string,
    seq: SeqNo,
  ): LinearNullifierEntry {
    if (!this.#canFlow(callerPcConfId, recordConfId)) {
      throw new NullifierProbeDeniedError(
        `Write confinement violation: callerPc=${callerPcConfId} cannot flow to recordConf=${recordConfId}`,
      );
    }
    const existing = this.#entries.get(nullifierKey);
    if (existing !== undefined) {
      if (!this.#canFlow(existing.recordConfId, callerPcConfId)) {
        throw new NullifierProbeDeniedError(
          `Cross-confidentiality nullifier probe denied for callerPc=${callerPcConfId}`,
        );
      }
      if (existing.state === "IntentConsumed") {
        throw new LinearNullifierAlreadyConsumedError(
          `Nullifier ${nullifierKey} already consumed at seq=${existing.seq}`,
        );
      }
      existing.state = "IntentConsumed";
      existing.seq = seq;
      return existing;
    }
    const entry: LinearNullifierEntry = {
      nullifierKey,
      state: "IntentConsumed",
      recordConfId,
      actorDid,
      seq,
    };
    this.#entries.set(nullifierKey, entry);
    return entry;
  }

  /**
   * Probes a nullifier state for `callerPcConfId`. When `domainConfId` is
   * supplied, checks `canFlow(domainConfId, callerPcConfId)` before accessing
   * the underlying table so existence never leaks across domains.
   */
  probe(
    nullifierKey: string,
    callerPcConfId: ConfClassId,
    domainConfId?: ConfClassId,
  ): LinearNullifierEntry | undefined {
    if (
      domainConfId !== undefined &&
      !this.#canFlow(domainConfId, callerPcConfId)
    ) {
      throw new NullifierProbeDeniedError(
        `Caller confidentiality ${callerPcConfId} cannot probe domain ${domainConfId}`,
      );
    }
    const entry = this.#entries.get(nullifierKey);
    if (entry === undefined) {
      return undefined;
    }
    if (!this.#canFlow(entry.recordConfId, callerPcConfId)) {
      throw new NullifierProbeDeniedError(
        `Caller confidentiality ${callerPcConfId} cannot observe record confidentiality ${entry.recordConfId}`,
      );
    }
    return { ...entry };
  }
}

//
// 2f + 1 Enclave Witness Quorum & Anti-Rollback Fence
//

/** Witness attestation over `(spaceDid, seq, mmrRootHex)`. */
export interface WitnessAttestation {
  /** Distinct trusted witness identifier. */
  readonly witnessId: string;

  /** Space DID covered by this attestation. */
  readonly spaceDid: string;

  /** Space sequence number attested to. */
  readonly seq: SeqNo;

  /** BLAKE3 MMR log root hex attested at `seq`. */
  readonly mmrRootHex: string;

  /** Keyed BLAKE3 attestation MAC hex (or signature payload). */
  readonly signatureHex: string;
}

/** Configuration options for {@link WitnessQuorumFence}. */
export interface WitnessQuorumFenceOptions {
  /** Space DID governed by this quorum fence. */
  readonly spaceDid: string;

  /** Byzantine fault tolerance parameter (`quorum = 2 * f + 1`). */
  readonly f: number;

  /** Set of trusted witness identifiers eligible to form a quorum. */
  readonly trustedWitnessIds: readonly string[] | ReadonlySet<string>;

  /** Per-witness 32-byte BLAKE3 MAC keys required for quorum verification. */
  readonly witnessKeys?: ReadonlyMap<string, Uint8Array>;

  /** Whether the store starts fenced in read-only recovery mode. */
  readonly initialRecoveryFence?: boolean;
}

/**
 * Signs a witness attestation over `(witnessId, spaceDid, seq, mmrRootHex)`
 * using a required 32-byte witness MAC `key`.
 */
export function signWitnessAttestation(
  witnessId: string,
  spaceDid: string,
  seq: SeqNo,
  mmrRootHex: string,
  key?: Uint8Array,
): WitnessAttestation {
  if (key === undefined || key.length !== 32) {
    throw new WitnessQuorumError(
      `Witness attestation signing for ${witnessId} requires a 32-byte MAC key`,
    );
  }
  const payload = encodeWitnessAttestationPayload(
    witnessId,
    spaceDid,
    seq,
    mmrRootHex,
  );
  const sig = blake3(payload, { key, dkLen: 32 });
  return {
    witnessId,
    spaceDid,
    seq,
    mmrRootHex,
    signatureHex: bytesToHex(sig),
  };
}

function encodeWitnessAttestationPayload(
  witnessId: string,
  spaceDid: string,
  seq: SeqNo,
  mmrRootHex: string,
): Uint8Array {
  const w = new ByteWriter(128);
  w.writeStr("CF-WITNESS-V1");
  w.writeStr(witnessId);
  w.writeStr(spaceDid);
  w.writeU64(seq);
  w.writeStr(mmrRootHex);
  return w.toUint8Array();
}

function constantTimeHexEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) {
    diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

/**
 * Enclave `2f + 1` witness quorum verifier and anti-rollback recovery fence.
 */
export class WitnessQuorumFence {
  readonly #spaceDid: string;
  readonly #f: number;
  readonly #trustedWitnessIds: ReadonlySet<string>;
  readonly #witnessKeys: ReadonlyMap<string, Uint8Array> | undefined;
  #readOnlyRecoveryFence: boolean;

  /** Constructs an instance requiring `2 * f + 1` distinct witness attestations. */
  constructor(options: WitnessQuorumFenceOptions) {
    if (!Number.isInteger(options.f) || options.f < 0) {
      throw new RangeError(
        `f must be a non-negative integer, got ${options.f}`,
      );
    }
    this.#spaceDid = options.spaceDid;
    this.#f = options.f;
    this.#trustedWitnessIds = options.trustedWitnessIds instanceof Set
      ? new Set(options.trustedWitnessIds)
      : new Set(options.trustedWitnessIds);
    this.#witnessKeys = options.witnessKeys;
    this.#readOnlyRecoveryFence = options.initialRecoveryFence ?? false;
  }

  //
  // Instance members
  //

  /** Quorum threshold (`2 * f + 1`). */
  get quorumThreshold(): number {
    return 2 * this.#f + 1;
  }

  /** Whether mutations and outbox dispatches are fenced pending recovery quorum. */
  get readOnlyRecoveryFence(): boolean {
    return this.#readOnlyRecoveryFence;
  }

  /** Places the store into read-only recovery fence mode. */
  enterRecoveryFence(): void {
    this.#readOnlyRecoveryFence = true;
  }

  /** Throws {@link RecoveryFenceError} if `readOnlyRecoveryFence` is active. */
  assertWritable(): void {
    if (this.#readOnlyRecoveryFence) {
      throw new RecoveryFenceError(
        `Space ${this.#spaceDid} is in readOnlyRecoveryFence until ${this.quorumThreshold} witness attestations confirm the suffix`,
      );
    }
  }

  /** Throws {@link RecoveryFenceError} if outbox dispatch is fenced. */
  assertCanDispatchOutbox(): void {
    if (this.#readOnlyRecoveryFence) {
      throw new RecoveryFenceError(
        `Outbox dispatch refused for ${this.#spaceDid} while readOnlyRecoveryFence is active`,
      );
    }
  }

  /** Evaluates whether `attestations` reaches `2f + 1` distinct valid witnesses. */
  verifyQuorum(
    seq: SeqNo,
    mmrRootHex: string,
    attestations: readonly WitnessAttestation[],
  ): {
    readonly ok: boolean;
    readonly validCount: number;
    readonly requiredCount: number;
    readonly validWitnessIds: readonly string[];
  } {
    const requiredCount = this.quorumThreshold;
    if (this.#witnessKeys === undefined) {
      return {
        ok: false,
        validCount: 0,
        requiredCount,
        validWitnessIds: [],
      };
    }
    const validWitnesses = new Set<string>();

    for (const att of attestations) {
      if (att.spaceDid !== this.#spaceDid) continue;
      if (att.seq !== seq) continue;
      if (att.mmrRootHex !== mmrRootHex) continue;
      if (!this.#trustedWitnessIds.has(att.witnessId)) continue;
      const key = this.#witnessKeys.get(att.witnessId);
      if (key === undefined || key.length !== 32) continue;
      const payload = encodeWitnessAttestationPayload(
        att.witnessId,
        this.#spaceDid,
        seq,
        mmrRootHex,
      );
      const expectedHex = bytesToHex(blake3(payload, { key, dkLen: 32 }));
      if (!constantTimeHexEqual(att.signatureHex, expectedHex)) continue;
      validWitnesses.add(att.witnessId);
    }

    return {
      ok: validWitnesses.size >= requiredCount,
      validCount: validWitnesses.size,
      requiredCount,
      validWitnessIds: [...validWitnesses],
    };
  }

  /**
   * Confirms the restored `(seq, mmrRootHex)` suffix with `>= 2f + 1` distinct
   * witness attestations and lifts `readOnlyRecoveryFence`.
   */
  confirmRecoverySuffix(
    seq: SeqNo,
    mmrRootHex: string,
    attestations: readonly WitnessAttestation[],
  ): void {
    const check = this.verifyQuorum(seq, mmrRootHex, attestations);
    if (!check.ok) {
      throw new WitnessQuorumError(
        `Recovery suffix confirmation failed at seq=${seq}: got ${check.validCount} of ${check.requiredCount} required witness attestations`,
      );
    }
    this.#readOnlyRecoveryFence = false;
  }

  /**
   * Requires both writable state and `>= 2f + 1` witness attestations before
   * finalizing a high-consequence commit.
   */
  finalizeHighConsequenceCommit(
    seq: SeqNo,
    mmrRootHex: string,
    attestations: readonly WitnessAttestation[],
  ): void {
    this.assertWritable();
    const check = this.verifyQuorum(seq, mmrRootHex, attestations);
    if (!check.ok) {
      throw new WitnessQuorumError(
        `High-consequence commit at seq=${seq} requires ${check.requiredCount} witness attestations, got ${check.validCount}`,
      );
    }
  }
}

//
// CFC §8.10.7 Outbox Dispatcher
//

/** Configuration options for {@link OutboxDispatcher}. */
export interface OutboxDispatcherOptions {
  /** Backing durable `TupleStore`. */
  readonly store: TupleStore;

  /** Branch-global security plane re-verified before each external send. */
  readonly securityPlane: SpaceSecurityPlane;

  /** Confidentiality interner used to verify `Expires(t)` bounds. */
  readonly confInterner: ConfClassInterner;

  /** Optional witness quorum fence blocking dispatch while fenced. */
  readonly witnessFence?: WitnessQuorumFence;
}

/** Per-dispatch parameters passed to `OutboxDispatcher.dispatchPending()`. */
export interface OutboxDispatchRunOptions {
  /** Acting principal DID verified against `SpaceSecurityPlane`. */
  readonly actorDid: string;

  /** Required ACL role (`"writer"` by default). */
  readonly requiredRole?: string;

  /** Coarse evaluation timestamp in epoch seconds. */
  readonly nowSec: number;

  /** Optional `LongIntent` ID checked against `SpaceSecurityPlane`. */
  readonly longIntentId?: string;

  /** External sink transport callback (`send -> record -> clear`). */
  readonly transport: (intent: StagedOutboxIntent) => void | Promise<void>;
}

/** Result returned by `OutboxDispatcher.dispatchPending()`. */
export interface OutboxDispatchReport {
  /** Outbox intents successfully sent and retired with `"sent"` outcome. */
  readonly sentOutboxIds: readonly string[];

  /** Outbox intents refused before transport due to authority, expiry, or digest checks. */
  readonly refused: readonly {
    readonly outboxId: string;
    readonly reason: string;
  }[];
}

/**
 * CFC §8.10.7 outbox dispatcher implementing `send -> record -> clear`:
 * re-verifies live authority, `Expires(t)`, and `valueDigest` before calling the
 * transport callback, commits `EgressOutcomeRecord` (`"sent"`) at
 * `seq' > stagedAtSeq`, and supports `fenceAmbiguousInFlight()` after mid-send
 * crashes on non-idempotent sinks.
 */
export class OutboxDispatcher {
  readonly #store: TupleStore;
  readonly #securityPlane: SpaceSecurityPlane;
  readonly #confInterner: ConfClassInterner;
  readonly #witnessFence?: WitnessQuorumFence;
  readonly #inFlight = new Set<string>();

  /** Constructs an outbox dispatcher bound to `store` and `securityPlane`. */
  constructor(options: OutboxDispatcherOptions) {
    this.#store = options.store;
    this.#securityPlane = options.securityPlane;
    this.#confInterner = options.confInterner;
    this.#witnessFence = options.witnessFence;
  }

  //
  // Instance members
  //

  /** Set of `outboxId`s currently marked in-flight during dispatch. */
  get inFlightIds(): ReadonlySet<string> {
    return this.#inFlight;
  }

  /**
   * Dispatches all pending outbox intents after re-verifying live authority,
   * `Expires(t)`, and `valueDigest`, committing `status: "sent"` at
   * `seq' > stagedAtSeq`.
   */
  async dispatchPending(
    options: OutboxDispatchRunOptions,
  ): Promise<OutboxDispatchReport> {
    this.#witnessFence?.assertCanDispatchOutbox();
    const pending = this.#store.pendingOutboxIntents();
    const sentOutboxIds: string[] = [];
    const refused: { readonly outboxId: string; readonly reason: string }[] =
      [];

    for (const intent of pending) {
      if (this.#inFlight.has(intent.outboxId)) {
        refused.push({
          outboxId: intent.outboxId,
          reason: "intent already marked in-flight; fence before retry",
        });
        continue;
      }

      const expectedDigest = `blake3:${
        bytesToHex(
          blake3(TEXT_ENCODER.encode(intent.payloadText), { dkLen: 32 }),
        )
      }`;
      if (intent.valueDigest !== expectedDigest) {
        refused.push({
          outboxId: intent.outboxId,
          reason: "valueDigest mismatch against payloadText",
        });
        continue;
      }

      if (
        !this.#confInterner.canFlowStructural(
          intent.payloadConfId,
          intent.payloadConfId,
          options.nowSec,
        )
      ) {
        refused.push({
          outboxId: intent.outboxId,
          reason: "Expires(t) deadline elapsed prior to dispatch",
        });
        continue;
      }

      const role = options.requiredRole ?? "writer";
      if (!this.#securityPlane.isAuthorizedNow(options.actorDid, role)) {
        refused.push({
          outboxId: intent.outboxId,
          reason: `actor ${options.actorDid} lacks live ${role} authorization`,
        });
        continue;
      }

      if (
        intent.consumedGrantId !== undefined &&
        !this.#securityPlane.isGrantAuthorizedNow(
          intent.consumedGrantId,
          options.nowSec,
        )
      ) {
        refused.push({
          outboxId: intent.outboxId,
          reason:
            `grant ${intent.consumedGrantId} revoked or expired prior to dispatch`,
        });
        continue;
      }

      if (
        options.longIntentId !== undefined &&
        !this.#securityPlane.isLongIntentActiveNow(options.longIntentId)
      ) {
        refused.push({
          outboxId: intent.outboxId,
          reason:
            `longIntent ${options.longIntentId} cancelled prior to dispatch`,
        });
        continue;
      }

      this.#inFlight.add(intent.outboxId);
      await options.transport(intent);
      this.#inFlight.delete(intent.outboxId);

      const recordedSeq = this.#store.headSeq() + 1;
      const outcome: EgressOutcomeRecord = {
        outboxId: intent.outboxId,
        stagedAtSeq: intent.stagedAtSeq,
        recordedAtSeq: recordedSeq,
        status: "sent",
        destination: intent.destination,
        valueDigest: intent.valueDigest,
      };
      this.#store.commitWave({
        eventId: `egress:${intent.outboxId}`,
        actorDid: options.actorDid,
        timeSec: options.nowSec,
        partition: { kind: "space" },
        deltas: [],
        stagedOutboxIntents: [],
        egressOutcome: outcome,
      });
      sentOutboxIds.push(intent.outboxId);
    }

    return { sentOutboxIds, refused };
  }

  /**
   * Records `status: "fenced-ambiguous"` at `seq' > stagedAtSeq` after a crash
   * mid-send on a non-idempotent sink so the intent is never blindly re-sent.
   */
  fenceAmbiguousInFlight(
    outboxId: string,
    actorDid: string,
    timeSec: number,
  ): CommitWaveResult {
    this.#witnessFence?.assertWritable();
    const intent = this.#store
      .pendingOutboxIntents()
      .find((item) => item.outboxId === outboxId);
    if (intent === undefined) {
      throw new Error(
        `No pending outbox intent found for outboxId=${outboxId}`,
      );
    }
    this.#inFlight.delete(outboxId);
    const outcome: EgressOutcomeRecord = {
      outboxId: intent.outboxId,
      stagedAtSeq: intent.stagedAtSeq,
      recordedAtSeq: this.#store.headSeq() + 1,
      status: "fenced-ambiguous",
      destination: intent.destination,
      valueDigest: intent.valueDigest,
    };
    return this.#store.commitWave({
      eventId: `egress-fence:${intent.outboxId}`,
      actorDid,
      timeSec,
      partition: { kind: "space" },
      deltas: [],
      stagedOutboxIntents: [],
      egressOutcome: outcome,
    });
  }
}

//
// Timeline Branch Overlay, User Undo, and Owner PITR Recovery
//

/** Mutable per-relation write-authorization bindings for `main` or a branch. */
export type WriteAuthBindings = Map<RelationId, Set<string>>;

/** Per-relation declared policy entry tracked by `main` or a branch overlay. */
export interface DeclaredPolicyEntry {
  /** Declared confidentiality class identifier. */
  declaredConfId: ConfClassId;

  /** Declared integrity record identifier. */
  declaredIntegId: IntegRecordId;
}

/**
 * `O(1)` delta-overlay branch at `forkSeq` cloning per-branch
 * `DeclaredPolicyRatchet` and `WriteAuthBindings` while sharing the live
 * branch-global `SpaceSecurityPlane` (`sinkPolicy: "quarantine"`).
 */
export class TimelineBranchOverlay {
  readonly #parentStore: TupleStore;
  readonly #forkSeq: SeqNo;
  readonly #securityPlane: SpaceSecurityPlane;
  readonly #mainRatchet: DeclaredPolicyRatchet;
  readonly #branchRatchet: DeclaredPolicyRatchet;
  readonly #mainWriteAuthBindings: WriteAuthBindings;
  readonly #branchWriteAuthBindings: WriteAuthBindings;
  readonly #mainPolicies: Map<RelationId, DeclaredPolicyEntry>;
  readonly #branchPolicies: Map<RelationId, DeclaredPolicyEntry>;
  readonly #overlay = new Map<RelationId, Map<string, StoredTuple | null>>();
  readonly #quarantinedOutbox: StagedOutboxIntent[] = [];
  #branchSeq: SeqNo;
  #merged = false;

  /** Constructs an isolated branch overlay forked at `store.headSeq()`. */
  constructor(
    store: TupleStore,
    declaredRatchet: DeclaredPolicyRatchet,
    confInterner: ConfClassInterner,
    integTable: IntegRecordTable,
    writeAuthBindings: WriteAuthBindings,
    securityPlane: SpaceSecurityPlane,
    mainPolicies: Map<RelationId, DeclaredPolicyEntry> = new Map(),
  ) {
    this.#parentStore = store;
    this.#forkSeq = store.headSeq();
    this.#branchSeq = this.#forkSeq;
    this.#securityPlane = securityPlane;
    this.#mainRatchet = declaredRatchet;
    this.#branchRatchet = new DeclaredPolicyRatchet(confInterner, integTable);
    this.#mainWriteAuthBindings = writeAuthBindings;
    this.#branchWriteAuthBindings = new Map();
    for (const [relId, principals] of writeAuthBindings) {
      this.#branchWriteAuthBindings.set(relId, new Set(principals));
    }
    this.#mainPolicies = mainPolicies;
    this.#branchPolicies = new Map();
    for (const [relId, entry] of mainPolicies) {
      this.#branchPolicies.set(relId, { ...entry });
    }
  }

  //
  // Instance members
  //

  /** Base sequence number at which this branch forked. */
  get forkSeq(): SeqNo {
    return this.#forkSeq;
  }

  /** Branch-local sequence number. */
  get branchSeq(): SeqNo {
    return this.#branchSeq;
  }

  /** Rehearsal sink policy (`"quarantine"` on unmerged branches). */
  get sinkPolicy(): "quarantine" {
    return "quarantine";
  }

  /** Live shared `SpaceSecurityPlane` (`space.sec`). */
  get securityPlane(): SpaceSecurityPlane {
    return this.#securityPlane;
  }

  /** Cloned branch-local `DeclaredPolicyRatchet`. */
  get declaredRatchet(): DeclaredPolicyRatchet {
    return this.#branchRatchet;
  }

  /** Cloned branch-local `WriteAuthBindings`. */
  get writeAuthBindings(): WriteAuthBindings {
    return this.#branchWriteAuthBindings;
  }

  /** Quarantined outbox intents captured on the branch without external sends. */
  get quarantinedOutbox(): readonly StagedOutboxIntent[] {
    return this.#quarantinedOutbox;
  }

  /** Returns the current declared policy entry on this branch for `relationId`. */
  getDeclaredPolicy(relationId: RelationId): DeclaredPolicyEntry | undefined {
    const entry = this.#branchPolicies.get(relationId);
    return entry !== undefined ? { ...entry } : undefined;
  }

  /** Tightens declared policy monotonically on this branch without altering `main`. */
  tightenDeclaredPolicy(
    relationId: RelationId,
    proposedDeclaredConfId: ConfClassId,
    proposedDeclaredIntegId: IntegRecordId,
  ): void {
    const current = this.#branchPolicies.get(relationId) ?? {
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: EMPTY_INTEG_ID,
    };
    const check = this.#branchRatchet.checkUpdate({
      storedDeclaredConfId: current.declaredConfId,
      proposedDeclaredConfId,
      storedDeclaredIntegId: current.declaredIntegId,
      proposedDeclaredIntegId,
    });
    if (!check.allowed) {
      throw new Error(
        `Branch declared policy tightening rejected: ${
          check.violations.join("; ")
        }`,
      );
    }
    this.#branchPolicies.set(relationId, {
      declaredConfId: proposedDeclaredConfId,
      declaredIntegId: proposedDeclaredIntegId,
    });
  }

  /** Replaces `writeAuthorizedPrincipals` for `relationId` on this branch only. */
  setWriteAuthorizedPrincipals(
    relationId: RelationId,
    principals: readonly string[],
  ): void {
    this.#branchWriteAuthBindings.set(relationId, new Set(principals));
  }

  /** Checks whether `principalDid` is authorized to write `relationId` on this branch. */
  canWriteOnBranch(principalDid: string, relationId: RelationId): boolean {
    if (!this.#securityPlane.isAuthorizedNow(principalDid, "writer")) {
      return false;
    }
    const allowed = this.#branchWriteAuthBindings.get(relationId);
    if (allowed === undefined) return false;
    return allowed.has("*") || allowed.has(principalDid);
  }

  /** Stages a tuple write or delete into the `O(1)` branch delta overlay. */
  applyBranchWave(wave: CommitWaveInput): SeqNo {
    if (this.#merged) {
      throw new Error("Branch overlay has already been merged to main");
    }
    this.#branchSeq += 1;
    for (const delta of wave.deltas) {
      let relOverlay = this.#overlay.get(delta.tuple.relationId);
      if (relOverlay === undefined) {
        relOverlay = new Map();
        this.#overlay.set(delta.tuple.relationId, relOverlay);
      }
      if (delta.weight === 1) {
        relOverlay.set(delta.tuple.primaryKey, delta.tuple);
      } else {
        relOverlay.set(delta.tuple.primaryKey, null);
      }
    }
    for (const intent of wave.stagedOutboxIntents) {
      this.#quarantinedOutbox.push(intent);
    }
    return this.#branchSeq;
  }

  /** Reads a tuple from the branch overlay, falling back to `parentStore`. */
  getTuple(
    relationId: RelationId,
    primaryKey: string,
  ): StoredTuple | undefined {
    const relOverlay = this.#overlay.get(relationId);
    if (relOverlay !== undefined && relOverlay.has(primaryKey)) {
      const entry = relOverlay.get(primaryKey);
      return entry === null ? undefined : entry;
    }
    return this.#parentStore.getTuple(relationId, primaryKey);
  }

  /**
   * Merges branch delta-overlay mutations, cloned `WriteAuthBindings`, and
   * tightened `DeclaredPolicyRatchet` policies onto `main`.
   */
  mergeToMain(options: {
    readonly actorDid: string;
    readonly timeSec: number;
    readonly eventId: string;
    readonly witnessFence?: WitnessQuorumFence;
  }): CommitWaveResult {
    if (this.#merged) {
      throw new Error("Branch overlay already merged");
    }
    options.witnessFence?.assertWritable();
    if (!this.#securityPlane.isAuthorizedNow(options.actorDid, "writer")) {
      throw new Error(
        `Actor ${options.actorDid} lacks live writer authorization in space.sec`,
      );
    }
    if (this.#parentStore.headSeq() !== this.#forkSeq) {
      throw new Error(
        `Branch merge conflict: main advanced from ${this.#forkSeq} to ${this.#parentStore.headSeq()}`,
      );
    }

    // Verify branch policies still satisfy main's ratchet before applying.
    for (const [relId, branchPolicy] of this.#branchPolicies) {
      const mainPolicy = this.#mainPolicies.get(relId) ?? {
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: EMPTY_INTEG_ID,
      };
      const check = this.#mainRatchet.checkUpdate({
        storedDeclaredConfId: mainPolicy.declaredConfId,
        proposedDeclaredConfId: branchPolicy.declaredConfId,
        storedDeclaredIntegId: mainPolicy.declaredIntegId,
        proposedDeclaredIntegId: branchPolicy.declaredIntegId,
      });
      if (!check.allowed) {
        throw new Error(
          `Branch policy merge failed ratchet: ${check.violations.join("; ")}`,
        );
      }
    }

    const deltas: ZSetDelta[] = [];
    for (const [relId, relOverlay] of this.#overlay) {
      for (const [pk, entry] of relOverlay) {
        if (entry !== null) {
          deltas.push({ relationId: relId, tuple: entry, weight: 1 });
        } else {
          const existing = this.#parentStore.getTuple(relId, pk);
          if (existing !== undefined) {
            deltas.push({ relationId: relId, tuple: existing, weight: -1 });
          }
        }
      }
    }

    const commitRes = this.#parentStore.commitWave({
      eventId: options.eventId,
      actorDid: options.actorDid,
      timeSec: options.timeSec,
      partition: { kind: "space" },
      deltas,
      stagedOutboxIntents: [],
    });

    for (const [relId, principals] of this.#branchWriteAuthBindings) {
      this.#mainWriteAuthBindings.set(relId, new Set(principals));
    }
    for (const [relId, policy] of this.#branchPolicies) {
      this.#mainPolicies.set(relId, { ...policy });
    }
    this.#merged = true;
    return commitRes;
  }
}

/**
 * Forks an `O(1)` delta-overlay {@link TimelineBranchOverlay} at
 * `store.headSeq()`, cloning per-branch policy ratchets and `WriteAuthBindings`
 * while sharing the live branch-global `SpaceSecurityPlane`.
 */
export function forkBranch(
  store: TupleStore,
  declaredRatchet: DeclaredPolicyRatchet,
  confInterner: ConfClassInterner,
  integTable: IntegRecordTable,
  writeAuthBindings: WriteAuthBindings,
  securityPlane: SpaceSecurityPlane,
  mainPolicies: Map<RelationId, DeclaredPolicyEntry> = new Map(),
): TimelineBranchOverlay {
  return new TimelineBranchOverlay(
    store,
    declaredRatchet,
    confInterner,
    integTable,
    writeAuthBindings,
    securityPlane,
    mainPolicies,
  );
}

/** Parameters for multiplayer compensating {@link applyUserUndo}. */
export interface UserUndoInput {
  /** History-capable backing `TupleStore`. */
  readonly store: HistoryCapableTupleStore;

  /** Integrity table used to strip foreign `valueBound`/`provenance`. */
  readonly integTable: IntegRecordTable;

  /** Confidentiality interner used to join `undoGesturePcConfId`. */
  readonly confInterner: ConfClassInterner;

  /** Actor DID issuing the compensating undo command. */
  readonly actorDid: string;

  /** Target relation identifier. */
  readonly relationId: RelationId;

  /** Target primary key to restore or delete. */
  readonly primaryKey: string;

  /** Historical sequence number whose effect is being undone. */
  readonly targetUndoSeq: SeqNo;

  /** Confidentiality class of the undo gesture (`pc`). */
  readonly undoGesturePcConfId: ConfClassId;

  /** Fresh shape confidentiality minted if re-creating a deleted row. */
  readonly freshShapeConfId: ConfClassId;

  /** Coarse causal timestamp in epoch seconds. */
  readonly timeSec: number;

  /** Unique causal event ID for this forward compensating commit. */
  readonly eventId: string;

  /** Optional CAS expectation checked against current live row values. */
  readonly expectedCurrentValues?: readonly ScalarValue[];

  /** Optional refcounted `CounterDelta` map for commutative counter compensation. */
  readonly counterState?: Map<ConfClassId, number>;

  /** Refcounted delta adjustments `(confId -> delta)` to invert on undo. */
  readonly counterDelta?: ReadonlyMap<ConfClassId, number>;
}

/**
 * Applies a multiplayer forward compensating undo command at `headSeq + 1`:
 * verifies CAS (`expectedCurrentValues`) or applies inverse refcounted
 * `CounterDelta`, strips foreign `valueBound` and `provenance` integrity
 * (retaining only hereditary meet + `TransformedBy(Undo, actorDid)`), joins
 * `undoGesturePcConfId`, mints fresh `shapeConfId` on re-created rows, and
 * leaves `space.sec` and `DeclaredPolicyRatchet` untouched.
 */
export function applyUserUndo(input: UserUndoInput): CommitWaveResult {
  const preImage = input.store.readPreImageAtSeq(
    input.relationId,
    input.primaryKey,
    input.targetUndoSeq,
  );
  if (preImage === undefined) {
    throw new Error(
      `No hist pre-image found for (${input.relationId}, ${input.primaryKey}) at seq=${input.targetUndoSeq}`,
    );
  }

  const current = input.store.getTuple(input.relationId, input.primaryKey);
  if (input.expectedCurrentValues !== undefined) {
    const currentValues = current?.values;
    if (
      currentValues === undefined ||
      !deepEqual(currentValues, input.expectedCurrentValues)
    ) {
      throw new UndoCasMismatchError(
        `Undo CAS mismatch for (${input.relationId}, ${input.primaryKey}): current values changed concurrently`,
      );
    }
  }

  if (input.counterDelta !== undefined && input.counterState !== undefined) {
    for (const [confId, delta] of input.counterDelta) {
      const prevCount = input.counterState.get(confId) ?? 0;
      const nextCount = prevCount - delta;
      if (nextCount < 0) {
        throw new Error(
          `Refcounted CounterDelta underflow for confId=${confId}: ${prevCount} - ${delta} < 0`,
        );
      }
      input.counterState.set(confId, nextCount);
    }
  }

  const nextSeq = input.store.headSeq() + 1;
  const schema = input.store
    .registeredSchemas()
    .find((s) => s.relationId === input.relationId);

  if (preImage === null) {
    if (current === undefined) {
      return input.store.commitWave({
        eventId: input.eventId,
        actorDid: input.actorDid,
        timeSec: input.timeSec,
        partition: { kind: "space" },
        deltas: [],
        stagedOutboxIntents: [],
      });
    }
    return input.store.commitWave({
      eventId: input.eventId,
      actorDid: input.actorDid,
      timeSec: input.timeSec,
      partition: { kind: "space" },
      deltas: [{ relationId: input.relationId, tuple: current, weight: -1 }],
      stagedOutboxIntents: [],
    });
  }

  const undoTransformAtom: CfcAtom = {
    type: CFC_ATOM_TYPE.TransformedBy,
    identity: {
      kind: "builtin",
      builtinId: "undo",
      actorDid: input.actorDid,
    },
  };

  const stripForeignAndStampUndo = (integId: IntegRecordId): IntegRecordId => {
    const hereditaryOnlyId = input.integTable.transformValue([integId]);
    const hereditaryAtoms = input.integTable.hereditaryAtomsOf(
      hereditaryOnlyId,
    );
    return input.integTable.internRecord({
      hereditary: hereditaryAtoms,
      valueBound: [undoTransformAtom],
      provenance: [],
    });
  };

  const nextDerivedConfId = input.confInterner.joinConf(
    preImage.header.derivedConfId,
    input.undoGesturePcConfId,
  );
  const nextHeader = {
    declaredConfId: preImage.header.declaredConfId,
    declaredIntegId: stripForeignAndStampUndo(
      preImage.header.declaredIntegId,
    ),
    derivedConfId: nextDerivedConfId,
    derivedIntegId: stripForeignAndStampUndo(preImage.header.derivedIntegId),
    shapeConfId: current === undefined
      ? input.freshShapeConfId
      : current.header.shapeConfId,
    linkCarriedConfId: preImage.header.linkCarriedConfId,
  };

  const nextSlots: TupleSlotMeta[] = preImage.slots.map((slot) => ({
    slotId: slot.slotId,
    confId: input.confInterner.joinConf(slot.confId, input.undoGesturePcConfId),
    integId: stripForeignAndStampUndo(slot.integId),
    lastSlotWriteSeq: nextSeq,
    ...(slot.expiryEpochSec !== undefined
      ? { expiryEpochSec: slot.expiryEpochSec }
      : {}),
  }));

  const restoredDraft: Omit<StoredTuple, "encodedBytes"> = {
    relationId: preImage.relationId,
    descriptorId: preImage.descriptorId,
    primaryKey: preImage.primaryKey,
    createdSeq: current?.createdSeq ?? nextSeq,
    opIdx: 0,
    updatedSeq: nextSeq,
    header: nextHeader,
    slots: nextSlots,
    values: preImage.values,
  };
  const encodedBytes = encodeBinaryTuple(restoredDraft, schema?.columns);
  const restoredTuple: StoredTuple = { ...restoredDraft, encodedBytes };

  return input.store.commitWave({
    eventId: input.eventId,
    actorDid: input.actorDid,
    timeSec: input.timeSec,
    partition: { kind: "space" },
    deltas: [{ relationId: input.relationId, tuple: restoredTuple, weight: 1 }],
    stagedOutboxIntents: [],
  });
}

/** Parameters for owner-authenticated PITR {@link applyOwnerSpaceRecovery}. */
export interface OwnerSpaceRecoveryInput {
  /** History-capable backing `TupleStore`. */
  readonly store: HistoryCapableTupleStore;

  /** Live `SpaceSecurityPlane` (checked for owner role, never modified). */
  readonly securityPlane: SpaceSecurityPlane;

  /** Confidentiality interner used to clamp declared policies & check expiry. */
  readonly confInterner: ConfClassInterner;

  /** Integrity table used to check tightened `requiredIntegFloor`s. */
  readonly integTable: IntegRecordTable;

  /** Owner DID authorizing `RecoveryCommit(targetSeq)`. */
  readonly ownerDid: string;

  /** Historical target sequence number to restore. */
  readonly targetSeq: SeqNo;

  /** Coarse restore timestamp in epoch seconds for filtering `Expires(t)`. */
  readonly restoreTimeSec: number;

  /** Causal event ID for this forward `RecoveryCommit` wave. */
  readonly eventId: string;

  /** Current branch declared confidentiality clamped onto every restored slot. */
  readonly currentBranchDeclaredConfId?: ConfClassId;

  /** Optional per-relation schema overrides with tightened integrity floors. */
  readonly schemaOverrides?: ReadonlyMap<RelationId, RelationSchema>;
}

/**
 * CFC §8.12.10 owner-authenticated PITR recovery (`RecoveryCommit(targetSeq)`
 * at `headSeq + 1`): leaves `space.sec` untouched, filters elapsed `Expires(t)`
 * rows at `restoreTimeSec`, preserves original writer `valueBound` and
 * `provenance` evidence intact (minting no new authorship), clamps declared
 * labels to `joinConf(recordedDeclared, currentBranchDeclared)`, and refuses
 * the entire restore atomically if any historical row fails a tightened
 * `requiredIntegFloor`.
 */
export function applyOwnerSpaceRecovery(
  input: OwnerSpaceRecoveryInput,
): CommitWaveResult {
  if (!input.securityPlane.isAuthorizedNow(input.ownerDid, "owner")) {
    throw new UnauthorizedRecoveryError(
      `Principal ${input.ownerDid} lacks live owner authority for RecoveryCommit`,
    );
  }

  const schemaByRel = new Map<RelationId, RelationSchema>();
  for (const s of input.store.registeredSchemas()) {
    schemaByRel.set(s.relationId, s);
  }
  if (input.schemaOverrides !== undefined) {
    for (const [relId, s] of input.schemaOverrides) {
      schemaByRel.set(relId, s);
    }
  }

  const snapshot = input.store.readSnapshotAtSeq(input.targetSeq);
  const nextSeq = input.store.headSeq() + 1;
  const branchDeclared = input.currentBranchDeclaredConfId ?? PUBLIC_CONF_ID;

  const survivingRestored: StoredTuple[] = [];
  for (const row of snapshot) {
    if (isTupleExpiredAt(row, input.confInterner, input.restoreTimeSec)) {
      continue;
    }

    const schema = schemaByRel.get(row.relationId);
    const clampedHeaderDeclared = input.confInterner.joinConf(
      row.header.declaredConfId,
      branchDeclared,
    );

    const clampedSlots: TupleSlotMeta[] = [];
    for (let i = 0; i < row.slots.length; i++) {
      const slot = row.slots[i];
      const col = schema?.columns.find((c) => c.slotId === slot.slotId);
      const requiredFloor = col?.requiredIntegFloor;
      if (requiredFloor !== undefined && requiredFloor.length > 0) {
        const floorOk = input.integTable.satisfiesRequiredFloor(
          slot.integId,
          requiredFloor,
          {
            entityKey: row.primaryKey,
            slotId: slot.slotId,
            currentSlotWriteSeq: slot.lastSlotWriteSeq,
          },
        );
        if (!floorOk) {
          throw new RecoveryFloorViolationError(
            `RecoveryCommit(${input.targetSeq}) refused atomically: row (${row.relationId}, ${row.primaryKey}) slot ${slot.slotId} fails tightened requiredIntegFloor [${
              requiredFloor.join(", ")
            }]`,
          );
        }
      }
      const colDeclared = col?.declaredConfId ?? PUBLIC_CONF_ID;
      const slotBranchClamp = input.confInterner.joinConf(
        branchDeclared,
        colDeclared,
      );
      clampedSlots.push({
        slotId: slot.slotId,
        confId: input.confInterner.joinConf(slot.confId, slotBranchClamp),
        integId: slot.integId, // Original valueBound + provenance preserved intact.
        lastSlotWriteSeq: slot.lastSlotWriteSeq,
        ...(slot.expiryEpochSec !== undefined
          ? { expiryEpochSec: slot.expiryEpochSec }
          : {}),
      });
    }

    const restoredDraft: Omit<StoredTuple, "encodedBytes"> = {
      relationId: row.relationId,
      descriptorId: row.descriptorId,
      primaryKey: row.primaryKey,
      createdSeq: row.createdSeq,
      opIdx: row.opIdx,
      updatedSeq: nextSeq,
      header: {
        declaredConfId: clampedHeaderDeclared,
        declaredIntegId: row.header.declaredIntegId,
        derivedConfId: row.header.derivedConfId,
        derivedIntegId: row.header.derivedIntegId,
        shapeConfId: row.header.shapeConfId,
        linkCarriedConfId: row.header.linkCarriedConfId,
      },
      slots: clampedSlots,
      values: row.values,
      ...(row.issuerDid !== undefined ? { issuerDid: row.issuerDid } : {}),
      ...(row.writerPlanHash !== undefined
        ? { writerPlanHash: row.writerPlanHash }
        : {}),
    };
    const encodedBytes = encodeBinaryTuple(restoredDraft, schema?.columns);
    survivingRestored.push({ ...restoredDraft, encodedBytes });
  }

  const restoredByKey = new Map<string, StoredTuple>();
  for (const t of survivingRestored) {
    restoredByKey.set(`${t.relationId}\0${t.primaryKey}`, t);
  }

  const deltas: ZSetDelta[] = [];
  for (const relId of schemaByRel.keys()) {
    const liveRows = input.store.scanRelation(relId);
    for (const live of liveRows) {
      const key = `${live.relationId}\0${live.primaryKey}`;
      if (!restoredByKey.has(key)) {
        deltas.push({ relationId: relId, tuple: live, weight: -1 });
      }
    }
  }
  for (const restored of survivingRestored) {
    deltas.push({
      relationId: restored.relationId,
      tuple: restored,
      weight: 1,
    });
  }

  return input.store.commitWave({
    eventId: input.eventId,
    actorDid: input.ownerDid,
    timeSec: input.restoreTimeSec,
    partition: { kind: "space" },
    deltas,
    stagedOutboxIntents: [],
  });
}

function isTupleExpiredAt(
  row: StoredTuple,
  confInterner: ConfClassInterner,
  nowSec: number,
): boolean {
  if (
    !confInterner.canFlowStructural(
      row.header.declaredConfId,
      row.header.declaredConfId,
      nowSec,
    ) ||
    !confInterner.canFlowStructural(
      row.header.derivedConfId,
      row.header.derivedConfId,
      nowSec,
    ) ||
    !confInterner.canFlowStructural(
      row.header.shapeConfId,
      row.header.shapeConfId,
      nowSec,
    )
  ) {
    return true;
  }
  for (const slot of row.slots) {
    if (slot.expiryEpochSec !== undefined && nowSec > slot.expiryEpochSec) {
      return true;
    }
    if (!confInterner.canFlowStructural(slot.confId, slot.confId, nowSec)) {
      return true;
    }
  }
  return false;
}

//
// Live `fieldUid` Schema Evolution & Verb Variance Engine
//

/** Typed verb parameter or output descriptor checked for safe variance. */
export interface VerbTypeSpec {
  /** Base scalar or structured type (`"utf8"`, `"i64"`, `"never"`, `"unknown"`, etc.). */
  readonly baseType: string;

  /** Whether `null` is permitted. */
  readonly nullable: boolean;

  /** Confidentiality class bound for this parameter or return slot. */
  readonly confId: ConfClassId;

  /** Required integrity floor atoms for this parameter or return slot. */
  readonly requiredIntegAtoms?: readonly CfcAtom[];
}

/** Verb signature checked under contravariant-input / covariant-output rules. */
export interface VerbSignature {
  /** Verb name within the pattern module. */
  readonly verbName: string;

  /** Ordered input parameter type descriptors. */
  readonly inputTypes: readonly VerbTypeSpec[];

  /** Output return type descriptor. */
  readonly outputType: VerbTypeSpec;
}

/** Explicit authorization certificate for a breaking verb signature change. */
export interface ScopedBreakCertificate {
  /** Verb name covered by this certificate. */
  readonly verbName: string;

  /** Specific breaking change kind authorized. */
  readonly breakKind:
    | "input-narrowing"
    | "input-arity"
    | "output-widening";

  /** Source epoch covered by the certificate. */
  readonly fromEpoch: number;

  /** Target epoch covered by the certificate. */
  readonly toEpoch: number;

  /** Principal or governance authority issuing the certificate. */
  readonly issuedBy: string;
}

/** Result returned by `SchemaEvolutionEngine.checkVerbEvolution()`. */
export interface VerbEvolutionResult {
  /** `true` when compatible or covered by matching `ScopedBreakCertificate`s. */
  readonly compatible: boolean;

  /** Detailed breaking-change descriptions uncovered by certificates. */
  readonly breakingChanges: readonly string[];

  /** Whether a `ScopedBreakCertificate` was needed to permit the change. */
  readonly usedCertificates: readonly ScopedBreakCertificate[];
}

/** Options passed to `SchemaEvolutionEngine.migrateBatchCommit()`. */
export interface MigrateBatchOptions {
  /** Caller `readBasis` `pieceCodeEpoch` verified against active epoch. */
  readonly pieceCodeEpoch: number;

  /** Maximum number of rows migrated in this micro-batch wave. */
  readonly batchSize: number;

  /** Keyset cursor (`primaryKey`) after which to resume scanning. */
  readonly afterPrimaryKey?: string;

  /** Acting principal DID for the `MigrateBatchCommit` wave. */
  readonly actorDid: string;

  /** Coarse timestamp in epoch seconds. */
  readonly timeSec: number;

  /** Optional work counters incremented during scan/check. */
  readonly counters?: WorkCounters;
}

/** Result returned by `SchemaEvolutionEngine.migrateBatchCommit()`. */
export interface MigrateBatchResult {
  /** Number of pre-upgrade rows upgraded in this micro-batch wave. */
  readonly migratedCount: number;

  /** Last primary key visited in this batch, or `undefined` when done. */
  readonly nextCursorPrimaryKey: string | undefined;

  /** `true` when no further rows remain in the relation scan. */
  readonly done: boolean;

  /** Store commit result when `migratedCount > 0`. */
  readonly commitResult?: CommitWaveResult;
}

/**
 * Enforces permanent non-reused `fieldUid` lineage, `pieceCodeEpoch`
 * `readBasis` fencing, dynamic per-row `requiredIntegFloor` checks on
 * pre-upgrade `descriptorId` tuples, sequenced `MigrateBatchCommit`
 * micro-batches, and contravariant-input / covariant-output verb evolution.
 */
export class SchemaEvolutionEngine {
  readonly #retiredFieldUids = new Map<RelationId, Set<FieldUid>>();
  readonly #fieldLineage = new Map<
    RelationId,
    Map<FieldUid, { name: string; readonly kind: ColumnKind }>
  >();
  readonly #projectionCache = new ProjectionLayoutCache();
  #activePieceCodeEpoch: number;
  #projectionSeq = 1;

  /** Constructs an instance initialized at `initialEpoch` (default `1`). */
  constructor(initialEpoch = 1) {
    this.#activePieceCodeEpoch = initialEpoch;
  }

  //
  // Instance members
  //

  /** Current active `pieceCodeEpoch` enforced on `readBasis` checks. */
  get activePieceCodeEpoch(): number {
    return this.#activePieceCodeEpoch;
  }

  /** Set of permanently retired `fieldUid`s for `relationId`. */
  retiredFieldUidsFor(relationId: RelationId): ReadonlySet<FieldUid> {
    return this.#retiredFieldUids.get(relationId) ?? new Set();
  }

  /** Registers an initial schema's `fieldUid` lineage without advancing epoch. */
  registerInitialSchema(schema: RelationSchema): void {
    const lineage = new Map<
      FieldUid,
      { name: string; readonly kind: ColumnKind }
    >();
    const retired = this.#retiredFieldUids.get(schema.relationId) ?? new Set();
    for (const col of schema.columns) {
      if (retired.has(col.fieldUid)) {
        throw new FieldUidReuseError(
          `fieldUid ${col.fieldUid} on relation ${schema.relationId} was previously retired and cannot be reused`,
        );
      }
      if (lineage.has(col.fieldUid)) {
        throw new SchemaLineageError(
          `Duplicate fieldUid ${col.fieldUid} in schema ${schema.name}`,
        );
      }
      lineage.set(col.fieldUid, { name: col.name, kind: col.kind });
    }
    this.#fieldLineage.set(schema.relationId, lineage);
    if (!this.#retiredFieldUids.has(schema.relationId)) {
      this.#retiredFieldUids.set(schema.relationId, retired);
    }
  }

  /**
   * Validates and records a live schema evolution from `prevSchema` to
   * `nextSchema`, retiring dropped `fieldUid`s permanently and rejecting reuse.
   */
  evolveSchema(
    prevSchema: RelationSchema,
    nextSchema: RelationSchema,
  ): void {
    if (prevSchema.relationId !== nextSchema.relationId) {
      throw new SchemaLineageError(
        `Relation ID mismatch: ${prevSchema.relationId} vs ${nextSchema.relationId}`,
      );
    }
    if (!this.#fieldLineage.has(prevSchema.relationId)) {
      this.registerInitialSchema(prevSchema);
    }
    const retired = this.#retiredFieldUids.get(prevSchema.relationId)!;
    const lineage = this.#fieldLineage.get(prevSchema.relationId)!;

    const nextUids = new Set<FieldUid>();
    for (const col of nextSchema.columns) {
      if (retired.has(col.fieldUid)) {
        throw new FieldUidReuseError(
          `fieldUid ${col.fieldUid} (${col.name}) on relation ${nextSchema.relationId} was permanently retired and cannot be reused`,
        );
      }
      if (nextUids.has(col.fieldUid)) {
        throw new SchemaLineageError(
          `Duplicate fieldUid ${col.fieldUid} in evolved schema ${nextSchema.name}`,
        );
      }
      nextUids.add(col.fieldUid);

      const prevInfo = lineage.get(col.fieldUid);
      if (prevInfo !== undefined && prevInfo.kind !== col.kind) {
        throw new SchemaLineageError(
          `Incompatible kind change on fieldUid ${col.fieldUid}: ${prevInfo.kind} -> ${col.kind}`,
        );
      }
    }

    for (const prevCol of prevSchema.columns) {
      if (!nextUids.has(prevCol.fieldUid)) {
        retired.add(prevCol.fieldUid);
        lineage.delete(prevCol.fieldUid);
      }
    }
    for (const col of nextSchema.columns) {
      lineage.set(col.fieldUid, { name: col.name, kind: col.kind });
    }
  }

  /** Advances `activePieceCodeEpoch` monotonically (`nextEpoch > active`). */
  advancePieceCodeEpoch(nextEpoch: number): void {
    if (nextEpoch <= this.#activePieceCodeEpoch) {
      throw new ReadBasisStaleEpochError(
        `pieceCodeEpoch must advance monotonically (${nextEpoch} <= ${this.#activePieceCodeEpoch})`,
      );
    }
    this.#activePieceCodeEpoch = nextEpoch;
  }

  /** Fences any caller whose `readBasis` `pieceCodeEpoch` lags behind active. */
  assertReadBasis(callerPieceCodeEpoch: number): void {
    if (callerPieceCodeEpoch < this.#activePieceCodeEpoch) {
      throw new ReadBasisStaleEpochError(
        `Stale readBasis pieceCodeEpoch=${callerPieceCodeEpoch} < active=${this.#activePieceCodeEpoch}`,
      );
    }
  }

  /**
   * Dynamically checks every column of `targetSchema` against a pre-upgrade
   * `tuple` projected by `fieldUid` so unverified legacy values or defaults are
   * never laundered past a tightened `requiredIntegFloor`.
   */
  checkPreUpgradeTupleIntegrity(
    tuple: StoredTuple,
    prevSchema: RelationSchema,
    targetSchema: RelationSchema,
    integTable: IntegRecordTable,
  ): {
    readonly ok: boolean;
    readonly failingFieldUids: readonly FieldUid[];
  } {
    const projId = this.#projectionSeq++;
    const projected = this.#projectionCache.projectTuple(tuple, prevSchema, {
      projectionId: projId,
      columns: targetSchema.columns,
    });
    const failingFieldUids: FieldUid[] = [];
    for (let i = 0; i < targetSchema.columns.length; i++) {
      const col = targetSchema.columns[i];
      if (
        col.requiredIntegFloor !== undefined &&
        col.requiredIntegFloor.length > 0
      ) {
        const slotMeta = projected.slots[i];
        if (
          !integTable.satisfiesRequiredFloor(
            slotMeta.integId,
            col.requiredIntegFloor,
            {
              entityKey: tuple.primaryKey,
              slotId: slotMeta.slotId,
              currentSlotWriteSeq: slotMeta.lastSlotWriteSeq,
            },
          )
        ) {
          failingFieldUids.push(col.fieldUid);
        }
      }
    }
    return { ok: failingFieldUids.length === 0, failingFieldUids };
  }

  /**
   * Runs one sequenced `MigrateBatchCommit` micro-batch (`<= batchSize` rows)
   * upgrading pre-upgrade `descriptorId` tuples to `nextSchema` after checking
   * `readBasis` and dynamic `requiredIntegFloor` constraints.
   */
  migrateBatchCommit(
    store: TupleStore,
    prevSchema: RelationSchema,
    nextSchema: RelationSchema,
    integTable: IntegRecordTable,
    options: MigrateBatchOptions,
  ): MigrateBatchResult {
    this.assertReadBasis(options.pieceCodeEpoch);
    if (options.batchSize <= 0) {
      throw new RangeError(`batchSize must be > 0, got ${options.batchSize}`);
    }

    const scanned = store.scanRelation(nextSchema.relationId, {
      afterPrimaryKey: options.afterPrimaryKey,
      limit: options.batchSize,
      counters: options.counters,
    });
    if (scanned.length === 0) {
      return {
        migratedCount: 0,
        nextCursorPrimaryKey: options.afterPrimaryKey,
        done: true,
      };
    }

    const projId = this.#projectionSeq++;
    const deltas: ZSetDelta[] = [];
    const nextSeq = store.headSeq() + 1;

    for (const tuple of scanned) {
      if (tuple.descriptorId === nextSchema.descriptorId) {
        continue;
      }
      const floorCheck = this.checkPreUpgradeTupleIntegrity(
        tuple,
        prevSchema,
        nextSchema,
        integTable,
      );
      if (!floorCheck.ok) {
        throw new IntegrityFloorLaunderingError(
          `MigrateBatchCommit refused for (${tuple.relationId}, ${tuple.primaryKey}): fieldUids [${
            floorCheck.failingFieldUids.join(", ")
          }] fail tightened requiredIntegFloor`,
        );
      }

      const projected = this.#projectionCache.projectTuple(tuple, prevSchema, {
        projectionId: projId,
        columns: nextSchema.columns,
      });
      const upgradedSlots: TupleSlotMeta[] = projected.slots.map((s, idx) => ({
        ...s,
        slotId: nextSchema.columns[idx].slotId,
      }));
      const upgradedDraft: Omit<StoredTuple, "encodedBytes"> = {
        relationId: nextSchema.relationId,
        descriptorId: nextSchema.descriptorId,
        primaryKey: tuple.primaryKey,
        createdSeq: tuple.createdSeq,
        opIdx: deltas.length,
        updatedSeq: nextSeq,
        header: tuple.header,
        slots: upgradedSlots,
        values: projected.values,
        ...(tuple.issuerDid !== undefined
          ? { issuerDid: tuple.issuerDid }
          : {}),
        ...(tuple.writerPlanHash !== undefined
          ? { writerPlanHash: tuple.writerPlanHash }
          : {}),
      };
      const encodedBytes = encodeBinaryTuple(
        upgradedDraft,
        nextSchema.columns,
      );
      deltas.push({
        relationId: nextSchema.relationId,
        tuple: { ...upgradedDraft, encodedBytes },
        weight: 1,
      });
    }

    const lastPk = scanned[scanned.length - 1].primaryKey;
    const done = scanned.length < options.batchSize;

    if (deltas.length === 0) {
      return {
        migratedCount: 0,
        nextCursorPrimaryKey: lastPk,
        done,
      };
    }

    const commitResult = store.commitWave(
      {
        eventId:
          `migrate:${nextSchema.relationId}:d${nextSchema.descriptorId}:${nextSeq}`,
        actorDid: options.actorDid,
        timeSec: options.timeSec,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      options.counters,
    );

    return {
      migratedCount: deltas.length,
      nextCursorPrimaryKey: lastPk,
      done,
      commitResult,
    };
  }

  /**
   * Checks verb signature evolution under contravariant-input (`prevInput <:
   * nextInput`) and covariant-output (`nextOutput <: prevOutput`) rules,
   * requiring a matching {@link ScopedBreakCertificate} for breaking changes.
   */
  checkVerbEvolution(
    prevVerb: VerbSignature,
    nextVerb: VerbSignature,
    fromEpoch: number,
    toEpoch: number,
    canFlow: (srcConfId: ConfClassId, dstConfId: ConfClassId) => boolean,
    certificates: readonly ScopedBreakCertificate[] = [],
  ): VerbEvolutionResult {
    const breakingChanges: string[] = [];
    const usedCertificates: ScopedBreakCertificate[] = [];

    const findCert = (
      breakKind: ScopedBreakCertificate["breakKind"],
    ): ScopedBreakCertificate | undefined =>
      certificates.find(
        (c) =>
          c.verbName === nextVerb.verbName &&
          c.breakKind === breakKind &&
          c.fromEpoch <= fromEpoch &&
          c.toEpoch >= toEpoch,
      );

    if (nextVerb.inputTypes.length !== prevVerb.inputTypes.length) {
      const cert = findCert("input-arity");
      if (cert !== undefined) {
        usedCertificates.push(cert);
      } else {
        breakingChanges.push(
          `verb ${nextVerb.verbName} input arity changed (${prevVerb.inputTypes.length} -> ${nextVerb.inputTypes.length}) without ScopedBreakCertificate`,
        );
      }
    }

    const sharedInputs = Math.min(
      prevVerb.inputTypes.length,
      nextVerb.inputTypes.length,
    );
    for (let i = 0; i < sharedInputs; i++) {
      // Contravariant inputs: previous inputs must be subtypes of new inputs.
      if (
        !isVerbTypeSubtype(
          prevVerb.inputTypes[i],
          nextVerb.inputTypes[i],
          canFlow,
        )
      ) {
        const cert = findCert("input-narrowing");
        if (cert !== undefined) {
          usedCertificates.push(cert);
        } else {
          breakingChanges.push(
            `verb ${nextVerb.verbName} input[${i}] narrowed incompatibly without ScopedBreakCertificate`,
          );
        }
      }
    }

    // Covariant outputs: new output must be a subtype of previous output.
    if (!isVerbTypeSubtype(nextVerb.outputType, prevVerb.outputType, canFlow)) {
      const cert = findCert("output-widening");
      if (cert !== undefined) {
        usedCertificates.push(cert);
      } else {
        breakingChanges.push(
          `verb ${nextVerb.verbName} output widened incompatibly without ScopedBreakCertificate`,
        );
      }
    }

    return {
      compatible: breakingChanges.length === 0,
      breakingChanges,
      usedCertificates,
    };
  }
}

function isVerbTypeSubtype(
  sub: VerbTypeSpec,
  sup: VerbTypeSpec,
  canFlow: (srcConfId: ConfClassId, dstConfId: ConfClassId) => boolean,
): boolean {
  if (
    sub.baseType !== "never" &&
    sup.baseType !== "unknown" &&
    sub.baseType !== sup.baseType
  ) {
    return false;
  }
  if (sub.nullable && !sup.nullable) {
    return false;
  }
  if (!canFlow(sub.confId, sup.confId)) {
    return false;
  }
  const supAtoms = sup.requiredIntegAtoms ?? [];
  if (supAtoms.length > 0) {
    const subAtoms = sub.requiredIntegAtoms ?? [];
    for (const req of supAtoms) {
      if (!subAtoms.some((a) => deepEqual(a, req))) {
        return false;
      }
    }
  }
  return true;
}
