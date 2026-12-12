import type {
  FabricPlainObject,
  FabricValue,
  SchemaPathSelector,
} from "@commonfabric/api";
import {
  cloneIfNecessary,
  debugStr,
  hashStringOf,
  isDeepFrozen,
  isKeyableObjectOrArray,
  taggedHashStringOf,
  valueEqualByWalk,
} from "@commonfabric/data-model";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { internSchema } from "@commonfabric/data-model-schema";
import {
  verifySchemaDocument,
  walkSchemaDocumentClosure,
} from "@commonfabric/data-model-schema/schema-closure";
import { isSubschema } from "@commonfabric/data-model-schema/schema-walk";
import {
  decodeDelegation,
  Identity,
  issueDelegation,
} from "@commonfabric/identity";
import type { DIDKey } from "@commonfabric/identity/did";
import { aclDocId } from "@commonfabric/memory/acl";
import type {
  ACL,
  AuthorizationError as IAuthorizationError,
  ConflictError as IConflictError,
  ConnectionError as IConnectionError,
  Entity,
  MemorySpace,
  MIME,
  Revision,
  Signer,
  TransactionError,
  URI,
} from "@commonfabric/memory/interface";
import type { RedeemReceipt } from "@commonfabric/memory/space-invites";
import {
  type ApplyOpOperation,
  type ApplyOpResolution,
  type BranchInfo,
  type BranchName,
  canResolveScopeKey,
  type CellScope,
  type ClientCommit,
  type CommitClass,
  type CommitPrecondition,
  commitPreconditionValueHash,
  type CommitSummary,
  DEFAULT_BRANCH,
  type DocumentPath,
  type EntityDocument,
  type EntityIdListOptions,
  type EntityIdListResult,
  type EventAttentionResolveResult,
  type GenesisRoot,
  getCommitPreconditionsConfig,
  getServerExecutionConfig,
  identityOfScopeKey,
  isScopeKey,
  isSpaceKeyStanding,
  type MemoryProtocolFlags,
  type OperationFieldQuery,
  type OperationFieldSnapshot,
  type PatchOp,
  type PatternLifecycleVerb,
  type PresencePublication,
  type ReleaseOpFieldOperation,
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
  type SessionHolding,
  type SessionReadCeiling,
  type SessionReport,
  type SessionSync,
  type SessionSyncUpsert,
  type SpaceKeyStanding,
  type SqliteDbRef,
  type SqliteOperation,
  type SqliteParamsWire,
  type SqliteQueryReader,
  type SqliteQueryResult,
  type SqliteRegisterDiskSourceResult,
  type SyncCrossing,
  toDocumentPath,
  type ViewInterest,
  type ViewPlan,
} from "@commonfabric/memory/v2";
import * as MemoryV2Client from "@commonfabric/memory/v2/client";
import type { ClientBuild } from "@commonfabric/memory/v2/client-info";
import { validatePresencePublication } from "@commonfabric/memory/v2/presence";
import type { AppliedCommit } from "@commonfabric/memory/v2/engine";
import { BoundedKeyMap, LRUCache } from "@commonfabric/collections/cache";
import { getLogger } from "@commonfabric/logger";
import { maxOf, minOf } from "@commonfabric/collections/math";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  isObjectNotArray,
  isObjectOrArray,
  type ReadonlyRecord,
} from "@commonfabric/js-values/types";

import {
  applyPatchToDocument,
  PatchApplyError,
} from "../../../memory/v2/patch.ts";
import { encodePointer, parsePointer } from "../../../memory/v2/path.ts";
import { namesInstancesByDefault } from "../builder/instance-name.ts";
import type { JSONSchema, JSONSchemaObj } from "../builder/types.ts";
import type { Cancel } from "../cancel.ts";
import {
  hasInlineCellScheme,
  inlineCellValue,
  isImmutableCellId,
} from "../immutable-cell.ts";
import {
  diagnosticPrefix,
  type PendingCommitContext,
  type SpaceStorageDiagnostic,
  type SpaceStorageSizes,
  STORAGE_DIAGNOSTICS_LIMIT,
  type StorageDiagnostics,
  type StorageSizes,
  sumSpaceStorageSizes,
} from "./diagnostics.ts";
import {
  DOCUMENT_SIZE_NODE_BUDGET,
  DocumentSizeEstimate,
  type MeasureBudget,
  measureDocumentSizes,
  type SpaceDocumentSizes,
} from "./document-sizes.ts";
import type { Cell } from "../cell.ts";
import { ContextualFlowControl } from "../cfc.ts";
import {
  cfcEnvelopeLabelDocumentHashes,
  lookupCfcLabelDocument,
} from "../cfc/label-documents.ts";
import {
  isPrimitiveCellLink,
  type NormalizedLink,
  parseLinkPrimitive,
} from "../link-types.ts";
import { entityKey } from "../scheduler/keys.ts";
import {
  classifySchemaMeta,
  collectExternalSchemaRefHashes,
  schemaMetaRefHashes,
} from "@commonfabric/data-model-schema/schema-refs";
import { getContentAddressedSchemasConfig } from "../schema-doc-config.ts";
import {
  deliverSchemaDocumentClosure,
  linkSchemaRefHashes,
} from "../schema-doc-delivery.ts";
import {
  acquireSchemaRegistryLease,
  isSchemaDocumentClosureComplete,
  lookupSchemaDocument,
  registerSchemaDocument,
} from "../schema-registry.ts";
import { isCellScope, normalizeCellScope } from "../scope.ts";
import {
  normalizeSpaceHost,
  type SpaceHostRegistration,
} from "../space-host.ts";
import type { RuntimeTelemetryMarker } from "../telemetry.ts";
import { combineOptionalSchema, isUnknownCellSchema } from "../traverse.ts";
import { recordCommitElisions } from "./commit-elision.ts";
import { recordCommitLocalSeq, recordCommitSeq } from "./commit-identity.ts";
import * as Differential from "./differential.ts";
import {
  type EventAppendOutcome,
  type EventAppendPacing,
  EventAppendQueue,
  type EventAppendQueueStore,
  memoryEventAppendQueueStore,
  type QueuedEventAppend,
} from "./event-append-queue.ts";
import {
  type ClientUpdateRequired,
  type DroppedSealedWrites,
  type ForeignScopedReadGrant,
  type IForeignScopedReadRefusedError,
  IMemoryAddress,
  IMemorySpaceAddress,
  IMergedChanges,
  IOperationStorageCapability,
  IPreconditionFailedError,
  IPresenceStorageCapability,
  IRemoteStorageProviderSettings,
  ISpaceReplica,
  IStorageManager,
  IStorageNotification,
  IStorageProvider,
  IStorageSubscription,
  IStorageTransaction,
  IStorageTransactionInconsistent,
  NativeCommitOptions,
  NativeStorageCommit,
  NativeTextEdit,
  PullError,
  PushError,
  ReleaseOptions,
  ReplicaLoadFailureError,
  Result,
  type ScopedReadStanding,
  SealedCommitVerdict,
  SealedNativeCommit,
  SealedReads,
  State,
  StorageNotification,
  StorageTransactionRejected,
  StoredDocumentAddress,
  StoreReadThrough,
  toReplicaLoadFailureError,
  UnexaminedAbsence,
  Unit,
  UnreportedAuthoredBoundaryError,
  type ViewInterestLease,
} from "./interface.ts";
import { endLocalReadValidationStretch } from "./local-read-policy.ts";
import type { MemorySocketFactory } from "./memory-socket.ts";
import {
  getBlindStructuralTarget,
  isDurableReadTx,
  isInternalVerifierRead,
  notifyCommitRejected,
  recordCoverageWait,
} from "./reactivity-log.ts";
import { commitReadActivities } from "./commit-read-activities.ts";
import { SelectorTracker } from "./selector-tracker.ts";
import { noteSpaceAccessRefusal } from "./space-access-refusal.ts";
import * as SubscriptionManager from "./subscription.ts";
import {
  getDirectTransactionReadActivities,
  getTransactionWriteAttempts,
} from "./transaction-inspection.ts";
import { toTransactionDocumentValue } from "./v2-document.ts";
import { readValueAtPath } from "./v2-path.ts";
import {
  createStorageAddressResolver,
  RemoteSessionFactory,
  type SessionConnection,
  type SessionFactory,
  storageAddressForHost,
  toWebSocketAddress,
} from "./v2-remote-session.ts";
import * as V2Transaction from "./v2-transaction.ts";
import {
  compactWatchEntries,
  externalizeSyncSelector,
  normalizeSyncEntries,
  normalizeSyncSelector,
  watchIdForEntry,
} from "./v2-watch.ts";

/**
 * Syncs the CFC schema document a document's `cfc.schemaHash` names and the
 * label documents its envelope references, and resolves to the sync's
 * error if it had one: the shape of `StorageManager`'s own step, and of
 * the syncer a test supplies in its place.
 */
export type CfcSchemaDocumentSyncer = (
  space: MemorySpace,
  document: EntityDocument | undefined,
) => Promise<Error | undefined>;

export { watchIdForEntry } from "./v2-watch.ts";
export type { SessionConnection, SessionFactory } from "./v2-remote-session.ts";
export {
  RemoteSessionFactory,
  storageAddressForHost,
} from "./v2-remote-session.ts";

const logger = getLogger("storage.v2", {
  enabled: true,
  level: "error",
});
const pendingPatchLogger = getLogger("storage.v2.pending-patch", {
  enabled: true,
  level: "warn",
  logCountEvery: 0,
});

/** Its OWN logger, deliberately, because the module logger above sits at
 *  `level: "error"` and would swallow a warn. A session remount is the visible
 *  end of a starvation that was previously indistinguishable from a doc simply
 *  not being there (the profile-starvation fifth face was diagnosed from the
 *  ABSENCE of lines), so this one has to survive the default posture. Bounded:
 *  it fires only on an actual remount, which needs a terminated session AND an
 *  ACL commit. */
const sessionRemountLogger = getLogger("storage.v2.session-remount", {
  enabled: true,
  level: "warn",
  logCountEvery: 0,
});

const EMPTY_OVERLAY: ReadonlyMap<string, unknown> = new Map();

function withCommitTiming<T>(
  keys: string[],
  fn: () => T,
): T {
  logger.timeStart(...keys);
  try {
    return fn();
  } finally {
    logger.timeEnd(...keys);
  }
}

const DATA_URI_SYNC_CACHE_MAX = 10_000;
/** The weight the data-URI memo may hold, which bounds what it retains. */
const DATA_URI_MEMO_MAX_WEIGHT = 64 * 1024 * 1024;
/** The heaviest entry the memo keeps: one sixteenth of its budget. */
const DATA_URI_MEMO_MAX_ENTRY_WEIGHT = DATA_URI_MEMO_MAX_WEIGHT / 16;

/**
 * What a data-URI memo entry weighs: the URI's own characters, and the value
 * it decodes to taken as four times the payload's bytes, the factor a
 * decoded object graph's property tables and strings run to over its JSON.
 */
function dataUriMemoWeight(id: string): number {
  return id.length * 2 + id.length * 4 + 128;
}
// Backstop for the inline conflict read-repair wait. In the connected path the
// caught-up sync arrives within a refresh cycle; this only fires if the sync is
// permanently undelivered on a still-open, never-reconnecting session, so the
// commit cannot hang forever. On expiry we surface the conflict and let the
// scheduler retry path re-gate on readiness.
const CONFLICT_READ_REPAIR_TIMEOUT_MS = 30_000;

// Strategy 1 — client-side conflict admission control (EXPERIMENT, default off).
// Once a commit conflicts, the client knows its read set is behind on the
// touched ids until the server catches it up. "preempt" (coarse) gates what we
// do with a new commit whose reads land on a still-catching-up id: assume it
// will conflict and pre-empt it locally (revert + re-run after catch-up)
// without sending. Measured NET-NEGATIVE on the lunch-poll workload: the stale
// floor taints every id a losing tx touched (incl. write targets), so it
// pre-empts commits that would have SUCCEEDED, turning them into extra
// revert+re-run cycles. 5x5 server conflicts rose ~1380 -> ~1600 (plus
// pre-empts), wall time flat (conflicts are cheap).
//
// A "hold" (precise) mode also existed here: hold the commit until catch-up,
// then run the server's precondition check LOCALLY, sending only the reads
// that still hold. It was removed (#5110 review, CT-1925) — holding one
// commit's send while a later, independent one proceeded violated the
// increasing-localSeq send order required by 04-protocol.md §3.9 (reproduced
// same-session admission order [1, 3, 2] against the real engine), and it
// never showed a measured win (NEUTRAL on lunch-poll: the staleness is only
// knowable on the server, not locally). Do not resurrect a wait-then-send
// admission gate without re-solving the ordering violation.
//
// Default off. Do NOT enable without re-measuring on the target workload.
// Catalogued in docs/development/EXPERIMENTAL_OPTIONS.md (conflictAdmissionMode).
type ConflictAdmissionMode = "off" | "preempt";
let conflictAdmissionModeOverride: ConflictAdmissionMode | undefined;
export function setConflictAdmissionMode(
  mode: ConflictAdmissionMode | undefined,
): void {
  conflictAdmissionModeOverride = mode;
}
// Back-compat for existing tests/callers: true -> coarse preempt, false -> off.
export function setConflictAdmissionEnabled(value: boolean | undefined): void {
  conflictAdmissionModeOverride = value === undefined
    ? undefined
    : (value ? "preempt" : "off");
}
/**
 * The conflict admission mode in force: the override when one is set, else
 * the mode `CF_CONFLICT_ADMISSION` names as `readEnvironment` reads it, and
 * `off` where the environment cannot be read.
 */
export function conflictAdmissionMode(
  readEnvironment: (name: string) => string | undefined = (name) =>
    Deno.env.get(name),
): ConflictAdmissionMode {
  if (conflictAdmissionModeOverride !== undefined) {
    return conflictAdmissionModeOverride;
  }
  try {
    const value = readEnvironment("CF_CONFLICT_ADMISSION");
    if (value === "preempt" || value === "1" || value === "true") {
      return "preempt";
    }
    return "off";
  } catch {
    return "off";
  }
}

/**
 * Identity of one immutable-document pull: the URI, the schema it was read against, the
 * path into it, where it lives, and the identity resolving its linked cells.
 *
 * The result is a hash rather than those parts joined together. A data URI
 * carries its whole value in its id, so the id is the one part that varies
 * without bound — a rendered UI tree reaches tens of kilobytes — and a cache
 * keyed on it directly would cost that much per entry.
 */
export function dataURISyncKey(identity: {
  id: string;
  /** The hash of `id`, where the caller holds it, so the id is hashed once. */
  idHash?: string;
  schema: JSONSchema | undefined;
  path: readonly string[];
  space: MemorySpace;
  scope: CellScope | undefined;
  scopeKeyIdentity?: ScopeKeyIdentity;
}): string {
  return hashStringOf([
    identity.idHash ?? hashStringOf(identity.id),
    identity.schema ? hashStringOf(identity.schema) : "",
    [...identity.path],
    identity.space,
    normalizeCellScope(identity.scope),
    identity.scopeKeyIdentity,
  ]);
}

const DOCUMENT_MIME = "application/json" as const;
const UNCACHED_TRANSACTION_VALUE = Symbol("uncachedTransactionValue");

/**
 * Placeholder entity for a conflict descriptor that names no entity. A
 * retrier compares against it rather than pulling it.
 */
export const UNKNOWN_CONFLICT_ENTITY = "of:unknown" as URI;

/**
 * Names the entity a commit's conflict descriptor is about: the first
 * operation that addresses one. A SQLite operation carries no entity
 * identifier, so a commit of nothing but SQLite writes names
 * {@link UNKNOWN_CONFLICT_ENTITY} instead.
 */
export const conflictEntityOf = (commit: ClientCommit): URI => {
  for (const operation of commit.operations) {
    if (operation.op !== "sqlite") {
      return operation.id as URI;
    }
  }
  return UNKNOWN_CONFLICT_ENTITY;
};

/**
 * One address in a `storage.push.error` marker's read set: the entity, then
 * the scope when it is not the space's own, then the path. Scope is part of
 * the address because it selects the instance a read resolved against, the
 * same way {@link commitReadActivities} keys its own exclusion by it.
 */
const readAddress = (
  read: { id: string; scope?: CellScope; path: readonly string[] },
): string => {
  const scope = normalizeCellScope(read.scope);
  const instance = scope === "space" ? read.id : `${read.id}@${scope}`;
  // `encodePointer` escapes the separator within each segment, so an entity
  // or a path segment holding one cannot spell another address. It writes a
  // separator before every segment, including the first, which the entity
  // does not take.
  return encodePointer([instance, ...read.path]).slice(1);
};

/**
 * The `storage.push.error` marker's account of a refused commit: the
 * rejection's text, the addresses in the commit's conflict set, and the
 * entities its operations address.
 *
 * Confirmed and pending reads become one list of addresses; the baseline each
 * was measured against is not part of an address.
 */
const rejectionAttribution = (
  rejection: StorageTransactionRejected,
  commit: ClientCommit,
): { message: string; reads: string[]; writes: string[] } => ({
  message: rejection.message,
  reads: [
    ...new Set(
      [...commit.reads.confirmed, ...commit.reads.pending].map(readAddress),
    ),
  ],
  writes: [
    ...new Set(
      commit.operations
        .filter((operation) => operation.op !== "sqlite")
        .map((operation) => operation.id),
    ),
  ],
});

/**
 * Whether `rejection` refused a derived write for lack of a grant: an
 * `AuthorizationError` the server did not mark retriable, of a transaction
 * whose writes are derived from its reads. Such a write is kept locally rather
 * than reverted, since the principal can compute it but never store it.
 */
const isRefusedDerivedWrite = (
  rejection: StorageTransactionRejected,
  source: IStorageTransaction | undefined,
): boolean =>
  source?.derivedWrites === true &&
  rejection.name === "AuthorizationError" &&
  (rejection as { retriable?: boolean }).retriable !== true;

const activeCommitPreconditions = (
  preconditions: readonly CommitPrecondition[] | undefined,
): readonly CommitPrecondition[] =>
  getCommitPreconditionsConfig()
    ? (preconditions ?? [])
    : (preconditions ?? []).filter((precondition) =>
      precondition.kind === "entity-value-hash"
    );

const toExplicitDocument = (value: FabricValue): EntityDocument => {
  if (!isObjectNotArray(value)) {
    throw new Error(
      "memory v2 transactions require explicit full-document roots",
    );
  }
  return value as EntityDocument;
};

/**
 * The document operations of a native commit, with every root an explicit
 * document: the shape the replica applies as pending state.
 */
const documentOperationsOf = (
  transaction: NativeStorageCommit,
): NativeCommitOperation[] =>
  transaction.operations
    .filter((operation) => operation.type === DOCUMENT_MIME)
    .map((operation) =>
      operation.op === "delete"
        ? {
          op: "delete" as const,
          id: operation.id,
          scope: operation.scope,
        }
        : operation.op === "patch"
        ? {
          op: "patch" as const,
          id: operation.id,
          scope: operation.scope,
          patches: operation.patches,
          value: toExplicitDocument(operation.value),
        }
        : {
          op: "set" as const,
          id: operation.id,
          scope: operation.scope,
          value: toExplicitDocument(operation.value),
        }
    );

/**
 * The operations a commit hands the store: cell operations first, a patch
 * carrying its patches alone, then folded SQLite operations, and the
 * collaborative-field edits last, after every write to their documents.
 */
const storeOperationsOf = (
  operations: readonly NativeCommitOperation[],
  sqliteOps: readonly SqliteOperation[],
  applyOps: readonly NativeTextEdit[] = [],
): ClientCommit["operations"] => [
  ...operations.map((operation) => {
    switch (operation.op) {
      case "delete":
        return operation;
      case "patch":
        return {
          op: "patch" as const,
          id: operation.id,
          scope: operation.scope,
          patches: operation.patches,
        };
      case "set":
        return {
          op: "set" as const,
          id: operation.id,
          scope: operation.scope,
          value: operation.value,
        };
    }
  }),
  ...sqliteOps,
  ...applyOps,
];

/**
 * `operation` as its document's pending layer holds it: each field that one of
 * `applyOps` edits is replaced by the text `operation.value` holds there. The
 * wire patch leaves that field to the edit, and the edit lands only on the
 * value its transaction read, so the store's result is that text, and the
 * layer replays to it. That holds only for the edits
 * {@link NativeStorageCommit.applyOps} admits, one per field and generated
 * with the write that `value` records; a rebased or blind edit, or a second
 * one on the field, has no result to show ahead of the verdict.
 */
const withTextEditsShown = (
  operation: NativeCommitOperation,
  applyOps: readonly NativeTextEdit[],
): NativeCommitOperation => {
  if (operation.op !== "patch" || applyOps.length === 0) return operation;
  const scope = normalizeCellScope(operation.scope);
  const shown: PatchOp[] = applyOps
    .filter((edit) =>
      edit.id === operation.id && normalizeCellScope(edit.scope) === scope
    )
    .map((edit) => {
      const path = ["value", ...edit.path];
      const text = readValueAtPath(operation.value, path);
      if (typeof text !== "string") {
        throw new Error(
          debugStr`an edited field holds no text at $quote${path}`,
        );
      }
      return { op: "replace", path: encodePointer(path), value: text };
    });
  return shown.length === 0
    ? operation
    : { ...operation, patches: [...operation.patches, ...shown] };
};

/**
 * Throws when `transaction` carries collaborative-field edits, which a commit
 * built ahead of its seal does not carry: `what` names the path refusing them.
 */
const refuseApplyOps = (transaction: NativeStorageCommit, what: string) => {
  if (transaction.applyOps?.length) {
    throw new Error(
      `${what} cannot carry collaborative-field edits; commit the ` +
        "transaction instead",
    );
  }
};

type CachedTransactionValue =
  | FabricValue
  | typeof UNCACHED_TRANSACTION_VALUE
  | undefined;

type MaterializedVersion = {
  value: EntityDocument | undefined;
  transactionValue: CachedTransactionValue;
};

type PendingVersion =
  & {
    /** A sealed verdict already accepted this operation at the store seq. */
    acceptedSeq?: number;

    /**
     * Seq of the confirmed version this entry was layered on. While the
     * confirmed seq still equals it, the entry sits directly on the value its
     * writer read.
     */
    baseSeq: number;

    /**
     * Set when the commit carried a read of this document, so that the
     * server's identity proof, should it elide the commit, was made against
     * the view this layer's `value` was computed from (03-commit-model.md
     * §3.6.1), and that value is the stored document. A layer the commit read
     * nothing for is proved against the stored document alone, and its
     * `value` says nothing about what the store holds beyond its own ops.
     */
    read?: true;
  }
  & (
    | {
      localSeq: number;
      op: "set";
      value: EntityDocument;
    }
    | {
      localSeq: number;
      op: "patch";
      patches: PatchOp[];
      value: EntityDocument;

      /**
       * The paths of the layer's splices that a recursive read of the
       * commit covers, as JSON pointers. Such a splice is shown as the
       * array its writer computed (`displayedPatches`): a write that moves
       * the array makes the read stale, so the store refuses the layer, or
       * elides it where the array already holds the result, and no reader
       * of the shown array is ever accepted over a different stored one. A
       * splice the commit read nothing for is applied where it stands,
       * whatever the array holds, so it is shown that way too.
       */
      intended?: ReadonlySet<string>;

      /**
       * Set once the store accepted the layer: replay its ops as they
       * stand, since the store applied them where they stood, rather than
       * as the result their writer computed (`displayedPatches`).
       */
      accepted?: true;
    }
    | {
      localSeq: number;
      op: "delete";
    }
  );

type ConfirmedVersion = MaterializedVersion & {
  seq: number;

  /**
   * Whether an accept establishes this whole value: a remote set or
   * deletion, or a write the server elided as an identity against the
   * commit's read of the document.
   */
  acceptedWhole?: true;

  /**
   * Whether `value` is the store's value at `seq` with a derived write folded
   * over it by this replica alone, because the space refused that write for
   * lack of a grant. The store never held it: a frame at a later seq replaces
   * it, and a write over it goes to the store whole rather than as a patch.
   */
  localFold?: true;

  /** Partial local promotion of a wave whose contributions share one seq.
   * An authoritative frame replaces this record, so same-seq delivery is
   * never replayed. Entries remain only while an earlier pending contribution
   * could require reconstructing their local order. */
  localWavePromotion?: {
    base: EntityDocument | undefined;
    entries: PendingVersion[];
  };

  /**
   * The class of the covering commit — the commit whose write produced
   * `seq` (speculation.md §4's arrival-witness predicate, RULED
   * 2026-08-22). From the frame's `coverClass` on integrate (populated
   * by flag-ON servers), or recorded locally at an own commit's
   * promotion. Undefined when unknown (an OFF-arm or pre-predicate
   * frame, or `seq` 0) — the sweep treats unknown as never witnessing
   * arrival at an entry's floor.
   */
  coverClass?: CommitClass;
};

type PendingMaterializedPrefix = MaterializedVersion & {
  localSeq: number;
};

type PendingMaterializationCache = {
  confirmed: ConfirmedVersion;
  prefixes: PendingMaterializedPrefix[];
};

type DocumentRecord = {
  confirmed: ConfirmedVersion;
  pending: PendingVersion[];
  materialized?: PendingMaterializationCache;

  /**
   * How many release passes had begun when the document was last read
   * (`SpaceReplica.releaseUnread()`).
   */
  readInPass?: number;
};

/** What one release pass of a replica did (`SpaceReplica.releaseUnread()`). */
type ReleasePassResult = {
  /** The roots whose watches it removed. */
  released: WatchAddress[];

  /**
   * Whether it kept the watches of a root that nothing holds only because
   * the root was loaded or read since the previous pass began.
   */
  deferred: boolean;
};

type PendingPatchLogContext = {
  space: MemorySpace;
  id: URI;
  scope?: CellScope;
};

type ConfirmedCommitRead = {
  id: URI;
  scope?: CellScope;
  path: DocumentPath;
  seq: number;
  nonRecursive?: boolean;
};

/** A document a run read in a space where it wrote nothing
 * (`SpaceReplica.sealReads()`), with the pending layers it saw there. */
type DependentRead = { id: URI; scope?: CellScope; localSeq: number[] };

type PendingCommitRead = {
  id: URI;
  scope?: CellScope;
  path: DocumentPath;

  /**
   * Every pending layer the read's materialized view sat on, as an array —
   * each must resolve to an accepted commit (server pending-dependency
   * check; client cascade), and the array always includes the doc's
   * top-of-stack layer below the reader (CT-1872 1c; 03-commit-model.md
   * §3.5), whose resolution is the LEGACY staleness basis on servers that
   * ignore `basisSeq`. Scalarized to the top-of-stack element at send time
   * when the server does not advertise `pendingReadStacks` — the pre-stack
   * wire shape — and in that case the send is HELD until every omitted
   * lower dependency settles, so the old server can never durably accept a
   * commit the client cascade-rejects.
   */
  localSeq: number | number[];

  /**
   * The reader's confirmed basis for THIS document, in the SERVER's seq
   * space — the same value the confirmed branch emits as `seq`, which the
   * pre-CT-1910 pending shape discarded. A server that understands it scans
   * staleness over the FULL interval (basisSeq, head], excluding only the
   * own-session layers the read's dependency array names — for this
   * runner, which names its full surviving stack, exactly its own view —
   * repairing the pending-read basis over-advance; older servers ignore the
   * field and keep the max-dependency basis. See
   * {@link PendingRead.basisSeq} (memory/v2.ts).
   */
  basisSeq: number;

  nonRecursive?: boolean;
};

const pendingVersion = (
  localSeq: number,
  operation:
    | { op: "set"; value: EntityDocument }
    | {
      op: "patch";
      patches: PatchOp[];
      value: EntityDocument;
      intended?: ReadonlySet<string>;
    }
    | { op: "delete" },
  baseSeq: number,
  read: boolean,
): PendingVersion => ({
  localSeq,
  baseSeq,
  ...(read ? { read: true } : {}),
  ...operation,
});

/** The key {@link readsByDocument} files a read of document `id` under. */
const readDocumentKey = (id: string, scope: CellScope | undefined): string =>
  `${normalizeCellScope(scope)}\0${id}`;

/**
 * The reads among `reads`, grouped by the document each reads and keyed by
 * {@link readDocumentKey}.
 */
const readsByDocument = (
  reads: ClientCommit["reads"],
): ReadonlyMap<string, readonly WireRead[]> => {
  const byDocument = new Map<string, WireRead[]>();
  for (const list of [reads.confirmed, reads.pending]) {
    for (const read of list) {
      const key = readDocumentKey(read.id, read.scope);
      const group = byDocument.get(key);
      if (group === undefined) byDocument.set(key, [read]);
      else group.push(read);
    }
  }
  return byDocument;
};

/**
 * The paths of `operation`'s splices that a recursive read among
 * `documentReads`, the commit's reads of the document `operation` writes,
 * covers: a read whose path is the splice's array or one of its ancestors. A
 * shape-only read does not count, since a write that replaces an element in
 * place changes no shape and would be accepted over the shown array.
 */
const intendedSplicePaths = (
  operation: NativeCommitOperation,
  documentReads: readonly WireRead[],
): ReadonlySet<string> | undefined => {
  if (operation.op !== "patch") return undefined;
  const covering = documentReads.filter((read) => read.nonRecursive !== true);
  if (covering.length === 0) return undefined;
  const paths = new Set<string>();
  for (const patch of operation.patches) {
    if (patch.op !== "splice") continue;
    const target = parsePointer(patch.path);
    const covered = covering.some((read) =>
      read.path.length <= target.length &&
      read.path.every((segment, index) => segment === target[index])
    );
    if (covered) paths.add(patch.path);
  }
  return paths.size > 0 ? paths : undefined;
};

const confirmedVersion = (
  seq: number,
  value: EntityDocument | undefined,
  coverClass?: CommitClass,
): ConfirmedVersion => ({
  seq,
  value,
  transactionValue: UNCACHED_TRANSACTION_VALUE,
  ...(coverClass === undefined ? {} : { coverClass }),
});

/**
 * The schema document hash a CFC envelope names, or `undefined` for a value
 * that is no envelope or names none.
 */
const envelopeSchemaHash = (cfc: unknown): string | undefined => {
  if (!isObjectNotArray(cfc)) return undefined;
  const schemaHash = cfc.schemaHash;
  return typeof schemaHash === "string" && schemaHash.length > 0
    ? schemaHash
    : undefined;
};

/**
 * The `cid:` ids of the documents `document`'s CFC envelope names: its schema
 * document and, on a version-2 envelope, its label documents.
 */
const envelopeDocumentIds = (document: EntityDocument | undefined): URI[] => {
  const cfc = isObjectNotArray(document) ? document.cfc : undefined;
  const schemaHash = envelopeSchemaHash(cfc);
  return [
    ...(schemaHash === undefined ? [] : [`cid:${schemaHash}` as URI]),
    ...cfcEnvelopeLabelDocumentHashes(cfc).map((hash) => `cid:${hash}` as URI),
  ];
};

const transactionValueForVersion = (
  version: MaterializedVersion,
): FabricValue | undefined => {
  if (version.transactionValue === UNCACHED_TRANSACTION_VALUE) {
    version.transactionValue = toTransactionDocumentValue(version.value);
  }
  return version.transactionValue;
};

/**
 * The ops a pending patch layer is shown by, until its verdict. A `splice`
 * is positional: the diff emits it against the array the transaction read,
 * and replayed over an array a frame has since changed it says something
 * its writer never wrote — where another writer appended the same tail,
 * the tail appears twice. The layer's `value` is the document the
 * transaction computed, so at the splice's path it holds the array the
 * writer meant; the view shows that array in the splice's place, over the
 * base's version of everything else, for every splice the commit's reads
 * cover (`intended`). A splice the commit read nothing for replays as it
 * stands: the store applies it where it stands whatever the array holds,
 * and a reader of the layer must see what the store will hold, since the
 * server judges that reader's view by replaying this layer's ops. Every
 * other op replays as it stands too: the mergeable ones mean "add to
 * whatever is there", and a foreign write must show through them. A splice
 * whose path the computed document does not hold is left as it is, for the
 * apply to refuse.
 */
const displayedPatches = (
  pending: Extract<PendingVersion, { op: "patch" }>,
): PatchOp[] =>
  pending.patches.map((patch) => {
    if (patch.op !== "splice" || pending.intended?.has(patch.path) !== true) {
      return patch;
    }
    const path = parsePointer(patch.path);
    const intended = readValueAtPath(pending.value, path);
    return Array.isArray(intended)
      ? { op: "replace", path: patch.path, value: intended }
      : patch;
  });

const applyPendingVersion = (
  base: EntityDocument | undefined,
  pending: PendingVersion,
  logContext: PendingPatchLogContext,
): EntityDocument | undefined => {
  switch (pending.op) {
    case "delete":
      return undefined;
    case "set":
      // Deep-frozen at `#applyPending`, so this is an identity pass; the
      // call stands for a layer minted anywhere else.
      return cloneIfNecessary(pending.value) as EntityDocument;
    case "patch": {
      // Replay the layer's OPS over the base — never combine values. The
      // patch vocabulary is semantic (append / add-unique / increment /
      // splice / ...), so replaying re-folds the layer against whatever
      // base the server delivered, exactly as the server folds it on
      // accept — the client and the server share this applyPatch. Spine
      // materialization comes from the ops that allow it (createMissing),
      // mirroring the server's mergeable disposition, and the ops can only
      // express this layer's own writes, so a dropped sibling's data is
      // unrepresentable in the result (CT-1872 1a).
      //
      // A positional op is the exception until the verdict: a splice is
      // shown as the array its writer computed (`displayedPatches`). Once
      // the store has accepted the layer, its ops replay as they stand,
      // since that is how the store applied them.
      try {
        return applyPatchToDocument(
          base,
          pending.accepted === true
            ? pending.patches
            : displayedPatches(pending),
        ) as EntityDocument;
      } catch (error) {
        if (!(error instanceof PatchApplyError)) {
          // Only genuine inapplicability renders as a skipped layer; an
          // unexpected implementation failure must propagate.
          throw error;
        }
        // An op that cannot apply to this base (e.g. an append onto a
        // scalar a winner wrote) renders WITHOUT this layer: transiently
        // honest — the server rejects the same ops against the same base,
        // or a covering frame retires the layer with server truth. Under
        // strict semantics (CT-1875) this becomes a terminal rejection.
        pendingPatchLogger.debug("pending-replay-skip", () => [
          "pending patch layer skipped: ops do not apply to the current base",
          {
            space: logContext.space,
            id: logContext.id,
            scope: normalizeCellScope(logContext.scope),
            localSeq: pending.localSeq,
            error: String(error),
          },
        ]);
        return base;
      }
    }
  }
};

/** Whether the confirmed view covers an accepted operation. */
const isCoveredPendingVersion = (
  confirmed: ConfirmedVersion,
  pending: PendingVersion,
): boolean =>
  confirmed.localWavePromotion === undefined &&
  pending.acceptedSeq !== undefined && pending.acceptedSeq <= confirmed.seq;

/**
 * Whether `record`'s confirmed value is a content-addressed document whose
 * content hashes to `hash`, the id it sits under.
 */
const holdsContentAddressedValue = (
  record: DocumentRecord | undefined,
  hash: string,
): boolean => {
  const doc = record?.confirmed.value;
  return isObjectNotArray(doc) && taggedHashStringOf(doc.value) === hash;
};

/**
 * Whether `record` holds content that no later commit can change: a
 * content-addressed document in space scope whose confirmed value hashes to
 * its id. In space scope only: a session-scoped write is promoted into the
 * confirmed layer without any server accepting it.
 */
const holdsImmutableContent = (
  id: URI,
  scope: CellScope | undefined,
  record: DocumentRecord | undefined,
): boolean =>
  id.startsWith("cid:") && normalizeCellScope(scope) === "space" &&
  holdsContentAddressedValue(record, id.slice("cid:".length));

/** Folds pending and locally accepted wave contributions in sealing order. */
const materializePendingVersions = (
  confirmed: ConfirmedVersion,
  pending: readonly PendingVersion[],
  logContext: PendingPatchLogContext,
): EntityDocument | undefined => {
  const promotion = confirmed.localWavePromotion;
  const interleaved = promotion !== undefined && promotion.entries.length > 0;
  const entries = interleaved
    ? [...promotion.entries, ...pending].sort((left, right) =>
      left.localSeq - right.localSeq
    )
    : pending;
  let value = interleaved ? promotion.base : confirmed.value;
  for (const entry of entries) {
    if (isCoveredPendingVersion(confirmed, entry)) continue;
    value = applyPendingVersion(value, entry, logContext);
  }
  return value;
};

const ensurePendingMaterializationCache = (
  record: DocumentRecord,
): PendingMaterializationCache => {
  const existing = record.materialized;
  if (existing && existing.confirmed === record.confirmed) {
    return existing;
  }
  const cache: PendingMaterializationCache = {
    confirmed: record.confirmed,
    prefixes: [],
  };
  record.materialized = cache;
  return cache;
};

const materializedVersionThroughPending = (
  record: DocumentRecord,
  logContext: PendingPatchLogContext,
  pendingCount = record.pending.length,
): MaterializedVersion => {
  if (pendingCount <= 0) {
    return record.confirmed;
  }
  if (record.confirmed.localWavePromotion?.entries.length) {
    // A later verdict can settle before an earlier pending contribution.
    // Reconstruct their sealing order until that unresolved prefix retires;
    // the ordinary prefix cache assumes all confirmed operations precede it.
    return {
      value: materializePendingVersions(
        record.confirmed,
        record.pending.slice(0, pendingCount),
        logContext,
      ),
      transactionValue: UNCACHED_TRANSACTION_VALUE,
    };
  }

  const cache = ensurePendingMaterializationCache(record);
  while (cache.prefixes.length < pendingCount) {
    const nextIndex = cache.prefixes.length;
    const base = nextIndex === 0
      ? record.confirmed
      : cache.prefixes[nextIndex - 1]!;
    const pending = record.pending[nextIndex]!;
    const covered = isCoveredPendingVersion(record.confirmed, pending);
    cache.prefixes.push({
      localSeq: pending.localSeq,
      value: covered
        ? base.value
        : applyPendingVersion(base.value, pending, logContext),
      transactionValue: covered
        ? base.transactionValue
        : UNCACHED_TRANSACTION_VALUE,
    });
  }
  return cache.prefixes[pendingCount - 1]!;
};

/**
 * Drops the cached materializations of `record`'s pending layers from
 * `pendingIndex` on, and releases the whole cache, values included, when
 * that is every layer. A cache is only ever built over the record's
 * confirmed version and holds at least one layer: each site that replaces
 * the confirmed version replaces or releases the cache with it.
 */
const dropMaterializedSuffix = (
  record: DocumentRecord,
  pendingIndex: number,
): void => {
  if (pendingIndex <= 0) {
    record.materialized = undefined;
  } else {
    record.materialized?.prefixes.splice(pendingIndex);
  }
};

/**
 * Keeps what still holds of `record`'s materialization cache now that the
 * layers at `from` through `through` may replay differently, and drops the
 * rest.
 * A cached prefix holds when replaying its layer over the prefix before it
 * gives an equal document, and the prefix keeps the document it holds, so a
 * reader sees no new identity for an unchanged value. Each prefix is a
 * function of the one before it and of its own layer, so once every changed
 * layer holds, every prefix after them holds too, and the cost of the check
 * is those layers' replays rather than the whole stack's.
 *
 * Under an interleaved wave promotion the cache is not what materialization
 * reads, so it is dropped from `from` without being checked.
 */
const revalidateMaterializedPrefixes = (
  record: DocumentRecord,
  logContext: PendingPatchLogContext,
  from: number,
  through: number,
): void => {
  const cache = record.materialized;
  if (
    cache === undefined || cache.confirmed !== record.confirmed ||
    record.confirmed.localWavePromotion?.entries.length
  ) {
    dropMaterializedSuffix(record, from);
    return;
  }
  const last = Math.min(through, cache.prefixes.length - 1);
  for (let index = from; index <= last; index++) {
    const base = index === 0 ? record.confirmed : cache.prefixes[index - 1]!;
    const pending = record.pending[index]!;
    const replayed = isCoveredPendingVersion(record.confirmed, pending)
      ? base.value
      : applyPendingVersion(base.value, pending, logContext);
    const cached = cache.prefixes[index]!.value;
    const holds = replayed === undefined || cached === undefined
      ? replayed === cached
      : valueEqualByWalk(replayed, cached);
    if (!holds) {
      dropMaterializedSuffix(record, index);
      return;
    }
  }
};

export interface Options {
  as: Signer;

  /** Loaded runtime provenance; omitted builds report `runner` with no SHA. */
  clientBuild?: ClientBuild;

  /**
   * Whether this manager's sessions are demand: `false` for a server-side
   * component that reads and writes spaces as an ordinary client, keeps its
   * sessions open for as long as it runs, and has no one waiting on what a
   * space computes, such as a toolshed's webhook runtime. Its sessions then
   * declare `demand: false` (the wire `SessionDescriptor.demand`), and the
   * memory server neither serves a space for them nor keeps it served.
   * Absent, `true`.
   */
  demand?: boolean;

  /**
   * Base URL of the default memory host. The storage endpoint path
   * (`/api/storage/memory`) is joined internally — pass the host, not
   * the full endpoint. This storage-only route may use HTTP, HTTPS,
   * WebSocket, or secure WebSocket.
   */
  memoryHost: URL;

  /**
   * Optional map from space DIDs to HTTP or HTTPS origin overrides. A space
   * listed here opens its storage connection against that host; absent map or
   * absent entry initially resolves to `memoryHost`. The map is fixed for
   * the manager's lifetime. A first late hint can replace a provisional
   * `memoryHost` route for an unseeded space before that route issues a
   * stateful operation.
   */
  spaceHostMap?: Record<string, string>;

  /**
   * Opens each memory connection. Absent, `createMemorySocket()` picks the
   * backend for the platform the manager runs on. Tests inject their own to
   * observe which addresses the manager dials.
   */
  createSocket?: MemorySocketFactory;

  id?: string;
  settings?: IRemoteStorageProviderSettings;

  /**
   * The branch each space listed here is opened on (the wire
   * `SessionDescriptor.branch`): the manager's session of such a space reads
   * and writes that branch, so everything the manager's runtime does in the
   * space happens there. A space not listed is opened on its default
   * branch. Fixed for the manager's lifetime.
   */
  branches?: Readonly<Record<string, BranchName>>;

  /**
   * The branch every space not listed in `branches` is opened on, which the
   * server forks from that space's default branch on the first open (the
   * wire `SessionDescriptor.forkBranch`). A manager showing a fork of one
   * space sets this so that what its runtime writes to any other space is
   * kept apart as well. A space the principal may not write to is opened on
   * its default branch. Closing the manager deletes the branch in each space
   * it opened. Fixed for the manager's lifetime.
   */
  forkBranch?: BranchName;

  /** The event-intent queue's store seam (server-execution v2 Phase 3;
   *  events.md §5; LT9 re-ruled 2026-08-15: PROCESS-LIFETIME — reload
   *  survival is a non-goal this round). Absent = one in-memory store per
   *  manager, shared across its replicas, so an in-process replica
   *  replacement carries the predecessor's undischarged intents to the
   *  successor. Tests inject their own to observe or fail the store. */
  eventAppendQueueStore?: EventAppendQueueStore;

  /** OW27 (server-execution v2 Phase 7): the client event-append queue's
   *  per-stream send pacing — pace-never-drop, README §3.8. Absent = the
   *  default posture (`DEFAULT_EVENT_APPEND_PACING`); `false` = unpaced.
   *  Lives only in the flag-gated append path (the OFF arm never
   *  constructs the queue). */
  eventAppendPacing?: EventAppendPacing | false;

  /** Server-execution v2 Phase 5: declares this manager a SERVING
   *  manager whose home space is `servingHomeSpace`. Providers opened
   *  for OTHER spaces gate scoped (user/session) reads (protocol.md
   *  §2's grant-scoped read): one naming the reading actor's own
   *  instance is admitted when `foreignScopedReadGrant` grants that
   *  actor READ on the space, and every other is refused — a serving
   *  runtime's unnamed foreign scoped read would otherwise resolve
   *  against the delegating service envelope and silently read an
   *  empty instance. Absent on every non-serving manager. */
  servingHomeSpace?: MemorySpace;

  /** The memory server's read authority probe a serving manager resolves
   *  foreign scoped reads with (see `servingHomeSpace`); installable later
   *  through `installForeignScopedReadGrant`. Absent, every foreign scoped
   *  read is refused. */
  foreignScopedReadGrant?: ForeignScopedReadGrant;

  /**
   * Makes the registry that tells the manager when a document's hold token
   * (`holdDocument()`) has been collected. Absent, it is a
   * `FinalizationRegistry`. Tests inject their own to report a collection
   * when they choose.
   */
  createHoldRegistry?: <T>(
    cleanup: (held: T) => void,
  ) => HoldRegistry<T>;
}

/**
 * Where a storage manager registers each document hold token it hands out:
 * once `token` has been collected, the registry calls the `cleanup` it was
 * made with on `held`. A `FinalizationRegistry` is one.
 */
export interface HoldRegistry<T> {
  register(token: object, held: T): void;
}

/** A manager's record of the hold token it handed out for a document. */
type DocumentHold = {
  /** The token, held weakly. */
  ref: WeakRef<object>;

  /**
   * Whether the token was live at a pass asked to follow up
   * (`ReleaseOptions.followUpOnCollection`), so that its collection asks for
   * a pass of its own.
   */
  followsUp: boolean;
};

/** What a manager's hold registry holds for each token it registers. */
type RegisteredHold = {
  space: MemorySpace;

  /** The document's key in the manager's map of hold tokens. */
  key: string;

  /** The entry for the token in that map. */
  hold: DocumentHold;
};

/**
 * Max concurrent watch-refresh round trips per space when
 * `experimentalConcurrentWatchRefresh` is on. Bounds how many requests a
 * traversal-discovered wave may have outstanding at once — high enough to hide
 * per-request latency behind a deep waterfall, low enough to keep the server's
 * receive queue and the client's outstanding-request set bounded.
 */
const CONCURRENT_WATCH_REFRESH_WINDOW = 8;

const comparePath = (left: readonly string[], right: readonly string[]) => {
  if (left.length !== right.length) {
    return left.length - right.length;
  }
  const limit = Math.min(left.length, right.length);
  for (let index = 0; index < limit; index++) {
    const a = left[index];
    const b = right[index];
    if (a !== b) {
      return a < b ? -1 : 1;
    }
  }
  return 0;
};

// Canonical grouping/sort key for a pending read's dependency set: arrays
// are ascending, so the join is order-stable per identical stack.
const localSeqKey = (localSeq: number | number[]): string =>
  Array.isArray(localSeq) ? localSeq.join(",") : String(localSeq);

/** A node of a tree of the paths one dependency group's reads name. */
type ReadPathNode<Read> = {
  /** The recursive read at this path, if any. */
  recursive?: Read;

  /** The shallow read at this path, if any. */
  shallow?: Read;

  /** The nodes one segment below, by segment. */
  children: Map<string, ReadPathNode<Read>>;
};

/** Member counts of frozen containers, which cannot change. */
const frozenMemberCounts = new WeakMap<ReadonlyRecord, number>();

/**
 * Helper for `compactDependencyGroup()`, which returns how many members
 * `container` holds: an array's length, or an object's enumerable own keys.
 */
const memberCount = (container: ReadonlyRecord): number => {
  if (Array.isArray(container)) return container.length;
  if (!Object.isFrozen(container)) return Object.keys(container).length;
  let count = frozenMemberCounts.get(container);
  if (count === undefined) {
    count = Object.keys(container).length;
    frozenMemberCounts.set(container, count);
  }
  return count;
};

/**
 * Helper for `compactCommitReads()`, which appends to `compacted` the reads of
 * one dependency group that the commit needs. `observed` is the document the
 * reads observed, or `undefined` where there is none.
 *
 * A recursive read covers the reads below it. A path is read in full when a
 * recursive read names it, or when a read names it and every member its value
 * holds in `observed` is read in full. The reads in a subtree read in full are
 * stated as one recursive read at its root, plus one shallow read there when
 * any of them was shallow; under a recursive ancestor, the shallow read alone.
 * A shallow and a recursive read of one path are both kept. The recursive read conflicts with every write at,
 * above, or below the root. The shallow read conflicts with every change to an
 * ancestor's key set, which is all a shallow read below the root conflicts
 * with that the recursive read does not. So the two conflict with every write
 * the reads they replace conflict with, whatever document `observed` is.
 * `observed` decides only how much is merged, and a document other than the
 * observed one can only extend the recursive read over members nobody read.
 *
 * Without a document no subtree is merged, and only reads a recursive ancestor
 * covers are dropped.
 */
const compactDependencyGroup = <
  Read extends ConfirmedCommitRead | PendingCommitRead,
>(
  reads: readonly Read[],
  observed: EntityDocument | undefined,
  compacted: Read[],
): void => {
  const root: ReadPathNode<Read> = { children: new Map() };
  for (const read of reads) {
    let node = root;
    for (const segment of read.path) {
      let child = node.children.get(segment);
      if (child === undefined) {
        child = { children: new Map() };
        node.children.set(segment, child);
      }
      node = child;
    }
    if (read.nonRecursive === true) {
      node.shallow ??= read;
    } else {
      node.recursive ??= read;
    }
  }

  // Appends the reads at and below `node` that the commit needs, and returns
  // whether they read `value` in full.
  const compact = (
    node: ReadPathNode<Read>,
    value: unknown,
    recursiveAbove: boolean,
  ): boolean => {
    const start = compacted.length;
    const recursive = node.recursive;
    const container = isKeyableObjectOrArray(value) ? value : undefined;
    let membersReadInFull = 0;
    for (const [segment, child] of node.children) {
      const isMember = container !== undefined &&
        Object.prototype.propertyIsEnumerable.call(container, segment);
      const member = isMember ? container[segment] : undefined;
      if (
        compact(child, member, recursiveAbove || recursive !== undefined) &&
        isMember
      ) {
        membersReadInFull++;
      }
    }
    const read = recursive ?? node.shallow;
    if (read === undefined) return false;
    const readInFull = recursive !== undefined ||
      (observed !== undefined &&
        (container === undefined ||
          membersReadInFull === memberCount(container)));
    if (readInFull && observed !== undefined && compacted.length > start) {
      let shallow = node.shallow;
      for (let index = start; index < compacted.length; index++) {
        if (compacted[index].nonRecursive === true) {
          shallow ??= { ...read, nonRecursive: true };
        }
      }
      compacted.length = start;
      if (shallow !== undefined) compacted.push(shallow);
      if (!recursiveAbove) {
        const statement = { ...read };
        delete statement.nonRecursive;
        compacted.push(statement);
      }
    } else {
      if (recursive !== undefined && !recursiveAbove) compacted.push(recursive);
      if (node.shallow !== undefined) compacted.push(node.shallow);
    }
    return readInFull;
  };
  compact(root, observed, false);
};

/**
 * The most reads one dependency group — one document at one basis — may
 * carry on the wire. Past it, `coarsenCommitReads` replaces the group's
 * reads with one recursive read at their common prefix, and a shallow read
 * there beside it when the group held one.
 *
 * A commit names every path a transaction read (03-commit-model.md §3.4),
 * one `ConfirmedRead` or `PendingRead` per path, and the server refuses a
 * message past `MAX_UNTRUSTED_MESSAGE_SLOTS`. A pattern setup that runs
 * inside its own commit — a source swap, `runSyncedWithCommit` — reads
 * every document its program touches, and on a board of nine hundred
 * members that was 58 paths on each member's document: 139,441 reads over
 * 40,095 documents, a 17 MB message, refused. The lossless compaction
 * (`compactCommitReads`) cannot fold those, since the members' container
 * was not read in full.
 *
 * Applied to the OUTGOING message only. The replica keeps the lossless
 * set for everything it decides locally — a pending layer's `read` flag,
 * and `intendedSplicePaths`, which takes a recursive read at an array's
 * ancestor as the transaction having read that array; a prefix read minted
 * here would claim splices on arrays the transaction never read.
 *
 * The coarser set is a stronger precondition. The engine's
 * `patchOverlapsRead` matches a touched leaf and a recursive read's path by
 * prefix in either direction, so whatever overlapped a read under the
 * prefix overlaps the prefix. A shallow read's rule is different — a
 * touched path at or ABOVE the read, with a key add/remove injecting its
 * parent, so an indexed removal at `list/0` is matched by a shallow read
 * under `list/1` through the injected `list` — which a recursive read at
 * `list/1` never sees; so a group that held any shallow read keeps a
 * shallow read at the prefix beside the recursive one. The cost is
 * conflicting with disjoint writes to the same document, and a retry.
 */
const MAX_READS_PER_DEPENDENCY_GROUP = 16;

const commonDocumentPathPrefix = (
  paths: readonly (readonly string[])[],
): DocumentPath => {
  let prefix: readonly string[] = paths[0] ?? [];
  for (const path of paths) {
    let length = 0;
    while (
      length < prefix.length && length < path.length &&
      prefix[length] === path[length]
    ) {
      length++;
    }
    prefix = prefix.slice(0, length);
    if (prefix.length === 0) break;
  }
  return toDocumentPath([...prefix]);
};

type WireRead =
  | ClientCommit["reads"]["confirmed"][number]
  | ClientCommit["reads"]["pending"][number];

const commitReadDependencyKey = (read: WireRead): string =>
  "seq" in read
    ? `confirmed:${normalizeCellScope(read.scope)}:${read.id}:${read.seq}`
    : `pending:${normalizeCellScope(read.scope)}:${read.id}:${
      localSeqKey(read.localSeq)
    }:${read.basisSeq}`;

const coarsenWideReadGroup = <Read extends WireRead>(
  group: readonly Read[],
): Read[] => {
  if (group.length <= MAX_READS_PER_DEPENDENCY_GROUP) return [...group];
  const prefix = commonDocumentPathPrefix(group.map((read) => read.path));
  const { nonRecursive: _shallow, ...statement } = group[0];
  const coarsened: Read[] = [];
  if (group.some((read) => read.nonRecursive === true)) {
    coarsened.push({ ...statement, path: prefix, nonRecursive: true } as Read);
  }
  coarsened.push({ ...statement, path: prefix } as Read);
  return coarsened;
};

/**
 * The commit's reads as the wire carries them: each dependency group past
 * `MAX_READS_PER_DEPENDENCY_GROUP` coarsened to its prefix. Returns the
 * input itself when nothing coarsens, so a caller can tell.
 */
export const coarsenCommitReads = (
  reads: ClientCommit["reads"],
): ClientCommit["reads"] => {
  const coarsen = <Read extends WireRead>(list: Read[]): Read[] => {
    const grouped = new Map<string, Read[]>();
    for (const read of list) {
      const key = commitReadDependencyKey(read);
      const group = grouped.get(key);
      if (group === undefined) grouped.set(key, [read]);
      else group.push(read);
    }
    if (
      [...grouped.values()].every((g) =>
        g.length <= MAX_READS_PER_DEPENDENCY_GROUP
      )
    ) {
      return list;
    }
    return [...grouped.values()].flatMap((group) =>
      coarsenWideReadGroup(group)
    );
  };
  const confirmed = coarsen(reads.confirmed);
  const pending = coarsen(reads.pending);
  return confirmed === reads.confirmed && pending === reads.pending
    ? reads
    : { confirmed, pending };
};

const coarsenCommitForWire = (commit: ClientCommit): ClientCommit => {
  const reads = coarsenCommitReads(commit.reads);
  return reads === commit.reads ? commit : { ...commit, reads };
};

/**
 * Returns a commit's reads compacted without loss, each dependency group
 * against the document `observedDocument` says its reads observed
 * (`compactDependencyGroup()`), in order of scope, document, shallow before
 * recursive, and path.
 */
export const compactCommitReads = <
  Read extends ConfirmedCommitRead | PendingCommitRead,
>(
  reads: Read[],
  // The document a dependency group's reads observed, where it is known.
  observedDocument: (read: Read) => EntityDocument | undefined = () =>
    undefined,
): Read[] => {
  const grouped = new Map<string, Read[]>();
  for (const candidate of reads) {
    // The dependency key carries every admission-relevant field — seq for
    // confirmed reads, the layer set AND basisSeq for pending reads — so
    // reads with divergent bases never merge: ancestor-path compaction
    // within a group may drop a descendant read, and a surviving ancestor
    // must not claim a higher basis than the dropped read declared.
    const dependencyKey = commitReadDependencyKey(candidate);
    const group = grouped.get(dependencyKey);
    if (group === undefined) {
      grouped.set(dependencyKey, [candidate]);
    } else {
      group.push(candidate);
    }
  }

  const compacted: Read[] = [];
  for (const group of grouped.values()) {
    compactDependencyGroup(group, observedDocument(group[0]), compacted);
  }

  return compacted.toSorted((left, right) => {
    const leftScope = normalizeCellScope(left.scope);
    const rightScope = normalizeCellScope(right.scope);
    if (leftScope !== rightScope) {
      return leftScope < rightScope ? -1 : 1;
    }

    if (left.id !== right.id) {
      return left.id < right.id ? -1 : 1;
    }

    if (left.nonRecursive !== right.nonRecursive) {
      return left.nonRecursive === true ? -1 : 1;
    }

    return comparePath(left.path, right.path);
  });
};

const toCommitReadPath = (
  path: readonly (string | number)[],
): DocumentPath => toDocumentPath(path.map(String));

// Wire-compat downgrade for servers that do not advertise the
// `pendingReadStacks` hello flag: collapse every array dependency set —
// including those inside batched scheduler observations — to its
// top-of-stack element (the highest localSeq, i.e. the staleness basis).
// The lower-layer dependency check is lost against such servers by design
// (CT-1872 1c stays open there). pushCommit compensates by HOLDING the send
// until every omitted lower dependency settles — without the hold, the old
// server could durably accept a commit the client cascade-rejects (a
// split-brain: caller sees ConflictError for a write that landed).
const scalarizeLocalSeq = (localSeq: number | number[]): number =>
  Array.isArray(localSeq) ? maxOf(localSeq) : localSeq;

/**
 * Whether `connection` is up and advertises `markedSplicesV1` on the
 * handshake it is up on. While it is down or reconnecting the flags it holds
 * are the last connection's, and the server the next one reaches may not
 * advertise the mark.
 */
const advertisesMarkedSplices = (
  connection: SessionConnection | undefined,
): boolean =>
  connection?.connectionState === "connected" &&
  connection.serverFlags?.markedSplicesV1 === true;

const scalarizePendingReadStacks = (commit: ClientCommit): ClientCommit => {
  const hasStack = (reads: { localSeq: number | number[] }[]): boolean =>
    reads.some((read) => Array.isArray(read.localSeq));
  const scalarizeReads = <Read extends { localSeq: number | number[] }>(
    reads: Read[],
  ): Read[] =>
    reads.map((read) =>
      Array.isArray(read.localSeq)
        ? { ...read, localSeq: scalarizeLocalSeq(read.localSeq) }
        : read
    );
  if (!hasStack(commit.reads.pending)) {
    return commit;
  }
  return {
    ...commit,
    reads: {
      confirmed: commit.reads.confirmed,
      pending: scalarizeReads(commit.reads.pending),
    },
  };
};

/**
 * What `selectorSchemaForLink()` returned for each deep-frozen reader schema,
 * by that schema's interned instance.
 */
const selectorSchemasForLinks = new WeakMap<object, JSONSchema>();

/**
 * The selector schema a link target is asked for. Where the reader's schema
 * takes a handle at the link (`asCell` at its root, or at the root of an
 * `anyOf`/`oneOf` branch), the outermost handle boundary comes off, so the
 * selector describes the document's value the way the handle's reads do and
 * the serving replica holds the document as a value it keeps current rather
 * than as a reference it delivered once. Inner boundaries stay, as they do
 * on the handle's own schema, and a schema that takes no handle is asked for
 * as it is.
 *
 * A deep-frozen schema gets the interned result, the same one on every call
 * and for every schema equal to it: each sync of a link's target normalizes a
 * selector over the result, which interns it, and a schema built per sync
 * would be hashed whole per sync. A schema that is not deep-frozen gets a
 * schema of its own each time and is left as it was.
 */
export function selectorSchemaForLink(
  schema: JSONSchema | undefined,
): JSONSchema | false {
  if (!isObjectOrArray(schema)) return schema ?? false;
  if (!isDeepFrozen(schema)) return withoutOuterHandles(schema);
  const interned = internSchema(schema);
  let remembered = selectorSchemasForLinks.get(interned);
  if (remembered === undefined) {
    const selected = withoutOuterHandles(interned);
    remembered = selected === false ? false : internSchema(selected);
    selectorSchemasForLinks.set(interned, remembered);
  }
  return remembered;
}

/** Whether `schema`'s outermost handle is a write-only one. */
function isWriteOnlyHandle(schema: JSONSchema): boolean {
  return isObjectOrArray(schema) &&
    ContextualFlowControl.getAsCellKind(
        ContextualFlowControl.getAsCellValues(schema).at(0),
      ) === "writeonly";
}

/**
 * Helper for `selectorSchemaForLink()`, which returns `schema` rebuilt
 * without its outermost handle boundary, at its root and at the root of each
 * `anyOf`/`oneOf` branch.
 *
 * A write-only handle reads nothing, so it asks for nothing of the target but
 * the document: a write through the handle needs the document it lands in,
 * and nothing that document links to. At the root that is `false`, the
 * selector of a document under no schema. A union branch that is one is left
 * out, and a union left with no branch is `false` as well.
 */
function withoutOuterHandles(schema: JSONSchemaObj): JSONSchemaObj | false {
  if (isWriteOnlyHandle(schema)) return false;
  const unwrapped = unwrapOuterHandle(schema);
  let emptied = false;
  const branches = (key: "anyOf" | "oneOf"): Partial<JSONSchemaObj> => {
    const list = unwrapped[key];
    if (!Array.isArray(list)) return {};
    const read = list.filter((branch) => !isWriteOnlyHandle(branch));
    if (read.length === 0 && list.length > 0) emptied = true;
    return {
      [key]: read.map((branch) =>
        isObjectOrArray(branch) ? unwrapOuterHandle(branch) : branch
      ),
    };
  };
  const rebuilt = { ...unwrapped, ...branches("anyOf"), ...branches("oneOf") };
  return emptied ? false : rebuilt;
}

/** `schema` with its outermost `asCell` boundary removed, if it has one. */
function unwrapOuterHandle(schema: JSONSchemaObj): JSONSchemaObj {
  if (schema.asCell === undefined) return schema;
  const { asCell: _asCell, ...inner } = schema;
  const values = ContextualFlowControl.getAsCellValues(schema);
  return values.length > 1 ? { ...inner, asCell: values.slice(1) } : inner;
}

/**
 * How many microtask turns `crossSpaceSettled()` and `synced()` wait, once
 * the cross-space promises are all settled, before taking the set as empty.
 * Work that joins the set within those turns keeps them waiting.
 *
 * Nothing signals that no more follow-up work is coming. A reaction to settling
 * work can track follow-up work a few promise hops later, and a waiter released
 * the instant the set empties lets a caller that awaits `synced()` once read
 * before that follow-up lands. Eight turns hold through a reaction that tracks
 * its follow-up as late as six or seven hops after the work settles: a margin
 * over the four or five hops that waiting on a `Promise.all()` over the set
 * holds through, and over the `.then()` hops of a reaction that chains a step
 * or two before it tracks.
 *
 * This is a partial fix. It covers only follow-up work that a promise reaction
 * tracks within those turns. Follow-up work that goes through the scheduler is
 * not covered: a load lands, the scheduler, which wakes and yields on
 * macrotasks, runs an action later, and that action tracks new loads, past
 * where any count of microtasks reaches. So a caller that awaits `synced()` or
 * `crossSpaceSettled()` once can resume before the work a load set off has
 * run. `Cell.pull()` covers that case by looping, the barrier then the
 * scheduler's idle, until both stay quiet; the other callers do not. The call
 * sites in this runtime that track follow-up work chain it into the work they
 * track, so the count guards against a reaction that does not.
 *
 * TODO(danfuzz): Replace the count with a structural barrier: every
 * `trackUntilSettled()` call tracks its whole follow-up chain, and the
 * scheduler's pending work joins the barrier, so that waiters are released
 * once both the set and the scheduler are quiet.
 */
const CROSS_SPACE_SETTLE_TURNS = 8;

export class StorageManager implements IStorageManager {
  readonly id: string;
  readonly as: Signer;

  /**
   * The one authenticated session identity, shared by every space opened during
   * a manager lifecycle. `close()` invalidates those server sessions, so a
   * later sequential `Runtime` reusing this manager must start a fresh identity
   * rather than attempting to resurrect an invalidated token.
   */
  #sessionId: string;

  #settings: IRemoteStorageProviderSettings;
  #providers = new Map<MemorySpace, Provider>();

  /**
   * The kind each space declares, as {@link spaceKind} read it in a session
   * of its own, for a space whose provider's session opened before the space
   * had history. A space with history keeps its kind, so an entry never goes
   * stale.
   */
  #spaceKindsReadAfresh = new Map<
    MemorySpace,
    MemoryV2Client.DeclaredSpaceKind
  >();
  #clientUpdateError: Error | undefined;
  #clientUpdateStatus: ClientUpdateRequired | undefined;
  #clientUpdateObservers = new Set<(status: ClientUpdateRequired) => void>();
  #spaceAccessErrors = new Map<MemorySpace, Error>();
  #spaceAccessObservers = new Set<(space: MemorySpace, error: Error) => void>();
  #spaceAccessChangeObservers = new Set<(space: MemorySpace) => void>();
  #spaceAnswerObservers = new Set<(space: MemorySpace) => void>();
  #spaceSessionReplacedObservers = new Set<(space: MemorySpace) => void>();
  #spaceSessionErrorObservers = new Set<
    (space: MemorySpace, error: Error) => void
  >();
  #connectionRestoredObservers = new Set<() => void>();
  #subscription = SubscriptionManager.create();
  #crossSpacePromises = new Set<Promise<void>>();

  /**
   * The callers of `crossSpaceSettled()` and `synced()` waiting for
   * `#crossSpacePromises` to empty, which `#releaseCrossSpaceWaiters()`
   * releases together.
   */
  #crossSpaceWaiters: (() => void)[] = [];

  /**
   * How many promises have joined `#crossSpacePromises`, so that a check
   * that the set has stayed empty can tell an emptying it began after from
   * one that came later.
   */
  #crossSpaceAdditions = 0;

  /** The store read-throughs installed per space (see
   * IStorageManager.installStoreReadThrough); a provider resolves its
   * replica's through this map, so a replica built after the install and
   * a replacement replica both see it. */
  readonly #storeReadThroughs = new Map<MemorySpace, StoreReadThrough>();

  /** The crossing loads kicked, by the target's space, the rest of the
   * target, and selector (see `#loadCrossings`): one kick per manager, in
   * flight or landed. */
  readonly #crossingKicks = new Map<MemorySpace, Map<string, Set<string>>>();

  /** The crossing loads in flight, by their pending-load key: the address
   * each names (IStorageManager.pendingCrossingLoadAddresses) and how many
   * loads of it — one per selector — have yet to settle. */
  readonly #pendingCrossingLoads = new Map<string, {
    address: { space: MemorySpace; scope: CellScope; id: URI };
    count: number;
  }>();

  /**
   * Schema-registry retention lease: held for the manager's open lifetime,
   * released on close (idempotent), re-acquired when a closed manager is reused
   * through `open()`. Last lease out clears the realm's registry — the
   * session-lifetime retention contract in `schema-registry.ts`.
   */
  #schemaRegistryLease?: () => void;

  /**
   * Docs already offered a link-target pull via `shouldPullDoc()`. One entry
   * per (space, scope, id), kept until the replica drops the doc, the kicked
   * sync rejects, or the manager releases the space: the first pull registers
   * a server-side watch that keeps the doc flowing afterwards, so a second kick
   * is never needed — and never re-kicking is what keeps reads of genuinely
   * absent targets (dangling links, deleted docs) from churning the cross-space
   * convergence loop on every read.
   */
  #docPullKicks = new Set<string>();

  /**
   * The token `holdDocument()` handed out for each document, by the
   * document's pull-kick key, held weakly: a document whose token has been
   * collected is held by nothing. Each release pass forgets the collected
   * ones, and the collection of a document's current token, once a pass
   * asked to follow up has found it live, asks for a pass
   * (`#holdCollected()`).
   */
  readonly #documentHolds = new Map<string, DocumentHold>();

  /** Where each token `holdDocument()` hands out is registered, so that its
   * collection can ask for a release pass (`subscribeHoldsCollected()`). */
  readonly #holdRegistry: HoldRegistry<RegisteredHold>;

  /** See `subscribeHoldsCollected()`. */
  readonly #holdsCollectedObservers = new Set<() => void>();

  /** See `addDocumentReader()`. */
  readonly #documentReaders = new Set<
    (address: StoredDocumentAddress) => boolean
  >();

  /** See `droppedDocuments()`. */
  #droppedDocuments = 0;

  /** The release pass last begun; each begins once the one before ends. */
  #releasePass: Promise<boolean> = Promise.resolve(false);

  readonly #documentsDroppedObservers = new Set<
    (space: MemorySpace, addresses: readonly LocalDocAddress[]) => void
  >();

  /** Observers of `subscribeSpacesReleased()`. */
  readonly #spacesReleasedObservers = new Set<(space: MemorySpace) => void>();

  /**
   * The spaces opened since the release pass under way began, which that
   * pass leaves open (`#releaseUnusedSpaces()`).
   */
  readonly #openedDuringPass = new Set<MemorySpace>();

  /**
   * The closing of each released space's session, which a session opened in
   * the space again waits for, so that the two never overlap.
   */
  readonly #releasingSessions = new Map<MemorySpace, Promise<void>>();

  /**
   * The provider of each space in `#releasingSessions`, which closing this
   * manager destroys at once, so that the close does not wait for a server
   * to answer the release's removal of watches.
   */
  readonly #releasingProviders = new Map<MemorySpace, Provider>();

  /**
   * The session each released space left, which the next session opened
   * there resumes: the server keeps a closed session resumable for a while,
   * and refuses to open its id again without its token.
   */
  readonly #releasedSessions = new Map<MemorySpace, ReleasedSession>();

  /**
   * Immutable documents whose linked targets this manager has already pulled, keyed by a
   * hash of the URI, schema, path, space, and scope. Per manager rather than
   * per process: a hit skips the pull, and a manager that inherited another
   * manager's hit would leave its own replica without those documents.
   */
  #dataURISyncs = new BoundedKeyMap<string, Promise<void>>(
    DATA_URI_SYNC_CACHE_MAX,
  );

  /**
   * What a legacy data URI is worth knowing per sync, by the URI: the hash of the id
   * and the value it decodes to. An immutable document can be synced under
   * each schema its node reads through and again on every pre-sync wave, and
   * hashing and decoding tens of kilobytes of URI on each would cost more than
   * the sync. An entry weighs its URI, which it keeps alive as its key, and
   * the value decoded from it, taken as the payload's bytes several times
   * over. Native snapshots bypass this decoded-value cache; a URI too large for a share of the budget is not kept at all.
   */
  #dataUriMemo = new LRUCache<string, { idHash: string; value: unknown }>({
    capacity: DATA_URI_SYNC_CACHE_MAX,
    weigh: (id) => dataUriMemoWeight(id),
    maxWeight: DATA_URI_MEMO_MAX_WEIGHT,
  });

  /**
   * In-flight commits, registered synchronously by the transaction layer at
   * `commit()` entry (see `IStorageManager.trackPendingCommit()`). This is the
   * write-durability barrier: distinct from `#crossSpacePromises`, which also
   * carries cross-space _read_ work (link-target loads) and so must not gate
   * questions of whether there are unconfirmed writes.
   */
  #pendingCommits = new Map<Promise<unknown>, {
    id: number;
    startedAt: number;
    context?: () => PendingCommitContext;
  }>();

  #nextPendingCommitId = 1;

  /**
   * Multi-space commits still handing their later spaces' writes to those
   * spaces' replicas (`IStorageManager.trackMultiSpaceCommitApplying()`).
   */
  #multiSpaceCommitsApplying = new Set<Promise<void>>();

  #pendingCommitsSubscribers = new Set<(pending: boolean) => void>();
  #sessionFactory: SessionFactory;

  /** What `setSharedMemoryConnection()` last declared. */
  #sharedMemoryConnection = false;

  /**
   * The naming mode `setInstanceNames()` declared, or `undefined` while none
   * is, when the manager's sessions run this build's default.
   */
  #instanceNames: boolean | undefined;

  /**
   * Whether `setSyncCidReferences()` declared that this manager's sessions
   * take schema documents by reference, or `undefined` while nothing has,
   * when they take every body.
   */
  #syncCidReferences: boolean | undefined;

  #localSessionDocuments: boolean | undefined;
  #eventAppendQueueStore?: EventAppendQueueStore;
  #eventAppendPacing?: EventAppendPacing | false;

  /** Phase 5: the serving manager's home space (Options.servingHomeSpace). */
  #servingHomeSpace?: MemorySpace;

  /** The read authority probe foreign scoped reads resolve their actor's
   * grant with (Options.foreignScopedReadGrant,
   * `installForeignScopedReadGrant`). */
  #foreignScopedReadGrant?: ForeignScopedReadGrant;

  /** The read ceiling every session this manager opens declares
   * (`setSessionReadCeiling`); undefined on a manager whose sessions read
   * unbounded. */
  #sessionReadCeiling?: SessionReadCeiling;
  #branches: Readonly<Record<string, BranchName>>;
  #forkBranch: BranchName | undefined;

  /** Resume options for a space's manager-wide session that
   * `#createInitializedSession` detached ahead of a bootstrap that then
   * failed (a refused genesis, a lost route). The memory server keeps a
   * detached session resumable by its token for a TTL, so the next attempt
   * must present that token or be refused with "resume token is no longer
   * valid" — a wedge that hid the real error until the manager closed.
   * Recorded as soon as the manager-wide session is mounted (every later
   * throw leaves it detached), deleted the moment a session is handed to
   * the provider, and cleared by close(), which rotates the session id
   * the entry names. Scoped to the route generation it was minted under:
   * a token belongs to one host, and a replay after a route replacement
   * must not present the old host's token to the new one. */
  #detachedSessionResumes = new Map<
    MemorySpace,
    { options: MemoryV2Client.MountOptions; routeGeneration: number }
  >();

  /** Seed map from Options — fixed for the manager's lifetime. */
  #seedHosts: Record<string, string>;

  /** Late-bound host hints; see registerSpaceHost. */
  #dynamicHosts = new Map<string, string>();

  /** Base URL the default storage route is resolved from, held as text so a
   *  caller mutating their URL object cannot move the route. */
  #memoryHost: string;

  /** WebSocket storage endpoint used by an unseeded, unhinted space; read it
   *  through #resolveDefaultStorageRoute(). */
  #defaultStorageRoute?: string;

  /** Whether #defaultStorageRoute holds the result of a resolution attempt.
   *  Separate from the value, which is undefined when resolution failed. */
  #defaultStorageRouteResolved = false;

  /** Late-bound marker sink (the Runtime's telemetry bus); see setTelemetry. */
  #telemetry?: TelemetrySink;

  /**
   * In-flight document loads keyed `space/scope_key/id` (the scheduler's
   * `entityKey` format — one entry per scope _instance_, `key-vocabulary.md` §1
   * site 7: two instances of one doc are two loads, and collapsing them would
   * make one waiter observe another's failure). Keys are _built_ with
   * `entityKey()` so the strings cross-match the scheduler's
   * (`collectPendingLoadParkKeys()` correlates the two maps); both sides
   * resolve against this manager's own session identity. Refcounted: concurrent
   * `syncCell()` calls for the same document share one entry. Waiters resolve
   * when the count returns to zero — whether the load produced a value or found
   * the document absent. A prefetch's failure (see `#registerPendingLoad()`)
   * is kept apart from `failure`, which is what the waiters see.
   */
  #pendingLoads = new Map<string, {
    count: number;
    generation: number;
    address: {
      space: MemorySpace;
      scope: CellScope;
      id: URI;
      scopeKey?: ScopeKey;
    };
    failure: unknown;
    prefetchFailure: unknown;
    waiters: Set<(failure: unknown) => void>;
  }>();

  /**
   * The next pending-load generation. A positive recovery signal is
   * key-specific: successful settlement of a new generation for one doc names
   * that doc's stable failed boundary. Only a durable checkpoint carrying the
   * same boundary wakes, so unrelated loads remain inert. The boundary is
   * stable across manager recreation; the replacement epoch remains unique.
   */
  #nextPendingLoadGeneration = 1;

  readonly #loadRecoveryIdentity = crypto.randomUUID();
  #loadRecoveryObserver:
    | ((recovery: {
      failedEpoch: string;
      recoveryEpoch: string;
    }) => void)
    | undefined = undefined;

  /**
   * Sync failures already logged, keyed by (space, error identity). A denied
   * space repeats the identical failure for every doc pulled from it; one line
   * per distinct failure keeps the surfacing readable. Bounded: at the cap the
   * set resets, trading a repeated line for an unbounded set.
   */
  #loggedSyncFailures = new Set<string>();

  /**
   * The syncer a test supplies in place of the CFC schema document sync;
   * `undefined` means the manager's own.
   */
  #cfcSchemaDocumentSyncer: CfcSchemaDocumentSyncer | undefined = undefined;

  /**
   * Attach the runtime's telemetry bus so replicas can emit the
   * `storage.push/pull.*` markers. Late-bound and optional: the manager is
   * constructed before (and independently of) the Runtime, and providers read
   * it through a getter so spaces opened earlier still pick it up.
   */
  setTelemetry(telemetry: TelemetrySink): void {
    this.#telemetry = telemetry;
  }

  /** Changes memory-message compression for live and later remote sessions. */
  async setMessageCompressionEnabled(enabled: boolean): Promise<void> {
    await this.#sessionFactory.setMessageCompressionEnabled?.(enabled);
  }

  /** @inheritDoc */
  async addDelegationChain(chain: readonly Uint8Array[]): Promise<void> {
    if (this.#sessionFactory.addDelegationChain === undefined) {
      throw new Error("This storage manager's sessions present no proof chain");
    }
    await this.#sessionFactory.addDelegationChain(chain);
    // A session already open on the chain's space was opened without it,
    // and acts under the key's own grant until it opens again; it is
    // reopened now, so the chain reaches it rather than the next open.
    const space = (await decodeDelegation(chain[0])).payload.sub;
    if (space === null) return;
    await this.#providers.get(space as MemorySpace)?.restoreSession();
  }

  /** @inheritDoc */
  delegationChainFor(space: MemorySpace): readonly Uint8Array[] | undefined {
    return this.#sessionFactory.delegationChainFor?.(space, this.as.did());
  }

  protected constructor(
    options: Options,
    sessionFactory: SessionFactory,
  ) {
    this.id = options.id ?? crypto.randomUUID();
    this.#sessionId = this.id;
    this.#schemaRegistryLease = acquireSchemaRegistryLease();
    this.as = options.as;
    this.#settings = options.settings ?? {};
    this.#sessionFactory = sessionFactory;
    // ONE store per manager (verdict blocker, 2026-08-12 / LT9): the
    // store must outlive any single SpaceReplica, or a provisional-replica
    // replacement hands the new queue a FRESH private store and the old
    // queue's undischarged user intents vanish in-process. That is the
    // one persistence class the queue has (process-lifetime; LT9
    // re-ruled 2026-08-15 — see event-append-queue.ts).
    this.#eventAppendQueueStore = options.eventAppendQueueStore ??
      memoryEventAppendQueueStore();
    this.#eventAppendPacing = options.eventAppendPacing;
    this.#servingHomeSpace = options.servingHomeSpace;
    this.#branches = { ...options.branches };
    this.#forkBranch = options.forkBranch;
    this.#foreignScopedReadGrant = options.foreignScopedReadGrant;
    this.#holdRegistry = (options.createHoldRegistry ??
      ((cleanup) => new FinalizationRegistry(cleanup)))(
        (held: RegisteredHold) => this.#holdCollected(held),
      );
    // Snapshot + freeze: the resolver snapshotted its own copy at
    // open(), so refusal logic must see the same fixed facts — a
    // caller mutating their map object must not desynchronize them.
    this.#seedHosts = Object.freeze({ ...(options.spaceHostMap ?? {}) });
    this.#memoryHost = String(options.memoryHost);
    // The memory server says when a space that refused this principal would
    // admit it. The notice is a hint, so it starts an ordinary retry, whose
    // admission the server decides again.
    sessionFactory.subscribeAdmissible?.((space, principal) => {
      if (principal !== this.as.did()) return;
      this.retrySpaceAccess(space).catch((error) =>
        logger.warn("admission-notice-retry", () => [
          `space ${space}: the retry a \`session/admissible\` started failed:`,
          error,
        ])
      );
    });
    sessionFactory.subscribeReconnected?.(() => {
      for (const observer of [...this.#connectionRestoredObservers]) {
        try {
          observer();
        } catch (cause) {
          console.error("connection-restored subscriber threw:", cause);
        }
      }
    });
  }

  /**
   * The CFC schema document syncer a test may supply, the pending-load
   * registration step, and the linked-cell sync collector, which a test
   * drives directly, the observers of `subscribeHoldsCollected()`, and the
   * replica `open()` opens for a space.
   */
  get accessForTestingOnly(): {
    set cfcSchemaDocumentSyncer(value: CfcSchemaDocumentSyncer | undefined);
    readonly holdsCollectedObservers: Set<() => void>;
    registerPendingLoad(address: {
      space: MemorySpace;
      scope: CellScope;
      id: URI;
      scopeKey?: ScopeKey;
    }): (failure?: unknown) => void;
    collectLinkedCellSyncs(
      value: unknown,
      base: NormalizedLink,
      schema: JSONSchema | undefined,
      promises: Promise<unknown>[],
      seen: Set<unknown>,
    ): void;
    openReplica(space: MemorySpace): SpaceReplica;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      set cfcSchemaDocumentSyncer(value: CfcSchemaDocumentSyncer | undefined) {
        outerThis.#cfcSchemaDocumentSyncer = value;
      },
      holdsCollectedObservers: this.#holdsCollectedObservers,
      registerPendingLoad: (address) => this.#registerPendingLoad(address),
      collectLinkedCellSyncs: (value, base, schema, promises, seen) =>
        this.#collectLinkedCellSyncs(
          value,
          base,
          schema,
          promises,
          seen,
          undefined,
        ),
      openReplica: (space) => this.#openProvider(space).replica,
    };
  }

  /**
   * Observer of a pending load's recovery, called with the failed and the
   * recovering epochs; the space server sets one while it serves.
   */
  get loadRecoveryObserver():
    | ((recovery: { failedEpoch: string; recoveryEpoch: string }) => void)
    | undefined {
    return this.#loadRecoveryObserver;
  }

  set loadRecoveryObserver(
    value:
      | ((recovery: { failedEpoch: string; recoveryEpoch: string }) => void)
      | undefined,
  ) {
    this.#loadRecoveryObserver = value;
  }

  /**
   * The WebSocket storage endpoint an unseeded, unhinted space opens against,
   * resolved from the memory host on the first read and kept from then on.
   * registerSpaceHost() is its only reader. A failed resolution is kept as
   * well: a custom session factory may use a non-network memoryHost
   * placeholder, and such a manager has no default route.
   */
  #resolveDefaultStorageRoute(): string | undefined {
    if (!this.#defaultStorageRouteResolved) {
      this.#defaultStorageRouteResolved = true;
      try {
        const resolveDefault = createStorageAddressResolver(
          new URL(this.#memoryHost),
        );
        this.#defaultStorageRoute = toWebSocketAddress(
          resolveDefault("did:key:route-comparison" as MemorySpace),
        ).toString();
      } catch {
        // The route stays undefined; the flag above stops the retry.
      }
    }
    return this.#defaultStorageRoute;
  }

  /**
   * Records a runtime-learned HTTP or HTTPS origin for a space (e.g. from
   * the home-space site table). Returns true when the hint is accepted or
   * confirms a configured or previously accepted route. Refusals:
   *
   * - The seed map wins: a seeded space cannot be re-pointed.
   * - The first accepted late hint remains in effect.
   * - A provider opened through the default route is provisional until its
   *   session accepts a stateful operation. Its first accepted hint replaces
   *   that route and replays its reads.
   * - A different-host hint cannot replace a route after a stateful operation
   *   is issued.
   *
   * Idempotent when the hint matches what is already in effect. The verdict is
   * that of {@link registerSpaceHostDetailed}, which is the method a subclass
   * overrides.
   */
  registerSpaceHost(space: MemorySpace, host: string): boolean {
    return this.registerSpaceHostDetailed(space, host).accepted;
  }

  /**
   * Records a host hint under the rules of {@link registerSpaceHost}, and
   * names the rule behind a refusal. A seed or an accepted hint for another
   * host is refused as `known-different-host`, with that host. A hint for a
   * provider that issued a stateful operation through the default route is
   * refused as `default-route-in-use`, and no route is recorded for the space.
   */
  registerSpaceHostDetailed(
    space: MemorySpace,
    host: string,
  ): SpaceHostRegistration {
    let route: URL;
    try {
      route = normalizeSpaceHost(host);
    } catch (cause) {
      // `normalizeSpaceHost()` throws only a `SpaceHostValidationError`.
      throw new Error(
        `Invalid host for space ${space}`,
        { cause },
      );
    }
    const normalized = route.toString();
    const seeded = this.#seedHosts[space];
    const existing = seeded !== undefined
      ? new URL(seeded).toString()
      : this.#dynamicHosts.get(space);
    if (existing !== undefined) {
      return existing === normalized ? { accepted: true } : {
        accepted: false,
        reason: "known-different-host",
        existingHost: existing,
      };
    }
    const provider = this.#providers.get(space);
    const replacesDefaultRoute = provider !== undefined &&
      this.#resolveDefaultStorageRoute() !==
        toWebSocketAddress(storageAddressForHost(normalized)).toString();
    if (replacesDefaultRoute && !provider.canReplaceProvisionalReplica()) {
      return { accepted: false, reason: "default-route-in-use" };
    }
    this.#dynamicHosts.set(space, normalized);
    if (replacesDefaultRoute) {
      this.trackUntilSettled(provider.replaceProvisionalReplica());
    }
    return { accepted: true };
  }

  /** Opens through admission unless this manager already requires an update. */
  async #createSession(
    ...args: Parameters<SessionFactory["create"]>
  ): Promise<OpenedSpaceSession> {
    if (this.#clientUpdateError !== undefined) throw this.#clientUpdateError;
    const signal = args[3];
    const noteFailure = (error: Error): void => {
      if (signal?.aborted !== true) this.#noteClientUpdateRequired(error);
    };
    try {
      const opened = await this.#sessionFactory.create(...args);
      opened.session.subscribeTermination(noteFailure);
      return opened;
    } catch (error) {
      if (error instanceof Error) noteFailure(error);
      throw error;
    }
  }

  /**
   * Creates a space and returns its DID. See `IStorageManager.createSpace`.
   *
   * The space's key pair is generated here from random data. It opens one
   * session, as the space, through the same route every later session for
   * the DID takes, and signs one commit: `acl` as the space's access-control
   * document, `genesis.root` as its reserved root pattern when one is given
   * (computed from the space's DID when it is a function), and
   * `genesis.spaceKind` as its declared kind when one is given. The session
   * declares the same root and kind, which the server holds the commit to.
   * The commit reads the document at sequence zero, so it lands only on a
   * space with no history. The memory client resubmits the identical commit
   * after a lost connection until the server confirms or refuses it, and a
   * commit that fails is checked once by opening the space as this manager:
   * a space with history at the DID is the one this call created. The key
   * is held by nothing but this call, and is dropped when the call returns;
   * on a shared connection its authentication is released too, since a router
   * counts each principal a connection holds against the connection.
   *
   * Under Mode A the ACL this commit writes need not name the space's own
   * key, so the server revokes the creating session once the commit lands,
   * and the `session.close` that follows is answered with a denial for a
   * session that no longer exists. That denial is expected and ignored.
   */
  async createSpace(
    acl: ACL,
    genesis: {
      root?: GenesisRoot | ((space: MemorySpace) => GenesisRoot);
      spaceKind?: string;
    } = {},
  ): Promise<MemorySpace> {
    return await this.#createSpaceAs(
      await Identity.generate(),
      () => acl,
      genesis,
    );
  }

  /** @inheritDoc */
  async createSelfOwnedSpace(
    options: {
      grants?: ACL;
      delegateTo: DIDKey;
      root?: GenesisRoot | ((space: MemorySpace) => GenesisRoot);
      spaceKind?: string;
    },
  ): Promise<{ space: MemorySpace; delegation: Uint8Array }> {
    for (
      const [principal, capability] of Object.entries(options.grants ?? {})
    ) {
      if (capability === "OWNER") {
        throw new Error(
          `A space that owns itself grants OWNER to nobody else, and the ` +
            `grants make ${principal} one`,
        );
      }
    }
    const key = await Identity.generate();
    // The one thing the key signs besides its genesis commit, which names
    // it, so that the server refuses any other delegation the key's DID
    // appears to issue.
    const delegation = await issueDelegation(key, {
      aud: options.delegateTo,
      sub: key.did(),
      cmd: "/memory",
      pol: [],
    });
    // This manager holds the delegation from here on, so its own sessions
    // on the new space act under the space's grant, the one that confirms a
    // genesis whose answer was lost among them.
    await this.#sessionFactory.addDelegationChain?.([delegation.bytes]);
    const space = await this.#createSpaceAs(
      key,
      (space) => ({ ...options.grants, [space]: "OWNER" }),
      options,
      delegation.bytes,
    );
    return { space, delegation: delegation.bytes };
  }

  /**
   * Helper for `createSpace()` and `createSelfOwnedSpace()`: creates the
   * space `key` names, with `acl(space)` as its genesis access list,
   * `genesis` as its declarations, and `rootDelegation`, when given, as the
   * bytes of the space's root delegation, and returns the space's DID.
   */
  async #createSpaceAs(
    key: Identity,
    acl: (space: MemorySpace) => ACL,
    genesis: {
      root?: GenesisRoot | ((space: MemorySpace) => GenesisRoot);
      spaceKind?: string;
    },
    rootDelegation?: Uint8Array,
  ): Promise<MemorySpace> {
    const space = key.did() as MemorySpace;
    const { spaceKind } = genesis;
    const root = typeof genesis.root === "function"
      ? genesis.root(space)
      : genesis.root;
    const declarations = {
      ...(root === undefined ? {} : { genesisRoot: root }),
      ...(spaceKind === undefined ? {} : { spaceKind }),
    };
    const aclId = aclDocId(space);
    const { client, session } = await this.#createSession(
      space,
      key,
      { sessionId: crypto.randomUUID(), ...declarations },
    );
    try {
      if (root !== undefined && client.serverFlags?.genesisRoot !== true) {
        throw new Error("Host does not support genesis root reservations");
      }
      if (spaceKind !== undefined && client.serverFlags?.spaceKind !== true) {
        throw new Error("Host does not support declared space kinds");
      }
      // A space whose authority is a delegation is one nobody can open on
      // a host that admits no chain, so none is created there.
      if (
        rootDelegation !== undefined &&
        client.serverFlags?.sessionOpenProofs !== true
      ) {
        throw new Error(
          "Host does not admit a session.open proof chain, so a space that " +
            "owns itself could not be opened",
        );
      }
      const commit = session.transact({
        ...declarations,
        ...(rootDelegation === undefined
          ? {}
          : { rootDelegation: new FabricBytes(rootDelegation) }),
        localSeq: 1,
        reads: {
          confirmed: [{ id: aclId, path: toDocumentPath([]), seq: 0 }],
          pending: [],
        },
        operations: [{
          op: "set",
          id: aclId,
          value: { value: { ...acl(space) } },
        }],
      });
      this.trackPendingCommit(commit);
      try {
        await commit;
      } catch (error) {
        // The commit can land while its answer is lost and its session, as
        // the space's key, is then refused on reconnecting. A space with
        // history at this DID is this one, since only its key could make
        // its genesis.
        if (!(await this.#hasHistory(space))) throw error;
      }
    } finally {
      try {
        await client.close();
      } finally {
        // Best effort: the space exists once its genesis commits. If the
        // release fails, the key keeps one of the shared connection's
        // principal places until the connection ends.
        await client.releasePrincipal?.(space).catch((error) =>
          logger.warn("create-space-release", () => [
            `space ${space}: releasing its key failed:`,
            error,
          ])
        );
      }
    }
    return space;
  }

  /**
   * Whether `space` has history, as a session this manager opens on it now
   * finds it. A refusal that its stored access list decided, which carries the
   * list's `aclRevision`, is history too, since a space's genesis is what
   * writes the first list. Any other failure to open it is taken for none.
   */
  async #hasHistory(space: MemorySpace): Promise<boolean> {
    let opened: OpenedSpaceSession;
    try {
      opened = await this.#createSession(space, this.as, {
        sessionId: crypto.randomUUID(),
        ...this.#sessionDescriptorFields(space),
      });
    } catch (error) {
      return error instanceof Error &&
        authorizationMarkersOf(error).aclRevision !== undefined;
    }
    try {
      return opened.session.serverSeq > 0;
    } finally {
      await opened.client.close();
    }
  }

  /**
   * The delegated READ binding a SERVING manager's ordinary session
   * mounts carry (OW31, READ side RULED 2026-08-19): `actingAs:
   * "space-owner"` asks the memory server to resolve the session's
   * READ-class capability as the space's ACL OWNER — the user whose
   * space it is — admitted only for the delegating-class process
   * identity (the flag-gated list). Only serving managers
   * (`servingHomeSpace` set) send it; clients and the toolshed's own
   * non-serving runtimes never do, and the fresh-space BOOTSTRAP
   * session (which signs as the SPACE identity, an implicit owner)
   * never does either. Nor does a session in a space `spaceHostMap` seeds:
   * that host is not this deployment's memory server, which lists the
   * serving identity as delegating, so the session there is an ordinary
   * one signed by the manager's own key (pattern-imports, "Cross-host
   * references"; serving-loop.md §2, "A space at a host the launch names").
   */
  #servingActingAs(space: MemorySpace): { actingAs?: "space-owner" } {
    return this.#servingHomeSpace !== undefined &&
        this.#seedHosts[space] === undefined
      ? { actingAs: "space-owner" }
      : {};
  }

  /**
   * The descriptor fields every session this manager opens carries beyond
   * its id: the serving binding, the declared read ceiling, and the branch
   * `space` is opened on. One place,
   * so a reopen, a resume and a fresh mount all declare the same session.
   */
  #sessionDescriptorFields(space: MemorySpace): {
    actingAs?: "space-owner";
    readCeiling?: SessionReadCeiling;
    branch?: BranchName;
    forkBranch?: true;
  } {
    const listed = this.#branches[space];
    const branch = listed ?? this.#forkBranch;
    return {
      ...this.#servingActingAs(space),
      ...(this.#sessionReadCeiling !== undefined
        ? { readCeiling: this.#sessionReadCeiling }
        : {}),
      ...(branch !== undefined && branch !== DEFAULT_BRANCH ? { branch } : {}),
      ...(listed === undefined && this.#forkBranch !== undefined
        ? { forkBranch: true as const }
        : {}),
    };
  }

  /** @inheritDoc */
  setLocalSessionDocuments(enabled: boolean): void {
    if (
      this.#localSessionDocuments !== undefined &&
      this.#localSessionDocuments !== enabled
    ) {
      throw new Error("Session document policy is already configured");
    }
    this.#localSessionDocuments = enabled;
  }

  /** See `IStorageManager.setSharedMemoryConnection`. */
  setSharedMemoryConnection(enabled: boolean): void {
    if (enabled !== this.#sharedMemoryConnection && this.#providers.size > 0) {
      throw new Error(
        "setSharedMemoryConnection: a session is already open; changing " +
          "the choice now would leave the sessions on two topologies",
      );
    }
    this.#sharedMemoryConnection = enabled;
    this.#sessionFactory.setSharedConnections?.(enabled);
  }

  /** See `IStorageManager.setInstanceNames`. */
  setInstanceNames(enabled: boolean): void {
    if (this.#instanceNames !== undefined && this.#instanceNames !== enabled) {
      throw new Error(
        "setInstanceNames: this manager's runtimes already declared the " +
          "other naming mode; one manager's sessions cannot serve both",
      );
    }
    if (enabled !== this.namesInstances && this.#providers.size > 0) {
      throw new Error(
        "setInstanceNames: a session is already open; declaring the mode " +
          "now would leave that session declaring the other",
      );
    }
    this.#instanceNames = enabled;
    this.#sessionFactory.setInstanceNames?.(enabled);
  }

  /** See `IStorageManager.setSyncCidReferences`. */
  setSyncCidReferences(enabled: boolean): void {
    if (
      this.#syncCidReferences !== undefined &&
      this.#syncCidReferences !== enabled
    ) {
      throw new Error(
        "setSyncCidReferences: this manager's runtimes already declared the " +
          "other choice; one manager's connections cannot serve both",
      );
    }
    if (
      enabled !== (this.#syncCidReferences ?? false) && this.#providers.size > 0
    ) {
      throw new Error(
        "setSyncCidReferences: a session is already open; declaring the " +
          "choice now would leave that session's connection on the other",
      );
    }
    this.#syncCidReferences = enabled;
    this.#sessionFactory.setSyncCidReferences?.(enabled);
  }

  /** See `IStorageManager.setSessionReadCeiling`. */
  setSessionReadCeiling(ceiling: SessionReadCeiling): void {
    if (this.#providers.size > 0) {
      throw new Error(
        "setSessionReadCeiling: a session is already open; a ceiling " +
          "declared now would leave it reading unbounded",
      );
    }
    this.#sessionReadCeiling = ceiling;
  }

  /**
   * Whether the sessions this manager opens declare that their runtime names
   * instances: as `setInstanceNames()` declared, and while nothing has, as a
   * runtime of this build does by default (`namesInstancesByDefault()`).
   */
  get namesInstances(): boolean {
    return this.#instanceNames ?? namesInstancesByDefault();
  }

  /** The serving manager's HOME space (Options.servingHomeSpace) —
   * undefined on every client manager. Consumers use it to decide
   * whether a write target is FOREIGN to the serving loop (OW31 seat
   * S-A: the compile-cache writeback attaches its trigger's delegated
   * carriage only for foreign targets). */
  get servingHomeSpace(): MemorySpace | undefined {
    return this.#servingHomeSpace;
  }

  /**
   * The manager's own authenticated session identity (IStorageManager
   * contract): every provider session authenticates as `this.as` and mounts
   * with `#sessionId`, so this pair is exactly what the memory server
   * resolves this manager's scoped operations against.
   */
  scopeKeyIdentity(): ScopeKeyIdentity {
    return { principal: this.as.did(), sessionId: this.#sessionId };
  }

  async resolveEventAttention(
    space: MemorySpace,
    eventId: string,
    seq: number,
    sidecarId: string,
    action: "retry" | "dismiss",
  ): Promise<EventAttentionResolveResult> {
    const replica = this.open(space).replica;
    if (replica.resolveEventAttention === undefined) {
      throw new Error("storage replica does not support event attention");
    }
    return await replica.resolveEventAttention(eventId, seq, sidecarId, action);
  }

  /** @inheritDoc */
  async runPatternLifecycle(
    space: MemorySpace,
    verb: PatternLifecycleVerb,
    body: FabricPlainObject,
  ): Promise<FabricPlainObject> {
    const replica = this.open(space).replica;
    if (replica.runPatternLifecycle === undefined) {
      throw new Error("storage replica does not run pattern-lifecycle verbs");
    }
    return await replica.runPatternLifecycle(verb, body);
  }

  /** @inheritDoc */
  async administerInvites(
    space: MemorySpace,
    invite: MemoryV2Client.InviteAdministration,
  ): Promise<FabricValue> {
    const replica = this.open(space).replica;
    if (replica.administerInvites === undefined) {
      throw new Error("storage replica does not administer invitations");
    }
    return await replica.administerInvites(invite);
  }

  /** IStorageManager (server-execution v2 Phase 4): first-open observer
   * — the flag-ON client effects channel subscribes per space through
   * it. Assigned post-construction by the Runtime; undefined otherwise. */
  spaceOpenObserver?: (space: MemorySpace) => void;

  /** IStorageManager (Phase 4): the currently-open spaces, for the
   * effects channel's construction-time sweep. */
  openedSpaces(): MemorySpace[] {
    return [...this.#providers.keys()];
  }

  /** @inheritDoc */
  documentCovered(
    space: MemorySpace,
    id: URI,
    scope?: CellScope,
  ): boolean | undefined {
    return this.#providers.get(space)?.replica.hasLocalDocumentCoverage(
      id,
      scope,
    );
  }

  /**
   * IStorageManager — THE SESSION REMOUNT's trigger (see
   * SpaceReplica.#consumeOwedSessionRemount): an admitted commit touched
   * `space`'s ACL document, so a session this manager holds on that space
   * — revoked when an EARLIER ACL landed — may now re-open under a
   * different verdict. The executor host calls this for every registered
   * space server on every ACL-doc-touching admission on its own memory
   * server; `space` is usually NOT the caller's own, because the session
   * that starves is typically a CROSS-SPACE replica (a served dispatch's
   * argument link into the viewer's home space). A gated replica's grant
   * verdicts on the space's actors do not wait for this call: the replica
   * watches the list itself (SpaceReplica.#watchAccessList), so a change
   * committed on the space's owner in another process reaches it over the
   * session its reads go through.
   *
   * ALREADY-OPEN providers only. Opening one here would mount a session
   * for a space this manager has never read, turning an unrelated ACL
   * commit into a connection.
   */
  noteSpaceAclChanged(space: MemorySpace): void {
    this.#providers.get(space)?.noteAclChanged();
  }

  /** @inheritDoc */
  unreachableSpaces(): MemorySpace[] {
    return [...this.#providers.keys()].filter((space) =>
      MemoryV2Client.isFirstHandshakeFailure(this.spaceSessionError(space))
    );
  }

  /** @inheritDoc */
  async retrySpaceAccess(space: MemorySpace): Promise<void> {
    // Already-open providers only, as in `noteSpaceAclChanged()`: a space
    // this manager has never opened has no refusal to retry.
    const provider = this.#providers.get(space);
    const wasUnreachable = MemoryV2Client.isFirstHandshakeFailure(
      this.spaceSessionError(space),
    );
    try {
      await provider?.retryAccess(() =>
        this.#spaceAccessErrors.has(space) ||
        provider.authorizationError() !== undefined ||
        MemoryV2Client.isFirstHandshakeFailure(this.spaceSessionError(space))
      );
    } finally {
      // A space reached at last is news to whoever showed its failed loads,
      // and nothing else reports it: it was never refused, and its first
      // session is no reconnect. Reported even when a repeated load then
      // fails, since the space no longer counts as unreachable and no later
      // retry would report it. Two retries that start together while the
      // space is out of reach report it once each.
      if (wasUnreachable && this.spaceSessionError(space) === undefined) {
        this.#notifySpaceAccessChange(space);
      }
    }
  }

  /** Tells every access-change observer that `space`'s access changed. */
  #notifySpaceAccessChange(space: MemorySpace): void {
    for (const observer of [...this.#spaceAccessChangeObservers]) {
      try {
        observer(space);
      } catch (cause) {
        console.error("space-access-change subscriber threw:", cause);
      }
    }
  }

  isContentAddressedDocPersisted(space: MemorySpace, hash: string): boolean {
    // Already-open replicas only: creating a provider is a session-level
    // side effect no elision probe should carry. A space this manager has
    // not opened answers false, and false stages.
    return this.#providers.get(space)?.replica.isContentAddressedDocPersisted(
      hash,
    ) ??
      false;
  }

  /** @inheritDoc */
  installStoreReadThrough(space: MemorySpace, read: StoreReadThrough): void {
    this.#storeReadThroughs.set(space, read);
  }

  /** @inheritDoc */
  installForeignScopedReadGrant(grant: ForeignScopedReadGrant): void {
    this.#foreignScopedReadGrant = grant;
  }

  /** @inheritDoc */
  integrateStoreWrites(
    space: MemorySpace,
    writes: readonly { id: string; scopeKey: ScopeKey }[],
  ): number {
    // Already-open replicas only, like isContentAddressedDocPersisted: a
    // space this manager has not opened holds nothing to refresh.
    return this.#providers.get(space)?.replica.integrateStoreWrites(writes) ??
      0;
  }

  /** @inheritDoc */
  async serverFlags(
    space: MemorySpace,
  ): Promise<MemoryProtocolFlags | null | undefined> {
    return await this.#sessionFactory.serverFlags?.(space);
  }

  /** @inheritDoc */
  async redeemInvite(
    space: MemorySpace,
    invite: { inviteId: string; code: string },
  ): Promise<RedeemReceipt> {
    if (this.#sessionFactory.redeemInvite === undefined) {
      throw MemoryV2Client.spaceInviteRefusalError(
        "invite-service-unsupported",
        "This storage manager's sessions cannot carry an invitation",
      );
    }
    return await this.#sessionFactory.redeemInvite(space, invite, this.as);
  }

  /** @inheritDoc */
  async spaceKind(space: MemorySpace): Promise<string | undefined> {
    const declared = await this.#openProvider(space).declaredSpaceKind() ??
      this.#spaceKindsReadAfresh.get(space);
    if (declared !== undefined) return declared.kind;
    // The space's session opened before the space had any history, so it was
    // told nothing of the kind, and stays open without being told. A session
    // of its own, opened now, is told the kind as the space stands, and is
    // closed however the read ends.
    const { client, session } = await this.#createSession(
      space,
      this.as,
      {
        sessionId: crypto.randomUUID(),
        ...this.#sessionDescriptorFields(space),
      },
    );
    try {
      const afresh = session.declaredSpaceKind;
      if (afresh !== undefined) this.#spaceKindsReadAfresh.set(space, afresh);
      return afresh?.kind;
    } finally {
      await client.close();
    }
  }

  /** @inheritDoc */
  async spaceKeyStanding(
    space: MemorySpace,
  ): Promise<SpaceKeyStanding> {
    let opened: OpenedSpaceSession;
    try {
      // No binding or declaration: the open only asks, and creates nothing.
      opened = await this.#createSession(space, this.as, {
        sessionId: crypto.randomUUID(),
      });
    } catch (error) {
      const told = error instanceof Error
        ? Reflect.get(error, "spaceKey")
        : undefined;
      if (isSpaceKeyStanding(told)) return told;
      throw error;
    }
    try {
      const told = opened.session.spaceKey;
      if (told === undefined) {
        throw new Error(`The server holding ${space} says nothing of its key`);
      }
      return told;
    } finally {
      await opened.client.close();
    }
  }

  open(space: MemorySpace): IStorageProvider {
    return this.#openProvider(space);
  }

  /** Helper for {@link open}, which returns the provider it opens. */
  #openProvider(space: MemorySpace): Provider {
    // A manager reused after close() starts a new session; retention
    // follows it.
    this.#schemaRegistryLease ??= acquireSchemaRegistryLease();
    this.#openedDuringPass.add(space);
    let provider = this.#providers.get(space);
    const firstOpen = !provider;
    if (!provider) {
      // Session principal drives user/session scoped storage. Even when we have
      // a derived space key for named spaces, the connection must authenticate
      // as the active user.
      const signer = this.as;
      const routeState: ProviderRouteState = { generation: 0 };
      provider = new Provider({
        as: signer,
        space,
        settings: this.#settings,
        subscription: this.#subscription,
        scopeKeyIdentity: () => this.scopeKeyIdentity(),
        localSessionDocuments: () => this.#localSessionDocuments === true,
        // Phase 5's producer-side foreign-scoped-read gate: only a
        // serving manager sets a home space, and only its FOREIGN
        // providers gate (see Options.servingHomeSpace). The grant is
        // resolved at each use, so one installed after the provider
        // opened still decides its reads.
        gateForeignScopedReads: this.#gatesForeignScopedReadsIn(space),
        foreignScopedReadGrant: () => {
          const grant = this.#foreignScopedReadGrant;
          return grant === undefined
            ? undefined
            : (principal: string) => grant(space, principal);
        },
        storeReadThrough: () => this.#storeReadThroughs.get(space),
        // Only a serving manager prefetches across spaces: a client loads
        // what a link into another space reaches when one of its reads
        // reaches it (`followsCrossings`).
        ...(this.#servingHomeSpace === undefined
          ? {}
          : { loadCrossings: (crossings) => this.#loadCrossings(crossings) }),
        isRead: (address) => {
          if (
            this.#documentHolds.get(
              this.#documentKey(
                space,
                address.id,
                address.scope,
                address.scopeKey,
              ),
            )?.ref.deref() !== undefined
          ) {
            return true;
          }
          for (const reads of this.#documentReaders) {
            if (reads({ space, ...address })) return true;
          }
          return false;
        },
        onDocumentsDropped: (addresses) =>
          this.#forgetDocuments(space, addresses),
        routeState,
        // A session opened in a space released a moment ago waits for the
        // released one to close, and resumes it (`#openSession()`).
        createSession: (routeGeneration, routeSignal) =>
          this.#openSession(
            space,
            signer,
            routeState,
            routeGeneration,
            routeSignal,
          ),
        syncReplayDependencies: (document) =>
          this.#syncCfcSchemaDocument(space, document),
        getTelemetry: () => this.#telemetry,
        trackPendingCommit: (promise) => this.trackPendingCommit(promise),
        onSessionReplaced: () => {
          for (const observer of [...this.#spaceSessionReplacedObservers]) {
            try {
              observer(space);
            } catch (cause) {
              console.error("space-session-replaced subscriber threw:", cause);
            }
          }
        },
        onSessionError: (error) => {
          this.#noteClientUpdateRequired(error);
          for (const observer of [...this.#spaceSessionErrorObservers]) {
            try {
              observer(space, error);
            } catch (cause) {
              console.error("space-session-error subscriber threw:", cause);
            }
          }
        },
        onAccessChange: (error) => {
          const previous = this.#spaceAccessErrors.get(space);
          const alreadyDenied = previous !== undefined;
          // A refusal that turns out to be the space's deletion is news even
          // to an observer that heard of the refusal before it.
          const nowDeleted = MemoryV2Client.isDeletedSpaceError(error) &&
            !MemoryV2Client.isDeletedSpaceError(previous);
          if (error === undefined) {
            this.#spaceAccessErrors.delete(space);
          } else {
            this.#spaceAccessErrors.set(space, noteSpaceAccessRefusal(error));
            if (!alreadyDenied || nowDeleted) {
              for (const observer of [...this.#spaceAccessObservers]) {
                try {
                  observer(space, error);
                } catch (cause) {
                  console.error("space-access-loss subscriber threw:", cause);
                }
              }
            }
          }
          if (alreadyDenied !== (error !== undefined) || nowDeleted) {
            this.#notifySpaceAccessChange(space);
          }
        },
        onSessionAnswered: () => {
          for (const observer of [...this.#spaceAnswerObservers]) {
            try {
              observer(space);
            } catch (cause) {
              console.error("space-answer subscriber threw:", cause);
            }
          }
        },
        eventAppendQueueStore: this.#eventAppendQueueStore,
        eventAppendPacing: this.#eventAppendPacing,
      });
      const released = this.#releasedSessions.get(space);
      if (released !== undefined) {
        provider.replica.continueReleasedSession(released);
      }
      this.#providers.set(space, provider);
    }
    if (firstOpen && this.spaceOpenObserver !== undefined) {
      // Deferred a microtask: the observer subscribes cells, which
      // re-enters open() and the sync machinery — never re-entrantly
      // inside the first open call.
      queueMicrotask(() => {
        try {
          this.spaceOpenObserver?.(space);
        } catch (error) {
          console.warn("spaceOpenObserver threw", error);
        }
      });
    }
    return provider;
  }

  /**
   * Mount the normal user session, but serialize a fresh Home space's genesis
   * ahead of any replica work. A Home space is the one space whose key the
   * manager's signer is: its DID is the user's own. When the space has no
   * access-control document and no history, a temporary bootstrap session
   * writes `{ [user]: "OWNER" }` and the durable session resumes; a Home space
   * with history, or any other space, is opened as it stands. Every other space
   * is born through `createSpace`, and opening one creates nothing.
   */
  async #createInitializedSession(
    space: MemorySpace,
    signer: Signer,
    routeState: ProviderRouteState,
    routeGeneration: number,
    routeSignal: AbortSignal,
  ): Promise<OpenedSpaceSession> {
    const assertCurrentRoute = (): void => {
      if (
        routeSignal.aborted ||
        routeState.generation !== routeGeneration
      ) {
        throw routeSignal.reason instanceof Error
          ? routeSignal.reason
          : new Error("memory replica route replaced");
      }
    };
    // An abort of the route while this open is under way closes what it has
    // dialed. Once a session is handed off the replica owns its connection,
    // and closes it itself after ending the session on the server, which a
    // close made here first would cut off; so the listener goes then.
    const activeClients = new Set<SessionConnection>();
    const closeActiveClients = (): void => {
      for (const client of activeClients) {
        void client.close().catch(() => {});
      }
    };
    const track = (opened: OpenedSpaceSession): OpenedSpaceSession => {
      activeClients.add(opened.client);
      assertCurrentRoute();
      return opened;
    };
    routeSignal.addEventListener("abort", closeActiveClients, { once: true });
    let completed = false;

    try {
      assertCurrentRoute();
      // A previous attempt on this same route that detached the
      // manager-wide session and then failed left it resumable only by
      // token; present it. A resume minted under another route is stale.
      const detached = this.#detachedSessionResumes.get(space);
      this.#detachedSessionResumes.delete(space);
      const normal = track(
        await this.#createSession(
          space,
          signer,
          detached !== undefined && detached.routeGeneration === routeGeneration
            ? detached.options
            : {
              sessionId: this.#sessionId,
              ...this.#sessionDescriptorFields(space),
            },
          routeSignal,
        ),
      );
      // The manager-wide session is mounted; from here until a session is
      // handed to the provider, any throw leaves it resumable only by its
      // token. Remember how, so the next attempt is not refused for want
      // of the token (and so the next attempt's error is the real one).
      // Also what the final user mount below resumes: the
      // construction-wide manager session, never a replacement of that
      // still-live id without its token.
      const resumeNormal: MemoryV2Client.MountOptions = {
        sessionId: normal.session.sessionId,
        seenSeq: normal.session.serverSeq,
        ...(normal.session.sessionToken !== undefined
          ? { sessionToken: normal.session.sessionToken }
          : {}),
        ...this.#sessionDescriptorFields(space),
      };
      this.#detachedSessionResumes.set(space, {
        options: resumeNormal,
        routeGeneration,
      });
      const handOff = (opened: OpenedSpaceSession): OpenedSpaceSession => {
        this.#detachedSessionResumes.delete(space);
        completed = true;
        return opened;
      };
      if (
        this.#sessionFactory.supportsAclBootstrap !== true ||
        signer.did() !== space
      ) {
        return handOff(normal);
      }

      const aclId = aclDocId(space);
      const isFresh = (
        result: {
          serverSeq: number;
          entities: Array<
            {
              id: string;
              scope?: string;
              seq?: number;
              document?: { value?: unknown } | null;
            }
          >;
        },
      ): boolean => {
        const snapshot = result.entities.find((entity) =>
          entity.id === aclId && (entity.scope ?? "space") === "space"
        );
        return result.serverSeq === 0 && snapshot?.seq === 0 &&
          snapshot.document === null;
      };
      const aclQuery = {
        roots: [{ id: aclId, selector: { path: [], schema: false } }],
      };
      const first = await normal.session.queryGraph(aclQuery);
      assertCurrentRoute();
      if (!isFresh(first)) {
        return handOff(normal);
      }

      // Do not reuse the bootstrap session for replica work: both it and the
      // replica allocate localSeq from 1. The session is resumed below, and
      // is ended on the server meanwhile so that it is not client demand.
      activeClients.delete(normal.client);
      await normal.session.endOnServer();
      await normal.client.close();
      assertCurrentRoute();
      const bootstrap = track(
        await this.#createSession(
          space,
          signer,
          // A fresh random UUID, which no other session holds, as every
          // session id this manager mints relies on.
          { sessionId: crypto.randomUUID() },
          routeSignal,
        ),
      );
      try {
        const current = await bootstrap.session.queryGraph(aclQuery);
        assertCurrentRoute();
        // The same user's other runtime may have written genesis since the
        // first inspection; the resume below then opens what it wrote.
        if (isFresh(current)) {
          try {
            const commit = bootstrap.session.transact({
              localSeq: 1,
              reads: {
                confirmed: [{ id: aclId, path: toDocumentPath([]), seq: 0 }],
                pending: [],
              },
              operations: [{
                op: "set",
                id: aclId,
                value: { value: { [space]: "OWNER" } },
              }],
            }, () => {
              assertCurrentRoute();
              routeState.writeIssuedGeneration = routeGeneration;
            });
            this.trackPendingCommit(commit);
            await commit;
          } catch (error) {
            // A concurrent genesis by the same user's other runtime wins the
            // same document; any other failure is a real bootstrap error.
            if (!(error instanceof Error) || error.name !== "ConflictError") {
              throw error;
            }
          }
        }
      } finally {
        activeClients.delete(bootstrap.client);
        await bootstrap.session.endOnServer();
        await bootstrap.client.close();
      }

      assertCurrentRoute();
      const resumed = track(
        await this.#createSession(
          space,
          signer,
          resumeNormal,
          routeSignal,
        ),
      );
      return handOff(resumed);
    } finally {
      routeSignal.removeEventListener("abort", closeActiveClients);
      if (!completed) {
        await Promise.allSettled(
          [...activeClients].map((client) => client.close()),
        );
      }
    }
  }

  async close(): Promise<void> {
    this.#forgetFollowUps();
    // A detached-session resume names the session id this close rotates;
    // presenting it afterwards would mount the OLD id under a stale token.
    this.#detachedSessionResumes.clear();
    this.#releasedSessions.clear();
    // Begun before the providers are destroyed: a provider of a space whose
    // release is unanswered waits for that release to open its session, and
    // its own teardown waits for that open.
    const releasesFinished = this.#finishReleases();
    // The lease releases AFTER teardown drains: a queued sync frame applied
    // during provider destruction still registers its schema documents
    // inside this session's epoch, not after the clear.
    try {
      if (this.#providers.size === 0) {
        return;
      }
      // Each provider's `destroy()` marks it destroyed and aborts its route
      // before its first await, so a host hint or a session ending during the
      // close sees a closing provider. Awaiting here only when there is a
      // fork branch to delete keeps that synchronous for every other manager.
      if (this.#forkBranch !== undefined) await this.#deleteForkBranches();
      // allSettled: one rejecting teardown must not release the lease (the
      // finally below) while sibling teardowns are still draining frames.
      const outcomes = await Promise.allSettled(
        [...this.#providers.values()].map((provider) => provider.destroy()),
      );
      const rejected = outcomes.find(
        (outcome) => outcome.status === "rejected",
      );
      if (rejected !== undefined) {
        throw (rejected as PromiseRejectedResult).reason;
      }
      this.#providers.clear();
      this.#spaceAccessErrors.clear();
      this.#dataURISyncs.clear();
      this.#sessionId = crypto.randomUUID();
    } finally {
      // The providers have ended their sessions, and so have the spaces
      // released before, so whatever connection the factory kept open for
      // them has nothing left on it. A pass under way when the close began
      // may have released a space since, which the second call ends.
      await releasesFinished;
      await this.#finishReleases();
      await this.#sessionFactory.close?.();
      this.#schemaRegistryLease?.();
      this.#schemaRegistryLease = undefined;
    }
  }

  /**
   * Helper for `close()`, which deletes the branch `Options.forkBranch` had
   * the server fork in each space this manager opened. A space the server
   * forked nothing in refuses the deletion, which is not reported.
   * `closeNow()` sends the deletions through this as well and does not wait
   * for their answers.
   */
  async #deleteForkBranches(): Promise<void> {
    const branch = this.#forkBranch;
    if (branch === undefined) return;
    await Promise.allSettled(
      [...this.#providers].map(([space, provider]) =>
        this.#branches[space] === undefined
          ? provider.deleteBranch?.(branch)
          : undefined
      ),
    );
  }

  /**
   * Helper for `close()` and `closeNow()`, which resolves once the session of
   * each space still being released has closed. It destroys each such
   * provider first: a release that is waiting for a server to answer its
   * removal of watches then ends with the replica's close.
   */
  async #finishReleases(): Promise<void> {
    await Promise.allSettled(
      [...this.#releasingProviders.values()].map((provider) =>
        provider.destroy()
      ),
    );
    await Promise.allSettled([...this.#releasingSessions.values()]);
  }

  async closeNow(): Promise<void> {
    this.#forgetFollowUps();
    this.#detachedSessionResumes.clear();
    this.#releasedSessions.clear();
    // Begun before the providers are destroyed, as in `close()`.
    const releasesFinished = this.#finishReleases();
    try {
      if (this.#providers.size === 0) {
        return;
      }
      void this.#deleteForkBranches();
      const outcomes = await Promise.allSettled(
        [...this.#providers.values()].map((provider) => provider.destroyNow()),
      );
      const rejected = outcomes.find(
        (outcome) => outcome.status === "rejected",
      );
      if (rejected !== undefined) {
        throw (rejected as PromiseRejectedResult).reason;
      }
      this.#providers.clear();
      this.#spaceAccessErrors.clear();
      this.#dataURISyncs.clear();
      this.#sessionId = crypto.randomUUID();
    } finally {
      await releasesFinished;
      await this.#finishReleases();
      await this.#sessionFactory.close?.();
      this.#schemaRegistryLease?.();
      this.#schemaRegistryLease = undefined;
    }
  }

  edit(): IStorageTransaction {
    return V2Transaction.V2StorageTransaction.create(this);
  }

  synced(): Promise<void> {
    const { resolve, promise } = Promise.withResolvers<void>();
    Promise.all(
      [...this.#providers.values()].map((provider) => provider.synced()),
    ).finally(() => this.#resolveCrossSpace(resolve));
    return promise;
  }

  async pullOpenSpacesToHead(): Promise<void> {
    await Promise.all(
      [...this.#providers.values()].map(async (provider) => {
        try {
          await provider.pullToServerHead();
        } catch (error) {
          // The server fans nothing out on a space it refuses this session,
          // so a denied space has nothing to catch up on. The denial may be
          // this round trip's own, arriving before the space records it.
          if (
            provider.authorizationError() === undefined &&
            !MemoryV2Client.isPermanentAuthorizationError(error)
          ) throw error;
        }
      }),
    );
  }

  /**
   * INBOUND settlement only (server-execution v2 stage F): the serving
   * loop's wave-settle barrier. Awaits watch refreshes and update
   * processing across providers, but NOT commit settlement — a sealed
   * commit settles at the wave commit the loop performs after settling,
   * so the full `synced()` would deadlock against it (see
   * SpaceReplica.inputSynced).
   */
  async inputSynced(): Promise<void> {
    await Promise.all(
      [...this.#providers.values()].map((provider) => provider.inputSynced()),
    );
  }

  /** See SpaceReplica.framesApplied. */
  async framesApplied(): Promise<void> {
    await Promise.all(
      [...this.#providers.values()].map((provider) => provider.framesApplied()),
    );
  }

  /**
   * A throwable `AuthorizationError` when `space` is under a permanent
   * authorization denial (an ACL shortfall, an audience or protocol mismatch),
   * or undefined when it is authorized or was never opened. Scoped to one space
   * on purpose: `synced()` stays silent so a denied cross-space link does not
   * fail an unrelated caller, and a caller that must access a specific space
   * reads this after `synced()` to surface the real failure.
   * `isSpaceAccessRefusal()` holds of what this returns.
   */
  authorizationError(space: MemorySpace): Error | undefined {
    const error = this.#providers.get(space)?.authorizationError();
    return error === undefined ? undefined : noteSpaceAccessRefusal(error);
  }

  /** @inheritDoc */
  clientUpdateRequired(): ClientUpdateRequired | undefined {
    return this.#clientUpdateStatus;
  }

  /** @inheritDoc */
  subscribeClientUpdateRequired(
    observer: (status: ClientUpdateRequired) => void,
  ): Cancel {
    this.#clientUpdateObservers.add(observer);
    if (this.#clientUpdateStatus !== undefined) {
      try {
        observer(this.#clientUpdateStatus);
      } catch (cause) {
        console.error("client-update-required subscriber threw:", cause);
      }
    }
    return () => this.#clientUpdateObservers.delete(observer);
  }

  /** Retains a refusal and the write uncertainty present before commits settle. */
  #noteClientUpdateRequired(error: Error): void {
    if (!MemoryV2Client.isClientUpdateRequiredError(error)) return;
    this.#clientUpdateError ??= error;
    const unconfirmedWrites = this.hasPendingCommits() ||
      this.#clientUpdateStatus?.unconfirmedWrites === true;
    if (this.#clientUpdateStatus?.unconfirmedWrites === unconfirmedWrites) {
      return;
    }
    this.#clientUpdateStatus = Object.freeze({
      message: this.#clientUpdateError.message,
      unconfirmedWrites,
    });
    for (const observer of [...this.#clientUpdateObservers]) {
      try {
        observer(this.#clientUpdateStatus);
      } catch (cause) {
        console.error("client-update-required subscriber threw:", cause);
      }
    }
  }

  /** @inheritDoc */
  spaceSessionError(space: MemorySpace): Error | undefined {
    return this.#providers.get(space)?.replica.sessionError();
  }

  /** @inheritDoc */
  spaceHostSeeds(): ReadonlyMap<MemorySpace, string> {
    const seeds = new Map<MemorySpace, string>();
    for (const [space, host] of Object.entries(this.#seedHosts)) {
      if (space.startsWith("did:")) seeds.set(`did:${space.slice(4)}`, host);
    }
    return seeds;
  }

  /** @inheritDoc */
  spaceAccessError(space: MemorySpace): Error | undefined {
    return this.#spaceAccessErrors.get(space);
  }

  /** @inheritDoc */
  spaceAnswered(space: MemorySpace): boolean | undefined {
    if (this.#storeReadThroughs.has(space)) return undefined;
    if (this.#spaceAccessErrors.has(space)) return true;
    return this.#providers.get(space)?.sessionAnswered() ?? false;
  }

  /** @inheritDoc */
  async awaitSpaceAnswer(space: MemorySpace): Promise<void> {
    if (this.spaceAnswered(space) !== false) return;
    try {
      await this.#openProvider(space).ensureSession();
    } catch (error) {
      // A refusal is an answer, and is recorded before the open rejects.
      if (this.spaceAnswered(space) !== true) throw error;
    }
  }

  /** @inheritDoc */
  subscribeSpaceAccessLoss(
    observer: (space: MemorySpace, error: Error) => void,
  ): Cancel {
    this.#spaceAccessObservers.add(observer);
    return () => this.#spaceAccessObservers.delete(observer);
  }

  /** @inheritDoc */
  subscribeSpaceAnswer(observer: (space: MemorySpace) => void): Cancel {
    this.#spaceAnswerObservers.add(observer);
    return () => this.#spaceAnswerObservers.delete(observer);
  }

  /** @inheritDoc */
  subscribeSpaceAccessChange(observer: (space: MemorySpace) => void): Cancel {
    this.#spaceAccessChangeObservers.add(observer);
    return () => this.#spaceAccessChangeObservers.delete(observer);
  }

  /** @inheritDoc */
  subscribeSpaceSessionReplaced(
    observer: (space: MemorySpace) => void,
  ): Cancel {
    this.#spaceSessionReplacedObservers.add(observer);
    return () => this.#spaceSessionReplacedObservers.delete(observer);
  }

  /** @inheritDoc */
  subscribeSpaceSessionError(
    observer: (space: MemorySpace, error: Error) => void,
  ): Cancel {
    this.#spaceSessionErrorObservers.add(observer);
    return () => this.#spaceSessionErrorObservers.delete(observer);
  }

  /** @inheritDoc */
  subscribeConnectionRestored(observer: () => void): Cancel {
    this.#connectionRestoredObservers.add(observer);
    return () => this.#connectionRestoredObservers.delete(observer);
  }

  trackPendingCommit(
    promise: Promise<unknown>,
    context?: () => PendingCommitContext,
  ): void {
    // Normalize so a rejected commit settles the barrier instead of leaking an
    // unhandled rejection; the caller keeps the original promise for results.
    const tracked = promise.then(() => {}, () => {});
    this.#pendingCommits.set(tracked, {
      id: this.#nextPendingCommitId++,
      startedAt: performance.now(),
      context,
    });
    if (this.#pendingCommits.size === 1) {
      if (this.#clientUpdateError !== undefined) {
        this.#noteClientUpdateRequired(this.#clientUpdateError);
      }
      this.#notifyPendingCommits(true);
    }
    tracked.finally(() => {
      this.#pendingCommits.delete(tracked);
      if (this.#pendingCommits.size === 0) {
        this.#notifyPendingCommits(false);
      }
    });
  }

  /** @inheritDoc */
  trackMultiSpaceCommitApplying(applied: Promise<void>): void {
    this.#multiSpaceCommitsApplying.add(applied);
    void applied.finally(() => {
      this.#multiSpaceCommitsApplying.delete(applied);
    });
  }

  /** @inheritDoc */
  multiSpaceCommitsApplied(): Promise<void> | undefined {
    if (this.#multiSpaceCommitsApplying.size === 0) return undefined;
    return Promise.all(this.#multiSpaceCommitsApplying).then(() => {});
  }

  /** @inheritDoc */
  getDiagnostics(): StorageDiagnostics {
    const now = performance.now();
    const pendingCommits = diagnosticPrefix(this.#pendingCommits.values()).map(
      ({ id, startedAt, context }) => ({
        ...context?.() ?? { kind: "unknown" as const },
        id,
        ageMs: Math.max(0, now - startedAt),
      }),
    );
    const spaces = diagnosticPrefix(this.#providers.values()).map(
      (provider) => provider.replica.getDiagnostics(),
    );
    return {
      pendingCommitCount: this.#pendingCommits.size,
      pendingCommits,
      pendingCommitsOmitted: this.#pendingCommits.size - pendingCommits.length,
      pendingCrossSpaceCount: this.pendingCrossSpacePromiseCount(),
      spaces,
      spacesOmitted: this.#providers.size - spaces.length,
    };
  }

  /**
   * @inheritDoc
   *
   * The per-space entries are built in one pass over the open spaces, with
   * the document measurement of `measureDocumentSizes()` sharing one
   * {@link DOCUMENT_SIZE_NODE_BUDGET} among all of them, so a read is
   * bounded however many documents the spaces hold.
   */
  getSizes(): StorageSizes {
    const bySpace = measureDocumentSizes(
      [...this.#providers.values()].map((provider) => provider.replica),
      DOCUMENT_SIZE_NODE_BUDGET,
    ).sort((a, b) =>
      b.approxBytes - a.approxBytes || b.documents - a.documents
    );
    const bySpaceOmitted = {
      spaces: 0,
      documents: 0,
      watched: 0,
      measuredDocuments: 0,
      truncatedDocuments: 0,
      approxBytes: 0,
    };
    let measuredDocuments = 0;
    let truncatedDocuments = 0;
    let approxBytes = 0;
    for (const [index, entry] of bySpace.entries()) {
      measuredDocuments += entry.measuredDocuments;
      truncatedDocuments += entry.truncatedDocuments;
      approxBytes += entry.approxBytes;
      if (index < STORAGE_DIAGNOSTICS_LIMIT) continue;
      bySpaceOmitted.spaces++;
      bySpaceOmitted.documents += entry.documents;
      bySpaceOmitted.watched += entry.watched;
      bySpaceOmitted.measuredDocuments += entry.measuredDocuments;
      bySpaceOmitted.truncatedDocuments += entry.truncatedDocuments;
      bySpaceOmitted.approxBytes += entry.approxBytes;
    }
    bySpace.length = Math.min(bySpace.length, STORAGE_DIAGNOSTICS_LIMIT);
    return {
      ...sumSpaceStorageSizes(
        [...this.#providers.values()].map((provider) =>
          provider.replica.getSizes()
        ),
      ),
      spaces: this.#providers.size,
      pendingCommits: this.#pendingCommits.size,
      pendingLoads: this.#pendingLoads.size,
      pendingCrossingLoads: this.#pendingCrossingLoads.size,
      pendingCrossSpace: this.#crossSpacePromises.size,
      bySpace,
      bySpaceOmitted,
      measuredDocuments,
      truncatedDocuments,
      approxBytes,
      wire: this.#sessionFactory.getSizes?.() ?? null,
    };
  }

  hasPendingCommits(): boolean {
    return this.#pendingCommits.size > 0;
  }

  async pendingCommitsSettled(): Promise<void> {
    await Promise.allSettled(this.#pendingCommits.keys());
  }

  /**
   * Observe transitions of the pending-commit state: `true` when the set of
   * unconfirmed commits becomes non-empty, `false` when it drains. Drives the
   * client-side "unconfirmed writes" flag (e.g. the shell's before-unload
   * guard). Returns an unsubscribe function.
   */
  subscribePendingCommits(callback: (pending: boolean) => void): () => void {
    this.#pendingCommitsSubscribers.add(callback);
    return () => this.#pendingCommitsSubscribers.delete(callback);
  }

  #notifyPendingCommits(pending: boolean): void {
    for (const callback of this.#pendingCommitsSubscribers) {
      try {
        callback(pending);
      } catch (error) {
        console.error("pending-commits subscriber threw:", error);
      }
    }
  }

  shouldPullDoc(
    space: MemorySpace,
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): boolean {
    if (hasInlineCellScheme(id)) {
      return false;
    }
    const instance = this.#foreignInstanceKey(scope, identity);
    const key = this.#documentKey(space, id, scope, instance);
    if (this.#docPullKicks.has(key)) {
      return false;
    }
    this.#docPullKicks.add(key);
    // A doc the replica holds no value for is pulled. `get()` is undefined
    // both for never-pulled docs and for docs known to hold no value (deleted
    // / genuinely absent) — the second kind gets one harmless kick and is
    // then held off by the kick set above.
    const { replica } = this.open(space);
    if (
      replica.get({
        id,
        type: DOCUMENT_MIME as MIME,
        scope,
        ...(instance !== undefined ? { scopeKey: instance } : {}),
      }) === undefined
    ) {
      return true;
    }
    // A value the replica can serve needs no pull where a frame delivered it
    // or a watch is rooted at it. One it holds from its own commit alone is
    // served too, but nothing shows that a watch brings in what other
    // sessions store there after it. The pull registers that watch.
    return replica.lacksWatchEvidence?.(id, scope, instance) === true;
  }

  /** @inheritDoc */
  holdDocument(
    address: StoredDocumentAddress,
    identity?: ScopeKeyIdentity,
  ): object {
    const key = this.#documentKey(
      address.space,
      address.id,
      address.scope,
      address.scopeKey ?? this.#foreignInstanceKey(address.scope, identity),
    );
    let token = this.#documentHolds.get(key)?.ref.deref();
    if (token === undefined) {
      token = {};
      const hold = { ref: new WeakRef(token), followsUp: false };
      this.#documentHolds.set(key, hold);
      this.#holdRegistry.register(token, { space: address.space, key, hold });
      // The pass under way found its holds as it began, so the space of one
      // taken since is kept as an open since then is.
      this.#openedDuringPass.add(address.space);
    }
    return token;
  }

  /** @inheritDoc */
  subscribeHoldsCollected(observer: () => void): Cancel {
    this.#holdsCollectedObservers.add(observer);
    return () => this.#holdsCollectedObservers.delete(observer);
  }

  /** @inheritDoc */
  addDocumentReader(
    reads: (address: StoredDocumentAddress) => boolean,
  ): Cancel {
    this.#documentReaders.add(reads);
    return () => this.#documentReaders.delete(reads);
  }

  /** @inheritDoc */
  releaseUnreadDocuments(options: ReleaseOptions = {}): Promise<boolean> {
    const pass = this.#releasePass.catch(() => false).then(async () => {
      this.#openedDuringPass.clear();
      // A hold token still reachable is a cell that may read its document
      // again, so its space is in use whether or not the document is loaded.
      const held = new Set<MemorySpace>();
      for (const [key, hold] of this.#documentHolds) {
        if (hold.ref.deref() === undefined) {
          this.#documentHolds.delete(key);
          continue;
        }
        held.add(key.slice(0, key.indexOf("\0")) as MemorySpace);
        if (options.followUpOnCollection === true) hold.followsUp = true;
      }
      const results = await Promise.all(
        [...this.#providers.values()].map((provider) =>
          provider.replica.releaseUnread()
        ),
      );
      this.#releaseUnusedSpaces(held);
      return results.some((result) => result.deferred);
    });
    this.#releasePass = pass;
    return pass;
  }

  /** @inheritDoc */
  subscribeSpacesReleased(observer: (space: MemorySpace) => void): Cancel {
    this.#spacesReleasedObservers.add(observer);
    return () => this.#spacesReleasedObservers.delete(observer);
  }

  /**
   * Helper for `releaseUnreadDocuments()`, which releases each space nothing
   * uses, as "Releasing a space's session" in
   * `docs/features/document-release.md` says: it forgets the space's
   * provider and what this manager kept for the space alone, tells the
   * observers of `subscribeSpacesReleased()`, and closes the space's
   * session. The next use of the space opens it again, once that close has
   * finished. `held` names the spaces of the hold tokens still reachable as
   * the pass began, found there rather than here: a token dereferenced here
   * would be kept from collection for the rest of the turn.
   */
  #releaseUnusedSpaces(held: ReadonlySet<MemorySpace>): void {
    if (this.#multiSpaceCommitsApplying.size > 0) return;
    for (const [space, provider] of [...this.#providers]) {
      if (held.has(space) || !this.#isUnusedSpace(space, provider)) continue;
      // A space opened on the fork branch keeps its provider, which is what
      // deletes that branch when this manager closes.
      if (
        this.#forkBranch !== undefined && this.#branches[space] === undefined
      ) {
        continue;
      }
      this.#providers.delete(space);
      this.#forgetSpace(space);
      const released = provider.replica.releasedSession();
      if (released !== undefined) this.#releasedSessions.set(space, released);
      const closing = provider.release((resumable) => {
        // Unless the manager closed meanwhile, which forgot the session.
        if (this.#releasedSessions.get(space) === released) {
          this.#releasedSessions.set(space, resumable);
        }
      }).catch((error) => {
        logger.warn("release-space-failed", () => [
          `closing the session of the released space ${space}:`,
          error,
        ]);
      }).finally(() => {
        if (this.#releasingSessions.get(space) === closing) {
          this.#releasingSessions.delete(space);
          this.#releasingProviders.delete(space);
        }
      });
      this.#releasingSessions.set(space, closing);
      this.#releasingProviders.set(space, provider);
      for (const observer of [...this.#spacesReleasedObservers]) {
        try {
          observer(space);
        } catch (error) {
          console.error("spaces-released subscriber threw:", error);
        }
      }
    }
  }

  /**
   * Helper for `#releaseUnusedSpaces()`, which says whether nothing uses
   * `space`, whose provider is `provider`. This manager's own spaces, the
   * signer's home and a serving manager's home, are always in use, and so
   * is a space opened since the pass began, one whose session was refused,
   * one whose earlier release has not finished, and one a load is pending
   * in.
   */
  #isUnusedSpace(space: MemorySpace, provider: Provider): boolean {
    if (
      space === this.as.did() || space === this.#servingHomeSpace ||
      this.#openedDuringPass.has(space) || this.#spaceAccessErrors.has(space)
    ) {
      return false;
    }
    // A space still being released is released once: a second release
    // would take the first one's place, and the next open would no longer
    // wait for the first to finish.
    if (this.#releasingSessions.has(space)) return false;
    // A crossing load registers as a pending load too.
    for (const entry of this.#pendingLoads.values()) {
      if (entry.address.space === space) return false;
    }
    return provider.isUnused();
  }

  /**
   * Helper for `#releaseUnusedSpaces()`, which forgets what this manager kept
   * for the released `space` alone: the kind it read afresh, a detached
   * session it could resume, and the link-target and crossing loads it
   * kicked there, which the next read takes again.
   */
  #forgetSpace(space: MemorySpace): void {
    this.#spaceKindsReadAfresh.delete(space);
    this.#detachedSessionResumes.delete(space);
    const prefix = `${space}\0`;
    for (const key of this.#docPullKicks) {
      if (key.startsWith(prefix)) this.#docPullKicks.delete(key);
    }
    this.#crossingKicks.delete(space);
  }

  /**
   * Helper for a provider of `space`, which opens its session. A space
   * released and not yet opened again waits for its released session to
   * finish closing, and resumes it; the resume is kept until an open of it
   * succeeds. Any other space opens its session at once, as it always has.
   */
  #openSession(
    space: MemorySpace,
    signer: Signer,
    routeState: ProviderRouteState,
    routeGeneration: number,
    routeSignal: AbortSignal,
  ): Promise<OpenedSpaceSession> {
    const open = (): Promise<OpenedSpaceSession> => {
      const resume = this.#releasedResumeOf(space);
      if (this.#sessionFactory.supportsAclBootstrap === true) {
        if (resume !== undefined) {
          this.#detachedSessionResumes.set(space, {
            options: resume,
            routeGeneration,
          });
        }
        const opened = this.#createInitializedSession(
          space,
          signer,
          routeState,
          routeGeneration,
          routeSignal,
        );
        return resume === undefined ? opened : this.#afterResume(space, opened);
      }
      const opened = this.#createSession(
        space,
        signer,
        resume ?? {
          sessionId: this.#sessionId,
          ...this.#sessionDescriptorFields(space),
        },
        routeSignal,
      );
      return resume === undefined ? opened : this.#afterResume(space, opened);
    };
    const releasing = this.#releasingSessions.get(space);
    if (releasing === undefined) return open();
    return releasing.then(() => {
      // A provider destroyed while it waited opens no session.
      routeSignal.throwIfAborted();
      return open();
    });
  }

  /**
   * Helper for `#openSession()`, which forgets the released session of
   * `space` once `opened`, the open that resumed it, succeeds.
   */
  async #afterResume(
    space: MemorySpace,
    opened: Promise<OpenedSpaceSession>,
  ): Promise<OpenedSpaceSession> {
    const session = await opened;
    this.#releasedSessions.delete(space);
    return session;
  }

  /**
   * Helper for opening a session in `space`, which returns how to resume the
   * session a release of the space left, or `undefined` when none is left.
   * The session is forgotten only once an open of it succeeds, so an open
   * that fails is followed by one that presents the same resume.
   */
  #releasedResumeOf(
    space: MemorySpace,
  ): MemoryV2Client.MountOptions | undefined {
    const released = this.#releasedSessions.get(space);
    if (released === undefined) return undefined;
    return {
      sessionId: released.sessionId,
      seenSeq: released.seenSeq,
      ...(released.sessionToken !== undefined
        ? { sessionToken: released.sessionToken }
        : {}),
      ...this.#sessionDescriptorFields(space),
    };
  }

  /**
   * Helper for the hold registry, which tells the observers of
   * `subscribeHoldsCollected()` that a hold token a pass asked to follow up
   * found live has been collected, unless a pass has forgotten the token
   * since, a new token for its document has replaced it, or its space's
   * provider is gone. It leaves the token's entry for a pass to forget, so
   * what a pass consults is only ever the document's current token.
   */
  #holdCollected({ space, key, hold }: RegisteredHold): void {
    if (
      !hold.followsUp || this.#documentHolds.get(key) !== hold ||
      !this.#providers.has(space)
    ) {
      return;
    }
    for (const observer of [...this.#holdsCollectedObservers]) {
      try {
        observer();
      } catch (error) {
        console.error("holds-collected subscriber threw:", error);
      }
    }
  }

  /**
   * Helper for `close()` and `closeNow()`, which unmarks every hold token, so
   * that a token marked before the close asks for nothing once collected,
   * even after its space has opened again.
   */
  #forgetFollowUps(): void {
    for (const hold of this.#documentHolds.values()) hold.followsUp = false;
  }

  /** @inheritDoc */
  droppedDocuments(): number {
    return this.#droppedDocuments;
  }

  /** @inheritDoc */
  subscribeDocumentsDropped(
    observer: (
      space: MemorySpace,
      addresses: readonly LocalDocAddress[],
    ) => void,
  ): Cancel {
    this.#documentsDroppedObservers.add(observer);
    return () => this.#documentsDroppedObservers.delete(observer);
  }

  /**
   * Forgets that the documents a replica of `space` dropped were ever loaded,
   * so that the next read of one loads it again: their link-target and
   * crossing kicks, and every immutable document's linked-target pull, are
   * taken again.
   */
  #forgetDocuments(
    space: MemorySpace,
    addresses: readonly LocalDocAddress[],
  ): void {
    this.#droppedDocuments += addresses.length;
    const crossingKicks = this.#crossingKicks.get(space);
    for (const address of addresses) {
      this.#docPullKicks.delete(
        this.#documentKey(space, address.id, address.scope, address.scopeKey),
      );
      crossingKicks?.delete(
        `${normalizeCellScope(address.scope)}\0${address.id}`,
      );
    }
    this.#dataURISyncs.clear();
    for (const observer of [...this.#documentsDroppedObservers]) {
      try {
        observer(space, addresses);
      } catch (error) {
        console.error("documents-dropped subscriber threw:", error);
      }
    }
  }

  retractDocPullKick(
    space: MemorySpace,
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): void {
    this.#docPullKicks.delete(
      this.#documentKey(
        space,
        id,
        scope,
        this.#foreignInstanceKey(scope, identity),
      ),
    );
  }

  /** Pull-kick keys are per scope INSTANCE (key-vocabulary.md §5's
   * M4-coupled list, stage F): name-keyed, A's kick suppressed B's pull
   * and B's doc never loaded at cardinality > 1. Resolved against the
   * manager's own identity — partition-unchanged at cardinality 1
   * (key-vocabulary.md §2) — or the explicit foreign instance a served
   * per-instance read names (server-execution v2 stage A). */
  #documentKey(
    space: MemorySpace,
    id: URI,
    scope?: CellScope,
    instance?: ScopeKey,
  ): string {
    return `${space}\0${
      instance ?? resolveScopeKey(scope, this.scopeKeyIdentity())
    }\0${id}`;
  }

  /**
   * The explicit instance a read under `identity` names when — and only
   * when — it differs from this manager's own resolution of `scope`
   * (server-execution v2 stage A — the runner's explicit-instance read):
   * a served per-instance run's read of a scoped doc names THAT
   * principal's instance on the wire and in the replica; an own-identity
   * read (every client, the OFF arm, and a served run whose identity IS
   * the service's) names nothing and keeps the fast own-instance path.
   * Undefined for `space` (one instance) and for a scope the identity
   * cannot resolve (the anonymous-session name fallback).
   */
  #foreignInstanceKey(
    scope: CellScope | undefined,
    identity: ScopeKeyIdentity | undefined,
  ): ScopeKey | undefined {
    if (identity === undefined) return undefined;
    const name = normalizeCellScope(scope);
    if (name === "space" || !canResolveScopeKey(name, identity)) {
      return undefined;
    }
    const instance = resolveScopeKey(name, identity);
    const own = this.scopeKeyIdentity();
    if (
      canResolveScopeKey(name, own) && resolveScopeKey(name, own) === instance
    ) {
      return undefined;
    }
    return instance;
  }

  addCrossSpacePromise(promise: Promise<void>): void {
    this.#crossSpaceAdditions++;
    this.#crossSpacePromises.add(promise);
  }

  removeCrossSpacePromise(promise: Promise<void>): void {
    this.#crossSpacePromises.delete(promise);
    this.#releaseCrossSpaceWaiters();
  }

  /**
   * Whether this manager's provider for `space` gates scoped reads: a
   * serving manager reads a foreign space's scoped instances only under
   * their actor's grant (see `Options.servingHomeSpace`).
   */
  #gatesForeignScopedReadsIn(space: MemorySpace): boolean {
    return this.#servingHomeSpace !== undefined &&
      this.#servingHomeSpace !== space;
  }

  /** @inheritDoc */
  scopedReadStanding(
    address: Pick<IMemorySpaceAddress, "space" | "scope">,
    identity: ScopeKeyIdentity | undefined,
  ): ScopedReadStanding {
    const scope = normalizeCellScope(address.scope);
    if (scope === "space" || !this.#gatesForeignScopedReadsIn(address.space)) {
      return "admitted";
    }
    return this.#scopedReadStandingOf(
      address.space,
      this.#foreignInstanceKey(scope, identity),
    );
  }

  /**
   * Where a gated read of `instance` in `space` stands
   * (`scopedReadStanding`): refused when it names no actor's instance,
   * else the space's provider's verdict on the actor. With no probe to ask,
   * or no provider open yet, there is nothing to resolve the grant from —
   * refused without one, unresolved before the provider opens and asks.
   */
  #scopedReadStandingOf(
    space: MemorySpace,
    instance: ScopeKey | undefined,
  ): ScopedReadStanding {
    const actor = instance === undefined
      ? undefined
      : identityOfScopeKey(instance)?.principal;
    if (actor === undefined || this.#foreignScopedReadGrant === undefined) {
      return "refused";
    }
    const provider = this.#providers.get(space);
    return provider === undefined
      ? "unresolved"
      : provider.replica.foreignScopedReadStanding(actor);
  }

  /**
   * Registers one pending load of `address` and returns its release step,
   * which takes the load's failure if it had one. The release that brings
   * the key's count back to zero settles the key's waiters and, when no
   * failure was recorded, reports the recovery epoch to
   * `loadRecoveryObserver`. A scoped read of another space that this serving
   * manager refuses (`scopedReadStanding`) registers nothing, and its release
   * does nothing: the read returns no data however long it is waited for, so
   * it is not a load in flight, and nothing parks on it. One whose actor's
   * grant is still being asked for registers as any load does: its pull
   * settles it, with the data or with the refusal. A release given that
   * refusal, or the refusal of a deleted space, records no failure: the
   * document is absent for its reader, and a load cannot change that
   * (events.md §5).
   *
   * With `prefetch`, the load is one no reader asked for. A waiter still
   * waits for it to settle, since its landing is what a cold read is waiting
   * on, but its failure reaches no waiter: a reader's own load of the
   * document decides whether that reader's wait fails. The failure still
   * keeps the key's settling from being reported as a recovery.
   */
  #registerPendingLoad(
    address: {
      space: MemorySpace;
      scope: CellScope;
      id: URI;

      /** The explicit instance an instance-named load targets (stage A);
       * the key — and the address the scheduler's park machinery
       * cross-matches — is then per THAT instance. */
      scopeKey?: ScopeKey;
    },
    { prefetch = false }: { prefetch?: boolean } = {},
  ): (failure?: unknown) => void {
    if (
      address.scope !== "space" &&
      this.#gatesForeignScopedReadsIn(address.space) &&
      this.#scopedReadStandingOf(address.space, address.scopeKey) === "refused"
    ) {
      return () => {};
    }
    const key = entityKey(address, this.scopeKeyIdentity());
    let entry = this.#pendingLoads.get(key);
    if (entry === undefined) {
      entry = {
        count: 0,
        generation: this.#nextPendingLoadGeneration++,
        address,
        failure: undefined,
        prefetchFailure: undefined,
        waiters: new Set<(failure: unknown) => void>(),
      };
    }
    entry.count++;
    this.#pendingLoads.set(key, entry);
    return (failure?: unknown) => {
      // A gated read's refusal settles the load as an absence, not as a
      // failure of the load: the document is absent for its reader, and
      // what a run reads decides it (`scopedReadStanding`), so a document
      // the preflight alone reaches does not fail the event (events.md §5).
      // A deleted space's refusal does too, from a refused open or from the
      // `deleted` revocation of an open session alike: the document is absent
      // for every reader for good, and a run that reads it can ask
      // `spaceDeleted()` why.
      const counted =
        isForeignScopedReadRefusal(failure) || isDeletedSpaceRefusal(failure)
          ? undefined
          : failure;
      if (prefetch) entry.prefetchFailure ??= counted;
      else entry.failure ??= counted;
      entry.count--;
      if (entry.count > 0) return;
      this.#pendingLoads.delete(key);
      if (entry.failure === undefined && entry.prefetchFailure === undefined) {
        this.#loadRecoveryObserver?.({
          failedEpoch: this.#loadFailureEpoch(key),
          recoveryEpoch: this.#loadEpoch(entry.generation),
        });
      }
      for (const waiter of entry.waiters) waiter(entry.failure);
      entry.waiters.clear();
    };
  }

  /**
   * Logs a sync failure that would otherwise resolve silently, once per
   * distinct (space, error) pair. The error name and message are the wire
   * server's own words: for an ACL denial that includes the principal and
   * space (`Principal <did> lacks READ on space <did>`), which is exactly
   * what a caller staring at an unexplained `undefined` needs.
   *
   * `heldProvider` is the provider this manager held for the space when the
   * load started, or undefined when it held none. A failure that reaches a
   * provider whose teardown has begun is not logged: tearing it down closes
   * its client, which rejects every request in flight, so the failure says
   * nothing about the read. The load's waiters still receive it.
   *
   * `identity` is the identity the read ran under, as the caller named it. A
   * refused read of this serving runtime's own instance of a foreign scoped
   * document (`#refusesOwnInstanceRead()`) is counted at debug rather than
   * logged as an error: the refusal holds by construction (protocol.md §2) and
   * no actor's read went unanswered. It takes no place among the failures
   * logged once, so however many there are, none of them makes a real failure
   * log again.
   */
  #logSyncLoadFailure(
    space: MemorySpace,
    id: URI,
    failure: unknown,
    heldProvider: Provider | undefined,
    identity: ScopeKeyIdentity | undefined,
  ): void {
    if (heldProvider?.destroyed) return;
    // Pull errors arrive as plain result objects (IConnectionError et al.),
    // not Error instances — read the fields structurally.
    const named = failure as { name?: unknown; message?: unknown } | undefined;
    const name = typeof named?.name === "string" ? named.name : "Error";
    const message = typeof named?.message === "string"
      ? named.message
      : String(failure);
    if (this.#refusesOwnInstanceRead(failure, identity)) {
      logger.debug("own-instance-read-refused", () => [
        `sync completed without data for ${id} in ${space}: ${name}: ${message}`,
      ]);
      return;
    }
    const key = `${space}|${name}|${message}`;
    if (this.#loggedSyncFailures.has(key)) return;
    if (this.#loggedSyncFailures.size >= 256) this.#loggedSyncFailures.clear();
    this.#loggedSyncFailures.add(key);
    logger.error("sync-load-failure", () => [
      `sync completed without data for ${id} in ${space}: ${name}: ${message}`,
    ]);
  }

  /**
   * Whether `failure` refuses a read of this runtime's own instance: the read
   * named no instance, and the identity it ran under is none at all or this
   * manager's own principal. An actor's run whose scope its identity cannot
   * resolve also names no instance, but it is that actor's read, so it does not
   * qualify.
   */
  #refusesOwnInstanceRead(
    failure: unknown,
    identity: ScopeKeyIdentity | undefined,
  ): boolean {
    return isForeignScopedReadRefusal(failure) && failure.unnamed === true &&
      (identity === undefined ||
        identity.principal === this.scopeKeyIdentity().principal);
  }

  pendingLoadCount(): number {
    return this.#pendingLoads.size;
  }

  pendingLoadAddresses(): readonly {
    space: MemorySpace;
    scope: CellScope;
    id: URI;
    scopeKey?: ScopeKey;
  }[] {
    return [...this.#pendingLoads.values()].map((entry) => entry.address);
  }

  pendingLoadGeneration(key: string): number | undefined {
    return this.#pendingLoads.get(key)?.generation;
  }

  #loadEpoch(generation: number): string {
    return `load:${this.#loadRecoveryIdentity}:${generation}`;
  }

  #loadFailureEpoch(key: string): string {
    return `load-key:${key}`;
  }

  loadsSettled(keys: readonly string[]): Promise<void> {
    // Dedupe up front: `remaining` counts entries, but the shared onSettled is
    // added once per entry's waiter Set and fires once. A duplicated key would
    // inflate `remaining` without a matching callback, hanging the promise.
    const pending = [...new Set(keys)].filter((key) =>
      this.#pendingLoads.has(key)
    );
    if (pending.length === 0) return Promise.resolve();
    return new Promise<void>((resolve, reject) => {
      let remaining = pending.length;
      let firstFailure: ReplicaLoadFailureError | undefined;
      const onSettled = (key: string, failure: unknown) => {
        if (failure !== undefined) {
          if (firstFailure === undefined) {
            firstFailure = toReplicaLoadFailureError(
              failure,
              this.#loadFailureEpoch(key),
            );
          }
        }
        remaining--;
        if (remaining !== 0) return;
        if (firstFailure !== undefined) reject(firstFailure);
        else resolve();
      };
      for (const key of pending) {
        this.#pendingLoads.get(key)!.waiters.add((failure) =>
          onSettled(key, failure)
        );
      }
    });
  }

  trackUntilSettled(work: Promise<unknown>): void {
    // Settles either way and never rejects: no waiter attaches to it, so a
    // rejection carried here would go unhandled. A rejection is logged, so
    // work whose owner attaches no handler of its own still reports it.
    const settle = () => {
      this.#crossSpacePromises.delete(tracked);
      this.#releaseCrossSpaceWaiters();
    };
    const tracked: Promise<void> = work.then(settle, (error: unknown) => {
      logger.error("tracked-work-rejected", () => [
        "work tracked until settled rejected:",
        error,
      ]);
      settle();
    });
    this.#crossSpaceAdditions++;
    this.#crossSpacePromises.add(tracked);
  }

  pendingCrossSpacePromiseCount(): number {
    return this.#crossSpacePromises.size;
  }

  crossSpaceSettled(): Promise<void> {
    const { resolve, promise } = Promise.withResolvers<void>();
    this.#resolveCrossSpace(resolve);
    return promise;
  }

  subscribe(subscription: IStorageNotification): void {
    this.#subscription.subscribe(subscription);
  }

  unsubscribe(subscription: IStorageNotification): void {
    this.#subscription.unsubscribe(subscription);
  }

  async syncCell<T>(
    cell: Cell<T>,
    options?: { scopeKeyIdentity?: ScopeKeyIdentity },
  ): Promise<Cell<T>> {
    const { space, id, schema, scope } = cell.getAsNormalizedFullLink();

    if (hasInlineCellScheme(id)) {
      return this.#syncImmutableCell(
        cell,
        space,
        id,
        schema,
        scope,
        { ...(options?.scopeKeyIdentity ?? this.scopeKeyIdentity()) },
      );
    }

    const provider = this.open(space);
    const heldProvider = this.#providers.get(space);
    // The runner's explicit-instance read (server-execution v2 stage A):
    // a served per-instance run's load of a scoped doc NAMES that
    // principal's instance — the load registers, travels, and lands per
    // instance. A load of a foreign space's scoped doc that a serving
    // manager refuses travels but registers nothing
    // (`#registerPendingLoad()`). Own-identity loads (every client, the
    // OFF arm) name nothing and take exactly the pre-stage-A path.
    const instance = this.#foreignInstanceKey(scope, options?.scopeKeyIdentity);
    const releaseLoad = this.#registerPendingLoad({
      space,
      scope: normalizeCellScope(scope),
      id,
      ...(instance !== undefined ? { scopeKey: instance } : {}),
    });
    // A cell declared a stream is loaded whole. Its document holds no value a
    // read uses, so a selector carrying the event schema would ask the store
    // to walk a shape that is never there, at the cost of a root carrying
    // that schema per stream. A load of such a cell serves a meta write,
    // which retries a conflict against the document's record, or the resume
    // gate, which probes that record, and the whole document carries it.
    const selectorSchema = ContextualFlowControl.declaresStream(schema)
      ? false
      : schema ?? false;
    let loadFailure: unknown;
    try {
      const result = await provider.sync(
        id,
        {
          path: cell.path.map((segment) => segment.toString()),
          schema: selectorSchema,
        },
        scope,
        instance,
      );
      loadFailure = result.error;
      const schemaFailure = await this.#syncCfcSchemaDocument(
        space,
        (provider as {
          get?: (uri: URI, scope?: CellScope) => EntityDocument | undefined;
        }).get?.(id, scope),
      );
      loadFailure ??= schemaFailure;
      // A document held back by a quarantine exists, so it does not load as
      // absent: the load waits for the re-delivery, and fails if there is none.
      loadFailure ??= await provider.replica.quarantineFailure?.(
        id,
        scope,
        instance,
      );
      // A pull that "succeeds" while carrying an error (an ACL denial, a
      // transport failure) otherwise resolves this sync() normally and the
      // caller reads the doc as absent — deny, error, and absent all collapse
      // into the same silent undefined. Surface the failure; the pending-load
      // ledger below still carries it to scheduler waiters.
      if (loadFailure !== undefined) {
        this.#logSyncLoadFailure(
          space,
          id,
          loadFailure,
          heldProvider,
          options?.scopeKeyIdentity,
        );
      }
      return cell;
    } catch (error) {
      loadFailure = error;
      throw error;
    } finally {
      releaseLoad(loadFailure);
    }
  }

  /**
   * @inheritDoc
   *
   * Only a serving manager follows crossings. A client's resume pre-sync
   * would otherwise load, from every space the piece links to, what each of
   * its nodes declares it reads there, whether or not a run of the client's
   * ever reads it: a manager listing a person's rooms would load every room.
   * A client loads a document in another space when a read of its reaches
   * the link, as it loads any document it hasn't.
   */
  followsCrossings(space: MemorySpace): boolean {
    return this.#servingHomeSpace !== undefined &&
      this.open(space).replica.crossingsReported?.() === true;
  }

  /** @inheritDoc */
  pendingCrossingLoadAddresses(): readonly {
    space: MemorySpace;
    scope: CellScope;
    id: URI;
  }[] {
    return [...this.#pendingCrossingLoads.values()].map(
      (entry) => entry.address,
    );
  }

  /**
   * Kicks the loads a frame's crossings name (ProviderOptions.loadCrossings):
   * each target from its own space, under the path and schema the server's
   * walk needed there, registered as a pending load like `syncCell`'s so
   * the preflight park and `loadsSettled()` see it, and listed by
   * `pendingCrossingLoadAddresses()` while it is in flight. Each (target,
   * selector) is kicked once per manager: a crossing's own frame can report
   * a crossing back, and a kick already in flight or landed ends that chain.
   * A load that fails hands its kick back, so a frame carrying the crossing
   * again kicks it again; the target stays absent and the frame that
   * carried the crossing is unaffected. No reader asked for the load, so it
   * is registered as a prefetch: its failure fails no reader's wait on the
   * document, an event parked on it among them.
   */
  #loadCrossings(crossings: readonly SyncCrossing[]): void {
    for (const crossing of crossings) {
      const space = crossing.space as MemorySpace;
      const id = crossing.id as URI;
      const scope = normalizeCellScope(crossing.scope);
      // A crossing names no actor's instance, so a scoped crossing into a
      // foreign space is a read a serving manager refuses
      // (ProviderOptions.gateForeignScopedReads); the run that reads it is
      // withdrawn, so no load is kicked.
      if (scope !== "space" && this.#gatesForeignScopedReadsIn(space)) {
        continue;
      }
      const target = `${scope}\0${id}`;
      const selector = `${JSON.stringify(crossing.path)}\0${
        crossing.schema === undefined ? "" : hashStringOf(crossing.schema)
      }`;
      let spaceKicks = this.#crossingKicks.get(space);
      if (spaceKicks === undefined) {
        spaceKicks = new Map();
        this.#crossingKicks.set(space, spaceKicks);
      }
      let kicked = spaceKicks.get(target);
      if (kicked?.has(selector)) continue;
      if (kicked === undefined) {
        kicked = new Set();
        spaceKicks.set(target, kicked);
      }
      kicked.add(selector);
      const address = { space, scope, id };
      const releaseLoad = this.#registerPendingLoad(address, {
        prefetch: true,
      });
      // One ledger entry per target, however many selectors load it: the
      // entry stays while any of them is in flight.
      const ledgerKey = entityKey(address, this.scopeKeyIdentity());
      const entry = this.#pendingCrossingLoads.get(ledgerKey) ??
        { address, count: 0 };
      entry.count++;
      this.#pendingCrossingLoads.set(ledgerKey, entry);
      const load = (async () => {
        let loadFailure: unknown;
        let heldProvider: Provider | undefined;
        try {
          const provider = this.open(space);
          heldProvider = this.#providers.get(space);
          const result = await provider.sync(
            id,
            { path: crossing.path, schema: crossing.schema ?? false },
            crossing.scope,
          );
          loadFailure = result.error;
          if (loadFailure !== undefined) {
            this.#logSyncLoadFailure(
              space,
              id,
              loadFailure,
              heldProvider,
              undefined,
            );
          }
        } catch (error) {
          loadFailure = error;
          this.#logSyncLoadFailure(space, id, error, heldProvider, undefined);
        } finally {
          if (loadFailure !== undefined) kicked.delete(selector);
          releaseLoad(loadFailure);
          entry.count--;
          if (entry.count === 0) this.#pendingCrossingLoads.delete(ledgerKey);
        }
      })();
      this.trackUntilSettled(load);
    }
  }

  /**
   * The explicit-instance load by address (IStorageManager.syncInstance —
   * server-execution v2 stage A): the transaction layer's kick for a
   * served per-instance run's read of a scoped instance the replica has
   * never seen. Registered like syncCell's load (the preflight park
   * cross-matches the instance-keyed address) and named on the wire,
   * except that a read this manager refuses (`scopedReadStanding()`)
   * registers nothing for a preflight to park on.
   * Own-identity or space-scope addresses name nothing and take the
   * ordinary root pull; a load that fails hands back the pull-kick
   * reservation so a later read may retry.
   */
  async syncInstance(
    address: { space: MemorySpace; id: URI; scope?: CellScope },
    identity: ScopeKeyIdentity,
  ): Promise<void> {
    if (hasInlineCellScheme(address.id)) return;
    const scope = normalizeCellScope(address.scope);
    const instance = this.#foreignInstanceKey(scope, identity);
    const provider = this.open(address.space);
    const heldProvider = this.#providers.get(address.space);
    const releaseLoad = this.#registerPendingLoad({
      space: address.space,
      scope,
      id: address.id,
      ...(instance !== undefined ? { scopeKey: instance } : {}),
    });
    let loadFailure: unknown;
    try {
      const result = await provider.sync(
        address.id,
        { path: [], schema: false },
        scope,
        instance,
      );
      loadFailure = result.error;
      if (loadFailure !== undefined) {
        this.#logSyncLoadFailure(
          address.space,
          address.id,
          loadFailure,
          heldProvider,
          identity,
        );
        this.retractDocPullKick(address.space, address.id, scope, identity);
      }
    } catch (error) {
      loadFailure = error;
      this.retractDocPullKick(address.space, address.id, scope, identity);
      throw error;
    } finally {
      releaseLoad(loadFailure);
    }
  }

  /**
   * Syncs the CFC schema document `document`'s `cfc.schemaHash` names when
   * its verified closure is not locally registered, along with every label
   * document its envelope references, in parallel, and
   * resolves to the first sync error among them; a document naming none
   * resolves at once. A reader of the envelope resolves its labels
   * synchronously from the replica, so the label documents are pulled
   * beside the schema document rather than on first read. A syncer a test
   * supplied stands in for the whole step.
   */
  async #syncCfcSchemaDocument(
    space: MemorySpace,
    document: EntityDocument | undefined,
  ): Promise<Error | undefined> {
    const syncer = this.#cfcSchemaDocumentSyncer;
    if (syncer !== undefined) {
      return syncer(space, document);
    }
    const cfc = isObjectNotArray(document?.cfc) ? document.cfc : undefined;
    const ids: URI[] = [];
    const schemaHash = envelopeSchemaHash(cfc);
    if (
      schemaHash !== undefined && !isSchemaDocumentClosureComplete(schemaHash)
    ) {
      ids.push(`cid:${schemaHash}` as URI);
    }
    for (const hash of cfcEnvelopeLabelDocumentHashes(cfc)) {
      ids.push(`cid:${hash}` as URI);
    }
    if (ids.length === 0) return undefined;
    const provider = this.open(space);
    const results = await Promise.all(
      ids.map((id) => provider.sync(id, { path: [], schema: false })),
    );
    return results.find((result) => result.error !== undefined)?.error;
  }

  /**
   * Runs `start` as a pending load of `address`: the load is registered
   * before `start` is called and released when its result settles, with a
   * resolved error counted as the load's failure and logged, as a load read
   * under `identity`.
   */
  #trackPendingProviderSync(
    address: {
      space: MemorySpace;
      scope: CellScope;
      id: URI;
      scopeKey?: ScopeKey;
    },
    identity: ScopeKeyIdentity | undefined,
    start: () => Promise<Result<Unit, Error>>,
  ): Promise<Result<Unit, Error>> {
    const releaseLoad = this.#registerPendingLoad(address);
    let work: Promise<Result<Unit, Error>>;
    try {
      work = start();
    } catch (error) {
      releaseLoad(error);
      throw error;
    }
    const failLoad = (error: unknown): never => {
      releaseLoad(error);
      throw error;
    };

    // `start` opened the space's provider before it returned.
    const heldProvider = this.#providers.get(address.space);
    return work.then((result) => {
      // Same silent-collapse hazard as syncCell: a link-target pull that
      // resolves while carrying an error reads as an absent target.
      if (result.error !== undefined) {
        this.#logSyncLoadFailure(
          address.space,
          address.id,
          result.error,
          heldProvider,
          identity,
        );
      }
      releaseLoad(result.error);
      return result;
    }, failLoad);
  }

  /**
   * Calls `resolve` once `#crossSpacePromises` is empty. The caller joins the
   * one list of waiters the set's emptying releases, and nothing is chained
   * onto the pending promises themselves, so the cost of waiting is the
   * number of waiters plus the number of pending promises rather than their
   * product: a client starting many pieces at once has thousands of each.
   */
  #resolveCrossSpace(resolve: () => void): void {
    this.#crossSpaceWaiters.push(resolve);
    this.#releaseCrossSpaceWaiters();
  }

  /**
   * Releases every waiter of `#resolveCrossSpace()` once `#crossSpacePromises`
   * has been empty for {@link CROSS_SPACE_SETTLE_TURNS} microtask turns with
   * nothing joining it, so that follow-up work which a settling promise's
   * reactions track within those turns keeps the waiters waiting. The count of
   * additions tells this emptying apart from a later one: a check that sees it
   * change stops, and the later emptying starts its own. The constant's
   * comment says what the count leaves uncovered.
   */
  #releaseCrossSpaceWaiters(): void {
    if (
      this.#crossSpacePromises.size !== 0 ||
      this.#crossSpaceWaiters.length === 0
    ) {
      return;
    }
    const additions = this.#crossSpaceAdditions;
    let turns = CROSS_SPACE_SETTLE_TURNS;
    const check = () => {
      // Work that joined since this check began has its own emptying, which
      // starts a check of its own.
      if (this.#crossSpaceAdditions !== additions) return;
      if (--turns > 0) {
        queueMicrotask(check);
        return;
      }
      const waiters = this.#crossSpaceWaiters;
      this.#crossSpaceWaiters = [];
      for (const resolve of waiters) resolve();
    };
    queueMicrotask(check);
  }

  async #syncImmutableCell<T>(
    cell: Cell<T>,
    space: MemorySpace,
    id: string,
    schema: JSONSchema | undefined,
    scope: CellScope | undefined,
    identity: ScopeKeyIdentity,
  ): Promise<Cell<T>> {
    const memo = this.#immutableValue(id);
    const cacheKey = dataURISyncKey({
      id,
      idHash: memo.idHash,
      schema,
      path: cell.path.map(String),
      space,
      scope,
      scopeKeyIdentity: identity,
    });
    let work = this.#dataURISyncs.get(cacheKey);
    if (work === undefined) {
      work = this.#syncImmutableLinkTargets(
        cell,
        space,
        id,
        memo.value,
        schema,
        scope,
        identity,
      );
      this.#dataURISyncs.set(cacheKey, work);
    }
    await work;
    return cell;
  }

  /** Returns the native snapshot or a legacy value decoded and hashed on first use. */
  #immutableValue(id: string): { idHash: string; value: unknown } {
    if (isImmutableCellId(id)) {
      return { idHash: id, value: inlineCellValue(id) };
    }
    let entry = this.#dataUriMemo.get(id);
    if (entry === undefined) {
      entry = { idHash: hashStringOf(id), value: inlineCellValue(id as URI) };
      if (dataUriMemoWeight(id) <= DATA_URI_MEMO_MAX_ENTRY_WEIGHT) {
        this.#dataUriMemo.put(id, entry);
      }
    }
    return entry;
  }

  async #syncImmutableLinkTargets<T>(
    cell: Cell<T>,
    space: MemorySpace,
    id: string,
    decoded: unknown,
    schema: JSONSchema | undefined,
    scope: CellScope | undefined,
    identity: ScopeKeyIdentity,
  ): Promise<void> {
    let value: unknown = decoded;
    for (const segment of [...cell.path.map(String)]) {
      if (!isObjectOrArray(value)) {
        return;
      }
      value = (value as Record<string, unknown>)[segment];
    }

    const base: NormalizedLink = {
      space,
      id: id as any,
      scope: normalizeCellScope(scope),
      path: [],
    };
    const promises: Promise<unknown>[] = [];
    this.#collectLinkedCellSyncs(
      value,
      base,
      schema,
      promises,
      new Set(),
      identity,
    );
    if (promises.length > 0) {
      await Promise.all(promises);
    }
  }

  /**
   * Walks `value` for cell links and pushes a pending provider sync of each
   * linked document onto `promises`, under the schema a read at the link's
   * place in `schema` would cross it with: the reader's sub-schema, which the
   * link's own schema cannot widen (`combineSchemaForLink`). Each link goes
   * through `#syncLinkTarget`, which crosses a link into an immutable document
   * locally rather than sending it. `seen` holds the current ancestors; completed
   * visits are memoized by value, base, schema, and principal context. A served run's
   * `identity` names that principal's instance of each scoped target
   * (server-execution v2 stage A), as `syncCell` does for a stored
   * document.
   *
   * A schema that is not deep-frozen is interned, and so frozen in place,
   * before the walk reads it. The memo's key holds the schema's hash, and
   * the schema of each child is derived from its parent's, so a mutable
   * schema costs a hash at every record the walk descends, where an interned
   * one is hashed once and its derivations come from the derivation cache,
   * interned themselves.
   */
  #collectLinkedCellSyncs(
    value: unknown,
    base: NormalizedLink,
    schema: JSONSchema | undefined,
    promises: Promise<unknown>[],
    seen: Set<unknown>,
    identity?: ScopeKeyIdentity,
    completed = new WeakMap<object, Set<string>>(),
  ): void {
    if (value === null || value === undefined || seen.has(value)) {
      return;
    }
    if (typeof value !== "object") {
      return;
    }
    if (isObjectOrArray(schema) && !isDeepFrozen(schema)) {
      schema = internSchema(schema);
    }
    const context = JSON.stringify([
      base.id,
      base.space,
      base.scope,
      base.path,
      hashStringOf(schema),
      identity,
    ]);
    if (completed.get(value)?.has(context)) return;
    seen.add(value);
    let succeeded = true;
    // A shared frozen node can occur under different schemas and origins.
    // Guard ancestors, not all previously visited identities: each occurrence
    // must contribute the reads its own schema requests.
    try {
      if (isPrimitiveCellLink(value)) {
        // A position the reader declares a stream names a document that holds
        // no value a read uses, whatever the link's own schema says of it.
        if (ContextualFlowControl.declaresStream(schema)) return;
        const link = parseLinkPrimitive(value, base);
        if (link.id === undefined) return;
        this.#syncLinkTarget(
          { ...link, id: link.id },
          base,
          combineOptionalSchema(schema, link.schema),
          promises,
          seen,
          identity,
          completed,
        );
        return;
      }

      if (Array.isArray(value)) {
        for (let i = 0; i < value.length; i++) {
          const item = value[i];
          const itemSchema = schema
            ? ContextualFlowControl.getSchemaAtPath(schema, [String(i)])
            : undefined;
          this.#collectLinkedCellSyncs(
            item,
            base,
            itemSchema,
            promises,
            seen,
            identity,
            completed,
          );
        }
        return;
      }

      // TODO(danfuzz): the walk stops at a `FabricSpecialObject`, so a cell link
      // held inside a `FabricInstance` reconstructed from the data URI is never
      // found here and its target document is never synced — the later read
      // finds it absent. (Stopping at a `FabricPrimitive` costs nothing; it is a
      // leaf.)
      if (isKeyableObjectOrArray(value)) {
        for (const key of Object.keys(value)) {
          const child = value[key];
          if (!isObjectOrArray(child)) {
            continue;
          }
          const childSchema = schema
            ? ContextualFlowControl.getSchemaAtPath(schema, [key])
            : undefined;
          this.#collectLinkedCellSyncs(
            child,
            base,
            childSchema,
            promises,
            seen,
            identity,
            completed,
          );
        }
      }
    } catch (error) {
      succeeded = false;
      throw error;
    } finally {
      seen.delete(value);
      if (succeeded) {
        let contexts = completed.get(value);
        if (contexts === undefined) completed.set(value, contexts = new Set());
        contexts.add(context);
      }
    }
  }

  /**
   * Syncs the document `link` names under `schema`, the schema a read
   * crosses the link with. A link into an immutable document is walked
   * locally instead: the walk descends the link's path through the
   * document's value, and a link it meets on the way is followed with the
   * rest of the path appended, so a stand-in holding a caller's cell at
   * `def` reaches the store for a binding of `def.next` as the read does.
   * The reader's schema describes the value at the end of the path, so a
   * link met earlier contributes its own schema narrowed to the rest of the
   * path, the way `Cell.key()` narrows a schema it walks past.
   */
  #syncLinkTarget(
    link: NormalizedLink & { id: URI },
    base: NormalizedLink,
    schema: JSONSchema | undefined,
    promises: Promise<unknown>[],
    seen: Set<unknown>,
    identity: ScopeKeyIdentity | undefined,
    completed: WeakMap<object, Set<string>>,
  ): void {
    const space = link.space ?? base.space!;
    // A handle with no declared value shape transfers only its
    // address. Loading its target requires a read through that handle.
    if (
      !hasInlineCellScheme(link.id) && link.overwrite !== "redirect" &&
      isUnknownCellSchema(schema)
    ) return;
    // A link that declares a stream names a document that holds no value: a
    // send to it is an event the store appends, and nothing reads the
    // document through the link. Syncing it under the stream's event schema
    // delivers nothing and costs a root carrying that schema per stream.
    if (ContextualFlowControl.declaresStream(schema)) return;
    const scope = normalizeCellScope(link.scope as CellScope | undefined);
    if (hasInlineCellScheme(link.id)) {
      const dataBase: NormalizedLink & { id: URI } = {
        space,
        id: link.id,
        scope,
        path: [],
      };
      const segments = link.path.map((segment) => segment.toString());
      let target: unknown = this.#immutableValue(link.id).value;
      for (let i = 0; i < segments.length; i++) {
        if (isPrimitiveCellLink(target)) {
          const inner = parseLinkPrimitive(target, dataBase);
          const remaining = segments.slice(i);
          const innerSchema = inner.schema === undefined
            ? undefined
            : ContextualFlowControl.getSchemaAtPath(inner.schema, remaining);
          this.#syncLinkTarget(
            {
              ...inner,
              path: [...inner.path, ...remaining],
            },
            dataBase,
            combineOptionalSchema(schema, innerSchema),
            promises,
            seen,
            identity,
            completed,
          );
          return;
        }
        // TODO(danfuzz): the descent stops at a `FabricSpecialObject`, so a
        // path through a `FabricInstance` held in the document ends here and
        // the link past it is never synced.
        if (!isKeyableObjectOrArray(target)) return;
        target = (target as Record<string, unknown>)[segments[i]];
      }
      this.#collectLinkedCellSyncs(
        target,
        dataBase,
        schema,
        promises,
        seen,
        identity,
        completed,
      );
      return;
    }
    const instance = this.#foreignInstanceKey(scope, identity);
    promises.push(
      this.#trackPendingProviderSync(
        {
          space,
          scope,
          id: link.id,
          ...(instance !== undefined ? { scopeKey: instance } : {}),
        },
        identity,
        () =>
          this.open(space).sync(
            link.id,
            {
              path: link.path.map((segment) => segment.toString()),
              // A reader that takes a handle at the link asks for the
              // document under the handle's own schema, the wrapper removed:
              // a selector carrying the wrapper, or none, describes a
              // reference, which the serving replica delivers once and
              // never keeps current, while the handle's reads want the
              // value as it changes.
              schema: selectorSchemaForLink(schema),
            },
            scope,
            instance,
          ),
      ),
    );
  }

  //
  // Static members
  //

  /** Opens a manager over `options`, with a session factory for its host. */
  static open(options: Options) {
    const dynamicHosts = new Map<string, string>();
    const manager = new this(
      options,
      new RemoteSessionFactory(
        createStorageAddressResolver(
          options.memoryHost,
          options.spaceHostMap,
          dynamicHosts,
        ),
        options.as,
        options.createSocket,
        options.clientBuild,
        options.demand,
      ),
    );
    manager.#dynamicHosts = dynamicHosts;
    return manager;
  }
}

type ProviderRouteState = {
  generation: number;
  writeIssuedGeneration?: number;
};

type OpenedSpaceSession = {
  client: SessionConnection;
  session: MemoryV2Client.SpaceSession;
};

type ProviderOptions = {
  /** Whether session documents live only in the owning runtime. */
  localSessionDocuments?: () => boolean;
  as: Signer;
  space: MemorySpace;
  settings: IRemoteStorageProviderSettings;
  subscription: IStorageSubscription;
  onAccessChange?: (error: Error | undefined) => void;

  /**
   * Called when the memory server answers an open of the session, admitting
   * or refusing it, after the answer is recorded.
   */
  onSessionAnswered?: () => void;

  /** Registers operation writes with the manager's durability barrier. */
  trackPendingCommit?: (promise: Promise<unknown>) => void;

  /** Called when the space's memory session is replaced on reconnect. */
  onSessionReplaced?: () => void;

  /**
   * Called when the newest seq of the space the replica's session has
   * learned of moves forward; see `SpaceSession.subscribeServerSeq()`.
   */
  onServerSeq?: (serverSeq: number) => void;

  /** Called when `sessionError()` starts reporting `error`. */
  onSessionError?: (error: Error) => void;

  /**
   * The owning manager's authenticated session identity
   * (IStorageManager.scopeKeyIdentity) — what the replica's notification
   * differentials resolve scoped change addresses against.
   */
  scopeKeyIdentity: () => ScopeKeyIdentity;

  routeState: ProviderRouteState;
  createSession: (
    routeGeneration: number,
    routeSignal: AbortSignal,
  ) => Promise<OpenedSpaceSession>;
  syncReplayDependencies: (
    document: EntityDocument | undefined,
  ) => Promise<Error | undefined>;

  /** Late-bound: resolves to the Runtime's telemetry bus once attached. */
  getTelemetry?: () => TelemetrySink | undefined;

  /** The LT9 event-intent persistence seam (see Options). */
  eventAppendQueueStore?: EventAppendQueueStore;

  /** OW27 per-stream send pacing (see Options). */
  eventAppendPacing?: EventAppendPacing | false;

  /** Server-execution v2 Phase 5 (protocol.md §2's grant-scoped read):
   * set on a SERVING manager's FOREIGN-space providers. A scoped
   * (user/session) read against such a provider is admitted when it
   * names an actor's instance and `foreignScopedReadGrant` grants that
   * actor READ on the space, and REFUSES loudly otherwise, instead of
   * shipping an unnamed scoped root the memory server would resolve
   * against the delegating service envelope — the silent-empty-instance
   * trap. Space-scope foreign reads (the §2b free-read row) are
   * unaffected. */
  gateForeignScopedReads?: boolean;

  /** The read authority probe for this provider's space, resolved at each
   * use so one installed after the provider opened still decides its
   * reads; resolving to `undefined` refuses every gated read. */
  foreignScopedReadGrant?: () =>
    | ((principal: string) => ReturnType<ForeignScopedReadGrant>)
    | undefined;

  /** The manager's store read-through for this space, resolved at each
   * use so an install after the replica was built still takes effect
   * (see IStorageManager.installStoreReadThrough). Absent or resolving
   * to `undefined`: every load goes over the session. */
  storeReadThrough?: () => StoreReadThrough | undefined;

  /**
   * Kicks the loads a frame's crossings name (`SessionSync.crossings`): the
   * documents in other spaces the server's walk followed links to, each
   * under the selector the read needed, registered as pending loads for a
   * caller to await. Absent: a frame's crossings are not acted on.
   */
  loadCrossings?: (crossings: readonly SyncCrossing[]) => void;

  /**
   * Whether something in the runtime reads the document at `address`.
   * Absent: nothing does, beyond the replica's own sinks and pending writes.
   */
  isRead?: (address: LocalDocAddress) => boolean;

  /** Called with the documents a frame removed and the replica dropped. */
  onDocumentsDropped?: (addresses: readonly LocalDocAddress[]) => void;
};

type SpaceReplicaOptions = Omit<ProviderOptions, "createSession"> & {
  routeGeneration: number;
  createSession: () => Promise<OpenedSpaceSession>;

  /**
   * Called, as `releaseUnread()` decides, with the roots whose watches it
   * removes.
   */
  onWatchesReleased?: (roots: readonly WatchAddress[]) => void;

  /**
   * Watches `address` on its own, with a selector that follows no links, as a
   * read the replica's owner records: a release pass watches each document it
   * holds this way before removing the watches that covered it.
   */
  watchDocument: (
    address: LocalDocAddress,
  ) => Promise<Result<Unit, Error>>;

  /**
   * The documents the replica's owner watches for as long as the space is
   * open (`Provider.syncWhileOpen()`). The replica keeps each through its
   * release passes and counts none as a use of the space. Absent: there are
   * none.
   */
  keptWhileOpen?: () => Iterable<LocalDocAddress>;
};

/**
 * The watches a replica holds on its session for the documents rooted at one
 * address, by watch id, and the release pass in which that address was last
 * pulled.
 */
/** The local address of a document a frame removes. */
const removedAddress = (
  remove: SessionSync["removes"][number],
): LocalDocAddress => ({
  id: remove.id as URI,
  scope: remove.scope,
  ...(remove.scopeKey !== undefined ? { scopeKey: remove.scopeKey } : {}),
});

type RootWatches = {
  address: WatchAddress;

  /** The address's doc key (`docKey()`). */
  key: string;

  watches: Map<string, SchemaPathSelector>;
  pulledInPass: number;
};

type ProviderSyncRequest = {
  uri: URI;
  selector: SchemaPathSelector;
  scope?: CellScope;

  /** The explicit instance an instance-named load targets (stage A). */
  instance?: ScopeKey;
};

type ProviderOperationSubscription = {
  query: Omit<OperationFieldQuery, "principal" | "sessionId">;
  callback: (snapshot: OperationFieldSnapshot) => void;
  cancel?: Cancel;
  install?: Promise<void>;
  closed: boolean;
};

/**
 * One presence membership the provider holds across replica replacements:
 * the room and observer the consumer gave it, and the membership on the
 * current replica's session. The record the replacement's session is given
 * again is the room's, held by the provider, since every membership of a
 * room shares one.
 */
type ProviderPresenceMembership = {
  room: string;
  observer: (event: MemoryV2Client.PresenceEvent) => void;

  /** The membership on the current replica, until a replacement retires it. */
  inner?: MemoryV2Client.PresenceMembership;

  install?: Promise<void>;
  closed: boolean;
};

/**
 * Minimal marker sink — structurally the Runtime's `RuntimeTelemetry`.
 * Kept structural (type-only import) so the storage layer takes no runtime
 * dependency on the telemetry module.
 */
type TelemetrySink = { submit(marker: RuntimeTelemetryMarker): void };

class Provider
  implements
    IStorageProvider,
    IOperationStorageCapability,
    IPresenceStorageCapability {
  replica: SpaceReplica;

  /**
   * Registered reads to replay when a provisional replica is replaced, keyed by
   * document and then by the normalized selector. A normalized selector is
   * either the shared rejecting selector or an interned canonical instance, and
   * the entry holds it, so structurally equal selectors are the same object
   * here and identity separates them exactly.
   */
  #syncRequests = new Map<
    string,
    Map<SchemaPathSelector, ProviderSyncRequest>
  >();

  /**
   * Documents `syncWhileOpen()` loaded, keyed as `#syncRequests` is. They
   * belong to the provider, so a replacement replica keeps them too.
   */
  #keptWhileOpen = new Map<string, LocalDocAddress>();

  #destroyed = false;

  /** The retry `retryAccess()` last started, which the next one waits for. */
  #retrying: Promise<void> = Promise.resolve();

  #routeAbort = new AbortController();
  #operationSubscriptions = new Set<ProviderOperationSubscription>();
  #serverSeqObservers = new Set<(serverSeq: number) => void>();
  #presenceMemberships = new Set<ProviderPresenceMembership>();

  /**
   * The last publication per room, republished on a replacement's session.
   * Kept per room rather than per membership: every membership of a room
   * shares one record, so the latest across them is what stands.
   */
  #presencePublications = new Map<string, PresencePublication>();

  constructor(
    readonly options: ProviderOptions,
  ) {
    this.replica = this.#createReplica();
  }

  /** Whether `destroy()` or `destroyNow()` has begun tearing this down. */
  get destroyed(): boolean {
    return this.#destroyed;
  }

  #createReplica(): SpaceReplica {
    const routeGeneration = this.options.routeState.generation;
    const routeSignal = this.#routeAbort.signal;
    return new SpaceReplica({
      ...this.options,
      routeGeneration,
      createSession: () =>
        this.options.createSession(routeGeneration, routeSignal),
      // Recorded like any other read, so a replacement replica watches it.
      watchDocument: (address) =>
        this.sync(
          address.id,
          { path: [], schema: false },
          address.scope,
          address.scopeKey,
        ),
      keptWhileOpen: () => this.#keptWhileOpen.values(),
      // Observers belong to the provider, so a replacement replica's session
      // reports to the same ones.
      onServerSeq: (serverSeq) => {
        for (const observer of [...this.#serverSeqObservers]) {
          try {
            observer(serverSeq);
          } catch (cause) {
            console.error("server-seq subscriber threw:", cause);
          }
        }
      },
      // A released root is not read again on a replacement replica.
      onWatchesReleased: (roots) => {
        for (const root of roots) {
          this.#syncRequests.delete(
            docKey(root.id, root.scopeKey ?? normalizeCellScope(root.scope)),
          );
        }
      },
    });
  }

  send(
    batch: { uri: URI; value: EntityDocument | undefined }[],
  ): Promise<Result<Unit, Error>> {
    return this.replica.send(batch.map(({ uri, value }) => ({
      uri,
      document: value,
    }))) as Promise<Result<Unit, Error>>;
  }

  sync(
    uri: URI,
    selector?: SchemaPathSelector,
    scope?: CellScope,
    instance?: ScopeKey,
  ): Promise<Result<Unit, Error>> {
    // Externalization happens where requests enter, so request dedup, watch
    // ids, and session-resume replay all see one selector form.
    const normalizedSelector = externalizeSyncSelector(
      normalizeSyncSelector(selector),
      (hash) => this.replica.isContentAddressedDocPersisted(hash),
    );
    // Replay requests are per (doc, instance): an instance-named load
    // (stage A) must replay as that instance on a replacement replica.
    const key = docKey(uri, instance ?? normalizeCellScope(scope));
    let requests = this.#syncRequests.get(key);
    if (requests === undefined) {
      requests = new Map();
      this.#syncRequests.set(key, requests);
    }
    requests.set(normalizedSelector, {
      uri,
      selector: normalizedSelector,
      scope,
      ...(instance !== undefined ? { instance } : {}),
    });
    return this.replica.sync(
      uri,
      normalizedSelector,
      scope,
      instance,
    ) as Promise<
      Result<Unit, Error>
    >;
  }

  /** @inheritDoc */
  syncWhileOpen(
    uri: URI,
    selector?: SchemaPathSelector,
    scope?: CellScope,
  ): Promise<Result<Unit, Error>> {
    // Recorded before the load, so a release pass that runs while the load
    // is on its way already keeps the document.
    this.#keptWhileOpen.set(docKey(uri, normalizeCellScope(scope)), {
      id: uri,
      scope,
    });
    return this.sync(uri, selector, scope);
  }

  /** See {@link SpaceReplica.unexaminedAbsences}. */
  unexaminedAbsences(
    source: IStorageTransaction | undefined,
  ): readonly UnexaminedAbsence[] {
    return this.replica.unexaminedAbsences(source);
  }

  /** See {@link SpaceReplica.presentCount}. */
  presentCount(absences: readonly UnexaminedAbsence[]): number {
    return this.replica.presentCount(absences);
  }

  /** See {@link SpaceReplica.stillUnexamined}. */
  stillUnexamined(
    absences: readonly UnexaminedAbsence[],
  ): UnexaminedAbsence[] {
    return this.replica.stillUnexamined(absences);
  }

  /** See {@link SpaceReplica.storeReportedAbsent}. */
  storeReportedAbsent(
    address: { id: URI; scope?: CellScope },
    identity?: ScopeKeyIdentity,
  ): boolean {
    return this.replica.storeReportedAbsent(address, identity);
  }

  /** See {@link SpaceReplica.readStoreAbsenceAgain}. */
  readStoreAbsenceAgain(
    address: { id: URI; scope?: CellScope },
    identity?: ScopeKeyIdentity,
  ): boolean | undefined {
    return this.replica.readStoreAbsenceAgain(address, identity);
  }

  async #replaySync(
    replica: SpaceReplica,
    uri: URI,
    selector: SchemaPathSelector,
    scope?: CellScope,
    instance?: ScopeKey,
  ): Promise<Result<Unit, PullError>> {
    const result = await replica.sync(uri, selector, scope, instance);
    if (result.error !== undefined || uri.startsWith("cid:")) {
      return result;
    }
    const dependencyFailure = await this.options.syncReplayDependencies(
      replica.getDocument(uri, scope),
    );
    return dependencyFailure === undefined
      ? result
      : { error: dependencyFailure as PullError };
  }

  #followReplacement<T>(
    read: (replica: SpaceReplica) => Promise<T>,
  ): Promise<T> {
    const replica = this.replica;
    return read(replica).then(
      (result) =>
        this.replica !== replica && !this.#destroyed
          ? read(this.replica)
          : result,
      (error) => {
        if (this.replica !== replica && !this.#destroyed) {
          return read(this.replica);
        }
        throw error;
      },
    );
  }

  /** See `SpaceReplica.declaredSpaceKind()`. */
  declaredSpaceKind(): Promise<MemoryV2Client.DeclaredSpaceKind | undefined> {
    return this.#followReplacement((replica) => replica.declaredSpaceKind());
  }

  operationCodecs(): Promise<readonly string[]> {
    return this.#followReplacement((replica) => replica.operationCodecs());
  }

  queryOperationField(
    query: Omit<OperationFieldQuery, "principal" | "sessionId">,
  ): Promise<OperationFieldSnapshot> {
    return this.#followReplacement((replica) =>
      replica.queryOperationField(query)
    );
  }

  applyOperation(operation: ApplyOpOperation): Promise<ApplyOpResolution> {
    const commit = this.#followReplacement((replica) =>
      replica.applyOperation(operation)
    );
    this.options.trackPendingCommit?.(commit);
    return commit;
  }

  releaseOperationField(operation: ReleaseOpFieldOperation): Promise<void> {
    const commit = this.#followReplacement((replica) =>
      replica.releaseOperationField(operation)
    );
    this.options.trackPendingCommit?.(commit);
    return commit;
  }

  /**
   * Sends `report` on the current replica's session, best-effort (memory-v2
   * `04-protocol.md` §4.14); a closed provider sends nothing.
   */
  sendReport(report: SessionReport): void {
    void this.replica.sendReport(report);
  }

  async joinPresenceRoom(
    room: string,
    observer: (event: MemoryV2Client.PresenceEvent) => void,
  ): Promise<MemoryV2Client.PresenceMembership> {
    if (this.#destroyed) throw new Error("memory provider closed");
    const membership: ProviderPresenceMembership = {
      room,
      observer,
      closed: false,
    };
    this.#presenceMemberships.add(membership);
    try {
      await this.#ensurePresenceMembership(membership);
    } catch (error) {
      this.#forgetPresenceMembership(membership);
      throw error;
    }
    if (membership.closed || this.#destroyed) {
      throw new Error("memory provider closed");
    }
    return {
      get participantId() {
        return membership.inner?.participantId ?? "";
      },
      publish: (publication) => {
        if (membership.closed) return;
        validatePresencePublication(publication);
        this.#presencePublications.set(room, publication);
        membership.inner?.publish(publication);
      },
      leave: async () => {
        if (membership.closed) return;
        this.#forgetPresenceMembership(membership);
        await membership.inner?.leave();
      },
    };
  }

  /**
   * Closes the membership and drops it, and with the room's last membership
   * the room's record, so that a later join does not republish a record no
   * member of the room made.
   */
  #forgetPresenceMembership(membership: ProviderPresenceMembership): void {
    membership.closed = true;
    this.#presenceMemberships.delete(membership);
    if (
      ![...this.#presenceMemberships].some((other) =>
        other.room === membership.room
      )
    ) {
      this.#presencePublications.delete(membership.room);
    }
  }

  #ensurePresenceMembership(
    membership: ProviderPresenceMembership,
  ): Promise<void> {
    if (membership.install !== undefined) return membership.install;
    const install = this.#installPresenceMembership(membership);
    membership.install = install;
    const clear = () => {
      if (membership.install === install) membership.install = undefined;
    };
    install.then(clear, clear);
    return install;
  }

  async #installPresenceMembership(
    membership: ProviderPresenceMembership,
  ): Promise<void> {
    while (!membership.closed && !this.#destroyed) {
      const replica = this.replica;
      let inner: MemoryV2Client.PresenceMembership;
      try {
        inner = await replica.joinPresenceRoom(
          membership.room,
          (event) => this.#forwardPresence(membership, replica, event),
        );
      } catch (error) {
        if (replica !== this.replica && !this.#destroyed) continue;
        throw error;
      }
      if (membership.closed || this.#destroyed) {
        void inner.leave();
        return;
      }
      if (replica !== this.replica) {
        void inner.leave();
        continue;
      }
      membership.inner = inner;
      const latest = this.#presencePublications.get(membership.room);
      if (latest !== undefined) inner.publish(latest);
      return;
    }
  }

  /**
   * Forwards a room event to the consumer. Nothing from a replica that has
   * been replaced is forwarded: its failure is the replacement's to make
   * good, with the snapshot its own join delivers, and any other event of
   * its would be a view the replacement's snapshot has superseded.
   */
  #forwardPresence(
    membership: ProviderPresenceMembership,
    replica: SpaceReplica,
    event: MemoryV2Client.PresenceEvent,
  ): void {
    if (membership.closed) return;
    if (replica !== this.replica && !this.#destroyed) return;
    membership.observer(event);
  }

  async subscribeOperationField(
    query: Omit<OperationFieldQuery, "principal" | "sessionId">,
    callback: (snapshot: OperationFieldSnapshot) => void,
  ): Promise<Cancel> {
    if (this.#destroyed) throw new Error("memory provider closed");
    const subscription: ProviderOperationSubscription = {
      query,
      callback,
      closed: false,
    };
    this.#operationSubscriptions.add(subscription);
    try {
      await this.#ensureOperationSubscription(subscription);
    } catch (error) {
      subscription.closed = true;
      this.#operationSubscriptions.delete(subscription);
      throw error;
    }
    if (subscription.closed || this.#destroyed) {
      throw new Error("memory provider closed");
    }
    return () => {
      if (subscription.closed) return;
      subscription.closed = true;
      this.#operationSubscriptions.delete(subscription);
      subscription.cancel?.();
      subscription.cancel = undefined;
    };
  }

  #ensureOperationSubscription(
    subscription: ProviderOperationSubscription,
  ): Promise<void> {
    if (subscription.install !== undefined) return subscription.install;
    const install = this.#installOperationSubscription(subscription);
    subscription.install = install;
    const clear = () => {
      if (subscription.install === install) subscription.install = undefined;
    };
    install.then(clear, clear);
    return install;
  }

  async #installOperationSubscription(
    subscription: ProviderOperationSubscription,
  ): Promise<void> {
    while (!subscription.closed && !this.#destroyed) {
      const replica = this.replica;
      let cancel: Cancel;
      try {
        cancel = await replica.subscribeOperationField(
          subscription.query,
          subscription.callback,
        );
      } catch (error) {
        if (replica !== this.replica && !this.#destroyed) continue;
        throw error;
      }
      if (subscription.closed || this.#destroyed) {
        cancel();
        return;
      }
      if (replica !== this.replica) {
        cancel();
        continue;
      }
      subscription.cancel?.();
      subscription.cancel = cancel;
      return;
    }
  }

  canReplaceProvisionalReplica(): boolean {
    const { generation, writeIssuedGeneration } = this.options.routeState;
    return writeIssuedGeneration !== generation;
  }

  async replaceProvisionalReplica(): Promise<void> {
    if (this.#destroyed) {
      return;
    }
    const previous = this.replica;
    this.#routeAbort.abort(new Error("memory replica route replaced"));
    this.options.routeState.generation++;
    this.#routeAbort = new AbortController();
    const replacement = this.#createReplica();
    previous.transferLocalSessionStateTo(replacement);
    this.replica = replacement;
    for (const subscription of this.#operationSubscriptions) {
      subscription.cancel?.();
      subscription.cancel = undefined;
    }
    // The old session's memberships end with it; each is joined again on
    // the replacement, which hands the consumer a fresh snapshot.
    for (const membership of this.#presenceMemberships) {
      membership.inner = undefined;
    }
    previous.redirectOverlappingReadsTo((uri, selector, scope, instance) =>
      this.#replaySync(replacement, uri, selector, scope, instance)
    );
    previous.reset();
    previous.closeNow();
    const requests = [...this.#syncRequests.values()]
      .flatMap((bySelector) => [...bySelector.values()]);
    await Promise.all([
      ...requests.map(({ uri, selector, scope, instance }) =>
        this.#replaySync(replacement, uri, selector, scope, instance)
      ),
      ...[...this.#operationSubscriptions].map((subscription) =>
        this.#ensureOperationSubscription(subscription)
      ),
      ...[...this.#presenceMemberships].map((membership) =>
        this.#ensurePresenceMembership(membership)
      ),
    ]);
  }

  synced(): Promise<void> {
    return this.#followReplacement((replica) => replica.synced());
  }

  /** See SpaceReplica.inputSynced (stage F's serving-loop barrier). */
  inputSynced(): Promise<void> {
    return this.#followReplacement((replica) => replica.inputSynced());
  }

  /** See SpaceReplica.framesApplied. */
  framesApplied(): Promise<void> {
    return this.#followReplacement((replica) => replica.framesApplied());
  }

  authorizationError(): Error | undefined {
    return this.replica.authorizationError();
  }

  /** See SpaceReplica.sessionAnswered. */
  sessionAnswered(): boolean {
    return this.replica.sessionAnswered();
  }

  /**
   * Whether nothing uses this provider: no operation subscription or
   * presence membership is open through it, and nothing uses its replica
   * (`SpaceReplica.isUnused()`).
   */
  isUnused(): boolean {
    return !this.#destroyed && this.#operationSubscriptions.size === 0 &&
      this.#presenceMemberships.size === 0 &&
      // Someone following the space's history is using it.
      this.#serverSeqObservers.size === 0 && this.replica.isUnused();
  }

  ensureSession(): Promise<void> {
    return this.#followReplacement((replica) => replica.ensureSession());
  }

  /** See SpaceReplica.restoreSession. */
  restoreSession(): Promise<void> {
    return this.#followReplacement((replica) => replica.restoreSession());
  }

  /** See SpaceReplica.noteAclChanged (THE SESSION REMOUNT's latch). Only
   *  the CURRENT replica: a replaced one is being torn down. */
  noteAclChanged(): void {
    this.replica.noteAclChanged();
  }

  /**
   * Opens a session on this space again, as an ACL change would, when
   * `owed()` says the memory server refused the last one or its connection
   * never completed a first handshake, and then makes
   * again the loads it refused for want of access. Resolves once the server
   * has decided. A refusal is recorded where the first one was, and does not
   * reject; any other failure, of the open or of a load, rejects, and leaves
   * the refused loads to the next retry. A session that stands is not opened
   * again, though loads it was refused are. Retries run one at a time, so
   * two that start together open the session once: the later decides after
   * the earlier, on the session it left.
   */
  retryAccess(owed: () => boolean): Promise<void> {
    const retry = this.#retrying.catch(() => {}).then(() =>
      this.#retryAccessOnce(owed)
    );
    this.#retrying = retry;
    return retry;
  }

  /** Helper for `retryAccess()`, which makes one retry. */
  async #retryAccessOnce(owed: () => boolean): Promise<void> {
    // An open already in flight may be decided on the access list as it
    // stood before this call, so the retry waits for it before deciding
    // anything.
    await this.#followReplacement((replica) => replica.sessionSettled());
    if (this.#destroyed) return;
    // Arming the latch on a session that stands would remount it the next
    // time some other verdict ended it.
    if (owed()) {
      this.replica.noteRetryRequested();
      try {
        await this.ensureSession();
      } catch (error) {
        // The session's own failure path has recorded the refusal.
        if (error instanceof Error && isPermanentAuthorizationFailure(error)) {
          return;
        }
        throw error;
      }
    }
    await this.#followReplacement((replica) => replica.repullRefused());
  }

  listEntityIds(): Promise<string[] | undefined> {
    return this.#followReplacement((replica) => replica.listEntityIds());
  }

  listEntityIdPage(
    options: EntityIdListOptions = {},
  ): Promise<EntityIdListResult | undefined> {
    return this.#followReplacement((replica) =>
      replica.listEntityIdPage(options)
    );
  }

  entityIdExists(id: string): Promise<boolean | undefined> {
    return this.#followReplacement((replica) => replica.entityIdExists(id));
  }

  listHistory(
    options?: { branch?: BranchName; before?: number; limit?: number },
  ): Promise<CommitSummary[]> {
    return this.#followReplacement((replica) => replica.listHistory(options));
  }

  /** See `IStorageProvider.subscribeServerSeq`. */
  subscribeServerSeq(observer: (serverSeq: number) => void): () => void {
    this.#serverSeqObservers.add(observer);
    return () => this.#serverSeqObservers.delete(observer);
  }

  listBranches(): Promise<BranchInfo[]> {
    return this.#followReplacement((replica) => replica.listBranches());
  }

  createBranch(
    name: BranchName,
    options?: { parentBranch?: BranchName; forkSeq?: number },
  ): Promise<BranchInfo> {
    return this.#followReplacement((replica) =>
      replica.createBranch(name, options)
    );
  }

  deleteBranch(name: BranchName): Promise<void> {
    return this.#followReplacement((replica) => replica.deleteBranch(name));
  }

  restoreBranch(
    options?: { source?: BranchName; sourceSeq?: number },
  ): Promise<number | undefined> {
    return this.#followReplacement((replica) => replica.restoreBranch(options));
  }

  pullToServerHead(): Promise<void> {
    return this.#followReplacement((replica) => replica.pullToServerHead());
  }

  /** @inheritDoc */
  serverHeadSeq(): Promise<number> {
    return this.#followReplacement((replica) => replica.serverHeadSeq());
  }

  /** @inheritDoc */
  serverAuthoredSeq(head: number): Promise<number | undefined> {
    return this.#followReplacement((replica) =>
      replica.serverAuthoredSeq(head)
    );
  }

  sqliteQuery(
    db: SqliteDbRef,
    sql: string,
    params?: SqliteParamsWire,
    reader?: SqliteQueryReader,
  ): Promise<SqliteQueryResult> {
    return this.#followReplacement((replica) =>
      replica.sqliteQuery(db, sql, params, reader)
    );
  }

  sqliteServerCommitRowLabelEval(): boolean {
    return this.replica.sqliteServerCommitRowLabelEval();
  }

  registerSqliteDiskSource(
    id: string,
    path: string,
  ): Promise<SqliteRegisterDiskSourceResult> {
    return this.replica.registerSqliteDiskSource(id, path);
  }

  get(uri: URI, scope?: CellScope): EntityDocument | undefined {
    return this.replica.getDocument(uri, scope);
  }

  sink(
    uri: URI,
    callback: (value: EntityDocument | undefined) => void,
  ): Cancel {
    return this.replica.sinkDocument(uri, callback);
  }

  /**
   * Like `destroy()`, for a space a release pass releases: first removes the
   * watches the replica still has from its session
   * (`SpaceReplica.removeWatchesForRelease()`), so that the replica that
   * resumes the session loads what it watches, and then hands `resumable`
   * what the session needs to be resumed as it stands once the server has
   * answered.
   */
  async release(
    resumable: (released: ReleasedSession) => void,
  ): Promise<void> {
    if (this.#destroyed) return;
    await this.replica.removeWatchesForRelease();
    // A connection that dropped while the removal was unanswered restored
    // the session, which gave it a new token. A provider destroyed
    // meanwhile belongs to a manager that is closing, which resumes nothing.
    if (this.#destroyed) return;
    const released = this.replica.releasedSession();
    if (released !== undefined) resumable(released);
    await this.destroy();
  }

  async destroy(): Promise<void> {
    if (this.#destroyed) {
      return;
    }
    this.#destroyed = true;
    for (const subscription of this.#operationSubscriptions) {
      subscription.closed = true;
      subscription.cancel?.();
    }
    this.#operationSubscriptions.clear();
    this.#serverSeqObservers.clear();
    this.#routeAbort.abort(new Error("memory replica closed"));
    this.options.routeState.generation++;
    await this.replica.close();
  }

  async destroyNow(): Promise<void> {
    if (!this.#destroyed) {
      this.#destroyed = true;
      for (const subscription of this.#operationSubscriptions) {
        subscription.closed = true;
        subscription.cancel?.();
      }
      this.#operationSubscriptions.clear();
      this.#serverSeqObservers.clear();
      this.#routeAbort.abort(new Error("memory replica closed"));
      this.options.routeState.generation++;
    }
    await this.replica.closeNow();
  }
}

/**
 * The session a released replica left (`SpaceReplica.releasedSession()`),
 * which the next replica of the space resumes.
 */
type ReleasedSession = {
  /** The session's id. */
  sessionId: string;

  /** The session's latest token, which a resume presents. */
  sessionToken?: string;

  /** The server sequence the session had seen. */
  seenSeq: number;

  /** The local sequence the session's next commit takes. */
  nextLocalSeq: number;
};

type WatchAddress = {
  id: URI;
  type: MIME;
  scope?: CellScope;

  /** The explicit instance an instance-named load targets (stage A). */
  scopeKey?: ScopeKey;
};

type SyncTask = {
  entries: [WatchAddress, SchemaPathSelector][];
  promise: Promise<Result<Unit, PullError>>;
};

type WatchRefreshBatch = {
  type: "pull" | "integrate";
  entries: Map<string, [WatchAddress, SchemaPathSelector]>;
  pending: PromiseWithResolvers<Result<Unit, PullError>>;
};

type NativeCommitOperation =
  | {
    op: "set";
    id: URI;
    scope?: CellScope;
    value: EntityDocument;
  }
  | {
    op: "patch";
    id: URI;
    scope?: CellScope;
    patches: PatchOp[];
    value: EntityDocument;
  }
  | { op: "delete"; id: URI; scope?: CellScope };

/**
 * A commit that has been issued (optimistic write applied, verdict not yet
 * settled) and that carries PENDING reads — i.e. its read set depends on
 * another in-flight commit's optimistic state. Tracked in `#inFlightCommits`
 * so that when a dependency's optimistic writes are dropped (`#dropPending`),
 * the dependants can be rejected locally instead of waiting for the server's
 * inevitable "pending dependency not resolved" (CT-1872 1b).
 *
 * Commits with NO pending reads are deliberately never registered: a
 * zero-read mergeable/blind commit is DESIGNED to survive a parent drop (the
 * server materializes its spine via createMissing — CT-1872 1a), and the
 * scheduler-observation batch wrapper carries no reads at all. Cascading
 * either would break intended semantics.
 */
type InFlightCommit = {
  readonly localSeq: number;

  /**
   * The unique localSeqs named by `commit.reads.pending` — every in-flight
   * commit this one's read view sits on (resolution-only lower-layer reads
   * carry the same `localSeq` field, so they contribute here too).
   */
  readonly dependencies: ReadonlySet<number>;

  readonly operations: NativeCommitOperation[];
  readonly source?: IStorageTransaction;
  readonly commit: ClientCommit;

  /** The identity the commit's operations were applied under (a served
   * per-instance run's; absent = the replica's own) — its verdict
   * promotes or drops exactly those instances' pending layers. */
  readonly identity?: ScopeKeyIdentity;

  /**
   * Resolves when a rejection is fabricated locally for this commit (a
   * pending dependency was dropped, or the replica reset). Raced against the
   * server verdict in `#pushCommit`.
   */
  readonly localRejection: PromiseWithResolvers<StorageTransactionRejected>;

  /**
   * Set synchronously BEFORE `localRejection` resolves, so `#pushCommit`'s
   * pre-send checkpoints can observe the rejection without racing the
   * microtask queue. `undefined` means "not locally rejected".
   */
  localRejectionValue?: StorageTransactionRejected;

  /** True once `#pushCommit`'s finally ran — the outcome is finalized and the
   * entry can no longer be cascaded. */
  settled: boolean;
};

/**
 * The replica's local doc key: per scope INSTANCE (server-execution v2
 * stage A — OW17's instance-keyed serving replica; key-vocabulary.md §5).
 * `instance` is the shared `scope_key` — `space`, `user:<p>`,
 * `session:<p>:<s>` — resolved by the caller through
 * {@link SpaceReplica.instanceKey}: from an explicit key (a keyed frame,
 * a keyed address), else from the reading/sealing run's identity, else
 * from the replica's own identity. At cardinality 1 (every client, the
 * whole OFF arm) every key resolves from the replica's own identity, so
 * the re-keyed string partitions the local docs exactly as the scope-NAME
 * string did (key-vocabulary.md §2's argument): nothing distinct merges,
 * nothing merged separates. On a serving runtime the replica can now hold
 * BOTH the service instance and per-principal instances of one doc, and a
 * per-instance run reads and writes ITS instance. The one name-keyed
 * fallback: a scope the identity cannot resolve (an anonymous session's
 * user-scoped read) keys by the scope NAME, exactly as before.
 */
const docKey = (id: URI, instance: string): string => `${instance}\0${id}`;

/** A local address the replica keys: the scope name plus, where the
 * caller knows it, the explicit instance key. */
type LocalDocAddress = { id: URI; scope?: CellScope; scopeKey?: ScopeKey };

/** Whether `failure`, as a pull reports it, is a gated read's refusal. */
const isForeignScopedReadRefusal = (
  failure: unknown,
): failure is IForeignScopedReadRefusedError =>
  typeof failure === "object" && failure !== null &&
  (failure as { name?: unknown }).name === "ForeignScopedReadRefusedError";

/**
 * Whether `failure`, as a pull reports it, is the memory server's refusal of a
 * deleted space: an `AuthorizationError` marked `deleted`, from a refused open
 * or from the revocation of a session open at the deletion (INV-15). A pull
 * reports it as a plain object, so this reads it structurally where
 * `MemoryV2Client.isDeletedSpaceError()` asks for an `Error`.
 */
const isDeletedSpaceRefusal = (failure: unknown): boolean =>
  typeof failure === "object" && failure !== null &&
  (failure as { name?: unknown }).name === "AuthorizationError" &&
  (failure as { deleted?: unknown }).deleted === true;

/**
 * One actor's grant verdict as a replica holds it (`#foreignScopedReadVerdict`):
 * the probe's promise, and its answer once it has one.
 */
type ForeignScopedReadVerdictEntry = {
  settled?: Awaited<ReturnType<ForeignScopedReadGrant>>;
  promise: ReturnType<ForeignScopedReadGrant>;
};

/** What a replica holds about a document it quarantined. */
type QuarantinedDocument = {
  readonly id: string;

  /** The seq of the copy that was quarantined. */
  readonly seq: number;

  /**
   * `healing` while a re-delivery is due or under way, and `unhealed` once
   * there will be none for this copy.
   */
  status: "healing" | "unhealed";

  /** Whether the server has been asked to re-deliver this copy. */
  requested: boolean;

  /** The refusal that ended the re-delivery, if one did. */
  refusal?: PullError;
};

/** The document `upsert` delivers. */
const upsertAddress = (
  upsert: SessionSync["upserts"][number],
): LocalDocAddress => ({
  id: upsert.id as URI,
  scope: upsert.scope,
  ...(upsert.scopeKey !== undefined ? { scopeKey: upsert.scopeKey } : {}),
});

/**
 * Why a document's load failed: the server holds the document, and this replica
 * could not apply the copy it delivered.
 */
class DocumentQuarantinedError extends Error {
  /** Constructs an instance about the document `id`. */
  constructor(id: string) {
    super(`Document ${id} is quarantined, so its load has no value to give`);
    this.name = "DocumentQuarantinedError";
  }
}

/**
 * One space's local replica: the documents the server has confirmed, the
 * local writes pending on them, and the session that keeps the two in step.
 * Exported so that a test holding one as `ISpaceReplica` can narrow to the
 * class.
 */
export class SpaceReplica
  implements
    ISpaceReplica,
    IOperationStorageCapability,
    IPresenceStorageCapability {
  readonly #space: MemorySpace;
  readonly #subscription: IStorageSubscription;
  readonly #scopeKeyIdentity: () => ScopeKeyIdentity;

  /** The replica's OWN instance keys per scope name, resolved once (the
   * manager's identity is stable for the manager's live span — `close()`
   * ends it and the replicas with it): the doc-key hot path resolves an
   * own-identity address with a map lookup, never a per-read
   * `resolveScopeKey`. A scope the identity cannot resolve keys by NAME. */
  #ownInstanceKeys: Map<string, string> | undefined;

  readonly #createSession: () => Promise<{
    client: SessionConnection;
    session: MemoryV2Client.SpaceSession;
  }>;
  #sessionHandle?: Promise<{
    client: SessionConnection;
    session: MemoryV2Client.SpaceSession;
  }>;

  /** The client of the last RESOLVED session handle — for synchronous
   *  capability reads (`sqliteServerCommitRowLabelEval`). */
  #sessionClient?: SessionConnection;

  /** The session of the last RESOLVED handle — read synchronously so
   *  `authorizationError()` can observe a denial that terminated the session
   *  during reconnect, which closes its watch view without a fresh watch result
   *  to record. */
  #sessionSession?: MemoryV2Client.SpaceSession;

  /**
   * The loads the memory server refused this replica for want of access, and
   * the loads that failed because the space's first connection never
   * completed a handshake, by watch id, which `repullRefused()` makes again
   * once a retry is admitted.
   * Nothing else re-asks for them: a refused load leaves no selector behind
   * to cover it, and its readers see no change to run again on.
   */
  readonly #refusedPulls = new Map<
    string,
    [WatchAddress, SchemaPathSelector]
  >();

  /** THE SESSION REMOUNT's latch (see `noteAclChanged` /
   *  `#consumeOwedSessionRemount`): an admitted commit touched this space's
   *  ACL doc, or a host retried the space, so the verdict a terminated
   *  session died of may have changed. Cleared when the owed remount is
   *  consumed — or immediately, when there is no memoized mount to
   *  replace. */
  #aclChangedSinceMount = false;

  /** Set with the latch above when a host asked for a retry
   *  (`noteRetryRequested`): the one reason the latch also releases a first
   *  connection that never completed a handshake. An ACL notice alone does
   *  not, so that only a host's retry dials such a space again. */
  #retryRequestedSinceMount = false;

  #restoringWatches = false;

  readonly #docs = new Map<string, DocumentRecord>();

  /** The sizes read's running measurement of `#docs`; it reads nothing else. */
  readonly #documentSizes = new DocumentSizeEstimate();

  readonly #syncTasks = new Map<string, SyncTask>();
  readonly #commitPromises = new Set<Promise<unknown>>();

  /**
   * Issued-but-unsettled commits that carry pending reads, keyed by `localSeq`.
   * Scanned by `#cascadeDroppedDependency()` when a dependency's optimistic
   * writes are dropped. See the `InFlightCommit` doc for why zero-pending-read
   * commits are never registered.
   */
  readonly #inFlightCommits = new Map<number, InFlightCommit>();

  /**
   * Runs' reads of pending writes here, in a space they wrote nothing to
   * (`sealReads()`): each names, per document, the layers it read, as a
   * sealed commit's pending reads do, and `#cascadeDroppedDependency()`
   * marks it rejected as it would such a commit. A dependent is let go once
   * it is rejected, or once every commit whose layers it read has settled.
   */
  readonly #readDependents = new Set<{
    reads: DependentRead[];
    rejected: boolean;
  }>();

  /**
   * Commits whose rejection verdict is known but whose optimistic layer is
   * still standing in `record.pending`, because `#finalizeRejection()` holds
   * the drop until the conflict read repair completes. `buildReads()` names
   * every layer it finds, so a commit minted in that window names a layer the
   * server will never resolve. Maps the dead `localSeq` to a promise that
   * settles when its drop completes: the pre-send checkpoint rejects such a
   * commit locally and gates its retry on that promise, so the retry rebuilds
   * against the repaired base rather than the dead one.
   */
  readonly #rejectedPendingLayers = new Map<number, Promise<void>>();

  /**
   * Every unsettled commit's outcome promise, keyed by `localSeq` (a superset
   * of `#inFlightCommits`: zero-read commits appear here too). The old-server
   * scalarization hold awaits these for the _omitted_ lower dependencies, and
   * `sealReads()` for the layers a read dependent names — entries are removed
   * on settlement, so an absent key means settled.
   */
  readonly #commitOutcomeBySeq = new Map<
    number,
    Promise<unknown>
  >();

  /**
   * Local-only commit verdicts for origin preconditions. An entry starts
   * false and becomes true on acceptance; callers await its outcome before
   * checking it. Kept for this replica's lifetime because no server commit
   * row can validate a later reference to a local origin.
   */
  readonly #localSessionCommitAccepted = new Map<number, boolean>();

  /**
   * Server verdict promises superseded by a local rejection. Kept _out_ of
   * `#commitPromises` so `synced()` never blocks on a verdict the server may
   * withhold indefinitely; `close()`/`closeNow()` drain the set after client
   * teardown rejects every in-flight request.
   */
  readonly #suppressedVerdicts = new Set<Promise<void>>();

  readonly #syncPromises = new Set<Promise<Result<Unit, PullError>>>();

  /**
   * Schema-hash hydration dedupe (`#hydrateArrivedCfcSchemaRefs()`): hashes
   * whose `cid:` pull is in flight or has succeeded; a failed pull removes its
   * entry so a later frame can retry.
   */
  readonly #kickedCfcSchemaPulls = new Set<string>();

  readonly #updatePromises = new Set<Promise<void>>();
  readonly #sinks = new Map<
    string,
    Set<(document: EntityDocument | undefined) => void>
  >();

  /** How many callbacks `#sinks` holds across every document. */
  #sinkCount = 0;
  readonly #operationSinks = new Map<
    string,
    Set<(snapshot: OperationFieldSnapshot) => void>
  >();
  readonly #operationWatchRemovals = new Map<string, Promise<void>>();
  #watchView: MemoryV2Client.WatchView | null = null;

  /**
   * The specific view instance that `#consumeUpdates()` is iterating. This can
   * diverge from `#watchView` (the client may hand back a fresh view instance
   * on a later refresh while the original consumer keeps running), so teardown
   * must close _this_ view to settle the consumer's pending `next()`. Closing
   * only `#watchView` can leave the consumer's view open, hanging `dispose()`
   * on `Promise.allSettled([...#updatePromises])`.
   */
  #subscribedWatchView: MemoryV2Client.WatchView | null = null;

  #watchSelectorTracker = new SelectorTracker<Result<Unit, PullError>>(
    () => this.#scopeKeyIdentity(),
  );
  #watchedIds = new Set<string>();

  /** The watches this replica added to its session, by the doc key of the
   * root they share. */
  readonly #rootWatches = new Map<string, RootWatches>();

  /** How many release passes (`releaseUnread()`) have begun. */
  #releasePasses = 0;

  /**
   * The documents a release removed while something held them that could not
   * be watched again, by doc key. Each keeps its value, and the next pass
   * watches it again, or drops it if nothing holds it any more, unless a
   * frame for it arrives first.
   */
  readonly #owedWatches = new Map<string, SessionSync["removes"][number]>();

  /**
   * The documents a pushed frame retracted while something held them, by
   * doc key. The server no longer delivers them, and nothing asks it to
   * again: each keeps its value, unwatched, for the holder that read it,
   * and the first pass that finds it held by nothing drops it, unless a
   * frame for it arrives first.
   */
  readonly #retractedHeld = new Map<
    string,
    SessionSync["removes"][number]
  >();

  readonly #isRead: (address: LocalDocAddress) => boolean;
  readonly #onDocumentsDropped:
    | ((addresses: readonly LocalDocAddress[]) => void)
    | undefined;
  readonly #onWatchesReleased:
    | ((roots: readonly WatchAddress[]) => void)
    | undefined;
  readonly #watchDocument: SpaceReplicaOptions["watchDocument"];
  readonly #keptWhileOpen: () => Iterable<LocalDocAddress>;

  /** The store read-through this replica serves misses from (see
   * ProviderOptions.storeReadThrough). */
  readonly #storeReadThrough: () => StoreReadThrough | undefined;
  readonly #localSessionDocuments: () => boolean;

  /** See ProviderOptions.loadCrossings. */
  readonly #loadCrossings:
    | ((crossings: readonly SyncCrossing[]) => void)
    | undefined;

  /**
   * Depth of frame integrations in progress (`#applySessionSync()`). A
   * read made while a frame integrates — the differential checkout's
   * snapshot through `get()`, the arrived-cfc hydration's `getDocument()`
   * — must not start a store read-through, which would integrate a
   * second frame from inside the first; a nonzero depth turns the
   * read-through off for that read.
   */
  #frameApplyDepth = 0;

  /**
   * The documents the frame being integrated snapshots before it applies,
   * and notifies on afterwards: its upserts and removes. A promotion that
   * changes the view for one of them (`#confirmPending`'s splice case) is
   * carried by that notification; one for any other document — a parked
   * accept a marker-only frame applies, or one the frame's entries do not
   * include — is not, and notifies on its own. Unset outside a frame.
   */
  #frameTouchedKeys: ReadonlySet<string> | undefined;

  /**
   * The instances (doc keys) the store read-through has read and found
   * nothing at. No record stands for such an instance — a session's pull
   * that delivered nothing leaves none either, and a transaction's read
   * of it stays an unexamined absence for commit to reconcile — but the
   * store is not asked again until the feed reports a write to it
   * (`integrateStoreWrites()`), which reads it once more.
   */
  readonly #storeAbsences = new Set<string>();

  /**
   * The last `SessionSync` snapshot _absorbed_ for each watched key — its
   * address as the frame named it and the seq and deletedness it carried — kept
   * so the replica can _declare_ its holdings on a reconnect (`holdings()`).
   * Delivery-backed on purpose: `record.confirmed` also advances by local
   * promotion (`#confirmPending()`, an own accepted write extrapolated over the
   * pending base), and a holding declared at a promoted seq would let the
   * server elide the authoritative snapshot at that seq — a `patch` head's
   * merged foreign content the promotion cannot reproduce. Only a frame this
   * replica absorbed writes here.
   */
  readonly #delivered = new Map<
    string,
    {
      id: URI;
      scope: CellScope | undefined;
      scopeKey: ScopeKey | undefined;
      branch: BranchName;
      seq: number;
      deleted: boolean;
    }
  >();

  /**
   * The `toSeq` of the last pushed frame (`MemoryV2Client.isPushedSync`) this
   * replica applied whole. Every frame before it applied too, so each watched
   * document holds every change committed at or below it.
   */
  #completeThroughSeq = 0;

  /**
   * Whether a frame failed to apply, or applied with entries quarantined. A
   * later push carries only what changed after it, so the documents it missed
   * stay behind and no push makes the replica current again until a reset.
   */
  #completeThroughLost = false;

  /**
   * The documents quarantined and not yet applied since, by document key. What
   * `#quarantineHeal` works through, and what `quarantineFailure()` reads.
   */
  readonly #quarantined = new Map<string, QuarantinedDocument>();

  /** The re-delivery of quarantined documents under way, if any. */
  #quarantineHeal: Promise<void> | undefined;

  #nextLocalSeq = 1;

  /** The Phase-3 event-intent queue (events.md §5, LT9), created on the
   * first fire into this space. Owns fired-order discharge and the
   * duplicate-as-delivered classification; its entries are the client's
   * offline event queue. */
  #eventAppendQueue?: EventAppendQueue;

  #eventAppendQueueStore?: EventAppendQueueStore;
  #eventAppendPacing?: EventAppendPacing | false;

  /** Phase 5's producer-side foreign-scoped-read gate (see
   * ProviderOptions.gateForeignScopedReads). */
  #gateForeignScopedReads = false;

  /** The read authority probe for this space, resolved at each use (see
   * ProviderOptions.foreignScopedReadGrant). */
  #foreignScopedReadGrant: NonNullable<
    ProviderOptions["foreignScopedReadGrant"]
  > = () => undefined;

  /** The grant verdicts this provider has asked for, by actor: a settled
   * one answers `foreignScopedReadStanding` and every later read of that
   * actor's instances until word of an access-list change
   * (`noteAclChanged`, which the replica's own watch on the list gives it
   * whichever process the list changed in) asks for each again, the last
   * verdict standing until the new one lands. */
  readonly #foreignScopedReadVerdicts = new Map<
    string,
    ForeignScopedReadVerdictEntry
  >();

  /** The named reads this provider refused, by actor, so that an actor the
   * list comes to grant has them pulled again: nothing else would, since a
   * refused load left no document for a reader's change to re-run on. */
  readonly #refusedScopedAsks = new Map<
    string,
    Map<string, { id: URI; scope: CellScope; scopeKey: ScopeKey }>
  >();

  /** The watch a gated replica holds on this space's access-list document
   * from its first grant ask on (`#watchAccessList`), with the list's
   * confirmed seq as the watch last saw it. */
  #accessListWatch: { cancel: Cancel; seq: number | undefined } | undefined;

  #closed = false;
  readonly #closeSignal = Promise.withResolvers<void>();
  #getTelemetry: () => TelemetrySink | undefined;
  #caughtUpLocalSeq = 0;

  /**
   * Accepted verdicts _parked_ until marker coverage: the server stages a
   * `caughtUpLocalSeq` obligation for every accept, and the client holds the
   * commit's promotion — pending overlay to confirmed mirror — until a frame's
   * marker covers it, so promotion extrapolates over a base that reflects the
   * foreign novelty the accept was applied on top of instead of minting a
   * confirmed state from a stale mirror. Verdicts return inline (the fan-out
   * stays batched); only their state application waits. Applied in ascending
   * `localSeq` order by `noteCaughtUpLocalSeq()`; cleared on reset (the re-pull
   * re-derives the durable state).
   */
  #parkedAccepts = new Map<number, {
    operations: NativeCommitOperation[];
    applied: AppliedCommit;

    /** Resolves when the parked application runs — the commit promise's
     * resolution point (CT-1950): the caller may then act on its
     * subscribed view as one reflecting the committed write. */
    settled: PromiseWithResolvers<void>;
  }>();

  /**
   * Waiters on a parked accept's _application_ (the read-consistency barrier —
   * see `whenApplied()`). Resolved when the parked accept promotes (marker
   * coverage, marker-channel death) or dies with the parked set (reset/close —
   * the re-pull re-derives the durable state, so applied is moot and the waiter
   * must not hang).
   */
  #appliedWaiters = new Map<number, PromiseWithResolvers<void>>();

  /**
   * Foreign novelty whose _visibility_ is still shadowed by own pending writes
   * (the settle input barrier — see `unappliedForeignSeqFloor()` on
   * `ISpaceReplica`): docKey → the set of shadowed inbound seqs. A _set_, not
   * one extremum: the floor must be the doc's _lowest_ hidden seq — every
   * derivation in the wave read the view from before the _earliest_ hidden
   * input, so W may not pass it even when later hidden updates superseded its
   * value — while the own-echo verdict repair must remove _exactly_ its own
   * mis-recorded seq without disturbing genuine foreign shadows folded around
   * it (a single min would be deleted whole, losing them). A shadowed _remove_
   * records the sentinel 1 — the wire carries no seq for removes, so the floor
   * holds W entirely until the shadow clears. Entries are pruned lazily when
   * the doc's pending set empties (promotion, drop, rollback); cleared whole on
   * reset.
   */
  readonly #shadowedForeignSeqs = new Map<string, Set<number>>();

  /**
   * The settle input barrier's _wake_ (`ISpaceReplica.shadowFlipObserver`):
   * invoked synchronously whenever a `#confirmPending()` promotion touched a
   * doc with a standing shadow (flag ON — the flip checkout's own condition),
   * value diff or not: the _floor_ lifts either way, and the floor is what the
   * wake exists for. The `SpaceServer` installs it at activation so a
   * clamped-then-quiet space's catch-up wave runs at the flip instead of
   * waiting out the idle window — the flip is the one input whose dirtiness
   * arrives _without_ a new admitted commit on the host feed (the commit was
   * drained waves ago; only its _visibility_ changed).
   *
   * Initialized _explicitly_ (`= undefined`), as are the two overlay wakes
   * below: the browser worker bundle compiles class fields without define
   * semantics, so an _uninitialized_ field is dropped from the class body and
   * an `"observer" in replica` probe reads false — the overlay's install would
   * silently return and the wake never fire in browsers. The overlay probes by
   * capability method instead, and the initializers keep the fields visible
   * either way.
   */
  shadowFlipObserver: (() => void) | undefined = undefined;

  /**
   * `localSeq` → the store seq its accept committed at (`speculation.md` §4):
   * the overlay destination's retirement floor is that the origin _acked_ and W
   * ≥ that commit's seq, and the ack seq is otherwise consumed by promotion.
   * Bounded (insertion-ordered, oldest pruned) — the overlay only ever asks
   * about recent origins.
   */
  readonly #ackedSeqsByLocalSeq = new Map<number, number>();

  static readonly #MAX_RETAINED_ACK_SEQS = 4096;

  /**
   * `localSeq`s of live _speculative_ sealed commits (`speculation.md` §1/§6),
   * each with the promise its settlement resolves: overlay entries exist only
   * in this process — the client never pushes them — so a _pushed_ commit whose
   * read basis names one can _never_ have that dependency resolve server-side.
   * `#commitOperations()` refuses such an export loudly; membership ends when
   * the speculative commit settles (retirement/withdrawal drops its pending
   * layers first, so no stack names a seq after it leaves this map).
   */
  readonly #speculativeLocalSeqs = new Map<number, Promise<void>>();

  /**
   * The overlay destination's retirement _wake_ for origin accepts
   * (`ISpaceReplica.speculationAckObserver`, `speculation.md` §4): fired when a
   * pushed commit's accept records its ack seq. Without it, an entry whose
   * sweep ran while its origin's verdict was still in flight (blocked on the
   * unacked layer) — and whose covering watermark event therefore passed —
   * would stay pending forever on a then-quiet space: rejected origins cascade
   * into the entry, but _accepted_ origins have no other client-side wake.
   * Guarded at the call site — an observer throw must not corrupt accept
   * settlement.
   */
  speculationAckObserver: (() => void) | undefined = undefined;

  #speculationArrivalObserver:
    | ((arrived: readonly { id: URI; scope?: CellScope }[]) => void)
    | undefined = undefined;
  #caughtUpLocalSeqWaiters: {
    localSeq: number;
    pending: PromiseWithResolvers<void>;
  }[] = [];

  /**
   * docKey → required `caughtUpLocalSeq`. An entry means this id conflicted and
   * is stale until we observe `caughtUpLocalSeq >= value`. Pruned as the runner
   * catches up; only populated while conflict admission control is enabled.
   */
  #staleFloor = new Map<string, number>();

  #queuedWatchRefresh: WatchRefreshBatch | null = null;
  #queuedWatchRefreshScheduled = false;

  /**
   * Number of watch-refresh round trips currently awaiting a response. Capped
   * at `#maxWatchRefreshInFlight()` (1 = single-flight; the concurrent window
   * otherwise) so a large incrementally-discovered wave cannot put an unbounded
   * number of requests on the wire.
   */
  #watchRefreshInFlight = 0;

  /**
   * The current _permanent_ authorization denial for this space (an ACL
   * shortfall, an audience or protocol mismatch), or `null` when the space is
   * authorized. A non-retriable `AuthorizationError` from a watch refresh sets
   * it; a successful refresh clears it; a retriable auth race and a transient
   * transport error leave it untouched, so a blip or token-refresh window does
   * not register as a denial. `authorizationError()` reports it as a throwable
   * error; `synced()` stays silent so a denied cross-space link remains a
   * silent absent read.
   */
  #lastAuthorizationError: IAuthorizationError | null = null;
  #sessionAdmissionError: Error | undefined;
  #onAccessChange?: (error: Error | undefined) => void;
  #onSessionAnswered?: () => void;
  #cancelTermination: Cancel | undefined;
  #onServerSeq?: (serverSeq: number) => void;
  #cancelServerSeq: Cancel | undefined;

  /** The newest seq this replica has reported to `#onServerSeq`. */
  #reportedServerSeq = 0;
  #onSessionReplaced?: () => void;
  #onSessionError?: (error: Error) => void;

  readonly #routeState: ProviderRouteState;
  readonly #routeGeneration: number;
  #replacementRead:
    | ((
      uri: URI,
      selector: SchemaPathSelector,
      scope?: CellScope,
      instance?: ScopeKey,
    ) => Promise<Result<Unit, PullError>>)
    | undefined;

  #viewPlans: readonly ViewPlan[] = [];
  #viewCapabilitySession: MemoryV2Client.SpaceSession | undefined;
  #cancelViewCapabilityLost: Cancel | undefined;
  #viewOwnerVersion = 0;
  #viewOwnerRetired: (() => void) | undefined;
  #viewRevision = 0;
  #viewPlanObservers = new Set<(plans: readonly ViewPlan[]) => void>();

  #localCoverageObservers = new Set<
    (addresses: readonly LocalDocAddress[]) => void
  >();

  #settings: IRemoteStorageProviderSettings;

  constructor(options: SpaceReplicaOptions) {
    this.#space = options.space;
    this.#localSessionDocuments = options.localSessionDocuments ??
      (() => false);
    this.#subscription = options.subscription;
    this.#onAccessChange = options.onAccessChange;
    this.#onSessionAnswered = options.onSessionAnswered;
    this.#onServerSeq = options.onServerSeq;
    this.#onSessionReplaced = options.onSessionReplaced;
    this.#onSessionError = options.onSessionError;
    this.#scopeKeyIdentity = options.scopeKeyIdentity;
    this.#createSession = options.createSession;
    this.#getTelemetry = options.getTelemetry ?? (() => undefined);
    this.#settings = options.settings;
    this.#routeState = options.routeState;
    this.#routeGeneration = options.routeGeneration;
    this.#eventAppendQueueStore = options.eventAppendQueueStore;
    this.#eventAppendPacing = options.eventAppendPacing;
    this.#gateForeignScopedReads = options.gateForeignScopedReads === true;
    this.#foreignScopedReadGrant = options.foreignScopedReadGrant ??
      (() => undefined);
    this.#storeReadThrough = options.storeReadThrough ?? (() => undefined);
    this.#loadCrossings = options.loadCrossings;
    this.#isRead = options.isRead ?? (() => false);
    this.#onDocumentsDropped = options.onDocumentsDropped;
    this.#onWatchesReleased = options.onWatchesReleased;
    this.#watchDocument = options.watchDocument;
    this.#keptWhileOpen = options.keptWhileOpen ?? (() => []);
    // Eager queue init (LT9; verdict blocker, 2026-08-12): a dead
    // predecessor replica's intents in the manager-shared store must
    // discharge WITHOUT waiting for a fresh fire. The constructor's
    // load kicks the drain iff rows exist; an empty load is inert (no
    // session is established until something discharges).
    this.#ensureEventAppendQueue();
  }

  /**
   * The caught-up and stale-floor bookkeeping, the read builder, the
   * session-sync consumer, the watch-set refresh, the session-sync apply
   * step, and the conflict read repair, which a test drives directly. It
   * also reports whether the replica holds a record for a document.
   */
  get accessForTestingOnly(): {
    noteCaughtUpLocalSeq(localSeq: number | undefined): void;
    waitForCaughtUpLocalSeq(localSeq: number): Promise<void>;
    recordStaleFloor(commit: ClientCommit, localSeq: number): void;
    preemptThreshold(commit: ClientCommit): number | undefined;
    buildReads(
      source: IStorageTransaction | undefined,
      localSeq: number,
      identity?: ScopeKeyIdentity,
    ): ClientCommit["reads"];
    consumeUpdates(iterator: AsyncIterator<SessionSync>): Promise<void>;
    refreshWatchSet(
      entries: Iterable<[WatchAddress, SchemaPathSelector]>,
      type?: "pull" | "integrate",
    ): Promise<Result<Unit, PullError>>;
    applySessionSync(sync: SessionSync, type: "pull" | "integrate"): void;
    waitForConflictReadRepair(
      rejection: StorageTransactionRejected,
    ): Promise<void>;
    hasDocumentRecord(
      id: URI,
      scope?: CellScope,
      identity?: ScopeKeyIdentity,
    ): boolean;
    hydrateArrivedCfcSchemaRefs(sync: SessionSync): void;
  } {
    return {
      noteCaughtUpLocalSeq: (localSeq) => this.#noteCaughtUpLocalSeq(localSeq),
      waitForCaughtUpLocalSeq: (localSeq) =>
        this.#waitForCaughtUpLocalSeq(localSeq),
      recordStaleFloor: (commit, localSeq) =>
        this.#recordStaleFloor(commit, localSeq),
      preemptThreshold: (commit) => this.#preemptThreshold(commit),
      buildReads: (source, localSeq, identity) =>
        this.#buildReads(source, localSeq, identity),
      consumeUpdates: (iterator) => this.#consumeUpdates(iterator),
      refreshWatchSet: (entries, type) => this.#refreshWatchSet(entries, type),
      applySessionSync: (sync, type) => this.#applySessionSync(sync, type),
      waitForConflictReadRepair: (rejection) =>
        this.#waitForConflictReadRepair(rejection),
      hasDocumentRecord: (id, scope, identity) =>
        this.#hasDocumentRecord(id, scope, identity),
      hydrateArrivedCfcSchemaRefs: (sync) =>
        this.#hydrateArrivedCfcSchemaRefs(sync),
    };
  }

  /**
   * Observer of authoritative arrivals, called at the end of applying a frame
   * with the docs whose confirmed seq the frame moved forward; the overlay
   * destination sets one as its retirement wake for the owed arrival
   * re-sweep of speculation.md §4 (`ISpaceReplica.speculationArrivalObserver`).
   * Guarded at the call site, so an observer throw cannot corrupt frame
   * integration.
   */
  get speculationArrivalObserver():
    | ((arrived: readonly { id: URI; scope?: CellScope }[]) => void)
    | undefined {
    return this.#speculationArrivalObserver;
  }

  set speculationArrivalObserver(
    value:
      | ((arrived: readonly { id: URI; scope?: CellScope }[]) => void)
      | undefined,
  ) {
    this.#speculationArrivalObserver = value;
  }

  did(): MemorySpace {
    return this.#space;
  }

  /** Current session progress without starting I/O or waiting for commits. */
  getDiagnostics(): SpaceStorageDiagnostic {
    return {
      space: this.#space,
      sessionId: this.#sessionSession?.sessionId,
      caughtUpLocalSeq: this.#caughtUpLocalSeq,
      pendingCommitCount: this.#commitPromises.size,
      pendingReadCount: this.#syncPromises.size,
      unsettledLocalSeqs: diagnosticPrefix(this.#commitOutcomeBySeq.keys()),
      unsettledCount: this.#commitOutcomeBySeq.size,
      repairLocalSeqs: diagnosticPrefix(this.#rejectedPendingLayers.keys()),
      repairCount: this.#rejectedPendingLayers.size,
      parkedAcceptLocalSeqs: diagnosticPrefix(this.#parkedAccepts.keys()),
      parkedAcceptCount: this.#parkedAccepts.size,
      sizes: this.getSizes(),
    };
  }

  /** @inheritDoc */
  getSizes(): SpaceStorageSizes {
    return {
      documents: this.#docs.size,
      subscribedDocuments: this.#sinks.size,
      subscriptions: this.#sinkCount,
      watchedDocuments: this.#watchedIds.size,
      operationSinks: this.#operationSinks.size,
      inFlightCommits: this.#commitPromises.size,
      unsettledCommits: this.#commitOutcomeBySeq.size,
      repairingCommits: this.#rejectedPendingLayers.size,
      parkedAccepts: this.#parkedAccepts.size,
      syncTasks: this.#syncTasks.size,
      pendingReads: this.#syncPromises.size,
    };
  }

  /**
   * This replica's documents and their approximate size, measured from the
   * confirmed value of each within `budget`, which the measurement draws
   * down; `DocumentSizeEstimate` says how the estimate is built across
   * reads. Reading it starts no I/O and changes no document.
   */
  getDocumentSizes(budget: MeasureBudget): SpaceDocumentSizes {
    const values = function* (docs: Iterable<DocumentRecord>) {
      for (const record of docs) yield record.confirmed.value;
    };
    return {
      space: this.#space,
      watched: this.#watchedIds.size,
      ...this.#documentSizes.measure(values(this.#docs.values()), budget),
    };
  }

  /**
   * The scope INSTANCE key a local address keys under (see `docKey`):
   * the address's explicit `scopeKey` when it names one; else the scope
   * name resolved against `identity` (a served run's demand-supplied
   * identity — the tx→replica seam) when given; else against the
   * replica's own identity (every client, the OFF arm). An unresolvable
   * scope keys by NAME.
   */
  instanceKey(
    scope: CellScope | undefined,
    identity?: ScopeKeyIdentity,
    explicit?: ScopeKey,
  ): string {
    if (explicit !== undefined) return explicit;
    const name = normalizeCellScope(scope);
    if (identity !== undefined) {
      return canResolveScopeKey(name, identity)
        ? resolveScopeKey(name, identity)
        : name;
    }
    return this.#ownInstanceKey(name);
  }

  #ownInstanceKey(name: CellScope): string {
    let keys = this.#ownInstanceKeys;
    if (keys === undefined) {
      keys = new Map();
      const own = this.#scopeKeyIdentity();
      for (const scope of ["space", "user", "session"] as const) {
        keys.set(
          scope,
          canResolveScopeKey(scope, own) ? resolveScopeKey(scope, own) : scope,
        );
      }
      this.#ownInstanceKeys = keys;
    }
    return keys.get(name) ?? name;
  }

  /** The doc key of a local address under `identity` (see instanceKey). */
  #docKeyOf(address: LocalDocAddress, identity?: ScopeKeyIdentity): string {
    return docKey(
      address.id,
      this.instanceKey(address.scope, identity, address.scopeKey),
    );
  }

  /**
   * Whether this replica holds a record for the document. A record appears
   * once the replica has examined the document — an examination that found
   * a value and one that found the document absent both leave one — and
   * also once a local write for it is pending. This is the predicate
   * {@link loadUnexaminedAbsences} decides by. It takes `scope` and
   * `identity` as {@link getDocument} takes them, so a caller reading the
   * two together names one document across both.
   *
   * `getDocument()` reads `undefined` for a record whose value materializes
   * as `undefined` and for a document with no record at all, so a caller
   * separating those two reads both.
   */
  #hasDocumentRecord(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): boolean {
    return this.#docs.has(this.#docKeyOf({ id, scope }, identity));
  }

  /**
   * The touched-doc entries of one operation batch (seal, verdict, frame):
   * each carries the instance it applies to, so the notification
   * differential snapshots THAT instance and the change addresses carry
   * it. The key is attached only where the batch names an instance
   * explicitly (an explicit run identity, a keyed frame) AND the scope is
   * not `space` — never for own-identity batches, so an OFF-arm
   * notification address is byte-identical to before.
   */
  #touchedOf(
    operations: readonly { id: URI; scope?: CellScope; scopeKey?: ScopeKey }[],
    identity?: ScopeKeyIdentity,
  ): LocalDocAddress[] {
    return operations.map((operation) => {
      const explicit = operation.scopeKey ??
        (identity !== undefined &&
            normalizeCellScope(operation.scope) !== "space"
          ? this.instanceKey(operation.scope, identity) as ScopeKey
          : undefined);
      return explicit === undefined
        ? { id: operation.id, scope: operation.scope }
        : { id: operation.id, scope: operation.scope, scopeKey: explicit };
    });
  }

  redirectOverlappingReadsTo(
    replacementRead: (
      uri: URI,
      selector: SchemaPathSelector,
      scope?: CellScope,
      instance?: ScopeKey,
    ) => Promise<Result<Unit, PullError>>,
  ): void {
    this.#replacementRead = replacementRead;
  }

  get(entry: IMemoryAddress): Revision<State> | undefined {
    this.#readThroughOnMiss(
      entry.id as URI,
      entry.scope,
      undefined,
      entry.scopeKey,
    );
    return this.#getState(
      entry.id as URI,
      entry.scope,
      undefined,
      entry.scopeKey,
    );
  }

  /**
   * Re-reads every listed instance this replica holds a record for
   * through the installed store read-through and integrates the results
   * as one inbound frame (see IStorageManager.integrateStoreWrites).
   * Returns how many the read-through answered for, a read finding nothing
   * included. An instance the replica has never read is left alone: nothing
   * depends on it, and its first read serves it from the store anyway.
   */
  integrateStoreWrites(
    writes: readonly { id: string; scopeKey: ScopeKey }[],
  ): number {
    const read = this.#storeReadThrough();
    if (read === undefined || writes.length === 0) return 0;
    const upserts: SessionSyncUpsert[] = [];
    for (const write of writes) {
      const id = write.id as URI;
      const key = docKey(id, write.scopeKey);
      if (!this.#docs.has(key) && !this.#storeAbsences.has(key)) continue;
      const upsert = read({ id, scopeKey: write.scopeKey });
      if (upsert !== undefined) upserts.push(upsert);
    }
    if (upserts.length === 0) return 0;
    this.#integrateReadThrough(upserts, "integrate");
    return upserts.length;
  }

  async sync(
    uri: URI,
    selector?: SchemaPathSelector,
    scope?: CellScope,
    instance?: ScopeKey,
  ): Promise<Result<Unit, PullError>> {
    const replacementAtStart = this.#replacementRead;
    // An instance-named load (stage A) carries its instance on the pull
    // entry's address, so the watch root names it on the wire and the
    // arriving doc keys under it; a plain load carries none.
    const address = {
      id: uri,
      type: DOCUMENT_MIME as MIME,
      scope,
      ...(instance !== undefined ? { scopeKey: instance } : {}),
    };
    const result = await this.pull([[address, selector]]);
    const replacement = this.#replacementRead;
    if (replacementAtStart === undefined && replacement !== undefined) {
      return await replacement(
        uri,
        normalizeSyncEntries([[address, selector]])[0][1],
        scope,
        instance,
      );
    }
    return result;
  }

  sinkDocument(
    uri: URI,
    callback: (document: EntityDocument | undefined) => void,
  ): Cancel {
    const key = docKey(uri, "space");
    let subscribers = this.#sinks.get(key);
    if (!subscribers) {
      subscribers = new Set();
      this.#sinks.set(key, subscribers);
    }
    if (!subscribers.has(callback)) this.#sinkCount += 1;
    subscribers.add(callback);
    void this.sync(uri);
    return () => {
      const current = this.#sinks.get(key);
      if (current?.delete(callback)) this.#sinkCount -= 1;
      if (current && current.size === 0) {
        this.#sinks.delete(key);
      }
    };
  }

  async send(
    batch: { uri: URI; document: EntityDocument | undefined }[],
  ): Promise<Result<Unit, PushError>> {
    const operations = batch.map(({ uri, document }) =>
      document === undefined ? { op: "delete" as const, id: uri } : {
        op: "set" as const,
        id: uri,
        value: document,
      }
    );
    return await this.#commitOperations(operations, undefined);
  }

  async synced(): Promise<void> {
    await Promise.all([...this.#syncPromises, ...this.#commitPromises]);
  }

  /**
   * INBOUND settlement only (server-execution v2 stage F): outstanding
   * watch refreshes/pulls, EXCLUDING commit settlement AND update
   * processing. The serving loop's wave settle needs "requested input
   * has arrived" — but a SEALED commit's settlement resolves only at
   * the wave commit the loop performs AFTER settling, and update
   * PROCESSING can park behind that same sealed commit (promotion
   * ordering), so awaiting either is a deadlock by construction (broken
   * only by the flush deadline — observed as every first wave of a
   * burst flushing at T_flush). Client code keeps `synced()`:
   * durability is exactly what a client barrier means.
   *
   * The stage-F residual — a foreign authored frame parked behind an
   * own sealed commit could be claimed by W one wave early — is CLOSED
   * as of Phase 2 (the plan's revisit (a)), by exclusion rather than by
   * awaiting: this barrier still never waits on parked applications
   * (the deadlock above), and the wave instead EXCLUDES still-shadowed
   * seqs from its W advance via `unappliedForeignSeqFloor`, with the
   * shadow-flip notification in `#confirmPending` registering the
   * dirtiness the moment the parked overlay leaves.
   *
   * Arrival includes the transport handing over every frame it holds when
   * this is called; frames the server sends later do not extend the wait. The
   * serving runtime's loopback transport delivers one frame per event-loop
   * turn, so a frame the server has already sent — the authored commit a
   * wave is about to claim among it — can sit queued behind others for
   * several turns. Handing a frame over is not processing it, so this wait
   * cannot park behind a sealed commit.
   */
  async inputSynced(): Promise<void> {
    await this.#sessionClient?.delivered();
    await Promise.all([...this.#syncPromises]);
  }

  /**
   * Resolves once this replica has dealt with every frame its connection has
   * handed over: applied it, its subscribers told, or dropped it as failing to
   * apply, which `#consumeUpdates()` logs. The consumer of the watch view does
   * either in one synchronous stretch and then comes back for the next frame,
   * so that coming back is the signal. A frame dealt with can have left a
   * quarantine that sets off a re-delivery, which this waits for too, since the
   * barriers on input can have passed before that frame applied.
   */
  async framesApplied(): Promise<void> {
    await this.#sessionClient?.delivered();
    await this.#subscribedWatchView?.whenSyncsConsumed();
    await this.#quarantineHeal;
  }

  /**
   * A real, throwable `AuthorizationError` when this space is under a permanent
   * authorization denial, or undefined when it is authorized. `synced()`
   * deliberately does NOT throw this: a denied cross-space link must stay a
   * silent absent read (the sync-load-failure surfacing contract), and the
   * global sync barrier aggregates every space, so throwing there would fail a
   * whole runtime settle on an incidental unauthorized link. A caller that cares
   * about a SPECIFIC space — the CLI, opening the space it was asked to act on —
   * reads this after `synced()` and surfaces it deliberately.
   *
   * A watch refresh records the denial in most cases. A permanent denial during
   * RECONNECT is the exception: the memory client terminates the session and
   * closes its watch view without another refresh result (see the client's
   * `SpaceSession.restore`), so `#lastAuthorizationError` never captures it and a
   * caller that only reaches `synced()` without a further pull would see the
   * space as authorized. Consult the terminated session directly for that case.
   */
  authorizationError(): Error | undefined {
    if (this.#lastAuthorizationError !== null) {
      return authorizationErrorToThrow(this.#lastAuthorizationError);
    }
    // `terminateSession` stores a permanent AuthorizationError as the session's
    // close error; a graceful close ("memory session closed") or a takeover
    // revocation (SessionRevokedError) carries a different name and is not an
    // authorization denial for this space, so only the AuthorizationError is
    // surfaced here.
    const closeError = this.#sessionAdmissionError ??
      this.#sessionSession?.closeError;
    if (
      closeError !== undefined && closeError.name === "AuthorizationError" &&
      !MemoryV2Client.isClientUpdateRequiredError(closeError)
    ) {
      return closeError;
    }
    return undefined;
  }

  /**
   * Whether the memory server has answered for this replica's space: it has
   * admitted a session this replica opened, or refused one, as
   * `authorizationError()` reports.
   */
  sessionAnswered(): boolean {
    return this.#sessionSession !== undefined ||
      this.authorizationError() !== undefined;
  }

  /** The terminal error of the remote subscription supplying this replica. */
  sessionError(): Error | undefined {
    if (this.#storeReadThrough() !== undefined) return undefined;
    return this.#sessionAdmissionError ?? this.#sessionSession?.closeError;
  }

  /**
   * Record the authorization status a watch refresh result implies. A permanent
   * (non-retriable) AuthorizationError becomes the sticky failure
   * `authorizationError()` reports; a successful refresh proves the session is
   * authorized and clears it. A transient connection error or a retriable auth
   * race leaves the last known status unchanged, so a blip does not mask or
   * manufacture a denial.
   */
  #noteAuthorizationStatus(result: Result<Unit, PullError>): void {
    if (result.error) {
      if (isPermanentAuthorizationFailure(result.error)) {
        this.#lastAuthorizationError = result.error as IAuthorizationError;
        this.#onAccessChange?.(
          authorizationErrorToThrow(this.#lastAuthorizationError),
        );
      }
      return;
    }
    this.#lastAuthorizationError = null;
  }

  async ensureSession(): Promise<void> {
    await this.#activeSessionHandle();
  }

  /**
   * Opens this replica's session again, as a lost connection would, and
   * resolves once the server has admitted it: what carries a proof chain
   * held since the session opened to the server, since each open presents
   * the chain as it stands then (04-protocol.md §4.5.1). Opens a session
   * first where none is open yet. On a host that does not record session
   * holdings, a restore ends a session with a holdings provider instead of
   * resuming it, so there the session is left standing, on the grant it
   * opened with, until it opens again.
   */
  async restoreSession(): Promise<void> {
    const { client, session } = await this.#activeSessionHandle();
    if (client.serverFlags?.sessionHoldings !== true) return;
    await session.restore();
  }

  /**
   * Resolves once the session open in flight, if there is one, has been
   * admitted or refused, and at once otherwise. Opens nothing.
   */
  async sessionSettled(): Promise<void> {
    await this.#sessionHandle?.then(() => {}, () => {});
  }

  /**
   * Makes again every load the memory server refused this replica for want
   * of access, and resolves once they have been admitted or refused. A load
   * stays recorded until a replay of it succeeds, so one refused again is
   * kept for the next retry, and a replay that fails for any other reason
   * rejects and keeps it too.
   */
  async repullRefused(): Promise<void> {
    if (this.#refusedPulls.size === 0) return;
    const replayed = [...this.#refusedPulls];
    const result = await this.pull(replayed.map(([, entry]) => entry));
    if (result.error) {
      if (isPermanentAuthorizationFailure(result.error)) return;
      throw Object.assign(new Error(result.error.message), {
        name: result.error.name,
      });
    }
    for (const [id, entry] of replayed) {
      if (this.#refusedPulls.get(id) === entry) this.#refusedPulls.delete(id);
    }
  }

  /**
   * Records that a host asked for this space again, as `noteAclChanged()`
   * does, and that the ask also covers a first connection that never
   * completed a handshake: the remount it owes dials such a space again.
   */
  noteRetryRequested(): void {
    this.#retryRequestedSinceMount = true;
    this.noteAclChanged();
  }

  /**
   * Records that an ACL change may admit a session whose authorization ended.
   *
   * The notice and termination may arrive in either order. Once both have
   * arrived, the replica opens through ordinary server admission and restores
   * its standing watches. A healthy session stays mounted; a refused reopen
   * waits for another notice. Loads in flight also consume the same latch.
   */
  noteAclChanged(): void {
    if (this.#closed) return;
    this.#aclChangedSinceMount = true;
    this.#reaskForeignScopedReadGrants();
    this.#restoreWatchesAfterAclChange();
  }

  /**
   * Restores retained watches and refused loads after an owed remount, with
   * the work included in the input barrier even when no reader pulls again.
   */
  #restoreWatchesAfterAclChange(): void {
    if (this.#restoringWatches) return;
    const previous = this.#sessionHandle;
    this.#consumeOwedSessionRemount();
    if (previous === this.#sessionHandle) return;
    this.#restoringWatches = true;
    const restore = (async (): Promise<Result<Unit, PullError>> => {
      try {
        while (true) {
          const entries = new Map(this.#refusedPulls);
          for (const root of this.#rootWatches.values()) {
            for (const selector of root.watches.values()) {
              entries.set(watchIdForEntry(root.address, selector), [
                root.address,
                selector,
              ]);
            }
          }
          // Each entry crosses its own admission gate. A refused actor's
          // scoped watch must not block an admitted space-scoped watch.
          const results = await Promise.all(
            [...entries].map(async ([id, entry]) => {
              const result = await this.pull([entry]);
              if (!result.error && this.#refusedPulls.get(id) === entry) {
                this.#refusedPulls.delete(id);
              }
              return result;
            }),
          );
          // A new ACL notice can arrive while an older admission decision is
          // in flight. Consume it after those pulls finish their cleanup, so
          // the next pass cannot join the failed task. Each additional pass
          // requires another notice and stays within this input barrier.
          const previous = this.#sessionHandle;
          this.#consumeOwedSessionRemount();
          if (previous === this.#sessionHandle) {
            return results.find((result) => result.error) ?? { ok: {} };
          }
        }
      } finally {
        this.#restoringWatches = false;
      }
    })().catch((error) => ({ error: toPullError(error) }));
    this.#syncPromises.add(restore);
    void restore.finally(() => this.#syncPromises.delete(restore));
  }

  /**
   * Asks again for the grant of each actor this replica has asked about,
   * now rather than on its next load, since an instance already loaded is
   * read from the replica and loads no more: the list that decided every
   * verdict has changed, or may have. Each last verdict stands until the
   * new one lands.
   */
  #reaskForeignScopedReadGrants(): void {
    for (const actor of [...this.#foreignScopedReadVerdicts.keys()]) {
      this.#askForeignScopedReadGrant(actor);
    }
  }

  /**
   * Where this provider stands on a gated read of `actor`'s instances (see
   * IStorageManager.scopedReadStanding): a provider that gates nothing
   * admits, one with no probe to ask refuses, and otherwise the verdict it
   * has for the actor decides, unresolved until the probe answers.
   */
  foreignScopedReadStanding(actor: string): ScopedReadStanding {
    if (!this.#gateForeignScopedReads) return "admitted";
    if (this.#foreignScopedReadGrant() === undefined) return "refused";
    const entry = this.#foreignScopedReadVerdicts.get(actor);
    if (entry?.settled === undefined) return "unresolved";
    return entry.settled.granted ? "admitted" : "refused";
  }

  /**
   * The probe's verdict on `actor`'s READ grant for this space: the one
   * already asked for, else a fresh ask.
   */
  #foreignScopedReadVerdict(
    actor: string,
  ): ReturnType<ForeignScopedReadGrant> {
    return this.#foreignScopedReadVerdicts.get(actor)?.promise ??
      this.#askForeignScopedReadGrant(actor);
  }

  /**
   * Asks the probe for `actor`'s READ grant on this space and records the
   * ask, the actor's last verdict standing until this one lands. A probe
   * that throws refuses, fail-closed, with the error as the reason. An
   * answer that admits an actor the list refused before pulls the reads it
   * refused again (`#refusedScopedAsks`). Without a probe, refused and
   * recorded nowhere, so a probe installed later is asked.
   */
  #askForeignScopedReadGrant(
    actor: string,
  ): ReturnType<ForeignScopedReadGrant> {
    const grant = this.#foreignScopedReadGrant();
    if (grant === undefined) {
      return Promise.resolve({
        granted: false,
        reason: "this runtime holds no read authority probe to resolve the " +
          "actor's grant with",
      });
    }
    this.#watchAccessList();
    let entry = this.#foreignScopedReadVerdicts.get(actor);
    if (entry === undefined) {
      entry = { promise: Promise.resolve({ granted: true }) };
      this.#foreignScopedReadVerdicts.set(actor, entry);
    }
    const current = entry;
    const before = current.settled;
    const asked: ReturnType<ForeignScopedReadGrant> = Promise.resolve()
      .then(() => grant(actor))
      .catch((error: unknown) => {
        logger.warn("foreign-scoped-read-grant-probe-failed", () => [
          `the read authority probe for ${this.#space} (actor ${actor}) ` +
          "failed; refusing the actor's instances fail-closed until the " +
          "space's access list changes (protocol.md §2)",
          error,
        ]);
        return {
          granted: false as const,
          reason: `the read authority probe failed: ${String(error)}`,
        };
      })
      .then((verdict) => {
        // A later ask supersedes this one; its answer is the one that stands.
        if (current.promise !== asked || this.#closed) return verdict;
        current.settled = verdict;
        if (verdict.granted && before?.granted !== true) {
          this.#repullRefusedScopedAsks(actor);
        }
        return verdict;
      });
    current.promise = asked;
    return asked;
  }

  /**
   * Holds a watch on this space's access-list document through this
   * replica's own session, so that a change to the list reaches a gated
   * replica over the session its reads go through: the host's
   * `noteSpaceAclChanged` fan-out hears the commits its own memory server
   * admits, and the list of a space another process owns changes there.
   * Each version of the list that lands after the first the watch saw is
   * word of a change (`noteAclChanged`). The first landing re-asks every
   * actor's grant without arming the remount latch: a verdict asked before
   * the list reached the replica may have been decided on an older one.
   */
  #watchAccessList(): void {
    if (this.#accessListWatch !== undefined || this.#closed) return;
    const id = aclDocId(this.#space) as URI;
    const seqOf = (): number | undefined =>
      this.#visibleVersion(id, "space")?.record.confirmed.seq;
    const watch = { cancel: () => {}, seq: seqOf() };
    this.#accessListWatch = watch;
    watch.cancel = this.sinkDocument(id, () => {
      const seq = seqOf();
      if (seq === watch.seq) return;
      const before = watch.seq;
      watch.seq = seq;
      if (before !== undefined) {
        this.noteAclChanged();
      } else {
        this.#reaskForeignScopedReadGrants();
      }
    });
  }

  /**
   * Pulls again every named read of `actor`'s instances this replica
   * refused, now that the list grants the actor: their readers were
   * withdrawn on an absence, and only a landed document runs them again.
   */
  #repullRefusedScopedAsks(actor: string): void {
    const asks = this.#refusedScopedAsks.get(actor);
    if (asks === undefined) return;
    this.#refusedScopedAsks.delete(actor);
    for (const { id, scope, scopeKey } of asks.values()) {
      void this.sync(id, { path: [], schema: false }, scope, scopeKey);
    }
  }

  /**
   * The refusal a gated scoped read of `address` is answered with, or
   * `undefined` for one the gate admits: a read naming an actor's instance
   * whose actor the space's access list grants READ, as the probe resolves
   * it. `address` names a scoped document: a space-scope read is never
   * gated, and `pull()` does not ask.
   */
  async #foreignScopedReadRefusal(
    address: { id: URI; scope?: CellScope; scopeKey?: ScopeKey },
  ): Promise<IForeignScopedReadRefusedError | undefined> {
    const scope = normalizeCellScope(address.scope);
    const refusal = (
      why: string,
      unnamed = false,
    ): IForeignScopedReadRefusedError => ({
      name: "ForeignScopedReadRefusedError",
      unnamed,
      message: `foreign scoped read refused on the serving path: ` +
        `${address.id} (scope "${scope}") in ${this.#space} — ${why} ` +
        "(protocol.md §2's grant-scoped read: a serving runtime reads a " +
        "foreign scoped instance under its actor's own READ grant)",
    });
    const key = address.scopeKey;
    if (key === undefined) {
      return refusal(
        "the read names no actor's instance, and the serving runtime's own " +
          "instance of a foreign scoped document is never read",
        true,
      );
    }
    const actor = identityOfScopeKey(key)?.principal;
    if (actor === undefined) return refusal(`"${key}" names no actor`);
    const verdict = await this.#foreignScopedReadVerdict(actor);
    if (verdict.granted) return undefined;
    let asks = this.#refusedScopedAsks.get(actor);
    if (asks === undefined) {
      asks = new Map();
      this.#refusedScopedAsks.set(actor, asks);
    }
    // Keyed by the instance, so two session instances of one document are
    // two asks, each pulled again.
    asks.set(`${key}\0${address.id}`, {
      id: address.id,
      scope,
      scopeKey: key,
    });
    return refusal(`the instance is ${actor}'s, and ${verdict.reason}`);
  }

  /**
   * Reconsiders a permanent admission or ACL refusal after word of an ACL
   * change, and a first connection that never completed a handshake after a
   * host asked for a retry. Runtime incompatibility requires a new runtime
   * and stays latched.
   */
  #consumeOwedSessionRemount(): void {
    if (!this.#aclChangedSinceMount) return;
    const retryRequested = this.#retryRequestedSinceMount;
    this.#retryRequestedSinceMount = false;
    const stale = this.#sessionHandle;
    if (stale === undefined) {
      // Nothing memoized to replace: the next open already re-decides.
      this.#aclChangedSinceMount = false;
      return;
    }
    // ONLY an ACL verdict, or a first connection that never opened. A handle
    // still opening, a live session, a graceful close ("memory session
    // closed"), and a transport drop (which the client's own
    // `reconnect()`/`restore()` already heals) must all be left alone: this
    // arm exists for the termination classes no other path recovers from.
    // A first-handshake failure is one of them because it is latched on
    // purpose (`#memoizedSessionHandle()`), so that loads of a host that is
    // down fail at once instead of each dialing it again; the latch is
    // released here only on a host's explicit retry (`noteRetryRequested`),
    // never on a load or an ACL notice. The retry's ask is spent on this
    // consume whatever it decides, so it cannot linger and release the
    // latch on a later load.
    const closeError = this.#sessionAdmissionError ??
      this.#sessionSession?.closeError;
    if (MemoryV2Client.isClientUpdateRequiredError(closeError)) {
      this.#aclChangedSinceMount = false;
      return;
    }
    if (
      closeError === undefined ||
      (closeError.name !== "SessionRevokedError" &&
        closeError.name !== "AuthorizationError" &&
        !(retryRequested && MemoryV2Client.isFirstHandshakeFailure(closeError)))
    ) {
      // The latch is deliberately LEFT SET here, and clearing it would be a
      // race rather than a tidy-up. The notice arrives BEFORE the revocation
      // (see `noteAclChanged`), so a pull landing in that window sees a still
      // healthy session; discharging the latch on it would throw away the
      // remount the revocation is about to make necessary. Leaving it set
      // costs at most ONE re-open later, on a session some other verdict
      // terminates — which an ACL change is a legitimate reason to re-evaluate
      // anyway — and the latch clears when that remount runs.
      return;
    }
    this.#aclChangedSinceMount = false;
    this.#sessionHandle = undefined;
    this.#sessionAdmissionError = undefined;
    this.#sessionClient = undefined;
    // Dropping the terminated session drops the `closeError` half of
    // `authorizationError()` with it. That is the right direction — keeping it
    // would report a denial for a space that may have just healed, and a
    // caller like the CLI would refuse to act on an authorized space — but it
    // does open a narrow window: for a denial that ONLY the close error
    // recorded (the reconnect case that never produced a watch result;
    // see `authorizationError`'s own note), `authorizationError()` reads
    // undefined between the remount arming and the next pull re-recording it.
    // No serving-loop caller reads it in that window. A retry acts only on a
    // space whose refusal the manager's `spaceAccessError()` holds until an
    // admitted open clears it, and `spaceAccess(target)` reads that first.
    this.#sessionSession = undefined;
    // The dead session's views. `terminateSession` already closed the
    // SESSION's own view; these are the replica's references to it, which a
    // later refresh would otherwise overwrite rather than close (the leak
    // `#refreshWatchSet()`'s own catch guards against).
    this.#watchView?.close();
    this.#watchView = null;
    this.#subscribedWatchView?.close();
    this.#subscribedWatchView = null;
    // Close the connection the dead session rode: the next mount builds a
    // fresh client, and leaving this one open would accumulate one
    // connection per revocation.
    stale.then(({ client }) => client.close()).catch(() => {});
    sessionRemountLogger.warn("session-remount", () => [
      MemoryV2Client.isFirstHandshakeFailure(closeError)
        ? `space ${this.#space}: the memoized session never connected ` +
          `(${closeError.message}) and a host asked for a retry; remounting.`
        : `space ${this.#space}: the memoized session was terminated by ` +
          `${closeError.name} and its ACL may have changed; remounting. ` +
          "A fresh session.open re-runs the server's admission against the " +
          "ACL as it now stands (OW31: a serving mount's READ decisions " +
          "resolve as the space's OWNER), so a genuine de-authorization is " +
          "denied there rather than healed here.",
    ]);
    // DROP THE WATCH-SELECTOR TRACKER. The fresh session carries no
    // watches — `terminateSession` cleared `#watchSpecs` and the server
    // dropped the session from its registry — but the tracker still records
    // every selector the DEAD session had successfully covered, and `pull()`
    // answers a covered selector out of it WITHOUT ever reaching a session.
    // So without this line, a doc the replica had read before the revocation
    // is answered `{ok:{}}` from a replica that stopped receiving its
    // updates: a SILENT STALE READ.
    //
    // The first pass flagged this as a residual with the claim that "each
    // address re-installs on its next pull". That claim was FALSE, and an
    // independent review (Cubic, P1 ×3 on this PR) was right to push on it:
    // it holds only for an address whose pull FAILED, because a failed
    // fetch removes its own selectors from the tracker — which is the
    // starved-load case this PR fixes, and not this one. Reproduced before
    // fixing: after the remount the read returned SUCCESS while the replica
    // still held the pre-revocation value.
    //
    // Scope is deliberately the tracker ALONE — not `#docs`, not
    // `#watchedIds`, not the conflict-admission state, all of which
    // `reset()` also wipes (that is a rebuild-from-scratch; this is not).
    // The cost is one genuine fetch per still-wanted address after a
    // remount, which re-installs its watch on the fresh session. A remount
    // is rare; the alternative is serving values from a subscription that
    // no longer exists.
    this.#watchSelectorTracker = new SelectorTracker<Result<Unit, PullError>>(
      () => this.#scopeKeyIdentity(),
    );
  }

  async queryOperationField(
    query: Omit<OperationFieldQuery, "principal" | "sessionId">,
  ): Promise<OperationFieldSnapshot> {
    const { session } = await this.#activeSessionHandle();
    return (await session.queryOperationField(query)).field;
  }

  /**
   * What the memory server told this replica's session, when it last opened,
   * of the kind the space declares in its genesis commit; see
   * `SpaceSession.declaredSpaceKind`.
   *
   * @throws If the session cannot be opened, or if the memory server does not
   *   advertise `spaceKind`.
   */
  async declaredSpaceKind(): Promise<
    MemoryV2Client.DeclaredSpaceKind | undefined
  > {
    const { client, session } = await this.#activeSessionHandle();
    if (client.serverFlags?.spaceKind !== true) {
      throw new Error("memory server does not report a space's declared kind");
    }
    return session.declaredSpaceKind;
  }

  async operationCodecs(): Promise<readonly string[]> {
    const { client } = await this.#activeSessionHandle();
    if (client.serverFlags?.applyOp !== true) return [];
    return client.serverFlags.operationCodecs ?? [];
  }

  async applyOperation(
    operation: ApplyOpOperation,
  ): Promise<ApplyOpResolution> {
    const { client, session } = await this.#activeSessionHandle();
    if (client.serverFlags?.applyOp !== true) {
      throw new Error("memory server does not support apply-op");
    }
    const localSeq = this.#nextLocalSeq++;
    const request = session.transact({
      localSeq,
      reads: { confirmed: [], pending: [] },
      operations: [operation],
    }, () => this.#markRouteWriteIssued()).then(async (applied) => {
      const resolution = applied.operationResolutions?.[0];
      if (resolution === undefined) {
        throw new Error("apply-op commit returned no operation resolution");
      }
      // The codec's result reaches the ordinary Cell through its covering
      // frame. This commit has no optimistic native overlay to promote, but
      // its caller still needs the same settlement barrier as a native write.
      await this.#settleAccept(localSeq, [], applied, [operation]);
      return resolution;
    });
    this.#commitPromises.add(request);
    try {
      return await request;
    } finally {
      this.#commitPromises.delete(request);
    }
  }

  async releaseOperationField(
    operation: ReleaseOpFieldOperation,
  ): Promise<void> {
    const { client, session } = await this.#activeSessionHandle();
    if (client.serverFlags?.applyOp !== true) {
      throw new Error("memory server does not support release-op-field");
    }
    const localSeq = this.#nextLocalSeq++;
    const request = session.transact({
      localSeq,
      reads: { confirmed: [], pending: [] },
      operations: [operation],
    }, () => this.#markRouteWriteIssued());
    this.#commitPromises.add(request);
    try {
      await request;
    } finally {
      this.#commitPromises.delete(request);
    }
  }

  async subscribeOperationField(
    query: Omit<OperationFieldQuery, "principal" | "sessionId">,
    callback: (snapshot: OperationFieldSnapshot) => void,
  ): Promise<Cancel> {
    const watchId = `operation:${hashStringOf(query)}`;
    let callbacks = this.#operationSinks.get(watchId);
    if (callbacks === undefined) {
      callbacks = new Set();
      this.#operationSinks.set(watchId, callbacks);
    }
    callbacks.add(callback);

    try {
      await this.#operationWatchRemovals.get(watchId);
      const { session } = await this.#activeSessionHandle();
      const { view } = await session.watchAddSync([{
        id: watchId,
        kind: "operation",
        query,
      }], (mutation) => this.#integrateWatchMutation(mutation));
      if (this.#closed) {
        view.close();
        throw new Error("memory replica closed");
      }
    } catch (error) {
      callbacks.delete(callback);
      if (callbacks.size === 0) this.#operationSinks.delete(watchId);
      throw error;
    }

    return () => {
      const current = this.#operationSinks.get(watchId);
      current?.delete(callback);
      if (current?.size !== 0) return;
      this.#operationSinks.delete(watchId);
      const removal = this.#removeOperationWatch(watchId).finally(() => {
        if (this.#operationWatchRemovals.get(watchId) === removal) {
          this.#operationWatchRemovals.delete(watchId);
        }
      });
      this.#operationWatchRemovals.set(watchId, removal);
    };
  }

  async joinPresenceRoom(
    room: string,
    observer: (event: MemoryV2Client.PresenceEvent) => void,
  ): Promise<MemoryV2Client.PresenceMembership> {
    const { session } = await this.#activeSessionHandle();
    return session.joinPresenceRoom(room, observer);
  }

  /** Sends `report` on the replica's active session, best-effort. */
  async sendReport(report: SessionReport): Promise<void> {
    try {
      const { session } = await this.#activeSessionHandle();
      await session.sendReport(report);
    } catch {
      // A session that cannot be reached loses only the diagnostic.
    }
  }

  async #removeOperationWatch(watchId: string): Promise<void> {
    try {
      const { session } = await this.#activeSessionHandle();
      const { view } = await session.watchRemoveSync(
        [watchId],
        (mutation) => this.#integrateWatchMutation(mutation),
      );
      if (this.#closed) view.close();
    } catch (error) {
      if (!this.#closed) {
        console.warn("failed to remove operation watch", error);
      }
    }
  }

  async sqliteQuery(
    db: SqliteDbRef,
    sql: string,
    params?: SqliteParamsWire,
    reader?: SqliteQueryReader,
  ): Promise<SqliteQueryResult> {
    const { session } = await this.#activeSessionHandle();
    return await session.sqliteQuery(db, sql, params, reader);
  }

  async listEntityIds(): Promise<string[] | undefined> {
    const { client, session } = await this.#activeSessionHandle();
    if (client.serverFlags?.entityIdListing !== true) {
      return undefined;
    }
    if (client.serverFlags.entityIdPagination !== true) {
      return (await session.listEntityIds())?.ids;
    }

    const ids: string[] = [];
    let after: string | undefined;
    let expectedServerSeq: number | undefined;
    for (;;) {
      const page = await session.listEntityIds({
        ...(after === undefined ? {} : { after }),
        ...(expectedServerSeq === undefined ? {} : { expectedServerSeq }),
      });
      if (page === undefined) return undefined;
      expectedServerSeq ??= page.serverSeq;
      for (const id of page.ids) ids.push(id);
      if (page.nextAfter === undefined) return ids;
      after = page.nextAfter;
    }
  }

  async listEntityIdPage(
    options: EntityIdListOptions = {},
  ): Promise<EntityIdListResult | undefined> {
    const { client, session } = await this.#activeSessionHandle();
    if (
      client.serverFlags?.entityIdListing !== true ||
      client.serverFlags.entityIdPagination !== true
    ) {
      return undefined;
    }
    return await session.listEntityIds(options);
  }

  async entityIdExists(id: string): Promise<boolean | undefined> {
    const { client, session } = await this.#activeSessionHandle();
    if (client.serverFlags?.entityIdLookup !== true) {
      return undefined;
    }
    return (await session.entityIdExists(id))?.exists;
  }

  /** See `IStorageProvider.listHistory`. */
  async listHistory(
    options?: { branch?: BranchName; before?: number; limit?: number },
  ): Promise<CommitSummary[]> {
    const { session } = await this.#activeSessionHandle();
    return await session.listHistory(options);
  }

  /** See `IStorageProvider.listBranches`. */
  async listBranches(): Promise<BranchInfo[]> {
    const { session } = await this.#activeSessionHandle();
    return await session.listBranches();
  }

  /** See `IStorageProvider.createBranch`. */
  async createBranch(
    name: BranchName,
    options?: { parentBranch?: BranchName; forkSeq?: number },
  ): Promise<BranchInfo> {
    const { session } = await this.#activeSessionHandle();
    return await session.createBranch(name, options);
  }

  /** See `IStorageProvider.deleteBranch`. */
  async deleteBranch(name: BranchName): Promise<void> {
    const { session } = await this.#activeSessionHandle();
    await session.deleteBranch(name);
  }

  /** See `IStorageProvider.restoreBranch`. */
  async restoreBranch(
    options?: { source?: BranchName; sourceSeq?: number },
  ): Promise<number | undefined> {
    const { session } = await this.#activeSessionHandle();
    return await session.restoreBranch(options);
  }

  async pullToServerHead(): Promise<void> {
    await this.serverHeadSeq();
  }

  /** @inheritDoc */
  async serverHeadSeq(): Promise<number> {
    const { session } = await this.#activeSessionHandle();
    // An empty-root graph query fetches no document but still crosses the wire
    // and returns the server's current sequence. Because a WebSocket delivers a
    // connection's frames in order, any subscription fan-out the server has
    // already sent on this connection has been received and applied by the time
    // this response arrives — so the round trip doubles as a "this replica has
    // caught up to everything the server had sent" barrier. `graph.query` is an
    // unconditional round trip (it cannot be answered from the local replica),
    // unlike the entity-id listing calls, which a server may decline by flag.
    return (await session.queryGraph({ roots: [] })).serverSeq;
  }

  /** @inheritDoc */
  async serverAuthoredSeq(head: number): Promise<number | undefined> {
    const { client, session } = await this.#activeSessionHandle();
    if (client.serverFlags?.serverExecution !== true) return undefined;
    const { authoredSeq } = await session.queryGraph({
      roots: [],
      atSeq: head,
      includeAuthoredSeq: true,
    });
    if (authoredSeq === undefined) throw new UnreportedAuthoredBoundaryError();
    return authoredSeq;
  }

  /**
   * Whether the server this replica is connected to advertised commit-time
   * row-label evaluation (`sqliteCommitRowLabelEval`) in its handshake.
   * Synchronous — the sqlite write gate runs inside `db.exec` — so it reads
   * the LIVE client of the last resolved session: `false` until a session
   * exists (fail closed; by the time a handler can call `db.exec`, its cells
   * have synced through a session) and refreshed by reconnect handshakes.
   */
  sqliteServerCommitRowLabelEval(): boolean {
    return this.#sessionClient?.serverFlags?.sqliteCommitRowLabelEval === true;
  }

  /**
   * Whether the server this replica is connected to advertises
   * `markedSplicesV1` on the connection that is up now
   * (`advertisesMarkedSplices()`). `false` until a session exists, and while
   * its connection is down or reconnecting: a commit built then goes index by
   * index.
   *
   * A commit built marked can reach its first send on another connection.
   * The session checks it then, and refuses it, unsent, where that
   * connection does not advertise the mark (memory client
   * `isMarkedSpliceRefusal()`), which `#pushCommit()` takes as a local
   * conflict. A resend of one already sent keeps its bytes, so that the store
   * can answer a resend of a commit it already took (its replay identity).
   * That resend reaches a server that does not read the mark only after a
   * rollback past marked splices, which under server execution a deployment
   * must not make (docs/specs/memory-v2/08-conflict-granularity.md).
   */
  markedSplices(): boolean {
    return advertisesMarkedSplices(this.#sessionClient);
  }

  /**
   * Whether this replica's session, when it last opened, was told that the
   * server enforces the space's access list
   * (`SessionOpenResult.accessListsEnforced`). `false` until a session has
   * opened. A dropped connection keeps the last answer, since the session
   * reopens against the same server and a reopen replaces it.
   */
  accessListsEnforced(): boolean {
    return this.#sessionSession?.accessListsEnforced === true;
  }

  async registerSqliteDiskSource(
    id: string,
    path: string,
  ): Promise<SqliteRegisterDiskSourceResult> {
    const { session } = await this.#activeSessionHandle();
    return await session.registerSqliteDiskSource(
      id,
      path,
      () => this.#markRouteWriteIssued(),
    );
  }

  /** @inheritDoc */
  subscribeLocalCoverage(
    observer: (addresses: readonly LocalDocAddress[]) => void,
  ): () => void {
    this.#localCoverageObservers.add(observer);
    return () => this.#localCoverageObservers.delete(observer);
  }

  /** Negotiates view delivery on this replica's authenticated session. */
  async supportsViewReplication(): Promise<boolean> {
    const { client, session } = await this.#memoizedSessionHandle();
    if (this.#viewCapabilitySession !== session) {
      this.#cancelViewCapabilityLost?.();
      this.#viewCapabilitySession = session;
      this.#cancelViewCapabilityLost = session.subscribeViewCapabilityLost(() =>
        this.#publishViewPlans([])
      );
    }
    return client.serverFlags?.viewScopedReplicationV1 === true;
  }

  /** Whether the current connection retains the negotiated view protocol. */
  viewReplicationSupported(): boolean {
    return this.#sessionClient?.serverFlags?.viewScopedReplicationV1 === true;
  }

  /**
   * Whether the server this replica's session is on reports the links its
   * walks follow out of the space (`syncCrossingsV1`), so a sync here loads
   * what a read through the synced documents reaches in other spaces.
   */
  crossingsReported(): boolean {
    return this.#sessionClient?.serverFlags?.syncCrossingsV1 === true;
  }

  /**
   * Whether a watch through this replica on the space's invitation ledger
   * revision document sees it move with every change to the ledger: the
   * session asked for the default branch, where the invitation service moves
   * it, and its server advertises `spaceInvitesRevision`. A session that asked
   * to fork a branch is taken to be of it (`SpaceSession.requestedBranch`),
   * even where the server opened it on the default branch, which errs toward
   * reading the ledger. `false` until a session exists, and refreshed by each
   * reconnect handshake.
   */
  invitesRevisionWatchable(): boolean {
    return this.#sessionSession?.requestedBranch === DEFAULT_BRANCH &&
      this.#sessionClient?.serverFlags?.spaceInvitesRevision === true;
  }

  /** Waits for session authentication and watch restoration after reconnect. */
  async whenSessionRestored(): Promise<void> {
    const { session } = await this.#memoizedSessionHandle();
    await session.whenRestored();
  }

  /** @inheritDoc */
  acquireViewInterests(onReplaced: () => void): ViewInterestLease {
    const previous = this.#viewOwnerRetired;
    const version = ++this.#viewOwnerVersion;
    this.#viewOwnerRetired = onReplaced;
    previous?.();
    const isCurrent = () => !this.#closed && this.#viewOwnerVersion === version;
    return {
      isCurrent,
      nextRevision: () => {
        if (!isCurrent()) throw new Error("View interest owner has retired");
        return this.#viewRevision++;
      },
      set: (views) => this.setViewInterests(views, isCurrent),
      release: () => {
        if (!isCurrent()) return;
        this.#viewOwnerRetired = undefined;
        const releasedVersion = ++this.#viewOwnerVersion;
        void this.setViewInterests(
          [],
          () => this.#viewOwnerVersion === releasedVersion,
        ).catch(() => {});
      },
    };
  }

  /** Replaces renderer demand while preserving ordinary watch ownership. */
  async setViewInterests(
    views: ViewInterest[],
    isCurrent: () => boolean = () => true,
  ): Promise<boolean> {
    if (!isCurrent() || this.#closed) return false;
    const { client, session } = await this.#memoizedSessionHandle();
    if (!isCurrent() || this.#closed) return false;
    if (
      views.length > 0 && client.serverFlags?.viewScopedReplicationV1 !== true
    ) return false;
    await session.viewSetSync(views, ({ view, precedingSyncs, sync }) => {
      if (this.#closed) return;
      this.#watchView = view;
      for (const frame of [...precedingSyncs, sync]) {
        this.#applySessionSync(
          isCurrent() ? frame : { ...frame, viewPlans: undefined },
          "integrate",
        );
      }
      this.#consumeWatchView(view);
    });
    return !this.#closed && isCurrent();
  }

  /** Observes complete eligibility snapshots after their input documents arrive. */
  subscribeViewPlans(
    observer: (plans: readonly ViewPlan[]) => void,
  ): () => void {
    this.#viewPlanObservers.add(observer);
    observer(this.#viewPlans);
    return () => this.#viewPlanObservers.delete(observer);
  }

  #publishViewPlans(plans: readonly ViewPlan[]): void {
    this.#viewPlans = plans;
    for (const observer of this.#viewPlanObservers) {
      try {
        observer(plans);
      } catch (error) {
        logger.error(
          "view-plan-observer-error",
          "View plan observer failed",
          error,
        );
      }
    }
  }

  /** @inheritDoc */
  hasLocalDocumentCoverage(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): boolean {
    if (this.#isLocalSessionDocument({ scope }, identity)) return true;
    const key = this.#docKeyOf({ id, scope }, identity);
    const record = this.#docs.get(key);
    return this.#delivered.has(key) ||
      (record?.confirmed.seq ?? 0) > 0 ||
      record?.pending.some((entry) => entry.op !== "patch") === true;
  }

  /** ISpaceReplica.confirmedDocumentSeq: the accepted seq this replica's
   * confirmed base stands at for the instance, pending writes excluded. */
  confirmedDocumentSeq(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): number {
    return this.#docs.get(this.#docKeyOf({ id, scope }, identity))
      ?.confirmed.seq ?? 0;
  }

  getDocument(
    uri: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): EntityDocument | undefined {
    this.#readThroughOnMiss(uri, scope, identity);
    return this.#visibleDocument(uri, scope, identity);
  }

  /** ISpaceReplica.getNonSpeculativeDocument (RULED 2026-08-21;
   * verification-coverage.md OW47, second producer): the doc's view
   * over confirmed state plus only its DURABLE pending layers,
   * skipping the client speculation overlay (#speculativeLocalSeqs).
   * The value side of the blind-write verifier-read basis — the same
   * layers `#buildReads` names for such reads. */
  getNonSpeculativeDocument(
    uri: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): EntityDocument | undefined {
    this.#readThroughOnMiss(uri, scope, identity);
    const record = this.#docs.get(
      docKey(uri, this.instanceKey(scope, identity)),
    );
    if (!record) {
      return undefined;
    }
    record.readInPass = this.#releasePasses;
    const hasSpeculative = record.pending.some((entry) =>
      this.#speculativeLocalSeqs.has(entry.localSeq)
    );
    if (!hasSpeculative) {
      // No speculation on this doc: the non-speculative view IS the
      // visible view (served from the prefix cache).
      return this.#visibleDocument(uri, scope, identity);
    }
    // Fold only the durable pending layers over the confirmed base, in
    // stack order. The durable subset is a SUBSEQUENCE of the pending
    // array, not a prefix, so the prefix materialization cache does not
    // apply; a doc carrying speculation is a bounded transient (the
    // overlay destination retires it), so this stays a cold path.
    return materializePendingVersions(
      record.confirmed,
      record.pending.filter((entry) =>
        !this.#speculativeLocalSeqs.has(entry.localSeq)
      ),
      {
        space: this.#space,
        id: uri,
        scope,
      },
    );
  }

  /** ISpaceReplica.isQuarantined. */
  isQuarantined(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): boolean {
    return this.#quarantined.has(this.#docKeyOf({ id, scope }, identity));
  }

  /** ISpaceReplica.quarantineFailure. */
  async quarantineFailure(
    id: URI,
    scope?: CellScope,
    instance?: ScopeKey,
  ): Promise<Error | PullError | undefined> {
    const key = this.#docKeyOf({
      id,
      scope,
      ...(instance === undefined ? {} : { scopeKey: instance }),
    });
    while (
      this.#quarantined.get(key)?.status === "healing" &&
      this.#quarantineHeal !== undefined
    ) {
      await this.#quarantineHeal;
    }
    const document = this.#quarantined.get(key);
    if (document === undefined) return undefined;
    // A replica holding a value still has that to give, however it came by it:
    // a delivery or its own accepted write. A deletion leaves it nothing.
    if (
      this.#visibleVersion(id, scope, undefined, instance)?.version.value !==
        undefined
    ) {
      return undefined;
    }
    return document.refusal ?? new DocumentQuarantinedError(id);
  }

  /** ISpaceReplica.completeThroughSeq. */
  completeThroughSeq(
    documents: readonly Pick<IMemorySpaceAddress, "id" | "scope">[] = [],
  ): number | undefined {
    // A receipt proves one stored version. Only a delivered watch or immutable
    // content also proves that later commits cannot have changed it unseen.
    for (const { id, scope } of documents) {
      const key = this.#docKeyOf({ id, scope });
      if (
        !this.#delivered.has(key) &&
        !holdsImmutableContent(id, scope, this.#docs.get(key))
      ) {
        return undefined;
      }
    }
    if (this.#completeThroughLost || this.#completeThroughSeq === 0) {
      return undefined;
    }
    // A server that runs server execution commits its executor's waves
    // outside the publication turn a push is complete under, and a server
    // that does not say could be one.
    if (this.#sessionClient?.serverFlags?.serverExecution !== false) {
      return undefined;
    }
    return this.#completeThroughSeq;
  }

  /**
   * @inheritDoc
   *
   * No frame has delivered such a document, no watch of this replica's is
   * rooted at it, and no release pass or retraction has settled what the
   * session keeps of it. The server sends a session the documents its
   * watches reach, so such a document stays at the replica's own version
   * while other sessions change it, until something loads it, unless a
   * watch rooted at another document reaches it. A document a release pass
   * owes a watch, or one a retraction left unwatched for its holder, is
   * that pass's to settle. Content under a
   * content-addressed id cannot change and needs no watch, a document held
   * only in this replica has no stored copy another session could change,
   * and a replica that reads its store directly learns of every write to a
   * document it holds.
   */
  lacksWatchEvidence(
    id: URI,
    scope?: CellScope,
    instance?: ScopeKey,
  ): boolean {
    if (this.#storeReadThrough() !== undefined) return false;
    const address = {
      id,
      scope,
      ...(instance !== undefined ? { scopeKey: instance } : {}),
    };
    if (this.#isLocalSessionDocument(address)) return false;
    const key = this.#docKeyOf(address);
    const record = this.#docs.get(key);
    return record !== undefined && !this.#delivered.has(key) &&
      (this.#rootWatches.get(key)?.watches.size ?? 0) === 0 &&
      !this.#owedWatches.has(key) && !this.#retractedHeld.has(key) &&
      !holdsImmutableContent(id, scope, record);
  }

  /** ISpaceReplica.isConfirmedDocument. */
  isConfirmedDocument(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): boolean {
    const key = this.#docKeyOf({ id, scope }, identity);
    const delivered = this.#delivered.get(key);
    const record = this.#docs.get(key);
    if (record === undefined) return delivered !== undefined;
    const { confirmed } = record;
    if (
      record.pending.length > 0 || confirmed.localFold === true ||
      confirmed.localWavePromotion !== undefined
    ) {
      return false;
    }
    if (delivered === undefined) {
      // A document this replica's own commit stored may never arrive in a
      // frame: the server does not send a replica its own change to a
      // document it holds, and ships a schema document only with a document
      // that refers to it. An accepted whole write names the stored version,
      // and content under a `cid:` id cannot change.
      return confirmed.acceptedWhole === true ||
        holdsImmutableContent(id, scope, record);
    }
    // Past its delivered seq, the confirmed state is an own accepted write
    // promoted locally, which a push through that seq has since covered.
    return confirmed.seq <= delivered.seq ||
      confirmed.seq <= this.#completeThroughSeq;
  }

  /** ISpaceReplica.holdsStoredValue. */
  holdsStoredValue(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): boolean {
    const key = this.#docKeyOf({ id, scope }, identity);
    const record = this.#docs.get(key);
    if (
      record === undefined || record.pending.length > 0 ||
      record.confirmed.localFold === true
    ) {
      return false;
    }
    const delivered = this.#delivered.get(key);
    // An accepted whole write stamps the version it promotes, a wave's
    // included, and a later accepted patch replaces that version with one
    // that carries no stamp.
    return record.confirmed.acceptedWhole === true ||
      (delivered !== undefined && record.confirmed.seq <= delivered.seq) ||
      holdsImmutableContent(id, scope, record);
  }

  /** Whether an optimistic local write for this doc is still pending — not
   *  yet promoted into the confirmed mirror (a parked accept keeps it
   *  pending until its marker arrives; CT-1927). */
  hasPendingWrite(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): boolean {
    const record = this.#docs.get(this.#docKeyOf({ id, scope }, identity));
    return record !== undefined && record.pending.length > 0;
  }

  /** ISpaceReplica.speculationRetirementView (server-execution v2
   * Phase 2, speculation.md §4): the doc's confirmed seq — with the
   * covering commit's class where known (the arrival-witness predicate,
   * RULED 2026-08-22) — every pending layer's localSeq, and the `cid:`
   * documents the confirmed version's CFC envelope names: the overlay
   * destination's retirement inputs. */
  speculationRetirementView(
    id: URI,
    scope?: CellScope,
  ): {
    confirmedSeq: number;
    coverClass?: CommitClass;
    pendingLocalSeqs: number[];
    envelopeDocuments: readonly URI[];
  } {
    const record = this.#docs.get(this.#docKeyOf({ id, scope }));
    if (record === undefined) {
      return { confirmedSeq: 0, pendingLocalSeqs: [], envelopeDocuments: [] };
    }
    return {
      confirmedSeq: record.confirmed.seq,
      ...(record.confirmed.coverClass === undefined
        ? {}
        : { coverClass: record.confirmed.coverClass }),
      pendingLocalSeqs: [
        ...new Set(record.pending.map((entry) => entry.localSeq)),
      ],
      envelopeDocuments: envelopeDocumentIds(record.confirmed.value),
    };
  }

  /** @inheritDoc */
  whenSpeculationSettled(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): Promise<void> | undefined {
    const record = this.#docs.get(this.#docKeyOf({ id, scope }, identity));
    const standing = new Set<Promise<void>>();
    for (const entry of record?.pending ?? []) {
      const settled = this.#speculativeLocalSeqs.get(entry.localSeq);
      if (settled !== undefined) standing.add(settled);
    }
    return standing.size === 0
      ? undefined
      : Promise.all(standing).then(() => {});
  }

  /** ISpaceReplica.ackedSeqOf (server-execution v2 Phase 2,
   * speculation.md §4): the store seq a local commit's accept committed
   * at, or undefined while it is unsettled — or if it was rejected, or
   * pruned from the bounded record (both read as "no ack floor": the
   * entry falls back to its confirmed read basis). */
  ackedSeqOf(localSeq: number): number | undefined {
    return this.#ackedSeqsByLocalSeq.get(localSeq);
  }

  /**
   * Resolves when the accepted commit at `localSeq` has been APPLIED to
   * this replica's settled view — immediately when its accept was
   * confirmed at verdict time, else when its PARKED accept promotes
   * (marker coverage via noteCaughtUpLocalSeq, or marker-channel death)
   * or dies with the parked set (reset/close, where the re-pull
   * re-derives the durable state).
   *
   * Server-execution v2 stage G's effect-retirement read barrier
   * (serving-loop.md §4): the outbox holds an effect's in-flight entry
   * until every completion commit's writes are readable, so a stale
   * re-admit of the same key dedupes instead of re-claiming against
   * unabsorbed state and firing a second egress. Since F1a
   * (settleSealedCommit → confirmPending), sealed commits — waves and
   * effect completions alike — confirm at verdict time and never park,
   * so for completions this resolves immediately: the barrier is the
   * BELT over that structural guarantee, and the parked branch below
   * remains for pushed (socket) commits under CT-1927.
   *
   * Callers sequence this AFTER the sealed commit's `settled` promise:
   * the confirm (or, for pushed commits, settleAccept's park-or-confirm
   * decision) runs inside settlement, so consulting the parked set
   * before settlement would race it.
   */

  /**
   * Queue one event append for this space (server-execution v2 Phase 3;
   * events.md §1, §5): the client's ONLY computational commit under the
   * flag. Fired-order discharge with retry across transport loss and
   * session replacement; a duplicate above the stream's dedupe horizon
   * resolves as delivered (`EventAppendDuplicateError` — events.md §5's
   * duplicate-submission rule). The returned promise settles with the
   * delivery outcome; rendering never waits on it (the echo is local).
   * The append carries the schema documents its payload's links reference
   * and this space does not hold, as a transaction writing those links
   * would (`#withPayloadSchemaDocuments`).
   */
  enqueueEventAppend(
    append: Omit<QueuedEventAppend, "clientSeq"> & { clientSeq?: number },
  ): Promise<EventAppendOutcome> {
    return this.#ensureEventAppendQueue().enqueue(
      this.#withPayloadSchemaDocuments(append),
    );
  }

  /**
   * Helper for `enqueueEventAppend()`, which returns `append` carrying the
   * closure of schema documents behind its payload's link schemas, from the
   * realm registry, less what this replica has confirmed the server holds.
   * Gated on `contentAddressedSchemas` as a transaction's link scan is: only
   * that writer stamps a link schema as a reference. Taken at enqueue, while
   * the registry is certain to hold what the sender's links name; a document
   * the server comes to hold meanwhile is installed as a no-op.
   */
  #withPayloadSchemaDocuments<T extends Pick<QueuedEventAppend, "payload">>(
    append: T,
  ): T {
    if (!getContentAddressedSchemasConfig() || append.payload === undefined) {
      return append;
    }
    const schemaDocuments: Record<string, JSONSchema> = {};
    const { missing } = deliverSchemaDocumentClosure(
      linkSchemaRefHashes(append.payload),
      (hash) => this.isContentAddressedDocPersisted(hash),
      (hash, schema) => {
        schemaDocuments[hash] = schema;
      },
    );
    for (const hash of missing.keys()) {
      logger.warn("event-append-schema-doc-missing", () => [
        "An event payload's link names a schema document the registry " +
        "cannot supply:",
        `cid:${hash}`,
      ]);
    }
    return Object.keys(schemaDocuments).length === 0
      ? append
      : { ...append, schemaDocuments };
  }

  async resolveEventAttention(
    eventId: string,
    seq: number,
    sidecarId: string,
    action: "retry" | "dismiss",
  ): Promise<EventAttentionResolveResult> {
    const { session } = await this.#activeSessionHandle();
    return await session.resolveEventAttention(eventId, seq, sidecarId, action);
  }

  /** @inheritDoc */
  async runPatternLifecycle(
    verb: PatternLifecycleVerb,
    body: FabricPlainObject,
  ): Promise<FabricPlainObject> {
    const { session } = await this.#activeSessionHandle();
    // A verb changes the space, so a late host hint may no longer move it.
    this.#markRouteWriteIssued();
    return await session.runPatternLifecycle(verb, body);
  }

  /** @inheritDoc */
  async administerInvites(
    invite: MemoryV2Client.InviteAdministration,
  ): Promise<FabricValue> {
    const { session } = await this.#activeSessionHandle();
    // Administration changes the space, as a verb does.
    this.#markRouteWriteIssued();
    return await session.administerInvites(invite);
  }

  /** Pending (undischarged) event intents — the offline queue's live
   * content, bounded by pending-intent count (speculation.md §5). */
  pendingEventAppends(): readonly QueuedEventAppend[] {
    return this.#eventAppendQueue?.pending ?? [];
  }

  #ensureEventAppendQueue(): EventAppendQueue {
    if (this.#eventAppendQueue === undefined) {
      this.#eventAppendQueue = new EventAppendQueue({
        space: this.#space,
        transact: async (commit) => {
          const { session } = await this.#activeSessionHandle();
          // The route-write marker rides the SAME beforeIssue hook as
          // ordinary commits (verdict blocker, 2026-08-12): an event
          // append is a stateful operation against this route, so once
          // one has issued, canReplaceProvisionalReplica() must answer
          // false — a late host hint may no longer swap the replica out
          // underneath the queue and strand its traffic on a closed
          // route.
          return await session.transact(
            commit,
            () => this.#markRouteWriteIssued(),
          );
        },
        // Allocated at SEND time from the replica's one counter, so the
        // increasing-localSeq send-order discipline (04-protocol §3.9)
        // holds across event appends and ordinary commits alike.
        nextLocalSeq: () => this.#nextLocalSeq++,
        store: this.#eventAppendQueueStore,
        pacing: this.#eventAppendPacing,
      });
    }
    return this.#eventAppendQueue;
  }

  whenApplied(localSeq: number): Promise<void> {
    if (!this.#parkedAccepts.has(localSeq)) return Promise.resolve();
    let waiter = this.#appliedWaiters.get(localSeq);
    if (waiter === undefined) {
      waiter = Promise.withResolvers<void>();
      this.#appliedWaiters.set(localSeq, waiter);
    }
    return waiter.promise;
  }

  #resolveAppliedWaiter(localSeq: number): void {
    const waiter = this.#appliedWaiters.get(localSeq);
    if (waiter !== undefined) {
      this.#appliedWaiters.delete(localSeq);
      waiter.resolve();
    }
  }

  /**
   * ISpaceReplica.unappliedForeignSeqFloor (server-execution v2 Phase 2's
   * settle input barrier): the lowest inbound seq still shadowed by an
   * own pending write, or `undefined` when nothing is. Prunes lazily —
   * an entry whose doc no longer has pending writes has become visible
   * (promotion fired the shadow-flip notification; a drop re-exposes the
   * confirmed value through the rejection path's own re-runs), so it no
   * longer bounds the wave's advance.
   */
  unappliedForeignSeqFloor(): number | undefined {
    if (this.#shadowedForeignSeqs.size === 0) return undefined;
    let floor: number | undefined;
    for (const [key, seqs] of this.#shadowedForeignSeqs) {
      const record = this.#docs.get(key);
      if (
        record === undefined || record.pending.length === 0 ||
        seqs.size === 0
      ) {
        this.#shadowedForeignSeqs.delete(key);
        continue;
      }
      for (const seq of seqs) {
        if (floor === undefined || seq < floor) floor = seq;
      }
    }
    return floor;
  }

  async close(): Promise<void> {
    this.#cancelTermination?.();
    this.#cancelTermination = undefined;
    this.#cancelServerSeq?.();
    this.#cancelServerSeq = undefined;
    this.#localCoverageObservers.clear();
    this.#viewPlanObservers.clear();
    this.#cancelViewCapabilityLost?.();
    this.#cancelViewCapabilityLost = undefined;
    this.#viewCapabilitySession = undefined;
    this.#viewPlans = [];
    const retireViewOwner = this.#viewOwnerRetired;
    this.#viewOwnerRetired = undefined;
    this.#viewOwnerVersion++;
    retireViewOwner?.();
    this.#closed = true;
    this.#closeSignal.resolve();
    this.#eventAppendQueue?.close();
    this.#resetConflictAdmissionState();
    this.#rejectCaughtUpLocalSeqWaiters(new Error("memory replica closed"));
    // Settle any queued (not-yet-sent) watch refresh first so its pull promise
    // cannot outlive close(); `#closed` also makes `#refreshWatchSet()` fail
    // closed for any refresh already in flight.
    this.#cancelQueuedWatchRefresh();
    this.#watchView?.close();
    this.#watchView = null;
    this.#operationSinks.clear();
    this.#accessListWatch?.cancel();
    this.#accessListWatch = undefined;
    // Also close the view the update consumer is bound to, in case it diverged
    // from #watchView; otherwise its pending next() never settles and the
    // `Promise.allSettled([...#updatePromises])` below hangs forever.
    this.#subscribedWatchView?.close();
    this.#subscribedWatchView = null;
    const sessionHandle = this.#sessionHandle;
    this.#sessionHandle = undefined;
    if (sessionHandle) {
      let resolved:
        | {
          client: SessionConnection;
          session: MemoryV2Client.SpaceSession;
        }
        | undefined;
      try {
        resolved = await sessionHandle;
      } catch {
        resolved = undefined;
      }
      if (resolved !== undefined) {
        // Ended on the server first, so a server that ends a closed
        // session's demand stops counting it as client demand now: a session
        // whose connection only closes stays demand there for its detach
        // grace, as one that may come back.
        await resolved.session.endOnServer();
        // Closing the client rejects every in-flight request (pulls/watch
        // refreshes) with a ConnectionError and closes the session's watch
        // view — the generic drain for any open watch, not just the two views
        // tracked above.
        await resolved.client.close();
      }
    }
    // With the client closed, every in-flight commit and read/watch pull has
    // been rejected and now settles promptly. Awaiting them here can no longer
    // hang and guarantees no transport promise is left pending when close()
    // resolves. Suppressed verdicts (server responses superseded by a local
    // rejection) live outside #commitPromises and join the same drain.
    await Promise.allSettled([
      ...this.#commitPromises,
      ...this.#suppressedVerdicts,
    ]);
    await Promise.allSettled([...this.#syncPromises]);
    await Promise.allSettled([...this.#updatePromises]);
    await Promise.allSettled([...this.#operationWatchRemovals.values()]);
    this.#operationWatchRemovals.clear();
    this.#syncTasks.clear();
    this.#watchSelectorTracker = new SelectorTracker<Result<Unit, PullError>>(
      () => this.#scopeKeyIdentity(),
    );
  }

  #resetConflictAdmissionState(): void {
    this.#caughtUpLocalSeq = 0;
    this.#staleFloor.clear();
    // Parked accepts die with the marker space: on reset the re-pull
    // re-derives durable state (which contains the accepted writes), and on
    // close there is nothing left to promote into. Their promises RESOLVE —
    // the commits succeeded durably; a caller must never see a durable
    // success reported as failure (CT-1950).
    for (const entry of this.#parkedAccepts.values()) {
      entry.settled.resolve();
    }
    this.#parkedAccepts.clear();
    // Their applied-waiters resolve rather than hang: the accepted writes
    // now arrive (or died) through the re-pull, so the barrier's question
    // — "has the settled view moved past the accept?" — is answered.
    for (const waiter of this.#appliedWaiters.values()) {
      waiter.resolve();
    }
    this.#appliedWaiters.clear();
    // Shadowed-foreign floors die with the marker space too: the re-pull
    // re-derives the durable state, so nothing stays invisible.
    this.#shadowedForeignSeqs.clear();
    this.#ackedSeqsByLocalSeq.clear();
  }

  #noteCaughtUpLocalSeq(localSeq: number | undefined): void {
    if (localSeq === undefined) {
      return;
    }
    this.#caughtUpLocalSeq = Math.max(this.#caughtUpLocalSeq, localSeq);
    // Apply parked accepts the marker now covers, ascending, BEFORE waking
    // marker waiters: gated code (readyToRetry retries) resumes against a
    // replica where every promotion COVERED BY THIS MARKER is settled.
    // Accepts decided but not yet covered — verdict received, coverage
    // still outstanding (the two moments CT-1950 splits) — remain parked
    // past this wake: their pending overlays stay visible and their
    // settlement promises unresolved until their own marker arrives.
    if (this.#parkedAccepts.size > 0) {
      const due = [...this.#parkedAccepts.keys()]
        .filter((parked) => parked <= this.#caughtUpLocalSeq)
        .sort((left, right) => left - right);
      for (const parked of due) {
        // Re-entrancy guard (Phase 2): confirmPending's flag-ON
        // shadow-flip notification runs subscriber callbacks
        // synchronously, and a callback that re-enters the replica
        // (reset, applyParkedAcceptsNow via a closing watch view) can
        // consume parked entries out from under this loop — so the
        // lookup tolerates an entry another frame already applied.
        const entry = this.#parkedAccepts.get(parked);
        if (entry === undefined) continue;
        this.#parkedAccepts.delete(parked);
        // Parked accepts are pushed transact accepts (sealed commits
        // never park — settleSealedCommit confirms directly): authored.
        this.#confirmPending(
          parked,
          entry.operations,
          entry.applied,
          "authored",
        );
        entry.settled.resolve();
      }
    }
    const ready: PromiseWithResolvers<void>[] = [];
    this.#caughtUpLocalSeqWaiters = this.#caughtUpLocalSeqWaiters.filter(
      (waiter) => {
        if (waiter.localSeq <= this.#caughtUpLocalSeq) {
          ready.push(waiter.pending);
          return false;
        }
        return true;
      },
    );
    for (const pending of ready) {
      pending.resolve();
    }
    // Ids whose staleness has now been caught up are fresh again; stop
    // pre-empting commits that read them.
    if (this.#staleFloor.size > 0) {
      for (const [key, floor] of this.#staleFloor) {
        if (floor <= this.#caughtUpLocalSeq) {
          this.#staleFloor.delete(key);
        }
      }
    }
  }

  #waitForCaughtUpLocalSeq(localSeq: number): Promise<void> {
    if (this.#closed) {
      return Promise.reject(new Error("memory replica closed"));
    }
    if (this.#caughtUpLocalSeq >= localSeq) {
      return Promise.resolve();
    }
    const pending = Promise.withResolvers<void>();
    this.#caughtUpLocalSeqWaiters.push({ localSeq, pending });
    return pending.promise;
  }

  #rejectCaughtUpLocalSeqWaiters(error: Error): void {
    const waiters = this.#caughtUpLocalSeqWaiters;
    this.#caughtUpLocalSeqWaiters = [];
    for (const waiter of waiters) {
      waiter.pending.reject(error);
    }
  }

  closeNow(): void {
    this.#cancelTermination?.();
    this.#cancelTermination = undefined;
    this.#cancelServerSeq?.();
    this.#cancelServerSeq = undefined;
    this.#localCoverageObservers.clear();
    this.#viewPlanObservers.clear();
    this.#cancelViewCapabilityLost?.();
    this.#cancelViewCapabilityLost = undefined;
    this.#viewCapabilitySession = undefined;
    this.#viewPlans = [];
    const retireViewOwner = this.#viewOwnerRetired;
    this.#viewOwnerRetired = undefined;
    this.#viewOwnerVersion++;
    retireViewOwner?.();
    this.#closed = true;
    this.#closeSignal.resolve();
    this.#eventAppendQueue?.close();
    this.#resetConflictAdmissionState();
    this.#cancelQueuedWatchRefresh();
    this.#watchView?.close();
    this.#watchView = null;
    this.#subscribedWatchView?.close();
    this.#subscribedWatchView = null;
    const sessionHandle = this.#sessionHandle;
    this.#sessionHandle = undefined;
    if (sessionHandle) {
      sessionHandle.then(({ client }) => client.close()).catch(() => {
        // The session never opened cleanly; there is nothing to close.
      });
    }
    // The fire-and-forget client.close() above rejects in-flight requests; drain
    // their read pulls too so no transport promise is left pending. Suppressed
    // verdicts settle off the same teardown rejection.
    void Promise.allSettled([...this.#syncPromises]);
    void Promise.allSettled([...this.#updatePromises]);
    void Promise.allSettled([...this.#operationWatchRemovals.values()]);
    this.#operationWatchRemovals.clear();
    void Promise.allSettled([...this.#suppressedVerdicts]);
    this.#rejectCaughtUpLocalSeqWaiters(new Error("memory replica closed"));
    this.#syncTasks.clear();
    this.#watchSelectorTracker = new SelectorTracker<Result<Unit, PullError>>(
      () => this.#scopeKeyIdentity(),
    );
  }

  async pull(
    entries: [WatchAddress, SchemaPathSelector | undefined][],
  ): Promise<Result<Unit, PullError>> {
    entries = entries.filter(([address]) =>
      !this.#isLocalSessionDocument(address)
    );
    if (entries.length === 0) {
      return { ok: {} };
    }
    // A store read-through answers the pull in place: the roots are read
    // from the store, and no watch reaches the session — the documents a
    // selector's schema would have crossed to are read on first access
    // instead, and a later commit touching a held document reaches the
    // replica through `integrateStoreWrites()`.
    const readThrough = this.#storeReadThrough();
    if (readThrough !== undefined) {
      this.#pullFromStore(readThrough, entries);
      return { ok: {} };
    }
    // The owed session remount, consumed BEFORE the watch-selector tracker
    // is consulted below — not only at `#memoizedSessionHandle()`. A
    // selector the tracker already covers is answered from it and never
    // reaches a
    // session at all, so consuming only at the mount point leaves precisely
    // the docs the replica had successfully read being served out of a
    // subscription the revocation killed. Found by independent review
    // (Cubic P1) and reproduced before fixing: the post-remount read
    // returned SUCCESS carrying the pre-revocation value. Idempotent and
    // cheap — a bare boolean test when nothing is owed.
    this.#consumeOwedSessionRemount();

    // A live replica's covered selector relies on its session for updates.
    // Terminal session failures invalidate that promise even when the local
    // document remains available; ordinary reconnects keep the session open.
    // An authorization denial takes the refresh path below instead, which
    // records a refused load for `repullRefused()` to make again once a
    // retry is admitted.
    const sessionError = this.sessionError();
    if (
      !this.#closed && sessionError !== undefined &&
      (sessionError.name !== "AuthorizationError" ||
        MemoryV2Client.isClientUpdateRequiredError(sessionError))
    ) {
      // A space that never connected owes these loads to the retry that
      // connects it, as a refused space owes its refused loads.
      if (MemoryV2Client.isFirstHandshakeFailure(sessionError)) {
        for (const entry of normalizeSyncEntries(entries)) {
          this.#refusedPulls.set(watchIdForEntry(entry[0], entry[1]), entry);
        }
      }
      return { error: toPullError(sessionError) };
    }

    const normalizedEntries = normalizeSyncEntries(entries);
    for (const [address] of normalizedEntries) {
      this.#rootWatchesOf(address).pulledInPass = this.#releasePasses;
    }
    // Phase 5's grant-scoped read gate, ENTRY-scoped (the F3 fix;
    // protocol.md §2): decided HERE, per caller, before the entries join
    // the coalesced watch-refresh batch — the batch shares ONE pending
    // promise across every concurrent caller, so a refusal thrown inside
    // the batch (the `#refreshWatchSet()` backstop below) poisons innocent
    // SPACE-scope foreign reads coalesced beside the offender: the
    // load-bearing §2b free-read row would fail intermittently whenever
    // any pattern persistently attempted one refused foreign scoped read.
    // Refusing the OFFENDING caller's pull keeps the refusal
    // action-scoped, the arc's standing refusal convention. The refusal
    // is typed rather than a `ConnectionError`: it heals only when the
    // target's access list changes. For the same reason the manager
    // registers no pending load for a read it has already refused
    // (`#registerPendingLoad()`), so a served event's preflight never
    // parks on one. A served run that reads the document's value is
    // withdrawn instead (`scopedReadStanding()`). A space-scope entry is
    // never gated and costs no turn here.
    if (this.#gateForeignScopedReads) {
      for (const [address] of normalizedEntries) {
        if ((normalizeCellScope(address.scope) ?? "space") === "space") {
          continue;
        }
        const refusal = await this.#foreignScopedReadRefusal(address);
        if (refusal !== undefined) return { error: refusal };
      }
    }
    // Compose the dedup key from per-part hashes instead of hashing a fresh
    // wrapper object: hashOf's frozen-object cache is only consulted at entry
    // level, so embedding the (large, already canonical) selector schema in a
    // fresh wrapper re-walked it on every pull. hashStringOf(schema) hits the
    // identity cache for frozen schemas and costs one walk for mutable ones.
    // JSON.stringify escapes every field, so ids/scopes/path segments
    // containing delimiter characters cannot produce ambiguous keys.
    const key = JSON.stringify(
      normalizedEntries.map(([address, selector]) => [
        address.id,
        normalizeCellScope(address.scope) ?? null,
        selector === undefined ? null : selector.path,
        selector?.schema === undefined ? null : hashStringOf(selector.schema),
        // The explicit instance (stage A) is part of the sync identity:
        // two instances of one doc are two syncs. `null` for the
        // universal keyless case — the OFF-arm key TEXT gains a trailing
        // `,null` per entry (this map is private, single-producer, never
        // serialized; the PARTITION is unchanged: every keyless entry
        // still dedupes exactly as before).
        address.scopeKey ?? null,
      ]),
    );
    const existing = this.#syncTasks.get(key);
    if (existing) {
      return await existing.promise;
    }

    const task: SyncTask = {
      entries: normalizedEntries,
      promise: Promise.resolve({ ok: {} } as Result<Unit, PullError>),
    };
    // Entries covered by an already-registered selector are not re-fetched,
    // but the covering watch may still be IN FLIGHT. A sync's contract is
    // "resolved means the data is locally available", so collect the covering
    // promises and await them — returning early here would let a caller (e.g.
    // handler-input presync) proceed before the doc-carrying response lands.
    // For coverage registered by a long-settled watch the promise is already
    // resolved and the await is a no-op.
    const coveredInFlight: Promise<Result<Unit, PullError>>[] = [];
    const newEntries = normalizedEntries.filter(([address, selector]) => {
      const baseAddress = {
        id: address.id,
        type: DOCUMENT_MIME,
        scope: normalizeCellScope(address.scope),
        ...(address.scopeKey !== undefined
          ? { scopeKey: address.scopeKey }
          : {}),
      };
      const [superset, supersetPromise] = this.#watchSelectorTracker
        .getSupersetSelector(
          baseAddress,
          selector,
        );
      if (superset !== undefined && supersetPromise !== undefined) {
        coveredInFlight.push(supersetPromise);
      }
      return superset === undefined;
    });
    if (newEntries.length === 0) {
      const results = await Promise.all(coveredInFlight);
      return results.find((result) => result.error) ?? { ok: {} };
    }
    task.entries = newEntries;
    this.#syncTasks.set(key, task);
    const fetchPromise = this.#enqueueWatchRefresh("pull", newEntries);
    // Mixed batch: some entries fetched here, others covered by in-flight
    // watches. The pull resolves only when ALL requested docs are locally
    // available, and concurrent same-key callers dedupe onto this COMBINED
    // wait (joining only `fetchPromise` would let them resolve before the
    // covered docs land).
    const combinedPromise = coveredInFlight.length === 0
      ? fetchPromise
      : (async (): Promise<Result<Unit, PullError>> => {
        const result = await fetchPromise;
        if (result.error) {
          return result;
        }
        const covered = await Promise.all(coveredInFlight);
        return covered.find((coveredResult) => coveredResult.error) ?? result;
      })();
    task.promise = combinedPromise;
    for (const [address, selector] of newEntries) {
      const baseAddress = {
        id: address.id,
        type: DOCUMENT_MIME,
        scope: normalizeCellScope(address.scope),
        ...(address.scopeKey !== undefined
          ? { scopeKey: address.scopeKey }
          : {}),
      };
      // The tracker promise is what FUTURE pulls covered by these selectors
      // await: their data is available once THIS fetch lands, independent of
      // this batch's own covered set — so register the raw fetch promise.
      this.#watchSelectorTracker.add(
        baseAddress,
        selector,
        fetchPromise,
      );
      this.#rootWatchesOf(address).watches.set(
        watchIdForEntry(address, selector, ""),
        selector,
      );
    }
    this.#syncPromises.add(combinedPromise);
    try {
      return await combinedPromise;
    } finally {
      this.#syncTasks.delete(key);
      this.#syncPromises.delete(combinedPromise);
      // Tracker cleanup is keyed on THIS batch's fetch result alone: a
      // failure in a covered watch belongs to the pull that registered it,
      // and must not invalidate selectors whose fetch succeeded here.
      const result = await fetchPromise;
      if (result.error) {
        if (
          isPermanentAuthorizationFailure(result.error) ||
          MemoryV2Client.isFirstHandshakeFailure(this.sessionError())
        ) {
          for (const entry of newEntries) {
            this.#refusedPulls.set(watchIdForEntry(entry[0], entry[1]), entry);
          }
        }
        for (const [address, selector] of newEntries) {
          const baseAddress = {
            id: address.id,
            type: DOCUMENT_MIME,
            scope: normalizeCellScope(address.scope),
            ...(address.scopeKey !== undefined
              ? { scopeKey: address.scopeKey }
              : {}),
          };
          this.#watchSelectorTracker.delete(
            baseAddress,
            selector,
          );
          this.#rootWatches.get(this.#docKeyOf(address))?.watches.delete(
            watchIdForEntry(address, selector, ""),
          );
        }
      }
    }
  }

  /** The watches rooted at `address`, recorded as pulled in no pass yet. */
  #rootWatchesOf(address: WatchAddress): RootWatches {
    const key = this.#docKeyOf(address);
    let root = this.#rootWatches.get(key);
    if (root === undefined) {
      root = { address, key, watches: new Map(), pulledInPass: -1 };
      this.#rootWatches.set(key, root);
    }
    return root;
  }

  /**
   * Whether the replica keeps the document at `address`: a local write to it
   * is pending, a sink is registered on it, something in the runtime reads
   * it, or the replica's owner watches it for as long as the space is open.
   */
  #holds(address: LocalDocAddress, key = this.#docKeyOf(address)): boolean {
    return (this.#docs.get(key)?.pending.length ?? 0) > 0 ||
      this.#sinks.has(key) || this.#isRead(address) ||
      this.#isKeptWhileOpen(key);
  }

  /**
   * Whether `key` is that of a document `SpaceReplicaOptions.keptWhileOpen`
   * names.
   */
  #isKeptWhileOpen(key: string): boolean {
    for (const address of this.#keptWhileOpen()) {
      if (this.#docKeyOf(address) === key) return true;
    }
    return false;
  }

  /**
   * Whether nothing uses this replica, so that its space can be released
   * ("Releasing a space's session" in `docs/features/document-release.md`):
   * it keeps and watches no document, no write, load or watch change of its
   * is under way, nothing subscribes through it, and its session is neither
   * being opened nor refused. The watch of the space's access list that a
   * gated replica keeps for itself, and the access list it keeps loaded, do
   * not count, and neither do the documents its owner watches for as long as
   * the space is open (`SpaceReplicaOptions.keptWhileOpen`), unless a write
   * to one is pending. A replica that still watches a document while its
   * connection is not connected is in use. Only a provider not yet destroyed
   * asks, so the replica it asks has not closed.
   */
  isUnused(): boolean {
    const accessList = this.#accessListWatch === undefined
      ? undefined
      : docKey(aclDocId(this.#space) as URI, "space");
    const kept = new Set<string>();
    for (const address of this.#keptWhileOpen()) {
      kept.add(this.#docKeyOf(address));
    }
    const own = new Set(kept);
    if (accessList !== undefined) own.add(accessList);
    const only = (among: Set<string>, keys: Iterable<string>): boolean => {
      for (const key of keys) if (!among.has(key)) return false;
      return true;
    };
    const onlyOwn = (keys: Iterable<string>) => only(own, keys);
    // A document kept while the space is open is always held, so one the
    // server retracted stays recorded as held for as long as the space is
    // open, and does not keep it open.
    const onlyKept = (keys: Iterable<string>) => only(kept, keys);
    const ownSinks = accessList === undefined
      ? 0
      : this.#sinks.get(accessList)?.size ?? 0;
    const ownWritePending = [...own].some((key) =>
      (this.#docs.get(key)?.pending.length ?? 0) > 0
    );
    return onlyOwn(this.#docs.keys()) && !ownWritePending &&
      onlyOwn(this.#rootWatches.keys()) && onlyOwn(this.#delivered.keys()) &&
      onlyKept(this.#owedWatches.keys()) &&
      onlyKept(this.#retractedHeld.keys()) &&
      this.#quarantined.size === 0 && this.#sinkCount === ownSinks &&
      this.#operationSinks.size === 0 && this.#syncTasks.size === 0 &&
      this.#syncPromises.size === 0 && this.#commitPromises.size === 0 &&
      this.#inFlightCommits.size === 0 && this.#suppressedVerdicts.size === 0 &&
      this.#rejectedPendingLayers.size === 0 &&
      this.#operationWatchRemovals.size === 0 &&
      this.#parkedAccepts.size === 0 && this.#watchRefreshInFlight === 0 &&
      this.#queuedWatchRefresh === null &&
      (this.#eventAppendQueue?.pending.length ?? 0) === 0 &&
      this.#viewOwnerRetired === undefined && this.#viewPlans.length === 0 &&
      !(this.#sessionHandle !== undefined && !this.sessionAnswered()) &&
      this.#sessionAdmissionError === undefined &&
      this.authorizationError() === undefined &&
      // Releasing the space asks the session to remove the watches the
      // replica still has (`removeWatchesForRelease()`), which a session
      // that is not connected cannot answer. A later pass releases it.
      (this.#rootWatches.size === 0 ||
        this.#sessionClient?.connectionState === "connected");
  }

  /**
   * What a replica opened in this space after it is released needs to carry
   * on this one's session: the session's id, its latest token and the
   * server sequence it has seen, which a resume presents, and the local
   * sequence its next commit takes, since the session's commits never reuse
   * one. Absent when no session was opened.
   */
  releasedSession(): ReleasedSession | undefined {
    const session = this.#sessionSession;
    if (session === undefined) return undefined;
    return {
      sessionId: session.sessionId,
      seenSeq: session.serverSeq,
      ...(session.sessionToken !== undefined
        ? { sessionToken: session.sessionToken }
        : {}),
      nextLocalSeq: this.#nextLocalSeq,
    };
  }

  /**
   * Takes up `released`, the session a released replica of this space left
   * (`releasedSession()`): this replica's commits go on from its local
   * sequence.
   */
  continueReleasedSession(released: ReleasedSession): void {
    this.#nextLocalSeq = Math.max(this.#nextLocalSeq, released.nextLocalSeq);
  }

  /**
   * Removes from the session the watches rooted at each document the replica
   * does not hold (`#holds()`) and has neither read nor pulled since the
   * previous pass began, and resolves to those roots once the session has
   * answered. A document the replica holds that no watch of its own covers is
   * first watched on its own, with a selector that follows no links, so that
   * no removal can take it from the session. Of the documents the answer says
   * the session no longer covers, one that something began to hold while the
   * removal was on its way keeps its value and is watched again on its own
   * (`#watchAgain()`); every other one is emptied as any removal empties it
   * and, unless a local write to it is pending, dropped, so that a later read
   * of it loads it again. A pass begins by watching again each document an
   * earlier pass could not watch again, or by dropping it if nothing holds it
   * any more. A root read or pulled since the previous pass is
   * kept for the next one, so a document loaded for a read not yet made, or
   * read into a value that follows its links later, stays loaded through the
   * pass that follows; the result says whether any root was kept for that
   * reason alone (`deferred`), which a later pass may release. A session
   * whose server cannot remove a watch by id (`watchRemoveV1`) keeps every
   * watch, and defers nothing.
   */
  async releaseUnread(): Promise<ReleasePassResult> {
    const pass = this.#releasePasses++;
    if (this.#closed) return { released: [], deferred: false };
    for (const remove of this.#owedWatches.values()) {
      if (this.#holds(removedAddress(remove))) this.#watchAgain(remove);
      else this.#dropReleased(remove);
    }
    for (const [key, remove] of this.#retractedHeld) {
      if (this.#holds(removedAddress(remove))) continue;
      this.#retractedHeld.delete(key);
      this.#dropReleased(remove);
    }
    if (this.#sessionClient === undefined) {
      return { released: [], deferred: false };
    }
    const recent = (root: RootWatches) =>
      root.pulledInPass >= pass ||
      (this.#docs.get(root.key)?.readInPass ?? -1) >= pass;
    const releasable = (root: RootWatches) =>
      !recent(root) && !this.#holds(root.address, root.key);
    // A root kept only for having been loaded or read since the previous
    // pass began is one the next pass may release.
    let deferred = false;
    let anyReleasable = false;
    for (const root of this.#rootWatches.values()) {
      if (this.#holds(root.address, root.key)) continue;
      if (recent(root)) deferred = true;
      else anyReleasable = true;
    }
    if (!anyReleasable) return { released: [], deferred };
    let session: MemoryV2Client.SpaceSession;
    try {
      const { client } = await this.#activeSessionHandle();
      if (client.serverFlags?.watchRemoveV1 !== true) {
        return { released: [], deferred: false };
      }
      const unwatched: LocalDocAddress[] = [];
      for (const [key, delivered] of this.#delivered) {
        if ((this.#rootWatches.get(key)?.watches.size ?? 0) > 0) continue;
        const address = {
          id: delivered.id,
          scope: delivered.scope,
          ...(delivered.scopeKey !== undefined
            ? { scopeKey: delivered.scopeKey }
            : {}),
        };
        if (this.#holds(address, key)) unwatched.push(address);
      }
      const failure = (await Promise.all(
        unwatched.map((address) => this.#watchDocument(address)),
      )).find((result) => result.error !== undefined);
      if (failure !== undefined) throw failure.error;
      ({ session } = await this.#activeSessionHandle());
    } catch (error) {
      // A session that cannot be reached, or a held document that cannot be
      // watched on its own, keeps every watch for a later pass.
      if (!this.#closed) {
        logger.warn("release-watches-deferred", () => [
          "keeping the watches of documents nothing reads for a later pass:",
          error,
        ]);
      }
      return { released: [], deferred };
    }
    // From here to the removal request nothing awaits, so a pull that finds
    // a released root untracked asks for its watch after the removal.
    const released: RootWatches[] = [];
    for (const root of this.#rootWatches.values()) {
      if (!releasable(root)) {
        // A root read while the pass waited above is kept for the next pass,
        // as one read before it began is.
        if (!this.#holds(root.address, root.key)) deferred = true;
        continue;
      }
      released.push(root);
      this.#rootWatches.delete(root.key);
      const baseAddress = {
        id: root.address.id,
        type: DOCUMENT_MIME,
        scope: normalizeCellScope(root.address.scope),
        ...(root.address.scopeKey !== undefined
          ? { scopeKey: root.address.scopeKey }
          : {}),
      };
      for (const [watchId, selector] of root.watches) {
        this.#watchSelectorTracker.delete(baseAddress, selector);
        this.#refusedPulls.delete(watchId);
      }
    }
    const watchIds = released.flatMap((root) => [...root.watches.keys()]);
    if (watchIds.length === 0) return { released: [], deferred };
    const roots = released.map((root) => root.address);
    this.#onWatchesReleased?.(roots);
    try {
      const { view } = await session.watchRemoveSync(watchIds, (mutation) => {
        if (this.#closed) return;
        // A document something began to hold while the removal was on its
        // way keeps its value and is watched again on its own; the answer to
        // that watch brings it up to date.
        const { sync: applied, held } = this.#keepHeld(
          this.#withoutLocalSessionDocuments(mutation.sync),
        );
        this.#integrateWatchMutation({ ...mutation, sync: applied });
        this.#forgetRemoved(applied.removes);
        for (const remove of held) this.#watchAgain(remove);
      });
      if (this.#closed) view.close();
    } catch (error) {
      if (!this.#closed) {
        logger.warn("release-watches-failed", () => [
          "failed to remove the watches of documents nothing reads:",
          error,
        ]);
      }
      // A later pass offers them again. Their selectors stay untracked, so a
      // pull in the meantime asks the session for its watch rather than
      // trusting one the failed request may already have removed.
      for (const root of released) {
        if (!this.#rootWatches.has(root.key)) {
          this.#rootWatches.set(root.key, root);
        }
      }
      return { released: [], deferred };
    }
    return { released: roots, deferred };
  }

  /**
   * Removes from the session every watch this replica still has, ahead of
   * the close that releases its space. A replica nothing uses has only the
   * watches it keeps for itself, the access list's and those of
   * `SpaceReplicaOptions.keptWhileOpen`, which no release pass removes. The
   * server remembers what it delivered to a session for as long as the
   * session can be resumed, and the replica that resumes this one starts
   * with nothing, so a watch left in place would bring that replica only
   * the document's later changes. A replica whose connection is not
   * connected is in use (`isUnused()`), so the removal is asked of a
   * connected session; if the connection drops before the answer, the
   * removal waits for the session to be restored. Where the server cannot
   * remove a watch by id (`watchRemoveV1`), the watches stay, and the
   * resuming replica receives each such document when it next changes. A
   * removal whose answer has not arrived ends, as a failed one, when the
   * replica closes.
   */
  async removeWatchesForRelease(): Promise<void> {
    const session = this.#sessionSession;
    const watchIds = [...this.#rootWatches.values()].flatMap((root) => [
      ...root.watches.keys(),
    ]);
    if (
      session === undefined || watchIds.length === 0 ||
      this.#sessionClient?.serverFlags?.watchRemoveV1 !== true
    ) {
      return;
    }
    try {
      // The answer is not applied: the replica closes next, and its
      // documents go with it.
      await session.watchRemoveSync(watchIds);
    } catch (error) {
      if (this.#closed) return;
      logger.warn("release-space-watches-failed", () => [
        `failed to remove the watches of the released space ${this.#space}:`,
        error,
      ]);
    }
  }

  /**
   * Drops each document a removal the frame applied left absent, unless a
   * local write to it is pending, and reports the ones it dropped.
   */
  #forgetRemoved(removes: readonly SessionSync["removes"][number][]): void {
    const dropped: LocalDocAddress[] = [];
    for (const remove of removes) {
      const address = removedAddress(remove);
      const key = this.#docKeyOf(address);
      if ((this.#docs.get(key)?.pending.length ?? 0) > 0) continue;
      this.#docs.delete(key);
      if (address.id.startsWith("cid:")) {
        this.#kickedCfcSchemaPulls.delete(address.id.slice("cid:".length));
      }
      dropped.push(address);
    }
    if (dropped.length > 0) this.#onDocumentsDropped?.(dropped);
  }

  /**
   * Splits a frame's removals into the ones to apply and the ones of
   * documents the replica holds (`#holds()`), which keep their value for the
   * caller to settle: watched again on their own when the frame answers a
   * removal of this replica's (`#watchAgain()`), or kept unwatched until
   * nothing holds them when the server pushed it (`#retractedHeld`). A held
   * document loses its delivery record and its watched mark here: the
   * session no longer keeps it current, so nothing may count it as
   * delivered. One with a local write pending is shadowed, since the
   * session reports nothing about it from here on: the sentinel 1 holds W
   * until the shadow clears.
   */
  #keepHeld(
    sync: SessionSync,
  ): { sync: SessionSync; held: SessionSync["removes"][number][] } {
    const held = sync.removes.filter((remove) =>
      this.#holds(removedAddress(remove))
    );
    if (held.length === 0) return { sync, held };
    for (const remove of held) {
      const key = this.#docKeyOf(removedAddress(remove));
      this.#delivered.delete(key);
      this.#watchedIds.delete(key);
      if ((this.#docs.get(key)?.pending.length ?? 0) === 0) continue;
      let seqs = this.#shadowedForeignSeqs.get(key);
      if (seqs === undefined) {
        seqs = new Set();
        this.#shadowedForeignSeqs.set(key, seqs);
      }
      seqs.add(1);
    }
    const kept = new Set(held);
    return {
      sync: {
        ...sync,
        removes: sync.removes.filter((remove) => !kept.has(remove)),
      },
      held,
    };
  }

  /**
   * Watches on its own a document a release removed after something began to
   * hold it. If that fails, the document keeps its value and the next pass
   * tries again (`#owedWatches`), since a reader of it need not load it
   * again. If the space refuses the watch outright, the document is removed
   * as the release removed it, so that its readers meet the refusal rather
   * than keep a value the session no longer keeps current; one with a local
   * write pending keeps that write over an emptied base, as under any
   * removal.
   */
  #watchAgain(remove: SessionSync["removes"][number]): void {
    const key = this.#docKeyOf(removedAddress(remove));
    this.#owedWatches.delete(key);
    void this.#watchDocument(removedAddress(remove)).then(
      (result) => result.error,
      toPullError,
    ).then((error) => {
      if (error === undefined || this.#closed) return;
      logger.warn("watch-again-failed", () => [
        "a document held during its release could not be watched again:",
        remove.id,
        error,
      ]);
      if (isPermanentAuthorizationFailure(error)) this.#dropReleased(remove);
      // A retraction pushed meanwhile has settled the document: it stays
      // unwatched for its holder, and the pass that finds it held by
      // nothing drops it.
      else if (!this.#retractedHeld.has(key)) {
        this.#owedWatches.set(key, remove);
      }
    });
  }

  /**
   * Empties and drops a document a release removed, as the removal would
   * have had nothing held it.
   */
  #dropReleased(remove: SessionSync["removes"][number]): void {
    this.#applySessionSync({
      type: "sync",
      fromSeq: 0,
      toSeq: 0,
      upserts: [],
      removes: [remove],
    }, "integrate");
    this.#forgetRemoved([remove]);
  }

  /**
   * Integrates the answer to a watch mutation, unless the replica has closed:
   * the frames that arrived ahead of it, then its own by way of
   * `applyResponse`, then the view's later frames as they come. The mutation's
   * `consume` calls this, so that the later frames follow the answer.
   */
  #integrateWatchMutation(
    { view, precedingSyncs, sync }: MemoryV2Client.WatchMutationResult,
    applyResponse: (frame: SessionSync) => void = (frame) =>
      this.#applySessionSync(frame, "integrate"),
  ): void {
    if (this.#closed) return;
    this.#watchView = view;
    for (const precedingSync of precedingSyncs) {
      this.#applySessionSync(precedingSync, "integrate");
    }
    applyResponse(sync);
    this.#consumeWatchView(view);
  }

  async commitNative(
    transaction: NativeStorageCommit,
    source?: IStorageTransaction,
    options?: NativeCommitOptions,
  ): Promise<Result<Unit, StorageTransactionRejected>> {
    const preconditions = activeCommitPreconditions(transaction.preconditions);
    const operations = withCommitTiming(
      ["commitNative", "normalize"],
      () => this.#wholeOverLocalFolds(documentOperationsOf(transaction)),
    );

    const sqliteOps = transaction.sqliteOps ?? [];
    const applyOps = transaction.applyOps ?? [];

    if (
      operations.length === 0 &&
      !preconditions?.length &&
      sqliteOps.length === 0 &&
      applyOps.length === 0
    ) {
      return { ok: {} };
    }

    return await withCommitTiming(
      ["commitNative", "commitOperations"],
      () =>
        this.#commitOperations(
          operations,
          source,
          preconditions,
          sqliteOps,
          options,
          applyOps,
        ),
    );
  }

  /**
   * Seal a native commit into the optimistic overlay without pushing it
   * (server-execution v2, serving-loop.md §3d): the local half of
   * commitNative — normalize, build the client commit with its read set,
   * apply pending, notify — with the store half deferred to `verdict`. The
   * wave accumulator resolves the verdict at its commit step: `committed`
   * promotes the pending writes at the wave commit's seq, `withdrawn`
   * rolls them back through the same rejection path a refused push takes —
   * EXCEPT the `superseded` variant (speculation.md §4's retirement),
   * which routes through `#finalizeSupersededSpeculation`: a
   * SUCCESS-shaped drop that skips the rejection machinery, does not
   * cascade-reject dependants (an authored commit that read the echo is
   * decided by the store's CAS — and since the leg-C export refusal, a
   * dependent basis naming the echo never exports at all), and settles
   * ok. The pending overlay this leaves behind is the wave's layered
   * view — later action runs read the sealed writes through the
   * ordinary read path until the verdict settles them.
   */
  sealNative(
    transaction: NativeStorageCommit,
    source: IStorageTransaction | undefined,
    verdict: Promise<SealedCommitVerdict>,
    options?: {
      readonly speculative?: boolean;
      readonly identity?: ScopeKeyIdentity;
      readonly reads?: ClientCommit["reads"];
    },
  ): SealedNativeCommit {
    return this.#sealOperations(
      this.#wholeOverLocalFolds(
        documentOperationsOf(transaction),
        options?.identity,
      ),
      source,
      activeCommitPreconditions(transaction.preconditions),
      transaction.sqliteOps ?? [],
      verdict,
      options,
      transaction.applyOps ?? [],
    );
  }

  sealReads(
    reads: readonly { id: URI; scope?: CellScope }[],
    identity?: ScopeKeyIdentity,
  ): SealedReads | undefined {
    const pending = new Map<string, DependentRead>();
    for (const { id, scope } of reads) {
      const key = docKey(id, this.instanceKey(scope, identity));
      const localSeq = this.#docs.get(key)?.pending.map((version) =>
        version.localSeq
      ) ?? [];
      if (localSeq.length > 0) pending.set(key, { id, scope, localSeq });
    }
    if (pending.size === 0) return undefined;
    const dependent = { reads: [...pending.values()], rejected: false };
    this.#readDependents.add(dependent);
    // Once every commit whose layers it read has settled, nothing can reject
    // it. A rejected commit settles only after its cascade.
    Promise.all(
      dependent.reads.flatMap(({ localSeq }) => localSeq).map((seq) =>
        this.#commitOutcomeBySeq.get(seq) ?? this.#speculativeLocalSeqs.get(seq)
      ),
    ).finally(() => this.#readDependents.delete(dependent));
    return { rejectedLocally: () => dependent.rejected };
  }

  /**
   * The operations, preconditions, and read set `transaction` hands the
   * store, as {@link sealNative} builds them into a sealed commit, without
   * applying anything here: for a committer that commits to the store
   * ahead of sealing the same transaction into this replica, which needs
   * the store's shape before the replica has seen the writes. The reads
   * are `source`'s, against this replica's records for `identity`'s
   * instances as they stand, so a pending read names the durable basis
   * beneath the layers it saw; handed back to {@link sealNative} as its
   * `reads`, they are the one snapshot both the store and the seal rest
   * on.
   */
  storeCommitOf(
    transaction: NativeStorageCommit,
    source: IStorageTransaction | undefined,
    identity?: ScopeKeyIdentity,
  ): {
    operations: ClientCommit["operations"];
    preconditions: readonly CommitPrecondition[];
    reads: ClientCommit["reads"];
  } {
    refuseApplyOps(transaction, "a store commit built ahead of its seal");
    const operations = this.#wholeOverLocalFolds(
      documentOperationsOf(transaction),
      identity,
    );
    return {
      operations: storeOperationsOf(operations, transaction.sqliteOps ?? []),
      preconditions: activeCommitPreconditions(transaction.preconditions),
      reads: this.#readsOverLocalFolds(
        operations,
        this.#buildReads(source, this.#nextLocalSeq, identity),
        identity,
      ),
    };
  }

  #sealOperations(
    operations: NativeCommitOperation[],
    source: IStorageTransaction | undefined,
    preconditions: readonly CommitPrecondition[],
    sqliteOps: readonly SqliteOperation[],
    verdict: Promise<SealedCommitVerdict>,
    options?: {
      readonly speculative?: boolean;
      readonly identity?: ScopeKeyIdentity;
      readonly reads?: ClientCommit["reads"];
    },
    applyOps: readonly NativeTextEdit[] = [],
  ): SealedNativeCommit {
    // The tx→replica identity seam (server-execution v2 stage A, OW17): a
    // served per-instance run seals under ITS identity — its ops apply to
    // that identity's local instances, its read set is built against
    // those instances' pending stacks, and its verdict settles exactly
    // them (the in-flight entry remembers the identity). Absent = the
    // replica's own, byte-identical to before.
    const identity = options?.identity;
    const localSeq = this.#nextLocalSeq++;
    if (source !== undefined) {
      recordCommitLocalSeq(source, this.#space, localSeq);
    }
    const commit: ClientCommit = {
      localSeq,
      reads: this.#readsOverLocalFolds(
        operations,
        options?.reads ?? this.#buildReads(source, localSeq, identity),
        identity,
      ),
      // Cell ops first, then folded SQLite ops, then collaborative-field
      // edits — the same commit shape commitOperations builds, so the wave
      // batch is made of ordinary client commits.
      operations: storeOperationsOf(operations, sqliteOps, applyOps),
      ...(preconditions.length > 0
        ? { preconditions: [...preconditions] }
        : {}),
    };
    const touched = this.#touchedOf(operations, identity);
    const hasSemanticOperations = operations.length > 0;
    const shouldNotifySubscribers = hasSemanticOperations &&
      this.#hasNotificationSubscribers();
    const shouldNotifySinks = hasSemanticOperations &&
      this.#hasSinkSubscribers(touched);
    const before = shouldNotifySubscribers
      ? Differential.checkout(
        this,
        touched.map(({ id, scope, scopeKey }) =>
          snapshotState(this, id, scope, scopeKey)
        ),
        this.#scopeKeyIdentity(),
      )
      : undefined;

    // A speculative layer is registered before it is applied, so that a
    // durable read made from a notification below already reads past it.
    const speculationSettled = options?.speculative === true
      ? Promise.withResolvers<void>()
      : undefined;
    if (speculationSettled !== undefined) {
      this.#speculativeLocalSeqs.set(localSeq, speculationSettled.promise);
    }

    const reads = readsByDocument(commit.reads);
    for (const operation of operations) {
      this.#applyPending(
        withTextEditsShown(operation, applyOps),
        localSeq,
        reads,
        identity,
      );
    }

    if (before !== undefined) {
      const optimistic = before.compare(this);
      this.#subscription.next({
        type: "commit",
        space: this.#space,
        changes: optimistic,
        source,
      });
      if (shouldNotifySinks) {
        this.#notifySinks(optimistic);
      }
    } else if (shouldNotifySinks) {
      this.#notifySinksForIds(touched);
    }

    // Registered unconditionally — unlike a pushed commit, a sealed commit
    // needs the entry even with zero pending reads: reset() sweeps
    // in-flight entries to reject them locally, and a sealed commit's
    // verdict is held externally by the wave, so without the entry a reset
    // would strand its pending writes until a verdict for a wave that no
    // longer exists.
    const inFlight = this.#registerInFlightCommit(
      localSeq,
      operations,
      commit,
      source,
      { alwaysRegister: true, identity },
    )!;
    const settled = this.#settleSealedCommit(inFlight, verdict);
    if (speculationSettled === undefined) {
      // Durable sealed commits (the wave's) join the synced() barrier
      // and the ordered-push outcome map as any commit does. A CLIENT
      // SPECULATION entry joins NEITHER (speculation.md §1: the overlay
      // is process-memory only, never synced, never committed): a
      // client settle must not wait on the echo's retirement, and no
      // push ordering ever involves it. Its in-flight registration
      // (inside settleSealedCommit) still happens, so reset sweeps and
      // origin-drop cascades reach the echo.
      this.#commitPromises.add(settled);
      this.#commitOutcomeBySeq.set(
        localSeq,
        settled.catch(() => {}).finally(() => {
          this.#commitOutcomeBySeq.delete(localSeq);
        }),
      );
      settled.finally(() => {
        this.#commitPromises.delete(settled);
      });
    } else {
      // The speculative seq stays tracked for the export refusal
      // (speculation.md §6, RULED 2026-08-13): while any pending stack
      // carries this layer, a pushed commit's read basis naming it is
      // refused in commitOperations. Settlement (retirement or
      // withdrawal) drops the pending layers before `settled` resolves,
      // so removal here never races a stack that still names the seq.
      settled.then(() => {}, () => {}).finally(() => {
        this.#speculativeLocalSeqs.delete(localSeq);
        speculationSettled.resolve();
      });
    }
    return {
      localSeq,
      commit,
      settled,
      rejectedLocally: () => inFlight.localRejectionValue !== undefined,
    };
  }

  /** Records accepted sealed operations before their promotion continuation. */
  #noteSealedReceipt(
    localSeq: number,
    operations: NativeCommitOperation[],
    seq: number,
    identity?: ScopeKeyIdentity,
  ): void {
    const touched = this.#touchedOf(operations, identity);
    const changed = touched.filter(({ id, scope, scopeKey }) => {
      const record = this.#record(id, scope, undefined, scopeKey);
      return record.confirmed.localWavePromotion === undefined &&
        record.confirmed.seq >= seq &&
        record.pending.some((entry) => entry.localSeq === localSeq);
    });
    // The confirmed view can advance between receipt and settlement, or
    // already cover the receipt. Covered operations are present in that value;
    // partial local wave promotions still need their pending contributions.
    this.#integrateAround(changed, () => {
      for (const { id, scope, scopeKey } of touched) {
        const record = this.#record(id, scope, undefined, scopeKey);
        for (const entry of record.pending) {
          if (entry.localSeq === localSeq) entry.acceptedSeq = seq;
        }
        record.materialized = undefined;
      }
    });
  }

  async #settleSealedCommit(
    inFlight: InFlightCommit,
    verdict: Promise<SealedCommitVerdict>,
  ): Promise<Result<Unit, StorageTransactionRejected>> {
    const { localSeq, operations, commit, source, identity } = inFlight;
    try {
      const outcome = await Promise.race([
        verdict.then(
          (v) => {
            if (
              "committed" in v && inFlight.localRejectionValue === undefined
            ) {
              this.#noteSealedReceipt(
                localSeq,
                operations,
                v.committed.seq,
                identity,
              );
            }
            return { verdict: v };
          },
          // The accumulator's contract is to resolve every verdict; a
          // rejection is a wave-machinery bug, mapped to a withdrawal so
          // the pending writes still roll back instead of stranding.
          (reason) => ({
            verdict: {
              withdrawn: {
                message: `wave verdict rejected: ${describeFailure(reason)}`,
              },
            } satisfies SealedCommitVerdict,
          }),
        ),
        inFlight.localRejection.promise.then((rejection) => ({ rejection })),
      ]);
      if ("rejection" in outcome) {
        // A local rejection (dependency cascade, replica reset) beat the
        // wave's verdict; the eventual verdict is moot. A late `committed`
        // flags a wave that outlived its replica — the analogue of
        // suppressLateVerdict's warn.
        verdict.then((v) => {
          if ("committed" in v) {
            logger.warn("seal-late-commit", () => [
              "wave committed a sealed commit after its local rejection; " +
              "write not promoted",
              { localSeq },
            ]);
          }
        }, () => {});
        return await this.#finalizeRejection(
          localSeq,
          operations,
          source,
          outcome.rejection,
          { identity },
        );
      }
      const v = outcome.verdict;
      if ("withdrawn" in v) {
        if (
          (v.withdrawn as { superseded?: true }).superseded === true
        ) {
          // Speculation retirement (server-execution v2 Phase 2,
          // speculation.md §4): a SUCCESS-shaped withdrawal — the
          // authoritative derivation covers the echo, the store wins by
          // construction. Drop the pending writes and notify the
          // visible flip, but do NOT cascade-reject dependants (an
          // authored commit that read the echo is decided by the
          // store's CAS, not by the echo's lifecycle) and settle OK.
          return this.#finalizeSupersededSpeculation(
            localSeq,
            operations,
            source,
            identity,
          );
        }
        const withdrawalCause = "cause" in v.withdrawn
          ? v.withdrawn.cause
          : undefined;
        // Settlement consumers need the wave's structured distinction: a
        // dropped contribution may retry in place, while an abort/abandon
        // belongs to the enclosing lifecycle. Do not make them parse prose.
        const rejection = {
          ...this.#makeLocalRejection(commit, v.withdrawn.message),
          ...(withdrawalCause !== undefined
            ? { waveWithdrawalCause: withdrawalCause }
            : {}),
        };
        return await this.#finalizeRejection(
          localSeq,
          operations,
          source,
          rejection,
          { identity },
        );
      }
      // Locally-committed verdicts confirm IMMEDIATELY — never parked
      // (F1a, the completion-visibility wedge). A sealed commit's
      // verdict is resolved by the co-hosted executor (wave.ts /
      // space-server.ts) AFTER the engine applied the commit
      // synchronously through the engine-wave sink: the verdict IS the
      // store's answer, and verdict-time extrapolation is exactly as
      // current as this replica can be. CT-1927's parking exists to
      // keep a REMOTE mirror from promoting over missing foreign
      // novelty ordered before its accept — but engine-plane commits
      // bypass the server's transact path, which is the only place
      // catch-up marker obligations are staged (`noteExecutorCommit`
      // stages none), so a parked sealed accept's covering marker can
      // NEVER arrive. Routing through settleAccept therefore parked
      // these forever: `whenApplied` waiters never resolved, the
      // outbox's readability-gated retirement never retired (one
      // permanently-in-flight entry + one unresolved waiter leaked per
      // served effect), and any A→B→A input cycle starved deduping
      // against the dead entry. Residual extrapolation over foreign
      // novelty self-heals through the engine's own dirtiness fan-out
      // (`noteExecutorCommit` → frames). Pushed
      // (socket) commits keep full settleAccept semantics — remote
      // parking is untouched.
      // The cover class: a sealed native commit is the co-hosted
      // executor's wave commit (speculative seals resolve withdrawn and
      // never reach here) — the wave admission class, derived.
      if (source !== undefined) {
        recordCommitSeq(source, this.#space, v.committed.seq);
      }
      this.#confirmPending(
        localSeq,
        v.committed.dropped === undefined
          ? operations
          : this.#rollBackDroppedWrites(
            localSeq,
            operations,
            v.committed.dropped,
            identity,
          ),
        {
          seq: v.committed.seq,
          branch: commit.branch ?? DEFAULT_BRANCH,
          revisions: [],
        },
        "derived",
        identity,
      );
      return { ok: {} };
    } finally {
      this.#settleInFlightCommit(localSeq);
    }
  }

  /**
   * Rolls back the writes of the sealed commit at `localSeq` that its wave
   * commit left out, and returns the operations the wave commit carried,
   * whose layers stay pending for promotion at its seq. Each of `operations`
   * applied one layer to its document, in order. An operation dropped whole
   * takes its layer with it. A patch layer keeps the patches the wave commit
   * carried, marked accepted, so that it replays them as the store applied
   * them rather than showing the value its writer computed. Readers of the
   * documents that changed are notified, and in-flight commits that read
   * them through this commit's layers are rejected, as a withdrawal rejects
   * them.
   */
  #rollBackDroppedWrites(
    localSeq: number,
    operations: NativeCommitOperation[],
    dropped: DroppedSealedWrites,
    identity?: ScopeKeyIdentity,
  ): NativeCommitOperation[] {
    const unclaimed = new Map<DocumentRecord, PendingVersion[]>();
    const changes = operations.flatMap((operation, index) => {
      // A reset since the verdict leaves no record, or no layer of this
      // commit, to roll back.
      const record = this.#docs.get(this.#docKeyOf(operation, identity));
      if (record === undefined) return [];
      let layers = unclaimed.get(record);
      if (layers === undefined) {
        layers = record.pending.filter((entry) => entry.localSeq === localSeq);
        unclaimed.set(record, layers);
      }
      const layer = layers.shift();
      const drop = dropped.get(index);
      return layer === undefined || drop === undefined
        ? []
        : [{ operation, record, layer, drop }];
    });
    const removed = new Set<PendingVersion>();
    this.#integrateAround(
      this.#touchedOf(changes.map(({ operation }) => operation), identity),
      () => {
        for (const { record, layer, drop } of changes) {
          if (drop === "operation") {
            removed.add(layer);
            continue;
          }
          if (layer.op !== "patch") continue;
          const at = record.pending.indexOf(layer);
          record.pending[at] = {
            ...layer,
            patches: layer.patches.filter((_, patch) => !drop.has(patch)),
            accepted: true,
          };
          dropMaterializedSuffix(record, at);
        }
        if (removed.size > 0) this.#dropPending(localSeq, removed);
      },
    );
    const addressOf = (address: { id: string; scope?: CellScope }) =>
      `${normalizeCellScope(address.scope)}\0${address.id}`;
    const changed = new Set(
      changes.map(({ operation }) => addressOf(operation)),
    );
    this.#cascadeDroppedDependency(
      localSeq,
      (read) => changed.has(addressOf(read)),
    );
    return operations.filter((_, index) => dropped.get(index) !== "operation");
  }

  /**
   * Runs `change`, then notifies the subscribers and sinks watching
   * `touched` of what it changed there, as an `integrate` from `source`.
   */
  #integrateAround(
    touched: LocalDocAddress[],
    change: () => void,
    source?: IStorageTransaction,
  ): void {
    const shouldNotifySubscribers = touched.length > 0 &&
      this.#hasNotificationSubscribers();
    const shouldNotifySinks = touched.length > 0 &&
      this.#hasSinkSubscribers(touched);
    const before = shouldNotifySubscribers
      ? Differential.checkout(
        this,
        touched.map(({ id, scope, scopeKey }) =>
          snapshotState(this, id, scope, scopeKey)
        ),
        this.#scopeKeyIdentity(),
      )
      : undefined;
    change();
    if (before !== undefined) {
      const changes = before.compare(this);
      if ([...changes].length > 0) {
        this.#subscription.next({
          type: "integrate",
          space: this.#space,
          changes,
          ...(source !== undefined ? { source } : {}),
        });
        if (shouldNotifySinks) this.#notifySinks(changes);
      }
    } else if (shouldNotifySinks) {
      this.#notifySinksForIds(touched);
    }
  }

  /** Carries confirmed local session state into a fresh route replica. */
  transferLocalSessionStateTo(replacement: SpaceReplica): void {
    if (!this.#localSessionDocuments()) return;
    const prefix = `${this.instanceKey("session")}\0`;
    for (const [key, record] of this.#docs) {
      if (!key.startsWith(prefix)) continue;
      replacement.#docs.set(key, {
        confirmed: record.confirmed,
        pending: [],
      });
    }
    // Pending origins remain rejected in the replacement: the route reset
    // cancels their writes. Sequence numbers cannot be reused by new commits.
    for (const [seq, accepted] of this.#localSessionCommitAccepted) {
      replacement.#localSessionCommitAccepted.set(seq, accepted);
    }
    replacement.#nextLocalSeq = this.#nextLocalSeq;
  }

  reset(): void {
    // Every unsettled in-flight commit's optimistic pending write is about to
    // be wiped by #docs.clear(); locally reject each so its pushCommit
    // finalizes promptly instead of waiting on a server verdict for state
    // that no longer exists. readyToRetry resolves immediately (nothing to
    // repair — the replica is being rebuilt from scratch).
    for (const entry of [...this.#inFlightCommits.values()]) {
      this.#rejectInFlightCommitLocally(
        entry,
        this.#makeLocalRejection(entry.commit, "memory replica reset"),
      );
    }
    for (const dependent of this.#readDependents) dependent.rejected = true;
    this.#readDependents.clear();
    this.#docs.clear();
    this.#watchedIds.clear();
    this.#rootWatches.clear();
    this.#delivered.clear();
    this.#completeThroughSeq = 0;
    this.#completeThroughLost = false;
    this.#quarantined.clear();
    this.#resetConflictAdmissionState();
    this.#rejectCaughtUpLocalSeqWaiters(new Error("memory replica reset"));
    this.#cancelQueuedWatchRefresh();
    this.#watchSelectorTracker = new SelectorTracker<Result<Unit, PullError>>(
      () => this.#scopeKeyIdentity(),
    );
    this.#subscription.next({
      type: "reset",
      space: this.#space,
    });
  }

  /**
   * Adds the watches `entries` describe to the session and applies the
   * frames that come back, resolving to the pull's verdict; a refresh that
   * fails resolves to its error rather than rejecting.
   */
  async #refreshWatchSet(
    entries: Iterable<[WatchAddress, SchemaPathSelector]>,
    type: "pull" | "integrate" = "pull",
  ): Promise<Result<Unit, PullError>> {
    const refreshStart = performance.now();
    try {
      let { session } = await this.#activeSessionHandle();
      // Per-session (no global): mirror the storage setting onto the session so
      // its watch-mutation family (set + add) uses the ordered-issue concurrent
      // path. Idempotent; cheap to re-assert each refresh. Optional-chained so
      // lightweight session doubles in tests (which never opt into concurrency)
      // are unaffected.
      session.setConcurrentWatchRefresh?.(
        this.#settings.experimentalConcurrentWatchRefresh === true,
      );
      const rawEntries = [...entries];
      const watchEntries = compactWatchEntries(
        rawEntries,
        this.#scopeKeyIdentity(),
      );
      if (watchEntries.length === 0) {
        return { ok: {} };
      }
      // Phase 5's grant-scoped read gate, producer side (protocol.md §2;
      // see ProviderOptions.gateForeignScopedReads): a serving runtime's
      // UNNAMED scoped read of a FOREIGN space never reaches the wire —
      // the unnamed scoped root would resolve against the delegating
      // service envelope (a silently empty instance). A named one reaches
      // it only once pull() has admitted it on its actor's grant. The
      // memory server's admission resolves the same grant as the
      // co-hosted belt; this is the producer half.
      //
      // BACKSTOP only (the F3 fix): the live decision is ENTRY-scoped at
      // pull() — per caller, before the entry joins the batch — because
      // a throw HERE fails the whole coalesced batch (one shared
      // pending promise), poisoning innocent space-scope reads beside
      // the offender. Every watch entry flows through pull(), so this
      // arm firing means a new path bypassed the entry gate — a bug,
      // kept loud rather than silently filtered (dropping the entry
      // would resolve its caller OK without the data).
      if (this.#gateForeignScopedReads) {
        for (const [address] of watchEntries) {
          const scope = address.scope ?? "space";
          if (scope !== "space" && address.scopeKey === undefined) {
            throw new Error(
              `foreign scoped read refused on the serving path: ` +
                `${address.id} (scope "${scope}") in ${this.#space} — ` +
                "an unnamed scoped read reached the wire past the entry " +
                "gate (protocol.md §2's grant-scoped read)",
            );
          }
        }
      }

      const watches = watchEntries.map(([address, selector]) => ({
        id: watchIdForEntry(address, selector, ""),
        kind: "graph" as const,
        query: {
          roots: [{
            id: address.id,
            scope: normalizeCellScope(address.scope),
            // The runner's explicit-instance read (server-execution v2
            // stage A): an instance-named load names its instance on the
            // wire — lease-holder-only at admission (protocol.md §2's
            // read row), which is exactly who issues one (a serving
            // runtime's per-instance run). Own-identity loads name
            // nothing: byte-identical roots, the no-key admission fast
            // path.
            ...(address.scopeKey !== undefined
              ? { entityScopeKey: address.scopeKey }
              : {}),
            selector,
          }],
        },
      }));

      // The request's span ends where application begins, and both record
      // whatever the outcome, as `total` below does: a refresh that fails
      // inside the request or inside application still paid for it, and a
      // success-only span would leave that share in `total` alone, so the
      // halves would not add up across outcomes.
      const watchAddStart = performance.now();
      let answered = false;
      const integrate = (
        { view, precedingSyncs, sync }: MemoryV2Client.WatchMutationResult,
      ): void => {
        answered = true;
        logger.time(watchAddStart, "watchRefresh", "watchAddSync");
        if (this.#closed) return;
        this.#watchView = view;
        const applyStart = performance.now();
        try {
          for (const precedingSync of precedingSyncs) {
            this.#applySessionSync(precedingSync, "integrate");
          }
          this.#applySessionSync(sync, type);
          // deno-coverage-ignore-start -- the client's own view has applied
          // every frame handed over here, so only an apply bug lands here
        } catch (error) {
          // The frame failed to apply, so this refresh's view never gets a
          // consumer; without a close it leaks when a later refresh
          // overwrites `#watchView`.
          view.close();
          throw error;
        } finally {
          // deno-coverage-ignore-stop
          logger.time(applyStart, "watchRefresh", "applySessionSync");
        }
        this.#consumeWatchView(view);
      };
      let view: MemoryV2Client.WatchView;
      try {
        ({ view } = await session.watchAddSync(watches, integrate));
      } catch (error) {
        // An ACL verdict can terminate the session while this request is in
        // flight, and the request may be the only load the space sees, so its
        // failure is what consumes the remount. The request is made once more
        // on the remounted session, which admits or refuses it against the
        // ACL as it now stands. A failure to integrate the answer is no such
        // failure.
        if (answered || !this.#remountedSince(session)) throw error;
        ({ session } = await this.#activeSessionHandle());
        session.setConcurrentWatchRefresh?.(
          this.#settings.experimentalConcurrentWatchRefresh === true,
        );
        ({ view } = await session.watchAddSync(watches, integrate));
      } finally {
        if (!answered) {
          logger.time(watchAddStart, "watchRefresh", "watchAddSync");
        }
      }

      if (this.#closed) {
        view.close();
        return { error: toConnectionError(new Error("memory replica closed")) };
      }
      return { ok: {} };
    } catch (error) {
      return { error: toPullError(error) };
    } finally {
      logger.time(refreshStart, "watchRefresh", "total");
    }
  }

  /**
   * Helper for `#refreshWatchSet()`, which consumes any session remount owed
   * and returns whether `session` has been replaced as this replica's session.
   */
  #remountedSince(session: MemoryV2Client.SpaceSession): boolean {
    this.#consumeOwedSessionRemount();
    return this.#sessionSession !== session;
  }

  #consumeWatchView(view: MemoryV2Client.WatchView): void {
    if (this.#subscribedWatchView === view) return;
    const previous = this.#subscribedWatchView;
    this.#subscribedWatchView = view;
    previous?.close();
    const updates = this.#consumeUpdates(view.subscribeSync())
      .finally(() => {
        this.#updatePromises.delete(updates);
        if (this.#subscribedWatchView === view) {
          this.#subscribedWatchView = null;
          this.#applyParkedAcceptsNow();
        }
      });
    this.#updatePromises.add(updates);
  }

  #enqueueWatchRefresh(
    type: "pull" | "integrate",
    entries: [WatchAddress, SchemaPathSelector][],
  ): Promise<Result<Unit, PullError>> {
    if (this.#queuedWatchRefresh !== null) {
      for (const [address, selector] of entries) {
        this.#queuedWatchRefresh.entries.set(
          watchIdForEntry(address, selector, ""),
          [address, selector],
        );
      }
      return this.#queuedWatchRefresh.pending.promise;
    }

    const batch: WatchRefreshBatch = {
      type,
      entries: new Map(entries.map(([address, selector]) => [
        watchIdForEntry(address, selector, ""),
        [address, selector] as [WatchAddress, SchemaPathSelector],
      ])),
      pending: Promise.withResolvers<Result<Unit, PullError>>(),
    };
    this.#queuedWatchRefresh = batch;
    this.#scheduleWatchRefreshFlush();
    return batch.pending.promise;
  }

  /**
   * Max watch-refresh round trips allowed in flight at once. 1 preserves the
   * historical strict single-flight behavior; with
   * `experimentalConcurrentWatchRefresh` on, refreshes overlap up to a bounded
   * window so traversal-discovered waves fan out WITHOUT an unbounded number of
   * outstanding requests (backpressure).
   */
  #maxWatchRefreshInFlight(): number {
    return this.#settings.experimentalConcurrentWatchRefresh === true
      ? CONCURRENT_WATCH_REFRESH_WINDOW
      : 1;
  }

  #scheduleWatchRefreshFlush(): void {
    // Flush the queued batch when a slot is free. Same-tick coalescing (via
    // `#queuedWatchRefreshScheduled` + the merge in `#enqueueWatchRefresh`) is
    // unchanged; the window bounds cross-RTT concurrency (1 = single-flight).
    if (
      this.#queuedWatchRefresh === null ||
      this.#queuedWatchRefreshScheduled ||
      this.#watchRefreshInFlight >= this.#maxWatchRefreshInFlight()
    ) {
      return;
    }
    this.#queuedWatchRefreshScheduled = true;
    queueMicrotask(() => {
      this.#queuedWatchRefreshScheduled = false;
      if (
        this.#queuedWatchRefresh === null ||
        this.#watchRefreshInFlight >= this.#maxWatchRefreshInFlight()
      ) {
        return;
      }
      const batch = this.#queuedWatchRefresh;
      this.#queuedWatchRefresh = null;
      this.#watchRefreshInFlight += 1;
      void this.#flushWatchRefreshBatch(batch);
      // If the window admits more and another batch has already coalesced,
      // schedule it now; otherwise the flush's `finally` re-schedules as slots
      // free.
      this.#scheduleWatchRefreshFlush();
    });
  }

  async #flushWatchRefreshBatch(
    batch: WatchRefreshBatch,
  ): Promise<void> {
    try {
      const result = await this.#refreshWatchSet(
        batch.entries.values(),
        batch.type,
      );
      this.#noteAuthorizationStatus(result);
      batch.pending.resolve(result);
    } finally {
      this.#watchRefreshInFlight -= 1;
      this.#scheduleWatchRefreshFlush();
    }
  }

  #cancelQueuedWatchRefresh(): void {
    this.#queuedWatchRefreshScheduled = false;
    if (this.#queuedWatchRefresh !== null) {
      this.#queuedWatchRefresh.pending.resolve({
        error: toConnectionError(new Error("memory replica closed")),
      });
      this.#queuedWatchRefresh = null;
    }
  }

  async #consumeUpdates(
    iterator: AsyncIterator<SessionSync>,
  ): Promise<void> {
    while (true) {
      const next = await iterator.next();
      if (next.done || this.#closed) {
        return;
      }
      const applyStart = performance.now();
      try {
        this.#applyPushedFrame(next.value);
      } catch (error) {
        // The background consumer must never die wholesale on one bad
        // frame (OW61: a validation throw here was an unhandled rejection
        // that killed the consuming worker — nothing upstream awaits this
        // loop per-frame). Delivery-guarantee violations are contained
        // per-doc inside `#applySessionSync()` already; this catch is the net
        // under every OTHER producer or apply bug: log loudly, skip the
        // frame, keep consuming. The replica stays behind for the
        // frame's docs until a later delivery covers them.
        logger.error("consume-updates-frame-failed", () => [
          "dropping a subscription frame that failed to apply; the",
          "consumer continues:",
          error,
        ]);
      } finally {
        // The push-side counterpart of `watchRefresh/applySessionSync`:
        // this key times application from the subscription iterator;
        // the refresh key times application during graph-watch refreshes.
        // Direct operation-watch and watch-removal application have no
        // span under either key.
        logger.time(applyStart, "watchPush", "applySessionSync");
      }
    }
  }

  /**
   * Helper for `#consumeUpdates()` and `#redeliverQuarantined()`, which applies
   * a frame whose removals the server decided. A retraction stands: the
   * document leaves the watch list. One the replica holds keeps its value for
   * its holder until the pass after the holder lets go; the rest are emptied
   * and dropped, so a later read loads them again.
   */
  #applyPushedFrame(frame: SessionSync): void {
    const { sync, held } = this.#keepHeld(
      this.#withoutLocalSessionDocuments(frame),
    );
    // Recorded before the frame applies, so a frame that fails to apply leaves
    // no held document kept without the pass that drops it. The retraction
    // supersedes a re-watch a release still owes the document.
    for (const remove of held) {
      const key = this.#docKeyOf(removedAddress(remove));
      this.#owedWatches.delete(key);
      this.#retractedHeld.set(key, remove);
    }
    this.#applySessionSync(sync, "integrate");
    if (sync.removes.length > 0) this.#forgetRemoved(sync.removes);
  }

  /**
   * `sync` without the entries for documents held only in this replica,
   * which a server frame has nothing to say about: a frame is read through
   * this before anything acts on its entries, the application of it and the
   * drop or keeping of what it removes alike.
   */
  #withoutLocalSessionDocuments(sync: SessionSync): SessionSync {
    if (!this.#localSessionDocuments()) return sync;
    return {
      ...sync,
      upserts: sync.upserts.filter((entry) =>
        !this.#isLocalSessionDocument(entry)
      ),
      removes: sync.removes.filter((entry) =>
        !this.#isLocalSessionDocument(entry)
      ),
      crossings: sync.crossings?.filter((entry) =>
        !this.#isLocalSessionDocument(entry)
      ),
    };
  }

  /** Returns whether an address is held only in this replica. */
  #isLocalSessionDocument(
    address: { scope?: CellScope; scopeKey?: ScopeKey },
    identity?: ScopeKeyIdentity,
  ): boolean {
    return this.#localSessionDocuments() && address.scope === "session" &&
      this.instanceKey("session", identity, address.scopeKey) ===
        this.instanceKey("session");
  }

  async #commitOperations(
    operations: NativeCommitOperation[],
    source?: IStorageTransaction,
    preconditions: readonly CommitPrecondition[] = [],
    sqliteOps: readonly SqliteOperation[] = [],
    commitOptions?: NativeCommitOptions,
    applyOps: readonly NativeTextEdit[] = [],
  ): Promise<Result<Unit, StorageTransactionRejected>> {
    const activePreconditions = activeCommitPreconditions(preconditions);
    for (const pin of activePreconditions) {
      if (
        pin.kind === "origin-committed" || !this.#isLocalSessionDocument(pin)
      ) continue;
      const record = this.#docs.get(
        this.#docKeyOf({ id: pin.id as URI, scope: pin.scope }),
      );
      const document = this.#visibleDocument(pin.id as URI, pin.scope);
      const failed = pin.kind === "entity-absent"
        ? (record?.confirmed.seq ?? 0) > 0 || (record?.pending.length ?? 0) > 0
        : (document && Object.hasOwn(document, "value")
          ? commitPreconditionValueHash(document.value!)
          : null) !== pin.valueHash;
      if (failed) {
        const rejection: StorageTransactionRejected =
          pin.kind === "entity-absent"
            ? {
              name: "PreconditionFailedError",
              message: "Local session document already exists",
              precondition: "receipt-exists",
            }
            : this.#makeLocalRejection({
              localSeq: this.#nextLocalSeq,
              reads: { confirmed: [], pending: [] },
              operations: [],
            }, "Local session value changed");
        if (source !== undefined) notifyCommitRejected(source, rejection);
        return { error: rejection };
      }
    }
    if (
      operations.length === 0 && sqliteOps.length === 0 &&
      applyOps.length === 0 && activePreconditions.length === 0
    ) {
      return { ok: {} };
    }

    const localSeq = this.#nextLocalSeq++;
    if (source !== undefined) {
      recordCommitLocalSeq(source, this.#space, localSeq);
    }
    const commit = withCommitTiming(
      ["commitOperations", "buildCommit"],
      (): ClientCommit => ({
        localSeq,
        reads: this.#readsOverLocalFolds(
          operations,
          this.#buildReads(source, localSeq, undefined, activePreconditions),
        ),
        // Cell ops first, then folded SQLite ops, which are not entity
        // revisions and carry no id/scope, then the collaborative-field edits,
        // which the engine applies after the writes to their documents.
        operations: storeOperationsOf(operations, sqliteOps, applyOps),
        ...(activePreconditions.length > 0
          ? { preconditions: [...activePreconditions] }
          : {}),
      }),
    );
    // The export refusal (server-execution v2 Phase 2, speculation.md
    // §6; RULED 2026-08-13): a commit basis naming a SPECULATIVE
    // overlay layer must not reach the wire — the layer exists only in
    // this process, so the server would reject the dependency as
    // unresolved on every attempt (pre-fix: the observed
    // `pending dependency not resolved` convergence-retry loop, ~43
    // attempts across the 30s window per event). Refused HERE, before
    // the optimistic apply, with a terminal-classified error: nothing
    // renders, nothing reverts, nothing retries.
    const speculativeLayers = this.#speculativeLayersOf(commit);
    if (speculativeLayers.length > 0) {
      const rejection = this.#makeSpeculativeBasisRefusal(
        commit,
        speculativeLayers,
      );
      logger.error("speculative-basis-refused", () => [
        "commit refused before export: read basis names speculative " +
        "overlay layer(s) (speculation.md §6)",
        {
          localSeq,
          speculativeLayers: [...speculativeLayers],
          reads: commit.reads.pending
            .filter((read) => {
              const layers = Array.isArray(read.localSeq)
                ? read.localSeq
                : [read.localSeq];
              return layers.some((layer) => speculativeLayers.includes(layer));
            })
            .map((read) => read.id),
        },
      ]);
      if (source !== undefined) {
        notifyCommitRejected(source, rejection);
      }
      return { error: rejection };
    }
    // A pushed commit is the replica's own identity's (every client, the
    // OFF arm): touched entries carry no explicit instance.
    const touched: LocalDocAddress[] = operations.map((operation) => ({
      id: operation.id,
      scope: operation.scope,
    }));
    const hasSemanticOperations = operations.length > 0;
    const shouldNotifySubscribers = hasSemanticOperations &&
      this.#hasNotificationSubscribers();
    const shouldNotifySinks = hasSemanticOperations &&
      this.#hasSinkSubscribers(touched);
    const before = withCommitTiming(
      ["commitOperations", "snapshotBefore"],
      () =>
        shouldNotifySubscribers
          ? Differential.checkout(
            this,
            touched.map(({ id, scope, scopeKey }) =>
              snapshotState(this, id, scope, scopeKey)
            ),
            this.#scopeKeyIdentity(),
          )
          : undefined,
    );

    withCommitTiming(["commitOperations", "applyPending"], () => {
      const reads = readsByDocument(commit.reads);
      for (const operation of operations) {
        this.#applyPending(
          withTextEditsShown(operation, applyOps),
          localSeq,
          reads,
        );
      }
    });

    withCommitTiming(["commitOperations", "notifyOptimistic"], () => {
      if (before !== undefined) {
        const optimistic = before.compare(this);
        this.#subscription.next({
          type: "commit",
          space: this.#space,
          changes: optimistic,
          source,
        });
        if (shouldNotifySinks) {
          this.#notifySinks(optimistic);
        }
      } else if (shouldNotifySinks) {
        this.#notifySinksForIds(touched);
      }
    });

    const promise = withCommitTiming(
      ["commitOperations", "pushCommitStart"],
      () =>
        this.#pushCommit(
          localSeq,
          operations,
          commit,
          source,
          { commitOptions },
        ),
    );
    this.#commitPromises.add(promise);
    // Keyed registration for the old-server scalarization hold: a later
    // stacked commit awaits its omitted lower dependencies' outcomes here.
    // Removed on settlement (absent key = settled); the .catch keeps the
    // tracking copy from surfacing as an unhandled rejection.
    this.#commitOutcomeBySeq.set(
      localSeq,
      promise.catch(() => {}).finally(() => {
        this.#commitOutcomeBySeq.delete(localSeq);
      }),
    );
    const result = await promise;
    this.#commitPromises.delete(promise);
    return result;
  }

  /**
   * Register a commit in `#inFlightCommits` so a dropped dependency can
   * reject it locally. Returns undefined — no registration — when the commit
   * has no pending reads: with nothing read from another commit's optimistic
   * state there is no dependency to cascade on, and this is the natural
   * exemption for zero-read/mergeable/blind commits and the
   * scheduler-observation batch wrapper (all DESIGNED to survive a parent
   * drop; see the InFlightCommit doc).
   */
  #registerInFlightCommit(
    localSeq: number,
    operations: NativeCommitOperation[],
    commit: ClientCommit,
    source?: IStorageTransaction,
    options: { alwaysRegister?: boolean; identity?: ScopeKeyIdentity } = {},
  ): InFlightCommit | undefined {
    if (
      commit.reads.pending.length === 0 && options.alwaysRegister !== true
    ) {
      return undefined;
    }
    const dependencies = new Set<number>();
    for (const read of commit.reads.pending) {
      if (Array.isArray(read.localSeq)) {
        for (const layer of read.localSeq) {
          dependencies.add(layer);
        }
      } else {
        dependencies.add(read.localSeq);
      }
    }
    const entry: InFlightCommit = {
      localSeq,
      dependencies,
      operations,
      source,
      commit,
      ...(options.identity !== undefined ? { identity: options.identity } : {}),
      localRejection: Promise.withResolvers<StorageTransactionRejected>(),
      settled: false,
    };
    this.#inFlightCommits.set(localSeq, entry);
    return entry;
  }

  /**
   * Mark a commit's outcome as finalized and remove it from the cascade scan
   * set. Idempotent — pushCommit's finally may run after reset() already
   * signaled a local rejection for the same entry.
   */
  #settleInFlightCommit(localSeq: number): void {
    const entry = this.#inFlightCommits.get(localSeq);
    if (entry === undefined) {
      return;
    }
    entry.settled = true;
    this.#inFlightCommits.delete(localSeq);
  }

  /**
   * Signal a locally-fabricated rejection for an in-flight commit. Invariant
   * holder: `localRejectionValue` must be observable synchronously BEFORE
   * `localRejection` resolves — pushCommit's pre-send checkpoints read the
   * field directly; the promise only feeds the transact race.
   */
  #rejectInFlightCommitLocally(
    entry: InFlightCommit,
    rejection: StorageTransactionRejected,
  ): void {
    if (entry.settled || entry.localRejectionValue !== undefined) {
      return;
    }
    entry.localRejectionValue = rejection;
    entry.localRejection.resolve(rejection);
  }

  /**
   * A server verdict superseded by a local rejection: consume it off the
   * books. Late reject is the expected outcome (the server eventually agrees
   * the dependency never resolved) and is swallowed. Late ACCEPT is
   * deterministically impossible once resolution-only pending reads are
   * emitted — the server cannot accept a commit whose pending dependency has
   * no commit row — so it warns to flag a bug; the write is NOT promoted
   * (its pending entries were already dropped by finalizeRejection).
   */
  #suppressLateVerdict(
    verdict: Promise<AppliedCommit>,
    localSeq: number,
  ): void {
    const settled = verdict.then(() => {
      logger.warn("cascade-late-accept", () => [
        "server accepted a commit after its local rejection; write not promoted",
        { localSeq },
      ]);
    }, (error) => {
      logger.debug("cascade-late-reject", () => [
        `late server verdict after local rejection: ${describeFailure(error)}`,
        { localSeq },
      ]);
    }).finally(() => {
      this.#suppressedVerdicts.delete(settled);
    });
    this.#suppressedVerdicts.add(settled);
  }

  async #pushCommit(
    localSeq: number,
    operations: NativeCommitOperation[],
    commit: ClientCommit,
    source?: IStorageTransaction,
    options: { commitOptions?: NativeCommitOptions } = {},
  ): Promise<Result<Unit, StorageTransactionRejected>> {
    const routeSources = source === undefined ? [] : [source];
    const resolveAtVerdict = options.commitOptions?.resolveAt === "verdict";
    // Rejection receipt seals the fate for EVERY contributing transaction.
    // finalizeRejection's own notify covers the cascade paths that do not
    // come through here; the once-guard makes the overlap free.
    const notifyRejectionSources = (
      rejection: StorageTransactionRejected,
    ): void => {
      for (const routeSource of routeSources) {
        notifyCommitRejected(routeSource, rejection);
      }
    };
    // Register BEFORE any await: commitOperations calls pushCommit
    // synchronously after applyPending, so registration is atomic with the
    // optimistic write — a dependency drop can never slip between the two.
    const inFlight = this.#registerInFlightCommit(
      localSeq,
      operations,
      commit,
      source,
    );
    const remoteOperations = commit.operations.filter((operation) =>
      !("id" in operation && this.#isLocalSessionDocument(operation))
    );
    const remotePreconditions = commit.preconditions?.filter((pin) =>
      pin.kind === "origin-committed"
        ? !this.#localSessionCommitAccepted.has(pin.originLocalSeq)
        : !this.#isLocalSessionDocument(pin)
    );
    const remoteReads = {
      confirmed: commit.reads.confirmed.filter((read) =>
        !this.#isLocalSessionDocument(read)
      ),
      pending: commit.reads.pending.filter((read) =>
        !this.#isLocalSessionDocument(read)
      ),
    };
    // A commit settles here only when nothing it touched is shared. One that
    // read a shared document travels, with no operations when every write
    // is local, because its session writes are only as good as those reads:
    // a verdict refusing a read rolls the writes back, and it is what runs a
    // handler, which no later frame runs again, against fresh state.
    const localOnly = this.#localSessionDocuments() &&
      remoteOperations.length === 0 && !remotePreconditions?.length &&
      remoteReads.confirmed.length === 0 && remoteReads.pending.length === 0;
    // Record local origins before the first rejection checkpoint: a later
    // guard must validate their failed verdict without contacting the server.
    if (localOnly) this.#localSessionCommitAccepted.set(localSeq, false);
    const telemetry = this.#getTelemetry();
    const pushOpId = `push:${this.#space}:${localSeq}`;
    try {
      if (inFlight !== undefined) {
        // A dependency rejected before this commit was even minted: its
        // optimistic layer outlives the verdict by the length of the read
        // repair, and buildReads names every layer still standing. Settle
        // here so the doomed commit never reaches the wire — this is the
        // window a single conflict otherwise turns into a run of commits the
        // server can only reject.
        const sealed = this.#preSendRejection(inFlight);
        if (sealed !== undefined) {
          logger.debug("commit-dead-dependency", () => [
            `commit rejected before send: ${sealed.message}`,
            { localSeq, operations: operations.length },
          ]);
          // Traced like any other failed push, with no session id because no
          // session was dialed. The storm this checkpoint suppresses was
          // found by counting errored push spans, so the suppression has to
          // be countable on the same surface.
          telemetry?.submit({
            type: "storage.push.start",
            id: pushOpId,
            operation: "transact",
            localSeq,
            spaceDid: this.#space,
          });
          telemetry?.submit({
            type: "storage.push.error",
            id: pushOpId,
            error: sealed.name,
            ...rejectionAttribution(sealed, commit),
          });
          notifyRejectionSources(sealed);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            sealed,
            { pushed: true },
          );
        }
      }
      // A local session read can depend on a mixed commit awaiting its
      // verdict or local application. Promote that dependency before its
      // consumer can replace the confirmed base.
      if (this.#localSessionDocuments()) {
        const origins = (commit.preconditions ?? []).flatMap((pin) =>
          pin.kind === "origin-committed" ? [pin.originLocalSeq] : []
        );
        const localOrigins = origins.filter((seq) =>
          this.#localSessionCommitAccepted.has(seq)
        );
        // An origin can itself be waiting for local session dependencies
        // before it reaches the server. Its guarded write must follow it.
        const dependencies = new Set<number>(origins);
        for (const read of commit.reads.pending) {
          if (!localOnly && !this.#isLocalSessionDocument(read)) continue;
          for (
            const seq of Array.isArray(read.localSeq)
              ? read.localSeq
              : [read.localSeq]
          ) dependencies.add(seq);
        }
        // A blind write still follows earlier writes to the same local
        // document. Waiting preserves promotion order without making the
        // blind write depend on those writes being accepted.
        for (const operation of operations) {
          if (!this.#isLocalSessionDocument(operation)) continue;
          const record = this.#docs.get(this.#docKeyOf(operation));
          for (const pending of record?.pending ?? []) {
            if (pending.localSeq < localSeq) dependencies.add(pending.localSeq);
          }
        }
        if (dependencies.size > 0) {
          await Promise.all(
            [...dependencies].map(async (seq) => {
              await this.#commitOutcomeBySeq.get(seq);
              await this.whenApplied(seq);
            }),
          );
        }
        if (this.#closed) {
          const rejection = this.#makeLocalRejection(
            commit,
            "memory replica closed before local session commit settled",
          );
          notifyRejectionSources(rejection);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            rejection,
            { pushed: false },
          );
        }
        const failedOrigin = localOrigins.find((seq) =>
          !this.#localSessionCommitAccepted.get(seq)
        );
        if (failedOrigin !== undefined) {
          const rejection: StorageTransactionRejected = {
            name: "PreconditionFailedError",
            message:
              `Local origin commit not committed: localSeq ${failedOrigin}`,
            precondition: "origin-committed",
          };
          notifyRejectionSources(rejection);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            rejection,
            { pushed: false },
          );
        }
        const rejection = inFlight && this.#preSendRejection(inFlight);
        if (rejection) {
          notifyRejectionSources(rejection);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            rejection,
            { pushed: false },
          );
        }
        commit = {
          ...commit,
          reads: remoteReads,
          operations: remoteOperations,
          preconditions: remotePreconditions,
        };
        if (localOnly) {
          this.#confirmPending(localSeq, operations, {
            seq: localSeq,
            branch: DEFAULT_BRANCH,
            revisions: [],
          }, "authored");
          this.#localSessionCommitAccepted.set(localSeq, true);
          return { ok: {} };
        }
      }
      // Strategy 1: a commit whose read set lands on a still-catching-up id.
      const admissionMode = conflictAdmissionMode();
      if (admissionMode !== "off") {
        const threshold = this.#preemptThreshold(commit);
        if (threshold !== undefined) {
          // Coarse mode: assume conflict and pre-empt without sending.
          const rejection = this.#makePreemptRejection(commit, threshold);
          logger.debug("commit-preempted", () => [
            `commit preempted: stale until caughtUpLocalSeq>=${threshold}`,
            { localSeq, operations: operations.length },
          ]);
          notifyRejectionSources(rejection);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            rejection,
            { pushed: true },
          );
        }
      }
      // The push marker window covers (re)dial + send + confirm: the full
      // client-side cost of durably landing this commit.
      // (space.did, commit.local_seq) joins to the server's memory.transact span.
      telemetry?.submit({
        type: "storage.push.start",
        id: pushOpId,
        operation: "transact",
        localSeq,
        spaceDid: this.#space,
      });
      try {
        const { client, session } = await this.#activeSessionHandle();
        // Wire-compat: only a server advertising `pendingReadStacks` can
        // resolve array dependency sets — otherwise collapse each to its
        // top-of-stack element before sending.
        const wireCommit = client.serverFlags?.pendingReadStacks === true
          ? commit
          : scalarizePendingReadStacks(commit);
        if (wireCommit !== commit && inFlight !== undefined) {
          // Old-server hold (split-brain guard): the scalarized wire omits
          // the lower layers, so the server could durably ACCEPT a commit
          // this client is about to cascade-reject — the caller would see a
          // ConflictError for a write that landed. Do not send until every
          // omitted dependency settles: a dropped one trips the doom
          // checkpoint below before anything reaches the wire, and
          // all-accepted makes the scalar shape sound (their resolution is
          // already durable). Verdicts arrive in submission order, so this
          // adds at most roughly one verdict round-trip, only against
          // pre-`pendingReadStacks` servers, only for stacked commits.
          const waits: Promise<unknown>[] = [];
          for (const read of commit.reads.pending) {
            if (!Array.isArray(read.localSeq)) continue;
            const top = scalarizeLocalSeq(read.localSeq);
            for (const layer of read.localSeq) {
              if (layer === top) continue;
              const outcome = this.#commitOutcomeBySeq.get(layer);
              if (outcome !== undefined) {
                waits.push(outcome);
              }
            }
          }
          if (waits.length > 0) {
            await Promise.all(waits);
          }
        }
        const sealed = inFlight === undefined
          ? undefined
          : this.#preSendRejection(inFlight);
        if (sealed !== undefined) {
          // A pending dependency was rejected or dropped while we awaited the
          // scheduler batch flush, the session handshake, or the old-server
          // hold — do not send a commit whose doom is already provable.
          telemetry?.submit({
            type: "storage.push.error",
            id: pushOpId,
            sessionId: session.sessionId,
            error: sealed.name,
            ...rejectionAttribution(sealed, commit),
          });
          notifyRejectionSources(sealed);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            sealed,
            { pushed: true },
          );
        }
        if (inFlight === undefined) {
          // No pending reads → no dependency that can be dropped from under
          // this commit; keep the direct await.
          const applied = await session.transact(
            coarsenCommitForWire(wireCommit),
            () => this.#markRouteWriteIssued(routeSources),
          );
          const settled = this.#settleAccept(
            localSeq,
            operations,
            applied,
            wireCommit.operations,
            resolveAtVerdict,
            source,
          );
          // Tx-sourced commits ALWAYS record the coverage wait: the inner
          // settlement promise carries commit callbacks and the
          // pending-commit barrier, which stay on the full timeline even
          // when the caller opted its returned promise into verdict timing.
          // Only the direct path — where the promise returned here IS the
          // caller's promise — honors the verdict opt-out inline.
          if (source !== undefined) {
            recordCoverageWait(source, settled);
          } else if (!resolveAtVerdict) {
            await settled;
          }
          telemetry?.submit({
            type: "storage.push.complete",
            id: pushOpId,
            sessionId: session.sessionId,
          });
          return { ok: {} };
        }
        // Race the server verdict against a locally-fabricated rejection (a
        // dependency dropped mid-flight, or a replica reset). A server
        // rejection wins the race by REJECTING it, landing in the catch below.
        const verdict = session.transact(
          coarsenCommitForWire(wireCommit),
          () => this.#markRouteWriteIssued(routeSources),
        );
        const outcome = await Promise.race([
          verdict.then((applied) => ({ applied })),
          inFlight.localRejection.promise.then((rejection) => ({ rejection })),
        ]);
        if ("rejection" in outcome) {
          // Local rejection won: the eventual server verdict is moot. Do NOT
          // recordStaleFloor — a locally fabricated rejection carries no server
          // catch-up point (parity with the preempt path above).
          this.#suppressLateVerdict(verdict, localSeq);
          telemetry?.submit({
            type: "storage.push.error",
            id: pushOpId,
            sessionId: session.sessionId,
            error: outcome.rejection.name ?? "TransactionError",
            ...rejectionAttribution(outcome.rejection, commit),
          });
          notifyRejectionSources(outcome.rejection);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            outcome.rejection,
            { pushed: true },
          );
        }
        const settledRace = this.#settleAccept(
          localSeq,
          operations,
          outcome.applied,
          wireCommit.operations,
          resolveAtVerdict,
          source,
        );
        // Same rule as the direct-await branch above: tx-sourced commits
        // always record; only the direct path honors the verdict opt-out.
        if (source !== undefined) {
          recordCoverageWait(source, settledRace);
        } else if (!resolveAtVerdict) {
          await settledRace;
        }
        telemetry?.submit({
          type: "storage.push.complete",
          id: pushOpId,
          sessionId: session.sessionId,
        });
        return { ok: {} };
      } catch (error) {
        if (MemoryV2Client.isMarkedSpliceRefusal(error)) {
          // The session refused the commit before its first send, as the
          // connection it would have gone out on does not advertise
          // `markedSplicesV1`. Nothing reached the store, so it is a local
          // conflict, with no stale floor: the store never saw this localSeq
          // and will never report it caught up. The action runs again and
          // diffs the change for the connection as it is then.
          const refused = this.#makeLocalRejection(
            commit,
            describeFailure(error),
          );
          telemetry?.submit({
            type: "storage.push.error",
            id: pushOpId,
            error: refused.name,
            ...rejectionAttribution(refused, commit),
          });
          notifyRejectionSources(refused);
          return await this.#finalizeRejection(
            localSeq,
            operations,
            source,
            refused,
            { pushed: true },
          );
        }
        let cause = error;
        if (this.#replacementRead !== undefined) {
          const routeConflict = new Error("memory replica route replaced");
          routeConflict.name = "ConflictError";
          cause = routeConflict;
        }
        // A commit naming a speculative layer never gets this far: the
        // layer is speculative from its seal on, and `#commitOperations()`
        // refuses such a commit before it is pushed.
        const rejection = toRejectedError(cause, commit, this.#space);
        telemetry?.submit({
          type: "storage.push.error",
          id: pushOpId,
          error: rejection.name ?? "TransactionError",
          ...rejectionAttribution(rejection, commit),
        });
        this.#attachProviderReadyToRetry(rejection, localSeq);
        if (admissionMode !== "off" && rejection.name === "ConflictError") {
          this.#recordStaleFloor(commit, localSeq);
        }
        // Counted (even while silent) so multi-writer churn can be read back via
        // getLoggerCounts(): "commit-conflict" is a stale-seq-basis rejection that
        // drops only the optimistic pending write and re-derives from confirmed
        // state; a non-falling count under load means conflicts ratchet rather
        // than storm.
        logger.debug(
          rejection.name === "ConflictError"
            ? "commit-conflict"
            : "commit-rejected",
          () => [
            `commit ${rejection.name ?? "rejected"}: ${rejection.message}`,
            { localSeq, operations: operations.length },
          ],
        );
        notifyRejectionSources(rejection);
        return await this.#finalizeRejection(
          localSeq,
          operations,
          source,
          rejection,
          { pushed: true },
        );
      }
    } finally {
      this.#settleInFlightCommit(localSeq);
    }
  }

  #markRouteWriteIssued(
    sources: readonly IStorageTransaction[] = [],
  ): void {
    for (const source of sources) {
      const validation = source.validateReplicaRoutes?.();
      if (validation?.error !== undefined) {
        throw Object.assign(
          new Error(validation.error.message),
          validation.error,
        );
      }
    }
    if (
      this.#closed ||
      this.#routeState.generation !== this.#routeGeneration
    ) {
      throw new Error("memory replica route replaced");
    }
    this.#routeState.writeIssuedGeneration = this.#routeGeneration;
  }

  #assertActiveRoute(): void {
    if (
      this.#closed ||
      this.#routeState.generation !== this.#routeGeneration
    ) {
      throw new Error("memory replica closed");
    }
  }

  #activeSessionHandle(): Promise<OpenedSpaceSession> {
    try {
      this.#assertActiveRoute();
    } catch (error) {
      return Promise.reject(error);
    }
    const handle = this.#memoizedSessionHandle();
    if (this.#sessionClient !== undefined) {
      return handle;
    }
    return Promise.race([
      handle.then((value) => ({ value })),
      this.#closeSignal.promise.then(() => ({ value: undefined })),
    ]).then((opened) => {
      if (opened.value === undefined) {
        throw new Error("memory replica closed");
      }
      this.#assertActiveRoute();
      return opened.value;
    });
  }

  /**
   * Speculation retirement (server-execution v2 Phase 2, speculation.md
   * §4): drop a speculative sealed commit's pending writes and notify
   * the visible flip to the authoritative value. finalizeRejection minus
   * two deliberate absences — no conflict-read-repair wait (nothing
   * conflicted) and NO dependency cascade (retirement is success-shaped:
   * an authored commit that read the echo is decided by the store's CAS,
   * and a downstream speculation retires on its own floor). The
   * notification is an ordinary `integrate` (authoritative state became
   * visible), not a `revert` (nothing failed).
   */
  #finalizeSupersededSpeculation(
    localSeq: number,
    operations: NativeCommitOperation[],
    source: IStorageTransaction | undefined,
    identity?: ScopeKeyIdentity,
  ): Result<Unit, StorageTransactionRejected> {
    // The flip carries the retiring echo's own transaction as its source
    // (speculation.md §4's "own retirement is not a trigger" rider): the
    // writer's scheduler node skips its own flip.
    this.#integrateAround(
      this.#touchedOf(operations, identity),
      () => this.#dropPending(localSeq),
      source,
    );
    return { ok: {} };
  }

  /**
   * Finalizes a rejection, the shared tail for both real conflicts and
   * pre-empted commits: waits for the caught-up read-repair, drops the
   * optimistic pending write, and emits the revert notification reflecting
   * repaired confirmed state. For a commit that was pushed to the store, the
   * store's copies of the documents it created are loaded beside that wait,
   * so the revert reveals them; a sealed commit's withdrawal re-derives its
   * documents instead, and loads nothing.
   */
  async #finalizeRejection(
    localSeq: number,
    operations: NativeCommitOperation[],
    source: IStorageTransaction | undefined,
    rejection: StorageTransactionRejected,
    options: {
      /** The identity the commit's operations were applied under. */
      identity?: ScopeKeyIdentity;

      /** Whether the commit was pushed to the store rather than sealed. */
      pushed?: boolean;
    } = {},
  ): Promise<Result<Unit, StorageTransactionRejected>> {
    const { identity, pushed = false } = options;
    // The verdict is known from here on, but this commit's optimistic layer
    // stands in `record.pending` for as long as the read repair below runs.
    // Mark the layer dead for that window so no new commit is minted and sent
    // against it; the promise settles once the drop and its revert are done.
    const dropped = Promise.withResolvers<void>();
    this.#rejectedPendingLayers.set(localSeq, dropped.promise);
    try {
      // The fate is sealed here. The verdict-gated effect layer (verdict
      // callbacks, outbox clearing) fires on this notification; the
      // settlement promise and commit callbacks wait out the read-repair
      // gate below, because a retry needs the repaired base.
      if (source !== undefined) {
        notifyCommitRejected(source, rejection);
      }
      const touched = this.#touchedOf(operations, identity);
      const hasSemanticOperations = operations.length > 0;
      const shouldNotifySubscribers = hasSemanticOperations &&
        this.#hasNotificationSubscribers();
      const shouldNotifySinks = hasSemanticOperations &&
        this.#hasSinkSubscribers(touched);
      const before = shouldNotifySubscribers
        ? Differential.checkout(
          this,
          touched.map(({ id, scope, scopeKey }) =>
            snapshotState(this, id, scope, scopeKey)
          ),
          this.#scopeKeyIdentity(),
        )
        : undefined;
      await Promise.all([
        this.#waitForConflictReadRepair(rejection),
        pushed ? this.#loadAbsentTouched(rejection, touched) : undefined,
      ]);
      if (isRefusedDerivedWrite(rejection, source)) {
        this.#foldRefusedWrite(localSeq, touched, identity);
      }
      this.#dropPending(localSeq);
      // Every rejection funnels through here (server conflict, preempt,
      // cascade, reset), so scanning right
      // after the drop catches every dependant; transitivity emerges from
      // recursion (a victim's own finalizeRejection lands back here with its
      // localSeq).
      this.#cascadeDroppedDependency(localSeq);
      if (before !== undefined) {
        const changes = before.compare(this);
        // The revert snapshots CURRENT confirmed state (which already
        // includes any newer seq received by subscription since this commit
        // started) and drops only this commit's pending write — so it should
        // not stomp newer data. Counted to verify reverts stay bounded.
        logger.debug("commit-revert", () => [
          `revert after ${rejection.name ?? "rejection"}`,
        ]);
        this.#subscription.next({
          type: "revert",
          space: this.#space,
          changes,
          reason: rejection,
          source,
        });
        if (shouldNotifySinks) {
          this.#notifySinks(changes);
        }
      } else if (shouldNotifySinks) {
        this.#notifySinksForIds(touched);
      }
      return { error: rejection };
    } finally {
      this.#rejectedPendingLayers.delete(localSeq);
      dropped.resolve();
    }
  }

  /**
   * Returns `operations` with each patch of a document whose confirmed value
   * is a local fold turned into a whole-document set. The store's value
   * differs from the one the patch was computed against, so only the whole
   * document says what the write means.
   */
  #wholeOverLocalFolds(
    operations: NativeCommitOperation[],
    identity?: ScopeKeyIdentity,
  ): NativeCommitOperation[] {
    return operations.map((operation) => {
      if (operation.op !== "patch") return operation;
      const record = this.#docs.get(
        docKey(operation.id, this.instanceKey(operation.scope, identity)),
      );
      if (record?.confirmed.localFold !== true) return operation;
      const { patches: _patches, ...whole } = operation;
      return { ...whole, op: "set" };
    });
  }

  /**
   * Returns `reads` with a read of the whole document added, at its confirmed
   * seq, for each document `operations` writes whose confirmed value is a
   * local fold. Such a write goes to the store whole, so it has to conflict
   * with any change the store took to the document since, not only with
   * changes to the paths its writer read; a read the commit already makes of
   * the whole document at that seq is not repeated.
   */
  #readsOverLocalFolds(
    operations: readonly NativeCommitOperation[],
    reads: ClientCommit["reads"],
    identity?: ScopeKeyIdentity,
  ): ClientCommit["reads"] {
    const added: ConfirmedCommitRead[] = [];
    for (const operation of operations) {
      const scope = normalizeCellScope(operation.scope);
      const record = this.#docs.get(
        docKey(operation.id, this.instanceKey(operation.scope, identity)),
      );
      if (record?.confirmed.localFold !== true) continue;
      const seq = record.confirmed.seq;
      const covered = [...reads.confirmed, ...added].some((read) =>
        read.id === operation.id &&
        normalizeCellScope(read.scope) === scope &&
        read.path.length === 0 && read.nonRecursive !== true &&
        read.seq === seq
      );
      if (!covered) {
        added.push({
          id: operation.id,
          scope,
          path: toCommitReadPath([]),
          seq,
        });
      }
    }
    return added.length === 0
      ? reads
      : { ...reads, confirmed: [...reads.confirmed, ...added] };
  }

  /**
   * Helper for `#finalizeRejection()`, which keeps the write of the refused
   * commit `localSeq` as each touched document's confirmed value, marked as a
   * local fold, instead of letting the drop revert it. A document is folded
   * only where that write sits directly on the confirmed version it was made
   * over, with no other pending write beneath it; the drop reverts the rest.
   */
  #foldRefusedWrite(
    localSeq: number,
    touched: readonly LocalDocAddress[],
    identity?: ScopeKeyIdentity,
  ): void {
    for (const { id, scope, scopeKey } of touched) {
      const record = this.#docs.get(
        docKey(id, this.instanceKey(scope, identity, scopeKey)),
      );
      const entry = record?.pending[0];
      if (
        record === undefined || entry === undefined ||
        entry.localSeq !== localSeq ||
        entry.baseSeq !== record.confirmed.seq ||
        record.confirmed.localWavePromotion !== undefined
      ) {
        continue;
      }
      record.confirmed = {
        ...confirmedVersion(
          record.confirmed.seq,
          applyPendingVersion(record.confirmed.value, entry, {
            space: this.#space,
            id,
            scope,
          }),
          record.confirmed.coverClass,
        ),
        localFold: true,
      };
      record.pending = record.pending.slice(1);
      record.materialized = undefined;
    }
  }
  /**
   * The documents `source` read as absent that this replica has never
   * examined, each keyed the way a pending load for it is keyed: an address
   * naming a foreign instance carries that instance's key, and one naming
   * the replica's own carries none.
   *
   * A read of a document the replica never synced resolves as absent, and
   * {@link buildReads} exports that as `seq: 0` — the claim that no such
   * document exists. The engine rejects the commit as `stale confirmed read`
   * whenever one does, and the rejection is right: the reading run followed
   * a link into a document it did not hold, so its traversal is sound only
   * if that document really is absent. `Runtime.editWithRetry` takes this
   * list between running its action and committing, waits for the loads
   * already in flight for these documents, and re-runs the action when
   * {@link presentCount} then finds any of them present — the same
   * convergence the engine's rejection would force, without the round trip,
   * the catch-up gate, or the wasted upload.
   *
   * Session-scoped reads of this replica's own fresh session are excluded,
   * because no unseen server-side revision can exist under that instance.
   * A served run can carry another session's identity, though, and that
   * explicit instance is reconciled like a user-scoped one.
   *
   * The instance key matches {@link buildReads}: a served run uses the
   * transaction's scope identity, while ordinary client transactions use the
   * replica's own identity.
   */
  unexaminedAbsences(
    source: IStorageTransaction | undefined,
  ): UnexaminedAbsence[] {
    if (source === undefined) return [];
    const reads = getDirectTransactionReadActivities(source);
    if (!reads) return [];
    const identity = source.scopeKeyIdentity;
    // Documents this transaction writes are its own creations in flight:
    // reading one as absent and then writing it is what creating a document
    // IS, and the paired absence claim is what the engine validates the
    // create against. Only reads with no such write are absences the
    // transaction merely relied on.
    const ownWrites = new Set<string>();
    for (const write of getTransactionWriteAttempts(source) ?? []) {
      if (write.space !== this.#space) continue;
      ownWrites.add(docKey(write.id, this.instanceKey(write.scope, identity)));
    }
    const unexamined = new Map<string, UnexaminedAbsence>();
    for (const read of commitReadActivities(this.#space, source, reads)) {
      const scope = normalizeCellScope(read.scope);
      // A malformed/incomplete served identity cannot name the instance on
      // the wire. Leave its claim for commit admission rather than waiting
      // on a different instance under the replica identity.
      if (identity !== undefined && !canResolveScopeKey(scope, identity)) {
        continue;
      }
      const instance = this.instanceKey(scope, identity);
      const ownInstance = this.instanceKey(scope);
      if (scope === "session" && instance === ownInstance) continue;
      const key = docKey(read.id, instance);
      if (ownWrites.has(key)) continue;
      if (this.#docs.has(key) || unexamined.has(key)) continue;
      unexamined.set(key, {
        space: this.#space,
        id: read.id,
        scope,
        ...(scope !== "space" && instance !== ownInstance
          ? { scopeKey: instance as ScopeKey }
          : {}),
      });
    }
    return [...unexamined.values()];
  }

  /**
   * How many of `absences` this replica now holds with a confirmed revision.
   * `absences` is a list this replica's own {@link unexaminedAbsences}
   * returned, not any address of that shape: a foreign instance is keyed by
   * the `scopeKey` that call baked in, and an address from elsewhere would
   * be counted against the replica's own instance.
   */
  presentCount(absences: readonly UnexaminedAbsence[]): number {
    let present = 0;
    for (const absence of absences) {
      const key = docKey(
        absence.id,
        this.instanceKey(absence.scope, undefined, absence.scopeKey),
      );
      if ((this.#docs.get(key)?.confirmed.seq ?? 0) > 0) present += 1;
    }
    return present;
  }

  /**
   * Those of `absences` this replica still holds no record of: neither a
   * revision nor an examined absence. `absences` is a list an
   * {@link unexaminedAbsences} call returned, of this replica or of one it
   * replaced, keyed as {@link presentCount} keys it.
   */
  stillUnexamined(
    absences: readonly UnexaminedAbsence[],
  ): UnexaminedAbsence[] {
    return absences.filter((absence) =>
      !this.#docs.has(docKey(
        absence.id,
        this.instanceKey(absence.scope, undefined, absence.scopeKey),
      ))
    );
  }

  /**
   * Whether the store read-through, asked for the instance `address` names
   * under `identity`, reported holding nothing there, with no write to it
   * reported since (see `#storeAbsences`). Without a read-through installed
   * it never has.
   */
  storeReportedAbsent(
    address: { id: URI; scope?: CellScope },
    identity?: ScopeKeyIdentity,
  ): boolean {
    const instance = this.instanceKey(address.scope, identity);
    return isScopeKey(instance) &&
      this.#storeAbsences.has(docKey(address.id, instance));
  }

  /**
   * Asks the store read-through again for an instance it reported holding
   * nothing at, through `integrateStoreWrites()` as the feed's report of a
   * write does, and returns whether the store holds the document now. An
   * instance with no such report is not asked, nor is one while a frame is
   * being applied, as a read-through on a miss is not; either returns
   * `undefined`, as does a read the store gives no answer to, which leaves
   * the report standing. A re-read the store answers is a frame like any
   * other: its storage notification reaches the subscribers before this
   * returns, and the scheduler's subscriber marks the readers of what changed
   * and queues a pass, so none of them runs inside the caller.
   */
  readStoreAbsenceAgain(
    address: { id: URI; scope?: CellScope },
    identity?: ScopeKeyIdentity,
  ): boolean | undefined {
    if (this.#frameApplyDepth > 0) return undefined;
    const instance = this.instanceKey(address.scope, identity);
    if (!isScopeKey(instance)) return undefined;
    const key = docKey(address.id, instance);
    if (!this.#storeAbsences.has(key)) return undefined;
    const answered = this.integrateStoreWrites([
      { id: address.id, scopeKey: instance },
    ]);
    if (answered === 0) return undefined;
    return !this.#storeAbsences.has(key);
  }

  #buildReads(
    source: IStorageTransaction | undefined,
    localSeq: number,
    // The reading run's identity (a served per-instance seal): each read's
    // pending layers and confirmed seq come from THAT instance's record.
    identity?: ScopeKeyIdentity,
    preconditions: readonly CommitPrecondition[] = [],
  ): ClientCommit["reads"] {
    const confirmed: ConfirmedCommitRead[] = [];
    const pending: PendingCommitRead[] = [];
    const localPreconditions = preconditions
      .filter((pin) => pin.kind !== "origin-committed")
      .filter((pin) => this.#isLocalSessionDocument(pin, identity));
    if (!source && localPreconditions.length === 0) {
      return { confirmed, pending };
    }

    const reads = source ? getDirectTransactionReadActivities(source) : [];
    if (!reads) {
      throw new Error(
        "Memory v2 commit tracking requires source.getReadActivities(); " +
          "journal.activity() fallback is unsupported.",
      );
    }

    // For a blind UI-input write, handleCellSet threads the cell's PARENT address
    // here; its `ignoreReadForCommit` reads are dropped below and replaced by one
    // nonRecursive read at this parent (emitted after the loop).
    const structuralTarget = source
      ? getBlindStructuralTarget(source)
      : undefined;

    // Pending bases belong to a document instance and the speculative-layer
    // policy. Every path read in this synchronous build shares that same stack.
    const pendingLayersByDocument = [
      new Map<string, number[]>(),
      new Map<string, number[]>(),
    ];

    // Emit one commit read for `id`, baselined against the most recent in-flight
    // local version of that doc below this commit's localSeq if one exists, else
    // the confirmed seq (or an explicit `confirmedSeq` override, e.g. a read that
    // carries its own `meta.seq`). Shared by the per-read loop below and the blind
    // write's structural precondition so the two emission sites stay in lockstep.
    //
    // Both the layers and the confirmed seq are read from the replica as the
    // commit is built, not from the transaction's own snapshot of the doc,
    // and a frame can land between the two. What the transaction owes this
    // site (03-commit-model.md §3.3.4) is its commit-time claim check,
    // passed before its reads are built: `claim()` in
    // transaction/attestation.ts re-reads every doc the transaction
    // snapshotted from this replica, and a differing value rejects the
    // transaction locally as `StorageTransactionInconsistent`. So the
    // content the transaction read is the content at the basis named here.
    //
    // `excludeSpeculativeLayers` (verification-coverage.md OW47, the client
    // own-write durability seam): the blind write's structural read passes
    // true, and its named layers then skip the client's own SPECULATIVE
    // overlay layers (#speculativeLocalSeqs). A speculative layer is
    // process-local render state that never reaches the wire as a commit,
    // so naming it made the export refusal (speculation.md §6,
    // `speculative-basis-refused`) fire on a read that carries NO value
    // dependency — which terminally dropped a USER's typed input whenever
    // one of their own handler echoes still stood on the target doc. An
    // echo's standing window is at least a full served round trip (the
    // arrival gate holds it until every doc it wrote is confirmed), and
    // unbounded for a never-served instance, so "the user typed while an
    // echo stood" is a routine state, not a race (rootcause §2b; the
    // cellset-lww end-to-end step; the group-chat messageDraft shape).
    // The blind-write tx's SECOND layer-naming producer passes true too
    // (RULED 2026-08-21; the name-draft triage): CFC prepare's
    // internal-verifier read of the write-target doc, whose VALUE the
    // transaction read path serves from the same non-speculative stack
    // (v2-transaction.ts) — the verifier verifies durable policy state
    // and names the durable basis, together. A verifier read AT the CFC
    // metadata path leaves the conflict set in the loop below and never
    // reaches this emission, so the producer here is a verifier read at
    // another path, a document's ["schema"] member among them.
    // Content-addressed (cid:)
    // reads keep their ordinary overlay value there — identical to the
    // durable content by construction — while this exclusion still
    // covers their layers, so an echo-staged schema doc neither aborts
    // the fill nor dooms its export.
    // The structural existence/shape precondition is evaluated against
    // durable state either way (basisSeq stays the true confirmed basis),
    // DURABLE in-flight layers stay named (dependency + CT-1910
    // own-session-exclusion semantics unchanged), and value-consuming
    // reads keep the ruled refusal — speculation-overlay.test.ts pins
    // both directions.
    const pushCommitRead = (
      id: URI,
      scope: CellScope | undefined,
      path: DocumentPath,
      nonRecursive: boolean,
      confirmedSeq?: number,
      excludeSpeculativeLayers = false,
    ) => {
      const recordKey = docKey(id, this.instanceKey(scope, identity));
      const record = this.#docs.get(recordKey);
      // The read's materialized view sat on EVERY lower pending layer, not
      // just the nearest one: name them ALL (ascending; the last element is
      // the doc's top-of-stack below this commit) so a dropped deeper layer
      // still dooms this commit (server: pending-dependency resolution;
      // client: cascade). Servers that honor `basisSeq` scan staleness from
      // it, excluding only the own-session layers the array names
      // (CT-1910) — naming the full stack is thus also what keeps the
      // scan from conflicting with this commit's own view. Legacy
      // servers base staleness at the highest element only — a lower-layer
      // basis WITHOUT that exclusion would false-conflict with the
      // session's own later stacked writes (CT-1872 1c).
      const layersByDocument = pendingLayersByDocument[
        excludeSpeculativeLayers ? 1 : 0
      ];
      let layers = layersByDocument.get(recordKey);
      if (layers === undefined) {
        layers = [
          ...new Set(
            record?.pending
              .filter((version) => version.localSeq < localSeq)
              .filter((version) =>
                !excludeSpeculativeLayers ||
                !this.#speculativeLocalSeqs.has(version.localSeq)
              )
              .map((version) => version.localSeq) ?? [],
          ),
        ].sort((left, right) => left - right);
        layersByDocument.set(recordKey, layers);
      }
      const shape = nonRecursive ? { nonRecursive: true } : {};
      if (layers.length > 0) {
        pending.push({
          id,
          scope,
          path,
          localSeq: layers.length === 1 ? layers[0] : layers,
          // The true confirmed basis this doc's view sat on — the same value
          // the confirmed branch below emits (CT-1910).
          basisSeq: confirmedSeq ?? record?.confirmed.seq ?? 0,
          ...shape,
        });
      } else {
        confirmed.push({
          id,
          scope,
          path,
          seq: confirmedSeq ?? record?.confirmed.seq ?? 0,
          ...shape,
        });
      }
    };

    // A local value pin consumes the same pending state as a document read,
    // so rejection of that state also rejects the guarded write.
    for (const pin of localPreconditions) {
      pushCommitRead(pin.id as URI, pin.scope, toCommitReadPath([]), false);
    }
    for (
      const read of source
        ? commitReadActivities(this.#space, source, reads)
        : []
    ) {
      const scope = normalizeCellScope(read.scope);
      pushCommitRead(
        read.id as URI,
        scope,
        toCommitReadPath(read.path),
        read.nonRecursive === true,
        typeof read.meta?.seq === "number" ? read.meta.seq : undefined,
        // A CFC internal-verifier read of a blind UI-input write tx
        // bases on the doc's NON-speculative stack (RULED 2026-08-21;
        // OW47's second producer — the name-draft triage): the read's
        // VALUE was served from that stack (v2-transaction.ts read()),
        // so the layers named here must be the same durable set —
        // verify-durable and name-durable travel together. Confined to
        // the blind-write tx shape: `structuralTarget` survives the
        // unmark exactly so commit-time emission can recognize it, and
        // a verifier read in any other tx keeps naming every layer. The
        // verifier reads that arrive here are the ones outside the CFC
        // metadata path, which the loop above drops outright.
        (source !== undefined && isDurableReadTx(source)) ||
          (structuralTarget !== undefined &&
            isInternalVerifierRead(read.meta)),
      );
    }
    // The blind UI-input write's single structural existence/shape precondition: a
    // nonRecursive read at the cell's PARENT (threaded from handleCellSet). It
    // conflicts with a concurrent whole-doc delete/replace (TIER-1, path-blind) and
    // with a reshape of the parent or any ancestor (TIER-2 nonRecursive overlap
    // fires at-or-above the read path), but NOT with a write to the cell's own
    // value (which sits below the parent, including array elements) — so the
    // own-write race stays conflict-free.
    if (
      structuralTarget !== undefined &&
      structuralTarget.space === this.#space
    ) {
      pushCommitRead(
        structuralTarget.id as URI,
        normalizeCellScope(
          structuralTarget.scope as Parameters<typeof normalizeCellScope>[0],
        ),
        toCommitReadPath(structuralTarget.path),
        true,
        undefined,
        // The blind write consumes no overlay value, so its structural
        // read must base on the doc's non-speculative stack — otherwise
        // a standing echo turns the user's own input into a terminal
        // export refusal (OW47; see pushCommitRead's doc above).
        /* excludeSpeculativeLayers */ true,
      );
    }
    // Keep the nonRecursive flag on the reads sent to the engine (it was
    // historically stripped here). The engine applies shallow (shape-only)
    // conflict granularity to nonRecursive reads (patchOverlapsNonRecursiveRead),
    // matching how the scheduler reader-dirty index already treats them.
    return {
      confirmed: compactCommitReads(
        confirmed,
        (read) =>
          this.#docs.get(
            docKey(read.id, this.instanceKey(read.scope, identity)),
          )?.confirmed.value,
      ),
      pending: compactCommitReads(pending),
    };
  }

  /**
   * Validates the read-side delivery guarantee over a whole frame BEFORE
   * any of it is applied (`docs/specs/content-addressed-schemas.md`), and
   * registers the frame's schema documents: every schema ref a delivered
   * document embeds — a registered schema document's own refs, a link
   * schema anywhere in an ordinary document's value, or the reserved
   * `schema` metadata member any document carries (`cid:` documents
   * included; content addressing hashes `.value` alone) — must reach a
   * VERIFIED schema document delivered by this frame (the prospective
   * overlay) or already stored. A `schema` member in the malformed form
   * — a `cid:` reference outside a single root `$ref` — quarantines its
   * document outright: the commit boundary refuses that form, so it can
   * only predate the enforcement or come from out-of-band writing.
   *
   * A violated guarantee QUARANTINES the offending document — the caller
   * applies the frame without it, and this replica keeps whatever it
   * already held under that id — with a loud diagnostic per document
   * (verification-coverage.md OW61, coordinator recommendation (i),
   * ACKed 2026-08-24). Fail-closed for the DOC: a document whose refs
   * cannot verify never applies, and an unverifiable schema document
   * never registers, so no unverified schema is ever used. Contained for
   * the PROCESS: this ran on the background consume path
   * (`#consumeUpdates`), where the previous frame-wide throw was an
   * unhandled rejection that killed the consuming worker wholesale on
   * one bad document — a robustness hole against any producer bug (the
   * OW61 board: 13 file-level failures from one delivery race). The
   * server deliberately ELIDES cid docs this session already received
   * (not retransmitting schemas is why content addressing exists —
   * OW61's reversal ruling), so a compliant server legitimately emits
   * frames whose refs resolve only against this replica's stored docs;
   * a ref that fails to resolve here therefore indicates a CLIENT-side
   * absorb/ordering defect (a dropped, reordered, or un-retained
   * earlier delivery — the defect class OW61's investigation owns).
   * Quarantine contains that defect loudly; the heal is a re-delivery the
   * replica asks for (`#redeliverQuarantined()`): a `watch.set` declaring its
   * holdings (`holdings`), among which a quarantined doc is not, so the server
   * re-delivers it with its closure. A reconnect declares them too. Under
   * elision an unchanged quarantined doc is rightly never re-delivered
   * mid-session on its own.
   *
   * Direct refs suffice: a stored verified dependency was itself validated
   * when it arrived, and a locally written one carried its closure in its
   * own transaction. Registration is safe pre-apply — it is hash-verified
   * and realm-global, so a quarantined frame entry leaves only true
   * content behind.
   *
   * Which `cid:` documents are schema documents is decided by
   * content-addressed identity, the classifier the server's assembly pass
   * also uses: a document is a schema document exactly when its id is the
   * schema interning of its value. Validation applies the same identity
   * check to each dependency — mere presence under the id is not delivery,
   * and a forged local copy fails even when the realm registry holds a
   * valid twin from another space.
   *
   * @returns the ids of the frame's upserts that must NOT apply.
   */
  #validateArrivedSchemaDocuments(sync: SessionSync): Set<string> {
    const registered: [string, JSONSchema][] = [];
    // Dependency hash → every delivered document id that embeds it: the
    // quarantine set on a violation, and the violation report.
    const embedded = new Map<string, Set<string>>();
    const embed = (hash: string, id: string) => {
      let referrers = embedded.get(hash);
      if (referrers === undefined) {
        referrers = new Set();
        embedded.set(hash, referrers);
      }
      referrers.add(id);
    };
    // The prospective frame: what the replica will hold once this frame
    // applies. Dependencies resolve against it first.
    const overlay = new Map<string, unknown>();
    const deletedInFrame = new Set<string>();
    // The quarantine unit is the upsert ID, not the document instance:
    // this validator's maps were id-keyed (branch- and instance-blind)
    // in the frame-wide era too, so a same-id entry on another branch
    // in the same frame drops with the offender — strictly less damage
    // than the whole-frame rejection this replaces (review note S1).
    const quarantined = new Set<string>();
    for (const remove of sync.removes) {
      if (typeof remove.id === "string") deletedInFrame.add(remove.id);
    }
    // The `schema` metadata member, read the same way on every document.
    // Returns whether the document survives; a malformed member is
    // quarantined here, before any obligation of its own is recorded.
    const embedSchemaMeta = (id: string, doc: unknown): boolean => {
      const form = classifySchemaMeta(doc);
      if (form.kind === "malformed") {
        quarantined.add(id);
        overlay.delete(id);
        logger.error("schema-doc-quarantine", () => [
          `Document ${id} was delivered with malformed schema metadata ` +
          `(${form.reason}). The commit boundary refuses this form, so ` +
          `the stored document predates that enforcement or was written ` +
          `out of band. The document is quarantined; this replica keeps ` +
          `its previous state for it.`,
        ]);
        return false;
      }
      for (const hash of schemaMetaRefHashes(form)) embed(hash, id);
      return true;
    };
    for (const upsert of sync.upserts) {
      const id = upsert.id;
      if (typeof id !== "string") continue;
      if (upsert.deleted === true) {
        deletedInFrame.add(id);
        continue;
      }
      const doc = upsert.doc;
      if (!isObjectNotArray(doc)) continue;
      overlay.set(id, doc);
      deletedInFrame.delete(id);
      if (!embedSchemaMeta(id, doc)) continue;
      if (id.startsWith("cid:")) {
        const value = (doc as { value?: unknown }).value;
        const hash = id.slice("cid:".length);
        const schema = verifySchemaDocument(hash, value);
        if (schema !== undefined) {
          registered.push([id, registerSchemaDocument(hash, schema)]);
          // A schema document's own refs are collected below from its
          // registered form; schema keywords such as `default` may carry
          // link-shaped DATA, so it is not link-scanned.
          continue;
        }
        // Content addressing forbids the content under an id to change:
        // when the replica already stores content that IS the schema
        // document this id names — however it got here, an earlier frame
        // or a local write — an arriving copy that fails the identity
        // check is a forged replacement, not another document class.
        // Quarantine the ARRIVING copy; the stored verified one stays,
        // so refs to this hash keep resolving.
        if (this.#isVerifiedSchemaDocDelivered(hash, EMPTY_OVERLAY)) {
          quarantined.add(id);
          overlay.delete(id);
          logger.error("schema-doc-quarantine", () => [
            `Schema document ${id} was replaced with content that does ` +
            `not hash to its id — content under a content-addressed id ` +
            `must never change. The arriving copy is quarantined; this ` +
            `replica keeps its stored, verified document.`,
          ]);
          continue;
        }
      }
      // Link positions — the `schema` metadata member was embedded above.
      // An `$alias`-shaped record in an arriving document is plain data,
      // never a delivery obligation.
      for (const hash of linkSchemaRefHashes(doc as FabricValue)) {
        embed(hash, id);
      }
    }
    for (const [id, document] of registered) {
      for (const dep of collectExternalSchemaRefHashes(document)) {
        embed(dep, id);
      }
    }
    // Validation runs after the whole frame is collected: a dependency may
    // follow its dependent within the frame, and intra-frame order must
    // not matter. Iterated to a fixpoint because quarantining an in-frame
    // schema document removes it from the prospective overlay, which can
    // break refs that resolved through it — the dependents fail closed
    // with it rather than applying against a document that will not be
    // there.
    let changed = true;
    while (changed) {
      changed = false;
      for (const [dep, referrers] of embedded) {
        if (
          deletedInFrame.has(`cid:${dep}`) ||
          !this.#isVerifiedSchemaDocDelivered(dep, overlay)
        ) {
          for (const referrer of referrers) {
            if (quarantined.has(referrer)) continue;
            quarantined.add(referrer);
            overlay.delete(referrer);
            changed = true;
            logger.error("schema-doc-quarantine", () => [
              `Document ${referrer} was delivered with a broken schema ` +
              `ref: cid:${dep} is not delivered and verified in this ` +
              `replica. Every delivered document's refs must resolve ` +
              `within the delivered set ` +
              `(docs/specs/content-addressed-schemas.md). The document ` +
              `is quarantined — this replica keeps its previous state ` +
              `for it and asks the server to re-deliver it with its ` +
              `closure. This indicates an absorb or ordering defect ` +
              `(verification-coverage.md OW61).`,
            ]);
          }
        }
      }
    }
    return quarantined;
  }

  /**
   * Whether this replica holds SERVER-CONFIRMED verified content for
   * `cid:<hash>` — the emission gate for selector references and the
   * elision seam for staged content-addressed documents: a confirmed
   * document arrived by delivery or by an acknowledged commit, so the
   * space's server holds it, and content addressing means it can never
   * change. The confirmed layer specifically: a pending local write is
   * visible through `getDocument` before the server has it, and a
   * reference emitted on that evidence races the commit and is answered
   * with the loud selector error. Confirmation is replica/host-local: it
   * relies on the provisional route not changing after observable reads
   * (CT-2046 tracks enforcing that broadly).
   */
  isContentAddressedDocPersisted(hash: string): boolean {
    return holdsContentAddressedValue(
      this.#docs.get(docKey(`cid:${hash}` as URI, "space")),
      hash,
    );
  }

  /**
   * Whether the prospective frame (`overlay`) or the stored replica holds
   * content under `cid:<hash>` that IS the schema document that id names —
   * the identity check, not presence. The stored side includes this replica's
   * pending writes, unlike `isContentAddressedDocPersisted()`: the server counts
   * a session's own accepted write as held, so a frame can leave it out ahead of
   * the marker that promotes it (memory-v2/04-protocol.md section 4.3.6).
   */
  #isVerifiedSchemaDocDelivered(
    hash: string,
    overlay: ReadonlyMap<string, unknown>,
  ): boolean {
    const doc = overlay.get(`cid:${hash}`) ??
      this.getDocument(`cid:${hash}` as URI);
    if (!isObjectNotArray(doc)) return false;
    const value = (doc as { value?: unknown }).value;
    return verifySchemaDocument(hash, value) !== undefined;
  }

  /**
   * Applies one session frame to the replica: operation-field deliveries to
   * their sinks, then the frame's upserts and removes, with an entry that
   * fails the delivery guarantee quarantined rather than applied. Throws on
   * a frame that is not the shape the wire promises.
   */
  #applySessionSync(
    sync: SessionSync,
    type: "pull" | "integrate",
  ): void {
    const pushed = MemoryV2Client.isPushedSync(sync);
    // No read during a frame's integration — the differential checkout's
    // snapshot, the arrived-cfc hydration — starts a store read-through:
    // that would integrate a second frame from inside this one.
    this.#frameApplyDepth += 1;
    try {
      this.#applySessionSyncFrame(
        this.#withoutLocalSessionDocuments(sync),
        type,
      );
    } catch (error) {
      this.#completeThroughLost = true;
      throw error;
    } finally {
      this.#frameApplyDepth -= 1;
      this.#frameTouchedKeys = undefined;
      // What the frame brought can change what a commit's validations
      // before it proved, so none after it stands on them. That holds for a
      // frame a read applies itself through the store read-through as well:
      // such a read between a pre-commit pass and its commit makes the
      // commit's validations check again, which is the safe direction.
      endLocalReadValidationStretch();
    }
    if (pushed) {
      this.#completeThroughSeq = Math.max(this.#completeThroughSeq, sync.toSeq);
    }
    // The frame's crossings name documents in other spaces: their loads
    // are kicked once the frame's own documents are in. Nothing here waits
    // for them — this apply can sit inside the one watch refresh in flight,
    // and a crossing's load can report a crossing back into this space —
    // so a caller that needs them awaits them through the pending-load
    // ledger (IStorageManager.pendingCrossingLoadAddresses).
    if (sync.crossings !== undefined && sync.crossings.length > 0) {
      this.#loadCrossings?.(sync.crossings);
    }
  }

  /**
   * Helper for `#applySessionSyncFrame()`, which brings the record of
   * quarantined documents up to date with a frame whose upserts named in
   * `quarantined` it is about to drop. A document the frame applies or removes
   * is no longer held back. A copy not seen before is due a re-delivery. A copy
   * seen before is left as it stands, whichever frame carries it again:
   * `#redeliverQuarantined()` decides how a re-delivery ended from its own
   * response.
   */
  #noteQuarantinesOf(
    sync: SessionSync,
    quarantined: ReadonlySet<string>,
  ): void {
    let healDue = false;
    for (const upsert of sync.upserts) {
      if (typeof upsert.id !== "string") continue;
      const key = this.#docKeyOf(upsertAddress(upsert));
      if (!quarantined.has(upsert.id)) {
        this.#quarantined.delete(key);
        continue;
      }
      const known = this.#quarantined.get(key);
      if (known?.seq !== upsert.seq) {
        this.#quarantined.set(key, {
          id: upsert.id,
          seq: upsert.seq,
          status: "healing",
          requested: false,
        });
        healDue = true;
      }
    }
    for (const remove of sync.removes) {
      this.#quarantined.delete(this.#docKeyOf(removedAddress(remove)));
    }
    if (healDue) this.#healQuarantined();
  }

  /**
   * Records that nothing more will be done to bring `document` here, until a
   * newer copy arrives, which only a write can make. A read of it fails, with
   * `refusal` if a refusal is why.
   */
  #endQuarantineHeal(
    document: QuarantinedDocument,
    reason: string,
    refusal?: PullError,
  ): void {
    document.status = "unhealed";
    document.refusal = refusal;
    logger.error("schema-doc-quarantine-unhealed", () => [
      `Document ${document.id} stays quarantined at seq ${document.seq}: ` +
      `${reason}. A read of it fails until a newer copy applies.`,
    ]);
  }

  /** Starts working through the quarantined documents, unless it is under way. */
  #healQuarantined(): void {
    if (this.#quarantineHeal !== undefined || this.#closed) return;
    const heal = this.#redeliverQuarantined();
    this.#quarantineHeal = heal;
    // Input this replica asked for, as a pull's is, so the barriers on input
    // wait for it with or without a reader. A settle rests on them: what the
    // answer applies can set off work.
    const counted = heal.then((): Result<Unit, PullError> => ({ ok: {} }));
    this.#syncPromises.add(counted);
    void counted.finally(() => this.#syncPromises.delete(counted));
  }

  #quarantinesAwaitingRequest(): QuarantinedDocument[] {
    return [...this.#quarantined.values()].filter((document) =>
      document.status === "healing" && !document.requested
    );
  }

  /**
   * Helper for `#healQuarantined()`, which asks the server for the documents
   * awaiting a re-delivery: a `session.watch.set` of the session's own watches
   * declaring this replica's holdings, which leave them and any `cid:` document
   * they need unlisted, so its one response delivers them together
   * (docs/specs/memory-v2/04-protocol.md, section 4.3.5). Each copy is asked for
   * once while it stays quarantined. A copy the response carries and that is
   * still quarantined after it cannot be applied by any further delivery. One
   * the response leaves out is no longer watched, so it is absent. A close ends
   * this with nothing to report: it is no finding about any document.
   */
  async #redeliverQuarantined(): Promise<void> {
    // Called from inside a frame's integration, which this must not interleave.
    await Promise.resolve();
    try {
      while (true) {
        const requested = this.#quarantinesAwaitingRequest();
        if (requested.length === 0 || this.#closed) return;
        for (const document of requested) document.requested = true;
        const carried = new Set<string>();
        let failure: string | undefined;
        let refusal: PullError | undefined;
        try {
          const { client, session } = await this.#activeSessionHandle();
          if (client.serverFlags?.sessionHoldings !== true) {
            throw new Error("the server takes no declared holdings");
          }
          // Read when the request goes out, since an earlier mutation can hold
          // it back while a frame changes what this replica holds.
          const { view } = await session.watchSetSync(
            undefined,
            () => this.holdings(),
            undefined,
            undefined,
            (mutation) => {
              if (this.#closed) return;
              this.#noteAuthorizationStatus({ ok: {} });
              for (const upsert of mutation.sync.upserts) {
                carried.add(this.#docKeyOf(upsertAddress(upsert)));
              }
              this.#integrateWatchMutation(
                mutation,
                (frame) => this.#applyPushedFrame(frame),
              );
            },
          );
          if (this.#closed) {
            view.close();
            return;
          }
        } catch (error) {
          if (this.#closed) return;
          const pullError = toPullError(error);
          this.#noteAuthorizationStatus({ error: pullError });
          if (isPermanentAuthorizationFailure(pullError)) refusal = pullError;
          failure = `its re-delivery failed: ${describeFailure(error)}`;
        }
        for (const [key, document] of this.#quarantined) {
          if (!requested.includes(document) || document.status !== "healing") {
            continue;
          }
          if (failure !== undefined) {
            this.#endQuarantineHeal(document, failure, refusal);
          } else if (carried.has(key)) {
            this.#endQuarantineHeal(
              document,
              "its re-delivery was quarantined as well",
            );
          } else {
            this.#quarantined.delete(key);
          }
        }
      }
    } finally {
      // In the step that finds nothing left to ask for, so a quarantine arriving
      // after it starts a heal of its own.
      this.#quarantineHeal = undefined;
    }
  }

  /** Helper for `#applySessionSync()`, which carries the integration
   * itself. */
  #applySessionSyncFrame(
    sync: SessionSync,
    type: "pull" | "integrate",
  ): void {
    for (const delivery of sync.operationFields ?? []) {
      for (const callback of this.#operationSinks.get(delivery.watchId) ?? []) {
        try {
          callback(delivery.field);
        } catch (error) {
          console.error("operation field subscriber failed", error);
        }
      }
    }
    if (
      sync.upserts.length === 0 &&
      sync.removes.length === 0
    ) {
      if (sync.viewPlans !== undefined) this.#publishViewPlans(sync.viewPlans);
      this.#noteCaughtUpLocalSeq(sync.caughtUpLocalSeq);
      return;
    }

    // Validation precedes every record mutation: an entry that fails the
    // delivery guarantee is QUARANTINED (dropped from this frame with a
    // loud diagnostic — never half-installed, never a process kill; see
    // #validateArrivedSchemaDocuments), and the rest of the frame
    // applies.
    const quarantined = this.#validateArrivedSchemaDocuments(sync);
    if (quarantined.size > 0 || this.#quarantined.size > 0) {
      this.#noteQuarantinesOf(sync, quarantined);
    }
    if (quarantined.size > 0) {
      this.#completeThroughLost = true;
      const suspendedPlans = (sync.viewPlans ?? this.#viewPlans).map((
        plan,
      ) => ({ ...plan, eligibleActions: [] }));
      this.#publishViewPlans(suspendedPlans);
      sync = {
        ...sync,
        ...(sync.viewPlans === undefined ? {} : { viewPlans: suspendedPlans }),
        upserts: sync.upserts.filter((upsert) =>
          typeof upsert.id !== "string" || !quarantined.has(upsert.id)
        ),
      };
    }

    // A keyed frame (a lease-holder session's — server-execution v2 stage
    // A, OW17's wire leg) names each entry's instance; the replica keys
    // the doc under it. An unkeyed frame resolves from the replica's own
    // identity exactly as before.
    const touched: LocalDocAddress[] = [
      ...sync.upserts.map((upsert) => ({
        id: upsert.id as URI,
        scope: upsert.scope,
        ...(upsert.scopeKey !== undefined ? { scopeKey: upsert.scopeKey } : {}),
      })),
      ...sync.removes.map((remove) => ({
        id: remove.id as URI,
        scope: remove.scope,
        ...(remove.scopeKey !== undefined ? { scopeKey: remove.scopeKey } : {}),
      })),
    ];

    const coverageChanges = this.#localCoverageObservers.size === 0
      ? []
      : touched.filter((address) => {
        const key = this.#docKeyOf(address);
        return !this.#delivered.has(key) ||
          sync.removes.some((remove) =>
            this.#docKeyOf({
              id: remove.id as URI,
              scope: remove.scope,
              scopeKey: remove.scopeKey,
            }) === key
          );
      });

    const shouldNotifySubscribers = this.#hasNotificationSubscribers();
    const shouldNotifySinks = this.#hasSinkSubscribers(touched);
    const before = shouldNotifySubscribers
      ? Differential.checkout(
        this,
        touched.map(({ id, scope, scopeKey }) =>
          snapshotState(this, id, scope, scopeKey)
        ),
        this.#scopeKeyIdentity(),
      )
      : undefined;
    this.#frameTouchedKeys = new Set(
      touched.map((address) => this.#docKeyOf(address)),
    );

    // Docs whose CONFIRMED seq this frame moved FORWARD — the arrival
    // wake's payload (stage C tuning T2). Collected only while an
    // observer is installed (a client overlay's), so every other replica
    // pays one undefined check.
    const arrived: LocalDocAddress[] | undefined =
      this.#speculationArrivalObserver !== undefined ? [] : undefined;
    for (const upsert of sync.upserts) {
      const record = this.#record(
        upsert.id as URI,
        upsert.scope,
        undefined,
        upsert.scopeKey,
      );
      // Watch refreshes can arrive after local confirmations. Never move the
      // confirmed base backwards; pending replay depends on monotonic bases.
      if (upsert.seq < record.confirmed.seq) {
        continue;
      }
      // A same-seq frame is the value a local fold was made over, so the
      // fold stands until the store moves on; the frame is still recorded as
      // delivered below.
      const keepsLocalFold = upsert.seq === record.confirmed.seq &&
        record.confirmed.localFold === true;
      const previousConfirmedSeq = record.confirmed.seq;
      const previousCoverClass = record.confirmed.coverClass;
      // The covering commit's class (speculation.md §4's arrival-witness
      // predicate): the frame's annotation when it carries one; on a
      // SAME-SEQ re-upsert without one (a watch-refresh replay, an
      // OFF-arm or pre-predicate frame echo of a commit the promotion
      // path already classed) the cover is the same commit, so the known
      // class survives. A forward move without one is a different
      // commit — the stale class must not ride onto it.
      const coverClass = upsert.coverClass ??
        (upsert.seq === previousConfirmedSeq ? previousCoverClass : undefined);
      if (!keepsLocalFold) {
        record.confirmed = confirmedVersion(
          upsert.seq,
          upsert.deleted === true ? undefined : upsert.doc,
          coverClass,
        );
        record.materialized = undefined;
      }
      // The arrival wake fires on a FORWARD move — and on a same-seq
      // frame whose class arrives LATE (undefined -> defined): an entry
      // failed CLOSED at its floor under an unknown class (a mixed-window
      // frame from a pre-predicate server, or one integrated before this
      // client learned the class) is otherwise never re-swept — the
      // predicate's inputs changed with no covering wake, and the entry
      // stands until an unrelated commit sweeps it.
      if (
        arrived !== undefined &&
        (upsert.seq > previousConfirmedSeq ||
          (upsert.seq === previousConfirmedSeq &&
            previousCoverClass === undefined &&
            coverClass !== undefined))
      ) {
        arrived.push({
          id: upsert.id as URI,
          scope: upsert.scope,
          ...(upsert.scopeKey !== undefined
            ? { scopeKey: upsert.scopeKey }
            : {}),
        });
      }
      const key = docKey(
        upsert.id as URI,
        this.instanceKey(upsert.scope, undefined, upsert.scopeKey),
      );
      this.#watchedIds.add(key);
      // A frame for the document means a watch covers it again.
      this.#owedWatches.delete(key);
      this.#retractedHeld.delete(key);
      this.#delivered.set(key, {
        id: upsert.id as URI,
        scope: upsert.scope,
        scopeKey: upsert.scopeKey,
        branch: upsert.branch,
        seq: upsert.seq,
        deleted: upsert.deleted === true,
      });
      // The settle input barrier's shadow case (Phase 2 revisit (a)):
      // a FOREIGN value integrating UNDER an own pending write is
      // invisible through the materialized view — and the change
      // notification below misses it — until the pending entry promotes
      // or drops. Record the seq so the serving loop's W advance
      // excludes it (`unappliedForeignSeqFloor`). Three exemptions,
      // each a non-novelty shape that would otherwise clamp W forever
      // (or one wave behind) on a serving loop:
      // - GENUINE NOVELTY ONLY — the upsert must move confirmed
      //   FORWARD past what was already visible
      //   (`upsert.seq > previousConfirmedSeq`): a same-seq re-upsert
      //   (a watch-refresh replay, or the frame echo of a SEALED
      //   commit that F1a already confirmed at verdict time) carries
      //   nothing the replica has not integrated;
      // - an OWN ECHO — an upsert whose seq IS one of the pending
      //   accepts' ack seqs is the durable copy of the own write
      //   itself (CT-1927's mixed-provenance frame);
      // - a seq-0 ABSENT-DOC marker (the initial watch pull's "no
      //   confirmed version" answer), which carries no novelty at all.
      if (
        upsert.seq > 0 &&
        upsert.seq > previousConfirmedSeq &&
        record.pending.length > 0 &&
        !record.pending.some((entry) =>
          this.#ackedSeqsByLocalSeq.get(entry.localSeq) === upsert.seq
        )
      ) {
        // Record EVERY hidden seq (review thread r3739139487): the
        // floor reads the doc's lowest — the wave's derivations read
        // the materialized view from BEFORE the earliest hidden input,
        // so W must not advance past it. The previous per-doc
        // `Math.max` let a second foreign update under the same
        // pending write raise the floor and pass the first (a
        // derivedThrough claim over input nothing derived over), and
        // buried a standing remove sentinel the same way.
        let seqs = this.#shadowedForeignSeqs.get(key);
        if (seqs === undefined) {
          seqs = new Set();
          this.#shadowedForeignSeqs.set(key, seqs);
        }
        seqs.add(upsert.seq);
      }
    }
    for (const remove of sync.removes) {
      const id = remove.id as URI;
      const record = this.#record(id, remove.scope, undefined, remove.scopeKey);
      record.confirmed = confirmedVersion(0, undefined);
      record.materialized = undefined;
      const key = docKey(
        id,
        this.instanceKey(remove.scope, undefined, remove.scopeKey),
      );
      this.#watchedIds.delete(key);
      this.#delivered.delete(key);
      // A removal settles what the session keeps of the document, so a
      // watch a release owes it is not asked for again, and a document kept
      // for its holder is settled by the drop this removal is.
      this.#owedWatches.delete(key);
      this.#retractedHeld.delete(key);
      if (record.pending.length > 0) {
        // A shadowed remove carries no seq on the wire: the sentinel 1
        // holds W entirely until the shadow clears (see the field doc).
        let seqs = this.#shadowedForeignSeqs.get(key);
        if (seqs === undefined) {
          seqs = new Set();
          this.#shadowedForeignSeqs.set(key, seqs);
        }
        seqs.add(1);
      }
    }

    if (sync.viewPlans !== undefined) this.#publishViewPlans(sync.viewPlans);

    // Parked accepts apply BEFORE the differential compare: when the frame
    // authoritatively covers a doc the session itself wrote (mixed
    // provenance), the integrated base already CONTAINS the parked write,
    // and the notification must reflect the post-promotion view — not a
    // transient double-apply of a still-standing overlay that the parked
    // application then silently removes.
    this.#noteCaughtUpLocalSeq(sync.caughtUpLocalSeq);

    if (before !== undefined) {
      const changes = before.compare(this);
      if (type === "pull" || [...changes].length > 0) {
        this.#subscription.next({
          type,
          space: this.#space,
          changes,
        } as StorageNotification);
        if (shouldNotifySinks) {
          this.#notifySinks(changes);
        }
      }
    } else if (shouldNotifySinks) {
      this.#notifySinksForIds(touched);
    }
    // The arrival wake (stage C tuning T2, speculation.md §4): AFTER the
    // frame's own notifications, on a consistent replica — the overlay's
    // sweep resolves verdicts (dropping its retired layers through the
    // ordinary rollback path), which must not interleave with the
    // integration above. Same containment posture as the ack observer.
    if (
      arrived !== undefined && arrived.length > 0 &&
      this.#speculationArrivalObserver !== undefined
    ) {
      try {
        this.#speculationArrivalObserver(arrived);
      } catch (error) {
        logger.error("speculation-arrival-observer-error", () => [
          "speculationArrivalObserver threw during frame integration",
          error,
        ]);
      }
    }
    if (coverageChanges.length > 0) {
      for (const observer of this.#localCoverageObservers) {
        try {
          observer(coverageChanges);
        } catch (error) {
          logger.error(
            "local-coverage-observer-error",
            "Local coverage observer failed",
            error,
          );
        }
      }
    }
    this.#hydrateArrivedCfcSchemaRefs(sync);
  }

  /** Schema-hash hydration for arrived metadata (verification-coverage.md
   * OW47's re-close): a frame delivers a doc's `/cfc` metadata WITHOUT its
   * `schemaHash` refs — the delivery validation covers link-position
   * schemas only — so stored metadata can reference a `cid:` document no
   * local source resolves, and the next commit whose CFC prepare consults
   * it (a blind fill's durable verifier read above all) dies on
   * `stored schemaHash … missing or unreadable`. Pull the referenced
   * document as the metadata arrives: deferred a microtask (never
   * re-entrant inside frame application), deduped per replica while a
   * kick is in flight or has DELIVERED. A pull that fails, or that
   * completes WITHOUT the document (not yet installed server-side — a
   * legal state while the stamper's own commit is in flight), re-arms
   * the dedupe so the next frame carrying the reference kicks again —
   * without the re-arm the delivery-gap window was permanent for the
   * session. The empty-completion re-kick is SILENT and frame-paced:
   * one pull per hash per frame batch, no backoff — a permanently
   * absent hash re-pulls once per arriving frame without a log.
   * Failures log HERE: the replica-level pull never crosses the
   * manager's sync-load logging wrappers, so this is the only
   * client-side trace before the prepare abort. */
  #hydrateArrivedCfcSchemaRefs(sync: SessionSync): void {
    for (const upsert of sync.upserts) {
      if (upsert.deleted === true) continue;
      const id = upsert.id;
      if (typeof id !== "string" || id.startsWith("cid:")) continue;
      const doc = upsert.doc;
      if (!isObjectNotArray(doc)) continue;
      const cfc = (doc as { cfc?: unknown }).cfc;
      if (!isObjectNotArray(cfc)) continue;
      const schemaHash = envelopeSchemaHash(cfc);
      if (schemaHash !== undefined) {
        this.#kickCfcDocumentPull(schemaHash, lookupSchemaDocument);
      }
      // A version-2 envelope is owed its label documents on the same
      // terms: a reader resolves every reference synchronously, and one
      // that arrives without its document fails closed on every read
      // until the document is at hand.
      for (const hash of cfcEnvelopeLabelDocumentHashes(cfc)) {
        this.#kickCfcDocumentPull(hash, lookupCfcLabelDocument);
      }
    }
  }

  /**
   * Helper for `#hydrateArrivedCfcSchemaRefs()`, which pulls one `cid:`
   * document an arrived envelope names, unless the replica or the realm
   * registry `registered` consults already holds it: one pull per hash per
   * frame batch, re-armed on a failure or an empty completion so a later
   * frame carrying the reference retries.
   */
  #kickCfcDocumentPull(
    hash: string,
    registered: (hash: string) => unknown,
  ): void {
    if (this.#kickedCfcSchemaPulls.has(hash)) return;
    if (
      registered(hash) !== undefined ||
      this.getDocument(`cid:${hash}` as URI) !== undefined
    ) {
      return;
    }
    this.#kickedCfcSchemaPulls.add(hash);
    const reportThrown = (error: unknown) => {
      logger.warn("cfc-schema-hydration-failed", () => [
        "arrived-metadata document pull threw; a later frame " +
        "carrying the reference re-kicks",
        { hash, error: String(error) },
      ]);
      this.#kickedCfcSchemaPulls.delete(hash);
    };
    queueMicrotask(() => {
      this.sync(`cid:${hash}` as URI)
        .then((result) => {
          if (result.error !== undefined) {
            logger.warn("cfc-schema-hydration-failed", () => [
              "arrived-metadata document pull failed; a later frame " +
              "carrying the reference re-kicks",
              { hash, error: String(result.error) },
            ]);
            this.#kickedCfcSchemaPulls.delete(hash);
            return;
          }
          if (
            registered(hash) === undefined &&
            this.getDocument(`cid:${hash}` as URI) === undefined
          ) {
            // Completed empty: the document is not installed
            // server-side yet. Re-arm, so the next reference-carrying
            // frame retries instead of the window going permanent.
            this.#kickedCfcSchemaPulls.delete(hash);
          }
        }, reportThrown);
    });
  }

  /**
   * Marks every id this conflicted commit touched (reads and writes) stale
   * until the runner observes `caughtUpLocalSeq >= localSeq` — the seq the
   * server stages as the post-conflict catch-up point for these ids.
   */
  #recordStaleFloor(commit: ClientCommit, localSeq: number): void {
    const mark = (id: string, scope?: CellScope) => {
      const key = this.#docKeyOf({ id: id as URI, scope });
      const current = this.#staleFloor.get(key);
      if (current === undefined || current < localSeq) {
        this.#staleFloor.set(key, localSeq);
      }
    };
    for (const operation of commit.operations) {
      if (operation.op === "sqlite") continue; // no entity id
      mark(operation.id, operation.scope);
    }
    for (const read of commit.reads.confirmed) {
      mark(read.id, read.scope);
    }
    for (const read of commit.reads.pending) {
      mark(read.id, read.scope);
    }
  }

  /**
   * Returns the highest stale floor among this commit's reads (a recorded floor
   * above our current caught-up seq) — the seq we must reach before a retry can
   * succeed — or `undefined` when none is stale. Only reads gate admission: a
   * stale read precondition is what the server rejects.
   */
  #preemptThreshold(commit: ClientCommit): number | undefined {
    if (this.#staleFloor.size === 0) {
      return undefined;
    }
    let threshold: number | undefined;
    const consider = (id: string, scope?: CellScope) => {
      const floor = this.#staleFloor.get(
        this.#docKeyOf({ id: id as URI, scope }),
      );
      if (floor !== undefined && floor > this.#caughtUpLocalSeq) {
        threshold = threshold === undefined
          ? floor
          : Math.max(threshold, floor);
      }
    };
    for (const read of commit.reads.confirmed) {
      consider(read.id, read.scope);
    }
    for (const read of commit.reads.pending) {
      consider(read.id, read.scope);
    }
    return threshold;
  }

  #makePreemptRejection(
    commit: ClientCommit,
    threshold: number,
  ): StorageTransactionRejected {
    return {
      name: "ConflictError",
      message:
        `commit preempted: read set stale until caughtUpLocalSeq>=${threshold}`,
      transaction: commit,
      conflict: {
        space: this.#space,
        the: DOCUMENT_MIME,
        of: conflictEntityOf(commit),
      },
      // The catch-up that clears `threshold` is already in flight from the
      // earlier conflict; gate the retry directly on it (no provider round trip
      // to wrap, so we do NOT call attachProviderReadyToRetry here).
      readyToRetry: () => this.#waitForCaughtUpLocalSeq(threshold),
    };
  }

  /**
   * Makes a locally-fabricated rejection for a commit whose doom is provable
   * client-side (dropped pending dependency, dependency rejected but not yet
   * dropped, or replica reset). Modeled on `#makePreemptRejection()`.
   * `readyToRetry` defaults to resolving immediately, which is right once the
   * _primary_ rejection's `#finalizeRejection()` has awaited its read repair
   * (or reset wiped the replica outright): the victim adds no wait of its own.
   * A commit rejected against a layer whose repair is still running passes that
   * repair's completion here instead.
   */
  #makeLocalRejection(
    commit: ClientCommit,
    message: string,
    readyToRetry: () => Promise<void> = () => Promise.resolve(),
  ): StorageTransactionRejected {
    return {
      name: "ConflictError",
      message,
      transaction: commit,
      conflict: {
        space: this.#space,
        the: DOCUMENT_MIME,
        of: conflictEntityOf(commit),
      },
      readyToRetry,
    };
  }

  #makeCascadeRejection(
    entry: InFlightCommit,
    droppedLocalSeq: number,
  ): StorageTransactionRejected {
    return this.#makeLocalRejection(
      entry.commit,
      `pending dependency dropped locally: localSeq=${droppedLocalSeq}`,
    );
  }

  /** The SPECULATIVE overlay layers a commit's read basis names, if any
   * (server-execution v2 Phase 2, speculation.md §6). Non-empty means
   * the commit must not export: those localSeqs exist only in this
   * process, so as wire pending-read dependencies they can NEVER
   * resolve. */
  #speculativeLayersOf(commit: ClientCommit): number[] {
    if (this.#speculativeLocalSeqs.size === 0) return [];
    const named = new Set<number>();
    for (const read of commit.reads.pending) {
      const layers = Array.isArray(read.localSeq)
        ? read.localSeq
        : [read.localSeq];
      for (const layer of layers) {
        if (this.#speculativeLocalSeqs.has(layer)) named.add(layer);
      }
    }
    return [...named].sort((left, right) => left - right);
  }

  /**
   * Makes the loud export refusal (`speculation.md` §6): an authored/pushed
   * commit whose read basis names a speculative overlay layer fails _outright_
   * — terminal, never retried. Only the client can make this call: it knows
   * which of its layers are speculative, while the server cannot distinguish a
   * dependency that is never coming from one that has not arrived yet. Modeled
   * on `toRejectedError()`'s terminal-name arm (`RowLabelCommitError`): a
   * `TransactionError` shape whose name is in `TERMINAL_REJECTION_NAMES`, so
   * the scheduler's disposition is `terminal` instead of a doomed backoff
   * window.
   */
  #makeSpeculativeBasisRefusal(
    commit: ClientCommit,
    speculativeLayers: readonly number[],
  ): StorageTransactionRejected {
    const message =
      `authored commit refused: its read basis names speculative overlay ` +
      `layer(s) ${speculativeLayers.join(", ")} — client speculation ` +
      `entries exist only in this process and can never resolve as wire ` +
      `pending-read dependencies (server-execution v2 speculation.md §6). ` +
      `The write is failed outright instead of retried; re-derivation ` +
      `after the authoritative value lands is the recovery path.`;
    return {
      name: "SpeculativeBasisError",
      message,
      cause: { name: "SystemError", message, code: 409 },
      transaction: commit,
    } as unknown as StorageTransactionRejected;
  }

  /**
   * Returns the rejection that seals `entry`'s fate before it reaches the
   * wire, or undefined when it may still be sent. Two things seal it: a local
   * rejection already recorded on the entry, and a dependency whose own commit
   * has been rejected while its optimistic layer is still standing. The
   * rejection returned for the second carries a readiness gate covering every
   * such layer, so a retry rebuilds against a base repaired of all of them.
   */
  #preSendRejection(
    entry: InFlightCommit,
  ): StorageTransactionRejected | undefined {
    // The first shape comes from cascadeDroppedDependency or from reset.
    if (entry.localRejectionValue !== undefined) {
      return entry.localRejectionValue;
    }
    // The second: the server never gives a rejected layer a commit row, so it
    // can only answer a commit naming one with "pending dependency not
    // resolved". Fabricate that verdict here instead.
    const dead: number[] = [];
    for (const dependency of entry.dependencies) {
      if (this.#rejectedPendingLayers.has(dependency)) {
        dead.push(dependency);
      }
    }
    if (dead.length === 0) {
      return undefined;
    }
    // A commit reading two documents can sit on two dead layers from
    // unrelated conflicts, whose repairs land at different times. Gating on
    // only the first would let the retry re-read through the second and be
    // refused all over again.
    dead.sort((left, right) => left - right);
    const drops = dead.map((dependency) =>
      this.#rejectedPendingLayers.get(dependency)!
    );
    const rejection = this.#makeLocalRejection(
      entry.commit,
      `pending dependency rejected: localSeq=${dead.join(",")}`,
      async () => {
        await Promise.all(drops);
      },
    );
    // Recorded on the entry, so a later drop of one of these dependencies
    // does not cascade over it a second time. It is a ConflictError, so the
    // refused commit's own finalizeRejection awaits the gate too: its
    // optimistic layer, and the revert that removes it, both wait for the
    // drops. The chain terminates because buildReads only names layers below
    // the reader's localSeq.
    this.#rejectInFlightCommitLocally(entry, rejection);
    return rejection;
  }

  /**
   * CT-1872 1b: when a commit's optimistic writes are dropped, every
   * in-flight commit whose pending reads name that localSeq is provably
   * doomed — the dropped commit will never gain a commit row in the
   * per-session commit table, so the server would reject each dependant with
   * "pending dependency not resolved" only after a full round trip (a window
   * of up to 30s+ per commit). Fabricate that rejection locally instead.
   *
   * Commits with no pending reads never enter `#inFlightCommits`, so
   * zero-read mergeable/blind commits are structurally exempt — they are
   * DESIGNED to survive a parent drop (the server materializes their spine
   * via createMissing). Resolving the promises here queues the victims'
   * continuations on later microtasks; each victim snapshots its own revert
   * Differential before its own drop, so the scan itself never re-enters.
   * Given `dropped`, only a commit with a pending read of that localSeq which
   * `dropped` accepts is rejected: one that read a document whose layer the
   * dropped commit lost, rather than one it kept. A read dependent
   * (`sealReads()`) is marked rejected on the same terms.
   */
  #cascadeDroppedDependency(
    droppedLocalSeq: number,
    dropped?: (read: { id: string; scope?: CellScope }) => boolean,
  ): void {
    const readDropped = (
      reads: readonly {
        id: string;
        scope?: CellScope;
        localSeq: number | number[];
      }[],
    ) =>
      reads.some((read) =>
        [read.localSeq].flat().includes(droppedLocalSeq) &&
        (dropped?.(read) ?? true)
      );
    for (const dependent of this.#readDependents) {
      if (readDropped(dependent.reads)) {
        dependent.rejected = true;
        this.#readDependents.delete(dependent);
      }
    }
    for (const entry of [...this.#inFlightCommits.values()]) {
      if (
        entry.settled ||
        entry.localRejectionValue !== undefined ||
        !entry.dependencies.has(droppedLocalSeq) ||
        (dropped !== undefined && !readDropped(entry.commit.reads.pending))
      ) {
        continue;
      }
      this.#rejectInFlightCommitLocally(
        entry,
        this.#makeCascadeRejection(entry, droppedLocalSeq),
      );
      logger.debug("commit-cascade-rejected", () => [
        `commit locally rejected: pending dependency localSeq=${droppedLocalSeq} was dropped`,
        { localSeq: entry.localSeq, operations: entry.operations.length },
      ]);
    }
  }

  #attachProviderReadyToRetry(
    rejection: StorageTransactionRejected,
    localSeq: number,
  ): void {
    if (rejection.name !== "ConflictError") {
      return;
    }
    const readyToRetry = rejection.readyToRetry;
    if (readyToRetry === undefined) {
      return;
    }
    rejection.readyToRetry = async () => {
      await readyToRetry();
      await this.#waitForCaughtUpLocalSeq(localSeq);
    };
  }

  /**
   * Waits out the read repair a server conflict names, so that a retry of
   * the rejected commit starts from the repaired base.
   */
  async #waitForConflictReadRepair(
    rejection: StorageTransactionRejected,
  ): Promise<void> {
    if (rejection.name !== "ConflictError") {
      return;
    }
    const readyToRetry = rejection.readyToRetry;
    if (readyToRetry === undefined) {
      return;
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timedOut = new Promise<void>((resolve) => {
      timer = setTimeout(() => {
        logger.warn(
          "conflict-read-repair-timeout",
          "caught-up sync not received within timeout; surfacing conflict",
        );
        resolve();
      }, CONFLICT_READ_REPAIR_TIMEOUT_MS);
    });
    try {
      await Promise.race([readyToRetry(), timedOut]);
    } catch (error) {
      logger.warn(
        "conflict-read-repair",
        "readyToRetry rejected while preserving original conflict result",
        error,
      );
    } finally {
      if (timer !== undefined) {
        clearTimeout(timer);
      }
    }
  }

  /**
   * Helper for `#finalizeRejection()`, which loads the store's copy of each
   * document a refused pushed commit touched that this replica holds no
   * confirmed revision of, so that dropping the commit's layer reveals that
   * copy rather than an absence. The read repair a conflict names reaches
   * the documents the session watches, and a document the commit itself
   * created is watched by nothing: the store may hold it all the same,
   * written by another session, and a refusal for a pending dependency names
   * no document at all. The load also stands a watch for each document, so a
   * later write of it reaches this replica. A document the store holds
   * nothing for stays absent. A failed load is logged and leaves the drop to
   * proceed: the retry's commit decides what the absence was worth.
   *
   * With a store read-through installed, the documents are read from the
   * store here rather than through `pull()`: the commit's own pending layer
   * gives each a record already, and the ordinary store pull leaves a held
   * record to the feed's refresh, which covers only commits admitted after
   * the record appeared.
   */
  async #loadAbsentTouched(
    rejection: StorageTransactionRejected,
    touched: readonly LocalDocAddress[],
  ): Promise<void> {
    if (rejection.name !== "ConflictError") {
      return;
    }
    const entries: [WatchAddress, undefined][] = [];
    const keys = new Set<string>();
    for (const address of touched) {
      const key = this.#docKeyOf(address);
      if (keys.has(key) || (this.#docs.get(key)?.confirmed.seq ?? 0) > 0) {
        continue;
      }
      keys.add(key);
      entries.push([{
        id: address.id,
        type: DOCUMENT_MIME,
        scope: address.scope,
        ...(address.scopeKey !== undefined
          ? { scopeKey: address.scopeKey }
          : {}),
      }, undefined]);
    }
    if (entries.length === 0) {
      return;
    }
    // A failure of either arm, thrown or returned, must not escape: the drop
    // that follows is what settles the refused commit. One document's
    // failing read costs that document alone; the others read are
    // integrated.
    let failure: unknown;
    try {
      const read = this.#storeReadThrough();
      if (read === undefined) {
        failure = (await this.pull(entries)).error;
      } else {
        const upserts: SessionSyncUpsert[] = [];
        for (const [address] of entries) {
          const instance = this.instanceKey(
            address.scope,
            undefined,
            address.scopeKey,
          );
          if (!isScopeKey(instance)) continue;
          try {
            const upsert = read({ id: address.id, scopeKey: instance });
            if (upsert !== undefined) upserts.push(upsert);
          } catch (error) {
            failure ??= error;
          }
        }
        if (upserts.length > 0) this.#integrateReadThrough(upserts, "pull");
      }
    } catch (error) {
      failure = error;
    }
    if (failure !== undefined) {
      logger.warn("conflict-read-repair-load", () => [
        "the store's copies of the documents a refused commit created " +
        "could not be loaded; the drop reverts them to absent",
        failure,
      ]);
    }
  }

  /**
   * What this replica holds, stated for a reconnect (the wire
   * `SessionHolding`; 04-protocol.md §4.1.2): every watched document at
   * the seq of the last frame this replica ABSORBED for it, a tombstone
   * marked as such, on the branch the frame named. The server takes the
   * list as the delivery diff base in place of its own memory of the
   * session, so a document absent here — never absorbed, quarantined, or
   * wiped with a replaced replica — is delivered again, and one present
   * stays elided. Delivered state only, never `record.confirmed`: a local
   * promotion advances the confirmed seq with a value the server never
   * sent, and claiming that seq would elide the authoritative snapshot
   * (INV-14's over-declare direction). An own write the server elided as
   * this session's echo therefore declares the older delivered seq and is
   * re-delivered — redundant, never a gap. A document delivered under an
   * explicit foreign instance key (lease-holder frames) is left unstated
   * — the wire declares instances by scope name — so it is re-delivered
   * rather than wrongly claimed for the session's own instance.
   */
  holdings(): SessionHolding[] {
    const holdings: SessionHolding[] = [];
    for (const delivered of this.#delivered.values()) {
      if (delivered.scopeKey !== undefined) continue;
      if (delivered.seq <= 0) continue;
      holdings.push({
        id: delivered.id,
        ...(delivered.scope !== undefined ? { scope: delivered.scope } : {}),
        ...(delivered.branch === DEFAULT_BRANCH
          ? {}
          : { branch: delivered.branch }),
        seq: delivered.seq,
        ...(delivered.deleted ? { deleted: true } : {}),
      });
    }
    return holdings;
  }

  #record(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
    explicit?: ScopeKey,
  ): DocumentRecord {
    const key = docKey(id, this.instanceKey(scope, identity, explicit));
    let record = this.#docs.get(key);
    if (!record) {
      record = {
        confirmed: confirmedVersion(0, undefined),
        pending: [],
        materialized: undefined,
      };
      this.#docs.set(key, record);
    }
    return record;
  }

  #applyPending(
    operation: NativeCommitOperation,
    localSeq: number,
    reads: ReadonlyMap<string, readonly WireRead[]>,
    identity?: ScopeKeyIdentity,
  ): void {
    const { id, scope, ...pending } = operation;
    const record = this.#record(id, scope, identity);
    const documentReads = reads.get(readDocumentKey(id, scope)) ?? [];
    const intended = intendedSplicePaths(operation, documentReads);
    const read = documentReads.length > 0;
    record.pending.push(
      pendingVersion(
        localSeq,
        // A `set` layer's value is the transaction's working root, mutable
        // where the transaction thawed it. The layer is materialized every
        // time the document's confirmed version moves beneath it, and each
        // materialization of a mutable value is a clone of the whole
        // document; frozen once here, the value is handed back by identity
        // for as long as the layer stands.
        pending.op === "set"
          ? {
            ...pending,
            value: cloneIfNecessary(pending.value) as EntityDocument,
          }
          : pending.op === "patch" && intended !== undefined
          ? { ...pending, intended }
          : pending,
        record.confirmed.seq,
        read,
      ),
    );
  }

  /**
   * Settles an accept verdict. An accept's promotion waits for marker coverage.
   * Immediate application remains for a marker already observed before this
   * replica begins settlement and for servers that predate per-verdict markers
   * (`verdictCatchUpMarkers` absent: an older server stamps markers only for
   * conflicts, so parking would hang).
   *
   * _Pushed_ (socket) commits only: sealed commits — engine-plane commits by
   * the co-hosted executor — settle through `#settleSealedCommit()`, which
   * confirms immediately (no marker is ever staged for an engine-plane commit,
   * so parking them would wedge permanently).
   */
  #settleAccept(
    localSeq: number,
    operations: NativeCommitOperation[],
    applied: AppliedCommit,
    wireOperations: ClientCommit["operations"],
    resolveAtVerdict = false,
    source?: IStorageTransaction,
  ): Promise<void> {
    // The retirement floor's ack record (speculation.md §4): known at
    // VERDICT time, before any parking — a parked promotion changes when
    // the value becomes visible, not that the origin acked.
    this.#ackedSeqsByLocalSeq.set(localSeq, applied.seq);
    // The same seq, on the transaction that produced the commit: its caller
    // can name the commit after the bounded record above has forgotten it.
    if (source !== undefined) {
      recordCommitSeq(source, this.#space, applied.seq);
      recordCommitElisions(
        source,
        this.#space,
        wireOperations,
        applied.elidedOpIndexes,
        source.scopeKeyIdentity ?? this.#scopeKeyIdentity(),
      );
    }
    if (
      this.#ackedSeqsByLocalSeq.size > SpaceReplica.#MAX_RETAINED_ACK_SEQS
    ) {
      const oldest = this.#ackedSeqsByLocalSeq.keys().next();
      if (!oldest.done) this.#ackedSeqsByLocalSeq.delete(oldest.value);
    }
    // The input barrier's own-echo race repair (Phase 2 revisit (a)):
    // the frame can OUTRUN this verdict handler on the same socket, so
    // an own-echo upsert may have been mis-recorded as shadowed foreign
    // novelty before the ack above existed. A shadow whose seq IS this
    // accept's seq on a doc this accept wrote is that mis-record — no
    // foreign commit can share the seq — so lift EXACTLY that seq (the
    // set structure keeps genuine foreign shadows recorded around the
    // echo intact — r3739139487), or a quiet serving loop would clamp
    // W forever against its own echo.
    for (const operation of operations) {
      const key = this.#docKeyOf(operation);
      const seqs = this.#shadowedForeignSeqs.get(key);
      if (seqs !== undefined && seqs.delete(applied.seq) && seqs.size === 0) {
        this.#shadowedForeignSeqs.delete(key);
      }
    }
    // The retirement wake for origin accepts (speculation.md §4;
    // leg-C 2026-08-13): a sweep that ran while this verdict was in
    // flight skipped its entries as blocked (unacked layer below), and
    // the covering watermark event has already passed — without this
    // wake a then-quiet space strands them forever. Rejected origins
    // reach the overlay through the dependency cascade; ACCEPTS need
    // this explicit signal. Guarded: an observer throw must not abort
    // accept settlement (same containment posture as notifySinks).
    if (this.speculationAckObserver !== undefined) {
      try {
        this.speculationAckObserver();
      } catch (error) {
        logger.error("speculation-ack-observer-error", () => [
          "speculationAckObserver threw during accept settlement",
          error,
        ]);
      }
    }
    // Parking requires a live marker channel: a server that stages
    // per-verdict markers AND an active sync consumer to deliver them. With
    // no subscribed watch view, no frames arrive at all — there is no
    // novelty stream to order the promotion against, and verdict-time
    // extrapolation is exactly as current as this replica can be.
    const parkable =
      this.#sessionClient?.serverFlags?.verdictCatchUpMarkers === true &&
      this.#subscribedWatchView !== null;
    // Scheduler observation batches carry no operations or view consequences.
    // Codec operations carry a wire operation without a native overlay; their
    // materialized value still arrives through the covering frame.
    //
    // The already-caught-up check is NOT wire-reordering tolerance: since
    // the per-space publication lock (#5529) the marker frame always
    // FOLLOWS its verdict on the socket. It survives for intra-client
    // interleaving — the transact awaiter resumes several microtask hops
    // after its response resolves (request()'s internal awaits), and the
    // marker frame's processing can integrate in that gap — so by the time
    // this runs, the marker may already cover this commit and parking
    // would wait on a frame that has already been consumed.
    if (
      !parkable || (operations.length === 0 && wireOperations.length === 0) ||
      this.#caughtUpLocalSeq >= localSeq
    ) {
      // A pushed transact accept: the session admission class, authored.
      this.#confirmPending(localSeq, operations, applied, "authored");
      return Promise.resolve();
    }
    const settled = Promise.withResolvers<void>();
    this.#parkedAccepts.set(localSeq, { operations, applied, settled });
    // synced() holds on the parked application, not just the verdict: its
    // contract is "storage fully settled", which under parking includes the
    // fan-out of this replica's own accepted writes (CT-1950). The push
    // promise resolves at the verdict, so the barrier needs its own hold.
    // Native verdict mode disables this hold for controlled-staleness
    // callers. Transaction receipts still drain coverage in settlement;
    // observing their verdict selects the earlier outcome independently.
    if (!resolveAtVerdict) {
      const hold: Promise<Result<Unit, StorageTransactionRejected>> = settled
        .promise.then(() => ({ ok: {} }));
      this.#commitPromises.add(hold);
      hold.then(() => this.#commitPromises.delete(hold));
    }
    return settled.promise;
  }

  /**
   * Applies everything parked immediately, for when the marker channel died
   * (the subscribed view closed), so promotions never wait on frames that can
   * no longer arrive.
   */
  #applyParkedAcceptsNow(): void {
    if (this.#parkedAccepts.size === 0) {
      return;
    }
    const due = [...this.#parkedAccepts.keys()].sort((left, right) =>
      left - right
    );
    for (const parked of due) {
      const entry = this.#parkedAccepts.get(parked)!;
      this.#parkedAccepts.delete(parked);
      // Parked accepts are pushed transact accepts: authored.
      this.#confirmPending(parked, entry.operations, entry.applied, "authored");
      entry.settled.resolve();
    }
  }

  #confirmPending(
    localSeq: number,
    operations: NativeCommitOperation[],
    applied: AppliedCommit,
    // The commit class the promoted cover records (speculation.md §4's
    // arrival-witness predicate): every promotion here is of a commit
    // THIS replica issued, so its admission class is knowable locally —
    // `authored` for a pushed transact accept, `derived` for a sealed
    // wave commit (settleSealedCommit's arm on a serving runtime).
    coverClass: CommitClass,
    // The identity the operations were sealed under (F1a's sealed-commit
    // confirm; a pushed commit's is the replica's own).
    identity?: ScopeKeyIdentity,
  ): void {
    // The accept is being applied (immediately at verdict, or promoted
    // off the parked set): release any read-barrier waiter (whenApplied).
    this.#resolveAppliedWaiter(localSeq);
    const keys = new Map(
      this.#touchedOf(operations, identity).map((touched) => [
        this.#docKeyOf(touched),
        touched,
      ]),
    );
    // The settle input barrier's SHADOW FLIP (Phase 2 revisit (a), flag
    // ON only): when confirmed advanced PAST this accept while it was
    // pending — foreign novelty integrated under the own overlay — the
    // removal below makes the foreign value visible where the overlay
    // was, and NO other path notifies (`#applySessionSync()`'s differential
    // ran while the overlay still masked the change). Fire the ordinary
    // change notification for exactly the shadowed docs, so scheduler
    // dirtiness registers BEFORE `unappliedForeignSeqFloor` lifts and
    // the serving loop's next wave derives over the foreign value.
    // Flag-gated: the OFF arm keeps today's silent flip byte-for-byte
    // (the residual is self-healing there and the timing delta is not a
    // recorded acceptance — see the Phase-2 PR's Flags).
    const shadowTouched = getServerExecutionConfig()
      ? [...keys.entries()]
        .filter(([key]) => this.#shadowedForeignSeqs.has(key))
        .map(([, address]) => address)
      : [];
    // A splice shown as the array its writer computed (`displayedPatches`)
    // promotes as the store applied it, which over a moved array is a
    // different value, so its promotion can change the view where no other
    // promotion does. A frame that snapshots the document carries the
    // change in its own notification (`#frameTouchedKeys`); a promotion of
    // any other document — at the verdict, by a marker-only frame, or by a
    // frame whose entries do not include it — notifies here, over the same
    // docs as the shadow flip's.
    const spliceTouched = [...keys.entries()].filter((
      [key, { id, scope, scopeKey }],
    ) =>
      this.#frameTouchedKeys?.has(key) !== true &&
      !shadowTouched.some((address) => this.#docKeyOf(address) === key) &&
      this.#record(id, scope, undefined, scopeKey).pending.some((entry) =>
        entry.localSeq === localSeq && entry.op === "patch" &&
        entry.accepted !== true &&
        entry.patches.some((patch) => patch.op === "splice")
      )
    ).map(([, address]) => address);
    const flipTouched = [...shadowTouched, ...spliceTouched];
    const shouldNotifyShadowSubscribers = flipTouched.length > 0 &&
      this.#hasNotificationSubscribers();
    const shouldNotifyShadowSinks = flipTouched.length > 0 &&
      this.#hasSinkSubscribers(flipTouched);
    const shadowBefore = shouldNotifyShadowSubscribers
      ? Differential.checkout(
        this,
        flipTouched.map(({ id, scope, scopeKey }) =>
          snapshotState(this, id, scope, scopeKey)
        ),
        this.#scopeKeyIdentity(),
      )
      : undefined;
    // Each operation's document, in the wire commit's order: an elision
    // report names operations by that index.
    const operationKeys = this.#touchedOf(
      operations.filter((operation) =>
        !this.#isLocalSessionDocument(operation, identity)
      ),
      identity,
    ).map((
      address,
    ) => this.#docKeyOf(address));
    for (const [key, { id, scope, scopeKey }] of keys.entries()) {
      const local = this.#isLocalSessionDocument({ scope, scopeKey }, identity);
      const acceptedSeq = local ? localSeq : applied.seq;
      const record = this.#record(id, scope, undefined, scopeKey);
      const pendingIndexes = record.pending.flatMap((entry, index) =>
        entry.localSeq === localSeq ? [index] : []
      );
      if (pendingIndexes.length === 0) {
        logger.warn?.(
          `confirmPending: no pending entry for localSeq=${localSeq} on ${id}`,
        );
        continue;
      }
      const firstPendingIndex = pendingIndexes[0]!;
      const lastPendingIndex = pendingIndexes[pendingIndexes.length - 1]!;
      // An accept that elided every operation on this document wrote
      // nothing. Where the commit read the document, that is because the
      // store already held the document this layer's transaction computed:
      // the identity proof was made against the view the layer's `value`
      // was computed from (03-commit-model.md §3.6.1). So the layer
      // promotes to that document rather than by replaying its ops over
      // whatever confirmed value the frames have delivered so far — a replay
      // is exact only over the base the ops were diffed from, and a splice
      // over any other base lands its elements a second time. The document a
      // frame has delivered at or after the commit's seq is newer still, and
      // stands. A layer the commit read nothing for was proved against the
      // stored document alone, which shows only that its ops leave that
      // document unchanged; its `value` is not the stored document, and the
      // layer promotes below by replaying its ops, as any accept does.
      //
      // A `patch` layer's `value` is its transaction's working root, mutable
      // where the transaction thawed it, so the confirmed document is a frozen
      // copy of it: a transaction loads the confirmed document by identity,
      // and one that writes over a mutable root changes it in place, leaving
      // no difference from what it loaded to commit.
      const elidedHere = !local && applied.elidedOpIndexes !== undefined &&
        operationKeys.every((operationKey, index) =>
          operationKey !== key || applied.elidedOpIndexes!.includes(index)
        );
      const computed = record.pending[lastPendingIndex]!;
      if (elidedHere && computed.read === true) {
        if (computed.op !== "delete" && record.confirmed.seq < acceptedSeq) {
          record.confirmed = confirmedVersion(
            acceptedSeq,
            cloneIfNecessary(computed.value) as EntityDocument,
            coverClass,
          );
          // The identity proof made against the commit's read shows the
          // whole stored document is `computed.value`, whether the layer
          // set the document or patched it.
          record.confirmed.acceptedWhole = true;
        }
        record.pending = record.pending.filter((entry) =>
          entry.localSeq !== localSeq
        );
        record.materialized = undefined;
        continue;
      }
      // The verdict is in: a splice shown as the array its writer computed
      // (`displayedPatches`) promotes as the store applied it, which over a
      // moved array is a different value, so the layers are marked accepted
      // and the view materialized over them is rebuilt from the first layer
      // whose accepted replay differs from what the view showed. Over an
      // array nothing moved, that is none of them, and the view stands.
      if (
        pendingIndexes.some((index) => {
          const entry = record.pending[index]!;
          return entry.op === "patch" &&
            entry.patches.some((patch) => patch.op === "splice");
        })
      ) {
        record.pending = record.pending.map((entry) =>
          entry.localSeq === localSeq && entry.op === "patch"
            ? { ...entry, accepted: true }
            : entry
        );
        revalidateMaterializedPrefixes(
          record,
          { space: this.#space, id, scope },
          firstPendingIndex,
          lastPendingIndex,
        );
      }
      const pending = record.pending[lastPendingIndex]!;
      const previousConfirmed = record.confirmed;
      let promoted: ConfirmedVersion | undefined;
      let reusedSuffix: PendingMaterializedPrefix[] | undefined;

      const previousWave = record.confirmed.seq === acceptedSeq
        ? previousConfirmed.localWavePromotion
        : undefined;
      if (
        coverClass === "derived" &&
        (record.confirmed.seq < acceptedSeq || previousWave !== undefined)
      ) {
        // One wave can accept several local contributions to this document.
        // Their shared seq covers all of them only after each has promoted.
        const base = previousWave ? previousWave.base : previousConfirmed.value;
        const entries = [
          ...(previousWave?.entries ?? []),
          ...pendingIndexes.map((index) => record.pending[index]),
        ].sort((left, right) => left.localSeq - right.localSeq);
        let value = base;
        for (const entry of entries) {
          value = applyPendingVersion(value, entry, {
            space: this.#space,
            id,
            scope,
          });
        }
        promoted = confirmedVersion(acceptedSeq, value, coverClass);
        const lastApplied = entries.at(-1)!.localSeq;
        const earlierPending = record.pending.some((entry) =>
          entry.localSeq !== localSeq && entry.localSeq < lastApplied
        );
        promoted.localWavePromotion = earlierPending
          ? { base, entries }
          : { base: value, entries: [] };
      } else if (record.confirmed.seq < acceptedSeq) {
        if (firstPendingIndex === 0) {
          const prefix = materializedVersionThroughPending(
            record,
            { space: this.#space, id, scope },
            lastPendingIndex + 1,
          );
          const cache = ensurePendingMaterializationCache(record);
          promoted = confirmedVersion(
            acceptedSeq,
            prefix.value,
            coverClass,
          );
          promoted.transactionValue = prefix.transactionValue;
          if (cache.confirmed === previousConfirmed) {
            reusedSuffix = cache.prefixes.slice(lastPendingIndex + 1);
          }
        } else {
          promoted = confirmedVersion(
            acceptedSeq,
            applyPendingVersion(record.confirmed.value, pending, {
              space: this.#space,
              id,
              scope,
            }),
            coverClass,
          );
        }
      }

      record.pending = record.pending.filter((entry) =>
        entry.localSeq !== localSeq
      );

      if (promoted) {
        // A blind patch can merge with content this replica has never read.
        // A whole replacement or deletion establishes the complete result.
        if (!local && (pending.op === "set" || pending.op === "delete")) {
          promoted.acceptedWhole = true;
        }
        record.confirmed = promoted;
        record.materialized = reusedSuffix && reusedSuffix.length > 0
          ? {
            confirmed: promoted,
            prefixes: reusedSuffix,
          }
          : undefined;
        continue;
      }

      dropMaterializedSuffix(record, firstPendingIndex);
    }

    // The shadow-flip notification (see the checkout above): compare the
    // post-removal view and notify exactly the docs whose foreign value
    // just became visible. Same pattern as `#applySessionSync()`'s integrate
    // notification.
    if (shadowBefore !== undefined) {
      const changes = shadowBefore.compare(this);
      if ([...changes].length > 0) {
        this.#subscription.next({
          type: "integrate",
          space: this.#space,
          changes,
        } as StorageNotification);
        if (shouldNotifyShadowSinks) {
          this.#notifySinks(changes);
        }
      }
    } else if (shouldNotifyShadowSinks) {
      this.#notifySinksForIds(flipTouched);
    }
    // The wake (see the field doc): fired on the flip regardless of
    // notification subscribers AND regardless of a value diff — an
    // echo-equal flip still lifts `unappliedForeignSeqFloor`, which is
    // the state the serving loop's clamped wait is parked on. Guarded:
    // the observer is externally installed (SpaceServer), and a throw
    // here would abort the caller's settlement loop over parked
    // accepts mid-batch — some confirmed, others already deleted from
    // the parked set with unresolved whenApplied waiters (same
    // containment posture as notifySinksForIds' per-subscriber guard).
    if (shadowTouched.length > 0) {
      try {
        this.shadowFlipObserver?.();
      } catch (error) {
        logger.error("shadow-flip-observer-error", () => [
          "shadowFlipObserver threw during promotion",
          error,
        ]);
      }
    }
  }

  /**
   * Removes the pending layers of the commit at `localSeq`, or only those
   * of them in `only`.
   */
  #dropPending(localSeq: number, only?: ReadonlySet<PendingVersion>): void {
    // A drop can LIFT the shadow floor without a promotion (review
    // thread r3739416417): a rejected/rolled-back own write emptying a
    // shadowed doc's pending set makes the foreign value visible and
    // prunes the floor lazily — but only confirmPending fired the
    // serving loop's wake, so a quiet clamped space stayed asleep
    // until the input-wait timeout. Fire the same flag-gated wake when
    // the drop empties a shadowed doc's pending set.
    let shadowLifted = false;
    const drops = (entry: PendingVersion) =>
      entry.localSeq === localSeq && (only === undefined || only.has(entry));
    for (const [key, record] of this.#docs.entries()) {
      const firstPendingIndex = record.pending.findIndex(drops);
      if (firstPendingIndex === -1) {
        continue;
      }
      record.pending = record.pending.filter((entry) => !drops(entry));
      dropMaterializedSuffix(record, firstPendingIndex);
      const promotion = record.confirmed.localWavePromotion;
      const lastApplied = promotion?.entries.at(-1)?.localSeq;
      if (
        promotion && lastApplied !== undefined &&
        !record.pending.some((entry) => entry.localSeq < lastApplied)
      ) {
        record.confirmed.localWavePromotion = {
          base: record.confirmed.value,
          entries: [],
        };
      }
      if (
        record.pending.length === 0 && this.#shadowedForeignSeqs.has(key)
      ) {
        shadowLifted = true;
      }
    }
    if (shadowLifted && getServerExecutionConfig()) {
      try {
        this.shadowFlipObserver?.();
      } catch (error) {
        logger.error("shadow-flip-observer-error", () => [
          "shadowFlipObserver threw during a pending drop",
          error,
        ]);
      }
    }
  }

  #visibleVersion(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
    explicit?: ScopeKey,
  ): {
    record: DocumentRecord;
    version: MaterializedVersion;
  } | undefined {
    const record = this.#docs.get(
      docKey(id, this.instanceKey(scope, identity, explicit)),
    );
    if (!record) {
      return undefined;
    }
    record.readInPass = this.#releasePasses;
    return {
      record,
      version: materializedVersionThroughPending(record, {
        space: this.#space,
        id,
        scope,
      }),
    };
  }

  /**
   * Helper for the read entry points, which serves an instance this
   * replica holds no record for from the store read-through, when one is
   * installed. A record already present — confirmed content or a pending
   * own write — is left as it is, and so is an absence the store reported
   * earlier: `integrateStoreWrites()` is what moves either. A scope the
   * identity cannot resolve keys by name, which no store address
   * matches, so it is not served here either.
   *
   * The read is integrated as a `pull`, as `#pullFromStore()` integrates
   * one: it is the replica's first load of the document, and nothing wrote
   * it. A subscriber that follows writes, as the indexed-collection
   * maintainer does, tells the two apart by that.
   */
  #readThroughOnMiss(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
    explicit?: ScopeKey,
  ): void {
    if (this.#frameApplyDepth > 0) return;
    const read = this.#storeReadThrough();
    if (read === undefined) return;
    const instance = this.instanceKey(scope, identity, explicit);
    if (!isScopeKey(instance)) return;
    const key = docKey(id, instance);
    if (this.#docs.has(key) || this.#storeAbsences.has(key)) return;
    const upsert = read({ id, scopeKey: instance });
    if (upsert === undefined) return;
    this.#integrateReadThrough([upsert], "pull");
  }

  /**
   * Helper for `pull()`, which reads every root this replica does not
   * hold from the store read-through and integrates the results as one
   * `pull` frame, the notification a first load owes its subscribers. A
   * root already held, or read absent earlier, is not read again: the
   * feed's refresh (`integrateStoreWrites()`) is what moves a held
   * record, the way a session's watch moves a covered selector, and a
   * re-sync of one is answered from the replica.
   */
  #pullFromStore(
    read: StoreReadThrough,
    entries: [WatchAddress, SchemaPathSelector | undefined][],
  ): void {
    const upserts: SessionSyncUpsert[] = [];
    for (const [address] of entries) {
      const id = address.id as URI;
      // A scope the identity cannot resolve keys by its name, which names
      // no store row: the store would read the name as the space scope and
      // hand back the wrong document, so such an entry is not read.
      const instance = this.instanceKey(
        address.scope,
        undefined,
        address.scopeKey,
      );
      if (!isScopeKey(instance)) continue;
      const key = docKey(id, instance);
      if (this.#docs.has(key) || this.#storeAbsences.has(key)) continue;
      const upsert = read({ id, scopeKey: instance });
      if (upsert !== undefined) upserts.push(upsert);
    }
    if (upserts.length === 0) return;
    this.#integrateReadThrough(upserts, "pull");
  }

  /**
   * Helper for the read-through paths, which integrates store reads as an
   * inbound frame through the ordinary session-sync apply step, so the
   * confirmed records, the delivered set, the shadow bookkeeping, and the
   * change notifications all take exactly the shape a pushed frame gives
   * them. An address the store holds nothing at — a `deleted` entry at
   * seq 0, which no session frame ever carries — is kept out of the
   * frame and remembered in `#storeAbsences` instead; a document read
   * present clears that memory. A read at the seq of the last delivery
   * this replica absorbed for the instance is kept out of the frame too:
   * the content under a delivered seq cannot differ, so integrating it
   * again would only re-validate and re-notify what the replica holds.
   * The confirmed seq is not that judge: a commit of the replica's own
   * write promotes its record to the commit's seq with the value it
   * materialized locally, and the store's document at that seq may hold
   * more — content the engine merged in beside a mergeable write — so
   * the first read at a seq no delivery has reached integrates.
   */
  #integrateReadThrough(
    upserts: SessionSyncUpsert[],
    type: "pull" | "integrate",
  ): void {
    // Whether a read moves the replica at all; the absence memory is kept
    // as a side effect.
    const moves = (upsert: SessionSyncUpsert): boolean => {
      const key = docKey(
        upsert.id as URI,
        this.instanceKey(upsert.scope, undefined, upsert.scopeKey),
      );
      if (upsert.deleted === true && upsert.seq === 0) {
        this.#storeAbsences.add(key);
        return false;
      }
      this.#storeAbsences.delete(key);
      const delivered = this.#delivered.get(key);
      return delivered === undefined || delivered.seq !== upsert.seq ||
        delivered.deleted !== (upsert.deleted === true);
    };
    const roots = upserts.filter(moves);
    if (roots.length === 0) return;
    const read = this.#storeReadThrough();
    const frame = read === undefined
      ? roots
      : this.#withSchemaDependencies(read, roots).filter(moves);
    const seqs = frame.map((upsert) => upsert.seq);
    this.#applySessionSync({
      type: "sync",
      fromSeq: minOf(seqs),
      toSeq: maxOf(seqs),
      upserts: frame,
      removes: [],
    }, type);
  }

  /**
   * Helper for `#integrateReadThrough()`, which completes a frame of store
   * reads with the schema documents they reference: every `cid:` hash in a
   * document's link positions and in its `schema` metadata member, and in
   * a schema document's own refs, that this replica does not already hold
   * verified is read from the store and added to the frame, to a fixpoint.
   * The delivery guarantee the frame validator enforces is that a
   * document's refs resolve within the delivered set; a session's server
   * walks those references for it, and this is the same chase for a frame
   * read directly. A malformed metadata member names nothing here; the
   * validator quarantines the document for it.
   */
  #withSchemaDependencies(
    read: StoreReadThrough,
    upserts: SessionSyncUpsert[],
  ): SessionSyncUpsert[] {
    const frame = [...upserts];
    const inFrame = new Set(frame.map((upsert) => upsert.id));
    // The hashes a document in the frame obliges it to hold: the
    // document's `schema` metadata member and, for a schema document, its
    // own refs, or otherwise its link positions. Verification is the
    // validator's, not this chase's: a schema-shaped document's refs are
    // followed whether or not it is the document its id names, as its
    // arrival will be judged.
    const obligationsOf = (upsert: SessionSyncUpsert): Set<string> => {
      const hashes = new Set<string>();
      if (upsert.deleted === true || !isObjectNotArray(upsert.doc)) {
        return hashes;
      }
      const metadata = classifySchemaMeta(upsert.doc);
      if (metadata.kind === "malformed") return hashes;
      for (const hash of schemaMetaRefHashes(metadata)) hashes.add(hash);
      if (upsert.id.startsWith("cid:")) {
        const value = (upsert.doc as { value?: unknown }).value;
        if (isSubschema(value)) {
          for (const hash of collectExternalSchemaRefHashes(value)) {
            hashes.add(hash);
          }
        }
      } else {
        for (const hash of linkSchemaRefHashes(upsert.doc as FabricValue)) {
          hashes.add(hash);
        }
      }
      return hashes;
    };
    const roots = new Set<string>();
    for (const upsert of upserts) {
      for (const hash of obligationsOf(upsert)) roots.add(hash);
    }
    walkSchemaDocumentClosure({
      roots,
      load: (hash, walk) => {
        const id = `cid:${hash}` as URI;
        if (inFrame.has(id) || this.isContentAddressedDocPersisted(hash)) {
          return { kind: "settled" };
        }
        inFrame.add(id);
        const dependency = read({ id, scopeKey: "space" as ScopeKey });
        if (dependency === undefined) return undefined;
        frame.push(dependency);
        for (const next of obligationsOf(dependency)) walk.follow(next);
        return { kind: "settled" };
      },
    });
    return frame;
  }

  #getState(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
    explicit?: ScopeKey,
  ): Revision<State> | undefined {
    const visible = this.#visibleVersion(id, scope, identity, explicit);
    if (!visible) {
      return undefined;
    }
    const value = transactionValueForVersion(visible.version);
    if (value === undefined) {
      return undefined;
    }
    return {
      the: DOCUMENT_MIME,
      of: id,
      is: value,
      scope: normalizeCellScope(scope),
      // The explicit instance rides the state ONLY when the caller named
      // one, so the differential keys and addresses it per instance; an
      // own-identity read's state is byte-identical to before.
      ...(explicit !== undefined ? { scopeKey: explicit } : {}),
      since: visible.record.confirmed.seq,
    } as Revision<State>;
  }

  #visibleDocument(
    id: URI,
    scope?: CellScope,
    identity?: ScopeKeyIdentity,
  ): EntityDocument | undefined {
    return this.#visibleVersion(id, scope, identity)?.version.value;
  }

  #notifySinks(changes: IMergedChanges): void {
    const touched = new Map<string, LocalDocAddress>();
    for (const change of changes) {
      const id = change.address.id as URI;
      const scope = change.address.scope;
      const scopeKey = change.address.scopeKey;
      touched.set(
        this.#docKeyOf({ id, scope, scopeKey }),
        scopeKey === undefined ? { id, scope } : { id, scope, scopeKey },
      );
    }
    this.#notifySinksForIds(touched.values());
  }

  #notifySinksForIds(
    entries: Iterable<LocalDocAddress>,
  ): void {
    for (const { id, scope, scopeKey } of entries) {
      const current = this.#visibleVersion(id, scope, undefined, scopeKey)
        ?.version.value;
      for (
        const callback
          of this.#sinks.get(this.#docKeyOf({ id, scope, scopeKey })) ??
            []
      ) {
        try {
          callback(current);
        } catch (error) {
          logger.error("sink-error", () => [`storage sink failed: ${error}`]);
        }
      }
    }
  }

  #hasNotificationSubscribers(): boolean {
    const candidate = this.#subscription as IStorageSubscription & {
      hasSubscribers?: () => boolean;
    };
    if (typeof candidate.hasSubscribers === "function") {
      return candidate.hasSubscribers();
    }
    return true;
  }

  #hasSinkSubscribers(
    entries: Iterable<LocalDocAddress>,
  ): boolean {
    if (this.#sinks.size === 0) return false;
    for (const entry of entries) {
      if ((this.#sinks.get(this.#docKeyOf(entry))?.size ?? 0) > 0) {
        return true;
      }
    }
    return false;
  }

  /**
   * Helper for `#memoizedSessionHandle()`, which reports `serverSeq` to
   * `#onServerSeq` when it is newer than the one reported last.
   */
  #reportServerSeq(serverSeq: number): void {
    if (this.#onServerSeq === undefined) return;
    if (!(serverSeq > this.#reportedServerSeq)) return;
    this.#reportedServerSeq = serverSeq;
    this.#onServerSeq(serverSeq);
  }

  #memoizedSessionHandle(): Promise<{
    client: SessionConnection;
    session: MemoryV2Client.SpaceSession;
  }> {
    if (this.#closed) {
      return Promise.reject(new Error("memory replica closed"));
    }
    // The owed session remount, consumed at the memoization point — the one
    // place every read and commit passes through on its way to a session.
    this.#consumeOwedSessionRemount();
    if (this.#sessionHandle === undefined) {
      // Defer the factory call until after #sessionHandle is installed. Session
      // setup can synchronously re-enter provider work (notably home-space ACL
      // bootstrap); calling the factory inline leaves a window where that work
      // starts a second mount with the same explicit session id and revokes the
      // first mount before it can commit.
      const handle = Promise.resolve().then(() => {
        this.#assertActiveRoute();
        return this.#createSession();
      }).then(
        async (resolved) => {
          try {
            this.#assertActiveRoute();
          } catch (error) {
            await resolved.client.close();
            throw error;
          }
          this.#sessionClient = resolved.client;
          this.#sessionSession = resolved.session;
          this.#sessionAdmissionError = undefined;
          this.#lastAuthorizationError = null;
          this.#onAccessChange?.(undefined);
          this.#onSessionAnswered?.();
          this.#cancelServerSeq?.();
          this.#cancelServerSeq = this.#onServerSeq === undefined
            ? undefined
            : resolved.session.subscribeServerSeq((serverSeq) =>
              this.#reportServerSeq(serverSeq)
            );
          // A session opened anew starts at the seq its open answered, which
          // it reports to no observer, so the replica reports it here.
          this.#reportServerSeq(resolved.session.serverSeq);
          this.#cancelTermination?.();
          this.#cancelTermination = resolved.session.subscribeTermination(
            (error) => {
              if (this.#closed || this.#sessionSession !== resolved.session) {
                return;
              }
              const reported = this.sessionError() !== undefined;
              if (
                MemoryV2Client.isPermanentAuthorizationError(error) &&
                !MemoryV2Client.isClientUpdateRequiredError(error)
              ) {
                this.#onAccessChange?.(error);
              }
              if (reported) this.#onSessionError?.(error);
              this.#restoreWatchesAfterAclChange();
            },
          );
          // Session replacement resets the marker epoch: markers for the
          // parked accepts' localSeqs can never arrive from the fresh
          // session, so apply them immediately (the same rule as consumer
          // teardown). Promotion consumes the pending overlays, so the
          // authoritative reinstall sync that follows replaces — never
          // double-applies — their contribution.
          resolved.session.onSessionReplaced = () => {
            this.#publishViewPlans([]);
            this.#applyParkedAcceptsNow();
            // A replaced session rejected its outstanding commits; queued
            // event intents re-submit under fresh localSeqs (the target's
            // eventId dedupe keeps a landed original sound — events.md §5).
            this.#eventAppendQueue?.kick();
            this.#onSessionReplaced?.();
          };
          // A reconnect declares what this replica holds, so the server
          // re-delivers exactly what it lacks (see `holdings`).
          resolved.session.holdingsProvider = () => this.holdings();
          return resolved;
        },
      ).catch((error) => {
        if (this.#sessionHandle === handle) {
          // A connection that never completed a handshake, in every attempt
          // its factory allows, ends the space's session as a denial does:
          // its readers fail with that error instead of waiting for a session
          // nothing is still opening.
          const permanent = error instanceof Error && (
            isPermanentAuthorizationFailure(error) ||
            MemoryV2Client.isClientUpdateRequiredError(error) ||
            MemoryV2Client.isFirstHandshakeFailure(error)
          );
          if (permanent && !this.#closed) {
            this.#sessionAdmissionError = error;
            if (
              isPermanentAuthorizationFailure(error) &&
              !MemoryV2Client.isClientUpdateRequiredError(error)
            ) {
              this.#onAccessChange?.(error);
              this.#onSessionAnswered?.();
            }
            this.#onSessionError?.(error);
          } else {
            this.#sessionHandle = undefined;
          }
        }
        throw error;
      });
      this.#sessionHandle = handle;
    }
    return this.#sessionHandle;
  }
}

const snapshotState = (
  replica: SpaceReplica,
  id: URI,
  scope?: CellScope,
  scopeKey?: ScopeKey,
): State => {
  return replica.get({
    id,
    type: DOCUMENT_MIME,
    path: [],
    scope,
    ...(scopeKey !== undefined ? { scopeKey } : {}),
  }) ??
    ({
      the: DOCUMENT_MIME,
      of: id,
      scope: normalizeCellScope(scope),
      ...(scopeKey !== undefined ? { scopeKey } : {}),
    } as State);
};

const toConnectionError = (error: unknown): IConnectionError =>
  ({
    name: "ConnectionError",
    message: describeFailure(error),
    address: "",
    cause: {
      name: "SystemError",
      message: describeFailure(error),
      code: 500,
    },
  }) as IConnectionError;

/**
 * Returns whether `error` is an `AuthorizationError` the memory server did not
 * mark retriable, which is the denial a retry cannot heal until the access
 * list changes.
 */
const isPermanentAuthorizationFailure = (error: { name: string }): boolean =>
  error.name === "AuthorizationError" &&
  (error as { retriable?: unknown }).retriable !== true;

/**
 * Returns the markers of the memory server's refusal that `error` carries,
 * which every copy of an `AuthorizationError` keeps: `permanentEvidence`,
 * `aclRevision`, and `deleted`, the marker of a deleted space.
 */
const authorizationMarkersOf = (error: object): {
  permanentEvidence?: true;
  aclRevision?: number;
  deleted?: true;
} => {
  const details = error as {
    permanentEvidence?: unknown;
    aclRevision?: unknown;
    deleted?: unknown;
  };
  return {
    ...(details.permanentEvidence === true ? { permanentEvidence: true } : {}),
    ...(typeof details.aclRevision === "number"
      ? { aclRevision: details.aclRevision }
      : {}),
    ...(details.deleted === true ? { deleted: true } : {}),
  };
};

// Preserve a real AuthorizationError (name, message, and the server's markers)
// instead of flattening it to a generic ConnectionError, so a caller can tell an
// authorization denial apart from a transport failure. Everything else remains
// a ConnectionError.
const toPullError = (error: unknown): PullError => {
  if (
    !(error instanceof Error) || error.name !== "AuthorizationError" ||
    MemoryV2Client.isClientUpdateRequiredError(error)
  ) {
    return toConnectionError(error);
  }
  return ({
    name: "AuthorizationError",
    message: error.message,
    ...((error as { retriable?: unknown }).retriable === true
      ? { retriable: true }
      : {}),
    ...authorizationMarkersOf(error),
  }) as unknown as IAuthorizationError;
};

// Rebuild a throwable Error from a stored AuthorizationError result so `synced()`
// rejects with a proper Error instance a caller can match on by name.
const authorizationErrorToThrow = (error: IAuthorizationError): Error =>
  Object.assign(new Error(error.message), {
    name: "AuthorizationError",
    ...authorizationMarkersOf(error),
  });

const toRejectedError = (
  error: unknown,
  commit: ClientCommit,
  space: MemorySpace,
): StorageTransactionRejected => {
  const message = describeFailure(error);
  const name = error instanceof Error
    ? error.name
    : (error as { name?: unknown })?.name;
  if (name === "StorageTransactionInconsistent") {
    return error as IStorageTransactionInconsistent;
  }
  // `error` may be a primitive or null — never throw while normalizing a
  // commit failure, that would mask the real rejection.
  const precondition = (error as { precondition?: unknown })?.precondition;
  if (
    name === "PreconditionFailedError" &&
    (precondition === "origin-committed" || precondition === "receipt-exists")
  ) {
    return {
      name: "PreconditionFailedError",
      message,
      precondition,
    } as IPreconditionFailedError;
  }
  if (
    name === "ConflictError" ||
    message.includes("stale confirmed read") ||
    message.includes("pending dependency")
  ) {
    const retryAfterSeq = (error as { retryAfterSeq?: unknown })?.retryAfterSeq;
    const readyToRetry = (error as { readyToRetry?: unknown })?.readyToRetry;
    // Scoped descriptors cross current protocol boundaries structurally.
    // Message-only errors retain default-scope recovery for every named read.
    const toConflicts = (details: unknown): IConflictError["conflict"][] => {
      const { of, scope, seq } = (details ?? {}) as {
        of?: unknown;
        scope?: unknown;
        seq?: unknown;
      };
      return typeof of === "string"
        ? [{
          space,
          the: DOCUMENT_MIME,
          of: of as Entity,
          ...(isCellScope(scope) ? { scope } : {}),
          ...(typeof seq === "number" ? { seq } : {}),
        }]
        : [];
    };
    const structuredConflicts = (error as { conflicts?: unknown })?.conflicts;
    let conflicts = Array.isArray(structuredConflicts)
      ? structuredConflicts.flatMap(toConflicts)
      : [];
    if (conflicts.length === 0) {
      conflicts = toConflicts((error as { conflict?: unknown })?.conflict);
    }
    if (conflicts.length === 0) {
      conflicts = toConflicts(error);
    }
    if (conflicts.length === 0) {
      conflicts = Array.from(
        message.matchAll(/stale confirmed read: (\S+) at seq/g),
        (match) => toConflicts({ of: match[1] })[0],
      );
    }
    const firstOperation = commit.operations?.[0];
    const firstOperationId = firstOperation && "id" in firstOperation
      ? firstOperation.id
      : undefined;
    const rejected: IConflictError = {
      name: "ConflictError",
      message,
      transaction: commit,
      // The singular descriptor remains the first conflict for consumers of
      // the legacy interface. `the` remains a placeholder.
      conflict: conflicts[0] ?? {
        space,
        the: DOCUMENT_MIME,
        of: (firstOperationId ?? "of:unknown") as Entity,
      },
      ...(conflicts.length > 0 ? { conflicts } : {}),
    };
    // retryAfterSeq is carried for diagnostics; retry gating is by caughtUpLocalSeq
    // (readyToRetry), and downstream only uses retryAfterSeq's presence to mark
    // the conflict retryable.
    if (typeof retryAfterSeq === "number") {
      rejected.retryAfterSeq = retryAfterSeq;
    }
    if (typeof readyToRetry === "function") {
      rejected.readyToRetry = () => Promise.resolve(readyToRetry.call(error));
    }
    return rejected;
  }

  // Preserve the wire name the server chose instead of collapsing it into a
  // generic TransactionError. Every classifier downstream — the scheduler's
  // `classifyCommitDisposition`, `Runtime.editWithRetry`'s retry allow-list
  // (storage/rejection.ts) — keys off `error.name`, so flattening here destroys
  // the only evidence they have. The names:
  //
  //  - `RowLabelCommitError`: a deterministic commit-time row-label refusal
  //    (memory/v2/sqlite/commit-eval.ts), classified terminal by
  //    `isTerminalRejection`. Re-running recomputes the identical refused
  //    write, so the doomed re-runs would only starve sibling commits.
  //  - `ProtocolError`: the server refused the commit rather than losing it.
  //    `#validateAclCommit` (memory/v2/server.ts) raises it both for the SHAPE
  //    of an ACL commit (not a whole-document `set`; more than one operation)
  //    and for its VALUE (malformed, or retaining no concrete OWNER). Neither
  //    changes when the identical function is re-run. The name is broader than
  //    those two, though: the engine also raises it for conditions that are a
  //    function of server log state — a pending read whose basis is ahead of
  //    the log, a commit-replay mismatch — and those CAN converge. Treating the
  //    whole name as terminal is a deliberate over-approximation, open on
  //    #5259 pending a decision on marking retriability at the throw site.
  //  - `AuthorizationError`: the server evaluated the request and denied it.
  //    The server's own `retriable` marker (a session-open anti-replay race a
  //    fresh handshake heals) rides along, as it already does on the pull path
  //    (`toPullError` above) — it is what distinguishes the one denial that can
  //    clear from the ones that cannot.
  //  - `SessionError`: the commit was routed to a session the server no longer
  //    knows. Classified TERMINAL by the retry allow-list — not because the
  //    commit was evaluated (it was not), but because nothing on the retry path
  //    remounts the session: `#memoizedSessionHandle()` memoizes the mount
  //    and clears it on close, and (since 2026-08-26) when the space's ACL
  //    CHANGES — which a
  //    commit retry is not. The name still has to survive normalization here,
  //    or the caller sees a generic TransactionError instead of the real cause.
  //  - `InvalidMessageError`: a frame off the wire would not decode, and the
  //    client's `rejectPending` sweep (memory/v2/client.ts `onMessage`) rejected
  //    every in-flight request with it — including this commit, which may never
  //    have been evaluated. That makes it a liveness failure, classified
  //    retryable by `isTransientCommitRejection`; the name has to survive here
  //    or that classification can never fire. It is raised client-side, so
  //    unlike the names above it is not part of the server's wire contract.
  //  - `MessageTooLargeError`: the server refused the frame before evaluating
  //    it, for standing for more slots than it admits from an untrusted
  //    sender (memory/v2/server.ts, `MAX_UNTRUSTED_MESSAGE_SLOTS`). The same
  //    writes re-sent stand for the same slots, so the retry allow-list
  //    classifies the name terminal; flattened here, the commit would be
  //    re-sent until its budget ran out.
  //  - `UnencodableValueError`: the boundary codec refused a value the commit
  //    holds, either in the memory client as it encoded the request or in a
  //    store that took the commit in process as it encoded it for its log.
  //    Classified terminal by `isTerminalRejection`: the same value is
  //    refused again however often it is sent. Its kind rides as `code`: the
  //    server's `code`, or the `kind` of the refusal the client threw.
  //
  // The memory server MUST keep emitting the server-side names unchanged
  // (server.ts `transact` catch, and the ACL validation errors it returns
  // directly).
  if (
    name === "RowLabelCommitError" || name === "ProtocolError" ||
    name === "AuthorizationError" || name === "SessionError" ||
    name === "InvalidMessageError" || name === "MessageTooLargeError" ||
    name === "UnencodableValueError"
  ) {
    const retriable = (error as { retriable?: unknown })?.retriable === true;
    const permanentEvidence =
      (error as { permanentEvidence?: unknown })?.permanentEvidence === true;
    const aclRevision = (error as { aclRevision?: unknown })?.aclRevision;
    const code = name === "UnencodableValueError"
      ? (error as { code?: unknown })?.code ??
        (error as { kind?: unknown })?.kind
      : undefined;
    return {
      name,
      message,
      ...(retriable ? { retriable: true } : {}),
      ...(permanentEvidence ? { permanentEvidence: true } : {}),
      ...(typeof aclRevision === "number" ? { aclRevision } : {}),
      ...(typeof code === "string" ? { code } : {}),
      cause: { name: "SystemError", message, code: 500 },
      transaction: commit,
    } as unknown as TransactionError;
  }

  return {
    name: "TransactionError",
    message,
    cause: {
      name: "SystemError",
      message,
      code: 500,
    },
    transaction: commit,
  } as unknown as TransactionError;
};
