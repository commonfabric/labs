import * as FS from "@std/fs";
import * as Path from "@std/path";

import type { FabricPlainObject, FabricValue } from "@commonfabric/api";
import {
  cloneIfNecessary,
  isFabricPlainObject,
  valueEqual,
  valueEqualByWalk,
} from "@commonfabric/data-model";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { isLinkRef, linkRefPayload } from "@commonfabric/data-model/cell-rep";
import { UnencodableValueError } from "@commonfabric/data-model/codec-common";
import { SlotLimitError } from "@commonfabric/data-model/codec-json";
import { isRoutedIdentifier } from "./routed-parser.ts";
import { getLogger } from "@commonfabric/logger";
import { LRUCache } from "@commonfabric/collections/cache";
import { StagedMap } from "@commonfabric/collections/staged-map";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { metrics, type Span, SpanStatusCode, trace } from "@opentelemetry/api";

import {
  type ACL,
  aclDocId,
  aclOwner,
  ANYONE_USER,
  type Capability,
  hasConcreteOwner,
  isACL,
  isCapable,
  isDeletionTombstone,
} from "../acl.ts";
import { asPatternIdentityRef } from "../../runner/src/meta-seam.ts";
import { lookupSchemaDocument } from "../../runner/src/schema-registry.ts";
import {
  type BranchCreateRequest,
  type BranchCreateResult,
  type BranchDeleteRequest,
  type BranchDeleteResult,
  type BranchListRequest,
  type BranchListResult,
  type BranchName,
  type BranchRestoreRequest,
  type BranchRestoreResult,
  canResolveScopeKey,
  type CellScope,
  type ClientCommit,
  type ClientMessage,
  type CommitClass,
  commitPreconditionValueHash,
  type ConnectionAuthRequest,
  type ConnectionAuthResult,
  dbNeedsColumnProvenance,
  decodeMemoryBoundary,
  DEFAULT_BRANCH,
  encodeMemoryBoundary,
  type EntityDocument,
  type EntityIdListRequest,
  type EntityIdListResult,
  type EntityIdLookupRequest,
  type EntityIdLookupResult,
  type EntitySnapshot,
  EventAppendDuplicateError,
  eventAttentionEntryKey,
  eventAttentionIndexKey,
  type EventAttentionIndexValue,
  type EventAttentionResolveRequest,
  type EventAttentionResolveResult,
  getMemoryProtocolFlags,
  getOwnWriteEchoConfig,
  getServerExecutionConfig,
  type GraphQuery,
  type GraphQueryRequest,
  type GraphQueryResult,
  type HelloMessage,
  type HistoryListRequest,
  type HistoryListResult,
  identityOfScopeKey,
  isScopeKey,
  MAX_ENTITY_ID_PAGE_SIZE,
  MAX_UNTRUSTED_MESSAGE_SLOTS,
  type MemoryProtocolFlags,
  type OpCursor,
  type Operation,
  type OperationFieldQueryRequest,
  type OperationFieldQueryResult,
  type OperationWatchSpec,
  parseMemoryProtocolFlags,
  parseSessionReadCeiling,
  PATTERN_LIFECYCLE_MAX_BYTES,
  type PatternLifecycleRequest,
  type PatternLifecycleVerb,
  type PresenceJoinRequest,
  type PresenceJoinResult,
  type PresenceLeaveRequest,
  type PresencePublishRequest,
  type PresenceRemoveMessage,
  type PresenceUpsertMessage,
  resolveScopeKey,
  type ResponseMessage,
  type ScopeKey,
  scopeKeyApplicableTo,
  type ScopeKeyIdentity,
  SERVED_REQUEST_MAX_BYTES,
  type ServedRequest,
  type ServedRequestKind,
  SERVER_EXECUTION_ATTENTION_DOC_ID,
  type ServerMessage,
  type SessionAckRequest,
  type SessionAckResult,
  type SessionEffectMessage,
  type SessionHolding,
  type SessionOpenAuthMetadata,
  type SessionOpenChallenge,
  type SessionOpenRequest,
  type SessionOpenResult,
  type SessionReadCeiling,
  type SessionReportRequest,
  type SessionRevokedMessage,
  type SessionSync,
  type SessionViewHandle,
  type SessionViewInterest,
  type SetOperation,
  type SpaceInviteRequest,
  type SpaceKeyStanding,
  type SqliteDbRef,
  type SqliteNamedParamsWire,
  type SqliteNativeRow,
  type SqliteParamsWire,
  type SqliteQueryRequest,
  type SqliteQueryWireResult,
  type SqliteRegisterDiskSourceRequest,
  type SqliteRegisterDiskSourceResult,
  type SqliteResultColumn,
  sqliteRowToWire,
  streamEntriesDocId,
  type StreamEventEntry,
  type StreamEventsDocValue,
  type StreamLinkRef,
  type SyncCrossing,
  type TransactRequest,
  type UnservedReason,
  type V2Error,
  type ViewInterest,
  type ViewPlan,
  type ViewQuery,
  type WatchAddRequest,
  type WatchAddResult,
  type WatchRemoveRequest,
  type WatchSetRequest,
  type WatchSetResult,
  type WatchSpec,
  type WireMemoryProtocolFlags,
} from "../v2.ts";
import { AdmissionWaiters } from "./admission-waiters.ts";
import { retireBareDidLabels } from "./cfc-bare-did-migration.ts";
import {
  type CommitRatesReport,
  CommitRateTracker,
  commitStormThresholds,
} from "./commit-rates.ts";
import { classifyCommitTelemetry } from "./commit-telemetry.ts";
import type {
  DocumentInterestQuery,
  DocumentInterestsReport,
} from "./document-interests.ts";
import {
  parseSessionReport,
  SessionReportLog,
  type SessionReportsReport,
} from "./session-reports.ts";
import {
  advanceCurrencyCursor,
  applyCurrencyImports,
  type CurrencyBatch,
  type CurrencyInstance,
  type CurrencyMarked,
  type CurrencyPathCounts,
  type CurrencyRead,
  type CurrencyRefusal,
  currencyRegistrationsOf,
  type CurrencyStored,
  type CurrencyUpstreamRead,
  dropUnreadCurrencyImports,
  forgetCurrencyImports,
  forgetCurrencySource,
  judgeCurrencyRoots,
  pullCurrencyExports,
  registerCurrencyReads,
  selectCurrencyDeriver,
  selectCurrencyExport,
  selectCurrencyImports,
  selectCurrencyNextExpiry,
  selectCurrencyPiece,
  selectCurrencyReadersMoved,
  selectCurrencySoleOwner,
  selectCurrencySourcePosition,
  selectCurrencySources,
  selectCurrencyWriters,
  storeCurrencyRecords,
  takeCurrencyPathCounts,
  unregisterCurrencyReads,
} from "./currency-index.ts";
import { sliceChain, SPACE_SLICE } from "./currency-keys.ts";
import * as Engine from "./engine.ts";
import {
  applyInvite,
  type InviteRequest,
  type InviteResult,
  parseInviteOperation,
  retireUnownedInvites,
  retireUnownedInvitesWith,
} from "./invites.ts";
import {
  type RedeemReceipt,
  SPACE_INVITES_REVISION_DOC_ID,
  SpaceInviteError,
} from "../space-invites.ts";
import {
  genesisAclNamesSpaceOwner,
  isGenesisRoot,
  ownsItselfByDelegation,
  readGenesisRoot,
  readSpaceKind,
} from "./genesis-root.ts";
import { executionLeaseHolder, ExecutionLeases } from "./execution-lease.ts";
import { parseClientInfo } from "./client-info.ts";
import { respondToHello } from "./handshake.ts";
import { listCommits, restoreBranch } from "./history.ts";
import {
  createDefaultOperationCodecRegistry,
  type OperationCodecRegistry,
} from "./operation-codec.ts";
import {
  isPresenceRoom,
  parsePresenceFacets,
  PresenceError,
  PresenceRooms,
} from "./presence.ts";
import {
  cloneTrackedGraphState,
  createQueryEvaluationCache,
  extendTrackedGraph,
  extendTrackedGraphInSlices,
  fromDirtyKey,
  fromDocKey,
  partitionGraphQuery,
  type QueryDocKey,
  type QueryEvaluationCache,
  type QueryEvaluationCacheDiagnostics,
  queryEvaluationCacheDiagnostics,
  queryGraph,
  type QueryGraphReuseContext,
  type QueryTraversalStats,
  refreshTrackedGraph,
  releaseTrackedRoots,
  rootReferrersOf,
  type SlowestQueryRoot,
  stageTrackedGraphState,
  syncCrossingsOf,
  toDirtyKey,
  type TrackedGraphState,
  trackGraph,
  trackGraphInSlices,
  type TrackGraphOptions,
} from "./query.ts";
import {
  buildDiffSync,
  buildFullSync,
  cacheKeyForEntity,
  compareSyncAddress,
  holdingsToCacheEntries,
  isEmptySync,
  mergeWatchesById,
  pieceMarkInputsOf,
  sameSnapshot,
  sameWatchSpec,
  type SessionCacheEntry,
  toCacheEntry,
  toWireRemove,
  toWireUpsert,
  trackedAndPieceKeysFromEntries,
  trackedIdsFromEntries,
  watchGraphGroups,
} from "./server-sync.ts";
import {
  authorizationError,
  carriesOnlySessionOpenProofs,
  hasRootDelegationShape,
  rootDelegationOf,
  type VerifiedProofChain,
  verifySessionOpenProofs,
} from "./session-open-auth.ts";
import {
  type FullResyncCause,
  isServingSessionOf,
  type SessionLifecycleEvent,
  SessionRegistry,
  type SessionState,
} from "./session-registry.ts";
import { isSpaceKind } from "./space-kind.ts";
import {
  columnOriginUnavailableReason,
  ensureColumnOriginAvailable,
} from "./sqlite/column-origin.ts";
import { RowLabelCommitError } from "./sqlite/commit-eval.ts";
import { DiskSourceRegistry } from "./sqlite/disk-source.ts";
import {
  aliasForDbId,
  attachDatabase,
  detachDatabase,
  ensureTables,
} from "./sqlite/exec.ts";
import { assertReadOnly } from "./sqlite/guard.ts";
import { ReadConnectionPool } from "./sqlite/read-pool.ts";
import type { TableSchema } from "./sqlite/schema.ts";
import { cellDatabaseFileName, resolveSpaceStoreUrl } from "./storage-path.ts";
import { compressServerMessageLabels } from "./sync-label-table.ts";
import { expandCommitReads } from "./grouped-commit-reads.ts";
import {
  compressServerMessageCommitLabels,
  expandClientMessageLabels,
  hasClientMessageLabelMetadata,
} from "./commit-label-table.ts";
import { referenceServerMessageSchemaDocuments } from "./sync-cid-references.ts";
import { compressServerMessageSchemas } from "./sync-schema-table.ts";
import {
  appendWatchSetPart,
  encodeSyncParts,
  encodeSyncPartsLazily,
  encodeUnlessTooLong,
  type PartLimits,
  payloadFits,
  serverMessageSync,
  stagedWatchSet,
  type SyncPartSession,
  wholeLimits,
} from "./message-parts.ts";
import { yieldToEventLoop } from "@commonfabric/async/sleep";
import { type ArmedTurn, armTurn } from "@commonfabric/async/turn";
import {
  parseViewInterests,
  parseViewQuery,
  viewWatches,
} from "./view-interest.ts";

export { MAX_DOCUMENT_INTEREST_SESSIONS } from "./document-interests.ts";
export {
  isServingSessionOf,
  type SessionLifecycleEvent,
  SessionRegistry,
} from "./session-registry.ts";

/**
 * A space DID pinned tightly enough to name a store. `isDID`
 * (`@commonfabric/identity/did`) answers only whether a string is a DID, so it
 * admits a method-specific identifier of any shape, and this string goes on to
 * name a file on disk. The narrower question is the one
 * `foreignWriteAuthorityFor` has to ask.
 */
const WELL_FORMED_SPACE_DID = /^did:[^:]+:[^:]+$/;

/** What a foreign authority probe answers: a grant, or a refusal with the
 * reason the serving loop logs. */
export type ForeignAuthorityVerdict =
  | { granted: true }
  /** `deleted` is present when the space is deleted (INV-15), which no
   * grant reaches. */
  | { granted: false; reason: string; deleted?: true };

/** The capability a foreign authority probe resolves: WRITE for a
 * provisioning write under the carried actor's grant (protocol.md §2b),
 * READ for a scoped read of the actor's own instance (protocol.md §2). */
type ForeignAuthorityRequirement = "READ" | "WRITE";

// Global OTel API tracer. Interface-only and inert when no provider is
// registered, so this is a no-op unless the host process (toolshed) has an
// OTLP SDK installed. Spans created here are purely additive observability and
// do not affect write/fan-out behavior.
const tracer = trace.getTracer("memory-server", "1.0.0");
const operationMeter = metrics.getMeter("memory-server", "1.0.0");
const operationApplyCount = operationMeter.createCounter(
  "ct.memory.operation.applies",
  { description: "Accepted apply-op operations." },
);
const operationTransformSuffix = operationMeter.createHistogram(
  "ct.memory.operation.transform_suffix",
  { description: "Canonical operations transformed over per apply-op." },
);
const operationPayloadBytes = operationMeter.createHistogram(
  "ct.memory.operation.payload_bytes",
  { description: "Encoded submitted apply-op payload bytes." },
);
const operationIntegrationDuration = operationMeter.createHistogram(
  "ct.memory.operation.integration.duration_ms",
  { description: "Memory commit persistence time for apply-op commits." },
);
const operationResetCount = operationMeter.createCounter(
  "ct.memory.operation.resets",
  { description: "Operation snapshots requiring canonical client reset." },
);
const operationCodecFailureCount = operationMeter.createCounter(
  "ct.memory.operation.codec_failures",
  { description: "Operation codec or history failures by error class." },
);
const operationActiveWatchCount = operationMeter.createHistogram(
  "ct.memory.operation.active_watches",
  { description: "Active operation watches observed during sync assembly." },
);
const commitCount = operationMeter.createCounter(
  "ct.memory.commits",
  {
    description:
      "Commits decided on every path, by space, by outcome, and by whether " +
      "the space was in a write storm at the time.",
  },
);
const echoBreakerReportCount = operationMeter.createCounter(
  "ct.memory.echo_breaker",
  {
    description:
      "Remote-echo breaker trips and clears clients reported, by space, by " +
      "event, and for a clear by how the trip ended.",
  },
);

/**
 * Timing-only logger. It never logs — the statistics behind `time()` are
 * recorded whether or not a logger is enabled, and `/api/health/stats`
 * reports them as the `timingStats.memory` block — so the frames a
 * connection handles are measurable on a deployed server without turning
 * anything on.
 */
const timing = getLogger("memory", { enabled: false });

const SUBSCRIPTION_REFRESH_DELAY_MS = 5;

/**
 * How many `result` back-links the currency judgment follows from a root to
 * the piece it belongs to: as many as a start follows
 * (`MAX_RESULT_LINK_DEPTH` in the runner's `ensure-piece-running.ts`).
 */
const CURRENCY_ROOT_HOPS_MAX = 10;

/** Whether `id` is that of a document a computation derives. */
const isComputedId = (id: string): boolean => id.startsWith("computed:");

/**
 * Whether `document`, the stored space instance of a document, is one a
 * structure load of it starts no piece from and finishes reading at: it is
 * absent, or it carries no `result` field and no pattern pointer. The
 * pattern pointer is tested with `asPatternIdentityRef()`, the test the
 * load itself applies. A `result` field counts whatever it holds, so a
 * document whose `result` holds no link is not plain, though a load of it
 * may start nothing.
 */
const isPlainDocument = (document: EntityDocument | null): boolean =>
  document === null ||
  (!("result" in document) &&
    asPatternIdentityRef(document.patternIdentity) === undefined);

/**
 * How many times the change behind a trigger may come back to a space before
 * no other space rests on that space for a while (serving-loop.md §3b).
 * Spaces whose pieces read each other pass a trigger around for as long as
 * their computations keep changing each other's inputs, and nothing in one
 * space sees the whole circle. A space a change keeps coming back to is
 * held: a slice that read it is marked instead of armed, so each piece that
 * reads it starts, as it would with no index kept, and no trigger leaves it
 * until the hold ends.
 */
const CURRENCY_TRIGGER_LAPS_MAX = 8;

/** How long a space's first hold lasts, in milliseconds. */
const CURRENCY_HOLD_BASE_MS = 1_000;

/**
 * The longest a hold lasts, in milliseconds. Each hold of a space that was
 * not left alone for as long again as its last one lasts twice as long, up
 * to this.
 */
const CURRENCY_HOLD_MAX_MS = 300_000;

/**
 * What a space holds of the change behind the latest trigger it was sent
 * (serving-loop.md §3b).
 */
type CurrencyTrail = {
  /**
   * The change the trigger leads back to, one with no trigger behind it,
   * by the number this server gave it.
   */
  origin: number;

  /** How many triggers lead from that change to the space. */
  hops: number;

  /** How many times that change came back to the space since its last hold. */
  laps: number;

  /**
   * The spaces the latest trigger passed on its way here, the one that sent
   * it last. Where this space is among them, the spaces before its first
   * appearance are left out, so the list is no longer than one circle.
   */
  path: string[];

  /**
   * The circle the change last came round, from this space back to the one
   * that sent it here. Absent while the change has not come back.
   */
  circle?: string[];

  /** How many times the space was held. */
  holds: number;

  /** How long the space's last hold lasted, in milliseconds, `0` for none. */
  gapMs: number;

  /** The time until which no other space rests on this one, `0` for none. */
  heldUntil: number;
};

/** The part of a trail a trigger carries. */
type CurrencyTrailStep = Pick<CurrencyTrail, "origin" | "hops" | "path">;

/** How many spaces `Server.currencyDelivery()` lists. */
const CURRENCY_DELIVERY_SPACES_MAX = 50;

/**
 * What passed between the currency indexes of the spaces a memory server
 * holds (serving-loop.md §3b), for the health route.
 */
export type CurrencyDeliveryReport = {
  /** Triggers sent to a space that read another. */
  triggers: number;

  /** Pulls a space made from one it reads. */
  pulls: number;

  /** Advances of a cursor queued behind a commit, for an armed reader. */
  advancesQueued: number;

  /** Times a space was held because a change kept coming back to it. */
  holds: number;

  /** Pairs of a space and a space it is armed with. */
  armed: number;

  /**
   * The spaces a change came back to, most often held first, at most
   * `CURRENCY_DELIVERY_SPACES_MAX` of them.
   */
  spaces: Array<{
    space: string;

    /** The number of the change behind the latest trigger it was sent. */
    origin: number;

    /** How many triggers lead from that change to the space. */
    hops: number;

    /** How many times that change came back since the space's last hold. */
    laps: number;

    /** The circle it last came round, from the space back to its sender. */
    circle: string[];

    /** How many times the space was held. */
    holds: number;

    /** How long its last hold lasted, in milliseconds, `0` for none. */
    gapMs: number;

    /** The time its hold ends, where it is held now. */
    heldUntil?: number;
  }>;
};

/**
 * Live servers' currency-delivery providers in construction order; a server
 * removes its own on close(), so the newest LIVE server is always the one
 * reported.
 */
const currencyDeliveryProviders: (() => CurrencyDeliveryReport)[] = [];

/**
 * The co-hosted memory server's currency delivery for the health route — the
 * most recently constructed server still open; undefined when none is.
 */
export const getCurrencyDelivery = (): CurrencyDeliveryReport | undefined =>
  currencyDeliveryProviders.at(-1)?.();
const MIN_REFRESH_QUEUE_DRAIN_WAIT_MS = 500;
/**
 * The duration, in milliseconds, past which an operation is recorded for
 * `/api/health/stats`: `CF_SLOW_QUERY_THRESHOLD_MS` as `readEnv` returns it
 * when that is a non-negative number, and `100` otherwise, including when the
 * variable is unset or `readEnv` throws because the process may not read it.
 * The reader is a parameter so that every one of those cases can be exercised
 * directly, whatever permissions the calling process has.
 */
export const slowQueryThresholdMs = (
  readEnv: (name: string) => string | undefined,
): number => {
  let raw: string | undefined;
  try {
    raw = readEnv("CF_SLOW_QUERY_THRESHOLD_MS");
  } catch {
    return 100;
  }
  const parsed = raw === undefined || raw === "" ? NaN : Number(raw);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : 100;
};

// Operations slower than this are recorded for `/api/health/stats`. The
// default suits a deployment, where the interesting operations are the ones
// well past it; a local investigation of a fast machine sets
// `CF_SLOW_QUERY_THRESHOLD_MS` lower — to `0` to record every one — so the
// buffer carries the per-operation root, read and upsert counts for
// operations the default would leave invisible. Outside Deno the reader throws
// a `ReferenceError`, which reads as the default.
const SLOW_QUERY_THRESHOLD_MS = slowQueryThresholdMs((name) =>
  Deno.env.get(name)
);
const QUERY_EVALUATION_CACHE_MAX_SPACES = 8;
// ~5 board-scale corpora (a full board evaluation retains ~6k entities).
// Entity count is the byte proxy: what an entry holds alive is its cloned
// state's parsed documents, which scale with the entities delivered.
const QUERY_EVALUATION_CACHE_BUDGET = 32_768;
const SLOW_QUERY_BUFFER_SIZE = 100;
// The write-storm thresholds the commit-rate tracker judges a space by,
// `CF_COMMIT_STORM_PER_MINUTE` and `CF_COMMIT_STORM_SUSTAINED_SECONDS`, read
// the way the slow-query threshold is.
const COMMIT_STORM_THRESHOLDS = commitStormThresholds((name) =>
  Deno.env.get(name)
);
const DEFAULT_SESSION_OPEN_CHALLENGE_TTL_SECONDS = 300;

/**
 * Authenticated principals one connection holds. A `connection.auth` past it
 * is refused until the connection releases one.
 */
export const MAX_CONNECTION_PRINCIPALS = 64;

/**
 * The longest a `connection.auth` authenticates its key for, in seconds. A
 * statement asking for more is admitted for this long.
 */
export const MAX_CONNECTION_AUTH_LEASE_SECONDS = 3600;

/**
 * Unexpired challenges one connection holds. Issuing one past it retires the
 * oldest.
 */
const MAX_CONNECTION_CHALLENGES = 64;
const SESSION_OPEN_CHALLENGE_BYTES = 32;
// SQLite resource caps (mirror the `sqlite.query` wire-parse caps; also applied
// to the folded-write path, which is parsed loosely as part of a `transact`).
const MAX_SQLITE_SQL_LENGTH = 100_000;
const MAX_SQLITE_TABLES = 256;

// Memory v2 wire values may omit scope for default-space entries; storage and
// watch keys need an explicit declared scope.
const declaredScope = (scope: CellScope | undefined): CellScope =>
  scope ?? "space";

export type SlowQuery = {
  timestamp: number;
  elapsed: number;
  operation: string;
  space: string;
  roots?: number;
  watches?: number;

  /** Watch operations: the principal of the session whose watch set the
   * entry evaluated or refreshed, so a slow entry names whose watches cost
   * it. */
  principal?: string;

  /** Watch evaluations: the session whose watch set was evaluated. */
  sessionId?: string;

  /** Watch evaluations: how many views the session held. A view's root is
   * one of the watches `watches` counts. */
  views?: number;

  /** Watch evaluations: why the evaluation ran. `request` for a watch
   * request the session sent, `selection` for checking a planner selection
   * before it is accepted, `support-replaced` for a selection that dropped
   * a delivered root, `unscoped-flush` for a refresh pass that names no
   * dirty documents, and otherwise the {@link FullResyncCause} that marked
   * the session for a full evaluation. */
  cause?: WatchEvaluationCause;

  /** Watch evaluations: which of the session's graphs the entry evaluated.
   * `demand` is its ordinary watches and its views' roots, `support` the
   * delivery its views' planner selections add, and `selection` a planner
   * selection checked before it is accepted. One request or refresh pass
   * records an entry per part it evaluated. */
  part?: "demand" | "support" | "selection";

  /** transact only: milliseconds the commit waited for the space
   * publication lock before evaluation began. Flush passes hold the same
   * lock, so a large value is head-of-line blocking behind fan-out rather
   * than the commit's own cost. */
  lockWaitMs?: number;

  /** transact only: the commit's operation count. */
  operations?: number;

  /** transact only: the commit's confirmed read count. */
  readsConfirmed?: number;

  /** transact only: the commit's pending read count. */
  readsPending?: number;

  /** transact and sqlite.query: "ok", or the error's name (a rejected
   * commit or a failed read that took this long is at least as interesting
   * as one that succeeded). A transact reports "threw" when evaluation raised
   * instead of responding. */
  outcome?: string;

  /** Query and watch operations: how many roots the request's evaluations
   * visited across every branch group. Zero means no root was traversed,
   * which has two causes and the same consequence: the evaluation cache
   * served the request, or the session's existing graph already covered
   * every added root. Either way none of the elapsed time was traversal,
   * so a slow entry reporting zero spent it somewhere else — assembling
   * the response, or attaching operation fields.
   *
   * A `session.watch.refresh` entry for a refresh by dirty document carries
   * none of these fields. It re-evaluates by document rather than by root,
   * so it has no roots to attribute; absent is the honest answer there, not
   * zero. A `session.watch.refresh` entry for a pass that evaluated a
   * session whole carries them, as a request's entry does. */
  rootsVisited?: number;

  /** Query and watch operations: summed elapsed time of those root visits.
   * Against the entry's own `elapsed` this is the share of the request
   * that traversal accounts for; the remainder is entity assembly,
   * schema-closure staging, operation-field attachment, and (for
   * `watch.add`, whose `elapsed` runs through response assembly) mapping
   * the delivered snapshots to the wire. */
  rootsElapsedMs?: number;

  /** Query and watch operations: engine document reads across every graph
   * the request evaluates. Unlike `rootsVisited`, this exposes roots whose
   * declarations fan out over many documents, and unlike
   * `slowestRoot.reads`, it accounts for the complete request rather than
   * only its costliest root. */
  managerReads?: number;

  /** watch.add, watch.remove, and a refresh by dirty document: changed
   * entity snapshots delivered to the client. This is the delivered-width
   * counterpart to `watches` and `managerReads`: a wide traversal that
   * yields few upserts is repeated server work, while a wide frame is also
   * transport and client-ingest work. A refresh with no upserts, removals,
   * or new crossings answers with an empty catch-up and is not recorded; a
   * refresh entry reporting zero here delivered removals or crossings
   * alone. */
  upserts?: number;

  /** Query and watch operations: the costliest single root, which is what
   * a watch COUNT cannot say. A `watch.add` unions the roots of every
   * watch it carries, so 78 watches and 5,377 watches are the same
   * measurement until this names which declaration spent the time.
   *
   * The root that paid, not necessarily the root to blame — see
   * {@link SlowestQueryRoot} for why overlapping closures charge whichever
   * root ran first, and what to check before calling one the cause. */
  slowestRoot?: SlowestQueryRoot;

  /** sqlite.query only: the id of the database handle the read named. */
  db?: string;

  /** sqlite.query only: the rows a read that succeeded returned. */
  rows?: number;
};

/** The root attribution accumulated across the graphs a request evaluates. */
type RootAttribution = {
  rootsVisited: number;
  rootsElapsedMs: number;
  managerReads: number;
  slowestRoot?: SlowestQueryRoot;
};

const createRootAttribution = (): RootAttribution => ({
  rootsVisited: 0,
  rootsElapsedMs: 0,
  managerReads: 0,
});

/**
 * Fold one evaluation's root attribution into a request's running total.
 *
 * The counts sum because a request's groups are evaluated in sequence; the
 * slowest root is a max rather than a sum, because it names one place in
 * one query and merging two would name neither.
 */
const foldRootAttribution = (
  into: RootAttribution,
  stats: QueryTraversalStats,
): void => {
  into.rootsVisited += stats.rootsVisited;
  into.rootsElapsedMs += stats.rootsElapsedMs;
  into.managerReads += stats.managerReads;
  if (
    stats.slowestRoot !== undefined &&
    (into.slowestRoot === undefined ||
      stats.slowestRoot.elapsedMs > into.slowestRoot.elapsedMs)
  ) {
    into.slowestRoot = stats.slowestRoot;
  }
};

const slowQueries: SlowQuery[] = [];

const recordSlowQuery = (entry: SlowQuery): void => {
  slowQueries.push(entry);
  if (slowQueries.length > SLOW_QUERY_BUFFER_SIZE) {
    slowQueries.shift();
  }
};

const recordSlowQueryDuration = (
  operation: string,
  space: string,
  startedAt: number,
  details: Omit<SlowQuery, "timestamp" | "elapsed" | "operation" | "space"> =
    {},
): void => {
  const elapsed = performance.now() - startedAt;
  if (elapsed <= SLOW_QUERY_THRESHOLD_MS) {
    return;
  }
  recordSlowQuery({
    timestamp: Date.now(),
    elapsed,
    operation,
    space,
    ...details,
  });
};

/** Why a watch evaluation ran ({@link SlowQuery}'s `cause` defines each). */
export type WatchEvaluationCause =
  | "request"
  | "selection"
  | "support-replaced"
  | "unscoped-flush"
  | FullResyncCause;

/**
 * What a watch evaluation's slow-query entry records about why it ran:
 * the operation it is filed under, the cause, the part of the session's
 * graphs it evaluated, and how many views the session held
 * ({@link SlowQuery} defines each).
 */
export type WatchEvaluationRecord = {
  operation: string;
  cause: WatchEvaluationCause;
  part: "demand" | "support" | "selection";
  views?: number;
};

/**
 * How a watch set's walk gives up the thread part way (`Server`'s
 * `watchWalkYield` option).
 */
export type WatchWalkYield = {
  /**
   * How long a walk runs before it gives up the thread, in milliseconds. The
   * walk gives it up at the first position it hands over once that long has
   * passed, so a slice runs over by what one position takes: a document's
   * read, at most.
   */
  sliceMs: number;

  /**
   * Gives up the thread, and resolves once the walk is to go on. Without
   * one, a walk waits for the tasks already queued on the event loop
   * (`yieldToEventLoop()`).
   */
  turn?: () => Promise<void>;

  /**
   * Most UTF-8 bytes of a part, where the response to a watch request goes
   * in parts with the thread given up between them
   * (`Connection.#sendSyncInParts()`). Without one,
   * `DEFAULT_YIELDED_SYNC_PART_BYTES`. A part is never larger than the
   * transport's own bound.
   */
  syncPartBytes?: number;
};

/** The slice a deployment that turns `watchWalkYield` on walks in. */
export const DEFAULT_WATCH_WALK_SLICE_MS = 16;

/**
 * The part a response's sync is sent in where the thread is given up between
 * parts: what a routed host cuts a sync to, which a client takes already.
 */
export const DEFAULT_YIELDED_SYNC_PART_BYTES = 1024 * 1024;

/**
 * The walks of one watch set request run in slices
 * (`Server.#trackGraphInSlices()`), from the first of them to the last.
 */
type SlicedWalk = {
  /** How long a slice is and how the walks give up the thread. */
  readonly yield: WatchWalkYield;

  /** When the slice being run began. */
  sliceStart: number;

  /** How long the walks have waited to go on, in milliseconds. */
  waitedMs: number;

  /** How often the walks have given up the thread. */
  turns: number;

  /**
   * The engine the walks read, with its sequence as the first of them
   * began, once one has.
   */
  began?: { engine: Engine.Engine; seq: number };

  /**
   * Throws once the request is not to go on: its session was replaced or
   * closed, or lost its authority, while a walk waited.
   */
  assertWanted(): void;
};

/** A refusal that ends a watch set request part way through its walk. */
class WalkGivenUp extends Error {
  /** Constructs an instance which answers the request with `refusal`. */
  constructor(readonly refusal: V2Error) {
    super(refusal.message);
  }
}

/** The operation and cause a caller files a session's watch evaluations under. */
type WatchEvaluationContext = Pick<
  WatchEvaluationRecord,
  "operation" | "cause"
>;

/** The session and cause fields of a watch evaluation's slow-query entry. */
const watchEvaluationDetails = (
  scopeContext: { principal?: string; sessionId?: string },
  record: WatchEvaluationRecord,
): Pick<SlowQuery, "principal" | "sessionId" | "views" | "cause" | "part"> => ({
  ...(scopeContext.principal === undefined
    ? {}
    : { principal: scopeContext.principal }),
  ...(scopeContext.sessionId === undefined
    ? {}
    : { sessionId: scopeContext.sessionId }),
  views: record.views ?? 0,
  cause: record.cause,
  part: record.part,
});

/** Returns the last N slow query, watch, commit, and SQLite read operations —
 * those over `CF_SLOW_QUERY_THRESHOLD_MS`, 100 ms unless set. */
export const getSlowQueries = (): readonly SlowQuery[] => slowQueries;

/**
 * Push-priority counters (server-execution v2 Phase 6 — protocol.md §3's
 * "push priority" contract): when one flush batch carries BOTH derived
 * novelty and other content, sessions subscribed to the derived docs are
 * evaluated and sent first; everything else follows. The counters make
 * the reorder observable (testing.md §4: gates assert counters, not
 * logs):
 * - `mixedFlushes` — flush batches where the split was non-vacuous
 *   (both a prioritized and a follower group existed);
 * - `prioritizedSessions` / `followerSessions` — sessions EVALUATED in
 *   each group across those mixed batches (`refreshDirty`'s per-phase
 *   count — a session is counted whether or not its evaluation produced
 *   a frame, so a quiet co-space session counts as a follower). These
 *   are an ORDERING witness, not a delivered-frame metric.
 * All-zero in the OFF arm by construction: only the serving loop's wave
 * commits classify dirty keys as derived. Registered by the Server
 * instance (the newest live server is reported; close() withdraws it);
 * surfaced under the health route's `servingLoop.push` block.
 */
export type PushPriorityStats = {
  prioritizedSessions: number;
  followerSessions: number;
  mixedFlushes: number;
};

/** Live servers' push-priority providers in construction order; a server
 * withdraws its own on close(), so the newest LIVE server is the one
 * reported, and closing one hands back to the one registered before it. */
const pushPriorityStatsProviders: (() => PushPriorityStats)[] = [];

export const getPushPriorityStats = (): PushPriorityStats | undefined =>
  pushPriorityStatsProviders.at(-1)?.();

/** Withdraw one server's health-route provider, leaving every other's. */
const withdrawProvider = <T>(providers: T[], provider: T): void => {
  const index = providers.indexOf(provider);
  if (index >= 0) providers.splice(index, 1);
};

/** Every open engine's decoded-document cache, keyed by space, under the
 * total budget this server holds across them: `bytes` is the total retained
 * now and `totalBudgetEvictions` what holding it has cost, lifetime. */
export type DocumentCachesDiagnostics = {
  totalBudgetBytes: number;
  bytes: number;
  totalBudgetEvictions: number;
  spaces: Record<string, Engine.DocumentCacheDiagnostics>;
};

/**
 * Default bound on decoded documents retained across every space one Server
 * serves: twice the per-space default, room for two active corpora at their
 * full per-space allowance (a Topics-board page load retains 17.7 MB; see
 * DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES for the sizing). Held by the server's
 * `Engine.DocumentCacheCoordinator` on every cache access, least recently
 * used space first and oldest entries first within it. Per Server instance,
 * not per process: the toolshed hosts one memory server, so in deployment
 * this is the process's bound, while a second live server (tests construct
 * them) keeps its own total under its own budget.
 */
export const DOCUMENT_CACHE_TOTAL_BUDGET_BYTES = 256 * 1024 * 1024;

/** Live servers' providers in construction order; a server removes its own
 * on close(), so the newest LIVE server is always the one reported. */
const documentCachesDiagnosticsProviders: (() => DocumentCachesDiagnostics)[] =
  [];

/** The co-hosted memory server's document-cache counters for the health
 * route — the most recently constructed server still open; undefined when
 * none is. */
export const getDocumentCachesDiagnostics = ():
  | DocumentCachesDiagnostics
  | undefined => documentCachesDiagnosticsProviders.at(-1)?.();

/** Live servers' commit-rate providers in construction order; a server
 * removes its own on close(), so the newest LIVE server is always the one
 * reported. */
const commitRatesProviders: (() => CommitRatesReport)[] = [];

/** The co-hosted memory server's commit rates for the health route — the
 * most recently constructed server still open; undefined when none is. */
export const getCommitRates = (): CommitRatesReport | undefined =>
  commitRatesProviders.at(-1)?.();

/** Live servers' session-report providers in construction order; a server
 * removes its own on close(), so the newest LIVE server is always the one
 * reported. */
const sessionReportsProviders: (() => SessionReportsReport)[] = [];

/** The co-hosted memory server's session reports for the health route — the
 * most recently constructed server still open; undefined when none is. */
export const getSessionReports = (): SessionReportsReport | undefined =>
  sessionReportsProviders.at(-1)?.();

/** Live servers' document-interest providers, newest live server last. */
const documentInterestsProviders:
  ((query: DocumentInterestQuery) => DocumentInterestsReport)[] = [];

/** Reads the co-hosted server's session metadata; undefined without a server. */
export const getDocumentInterests = (
  query: DocumentInterestQuery,
): DocumentInterestsReport | undefined =>
  documentInterestsProviders.at(-1)?.(query);

const randomHex = (bytes: number): string => {
  const data = crypto.getRandomValues(new Uint8Array(bytes));
  return [...data].map((byte) => byte.toString(16).padStart(2, "0")).join("");
};

const isNonNegativeInteger = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;

const toError = (
  name: string,
  message: string,
  details: Pick<
    V2Error,
    "code" | "permanentEvidence" | "aclRevision" | "deleted"
  > = {},
): V2Error => ({
  name,
  message,
  ...details,
});

/**
 * The refusal of every command to `space`, deleted, whose deletion tombstone
 * is stored at `aclRevision` (INV-15): an `AuthorizationError` marked
 * `deleted`, which no principal's retry heals.
 */
const deletedSpaceError = (space: string, aclRevision: number): V2Error =>
  toError("AuthorizationError", `Space ${space} is deleted`, {
    deleted: true,
    permanentEvidence: true,
    aclRevision,
  });

const toPreconditionFailedError = (
  error: unknown,
  message: string,
): V2Error | undefined => {
  if (
    error instanceof Engine.PreconditionFailedError ||
    (error instanceof Error &&
      error.name === "PreconditionFailedError" &&
      typeof (error as { precondition?: unknown }).precondition === "string")
  ) {
    return {
      name: "PreconditionFailedError",
      message,
      precondition: (error as unknown as { precondition: string })
        .precondition,
    };
  }
  return undefined;
};

export type MemoryAclMode = "off" | "observe" | "enforce";

type AclState =
  | { kind: "missing" }
  | { kind: "invalid" }
  /** The space is deleted: its ACL document holds a deletion tombstone,
   * stored at `seq` (INV-15). */
  | { kind: "deleted"; seq: number; by: string }
  | { kind: "valid"; acl: Record<string, Capability | undefined> };

/** The access list `engine` stores for `space`, classified. */
const readAclState = (engine: Engine.Engine, space: string): AclState => {
  const state = Engine.readState(engine, { id: aclDocId(space) });
  if (state === null) return { kind: "missing" };
  // A retracted ACL is not equivalent to a never-created ACL: treating the
  // tombstone as public would turn deletion into an authorization bypass.
  if (state.document === null) return { kind: "invalid" };
  const acl = state.document.value;
  if (isDeletionTombstone(acl)) {
    return { kind: "deleted", seq: state.seq, by: acl.deleted.by };
  }
  if (!isACL(acl)) return { kind: "invalid" };
  const byPrincipal = acl as Record<string, Capability | undefined>;
  if (!hasConcreteOwner(byPrincipal)) return { kind: "invalid" };
  return { kind: "valid", acl: byPrincipal };
};

/**
 * The owner of `space` as the access list `engine` stores resolves it: the
 * space itself when its list names it `OWNER`, else the first other concrete
 * `OWNER` in sorted order, and `undefined` for a space whose list is missing
 * or invalid. {@link Server.resolveSpaceOwner} returns this, and a serving
 * loop holding its own connection to the store reads it directly.
 */
export const resolveSpaceOwnerOf = (
  engine: Engine.Engine,
  space: string,
): string | undefined => {
  const state = readAclState(engine, space);
  return state.kind === "valid" ? aclOwner(state.acl, space) : undefined;
};

const commitTouchesAclDoc = (
  operations: readonly Operation[],
  space: string,
): boolean => {
  const id = aclDocId(space);
  return operations.some((operation) =>
    "id" in operation && operation.id === id
  );
};

/**
 * A transact refused inside its write transaction, which rolls the
 * transaction back; `refusal` is the error the transact answers with.
 */
class CommitRefusal extends Error {
  readonly #refusal: V2Error;

  /** Constructs an instance answering with `refusal`. */
  constructor(refusal: V2Error) {
    super(refusal.message);
    this.#refusal = refusal;
  }

  /** The error the transact answers with. */
  get refusal(): V2Error {
    return this.#refusal;
  }
}

/**
 * Whether `commit` sets `space`'s ACL document to a value that claims to be
 * a deletion tombstone, a plain object with a `deleted` field, which INV-15's
 * rule decides rather than the list's validity.
 */
const isDeletionAttempt = (space: string, commit: ClientCommit): boolean => {
  const id = aclDocId(space);
  return commit.operations.some((operation) => {
    if (operation.op !== "set" || operation.id !== id) return false;
    const value = operation.value?.value;
    return isFabricPlainObject(value) && Object.hasOwn(value, "deleted");
  });
};

/**
 * The refusal of `commit`, which touches `space`'s ACL document, under
 * INV-12's shape clauses, or `null` when it is a single whole-document,
 * space-scoped `set` of that document on the default branch.
 */
const aclCommitShapeRefusal = (
  space: string,
  commit: ClientCommit,
): V2Error | null => {
  if (commit.branch !== undefined && commit.branch !== "") {
    return toError(
      "ProtocolError",
      "ACL mutations are only valid on the default branch",
    );
  }
  if (commit.operations.length !== 1) {
    return toError(
      "ProtocolError",
      "ACL mutations must be an ACL-only commit",
    );
  }
  const operation = commit.operations[0];
  if (
    operation.op !== "set" ||
    operation.id !== aclDocId(space) ||
    (operation.scope !== undefined && operation.scope !== "space")
  ) {
    return toError(
      "ProtocolError",
      "ACL mutations must replace the space-scoped ACL document",
    );
  }
  return null;
};

/**
 * The facts a space's genesis commit may declare beside its access list, each
 * with the validator its value is held to and the words its refusals use. A
 * session declares the same fact in its descriptor, and the commit carries it
 * under the same name.
 */
const GENESIS_DECLARATIONS = [
  {
    field: "genesisRoot",
    isValid: isGenesisRoot,
    invalid: "Invalid genesis root reservation",
    declared: "A root reservation",
    sealed: "The genesis root",
    intent: "root",
  },
  {
    field: "spaceKind",
    isValid: isSpaceKind,
    invalid: "Invalid space kind",
    declared: "A space kind",
    sealed: "The space kind",
    intent: "space kind",
  },
] as const;

/**
 * Whether `commit`, made as `principal`, is the genesis of `space` signed by
 * the space's own key: the first commit the space holds, on the default
 * branch, and nothing but a `set` of the space-scoped access list to a valid
 * list naming a concrete owner.
 */
const isSpaceKeyAclGenesis = (
  engine: Engine.Engine,
  space: string,
  principal: string | undefined,
  commit: ClientCommit,
): boolean =>
  principal === space && Engine.serverSeq(engine) === 0 &&
  commit.operations.length === 1 && commit.operations[0].op === "set" &&
  commit.operations[0].id === aclDocId(space) &&
  (commit.operations[0].scope === undefined ||
    commit.operations[0].scope === "space") &&
  (commit.branch === undefined || commit.branch === "") &&
  isACL(commit.operations[0].value?.value) &&
  hasConcreteOwner(commit.operations[0].value?.value);

/** Extract the table name from a SQLite "no such table: <name>" error, or
 *  undefined if the error is not that shape. SQLite reports the *unquoted* name,
 *  which may itself contain spaces or dots (e.g. `CREATE TABLE "my notes"`), so
 *  we take the whole remainder of the message. A dotted name is the table's
 *  whole name, never a schema and a table: the statement guard refuses a
 *  schema-qualified reference before the read, so `main.notes` here names a
 *  table literally called `main.notes`, and the result matches a
 *  declared-table key exactly. */
function missingTableName(error: unknown): string | undefined {
  const match = /no such table:\s*(.+)$/i.exec(describeFailure(error));
  return match === null ? undefined : match[1].trim();
}

/** Whether `name` matches a declared table key, using the SAME case-folding
 *  SQLite uses to resolve table identifiers: **ASCII-only** (A–Z ↔ a–z). A
 *  full-Unicode `toLowerCase()` would over-match — SQLite treats e.g. `Ü` and
 *  `ü` as distinct tables, so folding them together here would mask a genuine
 *  "no such table" error as an empty result. */
function isDeclaredTable(
  tables: Record<string, unknown> | undefined,
  name: string,
): boolean {
  if (tables === undefined) return false;
  if (Object.prototype.hasOwnProperty.call(tables, name)) return true;
  const asciiFold = (value: string): string =>
    value.replace(/[A-Z]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) + 32));
  const lowered = asciiFold(name);
  for (const key of Object.keys(tables)) {
    if (asciiFold(key) === lowered) return true;
  }
  return false;
}

/**
 * Returns why a session may not create a branch named `name`, or `undefined`
 * when it may. The server builds the keys of a session's graphs and of its
 * sync cache from branch names, so a name that carries a control character,
 * or that begins as one of those keys does, could stand for another entry
 * there.
 */
const refusedBranchName = (name: string): string | undefined =>
  // deno-lint-ignore no-control-regex
  /[\u0000-\u001f\u007f]/.test(name)
    ? "a branch name must not hold a control character"
    : name.startsWith("view-demand:") || name.startsWith("view-support:")
    ? "a branch name must not begin with `view-demand:` or `view-support:`"
    : undefined;

const respondTypedError = <Result>(
  requestId: string,
  error: V2Error,
): ResponseMessage<Result> => ({
  type: "response",
  requestId,
  error,
});

const sessionKey = (space: string, sessionId: string): string =>
  `${space}\0${sessionId}`;

/**
 * Most parts a session may hold of a watch set staged in parts before the
 * part that applies it, 64 of the routed client's 1 MiB parts, and most
 * characters of their messages a connection may hold over every set its
 * sessions are staging. A direct client bounds each part by the slot limit on
 * a message alone, so these bound its staged sets. The characters are bounded
 * per connection, not per set, since a connection may stage a set for each of
 * its sessions: the routed quotas count watch IDs, views and holdings, not
 * characters. Sets a connection stages at once share the bound, so a client
 * staging sets that together pass it has a part refused.
 */
const MAX_STAGED_WATCH_SET_PARTS = 64;
const MAX_STAGED_WATCH_SET_CHARACTERS = 64 * 1024 * 1024;

/** Whether an invitation service result is a redemption's receipt. */
const isRedeemReceipt = (
  result: InviteResult["result"],
): result is RedeemReceipt => !Array.isArray(result) && "outcome" in result;

/** The response refusing a `space.invite` request with the service's `code`. */
const spaceInviteRefusal = (
  requestId: string,
  code: string,
): ResponseMessage<never> => ({
  type: "response",
  requestId,
  error: {
    name: "SpaceInviteRefusal",
    message: `The invitation service refused the request: ${code}`,
    code,
  },
});

/**
 * The response refusing a `session.open` or a commit whose naming mode INV-16
 * does not admit to its space: a `SessionRevokedError` carrying
 * `clientUpdateRequired`, which a client keeps across mounts and never
 * retries, since only a runtime of the other mode is admitted.
 */
const instanceNamingRefusal = <Result>(
  requestId: string,
  message: string,
): ResponseMessage<Result> =>
  respondTypedError<Result>(requestId, {
    ...toError("SessionRevokedError", message),
    clientUpdateRequired: true,
  });

/**
 * The message of the refusal INV-16 gives a positional session's open of, or
 * commit to, `space` once the space is marked.
 */
const markedSpaceRefusalMessage = (space: string): string =>
  `Space ${space} holds data written with instance names, which this ` +
  "runtime does not use";

/** The response refusing a `pattern.lifecycle` request for `code`. */
const patternLifecycleRefusal = (
  requestId: string,
  code: string,
  message: string,
): ResponseMessage<never> => ({
  type: "response",
  requestId,
  error: { name: "PatternLifecycleRefusal", message, code },
});

/** The response refusing a `served` request for `code`. */
const servedRequestRefusal = (
  requestId: string,
  code: string,
  message: string,
): ResponseMessage<never> => ({
  type: "response",
  requestId,
  error: { name: "ServedRequestRefusal", message, code },
});

/**
 * The refusal of a request from `principal`, a delegating peer that only reads
 * on this server (04-protocol.md §4.3.13).
 */
const readOnlyPeerRefusal = (principal: string): V2Error =>
  toError(
    "AuthorizationError",
    `Principal ${principal} is a delegating peer, which only reads on this ` +
      "server (04-protocol.md §4.3.13)",
  );

/**
 * A transport's sender. `payload`, when given, is `message` already encoded,
 * which the transport sends instead of encoding it again.
 */
type Send = (message: ServerMessage, payload?: string) => void;

type PublishTransactVerdict = (
  response: ResponseMessage<Engine.AppliedCommit>,
) => void;

/**
 * Sends a session's frame, called in the same synchronous step that records
 * what the frame carries as delivered to the session. A later frame leaves out
 * the `cid:` documents that record says the session holds, so no other frame
 * of the session may reach the wire between that step and this frame
 * (docs/specs/memory-v2/04-protocol.md, section 4.3.6). It is called at most
 * once, and only for a frame that carries documents. A refusal, and a frame
 * that carries none, comes back as the caller's return value. A connection's
 * function holds a failed send until the caller has returned, so that the
 * failure is not taken for one of the caller's own; a caller that wraps it may
 * still throw for reasons of its own before it sends anything.
 */
type PublishFrame<M> = (message: M) => void;

type TransactDecision = {
  response: ResponseMessage<Engine.AppliedCommit>;

  /** Whether the engine decided the commit, and so reported it to the
   * server's commit observer; false for one refused before reaching it. */
  engineDecided: boolean;
};

type SessionOpenAuthContext = {
  audience: string;
  challenge: SessionOpenChallenge;
};

/** A challenge issued to a connection, and the keys that have signed it. */
type ConnectionChallengeState = {
  expiresAt: number;

  /** Issuers whose `connection.auth` over this challenge was accepted. */
  acceptedFor: Set<string>;
};

type SessionOpenChallengeState = SessionOpenChallenge & {
  consumed: boolean;
};

/**
 * A request the server serves on a space's default branch alone: listing or
 * probing entity ids, a pattern-lifecycle verb, resolving an event's
 * attention, and a crossing to the space's owner.
 */
type DefaultBranchRequest = Extract<
  ClientMessage,
  {
    type:
      | "entity-id.list"
      | "entity-id.exists"
      | "pattern.lifecycle"
      | "event.attention.resolve"
      | "served";
  }
>;

type SessionHandle = {
  space: string;
  sessionId: string;

  /**
   * The authenticated principal the session was opened as by name, and the
   * unix second the lease it lives under runs out at; both absent for a
   * session a signed open opened. The lease is the principal's as it stood
   * when the session opened or the principal last renewed, and a release of
   * the principal leaves it standing.
   */
  principal?: string;
  leaseEnd?: number;

  /**
   * The unix second the proof chain the session's open presented stops
   * holding (04-protocol.md §4.5.1, "Proof chains"); absent for a session
   * opened without a chain, or with one that does not expire. Past it the
   * session is refused every request and sent nothing, since the grant it
   * acts under came from the chain and the chain is gone; unlike a lease,
   * nothing renews it short of a new open with a fresh chain.
   */
  delegationEnd?: number;
};

/** Kind of the LAST operation an origin commit applied to a doc — decides the
 * own-write echo shape at flush (CT-1965): `set`/`delete` heads are elided
 * (the writer provably holds their outcome), `patch` heads ride the frame as
 * full post-apply documents unless the origin's `base` shows the writer
 * reaches them by replay, and `derived` heads, which the engine wrote from
 * the commit rather than the writer supplying them, always ride it. */
type DirtyOp = "set" | "patch" | "delete" | "derived";

type DirtyOrigin = {
  sessionId: string;
  seq: number;
  op: DirtyOp;

  /**
   * For a `patch` head, what the writing session's replica replays its own
   * patches over to reach the head, when that is known. A number is the seq of
   * the revision that precedes the unbroken run of the session's own patches
   * ending at `seq`: a session that holds that revision reaches the head by
   * replaying the patches it sent, so the head is left out of its frame. The
   * value `own-write` says the run follows the session's own `set` or
   * `delete` in the same dirty batch, whose outcome the session holds without
   * a frame. Absent, nothing shows the session can reach the head, and the
   * head rides the frame.
   */
  base?: number | "own-write";
};

/**
 * One admitted commit as the serving loop's in-process feed sees it
 * (serving-loop.md §1 planes (b)/(d)): class + holder for the self-echo
 * skip and activation routing, the written doc INSTANCES for dirtiness.
 * Ids and scope keys only — values travel on the ordinary session-sync
 * path; this record never crosses the wire.
 */
export type AdmittedCommitNotice = {
  space: string;
  seq: number;
  class: CommitClass;
  holder?: string;
  sessionId: string;
  writes: Array<{ id: string; scopeKey: ScopeKey }>;

  /** Phase 3 (events-down): the commit's admitted event appends —
   * serving-loop.md §3's "if c.class == event-append: enqueue for
   * handler processing" classification input. Ids only (the sidecar
   * doc instance + the eventId); the SpaceServer's drain reads the
   * stamped entries from the store, never from this record. */
  eventAppends?: Array<{
    id: string;
    scopeKey: ScopeKey;
    eventId: string;
    retryOf?: string;
  }>;

  /** The EXPLICIT WARM REQUEST (serving-loop.md §1's third activation
   * trigger; RULED 2026-08-21): set only by the serving-side
   * provisioning path — a wave's foreign provisioning batch reported
   * through `noteExecutorCommit` — when this authored commit STAGED
   * SETUP into another space (protocol.md §2b's sanctioned crossing).
   * The host activates the target on it even with no live session and
   * no events (the deliberate, scoped signal the notify-only admission
   * hook is not — T11.Q7's write-alone parking stays as designed), and
   * the target's serving loop takes the commit's `writes` as
   * identity-less warm demand so the staged setup derives. Never set on
   * client transacts, system writes, or event deliveries. */
  warm?: true;
};

/**
 * A served run's change to a space's access list, as the serving loop hands
 * it to {@link Server.checkServedAclChange} and
 * {@link Server.commitServedAclChange}. The run is a handler run delivering a
 * durable stream entry, and the change is made under its delegated carriage
 * (protocol.md §2's delegated row).
 */
export type ServedAclChange = {
  /** The space whose access list changes. */
  space: string;

  /** The carried actor: the event's actor, whom the change is made as. */
  actingPrincipal: string;

  /** The carried actor's session, where the event names one. */
  actingSession?: string;

  /**
   * The grant the change is admitted under, which names the event:
   * `event-consequence:<eventId>`.
   */
  capabilityRef: string;

  /** The durable stream entry the run delivers, which `capabilityRef` names. */
  sourceEvent: { space: string; sidecarId: string; eventId: string };

  /**
   * Returns the access list the change leaves, given the stored list's value
   * (`undefined` for a space with no list). It throws to refuse the change,
   * and the refusal names what it threw.
   */
  change: (stored: unknown) => ACL;
};

/**
 * What {@link Server.checkServedAclChange} and its commit decide. A refusal
 * carries `deleted` when the space whose list the change names is deleted
 * (INV-15).
 */
export type ServedAclChangeVerdict =
  | { readonly refused: string; readonly deleted?: true }
  | { readonly admitted: true; readonly seq?: number };

/**
 * The ExecutorHost's in-process observer (serving-loop.md §1's wiring):
 * plane (b) — `commitAdmitted` is the admission-side activation hook (an
 * authored admission into a space with no live SpaceServer notifies the
 * host; never a poll) — and the activation-on-session-open trigger
 * (`sessionOpened`). Observer errors are shielded: admission never fails
 * because an observer threw.
 */
export type ServerExecutionObserver = {
  commitAdmitted?: (notice: AdmittedCommitNotice) => void;
  sessionOpened?: (space: string) => void;

  /** A session's WATCH SET changed (`session.watch.set` / `.add`) —
   * demand may have changed (server-execution v2 fan-out stage B, design
   * §A's arrival re-arm: a demander's FIRST watch of a root whose nodes
   * already narrowed must reach the SpaceServer's demand pass without
   * waiting for the next input; the session-open trigger fires before
   * any watch exists). Edge-triggered and cheap; the host wakes an
   * active loop's demand pass, nothing else. `principal` is the changed
   * session's principal (undefined for anonymous), and `servingOwn` says
   * whether it is a serving loop's own session (`SessionState.servingOwn`),
   * so the host can DROP the serving runtime's OWN loopback session — the
   * service principal's tracked-set growth is the serving graph's own
   * reads, not client demand, and must neither wake the loop nor count in
   * `pushGrowthWakes` (W1 review MINOR-4) — and keep a client's session
   * signed with the service's key. `sessionId` names the changed session
   * where the change is one session's, so a mirror of the demand set can
   * re-read that session's share alone. `notDemand` says whether the
   * session declared that it is not demand (`SessionState.notDemand`),
   * which the host drops as it drops the loop's own. */
  demandChanged?: (
    space: string,
    reason?: DemandChangeReason,
    principal?: string,
    sessionId?: string,
    servingOwn?: true,
    notDemand?: true,
  ) => void;

  /**
   * `space`'s currency index changed from outside its serving loop
   * (serving-loop.md §3b): a space it reads told it of a change, or a
   * request the memory server made of the index for another space marked a
   * slice here. A loop that holds a root unstarted judges it again.
   */
  currencyChanged?: (space: string) => void;

  /**
   * A session's VIEW SET was set: a `session.watch.set` carried views,
   * which is the one message that registers, revises or withdraws them.
   * Fires beside the `demandChanged` the same message raises, and only
   * then: a watch set without views leaves the session's views as they
   * are, and a mirror of `viewInterestsForSpace` can hold its list across
   * every such message.
   */
  viewsChanged?: (space: string, sessionId: string) => void;

  /**
   * A session opened, resumed, detached or removed on this server, as
   * {@link SessionLifecycleEvent} describes it. Installing an observer that
   * has this replays every session the server then holds, so a host that
   * mirrors the sessions starts from the whole set. For an open, it fires
   * before `sessionOpened` does.
   */
  sessionChanged?: (event: SessionLifecycleEvent) => void;
};

/** (d′): why `demandChanged` fired — `watch` (the pre-existing
 * `session.watch.set` / `.add` sites) or `push-growth` (design §2.8 flag
 * 2: a push pass GREW a session's tracked set — a newly reachable doc
 * entered the closure through the tracker's re-traversal). */
export type DemandChangeReason = "watch" | "push-growth";

/** (d′): one row of a space's demand set (design §2.1's
 * definition; the successor of `watchedRootsForSpace`'s rows): an
 * INSTANCE a client session TRACKS, with the demanding pair. */
export type DemandedInstanceRow = {
  id: string;
  scope: CellScope;
  scopeKey: ScopeKey;
  identity?: { readonly principal?: string; readonly sessionId?: string };

  /** True when the row is a watch ROOT of its session (the structure
   * load's input). */
  root: boolean;

  /**
   * True when the document the session was sent for the row is one of a
   * piece's values (`trackedAndPieceKeysFromEntries()`), so that a serving
   * loop can start the piece it belongs to though no watch names it as a
   * root: a piece reached only through a data link (design §2.8 flag 4).
   */
  piece?: true;

  /**
   * True when the row is marked `piece` and the document the session was
   * sent for it holds no value: the piece has not written one, or derived
   * `undefined`. A serving loop starts a stopped piece from such a
   * `computed:` document until the piece has derived it, where it otherwise
   * leaves the document to the store (serving-loop.md §1, "A computed
   * document a demand names").
   */
  valueless?: true;

  /**
   * For a row another space carried here (`Server.setCarriedDemand()`),
   * the client session it is carried for and the space that session is
   * of. A serving loop that carries the row's pair on names this origin
   * again. Absent on a row of a session of this space.
   */
  origin?: { readonly space: string; readonly sessionId: string };
};

/**
 * A demand carried into a space from another (serving-loop.md §3b): an
 * instance of the space that a run in a reading space read under the actor
 * of the session `origin` names. The space's demand set holds it as a row
 * of that session's pair, as if the session watched the instance there.
 */
export type CarriedDemandRow = {
  id: string;
  scope: CellScope;
  scopeKey: ScopeKey;

  /**
   * The client session the demand is carried for, and the space it is a
   * session of. The row stands while that session does.
   */
  origin: {
    readonly space: string;
    readonly sessionId: string;
  };
};

/** The demand carried for one origin session from one reading space. */
type CarriedSession = {
  /** The id the space's demand set and session mirror hold it under. */
  readonly sessionId: string;
  readonly origin: CarriedDemandRow["origin"];
  readonly principal: string | undefined;
  readonly share: SessionDemand;
};

/**
 * The id a carried demand is held under among a space's sessions, which
 * is not one a client's session is opened under.
 */
const carriedSessionId = (
  reader: string,
  origin: CarriedDemandRow["origin"],
): string => `carried\0${reader}\0${origin.space}\0${origin.sessionId}`;

/**
 * One client session's share of a space's demand set: its
 * `DemandedInstanceRow`s, keyed by instance key (`toDirtyKey(id, scopeKey)`).
 * The server replaces the object whenever the session's demand may have
 * changed and hands back the same object while it has not, so a consumer that
 * kept the object it last read can tell an unchanged session by identity
 * alone. Neither the object nor its rows may be mutated.
 */
export type SessionDemand = {
  /** The session the rows belong to. */
  readonly sessionId: string;

  /** The session's rows, keyed by instance key. */
  readonly rows: ReadonlyMap<string, Readonly<DemandedInstanceRow>>;
};

const addOperationWatchTrackedIds = (
  trackedIds: Set<string>,
  watches: readonly WatchSpec[],
  identity: { principal?: string; sessionId: string },
): Set<string> => {
  for (const watch of watches) {
    if (watch.kind === "operation") {
      trackedIds.add(
        toDirtyKey(
          watch.query.id,
          resolveScopeKey(watch.query.scope, identity),
        ),
      );
    }
  }
  return trackedIds;
};

const graphWatchRoots = (watches: readonly WatchSpec[]) =>
  watches
    .filter((watch) => watch.kind !== "operation")
    .flatMap((watch) => watch.query.roots);

type ReadAdmissionRoot = {
  id: string;
  scope?: CellScope;
  entityScopeKey?: ScopeKey;
};

const watchReadRoots = (
  watches: readonly WatchSpec[],
): ReadAdmissionRoot[] => {
  const roots: ReadAdmissionRoot[] = [];
  for (const watch of watches) {
    if (watch.kind === "operation") {
      roots.push({
        id: watch.query.id,
        ...(watch.query.scope === undefined
          ? {}
          : { scope: watch.query.scope }),
      });
    } else {
      for (const root of watch.query.roots) roots.push(root);
    }
  }
  return roots;
};

const graphWatchRootQueries = (watches: readonly WatchSpec[]) =>
  watches
    .filter((watch) => watch.kind !== "operation")
    .flatMap((watch) =>
      watch.query.roots.map((root) => ({
        branch: watch.query.branch ?? "",
        root,
      }))
    );

/**
 * A failure to hand a message to the host's send, carrying what failed as its
 * cause. It is a failure of the connection, not of whatever request the message
 * answers: a commit whose verdict could not be delivered is already applied, so
 * the connection closes and the client's replay is answered from the record.
 */
class DeliveryError extends Error {
  /** Constructs an instance for the delivery failure `cause`. */
  constructor(cause: unknown) {
    super(
      cause instanceof Error ? cause.message : "Memory message delivery failed",
      { cause },
    );
    this.name = "DeliveryError";
  }
}

/** What `Server.connect()` is told about the peer. */
export type ServerConnectOptions = {
  /**
   * The peer runs in the process that holds the server: the serving loop's
   * own sessions, over the in-process transport or the worker's port. A
   * connection from another process, a client's or a sibling serving
   * process's, leaves it unset.
   */
  inProcess?: boolean;

  /**
   * The process-instance component of the lease holder the peer's host
   * acquires under (`executionLeaseHolder`), where the peer is a serving
   * worker started with a component of its own. Absent, the component this
   * realm mints holders with.
   */
  leaseHolderInstance?: string;
};

class Connection {
  #ready = false;
  #closed = false;
  #syncSchemaTable = false;
  #syncLabelTable = false;
  #commitLabelTable = false;
  #groupedCommitReads = false;

  /** Whether both peers advertised `syncCidReferencesV1`. */
  #syncCidReferences = false;

  /**
   * The bounds a sync is split to fit, when the transport bounds its
   * messages and both peers advertised `syncPartsV1`.
   */
  #syncPartBounds: PartLimits | undefined;
  #stableExpressionResultIds = false;
  #admissionNotice = false;
  #elidedVerdicts = false;

  /**
   * By session, the effects that were to be sent while a response's sync
   * was going out to the session in parts across turns
   * (`#sendSyncInParts()`), in order. They go once the last of those parts
   * has, so that the session's syncs reach the wire in the order they were
   * recorded as delivered (04-protocol.md, section 4.3.6). A session has an
   * entry only while such parts are still to go. No response carrying a sync
   * for the session arises meanwhile: the session's own requests wait for
   * the handling of the one whose sync is going out.
   */
  #heldEffects = new Map<string, SessionEffectMessage[]>();
  #sessions = new Map<string, SessionHandle>();
  /** The keys of this connection's sessions that their space's deletion
   *  revoked. A deleted space opens no session again, so a key enters once
   *  and the set holds no more than the sessions the connection opened. */
  #deletedSessions = new Set<string>();
  #sessionOpenChallenge: SessionOpenChallengeState | null = null;
  #routedOwns: ((space: string) => boolean) | undefined;
  #routedExpiries = new Map<string, ReturnType<typeof setTimeout>>();

  /**
   * By session, the watch set it is sending in staged parts: its name, the
   * set its parts so far make, how many parts and their messages'
   * characters, until the part without `more` applies it. A connection's
   * staged sets end with it, and a session's when it leaves the connection,
   * opens again, or sends another watch mutation, unless that one is refused
   * unread or for a lapsed lease; see `#endStagedWatchSet`.
   */
  #stagedWatchSets = new Map<
    string,
    {
      stage: string;
      request: WatchSetRequest;
      parts: number;
      characters: number;
    }
  >();
  /** The characters of every set in `#stagedWatchSets`, summed. */
  #stagedCharacters = 0;

  /** Every unexpired challenge issued on this connection, oldest first. */
  #challenges = new Map<string, ConnectionChallengeState>();

  /**
   * The principals `connection.auth` has authenticated and nothing released,
   * each with the unix second its lease runs out at.
   */
  #principals = new Map<string, { leaseEnd: number }>();

  /**
   * Settles once every frame that names no space, and every frame handed
   * over before the last of those, has been handled.
   */
  #receiving: Promise<void> = Promise.resolve();

  /**
   * Per space, settles once every frame handed over for it so far has been
   * handled. A space with no frame in flight has no entry.
   */
  #receivingBySpace = new Map<string, Promise<void>>();

  #pendingReceives = 0;
  #receiveIdle: PromiseWithResolvers<void> | null = null;

  /**
   * The request ids a response has gone out for, each kept until its frame's
   * handling ends, so that a request is answered once: a failure after its
   * response left is not answered again on the same id. A frame whose failure
   * is left to the host keeps its id, which no later request shares.
   */
  #answered = new Set<string>();

  readonly #server: Server;
  readonly #sendRaw: Send;
  readonly #syncPartLimits: PartLimits | undefined;
  readonly #inProcess: boolean;
  readonly #leaseHolderInstance: string | undefined;

  /** The most slots a message from this connection's client may stand for. */
  get #slotLimit(): number {
    return this.#server.options.untrustedMessageSlots ??
      MAX_UNTRUSTED_MESSAGE_SLOTS;
  }

  constructor(
    readonly id: string,
    server: Server,
    sendRaw: Send,
    routedOwns?: (space: string) => boolean,
    syncPartLimits?: PartLimits,
    inProcess = false,
    leaseHolderInstance?: string,
  ) {
    this.#server = server;
    this.#sendRaw = sendRaw;
    this.#routedOwns = routedOwns;
    this.#syncPartLimits = syncPartLimits;
    this.#inProcess = inProcess;
    this.#leaseHolderInstance = leaseHolderInstance;
  }

  /**
   * Sends `message`, splitting the sync it carries when the peer takes a sync
   * in parts and its encoding exceeds the transport's bounds. A response's
   * `session` names the session its later parts go to; an effect names its
   * own, and a response without one is sent whole.
   *
   * With `yielding`, a sync of more than one part goes out with the thread
   * given up between its parts: the first part is sent before this returns,
   * and the promise returned settles once the last has gone, or rejects with
   * the `DeliveryError` of the part that failed. An effect for a session
   * whose sync is still going out that way is held until it has.
   */
  #send(
    message: ServerMessage,
    session?: SyncPartSession,
    yielding?: WatchWalkYield,
  ): Promise<void> | void {
    if (message.type === "response") this.#answered.add(message.requestId);
    if (this.#heldEffects.size > 0 && this.#hold(message)) return;
    try {
      const limits = this.#syncPartBounds;
      const target = message.type === "session/effect"
        ? { space: message.space, sessionId: message.sessionId }
        : session;
      if (
        limits === undefined || target === undefined ||
        serverMessageSync(message) === undefined
      ) {
        this.#transmit(this.#prepare(message));
        return;
      }
      if (yielding !== undefined) {
        return this.#sendSyncInParts(message, target, limits, yielding);
      }
      const prepared = this.#prepare(message);
      const encodeStart = performance.now();
      // A sync too long to encode whole is not yet undeliverable: its parts
      // are encoded alone, and only an entry the engine cannot encode alone
      // fails, as it would whole.
      const payload = encodeUnlessTooLong(prepared);
      const fits = payload !== undefined &&
        payloadFits(payload, wholeLimits(limits));
      timing.time(encodeStart, "memory", "response", "encode");
      if (fits) {
        this.#transmit(prepared, payload);
        return;
      }
      const splitStart = performance.now();
      const parts = encodeSyncParts(
        message,
        prepared,
        payload,
        target,
        limits,
        (part) => this.#prepare(part),
      );
      timing.time(splitStart, "memory", "response", "split");
      // The parts go to the transport in one synchronous pass, so that no
      // other message of this connection's comes between them, and only once
      // all are prepared, so that a part that cannot be prepared sends none.
      for (const [partPrepared, partPayload] of parts) {
        this.#transmit(partPrepared, partPayload);
      }
    } catch (cause) {
      throw new DeliveryError(cause);
    }
  }

  /**
   * Helper for `#send()`, which holds `message` where it is an effect for a
   * session whose sync is still going out in parts, and returns whether it
   * did.
   */
  #hold(message: ServerMessage): boolean {
    if (message.type !== "session/effect") return false;
    const held = this.#heldEffects.get(
      sessionKey(message.space, message.sessionId),
    );
    held?.push(message);
    return held !== undefined;
  }

  /**
   * Helper for `#send()`, which sends the sync `message` carries in parts of
   * at most `yielding.syncPartBytes`, each cut, prepared and encoded as it
   * goes (`encodeSyncPartsLazily()`). The first part is sent here. Where
   * more follow, the session's effects are held from here on, and the
   * promise returned settles once the rest have gone.
   */
  #sendSyncInParts(
    message: ServerMessage,
    target: SyncPartSession,
    limits: PartLimits,
    yielding: WatchWalkYield,
  ): Promise<void> | void {
    const parts = encodeSyncPartsLazily(
      message,
      target,
      {
        bytes: Math.min(
          limits.bytes,
          yielding.syncPartBytes ?? DEFAULT_YIELDED_SYNC_PART_BYTES,
        ),
        values: limits.values,
      },
      (part) => this.#prepare(part),
    );
    const [prepared, payload] = parts.next().value!;
    this.#transmit(prepared, payload);
    if (serverMessageSync(prepared)?.more !== true) return;
    const key = sessionKey(target.space, target.sessionId);
    this.#heldEffects.set(key, []);
    return this.#sendLaterParts(parts, target, key, yielding);
  }

  /**
   * Helper for `#sendSyncInParts()`, which sends the parts after the first,
   * giving up the thread before each, and then the session's effects held
   * meanwhile. It stops once the connection has closed or no longer serves
   * the session, whose client then has a sync it never completes and drops
   * with the connection. An effect follows only a sync whose last part has
   * gone: after one that stopped or failed part way, a client would take the
   * effect for its next part, so the effects held are not sent.
   */
  async #sendLaterParts(
    parts: Generator<[ServerMessage, string], void, void>,
    { space, sessionId }: SyncPartSession,
    key: string,
    { turn = yieldToEventLoop }: WatchWalkYield,
  ): Promise<void> {
    let complete = false;
    try {
      for (;;) {
        await turn();
        if (this.#closed || this.#shouldSuppressSessionSend(space, sessionId)) {
          return;
        }
        try {
          const [prepared, payload] = parts.next().value!;
          this.#transmit(prepared, payload);
          if (serverMessageSync(prepared)?.more !== true) {
            complete = true;
            return;
          }
        } catch (cause) {
          throw new DeliveryError(cause);
        }
      }
    } finally {
      const held = this.#heldEffects.get(key)!;
      this.#heldEffects.delete(key);
      for (const effect of held) this.#releaseHeldEffect(effect, complete);
    }
  }

  /**
   * Helper for `#sendLaterParts()`, which lets go of an effect it held as the
   * fan-out that built it would have: with `send`, it goes to a session the
   * connection still serves, and one that cannot go, or is not to, is rolled
   * back, so that a later pass builds it again. One for a session the
   * connection no longer serves is dropped.
   */
  #releaseHeldEffect(effect: SessionEffectMessage, send: boolean): void {
    const { space, sessionId } = effect;
    if (this.#closed) {
      this.#server.rollbackUndeliveredSync(space, sessionId, effect);
      return;
    }
    if (this.#shouldSuppressSessionSend(space, sessionId)) return;
    if (send) {
      try {
        this.#send(effect);
        return;
      } catch (error) {
        console.warn(
          "memory v2: sync send failed; delivery state rolled back for recomputation",
          error,
        );
      }
    }
    this.#server.rollbackUndeliveredSync(space, sessionId, effect);
  }

  /** Helper for `#send()`, which applies the negotiated table encodings. */
  #prepare(message: ServerMessage): ServerMessage {
    let prepared = message;
    // First, so the tables below never walk a body the frame leaves out.
    if (this.#syncCidReferences) {
      const referenceStart = performance.now();
      prepared = referenceServerMessageSchemaDocuments(
        prepared,
        lookupSchemaDocument,
      );
      timing.time(referenceStart, "memory", "response", "prepareReferences");
    }
    if (this.#syncLabelTable) {
      const labelStart = performance.now();
      prepared = compressServerMessageLabels(prepared);
      timing.time(labelStart, "memory", "response", "prepareLabels");
    }
    if (this.#commitLabelTable) {
      const commitLabelStart = performance.now();
      prepared = compressServerMessageCommitLabels(prepared);
      timing.time(
        commitLabelStart,
        "memory",
        "response",
        "prepareCommitLabels",
      );
    }
    const schemaStart = performance.now();
    if (this.#syncSchemaTable) {
      prepared = compressServerMessageSchemas(prepared);
    }
    timing.time(schemaStart, "memory", "response", "prepareSchemas");
    return prepared;
  }

  /** Helper for `#send()`, which hands one prepared message to the transport. */
  #transmit(prepared: ServerMessage, payload?: string): void {
    const sendStart = performance.now();
    this.#sendRaw(prepared, payload);
    timing.time(sendStart, "memory", "response", "sendRaw");
  }

  /** Whether the peer declared the expression result identity contract. */
  get stableExpressionResultIds(): boolean {
    return this.#stableExpressionResultIds;
  }

  /** Whether both peers advertised `admissionNotice`. */
  get admissionNotice(): boolean {
    return this.#admissionNotice;
  }

  /** Whether both peers advertised `elidedVerdicts`. */
  get elidedVerdicts(): boolean {
    return this.#elidedVerdicts;
  }

  hasSession(space: string, sessionId: string): boolean {
    return this.#sessions.has(sessionKey(space, sessionId));
  }

  /**
   * Ends a session this connection holds: its handle and presence memberships
   * leave the connection, and the registry detaches it for its resume grace
   * period. `closed` says its client asked for the end with `session.close`,
   * which also ends its client demand at once (`SessionRegistry.close()`).
   * Routed sessions release their retained interests immediately.
   */
  closeSession(
    space: string,
    sessionId: string,
    { closed = false }: { closed?: boolean } = {},
  ): void {
    this.#sessions.delete(sessionKey(space, sessionId));
    this.#endStagedWatchSet(sessionKey(space, sessionId));
    this.#server.endPresenceForSession(space, sessionId, this.id);
    this.#server.detachSession(space, sessionId, this.id, { closed });
  }

  #shouldSuppressSessionSend(
    space: string,
    sessionId: string,
  ): boolean {
    // A session this connection no longer holds — closed, or revoked — is
    // sent nothing, whatever the ACL mode; under an active ACL, neither is
    // one another connection has taken over.
    return !this.allowsRoutedSession(space, sessionId) ||
      !this.hasSession(space, sessionId) ||
      (this.#server.isAclActive() &&
        !this.#server.isSessionAttached(space, sessionId, this.id));
  }

  #sendSessionResponse(
    space: string,
    sessionId: string,
    requestId: string,
    response: ServerMessage,
    yielding?: WatchWalkYield,
  ): Promise<void> | void {
    if (this.#shouldSuppressSessionSend(space, sessionId)) {
      // session/revoked is a lifecycle notification; it does not settle the
      // generic request promise. Always pair suppression of an in-flight RPC
      // result with a typed response error carrying the original request id.
      this.#send({
        type: "response",
        requestId,
        error: this.#deletedSessionRefusal(space, sessionId) ?? toError(
          "SessionRevokedError",
          "Session was revoked while the request was in flight",
        ),
      });
      return;
    }
    return this.#send(response, { space, sessionId }, yielding);
  }

  /**
   * The refusal of a command on the session `sessionId` on `space` when the
   * space's deletion revoked that session on this connection and the
   * connection is still routed to the space, and otherwise `null`. Every
   * command on such a session is refused as the space is, whether it was in
   * flight at the revocation or arrived after it (INV-15).
   */
  #deletedSessionRefusal(space: string, sessionId: string): V2Error | null {
    return this.#deletedSessions.has(sessionKey(space, sessionId)) &&
        (this.#routedOwns?.(space) ?? true)
      ? this.#server.deletedSpaceRefusalNow(space)
      : null;
  }

  addSession(
    space: string,
    sessionId: string,
    principal?: string,
    delegationEnd?: number,
  ): void {
    const key = sessionKey(space, sessionId);
    const existing = this.#sessions.get(key);
    if (existing !== undefined) {
      // Every open re-derives the chain's deadline, as the registry
      // re-derives the capability principal: a reopen with a later chain
      // moves it, and a reopen presenting no chain clears it.
      if (delegationEnd === undefined) {
        delete existing.delegationEnd;
      } else {
        existing.delegationEnd = delegationEnd;
      }
      return;
    }
    const lease = principal === undefined
      ? undefined
      : this.#principals.get(principal);
    this.#sessions.set(key, {
      space,
      sessionId,
      ...(principal === undefined || lease === undefined
        ? {}
        : { principal, leaseEnd: lease.leaseEnd }),
      ...(delegationEnd === undefined ? {} : { delegationEnd }),
    });
  }

  revokeSession(
    space: string,
    sessionId: string,
    reason: SessionRevokedMessage["reason"],
  ): void {
    const key = sessionKey(space, sessionId);
    this.#endStagedWatchSet(key);
    if (!this.#sessions.delete(key) || this.#closed) {
      return;
    }
    if (reason === "deleted") this.#deletedSessions.add(key);
    this.#server.reapAdmissionWaits();
    // A membership is admitted by the session it joined through, so losing
    // the session ends it.
    this.#server.endPresenceForSession(space, sessionId, this.id);
    this.#send({
      type: "session/revoked",
      space,
      sessionId,
      reason,
    });
  }

  /** Tells the peer that `principal` would now be admitted to `space`. */
  sendAdmissible(space: string, principal: string): void {
    this.#send({ type: "session/admissible", space, principal });
  }

  issueSessionOpenAuth(): SessionOpenAuthMetadata {
    const sessionOpen = this.#server.sessionOpenHandshake();
    this.#sessionOpenChallenge = {
      ...sessionOpen.challenge,
      consumed: false,
    };
    this.#rememberChallenge(sessionOpen.challenge);
    return sessionOpen;
  }

  /** Issues a challenge a `connection.auth` on this connection may sign. */
  issueConnectionChallenge(): SessionOpenChallenge {
    const { challenge } = this.#server.sessionOpenHandshake();
    this.#rememberChallenge(challenge);
    return challenge;
  }

  /** Whether `connection.auth` has authenticated `principal` here, and its
   *  lease has not run out. */
  hasPrincipal(principal: string): boolean {
    const held = this.#principals.get(principal);
    return held !== undefined && held.leaseEnd > this.#server.nowSeconds();
  }

  /**
   * Whether this connection holds the session of `space` named `sessionId`,
   * and its lease, if it lives under one, has not run out.
   */
  servesSession(space: string, sessionId: string): boolean {
    const handle = this.#sessions.get(sessionKey(space, sessionId));
    return !this.#closed && handle !== undefined &&
      !this.#leaseExpired(handle);
  }

  /** Whether the session lives under a lease that has run out. */
  #leaseExpired(handle: SessionHandle): boolean {
    return handle.leaseEnd !== undefined &&
      handle.leaseEnd <= this.#server.nowSeconds();
  }

  /** Whether the proof chain the session was opened with has expired. */
  #delegationEnded(handle: SessionHandle): boolean {
    return handle.delegationEnd !== undefined &&
      handle.delegationEnd < this.#server.nowSeconds();
  }

  /** Ends the authentication of `principal`, if it has one. */
  releasePrincipal(principal: string): void {
    this.#principals.delete(principal);
    this.#server.forgetAdmissionWaits(this.id, principal);
  }

  /** Whether this connection has closed. */
  get closed(): boolean {
    return this.#closed;
  }

  /** Whether this connection is bound to a verified Mode A context. */
  get routed(): boolean {
    return this.#routedOwns !== undefined;
  }

  /**
   * Whether the peer runs in the process that holds this server: the
   * serving loop's own sessions, over the in-process transport or the
   * worker's port (`ServerConnectOptions.inProcess`). A session over such a
   * connection serves the space whose lease its principal holds here
   * (protocol.md §2's read row).
   */
  get inProcess(): boolean {
    return this.#inProcess;
  }

  /**
   * The process-instance component of the lease holder this connection's
   * peer acquires under (`ServerConnectOptions.leaseHolderInstance`), or
   * `undefined` for the component this realm mints holders with.
   */
  get leaseHolderInstance(): string | undefined {
    return this.#leaseHolderInstance;
  }

  /** Whether this routed session still has its lease and fenced owner. */
  allowsRoutedSession(space: string, sessionId: string): boolean {
    if (this.#routedOwns === undefined) return true;
    const handle = this.#sessions.get(sessionKey(space, sessionId));
    return !this.#closed && this.#routedOwns(space) &&
      handle !== undefined && !this.#leaseExpired(handle);
  }

  /** Rechecks a routed open after any asynchronous admission work. */
  allowsRoutedOpen(space: string, principal: string | undefined): boolean {
    return this.#routedOwns === undefined ||
      (!this.#closed && this.#routedOwns(space) && principal !== undefined &&
        this.hasPrincipal(principal));
  }

  /** Admits a toolshed-verified link proof to this one ticketed connection. */
  admitRoutedPrincipal(principal: string, expiresAt: number): void {
    if (
      this.#routedOwns === undefined || expiresAt <= this.#server.nowSeconds()
    ) {
      throw authorizationError("Routed memory proof is expired or unbound");
    }
    this.admitPrincipal(
      principal,
      principal,
      { value: "", expiresAt },
      expiresAt,
    );
    const prior = this.#routedExpiries.get(principal);
    if (prior !== undefined) clearTimeout(prior);
    this.#routedExpiries.set(
      principal,
      setTimeout(() => {
        this.#routedExpiries.delete(principal);
        this.releasePrincipal(principal);
        for (const handle of [...this.#sessions.values()]) {
          if (handle.principal === principal && this.#leaseExpired(handle)) {
            this.revokeSession(handle.space, handle.sessionId, "unauthorized");
            this.#server.detachSession(handle.space, handle.sessionId, this.id);
          }
        }
      }, Math.max(0, (expiresAt - this.#server.nowSeconds()) * 1000)),
    );
  }

  /**
   * Holds a `connection.auth` to this connection's state and returns what its
   * signature is verified against, with the issuer it names. Throws an
   * `AuthorizationError`: permanent for a malformed invocation or another
   * audience, and retriable for a challenge this connection did not issue,
   * one that has expired, and one the issuer has already signed.
   */
  connectionAuthContext(
    message: ConnectionAuthRequest,
  ): SessionOpenAuthContext & { issuer: string } {
    const audience = this.#server.sessionOpenAudience();
    const invocation = isFabricPlainObject(message.invocation)
      ? message.invocation
      : null;
    if (invocation === null || typeof invocation.iss !== "string") {
      throw authorizationError("memory connection.auth requires authorization");
    }
    if (typeof invocation.aud !== "string") {
      throw authorizationError("memory connection.auth requires audience");
    }
    if (invocation.aud !== audience) {
      throw authorizationError("memory connection.auth audience mismatch");
    }
    if (typeof invocation.challenge !== "string") {
      throw authorizationError("memory connection.auth requires challenge");
    }
    const challenge = this.#challenges.get(invocation.challenge);
    if (challenge === undefined) {
      throw authorizationError("memory connection.auth challenge mismatch", {
        retriable: true,
      });
    }
    if (challenge.expiresAt <= this.#server.nowSeconds()) {
      throw authorizationError("memory connection.auth challenge expired", {
        retriable: true,
      });
    }
    if (challenge.acceptedFor.has(invocation.iss)) {
      throw authorizationError(
        "memory connection.auth challenge already used",
        { retriable: true },
      );
    }
    return {
      issuer: invocation.iss,
      audience,
      challenge: {
        value: invocation.challenge,
        expiresAt: challenge.expiresAt,
      },
    };
  }

  /**
   * Records that `issuer`'s `connection.auth` over `challenge` verified as
   * `principal`, which the connection's later requests may name until
   * `leaseEnd`; a principal already held has its lease replaced. Throws an
   * `AuthorizationError` when the connection already holds its limit of
   * principals and `principal` is not among them.
   */
  admitPrincipal(
    principal: string,
    issuer: string,
    challenge: SessionOpenChallenge,
    leaseEnd: number,
  ): void {
    if (
      !this.#principals.has(principal) &&
      this.#principals.size >= MAX_CONNECTION_PRINCIPALS
    ) {
      throw authorizationError(
        `memory connection holds its limit of ${MAX_CONNECTION_PRINCIPALS} ` +
          "authenticated principals; release one with `connection.release`",
      );
    }
    this.#challenges.get(challenge.value)?.acceptedFor.add(issuer);
    this.#principals.set(principal, { leaseEnd });
    // The sessions opened as the principal take the renewed lease, and one
    // whose lease had run out is evaluated again for whatever it missed. An
    // empty dirty batch schedules that pass: the lapsed session runs the
    // full evaluation it is marked for, and every other session of the
    // space evaluates as untouched.
    for (const handle of this.#sessions.values()) {
      if (handle.principal !== principal) continue;
      if (this.#leaseExpired(handle)) {
        this.#server.markSessionForFullResync(handle.space, handle.sessionId);
        this.#server.markSpaceDirty(handle.space, []);
      }
      handle.leaseEnd = leaseEnd;
    }
  }

  sessionOpenAuthContext(message: SessionOpenRequest): SessionOpenAuthContext {
    const audience = this.#server.sessionOpenAudience();
    const invocation = isFabricPlainObject(message.invocation)
      ? message.invocation
      : null;
    if (invocation === null || typeof invocation.aud !== "string") {
      throw authorizationError("memory session.open requires audience");
    }
    if (invocation.aud !== audience) {
      throw authorizationError("memory session.open audience mismatch");
    }

    const challenge = this.#sessionOpenChallenge;
    if (challenge === null) {
      throw authorizationError("memory session.open challenge unavailable", {
        retriable: true,
      });
    }
    if (challenge.consumed) {
      throw authorizationError("memory session.open challenge already used", {
        retriable: true,
      });
    }
    if (challenge.expiresAt <= this.#server.nowSeconds()) {
      throw authorizationError("memory session.open challenge expired", {
        retriable: true,
      });
    }
    if (typeof invocation.challenge !== "string") {
      throw authorizationError("memory session.open requires challenge");
    }
    if (invocation.challenge !== challenge.value) {
      throw authorizationError("memory session.open challenge mismatch", {
        retriable: true,
      });
    }

    return {
      audience,
      challenge: {
        value: challenge.value,
        expiresAt: challenge.expiresAt,
      },
    };
  }

  consumeSessionOpenChallenge(challenge: SessionOpenChallenge): void {
    if (this.#sessionOpenChallenge?.value === challenge.value) {
      this.#sessionOpenChallenge.consumed = true;
    }
  }

  /** Pushes one presence message to this connection's peer. */
  sendPresence(message: PresenceUpsertMessage | PresenceRemoveMessage): void {
    if (this.#closed) return;
    // A recipient whose proof chain has expired is sent nothing, as in the
    // delivery loop: the grant it joined under is gone, and its next request
    // ends it and its membership.
    const handle = this.#sessions.get(
      sessionKey(message.space, message.sessionId),
    );
    if (handle !== undefined && this.#delegationEnded(handle)) return;
    this.#send(message);
  }

  async receive(payload: string): Promise<void> {
    const parsed = parseClientMessage(payload, {
      commitLabelTableV1: this.#commitLabelTable,
      groupedCommitReadsV1: this.#groupedCommitReads,
      slotLimit: this.#slotLimit,
    });
    // A presence message or a session report is handled as it is handed
    // over, not behind the frames already queued here: it carries no seq and
    // settles nothing, and the space a report describes is often the one
    // whose frames are queued deepest (04-protocol.md §4.14). Whether it can
    // overtake a frame ahead of it on the socket is the host's business — one
    // that hands frames over one at a time keeps it behind them
    // (04-protocol.md §4.13.4). Everything else keeps the connection's order.
    if (parsed !== null && isImmediateClientMessage(parsed)) {
      try {
        this.#receiveImmediate(parsed);
      } catch (error) {
        if (!this.#answerFailedRequest(parsed, error)) throw error;
      }
      this.#answered.delete(parsed.requestId);
      return;
    }
    this.#pendingReceives += 1;
    // A connection handles the frames for one space one at a time, so a
    // frame's cost has two halves that are fixed at opposite ends of the
    // stack: how long it WAITED behind the frames already in flight
    // (`memory/frame/queue`), and how long it took once it started
    // (`memory/frame/handle`). Only the second is the frame's own work — a
    // queue time that tracks the handle time of whatever precedes it is
    // head-of-line blocking, and the fix is to make that other frame cheaper
    // rather than this one.
    const arrivedAt = performance.now();
    try {
      return await this.#enqueueReceive(spaceOfFrame(parsed), async () => {
        const startedAt = performance.now();
        timing.time(arrivedAt, startedAt, "memory", "frame", "queue");
        try {
          await this.#receiveOrdered(parsed, payload);
        } catch (error) {
          if (!this.#answerFailedRequest(parsed, error)) throw error;
        } finally {
          timing.time(startedAt, "memory", "frame", "handle");
        }
        const requestId = requestIdOf(parsed);
        if (requestId !== undefined) this.#answered.delete(requestId);
      });
    } finally {
      this.#pendingReceives = Math.max(0, this.#pendingReceives - 1);
      if (this.#pendingReceives === 0) {
        this.#receiveIdle?.resolve();
        this.#receiveIdle = null;
      }
    }
  }

  /** Resolves once every frame handed over so far has been handled. */
  whenReceivesSettled(): Promise<void> {
    if (this.#pendingReceives === 0) return Promise.resolve();
    this.#receiveIdle ??= Promise.withResolvers<void>();
    return this.#receiveIdle.promise;
  }

  async waitForReceiveQueueToDrain(deadlineMs: number): Promise<boolean> {
    while (this.#pendingReceives > 0) {
      const remainingMs = deadlineMs - Date.now();
      if (remainingMs <= 0) {
        return false;
      }
      if (this.#receiveIdle === null) {
        this.#receiveIdle = Promise.withResolvers<void>();
      }
      const idle = this.#receiveIdle.promise.then(() => true);
      let timeoutId: ReturnType<typeof setTimeout> | undefined;
      const timeout = new Promise<boolean>((resolve) => {
        timeoutId = setTimeout(() => resolve(false), remainingMs);
      });
      const drained = await Promise.race([idle, timeout]);
      if (timeoutId !== undefined) {
        clearTimeout(timeoutId);
      }
      if (!drained) {
        return this.#pendingReceives === 0;
      }
    }
    return true;
  }

  /**
   * Helper for `receive()`, which runs `handle` in the frame's turn. A frame
   * naming a space takes its turn after the frames handed over before it for
   * that space, and after every frame naming no space. A frame naming no
   * space takes its turn after every frame handed over before it. Frames for
   * different spaces do not wait for each other.
   */
  #enqueueReceive(
    space: string | undefined,
    handle: () => Promise<void>,
  ): Promise<void> {
    if (space === undefined) {
      const previous = Promise.all([
        this.#receiving,
        ...this.#receivingBySpace.values(),
      ]);
      // Every frame in flight is behind this one's turn, which the frames
      // that follow wait for.
      this.#receivingBySpace.clear();
      const current = previous.then(handle);
      this.#receiving = current.then(() => undefined, () => undefined);
      return current;
    }
    const previous = this.#receivingBySpace.get(space) ?? this.#receiving;
    const current = previous.then(handle);
    const settled = current.then(() => undefined, () => undefined);
    this.#receivingBySpace.set(space, settled);
    void settled.then(() => {
      if (this.#receivingBySpace.get(space) === settled) {
        this.#receivingBySpace.delete(space);
      }
    });
    return current;
  }

  /**
   * Helper for `receive()`, which answers a request whose handling threw with
   * an error response on its own request id, so that the connection carries
   * on: every error is returned in a response (04-protocol.md §4.7). A commit
   * is answered with a `TransactionError` and any other request with a
   * `QueryError`, while an engine `ProtocolError` keeps its own name, as the
   * handlers name the failures they classify themselves.
   *
   * Returns whether it answered. A failure to deliver a response, an accepted
   * commit's verdict among them, is a `DeliveryError` and is left to the
   * caller, as is a frame naming no request and a failure after the request's
   * response has already gone out, a commit's deferred self-revocation among
   * them: a request is answered once. The host then closes the connection, and
   * the client replays what it was waiting for, or learns on reconnecting what
   * the lost message would have told it.
   */
  #answerFailedRequest(
    parsed: ClientMessage | RejectedClientMessage | null,
    error: unknown,
  ): boolean {
    const requestId = requestIdOf(parsed);
    if (
      error instanceof DeliveryError || parsed === null ||
      requestId === undefined || this.#answered.has(requestId)
    ) {
      return false;
    }
    console.error(
      `memory v2: handling a ${parsed.type} request failed; answering it with an error response`,
      error,
    );
    this.#send({
      type: "response",
      requestId,
      error: toError(
        error instanceof Engine.ProtocolError
          ? error.name
          : parsed.type === "transact"
          ? "TransactionError"
          : "QueryError",
        describeFailure(error),
      ),
    });
    return true;
  }

  /**
   * Whether the session `sessionId` on `space` is open on this connection
   * and may take a command, sending the refusal when it may not. A session
   * on a deleted space is open until its revocation reaches it, and its
   * command is refused here, once the session is found and its routing
   * holds, and before every other check, an ended chain's and a run-out
   * lease's included (INV-15).
   */
  async #requireSession(
    requestId: string,
    space: string,
    sessionId: string,
  ): Promise<boolean> {
    const handle = this.#findSession(requestId, space, sessionId);
    if (handle === undefined) return false;
    const deleted = await this.#server.deletedSpaceRefusal(space);
    if (deleted !== null) {
      this.#send({ type: "response", requestId, error: deleted });
      this.#server.noticeDeletedSpace(space);
      return false;
    }
    return this.#requireSessionStanding(requestId, space, sessionId, handle);
  }

  /**
   * Like {@link #requireSession}, for a report or a presence update, which
   * is answered as it is handed over, so its deletion check reads the
   * space's open engine without waiting.
   */
  #requireImmediateSession(
    requestId: string,
    space: string,
    sessionId: string,
  ): boolean {
    const handle = this.#findSession(requestId, space, sessionId);
    if (handle === undefined) return false;
    const deleted = this.#server.deletedSpaceRefusalNow(space);
    if (deleted !== null) {
      this.#send({ type: "response", requestId, error: deleted });
      this.#server.noticeDeletedSpace(space);
      return false;
    }
    return this.#requireSessionStanding(requestId, space, sessionId, handle);
  }

  /**
   * Like {@link #requireSession}, for a request served on a space's default
   * branch only, which a session of another branch is refused. The session
   * is found on this connection first, so only its holder learns its branch.
   */
  async #requireDefaultBranchSession(
    message: DefaultBranchRequest,
  ): Promise<boolean> {
    if (
      !await this.#requireSession(
        message.requestId,
        message.space,
        message.sessionId,
      )
    ) return false;
    const refusal = this.#server.branchSessionRefusal(message);
    if (refusal === undefined) return true;
    this.#send(refusal);
    return false;
  }

  /**
   * Helper for {@link #requireSession} and {@link #requireImmediateSession},
   * which returns the handle of the session `sessionId` on `space` when it is
   * open on this connection and its routed authority holds, and otherwise
   * sends the refusal and returns `undefined`.
   */
  #findSession(
    requestId: string,
    space: string,
    sessionId: string,
  ): SessionHandle | undefined {
    const handle = this.#sessions.get(sessionKey(space, sessionId));
    if (handle === undefined) {
      this.#send({
        type: "response",
        requestId,
        error: this.#deletedSessionRefusal(space, sessionId) ?? toError(
          "SessionError",
          "Session is not open on this connection",
        ),
      });
      return undefined;
    }
    if (
      this.#routedOwns !== undefined &&
      !this.allowsRoutedSession(space, sessionId)
    ) {
      this.revokeSession(space, sessionId, "unauthorized");
      this.#server.detachSession(space, sessionId, this.id);
      this.#send({
        type: "response",
        requestId,
        error: toError("SessionRevokedError", "Routed memory authority ended"),
      });
      return undefined;
    }
    return handle;
  }

  /**
   * Helper for {@link #requireSession} and {@link #requireImmediateSession},
   * which returns whether the session `handle` names still stands: its proof
   * chain has not ended and its authentication lease has not run out. It
   * sends the refusal when it does not.
   */
  #requireSessionStanding(
    requestId: string,
    space: string,
    sessionId: string,
    handle: SessionHandle,
  ): boolean {
    if (this.#delegationEnded(handle)) {
      // Not renewable: the grant came from the chain, and only a new open
      // with a fresh chain brings one. The session is ended so the client
      // learns that rather than retrying into the same refusal.
      this.revokeSession(space, sessionId, "unauthorized");
      this.#server.detachSession(space, sessionId, this.id);
      this.#send({
        type: "response",
        requestId,
        error: toError(
          "AuthorizationError",
          "memory session.open proof chain has expired; open the session " +
            "again with a current chain",
        ),
      });
      return false;
    }
    if (this.#leaseExpired(handle)) {
      // Renewable: a `connection.auth` for the principal restores the
      // session, so the refusal is marked as one a retry heals.
      const error = toError(
        "AuthorizationError",
        `memory authentication lease of ${handle.principal} has run out; ` +
          "renew it with `connection.auth`",
      );
      error.retriable = true;
      this.#send({ type: "response", requestId, error });
      return false;
    }
    return true;
  }

  /**
   * Ends the watch set the session `key` names was staging, if any, and
   * returns it; the only way a set leaves `#stagedWatchSets`, so
   * `#stagedCharacters` stays its sum.
   */
  #endStagedWatchSet(key: string) {
    const staged = this.#stagedWatchSets.get(key);
    if (staged !== undefined) {
      this.#stagedWatchSets.delete(key);
      this.#stagedCharacters -= staged.characters;
    }
    return staged;
  }

  /** Helper for the staged watch set parts, which refuses one as a protocol error. */
  #refuseWatchSetPart(
    parsed: { requestId: string; space: string; sessionId: string },
    message: string,
  ): void {
    this.#sendSessionResponse(
      parsed.space,
      parsed.sessionId,
      parsed.requestId,
      {
        type: "response",
        requestId: parsed.requestId,
        error: toError("ProtocolError", message),
      },
    );
  }

  /**
   * Helper for the methods that issue a challenge, which records `challenge`
   * as one this connection holds, dropping the expired ones and, past the
   * limit, the oldest.
   */
  #rememberChallenge(challenge: SessionOpenChallenge): void {
    const now = this.#server.nowSeconds();
    for (const [value, state] of this.#challenges) {
      if (state.expiresAt <= now) this.#challenges.delete(value);
    }
    for (const oldest of this.#challenges.keys()) {
      if (this.#challenges.size < MAX_CONNECTION_CHALLENGES) break;
      this.#challenges.delete(oldest);
    }
    this.#challenges.set(challenge.value, {
      expiresAt: challenge.expiresAt,
      acceptedFor: new Set(),
    });
  }

  #receiveImmediate(message: ImmediateClientMessage): void {
    if (this.#closed) return;
    if (!this.#ready) {
      this.#send({
        type: "response",
        requestId: message.requestId,
        error: toError("ProtocolError", "memory hello is required first"),
      });
      return;
    }
    if (
      !this.#requireImmediateSession(
        message.requestId,
        message.space,
        message.sessionId,
      )
    ) {
      return;
    }
    this.#send(
      message.type === "session.report"
        ? this.#server.receiveSessionReport(message, this)
        : this.#server.receivePresence(message, this),
    );
  }

  /**
   * Helper for `#receiveOrdered()`, which runs a request that records a frame
   * as delivered and sends the frame's response with `send`: in the step that
   * records it when `run` publishes it, and once `run` has finished otherwise.
   * A failure to send is thrown from here rather than into `run`, whose own
   * failures it answers as a refused request, since this request's response
   * has gone or is lost. `send` is told how the server gives up the thread,
   * where it does (`watchWalkYield`), and where it then returns a promise,
   * for a sync going out in parts across turns, the request's handling ends
   * once that settles.
   */
  async #answerOnPublication<M extends ServerMessage>(
    send: (response: M, yielding?: WatchWalkYield) => Promise<void> | void,
    run: (publish: PublishFrame<M>) => Promise<M>,
  ): Promise<void> {
    // A routed host takes the parts of a split sync back to back and closes
    // its socket on any other message between them, another session's among
    // them, so a routed connection's response goes out in one pass.
    const yielding = this.#routedOwns === undefined
      ? this.#server.options.watchWalkYield
      : undefined;
    let published = false;
    let laterParts: Promise<void> | void = undefined;
    const sendFailures: unknown[] = [];
    const response = await run((message) => {
      published = true;
      try {
        laterParts = send(message, yielding);
      } catch (error) {
        sendFailures.push(error);
      }
    });
    if (sendFailures.length > 0) throw sendFailures[0];
    if (!published) laterParts = send(response, yielding);
    // A response going out in parts across turns ends the request's handling
    // once its last part has gone, so that a part that fails to send is this
    // request's failure, and the session's next request waits for the sync.
    if (laterParts !== undefined) await laterParts;
  }

  async #receiveOrdered(
    received: ClientMessage | RejectedClientMessage | null,
    payload: string,
  ): Promise<void> {
    const parsed = received === null
      ? null
      : this.#server.withSessionBranch(received);
    const characters = payload.length;
    if (this.#closed) {
      // A connection closes with its server too, and a client over an
      // in-process transport does not hear of that, so a `session.close`
      // reaching a closed connection is answered rather than dropped, which
      // would leave that client waiting for the answer for good. Closing the
      // connection detached the session already, and nothing is left to end.
      if (parsed?.type === "session.close") {
        this.#send({ type: "response", requestId: parsed.requestId, ok: {} });
      }
      return;
    }

    if (parsed === null || parsed.type === "invalid") {
      // Answered on the request the envelope named when it named one the
      // reply may echo, so the client settles that request instead of
      // waiting for its connection to close.
      this.#send({
        type: "response",
        requestId: parsed?.requestId ?? "invalid",
        error: toError(
          "InvalidMessageError",
          "Unable to parse memory message",
        ),
      });
      return;
    }
    if (parsed.type === "oversized") {
      this.#send({
        type: "response",
        requestId: parsed.requestId,
        error: toError(
          "MessageTooLargeError",
          "Memory message stands for more than " +
            `${this.#slotLimit} array slots and record members`,
        ),
      });
      return;
    }

    if (!this.#ready) {
      if (parsed.type !== "hello") {
        this.#send({
          type: "response",
          requestId: "handshake",
          error: toError("ProtocolError", "memory hello is required first"),
        });
        return;
      }
      const response = respondToHello(
        parsed,
        this.#server.memoryProtocolFlags(),
      );
      if (response.type === "hello.ok") {
        response.sessionOpen = this.issueSessionOpenAuth();
        if (this.#slotLimit !== MAX_UNTRUSTED_MESSAGE_SLOTS) {
          response.messageSlots = this.#slotLimit;
        }
      }
      this.#send(response);
      if (response.type !== "hello.ok") {
        return;
      }
      const clientFlags = parseMemoryProtocolFlags(parsed.flags);
      const serverFlags = parseMemoryProtocolFlags(response.flags);
      this.#stableExpressionResultIds =
        clientFlags?.stableExpressionResultIds === true;
      this.#admissionNotice = clientFlags?.admissionNotice === true &&
        serverFlags?.admissionNotice === true;
      this.#elidedVerdicts = clientFlags?.elidedVerdicts === true &&
        serverFlags?.elidedVerdicts === true;
      this.#syncSchemaTable = clientFlags?.syncSchemaTableV2 === true &&
        serverFlags?.syncSchemaTableV2 === true;
      this.#syncLabelTable = clientFlags?.syncLabelTableV1 === true &&
        serverFlags?.syncLabelTableV1 === true;
      this.#groupedCommitReads = clientFlags?.groupedCommitReadsV1 === true &&
        serverFlags?.groupedCommitReadsV1 === true;
      this.#commitLabelTable = clientFlags?.commitLabelTableV1 === true &&
        serverFlags?.commitLabelTableV1 === true;
      this.#syncPartBounds = clientFlags?.syncPartsV1 === true &&
          serverFlags?.syncPartsV1 === true
        ? this.#syncPartLimits
        : undefined;
      this.#syncCidReferences = clientFlags?.syncCidReferencesV1 === true &&
        serverFlags?.syncCidReferencesV1 === true;
      this.#ready = true;
      return;
    }

    switch (parsed.type) {
      case "hello":
        this.#send({
          type: "response",
          requestId: "handshake",
          error: toError("ProtocolError", "hello may only be sent once"),
        });
        return;
      case "connection.auth":
        if (this.#routedOwns !== undefined) {
          this.#send({
            type: "response",
            requestId: parsed.requestId,
            error: toError(
              "AuthorizationError",
              "Routed proofs require the router link",
            ),
          });
          return;
        }
        this.#send(await this.#server.authenticateConnection(parsed, this));
        return;
      case "connection.challenge":
        this.#send({
          type: "response",
          requestId: parsed.requestId,
          ok: { challenge: this.issueConnectionChallenge() },
        });
        return;
      case "connection.release":
        this.releasePrincipal(parsed.principal);
        this.#send({ type: "response", requestId: parsed.requestId, ok: {} });
        return;
      case "session.open": {
        if (
          this.#routedOwns !== undefined &&
          (!this.#routedOwns(parsed.space) || parsed.principal === undefined ||
            parsed.invocation !== undefined ||
            (parsed.authorization !== undefined &&
              !carriesOnlySessionOpenProofs(parsed)) ||
            parsed.session.actingAs !== undefined)
        ) {
          this.#send({
            type: "response",
            requestId: parsed.requestId,
            error: toError(
              "AuthorizationError",
              "Routed memory request denied",
            ),
          });
          return;
        }
        await this.#answerOnPublication<ResponseMessage<SessionOpenResult>>(
          (response) => {
            // An open of a session ends the watch set it was staging.
            if (
              isFabricPlainObject(response.ok) &&
              typeof response.ok.sessionId === "string"
            ) {
              this.#endStagedWatchSet(
                sessionKey(parsed.space, response.ok.sessionId),
              );
            }
            this.#send(
              response,
              isFabricPlainObject(response.ok) &&
                typeof response.ok.sessionId === "string"
                ? { space: parsed.space, sessionId: response.ok.sessionId }
                : undefined,
            );
          },
          (publish) => this.#server.openSession(parsed, this, publish),
        );
        return;
      }
      case "transact": {
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        // Publishing inside the per-space transaction lock makes the verdict
        // visible before any fan-out for the same space can acquire that lock.
        let refusedDeleted = false;
        await this.#server.transact(parsed, (verdict) => {
          refusedDeleted = verdict.error?.deleted === true;
          this.#send(verdict);
        });
        // A self-deauthorizing ACL commit defers the writer's terminal
        // session/revoked until after its verdict; deliver it now.
        this.#server.deliverDeferredSelfRevocation(
          parsed.space,
          parsed.sessionId,
        );
        // A deletion that landed after this command's own check, and that
        // the transact found instead, is noticed as that check's is.
        if (refusedDeleted) this.#server.noticeDeletedSpace(parsed.space);
        return;
      }
      case "graph.query":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        {
          const response = await this.#server.graphQuery(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "op.query":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        {
          const response = await this.#server.operationFieldQuery(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "entity-id.list":
        if (
          !await this.#requireDefaultBranchSession(parsed)
        ) {
          return;
        }
        {
          const response = await this.#server.listEntityIds(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "entity-id.exists":
        if (
          !await this.#requireDefaultBranchSession(parsed)
        ) {
          return;
        }
        {
          const response = await this.#server.entityIdExists(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "branch.create":
      case "branch.delete":
      case "branch.list":
      case "history.list":
      case "branch.restore":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        this.#sendSessionResponse(
          parsed.space,
          parsed.sessionId,
          parsed.requestId,
          await this.#server.branchRequest(parsed),
        );
        return;
      case "sqlite.query":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        {
          const response = await this.#server.sqliteQuery(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "sqlite.register-disk-source":
        // Maps a toolshed path into a space: an operator surface, never
        // offered to the public router's clients, any of whom can create a
        // space and own it.
        if (this.routed) {
          this.#send({
            type: "response",
            requestId: parsed.requestId,
            error: toError(
              "AuthorizationError",
              "Routed memory request denied",
            ),
          });
          return;
        }
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        {
          const response = await this.#server.sqliteRegisterDiskSource(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "session.watch.set":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        {
          // A part numbered 0 starts a staged set, and a later part must
          // follow the parts of its set the session holds; a set without a
          // number is whole. Either way the set held so far ends here, kept
          // only by the part that continues it.
          const key = sessionKey(parsed.space, parsed.sessionId);
          const held = this.#endStagedWatchSet(key);
          if (parsed.part === undefined) {
            await this.#answerOnPublication(
              (response, yielding) =>
                this.#sendSessionResponse(
                  parsed.space,
                  parsed.sessionId,
                  parsed.requestId,
                  response,
                  yielding,
                ),
              (publish) => this.#server.watchSet(parsed, publish),
            );
            return;
          }
          const continues = parsed.part > 0;
          if (
            continues &&
            (held === undefined || held.stage !== parsed.stage ||
              held.parts !== parsed.part)
          ) {
            this.#refuseWatchSetPart(
              parsed,
              "A staged watch set part does not follow the parts held",
            );
            return;
          }
          const staged = continues ? held! : {
            stage: parsed.stage!,
            request: stagedWatchSet(parsed),
            parts: 0,
            characters: 0,
          };
          if (continues) appendWatchSetPart(staged.request, parsed);
          staged.parts += 1;
          staged.characters += characters;
          if (parsed.more === true) {
            // This session's set ended above, so the total counts the
            // connection's other staged sets.
            if (
              staged.parts > MAX_STAGED_WATCH_SET_PARTS ||
              this.#stagedCharacters + staged.characters >
                MAX_STAGED_WATCH_SET_CHARACTERS
            ) {
              this.#refuseWatchSetPart(
                parsed,
                `A staged watch set holds at most ${MAX_STAGED_WATCH_SET_PARTS} parts, and a connection's staged sets at most ${MAX_STAGED_WATCH_SET_CHARACTERS} characters together`,
              );
              return;
            }
            this.#stagedWatchSets.set(key, staged);
            this.#stagedCharacters += staged.characters;
            this.#sendSessionResponse(
              parsed.space,
              parsed.sessionId,
              parsed.requestId,
              {
                type: "response",
                requestId: parsed.requestId,
                ok: { staged: true },
              },
            );
            return;
          }
          // The joined set is checked as one set: a view named in two parts
          // is refused as one named twice in one set is.
          await this.#answerOnPublication(
            (response, yielding) =>
              this.#sendSessionResponse(
                parsed.space,
                parsed.sessionId,
                parsed.requestId,
                response,
                yielding,
              ),
            (publish) =>
              this.#server.watchSet({
                ...staged.request,
                requestId: parsed.requestId,
              }, publish),
          );
        }
        return;
      case "session.watch.add":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        // Another watch mutation ends a set the session was staging, which a
        // router or a routed host can have left incomplete by refusing its
        // last part itself.
        this.#endStagedWatchSet(sessionKey(parsed.space, parsed.sessionId));
        await this.#answerOnPublication(
          (response, yielding) =>
            this.#sendSessionResponse(
              parsed.space,
              parsed.sessionId,
              parsed.requestId,
              response,
              yielding,
            ),
          (publish) => this.#server.watchAdd(parsed, publish),
        );
        return;
      case "session.watch.remove":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        // Another watch mutation ends a set the session was staging, which a
        // router or a routed host can have left incomplete by refusing its
        // last part itself.
        this.#endStagedWatchSet(sessionKey(parsed.space, parsed.sessionId));
        await this.#answerOnPublication(
          (response, yielding) =>
            this.#sendSessionResponse(
              parsed.space,
              parsed.sessionId,
              parsed.requestId,
              response,
              yielding,
            ),
          (publish) => this.#server.watchRemove(parsed, publish),
        );
        return;
      case "session.ack":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        {
          const response = await this.#server.ackSession(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "session.close":
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        this.closeSession(parsed.space, parsed.sessionId, { closed: true });
        this.#send({ type: "response", requestId: parsed.requestId, ok: {} });
        return;
      case "event.attention.resolve":
        if (
          !await this.#requireDefaultBranchSession(parsed)
        ) {
          return;
        }
        {
          const response = await this.#server.resolveEventAttention(parsed);
          this.#sendSessionResponse(
            parsed.space,
            parsed.sessionId,
            parsed.requestId,
            response,
          );
        }
        return;
      case "pattern.lifecycle": {
        if (
          !await this.#requireDefaultBranchSession(parsed)
        ) {
          return;
        }
        // A UTF-16 code unit takes at most three UTF-8 bytes, so only a
        // message long enough to pass the bound pays for the encoding that
        // measures it.
        if (
          characters > PATTERN_LIFECYCLE_MAX_BYTES / 3 &&
          new TextEncoder().encode(payload).length >
            PATTERN_LIFECYCLE_MAX_BYTES
        ) {
          this.#send(patternLifecycleRefusal(
            parsed.requestId,
            "payload-too-large",
            `A \`pattern.lifecycle\` request takes at most ${PATTERN_LIFECYCLE_MAX_BYTES} bytes`,
          ));
          return;
        }
        // A verb runs for as long as a compile and a wave commit take, so it
        // is not awaited: the frames behind it for this space go ahead, and
        // a routed host returns the request's credit to the router once this
        // handling returns. The answer goes out when the verb settles.
        const { space, sessionId, requestId } = parsed;
        // Declared apart from the call, so its lines are its own rather than
        // shared with the end of the answer's callback.
        const reportFailure = (error: unknown) => {
          console.error(
            `memory v2: answering a \`pattern.lifecycle\` ${parsed.verb} failed`,
            error,
          );
        };
        void this.#server.runPatternLifecycle(parsed).then((response) => {
          // A connection that closed while the verb ran has no one to tell.
          if (this.#closed) return;
          try {
            this.#sendSessionResponse(space, sessionId, requestId, response);
          } catch (error) {
            // Nothing awaits this answer, so a transport that refuses it is
            // reported here rather than left as an unhandled rejection, and
            // the client is told what it can be told: that the outcome is
            // unknown, or failing that, by losing the connection.
            console.error(
              `memory v2: the answer to a \`pattern.lifecycle\` ${parsed.verb} could not be sent`,
              error,
            );
            try {
              this.#send(patternLifecycleRefusal(
                requestId,
                "internal",
                `The answer to the ${parsed.verb} could not be sent`,
              ));
            } catch {
              this.close();
            }
          } finally {
            this.#answered.delete(requestId);
          }
        }).catch(reportFailure);
        return;
      }
      case "served": {
        if (
          !await this.#requireDefaultBranchSession(parsed)
        ) {
          return;
        }
        // Measured as a `pattern.lifecycle` request is: only a message long
        // enough to pass the bound pays for the encoding that measures it.
        if (
          characters > SERVED_REQUEST_MAX_BYTES / 3 &&
          new TextEncoder().encode(payload).length > SERVED_REQUEST_MAX_BYTES
        ) {
          this.#send(servedRequestRefusal(
            parsed.requestId,
            "payload-too-large",
            `A \`served\` request takes at most ${SERVED_REQUEST_MAX_BYTES} bytes`,
          ));
          return;
        }
        // A crossing takes as long as its admission does, so the request is
        // not awaited, as a lifecycle verb is not: the frames behind it go
        // ahead, and the answer goes out when the crossing settles.
        const { space, sessionId, requestId } = parsed;
        const reportFailure = (error: unknown) => {
          console.error(
            `memory v2: answering a \`served\` ${parsed.kind} failed`,
            error,
          );
        };
        void this.#server.runServedRequest(parsed).then((response) => {
          if (this.#closed) return;
          try {
            this.#sendSessionResponse(space, sessionId, requestId, response);
          } catch (error) {
            console.error(
              `memory v2: the answer to a \`served\` ${parsed.kind} could not be sent`,
              error,
            );
            try {
              this.#send(servedRequestRefusal(
                requestId,
                "internal",
                `The answer to the ${parsed.kind} could not be sent`,
              ));
            } catch {
              this.close();
            }
          } finally {
            this.#answered.delete(requestId);
          }
        }).catch(reportFailure);
        return;
      }
      case "space.invite": {
        if (
          !await this.#requireSession(
            parsed.requestId,
            parsed.space,
            parsed.sessionId,
          )
        ) {
          return;
        }
        const response = await this.#server.administerInvites(parsed);
        this.#sendSessionResponse(
          parsed.space,
          parsed.sessionId,
          parsed.requestId,
          response,
        );
        return;
      }
    }
  }

  async refreshDirty(
    space: string,
    dirtyIds?: ReadonlySet<string>,
    dirtyOrigins?: ReadonlyMap<string, DirtyOrigin>,
    // Push priority (Phase 6, protocol.md §3): when the flush batch
    // carries derived novelty, the fan-out runs this connection TWICE —
    // a "prioritized" phase over sessions subscribed to the derived
    // keys, then a "followers" phase over the rest — so derived frames
    // clear the whole serialized send chain ahead of bulk evaluation.
    // A session's single frame still carries its whole covered batch:
    // priority orders the chain, never frame content or catch-up-marker
    // semantics. Absent phase = today's single pass. Returns the number
    // of sessions this call evaluated (the split-vacuity witness).
    phase?: {
      derivedDirty: ReadonlySet<string>;
      group: "prioritized" | "followers";
    },
    publicationLocked = false,
  ): Promise<number> {
    if (this.#closed) {
      return 0;
    }

    let processed = 0;
    for (const handle of this.#sessions.values()) {
      const { space: sessionSpace, sessionId } = handle;
      // A session under a lease that has run out is sent nothing until the
      // lease is renewed, which evaluates it again in full.
      if (this.#leaseExpired(handle)) {
        continue;
      }
      // A session whose proof chain has expired is sent nothing: the grant
      // it read under is gone, and its next request ends it.
      if (this.#delegationEnded(handle)) {
        continue;
      }
      // A construction intentionally reuses one authenticated session id in
      // every space. Dirty refresh is still space-specific: syncing that id
      // through a connection mounted in another space would advance the real
      // target session's cursor, then send its effect down the wrong socket.
      if (sessionSpace !== space) {
        continue;
      }
      if (phase !== undefined) {
        // Membership is re-read per phase; a prioritized session keeps
        // tracking its delivered derived docs (trackedIds persist), so
        // the phases stay disjoint across the back-to-back calls.
        const prioritized = this.#server.sessionTracksAny(
          space,
          sessionId,
          phase.derivedDirty,
        );
        if (prioritized !== (phase.group === "prioritized")) {
          continue;
        }
      }
      processed += 1;
      let delivered = false;
      // Called in the step evaluation records the frame's documents, and on
      // return for a frame that carries none (`PublishFrame`).
      const deliver = (effect: SessionEffectMessage): void => {
        delivered = true;
        // Evaluation already advanced the session cache past this content;
        // roll the delivery state back so a later pass (or a resumed
        // session) recomputes and redelivers it.
        if (this.#closed) {
          this.#server.rollbackUndeliveredSync(space, sessionId, effect);
          return;
        }
        // ACL revocation can remove the session while watch evaluation awaits
        // its engine. Never emit the already-computed effect after that removal
        // (the session is gone from the registry — nothing to roll back into).
        if (this.#shouldSuppressSessionSend(space, sessionId)) return;
        try {
          this.#send(effect);
        } catch (error) {
          // The send boundary is the commit point for sync state. A send
          // that throws is the only delivery failure visible in-process, so
          // no buffering pretends otherwise (a dying socket loses frames
          // silently either way — reconnect hardening owns that case):
          // roll back exactly what evaluation advanced, so the next pass
          // recomputes and redelivers from durable state (CT-1927 review,
          // rounds 5-6).
          this.#server.rollbackUndeliveredSync(space, sessionId, effect);
          console.warn(
            "memory v2: sync send failed; delivery state rolled back for recomputation",
            error,
          );
        }
      };
      let effect: SessionEffectMessage | null = null;
      try {
        effect = await this.#server.syncSessionForConnection(
          space,
          sessionId,
          dirtyIds,
          dirtyOrigins,
          publicationLocked,
          deliver,
        );
      } catch (error) {
        // A refresh evaluation failure means one of two things: a bad
        // commit was accepted (the safeguards belong at the commit
        // boundary) or an administrator altered the database, which has
        // no reasonable handling. Log it — the diagnostic is the whole
        // response — skip this session's frame, and keep fanning out.
        // The failed pass may have partially advanced the session's
        // incremental tracking state (an earlier graph's entities, a
        // partly rebuilt tracker), so the session is marked for a full
        // re-evaluation: the next successful pass re-diffs everything
        // rather than trusting increments computed over the failure.
        console.error(
          `memory v2: watch refresh evaluation failed for session ${sessionId} in space ${space}; frame skipped`,
          error,
        );
        this.#server.markSessionForFullResync(space, sessionId);
      }
      if (effect !== null && !delivered) deliver(effect);
      // Only the evaluation above yields, so this is the one point at which
      // the connection can have closed since the loop began.
      if (this.#closed) return processed;
    }
    return processed;
  }

  close(): void {
    if (this.#closed) {
      return;
    }
    this.#closed = true;
    for (const timer of this.#routedExpiries.values()) clearTimeout(timer);
    this.#routedExpiries.clear();
    this.#principals.clear();
    this.#server.endPresenceForConnection(this.id);
    for (const { space, sessionId } of this.#sessions.values()) {
      this.#server.detachSession(space, sessionId, this.id);
    }
    this.#server.disconnect(this);
  }
}

/**
 * The space whose turn order a frame is handled in, or `undefined` for a
 * frame handled in the connection's own: a `hello`, a `connection.*`
 * request, a frame that could not be read, and a signed `session.open`,
 * which uses the connection's one current challenge and so is handled one
 * at a time however many spaces the opens name.
 */
const spaceOfFrame = (
  message: ClientMessage | RejectedClientMessage | null,
): string | undefined => {
  if (message === null || !("space" in message)) return undefined;
  if (message.type === "session.open" && message.principal === undefined) {
    return undefined;
  }
  return message.space;
};

/**
 * The request a frame names, or `undefined` for one naming none: a frame that
 * could not be read, or a `hello`.
 */
const requestIdOf = (
  message: ClientMessage | RejectedClientMessage | null,
): string | undefined => {
  if (message === null || !("requestId" in message)) return undefined;
  return typeof message.requestId === "string" ? message.requestId : undefined;
};

const isPresenceClientMessage = (
  message: ClientMessage | RejectedClientMessage,
): message is
  | PresenceJoinRequest
  | PresencePublishRequest
  | PresenceLeaveRequest =>
  message.type === "presence.join" || message.type === "presence.publish" ||
  message.type === "presence.leave";

/**
 * A request a connection handles as it is handed over rather than in frame
 * order: presence, and a session report.
 */
type ImmediateClientMessage =
  | PresenceJoinRequest
  | PresencePublishRequest
  | PresenceLeaveRequest
  | SessionReportRequest;

const isImmediateClientMessage = (
  message: ClientMessage | RejectedClientMessage,
): message is ImmediateClientMessage =>
  isPresenceClientMessage(message) || message.type === "session.report";

/** One `pattern.lifecycle` request, as a `Server` hands it to its handler. */
export type PatternLifecycleCall = {
  /** The space the verb runs in. */
  space: string;

  /** The DID the request's session was opened as, which holds WRITE on `space`. */
  principal: string;

  /**
   * The memory session the request came on, which a session-scoped address
   * names the instance of, as it does for the session's own reads and
   * commits.
   */
  sessionId: string;

  verb: PatternLifecycleVerb;

  /** The verb's arguments, as the client sent them and not yet validated. */
  body: FabricPlainObject;
};

/**
 * What a lifecycle handler returns: the verb's receipt, or a refusal with the
 * stable code a client branches on.
 */
export type PatternLifecycleOutcome =
  | { ok: FabricPlainObject }
  | { refusal: { code: string; message: string } };

/**
 * Runs one pattern-lifecycle verb (`Server.setPatternLifecycleHandler()`).
 * It is called once per request, concurrently with others, and may take as
 * long as the verb does; a rejection is answered as an `internal` refusal.
 */
export type PatternLifecycleHandler = (
  call: PatternLifecycleCall,
) => Promise<PatternLifecycleOutcome>;

/** One `served` request, as a `Server` hands it to its handler. */
export type ServedRequestCall = {
  /** The space the crossing lands in: the session's space. */
  space: string;

  /** The DID the session was opened as, which is in the delegating class. */
  principal: string;

  /** The session the request came on, which a commit it makes is keyed by. */
  sessionId: string;

  /** Which crossing the body carries. */
  kind: ServedRequestKind;

  /** The crossing, as the sender sent it and not yet validated. */
  body: FabricPlainObject;
};

/**
 * What a served request handler returns: the kind's result, or a refusal
 * with the stable code the sender branches on. `refused` is a deterministic
 * admission refusal, which the sender does not retry; `unavailable` says the
 * owner cannot serve the crossing now, which the sender treats as transient.
 */
export type ServedRequestOutcome =
  | { ok: FabricPlainObject }
  | { refusal: { code: "refused" | "unavailable"; message: string } };

/**
 * Runs one `served` request (`Server.setServedRequestHandler()`). It is
 * called once per request, concurrently with others, and may take as long
 * as the crossing does; a rejection is answered as an `internal` refusal.
 */
export type ServedRequestHandler = (
  call: ServedRequestCall,
) => Promise<ServedRequestOutcome>;

/**
 * The engine opener a test supplies in place of `Server`'s own step, which
 * opens the engine for a space or hands back the one already open. It
 * receives that step as `open`, so it can pause before it or fail in its
 * stead, and returns what that step returns. `purpose` is `"sqlite-read"` for
 * the open `sqliteQuery()` makes after its access check to find a cell
 * database's file, and is absent for every other open.
 */
export type EngineOpener = (
  space: string,
  open: (space: string) => Promise<Engine.Engine>,
  purpose?: "sqlite-read",
) => Promise<Engine.Engine>;

/** Whether every member of `subset` is in `superset`. */
function isSubset(subset: Set<string>, superset: Set<string>): boolean {
  for (const key of subset) if (!superset.has(key)) return false;
  return true;
}

/**
 * A planner delivery root's key: the branch its query reads, its address and
 * its selector. A root whose selector changed reaches different documents,
 * which only a full evaluation diffs out, so it is not the same root.
 */
function deliveryRootKey(
  query: ViewQuery,
  root: ViewQuery["roots"][number],
): string {
  return JSON.stringify([
    query.branch ?? "",
    root.scope ?? "space",
    root.id,
    root.selector,
  ]);
}

/**
 * The keys of the roots a planner delivery names (`deliveryRootKey()`): two
 * deliveries naming the same keys, in whatever order, deliver the same
 * documents.
 */
function deliveryRootKeys(delivery: readonly ViewQuery[]): Set<string> {
  const keys = new Set<string>();
  for (const query of delivery) {
    for (const root of query.roots) keys.add(deliveryRootKey(query, root));
  }
  return keys;
}

/**
 * What of `delivery`, a selection a view's planner proposes, the server has
 * yet to resolve: the roots that `installed`, the selection the view holds
 * under the same revision, does not deliver on the same branch, each query
 * kept with those of its roots alone. Without such a selection it is all of
 * `delivery`. A root the installed selection delivers was resolved when that
 * selection was, and the session's refresh passes evaluate it whichever of
 * the two selections is installed. A root that stops resolving in between,
 * a schema it names gone, fails those passes either way: `refreshDirty`
 * logs the failure, skips the session's frame and marks it for a full
 * re-evaluation, which each later pass makes until the root resolves again
 * or a selection without it is installed. Resolving the root here again
 * would only refuse the new selection in favor of the installed one, which
 * delivers the same root.
 */
function deliveryToResolve(
  delivery: readonly ViewQuery[],
  installed: { delivery: readonly ViewQuery[] } | undefined,
): readonly ViewQuery[] {
  if (installed === undefined) return delivery;
  const held = deliveryRootKeys(installed.delivery);
  const added: ViewQuery[] = [];
  for (const query of delivery) {
    const roots = query.roots.filter((root) =>
      !held.has(deliveryRootKey(query, root))
    );
    if (roots.length > 0) added.push({ ...query, roots });
  }
  return added;
}

/**
 * The readers armed on one space, each with the position its pull returned
 * and the time until which it may rest on hearing nothing, and the position
 * of the space through which they were told of what moved.
 */
class ArmedCurrencyReaders
  extends Map<string, { position: number; until?: number }> {
  constructor(public toldThrough: number) {
    super();
  }
}

/**
 * The memory v2 server. An instance accepts connections and serves the
 * session protocol over them — opening sessions, admitting transactions,
 * evaluating queries and watches, and fanning out sync frames as spaces
 * change — with one engine per space it serves. Each space's access control
 * is evaluated per the `acl` option: gating every request in `enforce` mode,
 * only counting would-denies in `observe` mode, and not at all in `off` mode,
 * the default. It also reads and writes documents directly, outside any
 * session, for in-process callers such as blob uploads.
 */
export class Server {
  #sessions: SessionRegistry;
  #connections = new Map<string, Connection>();

  /** The principals refused a space, by the connection to tell on a grant. */
  #admissionWaiters = new AdmissionWaiters();

  /** Whole-evaluation caches, one per space (see QueryEvaluationCache in
   * query.ts for the sharing, purity, and seq-rotation rules), held for at
   * most QUERY_EVALUATION_CACHE_MAX_SPACES spaces in LRU order. */
  #queryEvaluationCaches = new Map<string, QueryEvaluationCache>();

  #engines = new Map<string, Promise<Engine.Engine>>();

  /**
   * Whether `close()` has reached this server's engines. From then on,
   * `#openEngineInner()` refuses, since `close()` would never close an engine
   * opened later.
   */
  #closed = false;

  /** What `executionLeases` returns, shared with every engine this opens. */
  readonly #executionLeases = new ExecutionLeases();

  /**
   * The resolved-engine index for the synchronous read-path checks;
   * `#openEngineInner()` populates it.
   */
  #resolvedEngines = new Map<string, Engine.Engine>();

  /**
   * The opener a test supplies around the engine open; `undefined` means the
   * server's own.
   */
  #engineOpener: EngineOpener | undefined = undefined;

  /** Holds `documentCacheTotalBudgetBytes` across this server's engines and
   * keeps their recency; every engine this server opens reports to it. */
  #documentCacheCoordinator: Engine.DocumentCacheCoordinator;
  #commitRates = new CommitRateTracker({ storm: COMMIT_STORM_THRESHOLDS });
  #sessionReports = new SessionReportLog();

  /**
   * Synthesized session id for direct out-of-band document writes, such as
   * blob uploads.
   */
  #directSessionId = `server:${crypto.randomUUID()}`;

  /** Local sequence counter for the synthesized direct-write session. */
  #directLocalSeq = 0;

  #dirtySpaces = new Set<string>();
  #dirtyDocsBySpace = new Map<string, Set<string>>();
  #dirtyOriginsBySpace = new Map<string, Map<string, DirtyOrigin>>();

  /**
   * Push priority (`protocol.md` §3): the subset of each space's dirty keys
   * whose _latest_ novelty came from a `derived` commit — a _parallel_
   * annotation, deliberately not a `DirtyOrigin` field: the origin record is
   * load-bearing for own-echo suppression and is _deleted_ on mixed
   * provenance, which must not erase the priority class. Populated only by
   * `noteExecutorCommit()` (the wave commits), consumed and cleared with the
   * dirty batch, re-merged by the requeue arm on fan-out failure. A key later
   * re-dirtied by an authored commit stays in the set — the doc still carries
   * derived novelty the subscriber has not seen, and priority is best-effort
   * ordering, never a correctness gate.
   */
  #derivedDirtyBySpace = new Map<string, Set<string>>();

  #pushPriorityStats: PushPriorityStats = {
    prioritizedSessions: 0,
    followerSessions: 0,
    mixedFlushes: 0,
  };
  #refreshTurn: ArmedTurn | null = null;
  #refreshing: Promise<void> | null = null;

  /**
   * The publication turn per space, which transactions and fan-out share. A
   * verdict is sent while its transaction owns the turn, so a sync frame
   * cannot expose the decision first. Different spaces retain independent
   * turns.
   */
  #publicationBySpace = new Map<string, Promise<void>>();

  #lastRefreshDurationMs = 0;

  /**
   * The `ExecutorHost`'s in-process observer (`serving-loop.md` §1, planes (b)
   * and (d)); `undefined` until a host attaches. One observer: there is one
   * host per process.
   */
  #serverExecutionObserver: ServerExecutionObserver | undefined;

  /**
   * The spaces no serving loop serves, each with why, as the process's
   * serving loop last said (`setSpaceUnserved()`).
   */
  readonly #unservedSpaces = new Map<string, UnservedReason>();

  /**
   * The spaces each space has told nothing since they last pulled from it
   * (serving-loop.md §3b): the readers it tells of the next change to an
   * instance they registered. Each is held with the position its pull
   * returned, and with the time until which it may rest on hearing nothing,
   * where the space or one it reads holds a slice that expires: no commit
   * reports an expiry, so the reader pulls again then. It is held in
   * memory, so after a restart every reader pulls from a source before it
   * rests on it.
   */
  readonly #currencyArmed = new Map<string, ArmedCurrencyReaders>();

  /**
   * The demand carried into each space, by the reading space that carries
   * it and then by the id it is held under (`carriedSessionId()`). Held in
   * memory: a reading loop sends its set again when it next serves.
   */
  readonly #carriedDemand = new Map<
    string,
    Map<string, Map<string, CarriedSession>>
  >();

  /**
   * What each reading space offered to carry into each space, by the same
   * keys: every row `setCarriedDemand()` admitted. `#carriedDemand` holds
   * the rows of these that stand, which leaves out an instance the space's
   * currency index proves current (`#refreshCarriedDemand()`).
   */
  readonly #carriedOffered = new Map<
    string,
    Map<string, Map<string, CarriedSession>>
  >();

  /**
   * What each space holds of the change behind the latest trigger it was
   * sent. A space no trigger reached since a client's commit landed in it
   * has no entry, and each change of its own is one with no trigger behind
   * it.
   */
  readonly #currencyTrails = new Map<string, CurrencyTrail>();

  /** How many changes with no trigger behind them this server numbered. */
  #currencyOrigins = 0;

  /**
   * The spaces with an advance of the currency cursor queued behind a
   * commit, which has not started.
   */
  readonly #currencyAdvancesQueued = new Set<string>();

  /** The queued advances that have not finished. */
  readonly #currencyAdvancing = new Set<Promise<void>>();

  /**
   * The slices of each space that an advance marked on a request other
   * than its serving loop's, which that loop is handed with its next
   * request.
   */
  readonly #currencyMarksOwed = new Map<string, Map<string, CurrencyMarked>>();

  /** What passed between the currency indexes of the spaces held here. */
  readonly #currencyDelivery = {
    triggers: 0,
    pulls: 0,
    advancesQueued: 0,
    holds: 0,
  };

  /**
   * What runs `pattern.lifecycle` requests: the deployment's serving side,
   * installed with `setPatternLifecycleHandler()`. `undefined` until one is
   * installed, and while it is the server refuses every such request.
   */
  #patternLifecycle: PatternLifecycleHandler | undefined;

  /**
   * What runs `served` requests; `undefined` while no handler is installed,
   * and while it is the server refuses every such request as unavailable.
   */
  #servedRequests: ServedRequestHandler | undefined;

  /**
   * The `pattern.lifecycle` and `served` requests running now. Their frames'
   * handling has returned, so `close()` waits for them here.
   */
  #lifecycleRuns = new Set<Promise<unknown>>();

  /**
   * Additive watchers of the same admission hook, independent of the host's
   * observer above: any number attach, and each sees every notice.
   */
  #admittedCommitWatchers = new Set<(notice: AdmittedCommitNotice) => void>();

  /**
   * Per-frame delivery record: the wire strips instance keys (frames carry
   * scope _names_), so a delivery rollback cannot recover _which_ instances a
   * frame carried from the frame alone — a lease holder's explicit foreign
   * instances would mis-resolve to its own. Keyed by the frame object
   * (in-process only, never serialized), populated at frame build, consumed by
   * `rollbackUndeliveredSync()`; a `WeakMap` so delivered frames cost nothing.
   */
  #deliveredFrameEntries = new WeakMap<SessionEffectMessage, {
    upserts: SessionCacheEntry[];
    removes: SessionCacheEntry[];

    /** The crossing keys the frame marked delivered, forgotten again when
     * the frame is lost so the next frame carries them. */
    crossings?: string[];
  }>();

  /**
   * Each session's share of its space's demand set, built on first read and
   * kept until `#touchDemand()` drops it. Every write to an input of
   * `#buildSessionDemand()` — the session's watches, views, delivered
   * entities, graph misses, and tracked set — touches the session, so an entry
   * present here is the one a fresh build would produce. Keyed by the
   * registry's object, which a reopen replaces, so a reopened session is built
   * afresh.
   */
  #sessionDemand = new WeakMap<SessionState, SessionDemand>();

  /** How many times `#buildSessionDemand()` has run, for a test to read. */
  #sessionDemandBuilds = 0;

  /**
   * The kind each space's genesis receipt declares, `undefined` included, as
   * {@link #spaceKindOf} read it. The receipt never changes once written, so
   * an entry never goes stale. Keyed by engine, so a store opened again is
   * read afresh.
   */
  #spaceKinds = new WeakMap<Engine.Engine, string | undefined>();

  /**
   * The engines whose store holds the instance-naming mark, as
   * {@link #hasInstanceNameMark} found it or this server recorded it. Nothing
   * removes a mark, so an entry never goes stale; an engine not listed is
   * read afresh, since another writer to its store may have marked it.
   */
  #instanceNameMarked = new WeakSet<Engine.Engine>();

  #store?: URL;
  #operationCodecs: OperationCodecRegistry;

  /**
   * Injected on-disk SQLite sources, keyed by handle cell id. A registered id
   * is attached read-only from its descriptor path instead of the cell-derived
   * per-(space, id) file. In-memory only: a registration does not survive a
   * restart.
   */
  #diskSources = new DiskSourceRegistry();

  /**
   * Pooled read-only connections (keyed by canonical file path) for SQLite
   * reads — injected on-disk sources and cell-derived dbs alike run here,
   * unattached, instead of attach/detach-per-op on the engine connection.
   */
  #readPool = new ReadConnectionPool();

  /**
   * Schemas already created on the write path, keyed by `(space, id, schema)`.
   * `ensureTables()` (additive `CREATE TABLE IF NOT EXISTS` per declared
   * table) runs only the first time a given schema is seen for a cell-db, not
   * on every write. Bounded LRU; a miss (eviction or restart) just re-runs
   * `ensureTables()`, which is idempotent. Keyed by the full schema JSON so a
   * changed declaration re-ensures (additive migration) with no hash-collision
   * risk.
   */
  #ensuredSchemas = new LRUCache<string, true>({ capacity: 4096 });

  /**
   * Keys `spaceKeyStandingElsewhere` reported persons' for good, so that a
   * principal whose space another server holds is asked about once rather
   * than on every open. Nothing that standing rests on ever changes.
   */
  #personKeysElsewhere = new LRUCache<string, true>({ capacity: 65536 });

  /** The presence rooms this server relays; in memory only. */
  #presence = new PresenceRooms();

  constructor(
    readonly options: {
      sessions?: SessionRegistry;
      /** Baked serving-process provenance; absent for unknown source builds. */
      serverBuild?: string;

      /**
       * Client retirement is disabled. Only `0` is accepted; any other value
       * throws during construction.
       * @deprecated Client attribution does not control admission.
       */
      minimumClientGeneration?: 0;

      store?: URL;
      /** Synchronous authoritative fence, checked in protected engine turns. */
      ownsSpace?: (space: string) => boolean;
      /**
       * What the server holding `space`, which `ownsSpace` says is another
       * server, knows of the space's key (`SessionOpenResult.spaceKey`), so
       * that a key retired on one server of a routed deployment signs
       * nothing on any. Throws when it cannot ask.
       */
      spaceKeyStandingElsewhere?: (
        space: string,
      ) => Promise<SpaceKeyStanding>;
      /**
       * Mode A: refuse missing ACLs and implicit legacy grants. A space with
       * no history admits only its own DID, to write its genesis ACL, and an
       * open by anyone else creates no store for it. A service DID may still
       * give a space with history an ACL, or repair an invalid one.
       */
      requireExplicitAcl?: boolean;
      /**
       * Mode A: whether a space with no store may be created here. A space
       * the directory lists must already have its store, so an open of one
       * whose store has not arrived is refused rather than re-created empty.
       */
      createsSpace?: (space: string) => boolean;

      operationCodecs?: OperationCodecRegistry;

      /** Engine-owned interval for operation checkpoints and bounded retention. */
      operationCheckpointInterval?: number;

      /**
       * Coalescing delay for the batched subscription fan-out, in
       * milliseconds. `"manual"` never arms the refresh timer: dirty spaces
       * accumulate and fan out only through the explicit synchronization
       * points — `flushSessions()`, or `idle()`, which drains held fan-out
       * to keep its quiescence contract. This is the fan-out gate for
       * controlled-staleness tests, immune to fake-clock auto-advance,
       * which fires any armed timer regardless of its nominal delay. A
       * partial `flushSessions(spaces)` in manual mode leaves the other
       * dirty spaces held for the next explicit call.
       */
      subscriptionRefreshDelayMs?: number | "manual";

      /** Cross-space retained-entity budget for the query evaluation
       * caches (default QUERY_EVALUATION_CACHE_BUDGET). An entry's weight
       * is the entity count of the evaluation it retains — the proxy for
       * the parsed documents kept alive — and eviction removes the
       * least-recently-evaluated spaces' oldest entries until the total
       * fits. A single evaluation heavier than the whole budget is not
       * retained at all. */
      queryEvaluationCacheBudget?: number;

      /** Bounds for each space's decoded-document cache, handed to
       * Engine.open (see DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES there). */
      documentCacheBudgetBytes?: number;
      documentCacheMaxEntries?: number;

      /** Whether each space's engine stores admitted commits' reads as a
       * digest where nothing reads them afterward; handed to Engine.open
       * (see `OpenOptions.storeReadsDigest` there). On by default. */
      storeReadsDigest?: boolean;

      /** Bound on decoded documents retained across every space this
       * server serves (default DOCUMENT_CACHE_TOTAL_BUDGET_BYTES; per
       * instance, see there), held least-recently-used space first. */
      documentCacheTotalBudgetBytes?: number;

      /** The most slots one client message may stand for (default
       * MAX_UNTRUSTED_MESSAGE_SLOTS in ../v2.ts, which says what a slot
       * is). It bounds the work one message can cost the server, so a
       * higher one is for a bounded operation that needs it, such as moving
       * the source of a holder with thousands of members, whose update
       * sends one watch per member document. A connection's `hello.ok`
       * carries a limit other than the default (`messageSlots`), and a
       * direct client holds its requests to it. It may only raise the
       * default, and construction throws for one below it: a client that
       * does not read `messageSlots` sizes the parts it stages a watch set
       * in by the default, so a set it would send in parts would be
       * refused. */
      untrustedMessageSlots?: number;

      authorizeSessionOpen: (
        message: SessionOpenRequest,
        context: SessionOpenAuthContext,
      ) => Promise<string | undefined> | string | undefined;

      /**
       * Verifies a `connection.auth` and returns the principal it
       * authenticates, or throws an `AuthorizationError`. A server given one
       * advertises `connectionAuth`; a server given none refuses every
       * `connection.auth`, and its clients sign each `session.open`.
       */
      authorizeConnection?: (
        message: ConnectionAuthRequest,
        context: SessionOpenAuthContext,
      ) => Promise<string | undefined> | string | undefined;

      /**
       * The public origin that this server's invitation links name, as
       * `normalizeInviteHost()` writes it. An invitation's code verifier is
       * bound to it, so a server given one administers invitations through
       * `space.invite` and advertises `spaceInvites`; a server given none
       * refuses every `space.invite`.
       */
      inviteHost?: string;

      /**
       * Whether this server advertises `syncCidReferencesV1`, delivering
       * `cid:` schema documents by reference to a client that advertises it
       * too (`docs/specs/content-addressed-schemas.md`, "Delivery by
       * reference"). On unless `false`: a client takes references only when
       * it opts in, so a server that offers them changes nothing for one
       * that does not, and `false` is how a deployment turns them off.
       */
      syncCidReferences?: boolean;

      /**
       * Whether each store this server opens has its bare-DID confidentiality
       * labels respelled as `User{subject}` before it is served, once per
       * store (`cfc-bare-did-migration.ts`). Off unless `true`.
       */
      retireBareDidLabels?: boolean;

      /**
       * Experimental: has the walk of a `session.watch.set` give up the
       * thread between slices, so that one large walk does not hold every
       * other session of this server up until it ends
       * (`docs/specs/memory-v2/04-protocol.md`, section 4.11.2). Off unless
       * given.
       */
      watchWalkYield?: WatchWalkYield;

      /**
       * Whether this server's posture names instances (INV-16): the
       * deployment's value of the `instanceNames` experimental flag. Asked at
       * every `session.open` that declares `instanceNames: true` of a space
       * not yet marked, which is admitted only while it returns `true`. A
       * server given none names no instances, and refuses every such open.
       */
      namesInstances?: () => boolean;

      /**
       * Authentication data advertised in `hello.ok` and enforced for
       * `session.open` on this server.
       */
      sessionOpenAuth: {
        /** Audience value clients must sign into `session.open` as `aud`. */
        audience: string;

        /** How long a connection challenge may be used, in seconds. */
        challengeTtlSeconds?: number;

        /** Current unix time in seconds. Tests may inject this. */
        nowSeconds?: () => number;
      };

      /**
       * Space access control. `off` (default) permits any operation by an
       * authenticated session. `observe`
       * evaluates ordinary capability decisions, counts and logs
       * would-denies, but allows those decisions. Invalid ACL state,
       * fresh-space genesis violations, and OWNER shortfalls remain hard
       * failures. `enforce` denies all capability shortfalls as well.
       *
       * Policy: a session principal has implicit OWNER on every space when
       * it is listed in `serviceDids`; otherwise the space's ACL document
       * (entity id == the space DID, as managed by the runner's
       * `ACLManager` / `cf acl`) grants per-DID or `"*"` capabilities. A
       * missing ACL on a populated legacy space grants every authenticated
       * principal READ and WRITE (never OWNER) unless `requireExplicitAcl`
       * is set. Without that option, a fresh space grants authenticated READ
       * and the space DID OWNER; its first write must be a valid ACL
       * initialized by the space identity or a service DID. With
       * `requireExplicitAcl` (Mode A), only the space's own DID may open a
       * fresh space and initialize its ACL. A service DID may repair or add
       * an ACL only once the space has history. Past genesis the space DID
       * holds what the ACL grants it.
       *
       * Requirements: session.open, queries, and watches need READ;
       * transact needs WRITE; ACL-document writes and disk-source
       * registration need OWNER, but for a member removing its own entry
       * from a list with no `"*"` entry, which needs only that entry.
       * Enforcement is only meaningful when `authorizeSessionOpen` is
       * configured — without it sessions carry no principal and only `"*"`
       * grants can apply.
       */
      acl?: {
        mode: MemoryAclMode;
        serviceDids?: readonly string[];

        /**
         * Principals allowed to carry a SQLite query reader and whose
         * `session.open` may carry the delegated READ
         * binding `actingAs: "space-owner"` (OW31, READ side RULED
         * 2026-08-19). Such a session's READ-class capability decisions
         * resolve as the space's ACL OWNER — the user whose space it
         * is, resolved by the server from the ACL (the ruled
         * service-identity ACL read) — while WRITE/OWNER-class
         * requirements keep resolving against the ENVELOPE principal
         * (the binding grants no write path; served writes ride the
         * wave's §2b delegated carriage). Distinct from `serviceDids`
         * (the operator's OWNER-class list, whose semantics are
         * untouched): a delegating principal is NOT a service
         * principal, holds no implicit capability of its own, and may
         * NOT initialize a fresh space's genesis ACL. Under the
         * server-execution flag the toolshed lists its own process
         * identity here (the LT5 trust footing already carried by the
         * write plane's delegated actors); OFF the flag the list is
         * empty.
         */
        delegatingDids?: readonly string[];

        /**
         * Whether `principal` is in the delegating class without being
         * listed in `delegatingDids`: the part of the class that changes
         * while the server runs. It is asked on each decision, so its
         * answer applies from the next one. A toolshed behind the memory
         * router answers from its directory, which lists the identity of
         * each toolshed of the deployment: a crossing reaches a space's
         * owner as a session of the toolshed that sent it
         * (04-protocol.md §4.3.12).
         *
         * `"reads"` admits `principal` as a peer that only reads here
         * (04-protocol.md §4.3.13), as a person's toolshed admits the
         * serving identities of the provider its person chose. Such a peer
         * opens sessions, reads, watches and carries a SQLite query's
         * reader, and nothing else: it sends no `served` request, its open
         * creates no store, it presents no proof chain and redeems or
         * administers no invitation, and every request needing WRITE or
         * OWNER is refused whatever the access list grants. A principal
         * `delegatingDids` lists is never restricted so.
         */
        isDelegatingPeer?: (principal: string) => boolean | "reads";

        /**
         * Whether a `session.open` may present a UCAN proof chain
         * (04-protocol.md §4.5.1). When it may, the server verifies the
         * chain and resolves the session's capability, READ, WRITE and
         * OWNER alike, from the access list's grant to the chain's root
         * issuer, while the session's principal stays the key that opened
         * it. On unless set `false`; a server set `false` refuses an open
         * presenting a chain and does not advertise `sessionOpenProofs`.
         */
        delegations?: boolean;
      };
    },
  ) {
    if (
      options.minimumClientGeneration !== undefined &&
      options.minimumClientGeneration !== 0
    ) {
      throw new RangeError(
        "Client retirement is disabled; `minimumClientGeneration` must be `0`",
      );
    }
    if (
      options.untrustedMessageSlots !== undefined &&
      !(Number.isSafeInteger(options.untrustedMessageSlots) &&
        options.untrustedMessageSlots >= MAX_UNTRUSTED_MESSAGE_SLOTS)
    ) {
      throw new RangeError(
        "`untrustedMessageSlots` may only raise the limit: it must be an " +
          `integer of at least ${MAX_UNTRUSTED_MESSAGE_SLOTS}`,
      );
    }
    this.#sessions = options.sessions ?? new SessionRegistry();
    this.#sessions.setObserver((event) => {
      this.#notifySessionChanged(event);
      // A session its client closed is no longer demand, and neither is
      // what it carried into other spaces.
      if (
        event.kind === "removed" ||
        (event.kind === "detached" && event.closed === true)
      ) {
        this.#dropCarriedDemandOf(event.space, event.sessionId);
      }
    });
    this.#store = options.store;
    this.#operationCodecs = options.operationCodecs ??
      createDefaultOperationCodecRegistry();
    // Every document-cache bound is checked here, where it is configured,
    // not at the first request that opens a space (Engine.open checks the
    // per-space pair again for its own callers) — and before this server
    // registers anything a throw would leave behind.
    Engine.validateDocumentCacheBounds({
      documentCacheBudgetBytes: options.documentCacheBudgetBytes,
      documentCacheMaxEntries: options.documentCacheMaxEntries,
      documentCacheTotalBudgetBytes: options.documentCacheTotalBudgetBytes,
    });
    this.#documentCacheCoordinator = new Engine.DocumentCacheCoordinator(
      options.documentCacheTotalBudgetBytes ??
        DOCUMENT_CACHE_TOTAL_BUDGET_BYTES,
    );
    // Module-level providers for the health route (push-priority counters,
    // Phase 6; document caches; commit rates): the newest live server is
    // reported, and close() withdraws exactly this server's.
    pushPriorityStatsProviders.push(this.#pushPriorityStatsProvider);
    documentCachesDiagnosticsProviders.push(
      this.#documentCachesDiagnosticsProvider,
    );
    commitRatesProviders.push(this.#commitRatesProvider);
    currencyDeliveryProviders.push(this.#currencyDeliveryProvider);
    sessionReportsProviders.push(this.#sessionReportsProvider);
    documentInterestsProviders.push(this.#documentInterestsProvider);
  }

  /**
   * The engine opener a test may supply, the timer-driven refresh pass
   * and the per-space publication lock, which a test drives directly, the
   * registry's live sessions of one space, which a test inspects, the
   * demand-set build count and an uncached build, which a test compares the
   * kept demand set against, and the demand-set drop a write makes, which a
   * test applies through a session object of its choosing.
   */
  get accessForTestingOnly(): {
    engineOpener: EngineOpener | undefined;
    flushScheduledSessions(): Promise<void>;
    withSpacePublicationLock<T>(
      space: string,
      run: () => Promise<T>,
    ): Promise<T>;
    sessionsForSpace(space: string): SessionState[];
    readonly sessionDemandBuilds: number;
    buildSessionDemand(session: SessionState): SessionDemand;
    touchDemand(session: SessionState): void;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      get engineOpener() {
        return outerThis.#engineOpener;
      },
      set engineOpener(value) {
        outerThis.#engineOpener = value;
      },
      flushScheduledSessions: () => this.#flushScheduledSessions(),
      withSpacePublicationLock: (space, run) =>
        this.#withSpacePublicationLock(space, run),
      sessionsForSpace: (space) => this.#sessions.sessionsForSpace(space),
      get sessionDemandBuilds() {
        return outerThis.#sessionDemandBuilds;
      },
      buildSessionDemand: (session) => this.#buildSessionDemand(session),
      touchDemand: (session) => this.#touchDemand(session),
    };
  }

  /** This server's health-route providers, kept so close() can withdraw
   * exactly them and no other server's. */
  #pushPriorityStatsProvider = () => this.pushPriorityStats();
  #documentCachesDiagnosticsProvider = () => this.documentCachesDiagnostics();
  #commitRatesProvider = () => this.commitRates();
  #currencyDeliveryProvider = () => this.currencyDelivery();
  #sessionReportsProvider = () => this.sessionReports();
  #documentInterestsProvider = (query: DocumentInterestQuery) =>
    this.#sessions.documentInterests(query);

  /** Every open engine's document-cache counters, keyed by space. A peek:
   * nothing is opened by asking. */
  documentCachesDiagnostics(): DocumentCachesDiagnostics {
    const spaces: Record<string, Engine.DocumentCacheDiagnostics> = {};
    for (const [space, engine] of this.#resolvedEngines) {
      spaces[space] = Engine.documentCacheDiagnostics(engine);
    }
    const coordinator = this.#documentCacheCoordinator;
    return {
      totalBudgetBytes: coordinator.budgetBytes,
      bytes: coordinator.bytes,
      totalBudgetEvictions: coordinator.evictions,
      spaces,
    };
  }

  /** Every space with a commit in the last ten minutes, ranked, with the
   * sessions behind those commits and whether the space is in a write
   * storm. A read, which also lets go of the spaces and writers that have
   * gone quiet. */
  commitRates(): CommitRatesReport {
    return this.#commitRates.report();
  }

  /** The diagnostics clients have reported about their sessions: running
   * totals and the most recent reports in full (04-protocol.md §4.14). */
  sessionReports(): SessionReportsReport {
    return this.#sessionReports.report();
  }

  /** Helper for the engines' commit observer and for `transact()`'s own
   * refusals, which counts one decided commit toward its space's rate and
   * the `ct.memory.commits` counter, under the session and, where known,
   * the principal it came from (an anonymous session carries none). */
  #observeCommit(decision: Engine.CommitDecision & { space: string }): void {
    const principal = decision.principal;
    const { storm } = this.#commitRates.record({
      space: decision.space,
      session: decision.sessionId,
      ...(principal === undefined || principal === ANYONE_USER
        ? {}
        : { principal }),
      accepted: decision.accepted,
      operations: decision.operations,
    });
    commitCount.add(1, {
      "space.did": decision.space,
      outcome: decision.accepted ? "ok" : "rejected",
      storm,
    });
  }

  memoryProtocolFlags(): MemoryProtocolFlags {
    return {
      ...getMemoryProtocolFlags(),
      // Server execution is attached through the observer, and only then.
      serverExecution: this.#serverExecutionObserver !== undefined,
      operationCodecs: this.#operationCodecs.ids(),
      connectionAuth: this.options.authorizeConnection !== undefined,
      sessionOpenProofs: this.#admitsDelegations(),
      patternLifecycle: this.#patternLifecycle !== undefined,
      servedRequests: this.#servedRequests !== undefined,
      spaceInvites: this.options.inviteHost !== undefined,
      routedAuthV1: false,
      routedCompressionV1: false,
      syncCidReferencesV1: this.options.syncCidReferences !== false,
    };
  }

  /** A copy of the push-priority counters (Phase 6, protocol.md §3). */
  pushPriorityStats(): PushPriorityStats {
    return { ...this.#pushPriorityStats };
  }

  /** Whether the session currently tracks (has been delivered / watches)
   * ANY of `keys` — the flush loop's cheap admission gate, reused by the
   * push-priority partition (Phase 6). */
  sessionTracksAny(
    space: string,
    sessionId: string,
    keys: ReadonlySet<string>,
  ): boolean {
    const session = this.#sessions.get(space, sessionId);
    if (session === null) return false;
    for (const key of keys) {
      if (session.trackedIds.has(key)) return true;
    }
    return false;
  }

  /** Count one non-vacuous push-priority reorder (Phase 6). Called by the
   * connection's flush loop when a batch produced BOTH a prioritized and
   * a follower group. */
  notePushPrioritySplit(prioritized: number, followers: number): void {
    this.#pushPriorityStats.mixedFlushes += 1;
    this.#pushPriorityStats.prioritizedSessions += prioritized;
    this.#pushPriorityStats.followerSessions += followers;
  }

  nowSeconds(): number {
    return this.options.sessionOpenAuth.nowSeconds?.() ??
      Math.floor(Date.now() / 1000);
  }

  sessionOpenAudience(): string {
    return this.options.sessionOpenAuth.audience;
  }

  sessionOpenHandshake(): SessionOpenAuthMetadata {
    const ttl = this.options.sessionOpenAuth.challengeTtlSeconds ??
      DEFAULT_SESSION_OPEN_CHALLENGE_TTL_SECONDS;
    return {
      audience: this.sessionOpenAudience(),
      challenge: {
        value: randomHex(SESSION_OPEN_CHALLENGE_BYTES),
        expiresAt: this.nowSeconds() + ttl,
      },
    };
  }

  /** Counters for ACL decisions; `wouldDeny` is the observe-mode rollout
   *  signal (a nonzero value on a deployment means flipping to `enforce`
   *  would break that traffic). */
  readonly aclStats = { wouldDeny: 0, denied: 0 };

  /** space → the capabilities its ACL grants, by principal key, and what
   *  they were resolved from: the space's engine, its store's data version
   *  as read before the ACL, and the ACL document's revision. A space's
   *  entry is dropped when this process commits a change to its ACL, and by
   *  {@link #capabilityFor} when the store's data version has moved, which
   *  is how a grant or revocation written through another connection to
   *  the same store takes effect here at the next access. */
  #aclCapabilities = new Map<string, {
    engine: Engine.Engine;
    dataVersion: number;
    aclRevision: string | null;
    byPrincipal: Map<string, Capability | null>;
  }>();

  /** Spaces whose ACL document another connection changed, as
   *  {@link #capabilityFor} found. At the space's next refresh turn the
   *  server revokes the sessions the change deauthorized and notices the
   *  admissions it allows, as it does when an ACL commit of its own lands. */
  #aclChangedElsewhere = new Set<string>();

  #aclMode(): MemoryAclMode {
    return this.options.acl?.mode ?? "off";
  }

  #isServicePrincipal(principal: string): boolean {
    return this.options.acl?.serviceDids?.includes(principal) ?? false;
  }

  /** Whether a `session.open` may present a proof chain (`acl.delegations`). */
  #admitsDelegations(): boolean {
    return this.options.acl?.delegations !== false;
  }

  #isDelegatingPrincipal(principal: string): boolean {
    const acl = this.options.acl;
    return acl?.delegatingDids?.includes(principal) === true ||
      (acl?.isDelegatingPeer?.(principal) ?? false) !== false;
  }

  /**
   * Whether `principal` is a delegating peer that only reads here
   * (`acl.isDelegatingPeer` answers `"reads"`). Asked on each decision, as
   * the class is.
   */
  #isReadOnlyPeer(principal: string | undefined): boolean {
    const acl = this.options.acl;
    return principal !== undefined &&
      acl?.delegatingDids?.includes(principal) !== true &&
      acl?.isDelegatingPeer?.(principal) === "reads";
  }

  /**
   * Whether `session` holds a delegated READ binding (OW31) whose principal
   * is no longer in the delegating class. The class can shrink while the
   * session is open: `acl.isDelegatingPeer` stops naming a toolshed the
   * memory router's directory no longer lists. No access-list change follows
   * that, so the bound session is refused from its next decision instead of
   * reading on as the space's owner.
   */
  #bindingEnded(session: SessionState): boolean {
    return session.actingPrincipal !== undefined &&
      (session.principal === undefined ||
        !this.#isDelegatingPrincipal(session.principal));
  }

  /**
   * Binds `session` to the owner `engine`'s copy of its space now names, when
   * it was opened `actingAs: "space-owner"` by a delegating principal at a
   * time the space had no owner to bind to, as a space still being created
   * has none. The binding is the one an open would resolve now. Revoking the
   * session instead would leave it refused for good when its serving runtime
   * is in another process: nothing there hears of this access-list commit,
   * so nothing opens the session again. A session already bound keeps its
   * owner here, and `#revokeDeauthorizedSessions` revokes it when ownership
   * moves.
   */
  #bindToNewOwner(session: SessionState, engine: Engine.Engine): void {
    const { principal } = session;
    if (
      session.servingBinding !== true ||
      session.actingPrincipal !== undefined ||
      session.capabilityPrincipal !== undefined ||
      principal === undefined || !this.#isDelegatingPrincipal(principal) ||
      this.#isServicePrincipal(principal)
    ) {
      return;
    }
    const owner = this.#resolveSpaceOwnerBinding(engine, session.space);
    if (owner !== undefined) session.actingPrincipal = owner;
  }

  /**
   * Resolve the acting principal a delegated READ binding stands for
   * (OW31; `SessionDescriptor.actingAs: "space-owner"`): the space's ACL
   * OWNER — the space DID itself when self-owned (every home space),
   * else the lexicographically first concrete OWNER (deterministic when
   * an ACL names several). A space with no valid concrete-owner ACL
   * binds nothing: the envelope principal's own capability applies
   * (fresh → READ, populated-legacy → WRITE, malformed → fail closed —
   * today's rules). This resolution IS the ruled "ACL can be read with
   * service identity": the server dereferences the ACL on the
   * delegating principal's behalf.
   */
  #resolveSpaceOwnerBinding(
    engine: Engine.Engine,
    space: string,
  ): string | undefined {
    const owner = resolveSpaceOwnerOf(engine, space);
    // A space that owns itself through a delegation is not a home: a
    // profile owns itself (docs/specs/profile-delegation.md), and its DID is
    // no user to act as. The binding then resolves nothing, and the envelope
    // principal's own capability applies.
    if (
      owner === space &&
      ownsItselfByDelegation(engine, this.#spaceKindOf(engine))
    ) return undefined;
    return owner;
  }

  /**
   * Whether `space` is a Home space as `engine` stores it: its access list
   * names the space itself `OWNER`, and it does not own itself through a
   * delegation (`ownsItselfByDelegation`).
   */
  #isHome(engine: Engine.Engine, space: string): boolean {
    const state = this.#aclState(engine, space);
    return state.kind === "valid" && state.acl[space] === "OWNER" &&
      !ownsItselfByDelegation(engine, this.#spaceKindOf(engine));
  }

  /**
   * Decides, against `engine`'s copy of `session`'s space, whether the
   * space's own key is a person's identity there, and records it as
   * `session.ownKeyIsPerson` for {@link #personOf}, as
   * {@link #ownKeyIsPerson} decides it. Decided only for a session whose
   * principal or chain names the space's key, since no other session asks.
   */
  #decideOwnKey(session: SessionState, engine: Engine.Engine): void {
    const { space } = session;
    session.ownKeyIsPerson =
      session.principal === space || session.chainIssuers?.includes(space)
        ? this.#ownKeyIsPerson(engine, space)
        : undefined;
  }

  /**
   * Whether `space`'s own key is a person's identity there, as `engine`
   * stores the space: it is not a space that owns itself through a
   * delegation (`ownsItselfByDelegation`), it has history, and
   * either its access list makes its own DID OWNER, as a Home's does, or its
   * genesis did, so that a Home's user who later hands ownership to someone
   * else keeps their key, or it has no access list, as a space older than
   * access lists has not, or the space's own identity deleted it, as only a
   * Home's does, which outlives the genesis a reap removes. Any other space's key exists to sign its genesis
   * commit and, for a space that owns itself, its root delegation.
   */
  #ownKeyIsPerson(engine: Engine.Engine, space: string): boolean {
    const state = this.#aclState(engine, space);
    return Engine.serverSeq(engine) > 0 &&
      (state.kind === "missing" ||
        (state.kind === "valid" && state.acl[space] === "OWNER") ||
        (state.kind === "deleted" && state.by === space) ||
        genesisAclNamesSpaceOwner(engine, space)) &&
      !ownsItselfByDelegation(engine, this.#spaceKindOf(engine));
  }

  /**
   * Whether the key of `space` is retired, signing nothing any more: the
   * space has history and its key is not a person's
   * ({@link #ownKeyIsPerson}). A session or delegation that key signs is
   * refused ({@link #retiredKeyRefusal}), and a check outside the memory
   * server of a caller asks this of the caller's DID. A space with no store
   * has no history. Where another server holds `space`, it is asked only
   * when `askElsewhere`: for a key the access list in question names, as
   * {@link #retiredKeyRefusal} asks, since a grant to no one in particular is
   * everyone's anyway.
   *
   * @throws When the server holding `space` cannot be asked.
   */
  async spaceKeyRetired(
    space: string,
    askElsewhere: boolean = true,
  ): Promise<boolean> {
    return await this.#keyRetired(space, askElsewhere);
  }

  /**
   * {@link spaceKeyRetired}, asking the server holding `space`, when another
   * server holds it, only when `askElsewhere`.
   */
  async #keyRetired(space: string, askElsewhere: boolean): Promise<boolean> {
    if (await this.#spaceStoreExists(space)) {
      return this.#spaceKeyRetiredIn(await this.#openEngine(space), space);
    }
    const elsewhere = this.options.spaceKeyStandingElsewhere;
    if (
      !askElsewhere || elsewhere === undefined || this.#aclMode() === "off" ||
      this.options.ownsSpace?.(space) !== false ||
      this.#personKeysElsewhere.has(space)
    ) {
      return false;
    }
    const standing = await elsewhere(space);
    if (standing === "person") this.#personKeysElsewhere.put(space, true);
    return standing === "retired";
  }

  /**
   * What this server knows of `space`'s own key (`SpaceKeyStanding`), against
   * the engine open for it.
   */
  #spaceKeyStanding(
    engine: Engine.Engine,
    space: string,
  ): SpaceKeyStanding {
    if (this.#spaceKeyRetiredIn(engine, space)) return "retired";
    return this.#aclMode() !== "off" && Engine.serverSeq(engine) > 0 &&
        genesisAclNamesSpaceOwner(engine, space) &&
        !ownsItselfByDelegation(engine, this.#spaceKindOf(engine))
      ? "person"
      : "active";
  }

  /**
   * Whether `session` acts on its own space as that space's retired key,
   * under no chain or binding: a session the key opened before its genesis
   * committed. Such a session holds nothing once the genesis has landed, so
   * the access-list sweep that follows the genesis ends it, and every
   * request it makes meanwhile is refused.
   */
  #onRetiredKey(engine: Engine.Engine, session: SessionState): boolean {
    return session.principal === session.space &&
      session.capabilityPrincipal === undefined &&
      session.actingPrincipal === undefined &&
      this.#spaceKeyRetiredIn(engine, session.space);
  }

  /**
   * {@link spaceKeyRetired}, against the engine already open for `space`.
   * Never under the `off` access-list mode, which controls no access.
   */
  #spaceKeyRetiredIn(engine: Engine.Engine, space: string): boolean {
    return this.#aclMode() !== "off" && Engine.serverSeq(engine) > 0 &&
      !this.#ownKeyIsPerson(engine, space);
  }

  /**
   * The refusal of a `session.open` signed by, or presenting a proof issued
   * by, a retired space key (`spaceKeyRetired`) of any space this server
   * holds, or `null` (`docs/specs/profile-delegation.md`, "The root
   * delegation is recorded"). Such a key signs nothing after its space's
   * genesis. A proof issued by the key of the space being opened, `space`,
   * is left to {@link #rootDelegationCheck}, since it may be the space's
   * root delegation. A service or delegating principal is no space's key.
   * Another server is asked about a signer only when `space`'s access list
   * names it, since a grant to no one in particular is everyone's anyway.
   */
  async #retiredKeyRefusal(
    engine: Engine.Engine,
    space: string,
    principal: string | undefined,
    issuers: readonly string[],
  ): Promise<V2Error | null> {
    const state = this.#aclState(engine, space);
    const signers = [
      ...(principal === undefined ? [] : [principal]),
      ...issuers.filter((issuer) => issuer !== space),
    ].filter((signer) =>
      !this.#isServicePrincipal(signer) && !this.#isDelegatingPrincipal(signer)
    );
    for (const signer of signers) {
      const named = state.kind === "valid" && state.acl[signer] !== undefined;
      if (await this.#keyRetired(signer, named)) {
        return toError(
          "AuthorizationError",
          `The key of space ${signer} signs nothing after the space's genesis`,
        );
      }
    }
    return null;
  }

  /**
   * Holds the proofs that the retired key of `space`, the space being opened,
   * issued to its root delegation, which only a space that owns itself has
   * and which can only be a chain's first link. Returns the refusal of an
   * open whose chain holds any other such proof, or the CID to record as the
   * root of a space whose genesis named none and whose store records none
   * yet, which the caller records once the session has opened, with no wait
   * between this check and that record.
   */
  #rootDelegationCheck(
    engine: Engine.Engine,
    space: string,
    chain: VerifiedProofChain | undefined,
  ): { refusal: V2Error } | { record?: string } {
    const { issuers = [], proofs = [] } = chain ?? {};
    if (!issuers.includes(space) || this.#aclMode() === "off") return {};
    const refusal = (proof: number) => ({
      refusal: toError(
        "AuthorizationError",
        `memory session.open proofs refused: proof ${proof} is issued by ` +
          "the space's key and is not the space's root delegation",
      ),
    });
    // Before genesis the key has issued nothing an open could present.
    if (Engine.serverSeq(engine) === 0) return refusal(issuers.indexOf(space));
    if (!this.#spaceKeyRetiredIn(engine, space)) return {};
    const misplaced = issuers.findIndex((issuer, i) =>
      issuer === space && i > 0
    );
    if (misplaced !== -1) return refusal(misplaced);
    const state = this.#aclState(engine, space);
    const recorded = Engine.recordedRootDelegation(engine);
    const [root] = proofs;
    if (
      state.kind !== "valid" || state.acl[space] !== "OWNER" ||
      !hasRootDelegationShape(root) ||
      (recorded !== undefined && recorded !== root.cid)
    ) {
      return refusal(0);
    }
    return recorded === undefined ? { record: root.cid } : {};
  }

  /**
   * The person `session` stands for (`docs/features/active-user-counting.md`),
   * or `undefined`. A serving loop's own session, and a session whose
   * principal is not a person's, stands for nobody. Any other session stands
   * for the first person's identity among its chain's issuers, root first,
   * and then its principal. The `*` principal, service principals, and
   * delegating principals are not people's identities, and neither is a
   * space's own key unless `session.ownKeyIsPerson` says it is. The
   * delegating class is read as it is at the call, so a toolshed identity the
   * memory router's directory starts or stops listing is judged anew on a
   * session that is already open.
   */
  #personOf(session: SessionState): string | undefined {
    const { principal, space } = session;
    const isPerson = (did: string) =>
      did !== ANYONE_USER && !this.#isServicePrincipal(did) &&
      !this.#isDelegatingPrincipal(did) &&
      (did !== space || session.ownKeyIsPerson === true);
    return session.servingOwn === true || principal === undefined ||
        !isPerson(principal)
      ? undefined
      : [...(session.chainIssuers ?? []), principal].find(isPerson);
  }

  /**
   * Sets the attributes that say whom `span`'s work is for, each when
   * `session` has one: `user.did`, the principal that signed the session's
   * open, and `enduser.id`, the person the session stands for. A span that
   * records nothing gets neither, so the person is decided only for spans
   * that keep it. Attributes only accumulate on a span, so one set again
   * after the person is decided afresh keeps an `enduser.id` it already
   * carried.
   */
  #attributeSpan(span: Span, session: SessionState): void {
    if (!span.isRecording()) return;
    if (session.principal !== undefined && session.principal !== ANYONE_USER) {
      span.setAttribute("user.did", session.principal);
    }
    const person = this.#personOf(session);
    if (person !== undefined) span.setAttribute("enduser.id", person);
  }

  /**
   * The space's resolved ACL OWNER, for the executor's server-side
   * space-root ensure (OW45 arm-B server-ensure stage 1, design PR
   * #6209 §4 option (b)): the ensure's creation run carries an
   * owner-resolved per-run CFC trust snapshot — the follow-up OW59's
   * Q3 caveat pre-named — and derives its home-space predicate from
   * the ACL and the declared kind (self-owned and declaring none =
   * home), because a serving runtime's `userIdentityDID` is the SERVICE
   * DID. This is the ACL read the
   * delegated READ binding ({@link #resolveSpaceOwnerBinding}) starts
   * from, exposed as a first-class read: it IS the ruled "ACL can be
   * read with service identity" (OW31, RULED 2026-08-19). A self-owned
   * space resolves to its own DID whatever kind it declares; only the
   * binding reads the kind, and a caller deciding whether a space is a
   * home reads it too. `undefined` means no valid concrete-owner ACL
   * resolves (missing, invalid, retracted, or ANYONE-only) — callers
   * fail closed, never substitute the service DID (OW53's ruled shape;
   * `homeSpacePrincipalFor`'s posture).
   */
  resolveSpaceOwner(
    engine: Engine.Engine,
    space: string,
  ): string | undefined {
    return resolveSpaceOwnerOf(engine, space);
  }

  #invalidateAclCapabilities(space: string): void {
    this.#aclCapabilities.delete(space);
  }

  #aclState(engine: Engine.Engine, space: string): AclState {
    return readAclState(engine, space);
  }

  /**
   * The refusal of every command to `space` when it is deleted, or `null`
   * when it is not (INV-15). It holds in every ACL mode, and comes before
   * every other check a command meets once it is routed and its session
   * found.
   */
  #deletedRefusal(engine: Engine.Engine, space: string): V2Error | null {
    const state = this.#aclState(engine, space);
    return state.kind === "deleted"
      ? deletedSpaceError(space, state.seq)
      : null;
  }

  /**
   * The refusal of a command a connection has routed to `space`, and found
   * the session of where it names one, when the space is deleted, or `null`
   * when it is not (INV-15). In every ACL mode. A space with no store is not
   * deleted, and none is created for it here.
   */
  async deletedSpaceRefusal(space: string): Promise<V2Error | null> {
    if (!(await this.#spaceStoreExists(space))) return null;
    return this.#deletedRefusal(await this.#openEngine(space), space);
  }

  /**
   * Like {@link deletedSpaceRefusal}, from the engine already open for
   * `space`, without waiting, for a request answered as it is handed over.
   * A session open on `space` has that engine open, since its open opened
   * it, and the engine stays open once the space's deletion has revoked its
   * sessions; with none open, `null`.
   */
  deletedSpaceRefusalNow(space: string): V2Error | null {
    const engine = this.#resolvedEngines.get(space);
    return engine === undefined ? null : this.#deletedRefusal(engine, space);
  }

  #resolveCapability(
    engine: Engine.Engine,
    space: string,
    principal: string | undefined,
  ): Capability | null {
    const state = this.#aclState(engine, space);
    if (state.kind === "valid") {
      return (principal !== undefined ? state.acl[principal] : undefined) ??
        state.acl[ANYONE_USER] ?? null;
    }
    if (state.kind === "missing" && principal !== undefined) {
      if (Engine.serverSeq(engine) === 0) {
        // A space with no history: its own identity may write the genesis
        // ACL, which is all it may do as the space. Past genesis the space
        // DID holds only what that ACL grants it, like any other principal.
        // Everyone else reads nothing into it until then.
        return principal === space ? "OWNER" : "READ";
      }
      // Temporary pre-launch compatibility: populated spaces without an ACL
      // are public to authenticated principals.
      return "WRITE";
    }
    // Malformed and ownerless ACLs fail closed. A service DID may still
    // repair them explicitly. A deleted space's deletion tombstone grants
    // nothing to anyone, and no one may repair it.
    return null;
  }

  #capabilityFor(
    engine: Engine.Engine,
    space: string,
    principal: string | undefined,
  ): Capability | null {
    // A service DID is OWNER whatever the ACL says, so neither the store nor
    // the cache is consulted for it.
    if (principal !== undefined && this.#isServicePrincipal(principal)) {
      return "OWNER";
    }
    const key = principal ?? "";
    // The version is read before the ACL, never after: a commit from another
    // connection landing between the two pairs the old version with the new
    // list, and the next check re-reads; the other order would pair the new
    // version with the old list and serve it until the version next moved.
    const dataVersion = Engine.dataVersion(engine);
    let cached = this.#aclCapabilities.get(space);
    if (
      cached !== undefined &&
      (cached.engine !== engine || cached.dataVersion !== dataVersion)
    ) {
      this.#invalidateAclCapabilities(space);
      // Another connection committed to the store. Only a commit that moved
      // the ACL document calls for the follow-ups of an ACL change; any
      // other costs the re-read alone. A version from another engine says
      // nothing about this one's connection.
      if (
        cached.engine === engine &&
        cached.aclRevision !== this.#aclRevision(engine, space)
      ) {
        this.#aclChangedElsewhere.add(space);
        this.markSpaceDirty(space, [toDirtyKey(aclDocId(space))]);
      }
      cached = undefined;
    }
    if (cached !== undefined && cached.byPrincipal.has(key)) {
      return cached.byPrincipal.get(key) ?? null;
    }
    const capability = this.#resolveCapability(engine, space, principal);
    if (cached === undefined) {
      cached = {
        engine,
        dataVersion,
        aclRevision: this.#aclRevision(engine, space),
        byPrincipal: new Map(),
      };
      this.#aclCapabilities.set(space, cached);
    }
    cached.byPrincipal.set(key, capability);
    return capability;
  }

  /** The revision of `space`'s ACL document, `seq/opIndex`, or `null` when
   *  its store holds no row for it. */
  #aclRevision(engine: Engine.Engine, space: string): string | null {
    const state = Engine.readState(engine, { id: aclDocId(space) });
    return state === null ? null : `${state.seq}/${state.opIndex}`;
  }

  /**
   * The `seq` at which `space`'s ACL document is stored, or 0 when its store
   * holds none: the `aclRevision` a refusal the ACL's state decided carries
   * (`04-protocol.md` §4.5.1). It names the same revision for as long as the
   * document stands, whatever else the space commits meanwhile.
   */
  #aclDocumentSeq(engine: Engine.Engine, space: string): number {
    return Engine.readState(engine, { id: aclDocId(space) })?.seq ?? 0;
  }

  /** Evaluate the ACL policy for a message. Returns `null` when the message
   *  may proceed and a typed error when it must be rejected. In `observe`, an
   *  ordinary capability shortfall is counted and logged; invalid ACL state
   *  still fails closed. `servingBinding` says the message comes from a
   *  session opened `actingAs: "space-owner"`, or is that open. */
  #authorizeMessageWithEngine(
    engine: Engine.Engine,
    space: string,
    principal: string | undefined,
    requirement: Capability,
    servingBinding = false,
  ): V2Error | null {
    if (
      this.options.ownsSpace !== undefined && !this.options.ownsSpace(space)
    ) {
      return toError("AuthorizationError", "Routed memory request denied");
    }
    // A delegating peer that only reads here is refused every request needing
    // more, whatever the access list grants it, `ANYONE` included. In `off`
    // mode some requests never reach this check; a host that admits such
    // peers enforces access lists.
    if (requirement !== "READ" && this.#isReadOnlyPeer(principal)) {
      return readOnlyPeerRefusal(principal!);
    }
    // A connection's command meets the deletion check before it gets here,
    // but this policy answers for every caller: past this point, `observe`
    // relaxes a shortfall and a service DID is OWNER whatever the ACL says,
    // and neither may reach a deleted space (INV-15).
    const deleted = this.#deletedRefusal(engine, space);
    if (deleted !== null) return deleted;
    if (this.options.requireExplicitAcl === true) {
      const kind = this.#aclState(engine, space).kind;
      // Creation: until its genesis ACL lands, a space with no history
      // admits its own DID alone, which `#resolveCapability` makes OWNER.
      const genesis = kind === "missing" && principal === space &&
        Engine.serverSeq(engine) === 0;
      // Operators: a service DID may give a space with history an ACL, or
      // repair an invalid one, as in direct mode, so legacy spaces can be
      // given ACLs after cutover. It already acts as OWNER of every space
      // that has one. A space with no history is its own DID's to create,
      // so no operator writes its genesis ACL. An invalid ACL is a stored
      // document, so its space has history too.
      const operator = principal !== undefined &&
        this.#isServicePrincipal(principal) && Engine.serverSeq(engine) > 0;
      // Serving: a delegating principal's owner-bound session reads a space
      // with no history, as every principal may outside Mode A. A serving
      // runtime can reach a space while its creator is still making it; its
      // session reads the empty space and binds to the owner the genesis
      // ACL names (`#bindToNewOwner`). It writes nothing until then.
      const serving = servingBinding && kind === "missing" &&
        requirement === "READ" && Engine.serverSeq(engine) === 0 &&
        principal !== undefined && this.#isDelegatingPrincipal(principal);
      if (kind !== "valid" && !genesis && !operator && !serving) {
        return toError("AuthorizationError", "Routed memory request denied");
      }
    }
    if (this.#aclMode() === "off") return null;
    const capability = this.#capabilityFor(engine, space, principal);
    if (capability !== null && isCapable(capability, requirement)) {
      return null;
    }
    const principalLabel = principal ?? "<anonymous>";
    if (this.#aclState(engine, space).kind === "invalid") {
      this.aclStats.denied += 1;
      return toError(
        "AuthorizationError",
        `Space ${space} has a malformed, ownerless, or retracted ACL`,
        {
          permanentEvidence: true,
          aclRevision: this.#aclDocumentSeq(engine, space),
        },
      );
    }
    // Observe mode relaxes ordinary shortfalls only. An OWNER requirement —
    // writing a space's ACL, but for a member removing its own entry, or
    // registering a disk source — is enforced in every mode but `off`, so
    // staging never lets a principal take a space over.
    if (this.#aclMode() === "observe" && requirement !== "OWNER") {
      this.aclStats.wouldDeny += 1;
      console.warn(
        `[memory-acl] would deny ${requirement} on ${space} for ` +
          `${principalLabel} (capability: ${capability ?? "none"})`,
      );
      return null;
    }
    this.aclStats.denied += 1;
    return toError(
      "AuthorizationError",
      `Principal ${principalLabel} lacks ${requirement} on space ${space}`,
      {
        permanentEvidence: true,
        aclRevision: this.#aclDocumentSeq(engine, space),
      },
    );
  }

  /**
   * The authorization of a message in `off` mode, which admits every one. The
   * request handlers call it in that mode alone, and authorize through
   * {@link #authorizeCurrentSessionWithEngine} in every other. It keeps off
   * mode's historical asynchronous shape: callers await this immediate
   * return, then independently await their read engine/evaluation. Some
   * legacy runtime ordering depends on those two yield points.
   */
  #offModeAuthorization(): Promise<null> {
    return Promise.resolve(null);
  }

  #assertRoutedAuthority(session: SessionState): void {
    if (session.routedAuthority?.() === false) {
      throw authorizationError("Routed memory authority ended");
    }
  }

  #authorizeCurrentSessionWithEngine(
    engine: Engine.Engine,
    space: string,
    sessionId: string,
    session: SessionState,
    requirement: Capability,
  ): V2Error | null {
    if (session.routedAuthority?.() === false) {
      return toError("SessionRevokedError", "Routed memory authority ended");
    }
    if (this.#sessions.get(space, sessionId) !== session) {
      return toError("SessionError", "Unknown session for space");
    }
    if (this.#bindingEnded(session)) {
      return toError(
        "SessionRevokedError",
        "The session's principal is no longer a delegating principal",
      );
    }
    if (this.#onRetiredKey(engine, session)) {
      return toError(
        "AuthorizationError",
        `The key of space ${space} signs nothing after the space's genesis`,
      );
    }
    // The delegated READ binding (OW31, READ side RULED 2026-08-19): a
    // bound session's READ-class decisions resolve as the ACTING user
    // (the space's owner). WRITE and OWNER requirements resolve against
    // the ENVELOPE principal only — the binding grants no write path;
    // served writes ride the wave's §2b delegated carriage, and a
    // session-plane write by the serving identity stays refused (the
    // observe-mode canary's subject).
    // A proof chain's root issuer resolves every requirement: it is the
    // principal whose grant the session acts under, OWNER included
    // (04-protocol.md §4.5.1).
    const principal = session.capabilityPrincipal ??
      (requirement === "READ"
        ? session.actingPrincipal ?? session.principal
        : session.principal);
    // A chain's root resolves the requirement, but the session's own
    // principal is asked too: a peer the host has since made read-only
    // writes nothing under a grant it was handed while it was delegating.
    if (requirement !== "READ" && this.#isReadOnlyPeer(session.principal)) {
      return readOnlyPeerRefusal(session.principal!);
    }
    return this.#authorizeMessageWithEngine(
      engine,
      space,
      principal,
      requirement,
      session.servingBinding === true,
    );
  }

  /**
   * The kind the genesis receipt of the space `engine` stores declares, or
   * `undefined` when it declares none or the space has no history yet.
   */
  #spaceKindOf(engine: Engine.Engine): string | undefined {
    // A space with no history has no receipt to read, and one yet to come.
    if (Engine.serverSeq(engine) === 0) return undefined;
    if (!this.#spaceKinds.has(engine)) {
      this.#spaceKinds.set(engine, readSpaceKind(engine));
    }
    return this.#spaceKinds.get(engine);
  }

  /**
   * Whether the store of the space `engine` holds the instance-naming mark
   * (INV-16).
   */
  #hasInstanceNameMark(engine: Engine.Engine): boolean {
    if (this.#instanceNameMarked.has(engine)) return true;
    if (!Engine.hasInstanceNameMark(engine)) return false;
    this.#instanceNameMarked.add(engine);
    return true;
  }

  /**
   * After a commit marked `space` (INV-16), drop its live sessions that do
   * not declare `instanceNames: true`, as {@link #revokeDeauthorizedSessions}
   * drops the sessions an access-list change leaves without READ, and tell
   * each one's connection with the `session/revoked` reason
   * `instance-names`. The commit refusal is what keeps their commits out;
   * this tells their clients. The marking commit's own session declares
   * naming, so it is never among them.
   */
  #revokePositionalSessions(space: string): void {
    for (const session of this.#sessions.sessionsForSpace(space)) {
      if (session.instanceNames === true) continue;
      this.#sessions.remove(space, session.id);
      if (session.ownerConnectionId !== null) {
        this.#connections.get(session.ownerConnectionId)?.revokeSession(
          space,
          session.id,
          "instance-names",
        );
      }
    }
  }

  /** Enforce ACL document shape and fresh-space genesis in the `observe` and
   *  `enforce` modes alike, apart from the access decision those modes
   *  differ on. These are storage invariants: an invalid ACL or an ordinary
   *  first write would make later enforcement ambiguous or impossible. The
   *  `off` mode skips them, and checks only the facts a genesis commit
   *  declares ({@link GENESIS_DECLARATIONS}), which every mode admits only
   *  on a space-key genesis matching its session's intent. `committer` is
   *  the principal the commit is made as, with the genesis facts its session
   *  declared: a session's own, or a served run's carried actor, which
   *  declares none. */
  #validateAclCommit(
    engine: Engine.Engine,
    space: string,
    committer: Pick<
      SessionState,
      "principal" | "capabilityPrincipal" | "genesisRoot" | "spaceKind"
    >,
    commit: ClientCommit,
  ): V2Error | null {
    // A deleted space is refused ahead of the shape and genesis checks, in
    // every mode (INV-15).
    const deleted = this.#deletedRefusal(engine, space);
    if (deleted !== null) return deleted;
    const principal = committer.principal;
    for (const declaration of GENESIS_DECLARATIONS) {
      const declared = commit[declaration.field];
      const intended = committer[declaration.field];
      if (declared !== undefined) {
        if (!declaration.isValid(declared)) {
          return toError("ProtocolError", declaration.invalid);
        }
        if (!isSpaceKeyAclGenesis(engine, space, principal, commit)) {
          return toError(
            "AuthorizationError",
            `${declaration.declared} requires space-key ACL genesis`,
          );
        }
        if (!valueEqual(declared, intended)) {
          return toError(
            "AuthorizationError",
            `${declaration.sealed} must match the authenticated session intent`,
          );
        }
      } else if (Engine.serverSeq(engine) === 0 && intended !== undefined) {
        return toError(
          "AuthorizationError",
          "The genesis commit must retain the authenticated " +
            `${declaration.intent} intent`,
        );
      }
    }
    // The root delegation is the space key's own statement in the one commit
    // it makes, so no session intent stands beside it.
    if (
      commit.rootDelegation !== undefined &&
      !isSpaceKeyAclGenesis(engine, space, principal, commit)
    ) {
      return toError(
        "AuthorizationError",
        "A root delegation requires space-key ACL genesis",
      );
    }
    // A commit that writes a deletion tombstone is held to INV-12's shape
    // and INV-15's clauses in every mode, `off` included, and to nothing
    // else of the list's validity.
    if (isDeletionAttempt(space, commit)) {
      return this.#deletionCommitRefusal(engine, space, committer, commit);
    }
    if (this.#aclMode() === "off") return null;

    const aclTouched = commitTouchesAclDoc(commit.operations, space);
    if (!aclTouched) {
      // Ordinary writes to established spaces need no genesis shape check.
      // Their current ACL and ownership are enforced by message
      // authorization.
      if (Engine.serverSeq(engine) !== 0) return null;
      // A space with no history has no ACL yet, so its genesis comes first.
      return toError(
        "AuthorizationError",
        `Space ${space} requires an ACL genesis commit before ordinary writes`,
      );
    }
    const state = this.#aclState(engine, space);

    const shape = aclCommitShapeRefusal(space, commit);
    if (shape !== null) return shape;
    const operation = commit.operations[0] as SetOperation;
    const acl = operation.value?.value;
    if (!isACL(acl) || !hasConcreteOwner(acl)) {
      return toError(
        "ProtocolError",
        "ACL must be valid and retain at least one concrete OWNER",
      );
    }
    if (
      state.kind === "missing" &&
      (principal === undefined ||
        (principal !== space && !this.#isServicePrincipal(principal)))
    ) {
      return toError(
        "AuthorizationError",
        `Only the space identity or a service DID may initialize ${space}`,
      );
    }
    return null;
  }

  /**
   * Helper for {@link #validateAclCommit} and the transact's write
   * transaction, which decides `commit`, writing a deletion tombstone to
   * `space`'s ACL document, against INV-15: `null` to admit it, or the
   * refusal. After INV-12's shape clauses, it is refused unless its deletion
   * tombstone names `committer` and nothing else, the committer of a Home
   * (a space whose stored list grants its own DID OWNER while it declares no
   * kind) is the Home's own DID acting as itself, and the stored list is
   * valid with one entry, at OWNER, naming `committer` or the principal its
   * capability resolves to through a proof chain. A service DID's implicit
   * OWNER does not count: the stored list has to name the principal.
   */
  #deletionCommitRefusal(
    engine: Engine.Engine,
    space: string,
    committer: Pick<SessionState, "principal" | "capabilityPrincipal">,
    commit: ClientCommit,
  ): V2Error | null {
    const shape = aclCommitShapeRefusal(space, commit);
    if (shape !== null) return shape;
    const tombstone = (commit.operations[0] as SetOperation).value?.value;
    if (
      !isDeletionTombstone(tombstone) ||
      committer.principal === undefined ||
      tombstone.deleted.by !== committer.principal
    ) {
      return toError(
        "ProtocolError",
        "A deletion tombstone must name the deleting principal and nothing " +
          "else",
      );
    }
    if (this.#isHome(engine, space) && committer.principal !== space) {
      return toError(
        "AuthorizationError",
        "A Home space is deleted only by its own identity",
      );
    }
    const state = this.#aclState(engine, space);
    const entries = state.kind === "valid" ? Object.entries(state.acl) : [];
    const [member, capability] = entries[0] ?? [];
    if (
      entries.length !== 1 || capability !== "OWNER" ||
      (member !== committer.principal &&
        member !== committer.capabilityPrincipal)
    ) {
      return toError(
        "AuthorizationError",
        `Only the sole member of ${space} may delete it`,
      );
    }
    return null;
  }

  /**
   * The capability check of `commit`, made as `principal` to `space`, whose
   * shape {@link #validateAclCommit} admitted. A commit that leaves the ACL
   * document alone needs `WRITE`. One that writes it changes who may access
   * the space, so it needs `OWNER`, with one exception: a member removing its
   * own entry and nothing else ({@link #isSelfRemoval}, INV-12) needs only
   * `READ`, which any entry grants. That holds in `observe` mode as in
   * `enforce`. A session's transact and a served run's access-list change
   * are both admitted through this check.
   */
  #authorizeCommitWithEngine(
    engine: Engine.Engine,
    space: string,
    principal: string | undefined,
    commit: ClientCommit,
  ): V2Error | null {
    // A self-removal needs only READ, but a peer that only reads commits
    // nothing.
    if (this.#isReadOnlyPeer(principal)) return readOnlyPeerRefusal(principal!);
    const requirement: Capability =
      !commitTouchesAclDoc(commit.operations, space)
        ? "WRITE"
        : this.#isSelfRemoval(engine, space, principal, commit)
        ? "READ"
        : "OWNER";
    return this.#authorizeMessageWithEngine(
      engine,
      space,
      principal,
      requirement,
    );
  }

  /**
   * Whether `commit`, whose shape {@link #validateAclCommit} admitted, is
   * `principal` removing its own entry from the access list of `space` and
   * nothing else: the stored document, every field and every other entry as
   * stored, less `principal`'s entry. A stored list with a `"*"` entry admits
   * no such removal, since `principal` would keep what that entry grants, and
   * neither does a list without an entry for `principal`. Any member may make
   * this change, whatever level its entry holds (INV-12).
   */
  #isSelfRemoval(
    engine: Engine.Engine,
    space: string,
    principal: string | undefined,
    commit: ClientCommit,
  ): boolean {
    if (principal === undefined || principal === ANYONE_USER) return false;
    const state = this.#aclState(engine, space);
    if (
      state.kind !== "valid" || state.acl[ANYONE_USER] !== undefined ||
      state.acl[principal] === undefined
    ) {
      return false;
    }
    const stored = Engine.readState(engine, { id: aclDocId(space) });
    const operation = commit.operations[0];
    if (stored?.document == null || operation?.op !== "set") return false;
    const { [principal]: _removed, ...remaining } = state.acl;
    return valueEqual(
      operation.value as FabricValue,
      { ...stored.document, value: remaining } as FabricValue,
    );
  }

  /**
   * Writer sessions that de-authorized themselves in a commit, a deletion
   * among them: their `session/revoked`, for its connection and with its
   * reason, is held until after the transact verdict goes out.
   */
  #deferredSelfRevocations = new Map<
    string,
    {
      connectionId: string | null;
      reason: SessionRevokedMessage["reason"];
    }
  >();

  deliverDeferredSelfRevocation(space: string, sessionId: string): void {
    const key = `${space}\0${sessionId}`;
    const deferred = this.#deferredSelfRevocations.get(key);
    if (deferred === undefined) {
      return;
    }
    this.#deferredSelfRevocations.delete(key);
    if (deferred.connectionId !== null) {
      this.#connections.get(deferred.connectionId)?.revokeSession(
        space,
        sessionId,
        deferred.reason,
      );
    }
  }

  /**
   * Brings the sessions on `space` up to date after a change to its access
   * list: decides again whether the space's own key is a person's for each,
   * binds the owner-bound sessions that had no owner to bind to
   * ({@link #bindToNewOwner}), revokes those the list no longer admits, and
   * notices the admissions it now allows. It also retires the invitations
   * whose issuer the list no longer names an owner.
   * `writerSessionId` names the session whose commit made the change, as
   * {@link #revokeDeauthorizedSessions} takes it.
   */
  #accessListChanged(
    engine: Engine.Engine,
    space: string,
    writerSessionId?: string,
  ): void {
    for (const session of this.#sessions.sessionsForSpace(space)) {
      this.#decideOwnKey(session, engine);
      this.#bindToNewOwner(session, engine);
    }
    this.#revokeDeauthorizedSessions(engine, space, writerSessionId);
    this.#revokeRetiredKeySessionsElsewhere(engine, space);
    this.#noticeAdmissions(engine, space);
    // A space that rests on `space` may hold an instance of an actor the
    // list no longer grants, so each pulls again before it rests on.
    this.#disarmCurrencyReaders(space);
  }

  /**
   * Publishes the move of the invitation ledger's revision document that a
   * retirement made (`retireUnownedInvitesWith`), as an invitation
   * operation's is; nothing where it retired no invitation that `list`
   * returns. An issuer the access list no longer names an owner cannot honor
   * their invitations, so a commit that can take `OWNER` from someone retires
   * them in its own transaction, and tells of it here once that has landed.
   */
  #publishRetirement(
    space: string,
    revision: Engine.AppliedCommit | undefined,
  ): void {
    if (revision === undefined) return;
    this.markSpaceDirty(space, [toDirtyKey(SPACE_INVITES_REVISION_DOC_ID)]);
    this.#notifyCommitAdmitted({
      space,
      seq: revision.seq,
      class: "system",
      sessionId: "invite-service",
      writes: [{ id: SPACE_INVITES_REVISION_DOC_ID, scopeKey: "space" }],
    });
  }

  /**
   * Revokes the sessions `space`'s key opened as itself in the other spaces
   * this server holds, once the space's genesis has retired that key: they
   * were admitted before the key was retired, and it now signs nothing. The
   * key's sessions on `space` itself are {@link #revokeDeauthorizedSessions}'s.
   */
  #revokeRetiredKeySessionsElsewhere(
    engine: Engine.Engine,
    space: string,
  ): void {
    if (!this.#spaceKeyRetiredIn(engine, space)) return;
    for (const session of this.#sessions.sessionsForPrincipal(space)) {
      if (
        session.space === space || session.capabilityPrincipal !== undefined ||
        session.actingPrincipal !== undefined
      ) continue;
      this.#sessions.remove(session.space, session.id);
      if (session.ownerConnectionId !== null) {
        this.#connections.get(session.ownerConnectionId)?.revokeSession(
          session.space,
          session.id,
          "unauthorized",
        );
      }
    }
  }

  /**
   * After an ACL change, drop live sessions whose principal no longer holds
   * READ (enforce mode only): per-message gating alone would still let their
   * already-registered subscriptions receive pushes. The owning connection
   * gets a session/revoked("unauthorized"), which the client treats as a
   * terminal session close (no reopen loop — a reopen attempt is denied at
   * session.open). The session that made the triggering ACL write
   * (`writerSessionId`) is still dropped from the registry — so it receives no
   * further pushes — but is NOT sent the terminal revocation, so it gets this
   * transact's response first (a self-removal otherwise reads as a failure).
   * Its next message fails closed as an unknown session.
   */
  #revokeDeauthorizedSessions(
    engine: Engine.Engine,
    space: string,
    writerSessionId?: string,
  ): void {
    // A deleted space leaves no session open, in any mode.
    if (this.#aclState(engine, space).kind === "deleted") {
      this.#revokeDeletedSpaceSessions(space, writerSessionId);
      return;
    }
    if (this.#aclMode() !== "enforce") return;
    for (const session of this.#sessions.sessionsForSpace(space)) {
      // A delegated READ binding (OW31) is judged as its acting user,
      // AND against the CURRENT owner resolution: an ACL change that
      // moves ownership revokes the bound session even when the stale
      // acting principal still holds READ (the self-owned space's
      // implicit-OWNER short-circuit included — the Codex P1 finding
      // on #6156), so the serving plane's next mount re-binds the new
      // owner instead of reading indefinitely under a stale identity.
      if (
        session.actingPrincipal !== undefined &&
        this.#resolveSpaceOwnerBinding(engine, space) !==
          session.actingPrincipal
      ) {
        this.#sessions.remove(space, session.id);
        if (session.ownerConnectionId !== null) {
          this.#connections.get(session.ownerConnectionId)?.revokeSession(
            space,
            session.id,
            "unauthorized",
          );
        }
        continue;
      }
      // A session on a retired key is not told of a later grant: only an
      // owner naming the space's own DID OWNER, which makes its key a
      // person's, would admit the key again, and then through a new open.
      const retired = this.#onRetiredKey(engine, session);
      const capability = retired ? null : this.#capabilityFor(
        engine,
        space,
        session.capabilityPrincipal ?? session.actingPrincipal ??
          session.principal,
      );
      if (capability !== null && isCapable(capability, "READ")) continue;
      if (session.actingPrincipal === undefined && !retired) {
        this.#awaitAdmission(
          session.ownerConnectionId,
          space,
          session.principal,
        );
      }
      // Drop the de-authorized session from the registry: the refresh loop
      // iterates registered sessions, so removal stops all further watch
      // pushes, and its next message fails closed (Unknown session).
      this.#sessions.remove(space, session.id);
      if (session.id === writerSessionId) {
        // The writer's own session — it just removed its own access. Do not
        // send the terminal session/revoked BEFORE its transact response
        // (the client treats it as terminal and would turn this successful
        // self-removal into a reported failure) — but it MUST still arrive
        // after the verdict: the session is detached, so no marker frame
        // can ever reach it, and the revocation is what releases the
        // client's parked accept (consumer-teardown application).
        this.#deferredSelfRevocations.set(`${space}\0${session.id}`, {
          connectionId: session.ownerConnectionId,
          reason: "unauthorized",
        });
        continue;
      }
      if (session.ownerConnectionId !== null) {
        this.#connections.get(session.ownerConnectionId)?.revokeSession(
          space,
          session.id,
          "unauthorized",
        );
      }
    }
  }

  /**
   * Revokes every session open on `space`, which is deleted, with the
   * `session/revoked` reason `deleted`, in every mode, and records no
   * admission wait for any of them, since none comes (INV-15). The session
   * that committed the deletion (`writerSessionId`) is dropped from the
   * registry at once and gets its revocation after its transact response,
   * as a member's session does when it removes its own entry.
   */
  #revokeDeletedSpaceSessions(space: string, writerSessionId?: string): void {
    for (const session of this.#sessions.sessionsForSpace(space)) {
      this.#sessions.remove(space, session.id);
      if (session.id === writerSessionId) {
        this.#deferredSelfRevocations.set(`${space}\0${session.id}`, {
          connectionId: session.ownerConnectionId,
          reason: "deleted",
        });
        continue;
      }
      if (session.ownerConnectionId !== null) {
        this.#connections.get(session.ownerConnectionId)?.revokeSession(
          space,
          session.id,
          "deleted",
        );
      }
    }
  }

  /**
   * Revokes every session still open on `space`, which a command has just
   * found deleted, with the reason `deleted`. A deletion committed through
   * another connection reaches this server no other way: no commit of its
   * own announces it. A connection calls this once it has sent the refusal,
   * so a session's command is answered before its revocation (INV-15).
   */
  noticeDeletedSpace(space: string): void {
    this.#revokeDeletedSpaceSessions(space);
  }

  /**
   * Records that `principal` was refused `space` on `connectionId`, so that
   * an access-list change admitting it tells that connection
   * (`#noticeAdmissions()`). A routed connection records nothing, and
   * neither does one whose peer did not advertise `admissionNotice`.
   *
   * The callers in this file record nothing for a session opened
   * `actingAs: "space-owner"`. Only a serving runtime opens one. An
   * access-list change that gives its space an owner binds it in place
   * ({@link #bindToNewOwner}), so a serving runtime in another process,
   * which hears of no commit here, reads on. One a change does revoke, a
   * co-hosted serving runtime opens again through ordinary admission once
   * its host tells it of the commit (`noteSpaceAclChanged()`).
   */
  #awaitAdmission(
    connectionId: string | null,
    space: string,
    principal: string | undefined,
  ): void {
    if (connectionId === null || principal === undefined) return;
    const connection = this.#connections.get(connectionId);
    if (
      connection === undefined || connection.routed ||
      !connection.admissionNotice
    ) {
      return;
    }
    this.#admissionWaiters.add(connectionId, space, principal);
  }

  /**
   * After an access-list change, sends `session/admissible` to each
   * connection that was refused `space` for a principal that now holds
   * `READ` there. Each refusal is told once.
   */
  #noticeAdmissions(engine: Engine.Engine, space: string): void {
    if (!this.isAclActive()) return;
    const admitted = this.#admissionWaiters.take(space, (principal) => {
      const capability = this.#capabilityFor(engine, space, principal);
      return capability !== null && isCapable(capability, "READ");
    });
    // A principal refused on a connection still open and held from a closed
    // one is told once per connection, on the union of the two.
    const recipients = new Map<string, Set<Connection>>();
    for (const { connectionId, principal } of admitted) {
      let connections = recipients.get(principal);
      if (connections === undefined) {
        connections = new Set();
        recipients.set(principal, connections);
      }
      if (connectionId === undefined) {
        for (const connection of this.#connectionsServing(principal)) {
          connections.add(connection);
        }
      } else {
        const connection = this.#connections.get(connectionId);
        if (connection !== undefined) connections.add(connection);
      }
    }
    for (const [principal, connections] of recipients) {
      for (const connection of connections) {
        connection.sendAdmissible(space, principal);
      }
    }
  }

  /**
   * The connections a held refusal of `principal` is told on: those holding
   * one of its sessions, in any space, under a lease that has not run out,
   * and those whose `connection.auth` holds it, less the routed ones and
   * those whose peer did not advertise
   * `admissionNotice`.
   */
  #connectionsServing(principal: string): Connection[] {
    const ids = new Set<string>();
    for (const session of this.#sessions.sessionsForPrincipal(principal)) {
      if (
        session.ownerConnectionId !== null &&
        this.#connections.get(session.ownerConnectionId)?.servesSession(
          session.space,
          session.id,
        )
      ) {
        ids.add(session.ownerConnectionId);
      }
    }
    for (const [id, connection] of this.#connections) {
      if (connection.hasPrincipal(principal)) ids.add(id);
    }
    const serving: Connection[] = [];
    for (const id of ids) {
      const connection = this.#connections.get(id);
      if (
        connection !== undefined && !connection.routed &&
        connection.admissionNotice
      ) {
        serving.push(connection);
      }
    }
    return serving;
  }

  /**
   * Creates a connection whose messages `send` delivers. `syncParts` bounds
   * the messages a sync is split into for a client that takes a sync in
   * parts; without it, every sync goes whole. `options.inProcess` says the
   * peer runs in this process; a connection from another process leaves it
   * unset, and the read row (protocol.md §2) treats its sessions as another
   * process's. `options.leaseHolderInstance` names the holder component of
   * a peer that acquires leases under one of its own.
   */
  connect(
    send: Send,
    syncParts?: PartLimits,
    options: ServerConnectOptions = {},
  ): Connection {
    const connection = new Connection(
      crypto.randomUUID(),
      this,
      send,
      undefined,
      syncParts,
      options.inProcess === true,
      options.leaseHolderInstance,
    );
    this.#connections.set(connection.id, connection);
    return connection;
  }

  /**
   * Creates one ticketed backend context with independent client authority.
   * `syncParts` bounds the messages a sync is split into for a client that
   * takes a sync in parts.
   */
  connectRouted(
    send: Send,
    owns: (space: string) => boolean,
    syncParts?: PartLimits,
  ): Connection {
    if (this.#aclMode() !== "enforce" || this.options.ownsSpace === undefined) {
      throw authorizationError(
        "Routed memory requires enforced ACLs and ownership fencing",
      );
    }
    const connection = new Connection(
      crypto.randomUUID(),
      this,
      send,
      owns,
      syncParts,
    );
    this.#connections.set(connection.id, connection);
    return connection;
  }

  isAclActive(): boolean {
    return this.#aclMode() !== "off";
  }

  isSessionAttached(
    space: string,
    sessionId: string,
    connectionId: string,
  ): boolean {
    return this.#sessions.get(space, sessionId)?.ownerConnectionId ===
      connectionId;
  }

  disconnect(connection: Connection): void {
    this.#connections.delete(connection.id);
    // A refusal recorded on the closing connection waits on for another
    // connection serving its principal.
    this.#admissionWaiters.hold(connection.id);
    this.reapAdmissionWaits();
    if (this.#connections.size === 0) {
      this.#cancelScheduledRefresh();
    }
  }

  /** Forgets every refusal of `principal` on `connectionId`. */
  forgetAdmissionWaits(connectionId: string, principal: string): void {
    this.#admissionWaiters.removePrincipal(connectionId, principal);
    this.reapAdmissionWaits();
  }

  /**
   * Drops the held refusals of each principal no connection serves any
   * longer. Runs wherever a connection stops serving a principal: a
   * disconnect, a session's close or revocation, and a `connection.release`.
   * A lease that runs out stops serving without an event of its own, so a
   * principal served only by an expired lease keeps its held refusals until
   * the next of those, and is told nothing meanwhile (`#connectionsServing()`).
   */
  reapAdmissionWaits(): void {
    for (const principal of this.#admissionWaiters.heldPrincipals()) {
      if (this.#connectionsServing(principal).length === 0) {
        this.#admissionWaiters.releaseHeld(principal);
      }
    }
  }

  /**
   * Detaches the session `ownerConnectionId` holds for its resume grace, or
   * removes a routed one at once. `closed` says the session's client closed
   * it, which ends its client demand now as well
   * (`SessionRegistry.close()`); without it the session stays demand for the
   * grace, as one whose connection dropped and may come back.
   */
  detachSession(
    space: string,
    sessionId: string,
    ownerConnectionId: string,
    { closed = false }: { closed?: boolean } = {},
  ): void {
    const session = this.#sessions.get(space, sessionId);
    if (
      session?.ownerConnectionId === ownerConnectionId &&
      session.routedAuthority !== undefined
    ) {
      // Mode A context loss revokes its sessions and frees retained resource
      // interests immediately. A fresh proof can reopen with a full restore.
      this.#sessions.remove(space, sessionId);
    } else if (closed) {
      this.#sessions.close(space, sessionId, ownerConnectionId);
    } else this.#sessions.detach(space, sessionId, ownerConnectionId);
    this.reapAdmissionWaits();
  }

  /**
   * Handles one presence request on behalf of `connection`, which has already
   * established that the request's session is open on it, and returns the
   * response to send. A refused request gets a `PresenceError`; a session
   * the connection no longer owns gets a `SessionRevokedError`.
   */
  receivePresence(
    message:
      | PresenceJoinRequest
      | PresencePublishRequest
      | PresenceLeaveRequest,
    connection: Connection,
  ): ResponseMessage<PresenceJoinResult | Record<PropertyKey, never>> {
    const { requestId, space, sessionId, room } = message;
    const refusal = this.#refuseImmediateRequest(space, sessionId, connection);
    if (refusal !== null) return respondTypedError(requestId, refusal);
    if (!isPresenceRoom(room)) {
      return respondTypedError(
        requestId,
        toError("PresenceError", "Presence room id is invalid"),
      );
    }
    try {
      switch (message.type) {
        case "presence.join":
          return {
            type: "response",
            requestId,
            ok: this.#presence.join({
              space,
              room,
              connectionId: connection.id,
              sessionId,
              principal: this.#sessions.get(space, sessionId)?.principal,
              send: (push) => connection.sendPresence(push),
            }),
          };
        case "presence.publish":
          this.#presence.publish({
            space,
            room,
            connectionId: connection.id,
            sessionId,
            revision: message.revision,
            name: message.name,
            facets: message.facets,
          });
          return { type: "response", requestId, ok: {} };
        case "presence.leave":
          this.#presence.leave(space, room, connection.id, sessionId);
          return { type: "response", requestId, ok: {} };
      }
    } catch (error) {
      if (error instanceof PresenceError) {
        return respondTypedError(
          requestId,
          toError(error.name, error.message),
        );
      }
      throw error;
    }
  }

  /**
   * Records one session report on behalf of `connection`, which has already
   * established that the request's session is open on it, and returns the
   * response to send (04-protocol.md §4.14). The report is counted, kept in
   * the log the health route reads, and written to the server's log as one
   * line; a session the connection no longer owns gets a
   * `SessionRevokedError`.
   */
  receiveSessionReport(
    message: SessionReportRequest,
    connection: Connection,
  ): ResponseMessage<Record<PropertyKey, never>> {
    const { requestId, space, sessionId, report } = message;
    const refusal = this.#refuseImmediateRequest(space, sessionId, connection);
    if (refusal !== null) return respondTypedError(requestId, refusal);
    const principal = this.#sessions.get(space, sessionId)?.principal;
    this.#sessionReports.record({
      space,
      session: sessionId,
      ...(principal === undefined || principal === ANYONE_USER
        ? {}
        : { principal }),
      report,
    });
    const document = `${report.document.scopeKey} ${report.document.id}`;
    if (report.event === "trip") {
      echoBreakerReportCount.add(1, { "space.did": space, event: "trip" });
      console.warn(
        `[memory-echo-breaker] session ${sessionId} on ${space} is ` +
          `backing off action ${report.action}: it kept rewriting ` +
          `${document} against another writer`,
      );
    } else {
      echoBreakerReportCount.add(1, {
        "space.did": space,
        event: "clear",
        reason: report.reason,
      });
      console.info(
        `[memory-echo-breaker] session ${sessionId} on ${space} cleared ` +
          `action ${report.action} on ${document} (${report.reason}) after ` +
          `${report.trippedMs}ms and ${report.renewals} renewals`,
      );
    }
    return { type: "response", requestId, ok: {} };
  }

  /**
   * The error refusing a presence request or session report `connection`
   * makes on `sessionId`, or `null` to handle it: the session must still be
   * attached to the connection, and on a routed connection its routed
   * authority must still hold `READ` on the space.
   */
  #refuseImmediateRequest(
    space: string,
    sessionId: string,
    connection: Connection,
  ): V2Error | null {
    if (!this.isSessionAttached(space, sessionId, connection.id)) {
      return toError("SessionRevokedError", "Session is not attached");
    }
    if (!connection.routed) return null;
    const engine = this.#resolvedEngines.get(space);
    const session = this.#sessions.get(space, sessionId);
    return engine === undefined || session === null
      ? toError("SessionRevokedError", "Routed memory authority ended")
      : this.#authorizeCurrentSessionWithEngine(
        engine,
        space,
        sessionId,
        session,
        "READ",
      );
  }

  /** Ends every presence membership the connection holds. */
  endPresenceForConnection(connectionId: string): void {
    this.#presence.leaveConnection(connectionId);
  }

  /** Ends every presence membership the connection joined through the session. */
  endPresenceForSession(
    space: string,
    sessionId: string,
    connectionId: string,
  ): void {
    this.#presence.leaveSession(space, sessionId, connectionId);
  }

  /** How many memberships a presence room holds; `0` when nobody is in it. */
  presenceMemberCount(space: string, room: string): number {
    return this.#presence.memberCount(space, room);
  }

  /**
   * Marks a session so its next evaluation runs the full path instead of
   * an incremental refresh — the recovery for incremental tracking state
   * a failed pass may have partially advanced.
   */
  markSessionForFullResync(space: string, sessionId: string): void {
    const session = this.#sessions.get(space, sessionId);
    if (session !== null) {
      session.forceFullResync = "failed-pass";
    }
  }

  /**
   * Closes this server's connections and engines, after which its store is the
   * caller's to remove. This waits for running `pattern.lifecycle` and `served`
   * requests, but for no frame still being handled, whose connection may have
   * closed before this was called. A frame that goes on to need an engine is
   * answered with an error.
   */
  async close(): Promise<void> {
    // Withdraw this server's health-route providers so a closed server is
    // neither reported nor kept alive by the route; synchronous, ahead of
    // the first await, so an un-awaited close still withdraws them at once.
    withdrawProvider(
      pushPriorityStatsProviders,
      this.#pushPriorityStatsProvider,
    );
    withdrawProvider(
      documentCachesDiagnosticsProviders,
      this.#documentCachesDiagnosticsProvider,
    );
    withdrawProvider(commitRatesProviders, this.#commitRatesProvider);
    withdrawProvider(currencyDeliveryProviders, this.#currencyDeliveryProvider);
    withdrawProvider(sessionReportsProviders, this.#sessionReportsProvider);
    withdrawProvider(
      documentInterestsProviders,
      this.#documentInterestsProvider,
    );
    this.#cancelScheduledRefresh();
    for (const connection of [...this.#connections.values()]) {
      connection.close();
    }
    // A verb still running writes through the engines closed below.
    await Promise.all(this.#lifecycleRuns);
    await this.#currencyAdvancesSettled();
    await this.#refreshing;
    await this.#drainSpacePublicationLocks();
    this.#closed = true;
    for (const engine of this.#engines.values()) {
      Engine.close(await engine);
    }
    this.#engines.clear();
    this.#resolvedEngines.clear();
    this.#connections.clear();
    this.#readPool.close();
  }

  /**
   * Drains per-space publication turns and any in-flight or scheduled
   * subscription refresh, returning when the server has no pending work.
   * Tests use this to prevent the module-level singleton's work from
   * leaking across Deno test boundaries.
   *
   * Callers stop submitting work before awaiting this method. A sustained
   * stream of new work can extend the drain indefinitely.
   *
   * `flushSessions()` (called with no `spaces` argument) cancels any
   * pending timer, runs the refresh loop to completion, and intentionally
   * does not reschedule, so a single call is sufficient.
   *
   * A `pattern.lifecycle` verb still running is not waited for, though its
   * frame counts as handled: the serving loop settles a wave by awaiting
   * this method, and a verb waits for its wave to commit. `close()` waits for
   * the verbs.
   */
  async idle(): Promise<void> {
    // A host hands frames over without waiting for them, so the frames in
    // flight on every connection are handled before anything else counts.
    await Promise.all(
      [...this.#connections.values()].map((connection) =>
        connection.whenReceivesSettled()
      ),
    );
    await this.#drainSpacePublicationLocks();
    await this.#currencyAdvancesSettled();
    // Dirty spaces with no timer armed are manual mode's held fan-out.
    // idle() is an explicit synchronization point exactly like
    // flushSessions(), so it drains them rather than returning with
    // pending work — "manual" gates the TIMER, not the explicit calls.
    if (
      this.#refreshTurn !== null || this.#refreshing !== null ||
      this.#dirtySpaces.size > 0
    ) {
      await this.flushSessions();
    }
  }

  /**
   * Executes an authenticated invitation operation, and publishes what it
   * committed as any commit is published: a redemption's ACL grant, and the
   * move of the ledger's revision document (`SPACE_INVITES_REVISION_DOC_ID`).
   */
  async invite(request: InviteRequest): Promise<InviteResult["result"]> {
    // A retired space key is no principal (`#retiredKeyRefusal`), so it
    // neither issues nor redeems an invitation. Asked before the space's
    // publication lock, which another server's answer would hold.
    const retired = await this.spaceKeyRetired(request.principal);
    return await this.#withSpacePublicationLock(request.space, async () => {
      if (!(await this.#spaceStoreExists(request.space)) || retired) {
        throw new SpaceInviteError(
          request.operation === "redeem" || request.operation === "preview"
            ? "invite-unavailable"
            : "not-owner",
        );
      }
      const engine = await this.#openEngine(request.space);
      const outcome = applyInvite(engine, {
        ...request,
        implicitOwner: this.#isServicePrincipal(request.principal),
      });
      const { commit, revision } = outcome;
      if (commit !== undefined) {
        this.#invalidateAclCapabilities(request.space);
        // A redemption's grant takes `OWNER` from no one, so it leaves no
        // invitation for a retirement to find.
        this.#accessListChanged(engine, request.space);
        this.markSpaceDirty(request.space, [
          toDirtyKey(aclDocId(request.space)),
        ]);
        this.#notifyCommitAdmitted({
          space: request.space,
          seq: commit.seq,
          class: "system",
          sessionId: "invite-service",
          writes: [{ id: aclDocId(request.space), scopeKey: "space" }],
        });
      }
      // Published before a refusal is thrown, since a refused redemption can
      // have retired an invitation.
      if (revision !== undefined) {
        this.markSpaceDirty(request.space, [
          toDirtyKey(SPACE_INVITES_REVISION_DOC_ID),
        ]);
        this.#notifyCommitAdmitted({
          space: request.space,
          seq: revision.seq,
          class: "system",
          sessionId: "invite-service",
          writes: [{ id: SPACE_INVITES_REVISION_DOC_ID, scopeKey: "space" }],
        });
      }
      if ("failure" in outcome) throw new SpaceInviteError(outcome.failure);
      return outcome.result;
    });
  }

  /**
   * Flushes a space's WAL before a separate durable store records completion.
   * Refuses a missing store without creating one. Throws when a reader
   * prevents the full checkpoint.
   */
  async flushSpace(space: string): Promise<void> {
    await this.#withSpacePublicationLock(space, async () => {
      if (!(await this.#spaceStoreExists(space))) {
        throw new Error("Cannot flush an unavailable space");
      }
      const engine = await this.#openEngine(space);
      if (Engine.serverSeq(engine) === 0) {
        throw new Error("Cannot flush a space without history");
      }
      const checkpoint = engine.prepare("PRAGMA wal_checkpoint(FULL)").get() as
        | { busy: number }
        | undefined;
      if (checkpoint?.busy !== 0) {
        throw new Error("Space durability checkpoint could not complete");
      }
    });
  }

  async readDocument(
    space: string,
    id: string,
  ): Promise<EntityDocument | null> {
    const engine = await this.#openEngine(space);
    return Engine.read(engine, { id });
  }

  async writeDocument(
    space: string,
    id: string,
    value: EntityDocument["value"],
  ): Promise<Engine.AppliedCommit> {
    return await this.#withSpacePublicationLock(space, async () => {
      const engine = await this.#openEngine(space);
      // Only a session's commit, by the space's sole member, deletes a
      // space, so no direct write writes a deletion tombstone, in any mode
      // (INV-15).
      if (
        id === aclDocId(space) && isFabricPlainObject(value) &&
        Object.hasOwn(value, "deleted")
      ) {
        throw new Engine.ProtocolError(
          "direct writes may not delete a space",
        );
      }
      // The invitation service moves its revision document in the
      // transaction that changes its ledger, and a direct write would say the
      // ledger moved when it had not, which the store refuses of any commit
      // but a system one (`refuseInviteRevisionWritesOutsideTheService`).
      if (id === SPACE_INVITES_REVISION_DOC_ID) {
        throw new Engine.ProtocolError(
          "direct writes may not move the invitation service's revision document",
        );
      }
      if (this.#aclMode() !== "off") {
        if (id === aclDocId(space)) {
          throw new Engine.ProtocolError(
            "direct writes may not mutate the ACL document",
          );
        }
        const aclState = this.#aclState(engine, space);
        if (aclState.kind === "invalid") {
          throw new Engine.ProtocolError(
            `space ${space} has invalid ACL state`,
          );
        }
        if (
          aclState.kind === "missing" &&
          Engine.serverSeq(engine) === 0
        ) {
          throw new Engine.ProtocolError(
            `space ${space} requires an ACL genesis commit before direct writes`,
          );
        }
      }
      const commit = Engine.applyCommit(engine, {
        sessionId: this.#directSessionId,
        space,
        commit: {
          localSeq: ++this.#directLocalSeq,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id,
            value: { value },
          }],
        },
        // The memory server's own direct-write path: `system` class
        // (protocol.md §1's third row — the memory server itself as producer).
        commitClass: "system",
      });
      // An elided direct write changed nothing, and unlike a session
      // transact it owes no catch-up marker — skip the flush entirely.
      if (commit.revisions.length > 0) {
        this.markSpaceDirty(space, [toDirtyKey(id)]);
      }
      // The feed carries system commits too (the loop classifies by class;
      // a system write is ordinary non-authored input — it does not trigger
      // plane (b)'s AUTHORED activation rule, which the host enforces).
      // Notified even when every op elided: the commit was RECORDED (the
      // space log advanced), and the feed carries admitted commits, not
      // novelty — the elision only suppresses the watcher fan-out above.
      this.#notifyCommitAdmitted({
        space,
        seq: commit.seq,
        class: "system",
        sessionId: this.#directSessionId,
        writes: [{ id, scopeKey: "space" }],
      });
      return commit;
    });
  }

  /**
   * Read a cell-derived database on a pooled read-only connection — unattached,
   * like injected on-disk sources. (Writes still ATTACH to the engine connection
   * in `#attachCommitSqliteDbs` for commit atomicity.)
   *
   * A cell-db file is created lazily by the first WRITE (its ATTACH), and that
   * write's `ensureTables` creates the declared tables. So a read can find:
   *   - no file yet (never written) → no rows;
   *   - a file without the queried table (e.g. a newly-declared table not yet
   *     created by a write) → no rows.
   * Both map to an empty result, preserving the previous "read a fresh cell-db
   * returns []" contract without the read needing to create anything.
   */
  async #readCellDb(
    space: string,
    db: SqliteDbRef,
    sql: string,
    params: SqliteParamsWire | undefined,
    scopeKey: string,
    wantColumns: boolean,
  ): Promise<{ rows: SqliteNativeRow[]; columns?: SqliteResultColumn[] }> {
    // Apply the statement guard BEFORE the file-existence short-circuit, so a
    // rejected statement (non-SELECT, core-table/qualified ref, ATTACH/PRAGMA,
    // multi-statement) is refused even against a never-written cell-db rather
    // than silently returning [].
    assertReadOnly(sql);
    const engine = await this.#openEngine(space, "sqlite-read");
    const path = this.#cellDbPath(engine, space, db.id, scopeKey);
    // A never-written cell-db has no file yet (its schema is created on the
    // first write, via the attach path). Treat a missing file as an empty
    // result — but ONLY a genuinely-absent file: any other stat failure
    // (permissions, I/O) is a real error and must surface, not masquerade as [].
    try {
      Deno.statSync(path);
    } catch (error) {
      if (error instanceof Deno.errors.NotFound) return { rows: [] };
      throw error;
    }
    try {
      return wantColumns
        ? this.#readPool.queryWithOrigins(path, sql, params)
        : { rows: this.#readPool.query(path, sql, params) };
    } catch (error) {
      // The file exists (written at least once, so ensureTables created every
      // table declared at that write). A "no such table" therefore means either:
      //   - a DECLARED table not yet materialized (the schema evolved since the
      //     last write; the next write creates it) → behaves like a fresh,
      //     empty table → [].
      //   - an UNDECLARED table (a typo or otherwise undeclared name) → a real
      //     mistake → rethrow.
      // Scoping to the declared schema preserves create-on-read semantics
      // without masking genuine query/schema errors as empty results.
      // SQLite identifiers are case-insensitive (ASCII), so match the missing
      // name against the declared keys case-insensitively — otherwise a table
      // declared `Notes` but queried `notes` would rethrow before its first
      // write yet succeed after (SQLite case-folds), flipping the contract.
      const missing = missingTableName(error);
      if (missing !== undefined && isDeclaredTable(db.tables, missing)) {
        return { rows: [] };
      }
      throw error;
    }
  }

  /**
   * Register an injected on-disk SQLite source (Phase 7, read-only v1) for
   * `(space, id)`. After this, `sqliteQuery` reads the canonical `path` on the
   * read pool (read-only) for that `(space, id)` instead of the cell-derived db.
   * The descriptor is server-side state — never the cell value.
   *
   * The path is validated here because it arrives over the wire (untrusted): it
   * must be absolute and must exist, and is `realpath`-canonicalized and then
   * rejected if it resolves INSIDE the engine's store directory OR names an
   * internal cell-db file — otherwise a caller could point a handle at another
   * space's (or a cell-derived) `.sqlite` file and read it cross-tenant.
   * (Confining injected sources to an operator allowlist, and gating the verb to
   * an operator capability, awaits CFC labels — 08-open-questions Q18. It needs
   * OWNER on the space where ACLs are on, and any session where they are off.
   * Mode A also admits only service DIDs, since any client there can create and
   * own a space; see `sqliteRegisterDiskSource`.)
   */
  async registerDiskSource(
    space: string,
    id: string,
    path: string,
    beforeRegister?: (engine: Engine.Engine) => void,
  ): Promise<void> {
    if (!Path.isAbsolute(path)) {
      throw new Engine.ProtocolError(
        `disk source path must be absolute: ${path}`,
      );
    }
    let canonical: string;
    try {
      canonical = await Deno.realPath(path);
    } catch {
      throw new Engine.ProtocolError(`disk source path not found: ${path}`);
    }
    const engine = await this.#openEngine(space);
    if (engine.url.protocol === "file:") {
      // Canonicalize the store dir too (not just the source path): `canonical`
      // is realpath-resolved, so comparing it against a NON-canonical storeDir
      // lets a symlinked store dir produce a `..`-prefixed relative path for a
      // file that actually lives in the store — defeating the jail. With both
      // sides canonical, containment also covers the `<space>.sqlite` store
      // files (not just `cell-*`). The directory exists, since opening the
      // engine created it, and a failure to resolve it refuses the source
      // rather than comparing against a path that may not be canonical.
      const storeDir = await Deno.realPath(
        Path.dirname(Path.fromFileUrl(engine.url)),
      );
      const rel = Path.relative(storeDir, canonical);
      const insideStore = rel === "" ||
        (!rel.startsWith("..") && !Path.isAbsolute(rel));
      if (insideStore) {
        throw new Engine.ProtocolError(
          "disk source path may not resolve inside the store directory",
        );
      }
    }
    // Internal cell-db files (`cell-<tag>.sqlite` beside a file store's space db;
    // `cf-cell-<tag>.sqlite` under TMPDIR for a memory store — see #cellDbPath)
    // are never valid injected sources. Reject by name so a memory store (which
    // has no on-disk store directory to jail against) can't be pointed at another
    // space's cell-db sitting in TMPDIR.
    if (/^(?:cf-)?cell-[^/]*\.sqlite$/i.test(Path.basename(canonical))) {
      throw new Engine.ProtocolError(
        "disk source path may not be an internal cell-db file",
      );
    }
    // The RPC path uses this synchronous hook to re-authorize beside the
    // registry mutation after the filesystem awaits above. Direct internal
    // callers do not need to provide it.
    beforeRegister?.(engine);
    this.#diskSources.register(space, id, { path: canonical });
  }

  /**
   * Attach the cell-db(s) referenced by a commit's `sqlite` ops and create their
   * tables, returning a dbId→alias map for `Engine.applyCommit`. Must run BEFORE
   * applyCommit (ATTACH can't run in a transaction); the caller detaches after.
   * Enforces ≤1 cell-db per commit so unqualified names stay unambiguous
   * (decision 1.3.A in plans/atomic-writes.md).
   *
   * The transact-path entry: the db file's scope key resolves from the
   * COMMITTING SESSION (the client-commit identity model, protocol.md §1).
   * The wave path enters through {@link attachWaveCommitSqliteDbs}, whose
   * keys were resolved per RUN by the wave accumulator — the shared core
   * below carries every validation either way.
   */
  #attachCommitSqliteDbs(
    engine: Engine.Engine,
    space: string,
    operations: readonly Operation[],
    scopeContext: { principal?: string; sessionId: string },
  ): Map<string, string> {
    return this.#attachSqliteDbsWithScopeKeys(
      engine,
      space,
      operations,
      (op) =>
        Engine.resolveScopeKey(op.db.scope, {
          principal: scopeContext.principal,
          sessionId: scopeContext.sessionId,
        }),
    );
  }

  /**
   * The wave-path entry (server-execution v2 stage G, discharging the
   * stage-D sqlite bound at engine-wave-sink.ts): attach the cell-db(s)
   * a WAVE batch's folded `sqlite` ops target, keyed by the scope keys
   * the wave accumulator resolved per RUN (M1 — the run's identity, not
   * any committing session's; the wave envelope has no session to
   * resolve scoped files from). Same validations, caps, and ≤1-db rule
   * as the transact path — one core, two identity sources. The caller
   * MUST invoke `detach` after its (synchronous) apply, before any
   * await: the engine connection is shared per space, and a held
   * attachment across an await breaks the ≤1-attached invariant
   * unqualified-name resolution relies on.
   */
  attachWaveCommitSqliteDbs(
    engine: Engine.Engine,
    space: string,
    operations: readonly Operation[],
    scopeKeyByOpIndex: ReadonlyMap<number, string>,
  ): { attachments: Map<string, string>; detach: () => void } {
    const attachments = this.#attachSqliteDbsWithScopeKeys(
      engine,
      space,
      operations,
      (op, opIndex) => {
        const key = scopeKeyByOpIndex.get(opIndex);
        if (key === undefined) {
          throw new Engine.ProtocolError(
            `wave sqlite op ${opIndex} (db ${op.db.id}) carries no ` +
              "resolved scope key: the wave accumulator resolves every " +
              "sqlite op's db scope against its run's identity " +
              "(serving-loop.md §3d; scopes.md §5)",
          );
        }
        return key;
      },
    );
    return {
      attachments,
      detach: () => {
        for (const alias of attachments.values()) {
          detachDatabase(engine.database, alias);
        }
      },
    };
  }

  #attachSqliteDbsWithScopeKeys(
    engine: Engine.Engine,
    space: string,
    operations: readonly Operation[],
    scopeKeyForOp: (
      op: Extract<Operation, { op: "sqlite" }>,
      opIndex: number,
    ) => string,
  ): Map<string, string> {
    const map = new Map<string, string>();
    const tablesById = new Map<string, Record<string, unknown> | undefined>();
    // The db's scope qualifies its on-disk file the same way the read path does
    // (so a write and a read of a user/session-scoped db hit the same file).
    const scopeKeyById = new Map<string, string>();
    for (const [opIndex, op] of operations.entries()) {
      if (op.op !== "sqlite") continue;
      const id = op.db.id;
      // Resource caps for the WRITE path. `sqlite.query` enforces these at parse
      // time, but a folded `sqlite` op rides `transact` (whose commit is parsed
      // loosely), so cap it here — before the guard tokenizes the statement and
      // before ensureTables builds DDL — to bound CPU/DDL work on the shared,
      // single-threaded per-space engine connection.
      if (typeof op.sql === "string" && op.sql.length > MAX_SQLITE_SQL_LENGTH) {
        throw new Engine.ProtocolError(
          "sqlite statement exceeds the maximum length",
        );
      }
      if (
        op.db.tables &&
        Object.keys(op.db.tables).length > MAX_SQLITE_TABLES
      ) {
        throw new Engine.ProtocolError("sqlite db declares too many tables");
      }
      // Phase 7: injected on-disk sources are read-only in v1 — a folded write to
      // one is rejected before it can join the commit (Q13/Q14).
      if (this.#diskSources.has(space, id)) {
        throw new Engine.ProtocolError(
          "injected on-disk SQLite sources are read-only in v1 (db.exec rejected)",
        );
      }
      // Validate the declared scope on the WRITE path too. `sqlite.query`
      // validates scope at parse time, but a folded op rides the loosely-parsed
      // `transact` commit — an invalid value must fail loudly here, not silently
      // degrade to space scoping (which would mis-place the file).
      if (
        op.db.scope !== undefined && op.db.scope !== "space" &&
        op.db.scope !== "user" && op.db.scope !== "session"
      ) {
        throw new Engine.ProtocolError("sqlite op declares an invalid scope");
      }
      const scopeKey = scopeKeyForOp(op, opIndex);
      if (map.has(id)) {
        // Same db id appears twice in one commit: it must resolve to the same
        // scoped file. A differing scope key would mean the second op silently
        // writes into the first op's (different user/session) file — reject it.
        if (scopeKeyById.get(id) !== scopeKey) {
          throw new Engine.ProtocolError(
            "conflicting scope for the same sqlite database in one commit",
          );
        }
        continue;
      }
      if (map.size >= 1) {
        throw new Engine.ProtocolError(
          "a commit may write to at most one sqlite database",
        );
      }
      map.set(id, aliasForDbId(id));
      tablesById.set(id, op.db.tables);
      scopeKeyById.set(id, scopeKey);
    }
    // Attach + create tables. If `ensureTables` throws (e.g. a malformed/hostile
    // `db.tables` payload — DDL validation rejects it), DETACH everything
    // attached so far before rethrowing. This helper runs BEFORE the caller's
    // attach→commit→detach try/finally, and the engine connection is reused per
    // space, so a leaked attachment would make later writes/queries for the same
    // alias fail ("already in use") and corrupt unqualified name resolution.
    const attached: string[] = [];
    try {
      for (const [id, alias] of map) {
        const scopeKey = scopeKeyById.get(id) ?? "space";
        attachDatabase(
          engine.database,
          alias,
          this.#cellDbPath(engine, space, id, scopeKey),
        );
        attached.push(alias);
        const tables = tablesById.get(id);
        if (tables) {
          // Run ensureTables only the first time this (space, id, scope, schema)
          // is seen; record AFTER it succeeds so a throw re-ensures next time.
          // The scope key is part of the identity: a user/session-scoped db has
          // a distinct file per principal/session, so each needs its own DDL run
          // even though (space, id, schema) match.
          const key = `${space}\0${id}\0${scopeKey}\0${JSON.stringify(tables)}`;
          if (this.#ensuredSchemas.get(key) === undefined) {
            ensureTables(
              engine.database,
              tables as Record<string, TableSchema>,
              alias,
            );
            this.#ensuredSchemas.put(key, true);
          }
        }
      }
    } catch (error) {
      for (const alias of attached) {
        try {
          detachDatabase(engine.database, alias);
        } catch { /* best-effort cleanup on the error path */ }
      }
      throw error;
    }
    return map;
  }

  /** Path for a cell-derived db file. Sibling of the space db for file stores;
   *  a deterministic temp file for in-memory stores (so it survives the
   *  connection, unlike an `:memory:` attach). The space + id are hashed into
   *  the filename, with a hash that two pairs can share
   *  (`cellDatabaseFileName()` says how).
   *
   *  `scopeKey` is the resolved scope key (`Engine.resolveScopeKey`): `space`
   *  for the default scope (left out of the name, so existing space-scoped files
   *  keep their path — no migration), or `user:<did>` / `session:<did>:<sid>`
   *  for a scoped db, hashed in so each user/session gets its own file. */
  #cellDbPath(
    engine: Engine.Engine,
    space: string,
    id: string,
    scopeKey: string = "space",
  ): string {
    const name = cellDatabaseFileName(space, id, scopeKey);
    if (engine.url.protocol === "file:") {
      const dir = Path.dirname(Path.fromFileUrl(engine.url));
      return Path.join(dir, name);
    }
    return Path.join(Deno.env.get("TMPDIR") ?? "/tmp", `cf-${name}`);
  }

  /**
   * Deliver one durable outbox append row to its target space
   * (server-execution v2 stage G; serving-loop.md §5 FP1, protocol.md
   * §2's server-produced authored row, §2b): an authored-class commit
   * under the DELEGATED admission row — the carried acting identity +
   * `capabilityRef` ride the commit metadata and the engine's delegated
   * admission validates completeness. The entry's `firedAt` derives
   * from that SAME carriage the admission validates (events.md §2: the
   * event runs as the session it originated from; deriving it from the
   * delivering envelope would be the silent-empty-instance trap), so a
   * carriage/stamp mismatch is structurally impossible here. The
   * commit's ENVELOPE session is the delivering SpaceServer's service
   * identity (LT5) — admissibility comes from the carriage, never the
   * envelope.
   *
   * Dedupe at the eventId horizon (events.md §4, the spec model's
   * `admitDelegatedAppend`): a duplicate whose eventId already exists
   * ABOVE the stream's `eventWatermark` is acked WITHOUT a commit (the
   * admission-uniqueness CAS); an at-or-below duplicate ADMITS as a new
   * entry and is skipped at processing time — admission must not bless
   * a stronger, permanent dedupe than the contract. Entry `seq`s are
   * ENGINE-STAMPED at apply (Phase 3 — the stage-G obligation
   * discharged): the seq-less arm below covers only stage-G-era rows,
   * and it RETIRES as processing marks those entries consequenced —
   * never a stronger, permanent dedupe than events.md §4 permits.
   *
   * Deterministic admission rejections THROW `Engine.ProtocolError`
   * (LT4: the outbox does not retry those; Phase 3's source-side notice
   * is written BEFORE the row delete — OW14); the caller deletes the
   * row either way it returns.
   */
  async commitDelegatedAppend(entry: {
    targetSpace: string;

    /** The stream SIDECAR doc id (`streamEntriesDocId`). */
    targetStream: string;

    /** The stream link for the delivered entry's self-describing
     * `stream` field; stage-G-era rows fall back to a path-less link
     * at the sidecar id. */
    targetStreamLink?: StreamLinkRef;

    eventId: string;
    payload: unknown;
    actingPrincipal?: string;
    actingSession?: string;

    /** The OW15 sessionless-space-scope declaration (protocol.md §2's
     * Phase-3 floor carve-out): admits an ABSENT acting principal;
     * the entry stamps `firedAt = { session: "server" }`. */
    sessionlessSpaceScope?: boolean;

    capabilityRef: string;

    /** The delivering SpaceServer's service session — the commit's
     * envelope identity (LT5). */
    sessionId: string;

    /** From the delivering host's process-lifetime counter (the same
     * replay-keying discipline as the wave sink — engine-wave-sink.ts):
     * unique per (sessionId, localSeq) on the target engine. NOTE: a
     * RE-SENT row arrives under a FRESH localSeq (the outbox bumps the
     * shared counter per delivery attempt), so the engine's commit
     * replay check never dedupes re-sends — the eventId horizon below
     * is the one and only re-send dedupe. */
    localSeq: number;
  }): Promise<{ seq?: number; deduped: boolean }> {
    const engine = await this.#openEngine(entry.targetSpace);
    // Read-check-append runs synchronously from here (no await), so the
    // horizon check and the commit are atomic on the single-threaded
    // co-hosted engine: a duplicate is acked here, without a commit, and
    // the engine's event-append admission, which re-runs the same check
    // inside the apply transaction, never finds one.
    const doc = Engine.read(engine, { id: entry.targetStream });
    const value = (doc?.value ?? {}) as StreamEventsDocValue;
    const entries = Array.isArray(value.entries) ? value.entries : [];
    const horizon = typeof value.eventWatermark === "number"
      ? value.eventWatermark
      : 0;
    const duplicate = entries.some((existing) =>
      existing?.eventId === entry.eventId &&
      (typeof existing.seq === "number"
        ? existing.seq > horizon
        : existing.consequenced !== true)
    );
    if (duplicate) {
      return { deduped: true };
    }
    // The delivered entry's self-describing link MUST derive the target
    // sidecar (events.md §1 — one derivation; the engine's admission
    // re-checks the same binding). A row with NO link (stage-G era) is
    // REFUSED, not patched with a fabricated path-less link: the
    // fabricated link hashes to a DIFFERENT sidecar id, so the target's
    // drain would route the event to a stream nothing fired at —
    // deferred until dropped, handler never run. The deterministic
    // refusal takes the LT4 arm at the source: failure notice (warn log
    // for unsourced legacy rows), row retired.
    const stream: StreamLinkRef | undefined = entry.targetStreamLink;
    if (stream === undefined) {
      throw new Engine.ProtocolError(
        `delegated append ${entry.eventId} carries no target stream ` +
          "link — a legacy (stage-G era) outbox row cannot name the " +
          "stream its entry stands for; refused, never fabricated " +
          "(events.md §1)",
      );
    }
    if (streamEntriesDocId(stream) !== entry.targetStream) {
      throw new Engine.ProtocolError(
        `delegated append ${entry.eventId} carries a stream link that ` +
          `does not derive its target sidecar "${entry.targetStream}" ` +
          "(events.md §1's one derivation)",
      );
    }
    const streamEntry: StreamEventEntry = {
      eventId: entry.eventId,
      stream,
      payload: entry.payload as StreamEventEntry["payload"],
      // events.md §2: the inherited actor; a sessionless chain stamps
      // session "server". Derived from the SAME carriage the delegated
      // admission validates — the engine's stamp agrees by construction
      // (a mismatch would be refused, never corrected).
      firedAt: {
        ...(entry.actingPrincipal === undefined
          ? {}
          : { user: entry.actingPrincipal }),
        session: entry.actingSession ?? "server",
      },
    };
    const applied = Engine.applyCommit(engine, {
      sessionId: entry.sessionId,
      space: entry.targetSpace,
      commit: {
        localSeq: entry.localSeq,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "patch",
          id: entry.targetStream as never,
          patches: [{
            // The tail-relative merge op (v2.ts's PatchOp): concurrent
            // appends merge against durable state, and the array (and
            // path) create if absent — no whole-doc set, so the
            // engine's authored-shape guard (events.md §1) admits it.
            op: "append",
            path: "/value/entries",
            values: [streamEntry as never],
          }],
        }],
        eventAppends: [{ id: entry.targetStream, eventId: entry.eventId }],
      },
      commitClass: "authored",
      delegated: {
        // OW15: the acting principal passes through as carried —
        // ABSENT for a declared sessionless-space-scope chain (the
        // engine's floor carve-out admits it; the old `?? ""` mapping
        // deterministically destroyed such entries at delivery).
        actingPrincipal: entry.actingPrincipal ?? "",
        ...(entry.actingSession === undefined
          ? {}
          : { actingSession: entry.actingSession }),
        ...(entry.sessionlessSpaceScope === true
          ? { sessionlessSpaceScope: true }
          : {}),
        capabilityRef: entry.capabilityRef,
      },
    });
    // The delivered append is an ordinary authored admission for every
    // observer: push dirtiness (M4 instance keys — the stream doc is
    // space-scoped) and the plane-(b) hook fire exactly as a transact
    // would have fired them.
    const streamDirtyKey = toDirtyKey(entry.targetStream);
    this.markSpaceDirty(entry.targetSpace, [streamDirtyKey], {
      sessionId: entry.sessionId,
      seq: applied.seq,
      // One patch-produced head (CT-1965): classified exactly as the
      // transact path classifies this commit's op — a patch append since
      // Phase 3 (concurrent deliveries merge against durable state), so
      // the head rides flush frames as a full post-apply document, which
      // no observer could extrapolate from its own writes.
      ops: new Map([[streamDirtyKey, "patch"]]),
    });
    this.#notifyCommitAdmitted({
      space: entry.targetSpace,
      seq: applied.seq,
      class: "authored",
      sessionId: entry.sessionId,
      writes: [{ id: entry.targetStream, scopeKey: "space" }],
      eventAppends: [{
        id: entry.targetStream,
        scopeKey: "space",
        eventId: entry.eventId,
      }],
    });
    return { seq: applied.seq, deduped: false };
  }

  /**
   * Decides `request`, a served run's change to an access list, as
   * {@link commitServedAclChange} would against the store as it stands, and
   * commits nothing. The serving loop asks this when the run seals, so that a
   * refusal fails that run alone, before anything of it reaches the wave.
   */
  async checkServedAclChange(
    request: ServedAclChange,
  ): Promise<ServedAclChangeVerdict> {
    const engine = await this.#openEngine(request.space);
    const sourceEngine = await this.#openEngine(request.sourceEvent.space);
    const prepared = this.#prepareServedAclChange(
      engine,
      sourceEngine,
      request,
      0,
    );
    return "refused" in prepared ? prepared : { admitted: true };
  }

  /**
   * Commits `request`, a served run's change to an access list, as one
   * authored commit holding a single whole-document `set` of the list, under
   * the run's delegated carriage (protocol.md §2's delegated row), with the
   * delegating SpaceServer's session `sessionId` as its envelope (LT5) and
   * `localSeq` from that host's process-lifetime counter, as for
   * {@link commitDelegatedAppend}. A change that leaves the list as it is
   * commits nothing.
   *
   * The change is admitted as a session's transact is, with the carried actor
   * as the principal: INV-12's shape and the genesis rule
   * ({@link #validateAclCommit}), then the capability check
   * ({@link #authorizeCommitWithEngine}), on the same mode dial. The actor is
   * never the space, so a space with no list refuses. The grant is resolved
   * too: `capabilityRef` must name the entry the run delivers, and that entry
   * must have been fired by the carried actor. The list is read, changed and
   * written in one immediate transaction, as an invitation's grant is, so a
   * write to the store through another connection either precedes the read
   * or waits for the commit; the whole-document `set` never writes over
   * one. On admission the commit is published as a transact writing the
   * list is.
   */
  async commitServedAclChange(
    request: ServedAclChange & { sessionId: string; localSeq: number },
  ): Promise<ServedAclChangeVerdict> {
    return await this.#withSpacePublicationLock(request.space, async () => {
      const engine = await this.#openEngine(request.space);
      const sourceEngine = await this.#openEngine(request.sourceEvent.space);
      const outcome = Engine.runAtomicCommit(
        engine,
        (
          apply,
        ):
          | { refused: string; deleted?: true }
          | {
            applied?: Engine.AppliedCommit;
            retired?: Engine.AppliedCommit;
          } => {
          const prepared = this.#prepareServedAclChange(
            engine,
            sourceEngine,
            request,
            request.localSeq,
          );
          if ("refused" in prepared) return prepared;
          if (prepared.commit === undefined) return {};
          const applied = apply({
            sessionId: request.sessionId,
            space: request.space,
            commit: prepared.commit,
            commitClass: "authored",
            delegated: {
              actingPrincipal: request.actingPrincipal,
              ...(request.actingSession === undefined
                ? {}
                : { actingSession: request.actingSession }),
              capabilityRef: request.capabilityRef,
            },
          });
          // With the list, in the one transaction.
          const retired = retireUnownedInvitesWith(
            engine,
            apply,
            request.space,
            Date.now(),
          );
          return { applied, ...(retired === undefined ? {} : { retired }) };
        },
      );
      if ("refused" in outcome) return outcome;
      if (outcome.applied === undefined) return { admitted: true };
      const applied = outcome.applied;
      const aclId = aclDocId(request.space);
      this.#invalidateAclCapabilities(request.space);
      this.#accessListChanged(engine, request.space);
      this.#publishRetirement(request.space, outcome.retired);
      this.markSpaceDirty(request.space, [toDirtyKey(aclId)]);
      this.#notifyCommitAdmitted({
        space: request.space,
        seq: applied.seq,
        class: "authored",
        sessionId: request.sessionId,
        writes: [{ id: aclId, scopeKey: "space" }],
      });
      return { admitted: true, seq: applied.seq };
    });
  }

  /**
   * Helper for {@link checkServedAclChange} and {@link commitServedAclChange},
   * which returns the commit `request` makes against `engine`, the store of
   * `request.space`, numbered `localSeq`: `undefined` when the change leaves
   * the list as it is, or why it is refused. `sourceEngine` is the store of
   * the space whose stream holds the entry the run delivers.
   */
  #prepareServedAclChange(
    engine: Engine.Engine,
    sourceEngine: Engine.Engine,
    request: ServedAclChange,
    localSeq: number,
  ):
    | { refused: string; deleted?: true }
    | { commit: ClientCommit | undefined } {
    const { space, actingPrincipal, sourceEvent } = request;
    if (request.capabilityRef !== `event-consequence:${sourceEvent.eventId}`) {
      return {
        refused: `The grant ${request.capabilityRef} does not name the ` +
          `event ${sourceEvent.eventId} the run delivers.`,
      };
    }
    const sidecar = Engine.read(sourceEngine, { id: sourceEvent.sidecarId })
      ?.value as StreamEventsDocValue | undefined;
    const entry = (Array.isArray(sidecar?.entries) ? sidecar.entries : [])
      .find((candidate) => candidate?.eventId === sourceEvent.eventId);
    if (entry?.firedAt?.user !== actingPrincipal) {
      return {
        refused: `The event ${sourceEvent.eventId} was not fired by ` +
          `${actingPrincipal}, the actor the change is made as.`,
      };
    }
    const aclId = aclDocId(space);
    const stored = Engine.read(engine, { id: aclId });
    let next: ACL;
    try {
      next = request.change(stored?.value);
    } catch (error) {
      return {
        refused: describeFailure(error),
      };
    }
    if (stored !== null && valueEqual(stored.value as FabricValue, next)) {
      return { commit: undefined };
    }
    const commit: ClientCommit = {
      localSeq,
      reads: { confirmed: [], pending: [] },
      operations: [{
        op: "set",
        id: aclId,
        value: { ...(stored ?? {}), value: next } as EntityDocument,
      }],
    };
    const committer = { principal: actingPrincipal };
    const invalid = this.#validateAclCommit(engine, space, committer, commit) ??
      this.#authorizeCommitWithEngine(engine, space, actingPrincipal, commit);
    return invalid === null ? { commit } : {
      refused: invalid.message,
      ...(invalid.deleted === true ? { deleted: true as const } : {}),
    };
  }

  async sqliteQuery(
    message: SqliteQueryRequest,
  ): Promise<ResponseMessage<SqliteQueryWireResult>> {
    const queryParams = message.namedParams === undefined
      ? message.params
      : Object.fromEntries(message.namedParams);
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<never>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    if (
      message.reader !== undefined &&
      (session.principal === undefined ||
        !this.#isDelegatingPrincipal(session.principal))
    ) {
      return respondTypedError<never>(
        message.requestId,
        toError(
          "AuthorizationError",
          "SQLite reader carriage requires a delegating principal",
        ),
      );
    }
    const aclEngine = this.#aclMode() === "off"
      ? undefined
      : await this.#openEngine(message.space);
    {
      const deny = aclEngine === undefined
        ? await this.#offModeAuthorization()
        : this.#authorizeCurrentSessionWithEngine(
          aclEngine,
          message.space,
          message.sessionId,
          session,
          "READ",
        ) ?? (message.reader === undefined
          ? null
          : this.#authorizeMessageWithEngine(
            aclEngine,
            message.space,
            message.reader.principal,
            "READ",
          ));
      if (deny) {
        return respondTypedError<never>(message.requestId, deny);
      }
    }
    try {
      // All reads run unattached on a pooled read-only connection (no ATTACH,
      // real read-only, each file its own `main` namespace). The only
      // per-source difference is path resolution: an injected on-disk source's
      // registered path, else the cell-derived path (which the db's scope
      // qualifies using the carried reader, or the session principal / id
      // when no reader is carried).
      //
      // Capture per-column origin ONLY when the db declares per-column `ifc`
      // (Phase 2) or a per-row label rule (Phase 3 — rule inputs are located
      // by TRUE origin, never output name). Unlabeled dbs — the common case,
      // and all injected on-disk sources — pay nothing.
      const wantColumns = dbNeedsColumnProvenance(message.db.tables);
      // Bind @db/sqlite's column-origin symbols before a labeled read; fail
      // loudly if they can't be bound rather than mislabeling the result.
      if (wantColumns && !(await ensureColumnOriginAvailable())) {
        // The reason names a filesystem path, and this error reaches the query
        // caller, so it goes to the log and the caller gets the bare fact.
        console.warn(
          `[memory-sqlite] column-origin symbols could not be bound: ` +
            `${columnOriginUnavailableReason()}`,
        );
        throw new Error(
          "sqlite: CFC read labeling needs SQLite column-metadata FFI, but " +
            "@db/sqlite's column-origin symbols could not be bound",
        );
      }
      const disk = this.#diskSources.get(message.space, message.db.id);
      // A read past the slow-operation threshold is recorded with what its
      // caller is told: its rows, the error it failed with, or the refusal of
      // the access check that follows it.
      const readStartedAt = performance.now();
      const recordRead = (outcome: string, rows?: number) =>
        recordSlowQueryDuration("sqlite.query", message.space, readStartedAt, {
          db: message.db.id,
          outcome,
          ...(rows === undefined ? {} : { rows }),
        });
      let result: { rows: SqliteNativeRow[]; columns?: SqliteResultColumn[] };
      try {
        result = disk
          ? (wantColumns
            ? this.#readPool.queryWithOrigins(
              disk.path,
              message.sql,
              queryParams,
            )
            : {
              rows: this.#readPool.query(disk.path, message.sql, queryParams),
            })
          : await this.#readCellDb(
            message.space,
            message.db,
            message.sql,
            queryParams,
            Engine.resolveScopeKey(
              message.db.scope,
              message.reader ?? {
                principal: session.principal,
                sessionId: message.sessionId,
              },
            ),
            wantColumns,
          );
      } catch (error) {
        recordRead(error instanceof Error ? error.name : "SqliteError");
        throw error;
      }
      // SQLite reads necessarily await filesystem work. Re-check both the
      // session identity and its current ACL immediately before exposing the
      // rows, so a revoke during that I/O cannot leak a late result.
      if (aclEngine !== undefined) {
        const deny = this.#authorizeCurrentSessionWithEngine(
          aclEngine,
          message.space,
          message.sessionId,
          session,
          "READ",
        ) ?? (message.reader === undefined
          ? null
          : this.#authorizeMessageWithEngine(
            aclEngine,
            message.space,
            message.reader.principal,
            "READ",
          ));
        if (deny) {
          recordRead(deny.name);
          return respondTypedError<never>(message.requestId, deny);
        }
      }
      recordRead("ok", result.rows.length);
      return {
        type: "response",
        requestId: message.requestId,
        ok: {
          rows: result.rows.map(sqliteRowToWire),
          columns: result.columns,
        },
      };
    } catch (error) {
      return respondTypedError<SqliteQueryWireResult>(
        message.requestId,
        toError(
          error instanceof Error ? error.name : "SqliteError",
          describeFailure(error),
        ),
      );
    }
  }

  // No `sqliteExecute` handler: there is no standalone SQLite write RPC. Writes
  // arrive as a `sqlite` op inside a `transact` commit and are applied by the
  // engine atomically with the cell ops (#attachCommitSqliteDbs + applyCommit) —
  // which is also where an injected on-disk source's read-only rejection lives.
  // `runWrite` remains the engine helper used by that commit-fold path.

  /**
   * Register an injected on-disk SQLite source (Phase 7, read-only v1). `cf piece
   * link <piece> <field> sqlite:<absPath>` issues this so subsequent reads for the
   * handle id resolve against the on-disk file (attached read-only) instead of the
   * cell-derived db. The descriptor is server-side state — never the cell value.
   */
  async sqliteRegisterDiskSource(
    message: SqliteRegisterDiskSourceRequest,
  ): Promise<ResponseMessage<SqliteRegisterDiskSourceResult>> {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<SqliteRegisterDiskSourceResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    // Mode A: any client can create and own a space, so this operator
    // surface is open only to service DIDs, on any connection.
    if (
      this.options.requireExplicitAcl === true &&
      (session.principal === undefined ||
        !this.#isServicePrincipal(session.principal))
    ) {
      return respondTypedError<SqliteRegisterDiskSourceResult>(
        message.requestId,
        toError("AuthorizationError", "Routed memory request denied"),
      );
    }
    const aclEngine = this.#aclMode() === "off"
      ? undefined
      : await this.#openEngine(message.space);
    {
      // Maps a server filesystem path into the space — operator surface.
      const deny = aclEngine === undefined
        ? await this.#offModeAuthorization()
        : this.#authorizeCurrentSessionWithEngine(
          aclEngine,
          message.space,
          message.sessionId,
          session,
          "OWNER",
        );
      if (deny) {
        return respondTypedError<SqliteRegisterDiskSourceResult>(
          message.requestId,
          deny,
        );
      }
    }
    try {
      await this.registerDiskSource(
        message.space,
        message.id,
        message.path,
        aclEngine === undefined ? undefined : (resolvedEngine) => {
          const deny = this.#authorizeCurrentSessionWithEngine(
            resolvedEngine,
            message.space,
            message.sessionId,
            session,
            "OWNER",
          );
          if (deny) {
            throw Object.assign(new Error(deny.message), { name: deny.name });
          }
        },
      );
    } catch (error) {
      return respondTypedError<SqliteRegisterDiskSourceResult>(
        message.requestId,
        toError(
          error instanceof Error ? error.name : "SqliteError",
          describeFailure(error),
        ),
      );
    }
    return {
      type: "response",
      requestId: message.requestId,
      ok: { registered: true },
    };
  }

  /**
   * Handles one `connection.auth` on behalf of `connection` and returns the
   * response to send. A request that verifies makes its issuer an
   * authenticated principal of the connection.
   */
  async authenticateConnection(
    message: ConnectionAuthRequest,
    connection: Connection,
  ): Promise<ResponseMessage<ConnectionAuthResult>> {
    try {
      const authorize = this.options.authorizeConnection;
      if (authorize === undefined) {
        throw authorizationError(
          "memory connection.auth is not verified by this server",
        );
      }
      const { issuer, ...context } = connection.connectionAuthContext(message);
      const principal = await authorize(message, context);
      if (principal === undefined) {
        throw authorizationError(
          "memory connection.auth names no principal",
        );
      }
      // The lease is what the statement asks for, capped. Its `exp` was
      // verified to be a number by the authorizer; anything else takes the
      // cap.
      const asked = message.invocation?.exp;
      const leaseEnd = Math.min(
        typeof asked === "number" && Number.isFinite(asked)
          ? asked
          : Number.POSITIVE_INFINITY,
        this.nowSeconds() + MAX_CONNECTION_AUTH_LEASE_SECONDS,
      );
      connection.admitPrincipal(principal, issuer, context.challenge, leaseEnd);
      return {
        type: "response",
        requestId: message.requestId,
        ok: { principal, expiresAt: leaseEnd },
      };
    } catch (error) {
      const wireError = toError(
        "AuthorizationError",
        describeFailure(error),
      );
      if ((error as { retriable?: unknown }).retriable === true) {
        wireError.retriable = true;
      }
      return respondTypedError<ConnectionAuthResult>(
        message.requestId,
        wireError,
      );
    }
  }

  /**
   * Whether an open by `principal` is told what this server knows of the
   * space's key, admitted or refused: a service or delegating principal is,
   * since a server asking about the key opens the space as one.
   */
  #isToldOfSpaceKeys(principal: string | undefined): boolean {
    return principal !== undefined &&
      (this.#isServicePrincipal(principal) ||
        this.#isDelegatingPrincipal(principal));
  }

  /**
   * The principal `message` authenticates, for an open refused before its
   * authentication is judged, or `undefined` where it authenticates none. It
   * uses up no challenge.
   */
  async #openerOf(
    message: SessionOpenRequest,
    connection: Connection,
  ): Promise<string | undefined> {
    const named = message.principal;
    if (named !== undefined) {
      return connection.hasPrincipal(named) ? named : undefined;
    }
    try {
      return await this.options.authorizeSessionOpen(
        message,
        connection.sessionOpenAuthContext(message),
      );
    } catch {
      return undefined;
    }
  }

  /**
   * Opens a session or resumes one. `publish`, when given, receives the
   * response to a resume whose catch-up carries documents, in the step that
   * records them as delivered (`PublishFrame`).
   */
  async openSession(
    message: SessionOpenRequest,
    connection: Connection,
    publish?: PublishFrame<ResponseMessage<SessionOpenResult>>,
  ): Promise<ResponseMessage<SessionOpenResult>> {
    let opened: ReturnType<SessionRegistry["open"]> | undefined;
    let catchup: SessionEffectMessage | null = null;
    let completed = false;
    try {
      if (
        this.options.ownsSpace !== undefined &&
        !this.options.ownsSpace(message.space)
      ) {
        throw authorizationError("Routed memory request denied");
      }
      // A deleted space is refused before every other part of an open, in
      // every mode, an invitation it carries included (INV-15).
      const deleted = await this.deletedSpaceRefusal(message.space);
      if (deleted !== null) {
        // Any session still open on the space learns of the deletion too.
        this.noticeDeletedSpace(message.space);
        const told = this.#isToldOfSpaceKeys(
          await this.#openerOf(message, connection),
        );
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          told
            ? {
              ...deleted,
              spaceKey: this.#spaceKeyStanding(
                await this.#openEngine(message.space),
                message.space,
              ),
            }
            : deleted,
        );
      }
      // An open naming a principal rests on the connection's authentication
      // of it, and uses no challenge.
      const named = message.principal;
      if (named !== undefined && !connection.hasPrincipal(named)) {
        throw authorizationError(
          `memory session.open names ${named}, which this connection has ` +
            "not authenticated",
        );
      }
      const authContext = named === undefined
        ? connection.sessionOpenAuthContext(message)
        : undefined;
      // Refuse at session admission: reconnecting peers understand this verdict
      // as terminal for the session and discard its pending commits and watches.
      if (!connection.stableExpressionResultIds) {
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          {
            ...toError(
              "SessionRevokedError",
              "This runtime uses incompatible expression result identities. " +
                "Reload the browser tab or update the CLI checkout.",
            ),
            clientUpdateRequired: true,
          },
        );
      }
      const principal = authContext === undefined
        ? named
        : await this.options.authorizeSessionOpen(message, authContext);
      if (authContext !== undefined) {
        connection.consumeSessionOpenChallenge(authContext.challenge);
      }
      // A proof chain the open presents (04-protocol.md §4.5.1).
      const presentsChain = (isFabricPlainObject(message.authorization) &&
        message.authorization.proofs !== undefined) ||
        (isFabricPlainObject(message.invocation) &&
          message.invocation.prf !== undefined);
      // A delegating peer that only reads here opens a space that already
      // has its store, as itself or bound to its owner, and nothing more: its open creates no store, and it neither presents
      // a chain, which would resolve its writes under another's grant, nor
      // redeems an invitation, which would change the access list.
      if (this.#isReadOnlyPeer(principal)) {
        if (presentsChain || message.session.invite !== undefined) {
          throw authorizationError(
            `Principal ${principal} is a delegating peer, which only reads ` +
              "on this server: its open presents no proof chain and " +
              "redeems no invitation (04-protocol.md §4.3.13)",
          );
        }
        if (!(await this.#spaceStoreExists(message.space))) {
          throw authorizationError(
            `Principal ${principal} is a delegating peer, which only reads ` +
              `on this server: its open of ${message.space} creates no ` +
              "store (04-protocol.md §4.3.13)",
          );
        }
      }
      const toldOfSpaceKey = this.#isToldOfSpaceKeys(principal);
      // Mode A: a DID with no store here names a space nobody has created
      // here. Its own key may create it, and so may a delegating principal's
      // owner-bound open: a serving runtime that reaches the space before
      // its creator does needs a session that will see the space once it is
      // created, and an empty store is what holds one. Either is admitted
      // only where `createsSpace` allows; anyone else is refused before
      // opening the engine would create the store. `createsSpace` is asked
      // after the existence check, so a directory change during that wait is
      // seen. The refusal stays permanent: a retriable one would show which
      // DIDs the directory lists.
      if (
        this.options.requireExplicitAcl === true &&
        !(await this.#spaceStoreExists(message.space)) &&
        ((principal !== message.space &&
          !(message.session.actingAs === "space-owner" &&
            principal !== undefined &&
            this.#isDelegatingPrincipal(principal))) ||
          this.options.createsSpace?.(message.space) === false)
      ) {
        // A space with no store has no history, so its key is not retired.
        return respondTypedError<SessionOpenResult>(message.requestId, {
          ...toError("AuthorizationError", "Routed memory request denied"),
          ...(toldOfSpaceKey ? { spaceKey: "active" as const } : {}),
        });
      }
      const engine = await this.#openEngine(message.space);
      if (!connection.allowsRoutedOpen(message.space, named)) {
        throw authorizationError(
          "Routed memory authority ended during admission",
        );
      }
      // The delegated READ binding (OW31, READ side RULED 2026-08-19):
      // `actingAs: "space-owner"` is admitted only for a DELEGATING-class
      // envelope (under the flag, the co-hosted process identity and,
      // behind the memory router, each toolshed identity its directory
      // lists — the LT5 trust footing), and resolves to the space's ACL
      // OWNER, the user the session's READ-class decisions then run as.
      // Inert in `off` mode (off preserves historical behavior); refused
      // hard in observe AND enforce for a non-delegating envelope — the
      // marker is an admission-validity claim, not a capability shortfall,
      // and `#bindingEnded` re-judges it at each later decision.
      let actingPrincipal: string | undefined;
      const actingAs = message.session.actingAs;
      if (actingAs !== undefined && this.#aclMode() !== "off") {
        if (actingAs !== "space-owner") {
          return respondTypedError<SessionOpenResult>(
            message.requestId,
            toError(
              "ProtocolError",
              `unknown session.open actingAs value "${actingAs}"`,
            ),
          );
        }
        if (
          principal === undefined || !this.#isDelegatingPrincipal(principal)
        ) {
          this.aclStats.denied += 1;
          return respondTypedError<SessionOpenResult>(
            message.requestId,
            toError(
              "AuthorizationError",
              `Principal ${principal ?? "<anonymous>"} may not open a ` +
                `session acting as the owner of ${message.space}: not a ` +
                "delegating principal (memory ACL delegatingDids or the memory " +
                "router's directory; OW31)",
            ),
          );
        }
        // An OWNER-class service envelope (the operator listed it in
        // serviceDids — the F1 combination) stores NO binding: its
        // authority is the explicit operator grant, a binding would be
        // wrong-class, and the owner-resolution revocation branch (which
        // skips the writerSessionId deferred-self-revocation carve-out)
        // must never apply to it (delta review D2/D3 on #6156).
        actingPrincipal = this.#isServicePrincipal(principal)
          ? undefined
          : this.#resolveSpaceOwnerBinding(
            engine,
            message.space,
          );
      }
      // A proof chain (04-protocol.md §4.5.1) resolves the session's
      // capability from the access list's grant to the chain's root issuer.
      // The chain is verified whatever the ACL mode, so a malformed one is
      // refused the same way everywhere; a server whose policy admits none
      // refuses every chain, so no client learns anything from one it
      // presents to the wrong server.
      let chain: VerifiedProofChain | undefined;
      if (presentsChain) {
        if (!this.#admitsDelegations()) {
          throw authorizationError(
            "memory session.open proofs refused: this server admits no " +
              "delegations",
          );
        }
        if (actingAs !== undefined) {
          throw authorizationError(
            "memory session.open proofs refused: a chain and an actingAs " +
              "binding cannot both be presented",
          );
        }
        chain = await verifySessionOpenProofs(message, {
          space: message.space,
          principal,
          nowSeconds: this.nowSeconds(),
        });
        // A chain through a delegating peer that only reads here would let
        // whoever holds its end act under a grant the peer passed on.
        const peer = chain?.issuers.find((issuer) =>
          this.#isReadOnlyPeer(issuer)
        );
        if (peer !== undefined) {
          throw authorizationError(
            `memory session.open proofs refused: the chain passes through ` +
              `${peer}, a delegating peer, which only reads on this server ` +
              "(04-protocol.md §4.3.13)",
          );
        }
      }
      // Ahead of an invitation's redemption, which writes.
      const retiredKey = await this.#retiredKeyRefusal(
        engine,
        message.space,
        principal,
        chain?.issuers ?? [],
      );
      if (retiredKey !== null) {
        this.aclStats.denied += 1;
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          retiredKey,
        );
      }
      // An invitation the open carries is redeemed as the open's principal
      // before its grant is checked, so the grant it confers admits this
      // open. Redemption names the principal's own DID, so it is refused
      // alongside a chain or a binding, which act under another's grant.
      let redemption: RedeemReceipt | undefined;
      const invite = message.session.invite;
      if (invite !== undefined) {
        if (
          principal === undefined || presentsChain || actingAs !== undefined
        ) {
          return spaceInviteRefusal(message.requestId, "invalid-request");
        }
        const redeemed = await this.#redeemOnOpen(
          message.space,
          principal,
          invite,
        );
        if ("refusal" in redeemed) {
          return spaceInviteRefusal(message.requestId, redeemed.refusal);
        }
        redemption = redeemed.receipt;
      }
      const spaceKey = toldOfSpaceKey
        ? this.#spaceKeyStanding(engine, message.space)
        : undefined;
      const deny = this.#authorizeMessageWithEngine(
        engine,
        message.space,
        chain?.rootIssuer ?? actingPrincipal ?? principal,
        "READ",
        actingAs === "space-owner",
      );
      if (deny) {
        // No admission wait for a chain, as for the binding: the grant it
        // would need is the root issuer's, and the notice names the
        // connection's principal (04-protocol.md §4.5.1, "Proof chains").
        if (actingAs === undefined && !presentsChain) {
          this.#awaitAdmission(connection.id, message.space, principal);
        }
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          spaceKey === undefined ? deny : { ...deny, spaceKey },
        );
      }
      const requestedRoot = message.session.genesisRoot;
      if (
        requestedRoot !== undefined &&
        (!isGenesisRoot(requestedRoot) ||
          (Engine.serverSeq(engine) > 0 &&
            !valueEqual(readGenesisRoot(engine), requestedRoot)))
      ) {
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          toError(
            "ProtocolError",
            "The requested root intent differs from the space's immutable genesis",
          ),
        );
      }
      const spaceKind = this.#spaceKindOf(engine);
      const requestedKind = message.session.spaceKind;
      if (
        requestedKind !== undefined &&
        (!isSpaceKind(requestedKind) ||
          (Engine.serverSeq(engine) > 0 && spaceKind !== requestedKind))
      ) {
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          toError(
            "ProtocolError",
            "The requested space kind differs from the space's immutable genesis",
          ),
        );
      }
      // After authorization, so a principal the space refuses learns nothing
      // of its branches.
      const sessionBranch = message.session.branch;
      let descriptor = message.session;
      let forkToMake: BranchName | undefined;
      if (sessionBranch !== undefined && sessionBranch !== DEFAULT_BRANCH) {
        const state = Engine.branchState(engine, sessionBranch);
        if (state === null && message.session.forkBranch === true) {
          const refused = refusedBranchName(sessionBranch);
          if (refused !== undefined) {
            return respondTypedError<SessionOpenResult>(
              message.requestId,
              toError("ProtocolError", refused),
            );
          }
          // The fork keeps apart what the session writes, so only a session
          // that can write gets one; any other is of the default branch. So
          // is a session resumed that was given the default branch before:
          // its replica holds that branch's documents.
          const resumed = message.session.sessionId === undefined
            ? undefined
            : this.#sessions.peek(message.space, message.session.sessionId);
          // The session writes as its own principal, whatever it reads as,
          // so that is whose write access decides.
          const mayWrite = resumed === undefined &&
            this.#authorizeMessageWithEngine(
                engine,
                message.space,
                chain?.rootIssuer ?? principal,
                "WRITE",
              ) === null;
          if (mayWrite) {
            forkToMake = sessionBranch;
          } else {
            const { branch: _branch, ...onDefault } = message.session;
            descriptor = onDefault;
          }
        } else if (state?.status !== "active") {
          return respondTypedError<SessionOpenResult>(
            message.requestId,
            toError(
              "ProtocolError",
              `The space has no active branch ${JSON.stringify(sessionBranch)}`,
            ),
          );
        }
      }
      // INV-16's open clauses. After authorization, so a principal the space
      // refuses learns nothing of its mark, and in every ACL mode, since the
      // mark is not access control.
      if (this.#hasInstanceNameMark(engine)) {
        if (message.session.instanceNames !== true) {
          return instanceNamingRefusal<SessionOpenResult>(
            message.requestId,
            markedSpaceRefusalMessage(message.space),
          );
        }
      } else if (
        message.session.instanceNames === true &&
        this.options.namesInstances?.() !== true
      ) {
        return instanceNamingRefusal<SessionOpenResult>(
          message.requestId,
          `The server of space ${message.space} does not name instances, ` +
            "and this runtime does",
        );
      }
      // Admission awaited, and the connection may have closed meanwhile: its
      // sessions were detached at the close, so one opened now would be held
      // by a connection that is gone, and never expire.
      if (connection.closed) {
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          toError("SessionError", "The connection closed during admission"),
        );
      }
      // Last before the session opens, with no wait between, since what it
      // returns to record is recorded once the session has opened.
      const root = this.#rootDelegationCheck(engine, message.space, chain);
      if ("refusal" in root) {
        this.aclStats.denied += 1;
        return respondTypedError<SessionOpenResult>(
          message.requestId,
          root.refusal,
        );
      }
      const priorOwner = message.session.sessionId === undefined
        ? undefined
        : this.#sessions.get(message.space, message.session.sessionId)
          ?.ownerConnectionId;
      try {
        // Made here, past every refusal above, so that an open the server
        // refuses leaves no branch behind.
        if (forkToMake !== undefined) Engine.createBranch(engine, forkToMake);
        opened = this.#sessions.open(
          message.space,
          descriptor,
          Engine.serverSeq(engine),
          connection.id,
          principal,
          actingPrincipal,
          connection.routed,
          connection.elidedVerdicts,
          chain?.rootIssuer,
          connection.inProcess,
          chain?.issuers,
        );
      } catch (error) {
        // Record the refused resume together with its session and connection.
        if (error instanceof Error && error.name === "SessionRevokedError") {
          // Quoted: the id, the space and the message (which repeats the id)
          // are the peer's text, and a line break in one would read as a log
          // record of its own.
          console.warn(
            `[memory-session] refused to resume session ` +
              `${JSON.stringify(message.session.sessionId)} on ` +
              `${JSON.stringify(message.space)} for connection ` +
              `${connection.id}: ${JSON.stringify(error.message)}`,
          );
        }
        throw error;
      }
      if (root.record !== undefined) {
        Engine.recordRootDelegation(engine, root.record);
      }
      this.#decideOwnKey(opened.state, engine);
      const openSpan = tracer.startSpan("memory.session.open");
      openSpan.setAttribute("space.did", message.space);
      openSpan.setAttribute("session.id", opened.sessionId);
      openSpan.setAttribute("session.resumed", opened.resumed === true);
      this.#attributeSpan(openSpan, opened.state);
      openSpan.end();
      if (connection.routed) {
        if (priorOwner !== connection.id) {
          this.#sessions.clearRoutedInterests(message.space, opened.sessionId);
        }
        connection.addSession(
          message.space,
          opened.sessionId,
          principal,
          chain?.expiresAt,
        );
        const admitted = opened.state;
        admitted.routedAuthority = () =>
          connection.allowsRoutedSession(message.space, admitted.id);
      } else {
        // Catch-up awaits below. The connection must already track its
        // session so closing it detaches this owner during that wait.
        connection.addSession(
          message.space,
          opened.sessionId,
          named,
          chain?.expiresAt,
        );
      }
      if (opened.revokedConnectionId !== undefined) {
        console.warn(
          `[memory-session] session ${JSON.stringify(opened.sessionId)} on ` +
            `${JSON.stringify(message.space)} moved from connection ` +
            `${opened.revokedConnectionId} to ${connection.id}, which ` +
            "revokes it there as taken over",
        );
        this.#connections.get(opened.revokedConnectionId)?.revokeSession(
          message.space,
          opened.sessionId,
          "taken-over",
        );
      }
      // A resuming client that declares its holdings REPLACES the
      // server's delivery memory of it: the catch-up below diffs against
      // what the client says it holds, so a document the server remembers
      // sending but the client never absorbed (or lost with a replaced
      // replica) is delivered again, and everything the client does hold
      // stays elided. Without holdings the memory stands as before.
      if (opened.resumed === true && message.holdings !== undefined) {
        const resumed = this.#sessions.get(message.space, opened.sessionId);
        if (resumed !== null) {
          resumed.entities = holdingsToCacheEntries(
            message.holdings,
            this.#sessionScopeIdentity(resumed),
          );
          resumed.trackedIds = trackedIdsFromEntries(
            resumed.entities.values(),
          );
          this.#touchDemand(resumed);
          // The catch-up below evaluates only when something is dirty or
          // owed; a replaced diff base is neither, so the full evaluation
          // that diffs against it is forced explicitly.
          resumed.forceFullResync = "resume";
        }
      }
      const session = opened;
      // What remains of the open is synchronous, so that a catch-up's frame
      // can go out in the step that records it as delivered.
      const finishOpen = (): ResponseMessage<SessionOpenResult> => {
        if (connection.closed) {
          return respondTypedError<SessionOpenResult>(
            message.requestId,
            toError("SessionError", "The connection closed during catch-up"),
          );
        }
        // A resumed session is registered before catch-up, and catch-up awaits
        // graph evaluation. An ACL commit (or takeover) can remove or replace it
        // during that await. In active ACL modes, only the connection that
        // still owns this exact token may receive its catch-up data.
        const current = this.#sessions.get(message.space, session.sessionId);
        if (
          (connection.routed &&
            !connection.allowsRoutedSession(
              message.space,
              session.sessionId,
            )) ||
          (this.isAclActive() &&
            (current?.ownerConnectionId !== connection.id ||
              current.sessionToken !== session.sessionToken))
        ) {
          return respondTypedError<SessionOpenResult>(
            message.requestId,
            toError(
              "SessionRevokedError",
              "Session was revoked while opening",
            ),
          );
        }
        if (principal !== undefined) {
          this.#admissionWaiters.remove(
            connection.id,
            message.space,
            principal,
          );
          // The open proves the principal admitted, so the runtimes still
          // waiting on a held refusal of it are told before it goes: this open
          // may be on another device, or may have found a grant another process
          // wrote before the space's refresh turn would have.
          // A recipient's own refusal of the space is answered by the same
          // notice, so it goes too, or the space's refresh would tell it again.
          if (this.#admissionWaiters.removeHeld(message.space, principal)) {
            for (const serving of this.#connectionsServing(principal)) {
              if (serving !== connection) {
                this.#admissionWaiters.remove(
                  serving.id,
                  message.space,
                  principal,
                );
                serving.sendAdmissible(message.space, principal);
              }
            }
          }
        }
        const nextSessionOpen = connection.issueSessionOpenAuth();
        // Activation trigger (serving-loop.md §1): session open makes the
        // space ACTIVE-eligible; notify the host after the open succeeded.
        this.#notifySessionOpened(message.space);
        completed = true;
        return {
          type: "response",
          requestId: message.requestId,
          ok: {
            sessionId: session.sessionId,
            sessionToken: session.sessionToken,
            serverSeq: session.serverSeq,
            caughtUpLocalSeq: session.caughtUpLocalSeq,
            ...(session.resumed === true ? { resumed: true } : {}),
            ...(catchup ? { sync: catchup.effect } : {}),
            ...(spaceKind !== undefined ? { spaceKind } : {}),
            ...(this.#aclMode() === "enforce"
              ? { accessListsEnforced: true as const }
              : {}),
            ...(spaceKey === undefined ? {} : { spaceKey }),
            sessionOpen: nextSessionOpen,
            ...(this.options.serverBuild
              ? { serverBuild: this.options.serverBuild }
              : {}),
            ...(redemption === undefined ? {} : { invite: redemption }),
          },
        };
      };
      let response: ResponseMessage<SessionOpenResult> | undefined;
      // A resumed session's catch-up is a FULL watch evaluation
      // under the session's explicit-instance admission, which the resume
      // carries over (`leaseHolderReads` is the session's for its life):
      // the foreign instances it named are delivered KEYED, in the
      // session's sticky wire vocabulary, and an instance the session
      // lost is retracted KEYED, so the retraction names exactly it and
      // never the session's own instance.
      const caughtUp = session.resumed === true
        ? await this.syncSessionForConnection(
          message.space,
          session.sessionId,
          undefined,
          undefined,
          false,
          (effect) => {
            catchup = effect;
            response = finishOpen();
            if (completed) publish?.(response);
          },
        )
        : null;
      if (response !== undefined) return response;
      catchup = caughtUp;
      return finishOpen();
    } catch (error) {
      const name = error instanceof Error && error.name === "AuthorizationError"
        ? "AuthorizationError"
        : error instanceof Error && error.name === "SessionRevokedError"
        ? "SessionRevokedError"
        : "ProtocolError";
      const wireError = toError(
        name,
        describeFailure(error),
      );
      // Carry the retriable marker (an anti-replay race a fresh handshake heals)
      // so the client distinguishes it from a permanent denial without parsing
      // the message.
      if (
        name === "AuthorizationError" &&
        (error as { retriable?: unknown }).retriable === true
      ) {
        wireError.retriable = true;
      }
      return respondTypedError<SessionOpenResult>(message.requestId, wireError);
    } finally {
      if (!completed && opened !== undefined) {
        const current = this.#sessions.get(message.space, opened.sessionId);
        // A takeover rotates the token. Cleanup belongs to this exact open;
        // an older catch-up must leave a newer owner's delivery state intact.
        if (current === null || current.sessionToken === opened.sessionToken) {
          if (current !== null) {
            if (catchup !== null) {
              this.rollbackUndeliveredSync(
                message.space,
                opened.sessionId,
                catchup,
              );
            } else {
              this.markSessionForFullResync(message.space, opened.sessionId);
            }
          }
          connection.closeSession(message.space, opened.sessionId);
        }
      }
    }
  }

  async ackSession(
    message: SessionAckRequest,
  ): Promise<ResponseMessage<SessionAckResult>> {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<SessionAckResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    try {
      const engine = await this.#openEngine(message.space);
      const deny = this.#authorizeCurrentSessionWithEngine(
        engine,
        message.space,
        message.sessionId,
        session,
        "READ",
      );
      if (deny) {
        return respondTypedError<SessionAckResult>(message.requestId, deny);
      }
      this.#sessions.updateSeenSeq(
        message.space,
        message.sessionId,
        message.seenSeq,
      );
      return {
        type: "response",
        requestId: message.requestId,
        ok: {
          serverSeq: Engine.serverSeq(engine),
        },
      };
    } catch (error) {
      return respondTypedError<SessionAckResult>(
        message.requestId,
        toError(
          "SessionError",
          describeFailure(error),
        ),
      );
    }
  }

  /**
   * Decides a transaction under its space's publication lock.
   *
   * `publishVerdict`, when provided by a live connection, runs while the lock
   * is held. Fan-out for the space begins only after it returns and the lock
   * is released.
   */
  async transact(
    message: TransactRequest,
    publishVerdict?: PublishTransactVerdict,
  ): Promise<ResponseMessage<Engine.AppliedCommit>> {
    const originating = this.#sessions.get(message.space, message.sessionId);
    const requestedAt = performance.now();
    return await this.#withSpacePublicationLock(message.space, async () => {
      const lockWaitMs = performance.now() - requestedAt;
      let outcome = "threw";
      let engineDecided = false;
      try {
        const decision = await this.#decideTransaction(message, originating);
        engineDecided = decision.engineDecided;
        outcome = decision.response.error?.name ?? "ok";
        publishVerdict?.(decision.response);
        return decision.response;
      } finally {
        // The elapsed span deliberately starts at the REQUEST, not at lock
        // acquisition: what a client waits for is both halves, and the
        // lockWaitMs field is what splits them apart on the dashboard.
        // The wire parser validates only the commit's envelope, so the
        // arrays may be absent here; a malformed commit records with its
        // counts missing rather than masking the transaction's own
        // response with a throw from this finally.
        const commit = message.commit as Partial<ClientCommit>;
        const count = (value: unknown): number | undefined =>
          Array.isArray(value) ? value.length : undefined;
        const operations = count(commit.operations);
        recordSlowQueryDuration("transact", message.space, requestedAt, {
          lockWaitMs: Math.round(lockWaitMs),
          operations,
          readsConfirmed: count(commit.reads?.confirmed),
          readsPending: count(commit.reads?.pending),
          outcome,
        });
        // The engine reports every commit it decides to this server's
        // commit observer, whichever path brought it. A commit refused
        // before reaching the engine (an unknown session, a denied
        // capability, a decision that threw) is counted here instead, so
        // every decision counts exactly once, slow or not.
        if (!engineDecided) {
          this.#observeCommit({
            space: message.space,
            sessionId: message.sessionId,
            ...(originating?.principal === undefined
              ? {}
              : { principal: originating.principal }),
            accepted: outcome === "ok",
            operations: operations ?? 0,
          });
        }
      }
    });
  }

  /**
   * Runs a `pattern.lifecycle` request through the installed handler, as the
   * DID its session was opened as, and returns the response to send. That
   * DID itself must hold WRITE on the space: a grant reached through a
   * session's proof chain does not carry over to a verb, which commits with
   * the requester's own trust. Never rejects: a missing handler, a refusal,
   * and a handler that throws each become an error response.
   */
  async runPatternLifecycle(
    message: PatternLifecycleRequest,
  ): Promise<ResponseMessage<FabricPlainObject>> {
    const run = this.#runPatternLifecycle(message);
    this.#lifecycleRuns.add(run);
    try {
      return await run;
    } finally {
      this.#lifecycleRuns.delete(run);
    }
  }

  /** Helper for `runPatternLifecycle()`, which does all its work. */
  async #runPatternLifecycle(
    message: PatternLifecycleRequest,
  ): Promise<ResponseMessage<FabricPlainObject>> {
    const { requestId, space, sessionId } = message;
    const handler = this.#patternLifecycle;
    if (handler === undefined) {
      return patternLifecycleRefusal(
        requestId,
        "server-execution-off",
        "This deployment does not run the serving loop, so it runs no " +
          "pattern-lifecycle verbs",
      );
    }
    try {
      const writer = await this.#sessionWriter(space, sessionId);
      if ("error" in writer) {
        return writer.error.name === "AuthorizationError"
          ? patternLifecycleRefusal(
            requestId,
            "forbidden",
            writer.error.message,
          )
          : { type: "response", requestId, error: writer.error };
      }
      const outcome = await handler({
        space,
        principal: writer.principal,
        sessionId,
        verb: message.verb,
        body: message.body,
      });
      return "ok" in outcome
        ? { type: "response", requestId, ok: outcome.ok }
        : patternLifecycleRefusal(
          requestId,
          outcome.refusal.code,
          outcome.refusal.message,
        );
    } catch (error) {
      console.error(
        `memory v2: a \`pattern.lifecycle\` ${message.verb} failed`,
        error,
      );
      return patternLifecycleRefusal(
        requestId,
        "internal",
        `${message.verb} failed: ${describeFailure(error)}`,
      );
    }
  }

  /**
   * Runs one `served` request through the installed handler and returns the
   * response to send (04-protocol.md §4.3.12). The session's principal must
   * be in the delegating class: the request stands for a crossing another
   * serving process of the deployment admitted on a wave's behalf, and the
   * carriage it brings is validated at the engine, so the class is what the
   * server trusts. Never rejects: a refusal, a missing handler, and a
   * handler that throws each become an error response.
   */
  async runServedRequest(
    message: ServedRequest,
  ): Promise<ResponseMessage<FabricPlainObject>> {
    const run = this.#runServedRequest(message);
    this.#lifecycleRuns.add(run);
    try {
      return await run;
    } finally {
      this.#lifecycleRuns.delete(run);
    }
  }

  /** Helper for `runServedRequest()`, which does all its work. */
  async #runServedRequest(
    message: ServedRequest,
  ): Promise<ResponseMessage<FabricPlainObject>> {
    const { requestId, space, sessionId } = message;
    const session = this.#sessions.get(space, sessionId);
    if (session === null || session.routedAuthority?.() === false) {
      return {
        type: "response",
        requestId,
        error: toError("SessionError", "Unknown or replaced session for space"),
      };
    }
    const principal = session.principal;
    if (principal === undefined || !this.#isDelegatingPrincipal(principal)) {
      return servedRequestRefusal(
        requestId,
        "forbidden",
        "A `served` request is admitted only from a session of the " +
          "delegating class",
      );
    }
    if (this.#isReadOnlyPeer(principal)) {
      return servedRequestRefusal(
        requestId,
        "forbidden",
        "A delegating peer only reads on this server, so it sends no " +
          "`served` request (04-protocol.md §4.3.13)",
      );
    }
    const handler = this.#servedRequests;
    if (handler === undefined) {
      return servedRequestRefusal(
        requestId,
        "unavailable",
        "This process runs no serving loop, so it admits no served crossing",
      );
    }
    try {
      const outcome = await handler({
        space,
        principal,
        sessionId,
        kind: message.kind,
        body: message.body,
      });
      return "ok" in outcome
        ? { type: "response", requestId, ok: outcome.ok }
        : servedRequestRefusal(
          requestId,
          outcome.refusal.code,
          outcome.refusal.message,
        );
    } catch (error) {
      console.error(`memory v2: a \`served\` ${message.kind} failed`, error);
      return servedRequestRefusal(
        requestId,
        "internal",
        `${message.kind} failed: ${describeFailure(error)}`,
      );
    }
  }

  /**
   * Runs a `space.invite` request as the DID its session was opened as, and
   * returns the response to send. The invitation service decides what that
   * DID may do; administering invitations takes an explicit OWNER grant.
   * Refusals are `SpaceInviteRefusal` errors carrying the service's code.
   */
  async administerInvites(
    message: SpaceInviteRequest,
  ): Promise<ResponseMessage<InviteResult["result"]>> {
    const { requestId, space, sessionId } = message;
    const host = this.options.inviteHost;
    if (host === undefined) {
      return spaceInviteRefusal(requestId, "invite-service-unsupported");
    }
    const session = this.#sessions.get(space, sessionId);
    if (session === null || session.routedAuthority?.() === false) {
      return respondTypedError(
        requestId,
        toError("SessionError", "Unknown or replaced session for space"),
      );
    }
    if (session.principal === undefined) {
      return spaceInviteRefusal(requestId, "not-owner");
    }
    // A delegating peer that only reads here neither issues, retires nor
    // redeems an invitation.
    if (this.#isReadOnlyPeer(session.principal)) {
      return respondTypedError(
        requestId,
        readOnlyPeerRefusal(session.principal),
      );
    }
    try {
      return {
        type: "response",
        requestId,
        ok: await this.invite({
          ...message.invite,
          host,
          space,
          principal: session.principal,
          now: Date.now,
        }),
      };
    } catch (error) {
      if (error instanceof SpaceInviteError) {
        return spaceInviteRefusal(requestId, error.code);
      }
      throw error;
    }
  }

  /**
   * Helper for `openSession()`, which redeems `invite` in `space` as
   * `principal` and returns the receipt, or the invitation service's refusal
   * code, `invite-service-unsupported` on a server given no invitation host.
   */
  async #redeemOnOpen(
    space: string,
    principal: string,
    invite: { inviteId: string; code: string },
  ): Promise<{ receipt: RedeemReceipt } | { refusal: string }> {
    const host = this.options.inviteHost;
    if (host === undefined) return { refusal: "invite-service-unsupported" };
    try {
      const result = await this.invite({
        operation: "redeem",
        body: invite,
        host,
        space,
        principal,
        now: Date.now,
      });
      if (!isRedeemReceipt(result)) {
        throw new Error("The invitation service returned no redemption");
      }
      return { receipt: result };
    } catch (error) {
      if (error instanceof SpaceInviteError) return { refusal: error.code };
      throw error;
    }
  }

  /**
   * Helper for `runPatternLifecycle()`, which returns the DID `sessionId`
   * was opened as in `space` when that DID holds WRITE there, or the error
   * to answer with when the session is gone, is anonymous, or holds no such
   * grant.
   */
  async #sessionWriter(
    space: string,
    sessionId: string,
  ): Promise<{ principal: string } | { error: V2Error }> {
    const session = this.#sessions.get(space, sessionId);
    if (session === null || session.routedAuthority?.() === false) {
      return {
        error: toError("SessionError", "Unknown or replaced session for space"),
      };
    }
    const principal = session.principal;
    if (principal === undefined) {
      return {
        error: toError(
          "AuthorizationError",
          "An anonymous session runs no pattern-lifecycle verbs",
        ),
      };
    }
    const engine = await this.#openEngine(space);
    if (this.#sessions.get(space, sessionId) !== session) {
      return {
        error: toError("SessionError", "Unknown or replaced session for space"),
      };
    }
    const deny = this.#authorizeMessageWithEngine(
      engine,
      space,
      principal,
      "WRITE",
    );
    return deny === null ? { principal } : { error: deny };
  }

  /** Resolve one authoritative OW54 notice. The publication lock, exact-value
   * precondition, original-entry resolution, optional append, and index removal
   * form one same-space atomic decision. */
  async resolveEventAttention(
    message: EventAttentionResolveRequest,
  ): Promise<ResponseMessage<EventAttentionResolveResult>> {
    const originating = this.#sessions.get(message.space, message.sessionId);
    return await this.#withSpacePublicationLock(message.space, async () => {
      try {
        const session = this.#sessions.get(message.space, message.sessionId);
        if (
          session === null || session !== originating ||
          originating.routedAuthority?.() === false
        ) {
          return respondTypedError<EventAttentionResolveResult>(
            message.requestId,
            toError("SessionError", "Unknown or replaced session for space"),
          );
        }
        const engine = await this.#openEngine(message.space);
        if (this.#sessions.get(message.space, message.sessionId) !== session) {
          return respondTypedError<EventAttentionResolveResult>(
            message.requestId,
            toError("SessionError", "Unknown or replaced session for space"),
          );
        }
        const deny = this.#authorizeCurrentSessionWithEngine(
          engine,
          message.space,
          message.sessionId,
          session,
          "WRITE",
        );
        if (deny !== null) {
          return respondTypedError<EventAttentionResolveResult>(
            message.requestId,
            deny,
          );
        }
        const indexDocument = Engine.read(engine, {
          id: SERVER_EXECUTION_ATTENTION_DOC_ID as never,
        });
        const indexValue = indexDocument?.value as
          | EventAttentionIndexValue
          | undefined;
        const sidecarKey = eventAttentionIndexKey(message.sidecarId);
        const entryKey = eventAttentionEntryKey(message.eventId, message.seq);
        const indexEntries = indexValue?.entries;
        const sidecarSummaries = indexEntries !== undefined &&
            Object.hasOwn(indexEntries, sidecarKey)
          ? indexEntries[sidecarKey]
          : undefined;
        const summary = sidecarSummaries !== undefined &&
            Object.hasOwn(sidecarSummaries, entryKey)
          ? sidecarSummaries[entryKey]
          : undefined;
        const resolutionSidecars = indexValue?.resolutions;
        const sidecarResolutions = resolutionSidecars !== undefined &&
            Object.hasOwn(resolutionSidecars, sidecarKey)
          ? resolutionSidecars[sidecarKey]
          : undefined;
        const recorded = sidecarResolutions !== undefined &&
            Object.hasOwn(sidecarResolutions, entryKey)
          ? sidecarResolutions[entryKey]
          : undefined;
        const sidecarDocument = Engine.read(engine, {
          id: message.sidecarId as never,
        });
        const sidecarValue = sidecarDocument?.value as
          | StreamEventsDocValue
          | undefined;
        const entryIndex = sidecarValue?.entries?.findIndex((entry) =>
          entry?.eventId === message.eventId &&
          (entry.seq ?? 0) === message.seq
        ) ?? -1;
        const original = entryIndex < 0
          ? undefined
          : sidecarValue!.entries![entryIndex];
        const principal = session.principal;
        if (original === undefined && recorded !== undefined) {
          if (principal === undefined || recorded.principal !== principal) {
            return respondTypedError<EventAttentionResolveResult>(
              message.requestId,
              toError(
                "AuthorizationError",
                "Only the original acting user may resolve this event",
              ),
            );
          }
          return {
            type: "response",
            requestId: message.requestId,
            ok: {
              serverSeq: Engine.serverSeq(engine),
              resolution: recorded.resolution,
            },
          };
        }
        if (
          original?.status !== "needs-attention" ||
          original.attention === undefined ||
          original.consequenced !== true
        ) {
          throw new Engine.ProtocolError(
            `event ${message.eventId} at seq ${message.seq} has no ` +
              "authoritative attention cover",
          );
        }
        const originalUser = original.firedAt?.user;
        if (
          principal === undefined ||
          (originalUser === undefined
            ? message.action === "retry"
            : originalUser !== principal)
        ) {
          return respondTypedError<EventAttentionResolveResult>(
            message.requestId,
            toError(
              "AuthorizationError",
              originalUser === undefined
                ? "A userless event may be dismissed but not retried"
                : "Only the original acting user may resolve this event",
            ),
          );
        }
        if (original.resolution !== undefined) {
          return {
            type: "response",
            requestId: message.requestId,
            ok: {
              serverSeq: Engine.serverSeq(engine),
              resolution: original.resolution,
            },
          };
        }
        if (
          summary === undefined || summary.sidecarId !== message.sidecarId ||
          summary.eventId !== message.eventId || summary.seq !== message.seq
        ) {
          throw new Engine.ProtocolError(
            `event ${message.eventId} at seq ${message.seq} has no ` +
              "unresolved attention notice",
          );
        }
        const retryEventId = message.action === "retry"
          ? crypto.randomUUID()
          : undefined;
        const resolution = retryEventId === undefined
          ? { kind: "dismissed" as const }
          : { kind: "retried" as const, eventId: retryEventId };
        const escapePointer = (value: string) =>
          value.replace(/~/g, "~0").replace(/\//g, "~1");
        const sidecarPatches: Array<
          | { op: "replace"; path: string; value: unknown }
          | { op: "append"; path: string; values: unknown[] }
        > = [{
          op: "replace",
          path: `/value/entries/${entryIndex}/resolution`,
          value: resolution,
        }];
        if (retryEventId !== undefined) {
          sidecarPatches.push({
            op: "append",
            path: "/value/entries",
            values: [{
              eventId: retryEventId,
              stream: original.stream,
              ...(original.payload === undefined
                ? {}
                : { payload: original.payload }),
              firedAt: {
                user: principal,
                session: message.sessionId,
              },
              ...(original.rendererTrusted === true
                ? { rendererTrusted: true as const }
                : {}),
              ...(original.runtimeInjectedEventKeys === undefined ? {} : {
                runtimeInjectedEventKeys: original.runtimeInjectedEventKeys,
              }),
              retryOf: message.eventId,
            }],
          });
        }
        const recordedResolution = {
          eventId: message.eventId,
          seq: message.seq,
          sidecarId: message.sidecarId,
          principal,
          resolution,
        };
        const indexPatches: Array<
          | { op: "remove"; path: string }
          | { op: "add"; path: string; value: FabricValue }
        > = [{
          op: "remove",
          path: Object.keys(sidecarSummaries ?? {}).length === 1
            ? `/value/entries/${escapePointer(sidecarKey)}`
            : `/value/entries/${escapePointer(sidecarKey)}/${
              escapePointer(entryKey)
            }`,
        }];
        if (resolutionSidecars === undefined) {
          indexPatches.push({
            op: "add",
            path: "/value/resolutions",
            value: { [sidecarKey]: { [entryKey]: recordedResolution } },
          });
        } else if (sidecarResolutions === undefined) {
          indexPatches.push({
            op: "add",
            path: `/value/resolutions/${escapePointer(sidecarKey)}`,
            value: { [entryKey]: recordedResolution },
          });
        } else {
          indexPatches.push({
            op: "add",
            path: `/value/resolutions/${escapePointer(sidecarKey)}/${
              escapePointer(entryKey)
            }`,
            value: recordedResolution,
          });
        }
        const commit = Engine.applyCommit(engine, {
          // Server-owned transaction identity: the requesting user's session
          // has its own localSeq namespace, so borrowing it here would collide
          // with ordinary client commits. The copied retry entry separately
          // records the requesting current session in `firedAt`.
          sessionId: this.#directSessionId,
          space: message.space,
          principal,
          commitClass: "system",
          ...(retryEventId === undefined ? {} : {
            systemEventActor: {
              principal,
              sessionId: message.sessionId,
            },
          }),
          commit: {
            localSeq: ++this.#directLocalSeq,
            reads: { confirmed: [], pending: [] },
            preconditions: [{
              kind: "entity-value-hash",
              id: summary.sidecarId as never,
              valueHash: commitPreconditionValueHash(sidecarValue as never),
            }],
            operations: [{
              op: "patch",
              id: summary.sidecarId as never,
              patches: sidecarPatches as never,
            }, {
              op: "patch",
              id: SERVER_EXECUTION_ATTENTION_DOC_ID as never,
              patches: indexPatches,
            }],
            ...(retryEventId === undefined ? {} : {
              eventAppends: [{
                id: summary.sidecarId as never,
                scope: "space" as const,
                eventId: retryEventId,
              }],
            }),
          },
        });
        this.markSpaceDirty(message.space, [
          toDirtyKey(summary.sidecarId, "space"),
          toDirtyKey(SERVER_EXECUTION_ATTENTION_DOC_ID, "space"),
        ]);
        this.#notifyCommitAdmitted({
          space: message.space,
          seq: commit.seq,
          class: "system",
          sessionId: this.#directSessionId,
          writes: [
            { id: summary.sidecarId, scopeKey: "space" },
            { id: SERVER_EXECUTION_ATTENTION_DOC_ID, scopeKey: "space" },
          ],
          ...(retryEventId === undefined ? {} : {
            eventAppends: [{
              id: summary.sidecarId,
              scopeKey: "space" as const,
              eventId: retryEventId,
              retryOf: message.eventId,
            }],
          }),
        });
        return {
          type: "response",
          requestId: message.requestId,
          ok: { serverSeq: commit.seq, resolution },
        };
      } catch (error) {
        const messageText = describeFailure(error);
        return respondTypedError<EventAttentionResolveResult>(
          message.requestId,
          toError(
            error instanceof Engine.ConflictError
              ? "ConflictError"
              : error instanceof Engine.ProtocolError
              ? "ProtocolError"
              : "TransactionError",
            messageText,
          ),
        );
      }
    });
  }

  async #decideTransaction(
    message: TransactRequest,
    originating: SessionState | null,
  ): Promise<TransactDecision> {
    let engineDecided = false;
    const response = await tracer.startActiveSpan(
      "memory.transact",
      async (span): Promise<ResponseMessage<Engine.AppliedCommit>> => {
        span.setAttribute("space.did", message.space);
        if (message.requestId !== undefined) {
          span.setAttribute("request.id", message.requestId);
        }
        if (message.commit.branch !== undefined) {
          span.setAttribute("branch", message.commit.branch);
        }
        // (space.did, session.id, commit.local_seq) is the deterministic join
        // to the CLIENT half of this commit (the runner's storage.push span).
        // Unlike request.id — minted per send attempt and re-minted on
        // reconnect resends — localSeq is stable across retries and known
        // before the response, so it also identifies rejected commits.
        if (message.sessionId !== undefined) {
          span.setAttribute("session.id", message.sessionId);
        }
        if (message.commit.localSeq !== undefined) {
          span.setAttribute("commit.local_seq", message.commit.localSeq);
        }
        // Classify the request before any await or validation so conflicts and
        // rejected attempts remain visible in the same dashboard breakdowns as
        // successful transactions. `entity.count` keeps its existing meaning.
        const commitTelemetry = classifyCommitTelemetry(message.commit);
        const applyOperations = message.commit.operations.filter((operation) =>
          operation.op === "apply-op"
        );
        for (const operation of applyOperations) {
          try {
            operationPayloadBytes.record(
              new TextEncoder().encode(encodeMemoryBoundary(operation.payload))
                .byteLength,
              { codec: operation.codec },
            );
          } catch {
            // Admission below reports malformed Fabric values as a typed
            // protocol error. Telemetry must not pre-empt that response.
          }
        }
        span.setAttribute("commit.kind", commitTelemetry.kind);
        span.setAttribute("entity.count", commitTelemetry.entityCount);
        span.setAttribute(
          "scheduler.observation.count",
          commitTelemetry.schedulerObservationCount,
        );
        span.setAttribute(
          "sqlite.operation.count",
          commitTelemetry.sqliteOperationCount,
        );
        const session = this.#sessions.get(message.space, message.sessionId);
        if (
          session === null || session !== originating ||
          originating.routedAuthority?.() === false
        ) {
          span.end();
          return respondTypedError<Engine.AppliedCommit>(
            message.requestId,
            toError("SessionError", "Unknown session for space"),
          );
        }
        this.#attributeSpan(span, session);
        try {
          // A genesis's root delegation is verified before the store is
          // opened, so the record of it below holds only one whose signature
          // verified, issued by the space's own key over the space.
          // Only the space's own key can make the genesis that admits one, so
          // no other session's is verified; `#validateAclCommit` refuses it.
          let rootDelegation: string | undefined;
          if (
            message.commit.rootDelegation !== undefined &&
            session.principal === message.space
          ) {
            const root = message.commit.rootDelegation instanceof FabricBytes
              ? await rootDelegationOf(message.commit.rootDelegation.slice())
              : undefined;
            if (root === undefined || root.payload.iss !== message.space) {
              return respondTypedError<Engine.AppliedCommit>(
                message.requestId,
                toError("ProtocolError", "Invalid root delegation"),
              );
            }
            rootDelegation = root.cid;
          }
          const engine = await this.#openEngine(message.space);
          // The session may be revoked or replaced while `#openEngine()`
          // awaits.
          // Re-check the exact registry object before using the captured
          // principal so an old connection cannot commit after takeover.
          if (
            this.#sessions.get(message.space, message.sessionId) !== session
          ) {
            return respondTypedError<Engine.AppliedCommit>(
              message.requestId,
              toError(
                "SessionError",
                "Unknown or replaced session for space",
              ),
            );
          }
          const invalid = this.#validateAclCommit(
            engine,
            message.space,
            session,
            message.commit,
          );
          if (invalid) {
            return respondTypedError<Engine.AppliedCommit>(
              message.requestId,
              invalid,
            );
          }
          const aclTouched = commitTouchesAclDoc(
            message.commit.operations,
            message.space,
          );
          const sessionDeny = session.routedAuthority?.() === false
            ? toError("SessionRevokedError", "Routed memory authority ended")
            : this.#bindingEnded(session)
            ? toError(
              "SessionRevokedError",
              "The session's principal is no longer a delegating principal",
            )
            : this.#onRetiredKey(engine, session)
            ? toError(
              "AuthorizationError",
              `The key of space ${message.space} signs nothing after the ` +
                "space's genesis",
            )
            : null;
          // The session's own principal is asked as well as a chain's root,
          // so a peer the host has since made read-only commits nothing.
          const deny = sessionDeny ??
            (this.#isReadOnlyPeer(session.principal)
              ? readOnlyPeerRefusal(session.principal!)
              : this.#authorizeCommitWithEngine(
                engine,
                message.space,
                session.capabilityPrincipal ?? session.principal,
                message.commit,
              ));
          if (deny) {
            return respondTypedError<Engine.AppliedCommit>(
              message.requestId,
              deny,
            );
          }
          // INV-16's commit clause, after authorization like the open
          // clauses. A commit from a session that names instances marks a
          // space not yet marked, in the commit's own transaction.
          const marked = this.#hasInstanceNameMark(engine);
          if (marked && session.instanceNames !== true) {
            return instanceNamingRefusal<Engine.AppliedCommit>(
              message.requestId,
              markedSpaceRefusalMessage(message.space),
            );
          }
          const marks = !marked && session.instanceNames === true;
          let markedNow = false;
          let retired: Engine.AppliedCommit | undefined;
          // Fold-in SQLite writes: ATTACH their cell-db(s) BEFORE applyCommit (ATTACH
          // cannot run inside a transaction); the engine executes them inside the
          // commit txn (atomic with cell ops). Detach in finally.
          const sqliteAttachments = this.#attachCommitSqliteDbs(
            engine,
            message.space,
            message.commit.operations,
            { principal: session.principal, sessionId: message.sessionId },
          );
          let commit: Engine.AppliedCommit;
          const operationIntegrationStartedAt = applyOperations.length === 0
            ? undefined
            : performance.now();
          try {
            commit = tracer.startActiveSpan(
              "memory.commit.persist",
              (persistSpan) => {
                try {
                  engineDecided = true;
                  return Engine.runAtomicCommit(engine, (apply) => {
                    // A deletion is decided again inside the write
                    // transaction, against the list as stored there, so a
                    // member added through another connection since the
                    // check above is never deleted with the space (INV-15).
                    const deleting = isDeletionAttempt(
                      message.space,
                      message.commit,
                    );
                    if (deleting) {
                      const refusal = this.#deletionCommitRefusal(
                        engine,
                        message.space,
                        session,
                        message.commit,
                      );
                      if (refusal !== null) throw new CommitRefusal(refusal);
                    }
                    const live = !deleting &&
                      this.#aclState(engine, message.space).kind !== "deleted";
                    const applied = apply({
                      sessionId: message.sessionId,
                      space: message.space,
                      principal: session.principal,
                      commit: message.commit,
                      sqliteAttachments,
                      ...(session.elidedVerdicts === true
                        ? { elidedVerdicts: true }
                        : {}),
                      // Session-facing transact admission: `authored`,
                      // always. The class is determined HERE, by the
                      // admission path — never read from the client payload
                      // (protocol.md §1).
                      commitClass: "authored",
                      ...(session.capabilityPrincipal === undefined ? {} : {
                        capabilityPrincipal: session.capabilityPrincipal,
                      }),
                    });
                    // No commit other than an admitted deletion leaves a
                    // deletion tombstone, a patch in `off` mode included.
                    if (
                      live &&
                      this.#aclState(engine, message.space).kind === "deleted"
                    ) {
                      throw new CommitRefusal(
                        toError(
                          "ProtocolError",
                          "ACL mutations must replace the space-scoped ACL " +
                            "document",
                        ),
                      );
                    }
                    if (marks) {
                      markedNow = Engine.recordInstanceNameMark(
                        engine,
                        applied.seq,
                      );
                    }
                    // A genesis that names its root delegation, which
                    // `#validateAclCommit` has admitted, records it with
                    // the commit.
                    if (rootDelegation !== undefined) {
                      Engine.recordRootDelegation(engine, rootDelegation);
                    }
                    // An issuer the list no longer names an owner cannot
                    // honor their invitations: retired here, in the
                    // transaction that changes the list, so the two land
                    // together or not at all.
                    if (aclTouched) {
                      retired = retireUnownedInvitesWith(
                        engine,
                        apply,
                        message.space,
                        Date.now(),
                      );
                    }
                    return applied;
                  });
                } finally {
                  persistSpan.end();
                }
              },
            );
          } finally {
            if (operationIntegrationStartedAt !== undefined) {
              operationIntegrationDuration.record(
                performance.now() - operationIntegrationStartedAt,
                { apply_count: applyOperations.length },
              );
            }
            // Detach BEFORE any await. `engine.database` is shared per space, so
            // holding a cell-db attached across the post-commit await would let a
            // concurrent connection's commit attach a SECOND cell-db — breaking the
            // ≤1-attached invariant that unqualified-name resolution relies on
            // (B1). `applyCommit` is synchronous and is the only step that needs the
            // attachments.
            for (const alias of sqliteAttachments.values()) {
              detachDatabase(engine.database, alias);
            }
          }
          for (const resolution of commit.operationResolutions ?? []) {
            const operation =
              message.commit.operations[resolution.operationIndex];
            if (operation?.op === "apply-op") {
              const attributes = {
                codec: resolution.codec,
                duplicate: resolution.duplicate,
              };
              operationApplyCount.add(1, attributes);
              // An `apply-op` without a base lands at the field's current
              // version, so it is rebased over nothing.
              const baseVersion = operation.base === undefined
                ? resolution.from.version
                : operation.base?.version ?? 0;
              operationTransformSuffix.record(
                resolution.from.version - baseVersion,
                attributes,
              );
            }
          }
          // Mark dirty immediately after the durable apply so the next batch
          // reflects this write and can carry its catch-up marker. Keys are
          // per scope INSTANCE (M4): resolved from the committing session's
          // identity — the same resolution admission keyed the rows with, so
          // the dirty key names exactly the row written. Each dirty key is
          // classified by the LAST op this commit applied to it: that op
          // produced the head this commit leaves behind, so it alone
          // decides the flush-time echo shape.
          const committedWrites: Array<{ id: string; scopeKey: ScopeKey }> = [];
          const dirtyOps = new Map<string, DirtyOp>();
          const revisionCounts = new Map<string, number>();
          for (const revision of commit.revisions) {
            const dirtyKey = toDirtyKey(
              revision.id,
              revision.scopeKey as ScopeKey,
            );
            revisionCounts.set(
              dirtyKey,
              (revisionCounts.get(dirtyKey) ?? 0) + 1,
            );
          }
          // For each document whose head this commit produced by applying
          // one `patch` of the session's exactly as the session sent it, the
          // seq of the revision the patch was applied over. The writer's
          // replica promotes its pending layer by replaying those patches
          // over what it holds, with the function the engine applied them
          // with, so a writer holding that revision holds the head. A
          // revision whose patches are not the array the operation carried
          // is one the engine rewrote first, with an event's stamps for one,
          // and a document the commit wrote more than once is promoted by a
          // path that replays only part of it; neither gets an entry, and
          // their heads ride the frame. So does every head of a commit that
          // carries a field edit: the writer's layer shows the edited field
          // as the text its transaction computed, and the engine stores the
          // text the edit integrates to, or leaves the field as it was for an
          // edit it has already integrated.
          const replayable = getOwnWriteEchoConfig() &&
            applyOperations.length === 0;
          const precedingSeqs = new Map<string, number>();
          for (const revision of commit.revisions) {
            const scopeKey = revision.scopeKey as ScopeKey;
            committedWrites.push({ id: revision.id, scopeKey });
            if (
              replayable && revision.op === "patch" &&
              revision.derived !== true && revision.patches !== undefined
            ) {
              const dirtyKey = toDirtyKey(revision.id, scopeKey);
              const sent = message.commit.operations[revision.opIndex];
              if (
                revisionCounts.get(dirtyKey) === 1 && sent?.op === "patch" &&
                sent.patches === revision.patches
              ) {
                const preceding = Engine.precedingRevisionSeq(engine, {
                  branch: commit.branch,
                  id: revision.id,
                  scopeKey,
                  seq: commit.seq,
                });
                if (preceding !== undefined) {
                  precedingSeqs.set(dirtyKey, preceding);
                }
              }
            }
            // A revision the engine derived, a field's anchors document
            // rewritten for an edit, is no write of the committing session's,
            // which holds nothing of it to promote. A `patch` head is
            // withheld from a writer that reaches it by replay, and from
            // every writer with own-write echo off, so only the `derived`
            // kind gets the rewrite to the session whose edit moved the
            // anchors.
            dirtyOps.set(
              toDirtyKey(revision.id, scopeKey),
              revision.derived === true ? "derived" : revision.op,
            );
          }
          if (dirtyOps.size > 0) {
            this.markSpaceDirty(message.space, dirtyOps.keys(), {
              sessionId: message.sessionId,
              seq: commit.seq,
              ops: dirtyOps,
              precedingSeqs,
            });
          } else {
            // Every operation elided: nothing was written, so no document
            // turns dirty — but the accept still owes this session its
            // catch-up marker, and the marker rides the batched flush. An
            // empty dirty batch schedules that pass: every session of the
            // space evaluates as untouched, and the writer's otherwise-empty
            // frame carries the marker.
            this.markSpaceDirty(message.space, []);
          }
          // Plane (b): the admission-side activation hook — synchronous
          // with the dirty marking, observer errors shielded. An
          // event-append commit carries its declarations so the serving
          // loop classifies it (serving-loop.md §3) and the host's
          // undelivered-events activation criterion fires even with no
          // live session (serving-loop.md §1). Fires even when every op
          // elided: the commit was RECORDED (the space log advanced) —
          // the feed carries admitted commits; `writes` names only the
          // non-elided ops, so activation still follows novelty.
          const admittedEventAppends = (message.commit.eventAppends ?? []).map((
            decl,
          ) => ({
            id: decl.id,
            scopeKey: resolveScopeKey(decl.scope, {
              principal: session.principal,
              sessionId: message.sessionId,
            }),
            eventId: decl.eventId,
          }));
          // The feed is the default branch's: the serving loop runs that
          // branch alone, and reads every write it is told of there.
          if (commit.branch === DEFAULT_BRANCH) {
            this.#notifyCommitAdmitted({
              space: message.space,
              seq: commit.seq,
              class: "authored",
              sessionId: message.sessionId,
              writes: committedWrites,
              ...(admittedEventAppends.length > 0
                ? { eventAppends: admittedEventAppends }
                : {}),
            });
          }
          // Stage the accept's catch-up obligation with the dirty mark. The
          // verdict response leaves this request before the independently
          // scheduled batch can send its covering frame. The batched fan-out
          // stamps `caughtUpLocalSeq >= this localSeq` on the next frame to
          // this session (an otherwise-empty frame if nothing it watches is
          // dirty), and the CLIENT holds the accepted commit's promotion —
          // pending overlay to confirmed mirror — until that marker arrives.
          // The frame therefore reflects every decided outcome ≤ W for the
          // docs it covers.
          // Dirty-origin tracking decides the echo shape for the session's
          // own accepted writes (CT-1965): set- and delete-produced heads are
          // elided from the frame — the writer provably holds their outcome,
          // and the verdict plus marker promote it — while a patch-produced
          // head rides the frame as the full post-apply document, since
          // merged state is truth the writer cannot extrapolate, unless the
          // writer holds the revision its patches were applied over.
          // REJECTED commits' docs are staged origin-less
          // (stageConflictRefreshDirtyIds), so repair frames DO cover them.
          session.pendingCaughtUpLocalSeq = Math.max(
            session.pendingCaughtUpLocalSeq,
            message.commit.localSeq,
          );
          if (markedNow) {
            this.#instanceNameMarked.add(engine);
            this.#revokePositionalSessions(message.space);
          }
          if (aclTouched) {
            this.#invalidateAclCapabilities(message.space);
            // Pass the writing session so it isn't sent the terminal revocation
            // before its own transact response (the client treats session/revoked
            // as terminal). It is dropped from the registry immediately —
            // fan-out resolves registered sessions only — and its terminal
            // session/revoked is DEFERRED until after the verdict is sent
            // (deliverDeferredSelfRevocation): the revocation is what tells
            // the client its marker channel is gone, so its parked accept
            // applies immediately instead of waiting for a marker no
            // detached session will ever be delivered.
            this.#accessListChanged(engine, message.space, message.sessionId);
            this.#publishRetirement(message.space, retired);
            this.#attributeSpan(span, session);
          }
          span.setAttribute("commit.seq", commit.seq);
          return {
            type: "response",
            requestId: message.requestId,
            ok: commit,
          };
        } catch (error) {
          if (error instanceof CommitRefusal) {
            return respondTypedError<Engine.AppliedCommit>(
              message.requestId,
              error.refusal,
            );
          }
          // The engine's own check, inside the write transaction, found a
          // deletion committed after the server's: the transact gets the
          // refusal the server's check would have given (INV-15).
          if (error instanceof Engine.SpaceDeletedError) {
            return respondTypedError<Engine.AppliedCommit>(
              message.requestId,
              deletedSpaceError(error.space, error.aclRevision),
            );
          }
          if (
            error instanceof Engine.OpCodecError ||
            error instanceof Engine.UnsupportedOpCodecError
          ) {
            operationCodecFailureCount.add(1, {
              error: error.name,
              codec: applyOperations[0]?.codec ?? "unknown",
            });
          }
          let retryAfterSeq: number | undefined;
          if (error instanceof Engine.ConflictError) {
            span.setAttribute("ct.conflict", true);
            this.#stageConflictRefreshDirtyIds(
              message.space,
              session,
              message.commit,
            );
            const engine = await this.#openEngine(message.space);
            retryAfterSeq = Engine.serverSeq(engine);
          }
          const messageText = describeFailure(error);
          const preconditionError = toPreconditionFailedError(
            error,
            messageText,
          );
          const responseError = preconditionError ? preconditionError : toError(
            error instanceof Engine.ConflictError
              ? "ConflictError"
              // The eventId dedupe-horizon CAS (events.md §4, §5): the name
              // must survive the wire UNCHANGED — a client discharging its
              // offline event queue classifies by it, treating "already
              // appended" as DELIVERED rather than as a failure to surface
              // (re-raising would re-discharge forever). Checked before its
              // ProtocolError parent so the subclass name wins.
              : error instanceof EventAppendDuplicateError
              ? "EventAppendDuplicateError"
              : error instanceof Engine.ProtocolError
              ? error.name
              // A RowLabelCommitError (Phase 3.c commit-time row-label refusal,
              // sqlite/commit-eval.ts) is TERMINAL: re-running recomputes the
              // identical refused write, so the client must not retry it.
              // Preserve the class name unchanged — the runner classifies by it
              // (storage/rejection.ts `isTerminalRejection`); collapsing it into
              // a generic TransactionError would let the doomed handler burn its
              // retry budget and starve concurrent siblings.
              : error instanceof RowLabelCommitError
              ? "RowLabelCommitError"
              // An encode refusal is terminal for the same reason: the same
              // write is refused again. Its `kind` rides as `code`.
              : error instanceof UnencodableValueError
              ? "UnencodableValueError"
              : "TransactionError",
            messageText,
            error instanceof UnencodableValueError ? { code: error.kind } : {},
          );
          if (retryAfterSeq !== undefined) {
            responseError.retryAfterSeq = retryAfterSeq;
          }
          if (
            error instanceof Engine.ConflictError &&
            error.conflicts !== undefined &&
            error.conflicts.length > 0
          ) {
            responseError.conflicts = [...error.conflicts];
          }
          span.recordException(
            error instanceof Error ? error : new Error(messageText),
          );
          span.setStatus({
            code: SpanStatusCode.ERROR,
            message: messageText,
          });
          return respondTypedError<Engine.AppliedCommit>(
            message.requestId,
            responseError,
          );
        } finally {
          span.end();
        }
      },
    );
    return { response, engineDecided };
  }

  async graphQuery(
    message: GraphQueryRequest,
  ): Promise<ResponseMessage<GraphQueryResult>> {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<GraphQueryResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    const aclEngine = this.#aclMode() === "off"
      ? undefined
      : await this.#openEngine(message.space);
    {
      const deny = aclEngine === undefined
        ? await this.#offModeAuthorization()
        : this.#authorizeCurrentSessionWithEngine(
          aclEngine,
          message.space,
          message.sessionId,
          session,
          "READ",
        );
      if (deny) {
        return respondTypedError<GraphQueryResult>(message.requestId, deny);
      }
    }
    if ((message.query as GraphQuery & { subscribe?: boolean }).subscribe) {
      return respondTypedError<GraphQueryResult>(
        message.requestId,
        toError(
          "ProtocolError",
          "live graph.query subscriptions were removed; use session.watch.set",
        ),
      );
    }
    {
      // Phase 5's fail-closed twin (sync — no added await on the
      // unnamed path): a foreign serving session's UNNAMED scoped root
      // refuses rather than silently resolving the service instance.
      const denyForeign = this.#denyForeignServingScopedRead(
        message.space,
        session,
        message.query.roots,
      );
      if (denyForeign) {
        return respondTypedError<GraphQueryResult>(
          message.requestId,
          denyForeign,
        );
      }
    }
    if (this.#namesExplicitInstance(message.query.roots)) {
      // protocol.md §2's read row: explicit entity_scope_key roots are
      // admitted for the space's serving session and the service
      // identity. Gated on the sync scan so the no-key path adds no
      // await between authorization and evaluation.
      const deny = await this.#denyExplicitInstanceReads(
        message.space,
        session,
        message.query.roots.map((root) => ({
          branch: message.query.branch ?? "",
          root,
        })),
      );
      if (deny) {
        return respondTypedError<GraphQueryResult>(message.requestId, deny);
      }
    }

    try {
      this.#assertRoutedAuthority(session);
      return {
        type: "response",
        requestId: message.requestId,
        ok: await this.evaluateGraphQuery(
          message.space,
          message.query,
          aclEngine,
          undefined,
          {
            principal: session.principal,
            sessionId: message.sessionId,
            // Stage A (OW17's wire leg): an admitted session's snapshots
            // carry their instance key (it may name two instances of one
            // doc); every other session's result is byte-identical.
            ...(session.leaseHolderReads === true
              ? { keyedSnapshots: true }
              : {}),
          },
        ),
      };
    } catch (error) {
      return respondTypedError<GraphQueryResult>(
        message.requestId,
        toError(
          "QueryError",
          describeFailure(error),
        ),
      );
    }
  }

  async operationFieldQuery(
    message: OperationFieldQueryRequest,
  ): Promise<ResponseMessage<OperationFieldQueryResult>> {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<OperationFieldQueryResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    try {
      const engine = await this.#openEngine(message.space);
      const deny = this.#authorizeCurrentSessionWithEngine(
        engine,
        message.space,
        message.sessionId,
        session,
        "READ",
      );
      if (deny) {
        return respondTypedError<OperationFieldQueryResult>(
          message.requestId,
          deny,
        );
      }
      const denyForeign = this.#denyForeignServingScopedRead(
        message.space,
        session,
        [{ id: message.query.id, scope: message.query.scope }],
      );
      if (denyForeign) {
        return respondTypedError<OperationFieldQueryResult>(
          message.requestId,
          denyForeign,
        );
      }
      const field = Engine.queryOperationField(engine, {
        ...message.query,
        principal: session.principal,
        sessionId: message.sessionId,
      });
      if (field.reset === true) {
        operationResetCount.add(1, { source: "query", codec: field.codec! });
      }
      return {
        type: "response",
        requestId: message.requestId,
        ok: {
          serverSeq: Engine.serverSeq(engine),
          field,
        },
      };
    } catch (error) {
      return respondTypedError<OperationFieldQueryResult>(
        message.requestId,
        toError(
          error instanceof Engine.ProtocolError ? error.name : "QueryError",
          describeFailure(error),
        ),
      );
    }
  }

  async listEntityIds(
    message: EntityIdListRequest,
  ): Promise<ResponseMessage<EntityIdListResult>> {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<EntityIdListResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }

    try {
      const engine = await this.#openEngine(message.space);
      const deny = this.#authorizeCurrentSessionWithEngine(
        engine,
        message.space,
        message.sessionId,
        session,
        "READ",
      );
      if (deny) {
        return respondTypedError<EntityIdListResult>(message.requestId, deny);
      }

      const serverSeq = Engine.serverSeq(engine);
      if (
        message.expectedServerSeq !== undefined &&
        message.expectedServerSeq !== serverSeq
      ) {
        return respondTypedError<EntityIdListResult>(
          message.requestId,
          toError(
            "SnapshotChangedError",
            `entity identifier snapshot changed from server sequence ${message.expectedServerSeq} to ${serverSeq}`,
          ),
        );
      }

      if (
        message.after === undefined && message.limit === undefined &&
        message.expectedServerSeq === undefined
      ) {
        const ids = Engine.listEntityIdPage(engine, {
          limit: MAX_ENTITY_ID_PAGE_SIZE + 1,
        });
        if (ids.length > MAX_ENTITY_ID_PAGE_SIZE) {
          return respondTypedError<EntityIdListResult>(
            message.requestId,
            toError(
              "ProtocolError",
              `unpaginated entity identifier listing exceeds ${MAX_ENTITY_ID_PAGE_SIZE} entries; use pagination`,
            ),
          );
        }
        return {
          type: "response",
          requestId: message.requestId,
          ok: {
            serverSeq,
            ids,
          },
        };
      }

      const limit = Math.min(
        message.limit ?? MAX_ENTITY_ID_PAGE_SIZE,
        MAX_ENTITY_ID_PAGE_SIZE,
      );
      const rows = Engine.listEntityIdPage(engine, {
        after: message.after,
        limit: limit + 1,
      });
      const ids = rows.slice(0, limit);
      const nextAfter = rows.length > limit ? ids.at(-1) : undefined;

      return {
        type: "response",
        requestId: message.requestId,
        ok: {
          serverSeq,
          ids,
          ...(nextAfter === undefined ? {} : { nextAfter }),
        },
      };
    } catch (error) {
      return respondTypedError<EntityIdListResult>(
        message.requestId,
        toError(
          "QueryError",
          describeFailure(error),
        ),
      );
    }
  }

  /**
   * Returns `message` reading and writing the branch its session is of
   * wherever it names none (`SessionDescriptor.branch`). A message of a
   * session of the default branch, or of no session, is returned as it is.
   */
  withSessionBranch<Message extends ClientMessage | RejectedClientMessage>(
    message: Message,
  ): Message {
    if (
      message.type !== "transact" && message.type !== "graph.query" &&
      message.type !== "op.query" && message.type !== "session.watch.set" &&
      message.type !== "session.watch.add" && message.type !== "history.list"
    ) return message;
    // This runs for every such message, so it reads the registry without
    // the pruning pass a `get()` makes over every session.
    const branch = this.#sessions.peek(message.space, message.sessionId)
      ?.branch;
    if (branch === undefined) return message;
    switch (message.type) {
      case "transact":
        return {
          ...message,
          commit: {
            ...message.commit,
            branch: message.commit.branch ?? branch,
          },
        };
      case "graph.query":
      case "op.query":
        return {
          ...message,
          query: { ...message.query, branch: message.query.branch ?? branch },
        };
      case "session.watch.set":
      case "session.watch.add":
        return {
          ...message,
          watches: message.watches.map((watch) => ({
            ...watch,
            query: { ...watch.query, branch: watch.query.branch ?? branch },
          })),
        };
      case "history.list":
        return { ...message, branch: message.branch ?? branch };
    }
  }

  /**
   * Returns the refusal of `message`, a request the server serves on the
   * default branch alone, where its session is of another branch. Served for
   * such a session, the request would read or change the space itself rather
   * than the branch. Returns `undefined` for a session of the default
   * branch. A SQLite query is not such a request: it reads the space's
   * database as it stands, no branch holding a copy of one.
   */
  branchSessionRefusal(
    message: DefaultBranchRequest,
  ): ResponseMessage<never> | undefined {
    const branch = this.#sessions.get(message.space, message.sessionId)
      ?.branch;
    return branch === undefined ? undefined : respondTypedError<never>(
      message.requestId,
      toError(
        "ProtocolError",
        `\`${message.type}\` is served on a space's default branch only, ` +
          `and this session is of the branch ${JSON.stringify(branch)}`,
      ),
    );
  }

  /**
   * Serves a request about a space's branches or its history
   * (04-protocol.md §4.3.8): reading either needs the session's READ
   * capability, forking or deleting a branch its WRITE capability, and
   * restoring the default branch its OWNER capability.
   */
  async branchRequest(
    message:
      | BranchCreateRequest
      | BranchDeleteRequest
      | BranchListRequest
      | HistoryListRequest
      | BranchRestoreRequest,
  ): Promise<
    ResponseMessage<
      | BranchCreateResult
      | BranchDeleteResult
      | BranchListResult
      | HistoryListResult
      | BranchRestoreResult
    >
  > {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    const requirement: Capability = message.type === "branch.restore"
      ? "OWNER"
      : message.type === "branch.create" || message.type === "branch.delete"
      ? "WRITE"
      : "READ";
    try {
      const engine = await this.#openEngine(message.space);
      const deny = this.#authorizeCurrentSessionWithEngine(
        engine,
        message.space,
        message.sessionId,
        session,
        requirement,
      );
      if (deny) return respondTypedError(message.requestId, deny);
      const respond = <Result extends FabricValue>(
        result: Result,
      ): ResponseMessage<Result> => ({
        type: "response",
        requestId: message.requestId,
        ok: result,
      });
      switch (message.type) {
        case "branch.create": {
          const refused = refusedBranchName(message.name);
          if (refused !== undefined) throw new Error(refused);
          const branch = Engine.createBranch(engine, message.name, {
            parentBranch: message.parentBranch,
            forkSeq: message.forkSeq,
          });
          return respond({ serverSeq: Engine.serverSeq(engine), branch });
        }
        case "branch.delete":
          Engine.deleteBranch(engine, message.name);
          return respond({ serverSeq: Engine.serverSeq(engine) });
        case "branch.list":
          return respond({
            serverSeq: Engine.serverSeq(engine),
            branches: Engine.listBranches(engine),
          });
        case "history.list":
          return respond({
            serverSeq: Engine.serverSeq(engine),
            commits: listCommits(engine, {
              branch: message.branch,
              before: message.before,
              limit: message.limit,
            }),
          });
        case "branch.restore": {
          // A branch other than the default is computed by the client that
          // opened it, so its documents and their labels are that client's
          // word, which a restore would write onto the default branch. Only
          // the default branch's own history is restored from; what a
          // restore may admit is ruled in commonfabric/specs pull request 105.
          if (
            message.source !== undefined && message.source !== DEFAULT_BRANCH
          ) {
            throw new Error(
              "a restore is served from the default branch's own history " +
                "only",
            );
          }
          const commit = await this.#restoreDefaultBranch(
            message.space,
            message,
          );
          return respond({
            serverSeq: Engine.serverSeq(engine),
            ...(commit === undefined ? {} : { seq: commit.seq }),
          });
        }
      }
    } catch (error) {
      return respondTypedError(
        message.requestId,
        toError("QueryError", describeFailure(error)),
      );
    }
  }

  /**
   * Helper for `branchRequest()`, which restores the default branch of
   * `space` and tells the space's sessions and its serving loop of every
   * document the restore wrote.
   */
  async #restoreDefaultBranch(
    space: string,
    from: { source?: BranchName; sourceSeq?: number },
  ): Promise<Engine.AppliedCommit | undefined> {
    return await this.#withSpacePublicationLock(space, async () => {
      const engine = await this.#openEngine(space);
      Engine.refuseDeletedSpace(engine);
      const commit = restoreBranch(engine, {
        space,
        source: from.source,
        sourceSeq: from.sourceSeq,
        sessionId: this.#directSessionId,
        localSeq: ++this.#directLocalSeq,
      });
      if (commit === undefined) return undefined;
      const writes = commit.revisions.map((revision) => ({
        id: revision.id,
        scopeKey: revision.scopeKey as ScopeKey,
      }));
      this.markSpaceDirty(
        space,
        writes.map((write) => toDirtyKey(write.id, write.scopeKey)),
      );
      this.#notifyCommitAdmitted({
        space,
        seq: commit.seq,
        class: "system",
        sessionId: this.#directSessionId,
        writes,
      });
      return commit;
    });
  }

  async entityIdExists(
    message: EntityIdLookupRequest,
  ): Promise<ResponseMessage<EntityIdLookupResult>> {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<EntityIdLookupResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }

    try {
      const engine = await this.#openEngine(message.space);
      const deny = this.#authorizeCurrentSessionWithEngine(
        engine,
        message.space,
        message.sessionId,
        session,
        "READ",
      );
      if (deny) {
        return respondTypedError<EntityIdLookupResult>(message.requestId, deny);
      }

      return {
        type: "response",
        requestId: message.requestId,
        ok: {
          serverSeq: Engine.serverSeq(engine),
          exists: Engine.entityIdExists(engine, message.id),
        },
      };
    } catch (error) {
      return respondTypedError<EntityIdLookupResult>(
        message.requestId,
        toError(
          "QueryError",
          describeFailure(error),
        ),
      );
    }
  }

  /** Lists live authenticated views for the co-hosted execution planner,
   * the views of `excludePrincipal`'s serving sessions
   * (`isServingSessionOf()`) left out. */
  viewInterestsForSpace(
    space: string,
    options: { excludePrincipal?: string } = {},
  ): readonly SessionViewInterest[] {
    return this.#sessions.sessionsForSpace(space).flatMap((session) => {
      if (
        isServingSessionOf(session, options.excludePrincipal)
      ) return [];
      return session.views.map((view) => ({
        handle: {
          sessionId: session.id,
          sessionEpoch: session.viewEpoch,
          viewEpoch: session.viewEpochs.get(view.id)!,
          viewId: view.id,
          revision: view.revision,
        },
        principal: session.principal,
        ...(session.servingOwn === true ? { servingOwn: true as const } : {}),
        ...(session.notDemand === true ? { notDemand: true as const } : {}),
        attached: session.ownerConnectionId !== null,
        view,
        selectionGeneration: session.viewSelections.get(view.id)?.generation,
      }));
    });
  }

  /** Installs delivery roots for a still-current view under its READ authority. */
  async setViewSelection(space: string, handle: SessionViewHandle, selection: {
    generation: number;
    settled?: true;
    delivery: readonly ViewQuery[];
    eligibleActions?: readonly string[];
    pieces?: ViewPlan["pieces"];
    inputs?: ViewPlan["inputs"];
    producers?: ViewPlan["producers"];
    errors?: ViewPlan["errors"];
  }): Promise<boolean> {
    selection = cloneIfNecessary(selection, { frozen: false });
    return await this.#withSpacePublicationLock(space, async () => {
      const session = this.#sessions.get(space, handle.sessionId);
      const current = () =>
        session !== null &&
        this.#sessions.get(space, handle.sessionId) === session &&
        session.viewEpoch === handle.sessionEpoch &&
        session.viewEpochs.get(handle.viewId) === handle.viewEpoch &&
        session.views.some((view) =>
          view.id === handle.viewId && view.revision === handle.revision
        );
      if (!current()) return false;
      if (
        !Number.isSafeInteger(selection.generation) ||
        selection.generation < 0 ||
        selection.delivery.some((query) => parseViewQuery(query) === null)
      ) {
        throw new Error("Invalid view selection");
      }
      const engine = await this.#openEngine(space);
      if (
        !current() || this.#authorizeCurrentSessionWithEngine(
          engine,
          space,
          handle.sessionId,
          session!,
          "READ",
        )
      ) return false;
      const denyForeign = this.#denyForeignServingScopedRead(
        space,
        session!,
        watchReadRoots(selection.delivery.map((query, index) => ({
          id: `selection:${index}`,
          kind: "graph" as const,
          query,
        }))),
      );
      if (denyForeign) return false;
      // A selection delivering what the view's current one delivers changes
      // only what the client may run or adopt: its support graphs stand, and
      // the next frame carries the plans. One that delivers differently is
      // resolved to its schema and graph closure first, so a failed selection
      // leaves the session's existing delivery intact, and then rebuilds the
      // graphs and diffs against the session's delivery state. The roots the
      // current selection delivers were resolved when it was installed, so
      // only the roots it does not deliver are resolved here
      // (`deliveryToResolve`).
      const deliveryKeys = deliveryRootKeys(selection.delivery);
      const sameDelivery = (
        previous: ReturnType<SessionState["viewSelections"]["get"]>,
      ) => {
        if (previous === undefined || previous.revision !== handle.revision) {
          return false;
        }
        const previousKeys = deliveryRootKeys(previous.delivery);
        return previousKeys.size === deliveryKeys.size &&
          isSubset(previousKeys, deliveryKeys);
      };
      const installed = session!.viewSelections.get(handle.viewId);
      let resolved: Awaited<ReturnType<Server["evaluateWatchSet"]>> | undefined;
      if (!sameDelivery(installed)) {
        // The selection holds the space's publication lock, so where the
        // server walks in slices its resolution gives up the thread between
        // them, and is given up once its session is gone, as a watch
        // request's walk is, or the selection is no longer current.
        const sliced = this.#beginSlicedWalk(session!, () => {
          if (!current()) {
            throw new WalkGivenUp(
              toError("SessionError", "View selection is no longer current"),
            );
          }
        });
        try {
          resolved = await this.evaluateWatchSet(
            space,
            deliveryToResolve(
              selection.delivery,
              installed?.revision === handle.revision ? installed : undefined,
            ).map((query, index) => ({
              id: `selection:${index}`,
              kind: "graph" as const,
              query,
            })),
            engine,
            this.#sessionScopeIdentity(session!),
            {
              operation: "view.selection",
              cause: "selection",
              part: "selection",
              views: session!.views.length,
            },
            sliced,
          );
        } catch (error) {
          if (error instanceof WalkGivenUp) return false;
          throw error;
        }
        if (!current()) return false;
        if (sliced?.began !== undefined && sliced.turns > 0) {
          // The session was admitted before the walk first gave up the
          // thread, and the selection is installed only while it still is.
          if (
            this.#authorizeCurrentSessionWithEngine(
              engine,
              space,
              handle.sessionId,
              session!,
              "READ",
            )
          ) return false;
          this.#catchUpSlicedWalk(session!, resolved, sliced.began);
        }
      }
      this.#assertRoutedAuthority(session!);
      const previous = session!.viewSelections.get(handle.viewId);
      if (
        previous !== undefined && selection.generation <= previous.generation
      ) {
        return selection.generation === previous.generation &&
          valueEqualByWalk(previous, {
            ...selection,
            revision: handle.revision,
          });
      }
      session!.viewSelections.set(handle.viewId, {
        ...selection,
        revision: handle.revision,
      });
      // A delivery that only grew extends the view's support graph on the
      // next pass, and a view's first selection grows it from nothing, by
      // the graphs its resolution above walked while the space stands
      // where it stood then. A delivery that dropped a root rebuilds the
      // support graphs over the demand graphs the session holds, and diffs
      // the departed documents out, as does one that replaces a selection
      // of another revision, whose roots the support graphs may still hold.
      session!.viewSupportResolved = undefined;
      if (sameDelivery(previous)) {
        session!.viewPlansPending = true;
      } else {
        if (previous === undefined) {
          session!.viewSupportGrown = true;
          session!.viewSupportResolved = resolved;
        } else if (
          previous.revision === handle.revision &&
          isSubset(deliveryRootKeys(previous.delivery), deliveryKeys)
        ) {
          session!.viewSupportGrown = true;
        } else {
          session!.viewSupportReplaced = true;
        }
        session!.viewPlansPending = true;
      }
      this.markSpaceDirty(space, []);
      return true;
    });
  }

  /**
   * Publishes eligibility only with the document frame that supplies its
   * inputs; the frame carries the plans a changed selection, or a change of
   * whether a serving loop serves the space (`setSpaceUnserved()`), owed.
   */
  #attachViewPlans(session: SessionState, sync: SessionSync): void {
    session.viewPlansPending = false;
    const unserved = this.#unservedSpaces.get(session.space);
    sync.viewPlans = session.views.map((view) => {
      const selection = session.viewSelections.get(view.id);
      return {
        id: view.id,
        revision: view.revision,
        generation: selection?.generation ?? 0,
        ...(selection?.settled === true ? { settled: true as const } : {}),
        ...(unserved === undefined ? {} : { unserved }),
        eligibleActions: [...(selection?.eligibleActions ?? [])],
        pieces: [...(selection?.pieces ?? [])],
        inputs: [...(selection?.inputs ?? [])],
        producers: [...(selection?.producers ?? [])],
        errors: [...(selection?.errors ?? [])],
      };
    });
  }

  /**
   * Evaluates demand independently from delivery-only supporting roots.
   * `context` names the operation and cause each evaluation's slow-query
   * entry records. With `sliced`, both evaluations walk in slices, as
   * `evaluateWatchSet()` does.
   */
  async #evaluateViewWatchSet(
    session: SessionState,
    watches: readonly WatchSpec[],
    views: readonly ViewInterest[],
    context: WatchEvaluationContext,
    engine?: Engine.Engine,
    sliced?: SlicedWalk,
  ) {
    this.#assertRoutedAuthority(session);
    engine ??= await this.#openEngine(session.space);
    this.#assertRoutedAuthority(session);
    const identity = { principal: session.principal, sessionId: session.id };
    const renderWatches = views.length === 0
      ? [...watches]
      : [...watches, ...viewWatches(views)].map((watch, index) => ({
        ...watch,
        id: `view-demand:${index}`,
      }));
    const demand = await this.evaluateWatchSet(
      session.space,
      renderWatches,
      engine,
      identity,
      { ...context, part: "demand", views: views.length },
      sliced,
    );
    const selected = this.#viewSupportWatches(session, views);
    const delivery = selected.length === 0
      ? demand
      : await this.evaluateWatchSet(
        session.space,
        selected,
        engine,
        identity,
        { ...context, part: "support", views: views.length },
        sliced,
      );
    const graphs = new Map([...demand.graphs].map(([key, graph]) => [
      views.length === 0 ? key : `view-demand:${key}`,
      graph,
    ]));
    if (delivery !== demand) {
      for (const [key, graph] of delivery.graphs) {
        graphs.set(`view-support:${key}`, graph);
      }
    }
    return {
      ...delivery,
      graphs,
      entities: this.#entriesFromGraphs(graphs.values(), identity),
      demandGraphs: demand.graphs,
      demandEntities: demand.entities,
    };
  }

  /**
   * Rebuilds a view session's support graphs from the planner's current
   * selections over the demand graphs the session holds, after refreshing
   * those by `dirtyIds`, the batch the pass would otherwise have refreshed
   * incrementally: the full evaluation's result for a session whose
   * delivery dropped a root, without walking its demand again.
   */
  async #reevaluateViewSupport(
    session: SessionState,
    dirtyIds: ReadonlySet<string> | undefined,
  ) {
    this.#assertRoutedAuthority(session);
    const engine = await this.#openEngine(session.space);
    this.#assertRoutedAuthority(session);
    const identity = { principal: session.principal, sessionId: session.id };
    if (dirtyIds !== undefined && dirtyIds.size > 0) {
      for (const graph of session.viewDemandGraphs.values()) {
        refreshTrackedGraph(session.space, engine, graph, dirtyIds);
      }
    }
    const demandGraphs = session.viewDemandGraphs;
    const selected = this.#viewSupportWatches(session, session.views);
    const delivery = selected.length === 0
      ? undefined
      : await this.evaluateWatchSet(
        session.space,
        selected,
        engine,
        identity,
        {
          operation: "session.watch.refresh",
          cause: "support-replaced",
          part: "support",
          views: session.views.length,
        },
      );
    const graphs = new Map([...demandGraphs].map(([key, graph]) => [
      `view-demand:${key}`,
      graph,
    ]));
    for (const [key, graph] of delivery?.graphs ?? []) {
      graphs.set(`view-support:${key}`, graph);
    }
    return {
      serverSeq: delivery?.serverSeq ?? Engine.serverSeq(engine),
      graphs,
      entities: this.#entriesFromGraphs(graphs.values(), identity),
      demandGraphs,
      demandEntities: this.#entriesFromGraphs(demandGraphs.values(), identity),
    };
  }

  /** The delivery-only watches the planner's current selections give views. */
  #viewSupportWatches(
    session: SessionState,
    views: readonly ViewInterest[],
  ): WatchSpec[] {
    const selected: WatchSpec[] = [];
    for (const view of views) {
      const selection = session.viewSelections.get(view.id);
      if (selection?.revision !== view.revision) continue;
      for (const [index, query] of selection.delivery.entries()) {
        selected.push({
          id: `view-support:${view.id}:${index}`,
          kind: "graph",
          query,
        });
      }
    }
    return selected;
  }

  /**
   * The graphs the resolution of a view's first selection left on `session`
   * (`SessionState.viewSupportResolved`), by graph key, or none once
   * anything has been committed to the space since they were walked. A
   * graph returned is the caller's to install or to move.
   */
  #resolvedViewSupport(
    session: SessionState,
    engine: Engine.Engine,
  ): ReadonlyMap<string, TrackedGraphState> {
    const resolved = session.viewSupportResolved;
    return resolved !== undefined &&
        resolved.serverSeq === Engine.serverSeq(engine)
      ? resolved.graphs
      : new Map();
  }

  /**
   * Replaces the watches and views of a session that already holds view
   * graphs, by moving its demand graphs to the replacement's ordinary and
   * rendered roots and its support graphs to the planner's selections for
   * the replacement's views (`#moveWatchGraphs()`). What it returns is what
   * `#evaluateViewWatchSet()` returns for the same request, and only the
   * roots the replacement adds and documents awaiting refresh are walked.
   * `context` names the operation and cause its slow-query entries record.
   * `sliced` reaches the whole evaluation it falls back to, and nothing else.
   */
  async #replaceViewWatchSet(
    session: SessionState,
    watches: readonly WatchSpec[],
    views: readonly ViewInterest[],
    context: WatchEvaluationContext,
    engine?: Engine.Engine,
    sliced?: SlicedWalk,
  ) {
    this.#assertRoutedAuthority(session);
    engine ??= await this.#openEngine(session.space);
    this.#assertRoutedAuthority(session);
    const dirtyIds = this.#dirtyDocsBySpace.get(session.space);
    if (this.#dirtySpaces.has(session.space) && dirtyIds === undefined) {
      return await this.#evaluateViewWatchSet(
        session,
        watches,
        views,
        context,
        engine,
        sliced,
      );
    }
    const startedAt = performance.now();
    const renderWatches = [...watches, ...viewWatches(views)];
    const selected = this.#viewSupportWatches(session, views);
    const previousSupport = new Map<string, TrackedGraphState>();
    for (const [key, graph] of session.graphs) {
      if (key.startsWith("view-support:")) {
        previousSupport.set(key.slice("view-support:".length), graph);
      }
    }
    // A first selection's support the session has yet to install moves
    // like a graph it holds: to the roots the request's views keep.
    for (const [key, graph] of this.#resolvedViewSupport(session, engine)) {
      if (!previousSupport.has(key)) previousSupport.set(key, graph);
    }
    const identity = { principal: session.principal, sessionId: session.id };
    const demandAttribution = createRootAttribution();
    const demandGraphs = this.#moveWatchGraphs(
      session,
      engine,
      renderWatches,
      session.viewDemandGraphs,
      demandAttribution,
      dirtyIds,
    );
    recordSlowQueryDuration(context.operation, session.space, startedAt, {
      watches: renderWatches.length,
      ...watchEvaluationDetails(identity, {
        ...context,
        part: "demand",
        views: views.length,
      }),
      ...demandAttribution,
    });
    const supportStartedAt = performance.now();
    const supportAttribution = createRootAttribution();
    const supportGraphs = this.#moveWatchGraphs(
      session,
      engine,
      selected,
      previousSupport,
      supportAttribution,
      dirtyIds,
    );
    recordSlowQueryDuration(
      context.operation,
      session.space,
      supportStartedAt,
      {
        watches: selected.length,
        ...watchEvaluationDetails(identity, {
          ...context,
          part: "support",
          views: views.length,
        }),
        ...supportAttribution,
      },
    );
    const graphs = new Map<string, TrackedGraphState>();
    for (const [key, graph] of demandGraphs) {
      graphs.set(`view-demand:${key}`, graph);
    }
    for (const [key, graph] of supportGraphs) {
      graphs.set(`view-support:${key}`, graph);
    }
    return {
      serverSeq: Engine.serverSeq(engine),
      graphs,
      entities: this.#entriesFromGraphs(graphs.values(), identity),
      demandGraphs,
      demandEntities: this.#entriesFromGraphs(demandGraphs.values(), identity),
    };
  }

  /**
   * Extends ordinary demand while retaining the view's rendered and support
   * graphs. A support growth a planner selection owes the session
   * (`SessionState.viewSupportGrown`) is made here too, so that the plans the
   * answer carries come with the documents they select. With `sliced`, the
   * walks of the added roots and of the growth give up the thread between
   * slices, as `evaluateWatchSet()`'s do.
   */
  async #extendViewWatchSet(
    session: SessionState,
    watches: readonly WatchSpec[],
    engine?: Engine.Engine,
    sliced?: SlicedWalk,
  ) {
    this.#assertRoutedAuthority(session);
    engine ??= await this.#openEngine(session.space);
    this.#assertRoutedAuthority(session);
    const existing = new Set(session.watches.map((watch) => watch.id));
    const added = watches.filter((watch) => !existing.has(watch.id));
    if (sliced !== undefined) {
      sliced.began ??= { engine, seq: Engine.serverSeq(engine) };
    }
    const { graphs: demandGraphs } = sliced === undefined
      ? this.#extendWatchGraphs(
        session,
        engine,
        added,
        session.viewDemandGraphs,
      )
      : await this.#extendWatchGraphsInSlices(
        session,
        engine,
        added,
        session.viewDemandGraphs,
        sliced,
      );
    let graphs = new Map(session.graphs);
    for (const [key, graph] of demandGraphs) {
      graphs.set(`view-demand:${key}`, graph);
    }
    // The plans describe the selections as they stand, so an answer that
    // carries a growth first brings the session's graphs to the documents
    // awaiting the next pass, as a replacement does: what a changed document
    // now reaches comes with the plans. The batch stays for the pass and
    // for the other sessions. A batch that names no documents cannot be
    // applied here, and the pass that evaluates the session whole delivers
    // what it changed.
    const dirtyIds = this.#dirtyDocsBySpace.get(session.space);
    if (
      session.viewSupportGrown && dirtyIds !== undefined && dirtyIds.size > 0
    ) {
      for (const [key, graph] of demandGraphs) {
        const refreshed = cloneTrackedGraphState(engine, graph);
        refreshTrackedGraph(session.space, engine, refreshed, dirtyIds);
        demandGraphs.set(key, refreshed);
        graphs.set(`view-demand:${key}`, refreshed);
      }
      for (const [key, graph] of graphs) {
        if (!key.startsWith("view-support:")) continue;
        const refreshed = cloneTrackedGraphState(engine, graph);
        refreshTrackedGraph(session.space, engine, refreshed, dirtyIds);
        graphs.set(key, refreshed);
      }
    }
    if (session.viewSupportGrown) {
      graphs = sliced === undefined
        ? this.#extendWatchGraphs(
          session,
          engine,
          this.#viewSupportWatches(session, session.views),
          graphs,
          (groupKey) => `view-support:${groupKey}`,
          this.#resolvedViewSupport(session, engine),
        ).graphs
        : (await this.#extendWatchGraphsInSlices(
          session,
          engine,
          this.#viewSupportWatches(session, session.views),
          graphs,
          sliced,
          (groupKey) => `view-support:${groupKey}`,
          this.#resolvedViewSupport(session, engine),
        )).graphs;
    }
    const identity = this.#sessionScopeIdentity(session);
    return {
      serverSeq: Engine.serverSeq(engine),
      graphs,
      entities: this.#entriesFromGraphs(graphs.values(), identity),
      demandGraphs,
      demandEntities: this.#entriesFromGraphs(demandGraphs.values(), identity),
    };
  }

  /**
   * Replaces a session's watches. `publish`, when given, receives a successful
   * response in the step that records its documents as delivered
   * (`PublishFrame`).
   */
  async watchSet(
    message: WatchSetRequest,
    publish?: PublishFrame<ResponseMessage<WatchSetResult>>,
  ): Promise<ResponseMessage<WatchSetResult>> {
    if (
      message.views !== undefined ||
      this.options.watchWalkYield !== undefined ||
      (this.#sessions.get(message.space, message.sessionId)?.views.length ??
          0) > 0
    ) {
      return await this.#withSpacePublicationLock(
        message.space,
        () => this.#watchSet(message, "replace", publish),
      );
    }
    return await this.#watchSet(message, "replace", publish);
  }

  /**
   * Removes the named watches from a session and answers with the difference
   * between what the session was delivered and the union that remains.
   * `publish`, when given, receives a successful response in the step that
   * records that difference as delivered (`PublishFrame`).
   */
  async watchRemove(
    message: WatchRemoveRequest,
    publish?: PublishFrame<ResponseMessage<WatchSetResult>>,
  ): Promise<ResponseMessage<WatchSetResult>> {
    const startedAt = performance.now();
    try {
      return await this.#watchRemove(message, publish);
    } finally {
      timing.time(startedAt, "memory", "watchRemove", "total");
    }
  }

  /**
   * Helper for watchRemove(), which releases the removed watches' roots from
   * the session's graphs, retracting what nothing else reaches, and walks
   * nothing a remaining watch already reaches. A session that holds views,
   * or one marked for a full re-evaluation, replaces its watch set with the
   * remaining watches instead, which walks every one of them.
   */
  async #watchRemove(
    message: WatchRemoveRequest,
    publish?: PublishFrame<ResponseMessage<WatchSetResult>>,
  ): Promise<ResponseMessage<WatchSetResult>> {
    // Read when the request runs, which for a session with views is once the
    // publication lock is held.
    const remaining = (): WatchSetRequest => {
      const removed = new Set(message.watchIds);
      return {
        type: "session.watch.set",
        requestId: message.requestId,
        space: message.space,
        sessionId: message.sessionId,
        watches: (this.#sessions.get(message.space, message.sessionId)
          ?.watches ?? []).filter((watch) => !removed.has(watch.id)),
      };
    };
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session !== null && session.views.length > 0) {
      return await this.#withSpacePublicationLock(
        message.space,
        () => this.#watchSet(remaining(), "remove", publish),
      );
    }
    if (session === null || session.forceFullResync) {
      // The request evaluates the watches that remain whole, in slices where
      // the server walks in slices, which it does under the lock.
      return this.options.watchWalkYield === undefined
        ? await this.#watchSet(remaining(), "remove", publish)
        : await this.#withSpacePublicationLock(
          message.space,
          () => this.#watchSet(remaining(), "remove", publish),
        );
    }
    return await this.#removeWatchesByRelease(message, session, publish);
  }

  /**
   * Helper for `#watchRemove()`, which releases the removed watches' roots
   * from the graphs tracking them (`releaseTrackedRoots`): what no remaining
   * root or link keeps retires and is retracted, a root a retired record
   * had covered is walked again on its own, and a graph with no root left
   * is dropped. Nothing else is walked.
   */
  async #removeWatchesByRelease(
    message: WatchRemoveRequest,
    session: SessionState,
    publish?: PublishFrame<ResponseMessage<WatchSetResult>>,
  ): Promise<ResponseMessage<WatchSetResult>> {
    const aclEngine = this.#aclMode() === "off"
      ? undefined
      : await this.#openEngine(message.space);
    {
      const deny = aclEngine === undefined
        ? await this.#offModeAuthorization()
        : this.#authorizeCurrentSessionWithEngine(
          aclEngine,
          message.space,
          message.sessionId,
          session,
          "READ",
        );
      if (deny) {
        return respondTypedError<WatchSetResult>(message.requestId, deny);
      }
    }
    try {
      const startedAt = performance.now();
      const engine = aclEngine ?? await this.#openEngine(message.space);
      this.#assertRoutedAuthority(session);
      // Resume can share watch containers with an older registry object. Only
      // the current registry object may publish into those containers.
      if (this.#sessions.get(message.space, message.sessionId) !== session) {
        return respondTypedError<WatchSetResult>(
          message.requestId,
          toError("SessionError", "Unknown session for space"),
        );
      }
      const removedIds = new Set(message.watchIds);
      const removedWatches = session.watches.filter((watch) =>
        removedIds.has(watch.id)
      );
      if (removedWatches.length === 0) {
        const serverSeq = Engine.serverSeq(engine);
        return {
          type: "response",
          requestId: message.requestId,
          ok: {
            serverSeq,
            sync: {
              type: "sync",
              fromSeq: session.lastSyncedSeq,
              toSeq: serverSeq,
              upserts: [],
              removes: [],
            },
          },
        };
      }
      const remaining = session.watches.filter((watch) =>
        !removedIds.has(watch.id)
      );
      const identity = this.#sessionScopeIdentity(session);
      const remainingGroups = watchGraphGroups(remaining, identity);
      const graphs = new StagedMap(session.graphs);
      const graphCommits: Array<() => void> = [];
      const attribution = createRootAttribution();
      // The graphs the release walked roots of again, whose crossings the
      // session may not have been told of.
      const touchedGraphs: TrackedGraphState[] = [];
      // Those same graphs by key, as the release has left them so far.
      const stagedGraphs = new Map<string, TrackedGraphState>();
      const updates = new Map<string, SessionCacheEntry>();
      const removes = new Map<string, SessionCacheEntry>();
      const changedInterests = new Set<string>();
      for (
        const { key: graphKey, branch, query: removedQuery }
          of watchGraphGroups(
            removedWatches,
            identity,
          ).values()
      ) {
        const existing = graphs.get(graphKey);
        if (existing === undefined) continue;
        // A session holds one graph over a branch for each identity its
        // roots are walked under, so a document this graph lets go of can be
        // one another still tracks. Only what no other graph of the session
        // over the branch tracks is retracted.
        const trackedElsewhere = (docKey: QueryDocKey): boolean => {
          for (const [otherKey, other] of graphs) {
            if (otherKey === graphKey || other.branch !== branch) continue;
            if ((stagedGraphs.get(otherKey) ?? other).tracker.has(docKey)) {
              return true;
            }
          }
          return false;
        };
        const retract = (docKey: QueryDocKey) => {
          const { id, scopeKey } = fromDocKey(docKey);
          changedInterests.add(toDirtyKey(id, scopeKey));
          if (trackedElsewhere(docKey)) return;
          const entry = session.entities.get(
            cacheKeyForEntity(branch, id, scopeKey),
          );
          if (entry !== undefined) {
            removes.set(cacheKeyForEntity(branch, id, scopeKey), entry);
          }
        };
        const remainingGroup = remainingGroups.get(graphKey);
        if (remainingGroup === undefined) {
          for (const docKey of existing.entities.keys()) retract(docKey);
          for (const [key] of existing.missed) {
            const { id, scopeKey } = fromDocKey(key as QueryDocKey);
            changedInterests.add(toDirtyKey(id, scopeKey));
          }
          graphs.delete(graphKey);
          continue;
        }
        // A root two watches share stays while either does.
        const kept = new Set(rootReferrersOf(
          message.space,
          remainingGroup.query.roots,
          identity,
        ));
        const released = rootReferrersOf(
          message.space,
          removedQuery.roots,
          identity,
        ).filter((referrer) => !kept.has(referrer));
        if (released.length === 0) continue;
        const staged = stageTrackedGraphState(engine, existing);
        graphCommits.push(staged.commit);
        touchedGraphs.push(staged.value);
        stagedGraphs.set(graphKey, staged.value);
        const result = releaseTrackedRoots(
          message.space,
          engine,
          staged.value,
          released,
        );
        foldRootAttribution(attribution, result.stats);
        for (const [docKey, entity] of result.updates) {
          const { scopeKey } = fromDocKey(docKey);
          const entry = toCacheEntry(entity, identity, scopeKey);
          updates.set(
            cacheKeyForEntity(entry.branch, entry.id, entry.scopeKey),
            entry,
          );
          changedInterests.add(toDirtyKey(entry.id, entry.scopeKey));
        }
        for (const docKey of result.removed) retract(docKey);
        for (const key of result.changedMisses) {
          const { id, scopeKey } = fromDocKey(key as QueryDocKey);
          changedInterests.add(toDirtyKey(id, scopeKey));
        }
      }
      const upserts: SessionCacheEntry[] = [];
      for (const [key, entry] of updates) {
        if (!sameSnapshot(session.entities.get(key), entry)) {
          upserts.push(entry);
        }
      }
      // Stage A (OW17's wire leg): a lease-holder session's frames carry
      // instance keys (see `#watchSet()`).
      const keyed = session.leaseHolderReads === true;
      const serverSeq = Engine.serverSeq(engine);
      const sync: SessionSync = {
        type: "sync",
        fromSeq: session.lastSyncedSeq,
        toSeq: serverSeq,
        upserts: upserts.toSorted(compareSyncAddress).map((entry) =>
          toWireUpsert(entry, keyed)
        ),
        removes: [...removes.values()].sort(compareSyncAddress).map((entry) =>
          toWireRemove(entry, keyed)
        ),
      };
      const newCrossings = this.#undeliveredCrossings(session, touchedGraphs);
      if (newCrossings.crossings.length > 0) {
        sync.crossings = newCrossings.crossings;
      }
      const response: ResponseMessage<WatchSetResult> = {
        type: "response",
        requestId: message.requestId,
        ok: { serverSeq, sync },
      };
      // There is no await between graph evaluation and publication.
      for (const commit of graphCommits) commit();
      graphs.commit();
      this.#markCrossingsDelivered(session, newCrossings.keys);
      this.#forgetUnfollowedCrossings(session, session.graphs.values());
      const watchIdentity = {
        principal: session.principal,
        sessionId: session.id,
      };
      session.watches = remaining;
      session.watchIndex = new Map(
        remaining.map((watch) => [watch.id, watch]),
      );
      session.operationWatches = remaining.filter((watch) =>
        watch.kind === "operation"
      );
      for (const id of removedIds) session.operationCursors.delete(id);
      session.operationTrackedIds = addOperationWatchTrackedIds(
        new Set(),
        remaining,
        watchIdentity,
      );
      // A removed operation watch's keys stay interests only while a
      // remaining watch owns them.
      for (
        const key of addOperationWatchTrackedIds(
          new Set(),
          removedWatches,
          watchIdentity,
        )
      ) {
        changedInterests.add(key);
      }
      for (const [key, entry] of updates) session.entities.set(key, entry);
      for (const key of removes.keys()) session.entities.delete(key);
      this.#reconcileTrackedInterests(session, changedInterests);
      this.#touchDemand(session);
      session.lastSyncedSeq = serverSeq;
      this.#notifyDemandChanged(message.space, "watch", session);
      recordSlowQueryDuration(
        "session.watch.remove",
        message.space,
        startedAt,
        {
          watches: message.watchIds.length,
          upserts: upserts.length,
          ...attribution,
        },
      );
      publish?.(response);
      return response;
    } catch (error) {
      // Evaluation state is staged (the session's graphs and watches are
      // assigned only on success), so a failure answers the requester.
      return respondTypedError<WatchSetResult>(
        message.requestId,
        toError(
          "QueryError",
          describeFailure(error),
        ),
      );
    }
  }

  /**
   * Helper for watchSet(), watchAdd() and watchRemove(), which stages and
   * installs one watch union. A `replace` delivers against the request's
   * holdings, or in full; an `add` merges the request's watches into the
   * session's and keeps the session's operation cursors; a `remove` keeps the
   * cursors of the watches that remain. Both an `add` and a `remove` deliver
   * against what the session was delivered.
   */
  async #watchSet(
    message: WatchSetRequest,
    mode: "replace" | "add" | "remove" = "replace",
    publish?: PublishFrame<ResponseMessage<WatchSetResult>>,
  ): Promise<ResponseMessage<WatchSetResult>> {
    const incremental = mode === "add";
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<WatchSetResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    if (incremental) {
      for (const watch of message.watches) {
        const previous = session.watches.find((candidate) =>
          candidate.id === watch.id
        );
        if (previous !== undefined && !sameWatchSpec(previous, watch)) {
          return respondTypedError<WatchSetResult>(
            message.requestId,
            toError(
              "ProtocolError",
              "session.watch.add may not replace an existing watch id",
            ),
          );
        }
      }
      message = {
        ...message,
        watches: mergeWatchesById(session.watches, message.watches),
      };
    }
    const parsedViews = parseViewInterests(message.views);
    if (
      parsedViews === null ||
      ((parsedViews?.length ?? 0) > 0 && !getServerExecutionConfig())
    ) {
      return respondTypedError<WatchSetResult>(
        message.requestId,
        toError(
          "ProtocolError",
          "View replication requires valid interests and server execution",
        ),
      );
    }
    // A view names no branch on the wire, so it is of the session's.
    const viewBranch = session.branch;
    const views = parsedViews === undefined
      ? session.views
      : viewBranch === undefined
      ? parsedViews
      : parsedViews.map((view) => ({
        ...view,
        query: { ...view.query, branch: viewBranch },
      }));
    for (const view of views) {
      const previous = session.views.find((candidate) =>
        candidate.id === view.id
      );
      if (
        previous !== undefined && (view.revision < previous.revision ||
          (view.revision === previous.revision && !valueEqual(view, previous)))
      ) {
        return respondTypedError<WatchSetResult>(
          message.requestId,
          toError("ProtocolError", "A changed view requires a newer revision"),
        );
      }
    }
    const aclEngine = this.#aclMode() === "off"
      ? undefined
      : await this.#openEngine(message.space);
    {
      const deny = aclEngine === undefined
        ? await this.#offModeAuthorization()
        : this.#authorizeCurrentSessionWithEngine(
          aclEngine,
          message.space,
          message.sessionId,
          session,
          "READ",
        );
      if (deny) {
        return respondTypedError<WatchSetResult>(message.requestId, deny);
      }
    }
    {
      // Phase 5's fail-closed twin (sync — see graphQuery's site).
      const denyForeign = this.#denyForeignServingScopedRead(
        message.space,
        session,
        watchReadRoots([...message.watches, ...viewWatches(views)]),
      );
      if (denyForeign) {
        return respondTypedError<WatchSetResult>(
          message.requestId,
          denyForeign,
        );
      }
    }
    if (
      this.#namesExplicitInstance(
        graphWatchRoots(message.watches),
      )
    ) {
      // protocol.md §2's read row: explicit entity_scope_key roots are
      // admitted for the space's serving session and the service
      // identity. Gated on the sync scan so the no-key path adds no
      // await between authorization and evaluation.
      const deny = await this.#denyExplicitInstanceReads(
        message.space,
        session,
        graphWatchRootQueries(message.watches),
      );
      if (deny) {
        return respondTypedError<WatchSetResult>(message.requestId, deny);
      }
    }

    try {
      this.#assertRoutedAuthority(session);
      const nextOperationCursors = mode === "replace"
        ? new Map<string, OpCursor>()
        : new Map(session.operationCursors);
      if (mode === "remove") {
        const kept = new Set(message.watches.map((watch) => watch.id));
        for (const id of nextOperationCursors.keys()) {
          if (!kept.has(id)) nextOperationCursors.delete(id);
        }
      }
      // An addition to a view session extends the graphs it holds; every
      // other watch set evaluates them whole.
      const extended = views.length > 0 && incremental &&
        !session.forceFullResync;
      // A session that already holds view graphs keeps them across a
      // replacement or a removal, and walks only the roots it adds.
      const moved = views.length > 0 && !incremental &&
        session.views.length > 0 && !session.forceFullResync;
      // A request evaluated whole because the session owed a full
      // evaluation is filed under that cause.
      const context: WatchEvaluationContext = {
        operation: `session.watch.${mode === "replace" ? "set" : mode}`,
        cause: session.forceFullResync || "request",
      };
      // Every caller holds the space's publication lock where the server
      // walks in slices, which is what lets a walk give up the thread.
      const sliced = this.#beginSlicedWalk(session);
      const evaluated: Awaited<ReturnType<Server["evaluateWatchSet"]>> & {
        demandGraphs?: typeof session.graphs;
        demandEntities?: typeof session.entities;
      } = views.length === 0
        ? await this.evaluateWatchSet(
          message.space,
          message.watches,
          aclEngine,
          {
            principal: session.principal,
            sessionId: message.sessionId,
          },
          { ...context, part: "demand", views: 0 },
          sliced,
        )
        : extended
        ? await this.#extendViewWatchSet(
          session,
          message.watches,
          aclEngine,
          sliced,
        )
        : moved
        ? await this.#replaceViewWatchSet(
          session,
          message.watches,
          views,
          context,
          aclEngine,
          sliced,
        )
        : await this.#evaluateViewWatchSet(
          session,
          message.watches,
          views,
          context,
          aclEngine,
          sliced,
        );
      this.#assertRoutedAuthority(session);
      if (sliced?.began !== undefined && sliced.turns > 0) {
        // The session was admitted before the walk first gave up the
        // thread, and is installed on only while it still is.
        sliced.assertWanted();
        const deny = aclEngine === undefined
          ? null
          : this.#authorizeCurrentSessionWithEngine(
            aclEngine,
            message.space,
            message.sessionId,
            session,
            "READ",
          );
        if (deny) throw new WalkGivenUp(deny);
        this.#catchUpSlicedWalk(session, evaluated, sliced.began);
      }
      const { serverSeq, graphs, entities } = evaluated;
      const demandGraphs = evaluated.demandGraphs ?? graphs;
      const demandEntities = evaluated.demandEntities ?? entities;
      // Stage A (OW17's wire leg): a session whose lease-holder read
      // exemption is live receives instance-KEYED frames — it may
      // name two instances of one (branch, id, scope), which the
      // scope name alone cannot distinguish. Every other session's
      // frames are byte-identical to before.
      const keyed = session.leaseHolderReads === true;
      // Additions and removals diff against this session's delivery state.
      // Replacements use the client's declared holdings, or supply the full
      // union when it declares none. A re-established session can therefore
      // recover missing documents without assuming that its client holds
      // them.
      const sync = mode !== "replace"
        ? buildDiffSync(
          session.entities,
          entities,
          session.lastSyncedSeq,
          serverSeq,
          undefined,
          keyed,
        )
        : message.holdings === undefined
        ? buildFullSync(
          session.entities,
          entities,
          session.seenSeq,
          serverSeq,
          keyed,
        )
        : buildDiffSync(
          holdingsToCacheEntries(
            message.holdings,
            this.#sessionScopeIdentity(session),
          ),
          entities,
          session.seenSeq,
          serverSeq,
          undefined,
          keyed,
        );
      // A replacement that declares no holdings, or holding nothing, tells
      // the client every crossing again; any other frame tells it only the
      // new ones.
      const resetCrossings = mode === "replace" &&
        (message.holdings === undefined || message.holdings.length === 0);
      const newCrossings = this.#undeliveredCrossings(
        session,
        [...graphs.values(), ...demandGraphs.values()],
        resetCrossings,
      );
      if (newCrossings.crossings.length > 0) {
        sync.crossings = newCrossings.crossings;
      }
      await this.#attachOperationFields(
        message.space,
        message.sessionId,
        sync,
        message.watches,
        nextOperationCursors,
      );
      if (
        (message.views !== undefined || views.length > 0) &&
        this.#sessions.get(message.space, message.sessionId) !== session
      ) {
        return respondTypedError<WatchSetResult>(
          message.requestId,
          toError(
            "SessionError",
            "View session was replaced during evaluation",
          ),
        );
      }
      this.#assertRoutedAuthority(session);
      const viewEpochs = new Map<string, string>();
      for (const view of views) {
        const previous = session.views.find((candidate) =>
          candidate.id === view.id
        );
        viewEpochs.set(
          view.id,
          previous?.revision === view.revision
            ? session.viewEpochs.get(view.id) ?? crypto.randomUUID()
            : crypto.randomUUID(),
        );
      }
      session.viewEpochs = viewEpochs;
      session.views = views;
      session.viewSelections = new Map(
        [...session.viewSelections].filter(([id, selection]) =>
          views.some((view) =>
            view.id === id && view.revision === selection.revision
          )
        ),
      );
      session.forceFullResync = false;
      // A full evaluation installed every view's whole support graph, so a
      // growth or a rebuild an earlier selection owed is already in it; an
      // extension made the growth and leaves a rebuild owed to the next
      // pass.
      session.viewSupportGrown = false;
      session.viewSupportResolved = undefined;
      if (!extended) session.viewSupportReplaced = false;
      session.viewDemandGraphs = demandGraphs;
      session.viewDemandEntities = demandEntities;
      session.watches = [...message.watches];
      session.operationWatches = message.watches.filter((watch) =>
        watch.kind === "operation"
      );
      session.watchIndex = new Map(
        message.watches.map((watch) => [watch.id, watch]),
      );
      session.operationTrackedIds = addOperationWatchTrackedIds(
        new Set(),
        message.watches,
        { principal: session.principal, sessionId: session.id },
      );
      session.operationCursors = nextOperationCursors;
      session.graphs = graphs;
      session.entities = entities;
      this.#markCrossingsDelivered(
        session,
        newCrossings.keys,
        resetCrossings,
      );
      if (mode === "remove") {
        this.#forgetUnfollowedCrossings(session, [
          ...graphs.values(),
          ...demandGraphs.values(),
        ]);
      }
      session.trackedIds = addOperationWatchTrackedIds(
        trackedIdsFromEntries(entities.values()),
        message.watches,
        { principal: session.principal, sessionId: message.sessionId },
      );
      this.#addMissedToTrackedIds(session.trackedIds, graphs.values());
      for (const key of trackedIdsFromEntries(demandEntities.values())) {
        session.trackedIds.add(key);
      }
      this.#addMissedToTrackedIds(session.trackedIds, demandGraphs.values());
      this.#touchDemand(session);
      session.lastSyncedSeq = serverSeq;
      if (message.views !== undefined || views.length > 0) {
        this.#attachViewPlans(session, sync);
      }
      this.#notifyDemandChanged(
        message.space,
        "watch",
        session,
        session.id,
      );
      if (message.views !== undefined) {
        this.#notifyViewsChanged(message.space, session.id);
      }
      const response: ResponseMessage<WatchSetResult> = {
        type: "response",
        requestId: message.requestId,
        ok: {
          serverSeq,
          sync,
        },
      };
      publish?.(response);
      return response;
    } catch (error) {
      if (error instanceof WalkGivenUp) {
        return respondTypedError<WatchSetResult>(
          message.requestId,
          error.refusal,
        );
      }
      // Evaluation state is staged (the session's graphs and watches are
      // assigned only on success), so a failure answers the requester —
      // a malformed or unevaluable query is the caller's diagnostic, not
      // a reason to tear the connection down.
      return respondTypedError<WatchSetResult>(
        message.requestId,
        toError(
          "QueryError",
          describeFailure(error),
        ),
      );
    }
  }

  /**
   * Begins the walks of a request for `session` that run in slices, where
   * the server walks in slices (`watchWalkYield`), and returns `undefined`
   * where it does not. A walk that is to go on is given up once the session
   * was replaced or closed or lost its routed authority, and, with
   * `alsoWanted`, once that throws.
   */
  #beginSlicedWalk(
    session: SessionState,
    alsoWanted?: () => void,
  ): SlicedWalk | undefined {
    const { watchWalkYield } = this.options;
    if (watchWalkYield === undefined) return undefined;
    return {
      yield: watchWalkYield,
      sliceStart: performance.now(),
      waitedMs: 0,
      turns: 0,
      assertWanted: () => {
        if (this.#sessions.get(session.space, session.id) !== session) {
          throw new WalkGivenUp(
            toError("SessionError", "Session was replaced during evaluation"),
          );
        }
        if (session.ownerConnectionId === null) {
          throw new WalkGivenUp(
            toError("SessionError", "Session was closed during evaluation"),
          );
        }
        this.#assertRoutedAuthority(session);
        alsoWanted?.();
      },
    };
  }

  /**
   * Stages additions without re-evaluating roots already covered by a graph.
   * `resolved` holds graphs already walked for some of the roots `watches`
   * name, by graph key: a graph `previous` lacks starts from the one
   * `resolved` holds for it, where every root of that one is among the
   * graph's, and walks only the roots it adds.
   */
  #extendWatchGraphs(
    session: SessionState,
    engine: Engine.Engine,
    watches: readonly WatchSpec[],
    previous: SessionState["graphs"],
    keyOf: (groupKey: string) => string = (groupKey) => groupKey,
    resolved: ReadonlyMap<string, TrackedGraphState> = new Map(),
  ) {
    const graphs = new Map(previous);
    const identity = this.#sessionScopeIdentity(session);

    const updates = new Map<string, SessionCacheEntry>();
    const recordUpdate = (docKey: QueryDocKey, entity: EntitySnapshot) => {
      const { scopeKey } = fromDocKey(docKey);
      const entry = toCacheEntry(entity, identity, scopeKey);
      updates.set(
        cacheKeyForEntity(entry.branch, entry.id, entry.scopeKey),
        entry,
      );
    };
    const attribution = createRootAttribution();
    for (const group of watchGraphGroups(watches, identity).values()) {
      const key = keyOf(group.key);
      const existing = graphs.get(key);
      const walked = existing === undefined
        ? resolved.get(group.key)
        : undefined;
      if (walked !== undefined) {
        const referrers = rootReferrersOf(
          session.space,
          group.query.roots,
          identity,
        );
        const wanted = new Set(referrers);
        if ([...walked.roots.keys()].every((root) => wanted.has(root))) {
          const added = group.query.roots.filter((_, index) =>
            !walked.roots.has(referrers[index])
          );
          // `resolved` keeps its graph until the caller installs this one.
          const staged = added.length > 0
            ? cloneTrackedGraphState(engine, walked)
            : walked;
          if (added.length > 0) {
            const extended = extendTrackedGraph(session.space, engine, staged, {
              branch: group.branch,
              roots: added,
            });
            foldRootAttribution(attribution, extended.stats);
          }
          graphs.set(key, staged);
          for (const [docKey, entity] of staged.entities) {
            recordUpdate(docKey, entity);
          }
          continue;
        }
      }
      if (existing === undefined) {
        const tracked = trackGraph(
          session.space,
          engine,
          group.query,
          undefined,
          {
            principal: group.identity.principal,
            sessionId: group.identity.sessionId,
            ...this.#evaluationCacheOption(session.space, group.instance),
          },
        );
        foldRootAttribution(attribution, tracked.stats);
        // Enforced per evaluation, not per request: a later group's
        // failure (or a failing operation-field attachment) must not
        // leave an already-inserted entry over budget.
        this.#enforceEvaluationCacheBudget();
        graphs.set(key, tracked.state);
        for (const [docKey, entity] of tracked.state.entities) {
          recordUpdate(docKey, entity);
        }
        continue;
      }

      const staged = cloneTrackedGraphState(engine, existing);
      graphs.set(key, staged);
      const extended = extendTrackedGraph(
        session.space,
        engine,
        staged,
        group.query,
      );
      foldRootAttribution(attribution, extended.stats);
      for (const [docKey, entity] of extended.updates) {
        recordUpdate(docKey, entity);
      }
    }

    return { graphs, updates, attribution };
  }

  /**
   * Like `#extendWatchGraphs()`, except that the walks give up the thread
   * between slices (`#runInSlices()`), and it returns the graphs alone. The
   * caller holds the space's publication lock, and brings the graphs up to
   * date afterward where a commit landed while a walk waited
   * (`#catchUpSlicedWalk()`).
   */
  async #extendWatchGraphsInSlices(
    session: SessionState,
    engine: Engine.Engine,
    watches: readonly WatchSpec[],
    previous: SessionState["graphs"],
    sliced: SlicedWalk,
    keyOf: (groupKey: string) => string = (groupKey) => groupKey,
    resolved: ReadonlyMap<string, TrackedGraphState> = new Map(),
  ) {
    const graphs = new Map(previous);
    const identity = this.#sessionScopeIdentity(session);
    const extend = (staged: TrackedGraphState, query: GraphQuery) =>
      this.#runInSlices(
        extendTrackedGraphInSlices(
          session.space,
          engine,
          staged,
          query,
          this.#sliceSpent(sliced),
        ),
        sliced,
      );
    for (const group of watchGraphGroups(watches, identity).values()) {
      const key = keyOf(group.key);
      const existing = graphs.get(key);
      const walked = existing === undefined
        ? resolved.get(group.key)
        : undefined;
      if (walked !== undefined) {
        const referrers = rootReferrersOf(
          session.space,
          group.query.roots,
          identity,
        );
        const wanted = new Set(referrers);
        if ([...walked.roots.keys()].every((root) => wanted.has(root))) {
          const added = group.query.roots.filter((_, index) =>
            !walked.roots.has(referrers[index])
          );
          // `resolved` keeps its graph until the caller installs this one.
          const staged = added.length > 0
            ? cloneTrackedGraphState(engine, walked)
            : walked;
          if (added.length > 0) {
            await extend(staged, { branch: group.branch, roots: added });
          }
          graphs.set(key, staged);
          continue;
        }
      }
      if (existing === undefined) {
        const tracked = await this.#trackGraphInSlices(
          session.space,
          engine,
          group.query,
          undefined,
          {
            principal: group.identity.principal,
            sessionId: group.identity.sessionId,
            ...this.#evaluationCacheOption(session.space, group.instance),
          },
          sliced,
        );
        this.#enforceEvaluationCacheBudget();
        graphs.set(key, tracked.state);
        continue;
      }
      const staged = cloneTrackedGraphState(engine, existing);
      graphs.set(key, staged);
      await extend(staged, group.query);
    }
    return { graphs };
  }

  /**
   * Moves `previous`, a session's graphs by graph key
   * (`watchGraphGroups()`), to the roots of `watches`. Each graph releases
   * the roots `watches` no longer name (`releaseTrackedRoots()`) and walks
   * only the roots it adds (`extendTrackedGraph()`). Roots both sets name
   * keep their coverage, refreshed by pending dirty documents before the
   * added roots extend it. A graph `watches` adds is evaluated whole, a
   * graph it leaves no root for is dropped, and a clean graph whose roots
   * stay the same is returned as it stands. A moved graph is a clone, so
   * `previous` is untouched until the caller installs the result.
   */
  #moveWatchGraphs(
    session: SessionState,
    engine: Engine.Engine,
    watches: readonly WatchSpec[],
    previous: ReadonlyMap<string, TrackedGraphState>,
    attribution: RootAttribution,
    dirtyIds?: ReadonlySet<string>,
  ): Map<string, TrackedGraphState> {
    const graphs = new Map<string, TrackedGraphState>();
    const identity = this.#sessionScopeIdentity(session);
    for (
      const { key, branch, query, identity: walker, instance }
        of watchGraphGroups(watches, identity).values()
    ) {
      const existing = previous.get(key);
      if (existing === undefined) {
        const tracked = trackGraph(session.space, engine, query, undefined, {
          principal: walker.principal,
          sessionId: walker.sessionId,
          ...this.#evaluationCacheOption(session.space, instance),
        });
        foldRootAttribution(attribution, tracked.stats);
        this.#enforceEvaluationCacheBudget();
        graphs.set(key, tracked.state);
        continue;
      }
      const referrers = rootReferrersOf(session.space, query.roots, identity);
      const wanted = new Set(referrers);
      const released = [...existing.roots.keys()].filter((referrer) =>
        !wanted.has(referrer)
      );
      const added = query.roots.filter((_, index) =>
        !existing.roots.has(referrers[index])
      );
      if (
        released.length === 0 && added.length === 0 &&
        (dirtyIds === undefined || dirtyIds.size === 0)
      ) {
        graphs.set(key, existing);
        continue;
      }
      const moved = cloneTrackedGraphState(engine, existing);
      if (released.length > 0) {
        const result = releaseTrackedRoots(
          session.space,
          engine,
          moved,
          released,
        );
        foldRootAttribution(attribution, result.stats);
      }
      // The replacement publishes current documents even while the shared
      // fan-out batch is pending. Keep that batch for the other sessions.
      if (dirtyIds !== undefined && dirtyIds.size > 0) {
        const refreshed = refreshTrackedGraph(
          session.space,
          engine,
          moved,
          dirtyIds,
        );
        if (refreshed !== null) {
          foldRootAttribution(attribution, refreshed.stats);
        }
      }
      if (added.length > 0) {
        const result = extendTrackedGraph(session.space, engine, moved, {
          branch,
          roots: added,
        });
        foldRootAttribution(attribution, result.stats);
      }
      graphs.set(key, moved);
    }
    return graphs;
  }

  /**
   * Add session watches, timing admission through the handler's completion.
   * `publish`, when given, receives a successful response in the step that
   * records its documents as delivered (`PublishFrame`).
   */
  async watchAdd(
    message: WatchAddRequest,
    publish?: PublishFrame<ResponseMessage<WatchAddResult>>,
  ): Promise<ResponseMessage<WatchAddResult>> {
    const startedAt = performance.now();
    try {
      return await this.#watchAdd(message, publish);
    } finally {
      timing.time(startedAt, "memory", "watchAdd", "total");
    }
  }

  /** Helper for watchAdd(), which authorizes, evaluates, and installs watches. */
  async #watchAdd(
    message: WatchAddRequest,
    publish?: PublishFrame<ResponseMessage<WatchAddResult>>,
  ): Promise<ResponseMessage<WatchAddResult>> {
    const session = this.#sessions.get(message.space, message.sessionId);
    if (session === null) {
      return respondTypedError<WatchAddResult>(
        message.requestId,
        toError("SessionError", "Unknown session for space"),
      );
    }
    if (session.views.length > 0) {
      return await this.#withSpacePublicationLock(
        message.space,
        () =>
          this.#watchSet(
            {
              ...message,
              type: "session.watch.set",
            },
            "add",
            publish,
          ),
      );
    }
    const aclEngine = this.#aclMode() === "off"
      ? undefined
      : await this.#openEngine(message.space);
    {
      const deny = aclEngine === undefined
        ? await this.#offModeAuthorization()
        : this.#authorizeCurrentSessionWithEngine(
          aclEngine,
          message.space,
          message.sessionId,
          session,
          "READ",
        );
      if (deny) {
        return respondTypedError<WatchAddResult>(message.requestId, deny);
      }
    }
    {
      // Phase 5's fail-closed twin (sync — see graphQuery's site).
      const denyForeign = this.#denyForeignServingScopedRead(
        message.space,
        session,
        watchReadRoots(message.watches),
      );
      if (denyForeign) {
        return respondTypedError<WatchAddResult>(
          message.requestId,
          denyForeign,
        );
      }
    }
    if (
      this.#namesExplicitInstance(
        graphWatchRoots(message.watches),
      )
    ) {
      // protocol.md §2's read row: explicit entity_scope_key roots are
      // admitted for the space's serving session and the service
      // identity. Gated on the sync scan so the no-key path adds no
      // await between authorization and evaluation. watch.add
      // EXTENDS the session's watch set, so the wire-collapse guard
      // inside the deny must see the UNION — an instance conflict
      // between an added root and an existing watch's root is the same
      // ambiguity as within one message.
      const deny = await this.#denyExplicitInstanceReads(
        message.space,
        session,
        graphWatchRootQueries([...message.watches, ...session.watches]),
      );
      if (deny) {
        return respondTypedError<WatchAddResult>(message.requestId, deny);
      }
    }

    try {
      const startedAt = performance.now();
      const engine = aclEngine ?? await this.#openEngine(message.space);
      this.#assertRoutedAuthority(session);
      // Resume can share watch containers with an older registry object. Only
      // the current registry object may publish into those containers.
      if (this.#sessions.get(message.space, message.sessionId) !== session) {
        return respondTypedError<WatchAddResult>(
          message.requestId,
          toError("SessionError", "Unknown session for space"),
        );
      }
      const nextOperationCursors = new StagedMap(session.operationCursors);
      const existingById = new StagedMap(session.watchIndex);
      const newWatches: WatchSpec[] = [];
      for (const watch of message.watches) {
        const existing = session.watchIndex.get(watch.id);
        if (existing !== undefined && !sameWatchSpec(existing, watch)) {
          return respondTypedError<WatchAddResult>(
            message.requestId,
            toError(
              "ProtocolError",
              "session.watch.add may not replace an existing watch id; use session.watch.set",
            ),
          );
        }
        if (existing === undefined) {
          newWatches.push(watch);
          existingById.set(watch.id, watch);
        }
      }

      if (newWatches.length === 0) {
        const serverSeq = Engine.serverSeq(engine);
        return {
          type: "response",
          requestId: message.requestId,
          ok: {
            serverSeq,
            sync: {
              type: "sync",
              fromSeq: session.lastSyncedSeq,
              toSeq: serverSeq,
              upserts: [],
              removes: [],
            },
          },
        };
      }

      const addedWatches = [...existingById.changedKeys()].map((id) =>
        existingById.get(id)!
      );
      const normalizesDuplicates =
        session.watchIndex.size !== session.watches.length;
      const nextWatches = !normalizesDuplicates
        ? session.watches
        : [...session.watchIndex.values()];
      const nextOperationWatches = normalizesDuplicates
        ? nextWatches.filter((watch) => watch.kind === "operation")
        : session.operationWatches;
      const addedOperationWatches = addedWatches.filter((watch) =>
        watch.kind === "operation"
      );
      const graphs = new StagedMap(session.graphs);
      const graphCommits: Array<() => void> = [];
      const addedInterests = addOperationWatchTrackedIds(
        new Set(),
        addedWatches,
        { principal: session.principal, sessionId: session.id },
      );
      const identity = this.#sessionScopeIdentity(session);

      const updates = new Map<string, SessionCacheEntry>();
      const recordUpdate = (docKey: QueryDocKey, entity: EntitySnapshot) => {
        const { scopeKey } = fromDocKey(docKey);
        const entry = toCacheEntry(entity, identity, scopeKey);
        updates.set(
          cacheKeyForEntity(entry.branch, entry.id, entry.scopeKey),
          entry,
        );
      };
      const attribution = createRootAttribution();
      // The graphs the added roots were walked into, as the walk left them:
      // a new graph's state, or an extended graph's STAGED state, which is
      // where the extension's crossings sit until it commits.
      const touchedGraphs: TrackedGraphState[] = [];
      for (const group of watchGraphGroups(newWatches, identity).values()) {
        const existing = graphs.get(group.key);
        if (existing === undefined) {
          const tracked = trackGraph(
            message.space,
            engine,
            group.query,
            undefined,
            {
              principal: group.identity.principal,
              sessionId: group.identity.sessionId,
              ...this.#evaluationCacheOption(message.space, group.instance),
            },
          );
          foldRootAttribution(attribution, tracked.stats);
          // Enforced per evaluation, not per request: a later group's
          // failure (or a failing operation-field attachment) must not
          // leave an already-inserted entry over budget.
          this.#enforceEvaluationCacheBudget();
          graphs.set(group.key, tracked.state);
          touchedGraphs.push(tracked.state);
          this.#addMissedToTrackedIds(addedInterests, [tracked.state]);
          for (const [docKey, entity] of tracked.state.entities) {
            recordUpdate(docKey, entity);
          }
          continue;
        }

        const staged = stageTrackedGraphState(engine, existing);
        graphCommits.push(staged.commit);
        touchedGraphs.push(staged.value);
        const extended = extendTrackedGraph(
          message.space,
          engine,
          staged.value,
          group.query,
        );
        foldRootAttribution(attribution, extended.stats);
        for (const [docKey, entity] of extended.updates) {
          recordUpdate(docKey, entity);
        }
        for (const key of staged.changedMisses()) {
          const { id, scopeKey } = fromDocKey(key as QueryDocKey);
          addedInterests.add(toDirtyKey(id, scopeKey));
        }
      }

      // Build the complete result before mutating the session. Its entity
      // cache is the delivered-entry diff base, and operation snapshot
      // attachment can reject a stale or future cursor. A failed watch.add
      // must leave both kinds of delivery state untouched or later syncs can
      // omit data the requester never received.
      const upserts: SessionCacheEntry[] = [];
      for (const [key, entry] of updates) {
        if (!sameSnapshot(session.entities.get(key), entry)) {
          upserts.push(entry);
        }
      }
      const serverSeq = Engine.serverSeq(engine);
      const fromSeq = session.lastSyncedSeq;
      const sync: SessionSync = {
        type: "sync",
        fromSeq,
        toSeq: serverSeq,
        upserts: upserts.toSorted((left, right) =>
          left.branch.localeCompare(right.branch) ||
          left.id.localeCompare(right.id)
        ),
        removes: [],
      };
      // The crossings the added roots' walks found that this session has
      // not been told of; a branch the additions left alone can hold none.
      const newCrossings = this.#undeliveredCrossings(session, touchedGraphs);
      if (newCrossings.crossings.length > 0) {
        sync.crossings = newCrossings.crossings;
      }
      this.#attachOperationFieldsWithEngine(
        engine,
        session,
        sync,
        newWatches.filter((watch) => watch.kind === "operation"),
        nextOperationCursors,
      );
      const response: ResponseMessage<WatchAddResult> = {
        type: "response",
        requestId: message.requestId,
        ok: {
          serverSeq,
          sync: {
            ...sync,
            upserts: upserts.toSorted((left, right) =>
              left.branch.localeCompare(right.branch) ||
              left.id.localeCompare(right.id)
            ).map((entry) =>
              toWireUpsert(entry, session.leaseHolderReads === true)
            ),
          },
        },
      };
      // There is no await between graph staging and publication. Evaluation,
      // operation cursors, and wire conversion can all fail before this point.
      for (const commit of graphCommits) commit();
      graphs.commit();
      this.#markCrossingsDelivered(session, newCrossings.keys);
      nextOperationCursors.commit();
      existingById.commit();
      for (const watch of addedWatches) nextWatches.push(watch);
      session.watches = nextWatches;
      for (const watch of addedOperationWatches) {
        nextOperationWatches.push(watch);
      }
      session.operationWatches = nextOperationWatches;
      if (normalizesDuplicates) session.operationTrackedIds = new Set();
      addOperationWatchTrackedIds(
        session.operationTrackedIds,
        normalizesDuplicates ? nextWatches : addedWatches,
        {
          principal: session.principal,
          sessionId: session.id,
        },
      );
      for (const [key, entry] of updates) {
        session.entities.set(key, entry);
        addedInterests.add(toDirtyKey(entry.id, entry.scopeKey));
      }
      // Extension only adds ownership. Refresh retires changed misses against
      // all remaining owners; watch replacement rebuilds the complete set.
      for (const key of addedInterests) session.trackedIds.add(key);
      // Accepted replacement lists can contain duplicate ids. Normalizing such
      // a list on addition can remove an operation owner; this exceptional
      // path rebuilds complete provenance, including any delivered holdings.
      if (normalizesDuplicates) {
        session.trackedIds = addOperationWatchTrackedIds(
          trackedIdsFromEntries(session.entities.values()),
          nextWatches,
          { principal: session.principal, sessionId: session.id },
        );
        this.#addMissedToTrackedIds(
          session.trackedIds,
          session.graphs.values(),
        );
      }
      this.#touchDemand(session);
      session.lastSyncedSeq = serverSeq;
      this.#notifyDemandChanged(
        message.space,
        "watch",
        session,
        session.id,
      );
      recordSlowQueryDuration(
        "session.watch.add",
        message.space,
        startedAt,
        {
          watches: message.watches.length,
          upserts: upserts.length,
          ...attribution,
        },
      );
      publish?.(response);
      return response;
    } catch (error) {
      // Evaluation state is staged (the session's graphs and watches are
      // assigned only on success), so a failure answers the requester —
      // a malformed or unevaluable query is the caller's diagnostic, not
      // a reason to tear the connection down.
      return respondTypedError<WatchAddResult>(
        message.requestId,
        toError(
          "QueryError",
          describeFailure(error),
        ),
      );
    }
  }

  /**
   * The `evaluationCache` option of a walk of a graph over `space`: the
   * space's cache for a session's own roots, and none for the roots of the
   * scope instance `instance`, whose evaluation could be served to no other
   * identity.
   */
  #evaluationCacheOption(
    space: string,
    instance: string | undefined,
  ): { evaluationCache?: QueryEvaluationCache } {
    return instance === undefined
      ? { evaluationCache: this.#evaluationCacheFor(space) }
      : {};
  }

  #evaluationCacheFor(space: string): QueryEvaluationCache {
    let cache = this.#queryEvaluationCaches.get(space);
    if (cache !== undefined) {
      // Recency bump: insertion order is the LRU order.
      this.#queryEvaluationCaches.delete(space);
      this.#queryEvaluationCaches.set(space, cache);
      return cache;
    }
    cache = createQueryEvaluationCache(
      this.options.queryEvaluationCacheBudget ?? QUERY_EVALUATION_CACHE_BUDGET,
    );
    this.#queryEvaluationCaches.set(space, cache);
    // An inactive space's cache would otherwise linger until that space's
    // next commit — which may never come. The space bound is the
    // cardinality backstop; the memory bound is the weight budget below.
    if (this.#queryEvaluationCaches.size > QUERY_EVALUATION_CACHE_MAX_SPACES) {
      const oldest = this.#queryEvaluationCaches.keys().next().value;
      if (oldest !== undefined) {
        this.#queryEvaluationCaches.delete(oldest);
      }
    }
    return cache;
  }

  /** Evict least-recently-evaluated spaces' oldest entries until the
   * caches' total retained weight fits the budget. Runs after every
   * evaluation that may have inserted. Entries heavier than the whole
   * budget are refused before cloning by the cache's admission bound. */
  #enforceEvaluationCacheBudget(): void {
    const budget = this.options.queryEvaluationCacheBudget ??
      QUERY_EVALUATION_CACHE_BUDGET;
    let total = 0;
    for (const cache of this.#queryEvaluationCaches.values()) {
      total += cache.weight;
    }
    if (total <= budget) return;
    // Entry-less leftovers (drained by an earlier pass, or rotation-
    // cleared and idle since) drop before eviction: an empty cache holds
    // no weight, only a stale LRU slot. The rebuild preserves order.
    this.#queryEvaluationCaches = new Map(
      [...this.#queryEvaluationCaches].filter(
        ([, cache]) => cache.entries.size > 0,
      ),
    );
    // Least-recently-evaluated spaces first (map insertion order IS the
    // LRU order), oldest entry first within each. A space drained by THIS
    // pass keeps its cache — its counters and LRU position belong to a
    // live space — and is swept as a leftover by the next enforcement.
    for (const cache of [...this.#queryEvaluationCaches.values()]) {
      while (total > budget && cache.entries.size > 0) {
        const oldestEntry = cache.entries.keys().next().value!;
        const entry = cache.entries.get(oldestEntry)!;
        cache.entries.delete(oldestEntry);
        cache.weight -= entry.weight;
        total -= entry.weight;
      }
      if (total <= budget) return;
    }
  }

  /** The space's evaluation-cache counters, for diagnostics and tests.
   * A peek: an absent (never-evaluated or evicted) space reads as empty
   * rather than being created or recency-bumped by the question. */
  evaluationCacheDiagnostics(
    space: string,
  ): QueryEvaluationCacheDiagnostics {
    const cache = this.#queryEvaluationCaches.get(space);
    return queryEvaluationCacheDiagnostics(
      cache ?? createQueryEvaluationCache(),
    );
  }

  async evaluateGraphQuery(
    space: string,
    query: GraphQuery,
    engine?: Engine.Engine,
    reuse?: QueryGraphReuseContext,
    scopeContext: {
      principal?: string;
      sessionId?: string;
      keyedSnapshots?: boolean;
    } = {},
  ): Promise<GraphQueryResult> {
    const startedAt = performance.now();
    // Cache eligibility decided BEFORE touching the LRU: a historical or
    // lease-holder-exempt query neither serves nor records an entry, and
    // must not create a cache or evict a live space's on its way through.
    const cacheEligible = query.atSeq === undefined &&
      scopeContext.keyedSnapshots !== true;
    try {
      // `stats` is diagnostics, not wire: split it off here so the
      // response carries exactly the declared result shape.
      const queryEngine = engine ?? await this.#openEngine(space);
      const attribution = createRootAttribution();
      const evaluations: ReturnType<typeof queryGraph>["entities"][] = [];
      let serverSeq = 0;
      for (const partition of partitionGraphQuery(query, scopeContext)) {
        const evaluated = queryGraph(
          space,
          queryEngine,
          partition.query,
          reuse,
          {
            ...scopeContext,
            principal: partition.identity.principal,
            sessionId: partition.identity.sessionId,
            ...(cacheEligible
              ? this.#evaluationCacheOption(space, partition.instance)
              : {}),
          },
        );
        foldRootAttribution(attribution, evaluated.stats);
        serverSeq = evaluated.serverSeq;
        evaluations.push(evaluated.entities);
      }
      let [entities] = evaluations;
      if (evaluations.length > 1) {
        // Two graphs can reach one document, which the result holds once. A
        // query whose roots name an instance is answered with keyed
        // snapshots, so each instance of a document has a key of its own.
        const merged = new Map<string, (typeof entities)[number]>();
        for (const entity of evaluations.flat()) {
          merged.set(
            `${entity.scopeKey ?? ""}\0${entity.scope ?? ""}\0${entity.id}`,
            entity,
          );
        }
        entities = [...merged.values()]
          .toSorted((left, right) => left.id.localeCompare(right.id));
      }
      const result = { serverSeq, entities };
      recordSlowQueryDuration("graph.query", space, startedAt, {
        roots: query.roots.length,
        ...attribution,
      });
      if (query.includeAuthoredSeq === true) {
        return {
          ...result,
          authoredSeq: Engine.authoredSeqThrough(
            queryEngine,
            query.atSeq ?? result.serverSeq,
            query.branch,
          ),
        };
      }
      return result;
    } finally {
      // The insert precedes the snapshot mapping, so enforcement must
      // cover the throw path too.
      if (cacheEligible) {
        this.#enforceEvaluationCacheBudget();
      }
    }
  }

  /**
   * Evaluates `watches` whole, under the identity `scopeContext` names, and
   * returns the graphs tracking what they reach with the documents those
   * hold. `record` is what its slow-query entry is filed under.
   *
   * With `sliced`, the walks give up the thread between slices
   * (`#trackGraphInSlices()`), so the caller holds `space`'s publication
   * lock, and brings the graphs up to date afterward where a commit landed
   * while a walk waited (`#catchUpSlicedWalk()`).
   */
  async evaluateWatchSet(
    space: string,
    watches: readonly WatchSpec[],
    engine?: Engine.Engine,
    scopeContext: { principal?: string; sessionId?: string } = {},
    record: WatchEvaluationRecord = {
      operation: "session.watch.set",
      cause: "request",
      part: "demand",
    },
    sliced?: SlicedWalk,
  ): Promise<{
    serverSeq: number;
    graphs: Map<string, TrackedGraphState>;
    entities: Map<string, SessionCacheEntry>;
  }> {
    const startedAt = performance.now();
    const waitedBefore = sliced?.waitedMs ?? 0;
    const resolvedEngine = engine ?? await this.#openEngine(space);
    const reuse: QueryGraphReuseContext = {
      managers: new Map(),
    };
    const graphs = new Map<string, TrackedGraphState>();
    let serverSeq = Engine.serverSeq(resolvedEngine);
    if (sliced !== undefined) {
      sliced.began ??= { engine: resolvedEngine, seq: serverSeq };
    }

    const attribution = createRootAttribution();
    for (const group of watchGraphGroups(watches, scopeContext).values()) {
      const options = {
        principal: group.identity.principal,
        sessionId: group.identity.sessionId,
        ...this.#evaluationCacheOption(space, group.instance),
      };
      const result = sliced === undefined
        ? trackGraph(space, resolvedEngine, group.query, reuse, options)
        : await this.#trackGraphInSlices(
          space,
          resolvedEngine,
          group.query,
          reuse,
          options,
          sliced,
        );
      foldRootAttribution(attribution, result.stats);
      serverSeq = result.serverSeq;
      this.#enforceEvaluationCacheBudget();
      graphs.set(group.key, result.state);
    }

    // What the evaluation took, without what its walks waited to go on.
    recordSlowQueryDuration(
      record.operation,
      space,
      startedAt + (sliced?.waitedMs ?? 0) - waitedBefore,
      {
        watches: watches.length,
        ...watchEvaluationDetails(scopeContext, record),
        ...attribution,
      },
    );
    return {
      serverSeq,
      graphs,
      entities: this.#entriesFromGraphs(graphs.values(), scopeContext),
    };
  }

  /**
   * Helper for the evaluations that walk in slices, which walks `query`'s
   * roots as `trackGraph()` does, giving up the thread each time a slice is
   * spent (`#runInSlices()`).
   */
  #trackGraphInSlices(
    space: string,
    engine: Engine.Engine,
    query: GraphQuery,
    reuse: QueryGraphReuseContext | undefined,
    options: TrackGraphOptions,
    sliced: SlicedWalk,
  ): Promise<ReturnType<typeof trackGraph>> {
    return this.#runInSlices(
      trackGraphInSlices(
        space,
        engine,
        query,
        this.#sliceSpent(sliced),
        reuse,
        options,
      ),
      sliced,
    );
  }

  /** Whether the slice `sliced` is running is spent, as a walk asks it. */
  #sliceSpent(sliced: SlicedWalk): () => boolean {
    const { sliceMs } = sliced.yield;
    return () => performance.now() - sliced.sliceStart >= sliceMs;
  }

  /**
   * Runs `steps`, a walk in slices, to its result, giving up the thread
   * each time it yields. Each time the walk is to go on it asks `sliced`
   * whether the request still is, and throws what that throws.
   */
  async #runInSlices<Result>(
    steps: Generator<void, Result, void>,
    sliced: SlicedWalk,
  ): Promise<Result> {
    const { turn = yieldToEventLoop } = sliced.yield;
    for (let step = steps.next();; step = steps.next()) {
      if (step.done) return step.value;
      sliced.turns++;
      const yieldedAt = performance.now();
      await turn();
      sliced.sliceStart = performance.now();
      sliced.waitedMs += sliced.sliceStart - yieldedAt;
      sliced.assertWanted();
    }
  }

  /**
   * Brings the graphs `evaluated` holds up to date with the commits that
   * landed while the walks that `began` waited, and `evaluated` with them. A walk
   * reads each document as it stands when the walk reaches it, so such a
   * commit leaves the graphs holding documents read on both sides of it.
   *
   * A session's transaction waits for the space's publication lock, which
   * the request holds, and so lands after it. A commit that takes no turn
   * for the space, as a serving loop's does, marks what it wrote dirty for
   * the next fan-out, which waits for the lock too; the graphs are refreshed
   * by those marks here, as that fan-out will refresh the session's. A
   * commit whose marks come later is delivered by the fan-out they schedule.
   */
  #catchUpSlicedWalk(
    session: SessionState,
    evaluated: {
      serverSeq: number;
      graphs: Map<string, TrackedGraphState>;
      entities: Map<string, SessionCacheEntry>;
      demandGraphs?: Map<string, TrackedGraphState>;
      demandEntities?: Map<string, SessionCacheEntry>;
    },
    { engine, seq }: NonNullable<SlicedWalk["began"]>,
  ): void {
    if (Engine.serverSeq(engine) === seq) return;
    // A space dirtied without a batch has every session evaluated whole at
    // the next fan-out, this one included.
    const dirtyIds = this.#dirtyDocsBySpace.get(session.space);
    if (dirtyIds === undefined || dirtyIds.size === 0) return;
    const graphs = new Set([
      ...evaluated.graphs.values(),
      ...(evaluated.demandGraphs?.values() ?? []),
    ]);
    // A graph the session holds already is one the request did not walk,
    // and is the fan-out's to refresh: refreshed here, what changed in it
    // would be lost with a request that then failed.
    for (const held of session.graphs.values()) graphs.delete(held);
    for (const held of session.viewDemandGraphs.values()) graphs.delete(held);
    for (const graph of graphs) {
      refreshTrackedGraph(session.space, engine, graph, dirtyIds);
    }
    const identity = { principal: session.principal, sessionId: session.id };
    evaluated.entities = this.#entriesFromGraphs(
      evaluated.graphs.values(),
      identity,
    );
    if (evaluated.demandGraphs !== undefined) {
      evaluated.demandEntities = this.#entriesFromGraphs(
        evaluated.demandGraphs.values(),
        identity,
      );
    }
    evaluated.serverSeq = Engine.serverSeq(engine);
  }

  /** Merges document snapshots without merging demand and delivery provenance. */
  #entriesFromGraphs(
    graphs: Iterable<TrackedGraphState>,
    scopeContext: { principal?: string; sessionId?: string },
  ): Map<string, SessionCacheEntry> {
    const entities = new Map<string, SessionCacheEntry>();
    for (const graph of graphs) {
      for (const [docKey, entity] of graph.entities) {
        const { scopeKey } = fromDocKey(docKey);
        const entry = toCacheEntry(entity, scopeContext, scopeKey);
        const key = cacheKeyForEntity(entry.branch, entry.id, entry.scopeKey);
        const existing = entities.get(key);
        if (
          existing === undefined ||
          entry.seq > existing.seq ||
          (entry.seq === existing.seq && existing.deleted && !entry.deleted)
        ) {
          entities.set(key, entry);
        }
      }
    }
    return entities;
  }

  /** Returns execution demand, including absent dependencies, for a view session. */
  #viewDemandIds(session: SessionState): Set<string> {
    const ids = trackedIdsFromEntries(session.viewDemandEntities.values());
    this.#addMissedToTrackedIds(ids, session.viewDemandGraphs.values());
    return ids;
  }

  /**
   * Helper for `demandForSpace()`, which builds `session`'s share of the
   * demand set from its current state: the tracked keys its graph watches
   * reach, and its watch roots whether reached or not.
   */
  #buildSessionDemand(session: SessionState): SessionDemand {
    const rows = new Map<string, DemandedInstanceRow>();
    const identity = {
      ...(session.principal === undefined
        ? {}
        : { principal: session.principal }),
      sessionId: session.id,
    };
    // The session's watch ROOT keys (instance-keyed like trackedIds): the
    // instance a root names, or else the session's own. A session the read
    // row admits to name an instance may be a client, of a toolshed that
    // signs with its operator's key, so a named instance is demand too.
    const rootKeys = new Set<string>();
    for (const watch of [...session.watches, ...viewWatches(session.views)]) {
      if (watch.kind === "operation") continue;
      for (const root of watch.query.roots) {
        const scope = root.scope ?? "space";
        if (scope === "space") {
          rootKeys.add(toDirtyKey(root.id, "space"));
          continue;
        }
        if (root.entityScopeKey !== undefined) {
          rootKeys.add(toDirtyKey(root.id, root.entityScopeKey));
          continue;
        }
        rootKeys.add(
          toDirtyKey(
            root.id,
            resolveScopeKey(scope, {
              principal: session.principal,
              sessionId: session.id,
            }),
          ),
        );
      }
    }
    // Operation watches share session dirtiness tracking so their updates
    // wake the push loop, but they are not graph execution demand. Rebuild
    // the graph-only provenance from delivered entries plus traversal misses
    // before producing demand rows.
    const {
      tracked: graphTrackedIds,
      pieces: pieceKeys,
      valueless: valuelessKeys,
    } = trackedAndPieceKeysFromEntries(
      (session.views.length === 0
        ? session.entities
        : session.viewDemandEntities).values(),
    );
    this.#addMissedToTrackedIds(
      graphTrackedIds,
      (session.views.length === 0 ? session.graphs : session.viewDemandGraphs)
        .values(),
    );
    const emit = (dirtyKey: string, root: boolean) => {
      const existing = rows.get(dirtyKey);
      if (existing !== undefined) {
        if (root) existing.root = true;
        return;
      }
      const parsed = fromDirtyKey(dirtyKey);
      const row: DemandedInstanceRow = {
        id: parsed.id,
        scope: parsed.scope,
        scopeKey: parsed.scopeKey,
        identity,
        root,
      };
      if (pieceKeys.has(dirtyKey)) row.piece = true;
      if (valuelessKeys.has(dirtyKey)) row.valueless = true;
      rows.set(dirtyKey, row);
    };
    for (const dirtyKey of session.trackedIds) {
      if (graphTrackedIds.has(dirtyKey)) {
        emit(dirtyKey, rootKeys.has(dirtyKey));
      }
    }
    for (const dirtyKey of rootKeys) emit(dirtyKey, true);
    return { sessionId: session.id, rows };
  }

  /**
   * Drops `session`'s kept share of the demand set, so the next
   * `demandForSpace()` builds it again. Called at every write to an input of
   * `#buildSessionDemand()`, and harmless at a write that turns out to change
   * nothing: the next read pays for one rebuild and returns equal rows.
   */
  #touchDemand(session: SessionState): void {
    this.#sessionDemand.delete(session);
    // A reopen registers a new object that shares this one's watch list,
    // entity map, tracked set, and graphs, so a write made through an object
    // the registry has since replaced — by a pass that read it before the
    // reopen — changes the replacement's demand as well.
    const current = this.#sessions.peek(session.space, session.id);
    if (current !== undefined) this.#sessionDemand.delete(current);
  }

  /** Roll back the delivery state a computed-but-undelivered sync frame
   * advanced: forget the frame's docs from the session cache (so the next
   * evaluation cannot elide them as already-snapshotted), re-stage its
   * marker obligation, and re-dirty its ids origin-less so a pass is
   * scheduled and the docs fan out authoritatively. Rollback rather than
   * buffering: only a locally-throwing send is visible in-process, and a
   * dying socket loses "successfully sent" frames just the same — the
   * durable repair for that is resume-time catch-up, not a server-side
   * buffer. A doc REMOVED by the lost frame is re-inserted as a tombstone
   * and the next sync runs a full evaluation, which re-diffs it out: the
   * incremental refresh retracts only what its own re-walks retire, and
   * knows nothing of a frame the socket lost. */
  rollbackUndeliveredSync(
    space: string,
    sessionId: string,
    undelivered: SessionEffectMessage,
  ): void {
    const session = this.#sessions.get(space, sessionId);
    if (session === null) {
      return;
    }
    const sync = undelivered.effect;
    if (sync.viewPlans !== undefined) session.forceFullResync = "lost-frame";
    // Both arms below rewrite the delivered entities and the tracked set.
    this.#touchDemand(session);
    const identity = this.#sessionScopeIdentity(session);
    const ids: string[] = [];
    // The frame's OWN delivery record carries the exact instance-keyed
    // entries it was built from (#deliveredFrameEntries — the wire form
    // strips scope keys, so the frame alone cannot name its instances:
    // a lease holder's explicit foreign instances would mis-resolve to
    // its own here). The session-identity recovery below remains as the
    // fallback for frames without a record (none are built today).
    const record = this.#deliveredFrameEntries.get(undelivered);
    // The lost frame told the client of these crossings, so it did not: the
    // next frame carries them again.
    for (const key of record?.crossings ?? []) {
      session.deliveredCrossings.delete(key);
    }
    for (const delivery of sync.operationFields ?? []) {
      // A failed send did not advance the client. Forget the delivery cursor so
      // the recomputed frame includes a complete safe snapshot rather than
      // risking a gap. Mixed document/operation frames also carry a delivery
      // record, so this rollback belongs before either document path returns.
      session.operationCursors.delete(delivery.watchId);
    }
    // Wire frames carry scope NAMES; the session's own identity recovers
    // the instance keys (M4). An unresolvable scope cannot have been in a
    // frame built FOR this session — skip defensively rather than throw
    // on the rollback path.
    const instanceKeyFor = (
      scope: CellScope | undefined,
    ): ScopeKey | undefined =>
      canResolveScopeKey(scope, identity)
        ? resolveScopeKey(scope, identity)
        : undefined;
    if (record !== undefined) {
      for (const entry of record.upserts) {
        session.entities.delete(
          cacheKeyForEntity(entry.branch, entry.id, entry.scopeKey),
        );
        ids.push(toDirtyKey(entry.id, entry.scopeKey));
      }
      for (const entry of record.removes) {
        // The remove's cache entry died when the frame was built;
        // re-insert a tombstone claiming the client still holds the doc,
        // and force the next sync through a FULL evaluation — the
        // incremental path retracts only what its re-walks retire, so only
        // a full re-diff (tombstone present, entity absent) regenerates
        // the removal.
        session.entities.set(
          cacheKeyForEntity(entry.branch, entry.id, entry.scopeKey),
          {
            branch: entry.branch,
            id: entry.id,
            scope: entry.scope,
            scopeKey: entry.scopeKey,
            seq: 0,
            deleted: true,
          },
        );
        session.trackedIds.add(toDirtyKey(entry.id, entry.scopeKey));
        session.forceFullResync = "lost-frame";
        ids.push(toDirtyKey(entry.id, entry.scopeKey));
      }
      this.#rollbackCaughtUpMarker(session, sync);
      this.markSpaceDirty(space, ids);
      return;
    }
    for (const upsert of sync.upserts) {
      // A keyed frame (stage A: lease-holder frames carry the instance)
      // names its own instance; the session-identity recovery is the
      // fallback for unkeyed frames.
      const scopeKey = upsert.scopeKey ?? instanceKeyFor(upsert.scope);
      if (scopeKey === undefined) continue;
      session.entities.delete(
        cacheKeyForEntity(upsert.branch, upsert.id, scopeKey),
      );
      ids.push(toDirtyKey(upsert.id, scopeKey));
      // A lease-holder session's explicit foreign instances mis-resolve
      // to its own under this session-identity recovery (the wire frame
      // carries scope NAMES): force the full re-evaluation, which
      // re-diffs every instance from the graph's own instance keys.
      if (
        session.leaseHolderReads === true &&
        upsert.scope !== undefined && upsert.scope !== "space"
      ) {
        session.forceFullResync = "lost-frame";
      }
    }
    for (const remove of sync.removes) {
      // The remove's cache entry died when the frame was built; re-insert a
      // tombstone claiming the client still holds the doc, and force the
      // next sync through a FULL evaluation — the incremental path never
      // emits removes, so only a full re-diff (tombstone present, entity
      // absent) regenerates the removal for the client.
      const scope = declaredScope(remove.scope);
      const scopeKey = remove.scopeKey ?? instanceKeyFor(remove.scope);
      if (scopeKey === undefined) continue;
      session.entities.set(
        cacheKeyForEntity(remove.branch, remove.id, scopeKey),
        {
          branch: remove.branch,
          id: remove.id,
          scope,
          scopeKey,
          seq: 0,
          deleted: true,
        },
      );
      session.trackedIds.add(toDirtyKey(remove.id, scopeKey));
      session.forceFullResync = "lost-frame";
      ids.push(toDirtyKey(remove.id, scopeKey));
    }
    this.#rollbackCaughtUpMarker(session, sync);
    this.markSpaceDirty(space, ids);
  }

  /** The marker half of a delivery rollback: the marker was consumed
   * into `caughtUpLocalSeq` when the frame was built; rewind BOTH
   * counters or the re-staged obligation compares as already-satisfied
   * and never re-fires. A temporarily lowered caughtUpLocalSeq is safe
   * to expose (resume reporting is client-side monotonic). */
  #rollbackCaughtUpMarker(session: SessionState, sync: SessionSync): void {
    if (sync.caughtUpLocalSeq === undefined) return;
    session.pendingCaughtUpLocalSeq = Math.max(
      session.pendingCaughtUpLocalSeq,
      sync.caughtUpLocalSeq,
    );
    session.caughtUpLocalSeq = Math.min(
      session.caughtUpLocalSeq,
      sync.caughtUpLocalSeq - 1,
    );
  }

  /** Union a session's graph MISS keys into a tracked-id set (the
   * dead-end reads its walks found absent — TrackedGraphState.missed):
   * the wake pass must treat a commit to a missed doc as touching the
   * session, or the doc's CREATION never re-fires the query and a quiet
   * space starves every read that dead-ended on it (OW45 arm B). Misses
   * are wake-reactivity only — they are never delivered, so they flow
   * into `trackedIds` beside the delivered entities at every site that
   * rebuilds or folds that set. */
  /**
   * The crossings `graphs` recorded that `session` has not been told of,
   * in wire form with the keys to record them under once the frame that
   * carries them is published (`#markCrossingsDelivered`). With `reset`,
   * every crossing counts as untold: a full replacement of the watch set
   * with no declared holdings tells the client everything again.
   */
  #undeliveredCrossings(
    session: SessionState,
    graphs: Iterable<TrackedGraphState>,
    reset = false,
  ): { keys: string[]; crossings: SyncCrossing[] } {
    const keys: string[] = [];
    const crossings: SyncCrossing[] = [];
    const seen = new Set<string>();
    for (const graph of graphs) {
      for (const [key, crossing] of syncCrossingsOf(graph)) {
        if (seen.has(key)) continue;
        seen.add(key);
        if (!reset && session.deliveredCrossings.has(key)) continue;
        keys.push(key);
        crossings.push(crossing);
      }
    }
    return { keys, crossings };
  }

  /** Records that a published frame carried the crossings `keys` name. */
  #markCrossingsDelivered(
    session: SessionState,
    keys: readonly string[],
    reset = false,
  ): void {
    if (reset) session.deliveredCrossings.clear();
    for (const key of keys) session.deliveredCrossings.add(key);
  }

  /**
   * Forgets the delivered crossings that none of `graphs` follows, so that
   * a crossing a removed watch followed is told again when a later watch
   * follows it, and the client loads its target.
   */
  #forgetUnfollowedCrossings(
    session: SessionState,
    graphs: Iterable<TrackedGraphState>,
  ): void {
    const followed = new Set<string>();
    for (const graph of graphs) {
      for (const key of syncCrossingsOf(graph).keys()) followed.add(key);
    }
    for (const key of session.deliveredCrossings) {
      if (!followed.has(key)) session.deliveredCrossings.delete(key);
    }
  }

  #addMissedToTrackedIds(
    trackedIds: Set<string>,
    graphs: Iterable<TrackedGraphState>,
  ): void {
    for (const graph of graphs) {
      for (const [key] of graph.missed) {
        const { id, scopeKey } = fromDocKey(key as QueryDocKey);
        trackedIds.add(toDirtyKey(id, scopeKey));
      }
    }
  }

  /**
   * Reconciles changed interests against delivered entries, operation watches,
   * and remaining misses on every branch. A last-owner departure retires the
   * key; overlapping owners keep it reactive. Full replacement handles removal
   * of delivered entries and any client-declared holdings outside the graphs.
   */
  #reconcileTrackedInterests(
    session: SessionState,
    keys: Iterable<string>,
  ): boolean {
    let changed = false;
    for (const key of keys) {
      const { id, scopeKey } = fromDirtyKey(key);
      let owned = session.operationTrackedIds.has(key);
      if (!owned) {
        const docKey: QueryDocKey = `${session.space}/${scopeKey}/${id}`;
        for (const graph of session.graphs.values()) {
          if (
            session.entities.has(
              cacheKeyForEntity(graph.branch, id, scopeKey),
            ) ||
            graph.missed.has(docKey)
          ) {
            owned = true;
            break;
          }
        }
      }
      if (owned) {
        if (!session.trackedIds.has(key)) {
          session.trackedIds.add(key);
          changed = true;
        }
      } else if (session.trackedIds.delete(key)) changed = true;
    }
    return changed;
  }

  /** Evaluates a frame under the same publication turn as its view manifest. */
  syncSessionForConnection(
    space: string,
    sessionId: string,
    dirtyIds?: ReadonlySet<string>,
    dirtyOrigins?: ReadonlyMap<string, DirtyOrigin>,
    publicationLocked = false,
    publish?: PublishFrame<SessionEffectMessage>,
  ): Promise<SessionEffectMessage | null> {
    if (
      !publicationLocked &&
      (this.#sessions.get(space, sessionId)?.views.length ?? 0) > 0
    ) {
      return this.#withSpacePublicationLock(
        space,
        () =>
          this.#syncSessionForConnection(
            space,
            sessionId,
            dirtyIds,
            dirtyOrigins,
            publish,
          ),
      );
    }
    return this.#syncSessionForConnection(
      space,
      sessionId,
      dirtyIds,
      dirtyOrigins,
      publish,
    );
  }

  #syncSessionForConnection(
    space: string,
    sessionId: string,
    dirtyIds?: ReadonlySet<string>,
    dirtyOrigins?: ReadonlyMap<string, DirtyOrigin>,
    publish?: PublishFrame<SessionEffectMessage>,
  ): Promise<SessionEffectMessage | null> {
    const session = this.#sessions.get(space, sessionId);
    if (session === null) {
      return Promise.resolve(null);
    }
    if (session.routedAuthority?.() === false) return Promise.resolve(null);
    if (this.#bindingEnded(session)) {
      // No request is waiting on this pass, so the session is revoked here,
      // as an access-list change revokes one it leaves without READ.
      this.#sessions.remove(space, sessionId);
      if (session.ownerConnectionId !== null) {
        this.#connections.get(session.ownerConnectionId)?.revokeSession(
          space,
          sessionId,
          "unauthorized",
        );
      }
      return Promise.resolve(null);
    }
    // The catch-up marker is consumed into `session.caughtUpLocalSeq` (and
    // stamped on the frame) DURING evaluation; capture the pre-call values
    // so a throwing evaluation can restore them — the marker is the one
    // piece of delivery state a lost frame cannot regenerate through the
    // dirty-batch requeue (CT-1927 review, round 6).
    const preCallCaughtUp = session.caughtUpLocalSeq;
    const preCallPending = session.pendingCaughtUpLocalSeq;
    const preCallForceFullResync = session.forceFullResync;
    const preCallViewPlansPending = session.viewPlansPending;
    const preCallViewSupportReplaced = session.viewSupportReplaced;
    // A dropped delivery root rebuilds the support graphs over the demand
    // graphs, which first take this pass's dirty batch; a full evaluation
    // rebuilds both, so it owes no separate rebuild.
    let supportReplaced: { dirtyIds?: ReadonlySet<string> } | undefined;
    if (session.viewSupportReplaced) {
      session.viewSupportReplaced = false;
      if (!session.forceFullResync && session.views.length > 0) {
        supportReplaced = { dirtyIds };
        dirtyIds = undefined;
        dirtyOrigins = undefined;
      }
    }
    if (session.forceFullResync) {
      // Rollback re-inserted tombstones for a lost frame's removes; only a
      // full evaluation re-diffs them out. Self-clearing (restored by the
      // catch below if evaluation throws).
      session.forceFullResync = false;
      dirtyIds = undefined;
      dirtyOrigins = undefined;
    }
    return tracer.startActiveSpan(
      "memory.subscriber.sync",
      async (span): Promise<SessionEffectMessage | null> => {
        span.setAttribute("space.did", space);
        this.#attributeSpan(span, session);
        span.setAttribute("watch.count", session.watches.length);
        try {
          const pendingCaughtUpLocalSeq = session.pendingCaughtUpLocalSeq;
          const hasPendingCatchUp =
            pendingCaughtUpLocalSeq > session.caughtUpLocalSeq;
          const finishCatchUp = async (
            sync: SessionSync,
          ): Promise<SessionEffectMessage> => {
            if (hasPendingCatchUp) {
              session.caughtUpLocalSeq = Math.max(
                session.caughtUpLocalSeq,
                pendingCaughtUpLocalSeq,
              );
              if (session.pendingCaughtUpLocalSeq <= session.caughtUpLocalSeq) {
                session.pendingCaughtUpLocalSeq = 0;
              }
              sync.caughtUpLocalSeq = session.caughtUpLocalSeq;
            }
            await this.#attachOperationFields(space, sessionId, sync);
            // A frame carries the plans when they are owed: a full
            // evaluation rebuilt the graphs they describe, or a selection
            // changed what the views may run or adopt. An incremental frame
            // that owes none carries the documents alone, and the client
            // keeps the plans it holds.
            if (
              session.views.length > 0 &&
              (dirtyIds === undefined || session.viewPlansPending)
            ) {
              this.#attachViewPlans(session, sync);
            }
            return {
              type: "session/effect",
              space,
              sessionId,
              effect: sync,
            };
          };
          const emptyCatchUp = async (
            fromSeq = session.lastSyncedSeq,
            toSeq?: number,
          ): Promise<SessionEffectMessage | null> => {
            const serverSeq = toSeq ??
              Engine.serverSeq(await this.#openEngine(space));
            const mayCarryOperations = session.operationWatches.length > 0 &&
              serverSeq > fromSeq;
            if (
              !hasPendingCatchUp && !mayCarryOperations &&
              (session.views.length === 0 ||
                !(preCallForceFullResync || preCallViewPlansPending))
            ) {
              return null;
            }
            session.lastSyncedSeq = Math.max(session.lastSyncedSeq, serverSeq);
            const sync: SessionSync = {
              type: "sync",
              fromSeq,
              toSeq: serverSeq,
              upserts: [],
              removes: [],
            };
            const message = await finishCatchUp(sync);
            this.#assertRoutedAuthority(session);
            if (
              !hasPendingCatchUp &&
              (sync.operationFields?.length ?? 0) === 0 &&
              sync.viewPlans === undefined
            ) {
              return null;
            }
            return message;
          };
          if (session.watches.length === 0 && session.views.length === 0) {
            // A session with no watches covers nothing: whatever its
            // delivery memory still lists — a lost frame's rolled-back
            // tombstones, a resuming client's declared holdings — is
            // retracted, and the memory and the tracked set are cleared,
            // so nothing outside the empty union lingers as demand.
            if (session.entities.size === 0) {
              return await emptyCatchUp();
            }
            const serverSeq = Engine.serverSeq(await this.#openEngine(space));
            const sync: SessionSync = {
              type: "sync",
              fromSeq: session.lastSyncedSeq,
              toSeq: serverSeq,
              upserts: [],
              removes: [...session.entities.values()]
                .map((entry) =>
                  toWireRemove(entry, session.leaseHolderReads === true)
                )
                .sort(compareSyncAddress),
            };
            session.entities = new Map();
            session.trackedIds = new Set();
            this.#touchDemand(session);
            session.lastSyncedSeq = Math.max(session.lastSyncedSeq, serverSeq);
            return await finishCatchUp(sync);
          }
          // Whether FOREIGN instances are delivered to this session on
          // either branch: the explicit-instance admission it was given
          // (protocol.md §2's read row), the session's for its life.
          const deliversForeignInstances = session.leaseHolderReads === true;
          // The session's WIRE VOCABULARY (fan-out stage A, OW17's wire
          // leg; protocol.md §3): a session admitted explicit-instance
          // reads is keyed for its life — upserts AND removes — so an
          // instance delivered keyed is always retracted keyed (an
          // unkeyed remove names the session's own instance in its
          // replica — the wipe). Every other session's frames are
          // byte-identical to before.
          const keyed = session.leaseHolderReads === true;
          if (dirtyIds !== undefined) {
            // Bound once for the closures below.
            const batchDirtyIds = dirtyIds;
            const startedAt = performance.now();
            const refreshFromSeq = session.lastSyncedSeq;
            // Per-session refresh rows (`memory/refresh/session/{untouched,
            // touched}`) and, for a touched session, the phase rows
            // (`memory/refresh/phase/{walk,diff,tracked,frame}`):
            // `memory/flush/refresh`
            // is a whole pass over every session, so this is what says
            // which sessions a commit cost and where in one session the
            // time went. Every row closes in a `finally`: a refresh that
            // throws is skipped and requeued by the caller, and an
            // expensive failure is the one most worth attributing.
            let sessionKind: "untouched" | "touched" = "untouched";
            try {
              let touched = session.viewSupportGrown;
              for (const dirtyId of batchDirtyIds) {
                if (touched) break;
                if (session.trackedIds.has(dirtyId)) {
                  touched = true;
                  break;
                }
              }
              span.setAttribute("ct.touched", touched);
              if (!touched) {
                return await emptyCatchUp();
              }
              sessionKind = "touched";
              const previousViewDemand = session.views.length > 0 &&
                  this.#serverExecutionObserver?.demandChanged !== undefined
                ? this.#viewDemandIds(session)
                : undefined;

              const engine = await this.#openEngine(space);
              this.#assertRoutedAuthority(session);
              const fromSeq = session.lastSyncedSeq;
              const identity = this.#sessionScopeIdentity(session);
              const updates = new Map<string, SessionCacheEntry>();
              // The delivered entries of the documents the re-walks retired:
              // the frame retracts them.
              const removed = new Map<string, SessionCacheEntry>();
              const retired: Array<{ docKey: QueryDocKey; branch: string }> =
                [];
              const changedInterests = new Set<string>();
              const walkStartedAt = performance.now();

              // Evaluation exceptions — schema-closure corruption included —
              // propagate to refreshDirty's catch, which logs, skips this
              // session's frame, and marks it for a full re-evaluation.
              try {
                for (const graph of session.graphs.values()) {
                  const refreshed = tracer.startActiveSpan(
                    "memory.watch.refresh",
                    (watchSpan) => {
                      watchSpan.setAttribute("space.did", space);
                      try {
                        return refreshTrackedGraph(
                          space,
                          engine,
                          graph,
                          batchDirtyIds,
                        );
                      } finally {
                        watchSpan.end();
                      }
                    },
                  );
                  if (refreshed === null) {
                    continue;
                  }
                  // The refresh edits the graph's misses in place, and they
                  // are an input to the session's demand.
                  if (refreshed.changedMisses.size > 0) {
                    this.#touchDemand(session);
                  }
                  for (const key of refreshed.changedMisses) {
                    const { id, scopeKey } = fromDocKey(key as QueryDocKey);
                    changedInterests.add(toDirtyKey(id, scopeKey));
                  }
                  for (const [docKey, entity] of refreshed.updates) {
                    const { scopeKey } = fromDocKey(docKey);
                    const entry = toCacheEntry(entity, identity, scopeKey);
                    changedInterests.add(toDirtyKey(entry.id, entry.scopeKey));
                    updates.set(
                      cacheKeyForEntity(entry.branch, entry.id, entry.scopeKey),
                      entry,
                    );
                  }
                  for (const docKey of refreshed.removed) {
                    retired.push({ docKey, branch: graph.branch });
                  }
                }
              } finally {
                timing.time(
                  walkStartedAt,
                  "memory",
                  "refresh",
                  "phase",
                  "walk",
                );
              }
              // A planner selection that grew a view's delivery extends its
              // support graph here, by the added roots, over the demand graph
              // the refresh above kept current; the grown graphs take effect
              // as this frame commits.
              let grownGraphs: SessionState["graphs"] | undefined;
              if (session.viewSupportGrown) {
                const grown = this.#extendWatchGraphs(
                  session,
                  engine,
                  this.#viewSupportWatches(session, session.views),
                  session.graphs,
                  (groupKey) => `view-support:${groupKey}`,
                  this.#resolvedViewSupport(session, engine),
                );
                grownGraphs = grown.graphs;
                for (const [key, entry] of grown.updates) {
                  changedInterests.add(toDirtyKey(entry.id, entry.scopeKey));
                  updates.set(key, entry);
                }
              }
              // A session with views holds a demand graph and a support
              // graph over one branch, so a document one of them retired can
              // still be one the other reaches, the support graph as it grew
              // above included. Only what no graph of the session over that
              // branch tracks any more is retracted.
              const frameGraphs = [...(grownGraphs ?? session.graphs).values()];
              for (const { docKey, branch } of retired) {
                if (
                  frameGraphs.some((other) =>
                    other.branch === branch && other.tracker.has(docKey)
                  )
                ) continue;
                const { id, scopeKey } = fromDocKey(docKey);
                const key = cacheKeyForEntity(branch, id, scopeKey);
                const entry = session.entities.get(key);
                if (entry !== undefined) removed.set(key, entry);
                changedInterests.add(toDirtyKey(id, scopeKey));
              }
              if (
                updates.size === 0 && changedInterests.size === 0 &&
                session.views.length === 0
              ) {
                return await emptyCatchUp();
              }

              const diffStartedAt = performance.now();
              const upserts: SessionCacheEntry[] = [];
              try {
                // protocol.md §3's applicable-set filter, as
                // defense-in-depth: a session's graph evaluates under its
                // own identity, so an inapplicable instance here is
                // structurally unreachable — unless the session was admitted
                // explicit-instance reads (protocol.md §2's read row), the
                // session's for its life, which is exempt by design (it
                // legitimately receives every instance it named). A dropped
                // entry is never cached as delivered: a later re-admission
                // must still see the client's cache as NOT holding it, or
                // the withheld update is elided forever.
                if (!deliversForeignInstances) {
                  deleteInapplicableEntries(updates, identity);
                }
                for (const [key, entry] of updates) {
                  const previous = session.entities.get(key);
                  if (!sameSnapshot(previous, entry)) {
                    const dirtyKey = toDirtyKey(entry.id, entry.scopeKey);
                    const origin = dirtyOrigins?.get(dirtyKey);
                    // Include the doc unless the writer provably holds it
                    // (CT-1965). An origin matching this session AND the head seq
                    // means the head is exactly this session's own accepted
                    // write; under the per-space publication lock nothing can
                    // have moved it since, so `entry.doc` IS that commit's
                    // post-apply document. A `set`/`delete` head is then elided —
                    // the client supplied the bytes (or the absence) and the
                    // verdict + marker promote them. A `patch` head can contain
                    // merged foreign content the writer's own ops cannot
                    // reproduce, so it is elided only where the origin names
                    // the base its run of patches started from and the session
                    // holds that base: the revision this session was last sent
                    // or last had elided, or its own `set` or `delete` in this
                    // batch. Every revision from that base to the head is then
                    // a patch the session sent, and replaying them over the
                    // base yields `entry.doc`. Any other `patch` head is
                    // delivered in full.
                    const held = origin !== undefined &&
                      origin.sessionId === sessionId &&
                      origin.seq === entry.seq &&
                      origin.op !== "derived" &&
                      (origin.op !== "patch" || !getOwnWriteEchoConfig() ||
                        origin.base === "own-write" ||
                        (origin.base !== undefined &&
                          previous?.seq === origin.base));
                    if (!held) {
                      upserts.push(entry);
                    }
                  }
                }
              } finally {
                timing.time(
                  diffStartedAt,
                  "memory",
                  "refresh",
                  "phase",
                  "diff",
                );
              }
              // The session cache commits only after the frame is fully
              // built: a throw during marker/adoption attachment must leave
              // the diff recomputable, or the requeued batch would elide the
              // lost frame's docs as already-snapshotted (CT-1927 review,
              // round 6).
              const commitEntities = () => {
                const trackedStartedAt = performance.now();
                try {
                  if (grownGraphs !== undefined) {
                    session.graphs = grownGraphs;
                    this.#addMissedToTrackedIds(
                      session.trackedIds,
                      grownGraphs.values(),
                    );
                    session.viewSupportGrown = false;
                    session.viewSupportResolved = undefined;
                  }
                  // A new delivered entity adds a key to the session's
                  // demand, and a changed snapshot of a held one changes it
                  // only when it changes a row's mark: when it becomes or
                  // stops being one of a piece's values, or, as a piece's
                  // result, names another argument.
                  let enteredEntity = false;
                  for (const [key, entry] of updates) {
                    const held = session.entities.get(key);
                    if (
                      held === undefined ||
                      pieceMarkInputsOf(held) !== pieceMarkInputsOf(entry)
                    ) {
                      enteredEntity = true;
                    }
                    session.entities.set(key, entry);
                  }
                  for (const key of removed.keys()) {
                    session.entities.delete(key);
                  }
                  let changed = this.#reconcileTrackedInterests(
                    session,
                    changedInterests,
                  );
                  if (
                    enteredEntity || changed || session.views.length > 0
                  ) {
                    this.#touchDemand(session);
                  }
                  if (session.views.length > 0) {
                    session.viewDemandEntities = this.#entriesFromGraphs(
                      session.viewDemandGraphs.values(),
                      identity,
                    );
                  }
                  if (previousViewDemand !== undefined) {
                    const next = this.#viewDemandIds(session);
                    changed = previousViewDemand.size !== next.size;
                    if (!changed) {
                      for (const key of next) {
                        if (!previousViewDemand.has(key)) {
                          changed = true;
                          break;
                        }
                      }
                    }
                  }
                  if (changed) {
                    this.#notifyDemandChanged(
                      space,
                      "push-growth",
                      session,
                      session.id,
                    );
                  }
                } finally {
                  timing.time(
                    trackedStartedAt,
                    "memory",
                    "refresh",
                    "phase",
                    "tracked",
                  );
                }
              };
              const toSeq = Engine.serverSeq(engine);
              // A re-walk that followed a link out of the space for the
              // first time has a crossing to tell of, upserts or none, and so
              // does the support graph's growth.
              const newCrossings = this.#undeliveredCrossings(
                session,
                frameGraphs,
              );
              if (
                upserts.length === 0 && removed.size === 0 &&
                newCrossings.crossings.length === 0
              ) {
                // The watched set was re-evaluated current as of toSeq even though it
                // produced no net upserts; advance the watermark so a later default
                // fromSeq is not stale. emptyCatchUp receives the original fromSeq
                // explicitly, so this does not mutate the bounds of this sync (the
                // Cubic fix keeps fromSeq pinned to the pre-refresh value).
                //
                // What this records can be the session's own writes, `cid:`
                // documents included, with only a marker to say so, sent on
                // return. A watch mutation's response may leave such a
                // document out and reach the wire ahead of that marker. No
                // frame order protects that: the client holds the document
                // because it wrote it, keeping the write visible until the
                // marker promotes it, and it validates an arrival against what
                // is visible (04-protocol.md section 4.3.6).
                commitEntities();
                session.lastSyncedSeq = Math.max(session.lastSyncedSeq, toSeq);
                return await emptyCatchUp(fromSeq, toSeq);
              }
              recordSlowQueryDuration(
                "session.watch.refresh",
                space,
                startedAt,
                {
                  watches: session.watches.length,
                  upserts: upserts.length,
                  principal: session.principal,
                },
              );
              const frameStartedAt = performance.now();
              let message: SessionEffectMessage;
              try {
                message = await finishCatchUp({
                  type: "sync",
                  fromSeq,
                  toSeq,
                  upserts: upserts.toSorted((left, right) =>
                    left.branch.localeCompare(right.branch) ||
                    left.id.localeCompare(right.id)
                  ).map((entry) =>
                    // Keyed by the session's wire vocabulary (stage A, OW17's
                    // wire leg — see `keyed` above): the key is what keeps
                    // two instances of one (branch, id, scope) apart in the
                    // serving replica. Unkeyed frames are byte-identical to
                    // before.
                    toWireUpsert(entry, keyed)
                  ),
                  removes: [...removed.values()].sort(compareSyncAddress).map(
                    (entry) => toWireRemove(entry, keyed),
                  ),
                  ...(newCrossings.crossings.length === 0
                    ? {}
                    : { crossings: newCrossings.crossings }),
                });
                // An unkeyed wire frame strips instance keys; retain the
                // frame's true instance-keyed entries so a delivery failure
                // rolls back the EXACT instances (rollbackUndeliveredSync).
                this.#deliveredFrameEntries.set(message, {
                  upserts: [...upserts],
                  removes: [...removed.values()],
                  crossings: newCrossings.keys,
                });
              } finally {
                timing.time(
                  frameStartedAt,
                  "memory",
                  "refresh",
                  "phase",
                  "frame",
                );
              }
              commitEntities();
              this.#markCrossingsDelivered(session, newCrossings.keys);
              session.lastSyncedSeq = toSeq;
              publish?.(message);
              return message;
            } finally {
              timing.timeDetailed(
                () =>
                  JSON.stringify({
                    space,
                    session: sessionId,
                    fromSeq: refreshFromSeq,
                    toSeq: session.lastSyncedSeq,
                    dirty: batchDirtyIds.size,
                    graphs: session.graphs.size,
                    tracked: session.trackedIds.size,
                    views: session.views.length,
                  }),
                startedAt,
                "memory",
                "refresh",
                "session",
                sessionKind,
              );
            }
          }

          // A support rebuild refreshes the demand graphs in place, so the
          // demand they held before is read ahead of it.
          const demandBeforeRebuild = supportReplaced !== undefined &&
              this.#serverExecutionObserver?.demandChanged !== undefined
            ? this.#viewDemandIds(session)
            : undefined;
          const { serverSeq, graphs, entities, demandGraphs, demandEntities } =
            supportReplaced === undefined
              ? await this.#evaluateViewWatchSet(
                session,
                session.watches,
                session.views,
                {
                  operation: "session.watch.refresh",
                  cause: preCallForceFullResync || "unscoped-flush",
                },
              )
              : await this.#reevaluateViewSupport(
                session,
                supportReplaced.dirtyIds,
              );
          // protocol.md §3's applicable-set filter on the FULL
          // evaluation path: explicit foreign instances enter `entities`
          // only through admitted explicit-instance reads, the session's
          // for its life, so a session never admitted drops any foreign
          // entry here, and a previously delivered predecessor diffs out
          // as a remove below, KEYED (`keyed`, the session's sticky wire
          // vocabulary), so the client retracts exactly that instance and
          // its own instance survives.
          if (!deliversForeignInstances) {
            deleteInapplicableEntries(
              entities,
              this.#sessionScopeIdentity(session),
            );
          }
          const delivered = {
            upserts: [] as SessionCacheEntry[],
            removes: [] as SessionCacheEntry[],
          };
          const sync = buildDiffSync(
            session.entities,
            entities,
            session.lastSyncedSeq,
            serverSeq,
            delivered,
            keyed,
          );
          const newCrossings = this.#undeliveredCrossings(
            session,
            [...graphs.values(), ...demandGraphs.values()],
          );
          if (newCrossings.crossings.length > 0) {
            sync.crossings = newCrossings.crossings;
          }
          // As above: commit the re-evaluated watch state only once the
          // frame is built, so a throw leaves the diff recomputable. The
          // empty-sync branch commits first — its frame carries no doc
          // novelty, and the marker counters are restored by the catch.
          const evaluatedTrackedIds = trackedIdsFromEntries(entities.values());
          this.#addMissedToTrackedIds(
            evaluatedTrackedIds,
            graphs.values(),
          );
          addOperationWatchTrackedIds(
            evaluatedTrackedIds,
            session.watches,
            { principal: session.principal, sessionId },
          );
          for (const key of trackedIdsFromEntries(demandEntities.values())) {
            evaluatedTrackedIds.add(key);
          }
          this.#addMissedToTrackedIds(
            evaluatedTrackedIds,
            demandGraphs.values(),
          );
          const evaluatedDemandIds = trackedIdsFromEntries(
            demandEntities.values(),
          );
          this.#addMissedToTrackedIds(
            evaluatedDemandIds,
            demandGraphs.values(),
          );
          const commitWatchState = () => {
            // (d′) — flag 2, the full-evaluation branch: the
            // set is REPLACED (this is where it can shrink — R-D's coarse
            // boundary); a key that entered or left is a demand change.
            // NIT-6: the notify's reason is `push-growth` even for a
            // SHRINK (a departed key) — a benign misnomer: it only wakes a
            // demand pass, which retires departed keys SOONER than the
            // next input would. A distinct `push-shrink` reason would buy
            // nothing the pass does not already handle.
            // MINOR-8: the change detection is a Set-membership scan
            // (O(tracked)); compute it ONLY when a demand observer is
            // attached (the serving posture). OFF-arm — no observer — it
            // is dead work, so skip it and commit the state directly.
            const wantsDemandNotify =
              this.#serverExecutionObserver?.demandChanged !== undefined;
            let changed = false;
            if (wantsDemandNotify) {
              const previous = demandBeforeRebuild ??
                (session.views.length === 0
                  ? session.trackedIds
                  : this.#viewDemandIds(session));
              const next = session.views.length === 0
                ? evaluatedTrackedIds
                : evaluatedDemandIds;
              changed = previous.size !== next.size;
              if (!changed) {
                for (const key of next) {
                  if (!previous.has(key)) {
                    changed = true;
                    break;
                  }
                }
              }
            }
            session.viewDemandGraphs = demandGraphs;
            session.viewDemandEntities = demandEntities;
            session.graphs = graphs;
            // The full evaluation built the whole support graph, so a growth
            // an earlier selection owed is already in it.
            session.viewSupportGrown = false;
            session.viewSupportResolved = undefined;
            session.entities = entities;
            this.#markCrossingsDelivered(session, newCrossings.keys);
            session.trackedIds = evaluatedTrackedIds;
            this.#touchDemand(session);
            session.lastSyncedSeq = serverSeq;
            if (changed) {
              this.#notifyDemandChanged(
                space,
                "push-growth",
                session,
                session.id,
              );
            }
          };
          if (isEmptySync(sync)) {
            commitWatchState();
            return await emptyCatchUp(sync.fromSeq, sync.toSeq);
          }
          const message = await finishCatchUp(sync);
          this.#assertRoutedAuthority(session);
          // As on the incremental branch: retain the frame's true
          // instance-keyed entries for exact delivery rollback.
          this.#deliveredFrameEntries.set(message, {
            ...delivered,
            crossings: newCrossings.keys,
          });
          commitWatchState();
          publish?.(message);
          return message;
        } catch (error) {
          // A throwing evaluation may have consumed the marker obligation
          // (finishCatchUp advances caughtUpLocalSeq before the frame is
          // returned). Roll both counters back to
          // their pre-call values so the obligation re-stages and a later
          // pass re-emits the marker; document state needs no restore here
          // — the caller's requeue machinery re-dirties the batch.
          session.caughtUpLocalSeq = preCallCaughtUp;
          session.pendingCaughtUpLocalSeq = Math.max(
            session.pendingCaughtUpLocalSeq,
            preCallPending,
          );
          session.forceFullResync = session.forceFullResync ||
            preCallForceFullResync;
          session.viewPlansPending = session.viewPlansPending ||
            preCallViewPlansPending;
          session.viewSupportReplaced = session.viewSupportReplaced ||
            preCallViewSupportReplaced;
          // A refresh that threw may have edited a graph's misses in place
          // before it could report them.
          this.#touchDemand(session);
          throw error;
        } finally {
          span.end();
        }
      },
    );
  }

  async #attachOperationFields(
    space: string,
    sessionId: string,
    sync: SessionSync,
    watches?: readonly WatchSpec[],
    operationCursors?: Map<string, OpCursor>,
  ): Promise<void> {
    const session = this.#sessions.get(space, sessionId);
    if (session === null) return;
    const operationWatches = watches === undefined
      ? session.operationWatches.slice()
      : watches.filter((watch) => watch.kind === "operation");
    if (operationWatches.length === 0) return;
    const cursors = operationCursors ?? session.operationCursors;
    const engine = await this.#openEngine(space);
    this.#assertRoutedAuthority(session);
    this.#attachOperationFieldsWithEngine(
      engine,
      session,
      sync,
      operationWatches,
      cursors,
    );
  }

  /** Attaches operation snapshots synchronously within watch publication. */
  #attachOperationFieldsWithEngine(
    engine: Engine.Engine,
    session: SessionState,
    sync: SessionSync,
    watches: readonly OperationWatchSpec[],
    operationCursors: Map<string, OpCursor>,
  ): void {
    this.#assertRoutedAuthority(session);
    if (watches.length === 0) return;
    operationActiveWatchCount.record(watches.length);
    const cursors = operationCursors;
    sync.operationFields = watches.map((watch) => {
      const after = cursors.get(watch.id) ?? watch.query.after;
      const field = Engine.queryOperationField(engine, {
        ...watch.query,
        ...(after === undefined ? {} : { after }),
        principal: session.principal,
        sessionId: session.id,
      });
      if (field.reset === true) {
        operationResetCount.add(1, { source: "watch", codec: field.codec! });
      }
      if (field.cursor === null) {
        cursors.delete(watch.id);
      } else {
        cursors.set(watch.id, field.cursor);
      }
      return { watchId: watch.id, field };
    });
  }

  /**
   * Marks `space` for the next batched flush. `dirtyIds` names the dirty keys
   * whose watchers that flush re-evaluates incrementally. An empty iterable
   * schedules the pass with every session of the space evaluating as
   * untouched, and a session then sends a frame only for what it is otherwise
   * owed, such as a catch-up marker or a forced full resync. Leaving
   * `dirtyIds` out has the flush evaluate every session of the space in full
   * from its watch roots, which replaces each session's tracked graphs and is
   * the costly path.
   */
  markSpaceDirty(
    space: string,
    dirtyIds?: Iterable<string>,
    // Op kinds are per-doc (one commit can set A and patch B), so the origin
    // carries a per-dirty-key map; absent keys classify as "patch" — the
    // never-elide shape.
    origin?: {
      sessionId: string;
      seq: number;
      ops: ReadonlyMap<string, DirtyOp>;

      /**
       * For each dirty key whose head the commit produced by applying one
       * `patch` exactly as the session sent it, the seq of the revision
       * that patch was applied over.
       */
      precedingSeqs?: ReadonlyMap<string, number>;
    },
  ): void {
    if (dirtyIds !== undefined) {
      let ids = this.#dirtyDocsBySpace.get(space);
      if (ids === undefined) {
        ids = new Set();
        this.#dirtyDocsBySpace.set(space, ids);
      }
      let origins = this.#dirtyOriginsBySpace.get(space);
      if (origin !== undefined && origins === undefined) {
        origins = new Map();
        this.#dirtyOriginsBySpace.set(space, origins);
      }
      for (const id of dirtyIds) {
        const alreadyDirty = ids.has(id);
        ids.add(id);
        if (origin === undefined) {
          origins?.delete(id);
        } else if (
          alreadyDirty &&
          origins?.get(id)?.sessionId !== origin.sessionId
        ) {
          // Mixed provenance (CT-1927): the doc already carries UNDELIVERED
          // novelty from a different origin (a foreign write, or an
          // unattributed staging). Overwriting the origin would let the new
          // writer's echo suppression hide that foreign novelty from the
          // writer itself while its sync cursor still advances past it.
          // Clear the origin instead: mixed docs fan out authoritatively to
          // every session, the writer included.
          origins?.delete(id);
        } else {
          const op = origin.ops.get(id) ?? "patch";
          const preceding = origin.precedingSeqs?.get(id);
          // A patch applied over the head an origin of this session already
          // names continues that origin's run: the two commits are adjacent
          // revisions of the document, both the session's own. The run then
          // keeps the base it started from, or starts at the session's own
          // `set` or `delete`. A patch applied over any other revision
          // starts a run at that revision.
          const earlier = origins?.get(id);
          const continues = earlier !== undefined &&
            earlier.sessionId === origin.sessionId &&
            earlier.seq === preceding;
          const base = op !== "patch" || preceding === undefined
            ? undefined
            : !continues
            ? preceding
            : earlier.op === "patch"
            ? earlier.base
            : earlier.op === "derived"
            ? undefined
            : "own-write";
          origins?.set(id, {
            sessionId: origin.sessionId,
            seq: origin.seq,
            op,
            ...(base === undefined ? {} : { base }),
          });
        }
      }
      if (origins?.size === 0) {
        this.#dirtyOriginsBySpace.delete(space);
      }
    }
    this.#dirtySpaces.add(space);
    this.#scheduleRefresh();
  }

  /** Whether the space has ≥1 live client session (serving-loop.md §1's
   * ACTIVE criterion; the SpaceServer's parking policy reads it). The
   * SpaceServer's own loopback session is not a CLIENT session — the
   * parking policy excludes the service principal's serving sessions
   * (`isServingSessionOf()`), or an active space could never park. A
   * client session signed with the service's key still counts. */
  hasLiveSessionsForSpace(
    space: string,
    options: { excludePrincipal?: string } = {},
  ): boolean {
    return this.#carriedDemand.has(space) ||
      this.#sessions.sessionsForSpace(space).some((session) =>
        !isServingSessionOf(session, options.excludePrincipal)
      );
  }

  /** Whether ONE specific (principal, sessionId) pair holds a live
   * session on the space — the served `navigateTo` connectivity check
   * (server-execution v2 Phase 4; builtins.md §4's LT3 ruling: the
   * intent write requires the acting session to be a CONNECTED session
   * of the COMPUTING space, else there is no channel to deliver the
   * intent on). The per-session twin of `hasLiveSessionsForSpace`. */
  hasLiveSessionFor(
    space: string,
    principal: string,
    sessionId: string,
  ): boolean {
    return this.#sessions.sessionsForSpace(space).some((session) =>
      session.id === sessionId && session.principal === principal
    );
  }

  /**
   * @deprecated (W1 review NIT-3) Production-DEAD since (d′): the
   * SpaceServer's demand pass reads `demandForSpace` (the tracked-ids
   * closure, per session), never this. Retained only as a witness in a few
   * tests (`executor-serving-loop`, `instance-keyed-replica`, `fan-out`);
   * migrate those to `demandedInstancesForSpace` and remove this, or keep
   * it explicitly as the roots-only projection. No production caller.
   *
   * The space's demanded roots (serving-loop.md §1: demand is
   * value-granular client pull — a subscription names what to serve).
   * Distinct (id, scope) pairs across every live session's watch specs;
   * the SpaceServer loads graph structure sufficient to resolve them.
   *
   * `entityScopeKey` is deliberately NOT part of a demand record, and
   * that is an INVARIANT, not an omission (PR #5439 thread
   * r3731191476): explicit-instance roots are admissible only to the
   * space's serving session and to sessions of the deployment's
   * service identity (#denyExplicitInstanceReads), both of the serving
   * loop's own principal, and every serving session of that principal is
   * EXCLUDED here (the serving loop's own reads are not client demand,
   * from this process or routed from another). A client signed with the
   * service's key survives the exclusion and may name an instance; this
   * roots-only projection then lists the root without it, which no
   * production caller reads. `demandForSpace` keys every row, roots
   * included, by the instance the root names.
   */
  watchedRootsForSpace(
    space: string,
    options: {
      /** This principal's serving sessions (`isServingSessionOf()`) are
       * NOT demand (the SpaceServer's own loopback session watches
       * whatever its graph reads; mapping those back into demand would
       * make the loop demand its own reads, recursively). */
      excludePrincipal?: string;
    } = {},
  ): Array<{
    id: string;
    scope?: CellScope;

    /** The DEMANDING session's identity (server-execution v2 Phase 2,
     * scopes.md §5: a derivation runs per demanded instance and the
     * DEMAND supplies the identity; fan-out stage B, RULED 2026-08-16 —
     * scopes.md §2's mechanism sentence: a principal's demand at a
     * BROAD address is demand for that principal's instance of every
     * node that narrows beneath it). Present on EVERY root a
     * principal-bearing session watches, space-scoped roots included:
     * one row per (root, scope, principal, session) — the SpaceServer's
     * registry keeps every demanding pair per root (two sessions of one
     * user are two demanders — a node beneath the root may narrow to
     * session for that user; two users are two). Absent only for an
     * anonymous session's space-scoped root (it names the root — the
     * structure still loads for it — but owns no instance). A session
     * never holds a scoped root it cannot resolve (no principal on a
     * user-scoped root): the watch set that names one is refused. */
    identity?: { principal?: string; sessionId?: string };
  }> {
    const roots = new Map<string, {
      id: string;
      scope?: CellScope;
      identity?: { principal?: string; sessionId?: string };
    }>();
    for (const session of this.#sessions.sessionsForSpace(space)) {
      if (
        isServingSessionOf(session, options.excludePrincipal)
      ) {
        continue;
      }
      for (const watch of [...session.watches, ...viewWatches(session.views)]) {
        if (watch.kind === "operation") continue;
        for (const root of watch.query.roots) {
          const scope = root.scope ?? "space";
          if (scope === "space") {
            if (session.principal === undefined) {
              const key = `space\0${root.id}`;
              if (!roots.has(key)) {
                roots.set(key, { id: root.id });
              }
              continue;
            }
            const key =
              `space\0${root.id}\0${session.principal}\0${session.id}`;
            if (!roots.has(key)) {
              roots.set(key, {
                id: root.id,
                identity: {
                  principal: session.principal,
                  sessionId: session.id,
                },
              });
            }
            continue;
          }
          const identity = {
            ...(session.principal === undefined
              ? {}
              : { principal: session.principal }),
            sessionId: session.id,
          };
          const instanceKey = resolveScopeKey(scope, {
            principal: session.principal,
            sessionId: session.id,
          });
          const key = `${instanceKey}\0${root.id}\0${session.id}`;
          if (!roots.has(key)) {
            roots.set(key, {
              id: root.id,
              scope: root.scope,
              identity,
            });
          }
        }
      }
    }
    return [...roots.values()];
  }

  /**
   * The read ceiling `sessionId` declared at its last open
   * (`SessionDescriptor.readCeiling`), or `undefined` for a session that
   * declared none or is not live. What the SpaceServer stamps onto every
   * run it serves AS that session, so the runs of a bounded client read
   * under the client's ceiling.
   */
  sessionReadCeiling(
    space: string,
    sessionId: string,
  ): SessionReadCeiling | undefined {
    return this.#sessions.get(space, sessionId)?.readCeiling;
  }

  /**
   * (d′) — the space's DEMAND SET (design §2.1's definition;
   * the successor of `watchedRootsForSpace`): the union over the space's
   * CLIENT sessions of each graph watch's schema-narrowed, instance-keyed
   * closure (roots and every doc the selectors' schemas reach, absent targets
   * included) — one row per
   * (instance key, session), each carrying the session's demanding
   * identity, `root: true` on the rows that are watch ROOTS. The service
   * principal's sessions are excluded (their watches are the serving
   * graph's own reads). Anonymous sessions contribute keys but no
   * demander (identity without principal); a watch naming a scoped root
   * its session cannot resolve is refused, so no session holds one. Roots
   * are UNIONED in from the watch specs so a root the tracker has not (yet)
   * keyed still carries what `watchedRootsForSpace` carried — parity with
   * today's structure load.
   *
   * The flat form of `demandForSpace()`, holding the same rows in session
   * order as copies a caller may keep. It costs a pass over every row, where
   * `demandForSpace()` costs one step per session whose demand is unchanged.
   */
  demandedInstancesForSpace(
    space: string,
    options: { excludePrincipal?: string } = {},
  ): DemandedInstanceRow[] {
    return this.demandForSpace(space, options).flatMap((session) =>
      [...session.rows.values()].map((row) => ({
        ...row,
        ...(row.identity === undefined
          ? {}
          : { identity: { ...row.identity } }),
      }))
    );
  }

  /**
   * The space's demand set, as `demandedInstancesForSpace()` defines it,
   * split into one `SessionDemand` per client session in registry order.
   *
   * A session's share is built once and handed back unchanged, as the same
   * object, until something that decides it is written: its watches or views,
   * the entities delivered to it, its graphs' misses, or its tracked set. So
   * a read with no such write since the last one does no per-row work at all,
   * and a consumer compares what it holds against what it reads by identity to
   * find the sessions whose rows may differ.
   */
  demandForSpace(
    space: string,
    options: { excludePrincipal?: string } = {},
  ): SessionDemand[] {
    const demand: SessionDemand[] = [];
    for (const session of this.#sessions.sessionsForSpace(space)) {
      if (
        isServingSessionOf(session, options.excludePrincipal)
      ) {
        continue;
      }
      let share = this.#sessionDemand.get(session);
      if (share === undefined) {
        share = this.#buildSessionDemand(session);
        this.#sessionDemand.set(session, share);
        this.#sessionDemandBuilds += 1;
      }
      demand.push(share);
    }
    // What another space carries here is demand of the session it names,
    // whichever identity the reading loop signs with.
    for (const { share } of this.#carriedSessions(space)) demand.push(share);
    return demand;
  }

  /**
   * The shares of the sessions `sessionIds` name among `space`'s sessions, as
   * `demandForSpace()` builds them, the serving sessions of
   * `excludePrincipal` (`isServingSessionOf()`) and
   * the ids the registry no longer holds left out: what a mirror of the
   * demand set reads for the sessions whose demand it was told changed.
   */
  demandForSessions(
    space: string,
    sessionIds: readonly string[],
    options: { excludePrincipal?: string } = {},
  ): SessionDemand[] {
    // Prune once for the batch before the targeted, non-pruning lookups.
    this.#sessions.sessionsForSpace(space);
    const demand: SessionDemand[] = [];
    const carried = new Map(
      this.#carriedSessions(space).map((
        session,
      ) => [session.sessionId, session.share]),
    );
    for (const sessionId of sessionIds) {
      const carriedShare = carried.get(sessionId);
      if (carriedShare !== undefined) {
        demand.push(carriedShare);
        continue;
      }
      const session = this.#sessions.peek(space, sessionId);
      if (
        session === undefined ||
        isServingSessionOf(session, options.excludePrincipal)
      ) {
        continue;
      }
      let share = this.#sessionDemand.get(session);
      if (share === undefined) {
        share = this.#buildSessionDemand(session);
        this.#sessionDemand.set(session, share);
        this.#sessionDemandBuilds += 1;
      }
      demand.push(share);
    }
    return demand;
  }

  /**
   * Brings the marks of `space`'s currency index up to its store's head
   * (serving-loop.md §3b), and returns the slices marked since `space`'s
   * serving loop last asked: the ones this advance marked, and the ones an
   * advance made on another request did. `paths` is what `space`'s index did
   * with paths since the last call that returned it, where it did anything.
   * Server-internal machinery and tests only, as `engineForSpace()` is.
   */
  async advanceCurrency(
    space: string,
  ): Promise<{ marked: CurrencyMarked[]; paths?: CurrencyPathCounts }> {
    const engine = await this.#openEngine(space);
    const marked = advanceCurrencyCursor(engine, { space });
    this.#tellCurrencyReaders(space, engine);
    const paths = takeCurrencyPathCounts(engine);
    return {
      marked: this.#takeCurrencyMarks(space, marked),
      ...(paths !== undefined && { paths }),
    };
  }

  /**
   * What passed between the currency indexes of the spaces this server
   * holds: the triggers sent, the pulls made, the advances a commit queued,
   * how often a space was held because a change kept coming back to it, and
   * the spaces one came back to, each with the circle it came round. The
   * health route publishes it.
   */
  currencyDelivery(): CurrencyDeliveryReport {
    const now = Date.now();
    let armed = 0;
    for (const readers of this.#currencyArmed.values()) armed += readers.size;
    const spaces: CurrencyDeliveryReport["spaces"] = [];
    for (const [space, trail] of this.#currencyTrails) {
      if (trail.circle === undefined) continue;
      spaces.push({
        space,
        origin: trail.origin,
        hops: trail.hops,
        laps: trail.laps,
        circle: [...trail.circle],
        holds: trail.holds,
        gapMs: trail.gapMs,
        ...(trail.heldUntil > now && { heldUntil: trail.heldUntil }),
      });
    }
    spaces.sort((a, b) => b.holds - a.holds || b.laps - a.laps);
    return {
      ...this.#currencyDelivery,
      armed,
      spaces: spaces.slice(0, CURRENCY_DELIVERY_SPACES_MAX),
    };
  }

  /**
   * The spaces `source` tells of the next change to an instance they
   * registered. Diagnostics and tests only.
   */
  currencyReadersArmedOn(source: string): string[] {
    return [...this.#currencyArmed.get(source)?.keys() ?? []];
  }

  /**
   * The engine of `source`, a space whose store a slice of another space
   * read, or `undefined` where this server cannot ask it: another owner
   * holds the space, it has no store, or it is deleted.
   */
  async #currencySourceEngine(
    source: string,
  ): Promise<Engine.Engine | undefined> {
    if (
      this.options.ownsSpace !== undefined && !this.options.ownsSpace(source)
    ) return undefined;
    // A record names the space, and opening a store that is not there
    // would make one.
    if (!(await this.#spaceStoreExists(source))) return undefined;
    const engine = await this.#openEngine(source);
    return this.#deletedRefusal(engine, source) === null ? engine : undefined;
  }

  /**
   * Returns a check of whether the space `source` may tell another space of
   * an instance of its store: a shared one always, and a user's or a
   * session's own only while the actor its key names holds READ on
   * `source` (protocol.md §2). A read that names no one instance is told of
   * nothing. Each actor is looked up once.
   */
  #currencyGrantCheck(
    sourceEngine: Engine.Engine,
    source: string,
  ): (instance: CurrencyInstance) => boolean {
    const granted = new Map<string, boolean>();
    return ({ scopeKey }) => {
      if (scopeKey === "space") return true;
      const actor = identityOfScopeKey(scopeKey)?.principal;
      if (actor === undefined) return false;
      let verdict = granted.get(actor);
      if (verdict === undefined) {
        verdict = this.#foreignGrantOn(sourceEngine, source, actor, "READ")
          .granted;
        granted.set(actor, verdict);
      }
      return verdict;
    };
  }

  /**
   * Forgets what `space`'s index holds of each instance of `source` it may
   * not be told of any longer, because the actor the instance is the own
   * of holds no READ on `source` now, and drops `space`'s registration of
   * it there. Each slice that read one is marked `2`.
   *
   * @returns Whether a slice was marked.
   */
  #forgetUngrantedCurrencyReads(
    engine: Engine.Engine,
    space: string,
    source: string,
    sourceEngine: Engine.Engine,
  ): boolean {
    const mayBeTold = this.#currencyGrantCheck(sourceEngine, source);
    const refused = selectCurrencyImports(engine, { space, source }).filter((
      instance,
    ) => !mayBeTold(instance));
    if (refused.length === 0) return false;
    unregisterCurrencyReads(sourceEngine, {
      space: source,
      reader: space,
      reads: refused,
    });
    return forgetCurrencyImports(engine, {
      space,
      source,
      instances: refused,
    }).length > 0;
  }

  /**
   * Hands `space`'s serving loop `marked`, the slices its own request
   * marked, with the slices an advance made on another request marked since
   * the loop last asked.
   */
  #takeCurrencyMarks(
    space: string,
    marked: CurrencyMarked[],
  ): CurrencyMarked[] {
    const owed = this.#currencyMarksOwed.get(space);
    if (owed === undefined) return marked;
    this.#currencyMarksOwed.delete(space);
    return [...owed.values(), ...marked];
  }

  /**
   * Keeps `marked`, slices of `space` an advance marked on a request that
   * was not its serving loop's, for that loop's next request, and tells the
   * loop. The loop re-arms a root it holds unstarted from the seq a slice
   * was marked at, which no later advance returns.
   */
  #oweCurrencyMarks(space: string, marked: readonly CurrencyMarked[]): void {
    if (marked.length === 0) return;
    let owed = this.#currencyMarksOwed.get(space);
    if (owed === undefined) {
      owed = new Map();
      this.#currencyMarksOwed.set(space, owed);
    }
    for (const entry of marked) {
      const key = `${entry.slice}\0${entry.piece}`;
      const known = owed.get(key);
      if (known === undefined || entry.seq < known.seq) owed.set(key, entry);
    }
    this.#notifyCurrencyChanged(space);
  }

  /**
   * Tells each armed reader of `space` that registered an instance whose
   * row moved since its pull, once, and disarms it, and shortens the arming
   * of each reader armed for longer than `space` may now be rested on.
   * Called after each change to `space`'s currency index, whose rows are
   * current by then.
   */
  #tellCurrencyReaders(space: string, engine: Engine.Engine): void {
    try {
      this.#tellArmedCurrencyReaders(space, engine);
    } finally {
      // The index changed, and a reader may have been disarmed or had its
      // arming shortened: each can change which demand carried into `space`
      // stands.
      this.#refreshCarriedDemand(space);
    }
  }

  /** Helper for `#tellCurrencyReaders()`, which tells the armed readers. */
  #tellArmedCurrencyReaders(space: string, engine: Engine.Engine): void {
    const armed = this.#currencyArmed.get(space);
    if (armed === undefined || armed.size === 0) return;
    const moved = selectCurrencyReadersMoved(engine, {
      space,
      since: armed.toldThrough,
    });
    armed.toldThrough = moved.position;
    let step: CurrencyTrailStep | undefined;
    for (const { reader, position } of moved.readers) {
      const pulledAt = armed.get(reader)?.position;
      if (pulledAt === undefined || position <= pulledAt) continue;
      armed.delete(reader);
      step ??= this.#currencyTrailFrom(space);
      this.#triggerCurrencyReader(reader, step);
      this.#queueFollowForCarriedDemand(reader, space);
    }
    // A reader armed for longer than `space` now holds was told a later
    // time, or none, by a pull made before a slice here was recorded as
    // expiring sooner, or before `space` was armed with a space it reads
    // for a limited time.
    const until = this.#currencyRestsUntil(space, engine);
    if (until !== undefined) this.#shortenCurrencyArmings(space, until);
  }

  /**
   * Shortens to `until` the arming of each reader armed with `space` for
   * longer, and tells that reader, once `space` may be rested on only until
   * then. Nothing in `space` moved, so the reader stays armed and pulls
   * nothing, and its loop judges again, which returns it that time.
   * Disarming it instead would have it pull again, and where it is read
   * back by `space`, round a circle of spaces, the trigger would disarm
   * `space` in turn, whose pull would arm the reader for longer again: the
   * circle would go round with nothing moving in it, and never yield. A
   * reader shortened may itself be rested on only until `until`, so its own
   * readers are shortened in turn, which ends at the first space whose
   * readers are armed until then or sooner.
   *
   * @returns Whether a reader of `space` was shortened. The caller brings
   * the demand carried into `space` into line.
   */
  #shortenCurrencyArmings(space: string, until: number): boolean {
    const armed = this.#currencyArmed.get(space);
    if (armed === undefined) return false;
    const shortened: string[] = [];
    for (const [reader, entry] of armed) {
      if (entry.until !== undefined && entry.until <= until) continue;
      armed.set(reader, { ...entry, until });
      shortened.push(reader);
    }
    for (const reader of shortened) {
      this.#notifyCurrencyChanged(reader);
      if (this.#shortenCurrencyArmings(reader, until)) {
        this.#refreshCarriedDemand(reader);
      }
    }
    return shortened.length > 0;
  }

  /**
   * The time until which another space may rest on hearing nothing from
   * `space`, or `undefined` where no time bounds it: the earliest time a
   * slice of `space` expires at, or `space`'s own arming with a space it
   * reads runs out. No commit reports either.
   */
  #currencyRestsUntil(
    space: string,
    engine: Engine.Engine,
  ): number | undefined {
    let until = selectCurrencyNextExpiry(engine, { space });
    const now = Date.now();
    for (const source of selectCurrencySources(engine, { space })) {
      const armed = this.#currencyArmed.get(source)?.get(space)?.until;
      // An arming that ran out bounds nothing: `space` pulls from that
      // source again before another space rests on it, except round a
      // circle of spaces, where the time would never move on.
      if (armed === undefined || armed <= now) continue;
      if (until === undefined || armed < until) until = armed;
    }
    return until;
  }

  /**
   * The step a trigger from `space` carries: one hop further along the
   * change behind the latest trigger `space` was sent, or the first hop of
   * a change of its own where none reached it.
   */
  #currencyTrailFrom(space: string): CurrencyTrailStep {
    const trail = this.#currencyTrails.get(space);
    if (trail === undefined) {
      this.#currencyOrigins += 1;
      return { origin: this.#currencyOrigins, hops: 1, path: [space] };
    }
    return {
      origin: trail.origin,
      hops: trail.hops + 1,
      path: [...trail.path, space],
    };
  }

  /**
   * Notes that a trigger carrying `step` reached `space`. A change `space`
   * has not been sent before starts its trail over, and ends a hold. The
   * same change arriving through more triggers than before has come back
   * round a circle of spaces, which is a lap; arriving through no more, it
   * is a further change of a space upstream, and changes nothing. At
   * `CURRENCY_TRIGGER_LAPS_MAX` laps `space` is held, for twice as long as
   * its last hold unless it was left alone for as long again as that one
   * lasted.
   */
  #noteCurrencyTrail(space: string, step: CurrencyTrailStep): void {
    const trail = this.#currencyTrails.get(space);
    // The spaces before this one's first appearance are not on the circle.
    const from = step.path.indexOf(space);
    const path = from < 0 ? step.path : step.path.slice(from);
    if (trail === undefined || trail.origin !== step.origin) {
      this.#currencyTrails.set(space, {
        origin: step.origin,
        hops: step.hops,
        laps: 0,
        path,
        // What is known of the space's earlier circles is kept, for the
        // report.
        ...(trail?.circle !== undefined && { circle: trail.circle }),
        holds: trail?.holds ?? 0,
        gapMs: 0,
        heldUntil: 0,
      });
      return;
    }
    if (step.hops <= trail.hops) return;
    trail.hops = step.hops;
    trail.path = path;
    trail.circle = path;
    trail.laps += 1;
    if (trail.laps < CURRENCY_TRIGGER_LAPS_MAX) return;
    const now = Date.now();
    const rested = now - trail.heldUntil > trail.gapMs;
    trail.gapMs = trail.gapMs === 0 || rested
      ? CURRENCY_HOLD_BASE_MS
      : Math.min(trail.gapMs * 2, CURRENCY_HOLD_MAX_MS);
    trail.heldUntil = now + trail.gapMs;
    trail.laps = 0;
    trail.holds += 1;
    this.#currencyDelivery.holds += 1;
    console.warn(
      `memory v2: a change came back to the space ${space} ` +
        `${CURRENCY_TRIGGER_LAPS_MAX} times, round ` +
        `${[...path, space].join(" -> ")}; no space rests on its currency ` +
        `index for ${trail.gapMs} ms`,
    );
  }

  /** Whether `space` is held, so that no other space rests on it. */
  #currencyHeld(space: string): boolean {
    return (this.#currencyTrails.get(space)?.heldUntil ?? 0) > Date.now();
  }

  /**
   * Tells every armed reader of `space` that it may have moved, and disarms
   * them: `space` no longer hears of each change to a space it reads, so
   * no reader may rest on hearing nothing from it. `step` is what the
   * triggers carry, where a change is behind them.
   */
  #disarmCurrencyReaders(space: string, step?: CurrencyTrailStep): void {
    const armed = this.#currencyArmed.get(space);
    if (armed === undefined || armed.size === 0) return;
    const readers = [...armed.keys()];
    armed.clear();
    this.#refreshCarriedDemand(space);
    for (const reader of readers) {
      this.#triggerCurrencyReader(reader, step);
      this.#queueFollowForCarriedDemand(reader, space);
    }
  }

  /**
   * Delivers a trigger to `reader`, which a space it reads has just
   * disarmed: something in that space may have moved. `step` says which
   * change is behind the trigger and how far it has come, where one is. The
   * reader's serving loop is told, and judges again where it holds a root
   * unstarted. Nothing is pulled here. The reader's own armed readers are
   * told in turn, since what the reader computes from that space may have
   * moved with it. A reader is told at most once between two pulls, so one
   * trigger ends at the first space already told.
   */
  #triggerCurrencyReader(reader: string, step?: CurrencyTrailStep): void {
    this.#currencyDelivery.triggers += 1;
    if (step !== undefined) this.#noteCurrencyTrail(reader, step);
    this.#notifyCurrencyChanged(reader);
    this.#disarmCurrencyReaders(
      reader,
      step === undefined ? undefined : this.#currencyTrailFrom(reader),
    );
  }

  /**
   * Queues an advance of `space`'s currency cursor behind a commit that was
   * just admitted, where a reader is armed and none is queued: the advance
   * is what finds whether an instance a reader registered changed. It runs
   * in a transaction of its own once the commit has landed.
   */
  #queueCurrencyAdvance(space: string): void {
    const armed = this.#currencyArmed.get(space);
    if (armed === undefined || armed.size === 0) return;
    if (this.#currencyAdvancesQueued.has(space)) return;
    this.#currencyAdvancesQueued.add(space);
    this.#currencyDelivery.advancesQueued += 1;
    const advancing = Promise.resolve().then(async () => {
      // A commit admitted from here on queues another.
      this.#currencyAdvancesQueued.delete(space);
      if (this.#closed) return;
      const engine = await this.#openEngine(space);
      this.#oweCurrencyMarks(space, advanceCurrencyCursor(engine, { space }));
      this.#tellCurrencyReaders(space, engine);
    }).catch((error) => {
      console.warn(
        `memory v2: the currency advance queued for ${space} failed`,
        error,
      );
    }).finally(() => {
      this.#currencyAdvancing.delete(advancing);
    });
    this.#currencyAdvancing.add(advancing);
  }

  /** Settles once no advance a commit queued is waiting or running. */
  async #currencyAdvancesSettled(): Promise<void> {
    while (this.#currencyAdvancing.size > 0) {
      await Promise.all(this.#currencyAdvancing);
    }
  }

  /**
   * Brings what `space`'s currency index holds of each of `sources` up to
   * what that space reports now. `visiting` holds the spaces a request is
   * already bringing up to date, so that spaces that read each other are
   * each followed once.
   *
   * @returns Whether a slice of `space` was marked.
   */
  async #followCurrencySources(
    engine: Engine.Engine,
    space: string,
    sources: readonly string[],
    visiting: Set<string>,
  ): Promise<boolean> {
    let marked = false;
    for (const source of sources) {
      if (await this.#followCurrencySource(engine, space, source, visiting)) {
        marked = true;
      }
    }
    return marked;
  }

  /**
   * Helper for `#followCurrencySources()`, which follows one source. A
   * source `space` is armed with has told it nothing since its last pull,
   * and is not asked until the time that arming runs to has come. One that
   * cannot be asked, or is held, is forgotten,
   * which marks each slice that read it. Any other is pulled from, and arms
   * `space` in the same step. A source that is pulled from or held follows
   * the spaces it reads itself first, so that it hears of a change upstream
   * of it: that is what a reader armed with it rests on, and what ends a
   * hold early.
   */
  async #followCurrencySource(
    engine: Engine.Engine,
    space: string,
    source: string,
    visiting: Set<string>,
  ): Promise<boolean> {
    let armed = this.#currencyArmed.get(source);
    const sourceEngine = await this.#currencySourceEngine(source);
    if (sourceEngine === undefined) {
      armed?.delete(space);
      this.#refreshCarriedDemand(source);
      return forgetCurrencySource(engine, { space, source }).length > 0;
    }
    const resting = armed?.get(space);
    if (
      resting !== undefined && !this.#currencyHeld(source) &&
      (resting.until === undefined || resting.until > Date.now())
    ) return false;
    if (!visiting.has(source)) {
      visiting.add(source);
      const marked = await this.#followCurrencySources(
        sourceEngine,
        source,
        selectCurrencySources(sourceEngine, { space: source }),
        visiting,
      );
      // The source's own loop may hold a root unstarted on a slice this
      // marked.
      if (marked) this.#notifyCurrencyChanged(source);
    }
    if (this.#currencyHeld(source)) {
      this.#currencyArmed.get(source)?.delete(space);
      this.#refreshCarriedDemand(source);
      return forgetCurrencySource(engine, { space, source }).length > 0;
    }
    // A grant withdrawn since `space` registered an actor's own instance
    // ends what it may be told of it.
    const ungranted = this.#forgetUngrantedCurrencyReads(
      engine,
      space,
      source,
      sourceEngine,
    );
    const pulled = pullCurrencyExports(sourceEngine, {
      space: source,
      reader: space,
      since: selectCurrencySourcePosition(engine, { space, source }),
      dropped: dropUnreadCurrencyImports(engine, { space, source }),
    });
    this.#currencyDelivery.pulls += 1;
    this.#oweCurrencyMarks(source, pulled.marked);
    armed = this.#currencyArmed.get(source);
    if (armed === undefined) {
      armed = new ArmedCurrencyReaders(pulled.position);
      this.#currencyArmed.set(source, armed);
    }
    // With no reader armed, nothing below this position is owed to anyone.
    if (armed.size === 0) armed.toldThrough = pulled.position;
    const until = this.#currencyRestsUntil(source, sourceEngine);
    armed.set(space, {
      position: pulled.position,
      ...(until !== undefined && { until }),
    });
    // The pull's advance may have moved a row another reader registered.
    this.#tellCurrencyReaders(source, sourceEngine);
    const applied = applyCurrencyImports(engine, {
      space,
      source,
      entries: pulled.entries,
      position: pulled.position,
    }).length > 0;
    return applied || ungranted;
  }

  /**
   * Stores the records a serving loop took of `space`'s pieces at a quiescent
   * point in its currency index (serving-loop.md §3b). Each instance of
   * another space that a record read is registered with that space's index
   * first, where this server holds its store and the space is not held, so
   * the record is stored against what that space reports of it.
   * Server-internal machinery and tests only.
   *
   * @returns What storing the batch found, and what `space`'s index did with
   * paths since the last call that returned it (`paths`), where it did
   * anything.
   */
  async storeCurrencyRecords(
    space: string,
    batch: Omit<CurrencyBatch, "space">,
  ): Promise<CurrencyStored & { paths?: CurrencyPathCounts }> {
    const engine = await this.#openEngine(space);
    const reads = new Map<string, CurrencyRead[]>();
    for (const record of batch.records) {
      for (const slice of record.slices) {
        for (const read of slice.reads) {
          if (read.space === space) continue;
          let instances = reads.get(read.space);
          if (instances === undefined) {
            instances = [];
            reads.set(read.space, instances);
          }
          instances.push(read);
        }
      }
    }
    let unheard = false;
    for (const [source, instances] of reads) {
      const sourceEngine = await this.#currencySourceEngine(source);
      // A read of a space that cannot be asked, or is held, is stored with
      // nothing reported of it, which leaves its slice marked.
      if (sourceEngine === undefined || this.#currencyHeld(source)) continue;
      // An instance that is a user's or a session's own is read under that
      // actor's READ grant on the source (protocol.md §2), and what the
      // source reports of it is told under the same grant. One whose actor
      // holds none is not registered, and what an earlier record registered
      // of it is forgotten, which leaves its slice marked too.
      this.#forgetUngrantedCurrencyReads(engine, space, source, sourceEngine);
      const mayBeTold = this.#currencyGrantCheck(sourceEngine, source);
      const admitted = currencyRegistrationsOf(engine, {
        space,
        source,
        reads: instances,
      }).filter(mayBeTold);
      const registered = registerCurrencyReads(sourceEngine, {
        space: source,
        reader: space,
        reads: admitted,
      });
      this.#oweCurrencyMarks(source, registered.marked);
      this.#tellCurrencyReaders(source, sourceEngine);
      applyCurrencyImports(engine, {
        space,
        source,
        entries: registered.entries,
      });
      unheard ||= this.#currencyArmed.get(source)?.has(space) !== true;
    }
    const stored = storeCurrencyRecords(engine, { ...batch, space });
    // A space no slice of the batch reads any longer may hold registrations
    // nothing here reads behind, which a pull from it drops.
    await this.#followCurrencySources(
      engine,
      space,
      stored.unread,
      new Set([space]),
    );
    this.#tellCurrencyReaders(space, engine);
    // A record that read a space `space` is not armed with rests on what a
    // registration returned, and a later change there reaches nobody here.
    // So no reader goes on resting on hearing nothing from `space`.
    if (unheard) this.#disarmCurrencyReaders(space);
    const paths = takeCurrencyPathCounts(engine);
    return {
      ...stored,
      marked: this.#takeCurrencyMarks(space, stored.marked),
      ...(paths !== undefined && { paths }),
    };
  }

  /**
   * Judges which of `roots`, ids of documents awaiting a structure load,
   * the store can serve with no piece started
   * (serving-loop.md §1), against the demand rows of `space`'s client
   * sessions as `demandForSpace()` reads them, after bringing the currency
   * index's marks up to the store's head. A root that is no result document
   * is judged as the piece its `result` back-links lead to, which is the
   * piece a structure load of it starts. A `computed:` root that one
   * recorded piece writes is judged as that piece without its back-links
   * being read, so one a session names at an instance narrower than the
   * space, which the space may hold no instance of, is judged too.
   *
   * A root that is no `computed:` document and whose stored space instance
   * is absent or carries neither a `result` field nor a pattern pointer
   * (`isPlainDocument()`) is one a structure load starts no piece from,
   * whatever writes it. It is judged as no piece and returned in `plain`.
   *
   * `scoped` are the roots demanded at an instance narrower than the space.
   * A structure load of such a root reads the serving identity's instance of
   * it before the space's, so the space instance's back-links do not say
   * which piece that load starts, and a root of `scoped` that is no
   * `computed:` document is judged as the one piece recorded as writing or
   * owning it (`selectCurrencySoleOwner()`), with no document read. Its
   * instance for each viewer who demands it is among the demand rows, so
   * that piece passes only where its slice at each such viewer's key
   * answers for the instance. One that no record names, or that the records
   * of several pieces name, is judged as no piece, and is never plain.
   *
   * A root may rest on a slice that read another space. Each space read by
   * a slice the demand rows are resolved under is followed first: one that
   * `space` is armed with is not asked, and any other is pulled from.
   *
   * A root that would pass but for slices that are stale only through
   * what is upstream of them is held: what the store holds of it is not
   * current, and starting its piece would not make it so. `running` are
   * pieces `space`'s serving loop runs already, asked about for what is
   * upstream of them alone.
   *
   * @returns The roots that pass, each with the piece it was judged as, the
   * roots a load starts no piece from, the roots that are held, the reads
   * that keep a held root or a running piece stale upstream, each with the
   * piece to start for it, how many roots each reason refused, the slices
   * marked since `space`'s serving loop last asked, and the earliest time a
   * slice of `space` expires at or its arming with a space it reads runs
   * out, where either does: the roots are to be judged again then, since no
   * commit reports it. `paths` is what `space`'s index did with paths since
   * the last call that returned it, where it did anything.
   */
  async judgeCurrencyRoots(
    space: string,
    roots: readonly string[],
    options: {
      excludePrincipal?: string;
      epoch: string;
      running?: readonly string[];
      scoped?: readonly string[];
    },
  ): Promise<{
    /**
     * The roots the store can serve, each with its piece and the pieces it
     * rests on that record a source origin, which the loop follows before
     * it leaves the root unstarted.
     */
    servable: Array<{ root: string; piece: string; origins: string[] }>;

    /**
     * The roots a structure load starts no piece from (`isPlainDocument()`),
     * absent where there is none.
     */
    plain?: string[];

    held: Array<{ root: string; piece: string; readers: string[] }>;
    upstream: CurrencyUpstreamRead[];
    refused: Partial<Record<CurrencyRefusal, number>>;
    marked: CurrencyMarked[];
    nextExpiry?: number;
    paths?: CurrencyPathCounts;
  }> {
    const engine = await this.#openEngine(space);
    const advanced = advanceCurrencyCursor(engine, { space });
    this.#tellCurrencyReaders(space, engine);
    const marked = this.#takeCurrencyMarks(space, advanced);
    const refused: Partial<Record<CurrencyRefusal, number>> = {};
    /** What every return carries besides the roots that pass. */
    const found = () => {
      const nextExpiry = this.#currencyRestsUntil(space, engine);
      const paths = takeCurrencyPathCounts(engine);
      return {
        refused,
        marked,
        ...(nextExpiry !== undefined && { nextExpiry }),
        ...(paths !== undefined && { paths }),
      };
    };
    const running = options.running ?? [];
    if (roots.length === 0 && running.length === 0) {
      return { servable: [], held: [], upstream: [], ...found() };
    }

    /** The roots a structure load starts no piece from. */
    const plain = new Set<string>();

    /** The roots demanded at an instance narrower than the space. */
    const scoped = new Set(options.scoped);

    /**
     * The recorded piece `root` leads to: the one piece recorded as deriving
     * it where it is a computed document, the one piece recorded as writing
     * or owning it where it is any other document demanded narrower than
     * the space, or else the piece its back-links reach, if they reach one.
     * A root that is no computed document and whose stored space instance is
     * plain leads to none, and is noted in `plain` unless it is demanded
     * narrower than the space.
     */
    const pieceOf = (root: string): string | undefined => {
      const deriver = selectCurrencyDeriver(engine, { space, id: root });
      if (deriver !== undefined) return deriver;
      if (scoped.has(root) && !isComputedId(root)) {
        return selectCurrencySoleOwner(engine, { space, id: root });
      }
      let id = root;
      for (let hops = 0; hops <= CURRENCY_ROOT_HOPS_MAX; hops++) {
        if (selectCurrencyPiece(engine, { piece: id }) !== undefined) {
          return id;
        }
        const document = Engine.read(engine, {
          id,
          scopeKey: "space",
        });
        if (id === root && !isComputedId(root) && isPlainDocument(document)) {
          plain.add(root);
          return undefined;
        }
        const link = document === null
          ? undefined
          : (document as Record<string, unknown>).result;
        if (!isLinkRef(link)) return undefined;
        const target = linkRefPayload(link).id;
        if (typeof target !== "string") return undefined;
        id = target;
      }
      return undefined;
    };
    const pieces = new Map<string, string>();
    for (const root of roots) {
      const piece = pieceOf(root);
      if (piece !== undefined) pieces.set(root, piece);
      else if (!plain.has(root)) {
        refused["no-record"] = (refused["no-record"] ?? 0) + 1;
      }
    }
    /** What every return carries besides what the index judged. */
    const unjudged = () => ({
      ...(plain.size > 0 && { plain: [...plain] }),
      ...found(),
    });
    if (pieces.size === 0 && running.length === 0) {
      return { servable: [], held: [], upstream: [], ...unjudged() };
    }
    const demand = this.demandForSpace(
      space,
      options.excludePrincipal === undefined
        ? {}
        : { excludePrincipal: options.excludePrincipal },
    );
    // Whose view of a slot is asked about decides which slice answers for
    // it, and the scope key of a row at the space names no pair. So each row
    // carries the session key of the pair whose session demands it, where
    // that session names a principal.
    const rows = function* (): Generator<
      CurrencyInstance & { demander?: string }
    > {
      for (const share of demand) {
        for (const row of share.rows.values()) {
          const { principal, sessionId } = row.identity ?? {};
          yield {
            id: row.id,
            scopeKey: row.scopeKey,
            ...(principal !== undefined && sessionId !== undefined && {
              demander: resolveScopeKey("session", { principal, sessionId }),
            }),
          };
        }
      }
    };
    const slices = new Set<string>([SPACE_SLICE]);
    for (const { scopeKey } of rows()) {
      if (slices.has(scopeKey)) continue;
      for (const slice of sliceChain(scopeKey)) slices.add(slice);
    }
    await this.#followCurrencySources(
      engine,
      space,
      selectCurrencySources(engine, { space, slices }),
      new Set([space]),
    );
    // What a pull marked here may have moved a row another space reads.
    this.#tellCurrencyReaders(space, engine);
    const judgment = judgeCurrencyRoots(engine, {
      space,
      roots: [...new Set(pieces.values())],
      rows: rows(),
      epoch: options.epoch,
      running,
    });
    const passing = new Set(judgment.servable);
    const holding = new Map(
      judgment.held.map(({ root, readers }) => [root, readers]),
    );
    const reasons = new Map(
      judgment.refused.map(({ root, reason }) => [root, reason]),
    );
    const origins = new Map(
      judgment.origins.map(({ root, pieces }) => [root, pieces]),
    );
    const servable: Array<
      { root: string; piece: string; origins: string[] }
    > = [];
    const held: Array<{ root: string; piece: string; readers: string[] }> = [];
    for (const [root, piece] of pieces) {
      if (passing.has(piece)) {
        servable.push({ root, piece, origins: origins.get(piece) ?? [] });
        continue;
      }
      const readers = holding.get(piece);
      if (readers !== undefined) {
        held.push({ root, piece, readers });
        continue;
      }
      const reason = reasons.get(piece);
      if (reason !== undefined) refused[reason] = (refused[reason] ?? 0) + 1;
    }
    return { servable, held, upstream: judgment.upstream, ...unjudged() };
  }

  /** (d′) DIAGNOSTIC: per-session `trackedIds.size` for a
   * space's client sessions, plus the union size (design §2.6 — the
   * demand-set size and its drift are measured, not assumed). */
  demandSetSizesForSpace(
    space: string,
    options: { excludePrincipal?: string } = {},
  ): {
    perSession: Array<
      {
        sessionId: string;
        principal?: string;
        tracked: number;
        watches: number;
      }
    >;
    unionKeys: number;
  } {
    const perSession: Array<
      {
        sessionId: string;
        principal?: string;
        tracked: number;
        watches: number;
      }
    > = [];
    const union = new Set<string>();
    for (const session of this.#sessions.sessionsForSpace(space)) {
      if (
        isServingSessionOf(session, options.excludePrincipal)
      ) {
        continue;
      }
      perSession.push({
        sessionId: session.id,
        ...(session.principal === undefined
          ? {}
          : { principal: session.principal }),
        tracked: session.trackedIds.size,
        watches: session.watches.length,
      });
      for (const key of session.trackedIds) union.add(key);
    }
    return { perSession, unionKeys: union.size };
  }

  /**
   * Attach (or clear) the ExecutorHost's in-process observer
   * (serving-loop.md §1 planes (b)/(d)). One observer per server: a
   * second attach replaces the first, which only the one host per
   * process should ever do.
   */
  setServerExecutionObserver(
    observer: ServerExecutionObserver | undefined,
  ): void {
    this.#serverExecutionObserver = observer;
    if (observer?.sessionChanged !== undefined) {
      for (const event of this.#sessions.snapshot()) {
        this.#notifySessionChanged(event);
      }
      for (const space of this.#carriedDemand.keys()) {
        for (const event of this.#carriedSnapshot(space)) {
          this.#notifySessionChanged(event);
        }
      }
    }
  }

  /**
   * Records that no serving loop serves `space`, and why, or with `undefined`
   * that one may again. Every view on the space carries the reason in its
   * plan while the record stands (`ViewPlan.unserved`), a view registered
   * meanwhile in the plan its registration returns, and each session holding
   * a view on the space is sent its plans again when the record changes. It
   * places, starts and parks nothing: what serves the space is the serving
   * loop's to decide, and this only reports what it decided.
   */
  setSpaceUnserved(space: string, reason: UnservedReason | undefined): void {
    if (this.#unservedSpaces.get(space) === reason) return;
    if (reason === undefined) this.#unservedSpaces.delete(space);
    else this.#unservedSpaces.set(space, reason);
    let viewing = false;
    for (const session of this.#sessions.sessionsForSpace(space)) {
      if (session.views.length === 0) continue;
      session.viewPlansPending = true;
      viewing = true;
    }
    // A pass in which the space's documents count as untouched sends each
    // viewing session a frame of its plans alone.
    if (viewing) this.markSpaceDirty(space, []);
  }

  /**
   * The session lifecycle events that bring a mirror of `space`'s sessions
   * up to date, as installing an observer replays them for every space.
   */
  sessionSnapshot(space: string): SessionLifecycleEvent[] {
    return [...this.#sessions.snapshot(space), ...this.#carriedSnapshot(space)];
  }

  /** The demands carried into `space`, each as the opening of a session. */
  #carriedSnapshot(space: string): SessionLifecycleEvent[] {
    return this.#carriedSessions(space).map(({ sessionId, principal }) => ({
      kind: "opened" as const,
      space,
      sessionId,
      ...(principal !== undefined && { principal }),
    }));
  }

  /** The demands carried into `space`, from every reading space. */
  #carriedSessions(space: string): CarriedSession[] {
    const carried: CarriedSession[] = [];
    for (const sessions of this.#carriedDemand.get(space)?.values() ?? []) {
      for (const session of sessions.values()) carried.push(session);
    }
    return carried;
  }

  /**
   * Replaces the demand the reading space `reader` carries into `space`
   * with `rows` (serving-loop.md §3b): each instance a run of `reader` read
   * here under the actor of a client session, which then demands it here
   * as if it watched it. A row for the actor's own instance is admitted
   * only where the actor holds READ on `space`, as a named scoped read is
   * (protocol.md §2). A row for a shared instance is admitted without that,
   * and then stands with no pair, as an anonymous session's does: the
   * piece that computes it is loaded, and nothing is run for the actor. A
   * row is refused where its origin is not a live client session on this
   * server, which a serving session of `excludePrincipal`
   * (`isServingSessionOf()`) is not; where that session is anonymous, and
   * so names no actor to carry; where its instance is another actor's; and
   * where this server cannot ask `space`'s store. A row stands until
   * `reader` replaces it or its origin session ends.
   *
   * `reader` may be `space` itself: its loop then offers the instances its
   * own index named as stale upstream of what a session demands, so that
   * the pieces that write them start (serving-loop.md §1, "A root stale
   * upstream"). Each of those rows stands, and an origin that is a session
   * of `space` is carried as a pair without the grant being asked.
   *
   * @returns How many of `rows` were refused.
   */
  async setCarriedDemand(
    space: string,
    reader: string,
    rows: readonly CarriedDemandRow[],
    options: { excludePrincipal?: string } = {},
  ): Promise<{ refused: number }> {
    const engine = rows.length === 0
      ? undefined
      : await this.#currencySourceEngine(space);
    let refused = 0;
    const next = new Map<
      string,
      {
        origin: CarriedDemandRow["origin"];
        principal: string | undefined;
        rows: Map<string, DemandedInstanceRow>;
      }
    >();
    /**
     * Whether a principal reads `space`, asked once for each, apart for an
     * origin in `space` and one in another space.
     */
    const granted = new Map<string, boolean>();
    for (const row of rows) {
      const origin = this.#sessions.peek(
        row.origin.space,
        row.origin.sessionId,
      );
      const principal = origin?.principal;
      const actor = row.scopeKey === "space"
        ? principal
        : identityOfScopeKey(row.scopeKey)?.principal;
      let admitted = engine !== undefined && origin !== undefined &&
        !isServingSessionOf(origin, options.excludePrincipal) &&
        principal !== undefined && actor === principal;
      // Whether the actor holds READ here, and so is carried as a pair.
      let reads = false;
      if (admitted) {
        // A session of `space` itself reads it already: its own loop offers
        // a row for it, for a piece upstream of what it demands.
        const own = row.origin.space === space;
        const asked = `${own}\0${principal!}`;
        let verdict = granted.get(asked);
        if (verdict === undefined) {
          verdict = own ||
            this.#foreignGrantOn(engine!, space, principal!, "READ").granted;
          granted.set(asked, verdict);
        }
        reads = verdict;
        // A serving loop reads a shared instance of another space whoever
        // it runs for (protocol.md §2b), so the demand for one stands
        // without the actor. The actor's own instance is read under the
        // actor's grant alone, and so is demanded under it.
        admitted = verdict || row.scopeKey === "space";
      }
      if (!admitted) {
        refused += 1;
        continue;
      }
      const sessionId = carriedSessionId(reader, row.origin);
      let session = next.get(sessionId);
      if (session === undefined) {
        session = {
          origin: { ...row.origin },
          principal: reads ? principal : undefined,
          rows: new Map(),
        };
        next.set(sessionId, session);
      }
      session.rows.set(toDirtyKey(row.id, row.scopeKey), {
        id: row.id,
        scope: row.scope,
        scopeKey: row.scopeKey,
        ...(reads && {
          identity: { principal: principal!, sessionId: row.origin.sessionId },
        }),
        root: true,
        origin: session.origin,
      });
    }
    let offered = this.#carriedOffered.get(space);
    if (next.size === 0) {
      offered?.delete(reader);
      if (offered?.size === 0) this.#carriedOffered.delete(space);
    } else {
      if (offered === undefined) {
        offered = new Map();
        this.#carriedOffered.set(space, offered);
      }
      offered.set(
        reader,
        new Map(
          [...next].map(([sessionId, { origin, principal, rows }]) => [
            sessionId,
            { sessionId, origin, principal, share: { sessionId, rows } },
          ]),
        ),
      );
    }
    this.#refreshCarriedDemand(space);
    // What is proven current is proven for a reading space that hears of
    // the next change, so one that offers demand is armed first. A space
    // that offers demand to itself asks for what its own index named stale,
    // and every such row stands.
    if (next.size > 0 && reader !== space) {
      await this.#followForCarriedDemand(reader, space);
    }
    return { refused };
  }

  /**
   * Has `reader` pull from `source`, which arms it, where it offers demand
   * there and is not armed: `source`'s index can then prove an instance
   * `reader` read current, and the offered row for it need not stand.
   */
  async #followForCarriedDemand(reader: string, source: string): Promise<void> {
    if (this.#carriedOffered.get(source)?.has(reader) !== true) return;
    const engine = await this.#currencySourceEngine(reader);
    if (engine === undefined || this.#closed) return;
    const marked = await this.#followCurrencySource(
      engine,
      reader,
      source,
      new Set([reader]),
    );
    // The reader's own loop may hold a root unstarted on a slice this
    // marked.
    if (marked) this.#notifyCurrencyChanged(reader);
  }

  /**
   * Queues a pull by `reader` from `source`, which has just disarmed it,
   * made where `reader` offers demand there when the pull runs
   * (`#followForCarriedDemand()`).
   */
  #queueFollowForCarriedDemand(reader: string, source: string): void {
    const following = Promise.resolve().then(() =>
      this.#followForCarriedDemand(reader, source)
    ).catch((error) => {
      console.warn(
        `memory v2: the pull queued for ${reader} from ${source} failed`,
        error,
      );
    }).finally(() => {
      this.#currencyAdvancing.delete(following);
    });
    this.#currencyAdvancing.add(following);
  }

  /**
   * Brings the demand that stands in `space` into line with what the
   * reading spaces offered, and tells the serving host of each change. An
   * offered row stands unless `space`'s currency index proves its instance
   * current: the reading space registered the instance and is armed with
   * `space` for no limited time, so that it hears of the next change, and
   * the index holds the instance as one no piece here is behind on. With a
   * row that stands, stands a row for each piece the index records as
   * writing its document, for the same pair. Called whenever
   * what is offered, the index, or the arming may have changed.
   */
  #refreshCarriedDemand(space: string): void {
    const offered = this.#carriedOffered.get(space);
    let readers = this.#carriedDemand.get(space);
    if (offered === undefined && readers === undefined) return;
    const engine = this.#resolvedEngines.get(space);
    /** What to tell the serving host, once the rows below are in place. */
    const told: Array<() => void> = [];
    for (
      const reader of new Set([
        ...offered?.keys() ?? [],
        ...readers?.keys() ?? [],
      ])
    ) {
      const armed = this.#currencyArmed.get(space)?.get(reader);
      const rests = engine !== undefined && armed !== undefined &&
        armed.until === undefined && !this.#currencyHeld(space);
      const held = readers?.get(reader) ?? new Map<string, CarriedSession>();
      const stands = new Map<string, CarriedSession>();
      for (const [sessionId, session] of offered?.get(reader) ?? []) {
        const rows = new Map(
          [...session.share.rows].filter(([, row]) =>
            !rests ||
            selectCurrencyExport(engine, {
                space,
                id: row.id,
                scopeKey: row.scopeKey,
              })?.stale !== false
          ),
        );
        if (rows.size === 0) continue;
        // A serving loop starts no piece for a demanded document that a
        // computation derives, and an instance that is an actor's own may
        // not exist yet for it to find the piece from. So each piece the
        // index records as writing a row's document is demanded with it,
        // for the same pair.
        if (engine !== undefined) {
          for (const row of [...rows.values()]) {
            for (
              const piece of selectCurrencyWriters(engine, {
                space,
                id: row.id,
              })
            ) {
              const key = toDirtyKey(piece, "space");
              if (rows.has(key)) continue;
              rows.set(key, {
                id: piece,
                scope: "space",
                scopeKey: "space",
                ...(row.identity !== undefined && { identity: row.identity }),
                root: true,
                origin: session.origin,
              });
            }
          }
        }
        stands.set(sessionId, {
          ...session,
          share: { sessionId, rows },
        });
      }
      for (const [sessionId, session] of [...held]) {
        if (stands.has(sessionId)) continue;
        held.delete(sessionId);
        told.push(() => {
          this.#notifySessionChanged({ kind: "removed", space, sessionId });
          this.#notifyCarriedDemandChanged(space, session);
        });
      }
      for (const [sessionId, session] of stands) {
        const before = held.get(sessionId);
        if (
          before !== undefined &&
          before.share.rows.size === session.share.rows.size &&
          [...session.share.rows.keys()].every((key) =>
            before.share.rows.has(key)
          )
        ) continue;
        held.set(sessionId, session);
        told.push(() => {
          if (before === undefined) {
            this.#notifySessionChanged({
              kind: "opened",
              space,
              sessionId,
              ...(session.principal !== undefined &&
                { principal: session.principal }),
            });
            this.#notifySessionOpened(space);
          }
          this.#notifyCarriedDemandChanged(space, session);
        });
      }
      if (held.size === 0) {
        readers?.delete(reader);
      } else {
        if (readers === undefined) {
          readers = new Map();
          this.#carriedDemand.set(space, readers);
        }
        readers.set(reader, held);
      }
    }
    if (readers?.size === 0) this.#carriedDemand.delete(space);
    // The host asks what stands when it is told, so it is told once every
    // row is in place.
    for (const tell of told) tell();
  }

  /**
   * Drops every demand carried for the session `sessionId` of `origin`,
   * which has ended, from each space it was carried into.
   */
  #dropCarriedDemandOf(origin: string, sessionId: string): void {
    for (const [space, readers] of [...this.#carriedOffered]) {
      let dropped = false;
      for (const [reader, offered] of [...readers]) {
        for (const [id, session] of [...offered]) {
          if (
            session.origin.space !== origin ||
            session.origin.sessionId !== sessionId
          ) continue;
          offered.delete(id);
          dropped = true;
        }
        if (offered.size === 0) readers.delete(reader);
      }
      if (readers.size === 0) this.#carriedOffered.delete(space);
      if (dropped) this.#refreshCarriedDemand(space);
    }
  }

  /** Tells the serving host that the demand `session` carries changed. */
  #notifyCarriedDemandChanged(space: string, session: CarriedSession): void {
    const observer = this.#serverExecutionObserver;
    if (observer?.demandChanged === undefined) return;
    try {
      observer.demandChanged(
        space,
        "watch",
        session.principal,
        session.sessionId,
      );
    } catch (error) {
      console.warn(
        "memory v2: server-execution observer threw on demandChanged",
        error,
      );
    }
  }

  /**
   * Installs what runs `pattern.lifecycle` requests, or with `undefined`
   * removes it. The server advertises `patternLifecycle` from the next
   * `hello` on while one is installed. Connections that said `hello` before
   * keep the flags they were given, and a request one of them sends after
   * the handler is removed is refused.
   */
  setPatternLifecycleHandler(
    handler: PatternLifecycleHandler | undefined,
  ): void {
    this.#patternLifecycle = handler;
  }

  /**
   * Installs what runs `served` requests, or with `undefined` removes it.
   * The server advertises `servedRequests` from the next `hello` on while
   * one is installed, as `setPatternLifecycleHandler` advertises
   * `patternLifecycle`; a request sent after the handler is removed is
   * refused as unavailable.
   */
  setServedRequestHandler(handler: ServedRequestHandler | undefined): void {
    this.#servedRequests = handler;
  }

  /**
   * Watch every commit this server admits: a session transact, a
   * delegated append, the server's own direct write, and the serving
   * loop's wave commits, each reported after the engine has applied it.
   * Any number of watchers attach — the host's own observer above is
   * separate and unaffected — and the returned function detaches one.
   *
   * This is the store's "something landed" edge, and it reports the
   * commits a client's own subscription does not: a doc outside every
   * replica's watch set, and the serving loop's own bookkeeping.
   * `docs/development/waiting-in-tests.md` covers what a test does
   * with it.
   */
  watchAdmittedCommits(
    watcher: (notice: AdmittedCommitNotice) => void,
  ): () => void {
    this.#admittedCommitWatchers.add(watcher);
    return () => {
      this.#admittedCommitWatchers.delete(watcher);
    };
  }

  #notifyCommitAdmitted(notice: AdmittedCommitNotice): void {
    // A change of the space after a commit a client authored there is one
    // with no trigger behind it.
    if (notice.class === "authored") this.#currencyTrails.delete(notice.space);
    this.#queueCurrencyAdvance(notice.space);
    const observer = this.#serverExecutionObserver;
    if (observer?.commitAdmitted !== undefined) {
      try {
        observer.commitAdmitted(notice);
      } catch (error) {
        // Admission never fails because the observer threw; the host's
        // catch-up scan (selectCommitsSince) covers a dropped notice.
        console.warn(
          "memory v2: server-execution observer threw on commitAdmitted",
          error,
        );
      }
    }
    for (const watcher of this.#admittedCommitWatchers) {
      try {
        watcher(notice);
      } catch (error) {
        console.warn(
          "memory v2: admitted-commit watcher threw",
          error,
        );
      }
    }
  }

  #notifySessionChanged(event: SessionLifecycleEvent): void {
    const observer = this.#serverExecutionObserver;
    if (observer?.sessionChanged === undefined) return;
    try {
      observer.sessionChanged(event);
    } catch (error) {
      console.warn(
        "memory v2: server-execution observer threw on sessionChanged",
        error,
      );
    }
  }

  #notifySessionOpened(space: string): void {
    const observer = this.#serverExecutionObserver;
    if (observer?.sessionOpened === undefined) return;
    try {
      observer.sessionOpened(space);
    } catch (error) {
      console.warn(
        "memory v2: server-execution observer threw on sessionOpened",
        error,
      );
    }
  }

  #notifyCurrencyChanged(space: string): void {
    const observer = this.#serverExecutionObserver;
    if (observer?.currencyChanged === undefined) return;
    try {
      observer.currencyChanged(space);
    } catch (error) {
      console.warn(
        "memory v2: server-execution observer threw on currencyChanged",
        error,
      );
    }
  }

  #notifyViewsChanged(space: string, sessionId: string): void {
    const observer = this.#serverExecutionObserver;
    if (observer?.viewsChanged === undefined) return;
    try {
      observer.viewsChanged(space, sessionId);
    } catch (error) {
      console.warn(
        "memory v2: server-execution observer threw on viewsChanged",
        error,
      );
    }
  }

  #notifyDemandChanged(
    space: string,
    reason: DemandChangeReason,
    session: SessionState,
    sessionId?: string,
  ): void {
    const observer = this.#serverExecutionObserver;
    if (observer?.demandChanged === undefined) return;
    try {
      observer.demandChanged(
        space,
        reason,
        session.principal,
        sessionId,
        session.servingOwn,
        session.notDemand,
      );
    } catch (error) {
      console.warn(
        "memory v2: server-execution observer threw on demandChanged",
        error,
      );
    }
  }

  /**
   * The serving loop reports its own wave commit (which entered the store
   * through the co-hosted engine plane, not through any session) so push
   * fires for it: dirtiness keyed by scope INSTANCE (M4), no origin — a
   * derived commit fans out authoritatively to every subscriber — and the
   * feed record reaches the observer like any admission (the SpaceServer
   * skips its own by class + holder — serving-loop.md §3's self-echo).
   */
  noteExecutorCommit(notice: AdmittedCommitNotice): void {
    const keys = notice.writes.map((write) =>
      toDirtyKey(write.id, write.scopeKey)
    );
    // Push priority (Phase 6, protocol.md §3): the wave's derived rows
    // are the content subscribers wait on — classify their dirty keys so
    // the flush loop can order sessions carrying them ahead of bulk.
    if (notice.class === "derived" && keys.length > 0) {
      let derived = this.#derivedDirtyBySpace.get(notice.space);
      if (derived === undefined) {
        derived = new Set();
        this.#derivedDirtyBySpace.set(notice.space, derived);
      }
      for (const key of keys) derived.add(key);
    }
    this.markSpaceDirty(notice.space, keys);
    this.#notifyCommitAdmitted(notice);
  }

  /**
   * Whether `session` is `space`'s serving session on this server: the
   * SpaceServer's own loopback session, which reached the server from this
   * process and whose principal holds the space's lease (protocol.md §2's
   * read row) under the holder component its connection names. A session
   * from another process carries the same principal, as does one from
   * another serving worker of this process, so the connection decides.
   */
  #isServingSession(space: string, session: SessionState): boolean {
    if (session.principal === undefined) return false;
    const connection = session.ownerConnectionId === null
      ? undefined
      : this.#connections.get(session.ownerConnectionId);
    return connection?.inProcess === true &&
      this.#executionLeases.holderOf(space) ===
        executionLeaseHolder(
          session.principal,
          connection.leaseHolderInstance,
        );
  }

  /**
   * The read-side admission row (protocol.md §2, ratified LD5; amended by
   * owner routing R3): a read naming an explicit `entity_scope_key` is
   * admitted for the space's own serving session on this server
   * (`#isServingSession`), which derives every instance and may name any,
   * and for a session of the delegating class, the identities of the
   * deployment's serving processes, wherever it runs: a routed session from the process
   * serving another space, or an in-process session reading a space it
   * does not serve. Such a session names an actor's instance under that
   * actor's READ grant on the space (the grant-scoped read, RULED
   * 2026-10-27). A lease held here admits only the session that holds it
   * in this process: a sibling process's session carries the same
   * principal over a connection that is not in process. Everyone else
   * naming a key is REJECTED; a read naming none resolves from the session
   * as today, and never reaches this method: each caller first checks
   * `#namesExplicitInstance()` synchronously, so the unnamed path adds no
   * microtask boundary between the request's authorization and its
   * evaluation (the ACL revocation-race invariant).
   *
   * The one unnamed-read refusal is the serving session's foreign scoped
   * read (`#denyForeignServingScopedRead`): a session under the serving
   * binding reading a SCOPED root of a space it does not serve here,
   * WITHOUT an instance name, would silently resolve the service
   * identity's (empty) instance. It refuses loudly instead; the serving
   * runtime names foreign instances or does not read them.
   */
  async #denyExplicitInstanceReads(
    space: string,
    session: SessionState,
    entries: Iterable<{
      branch: string;
      root: GraphQuery["roots"][number];
    }>,
  ): Promise<V2Error | undefined> {
    this.#assertRoutedAuthority(session);
    // The wire collapse guard, for the sessions the row refuses
    // (server-execution v2 stage A, OW17's wire leg): such a session's
    // frames and query results carry scope NAMES, so two instances of one
    // (branch, id, scope) would be indistinguishable on its wire and its
    // client cache would keep only one (WatchView keys by
    // branch/id/scope) — refused loudly at admission instead of silently
    // losing an instance. A session the row admits is exempt: its frames
    // carry `scope_key` per entry (the admission below is what keys
    // them), and its query results carry `scopeKey` per snapshot, so it
    // may legitimately name two instances of one doc — that IS the
    // serving replica holding both the service instance and a demander's
    // instance of one doc. Keyless roots resolve to the session's own
    // instance, so an explicit key equal to it is fine — only two
    // DIFFERENT effective instances conflict. Evaluated synchronously
    // (before the admission's await) and RAISED only on the refusing
    // arm.
    const identity = this.#sessionScopeIdentity(session);
    const instanceByAddress = new Map<string, string>();
    let collapse: V2Error | undefined;
    const rows = [...entries];
    for (const { branch, root } of rows) {
      if (
        root.entityScopeKey !== undefined && !isScopeKey(root.entityScopeKey)
      ) {
        return toError(
          "ProtocolError",
          `malformed entity_scope_key "${root.entityScopeKey}" on read ` +
            `root ${root.id}`,
        );
      }
      if (collapse !== undefined) continue;
      const scopeName = root.scope ?? "space";
      const instanceKey = root.entityScopeKey ??
        (canResolveScopeKey(root.scope, identity)
          ? resolveScopeKey(root.scope, identity)
          : undefined);
      if (instanceKey === undefined) continue;
      const addressKey = `${branch}\0${scopeName}\0${root.id}`;
      const existing = instanceByAddress.get(addressKey);
      if (existing === undefined) {
        instanceByAddress.set(addressKey, instanceKey);
      } else if (existing !== instanceKey) {
        collapse = toError(
          "ProtocolError",
          `read set resolves two instances of (${root.id}, ${scopeName}) ` +
            `— "${existing}" and "${instanceKey}" — which this session's ` +
            "wire cannot distinguish (frames carry scope names for a " +
            "session the read row refuses, protocol.md §1); name one " +
            "instance per (branch, id, scope), or read as the space's " +
            "serving session or the service identity (protocol.md §2's " +
            "read row: an admitted session's frames carry scope_key)",
        );
      }
    }
    if (!getServerExecutionConfig()) {
      return toError(
        "ProtocolError",
        "reads naming an entity_scope_key are unclaimable while " +
          "EXPERIMENTAL_SERVER_EXECUTION is off (protocol.md §2)",
      );
    }
    const engine = await this.#openEngine(space);
    if (!this.#isServingSession(space, session)) {
      if (
        session.principal === undefined ||
        !this.#isDelegatingPrincipal(session.principal)
      ) {
        // The collapse refusal is the more specific message for a
        // refused session whose read set is ambiguous on its (unkeyed)
        // wire.
        return collapse ?? toError(
          "ProtocolError",
          "read naming an entity_scope_key rejected: the requester is " +
            "not the deployment's service identity and does not serve " +
            "this space on this memory server (protocol.md §2's read row)",
        );
      }
      // The grant-scoped read (protocol.md §2, RULED 2026-10-27): a
      // service session reading a space it does not serve here names an
      // instance of an actor that space's own ACL grants READ — the
      // actor's own instance under the actor's own grant, the read twin
      // of §2b's write grant — or is refused. Resolved against the engine
      // already open, mode-independently, as the write probe resolves its
      // grant: this is the serving plane's rule, not the client ACL
      // rollout, so neither the service-DID blanket nor the missing-ACL
      // compat arm applies, and a key naming no actor grants nothing.
      for (const { root } of rows) {
        const key = root.entityScopeKey;
        if (key === undefined || key === "space") continue;
        const actor = identityOfScopeKey(key)?.principal;
        const verdict = actor === undefined
          ? { granted: false as const, reason: `"${key}" names no actor` }
          : this.#foreignGrantOn(engine, space, actor, "READ");
        if (!verdict.granted) {
          return toError(
            "ProtocolError",
            `read naming entity_scope_key "${key}" on root ${root.id} ` +
              `rejected: ${verdict.reason} — a foreign scoped instance is ` +
              "read under its actor's own READ grant on the space " +
              "(protocol.md §2's grant-scoped read)",
          );
        }
      }
    }
    session.leaseHolderReads = true;
    return undefined;
  }

  /** Whether any read root names an explicit instance — the sync gate
   * that keeps the no-key path free of added awaits. */
  #namesExplicitInstance(
    roots: Iterable<GraphQuery["roots"][number]>,
  ): boolean {
    for (const root of roots) {
      if (root.entityScopeKey !== undefined) return true;
    }
    return false;
  }

  /**
   * The serving session's foreign scoped read, refused fail-closed
   * (protocol.md §2's grant-scoped read; RULED 2026-08-13 as the
   * precondition, 2026-10-27 as the grant). A session under the serving
   * binding (`actingAs: "space-owner"`, the serving runtime's) reading a
   * SCOPED root of a space it does not serve on this server
   * (`#isServingSession`), without naming an `entity_scope_key`, would
   * silently resolve the service identity's (empty) instance — the FP2
   * silent-empty-instance trap, cross-space edition. Refused loudly, from
   * a routed session as from an in-process one. The space's own serving
   * session keeps today's tolerated collapsed-view behavior for its
   * unnamed scoped reads (the OW17 residual), and every other session
   * resolves its own instance.
   *
   * FULLY SYNCHRONOUS (called without await at the three read sites):
   * ordinary client reads keep sharing one engine turn with their
   * authorization (the ACL revocation-race invariant). The lease map is
   * synchronous, so the serving check adds no boundary.
   */
  #denyForeignServingScopedRead(
    space: string,
    session: SessionState,
    roots: Iterable<ReadAdmissionRoot>,
  ): V2Error | undefined {
    if (!getServerExecutionConfig()) return undefined;
    if (session.servingBinding !== true) return undefined;
    let unnamedScopedRoot: string | undefined;
    for (const root of roots) {
      if (
        root.entityScopeKey === undefined && (root.scope ?? "space") !== "space"
      ) {
        unnamedScopedRoot = `${root.id} (scope "${root.scope}")`;
        break;
      }
    }
    if (unnamedScopedRoot === undefined) return undefined;
    if (this.#isServingSession(space, session)) return undefined;
    return toError(
      "ProtocolError",
      `scoped read of ${unnamedScopedRoot} refused: the requesting ` +
        `session is a serving runtime's reading space ${space}, which ` +
        "it does not serve on this memory server, without naming an " +
        "entity_scope_key — resolving it from the service identity's " +
        "envelope would silently read an empty instance (protocol.md " +
        "§2's grant-scoped read)",
    );
  }

  /** The identity a session's scoped reads and cache keys resolve
   * against (the querying session's own — protocol.md §1). */
  #sessionScopeIdentity(session: SessionState): ScopeKeyIdentity {
    return {
      ...(session.principal === undefined
        ? {}
        : { principal: session.principal }),
      sessionId: session.id,
    };
  }

  #stageConflictRefreshDirtyIds(
    space: string,
    session: SessionState,
    commit: ClientCommit,
  ): void {
    const startedAt = performance.now();
    session.pendingCaughtUpLocalSeq = Math.max(
      session.pendingCaughtUpLocalSeq,
      commit.localSeq,
    );
    const identity = this.#sessionScopeIdentity(session);
    const ids = new Set<string>();
    const addInstanceKey = (id: string, scope: CellScope | undefined) => {
      // A rejected commit's scoped addresses resolve against the
      // rejected session's own identity (M4 instance keys). A scope the
      // session holds no identity for could not have applied or been
      // read by it — skip rather than throw on the repair path.
      if (!canResolveScopeKey(scope, identity)) return;
      ids.add(toDirtyKey(id, resolveScopeKey(scope, identity)));
    };
    for (const operation of commit.operations) {
      if (operation.op === "sqlite") continue; // no entity id
      addInstanceKey(operation.id, operation.scope);
    }
    for (const read of commit.reads.confirmed) {
      addInstanceKey(read.id, read.scope);
    }
    for (const read of commit.reads.pending) {
      addInstanceKey(read.id, read.scope);
    }
    this.markSpaceDirty(space, ids);
    timing.timeDetailed(
      () =>
        JSON.stringify({
          space,
          session: session.id,
          localSeq: commit.localSeq,
          dirty: [...ids],
          operations: commit.operations.length,
          confirmedReads: commit.reads.confirmed.length,
          pendingReads: commit.reads.pending.length,
        }),
      startedAt,
      "memory",
      "refresh",
      "conflict",
    );
  }

  async flushSessions(spaces?: Iterable<string>): Promise<void> {
    this.#cancelScheduledRefresh();
    // The same waiting-against-working split the connection's receive keeps,
    // one level coarser: a flush PASS, not a frame. `memory/flush/queue` is
    // how long this pass waited for the flush in front of it,
    // `memory/flush/refresh` how long its own evaluation and sending took —
    // across every dirty space the pass selected and every frame those
    // sessions were owed, so it is a batch cost and dividing it by anything
    // to recover a per-frame one is unsound. What it does bound is how long
    // a client's push can sit behind the server's own fan-out: push latency
    // is at least the refresh delay plus these two.
    const requestedAt = performance.now();
    const run = async () => {
      const refreshStart = Date.now();
      const startedAt = performance.now();
      timing.time(requestedAt, startedAt, "memory", "flush", "queue");
      try {
        await this.#refreshLoop(
          spaces === undefined ? undefined : new Set(spaces),
        );
      } finally {
        timing.time(startedAt, "memory", "flush", "refresh");
        this.#lastRefreshDurationMs = Math.max(
          0,
          Date.now() - refreshStart,
        );
        if (spaces !== undefined && this.#dirtySpaces.size > 0) {
          this.#scheduleRefresh();
        }
      }
    };

    const refreshing = (this.#refreshing?.then(run, run) ?? run()).finally(
      () => {
        if (this.#refreshing === refreshing) {
          this.#refreshing = null;
        }
      },
    );
    this.#refreshing = refreshing;
    await refreshing;
  }

  #scheduleRefresh(): void {
    if (
      this.options.subscriptionRefreshDelayMs === "manual" ||
      this.#dirtySpaces.size === 0 || this.#refreshTurn !== null
    ) {
      return;
    }
    this.#refreshTurn = armTurn(
      () => {
        this.#refreshTurn = null;
        void this.#flushScheduledSessions();
      },
      this.options.subscriptionRefreshDelayMs ?? SUBSCRIPTION_REFRESH_DELAY_MS,
    );
  }

  /**
   * Helper for the refresh timer, which waits for the connection queues to
   * drain and then flushes the scheduled sessions, logging a failure rather
   * than throwing it, since the timer has no caller to surface one to.
   */
  async #flushScheduledSessions(): Promise<void> {
    await this.#waitForConnectionQueuesToDrain(
      Math.max(
        MIN_REFRESH_QUEUE_DRAIN_WAIT_MS,
        this.#lastRefreshDurationMs * 2,
      ),
    );
    try {
      await this.flushSessions();
    } catch (error) {
      // The failed batch was requeued and rescheduled by refreshLoop; a
      // timer-driven pass has no caller to surface to, so log rather than
      // leak an unhandled rejection.
      console.warn("memory v2: scheduled refresh failed; requeued", error);
    }
  }

  async #waitForConnectionQueuesToDrain(
    maxWaitMs: number,
  ): Promise<void> {
    const deadlineMs = Date.now() + maxWaitMs;
    await Promise.all(
      [...this.#connections.values()].map((connection) =>
        connection.waitForReceiveQueueToDrain(deadlineMs)
      ),
    );
  }

  #cancelScheduledRefresh(): void {
    if (this.#refreshTurn !== null) {
      this.#refreshTurn.cancel();
      this.#refreshTurn = null;
    }
    if (this.#connections.size === 0) {
      this.#dirtySpaces.clear();
      this.#dirtyDocsBySpace.clear();
      this.#dirtyOriginsBySpace.clear();
      this.#derivedDirtyBySpace.clear();
    }
  }

  /**
   * Runs one transaction or fan-out turn at a time for `space`.
   *
   * A transaction arriving during fan-out waits for that turn to finish. Locks
   * for other spaces remain independent, so the latency coupling is local to
   * one space.
   */
  async #withSpacePublicationLock<T>(
    space: string,
    run: () => Promise<T>,
  ): Promise<T> {
    const previous = this.#publicationBySpace.get(space) ?? Promise.resolve();
    const release = Promise.withResolvers<void>();
    const queued = previous.then(() => release.promise);
    this.#publicationBySpace.set(space, queued);

    await previous;
    try {
      return await run();
    } finally {
      release.resolve();
      if (this.#publicationBySpace.get(space) === queued) {
        this.#publicationBySpace.delete(space);
      }
    }
  }

  /** Waits until every queued per-space publication turn has settled. */
  async #drainSpacePublicationLocks(): Promise<void> {
    while (this.#publicationBySpace.size > 0) {
      await Promise.all(this.#publicationBySpace.values());
    }
  }

  async #refreshLoop(initial?: Set<string>): Promise<void> {
    let pending = initial;
    while (true) {
      if (initial === undefined && this.#dirtySpaces.size > 0) {
        await this.#waitForConnectionQueuesToDrain(
          Math.max(
            MIN_REFRESH_QUEUE_DRAIN_WAIT_MS,
            this.#lastRefreshDurationMs * 2,
          ),
        );
      }
      const spaces = pending ? [...pending] : [...this.#dirtySpaces];
      if (spaces.length === 0) {
        return;
      }

      pending = undefined;

      // Push priority (Phase 6, protocol.md §3): spaces carrying derived
      // novelty flush ahead of spaces with only bulk/authored content —
      // the cross-space half of "derived commits flush first" (the
      // per-session half is refreshDirty's two-pass). Stable partition:
      // insertion order is preserved within each group.
      spaces.sort((left, right) => {
        const leftDerived = (this.#derivedDirtyBySpace.get(left)?.size ?? 0) > 0
          ? 0
          : 1;
        const rightDerived =
          (this.#derivedDirtyBySpace.get(right)?.size ?? 0) > 0 ? 0 : 1;
        return leftDerived - rightDerived;
      });

      for (const space of spaces) {
        await this.#withSpacePublicationLock(space, async () => {
          // A space a caller names that nothing dirtied has no batch to send:
          // every write and every owed frame marks its space dirty, and an
          // absent batch would otherwise read as one that dirtied everything.
          if (!this.#dirtySpaces.has(space)) return;
          // Removed at its own processing turn (CT-1927): pre-deleting the
          // whole selection meant a failure mid-batch stranded every
          // not-yet-processed space — dirty maps intact but the space no
          // longer discoverable.
          this.#dirtySpaces.delete(space);
          const dirtyIds = this.#dirtyDocsBySpace.get(space);
          if (dirtyIds !== undefined) {
            this.#dirtyDocsBySpace.delete(space);
          }
          const dirtyOrigins = this.#dirtyOriginsBySpace.get(space);
          if (dirtyOrigins !== undefined) {
            this.#dirtyOriginsBySpace.delete(space);
          }
          // Push priority (Phase 6): consume the batch's derived-key
          // classification with the batch.
          const derivedDirty = this.#derivedDirtyBySpace.get(space);
          if (derivedDirty !== undefined) {
            this.#derivedDirtyBySpace.delete(space);
          }
          // Fan-out is a scheduled/batched timer decoupled from transact, so it
          // must be its own root span. `root: true` makes that explicit — the
          // context manager propagates the active context into timer callbacks,
          // so without it this span could parent under whichever memory.transact
          // happened to schedule the refresh.
          const aclChangedElsewhere = this.#aclChangedElsewhere.delete(space);
          try {
            if (aclChangedElsewhere) {
              // An ACL change written through another connection: revoke
              // the sessions it deauthorized and notice the admissions it
              // allows, as an ACL commit of this server's own does when it
              // lands, before any frame of this turn can reach a revoked
              // session.
              const engine = await this.#openEngine(space);
              this.#accessListChanged(engine, space);
              // The list changed through another connection to the store,
              // in a commit this process did not make, so the retirement
              // follows it in a transaction of its own
              // (`retireUnownedInvites`). A server of this build retired in
              // its own commit already, and this finds nothing to do.
              this.#publishRetirement(
                space,
                retireUnownedInvites(engine, space, Date.now()),
              );
            }
            await tracer.startActiveSpan(
              "memory.fanout",
              { root: true },
              async (span) => {
                const startedAt = performance.now();
                span.setAttribute("space.did", space);
                span.setAttribute("subscriber.count", this.#connections.size);
                span.setAttribute("dirty.count", dirtyIds?.size ?? 0);
                try {
                  if (derivedDirty !== undefined && derivedDirty.size > 0) {
                    // Push priority (Phase 6, protocol.md §3): two-phase
                    // fan-out — every connection's derived-subscribed
                    // sessions evaluate and send BEFORE any connection's
                    // bulk-only sessions, so a big authored blob's
                    // evaluation never heads-of-line a derived frame
                    // anywhere in the serialized chain.
                    let prioritized = 0;
                    for (const connection of this.#connections.values()) {
                      prioritized += await connection.refreshDirty(
                        space,
                        dirtyIds,
                        dirtyOrigins,
                        { derivedDirty, group: "prioritized" },
                        true,
                      );
                    }
                    let followers = 0;
                    for (const connection of this.#connections.values()) {
                      followers += await connection.refreshDirty(
                        space,
                        dirtyIds,
                        dirtyOrigins,
                        { derivedDirty, group: "followers" },
                        true,
                      );
                    }
                    if (prioritized > 0 && followers > 0) {
                      this.notePushPrioritySplit(prioritized, followers);
                    }
                  } else {
                    for (const connection of this.#connections.values()) {
                      await connection.refreshDirty(
                        space,
                        dirtyIds,
                        dirtyOrigins,
                        undefined,
                        true,
                      );
                    }
                  }
                } finally {
                  timing.timeDetailed(
                    () =>
                      JSON.stringify({
                        space,
                        dirty: dirtyIds === undefined ? null : [...dirtyIds],
                        derived: derivedDirty?.size ?? 0,
                        connections: this.#connections.size,
                      }),
                    startedAt,
                    "memory",
                    "refresh",
                    "batch",
                  );
                  span.end();
                }
              },
            );
          } catch (error) {
            // Requeue the consumed batch (CT-1927): the dirty state was taken
            // before fan-out, so a failure here would otherwise orphan it —
            // no later refresh fires unless another write happens, and the
            // batched refresh is the delivery path the staged catch-up
            // markers rely on. Merge UNDER anything that accrued meanwhile
            // (newer provenance wins), reschedule, and rethrow so callers
            // see the failure.
            this.#dirtySpaces.add(space);
            if (aclChangedElsewhere) {
              this.#aclChangedElsewhere.add(space);
            }
            if (dirtyIds !== undefined) {
              let current = this.#dirtyDocsBySpace.get(space);
              if (current === undefined) {
                current = new Set();
                this.#dirtyDocsBySpace.set(space, current);
              }
              let currentOrigins = this.#dirtyOriginsBySpace.get(space);
              for (const id of dirtyIds) {
                if (current.has(id)) {
                  // The id was re-dirtied while the failed batch was in
                  // flight. Provenance survives only when BOTH batches agree
                  // on the same session; otherwise the merged novelty is
                  // mixed and must fan out authoritatively — restoring the
                  // newer origin alone would echo-suppress the consumed
                  // batch's foreign/unattributed novelty (CT-1927 review).
                  const restoredOrigin = dirtyOrigins?.get(id);
                  const currentOrigin = currentOrigins?.get(id);
                  if (
                    currentOrigin !== undefined &&
                    restoredOrigin?.sessionId !== currentOrigin.sessionId
                  ) {
                    currentOrigins?.delete(id);
                  }
                  continue;
                }
                current.add(id);
                const origin = dirtyOrigins?.get(id);
                if (origin !== undefined) {
                  if (currentOrigins === undefined) {
                    currentOrigins = new Map();
                    this.#dirtyOriginsBySpace.set(space, currentOrigins);
                  }
                  currentOrigins.set(id, origin);
                }
              }
            }
            // Push priority (Phase 6): re-merge the consumed batch's
            // derived classification alongside the requeued ids (union —
            // a key derived in EITHER batch still carries undelivered
            // derived novelty).
            if (derivedDirty !== undefined && derivedDirty.size > 0) {
              let currentDerived = this.#derivedDirtyBySpace.get(space);
              if (currentDerived === undefined) {
                currentDerived = new Set();
                this.#derivedDirtyBySpace.set(space, currentDerived);
              }
              for (const id of derivedDirty) currentDerived.add(id);
            }
            this.#scheduleRefresh();
            throw error;
          }
        });
      }

      if (initial !== undefined) {
        return;
      }
    }
  }

  /**
   * Helper for `#openEngineInner()`, which respells `space`'s bare-DID labels
   * before its engine is served (`cfc-bare-did-migration.ts`). A failure is
   * reported and serves the store as it stands, so it never makes the space
   * unservable.
   */
  async #retireBareDidLabels(
    engine: Engine.Engine,
    space: string,
  ): Promise<void> {
    try {
      const report = await retireBareDidLabels(engine, { space });
      if (report.rewritten > 0) {
        console.info(
          `memory v2: respelled the bare-DID labels of ${report.rewritten} ` +
            `document instance(s) in ${space}`,
        );
      }
      for (const { id, scopeKey, reason } of report.skipped) {
        console.error(
          `memory v2: could not respell the bare-DID labels of ${id} ` +
            `(${scopeKey}) in ${space}: ${reason}`,
        );
      }
    } catch (error) {
      console.error(
        `memory v2: respelling the bare-DID labels of ${space} failed`,
        error,
      );
    }
  }

  /**
   * The co-hosted direct-engine access of server-execution v2
   * (serving-loop.md §1): the wave commit step's sink runs its store
   * transaction (per-doc re-verification + derived-class apply + basis rows)
   * against this engine. Server-internal machinery and tests only — nothing
   * session-facing reaches an engine directly.
   */
  engineForSpace(space: string): Promise<Engine.Engine> {
    return this.#openEngine(space);
  }

  /**
   * Whether `space`'s store holds stream events no serving loop has
   * delivered, read from the store as it stands (serving-loop.md §1's second
   * ACTIVE criterion). Rejects when the store cannot be opened or read.
   */
  async hasUndeliveredEvents(space: string): Promise<boolean> {
    const engine = await this.#openEngine(space);
    return Engine.selectPendingStreamEventDocs(engine).length > 0;
  }

  /**
   * The map from space to execution lease holder (serving-loop.md §2), which
   * this server's serving loop acquires and releases through. Server-internal
   * machinery and tests only, like `engineForSpace()`.
   */
  get executionLeases(): ExecutionLeases {
    return this.#executionLeases;
  }

  /**
   * Writes the failure notice of a refused delegated append onto its source
   * event's stream entry (serving-loop.md §5), as a derived-class commit of the
   * serving loop's own: admitted against `executionLeases` under `holder`, as the
   * session it commits in, and not fanned out to sessions. The lookup and the
   * patch run with nothing between them, so the array index the patch names is
   * the entry's. Writes nothing for an entry compacted away, since the notice
   * never outlives the entry it annotates (events.md §4), or for one that already
   * carries this notice.
   *
   * @throws {ProtocolError} when a notice is due and `holder` does not hold the
   * space's lease.
   */
  async commitDeliveryFailureNotice(
    { space, holder, localSeq, sourceEvent, failure }: {
      space: string;
      holder: string;

      /** The serving loop's own number for the commit. */
      localSeq: number;

      /** The source event, and the stream document that holds its entry. */
      sourceEvent: { sidecarId: string; eventId: string };

      /** What the notice says: the refused append, its target, and why. */
      failure: { eventId: string; targetSpace: string; reason: string };
    },
  ): Promise<void> {
    const engine = await this.#openEngine(space);
    const doc = Engine.read(engine, { id: sourceEvent.sidecarId });
    const entries = ((doc?.value ?? {}) as {
      entries?: Array<
        {
          eventId?: string;
          deliveryFailures?: Array<{ eventId: string }>;
        } | null
      >;
    }).entries ?? [];
    const index = entries.findIndex((entry) =>
      entry?.eventId === sourceEvent.eventId
    );
    if (index < 0) return;
    const existing = entries[index]?.deliveryFailures ?? [];
    if (existing.some(({ eventId }) => eventId === failure.eventId)) return;
    Engine.applyCommit(engine, {
      sessionId: holder,
      space,
      commitClass: "derived",
      holder,
      commit: {
        localSeq,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "patch",
          id: sourceEvent.sidecarId,
          patches: [{
            op: "replace",
            path: `/value/entries/${index}/deliveryFailures`,
            value: [...existing, failure],
          }],
        }],
      },
    });
  }

  /**
   * The structural write grant for a FOREIGN provisioning write
   * (server-execution v2 Phase 5; protocol.md §2b; serving-loop.md
   * §3d's accept gate): whether `principal` — the CARRIED acting
   * identity of a served run — holds authority to write `space`. The
   * wave's accumulation gate consults this per crossing, so "admitted
   * iff carriage" becomes a real authorization predicate instead of a
   * vacuous shape check (carriage is minted for every acting run).
   *
   * The one grant is a structural fact this process holds, never a trust
   * widening: the target's OWN ACL document grants the principal (or
   * `ANYONE`) WRITE/OWNER — the same per-space grant structure the client
   * session path enforces. Checked mode-independently: this gate is the
   * serving plane's normative fail-closed interim (protocol.md §2's
   * posture), not the client ACL rollout, so `acl.mode: "off"` does not
   * disable it, the service-DID blanket (`#isServicePrincipal`) does NOT
   * apply (resolving ambient service authority is the lunch-wall class),
   * and the missing-ACL-populated-legacy compat arm does not apply either
   * (fail closed; the per-DOC grant resolution stays OW13's owed
   * hardening). A principal's own home space is granted here, by the
   * OWNER entry its genesis ACL names; equality with the space DID grants
   * nothing by itself.
   *
   * A space whose store does not exist grants nothing: a space is created
   * by its genesis ACL commit before anything writes into it, so a write
   * aimed at a DID no store holds names a space nobody created. The probe
   * asks without creating — the open-engine map first, then the store
   * path — because `#openEngine()` materializes a store as a side effect.
   *
   * Anything else refuses — including a malformed space name, so a
   * carriage-bearing write to a garbage space string can never
   * silently provision a store on the co-hosted server.
   */
  async foreignWriteAuthorityFor(
    space: string,
    principal: string | undefined,
  ): Promise<ForeignAuthorityVerdict> {
    return await this.#foreignAuthorityFor(space, principal, "WRITE");
  }

  /**
   * The structural read grant for a FOREIGN scoped read made on a carried
   * actor's behalf (protocol.md §2's grant-scoped read; serving-loop.md
   * §3b): whether `principal` — the actor whose instance a serving
   * runtime's read of another space names — holds READ on `space`. The
   * serving runtime's storage plane asks this before such a read leaves
   * it, and admission asks the same question of the engine it has open
   * (`#denyExplicitInstanceReads`), so a producer that skipped the probe
   * is refused at the wire.
   *
   * Everything `foreignWriteAuthorityFor` says of its grant holds here
   * with READ in place of WRITE: the target's own ACL document is the one
   * grant, checked mode-independently, with neither the service-DID
   * blanket nor the missing-ACL compat arm, and a malformed space name or
   * a space no store holds grants nothing.
   */
  async foreignReadAuthorityFor(
    space: string,
    principal: string | undefined,
  ): Promise<ForeignAuthorityVerdict> {
    return await this.#foreignAuthorityFor(space, principal, "READ");
  }

  /**
   * The two foreign authority probes' shared body: the checks on the space
   * name, the actor and the store's existence, then
   * `#foreignGrantOn` against the space's engine.
   */
  async #foreignAuthorityFor(
    space: string,
    principal: string | undefined,
    requirement: ForeignAuthorityRequirement,
  ): Promise<ForeignAuthorityVerdict> {
    const rule = requirement === "WRITE" ? "protocol.md §2b" : "protocol.md §2";
    if (!WELL_FORMED_SPACE_DID.test(space)) {
      return {
        granted: false,
        reason: `"${space}" is not a space DID — refusing to resolve (or ` +
          `provision) a store for a malformed space name (${rule})`,
      };
    }
    if (principal === undefined || principal === "") {
      return {
        granted: false,
        reason: requirement === "WRITE"
          ? "no acting principal — a foreign provisioning write is " +
            "admitted only under a carried actor's grant (protocol.md §2b)"
          : "no acting principal — a foreign scoped read is admitted only " +
            "under the carried actor's own grant (protocol.md §2)",
      };
    }
    if (!(await this.#spaceStoreExists(space))) {
      return {
        granted: false,
        reason: `no space has the DID ${space} — a space exists once its ` +
          `genesis ACL commit lands (${rule})`,
      };
    }
    const engine = await this.#openEngine(space);
    return this.#foreignGrantOn(engine, space, principal, requirement);
  }

  /**
   * Whether the ACL `engine` stores for `space` grants `principal` (or
   * `ANYONE`) `requirement`: the one structural grant both foreign
   * authority probes and the read admission resolve, fail-closed for a
   * missing, malformed, ownerless or retracted list.
   */
  #foreignGrantOn(
    engine: Engine.Engine,
    space: string,
    principal: string,
    requirement: ForeignAuthorityRequirement,
  ): ForeignAuthorityVerdict {
    const state = this.#aclState(engine, space);
    if (state.kind === "valid") {
      const capability = state.acl[principal] ?? state.acl[ANYONE_USER] ??
        null;
      if (capability !== null && isCapable(capability, requirement)) {
        return { granted: true };
      }
      return {
        granted: false,
        reason: `the ACL of ${space} grants ${principal} ` +
          `${capability ?? "nothing"} (${requirement} required)`,
      };
    }
    if (state.kind === "deleted") {
      return {
        granted: false,
        reason: `Space ${space} is deleted`,
        deleted: true,
      };
    }
    return {
      granted: false,
      reason: state.kind === "missing"
        ? `${space} exists with no ACL document — the serving plane fails ` +
          "closed (protocol.md §2's interim; the client path's legacy " +
          "compat arm is a rollout accommodation, not a grant)"
        : `${space} has a malformed, ownerless, or retracted ACL`,
    };
  }

  /** Whether a store for `space` already exists, WITHOUT creating one
   * (`#openEngine()` materializes stores as a side effect). An open (or opening) engine
   * exists by definition; a file-backed store exists iff its file
   * does; a memory-backed store exists only while an engine holds it. */
  async #spaceStoreExists(space: string): Promise<boolean> {
    if (this.#engines.has(space)) return true;
    if (this.#store === undefined) return false;
    const url = resolveSpaceStoreUrl(
      this.#store,
      space as `did:${string}:${string}`,
    );
    if (url.protocol !== "file:") return false;
    try {
      return await FS.exists(Path.fromFileUrl(url));
    } catch {
      return false;
    }
  }

  /**
   * Opens the engine for `space`, or hands back the one already open or
   * opening. An opener a test supplied wraps the whole step.
   */
  #openEngine(
    space: string,
    purpose?: "sqlite-read",
  ): Promise<Engine.Engine> {
    const opener = this.#engineOpener;
    if (opener !== undefined) {
      return opener(space, (space) => this.#openEngineInner(space), purpose);
    }
    return this.#openEngineInner(space);
  }

  /**
   * Helper for `#openEngine()`, which does the opening: an engine already
   * open or opening is handed back; otherwise one is opened at the space's
   * store URL, its directory created first when the store is a file, and
   * indexed while it opens. A closed server refuses instead.
   */
  #openEngineInner(space: string): Promise<Engine.Engine> {
    if (this.#closed) {
      return Promise.reject(
        new Error(`This memory server is closed: no engine for \`${space}\``),
      );
    }

    const existing = this.#engines.get(space);
    if (existing !== undefined) {
      return existing;
    }

    const url = this.#store
      ? resolveSpaceStoreUrl(
        this.#store,
        space as `did:${string}:${string}`,
      )
      : new URL(`memory:///${encodeURIComponent(space)}`);
    const opened = (async () => {
      if (url.protocol === "file:") {
        await FS.ensureDir(Path.toFileUrl(Path.dirname(Path.fromFileUrl(url))));
      }
      const engine = await Engine.open({
        url,
        operationCodecs: this.#operationCodecs,
        operationCheckpointInterval: this.options.operationCheckpointInterval,
        documentCacheBudgetBytes: this.options.documentCacheBudgetBytes,
        documentCacheMaxEntries: this.options.documentCacheMaxEntries,
        storeReadsDigest: this.options.storeReadsDigest,
        documentCacheCoordinator: this.#documentCacheCoordinator,
        executionLeases: this.#executionLeases,
        // Every commit this engine decides, on whichever path, counts
        // toward the space's commit rate; the engine is this space's, so
        // the space is known here whatever the committing caller named.
        commitObserver: (decision) =>
          this.#observeCommit({ ...decision, space }),
      });
      if (this.options.retireBareDidLabels === true) {
        await this.#retireBareDidLabels(engine, space);
      }
      return engine;
    })();
    // The SYNC engine view, which the read paths that must not add a
    // microtask boundary consult.
    opened.then((engine) => {
      if (this.#engines.get(space) === opened) {
        this.#resolvedEngines.set(space, engine);
      }
    }, () => {
      if (this.#engines.get(space) === opened) {
        this.#engines.delete(space);
        this.#resolvedEngines.delete(space);
      }
    });
    this.#engines.set(space, opened);
    return opened;
  }
}

/**
 * The `holdings` a request may carry (`SessionHolding[]`): absent stays
 * absent; a present value must be a list of well-formed holdings, and a
 * malformed one fails the whole message as unparseable — a client that
 * declares holdings it cannot spell is not silently delivered in full.
 */
const parseHoldings = (
  value: FabricValue,
): SessionHolding[] | undefined | null => {
  if (value === undefined) return undefined;
  if (!Array.isArray(value)) return null;
  const holdings: SessionHolding[] = [];
  for (const entry of value) {
    if (
      !isFabricPlainObject(entry) ||
      typeof entry.id !== "string" ||
      !isNonNegativeInteger(entry.seq) ||
      (entry.scope !== undefined && !isCellScope(entry.scope)) ||
      (entry.branch !== undefined && typeof entry.branch !== "string") ||
      (entry.deleted !== undefined && entry.deleted !== true)
    ) {
      return null;
    }
    holdings.push({
      id: entry.id as SessionHolding["id"],
      ...(entry.scope === undefined ? {} : { scope: entry.scope }),
      ...(entry.branch === undefined ? {} : { branch: entry.branch }),
      seq: entry.seq,
      ...(entry.deleted === true ? { deleted: true } : {}),
    });
  }
  return holdings;
};

const isCellScope = (value: unknown): value is CellScope =>
  value === "space" || value === "user" || value === "session";

function isSqliteNamedParamEntries(
  value: unknown,
): value is SqliteNamedParamsWire {
  return Array.isArray(value) &&
    value.every((entry) =>
      Array.isArray(entry) && entry.length === 2 && typeof entry[0] === "string"
    );
}

/**
 * A client message refused before it was understood, with the id of the
 * request it carried so that the refusal can be answered on that request:
 * `oversized` for one standing for more slots than the server admits
 * (`MAX_UNTRUSTED_MESSAGE_SLOTS` unless it was given another limit), `invalid` for one that decoded but failed metadata expansion or
 * request-shape validation.
 */
export type RejectedClientMessage = {
  type: "oversized" | "invalid";
  requestId: string;
};

/**
 * Deletes from `entries` every entry whose instance is outside the
 * applicable set of `identity` (protocol.md §3): the push filter a session's
 * frames pass through unless it was admitted explicit-instance reads.
 */
export const deleteInapplicableEntries = (
  entries: Map<string, { readonly scopeKey: string }>,
  identity: ScopeKeyIdentity,
): void => {
  for (const [key, entry] of entries) {
    if (!scopeKeyApplicableTo(entry.scopeKey, identity)) entries.delete(key);
  }
};

/**
 * Decodes and validates one message from a client. A message that decodes but
 * is then refused is reported as `invalid` on its root `requestId` when that
 * is a bounded identifier (see `isRoutedIdentifier()`); the result is `null`
 * for a message that cannot be decoded, or that is refused without a usable
 * request id to answer it on. Negotiated commit metadata expands after bounded
 * wire decoding and before request-shape validation or downstream CFC checks.
 */
export const parseClientMessage = (
  payload: string,
  options: {
    commitLabelTableV1?: boolean;
    groupedCommitReadsV1?: boolean;
    slotLimit?: number;
  } = {},
): ClientMessage | RejectedClientMessage | null => {
  let parsed: FabricValue;
  try {
    parsed = decodeMemoryBoundary(payload, options.slotLimit);
  } catch (error) {
    if (error instanceof SlotLimitError) {
      const requestId = error.rootScalar("requestId");
      if (typeof requestId === "string") {
        return { type: "oversized", requestId };
      }
    }
    return null;
  }
  const requestId = isFabricPlainObject(parsed) ? parsed.requestId : undefined;
  const rejected: RejectedClientMessage | null = isRoutedIdentifier(requestId)
    ? { type: "invalid", requestId }
    : null;
  try {
    if (isFabricPlainObject(parsed) && Object.hasOwn(parsed, "groupedReads")) {
      if (options.groupedCommitReadsV1 !== true) return rejected;
      parsed = expandCommitReads(
        parsed,
        payload,
        options.slotLimit ?? MAX_UNTRUSTED_MESSAGE_SLOTS,
      );
    }
    if (options.commitLabelTableV1 === true) {
      parsed = expandClientMessageLabels(parsed);
    } else if (hasClientMessageLabelMetadata(parsed)) {
      return rejected;
    }
  } catch (error) {
    if (error instanceof SlotLimitError && rejected !== null) {
      return { type: "oversized", requestId: rejected.requestId };
    }
    return rejected;
  }
  return parseDecodedClientMessage(parsed) ?? rejected;
};

/** Helper for `parseClientMessage()`, which checks a decoded message's shape. */
const parseDecodedClientMessage = (
  parsed: FabricValue,
): ClientMessage | null => {
  if (!isFabricPlainObject(parsed)) {
    return null;
  }

  if (
    parsed.type === "hello" &&
    typeof parsed.protocol === "string"
  ) {
    if (parseMemoryProtocolFlags(parsed.flags) === null) {
      return null;
    }
    return {
      type: "hello",
      protocol: parsed.protocol as HelloMessage["protocol"],
      flags: parsed.flags as WireMemoryProtocolFlags,
    };
  }

  if (
    parsed.type === "connection.auth" &&
    typeof parsed.requestId === "string"
  ) {
    return {
      type: "connection.auth",
      requestId: parsed.requestId,
      invocation: isFabricPlainObject(parsed.invocation)
        ? parsed.invocation
        : undefined,
      authorization: parsed.authorization,
    };
  }

  if (
    parsed.type === "connection.challenge" &&
    typeof parsed.requestId === "string"
  ) {
    return { type: "connection.challenge", requestId: parsed.requestId };
  }

  if (
    parsed.type === "connection.release" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.principal === "string"
  ) {
    return {
      type: "connection.release",
      requestId: parsed.requestId,
      principal: parsed.principal,
    };
  }

  if (
    parsed.type === "session.open" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    (parsed.principal === undefined || typeof parsed.principal === "string") &&
    isFabricPlainObject(parsed.session)
  ) {
    const holdings = parseHoldings(parsed.holdings);
    if (holdings === null) return null;
    if (
      parsed.session.genesisRoot !== undefined &&
      !isGenesisRoot(parsed.session.genesisRoot)
    ) return null;
    if (
      parsed.session.spaceKind !== undefined &&
      !isSpaceKind(parsed.session.spaceKind)
    ) return null;
    // Only the literal `true` declares naming: any other value refuses the
    // message rather than open the session in a mode its client did not ask
    // for.
    if (
      parsed.session.instanceNames !== undefined &&
      parsed.session.instanceNames !== true
    ) return null;
    // Likewise only the literal `false` declares a session not demand.
    if (
      parsed.session.demand !== undefined && parsed.session.demand !== false
    ) return null;
    // A session opened on the default branch where its client named another
    // would write there.
    if (
      parsed.session.branch !== undefined &&
      typeof parsed.session.branch !== "string"
    ) return null;
    const client = parseClientInfo(parsed.session.client) ?? undefined;
    // A malformed ceiling refuses the message: a session opened without the
    // ceiling its client asked for would read unbounded, silently.
    const readCeiling = parseSessionReadCeiling(parsed.session.readCeiling);
    if (readCeiling === null) return null;
    let invite: { inviteId: string; code: string } | undefined;
    if (parsed.session.invite !== undefined) {
      const redeem = parseInviteOperation("redeem", parsed.session.invite);
      if (redeem?.operation !== "redeem") return null;
      invite = redeem.body;
    }
    return {
      type: "session.open",
      requestId: parsed.requestId,
      space: parsed.space,
      ...(parsed.principal === undefined
        ? {}
        : { principal: parsed.principal }),
      ...(holdings === undefined ? {} : { holdings }),
      session: {
        ...(client === undefined ? {} : { client }),
        sessionId: typeof parsed.session.sessionId === "string"
          ? parsed.session.sessionId
          : undefined,
        seenSeq: typeof parsed.session.seenSeq === "number"
          ? parsed.session.seenSeq
          : undefined,
        sessionToken: typeof parsed.session.sessionToken === "string"
          ? parsed.session.sessionToken
          : undefined,
        ...(typeof parsed.session.resumeKey === "string"
          ? { resumeKey: parsed.session.resumeKey }
          : {}),
        ...(Number.isSafeInteger(parsed.session.resumeAttempt)
          ? { resumeAttempt: parsed.session.resumeAttempt as number }
          : {}),
        // The delegated READ binding (OW31): parsed as the LITERAL
        // marker only — any other string reaches openSession's
        // unknown-value refusal rather than being silently dropped.
        actingAs: parsed.session.actingAs === "space-owner"
          ? "space-owner"
          : typeof parsed.session.actingAs === "string"
          ? (parsed.session.actingAs as "space-owner")
          : undefined,
        ...(readCeiling !== undefined ? { readCeiling } : {}),
        ...(isGenesisRoot(parsed.session.genesisRoot)
          ? { genesisRoot: parsed.session.genesisRoot }
          : {}),
        ...(isSpaceKind(parsed.session.spaceKind)
          ? { spaceKind: parsed.session.spaceKind }
          : {}),
        ...(parsed.session.instanceNames === true
          ? { instanceNames: true as const }
          : {}),
        ...(parsed.session.demand === false ? { demand: false as const } : {}),
        ...(invite === undefined ? {} : { invite }),
        ...(parsed.session.branch === undefined
          ? {}
          : { branch: parsed.session.branch }),
        ...(parsed.session.forkBranch === true
          ? { forkBranch: true as const }
          : {}),
      },
      invocation: isFabricPlainObject(parsed.invocation)
        ? parsed.invocation
        : undefined,
      authorization: parsed
        .authorization as SessionOpenRequest["authorization"],
    };
  }

  if (
    parsed.type === "transact" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    isFabricPlainObject(parsed.commit)
  ) {
    return {
      type: "transact",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      commit: parsed.commit as unknown as TransactRequest["commit"],
    };
  }

  if (
    parsed.type === "graph.query" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    isFabricPlainObject(parsed.query) &&
    Array.isArray(parsed.query.roots)
  ) {
    return {
      type: "graph.query",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      query: parsed.query as unknown as GraphQueryRequest["query"],
    };
  }

  if (
    parsed.type === "op.query" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    isFabricPlainObject(parsed.query) &&
    typeof parsed.query.id === "string" &&
    Array.isArray(parsed.query.path)
  ) {
    return {
      type: "op.query",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      query: parsed.query as unknown as OperationFieldQueryRequest["query"],
    };
  }

  if (
    parsed.type === "entity-id.list" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    (parsed.after === undefined || typeof parsed.after === "string") &&
    (parsed.limit === undefined ||
      (isNonNegativeInteger(parsed.limit) && parsed.limit > 0)) &&
    (parsed.expectedServerSeq === undefined ||
      isNonNegativeInteger(parsed.expectedServerSeq))
  ) {
    return {
      type: "entity-id.list",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      ...(parsed.after === undefined
        ? {}
        : { after: parsed.after as EntityIdListRequest["after"] }),
      ...(parsed.limit === undefined ? {} : { limit: parsed.limit }),
      ...(parsed.expectedServerSeq === undefined
        ? {}
        : { expectedServerSeq: parsed.expectedServerSeq }),
    };
  }

  if (
    parsed.type === "entity-id.exists" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.id === "string"
  ) {
    return {
      type: "entity-id.exists",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      id: parsed.id as EntityIdLookupRequest["id"],
    };
  }

  if (
    (parsed.type === "branch.create" || parsed.type === "branch.delete") &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.name === "string"
  ) {
    const address = {
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      name: parsed.name,
    };
    if (parsed.type === "branch.delete") {
      return { type: "branch.delete", ...address };
    }
    if (
      (parsed.parentBranch === undefined ||
        typeof parsed.parentBranch === "string") &&
      (parsed.forkSeq === undefined || isNonNegativeInteger(parsed.forkSeq))
    ) {
      return {
        type: "branch.create",
        ...address,
        ...(parsed.parentBranch === undefined
          ? {}
          : { parentBranch: parsed.parentBranch }),
        ...(parsed.forkSeq === undefined ? {} : { forkSeq: parsed.forkSeq }),
      };
    }
    return null;
  }

  if (
    parsed.type === "branch.list" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string"
  ) {
    return {
      type: "branch.list",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
    };
  }

  if (
    parsed.type === "history.list" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    (parsed.branch === undefined || typeof parsed.branch === "string") &&
    (parsed.before === undefined || isNonNegativeInteger(parsed.before)) &&
    (parsed.limit === undefined ||
      (isNonNegativeInteger(parsed.limit) && parsed.limit > 0))
  ) {
    return {
      type: "history.list",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      ...(parsed.branch === undefined ? {} : { branch: parsed.branch }),
      ...(parsed.before === undefined ? {} : { before: parsed.before }),
      ...(parsed.limit === undefined ? {} : { limit: parsed.limit }),
    };
  }

  if (
    parsed.type === "branch.restore" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    (parsed.source === undefined || typeof parsed.source === "string") &&
    (parsed.sourceSeq === undefined || isNonNegativeInteger(parsed.sourceSeq))
  ) {
    return {
      type: "branch.restore",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      ...(parsed.source === undefined ? {} : { source: parsed.source }),
      ...(parsed.sourceSeq === undefined
        ? {}
        : { sourceSeq: parsed.sourceSeq }),
    };
  }

  if (
    parsed.type === "sqlite.query" &&
    (parsed.reader === undefined ||
      (isFabricPlainObject(parsed.reader) &&
        typeof parsed.reader.principal === "string" &&
        parsed.reader.principal.length > 0 &&
        (parsed.reader.sessionId === undefined ||
          (typeof parsed.reader.sessionId === "string" &&
            parsed.reader.sessionId.length > 0)))) &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.sql === "string" &&
    parsed.sql.length <= 100_000 &&
    isFabricPlainObject(parsed.db) &&
    typeof parsed.db.id === "string" &&
    parsed.db.id.length > 0 && parsed.db.id.length <= 256 &&
    (parsed.db.tables === undefined ||
      (isFabricPlainObject(parsed.db.tables) &&
        Object.keys(parsed.db.tables).length <= 256)) &&
    (parsed.db.scope === undefined || parsed.db.scope === "space" ||
      parsed.db.scope === "user" || parsed.db.scope === "session") &&
    !(parsed.params !== undefined && parsed.namedParams !== undefined) &&
    (parsed.namedParams === undefined ||
      isSqliteNamedParamEntries(parsed.namedParams))
  ) {
    const db = {
      id: parsed.db.id,
      tables: isFabricPlainObject(parsed.db.tables)
        ? parsed.db.tables
        : undefined,
      scope: parsed.db.scope as CellScope | undefined,
    };
    const params = isSqliteNamedParamEntries(parsed.namedParams)
      ? Object.fromEntries(parsed.namedParams)
      : Array.isArray(parsed.params) || isFabricPlainObject(parsed.params)
      ? parsed.params as SqliteParamsWire
      : undefined;
    return {
      type: parsed.type,
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      db,
      sql: parsed.sql,
      params,
      ...(parsed.reader === undefined ? {} : { reader: parsed.reader }),
    } as SqliteQueryRequest;
  }

  if (
    parsed.type === "sqlite.register-disk-source" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.id === "string" &&
    parsed.id.length > 0 && parsed.id.length <= 256 &&
    typeof parsed.path === "string" &&
    parsed.path.length > 0 && parsed.path.length <= 4096
  ) {
    return {
      type: "sqlite.register-disk-source",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      id: parsed.id,
      path: parsed.path,
    } as SqliteRegisterDiskSourceRequest;
  }

  if (
    parsed.type === "session.watch.set" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    Array.isArray(parsed.watches)
  ) {
    const views = parseViewInterests(parsed.views);
    if (views === null) return null;
    const holdings = parseHoldings(parsed.holdings);
    if (holdings === null) return null;
    // A staged part names its set and is numbered, and only a staged part
    // says more follow.
    if (
      (parsed.stage === undefined) !== (parsed.part === undefined) ||
      (parsed.part !== undefined &&
        !(Number.isSafeInteger(parsed.part) && (parsed.part as number) >= 0 &&
          isRoutedIdentifier(parsed.stage))) ||
      (parsed.more !== undefined &&
        (parsed.more !== true || parsed.part === undefined))
    ) {
      return null;
    }
    return {
      type: "session.watch.set",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      watches: parsed.watches as WatchSpec[],
      ...(views === undefined ? {} : { views }),
      ...(holdings === undefined ? {} : { holdings }),
      ...(parsed.part === undefined
        ? {}
        : { stage: parsed.stage as string, part: parsed.part as number }),
      ...(parsed.more === true ? { more: true as const } : {}),
    };
  }

  if (
    parsed.type === "event.attention.resolve" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.eventId === "string" && parsed.eventId.length > 0 &&
    typeof parsed.seq === "number" && Number.isSafeInteger(parsed.seq) &&
    parsed.seq >= 0 &&
    typeof parsed.sidecarId === "string" && parsed.sidecarId.length > 0 &&
    (parsed.action === "retry" || parsed.action === "dismiss")
  ) {
    return {
      type: "event.attention.resolve",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      eventId: parsed.eventId,
      seq: parsed.seq,
      sidecarId: parsed.sidecarId,
      action: parsed.action,
    };
  }

  if (
    parsed.type === "pattern.lifecycle" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    (parsed.verb === "upload" || parsed.verb === "instantiate" ||
      parsed.verb === "setsrc" || parsed.verb === "follow") &&
    isFabricPlainObject(parsed.body)
  ) {
    return {
      type: "pattern.lifecycle",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      verb: parsed.verb,
      body: parsed.body,
    };
  }

  if (
    parsed.type === "served" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    (parsed.kind === "append" || parsed.kind === "commit" ||
      parsed.kind === "acl") &&
    isFabricPlainObject(parsed.body)
  ) {
    return {
      type: "served",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      kind: parsed.kind,
      body: parsed.body,
    };
  }

  if (
    parsed.type === "space.invite" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    isFabricPlainObject(parsed.invite)
  ) {
    // Redemption and preview are refused here: neither has a session to
    // arrive on.
    const invite = parseInviteOperation(
      parsed.invite.operation,
      parsed.invite.body,
    );
    if (
      invite === null || invite.operation === "redeem" ||
      invite.operation === "preview"
    ) return null;
    return {
      type: "space.invite",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      invite,
    };
  }

  if (
    parsed.type === "session.watch.add" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    Array.isArray(parsed.watches)
  ) {
    return {
      type: "session.watch.add",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      watches: parsed.watches as WatchSpec[],
    };
  }

  if (
    parsed.type === "session.watch.remove" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    Array.isArray(parsed.watchIds)
  ) {
    const watchIds = parsed.watchIds.filter((id: unknown): id is string =>
      typeof id === "string"
    );
    if (watchIds.length !== parsed.watchIds.length) return null;
    return {
      type: "session.watch.remove",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      watchIds,
    };
  }

  if (
    parsed.type === "session.close" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string"
  ) {
    return {
      type: "session.close",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
    };
  }

  if (
    parsed.type === "session.ack" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.seenSeq === "number"
  ) {
    return {
      type: "session.ack",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      seenSeq: parsed.seenSeq,
    };
  }

  if (
    (parsed.type === "presence.join" || parsed.type === "presence.leave") &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.room === "string"
  ) {
    return {
      type: parsed.type,
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      room: parsed.room,
    };
  }

  // The name and the facets are held to the relay's bounds by the handler,
  // which reports a failed bound as the request's own error; the parser
  // settles only that the record positions hold plain objects.
  if (
    parsed.type === "presence.publish" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string" &&
    typeof parsed.room === "string" &&
    typeof parsed.revision === "number" &&
    typeof parsed.name === "string"
  ) {
    const facets = parsePresenceFacets(parsed.facets);
    if (facets === null) return null;
    return {
      type: "presence.publish",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      room: parsed.room,
      revision: parsed.revision,
      name: parsed.name,
      facets,
    };
  }

  if (
    parsed.type === "session.report" &&
    typeof parsed.requestId === "string" &&
    typeof parsed.space === "string" &&
    typeof parsed.sessionId === "string"
  ) {
    const report = parseSessionReport(parsed.report);
    if (report === null) return null;
    return {
      type: "session.report",
      requestId: parsed.requestId,
      space: parsed.space,
      sessionId: parsed.sessionId,
      report,
    };
  }

  return null;
};
