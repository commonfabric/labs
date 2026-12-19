import type { JSONSchema } from "@commonfabric/api";
import {
  cloneIfNecessary,
  debugStr,
  fabricFromConvertibleJsValue,
  type FabricValue,
  toStructuredDebugValue,
} from "@commonfabric/data-model";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import {
  type SiteTable,
  siteTableCause,
  siteTableSchema,
} from "@commonfabric/home-schemas";
import {
  normalizeRenderConfidentialityCeiling,
  normalizeRenderDeclassificationPolicy,
  type RenderConfidentialityCeiling,
  type RenderDeclassificationPolicy,
  rootRenderPolicyFor,
  type SpaceAccessProvider,
  WorkerReconciler,
} from "@commonfabric/html/worker";
import { DID, Identity, type Session } from "@commonfabric/identity";
import { isDID } from "@commonfabric/identity/did";
import type { Program } from "@commonfabric/js-compiler";
import { HttpProgramResolver } from "@commonfabric/js-compiler/program";
import { setLLMUrl } from "@commonfabric/llm";
import { type ACL, isACLUser, isCapability } from "@commonfabric/memory/acl";
import type { MemorySpace } from "@commonfabric/memory/interface";
import {
  isDeletedSpaceError,
  type PresenceEvent,
  type PresenceMembership,
} from "@commonfabric/memory/v2/client";
import { presenceRoomForField } from "@commonfabric/memory/v2/presence";
import {
  type CommitSummary,
  dbNeedsColumnProvenance,
  DEFAULT_BRANCH,
  eventAttentionEntryKey,
  type EventAttentionIndexValue,
  type OperationFieldAddress,
  resolveScopeKey,
  SERVER_EXECUTION_ATTENTION_DOC_ID,
  type SqliteDbRef,
  type StreamEventsDocValue,
  toValuePath,
  type UnresolvedEventAttention,
} from "@commonfabric/memory/v2";
import {
  accessRefused,
  CHAT_ROOM_SPACE_KIND,
  joinSocialSpaceOf,
  LOOM_SPACE_KIND,
  offerSocialSpaceToProfile,
  PieceController,
  PiecesController,
  type PreparedPieceSourceChange,
  profileAddressee,
  readPieceSourceMetadata,
  readPieceSourceRevision,
  readPieceSourceState,
  removeFromSocialSpace,
  type ShareIntake,
  socialSpaceOf,
  spaceReadFailure,
} from "@commonfabric/piece/ops";
import type { RuntimeOptions } from "@commonfabric/runner";
import {
  ACLManager,
  type BrowserWorkerPresetParams,
  type Cancel,
  type Cell,
  ContextualFlowControl,
  encodeSqliteParams,
  entityIdFrom,
  type EventIntentOutcome,
  getCellOrThrow,
  getMetaLink,
  getPatternIdentityRef,
  hasOperationStorageCapability,
  hasPresenceStorageCapability,
  hostValueOf,
  type IExtendedStorageTransaction,
  type IOperationStorageCapability,
  isCell,
  isCellResult,
  isLoopbackHostname,
  isPieceRoot,
  isWithheldDelivery,
  loadDocument,
  markDurableReadTx,
  NAME,
  type NormalizedFullLink,
  parseLink,
  PatternCoverageCollector,
  popFrame,
  pushFrame,
  readMemoryUrl,
  resolveExternalRootRefForStructure,
  resolveSlugReference,
  resolveSlugTargetInPiece,
  Runtime,
  runtimePresets,
  RuntimeTelemetry,
  RuntimeTelemetryEvent,
  sendEvent,
  setPatternEnvironment,
  SlugResolutionError,
  SpaceNotFoundError,
  transactionFailureMessage,
} from "@commonfabric/runner";
import {
  cfcLabelViewForResolvedCell,
  type CfcModulePolicySource,
  createRenderConfidentialityResolver,
  createRuntimeCfcModulePolicySource,
  createRuntimeSpaceMembershipProvider,
  hostGestureProvenance,
  markRendererTrustedEvent,
  redactCaveatSourcesForDisplay,
  type RenderConfidentialityResolver,
  type SpaceMembershipProvider,
  spaceReaderRole,
  stripSigilCfcLabelViews,
} from "@commonfabric/runner/cfc";
import {
  commitSnapshotShare,
  prepareSnapshotShare,
  type SnapshotShareConsent,
} from "@commonfabric/runner/cfc/share-snapshot";
import {
  commitCustodySeal,
  CUSTODY_SEAL_GESTURE,
  type CustodySealConsent,
  prepareCustodySeal,
} from "@commonfabric/runner/cfc/custody-seal";
import {
  isProtectedToolshedFirstPartyRoute,
  isToolshedApiOrigin,
  signFirstPartyHttpRequest,
} from "@commonfabric/runner/toolshed-http-auth";
import {
  blobSuffix,
  storeBlob,
  storedBlobPath,
} from "@commonfabric/runner/blob-record";
import { cfcSchemaGivesNoShape } from "@commonfabric/runner/cfc/schema-primitives";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
import { hashStringForEntityAddress } from "@commonfabric/runner/entity-kind";
import { readHttpOrigin } from "@commonfabric/runner/space-host";
import {
  buildInviteLink,
  type InviteAddressee,
  type InvitePreview,
  isInvitePreviewName,
  normalizeInviteHost,
  parseInviteLink,
  SPACE_INVITE_CAPABILITY,
  SpaceInviteClient,
  SpaceInviteError,
} from "@commonfabric/runner/space-invites";
import { offerProfileSuggestion } from "@commonfabric/runner/profile-suggestion";
import { bindNativeUiControl } from "@commonfabric/runner/native-ui";
import {
  NameSchema,
  nameSchema,
  rendererVDOMSchema,
  viewPieceSchema,
} from "@commonfabric/runner/schemas";
import { linkRefPayload } from "@commonfabric/runner/shared";
import { historySteps } from "@commonfabric/runner/history-steps";
import { StorageManager } from "@commonfabric/runner/storage/cache";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  getLogger,
  getLoggerCountsBreakdown,
  getLoggerErrorMessagesBreakdown,
  getLoggerFlagsBreakdown,
  getTimingStatsBreakdown,
  Logger,
  resetAllCountBaselines,
  resetAllTimingBaselines,
} from "@commonfabric/logger";
import { backtickQuote } from "@commonfabric/text/markdown";
import { isObjectNotArray, isPlainObject } from "@commonfabric/js-values/types";

import { watchCustodyAnswerForHost } from "./custody-answer-watch.ts";
import { HostReadGate } from "./host-read-gate.ts";
import { postToClient } from "./post-to-client.ts";
import { preloadProfiles } from "./preload-profiles.ts";
import {
  postContextualRuntimeError,
  runtimeErrorPost,
} from "./runtime-error.ts";
import { SpaceAccessRetries } from "./space-access-retries.ts";
import {
  assertFabricLoggerFlags,
  createCellRef,
  createPieceRef,
  getCell,
  mapCellRefsToSigilLinks,
} from "./utils.ts";
import {
  type ClientId,
  clientKeyPrefix,
  clientScopedKey,
  ownerClient,
  type WorkerClient,
} from "./worker-client.ts";
import {
  type ActionRunTraceResponse,
  type BlobUrlRequest,
  type BlobUrlResponse,
  BooleanResponse,
  type CellFieldsRequest,
  type CellFieldsResponse,
  type CellGetCfcLabelRequest,
  type CellGetRequest,
  type CellGetResponse,
  type CellInitializeRequest,
  type CellPullRequest,
  type CellPushRequest,
  type CellRef,
  type CellResolveAsCellRequest,
  CellResponse,
  type CellSendRequest,
  type CellSendResponse,
  type CellSendReviewedRequest,
  type CellSetRequest,
  type CellSubscribeRequest,
  type CellUnsubscribeRequest,
  type CellValueResponse,
  type CfcLabelViewResponse,
  ClientNotificationType,
  type CreateSpaceRequest,
  type CustodyAnswerUnwatchRequest,
  type CustodyAnswerWatchRequest,
  type CustodySealCommitRequest,
  type CustodySealCommitResponse,
  type CustodySealPrepareRequest,
  type CustodySealPreview,
  type DetectNonIdempotentRequest,
  type DetectNonIdempotentResponse,
  type EnsureHomePatternRunningRequest,
  type EventAttentionListResponse,
  type EventAttentionResolveResponse,
  type EventIntentOutcomeNotification,
  type EventNeedsAttentionNotification,
  type FetchToolshedRequest,
  type FetchToolshedResponse,
  type GetActionRunTraceRequest,
  type GetCellRequest,
  GetGraphSnapshotRequest,
  type GetHomeSpaceCellRequest,
  type GetLoggerCountsRequest,
  type GetLoggerErrorMessagesRequest,
  type GetPatternCoverageRequest,
  type GetPatternSourcesRequest,
  type GetSettleStatsHistoryRequest,
  type GetSettleStatsRequest,
  GetSpaceRootPatternRequest as PatternGetSpaceRoot,
  type GetTriggerTraceRequest,
  type GetWriteStackTraceRequest,
  GraphSnapshotResponse,
  type HomePatternResponse,
  type InitializationData,
  type IPCClientNotification,
  IPCClientRequest,
  isCellRef,
  type JoinVisitedRoomRequest,
  type JoinVisitedRoomResponse,
  type ListEventAttentionRequest,
  type LoggerCountsResponse,
  type LoggerErrorMessagesResponse,
  type LoggerMetadata,
  type LogLevel,
  NotificationType,
  type OfferProfileSuggestionRequest,
  type OperationApplyRequest,
  type OperationApplyResponse,
  type OperationCapabilitiesRequest,
  type OperationCapabilitiesResponse,
  type OperationFieldResponse,
  type OperationQueryRequest,
  type OperationReleaseRequest,
  type OperationSessionCloseRequest,
  type OperationSubscribeRequest,
  type OperationUnsubscribeRequest,
  type PatternCoverageResponse,
  type PatternSourceInfo,
  type PatternSourcesResponse,
  type PieceCloneRequest,
  type PieceCreateRequest,
  type PieceGetAllRequest,
  type PieceGetRequest,
  type PieceGetSlugRequest,
  type PieceGetSourceRequest,
  type PieceGetSourceRevisionRequest,
  type PieceRemoveRequest,
  PieceResponse,
  type PieceSourceResponse,
  type PieceSourceRevisionResponse,
  type PieceStartRequest,
  type PieceStopRequest,
  type PieceSyncedRequest,
  type PieceUpdateSourceRequest,
  type PieceUpdateSourceResponse,
  type PresenceJoinRequest,
  type PresenceJoinResponse,
  type PresenceLeaveRequest,
  type PresencePublishRequest,
  type PresenceWireEvent,
  type RegisterSpaceHostDetailedRequest,
  type RegisterSpaceHostRequest,
  RequestType,
  type ResolveEventAttentionRequest,
  type RetrySpaceAccessRequest,
  type RetryUnreachableSpacesRequest,
  RuntimeErrorCode,
  type RuntimeSecurityContext,
  type SetActionRunTraceEnabledRequest,
  type SetBreakpointsRequest,
  type SetLoggerEnabledRequest,
  type SetLoggerLevelRequest,
  type SetMemoryMessageCompressionRequest,
  type SetReadStatsEnabledRequest,
  type SetSettleStatsEnabledRequest,
  type SetTelemetryEnabledRequest,
  type SettleStatsHistoryResponse,
  type SettleStatsResponse,
  type SetTriggerTraceEnabledRequest,
  type SetWriteStackTraceMatchersRequest,
  type SlugReferenceResponse,
  type SlugResolveRequest,
  type SlugResponse,
  type SnapshotShareCommitRequest,
  type SnapshotSharePrepareRequest,
  type SnapshotSharePreview,
  type SocialSpaceDescribeRequest,
  type SocialSpaceDescribeResponse,
  type SocialSpaceInviteRequest,
  type SocialSpaceInviteResponse,
  type SocialSpaceOfferRequest,
  type SocialSpaceOfferResponse,
  type SocialSpaceRemoveRequest,
  type SocialSpaceRemoveResponse,
  type SpaceAclResponse,
  type SpaceBranchCreateRequest,
  type SpaceBranchDeleteRequest,
  type SpaceGetAclRequest,
  type SpaceHistoryListRequest,
  type SpaceHistoryListResponse,
  type SpaceHistoryWatchRequest,
  type SpaceHostRegistrationResponse,
  type SpaceInviteJoinRequest,
  type SpaceInviteJoinResponse,
  type SpaceInvitePreviewRequest,
  type SpaceInvitePreviewResponse,
  type SpaceRemoveAclEntryRequest,
  type SpaceResponse,
  type SpaceRestoreRequest,
  type SpaceRestoreResponse,
  type SpaceRootPatternResponse,
  type SpaceSetAclEntryRequest,
  type SqliteExecRequest,
  type SqliteParams,
  type SqliteQueryRequest,
  type SqliteQueryResponse,
  type TriggerTraceResponse,
  type UploadBlobRequest,
  type UploadBlobResponse,
  type VDomBatchAppliedNotification,
  type VDomEventNotification,
  type VDomMountRequest,
  type VDomMountResponse,
  type VDomUnmountRequest,
  type WorkerIpcSizes,
  type WriteStackTraceResponse,
} from "@/protocol/mod.ts";
import type { RemoteResponse, VDomOp } from "@/protocol/types.ts";
import {
  type EveryFieldOf,
  normalizeBranches,
  normalizeMemoryUrl,
  normalizeOrigin,
  normalizeSpaceHostMap,
  securityContextDifferences,
} from "@/shared/security-context.ts";
import { cellRefToKey } from "@/shared/utils.ts";

/** Subscribe the worker bridge to attention and refused-admission outcomes. Keeping
 * the filter and wire projection here makes the host boundary independently
 * testable without booting a worker runtime. */
export function subscribeEventAttentionNotifications(
  runtime: Pick<Runtime, "subscribeEventIntentOutcomes">,
  post: (notification: EventNeedsAttentionNotification) => void = postToClient,
  postRefusal: (notification: EventIntentOutcomeNotification) => void =
    postToClient,
): Cancel {
  return runtime.subscribeEventIntentOutcomes((outcome: EventIntentOutcome) => {
    if (outcome.kind === "refused") {
      postRefusal({
        type: NotificationType.EventIntentOutcome,
        space: outcome.space,
        eventId: outcome.eventId,
        kind: "refused",
        reason: "admission-refused",
      });
      return;
    }
    if (
      outcome.kind !== "needs-attention" ||
      outcome.sidecarId === undefined ||
      typeof outcome.seq !== "number" ||
      outcome.attention === undefined
    ) return;
    post({
      type: NotificationType.EventNeedsAttention,
      space: outcome.space,
      eventId: outcome.eventId,
      seq: outcome.seq,
      sidecarId: outcome.sidecarId,
      retryable: outcome.retryable,
      reason: outcome.reason,
      attention: outcome.attention,
    });
  });
}

/**
 * Maximum nesting depth of a console argument's debug rendering. The bound is
 * on the size of a message pattern code can emit in a loop; the transport
 * imposes none of its own. Two of the levels are the rendering's, spent on the
 * shapes this bridge exists to carry -- a tag around an instance's encoded
 * contents, a ref beside a query result's data -- so the depth of the logged
 * value that survives is smaller than the number here.
 */
const MAX_CONSOLE_DEBUG_DEPTH = 7;

/** How many commits of a space's history one page of its steps reads. */
const HISTORY_PAGE_COMMITS = 500;

/**
 * How long an invitation to a social space the worker makes admits people,
 * in seconds: a week.
 */
const SOCIAL_SPACE_INVITE_TTL_SECONDS = 7 * 24 * 60 * 60;

/**
 * Returns the refusal `error`, a refusal of an invitation, names, as a request
 * answers with one.
 *
 * @throws `error`, when it is no `SpaceInviteError`.
 */
function refusalOf(error: unknown): { refused: string } {
  if (error instanceof SpaceInviteError) return { refused: error.code };
  throw error;
}

/**
 * Returns the credentials `invite`, an invitation a link carries, presents to
 * the invitation service, and nothing else of it, since the service refuses a
 * request carrying a field it does not take.
 */
function credentialsOf(
  invite: { inviteId: string; code: string },
): { inviteId: string; code: string } {
  return { inviteId: invite.inviteId, code: invite.code };
}

/**
 * Returns `value`, a DID a request names as its `field`.
 *
 * @throws When it is not a DID.
 */
function requireDid(value: unknown, field: string): DID {
  if (!isDID(value)) throw new Error(`\`${field}\` must be a DID`);
  return value;
}

/**
 * The loggers registered in this realm, by name. The registry lives on
 * `globalThis`, where `getLogger()` keeps it.
 */
function registeredLoggers(): Record<string, Logger> {
  const global = globalThis as unknown as {
    commonfabric?: { logger?: Record<string, Logger> };
  };
  return global.commonfabric?.logger ?? {};
}

/** Each registered logger's enabled state and level. */
function loggerMetadata(): LoggerMetadata {
  const result: LoggerMetadata = {};
  for (const [name, logger] of Object.entries(registeredLoggers())) {
    result[name] = {
      enabled: !logger.disabled,
      level: (logger.level ?? "info") as LogLevel,
    };
  }
  return result;
}

function spaceAclResponse(
  runtime: Runtime,
  space: DID,
  acl: ACL | null,
): SpaceAclResponse {
  const principal = runtime.userIdentityDID;
  const capability = acl?.[principal] ?? acl?.["*"];
  return {
    access: {
      space,
      principal,
      acl: { ...(acl ?? {}) } as SpaceAclResponse["access"]["acl"],
      canEdit: capability === "OWNER",
    },
  };
}

// Split-timing for the CFC label IPC path. Counts/timing are readable via
// getLoggerCounts(); enabled silently so the hot path pays only the timestamp.
const cfcLabelLogger = getLogger("runtime-client.cfc-label", {
  enabled: true,
  level: "error",
});

function isSqliteDbRefValue(value: unknown): boolean {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return false;
  }
  const candidate = value as Record<string, unknown>;
  return typeof candidate.id === "string" &&
    !!candidate.tables && typeof candidate.tables === "object" &&
    !Array.isArray(candidate.tables) &&
    (candidate.scope === undefined || candidate.scope === "space" ||
      candidate.scope === "user" || candidate.scope === "session") &&
    (candidate.owner === undefined || typeof candidate.owner === "string");
}

function sqliteParamForRuntime(
  runtime: Runtime,
  value: FabricValue,
  tx?: IExtendedStorageTransaction,
): unknown {
  if (value instanceof FabricBytes) return value;
  if (isCellRef(value)) {
    const cell = getCell(runtime, value);
    return tx ? cell.withTx(tx) : cell;
  }
  if (Array.isArray(value)) {
    return value.map((member) => sqliteParamForRuntime(runtime, member, tx));
  }
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value).map(([key, member]) => [
        key,
        sqliteParamForRuntime(runtime, member, tx),
      ]),
    );
  }
  return value;
}

function sqliteParamsForRuntime(
  runtime: Runtime,
  params: SqliteParams,
  tx?: IExtendedStorageTransaction,
): ReadonlyArray<unknown> | Record<string, unknown> {
  const decode = (value: FabricValue) =>
    sqliteParamForRuntime(runtime, value, tx);
  return params.kind === "positional"
    ? params.values.map(decode)
    : Object.fromEntries(
      params.entries.map(([key, value]) => [key, decode(value)]),
    );
}

function sqliteValueForClient(value: unknown): FabricValue {
  return fabricFromConvertibleJsValue(value);
}

function resolveBlobUrl(url: string, apiUrl: URL, space: DID): string {
  const spaceBaseUrl = new URL(`/${space}/`, apiUrl);
  return new URL(url, spaceBaseUrl).href;
}

/**
 * Asserts that the constructed runtime's resolved server-execution posture
 * matches the one the host declared in
 * `InitializationData.experimental.serverExecution`, and throws on a
 * divergence in either direction: a host that declared ON over a worker
 * that resolved OFF, or a worker whose realm-ambient default flipped ON
 * under a host that declared nothing. Either way the F10 client contract
 * (`docs/specs/server-side-execution/`) would run in one realm and not the
 * other, with handler commits diverted on one side only, so initialization
 * refuses rather than proceeding. A host that declares nothing and a worker
 * that resolves OFF agree, so a deployment that sets no flag passes.
 * Exported for testing.
 */
export function assertServerExecutionPostureAgreement(
  declared: InitializationData["experimental"],
  runtime: { experimental: { serverExecution?: boolean | undefined } },
): void {
  const hostOn = declared?.serverExecution === true;
  const workerOn = runtime.experimental.serverExecution === true;
  if (hostOn !== workerOn) {
    throw new Error(
      "worker/host server-execution posture mismatch: the host declared " +
        `${hostOn ? "ON" : "OFF (or absent)"} but the worker runtime ` +
        `resolved ${workerOn ? "ON" : "OFF"} — a divergent posture runs ` +
        "the F10 client contract in one realm and not the other " +
        "(see docs/specs/server-side-execution/)",
    );
  }
}

/**
 * Maps host-decided `InitializationData` onto `runtimePresets.browserWorker`
 * params. The shared first-party posture (CFC pins, patternEnvironment from
 * apiUrl) lives in the preset; this function carries only what the host
 * actually decided. `memoryHost` is the host `storageManager` was opened on,
 * which the caller has already read from `data`. Exported for testing.
 */
export function browserWorkerParamsFromInitializationData(
  data: InitializationData,
  storageManager: RuntimeOptions["storageManager"],
  telemetry: RuntimeTelemetry,
  memoryHost: URL,
): BrowserWorkerPresetParams {
  return {
    apiUrl: new URL(data.apiUrl),
    storageManager,
    // The host decides the flags (the shell's build-time defines and the ones
    // it adopts from its deployment); absent ⇒ runtime defaults.
    experimental: data.experimental ?? {},
    telemetry,
    ...(data.spaceHostMap !== undefined
      ? { spaceHostMap: data.spaceHostMap }
      : {}),
    // The runtime holds the host the storage manager was opened on, so that
    // a host hint cannot move a space's Memory off a memory URL.
    memoryHost,
    ...(data.cfcEnforcementMode !== undefined
      ? { cfcEnforcementMode: data.cfcEnforcementMode }
      : {}),
    ...(data.cfcFlowLabels !== undefined
      ? { cfcFlowLabels: data.cfcFlowLabels }
      : {}),
    ...(data.cfcReadMaxConfidentiality !== undefined
      ? { cfcReadMaxConfidentiality: data.cfcReadMaxConfidentiality }
      : {}),
    ...(data.cfcReadOnExceed !== undefined
      ? { cfcReadOnExceed: data.cfcReadOnExceed }
      : {}),
    ...(data.preferredProfileSpace !== undefined
      ? { preferredProfileSpace: data.preferredProfileSpace }
      : {}),
    ...(data.cfcTrustConfig !== undefined
      ? { cfcTrustConfig: data.cfcTrustConfig }
      : {}),
    ...(data.trustSnapshot
      ? { trustSnapshotProvider: () => data.trustSnapshot }
      : {}),
    // The worker owns its collector so the GetPatternCoverage handler can read
    // it back through `runtime.patternCoverage`; the harness pulls it at teardown.
    ...(data.patternCoverage
      ? { patternCoverage: new PatternCoverageCollector() }
      : {}),
  };
}

/**
 * The principal a worker's display sinks show to: the acting principal of the
 * trust snapshot the runtime runs against, or the session's own identity where
 * the snapshot names none.
 */
function renderAudienceOf(runtime: Runtime, identity: Identity): string {
  return runtime.trustSnapshotProvider()?.actingPrincipal ?? identity.did();
}

/**
 * The display ceiling a worker renders with and decides a host's reads under,
 * from the ceiling the host declared (spec §8.10.6). A host that declares none
 * is given the default display ceiling for `audience`, which a display
 * boundary no authored policy covers is fitted against. `null` is a host's
 * declaration that it wants no root ceiling, so that none gates its reads or
 * renders, while an authored boundary still applies its own. Any other value
 * is normalized, a malformed one to the empty ceiling.
 */
export function renderCeilingFor(
  declared: unknown,
  audience: string,
): RenderConfidentialityCeiling | undefined {
  return declared === undefined
    ? defaultDisplayCeiling(audience)
    : normalizeRenderConfidentialityCeiling(declared);
}

/**
 * Builds the display-boundary resolver for a worker's renders. When a ceiling
 * is in force, each render egress resolves principal-form atoms
 * (Space-via-HasRole) RUNNER-side; the reconciler only fits the result.
 *
 * Reader membership is sourced ONLY from verified facts, never from a cell's
 * mere local residency:
 *  - the current session workspace (`sessionSpace` = the space the session was
 *    authorized to open), while the acting principal is the session's own key
 *    holder: `session.open` gated on READ there, so an own-workspace
 *    `Space(...)` label resolves rather than over-blocking. That workspace is
 *    usually the user's Home space. Being the space's DID is not itself
 *    evidence: a Home space's user reads it because its ACL says so. A
 *    principal a host names in the key holder's place reaches that space
 *    through the membership lookup below.
 *
 * Broader cross-space membership comes from the §4.9.3 membership lookup: a
 * runtime-backed `SpaceMembershipProvider` reads each other space's declared
 * ACL doc and mints a reader fact only when it grants the acting user READ+
 * (never from residency). Its cross-space guarantee is exactly as strong as
 * the deployment `MEMORY_ACL_MODE`. A label that selects a module policy
 * (`PolicyOf<...>`) runs that module's exchange rules too, with its manifest
 * read and verified through `modulePolicySource` from the space the label is
 * stored in, and the policy's subject space's membership looked up like a
 * `Space(...)` atom's. The source is required so the caller shares one with
 * the reconciler, which re-renders through its subscriptions; `undefined`
 * resolves no manifest, and every `PolicyOf` label stays sealed. Service DIDs
 * are NOT threaded to the worker today (design §9), so `serviceDids` is `[]`
 * and service principals — which rarely render — fail closed. Returns
 * undefined where no root ceiling is in force, as for a host that declares
 * `null` (see {@link renderCeilingFor}), when the root resolves no label.
 */
export function renderConfidentialityResolverFor(
  runtime: Runtime,
  identity: Identity,
  ceiling: RenderConfidentialityCeiling | undefined,
  sessionSpace: string | undefined,
  membershipProvider: SpaceMembershipProvider | undefined,
  modulePolicySource: CfcModulePolicySource | undefined,
): RenderConfidentialityResolver | undefined {
  if (ceiling === undefined) {
    return undefined;
  }
  const actingPrincipal = renderAudienceOf(runtime, identity);
  // `session.open` authorizes the key holder, so the workspace it gated on is
  // a member for that principal's own renders. A host that names somebody else
  // as acting has shown nothing about what that principal reads.
  const memberSpaces = actingPrincipal === identity.did() &&
      sessionSpace !== undefined
    ? [sessionSpace]
    : [];
  return createRenderConfidentialityResolver({
    actingPrincipal,
    trustConfig: runtime.cfcTrustConfig,
    memberSpaces,
    // Share the reconciler's provider instance when supplied (so ACL
    // subscriptions and the resolver's reads observe the same cells); else
    // build a private one — both read the same underlying runtime documents.
    membershipProvider: membershipProvider ??
      createRuntimeSpaceMembershipProvider(runtime, actingPrincipal),
    // A `PolicyOf` label's module rules run at the display boundary too,
    // resolved through the runtime's verified manifest read; a manifest that
    // is missing or fails verification leaves the label sealed. The source is
    // the reconciler's, so the manifests it watches and the ones this
    // resolves are one cache.
    modulePolicyResolver: modulePolicySource?.resolve,
    // A committed policy subject nominates the derivation space it digests,
    // pending commonfabric/specs#110.
    committedSubjectCandidates:
      runtime.experimental.cfcCommittedSubjectCandidates === true,
  });
}

/**
 * The §4.9.3 membership provider for a worker's renders — the reactive half of
 * the render lookup. Built once per worker (same lifetime as the resolver) and
 * threaded to BOTH `renderConfidentialityResolverFor` (as the resolver's
 * lookup) and the reconciler (for ACL-change subscriptions), so the two share
 * one instance. Undefined where no ceiling is in force — no render gating, so
 * no membership lookup. Service DIDs are not threaded to the worker
 * (design §9), so service principals fail closed.
 */
export function renderMembershipProviderFor(
  runtime: Runtime,
  identity: Identity,
  ceiling: RenderConfidentialityCeiling | undefined,
): SpaceMembershipProvider | undefined {
  if (ceiling === undefined) {
    return undefined;
  }
  return createRuntimeSpaceMembershipProvider(
    runtime,
    renderAudienceOf(runtime, identity),
  );
}

/**
 * The module-policy manifest source for a worker's renders, shared like
 * {@link renderMembershipProviderFor}'s provider: the resolver reads verified
 * manifests through it, and the reconciler subscribes to a manifest a sealed
 * `PolicyOf` cell is still waiting on. Undefined where no ceiling is in
 * force.
 */
export function renderModulePolicySourceFor(
  runtime: Runtime,
  ceiling: RenderConfidentialityCeiling | undefined,
): CfcModulePolicySource | undefined {
  if (ceiling === undefined) {
    return undefined;
  }
  return createRuntimeCfcModulePolicySource(runtime);
}

/**
 * Formats a cell link for display in console output.
 * Returns a string like "[Cell: of:fid1:abc.../path/to/prop]"
 */
function formatCellLink(cell: Cell<unknown>): string {
  const inner = linkRefPayload(cell.getAsLink());
  const pathStr = inner.path?.length ? `/${inner.path.join("/")}` : "";
  return `[Cell: ${inner.id ?? "?"}${pathStr}]`;
}

/**
 * Produces the replacer that `toConsoleDebugValue()` converts through. It
 * renders the values the conversion cannot render on its own: a cell by the
 * link it holds, and a query-result proxy by that link together with the data
 * behind it.
 *
 * The result is stateful -- it holds what it built for each proxy -- so it
 * serves a single conversion.
 */
function newConsoleDebugReplacer(): (value: any) => any {
  const proxyValues = new Map<object, unknown>();

  return (value: any) => {
    if (isCell(value)) {
      return formatCellLink(value);
    }

    // `isCellResult()` reads a symbol-keyed property, which a hostile proxy's
    // `get` trap throws from. A throw here counts as declining to replace, and
    // the value goes on to be rendered as whatever it appears to be.
    if (!isCellResult(value)) {
      return value;
    }

    const already = proxyValues.get(value);
    if (already !== undefined) {
      // The same proxy converts to the same object every time, so that the
      // conversion's own identity-keyed cycle detection sees a repeat as one.
      return already;
    }

    const result: Record<string, unknown> = {
      __ref: formatCellLink(getCellOrThrow(value)),
    };

    // The properties are exposed rather than copied, so that the conversion
    // reads each one under its own guard: a proxy that throws on one key
    // still reports the rest, and `__ref` along with them.
    for (const key of Object.keys(value)) {
      Object.defineProperty(result, key, {
        enumerable: true,
        get: () => value[key],
      });
    }

    // Held only once complete, so that a proxy which throws before its keys
    // can be listed is rendered the same way everywhere it appears rather
    // than leaving a half-built object behind for its later positions. The
    // conversion descends after this returns, so a cycle still finds it.
    proxyValues.set(value, result);

    return result;
  };
}

/**
 * Converts one of a pattern's `console.*` arguments into the value that crosses
 * to the main thread. A string crosses as whole as the conversion allows:
 * what a pattern logs is often a stack, a fetched body, or a model's output,
 * whose tail is the point.
 *
 * Exported for testing.
 */
export function toConsoleDebugValue(value: unknown): FabricValue {
  return toStructuredDebugValue(value, {
    maxDepth: MAX_CONSOLE_DEBUG_DEPTH,
    maxProperties: Infinity,
    maxStringLines: Infinity,
    replacer: newConsoleDebugReplacer(),
  });
}

/**
 * Whether `schema`, the one a subscription reads its cell under, gives what it
 * reads a shape. One that gives none (absent, `true`, `{}`, or nothing but
 * annotations and the runtime's own keywords, `cfcSchemaGivesNoShape()`) reads
 * a value through a query-result proxy that follows every link it holds and
 * depends on all of it.
 */
export const subscriptionSchemaGivesShape = (schema: unknown): boolean =>
  !cfcSchemaGivesNoShape(schema as JSONSchema | undefined);

/**
 * Connects render boundaries to authoritative access verdict changes. Given
 * `retries`, the provider retries a refused space through it, and reports
 * where its retries stand: a subscriber hears each retry of a refused space
 * start and settle.
 */
export function renderSpaceAccessProviderFor(
  runtime: Pick<Runtime, "storageManager">,
  retries?: SpaceAccessRetries,
): SpaceAccessProvider {
  const storage = runtime.storageManager;
  return {
    error: (space) => storage.spaceAccessError?.(space as MemorySpace),
    deleted: (space) =>
      isDeletedSpaceError(storage.spaceAccessError?.(space as MemorySpace)),
    subscribe: (space, onChange) => {
      const changed = (changedSpace: MemorySpace) => {
        if (changedSpace === space) onChange();
      };
      const cancelAccess = storage.subscribeSpaceAccessChange?.(changed) ??
        storage.subscribeSpaceAccessLoss?.(changed) ?? (() => {});
      // A retry changes what a refused space's placeholder shows, and
      // nothing a space that stands renders.
      const cancelRetries = retries?.subscribe((retried) => {
        if (storage.spaceAccessError?.(retried) !== undefined) {
          changed(retried);
        }
      });
      return () => {
        cancelAccess();
        cancelRetries?.();
      };
    },
    ...(retries !== undefined && {
      retries: {
        retry: (space: string) => {
          // A render boundary has nowhere to report a failure, and the person
          // can ask again.
          retries.retry(space as MemorySpace).catch((error) => {
            console.warn(`Retrying access to space ${space} failed:`, error);
          });
        },
        state: (space: string) => retries.state(space as MemorySpace),
      },
    }),
  };
}

/**
 * Where a mount's render errors go: the client that mounted it, and no other.
 *
 * A render error belongs to the document showing the tree rather than to
 * whichever client happens to own the worker, and a reconciler reports one
 * from deep inside a render. Named here so that rule is one a test can state,
 * the render failures that raise it being reachable only through a pattern.
 */
export function mountErrorSink(
  client: WorkerClient,
): (error: Error) => void {
  return (error) => {
    client.post(runtimeErrorPost(error));
  };
}

/**
 * The security posture a worker's runtime runs under, read off the payload it
 * was initialized from. The backend, the memory URL and the per-space host map
 * are normalized here, so an attach that spells the same backend another way
 * agrees, and one that names no memory URL agrees with a runtime whose memory
 * URL is the backend's own origin. The render policy and the render ceiling
 * are recorded as the payload spelled them, while the processor applies a
 * normalized form of each, so two spellings of one render posture refuse each
 * other.
 *
 * Every field the context declares is named, held by the `satisfies` clause.
 * What is recorded here is what an attach is compared against, so a field this
 * one drops is a value the runtime applies and no client can assert.
 */
export function securityContextFrom(
  data: InitializationData,
  identity: DID,
): RuntimeSecurityContext {
  return {
    identity,
    apiUrl: normalizeOrigin(data.apiUrl),
    memoryUrl: normalizeMemoryUrl(data.memoryUrl, data.apiUrl),
    spaceHostMap: normalizeSpaceHostMap(data.spaceHostMap),
    branches: normalizeBranches(data.branches),
    spaceDid: data.spaceDid,
    experimental: data.experimental,
    cfcEnforcementMode: data.cfcEnforcementMode,
    cfcFlowLabels: data.cfcFlowLabels,
    cfcReadMaxConfidentiality: data.cfcReadMaxConfidentiality,
    cfcReadOnExceed: data.cfcReadOnExceed,
    preferredProfileSpace: data.preferredProfileSpace,
    cfcTrustConfig: data.cfcTrustConfig,
    renderDeclassificationPolicy: data.renderDeclassificationPolicy,
    renderConfidentialityCeiling: data.renderConfidentialityCeiling,
    trustSnapshot: data.trustSnapshot,
  } satisfies EveryFieldOf<RuntimeSecurityContext>;
}

/**
 * The message reporting a host that did not answer the boot-time health
 * check. The check gives one verdict over the backend and every space host,
 * so the message names them all where there is more than one. Hosts are
 * compared as the check compares them, as parsed URLs. Every one of them
 * parses, since the runtime the check ran in refuses a host that does not.
 */
function unreachableHostMessage(data: InitializationData): string {
  const asChecked = (host: string) => new URL(host).toString();
  const backend = asChecked(data.apiUrl);
  const spaceHosts = new Set<string>();
  for (const host of Object.values(data.spaceHostMap ?? {})) {
    const checked = asChecked(host);
    if (checked !== backend) spaceHosts.add(checked);
  }
  const quoted = [...spaceHosts].map((host) => `"${host}"`).join(", ");
  return `Could not connect to "${data.apiUrl}"` +
    (spaceHosts.size > 0 ? ` or to a space host (${quoted})` : "");
}

/**
 * The host Memory opens on for a space `spaceHostMap` does not list:
 * `memoryUrl` where the payload names one, else the backend itself. An empty
 * `memoryUrl` names none. The memory URL is held to the rule a space host is,
 * an HTTP or HTTPS origin, since storage uses it the same way.
 *
 * @throws If `memoryUrl` is not an HTTP or HTTPS origin, naming the value.
 */
function defaultStorageHost(data: InitializationData, apiUrl: URL): URL {
  const read = readMemoryUrl(data.memoryUrl, apiUrl);
  if ("refused" in read) {
    throw new Error(`Invalid memoryUrl "${data.memoryUrl}": ${read.refused}`);
  }
  return read.memoryUrl ?? apiUrl;
}

/** Builds the refusal for a detached client's or a disposed runtime's seal. */
const custodySealingUnavailable = () =>
  new Error("Custody sealing is unavailable");

/** A prepared custody seal, held in the backend until its host confirms. */
type PendingCustodySeal = {
  consent: CustodySealConsent;
};

type RuntimeOperationTarget = {
  capability: IOperationStorageCapability;
  address: OperationFieldAddress;
};

/**
 * One client's membership in one presence room, keyed by the subscription
 * id the client chose. `membership` is absent while the join is in flight,
 * and `ended` records a leave or a client departure that arrived before it
 * settled, so the membership is left as soon as it exists.
 */
type RuntimePresenceMembership = {
  client: WorkerClient;
  membership: PresenceMembership | undefined;
  ended: boolean;
};

/** Reduces a room event to what crosses the worker boundary. */
const toPresenceWireEvent = (event: PresenceEvent): PresenceWireEvent =>
  event.kind === "failure"
    ? {
      kind: "failure",
      error: { name: event.error.name, message: event.error.message },
    }
    : event;

type RuntimeOperationSession = {
  cellKey: string;
  target: RuntimeOperationTarget;
  subscriptions: Set<string>;

  /**
   * The client that opened this session. A session id is a UUID its client
   * minted, which keeps two clients from colliding but does not stop one
   * naming another's -- so who may close it is recorded rather than assumed.
   */
  clientId: ClientId;
};

/**
 * A request `RuntimeProcessor.handleRequest()` routes: every client request
 * but those the client registry answers itself, which set up a connection or
 * switch the worker's console forwarding rather than ask anything of the
 * runtime.
 */
export type ProcessorRequest = Exclude<
  IPCClientRequest,
  {
    type:
      | RequestType.Initialize
      | RequestType.Attach
      | RequestType.SetForwardWorkerConsole;
  }
>;

/**
 * The worker side of a runtime client connection. An instance owns the
 * worker's `Runtime`, keeps a `PiecesController` for the home space and for
 * each other space a request has named while something in that space is open,
 * and serves every client attached to the worker: `handleRequest()` routes a
 * client's request to the handler for its type, and what the runtime produces
 * on its own (console output, errors, navigation, subscription updates)
 * reaches the client through `postToClient()`. Subscriptions, operation
 * sessions, and VDOM mounts are keyed by the client that opened them, so one
 * client's departure takes down only its own. The security context is fixed
 * at `initialize()` and is the one every attached client is held to.
 * `dispose()` cancels what is outstanding and disposes the runtime, once,
 * however many times it is called.
 */
export class RuntimeProcessor {
  #runtime: Runtime;
  #cc: PiecesController;

  /** The space the session was opened for, which the exchange rules resolve against. */
  readonly #sessionSpace: DID;
  #spaces = new Map<DID, PiecesController>();
  // The boot-time health check's verdict, and whether `initialize()` waited
  // for it before returning. A processor built without `initialize()` made
  // no check and reads as healthy.
  #health: Promise<boolean> = Promise.resolve(true);
  #awaitedHealth = false;
  #identity: Identity;
  #legacySpacesAdopted: Promise<void> | undefined;
  #privateInboxEnsured: Promise<void> | undefined;
  #profileRootsRepaired: Promise<void> | undefined;
  #shareIntake: Promise<ShareIntake | undefined> | undefined;
  #catalogRoomsAdopted: Promise<void> | undefined;
  // The release pass the first bring-up of Home asks for once it settles.
  #homeBringUpReleased: Promise<void> | undefined;
  // The marks of deleted spaces on their way to Home's catalog, which
  // `handleIdle()` takes in: a reload before a mark is sent would leave the
  // space listed as saved.
  #deletionMarks = new Set<Promise<void>>();
  // The last of the sends still loading the documents their targets are
  // reached through, which `#sendCellEvent()` queues behind and
  // `handleIdle()` takes in, and which never rejects; `undefined` when none
  // is.
  #loadingSends: Promise<void> | undefined;
  // Aborted as disposal begins, so an inbox ensure still in flight sends
  // nothing after it, a profile root repair starts no commit after it, and
  // the share intake stops.
  #disposal = new AbortController();
  #isDisposed = false;
  #disposingPromise: Promise<void> | undefined;

  /**
   * Cell subscriptions, by the subscribing client's scoped cell key. Two
   * clients watching one cell are two subscriptions, so that one client's
   * unsubscribe stops its own feed and no one else's.
   */
  #subscriptions = new Map<string, Cancel>();

  /** The space of each cell subscription, by the same key. */
  #subscriptionSpaces = new Map<string, DID>();

  #operationSubscriptions = new Map<
    string,
    {
      cancel?: Cancel;
      cancelled: boolean;
      sessionKey?: string;
      client: WorkerClient;
    }
  >();
  #operationSessions = new Map<string, RuntimeOperationSession>();
  #presenceMemberships = new Map<string, RuntimePresenceMembership>();
  #pieceSourceConfirmations = new Map<
    string,
    { token: string; prepared: PreparedPieceSourceChange }
  >();
  #snapshotShares = new Map<string, SnapshotShareConsent>();
  #custodySeals = new Map<string, PendingCustodySeal>();
  /** One abort per commit in flight, aborted when its client detaches. */
  #custodySealCommits = new Map<string, AbortController>();
  /** Each custody answer watch, by client and the id the client chose. */
  #custodyAnswerWatches = new Map<string, Cancel>();
  #detachedClients = new WeakSet<WorkerClient>();

  /**
   * What stops each client's report of a space's seq, keyed by the client
   * and the space (`clientScopedKey`).
   */
  #historyWatches = new Map<string, () => void>();
  #telemetry: RuntimeTelemetry;

  /**
   * Whom this runtime acts as and under which enforcement configuration, fixed
   * by the client that initialized it. A runtime carries exactly one, and every
   * client attached to it is checked against this one.
   */
  readonly #securityContext: RuntimeSecurityContext;

  #telemetryEnabled = false;
  #intentOutcomeCancel: Cancel | undefined;
  #profilePreloadCancel: Cancel | undefined;

  /**
   * VDOM mounts, by the mounting client's scoped mount id. A mount id comes
   * from a counter that starts at 1 in each client's own document, so the id
   * alone names a mount only while there is one client.
   */
  #vdomMounts = new Map<
    string,
    {
      reconciler: WorkerReconciler;
      cancel: Cancel;
      client: WorkerClient;
      /** The space of the cell the mount renders. */
      space?: DID;
    }
  >();

  #vdomBatchIdCounter = 0;

  /**
   * Render-boundary declassification policy applied to every mount's
   * reconciler, from the initialization data; `deny` when it names none.
   */
  #renderDeclassificationPolicy: RenderDeclassificationPolicy = "deny";

  /**
   * The default render ceiling applied to every mount's reconciler and to a
   * host's reads, as {@link renderCeilingFor} makes it from the
   * initialization data; `undefined` while none is in force.
   */
  #renderConfidentialityCeiling?: RenderConfidentialityCeiling;

  /**
   * Runner-side display-boundary resolver, built once from the runtime's trust
   * config and acting principal when a ceiling is in force. Rewrites a cell's
   * label through the exchange rules so `Space(...)`-via-`HasRole` principal
   * forms resolve before the reconciler's ceiling fit.
   */
  #renderConfidentialityResolver?: RenderConfidentialityResolver;

  /**
   * The membership provider shared with the resolver above and handed to every
   * mount's reconciler, so a `Space(X)`-labeled cell blocked before X's ACL
   * synced re-renders once the ACL grants READ (§4.9.3). `undefined` when no
   * ceiling is in force.
   */
  #renderMembershipProvider?: SpaceMembershipProvider;

  /**
   * The module-policy manifest source shared with the resolver above and
   * handed to every mount's reconciler, so a `PolicyOf` cell blocked before
   * its manifest synced re-renders once it arrives. `undefined` when no
   * ceiling is in force.
   */
  #renderModulePolicySource?: CfcModulePolicySource;

  /**
   * What builds every answer to a host's read of a cell: the root render
   * policy every mount starts from, with the resolver and the providers every
   * mount is given, so that a host's read is decided as a render at the root
   * is (`#buildHostReadGate()`). Until the render policy is configured, and
   * where no ceiling is, it returns every read as read.
   */
  #hostReadGate = new HostReadGate(undefined, {});
  #cancelSpaceAccessLoss?: Cancel;
  #cancelSpaceAccessRestored?: Cancel;
  #cancelConnectionRestored?: Cancel;
  #cancelClientUpdateRequired?: Cancel;

  /**
   * The retries of refused and unreachable spaces in flight, which the render
   * boundaries' retry controls, `handleRetrySpaceAccess()` and
   * `handleRetryUnreachableSpaces()` share.
   */
  readonly #spaceAccessRetries = new SpaceAccessRetries((space) =>
    this.#runtime.retrySpaceAccess(space)
  );

  /**
   * What the worker's ports have carried, read from the client registry
   * that owns them; `null` where no registry stands behind this processor.
   */
  readonly #ipcSizes: () => WorkerIpcSizes | null;

  private constructor(
    runtime: Runtime,
    cc: PiecesController,
    initSpace: DID,
    identity: Identity,
    telemetry: RuntimeTelemetry,
    securityContext: RuntimeSecurityContext,
    clients: () => Iterable<WorkerClient> = () => [ownerClient],
    ipcSizes: () => WorkerIpcSizes | null = () => null,
  ) {
    this.#runtime = runtime;
    this.#ipcSizes = ipcSizes;
    this.#cc = cc;
    this.#sessionSpace = initSpace;
    this.#spaces.set(initSpace, cc);
    this.#identity = identity;
    this.#telemetry = telemetry;
    this.#telemetry.addEventListener("telemetry", this.#onTelemetry);
    this.#securityContext = securityContext;
    this.#cancelSpaceAccessLoss = runtime.storageManager
      ?.subscribeSpaceAccessLoss?.((space, error) => {
        const deleted = isDeletedSpaceError(error);
        for (const client of clients()) {
          client.post({
            type: NotificationType.SpaceAccessLost,
            space,
            ...(deleted && { deleted: true as const }),
          });
        }
        if (deleted) this.#markDeletedSpace(space);
      });
    // An access change is a denial or a recovery, and only a recovery leaves
    // the space with no access error. A storage manager that cannot say what
    // the error is cannot tell the two apart, so nothing is posted for it.
    const storage = runtime.storageManager;
    this.#cancelClientUpdateRequired = storage?.subscribeClientUpdateRequired?.(
      (status) => {
        for (const client of clients()) {
          client.post({
            type: NotificationType.ErrorReport,
            code: RuntimeErrorCode.ClientUpdateRequired,
            ...status,
          });
        }
      },
    );
    const accessError = storage?.spaceAccessError?.bind(storage);
    if (accessError !== undefined) {
      this.#cancelSpaceAccessRestored = storage?.subscribeSpaceAccessChange?.(
        (space) => {
          if (accessError(space) !== undefined) return;
          for (const client of clients()) {
            client.post({ type: NotificationType.SpaceAccessRestored, space });
          }
        },
      );
    }
    this.#cancelConnectionRestored = runtime.storageManager
      ?.subscribeConnectionRestored?.(() => {
        for (const client of clients()) {
          client.post({ type: NotificationType.ConnectionRestored });
        }
      });
  }

  /**
   * The runtime and home context this processor was built over, the tables
   * it keeps by space, by client, and by session, the disposed flag, the
   * render policy and ceiling a mount inherits, the boot-time health check's
   * verdict and whether `initialize()` waited for it, the adoption, private
   * inbox ensure and share intake the worker's housekeeping over Home
   * started, and the per-space context step, which a test drives directly.
   */
  get accessForTestingOnly(): {
    runtime: Runtime;
    readonly cc: PiecesController;
    readonly spaces: Map<DID, PiecesController>;
    subscriptions: Map<string, Cancel>;
    operationSubscriptions: Map<
      string,
      {
        cancel?: Cancel;
        cancelled: boolean;
        sessionKey?: string;
        client: WorkerClient;
      }
    >;
    operationSessions: Map<string, RuntimeOperationSession>;
    pieceSourceConfirmations: Map<
      string,
      { token: string; prepared: PreparedPieceSourceChange }
    >;
    isDisposed: boolean;
    vdomMounts: Map<
      string,
      { reconciler: WorkerReconciler; cancel: Cancel; client: WorkerClient }
    >;
    renderConfidentialityCeiling: RenderConfidentialityCeiling | undefined;
    readonly renderDeclassificationPolicy: RenderDeclassificationPolicy;
    readonly health: Promise<boolean>;
    readonly awaitedHealth: boolean;
    legacySpacesAdopted: Promise<void> | undefined;
    privateInboxEnsured: Promise<void> | undefined;
    profileRootsRepaired: Promise<void> | undefined;
    shareIntake: Promise<ShareIntake | undefined> | undefined;
    catalogRoomsAdopted: Promise<void> | undefined;
    readonly homeBringUpReleased: Promise<void> | undefined;
    getSpaceCtx(space: DID): PiecesController;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      get runtime() {
        return outerThis.#runtime;
      },
      set runtime(value) {
        outerThis.#runtime = value;
      },
      get health() {
        return outerThis.#health;
      },
      get awaitedHealth() {
        return outerThis.#awaitedHealth;
      },
      get legacySpacesAdopted() {
        return outerThis.#legacySpacesAdopted;
      },
      set legacySpacesAdopted(value) {
        outerThis.#legacySpacesAdopted = value;
      },
      get privateInboxEnsured() {
        return outerThis.#privateInboxEnsured;
      },
      set privateInboxEnsured(value) {
        outerThis.#privateInboxEnsured = value;
      },
      get profileRootsRepaired() {
        return outerThis.#profileRootsRepaired;
      },
      set profileRootsRepaired(value) {
        outerThis.#profileRootsRepaired = value;
      },
      get shareIntake() {
        return outerThis.#shareIntake;
      },
      set shareIntake(value) {
        outerThis.#shareIntake = value;
      },
      get catalogRoomsAdopted() {
        return outerThis.#catalogRoomsAdopted;
      },
      set catalogRoomsAdopted(value) {
        outerThis.#catalogRoomsAdopted = value;
      },
      get homeBringUpReleased() {
        return outerThis.#homeBringUpReleased;
      },
      cc: this.#cc,
      spaces: this.#spaces,
      get subscriptions() {
        return outerThis.#subscriptions;
      },
      set subscriptions(value) {
        outerThis.#subscriptions = value;
      },
      get operationSubscriptions() {
        return outerThis.#operationSubscriptions;
      },
      set operationSubscriptions(value) {
        outerThis.#operationSubscriptions = value;
      },
      get operationSessions() {
        return outerThis.#operationSessions;
      },
      set operationSessions(value) {
        outerThis.#operationSessions = value;
      },
      get pieceSourceConfirmations() {
        return outerThis.#pieceSourceConfirmations;
      },
      set pieceSourceConfirmations(value) {
        outerThis.#pieceSourceConfirmations = value;
      },
      get isDisposed() {
        return outerThis.#isDisposed;
      },
      set isDisposed(value) {
        outerThis.#isDisposed = value;
      },
      get vdomMounts() {
        return outerThis.#vdomMounts;
      },
      set vdomMounts(value) {
        outerThis.#vdomMounts = value;
      },
      get renderConfidentialityCeiling() {
        return outerThis.#renderConfidentialityCeiling;
      },
      set renderConfidentialityCeiling(value) {
        outerThis.#configureRenderCeiling(value);
      },
      get renderDeclassificationPolicy() {
        return outerThis.#renderDeclassificationPolicy;
      },
      getSpaceCtx: (space) => this.#getSpaceCtx(space),
    };
  }

  /**
   * Puts `ceiling` in force: the resolver and the providers every mount is
   * given, which are built for it, and the gate that decides a host's reads
   * under the root render policy it sets, with those same sources.
   */
  #configureRenderCeiling(
    ceiling: RenderConfidentialityCeiling | undefined,
  ): void {
    const runtime = this.#runtime;
    this.#renderConfidentialityCeiling = ceiling;
    this.#renderMembershipProvider = renderMembershipProviderFor(
      runtime,
      this.#identity,
      ceiling,
    );
    this.#renderModulePolicySource = renderModulePolicySourceFor(
      runtime,
      ceiling,
    );
    this.#renderConfidentialityResolver = renderConfidentialityResolverFor(
      runtime,
      this.#identity,
      ceiling,
      this.#sessionSpace,
      this.#renderMembershipProvider,
      this.#renderModulePolicySource,
    );
    this.#hostReadGate = new HostReadGate(rootRenderPolicyFor(ceiling), {
      resolveConfidentiality: this.#renderConfidentialityResolver,
      membership: this.#renderMembershipProvider,
      modulePolicies: this.#renderModulePolicySource,
    });
  }

  #siteTableCancel: Cancel | undefined;
  #siteTableWarned = new Set<string>();

  /**
   * Subscribes to the home-space site table and registers the last entry for
   * each space that contains only an HTTP or HTTPS origin. Fire-and-forget:
   * resolution hints are an enhancement, never a boot dependency.
   *
   * One entry is read rather than registered. A loopback origin names the
   * toolshed as the machine that wrote the row sees it, so it is no route for a
   * page that reached the toolshed by another name — and a browser refuses the
   * `ws://` socket it implies from an `https` page. When the entry is loopback
   * and this runtime's `apiUrl` is not, the space stays on the default hosts
   * (Memory on `memoryUrl`, else `apiUrl`; everything else on `apiUrl`), and
   * the row retires any earlier row for that space. A page that did reach
   * loopback registers it as usual. `apiUrl` decides because the entry would
   * carry the space's HTTP work as well as its Memory, and `apiUrl` is where
   * this page reached that work.
   *
   * Under a memory URL the runtime decides each remaining entry
   * (`Runtime.resolveSpaceHost`): one naming `apiUrl`'s origin or the memory
   * URL is the default route and is accepted without being recorded, which
   * also retires an earlier row for the space, since only the last row per
   * space is offered; one naming another deployment's origin is registered
   * once the runtime has read where that deployment serves Memory, which is
   * why each entry is registered asynchronously. An origin whose memory host
   * could not be learned, or past the origins the runtime keeps, leaves its
   * spaces on no route; the runtime warns about the origin once, so the rows
   * are not warned about here.
   *
   * ORDERING CONTRACT for embedders: push a newly learned hint through the
   * RegisterSpaceHost IPC before relying on that space, and proceed only when
   * registration succeeds. The first hint can replace a provisional
   * default-host provider that has not issued a write. A route already accepted
   * from the table remains fixed and rejects a conflicting IPC hint. The table
   * is the durable record.
   */
  watchSiteTable(): void {
    try {
      const userDid = this.#runtime.userIdentityDID;
      const table = this.#runtime.getCell(
        userDid,
        siteTableCause(userDid),
        siteTableSchema,
      );
      Promise.resolve(table.sync()).then(() => {
        // dispose() may have run while sync was in flight — installing
        // the sink then would leak a live subscription past disposal.
        if (this.#isDisposed) return;
        this.#siteTableCancel = table.sink(
          (entries: Readonly<SiteTable> | undefined) => {
            const latestEntries = new Map<
              string,
              { did: DID; host: string }
            >();
            for (const entry of entries ?? []) {
              if (
                !isDID(entry?.did) ||
                typeof entry.host !== "string" ||
                entry.host.length === 0
              ) {
                continue;
              }
              const read = readHttpOrigin(entry.host, "space host");
              if ("refused" in read) {
                console.warn(
                  `[RuntimeProcessor] Ignoring invalid site-table entry for ${entry.did}:`,
                  read.refused,
                );
                continue;
              }
              const host = read.origin;
              // A loopback entry names the toolshed from the machine that
              // wrote it, so a page served from anywhere else cannot reach it
              // — and a browser on an https page refuses the ws:// socket it
              // implies. Leave those spaces on the hosts this runtime already
              // reached: Memory on the default storage host, the rest on
              // `apiUrl`.
              if (
                isLoopbackHostname(host.hostname) &&
                !isLoopbackHostname(this.#runtime.apiUrl.hostname)
              ) {
                const key = `${entry.did}|${host.toString()}`;
                if (!this.#siteTableWarned.has(key)) {
                  this.#siteTableWarned.add(key);
                  const api = this.#runtime.apiUrl.toString();
                  const memory = this.#runtime.memoryUrl?.toString();
                  console.debug(
                    `[RuntimeProcessor] Ignoring loopback site-table entry for ${entry.did} ` +
                      `(${host.toString()}); using ${
                        memory === undefined
                          ? api
                          : `${memory} for Memory and ${api} otherwise`
                      }`,
                  );
                }
                // The table is last-row-wins, so this row also retires an
                // earlier non-loopback row for the same space: the space has
                // since moved to the writer's own toolshed.
                latestEntries.delete(entry.did);
                continue;
              }
              latestEntries.set(entry.did, {
                did: entry.did as DID,
                host: host.toString(),
              });
            }
            for (const entry of latestEntries.values()) {
              this.#registerSiteTableEntry(entry.did, entry.host);
            }
          },
        );
      }).catch((error: unknown) => {
        console.warn(
          "[RuntimeProcessor] Site table unavailable (continuing without hints):",
          error instanceof Error ? error.message : error,
        );
      });
    } catch (error) {
      console.warn(
        "[RuntimeProcessor] Site table watch failed to start:",
        error instanceof Error ? error.message : error,
      );
    }
  }

  /**
   * Registers one site-table row through `Runtime.resolveSpaceHost`, which
   * may first read where the row's origin serves Memory, and warns once per
   * row the runtime refuses for a route already fixed. The rows a foreign
   * origin's unread or unkept memory host refuses are the runtime's to warn
   * about, once per origin, and are not repeated here. A row the sink offers
   * again while its read is in flight shares the read.
   */
  #registerSiteTableEntry(did: DID, host: string): void {
    this.#runtime.resolveSpaceHost(did, host).then(
      (registration) => {
        if (registration.accepted) return;
        if (
          registration.reason === "foreign-host-unread" ||
          registration.reason === "foreign-host-limit"
        ) return;
        // Warn once per rejected fact. A seeded route or an earlier
        // accepted hint can fix a different host.
        const key = `${did}|${host}`;
        if (this.#siteTableWarned.has(key)) return;
        const effective = this.#runtime.hostForSpace(did).toString();
        if (effective !== host) {
          this.#siteTableWarned.add(key);
          console.warn(
            `[RuntimeProcessor] Site-table hint for ${did} not in effect ` +
              `(explicit space route already fixed); using ${effective}`,
          );
        }
      },
      (error: unknown) => {
        console.warn(
          `[RuntimeProcessor] Ignoring invalid site-table entry for ${did}:`,
          error instanceof Error ? error.message : error,
        );
      },
    );
  }

  /**
   * The PiecesController serving a space, if any. Used by the piece-created
   * callback to register a piece in its own space's list. It makes a context
   * only for a space where a piece runs: a piece is created by a running
   * pattern, and a space's context can have been dropped while that pattern's
   * start was under way, before it ran.
   */
  piecesFor(space: DID): PiecesController | undefined {
    return this.#spaces.get(space) ??
      (this.#runtime.runner.runsPieceIn(space)
        ? this.#getSpaceCtx(space)
        : undefined);
  }

  dispose(): Promise<void> {
    if (this.#disposingPromise) return this.#disposingPromise;
    this.#isDisposed = true;
    this.#disposal.abort();
    this.#disposingPromise = (async () => {
      this.#telemetry.removeEventListener("telemetry", this.#onTelemetry);
      try {
        this.#intentOutcomeCancel?.();
        this.#cancelSpaceAccessLoss?.();
        this.#cancelSpaceAccessLoss = undefined;
        this.#cancelSpaceAccessRestored?.();
        this.#cancelSpaceAccessRestored = undefined;
        this.#cancelConnectionRestored?.();
        this.#cancelConnectionRestored = undefined;
        this.#cancelClientUpdateRequired?.();
        this.#cancelClientUpdateRequired = undefined;
        this.#spaceAccessRetries.dispose();
        this.#intentOutcomeCancel = undefined;
        this.#profilePreloadCancel?.();
        this.#profilePreloadCancel = undefined;
        this.#siteTableCancel?.();
        this.#siteTableCancel = undefined;
        for (const cancel of this.#subscriptions.values()) {
          cancel();
        }
        this.#subscriptions.clear();
        for (const cancel of this.#historyWatches.values()) cancel();
        this.#historyWatches.clear();
        for (const subscription of this.#operationSubscriptions.values()) {
          subscription.cancelled = true;
          subscription.cancel?.();
        }
        this.#operationSubscriptions.clear();
        this.#operationSessions.clear();
        this.#pieceSourceConfirmations.clear();
        this.#snapshotShares.clear();
        this.#custodySeals.clear();
        for (const commit of this.#custodySealCommits.values()) {
          commit.abort(custodySealingUnavailable());
        }
        for (const cancel of this.#custodyAnswerWatches.values()) cancel();
        this.#custodyAnswerWatches.clear();

        // Clean up VDOM mounts
        for (const { reconciler, cancel } of this.#vdomMounts.values()) {
          cancel();
          reconciler.unmount();
        }
        this.#vdomMounts.clear();

        // A private inbox ensure still in flight is not waited for: a remote
        // read it has stalled on must not hold disposal. Disposal aborted its
        // signal above, so it sends nothing once its reads return; a read that
        // fails against the disposed runtime is dropped unreported; and the
        // next worker's first bring-up of Home starts the ensure again.
        await this.#runtime.storageManager.synced();
        await this.#runtime.dispose();
      } catch (e) {
        console.error(`Failure during WorkerRuntime disposal: ${e}`);
      }
    })();
    return this.#disposingPromise;
  }

  isDisposed(): boolean {
    return this.#isDisposed;
  }

  /** Sends an attached client the runtime's retained update requirement. */
  reportClientUpdateRequired(client: WorkerClient): void {
    const status = this.#runtime.storageManager?.clientUpdateRequired?.();
    if (status === undefined) return;
    client.post({
      type: NotificationType.ErrorReport,
      code: RuntimeErrorCode.ClientUpdateRequired,
      ...status,
    });
  }

  /**
   * Refuses an attach whose asserted security context is not this runtime's.
   *
   * One runtime is one signer under one enforcement configuration, so every
   * document attached to it acts as the same principal with the same posture.
   * A client asserting anything else is asking for a runtime this is not, and
   * the two contexts are never merged: a merge would leave each document
   * believing a posture the runtime does not hold. The refusal is the honest
   * answer, and a second runtime is the remedy.
   *
   * @throws If any field of the asserted context differs from the running
   *   one's. The message names every field that differs.
   */
  assertAttachable(asserted: RuntimeSecurityContext): void {
    const differing = securityContextDifferences(
      asserted,
      this.#securityContext,
    );
    if (differing.length === 0) return;
    const named = differing.map((field) => backtickQuote(field)).join(", ");
    throw new Error(
      "Attach refused: the asserted security context differs from the " +
        `runtime's at ${named}.`,
    );
  }

  /**
   * Tears down everything one client owns, leaving the runtime and every other
   * client's work running. This is what a client's departure costs: its cell
   * and operation subscriptions stop, its presence memberships end, its VDOM
   * trees unmount, and the documents nothing reads any longer are released
   * (`Runtime.releaseUnreadDocuments()`).
   *
   * The runtime itself is never touched here, however the departing client
   * came to leave. Only {@link dispose} ends a runtime, and only the client
   * that stood it up asks for that.
   *
   * `pieceSourceConfirmations` is deliberately not swept. It holds a two-phase
   * confirmation for a PIECE, keyed by the piece rather than by a client, and
   * its token is a UUID handed to whoever prepared the change -- so a
   * departing client takes the only means of confirming its pending entry with
   * it, and what is left is a token nobody holds, replaced the next time
   * anyone prepares a change to that piece. Two clients preparing one piece's
   * change do collide there, the second prepare invalidating the first's
   * token; that is a refusal rather than a lost write, and it is the same
   * collision two tabs have today.
   */
  disposeClient(client: WorkerClient): void {
    const prefix = clientKeyPrefix(client);
    this.#detachedClients.add(client);
    for (const key of this.#snapshotShares.keys()) {
      if (key.startsWith(prefix)) this.#snapshotShares.delete(key);
    }
    for (const key of this.#custodySeals.keys()) {
      if (key.startsWith(prefix)) this.#custodySeals.delete(key);
    }
    for (const [key, commit] of this.#custodySealCommits) {
      if (key.startsWith(prefix)) commit.abort(custodySealingUnavailable());
    }
    for (const [key, cancel] of [...this.#custodyAnswerWatches]) {
      if (!key.startsWith(prefix)) continue;
      cancel();
      this.#custodyAnswerWatches.delete(key);
    }

    for (const [key, cancel] of [...this.#historyWatches]) {
      if (!key.startsWith(prefix)) continue;
      cancel();
      this.#historyWatches.delete(key);
    }

    for (const [key, cancel] of [...this.#subscriptions]) {
      if (!key.startsWith(prefix)) continue;
      cancel();
      this.#subscriptions.delete(key);
      this.#subscriptionSpaces.delete(key);
    }

    for (
      const [subscriptionId, subscription] of [
        ...this.#operationSubscriptions,
      ]
    ) {
      if (subscription.client.id !== client.id) continue;
      this.handleOperationUnsubscribe({
        type: RequestType.OperationUnsubscribe,
        subscriptionId,
      }, client);
    }

    for (const [key, mount] of [...this.#vdomMounts]) {
      if (!key.startsWith(prefix)) continue;
      mount.cancel();
      mount.reconciler.unmount();
      this.#vdomMounts.delete(key);
    }

    for (const [sessionId, session] of [...this.#operationSessions]) {
      if (session.clientId !== client.id) continue;
      this.#operationSessions.delete(sessionId);
    }

    for (const [subscriptionId, membership] of [...this.#presenceMemberships]) {
      if (membership.client.id !== client.id) continue;
      void this.#endPresenceMembership(subscriptionId, membership);
    }

    this.#releaseIdleSpaceContexts();
    // What only this client read is now read by nothing.
    void this.#runtime.releaseUnreadDocuments();
  }

  #hostSelectedCell(ref: CellRef): Cell<unknown> {
    // The host selects an address; stored policy owns its schema and label.
    return getCell(this.#runtime, {
      space: ref.space,
      id: ref.id,
      path: ref.path,
      scope: ref.scope,
    });
  }

  /**
   * Resolve the piece context for a space. The space the worker was
   * initialized with gets the context built at initialize; any other
   * space lazily gets its own PiecesController, sharing
   * this worker's runtime/scheduler/storage (the storage layer is
   * already multi-space). The per-space session authenticates as the
   * user — no per-space signer, matching the storage connections.
   *
   * `space` is required: piece operations carry their space explicitly,
   * with no implicit default at this layer. A request arrives as data, so
   * its `space` can be missing despite the type. This method throws when it
   * is.
   */
  #getSpaceCtx(space: DID): PiecesController {
    const target: DID | undefined = space;
    if (!target) {
      throw new Error("Piece operations must name a space explicitly.");
    }
    let ctx = this.#spaces.get(target);
    if (!ctx) {
      const created = new PiecesController(
        { as: this.#identity, space: target },
        this.#runtime,
      );
      ctx = created;
      this.#spaces.set(target, ctx);
      // The constructor kicks the space-cell sync into `ready` without
      // awaiting it. Observe the failure and evict, so a transient
      // error (unreachable host, bad space) doesn't poison this space
      // for the worker's lifetime — the next request rebuilds the
      // context — and doesn't surface as an unhandled rejection.
      created.ready.catch((error: unknown) => {
        if (this.#spaces.get(target) === created) {
          this.#spaces.delete(target);
        }
        console.error(
          `[RuntimeProcessor] Space context for ${target} failed to sync:`,
          error instanceof Error ? error.message : error,
        );
      });
    }
    return ctx;
  }

  /**
   * Whether anything in `space` is open here: a piece whose result is in it
   * running, or a client's cell subscription or view mount of a cell in it.
   */
  #spaceIsOpen(space: DID): boolean {
    if (this.#runtime.runner.runsPieceIn(space)) return true;
    for (const open of this.#subscriptionSpaces.values()) {
      if (open === space) return true;
    }
    for (const mount of this.#vdomMounts.values()) {
      if (mount.space === space) return true;
    }
    return false;
  }

  /**
   * Drops the piece context of each space in which nothing is open, apart
   * from the home space's and the user's own, so that the space cell it
   * holds, and what that cell's watch reaches, can be released. The next
   * request naming the space makes it a context of its own again. A request
   * already holding the dropped one finishes with it.
   */
  #releaseIdleSpaceContexts(): void {
    for (const [space, ctx] of [...this.#spaces]) {
      if (ctx === this.#cc || space === this.#identity.did()) continue;
      if (this.#spaceIsOpen(space)) continue;
      this.#spaces.delete(space);
    }
  }

  async handleCellGet(
    request: CellGetRequest,
  ): Promise<CellGetResponse> {
    // `MetaField` does not include `cfc`. A request arrives as data, though,
    // and checking its fields is this handler's job. As a result, `meta` can
    // be `cfc`. The branch below passes any `meta` that is not a link field to
    // `getMetaRaw()`. `getMetaRaw()` reads whichever document-root field it is
    // given. The `cfc` field holds the raw label metadata, `Caveat.source`
    // included. So we refuse the request here. A label for display comes from
    // `includeCfcLabel` on a `CellGet` request or from a `CellGetCfcLabel`
    // request. Both return the label with `Caveat.source` removed.
    if ((request.meta as string | undefined) === "cfc") {
      throw new Error(
        'A `CellGet` request with `meta: "cfc"` is not served; ' +
          "use `CellHandle.getCfcLabel()` for the redacted display view",
      );
    }
    let cell = getCell(this.#runtime, request.cell);
    if (request.meta !== undefined) {
      // The document root, which the keyed ancestor's schema does not
      // describe.
      const { keyedFrom: _keyedFrom, ...address } = request.cell;
      const rootCell = getCell(this.#runtime, { ...address, path: [] });
      await this.#hostReadGate.settleMetadata(rootCell);
      // Read after the wait, so that a ceiling configured meanwhile decides.
      const gate = this.#hostReadGate;
      if (request.meta !== "argument" && request.meta !== "result") {
        // A metadata field that is not a link returns the raw data.
        return gate.readMetadata(rootCell, request.meta);
      }
      // A metadata link field reads the cell it links to, once its document
      // admits the read.
      const refusal = gate.metadataRefusal(rootCell);
      if (refusal !== undefined) return refusal;
      const link = getMetaLink(rootCell, request.meta);
      if (link === undefined) return gate.nothing();
      cell = this.#runtime.getCellFromLink({
        ...link,
        path: [...link.path, ...request.cell.path],
      });
    }
    // The sigil links inside the answer carry each cell's `cfcLabelView` in
    // its display form, the same redaction the top-level `cfcLabel` gets.
    // Display-only: the worker neither persists nor re-imports inbound views,
    // so a redacted copy cannot round-trip into under-labeled state. The
    // conversion preserves a `FabricPrimitive` by identity, and the
    // envelope's encoding carries one to the main thread with its class. The
    // read cell's own ref, when asked for, addresses for a metadata link read
    // the linked cell itself, so the caller can subscribe to it or consult
    // its schema's declarations.
    await this.#hostReadGate.settle(cell);
    return this.#hostReadGate.read(cell, {
      includeRef: request.includeRef,
      includeCfcLabel: request.includeCfcLabel,
    });
  }

  async handleCellPull(
    request: CellPullRequest,
  ): Promise<CellGetResponse> {
    const cell = getCell(this.#runtime, request.cell);
    await cell.pull({ awaitDurability: request.awaitDurability });
    return await this.handleCellGet({
      type: RequestType.CellGet,
      cell: request.cell,
    });
  }

  /**
   * Classifies whether recorded reads depend on pending local writes.
   * Missing read observations retain the full initialization barrier.
   */
  #initializationReadState(
    tx: IExtendedStorageTransaction,
  ): "confirmed" | "pending" | "unknown" {
    const reads = tx.tx.getReadActivities?.();
    if (reads === undefined) return "unknown";
    for (const read of reads) {
      if (
        this.#runtime.storageManager.open(read.space).replica.hasPendingWrite(
          read.id,
          read.scope,
          tx.tx.scopeKeyIdentity,
        )
      ) return "pending";
    }
    return "confirmed";
  }

  /** Atomically stores a default only while the target has no backing value. */
  async handleCellInitialize(
    request: CellInitializeRequest,
  ): Promise<CellValueResponse> {
    if (request.value === undefined) {
      throw new TypeError("Cell initialize requires a defined value.");
    }
    const initial = mapCellRefsToSigilLinks(request.value);
    const target = getCell(this.#runtime, request.cell);
    const readinessFailure = await target.pull().then(
      () => undefined,
      (error: unknown) => ({ error }),
    );
    // A value found already stored is read inside a transaction, which
    // cannot wait, so what deciding that read consults is loaded first.
    await this.#hostReadGate.settle(target);
    // Projection can discover reads beyond the initial pull. editWithRetry
    // reconciles documents read as absent and re-runs this probe when those
    // documents turn out to exist.
    const existing = await this.#runtime.editWithRetry((tx) => {
      const cell = target.withTx(tx);
      try {
        const value = (
            cell.getRaw({ lastNode: "writeRedirect" }) === undefined ||
            cell.get() === undefined
          )
          ? undefined
          : this.#hostReadGate.read(cell);
        const state = this.#initializationReadState(tx);
        if (readinessFailure !== undefined && state !== "pending") {
          throw readinessFailure.error;
        }
        return state === "confirmed" ? value : undefined;
      } catch (error) {
        // Only a recorded pending write justifies retrying a failed read
        // after repair. Other readiness and projection failures propagate.
        if (this.#initializationReadState(tx) !== "pending") throw error;
        return undefined;
      }
    });
    if (existing.error) throw new Error(existing.error.message);
    if (existing.ok !== undefined) return existing.ok;

    // A pending commit or its retry can install a producer for an absent
    // value. Keep demand active through the full barrier before storing a
    // default, including after an optimistic backing value is withdrawn.
    await target.pull({ awaitDurability: true });
    let stored: CellValueResponse | undefined;
    const result = await this.#runtime.editWithRetry((tx) => {
      const cell = getCell(this.#runtime, request.cell).withTx(tx);
      // Initialization materializes the same backing value a whole-cell write
      // targets. A schema default is a readable fallback, not proof that the
      // cell has been stored, and a write redirect is an address rather than
      // backing data. Treating either as an existing value leaves a later
      // child write with no durable parent and can replace the visible default.
      // Follow a final write redirect only for this existence check, while
      // retaining the view schema because its scope cap controls whether that
      // redirect is reachable. When storage already won, the host is sent
      // the value this transaction found, read as every host read is, and
      // read here, before the transaction ends, so that a write landing after
      // it commits is not mistaken for what it selected. The transaction
      // wrote nothing, so a read of the runtime's state sees what it saw.
      const backing = cell.getRaw({
        lastNode: "writeRedirect",
      });
      if (backing !== undefined) {
        if (cell.get() === undefined) {
          throw new TypeError(
            "Cell backing value is incompatible with its schema.",
          );
        }
        stored = this.#hostReadGate.read(getCell(this.#runtime, request.cell));
        return undefined;
      }
      stored = undefined;
      cell.set(initial);
      return hostValueOf(initial);
    });
    if (result.error) throw new Error(result.error.message);
    return stored ?? this.#hostReadGate.sentByHost(result.ok);
  }

  /**
   * Handles a `CellSetRequest`. A `CellHandle.set()` is a blind leaf overwrite
   * (last-write-wins); `CellHandle.push()` sends only appended members and
   * uses `Cell.push()`'s native mergeable operation. The decision is made by
   * _method_, never by inspecting the value's shape.
   */
  handleCellSet(request: CellSetRequest): void | Promise<void> {
    const commit = this.applyCellSet(request);
    if (request.awaitCommit) return this.#requireCellCommit(commit);
    void commit.catch((error) => {
      console.error(
        "[RuntimeProcessor] Cell set commit failed:",
        error,
      );
    });
  }

  handleCellPush(request: CellPushRequest): void | Promise<void> {
    const tx = this.#runtime.edit();
    // A frame ordinal distinguishes members within one append. The operation
    // cause distinguishes first members minted by independent client runtimes.
    const frame = pushFrame({
      cause: `runtime-client cell push ${crypto.randomUUID()}`,
      runtime: this.#runtime,
      tx,
      space: request.cell.space,
      generatedIdCounter: 0,
    });
    try {
      const cell = getCell(this.#runtime, request.cell) as Cell<FabricValue[]>;
      const values = request.values.map(mapCellRefsToSigilLinks);
      cell.withTx(tx).pushAll(values);
    } finally {
      popFrame(frame);
    }
    this.#runtime.prepareTxForCommit(tx);
    const commit = tx.commit().settled;
    if (request.awaitCommit) return this.#requireCellCommit(commit);
    this.#observeCellCommit(commit, "push");
  }

  #operationSessionKey(cell: CellGetRequest["cell"]): string {
    return JSON.stringify([
      cell.space,
      cell.id,
      cell.scope ?? "space",
      cell.path,
    ]);
  }

  #operationTarget(
    cell: CellGetRequest["cell"],
    operationSessionId: string | undefined,
    client: WorkerClient,
  ) {
    if (
      operationSessionId !== undefined &&
      (operationSessionId.length === 0 || operationSessionId.length > 256)
    ) {
      throw new Error("operation session id is malformed");
    }
    const cellKey = this.#operationSessionKey(cell);
    const sessionKey = operationSessionId;
    const existing = sessionKey === undefined
      ? undefined
      : this.#operationSessions.get(sessionKey);
    if (existing !== undefined) {
      if (existing.cellKey !== cellKey) {
        throw new Error("operation session cannot change its source cell");
      }
      return { ...existing.target, sessionKey, session: existing };
    }
    const link = getCell(this.#runtime, cell).resolveAsCell()
      .getAsNormalizedFullLink();
    const provider = this.#runtime.storageManager.open(link.space);
    const capability = hasOperationStorageCapability(provider)
      ? provider
      : provider.replica;
    if (!hasOperationStorageCapability(capability)) {
      throw new Error(
        "runtime storage does not support collaborative operations",
      );
    }
    const target = {
      capability,
      address: {
        id: link.id,
        scope: link.scope,
        path: toValuePath(link.path),
      },
    };
    if (sessionKey === undefined) {
      return { ...target, sessionKey: undefined, session: undefined };
    }
    const session = {
      cellKey,
      target,
      subscriptions: new Set<string>(),
      clientId: client.id,
    };
    this.#operationSessions.set(sessionKey, session);
    return { ...target, sessionKey, session };
  }

  /**
   * Joins a presence room for the client: the one derived from the cell's
   * resolved field, or the one the request names, under the cell's space.
   * The first snapshot is the request's response; every later event of the
   * membership reaches the client as a `presence:update`.
   */
  async handlePresenceJoin(
    request: PresenceJoinRequest,
    client: WorkerClient = ownerClient,
  ): Promise<PresenceJoinResponse> {
    if (this.#presenceMemberships.has(request.subscriptionId)) {
      throw new Error("presence membership id is already in use");
    }
    const link = getCell(this.#runtime, request.cell).resolveAsCell()
      .getAsNormalizedFullLink();
    const provider = this.#runtime.storageManager.open(link.space);
    const capability = hasPresenceStorageCapability(provider)
      ? provider
      : provider.replica;
    if (!hasPresenceStorageCapability(capability)) {
      throw new Error("runtime storage does not support presence");
    }
    const room = request.room ?? presenceRoomForField({
      space: link.space,
      branch: DEFAULT_BRANCH,
      id: link.id,
      scopeKey: resolveScopeKey(
        link.scope,
        this.#runtime.storageManager.scopeKeyIdentity(),
      ),
      path: toValuePath(link.path),
    });
    const state: RuntimePresenceMembership = {
      client,
      membership: undefined,
      ended: false,
    };
    this.#presenceMemberships.set(request.subscriptionId, state);
    let opening: Extract<PresenceEvent, { kind: "snapshot" }> | undefined;
    let membership: PresenceMembership;
    try {
      membership = await capability.joinPresenceRoom(room, (event) => {
        if (this.#presenceMemberships.get(request.subscriptionId) !== state) {
          return;
        }
        // The membership delivers its opening snapshot before it is handed
        // back, and that one is the join's response rather than an update.
        if (opening === undefined && event.kind === "snapshot") {
          opening = event;
          return;
        }
        queueMicrotask(() =>
          client.post({
            type: NotificationType.PresenceUpdate,
            subscriptionId: request.subscriptionId,
            event: toPresenceWireEvent(event),
          })
        );
      });
    } catch (error) {
      if (this.#presenceMemberships.get(request.subscriptionId) === state) {
        this.#presenceMemberships.delete(request.subscriptionId);
      }
      throw error;
    }
    state.membership = membership;
    if (state.ended || this.#isDisposed) {
      await membership.leave();
      throw new Error("presence membership ended while joining");
    }
    return {
      participantId: membership.participantId,
      room,
      participants: opening?.participants ?? [],
    };
  }

  /**
   * Replaces the client's record in the room. A publication outside the
   * relay's bounds throws before anything is sent.
   */
  handlePresencePublish(
    request: PresencePublishRequest,
    client: WorkerClient = ownerClient,
  ): BooleanResponse {
    const state = this.#presenceMemberships.get(request.subscriptionId);
    if (
      state === undefined || state.client.id !== client.id ||
      state.membership === undefined
    ) {
      return { value: false };
    }
    state.membership.publish({ name: request.name, facets: request.facets });
    return { value: true };
  }

  /** Ends the client's membership; a membership is its joiner's to end. */
  async handlePresenceLeave(
    request: PresenceLeaveRequest,
    client: WorkerClient = ownerClient,
  ): Promise<BooleanResponse> {
    const state = this.#presenceMemberships.get(request.subscriptionId);
    if (state === undefined || state.client.id !== client.id) {
      return { value: false };
    }
    await this.#endPresenceMembership(request.subscriptionId, state);
    return { value: true };
  }

  /** Forgets the membership `state` held at `subscriptionId`, and leaves it. */
  async #endPresenceMembership(
    subscriptionId: string,
    state: RuntimePresenceMembership,
  ): Promise<void> {
    this.#presenceMemberships.delete(subscriptionId);
    state.ended = true;
    await state.membership?.leave();
  }

  async handleOperationCapabilities(
    request: OperationCapabilitiesRequest,
    client: WorkerClient = ownerClient,
  ): Promise<OperationCapabilitiesResponse> {
    const { capability } = this.#operationTarget(
      request.cell,
      request.operationSessionId,
      client,
    );
    return { codecs: [...await capability.operationCodecs()] };
  }

  async handleOperationQuery(
    request: OperationQueryRequest,
    client: WorkerClient = ownerClient,
  ): Promise<OperationFieldResponse> {
    const { capability, address } = this.#operationTarget(
      request.cell,
      request.operationSessionId,
      client,
    );
    const field = await capability.queryOperationField({
      ...address,
      ...(request.after === undefined ? {} : { after: request.after }),
    });
    return { field: field };
  }

  async handleOperationApply(
    request: OperationApplyRequest,
    client: WorkerClient = ownerClient,
  ): Promise<OperationApplyResponse> {
    const { capability, address } = this.#operationTarget(
      request.cell,
      request.operationSessionId,
      client,
    );
    const resolution = await capability.applyOperation({
      op: "apply-op",
      ...address,
      codec: request.codec,
      submissionId: request.submissionId,
      base: request.base,
      ...(request.baselineHash === undefined
        ? {}
        : { baselineHash: request.baselineHash }),
      payload: request.payload,
    });
    return { resolution: resolution };
  }

  async handleOperationSubscribe(
    request: OperationSubscribeRequest,
    client: WorkerClient = ownerClient,
  ): Promise<BooleanResponse> {
    if (this.#operationSubscriptions.has(request.subscriptionId)) {
      return { value: false };
    }
    const { capability, address, sessionKey, session } = this.#operationTarget(
      request.cell,
      request.operationSessionId,
      client,
    );
    // A subscription id is a UUID the client mints, so two clients never
    // collide on one. What the owning client settles is where an update goes,
    // and what a departing client takes with it.
    const subscription: {
      cancel?: Cancel;
      cancelled: boolean;
      sessionKey?: string;
      client: WorkerClient;
    } = {
      cancelled: false,
      client,
      ...(sessionKey === undefined ? {} : { sessionKey }),
    };
    this.#operationSubscriptions.set(request.subscriptionId, subscription);
    session?.subscriptions.add(request.subscriptionId);
    let cancel: Cancel;
    try {
      cancel = await capability.subscribeOperationField({
        ...address,
        ...(request.after === undefined ? {} : { after: request.after }),
      }, (field) => {
        if (
          this.#operationSubscriptions.get(request.subscriptionId) !==
            subscription
        ) return;
        queueMicrotask(() =>
          client.post({
            type: NotificationType.OperationUpdate,
            subscriptionId: request.subscriptionId,
            field: field,
          })
        );
      });
    } catch (error) {
      if (
        this.#operationSubscriptions.get(request.subscriptionId) ===
          subscription
      ) {
        this.#operationSubscriptions.delete(request.subscriptionId);
        session?.subscriptions.delete(request.subscriptionId);
        if (
          sessionKey !== undefined && session?.subscriptions.size === 0 &&
          this.#operationSessions.get(sessionKey) === session
        ) {
          this.#operationSessions.delete(sessionKey);
        }
      }
      throw error;
    }
    if (
      this.#isDisposed || subscription.cancelled ||
      this.#operationSubscriptions.get(request.subscriptionId) !== subscription
    ) {
      cancel();
      return { value: false };
    }
    subscription.cancel = cancel;
    return { value: true };
  }

  async handleOperationRelease(
    request: OperationReleaseRequest,
    client: WorkerClient = ownerClient,
  ): Promise<BooleanResponse> {
    const { capability, address } = this.#operationTarget(
      request.cell,
      request.operationSessionId,
      client,
    );
    await capability.releaseOperationField({
      op: "release-op-field",
      ...address,
      codec: request.codec,
      cursor: request.cursor,
    });
    return { value: true };
  }

  handleOperationUnsubscribe(
    request: OperationUnsubscribeRequest,
    client: WorkerClient = ownerClient,
  ): BooleanResponse {
    const subscription = this.#operationSubscriptions.get(
      request.subscriptionId,
    );
    // A subscription is its subscriber's to stop, and no one else's. The id
    // is a UUID, so another client naming it is a client that came by it
    // somehow rather than one that guessed it -- which is the case worth
    // refusing.
    if (subscription === undefined || subscription.client.id !== client.id) {
      return { value: false };
    }
    this.#operationSubscriptions.delete(request.subscriptionId);
    subscription.cancelled = true;
    subscription.cancel?.();
    if (subscription.sessionKey !== undefined) {
      const session = this.#operationSessions.get(subscription.sessionKey);
      session?.subscriptions.delete(request.subscriptionId);
      if (session?.subscriptions.size === 0) {
        this.#operationSessions.delete(subscription.sessionKey);
      }
    }
    return { value: true };
  }

  handleOperationSessionClose(
    request: OperationSessionCloseRequest,
    client: WorkerClient = ownerClient,
  ): BooleanResponse {
    const session = this.#operationSessions.get(request.operationSessionId);
    if (session === undefined || session.clientId !== client.id) {
      return { value: false };
    }
    return {
      value: this.#operationSessions.delete(request.operationSessionId),
    };
  }

  /**
   * Applies a `CellSetRequest`, the blind, last-write-wins arm.
   * `Runtime.commitUiCellWrite()` owns its structural precondition, retry
   * policy, and per-address supersede lane. Ordinary UI writes remain
   * fire-and-forget, while strict capability writes can await the same outcome
   * through `handleCellSet()`.
   */
  applyCellSet(request: CellSetRequest) {
    const cell = getCell(this.#runtime, request.cell);
    const value = mapCellRefsToSigilLinks(request.value);
    return this.#runtime.commitUiCellWrite(cell, value, {
      blind: true,
      supersedeKey: this.#operationSessionKey(request.cell),
    });
  }

  handleCellSend(
    request: CellSendRequest,
  ): undefined | Promise<CellSendResponse> {
    const event = mapCellRefsToSigilLinks(request.event);
    return this.#sendCellEvent(
      request.cell,
      (send) => send(event),
      request.awaitHandling
        ? "handling"
        : request.awaitCommit
        ? "commit"
        : undefined,
    );
  }

  /**
   * Applies a `CellSendReviewedRequest`: sends the request's payload through
   * a native control bound to the request's surface and action, which stamps
   * the event with `native` provenance for them, replacing any `provenance`
   * the payload carries, and marks it renderer-trusted, and waits for the
   * event's handling. Reached only through a client of this worker, which a
   * pattern the worker runs is not. Returns `{ handling: "withheld" }` for a
   * handling whose outcome is withheld, which reports the same thing whether
   * it committed or not, and nothing otherwise.
   *
   * @throws If the payload is not a record, or the surface or action is
   *   blank, and when the event, or the run of the stream's handler, is
   *   refused, except for a run whose outcome is withheld.
   */
  async handleCellSendReviewed(
    request: CellSendReviewedRequest,
  ): Promise<CellSendResponse> {
    const payload = mapCellRefsToSigilLinks(request.event);
    if (!isPlainObject(payload)) {
      throw new Error("A reviewed action's event must be a record.");
    }
    if (
      typeof request.surface !== "string" || typeof request.action !== "string"
    ) {
      throw new Error("A reviewed action requires a surface and an action.");
    }
    const control = { surface: request.surface, action: request.action };
    return await this.#sendCellEvent(
      request.cell,
      (send) => bindNativeUiControl({ send }, control)(payload),
      "handling",
    );
  }

  /**
   * Helper for `handleCellSend()` and `handleCellSendReviewed()`, which sends
   * an event to `ref` in a transaction of its own. `deliver` sends the event
   * through the function it is given. With `wait` undefined the outcome is
   * logged; `commit` waits for the transaction's commit, and `handling` for
   * the commit of the handler's run as well, and either rejects with the
   * refusal. `handling` resolves with `{ handling: "withheld" }` for a run
   * whose outcome is withheld, which may have committed or not and never
   * rejects.
   *
   * The event goes to the address `ref`'s stored links lead to, so each
   * document they pass through is loaded first, and events reach their
   * streams in the order they were sent. A send whose documents cannot be
   * loaded, or that the runtime's disposal overtakes, sends nothing, and
   * rejects or is logged as a refusal is.
   */
  #sendCellEvent(
    ref: CellRef,
    deliver: (send: (event: unknown) => void) => void,
    wait: "commit" | "handling" | undefined,
  ): undefined | Promise<CellSendResponse> {
    const target = getCell(this.#runtime, ref);
    const earlier = this.#loadingSends;
    const loading = earlier === undefined
      ? this.#loadLinkedDocuments(target)
      : undefined;
    if (earlier === undefined && loading === undefined) {
      return this.#enqueueCellEvent(target, deliver, wait);
    }
    const enqueued = (async () => {
      await earlier;
      // A send that queued behind an earlier one checks its documents once
      // its turn comes, since a link can change while it waits.
      await (loading ?? this.#loadLinkedDocuments(target));
      if (this.#isDisposed) {
        throw new Error("The runtime was disposed before the event was sent.");
      }
      // In an object, so that the outcome of the send is not awaited here:
      // holding later sends behind a handler's run would hold them behind
      // work that may wait for them.
      return { outcome: this.#enqueueCellEvent(target, deliver, wait) };
    })();
    const lane = enqueued.then(() => {}, () => {});
    this.#loadingSends = lane;
    void lane.then(() => {
      if (this.#loadingSends === lane) this.#loadingSends = undefined;
    });
    const outcome = enqueued.then(({ outcome }) => outcome);
    if (wait !== undefined) return outcome;
    void outcome.catch((error) => {
      console.error("[RuntimeProcessor] Cell send failed:", error);
    });
    return undefined;
  }

  /**
   * Helper for `#sendCellEvent()`, which loads each document the links from
   * `target` pass through that the replica has no basis for, not even a
   * confirmed absence, so that `target` resolves to the address those links
   * name rather than to the first document still to arrive. A send derives
   * the event's durable id and its stream's entries from that address.
   * Returns `undefined`, loading nothing, when the replica has a basis for
   * every one, and otherwise a promise that resolves once each has loaded.
   * A document that does not exist ends the links, as a stream's own
   * document, which holds no value, often does.
   *
   * @throws The promise rejects with a `DocumentLoadError` when a load fails,
   *   as one the server refuses does.
   */
  #loadLinkedDocuments(target: Cell<unknown>): Promise<void> | undefined {
    // A replica that reports no coverage replicates nothing lazily, so it
    // holds every document it can.
    const unloaded = (): NormalizedFullLink | undefined => {
      const end = target.resolveAsCell().getAsNormalizedFullLink();
      const covered = this.#runtime.storageManager.open(end.space).replica
        .hasLocalDocumentCoverage?.(end.id, end.scope);
      return covered === false ? end : undefined;
    };
    const first = unloaded();
    if (first === undefined) return undefined;
    return (async () => {
      // Each pass loads the document a resolution stopped at, so that the
      // next one goes past it, and loads each document once, so the passes
      // end.
      const loaded = new Set<string>();
      const keyOf = ({ space, scope, id }: NormalizedFullLink) =>
        JSON.stringify([space, scope, id]);
      for (
        let end: NormalizedFullLink | undefined = first;
        end !== undefined && !loaded.has(keyOf(end));
        end = unloaded()
      ) {
        loaded.add(keyOf(end));
        await loadDocument(this.#runtime, this.#runtime.getCellFromLink(end));
      }
    })();
  }

  /**
   * Helper for `#sendCellEvent()`, which opens the event's transaction once
   * the documents `target` is reached through are loaded, sends the event in
   * it, and commits it, waiting as `wait` asks.
   */
  #enqueueCellEvent(
    target: Cell<unknown>,
    deliver: (send: (event: unknown) => void) => void,
    wait: "commit" | "handling" | undefined,
  ): undefined | Promise<CellSendResponse> {
    const tx = this.#runtime.edit();
    const cell = target.withTx(tx);
    const handled = wait === "handling"
      ? Promise.withResolvers<IExtendedStorageTransaction>()
      : undefined;
    deliver(
      handled === undefined
        ? (event) => cell.send(event)
        : (event) => sendEvent(cell, event, handled.resolve),
    );
    this.#runtime.prepareTxForCommit(tx);
    const commit = tx.commit().settled;
    if (handled !== undefined) {
      return this.#requireCellCommit(commit).then(
        async (): Promise<CellSendResponse> => {
          const handledTx = await handled.promise;
          const handling = handledTx.status();
          if (handling.status === "error") {
            throw new Error(transactionFailureMessage(handling.error));
          }
          // A handling whose outcome is withheld may have committed or not
          // (events.md §5), so it resolves, saying so.
          return isWithheldDelivery(handledTx)
            ? { handling: "withheld" }
            : undefined;
        },
      );
    }
    if (wait === "commit") {
      return this.#requireCellCommit(commit).then(() => undefined);
    }
    this.#observeCellCommit(commit, "send");
    return undefined;
  }

  #observeCellCommit(
    commit: ReturnType<ReturnType<Runtime["edit"]>["commit"]>["settled"],
    operation: "set" | "push" | "send",
  ): void {
    void commit.then(
      (result) => {
        if (result.error) {
          console.error(
            `[RuntimeProcessor] Cell ${operation} commit failed:`,
            result.error,
          );
        }
      },
      (error) => {
        console.error(
          `[RuntimeProcessor] Cell ${operation} commit failed:`,
          error,
        );
      },
    );
  }

  async #requireCellCommit(
    commit: ReturnType<ReturnType<Runtime["edit"]>["commit"]>["settled"],
  ): Promise<void> {
    const result = await commit;
    if (result.error) throw new Error(result.error.message);
  }

  handleCellSubscribe(
    request: CellSubscribeRequest,
    client: WorkerClient = ownerClient,
  ): BooleanResponse {
    const key = clientScopedKey(client, cellRefToKey(request.cell));

    if (this.#subscriptions.has(key)) {
      return { value: false };
    }

    const cell = getCell(this.#runtime, request.cell);

    // Whether this subscription has been reported as reading through a
    // proxy, so that it is reported once rather than on every delivery.
    let reported = false;
    const cancel = this.#hostReadGate.subscribe(cell, request.cell, {
      includeCfcLabel: request.includeCfcLabel,
      includeWrittenPrincipal: request.includeWrittenPrincipal,
    }, (value) => {
      // Log subscriptions whose schema gives no shape and that produce
      // CellResult proxies, `true` and a schema of annotations alone among
      // them. These are the call sites that need real schemas added. The
      // schema checked is the one the cell reads under, which for a ref keyed
      // from an ancestor is the one the worker narrowed to.
      if (reported || !isCellResult(value)) return;
      const schema = cell.getAsNormalizedFullLink().schema;
      if (!subscriptionSchemaGivesShape(schema)) {
        reported = true;
        console.error(
          `[handleCellSubscribe] EMPTY SCHEMA SUBSCRIPTION producing ` +
            `CellResult proxy. Add a schema to this subscription site!\n` +
            `  cell: ${request.cell.id}\n` +
            `  path: ${JSON.stringify(request.cell.path)}\n` +
            `  space: ${request.cell.space}\n` +
            `  schema: ${JSON.stringify(schema)}`,
        );
      }
    }, (update) =>
      // `.sink` fires synchronously on invocation. Each notification leaves
      // in a microtask so that the subscription response returns before it.
      queueMicrotask(() => client.post(update)));

    this.#subscriptions.set(key, cancel);
    this.#subscriptionSpaces.set(key, request.cell.space);
    return { value: true };
  }

  /**
   * Cancels `client`'s subscription to the cell `request` names, and asks the
   * runtime to release the documents nothing reads once it has gone
   * (`Runtime.releaseUnreadDocuments()`), as a client's departure does. A
   * pane closing cancels each of its subscriptions in turn, and those
   * requests share the runtime's passes rather than costing one each.
   */
  handleCellUnsubscribe(
    request: CellUnsubscribeRequest,
    client: WorkerClient = ownerClient,
  ): BooleanResponse {
    const key = clientScopedKey(client, cellRefToKey(request.cell));
    const cancel = this.#subscriptions.get(key);
    if (cancel) {
      cancel();
      this.#subscriptions.delete(key);
      this.#subscriptionSpaces.delete(key);
      this.#releaseIdleSpaceContexts();
      void this.#runtime.releaseUnreadDocuments();
      return { value: true };
    }
    return { value: false };
  }

  /**
   * Answers where `request.cell`'s links lead, from what the replica holds
   * now. With `loaded`, the documents they pass through that the replica has
   * no basis for are loaded first, as a send's are, so a cold chain answers
   * its end rather than the first document still to arrive; only then is the
   * answer a promise.
   *
   * @throws The promise rejects with a `DocumentLoadError` when such a load
   *   fails.
   */
  handleCellResolveAsCell(
    request: CellResolveAsCellRequest & { loaded?: undefined },
  ): CellResponse;
  handleCellResolveAsCell(
    request: CellResolveAsCellRequest,
  ): CellResponse | Promise<CellResponse>;
  handleCellResolveAsCell(
    request: CellResolveAsCellRequest,
  ): CellResponse | Promise<CellResponse> {
    const target = getCell(this.#runtime, request.cell);
    const answer = (): CellResponse => ({
      cell: resolvedCellRef(target.resolveAsCell()),
    });
    const loading = request.loaded === true
      ? this.#loadLinkedDocuments(target)
      : undefined;
    return loading === undefined ? answer() : loading.then(answer);
  }

  /** Keeps release authority in this backend while the host shows a preview. */
  async handleSnapshotSharePrepare(
    request: SnapshotSharePrepareRequest,
    client: WorkerClient = ownerClient,
  ): Promise<SnapshotSharePreview> {
    if (this.#isDisposed || this.#detachedClients.has(client)) {
      throw new Error("Snapshot sharing is unavailable");
    }
    const source = this.#hostSelectedCell(request.source);
    const audience = request.audience;
    if (
      !isObjectNotArray(audience) ||
      ("user" in audience) === ("space" in audience)
    ) throw new Error("Snapshot sharing requires one audience");
    const audienceCell = this.#hostSelectedCell(
      "user" in audience ? audience.user : audience.space,
    );
    const appendBooksTo = request.appendBooksTo && {
      recommended: this.#hostSelectedCell(
        request.appendBooksTo.recommended,
      ),
      received: this.#hostSelectedCell(request.appendBooksTo.received),
    };
    await Promise.all([
      source.sync(),
      audienceCell.sync(),
      appendBooksTo?.recommended.sync(),
      appendBooksTo?.received.sync(),
    ]);
    if (this.#isDisposed || this.#detachedClients.has(client)) {
      throw new Error("Snapshot sharing is unavailable");
    }
    const prepared = prepareSnapshotShare(
      source,
      "user" in audience ? { user: audienceCell } : { space: audienceCell },
      appendBooksTo,
    );
    const id = crypto.randomUUID();
    this.#snapshotShares.set(clientScopedKey(client, id), prepared.consent);
    return { id, value: prepared.value, audience: prepared.audience };
  }

  /** Consumes one preview through the dedicated trusted host transport. */
  async handleSnapshotShareCommit(
    request: SnapshotShareCommitRequest,
    client: WorkerClient = ownerClient,
  ): Promise<CellResponse> {
    const key = clientScopedKey(client, request.id);
    const consent = this.#snapshotShares.get(key);
    this.#snapshotShares.delete(key);
    if (consent === undefined) {
      throw new Error("Snapshot share confirmation is unavailable");
    }
    const event = {
      type: "click",
      provenance: hostGestureProvenance("ShareSnapshot"),
    };
    markRendererTrustedEvent(event);
    const shared = await commitSnapshotShare(consent, event);
    return { cell: createCellRef(shared) };
  }

  /**
   * Prepares a custody seal and keeps its consent in this backend while the
   * host shows the preview. The seal reads the policy reference from the cell
   * the host names, and the allowed sources from the settings cell the host
   * names, only in the actor's home space. It reads both again inside the
   * commit, so a value either cell holds that differs from the reviewed one
   * refuses the seal as stale rather than sealing what was reviewed.
   */
  async handleCustodySealPrepare(
    request: CustodySealPrepareRequest,
    client: WorkerClient = ownerClient,
  ): Promise<CustodySealPreview> {
    const unavailable = () =>
      this.#isDisposed || this.#detachedClients.has(client);
    if (unavailable()) throw new Error("Custody sealing is unavailable");
    const draft = this.#hostSelectedCell(request.draft);
    const terms = this.#hostSelectedCell(request.terms);
    const policy = this.#hostSelectedCell(request.policy);
    const settings = this.#hostSelectedCell(request.allowedSources);
    const box = request.box === undefined
      ? undefined
      : this.#hostSelectedCell(request.box);
    const prepared = await prepareCustodySeal(
      draft,
      { terms, policy, ...(box === undefined ? {} : { box }) },
      { allowedSources: settings },
    );
    if (unavailable()) throw new Error("Custody sealing is unavailable");
    const id = crypto.randomUUID();
    this.#custodySeals.set(clientScopedKey(client, id), {
      consent: prepared.consent,
    });
    return {
      id,
      actor: prepared.actor as DID,
      room: prepared.room as DID,
      readers: prepared.readers.map((reader) => ({ ...reader })),
      terms: prepared.terms,
      instance: prepared.instance,
      policy: prepared.policy,
      sources: [...prepared.sources],
      heldWith: prepared.heldWith.map((group) => [...group]),
      witnessedRelease: prepared.witnessedRelease,
      stance: prepared.stance,
    };
  }

  /**
   * Consumes one custody seal preview through the dedicated trusted host
   * transport. The trusted gesture is built here, never taken from the
   * request. The seal reads the actor's source policy again, and the
   * transaction that writes the entry verifies that read, so a policy
   * narrowed at any point before the entry commits refuses the seal. The
   * commit is aborted if its client detaches before the entry's transaction
   * is sent.
   */
  async handleCustodySealCommit(
    request: CustodySealCommitRequest,
    client: WorkerClient = ownerClient,
  ): Promise<CustodySealCommitResponse> {
    const key = clientScopedKey(client, request.id);
    const pending = this.#custodySeals.get(key);
    this.#custodySeals.delete(key);
    // Detaching a client and disposing the processor both discard pending
    // previews, so a preview found here belongs to a live client.
    if (pending === undefined) {
      throw new Error("Custody seal confirmation is unavailable");
    }
    const event = {
      type: "click",
      provenance: hostGestureProvenance(CUSTODY_SEAL_GESTURE),
    };
    markRendererTrustedEvent(event);
    // A client that detaches at any point before the entry's transaction is
    // sent aborts the commit, so nothing is sealed for a client that is gone.
    const commit = new AbortController();
    this.#custodySealCommits.set(key, commit);
    try {
      const sealed = await commitCustodySeal(pending.consent, event, {
        signal: commit.signal,
      });
      return {
        receipt: createCellRef(sealed.receipt),
        box: createCellRef(sealed.box),
        instance: sealed.instance,
      };
    } finally {
      this.#custodySealCommits.delete(key);
    }
  }

  /**
   * Watches a custody room's answer for a client: the worker follows the
   * room's cells at the addresses the host names, with its own authority,
   * publishes the answer once the seal can, and sends the client what the
   * room's instance has published, the answer decided as a host's read of it
   * is, by the host-read gate. Nothing in the request vouches for the answer.
   * A watch id the client already uses names the watch standing.
   */
  handleCustodyAnswerWatch(
    request: CustodyAnswerWatchRequest,
    client: WorkerClient = ownerClient,
  ): void {
    // A client that has detached takes its watches with it, so one it asks
    // for after detaching would be left with nothing to end it.
    if (this.#isDisposed || this.#detachedClients.has(client)) {
      throw new Error("Custody sealing is unavailable");
    }
    const key = clientScopedKey(client, request.watchId);
    if (this.#custodyAnswerWatches.has(key)) return;
    this.#custodyAnswerWatches.set(
      key,
      watchCustodyAnswerForHost(
        this.#hostReadGate,
        {
          terms: this.#hostSelectedCell(request.terms),
          policy: this.#hostSelectedCell(request.policy),
        },
        this.#hostSelectedCell(request.output),
        (state) =>
          client.post({
            type: NotificationType.CustodyAnswerUpdate,
            watchId: request.watchId,
            state,
          }),
      ),
    );
  }

  /** Ends a client's custody answer watch; one it does not hold is ignored. */
  handleCustodyAnswerUnwatch(
    request: CustodyAnswerUnwatchRequest,
    client: WorkerClient = ownerClient,
  ): void {
    const key = clientScopedKey(client, request.watchId);
    this.#custodyAnswerWatches.get(key)?.();
    this.#custodyAnswerWatches.delete(key);
  }

  /**
   * The fields a record holds, each as a link to its own cell, as the
   * host-read gate decides them. Synced first, so that the labels the list
   * is decided on are the record's.
   *
   * @throws When the record's space refused the worker access: a load it
   *   refused resolves as one that found nothing, and a record the worker
   *   could not read is not one that holds no record.
   * @throws The failure to reach the record's space when its first connection
   *   never completed a handshake, for the same reason.
   */
  async handleCellFields(
    request: CellFieldsRequest,
  ): Promise<CellFieldsResponse> {
    const cell = getCell(this.#runtime, request.cell);
    await cell.sync();
    this.#throwIfUnreadable(request.cell.space);
    return await this.#hostReadGate.fields(cell);
  }

  handleCellGetCfcLabel(
    request: CellGetCfcLabelRequest,
  ): CfcLabelViewResponse {
    // Label reads must use the runtime's stored cell identity. The request
    // schema is client-supplied view context, not trusted label provenance.
    const { schema: _schema, keyedFrom: _keyedFrom, ...cellRef } = request.cell;
    const cell = getCell(this.#runtime, cellRef);
    // This reads the label with `cfcLabelViewForResolvedCell()`, which reads
    // what the store holds now, following a link the path crosses part way
    // through to the document that holds the value, and does not sync the
    // cell or any document along its path. When the store holds no
    // label metadata for the cell, `cfcLabel` in the response is `undefined`.
    // That covers a document the store has not loaded as well as a cell with
    // no label. Keeping the cell current is the caller's job. A caller that
    // needs the label as it changes subscribes with `includeCfcLabel`, and
    // each update then carries the label as read for that update. We redact
    // `Caveat.source` from the label for display.
    const totalStart = performance.now();
    const cfcLabel = cfcLabelViewForResolvedCell(cell, {
      kickCrossSpaceTargets: false,
    });
    const response = {
      cfcLabel: cfcLabel === undefined
        ? undefined
        : redactCaveatSourcesForDisplay(cfcLabel),
    };
    cfcLabelLogger.time(totalStart, "total");
    return response;
  }

  async handleSqliteQuery(
    request: SqliteQueryRequest,
  ): Promise<SqliteQueryResponse> {
    const cell = getCell(this.#runtime, request.cell);
    const db = await this.#pullSqliteDbRef(cell);
    // A direct IPC query has no runner result cell on which to persist the
    // label derived from result-column provenance. Refuse that database shape
    // instead of returning rows with their CFC labels silently stripped.
    if (dbNeedsColumnProvenance(db.tables)) {
      throw new Error(
        "Direct SQLite bridge queries are unavailable for CFC-labeled " +
          "tables; query them inside a pattern so result labels propagate.",
      );
    }
    const provider = this.#runtime.storageManager.open(request.cell.space);
    if (!provider.sqliteQuery) {
      throw new Error(
        "sqlite: storage provider does not support queries " +
          "(sqliteQuery unavailable)",
      );
    }
    const params = request.params === undefined
      ? undefined
      : encodeSqliteParams(
        request.sql,
        sqliteParamsForRuntime(this.#runtime, request.params),
      );
    const result = await provider.sqliteQuery(db, request.sql, params);
    return {
      rows: result.rows.map((row) =>
        Object.fromEntries(
          Object.entries(row).map(([key, value]) => [
            key,
            sqliteValueForClient(value),
          ]),
        )
      ),
    };
  }

  async handleSqliteExec(request: SqliteExecRequest): Promise<void> {
    const source = getCell(this.#runtime, request.cell);
    const db = await this.#pullSqliteDbRef(source);
    const result = await this.#runtime.editWithRetry((tx) => {
      markDurableReadTx(tx);
      const params = request.params === undefined
        ? undefined
        : sqliteParamsForRuntime(this.#runtime, request.params, tx);
      const cell = getCell(this.#runtime, request.cell).withTx(
        tx,
      ) as unknown as Cell<unknown> & {
        exec(
          sql: string,
          params?: ReadonlyArray<unknown> | Record<string, unknown>,
        ): void;
      };
      if (cell.getRaw({ lastNode: "value" }) === undefined) {
        cell.asSchema<SqliteDbRef>({
          type: "object",
          additionalProperties: true,
        }).set(db);
      }
      cell.exec(request.sql, params);
    });
    if (result.error) throw new Error(result.error.message);
  }

  async #pullSqliteDbRef(cell: Cell<unknown>): Promise<SqliteDbRef> {
    await cell.pull();
    const raw = cell.getRaw({ lastNode: "value" });
    if (
      raw === undefined ||
      (isPlainObject(raw) && Object.keys(raw).length === 0)
    ) {
      // A resolved scoped target can be demanded while its lazy factory write
      // is still committing. Its object schema presents that missing value as
      // an empty object rather than `undefined`. Pull waits for reactive work,
      // but deliberately not for in-flight commits; sync before that commit can
      // confirm the target absent and leave this request holding an empty
      // replica. Cross the commit-aware barrier before loading only that first
      // missing value. Non-empty malformed handles still fail immediately in
      // readSqliteDbRef instead of being mistaken for a pending factory.
      await this.#runtime.scheduler.idleWithPendingCommits();
      await cell.sync();
    }
    return this.#readSqliteDbRef(cell);
  }

  #readSqliteDbRef(cell: Cell<unknown>): SqliteDbRef {
    const raw = cell.getRaw({ lastNode: "value" }) as
      | {
        id?: unknown;
        tables?: unknown;
        scope?: unknown;
        owner?: unknown;
      }
      | undefined;
    if (!raw || typeof raw.id !== "string") {
      throw new TypeError(
        "SQLite operations require a valid SqliteDb cell handle.",
      );
    }
    if (
      raw.scope !== undefined && raw.scope !== "space" &&
      raw.scope !== "user" && raw.scope !== "session"
    ) {
      throw new TypeError(
        `Invalid SQLite database scope: ${String(raw.scope)}`,
      );
    }
    if (raw.owner !== undefined && typeof raw.owner !== "string") {
      throw new TypeError("Invalid SQLite database owner.");
    }
    const materialized = cell.asSchema<{
      tables?: FabricValue;
    }>({ type: "object", additionalProperties: true }).get();
    const tables = materialized?.tables !== undefined
      ? cloneIfNecessary(materialized.tables, {
        frozen: false,
      }) as SqliteDbRef["tables"]
      : raw.tables as SqliteDbRef["tables"];
    return {
      id: raw.id,
      ...(tables !== undefined && { tables }),
      ...((raw.scope === "space" || raw.scope === "user" ||
        raw.scope === "session") && { scope: raw.scope }),
      ...(typeof raw.owner === "string" && { owner: raw.owner }),
    };
  }

  handleGetCell(request: GetCellRequest): CellResponse {
    const cell = this.#runtime.getCell(
      request.space,
      request.cause,
      request.schema,
    );

    return {
      cell: createCellRef(cell, request.schema),
    };
  }

  handleGetHomeSpaceCell(_request: GetHomeSpaceCellRequest): CellResponse {
    const homeSpaceCell = this.#runtime.getHomeSpaceCell();
    return {
      cell: createCellRef(homeSpaceCell),
    };
  }

  /**
   * Ensure the home space's default pattern is running and return a CellRef to it.
   * This is needed for favorites operations which require the pattern to be active.
   * Creates the home pattern if it doesn't exist yet, unless the request is
   * `existingOnly`: then a Home whose root records no pattern it runs, as one
   * still being created does not, is left alone, and the response holds no
   * cell. Either way, bringing Home up starts the worker's housekeeping over
   * it, as `#startHomeHousekeeping()` says.
   *
   * @throws The error Home's memory session ended with, as when its first
   *   handshake failed on every attempt the client may make.
   */
  async handleEnsureHomePatternRunning(
    request: EnsureHomePatternRunningRequest,
  ): Promise<HomePatternResponse> {
    const homeSpaceCell = this.#runtime.getHomeSpaceCell();
    await homeSpaceCell.sync();
    // A Home whose session failed reads as absent, which would be taken for
    // no Home, or for one to create.
    const sessionFailure = this.#runtime.storageManager.spaceSessionError?.(
      this.#runtime.userIdentityDID,
    );
    if (sessionFailure !== undefined) throw sessionFailure;
    if (request.existingOnly && !(await this.#homeExists())) return {};

    // Always the PiecesController path: ensureDefaultPattern() follows the
    // root's origin and carries the cold-start setup repair that heals an aged
    // home root. Starting the pattern directly here would skip both, and
    // nothing else heals the root — so no fast path belongs in front of the
    // controller.
    const homePattern = await this.#ensureHomePattern();
    return { cell: createCellRef(homePattern) };
  }

  /**
   * Stores the profile `request` suggests for this runtime's user, as
   * `offerProfileSuggestion()` in the runner does.
   *
   * @throws When the name is not a string, or a picture is given that is not
   *   bytes.
   */
  async handleOfferProfileSuggestion(
    request: OfferProfileSuggestionRequest,
  ): Promise<void> {
    if (typeof request.name !== "string") {
      throw new Error("offerProfileSuggestion requires a name");
    }
    if (
      request.picture !== undefined && !(request.picture instanceof FabricBytes)
    ) {
      throw new Error("offerProfileSuggestion requires a picture as bytes");
    }
    await offerProfileSuggestion(this.#runtime, {
      name: request.name,
      ...(request.picture === undefined ? {} : { picture: request.picture }),
    });
  }

  /**
   * Joins the user to the space `request` names, a space they visit, as
   * `PiecesController.joinVisitedRoom()` says: Home lists a social space its
   * catalog holds no entry for, the user is listed on the roster of one it
   * holds an entry for where none of their profiles is, and the user's chat
   * manager is told of the room the space declares. Returns what came of it. A user with no Home
   * gets nothing done and no decision: Home is never created for it, and an
   * existing Home is brought up as any other bring-up does.
   */
  async handleJoinVisitedRoom(
    request: JoinVisitedRoomRequest,
  ): Promise<JoinVisitedRoomResponse> {
    if (!(await this.#homeExists())) return {};
    await this.#ensureHomePattern();
    return await this.#homeController().joinVisitedRoom(request.space);
  }

  /**
   * Ensures the user's Home pattern is running and returns its result cell,
   * once the worker's housekeeping over Home has adopted the Home space
   * list's name-only entries, as `#startHomeHousekeeping()` says.
   */
  async #ensureHomePattern(): Promise<Cell<unknown>> {
    const homeCC = this.#homeController();
    await homeCC.synced();
    const home = (await homeCC.ensureDefaultPattern()).getCell();
    await this.#startHomeHousekeeping(homeCC);
    return home;
  }

  /**
   * Helper for bringing up the user's Home pattern, which the first time in
   * this worker adopts the Home space list's name-only entries (see
   * `PiecesController.adoptLegacySpaces`), and then starts Home's ensure of
   * the user's private inbox (see `PiecesController.ensurePrivateInbox`), the
   * repair that makes each of the user's profiles its space's root (see
   * `PiecesController.repairProfileRoots`), the share intake over Home's
   * inboxes (see `PiecesController.startShareIntake`), and the chat
   * manager's adoption of the rooms Home's catalog lists with no membership
   * (see `PiecesController.adoptCatalogRooms`) without waiting for any of
   * them. Once all of that and the scheduler have settled, as
   * `handleIdle()` waits for them, it asks the runtime to release the
   * documents nothing reads (`Runtime.releaseUnreadDocuments()`). A later
   * bring-up shares the run already made, and repeats only a step that
   * failed. `homeCC` is a controller over the identity's Home space.
   *
   * Resolves once the adoption has settled, and never rejects.
   */
  async #startHomeHousekeeping(homeCC: PiecesController): Promise<void> {
    // Adoption is housekeeping over the Home pattern the user already has; a
    // failure is reported and tried again at the next bring-up of Home, and
    // never keeps Home from opening.
    this.#legacySpacesAdopted ??= homeCC.adoptLegacySpaces().catch((error) => {
      this.#legacySpacesAdopted = undefined;
      console.warn("[RuntimeProcessor] Adopting legacy Home spaces:", error);
    });
    await this.#legacySpacesAdopted;
    // The ensure reads every profile's pointer and loads inbox documents in
    // other spaces, so Home opens without waiting for it. A failure is
    // reported unless the processor has been disposed, as `dispose()` says,
    // and the next bring-up of Home in this worker starts it again.
    this.#privateInboxEnsured ??= homeCC.ensurePrivateInbox(
      this.#disposal.signal,
    ).catch(
      (error) => {
        this.#privateInboxEnsured = undefined;
        if (this.#isDisposed) return;
        console.warn("[RuntimeProcessor] Ensuring the private inbox:", error);
      },
    );
    // The repair reads each listed profile's space and writes the space cell
    // of one whose profile is not its root, so Home opens without waiting for
    // it. A failure is reported unless the processor has been disposed, and
    // the next bring-up of Home in this worker starts it again.
    this.#profileRootsRepaired ??= homeCC.repairProfileRoots(
      this.#disposal.signal,
    ).catch((error) => {
      this.#profileRootsRepaired = undefined;
      if (this.#isDisposed) return;
      console.warn("[RuntimeProcessor] Repairing profile roots:", error);
    });
    // The intake follows Home's inboxes until disposal aborts its signal. A
    // failure to start it is reported unless the processor has been disposed,
    // and the next bring-up of Home in this worker starts it again.
    this.#shareIntake ??= homeCC.startShareIntake(this.#disposal.signal).catch(
      (error) => {
        this.#shareIntake = undefined;
        if (!this.#isDisposed) {
          console.warn("[RuntimeProcessor] Starting the share intake:", error);
        }
        return undefined;
      },
    );
    // The adoption reads the rooms it adopts, a few at a time, releasing what
    // it read after each few, and reads no room once every room the catalog
    // lists has a membership. A failure is reported unless the processor has
    // been disposed, and the next bring-up of Home in this worker starts it
    // again.
    this.#catalogRoomsAdopted ??= homeCC.adoptCatalogRooms(
      this.#disposal.signal,
    ).catch((error) => {
      this.#catalogRoomsAdopted = undefined;
      if (this.#isDisposed) return;
      console.warn("[RuntimeProcessor] Adopting the catalog's rooms:", error);
    });
    // Home's pieces load what they read as they resume, and what its stored
    // result links to arrives with it, much of which nothing goes on to read.
    // Its housekeeping goes on loading after the bring-up has answered, so
    // the pass waits for that too.
    this.#homeBringUpReleased ??= this.handleIdle()
      .then(() => this.#runtime.releaseUnreadDocuments())
      .catch((error) => {
        if (this.#isDisposed) return;
        console.warn(
          "[RuntimeProcessor] Releasing what Home's bring-up loaded:",
          error,
        );
      });
  }

  /**
   * Whether the user's Home exists: its space links a root, and that root
   * records the pattern it runs. A root another writer is still creating can
   * be linked before it records its pattern, and starting it then fails, so
   * it does not count.
   */
  async #homeExists(): Promise<boolean> {
    const root = await this.#homeController().getDefaultPattern(false);
    return root !== undefined && getPatternIdentityRef(root) !== undefined;
  }

  /** A controller over the user's Home space. */
  #homeController(): PiecesController {
    const homeSession: Session = {
      as: this.#identity,
      space: this.#runtime.userIdentityDID,
    };
    return new PiecesController(homeSession, this.#runtime);
  }

  /**
   * Records in the user's Home that `space` is deleted, as the runtime that
   * hears of a deletion does: in its catalog (`docs/features/shared-space-catalog.md`,
   * "Deleted spaces"), and among its retired profiles where the space is a
   * profile's (`docs/common/conventions/HOME_SPACE.md`), without creating a
   * Home the user has none of. Home's handlers ask the server themselves
   * before they write, and a mark that loses
   * the race to another runtime's is an expected conflict, so nothing here
   * waits for the handling; `handleIdle()` waits for the send, and for the
   * handling as for any scheduler work. A failure to send is reported and not
   * retried: the storage manager gives one notice per space for its deletion,
   * so the mark is sent again only by a later worker, or once the space's
   * access record is reset and the deleted refusal met again.
   */
  #markDeletedSpace(space: MemorySpace): void {
    const mark: Promise<void> = this.#homeController().markDeletedSpace(space)
      .then(() => {}, (error) => {
        if (this.#isDisposed) return;
        console.warn(
          `[RuntimeProcessor] Marking the deleted space ${space} in Home:`,
          error,
        );
      })
      .finally(() => this.#deletionMarks.delete(mark));
    this.#deletionMarks.add(mark);
  }

  async handleIdle(): Promise<void> {
    // The client reads "idle" as a safe point to navigate or reload, so it
    // must include durability of just-issued writes: idleWithPendingCommits()
    // waits for reactive quiescence and for every in-flight commit together
    // (see Scheduler.idleWithPendingCommits; the pending set is sourced from
    // the storage manager, covering event handlers, direct cell IPC writes,
    // and reactive write-backs alike). Internal callers that only need
    // reactive quiescence use runtime.idle() and are unaffected.
    //
    // It also takes in the housekeeping a bring-up of Home has started, which
    // goes on loading and sending to Home after the bring-up has answered,
    // and the marks of deleted spaces on their way to Home's catalog. That
    // work issues scheduler work, and scheduler work can hand the share
    // intake more to take up, so the two are awaited until both hold at once.
    //
    // A send still loading the documents its target is reached through has
    // not reached the scheduler yet, so the sends are awaited first.
    for (;;) {
      await this.#loadingSends;
      const intake = await this.#homeHousekeepingIdle();
      await this.#runtime.scheduler.idleWithPendingCommits();
      if (
        this.#loadingSends === undefined &&
        (intake === undefined || intake.isIdle()) &&
        this.#deletionMarks.size === 0 &&
        this.#runtime.scheduler.isIdleWithPendingCommits()
      ) {
        return;
      }
    }
  }

  /**
   * Helper for `handleIdle()`, which waits for the housekeeping over Home that
   * `#startHomeHousekeeping()` has started in this worker: the adoption of the
   * Home space list's name-only entries, the private inbox ensure, the profile
   * root repair, the adoption of the catalog's rooms, the start of the share
   * intake, and the intake taking up every change it has been told of, and
   * for the marks of deleted spaces on their way to Home's catalog. Returns the
   * intake, when one is running. Never rejects: each step is held as a promise
   * that does not, and a failure of the intake's own wait is reported rather
   * than passed on.
   */
  async #homeHousekeepingIdle(): Promise<ShareIntake | undefined> {
    await this.#legacySpacesAdopted;
    await this.#privateInboxEnsured;
    await this.#profileRootsRepaired;
    await this.#catalogRoomsAdopted;
    await Promise.all(this.#deletionMarks);
    const intake = await this.#shareIntake;
    await intake?.idle().catch((error) => {
      console.warn("[RuntimeProcessor] Waiting for the share intake:", error);
    });
    return intake;
  }

  async handleListEventAttention(
    request: ListEventAttentionRequest,
  ): Promise<EventAttentionListResponse> {
    const provider = this.#runtime.storageManager.open(request.space);
    const indexSync = await provider.sync(
      SERVER_EXECUTION_ATTENTION_DOC_ID as never,
      undefined,
      "space",
    );
    // Nothing can still need attention in a space nothing can act in.
    if (this.#spaceDeletion(request.space) !== undefined) {
      return { notices: [] };
    }
    if (indexSync.error !== undefined) {
      throw new Error(indexSync.error.message, { cause: indexSync.error });
    }
    if (provider.replica === undefined) {
      throw new Error("storage provider does not expose an attention replica");
    }
    const index = provider.replica.getDocument(
      SERVER_EXECUTION_ATTENTION_DOC_ID as never,
      "space",
    )?.value as EventAttentionIndexValue | undefined;
    const notices: EventAttentionListResponse["notices"] = [];
    const summariesBySidecar = new Map<string, UnresolvedEventAttention[]>();
    for (const sidecarSummaries of Object.values(index?.entries ?? {})) {
      for (const summary of Object.values(sidecarSummaries)) {
        const summaries = summariesBySidecar.get(summary.sidecarId) ?? [];
        summaries.push(summary);
        summariesBySidecar.set(summary.sidecarId, summaries);
      }
    }
    for (const [sidecarId, summaries] of summariesBySidecar) {
      const sidecarSync = await provider.sync(
        sidecarId as never,
        undefined,
        "space",
      );
      if (sidecarSync.error !== undefined) {
        throw new Error(sidecarSync.error.message, {
          cause: sidecarSync.error,
        });
      }
      const sidecar = provider.replica.getDocument(
        sidecarId as never,
        "space",
      )?.value as StreamEventsDocValue | undefined;
      const entries = new Map(
        sidecar?.entries?.map((entry) =>
          [eventAttentionEntryKey(entry.eventId, entry.seq), entry] as const
        ),
      );
      for (const summary of summaries) {
        const entry = entries.get(
          eventAttentionEntryKey(summary.eventId, summary.seq),
        );
        const actingUser = entry?.firedAt?.user;
        if (
          entry?.status !== "needs-attention" ||
          entry.attention === undefined ||
          entry.resolution !== undefined ||
          (actingUser !== undefined && actingUser !== this.#identity.did())
        ) continue;
        notices.push({
          space: request.space,
          eventId: entry.eventId,
          seq: summary.seq,
          sidecarId,
          retryable: actingUser !== undefined,
          reason: entry.reason ?? "Event delivery needs attention",
          attention: entry.attention,
        });
      }
    }
    return { notices };
  }

  async handleResolveEventAttention(
    request: ResolveEventAttentionRequest,
  ): Promise<EventAttentionResolveResponse> {
    const resolve = this.#runtime.storageManager.resolveEventAttention;
    if (resolve === undefined) {
      throw new Error("storage manager does not support event attention");
    }
    const result = await resolve.call(
      this.#runtime.storageManager,
      request.space,
      request.eventId,
      request.seq,
      request.sidecarId,
      request.action,
    );
    return { resolution: result.resolution };
  }

  /**
   * Awaits in-flight compile-cache write-backs, so a subsequent load reads the
   * freshly-written entry instead of recompiling. This is persistence
   * durability, distinct from `handleIdle()`'s reactive quiescence.
   */
  async handleFlushCompileCacheWrites(): Promise<void> {
    await this.#runtime.patternManager.flushCompileCacheWrites();
  }

  async handlePieceCreate(
    request: PieceCreateRequest,
  ): Promise<PieceResponse> {
    const cc = this.#getSpaceCtx(request.space);
    let program: Program | undefined;
    if ("url" in request.source && request.source.url) {
      const sourceUrl = new URL(request.source.url);
      if (sourceUrl.protocol !== "http:" && sourceUrl.protocol !== "https:") {
        throw new Error("Piece source URL must use HTTP or HTTPS.");
      }
      // The URL is a place to read a program from once, not an origin. A piece
      // follows what this deployment serves and what the fabric holds, so an
      // arbitrary endpoint names nothing the lifecycle can resolve later, and
      // recording one would leave the piece carrying an origin nothing follows.
      // The piece is created detached, and its owner can name an origin after.
      program = await cc.runtime.harness.resolve(
        new HttpProgramResolver(sourceUrl),
      );
    } else if ("program" in request.source) {
      program = request.source.program;
    } else {
      throw new Error("Invalid source.");
    }

    // Checked rather than cast. The wire carries a `FabricValue`; a piece's
    // input is narrower, being a record of named inputs, which is the question
    // `isPlainObject()` asks.
    const argument = request.argument;
    if ((argument !== undefined) && !isPlainObject(argument)) {
      // The rejected value is named rather than its `typeof`, which calls both
      // an array and `null` an `object` and so says nothing about either. It
      // is bounded because the argument is a caller's data.
      throw new Error(
        debugStr`A piece's argument must be a record, not: $quote,long${argument}`,
      );
    }

    const piece = await cc.create<NameSchema>(program, {
      input: argument,
      start: request.run ?? true,
    }, request.cause);
    return {
      piece: createPieceRef(piece.getCell()),
    };
  }

  /**
   * Handles a `GetSpaceRootPatternRequest`. Returns no piece for a space with
   * no root unless the request opens it (`start` true) and this runtime's
   * identity owns the space, in which case the root is created. A read never
   * writes, and a principal other than the owner never puts a root in
   * someone else's space. Opening the root of this runtime's identity's own
   * Home also starts the worker's housekeeping over Home, as
   * `handleEnsureHomePatternRunning()` does: the adoption of legacy space
   * entries, the private inbox ensure, the profile root repair and the share
   * intake, each once per worker. It returns without waiting for any of them.
   *
   * @throws The server's refusal when this runtime's identity may not read
   *   the space, whether or not a root is still held from before.
   * @throws {SpaceNotFoundError} When the request opens a DID that no space
   *   answers to, other than this runtime's identity's own Home.
   * @throws The failure to reach the space when its first connection never
   *   completed a handshake, before anything decides the space has no root.
   */
  async handleGetSpaceRootPattern(
    request: PatternGetSpaceRoot,
  ): Promise<SpaceRootPatternResponse> {
    // A root a runtime read before the deletion is still in its replica, and
    // nothing is to be reconciled or started against it.
    const deletion = this.#spaceDeletion(request.space);
    if (deletion !== undefined) throw deletion;
    const cc = this.#getSpaceCtx(request.space);
    if (request.start === false) {
      // The caller reads the root's exports rather than rendering it, so
      // resolving what is stored answers it — reconciled, so what it reads
      // is still healed against the root's origin.
      const stored = await cc.getDefaultPattern({
        reconcile: true,
        start: false,
      });
      // Checked whatever the lookup found, since a root this runtime read
      // before losing the space is still in its replica.
      this.#throwIfUnreadable(request.space);
      return stored ? { piece: createPieceRef(stored) } : {};
    }
    const existing = await cc.getDefaultPattern(false);
    this.#throwIfUnreadable(request.space);
    if (existing === undefined && !(await this.#ownsSpace(request.space))) {
      // No owner means either a space someone else owns, which has nothing in
      // it yet, or no space at all, which opening does not create.
      if (!(await this.#runtime.spaceExists(request.space))) {
        throw new SpaceNotFoundError(request.space);
      }
      return {};
    }
    const piece = await cc.ensureDefaultPattern();
    if (request.space === this.#runtime.userIdentityDID) {
      // Starting Home's root brings Home up, so it starts the worker's
      // housekeeping over Home as any other bring-up does, and the root is
      // returned without waiting for any of it.
      void this.#startHomeHousekeeping(cc);
    }
    return {
      piece: createPieceRef(piece.getCell()),
    };
  }

  /**
   * Whether this runtime's identity owns `space`: the space is its Home, or
   * the space's access list makes it an `OWNER`. A Home is its user's
   * whatever its access list holds, since the Home's DID is the identity
   * itself: its list is written when the Home is first mounted, and a Home
   * populated before access lists existed has none. Only the identity's own
   * runtime asks with that DID, so the shortcut creates a root in no one
   * else's space.
   */
  async #ownsSpace(space: DID): Promise<boolean> {
    const principal = this.#runtime.userIdentityDID;
    if (space === principal) return true;
    const acl = await new ACLManager(this.#runtime, space).get();
    return acl !== null && spaceReaderRole(acl, principal) === "owner";
  }

  /**
   * Throws the server's refusal of `space`, or of this runtime's session
   * there, if it refused either, and the failure to reach the space if its
   * first connection never completed a handshake. A refused read finds
   * nothing, and so does a read of a space never reached, so a caller that
   * would report what it found asks this first. A space never reached would
   * otherwise read as one with no root, which an owner goes on to create.
   */
  #throwIfUnreadable(space: MemorySpace): void {
    const failure = spaceReadFailure(this.#runtime, space);
    if (failure !== undefined) throw failure;
  }

  /**
   * Returns `answer`, built from reads of `spaces`, once each of them is still
   * readable, and throws as {@link #throwIfUnreadable} does otherwise. A
   * refusal can be recorded while any read that built the answer waits, so a
   * handler that checks a space before reading asks this again before it
   * answers.
   */
  #answerIfReadable<T>(answer: T, ...spaces: MemorySpace[]): T {
    for (const space of spaces) this.#throwIfUnreadable(space);
    return answer;
  }

  /**
   * Returns the server's refusal of `space` when the refusal says the space is
   * deleted, and `undefined` when it does not. A read of a deleted space ends
   * with no data rather than failing, so a caller that would report what it
   * found, or that nothing is there, asks this first.
   */
  #spaceDeletion(space: MemorySpace): Error | undefined {
    const refusal = this.#runtime.storageManager?.spaceAccessError?.(space);
    return isDeletedSpaceError(refusal) ? refusal : undefined;
  }

  /**
   * Handles a `PieceGetRequest`. The answer is an address — a cell carrying
   * the schema it is read under — so what this loads is what deciding the
   * address takes: the requested document, and behind a redirect the document
   * the redirect lands in, whose metadata says whether it is a piece and what
   * result schema a cell inside it takes. A requested document carrying a
   * pattern pointer is the piece itself, and its redirect is not followed. Serving a slug document, the server
   * resolves the redirect through the links on its path, which is the floor
   * for an address a redirect answers. Nothing here reads the target's value,
   * so whatever that value reaches stays cold until a caller subscribes to
   * the cell it was handed.
   *
   * Resolves a redirect here rather than through the runner's slug
   * resolution, which `handleSlugResolve()` uses. Do not copy the bare
   * `parseLink()` below into a new caller: a slug cell can be written by a
   * foreign client over the memory protocol, and `parseSlugRedirect()` in
   * `runtime/runner/src/slug-resolution.ts` exists to fold the `TypeError` a
   * sigil-shaped payload with broken internals throws into a typed refusal.
   * These are one walk with two implementations, and this is the copy to
   * retire.
   *
   * @throws The server's refusal when this runtime's identity may not read
   *   the piece's space, or the space a redirect lands in, deleted or not: a
   *   load it refused resolves as one that found nothing, and a piece held
   *   from before the refusal is no piece anyone here can open.
   * @throws The failure to reach either space when its first connection
   *   never completed a handshake, for the same reason.
   */
  async handlePieceGet(
    request: PieceGetRequest,
  ): Promise<PieceResponse> {
    const response = await this.#pieceGet(request);
    return this.#answerIfReadable(
      response,
      request.space,
      response.piece.cell.space,
    );
  }

  /**
   * Helper for {@link handlePieceGet}, which decides the address. It checks
   * each space as soon as it has read from it, so that nothing is started
   * in a space that refused this runtime.
   */
  async #pieceGet(
    request: PieceGetRequest,
  ): Promise<PieceResponse> {
    // TODO(danfuzz): Refuse a cell that is not a piece cell in the surviving
    // walk, once `parseSlugRedirect()` is the one copy.
    const cc = this.#getSpaceCtx(request.space);
    // Probed in the scope the request names, because the id alone names a
    // different document in every other scope: reading the default one would
    // ask whether some unrelated document is a redirect.
    const requestedCell = this.#runtime.getCellFromEntityId(
      cc.getSpace(),
      entityIdFrom(request.pieceId),
      [],
      undefined,
      undefined,
      request.scope,
    );
    // Schema-less, so the selector rejects the value's subtree: the document
    // arrives, plus what the server resolves at the address itself when the
    // value stored there is a link.
    await requestedCell.sync();
    this.#throwIfUnreadable(request.space);
    // A piece's root is the piece, even when its value is a redirect, as it is
    // for a pattern that returns a sub-pattern's result whole. Only a
    // document that is no piece names one.
    const redirect = isPieceRoot(this.#runtime, requestedCell)
      ? undefined
      : parseLink(
        requestedCell.getRaw(),
        requestedCell.getAsNormalizedFullLink(),
      );
    if (redirect?.overwrite === "redirect") {
      const target = this.#runtime.getCellFromLink({
        ...redirect,
        space: redirect.space ?? cc.getSpace(),
        scope: redirect.scope ?? "space",
      });
      const targetLink = target.getAsNormalizedFullLink();
      // The document the redirect lands in, at its root. Whether it is a
      // piece, and the result schema a cell inside it takes, are its
      // metadata. Synced at the root rather than at the redirect's path, so
      // the watch this leaves behind covers the document alone rather than
      // every link the server resolves along that path.
      const landing = targetLink.path.length === 0
        ? target
        : this.#runtime.getCellFromLink({
          id: targetLink.id,
          space: targetLink.space,
          scope: targetLink.scope,
          path: [],
        });
      await landing.sync();
      this.#throwIfUnreadable(targetLink.space);
      const hasPattern = getPatternIdentityRef(landing) !== undefined;
      const viewScoped = this.#runtime.viewScopedReplicationRequested &&
        await this.#runtime.viewReplication.enable(target.space);
      if (viewScoped && (!hasPattern || targetLink.path.length > 0)) {
        const pieceCell = target.asSchema(viewPieceSchema);
        await pieceCell.pull();
        return { piece: createPieceRef(pieceCell) };
      }
      if (!hasPattern) return { piece: createPieceRef(target) };
      if (targetLink.path.length > 0) {
        // The schema a cell inside a piece is read under: what the links
        // along its path carry, as `getPieceCell()` resolves a piece cell
        // reached with a path; else what the redirect itself carries; else
        // the piece's result schema at that path. Reached through the
        // landing document, whose sync it shares, so that nothing here
        // starts a watch at the path.
        const inside = landing.key(...targetLink.path);
        const linked = inside.asSchemaFromLinks();
        if (linked.getAsNormalizedFullLink().schema !== undefined) {
          return { piece: createPieceRef(linked) };
        }
        if (targetLink.schema !== undefined) {
          return { piece: createPieceRef(inside.asSchema(targetLink.schema)) };
        }
        const resultSchema = landing.getMetaRaw("schema") as
          | JSONSchema
          | undefined;
        const cell = resultSchema === undefined ? inside : inside.asSchema(
          ContextualFlowControl.schemaAtPath(resultSchema, targetLink.path),
        );
        return { piece: createPieceRef(cell) };
      }
      const cell = await cc.getPieceCell(landing, request.runIt ?? false);
      return { piece: createPieceRef(cell) };
    }

    const cell = await cc.getPieceCell(
      request.pieceId,
      request.runIt ?? false,
      undefined,
      request.scope,
    );

    return {
      piece: createPieceRef(cell),
    };
  }

  async handlePieceGetSlug(
    request: PieceGetSlugRequest,
  ): Promise<SlugResponse> {
    const pieces = this.#getSpaceCtx(request.space);
    const cell = this.#runtime.getCellFromEntityId(
      pieces.getSpace(),
      entityIdFrom(request.pieceId),
      [],
      undefined,
      undefined,
      request.scope,
    );
    await cell.sync();
    const slug = cell.getMetaRaw("slug");
    return { slug: typeof slug === "string" ? slug : undefined };
  }

  /**
   * Where a slug reference lands, unstarted: the piece it reached, and the
   * segments the walk did not spend. Starting and caching stay with
   * {@link handlePieceGet}, which a caller reaches through this piece's id.
   *
   * A reference naming no member asks a different question of the same slug —
   * which piece is this name inside — because a page URL names a piece to
   * render and a collection is a cell within one. {@link
   * resolveSlugTargetInPiece} answers exactly that, so `/<space>/top` opens
   * the piece holding the collection; the path from that piece's root down to
   * the collection is no part of a page address and is dropped here.
   *
   * A reference naming a member spends that member only where the slug names
   * a collection. A slug naming a piece at its root spends nothing, and the
   * member comes back in `pathAfter` for the caller to reckon with, rather
   * than being dropped into a page whose address still carries it.
   *
   * Fails as the runner's resolution fails — `missing-member` for a member
   * the collection does not hold, naming both, and `not-piece` for a target
   * that is neither a piece nor a member of one.
   *
   * @throws The server's refusal when this runtime's identity may not read
   *   the space, deleted or not, rather than any answer about the name:
   *   nothing can be read from the space, which says nothing about the name.
   * @throws The failure to reach the space when its first connection never
   *   completed a handshake, for the same reason.
   */
  async handleSlugResolve(
    request: SlugResolveRequest,
  ): Promise<SlugReferenceResponse> {
    const cc = this.#getSpaceCtx(request.space);
    const space = cc.getSpace();
    // A slug a runtime read before the refusal is still in its replica, and
    // names nothing this runtime can open.
    this.#throwIfUnreadable(space);
    let landed: { piece: Cell<unknown>; pathAfter: string[] };
    try {
      landed = request.member === undefined
        ? {
          piece: (await resolveSlugTargetInPiece(
            this.#runtime,
            space,
            request.slug,
          )).piece,
          pathAfter: [],
        }
        : await resolveSlugReference(
          this.#runtime,
          space,
          request.slug,
          [request.member],
        );
    } catch (error) {
      // A reference reaching nothing is what the caller asked about, so it
      // comes back as an answer. Everything else — a transport fault, a
      // document that will not decode — stays an error, which is the only
      // way a caller can tell "this name is not bound" from "ask again". A
      // space that refuses this runtime, or was never reached, binds no name
      // only because nothing can be read from it, which says nothing about
      // the name.
      this.#throwIfUnreadable(space);
      if (error instanceof SlugResolutionError) {
        return {
          refusal: { code: error.code ?? "unresolved", message: error.message },
        };
      }
      throw error;
    }
    return this.#answerIfReadable(
      { piece: createPieceRef(landed.piece), pathAfter: landed.pathAfter },
      space,
    );
  }

  async handlePieceRemove(
    request: PieceRemoveRequest,
  ): Promise<BooleanResponse> {
    const cc = this.#getSpaceCtx(request.space);
    return { value: await cc.remove(request.pieceId, request.scope) };
  }

  async handlePieceStart(
    request: PieceStartRequest,
  ): Promise<BooleanResponse> {
    const cc = this.#getSpaceCtx(request.space);
    await cc.startPiece(request.pieceId, request.scope);
    // A missing piece throws in `startPiece()`, so `true` here means the
    // piece started.
    // TODO(danfuzz): Report whether it was already running, once
    // `startPiece()` says so.
    return { value: true };
  }

  async handlePieceStop(
    request: PieceStopRequest,
  ): Promise<BooleanResponse> {
    const cc = this.#getSpaceCtx(request.space);
    await cc.stopPiece(request.pieceId, request.scope);
    this.#releaseIdleSpaceContexts();
    // A missing piece throws in `stopPiece()`, so `true` here means the
    // piece is stopped, whether or not it was running.
    // TODO(danfuzz): Report whether it was running, once `stopPiece()`
    // says so.
    return { value: true };
  }

  async handlePieceGetAll(request: PieceGetAllRequest): Promise<CellResponse> {
    const pieces = this.#getSpaceCtx(request.space);
    const piecesCell = await pieces.getPieceRegistry();
    return {
      cell: createCellRef(piecesCell),
    };
  }

  async handlePieceSynced(request: PieceSyncedRequest): Promise<void> {
    const pieces = this.#getSpaceCtx(request.space);
    await pieces.synced();
  }

  async handlePieceGetSource(
    request: PieceGetSourceRequest,
  ): Promise<PieceSourceResponse> {
    const pieces = this.#getSpaceCtx(request.space);
    // The reader syncs the piece itself, as its first step.
    const cell = this.#runtime.getCellFromEntityId(
      pieces.getSpace(),
      entityIdFrom(request.pieceId),
      [],
      undefined,
      undefined,
      request.scope,
    );
    const state = await readPieceSourceState(this.#runtime, cell);
    return { source: { ...state, space: state.space as DID } };
  }

  async handlePieceGetSourceRevision(
    request: PieceGetSourceRevisionRequest,
  ): Promise<PieceSourceRevisionResponse> {
    const pieces = this.#getSpaceCtx(request.space);
    const cell = this.#runtime.getCellFromEntityId(
      pieces.getSpace(),
      entityIdFrom(request.pieceId),
      [],
      undefined,
      undefined,
      request.scope,
    );
    return {
      source: await readPieceSourceRevision(
        this.#runtime,
        cell,
        request.revisionId,
      ),
    };
  }

  /** Clone a source piece into another space. */
  async handlePieceClone(request: PieceCloneRequest): Promise<PieceResponse> {
    const sourcePieces = this.#getSpaceCtx(request.sourceSpace);
    const sourceCell = this.#runtime.getCellFromEntityId(
      sourcePieces.getSpace(),
      entityIdFrom(request.pieceId),
      [],
      undefined,
      undefined,
      request.scope,
    );
    const source = new PieceController(sourcePieces, sourceCell);
    const clone = await source.cloneTo(
      this.#getSpaceCtx(request.destinationSpace),
      { copyData: request.copyData === true },
    );
    return { piece: createPieceRef(clone.getCell()) };
  }

  async handlePieceUpdateSource(
    request: PieceUpdateSourceRequest,
  ): Promise<PieceUpdateSourceResponse> {
    if (
      request.confirmationToken !== undefined &&
      (typeof request.confirmationToken !== "string" ||
        request.confirmationToken.length === 0)
    ) {
      throw new Error("confirmationToken must be a non-empty string");
    }
    const pieces = this.#getSpaceCtx(request.space);
    // Keyed on the piece's whole address, and on its bare hash rather than on
    // the request's spelling of it: a caller may prepare a change under one
    // accepted address form and confirm it under the other, and both must
    // reach the one pending entry. The scope is part of that address, so a
    // confirmation prepared against one document cannot be spent against the
    // same-id document in another scope.
    const confirmationKey = `${request.space}\u0000${
      request.scope ?? "space"
    }\u0000${hashStringForEntityAddress(request.pieceId)}`;
    let confirmedChange: PreparedPieceSourceChange | undefined;
    if (request.confirmationToken === undefined) {
      this.#pieceSourceConfirmations.delete(confirmationKey);
    } else {
      const pending = this.#pieceSourceConfirmations.get(confirmationKey);
      this.#pieceSourceConfirmations.delete(confirmationKey);
      if (
        pending === undefined ||
        pending.token !== request.confirmationToken
      ) {
        throw new Error(
          "the piece source compatibility confirmation is no longer valid",
        );
      }
      confirmedChange = pending.prepared;
    }
    const cell = this.#runtime.getCellFromEntityId(
      pieces.getSpace(),
      entityIdFrom(request.pieceId),
      [],
      undefined,
      undefined,
      request.scope,
    );
    const controller = new PieceController(pieces, cell);
    const result = await controller.changeSource(request.action, {
      confirmedChange,
    });
    let confirmationToken: string | undefined;
    if (result.status === "incompatible") {
      confirmationToken = crypto.randomUUID();
      this.#pieceSourceConfirmations.set(confirmationKey, {
        token: confirmationToken,
        prepared: result.prepared,
      });
    }
    const appliedState = result.status === "applied"
      ? readPieceSourceMetadata(this.#runtime, cell)
      : undefined;
    let state;
    let sourceReadWarning: string | undefined;
    try {
      state = await readPieceSourceState(this.#runtime, cell);
    } catch (error) {
      if (result.status !== "applied") throw error;
      state = appliedState!;
      sourceReadWarning = `source details could not be refreshed: ${
        describeFailure(error)
      }`;
    }
    const executionWarning = result.status === "applied"
      ? [result.executionWarning, sourceReadWarning]
        .filter((message): message is string => message !== undefined)
        .join("; ") || undefined
      : undefined;
    const executionResponse = executionWarning === undefined
      ? {}
      : { executionWarning };
    return {
      source: { ...state, space: state.space as DID },
      ...executionResponse,
      ...(result.status === "incompatible"
        ? {
          compatibilityWarning: result.message,
          confirmationToken,
        }
        : {}),
    };
  }

  async handleSpaceGetAcl(
    request: SpaceGetAclRequest,
  ): Promise<SpaceAclResponse> {
    this.#getSpaceCtx(request.space);
    const acl = await new ACLManager(this.#runtime, request.space).get();
    return spaceAclResponse(this.#runtime, request.space, acl);
  }

  async handleSpaceSetAclEntry(
    request: SpaceSetAclEntryRequest,
  ): Promise<SpaceAclResponse> {
    if (!isACLUser(request.user)) {
      throw new Error("user must be `*` or a valid DID");
    }
    if (!isCapability(request.capability)) {
      throw new Error("capability must be `READ`, `WRITE`, or `OWNER`");
    }
    this.#getSpaceCtx(request.space);
    const manager = new ACLManager(this.#runtime, request.space);
    const acl = await manager.set(request.user, request.capability);
    return spaceAclResponse(
      this.#runtime,
      request.space,
      acl,
    );
  }

  async handleSpaceRemoveAclEntry(
    request: SpaceRemoveAclEntryRequest,
  ): Promise<SpaceAclResponse> {
    if (!isACLUser(request.user)) {
      throw new Error("user must be `*` or a valid DID");
    }
    this.#getSpaceCtx(request.space);
    const manager = new ACLManager(this.#runtime, request.space);
    const acl = await manager.remove(request.user);
    return spaceAclResponse(
      this.#runtime,
      request.space,
      acl,
    );
  }

  /**
   * Returns the kind of social space the requested space is, as
   * `socialSpaceOf()` reads it for this runtime's principal, or why it is not
   * one. A principal that vetting refuses for want of `WRITE`, such as a
   * member with `READ`, is answered with the social kind the space declares,
   * when it declares one, since it is shown the space's people too.
   *
   * @throws When the space is not a DID, or what `socialSpaceOf()` throws.
   */
  async handleSocialSpaceDescribe(
    request: SocialSpaceDescribeRequest,
  ): Promise<SocialSpaceDescribeResponse> {
    const space = requireDid(request.space, "space");
    const vetted = await socialSpaceOf(
      this.#runtime,
      space,
      this.#identity.did(),
    );
    if (!("refusal" in vetted)) return { kind: vetted.kind };
    if (vetted.refusal === "recipient-access-refused") {
      const declared = await this.#runtime.spaceKind(space).catch(() =>
        undefined
      );
      if (declared === CHAT_ROOM_SPACE_KIND || declared === LOOM_SPACE_KIND) {
        return { kind: declared };
      }
    }
    return { refusal: vetted.refusal };
  }

  /**
   * Offers the requested social space to the person the requested profile
   * represents, as `offerSocialSpaceToProfile()` does, under an offer id of
   * its own and the title the space's root shows, and returns what came of
   * it.
   *
   * @throws When the space or the profile is not a DID, or the access is not
   *   an access level; when reading the space's root fails other than by a
   *   refusal of access; or what `offerSocialSpaceToProfile()` throws.
   */
  async handleSocialSpaceOffer(
    request: SocialSpaceOfferRequest,
  ): Promise<SocialSpaceOfferResponse> {
    const space = requireDid(request.space, "space");
    const profile = requireDid(request.profile, "profile");
    if (!isCapability(request.access)) {
      throw new Error("access must be `READ`, `WRITE`, or `OWNER`");
    }
    const outcome = await offerSocialSpaceToProfile(this.#runtime, space, {
      access: request.access,
      id: crypto.randomUUID(),
      title: await this.#socialSpaceTitle(space),
    }, profile);
    if ("refused" in outcome) {
      return {
        granted: false,
        listed: false,
        delivered: false,
        error: outcome.refused,
      };
    }
    return {
      granted: outcome.granted,
      listed: outcome.listed,
      delivered: outcome.delivered,
      ...(outcome.error === undefined ? {} : { error: outcome.error }),
      ...(outcome.detail === undefined ? {} : { detail: outcome.detail }),
    };
  }

  /**
   * Removes the requested principal from the requested social space, as
   * `removeFromSocialSpace()` does, and returns what came of it.
   *
   * @throws When the space or the principal is not a DID, or what
   *   `removeFromSocialSpace()` throws.
   */
  async handleSocialSpaceRemove(
    request: SocialSpaceRemoveRequest,
  ): Promise<SocialSpaceRemoveResponse> {
    return {
      removal: await removeFromSocialSpace(
        this.#runtime,
        requireDid(request.space, "space"),
        requireDid(request.principal, "principal"),
      ),
    };
  }

  /**
   * Makes an invitation to the requested social space, admitting the
   * requested access for {@link SOCIAL_SPACE_INVITE_TTL_SECONDS}, through
   * the space's invitation service on this runtime's memory session there,
   * and returns its link on the requested shell's origin. The invitation
   * names the space's kind and title for its preview. One addressed to a
   * profile admits that profile's principal alone, once; an open one admits
   * up to the service's limit of people.
   *
   * @throws When the space or the profile is not a DID, the access is not
   *   `READ` or `WRITE`, or the shell is no origin an invitation link may
   *   open on; when reading the space's root fails other than by a refusal of
   *   access; or when the invitation service fails other than by refusing.
   */
  async handleSocialSpaceInvite(
    request: SocialSpaceInviteRequest,
  ): Promise<SocialSpaceInviteResponse> {
    const space = requireDid(request.space, "space");
    const profile = request.profile === undefined
      ? undefined
      : requireDid(request.profile, "profile");
    if (request.access !== "READ" && request.access !== "WRITE") {
      throw new Error("access must be `READ` or `WRITE`");
    }
    const shell = normalizeInviteHost(request.shell);
    const vetted = await socialSpaceOf(
      this.#runtime,
      space,
      this.#identity.did(),
    );
    if ("refusal" in vetted) return { refused: vetted.refusal };
    let addressee: InviteAddressee | undefined;
    if (profile !== undefined) {
      const found = await profileAddressee(this.#runtime, profile);
      if ("refused" in found) return { refused: found.refused };
      addressee = found.addressee;
    }
    const host = normalizeInviteHost(this.#runtime.apiUrl.toString());
    const title = await this.#socialSpaceTitle(space);
    let created;
    try {
      created = await this.#inviteClient(space, host).create({
        access: request.access,
        ttlSeconds: SOCIAL_SPACE_INVITE_TTL_SECONDS,
        maxUses: addressee === undefined ? SPACE_INVITE_CAPABILITY.maxUses : 1,
        spaceKind: vetted.kind,
        ...(isInvitePreviewName(title) ? { spaceName: title } : {}),
        ...(addressee === undefined ? {} : { addressee }),
      });
    } catch (error) {
      return refusalOf(error);
    }
    return {
      link: buildInviteLink(shell, {
        host,
        space,
        inviteId: created.inviteId,
        code: created.code,
      }).toString(),
    };
  }

  /**
   * Returns what the invitation the requested link carries shows before it is
   * redeemed, read as this runtime's principal, which an invitation addressed
   * to a profile admits only that profile's principal to, and whether the
   * principal is a member of its space already, through an access-list entry
   * of its own. Redeems nothing.
   *
   * @throws When the invitation service fails other than by refusing.
   */
  async handleSpaceInvitePreview(
    request: SpaceInvitePreviewRequest,
  ): Promise<SpaceInvitePreviewResponse> {
    const opened = this.#invitationIn(request.link);
    if ("refused" in opened) return opened;
    const { invite, client } = opened;
    try {
      return {
        space: invite.space,
        preview: await client.preview(credentialsOf(invite)),
        member: await this.#isMember(invite.space),
      };
    } catch (error) {
      return refusalOf(error);
    }
  }

  /**
   * Redeems the invitation the requested link carries as this runtime's
   * principal, on the open of a memory session on its space, unless the
   * principal is a member there already, through an access-list entry of its
   * own, and then joins the principal's Home to the space by the kind the
   * invitation's preview names, or as a Loom's where it names none, as
   * `joinSocialSpaceOf()` does, with the profile the invitation is addressed
   * to, if it is addressed to one. A user with no Home is joined to nothing
   * beyond the redemption.
   *
   * @throws When the invitation service fails other than by refusing, or
   *   what `joinSocialSpaceOf()` throws.
   */
  async handleSpaceInviteJoin(
    request: SpaceInviteJoinRequest,
  ): Promise<SpaceInviteJoinResponse> {
    const opened = this.#invitationIn(request.link);
    if ("refused" in opened) return opened;
    const { invite, client } = opened;
    const space = invite.space;
    let preview: InvitePreview;
    try {
      preview = await client.preview(credentialsOf(invite));
      if (!await this.#isMember(space)) {
        await client.redeem(credentialsOf(invite));
        await this.#runtime.retrySpaceAccess(space);
      }
    } catch (error) {
      return refusalOf(error);
    }
    if (!(await this.#homeExists())) return { space };
    const home = await this.#ensureHomePattern();
    return {
      space,
      joined: await joinSocialSpaceOf(
        this.#runtime,
        home,
        this.#identity.did(),
        space,
        preview.spaceKind ?? LOOM_SPACE_KIND,
        preview.addressee?.profile as DID | undefined,
      ),
    };
  }

  /**
   * Helper for the invitation requests, which returns the invitation `link`
   * carries and a client for it, or why there is none: `invalid-link` for a
   * link that carries no invitation or a malformed one, and
   * `invite-foreign-host` for an invitation of a service other than this
   * runtime's.
   */
  #invitationIn(
    link: unknown,
  ):
    | {
      invite: { space: DID; inviteId: string; code: string };
      client: SpaceInviteClient;
    }
    | { refused: string } {
    let invite;
    try {
      invite = typeof link === "string" ? parseInviteLink(link) : undefined;
    } catch (error) {
      return refusalOf(error);
    }
    if (invite === undefined) return { refused: "invalid-link" };
    const host = normalizeInviteHost(this.#runtime.apiUrl.toString());
    if (invite.host !== host) return { refused: "invite-foreign-host" };
    return { invite, client: this.#inviteClient(invite.space, host) };
  }

  /**
   * Helper for the invitation requests, which returns whether this runtime's
   * principal is a member of `space`: whether its access list holds an entry
   * of the principal's own. The grant to every principal (`"*"`) admits the
   * principal without making it a member, as `spaceMembers()` lists them. The
   * principal is a member of no space that refuses it.
   *
   * @throws When reading the access list fails other than by a refusal of
   *   access.
   */
  async #isMember(space: DID): Promise<boolean> {
    let acl;
    try {
      acl = await new ACLManager(this.#runtime, space).get();
    } catch (error) {
      if (accessRefused(this.#runtime, space)) return false;
      throw error;
    }
    if (accessRefused(this.#runtime, space)) return false;
    return acl?.[this.#identity.did()] !== undefined;
  }

  /**
   * Helper for the social-space requests, which returns the title the root of
   * `space` shows, or `""` where it shows none, as for a space this runtime is
   * refused.
   *
   * @throws When reading the root fails other than by a refusal of access.
   */
  async #socialSpaceTitle(space: DID): Promise<string> {
    const root = this.#runtime.getSpaceCell(space).key("defaultPattern")
      .asSchema(nameSchema);
    await root.sync();
    const name = root.get()?.[NAME];
    return typeof name === "string" ? name : "";
  }

  /**
   * Helper for the invitation requests, which returns a client for the
   * invitations of `space` at the invitation service `host`, signing as this
   * runtime's identity, which administers and redeems on this runtime's
   * memory sessions where the service takes it there.
   */
  #inviteClient(space: DID, host: string): SpaceInviteClient {
    const storage = this.#runtime.storageManager;
    const administer = storage.administerInvites?.bind(storage);
    const redeem = storage.redeemInvite?.bind(storage);
    return new SpaceInviteClient({
      host,
      space,
      signer: this.#identity,
      fetch: (input, init) => this.#runtime.fetch(input, init),
      ...(administer === undefined
        ? {}
        : { session: (invite) => administer(space, invite) }),
      ...(redeem === undefined
        ? {}
        : { redeemer: (invite) => redeem(space, invite) }),
    });
  }

  /**
   * Registers a host hint through `Runtime.resolveSpaceHost`, so that under
   * a memory URL a hint naming another deployment is decided once that
   * deployment's memory host has been read, and the caller learns the
   * verdict that read settled rather than that the read is pending.
   */
  async handleRegisterSpaceHost(
    request: RegisterSpaceHostRequest,
  ): Promise<BooleanResponse> {
    const registration = await this.#runtime.resolveSpaceHost(
      request.space,
      request.host,
    );
    return { value: registration.accepted };
  }

  /** See {@link handleRegisterSpaceHost}. */
  async handleRegisterSpaceHostDetailed(
    request: RegisterSpaceHostDetailedRequest,
  ): Promise<SpaceHostRegistrationResponse> {
    return {
      registration: await this.#runtime.resolveSpaceHost(
        request.space,
        request.host,
      ),
    };
  }

  /**
   * Forwards to `Runtime.retrySpaceAccess()`, and resolves once it has. A
   * request for a space whose retry is still in flight shares that retry
   * rather than asking again.
   */
  handleRetrySpaceAccess(request: RetrySpaceAccessRequest): Promise<void> {
    return this.#spaceAccessRetries.retry(request.space);
  }

  /**
   * Retries, as `handleRetrySpaceAccess()` does, every space whose first
   * connection never completed a handshake, and resolves once each retry has
   * settled. A space still out of reach is the expected answer to a network
   * change, not a failure, so this does not reject.
   */
  async handleRetryUnreachableSpaces(
    _request: RetryUnreachableSpacesRequest,
  ): Promise<void> {
    const spaces = this.#runtime.storageManager.unreachableSpaces?.() ?? [];
    await Promise.allSettled(
      spaces.map((space) => this.#spaceAccessRetries.retry(space)),
    );
  }

  async handleCreateSpace(
    request: CreateSpaceRequest,
  ): Promise<SpaceResponse> {
    await this.#ensureHomePattern();
    return { space: await this.#homeController().createSpace(request.label) };
  }

  /** Convergence across every opened space — no space named, none implied. */
  async handleRuntimeSynced(): Promise<void> {
    await Promise.all(
      [...this.#spaces.values()].map((pieces) => pieces.synced()),
    );
  }

  getGraphSnapshot(_: GetGraphSnapshotRequest): GraphSnapshotResponse {
    return { snapshot: this.#runtime.scheduler.getGraphSnapshot() };
  }

  getLoggerCounts(_: GetLoggerCountsRequest): LoggerCountsResponse {
    const counts = getLoggerCountsBreakdown();
    const metadata = loggerMetadata();
    const timing = getTimingStatsBreakdown();
    const flags = getLoggerFlagsBreakdown();
    assertFabricLoggerFlags(flags);
    return {
      counts,
      metadata,
      timing,
      flags,
      cfc: this.#runtime.getCfcStats(),
      compileCache: { ...this.#runtime.patternManager.getCompileCacheStats() },
      sizes: {
        ...this.#runtime.getSizes(),
        worker: {
          cellSubscriptions: this.#subscriptions.size,
          operationSubscriptions: this.#operationSubscriptions.size,
          operationSessions: this.#operationSessions.size,
          presenceMemberships: this.#presenceMemberships.size,
          vdomMounts: this.#vdomMounts.size,
          spaces: this.#spaces.size,
        },
        ipc: this.#ipcSizes(),
      },
    };
  }

  getLoggerErrorMessages(
    _: GetLoggerErrorMessagesRequest,
  ): LoggerErrorMessagesResponse {
    return { messages: getLoggerErrorMessagesBreakdown() };
  }

  setLoggerLevel(request: SetLoggerLevelRequest): void {
    const loggers = this.#getLoggers(request.loggerName);
    for (const logger of loggers) {
      logger.level = request.level;
    }
  }

  setLoggerEnabled(request: SetLoggerEnabledRequest): void {
    const loggers = this.#getLoggers(request.loggerName);
    for (const logger of loggers) {
      logger.disabled = !request.enabled;
    }
  }

  setTelemetryEnabled(request: SetTelemetryEnabledRequest): void {
    this.#telemetryEnabled = request.enabled;
    this.#runtime.scheduler.setEventPreflightTelemetryEnabled(request.enabled);
  }

  /** Sets body accounting independently of telemetry transport. */
  setReadStatsEnabled(request: SetReadStatsEnabledRequest): void {
    this.#runtime.scheduler.setReadStatsEnabled(request.enabled);
  }

  /** Changes memory-message compression for every remote storage session. */
  async setMemoryMessageCompression(
    request: SetMemoryMessageCompressionRequest,
  ): Promise<void> {
    await this.#runtime.storageManager.setMessageCompressionEnabled?.(
      request.enabled,
    );
  }

  resetLoggerBaselines(_: any): void {
    resetAllCountBaselines();
    resetAllTimingBaselines();
  }

  #getLoggers(loggerName?: string): Logger[] {
    const loggers = registeredLoggers();
    if (loggerName) {
      const logger = loggers[loggerName];
      return logger ? [logger] : [];
    }
    return Object.values(loggers);
  }

  #onTelemetry = (event: Event) => {
    if (!this.#telemetryEnabled) return;
    const marker = (event as RuntimeTelemetryEvent).marker;
    postToClient({
      type: NotificationType.Telemetry,
      marker,
    });
  };

  getPatternSources(
    _request: GetPatternSourcesRequest,
  ): PatternSourcesResponse {
    const snapshot = this.#runtime.scheduler.getGraphSnapshot();
    const seen = new Set<string>();
    const patterns: PatternSourceInfo[] = [];

    for (const node of snapshot.nodes) {
      const ref = node.patternIdentity;
      if (!ref || seen.has(ref.identity)) continue;
      seen.add(ref.identity);
      // Best-effort source view for LIVE patterns: resolve the running
      // pattern by identity and read its authored files (source is per
      // module, so the symbol only selects a representative artifact). A
      // source-free by-identity reload carries no program, so that pattern is
      // omitted.
      const program = this.#runtime.patternManager.getPatternProgramBySync(
        ref.identity,
        ref.symbol,
      );
      if (program) {
        patterns.push({
          identity: ref.identity,
          files: program.files.map((f) => ({
            name: f.name,
            contents: f.contents,
          })),
          ...(program.dataFiles === undefined
            ? {}
            : { dataFiles: program.dataFiles }),
        });
      }
    }
    return { patterns };
  }

  setBreakpoints(request: SetBreakpointsRequest): void {
    this.#runtime.scheduler.setBreakpoints(request.actionIds);
  }

  /**
   * Stores the request's blob in the request's space with `storeBlob()`, on
   * this runtime's session there, and returns its id and the URL that space's
   * host serves it at.
   *
   * @throws Error when the request is malformed, or when `storeBlob()` refuses
   *   or fails to store its record.
   */
  async handleUploadBlob(
    request: UploadBlobRequest,
  ): Promise<UploadBlobResponse> {
    // A request arrives as data, so its fields are checked here, each with an
    // error that says what is wrong.
    if (!isDID(request.space)) {
      throw new Error("uploadBlob requires a space DID");
    }
    if (typeof request.contentType !== "string") {
      throw new Error("uploadBlob requires a media type");
    }
    // The envelope's decode already produced this; `request.body` is a
    // `FabricBytes` by the time it arrives, and a handler owns the values its
    // request carries per `BaseRequest`, so nothing else is reading it. The
    // check is on the arm rather than the decode: the declared type is what
    // the client is meant to send, not what a malformed message can hold.
    const bytes = request.body;
    if (!(bytes instanceof FabricBytes)) {
      throw new Error("uploadBlob requires bytes as its body");
    }
    // A blob with no name has no `name` key at all, since its id is the hash
    // of exactly the record stored.
    const record = {
      type: request.contentType,
      body: bytes,
      ...(request.name === undefined ? {} : { name: request.name }),
    };
    const space = request.space;
    const id = await storeBlob(this.#runtime, space, record);

    // A requested suffix is the extension of a name made of it alone, and
    // without one the extension comes from the blob's own name.
    const suffix = request.suffix?.replace(/^\./, "");
    const host = this.#runtime.hostForSpace(space);
    return {
      id,
      url: resolveBlobUrl(
        storedBlobPath(
          id,
          blobSuffix(suffix ? `.${suffix}` : request.name, record.type),
        ),
        host,
        space,
      ),
    };
  }

  /**
   * Returns the URL the host of the request's space serves the request's blob
   * at: the URL an upload of it returns, without the file suffix, and with
   * `?download` for a request to save it.
   */
  handleBlobUrl(request: BlobUrlRequest): BlobUrlResponse {
    if (!isDID(request.space)) {
      throw new Error("blobUrl requires a space DID");
    }
    if (typeof request.id !== "string" || request.id.length === 0) {
      throw new Error("blobUrl requires a blob id");
    }
    const hash = request.id.startsWith("fid1:")
      ? request.id.slice("fid1:".length)
      : request.id;
    const host = this.#runtime.hostForSpace(request.space);
    const query = request.download === true ? "?download" : "";
    return {
      url: resolveBlobUrl(
        `blobs/${encodeURIComponent(hash)}${query}`,
        host,
        request.space,
      ),
    };
  }

  /**
   * Sends the request, with a proof made by this runtime's user, to the
   * runtime's toolshed and returns the response.
   *
   * @throws Error when the request is malformed, or names anything but a
   *   route `isProtectedToolshedFirstPartyRoute()` admits for a component on the
   *   toolshed.
   */
  async handleFetchToolshed(
    request: FetchToolshedRequest,
  ): Promise<FetchToolshedResponse> {
    const { path, method, content } = request;
    if (typeof path !== "string" || typeof method !== "string") {
      throw new Error("fetchToolshed requires a path and a method");
    }
    if (content !== undefined && !(content.body instanceof FabricBytes)) {
      throw new Error("fetchToolshed requires bytes as its body");
    }
    const { apiUrl } = this.#runtime;
    const url = new URL(path, apiUrl);
    if (
      !isToolshedApiOrigin(url, apiUrl) ||
      !isProtectedToolshedFirstPartyRoute(url, method, { forComponent: true })
    ) {
      throw new Error("fetchToolshed admits no such route");
    }
    const body = content?.body.slice();
    const headers = await signFirstPartyHttpRequest({
      url,
      method,
      headers: content === undefined ? {} : { "Content-Type": content.type },
      body,
      signer: this.#identity,
    });
    const response = await this.#runtime.fetch(url, { method, headers, body });
    return {
      status: response.status,
      body: new FabricBytes(await response.arrayBuffer()),
    };
  }

  /**
   * Returns the steps of the requested space's history that the next page of
   * its commit log holds.
   */
  async handleSpaceHistoryList(
    request: SpaceHistoryListRequest,
  ): Promise<SpaceHistoryListResponse> {
    const provider = this.#historyProvider(request.space);
    const served = this.#runtime.experimental.serverExecution === true;
    const commits: CommitSummary[] = [];
    let before = request.before;
    for (;;) {
      const page = await provider.listHistory({
        limit: HISTORY_PAGE_COMMITS,
        ...(before !== undefined ? { before } : {}),
      });
      for (const commit of page) commits.push(commit);
      const steps = historySteps(commits, { served });
      const exhausted = page.length < HISTORY_PAGE_COMMITS;
      // A page holding the first commit of no step is the middle of one, so
      // the listing reads on until it has that step whole.
      if (steps.length === 0 && !exhausted) {
        before = page.at(-1)!.seq;
        continue;
      }
      // A full page may have cut its oldest step's predecessor off, whose
      // commits the next request holds from that step's first commit down.
      const next = exhausted ? undefined : steps.at(-1)!.startSeq;
      return { steps, ...(next !== undefined ? { next } : {}) };
    }
  }

  /** Forks a branch of the requested space. */
  async handleSpaceBranchCreate(
    request: SpaceBranchCreateRequest,
  ): Promise<void> {
    await this.#historyProvider(request.space).createBranch(request.name, {
      forkSeq: request.forkSeq,
    });
  }

  /** Deletes a branch of the requested space. */
  async handleSpaceBranchDelete(
    request: SpaceBranchDeleteRequest,
  ): Promise<void> {
    await this.#historyProvider(request.space).deleteBranch(request.name);
  }

  /**
   * Starts or stops reporting to `client` each time the newest seq of the
   * requested space the runtime has learned of moves forward.
   */
  handleSpaceHistoryWatch(
    request: SpaceHistoryWatchRequest,
    client: WorkerClient,
  ): void {
    if (!isDID(request.space)) {
      throw new Error("space history requires a space DID");
    }
    const key = clientScopedKey(client, request.space);
    if (!request.watch) {
      this.#historyWatches.get(key)?.();
      this.#historyWatches.delete(key);
      return;
    }
    if (this.#historyWatches.has(key)) return;
    const provider = this.#runtime.storageManager.open(request.space);
    if (provider.subscribeServerSeq === undefined) {
      throw new Error("the space's storage serves no history");
    }
    const space = request.space;
    this.#historyWatches.set(
      key,
      provider.subscribeServerSeq((seq) => {
        if (this.#isDisposed || this.#detachedClients.has(client)) return;
        client.post({ type: NotificationType.SpaceSeqAdvanced, space, seq });
      }),
    );
  }

  /** Restores the requested space to a point of history. */
  async handleSpaceRestore(
    request: SpaceRestoreRequest,
  ): Promise<SpaceRestoreResponse> {
    const seq = await this.#historyProvider(request.space).restoreBranch({
      ...(request.seq !== undefined ? { sourceSeq: request.seq } : {}),
    });
    return seq === undefined ? {} : { seq };
  }

  /**
   * Helper for the space history handlers, which returns the history and
   * branch methods of the storage provider of `space`.
   *
   * @throws When `space` is no DID, or its storage serves no history.
   */
  #historyProvider(space: DID): Required<
    Pick<
      ReturnType<Runtime["storageManager"]["open"]>,
      "listHistory" | "createBranch" | "deleteBranch" | "restoreBranch"
    >
  > {
    if (!isDID(space)) throw new Error("space history requires a space DID");
    const provider = this.#runtime.storageManager.open(space);
    const { listHistory, createBranch, deleteBranch, restoreBranch } = provider;
    if (
      listHistory === undefined || createBranch === undefined ||
      deleteBranch === undefined || restoreBranch === undefined
    ) {
      throw new Error("the space's storage serves no history");
    }
    return {
      listHistory: listHistory.bind(provider),
      createBranch: createBranch.bind(provider),
      deleteBranch: deleteBranch.bind(provider),
      restoreBranch: restoreBranch.bind(provider),
    };
  }

  async detectNonIdempotent(
    request: DetectNonIdempotentRequest,
  ): Promise<DetectNonIdempotentResponse> {
    const result = await this.#runtime.scheduler.runDiagnosis(
      request.durationMs,
    );
    return { result };
  }

  getPatternCoverage(_: GetPatternCoverageRequest): PatternCoverageResponse {
    return { data: this.#runtime.patternCoverage?.toData() ?? null };
  }

  getSettleStats(
    _request: GetSettleStatsRequest,
  ): SettleStatsResponse {
    return {
      stats: this.#runtime.scheduler.getSettleStats(),
    };
  }

  getSettleStatsHistory(
    _request: GetSettleStatsHistoryRequest,
  ): SettleStatsHistoryResponse {
    return {
      history: this.#runtime.scheduler.getSettleStatsHistory(),
    };
  }

  setSettleStatsEnabled(
    request: SetSettleStatsEnabledRequest,
  ): void {
    this.#runtime.scheduler.setSettleStatsEnabled(request.enabled);
  }

  getActionRunTrace(
    _request: GetActionRunTraceRequest,
  ): ActionRunTraceResponse {
    return {
      trace: this.#runtime.scheduler.getActionRunTrace(),
    };
  }

  setActionRunTraceEnabled(
    request: SetActionRunTraceEnabledRequest,
  ): void {
    this.#runtime.scheduler.setActionRunTraceEnabled(request.enabled);
  }

  getTriggerTrace(
    _request: GetTriggerTraceRequest,
  ): TriggerTraceResponse {
    return {
      trace: this.#runtime.scheduler.getTriggerTrace(),
    };
  }

  setTriggerTraceEnabled(
    request: SetTriggerTraceEnabledRequest,
  ): void {
    this.#runtime.scheduler.setTriggerTraceEnabled(request.enabled);
  }

  getWriteStackTrace(
    _request: GetWriteStackTraceRequest,
  ): WriteStackTraceResponse {
    return {
      trace: this.#runtime.getWriteStackTrace(),
    };
  }

  setWriteStackTraceMatchers(
    request: SetWriteStackTraceMatchersRequest,
  ): void {
    this.#runtime.setWriteStackTraceMatchers(request.matchers);
  }

  async handleRequest(
    request: ProcessorRequest,
    client: WorkerClient = ownerClient,
  ): Promise<RemoteResponse | void> {
    switch (request.type) {
      case RequestType.Dispose:
        return await this.dispose();
      case RequestType.CellGet:
        return this.handleCellGet(request);
      case RequestType.CellPull:
        return await this.handleCellPull(request);
      case RequestType.CellInitialize:
        return await this.handleCellInitialize(request);
      case RequestType.CellSet:
        return this.handleCellSet(request);
      case RequestType.CellPush:
        return this.handleCellPush(request);
      case RequestType.CellSend:
        return this.handleCellSend(request);
      case RequestType.CellSendReviewed:
        return await this.handleCellSendReviewed(request);
      case RequestType.CellSubscribe:
        return this.handleCellSubscribe(request, client);
      case RequestType.CellUnsubscribe:
        return this.handleCellUnsubscribe(request, client);
      case RequestType.CellResolveAsCell:
        return await this.handleCellResolveAsCell(request);
      case RequestType.CellGetCfcLabel:
        return await this.handleCellGetCfcLabel(request);
      case RequestType.CellFields:
        return await this.handleCellFields(request);
      case RequestType.SnapshotSharePrepare:
        return await this.handleSnapshotSharePrepare(request, client);
      case RequestType.SnapshotShareCommit:
        return await this.handleSnapshotShareCommit(request, client);
      case RequestType.SnapshotShareCancel:
        this.#snapshotShares.delete(clientScopedKey(client, request.id));
        return;
      case RequestType.CustodySealPrepare:
        return await this.handleCustodySealPrepare(request, client);
      case RequestType.CustodySealCommit:
        return await this.handleCustodySealCommit(request, client);
      case RequestType.CustodySealCancel:
        this.#custodySeals.delete(clientScopedKey(client, request.id));
        return;
      case RequestType.CustodyAnswerWatch:
        return this.handleCustodyAnswerWatch(request, client);
      case RequestType.CustodyAnswerUnwatch:
        return this.handleCustodyAnswerUnwatch(request, client);
      case RequestType.OperationQuery:
        return await this.handleOperationQuery(request, client);
      case RequestType.OperationCapabilities:
        return await this.handleOperationCapabilities(request, client);
      case RequestType.OperationApply:
        return await this.handleOperationApply(request, client);
      case RequestType.OperationRelease:
        return await this.handleOperationRelease(request, client);
      case RequestType.OperationSubscribe:
        return await this.handleOperationSubscribe(request, client);
      case RequestType.OperationUnsubscribe:
        return this.handleOperationUnsubscribe(request, client);
      case RequestType.OperationSessionClose:
        return this.handleOperationSessionClose(request, client);
      case RequestType.PresenceJoin:
        return await this.handlePresenceJoin(request, client);
      case RequestType.PresencePublish:
        return this.handlePresencePublish(request, client);
      case RequestType.PresenceLeave:
        return await this.handlePresenceLeave(request, client);
      case RequestType.SqliteQuery:
        return await this.handleSqliteQuery(request);
      case RequestType.SqliteExec:
        return await this.handleSqliteExec(request);
      case RequestType.GetCell:
        return this.handleGetCell(request);
      case RequestType.GetHomeSpaceCell:
        return this.handleGetHomeSpaceCell(request);
      case RequestType.EnsureHomePatternRunning:
        return await this.handleEnsureHomePatternRunning(request);
      case RequestType.JoinVisitedRoom:
        return await this.handleJoinVisitedRoom(request);
      case RequestType.OfferProfileSuggestion:
        return await this.handleOfferProfileSuggestion(request);
      case RequestType.Idle:
        return await this.handleIdle();
      case RequestType.ListEventAttention:
        return await this.handleListEventAttention(request);
      case RequestType.ResolveEventAttention:
        return await this.handleResolveEventAttention(request);
      case RequestType.FlushCompileCacheWrites:
        return await this.handleFlushCompileCacheWrites();
      case RequestType.PieceCreate:
        return await this.handlePieceCreate(
          request,
        );
      case RequestType.GetSpaceRootPattern:
        return await this.handleGetSpaceRootPattern(
          request,
        );
      case RequestType.PieceGet:
        return await this.handlePieceGet(request);
      case RequestType.PieceGetSlug:
        return await this.handlePieceGetSlug(request);
      case RequestType.SlugResolve:
        return await this.handleSlugResolve(request);
      case RequestType.PieceRemove:
        return await this.handlePieceRemove(request);
      case RequestType.PieceStart:
        return await this.handlePieceStart(request);
      case RequestType.PieceStop:
        return await this.handlePieceStop(request);
      case RequestType.PieceGetAll:
        return await this.handlePieceGetAll(request);
      case RequestType.PieceGetSource:
        return await this.handlePieceGetSource(request);
      case RequestType.PieceGetSourceRevision:
        return await this.handlePieceGetSourceRevision(request);
      case RequestType.PieceClone:
        return await this.handlePieceClone(request);
      case RequestType.PieceUpdateSource:
        return await this.handlePieceUpdateSource(request);
      case RequestType.SpaceGetAcl:
        return await this.handleSpaceGetAcl(request);
      case RequestType.SpaceSetAclEntry:
        return await this.handleSpaceSetAclEntry(request);
      case RequestType.SocialSpaceDescribe:
        return await this.handleSocialSpaceDescribe(request);
      case RequestType.SocialSpaceOffer:
        return await this.handleSocialSpaceOffer(request);
      case RequestType.SocialSpaceRemove:
        return await this.handleSocialSpaceRemove(request);
      case RequestType.SocialSpaceInvite:
        return await this.handleSocialSpaceInvite(request);
      case RequestType.SpaceInvitePreview:
        return await this.handleSpaceInvitePreview(request);
      case RequestType.SpaceInviteJoin:
        return await this.handleSpaceInviteJoin(request);
      case RequestType.SpaceRemoveAclEntry:
        return await this.handleSpaceRemoveAclEntry(request);
      case RequestType.PieceSynced:
        return await this.handlePieceSynced(request);
      case RequestType.RuntimeSynced:
        return await this.handleRuntimeSynced();
      case RequestType.CreateSpace:
        return await this.handleCreateSpace(request);
      case RequestType.RegisterSpaceHost:
        return await this.handleRegisterSpaceHost(request);
      case RequestType.RegisterSpaceHostDetailed:
        return await this.handleRegisterSpaceHostDetailed(request);
      case RequestType.RetrySpaceAccess:
        return await this.handleRetrySpaceAccess(request);
      case RequestType.RetryUnreachableSpaces:
        return await this.handleRetryUnreachableSpaces(request);
      case RequestType.GetGraphSnapshot:
        return this.getGraphSnapshot(request);
      case RequestType.GetStorageDiagnostics:
        return {
          diagnostics: this.#runtime.storageManager.getDiagnostics?.() ?? null,
        };
      case RequestType.GetLoggerCounts:
        return this.getLoggerCounts(request);
      case RequestType.GetLoggerErrorMessages:
        return this.getLoggerErrorMessages(request);
      case RequestType.GetPatternCoverage:
        return this.getPatternCoverage(request);
      case RequestType.SetLoggerLevel:
        return this.setLoggerLevel(request);
      case RequestType.SetLoggerEnabled:
        return this.setLoggerEnabled(request);
      case RequestType.SetTelemetryEnabled:
        return this.setTelemetryEnabled(request);
      case RequestType.SetReadStatsEnabled:
        return this.setReadStatsEnabled(request);
      case RequestType.SetMemoryMessageCompression:
        return await this.setMemoryMessageCompression(request);
      case RequestType.ResetLoggerBaselines:
        return this.resetLoggerBaselines(request);
      case RequestType.GetSettleStats:
        return this.getSettleStats(request);
      case RequestType.GetSettleStatsHistory:
        return this.getSettleStatsHistory(request);
      case RequestType.SetSettleStatsEnabled:
        return this.setSettleStatsEnabled(request);
      case RequestType.GetActionRunTrace:
        return this.getActionRunTrace(request);
      case RequestType.SetActionRunTraceEnabled:
        return this.setActionRunTraceEnabled(request);
      case RequestType.GetTriggerTrace:
        return this.getTriggerTrace(request);
      case RequestType.SetTriggerTraceEnabled:
        return this.setTriggerTraceEnabled(request);
      case RequestType.GetWriteStackTrace:
        return this.getWriteStackTrace(request);
      case RequestType.SetWriteStackTraceMatchers:
        return this.setWriteStackTraceMatchers(request);
      case RequestType.DetectNonIdempotent:
        return await this.detectNonIdempotent(request);
      case RequestType.GetPatternSources:
        return this.getPatternSources(request);
      case RequestType.SetBreakpoints:
        return this.setBreakpoints(request);
      case RequestType.UploadBlob:
        return await this.handleUploadBlob(request);
      case RequestType.BlobUrl:
        return this.handleBlobUrl(request);
      case RequestType.FetchToolshed:
        return await this.handleFetchToolshed(request);
      case RequestType.SpaceHistoryList:
        return await this.handleSpaceHistoryList(request);
      case RequestType.SpaceHistoryWatch:
        return this.handleSpaceHistoryWatch(request, client);
      case RequestType.SpaceBranchCreate:
        return await this.handleSpaceBranchCreate(request);
      case RequestType.SpaceBranchDelete:
        return await this.handleSpaceBranchDelete(request);
      case RequestType.SpaceRestore:
        return await this.handleSpaceRestore(request);
      case RequestType.VDomMount:
        return this.handleVDomMount(request, client);
      case RequestType.VDomUnmount:
        return this.handleVDomUnmount(request, client);
      default: {
        // Every type the request can have is handled above, which this
        // binding checks at compile time, so only a value from outside the
        // type arrives here.
        const unhandled: never = request;
        const { type }: { type?: unknown } = unhandled;
        throw new Error(`Unknown message type: ${String(type)}`);
      }
    }
  }

  /**
   * Dispatch a one-way notification from the main thread. There is no response
   * channel back to the sender, so handlers return void; a throw propagates to
   * the worker message loop, which logs it worker-side.
   */
  handleNotification(
    notification: IPCClientNotification,
    client: WorkerClient = ownerClient,
  ): void {
    switch (notification.type) {
      case ClientNotificationType.VDomEvent:
        return this.handleVDomEvent(notification, client);
      case ClientNotificationType.VDomBatchApplied:
        return this.handleVDomBatchApplied(notification, client);
      default:
        console.warn(
          `[RuntimeProcessor] Unknown notification type: ${
            (notification as any).type
          }`,
        );
    }
  }

  /**
   * Handle a DOM event dispatched from the main thread. It reaches the
   * reconciler of the sending client's own mount, so one document's events
   * never find another document's handlers.
   */
  handleVDomEvent(
    request: VDomEventNotification,
    client: WorkerClient = ownerClient,
  ): void {
    const mount = this.#vdomMounts.get(
      clientScopedKey(client, request.mountId),
    );
    if (!mount) {
      console.warn(
        `[RuntimeProcessor] No mount found for mountId: ${request.mountId}`,
      );
      return;
    }

    // `request.event` comes from the main thread and can hold sigil links. A
    // sigil link is not a `CellRef`, so it passes through neither `getCell()`
    // nor `cellRefToSigilLink()`, which are what drop a ref's `cfcLabelView`.
    // We strip the view from each link here, before a handler can write one.
    const dispatched = mount.reconciler.dispatchEvent(
      request.handlerId,
      stripSigilCfcLabelViews(request.event) as typeof request.event,
    );
    if (!dispatched) {
      console.warn(
        `[RuntimeProcessor] No handler found for mountId: ${request.mountId}, handlerId: ${request.handlerId}`,
      );
    }
  }

  /**
   * Handle a request to start VDOM rendering for a cell.
   * Creates a WorkerReconciler, subscribes to the cell, and sends VDomBatch notifications.
   */
  handleVDomMount(
    request: VDomMountRequest,
    client: WorkerClient = ownerClient,
  ): VDomMountResponse | Promise<VDomMountResponse> {
    const { mountId, cell: cellRef } = request;
    const key = clientScopedKey(client, mountId);

    // Check if already mounted. Scoped to this client, so a second client
    // mounting under the same id mounts rather than displacing the first.
    // A mount replacing one under the same id keeps its space's context: the
    // context is not dropped between the two.
    if (this.#vdomMounts.has(key)) this.#unmountView(key);

    // Get the cell from the runtime and apply rendererVDOMSchema
    // The schema has a [UI] property definition that handles VDOM unwrapping
    const rawCell = getCell(this.#runtime, cellRef);
    const cell = rawCell.asSchema(rendererVDOMSchema);

    // Create a reconciler that sends ops to the main thread
    const reconciler = new WorkerReconciler({
      renderDeclassificationPolicy: this.#renderDeclassificationPolicy,
      renderConfidentialityCeiling: this.#renderConfidentialityCeiling,
      resolveRenderConfidentiality: this.#renderConfidentialityResolver,
      membershipProvider: this.#renderMembershipProvider,
      modulePolicySource: this.#renderModulePolicySource,
      spaceAccess: renderSpaceAccessProviderFor(
        this.#runtime,
        this.#spaceAccessRetries,
      ),
      onOps: (ops: VDomOp[]) => {
        const batchId = this.#vdomBatchIdCounter++;
        // `mountId` as the client sent it: the scoping is this worker's
        // bookkeeping, and the client knows its mounts by its own ids.
        client.post({
          type: NotificationType.VDomBatch,
          batchId,
          ops,
          mountId,
          rootId: reconciler.getRootNodeId(),
        });
        return batchId;
      },
      onError: mountErrorSink(client),
    });

    let active = true;
    let cancelRender: (() => void) | undefined;
    let cancelView: (() => void) | undefined;
    const mount = {
      reconciler,
      client,
      space: cellRef.space,
      cancel: () => {
        active = false;
        cancelRender?.();
        cancelView?.();
      },
    };
    this.#vdomMounts.set(key, mount);
    const render = () => {
      if (active) cancelRender = reconciler.mount(cell);
      return { rootId: reconciler.getRootNodeId() };
    };
    if (!this.#runtime.viewScopedReplicationRequested) return render();
    return this.#runtime.viewReplication.mount(
      rawCell,
      key,
      mountErrorSink(client),
    ).then((cancel) => {
      if (!active) cancel?.();
      else cancelView = cancel;
      return render();
    }, (error) => {
      // A space deleted before its view registered admits no one again, so
      // there is no coverage to wait for. The view renders all the same, and
      // the reconciler shows the space's deleted placeholder, as it does for
      // a view that was up when the deletion landed. A failed registration
      // holds nothing, so the mount has no view registration to cancel. A
      // mount the page has already given up renders nothing, and resolves as
      // one whose registration succeeded after it was given up does.
      if (isDeletedSpaceError(error)) return render();
      throw error;
    }).catch((error) => {
      mount.cancel();
      reconciler.unmount();
      if (this.#vdomMounts.get(key) === mount) this.#vdomMounts.delete(key);
      throw error;
    });
  }

  /**
   * Handle a request to stop VDOM rendering for a mount.
   */
  handleVDomUnmount(
    request: VDomUnmountRequest,
    client: WorkerClient = ownerClient,
  ): void {
    const { mountId } = request;

    const key = clientScopedKey(client, mountId);
    if (!this.#vdomMounts.has(key)) {
      console.warn(`[RuntimeProcessor] Mount ${mountId} not found for unmount`);
      return;
    }
    this.#unmountView(key);
    this.#releaseIdleSpaceContexts();
  }

  /** Cancels the view mount at `key` and forgets it. */
  #unmountView(key: string): void {
    const mount = this.#vdomMounts.get(key)!;
    mount.cancel();
    mount.reconciler.unmount();
    this.#vdomMounts.delete(key);
  }

  handleVDomBatchApplied(
    request: VDomBatchAppliedNotification,
    client: WorkerClient = ownerClient,
  ): void {
    const mount = this.#vdomMounts.get(
      clientScopedKey(client, request.mountId),
    );
    if (!mount) {
      return;
    }
    mount.reconciler.acknowledgeBatchApplied(request.batchId);
  }

  //
  // Static members
  //

  /**
   * The constructor, which `initialize()` otherwise keeps to itself, so that
   * a test builds a real instance over the collaborators it supplies.
   */
  static get accessForTestingOnly(): {
    construct(
      runtime: Runtime,
      cc: PiecesController,
      initSpace: DID,
      identity: Identity,
      telemetry: RuntimeTelemetry,
      securityContext: RuntimeSecurityContext,
      ipcSizes?: () => WorkerIpcSizes | null,
    ): RuntimeProcessor;
  } {
    return {
      construct: (
        runtime,
        cc,
        initSpace,
        identity,
        telemetry,
        securityContext,
        ipcSizes,
      ) =>
        new RuntimeProcessor(
          runtime,
          cc,
          initSpace,
          identity,
          telemetry,
          securityContext,
          undefined,
          ipcSizes,
        ),
    };
  }

  /**
   * Constructs the worker's processor from the host's `InitializationData`:
   * opens storage and a runtime for the home space as the given identity,
   * wires the runtime's console, navigation, piece-creation, and error
   * bridges to `postToClient()`, and starts the home-space site-table watch.
   * Rejects when the runtime's server-execution posture diverges from what
   * the host declared, or, with `awaitHealth`, when a host fails the health
   * check. Otherwise the check runs alongside: the returned processor handles
   * requests at once, and a host the check could not reach is reported to
   * the clients connected when it answers. A caller that needs storage and
   * pieces to have converged waits on `synced()`. `clients` resolves the
   * current authorized recipients of runtime-wide notifications, and
   * `ipcSizes` what their channels have carried, for the sizes read.
   */
  static async initialize(
    data: InitializationData,
    clients: () => Iterable<WorkerClient> = () => [ownerClient],
    ipcSizes: () => WorkerIpcSizes | null = () => null,
  ): Promise<RuntimeProcessor> {
    const apiUrlObj = new URL(data.apiUrl);
    // Memory alone moves to the memory URL. LLM requests, patterns and the
    // health check below stay on `apiUrl`.
    const memoryHost = defaultStorageHost(data, apiUrlObj);
    const identity = await Identity.fromKeyPair(
      data.identity,
    );
    const space = data.spaceDid;
    const telemetry = new RuntimeTelemetry();

    setLLMUrl(data.apiUrl);
    setPatternEnvironment({ apiUrl: apiUrlObj });

    const session = {
      as: identity,
      space: data.spaceDid,
    };

    // No serving loop runs a branch, so a runtime that takes its derived
    // state from one would see a branch that never computes anything.
    if (
      normalizeBranches(data.branches) !== undefined &&
      data.experimental?.serverExecution !== false
    ) {
      throw new Error(
        "a runtime that opens a space on a branch computes what the branch " +
          "stores itself, and declares `experimental.serverExecution` false",
      );
    }

    // A runtime showing a fork keeps what it writes to every space apart, so
    // a space the listing leaves out is opened on the listed branch as well,
    // which the server forks there on the first open.
    const listedBranches = new Set(
      Object.values(normalizeBranches(data.branches) ?? {}),
    );
    const forkBranch = listedBranches.size === 1
      ? [...listedBranches][0]
      : undefined;

    const storageManager = StorageManager.open({
      as: identity,
      clientBuild: data.clientBuild ??
        { application: "runtime-client", gitSha: null },
      memoryHost,
      spaceHostMap: data.spaceHostMap,
      ...(data.branches !== undefined ? { branches: data.branches } : {}),
      ...(forkBranch !== undefined ? { forkBranch } : {}),
      // Host dogfood toggle (commonfabric.concurrentWatchRefresh): overlap
      // watch-refresh round trips up to a bounded window. Off unless the host
      // set it; the default is strict single-flight.
      settings: {
        experimentalConcurrentWatchRefresh:
          data.concurrentWatchRefresh === true,
      },
    });

    // Mirror the durability barrier to the page: `pending` is true while any
    // issued commit is still unconfirmed. The shell keeps the latest value and
    // consults it from its beforeunload handler, so a reload with unconfirmed
    // writes prompts the user instead of silently dropping them.
    storageManager.subscribePendingCommits((pending) => {
      postToClient({
        type: NotificationType.PendingWritesChanged,
        pending,
      });
    });

    let homePieces: PiecesController | undefined = undefined;
    let processor: RuntimeProcessor | undefined = undefined;
    // Everything below goes through the browserWorker preset: host-decided
    // data via the params mapper, plus this worker's declared deltas (the
    // postMessage bridges for console/navigate/piece/errors).
    const runtime = new Runtime(runtimePresets.browserWorker({
      ...browserWorkerParamsFromInitializationData(
        data,
        storageManager,
        telemetry,
        memoryHost,
      ),
      consoleHandler: ({ metadata, method, args }) => {
        postToClient({
          type: NotificationType.ConsoleMessage,
          metadata,
          method,
          args: args.map((arg) => toConsoleDebugValue(arg)),
        });
        return args;
      },

      navigateCallback: (target) => {
        const link = parseLink(target.getAsLink()) as NormalizedFullLink;
        postToClient({
          type: NotificationType.NavigateRequest,
          targetCellRef: link,
        });
      },

      pieceCreatedCallback: (piece) => {
        const writeContext = runtime.getWriteDebugContext();
        // Register the piece in its own space's list. The piece goes to the
        // controller serving its space, when there is one. Otherwise it goes
        // to the home controller.
        const pieces = (piece.space && processor?.piecesFor(piece.space)) ??
          homePieces;
        if (!pieces) return;
        void runtime.withWriteDebugContext(
          writeContext,
          () => pieces.add([piece]),
        ).catch((e: unknown) => {
          console.error(
            "[RuntimeProcessor] Failed to add created piece:",
            {
              error: e instanceof Error ? e.message : e,
            },
          );
        });
      },

      errorHandlers: [postContextualRuntimeError],
    }));

    assertServerExecutionPostureAgreement(data.experimental, runtime);

    // The check fans out to the default host and every seeded one, so it
    // answers at the pace of the slowest of them. The reply does not wait for
    // it: storage reconnects with its own backoff, and a host that stays
    // unreachable is reported below. The check cannot reject on its own; a
    // rejection is treated as an unreachable host all the same.
    //
    // `memoryUrl` is not checked. The check asks each host for `/_health`,
    // which a memory router does not serve, and the Memory socket reconnects
    // to that host with the same backoff as to any other.
    const health = runtime.healthCheck().then(
      (healthy) => healthy,
      () => false,
    );
    if (data.awaitHealth === true && !await health) {
      throw new Error(unreachableHostMessage(data));
    }

    // Allow the worker to acknowledge initialization immediately. Consumers
    // that need storage/piece convergence should call `synced()`.
    homePieces = new PiecesController(session, runtime);

    processor = new RuntimeProcessor(
      runtime,
      homePieces,
      space,
      identity,
      telemetry,
      securityContextFrom(data, identity.did()),
      clients,
      ipcSizes,
    );
    processor.#health = health;
    processor.#awaitedHealth = data.awaitHealth === true;
    if (!processor.#awaitedHealth) {
      // Nothing between the check and the return awaits, so the host has its
      // reply, and its error listener in place, before this notice can go
      // out. An `await` added on that path would reorder the two.
      const built = processor;
      void health.then((healthy) => {
        if (healthy || built.#isDisposed) return;
        for (const client of clients()) {
          client.post({
            type: NotificationType.ErrorReport,
            code: RuntimeErrorCode.HostUnreachable,
            message: unreachableHostMessage(data),
          });
        }
      });
    }
    // InitializationData crosses postMessage with no runtime validation, so a
    // typo'd host config or version-skewed peer must fail CLOSED, not open:
    // any present-but-unknown value becomes "deny". A host that declares
    // neither field gets the shell's posture: the default display ceiling,
    // and no author declassification (spec §8.10.6).
    processor.#renderDeclassificationPolicy =
      normalizeRenderDeclassificationPolicy(
        data.renderDeclassificationPolicy ?? "deny",
      );
    processor.#configureRenderCeiling(
      renderCeilingFor(
        data.renderConfidentialityCeiling,
        renderAudienceOf(runtime, identity),
      ),
    );
    processor.#intentOutcomeCancel = subscribeEventAttentionNotifications(
      runtime,
      undefined,
      (notification) => {
        for (const client of clients()) client.post(notification);
      },
    );
    // The home-space site table carries space-to-host hints, which the
    // runtime reads as its live host lookup. A seeded route or earlier hint
    // can reject an entry. A default-host provider is provisional. Failures
    // here must not block worker boot.
    processor.watchSiteTable();
    // The delegations Home records for the user's profiles, started here
    // and never awaited: a stalled Home read must not keep the worker from
    // acknowledging its start. A profile space opened before they are held,
    // by the preload below among others, opens on the key's own grant, and
    // the storage manager reopens that session once its chain arrives.
    runtime.loadProfileDelegations().catch((error) => {
      console.warn(
        "[RuntimeProcessor] Could not load the profile delegations:",
        error,
      );
    });
    try {
      processor.#profilePreloadCancel = preloadProfiles(runtime);
    } catch (error) {
      console.warn("[RuntimeProcessor] Could not preload profiles:", error);
    }
    return processor;
  }
}

/**
 * The ref a client receives for `resolved`, a cell resolved for it, with the
 * schema it reads the cell through.
 */
function resolvedCellRef(resolved: Cell<unknown>): CellRef {
  const ref = createCellRef(resolved);
  if (
    ref.schema && typeof ref.schema === "object" &&
    !Array.isArray(ref.schema)
  ) {
    ref.schema = resolveExternalRootRefForStructure(ref.schema);
  }
  const raw = (resolved as Cell<unknown> & {
    getRaw?: (options: { lastNode: "value" }) => unknown;
  }).getRaw?.({ lastNode: "value" });
  if (isSqliteDbRefValue(raw)) {
    const schema = ref.schema && typeof ref.schema === "object" &&
        !Array.isArray(ref.schema)
      ? ref.schema
      : { type: "object" as const };
    ref.schema = { ...schema, asCell: ["sqlite"] as const };
  }
  return ref;
}
