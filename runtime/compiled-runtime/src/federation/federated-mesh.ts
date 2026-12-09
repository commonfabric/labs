/**
 * `50 ms` WAN federated cross-server execution (§4.4): lease-backed `0`-RTT
 * projection mirrors with `0.5`-RTT delta push & instant push revocation,
 * `1.0`-RTT parallel `SubPlanProjection` multi-hop query shipping with
 * `< 100 B` `frontierCursor` hits and §2.2 demand-leak confinement, and
 * `1.0`-RTT parallel `VerifyReceiptFresh` fenced commits (§8.2.5).
 */

import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";

import {
  type ActorContext,
  type BoundaryProfile,
  ConfClassInterner,
  createRowLabelHeader,
  type CrossSpaceRedactionMode,
  EMPTY_INTEG_ID,
  type InternedConfClause,
  PUBLIC_CONF_ID,
} from "../cfc/mod.ts";
import type { RuleFireResult, RuleTriggerDelta } from "../ivm/mod.ts";
import type {
  CapabilityRef,
  CommitWaveInput,
  CommitWaveResult,
  ConfClassId,
  RelationId,
  ScalarValue,
  SeqNo,
  SlotId,
  StoredTuple,
  TupleSlotMeta,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import {
  ByteReader,
  ByteWriter,
  decodeBinaryTuple,
  encodeBinaryTuple,
  isCapabilityRef,
} from "../vm/mod.ts";

import {
  CoHostedActorPool,
  type ReceiptFreshGuard,
  SimulatedRttTransport,
  type SpaceActor,
} from "./actor-pool.ts";

const TEXT_ENCODER = new TextEncoder();

/** Error thrown when outbound demand predicates violate §2.2/§4.4 confinement. */
export class DemandConfidentialityLeakError extends Error {
  /** Constructs an error describing the refused outbound demand leak. */
  constructor(message: string) {
    super(message);
    this.name = "DemandConfidentialityLeakError";
  }
}

/** Error thrown when a `1.0`-RTT federated receipt fence fails before commit. */
export class StaleRemoteReceiptError extends Error {
  /** Constructs an error naming the stale or revoked remote receipt. */
  constructor(message: string) {
    super(message);
    this.name = "StaleRemoteReceiptError";
  }
}

/** Configuration options for constructing a {@link FederatedServerNode}. */
export interface FederatedServerNodeOptions {
  /** Unique server authority identifier (e.g. `"server-1"`). */
  readonly serverId: string;

  /** Confidentiality ceiling clauses this server authority may observe. */
  readonly authorityCeilingClauses?: readonly InternedConfClause[];

  /** Optional pre-existing co-hosted actor pool for this server. */
  readonly actorPool?: CoHostedActorPool;

  /** Optional secret salt used to sign issued `ProjectionLease` MAC tags. */
  readonly leaseSigningKey?: string;
}

/** Authenticated standing mirror lease issued by a provider server. */
export interface ProjectionLease {
  /** Unique lease identifier. */
  readonly leaseId: string;

  /** Provider server authority hosting `sourceSpaceDid`. */
  readonly providerServerId: string;

  /** Consumer server authority holding the local mirror. */
  readonly consumerServerId: string;

  /** Source space DID whose relation is mirrored. */
  readonly sourceSpaceDid: string;

  /** Source relation ID mirrored under this lease. */
  readonly relationId: RelationId;

  /** Grantee principal DID authorized by the cross-space grant. */
  readonly granteePrincipal: string;

  /** Cross-space grant identifier in `SpaceSecurityPlane`. */
  readonly grantId: string;

  /** Applied CFC §4.6.4.1 cross-space label redaction mode. */
  readonly redactionMode: CrossSpaceRedactionMode;

  /** Grant confidentiality ceiling enforced on pushed deltas. */
  readonly grantCeilingClauses: readonly InternedConfClause[];

  /** Epoch second when the lease was issued. */
  readonly issuedAtSec: number;

  /** Exclusive expiry deadline in epoch seconds (`nowSec < validUntilSec`). */
  readonly validUntilSec: number;

  /** Pinned provider commit sequence at snapshot or last delta push. */
  pinnedSeq: SeqNo;

  /** Pinned provider BLAKE3 MMR root at snapshot or last delta push. */
  pinnedMmrRootHex: string;

  /** Whether this lease was explicitly revoked mid-TTL. */
  revoked: boolean;

  /** Authenticated BLAKE3 MAC tag over canonical lease identity fields. */
  readonly macHex: string;
}

/** Subscription linking a mirrored remote relation to a local `Rule`. */
export interface MirrorRuleSubscription {
  /** Mirrored remote source space DID. */
  readonly remoteSpaceDid: string;

  /** Mirrored remote relation ID. */
  readonly remoteRelationId: RelationId;

  /** Local consumer space DID hosting the autonomous rule. */
  readonly localSpaceDid: string;

  /** Local `AutonomousRuleEngine` rule ID fired on pushed deltas. */
  readonly localRuleId: string;
}

interface LocalProjectionMirror {
  readonly lease: ProjectionLease;
  readonly rowsByPk: Map<string, StoredTuple>;
  readonly confInterner: ConfClassInterner;
}

/**
 * Distinct federated server authority hosting a {@link CoHostedActorPool},
 * server-issued `ProjectionLease`s, and consumer-side local projection mirrors.
 */
export class FederatedServerNode {
  readonly #serverId: string;
  readonly #authorityCeilingClauses: readonly InternedConfClause[];
  readonly #ceilingCheckInterner = new ConfClassInterner();
  readonly #authorityCeilingConfId: ConfClassId;
  readonly #actorPool: CoHostedActorPool;
  readonly #leaseSigningKey: string;
  readonly #issuedLeases = new Map<string, ProjectionLease>();
  readonly #localMirrors = new Map<string, LocalProjectionMirror>();
  readonly #ruleSubscriptions: MirrorRuleSubscription[] = [];
  #nextLeaseCounter = 1;

  /** Constructs a federated server authority node. */
  constructor(options: FederatedServerNodeOptions) {
    this.#serverId = options.serverId;
    this.#authorityCeilingClauses = options.authorityCeilingClauses ?? [];
    this.#authorityCeilingConfId = this.#ceilingCheckInterner.intern(
      this.#authorityCeilingClauses,
    );
    this.#actorPool = options.actorPool ?? new CoHostedActorPool();
    this.#leaseSigningKey = options.leaseSigningKey ??
      `cf-lease-key:${options.serverId}`;
  }

  //
  // Instance members
  //

  /** Server authority identifier. */
  get serverId(): string {
    return this.#serverId;
  }

  /** Maximum confidentiality clauses cleared for this server authority. */
  get authorityCeilingClauses(): readonly InternedConfClause[] {
    return this.#authorityCeilingClauses;
  }

  /** Co-hosted space actor pool managed by this server. */
  get actorPool(): CoHostedActorPool {
    return this.#actorPool;
  }

  /** Registers a `SpaceActor` on this server. */
  registerSpace(actor: SpaceActor): void {
    this.#actorPool.registerActor(actor);
  }

  /** Returns the `SpaceActor` hosted on this server, or `undefined`. */
  getSpace(spaceDid: string): SpaceActor | undefined {
    return this.#actorPool.getActor(spaceDid);
  }

  /**
   * Registers an autonomous local `Rule` on `localSpaceDid` to fire when
   * `0.5`-RTT delta pushes update the mirror of `(remoteSpaceDid, remoteRelationId)`.
   */
  subscribeMirrorRule(subscription: MirrorRuleSubscription): void {
    this.#ruleSubscriptions.push(subscription);
  }

  /**
   * Verifies whether `predicateClauses` flow within this server's
   * `authorityCeilingClauses` (§2.2 / §4.4 demand-leak confinement).
   */
  allowsDemandConfidentiality(
    predicateClauses: readonly InternedConfClause[],
    nowSec?: number,
    counters?: WorkCounters,
  ): boolean {
    if (predicateClauses.length === 0) {
      return true;
    }
    const predConfId = this.#ceilingCheckInterner.intern(
      predicateClauses,
      counters,
    );
    return this.#ceilingCheckInterner.canFlowStructural(
      predConfId,
      this.#authorityCeilingConfId,
      nowSec,
      counters,
    );
  }

  /**
   * Internal lease issuance, mirror installation, delta push application, and
   * test inspection hooks used by {@link FederatedMesh} and unit tests.
   */
  get accessForTestingOnly(): {
    readonly issuedLeaseCount: number;
    readonly localMirrorCount: number;
    mirrorRowCount(spaceDid: string, relationId: RelationId): number;
    getMirrorLease(
      spaceDid: string,
      relationId: RelationId,
    ): ProjectionLease | undefined;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      get issuedLeaseCount() {
        return outerThis.#issuedLeases.size;
      },
      get localMirrorCount() {
        return outerThis.#localMirrors.size;
      },
      mirrorRowCount(spaceDid: string, relationId: RelationId): number {
        return outerThis.#localMirrors.get(`${spaceDid}\0${relationId}`)
          ?.rowsByPk.size ?? 0;
      },
      getMirrorLease(
        spaceDid: string,
        relationId: RelationId,
      ): ProjectionLease | undefined {
        return outerThis.#localMirrors.get(`${spaceDid}\0${relationId}`)?.lease;
      },
    };
  }

  /** Mints and records a standing provider-side `ProjectionLease`. */
  mintProviderLease(input: {
    readonly consumerServerId: string;
    readonly sourceSpaceDid: string;
    readonly relationId: RelationId;
    readonly granteePrincipal: string;
    readonly grantId: string;
    readonly redactionMode: CrossSpaceRedactionMode;
    readonly grantCeilingClauses: readonly InternedConfClause[];
    readonly issuedAtSec: number;
    readonly validUntilSec: number;
    readonly pinnedSeq: SeqNo;
    readonly pinnedMmrRootHex: string;
  }): ProjectionLease {
    const leaseId = `lease:${this.#serverId}:${this.#nextLeaseCounter++}`;
    const macInput =
      `${leaseId}|${this.#leaseSigningKey}|${input.sourceSpaceDid}|` +
      `${input.relationId}|${input.granteePrincipal}|${input.grantId}|${input.validUntilSec}`;
    const macHex = bytesToHex(blake3(TEXT_ENCODER.encode(macInput)));
    const lease: ProjectionLease = {
      leaseId,
      providerServerId: this.#serverId,
      consumerServerId: input.consumerServerId,
      sourceSpaceDid: input.sourceSpaceDid,
      relationId: input.relationId,
      granteePrincipal: input.granteePrincipal,
      grantId: input.grantId,
      redactionMode: input.redactionMode,
      grantCeilingClauses: input.grantCeilingClauses,
      issuedAtSec: input.issuedAtSec,
      validUntilSec: input.validUntilSec,
      pinnedSeq: input.pinnedSeq,
      pinnedMmrRootHex: input.pinnedMmrRootHex,
      revoked: false,
      macHex,
    };
    this.#issuedLeases.set(leaseId, lease);
    return lease;
  }

  /** Lists active issued leases matching `(sourceSpaceDid, relationId)`. */
  activeLeasesFor(
    sourceSpaceDid: string,
    relationId: RelationId,
    nowSec: number,
  ): readonly ProjectionLease[] {
    const out: ProjectionLease[] = [];
    for (const lease of this.#issuedLeases.values()) {
      if (
        !lease.revoked &&
        nowSec < lease.validUntilSec &&
        lease.sourceSpaceDid === sourceSpaceDid &&
        lease.relationId === relationId
      ) {
        out.push(lease);
      }
    }
    return out;
  }

  /** Marks all provider leases bound to `(sourceSpaceDid, grantId)` revoked. */
  revokeLeasesForGrant(
    sourceSpaceDid: string,
    grantId: string,
  ): readonly ProjectionLease[] {
    const affected: ProjectionLease[] = [];
    for (const lease of this.#issuedLeases.values()) {
      if (
        !lease.revoked &&
        lease.sourceSpaceDid === sourceSpaceDid &&
        lease.grantId === grantId
      ) {
        lease.revoked = true;
        affected.push(lease);
      }
    }
    return affected;
  }

  /** Installs an initial consumer-side mirror snapshot for `lease`. */
  installLocalMirror(
    lease: ProjectionLease,
    snapshotTuples: readonly StoredTuple[],
    sourceInterner: ConfClassInterner,
  ): void {
    const mirrorInterner = new ConfClassInterner();
    const rowsByPk = new Map<string, StoredTuple>();
    for (const srcTuple of snapshotTuples) {
      const translated = translateRedactedTuple(
        srcTuple,
        sourceInterner,
        mirrorInterner,
        lease.redactionMode,
      );
      rowsByPk.set(translated.primaryKey, translated);
    }
    this.#localMirrors.set(
      `${lease.sourceSpaceDid}\0${lease.relationId}`,
      {
        lease: { ...lease },
        rowsByPk,
        confInterner: mirrorInterner,
      },
    );
  }

  /** Returns the consumer-side mirror entry for `(spaceDid, relationId)`. */
  getLocalMirror(
    spaceDid: string,
    relationId: RelationId,
  ): LocalProjectionMirror | undefined {
    return this.#localMirrors.get(`${spaceDid}\0${relationId}`);
  }

  /**
   * Applies decoded `ZSetDelta`s from a `0.5`-RTT push onto the local mirror
   * and triggers any subscribed local `AutonomousRuleEngine` rules.
   */
  applyPushedMirrorDeltas(input: {
    readonly leaseId: string;
    readonly sourceSpaceDid: string;
    readonly relationId: RelationId;
    readonly newPinnedSeq: SeqNo;
    readonly newMmrRootHex: string;
    readonly deltas: readonly {
      readonly weight: 1 | -1;
      readonly tuple: StoredTuple;
      readonly redactedClauses: readonly InternedConfClause[];
    }[];
    readonly nowSec: number;
    readonly triggerLocalRules: boolean;
    readonly counters?: WorkCounters;
  }): readonly RuleFireResult[] {
    const mirror = this.#localMirrors.get(
      `${input.sourceSpaceDid}\0${input.relationId}`,
    );
    if (
      mirror === undefined ||
      mirror.lease.leaseId !== input.leaseId ||
      mirror.lease.revoked
    ) {
      return [];
    }

    mirror.lease.pinnedSeq = input.newPinnedSeq;
    mirror.lease.pinnedMmrRootHex = input.newMmrRootHex;

    const prevByPk = new Map<string, StoredTuple | undefined>();
    for (const entry of input.deltas) {
      prevByPk.set(
        entry.tuple.primaryKey,
        mirror.rowsByPk.get(entry.tuple.primaryKey),
      );
      const mirrorConfId = mirror.confInterner.intern(
        entry.redactedClauses,
        input.counters,
      );
      const mirrorTuple = restampTupleConf(entry.tuple, mirrorConfId);
      if (entry.weight === 1) {
        mirror.rowsByPk.set(mirrorTuple.primaryKey, mirrorTuple);
      } else {
        mirror.rowsByPk.delete(mirrorTuple.primaryKey);
      }
    }

    if (!input.triggerLocalRules || input.deltas.length === 0) {
      return [];
    }

    const fireResults: RuleFireResult[] = [];
    for (const sub of this.#ruleSubscriptions) {
      if (
        sub.remoteSpaceDid !== input.sourceSpaceDid ||
        sub.remoteRelationId !== input.relationId
      ) {
        continue;
      }
      const localActor = this.#actorPool.getActor(sub.localSpaceDid);
      if (localActor === undefined) continue;
      localActor.wakeIfCold();

      const triggerDeltas: RuleTriggerDelta[] = [];
      for (const entry of input.deltas) {
        const localConfId = localActor.confInterner.intern(
          entry.redactedClauses,
          input.counters,
        );
        const localTuple = restampTupleConf(entry.tuple, localConfId);
        const prev = prevByPk.get(localTuple.primaryKey);
        triggerDeltas.push({
          relationId: input.relationId,
          primaryKey: localTuple.primaryKey,
          weight: entry.weight,
          ...(prev !== undefined
            ? { preImage: restampTupleConf(prev, localConfId) }
            : {}),
          ...(entry.weight === 1 ? { postImage: localTuple } : {}),
          seq: input.newPinnedSeq,
        });
      }

      localActor.ruleEngine.enqueueTriggerDeltas(
        sub.localRuleId,
        triggerDeltas,
      );
      const fired = localActor.ruleEngine.firePending({
        ruleId: sub.localRuleId,
        nowSec: input.nowSec,
        counters: input.counters,
      });
      for (const res of fired) {
        fireResults.push(res);
      }
    }
    return fireResults;
  }

  /** Purges local mirror rows and marks the lease revoked on push revocation. */
  applyPushedLeaseRevocation(
    leaseId: string,
    sourceSpaceDid: string,
    relationId: RelationId,
  ): boolean {
    const mirror = this.#localMirrors.get(`${sourceSpaceDid}\0${relationId}`);
    if (mirror === undefined || mirror.lease.leaseId !== leaseId) {
      return false;
    }
    mirror.lease.revoked = true;
    mirror.rowsByPk.clear();
    return true;
  }
}

/** Input to {@link FederatedMesh.establishProjectionLease}. */
export interface EstablishProjectionLeaseInput {
  /** Consumer server ID receiving the local mirror. */
  readonly consumerServerId: string;

  /** Provider server ID hosting `sourceSpaceDid`. */
  readonly providerServerId: string;

  /** Remote source space DID to mirror. */
  readonly sourceSpaceDid: string;

  /** Relation ID on `sourceSpaceDid` to mirror. */
  readonly relationId: RelationId;

  /** Grantee principal DID checked on `sourceSpaceDid`. */
  readonly granteePrincipal: string;

  /** Cross-space grant ID in `sourceSpaceDid`'s `SpaceSecurityPlane`. */
  readonly grantId: string;

  /** Lease validity duration in seconds. */
  readonly ttlSec: number;

  /** Current coarse epoch timestamp in seconds. */
  readonly nowSec: number;

  /** CFC §4.6.4.1 label redaction mode (`"reference"` default). */
  readonly redactionMode?: CrossSpaceRedactionMode;

  /** Optional grant ceiling clauses filtering admitted rows & deltas. */
  readonly grantCeilingClauses?: readonly InternedConfClause[];

  /** Optional local lookup predicate confidentiality clauses (§2.2/§4.4). */
  readonly predicateConfClauses?: readonly InternedConfClause[];

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result returned by {@link FederatedMesh.establishProjectionLease}. */
export interface EstablishProjectionLeaseResult {
  /** Issued authenticated lease installed on the consumer server. */
  readonly lease: ProjectionLease;

  /** Number of snapshot tuples mirrored initially. */
  readonly snapshotRowCount: number;

  /** Measured compute + storage time in milliseconds. */
  readonly computeMs: number;

  /** Simulated WAN propagation time (`50 ms`) in milliseconds. */
  readonly simulatedNetworkMs: number;

  /** Total end-to-end latency in milliseconds. */
  readonly totalEndToEndMs: number;
}

/** Input to {@link FederatedMesh.readLeasedMirrorJoin}. */
export interface ReadLeasedMirrorJoinInput {
  /** Consumer server ID hosting `localSpaceDid` and the local mirror. */
  readonly consumerServerId: string;

  /** Local space DID initiating the join. */
  readonly localSpaceDid: string;

  /** Local relation ID scanned on `localSpaceDid`. */
  readonly localRelationId: RelationId;

  /** Remote space DID mirrored locally on `consumerServerId`. */
  readonly remoteSpaceDid: string;

  /** Remote relation ID mirrored locally on `consumerServerId`. */
  readonly remoteRelationId: RelationId;

  /** Slot index on local tuples holding the foreign key or `CapabilityRef`. */
  readonly localJoinSlotId: SlotId;

  /** Optional slot index on mirrored tuples; omits for primary-key match. */
  readonly remoteJoinSlotId?: SlotId;

  /** Current coarse epoch timestamp in seconds (`nowSec < validUntilSec`). */
  readonly nowSec: number;

  /** Viewer context checked against joined confidentiality & integrity. */
  readonly viewerContext: ActorContext;

  /** Optional display boundary profile override. */
  readonly boundary?: BoundaryProfile;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Match produced by {@link FederatedMesh.readLeasedMirrorJoin}. */
export interface LeasedMirrorJoinMatch {
  /** Local tuple from `localSpaceDid`. */
  readonly localTuple: StoredTuple;

  /** Mirrored remote tuple read from local mirror (`0` WAN RTTs). */
  readonly mirroredTuple: StoredTuple;

  /** Effective joined confidentiality class in `localActor.confInterner`. */
  readonly effectiveConfId: ConfClassId;
}

/** Result returned by {@link FederatedMesh.readLeasedMirrorJoin}. */
export type ReadLeasedMirrorJoinResult =
  | {
    readonly remoteState: "available";
    readonly matches: readonly LeasedMirrorJoinMatch[];
    readonly witness: {
      readonly spaceDid: string;
      readonly seq: SeqNo;
      readonly mmrRootHex: string;
    };
    readonly computeMs: number;
    readonly simulatedNetworkMs: 0;
    readonly totalEndToEndMs: number;
  }
  | {
    readonly remoteState: "unavailable";
    readonly reason: string;
    readonly matches: readonly [];
    readonly computeMs: number;
    readonly simulatedNetworkMs: 0;
    readonly totalEndToEndMs: number;
  };

/** Input to {@link FederatedMesh.commitAndPushFederatedDeltas}. */
export interface CommitAndPushDeltasInput {
  /** Provider server ID committing `wave`. */
  readonly providerServerId: string;

  /** Space DID on `providerServerId` receiving the commit. */
  readonly sourceSpaceDid: string;

  /** Atomic input wave to commit on `sourceSpaceDid`. */
  readonly wave: CommitWaveInput;

  /** Coarse epoch timestamp in seconds. */
  readonly nowSec: number;

  /** Whether consumer servers should fire subscribed autonomous rules (`true` default). */
  readonly triggerLocalRules?: boolean;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result returned by {@link FederatedMesh.commitAndPushFederatedDeltas}. */
export interface CommitAndPushDeltasResult {
  /** Durable commit result on the provider server. */
  readonly commitResult: CommitWaveResult;

  /** Number of active mirror leases pushed over the `0.5`-RTT WAN link. */
  readonly pushedLeasesCount: number;

  /** Total binary `ZSetDelta` frame bytes transmitted. */
  readonly pushedFrameBytes: number;

  /** Rule firing results committed on consumer servers. */
  readonly ruleFireResults: readonly RuleFireResult[];

  /** Real measured compute + WAL latency across provider and consumer. */
  readonly computeMs: number;

  /** Simulated one-way WAN delay (`25 ms` when pushed, `0` if no active leases). */
  readonly simulatedNetworkMs: number;

  /** Combined end-to-end latency in milliseconds. */
  readonly totalEndToEndMs: number;
}

/** Input to {@link FederatedMesh.revokeGrantAndPushInvalidation}. */
export interface RevokeGrantPushInput {
  /** Provider server ID revoking the grant. */
  readonly providerServerId: string;

  /** Source space DID owning the grant. */
  readonly sourceSpaceDid: string;

  /** Grant ID to revoke immediately. */
  readonly grantId: string;

  /** Coarse epoch timestamp in seconds. */
  readonly nowSec: number;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result returned by {@link FederatedMesh.revokeGrantAndPushInvalidation}. */
export interface RevokeGrantPushResult {
  /** Lease IDs revoked and purged on consumer mirrors. */
  readonly revokedLeaseIds: readonly string[];

  /** Measured compute latency in milliseconds. */
  readonly computeMs: number;

  /** Simulated one-way WAN propagation time (`25 ms`). */
  readonly simulatedNetworkMs: number;

  /** Combined end-to-end latency in milliseconds. */
  readonly totalEndToEndMs: number;
}

/** Single intra-server join hop inside a shipped {@link SubPlanTargetRequest}. */
export interface RemoteSubPlanJoinStep {
  /** Colocated target space DID on the same remote server (`S_i`). */
  readonly targetSpaceDid: string;

  /** Target relation ID inside `targetSpaceDid`. */
  readonly targetRelationId: RelationId;

  /** Slot index on the current working row holding the join key or `CapabilityRef`. */
  readonly leftJoinSlotId: SlotId;

  /** Optional slot index on `targetRelationId`; omits for primary-key match. */
  readonly targetJoinSlotId?: SlotId;

  /** Optional slot index from `targetRelationId` appended to working row values. */
  readonly appendSlotIds?: readonly SlotId[];
}

/** Optional `Parked` frontier cursor sent in a {@link SubPlanTargetRequest}. */
export interface SubPlanFrontierCursor {
  /** Space DID whose frontier is cached. */
  readonly spaceDid: string;

  /** Relation ID whose frontier is cached. */
  readonly relationId: RelationId;

  /** Last observed committed `headSeq`. */
  readonly headSeq: SeqNo;

  /** Last observed `policyEpoch`. */
  readonly policyEpoch: number;
}

/** Compiled sub-plan shipped to one remote space on a federated server. */
export interface SubPlanTargetRequest {
  /** Caller-assigned sub-plan identifier. */
  readonly subPlanId: string;

  /** Target remote server authority hosting `rootSpaceDid` and all `joins`. */
  readonly remoteServerId: string;

  /** Root space DID on `remoteServerId`. */
  readonly rootSpaceDid: string;

  /** Root relation ID scanned on `rootSpaceDid`. */
  readonly rootRelationId: RelationId;

  /** Optional multi-hop intra-server joins evaluated locally on `remoteServerId`. */
  readonly joins?: readonly RemoteSubPlanJoinStep[];

  /** Optional scalar filter predicate compiled into this sub-plan. */
  readonly predicateFn?: (tuple: StoredTuple) => boolean;

  /** Optional slot indices projected from the final joined row. */
  readonly projectedSlots?: readonly SlotId[];

  /** Optional confidentiality clauses of the local lookup predicate (§2.2/§4.4). */
  readonly predicateConfClauses?: readonly InternedConfClause[];

  /** Optional `Parked` frontier cursor for `< 100 B` unchanged/delta replies. */
  readonly frontierCursor?: SubPlanFrontierCursor;

  /** CFC §4.6.4.1 cross-space label redaction mode (`"reference"` default). */
  readonly redactionMode?: CrossSpaceRedactionMode;
}

/** Input to {@link FederatedMesh.shipSubPlanPull}. */
export interface ShipSubPlanPullInput {
  /** Consumer server initiating the parallel sub-plan pull. */
  readonly consumerServerId: string;

  /** Coarse epoch timestamp in seconds. */
  readonly nowSec: number;

  /** Acting viewer context. */
  readonly viewerContext: ActorContext;

  /** Sub-plan requests across `1 .. K` remote servers. */
  readonly targets: readonly SubPlanTargetRequest[];

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Projected row returned inside a {@link SubPlanTargetResponse}. */
export interface SubPlanProjectedRow {
  /** Primary key of the root tuple. */
  readonly primaryKey: string;

  /** Projected scalar values (with intra-server join columns if joined). */
  readonly values: readonly ScalarValue[];

  /** CFC §4.6.4.1 redacted canonical clauses for this row. */
  readonly redactedClauses: readonly InternedConfClause[];
}

/** Single sub-plan reply returned from remote server `S_i`. */
export type SubPlanTargetResponse =
  | {
    readonly subPlanId: string;
    readonly remoteServerId: string;
    readonly status: "frontier-unchanged";
    readonly wireBytes: number;
    readonly frontierSeq: SeqNo;
    readonly policyEpoch: number;
    readonly wokenColdSpaces: number;
  }
  | {
    readonly subPlanId: string;
    readonly remoteServerId: string;
    readonly status: "aspect-deltas";
    readonly deltas: readonly ZSetDelta[];
    readonly frontierSeq: SeqNo;
    readonly policyEpoch: number;
    readonly wireBytes: number;
    readonly wokenColdSpaces: number;
  }
  | {
    readonly subPlanId: string;
    readonly remoteServerId: string;
    readonly status: "full-projection";
    readonly rows: readonly SubPlanProjectedRow[];
    readonly frontierSeq: SeqNo;
    readonly policyEpoch: number;
    readonly wireBytes: number;
    readonly wokenColdSpaces: number;
  };

/** Aggregate result returned by {@link FederatedMesh.shipSubPlanPull}. */
export interface ShipSubPlanPullResult {
  /** Per-sub-plan responses in request order. */
  readonly responses: readonly SubPlanTargetResponse[];

  /** Distinct remote servers contacted concurrently in `1.0` parallel RTT. */
  readonly remoteServerCount: number;

  /** Total `COLD` spaces woken remotely across all servers. */
  readonly wokenColdSpaces: number;

  /** Max server compute latency in milliseconds. */
  readonly computeMs: number;

  /** Simulated parallel WAN propagation time (`50 ms` when `K > 0`). */
  readonly simulatedNetworkMs: number;

  /** Combined end-to-end latency in milliseconds. */
  readonly totalEndToEndMs: number;
}

/** Remote receipt freshness guard verified in `1.0` parallel RTT before commit. */
export interface FederatedReceiptGuard extends ReceiptFreshGuard {
  /** Remote server authority hosting `spaceDid`. */
  readonly remoteServerId: string;

  /** Space DID hosting the guarded row and grant. */
  readonly spaceDid: string;

  /** Optional principal DID whose grant audience or ACL role is verified. */
  readonly principalDid?: string;

  /** Optional ACL role verified on `securityPlane` when `principalDid` is set. */
  readonly requiredRole?: string;
}

/** Input to {@link FederatedMesh.commitWithFederatedReceiptFence}. */
export interface FederatedReceiptFenceCommitInput {
  /** Local server committing `wave` after all remote guards pass. */
  readonly localServerId: string;

  /** Local space DID committing `wave`. */
  readonly localSpaceDid: string;

  /** Atomic input wave committed locally only if every remote guard is fresh. */
  readonly wave: CommitWaveInput;

  /** Remote receipt guards pipelined across `S_1 .. S_K` in `1.0` parallel RTT. */
  readonly remoteGuards: readonly FederatedReceiptGuard[];

  /** Coarse epoch timestamp in seconds. */
  readonly nowSec: number;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Result returned by {@link FederatedMesh.commitWithFederatedReceiptFence}. */
export interface FederatedReceiptFenceCommitResult {
  /** Local WAL commit result executed after the fence succeeded. */
  readonly commitResult: CommitWaveResult;

  /** Number of remote guards verified in `1.0` parallel RTT. */
  readonly verifiedGuardCount: number;

  /** Real measured compute + WAL latency in milliseconds. */
  readonly computeMs: number;

  /** Simulated parallel WAN propagation time (`50 ms` when guarded). */
  readonly simulatedNetworkMs: number;

  /** Combined end-to-end latency in milliseconds. */
  readonly totalEndToEndMs: number;
}

/** Extracts a join key string from a slot holding a scalar or `CapabilityRef`. */
function extractJoinKey(value: ScalarValue | undefined): string | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value === "string") return value;
  if (isCapabilityRef(value)) return (value as CapabilityRef).handleId;
  if (typeof value === "number" || typeof value === "bigint") {
    return String(value);
  }
  return undefined;
}

/**
 * Redacts a `StoredTuple`'s CFC labels via §4.6.4.1 `redactForCrossSpace()`
 * and translates them into `targetInterner`.
 */
function translateRedactedTuple(
  srcTuple: StoredTuple,
  sourceInterner: ConfClassInterner,
  targetInterner: ConfClassInterner,
  mode: CrossSpaceRedactionMode,
  counters?: WorkCounters,
): StoredTuple {
  const srcRedactedId = sourceInterner.redactForCrossSpace(
    srcTuple.header.derivedConfId,
    mode,
    counters,
  );
  const redactedClauses = sourceInterner.clausesOf(srcRedactedId);
  const dstConfId = targetInterner.intern(redactedClauses, counters);

  const redactedSlots: TupleSlotMeta[] = srcTuple.slots.map((s) => {
    const sRedacted = sourceInterner.redactForCrossSpace(
      s.confId,
      mode,
      counters,
    );
    const dstSlotConf = targetInterner.intern(
      sourceInterner.clausesOf(sRedacted),
      counters,
    );
    return {
      slotId: s.slotId,
      confId: dstSlotConf,
      integId: EMPTY_INTEG_ID,
      lastSlotWriteSeq: s.lastSlotWriteSeq,
      ...(s.expiryEpochSec !== undefined
        ? { expiryEpochSec: s.expiryEpochSec }
        : {}),
    };
  });

  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId: srcTuple.relationId,
    descriptorId: srcTuple.descriptorId,
    primaryKey: srcTuple.primaryKey,
    createdSeq: srcTuple.createdSeq,
    opIdx: srcTuple.opIdx,
    updatedSeq: srcTuple.updatedSeq,
    header: createRowLabelHeader({
      declaredConfId: dstConfId,
      declaredIntegId: EMPTY_INTEG_ID,
      derivedConfId: dstConfId,
      derivedIntegId: EMPTY_INTEG_ID,
      shapeConfId: dstConfId,
      linkCarriedConfId: PUBLIC_CONF_ID,
    }),
    slots: redactedSlots,
    values: srcTuple.values,
    ...(srcTuple.issuerDid !== undefined
      ? { issuerDid: srcTuple.issuerDid }
      : {}),
    ...(srcTuple.writerPlanHash !== undefined
      ? { writerPlanHash: srcTuple.writerPlanHash }
      : {}),
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical),
  };
}

/** Encodes a compact `< 100 B` binary `FrontierUnchanged` wire frame. */
function encodeFrontierUnchangedFrame(
  relationId: RelationId,
  headSeq: SeqNo,
  policyEpoch: number,
): Uint8Array {
  const w = new ByteWriter(20);
  w.writeU8(0x46); // 'F'
  w.writeU8(0x55); // 'U'
  w.writeU8(0x30); // '0'
  w.writeU8(0x31); // '1'
  w.writeU32(relationId);
  w.writeU32(headSeq);
  w.writeU32(policyEpoch);
  return w.toUint8Array();
}

/** Re-stamps a decoded `StoredTuple` with a locally interned `ConfClassId`. */
function restampTupleConf(
  tuple: StoredTuple,
  confId: ConfClassId,
): StoredTuple {
  const slots: TupleSlotMeta[] = tuple.slots.map((s) => ({
    ...s,
    confId,
  }));
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId: tuple.relationId,
    descriptorId: tuple.descriptorId,
    primaryKey: tuple.primaryKey,
    createdSeq: tuple.createdSeq,
    opIdx: tuple.opIdx,
    updatedSeq: tuple.updatedSeq,
    header: createRowLabelHeader({
      declaredConfId: confId,
      declaredIntegId: tuple.header.declaredIntegId,
      derivedConfId: confId,
      derivedIntegId: tuple.header.derivedIntegId,
      shapeConfId: confId,
      linkCarriedConfId: PUBLIC_CONF_ID,
    }),
    slots,
    values: tuple.values,
    ...(tuple.issuerDid !== undefined ? { issuerDid: tuple.issuerDid } : {}),
    ...(tuple.writerPlanHash !== undefined
      ? { writerPlanHash: tuple.writerPlanHash }
      : {}),
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical),
  };
}

/** Encodes a binary `ZSetDelta` wire frame for `0.5`-RTT WAN delta pushes. */
function encodeFederatedDeltaFrame(
  leaseId: string,
  sourceSpaceDid: string,
  relationId: RelationId,
  newPinnedSeq: SeqNo,
  newMmrRootHex: string,
  deltas: readonly {
    readonly weight: 1 | -1;
    readonly tuple: StoredTuple;
    readonly redactedClauses: readonly InternedConfClause[];
  }[],
): Uint8Array {
  const w = new ByteWriter(256);
  w.writeStr(leaseId);
  w.writeStr(sourceSpaceDid);
  w.writeU32(relationId);
  w.writeU32(newPinnedSeq);
  w.writeStr(newMmrRootHex);
  w.writeU32(deltas.length);
  for (const d of deltas) {
    w.writeU8(d.weight === 1 ? 1 : 0);
    w.writeStr(JSON.stringify(d.redactedClauses));
    w.writeBytes(d.tuple.encodedBytes);
  }
  return w.toUint8Array();
}

/** Decodes a binary `ZSetDelta` wire frame received on a consumer server. */
function decodeFederatedDeltaFrame(frame: Uint8Array): {
  readonly leaseId: string;
  readonly sourceSpaceDid: string;
  readonly relationId: RelationId;
  readonly newPinnedSeq: SeqNo;
  readonly newMmrRootHex: string;
  readonly deltas: readonly {
    readonly weight: 1 | -1;
    readonly tuple: StoredTuple;
    readonly redactedClauses: readonly InternedConfClause[];
  }[];
} {
  const r = new ByteReader(frame);
  const leaseId = r.readStr();
  const sourceSpaceDid = r.readStr();
  const relationId = r.readU32();
  const newPinnedSeq = r.readU32();
  const newMmrRootHex = r.readStr();
  const count = r.readU32();
  const deltas: {
    readonly weight: 1 | -1;
    readonly tuple: StoredTuple;
    readonly redactedClauses: readonly InternedConfClause[];
  }[] = [];
  for (let i = 0; i < count; i++) {
    const weight = r.readU8() === 1 ? 1 : -1;
    const redactedClauses = JSON.parse(
      r.readStr(),
    ) as readonly InternedConfClause[];
    const tupleBytes = r.readBytes();
    deltas.push({
      weight,
      tuple: decodeBinaryTuple(tupleBytes),
      redactedClauses,
    });
  }
  return {
    leaseId,
    sourceSpaceDid,
    relationId,
    newPinnedSeq,
    newMmrRootHex,
    deltas,
  };
}

/**
 * Federated cross-server mesh connecting distinct {@link FederatedServerNode}
 * authorities over a deterministic `50 ms` WAN {@link SimulatedRttTransport}.
 */
export class FederatedMesh {
  readonly #nodes = new Map<string, FederatedServerNode>();
  readonly #transport: SimulatedRttTransport;

  /** Constructs a federated mesh over `transport` (`50 ms` WAN default). */
  constructor(transport?: SimulatedRttTransport) {
    this.#transport = transport ??
      new SimulatedRttTransport({ oneWayLatencyMs: 25, target: "wan" });
  }

  //
  // Instance members
  //

  /** Underlying WAN `SimulatedRttTransport`. */
  get transport(): SimulatedRttTransport {
    return this.#transport;
  }

  /** Registers a server authority node in this mesh. */
  registerServer(node: FederatedServerNode): void {
    this.#nodes.set(node.serverId, node);
  }

  /** Returns the registered `FederatedServerNode` for `serverId`. */
  requireServer(serverId: string): FederatedServerNode {
    const node = this.#nodes.get(serverId);
    if (node === undefined) {
      throw new Error(`Unknown FederatedServerNode ${serverId}`);
    }
    return node;
  }

  /**
   * Establishes a lease-backed federated projection mirror from
   * `providerServerId` onto `consumerServerId` (`1.0` WAN RTT setup),
   * rejecting outbound predicate leaks via §2.2/§4.4 before any network hop.
   */
  async establishProjectionLease(
    input: EstablishProjectionLeaseInput,
  ): Promise<EstablishProjectionLeaseResult> {
    const consumer = this.requireServer(input.consumerServerId);
    const provider = this.requireServer(input.providerServerId);

    if (
      input.predicateConfClauses !== undefined &&
      !provider.allowsDemandConfidentiality(
        input.predicateConfClauses,
        input.nowSec,
        input.counters,
      )
    ) {
      throw new DemandConfidentialityLeakError(
        `Outbound subscription predicate does not flow to server ${provider.serverId} authority ceiling`,
      );
    }

    const redactionMode = input.redactionMode ?? "reference";
    const rpcResult = await this.#transport.callRpc(() => {
      const sourceActor = provider.actorPool.requireActor(input.sourceSpaceDid);
      sourceActor.wakeIfCold();

      if (
        !sourceActor.securityPlane.isGrantAuthorizedNow(
          input.grantId,
          input.nowSec,
        )
      ) {
        throw new Error(
          `Grant ${input.grantId} is not authorized on ${input.sourceSpaceDid}`,
        );
      }

      const grantCeilingClauses = input.grantCeilingClauses ?? [];
      const ceilingConfId = sourceActor.confInterner.intern(
        grantCeilingClauses,
        input.counters,
      );

      const allRows = sourceActor.store.scanRelation(input.relationId, {
        counters: input.counters,
      });
      const admittedRows: StoredTuple[] = [];
      for (const row of allRows) {
        if (
          sourceActor.confInterner.canFlowStructural(
            row.header.derivedConfId,
            ceilingConfId,
            input.nowSec,
            input.counters,
          )
        ) {
          admittedRows.push(row);
        }
      }

      const lease = provider.mintProviderLease({
        consumerServerId: consumer.serverId,
        sourceSpaceDid: input.sourceSpaceDid,
        relationId: input.relationId,
        granteePrincipal: input.granteePrincipal,
        grantId: input.grantId,
        redactionMode,
        grantCeilingClauses,
        issuedAtSec: input.nowSec,
        validUntilSec: input.nowSec + input.ttlSec,
        pinnedSeq: sourceActor.store.headSeq(),
        pinnedMmrRootHex: sourceActor.store.currentMmrRootHex(),
      });

      consumer.installLocalMirror(
        lease,
        admittedRows,
        sourceActor.confInterner,
      );
      return {
        lease,
        snapshotRowCount: admittedRows.length,
      };
    }, input.counters);

    return {
      lease: rpcResult.value.lease,
      snapshotRowCount: rpcResult.value.snapshotRowCount,
      computeMs: rpcResult.computeMs,
      simulatedNetworkMs: rpcResult.simulatedNetworkMs,
      totalEndToEndMs: rpcResult.totalEndToEndMs,
    };
  }

  /**
   * Evaluates a federated join directly against the consumer server's local
   * leased projection mirror with `0` WAN RTTs, failing closed as
   * `"unavailable"` if the lease expired or was revoked.
   */
  readLeasedMirrorJoin(
    input: ReadLeasedMirrorJoinInput,
  ): ReadLeasedMirrorJoinResult {
    const startMs = performance.now();
    const consumer = this.requireServer(input.consumerServerId);
    const localActor = consumer.actorPool.requireActor(input.localSpaceDid);
    localActor.wakeIfCold();

    const mirror = consumer.getLocalMirror(
      input.remoteSpaceDid,
      input.remoteRelationId,
    );
    if (mirror === undefined) {
      return {
        remoteState: "unavailable",
        reason:
          `no projection lease mirror for (${input.remoteSpaceDid}, ${input.remoteRelationId})`,
        matches: [],
        computeMs: performance.now() - startMs,
        simulatedNetworkMs: 0,
        totalEndToEndMs: performance.now() - startMs,
      };
    }

    if (mirror.lease.revoked) {
      return {
        remoteState: "unavailable",
        reason: `lease ${mirror.lease.leaseId} was revoked`,
        matches: [],
        computeMs: performance.now() - startMs,
        simulatedNetworkMs: 0,
        totalEndToEndMs: performance.now() - startMs,
      };
    }

    if (input.nowSec >= mirror.lease.validUntilSec) {
      return {
        remoteState: "unavailable",
        reason:
          `lease ${mirror.lease.leaseId} expired at ${mirror.lease.validUntilSec}`,
        matches: [],
        computeMs: performance.now() - startMs,
        simulatedNetworkMs: 0,
        totalEndToEndMs: performance.now() - startMs,
      };
    }

    let remoteBySlot: Map<string, StoredTuple[]> | undefined;
    if (input.remoteJoinSlotId !== undefined) {
      remoteBySlot = new Map();
      for (const mRow of mirror.rowsByPk.values()) {
        const key = extractJoinKey(mRow.values[input.remoteJoinSlotId]);
        if (key === undefined) continue;
        let bucket = remoteBySlot.get(key);
        if (bucket === undefined) {
          bucket = [];
          remoteBySlot.set(key, bucket);
        }
        bucket.push(mRow);
      }
    }

    const boundary = input.boundary ??
      localActor.cfcEngine.createDisplayBoundaryProfile(
        input.viewerContext.viewerPrincipal,
      );
    const localRows = localActor.store.scanRelation(input.localRelationId, {
      counters: input.counters,
    });
    const matches: LeasedMirrorJoinMatch[] = [];

    for (const localTuple of localRows) {
      const joinKey = extractJoinKey(localTuple.values[input.localJoinSlotId]);
      if (joinKey === undefined) continue;

      const candidates: readonly StoredTuple[] = remoteBySlot !== undefined
        ? (remoteBySlot.get(joinKey) ?? [])
        : (() => {
          const hit = mirror.rowsByPk.get(joinKey);
          return hit !== undefined ? [hit] : [];
        })();

      for (const mirroredTuple of candidates) {
        const mirroredConfInLocal = mirroredTuple.header.derivedConfId ===
            PUBLIC_CONF_ID
          ? PUBLIC_CONF_ID
          : localActor.confInterner.intern(
            mirror.confInterner.clausesOf(mirroredTuple.header.derivedConfId),
            input.counters,
          );
        const joinedConf = localActor.confInterner.joinConf(
          localTuple.header.derivedConfId,
          mirroredConfInLocal,
          input.counters,
        );
        if (joinedConf !== PUBLIC_CONF_ID) {
          const check = localActor.cfcEngine.checkBoundary(
            {
              exchangedConfId: joinedConf,
              derivedIntegId: mirroredTuple.header.derivedIntegId,
              boundary,
              actorContext: input.viewerContext,
            },
            input.counters,
          );
          if (!check.permitted) {
            continue;
          }
        }
        matches.push({
          localTuple,
          mirroredTuple,
          effectiveConfId: joinedConf,
        });
      }
    }

    const elapsedMs = performance.now() - startMs;
    return {
      remoteState: "available",
      matches,
      witness: {
        spaceDid: mirror.lease.sourceSpaceDid,
        seq: mirror.lease.pinnedSeq,
        mmrRootHex: mirror.lease.pinnedMmrRootHex,
      },
      computeMs: elapsedMs,
      simulatedNetworkMs: 0,
      totalEndToEndMs: elapsedMs,
    };
  }

  /**
   * Commits `wave` on `providerServerId` and pushes §4.6.4.1-redacted binary
   * `ZSetDelta` frames over the `0.5`-RTT (`25 ms`) one-way WAN stream to
   * update consumer mirrors and trigger subscribed local `Rule` commits.
   */
  async commitAndPushFederatedDeltas(
    input: CommitAndPushDeltasInput,
  ): Promise<CommitAndPushDeltasResult> {
    const providerStartMs = performance.now();
    const provider = this.requireServer(input.providerServerId);
    const sourceActor = provider.actorPool.requireActor(input.sourceSpaceDid);
    sourceActor.wakeIfCold();

    const commitResult = sourceActor.store.commitWave(
      input.wave,
      input.counters,
    );
    const providerComputeMs = Math.max(0, performance.now() - providerStartMs);

    const deltasByRelation = new Map<RelationId, ZSetDelta[]>();
    for (const delta of input.wave.deltas) {
      let list = deltasByRelation.get(delta.relationId);
      if (list === undefined) {
        list = [];
        deltasByRelation.set(delta.relationId, list);
      }
      list.push(delta);
    }

    const pushTasks: {
      readonly consumer: FederatedServerNode;
      readonly frameBytes: Uint8Array;
    }[] = [];

    for (const [relationId, relDeltas] of deltasByRelation) {
      const activeLeases = provider.activeLeasesFor(
        input.sourceSpaceDid,
        relationId,
        input.nowSec,
      );
      for (const lease of activeLeases) {
        if (
          !sourceActor.securityPlane.isGrantAuthorizedNow(
            lease.grantId,
            input.nowSec,
          )
        ) {
          continue;
        }
        const ceilingConfId = sourceActor.confInterner.intern(
          lease.grantCeilingClauses,
          input.counters,
        );
        const filteredRedacted: {
          readonly weight: 1 | -1;
          readonly tuple: StoredTuple;
          readonly redactedClauses: readonly InternedConfClause[];
        }[] = [];

        for (const d of relDeltas) {
          if (
            !sourceActor.confInterner.canFlowStructural(
              d.tuple.header.derivedConfId,
              ceilingConfId,
              input.nowSec,
              input.counters,
            )
          ) {
            continue;
          }
          const redactedTuple = translateRedactedTuple(
            d.tuple,
            sourceActor.confInterner,
            sourceActor.confInterner,
            lease.redactionMode,
            input.counters,
          );
          const redactedClauses = sourceActor.confInterner.clausesOf(
            redactedTuple.header.derivedConfId,
          );
          filteredRedacted.push({
            weight: d.weight,
            tuple: redactedTuple,
            redactedClauses,
          });
        }

        if (filteredRedacted.length === 0) {
          continue;
        }
        lease.pinnedSeq = commitResult.committedSeq;
        lease.pinnedMmrRootHex = commitResult.mmrRootHex;
        const frameBytes = encodeFederatedDeltaFrame(
          lease.leaseId,
          input.sourceSpaceDid,
          relationId,
          commitResult.committedSeq,
          commitResult.mmrRootHex,
          filteredRedacted,
        );
        const consumer = this.requireServer(lease.consumerServerId);
        pushTasks.push({ consumer, frameBytes });
      }
    }

    if (pushTasks.length === 0) {
      return {
        commitResult,
        pushedLeasesCount: 0,
        pushedFrameBytes: 0,
        ruleFireResults: [],
        computeMs: providerComputeMs,
        simulatedNetworkMs: 0,
        totalEndToEndMs: providerComputeMs,
      };
    }

    const triggerLocalRules = input.triggerLocalRules ?? true;
    let totalBytes = 0;
    for (const task of pushTasks) {
      totalBytes += task.frameBytes.length;
    }

    const oneWayRes = await this.#transport.sendOneWay(() => {
      const allRules: RuleFireResult[] = [];
      for (const task of pushTasks) {
        const decoded = decodeFederatedDeltaFrame(task.frameBytes);
        const fired = task.consumer.applyPushedMirrorDeltas({
          leaseId: decoded.leaseId,
          sourceSpaceDid: decoded.sourceSpaceDid,
          relationId: decoded.relationId,
          newPinnedSeq: decoded.newPinnedSeq,
          newMmrRootHex: decoded.newMmrRootHex,
          deltas: decoded.deltas,
          nowSec: input.nowSec,
          triggerLocalRules,
          counters: input.counters,
        });
        for (const f of fired) {
          allRules.push(f);
        }
      }
      return allRules;
    }, input.counters);

    const totalComputeMs = providerComputeMs + oneWayRes.computeMs;
    return {
      commitResult,
      pushedLeasesCount: pushTasks.length,
      pushedFrameBytes: totalBytes,
      ruleFireResults: oneWayRes.value,
      computeMs: totalComputeMs,
      simulatedNetworkMs: oneWayRes.simulatedNetworkMs,
      totalEndToEndMs: oneWayRes.simulatedNetworkMs + totalComputeMs,
    };
  }

  /**
   * Immediately revokes `grantId` on `providerServerId` and pushes a `0.5`-RTT
   * `LeaseRevokedFrame` to purge consumer mirrors before TTL expiry.
   */
  async revokeGrantAndPushInvalidation(
    input: RevokeGrantPushInput,
  ): Promise<RevokeGrantPushResult> {
    const providerStartMs = performance.now();
    const provider = this.requireServer(input.providerServerId);
    const sourceActor = provider.actorPool.requireActor(input.sourceSpaceDid);
    sourceActor.securityPlane.revokeGrant(input.grantId);
    const affectedLeases = provider.revokeLeasesForGrant(
      input.sourceSpaceDid,
      input.grantId,
    );
    const providerComputeMs = Math.max(0, performance.now() - providerStartMs);

    if (affectedLeases.length === 0) {
      return {
        revokedLeaseIds: [],
        computeMs: providerComputeMs,
        simulatedNetworkMs: 0,
        totalEndToEndMs: providerComputeMs,
      };
    }

    const oneWayRes = await this.#transport.sendOneWay(() => {
      const revokedIds: string[] = [];
      for (const lease of affectedLeases) {
        const consumer = this.requireServer(lease.consumerServerId);
        consumer.applyPushedLeaseRevocation(
          lease.leaseId,
          lease.sourceSpaceDid,
          lease.relationId,
        );
        revokedIds.push(lease.leaseId);
      }
      return revokedIds;
    }, input.counters);

    const totalComputeMs = providerComputeMs + oneWayRes.computeMs;
    return {
      revokedLeaseIds: oneWayRes.value,
      computeMs: totalComputeMs,
      simulatedNetworkMs: oneWayRes.simulatedNetworkMs,
      totalEndToEndMs: oneWayRes.simulatedNetworkMs + totalComputeMs,
    };
  }

  /**
   * Groups `SubPlanProjection`s by remote server (`S_1 .. S_K`) and executes
   * multi-hop intra-server joins, `COLD` auto-wakes, and `< 100 B`
   * `frontierCursor` renewals in a single `1.0` parallel WAN RTT (`50 ms`).
   */
  async shipSubPlanPull(
    input: ShipSubPlanPullInput,
  ): Promise<ShipSubPlanPullResult> {
    this.requireServer(input.consumerServerId);

    // Enforce §2.2 / §4.4 demand-leak confinement before any WAN hop.
    for (const target of input.targets) {
      const remoteNode = this.requireServer(target.remoteServerId);
      if (
        target.predicateConfClauses !== undefined &&
        !remoteNode.allowsDemandConfidentiality(
          target.predicateConfClauses,
          input.nowSec,
          input.counters,
        )
      ) {
        throw new DemandConfidentialityLeakError(
          `Demand predicate in sub-plan ${target.subPlanId} leaks confidentiality above ${target.remoteServerId} authority ceiling`,
        );
      }
    }

    const byServer = new Map<string, SubPlanTargetRequest[]>();
    for (const target of input.targets) {
      let group = byServer.get(target.remoteServerId);
      if (group === undefined) {
        group = [];
        byServer.set(target.remoteServerId, group);
      }
      group.push(target);
    }

    const serverCalls = [...byServer.entries()].map((
      [serverId, serverTargets],
    ) => {
      return () =>
        this.#executeServerSubPlanBatch(
          serverId,
          serverTargets,
          input.viewerContext,
          input.counters,
        );
    });

    const parallelRes = await this.#transport.callParallelRpcs(
      serverCalls,
      input.counters,
    );

    const byId = new Map<string, SubPlanTargetResponse>();
    let totalWokenCold = 0;
    for (const batch of parallelRes.value) {
      for (const resp of batch) {
        byId.set(resp.subPlanId, resp);
        totalWokenCold += resp.wokenColdSpaces;
      }
    }

    const orderedResponses: SubPlanTargetResponse[] = [];
    for (const target of input.targets) {
      orderedResponses.push(byId.get(target.subPlanId)!);
    }

    return {
      responses: orderedResponses,
      remoteServerCount: byServer.size,
      wokenColdSpaces: totalWokenCold,
      computeMs: parallelRes.computeMs,
      simulatedNetworkMs: parallelRes.simulatedNetworkMs,
      totalEndToEndMs: parallelRes.totalEndToEndMs,
    };
  }

  /**
   * Pipelines lock-free `VerifyReceiptFresh` guard checks across all
   * referenced remote servers in `1.0` parallel WAN RTT (`50 ms`) before
   * committing locally, throwing {@link StaleRemoteReceiptError} on mismatch.
   */
  async commitWithFederatedReceiptFence(
    input: FederatedReceiptFenceCommitInput,
  ): Promise<FederatedReceiptFenceCommitResult> {
    const localNode = this.requireServer(input.localServerId);
    const localActor = localNode.actorPool.requireActor(input.localSpaceDid);

    const guardsByServer = new Map<string, FederatedReceiptGuard[]>();
    for (const guard of input.remoteGuards) {
      this.requireServer(guard.remoteServerId);
      let list = guardsByServer.get(guard.remoteServerId);
      if (list === undefined) {
        list = [];
        guardsByServer.set(guard.remoteServerId, list);
      }
      list.push(guard);
    }

    const fenceCalls = [...guardsByServer.entries()].map((
      [serverId, serverGuards],
    ) => {
      return () => {
        const remote = this.requireServer(serverId);
        for (const guard of serverGuards) {
          const actor = remote.actorPool.requireActor(guard.spaceDid);
          const verdict = actor.verifyReceiptFresh(
            guard,
            input.nowSec,
            input.counters,
          );
          if (!verdict.fresh) {
            return {
              ok: false as const,
              reason: `${serverId}/${guard.spaceDid}: ${
                verdict.reason ?? "stale receipt"
              }`,
            };
          }
          if (
            guard.principalDid !== undefined &&
            (guard.requiredRole !== undefined || guard.grantId === undefined) &&
            !actor.securityPlane.isAuthorizedNow(
              guard.principalDid,
              guard.requiredRole ?? "reader",
            )
          ) {
            return {
              ok: false as const,
              reason:
                `${serverId}/${guard.spaceDid}: principal ${guard.principalDid} lacks role ${
                  guard.requiredRole ?? "reader"
                }`,
            };
          }
        }
        return { ok: true as const };
      };
    });

    const parallelRes = await this.#transport.callParallelRpcs(
      fenceCalls,
      input.counters,
    );

    for (const check of parallelRes.value) {
      if (!check.ok) {
        throw new StaleRemoteReceiptError(
          `Federated VerifyReceiptFresh fence aborted commit: ${check.reason}`,
        );
      }
    }

    const commitStartMs = performance.now();
    localActor.wakeIfCold();
    const commitResult = localActor.store.commitWave(
      input.wave,
      input.counters,
    );
    const localCommitMs = Math.max(0, performance.now() - commitStartMs);
    const totalComputeMs = parallelRes.computeMs + localCommitMs;

    return {
      commitResult,
      verifiedGuardCount: input.remoteGuards.length,
      computeMs: totalComputeMs,
      simulatedNetworkMs: parallelRes.simulatedNetworkMs,
      totalEndToEndMs: parallelRes.simulatedNetworkMs + totalComputeMs,
    };
  }

  /** Helper executing a server's batched `SubPlanProjection` requests locally. */
  #executeServerSubPlanBatch(
    serverId: string,
    requests: readonly SubPlanTargetRequest[],
    viewerContext: ActorContext,
    counters?: WorkCounters,
  ): readonly SubPlanTargetResponse[] {
    const node = this.requireServer(serverId);
    const responses: SubPlanTargetResponse[] = [];

    for (const req of requests) {
      let wokenColdSpaces = 0;
      const rootActor = node.actorPool.requireActor(req.rootSpaceDid);
      if (rootActor.wakeIfCold()) {
        wokenColdSpaces += 1;
      }

      const mode = req.redactionMode ?? rootActor.defaultRedactionMode;
      const hasMultiHopJoins = (req.joins?.length ?? 0) > 0;
      const liveHeadSeq = rootActor.store.headSeq();
      const livePolicyEpoch = rootActor.policyEpoch;

      if (!hasMultiHopJoins && req.frontierCursor !== undefined) {
        const cursor = req.frontierCursor;
        if (
          cursor.headSeq === liveHeadSeq &&
          cursor.policyEpoch === livePolicyEpoch
        ) {
          const frame = encodeFrontierUnchangedFrame(
            req.rootRelationId,
            liveHeadSeq,
            livePolicyEpoch,
          );
          responses.push({
            subPlanId: req.subPlanId,
            remoteServerId: serverId,
            status: "frontier-unchanged",
            wireBytes: frame.length,
            frontierSeq: liveHeadSeq,
            policyEpoch: livePolicyEpoch,
            wokenColdSpaces,
          });
          continue;
        }

        if (
          cursor.headSeq < liveHeadSeq &&
          cursor.policyEpoch === livePolicyEpoch
        ) {
          const rawDeltas = rootActor.store.readAspectDeltasSince(
            req.rootRelationId,
            cursor.headSeq,
            counters,
          );
          const filteredDeltas: ZSetDelta[] = [];
          let wireBytes = 16;
          for (const d of rawDeltas) {
            if (req.predicateFn !== undefined && !req.predicateFn(d.tuple)) {
              continue;
            }
            const redacted = translateRedactedTuple(
              d.tuple,
              rootActor.confInterner,
              rootActor.confInterner,
              mode,
              counters,
            );
            wireBytes += redacted.encodedBytes.length + 8;
            filteredDeltas.push({
              relationId: d.relationId,
              tuple: redacted,
              weight: d.weight,
            });
          }
          responses.push({
            subPlanId: req.subPlanId,
            remoteServerId: serverId,
            status: "aspect-deltas",
            deltas: filteredDeltas,
            frontierSeq: liveHeadSeq,
            policyEpoch: livePolicyEpoch,
            wireBytes,
            wokenColdSpaces,
          });
          continue;
        }
      }

      const rootRows = rootActor.store.scanRelation(req.rootRelationId, {
        counters,
      });

      interface WorkingRow {
        readonly primaryKey: string;
        readonly values: ScalarValue[];
        readonly confClauses: InternedConfClause[];
      }

      let working: WorkingRow[] = [];
      const boundary = rootActor.cfcEngine.createDisplayBoundaryProfile(
        viewerContext.viewerPrincipal,
      );

      for (const row of rootRows) {
        if (req.predicateFn !== undefined && !req.predicateFn(row)) {
          continue;
        }
        if (row.header.derivedConfId !== PUBLIC_CONF_ID) {
          const check = rootActor.cfcEngine.checkBoundary(
            {
              exchangedConfId: row.header.derivedConfId,
              derivedIntegId: row.header.derivedIntegId,
              boundary,
              actorContext: viewerContext,
            },
            counters,
          );
          if (!check.permitted) {
            continue;
          }
        }
        const redactedId = rootActor.confInterner.redactForCrossSpace(
          row.header.derivedConfId,
          mode,
          counters,
        );
        working.push({
          primaryKey: row.primaryKey,
          values: [...row.values],
          confClauses: [...rootActor.confInterner.clausesOf(redactedId)],
        });
      }

      for (const joinStep of req.joins ?? []) {
        const targetActor = node.actorPool.requireActor(
          joinStep.targetSpaceDid,
        );
        if (targetActor.wakeIfCold()) {
          wokenColdSpaces += 1;
        }
        let targetIndex: Map<string, StoredTuple[]> | undefined;
        if (joinStep.targetJoinSlotId !== undefined) {
          targetIndex = new Map();
          const tRows = targetActor.store.scanRelation(
            joinStep.targetRelationId,
            { counters },
          );
          for (const tRow of tRows) {
            const k = extractJoinKey(tRow.values[joinStep.targetJoinSlotId]);
            if (k === undefined) continue;
            let list = targetIndex.get(k);
            if (list === undefined) {
              list = [];
              targetIndex.set(k, list);
            }
            list.push(tRow);
          }
        }

        const nextWorking: WorkingRow[] = [];
        for (const leftRow of working) {
          const joinKey = extractJoinKey(
            leftRow.values[joinStep.leftJoinSlotId],
          );
          if (joinKey === undefined) continue;

          const targets: readonly StoredTuple[] = targetIndex !== undefined
            ? (targetIndex.get(joinKey) ?? [])
            : (() => {
              const hit = targetActor.store.getTuple(
                joinStep.targetRelationId,
                joinKey,
                { counters },
              );
              return hit !== undefined ? [hit] : [];
            })();

          for (const targetTuple of targets) {
            const targetRedactedId = targetActor.confInterner
              .redactForCrossSpace(
                targetTuple.header.derivedConfId,
                mode,
                counters,
              );
            const targetClauses = targetActor.confInterner.clausesOf(
              targetRedactedId,
            );
            const appended = joinStep.appendSlotIds !== undefined
              ? joinStep.appendSlotIds.map((s) => targetTuple.values[s] ?? null)
              : [...targetTuple.values];
            nextWorking.push({
              primaryKey: leftRow.primaryKey,
              values: [...leftRow.values, ...appended],
              confClauses: [...leftRow.confClauses, ...targetClauses],
            });
          }
        }
        working = nextWorking;
      }

      const projectedRows: SubPlanProjectedRow[] = [];
      let wireBytes = 16;
      for (const wRow of working) {
        const values = req.projectedSlots !== undefined
          ? req.projectedSlots.map((slotId) => wRow.values[slotId] ?? null)
          : wRow.values;
        wireBytes += wRow.primaryKey.length + values.length * 16 + 8;
        projectedRows.push({
          primaryKey: wRow.primaryKey,
          values,
          redactedClauses: wRow.confClauses,
        });
      }

      responses.push({
        subPlanId: req.subPlanId,
        remoteServerId: serverId,
        status: "full-projection",
        rows: projectedRows,
        frontierSeq: liveHeadSeq,
        policyEpoch: livePolicyEpoch,
        wireBytes,
        wokenColdSpaces,
      });
    }

    return responses;
  }
}
