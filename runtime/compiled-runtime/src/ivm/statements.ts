/**
 * Owned `Relation<T>`, multi-issuer stand-off `Statement<R>` universes,
 * CFC §8.2.4 reference-taint inclusion, DoS-safe confidential routing,
 * rate-bounded cross-space notices, §8.17 viewer evaluation, §8.17.6
 * `MemberSnapshotVault`, and the self-contained `InMemoryTupleStore`.
 */

import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";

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
  AcceptScope,
  CapabilityRef,
  CommitWaveInput,
  CommitWaveResult,
  ConfClassId,
  ContentDigest,
  EgressOutcomeRecord,
  IntegRecordId,
  RelationId,
  RelationSchema,
  RowLabelHeader,
  RowMode,
  ScalarValue,
  SeqNo,
  StagedOutboxIntent,
  StoredTuple,
  TupleSlotMeta,
  TupleStore,
  UserSeqNo,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import { encodeBinaryTuple, isCapabilityRef } from "../vm/mod.ts";

const TEXT_ENCODER = new TextEncoder();
const LTHASH_LANES = 1024;
const DEFAULT_MAX_NOTICES_PER_WINDOW = 10;
const DEFAULT_NOTICE_WINDOW_SEC = 60;

/** Named capability universe scoping which relations and issuers are reachable. */
export interface CapabilityUniverse {
  /** Unique capability universe identifier. */
  readonly universeId: string;

  /** Owning space DID for this universe. */
  readonly spaceDid: string;

  /** Explicit relation IDs visible within this universe. */
  readonly relationIds: readonly RelationId[];

  /** Optional allowlist of statement issuer DIDs admitted in this universe. */
  readonly authorizedIssuers?: readonly string[];

  /** Default max cross-space notices per `(issuerDid, targetSpaceDid)` window. */
  readonly maxNoticesPerWindow?: number;

  /** Default cross-space notice rate window in seconds. */
  readonly noticeWindowSec?: number;
}

/** Definition of a stand-off `AspectDef` statement relation inside a universe. */
export interface AspectDef {
  /** Numeric relation ID of the backing statement table. */
  readonly relationId: RelationId;

  /** Symbolic aspect name. */
  readonly aspectName: string;

  /** Capability universe owning this aspect definition. */
  readonly universeId: string;

  /** Relation schema describing statement slots and §8.17 skip policy. */
  readonly schema: RelationSchema;

  /** Reader ceiling of the target space for cross-space `notice` gating. */
  readonly targetSpaceReaderCeilingConfId?: ConfClassId;

  /** Optional override for max notices per `(issuerDid, targetSpaceDid)` window. */
  readonly maxNoticesPerWindow?: number;

  /** Optional override for rate window width in seconds. */
  readonly noticeWindowSec?: number;
}

/** Rate-bounded cross-space notice emitted for eligible foreign statements. */
export interface CrossSpaceNotice {
  /** Deterministic notice identifier. */
  readonly noticeId: string;

  /** Source space DID where the statement was committed. */
  readonly sourceSpaceDid: string;

  /** Foreign target space DID named by the target capability. */
  readonly targetSpaceDid: string;

  /** Statement relation ID. */
  readonly relationId: RelationId;

  /** Subject capability handle ID. */
  readonly subjectHandleId: string;

  /** Target capability handle ID. */
  readonly targetHandleId: string;

  /** Authenticated issuer DID. */
  readonly issuerDid: string;

  /** Caller-assigned statement identifier. */
  readonly statementId: string;

  /** Existence confidentiality class attached to the statement. */
  readonly existenceConfId: ConfClassId;

  /** Sequence number at which the statement was committed. */
  readonly committedSeq: number;

  /** Coarse commit timestamp in seconds. */
  readonly emittedAtSec: number;
}

/** Provenance-tagged value returned from statement and aspect queries. */
export interface Provenanced<T> {
  /** Payload scalar value. */
  readonly value: T;

  /** Authenticated issuer DID. */
  readonly issuerDid: string;

  /** Verified `PlanBundle` digest that produced the statement. */
  readonly planHash: ContentDigest;

  /** Effective presence confidentiality class (`left.row ⊔ cap.link ⊔ shape`). */
  readonly presenceConfId: ConfClassId;

  /** Untouched payload integrity record identifier. */
  readonly payloadIntegId: IntegRecordId;
}

/** Structured CFC §8.17.2 skip audit entry recorded when strata are withheld. */
export interface SkipAuditRecord {
  /** Identifier of the query that skipped uncleared strata. */
  readonly queryId: string;

  /** Viewer principal DID for whom the query ran. */
  readonly viewerPrincipal: string | undefined;

  /** Number of non-empty uncleared strata or rows skipped. */
  readonly skippedStrataCount: number;

  /** Coarse query timestamp in epoch seconds. */
  readonly timestampSec: number;

  /** Optional relation ID associated with the skip event. */
  readonly relationId?: RelationId;
}

/** Parameters evaluating `accepted(by: AcceptScope)` predicates. */
export interface AcceptScopeConfig {
  /** Acceptance scope mode. */
  readonly scope: AcceptScope;

  /** Current viewer DID for `"currentUser"` acceptance. */
  readonly viewerPrincipal?: string;

  /** Space owner DID for `"spaceOwner"` acceptance. */
  readonly spaceOwnerDid?: string;

  /** Space member DIDs for `"anySpaceMember"` acceptance. */
  readonly spaceMemberDids?: ReadonlySet<string>;

  /** Explicit principal allowlist for `"namedPrincipals"` acceptance. */
  readonly namedPrincipals?: ReadonlySet<string>;
}

/** Input for writing a row to an owned `Relation<T>` inside a universe. */
export interface RelationWriteInput {
  /** Capability universe ID. */
  readonly universeId: string;

  /** Target owned relation ID. */
  readonly relationId: RelationId;

  /** Canonical primary key string. */
  readonly primaryKey: string;

  /** Slot values aligned with `schema.columns`. */
  readonly values: readonly ScalarValue[];

  /** Optional per-slot confidentiality classes (`PUBLIC_CONF_ID` default). */
  readonly slotConfIds?: readonly ConfClassId[];

  /** Optional per-slot integrity records (`EMPTY_INTEG_ID` default). */
  readonly slotIntegIds?: readonly IntegRecordId[];

  /** Optional per-slot `Expires(epochSec)` deadlines. */
  readonly slotExpiryEpochSecs?: readonly (number | undefined)[];

  /** Optional row header overrides. */
  readonly header?: Partial<RowLabelHeader>;

  /** Acting actor security context. */
  readonly actorContext: ActorContext;

  /** Program-counter confidentiality at the write site. */
  readonly pcConfId?: ConfClassId;

  /** Program-counter integrity at the write site. */
  readonly pcIntegId?: IntegRecordId;

  /** Verified `PlanBundle` digest producing this write. */
  readonly writerPlanHash?: ContentDigest;

  /** Optional counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result of writing to an owned `Relation<T>`. */
export type RelationWriteResult =
  | {
    readonly permitted: true;
    readonly committedSeq: number;
    readonly partition:
      | { readonly kind: "space" }
      | { readonly kind: "user"; readonly ownerDid: string };
    readonly tuple: StoredTuple;
  }
  | {
    readonly permitted: false;
    readonly reason: string;
  };

/** Input for committing a multi-issuer stand-off `Statement<R>`. */
export interface StatementCommitInput {
  /** Capability universe ID. */
  readonly universeId: string;

  /** Statement relation ID. */
  readonly relationId: RelationId;

  /** Subject entity capability reference. */
  readonly subject: CapabilityRef;

  /** Target entity capability reference. */
  readonly target: CapabilityRef;

  /** Authenticated issuer DID. */
  readonly issuerDid: string;

  /** Unique statement identifier within `(subject, target, issuer)`. */
  readonly statementId: string;

  /** Payload value stored on the statement. */
  readonly payload: ScalarValue;

  /** Payload confidentiality class (`PUBLIC_CONF_ID` default). */
  readonly payloadConfId?: ConfClassId;

  /** Payload integrity record (`EMPTY_INTEG_ID` default). */
  readonly payloadIntegId?: IntegRecordId;

  /** Optional payload `Expires(epochSec)` deadline. */
  readonly payloadExpiryEpochSec?: number;

  /** Program-counter confidentiality at the commit site. */
  readonly pcConfId?: ConfClassId;

  /** Program-counter integrity at the commit site. */
  readonly pcIntegId?: IntegRecordId;

  /** Acting actor context (`viewerPrincipal` must match `issuerDid`). */
  readonly actorContext: ActorContext;

  /** Verified `PlanBundle` digest producing this statement. */
  readonly writerPlanHash: ContentDigest;

  /** Optional counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result of committing a multi-issuer `Statement<R>`. */
export type StatementCommitResult =
  | {
    readonly permitted: true;
    readonly primaryKey: string;
    readonly committedSeq: number;
    readonly existenceConfId: ConfClassId;
    readonly partition:
      | { readonly kind: "space" }
      | { readonly kind: "user"; readonly ownerDid: string };
    readonly tuple: StoredTuple;
    readonly notice?: CrossSpaceNotice;
    readonly rateLimited: boolean;
  }
  | {
    readonly permitted: false;
    readonly reason: string;
  };

/** Input for retracting a single issuer's `Statement<R>`. */
export interface StatementRetractInput {
  /** Capability universe ID. */
  readonly universeId: string;

  /** Statement relation ID. */
  readonly relationId: RelationId;

  /** Subject handle ID. */
  readonly subjectHandleId: string;

  /** Target handle ID. */
  readonly targetHandleId: string;

  /** Issuer DID whose claim is being retracted. */
  readonly issuerDid: string;

  /** Statement ID to retract. */
  readonly statementId: string;

  /** Acting actor context. */
  readonly actorContext: ActorContext;

  /** Optional counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result of retracting a statement. */
export type StatementRetractResult =
  | {
    readonly permitted: true;
    readonly retracted: boolean;
    readonly committedSeq?: number;
    readonly partition?:
      | { readonly kind: "space" }
      | { readonly kind: "user"; readonly ownerDid: string };
  }
  | {
    readonly permitted: false;
    readonly reason: string;
  };

/** Optional left-hand join context for `queryStatements()` provenance tracking. */
export interface StatementLeftContext {
  /** Left-hand row confidentiality class (`left.rowConf`). */
  readonly rowConfId: ConfClassId;

  /** Capability traversed from left-hand row (`left.cap`). */
  readonly cap: CapabilityRef;

  /** Untouched base record integrity (`baseIntegId`). */
  readonly baseIntegId: IntegRecordId;
}

/** Query parameters for evaluating statements in a named capability universe. */
export interface StatementQueryInput {
  /** Query identifier for §8.17.2 skip auditing. */
  readonly queryId: string;

  /** Capability universe ID. */
  readonly universeId: string;

  /** Statement relation ID. */
  readonly relationId: RelationId;

  /** Optional target handle ID to probe via `refin`. */
  readonly targetHandleId?: string;

  /** Optional `AcceptScope` filter over issuer authority. */
  readonly accept?: AcceptScopeConfig;

  /** §8.17 row-set read mode (`"fail"` default). */
  readonly rowMode?: RowMode;

  /** Acting viewer context. */
  readonly actorContext: ActorContext;

  /** Optional display boundary override. */
  readonly boundary?: BoundaryProfile;

  /** Optional isolated user partition DID to include alongside shared rows. */
  readonly includeUserPartitionDid?: string;

  /** Optional left-hand join context for §8.2.4 presence taint. */
  readonly leftContext?: StatementLeftContext;

  /** Optional counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result of querying statements under CFC §8.17. */
export type StatementQueryResult =
  | {
    readonly status: "ok";
    readonly items: readonly Provenanced<ScalarValue>[];
    readonly baseIntegId?: IntegRecordId;
    readonly effectiveConfId: ConfClassId;
    readonly skipAuditRecord?: SkipAuditRecord;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
    readonly items: readonly [];
  };

/** Immutable projected member snapshot handle minted under CFC §8.17.6. */
export interface MemberSnapshotHandle {
  /** Discriminant identifying a projected snapshot handle. */
  readonly kind: "member_snapshot";

  /** Content- and namespace-addressed immutable snapshot identifier. */
  readonly snapshotId: string;

  /** Selection input confidentiality `S` carried at the result slot. */
  readonly selectionConfId: ConfClassId;

  /** Membership confidentiality carried at the result slot. */
  readonly membershipConfId: ConfClassId;

  /** Member's own payload confidentiality label. */
  readonly payloadConfId: ConfClassId;

  /** Member's own payload integrity label. */
  readonly payloadIntegId: IntegRecordId;
}

/** Input to `MemberSnapshotVault.mintSnapshot()`. */
export interface MintSnapshotInput<T extends ScalarValue> {
  /** Query selection input confidentiality `S`. */
  readonly selectionConfId: ConfClassId;

  /** Membership confidentiality of the slot. */
  readonly membershipConfId: ConfClassId;

  /** Member payload confidentiality. */
  readonly payloadConfId: ConfClassId;

  /** Member payload integrity. */
  readonly payloadIntegId: IntegRecordId;

  /** Immutable member payload value. */
  readonly value: T;
}

/** Result of resolving a `MemberSnapshotHandle`. */
export type SnapshotResolveResult<T> =
  | {
    readonly status: "ok";
    readonly value: T;
    readonly effectiveConfId: ConfClassId;
    readonly payloadIntegId: IntegRecordId;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
  };

/** Result of resolving a live `CapabilityRef` against `TupleStore`. */
export type LiveCapabilityResolveResult =
  | {
    readonly status: "ok";
    readonly tuple: StoredTuple;
    readonly effectiveConfId: ConfClassId;
  }
  | { readonly status: "not_found" }
  | { readonly status: "refused"; readonly reason: string };

interface CheckpointEntry {
  readonly planHash: ContentDigest;
  readonly atSeq: SeqNo;
  readonly payload: Uint8Array;
}

interface AspectDeltaEntry {
  readonly seq: SeqNo;
  readonly delta: ZSetDelta;
}

interface SnapshotVaultEntry {
  readonly value: ScalarValue;
  readonly selectionConfId: ConfClassId;
  readonly membershipConfId: ConfClassId;
  readonly payloadConfId: ConfClassId;
  readonly payloadIntegId: IntegRecordId;
}

/** Computes the canonical primary key for a multi-issuer statement. */
export function statementPrimaryKey(
  subjectHandleId: string,
  targetHandleId: string,
  issuerDid: string,
  statementId: string,
): string {
  return JSON.stringify([
    subjectHandleId,
    targetHandleId,
    issuerDid,
    statementId,
  ]);
}

/** Evaluates `accepted(by: AcceptScope)` against `issuerDid`. */
export function matchesAcceptScope(
  issuerDid: string | undefined,
  config: AcceptScopeConfig,
): boolean {
  if (issuerDid === undefined || issuerDid.length === 0) {
    return false;
  }
  switch (config.scope) {
    case "currentUser":
      return config.viewerPrincipal !== undefined &&
        issuerDid === config.viewerPrincipal;
    case "spaceOwner":
      return config.spaceOwnerDid !== undefined &&
        issuerDid === config.spaceOwnerDid;
    case "anySpaceMember":
      return config.spaceMemberDids === undefined ||
        config.spaceMemberDids.has(issuerDid);
    case "namedPrincipals":
      return config.namedPrincipals !== undefined &&
        config.namedPrincipals.has(issuerDid);
  }
}

/** Computes a 2,048-byte BLAKE3 XOF digest of a stored tuple for LtHash. */
function tupleLtHashBytes(tuple: StoredTuple): Uint8Array {
  const keyBytes = TEXT_ENCODER.encode(tuple.primaryKey);
  const input = new Uint8Array(8 + keyBytes.length + tuple.encodedBytes.length);
  const view = new DataView(input.buffer);
  view.setUint32(0, tuple.relationId, true);
  view.setUint32(4, keyBytes.length, true);
  input.set(keyBytes, 8);
  input.set(tuple.encodedBytes, 8 + keyBytes.length);
  return blake3(input, { dkLen: LTHASH_LANES * 2 });
}

/** Adds or subtracts `xofBytes` (`+1` / `-1`) in `Uint16Array` mod 65536. */
function applyLtHashDelta(
  acc: Uint16Array,
  xofBytes: Uint8Array,
  sign: 1 | -1,
): void {
  const view = new DataView(
    xofBytes.buffer,
    xofBytes.byteOffset,
    xofBytes.byteLength,
  );
  for (let i = 0; i < LTHASH_LANES; i++) {
    const lane = view.getUint16(i * 2, true);
    acc[i] = (acc[i] + sign * lane) & 0xffff;
  }
}

/** Binary search for the first index in `sorted` strictly greater than `key`. */
function upperBoundUtf8(sorted: readonly string[], key: string): number {
  let lo = 0;
  let hi = sorted.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (utf8Compare(sorted[mid], key) <= 0) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

/**
 * Self-contained in-memory `TupleStore` implementing shared `cur`, isolated
 * `user_cur` with independent `userHeadSeq`, `refin` inverse target-cap index,
 * per-relation Aspect posting log (`readAspectDeltasSince`), `O(|Δ|)` LtHash,
 * MMR root digest, disposable `mat` checkpoints, and `COLD` park/wake.
 */
export class InMemoryTupleStore implements TupleStore {
  readonly #spaceDid: string;
  readonly #schemas = new Map<RelationId, RelationSchema>();
  readonly #sharedCur = new Map<RelationId, Map<string, StoredTuple>>();
  readonly #sharedSortedKeys = new Map<RelationId, string[]>();
  readonly #sharedSortedDirty = new Set<RelationId>();
  readonly #sharedRefin = new Map<RelationId, Map<string, Set<string>>>();
  readonly #sharedRelationSeq = new Map<RelationId, SeqNo>();
  readonly #aspectLogByRelation = new Map<RelationId, AspectDeltaEntry[]>();

  readonly #userHeadSeqs = new Map<string, UserSeqNo>();
  readonly #userCur = new Map<
    string,
    Map<RelationId, Map<string, StoredTuple>>
  >();
  readonly #userRefin = new Map<
    string,
    Map<RelationId, Map<string, Set<string>>>
  >();

  readonly #ltHashAcc = new Uint16Array(LTHASH_LANES);
  readonly #mmrPeaks: { readonly height: number; readonly hash: Uint8Array }[] =
    [];
  readonly #pendingOutbox = new Map<string, StagedOutboxIntent>();
  readonly #egressOutcomes: EgressOutcomeRecord[] = [];
  readonly #checkpoints = new Map<string, CheckpointEntry>();

  #ltHashDirty = true;
  #cachedLtHashHex = "";
  #mmrDirty = true;
  #cachedMmrRootHex = "";
  #sharedHeadSeq: SeqNo = 0;
  #parkedCold = false;
  #closed = false;

  /** Constructs an in-memory store bound to `spaceDid`. */
  constructor(spaceDid = "did:key:z6MkSpace") {
    this.#spaceDid = spaceDid;
  }

  //
  // Instance members
  //

  /** @inheritDoc */
  get spaceDid(): string {
    return this.#spaceDid;
  }

  /** @inheritDoc */
  headSeq(): SeqNo {
    return this.#sharedHeadSeq;
  }

  /** @inheritDoc */
  userHeadSeq(ownerDid: string): UserSeqNo {
    return this.#userHeadSeqs.get(ownerDid) ?? 0;
  }

  /** Returns the highest shared commit sequence touching `relationId`, or `0`. */
  relationHeadSeq(relationId: RelationId): SeqNo {
    return this.#sharedRelationSeq.get(relationId) ?? 0;
  }

  /** Returns the registered `RelationSchema` for `relationId`, if any. */
  schemaOf(relationId: RelationId): RelationSchema | undefined {
    return this.#schemas.get(relationId);
  }

  /** Returns all registered relation schemas in ascending `relationId` order. */
  registeredSchemas(): readonly RelationSchema[] {
    return [...this.#schemas.values()].sort(
      (a, b) => a.relationId - b.relationId,
    );
  }

  /** @inheritDoc */
  currentLtHashHex(): string {
    if (this.#ltHashDirty) {
      const bytes = new Uint8Array(
        this.#ltHashAcc.buffer,
        this.#ltHashAcc.byteOffset,
        this.#ltHashAcc.byteLength,
      );
      this.#cachedLtHashHex = bytesToHex(blake3(bytes));
      this.#ltHashDirty = false;
    }
    return this.#cachedLtHashHex;
  }

  /** @inheritDoc */
  currentMmrRootHex(): string {
    if (this.#mmrDirty) {
      if (this.#mmrPeaks.length === 0) {
        this.#cachedMmrRootHex = bytesToHex(blake3(new Uint8Array(0)));
      } else {
        let acc = this.#mmrPeaks[this.#mmrPeaks.length - 1].hash;
        for (let i = this.#mmrPeaks.length - 2; i >= 0; i--) {
          const left = this.#mmrPeaks[i].hash;
          const combined = new Uint8Array(left.length + acc.length);
          combined.set(left, 0);
          combined.set(acc, left.length);
          acc = blake3(combined);
        }
        this.#cachedMmrRootHex = bytesToHex(acc);
      }
      this.#mmrDirty = false;
    }
    return this.#cachedMmrRootHex;
  }

  /** @inheritDoc */
  registerSchema(schema: RelationSchema): void {
    this.#assertActive();
    this.#schemas.set(schema.relationId, schema);
  }

  /** @inheritDoc */
  commitWave(
    wave: CommitWaveInput,
    counters?: WorkCounters,
  ): CommitWaveResult {
    this.#assertActive();
    return this.#applyWave(wave, counters, true);
  }

  /** @inheritDoc */
  commitGroup(
    waves: readonly CommitWaveInput[],
    counters?: WorkCounters,
  ): readonly CommitWaveResult[] {
    this.#assertActive();
    if (waves.length === 0) {
      return [];
    }
    const results: CommitWaveResult[] = [];
    for (let i = 0; i < waves.length; i++) {
      results.push(this.#applyWave(waves[i], counters, i === 0));
    }
    return results;
  }

  /** @inheritDoc */
  getTuple(
    relationId: RelationId,
    primaryKey: string,
    options?: {
      readonly userPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): StoredTuple | undefined {
    this.#assertActive();
    if (options?.counters !== undefined) {
      options.counters.indexSeeks += 1;
    }
    if (options?.userPartitionDid !== undefined) {
      const userVal = this.#userCur
        .get(options.userPartitionDid)
        ?.get(relationId)
        ?.get(primaryKey);
      if (userVal !== undefined) {
        if (options.counters !== undefined) {
          options.counters.rowsVisited += 1;
        }
        return userVal;
      }
    }
    const sharedVal = this.#sharedCur.get(relationId)?.get(primaryKey);
    if (sharedVal !== undefined && options?.counters !== undefined) {
      options.counters.rowsVisited += 1;
    }
    return sharedVal;
  }

  /** @inheritDoc */
  scanRelation(
    relationId: RelationId,
    options?: {
      readonly afterPrimaryKey?: string;
      readonly limit?: number;
      readonly includeUserPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): readonly StoredTuple[] {
    this.#assertActive();
    if (options?.counters !== undefined) {
      options.counters.indexSeeks += 1;
    }
    const sharedTable = this.#sharedCur.get(relationId);
    const userTable = options?.includeUserPartitionDid !== undefined
      ? this.#userCur.get(options.includeUserPartitionDid)?.get(relationId)
      : undefined;

    const afterKey = options?.afterPrimaryKey;
    const limit = options?.limit ?? Infinity;

    if (userTable === undefined || userTable.size === 0) {
      if (sharedTable === undefined || sharedTable.size === 0) {
        return [];
      }
      const keys = this.#sortedSharedKeysOf(relationId);
      const start = afterKey !== undefined ? upperBoundUtf8(keys, afterKey) : 0;
      const end = limit < keys.length - start
        ? start + Math.max(0, limit)
        : keys.length;
      const out: StoredTuple[] = [];
      for (let i = start; i < end; i++) {
        const tuple = sharedTable.get(keys[i]);
        if (tuple !== undefined) {
          out.push(tuple);
        }
      }
      if (options?.counters !== undefined) {
        options.counters.rowsVisited += out.length;
      }
      return out;
    }

    const merged = new Map<string, StoredTuple>();
    if (sharedTable !== undefined) {
      for (const [k, v] of sharedTable) {
        merged.set(k, v);
      }
    }
    for (const [k, v] of userTable) {
      merged.set(k, v);
    }
    const keys = [...merged.keys()].sort(utf8Compare);
    const start = afterKey !== undefined ? upperBoundUtf8(keys, afterKey) : 0;
    const end = limit < keys.length - start
      ? start + Math.max(0, limit)
      : keys.length;
    const out: StoredTuple[] = [];
    for (let i = start; i < end; i++) {
      out.push(merged.get(keys[i])!);
    }
    if (options?.counters !== undefined) {
      options.counters.rowsVisited += out.length;
    }
    return out;
  }

  /** @inheritDoc */
  probeByTargetCap(
    relationId: RelationId,
    targetHandleId: string,
    counters?: WorkCounters,
  ): readonly StoredTuple[] {
    this.#assertActive();
    if (counters !== undefined) {
      counters.indexSeeks += 1;
    }
    const pkSet = this.#sharedRefin.get(relationId)?.get(targetHandleId);
    if (pkSet === undefined || pkSet.size === 0) {
      return [];
    }
    const table = this.#sharedCur.get(relationId);
    if (table === undefined) {
      return [];
    }
    const out: StoredTuple[] = [];
    for (const pk of pkSet) {
      const tuple = table.get(pk);
      if (tuple !== undefined) {
        out.push(tuple);
      }
    }
    if (counters !== undefined) {
      counters.rowsVisited += out.length;
    }
    return out;
  }

  /**
   * Probes the isolated `user_cur` `refin` index for `ownerDid` without
   * exposing private entries to shared `probeByTargetCap()` callers.
   */
  probeUserPartitionByTargetCap(
    relationId: RelationId,
    targetHandleId: string,
    ownerDid: string,
    counters?: WorkCounters,
  ): readonly StoredTuple[] {
    this.#assertActive();
    if (counters !== undefined) {
      counters.indexSeeks += 1;
    }
    const pkSet = this.#userRefin
      .get(ownerDid)
      ?.get(relationId)
      ?.get(targetHandleId);
    if (pkSet === undefined || pkSet.size === 0) {
      return [];
    }
    const table = this.#userCur.get(ownerDid)?.get(relationId);
    if (table === undefined) {
      return [];
    }
    const out: StoredTuple[] = [];
    for (const pk of pkSet) {
      const tuple = table.get(pk);
      if (tuple !== undefined) {
        out.push(tuple);
      }
    }
    if (counters !== undefined) {
      counters.rowsVisited += out.length;
    }
    return out;
  }

  /** @inheritDoc */
  readAspectDeltasSince(
    relationId: RelationId,
    sinceSeq: SeqNo,
    counters?: WorkCounters,
  ): readonly ZSetDelta[] {
    this.#assertActive();
    if (counters !== undefined) {
      counters.indexSeeks += 1;
    }
    const log = this.#aspectLogByRelation.get(relationId);
    if (log === undefined || log.length === 0) {
      return [];
    }
    let lo = 0;
    let hi = log.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (log[mid].seq <= sinceSeq) {
        lo = mid + 1;
      } else {
        hi = mid;
      }
    }
    const out: ZSetDelta[] = [];
    for (let i = lo; i < log.length; i++) {
      out.push(log[i].delta);
    }
    if (counters !== undefined) {
      counters.rowsVisited += out.length;
    }
    return out;
  }

  /** @inheritDoc */
  pendingOutboxIntents(): readonly StagedOutboxIntent[] {
    this.#assertActive();
    return [...this.#pendingOutbox.values()];
  }

  /** @inheritDoc */
  egressOutcomes(): readonly EgressOutcomeRecord[] {
    this.#assertActive();
    return this.#egressOutcomes.slice();
  }

  /** @inheritDoc */
  saveMatCheckpoint(
    key: string,
    planHash: ContentDigest,
    atSeq: SeqNo,
    payload: Uint8Array,
  ): void {
    this.#assertActive();
    this.#checkpoints.set(key, {
      planHash,
      atSeq,
      payload: payload.slice(),
    });
  }

  /** @inheritDoc */
  loadMatCheckpoint(
    key: string,
    expectedPlanHash: ContentDigest,
  ): { readonly atSeq: SeqNo; readonly payload: Uint8Array } | undefined {
    this.#assertActive();
    const entry = this.#checkpoints.get(key);
    if (entry === undefined || entry.planHash !== expectedPlanHash) {
      return undefined;
    }
    return {
      atSeq: entry.atSeq,
      payload: entry.payload.slice(),
    };
  }

  /** @inheritDoc */
  parkCold(): void {
    if (this.#closed) {
      throw new Error("InMemoryTupleStore is closed");
    }
    this.#parkedCold = true;
    this.#sharedSortedKeys.clear();
    this.#sharedSortedDirty.clear();
    for (const relId of this.#sharedCur.keys()) {
      this.#sharedSortedDirty.add(relId);
    }
  }

  /** @inheritDoc */
  wakeFromCold(): void {
    if (this.#closed) {
      throw new Error("InMemoryTupleStore is closed");
    }
    this.#parkedCold = false;
  }

  /** @inheritDoc */
  isParkedCold(): boolean {
    return this.#parkedCold;
  }

  /** @inheritDoc */
  close(): void {
    this.#closed = true;
    this.#parkedCold = false;
  }

  /** Helper asserting the store is neither closed nor parked `COLD`. */
  #assertActive(): void {
    if (this.#closed) {
      throw new Error("InMemoryTupleStore is closed");
    }
    if (this.#parkedCold) {
      throw new Error(
        "InMemoryTupleStore is parked COLD; wakeFromCold() first",
      );
    }
  }

  /** Helper applying one commit wave to shared or isolated user partition. */
  #applyWave(
    wave: CommitWaveInput,
    counters: WorkCounters | undefined,
    countWalRecord: boolean,
  ): CommitWaveResult {
    let committedSeq: number;
    let walBytes = 32 + wave.eventId.length + wave.actorDid.length;

    if (wave.partition.kind === "space") {
      this.#sharedHeadSeq += 1;
      committedSeq = this.#sharedHeadSeq;
      for (const delta of wave.deltas) {
        walBytes += delta.tuple.encodedBytes.length + 16;
        this.#applySharedDelta(delta, committedSeq);
      }
    } else {
      const ownerDid = wave.partition.ownerDid;
      const nextUserSeq = (this.#userHeadSeqs.get(ownerDid) ?? 0) + 1;
      this.#userHeadSeqs.set(ownerDid, nextUserSeq);
      committedSeq = nextUserSeq;
      for (const delta of wave.deltas) {
        walBytes += delta.tuple.encodedBytes.length + 16;
        this.#applyUserDelta(ownerDid, delta);
      }
    }

    for (const intent of wave.stagedOutboxIntents) {
      walBytes += intent.payloadText.length + 32;
      this.#pendingOutbox.set(intent.outboxId, intent);
    }
    if (wave.egressOutcome !== undefined) {
      this.#pendingOutbox.delete(wave.egressOutcome.outboxId);
      this.#egressOutcomes.push(wave.egressOutcome);
      walBytes += 64;
    }

    const leafBytes = TEXT_ENCODER.encode(
      `${wave.eventId}:${committedSeq}:${wave.partition.kind}:${walBytes}`,
    );
    let nodeHash = blake3(leafBytes);
    let nodeHeight = 0;
    while (
      this.#mmrPeaks.length > 0 &&
      this.#mmrPeaks[this.#mmrPeaks.length - 1].height === nodeHeight
    ) {
      const left = this.#mmrPeaks.pop()!;
      const combined = new Uint8Array(left.hash.length + nodeHash.length);
      combined.set(left.hash, 0);
      combined.set(nodeHash, left.hash.length);
      nodeHash = blake3(combined);
      nodeHeight += 1;
    }
    this.#mmrPeaks.push({ height: nodeHeight, hash: nodeHash });
    this.#mmrDirty = true;

    if (counters !== undefined) {
      if (countWalRecord) {
        counters.walRecordsWritten += 1;
      }
      counters.walBytesWritten += walBytes;
    }

    return {
      committedSeq,
      ltHashHex: this.currentLtHashHex(),
      mmrRootHex: this.currentMmrRootHex(),
    };
  }

  /** Helper mutating shared `cur`, `refin`, LtHash, and Aspect posting log. */
  #applySharedDelta(delta: ZSetDelta, seq: SeqNo): void {
    const { relationId, tuple, weight } = delta;
    let table = this.#sharedCur.get(relationId);
    if (table === undefined) {
      table = new Map();
      this.#sharedCur.set(relationId, table);
    }
    let refin = this.#sharedRefin.get(relationId);
    if (refin === undefined) {
      refin = new Map();
      this.#sharedRefin.set(relationId, refin);
    }

    const prev = table.get(tuple.primaryKey);
    if (weight === 1) {
      if (prev !== undefined) {
        this.#unindexRefin(refin, relationId, prev);
        applyLtHashDelta(this.#ltHashAcc, tupleLtHashBytes(prev), -1);
      }
      table.set(tuple.primaryKey, tuple);
      this.#indexRefin(refin, relationId, tuple);
      applyLtHashDelta(this.#ltHashAcc, tupleLtHashBytes(tuple), 1);
    } else {
      if (prev !== undefined) {
        this.#unindexRefin(refin, relationId, prev);
        applyLtHashDelta(this.#ltHashAcc, tupleLtHashBytes(prev), -1);
        table.delete(tuple.primaryKey);
      }
    }

    this.#sharedSortedDirty.add(relationId);
    this.#sharedRelationSeq.set(relationId, seq);
    this.#ltHashDirty = true;

    let log = this.#aspectLogByRelation.get(relationId);
    if (log === undefined) {
      log = [];
      this.#aspectLogByRelation.set(relationId, log);
    }
    log.push({ seq, delta });
  }

  /** Helper mutating isolated `user_cur` and `userRefin` for `ownerDid`. */
  #applyUserDelta(ownerDid: string, delta: ZSetDelta): void {
    const { relationId, tuple, weight } = delta;
    let ownerTables = this.#userCur.get(ownerDid);
    if (ownerTables === undefined) {
      ownerTables = new Map();
      this.#userCur.set(ownerDid, ownerTables);
    }
    let table = ownerTables.get(relationId);
    if (table === undefined) {
      table = new Map();
      ownerTables.set(relationId, table);
    }

    let ownerRefins = this.#userRefin.get(ownerDid);
    if (ownerRefins === undefined) {
      ownerRefins = new Map();
      this.#userRefin.set(ownerDid, ownerRefins);
    }
    let refin = ownerRefins.get(relationId);
    if (refin === undefined) {
      refin = new Map();
      ownerRefins.set(relationId, refin);
    }

    const prev = table.get(tuple.primaryKey);
    if (weight === 1) {
      if (prev !== undefined) {
        this.#unindexRefin(refin, relationId, prev);
      }
      table.set(tuple.primaryKey, tuple);
      this.#indexRefin(refin, relationId, tuple);
    } else if (prev !== undefined) {
      this.#unindexRefin(refin, relationId, prev);
      table.delete(tuple.primaryKey);
    }
  }

  /** Helper returning the target capability handle IDs indexed for `tuple`. */
  #targetHandleIdsOf(relationId: RelationId, tuple: StoredTuple): string[] {
    const schema = this.#schemas.get(relationId);
    if (schema !== undefined) {
      const targetCol = schema.columns.find((c) =>
        c.name === "target" || c.name === "targetCap"
      );
      if (targetCol !== undefined && targetCol.slotId < tuple.values.length) {
        const val = tuple.values[targetCol.slotId];
        return isCapabilityRef(val) ? [val.handleId] : [];
      }
    }
    const handles: string[] = [];
    for (const val of tuple.values) {
      if (isCapabilityRef(val) && !handles.includes(val.handleId)) {
        handles.push(val.handleId);
      }
    }
    return handles;
  }

  /** Helper adding `tuple` to `refin`. */
  #indexRefin(
    refin: Map<string, Set<string>>,
    relationId: RelationId,
    tuple: StoredTuple,
  ): void {
    for (const handleId of this.#targetHandleIdsOf(relationId, tuple)) {
      let set = refin.get(handleId);
      if (set === undefined) {
        set = new Set();
        refin.set(handleId, set);
      }
      set.add(tuple.primaryKey);
    }
  }

  /** Helper removing `tuple` from `refin`. */
  #unindexRefin(
    refin: Map<string, Set<string>>,
    relationId: RelationId,
    tuple: StoredTuple,
  ): void {
    for (const handleId of this.#targetHandleIdsOf(relationId, tuple)) {
      const set = refin.get(handleId);
      if (set !== undefined) {
        set.delete(tuple.primaryKey);
        if (set.size === 0) {
          refin.delete(handleId);
        }
      }
    }
  }

  /** Helper returning the cached sorted primary key list for `relationId`. */
  #sortedSharedKeysOf(relationId: RelationId): readonly string[] {
    if (this.#sharedSortedDirty.has(relationId)) {
      const table = this.#sharedCur.get(relationId);
      const keys = table !== undefined
        ? [...table.keys()].sort(utf8Compare)
        : [];
      this.#sharedSortedKeys.set(relationId, keys);
      this.#sharedSortedDirty.delete(relationId);
      return keys;
    }
    return this.#sharedSortedKeys.get(relationId) ?? [];
  }
}

/**
 * CFC §8.17.6 projected member snapshot vault minting immutable, query-scoped
 * `MemberSnapshotHandle`s so retained references never leak private reselections.
 */
export class MemberSnapshotVault {
  readonly #cfcEngine: SplitCfcEngine;
  readonly #vaultSalt: string;
  readonly #entries = new Map<string, SnapshotVaultEntry>();

  /** Constructs a snapshot vault backed by `cfcEngine`. */
  constructor(
    cfcEngine: SplitCfcEngine,
    vaultSalt = "vault-default-namespace",
  ) {
    this.#cfcEngine = cfcEngine;
    this.#vaultSalt = vaultSalt;
  }

  //
  // Instance members
  //

  /** Number of frozen member snapshots stored in this vault. */
  get size(): number {
    return this.#entries.size;
  }

  /**
   * Mints an immutable, content- and namespace-addressed `MemberSnapshotHandle`
   * carrying `(selectionConfId, membershipConfId, payloadConfId)` separately.
   */
  mintSnapshot<T extends ScalarValue>(
    input: MintSnapshotInput<T>,
  ): MemberSnapshotHandle {
    const frozenVal = structuredClone(input.value);
    const canonical = JSON.stringify({
      salt: this.#vaultSalt,
      value: frozenVal,
      payloadConfId: input.payloadConfId,
      payloadIntegId: input.payloadIntegId,
    }, (_k, v) => (typeof v === "bigint" ? `${v}n` : v));
    const snapshotId = `snap:${
      bytesToHex(blake3(TEXT_ENCODER.encode(canonical)))
    }`;
    if (!this.#entries.has(snapshotId)) {
      this.#entries.set(snapshotId, {
        value: frozenVal,
        selectionConfId: input.selectionConfId,
        membershipConfId: input.membershipConfId,
        payloadConfId: input.payloadConfId,
        payloadIntegId: input.payloadIntegId,
      });
    }
    return {
      kind: "member_snapshot",
      snapshotId,
      selectionConfId: input.selectionConfId,
      membershipConfId: input.membershipConfId,
      payloadConfId: input.payloadConfId,
      payloadIntegId: input.payloadIntegId,
    };
  }

  /**
   * Resolves a retained `MemberSnapshotHandle` against its frozen content and
   * `(selectionConfId ⊔ membershipConfId ⊔ payloadConfId)` boundary check.
   */
  resolveSnapshot<T extends ScalarValue = ScalarValue>(
    handle: MemberSnapshotHandle,
    actorContext: ActorContext,
    counters?: WorkCounters,
  ): SnapshotResolveResult<T> {
    const entry = this.#entries.get(handle.snapshotId);
    if (entry === undefined) {
      return {
        status: "refused",
        reason: `unknown snapshot handle ${handle.snapshotId}`,
      };
    }
    const confInterner = this.#cfcEngine.confInterner;
    const slotConf = confInterner.joinConf(
      handle.selectionConfId,
      confInterner.joinConf(
        handle.membershipConfId,
        handle.payloadConfId,
        counters,
      ),
      counters,
    );
    const boundary = this.#cfcEngine.createDisplayBoundaryProfile(
      actorContext.viewerPrincipal,
    );
    const verdict = this.#cfcEngine.checkBoundary(
      {
        exchangedConfId: slotConf,
        derivedIntegId: entry.payloadIntegId,
        boundary,
        actorContext,
      },
      counters,
    );
    if (!verdict.permitted) {
      return {
        status: "refused",
        reason: verdict.reason ?? "snapshot clearance check refused",
      };
    }
    return {
      status: "ok",
      value: structuredClone(entry.value) as T,
      effectiveConfId: verdict.effectiveConfId,
      payloadIntegId: entry.payloadIntegId,
    };
  }

  /**
   * Resolves a live `CapabilityRef` against `store` so mutable live references
   * reflect current target state under `(cap.linkConfId ⊔ target.derivedConfId)`.
   */
  resolveLiveCapability(
    cap: CapabilityRef,
    store: TupleStore,
    relationId: RelationId,
    primaryKey: string,
    actorContext: ActorContext,
    options?: {
      readonly userPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): LiveCapabilityResolveResult {
    const tuple = store.getTuple(relationId, primaryKey, options);
    if (tuple === undefined) {
      return { status: "not_found" };
    }
    const confInterner = this.#cfcEngine.confInterner;
    const effectiveConf = confInterner.joinConf(
      cap.linkConfId,
      tuple.header.derivedConfId,
      options?.counters,
    );
    const boundary = this.#cfcEngine.createDisplayBoundaryProfile(
      actorContext.viewerPrincipal,
    );
    const verdict = this.#cfcEngine.checkBoundary(
      {
        exchangedConfId: effectiveConf,
        derivedIntegId: tuple.header.derivedIntegId,
        boundary,
        actorContext,
      },
      options?.counters,
    );
    if (!verdict.permitted) {
      return {
        status: "refused",
        reason: verdict.reason ?? "live capability clearance refused",
      };
    }
    return {
      status: "ok",
      tuple,
      effectiveConfId: verdict.effectiveConfId,
    };
  }
}

/**
 * Manages owned `Relation<T>` writes and multi-issuer stand-off `Statement<R>`
 * universes with CFC §8.2.4 reference-taint inclusion, DoS-safe confidential
 * routing, rate-bounded cross-space notices, and §8.17 viewer evaluation.
 */
export class StatementUniverseManager {
  readonly #store: TupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #universes = new Map<string, CapabilityUniverse>();
  readonly #schemas = new Map<RelationId, RelationSchema>();
  readonly #aspectDefs = new Map<RelationId, AspectDef>();
  readonly #notices: CrossSpaceNotice[] = [];
  readonly #noticeRateWindows = new Map<
    string,
    { windowStartSec: number; count: number }
  >();
  readonly #skipAuditLog: SkipAuditRecord[] = [];
  #opCounter = 0;

  /** Constructs a universe manager over `store` and `cfcEngine`. */
  constructor(store: TupleStore, cfcEngine: SplitCfcEngine) {
    this.#store = store;
    this.#cfcEngine = cfcEngine;
  }

  //
  // Instance members
  //

  /** Registers a named capability universe. */
  registerUniverse(universe: CapabilityUniverse): void {
    this.#universes.set(universe.universeId, universe);
  }

  /** Registers an owned `Relation<T>` schema inside `universeId`. */
  registerRelation(universeId: string, schema: RelationSchema): void {
    const universe = this.#requireUniverse(universeId);
    if (!universe.relationIds.includes(schema.relationId)) {
      throw new Error(
        `Relation ${schema.relationId} is not bound to universe ${universeId}`,
      );
    }
    this.#schemas.set(schema.relationId, schema);
    this.#store.registerSchema(schema);
  }

  /** Registers an `AspectDef` statement relation inside its capability universe. */
  registerAspect(aspectDef: AspectDef): void {
    const universe = this.#requireUniverse(aspectDef.universeId);
    if (!universe.relationIds.includes(aspectDef.schema.relationId)) {
      throw new Error(
        `Aspect relation ${aspectDef.schema.relationId} is not bound to universe ${aspectDef.universeId}`,
      );
    }
    if (aspectDef.schema.tableKind !== "statement") {
      throw new Error(
        `Aspect ${aspectDef.aspectName} requires tableKind === "statement"`,
      );
    }
    this.#aspectDefs.set(aspectDef.relationId, aspectDef);
    this.#schemas.set(aspectDef.relationId, aspectDef.schema);
    this.#store.registerSchema(aspectDef.schema);
  }

  /**
   * Writes a row to an owned `Relation<T>`, enforcing `writeAuthorizedPrincipals`,
   * §8.10.2.1 commit checks, and DoS-safe partition routing.
   */
  writeRelation(input: RelationWriteInput): RelationWriteResult {
    const schema = this.#requireRelationInUniverse(
      input.universeId,
      input.relationId,
    );
    if (schema.tableKind !== "relation") {
      throw new Error(
        `Relation ${input.relationId} is a statement table; use commitStatement()`,
      );
    }
    if (input.values.length !== schema.columns.length) {
      throw new Error(
        `Relation ${input.relationId} expects ${schema.columns.length} columns, got ${input.values.length}`,
      );
    }

    const pcConfId = input.pcConfId ?? PUBLIC_CONF_ID;
    const pcIntegId = input.pcIntegId ?? EMPTY_INTEG_ID;
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;

    const actorDid = input.actorContext.viewerPrincipal;
    if (
      schema.writeAuthorizedPrincipals.length === 0 ||
      (!schema.writeAuthorizedPrincipals.includes("*") &&
        (actorDid === undefined ||
          !schema.writeAuthorizedPrincipals.includes(actorDid)))
    ) {
      return {
        permitted: false,
        reason: `principal ${
          actorDid ?? "anonymous"
        } is not write-authorized on relation ${input.relationId}`,
      };
    }

    let derivedConfId = confInterner.joinConf(
      pcConfId,
      input.header?.shapeConfId ?? PUBLIC_CONF_ID,
      input.counters,
    );
    let linkCarriedConfId = input.header?.linkCarriedConfId ?? PUBLIC_CONF_ID;
    let derivedIntegId = input.header?.derivedIntegId ?? EMPTY_INTEG_ID;

    const slots: TupleSlotMeta[] = [];
    for (let i = 0; i < schema.columns.length; i++) {
      const col = schema.columns[i];
      const val = input.values[i];
      const slotConf = confInterner.joinConf(
        pcConfId,
        input.slotConfIds?.[i] ?? col.declaredConfId ?? PUBLIC_CONF_ID,
        input.counters,
      );
      const slotInteg = pcIntegId === EMPTY_INTEG_ID
        ? (input.slotIntegIds?.[i] ?? EMPTY_INTEG_ID)
        : integTable.meetBranchPc(
          input.slotIntegIds?.[i] ?? EMPTY_INTEG_ID,
          pcIntegId,
        );
      derivedConfId = confInterner.joinConf(
        derivedConfId,
        slotConf,
        input.counters,
      );
      derivedIntegId = i === 0 && input.header?.derivedIntegId === undefined
        ? slotInteg
        : integTable.meetBranchPc(derivedIntegId, slotInteg);
      if (isCapabilityRef(val)) {
        linkCarriedConfId = confInterner.joinConf(
          linkCarriedConfId,
          val.linkConfId,
          input.counters,
        );
      }
      const expiry = input.slotExpiryEpochSecs?.[i];
      slots.push({
        slotId: col.slotId,
        confId: slotConf,
        integId: slotInteg,
        lastSlotWriteSeq: this.#store.headSeq() + 1,
        ...(expiry !== undefined ? { expiryEpochSec: expiry } : {}),
      });
    }

    const shapeConfId = confInterner.joinConf(
      pcConfId,
      input.header?.shapeConfId ?? PUBLIC_CONF_ID,
      input.counters,
    );
    const header = createRowLabelHeader({
      declaredConfId: input.header?.declaredConfId ??
        schema.sharedPartitionMaxExistenceConfId,
      declaredIntegId: input.header?.declaredIntegId ?? EMPTY_INTEG_ID,
      derivedConfId: confInterner.joinConf(
        derivedConfId,
        linkCarriedConfId,
        input.counters,
      ),
      derivedIntegId,
      shapeConfId,
      linkCarriedConfId,
    });

    const flowsToShared = confInterner.canFlowStructural(
      shapeConfId,
      schema.sharedPartitionMaxExistenceConfId,
      input.actorContext.nowSec,
      input.counters,
    );
    const partition: CommitWaveInput["partition"] = flowsToShared
      ? { kind: "space" }
      : { kind: "user", ownerDid: actorDid! };

    if (flowsToShared) {
      const check = this.#cfcEngine.verifyCommitAttempt(
        {
          actorContext: input.actorContext,
          pcConfId,
          pcIntegId,
          writes: slots.map((s) => ({
            relation: schema,
            slotId: s.slotId,
            writtenConfId: s.confId,
            writtenIntegId: s.integId,
            targetMaxConfId: schema.columns[s.slotId]?.declaredConfId ??
              schema.sharedPartitionMaxExistenceConfId,
          })),
        },
        input.counters,
      );
      if (!check.permitted) {
        return {
          permitted: false,
          reason: check.refusedReasons.join("; "),
        };
      }
    }

    const nextSeq = partition.kind === "space"
      ? this.#store.headSeq() + 1
      : this.#store.userHeadSeq(partition.ownerDid) + 1;
    const opIdx = this.#opCounter++;
    const logicalTuple: Omit<StoredTuple, "encodedBytes"> = {
      relationId: input.relationId,
      descriptorId: schema.descriptorId,
      primaryKey: input.primaryKey,
      createdSeq: nextSeq,
      opIdx,
      updatedSeq: nextSeq,
      header,
      slots,
      values: input.values,
      ...(input.writerPlanHash !== undefined
        ? { writerPlanHash: input.writerPlanHash }
        : {}),
    };
    const encodedBytes = encodeBinaryTuple(logicalTuple, schema.columns);
    const storedTuple: StoredTuple = { ...logicalTuple, encodedBytes };

    const commitRes = this.#store.commitWave(
      {
        eventId: `rel-write:${input.relationId}:${input.primaryKey}:${opIdx}`,
        actorDid: actorDid ?? "anonymous",
        timeSec: input.actorContext.nowSec,
        partition,
        deltas: [{
          relationId: input.relationId,
          tuple: storedTuple,
          weight: 1,
        }],
        stagedOutboxIntents: [],
      },
      input.counters,
    );

    return {
      permitted: true,
      committedSeq: commitRes.committedSeq,
      partition,
      tuple: storedTuple,
    };
  }

  /**
   * Commits a multi-issuer stand-off `Statement<R>`, enforcing §8.2.4
   * reference-taint inclusion, DoS-safe confidential routing, and rate-bounded
   * cross-space notices.
   */
  commitStatement(input: StatementCommitInput): StatementCommitResult {
    const universe = this.#requireUniverse(input.universeId);
    const schema = this.#requireRelationInUniverse(
      input.universeId,
      input.relationId,
    );
    if (schema.tableKind !== "statement") {
      throw new Error(
        `Relation ${input.relationId} is not a statement table`,
      );
    }
    if (
      input.actorContext.viewerPrincipal === undefined ||
      input.actorContext.viewerPrincipal !== input.issuerDid
    ) {
      return {
        permitted: false,
        reason: `actor ${
          input.actorContext.viewerPrincipal ?? "anonymous"
        } cannot commit statement on behalf of ${input.issuerDid}`,
      };
    }
    if (
      universe.authorizedIssuers !== undefined &&
      !universe.authorizedIssuers.includes(input.issuerDid)
    ) {
      return {
        permitted: false,
        reason:
          `issuer ${input.issuerDid} is not authorized in universe ${input.universeId}`,
      };
    }

    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;
    const pcConfId = input.pcConfId ?? PUBLIC_CONF_ID;
    const pcIntegId = input.pcIntegId ?? EMPTY_INTEG_ID;

    // CFC §8.2.4: existence carries pc ⊔ subject.linkConf ⊔ target.linkConf.
    const linkCarriedConfId = confInterner.joinConf(
      input.subject.linkConfId,
      input.target.linkConfId,
      input.counters,
    );
    const existenceConfId = confInterner.joinConf(
      pcConfId,
      linkCarriedConfId,
      input.counters,
    );
    const payloadConfId = confInterner.joinConf(
      existenceConfId,
      input.payloadConfId ?? PUBLIC_CONF_ID,
      input.counters,
    );
    const payloadIntegId = pcIntegId === EMPTY_INTEG_ID
      ? (input.payloadIntegId ?? EMPTY_INTEG_ID)
      : integTable.meetBranchPc(
        input.payloadIntegId ?? EMPTY_INTEG_ID,
        pcIntegId,
      );

    // DoS-safe routing (§2.3 / §8.17): isolate rows whose existence exceeds
    // sharedPartitionMaxExistenceConfId onto issuerDid's user partition.
    const flowsToShared = confInterner.canFlowStructural(
      existenceConfId,
      schema.sharedPartitionMaxExistenceConfId,
      input.actorContext.nowSec,
      input.counters,
    );
    const partition: CommitWaveInput["partition"] = flowsToShared
      ? { kind: "space" }
      : { kind: "user", ownerDid: input.issuerDid };

    const primaryKey = statementPrimaryKey(
      input.subject.handleId,
      input.target.handleId,
      input.issuerDid,
      input.statementId,
    );

    const nextSeq = partition.kind === "space"
      ? this.#store.headSeq() + 1
      : this.#store.userHeadSeq(input.issuerDid) + 1;
    const opIdx = this.#opCounter++;

    const values: ScalarValue[] = [
      input.subject,
      input.target,
      input.payload,
      input.statementId,
      input.issuerDid,
    ];
    const slots: TupleSlotMeta[] = [
      {
        slotId: 0,
        confId: confInterner.joinConf(
          pcConfId,
          input.subject.linkConfId,
          input.counters,
        ),
        integId: input.subject.linkIntegId,
        lastSlotWriteSeq: nextSeq,
      },
      {
        slotId: 1,
        confId: confInterner.joinConf(
          pcConfId,
          input.target.linkConfId,
          input.counters,
        ),
        integId: input.target.linkIntegId,
        lastSlotWriteSeq: nextSeq,
      },
      {
        slotId: 2,
        confId: payloadConfId,
        integId: payloadIntegId,
        lastSlotWriteSeq: nextSeq,
        ...(input.payloadExpiryEpochSec !== undefined
          ? { expiryEpochSec: input.payloadExpiryEpochSec }
          : {}),
      },
      {
        slotId: 3,
        confId: existenceConfId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: nextSeq,
      },
      {
        slotId: 4,
        confId: existenceConfId,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: nextSeq,
      },
    ];

    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: EMPTY_INTEG_ID,
      derivedConfId: payloadConfId,
      derivedIntegId: payloadIntegId,
      shapeConfId: existenceConfId,
      linkCarriedConfId,
    });

    const logicalTuple: Omit<StoredTuple, "encodedBytes"> = {
      relationId: input.relationId,
      descriptorId: schema.descriptorId,
      primaryKey,
      createdSeq: nextSeq,
      opIdx,
      updatedSeq: nextSeq,
      header,
      slots,
      values,
      issuerDid: input.issuerDid,
      writerPlanHash: input.writerPlanHash,
    };
    const encodedBytes = encodeBinaryTuple(logicalTuple);
    const storedTuple: StoredTuple = { ...logicalTuple, encodedBytes };

    const commitRes = this.#store.commitWave(
      {
        eventId: `stmt:${input.relationId}:${primaryKey}:${opIdx}`,
        actorDid: input.issuerDid,
        timeSec: input.actorContext.nowSec,
        partition,
        deltas: [{
          relationId: input.relationId,
          tuple: storedTuple,
          weight: 1,
        }],
        stagedOutboxIntents: [],
      },
      input.counters,
    );

    let notice: CrossSpaceNotice | undefined;
    let rateLimited = false;
    if (
      schema.announcedAcrossSpaces &&
      input.target.targetSpaceDid !== this.#store.spaceDid
    ) {
      const aspectDef = this.#aspectDefs.get(input.relationId);
      const targetCeiling = aspectDef?.targetSpaceReaderCeilingConfId ??
        PUBLIC_CONF_ID;
      const canAnnounce = confInterner.canFlowStructural(
        existenceConfId,
        targetCeiling,
        input.actorContext.nowSec,
        input.counters,
      );
      if (canAnnounce) {
        const maxNotices = aspectDef?.maxNoticesPerWindow ??
          universe.maxNoticesPerWindow ??
          DEFAULT_MAX_NOTICES_PER_WINDOW;
        const windowSec = aspectDef?.noticeWindowSec ??
          universe.noticeWindowSec ??
          DEFAULT_NOTICE_WINDOW_SEC;
        const rateKey = `${input.issuerDid}\0${input.target.targetSpaceDid}`;
        const current = this.#noticeRateWindows.get(rateKey);
        if (
          current !== undefined &&
          input.actorContext.nowSec - current.windowStartSec < windowSec
        ) {
          if (current.count < maxNotices) {
            current.count += 1;
            notice = this.#recordNotice(
              input,
              existenceConfId,
              commitRes.committedSeq,
            );
          } else {
            rateLimited = true;
          }
        } else {
          this.#noticeRateWindows.set(rateKey, {
            windowStartSec: input.actorContext.nowSec,
            count: 1,
          });
          if (maxNotices > 0) {
            notice = this.#recordNotice(
              input,
              existenceConfId,
              commitRes.committedSeq,
            );
          } else {
            rateLimited = true;
          }
        }
      }
    }

    return {
      permitted: true,
      primaryKey,
      committedSeq: commitRes.committedSeq,
      existenceConfId,
      partition,
      tuple: storedTuple,
      ...(notice !== undefined ? { notice } : {}),
      rateLimited,
    };
  }

  /**
   * Commits a batch of multi-issuer stand-off `Statement<R>` claims inside one
   * atomic `commitGroup()` transaction, preserving CFC §8.2.4 existence labels
   * and DoS-safe partition routing.
   */
  commitStatementBatch(
    inputs: readonly StatementCommitInput[],
    counters?: WorkCounters,
  ): readonly StatementCommitResult[] {
    if (inputs.length === 0) {
      return [];
    }
    const confInterner = this.#cfcEngine.confInterner;
    const integTable = this.#cfcEngine.integTable;

    type PreparedEntry =
      | { readonly permitted: false; readonly reason: string }
      | {
        readonly permitted: true;
        readonly input: StatementCommitInput;
        readonly schema: RelationSchema;
        readonly universe: CapabilityUniverse;
        readonly primaryKey: string;
        readonly existenceConfId: ConfClassId;
        readonly partition:
          | { readonly kind: "space" }
          | { readonly kind: "user"; readonly ownerDid: string };
        readonly tuple: StoredTuple;
        readonly waveIndex: number;
      };

    const waves: CommitWaveInput[] = [];
    const entries: PreparedEntry[] = [];
    let currentSpaceDeltas: ZSetDelta[] = [];
    let currentSpaceWaveIdx = -1;
    let simulatedSpaceSeq = this.#store.headSeq();
    const simulatedUserSeqs = new Map<string, number>();

    const flushSpaceWave = (actorDid: string, timeSec: number): number => {
      if (currentSpaceDeltas.length === 0 || currentSpaceDeltas.length >= 512) {
        simulatedSpaceSeq += 1;
        currentSpaceDeltas = [];
        currentSpaceWaveIdx = waves.length;
        waves.push({
          eventId: `stmt-batch:${this.#opCounter++}`,
          actorDid,
          timeSec,
          partition: { kind: "space" },
          deltas: currentSpaceDeltas,
          stagedOutboxIntents: [],
        });
      }
      return simulatedSpaceSeq;
    };

    for (const input of inputs) {
      const universe = this.#requireUniverse(input.universeId);
      const schema = this.#requireRelationInUniverse(
        input.universeId,
        input.relationId,
      );
      if (schema.tableKind !== "statement") {
        throw new Error(
          `Relation ${input.relationId} is not a statement table`,
        );
      }
      if (
        input.actorContext.viewerPrincipal === undefined ||
        input.actorContext.viewerPrincipal !== input.issuerDid
      ) {
        entries.push({
          permitted: false,
          reason: `actor ${
            input.actorContext.viewerPrincipal ?? "anonymous"
          } cannot commit statement on behalf of ${input.issuerDid}`,
        });
        continue;
      }
      if (
        universe.authorizedIssuers !== undefined &&
        !universe.authorizedIssuers.includes(input.issuerDid)
      ) {
        entries.push({
          permitted: false,
          reason:
            `issuer ${input.issuerDid} is not authorized in universe ${input.universeId}`,
        });
        continue;
      }

      const pcConfId = input.pcConfId ?? PUBLIC_CONF_ID;
      const pcIntegId = input.pcIntegId ?? EMPTY_INTEG_ID;
      const linkCarriedConfId = confInterner.joinConf(
        input.subject.linkConfId,
        input.target.linkConfId,
        counters,
      );
      const existenceConfId = confInterner.joinConf(
        pcConfId,
        linkCarriedConfId,
        counters,
      );
      const payloadConfId = confInterner.joinConf(
        existenceConfId,
        input.payloadConfId ?? PUBLIC_CONF_ID,
        counters,
      );
      const payloadIntegId = pcIntegId === EMPTY_INTEG_ID
        ? (input.payloadIntegId ?? EMPTY_INTEG_ID)
        : integTable.meetBranchPc(
          input.payloadIntegId ?? EMPTY_INTEG_ID,
          pcIntegId,
        );
      const flowsToShared = confInterner.canFlowStructural(
        existenceConfId,
        schema.sharedPartitionMaxExistenceConfId,
        input.actorContext.nowSec,
        counters,
      );
      const partition:
        | { readonly kind: "space" }
        | { readonly kind: "user"; readonly ownerDid: string } = flowsToShared
          ? { kind: "space" }
          : { kind: "user", ownerDid: input.issuerDid };

      let targetSeq: number;
      let waveIndex: number;
      if (partition.kind === "space") {
        targetSeq = flushSpaceWave(input.issuerDid, input.actorContext.nowSec);
        waveIndex = currentSpaceWaveIdx;
      } else {
        const prevUserSeq = simulatedUserSeqs.get(input.issuerDid) ??
          this.#store.userHeadSeq(input.issuerDid);
        targetSeq = prevUserSeq + 1;
        simulatedUserSeqs.set(input.issuerDid, targetSeq);
        waveIndex = waves.length;
        waves.push({
          eventId: `stmt-user-batch:${this.#opCounter++}`,
          actorDid: input.issuerDid,
          timeSec: input.actorContext.nowSec,
          partition,
          deltas: [],
          stagedOutboxIntents: [],
        });
      }

      const primaryKey = statementPrimaryKey(
        input.subject.handleId,
        input.target.handleId,
        input.issuerDid,
        input.statementId,
      );
      const opIdx = this.#opCounter++;
      const values: ScalarValue[] = [
        input.subject,
        input.target,
        input.payload,
        input.statementId,
        input.issuerDid,
      ];
      const slots: TupleSlotMeta[] = [
        {
          slotId: 0,
          confId: confInterner.joinConf(
            pcConfId,
            input.subject.linkConfId,
            counters,
          ),
          integId: input.subject.linkIntegId,
          lastSlotWriteSeq: targetSeq,
        },
        {
          slotId: 1,
          confId: confInterner.joinConf(
            pcConfId,
            input.target.linkConfId,
            counters,
          ),
          integId: input.target.linkIntegId,
          lastSlotWriteSeq: targetSeq,
        },
        {
          slotId: 2,
          confId: payloadConfId,
          integId: payloadIntegId,
          lastSlotWriteSeq: targetSeq,
          ...(input.payloadExpiryEpochSec !== undefined
            ? { expiryEpochSec: input.payloadExpiryEpochSec }
            : {}),
        },
        {
          slotId: 3,
          confId: existenceConfId,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: targetSeq,
        },
        {
          slotId: 4,
          confId: existenceConfId,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: targetSeq,
        },
      ];
      const header = createRowLabelHeader({
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: EMPTY_INTEG_ID,
        derivedConfId: payloadConfId,
        derivedIntegId: payloadIntegId,
        shapeConfId: existenceConfId,
        linkCarriedConfId,
      });
      const logicalTuple: Omit<StoredTuple, "encodedBytes"> = {
        relationId: input.relationId,
        descriptorId: schema.descriptorId,
        primaryKey,
        createdSeq: targetSeq,
        opIdx,
        updatedSeq: targetSeq,
        header,
        slots,
        values,
        issuerDid: input.issuerDid,
        writerPlanHash: input.writerPlanHash,
      };
      const storedTuple: StoredTuple = {
        ...logicalTuple,
        encodedBytes: encodeBinaryTuple(logicalTuple),
      };
      const delta: ZSetDelta = {
        relationId: input.relationId,
        tuple: storedTuple,
        weight: 1,
      };
      if (partition.kind === "space") {
        currentSpaceDeltas.push(delta);
      } else {
        const userWave = waves[waveIndex];
        waves[waveIndex] = {
          ...userWave,
          deltas: [delta],
        };
      }

      entries.push({
        permitted: true,
        input,
        schema,
        universe,
        primaryKey,
        existenceConfId,
        partition,
        tuple: storedTuple,
        waveIndex,
      });
    }

    const waveResults = waves.length > 0
      ? this.#store.commitGroup(waves, counters)
      : [];

    return entries.map((entry): StatementCommitResult => {
      if (!entry.permitted) {
        return entry;
      }
      const committedSeq = waveResults[entry.waveIndex]?.committedSeq ??
        this.#store.headSeq();
      return {
        permitted: true,
        primaryKey: entry.primaryKey,
        committedSeq,
        existenceConfId: entry.existenceConfId,
        partition: entry.partition,
        tuple: entry.tuple,
        rateLimited: false,
      };
    });
  }

  /**
   * Retracts a single issuer's statement keyed by
   * `(subjectHandleId, targetHandleId, issuerDid, statementId)` without
   * affecting any other issuer's claim on the same target.
   */
  retractStatement(input: StatementRetractInput): StatementRetractResult {
    const schema = this.#requireRelationInUniverse(
      input.universeId,
      input.relationId,
    );
    if (schema.tableKind !== "statement") {
      throw new Error(
        `Relation ${input.relationId} is not a statement table`,
      );
    }
    if (
      input.actorContext.viewerPrincipal === undefined ||
      input.actorContext.viewerPrincipal !== input.issuerDid
    ) {
      return {
        permitted: false,
        reason: `actor ${
          input.actorContext.viewerPrincipal ?? "anonymous"
        } cannot retract statement owned by ${input.issuerDid}`,
      };
    }

    const pk = statementPrimaryKey(
      input.subjectHandleId,
      input.targetHandleId,
      input.issuerDid,
      input.statementId,
    );

    const sharedTuple = this.#store.getTuple(input.relationId, pk, {
      counters: input.counters,
    });
    const userTuple = sharedTuple === undefined
      ? this.#store.getTuple(input.relationId, pk, {
        userPartitionDid: input.issuerDid,
        counters: input.counters,
      })
      : undefined;
    const existing = sharedTuple ?? userTuple;
    if (existing === undefined) {
      return { permitted: true, retracted: false };
    }

    const partition: CommitWaveInput["partition"] = sharedTuple !== undefined
      ? { kind: "space" }
      : { kind: "user", ownerDid: input.issuerDid };

    const opIdx = this.#opCounter++;
    const res = this.#store.commitWave(
      {
        eventId: `stmt-retract:${input.relationId}:${pk}:${opIdx}`,
        actorDid: input.issuerDid,
        timeSec: input.actorContext.nowSec,
        partition,
        deltas: [{ relationId: input.relationId, tuple: existing, weight: -1 }],
        stagedOutboxIntents: [],
      },
      input.counters,
    );

    return {
      permitted: true,
      retracted: true,
      committedSeq: res.committedSeq,
      partition,
    };
  }

  /**
   * Evaluates stand-off statements inside `universeId` under `AcceptScope` and
   * CFC §8.17 `fail` vs. audited `cleared` mode.
   */
  queryStatements(input: StatementQueryInput): StatementQueryResult {
    const schema = this.#requireRelationInUniverse(
      input.universeId,
      input.relationId,
    );
    const rowMode = input.rowMode ?? "fail";
    if (rowMode === "cleared" && schema.skipPolicy !== "audited") {
      return {
        status: "refused",
        reason: "SKIP_POLICY_FORBIDDEN",
        items: [],
      };
    }

    const candidates = this.#loadStatementCandidates(
      input.relationId,
      input.targetHandleId,
      input.includeUserPartitionDid,
      input.counters,
    );

    const boundary = input.boundary ??
      this.#cfcEngine.createDisplayBoundaryProfile(
        input.actorContext.viewerPrincipal,
      );
    const confInterner = this.#cfcEngine.confInterner;

    const items: Provenanced<ScalarValue>[] = [];
    let skippedStrataCount = 0;
    let combinedConfId = input.leftContext?.rowConfId ?? PUBLIC_CONF_ID;
    if (input.leftContext !== undefined) {
      combinedConfId = confInterner.joinConf(
        combinedConfId,
        input.leftContext.cap.linkConfId,
        input.counters,
      );
    }

    for (const stmt of candidates) {
      if (
        input.accept !== undefined &&
        !matchesAcceptScope(stmt.issuerDid, input.accept)
      ) {
        continue;
      }

      const presenceConfId = input.leftContext !== undefined
        ? confInterner.joinConf(
          input.leftContext.rowConfId,
          confInterner.joinConf(
            input.leftContext.cap.linkConfId,
            stmt.header.shapeConfId,
            input.counters,
          ),
          input.counters,
        )
        : stmt.header.shapeConfId;

      const payloadSlot = stmt.slots[2];
      const observed = this.#cfcEngine.observeSlot(
        {
          header: stmt.header,
          slot: payloadSlot ?? {
            slotId: 2,
            confId: stmt.header.derivedConfId,
            integId: stmt.header.derivedIntegId,
            lastSlotWriteSeq: stmt.updatedSeq,
          },
          containerIterateConfId: presenceConfId,
          entityKey: stmt.primaryKey,
        },
        input.counters,
      );

      const check = this.#cfcEngine.checkBoundary(
        {
          exchangedConfId: observed.exchangedConfId,
          derivedIntegId: observed.derivedIntegId,
          boundary,
          actorContext: input.actorContext,
        },
        input.counters,
      );

      if (!check.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            reason: "UNCLEARED_CONTRIBUTING_STRATUM",
            items: [],
          };
        }
        skippedStrataCount += 1;
        continue;
      }

      combinedConfId = confInterner.joinConf(
        combinedConfId,
        check.effectiveConfId,
        input.counters,
      );

      items.push({
        value: stmt.values[2] ?? null,
        issuerDid: stmt.issuerDid ?? "",
        planHash: stmt.writerPlanHash ?? "",
        presenceConfId,
        payloadIntegId: observed.derivedIntegId,
      });
    }

    let skipAuditRecord: SkipAuditRecord | undefined;
    if (skippedStrataCount >= 1) {
      skipAuditRecord = {
        queryId: input.queryId,
        viewerPrincipal: input.actorContext.viewerPrincipal,
        skippedStrataCount,
        timestampSec: input.actorContext.nowSec,
        relationId: input.relationId,
      };
      this.#skipAuditLog.push(skipAuditRecord);
    }

    return {
      status: "ok",
      items,
      ...(input.leftContext !== undefined
        ? { baseIntegId: input.leftContext.baseIntegId }
        : {}),
      effectiveConfId: combinedConfId,
      ...(skipAuditRecord !== undefined ? { skipAuditRecord } : {}),
    };
  }

  /** Returns emitted cross-space notices targeting `targetSpaceDid`. */
  noticesForTargetSpace(targetSpaceDid: string): readonly CrossSpaceNotice[] {
    return this.#notices.filter((n) => n.targetSpaceDid === targetSpaceDid);
  }

  /** Returns all cross-space notices emitted by this manager. */
  allNotices(): readonly CrossSpaceNotice[] {
    return this.#notices.slice();
  }

  /** Returns all CFC §8.17.2 skip audit records recorded by this manager. */
  skipAuditLog(): readonly SkipAuditRecord[] {
    return this.#skipAuditLog.slice();
  }

  /** Helper validating `universeId` exists. */
  #requireUniverse(universeId: string): CapabilityUniverse {
    const universe = this.#universes.get(universeId);
    if (universe === undefined) {
      throw new Error(`Unknown capability universe ${universeId}`);
    }
    return universe;
  }

  /** Helper validating `relationId` belongs to `universeId` and is registered. */
  #requireRelationInUniverse(
    universeId: string,
    relationId: RelationId,
  ): RelationSchema {
    const universe = this.#requireUniverse(universeId);
    if (!universe.relationIds.includes(relationId)) {
      throw new Error(
        `Relation ${relationId} is outside capability universe ${universeId}`,
      );
    }
    const schema = this.#schemas.get(relationId);
    if (schema === undefined) {
      throw new Error(`Relation ${relationId} schema is not registered`);
    }
    return schema;
  }

  /** Helper loading statement candidates from shared and optional user partitions. */
  #loadStatementCandidates(
    relationId: RelationId,
    targetHandleId: string | undefined,
    includeUserPartitionDid: string | undefined,
    counters: WorkCounters | undefined,
  ): StoredTuple[] {
    if (targetHandleId !== undefined) {
      const shared = this.#store
        .probeByTargetCap(
          relationId,
          targetHandleId,
          counters,
        )
        .filter((t) =>
          isCapabilityRef(t.values[1]) &&
          t.values[1].handleId === targetHandleId
        );
      if (
        includeUserPartitionDid === undefined ||
        this.#store.userHeadSeq(includeUserPartitionDid) === 0
      ) {
        return [...shared];
      }
      const userCandidates = this.#store instanceof InMemoryTupleStore
        ? this.#store.probeUserPartitionByTargetCap(
          relationId,
          targetHandleId,
          includeUserPartitionDid,
          counters,
        )
        : this.#store.scanUserPartition !== undefined
        ? this.#store.scanUserPartition(
          relationId,
          includeUserPartitionDid,
          counters,
        )
        : this.#store.scanRelation(relationId, {
          includeUserPartitionDid,
          counters,
        });
      const userMatches = userCandidates.filter((t) =>
        isCapabilityRef(t.values[1]) &&
        t.values[1].handleId === targetHandleId
      );
      const byKey = new Map<string, StoredTuple>();
      for (const t of shared) byKey.set(t.primaryKey, t);
      for (const t of userMatches) byKey.set(t.primaryKey, t);
      return [...byKey.values()];
    }

    return [
      ...this.#store.scanRelation(relationId, {
        includeUserPartitionDid,
        counters,
      }),
    ];
  }

  /** Helper recording a `CrossSpaceNotice`. */
  #recordNotice(
    input: StatementCommitInput,
    existenceConfId: ConfClassId,
    committedSeq: number,
  ): CrossSpaceNotice {
    const notice: CrossSpaceNotice = {
      noticeId:
        `notice:${input.relationId}:${committedSeq}:${this.#notices.length}`,
      sourceSpaceDid: this.#store.spaceDid,
      targetSpaceDid: input.target.targetSpaceDid,
      relationId: input.relationId,
      subjectHandleId: input.subject.handleId,
      targetHandleId: input.target.handleId,
      issuerDid: input.issuerDid,
      statementId: input.statementId,
      existenceConfId,
      committedSeq,
      emittedAtSec: input.actorContext.nowSec,
    };
    this.#notices.push(notice);
    return notice;
  }
}
