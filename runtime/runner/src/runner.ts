import {
  convertibleJsFromFabricValue,
  debugStr,
  fabricFromConvertibleJsValue,
  FabricInstance,
  type FabricValue,
  hashOf,
  hashStringOf,
  isDeepFrozen,
  isFabricPlainObject,
  isKeyableObjectOrArray,
  isWalkableObjectOrArray,
  refuseFabricInstance,
  valueEqualByWalk,
} from "@commonfabric/data-model";
import { type ACL, aclDocId } from "@commonfabric/memory/acl";
import { pathsOverlap } from "@commonfabric/memory/v2/path";
import { BoundedKeyMap } from "@commonfabric/collections/cache";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { getLogger } from "@commonfabric/logger";
import { backtickQuote } from "@commonfabric/text/markdown";
import { utf8Compare } from "@commonfabric/text/utf8";

import {
  localReadFailure,
  requireLocalReadCondition,
  restrictToLocalReads,
  usesLocalReads,
  validateLocalReadBasis,
} from "./storage/local-read-policy.ts";
import {
  type AmbiguousDescription,
  type NumberedCell,
  numberedCells,
  type RenumberedCell,
} from "./cause-assignment.ts";
import { keepRefusedArgumentSlots } from "./refused-argument-slots.ts";
import {
  compareStoredSetupBuild,
  describeHold,
  PieceStateMovedError,
  readStoredSetupBuild,
  type StoredSetupBuild,
  storedSetupBuildOf,
} from "./stored-setup-build.ts";
import { STORED_ARGUMENT_SCHEMA_REFUSAL } from "./stored-argument-refusal.ts";
import {
  type StagedArgument,
  storedArgumentSlotIssues,
  storedArgumentValidationIssue,
} from "./stored-argument-validation.ts";
import { viewNodeId } from "./view-replication.ts";

export {
  isStoredArgumentSchemaRefusal,
  STORED_ARGUMENT_SCHEMA_REFUSAL,
} from "./stored-argument-refusal.ts";
import {
  isObjectNotArray,
  isObjectOrArray,
  isPlainObject,
} from "@commonfabric/js-values/types";

import { isAliasBinding } from "./alias-binding.ts";
import { runInFrameContext } from "./builder/frame-context.ts";
import { instanceNameOfPartialCause } from "./builder/instance-name.ts";
import {
  patternFromFrame,
  popFrame,
  pushFrameFromCause,
  resultLoadSchemaFor,
} from "./builder/pattern.ts";
import { settleSpaceAccessChanges } from "./builder/space-access-change.ts";
import {
  type CellScope,
  type DerivedInternalCellDescriptor,
  type FabricExecValue,
  type Frame,
  isModule,
  isPattern,
  type JSONSchema,
  type JSONSchemaObj,
  JSONValue,
  type Module,
  NAME,
  type Node,
  type NodeFactory,
  type Pattern,
  UI,
  type UnsafeBinding,
} from "./builder/types.ts";
import {
  type AddCancel,
  type Cancel,
  type DeferredCancelOwnership,
  useCancelGroup,
  useDeferredCancelOwnership,
} from "./cancel.ts";
import {
  type Cell,
  cellBinding,
  cellRuntime,
  cellScopeKeyIdentity,
  cellTx,
  cellUsesLocalReads,
  createCell,
  internCellLinkSchema,
  isCell,
  recordWriteDestinationPolicyInput,
  schemaCellScope,
  syncCellForIdentity,
} from "./cell.ts";
import {
  ContextualFlowControl,
  resolveExternalRootRefForStructure,
} from "./cfc.ts";
import {
  recordNewDocumentProtectedDefaults,
  recordNewProtectedDefaults,
} from "./cfc/default-initialization.ts";
import {
  CFC_POLICY_MANIFEST_DOC_SCHEMA,
  CFC_POLICY_MANIFEST_ID_PREFIX,
  cfcPolicyManifestDocId,
  collectModulePolicyDigests,
} from "./cfc/policy.ts";
import {
  recordCapturedArgumentFields,
  recordReferencedArgumentFields,
  recordReplayedArgumentSlots,
} from "./cfc/reference-initialization.ts";
import { STATIC_READ_TARGET_READ } from "./cfc/static-read-target-read.ts";
import {
  flowJoinObservationsOf,
  servedRunActsForNoOne,
} from "./cfc/prepare.ts";
import { cfcSchemaEntries } from "./cfc/schema-label-view.ts";
import { cfcSchemaWithInheritedDefs } from "./cfc/schema-refs.ts";
import { spaceReaderRole } from "./cfc/space-membership.ts";
import { isTrustedGesture } from "./cfc/ui-contract.ts";
import { findAndInlineDataUriLinks } from "./data-uri.ts";
import { documentLoad } from "./document-readiness.ts";
import { type EntityKind, entityKindOfIdString } from "./entity-kind.ts";
import { inSpaceRootCause } from "./in-space-root-cause.ts";
import {
  MAX_PATH_RESOLUTION_LENGTH,
  readStoredReference,
  resolveLink,
} from "./link-resolution.ts";
import { FILTER_INPUT_SCHEMA } from "./builtins/filter.ts";
import { FLATMAP_INPUT_SCHEMA } from "./builtins/flatmap.ts";
import {
  listCoordinatorPlan,
  listElementResultCell,
  listMembershipRead,
} from "./builtins/list-coordinator-plan.ts";
import { MAP_INPUT_SCHEMA } from "./builtins/map.ts";
import {
  areNormalizedLinksSame,
  createSigilLinkFromParsedLink,
  declaresOpaqueReference,
  getDerivedInternalCell,
  getDerivedInternalCellLink,
  getMetaCell,
  getMetaLink,
  isCellLink,
  isSigilLink,
  isWriteRedirectLink,
  KeepAsCell,
  type NormalizedFullLink,
  parseLink,
  toMemorySpaceAddress,
} from "./link-utils.ts";
import {
  isRawBuiltinResult,
  type RawBuiltinReturnType,
  type RawNodeCause,
} from "./module.ts";
import {
  nodeBindingInputsWeight,
  NodeBindingMemo,
  type NodeBindingSubjectMember,
} from "./node-binding-memo.ts";
import { hasInlineCellScheme } from "./immutable-cell.ts";
import { runtimeOwnedStoreOwnerKey } from "./cfc/runtime-owned-stores.ts";
import { writeResultSchemaMeta } from "./result-schema-meta.ts";
import {
  canResolveScopeKey,
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
} from "@commonfabric/memory/v2";
import { forEachSubschema } from "@commonfabric/data-model-schema/schema-walk";
import { speculationRunContextOf } from "./speculation/overlay-destination.ts";
import {
  navigateEventContextFromRunInfo,
  navigateEventContextOf,
  setNavigateEventContext,
} from "./builtins/navigate-context.ts";
import { opInputsDocKey } from "./builtins/op-pattern-ref.ts";
import {
  delegatedCarriageOf,
  markScopedDefaultSeed,
  requireWaveAcceptance,
  type SupersededOutput,
  waveRunContextOf,
  waveSettlementOf,
} from "./executor/wave.ts";
import { RUNNER_ACCEPTANCE_EFFECT_KIND } from "./executor/runner-acceptance.ts";
import {
  causalFormOfBinding,
  findAllWriteRedirectCells,
  opaqueArgumentKeys,
  sendValueToBinding,
  unwrapOneLevelAndBindToDoc,
} from "./pattern-binding.ts";
import {
  closeDelegationsFor,
  type EdgeStamps,
  type StampedEdges,
} from "./module-delegations.ts";
import {
  emptyPieceSourceRecord,
  PatternManager,
  type PieceSourceRecord,
  type PreparedSourceUpdate,
} from "./pattern-manager.ts";
import {
  pieceSourceTransitions,
  type SuccessionTransition,
} from "./succession-replay.ts";
import {
  isCellResultForDereferencing,
  snapshotQueryResult,
} from "./query-result-proxy.ts";
import type { CommitRetryPullFailure, Runtime } from "./runtime.ts";
import {
  type Action,
  type EventHandler,
  ignoreReadForScheduling,
} from "./scheduler.ts";
import {
  deriveEventKey,
  handlingReceiptLink,
} from "./scheduler/event-identity.ts";
import { entityKey, entityNameKey } from "./scheduler/keys.ts";
import { CooperativeYield } from "./scheduler/cooperative-yield.ts";
import {
  InSpaceTargetUnresolved,
  RetryImmediately,
} from "./scheduler/retry-immediately.ts";
import { getContentAddressedSchemasConfig } from "./schema-doc-config.ts";
import {
  isSchemaMismatchError,
  isUnresolvedInputError,
} from "./schema-view.ts";
import { rendererVDOMSchema } from "./schemas.ts";
import { combineOptionalSchema } from "./traverse.ts";
import { retainTransaction } from "./transaction-hold.ts";
import { flattenBuilderArtifacts } from "./storage-preflight.ts";
import {
  setCfcImplementationIdentity,
  setCfcTrustSnapshot,
  TransactionWrapper,
} from "./storage/extended-storage-transaction.ts";
import {
  getDirectTransactionReadActivities,
  getTransactionReadActivities,
  getTransactionWriteDetails,
} from "./storage/transaction-inspection.ts";
import {
  type CommitError,
  type IExtendedStorageTransaction,
  type IStorageSubscription,
  type MemorySpace,
  type Result,
  toThrowable,
  type UnexaminedAbsence,
  type Unit,
  type URI,
} from "./storage/interface.ts";
import {
  internalVerifierRead,
  isDurableReadTx,
  linkResolutionProbe,
  machineryRead,
  markDurableReadTx,
  schedulerDependencyRead,
  writeDestinationRead,
} from "./storage/reactivity-log.ts";
import {
  isCfcEnforcementRejection,
  isConflictRejection,
  isDeadDependencyRejection,
  isPermanentAuthorizationRefusal,
  isStaleReadConflict,
  isStorageTransactionInconsistent,
} from "./storage/rejection.ts";
import { transactionFailureMessage } from "./storage/transaction-errors.ts";

import "./builtins/index.ts";

import { runInActionExecution } from "./builder/action-context.ts";
import {
  getArtifactEntryRef,
  getPatternProgram,
  getPatternSourcePath,
  isTrustedBuilderArtifact,
  resolveOriginal,
  resolveProducerEntryRef,
} from "./builder/pattern-metadata.ts";
import { classifyPieceOriginString } from "./piece-origin-kind.ts";
import {
  getPieceReconciliation,
  type PieceReconciliation,
} from "./piece-reconciliation.ts";
export {
  getPieceReconciliation,
  type PieceReconciliation,
  type PieceReconciliationOutcome,
  type PieceReconciliationReason,
} from "./piece-reconciliation.ts";
import {
  normalizePatternSource,
  PATTERNS_ROUTE_PREFIX,
  SYSTEM_PATTERN_SOURCE_SCHEME,
  systemPatternSource,
} from "./pattern-source-scheme.ts";
import {
  resolveBuiltinImplementationIdentity,
  resolvePolicyFacingImplementationIdentity,
} from "./cfc/implementation-identity.ts";
import {
  localRefTarget,
  relaxDefaultedRequired,
  validateSchemaValue,
} from "./cfc/schema-sanitization.ts";
import {
  CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE,
  CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE,
  CFC_STRUCTURAL_PROVENANCE_SETUP_PROJECTION,
  type CfcDocumentAddress,
  type ImplementationIdentity,
  runtimeWritePolicyAuthorization,
  type TrustSnapshot,
} from "./cfc/types.ts";
import {
  MODULE_SUCCESSION_MOVES,
  MODULE_SUCCESSION_RULES,
  type ModuleDelegationMap,
  prepareSourceClosureVerification,
  readVerifiedSourceClosure,
} from "./compilation-cache/cell-cache.ts";
import { createRef } from "./create-ref.ts";
import {
  diffAndUpdate,
  initializeScopedArgumentSlots,
  scopedArgumentInitializationTargets,
  sessionScopedArgumentKeys,
} from "./data-updating.ts";
import { getVerifiedProvenance } from "./harness/verified-provenance.ts";
import { bringUpHomeRootForRefusedWrite } from "./home-root.ts";
import { setResultCell } from "./result-utils.ts";
import {
  describePatternOrModule,
  extractDefaultValues,
  foldStoredArgumentSlots,
  mergeSchemaDefaults,
  sanitizeDebugLabel,
  setRunnableName,
} from "./runner-utils.ts";
import { normalizeSandboxResult } from "./sandbox/result-normalization.ts";
import {
  isCellScope,
  narrowestScope,
  normalizeCellScope,
  scopeRank,
} from "./scope.ts";
import type { SigilLink } from "./sigil-types.ts";
import { toURI } from "./uri-utils.ts";
import {
  asPatternIdentityRef,
  META_LINK_FIELDS,
  rawMetaWriteAuthorization,
} from "./meta-seam.ts";
export {
  extractDefaultValues,
  mergeObjects,
  mergeSchemaDefaults,
  schemaAcceptsOpaqueCellValue,
  schemaHasDefaultValue,
} from "./runner-utils.ts";
export { validateAndCheckReactives } from "./sandbox/result-normalization.ts";

const logger = getLogger("runner", { enabled: true, level: "warn" });
const triggerFlowLogger = getLogger("runner.trigger-flow", {
  enabled: true,
  level: "warn",
  logCountEvery: 0,
});

/**
 * How many prepared/stopped result shortcuts one runner keeps. Sized well
 * above any plausible number of simultaneously live pieces, so the bound is
 * reached only by a pattern churning through results it will not revisit.
 */
const RESULT_SHORTCUT_LIMIT = 4096;

/**
 * How many node bindings of each kind one runner holds. A resume pre-sync
 * plans every node of a piece's tree before any of them is instantiated,
 * and a binding is held from the first plan of its node for every later
 * plan of it, across a load and past it; the bound is sized for a tree of
 * several hundred nested instances. Past it the least recently used
 * binding is dropped, and computed again by whichever plan asks for it
 * next.
 */
const NODE_BINDING_LIMIT = 65_536;

/**
 * The most weight the held node bindings of one kind have between them, in
 * characters: those of each binding's key, and of its inputs document or,
 * for a pattern node, {@link BOUND_CHILD_NODE_WEIGHT} for each node of its
 * bound child. An inputs document carries a link, its schema as a
 * reference, for every input it holds.
 */
const NODE_BINDING_WEIGHT_LIMIT = 256 * 1024 * 1024;

/**
 * What one node of a pattern node's bound child counts toward
 * {@link NODE_BINDING_WEIGHT_LIMIT}. Binding a child copies each of its
 * nodes along the paths that hold an alias and shares the rest, schemas
 * among it, with the pattern it was bound from, so the copy is not measured
 * but taken to be a few thousand characters a node.
 */
const BOUND_CHILD_NODE_WEIGHT = 4096;

/**
 * Presence probes `Runner.#patternToNameBeforeRun` may spend before it stops
 * looking and holds the run for a name-sync. Each probe is one read of the
 * local replica, so the budget bounds the walk's cost and not its verdict: a
 * spent budget reads as absent, and the run pays one name-sync it may not
 * have needed. A wide argument — one whose links, and the values behind
 * them, fan out past the budget within the walk's depth — is therefore held
 * even when its whole family is local. A cached shortcut for that piece skips
 * the probes only while its pattern identity matches the run. Eviction or
 * replacement by another pattern can cause another probe and hold. The walk
 * follows links in a linked document's value because the name-sync's
 * argument-link-target wave warms them; a missed absence costs a conflicting
 * first commit, and a spurious hold costs a re-sync the client answers from
 * coverage it already has. The gate logs a spent budget so a wide piece
 * held for it is diagnosable.
 */
const NAMING_PROBE_BUDGET = 256;

/**
 * The read metadata of `Runner.#documentPresent`, the presence probe that
 * decides whether a run of a piece, or a swap of one to another pattern, waits
 * for a name-sync (`Runner.#patternToNameBeforeRun`,
 * `Runner.#swapReadsAbsent`). It reads through a read-only transaction of its
 * own, and what it finds decides only when the run happens, never what it
 * computes. So it is a runtime-internal read, which neither schedules nor
 * taints, and which a runtime read ceiling does not measure: a document whose
 * value the ceiling withholds is on the replica all the same, and the run's
 * own reads of it are the reads the ceiling governs.
 */
const PRESENCE_PROBE_READ = {
  ...ignoreReadForScheduling,
  ...internalVerifierRead,
};

/**
 * How many times a named piece's run starts again after its start transaction
 * is refused retryably, matching the bound `Runtime.editWithRetry()` puts on
 * any other retrying writer, and how many times a piece's instantiation runs
 * again after its commit loses its basis to concurrent writes or claims absent
 * successive layers of documents. Each attempt waits for the refusal's
 * catch-up first, so the bound caps a basis that keeps moving, or a chain of
 * links each reaching a document not yet loaded, rather than a spin.
 */
const PIECE_RUN_START_MAX_RETRIES = 5;

/**
 * The ids of the documents whose basis moved, as a commit refusal names them:
 * a stale-read conflict's documents, or a local inconsistency's. Any other
 * refusal names none.
 */
const refusedDocumentIds = (error: CommitError): unknown[] => {
  if (isStorageTransactionInconsistent(error)) {
    return [(error as { address?: { id?: unknown } }).address?.id];
  }
  if (!isStaleReadConflict(error)) return [];
  const { conflict, conflicts } = error as {
    conflict?: { of?: unknown };
    conflicts?: readonly { of?: unknown }[];
  };
  return [conflict?.of, ...(conflicts ?? []).map((entry) => entry?.of)]
    .filter((id) => id !== undefined);
};

const isPolicyManifestId = (id: unknown): boolean =>
  typeof id === "string" && id.startsWith(CFC_POLICY_MANIFEST_ID_PREFIX);

/**
 * Whether a commit refusal names a module-policy manifest document among the
 * documents whose basis moved. A manifest is content-addressed and never
 * rewritten, so such a refusal is the transaction's own install meeting a
 * manifest another participant installed first, and once the replica has
 * caught up the install reads it as present and writes nothing.
 */
const refusalNamesPolicyManifest = (error: CommitError): boolean =>
  refusedDocumentIds(error).some(isPolicyManifestId);

/**
 * Whether every document a commit refusal names is a module-policy manifest,
 * which is a lost install ({@link refusalNamesPolicyManifest}) and nothing
 * else. A refusal that also names other documents is a stale read over them,
 * whatever the manifest beside them.
 */
const refusalNamesOnlyPolicyManifests = (error: CommitError): boolean => {
  const ids = refusedDocumentIds(error);
  return ids.length > 0 && ids.every(isPolicyManifestId);
};

/**
 * Whether a commit refusal is a stale confirmed read whose every conflicting
 * read claimed its document absent: each read is at seq `0`, the basis a
 * replica records for a document it holds no revision of. The transaction
 * read documents its replica had not loaded, or had loaded before anything
 * was written there, and once the catch-up has loaded them a fresh run reads
 * them as present. A refusal that names any read at a later seq is a stale
 * read over a revision another writer moved past, and one whose conflicts
 * carry no seq is not known to be either.
 */
const refusalClaimsOnlyAbsence = (error: CommitError): boolean => {
  if (
    error.name !== "ConflictError" ||
    !error.message.startsWith("stale confirmed read")
  ) {
    return false;
  }
  const conflicts = error.conflicts ?? [];
  return conflicts.length > 0 && conflicts.every(({ seq }) => seq === 0);
};

/**
 * The documents a commit refusal names, each keyed by its space, scope and
 * id, so that a later refusal claiming absent only documents an earlier
 * catch-up loaded can be told from one that reached documents not yet
 * loaded.
 */
const conflictKeys = (error: CommitError): string[] =>
  error.name === "ConflictError"
    ? (error.conflicts ?? []).map(({ space, of, scope }) =>
      entityNameKey({ space, id: of, scope })
    )
    : [];

/**
 * The failure a piece start reports when the catch-up of a refusal it would
 * otherwise retry could not load documents the retry reads. `refused` says
 * which start was refused and how, and the cause is the reason each load
 * gave.
 */
const catchUpLoadFailure = (
  refused: string,
  unloaded: readonly CommitRetryPullFailure[],
): Error =>
  new Error(
    `${refused}, and its catch-up could not load ` +
      unloaded.map(({ id }) => id).join(", "),
    {
      cause: unloaded.length === 1
        ? unloaded[0].error
        : new AggregateError(unloaded.map(({ error }) => error)),
    },
  );

/**
 * What a piece's instantiation may still recover once an earlier attempt's
 * refused commit was recovered, while rounds remain: another stale read, or
 * another refusal claiming documents absent ({@link refusalClaimsOnlyAbsence})
 * when it names a document no earlier round's catch-up loaded. Any other
 * refusal is terminal.
 */
type InstantiationRetry = {
  /** Rounds the retry may still take, over stale reads and absences alike. */
  readonly roundsLeft: number;

  /** The documents earlier rounds loaded, as {@link conflictKeys} names. */
  readonly loaded: ReadonlySet<string>;
};

/**
 * The digests of the module policies a run of `pattern` can install, which
 * are those its schemas name, its nodes' and its nested patterns' included.
 */
const modulePolicyDigestsOf = (pattern: Pattern): Set<string> => {
  const digests = new Set<string>();
  const seen = new Set<Pattern>();
  const visit = (current: Pattern): void => {
    if (seen.has(current)) return;
    seen.add(current);
    collectModulePolicyDigests(current.argumentSchema, digests);
    collectModulePolicyDigests(current.resultSchema, digests);
    for (const cell of current.derivedInternalCells ?? []) {
      collectModulePolicyDigests(cell.schema, digests);
    }
    for (const { module } of current.nodes) {
      collectModulePolicyDigests(module.argumentSchema, digests);
      collectModulePolicyDigests(module.resultSchema, digests);
      if (module.type === "pattern" && isPattern(module.implementation)) {
        visit(module.implementation);
      }
    }
  };
  visit(pattern);
  return digests;
};

type InternalCellDescriptor = {
  partialCause: JSONValue;

  /**
   * Entity kind of the materialized cell's id. Part of the manifest match
   * key alongside `partialCause`: a kind flip across pattern versions must
   * re-materialize the cell under its new id rather than reuse the old link.
   */
  kind?: EntityKind;

  link: SigilLink;
};

type StartAttempt = {
  readonly lifecycleEpoch: number;
  readonly generationsByDoc: Map<string, number>;
  readonly preResolutionStopKeys: Set<string>;

  /** Parent demand and synchronization context for a retained child. */
  readonly options?: Pick<
    RunnerRunOptions,
    "parentPieceRootId" | "awaitSyncBeforeInitialRun"
  >;

  // The result this attempt resolved to, which a link start only learns by
  // following the link, by its key and by its address.
  targetKey?: `${MemorySpace}/${ScopeKey}/${URI}`;
  targetLink?: NormalizedFullLink;
  // The exact registration THIS attempt's `#startCore()` created, when it
  // created one. A walk can also report success for a registration it did
  // NOT create (doStart's already-started returns, including the
  // mid-resume re-check) — a COMPETING start can install into a registry
  // the caller emptied, with no stop and so no generation bump to witness
  // it. A caller that hands a registration to an ownership it holds must
  // hand off THIS one, never merely whatever `cancels` holds at claim
  // time (the catch-up recovery does so).
  installedRegistration?: Cancel;
  // The attempt's outcome, which a concurrent start of the same doc joins
  // instead of running a second resolution pipeline. Assigned by start() once
  // the pipeline promise exists.
  settled?: Promise<boolean>;
  // The settlements of the commits the graphs this attempt installed made of
  // their setup writes, for `startWithCommit()`. Recorded on the attempt
  // rather than by document, so a caller that joins the attempt late, or one
  // whose start followed a link to the piece, finds them all the same.
  instantiationCommits?: PieceInstantiationSettlement[];
  // The pattern keys this attempt has read inherited authority for. The walk
  // runs again from the top after the read, and must not read again for a
  // grant the durable metadata does not carry.
  authorityReadFor?: Set<string>;
  // What every caller of this attempt asked for it for, when each asked for
  // the same passing reason: to deliver an event (`RunnerStartOptions.forEvent`)
  // or to answer a read (`RunnerStartOptions.forRead`). A caller that joins the
  // attempt for any other reason clears it.
  onlyFor?: TransientStartPurpose;
  // The work the attempt's instantiation waits for and has not yet waited for
  // (`RunnerStartOptions.instantiateAfter`), its callers' and its joiners'.
  readonly instantiateAfter: Promise<unknown>[];
};

/** Options of `Runner.start()` and `Runner.startWithCommit()`. */
export type RunnerStartOptions = {
  /**
   * The start delivers an event: the stream the event was sent to has no
   * handler on this runtime, and starting its piece registers one. A piece
   * whose every start was such a start is one `Runner.releaseEventStart()`
   * may stop.
   */
  forEvent?: boolean;

  /**
   * The start answers a read: a client read reached a value the piece derives
   * and has not written, and the piece starts to derive it. A piece whose
   * every start was such a start is one `Runner.releaseReadStart()` may stop.
   * A start with `forEvent` as well is an event's.
   */
  forRead?: boolean;

  /**
   * Work the start waits for before it instantiates the piece's graph. The
   * start's own loads, of the piece's root, its pattern, and the documents
   * the pattern reads, run while this is under way. A piece that is running
   * once this settles, such as a child that a graph this work started set
   * up, is not instantiated again. A start that waits for it fails with its
   * rejection, installing nothing. A call that joins a start in flight for
   * the same document adds this to what that start waits for, unless it has
   * instantiated the piece already.
   */
  instantiateAfter?: Promise<unknown>;
};

/** What a start was asked for, when it was asked for one passing reason. */
type TransientStartPurpose = "event" | "read";

/**
 * A running piece whose every start was asked for one passing reason, which
 * `Runner.releaseEventStart()` or `Runner.releaseReadStart()` may stop.
 */
type TransientStart = {
  /** What every start of the piece was asked for. */
  readonly purpose: TransientStartPurpose;

  /** The registration the start installed. */
  readonly registration: PieceRegistration;

  /** The piece's result document. */
  readonly link: NormalizedFullLink;

  /** Where an event's start falls in the runner's count of event starts. */
  readonly sequence: number;
};

/**
 * What `schemaWithEventSlotAsStream()` returned for each deep-frozen handler
 * argument schema, by that schema.
 */
const eventSlotAsStreamSchemas = new WeakMap<object, JSONSchema>();

/**
 * `schema` with a handler's `$event` slot declared as a stream: what a
 * handler node's bound inputs are synced under at start, where the slot
 * holds the stream link rather than an event. Declared so, the slot's
 * document is not loaded under the event schema the link carries; the
 * stream is named whole beside the plan (`#cellsNodePlanReads`).
 *
 * The result is the interned schema, and one handler schema gets the same
 * one on every call: each plan of a handler node attaches it to its inputs
 * cell, which interns what it is given, and a schema built per plan would be
 * hashed whole per plan. A schema declaring an `$event` slot is interned as a
 * cell interns one (`internCellLinkSchema()`), which deep-freezes it in place
 * unless it holds a value read out of a cell.
 */
export function schemaWithEventSlotAsStream(
  schema: JSONSchema | undefined,
): JSONSchema | undefined {
  if (!isObjectOrArray(schema) || !isObjectOrArray(schema.properties)) {
    return schema;
  }
  if (!Object.hasOwn(schema.properties, "$event")) return schema;
  // A result is kept only for a deep-frozen schema, which cannot change
  // under it.
  internCellLinkSchema(schema);
  const keep = isDeepFrozen(schema);
  const remembered = keep ? eventSlotAsStreamSchemas.get(schema) : undefined;
  if (remembered !== undefined) return remembered;
  const required = Array.isArray(schema.required)
    ? schema.required.filter((key) => key !== "$event")
    : undefined;
  const declared = internCellLinkSchema({
    ...schema,
    properties: { ...schema.properties, $event: { asCell: ["stream"] } },
    ...(required !== undefined && { required }),
  });
  if (keep) eventSlotAsStreamSchemas.set(schema, declared);
  return declared;
}

// The debug-name builders reuse the action's already-computed
// `schedulerActionInstanceKey` as their uniquifying suffix instead of hashing
// the same links a second time (one hashOf per action creation, not two). The
// name stays per-instance-unique — same-named actions differ in links, so the
// suffix differs; differently-named actions differ in the prefix.
function schedulerRawActionName(
  rawTargetName: string,
  instanceKey: string,
): string {
  return `raw:${rawTargetName}:${instanceKey}`;
}

function schedulerJavaScriptActionName(
  actionName: string,
  instanceKey: string,
): string {
  return `action:${actionName}:${instanceKey}`;
}

function schedulerActionLinkIdentity(link: NormalizedFullLink) {
  return {
    space: link.space,
    id: link.id,
    scope: link.scope,
    path: link.path,
  };
}

/**
 * A source-location-INDEPENDENT, per-instance discriminator for a scheduler
 * action: a short hash of the action's `{ process, reads, writes }` cell links.
 * Two instances of the same hoisted op (e.g. one `lift` called twice) differ in
 * their reads/writes, so this distinguishes them; the links are reload-stable,
 * so it is too. Unlike `schedulerJavaScriptActionName`/`schedulerRawActionName`
 * it folds in NO source-derived name, so it is independent of `fn.src` and the
 * debug annotation. It is appended to the content-addressed action id
 * (`cf:module/<hash>:<symbol>:<instanceKey>`, `getSchedulerActionId`) so that the
 * per-symbol content address stays the implementation *fingerprint* while the
 * action id — the `actionStats` key and the durable observation key — stays
 * per-*instance*. Without it, N instances of one symbol collide on a single id.
 */
function schedulerActionInstanceKey(parts: {
  process?: NormalizedFullLink;
  reads?: readonly NormalizedFullLink[];
  writes?: readonly NormalizedFullLink[];
}): string {
  return hashOf({
    process: parts.process ? schedulerActionLinkIdentity(parts.process) : null,
    reads: (parts.reads ?? []).map(schedulerActionLinkIdentity),
    writes: (parts.writes ?? []).map(schedulerActionLinkIdentity),
  }).hashString.slice(0, 12);
}

function patternDefaultScope(pattern: Pattern): CellScope | undefined {
  return schemaCellScope(pattern.resultSchema) ?? pattern.defaultScope;
}

/**
 * Structural description of `value` for the durable `schema` metadata of the
 * receipt cell it is about to be written into: the root container kind, plus
 * the property names when that kind is a record. Returns `undefined` for a
 * value with no container kind of its own — a scalar, a `FabricSpecialObject`,
 * or a link, whose kind belongs to whatever it resolves to rather than to the
 * receipt.
 *
 * An immutable `snapshot:` or Fabric `data:` link is expanded on write, so the receipt holds that
 * value rather than a link to it. The description comes from the same
 * inlining, so it describes what is stored.
 *
 * This is DESCRIPTIVE — what this one receipt holds — and never a contract
 * bearing on anything written later. Description and authority cannot diverge
 * here, because the receipt's create-only mark means the value it describes is
 * the only value the document ever holds.
 *
 * The root kind is what lets a reader's selection become a fetch selector
 * instead of a filter applied after loading, since the same selection means
 * different things over a record and over an array. The property schemas are
 * left as `true` — everything is admissible at every position — which is what
 * keeps a link position honest: spelling one out means `asCell`, and `["cell"]`
 * asserts a writable handle on a document nothing can be written through.
 */
function receiptShapeSchema(value: unknown): JSONSchema | undefined {
  const stored = isCellLink(value) ? findAndInlineDataUriLinks(value) : value;
  if (isCellLink(stored)) return undefined;
  if (Array.isArray(stored)) return { type: "array" };
  if (!isPlainObject(stored)) return undefined;
  const properties: Record<string, JSONSchema> = {};
  for (const key of Object.keys(stored)) properties[key] = true;
  return { type: "object", properties };
}

/**
 * Records in `tx` an output `kind: "schema"` write-policy input for each
 * write-redirect link in `outputBinding`, on both the link and the document
 * it resolves to, with the part of `resultSchema` at the link's position in
 * the binding. Records nothing without a `resultSchema`, or for a position
 * the schema does not describe.
 *
 * @throws Error for a `FabricInstance` in the binding.
 */
export const recordOutputSchemaPolicyInputs = (
  tx: IExtendedStorageTransaction,
  runtime: Runtime,
  resultCell: Cell<any>, // used as the base for output bindings
  outputBinding: unknown,
  resultSchema: JSONSchema | undefined,
  schemaPath: readonly string[] = [],
): void => {
  if (resultSchema === undefined) {
    return;
  }

  // Sigil redirects only. `outputBinding` has been through
  // `unwrapOneLevelAndBindToDoc`, which turns this level's `$alias` bindings
  // into sigil links; a record still carrying `$alias` here belongs to a
  // nested pattern and names nothing at this level.
  if (isWriteRedirectLink(outputBinding)) {
    const bindingBase = resultCell.getAsNormalizedFullLink();
    const bindingLink = parseLink(outputBinding, bindingBase);
    // Output-redirect resolution is result-plumbing machinery
    // (machineryRead, same family as sendValueToBinding's walk): its reads
    // must not consume `*`-path membership templates (these resolve the
    // SAME redirects immediately before the send).
    const link = tx.runWithAmbientReadMeta(
      machineryRead,
      () =>
        resolveLink(
          runtime,
          tx,
          bindingLink,
          "writeRedirect",
        ),
    );
    const schema = schemaPath.length === 0
      ? resultSchema
      : ContextualFlowControl.getSchemaAtPath(resultSchema, [...schemaPath]);
    if (schema === undefined) {
      return;
    }
    for (const targetLink of [bindingLink, link]) {
      tx.recordCfcWritePolicyInput({
        kind: "schema",
        target: {
          space: targetLink.space,
          id: targetLink.id,
          scope: targetLink.scope,
          path: [...targetLink.path],
        },
        schema,
        schemaRole: "output",
      });
    }
    return;
  }

  if (Array.isArray(outputBinding)) {
    outputBinding.forEach((child, index) =>
      recordOutputSchemaPolicyInputs(
        tx,
        runtime,
        resultCell,
        child,
        resultSchema,
        [...schemaPath, String(index)],
      )
    );
    return;
  }

  // A `FabricInstance` is refused. `isObjectOrArray` admits one, and its enumerable
  // properties are empty, so descent would stop without reaching its codec
  // contents -- and a write-redirect link nested inside one would record no
  // `kind: "schema"` entry.
  //
  // Unlike the argument walks below, what that costs is not a hole: these
  // entries GRANT, so a missing one leaves a later write refused rather than
  // wrongly allowed, and the gap fails _closed_. The refusal is here because a
  // write refused far away for a reason nothing names is worse to diagnose
  // than a throw at the site that owes the work.
  //
  // Nothing reaches this in production today, de facto rather than by
  // construction.
  //
  // TODO(danfuzz): descend by codec-mediated traversal into instance state, at
  // which point this becomes a walk rather than a refusal.
  if (outputBinding instanceof FabricInstance) {
    refuseFabricInstance(
      outputBinding,
      "when recording output-schema policy inputs",
    );
  }

  // The refusal above has already returned for every `FabricInstance`, so this
  // walk never reaches one and the link test decides nothing a `FabricLink`
  // reaches. The two sibling walks below carry no such refusal, and ask the
  // keyable question instead.
  if (!isCellLink(outputBinding) && isWalkableObjectOrArray(outputBinding)) {
    for (const [key, child] of Object.entries(outputBinding)) {
      recordOutputSchemaPolicyInputs(
        tx,
        runtime,
        resultCell,
        child,
        resultSchema,
        [...schemaPath, key],
      );
    }
  }
};

const recordSchemaPolicyInputForLink = (
  tx: IExtendedStorageTransaction,
  link: NormalizedFullLink,
  schema: JSONSchema | undefined,
  schemaRole?: "output",
): void => {
  if (schema === undefined) {
    return;
  }
  tx.recordCfcWritePolicyInput({
    kind: "schema",
    target: {
      space: link.space,
      id: link.id,
      scope: link.scope,
      path: [...link.path],
    },
    schema,
    ...(schemaRole !== undefined && { schemaRole }),
  });
};

/**
 * Like `recordOutputSchemaPolicyInputs()`, for a raw builtin's output binding,
 * except that each link's schema is the one the link carries, or else the one
 * the link it resolves to carries.
 */
export const recordRawBuiltinBindingSchemaPolicyInputs = (
  tx: IExtendedStorageTransaction,
  runtime: Runtime,
  resultCell: Cell<any>, // used as the base for output bindings
  outputBinding: unknown,
): void => {
  // Sigil redirects only, as in recordOutputSchemaPolicyInputs.
  if (isWriteRedirectLink(outputBinding)) {
    const bindingBase = resultCell.getAsNormalizedFullLink();
    const bindingLink = parseLink(outputBinding, bindingBase);
    // Result-plumbing machinery, as in recordOutputSchemaPolicyInputs.
    const link = tx.runWithAmbientReadMeta(
      machineryRead,
      () =>
        resolveLink(
          runtime,
          tx,
          bindingLink,
          "writeRedirect",
        ),
    );
    const schema = bindingLink.schema ?? link.schema;
    recordSchemaPolicyInputForLink(tx, bindingLink, schema, "output");
    recordSchemaPolicyInputForLink(tx, link, schema, "output");
    return;
  }

  if (Array.isArray(outputBinding)) {
    outputBinding.forEach((child) =>
      recordRawBuiltinBindingSchemaPolicyInputs(
        tx,
        runtime,
        resultCell,
        child,
      )
    );
    return;
  }

  // TODO(danfuzz): same gap as `recordOutputSchemaPolicyInputs()` above: the
  // descent stops at a `FabricSpecialObject`, so a link inside a
  // `FabricInstance`'s codec contents records no policy input. Fails closed,
  // as there.
  if (!isCellLink(outputBinding) && isKeyableObjectOrArray(outputBinding)) {
    for (const child of Object.values(outputBinding)) {
      recordRawBuiltinBindingSchemaPolicyInputs(
        tx,
        runtime,
        resultCell,
        child,
      );
    }
  }
};

/**
 * The schema a raw builtin's output binding carries where the binding is
 * itself a write-redirect link, taken as
 * `recordRawBuiltinBindingSchemaPolicyInputs()` takes it, or `undefined` for
 * any other binding.
 */
export const schemaForRawBuiltinRootOutputBinding = (
  tx: IExtendedStorageTransaction,
  runtime: Runtime,
  resultCell: Cell<any>, // used as the base for output bindings
  outputBinding: unknown,
): JSONSchema | undefined => {
  // Sigil redirects only, as in recordOutputSchemaPolicyInputs.
  if (!isWriteRedirectLink(outputBinding)) {
    return undefined;
  }
  const bindingBase = resultCell.getAsNormalizedFullLink();
  const bindingLink = parseLink(outputBinding, bindingBase);
  // Result-plumbing machinery, as in recordOutputSchemaPolicyInputs.
  const link = tx.runWithAmbientReadMeta(
    machineryRead,
    () =>
      resolveLink(
        runtime,
        tx,
        bindingLink,
        "writeRedirect",
      ),
  );
  return bindingLink.schema ?? link.schema;
};

const resultForRawBuiltinOutputBinding = (
  result: unknown,
  outputBindingSchema: JSONSchema | undefined,
  builtinIdentity: ImplementationIdentity | undefined,
): unknown => {
  if (
    !isCell(result) ||
    outputBindingSchema === undefined ||
    builtinIdentity?.kind !== "builtin" ||
    builtinIdentity.builtinId !== "generateObject"
  ) {
    return result;
  }
  return result.asSchema(outputBindingSchema).getAsLink({
    includeSchema: true,
  });
};

const recordRawBuiltinResultSchemaPolicyInput = (
  tx: IExtendedStorageTransaction,
  result: unknown,
): void => {
  if (!isCell(result)) {
    return;
  }
  recordSchemaPolicyInputForLink(
    tx,
    result.getAsNormalizedFullLink(),
    result.schema,
    "output",
  );
};

/**
 * Whether `argumentLink` names a stand-in: the immutable document a pre-sync
 * builds from the inputs of an instance that has no stored argument.
 */
function isStandInArgument(
  argumentLink: NormalizedFullLink | undefined,
): boolean {
  return argumentLink !== undefined && hasInlineCellScheme(argumentLink.id);
}

/**
 * What decides a node's binding beside the node, its pattern and the two
 * links: the type of module the node resolved to, the registry name it
 * resolved from, and whether a bound link carries its schema as a reference.
 */
function bindingVariant(
  moduleType: Module["type"],
  moduleRefName: string | undefined,
): string {
  return `${moduleType}:${moduleRefName ?? ""}:${
    getContentAddressedSchemasConfig() ? "reference" : "inline"
  }`;
}

/**
 * The kind-free ids of a pattern's derived internal cells on `resultCell` — the
 * ids a manifest-blind binding conversion mints for a `partialCause` alias
 * (pattern-binding's descriptor-miss fallback), which is how the identity bind
 * renders such an alias. Cause-only by contract: the coordinates ARE the
 * position-derived identity, and nothing may read through them — where the
 * descriptor carries a kind, the data lives at the KINDED entity, so a read
 * here asks about bytes that are never there and ties the asking transaction to
 * replication state. {@link firstResolvedOutputRedirect} takes this set to
 * return such links parsed rather than resolved. The kind is omitted from the
 * mint on purpose: the hash preimage is kind-free, so one kindless mint per
 * descriptor names the id the fallback produces whatever the descriptor's kind
 * is.
 */
function causeOnlySpotIds(
  resultCell: Cell<any>,
  descriptors: Pattern["derivedInternalCells"],
): ReadonlySet<string> | undefined {
  if (descriptors === undefined || descriptors.length === 0) return undefined;
  const ids = new Set<string>();
  for (const descriptor of descriptors) {
    ids.add(
      getDerivedInternalCellLink(resultCell, {
        partialCause: descriptor.partialCause,
      }).id,
    );
  }
  return ids;
}

/**
 * Find the first write-redirect link within an output binding and return its
 * FULLY RESOLVED normalized link (`id` and `space` populated). The output spot
 * a pattern node writes through is reserved for that node, so its resolved
 * coordinates form a stable, position-derived, program-independent identity —
 * suitable as the cause for the node's result cell instead of hashing the
 * pattern object (which drags in the session-varying `program`). Returns
 * undefined if the binding contains no write redirect.
 *
 * A link whose id is in `causeOnlyIds` (a derived internal cell's kind-free
 * id — see {@link causeOnlySpotIds}) is returned PARSED, never resolved:
 * its coordinates are already the identity the caller wants, resolution of
 * a loaded spot stops there anyway (a stored plain link is not followed
 * under `writeRedirect`), and reading an absent one ties the scan to
 * replication state while kicking a doc pull nothing can satisfy — for a
 * kinded descriptor, the data lives at the KINDED entity and this id is
 * never written.
 *
 * Exported for tests only.
 */
export function firstResolvedOutputRedirect(
  runtime: Runtime,
  tx: IExtendedStorageTransaction,
  binding: unknown,
  baseCell: Cell<any>,
  causeOnlyIds?: ReadonlySet<string>,
): NormalizedFullLink | undefined {
  // Sigil redirects only, as in recordOutputSchemaPolicyInputs. A surviving
  // `$alias` record — most often a partialCause binding deferred to a child
  // level — names a derived internal cell of THAT level, never this node's
  // reserved result spot, so it contributes no redirect here. The walk below
  // steps over it and keeps scanning; the derived cells themselves are
  // collected from each pattern's own derivedInternalCells manifest.
  if (isWriteRedirectLink(binding)) {
    const bindingBase = baseCell.getAsNormalizedFullLink();
    const parsed = parseLink(binding, bindingBase);
    if (causeOnlyIds?.has(parsed.id)) return parsed;
    return resolveLink(runtime, tx, parsed, "writeRedirect");
  }
  if (Array.isArray(binding)) {
    for (const child of binding) {
      const found = firstResolvedOutputRedirect(
        runtime,
        tx,
        child,
        baseCell,
        causeOnlyIds,
      );
      if (found) return found;
    }
    return undefined;
  }
  // TODO(danfuzz): the descent stops at a `FabricSpecialObject`, so a
  // write-redirect link inside a `FabricInstance`'s codec contents is
  // invisible here. The caller then sees no redirect and silently skips the
  // sub-pattern's owned-cell pre-sync keyed off it.
  if (!isCellLink(binding) && isKeyableObjectOrArray(binding)) {
    for (const child of Object.values(binding)) {
      const found = firstResolvedOutputRedirect(
        runtime,
        tx,
        child,
        baseCell,
        causeOnlyIds,
      );
      if (found) return found;
    }
  }
  return undefined;
}

/**
 * A named instance that carries no child over: its name; where it was matched
 * by position, its positional cause and the child left at it; and whether the
 * parent's setup record says the pattern it last set up numbered the instance
 * differently from this runtime's build of that pattern.
 */
type UncarriedInstance = {
  name: string;
  legacyPartialCause?: JSONValue;
  // The child at `legacyPartialCause`, and whether another instance keeps it.
  atSpot?: { id: string; kept: boolean };
  recordDisagrees?: true;
};

/**
 * The named instances of `pattern` that `parent` has not yet run under their
 * names, with the parent's recorded manifest and `instanceChildren`, or
 * `undefined` when there are none, or when the parent's manifest records no
 * positional spot for any of them to carry a child over from.
 */
function pendingInstances(
  parent: Cell<any>,
  pattern: Pattern,
):
  | {
    pending: DerivedInternalCellDescriptor[];
    manifest: InternalCellDescriptor[];
    recordedChildren: Map<string, NormalizedFullLink>;
  }
  | undefined {
  const instances = (pattern.derivedInternalCells ?? []).filter((descriptor) =>
    descriptor.legacyPartialCause !== undefined
  );
  if (instances.length === 0) return undefined;
  const manifest = storedManifestOf(parent);
  if (recordedPositionalSpots(manifest).size === 0) return undefined;
  const recordedChildren = readInstanceChildren(parent);
  const recordedNames = recordedInstanceNames(manifest);
  const pending = instances.filter((descriptor) => {
    const name = instanceNameOfPartialCause(descriptor.partialCause);
    return name !== undefined && !recordedChildren.has(name) &&
      !recordedNames.has(name);
  });
  return pending.length === 0
    ? undefined
    : { pending, manifest, recordedChildren };
}

/**
 * Whether the child `child` of the parent `parent` is managed independently:
 * a child in a space of its own that owns its code and inputs, which it keeps
 * after its owner detaches it. Its parent resumes it rather than setting it
 * up.
 */
function resumesIndependently(child: Cell<any>, parent: Cell<any>): boolean {
  return child.space !== parent.space &&
    getPatternIdentityRef(child) !== undefined &&
    (getPatternSource(child) !== undefined ||
      getPieceSourceRevisions(child).length > 0);
}

/**
 * The partial cause a node's raw output binding names at this level, when it
 * is a single derived internal cell, and `undefined` otherwise.
 */
function nodeOutputPartialCause(outputs: unknown): JSONValue | undefined {
  if (!isAliasBinding(outputs)) return undefined;
  const alias = outputs.$alias;
  if ((alias.defer ?? 0) !== 0 || alias.path.length !== 0) return undefined;
  return alias.partialCause;
}

/**
 * The instance name a sub-pattern node's raw output binding carries, when the
 * node is a named instance, and `undefined` otherwise.
 */
function instanceNameOfNodeOutputs(outputs: unknown): string | undefined {
  return instanceNameOfPartialCause(nodeOutputPartialCause(outputs));
}

/**
 * Whether `partialCause` is one the pattern builder numbers by position: a
 * bare `{ $generated: N }`.
 */
function isPositionalPartialCause(partialCause: unknown): boolean {
  return isObjectNotArray(partialCause) &&
    typeof partialCause.$generated === "number" &&
    Object.keys(partialCause).length === 1;
}

/**
 * The description of a build a runtime has described, by pattern object and
 * by the identity it was described for: the record setup stamps as
 * `patternSetupBuild`, and the positional cells it was built from. A built
 * pattern is immutable, so each is computed once.
 */
const describedBuilds = new WeakMap<
  Pattern,
  Map<string, { record: StoredSetupBuild; cells: NumberedCell[] }>
>();

/**
 * What a start owes the setup stored on a piece, held against the build it
 * loaded (`Runner.#storedSetupVerdict`): nothing, where they agree; a
 * repair, where re-staging the internal cells and result projection puts
 * them in agreement; or a hold, where re-staging would read a cell holding
 * state as another cell's, so the stored setup is left as it is.
 */
interface StoredSetupVerdict {
  owed: "nothing" | "repair" | "hold";

  /** The cells holding state that moved, where the verdict is a hold. */
  moved: RenumberedCell[];

  /**
   * The descriptions of cells holding state the pairing by order could not
   * match across the two builds, where the verdict is a hold.
   */
  ambiguous: AmbiguousDescription[];

  /**
   * Whether a record of the pattern's identity decided the verdict. One
   * stamped for it proves a setup of this version ran over the document.
   */
  recorded: boolean;

  /**
   * Whether the stored manifest lacks a derived internal cell of the build:
   * with no record of the version, the sign that no setup for it ran over
   * the document.
   */
  lacks: boolean;
}

/**
 * The children a parent's `instanceChildren` meta records, by instance name:
 * for each, the child that named instance runs in place of the one at its own
 * spot. The meta is a list of `{ name, child }` entries rather than a record
 * keyed by name, since an instance may take any name a `const` can, among
 * them names a stored record may not use as a key, such as `constructor` and
 * `__proto__`. An entry that is malformed, or that repeats a name an earlier
 * entry gave, is skipped.
 */
function readInstanceChildren(
  parent: Cell<any>,
): Map<string, NormalizedFullLink> {
  const raw = convertibleJsFromFabricValue(
    parent.getMetaRaw("instanceChildren", { meta: ignoreReadForScheduling }),
  );
  const children = new Map<string, NormalizedFullLink>();
  if (!Array.isArray(raw)) return children;
  for (const entry of raw) {
    if (!isObjectNotArray(entry) || typeof entry.name !== "string") continue;
    const child = entry.child;
    if (
      children.has(entry.name) || !isObjectNotArray(child) ||
      typeof child.space !== "string" || typeof child.id !== "string"
    ) {
      continue;
    }
    children.set(entry.name, {
      space: child.space as MemorySpace,
      id: child.id as URI,
      path: [],
      scope: isCellScope(child.scope) ? child.scope : "space",
    });
  }
  return children;
}

/**
 * Records `children` as the parent's `instanceChildren` meta, in the shape
 * `readInstanceChildren()` reads back: one `{ name, child }` entry per name.
 */
function writeInstanceChildren(
  parent: Cell<any>,
  children: ReadonlyMap<string, NormalizedFullLink>,
): void {
  parent.setMetaRaw(
    "instanceChildren",
    [...children].map(([name, link]) => ({
      name,
      child: { space: link.space, id: link.id, scope: link.scope },
    })),
    rawMetaWriteAuthorization,
  );
}

/**
 * The manifest of derived internal cells `cell` holds, as setup recorded it.
 */
function storedManifestOf(cell: Cell<any>): InternalCellDescriptor[] {
  const stored = convertibleJsFromFabricValue(
    cell.getMetaRaw("internal", { meta: ignoreReadForScheduling }),
  );
  return Array.isArray(stored) ? stored as InternalCellDescriptor[] : [];
}

/**
 * The numbers of the positional spots, `{ $generated: N }`, that a parent's
 * stored `manifest` records: the spots at which a child of the parent can
 * already be set up.
 */
function recordedPositionalSpots(
  manifest: readonly InternalCellDescriptor[],
): Set<number> {
  const spots = new Set<number>();
  for (const entry of manifest) {
    if (isPositionalPartialCause(entry.partialCause)) {
      spots.add(positionalNumber(entry.partialCause));
    }
  }
  return spots;
}

/**
 * The names of the named instances whose spots a parent's stored `manifest`
 * records: the instances whose child can already be set up.
 */
function recordedInstanceNames(
  manifest: readonly InternalCellDescriptor[],
): Set<string> {
  const names = new Set<string>();
  for (const entry of manifest) {
    const name = instanceNameOfPartialCause(entry.partialCause);
    if (name !== undefined) names.add(name);
  }
  return names;
}

/** The number in the positional partial cause `partialCause`. */
function positionalNumber(partialCause: unknown): number {
  return (partialCause as { $generated: number }).$generated;
}

/**
 * Whether `schema` declares a reclassification anywhere (`ifc.reclassify`,
 * the lowered form of `Reclassified`).
 */
function declaresReclassification(schema: JSONSchema | undefined): boolean {
  return schema !== undefined &&
    cfcSchemaEntries(schema).some((entry) =>
      (entry.schema.ifc as Record<string, unknown>).reclassify !== undefined
    );
}

/**
 * The sub-pattern nodes of `pattern`, each with its child pattern and its
 * child's partial cause.
 */
function subPatternNodes(
  pattern: Pattern,
): { module: Module; child: Pattern; partialCause: JSONValue }[] {
  const found: { module: Module; child: Pattern; partialCause: JSONValue }[] =
    [];
  for (const node of pattern.nodes) {
    const module = node.module;
    if (!isModule(module) || module.type !== "pattern") continue;
    const child = module.implementation;
    if (!isPattern(child)) continue;
    const partialCause = nodeOutputPartialCause(node.outputs);
    if (partialCause === undefined) continue;
    found.push({ module, child, partialCause });
  }
  return found;
}

/** The instance name stamped on the child `child`, if any. */
function getInstanceNameStamp(child: Cell<any>): string | undefined {
  const raw = child.getMetaRaw("instanceName", {
    meta: ignoreReadForScheduling,
  });
  return typeof raw === "string" ? raw : undefined;
}

/** A key naming the document `link` addresses: its space, id and scope. */
function documentKey(link: NormalizedFullLink): string {
  return `${link.space}\0${link.id}\0${link.scope}`;
}

/** Whether two `{ identity, symbol }` pattern references name one pattern. */
function samePatternRef(
  a: { identity: string; symbol: string },
  b: { identity: string; symbol: string },
): boolean {
  return a.identity === b.identity && a.symbol === b.symbol;
}

/**
 * The fields of an object default that `held`, an instance's stored value,
 * lacks, at any depth: each as its path from the instance's value and the
 * default it takes. A field `held` holds is kept whole where it is not an
 * object the default also describes as one; only an object can hold some of
 * a default's fields and not others.
 */
function missingDefaultFields(
  held: FabricValue,
  schemaDefault: JSONValue,
  at: readonly string[] = [],
  missing: { path: string[]; value: JSONValue }[] = [],
): { path: string[]; value: JSONValue }[] {
  if (!isPlainObject(held) || !isPlainObject(schemaDefault)) return missing;
  const fields = held as Record<string, FabricValue>;
  for (
    const [field, value] of Object.entries(
      schemaDefault as Record<string, JSONValue>,
    )
  ) {
    const path = [...at, field];
    if (fields[field] === undefined) missing.push({ path, value });
    else missingDefaultFields(fields[field], value, path, missing);
  }
  return missing;
}

/**
 * Whether `link`, a cell an instance in a piece's tree owns, is owed a
 * default: it declares one at a scope narrower than that of its owning
 * instance's result cell, `ownerScope`, which a start's preparation seeds
 * when the cell holds no value.
 */
function ownedCellOwesSeed(
  link: NormalizedFullLink,
  ownerScope: CellScope,
): link is NormalizedFullLink & { schema: JSONSchemaObj } {
  return isObjectOrArray(link.schema) &&
    link.schema.default !== undefined &&
    scopeRank(link.scope) > scopeRank(ownerScope);
}

/**
 * Whether a reader of an absent instance of `link`, a cell owed a default
 * (`ownedCellOwesSeed`), reads exactly what the seed writes there: the
 * default is a scalar. A reader of an absent instance reads the schema's
 * default, the seed writes that default whole, and a write to a scalar
 * replaces it whole. An object or an array default is not one: a viewer's
 * first write into part of an absent instance creates the instance holding
 * that part alone, where a seed would have written the rest of the default
 * beside it.
 */
function absentReadsAsSeed(
  link: NormalizedFullLink & { schema: JSONSchemaObj },
): boolean {
  const schemaDefault = link.schema.default;
  return schemaDefault === null || typeof schemaDefault === "string" ||
    typeof schemaDefault === "number" || typeof schemaDefault === "boolean";
}

/**
 * Whether the gate before the start of a piece a resume pre-sync has named
 * takes the record of `link`, a cell an instance in the piece's tree owns,
 * for the cell; the owning instance's result cell is at `ownerScope`. It does
 * for a derived cell (`computed:`), which holds a value only once its
 * computation has produced one: after the pre-sync has asked the store for
 * it, a record holding no value is what the store holds. It does not for a
 * cell owed a default (`ownedCellOwesSeed`).
 */
function ownedCellRecordSuffices(
  link: NormalizedFullLink,
  ownerScope: CellScope,
): boolean {
  return entityKindOfIdString(link.id) === "computed" &&
    !ownedCellOwesSeed(link, ownerScope);
}

/**
 * Whether the pattern pointer or the setup-completion marker on `resultCell`
 * names a pattern other than `entryRef`, which is what makes a setup of
 * `entryRef` there re-stage the stored argument. Each falls back to
 * `sessionRef`, the session-side pointer a keyless piece has in place of
 * both, as setup's own reading does. None of the three reads as `false`.
 */
function storedUnderAnotherPattern(
  resultCell: Cell<unknown>,
  entryRef: { identity: string; symbol: string },
  sessionRef: { identity: string; symbol: string } | undefined,
): boolean {
  const pointer = getPatternIdentityRef(resultCell) ?? sessionRef;
  const marker = getPatternSetupIdentityRef(resultCell) ?? sessionRef;
  return (pointer !== undefined && !samePatternRef(pointer, entryRef)) ||
    (marker !== undefined && !samePatternRef(marker, entryRef));
}

/**
 * Identity for a sub-pattern node the resume owned-cell walk skipped, shared by
 * both of `#collectResumeOwnedCells`'s skip exits so a console trace names the
 * same things either way: the result cell being resumed and enough about the
 * node to find it in the pattern that was resumed.
 */
function describeSkippedSubPatternNode(
  resultCellLink: NormalizedFullLink,
  nodeIndex: number,
  node: Node,
  childPattern: Pattern,
): Record<string, unknown> {
  return {
    resultCell: resultCellLink.id,
    space: resultCellLink.space,
    nodeIndex,
    ...(node.description !== undefined && { node: node.description }),
    childPattern: describePatternOrModule(childPattern),
  };
}

/**
 * The journal position the next activity `tx` journals takes: one past every
 * position its journaled reads hold so far. Reads and write attempts share the
 * clock, so a read journaled later holds this position or a later one.
 */
const nextJournalPosition = (tx: IExtendedStorageTransaction): number => {
  let next = 0;
  for (const read of tx.getReadActivities?.() ?? []) {
    if (read.journalIndex !== undefined && read.journalIndex >= next) {
      next = read.journalIndex + 1;
    }
  }
  return next;
};

/**
 * Records what each write redirect `projection` stages into `resultCell`
 * initializes, at the position the redirect takes. A redirect to one of
 * `ownCells`, the documents the setup creates for its piece, is the setup's own
 * initialization of that cell and records a setup projection. Any other
 * redirect names a cell the piece was handed, through its argument or through
 * the code setting it up, and records a binding of the slot holding it: the
 * slot is compared by the cell it names, a later setup may re-point it, and
 * the cell itself is not initialized.
 */
const recordSetupProjectionPolicyInputs = (
  tx: IExtendedStorageTransaction,
  runtime: Runtime,
  resultCell: Cell<any>,
  resultSchema: JSONSchema | undefined,
  projection: unknown,
  ownCells: readonly NormalizedFullLink[],
  schemaPath: readonly string[] = [],
): void => {
  if (resultSchema === undefined) {
    return;
  }

  const schema = schemaPath.length === 0
    ? resultSchema
    : ContextualFlowControl.getSchemaAtPath(resultSchema, [...schemaPath]);
  if (schema === undefined) {
    return;
  }

  // Sigil redirects only: the projection is about to be STORED (argument via
  // diffAndUpdate, result via setRawUntyped), and in stored data only sigil
  // links function as redirects — a residual `$alias` record (e.g. a
  // still-deferred binding of an embedded pattern) is inert there. The
  // prepare gate agrees: marker verification requires the stored value to be
  // a sigil redirect (`setupProjectionSourceMatchesValue`), and recording a
  // setup-projection marker for an alias would wrongly widen
  // `writeIsPatternSetupInitialization`'s trusted-initialization exemption to
  // a path nothing redirects to. A binding of an alias would name a slot that
  // never holds the link it records.
  if (isWriteRedirectLink(projection)) {
    const target = resultCell.getAsNormalizedFullLink();
    const slot = {
      space: target.space,
      id: target.id,
      scope: target.scope,
      path: [...target.path, ...schemaPath],
    };
    const source = parseLink(projection, target);
    const own = ownCells.some((cell) =>
      cell.space === source.space && cell.id === source.id &&
      normalizeCellScope(cell.scope) === normalizeCellScope(source.scope)
    );
    if (!own) {
      // A cell the piece was handed: staging the redirect initializes the
      // slot and nothing of the cell. Every setup stages it again, and a
      // pattern version may name another cell for it, so a later setup may
      // re-point the slot, which a list builtin's capture may not.
      tx.recordCfcWritePolicyInput({
        kind: "initialization",
        mode: "binding",
        target: slot,
        value: projection,
      }, runtimeWritePolicyAuthorization);
      return;
    }
    tx.recordCfcWritePolicyInput({
      kind: "structural-provenance",
      target: slot,
      claim: CFC_STRUCTURAL_PROVENANCE_SETUP_PROJECTION,
      sources: [{
        space: source.space,
        id: source.id,
        scope: source.scope,
        path: [...source.path],
      }],
    }, runtimeWritePolicyAuthorization);
    return;
  }

  if (Array.isArray(projection)) {
    projection.forEach((child, index) =>
      recordSetupProjectionPolicyInputs(
        tx,
        runtime,
        resultCell,
        resultSchema,
        child,
        ownCells,
        [...schemaPath, String(index)],
      )
    );
    return;
  }

  // Refused for the same reason as `recordOutputSchemaPolicyInputs()` above,
  // and this site is the more reachable of the two: `projection` is the _raw_
  // pattern argument, so a `FabricSpecialObject` a pattern actually wrote is
  // what arrives here. Fails _closed_ as well, so the throw buys diagnosis
  // rather than safety.
  //
  // TODO(danfuzz): descend by codec-mediated traversal into instance state, at
  // which point this becomes a walk rather than a refusal.
  if (projection instanceof FabricInstance) {
    refuseFabricInstance(
      projection,
      "when recording setup-projection policy inputs",
    );
  }

  if (isObjectOrArray(projection) && !isCellLink(projection)) {
    for (const [key, child] of Object.entries(projection)) {
      recordSetupProjectionPolicyInputs(
        tx,
        runtime,
        resultCell,
        resultSchema,
        child,
        ownCells,
        [...schemaPath, key],
      );
    }
  }
};

/**
 * Names `substrate` as a store the runtime owns for `resultCell`'s piece — its
 * result document, its argument document, or an internal document or stream
 * its result projects to. The result document is the one address on the route
 * an author chose rather than the runtime derived, so a schema declaring at a
 * written path there keeps its own policy and the route stands aside.
 *
 * Such a store holds whatever the transaction filling it read, and an author
 * cannot know which atoms a given transaction will carry, so no
 * confidentiality declaration written into a schema covers it. CFC's
 * write-side fit check (spec §8.12.4) reads this marker and admits eligible
 * writes; `docs/specs/cfc-enforcement-matrix.md` §4 states the route.
 *
 * `substrate` must be an address MINTED from `resultCell`'s cause, never one
 * read back out of stored metadata: a stored `argument` link can name another
 * document, and that document is its owner's store rather than this piece's.
 * The address goes on verbatim, path included, and the fit check takes the
 * marker only where it names a whole document.
 *
 * The marker carries the runtime's authorization, which is what the fit check
 * asks for: the method that records it is reachable from anything holding a
 * cell, so an unmarked marker naming the same document counts for nothing. It
 * names the store for this transaction only.
 *
 * `claim` defaults to generic ownership, whose eligible misfits are declared
 * unless the store is enrolled. Setup selects the piece-setup claim to keep
 * eligible misfits in derived labels for this transaction. Neither marker
 * enrolls a store: {@link enrollPieceOwnedStores} separately establishes the
 * ownership that later transactions use while the piece runs.
 */
const recordRuntimeOwnedStore = (
  tx: IExtendedStorageTransaction,
  resultCell: Cell<any>,
  substrate: NormalizedFullLink,
  claim:
    | typeof CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE
    | typeof CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE =
      CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE,
): void => {
  const result = resultCell.getAsNormalizedFullLink();
  tx.recordCfcWritePolicyInput({
    kind: "structural-provenance",
    target: {
      space: substrate.space,
      id: substrate.id,
      scope: substrate.scope,
      path: [...substrate.path],
    },
    claim,
    sources: [{
      space: result.space,
      id: result.id,
      scope: result.scope,
      path: [...result.path],
    }],
  }, runtimeWritePolicyAuthorization);
};

/**
 * The stores the runtime owns for `resultCell`'s piece: its result document,
 * its argument document, and each internal document its result projects to.
 *
 * Every address but the first is MINTED from `resultCell`'s cause, never read
 * back out of stored metadata: a stored `argument` or manifest link can name
 * another document — a nested piece's argument lives in its host's — and that
 * document is its owner's store rather than this piece's. What the piece does
 * not actually write is harmless to name, because nobody else mints these
 * addresses.
 *
 * The RESULT document is the exception, and the weakest member of the set. It
 * is often minted from a node's cause — a nested piece's is `{resultFor}`, and
 * that is the case the widening exists for — but a top-level piece's is an
 * address its caller chose, and unlike the others it HAS a value schema: the
 * pattern's `resultSchema`, which an author may write `ifc` into. So the
 * "no schema can declare this" argument does not carry it. What carries it is
 * narrower: from the moment setup writes this piece's meta into it, the
 * document is that piece's store, and the runtime fills it with what the
 * transaction read. Where the author DID declare, `remintedDeclaredPaths`
 * hands the path back to them and the route declines. Where they did not, the
 * route reaches every path written there — by any writer, not only by the
 * runtime, since what it tests is the store rather than the caller.
 */
const pieceOwnedStores = (
  tx: IExtendedStorageTransaction,
  resultCell: Cell<any>,
  pattern: Pattern,
): NormalizedFullLink[] => [
  resultCell.getAsNormalizedFullLink(),
  getMetaCell(resultCell, "argument", tx).getAsNormalizedFullLink(),
  ...(pattern.derivedInternalCells ?? []).map((descriptor) =>
    getDerivedInternalCellLink(resultCell, descriptor)
  ),
];

/** Whether a transaction has neither committed nor aborted yet. */
const isOpenTransaction = (tx: IExtendedStorageTransaction): boolean => {
  const { status } = tx.status();
  return status === "ready" || status === "pending";
};

/**
 * Stamps `start`, the transaction a deferred piece start runs in, with the run
 * context `info` gives it (`Runtime.stampServerRun()`), and hands it the trust
 * snapshot of `from`, the transaction it was deferred from: the start runs on
 * behalf of whoever asked for the run, and what it may read and whom a claim
 * it mints names follow from that snapshot, while whether it attributes an
 * initialization follows from the marks `carryAttributionMarks` hands it. The
 * start runs in a transaction of its own, and on a serving runtime the stamp
 * leaves it the runtime's ambient snapshot, which names the service. A run
 * the serving loop attached a principal's snapshot to, such as the owner the
 * space-root ensure resolves, would otherwise hand the start's
 * initializations to the service rather than to that principal. Every
 * deferred start is stamped here, before its first read, so none is stamped
 * without that trust. A start no serving loop stamps takes its trust from the
 * runtime it runs in, as its parent did.
 *
 * A start whose transaction carries a scope-key identity reads that
 * principal's instances, and the stamp carries the same identity unless
 * `info` names one, so that the wave seal addresses the start's scoped writes,
 * the defaults setup seeds in the start's own transaction among them, to the
 * instances the start read rather than to the serving runtime's own. The
 * identity is addressing alone: a bookkeeping run acts as no principal
 * (serving-loop.md §3d).
 */
const stampDeferredStart = (
  runtime: Runtime,
  from: IExtendedStorageTransaction,
  start: IExtendedStorageTransaction,
  info: Parameters<Runtime["stampServerRun"]>[1],
): void => {
  const identity = start.tx.scopeKeyIdentity;
  runtime.stampServerRun(
    start,
    identity === undefined || info.scopeKeyIdentity !== undefined
      ? info
      : { ...info, scopeKeyIdentity: identity },
  );
  const trustSnapshot = from.getCfcState().trustSnapshot;
  if (waveRunContextOf(start) !== undefined && trustSnapshot !== undefined) {
    setCfcTrustSnapshot(start, trustSnapshot);
  }
};

/**
 * Hands `to`, the transaction a start deferred from `from` runs in, the
 * attribution marks `from` carries, so the start initializes on `from`'s
 * behalf to the extent `from` did: for every piece after a handler run, and
 * for the pieces `from` brought into being after a creation.
 */
const carryAttributionMarks = (
  from: IExtendedStorageTransaction,
  to: IExtendedStorageTransaction,
): void => {
  const state = from.getCfcState();
  if (state.attributedInitialization) {
    to.markCfcAttributedInitialization(runtimeWritePolicyAuthorization);
    return;
  }
  for (const piece of state.attributedPieces) {
    to.markCfcAttributedInitialization(runtimeWritePolicyAuthorization, piece);
  }
};

/**
 * Takes what `from` has observed so far that its flow join weighs
 * (`flowJoinObservationsOf()`), and returns the step that hands it to a
 * transaction a run `from` decided runs in later, as trigger reads and
 * label-metadata observations of its own. What decided that the run happens
 * then joins the flow label of everything the run writes (CFC §8.9.2), as it
 * would had the run been part of `from`. The observations are taken when the
 * run is deferred, since `from` reads on and commits on its own after that.
 */
const carryRunDecision = (
  from: IExtendedStorageTransaction,
): (to: IExtendedStorageTransaction) => void => {
  const { reads, labelMetadata } = flowJoinObservationsOf(from);
  return (to) => {
    if (reads.length > 0) to.addCfcTriggerReads(reads);
    for (const observation of labelMetadata) {
      to.recordCfcLabelMetadataObservation(observation);
    }
  };
};

/** The document a piece's attribution mark names: its result document. */
const pieceAttributionScope = (resultCell: Cell<any>): CfcDocumentAddress => {
  const { space, id, scope } = resultCell.getAsNormalizedFullLink();
  return { space, id, ...(scope !== undefined && { scope }) };
};

/**
 * Names this piece's stores for the transaction setting it up. Setup fills them
 * in the transaction that names them. Their setup claim keeps misfits in
 * derived labels without enrolling a graph that has not started.
 */
const markPieceOwnedStores = (
  tx: IExtendedStorageTransaction,
  resultCell: Cell<any>,
  pattern: Pattern,
): void => {
  // The modules of the program this setup installs, whose writer stamps the
  // pattern's schemas carry: a release adopts an unstamped stored claim only
  // for one of them.
  const patternManager = cellRuntime(resultCell).patternManager;
  const entry = patternManager.getArtifactEntryRef(pattern);
  const modules = entry === undefined
    ? undefined
    : patternManager.programModuleIdentities(entry.identity);
  for (const store of pieceOwnedStores(tx, resultCell, pattern)) {
    recordRuntimeOwnedStore(
      tx,
      resultCell,
      store,
      CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE,
    );
    // This transaction is a release of the piece: the marker the release
    // rules key on. A pattern defined in a module no evaluation ran as its
    // main (a nested piece defined in a dependency) has no program recorded,
    // so its release names none and adopts no stamp (see
    // `programModuleIdentities`).
    tx.recordCfcWritePolicyInput({
      kind: "release-program",
      target: {
        space: store.space,
        id: store.id,
        scope: store.scope,
        path: [],
      },
      modules: modules === undefined ? [] : [...modules].sort(),
    }, runtimeWritePolicyAuthorization);
  }
};

/**
 * Name this piece's stores and ENROLL them, which is what the graph about to
 * run needs: its reactive updates, event handlers and settled requests each
 * write on a transaction of their own, and none of them names anything.
 *
 * Called at node instantiation rather than at setup, so that a piece started
 * from its stored identity — a cold replica loading one — enrolls too, and so
 * that a setup attempt that never commits enrolls nothing. It runs again on
 * every re-instantiation, which is idempotent; the enrollment goes out once,
 * with the piece, at the release `Runner.#startCore()` registers.
 */
const enrollPieceOwnedStores = (
  tx: IExtendedStorageTransaction,
  resultCell: Cell<any>,
  pattern: Pattern,
): void => {
  const owner = resultCell.getAsNormalizedFullLink();
  const identity = cellRuntime(resultCell).scopeKeyIdentity;
  for (const store of pieceOwnedStores(tx, resultCell, pattern)) {
    recordRuntimeOwnedStore(tx, resultCell, store);
    // Same space by construction: every store here is minted in the result
    // cell's space, which is the owner's.
    const ownerKey = runtimeOwnedStoreOwnerKey(store, owner, identity)!;
    tx.enrollRuntimeOwnedStore(
      {
        space: store.space,
        id: store.id,
        scope: store.scope,
        path: [...store.path],
      },
      ownerKey,
      runtimeWritePolicyAuthorization,
    );
  }
};

type SetupResult<R> =
  & {
    resultCell: Cell<R>;
    patternRef?: { identity: string; symbol: string };
  }
  & (
    | { needsStart: false; pattern?: undefined }
    | { needsStart: true; pattern: Pattern }
  );

/** Receipt for a pattern setup transaction accepted by storage. */
export interface PatternSetupCommitReceipt {
  /** Content-addressed pattern pointer written by the transaction. */
  pattern: { identity: string; symbol: string };
  /** The space whose commit log accepted the transaction. */
  space: MemorySpace;
  /**
   * Position in `space`'s commit log at which storage accepted the
   * transaction. With `space` it is the coordinate `cf inspect value-at --seq`
   * and `diff --from/--to` read, and it orders this receipt against every
   * other commit to the space.
   */
  seq: number;
}

/** Result of running a pattern through an owned setup transaction. */
export interface RunSyncedCommitResult<R> {
  /** Cell view reconciled to the pattern current after post-commit work. */
  cell: Cell<R>;
  /** Receipt issued from the accepted setup transaction. */
  commit: PatternSetupCommitReceipt;
}

/**
 * Why a committed setup receipt is unavailable while sealing into a wave.
 * Entry and transaction checks share this message so callers can identify the
 * refusal regardless of when the seal destination was installed.
 */
export const SEALING_RECEIPT_REFUSAL =
  "a committed pattern setup receipt is unavailable while sealing into a " +
  "wave, whose acceptance a later withdrawal can undo";

/** Why a withdrawable wave cannot publish source-update authority. */
export const SEALING_SOURCE_UPDATE_REFUSAL =
  "source update authority requires a durable setup commit and cannot be " +
  "published while sealing into a wave, whose acceptance a later withdrawal " +
  "can undo";

/**
 * Reports work which failed after storage accepted a pattern setup.
 *
 * The receipt remains authoritative for the setup transaction. `.cause`
 * describes the later dependency synchronization, start, or schema-load
 * failure.
 */
export class PatternSetupPostCommitError extends Error {
  #commit: PatternSetupCommitReceipt;

  /** Constructs an instance carrying the accepted transaction's receipt. */
  constructor(commit: PatternSetupCommitReceipt, cause: unknown) {
    super("pattern setup committed, but post-commit processing failed", {
      cause,
    });
    this.name = "PatternSetupPostCommitError";
    this.#commit = commit;
  }

  /** Receipt issued for the accepted setup transaction. */
  get commit(): PatternSetupCommitReceipt {
    return this.#commit;
  }
}

/** Options which constrain and annotate an atomic pattern setup. */
export interface RunSyncedOptions {
  /**
   * Pattern pointer which must still be current inside the transaction; a
   * setup that finds another throws {@link PIECE_SOURCE_MOVED}.
   */
  expectedPatternIdentity?: { identity: string; symbol: string };
  /** Invariant over the argument stored before setup changes it. */
  validateCurrentArgument?: (argumentCell: Cell<unknown>) => void;
  /** Invariant over links retained by the candidate argument schema. */
  validateArgumentLinks?: (
    argumentCell: Cell<unknown>,
    argumentSchema: JSONSchema,
  ) => void;
  /** Repository locator written atomically with pattern setup. */
  patternRepository?: string;
  /** Source lifecycle change written atomically with ordinary pattern setup. */
  pieceSourceTransition?: PieceSourceTransition;

  /**
   * Commit the setup transaction to the store directly rather than sealing
   * it into a serving wave, so its verdict is the store's own. A serving
   * runtime's transactions otherwise seal into the cycle's wave, whose
   * acceptance a later withdrawal can undo, and a receipt or source-update
   * authority requires the durable verdict. Inert where no seal destination
   * is installed.
   */
  directCommit?: boolean;

  /**
   * Whether to start the piece once its setup has committed; `true` when
   * absent. `false` leaves the piece set up under its new pattern and not
   * run here, for a runtime that runs pieces on demand: a serving runtime's
   * swap watcher replaces a running piece's graph on the pointer write, and
   * its demand pass runs an unrun one.
   */
  start?: boolean;

  /**
   * The trust snapshot the owned setup transaction carries, set ahead of
   * its first read on every attempt: a serving runtime acting on a
   * requester's behalf supplies the requester's, so a label the setup
   * mints attributes to them rather than to the serving identity. Absent,
   * the transaction keeps the runtime's ambient snapshot. Not applied to a
   * caller-owned transaction, which keeps its owner's.
   */
  cfcTrustSnapshot?: TrustSnapshot;

  /**
   * The principal, and for a session-scoped piece the session, whose
   * instance of a scoped piece the run addresses: the result cell's own
   * document and every document its pattern reads are loaded, read and
   * written as that principal's instances, and the owned setup transaction
   * and its run stamp carry the identity. A serving runtime acting on a
   * requester's piece held at a user or session scope supplies the
   * requester's. Absent, the run addresses what the result cell's
   * transaction or the runtime's own identity names.
   */
  scopeKeyIdentity?: ScopeKeyIdentity;

  /** See `RunnerRunOptions.attributeInitialization`. */
  attributeInitialization?: boolean;

  /** See `RunnerRunOptions.runtimeStarted`. */
  runtimeStarted?: boolean;
}

/** Options for a pattern setup whose fresh source revision proves a commit. */
export interface RunSyncedWithCommitOptions extends RunSyncedOptions {
  /** Pattern pointer which must still be current inside the transaction. */
  expectedPatternIdentity: { identity: string; symbol: string };
  /**
   * Fresh source revision written by this transaction.
   *
   * Required because storage elides wholly redundant transactions before they
   * reach the server. The unique revision is the novelty which makes a
   * successful verdict proof that storage accepted this particular setup.
   */
  pieceSourceTransition: PieceSourceTransition;
}

type SetupValidationOptions = {
  /** Proposed module authority owned by this source transition. */
  sourceUpdate?: PreparedSourceUpdate;

  /** See `RunnerRunOptions.referencedArgumentFields`. */
  referencedArgumentFields?: readonly string[];

  /** See `RunnerRunOptions.capturedArgumentFields`. */
  capturedArgumentFields?: readonly string[];

  /** See `RunnerRunOptions.droppedArgumentFields`. */
  droppedArgumentFields?: readonly string[];

  /** See `RunnerRunOptions.attributeInitialization`. */
  attributeInitialization?: boolean;

  /** See `RunnerRunOptions.parentPieceRootId`. */
  parentPieceRootId?: string;

  /** See `RunnerRunOptions.parentPieceSpace`. */
  parentPieceSpace?: MemorySpace;

  /** Optional invariant over the argument stored before setup changes it. */
  validateCurrentArgument?: (argumentCell: Cell<unknown>) => void;

  /** Optional layer-specific invariant checked inside the setup transaction. */
  validateArgumentLinks?: (
    argumentCell: Cell<unknown>,
    argumentSchema: JSONSchema,
  ) => void;

  /** Optional repository locator written atomically with pattern setup. */
  patternRepository?: string;

  /** Source lifecycle change written atomically with pattern setup. */
  pieceSourceTransition?: PieceSourceTransition;

  /** Record a detached creation revision when setting up a new piece. */
  initializePieceSourceHistory?: boolean;

  /** Mutable source origin recorded with a new piece's creation revision. */
  initialPieceSourceOrigin?: string;

  /** Rebuild stored setup state even when patternIdentity already matches. */
  reapplyStoredSetup?: boolean;

  /** Keep the next start on the persisted-result dependency-sync path. */
  prepareForResume?: boolean;

  /** See `RunnerRunOptions.runtimeStarted`. */
  runtimeStarted?: boolean;
};

export type PieceSourceRevisionOperation =
  | "baseline"
  | "create"
  | "edit"
  | "origin-update"
  | "detach"
  | "revert"
  | "follow"
  | "repoint";

export interface PieceSourceRevision {
  revisionId: string;
  timestamp: number;
  pattern: { identity: string; symbol: string };

  /** Link retaining the exact content-addressed source closure. */
  source: SigilLink;

  origin?: string;

  /** The legacy origin string, when normalizing it changed its value. */
  recordedOrigin?: string;

  operation: PieceSourceRevisionOperation;
  selectedRevisionId?: string;

  /**
   * When the deployment that served this revision's source released it, in
   * milliseconds since the epoch (`pattern-release-time.ts`). Carried by a
   * revision adopted from a `system:` origin whose host states one, and by a
   * later revision that leaves that same source in place, which carries the
   * latest time known for it ({@link knownPieceReleasedAt}). It is what keeps
   * the piece from being moved to an earlier release.
   */
  releasedAt?: number;
}

/**
 * The `pieceSourceDelegations` meta member: the writer-authority delegations
 * of the pattern the piece runs, and the direct edges of every delegation the
 * piece's history made.
 *
 * Only {@link applyPieceSourceTransition} writes it, through the meta seam,
 * in the transaction that moves the pointer, and every transition writes it
 * for the next pattern. A runtime that starts or swaps the piece to
 * `identity` registers the `delegations` entries whose module is in that
 * pattern's verified closure (`PatternManager.readInheritedAuthority()`), and
 * reads nothing else.
 */
export interface PieceSourceDelegations {
  /** The pattern the delegations are for. */
  identity: string;

  /**
   * One entry per module of `identity`'s closure granted any: the module's
   * identity, and every module of the piece's earlier patterns whose
   * authority it exercises, closed over `edges`.
   */
  delegations: { identity: string; predecessors: string[] }[];

  /**
   * One entry per module the piece's history has delegated to: the module's
   * identity, and each module it was delegated from directly, with every
   * history position at which a transition recorded that, each list
   * ascending: `at` where the module was derived from it, which a walk
   * continues through, and `terminal` where the module took it in from a
   * predecessor record's closed list, which a walk reaches from a bound at or
   * above the position and does not continue past. Read only by a
   * transition, which closes the next pattern's `delegations` over it along
   * non-increasing positions.
   */
  edges: {
    identity: string;
    predecessors: { identity: string; at: number[]; terminal: number[] }[];
  }[];

  /**
   * The revision of the succession rules (`MODULE_SUCCESSION_RULES`) under
   * which `edges` hold every earlier source update of the piece re-derived:
   * the revision of the runtime whose source update wrote the member, carried
   * unchanged by any other transition. Absent where no source update by a
   * runtime that records it has written the member since, or where the one
   * that did lacked a closure the replay needed, so the next one re-derives
   * them (`succession-replay.ts`).
   */
  successionRules?: number;

  /**
   * How many pattern moves the table of that runtime recorded
   * (`MODULE_SUCCESSION_MOVES`), written and carried with `successionRules`.
   * A runtime whose table records more re-derives the earlier source updates
   * again.
   */
  successionMoves?: number;
}

export interface PieceSourceSnapshot {
  pattern: { identity: string; symbol: string };
  origin: string | null;
  revisionId: string | null;
}

export type PieceSourceTransitionBaseline =
  | { kind: "retain"; revisionId: string }
  | { kind: "unavailable" };

export interface PieceSourceTransition {
  revisionId: string;
  baseline: PieceSourceTransitionBaseline;
  timestamp: number;
  operation: Exclude<PieceSourceRevisionOperation, "baseline" | "create">;

  /** The active origin after the transition. Null means detached. */
  origin: string | null;

  expected: PieceSourceSnapshot;
  selectedRevisionId?: string;

  /** The release time the revision records (`PieceSourceRevision`). */
  releasedAt?: number;

  /**
   * Refuse the transition with {@link PIECE_RELEASE_OVERTAKEN} unless
   * `releasedAt` is later than the latest release time known, when it
   * commits, for the source the piece runs. Set by a step whose review relied
   * on the candidate being the later release.
   */
  requireLaterRelease?: boolean;
}

/**
 * Pre-syncs what a run of `pattern` on `resultCell` reads before it runs:
 * the result document, what each node's plan names under its read schema,
 * and the cells the pattern owns; on a fresh run the plans bind against an
 * immutable stand-in holding `inputs`. Resolves to whether the plans ran:
 * the shape of `Runner`'s own step.
 */
export type DependencySync = (
  resultCell: Cell<any>,
  pattern: Pattern,
  inputs?: any,
) => Promise<boolean>;

/**
 * The dependency pre-sync a test supplies in place of `Runner`'s own step.
 * It receives that step as `sync`, so it can pause before it, fail in its
 * stead, or observe what it returns.
 */
export type DependencySyncer = (
  resultCell: Cell<any>,
  pattern: Pattern,
  inputs: any,
  sync: DependencySync,
) => Promise<boolean>;

/**
 * Commits a commit-gated start's transaction and resolves to its verdict:
 * the shape of `Runner`'s own step.
 */
export type DeferredStartCommit = () => Promise<Result<Unit, CommitError>>;

/**
 * The committer a test supplies around `Runner`'s own commit of a
 * commit-gated start's transaction. It receives that step as `commit`, so
 * it can refuse the transaction in its stead, mark it before the store sees
 * it, or observe its verdict; `resultCell` is the piece the start is for.
 */
export type DeferredStartCommitter = (
  tx: IExtendedStorageTransaction,
  resultCell: Cell<any>,
  commit: DeferredStartCommit,
) => Promise<Result<Unit, CommitError>>;

type RunResult<R> = {
  resultCell: Cell<R>;

  /** The exact local cancel registration installed by this invocation. */
  installedCancel?: Cancel;

  /**
   * Cancels a start that this invocation deferred until its transaction
   * commits. Before installation it tombstones the pending start; afterwards
   * it stops the piece only when this invocation actually installed it.
   */
  cancelDeferredStart?: Cancel;
};

type DeferredStartResult<R> = {
  resultCell: Cell<R>;
  cancelDeferredStart?: Cancel;
};

type BoundNodeIO = {
  inputs: FabricExecValue;
  outputs: FabricExecValue;
  writes: NormalizedFullLink[];
  /**
   * The bound inputs as an immutable document: what a node reads its
   * argument from, and what the pre-sync syncs under the node's read schema.
   */
  inputsCell: Cell<any>;
};

/**
 * What binding a javascript, passthrough or raw node produces before
 * anything is read through a transaction. `Runner.#nodeIOBindings` holds the
 * one the first plan of a node, result cell and argument link computes, and
 * every later plan takes its members from that one, so no holder changes
 * them.
 */
type NodeIOBinding = {
  inputs: FabricExecValue;
  outputs: FabricExecValue;

  /** The bound inputs as an immutable document, bound to no transaction. */
  inputsCell: Cell<any>;
};

/**
 * What binding a pattern node produces before anything is read through a
 * transaction, held by `Runner.#patternNodeBindings` the way a
 * {@link NodeIOBinding} is held.
 */
type PatternNodeBindingCore = {
  child: Pattern;
  inputs: FabricExecValue;
  outputs: FabricExecValue;

  /**
   * The outputs bound without the pattern's manifest. Their first write
   * redirect names the spot the child's identity derives from.
   */
  identityOutputs: FabricExecValue;

  /** The ids among `identityOutputs` that name a cause and hold no data. */
  causeOnlyIds: ReadonlySet<string> | undefined;

  /** The instance name of a named instance, which no other node shares. */
  instanceName: string | undefined;
};

/**
 * A raw node's bound inputs and outputs as `#instantiateRawNode()` hands
 * them to the builtin.
 */
type RawNodeInputs = BoundNodeIO & {
  argumentCellLink: NormalizedFullLink;
  resolvedOutputSpot: NormalizedFullLink | undefined;
  outputBinding: NormalizedFullLink | undefined;
};

/**
 * A pattern node's bound child and the result cell it runs under.
 * `childResultCell` is `undefined` when the outputs hold no write redirect
 * to anchor the child's identity on. `sendToBindings` says whether the
 * child's link is written through the outputs, or the outputs already name
 * the child's result cell.
 */
type PatternNodeBinding = Omit<BoundNodeIO, "inputsCell"> & {
  child: Pattern;
  childResultCell: Cell<any> | undefined;
  sendToBindings: boolean;

  /** The instance name of a named instance, which no other node shares. */
  instanceName?: string;
};

/**
 * What one node's bindings resolve to on a result cell: the module the node
 * runs, its inputs and outputs bound to the piece's argument and result
 * documents, the write-redirect links those bindings write through,
 * and what the node's kind adds. Instantiation and the pre-sync
 * derive it the same way, so what the pre-sync names is what the
 * instantiated node reads.
 */
export type NodePlan =
  | ({ kind: "javascript"; module: Module } & BoundNodeIO)
  | ({
    kind: "raw";
    module: Module;
    moduleRefName: string | undefined;
  } & RawNodeInputs)
  | ({ kind: "passthrough"; module: Module } & BoundNodeIO)
  | ({ kind: "pattern"; module: Module } & PatternNodeBinding);

type ResolvedJavaScriptModule = {
  fn: (...args: any[]) => any;
  name: string | undefined;
};

type JavaScriptNodeContext = BoundNodeIO & {
  reads: NormalizedFullLink[];
  tx: IExtendedStorageTransaction;
  module: Module;
  resultCell: Cell<any>;
  addCancel: AddCancel;
  pattern: Pattern;
  fn: (...args: any[]) => any;
  name: string | undefined;
  schedulerRehydration: SchedulerRehydrationSubscriptionOptions;
};

type JavaScriptActionResultCells = {
  // One result cell PER SCOPE INSTANCE, keyed by the shared scope_key
  // vocabulary (key-vocabulary.md §1 site 3) — never by the scope NAME:
  // on a serving runtime `byScope.get("session")` would return ONE cell
  // where the server needs one per session. The keys are built from the
  // acting identity at lookup time; in the OFF arm that is the runtime's
  // own session, so exactly one instance exists per scope name and the
  // map partitions as the name-keyed form did.
  byScope: Map<ScopeKey, Cell<any>>;
};

/** Selects a program using the current run's scoped pattern pointer. */
type ImplementationSelection = {
  key: string;
  actions: Set<Action>;
  instanceInitializers: Set<(tx: IExtendedStorageTransaction) => void>;
  matches(tx: IExtendedStorageTransaction): boolean;
};

/** Keeps guarded program groups distinct in scheduler dependency records. */
function programActionInstanceKey(
  instanceKey: string,
  selection: ImplementationSelection | undefined,
): string {
  return selection === undefined
    ? instanceKey
    : hashStringOf({ instanceKey, program: selection.key });
}

type SchedulerRehydrationSubscriptionOptions = {
  adoptViewIdentity?: string;
  implementationSelection?: ImplementationSelection;
  viewNodeId?: string;
  viewLocalOnly?: boolean;
  // The owning pattern instance for this reader, set unconditionally so the
  // scheduler can group a pattern's shaped cell-flip wakes by instance (timing
  // side-channel mitigation) and tell a pattern reader from internal machinery.
  observationIdentity?: {
    pieceId: string;
    ownerSpace: MemorySpace;
  };
  // Defer initial action runs until the space finishes syncing, so
  // re-running actions read confirmed-loaded inputs.
  awaitSyncBeforeInitialRun?: {
    space: MemorySpace;
  };
};

// Whether resumed nodes should hold their initial run until the space syncs.
// Used to propagate the intent to cross-space child runs and container-minting
// builtins.
function defersInitialRunUntilSynced(
  options: SchedulerRehydrationSubscriptionOptions,
): boolean {
  return !!options.awaitSyncBeforeInitialRun;
}

/**
 * One pattern instance the resume pre-sync visits: the pattern and the
 * result cell it runs under. A nested instance also carries the inputs its
 * parent's node binds it to, which stand in for its argument document when
 * the store holds none: the instance then runs fresh, in its parent's start,
 * and binding its nodes against what that start supplies names the same
 * documents the fresh run reads.
 */
type ResumePatternInstance = {
  pattern: Pattern;
  resultCell: Cell<any>;
  argumentInputs?: FabricExecValue;
};

const LIST_OP_INPUT_SCHEMAS = {
  map: MAP_INPUT_SCHEMA,
  filter: FILTER_INPUT_SCHEMA,
  flatMap: FLATMAP_INPUT_SCHEMA,
} as const;

// Options shared by `run()`, `#startWithTx()`, and
// `#startAfterSuccessfulCommit()`.
export type RunnerRunOptions = {
  doNotUpdateOnPatternChange?: boolean;
  // The runtime starts this setup on its own, to repair a piece or to carry
  // on with a pattern an earlier transaction chose, so the transaction it is
  // given holds none of the reads that chose the pattern
  // (`#runtimeStartedSetupTransactions`).
  runtimeStarted?: boolean;
  // Resumed-from-synced-state: hold each action's initial rehydration/run until
  // the space has finished syncing, so consumers don't race the data.
  awaitSyncBeforeInitialRun?: boolean;
  // The piece root that INSTANTIATED this piece (a nested pattern node's
  // parent, a result-as-pattern child's producing piece). Its actions'
  // demand roots (`SchedulerObservationIdentity.demandRootIds`) become the
  // parent's chain plus this root, so the serving loop's per-(action ×
  // instance) run supply resolves a nested piece's demanded instances
  // through the OUTER piece a client watches.
  parentPieceRootId?: string;
  // The space `parentPieceRootId` lives in, where it is not the space of the
  // piece this run sets up: a child placed in a space of its own
  // (`inSpace()`). A setup reads the parent's creator record there.
  parentPieceSpace?: MemorySpace;
  // Argument fields a collection builtin fills with a link to a cell that
  // exists already: a list's entry, the list itself. Each one whose staged
  // value is a link that is not a write redirect is recorded as a protected
  // initialization (docs/specs/cfc-protected-initialization.md), so handing a
  // new piece a reference to an owner-protected cell does not pass for
  // modifying it.
  referencedArgumentFields?: readonly string[];
  // Argument fields a collection builtin fills with the bindings its callback
  // captures: a record holding a write redirect to each captured cell, and
  // values beside them. Each link in the record is recorded as a captured
  // binding (docs/specs/cfc-protected-initialization.md), so handing a new
  // piece a binding to an owner-protected cell does not pass for modifying
  // it; a value in the record is not recorded.
  capturedArgumentFields?: readonly string[];
  // Argument fields a collection builtin leaves out of this run that a stored
  // argument document may still hold from a run that filled them: a list
  // callback's `index` and `array` when its schema names neither. A stored
  // slot by one of these names is dropped from the argument the run writes
  // instead of carried over, so replaying the piece removes it.
  droppedArgumentFields?: readonly string[];
  // The source origin a piece brought into being by this run records with its
  // creation revision. A run that finds the piece already there leaves both
  // alone: what a piece records after it exists is decided by a source
  // transition, never by another run of it.
  sourceOrigin?: string;
  // Whether a piece this run brings into being outside any scheduled action
  // is the acting principal's act, so that what its setup initializes is
  // attributed to them (`CfcTxState.attributedInitialization`); `true` when
  // absent. A builtin instantiating a pattern from a continuation of its
  // action passes `false`: the piece is nobody's act. `false` declines the
  // mark for this run's transaction and withdraws none the transaction
  // carries, so such a run takes a transaction of its own.
  attributeInitialization?: boolean;
};

// The relaxed copy of a handler's argument schema, built once per schema
// rather than once per dispatched event: `generateHandlerSchema` interns its
// result (interned schemas are deep-frozen), so every dispatch of the same
// handler shares one entry by identity. Only deep-frozen schemas are cached —
// a mutable schema edited after its first dispatch must not keep serving a
// stale relaxed copy (the same rule the cfc resolvedRefsCache applies).
const relaxedHandlerSchemaCache = new WeakMap<object, JSONSchema>();

/**
 * The dispatch-side closed-world gate: under a closed event schema an
 * undeclared field is a rejection, never ignored.
 *
 * Returns the rejection message when a PRESENT event payload cannot satisfy
 * an event schema that declares `additionalProperties: false` — read off the
 * handler's `$event` schema itself, or off the definition a top-level local
 * `$ref` names (`generateHandlerSchema` hoists the event schema's `$defs`
 * onto the handler schema, so that schema is the root local refs resolve
 * against). Closure inside a combinator root (`allOf`/`anyOf`/`oneOf`) is
 * deliberately NOT detected. The miss direction is safe: an undetected
 * closure gets open-schema delivery, never a false rejection. Everything
 * else returns `undefined`:
 *
 * - An OPEN event schema: the schema read path delivers the declared fields
 *   and ignores the rest, and a payload that misses the schema reads back as
 *   an absent event. Closure is the schema's opt-in.
 * - An ABSENT payload is deliverable as `undefined` regardless of closure:
 *   absence is the CLI gate's question, and defaults never materialize for
 *   an absent event.
 *
 * Validation is the same composition the CLI's pre-dispatch gate applies
 * (`verbInputSchemaError`, runtime/piece/src/verb-input.ts): `required`
 * lists are relaxed for defaulted properties first (the runtime fills a
 * present object's missing defaulted properties before checking `required`,
 * so judging the unrelaxed schema would refuse payloads the verb accepts),
 * then `validateSchemaValue` judges the payload. Cell links inside the payload
 * are accepted opaquely: a link's target cannot be read here, and its schema
 * check belongs to the handler's own reactive reads — the same deferral the
 * pattern-argument validator applies to unresolvable links. A link VALUE passes
 * unjudged; an undeclared KEY still rejects.
 *
 * On rejection the handler wrapper throws, which fails the handling exactly
 * the way a thrown handler error fails — with no receipt shape, error class,
 * or wire format of its own.
 */
function closedWorldEventRejection(
  argumentSchema: JSONSchema | undefined,
  event: unknown,
  runtimeInjectedEventKeys?: readonly string[],
): string | undefined {
  if (event === undefined) return undefined;
  if (
    !isObjectOrArray(argumentSchema) ||
    !isObjectOrArray(argumentSchema.properties)
  ) {
    return undefined;
  }
  const eventSchema = argumentSchema.properties.$event;
  if (!isObjectOrArray(eventSchema)) return undefined;
  const refTarget = localRefTarget(eventSchema, argumentSchema);
  const closed = eventSchema.additionalProperties === false ||
    (isObjectOrArray(refTarget) && refTarget.additionalProperties === false);
  if (!closed) return undefined;

  // The runtime itself merges keys into some payloads — the LLM tool-call
  // path injects a `result` cell (`builtins/llm-dialog.ts`:
  // `handler.send({ ...input, result })`, hidden from the advertised schema
  // by `stripInjectedResult` there and `cloneWithoutBoundToolKeys` in the
  // CLI) — and the gate must not refuse a field the runtime injected. The
  // exemption is PROVENANCE, not shape: the injection site names its keys
  // through the send's internal options (mint-gated — see
  // `markRuntimeInjectedEventKeys`, cell.ts), which travel out-of-band to
  // `tx.dispatchedRuntimeInjectedEventKeys`, so payload DATA can never claim
  // it — a caller-supplied `result`, cell-link-valued or not, arrives
  // unmarked and is judged like any other undeclared field. (A shape rule —
  // "any link-valued `result` passes" — would let every caller smuggle an
  // undeclared key past closed-world by supplying a link, recreating the
  // accepted-and-ignored behavior this gate exists to kill.)
  //
  // A marked key the schema DECLARES is not stripped: the schema governs —
  // the handler asked for the slot, so the injected value is validated like
  // any field and delivered intact (stripping it would fail a required
  // declared `result` as missing). Only UNDECLARED marked keys are the
  // runtime's invisible side-channel, excluded from judgment entirely; the
  // handler never sees an undeclared one either way — the schema read path
  // only delivers declared fields.
  let payload: unknown = event;
  if (
    runtimeInjectedEventKeys !== undefined &&
    runtimeInjectedEventKeys.length > 0 &&
    isObjectOrArray(event)
  ) {
    const declaredProperties =
      isObjectOrArray(refTarget) && isObjectOrArray(refTarget.properties)
        ? refTarget.properties
        : undefined;
    const rest = { ...(event as Record<string, unknown>) };
    let strippedAny = false;
    for (const key of runtimeInjectedEventKeys) {
      if (
        declaredProperties !== undefined &&
        Object.hasOwn(declaredProperties, key)
      ) {
        continue;
      }
      delete rest[key];
      strippedAny = true;
    }
    if (strippedAny) payload = rest;
  }

  const cacheable = isDeepFrozen(argumentSchema);
  let relaxedRoot = cacheable
    ? relaxedHandlerSchemaCache.get(argumentSchema)
    : undefined;
  if (relaxedRoot === undefined) {
    relaxedRoot = relaxDefaultedRequired(
      argumentSchema,
      argumentSchema,
      new Map(),
    );
    if (cacheable) relaxedHandlerSchemaCache.set(argumentSchema, relaxedRoot);
  }
  const relaxedEvent =
    isObjectOrArray(relaxedRoot) && isObjectOrArray(relaxedRoot.properties)
      ? relaxedRoot.properties.$event
      : undefined;
  if (relaxedEvent === undefined) return undefined;

  const failure = validateSchemaValue(relaxedEvent, payload, relaxedRoot, {
    acceptOpaqueValue: (value) => isCellLink(value),
  });
  if (failure === undefined) return undefined;
  return "Event payload rejected by the verb's closed event schema " +
    "(additionalProperties: false — an undeclared field is a rejection, " +
    `never ignored): ${failure}`;
}

/**
 * How setup should treat the state already stored on a result cell.
 *
 * They are distinct on purpose. `sameStoredSetup` answers "is this the same run
 * of the same pattern", which is what name preservation keys on;
 * `restageStoredArgument` answers "was this pattern's argument schema ever
 * staged here", which a pointer comparison cannot see on a repair; and
 * `storedSetupMatches` answers "is the running graph provably this pattern",
 * which only a marker that NAMES it can establish.
 */
interface SetupStateReuse {
  /** Same pattern as the last run, so stored setup state is this run's own. */
  sameStoredSetup: boolean;

  /** Re-point the stored argument at this schema and validate it. */
  restageStoredArgument: boolean;

  /**
   * Same stored setup AND a completion marker that POSITIVELY names this
   * pattern. Distinct from `!restageStoredArgument`, which is also true when the
   * marker is absent — absence is not evidence that the running graph is this
   * pattern, only the lack of evidence that it is not.
   */
  storedSetupMatches: boolean;

  /**
   * Leave the completion marker as it stands. The marker says an identity's
   * argument was staged along with its internal cells and result projection,
   * and a later setup that finds it matching re-stages and validates nothing.
   * A caller that deliberately leaves the argument alone has not staged all of
   * that, so it leaves the marker saying what it said.
   */
  leaveCompletionMarker?: boolean;
}

/**
 * What the setup-completion marker on `resultCell` says about `entryRef`:
 * `"matches"` (staged by this pattern), `"other"` (staged by a different
 * version), or `"absent"` (nothing recorded).
 *
 * Three states rather than a boolean, because the two ways of not being
 * `"other"` license different things. `"matches"` is positive evidence that the
 * running graph is this pattern; `"absent"` is no evidence at all, and code
 * that collapses them writes state describing a version that may not be there.
 *
 * `patternIdentity` alone cannot answer this, because an update can move the
 * pointer before any setup runs. `PiecesController`'s roll-forward heal
 * commits the candidate's identity and then calls `runSynced`, and when that
 * second commit fails the root is left with its pointer moved and no setup at
 * all — to boot through `PiecesController`'s cold-start setup repair. Either
 * way the pointer already names the pattern being set up, so comparing
 * pointers reports "same pattern" for what is in fact an update. A
 * caller that hands setup a pattern the pointer does not name yet — `cf piece
 * setsrc`, which positively asserts the pointer has NOT moved, or the ordinary
 * default-root apply — is already recognized as a change without this.
 *
 * The completion marker is the signal that survives that: `#applySetupState`
 * stamps `patternSetupIdentity` only once it has staged this identity's schema,
 * arguments, internal cells and result projection, so a marker naming another
 * version means the stored argument was staged against another version's schema
 * and must be re-staged — and re-validated — against this one.
 *
 * Not every caller wants that conclusion, so this is a signal rather than a
 * policy: the nested-piece instantiation repair re-verifies the pinned identity
 * itself and opts out (`restageStoredArgument: false`), because it is the same
 * pattern rebuilding its own internal cells rather than an update.
 *
 * For the RE-STAGE decision specifically, an ABSENT marker reads as "same",
 * deliberately — `storedSetupMatches` is what callers use when they need the
 * positive fact instead. It cannot distinguish a
 * pending update from a root written before the marker existed, and re-staging
 * every such root would validate — and rewrite defaults over — arguments no
 * update is touching, turning a legacy doc into a piece that will not start.
 * That exemption currently covers most stored roots rather than a rare tail:
 * the marker itself is recent, so a root written before it exists gets one
 * unvalidated setup, and it is the aged roots — the ones most likely to hold an
 * argument a new schema cannot read — that are exempt for that one setup.
 */
type StoredSetupMarker = "matches" | "other" | "absent";

// `sessionRef` is a KEYLESS piece's session-side stand-in for the durable
// completion marker (see `Runner.#sessionPatternPointers`): the never-durable
// contract skips the `patternSetupIdentity` stamp for a keyless piece, and
// without a marker every re-setup of a re-derived sub-piece (a lift
// returning a pattern) would read "absent" and restage its own running
// setup.
function storedSetupMarker(
  resultCell: Cell<unknown>,
  entryRef: { identity: string; symbol: string },
  sessionRef?: { identity: string; symbol: string },
): StoredSetupMarker {
  const stagedRef = getPatternSetupIdentityRef(resultCell) ?? sessionRef;
  if (stagedRef === undefined) return "absent";
  return patternIdentityKey(stagedRef) === patternIdentityKey(entryRef)
    ? "matches"
    : "other";
}

function dedupeNormalizedLinks(
  links: readonly NormalizedFullLink[],
): NormalizedFullLink[] {
  const deduped: NormalizedFullLink[] = [];
  for (const link of links) {
    if (deduped.some((existing) => areNormalizedLinksSame(existing, link))) {
      continue;
    }
    deduped.push(link);
  }
  return deduped;
}

/**
 * Each of `links` at every scope: a write to a document whose instance scope
 * is decided only when it is written, declared so that a write surface keyed
 * by scope covers whichever instance it turns out to be.
 */
function atEveryScope(
  links: readonly NormalizedFullLink[],
): NormalizedFullLink[] {
  return links.flatMap((link) =>
    (["space", "user", "session"] as const).map((scope) => ({
      ...link,
      scope,
    }))
  );
}

/**
 * A started piece's registration: the cancel that retires it, carrying
 * whether the pattern graph it was installed with is still there. The
 * registration outlives that graph — a refused instantiation commit retires
 * the graph and the recovery installs another under the same registration —
 * so a caller asking what the piece can serve right now reads the probe
 * rather than the registration's presence.
 */
type PieceRegistration = Cancel & {
  graphIsInstalled: () => boolean;

  /**
   * The program whose graph is installed, for a registration that tracks it:
   * the pattern pointer it was instantiated as, absent for a pattern with no
   * durable pointer, and whether it registers no computation under the piece
   * (`Runner.pieceCurrencyFacts()`). `undefined` while no graph is installed.
   */
  installedProgram?: () => {
    ref?: { identity: string; symbol: string };
    computesNothing: boolean;
  } | undefined;
};

/**
 * A piece-start commit that failed, as `Runner.#reportPieceStartCommitFailure()`
 * reports it. The started graph's setup writes did not land.
 */
type PieceStartCommitFailure = {
  /** The commit's action identity, which names the piece. */
  actionId: string;

  /** Storage's verdict on the commit, or what else cut it short. */
  error: unknown;
};

/**
 * Settlement of a self-minted piece instantiation commit, following the
 * retries a recoverable refusal takes: the failure it reported, or `undefined`
 * when its setup writes landed or nothing was lost.
 */
type PieceInstantiationSettlement = Promise<
  PieceStartCommitFailure | undefined
>;

/** A resident view graph whose unavailable bindings can resume independently. */
export type ViewPieceRegistration = PieceRegistration & {
  /** Binds newly available nodes; returns false if this registration retired. */
  resume(): boolean;
};

/** One shared piece registration with a node group per selected program. */
type ScopedPieceRegistration = PieceRegistration & {
  piece: string;
  variants: Map<string, PieceRegistration>;

  /** The program each of `variants` runs, under the same key. */
  programs: Map<string, Pattern>;

  /**
   * The instances of the piece's result document that record a source
   * origin, by scope key, as the pointer coordinator last read each.
   */
  originInstances: Set<ScopeKey>;
  ensure(tx: IExtendedStorageTransaction, pattern: Pattern): void;
  wake(): void;
};

/** A node group's local ownership within a shared piece registration. */
type PieceVariantRegistration = {
  registrations: Map<string, PieceRegistration>;
  selection: ImplementationSelection;
};

/** The in-flight follows of one registration of a piece's pattern watcher. */
type WatcherFollows = {
  /** Follows that have not settled. */
  pending: Set<Promise<unknown>>;

  /** Resolves when the registration is cancelled. */
  cancelled: Promise<void>;

  /** Whether the registration has been cancelled. */
  isCancelled: boolean;
};

export class Runner {
  /** Scoped defaults in a caller-owned setup share its commit or abort. */
  readonly #callerOwnedSetupTransactions = new WeakSet<
    IExtendedStorageTransaction
  >();

  /**
   * The transactions a setup runs in that are the ones it was asked in: the
   * transaction a caller hands `run`, `setup`, `runSynced` or
   * `runInTransaction`, or one `setup` or `runSynced` makes for that call as
   * it is made. A `run` given no transaction is not one: that is how a
   * continuation starts a pattern an earlier transaction chose, such as
   * wish's suggestion fetch, so the reads that decided it are in that earlier
   * transaction. Only these are added, at those entry points; a setup nested
   * in another, such as a pattern node instantiated with its parent, takes
   * whatever standing the transaction already has. Only a setup in one of
   * these restates a result wiring it finds unchanged (§8.9.1.3). A
   * transaction the runner makes later, for a start deferred out of an asking
   * transaction or a swap, has that standing too when it carries the reads
   * that decided it from an asking one that is committing or committed
   * (`#carriedStanding`).
   * A setup the runtime starts on its own and hands a transaction, a repair
   * or a continuation, is added too, though it holds none of those reads
   * either, so its membership re-mint can drop a clause they carried; it is
   * also one of `#runtimeStartedSetupTransactions`, which keeps the value of
   * a result holding data out of that re-mint. Every other setup
   * transaction, a repair's the runner makes itself or a swap's that no setup
   * here staged, is not added, so it leaves the stored membership.
   */
  readonly #askingSetupTransactions = new WeakSet<
    IExtendedStorageTransaction
  >();

  /**
   * The asking transactions (`#askingSetupTransactions`) a setup the runtime
   * started on its own runs in (`runtimeStarted`), and the ones the runner
   * makes later carrying the reads of one of them (`#runDecisionOf()`). They
   * hold none of the reads that chose the pattern, so a setup in one leaves
   * the value of an unchanged result holding data as stored (§8.9.1.3).
   */
  readonly #runtimeStartedSetupTransactions = new WeakSet<
    IExtendedStorageTransaction
  >();

  /**
   * For a transaction the runner made to carry a deferred run's decision
   * (`#runDecisionOf()`), whether it has the asking standing now: whether the
   * transaction whose reads it carries had that standing and has committed
   * or is committing. While that transaction is still open, and for good if
   * it is aborted or refused, the carrying transaction is not an asking one,
   * so a caller that aborts changes no stored label through it.
   */
  readonly #carriedStanding = new WeakMap<
    IExtendedStorageTransaction,
    () => boolean
  >();

  #runtime: Runtime;
  readonly #cancels = new Map<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    PieceRegistration
  >();
  #allCancels = new Set<Cancel>();
  #scopedPieces = new Map<string, ScopedPieceRegistration>();
  #scopedChildOwners = new Map<string, Set<object>>();

  /**
   * In-flight unloadable-pointer roll-forward commits. Deliberately outside the
   * scheduler, like `SourceReconciler`'s passes — `Runtime.dispose()` settles
   * both before the storage sessions they write through close. Bounded local
   * commits only.
   */
  #pendingPointerCommits = new Set<Promise<unknown>>();

  /**
   * In-flight watcher pattern-load attempts. _Never_ awaited by `dispose()`: a
   * load can be arbitrarily slow or wedged (network), and the fire-and-forget
   * design guards post-settle work with lifecycle epochs instead — awaiting
   * them would let one held load hang teardown. Tracked solely so tests can
   * synchronize deterministically under the frozen-clock preload, where
   * wall-clock polling cannot observe this work.
   */
  #pendingWatcherPatternLoads = new Set<Promise<unknown>>();

  /**
   * The entries of `#pendingWatcherPatternLoads`, by the doc key of the piece
   * whose watcher started each, under the watcher registration that did. A
   * caller that moved a running piece's pattern pointer waits on that piece's
   * entries alone (see `patternPointerFollowed()`), so that another piece's
   * slow load does not hold it. A piece with nothing in flight has no entry.
   * A cancelled registration's entry stays until its loads settle, which
   * takes as long as their storage reads do, and is not waited on.
   */
  #watcherFollowsByPiece = new Map<string, WatcherFollows>();

  /**
   * In-flight catch-up recoveries of commit-gated starts whose transaction lost
   * its basis to the serving side's own first-hydration materialization (see
   * `#catchUpAndStartOnStaleRead()`). _Never_ awaited by `dispose()`, for
   * the same reason as the watcher loads above: the readiness gate they await
   * is a session catch-up, which a closing runtime may never reach, and a
   * cancelled ownership already tombstones the work. Tracked solely so tests
   * can synchronize deterministically.
   */
  #pendingDeferredStartCatchUps = new Set<Promise<unknown>>();

  /**
   * In-flight settlements of self-minted piece instantiations, which commit
   * asynchronously. Their local graph is speculative until the commit and any
   * serving-wave settlement succeed, so a stale-read refusal or contribution
   * drop tears down that exact node group and re-instantiates it against the
   * repaired view, for a bounded number of rounds. This set is a deterministic
   * test seam: disposal relies on the registration and lifecycle guards rather
   * than waiting for a readiness gate or a wave that a closing serving loop may
   * abandon.
   */
  #pendingPieceInstantiationSettlements = new Set<Promise<unknown>>();

  /**
   * Results this runner prepared, so a later start of the same result can reuse
   * the cells it already assembled instead of re-syncing dependencies and
   * rehydrating a snapshot. This map and `#locallyStoppedResults` are
   * shortcuts: a missing entry costs a slower start, never a wrong one. They
   * are bounded for that reason — a result key names one result document, and a
   * pattern that keeps starting and stopping children adds keys it will never
   * revisit.
   */
  readonly #locallyPreparedResults = new BoundedKeyMap<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    string
  >(RESULT_SHORTCUT_LIMIT);

  /** Results this runner stopped, paired with `#locallyPreparedResults`. */
  readonly #locallyStoppedResults = new BoundedKeyMap<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    string
  >(RESULT_SHORTCUT_LIMIT);

  /**
   * Successful event-result starts that are still live in this runner. This is
   * intentionally local and bounded by live starts: it lets a sequential
   * redelivery avoid re-materializing an already-won result before the
   * create-only receipt guard rejects the duplicate. It is not a replacement
   * for the system-wide commit precondition.
   */
  #locallyCommittedHandlerResultStarts = new Set<
    `${MemorySpace}/${ScopeKey}/${URI}`
  >();

  /**
   * Diagnostic counter, for tests (the loud-no-op pin): served receipt writes
   * skipped as write-once CAS losses — the handling's result cell already held
   * a value when the serving run went to write it
   * (`handleJavaScriptHandlerResult()`'s serving-side write, `events.md` §4,
   * "Result carriage"). Each skip also logs a warn line; this is the
   * machine-readable half.
   */
  #servedReceiptCasLosses = 0;

  /**
   * Results started in their own right rather than as part of an enclosing
   * pattern, which is what navigating to a nested result does. An enclosing
   * pattern releasing such a result leaves it running; only stopping it
   * directly ends it.
   */
  #independentlyStartedResults = new Set<
    `${MemorySpace}/${ScopeKey}/${URI}`
  >();

  /**
   * The running pieces whose registration a start asked for one passing
   * reason installed, an event's delivery (`RunnerStartOptions.forEvent`) or a
   * read (`RunnerStartOptions.forRead`), by result document, while no other
   * start, and no enclosing pattern, has asked for them since. An entry's
   * registration is the one `#cancels` holds for its document: every removal
   * from `#cancels` drops the entry with it.
   */
  #transientStarts = new Map<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    TransientStart
  >();

  /** How many event starts `#transientStarts` has been given, for
   * `eventStartMark`. */
  #eventStartCount = 0;

  /**
   * The patterns a handler's result is set up from. A child one of them
   * instantiates was made by an event, not by its parent's program, so no
   * release of the parent re-instantiates it, whichever space it is in.
   */
  #handlerResultPatterns = new WeakSet<Pattern>();

  /**
   * The piece whose handler produced each receipt a handler's result is set
   * up into, by the receipt's document key. A receipt is a keyless piece,
   * which records no creator, so a child the result instantiates takes the
   * producing piece's record instead (`#pieceCreatorFor`). The child is set
   * up after the receipt's own setup returns, so an entry outlives that
   * setup; a handler that returns no pattern adds none. Bounded like the
   * pointer maps, since every handled event that returns a pattern adds one:
   * a child whose entry was evicted records no creator, so nothing it writes
   * is reclassified, which fails closed.
   */
  #receiptProducers = new BoundedKeyMap<
    string,
    { id: URI; space: MemorySpace }
  >(RESULT_SHORTCUT_LIMIT);

  /** See {@link #releaseServedHandlerResult}: set for the length of its release. */
  #releasingServedResult = false;

  /**
   * Registrations a run installed in a transaction that did not land, by
   * result document: one refused for a stale basis, whose registration is
   * kept, or one refused or withdrawn otherwise whose registration has a
   * lifetime of its own. The run keeps such a registration, but its graph read
   * setup writes that never landed, and a winner's writes do not stand in for
   * all of them: a nested child whose scope is not `space` has instances only
   * this runtime writes. The next run of the same result retires the
   * registration first, so the setup it re-issues instantiates the graph again
   * instead of reusing one that holds nothing.
   */
  #registrationsInstalledByRefusedRuns = new Map<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    Cancel
  >();

  /**
   * For each action, the documents whose load, asked for by a run of it kept
   * in transit (`#keepsResultInTransit()`), failed, or settled with the
   * document still in transit (`#transitAbsences()`), as a load from a space
   * that refuses this replica settles (the store's ledger records no failure
   * for one: the document is absent for its reader). Such a document is no
   * longer on its way, so a later run refused for it clears its result rather
   * than keeping it and asking for the load again. A load that delivered its
   * document is not recorded, so a later transit of it, as a replaced
   * replica's, keeps the result again.
   */
  readonly #settledTransitLoads = new WeakMap<Action, Set<string>>();

  /**
   * Tombstones for `#sessionPatternPointers` entries dropped by _capacity
   * eviction_ — never by the sanctioned removals (a real pattern's durable
   * stamps superseding the pointer; a failed staging's cleanup). Each records
   * the _pointer_ the eviction dropped, and the zero-evidence restage exemption
   * in `#setupInternal()` consults it: an evicted pointer is evidence unknown,
   * not no evidence. A re-setup with a _different_ identity takes the
   * conservative restage the un-evicted state would have taken — without the
   * tombstone, eviction silently skipped that revalidation. A re-setup with the
   * _same_ identity is evidence _agreeing_ with the stored setup (the mint is a
   * stable content hash of the pattern structure), so it keeps the exemption's
   * protective verdict: forcing a restage there would strictly validate a
   * stored argument the original staging never validated — the cf-get replay
   * breakage the exemption exists to prevent, manufactured in-session past 4096
   * setups. Entries are never individually removed (the doubt they record stays
   * true for every state that consults them); bounded like the pointer map
   * itself, so a doubly-blown bound degrades honestly to the designed
   * zero-evidence verdict.
   */
  #evictedSessionPatternPointers = new BoundedKeyMap<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    { identity: string; symbol: string }
  >(RESULT_SHORTCUT_LIMIT);

  /**
   * _Session_-side pattern pointers for _keyless_ pieces. A hand-built
   * pattern's setup does not stamp its session-synthetic `keyless:` ref durably
   * (the never-durable contract), but the in-session flows that need that
   * pointer are sanctioned and go through this map instead: a separate
   * `start(resultCell)` after setup, `setup()`/`run()` without a pattern,
   * restart after `stop()`, and the setup-reuse marker (`storedSetupMarker()`)
   * that lets a re-derived sub-piece (a lift returning a pattern) reuse its
   * running setup rather than restage it. Served transactions stage their
   * pointer in a transaction-local overlay and publish it here only after
   * acceptance, including wave settlement. Client setup publishes eagerly and
   * restores the accepted pointer on failure. A real pattern's accepted stamps
   * supersede its keyless pointer. This map dies with the session. Bounded like
   * the shortcut maps beside it. Eviction costs the designed no-pattern-meta
   * verdict (the piece's producer re-derives it), a restage, or a loud
   * moved/not-current abort — with one guarded corner: absence alone would read
   * as the fresh-session _zero-evidence_ state and skip the restage validation,
   * so evictions leave a tombstone (above) and the exemption treats evicted as
   * evidence-unknown → restage.
   */
  readonly #sessionPatternPointers = new BoundedKeyMap<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    { identity: string; symbol: string }
  >(RESULT_SHORTCUT_LIMIT, {
    onEvict: (key, pointer) =>
      this.#evictedSessionPatternPointers.set(key, pointer),
  });

  /**
   * The children a start's pre-sync found each named instance carries over,
   * by result cell and then by instance name, so that the pre-sync binds a
   * carried-over child before setup records it in `instanceChildren`.
   */
  readonly #preparedCarryOvers = new BoundedKeyMap<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    Map<string, NormalizedFullLink>
  >(RESULT_SHORTCUT_LIMIT);

  /** Served pointer writes remain private to their transaction until accepted. */
  readonly #stagedSessionPatternPointers = new WeakMap<
    IExtendedStorageTransaction["tx"],
    Map<`${MemorySpace}/${ScopeKey}/${URI}`, {
      pointer: { identity: string; symbol: string } | undefined;
      resultCell: Cell<unknown>;
    }>
  >();

  /**
   * _Session_-side pattern-swap channel for _running_ pieces, the third stamp
   * stand-in. With keyless stamps never durable, a `run()` over an
   * already-registered piece requests the swap here, handing the _live_ pattern
   * value straight to the watcher's own swap closure (same guards, same
   * fail-closed setup) — the machinery a re-derived child (a lift returning a
   * pattern) otherwise reaches through the durable stamp: setup writes the new
   * `patternIdentity`, the piece's meta watcher fires, and `swapToPattern()`
   * cancels the old graph and instantiates the new one. Real patterns keep the
   * durable-stamp path. Registered by `setupPatternWatcher()`, removed with the
   * piece's cancel group.
   */
  #sessionPatternSwaps = new Map<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    (pattern: Pattern, ref: { identity: string; symbol: string }) => void
  >();

  /**
   * What decided the latest committed setup of each running piece, for the
   * swap that setup's pattern reaches it by (`#runDecisionOf()`). A running
   * piece takes the pattern a setup staged in transactions of its own, the
   * swap's setup and the instantiation of the new graph, so they carry it
   * (CFC §8.9.2). An entry names the pattern it was set up with, and only a
   * swap to that pattern takes it.
   */
  readonly #runDecisions = new Map<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    { pattern: string; carry: (to: IExtendedStorageTransaction) => void }
  >();

  /**
   * Commit-gated starts that have not installed a registration yet, indexed by
   * result so an explicit stop can tombstone them before installation.
   */
  readonly #pendingDeferredStarts = new Map<
    `${MemorySpace}/${ScopeKey}/${URI}`,
    Set<DeferredCancelOwnership>
  >();

  /**
   * Pieces this runner has named before running them — set up elsewhere and
   * reached through a link crossing — keyed by result: the name-sync while
   * it is in flight, and once it has landed the identity of the pattern it
   * landed for. A run under another pattern probes again: an upgrade can add
   * an internal cell the crossing never delivered. Bounded like the other
   * result shortcuts; an evicted entry costs a probe, never a wrong verdict.
   *
   * A name-sync that rejects lands all the same. The run proceeds over what
   * is local, with its own subscriptions fetching the rest and the rejection
   * logged as the signal. The cached landing skips the probes for this piece
   * only while its pattern identity matches the run, a transient rejection
   * included. Eviction or replacement by another pattern's landing can cause
   * another probe and hold. Recording the landing lets the deferred run's
   * re-check pass the gate. A caller-owned setup only names dependencies;
   * its defaults remain in the caller's commit. That landing cannot stand
   * in for the default preparation of a later independently owned start.
   */
  readonly #namedFamilies = new BoundedKeyMap<
    string,
    | { pending: Promise<void>; initializesDefaults: boolean }
    | { landed: string; defaultsPrepared: boolean; seedInRun: boolean }
  >(RESULT_SHORTCUT_LIMIT);

  /**
   * The nested instances a resume pre-sync of this runner has planned and
   * named, by family key, each with the identity key of the pattern it was
   * planned under. A pre-sync plans each nested instance's nodes against
   * its stored argument and names what they read, so a name-sync of that
   * instance under the same pattern would make the same requests and
   * deliver nothing more; the gate before such an instance's own start
   * probes its owned cells, which a seed may still be owed, taking a
   * derived cell's record for the cell where no seed is
   * (`ownedCellRecordSuffices`), and skips the argument walk. Bounded like
   * `#locallyPreparedResults`: a missing entry costs a walk, or a hold on a
   * derived cell that holds no value, never a wrong verdict.
   */
  readonly #presyncNamedInstances = new BoundedKeyMap<string, string>(
    RESULT_SHORTCUT_LIMIT,
  );

  /**
   * Observer of every node plan the resume pre-sync builds, by the piece
   * planned and the node, for a test counting plans against the tree's
   * `(instance, node)` pairs; `node` is the plan of one of the pattern's
   * nodes, `owned` the plan of a pattern node made to find its child.
   * Unset outside tests.
   */
  #presyncPlanRecorder:
    | ((piece: string, node: Node, site: "node" | "owned") => void)
    | undefined;

  /**
   * The bindings of the javascript, passthrough and raw nodes this runner
   * has planned, weighed by their inputs documents.
   */
  readonly #nodeIOBindings = new NodeBindingMemo<NodeIOBinding>({
    capacity: NODE_BINDING_LIMIT,
    maxWeight: NODE_BINDING_WEIGHT_LIMIT,
    weigh: (binding) =>
      nodeBindingInputsWeight(binding.inputsCell.getAsNormalizedFullLink().id),
  });

  /**
   * The bindings of the pattern nodes this runner has planned, weighed by
   * the node count of their bound children.
   */
  readonly #patternNodeBindings = new NodeBindingMemo<PatternNodeBindingCore>({
    capacity: NODE_BINDING_LIMIT,
    maxWeight: NODE_BINDING_WEIGHT_LIMIT,
    weigh: (binding) => binding.child.nodes.length * BOUND_CHILD_NODE_WEIGHT,
  });

  /**
   * Observer of every node binding this runner computes, by the piece bound
   * and the node, for a test counting bindings against the tree's
   * `(instance, node)` pairs. A binding the runner already holds is not
   * computed, and so not reported. Unset outside tests.
   */
  #nodeBindingRecorder: ((piece: string, node: Node) => void) | undefined;

  /**
   * Observer of every child document the displaced-child guard reads, by
   * document id, for a test of which children a setup reads. Unset outside
   * tests.
   */
  #displacedChildReadRecorder: ((child: string) => void) | undefined;

  /**
   * The macrotask yield the resume pre-sync takes between the syncs of a
   * wave. Issuing a sync sends its watch frame, and the walk that prepares
   * each is synchronous work, so a wave of hundreds would otherwise send
   * for seconds while the answers to its first frames waited unread at the
   * socket.
   */
  #resumeYield = new CooperativeYield();

  /**
   * Two-level memo of what each result cell holds: outer key the result _doc_
   * (space/id), inner key the resolved scope _instance_, value a hash of the
   * pattern's encodable form — what `#writeJavaScriptActionResult()` compares
   * to decide whether a returned sub-pattern has changed. The inner key is the
   * _same_ per-run resolved `ScopeKey` that selects the `byScope` result cell:
   * a serving runtime materializes one child per demanded instance, and a
   * doc-level (or service-identity-resolved) key would make the _second_
   * demanded instance look unchanged and skip its child materialization. The
   * outer doc key is what change notifications can name (they carry scope by
   * _name_, which cannot address per-run instances), so eviction drops the
   * whole doc's entry — over-eviction across instances is safe: re-preparing an
   * unchanged pattern is idempotent.
   */
  readonly #resultPatternCache = new Map<
    `${MemorySpace}/${URI}`,
    Map<ScopeKey, string>
  >();

  /**
   * Epoch which invalidates asynchronous start/resume continuations when
   * `stopAll()` begins. A later explicit start captures the new epoch and may
   * proceed normally.
   */
  #lifecycleEpoch = 0;

  /**
   * Per-result generation for starts that have not installed their cancel group
   * yet. `stop(result)` advances it so an in-flight sync or listing cannot
   * start that piece after the caller has already stopped it. Entries exist
   * only while at least one tracked start attempt for that doc is unsettled.
   */
  #startGenerationByDoc = new Map<string, number>();

  #activeStartAttemptsByDoc = new Map<string, Set<StartAttempt>>();

  /**
   * Every unsettled start attempt. Covers the pre-resolution window where a
   * link attempt does not know its eventual target doc and therefore cannot
   * appear in the per-doc index yet.
   */
  readonly #activeStartAttempts = new Set<StartAttempt>();

  /**
   * The attempt a concurrent `start()` of the same doc joins, keyed by the doc
   * the call entered through. One entry per doc: the newest attempt that is
   * still current. Entries are removed when their attempt settles; a stale
   * entry (stop moved the doc's generation, or the epoch changed) is
   * overwritten by the fresh attempt that replaces it.
   */
  #inFlightStartsByDoc = new Map<string, StartAttempt>();

  /**
   * The syncer a test supplies around the dependency pre-sync; `undefined`
   * means the runner's own.
   */
  #dependencySyncer: DependencySyncer | undefined = undefined;

  /** `NAMING_PROBE_BUDGET`, lowered by a test to reach the spent-budget hold. */
  #namingProbeBudget = NAMING_PROBE_BUDGET;

  /**
   * The committer a test supplies around a commit-gated start's commit;
   * `undefined` means the runner's own.
   */
  #deferredStartCommitter: DeferredStartCommitter | undefined = undefined;

  #crossSpaceChildSpaces = new WeakMap<
    IExtendedStorageTransaction,
    MemorySpace[]
  >();

  /** The subscriber registered below, kept so disposal can hand it back.
   * `subscribe` returns nothing, so the ARGUMENT is the only handle there
   * will ever be — building one inline leaves it unreachable. */
  readonly #storageSubscription: IStorageSubscription;

  /** Constructs an instance running pieces for `runtime`. */
  constructor(runtime: Runtime) {
    this.#runtime = runtime;
    this.#storageSubscription = this.#createStorageSubscription();
    this.#runtime.storageManager.subscribe(this.#storageSubscription);
  }

  /**
   * The result and pointer tables, the start-attempt set, the dependency
   * syncer and deferred-start committer a test may supply, the setup,
   * storage-subscription, commit-gated run, ownership, key, sync, walk, and
   * retry steps, the implementation invoker, the node planner, which a
   * test drives directly, the wave kick, the repeat of a scoped-default
   * seed a wave dropped, the named-family gate's absence and argument-link
   * probes, the count of node bindings held
   * and the step that drops them, and the pre-sync plan recorder, node
   * binding recorder and resume yield a test installs.
   */
  get accessForTestingOnly(): {
    scopedProgramCounts(): Array<{ piece: string; variants: number }>;
    readonly locallyPreparedResults: BoundedKeyMap<
      `${MemorySpace}/${ScopeKey}/${URI}`,
      string
    >;
    readonly locallyStoppedResults: BoundedKeyMap<
      `${MemorySpace}/${ScopeKey}/${URI}`,
      string
    >;
    readonly sessionPatternPointers: BoundedKeyMap<
      `${MemorySpace}/${ScopeKey}/${URI}`,
      { identity: string; symbol: string }
    >;
    readonly resultPatternCache: Map<
      `${MemorySpace}/${URI}`,
      Map<ScopeKey, string>
    >;
    readonly activeStartAttempts: Set<StartAttempt>;
    dependencySyncer: DependencySyncer | undefined;
    deferredStartCommitter: DeferredStartCommitter | undefined;
    namingProbeBudget: number;
    createStorageSubscription(): IStorageSubscription;
    setupInternal<T, R>(
      providedTx: IExtendedStorageTransaction | undefined,
      patternOrModule: Pattern | Module | undefined,
      argument: T,
      resultCell: Cell<R>,
      validationOptions?: SetupValidationOptions,
    ): SetupResult<R>;
    runPatternAfterSuccessfulCommit<T>(
      tx: IExtendedStorageTransaction,
      resultCell: Cell<T>,
      pattern: Pattern,
      inputs: FabricValue,
      markCreateOnlyResult?: boolean,
      speculativeConsequence?: { eventId: string },
    ): Cancel;
    runWithStartOwnership<T, R>(
      providedTx: IExtendedStorageTransaction | undefined,
      patternOrModule: Pattern | Module | undefined,
      argument: T,
      resultCell: Cell<R>,
      options?: RunnerRunOptions,
    ): RunResult<R>;
    getDocKey(cell: Cell<any>): `${MemorySpace}/${ScopeKey}/${URI}`;
    collectWritableCellArgumentLinks(
      argumentSchema: JSONSchema | undefined,
      value: unknown,
      resultCell: Cell<any>,
      writeInputPaths?: readonly (readonly string[])[],
    ): NormalizedFullLink[];
    collectArgumentSchedulerReadLinks(
      argumentSchema: JSONSchema | undefined,
      value: unknown,
      resultCell: Cell<any>,
    ): NormalizedFullLink[];
    resolvePendingSpaceNamesAndRetry(
      frame: Frame,
      tx?: IExtendedStorageTransaction,
    ): Promise<never>;
    invokeJavaScriptImplementation(
      module: Module,
      fn: (...args: any[]) => any,
      argument: unknown,
    ): unknown;
    nodePlan(
      tx: IExtendedStorageTransaction,
      node: Node,
      resultCell: Cell<any>,
      pattern: Pattern,
    ): NodePlan;
    presyncPlanRecorder:
      | ((piece: string, node: Node, site: "node" | "owned") => void)
      | undefined;
    nodeBindingRecorder: ((piece: string, node: Node) => void) | undefined;
    forgetNodeBindings(): void;
    readonly heldNodeBindings: number;
    displacedChildReadRecorder: ((child: string) => void) | undefined;
    resumeYield: CooperativeYield;
    kickResumeWave(
      cells: readonly Cell<any>[],
      kick: (cell: Cell<any>) => Promise<unknown>,
    ): Promise<void>;
    seedAgainIfDropped(
      settlement: NonNullable<ReturnType<typeof waveSettlementOf>>,
      instance: ResumePatternInstance,
      owed: readonly NormalizedFullLink[],
      identity: ScopeKeyIdentity | undefined,
      isCurrent: () => boolean,
      options: { retry: boolean; onLost?: () => void },
    ): Promise<void>;
    absenceUnexamined(
      readTx: IExtendedStorageTransaction,
      links: readonly NormalizedFullLink[],
    ): boolean;
    argumentLinksAbsent(
      argument: unknown,
      argumentLink: NormalizedFullLink,
      resultCell: Cell<any>,
      readTx: IExtendedStorageTransaction,
      present: (link: NormalizedFullLink) => boolean,
    ): boolean;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      scopedProgramCounts: () =>
        [...this.#scopedPieces.values()].map(
          (registration) => ({
            piece: registration.piece,
            variants: registration.variants.size,
          }),
        ),
      locallyPreparedResults: this.#locallyPreparedResults,
      locallyStoppedResults: this.#locallyStoppedResults,
      sessionPatternPointers: this.#sessionPatternPointers,
      resultPatternCache: this.#resultPatternCache,
      activeStartAttempts: this.#activeStartAttempts,
      get dependencySyncer() {
        return outerThis.#dependencySyncer;
      },
      set dependencySyncer(value) {
        outerThis.#dependencySyncer = value;
      },
      get deferredStartCommitter() {
        return outerThis.#deferredStartCommitter;
      },
      set deferredStartCommitter(value) {
        outerThis.#deferredStartCommitter = value;
      },
      get namingProbeBudget() {
        return outerThis.#namingProbeBudget;
      },
      set namingProbeBudget(value) {
        outerThis.#namingProbeBudget = value;
      },
      createStorageSubscription: () => this.#createStorageSubscription(),
      setupInternal: (
        providedTx,
        patternOrModule,
        argument,
        resultCell,
        validationOptions,
      ) =>
        this.#setupInternal(
          providedTx,
          patternOrModule,
          argument,
          resultCell,
          validationOptions,
        ),
      runPatternAfterSuccessfulCommit: (
        tx,
        resultCell,
        pattern,
        inputs,
        markCreateOnlyResult,
        speculativeConsequence,
      ) =>
        this.#runPatternAfterSuccessfulCommit(
          tx,
          resultCell,
          pattern,
          inputs,
          markCreateOnlyResult,
          speculativeConsequence,
        ),
      runWithStartOwnership: (
        providedTx,
        patternOrModule,
        argument,
        resultCell,
        options,
      ) =>
        this.#runWithStartOwnership(
          providedTx,
          patternOrModule,
          argument,
          resultCell,
          options,
        ),
      getDocKey: (cell) => this.#getDocKey(cell),
      collectWritableCellArgumentLinks: (
        argumentSchema,
        value,
        resultCell,
        writeInputPaths,
      ) =>
        this.#collectWritableCellArgumentLinks(
          argumentSchema,
          value,
          resultCell,
          writeInputPaths,
        ),
      collectArgumentSchedulerReadLinks: (argumentSchema, value, resultCell) =>
        this.#collectArgumentSchedulerReadLinks(
          argumentSchema,
          value,
          resultCell,
        ).links,
      resolvePendingSpaceNamesAndRetry: (frame, tx) =>
        this.#resolvePendingSpaceNamesAndRetry(frame, tx),
      invokeJavaScriptImplementation: (module, fn, argument) =>
        this.#invokeJavaScriptImplementation(module, fn, argument),
      nodePlan: (tx, node, resultCell, pattern) =>
        this.#nodePlan(tx, node, resultCell, pattern),
      get presyncPlanRecorder() {
        return outerThis.#presyncPlanRecorder;
      },
      set presyncPlanRecorder(value) {
        outerThis.#presyncPlanRecorder = value;
      },
      get nodeBindingRecorder() {
        return outerThis.#nodeBindingRecorder;
      },
      set nodeBindingRecorder(value) {
        outerThis.#nodeBindingRecorder = value;
      },
      forgetNodeBindings: () => {
        this.#nodeIOBindings.clear();
        this.#patternNodeBindings.clear();
      },
      get heldNodeBindings() {
        return outerThis.#nodeIOBindings.size +
          outerThis.#patternNodeBindings.size;
      },
      get displacedChildReadRecorder() {
        return outerThis.#displacedChildReadRecorder;
      },
      set displacedChildReadRecorder(value) {
        outerThis.#displacedChildReadRecorder = value;
      },
      get resumeYield() {
        return outerThis.#resumeYield;
      },
      set resumeYield(value) {
        outerThis.#resumeYield = value;
      },
      kickResumeWave: (cells, kick) => this.#kickResumeWave(cells, kick),
      seedAgainIfDropped: (
        settlement,
        instance,
        owed,
        identity,
        isCurrent,
        options,
      ) =>
        this.#seedAgainIfDropped(
          settlement,
          instance,
          owed,
          identity,
          isCurrent,
          options,
        ),
      absenceUnexamined: (readTx, links) =>
        this.#absenceUnexamined(readTx, links),
      argumentLinksAbsent: (
        argument,
        argumentLink,
        resultCell,
        readTx,
        present,
      ) =>
        this.#argumentLinksAbsent(
          argument,
          argumentLink,
          resultCell,
          readTx,
          present,
        ),
    };
  }

  /** Registrations of running pieces, by space, scope, and document. */
  get cancels(): Map<`${MemorySpace}/${ScopeKey}/${URI}`, PieceRegistration> {
    return this.#cancels;
  }

  /**
   * The count of event starts so far, for `eventStartsSince()`: the pieces
   * an event's delivery starts from now on are the ones it returns.
   */
  get eventStartMark(): number {
    return this.#eventStartCount;
  }

  /**
   * Served receipt writes skipped as write-once CAS losses: the handling's
   * result cell already held a value when the serving run went to write it.
   * Each skip also logs a warn line; this is the machine-readable half.
   */
  get servedReceiptCasLosses(): number {
    return this.#servedReceiptCasLosses;
  }

  /**
   * The SESSION-side pattern pointer for a keyless piece this runner set up, or
   * undefined. The piece layer's read-through: a keyless piece carries no
   * durable `patternIdentity` (the never-durable contract), so consumers of the
   * durable meta consult this before concluding the piece has no pattern.
   * Session-scoped by construction — a fresh runtime correctly finds nothing.
   */
  sessionPatternPointerFor(
    resultCell: Cell<unknown>,
  ): { identity: string; symbol: string } | undefined {
    return this.#sessionPatternPointer(resultCell);
  }

  /** Reads the caller's staged pointer before the accepted session pointer. */
  #sessionPatternPointer(
    resultCell: Cell<unknown>,
  ): { identity: string; symbol: string } | undefined {
    const key = this.#getSetupKey(resultCell);
    const tx = cellTx(resultCell);
    const staged = tx && this.#stagedSessionPatternPointers.get(tx.tx);
    if (staged?.has(key)) return staged.get(key)!.pointer;
    return this.#sessionPatternPointers.get(key);
  }

  /**
   * Settles local state after both the transaction and its effect are
   * accepted, on a serving runtime, whose transactions settle with a wave.
   */
  #afterAcceptedCommit(
    tx: IExtendedStorageTransaction,
    callback: (accepted: boolean) => void,
  ): void {
    requireWaveAcceptance(tx);
    const lifecycleEpoch = this.#lifecycleEpoch;
    let finished = false;
    let contributionAccepted = false;
    let effectAccepted = false;
    const finish = (accepted: boolean) => {
      if (finished) return;
      finished = true;
      callback(accepted && lifecycleEpoch === this.#lifecycleEpoch);
    };
    const publish = () => {
      if (contributionAccepted && effectAccepted) finish(true);
    };
    tx.enqueuePostCommitEffect({
      id: `runner-acceptance:${crypto.randomUUID()}`,
      kind: RUNNER_ACCEPTANCE_EFFECT_KIND,
      flush: () => {
        effectAccepted = true;
        publish();
      },
      abandon: () => finish(false),
    });
    tx.addCommitCallback((committed, result) => {
      if (result.error) return finish(false);
      const settlement = waveSettlementOf(committed) ?? waveSettlementOf(tx);
      const accepted = (success: boolean) => {
        if (!success) return finish(false);
        contributionAccepted = true;
        publish();
      };
      if (settlement === undefined) accepted(true);
      else {
        void settlement.then((outcome) =>
          accepted(outcome.error === undefined)
        );
      }
    });
  }

  /** Publishes a served pointer and wakes its coordinator only after acceptance. */
  #stageSessionPatternPointer(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<unknown>,
    pointer: { identity: string; symbol: string } | undefined,
  ): void {
    let staged = this.#stagedSessionPatternPointers.get(tx.tx);
    if (staged === undefined) {
      staged = new Map();
      this.#stagedSessionPatternPointers.set(tx.tx, staged);
      const writes = staged;
      // A cell bound to `tx` finds the staged pointer through `tx`, which the
      // cell keeps until the pointer is published or dropped, after the
      // commit.
      const releaseTransaction = retainTransaction(tx);
      this.#afterAcceptedCommit(tx, (accepted) => {
        this.#stagedSessionPatternPointers.delete(tx.tx);
        releaseTransaction();
        if (!accepted) return;
        for (const [key, write] of writes) {
          if (write.pointer === undefined) {
            this.#sessionPatternPointers.delete(key);
          } else {
            this.#sessionPatternPointers.set(key, write.pointer);
          }
          this.#scopedPieces.get(this.#getDocKey(write.resultCell))?.wake();
        }
      });
    }
    staged.set(this.#getSetupKey(resultCell.withTx(tx)), {
      pointer,
      resultCell: resultCell.withTx(undefined),
    });
  }

  /**
   * Unregister from storage notifications.
   *
   * A storage manager outliving this runner keeps every subscriber it was
   * given, and each one holds its runner reachable — so a process reusing one
   * manager across runtimes (`Runtime.dispose({ closeStorage: false })`, which
   * exists for exactly that) accumulates them. The subscription cannot retire
   * itself either: its `next` returns `{ done: false }` unconditionally, and
   * `{ done: true }` is the only self-cancelling answer the contract has.
   *
   * `unsubscribe` is optional on the capability, so a manager that does not
   * implement it is left as it was rather than crashing a disposal.
   */
  dispose(): void {
    this.#runtime.storageManager.unsubscribe?.(this.#storageSubscription);
  }

  /**
   * Helper for the result-pattern step, which records that the result doc
   * under `cacheDocKey` holds the pattern `resultPatternKey` for the scope
   * instance `scopeKey`, and emits the `runner.result-pattern.memoize` marker
   * for it.
   */
  #memoizeResultPattern(
    cacheDocKey: `${MemorySpace}/${URI}`,
    scopeKey: ScopeKey,
    resultPatternKey: string,
  ): void {
    let instanceMemos = this.#resultPatternCache.get(cacheDocKey);
    if (instanceMemos === undefined) {
      instanceMemos = new Map();
      this.#resultPatternCache.set(cacheDocKey, instanceMemos);
    }
    instanceMemos.set(scopeKey, resultPatternKey);
    this.#runtime.telemetry.submit({
      type: "runner.result-pattern.memoize",
      key: cacheDocKey,
      scopeKey,
    });
  }

  /**
   * Helper for the result-pattern step's commit callback, which drops the
   * memo for `scopeKey` under `cacheDocKey` when it still names
   * `resultPatternKey`, and emits the `runner.result-pattern.evict` marker
   * for it. A memo a later run has already replaced is left alone.
   */
  #rollBackResultPatternMemo(
    cacheDocKey: `${MemorySpace}/${URI}`,
    scopeKey: ScopeKey,
    resultPatternKey: string,
  ): void {
    const memos = this.#resultPatternCache.get(cacheDocKey);
    if (memos?.get(scopeKey) !== resultPatternKey) return;
    memos.delete(scopeKey);
    if (memos.size === 0) this.#resultPatternCache.delete(cacheDocKey);
    this.#runtime.telemetry.submit({
      type: "runner.result-pattern.evict",
      key: cacheDocKey,
      scopeKey,
    });
  }

  /**
   * Helper for the storage subscription, which drops every instance's memo
   * under `cacheDocKey` and emits the `runner.result-pattern.evict` marker
   * for it. Does nothing for a doc with no memo.
   */
  #evictResultPatternMemos(cacheDocKey: `${MemorySpace}/${URI}`): void {
    if (!this.#resultPatternCache.delete(cacheDocKey)) return;
    this.#runtime.telemetry.submit({
      type: "runner.result-pattern.evict",
      key: cacheDocKey,
    });
  }

  /**
   * Creates and returns a new storage subscription.
   *
   * This will be used to remove the cached pattern information when the result
   * cell changes. As a result, if we are scheduled, we will run that pattern
   * and regenerate the result.
   *
   * @returns A new IStorageSubscription instance
   */
  #createStorageSubscription(): IStorageSubscription {
    return {
      next: (notification) => {
        const space = notification.space;
        if ("changes" in notification) {
          for (const change of notification.changes) {
            // The notification names the DOC (scope arrives by NAME, which
            // cannot address a per-run scope instance on a serving runtime), so
            // eviction drops the doc's WHOLE entry: every instance's memo
            // clears, and the over-eviction is safe — re-preparing an unchanged
            // pattern commits no differing bytes (writeJavaScriptActionResult's
            // unchanged path is idempotent). No scope segment in the key also
            // means no raw-vs-normalized mismatch can make eviction silently
            // miss an entry. The eviction-on-notification CONTRACT is what the
            // storage subscription exists for and is pinned by the "clears
            // cached patterns when storage notifies of changes" test.
            this.#evictResultPatternMemos(`${space}/${change.address.id}`);
          }
        } else if (notification.type === "reset") {
          // copy keys, since we'll mutate the collection while iterating
          const cacheKeys = [...this.#resultPatternCache.keys()];
          cacheKeys.filter((key) => key.startsWith(`${notification.space}/`))
            .forEach((key) => this.#evictResultPatternMemos(key));
        }
        return { done: false };
      },
    };
  }

  /**
   * Prepare a piece for running by creating/updating its process and result
   * cells, registering the pattern, and applying defaults/arguments.
   * This does not schedule any nodes. Use start() to schedule execution.
   * If the piece is already running and the pattern changes, it will stop the
   * piece.
   */
  setup<T, R>(
    tx: IExtendedStorageTransaction | undefined,
    patternFactory: NodeFactory<T, R>,
    argument: T,
    resultCell: Cell<R>,
    options?: SetupValidationOptions,
  ): Promise<Cell<R>>;
  setup<T, R = any>(
    tx: IExtendedStorageTransaction | undefined,
    pattern: Pattern | Module | undefined,
    argument: T,
    resultCell: Cell<R>,
    options?: SetupValidationOptions,
  ): Promise<Cell<R>>;
  setup<T, R = any>(
    providedTx: IExtendedStorageTransaction | undefined,
    patternOrModule: Pattern | Module | undefined,
    argument: T,
    resultCell: Cell<R>,
    options: SetupValidationOptions = {},
  ): Promise<Cell<R>> {
    if (providedTx) {
      this.#callerOwnedSetupTransactions.add(providedTx);
      this.#noteAskingSetupTransaction(providedTx, options.runtimeStarted);
      this.#setupInternal(
        providedTx,
        patternOrModule,
        argument,
        resultCell,
        options,
      );
      return Promise.resolve(resultCell);
    } else {
      // Ignore retry/commit errors after retrying for now, as outside the tx,
      // we'll see the latest true value; it just lost the race against someone
      // else changing the pattern or argument. Correct action is anyhow similar
      // to what would have happened if the write succeeded and was immediately
      // overwritten. Still surface real callback failures from
      // `#setupInternal()` so callers don't silently continue after a broken
      // setup.
      return this.#runtime.editWithRetry((tx) => {
        this.#callerOwnedSetupTransactions.add(tx);
        this.#noteAskingSetupTransaction(tx, options.runtimeStarted);
        this.#setupInternal(tx, patternOrModule, argument, resultCell, options);
      }).then(({ error }) => {
        if (error) {
          if (
            error.name === "StorageTransactionAborted" &&
            error.message.startsWith("editWithRetry action threw:")
          ) {
            throw error.reason instanceof Error
              ? error.reason
              : new Error(error.message);
          }
          if (
            (error.name === "CfcCommitRefusalError" ||
              error.name === "StorageTransactionAborted") &&
            isCfcEnforcementRejection(error)
          ) {
            // The two rejections carry their diagnostic differently: the
            // boundary refusal carries every prepare reason as `reasons`,
            // while the prepared-digest drift carries a marker `reason`.
            // Reading only one drops the cause for the other.
            const { reason, reasons } = error as {
              reason?: unknown;
              reasons?: readonly string[];
            };
            throw new Error(error.message, {
              cause: reasons !== undefined ? [...reasons] : reason,
            });
          }
        }

        return resultCell;
      });
    }
  }

  /**
   * Whether setting `pattern` up on `resultCell` would rewrite the result
   * projection: `pattern` is not the pattern the document was last set up
   * with, and the projection it binds to the document differs from the one
   * stored. Setup writes the projection only then, and records the result
   * schema as a write-policy input only with that write, so this is also
   * whether the setup commit merges `pattern`'s result schema into the
   * document's stored CFC envelope. `cf piece setsrc --check` asks it before
   * it merges that envelope in dry run, so a source update that leaves the
   * projection as it is — one changing only what the projection does not
   * carry — is not refused over an envelope the commit never touches. Reads
   * only.
   *
   * A source update never asks setup to reapply a stored setup, so the same
   * pattern as the last run — by the pointer setup itself compares, a
   * keyless pattern's session pointer included — is the one case where
   * setup keeps the stored projection without comparing. For any other
   * pattern, setup re-points the argument link at `pattern`'s argument
   * schema before it compares, so the projection is bound here against the
   * link setup would have staged, not the one stored.
   */
  setupRewritesResultProjection(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<unknown>,
  ): boolean {
    const previousIdentityRef = getPatternIdentityRef(resultCell.withTx(tx)) ??
      this.#sessionPatternPointer(resultCell.withTx(tx));
    const entryRef = this.#entryRefForPattern(pattern);
    if (
      previousIdentityRef !== undefined &&
      entryRef.identity === previousIdentityRef.identity &&
      entryRef.symbol === previousIdentityRef.symbol
    ) {
      return false;
    }
    // The link `#applySetupState` stages for a pattern change: the argument
    // document it finds, or the one it would create, under the pattern's
    // argument schema.
    const argumentLink = getMetaLink(resultCell.withTx(tx), "argument");
    const argumentCell = argumentLink === undefined
      ? getMetaCell(resultCell, "argument", tx)
      : this.#runtime.getCellFromLink(argumentLink, undefined, tx);
    return this.#nextResultProjection(
      tx,
      pattern,
      resultCell,
      argumentCell.asSchema(pattern.argumentSchema).getAsNormalizedFullLink(),
      { preserveName: false },
    ).changed;
  }

  /**
   * Validate a piece's stored argument against a candidate without staging it.
   *
   * Uses setup's value validation and defaults. Unreadable argument documents
   * and linked slots defer to reactive reads; readable wrong-typed values
   * throw a stored-argument schema refusal. Optional `undefined` fields count
   * as absent. Validation reads the supplied transaction's snapshot.
   */
  validateStoredArgument<R>(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<R>,
    pattern: Pattern,
  ): void {
    const argumentLink = getMetaLink(resultCell.withTx(tx), "argument");
    if (argumentLink === undefined) return;
    const stored = this.#runtime.getCellFromLink(argumentLink, undefined, tx)
      .getRaw({ meta: ignoreReadForScheduling });
    if (stored === undefined) return;
    const defaults = extractDefaultValues(pattern.argumentSchema);
    this.#validateArgument(
      tx,
      argumentLink,
      pattern.argumentSchema,
      defaults,
    );
  }

  #resolveSetupPattern(
    patternOrModule: Pattern | Module | undefined,
    previousIdentityRef: { identity: string; symbol: string } | undefined,
  ):
    | {
      pattern: Pattern;
      entryRef: { identity: string; symbol: string };
      resolvedPatternOrModule: Pattern | Module;
    }
    | undefined {
    let resolvedPatternOrModule = patternOrModule;

    // No pattern in hand: resolve the previously-stored `{ identity, symbol }`
    // pointer synchronously from the in-session artifact index (the module is
    // live this session — the reload path loaded it before reaching here).
    if (!resolvedPatternOrModule) {
      if (!previousIdentityRef) return undefined;
      const resolved = this.#runtime.patternManager.artifactFromIdentitySync(
        previousIdentityRef.identity,
        previousIdentityRef.symbol,
      ) as Pattern | undefined;
      if (!resolved) {
        throw new Error(
          `Unknown pattern: ${previousIdentityRef.identity}#${previousIdentityRef.symbol}`,
        );
      }
      resolvedPatternOrModule = resolved;
    }

    const pattern = isModule(resolvedPatternOrModule)
      ? this.#moduleToPattern(resolvedPatternOrModule)
      : resolvedPatternOrModule;
    const entryRef = this.#entryRefForPattern(pattern);

    return { pattern, entryRef, resolvedPatternOrModule };
  }

  /**
   * The pattern pointer for `pattern`: its real content-addressed entry ref
   * when it has one (a compiled pattern), else a stable session-synthetic
   * `keyless:` ref minted for the hand-built pattern object. The keyless ref is
   * INDEX-only — it resolves through `artifactFromIdentitySync` for any
   * in-session holder of the ref, but it is never recorded durably
   * (`#applySetupState` skips the stamp for it), so a keyless piece carries no
   * pattern pointer and cannot be started by identity: its producer re-derives
   * and re-runs it instead.
   */
  #entryRefForPattern(
    pattern: Pattern,
  ): { identity: string; symbol: string } {
    const real = this.#runtime.patternManager.getArtifactEntryRef(pattern);
    if (real) {
      // Artifact refs are process-global metadata on the pattern object, while
      // the addressable artifact index is runtime-local. Re-associate a pattern
      // handed to this runtime so a subsequent start-by-durable-identity can
      // resolve it even when another runtime minted the ref first.
      this.#runtime.patternManager.associatePatternIdentity(
        resolveOriginal(pattern) as Pattern,
        real,
      );
      return real;
    }
    // Keyless: a content-hash session pointer (structurally-identical patterns
    // share it — no churn). See PatternManager.ensureKeylessPatternIdentity.
    return this.#runtime.patternManager.ensureKeylessPatternIdentity(pattern);
  }

  #updateArgument<T>(
    tx: IExtendedStorageTransaction,
    argumentLink: NormalizedFullLink,
    argument: T,
    argumentSchema: JSONSchema | undefined,
    projection: unknown = argument,
  ): void {
    const argumentCell = this.#runtime.getCellFromLink(
      argumentLink,
      undefined,
      tx,
    );
    // A sub-pattern's argument can carry a builder artifact -- a pattern
    // handed to another pattern as an input. This is a storage boundary like
    // any other, so the artifact is replaced on the way in, once, for every
    // write below: they must agree on what was stored. A query result is a
    // leaf here for the same reason it is one to the writes below, which each
    // replace such a value with the sigil link it names.
    const storable = flattenBuilderArtifacts(argument, {
      isLeaf: isCellResultForDereferencing,
    });
    // The write's schema policy input describes the write, so it is recorded
    // where the write lands: the argument document. Setup writes that
    // document's bindings (`replacesBindings`, below) and nothing it binds.
    recordWriteDestinationPolicyInput(
      tx,
      argumentLink,
      argumentLink.schema ?? argumentCell.schema,
    );
    // The policy recorder sees the RAW argument, as its sibling in
    // `#updateResultProjection` does. Handing it the flattened one would walk
    // a serialized pattern graph the raw walk stops at -- a function halts
    // its descent, a record does not -- and record structural-provenance
    // claims from positions it has never seen.
    //
    // What it walks is what this setup PROJECTS, which is `projection`: the
    // argument itself wherever the two are one value, and the caller's own
    // argument where the value being written folded the stored document's
    // slots in. Each redirect it finds records a binding of the slot holding
    // it (`writeIsRuntimeInitialization` in cfc/prepare.ts), so the redirects
    // it walks are the ones this setup establishes rather than the ones the
    // document already held. The cell a redirect names receives no exemption:
    // it is the caller's, and this setup writes none of it, so no cell counts
    // as the setup's own.
    recordSetupProjectionPolicyInputs(
      tx,
      this.#runtime,
      argumentCell,
      argumentSchema,
      projection,
      [],
    );
    // The argument document is the piece's own, and this writes it whole: a
    // binding it already holds stays where the argument names the same cell,
    // and is replaced where the argument binds the slot another way. A write
    // through the old binding would land in the cell it names, which is the
    // caller's.
    const changed = diffAndUpdate(
      this.#runtime,
      tx,
      argumentLink,
      storable,
      argumentLink,
      { replacesBindings: true },
    );
    // The document now holds the value supplied here, so flow labels may
    // stamp it as a whole write, as they may a `Cell.set()`; and a mergeable
    // op on a list in it resolves against this value rather than the store.
    if (changed) {
      tx.recordCfcAssertedValueRoot(
        {
          space: argumentLink.space,
          id: argumentLink.id,
          scope: argumentLink.scope,
          path: [...argumentLink.path],
        },
        runtimeWritePolicyAuthorization,
      );
    }
    tx.poisonMergeableOp?.(argumentLink);
    initializeScopedArgumentSlots(
      this.#runtime,
      tx,
      argumentLink,
      argumentSchema,
    );
  }

  /** Stage an argument write, materialize aliases in the same transaction, and
   * reject the transaction unless the resulting value satisfies its schema. */
  #updateAndValidateArgument<T>(
    tx: IExtendedStorageTransaction,
    argumentLink: NormalizedFullLink,
    argument: T,
    argumentSchema: JSONSchema,
    defaults: FabricValue,
  ): void {
    this.#updateArgument(
      tx,
      argumentLink,
      argument,
      argumentSchema,
    );
    this.#validateArgument(
      tx,
      argumentLink,
      argumentSchema,
      defaults,
      argument,
    );
  }

  /**
   * Refuses the transaction unless the argument at `argumentLink` satisfies
   * `argumentSchema`. Given `staged`, the value this setup just wrote there,
   * validation takes the argument's slots and references from it rather than
   * reading them back (`materializeStagedArgumentForValidation()`).
   */
  #validateArgument(
    tx: IExtendedStorageTransaction,
    argumentLink: NormalizedFullLink,
    argumentSchema: JSONSchema,
    defaults: FabricValue,
    staged?: unknown,
  ): void {
    const validationFailure = storedArgumentValidationIssue(
      this.#runtime.getCellFromLink(argumentLink, undefined, tx),
      argumentSchema,
      defaults,
      tx,
      staged === undefined ? undefined : this.#stagedArgument(tx, staged),
    );
    if (validationFailure !== undefined) {
      throw new Error(
        `${STORED_ARGUMENT_SCHEMA_REFUSAL}: ${validationFailure}`,
      );
    }
  }

  /** `value`, an argument this setup staged, as validation is handed it. */
  #stagedArgument(
    tx: IExtendedStorageTransaction,
    value: unknown,
  ): StagedArgument {
    return {
      value,
      cellAt: (link) => this.#runtime.getCellFromLink(link, undefined, tx),
    };
  }

  #updateResultSchemaMeta<R>(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<R>,
    resultSchema: JSONSchema | undefined,
  ): void {
    if (resultSchema === undefined) return;
    writeResultSchemaMeta(resultCell.withTx(tx), resultSchema);
  }

  /**
   * Skip setup for a piece that is already RUNNING this pattern.
   *
   * A running piece is never re-staged here, and that is the whole point of the
   * branch: `#applySetupState` installs the incoming version's argument schema,
   * internal manifest and result projection, but only the pattern watcher can
   * cancel the live nodes and instantiate the new ones. Staging without that
   * leaves the stored setup describing a version the running graph is not —
   * the piece's projection reads as the new pattern while its handlers still
   * drive the old one's cells — and stamps the completion marker forward,
   * erasing the very mismatch a later repair would use to notice.
   *
   * What it does NOT do is report success without looking, on the branch that
   * supplies no argument: a stale setup marker there means nobody has checked
   * the stored argument against this pattern, so it is validated in place — no
   * write, no schema retarget, nothing that moves the piece — and a refusal
   * surfaces to the caller. The supplied-argument branch below writes the
   * caller's value through without that check, as it always has; callers of
   * that shape validate what they supply before entering Runner.
   */
  #maybeReuseRunningSetup<T, R>(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<R>,
    argument: T,
    pattern: Pattern,
    patternRef: { identity: string; symbol: string },
    setupState: SetupStateReuse,
    referencedArgumentFields: readonly string[] = [],
    capturedArgumentFields: readonly string[] = [],
    droppedArgumentFields: readonly string[] = [],
  ): SetupResult<R> | undefined {
    const key = this.#getDocKey(resultCell);
    if (!this.#cancels.has(key)) return undefined;
    if (
      this.#usesScopedPrograms(resultCell) &&
      !this.#scopedPieces.get(key)?.variants.has(patternIdentityKey(patternRef))
    ) {
      return undefined;
    }

    // Record the result schema for BOTH reuse branches below, on the one
    // condition that makes it safe: the setup marker names THIS pattern, so the
    // running graph is this pattern and the schema cannot describe a version
    // that is not there. (`storedSetupMatches` implies `sameStoredSetup`, so
    // every path reaching this write returns from one of those branches.)
    // The stale-marker case is deliberately excluded — see the class comment —
    // but a piece whose `schema` meta is missing or stale-but-same-version
    // still gets it repaired, which is what keeps its reads typed and its
    // durable write contract present. Both branches need it: a caller may
    // re-run a running piece WITH an argument (`PiecesController.runWithPattern`),
    // and that piece's metadata is no less worth repairing.
    if (setupState.storedSetupMatches) {
      this.#updateResultSchemaMeta(tx, resultCell, pattern.resultSchema);
    }

    if (argument === undefined && setupState.sameStoredSetup) {
      if (setupState.restageStoredArgument) {
        this.validateStoredArgument(tx, resultCell, pattern);
      }
      return { resultCell, patternRef, needsStart: false };
    }

    if (setupState.sameStoredSetup) {
      const argumentLink = getMetaLink(resultCell.withTx(tx), "argument")!;
      const defaults = extractDefaultValues(pattern.argumentSchema);
      const supplied = mergeSchemaDefaults(
        argument,
        defaults,
        pattern.argumentSchema,
      );
      const nextArgument = mergeSchemaDefaults(
        this.#argumentOverStoredSlots(
          tx,
          argumentLink,
          argument,
          new Set(droppedArgumentFields),
        ),
        defaults,
        pattern.argumentSchema,
      );
      // Nested-pattern replay passes opaque Cell handles here. Candidate-
      // schema validation materializes the argument cell and would dereference
      // those handles before validating them, rejecting a valid `asCell` slot
      // when its payload is cold or absent. Piece API argument mutations
      // validate their exact supplied value before entering Runner;
      // pattern-changing updates always take the validated path below.
      this.#updateArgument(
        tx,
        argumentLink,
        nextArgument,
        pattern.argumentSchema,
        supplied,
      );
      recordReferencedArgumentFields(
        tx,
        argumentLink,
        referencedArgumentFields,
      );
      recordCapturedArgumentFields(tx, argumentLink, capturedArgumentFields);
      return { resultCell, patternRef, needsStart: false };
    }

    return undefined;
  }

  #updateResultProjection<R>(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<R>,
    options: { preserveName: boolean; setupBegan: number },
  ): void {
    const { result, fabricResult, codeDocuments, changed, nameCarried } = this
      .#nextResultProjection(
        tx,
        pattern,
        resultCell,
        getMetaLink(resultCell.withTx(tx), "argument")!,
        options,
      );
    // Setup restates the result wiring whether or not it writes it, so the
    // wiring's membership entries are re-minted either way (§8.9.1.3). The
    // build, chosen by what the transaction had read when the setup began,
    // and the piece's identity fix every reference the wiring places, save a
    // name carried over from the stored result, which is a reference the
    // stored document chose.
    const resultLink = resultCell.getAsNormalizedFullLink();
    if (changed || this.#isAsking(tx)) {
      tx.recordCfcWritePolicyInput({
        kind: "result-wiring",
        target: {
          space: resultLink.space,
          id: resultLink.id,
          scope: resultLink.scope,
          path: [...resultLink.path],
        },
        buildDecided: !nameCarried,
        setupBegan: options.setupBegan,
        runtimeStarted: this.#runtimeStartedSetupTransactions.has(tx),
      }, runtimeWritePolicyAuthorization);
    }
    if (changed) {
      // A result field the setup projects to one of the piece's internal
      // cells is the setup's own initialization of that cell. Those cells are
      // minted from the result cell's cause, so no one else names them; a
      // field naming any other cell, the piece's argument or a cell the code
      // setting it up closed over, is a binding of the field alone.
      recordSetupProjectionPolicyInputs(
        tx,
        this.#runtime,
        resultCell,
        pattern.resultSchema,
        result,
        (pattern.derivedInternalCells ?? []).map((descriptor) =>
          getDerivedInternalCellLink(resultCell, descriptor)
        ),
      );
      const writableResultCell = pattern.resultSchema === undefined
        ? resultCell.withTx(tx)
        : resultCell.withTx(tx).asSchema(pattern.resultSchema);
      for (const code of codeDocuments) {
        tx.stageContentAddressedDocument(resultLink.space, code);
      }
      // The result root marks the whole result document as generated: setup
      // rewrites the complete projection.
      writableResultCell.setRawUntyped(fabricResult, false, "output");
    }
  }

  /**
   * The projection setting `pattern` up stores on `resultCell`, beside the
   * one stored now: `result` is the projection as bound to the document,
   * which the policy-input recorder walks; `fabricResult` is what a write
   * stores, with each string a data-file reader returned written as a link to
   * a code document, and `codeDocuments` the strings those links name, whose
   * documents a write stages; and `changed` is whether that differs from what
   * is stored, which is the one condition under which setup writes it.
   * `nameCarried` is whether the projection's name is the one stored rather
   * than the pattern's. `argumentCellLink` is the argument link the projection
   * binds to, which setup has staged under `pattern`'s argument schema by the
   * time it writes. Reads only.
   */
  #nextResultProjection<R>(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<R>,
    argumentCellLink: NormalizedFullLink,
    options: { preserveName: boolean },
  ): {
    result: R;
    fabricResult: FabricValue;
    codeDocuments: readonly string[];
    changed: boolean;
    nameCarried: boolean;
  } {
    const writableResultCell = pattern.resultSchema === undefined
      ? resultCell.withTx(tx)
      : resultCell.withTx(tx).asSchema(pattern.resultSchema);
    // `Pattern` erases its authored result type to `JSONValue`, so validate
    // that actual execution value here, then restore its association with
    // `Cell<R>`.
    let result = unwrapOneLevelAndBindToDoc(
      pattern.result,
      argumentCellLink,
      resultCell,
      { derivedInternalCells: pattern.derivedInternalCells },
    ) as R;
    // A write-destination read (CFC §18.6.2): the stored projection decides
    // whether setup writes the one it builds (`changed`, below), never what it
    // writes, which is the pattern's own result bound to this piece. The name
    // a setup carries over is what it writes, so that one is read again
    // without the marker, at its own slot. A result that is a reference has
    // no slot for a name: a `NAME` beside its sigil would make it no
    // reference, so none is carried onto it, and a stored result that holds
    // one there is written again without it. A stored result that is a
    // reference holds no name of its own either, and reading its `NAME` slot
    // through the cell would follow the reference to the name of what it
    // reaches.
    // TODO(danfuzz): The read of `NAME` below consumes the stored root's
    // labels even when no name is stored there, so a restated result whose
    // root holds a stale value stamp keeps it (§8.9.1.3). Make the absent
    // case consume nothing once the specification rules that such a read
    // decides nothing written; the pinned limit is in
    // `sub-pattern-update-labels.test.ts`.
    const previousResult = writableResultCell.getRaw({
      meta: Object.freeze({
        ...ignoreReadForScheduling,
        ...writeDestinationRead,
      }),
    });
    const storedName = options.preserveName && !isCellLink(result) &&
        isObjectOrArray(previousResult) && !isCellLink(previousResult)
      ? writableResultCell.key(NAME).getRaw({ meta: ignoreReadForScheduling })
      : undefined;
    const nameCarried = Boolean(storedName);
    if (nameCarried) {
      result = { ...result, [NAME]: storedName };
    }
    // Convert-and-freeze (default): a deep-frozen value lets the storage write
    // boundary's `cloneIfNecessary` identity-pass instead of
    // deep-cloning-to-freeze.
    //
    // The conversion MUST precede the no-op gate. A raw result is not
    // necessarily a `FabricValue` — one carrying `toJSON`, say, only becomes one
    // here — and the comparison reads its operands as `FabricValue`s, so
    // comparing a raw result throws on what it cannot read instead of
    // deciding anything. Converting first also makes the gate compare what a
    // write would actually store, since the stored side is already a
    // `FabricValue`.
    // A result can carry a builder artifact -- a pattern tool, say -- and an
    // artifact is not a `FabricValue`, so it is replaced before the
    // conversion. That keeps the gate below comparing what a write would
    // actually store, which is the whole point of converting first.
    //
    // A data-file string becomes a link here, on the copy a write stores, and
    // not in `result`: a link to a code document records no policy input, and
    // the comparison below has to see the link a write would store.
    const { value: linked, documents: codeDocuments } = this.#runtime.harness
      .dataFileStrings.linkInto(
        flattenBuilderArtifacts(result),
        resultCell.getAsNormalizedFullLink().space,
      );
    const fabricResult = fabricFromConvertibleJsValue(linked);
    return {
      result,
      fabricResult,
      codeDocuments,
      changed: !valueEqualByWalk(fabricResult, previousResult),
      nameCarried,
    };
  }

  /**
   * Creates and initializes any internal cells needed for the pattern.
   *
   * @param tx
   * @param pattern
   * @param resultCell
   * @param internal a FabricValue with the existing array of InternalCellDescriptors
   * @returns a FabricValue with the array of InternalCellDescriptors
   */
  #materializeDerivedInternalCells<R>(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<R>,
    internal: FabricValue,
  ): FabricValue {
    const descriptors = pattern.derivedInternalCells;
    if (!descriptors?.length) return [];

    // Our internal meta field contains a manifest with information about all
    // the individual internal cells.
    const nativeInternal = convertibleJsFromFabricValue(internal);
    const existingManifest: InternalCellDescriptor[] =
      Array.isArray(nativeInternal)
        ? [...nativeInternal] as InternalCellDescriptor[]
        : [];
    // We'll build the updated manifest from the existing
    const manifest: InternalCellDescriptor[] = [];

    for (const descriptor of descriptors) {
      const derivedCell = getDerivedInternalCell(
        resultCell,
        descriptor,
        tx,
      );
      const derivedScope = derivedCell.getAsNormalizedFullLink().scope;
      // An entry matches only at the scope it records: a pattern version that
      // changes the cell's scope keeps its partial cause, and the entry the
      // earlier version left vouches for an instance at the other scope.
      const manifestMatch = existingManifest.findIndex((existingDescriptor) =>
        deepEqual(existingDescriptor.partialCause, descriptor.partialCause) &&
        existingDescriptor.kind === descriptor.kind &&
        parseLink(existingDescriptor.link, resultCell)?.scope === derivedScope
      );
      // Re-emit the manifest link and backlink from the current descriptor on
      // every setup. A compatible setsrc may narrow an internal schema while
      // retaining the same partial cause; preserving the old manifest entry
      // would leave stale producer authority attached to that cell.
      const derivedSigilLink = derivedCell.getAsWriteRedirectLink({
        base: resultCell,
        includeSchema: true,
      });
      manifest.push({
        partialCause: descriptor.partialCause,
        ...(descriptor.kind !== undefined && { kind: descriptor.kind }),
        link: derivedSigilLink,
      });
      setResultCell(derivedCell, resultCell.asSchema(pattern.resultSchema));
      // The manifest and the initial default commit together. Later actor
      // instances are initialized by the start's preparation in transactions
      // of their own, before setup consumes the piece's other values.
      if (
        manifestMatch === -1 ||
        (this.#callerOwnedSetupTransactions.has(tx) &&
          scopeRank(derivedScope) >
            scopeRank(resultCell.getAsNormalizedFullLink().scope))
      ) {
        const schemaDefault = isObjectOrArray(descriptor.schema)
          ? descriptor.schema.default as JSONValue | undefined
          : undefined;
        if (schemaDefault !== undefined) {
          const currentValue = derivedCell.getRawUntyped({
            meta: ignoreReadForScheduling,
          });
          if (currentValue === undefined) {
            const seed = fabricFromConvertibleJsValue(schemaDefault);
            derivedCell.setRawUntyped(seed);
            // The cell is the pattern's own and absent until now, so its
            // default is an initialization whether or not anything projects
            // it: a result field, a sub-pattern's argument, or nothing.
            const seeded = derivedCell.getAsNormalizedFullLink();
            tx.recordCfcWritePolicyInput({
              kind: "initialization",
              mode: "seed",
              target: {
                space: seeded.space,
                id: seeded.id,
                scope: seeded.scope,
                path: [...seeded.path],
              },
              value: seed,
            }, runtimeWritePolicyAuthorization);
          }
        }
      }
    }

    return fabricFromConvertibleJsValue(manifest);
  }

  /**
   * The argument to write for a piece whose argument document already exists,
   * built from `argument` over the slots that document holds, less the slots
   * named in `leaveOut`. The stored read goes through `tx`, so the write it
   * shapes sits in the same conflict set.
   */
  #argumentOverStoredSlots<T>(
    tx: IExtendedStorageTransaction,
    argumentLink: NormalizedFullLink,
    argument: T,
    leaveOut: ReadonlySet<string> = new Set(),
  ): T {
    if (argument === undefined) return argument;
    const stored = this.#readStoredArgument(
      tx,
      argumentLink,
      new Set([...leaveOut, ...namedArgumentSlots(argument)]),
    );
    recordReplayedArgumentSlots(tx, argumentLink, argument, stored);
    return foldStoredArgumentSlots(argument, stored);
  }

  /**
   * The stored argument document at `argumentLink`, as a setup that writes it
   * again reads it: `undefined` where it holds nothing, and otherwise each
   * slot it holds less those in `skip`, which the setup takes from elsewhere.
   * A document that is no plain record is a whole value and is read whole.
   * Everything is read under no schema: what is wanted is the stored bytes,
   * and a load under the link's schema, the outgoing pattern's, would deliver
   * all it reaches, in other spaces too.
   *
   * The slots are read one by one, so that each read observes only what the
   * setup does with it. The document's keys are a non-recursive read of its
   * root. A slot holding content is read as content. A slot holding a
   * reference is read as reference-identity probes under `machineryRead`, a
   * wiring read (CFC §18.6.2): the setup's only use of that reference is to
   * write it again, to the same slot of the argument it stages, where the
   * reference's restriction stays. A slot the candidate schema refuses is
   * read again as an ordinary read before its value moves to the piece's
   * refused-slot store (`#restageOverStoredSlots`), since that write carries
   * no link's restriction. What a reference reaches is not read here at all.
   */
  #readStoredArgument(
    tx: IExtendedStorageTransaction,
    argumentLink: NormalizedFullLink,
    skip: ReadonlySet<string> = new Set(),
  ): unknown {
    const cell = this.#runtime.getCellFromLink(
      { ...argumentLink, schema: undefined },
      undefined,
      tx,
    );
    const top = cell.getRaw({
      meta: ignoreReadForScheduling,
      nonRecursive: true,
    });
    if (!isFabricPlainObject(top as FabricValue) || isCellLink(top)) {
      return top === undefined
        ? undefined
        : cell.getRaw({ meta: ignoreReadForScheduling });
    }
    const document = cell.getAsNormalizedFullLink();
    const stored: Record<string, unknown> = {};
    for (const slot of Object.keys(top as object)) {
      if (skip.has(slot)) continue;
      const position = { ...document, path: [...document.path, slot] };
      const reference = readStoredReference(
        tx,
        position,
        Object.freeze({
          ...linkResolutionProbe,
          ...machineryRead,
          ...ignoreReadForScheduling,
        }),
      );
      stored[slot] = reference !== undefined && isCellLink(reference)
        ? reference
        : tx.readValueOrThrow(position, { meta: ignoreReadForScheduling });
    }
    return stored;
  }

  /**
   * Helper for `#applySetupState()`, which stages `argument`, supplied for a
   * piece whose pattern changed, over the slots its stored argument `stored`
   * holds, and validates what it staged. A stored slot the new argument
   * schema refuses is left out, so that its default fills it where it has
   * one. Where what is staged still fails the schema as a whole, every stored
   * slot the caller does not name is left out. The value each slot left out
   * held is copied into the piece's refused-slot store, and each is logged as
   * a warning naming the pattern, the piece, the slot, the mismatch and the
   * store.
   * A slot named in `droppedArgumentFields` is left out from the start and
   * not logged: the caller leaves it out on purpose. Returns the argument
   * staged.
   *
   * @throws Error carrying `STORED_ARGUMENT_SCHEMA_REFUSAL` when the argument
   *   fails the schema with no stored slot carried over.
   */
  #restageOverStoredSlots<T>(
    tx: IExtendedStorageTransaction,
    argumentLink: NormalizedFullLink,
    pattern: Pattern,
    entryRef: { identity: string; symbol: string } | undefined,
    resultCell: Cell<unknown>,
    argument: T,
    stored: unknown,
    previousArgumentSchema: JSONSchema | undefined,
    defaults: FabricValue,
    droppedArgumentFields: ReadonlySet<string>,
  ): T {
    const argumentCell = this.#runtime.getCellFromLink(
      argumentLink,
      undefined,
      tx,
    );
    const projection = mergeSchemaDefaults<T>(
      argument,
      defaults as Partial<T>,
      pattern.argumentSchema,
    );
    let staged = projection;
    const stage = (leaveOut: ReadonlySet<string>): string | undefined => {
      // A slot left out moves to the refused-slot store by a plain write,
      // which carries none of the restriction a link's write would, so what
      // the slot holds is read here as an ordinary read, its label joining
      // what the setup writes, the store among it.
      for (const slot of leaveOut) {
        if (dropped.has(slot)) {
          argumentCell.key(slot).getRaw({ meta: ignoreReadForScheduling });
        }
      }
      staged = mergeSchemaDefaults<T>(
        this.#argumentOverStoredSlots(
          tx,
          argumentLink,
          argument,
          new Set([...droppedArgumentFields, ...leaveOut]),
        ),
        defaults as Partial<T>,
        pattern.argumentSchema,
      );
      if (this.#runtime.patternManager.getArtifactEntryRef(pattern)) {
        recordNewProtectedDefaults(
          tx,
          argumentLink,
          previousArgumentSchema,
          pattern.argumentSchema,
          defaults,
          staged,
        );
      }
      this.#updateArgument(
        tx,
        argumentLink,
        staged,
        pattern.argumentSchema,
        projection,
      );
      return storedArgumentValidationIssue(
        argumentCell,
        pattern.argumentSchema,
        defaults,
        tx,
        this.#stagedArgument(tx, staged),
      );
    };

    const carried = foldStoredArgumentSlots(argument, stored) === argument ||
        !isObjectNotArray(argument) || !isObjectNotArray(stored)
      ? []
      : Object.keys(stored).filter((slot) =>
        !Object.hasOwn(argument, slot) && !droppedArgumentFields.has(slot)
      );
    const dropped = storedArgumentSlotIssues(
      argumentCell,
      pattern.argumentSchema,
      defaults,
      tx,
      carried,
      // Only the carried slots are asked about, and the staged value holds
      // each of them as the stored argument does.
      this.#stagedArgument(tx, foldStoredArgumentSlots(argument, stored)),
    );
    const issue = stage(new Set(dropped.keys()));
    if (issue !== undefined && dropped.size < carried.length) {
      // Each slot passed on its own, so the mismatch spans slots, as a union
      // at the argument's root does once the caller's slots pick a branch.
      for (const slot of carried) {
        if (!dropped.has(slot)) {
          dropped.set(slot, `the argument as a whole refuses it: ${issue}`);
        }
      }
      stage(new Set(carried));
    }

    const source = getPatternSourcePath(pattern) ??
      describePatternOrModule(pattern);
    const identity = entryRef === undefined
      ? "keyless"
      : `${entryRef.identity}#${entryRef.symbol}`;
    // The staged argument fills each dropped slot with its default, so the
    // value the slot held is copied out first, in this same transaction: the
    // copy commits exactly when the write over it does. The refused-slot
    // store is minted from the piece's result cell and named as a store the
    // runtime owns for it. This transaction-only marker admits the copy and
    // declares its confidentiality for later authored writes.
    const kept = keepRefusedArgumentSlots(
      this.#runtime,
      tx,
      resultCell.getAsNormalizedFullLink(),
      argumentLink,
      stored,
      dropped,
      identity,
    );
    if (kept !== undefined) recordRuntimeOwnedStore(tx, resultCell, kept);
    if (issue !== undefined) {
      this.#validateArgument(
        tx,
        argumentLink,
        pattern.argumentSchema,
        defaults,
      );
    }
    for (const [slot, reason] of dropped) {
      logger.warn("setup-stored-slot-dropped", () => [
        `Setting up ${backtickQuote(source)} (${identity}) on piece ` +
        `${backtickQuote(resultCell.getAsNormalizedFullLink().id)} ` +
        `dropped its stored ${backtickQuote(slot)}, which the pattern's ` +
        `argument schema refuses: ${reason}. The slot takes its default, if ` +
        "it has one" +
        (kept === undefined
          ? "."
          : `, and the value it held is kept in ${backtickQuote(kept.id)}.`),
      ]);
    }
    return staged;
  }

  /**
   * When this function is first called, the resultCell may not have its
   * internal, argument, and pattern cells set up, so do that here.
   */
  #applySetupState<T, R>(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    entryRef: { identity: string; symbol: string } | undefined,
    setupState: SetupStateReuse,
    argument: T,
    resultCell: Cell<R>,
    setupBegan: number,
    referencedArgumentFields: readonly string[] = [],
    capturedArgumentFields: readonly string[] = [],
    droppedArgumentFields: readonly string[] = [],
  ): void {
    // A setup of the version a piece's record names, over cells holding
    // state that the record says another build numbered differently, would
    // stage this build's projection over that state and record it as agreed.
    // It is refused before anything is staged. A record of another version
    // says nothing about this one: an update is judged by the positional-
    // child guard below. A child's record is judged by the child's own setup,
    // when the parent's graph is instantiated.
    if (
      entryRef !== undefined &&
      !PatternManager.isKeylessPatternIdentity(entryRef.identity)
    ) {
      const verdict = this.#storedSetupVerdict(
        resultCell.withTx(tx),
        pattern,
        entryRef,
      );
      if (verdict.owed === "hold" && verdict.recorded) {
        throw this.#pieceStateMoved(resultCell, entryRef, verdict, "setup");
      }
    }
    // Every write below fills a store this piece owns — the argument
    // document, each internal document the result projects to, and the result
    // document the projection lands in — so the transaction making them has to
    // name them. This is the one place all of that happens, and it is reached
    // on a transaction of its own from a pattern swap and from a start repair
    // as well as from `#setupInternal()`, neither of which the instantiation's
    // enrollment covers: a swap commits its setup before instantiating, and a
    // descriptor the incoming pattern adds is a document nothing has named.
    markPieceOwnedStores(tx, resultCell, pattern);
    const { sameStoredSetup, restageStoredArgument } = setupState;
    const defaults = extractDefaultValues(pattern.argumentSchema);
    let argumentLink = getMetaLink(resultCell.withTx(tx), "argument");
    const previousInternal = resultCell.withTx(tx).getMetaRaw("internal", {
      meta: ignoreReadForScheduling,
    });
    // Read against the manifest the parent holds before this setup replaces
    // it, which is what tells an instance the parent has not yet run under
    // its name.
    this.#recordInstanceCarryOver(tx, pattern, resultCell);
    // Refused here, before anything commits, a displaced child leaves the
    // piece as it was: a refusal from setup is the one no path applies.
    this.#refuseDisplacedChildren(tx, pattern, resultCell);
    const internalManifest = this.#materializeDerivedInternalCells(
      tx,
      pattern,
      resultCell,
      previousInternal,
    );
    resultCell.withTx(tx).setMetaRaw(
      "internal",
      internalManifest,
      rawMetaWriteAuthorization,
    );

    let nextArgument: T | undefined = argument;
    // What the setup projects, where that is not the value being written. Set
    // only where the two differ; the write below falls back to `nextArgument`.
    let suppliedProjection: T | undefined;
    let argumentUpdated = false;
    // The argument meta field of the result cell should be a link to the
    // argument cell. If it doesn't exist, we need to apply the defaults
    // I don't include the schema here, since I don't want cfc enforcement yet
    if (argumentLink === undefined) {
      let newArgumentCell = getMetaCell(
        resultCell,
        "argument",
        tx,
      );
      setResultCell(newArgumentCell, resultCell.asSchema(pattern.resultSchema));
      nextArgument = mergeSchemaDefaults<T>(
        argument,
        defaults,
        pattern.argumentSchema,
      );
      //newArgumentCell.set(nextArgument);

      newArgumentCell = newArgumentCell.asSchema(pattern.argumentSchema);
      const newArgumentSigilLink = newArgumentCell.getAsWriteRedirectLink({
        base: resultCell,
        includeSchema: true,
        keepAsCell: KeepAsCell.All,
      });
      resultCell.withTx(tx).setMetaRaw(
        "argument",
        newArgumentSigilLink,
        rawMetaWriteAuthorization,
      );

      argumentLink = newArgumentCell.getAsNormalizedFullLink();
      // The argument document is new, so a protected field the caller leaves
      // out, and setup fills with its default, is the setup's initialization,
      // whatever later reads or projects the field. A field the caller
      // supplies is the caller's write, even where it equals the default.
      if (nextArgument !== undefined) {
        recordNewDocumentProtectedDefaults(
          tx,
          argumentLink,
          pattern.argumentSchema,
          defaults,
          argument,
          nextArgument,
        );
      }
    } else if (!restageStoredArgument) {
      // Same stored setup over an argument document that already exists. The
      // write below replaces the whole document, so it carries the slots this
      // caller does not name: a nested piece is replayed with the argument its
      // parent's expression carries — `Poll({ votes })` names one slot — and
      // the piece's own state lives in the rest. What the setup PROJECTS stays
      // the argument this caller supplied.
      suppliedProjection = argument;
      nextArgument = this.#argumentOverStoredSlots(
        tx,
        argumentLink,
        argument,
        new Set(droppedArgumentFields),
      );
    } else {
      const previousArgumentCell = this.#runtime.getCellFromLink(
        { ...argumentLink, schema: undefined },
        undefined,
        tx,
      );
      // The slots the caller names are what it supplies, so only the rest of
      // the stored argument is read.
      const previousArgument = this.#readStoredArgument(
        tx,
        argumentLink,
        namedArgumentSlots(argument),
      ) as T | undefined;

      const previousArgumentSchema = argumentLink.schema;
      const nextArgumentCell = previousArgumentCell.asSchema(
        pattern.argumentSchema,
      );
      const nextArgumentSigilLink = nextArgumentCell.getAsWriteRedirectLink({
        base: resultCell,
        includeSchema: true,
        keepAsCell: KeepAsCell.All,
      });
      resultCell.withTx(tx).setMetaRaw(
        "argument",
        nextArgumentSigilLink,
        rawMetaWriteAuthorization,
      );
      argumentLink = nextArgumentCell.getAsNormalizedFullLink();

      if (argument === undefined && previousArgument === undefined) {
        // Pattern change over an argument doc that reads nothing right now.
        // This is the normal client state whenever the argument links into a
        // piece that is down or a doc that has not synced — a nested piece's
        // argument lives in its HOST's doc (for example, BacklinksIndex's
        // `pieceRegistry` argument under a host whose own pattern failed to
        // load). There is no supplied value to stage, and validating — or
        // writing defaults over — a doc we cannot read would either kill the
        // swap or clobber whatever the doc really holds. Keep the stored
        // bytes; instantiation reads the argument reactively once it loads.
        nextArgument = undefined;
      } else {
        if (argument === undefined) {
          nextArgument = mergeSchemaDefaults<T>(
            previousArgument,
            defaults as Partial<T>,
            pattern.argumentSchema,
          );

          if (this.#runtime.patternManager.getArtifactEntryRef(pattern)) {
            recordNewProtectedDefaults(
              tx,
              argumentLink,
              previousArgumentSchema,
              pattern.argumentSchema,
              defaults,
              nextArgument,
            );
          }
          // No caller names a slot, so every slot the document holds is
          // staged again with the bytes it holds, as a setup replay stages
          // the slots its caller leaves out. A default the merge adds where
          // the document holds nothing is no replay, and gets no record.
          recordReplayedArgumentSlots(
            tx,
            argumentLink,
            undefined,
            previousArgument,
          );

          // Stage the exact Fabric-layer representation before validating
          // it. The untyped materialization inside resolves ordinary sigil
          // links through this same transaction without dropping fields that
          // fail the candidate schema. A thrown validation error aborts the
          // transaction, so neither this write nor the schema retarget can
          // become durable on failure. A slot whose staged link chain cannot
          // be read RIGHT NOW validates as opaque rather than as its
          // unreadable materialization, because which link targets this
          // replica holds is a fact about the moment, not about the value
          // staged. (`previousArgument` is defined here — the skip branch
          // above owns the both-undefined case — so the merge yields a
          // value.)
          this.#updateAndValidateArgument(
            tx,
            argumentLink,
            nextArgument,
            pattern.argumentSchema,
            defaults,
          );
        } else {
          // A supplied argument is written over the slots the document
          // already holds, as on the same-pattern branch above: a nested
          // piece whose code changed is set up again with the argument its
          // parent's expression carries, and its own state lives in the slots
          // that expression leaves out. A stored slot that no longer fits is
          // left out rather than stopping the parent setting the piece up.
          nextArgument = this.#restageOverStoredSlots(
            tx,
            argumentLink,
            pattern,
            entryRef,
            resultCell,
            argument,
            previousArgument,
            previousArgumentSchema,
            defaults,
            new Set(droppedArgumentFields),
          );
        }
        argumentUpdated = true;
      }
    }
    if (nextArgument !== undefined && !argumentUpdated) {
      // A changed pattern with an existing argument either validated above or
      // produced no value to write, so this branch is only reachable for new
      // argument cells and same-setup replay. Piece API argument mutations
      // validate their exact supplied value before entering Runner.
      this.#updateArgument(
        tx,
        argumentLink,
        nextArgument,
        pattern.argumentSchema,
        suppliedProjection ?? nextArgument,
      );
    }
    if (nextArgument !== undefined) {
      recordReferencedArgumentFields(
        tx,
        argumentLink,
        referencedArgumentFields,
      );
      recordCapturedArgumentFields(tx, argumentLink, capturedArgumentFields);
    }

    // Record the content-addressed {identity, symbol} reference — the ONLY
    // pattern pointer — when the pattern's entry identity is a REAL one (as
    // every space-compiled pattern's is). On reload this loads the pattern
    // straight from the compiled cache by identity (or, on a version bump,
    // recompiles from the source-doc closure). A KEYLESS hand-built pattern
    // gets NO durable pointer: `#entryRefForPattern` mints a `keyless:<hash>`
    // session pointer for it, but that identity is session-only by construction
    // and must never land in durable state (pattern-manager's contract).
    // Readers of such a piece get the designed no-pattern-meta verdict;
    // recovery is the producer's (re-run the producing lift), never a load. The
    // ref carries the authoritative export symbol (recorded at compile/load
    // time); we never recompute it from `pattern`'s program here, since a
    // source-free reloaded pattern only has a stub program (mainExport
    // "default"), which would clobber a non-"default" export name.
    const durableEntryRef =
      entryRef && !PatternManager.isKeylessPatternIdentity(entryRef.identity)
        ? entryRef
        : undefined;
    if (durableEntryRef) {
      resultCell.withTx(tx).setMetaRaw("patternIdentity", {
        identity: durableEntryRef.identity,
        symbol: durableEntryRef.symbol,
      }, rawMetaWriteAuthorization);
    }
    // The instantiation observer is a session-side reporting channel, not a
    // durable write, so it deliberately does NOT share the durable stamp's
    // keyless gate: it reports the SESSION pointer, `keyless:` included.
    // Reporting the session-synthetic identity is exactly how a harness's
    // stranded-piece guard (cf-harness `run_pattern` via `keylessSince`)
    // learns that the piece it just materialized is session-bound — under
    // the never-durable contract such a piece gets the no-pattern-meta
    // verdict instead of a durable pointer, but it is exactly as unopenable
    // by any other runtime, and suppressing the report would make that
    // guard fail open. No consumer uses the reported identity as a load or
    // update key; the recorders match on the cell hash and treat the
    // identity as evidence.
    if (entryRef) {
      this.#runtime.onPatternInstantiated?.({
        identity: entryRef.identity,
        symbol: entryRef.symbol,
        // The source path stamped at module-index time is the reliable one: a
        // pattern reloaded BY IDENTITY carries no program, so a nested
        // instantiation would otherwise arrive sourceless. Fall back to the
        // program for a hand-built pattern, which has one but was never indexed.
        main: getPatternSourcePath(pattern) ?? getPatternProgram(pattern)?.main,
        cell: resultCell.getAsNormalizedFullLink(),
      });
    }

    this.#updateResultProjection(tx, pattern, resultCell.withTx(tx), {
      preserveName: sameStoredSetup,
      setupBegan,
    });

    // This completion marker records the identity whose schema, arguments,
    // internal cells, and result projection were staged by setup(). Pattern
    // loading continues to use patternIdentity.
    if (durableEntryRef) {
      if (!setupState.leaveCompletionMarker) {
        resultCell.withTx(tx).setMetaRaw("patternSetupIdentity", {
          identity: durableEntryRef.identity,
          symbol: durableEntryRef.symbol,
        }, rawMetaWriteAuthorization);
      }
      // The build whose internal cells and result projection were staged just
      // now, described as a start holds it against the build it loads
      // (`#storedSetupVerdict`). Stamped whether or not the completion marker
      // is: the marker is about the argument, which a repair leaves alone,
      // and this is about what every setup writes.
      resultCell.withTx(tx).setMetaRaw(
        "patternSetupBuild",
        fabricFromConvertibleJsValue(
          this.#describedBuild(pattern, durableEntryRef).record,
        ),
        rawMetaWriteAuthorization,
      );
      // The durable stamps staged above supersede a keyless session pointer
      // — WHEN they commit. They are transaction state, so the pointer
      // removal rides the same commit: dropping it at staging would leave a
      // still-committed keyless piece pointer-less if this transaction
      // fails (its stamps roll back; the delete would not). The
      // unchanged-value guard keeps a re-setup staged after this one
      // authoritative — its own bookkeeping then owns the entry.
      const key = this.#getSetupKey(resultCell.withTx(tx));
      const priorPointer = this.#sessionPatternPointers.get(key);
      if (this.#runtime.servingPosture) {
        if (this.#sessionPatternPointer(resultCell.withTx(tx)) !== undefined) {
          this.#stageSessionPatternPointer(tx, resultCell, undefined);
        }
      } else if (priorPointer !== undefined) {
        tx.addCommitCallback((_tx, result) => {
          if (
            !result.error &&
            this.#sessionPatternPointers.get(key) === priorPointer
          ) {
            this.#sessionPatternPointers.delete(key);
          }
        });
      }
    } else if (entryRef) {
      // A piece that carries a DIFFERENT durable pointer (a real identity from
      // an earlier keyed setup, or a legacy keyless orphan) must not keep it:
      // setup just staged the KEYLESS pattern's state, and a standing stale
      // pointer would make later starts — fresh sessions especially — select
      // the OLD pattern over it. Clear both durable metas transactionally with
      // this setup; the cleared state IS the keyless piece's designed durable
      // verdict (no-pattern-meta), and clearing writes no keyless identity.
      const staleRef = getPatternIdentityRef(resultCell.withTx(tx));
      if (staleRef !== undefined) {
        resultCell.withTx(tx).setMetaRaw(
          "patternIdentity",
          undefined,
          rawMetaWriteAuthorization,
        );
      }
      if (
        getPatternSetupIdentityRef(resultCell.withTx(tx)) !== undefined
      ) {
        resultCell.withTx(tx).setMetaRaw(
          "patternSetupIdentity",
          undefined,
          rawMetaWriteAuthorization,
        );
      }
      if (this.#runtime.servingPosture) {
        this.#stageSessionPatternPointer(tx, resultCell, entryRef);
        return;
      }
      // The KEYLESS piece's stand-in for both skipped stamps, session-side:
      // the pattern pointer (start/resume flows) and the setup-completion
      // marker (`storedSetupMarker`'s reuse decision — without it a
      // re-derived sub-piece would restage its running setup every pass).
      //
      // Set EAGERLY at staging — visible before this transaction commits,
      // mirroring `locallyPreparedResults` (the pre-existing idiom for
      // setup bookkeeping; a concurrent start in the staging window is the
      // same race that map has always carried). The failure cleanup
      // RESTORES the prior committed pointer rather than deleting: the
      // durable stamp this map replaces was transactional, so an earlier
      // keyless setup's pointer survived a later setup's failed commit.
      // (If the prior pointer itself was never committed — two failing
      // stagings interleaved on one doc — the restore resurrects a staged
      // value; recording per-key committed state would close that residue
      // and is not worth its weight here.)
      const key = this.#getSetupKey(resultCell.withTx(tx));
      const priorPointer = this.#sessionPatternPointers.get(key);
      this.#sessionPatternPointers.set(key, entryRef);
      tx.addCommitCallback((_tx, result) => {
        if (!result.error) return;
        if (this.#sessionPatternPointers.get(key) === entryRef) {
          if (priorPointer !== undefined) {
            this.#sessionPatternPointers.set(key, priorPointer);
          } else {
            this.#sessionPatternPointers.delete(key);
          }
        } else if (
          this.#evictedSessionPatternPointers.get(key) === entryRef
        ) {
          // The staged pointer was capacity-evicted inside its own staging
          // window, so the TOMBSTONE now names an identity that never
          // committed — and a later replay of the pattern that DID commit
          // would read it as different-identity evidence and restage.
          // Re-point the tombstone at the last committed pointer (the value
          // the eviction would have recorded had this staging not refreshed
          // the entry).
          if (priorPointer !== undefined) {
            this.#evictedSessionPatternPointers.set(key, priorPointer);
          } else {
            this.#evictedSessionPatternPointers.delete(key);
          }
        }
      });
    }
  }

  /**
   * The principal a piece set up in `tx` records as its creator, or none.
   *
   * A child a piece instantiates names its parent's creator, read from the
   * parent's record in the space the parent lives in: the actor whose run
   * instantiated it is not the creator of what the parent's code made, and a
   * parent without a record leaves the child without one. A piece a builtin
   * instantiates from a continuation of its action, which declines
   * attribution and names no parent, records nothing. Any other piece names
   * the acting principal of the transaction's trust snapshot, which is the
   * principal every attributed claim in the same transaction names, unless
   * the run acts for no one (`servedRunActsForNoOne`): a served run with no
   * actor, or one under the serving runtime's own snapshot.
   */
  #pieceCreatorFor(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<unknown>,
    options: SetupValidationOptions,
  ): string | undefined {
    if (options.parentPieceRootId !== undefined) {
      const space = options.parentPieceSpace ??
        resultCell.getAsNormalizedFullLink().space;
      const parent = this.#runtime.getCellFromLink(
        { id: options.parentPieceRootId as URI, space, path: [] },
        undefined,
        tx,
      );
      const recorded = parent.getMetaRaw("creator", {
        meta: ignoreReadForScheduling,
      });
      if (typeof recorded === "string") return recorded;
      // A receipt records no creator; its producing piece does.
      const producer = this.#receiptProducers.get(this.#getDocKey(parent));
      if (producer === undefined) return undefined;
      const produced = this.#runtime.getCellFromLink(
        { ...producer, path: [] },
        undefined,
        tx,
      ).getMetaRaw("creator", { meta: ignoreReadForScheduling });
      return typeof produced === "string" ? produced : undefined;
    }
    if (options.attributeInitialization === false) return undefined;
    const snapshot = tx.getCfcState().trustSnapshot;
    if (
      snapshot === undefined || !snapshot.actingPrincipal ||
      servedRunActsForNoOne(tx, snapshot)
    ) {
      return undefined;
    }
    return snapshot.actingPrincipal;
  }

  /** Internal setup that returns whether scheduling is required. */
  #setupInternal<T, R = any>(
    providedTx: IExtendedStorageTransaction | undefined,
    patternOrModule: Pattern | Module | undefined,
    argument: T,
    resultCell: Cell<R>,
    validationOptions: SetupValidationOptions = {},
  ): SetupResult<R> {
    const tx = providedTx ?? this.#runtime.edit();
    // Where in the transaction's journal this setup begins, before it reads
    // anything of its own: what was read before it chose the pattern and the
    // argument the setup builds from (§8.9.1.3). A transaction carrying a
    // deferred run's decision holds that decision as trigger reads
    // (`#runDecisionOf()`), and its own earlier reads are the runner's work
    // on the run, such as the instantiation of the nodes beside a nested
    // pattern, which chose nothing, so its setups begin at its start.
    const setupBegan = this.#carriedStanding.has(tx)
      ? 0
      : nextJournalPosition(tx);

    logger.debug("cell-info", () => [
      `resultCell: ${resultCell.getAsNormalizedFullLink().id}`,
    ]);

    // A keyless piece set up by THIS session resolves through the
    // session-side pointer map (its `keyless:` ref is never stamped
    // durably); a fresh session correctly finds nothing.
    const previousIdentityRef = getPatternIdentityRef(resultCell.withTx(tx)) ??
      this.#sessionPatternPointer(resultCell.withTx(tx));
    const resolvedPattern = this.#resolveSetupPattern(
      patternOrModule,
      previousIdentityRef,
    );

    if (!resolvedPattern) {
      console.warn(
        "No pattern provided and no pattern found in result metadata. Not running.",
      );
      this.#locallyPreparedResults.delete(
        this.#getSetupKey(resultCell.withTx(tx)),
      );
      return { resultCell, needsStart: false };
    }

    const { pattern, entryRef, resolvedPatternOrModule } = resolvedPattern;
    // A piece brought into being outside any scheduled action — a deploy, a
    // host creating one on the principal's behalf — is the acting principal's
    // act, as a handler run is: what its setup initializes in the piece's own
    // documents is attributed to them (`CfcTxState.attributedPieces`), and
    // what the transaction re-stages for another piece is not. One a builtin
    // instantiates is nobody's act: in an action, whose transaction names it,
    // or from a continuation of one, which declines the mark. Nor is a run of
    // a piece that is already there.
    if (
      previousIdentityRef === undefined && patternOrModule !== undefined &&
      validationOptions.attributeInitialization !== false &&
      tx.tx.sourceAction === undefined
    ) {
      tx.markCfcAttributedInitialization(
        runtimeWritePolicyAuthorization,
        pieceAttributionScope(resultCell),
      );
    }
    // The reuse arms below write the argument without reaching
    // `#applySetupState`, which names these stores for every other setup
    // write. Naming them twice on one transaction costs a second marker
    // record and decides nothing differently.
    markPieceOwnedStores(tx, resultCell, pattern);
    // "Same pattern between runs" — drives name preservation and
    // reuse-running-setup. Compare the new pattern pointer against the stored
    // one. A keyless pattern carries a stable session-synthetic ref (minted per
    // pattern object), so re-setting up the same object compares equal too.
    const samePattern = previousIdentityRef !== undefined &&
      entryRef.identity === previousIdentityRef.identity &&
      entryRef.symbol === previousIdentityRef.symbol;
    const sameStoredSetup = samePattern &&
      !validationOptions.reapplyStoredSetup;
    // Derived once and used by BOTH gates below. The running-piece fast path
    // short-circuits before `#applySetupState`, so a live piece whose stored
    // setup was staged by another version would otherwise keep skipping the
    // re-stage no matter what the re-stage branch itself decides — the repair
    // would report success over an argument nothing validated.
    // Read through `tx`, like the identity read above: this decides whether the
    // transaction writes the argument, so it belongs in the same conflict set
    // rather than reading around it off committed state.
    const marker = storedSetupMarker(
      resultCell.withTx(tx),
      entryRef,
      this.#sessionPatternPointer(resultCell.withTx(tx)),
    );
    // What a capacity eviction dropped for this doc, if anything — the
    // evidence the exemption below weighs when the live pointer is gone.
    const evictedPointer = this.#evictedSessionPatternPointers.get(
      this.#getSetupKey(resultCell.withTx(tx)),
    );
    const setupState: SetupStateReuse = {
      sameStoredSetup,
      // The zero-evidence exemption: a piece with NO pattern pointer (durable
      // or session) and NO setup marker carries no evidence any update moved it
      // — the KEYLESS piece's designed durable verdict (a keyless piece stamps
      // nothing, so a FRESH session re-encountering one reads exactly this),
      // and the pre-marker legacy root. The absent-marker exemption's own
      // rationale applies in full: re-staging would validate — and rewrite
      // defaults over — a stored argument no update touched. A marker naming
      // ANOTHER identity still restages, and any surviving pointer keeps the
      // ordinary rule. An EVICTED session pointer is NOT zero evidence — this
      // session had the evidence and lost it to capacity. The tombstone says
      // WHICH pattern it lost: a different-identity re-setup takes the
      // conservative restage the un-evicted state would have taken, while a
      // same-identity re-setup keeps the exemption — the evidence agrees with
      // the stored setup, and forcing a restage there would break the very
      // replay the exemption ships for.
      restageStoredArgument: (!sameStoredSetup || marker === "other") &&
        !(previousIdentityRef === undefined && marker === "absent" &&
          !validationOptions.reapplyStoredSetup &&
          (evictedPointer === undefined ||
            (evictedPointer.identity === entryRef.identity &&
              evictedPointer.symbol === entryRef.symbol))),
      // "matches" only. An ABSENT marker is not evidence that the running graph
      // is this pattern — it is the absence of evidence either way, and the two
      // must not collapse into one boolean.
      storedSetupMatches: sameStoredSetup && marker === "matches",
    };
    const sourceKey = getTxDebugActionId(tx) ?? "none";
    triggerFlowLogger.debug(`setup-internal/${sourceKey}`, () => [
      `[SETUP] source=${sourceKey}`,
      `result=${resultCell.getAsNormalizedFullLink().id}`,
      `pattern=${describePatternOrModule(resolvedPatternOrModule)}`,
      `previousPatternIdentity=${
        previousIdentityRef ? previousIdentityRef.identity : "none"
      }`,
      `nextPatternIdentity=${entryRef.identity}`,
    ]);

    if (isCellLink(argument)) {
      argument = createSigilLinkFromParsedLink(
        parseLink(argument),
        {
          base: resultCell.getAsNormalizedFullLink(),
          includeSchema: true,
          overwrite: "redirect",
        },
      ) as T;
    }

    if (validationOptions.validateCurrentArgument !== undefined) {
      const currentArgumentLink = getMetaLink(
        resultCell.withTx(tx),
        "argument",
      );
      if (currentArgumentLink === undefined) {
        throw new Error("piece missing its current argument");
      }
      validationOptions.validateCurrentArgument(
        this.#runtime.getCellFromLink(
          currentArgumentLink,
          undefined,
          tx,
        ),
      );
    }

    if (validationOptions.patternRepository !== undefined) {
      setPatternRepository(
        resultCell,
        tx,
        validationOptions.patternRepository,
      );
    }
    if (validationOptions.initializePieceSourceHistory === true) {
      initializePieceSourceHistory(
        this.#runtime,
        resultCell,
        tx,
        entryRef,
        validationOptions.initialPieceSourceOrigin,
      );
    }
    if (validationOptions.pieceSourceTransition !== undefined) {
      applyPieceSourceTransition(
        this.#runtime,
        resultCell,
        tx,
        entryRef,
        validationOptions.pieceSourceTransition,
        { sourceUpdate: validationOptions.sourceUpdate },
      );
    }

    const runningSetup = this.#maybeReuseRunningSetup(
      tx,
      resultCell,
      argument,
      pattern,
      entryRef,
      setupState,
      validationOptions.referencedArgumentFields,
      validationOptions.capturedArgumentFields,
      validationOptions.droppedArgumentFields,
    );
    if (runningSetup) {
      return runningSetup;
    }

    // AFTER the running-piece gate, deliberately. Later reads resolve the root
    // through this meta, so writing the candidate's result schema over a piece
    // whose nodes still produce the previous version's shape is the same
    // partial swap the gate above exists to prevent — reads would describe a
    // version that is not running. A piece that is NOT reused reaches
    // `#applySetupState` below, which stages the matching projection in the same
    // transaction, so the schema and the projection cannot disagree.
    this.#updateResultSchemaMeta(tx, resultCell, pattern.resultSchema);

    // A piece this setup brings into being records the principal it was
    // created for, in the one transaction that may: commit preparation admits
    // the record where `#applySetupState` installs the piece's first durable
    // pattern pointer and the runtime vouches for it, and refuses every later
    // write to it. A keyless pattern gets no durable pointer, so no record.
    // A piece created before the runtime recorded creators gains none: what a
    // later transition could read as evidence of one is arrangeable by
    // whoever else may write the space. A piece that records a creator keeps
    // it, a pointer installed again over the record included. A client
    // records only its own identity: the store admits a session's record only
    // when it names the principal the session authenticated
    // (`cfc-creator-record.ts` in the memory package), so a child of another
    // principal's piece records none there. So does a piece a
    // client of a service identity, such as a toolshed's own non-serving
    // runtime, creates for a user, and one a key acting under another
    // principal's proof chain creates for that principal. Each fails closed
    // for reclassification, and is logged, since nothing else shows it: only
    // a serving runtime, whose writes reach the store as the wave's `derived`
    // commit, records a creator other than its own identity. The child is
    // logged at `info`, since on a client every participant but the parent's
    // creator instantiates such children; the other two lose the record of a
    // piece's own creator, and are logged at `warn`. It records none
    // naming the serving runtime's own identity, which commit preparation
    // refuses: a parent can carry that record when a runtime keyed as the
    // service, but not serving, created it, and the refusal would otherwise
    // fail every commit that instantiates one of its children.
    if (
      !PatternManager.isKeylessPatternIdentity(entryRef.identity) &&
      this.#runtime.experimental.pieceCreatorRecord === true &&
      previousIdentityRef === undefined &&
      resultCell.withTx(tx).getMetaRaw("creator", {
          meta: ignoreReadForScheduling,
        }) === undefined
    ) {
      const { clientIdentity, servingIdentity } = tx.getCfcState();
      const proposed = this.#pieceCreatorFor(tx, resultCell, validationOptions);
      const creator = proposed === servingIdentity ? undefined : proposed;
      if (
        creator !== undefined && clientIdentity !== undefined &&
        creator !== clientIdentity
      ) {
        const message = () => [
          `piece ${resultCell.getAsNormalizedFullLink().id} records no ` +
          `creator: it would name ${creator}, and this client's commit ` +
          `may record only its own identity, ${clientIdentity}`,
        ];
        if (validationOptions.parentPieceRootId !== undefined) {
          logger.info("piece-creator-record-skipped", message);
        } else {
          logger.warn("piece-creator-record-skipped", message);
        }
      } else if (creator !== undefined) {
        resultCell.withTx(tx).setMetaRaw(
          "creator",
          creator,
          rawMetaWriteAuthorization,
        );
        tx.markCfcPieceCreator(
          runtimeWritePolicyAuthorization,
          pieceAttributionScope(resultCell),
          creator,
        );
      }
    }

    this.#applySetupState(
      tx,
      pattern,
      entryRef,
      setupState,
      argument,
      resultCell,
      setupBegan,
      validationOptions.referencedArgumentFields,
      validationOptions.capturedArgumentFields,
      validationOptions.droppedArgumentFields,
    );

    if (validationOptions.validateArgumentLinks !== undefined) {
      // applySetupState() either installs this link or throws.
      const argumentLink = getMetaLink(resultCell.withTx(tx), "argument")!;
      validationOptions.validateArgumentLinks(
        this.#runtime.getCellFromLink(argumentLink, undefined, tx),
        pattern.argumentSchema,
      );
    }

    // A piece running here takes this setup's pattern by swapping, a setup
    // for resume such as a source update's included, and the swap is decided
    // by what decided this setup. The decision is there from the setup on,
    // since the store's notification of the pointer move can reach the
    // swap before this transaction's commit callbacks run, and goes with a
    // setup that does not land.
    const runningKey = this.#getSetupKey(resultCell.withTx(tx));
    if (this.#sessionPatternSwaps.has(runningKey)) {
      const decided = {
        pattern: patternIdentityKey(entryRef),
        carry: this.#runDecisionOf(tx),
      };
      this.#runDecisions.set(runningKey, decided);
      const undecide = () => {
        if (this.#runDecisions.get(runningKey) === decided) {
          this.#runDecisions.delete(runningKey);
        }
      };
      tx.addCommitCallback((settledTx, result) => {
        if (result.error) {
          undecide();
          return;
        }
        // A wave that withdraws the setup after accepting it leaves nothing
        // the decision decided.
        void (waveSettlementOf(settledTx) ?? waveSettlementOf(tx))?.then(
          ({ error }) => {
            if (error) undecide();
          },
        );
      });
    }

    if (!validationOptions.prepareForResume) {
      const key = this.#getSetupKey(resultCell.withTx(tx));
      const preparedPatternKey = patternIdentityKey(entryRef);
      this.#locallyPreparedResults.set(key, preparedPatternKey);
      tx.addCommitCallback((_tx, result) => {
        if (
          result.error &&
          this.#locallyPreparedResults.get(key) === preparedPatternKey
        ) {
          this.#locallyPreparedResults.delete(key);
        }
      });
      // ALREADY-RUNNING piece, full setup staged, KEYLESS pattern: for a real
      // pattern the durable stamp carries this exact moment to the piece's meta
      // watcher, whose swap replaces the running graph with the new version
      // (bare setup(), run(), and the deferred-start arm all funnel through
      // here — the reuse paths returned earlier). A keyless identity never
      // lands durably, so request the swap through the session channel once the
      // setup commit lands — the watcher's own ordering, with the watcher's own
      // guards deciding whether anything changed.
      if (PatternManager.isKeylessPatternIdentity(entryRef.identity)) {
        const sessionSwap = this.#sessionPatternSwaps.get(key);
        if (sessionSwap !== undefined) {
          const swapPattern = pattern;
          const swapRef = entryRef;
          tx.addCommitCallback((_tx, result) => {
            if (result.error) return;
            sessionSwap(swapPattern, swapRef);
          });
        }
      }
    }

    return { resultCell, pattern, patternRef: entryRef, needsStart: true };
  }

  /**
   * Start scheduling nodes for a previously set up piece.
   * If already started, this is a no-op.
   *
   * Returns a Promise that resolves to true when this start left the piece
   * running with a lifetime of its own, false when it was superseded or the
   * piece was stopped while the start resolved, or rejects with an error.
   * Runs synchronously when data is available (important for tests).
   *
   * Single-flight per doc: a call whose doc already carries a current
   * in-flight attempt returns that attempt's outcome instead of running a
   * second resolution pipeline. The dependency pre-sync is the expensive phase
   * of a start, and concurrent callers — several views asking for the same
   * space root during one page load, say — would otherwise each run it in
   * full. Joining shares the outcome, rejection included, and runs under the
   * first caller's options, except that the joiner's
   * `RunnerStartOptions.instantiateAfter` is added to what the attempt waits
   * for, and a joiner waits for the work the attempt waits for. A call made
   * after a stop never
   * joins — the stop moved the doc's start generation, so the held attempt is
   * no longer current and a fresh attempt runs. Calls entering through
   * different docs whose links resolve to the same piece do not join either;
   * they run separate resolutions and converge at the registration guard
   * before instantiation.
   *
   * `options.forEvent` says the start delivers an event; any other start of
   * the piece, this one's join included, takes it off what
   * `releaseEventStart()` may stop. `options.forRead` says the same of a
   * start that answers a read, for `releaseReadStart()`.
   */
  start<T = any>(
    resultCell: Cell<T>,
    options?: RunnerStartOptions,
  ): Promise<boolean> {
    return this.#joinOrBeginStart(resultCell, options).settled;
  }

  /**
   * Like `start()`, except the returned promise also waits for the commit of
   * the setup writes of the graph the start installs, through the retries a
   * recoverable refusal takes, and rejects when that commit failed. `start()`
   * resolves before the commit settles, and reports its failure only to the
   * log and to `Runtime.pieceStartCommitFailureObserver`.
   *
   * The commit waited for is the one the start this call runs or joins makes,
   * whichever document a link from `resultCell` leads it to. A failed commit
   * retires the graph it set up, so a rejection says the piece is not running
   * here. A piece that was already running installs nothing, and this waits
   * for nothing then: a graph its pattern watcher swaps in later commits its
   * setup the way `start()`'s does. On a runtime that seals into a serving
   * wave, the commit settles with the wave, so an action feeding that wave
   * cannot wait for it here.
   *
   * @throws PieceStateMovedError where the start refused the piece, on the
   * commit's first round or a retry's.
   * @throws Error naming the failed piece-start commit, with storage's
   * verdict, or whatever else cut the commit short, as its `cause`.
   */
  async startWithCommit<T = any>(
    resultCell: Cell<T>,
    options?: RunnerStartOptions,
  ): Promise<boolean> {
    const { attempt, settled } = this.#joinOrBeginStart(resultCell, options);
    const started = await settled;
    const commits = attempt.instantiationCommits ?? [];
    for (const failure of await Promise.all(commits)) {
      if (failure === undefined) continue;
      // A refusal is the start's verdict, not a failure of its commit.
      if (failure.error instanceof PieceStateMovedError) throw failure.error;
      throw new Error(
        `piece-start commit ${failure.actionId} failed, so the started ` +
          "graph's setup writes did not land: " +
          transactionFailureMessage(failure.error),
        { cause: failure.error },
      );
    }
    return started;
  }

  /**
   * Helper for `start()` and `startWithCommit()`, which returns the current
   * in-flight start attempt for `resultCell`'s document, or begins one, along
   * with its outcome.
   */
  #joinOrBeginStart<T>(
    resultCell: Cell<T>,
    options?: RunnerStartOptions,
  ): { attempt: StartAttempt; settled: Promise<boolean> } {
    const purpose: TransientStartPurpose | undefined =
      options?.forEvent === true
        ? "event"
        : options?.forRead === true
        ? "read"
        : undefined;
    const startKey = this.#getDocKey(resultCell);
    // A start for any other reason asks for the piece from this moment, before
    // it has resolved the piece the document leads to.
    if (this.#transientStarts.get(startKey)?.purpose !== purpose) {
      this.#transientStarts.delete(startKey);
    }
    const inFlight = this.#inFlightStartsByDoc.get(startKey);
    const instantiateAfter = options?.instantiateAfter;
    // The work is awaited only once the start's loads are done, or never, for
    // a joiner's work added after the attempt instantiated the piece, so a
    // rejection is handled here rather than reported as unhandled.
    instantiateAfter?.catch(() => {});
    if (
      inFlight?.settled !== undefined && this.#isStartAttemptCurrent(inFlight)
    ) {
      if (inFlight.onlyFor !== purpose) inFlight.onlyFor = undefined;
      if (instantiateAfter !== undefined) {
        inFlight.instantiateAfter.push(instantiateAfter);
      }
      return { attempt: inFlight, settled: inFlight.settled };
    }
    const attempt: StartAttempt = {
      lifecycleEpoch: this.#lifecycleEpoch,
      generationsByDoc: new Map(),
      preResolutionStopKeys: new Set(),
      onlyFor: purpose,
      instantiateAfter: instantiateAfter === undefined
        ? []
        : [instantiateAfter],
    };
    this.#activeStartAttempts.add(attempt);
    this.#trackStartAttempt(attempt, startKey);
    // A synchronous throw from `#doStart()` settles the attempt the way its
    // rejection does. The claim below chains straight onto `#doStart()`'s own
    // promise, so it runs on the turn that promise settles. Each promise
    // between them is a turn later, and a piece-start commit that fails in
    // those turns retires the registration the claim reports on, so the start
    // would report that a piece it installed is not running. Recording an
    // event start relies on the same: `#doStart()` returns as soon as it has
    // installed the registration, so no other start settles on that
    // registration before this claim runs.
    const settled = this.#beginStartCascade(resultCell, attempt)
      .then((started) => {
        // This start gives the result a lifetime of its own, so an enclosing
        // pattern releasing it later leaves it running. An attempt whose
        // target a stop superseded claims nothing: the registration under
        // the key belongs to whatever replaced it, and a stop that won the
        // race leaves no registration at all. Both cases report that this
        // start is not running. The check is scoped to the target: a stop of
        // an intermediate link doc after the target's registration installed
        // does not touch that registration, so it neither voids the claim
        // nor the report.
        const target = attempt.targetKey;
        const stillRunning = started && target !== undefined &&
          this.#isStartAttemptCurrentFor(attempt, target) &&
          this.#cancels.has(target);
        if (stillRunning) {
          this.#independentlyStartedResults.add(target);
          this.#noteTransientStart(attempt, target);
        }
        return stillRunning;
      })
      .finally(() => {
        this.#finishStartAttempt(attempt);
      });
    attempt.settled = settled;
    this.#inFlightStartsByDoc.set(startKey, attempt);
    return { attempt, settled };
  }

  /**
   * Helper for `#joinOrBeginStart()`, which records what a start attempt that
   * left `target` running says about the piece: one made only to deliver
   * events, or only to answer reads, that installed the piece's registration,
   * makes the piece a start of that kind; any other takes it off them.
   */
  #noteTransientStart(
    attempt: StartAttempt,
    target: `${MemorySpace}/${ScopeKey}/${URI}`,
  ): void {
    const registration = this.#cancels.get(target);
    const purpose = attempt.onlyFor;
    if (purpose === undefined) {
      this.#transientStarts.delete(target);
    } else if (
      registration !== undefined &&
      registration === attempt.installedRegistration &&
      attempt.targetLink !== undefined
    ) {
      this.#transientStarts.set(target, {
        purpose,
        registration,
        link: attempt.targetLink,
        sequence: purpose === "event" ? ++this.#eventStartCount : 0,
      });
    }
  }

  /**
   * The result documents of the running pieces whose registration an event's
   * delivery installed after `mark`, a value of `eventStartMark`, and that no
   * other start, and no enclosing pattern, has asked for since: the pieces
   * `releaseEventStart()` stops.
   */
  eventStartsSince(mark: number): NormalizedFullLink[] {
    const links: NormalizedFullLink[] = [];
    for (const start of this.#transientStarts.values()) {
      if (start.purpose === "event" && start.sequence > mark) {
        links.push(start.link);
      }
    }
    return links;
  }

  /**
   * Stops the piece whose result document is `resultCell`'s when it is one
   * `eventStartsSince()` names, no start of its document is in flight, and
   * the scheduler holds no event for it, releasing the documents nothing
   * reads then, as `stop()` does. An event sent to it later starts it again.
   * A start that has not yet resolved the document it leads to is left to
   * start the piece again, where `stop()` would end it. Work a handler of
   * the piece began and that the scheduler doesn't wait for, such as a fetch
   * a builtin made, ends with the piece.
   *
   * Returns whether it stopped the piece.
   */
  releaseEventStart<T>(resultCell: Cell<T>): boolean {
    return this.#releaseTransientStart(resultCell, "event");
  }

  /**
   * Stops the piece whose result document is `resultCell`'s when every start
   * of it answered a read (`RunnerStartOptions.forRead`), no start of its
   * document is in flight, and the scheduler holds no event for it, releasing
   * the documents nothing reads then, as `releaseEventStart()` does for a
   * piece an event started. What the piece wrote stays in the store, and a
   * read or an event starts it again.
   *
   * Returns whether it stopped the piece.
   */
  releaseReadStart<T>(resultCell: Cell<T>): boolean {
    return this.#releaseTransientStart(resultCell, "read");
  }

  /**
   * Helper for `releaseEventStart()` and `releaseReadStart()`, which stops the
   * piece if every start of it was asked for `purpose`.
   */
  #releaseTransientStart<T>(
    resultCell: Cell<T>,
    purpose: TransientStartPurpose,
  ): boolean {
    const key = this.#getDocKey(resultCell);
    const start = this.#transientStarts.get(key);
    if (start === undefined || start.purpose !== purpose) return false;
    const { space, id } = start.link;
    if (
      (this.#activeStartAttemptsByDoc.get(key)?.size ?? 0) > 0 ||
      this.#runtime.scheduler.hasQueuedEventFor(space, id)
    ) {
      return false;
    }
    this.#stopResult(resultCell);
    void this.#runtime.releaseUnreadDocuments();
    return true;
  }

  /**
   * Helper for the teardowns of `registration`, the registration of the piece
   * whose result document is `key`, outside `#stopResult()`, which takes it
   * off `#transientStarts`.
   */
  #forgetStartsOf(
    key: `${MemorySpace}/${ScopeKey}/${URI}`,
    registration: PieceRegistration,
  ): void {
    if (this.#transientStarts.get(key)?.registration === registration) {
      this.#transientStarts.delete(key);
    }
  }

  /**
   * Releases a child an enclosing pattern is done with. Stops only the exact
   * registration this invocation installed — a later attempt that replaced it
   * owns itself — and leaves a result that has a lifetime of its own running.
   * Returns whether it stopped the result.
   */
  releaseChild<T>(
    resultCell: Cell<T>,
    installedCancel: Cancel | undefined,
  ): boolean {
    // Shared scoped registrations belong to all selecting instances. A
    // launch's registration token cannot authorize their collective teardown.
    if (this.#usesScopedPrograms(resultCell)) return false;
    return this.#releaseUnownedChild(resultCell, installedCancel);
  }

  /**
   * Helper for a handler's result on a serving runtime, which stops the pieces
   * the result started once its transaction has committed and the scheduler is
   * idle after it, leaving what the store holds, including what the work that
   * commit set off read of them. A demand or an event starts one again, as
   * either does after a restart.
   * A piece keeps running where a client demands, at this moment, its document or
   * anything its nodes write: that demand has already made its one attempt to load
   * the piece, and nothing would make another. A stopped piece's index entry goes
   * with it, since it holds the cells of the run that started it, and those hold its
   * transaction; and the documents only the stopped pieces read are released, as
   * a stop releases them.
   */
  #releaseServedHandlerResult<T>(
    resultCell: Cell<T>,
    installedCancel: Cancel | undefined,
    resultPattern: Pattern,
  ): void {
    const pointer = this.#sessionPatternPointer(resultCell);
    this.#releasingServedResult = true;
    let stopped: boolean;
    try {
      stopped = this.releaseChild(resultCell, installedCancel);
    } finally {
      this.#releasingServedResult = false;
    }
    if (stopped) void this.#runtime.releaseUnreadDocuments();
    if (pointer === undefined) return;
    if (this.#cancels.has(this.#getDocKey(resultCell))) {
      this.#runtime.patternManager.keepKeylessPattern(resultPattern);
    } else {
      this.#runtime.patternManager.forgetKeylessPattern(pointer.identity);
    }
  }

  /** Holds a child for a parent node group's lifetime. */
  retainChild<T>(resultCell: Cell<T>): Cancel {
    // An enclosing pattern now asks for the piece.
    this.#transientStarts.delete(this.#getDocKey(resultCell));
    if (!this.#usesScopedPrograms(resultCell)) {
      return () => this.releaseChild(resultCell, undefined);
    }
    const key = this.#getDocKey(resultCell);
    let owners = this.#scopedChildOwners.get(key);
    if (owners === undefined) {
      owners = new Set();
      this.#scopedChildOwners.set(key, owners);
    }
    const registrations = owners;
    const owner = {};
    registrations.add(owner);
    return () => {
      if (!registrations.delete(owner)) return;
      if (
        this.#scopedChildOwners.get(key) !== registrations ||
        registrations.size !== 0
      ) return;
      this.#scopedChildOwners.delete(key);
      this.#releaseUnownedChild(resultCell, undefined);
    };
  }

  /** Releases a child no scoped owners share; see {@link releaseChild}. */
  #releaseUnownedChild<T>(
    resultCell: Cell<T>,
    installedCancel: Cancel | undefined,
  ): boolean {
    const key = this.#getDocKey(resultCell);
    const registration = this.#cancels.get(key);
    if (installedCancel !== undefined && registration !== installedCancel) {
      return false;
    }
    if (this.#independentlyStartedResults.has(key)) return false;
    const link = this.#releasingServedResult
      ? resultCell.getAsNormalizedFullLink()
      : undefined;
    if (
      link !== undefined &&
      (this.#runtime.scheduler.isDemandedEntity({
        space: link.space,
        id: link.id,
        scope: link.scope,
      }) ||
        this.#runtime.scheduler.pieceHasDemandedWriter(link.space, link.id))
    ) {
      this.#independentlyStartedResults.add(key);
      return false;
    }
    // A start still resolving may be about to give this result a lifetime of
    // its own, and it cannot say so until it finishes. Declining here keeps a
    // page that is still opening from being closed by its parent. An attempt
    // that then fails leaves the result registered until the runtime stops it,
    // which is the same bound the scheduler already accepts for a start that
    // exhausts its retries.
    if ((this.#activeStartAttemptsByDoc.get(key)?.size ?? 0) > 0) return false;
    if (registration === undefined) {
      // A commit-gated start installs nothing until its transaction commits,
      // so a launch whose child is still gated holds that child through the
      // pending start alone. Cancelling it is what keeps the child from
      // starting after the pattern that launched it is gone. The width is the
      // one the TODO in stopResult() describes: every pending start for the
      // result goes, not only the one this launch scheduled.
      this.#cancelPendingDeferredStarts(key);
      return false;
    }
    // A link start that has not yet followed its link is not indexed under
    // `key`, so the check above cannot see it. An explicit stop is
    // authoritative over such a start and tombstones it; a release is not, and
    // leaves it to resolve into a result of its own.
    this.#stopResult(resultCell);
    return true;
  }

  /**
   * The description of `pattern`'s build for the identity `ref`: the record
   * setup stamps as `patternSetupBuild`, and the positional cells it
   * describes. A sub-pattern child is described by its own pattern's
   * identity and the least of its names, which this runtime's pattern manager
   * knows.
   */
  #describedBuild(
    pattern: Pattern,
    ref: { identity: string; symbol: string },
  ): { record: StoredSetupBuild; cells: NumberedCell[] } {
    let byRef = describedBuilds.get(pattern);
    if (byRef === undefined) {
      byRef = new Map();
      describedBuilds.set(pattern, byRef);
    }
    const key = patternIdentityKey(ref);
    let described = byRef.get(key);
    if (described === undefined) {
      const entryRefOf = (artifact: object) =>
        this.#runtime.patternManager.getLeastArtifactEntryRef(artifact);
      described = {
        record: storedSetupBuildOf(pattern, ref, entryRefOf),
        cells: numberedCells(pattern, entryRefOf),
      };
      byRef.set(key, described);
    }
    return described;
  }

  /**
   * What a start owes the setup stored on `resultCell`, holding it against
   * `pattern` as this runtime builds it for the identity `ref`. A repair,
   * the start repair in `#startCore()`, re-stages the pattern's internal
   * cells and result projection.
   *
   * Why a stored setup can disagree with the build: a derived internal cell
   * is named by its partial cause, and an anonymous cause is a position in
   * the build. The result projection stores one link per slot, to the cell
   * the build that set the piece up numbered for that slot. A build that
   * numbers the slot differently writes the slot's value to another cell,
   * and the stored projection reads that cell as another slot.
   *
   * Three things decide it. The internal-cell manifest has to name every
   * derived internal cell of `pattern`, by partial cause and kind, and no
   * cell `pattern` lacks: a cell the build no longer has is one an earlier
   * build of the same pattern had. The record setup stamped, where it
   * stamped one for this identity, has to describe this build
   * (`compareStoredSetupBuild`); where it describes another, the cells
   * holding state decide between a repair and a hold, since re-staging
   * restores a derived cell and misplaces a stateful one. A document with no
   * record of this identity is judged by its manifest alone, and where that
   * disagrees, by whether the build has any cell holding state at all: with
   * none, re-staging can misplace nothing.
   */
  #storedSetupVerdict(
    resultCell: Cell<unknown>,
    pattern: Pattern,
    ref: { identity: string; symbol: string },
  ): StoredSetupVerdict {
    const descriptors = pattern.derivedInternalCells ?? [];
    const stored = convertibleJsFromFabricValue(
      resultCell.getMetaRaw("internal", { meta: ignoreReadForScheduling }),
    );
    const manifest = Array.isArray(stored)
      ? stored as InternalCellDescriptor[]
      : [];
    const sameCell = (
      a: { partialCause: JSONValue; kind?: EntityKind },
      b: { partialCause: JSONValue; kind?: EntityKind },
    ): boolean =>
      deepEqual(a.partialCause, b.partialCause) && a.kind === b.kind;
    const lacks = !descriptors.every((descriptor) =>
      manifest.some((entry) => sameCell(entry, descriptor))
    );
    const manifestAgrees = !lacks &&
      manifest.every((entry) =>
        descriptors.some((descriptor) => sameCell(descriptor, entry))
      );
    const { record, cells } = this.#describedBuild(pattern, ref);
    const stamped = readStoredSetupBuild(
      resultCell.getMetaRaw("patternSetupBuild", {
        meta: ignoreReadForScheduling,
      }),
    );
    if (stamped === undefined || !samePatternRef(stamped.pattern, ref)) {
      const unrecorded = { moved: [], ambiguous: [], recorded: false, lacks };
      if (manifestAgrees) return { owed: "nothing", ...unrecorded };
      return {
        owed: cells.some((cell) => cell.hasState) ? "hold" : "repair",
        ...unrecorded,
      };
    }
    const comparison = compareStoredSetupBuild(stamped, record, cells);
    const recorded = { ambiguous: [], recorded: true, lacks };
    switch (comparison.kind) {
      case "same":
        return {
          owed: manifestAgrees ? "nothing" : "repair",
          moved: [],
          ...recorded,
        };
      case "renumbered":
        return { owed: "repair", moved: comparison.moved, ...recorded };
      case "held":
        return {
          ...recorded,
          owed: "hold",
          moved: comparison.moved,
          ambiguous: comparison.ambiguous,
        };
    }
  }

  /**
   * What a plain start of `resultCell` owes its stored setup, for `pattern`
   * pinned as `ref`: the verdict of `#storedSetupVerdict()`, except that a
   * manifest lacking one of this version's cells, under a completion marker
   * naming another version, or none, and with no record of this version, is
   * a repair whatever the cells holding state: that is a version whose setup
   * never ran over the document, which the repair materializes, and the
   * positional-child guard in setup is what judges its children. A record of
   * this version proves its setup ran, so a hold that record decided stands.
   */
  #startOwes(
    resultCell: Cell<unknown>,
    pattern: Pattern,
    ref: { identity: string; symbol: string },
  ): StoredSetupVerdict {
    const verdict = this.#storedSetupVerdict(resultCell, pattern, ref);
    if (
      verdict.owed === "hold" && !verdict.recorded && verdict.lacks &&
      storedSetupMarker(
          resultCell,
          ref,
          this.#sessionPatternPointer(resultCell),
        ) !== "matches"
    ) {
      return { ...verdict, owed: "repair" };
    }
    return verdict;
  }

  /**
   * Logs the refusal to start, or to set up, the piece `resultCell`, whose
   * record says another build of `ref` numbered its cells holding state as
   * `verdict` describes, and returns the error that refuses it.
   */
  #pieceStateMoved(
    resultCell: Cell<unknown>,
    ref: { identity: string; symbol: string },
    verdict: StoredSetupVerdict,
    at: "start" | "setup" = "start",
  ): PieceStateMovedError {
    const error = new PieceStateMovedError(
      resultCell.sourceURI,
      ref,
      verdict.moved,
      verdict.ambiguous,
    );
    logger.warn(
      at === "start" ? "piece-start-refused" : "piece-setup-refused",
      () => [error.message],
    );
    return error;
  }

  /** Convert a module to pattern format */
  #moduleToPattern(module: Module): Pattern {
    const resultSchema = module.resultSchema ?? {};
    return {
      argumentSchema: module.argumentSchema ?? {},
      resultSchema,
      derivedInternalCells: [{
        partialCause: "$result",
        schema: resultSchema,
      }],
      result: { $alias: { partialCause: "$result", path: [] } },
      nodes: [
        {
          module,
          inputs: { $alias: { cell: "argument", path: [] } },
          outputs: { $alias: { partialCause: "$result", path: [] } },
        },
      ],
    } satisfies Pattern;
  }

  /** Resolve a Pattern or Module to a Pattern */
  #resolveToPattern(patternOrModule: Pattern | Module): Pattern {
    return isModule(patternOrModule)
      ? this.#moduleToPattern(patternOrModule as Module)
      : (patternOrModule as Pattern);
  }

  /** Whether this piece shares its registration across scoped serving runs. */
  #usesScopedPrograms(resultCell: Cell<unknown>): boolean {
    return this.#runtime.servingPosture &&
      this.#runtime.experimental.serverExecution === true &&
      (["user", "session"].includes(
        resultCell.getAsNormalizedFullLink().scope ?? "space",
      ));
  }

  /**
   * Owns one node group per program while the pointer coordinator observes
   * each demanded instance through ordinary scheduler reads.
   */
  #startScopedPrograms(
    resultCell: Cell<any>,
    options: RunnerRunOptions & {
      tx?: IExtendedStorageTransaction;
      givenPattern?: Pattern;
    },
  ): ScopedPieceRegistration {
    // Taken out of `options` here, as `#startCore` does: the registration's
    // closures live as long as the piece, and one that named `options` would
    // keep its `tx`, the start's transaction, for that long.
    const { tx: startTx, givenPattern, parentPieceRootId } = options;
    const pieceKey = this.#getDocKey(resultCell);
    // A run asking for a program of a registered piece reaches the
    // registration's `ensure()` through `#startWithTx()`, so a start that
    // finds the piece registered has nothing to add to it.
    const existing = this.#scopedPieces.get(pieceKey);
    if (existing !== undefined) return existing;
    const variants = new Map<string, PieceRegistration>();
    const programs = new Map<string, Pattern>();
    const originInstances = new Set<ScopeKey>();
    const selections = new Map<string, ImplementationSelection>();
    const choices = new Map<ScopeKey, string>();
    const pendingChoices = new Map<IExtendedStorageTransaction, {
      instance: ScopeKey;
      selected: string | undefined;
    }>();
    const [cancelGroup, addCancel] = useCancelGroup();
    let active = true;
    // `#scopedPieces` holds this registration only while it is active, so
    // `wake()`, reached only through it, never runs a cancelled one. Every
    // cleanup runs even when an earlier one throws, and the failures are
    // rethrown together once all have run.
    const cancel = (() => {
      if (!active) return;
      active = false;
      this.#scopedPieces.delete(pieceKey);
      for (const registration of variants.values()) {
        addCancel(() => {
          this.#allCancels.delete(registration);
          registration();
        });
      }
      addCancel(() => {
        variants.clear();
        programs.clear();
        originInstances.clear();
        selections.clear();
        choices.clear();
        pendingChoices.clear();
        this.#runtime.releaseRuntimeOwnedStores(
          resultCell.getAsNormalizedFullLink(),
          runtimeWritePolicyAuthorization,
        );
      });
      cancelGroup();
    }) as ScopedPieceRegistration;
    cancel.graphIsInstalled = () =>
      [...variants.values()].some((variant) => variant.graphIsInstalled());
    cancel.variants = variants;
    cancel.programs = programs;
    cancel.originInstances = originInstances;
    cancel.piece = resultCell.getAsNormalizedFullLink().id;
    this.#cancels.set(pieceKey, cancel);
    this.#allCancels.add(cancel);
    this.#scopedPieces.set(pieceKey, cancel);

    const readSelection = (tx: IExtendedStorageTransaction) => {
      const cell = resultCell.withTx(tx);
      return asPatternIdentityRef(cell.getMetaRaw("patternIdentity")) ??
        this.#sessionPatternPointer(cell);
    };
    const retireUnused = () => {
      const selected = new Set([
        ...choices.values(),
        ...[...pendingChoices.values()].map((choice) => choice.selected),
      ]);
      for (const [key, registration] of variants) {
        if (selected.has(key)) continue;
        variants.delete(key);
        programs.delete(key);
        selections.delete(key);
        this.#allCancels.delete(registration);
        registration();
      }
    };
    const recordSelection = (
      tx: IExtendedStorageTransaction,
      selected: string | undefined,
    ) => {
      const identity = tx.tx.scopeKeyIdentity ?? this.#runtime.scopeKeyIdentity;
      const instance = resolveScopeKey(
        resultCell.getAsNormalizedFullLink().scope,
        identity,
      );
      const alreadyRecorded = pendingChoices.has(tx);
      if (!alreadyRecorded && choices.get(instance) === selected) {
        // An earlier pending choice can still replace the accepted one. Keep
        // this observation until both transactions receive their verdicts.
        const hasPendingChange = [...pendingChoices.values()].some((choice) =>
          choice.instance === instance && choice.selected !== selected
        );
        if (!hasPendingChange) return;
      }
      pendingChoices.set(tx, { instance, selected });
      if (alreadyRecorded) return;
      this.#afterAcceptedCommit(tx, (accepted) => {
        if (!active) return;
        const choice = pendingChoices.get(tx);
        pendingChoices.delete(tx);
        if (accepted && choice) {
          if (choice.selected === undefined) choices.delete(choice.instance);
          else choices.set(choice.instance, choice.selected);
        }
        retireUnused();
      });
    };
    cancel.ensure = (tx, pattern) => {
      if (!active) return;
      const ref = this.#entryRefForPattern(pattern);
      const key = patternIdentityKey(ref);
      programs.set(key, pattern);
      recordSelection(tx, key);
      if (variants.get(key)?.graphIsInstalled()) {
        for (const initialize of selections.get(key)!.instanceInitializers) {
          initialize(tx);
        }
        return;
      }
      const selection: ImplementationSelection = {
        key,
        actions: new Set(),
        instanceInitializers: new Set(),
        matches: (runTx) => {
          if (!active) return false;
          const selected = readSelection(runTx);
          return selected !== undefined && patternIdentityKey(selected) === key;
        },
      };
      selections.set(key, selection);
      this.#startCore(resultCell, {
        tx,
        givenPattern: pattern,
        doNotUpdateOnPatternChange: true,
        parentPieceRootId,
        variantRegistration: { registrations: variants, selection },
      });
    };
    const coordinator: Action = (tx) => {
      // Whether this instance records a source origin, for the currency
      // index (`pieceCurrencyFacts()`): the instance is read here in any
      // case, for its pattern pointer.
      const instance = resolveScopeKey(
        resultCell.getAsNormalizedFullLink().scope,
        tx.tx.scopeKeyIdentity ?? this.#runtime.scopeKeyIdentity,
      );
      if (
        typeof resultCell.withTx(tx).getMetaRaw("patternSource") === "string"
      ) originInstances.add(instance);
      else originInstances.delete(instance);
      const selected = readSelection(tx);
      if (selected === undefined) {
        recordSelection(tx, undefined);
        return;
      }
      const live = this.#runtime.patternManager
        .artifactFromIdentitySyncInSpace(
          selected.identity,
          selected.symbol,
          resultCell.space,
        ) as Pattern | undefined;
      if (live === undefined) {
        return this.#runtime.patternManager.loadPatternByIdentity(
          selected.identity,
          selected.symbol,
          resultCell.space,
        ).then((loaded) => {
          if (loaded === undefined) {
            throw new Error(
              `Selected program ${patternIdentityKey(selected)} is unavailable`,
            );
          }
          throw new RetryImmediately("Loading the selected program");
        });
      }
      cancel.ensure(tx, live);
    };
    Object.assign(coordinator, {
      implementationHash: "cf:runner/program-selection",
      schedulerInstanceKey: pieceKey,
      reads: [resultCell.getAsNormalizedFullLink()],
      writes: [resultCell.getAsNormalizedFullLink()],
    });
    cancel.wake = () => {
      this.#runtime.scheduler.invalidateAction(coordinator);
      for (const selection of selections.values()) {
        for (const action of selection.actions) {
          this.#runtime.scheduler.invalidateAction(action);
        }
      }
    };
    addCancel(this.#runtime.scheduler.subscribe(
      coordinator,
      this.#schedulerRehydrationOptions(
        resultCell,
        false,
        parentPieceRootId,
      ),
    ));
    if (startTx && givenPattern) {
      cancel.ensure(startTx, givenPattern);
    }
    return cancel;
  }

  /** Clears one scoped instance's program selection and result atomically. */
  clearInTransaction(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<unknown>,
  ): void {
    if (!this.#usesScopedPrograms(resultCell)) {
      const key = this.#getDocKey(resultCell);
      const registration = this.#cancels.get(key);
      tx.addCommitCallback((committed, outcome) => {
        if (outcome.error) return;
        const retire = () => {
          if (
            registration !== undefined &&
            this.#cancels.get(key) === registration &&
            getPatternIdentityRef(resultCell.withTx(undefined)) === undefined
          ) this.stop(resultCell);
        };
        const settlement = waveSettlementOf(committed) ?? waveSettlementOf(tx);
        if (settlement === undefined) retire();
        else {
          void settlement.then((accepted) => {
            if (accepted.error === undefined) retire();
          });
        }
      });
    }
    const result = resultCell.withTx(tx);
    const key = this.#getSetupKey(result);
    if (this.#runtime.servingPosture) {
      this.#stageSessionPatternPointer(tx, result, undefined);
    } else {
      const prior = this.#sessionPatternPointers.get(key);
      this.#sessionPatternPointers.delete(key);
      tx.addCommitCallback((_committed, outcome) => {
        if (outcome.error && prior && !this.#sessionPatternPointers.has(key)) {
          this.#sessionPatternPointers.set(key, prior);
        }
      });
    }
    result.setMetaRaw("patternIdentity", undefined, rawMetaWriteAuthorization);
    result.set(undefined);
  }

  /**
   * Core start implementation. Sets up cancel groups, instantiates nodes,
   * and watches for pattern changes.
   *
   * @param resultCell - The result cell to start
   * @param options.tx - Transaction to use for initial setup (optional)
   * @param options.givenPattern - The pattern to instantiate
   * @param options.onInitialCommit - Receives the settlement of the commit the
   * initial instantiation makes of its own transaction, when it makes one
   * @returns The exact cancel registration installed for this start
   */
  #startCore<T = any>(
    resultCell: Cell<T>,
    options: {
      tx?: IExtendedStorageTransaction;
      variantRegistration?: PieceVariantRegistration;
      givenPattern: Pattern;
      doNotUpdateOnPatternChange?: boolean;
      schedulerRehydration?: SchedulerRehydrationSubscriptionOptions;
      // Resumed-from-synced-state: hold each action's initial rehydration/run
      // until the space has finished syncing, so consumers don't race the data.
      awaitSyncBeforeInitialRun?: boolean;
      // See RunnerRunOptions.parentPieceRootId.
      parentPieceRootId?: string;
      onInitialCommit?: (settlement: PieceInstantiationSettlement) => void;
    },
  ): Cancel {
    // Every option is taken out of `options` here, and nothing below names
    // `options` again: a closure that did would keep the object, and through
    // its `tx` the start's transaction, for as long as the piece runs.
    const {
      tx,
      givenPattern,
      doNotUpdateOnPatternChange,
      variantRegistration,
      schedulerRehydration: givenSchedulerRehydration,
      awaitSyncBeforeInitialRun,
      parentPieceRootId,
      onInitialCommit,
    } = options;
    if (
      variantRegistration === undefined &&
      this.#usesScopedPrograms(resultCell)
    ) {
      return this.#startScopedPrograms(resultCell, options);
    }
    const registrations: Map<string, PieceRegistration> =
      variantRegistration?.registrations ?? this.#cancels;
    const pieceKey = this.#getDocKey(resultCell);
    const key = variantRegistration?.selection.key ??
      this.#getDocKey(resultCell);
    // Before the registration below is set, so that a listener reads the
    // registry as it stood when this install began.
    this.#runtime.telemetry.submit({ type: "runner.piece.install", key });
    this.#locallyStoppedResults.delete(pieceKey);

    // Create cancel group early, before wiring pattern/node sinks.
    const [cancelGroup, addCancel] = useCancelGroup();
    // A recoverable instantiation may be waiting for its conflict/session gate
    // and a named-document pull before it retries. That work belongs to the
    // OUTER registration, not the retired node group: stopping the piece must
    // release the fire-and-forget settlement even when readiness never does.
    const retryReadinessTeardown = new AbortController();
    addCancel(() => retryReadinessTeardown.abort());
    const startLifecycleEpoch = this.#lifecycleEpoch;
    let active = true;
    const cancel = (() => {
      if (!active) return;
      active = false;
      this.#locallyCommittedHandlerResultStarts.delete(pieceKey);
      cancelGroup();
      // AFTER the group, not inside it. The stores this piece owns are
      // enrolled per instantiation and released once, with the piece — but a
      // builtin's teardown writes into those same stores on a transaction of
      // its own (a dialog takes its pending flag down, a fetch clears its
      // request id), and a release that ran first would leave those writes
      // measured against a ceiling the route can no longer answer. Releasing
      // as a member of the group would do exactly that: `useCancelGroup` runs
      // its members in insertion order, and this one is registered before the
      // node group is.
      //
      // Hanging it on the per-instantiation node group instead would be wrong
      // for a different reason: a swap, a repair and a withdrawn-contribution
      // recovery each tear that group down and re-instantiate, so the
      // enrollment would survive only while every such site happened to cancel
      // before instantiating.
      if (variantRegistration === undefined) {
        this.#runtime.releaseRuntimeOwnedStores(
          resultCell.getAsNormalizedFullLink(),
          runtimeWritePolicyAuthorization,
        );
      }
    }) as PieceRegistration;
    // `cancelNodes` holds the live graph's cancellation, and stands empty
    // between the retirement a refused instantiation commit performs and the
    // instantiation that replaces it.
    cancel.graphIsInstalled = () => cancelNodes !== undefined;
    cancel.installedProgram = () => {
      if (cancelNodes === undefined || installedPattern === undefined) {
        return undefined;
      }
      const ref = this.#runtime.patternManager.getArtifactEntryRef(
        installedPattern,
      );
      return {
        ...(ref !== undefined &&
          !PatternManager.isKeylessPatternIdentity(ref.identity) && { ref }),
        // A node whose module is named by a ref is one of the registry's
        // modules, and is not counted as computing nothing.
        computesNothing: installedPattern.nodes.every(({ module }) =>
          (module.type === "javascript" && module.wrapper === "handler") ||
          module.type === "pattern"
        ),
      };
    };
    registrations.set(key, cancel);
    this.#allCancels.add(cancel);

    // Helper to clean up on error
    const cleanup = () => {
      registrations.delete(key);
      if (registrations === this.#cancels) {
        this.#forgetStartsOf(pieceKey, cancel);
      }
      this.#allCancels.delete(cancel);
      cancel();
    };

    // Track the current pattern's identity key and node cancellation. The key
    // is `patternIdentityKey({identity, symbol})` for a keyed pattern, or a
    // keyless sentinel for a hand-built pattern with no stored pointer (whose
    // pattern can only change via a fresh run(), not via the meta watcher).
    const KEYLESS = "\0keyless";
    let currentPatternKey: string | undefined;
    // The key of the pattern whose nodes are live, in `currentPatternKey`'s
    // terms, which a swap whose setup does not land steps the watcher back to.
    let instantiatedPatternKey: string | undefined;
    // The swap requested last; only it may step the watcher back.
    let latestSwap: object | undefined;
    // For a start whose transaction writes the result document, that
    // transaction, and the pointer the watcher first reads while it is open:
    // the one the store holds apart from it. Cleared once the watcher reads
    // anything else, and when the transaction settles. `observePointer()`
    // says why.
    let laggingPointer:
      | { startTx: IExtendedStorageTransaction; key?: string }
      | undefined;
    // The identity of the pattern whose nodes are LIVE right now — which can
    // differ from `currentPatternKey` (the pointer value last observed): a
    // parent-driven start instantiates its given pattern while the durable
    // pointer may still hold an older identity. The unloadable-pointer
    // roll-forward below writes THIS ref back, never the observed key.
    let runningRef: { identity: string; symbol: string } | undefined;
    // The live pattern VALUE those nodes were instantiated from. Kept for the
    // roll-forward's keyless arm: when `runningRef` is absent or keyless (the
    // never-durable session mint), the durable convergence target is the
    // value's module-addressed PRODUCER — the first real entry ref up its
    // derivation chain (`resolveProducerEntryRef`).
    let runningPattern: Pattern | undefined;
    // The pattern every node of which was instantiated by the instantiation
    // made last, which `installedProgram()` reads both its pointer and its
    // nodes from, so the two are of one program. It stands empty from the
    // moment an instantiation begins until its last node is in, so one that
    // throws part way names no program.
    let installedPattern: Pattern | undefined;
    let cancelNodes: Cancel | undefined;
    let initialSchedulerRehydrationAvailable = true;
    // The cold-start setup repair `instantiateInitialPattern` found owed for
    // the pattern this start began with. It stages into the instantiation's
    // own transaction, so the setup and the graph that reads it land or fail
    // together, under the retries and the wave settlement that transaction
    // already has.
    let setupRepair: {
      pattern: Pattern;
      ref: { identity: string; symbol: string };
      stage: (tx: IExtendedStorageTransaction) => void;
    } | undefined;
    // The pattern this start began with, and the identity it is pinned as,
    // where the start judges the piece's stored setup against it. Every
    // commit of the start's instantiation judges it again, a retry's
    // included, since a retry reads a basis that may carry another record.
    let judgedStart: {
      pattern: Pattern;
      ref: { identity: string; symbol: string };
    } | undefined;
    // The work the pattern watcher has in flight following a move of the
    // piece's pointer, from seeing the move until it runs the incoming pattern
    // or keeps the running one. A recovering instantiation waits it out: only
    // once it settles is it known whether the move installed a graph.
    const pointerFollows = new Set<Promise<unknown>>();

    // Helper to instantiate nodes for a pattern. Returns the settlement of the
    // transaction it commits itself, and nothing when it stages into `useTx`.
    // A transaction it makes itself receives `carryDecision`, what decided a
    // swap to `pattern`. Each caller calls it only while the registration is
    // active, in the lifecycle epoch it began in.
    const instantiatePattern = (
      pattern: Pattern,
      useTx?: IExtendedStorageTransaction,
      retry?: InstantiationRetry,
      carryDecision?: (to: IExtendedStorageTransaction) => void,
    ): PieceInstantiationSettlement | undefined => {
      const shouldCommit = !useTx;
      const judged = shouldCommit && judgedStart?.pattern === pattern
        ? judgedStart
        : undefined;
      const owed = judged === undefined
        ? undefined
        : this.#startOwes(resultCell, pattern, judged.ref);
      // Refused before any node is installed, so no child is instantiated at
      // the numbers this build gives it, and before any transaction is
      // opened, so nothing is written.
      if (judged !== undefined && owed?.owed === "hold" && owed.recorded) {
        throw this.#pieceStateMoved(resultCell, judged.ref, owed);
      }
      // Create new cancel group for nodes
      const [nodeCancel, addNodeCancel] = useCancelGroup();
      cancelNodes = nodeCancel;
      addCancel(nodeCancel);

      // Instantiate nodes
      const actualTx = useTx ?? this.#runtime.edit();
      if (useTx === undefined && carryDecision !== undefined) {
        carryDecision(actualTx);
      }
      enrollPieceOwnedStores(actualTx, resultCell, pattern);
      // A transaction that also carries the cold-start setup repair is named
      // for it, so its seal and any refusal of it are attributed to the repair
      // rather than to an ordinary instantiation.
      const repair = setupRepair?.pattern === pattern &&
          owed?.owed === "repair"
        ? setupRepair
        : undefined;
      const startActionId = `${
        repair ? "piece-start-repair" : "piece-instantiate"
      }/${resultCell.sourceURI}`;
      if (shouldCommit) {
        // Self-minted instantiation tx (the hot-swap watcher's swapToPattern
        // arm reaches here tx-less): runtime-internal piece machinery with no
        // scheduler run around it, so stamp the sanctioned bookkeeping kind
        // (serving-loop.md §3d) like the sibling setup write in swapToPattern
        // below. A PROVIDED tx keeps its caller's stamp — never restamped here.
        // No-op off the serving posture.
        this.#runtime.stampServerRun(actualTx, {
          actionId: startActionId,
          kind: "bookkeeping",
        });
        // The instantiation's writes are authored bookkeeping bound for
        // the wire, so it reads the durable replica view: a commit basis
        // naming a client speculation layer is refused terminally
        // (speculation.md §6), and the arm that catches that refusal
        // retires the piece registration along with the event handlers
        // its graph installed.
        markDurableReadTx(actualTx);
        if (repair !== undefined) {
          // Staged ahead of the nodes, which read what it writes. Fail
          // closed: a repair that cannot proceed aborts the transaction
          // before anything is wired or committed, and the piece is left
          // exactly as it was.
          try {
            repair.stage(actualTx);
          } catch (repairError) {
            actualTx.abort();
            throw repairError;
          }
        }
      }
      // A boot snapshot belongs to exactly one pattern instantiation. A later
      // patternIdentity hot-swap must register fresh under the same durable
      // piece identity rather than replaying the old implementation's cache.
      const schedulerRehydration = initialSchedulerRehydrationAvailable
        ? givenSchedulerRehydration ?? this.#schedulerRehydrationOptions(
          resultCell,
          awaitSyncBeforeInitialRun,
          parentPieceRootId,
        )
        : this.#schedulerRehydrationOptions(
          resultCell,
          undefined,
          parentPieceRootId,
        );
      schedulerRehydration.implementationSelection = variantRegistration
        ?.selection;
      initialSchedulerRehydrationAvailable = false;
      let commitSettlement: PieceInstantiationSettlement | undefined;
      try {
        if (
          this.#runtime.servingPosture &&
          this.#runtime.experimental.serverExecution &&
          sessionScopedArgumentKeys(pattern.argumentSchema).length > 0
        ) {
          const selection = schedulerRehydration.implementationSelection;
          const argument = getMetaLink(resultCell.withTx(actualTx), "argument");
          const bindings = argument ? [argument] : [];
          const declaredTargets = bindings.flatMap((link) =>
            sessionScopedArgumentKeys(pattern.argumentSchema).map((key) => ({
              ...link,
              scope: "user" as const,
              path: [...link.path, key],
            }))
          );
          this.#subscribeScopedInputInitializer(
            resultCell,
            pattern,
            selection,
            bindings,
            declaredTargets,
            schedulerRehydration,
            addNodeCancel,
          );
        }
        installedPattern = undefined;
        // A program that registers no computation changes no node of the
        // scheduler's, so the piece is reported as changed here, for a
        // serving loop that records it (`pieceCurrencyFacts()`). A variant
        // is one program of a piece whose result each viewer holds an
        // instance of, which always has the node that selects its programs.
        if (variantRegistration === undefined) {
          this.#runtime.scheduler.notePieceInstalled(
            resultCell.getAsNormalizedFullLink().id,
          );
        }
        for (const [nodeIndex, node] of pattern.nodes.entries()) {
          const baseCell = resultCell.withTx(actualTx);
          this.#instantiateNode(
            actualTx,
            node,
            baseCell,
            addNodeCancel,
            pattern,
            {
              ...schedulerRehydration,
              viewNodeId: viewNodeId(
                resultCell.getAsNormalizedFullLink(),
                nodeIndex,
              ),
            },
          );
        }
        installedPattern = pattern;
      } finally {
        if (shouldCommit) {
          this.#runtime.prepareTxForCommit(actualTx);
          // Fire-and-forget by design (start() resolves before the
          // commit settles, and only `startWithCommit()` waits for it), but
          // NEVER swallowed: a refused or failed instantiation commit means
          // the piece is running against writes that never landed, so the
          // failure surfaces loudly and, on a serving runtime, counted.
          const instantiateActionId = startActionId;
          const patternKeyAtInstantiation = currentPatternKey;
          const teardownRegistrationIfCurrent = () => {
            if (registrations.get(key) !== cancel) return;
            registrations.delete(key);
            if (registrations === this.#cancels) {
              this.#forgetStartsOf(pieceKey, cancel);
            }
            this.#allCancels.delete(cancel);
            cancel();
          };
          const exactNodesAreCurrent = () =>
            active && startLifecycleEpoch === this.#lifecycleEpoch &&
            registrations.get(key) === cancel && cancelNodes === nodeCancel &&
            currentPatternKey === patternKeyAtInstantiation;
          // `refusal` is how the commit was lost: its basis to a concurrent
          // write, its whole contribution to the serving wave, a policy
          // manifest install to another participant, an absence claim over
          // the documents `absent` names that the store holds, or none of
          // these, which is terminal. A dropped contribution takes one retry,
          // once the replica has taken each commit `superseded` names that
          // the wave dropped it over, so that the retry writes over what
          // those commits left rather than past it. One retry is enough
          // for a lost install: a manifest never changes once present, so
          // once the catch-up has loaded it the install reads it as present
          // and writes nothing, and the same refusal cannot recur. A lost
          // basis can take a round per concurrent write that lands while the
          // retry is in flight, since each round reads only what its own
          // catch-up brought in. An absence claim can take a round per layer
          // of documents: the retry reads each named document at the
          // revision the catch-up loaded, and may follow a link in one to a
          // document not yet loaded, so each such round has to name a
          // document no earlier round loaded. The rounds of both kinds come
          // from one budget, `PIECE_RUN_START_MAX_RETRIES`, the bound
          // `Runtime.editWithRetry()` and a named piece's run start also put
          // on a basis that keeps moving. A start repair the principal may
          // not commit, a READ member's start of a piece another build set
          // up, takes one retry with no repair staged: the piece then runs
          // for them over the stored setup, as it does for anyone the start
          // owes no repair, and the next start by a writer repairs it.
          const recoverInstantiation = async (
            error: unknown,
            refusal:
              | "absence"
              | "basis"
              | "dropped"
              | "manifest"
              | "repair"
              | "terminal",
            { absent = [], superseded }: {
              absent?: readonly string[];
              superseded?: readonly SupersededOutput[];
            } = {},
          ): PieceInstantiationSettlement => {
            if (!exactNodesAreCurrent()) {
              // A stop, a runtime cycle, or a newer instantiation retired
              // these nodes while the commit was in flight. Whoever holds
              // the key now has their own graph; nothing was lost.
              logger.warn("piece-start-commit-superseded", () => [
                `piece-start commit ${instantiateActionId} was refused after ` +
                "its nodes were retired; the current owner is unaffected",
                error,
              ]);
              return;
            }
            // A refused repair is recoverable whatever round the commit was
            // on: its retry drops the repair, after which no commit of this
            // start carries one, so it can be taken once and no more.
            const recoverable = refusal !== "terminal" &&
              (retry === undefined || refusal === "repair" ||
                (refusal === "basis" && retry.roundsLeft > 0) ||
                (refusal === "absence" && retry.roundsLeft > 0 &&
                  absent.some((key) => !retry.loaded.has(key))));
            if (!recoverable) {
              // Either this failure was never the recoverable class, or an
              // earlier recovery leaves it none: the one retry of a manifest
              // or of a dropped contribution lost the same way, or a round
              // over documents claimed absent reached none not yet loaded, or
              // the rounds are spent. The graph's setup does not become
              // durable and the load has genuinely failed.
              const failure = this.#reportPieceStartCommitFailure(
                instantiateActionId,
                error,
              );
              teardownRegistrationIfCurrent();
              return failure;
            }

            // Recoverable, and about to be recovered: the setup writes have
            // not landed YET. Counting this as a structure-load failure
            // would report a loss that the retry below goes on to repair,
            // and a routine race would read as a health regression.
            logger.warn("piece-start-commit-recovering", () => [
              `piece-start commit ${instantiateActionId} ` + (refusal ===
                  "manifest"
                ? "was refused over a policy manifest another participant " +
                  "installed; loading the manifest, and instantiating once " +
                  "more if it loads"
                : refusal === "absence"
                ? "claimed documents absent that the store holds; loading " +
                  "them, and instantiating once more if they load"
                : refusal === "dropped"
                ? "had its contribution dropped from the serving wave; " +
                  "re-instantiating once the replica takes what it lost to"
                : refusal === "repair"
                ? "carried a setup repair this principal may not commit; " +
                  "instantiating once more with no repair staged"
                : "lost its basis to a concurrent write; re-instantiating " +
                  "from the caught-up view"),
              error,
            ]);
            if (refusal === "repair") setupRepair = undefined;

            // The graph reads its own pending setup and internal-cell writes
            // while it is installed. A stale-read refusal or a later wave
            // withdrawal means those writes never became durable. Retire only
            // the nodes this transaction installed; the outer registration
            // remains in place so its parent/root owner keeps the same
            // cancellation handle.
            nodeCancel();
            if (cancelNodes === nodeCancel) cancelNodes = undefined;
            const unloaded = await this.#runtime.awaitCommitRetryReadiness(
              error,
              retryReadinessTeardown.signal,
              superseded,
            );

            // A pointer that moved during the wait has a follow in flight,
            // which either runs the incoming pattern or keeps the running
            // one. The retry waits for it: a retry staged first would
            // re-stage the running pattern's setup repair over a pointer
            // that names another pattern, which the repair refuses, and its
            // failure would tear down the piece the follow is about to run.
            if (pointerFollows.size > 0) {
              const tornDown = new Promise<void>((resolve) =>
                retryReadinessTeardown.signal.addEventListener(
                  "abort",
                  () => resolve(),
                  { once: true },
                )
              );
              while (
                pointerFollows.size > 0 &&
                !retryReadinessTeardown.signal.aborted
              ) {
                await Promise.race([
                  Promise.allSettled([...pointerFollows]),
                  tornDown,
                ]);
              }
            }

            // A stop aborts the waits above; a runtime cycle, a newer
            // registration, or a newer instantiation, the incoming pattern's
            // among them, owns the key now. A follow that kept the running
            // pattern installed no graph for it, so the retry below is what
            // gives that pattern a graph to keep. Otherwise retry, handing
            // the retry what it may still recover, so that a failure it may
            // not tears the registration down instead of spinning.
            const supersededBy = retryReadinessTeardown.signal.aborted ||
                !active
              ? "a stop"
              : startLifecycleEpoch !== this.#lifecycleEpoch
              ? "a runtime cycle"
              : registrations.get(key) !== cancel
              ? "a newer registration"
              : cancelNodes !== undefined
              ? "a newer instantiation"
              : undefined;
            if (supersededBy !== undefined) {
              logger.warn("piece-start-commit-superseded", () => [
                `piece-start commit ${instantiateActionId} was not retried: ` +
                `${supersededBy} took the piece over during its catch-up`,
              ]);
              return;
            }
            // A retry reads the documents the catch-up loaded. One that could
            // not be loaded would read as absent again, a manifest to be
            // installed again or a document to be claimed absent again, so
            // the start fails here, with the reason the load gave.
            if (
              (refusal === "manifest" || refusal === "absence") &&
              unloaded.length > 0
            ) {
              const failure = this.#reportPieceStartCommitFailure(
                instantiateActionId,
                catchUpLoadFailure(
                  `piece-start commit ${instantiateActionId} ` +
                    (refusal === "manifest"
                      ? "lost a policy manifest install"
                      : "claimed documents absent that the store holds"),
                  unloaded,
                ),
              );
              teardownRegistrationIfCurrent();
              return failure;
            }
            try {
              return await instantiatePattern(
                pattern,
                undefined,
                refusal === "manifest" || refusal === "dropped" ||
                  refusal === "repair"
                  ? { roundsLeft: 0, loaded: new Set() }
                  : {
                    roundsLeft: (retry?.roundsLeft ??
                      PIECE_RUN_START_MAX_RETRIES) - 1,
                    loaded: new Set([...(retry?.loaded ?? []), ...absent]),
                  },
                carryDecision,
              );
            } catch (retryError) {
              const failure = this.#reportPieceStartCommitFailure(
                instantiateActionId,
                retryError,
              );
              teardownRegistrationIfCurrent();
              return failure;
            }
          };
          // The settlement of a commit whose setup writes landed. A retry
          // says so at the level `piece-start-commit-recovering` is logged
          // at, so that each recovery's log says how it ended.
          const reportRecovered = (): undefined => {
            if (retry === undefined) return;
            logger.warn("piece-start-commit-recovered", () => [
              `piece-start commit ${instantiateActionId} landed on its retry`,
            ]);
          };
          const commitWork = actualTx.commit().settled.then(
            async ({ error }): PieceInstantiationSettlement => {
              if (error !== undefined) {
                // A lost manifest install recovers in every posture, for the
                // reason `refusalNamesOnlyPolicyManifests` gives.
                if (refusalNamesOnlyPolicyManifests(error)) {
                  return await recoverInstantiation(error, "manifest");
                }
                // So does a claim of absence over documents the store holds,
                // for the reason `refusalClaimsOnlyAbsence` gives.
                if (refusalClaimsOnlyAbsence(error)) {
                  return await recoverInstantiation(error, "absence", {
                    absent: conflictKeys(error),
                  });
                }
                // So does any other stale read, refused by the server or by
                // this replica's own consistency check: the retry reads the
                // replica once the refusal's catch-up has brought the
                // conflicting documents into it, whichever side wrote them.
                // And so does a read through another commit's layer that was
                // refused or dropped meanwhile, as the commits a lost start
                // left behind are: the retry reads without that layer.
                if (
                  isStaleReadConflict(error) ||
                  isStorageTransactionInconsistent(error) ||
                  isDeadDependencyRejection(error)
                ) {
                  return await recoverInstantiation(error, "basis");
                }
                // A repair refused for want of authority is the repair's
                // failure, not the start's: the plain instantiation the
                // principal is entitled to is what the retry commits.
                if (
                  repair !== undefined &&
                  isPermanentAuthorizationRefusal(
                    error as Parameters<
                      typeof isPermanentAuthorizationRefusal
                    >[0],
                  )
                ) {
                  return await recoverInstantiation(error, "repair");
                }
                const failure = this.#reportPieceStartCommitFailure(
                  instantiateActionId,
                  error,
                );
                if (exactNodesAreCurrent()) teardownRegistrationIfCurrent();
                return failure;
              }
              const settlement = waveSettlementOf(actualTx);
              if (settlement === undefined) return reportRecovered();
              const settled = await settlement;
              if (settled.error === undefined) return reportRecovered();

              const waveWithdrawalCause = settled.error.waveWithdrawalCause;
              if (waveWithdrawalCause === "wave-abandoned") {
                // Explicit abandon is clean enclosing-lifecycle teardown, not a
                // structure-load failure. Keep it visible without incrementing
                // the serving runtime's failure observer/health counter.
                logger.warn("piece-start-commit-abandoned", () => [
                  `piece-start commit ${instantiateActionId} was withdrawn by ` +
                  "wave abandon; the enclosing lifecycle owns any restart",
                  settled.error,
                ]);
                if (exactNodesAreCurrent()) teardownRegistrationIfCurrent();
                return;
              }
              // A WHOLE contribution drop is recoverable in the same sense the
              // stale-read refusal is, and the helper reports only if its one
              // retry also loses. Any other withdrawal takes the same
              // terminal arm a second failure takes.
              return await recoverInstantiation(
                settled.error,
                waveWithdrawalCause === "contribution-dropped"
                  ? "dropped"
                  : "terminal",
                { superseded: settled.error.supersededOutputs },
              );
            },
          ).catch((error) => {
            const failure = this.#reportPieceStartCommitFailure(
              instantiateActionId,
              error,
            );
            if (exactNodesAreCurrent()) teardownRegistrationIfCurrent();
            return failure;
          });
          this.#pendingPieceInstantiationSettlements.add(commitWork);
          commitWork.finally(() =>
            this.#pendingPieceInstantiationSettlements.delete(commitWork)
          );
          commitSettlement = commitWork;
        }
      }
      return commitSettlement;
    };

    // Helper to set up the pattern watcher. Sinks on the `patternIdentity` meta
    // (the only pattern pointer); a keyless pattern writes none, so its watcher
    // is inert by design (keyless patterns change only via a fresh run()).
    const setupPatternWatcher = () => {
      const { promise: cancelled, resolve: markCancelled } = Promise
        .withResolvers<void>();
      const follows: WatcherFollows = {
        pending: new Set(),
        cancelled,
        isCancelled: false,
      };
      addCancel(() => {
        follows.isCancelled = true;
        markCancelled();
      });
      /** Records `work` among the follows a recovering instantiation waits out. */
      const followingPointer = (work: Promise<unknown>): void => {
        pointerFollows.add(work);
        const settle = () => pointerFollows.delete(work);
        work.then(settle, settle);
      };
      // A hot-swap targets a DIFFERENT program over this piece's existing doc:
      // the incoming pattern's internal cells and its argument-schema
      // defaults have never been materialized here. A fresh start() does
      // that in its setup phase, so run the same setup state first, and only
      // tear down the old nodes once it commits — a failed setup leaves the
      // running pattern in place instead of a dead piece.
      const swapToPattern = (
        loaded: Pattern | NodeFactory<unknown, unknown>,
        newRef: { identity: string; symbol: string },
      ) => {
        const pattern = this.#resolveToPattern(loaded as Pattern);
        const swap = {};
        latestSwap = swap;
        const carryDecision = this.#takeRunDecision(pieceKey, newRef);
        // Whoever moved the pointer may have staged the incoming pattern in
        // the same transaction, which is how a transition makes staging and
        // the pointer succeed or fail together. Its completion marker says
        // so, and staging what is already staged would restage the argument a
        // second time for no gain: re-instantiate and stop.
        const setupMarker = getPatternSetupIdentityRef(resultCell);
        if (
          setupMarker?.identity === newRef.identity &&
          setupMarker.symbol === newRef.symbol
        ) {
          cancelNodes?.();
          instantiatePattern(pattern, undefined, undefined, carryDecision);
          runningRef = newRef;
          instantiatedPatternKey = patternIdentityKey(newRef);
          return;
        }
        const setupTx = this.#runtime.edit();
        // The swap's setup reads nothing before this, so it begins here.
        const setupBegan = nextJournalPosition(setupTx);
        // Under an installed seal destination (serving-loop.md §3d) every
        // commit path declares its run context; the swap's setup write is
        // runtime-internal bookkeeping. A no-op everywhere else. The action
        // identity is per PIECE (the swapped result cell's stable address), not
        // per {identity, symbol}: two pieces swapping to one pattern must not
        // share a basis action (their rows would overwrite each other under
        // §3b's per-(action, instance) replacement), while consecutive swaps of
        // ONE piece overwrite, which keeps the rows bounded.
        const pieceLink = resultCell.getAsNormalizedFullLink();
        this.#runtime.stampServerRun(setupTx, {
          actionId: `pattern-swap/${pieceLink.space}/${
            pieceLink.scope ?? "space"
          }/${pieceLink.id}`,
          kind: "bookkeeping",
        });
        if (carryDecision !== undefined) {
          carryDecision(setupTx);
        }
        const finishSwap = (
          setupDecision: (to: IExtendedStorageTransaction) => void,
        ) => {
          cancelNodes?.();
          instantiatePattern(pattern, undefined, undefined, setupDecision);
          runningRef = newRef;
          runningPattern = pattern;
          instantiatedPatternKey = patternIdentityKey(newRef);
        };
        // A swap whose setup does not land leaves the running pattern in
        // place. Neither the watcher nor the result-pattern memo may go on
        // naming the pattern that did not arrive, or a later request for it
        // reads as no change and the swap never happens.
        const keepRunningPattern = () => {
          if (
            latestSwap === swap &&
            currentPatternKey === patternIdentityKey(newRef)
          ) {
            currentPatternKey = instantiatedPatternKey;
          }
          this.#evictResultPatternMemos(`${pieceLink.space}/${pieceLink.id}`);
          // A later swap to the same pattern is decided as this one was.
          if (
            carryDecision !== undefined && active &&
            !this.#runDecisions.has(pieceKey)
          ) {
            this.#runDecisions.set(pieceKey, {
              pattern: patternIdentityKey(newRef),
              carry: carryDecision,
            });
          }
        };
        // The running graph is replaced only once the setup it reads is
        // accepted. A commit can be refused, and a serving wave can still
        // WITHDRAW one at the commit step (a conflict drop, a lease-lost
        // abort) after `commit().settled` resolved (waveSettlementOf). Either
        // way the OLD graph stays: v2 running against setup that never landed
        // would read internal cells nothing materialized, while
        // old-graph-plus-new-pointer is a coherent not-yet-swapped state a
        // later pointer write (or reactivation) repairs. Events for the piece
        // wait for the outcome (`pendingPatternChangeFor`).
        const setupWork = (async () => {
          let setupDecision: (to: IExtendedStorageTransaction) => void;
          try {
            this.#applySetupState(
              setupTx,
              pattern,
              newRef,
              {
                sameStoredSetup: false,
                restageStoredArgument: true,
                storedSetupMatches: false,
              },
              undefined,
              resultCell,
              setupBegan,
            );
            // The new graph is set up from what the setup read, and from what
            // decided the swap, which the setup carries.
            setupDecision = this.#runDecisionOf(setupTx);
            this.#runtime.prepareTxForCommit(setupTx);
            const committed = await setupTx.commit().settled;
            if (committed.error !== undefined) {
              logger.error(
                "pattern-swap-setup-error",
                `Setup for swapped-in pattern ${newRef.identity}#${newRef.symbol} was refused at commit`,
                committed.error,
              );
              keepRunningPattern();
              return;
            }
          } catch (error) {
            logger.error(
              "pattern-swap-setup-error",
              `Setup for swapped-in pattern ${newRef.identity}#${newRef.symbol} failed`,
              error,
            );
            keepRunningPattern();
            return;
          }
          const settlement = waveSettlementOf(setupTx);
          if (settlement !== undefined) {
            const settled = await settlement;
            if (settled.error !== undefined) {
              logger.warn(
                "pattern-swap-setup-withdrawn",
                () => [
                  `Setup for swapped-in pattern ${newRef.identity}#${newRef.symbol} was withdrawn by the wave; the running pattern is preserved`,
                  settled.error,
                ],
              );
              keepRunningPattern();
              return;
            }
          }
          // Liveness + supersession: the piece may have stopped, the
          // runtime cycled, or a NEWER pointer write swapped past this
          // one while the settlement was pending.
          if (!active || startLifecycleEpoch !== this.#lifecycleEpoch) return;
          if (currentPatternKey !== patternIdentityKey(newRef)) return;
          finishSwap(setupDecision);
        })().catch((error) => {
          logger.error(
            "pattern-swap-setup-error",
            `Setup for swapped-in pattern ${newRef.identity}#${newRef.symbol} failed`,
            error,
          );
        });
        // A serving runtime's setup waits for its wave, which settles after
        // the cycle that sealed into it ends, so a caller in that cycle could
        // not wait for it (`patternPointerFollowed()`), and an event held on it
        // would hold the wave (`pendingPatternChangeFor()`).
        followingPointer(setupWork);
        if (this.#runtime.sealDestinationInstalled) {
          this.#pendingWatcherPatternLoads.add(setupWork);
          setupWork.finally(() =>
            this.#pendingWatcherPatternLoads.delete(setupWork)
          );
        } else {
          this.#trackWatcherPatternLoad(pieceKey, follows, setupWork);
        }
      };
      // The session-swap half of the watcher (see `#sessionPatternSwaps`):
      // exactly the sinkMeta arm's semantics, driven directly with a live
      // pattern value instead of through a durable pointer a keyless piece
      // is forbidden to write.
      const sessionSwapHandler = (
        pattern: Pattern,
        newRef: { identity: string; symbol: string },
      ) => {
        if (!active || startLifecycleEpoch !== this.#lifecycleEpoch) return;
        const newKey = patternIdentityKey(newRef);
        if (newKey === currentPatternKey) return; // No change
        currentPatternKey = newKey;
        swapToPattern(pattern, newRef);
      };
      this.#sessionPatternSwaps.set(pieceKey, sessionSwapHandler);
      addCancel(() => {
        if (this.#sessionPatternSwaps.get(pieceKey) === sessionSwapHandler) {
          this.#sessionPatternSwaps.delete(pieceKey);
          this.#runDecisions.delete(pieceKey);
        }
      });
      // Follow a pointer the watcher saw move to `newRef`: swap to the
      // pattern the runtime holds, or load it first.
      const followPointer = (
        newRef: { identity: string; symbol: string },
        newKey: string,
      ): void => {
        // In-memory fast path: the module is usually live this session.
        const live = this.#runtime.patternManager
          .artifactFromIdentitySyncInSpace(
            newRef.identity,
            newRef.symbol,
            resultCell.space,
          ) as Pattern | undefined;
        if (live) {
          // A pointer moved here, by this runtime or by a transition it
          // took part in, has what the incoming pattern reads in place
          // and swaps at once, in the state the pointer moved in. One
          // moved elsewhere may point at a pattern whose argument and
          // owned cells another replica wrote: the store delivers none of
          // them with the pointer, so they are named before the swap
          // reads them.
          const argumentLink = getMetaLink(resultCell, "argument");
          if (
            argumentLink === undefined ||
            !this.#swapReadsAbsent(
              this.#resolveToPattern(live),
              argumentLink,
              resultCell,
            )
          ) {
            swapToPattern(live, newRef);
            return;
          }
          const named = this.#prepareCellsForRunningPattern(
            resultCell,
            live,
            undefined,
            {
              isCurrent: () =>
                active && startLifecycleEpoch === this.#lifecycleEpoch &&
                currentPatternKey === newKey,
              allowReadOnly: true,
            },
          )
            .then(() => {
              // A pointer that moved again while the sync was in flight
              // has its own swap on the way; this one is stale.
              if (
                !active || startLifecycleEpoch !== this.#lifecycleEpoch ||
                currentPatternKey !== newKey
              ) {
                return;
              }
              swapToPattern(live, newRef);
            })
            .catch((err) => {
              logger.error(
                "pattern-swap-name-error",
                `Naming swapped-in pattern ${newRef.identity}#${newRef.symbol} failed`,
                err,
              );
            });
          followingPointer(named);
          this.#trackWatcherPatternLoad(pieceKey, follows, named);
          return;
        }
        // Async load for a pattern change after initial start. Errors are
        // logged here since there's no caller to propagate to. The whole
        // chain (load attempt + any pointer roll-forward it decides on) is
        // tracked so dispose() — and deterministic tests — can settle it
        // without wall-clock waits (the runner suite runs under a frozen
        // clock).
        const watcherLoad = this.#runtime.patternManager
          .loadPatternByIdentity(
            newRef.identity,
            newRef.symbol,
            resultCell.space,
          )
          .then((loaded) => {
            if (
              !active ||
              startLifecycleEpoch !== this.#lifecycleEpoch ||
              currentPatternKey !== newKey
            ) return;
            if (!loaded) {
              if (
                PatternManager.isKeylessPatternIdentity(newRef.identity)
              ) {
                // A `keyless:` pointer READ from durable state is a legacy
                // orphan (nothing mints one into a store): unloadable by
                // construction for every session but its minter, and expected
                // in aged spaces. Tolerated as the orphan it is — a debug
                // record, not an error — and healed below when a producer
                // identity is available to converge to.
                logger.debug("legacy-keyless-pattern-pointer", () => [
                  `durable patternIdentity carries a session-synthetic`,
                  `identity ${newRef.identity}#${newRef.symbol} (pre-guard`,
                  "legacy state); no session can load it",
                ]);
              } else {
                logger.error(
                  "pattern-load-error",
                  `Failed to load pattern ${newRef.identity}#${newRef.symbol}`,
                );
              }
              // An undefined result is a DEFINITIVE verdict — the load synced
              // and found the identity's docs absent or uncompilable — while a
              // pattern is still running here. Left alone, the durable pointer
              // keeps naming an identity no session can load: every boot
              // re-logs this error and any start-by-identity of this piece is
              // dead (the stranded blank-section state). Roll the pointer back
              // to the RUNNING pattern's identity, durably, with a
              // superseded-check so a legitimate concurrent repoint wins.
              // Thrown load errors (which may be transient) never trigger this.
              // One verdict is NOT definitive and must never trigger it: with
              // CFC enforcement disabled, loadPatternByIdentity returns
              // undefined for anything outside the in-memory index (probe
              // unsupported, not artifact dead).
              //
              // The ref written back must be durable-legal: a session-synthetic
              // keyless ref never is (a fresh runtime is guaranteed unable to
              // load it). When the RUNNING ref is keyless or absent, converge
              // to the running VALUE's module-addressed PRODUCER instead — the
              // first real entry ref up its derivation chain (walking as many
              // steps as recorded). A from-scratch runtime-built value has no
              // such link; the piece then keeps running on its session value
              // and the pointer is left alone (the tolerated orphan), because
              // there is nothing durable-legal to write.
              const revertTarget = runningRef !== undefined &&
                  !PatternManager.isKeylessPatternIdentity(
                    runningRef.identity,
                  )
                ? runningRef
                : runningPattern !== undefined
                ? resolveProducerEntryRef(runningPattern)
                : undefined;
              if (
                this.#runtime.cfcEnforcementMode !== "disabled" &&
                revertTarget === undefined &&
                runningPattern !== undefined
              ) {
                logger.debug("keyless-running-no-producer", () => [
                  "unloadable durable pointer over a running keyless",
                  "pattern with no module-addressed producer link;",
                  "nothing durable-legal to converge to — leaving the",
                  "pointer as written",
                ]);
              }
              // A piece whose history records an update from `running` to
              // the pointer is stopped here instead of rolled back. The
              // check runs twice: before the rollback opens a transaction,
              // and again through that transaction, so an update recorded
              // between the two is honored too.
              const standDown = (
                running: { identity: string; symbol: string },
              ) => {
                logger.warn("pattern-pointer-ahead-of-runtime", () => [
                  `durable patternIdentity ${newRef.identity}#${newRef.symbol}`,
                  "is a recorded update from the running pattern",
                  `${running.identity}#${running.symbol}, and this runtime`,
                  "cannot load it; stopping the piece here rather than",
                  "rolling the update back",
                ]);
                this.stop(resultCell);
              };
              if (
                this.#runtime.cfcEnforcementMode !== "disabled" &&
                revertTarget !== undefined &&
                patternIdentityKey(revertTarget) !== newKey &&
                pieceSourceMovedPast(resultCell, revertTarget, newRef)
              ) {
                // The piece's own history records a move from the pattern
                // running here to the one this runtime cannot load: a newer
                // runtime adopted a release this one cannot compile. The
                // pointer is ahead of this runtime, not dead. Writing the
                // running identity back would undo the adoption, and every
                // start of the newer runtime would adopt again. Stopping the
                // piece here writes nothing, leaves the adoption standing for
                // every runtime that can load it, and keeps this runtime from
                // writing the piece's documents under a version they have
                // moved past.
                standDown(revertTarget);
                return;
              }
              if (
                this.#runtime.cfcEnforcementMode !== "disabled" &&
                revertTarget !== undefined &&
                patternIdentityKey(revertTarget) !== newKey
              ) {
                const revertRef = revertTarget;
                let recordedUpdateAtCommit = false;
                const rollForward = this.#runtime.editWithRetry((tx) => {
                  recordedUpdateAtCommit = false;
                  // Async pointer repair from the meta watcher's load
                  // promise — no scheduler run stamps it; bookkeeping
                  // per serving-loop.md §3d.
                  this.#runtime.stampServerRun(tx, {
                    actionId:
                      `pattern-pointer-rollforward/${resultCell.sourceURI}`,
                    kind: "bookkeeping",
                  });
                  const cur = asPatternIdentityRef(
                    resultCell.withTx(tx).getMetaRaw("patternIdentity", {
                      meta: ignoreReadForScheduling,
                    }),
                  );
                  if (!cur || patternIdentityKey(cur) !== newKey) {
                    return false;
                  }
                  if (
                    pieceSourceMovedPast(
                      resultCell.withTx(tx),
                      revertRef,
                      newRef,
                    )
                  ) {
                    recordedUpdateAtCommit = true;
                    return false;
                  }
                  resultCell.withTx(tx).setMetaRaw("patternIdentity", {
                    identity: revertRef.identity,
                    symbol: revertRef.symbol,
                  }, rawMetaWriteAuthorization);
                  return true;
                }).then((result) => {
                  if (recordedUpdateAtCommit) {
                    if (
                      active && startLifecycleEpoch === this.#lifecycleEpoch &&
                      currentPatternKey === newKey
                    ) {
                      standDown(revertRef);
                    }
                    return;
                  }
                  // The watcher sees the pointer this writes as a move like
                  // any other, and follows it back to `revertRef`.
                  if (result.ok) {
                    logger.warn(
                      "unloadable-pointer-rolled-forward",
                      () => [
                        "durable patternIdentity named an unloadable",
                        `identity (${newRef.identity}#${newRef.symbol});`,
                        revertRef === runningRef
                          ? "rolled back to the running pattern"
                          : "converged to the running pattern's producer",
                        `${revertRef.identity}#${revertRef.symbol}`,
                      ],
                    );
                  }
                }).catch((error) => {
                  logger.warn(
                    "unloadable-pointer-roll-forward-failed",
                    () => [
                      "could not roll the unloadable pointer back to the",
                      "running pattern",
                      error,
                    ],
                  );
                });
                // Track so dispose() can settle it before storage teardown.
                this.#pendingPointerCommits.add(rollForward);
                rollForward.finally(() =>
                  this.#pendingPointerCommits.delete(rollForward)
                );
              }
              return;
            }
            logger.info("pattern changed", {
              to: { ref: newRef, pattern: loaded },
            });
            // Loaded from the store, so what it reads may be absent here
            // too; named before the swap as on the live path.
            return this.#prepareCellsForRunningPattern(
              resultCell,
              loaded,
              undefined,
              {
                isCurrent: () =>
                  active && startLifecycleEpoch === this.#lifecycleEpoch &&
                  currentPatternKey === newKey,
                allowReadOnly: true,
              },
            ).then(
              () => {
                if (
                  !active || startLifecycleEpoch !== this.#lifecycleEpoch ||
                  currentPatternKey !== newKey
                ) {
                  return;
                }
                swapToPattern(loaded, newRef);
              },
            );
          })
          .catch((err) => {
            if (!active || startLifecycleEpoch !== this.#lifecycleEpoch) {
              return;
            }
            logger.error(
              "pattern-load-error",
              `Failed to load pattern ${newRef.identity}#${newRef.symbol}`,
              err,
            );
          });
        followingPointer(watcherLoad);
        this.#trackWatcherPatternLoad(pieceKey, follows, watcherLoad);
      };
      // The watcher compares the pointer it reads with the pattern the piece
      // runs, and a difference is a move to follow. That holds once the
      // start's own pointer write is in the store, but not before: a start
      // runs inside a transaction its caller commits later, and the
      // watcher's first run, which is part of the start, reads the store
      // while that transaction is still open. Until it commits, the store
      // names the pattern the start replaces, and following that would set
      // the old pattern up again over what the start just wrote, then the
      // new one once the write lands. So while the start's transaction is
      // open, the pointer the first run reads is passed over; any other
      // value is followed, and once the transaction commits every value is,
      // a return to the replaced pattern included. The value passed over is
      // the one the watcher reads, under whatever identity it reads with,
      // rather than one read apart from it. A start whose transaction
      // aborts leaves that pointer in place without moving it, so the
      // watcher follows it then.
      const observePointer = (newValue: FabricValue): void => {
        if (!active || startLifecycleEpoch !== this.#lifecycleEpoch) return;
        const newRef = asPatternIdentityRef(newValue);
        if (!newRef) return;
        const newKey = patternIdentityKey(newRef);
        if (laggingPointer !== undefined) {
          if (laggingPointer.startTx.status().status === "ready") {
            laggingPointer.key ??= newKey;
            if (newKey === laggingPointer.key) return;
          }
          laggingPointer = undefined;
        }
        if (newKey === currentPatternKey) return; // No change
        currentPatternKey = newKey;

        // A source update that moves the pointer grants the new pattern the
        // writer authority of the one before it, and registers the grant
        // only in the runtime that performed it. Without it, the new
        // pattern's writes to fields bound to the old one are refused, so
        // a runtime that does not hold it reads it before swapping.
        const owed = this.#readInheritedAuthority(resultCell, newRef);
        if (owed === undefined) {
          followPointer(newRef, newKey);
          return;
        }
        const followed = owed.then(() => {
          if (
            !active || startLifecycleEpoch !== this.#lifecycleEpoch ||
            currentPatternKey !== newKey
          ) {
            return;
          }
          followPointer(newRef, newKey);
        });
        followingPointer(followed);
        this.#trackWatcherPatternLoad(pieceKey, follows, followed);
      };
      addCancel(resultCell.sinkMeta("patternIdentity", observePointer));
      // The record is passed in rather than kept in a variable of this scope:
      // the closures of one scope share what it holds, and the session swap
      // handler among them lives as long as the piece, which would keep the
      // start's transaction, and all it touched, with it.
      ((lagging) => {
        lagging?.startTx.addCommitCallback((_committed, outcome) => {
          if (laggingPointer !== lagging) return;
          laggingPointer = undefined;
          if (!outcome.error) return;
          const read = this.#runtime.readTx();
          try {
            observePointer(
              resultCell.withTx(read).getMetaRaw("patternIdentity"),
            );
          } finally {
            read.clearReadOnly?.();
            read.abort("stored pattern pointer read complete");
          }
        });
      })(laggingPointer);
    };

    // Initial instantiation with a cold-start setup repair for pieces mounted
    // WITHOUT a setup phase. A nested/embedded piece — a profile mounted via a
    // `#wish`, say — is instantiated by the runtime's start walk, and no
    // pattern watcher is armed yet to self-heal (setupPatternWatcher runs only
    // AFTER a successful instantiate). Such a piece's stored doc can have been
    // set up by one version of its pattern and then pointed at another with no
    // setup for it: the internal cells the new version's setup would have
    // materialized — a handler's stream among them — have no manifest entry
    // and no result projection reaching them, and nothing about the stored
    // doc changes on its own. A fresh run() would materialize them, and this
    // repair does the same for every piece, whatever starts it: a space's root
    // is repaired as a nested piece is, a profile that is its space's root
    // among them.
    //
    // The trigger is that stored state and nothing else: the stored setup
    // disagrees with the pattern as this runtime builds it (`#startOwes`) —
    // a manifest missing one of the pattern's derived internal cells, a
    // manifest naming a cell the build no longer has, or a stamped record
    // describing another build. The setup-completion marker does not decide
    // it. The marker names an identity, and one identity's source builds
    // differently under different compilers, so a marker that matches can
    // stand over a projection whose links name the cells of another build.
    // A disagreement re-staging cannot put right, a cell holding state that
    // a record says another build numbered differently, is refused where the
    // instantiation is (`instantiatePattern`): the piece runs no node and the
    // start writes nothing, so the stored setup and its record stay as
    // evidence. One with no record of this version is a hold: nothing says
    // which cells moved, and the piece runs over its stored setup. A
    // keyless piece is not repaired here: its identity never reaches durable
    // state, and the precondition below re-reads a durable identity it never
    // had. The repair moves no durable identity pointer; it replays the
    // pattern the pointer already names
    // (samePattern=true: materializes the missing internal cells but leaves
    // the existing argument — the piece's data — untouched; no roll-forward,
    // no user-data rewrite). It stages into the instantiation's own
    // transaction (`setupRepair`), so the setup and the graph that reads it
    // commit together, and a refused commit takes the instantiation's one
    // retry, which stages the repair again. Fail-closed: a repair that cannot
    // proceed throws and leaves the piece exactly as it was. Only the plain
    // start path is repaired — a caller-supplied `useTx` is a setup/run
    // transaction that is already materializing state, so it is skipped
    // rather than reasoned about.
    const instantiateInitialPattern = (
      pattern: Pattern,
      ref: { identity: string; symbol: string } | undefined,
      useTx?: IExtendedStorageTransaction,
    ) => {
      const judged = useTx === undefined && ref !== undefined &&
        !PatternManager.isKeylessPatternIdentity(ref.identity);
      if (judged) judgedStart = { pattern, ref };
      const owed = judged
        ? this.#startOwes(resultCell, pattern, ref)
        : undefined;
      // A hold a record decided is refused where the instantiation is
      // (`instantiatePattern`), on its first commit and on any retry. One
      // with no record of this version says nothing about which cells moved,
      // and the piece runs over its stored setup as it stands.
      if (owed?.owed === "hold" && !owed.recorded && ref !== undefined) {
        logger.warn("piece-start-repair-held", () => [
          `piece ${resultCell.sourceURI} was set up by another build of ` +
          `${ref.identity}#${ref.symbol}, and its stored setup is left as ` +
          "it is, since re-staging would read a cell holding state as " +
          `another cell's: ${describeHold(owed.moved, owed.ambiguous)}`,
        ]);
      }
      if (owed?.owed === "repair" && ref !== undefined) {
        setupRepair = {
          pattern,
          ref,
          stage: (repairTx) => {
            // The repair's setup begins with this stage, before its own reads.
            const setupBegan = nextJournalPosition(repairTx);
            // A retry re-stages what a refused commit rolled back; once a
            // commit has landed the stored setup agrees with the pattern and
            // there is nothing left to stage.
            if (
              this.#startOwes(resultCell.withTx(repairTx), pattern, ref)
                .owed !== "repair"
            ) {
              return;
            }
            // Precondition: the pinned identity must still equal `ref`. A
            // concurrent updater or boot may have moved it; re-running the
            // stale pinned pattern's setup would roll that newer identity
            // back. The read is through the instantiation's transaction, so
            // it also participates in commit conflict detection (mirrors the
            // controller repair's expectedPatternIdentity).
            const currentRef = getPatternIdentityRef(
              resultCell.withTx(repairTx),
            );
            if (
              currentRef === undefined ||
              currentRef.identity !== ref.identity ||
              currentRef.symbol !== ref.symbol
            ) {
              throw new Error(
                `Piece \`${resultCell.sourceURI}\` moved to another pattern ` +
                  "while its setup was being repaired",
              );
            }
            this.#applySetupState(
              repairTx,
              pattern,
              ref,
              // No re-stage, even though this doc's setup state was staged by
              // another version: the precondition just re-read the pinned
              // identity, so this is the SAME pattern repairing its own
              // internal cells, not an update. Re-pointing the argument here
              // would rewrite user data on a narrow instantiation repair.
              {
                sameStoredSetup: true,
                restageStoredArgument: false,
                // Inert here — `#applySetupState` reads only the two fields
                // above — but stated rather than defaulted, because this
                // repair deliberately leaves the piece's ARGUMENT alone even
                // though its precondition proves the pattern is the same one.
                storedSetupMatches: false,
                // The argument was staged by another version and is not
                // re-validated here, so the marker keeps saying so: the next
                // setup for this identity still re-stages and validates it.
                // The repair does not come back for that, because the
                // stored setup it writes now agrees with the build, the
                // manifest and the build digest both.
                leaveCompletionMarker: true,
              },
              undefined,
              resultCell,
              setupBegan,
            );
          },
        };
      }
      const settlement = instantiatePattern(pattern, useTx);
      if (settlement !== undefined) onInitialCommit?.(settlement);
    };

    const resultCellForRead = tx ? resultCell.withTx(tx) : resultCell;
    // Durable pointer first; a keyless piece set up by this session has only
    // the session-side entry (the never-durable contract).
    const initialRef = getPatternIdentityRef(resultCellForRead) ??
      this.#sessionPatternPointer(resultCellForRead);
    // Determine initial pattern
    currentPatternKey = initialRef ? patternIdentityKey(initialRef) : KEYLESS;
    instantiatedPatternKey = currentPatternKey;
    // Only for a start that arms the watcher, which is what reads the
    // pointer, and only while that transaction is open: once it has
    // settled, the store holds what it wrote, or what it left in place,
    // and there is no lag. The watcher clears the pointer when the
    // transaction settles; a start without one would keep it, and the
    // transaction with it, for as long as the piece runs.
    if (
      tx !== undefined && !doNotUpdateOnPatternChange &&
      this.#writesDocumentOf(tx, resultCell) && isOpenTransaction(tx)
    ) {
      laggingPointer = { startTx: tx };
    }
    try {
      instantiateInitialPattern(givenPattern, initialRef, tx);
      // Real artifact refs only: setup mints and INDEXES a `keyless:`
      // session pointer for hand-built patterns, so getArtifactEntryRef
      // returns it — filter synthetics explicitly, or the roll-forward
      // would write a pointer no fresh runtime can load. The VALUE is kept
      // regardless: the roll-forward's keyless arm converges through its
      // derivation chain to a module-addressed producer when one exists.
      const givenRef = this.#runtime.patternManager.getArtifactEntryRef(
        givenPattern,
      );
      runningRef = givenRef !== undefined &&
          !PatternManager.isKeylessPatternIdentity(givenRef.identity)
        ? givenRef
        : undefined;
      runningPattern = givenPattern;
    } catch (error) {
      // Without cleanup the piece stays registered in `this.#cancels`, so
      // every later start() reports "already running" for a piece that has
      // no nodes or event handlers — events sent to it are then dropped,
      // and a piece whose start was refused is never judged again.
      //
      // Cleanup runs every registered cancel, any of which may itself throw.
      // Letting that escape would REPLACE the error being handled, so what
      // surfaced would describe the cleanup rather than the failure that
      // caused it — and a cancel running against half-initialized state
      // fails in ways that look nothing like the original. Report it and
      // rethrow what actually went wrong.
      if (
        error instanceof PieceStateMovedError &&
        error.piece !== resultCell.sourceURI
      ) {
        // A child the piece sets up was refused, and has been logged as
        // such; this names the piece whose start it stopped.
        logger.warn("piece-start-refused", () => [
          `piece ${resultCell.sourceURI} is not started: the setup of its ` +
          `child ${error.piece} was refused`,
        ]);
      }
      try {
        cleanup();
      } catch (cleanupError) {
        logger.warn(
          "start",
          "Cleanup failed while handling a start error; reporting the " +
            "start error, which is the one that matters.",
          cleanupError,
        );
      }
      throw error;
    }
    if (!doNotUpdateOnPatternChange) {
      setupPatternWatcher();
    }
    return cancel;
  }

  /**
   * Subscribes the action that initializes the session-scoped inputs of the
   * piece whose result is `resultCell`, running `pattern`, in each run
   * `selection` admits: it reads the piece's argument through `bindings`, and
   * writes to `declaredTargets` and the targets each run resolves. The
   * cancels it hands `addNodeCancel` unsubscribe it.
   *
   * The action and its cancels are made here rather than in `#startCore`, so
   * that none of the start's transactions is reachable from them: V8 gives
   * all the closures of one function one context, so a closure that lives as
   * long as the piece runs, made in the start's instantiation, would keep
   * each variable any closure there captured, its transaction among them.
   */
  #subscribeScopedInputInitializer(
    resultCell: Cell<any>,
    pattern: Pattern,
    selection: ImplementationSelection | undefined,
    bindings: NormalizedFullLink[],
    declaredTargets: NormalizedFullLink[],
    schedulerRehydration: SchedulerRehydrationSubscriptionOptions,
    addNodeCancel: AddCancel,
  ): void {
    const initialize: Action = async (runTx) => {
      if (selection && !selection.matches(runTx)) return;
      const argument = getMetaLink(resultCell.withTx(runTx), "argument");
      if (argument) {
        const targets = scopedArgumentInitializationTargets(
          this.#runtime,
          runTx,
          argument,
          pattern.argumentSchema,
        );
        Object.assign(initialize, {
          materializerWriteEnvelopes: dedupeNormalizedLinks([
            ...declaredTargets,
            ...targets,
          ]),
        });
        // Initialization needs the actor's whole user document: diffing a
        // partially delivered row can remove unseen sibling fields.
        await Promise.all(
          targets.map((target) =>
            syncCellForIdentity(
              this.#runtime.getCellFromLink({
                ...target,
                path: [],
                schema: false,
              }),
              runTx.tx.scopeKeyIdentity,
            )
          ),
        );
        initializeScopedArgumentSlots(
          this.#runtime,
          runTx,
          argument,
          pattern.argumentSchema,
        );
      }
    };
    Object.assign(initialize, {
      implementationHash: "cf:runner/scoped-input-initialization",
      schedulerInstanceKey: programActionInstanceKey(
        schedulerActionInstanceKey({
          process: resultCell.getAsNormalizedFullLink(),
          reads: bindings,
          writes: bindings,
        }),
        selection,
      ),
      reads: bindings,
      writes: [],
      materializerWriteEnvelopes: declaredTargets,
      pattern,
    });
    selection?.actions.add(initialize);
    addNodeCancel(() => selection?.actions.delete(initialize));
    addNodeCancel(this.#runtime.scheduler.subscribe(
      initialize,
      schedulerRehydration,
    ));
  }

  /** Installs resident JavaScript graph bindings without setup or output writes. */
  async startViewPiece(
    resultCell: Cell<unknown>,
    expectedIdentity: string,
    current: () => boolean,
  ): Promise<ViewPieceRegistration | undefined> {
    if (!current()) return undefined;
    const key = this.#getDocKey(resultCell);
    if (this.#cancels.has(key)) return undefined;
    const read = this.#runtime.readTx();
    restrictToLocalReads(read.tx);
    let ref: ReturnType<typeof getPatternIdentityRef>;
    try {
      ref = getPatternIdentityRef(resultCell.withTx(read));
    } catch (error) {
      if (validateLocalReadBasis(read) === undefined) throw error;
      return undefined;
    } finally {
      read.clearReadOnly?.();
      read.abort("stored graph identity read complete");
    }
    if (ref === undefined || patternIdentityKey(ref) !== expectedIdentity) {
      return undefined;
    }
    const manager = this.#runtime.patternManager;
    const loaded = manager.artifactFromIdentitySyncInSpace(
      ref.identity,
      ref.symbol,
      resultCell.space,
    ) ??
      await manager.loadPatternByIdentity(
        ref.identity,
        ref.symbol,
        resultCell.space,
      );
    if (!current() || loaded === undefined || this.#cancels.has(key)) {
      return undefined;
    }
    const pattern = this.#resolveToPattern(loaded as Pattern);
    const pending = new Set(pattern.nodes.keys());
    const [cancelNodes, addCancel] = useCancelGroup();
    let active = true;
    const cancel = (() => {
      if (!active) return;
      active = false;
      cancelNodes();
      pending.clear();
      if (this.#cancels.get(key) === cancel) this.#cancels.delete(key);
      this.#allCancels.delete(cancel);
    }) as ViewPieceRegistration;
    cancel.graphIsInstalled = () => active && pending.size === 0;
    this.#cancels.set(key, cancel);
    this.#allCancels.add(cancel);
    const resume = () => {
      if (!active) return false;
      if (pending.size === 0) return true;
      const identityRead = this.#runtime.readTx();
      restrictToLocalReads(identityRead.tx);
      try {
        const stored = getPatternIdentityRef(resultCell.withTx(identityRead));
        if (
          stored === undefined ||
          patternIdentityKey(stored) !== expectedIdentity
        ) {
          cancel();
          return false;
        }
      } catch (error) {
        if (validateLocalReadBasis(identityRead) === undefined) {
          throw error;
        }
        return true;
      } finally {
        identityRead.clearReadOnly?.();
        identityRead.abort("stored graph resume identity read complete");
      }
      for (const index of pending) {
        const node = pattern.nodes[index];
        let module = node.module;
        if (isModule(module) && module.type === "ref") {
          module = this.#runtime.moduleRegistry.getModule(
            module.implementation as string,
            module.defaultScope,
          );
        }
        // Raw outputs and child graph roots are supplied by the server view plan.
        if (!isModule(module) || module.type !== "javascript") {
          pending.delete(index);
          continue;
        }
        const tx = this.#runtime.readTx();
        restrictToLocalReads(tx.tx);
        const [cancelAttempt, addAttemptCancel] = useCancelGroup();
        try {
          this.#instantiateNode(
            tx,
            node,
            resultCell.withTx(tx),
            addAttemptCancel,
            pattern,
            {
              ...this.#schedulerRehydrationOptions(resultCell),
              viewNodeId: viewNodeId(
                resultCell.getAsNormalizedFullLink(),
                index,
              ),
              viewLocalOnly: true,
              adoptViewIdentity: expectedIdentity,
            },
          );
          const unavailable = validateLocalReadBasis(tx);
          if (unavailable !== undefined) throw unavailable;
          addCancel(cancelAttempt);
          pending.delete(index);
        } catch (error) {
          cancelAttempt();
          if (validateLocalReadBasis(tx) === undefined) {
            throw error;
          }
        } finally {
          tx.clearReadOnly?.();
          tx.abort("stored graph binding read complete");
        }
      }
      return true;
    };
    cancel.resume = () => {
      try {
        return resume();
      } catch (error) {
        cancel();
        throw error;
      }
    };
    if (!cancel.resume()) return undefined;
    if (!current()) {
      cancel();
      return undefined;
    }
    return cancel;
  }

  /**
   * Internal start implementation with cascade of checks.
   * Each check: if it fails and needs async work, return a promise that
   * resolves the missing piece and retries.
   */
  #doStart<T = any>(
    resultCell: Cell<T>,
    seenDocs: Set<string>,
    attempt: StartAttempt,
  ): Promise<boolean> {
    if (
      this.#runtime.viewScopedReplicationRequested &&
      this.#runtime.viewReplication.active(resultCell.space)
    ) {
      attempt.targetKey = this.#getDocKey(resultCell);
      return Promise.resolve(this.#cancels.has(attempt.targetKey));
    }
    if (!this.#isStartAttemptCurrent(attempt)) {
      return Promise.resolve(false);
    }
    // `synced === true` means this cell was rehydrated from storage rather than
    // assembled purely from writes in the current runtime, so start() may need
    // to await dependency sync before process startup.
    const wasSyncedAtEntry =
      (resultCell as Cell<any> & { synced?: boolean }).synced === true;

    // Step 1: For subpath cells, resolve to root cell
    const link = resultCell.getAsNormalizedFullLink();
    const rootCell = link.path.length > 0
      ? this.#runtime.getCellFromLink({ ...link, path: [] })
      : resultCell;

    const key = this.#getDocKey(rootCell);
    attempt.targetKey = key;
    attempt.targetLink = { ...link, path: [] };
    // Step 2: Already started? Return success
    if (this.#cancels.has(key)) return Promise.resolve(true);

    // Step 3: Not synced yet? Sync and retry
    // Once getRaw() has a value, all properties including source are synced.
    if (rootCell.getRaw() === undefined) {
      const rootSyncStart = performance.now();
      return rootCell.sync().then(() => {
        if (!this.#isStartAttemptCurrent(attempt)) return false;
        logger.timeDetailed(
          () => rootCell.getAsNormalizedFullLink().id,
          rootSyncStart,
          "start",
          "rootCellSync",
        );
        if (rootCell.getRaw() === undefined) {
          // A space whose session failed reads as empty too, since a sync
          // resolves either way; say why, by the rule `Cell.pull()` uses. A
          // refused space stays an empty read, as its loads are.
          const sessionError = this.#runtime.storageManager
            .spaceSessionError?.(rootCell.space);
          return Promise.reject(
            sessionError !== undefined &&
              sessionError.name !== "AuthorizationError"
              ? sessionError
              : new Error("No data at cell"),
          );
        } else {
          return this.#doStart(rootCell, seenDocs, attempt);
        }
      });
    }

    // Step 4: Check whether the pattern is available, otherwise load it. A
    // keyless piece carries no durable pointer (never-durable contract); its
    // pointer, when this session set it up, is the session-side entry.
    const setupKey = this.#getSetupKey(rootCell);
    const identityRef = getPatternIdentityRef(rootCell) ??
      this.#sessionPatternPointer(rootCell);
    if (!identityRef) {
      // We may have a slug instead of a resultCell, so try the link.
      const maybeLink = parseLink(rootCell.getRaw(), rootCell);
      if (maybeLink) {
        const nextCell = this.#runtime.getCellFromLink(maybeLink);
        const nextStartKey = this.#getDocKey(nextCell);
        if (seenDocs.has(nextStartKey)) {
          return Promise.reject(new Error("Circular link detected"));
        }
        seenDocs.add(nextStartKey);
        // A slug/link only locates the piece; once resolved, stopping the
        // target doc must invalidate any asynchronous work that follows.
        // Track that doc and capture its current generation before entering
        // the target's start cascade.
        this.#trackStartAttempt(attempt, nextStartKey);
        return this.#doStart(nextCell, seenDocs, attempt);
      }

      return Promise.reject(
        new Error(`Cannot start: no pattern identity`),
      );
    }
    const currentPatternKey = patternIdentityKey(identityRef);
    const preparedPatternKey = this.#locallyPreparedResults.get(setupKey);
    const stoppedPatternKey = this.#locallyStoppedResults.get(setupKey);
    const wasPreparedLocally = preparedPatternKey === currentPatternKey;
    const wasStoppedLocally = stoppedPatternKey === currentPatternKey;
    if (preparedPatternKey !== undefined && !wasPreparedLocally) {
      this.#locallyPreparedResults.delete(setupKey);
    }
    if (stoppedPatternKey !== undefined && !wasStoppedLocally) {
      this.#locallyStoppedResults.delete(setupKey);
    }
    const owed = attempt.authorityReadFor?.has(currentPatternKey)
      ? undefined
      : this.#readInheritedAuthority(rootCell, identityRef);
    if (owed !== undefined) {
      (attempt.authorityReadFor ??= new Set()).add(currentPatternKey);
      return owed.then(() => {
        if (!this.#isStartAttemptCurrent(attempt)) return false;
        // The piece may have started, or its pointer moved, while the read
        // was in flight, so the walk runs again from the top.
        return this.#doStart(rootCell, seenDocs, attempt);
      });
    }
    return this.#startAvailablePattern(
      rootCell,
      identityRef,
      wasSyncedAtEntry,
      wasPreparedLocally,
      wasStoppedLocally,
      seenDocs,
      attempt,
    );
  }

  /**
   * The read that gives this runtime the writer authority a piece's pattern
   * `identityRef` inherited from the patterns the piece ran before it, when
   * the runtime does not already hold all of it (see
   * `PatternManager.readInheritedAuthority()`).
   *
   * A source update, the only grantor, records the pattern it moves a piece
   * to as the latest revision of the piece's source history. So a read is
   * owed only when that revision names `identityRef`, and the predecessors
   * are the other patterns the history names, any of which may still own a
   * field of the piece. A pointer that moved without a revision, or a
   * history naming no other pattern, owes none.
   */
  #readInheritedAuthority(
    rootCell: Cell<unknown>,
    identityRef: { identity: string; symbol: string },
  ): Promise<void> | undefined {
    let revisions: PieceSourceRevision[];
    try {
      revisions = getPieceSourceRevisions(rootCell);
    } catch {
      // An invalid history names no predecessor. Setup, which requires a
      // valid one, reports it.
      return undefined;
    }
    if (revisions.at(-1)?.pattern.identity !== identityRef.identity) {
      return undefined;
    }
    return this.#runtime.patternManager.readInheritedAuthority(
      rootCell.space,
      identityRef.identity,
      revisions.map((revision) => revision.pattern.identity),
      getPieceSourceDelegations(rootCell, identityRef.identity),
    );
  }

  #startAvailablePattern<T = any>(
    rootCell: Cell<T>,
    identityRef: { identity: string; symbol: string },
    wasSyncedAtEntry: boolean,
    wasPreparedLocally: boolean,
    wasStoppedLocally: boolean,
    seenDocs: Set<string>,
    attempt: StartAttempt,
  ): Promise<boolean> {
    const pm = this.#runtime.patternManager;
    const pattern = pm.artifactFromIdentitySyncInSpace(
      identityRef.identity,
      identityRef.symbol,
      rootCell.space,
    ) as Pattern | undefined;
    if (
      !pattern &&
      PatternManager.isKeylessPatternIdentity(identityRef.identity)
    ) {
      // A durable `keyless:` pointer is legacy state (nothing mints one into a
      // store), and session-only by construction: with the in-memory index
      // missed there is no closure anywhere to load. Tolerate the orphan —
      // record it and report the piece as not started, rather than failing the
      // caller's whole start walk over state no session can ever serve.
      logger.debug("legacy-keyless-pattern-pointer", () => [
        `piece ${rootCell.getAsNormalizedFullLink().id} carries a`,
        `session-synthetic patternIdentity ${identityRef.identity}#` +
        `${identityRef.symbol} (pre-guard legacy state); not startable`,
      ]);
      return Promise.resolve(false);
    }
    if (!pattern) {
      // Load by content identity: in-memory live module → compiled closure →
      // cold recompile from the verified source-doc closure (a version bump).
      // No patternId, no meta cell — the source docs are the single durable
      // source. A piece carrying only a legacy `pattern` link is unrecoverable
      // (the sanctioned data-wipe outcome).
      const loadStart = performance.now();
      return pm
        .loadPatternByIdentity(
          identityRef.identity,
          identityRef.symbol,
          rootCell.space,
        )
        .then((loaded) => {
          if (!this.#isStartAttemptCurrent(attempt)) return false;
          // Resume-boot decomposition: source-doc fetch + module load/eval for
          // a pattern this runtime has never instantiated.
          logger.timeDetailed(
            () => `${identityRef.identity}#${identityRef.symbol}`,
            loadStart,
            "start",
            "loadPatternByIdentity",
          );
          if (loaded) {
            return this.#doStart(rootCell, seenDocs, attempt);
          } else {
            return Promise.reject(
              new Error(
                `Could not load pattern ${identityRef.identity}#${identityRef.symbol}`,
              ),
            );
          }
        });
    }

    const resolvedPattern = this.#resolveToPattern(pattern);
    // Holds the list rather than the attempt, which the registration's
    // closures would otherwise keep for as long as the piece runs.
    const instantiationCommits = attempt.instantiationCommits ??= [];
    const recordInitialCommit = (settlement: PieceInstantiationSettlement) => {
      instantiationCommits.push(settlement);
    };

    // Fast path for pieces prepared in the current runtime via setup()/run() or
    // explicitly restarted after stop(). Those writes are already present
    // locally, so start() instantiates the piece synchronously, unless it has
    // work to wait for first (`RunnerStartOptions.instantiateAfter`). The
    // dependency sync + snapshot resume below is specifically for
    // pieces resumed from storage in a fresh runtime.
    //
    // We gate on the locally-assembled signals (`wasPreparedLocally` /
    // `wasStoppedLocally`) rather than the cell's `synced` flag: a fresh-runtime
    // resume reaches here past Step 3 with `getRaw()` populated, so it is not
    // locally assembled iff neither flag is set. The `synced` flag is not
    // reliably set for a storage-loaded cell, so gating on it would drop the
    // resume path and re-run the piece from scratch (`wasSyncedAtEntry` kept for
    // diagnostics).
    void wasSyncedAtEntry;
    if (wasPreparedLocally || wasStoppedLocally) {
      const work = attempt.instantiateAfter.shift();
      if (work !== undefined) {
        // The piece may have started, its pointer may have moved, or a joining
        // start may have added work, during the wait, so the walk runs again
        // from the top.
        return work.then(() => this.#doStart(rootCell, seenDocs, attempt));
      }
      try {
        attempt.installedRegistration = this.#startCore(rootCell, {
          ...attempt.options,
          givenPattern: resolvedPattern,
          onInitialCommit: recordInitialCommit,
        });
      } catch (err) {
        return Promise.reject(err);
      }

      return Promise.resolve(true);
    }

    // Step 5: Sync the cells this running pattern depends on before wiring the
    // scheduler back up in a fresh runtime. Without this, resumed pieces can
    // observe the last persisted result but miss subsequent input updates.
    const expectedPatternKey = patternIdentityKey(identityRef);
    const patternIdentityStillCurrent = (): boolean => {
      // A keyless piece's pointer is session-side (never stamped durably),
      // so the currency re-check must read the same source the walk's step 4
      // resolved from — a durable-only read would report a keyless piece
      // "no longer current" forever and restart the resolution cascade in an
      // unbounded loop.
      const current = getPatternIdentityRef(rootCell) ??
        this.#sessionPatternPointer(rootCell);
      return current !== undefined &&
        patternIdentityKey(current) === expectedPatternKey;
    };
    return (async () => {
      await this.#prepareCellsForRunningPattern(
        rootCell,
        resolvedPattern,
        undefined,
        {
          isCurrent: () => this.#isStartAttemptCurrent(attempt),
          allowReadOnly: true,
        },
      );
      // Nothing awaits between the last check of the list and the
      // instantiation, so work a joining start adds is never left out.
      while (attempt.instantiateAfter.length > 0) {
        await attempt.instantiateAfter.shift();
      }
      if (!this.#isStartAttemptCurrent(attempt)) return false;
      // The result doc can hot-swap while the dependency pre-sync, or the wait
      // after it, is awaiting I/O. Never carry the old resolved Pattern into
      // the new identity; restart the resolution cascade against the current
      // metadata instead.
      if (!patternIdentityStillCurrent()) {
        return await this.#doStart(rootCell, seenDocs, attempt);
      }

      // Another path may have installed this piece's registration while the
      // pre-sync or the wait was awaiting I/O. start() joins same-doc calls
      // before they get here, so the remaining writers of this race are an
      // identity-change restart within this same attempt, an attempt that
      // entered through a different doc whose links resolve to this piece, and
      // a graph the awaited work started that sets this piece up as its child.
      if (this.#cancels.has(this.#getDocKey(rootCell))) {
        return true;
      }

      const startCoreStart = performance.now();
      try {
        attempt.installedRegistration = this.#startCore(rootCell, {
          ...attempt.options,
          givenPattern: resolvedPattern,
          onInitialCommit: recordInitialCommit,
          schedulerRehydration: this.#schedulerRehydrationOptions(
            rootCell,
            // Resumed from a synced state (it just awaited
            // `#syncCellsForRunningPattern()`): hold each action's initial run
            // until the space finishes syncing so we don't race the data
            // (e.g. maps reconciling an empty array, then re-running once it
            // streams in).
            true,
            attempt.options?.parentPieceRootId,
          ),
        });
      } finally {
        // Synchronous instantiation cost of the resumed piece (pattern
        // setup, node wiring), distinct from the syncs around it.
        logger.timeDetailed(
          () => rootCell.getAsNormalizedFullLink().id,
          startCoreStart,
          "start",
          "startCoreResume",
        );
      }

      return true;
    })();
  }

  /**
   * Starts the pattern behind `resultCell` inside `tx`, returning the
   * registration's cancel, or nothing when there was nothing to start.
   */
  #startWithTx<T = any>(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<T>,
    givenPattern: Pattern,
    options: RunnerRunOptions = {},
  ): Cancel | undefined {
    const key = this.#getDocKey(resultCell);
    const scoped = this.#scopedPieces.get(key);
    if (scoped !== undefined) {
      scoped.ensure(tx, givenPattern);
      return undefined;
    }
    if (this.#cancels.has(key)) {
      // A run of a piece that is running asks for it.
      this.#transientStarts.delete(key);
      return undefined;
    }

    const registration = this.#startCore(resultCell, {
      tx,
      givenPattern,
      doNotUpdateOnPatternChange: options.doNotUpdateOnPatternChange,
      awaitSyncBeforeInitialRun: options.awaitSyncBeforeInitialRun,
      parentPieceRootId: options.parentPieceRootId,
    });
    // Selection settlement owns scoped setup rollback. The shared group is
    // not an individual launch's compensation token.
    return this.#usesScopedPrograms(resultCell) ? undefined : registration;
  }

  /**
   * Commits `tx`, a commit-gated start's transaction for `resultCell`, and
   * resolves to its verdict. A committer a test supplied wraps the commit.
   */
  #commitDeferredStart(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<any>,
  ): Promise<Result<Unit, CommitError>> {
    const committer = this.#deferredStartCommitter;
    const commit: DeferredStartCommit = () => tx.commit().settled;
    return committer === undefined
      ? commit()
      : committer(tx, resultCell, commit);
  }

  /**
   * Whether `tx` is an asking transaction, one a setup in which restates a
   * wiring it finds unchanged: one it was asked in
   * (`#askingSetupTransactions`), or one carrying the reads of such a
   * transaction that has committed (`#carriedStanding`).
   */
  #isAsking(tx: IExtendedStorageTransaction): boolean {
    return this.#askingSetupTransactions.has(tx) ||
      this.#carriedStanding.get(tx)?.() === true;
  }

  /**
   * Records `tx` as one a setup was asked in (`#askingSetupTransactions`),
   * and as one the runtime started on its own where `runtimeStarted` holds
   * (`#runtimeStartedSetupTransactions`). Both are marks on the transaction,
   * not on one setup: an asking setup in a transaction a runtime-started one
   * already marked counts as runtime-started too, and leaves a stored value
   * entry it could have re-derived, which never lowers one.
   */
  #noteAskingSetupTransaction(
    tx: IExtendedStorageTransaction,
    runtimeStarted: boolean | undefined,
  ): void {
    this.#askingSetupTransactions.add(tx);
    if (runtimeStarted === true) this.#runtimeStartedSetupTransactions.add(tx);
  }

  /**
   * Takes what decided a run `from` deferred into a transaction the runner
   * makes later (`carryRunDecision()`), and returns the step that hands it to
   * that transaction, along with `from`'s standing once `from` commits: a
   * transaction carrying the reads of an asking transaction that has
   * committed, or is committing, is an asking one (`#carriedStanding`), and
   * restates a wiring it finds unchanged as that transaction would. One
   * carrying the reads of a transaction that was not asking, that is still
   * open, or that was aborted or refused by the time the setup consults it,
   * is not. A commit still in flight counts, since a running piece swaps to
   * the pattern a setup staged as soon as its writes apply here, before the
   * commit settles; a transaction that read those writes is refused with
   * them.
   */
  #runDecisionOf(
    from: IExtendedStorageTransaction,
  ): (to: IExtendedStorageTransaction) => void {
    const carry = carryRunDecision(from);
    const standing = () => {
      const { status } = from.status();
      return (status === "pending" || status === "done") &&
        this.#isAsking(from);
    };
    const runtimeStarted = this.#runtimeStartedSetupTransactions.has(from);
    return (to) => {
      carry(to);
      this.#carriedStanding.set(to, standing);
      if (runtimeStarted) this.#runtimeStartedSetupTransactions.add(to);
    };
  }

  /**
   * Helper for the pattern watcher's swap, which takes what decided the setup
   * that staged `ref` on the piece `key` names (`#runDecisions`), or nothing
   * when the latest committed setup there staged another pattern.
   */
  #takeRunDecision(
    key: `${MemorySpace}/${ScopeKey}/${URI}`,
    ref: { identity: string; symbol: string },
  ): ((to: IExtendedStorageTransaction) => void) | undefined {
    const decided = this.#runDecisions.get(key);
    this.#runDecisions.delete(key);
    return decided?.pattern === patternIdentityKey(ref)
      ? decided.carry
      : undefined;
  }

  #createDeferredStartOwnership<T>(
    resultCell: Cell<T>,
  ): DeferredCancelOwnership {
    const key = this.#getDocKey(resultCell);
    const base = useDeferredCancelOwnership((installedCancel) => {
      // A result key can be stopped and restarted while deferred startup is
      // re-entering runner code. Only stop if this attempt's exact cancel
      // registration is still current; a later replacement owns itself.
      if (this.#cancels.get(key) !== installedCancel) return;
      this.stop(resultCell);
    });
    // Ownership of a commit-gated start begins when the start is scheduled,
    // not when its callback installs it, so a stop before that commit has to
    // reach the pending start and tombstone it. The entry goes as soon as the
    // start settles either way: it installed a registration, which owns itself
    // from then on, or it was cancelled.
    const ownership: DeferredCancelOwnership = {
      cancel: () => {
        this.#unregisterPendingDeferredStart(key, ownership, "cancelled");
        base.cancel();
      },
      isCancelled: base.isCancelled,
      markInstalled: (registration) => {
        this.#unregisterPendingDeferredStart(key, ownership, "installed");
        return base.markInstalled(registration);
      },
    };
    this.#registerPendingDeferredStart(key, ownership);
    return ownership;
  }

  /**
   * Helper for the deferred-start paths, which enters `ownership` into the
   * pending index under `key` and emits the `runner.deferred-start.pending`
   * marker for it.
   */
  #registerPendingDeferredStart(
    key: `${MemorySpace}/${ScopeKey}/${URI}`,
    ownership: DeferredCancelOwnership,
  ): void {
    let pending = this.#pendingDeferredStarts.get(key);
    if (pending === undefined) {
      pending = new Set();
      this.#pendingDeferredStarts.set(key, pending);
    }
    pending.add(ownership);
    this.#runtime.telemetry.submit({
      type: "runner.deferred-start.pending",
      key,
    });
  }

  /**
   * Helper for the deferred-start paths, which removes `ownership` from the
   * pending index under `key` and emits the `runner.deferred-start.settled`
   * marker for it. Does nothing for an ownership the index does not hold, so
   * the marker pairs with the one `#registerPendingDeferredStart()` emitted.
   */
  #unregisterPendingDeferredStart(
    key: `${MemorySpace}/${ScopeKey}/${URI}`,
    ownership: DeferredCancelOwnership,
    outcome: "installed" | "cancelled",
  ): void {
    const pending = this.#pendingDeferredStarts.get(key);
    if (pending === undefined || !pending.delete(ownership)) return;
    if (pending.size === 0) this.#pendingDeferredStarts.delete(key);
    this.#runtime.telemetry.submit({
      type: "runner.deferred-start.settled",
      key,
      outcome,
    });
  }

  #cancelPendingDeferredStarts(
    key: `${MemorySpace}/${ScopeKey}/${URI}`,
  ): void {
    const pending = this.#pendingDeferredStarts.get(key);
    if (pending === undefined) return;
    // Every entry leaves the index before any of them is cancelled, so the
    // index never holds an attempt whose cancel is under way.
    const owners = [...pending];
    for (const ownership of owners) {
      this.#unregisterPendingDeferredStart(key, ownership, "cancelled");
    }
    for (const ownership of owners) ownership.cancel();
  }

  #startAfterSuccessfulCommit<T = any>(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<T>,
    givenPattern: Pattern,
    options: RunnerRunOptions = {},
    speculativeConsequence?: { eventId: string },
  ): Cancel {
    const resultLink = resultCell.getAsNormalizedFullLink();
    const startLifecycleEpoch = this.#lifecycleEpoch;
    const ownership = this.#createDeferredStartOwnership(resultCell);
    const carryDecision = this.#runDecisionOf(tx);
    tx.addCommitCallback((_committedTx, result) => {
      if (result.error) {
        // The callback that would install this start is the one running now,
        // so a failed transaction leaves nothing to reach the pending entry
        // later. Settle it here, which also drops it from the index of starts
        // pending under this result's key.
        ownership.cancel();
        return;
      }
      if (ownership.isCancelled()) return;

      const startTx = this.#runtime.edit();
      carryDecision(startTx);
      // A start deferred from a handler run initializes on that run's behalf.
      carryAttributionMarks(tx, startTx);
      // Minted inside a commit callback — by definition outside any scheduler
      // run; the deferred start's node wiring is piece machinery, stamped
      // bookkeeping per serving-loop.md §3d. A flag-ON CLIENT's
      // navigate-deferred start carries §3d's speculative-consequence stamp: it
      // is a handler CONSEQUENCE (the receipt + result wrapper of a speculative
      // echo), so it stamps event-handler-kind and the overlay diverts it —
      // committing it authored would race the SERVING side's own deferred start
      // for the create-only receipt, and a client win would suppress the served
      // navigateTo (no intent would ever be computed). §3d's bookkeeping-only
      // rule governs internal writes at the wave seal destination, which this
      // client-side start tx never reaches. The serving side and the OFF arm
      // keep bookkeeping.
      stampDeferredStart(this.#runtime, tx, startTx, {
        actionId: `piece-start/${resultLink.id}`,
        ...(speculativeConsequence !== undefined
          ? {
            kind: "event-handler" as const,
            eventId: speculativeConsequence.eventId,
          }
          : { kind: "bookkeeping" as const }),
      });
      // A deferred start minted from an EVENT-HANDLER run carries that run's
      // event context across to the start tx, so a navigateTo instantiated
      // under it can address the firing session (builtins.md §4;
      // navigate-context.ts's capture point 1).
      const navigateContext = navigateEventContextFromRunInfo(
        waveRunContextOf(tx) ?? speculationRunContextOf(tx),
      );
      if (navigateContext !== undefined) {
        setNavigateEventContext(startTx, navigateContext);
      }
      const committedResultCell = this.#runtime.getCellFromLink<T>(
        resultLink,
        undefined,
        startTx,
      );
      try {
        const installedRegistration = this.#startWithTx(
          startTx,
          committedResultCell,
          givenPattern,
          options,
        );
        if (ownership.markInstalled(installedRegistration)) {
          startTx.abort("Deferred runner start was cancelled");
          return;
        }
        this.#runtime.prepareTxForCommit(startTx);
        this.#commitDeferredStart(startTx, resultCell).then(({ error }) => {
          if (error) {
            if (
              this.#catchUpAndStartOnStaleRead(
                error,
                resultCell,
                "start",
                startLifecycleEpoch,
                ownership,
                installedRegistration,
              )
            ) {
              return;
            }
            ownership.cancel();
            logger.error(
              "tx-commit-error",
              "Error committing deferred start transaction",
              error,
            );
          }
        }).catch((error) => {
          ownership.cancel();
          logger.error(
            "tx-commit-error",
            "Deferred start transaction commit rejected",
            error,
          );
        });
      } catch (error) {
        startTx.abort(error);
        ownership.cancel();
        logger.error("runner-start", "Deferred start failed", error);
        throw error;
      }
    });
    return ownership.cancel;
  }

  /** Key a named execution family by its complete resolution identity. */
  #getFamilyKey(
    cell: Cell<any>,
    identity = cellScopeKeyIdentity(cell),
  ): string {
    const key = this.#getDocKey(cell);
    if (identity === undefined) return key;
    const scope = identity.sessionId !== undefined
      ? "session"
      : identity.principal !== undefined
      ? "user"
      : "space";
    return `${key}/${resolveScopeKey(scope, identity)}`;
  }

  /** Create a fresh read view for a captured execution-family identity. */
  #familyReadTx(
    identity: ScopeKeyIdentity | undefined,
  ): IExtendedStorageTransaction {
    const tx = this.#runtime.readTx();
    if (identity !== undefined) tx.tx.scopeKeyIdentity = identity;
    return tx;
  }

  /**
   * Whether `tx` writes the document `cell` addresses: its space, id and scope
   * instance, the instance resolved under `tx`'s identity as `tx` resolves
   * it.
   *
   * Every start that reaches the pattern watcher with a transaction today
   * writes the piece's own document in it, so an id-only match would decide
   * the same. The full identity is compared anyway: a transaction that wrote
   * the same id at another scope, or another actor's instance, would
   * otherwise arm the watcher's guard for a start that writes nothing of the
   * piece's, and the guard would then pass over a real move.
   */
  #writesDocumentOf(tx: IExtendedStorageTransaction, cell: Cell<any>): boolean {
    const link = cell.getAsNormalizedFullLink();
    const identity = tx.tx.scopeKeyIdentity ?? this.#runtime.scopeKeyIdentity;
    if (!canResolveScopeKey(link.scope, identity)) return false;
    const document = entityKey(link, identity);
    return [...getTransactionWriteDetails(tx, link.space)].some(
      ({ address }) =>
        address.id === link.id &&
        (address.scopeKey !== undefined ||
          canResolveScopeKey(address.scope, identity)) &&
        entityKey(address, identity) === document,
    );
  }

  /**
   * Load one family document under the identity captured before awaiting.
   * A cell declared a stream is loaded whole, as the storage manager loads
   * every such cell (`StorageManager.syncCell`).
   */
  #syncFamilyCell<T>(
    cell: Cell<T>,
    identity: ScopeKeyIdentity | undefined,
  ): Promise<Cell<T>> {
    return syncCellForIdentity(cell, identity);
  }

  /**
   * The pattern to name `resultCell` with before running it, when it is a
   * piece set up elsewhere whose execution family this replica has yet to
   * receive: its `argument` link names a document, and that document or a
   * document the run reads — one the argument links to, through the redirect
   * chains those links form, or a derived internal cell of the pattern or of
   * a sub-piece it instantiates — is absent here. A piece with no setup
   * evidence is one the run sets up itself, family included, and returns
   * nothing; a stored pattern pointer this session cannot resolve throws,
   * as setup's own resolution does. A piece this runner has named is not
   * held again once the name-sync has landed for the same pattern: whatever
   * the store lacked, it lacks, and the run reports it as it always has.
   *
   * A piece whose only absences are defaults its instances are owed
   * (`ownedCellOwesSeed`), each one the store read-through reported holding
   * nothing for, needs no name-sync, which could deliver none of them. Its
   * run is held for the seeds alone, which `seeds` names. A caller-owned
   * setup seeds them in its transaction unless `prepareScopedDefaults` asks
   * for the recorded defaults' preparation before the run resumes. A
   * piece of a family no pre-sync named, whose other absences are user- or
   * session-scoped cells the store reported holding nothing at, is held the
   * same way: their instances join `seeds`, so that outside a caller-owned
   * setup its start runs apart from the caller's transaction
   * (`#familyAbsent` says why).
   */
  #patternToNameBeforeRun(
    patternOrModule: Pattern | Module | undefined,
    argument: unknown,
    tx: IExtendedStorageTransaction,
    resultCell: Cell<any>,
    prepareScopedDefaults = false,
  ): {
    pattern: Pattern;
    entryKey: string;
    identity?: ScopeKeyIdentity;
    seeds?: readonly ResumePatternInstance[];
  } | undefined {
    resultCell = resultCell.withTx(tx);
    const identity = tx.tx.scopeKeyIdentity === undefined
      ? undefined
      : { ...tx.tx.scopeKeyIdentity };
    const key = this.#getFamilyKey(resultCell, identity);
    const setupKey = this.#getSetupKey(resultCell);
    // Setup reads these through the caller's transaction too, so they can
    // be read there: a fresh piece leaves here before anything is minted.
    const argumentLink = getMetaLink(resultCell.withTx(tx), "argument");
    if (argumentLink === undefined) return undefined;
    const resolved = this.#resolveSetupPattern(
      patternOrModule,
      getPatternIdentityRef(resultCell.withTx(tx)) ??
        this.#sessionPatternPointer(resultCell.withTx(tx)),
    );
    if (resolved === undefined) return undefined;
    const entryKey = patternIdentityKey(resolved.entryRef);
    const named = this.#namedFamilies.get(key);
    if (named !== undefined && "pending" in named) {
      return { pattern: resolved.pattern, entryKey, identity };
    }
    if (named?.landed === entryKey) {
      // A failed load or superseded manifest can leave preparation incomplete.
      // Initialize in the actual setup that accepts the requested pattern,
      // rather than caching success or retrying an obsolete declaration.
      if (named.seedInRun) this.#callerOwnedSetupTransactions.add(tx);
      if (
        named.defaultsPrepared || this.#callerOwnedSetupTransactions.has(tx)
      ) {
        return undefined;
      }
      return { pattern: resolved.pattern, entryKey, identity };
    }
    // A result this runner prepared under this pattern has its family here
    // already, however much of it the store holds; a missing entry costs a
    // probe, never a wrong verdict.
    if (
      !this.#runtime.servingPosture &&
      this.#locallyPreparedResults.get(setupKey) === entryKey
    ) return undefined;
    const seeds: ResumePatternInstance[] = [];
    if (
      this.#familyAbsent(
        resolved.pattern,
        entryKey,
        key,
        argument,
        argumentLink,
        resultCell,
        identity,
        seeds,
      )
    ) return { pattern: resolved.pattern, entryKey, identity };
    return seeds.length === 0 ||
        (!prepareScopedDefaults && this.#callerOwnedSetupTransactions.has(tx))
      ? undefined
      : { pattern: resolved.pattern, entryKey, identity, seeds };
  }

  /**
   * Whether the document `link` names is on this replica, probed through
   * `readTx`. A document is here when it holds a value, or with `record`,
   * when its record is: the `result` back-link setup writes onto it, with or
   * without a value. A stream's document never holds a value, so for a link
   * that declares a stream the record is probed either way. Any other
   * document that has its metadata and no value — a computed cell nothing
   * has computed yet — reads absent unless `record` is set.
   */
  #documentPresent(
    readTx: IExtendedStorageTransaction,
    link: NormalizedFullLink,
    record = false,
  ): boolean {
    return readTx.readOrThrow(
      {
        space: link.space,
        id: link.id,
        path: record || ContextualFlowControl.declaresStream(link.schema)
          ? []
          : ["value"],
        ...(link.scope !== undefined && { scope: link.scope }),
      },
      { meta: PRESENCE_PROBE_READ },
    ) !== undefined;
  }

  /**
   * Whether the instance `link` names, read through `readTx`, holds its
   * default: it is present and carries its owner link, which every setup or
   * seed that initializes an instance writes. An instance a session's first
   * write created before any seed reached it carries no owner link, so it is
   * still owed its initialization: the link, and the fields of an object
   * default the write left out (`#seedOwedDefaults`). Recording the link even
   * when nothing is missing is what lets a later removal of a default field
   * stand. One that carries the link was initialized, and a field missing
   * from it is one its writers removed.
   */
  #instanceHoldsDefault(
    readTx: IExtendedStorageTransaction,
    link: NormalizedFullLink,
  ): boolean {
    if (!this.#documentPresent(readTx, link)) return false;
    if (ContextualFlowControl.declaresStream(link.schema)) return true;
    return readTx.readOrThrow({
      space: link.space,
      id: link.id,
      path: ["result"],
      ...(link.scope !== undefined && { scope: link.scope }),
    }, { meta: PRESENCE_PROBE_READ }) !== undefined;
  }

  /**
   * Whether a swap of `resultCell` to `pattern` would read a document this
   * replica lacks: the argument document `argumentLink` names, which the
   * swap's setup reads whole, or an owned cell the stored manifest lists —
   * one a setup somewhere has materialized — that is absent here. A cell the
   * manifest does not list is one the swap's setup seeds itself, and a link
   * target the argument holds is read reactively once the piece runs, so
   * neither holds the swap.
   */
  #swapReadsAbsent(
    pattern: Pattern,
    argumentLink: NormalizedFullLink,
    resultCell: Cell<any>,
  ): boolean {
    const readTx = this.#familyReadTx(cellScopeKeyIdentity(resultCell));
    const present = (link: NormalizedFullLink): boolean =>
      this.#documentPresent(readTx, link);
    if (!present(argumentLink)) return true;
    const cell = resultCell.withTx(readTx);
    const manifest = convertibleJsFromFabricValue(
      cell.getMetaRaw("internal", { meta: ignoreReadForScheduling }),
    );
    if (!Array.isArray(manifest)) return false;
    const listed = new Set<string>();
    for (const entry of manifest) {
      const link = isObjectOrArray(entry)
        ? parseLink((entry as { link?: unknown }).link, resultCell)
        : undefined;
      if (link !== undefined) listed.add(link.id);
    }
    if (listed.size === 0) return false;
    const owned: Cell<any>[] = [];
    this.#collectResumeOwnedCells(pattern, cell, owned, new Set(), readTx);
    return owned.some((ownedCell) => {
      const link = ownedCell.getAsNormalizedFullLink();
      return listed.has(link.id) && !present(link);
    });
  }

  /**
   * Whether a document a run of `pattern` over `resultCell` reads is absent
   * from this replica: the argument document `argumentLink` names, a
   * document the caller's `argument` or the stored argument links to through
   * the redirect chains those links form, or an owned cell of the pattern
   * or of a sub-piece it instantiates. The store delivers none of these with
   * the result document; a run that reads one absent commits against a
   * document the store holds and is refused, so a caller that finds one
   * absent names the family before it runs. For the family `familyKey`
   * names, when a pre-sync of this runner planned it under this pattern
   * (`#presyncNamedInstances`), the argument's links are not walked: that
   * pre-sync named what the nodes read through them, and a name-sync here
   * would ask for the same documents again. A derived cell such a family
   * owns is likewise here once its record is, unless a seed is owed to it
   * (`ownedCellRecordSuffices`): the pre-sync's waves have landed, so a
   * record holding no value is what the store holds, and a name-sync would
   * deliver it again. Any other owned cell of such a family that is absent
   * holds the run only while the replica has not examined the document
   * (`IStorageProvider.unexaminedAbsences`): the pre-sync asked the store
   * for every cell the family owns, so an absence it was told of is what
   * the store holds, and the session's own instance of a session-scoped
   * cell, which no store holds before the session writes it, the replica
   * counts as examined without asking. A document the store read-through
   * reported holding nothing at (`IStorageProvider.storeReportedAbsent`)
   * holds no run either, named family or not, while the probes have budget
   * left: a name-sync asks the replica, which answers with that report until
   * the feed reports a write. Once the budget is spent, a document the probes
   * have not reached holds the run whatever the store reported, as every
   * document past the budget does. The
   * argument document is the one asked of the store again, since the result
   * here shows the report predates its write. A cell owed a default
   * (`ownedCellOwesSeed`) that the store reported holding nothing at is not
   * an absence a name-sync delivers either, so its owning instance is added
   * to `seeds`, the instances whose defaults a start seeds before it runs,
   * and the cell holds the run no further. A user- or session-scoped cell
   * of a family no pre-sync named that the store reported holding nothing at
   * adds its instance to `seeds` too, so that a start outside a caller-owned
   * setup runs apart from the caller's transaction: a served derivation that
   * sets the piece up there reads that instance before the serving loop has
   * produced it, and is withdrawn until it is produced
   * (`unproducedScopedInstance`), which only this start would do. Any other
   * absent cell owed a default holds it, whatever the replica examined, since
   * the store may hold a value for it.
   */
  #familyAbsent(
    pattern: Pattern,
    entryKey: string,
    familyKey: string,
    argument: unknown,
    argumentLink: NormalizedFullLink,
    resultCell: Cell<any>,
    identity: ScopeKeyIdentity | undefined,
    seeds: ResumePatternInstance[],
  ): boolean {
    // Presence probes on a read transaction of their own, so an absent
    // document enters neither the caller's dependencies nor its commit's
    // read set: the run that follows the name-sync reads these for real.
    // The document itself is what is probed (`#documentPresent`), not a
    // value read through a schema, which returns the schema's default for an
    // absent document. A link in the argument to a derived cell or to
    // another piece's stream is not probed at all: a name-sync could deliver
    // nothing for either, and holding every run that reads one would name a
    // whole family per piece for nothing. The probes stop at a budget
    // (`NAMING_PROBE_BUDGET`), and a budget spent reads absent: a hold costs
    // one name-sync, a wrong local verdict costs a conflicting commit.
    let readTx = this.#familyReadTx(identity);
    let probes = this.#namingProbeBudget;
    let budgetSpent = false;
    const present = (link: NormalizedFullLink, record = false): boolean => {
      if (probes === 0) {
        budgetSpent = true;
        return false;
      }
      probes--;
      return this.#documentPresent(readTx, link, record);
    };
    // The hold, with what decided it: a document of `stage` read absent, or
    // the budget ran out on a probe of that stage — the case worth a log,
    // since a piece held for its width and not for an absence looks, from
    // outside, like any other named run.
    const hold = (stage: string): boolean => {
      if (budgetSpent) {
        logger.debug("named-run-gate", () => [
          "probe budget spent; holding the run for a name-sync",
          {
            resultCell: resultCell.getAsNormalizedFullLink().id,
            pattern: entryKey,
            budget: this.#namingProbeBudget,
            stage,
          },
        ]);
      }
      return true;
    };
    // Setup writes the argument document in the transaction that writes the
    // result linking to it, so with that result here a report that the store
    // held nothing at the argument predates the write. The store is asked
    // again, which nothing else does before the feed reports the write: a
    // name-sync asks the replica, which answers that report. Whatever the
    // store answers, the run reads what it holds now; an argument the store
    // still holds nothing at is one no name-sync could deliver. An argument
    // the store was not asked for, or gave no answer for, holds the run.
    if (!present(argumentLink)) {
      const heldNow = this.#readStoreAbsenceAgain(argumentLink, identity);
      if (heldNow === undefined) return hold("the argument document");
      // A transaction reads a document as it first checked it out, and the
      // probe checked the argument out absent, so the walks below read the
      // argument the store answered through a fresh one.
      if (heldNow) readTx = this.#familyReadTx(identity);
    }
    const cell = resultCell.withTx(readTx);
    const presyncNamed =
      this.#presyncNamedInstances.get(familyKey) === entryKey;
    if (!presyncNamed) {
      if (
        this.#argumentLinksAbsent(
          argument,
          argumentLink,
          resultCell,
          readTx,
          (link) =>
            present(link) ||
            (!budgetSpent && this.#storeReportedAbsent(link, identity)),
        )
      ) {
        return hold("a document the argument links to");
      }
    }
    // The owned cells the run reads: the pattern's derived internal cells
    // and, through each nested sub-pattern's result spot, those of the
    // sub-pieces the run instantiates — the same walk the resume pre-sync
    // syncs by name. Each is weighed against the instance that owns it,
    // whose result's scope decides whether a seed is owed to it.
    const instances: ResumePatternInstance[] = [];
    this.#collectResumeOwnedCells(
      pattern,
      cell,
      undefined,
      new Set(),
      readTx,
      instances,
    );
    // The owned cells of a named family read absent are weighed together
    // once every probe has run: what decides the hold is whether any of
    // them is an absence the replica has yet to examine, which the probes'
    // own reads through `readTx` are what the replica answers from.
    const absent: NormalizedFullLink[] = [];
    for (const instance of instances) {
      const { pattern: owner, resultCell: ownerCell } = instance;
      const ownerScope = ownerCell.getAsNormalizedFullLink().scope;
      let owesSeed = false;
      let startsApart = false;
      for (const descriptor of owner.derivedInternalCells ?? []) {
        const link = getDerivedInternalCellLink(ownerCell, descriptor);
        const record = presyncNamed &&
          ownedCellRecordSuffices(link, ownerScope);
        if (present(link, record)) continue;
        if (budgetSpent) return hold("an owned cell");
        const reportedAbsent = this.#storeReportedAbsent(link, identity);
        if (ownedCellOwesSeed(link, ownerScope)) {
          if (!reportedAbsent) return hold("an owned cell");
          owesSeed = true;
          continue;
        }
        if (reportedAbsent) {
          if (!presyncNamed && link.scope !== "space") startsApart = true;
          continue;
        }
        if (!presyncNamed) return hold("an owned cell");
        absent.push(link);
      }
      if (owesSeed || startsApart) seeds.push(instance);
    }
    return absent.length > 0 && this.#absenceUnexamined(readTx, absent)
      ? hold("an owned cell")
      : false;
  }

  /**
   * Whether the store read-through reported holding nothing at the document
   * `link` names, in the instance `identity` resolves it to: an absence a
   * name-sync would only report again.
   */
  #storeReportedAbsent(
    link: NormalizedFullLink,
    identity: ScopeKeyIdentity | undefined,
  ): boolean {
    return this.#runtime.storageManager.open(link.space).storeReportedAbsent?.(
      { id: link.id, ...(link.scope !== undefined && { scope: link.scope }) },
      identity,
    ) === true;
  }

  /**
   * Asks the store read-through again for the document `link` names, in the
   * instance `identity` resolves it to, when it reported holding nothing
   * there (`IStorageProvider.readStoreAbsenceAgain`). Returns whether the
   * store holds it now, or `undefined` when the store was not asked or gave
   * no answer.
   */
  #readStoreAbsenceAgain(
    link: NormalizedFullLink,
    identity: ScopeKeyIdentity | undefined,
  ): boolean | undefined {
    return this.#runtime.storageManager.open(link.space)
      .readStoreAbsenceAgain?.(
        { id: link.id, ...(link.scope !== undefined && { scope: link.scope }) },
        identity,
      );
  }

  /**
   * Whether any of `links`, documents the probes of a named family's gate
   * read as absent through `readTx`, is one this replica never examined: no
   * record of it, under the instance `readTx`'s identity resolves. A
   * document the pre-sync asked the store for and was told nothing of has
   * its record, and the session's own instance of a session-scoped document
   * is counted examined without one, since no store holds it before the
   * session writes it. A provider that cannot say, or an instance the
   * identity cannot resolve, leaves the absence unexamined, as holding the
   * run costs a name-sync and a wrong verdict costs a conflicting commit.
   */
  #absenceUnexamined(
    readTx: IExtendedStorageTransaction,
    links: readonly NormalizedFullLink[],
  ): boolean {
    const identity = readTx.tx.scopeKeyIdentity;
    if (
      identity !== undefined &&
      links.some((link) => !canResolveScopeKey(link.scope, identity))
    ) {
      return true;
    }
    const unexamined = new Set<string>();
    for (const space of new Set(links.map((link) => link.space))) {
      const provider = this.#runtime.storageManager.open(space);
      if (provider.unexaminedAbsences === undefined) return true;
      for (const absence of provider.unexaminedAbsences(readTx.tx)) {
        unexamined.add(`${absence.space}\0${absence.id}\0${absence.scope}`);
      }
    }
    return links.some((link) =>
      unexamined.has(`${link.space}\0${link.id}\0${link.scope}`)
    );
  }

  /**
   * Whether a document the run reads through its argument is absent from
   * this replica: every document the caller's `argument` and the stored
   * argument at `argumentLink` link to, followed through the targets those
   * links resolve into — a coordinator's element link is a chain of
   * redirects, and setup reads each hop — each probed through `present`.
   * Bounded by depth, by a document being probed once, and by the probe
   * budget `present` enforces. Presence is a fact about a document, probed
   * once; what a link reaches depends on its path, so two links into one
   * document at different paths are each walked.
   */
  #argumentLinksAbsent(
    argument: unknown,
    argumentLink: NormalizedFullLink,
    resultCell: Cell<any>,
    readTx: IExtendedStorageTransaction,
    present: (link: NormalizedFullLink) => boolean,
  ): boolean {
    const probed = new Set<string>();
    const walked = new Set<string>();
    const linksAbsent = (value: unknown, depth: number): boolean => {
      const link = parseLink(value, resultCell);
      if (link !== undefined) {
        // A derived cell's document is what its computation produces, here
        // or elsewhere, and a run reads it reactively: one that finds it
        // absent runs again when it lands. The store's walk reports nothing
        // for such a document it reaches and lacks, so no name-sync could
        // learn of it, and a hold on it names the family for nothing.
        if (entityKindOfIdString(link.id) === "computed") return false;
        // A stream handed down in the argument is some other piece's: its
        // document holds no value a run reads, a send to it is an event the
        // store appends, and the name-sync names a stream only as a hop of a
        // handler's own `$event` slot. The piece's own streams are probed
        // with its owned cells below.
        if (ContextualFlowControl.declaresStream(link.schema)) return false;
        const probeKey = `${link.space}/${link.scope}/${link.id}`;
        if (!probed.has(probeKey)) {
          probed.add(probeKey);
          if (!present(link)) return true;
        }
        if (depth === 0) return false;
        const walkKey = `${probeKey}/${link.path.join("/")}`;
        if (walked.has(walkKey)) return false;
        walked.add(walkKey);
        const next = readTx.readOrThrow(
          {
            space: link.space,
            id: link.id,
            path: ["value", ...link.path],
            ...(link.scope !== undefined && { scope: link.scope }),
          },
          { meta: ignoreReadForScheduling },
        );
        // Only a redirect's hop continues the walk: what it redirects to is
        // the next document of the chain the argument's link forms. The
        // content of a value document is what the piece's nodes read through
        // it, under their plans' schemas, and the pre-sync names it that
        // way; a link inside that content is not one the argument holds.
        if (
          link.overwrite !== "redirect" ||
          parseLink(next, resultCell) === undefined
        ) {
          return false;
        }
        return linksAbsent(next, depth - 1);
      }
      if (!isKeyableObjectOrArray(value)) return false;
      for (const field in value) {
        if (linksAbsent((value as Record<string, unknown>)[field], depth)) {
          return true;
        }
      }
      return false;
    };
    if (linksAbsent(argument, 4)) return true;
    return linksAbsent(
      readTx.readOrThrow(
        {
          space: argumentLink.space,
          id: argumentLink.id,
          path: ["value"],
          ...(argumentLink.scope !== undefined &&
            { scope: argumentLink.scope }),
        },
        { meta: ignoreReadForScheduling },
      ),
      4,
    );
  }

  /**
   * Names a piece's execution family once per pending load and records the
   * pattern whose dependencies arrived. A family held only for the defaults
   * its instances are owed, or for a start apart from the caller's
   * transaction (`toName.seeds`), has everything else its run reads here
   * already (`#familyAbsent`), so it loads nothing: its start's preparation
   * seeds those defaults, and a speculative start, whose own transaction
   * seeds them, has nothing to prepare.
   */
  #nameFamilyBeforeRun(
    resultCell: Cell<any>,
    toName: {
      pattern: Pattern;
      entryKey: string;
      identity?: ScopeKeyIdentity;
      seeds?: readonly ResumePatternInstance[];
    },
    argument: unknown,
    isCurrent: () => boolean,
    initializeDefaults = true,
  ): Promise<void> {
    const sourceIdentity = toName.identity ??
      cellScopeKeyIdentity(resultCell);
    const identity = sourceIdentity === undefined
      ? undefined
      : { ...sourceIdentity };
    const key = this.#getFamilyKey(resultCell, identity);
    const resultLink = resultCell.getAsNormalizedFullLink();
    const inFlight = this.#namedFamilies.get(key);
    if (inFlight !== undefined && "pending" in inFlight) {
      if (initializeDefaults && !inFlight.initializesDefaults) {
        return inFlight.pending.then(() => {
          if (!isCurrent()) return;
          return this.#nameFamilyBeforeRun(
            resultCell,
            toName,
            argument,
            isCurrent,
          );
        });
      }
      return inFlight.pending;
    }
    const onSyncError = (error: unknown) => {
      logger.warn("runner-start", "naming a piece before its run rejected", [
        resultLink.id,
        error,
      ]);
    };
    let preparation: Promise<boolean | void>;
    if (toName.seeds !== undefined) {
      preparation = initializeDefaults
        ? this.#seedOwedDefaults(
          toName.seeds,
          identity,
          this.#currentWithinLifecycle(isCurrent),
        )
        : Promise.resolve(false);
    } else if (initializeDefaults) {
      preparation = this.#prepareCellsForRunningPattern(
        resultCell,
        toName.pattern,
        argument,
        {
          identity,
          isCurrent,
          onSyncError,
        },
      );
    } else {
      preparation = this.#syncCellsForRunningPattern(
        resultCell,
        toName.pattern,
        argument,
        identity,
      )
        .catch(onSyncError);
    }
    const forgetFailed = (error: unknown): never => {
      this.#namedFamilies.delete(key);
      throw error;
    };
    const pending = preparation.then((defaultsPrepared) => {
      if (isCurrent()) {
        this.#namedFamilies.set(key, {
          landed: toName.entryKey,
          defaultsPrepared: initializeDefaults && defaultsPrepared === true,
          seedInRun: initializeDefaults && defaultsPrepared !== true,
        });
      } else this.#namedFamilies.delete(key);
    }, forgetFailed);
    this.#namedFamilies.set(key, {
      pending,
      initializesDefaults: initializeDefaults,
    });
    return pending;
  }

  /**
   * Names `resultCell` — the dependency pre-sync a resumed piece pays, which
   * delivers what running `pattern` over it reads — and runs the piece once
   * that sync has landed, in a transaction of its own. Ownership of the
   * start begins now, as a commit-gated start's does, so a release before
   * the run cancels it, and it spans every name the run turns out to need:
   * a pattern pointer that moved while the sync was in flight is named in
   * turn, under the same ownership. A run that fails is reported the way a
   * piece-start commit failure is: loud, and to the serving runtime's
   * observer. Returns the cancel.
   */
  #runAfterNamedFamilyLands<T, R>(
    tx: IExtendedStorageTransaction,
    patternOrModule: Pattern | Module | undefined,
    named: {
      pattern: Pattern;
      entryKey: string;
      identity?: ScopeKeyIdentity;
      seeds?: readonly ResumePatternInstance[];
    },
    argument: T,
    resultCell: Cell<R>,
    options: RunnerRunOptions,
  ): Cancel {
    const sourceIdentity = named.identity ?? tx.tx.scopeKeyIdentity;
    const identity = sourceIdentity === undefined
      ? undefined
      : { ...sourceIdentity };
    const resultLink = resultCell.getAsNormalizedFullLink();
    const actionId = `piece-run/${resultLink.id}`;
    const startLifecycleEpoch = this.#lifecycleEpoch;
    const ownership = this.#createDeferredStartOwnership(resultCell);
    const speculationContext = speculationRunContextOf(tx);
    const speculative = speculationContext?.kind === "derivation" ||
      speculationContext?.kind === "event-handler";
    const durableReads = isDurableReadTx(tx);
    const navigateContext = navigateEventContextFromRunInfo(
      waveRunContextOf(tx) ?? speculationContext,
    );
    const carryDecision = this.#runDecisionOf(tx);
    const work = (async () => {
      let toName = named;
      let retriesLeft = PIECE_RUN_START_MAX_RETRIES;
      for (;;) {
        try {
          await this.#nameFamilyBeforeRun(
            resultCell,
            toName,
            argument,
            () =>
              !ownership.isCancelled() &&
              startLifecycleEpoch === this.#lifecycleEpoch,
            !speculative,
          );
        } catch (error) {
          if (!ownership.isCancelled()) {
            ownership.cancel();
            this.#reportPieceStartCommitFailure(actionId, error);
          }
          return;
        }
        if (ownership.isCancelled()) return;
        const startTx = this.#runtime.edit();
        carryDecision(startTx);
        // Speculative starts keep defaults in their overlay transaction. A
        // bookkeeping seed here would escape the parent's destination, and a
        // later authored start still needs its own durable preparation.
        if (speculative) this.#callerOwnedSetupTransactions.add(startTx);
        // Whether an initialization is the principal's act was decided by the
        // transaction the run was asked in: a handler run's, or one that
        // brought the piece into being outside any scheduled action, whose
        // setup marked it for this piece. The transaction the start runs in
        // carries that decision and makes none of its own: a start of a piece
        // found set up, however it was reached, attributes nothing
        // (cfc-protected-initialization.md, "Attribution of an initialized
        // value").
        carryAttributionMarks(tx, startTx);
        if (durableReads) markDurableReadTx(startTx);
        if (identity !== undefined) startTx.tx.scopeKeyIdentity = identity;
        // A speculative child's continuation keeps its origin across the
        // data load. Authored and served starts use piece bookkeeping.
        stampDeferredStart(
          this.#runtime,
          tx,
          startTx,
          speculationContext ?? { actionId, kind: "bookkeeping" },
        );
        if (navigateContext !== undefined) {
          setNavigateEventContext(startTx, navigateContext);
        }
        const startCell = this.#runtime.getCellFromLink<R>(
          resultLink,
          undefined,
          startTx,
        );
        let started: RunResult<R>;
        try {
          // A run given no pattern follows the stored pointer, which can
          // move while the name-sync is in flight: what landed is the named
          // pattern's family, and the pattern now pointed at may own cells
          // it never delivered. Name that one in turn, so the caller's one
          // handle reaches the start wherever it lands.
          const again = this.#patternToNameBeforeRun(
            patternOrModule,
            argument,
            startTx,
            startCell,
          );
          if (again !== undefined) {
            startTx.abort("Named piece's pattern moved before its run");
            toName = again;
            continue;
          }
          // The run consults the gate once more on its way in and gets the
          // answer the re-check just got: the landing that satisfied it is
          // recorded, and nothing runs between the two that could evict it —
          // an eviction takes a name-sync landing for another piece, and this
          // stretch is synchronous.
          started = this.#runWithStartOwnership(
            startTx,
            patternOrModule,
            argument,
            startCell,
            { ...options, attributeInitialization: false },
          );
          if (ownership.markInstalled(started.installedCancel)) {
            startTx.abort("Deferred runner start was cancelled");
            return;
          }
          this.#runtime.prepareTxForCommit(startTx);
        } catch (error) {
          startTx.abort(error);
          ownership.cancel();
          this.#reportPieceStartCommitFailure(actionId, error);
          throw error;
        }
        const { error } = await this.#commitDeferredStart(startTx, resultCell);
        if (!error) return;
        if (
          this.#catchUpAndStartOnStaleRead(
            error,
            resultCell,
            "start",
            startLifecycleEpoch,
            ownership,
            started.installedCancel,
          )
        ) {
          return;
        }
        const retry = retriesLeft > 0
          ? await this.#retryPieceRunStart(
            error,
            resultCell,
            startLifecycleEpoch,
            ownership,
            started.installedCancel,
          )
          : { failure: error };
        if (retry === "retry") {
          retriesLeft--;
          continue;
        }
        if (retry === "settled") return;
        ownership.cancel();
        this.#reportPieceStartCommitFailure(actionId, retry.failure);
        return;
      }
    })();
    this.#runtime.scheduler.trackBackgroundTask(work);
    return ownership.cancel;
  }

  /**
   * Prepares a named piece's run for another attempt after its start
   * transaction was refused over a policy manifest another participant
   * installed first, over documents it claimed absent that the store
   * holds, or over a document this replica changed between the start's read
   * of it and its commit. Resolves `"retry"` when the caller should run it again,
   * `"settled"` when the start was stopped or the runtime torn down during
   * the wait, so there is nothing left to report, and otherwise the failure
   * the caller's failure arm reports, as it does for any other refusal: the
   * refusal itself, or the reason the catch-up could not load a document the
   * run reads, since a run that reads it as absent again is refused again.
   *
   * The run is this participant's own setup of a piece set up elsewhere, and
   * when its argument carries a PolicyOf label that setup installs the policy
   * manifest, which a replica that never loaded it reads as absent. In a
   * shared space that absence is ordinarily stale, and the refusal names the
   * manifest ({@link refusalNamesPolicyManifest}). Only a fresh transaction
   * lands the setup, so this is the retry `Runtime.editWithRetry()` gives any
   * other retrying writer: wait for the refusal's catch-up, then prepare the
   * run from the start, where the install reads the manifest as present.
   * A start that read documents its replica had not loaded is refused the
   * same way ({@link refusalClaimsOnlyAbsence}), and after the catch-up has
   * loaded them the run from the start reads them as present. A start whose
   * basis moved on this replica itself, before its commit was sent, is
   * refused by the replica's own consistency check
   * (`isStorageTransactionInconsistent`, a stale basis that re-running
   * resolves): another transaction here wrote a document the start read, as
   * a parent piece's start writes the owner link of a per-session cell its
   * nested piece's start read as absent. The change is already in the
   * replica, so the run from the start reads it. Every other refusal stays
   * terminal, the store's stale-read refusal over a revision of the piece's
   * own documents included: whether a re-commit converges against a serving
   * side's derived writes is a different question, which
   * `#catchUpAndStartOnStaleRead()` answers by committing nothing.
   *
   * The refused install is torn down only while it is still the key's current
   * registration, and the ownership token goes back to pending for the wait,
   * so a stop or a release during it cancels the retry the way it cancels a
   * pending first attempt. An attempt that installed nothing is terminal, as
   * is one whose key another start took during the wait: in both the key's
   * registration is not this attempt's to replace.
   */
  async #retryPieceRunStart<T>(
    error: CommitError,
    resultCell: Cell<T>,
    scheduledLifecycleEpoch: number,
    ownership: DeferredCancelOwnership,
    installedRegistration: Cancel | undefined,
  ): Promise<"retry" | "settled" | { readonly failure: unknown }> {
    // A stop, a release, or `stopAll()` since the install removed it from
    // the registry, so the registration check also covers a canceled token
    // and a newer lifecycle epoch.
    const key = this.#getDocKey(resultCell);
    const manifest = refusalNamesPolicyManifest(error);
    const staleBasis = isStorageTransactionInconsistent(error);
    if (
      (!manifest && !staleBasis && !refusalClaimsOnlyAbsence(error)) ||
      installedRegistration === undefined ||
      this.#cancels.get(key) !== installedRegistration
    ) {
      return { failure: error };
    }
    const reason = manifest
      ? "lost a policy manifest install to another participant"
      : staleBasis
      ? "read a document this replica changed before the start committed"
      : "claimed documents absent that the store holds";
    this.stop(resultCell);
    ownership.markInstalled(undefined);
    this.#registerPendingDeferredStart(key, ownership);
    logger.info(
      "piece-start-commit-retrying",
      `piece-run start ${reason}; running it again once storage has ` +
        "caught up",
      resultCell.getAsNormalizedFullLink().id,
      error,
    );
    const teardown = this.#runtime.writeTeardownSignal;
    const unloaded = await this.#runtime.awaitCommitRetryReadiness(
      error,
      teardown,
    );
    if (
      ownership.isCancelled() || teardown.aborted ||
      scheduledLifecycleEpoch !== this.#lifecycleEpoch
    ) {
      ownership.cancel();
      return "settled";
    }
    if (this.#cancels.has(key)) return { failure: error };
    if (unloaded.length > 0) {
      return {
        failure: catchUpLoadFailure(
          `piece-run start of ${resultCell.getAsNormalizedFullLink().id} ` +
            reason,
          unloaded,
        ),
      };
    }
    return "retry";
  }

  /**
   * The catch-up recovery a commit-gated start earns when its transaction
   * is refused for a STALE CONFIRMED READ. Returns whether a recovery was
   * scheduled — `false` leaves the caller's terminal arm to run exactly as it
   * does for every other refusal.
   *
   * WHY a start earns one at all. Another participant can set the same piece
   * up first: under the flag the serving side, and without it another client,
   * a second tab of the same user among them. The client's navigate-deferred
   * start reads that piece's computed documents to base its own transaction
   * on. At first hydration those two acts race by construction: the other
   * participant's derived commits for the just-born piece are in flight
   * exactly while the client reads their targets as absent, so the client's
   * basis is stale whenever the interleaving is tight — the EXPECTED outcome
   * of losing the race, not an exceptional one. Terminating there would make
   * the race fatal: `#startWithTx()` has already installed the
   * client-side piece inside the transaction when the refusal lands, the
   * error arm's cancel tears that install down, and nothing re-runs it —
   * the piece would have no client context for the rest of the session and
   * every read that depends on it would resolve to nothing, while the store
   * holds every append.
   *
   * WHAT the recovery does — and deliberately does not. The refusal is treated
   * as "the other participant won the race": await the conflict's readiness
   * (the session catch-up the wire attaches as `readyToRetry`, plus the named
   * document's pull — `Runtime.awaitCommitRetryReadiness`), then START the
   * piece from the stored documents through the ordinary load walk
   * (`#doStart`), the same walk a reload runs. The recovery arm COMMITS
   * NOTHING: it does not re-mint and re-commit the refused materialization,
   * and it mints no transaction of its own. The load walk's own
   * instantiation transaction keeps its sanctioned `bookkeeping` stamp
   * exactly as a reload's does (serving-loop.md §3d's piece-start site),
   * and for a piece another participant materialized it
   * has nothing left to write. That transaction can still read through the
   * layers of the commits the refused start's run left behind, which are
   * refused in turn; its own retry covers that ({@link
   * isDeadDependencyRejection}). A document still in flight reads as PENDING
   * and re-triggers on arrival (speculation.md §2's unresolved-input
   * semantics) — the entirely reactive flow that catches up with the store.
   *
   * BOTH ARMS. With the flag off the participant that won is another client,
   * and the client that lost needs the piece's context exactly as much. A
   * named piece's run refused over a policy manifest another participant
   * installed first is not this story, and neither is one whose every
   * conflicting read claimed a document absent that the store holds:
   * `#retryPieceRunStart()` runs those again in a fresh transaction when this
   * recovery declines, and with the flag off it declines them. There no
   * serving side commits what the start carries, a source transition's
   * creator record among them, so only a run made again lands it. A refusal
   * over a revision another writer moved past is this story in both arms.
   *
   * WHAT stays terminal. Only the engine's stale-read family recovers —
   * `stale confirmed read` and its `stale pending read` sibling
   * ({@link isStaleReadConflict}, head-anchored). Every other refusal stays
   * terminal: a CFC or speculative-basis refusal, an authorization denial, a
   * precondition failure, a row-label violation, a withdrawal that merely
   * embeds a staleness phrase — none of them describe a basis the served
   * documents repair.
   *
   * CANCELLATION AUTHORITY. The recovery RIDES THE ORIGINAL ATTEMPT'S OWNERSHIP
   * TOKEN — the one Cancel handle the parent holds (its cancel group and
   * lineage piece-stop) — and recovers only an attempt whose install is STILL
   * THE CURRENT REGISTRATION when the refusal lands. Concretely: (1) at entry,
   * a stop or supersede that landed during the commit round trip (which removed
   * the install, could cancel no pending token — the ownership unregistered at
   * markInstalled — and bumps no epoch) makes the recovery DECLINE, so the stop
   * wins exactly as it does on the terminal path; (2) the refused install is
   * torn down with the same registry-guarded stop the token's own cancel
   * performs, WITHOUT spending the token, and the token's now-stale install
   * reference is CLEARED (the token's cancel is a one-shot `stopped` latch —
   * fired against a stale install it would no-op AND burn the latch, leaving a
   * later hand-off unable to stop the recovered run; with the install cleared,
   * a cancel landing anywhere in the wait or walk window stays pending-shaped);
   * (3) the token re-enters the pending index for the readiness wait, so a
   * stop, a release, or `stopAll()` during that window tombstones the recovery
   * through the same path that tombstones a pending first attempt; (4) the walk
   * hands the claimed registration to the token INSIDE its claim mapping — the
   * same synchronous block as the claim checks, no promise hop for a
   * stop+restart to slip a foreign registration into — and the hand-off is
   * EXACT: only the registration this attempt's own `#startCore()` created,
   * still current (a COMPETING start can install into the registry the
   * recovery's entry emptied with no stop and so no generation bump, and the
   * walk's already-started returns report it as success; an identity-blind
   * hand-off would bind the parent's token to a run whose lifecycle the parent
   * does not own, so the recovery instead yields exactly as on an owned key). A
   * parent cancel from the hand-off on stops the recovered run, and one that
   * landed during the wait or the walk is finished by that markInstalled
   * against the real registration: the run is stopped in the same breath and
   * the walk reports not-running. If another start took the key while the
   * recovery waited, the recovery yields exactly as `#startWithTx()` yields on
   * an owned key: the piece has a context under someone else's authority, and
   * the token settles without touching it. The lifecycle epoch still covers the
   * one window no token can: a teardown that ran before the refusal's
   * continuation, whose sweep could not see this scheduling.
   */
  #catchUpAndStartOnStaleRead<T>(
    error: CommitError,
    resultCell: Cell<T>,
    label: string,
    scheduledLifecycleEpoch: number,
    ownership: DeferredCancelOwnership,
    installedRegistration: Cancel | undefined,
  ): boolean {
    if (!isStaleReadConflict(error)) return false;
    // Without the flag nothing else commits what this start carries, such as
    // a source transition's record, so a refusal a fresh run lands is left to
    // that run.
    if (
      this.#runtime.experimental.serverExecution !== true &&
      (refusalNamesPolicyManifest(error) || refusalClaimsOnlyAbsence(error))
    ) {
      return false;
    }
    if (scheduledLifecycleEpoch !== this.#lifecycleEpoch) return false;
    const key = this.#getDocKey(resultCell);
    // The cancellation-authority gate: recover only an attempt whose install is
    // still the current registration as the refusal lands. A stop or release
    // during the commit round trip removed it; a replacement start superseded
    // it. Either way the authority over this key has moved on, and the recovery
    // must not override it — the caller's terminal arm runs (which
    // no-op-cancels the spent registration).
    if (
      installedRegistration === undefined ||
      this.#cancels.get(key) !== installedRegistration
    ) {
      return false;
    }
    logger.warn(
      "deferred-start-catchup",
      `Deferred ${label} transaction lost its first-hydration basis to ` +
        "another participant; starting from the stored documents instead",
      error,
    );
    // Tear the refused install down exactly as the token's own cancel
    // would — the registry-guarded stop — WITHOUT spending the token: the
    // token is the parent's one handle to this start, and it now carries
    // the recovery.
    this.stop(resultCell);
    // Clear the token's now-STALE install. The token's cancel is a ONE-SHOT
    // `stopped` latch: fired against the stale install it would be a
    // registry-guarded no-op that BURNS the latch, and the hand-off's later
    // markInstalled would return at the latch WITHOUT stopping the freshly
    // recovered run, leaking it. With the install cleared, a cancel landing
    // anywhere in the wait or walk window stays pending-shaped (no latch burn),
    // and the hand-off's markInstalled finishes it against the real
    // registration.
    ownership.markInstalled(undefined);
    // Back into the pending index under the SAME token, so a stop or a
    // release during the readiness wait tombstones the recovery through
    // the same path that tombstones a pending first attempt. (The
    // markInstalled above also unregistered the token — a no-op, it was
    // not registered — so this add is the token's one live entry.)
    this.#registerPendingDeferredStart(key, ownership);
    const recovery = this.#runtime.awaitCommitRetryReadiness(error)
      .then(async () => {
        // Paired guards, each the other's backstop: the token covers a stop or
        // a stopAll that ran while the readiness gate was awaited (the token
        // re-entered the pending index before the await, so the sweep sees it),
        // and the epoch covers a teardown that ran before this recovery was
        // even scheduled, when the sweep could not have seen it.
        if (
          ownership.isCancelled() ||
          scheduledLifecycleEpoch !== this.#lifecycleEpoch
        ) {
          return;
        }
        try {
          // The hand-off to the parent's token happens INSIDE the walk's claim
          // mapping — the same synchronous block as the claim checks — so there
          // is no promise-hop window between "the walk left the piece running"
          // and "the token owns that registration" for a stop+restart to slip a
          // foreign registration into. `started` is therefore already the
          // hand-off's verdict: true means the token owns the recovered run
          // un-cancelled; false with a cancelled token means a cancel landed in
          // the wait or walk window and the run was stopped in the same breath.
          const started = await this.#startFromServedState(
            resultCell,
            ownership,
          );
          if (started) return;
          if (!ownership.isCancelled()) {
            // A recovery that resolves without leaving the piece running,
            // with nobody having stopped it, is the silent no-context
            // state this arm exists to prevent — surface it loudly (the
            // r06 gate run's post-mortem could not distinguish this
            // outcome from a read-side stall; this line makes the next
            // occurrence decisive).
            logger.error(
              "deferred-start-catchup-failed",
              `Deferred ${label} catch-up start resolved without the ` +
                "piece running (superseded or stopped mid-walk)",
            );
            ownership.cancel();
          }
        } catch (cause) {
          // Settle the token before surfacing: its stale install matches
          // no live registration, so this cancel only unregisters.
          ownership.cancel();
          throw cause;
        }
      })
      .catch((cause) => {
        // Loud in every arm, per serving-loop.md §3d's piece-start
        // surfacing rule: a failed recovery is a piece with no client
        // context, never a silent state.
        logger.error(
          "deferred-start-catchup-failed",
          `Deferred ${label} catch-up start failed; the piece has no ` +
            "client-side context",
          cause,
        );
      });
    this.#pendingDeferredStartCatchUps.add(recovery);
    recovery.finally(() => this.#pendingDeferredStartCatchUps.delete(recovery));
    return true;
  }

  /**
   * The ordinary load walk (`#doStart`), invoked for a catch-up recovery:
   * the piece starts from what the store serves, exactly as a reload
   * would start it. Identical to {@link start} except that the result is
   * NOT marked independently started — a recovered deferred start remains
   * its parent's child, releasable exactly like the install the refused
   * attempt would have registered.
   *
   * When an `ownership` token is supplied, the walk hands the claimed
   * registration to it IN THE CLAIM MAPPING — the same synchronous block as the
   * claim checks — so a cancel that landed during the walk stops the
   * just-claimed run in the same breath (markInstalled finishes a pending
   * cancellation), and no promise hop separates the claim from the hand-off.
   * The mapping then reports whether the token owns a RUNNING piece: a hand-off
   * that resolved a pending cancellation reports false.
   */
  #startFromServedState<T>(
    resultCell: Cell<T>,
    ownership?: DeferredCancelOwnership,
    options?: StartAttempt["options"],
  ): Promise<boolean> {
    const attempt: StartAttempt = {
      options,
      lifecycleEpoch: this.#lifecycleEpoch,
      generationsByDoc: new Map(),
      preResolutionStopKeys: new Set(),
      instantiateAfter: [],
    };
    this.#activeStartAttempts.add(attempt);
    this.#trackStartAttempt(attempt, this.#getDocKey(resultCell));
    return this.#beginStartCascade(resultCell, attempt)
      .then((started) => {
        // Same target-scoped claim as start(): a stop that superseded
        // this walk, or a start that resolved elsewhere, reports false.
        const target = attempt.targetKey;
        const stillRunning = started && target !== undefined &&
          this.#isStartAttemptCurrentFor(attempt, target) &&
          this.#cancels.has(target);
        if (stillRunning && ownership !== undefined) {
          const current = this.#cancels.get(target!);
          if (
            attempt.installedRegistration === undefined ||
            current !== attempt.installedRegistration
          ) {
            // Not this walk's own registration: a COMPETING start claimed the
            // result while the walk was in flight — installing into the
            // registry the recovery's entry emptied needs no stop, so no
            // generation bump witnesses it, and doStart's already-started
            // returns report it as success. The piece runs under the
            // competitor's authority; binding it to the caller's token would
            // let a parent cancel tear down a run whose lifecycle the parent
            // does not own. Yield exactly as `#startWithTx()` yields on an
            // owned key: settle the token without touching the registration.
            ownership.cancel();
            return true;
          }
          if (ownership.markInstalled(current!)) {
            // A cancel was pending (it landed during the wait or the
            // walk): markInstalled just finished it against the real
            // registration — the run is stopped, not owned.
            return false;
          }
        }
        return stillRunning;
      })
      .finally(() => {
        this.#finishStartAttempt(attempt);
      });
  }

  /**
   * `#doStart()` from the top of its cascade, with a synchronous throw from
   * it settled as the returned promise's rejection. The promise is
   * `#doStart()`'s own, so whatever chains onto it runs on the turn it
   * settles.
   */
  #beginStartCascade(
    resultCell: Cell<any>,
    attempt: StartAttempt,
  ): Promise<boolean> {
    try {
      return this.#doStart(resultCell, new Set(), attempt);
    } catch (error) {
      return Promise.reject(error);
    }
  }

  #runPatternAfterSuccessfulCommit<T = any>(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<T>,
    pattern: Pattern,
    inputs: FabricValue,
    markCreateOnlyResult = false,
    speculativeConsequence?: { eventId: string },
    parentPieceRootId?: string,
  ): Cancel {
    const resultLink = resultCell.getAsNormalizedFullLink();
    const startLifecycleEpoch = this.#lifecycleEpoch;
    const ownership = this.#createDeferredStartOwnership(resultCell);
    // The piece this result belongs to is known now and not at the deferred
    // start, and a child the result instantiates asks for it by the chain
    // (`#ancestorSystemOrigin`), so the chain is recorded ahead of the start
    // exactly as the immediate path's start records it.
    this.#demandRootChainFor(resultLink.id, parentPieceRootId);
    const carryDecision = this.#runDecisionOf(tx);
    tx.addCommitCallback((_committedTx, result) => {
      if (result.error) {
        // Settled here for the same reason as the start above: this callback
        // is the only thing that reaches the pending entry, so a failed
        // transaction would otherwise strand it under the result's key.
        ownership.cancel();
        return;
      }
      if (ownership.isCancelled()) return;

      const startTx = this.#runtime.edit();
      carryDecision(startTx);
      // A result pattern deferred from a handler run initializes on that
      // run's behalf, as the deferred start above does.
      carryAttributionMarks(tx, startTx);
      // Minted inside a commit callback — outside any scheduler run;
      // bookkeeping per serving-loop.md §3d, like the deferred start above (and
      // with the same §3d speculative-consequence stamp: a flag-ON client's
      // navigate-deferred start is a speculative handler CONSEQUENCE and
      // diverts to the overlay instead of racing the serving side's receipt
      // create).
      stampDeferredStart(this.#runtime, tx, startTx, {
        actionId: `piece-start/${resultLink.id}`,
        ...(speculativeConsequence !== undefined
          ? {
            kind: "event-handler" as const,
            eventId: speculativeConsequence.eventId,
          }
          : { kind: "bookkeeping" as const }),
      });
      // Carry the instantiating event-handler run's event context to the start
      // tx (builtins.md §4) — capture point 1, as in startAfterSuccessfulCommit
      // above.
      const navigateContext = navigateEventContextFromRunInfo(
        waveRunContextOf(tx) ?? speculationRunContextOf(tx),
      );
      if (navigateContext !== undefined) {
        setNavigateEventContext(startTx, navigateContext);
      }
      const committedResultCell = this.#runtime.getCellFromLink<T>(
        resultLink,
        pattern.resultSchema,
        startTx,
      );
      try {
        const installedRegistration = this.#runWithStartOwnership(
          startTx,
          pattern,
          inputs,
          committedResultCell,
          parentPieceRootId === undefined ? {} : { parentPieceRootId },
        ).installedCancel;
        if (ownership.markInstalled(installedRegistration)) {
          startTx.abort("Deferred runner start was cancelled");
          return;
        }
        if (markCreateOnlyResult) {
          startTx.markCreateOnly?.(
            committedResultCell.getAsNormalizedFullLink(),
          );
        }
        this.#runtime.prepareTxForCommit(startTx);
        this.#commitDeferredStart(startTx, resultCell).then(({ error }) => {
          if (error) {
            if (
              this.#catchUpAndStartOnStaleRead(
                error,
                resultCell,
                "cross-space pattern",
                startLifecycleEpoch,
                ownership,
                installedRegistration,
              )
            ) {
              return;
            }
            ownership.cancel();
            logger.error(
              "tx-commit-error",
              "Error committing deferred cross-space pattern transaction",
              error,
            );
          }
        }).catch((error) => {
          ownership.cancel();
          logger.error(
            "tx-commit-error",
            "Deferred cross-space pattern transaction rejected",
            error,
          );
        });
      } catch (error) {
        startTx.abort(error);
        ownership.cancel();
        logger.error(
          "runner-start",
          "Deferred cross-space pattern failed",
          error,
        );
        throw error;
      }
    });
    return ownership.cancel;
  }

  /**
   * Run a pattern.
   *
   * resultCell is required and should have an id. Pattern, argument, and
   * internal links are stored in result-cell metadata.
   *
   * If no pattern is provided, the previous one is used, and the pattern is
   * started if it isn't already started.
   *
   * If no argument is provided, the previous one is used, and the pattern is
   * started if it isn't already running.
   *
   * If a new pattern or any argument value is provided, a currently running
   * pattern is stopped, the pattern and argument replaced and the pattern
   * restarted.
   *
   * @param patternFactory - Function that takes the argument and returns a
   * pattern.
   * @param argument - The argument to pass to the pattern. Can be static data
   * and/or cell references, including cell value proxies, docs and regular
   * cells.
   * @param resultCell - Cell to run the pattern off.
   * @returns The result cell.
   */
  run<T, R>(
    tx: IExtendedStorageTransaction | undefined,
    patternFactory: NodeFactory<T, R>,
    argument: T,
    resultCell: Cell<R>,
    options?: RunnerRunOptions,
  ): Cell<R>;
  run<T, R = any>(
    tx: IExtendedStorageTransaction | undefined,
    pattern: Pattern | Module | undefined,
    argument: T,
    resultCell: Cell<R>,
    options?: RunnerRunOptions,
  ): Cell<R>;
  run<T, R = any>(
    providedTx: IExtendedStorageTransaction | undefined,
    patternOrModule: Pattern | Module | undefined,
    argument: T,
    resultCell: Cell<R>,
    options: RunnerRunOptions = {},
  ): Cell<R> {
    // A run given no transaction starts in one the runner makes, which holds
    // none of the reads that chose the pattern, so it is not an asking one.
    if (providedTx !== undefined) {
      this.#noteAskingSetupTransaction(providedTx, options.runtimeStarted);
    }
    return this.#runWithStartOwnership(
      providedTx,
      patternOrModule,
      argument,
      resultCell,
      options,
    ).resultCell;
  }

  /**
   * Runs a pattern with setup staged in the caller's transaction. When its
   * stored dependencies need loading, resolves that load and throws
   * `RetryImmediately` so the scheduler retries with a fresh transaction.
   * No deferred setup transaction can outlive the caller's resolution writes.
   * A list can request preparation of recorded scoped defaults during that
   * load; `#seedOwedDefaults()` verifies their durable owner and manifest,
   * and the caller's transaction must still be active for a seed to run.
   */
  runInTransaction<T, R>(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    argument: T,
    resultCell: Cell<R>,
    options: RunnerRunOptions & {
      /**
       * Prepare recorded scoped defaults during non-speculative dependency
       * loading. List reconciles use the ordinary named-family preparation;
       * speculative runs keep every seed in their caller's transaction.
       */
      prepareScopedDefaults?: boolean;
    } = {},
  ): Cell<R> | Promise<never> {
    this.#callerOwnedSetupTransactions.add(tx);
    const context = speculationRunContextOf(tx);
    const speculative = context?.kind === "derivation" ||
      context?.kind === "event-handler";
    const prepareScopedDefaults = options.prepareScopedDefaults === true &&
      !speculative;
    const toName = this.#patternToNameBeforeRun(
      pattern,
      argument,
      tx,
      resultCell,
      prepareScopedDefaults,
    );
    if (toName !== undefined) {
      return this.#nameFamilyBeforeRun(
        resultCell,
        toName,
        argument,
        () => !prepareScopedDefaults || tx.status().status === "ready",
        prepareScopedDefaults,
      ).then(
        () => {
          throw new RetryImmediately(
            "Loading the compiled child's execution family",
          );
        },
      );
    }
    return this.run(tx, pattern, argument, resultCell, options);
  }

  /**
   * Internal run variant that reports whether this invocation installed or
   * commit-gated the result wrapper's local start/cancel registration. Callers
   * that attach failure compensation must only compensate work they own: a
   * duplicate event can reuse a winner's deterministic result cell, and must
   * never stop that shared winner when its create-only receipt loses.
   *
   * With `retain` false the run stops the piece as soon as it has started
   * it. Starting instantiates the piece's graph in the transaction, which
   * stores what the patterns nested in it set up, and stopping leaves nothing
   * of the piece running here. Such a run leaves a piece whose setup is
   * stored already as it is. It is given only with `providedTx`, which its
   * caller commits.
   */
  #runWithStartOwnership<T, R = any>(
    providedTx: IExtendedStorageTransaction | undefined,
    patternOrModule: Pattern | Module | undefined,
    argument: T,
    resultCell: Cell<R>,
    options: RunnerRunOptions = {},
    retain = true,
  ): RunResult<R> {
    // Before anything this run stages: retiring a registration cancels any
    // start pending for the result, and one staged here would take this
    // transaction with it. It is retired outright rather than released, since
    // a release leaves a result started in its own right running, and such a
    // result keeps that lifetime across the retirement.
    const docKey = this.#getDocKey(resultCell);
    const refusedRegistration = this.#registrationsInstalledByRefusedRuns.get(
      docKey,
    );
    if (refusedRegistration !== undefined) {
      this.#registrationsInstalledByRefusedRuns.delete(docKey);
      if (
        this.#cancels.get(docKey) === refusedRegistration &&
        !this.#usesScopedPrograms(resultCell)
      ) {
        const independent = this.#independentlyStartedResults.has(docKey);
        this.#stopResult(resultCell);
        if (independent) this.#independentlyStartedResults.add(docKey);
      }
    }
    const tx = providedTx ?? this.#runtime.edit();
    if (providedTx === undefined) {
      // Self-minted fallback arm (reached e.g. from wish's async
      // suggestion-pattern fetch continuation): setup + start writes
      // with no scheduler run around them; bookkeeping per
      // serving-loop.md §3d. A provided tx keeps its caller's stamp.
      this.#runtime.stampServerRun(tx, {
        actionId: `piece-run/${resultCell.sourceURI}`,
        kind: "bookkeeping",
      });
    }
    const sourceKey = getTxDebugActionId(tx) ?? "none";

    triggerFlowLogger.debug(`runner-run/${sourceKey}`, () => [
      `[RUN] source=${sourceKey}`,
      `result=${resultCell.getAsNormalizedFullLink().id}`,
      `pattern=${describePatternOrModule(patternOrModule)}`,
      `providedTx=${Boolean(providedTx)}`,
    ]);

    // A piece set up elsewhere, reached here through a link crossing, has
    // arrived as its document alone: the argument document and the internal
    // cells its setup wrote belong to whoever names it (05-queries.md), and
    // both the setup re-check and the instantiation below read them. Name
    // it, and run it — setup and start alike — once the name-sync has
    // landed, in a transaction of its own.
    const toName = this.#patternToNameBeforeRun(
      patternOrModule,
      argument,
      tx,
      resultCell,
    );
    if (toName !== undefined && !retain) return { resultCell };
    if (toName !== undefined) {
      const cancelDeferredStart = this.#runAfterNamedFamilyLands(
        tx,
        patternOrModule,
        toName,
        argument,
        resultCell,
        options,
      );
      if (!providedTx) {
        this.#runtime.prepareTxForCommit(tx);
        tx.commit();
      }
      return { resultCell, cancelDeferredStart };
    }
    // A creation revision belongs to the run that creates the piece. A run of
    // one that is already there changes neither its source state nor its
    // origin: that is a source transition's to decide, and a run reaching a
    // piece whose pattern moved underneath it is an ordinary in-place swap.
    const creatingPiece = options.sourceOrigin !== undefined &&
      getPatternIdentityRef(resultCell.withTx(tx)) === undefined;
    const { needsStart, pattern } = this.#setupInternal(
      tx,
      patternOrModule,
      argument,
      resultCell,
      {
        referencedArgumentFields: options.referencedArgumentFields,
        capturedArgumentFields: options.capturedArgumentFields,
        droppedArgumentFields: options.droppedArgumentFields,
        attributeInitialization: options.attributeInitialization,
        parentPieceRootId: options.parentPieceRootId,
        ...(options.parentPieceSpace !== undefined
          ? { parentPieceSpace: options.parentPieceSpace }
          : {}),
        ...(creatingPiece
          ? {
            initializePieceSourceHistory: true,
            initialPieceSourceOrigin: options.sourceOrigin,
          }
          : {}),
      },
    );

    // Whether or not the setup asks for a start: a piece that already runs
    // the pattern is beneath the piece this run names from here on. This is
    // ahead of `tx`'s commit, as a start's own recording of the chain is, and
    // a chain only grows, so a run whose transaction does not land leaves the
    // piece beneath the parent it named for the rest of the runtime's life.
    this.#demandRootChainFor(
      resultCell.getAsNormalizedFullLink().id,
      options.parentPieceRootId,
    );
    let installedCancel: Cancel | undefined;
    let cancelDeferredStart: Cancel | undefined;
    if (needsStart) {
      if (
        tx.tx.immediate === true &&
        (tx.tx as { deferRunnerStartUntilCommit?: boolean })
            .deferRunnerStartUntilCommit === true
      ) {
        cancelDeferredStart = this.#startAfterSuccessfulCommit(
          tx,
          resultCell,
          pattern,
          options,
        );
      } else {
        installedCancel = this.#startWithTx(
          tx,
          resultCell,
          pattern,
          options,
        );
      }
    }

    if (!retain) {
      // A release rather than `stop()`, which would also retire every start
      // still resolving and release the documents nothing reads, neither of
      // which belongs to provisioning a child. A scoped program's start hands
      // back no registration, and a release naming none still stops the
      // shared one.
      cancelDeferredStart?.();
      if (needsStart) this.#releaseUnownedChild(resultCell, installedCancel);
      return { resultCell };
    }

    // The setup writes are staged in this transaction; the registration is
    // not, so a transaction that does not become durable would otherwise leave
    // a piece running over writes that never landed. A stale basis is the
    // exception: the re-run that follows reuses what is already there. A wave
    // withdrawing the transaction after accepting it releases the registration
    // too, because the runs of its nodes are withdrawn with the transaction and
    // a later setup of the same result starts nothing while it stands. The next
    // run of the result retires a registration left standing.
    if (installedCancel !== undefined) {
      const startedCancel = installedCancel;
      const retire = (reuse: boolean) => {
        if (
          (reuse || !this.releaseChild(resultCell, startedCancel)) &&
          this.#cancels.get(docKey) === startedCancel
        ) {
          this.#registrationsInstalledByRefusedRuns.set(docKey, startedCancel);
        }
      };
      tx.addCommitCallback((settledTx, { error }) => {
        if (error) {
          retire(
            isConflictRejection(error) ||
              isStorageTransactionInconsistent(error),
          );
          return;
        }
        const settlement = waveSettlementOf(settledTx) ?? waveSettlementOf(tx);
        void settlement?.then((verdict) => {
          if (verdict.error) retire(false);
        });
      });
    }

    if (!providedTx) {
      this.#runtime.prepareTxForCommit(tx);
      tx.commit();
    }

    return {
      resultCell,
      installedCancel,
      cancelDeferredStart,
    };
  }

  /**
   * Runs a pattern and returns its reconciled result-cell view.
   *
   * A failure after the setup transaction commits reaches the caller as the
   * failure itself, never wrapped: a receipt is what a wrapper would carry,
   * and this surface asks for none. Callers that classify such a failure by
   * message — `isCfcMigrationRejection` among them — depend on that, so the
   * gate that keeps receipts to the callers who request one is load-bearing
   * for more than the receipt.
   */
  async runSynced(
    resultCell: Cell<any>,
    pattern: Pattern | Module,
    inputs?: any,
    options?: RunSyncedOptions,
  ): Promise<Cell<any>> {
    return (await this.#runSynced(
      resultCell,
      pattern,
      inputs,
      options,
      false,
    )).cell;
  }

  /**
   * Runs a pattern source update and returns its accepted transaction receipt.
   *
   * A resolved call is proof that storage accepted this transaction. Five
   * conditions make that so, and each is enforced here rather than inferred
   * from the caller's options or its runtime, so narrowing one cannot quietly
   * downgrade the receipt into a claim nothing checked:
   *
   * - the operation owns the transaction, so the receipt reports a storage
   *   verdict and never writes merely staged in a caller-owned transaction;
   * - the runtime commits to storage rather than sealing into a wave, where
   *   acceptance means "taken into the wave" and a later withdrawal —
   *   superseded, requeued, lease lost — can undo it. Such a contribution
   *   cannot back a receipt that says `committed`, and waiting for the wave to
   *   settle from inside the action that feeds it can deadlock, so the answer
   *   is a refusal at the boundary rather than a weaker word for durable —
   *   unless the caller asks for a direct commit (`directCommit`), which the
   *   serving loop commits to the store outside the wave, its verdict the
   *   store's own. A flag-ON client speculating installs no destination and
   *   is unaffected; its setup is stamped as bookkeeping, which the overlay
   *   passes through to the real store;
   * - a commit that storage rejects throws an `Error` carrying the
   *   rejection's name, message, and fields, and never falls through to the
   *   post-commit work that a receipt-less run tolerates;
   * - the required source transition appends a fresh revision, so the setup
   *   cannot be elided as a wholly redundant transaction before reaching
   *   storage;
   * - a setup that recorded no pattern pointer throws, because a receipt
   *   naming no pattern is not a receipt.
   *
   * @throws PatternSetupPostCommitError when the transaction commits and the
   * work that refreshes the running piece then fails, the commit of the setup
   * writes of a graph the call starts included (see `startWithCommit()`). Its
   * `.commit` is the accepted transaction's receipt and its `.cause` the
   * later failure.
   */
  async runSyncedWithCommit(
    resultCell: Cell<any>,
    pattern: Pattern | Module,
    inputs: any,
    options: RunSyncedWithCommitOptions,
  ): Promise<RunSyncedCommitResult<any>> {
    if (cellTx(resultCell)?.status().status === "ready") {
      throw new Error(
        "a committed pattern setup receipt requires an unbound result cell",
      );
    }
    // A fast refusal. The condition is asked again inside the transaction,
    // which is where it decides anything: a destination installed while the
    // synchronization below is in flight would pass this check and still seal
    // the transaction the receipt would describe.
    if (
      this.#runtime.sealDestinationInstalled && options.directCommit !== true
    ) {
      throw new Error(SEALING_RECEIPT_REFUSAL);
    }
    if (options.pieceSourceTransition === undefined) {
      // TypeScript callers cannot omit this, but the runtime boundary is also
      // used from JavaScript. Without a fresh revision a redundant setup can
      // be elided locally and would mint a receipt for a commit storage never
      // saw, so fail closed rather than relying on a caller's discipline.
      throw new Error(
        "a committed pattern setup receipt requires a fresh source transition",
      );
    }
    const result = await this.#runSynced(
      resultCell,
      pattern,
      inputs,
      options,
      true,
    );
    // Under `requireCommit` the helper has two exits: it throws, or it issues
    // a receipt. The check above is what rules out the third — the staging
    // path, which commits nothing — and it holds for the whole call rather
    // than only at entry: a cell's `tx` is readonly and `withTx()` yields a
    // different cell, so this one cannot acquire a transaction along the way,
    // and `ready` is a transaction's initial state, which `pending` and `done`
    // follow but never precede.
    return { cell: result.cell, commit: result.commit! };
  }

  /**
   * Helper for `runSynced()` and `runSyncedWithCommit()`.
   *
   * `requireCommit` is what separates them. It makes an owned transaction
   * mandatory, turns a rejected commit and a pointer-less setup into throws,
   * and is the only condition under which a receipt is issued at all — so a
   * receipt-less caller cannot receive a `PatternSetupPostCommitError` that
   * hides its failure's own type behind a wrapper.
   */
  async #runSynced(
    resultCell: Cell<any>,
    pattern: Pattern | Module,
    inputs: any,
    options: RunSyncedOptions | undefined,
    requireCommit: boolean,
  ): Promise<{
    cell: Cell<any>;
    commit?: PatternSetupCommitReceipt;
  }> {
    if (pattern === undefined) {
      // TypeScript callers cannot omit this, but the runtime boundary is also
      // used from JavaScript. A missing pattern is first read deep in the
      // pre-sync, where it surfaces as a `TypeError` naming a property rather
      // than the argument, so fail closed here, at the one point both public
      // entry points pass through, before any work is done.
      throw new Error("a synced run requires a pattern");
    }
    // A run asks for the piece, whether or not it finds it running.
    this.#transientStarts.delete(this.#getDocKey(resultCell));
    // A module runs as the one-node pattern `run()` wraps it in, and the
    // pre-sync names what that node reads: `inputs` under the module's
    // argument schema.
    const presyncPattern = this.#resolveToPattern(pattern);
    const identity = options?.scopeKeyIdentity;
    await syncCellForIdentity(resultCell, identity);

    const synced = await this.#syncCellsForRunningPattern(
      resultCell,
      presyncPattern,
      inputs,
      identity ?? cellScopeKeyIdentity(resultCell),
    );

    const transition = options?.pieceSourceTransition;
    const candidateRef = this.#runtime.patternManager.getArtifactEntryRef(
      pattern,
    );
    if (transition !== undefined) {
      // Applying the transition verifies the current and the candidate source
      // closures synchronously, inside the setup transaction.
      await this.#runtime.patternManager.prepareSourceClosureVerification(
        resultCell.space,
        [
          transition.expected.pattern.identity,
          ...(candidateRef === undefined ? [] : [candidateRef.identity]),
        ],
      );
    }
    const sourceUpdate = transition?.baseline.kind === "retain" && candidateRef
      ? await this.#runtime.patternManager.prepareSourceUpdate(
        resultCell.space,
        transition.expected.pattern.identity,
        candidateRef.identity,
        getPieceSourceRecord(
          resultCell,
          transition.expected.pattern.identity,
        ),
      )
      : undefined;

    // Run the pattern.
    //
    // If the result cell has a transaction attached, and it is still open,
    // we'll use it for all reads and writes as it might be a pending read.
    //
    // TODO(seefeld): There is currently likely a race condition with the
    // scheduler if the transaction isn't committed before the first functions
    // run. Though most likely the worst case is just extra invocations.
    const givenTx = cellTx(resultCell)?.status().status === "ready" &&
      cellTx(resultCell);
    let setupRes: SetupResult<any> | undefined;
    let commit: PatternSetupCommitReceipt | undefined;
    let committedTx: IExtendedStorageTransaction | undefined;
    const assertExpectedPatternIdentity = (
      cell: Cell<any>,
    ): void => {
      const expected = options?.expectedPatternIdentity;
      if (!expected) return;
      // A keyless piece's pointer is session-side (the never-durable
      // contract), so the currency check reads through the session map when
      // the durable meta is absent.
      const current = getPatternIdentityRef(cell) ??
        this.#sessionPatternPointer(cell);
      if (
        current === undefined ||
        patternIdentityKey(current) !== patternIdentityKey(expected)
      ) {
        throw new PieceSourceMovedError();
      }
    };
    if (givenTx) {
      this.#callerOwnedSetupTransactions.add(givenTx);
      this.#noteAskingSetupTransaction(givenTx, options?.runtimeStarted);
      if (sourceUpdate !== undefined) {
        throw new Error(
          "source update authority requires an owned setup transaction",
        );
      }
      // If tx is given, i.e. result cell was part of a tx that is still open,
      // caller manages retries
      assertExpectedPatternIdentity(resultCell.withTx(givenTx));
      setupRes = this.#setupInternal(
        givenTx,
        pattern,
        inputs,
        resultCell.withTx(givenTx),
        {
          patternRepository: options?.patternRepository,
          pieceSourceTransition: options?.pieceSourceTransition,
          validateCurrentArgument: options?.validateCurrentArgument,
          validateArgumentLinks: options?.validateArgumentLinks,
          attributeInitialization: options?.attributeInitialization,
        },
      );
    } else {
      const outcome = await this.#runtime.editWithRetry(
        (tx) => {
          // The attempt that commits is the last one this callback sees, so
          // the receipt below names the commit it produced.
          committedTx = tx;
          // Receipts and source-update authority require this transaction's
          // durable acceptance, which a direct commit supplies and a seal
          // into the wave does not. Check each attempt because a seal
          // destination can be installed during synchronization or between
          // retries.
          if (
            (requireCommit || sourceUpdate !== undefined) &&
            this.#runtime.sealDestinationInstalled &&
            options?.directCommit !== true
          ) {
            throw new Error(
              requireCommit
                ? SEALING_RECEIPT_REFUSAL
                : SEALING_SOURCE_UPDATE_REFUSAL,
            );
          }
          // runSynced's own setup tx (async surface, e.g. compileAndRun's
          // continuation on a served run): no scheduler run around it;
          // bookkeeping per serving-loop.md §3d.
          //
          // The kind also decides where this transaction lands. Under
          // experimental server execution a derivation or event-handler run is
          // diverted into the speculation overlay, whose acceptance is a seal
          // that a later withdrawal can undo; bookkeeping commits to storage.
          // A receipt minted from an overlay seal would claim durability it
          // does not have, so re-stamping this one is not a naming change.
          if (identity !== undefined) tx.tx.scopeKeyIdentity = identity;
          this.#runtime.stampServerRun(tx, {
            actionId: `piece-run-synced/${resultCell.sourceURI}`,
            kind: "bookkeeping",
            ...(options?.directCommit === true ? { directCommit: true } : {}),
            ...(identity === undefined ? {} : { scopeKeyIdentity: identity }),
          });
          if (options?.cfcTrustSnapshot !== undefined) {
            setCfcTrustSnapshot(tx, options.cfcTrustSnapshot);
          }
          assertExpectedPatternIdentity(resultCell.withTx(tx));
          this.#noteAskingSetupTransaction(tx, options?.runtimeStarted);
          return this.#setupInternal(
            tx,
            pattern,
            inputs,
            resultCell.withTx(tx),
            {
              patternRepository: options?.patternRepository,
              pieceSourceTransition: options?.pieceSourceTransition,
              sourceUpdate,
              validateCurrentArgument: options?.validateCurrentArgument,
              validateArgumentLinks: options?.validateArgumentLinks,
              attributeInitialization: options?.attributeInitialization,
            },
          );
        },
        undefined,
        { sourceUpdate },
      );
      if (outcome.error) {
        const error = outcome.error;
        if (
          error.name === "StorageTransactionAborted" &&
          error.message.startsWith("editWithRetry action threw:") &&
          error.reason instanceof Error
        ) {
          throw error.reason;
        }
        // A caller owed a receipt is owed the storage verdict too: continuing
        // here would run the post-commit work over a setup storage refused and
        // then report no receipt for it. The identity arm below predates the
        // receipt and covers its own callers; neither subsumes the other.
        //
        // A verdict that is a plain `Result` object goes out as an `Error`
        // carrying its name, message, and fields: thrown as it stands it
        // fails every `instanceof Error` check on the way up and renders as
        // `[object Object]`, its message discarded. One that is already an
        // `Error`, a precondition failure among them, goes out as itself, so
        // its identity, stack, and `cause` survive.
        if (requireCommit || options?.expectedPatternIdentity) {
          throw error instanceof Error ? error : toThrowable(error);
        }
        logger.error("pattern-setup-error", "Error setting up pattern", error);
        setupRes = undefined;
      } else {
        setupRes = outcome.ok;
        // Only a caller that asked for a receipt gets one, and that decides
        // more than the return value: the receipt is what the post-commit
        // wrapper below carries, so withholding it here is what keeps
        // `runSynced`'s failures unwrapped for the callers that read their
        // messages. Minting unconditionally would wrap those failures in a
        // type whose message names none of them.
        if (requireCommit) {
          const patternRef = setupRes.patternRef;
          // deno-coverage-ignore-start -- every caller passes a pattern
          if (patternRef === undefined) {
            // `#setupInternal()` returns without a pointer when it resolves no
            // pattern at all. A caller passing one cannot reach that, so this
            // guards the type's edge rather than a live path — and it fails
            // loudly instead of minting a receipt that names nothing.
            throw new Error(
              "the pattern setup committed without recording a pattern identity",
            );
          }
          // deno-coverage-ignore-stop
          // Recorded on the transaction at its verdict, before the commit
          // promise resolved, so a resolved commit carries it; like the
          // pointer above, a missing seq is the type's edge and fails loudly
          // rather than minting a receipt that names no commit.
          const seq = committedTx?.committedSeq?.(resultCell.space);
          if (seq === undefined) {
            throw new Error(
              "the pattern setup committed without recording its store seq",
            );
          }
          commit = { pattern: patternRef, space: resultCell.space, seq };
        }
      }
    }

    try {
      // If a new pattern was specified, make sure to sync any new cells
      if (pattern || !synced) {
        if (givenTx) {
          await this.#syncCellsForRunningPattern(resultCell, presyncPattern);
        } else {
          await this.#prepareCellsForRunningPattern(
            resultCell,
            presyncPattern,
            undefined,
            identity === undefined ? {} : { identity },
          );
        }
      }

      if (setupRes?.needsStart && options?.start !== false) {
        if (givenTx) {
          this.#startWithTx(
            givenTx,
            resultCell.withTx(givenTx),
            setupRes.pattern,
          );
        } else {
          // The setup commit can be superseded while dependency sync is in
          // flight. Resolve startup from the current durable pattern pointer so
          // a stale caller can never instantiate its old candidate while
          // recording a newer identity as current.
          await resultCell.sync();
          // A receipt's caller is told whether the piece it started is
          // running, which takes the start's own commit landing too.
          if (requireCommit) await this.startWithCommit(resultCell);
          else await this.start(resultCell);
        }
      }

      // A concurrent source update can supersede this caller after its setup
      // commit but before its post-commit dependency sync settles. Return a view
      // typed by the pattern that is actually durable now, not by this caller's
      // stale candidate.
      let currentRef = getPatternIdentityRef(resultCell);
      while (currentRef !== undefined) {
        const loadedRef = currentRef;
        // A direct commit's caller answers for what it seals into the
        // serving wave, so the load repairs no cache on its behalf.
        const currentPattern = await this.#runtime.patternManager
          .loadPatternByIdentity(
            loadedRef.identity,
            loadedRef.symbol,
            resultCell.space,
            { repairCache: options?.directCommit !== true },
          );
        currentRef = getPatternIdentityRef(resultCell);
        if (
          currentRef !== undefined &&
          patternIdentityKey(currentRef) !== patternIdentityKey(loadedRef)
        ) {
          continue;
        }
        if (
          currentRef === undefined || currentPattern?.resultSchema === undefined
        ) {
          return {
            cell: resultCell,
            ...(commit === undefined ? {} : { commit }),
          };
        }
        return {
          cell: resultCell.asSchema(currentPattern.resultSchema),
          ...(commit === undefined ? {} : { commit }),
        };
      }
      return {
        cell: pattern?.resultSchema !== undefined
          ? resultCell.asSchema(pattern.resultSchema)
          : resultCell,
        ...(commit === undefined ? {} : { commit }),
      };
    } catch (error) {
      if (commit !== undefined) {
        throw new PatternSetupPostCommitError(commit, error);
      }
      throw error;
    }
  }

  /**
   * Returns the per-scope-_instance_ key under which this runner tracks
   * `cell`'s document (`key-vocabulary.md` §1 site 2): two instances of one doc
   * may resolve to different patterns, so the key carries the shared scope key,
   * resolved against the runtime's own session (the OFF arm's one identity).
   */
  #getDocKey(cell: Cell<any>): `${MemorySpace}/${ScopeKey}/${URI}` {
    const { space, id, scope } = cell.getAsNormalizedFullLink();
    return `${space}/${
      resolveScopeKey(scope, this.#runtime.scopeKeyIdentity)
    }/${id}`;
  }

  /** Addresses setup evidence in the same instance as the caller's writes. */
  #getSetupKey(cell: Cell<unknown>): `${MemorySpace}/${ScopeKey}/${URI}` {
    if (
      !this.#runtime.servingPosture ||
      !this.#runtime.experimental.serverExecution
    ) {
      return this.#getDocKey(cell);
    }
    const { space, id, scope } = cell.getAsNormalizedFullLink();
    const identity = cellScopeKeyIdentity(cell) ??
      this.#runtime.scopeKeyIdentity;
    return `${space}/${resolveScopeKey(scope, identity)}/${id}`;
  }

  /**
   * Reports a piece-start setup/instantiation commit failure. Such a commit
   * is fire-and-forget by design but NEVER silent — loud in every arm, and
   * handed to the serving runtime's installed observer (the SpaceServer
   * counts it into serving-loop.md §7's structureLoadFailures, or, where the
   * start refused a piece whose state moved, its structureLoadRefused).
   * Returns the failure it reported, which an instantiation's settlement
   * resolves to.
   */
  #reportPieceStartCommitFailure(
    actionId: string,
    error: unknown,
  ): PieceStartCommitFailure {
    // A refusal is the start's verdict rather than a failure to load, and
    // was logged where it was made (`#pieceStateMoved()`).
    const refused = error instanceof PieceStateMovedError;
    if (!refused) {
      logger.error("piece-start-commit-failed", () => [
        `piece-start commit ${actionId} failed; the started graph's setup ` +
        "writes did not land (stage P2-F, F1)",
        error,
      ]);
    }
    try {
      this.#runtime.pieceStartCommitFailureObserver?.({
        actionId,
        error,
        ...(refused && { refused }),
      });
    } catch (observerError) {
      logger.warn("piece-start-commit-observer-failed", () => [
        "pieceStartCommitFailureObserver threw",
        observerError,
      ]);
    }
    return { actionId, error };
  }

  /**
   * The `system:` origin a child instantiated under `parent` claims, or
   * `undefined` when it claims none.
   *
   * A child claims one when the piece it is instantiated under follows a
   * `system:` origin and the child's module is one the runtime fetched from
   * the deployment's patterns route as part of that program — the same
   * ground on which the runtime claims the `system:` ref for the surfaces it
   * instantiates itself (`docs/specs/piece-source-lifecycle.md`, "Origins").
   * The caller asks only for a child in a space of its own.
   * Both halves are required: the module's name alone is author-controlled
   * (a locally compiled program may call a file anything), and it is the
   * followed parent that says the name was a route the runtime resolved.
   *
   * The parent is the piece a handler belongs to as much as the piece a
   * nested node sits in: a handler's result pattern runs into a receipt
   * cell that records no origin, so the search walks the demand-root chain
   * that receipt was started under.
   */
  #childSystemOrigin(
    tx: IExtendedStorageTransaction,
    parent: Cell<unknown>,
    child: Pattern | Module,
  ): string | undefined {
    const sourcePath = getPatternSourcePath(child);
    if (
      sourcePath === undefined || !sourcePath.startsWith(PATTERNS_ROUTE_PREFIX)
    ) {
      return undefined;
    }
    if (this.#ancestorSystemOrigin(tx, parent) === undefined) return undefined;
    return systemPatternSource(sourcePath.slice(PATTERNS_ROUTE_PREFIX.length));
  }

  /**
   * Helper for {@link Runner.#childSystemOrigin}, which finds the `system:`
   * origin `cell` or the nearest piece root it was started under records.
   */
  #ancestorSystemOrigin(
    tx: IExtendedStorageTransaction,
    cell: Cell<unknown>,
  ): string | undefined {
    const { space, id } = cell.getAsNormalizedFullLink();
    const roots = (this.#demandRootChains.get(id) ?? []).filter((rootId) =>
      rootId !== id
    );
    for (const rootId of [id, ...roots]) {
      const candidate = rootId === id
        ? cell.withTx(tx)
        : this.#runtime.getCellFromLink(
          { id: rootId as URI, space, path: [] },
          undefined,
          tx,
        );
      const origin = getPatternSource(candidate);
      if (origin === undefined) continue;
      // A `system:` ref can name a pattern by a key it had before it moved,
      // and still names a system pattern. A rooted path from before the
      // scheme existed does not count.
      const ref = origin.startsWith(SYSTEM_PATTERN_SOURCE_SCHEME)
        ? normalizePatternSource(origin)
        : origin;
      if (classifyPieceOriginString(ref).kind === "system") return ref;
    }
    return undefined;
  }

  /**
   * The demand-root chain of each piece root this runtime has started or been
   * asked about: the roots of every piece that instantiated it, and itself
   * last. A chain only grows. A piece started alone, as one a client navigates
   * to is, keeps the enclosing roots an earlier start gave it, and a start
   * beneath another piece adds that piece's chain.
   *
   * Each array is handed out as the chain itself and grows in place
   * (`#demandRootChainFor()`), so that whatever holds one reads the chain as
   * it stands.
   *
   * Nothing removes an entry, a stopped piece's included, so the map holds
   * one short array for each piece the runtime has started, for as long as
   * the runtime lives.
   */
  #demandRootChains = new Map<string, string[]>();

  /**
   * Returns the demand-root chain of the piece rooted at `id`, after adding
   * to it the chain of `parentPieceRootId` where that names another piece.
   *
   * The array returned is the runner's own, and later calls add to it. The
   * observation identity of each of the piece's nodes and handlers holds it
   * (`SchedulerObservationIdentity.demandRootIds`), so a root added here is a
   * demand root of every one of them, registered already or not. Every piece
   * whose chain names `id` is beneath the same new roots, and its chain gains
   * them too. Where the chain of a piece that may already run grew, the
   * scheduler files its nodes under the new roots, and re-arms them where a
   * new root has a demander (`Scheduler.noteDemandRootsExtended()`). A piece
   * named as its own parent, or as a parent of a piece above it, gains
   * nothing: a chain holds each root once.
   *
   * Adding to a chain that existed walks every chain the runner holds, so it
   * costs the number of pieces the runtime has started, once for each time a
   * piece that was started without an enclosing piece gains one. A start that
   * names roots the chain already holds returns before the walk.
   */
  #demandRootChainFor(
    id: string,
    parentPieceRootId?: string,
  ): readonly string[] {
    let chain = this.#demandRootChains.get(id);
    const known = chain !== undefined;
    if (chain === undefined) {
      chain = [id];
      this.#demandRootChains.set(id, chain);
    }
    if (parentPieceRootId === undefined || parentPieceRootId === id) {
      return chain;
    }
    const parentChain = this.#demandRootChainFor(parentPieceRootId);
    // Every chain that names this piece holds this piece's whole chain, so
    // one that lacks nothing here leaves nothing to add anywhere. This is
    // the usual case for a start that names a parent the piece already has.
    if (parentChain.every((root) => chain.includes(root))) return chain;
    if (!known) {
      // No chain names a piece that has none of its own, and it has no nodes
      // yet, so there is nothing beneath it to extend or to re-arm.
      for (const root of parentChain) {
        if (root !== id) chain.splice(chain.length - 1, 0, root);
      }
      return chain;
    }
    const gained = parentChain.filter((root) => !chain.includes(root));
    for (const roots of this.#demandRootChains.values()) {
      if (!roots.includes(id)) continue;
      for (const root of gained) {
        if (!roots.includes(root)) roots.splice(roots.length - 1, 0, root);
      }
    }
    this.#runtime.scheduler.noteDemandRootsExtended(id, gained);
    return chain;
  }

  /**
   * Returns the scheduler observation identity for a piece's result cell.
   * Pattern readers subscribe with this so the timing shapers can group and
   * rate-cap a pattern's wakes; without it, cell-flip shaping silently does not
   * apply to the piece. Its `pieceId` and owner space are derived purely from
   * the result cell, so they are available even when scheduler state is not
   * rehydrated. The pieceId bucket is per scope INSTANCE (key-vocabulary.md
   * §5's serving-identity sites): name-keyed buckets collapse shaper groups and
   * rate caps across principals — cross-principal budget consumption, and a
   * timing channel correlating one principal's activity with another's wakes.
   * Resolved against the runtime's own identity; partition-unchanged at
   * cardinality 1 (key-vocabulary.md §2 — the resolver also gives a scope-less
   * link the `space` key, the same instance by definition).
   */
  #schedulerObservationIdentity(
    resultCell: Cell<any>,
    parentPieceRootId?: string,
  ) {
    const { space, id, scope } = resultCell.getAsNormalizedFullLink();
    return {
      pieceId: `${
        resolveScopeKey(scope, this.#runtime.scopeKeyIdentity)
      }:${id}`,
      ownerSpace: space,
      // The RAW root doc id, un-prefixed, for the per-(action × instance) run
      // supply: the scheduler resolves this piece's demanded instances through
      // it.
      pieceRootId: id,
      // Plus the ancestor roots that instantiated it — a nested piece is
      // demanded through the outer piece the client watches. The chain
      // itself, so that a root a later start adds is one of this node's.
      demandRootIds: this.#demandRootChainFor(id, parentPieceRootId),
    };
  }

  #schedulerRehydrationOptions(
    resultCell: Cell<any>,
    awaitSync?: boolean,
    parentPieceRootId?: string,
  ): SchedulerRehydrationSubscriptionOptions {
    const { space } = resultCell.getAsNormalizedFullLink();
    const observationIdentity = this.#schedulerObservationIdentity(
      resultCell,
      parentPieceRootId,
    );
    // Actions always re-run on resume. When resuming from a synced state,
    // hold the initial run until the space is synced so re-derivations read
    // confirmed-loaded inputs.
    return {
      observationIdentity,
      ...(awaitSync ? { awaitSyncBeforeInitialRun: { space } } : {}),
    };
  }

  /**
   * Loads the stored argument and what a setup staged over it reads of the
   * documents it links to, and returns a transaction guard for that state.
   * The argument document is named root-only: the meta link carries the
   * pattern's authored schema, and what the nodes read through the document
   * is named by their plans. Setup's proof that a supplied link stays
   * compatible reads each linked document and the result document of the
   * piece that owns it, so those are named root-only too, the owner through
   * the `result` backlink the linked document carries.
   */
  async syncStoredSetupArgument(
    resultCell: Cell<unknown>,
  ): Promise<(candidate: Cell<unknown>) => boolean> {
    await resultCell.sync();
    const argumentLink = getMetaLink(resultCell, "argument");
    if (argumentLink === undefined) {
      return (candidate) => getMetaLink(candidate, "argument") === undefined;
    }

    const argumentCell = this.#runtime.getCellFromLink({
      ...argumentLink,
      schema: undefined,
    });
    await argumentCell.sync();
    const argumentValue = argumentCell.getRawUntyped();
    await this.#syncStoredArgumentLinkTargets(argumentCell);
    return (candidate) => {
      const candidateLink = getMetaLink(candidate, "argument");
      if (
        candidateLink === undefined ||
        !areNormalizedLinksSame(candidateLink, argumentLink)
      ) {
        return false;
      }
      const candidateArgument = this.#runtime.getCellFromLink(
        candidateLink,
        undefined,
        cellBinding(candidate),
      );
      return valueEqualByWalk(
        candidateArgument.getRawUntyped(),
        argumentValue,
      );
    };
  }

  /**
   * Names, root-only, each document in the space and scope of the stored
   * argument at `argumentCell` that the argument links to directly, and the
   * result document of the piece that owns each, reached through the `result`
   * backlink the linked document carries once it is local. Setup's proof that
   * a supplied link stays compatible reads both, a setup re-staging the
   * argument under another pattern's schema reads each linked document to
   * judge the slot holding the link, and the gate that decides whether a run
   * over a stored piece must name its family first probes them. A link into
   * another space or scope is left unnamed: setup judges it as a link without
   * reading what it reaches, which is another piece's or another audience's
   * data, and the reads that follow it load it. `argumentCell` is local
   * already. The argument and each linked document are read, and named, as
   * `identity`, so a scoped argument is read in the instance that identity's
   * setup reads.
   *
   * With `schema`, the schema setup validates the argument under, a link at a
   * position that schema declares opaque is left unnamed too: the pattern
   * holds it as a reference it does not read through, and setup judges it as
   * a link. A resume passes the schema of the pattern it starts; a setup that
   * stages the argument under another pattern's schema passes none, since the
   * slot it judges may not be opaque there.
   */
  async #syncStoredArgumentLinkTargets(
    argumentCell: Cell<unknown>,
    identity?: ScopeKeyIdentity,
    schema?: JSONSchema,
  ): Promise<void> {
    const home = argumentCell.getAsNormalizedFullLink();
    const targets: Cell<unknown>[] = [];
    // The schema at a path keeps a reference it ends on, and names its
    // definitions by the root's.
    const declaredOpaque = (path: readonly string[]): boolean =>
      schema !== undefined &&
      declaresOpaqueReference(
        ContextualFlowControl.getSchemaAtPath(schema, [...path]),
        isObjectOrArray(schema) ? schema.$defs : undefined,
      );
    const collect = (value: unknown, path: readonly string[]): void => {
      const link = parseLink(value, argumentCell);
      if (link !== undefined) {
        if (
          link.space === home.space &&
          (link.scope ?? "space") === (home.scope ?? "space") &&
          !declaredOpaque(path)
        ) {
          targets.push(
            this.#runtime.getCellFromLink({ ...link, schema: undefined }),
          );
        }
        return;
      }
      // TODO(danfuzz): the walk stops at a `FabricSpecialObject`, so a link
      // inside a `FabricInstance` held in the stored argument is never named
      // here, and setup's proof over it reads a cold document.
      if (!isKeyableObjectOrArray(value)) return;
      for (const key in value) collect(value[key], [...path, key]);
    };
    collect(
      argumentCell.withTx(this.#familyReadTx(identity)).getRawUntyped(),
      [],
    );
    const syncNamed = (cells: readonly Cell<unknown>[]): Promise<void> =>
      Promise.all(
        cells.map((cell) =>
          this.#syncFamilyCell(cell, identity).catch((error) => {
            logger.warn("stored-argument-links", () => [
              "a document the stored argument links to did not sync",
              error,
            ]);
          })
        ),
      ).then(() => {});
    await syncNamed(targets);
    const owners: Cell<unknown>[] = [];
    const ownerTx = this.#familyReadTx(identity);
    for (const target of targets) {
      const owner = getMetaLink(target.withTx(ownerTx), "result");
      if (owner !== undefined) {
        owners.push(
          this.#runtime.getCellFromLink({ ...owner, schema: undefined }),
        );
      }
    }
    await syncNamed(owners);
  }

  /**
   * Names what a setup or start of `pattern` over the stored piece at
   * `resultCell` reads and writes: the result document, the argument
   * document, what the pattern's nodes read through them, and the cells the
   * pattern owns. The store delivers none of these with the result document,
   * and a write to a document this replica has not loaded replaces the
   * document the store holds, so a caller staging a setup over a stored piece
   * names its family first. Resolves once the documents have arrived.
   */
  syncStoredPieceCells(
    resultCell: Cell<any>,
    pattern: Pattern | Module,
  ): Promise<void> {
    return this.#syncCellsForRunningPattern(
      resultCell,
      this.#resolveToPattern(pattern),
    ).then(() => {});
  }

  /**
   * `isCurrent`, narrowed to this runner's lifecycle epoch as it stands now
   * and to an open write path: a preparation that outlives either writes
   * nothing more.
   */
  #currentWithinLifecycle(isCurrent?: () => boolean): () => boolean {
    const epoch = this.#lifecycleEpoch;
    return () =>
      epoch === this.#lifecycleEpoch &&
      !this.#runtime.writeTeardownSignal.aborted &&
      (isCurrent?.() ?? true);
  }

  /**
   * Loads a run's dependencies and fills absent actor instances of defaults
   * that an accepted setup already declared. The seeds of one piece instance
   * share a transaction, and instances keep separate ones: binding the
   * piece's other values must not label a constant default with their
   * confidentiality, nor can one piece's seed label another piece's. Within an
   * instance every seed derives from the same reads (the pointer, the
   * manifest, the root read once), and no seed reads another seed's value,
   * so one transaction per instance labels each seed as its own would — and
   * costs one commit per piece start instead of one per defaulted cell,
   * which on a fresh session is every session-scoped cell the piece owns.
   * Returns whether every eligible default was verified or seeded; a stale
   * declaration must not stand in for completed preparation in the run cache.
   */
  async #prepareCellsForRunningPattern(
    resultCell: Cell<any>,
    pattern: Pattern,
    inputs?: any,
    options: {
      identity?: ScopeKeyIdentity;
      isCurrent?: () => boolean;
      onSyncError?: (error: unknown) => void;
      allowReadOnly?: boolean;
    } = {},
  ): Promise<boolean> {
    const sourceIdentity = options.identity ??
      cellScopeKeyIdentity(resultCell);
    const identity = sourceIdentity === undefined
      ? undefined
      : { ...sourceIdentity };
    const isCurrent = this.#currentWithinLifecycle(options.isCurrent);
    const instances: ResumePatternInstance[] = [];
    try {
      await this.#syncCellsForRunningPattern(
        resultCell,
        pattern,
        inputs,
        identity,
        instances,
      );
    } catch (error) {
      if (options.onSyncError === undefined) throw error;
      options.onSyncError(error);
      return false;
    }
    return await this.#seedOwedDefaults(instances, identity, isCurrent, {
      allowReadOnly: options.allowReadOnly,
    });
  }

  /**
   * Returns whether `identity`, the actor a seed or a start runs under, is no
   * actor at all on this serving runtime: absent, or the runtime's own
   * session, which is where a transaction naming no actor resolves.
   */
  #isServingOwnIdentity(identity: ScopeKeyIdentity | undefined): boolean {
    if (identity === undefined) return true;
    const own = this.#runtime.scopeKeyIdentity;
    return identity.principal === own.principal &&
      identity.sessionId === own.sessionId;
  }

  /**
   * Fills the actor instances of the defaults `instances` declare at a scope
   * narrower than that of the instance's result, each in a transaction of
   * its own (`#prepareCellsForRunningPattern` says why), under `identity`
   * and while `isCurrent` holds: an absent instance takes the whole default,
   * and one a first write created, carrying no owner link and holding only
   * some fields of an object default, takes the rest. With `options.only`,
   * fills only the cells whose doc ids it holds. Returns whether every one
   * was verified or seeded.
   *
   * A serving runtime fills no instance of its own. Its starts name no actor,
   * and a seed under its own session would be one no viewer ever reads: the
   * service's session is nobody's, and each new serving runtime has a new one,
   * so every start would seed every started piece's defaults again. Identity
   * arrives with the work (protocol.md, "Server-side runs never derive
   * identity from their own session"), and a demander's instances come from
   * the arrival seed (scopes.md). Readers of an unseeded instance see the
   * schema default.
   *
   * On a serving runtime a seed seals into the open wave, which can still
   * drop it: a viewer's first write that the replica had not taken when the
   * seed probed is admitted first, and the seed's create of the instance
   * would land over it (`conflictsFor` in wave.ts). A dropped seed runs
   * once more against the viewer's instances loaded fresh, and fills the
   * default under what the viewer wrote (`#seedAgainIfDropped`). With
   * `options.retryDropped` false, a drop is reported and not retried. A seed
   * that is lost for good, which this method already reported as done, calls
   * `options.onLost`.
   */
  async #seedOwedDefaults(
    instances: readonly ResumePatternInstance[],
    identity: ScopeKeyIdentity | undefined,
    isCurrent: () => boolean,
    options: {
      allowReadOnly?: boolean;
      only?: ReadonlySet<string>;
      retryDropped?: boolean;
      onLost?: () => void;
    } = {},
  ): Promise<boolean> {
    const { allowReadOnly, only, retryDropped = true, onLost } = options;
    if (this.#runtime.servingPosture && this.#isServingOwnIdentity(identity)) {
      return true;
    }
    let defaultsPrepared = true;
    const readOnlySpaces = new Map<MemorySpace, boolean>();
    for (const instance of instances) {
      const resultLink = instance.resultCell.getAsNormalizedFullLink();
      // The defaults this instance owes: one transaction seeds them all
      // (see the method comment for why one per instance).
      const owed: {
        descriptor: NonNullable<Pattern["derivedInternalCells"]>[number];
        derivedLink: NormalizedFullLink;
        schemaDefault: JSONValue;
      }[] = [];
      for (const descriptor of instance.pattern.derivedInternalCells ?? []) {
        const derivedLink = getDerivedInternalCellLink(
          instance.resultCell,
          descriptor,
        );
        if (scopeRank(derivedLink.scope) <= scopeRank(resultLink.scope)) {
          continue;
        }
        const schemaDefault = isObjectOrArray(descriptor.schema)
          ? descriptor.schema.default
          : undefined;
        if (schemaDefault === undefined) continue;
        if (only !== undefined && !only.has(derivedLink.id)) continue;
        if (!isCurrent()) return false;
        if (allowReadOnly && !this.#runtime.servingPosture) {
          let readOnly = readOnlySpaces.get(derivedLink.space);
          if (readOnly === undefined) {
            const acl = this.#runtime.getCellFromLink<ACL>({
              space: derivedLink.space,
              id: aclDocId(derivedLink.space) as URI,
              path: [],
            });
            await this.#syncFamilyCell(acl, identity);
            const readTx = this.#familyReadTx(identity);
            markDurableReadTx(readTx);
            const principal = this.#runtime.actingPrincipalFor(readTx);
            readOnly = principal !== undefined &&
              spaceReaderRole(acl.withTx(readTx).get(), principal) === "reader";
            readOnlySpaces.set(derivedLink.space, readOnly);
          }
          // A confirmed READ member can resume persisted output and read a
          // schema default without creating an actor instance. Unknown or
          // invalid ACLs supply no exemption from ordinary write checks.
          if (readOnly) {
            defaultsPrepared = false;
            continue;
          }
        }
        owed.push({ descriptor, derivedLink, schemaDefault });
      }
      if (owed.length === 0) continue;
      const owedIds = owed.map(({ derivedLink }) => derivedLink.id);
      // The attempt that committed, whose wave settlement says whether the
      // seed landed.
      let attempt: IExtendedStorageTransaction | undefined;
      const outcome = await this.#runtime.editWithRetry((tx) => {
        attempt = tx;
        if (!isCurrent()) {
          defaultsPrepared = false;
          return;
        }
        if (identity !== undefined) {
          tx.tx.scopeKeyIdentity = identity;
          if (identity.principal !== undefined) {
            setCfcTrustSnapshot(
              tx,
              this.#runtime.trustSnapshotForPrincipal(identity.principal),
            );
          }
        }
        this.#runtime.stampServerRun(tx, {
          actionId: `scoped-default/${owedIds.join(",")}`,
          kind: "bookkeeping",
          ...(identity === undefined ? {} : { scopeKeyIdentity: identity }),
        });
        markScopedDefaultSeed(tx);
        markDurableReadTx(tx);
        const owner = this.#runtime.getCellFromLink(
          resultLink,
          undefined,
          tx,
        );
        const current = getPatternIdentityRef(owner) ??
          this.#sessionPatternPointer(owner);
        const expected = this.#runtime.patternManager.getArtifactEntryRef(
          instance.pattern,
        );
        // A fresh runtime has no pointer for a keyless piece. Its exact
        // accepted manifest still vouches for this descriptor's default;
        // a keyed piece needs its durable pointer as well.
        if (
          (current === undefined && expected !== undefined &&
            !PatternManager.isKeylessPatternIdentity(expected.identity)) ||
          (current !== undefined && (expected === undefined ||
            patternIdentityKey(current) !== patternIdentityKey(expected)))
        ) {
          defaultsPrepared = false;
          return;
        }
        const manifest = convertibleJsFromFabricValue(
          owner.getMetaRaw("internal", {
            meta: ignoreReadForScheduling,
          }),
        );
        let rootRead = false;
        for (const { descriptor, derivedLink, schemaDefault } of owed) {
          const derived = getDerivedInternalCell(owner, descriptor, tx);
          const expectedLink = derived.getAsWriteRedirectLink({
            base: owner,
            includeSchema: true,
          });
          if (
            !Array.isArray(manifest) ||
            !manifest.some((entry) =>
              isObjectOrArray(entry) && "link" in entry &&
              valueEqualByWalk(
                fabricFromConvertibleJsValue(entry.link),
                expectedLink,
              )
            )
          ) {
            defaultsPrepared = false;
            continue;
          }
          // A presence probe, not a read of the value: a sibling already
          // present is skipped, and its value's label must not join the
          // flow this transaction stamps on the seeds it does write — a
          // constant default derives nothing from a value it was seeded
          // beside. Kept out of scheduling and out of CFC taint, as the
          // write-elision probe in pattern-binding.ts is.
          const held = derived.getRawUntyped({
            meta: { ...ignoreReadForScheduling, ...internalVerifierRead },
          });
          // An instance that is present can still owe its initialization. A
          // session's first write can create its instance before any seed
          // reaches it, holding only the fields written and no owner link.
          // The seed then writes the link and fills the default's other
          // fields under it, at any depth, changing none it holds; it writes
          // the link even when no field is missing, so that a later removal
          // of a default field stands. An instance carrying its owner link
          // was initialized by a setup or a seed, and a field missing from
          // it is one its writers removed, so it is left as it is. Which
          // fields are missing decides only what is written into this same
          // instance, so the probes stay out of CFC taint.
          if (
            held !== undefined &&
            derived.getMetaRaw("result", { meta: PRESENCE_PROBE_READ }) !==
              undefined
          ) continue;
          const missing = held === undefined
            ? undefined
            : missingDefaultFields(held, schemaDefault);
          // A default belongs to its owning piece, so it carries the label on
          // the piece's root. The pattern pointer and the manifest read above
          // are members of the piece's document, and reading a member
          // consumes no label, so this read is what brings the root label
          // into the seeds. It is `nonRecursive`, which consumes the root
          // entry alone: the labels on the piece's fields belong to other
          // values, and a constant default does not derive from them. Once
          // per transaction: every seed in it derives from the same root.
          if (!rootRead) {
            tx.readValueOrThrow({ ...resultLink, path: [] }, {
              nonRecursive: true,
              meta: ignoreReadForScheduling,
            });
            rootRead = true;
          }
          // The graph has not enrolled its stores yet. This lazy seed keeps
          // the generic ownership claim and its declaration behavior. The
          // owner link marks the instance initialized, the repaired one
          // included.
          recordRuntimeOwnedStore(tx, owner, derivedLink);
          setResultCell(derived, owner.asSchema(instance.pattern.resultSchema));
          if (missing !== undefined) {
            for (const { path, value: fieldDefault } of missing) {
              const value = fabricFromConvertibleJsValue(fieldDefault);
              let field: Cell<any> = derived;
              for (const key of path) field = field.key(key);
              field.setRawUntyped(value);
              tx.recordCfcWritePolicyInput({
                kind: "initialization",
                mode: "seed",
                target: { ...derivedLink, path },
                value,
              }, runtimeWritePolicyAuthorization);
            }
            continue;
          }
          const value = fabricFromConvertibleJsValue(schemaDefault);
          derived.setRawUntyped(value);
          tx.recordCfcWritePolicyInput({
            kind: "initialization",
            mode: "seed",
            target: { ...derivedLink, path: [] },
            value,
          }, runtimeWritePolicyAuthorization);
        }
      });
      if (outcome.error) {
        throw new Error(
          `Could not initialize scoped defaults ${
            owedIds.join(", ")
          }: ${outcome.error.message}`,
        );
      }
      const settlement = attempt === undefined
        ? undefined
        : waveSettlementOf(attempt);
      if (settlement !== undefined) {
        void this.#seedAgainIfDropped(
          settlement,
          instance,
          owed.map(({ derivedLink }) => derivedLink),
          identity,
          isCurrent,
          { retry: retryDropped, onLost, only },
        );
      }
    }
    return defaultsPrepared;
  }

  /**
   * Seeds `instance`'s defaults for `identity` once more when the wave the
   * seed sealed into dropped it, after loading each owed instance in
   * `owed` fresh, so that the seed reads what a viewer's first write put
   * there and fills the default under it. A seed that is itself the retry
   * reports a second drop rather than trying again. A seed lost for good, by
   * a second drop, a retry that fails or comes back incomplete, or a failed
   * settlement that is no conflict drop, calls `onLost`, so a caller that
   * took the first seal as done can ask again. The retry seeds only the cells
   * in `only` when the first seed was limited to them: a dropped seed of one
   * draft a viewer reached does not seed the drafts it has not.
   */
  async #seedAgainIfDropped(
    settlement: NonNullable<ReturnType<typeof waveSettlementOf>>,
    instance: ResumePatternInstance,
    owed: readonly NormalizedFullLink[],
    identity: ScopeKeyIdentity | undefined,
    isCurrent: () => boolean,
    { retry, onLost, only }: {
      retry: boolean;
      onLost?: () => void;
      only?: ReadonlySet<string>;
    },
  ): Promise<void> {
    const settled = await settlement;
    if (settled.error === undefined) return;
    // Only a conflict drop is worth the one immediate retry, which reads
    // what the conflicting write left. Any other failed settlement, a
    // rejected wave commit among them, still loses the seed.
    if (settled.error.waveWithdrawalCause !== "contribution-dropped") {
      onLost?.();
      return;
    }
    const resultId = instance.resultCell.getAsNormalizedFullLink().id;
    if (!retry) {
      logger.warn("scoped-default-seed-dropped", () => [
        `the retried seed of the defaults the piece at ${resultId} owes was ` +
        "dropped again; its instances read the schema default until a " +
        "later seed",
      ]);
      onLost?.();
      return;
    }
    try {
      for (const link of owed) {
        if (!isCurrent()) return;
        await this.#syncFamilyCell(
          this.#runtime.getCellFromLink(link),
          identity,
        );
      }
      if (!isCurrent()) return;
      const complete = await this.#seedOwedDefaults(
        [instance],
        identity,
        isCurrent,
        {
          retryDropped: false,
          onLost,
          ...(only === undefined ? {} : { only }),
        },
      );
      if (!complete) onLost?.();
    } catch (error) {
      logger.warn("scoped-default-seed-dropped", () => [
        `seeding again the defaults the piece at ${resultId} owes, after ` +
        "the wave dropped the first seed, failed",
        error,
      ]);
      onLost?.();
    }
  }

  /**
   * Pre-syncs what a run of `pattern` on `resultCell` reads before it runs:
   * the result document, what each node's plan names under its read schema,
   * and the cells the pattern owns; on a fresh run the plans bind against an
   * immutable stand-in holding `inputs`. Resolves to whether the plans ran.
   * A syncer a test supplied wraps the whole step.
   */
  #syncCellsForRunningPattern(
    resultCell: Cell<any>,
    pattern: Pattern,
    inputs?: any,
    identity = cellScopeKeyIdentity(resultCell),
    preparedInstances?: ResumePatternInstance[],
  ): Promise<boolean> {
    const capturedIdentity = identity === undefined
      ? undefined
      : { ...identity };
    const sync: DependencySync = async (resultCell, pattern, inputs) => {
      const syncStart = performance.now();
      try {
        return await this.#syncCellsForRunningPatternInner(
          resultCell,
          pattern,
          inputs,
          capturedIdentity,
          preparedInstances,
        );
      } finally {
        // Resume-boot decomposition: this is the dependency pre-sync a fresh
        // runtime pays before wiring a stored piece back up. Recorded under
        // the runner timing stats (they record even when the logger is
        // disabled) so load summaries can attribute slow storage-resume
        // boots.
        logger.timeDetailed(
          () => resultCell.getAsNormalizedFullLink().id,
          syncStart,
          "start",
          "syncCellsForRunningPattern",
        );
      }
    };
    const syncer = this.#dependencySyncer;
    return syncer === undefined
      ? sync(resultCell, pattern, inputs)
      : syncer(resultCell, pattern, inputs, sync);
  }

  /** Helper for `#syncCellsForRunningPattern()`, which does the syncing. */
  async #syncCellsForRunningPatternInner(
    resultCell: Cell<any>,
    pattern: Pattern,
    inputs?: any,
    identity?: ScopeKeyIdentity,
    preparedInstances?: ResumePatternInstance[],
  ): Promise<boolean> {
    const resultSyncStart = performance.now();
    await this.#syncFamilyCell(resultCell, identity);
    if (cellTx(resultCell)?.status().status !== "ready") {
      resultCell = resultCell.withTx(this.#familyReadTx(identity));
    }
    logger.time(resultSyncStart, "start", "resumeResultSync");
    // Ahead of the node plans, which bind a named instance to the child it
    // carries over.
    await this.#prepareInstanceCarryOver(resultCell, pattern);

    const cells: Cell<any>[] = [];
    const plans: NodePlan[] = [];

    // The nodes bind against the piece's argument document once setup has
    // written it. Before that, on a fresh run, they bind against an
    // immutable stand-in holding the caller's argument: a native snapshot document,
    // local by construction, whose links are the caller's, so a plan bound
    // against it names the same stored documents the run will read through
    // them. Planning resolves each node's output redirect chain, which reads
    // link metadata through a transaction; the plans only read, so it is
    // discarded afterward.
    const planTx = this.#runtime.edit();
    if (identity !== undefined) planTx.tx.scopeKeyIdentity = identity;
    const argumentMetaLink = getMetaLink(resultCell, "argument");
    const argumentLink = argumentMetaLink ??
      (inputs !== undefined
        ? this.#runtime
          .getImmutableCell(resultCell.space, inputs, undefined)
          .getAsNormalizedFullLink()
        : undefined);
    if (argumentLink === undefined) {
      // A resume finds the meta link on the result document, and a fresh run
      // supplies its argument; a start with neither has nothing to bind
      // against, which is worth a trace.
      logger.warn("resume-pre-sync", () => [
        "no argument to bind against; skipping node pre-sync",
        {
          resultCell: resultCell.getAsNormalizedFullLink().id,
          nodes: pattern.nodes.length,
        },
      ]);
    } else {
      const planned = this.#cellsPatternNodes(
        planTx,
        pattern,
        resultCell,
        argumentLink,
      );
      for (const cell of planned.cells) cells.push(cell);
      for (const plan of planned.plans) plans.push(plan);
      // The argument document itself, whole and under no schema: setup
      // reads it raw to write the argument over the slots it holds. The
      // node syncs above carry the narrower schemas the runs read through
      // it with; the meta link's own schema is the pattern's authored one,
      // which would pull everything the authored type reaches.
      if (argumentMetaLink !== undefined) {
        cells.push(
          this.#runtime.getCellFromLink({
            ...argumentMetaLink,
            schema: undefined,
          }),
        );
      }
    }

    // Sync the owned (derived internal) cells of this pattern and every nested
    // sub-pattern, to any depth, before instantiating. The setup re-derivation
    // and the sub-patterns' argument writes read these owned cells by value
    // (e.g. a child bound to the parent's list). On a cold-cache resume an
    // unsynced owned cell reads as absent and its read enters the instantiation
    // commit's conflict set, so when the durable value streams in the whole
    // batched instantiation commit loses and reverts — stranding the optimistic
    // writes that the resumed actions then depend on. Pulling them here keeps
    // that commit read-mostly.
    const instances: ResumePatternInstance[] = [];
    this.#collectResumeOwnedCells(
      pattern,
      resultCell,
      cells,
      new Set(),
      planTx,
      instances,
    );
    planTx.abort("resume node plans: read-only resolution");

    // Sync all the previously computed results, as far as the pattern reads
    // them: a position its author declared opaque is a reference the pattern
    // holds unread, and the documents such references name are not loaded.
    if (pattern.resultSchema !== undefined) {
      cells.push(
        resultCell.asSchema(resultLoadSchemaFor(pattern.resultSchema)),
      );
    }

    // If the result has a UI and it wasn't already included in the result
    // schema, sync it as well. This prevents the UI from flashing, because it's
    // first locally computed, then conflicts on write and only then properly
    // received from the server.
    if (
      isObjectOrArray(pattern.result) &&
      pattern.result[UI] &&
      (!isObjectOrArray(pattern.resultSchema) ||
        !pattern.resultSchema.properties?.[UI])
    ) {
      cells.push(resultCell.key(UI).asSchema(rendererVDOMSchema));
    }

    // The policy manifests the pattern names. Where instantiation writes a
    // value carrying a module policy, it reads the policy's manifest and
    // installs it when the read finds nothing, so a manifest another
    // participant installed that this replica has not loaded is installed
    // again, and the commit is refused. Nothing the piece holds links to a
    // manifest, so the walks above reach none. The manifest's schema brings
    // in the rule documents it links.
    const manifests = new Set<Cell<any>>();
    for (const digest of modulePolicyDigestsOf(pattern)) {
      const manifest = this.#runtime.getCellFromEntityId(
        resultCell.space,
        cfcPolicyManifestDocId(digest),
        [],
        CFC_POLICY_MANIFEST_DOC_SCHEMA,
      );
      manifests.add(manifest);
      cells.push(manifest);
    }

    // Per-cell spans: `n` in the timing stats is the number of cells this
    // resume pre-synced, total/max its round-trip cost (spans overlap, so the
    // wall cost is bounded by the enclosing `#syncCellsForRunningPattern()`
    // span).
    const cellSyncWaveStart = performance.now();
    await this.#kickResumeWave(cells, (c) => {
      const cellSyncStart = performance.now();
      const synced = this.#syncFamilyCell(c, identity).finally(() =>
        logger.timeDetailed(
          () => c.getAsNormalizedFullLink().id,
          cellSyncStart,
          "start",
          "resumeCellSync",
        )
      );
      // A start that writes nothing carrying the policy needs no manifest,
      // and one that does reads it as absent and fails its commit loudly, so
      // a manifest that cannot be loaded does not hold the start up.
      return manifests.has(c)
        ? synced.catch((error) => {
          logger.warn("resume-pre-sync", () => [
            "could not load a policy manifest the pattern names; starting " +
            "without it",
            c.getAsNormalizedFullLink().id,
            error,
          ]);
        })
        : synced;
    });
    logger.time(cellSyncWaveStart, "start", "resumeCellSyncWave");

    await this.#syncCrossSpaceReads(plans, identity);

    // The list coordinators' children. The inputs their identities derive
    // from arrived above, so this cannot run any earlier, and it must finish
    // before instantiation runs those children.
    const followupSyncStart = performance.now();
    const listInstances = await this.#syncResumeListChildren(
      instances,
      identity,
    );
    logger.time(followupSyncStart, "start", "resumeFollowupSync");

    // The nested instances' own nodes, whose plans need each instance's
    // argument link, data on the result document the steps above named. The
    // root's nodes were planned above.
    const instanceNodesStart = performance.now();
    await this.#syncResumeInstanceNodes(
      [...instances.slice(1), ...listInstances],
      identity,
    );
    logger.time(instanceNodesStart, "start", "resumeInstanceNodesSync");

    // What setup reads of the stored argument beyond its own bytes: the
    // documents it links to, and their owners, named root-only. Last, so a
    // document a plan reads under a narrowed schema is asked for under that
    // schema first and this naming finds it local.
    if (argumentMetaLink !== undefined) {
      const argumentLinksStart = performance.now();
      await this.#syncStoredArgumentLinkTargets(
        this.#runtime.getCellFromLink({
          ...argumentMetaLink,
          schema: undefined,
        }),
        identity,
        pattern.argumentSchema,
      );
      logger.time(argumentLinksStart, "start", "resumeArgumentLinksSync");
    }

    if (preparedInstances !== undefined) {
      for (const instance of instances) preparedInstances.push(instance);
      for (const instance of listInstances) preparedInstances.push(instance);
    }
    return true;
  }

  /**
   * The cells to sync for what `pattern`'s nodes on `resultCell` read and
   * write, each node planned against `argumentLink`. A node whose bindings
   * cannot be bound contributes nothing rather than breaking the pre-sync;
   * it is logged, so a resume that silently skips a node's pre-sync is
   * diagnosable.
   */
  #cellsPatternNodes(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<any>,
    argumentLink: NormalizedFullLink,
  ): { cells: Cell<any>[]; plans: NodePlan[]; skipped: number } {
    const cells: Cell<any>[] = [];
    const plans: NodePlan[] = [];
    let skipped = 0;
    for (const node of pattern.nodes) {
      let plan: NodePlan;
      try {
        plan = this.#nodePlan(tx, node, resultCell, pattern, argumentLink);
      } catch (error) {
        logger.warn("resume-pre-sync", () => [
          "skipping a node whose bindings did not unwrap",
          error,
        ]);
        skipped++;
        continue;
      }
      plans.push(plan);
      this.#presyncPlanRecorder?.(
        resultCell.getAsNormalizedFullLink().id,
        node,
        "node",
      );
      // Each node's plan, synced under the schema its run reads through. The
      // inputs document may be stored or an immutable stand-in. Syncing it
      // under the schema hands the server one selector per binding link,
      // and the server's query walk
      // follows links from there the way a read does: as deep as the
      // declaration goes, through `asCell` positions, stopping at an opaque
      // one. What arrives is what the node's first run reads.
      for (const cell of this.#cellsNodePlanReads(plan, resultCell)) {
        cells.push(cell);
      }
      // What the node writes through, under the output binding's schema.
      for (const link of plan.writes) {
        cells.push(this.#runtime.getCellFromLink(link));
      }
    }
    return { cells, plans, skipped };
  }

  /**
   * The schema a plan's node reads its inputs document under, or undefined
   * for a passthrough node, whose inputs are copied whole.
   */
  #planReadSchema(
    plan: Exclude<NodePlan, { kind: "pattern" }>,
  ): JSONSchema | undefined {
    switch (plan.kind) {
      case "javascript":
        return schemaWithEventSlotAsStream(plan.module.argumentSchema);
      case "raw":
        return plan.module.argumentSchema;
      case "passthrough":
        return undefined;
    }
  }

  /**
   * Names what the plans' reads reach in other spaces. The server's query
   * walk delivers what a plan's selector reaches within its space and stops
   * at a link into another. A server that reports those links
   * (`followsCrossings`) has the storage manager kick each target's load
   * as the frame arrives, so for a plan in such a space this awaits the
   * crossing loads in flight, by document and only those the family's
   * identity can resolve, and asks again once they settle, since a
   * crossing's own frame can report crossings. For a plan in a space whose
   * server does not, this reads the plan's inputs under its read schema
   * through a read transaction of the plan's own after its sync lands: a
   * read that dead-ends on such a link kicks that document's load. Pending
   * loads for documents a plan's read reached are awaited before that plan
   * is read again, which reaches one space further; a plan whose read left
   * no load pending is done. Either way each round awaits only loads no
   * earlier round awaited, by document, so a link whose target never
   * arrives, kicked again by every read, ends the pass rather than
   * extending it, and a round that leaves no new load pending ends it.
   * The manager's settled pool is not what is awaited: on a client it
   * holds the runtime's other work, sinks' first loads and coordinators'
   * republishes among it, which a resume must not wait behind.
   *
   * Only a serving runtime names them. A client's resume would otherwise
   * load, from every space the piece links to, what each node declares it
   * reads there, whether or not a run of the client's reads it: a manager
   * listing a person's rooms would load every room. A client's run loads a
   * document in another space when its read reaches the link.
   */
  async #syncCrossSpaceReads(
    plans: readonly NodePlan[],
    identity: ScopeKeyIdentity | undefined,
  ): Promise<void> {
    if (!this.#runtime.servingPosture) return;
    const manager = this.#runtime.storageManager;
    if (
      !manager.loadsSettled ||
      (!manager.pendingLoadGeneration && !manager.pendingLoadAddresses)
    ) return;
    const awaited = new Set<string>();
    const readIdentity = identity ?? this.#runtime.scopeKeyIdentity;
    type PlanRead = {
      plan: Exclude<NodePlan, { kind: "pattern" }>;
      schema: JSONSchema;
    };
    let remaining: PlanRead[] = [];
    let followed = false;
    for (const plan of plans) {
      if (plan.kind === "pattern") continue;
      if (manager.followsCrossings?.(plan.inputsCell.space) === true) {
        followed = true;
        continue;
      }
      const schema = this.#planReadSchema(plan);
      if (schema !== undefined) remaining.push({ plan, schema });
    }
    const settle = async (keys: Iterable<string>): Promise<void> => {
      const settleStart = performance.now();
      try {
        await manager.loadsSettled!([...keys]);
      } catch (error) {
        // A load that failed leaves its document absent; the next round
        // reads past it, and the run reads the same absence.
        logger.debug("resume-pre-sync", () => [
          "a load a cross-space read kicked did not land",
          error,
        ]);
      }
      logger.time(settleStart, "start", "resumeCrossSpaceSettle");
    };
    while (followed && manager.pendingCrossingLoadAddresses !== undefined) {
      const keys: string[] = [];
      for (const address of manager.pendingCrossingLoadAddresses()) {
        if (!canResolveScopeKey(address.scope, readIdentity)) continue;
        const key = entityKey(address, this.#runtime.scopeKeyIdentity);
        if (awaited.has(key)) continue;
        awaited.add(key);
        keys.push(key);
      }
      if (keys.length === 0) break;
      await settle(keys);
    }
    for (;;) {
      // Each plan reads in a transaction of its own, so the loads its read
      // kicked are its own: a plan whose read left none pending is done,
      // and the next round reads only the plans whose reads did.
      const next: PlanRead[] = [];
      const keys = new Set<string>();
      for (const read of remaining) {
        const { plan, schema } = read;
        const readTx = this.#familyReadTx(identity);
        const readStart = performance.now();
        try {
          plan.inputsCell.asSchema(schema).withTx(readTx).get();
        } catch (error) {
          // A read a cold document cannot satisfy kicks its load all the
          // same; the next round reads it warm.
          logger.debug("resume-pre-sync", () => [
            "a cross-space read of a plan's inputs did not resolve",
            error,
          ]);
        }
        logger.time(readStart, "start", "resumeCrossSpaceRead");
        const pending = manager.pendingLoadGeneration === undefined
          ? manager.pendingLoadAddresses?.()
          : undefined;
        if ((pending?.length ?? manager.pendingLoadCount?.()) === 0) continue;
        const readKeys = new Set<string>();
        for (const activity of getTransactionReadActivities(readTx)) {
          if (
            activity.scopeKey !== undefined ||
            canResolveScopeKey(activity.scope, readIdentity)
          ) {
            const key = entityKey(activity, readIdentity);
            if (!awaited.has(key)) readKeys.add(key);
          }
        }
        // A plan can read several paths in one document. Look up the load
        // once per document, independently of other pieces' pending loads.
        const planKeys = pending === undefined
          ? [...readKeys].filter((key) =>
            manager.pendingLoadGeneration?.(key) !== undefined
          )
          : pending.map((address) =>
            entityKey(address, this.#runtime.scopeKeyIdentity)
          ).filter((key) => readKeys.has(key));
        if (planKeys.length === 0) continue;
        for (const key of planKeys) keys.add(key);
        next.push(read);
      }
      if (keys.size === 0) return;
      for (const key of keys) awaited.add(key);
      remaining = next;
      await settle(keys);
    }
  }

  /**
   * Names what the nested instances' nodes read, level by level. An
   * instance's plans need its argument document's link, which is data on
   * its result document, delivered by the wave that named that document.
   * Each round plans every instance whose argument link is readable and
   * not yet planned, and syncs together what those plans name, the child
   * result cells of the instance's pattern nodes among them, which is what
   * lets the next round plan the level below. A round that plans nothing
   * ends the walk: an instance whose result document never arrived is left
   * unplanned rather than holding the resume, and its own start names what
   * it needs.
   *
   * An instance whose result document holds no argument link at all — the
   * store never received its setup — has no start of its own: its parent's
   * start sets it up fresh, inline, and reads what its nodes read in the
   * same transaction. Its nodes are planned against the inputs the parent's
   * node binds it to, the stand-in a fresh run's pre-sync binds against, so
   * that a document those nodes read which the store already holds — a
   * builtin's own cells, written by an earlier session whose setup of the
   * instance was lost — is local before the parent's start reads it rather
   * than entering that start's commit at sequence zero.
   *
   * An instance stored under a pattern other than the one it is planned under
   * is set up again by its parent's start, and that setup judges every slot
   * its stored argument holds against the new argument schema — slots no
   * plan reads among them, such as one a previous version took and this one
   * does not — through the links those slots hold. Each such instance's
   * argument links are named the way the root's are, for the same reason.
   */
  async #syncResumeInstanceNodes(
    instances: readonly ResumePatternInstance[],
    identity: ScopeKeyIdentity | undefined,
  ): Promise<void> {
    const pending = new Map<string, ResumePatternInstance>();
    for (const instance of instances) {
      const link = instance.resultCell.getAsNormalizedFullLink();
      pending.set(
        `${link.space}\0${link.id}\0${link.scope ?? "space"}`,
        instance,
      );
    }
    while (pending.size > 0) {
      const cells: Cell<any>[] = [];
      const plans: NodePlan[] = [];
      // The instances with a stored setup this round plans whole, by family
      // key and the pattern planned under, recorded once everything the
      // round names has landed. An instance with a node the pre-sync could
      // not plan, or a round with a sync that failed, is not recorded: its
      // own start then walks its argument as before.
      const planned: [familyKey: string, entryKey: string][] = [];
      // The argument documents of the instances this round finds stored under
      // another pattern.
      const restaged: Cell<unknown>[] = [];
      let syncFailed = false;
      const planTx = this.#runtime.edit();
      if (identity !== undefined) planTx.tx.scopeKeyIdentity = identity;
      try {
        for (const [key, instance] of pending) {
          const { pattern, resultCell } = instance;
          const argumentMetaLink = getMetaLink(resultCell, "argument");
          const argumentLink = argumentMetaLink ??
            this.#resumeArgumentStandIn(
              resultCell.getAsNormalizedFullLink().space,
              instance.argumentInputs,
            );
          if (argumentLink === undefined) continue;
          pending.delete(key);
          const nodes = this.#cellsPatternNodes(
            planTx,
            pattern,
            resultCell,
            argumentLink,
          );
          for (const cell of nodes.cells) cells.push(cell);
          for (const plan of nodes.plans) plans.push(plan);
          // The policy manifests the instance's pattern names, as the root
          // wave names the root pattern's.
          for (const digest of modulePolicyDigestsOf(pattern)) {
            cells.push(
              this.#runtime.getCellFromEntityId(
                resultCell.space,
                cfcPolicyManifestDocId(digest),
                [],
                CFC_POLICY_MANIFEST_DOC_SCHEMA,
              ),
            );
          }
          if (argumentMetaLink !== undefined) {
            const argumentCell = this.#runtime.getCellFromLink({
              ...argumentMetaLink,
              schema: undefined,
            });
            cells.push(argumentCell);
            const entryRef = this.#entryRefForPattern(pattern);
            if (nodes.skipped === 0) {
              planned.push([
                this.#getFamilyKey(resultCell, identity),
                patternIdentityKey(entryRef),
              ]);
            }
            if (
              storedUnderAnotherPattern(
                resultCell,
                entryRef,
                this.#sessionPatternPointer(resultCell),
              )
            ) {
              restaged.push(argumentCell);
            }
          }
        }
      } finally {
        planTx.abort("resume instance nodes: read-only planning");
      }
      if (cells.length === 0) return;
      const waveStart = performance.now();
      await this.#kickResumeWave(
        cells,
        (cell) =>
          this.#syncFamilyCell(cell, identity).catch((error) => {
            syncFailed = true;
            logger.warn("resume-pre-sync", () => [
              "instance node sync failed; resuming without it",
              error,
            ]);
          }),
      );
      logger.time(waveStart, "start", "resumeInstanceNodeSyncWave");
      await this.#syncCrossSpaceReads(plans, identity);
      // The argument documents arrived with the wave above, so what they link
      // to can be named now.
      if (restaged.length > 0) {
        const argumentLinksStart = performance.now();
        await Promise.all(
          restaged.map((argumentCell) =>
            this.#syncStoredArgumentLinkTargets(argumentCell, identity)
          ),
        );
        logger.time(
          argumentLinksStart,
          "start",
          "resumeInstanceArgumentLinksSync",
        );
      }
      if (!syncFailed) {
        for (const [familyKey, entryKey] of planned) {
          this.#presyncNamedInstances.set(familyKey, entryKey);
        }
      }
    }
  }

  /**
   * Issues one sync per cell of a pre-sync wave through `kick` and resolves
   * once every one has landed, yielding a macrotask turn between cells
   * whenever the slice of continuous issuing is spent, so the answers to
   * the wave's first frames are read while the rest are still being sent.
   * No transaction is open across the yield: a wave is kicked only once
   * its planning transaction has been aborted.
   */
  async #kickResumeWave(
    cells: readonly Cell<any>[],
    kick: (cell: Cell<any>) => Promise<unknown>,
  ): Promise<void> {
    const landed: Promise<unknown>[] = [];
    for (const cell of cells) {
      const sync = kick(cell);
      // A sync that rejects while the loop is still issuing, or awaiting a
      // turn, has no handler yet: the `Promise.all` below attaches its own
      // only once the loop ends. This one keeps the rejection from reaching
      // the host as unhandled; the `Promise.all` still reports it.
      sync.catch(() => {});
      landed.push(sync);
      const turn = this.#resumeYield.maybeYield();
      if (turn !== undefined) await turn;
    }
    await Promise.all(landed);
  }

  /**
   * The argument link a nested instance with no stored setup is planned
   * against: an immutable document in `space` holding `argumentInputs`, the
   * inputs its parent's node binds it to, as a fresh run's pre-sync binds
   * against the caller's argument. `undefined` without inputs, as for the
   * root.
   */
  #resumeArgumentStandIn(
    space: MemorySpace,
    argumentInputs: FabricExecValue | undefined,
  ): NormalizedFullLink | undefined {
    if (argumentInputs === undefined) return undefined;
    return this.#runtime
      .getImmutableCell(space, argumentInputs, undefined)
      .getAsNormalizedFullLink();
  }

  /**
   * The cells to sync for what a node's first run reads: its inputs document
   * under the node's read schema, and for a handler node the stream document
   * its `$event` slot names. A pattern node names its child result cell
   * under the child's result schema and nothing of its inputs: the child's
   * own nodes read through them, and are planned once that document is
   * local (`#syncResumeInstanceNodes`).
   */
  #cellsNodePlanReads(plan: NodePlan, resultCell: Cell<any>): Cell<any>[] {
    switch (plan.kind) {
      case "javascript": {
        const cells = [
          plan.inputsCell.asSchema(
            schemaWithEventSlotAsStream(plan.module.argumentSchema),
          ),
        ];
        // A handler node's `$event` slot names its stream's document through
        // a redirect chain. Instantiation registers on the slot's link and
        // reads nothing behind it; a send resolves every hop, so each is
        // named here, and named whole: it is not a value the module schema
        // describes.
        if (isObjectOrArray(plan.inputs) && "$event" in plan.inputs) {
          for (
            const streamLink of findAllWriteRedirectCells(
              plan.inputs.$event,
              resultCell,
            )
          ) {
            cells.push(
              this.#runtime.getCellFromLink({
                ...streamLink,
                schema: undefined,
              }),
            );
          }
        }
        return cells;
      }
      case "raw":
        return [plan.inputsCell.asSchema(plan.module.argumentSchema)];
      case "passthrough":
        return [plan.inputsCell];
      case "pattern":
        return plan.childResultCell === undefined ? [] : [plan.childResultCell];
    }
  }

  /**
   * Pull the list documents the list coordinators read, to the end of each
   * list input's chain. An element's key is the link its slot holds
   * (`listSlotLinks`), so the list document alone decides it, and nothing a
   * slot links to is pulled here: a child pulls its own element when it
   * reads it. Each round reads every coordinator's list the way the plan
   * does and syncs each list that is not yet local, so the next round can
   * read past it; a round that syncs nothing is the fixpoint, which every
   * finite chain reaches, since a document is synced once.
   *
   * The resolver bounds a chain at `MAX_PATH_RESOLUTION_LENGTH` hops, and
   * so does this walk: a chain still moving at that depth is one the
   * coordinator's own resolution will refuse, and the nodes it belongs to
   * are returned so no child is derived from an incomplete identity. The
   * returned keys are the instance's result cell key and the node's index,
   * joined by `#`.
   */
  async #syncListDocuments(
    instances: readonly ResumePatternInstance[],
    identity: ScopeKeyIdentity | undefined,
  ): Promise<Set<string>> {
    const synced = new Set<string>();
    for (let round = 0;; round++) {
      const fresh: Cell<any>[] = [];
      const moving = new Set<string>();
      const planTx = this.#runtime.edit();
      if (identity !== undefined) planTx.tx.scopeKeyIdentity = identity;
      try {
        for (const { pattern, resultCell: storedCell } of instances) {
          const resultCell = storedCell.withTx(planTx);
          if (getMetaLink(resultCell, "argument") === undefined) continue;
          const instanceLink = resultCell.getAsNormalizedFullLink();
          const instanceKey = `${instanceLink.space}\0${instanceLink.id}\0${
            instanceLink.scope ?? "space"
          }`;
          for (const [nodeIndex, node] of pattern.nodes.entries()) {
            const module = node.module;
            if (!isModule(module) || module.type !== "ref") continue;
            const op = module.implementation;
            if (op !== "map" && op !== "filter" && op !== "flatMap") continue;
            let link: NormalizedFullLink | undefined;
            try {
              const resolved = this.#runtime.moduleRegistry.getModule(
                op,
                module.defaultScope,
              );
              const { inputsCell } = this.#buildRawNodeInputs(
                planTx,
                resolved,
                node,
                resultCell,
                pattern,
                op,
              );
              const { listCell, rawList } = listMembershipRead(
                planTx,
                inputsCell,
              );
              link = rawList === undefined
                ? listCell.getAsNormalizedFullLink()
                : undefined;
            } catch (error) {
              logger.debug("resume-list-children", () => [
                "skipping a list node whose list could not be read",
                error,
              ]);
              continue;
            }
            if (link === undefined) continue;
            const key = `${link.space}\0${link.id}\0${link.scope ?? "space"}`;
            if (synced.has(key)) continue;
            synced.add(key);
            fresh.push(this.#runtime.getCellFromLink(link));
            moving.add(`${instanceKey}#${nodeIndex}`);
          }
        }
      } finally {
        planTx.abort("resume list documents: read-only resolution");
      }
      if (fresh.length === 0) return new Set();
      if (round >= MAX_PATH_RESOLUTION_LENGTH) {
        logger.warn("resume-list-children", () => [
          "list chains still unresolved at the resolver's bound; " +
          "their coordinators' children are not derived",
          { rounds: round, nodes: moving.size },
        ]);
        return moving;
      }
      const syncWaveStart = performance.now();
      await Promise.all(fresh.map((cell) => {
        const syncStart = performance.now();
        return this.#syncFamilyCell(cell, identity)
          .catch((error) => {
            logger.warn("resume-list-children", () => [
              "list document sync failed; resuming without it",
              error,
            ]);
          })
          .finally(() =>
            logger.time(syncStart, "start", "resumeListChildSync")
          );
      }));
      logger.time(
        syncWaveStart,
        "start",
        "resumeListDocumentSyncWave",
      );
    }
  }

  /**
   * Name the children the pattern tree's list coordinators (map/filter/
   * flatMap) will run, before anything instantiates.
   *
   * A coordinator resumes its durable children from inside its own
   * scheduler run, synchronously: `run()` instantiates the child in the
   * coordinator's transaction, and instantiation reads the child's
   * execution family — its argument document and its derived internal
   * cells among them. A child a subscription
   * merely reached arrives without that family, so the family is named
   * here, where every other resume dependency is: naming a child's result
   * document delivers the family, and the coordinator's synchronous start
   * — inside its scheduler transaction, under that transaction's retry
   * envelope — then reads what it needs.
   *
   * Which children a coordinator will run is derived exactly as the
   * coordinator derives it (`listCoordinatorPlan`, shared with its
   * reconcile) — from inputs that are LOCAL to the same depth the
   * coordinator's own derivation will read them. An element's key is the
   * link its slot holds (`listSlotLinks`), which the list document alone
   * decides, so each round first pulls every coordinator's list document
   * (`#syncListDocuments`) — which the coordinator's reconcile reads as
   * well, so it reads it warm rather than at seq 0 — and nothing the slots
   * link to. Each child is then
   * a resumed instance like any other: the cells it owns — its derived
   * internal cells, and those of the sub-patterns nested in it — are
   * collected the way the owned-cell walk collects them for the root, so
   * a child's first run reads them warm rather than entering the commit
   * basis at seq 0 (the one cold read a populated home's reload otherwise
   * makes per element). A child's own coordinators are handled in turn
   * once its family has landed, so the reach is the tree's depth. A node
   * whose plan cannot be derived — inputs not yet readable, an unresolvable
   * op — contributes nothing rather than failing the resume; the
   * coordinator's own reconcile holds for such inputs. Returns the child
   * instances it named, and the instances nested in them, for the caller's
   * pass over their nodes.
   */
  async #syncResumeListChildren(
    instances: readonly ResumePatternInstance[],
    identity: ScopeKeyIdentity | undefined,
  ): Promise<ResumePatternInstance[]> {
    const namedInstances: ResumePatternInstance[] = [];
    const named = new Set<string>();
    // The owned-cell walk's own dedup: an instance the root walk already
    // visited is not collected again here.
    const walked = new Set<string>();
    for (const { resultCell } of instances) {
      const link = resultCell.getAsNormalizedFullLink();
      walked.add(`${link.space}\0${link.id}\0${link.scope ?? "space"}`);
    }
    let frontier = [...instances];
    while (frontier.length > 0) {
      const unsettled = await this.#syncListDocuments(frontier, identity);
      const next: ResumePatternInstance[] = [];
      const promises: Promise<unknown>[] = [];
      const planTx = this.#runtime.edit();
      if (identity !== undefined) planTx.tx.scopeKeyIdentity = identity;
      try {
        for (const { pattern, resultCell: storedCell } of frontier) {
          const resultCell = storedCell.withTx(planTx);
          // A fresh first run has no argument meta yet; nothing durable is
          // resumed under it.
          if (getMetaLink(resultCell, "argument") === undefined) continue;
          const instanceLink = resultCell.getAsNormalizedFullLink();
          const instanceKey = `${instanceLink.space}\0${instanceLink.id}\0${
            instanceLink.scope ?? "space"
          }`;
          for (const [nodeIndex, node] of pattern.nodes.entries()) {
            const module = node.module;
            if (!isModule(module) || module.type !== "ref") continue;
            const op = module.implementation;
            if (op !== "map" && op !== "filter" && op !== "flatMap") continue;
            // A chain the resolver's bound cut short keys nothing: the
            // coordinator's own derivation refuses it too.
            if (unsettled.has(`${instanceKey}#${nodeIndex}`)) continue;
            let children: Cell<any>[];
            let opPattern: Pattern;
            try {
              const resolved = this.#runtime.moduleRegistry.getModule(
                op,
                module.defaultScope,
              );
              const { inputsCell, outputBinding } = this.#buildRawNodeInputs(
                planTx,
                resolved,
                node,
                resultCell,
                pattern,
                op,
              );
              const plan = listCoordinatorPlan(
                this.#runtime,
                planTx,
                op,
                inputsCell,
                LIST_OP_INPUT_SCHEMAS[op],
                resultCell,
                outputBinding,
              );
              opPattern = plan.opPattern;
              children = [...plan.elementKeys.values()].map((elementKey) =>
                listElementResultCell(
                  this.#runtime,
                  planTx,
                  op,
                  plan.container,
                  elementKey,
                )
              );
            } catch (error) {
              logger.debug("resume-list-children", () => [
                "skipping a list node whose children could not be derived",
                error,
              ]);
              continue;
            }
            for (const child of children) {
              const link = child.getAsNormalizedFullLink();
              const key = `${link.space}\0${link.id}\0${link.scope ?? "space"}`;
              if (named.has(key)) continue;
              named.add(key);
              // Unbound from the derivation transaction: the sync and the
              // next round outlive it.
              const unbound = this.#runtime.getCellFromLink(link);
              const syncStart = performance.now();
              promises.push(
                this.#syncFamilyCell(unbound, identity)
                  .catch((error) => {
                    logger.warn("resume-list-children", () => [
                      "list child sync failed; resuming without it",
                      error,
                    ]);
                  })
                  .finally(() =>
                    logger.time(syncStart, "start", "resumeListChildSync")
                  ),
              );
              // The child's owned cells, and the instances nested in it —
              // those join the next round for the coordinators they hold.
              const owned: Cell<any>[] = [];
              const nested: ResumePatternInstance[] = [];
              this.#collectResumeOwnedCells(
                opPattern,
                unbound,
                owned,
                walked,
                planTx,
                nested,
              );
              for (const cell of owned) {
                const ownedLink = cell.getAsNormalizedFullLink();
                const ownedKey = `${ownedLink.space}\0${ownedLink.id}\0${
                  ownedLink.scope ?? "space"
                }`;
                if (named.has(ownedKey)) continue;
                named.add(ownedKey);
                const ownedStart = performance.now();
                promises.push(
                  this.#syncFamilyCell(cell, identity)
                    .catch((error) => {
                      logger.warn("resume-list-children", () => [
                        "list child owned-cell sync failed; resuming without it",
                        error,
                      ]);
                    })
                    .finally(() =>
                      logger.time(ownedStart, "start", "resumeListChildSync")
                    ),
                );
              }
              for (const instance of nested) {
                next.push(instance);
                namedInstances.push(instance);
              }
            }
          }
        }
      } finally {
        planTx.abort("resume list children: read-only derivation");
      }
      const syncWaveStart = performance.now();
      await Promise.all(promises);
      logger.time(syncWaveStart, "start", "resumeListChildSyncWave");
      frontier = next;
    }
    return namedInstances;
  }

  /**
   * Walks the pattern tree — this pattern and every nested sub-pattern — and
   * collects each one's owned cells into `out` for the resume pre-sync.
   * A caller that needs just the instances omits `out`. A sub-pattern
   * node's result cell is the cell reserved by the node's resolved output spot,
   * the same `resultFor` identity `instantiatePatternNode()` mints; deriving
   * owned cells from it matches what the child's setup will use. The `seen` set
   * keys on the result cell to bound the walk against a cyclic reference. This
   * only pulls cells, so a node shape it cannot resolve contributes nothing
   * rather than misbehaving.
   */
  #collectResumeOwnedCells(
    pattern: Pattern,
    resultCell: Cell<any>,
    out: Cell<any>[] | undefined,
    seen: Set<string>,
    tx: IExtendedStorageTransaction,
    // Every (pattern, result cell) the walk visits, for the pre-sync's
    // second pass over the list coordinators those patterns hold.
    visited?: ResumePatternInstance[],
    // The inputs the parent's node binds a nested instance to; the root has
    // none.
    argumentInputs?: FabricExecValue,
  ): void {
    resultCell = resultCell.withTx(tx);
    const link = resultCell.getAsNormalizedFullLink();
    const key = `${link.space}\0${link.id}\0${link.scope ?? "space"}`;
    if (seen.has(key)) return;
    seen.add(key);
    visited?.push({
      pattern,
      resultCell,
      ...(argumentInputs === undefined ? {} : { argumentInputs }),
    });
    // An instance with no stored argument link binds its nodes against the
    // stand-in its inputs make, so its own pattern nodes resolve to their
    // child result cells and the walk reaches every level below.
    const argumentLink = getMetaLink(resultCell, "argument") ??
      this.#resumeArgumentStandIn(link.space, argumentInputs);

    if (out !== undefined) {
      for (const descriptor of pattern.derivedInternalCells ?? []) {
        out.push(getDerivedInternalCell(resultCell, descriptor));
      }
    }

    for (const [nodeIndex, node] of pattern.nodes.entries()) {
      const module = node.module;
      if (module.type !== "pattern" || !isPattern(module.implementation)) {
        continue;
      }
      const childPattern = module.implementation;
      // The child's result cell, derived exactly as its instantiation mints
      // it: the plan resolves the node's output spot to its end, so a
      // multi-hop binding yields the same `resultFor` identity the child's
      // setup mints rather than the unresolved head.
      let plan: NodePlan & { kind: "pattern" };
      try {
        plan = this.#patternNodePlan(
          tx,
          module,
          node,
          resultCell,
          pattern,
          argumentLink,
        );
      } catch (error) {
        // A node whose outputs cannot be bound (e.g. they alias the argument
        // doc while the argument link is unavailable) or resolved contributes
        // nothing rather than breaking the resume walk; log it so a resume
        // that silently skips its owned-cell pre-sync is diagnosable.
        logger.warn("resume-owned-cells", () => [
          "skipping a sub-pattern node whose outputs did not bind or resolve",
          error,
          describeSkippedSubPatternNode(link, nodeIndex, node, childPattern),
        ]);
        continue;
      }
      this.#presyncPlanRecorder?.(link.id, node, "owned");
      if (plan.childResultCell === undefined) {
        // The same two skips as the catch above — this node's owned-cell
        // pre-sync AND the recursion that would reach the child's own
        // `derivedInternalCells` manifest — reached without an error: the
        // outputs bound, but held no write redirect the scan could resolve
        // (outputs consisting only of partialCause aliases still deferred to
        // a deeper level, say). Instantiation refuses the same node, since
        // it has nothing to anchor the child's identity on, so a healthy run
        // never takes this exit; a pattern that does reach it fails at its
        // own start.
        //
        // DEBUG, not warn: the start that follows reports the refusal itself.
        // The exit still hides a skipped subtree, so it carries the same key
        // and the same identity payload as its sibling, and turning this
        // logger up to debug brings it back for someone tracing a stranded
        // piece:
        // `commonfabric.logger["runner"].level = "debug"` on the main thread,
        // `commonfabric.rt.setLoggerLevel("debug", "runner")` for the worker
        // the runner actually lives in. (`CF_LOG_LEVEL` will NOT do it: it is a
        // floor, and this logger's own configured level — `warn` — is the more
        // restrictive of the two.) A console filter on `resume-owned-cells`
        // then catches both exits. `resume-owned-cells-skip-log.test.ts` pins
        // the level in both directions.
        logger.debug("resume-owned-cells", () => [
          "skipping a sub-pattern node whose outputs resolved to no write redirect",
          describeSkippedSubPatternNode(link, nodeIndex, node, childPattern),
        ]);
        continue;
      }
      this.#collectResumeOwnedCells(
        plan.child,
        plan.childResultCell,
        out,
        seen,
        tx,
        visited,
        plan.inputs,
      );
    }
  }

  /**
   * Whether the piece owning `resultCell` has a pattern graph installed
   * right now.
   *
   * A piece is registered from the moment its start walk runs, and the
   * instantiation commit that graph was built in settles afterwards. A
   * refused commit retires the graph while the registration stands, so a
   * caller deciding what the piece can serve — the scheduler, holding an
   * event for a stream it finds no handler on — asks this rather than
   * reading the start's outcome.
   *
   * @param resultCell - The result doc or cell of the piece to ask about.
   */
  pieceGraphIsInstalled<T>(resultCell: Cell<T>): boolean {
    return this.#cancels.get(this.#getDocKey(resultCell))
      ?.graphIsInstalled() ===
      true;
  }

  /**
   * The change of pattern that a piece among `pieces`, or a piece that
   * instantiated one of them, is making on this runtime, or `undefined` when
   * none is: the follow its pattern watcher has in flight from seeing the
   * pointer move until the piece runs the incoming pattern, or keeps the one
   * it runs because that pattern's setup did not land. Until it settles, the
   * handlers registered for those pieces may be about to be replaced, so the
   * scheduler holds an event for them on it. A serving runtime reports none:
   * its swap waits for the wave its setup seals into, and a wave commits only
   * once the scheduler is idle.
   *
   * @param pieces - The result cells of the pieces a handler belongs to.
   */
  pendingPatternChangeFor(
    pieces: readonly NormalizedFullLink[],
  ): Promise<void> | undefined {
    if (
      this.#watcherFollowsByPiece.size === 0 ||
      this.#runtime.sealDestinationInstalled
    ) {
      return undefined;
    }
    const keys = new Set<string>();
    for (const piece of pieces) {
      const scopeKey = resolveScopeKey(
        piece.scope,
        this.#runtime.scopeKeyIdentity,
      );
      for (const id of this.#demandRootChains.get(piece.id) ?? [piece.id]) {
        const key = `${piece.space}/${scopeKey}/${id}`;
        // A cancelled registration's follows run on to no effect.
        if (this.#watcherFollowsByPiece.get(key)?.isCancelled === false) {
          keys.add(key);
        }
      }
    }
    if (keys.size === 0) return undefined;
    return Promise.all([...keys].map((key) => this.#watcherFollowsSettled(key)))
      .then(() => {});
  }

  /**
   * Whether a graph is registered for `resultCell`'s document: the piece is
   * running, and a start would return on its fast path without touching the
   * stored doc. A subpath cell stands for its root document.
   */
  isRunning<T>(resultCell: Cell<T>): boolean {
    const link = resultCell.getAsNormalizedFullLink();
    const rootCell = link.path.length > 0
      ? this.#runtime.getCellFromLink({ ...link, path: [] })
      : resultCell;
    return this.#cancels.has(this.#getDocKey(rootCell));
  }

  /** Whether a piece whose result document is in `space` is running. */
  runsPieceIn(space: MemorySpace): boolean {
    const prefix = `${space}/`;
    for (const key of this.#cancels.keys()) {
      if (key.startsWith(prefix)) return true;
    }
    return false;
  }

  /**
   * Seeds the defaults owed to `identity`'s instances of the cells the piece
   * running at `resultCell` owns, as the piece's own start seeds them for the
   * identity it runs under (`#prepareCellsForRunningPattern`). A viewer whose
   * runtime runs none of the pattern never starts the piece, so a serving
   * runtime seeds the viewer's instances when the viewer's demand arrives;
   * the viewer's first write into such a cell then lands beside the other
   * defaults rather than standing in for the whole value. Each owed cell is
   * probed in the instance `identity` resolves it to, and loaded first when
   * neither the replica nor the store read-through can say whether it holds
   * a value; the cells found absent, or created by a first write that left
   * some fields of an object default unwritten, are seeded, one transaction
   * per piece instance (`#seedOwedDefaults`). With `options.reached`, only
   * the owed cells it accepts are probed and seeded: the arrival seed passes
   * the cells the viewer's demand reaches. Returns whether every owed default
   * it was asked for was verified or seeded. A piece not running here, or
   * whose pattern pointer this runtime cannot read, seeds nothing and returns
   * `false`. A seed returned as done that the serving loop's wave later loses
   * for good calls `options.onLost`.
   */
  async seedOwedDefaultsFor(
    resultCell: Cell<any>,
    identity: ScopeKeyIdentity,
    options: {
      reached?: (derivedLink: NormalizedFullLink) => boolean;
      onLost?: () => void;
    } = {},
  ): Promise<boolean> {
    const { reached } = options;
    const isCurrent = this.#currentWithinLifecycle();
    const link = resultCell.getAsNormalizedFullLink();
    const rootCell = link.path.length > 0
      ? this.#runtime.getCellFromLink({ ...link, path: [] })
      : resultCell;
    if (!this.isRunning(rootCell)) return false;
    const read = this.#runtime.readTx();
    restrictToLocalReads(read.tx);
    let ref: ReturnType<typeof getPatternIdentityRef>;
    try {
      ref = getPatternIdentityRef(rootCell.withTx(read));
    } catch (error) {
      if (validateLocalReadBasis(read) === undefined) throw error;
      return false;
    } finally {
      read.clearReadOnly?.();
      read.abort("pattern pointer read complete");
    }
    if (ref === undefined) return false;
    const manager = this.#runtime.patternManager;
    const loaded = manager.artifactFromIdentitySyncInSpace(
      ref.identity,
      ref.symbol,
      rootCell.space,
    ) ??
      await manager.loadPatternByIdentity(
        ref.identity,
        ref.symbol,
        rootCell.space,
      );
    if (loaded === undefined || !isCurrent()) return false;
    const pattern = this.#resolveToPattern(loaded as Pattern);
    let readTx = this.#familyReadTx(identity);
    const instances: ResumePatternInstance[] = [];
    this.#collectResumeOwnedCells(
      pattern,
      rootCell,
      undefined,
      new Set(),
      readTx,
      instances,
    );
    const seeds: ResumePatternInstance[] = [];
    // The owed cells `reached` accepted, which alone are seeded.
    const accepted = new Set<string>();
    for (const instance of instances) {
      const ownerScope = instance.resultCell.getAsNormalizedFullLink().scope;
      let owesSeed = false;
      for (const descriptor of instance.pattern.derivedInternalCells ?? []) {
        const derivedLink = getDerivedInternalCellLink(
          instance.resultCell,
          descriptor,
        );
        // A demander without a session owes no session instance.
        if (
          !ownedCellOwesSeed(derivedLink, ownerScope) ||
          !canResolveScopeKey(derivedLink.scope, identity)
        ) continue;
        if (reached !== undefined) {
          if (!reached(derivedLink)) continue;
          accepted.add(derivedLink.id);
        }
        if (this.#instanceHoldsDefault(readTx, derivedLink)) continue;
        if (
          !this.#documentPresent(readTx, derivedLink) &&
          !this.#storeReportedAbsent(derivedLink, identity)
        ) {
          // The store may hold a value the replica has not loaded; the
          // probe after the load reads what arrived.
          await this.#syncFamilyCell(
            this.#runtime.getCellFromLink(derivedLink),
            identity,
          );
          if (!isCurrent()) return false;
          readTx = this.#familyReadTx(identity);
          if (this.#instanceHoldsDefault(readTx, derivedLink)) continue;
        }
        owesSeed = true;
      }
      if (owesSeed) seeds.push(instance);
    }
    if (seeds.length === 0) return true;
    return await this.#seedOwedDefaults(seeds, identity, isCurrent, {
      ...(reached === undefined ? {} : { only: accepted }),
      onLost: options.onLost,
    });
  }

  /**
   * What the currency index needs to know of the piece running at
   * `resultCell` that its computations do not say (serving-loop.md §3b):
   * whether the piece records a source origin, which a start follows, the
   * ids of the cells it owns that are owed a default
   * (`ownedCellOwesSeed`), and those of them a reader of an absent instance
   * reads as what the seed writes there (`absentReadsAsSeed`), under every
   * program that owns them. For a piece whose result document is narrower
   * than the space, `resultCell` is at that scope, and the answer is taken
   * over every viewer's instance: whether any of them records an origin,
   * and the cells owned under any program the instances point at.
   * `computesNothing` is whether the program installed for the piece
   * registers no computation under it: every node of it is a handler or
   * instantiates another piece, which is a piece of its own. A start of such
   * a piece writes nothing but what setup writes. It is `false` while the
   * program installed is not the one the piece's pattern pointer names, as
   * while a swap to the pointer's program is under way, since the setup the
   * store holds may then be another program's; for a program with no durable
   * pointer; and for a piece whose result document is narrower than the
   * space. `enclosing` are the roots of the pieces whose start instantiated
   * this one in this runtime, none for a piece started alone. Returns
   * `undefined` for a piece that is not running here, or whose pattern this
   * runtime cannot name from what its replica holds.
   */
  pieceCurrencyFacts(
    resultCell: Cell<any>,
  ):
    | {
      followsOrigin: boolean;
      owned: string[];
      absentAsDefault: string[];
      computesNothing: boolean;
      enclosing: string[];
    }
    | undefined {
    const link = resultCell.getAsNormalizedFullLink();
    const rootCell = link.path.length > 0
      ? this.#runtime.getCellFromLink({ ...link, path: [] })
      : resultCell;
    if (!this.isRunning(rootCell)) return undefined;
    const ownerScope = rootCell.getAsNormalizedFullLink().scope;
    const enclosing = (this.#demandRootChains.get(link.id) ?? []).filter((
      root,
    ) => root !== link.id);
    const ownedBy = (patterns: readonly Pattern[]) => {
      const owned = new Set<string>();
      const notAsDefault = new Set<string>();
      for (const pattern of patterns) {
        for (const descriptor of pattern.derivedInternalCells ?? []) {
          const derived = getDerivedInternalCell(rootCell, descriptor)
            .getAsNormalizedFullLink();
          if (!ownedCellOwesSeed(derived, ownerScope)) continue;
          owned.add(derived.id);
          if (!absentReadsAsSeed(derived)) notAsDefault.add(derived.id);
        }
      }
      return {
        owned: [...owned],
        absentAsDefault: [...owned].filter((id) => !notAsDefault.has(id)),
      };
    };
    // A piece whose result document is narrower than the space holds a
    // pattern pointer in each viewer's instance of it, and runs a program
    // for each pointer those instances hold.
    const scoped = this.#scopedPieces.get(this.#getDocKey(rootCell));
    if (scoped !== undefined) {
      if (scoped.programs.size === 0) return undefined;
      return {
        computesNothing: false,
        enclosing,
        followsOrigin: scoped.originInstances.size > 0,
        ...ownedBy(
          [...scoped.programs.values()].map((program) =>
            this.#resolveToPattern(program)
          ),
        ),
      };
    }
    const read = this.#runtime.readTx();
    restrictToLocalReads(read.tx);
    let ref: ReturnType<typeof getPatternIdentityRef>;
    let followsOrigin: boolean;
    try {
      const reading = rootCell.withTx(read);
      ref = getPatternIdentityRef(reading);
      followsOrigin = typeof reading.getMetaRaw("patternSource") === "string";
    } catch (error) {
      if (validateLocalReadBasis(read) === undefined) throw error;
      return undefined;
    } finally {
      read.clearReadOnly?.();
      read.abort("pattern pointer read complete");
    }
    if (ref === undefined) return undefined;
    const loaded = this.#runtime.patternManager
      .artifactFromIdentitySyncInSpace(
        ref.identity,
        ref.symbol,
        rootCell.space,
      );
    if (loaded === undefined) return undefined;
    const pattern = this.#resolveToPattern(loaded as Pattern);
    const installed = this.#cancels.get(this.#getDocKey(rootCell))
      ?.installedProgram?.();
    return {
      computesNothing: installed?.computesNothing === true &&
        installed.ref !== undefined &&
        patternIdentityKey(installed.ref) === patternIdentityKey(ref),
      enclosing,
      followsOrigin,
      ...ownedBy([pattern]),
    };
  }

  /**
   * Stop a pattern. This will cancel the pattern and all its children.
   *
   * TODO: This isn't a good strategy, as other instances might depend on behavior
   * provided here, even if the user might no longer care about e.g. the UI here.
   * A better strategy would be to schedule based on effects and unregister the
   * effects driving execution, e.g. the UI.
   *
   * @param resultCell - The result doc or cell to stop.
   */
  stop<T>(resultCell: Cell<T>): void {
    // An unresolved link start does not know its target yet, so it cannot be
    // indexed under the target's key. An explicit stop records the target on
    // every active attempt that has not discovered it; an attempt that later
    // resolves to the target observes the tombstone and terminates. The
    // tombstone lives only on the active token and is released when that start
    // settles. This step is what makes a stop authoritative over a start still
    // resolving; releaseChild() calls stopResult() directly and leaves such a
    // start to resolve into a result of its own.
    const key = this.#getDocKey(resultCell);
    for (const attempt of this.#activeStartAttempts) {
      if (!attempt.generationsByDoc.has(key)) {
        attempt.preResolutionStopKeys.add(key);
      }
    }
    this.#stopResult(resultCell);
    void this.#runtime.releaseUnreadDocuments();
  }

  #stopResult<T>(resultCell: Cell<T>): void {
    this.#runtime.sourceReconciler.unwatch(resultCell);
    const resultLink = resultCell.getAsNormalizedFullLink();
    this.#nodeIOBindings.release(resultLink);
    this.#patternNodeBindings.release(resultLink);
    const key = this.#getDocKey(resultCell);
    const setupKey = this.#getSetupKey(resultCell);
    this.#scopedChildOwners.delete(key);
    this.#independentlyStartedResults.delete(key);
    this.#transientStarts.delete(key);
    this.#registrationsInstalledByRefusedRuns.delete(key);
    // TODO(hixie): This reaches every pending commit-gated start for the result,
    // which is wider than a release's authority: one that another launch
    // scheduled goes too. Narrowing it needs the release to name the pending
    // start its own launch created, the way it already names the registration
    // it installed.
    this.#cancelPendingDeferredStarts(key);
    if ((this.#activeStartAttemptsByDoc.get(key)?.size ?? 0) > 0) {
      this.#startGenerationByDoc.set(
        key,
        (this.#startGenerationByDoc.get(key) ?? 0) + 1,
      );
    } else {
      // No asynchronous continuation can observe this generation. Avoid
      // retaining one entry per stopped piece for the runtime's lifetime.
      this.#startGenerationByDoc.delete(key);
    }
    const cancel = this.#cancels.get(key);
    try {
      cancel?.();
    } finally {
      this.#cancels.delete(key);
      this.#locallyCommittedHandlerResultStarts.delete(key);
      if (cancel !== undefined) {
        this.#allCancels.delete(cancel);
        // Only a piece that was actually running is safe to restart from its
        // already-assembled local cells. Stopping an unresolved/storage-only
        // target must not bypass dependency sync and snapshot rehydration on a
        // later explicit start.
        // A keyless piece's pointer is session-side (never stamped durably),
        // so fall through to it.
        const stoppedIdentity = getPatternIdentityRef(resultCell) ??
          this.#sessionPatternPointer(resultCell);
        if (stoppedIdentity !== undefined) {
          this.#locallyStoppedResults.set(
            setupKey,
            patternIdentityKey(stoppedIdentity),
          );
        } else {
          this.#locallyStoppedResults.delete(setupKey);
        }
      }
    }
  }

  #trackStartAttempt(attempt: StartAttempt, key: string): void {
    if (attempt.generationsByDoc.has(key)) return;
    attempt.generationsByDoc.set(
      key,
      this.#startGenerationByDoc.get(key) ?? 0,
    );
    let active = this.#activeStartAttemptsByDoc.get(key);
    if (active === undefined) {
      active = new Set();
      this.#activeStartAttemptsByDoc.set(key, active);
    }
    active.add(attempt);
  }

  #finishStartAttempt(attempt: StartAttempt): void {
    this.#activeStartAttempts.delete(attempt);
    for (const key of attempt.generationsByDoc.keys()) {
      if (this.#inFlightStartsByDoc.get(key) === attempt) {
        this.#inFlightStartsByDoc.delete(key);
      }
      const active = this.#activeStartAttemptsByDoc.get(key);
      if (active?.delete(attempt) && active.size === 0) {
        this.#activeStartAttemptsByDoc.delete(key);
        this.#startGenerationByDoc.delete(key);
      }
    }
    attempt.generationsByDoc.clear();
    attempt.preResolutionStopKeys.clear();
  }

  #isStartAttemptCurrent(attempt: StartAttempt): boolean {
    if (attempt.lifecycleEpoch !== this.#lifecycleEpoch) return false;
    for (const [key, generation] of attempt.generationsByDoc) {
      if (attempt.preResolutionStopKeys.has(key)) return false;
      if ((this.#startGenerationByDoc.get(key) ?? 0) !== generation) {
        return false;
      }
    }
    return true;
  }

  /**
   * True when the attempt's view of one doc is still current: the doc was
   * discovered, and no stop has tombstoned it or moved its generation since.
   * The whole-attempt check above ranges over every doc a link chain visited,
   * which is the right guard while the cascade is still resolving; claiming
   * the target's lifetime at settle time asks about the target alone, because
   * a stop of an intermediate link doc does not touch the target's
   * registration. A target in a space under view replication is reported
   * without the whole-attempt check, so a tombstone is checked here too.
   */
  #isStartAttemptCurrentFor(
    attempt: StartAttempt,
    key: `${MemorySpace}/${ScopeKey}/${URI}`,
  ): boolean {
    if (attempt.lifecycleEpoch !== this.#lifecycleEpoch) return false;
    if (attempt.preResolutionStopKeys.has(key)) return false;
    const generation = attempt.generationsByDoc.get(key);
    return generation !== undefined &&
      (this.#startGenerationByDoc.get(key) ?? 0) === generation;
  }

  /**
   * Helper for the pattern watcher, which records `load` as in flight until
   * it settles, for the watcher registration `follows` of the piece
   * `pieceKey` names.
   */
  #trackWatcherPatternLoad(
    pieceKey: string,
    follows: WatcherFollows,
    load: Promise<unknown>,
  ): void {
    this.#pendingWatcherPatternLoads.add(load);
    follows.pending.add(load);
    this.#watcherFollowsByPiece.set(pieceKey, follows);
    load.finally(() => {
      this.#pendingWatcherPatternLoads.delete(load);
      follows.pending.delete(load);
      if (
        follows.pending.size === 0 &&
        this.#watcherFollowsByPiece.get(pieceKey) === follows
      ) {
        this.#watcherFollowsByPiece.delete(pieceKey);
      }
    });
  }

  /**
   * Settle in-flight pointer roll-forward COMMITS — bounded local work,
   * awaited by dispose() before the storage sessions they write through
   * close. Deliberately excludes watcher pattern LOADS: a load can be
   * arbitrarily slow or wedged, and its post-settle work is already
   * lifecycle-epoch-guarded.
   */
  async settlePointerCommits(): Promise<void> {
    while (this.#pendingPointerCommits.size > 0) {
      await Promise.allSettled([...this.#pendingPointerCommits]);
    }
  }

  /**
   * Resolves once the pattern watcher of the running piece `resultCell` names
   * has finished following every move of the piece's pattern pointer it has
   * observed. The piece then runs the pattern its pointer names, unless a
   * follow failed, which is logged and leaves the piece on the pattern it was
   * running. Resolves at once when nothing is in flight, as for a piece that
   * is not running, and resolves when the piece is stopped with a follow in
   * flight, whose remaining work has no effect. A piece started again by then
   * has a watcher of its own, whose follows this goes on to wait for. A
   * subpath cell stands for its root document.
   *
   * The watcher observes a move in a scheduler pass, so a caller that has
   * just committed one awaits `Runtime.idle()` before calling this. Following
   * a move reads from storage, which `idle()` does not wait for: the writer
   * authority the incoming pattern inherits, and the documents the incoming
   * pattern reads that this replica lacks. A pattern this runtime does not
   * hold is also loaded, so this waits as long as that load takes.
   *
   * Not covered: the commit that rolls back a pointer naming a pattern that
   * cannot be loaded, and, on a runtime that seals its writes into a serving
   * wave, the re-instantiation. That one follows the wave's settlement, and a
   * wave settles after the cycle that sealed into it has ended, so a caller
   * running within that cycle could not wait for it.
   */
  patternPointerFollowed<T>(resultCell: Cell<T>): Promise<void> {
    const link = resultCell.getAsNormalizedFullLink();
    const rootCell = link.path.length > 0
      ? this.#runtime.getCellFromLink({ ...link, path: [] })
      : resultCell;
    return this.#watcherFollowsSettled(this.#getDocKey(rootCell));
  }

  /**
   * Helper for `patternPointerFollowed()` and `pendingPatternChangeFor()`,
   * which resolves once the piece whose doc key is `key` has no follow in
   * flight, or once the watcher registration that started them is cancelled.
   */
  async #watcherFollowsSettled(key: string): Promise<void> {
    // A settled follow's continuation can start another, so the entry is read
    // again after each wait. A cancelled registration's follows run on to no
    // effect, so the wait ends with the cancellation, unless the piece has
    // been started again and its new registration has a follow in flight,
    // which the entry then names.
    let follows: WatcherFollows | undefined;
    while ((follows = this.#watcherFollowsByPiece.get(key)) !== undefined) {
      const cancelled = await Promise.race([
        Promise.allSettled([...follows.pending]).then(() => false),
        follows.cancelled.then(() => true),
      ]);
      if (cancelled && this.#watcherFollowsByPiece.get(key) === follows) {
        return;
      }
    }
  }

  /**
   * TESTS ONLY: settle in-flight watcher pattern loads AND any pointer
   * roll-forward commits they spawn; loops because a roll-forward is
   * created inside its load chain. The deterministic synchronization point
   * under the frozen-clock preload, where wall-clock polling cannot observe
   * this work. Never called from dispose() — a held load would hang
   * teardown.
   */
  async idlePointerMaintenance(): Promise<void> {
    while (
      this.#pendingWatcherPatternLoads.size > 0 ||
      this.#pendingPointerCommits.size > 0
    ) {
      await Promise.allSettled([
        ...this.#pendingWatcherPatternLoads,
        ...this.#pendingPointerCommits,
      ]);
    }
  }

  /**
   * TESTS ONLY: settle in-flight catch-up recoveries of commit-gated starts
   * (see `#catchUpAndStartOnStaleRead()`). Loops in case a settled
   * recovery's continuation schedules another. Never called from dispose():
   * the readiness gate a recovery awaits is a session catch-up, which a
   * closing runtime need never reach — a cancelled ownership is what stops
   * the work there.
   */
  async idleDeferredStartCatchUps(): Promise<void> {
    while (this.#pendingDeferredStartCatchUps.size > 0) {
      await Promise.allSettled([...this.#pendingDeferredStartCatchUps]);
    }
  }

  /**
   * TESTS ONLY: settle self-minted piece-instantiation commits and any
   * one-shot recovery they schedule. Never called from dispose(): a readiness
   * gate or serving wave can remain open until its host closes or abandons it,
   * while lifecycle guards already prevent a settled continuation from
   * reviving stopped work.
   */
  async idlePieceInstantiationSettlements(): Promise<void> {
    while (this.#pendingPieceInstantiationSettlements.size > 0) {
      await Promise.allSettled([
        ...this.#pendingPieceInstantiationSettlements,
      ]);
    }
  }

  stopAll(): void {
    // Invalidate every asynchronous start continuation before canceling live
    // registrations. In-flight snapshot listings may still resolve after
    // storage teardown, but they can neither publish a cache nor call
    // `#startCore()` under the new epoch.
    this.#lifecycleEpoch++;
    // The epoch change already makes every held attempt non-current, so no
    // later start can join one; dropping the index releases the attempts too.
    this.#inFlightStartsByDoc.clear();
    this.#independentlyStartedResults.clear();
    this.#transientStarts.clear();
    this.#registrationsInstalledByRefusedRuns.clear();
    for (const key of [...this.#pendingDeferredStarts.keys()]) {
      this.#cancelPendingDeferredStarts(key);
    }
    this.#pendingDeferredStarts.clear();
    // Cancel all tracked operations
    for (const cancel of this.#allCancels) {
      try {
        cancel();
      } catch (error) {
        console.warn("Error canceling operation:", error);
      }
    }
    this.#allCancels.clear();
    this.#cancels.clear();
    this.#scopedChildOwners.clear();
    // Clear the result pattern cache as well, since the actions have been
    // canceled
    this.#resultPatternCache.clear();
    this.#nodeIOBindings.clear();
    this.#patternNodeBindings.clear();
    this.#locallyPreparedResults.clear();
    this.#presyncNamedInstances.clear();
    this.#locallyStoppedResults.clear();
    this.#locallyCommittedHandlerResultStarts.clear();
    this.#startGenerationByDoc.clear();
    this.#activeStartAttemptsByDoc.clear();
    for (const attempt of this.#activeStartAttempts) {
      attempt.generationsByDoc.clear();
      attempt.preResolutionStopKeys.clear();
    }
    this.#activeStartAttempts.clear();
  }

  #instantiateNode(
    tx: IExtendedStorageTransaction,
    node: Node,
    resultCell: Cell<any>,
    addCancel: AddCancel,
    pattern: Pattern,
    schedulerRehydration: SchedulerRehydrationSubscriptionOptions,
  ) {
    const plan = this.#nodePlan(tx, node, resultCell, pattern);
    switch (plan.kind) {
      case "javascript":
        this.#instantiateJavaScriptNode(
          tx,
          plan,
          resultCell,
          addCancel,
          pattern,
          schedulerRehydration,
        );
        break;
      case "raw":
        this.#instantiateRawNode(
          tx,
          plan,
          resultCell,
          addCancel,
          pattern,
          schedulerRehydration,
        );
        break;
      case "passthrough":
        this.#instantiatePassthroughNode(
          tx,
          plan,
          resultCell,
          addCancel,
          pattern,
          schedulerRehydration,
        );
        break;
      case "pattern":
        this.#instantiatePatternNode(
          tx,
          plan,
          resultCell,
          addCancel,
          pattern,
          schedulerRehydration,
        );
        break;
    }
  }

  /**
   * The plan for `node` on `resultCell`: its module resolved through the
   * registry, its bindings bound to the piece's argument and result
   * documents, and the links those bindings read and write through.
   * `undefined` for a dynamic node, which nothing instantiates. The
   * bindings bind against the piece's argument document, or against
   * `argumentLink` where a caller supplies one: the pre-sync of a fresh run
   * binds against a stand-in holding the caller's argument, since setup has
   * not written the document yet. Binding resolution is op-wiring
   * machinery: the write-redirect walk reads alias shells and plumbing
   * containers' child paths, and those reads must not consume `*`-path
   * membership templates (machineryRead; template-population §6, the SC-8
   * machinery-read boundary).
   *
   * A plan has two parts. The bindings read nothing through a transaction,
   * and the runner holds the ones the first plan of a node computes for
   * every later plan of it — a pre-sync's, a name-sync's, the node's
   * instantiation's (`#nodeIOBinding()`, `#bindPatternNode()`). What the
   * bound outputs redirect to is read through `tx` on every call, so each
   * caller's transaction records the reads its plan rests on, and a plan
   * follows a redirect written since the last one.
   */
  #nodePlan(
    tx: IExtendedStorageTransaction,
    node: Node,
    resultCell: Cell<any>,
    pattern: Pattern,
    argumentLink?: NormalizedFullLink,
  ): NodePlan {
    const nodeModule = node.module;
    // `.asScope(scope)` records its scope on the *ref* module (the node's
    // module), but resolving the ref swaps in the registry's module — so
    // hand the declared default scope to the registry, or it is silently
    // dropped and the node falls back to "space". The registry owns
    // applying it, because the copy it takes to do so must also carry
    // the module's `debugName` (its policy identity) across.
    let module = nodeModule;
    let moduleRefName: string | undefined;
    while (module.type === "ref") {
      moduleRefName = module.implementation as string;
      module = this.#runtime.moduleRegistry.getModule(
        moduleRefName,
        module.defaultScope,
      );
    }
    const resolved = module;
    switch (resolved.type) {
      case "javascript":
      case "passthrough":
        return tx.runWithAmbientReadMeta(machineryRead, () => {
          const binding = this.#nodeIOBinding(
            node,
            resultCell,
            pattern,
            resolved.type,
            moduleRefName,
            argumentLink ?? getMetaLink(resultCell, "argument")!,
          );
          return {
            kind: resolved.type as "javascript" | "passthrough",
            module: resolved,
            inputs: binding.inputs,
            outputs: binding.outputs,
            writes: findAllWriteRedirectCells(binding.outputs, resultCell, {
              followRedirectChains: !cellUsesLocalReads(resultCell),
            }),
            inputsCell: binding.inputsCell.withTx(tx),
          };
        });
      case "raw":
        return tx.runWithAmbientReadMeta(machineryRead, () => ({
          kind: "raw",
          module: resolved,
          moduleRefName,
          ...this.#buildRawNodeInputs(
            tx,
            resolved,
            node,
            resultCell,
            pattern,
            moduleRefName,
            argumentLink,
          ),
        }));
      case "pattern":
        return this.#patternNodePlan(
          tx,
          resolved,
          node,
          resultCell,
          pattern,
          argumentLink,
        );
      default:
        throw new Error(`Unknown module type: ${resolved.type}`);
    }
  }

  /**
   * The plan `#nodePlan()` gives `node`, a node of `pattern` whose module is
   * the sub-pattern module `module`.
   */
  #patternNodePlan(
    tx: IExtendedStorageTransaction,
    module: Module,
    node: Node,
    resultCell: Cell<any>,
    pattern: Pattern,
    argumentLink?: NormalizedFullLink,
  ): NodePlan & { kind: "pattern" } {
    return tx.runWithAmbientReadMeta(machineryRead, () => ({
      kind: "pattern" as const,
      module,
      ...this.#bindPatternNode(
        tx,
        module,
        node,
        resultCell,
        pattern,
        argumentLink,
      ),
    }));
  }

  /**
   * Binds the inputs and outputs of `node`, a javascript, passthrough or
   * raw node of `pattern`, on `resultCell` against `argumentCellLink`, or
   * returns the binding held for them. `moduleType` is the type of the
   * module the node resolved to and `moduleRefName` the registry name it
   * resolved from, when it resolved from one.
   *
   * The binding reads nothing through a transaction: it is a function of
   * the node, the pattern's manifest and argument schema, and the two
   * links. What a plan reads through its transaction, the redirect chains
   * its outputs write through, is resolved by each plan in its own.
   *
   * A binding against a stand-in argument, an immutable document a pre-sync
   * builds for an instance with no stored argument, is never held: the
   * instance's instantiation binds against the argument document its setup
   * writes, so no later plan has that argument link.
   */
  #nodeIOBinding(
    node: Node,
    resultCell: Cell<any>,
    pattern: Pattern,
    moduleType: Module["type"],
    moduleRefName: string | undefined,
    argumentCellLink: NormalizedFullLink | undefined,
  ): NodeIOBinding {
    const bind = (): NodeIOBinding => {
      this.#nodeBindingRecorder?.(
        resultCell.getAsNormalizedFullLink().id,
        node,
      );
      const options = {
        derivedInternalCells: pattern.derivedInternalCells,
        argumentCapSchema: pattern.argumentSchema,
      };
      const inputs = unwrapOneLevelAndBindToDoc(
        node.inputs,
        argumentCellLink,
        resultCell,
        options,
      );
      const outputs = unwrapOneLevelAndBindToDoc(
        node.outputs,
        argumentCellLink,
        resultCell,
        options,
      );

      // For the list builtins, replace a pattern-valued input (the `op`) with
      // a compact `{ $patternRef }` sentinel when its content-addressed entry
      // ref is known. This is the post-eval moment where the in-memory op
      // object (linked to its original via `noteDerivedCopy`, preserved
      // through binding) carries its `{ identity, symbol }`; the sentinel
      // then survives the immutable-cell JSON round-trip, so the builtin
      // resolves the live canonical pattern by identity instead of
      // deserializing the embedded graph. A KEYLESS op is never substituted
      // (its session identity must not land durably); the returned mint is
      // registered below, once the inputs doc's address is known, as this
      // session's resolution hint for the builtin.
      const keylessOpRef = moduleType === "raw"
        ? this.#substituteOpPatternRefs(moduleRefName, inputs)
        : undefined;

      // The input bindings are about to cross into the data model, and a
      // pattern author can bind a builder artifact (a handler, a pattern) as
      // an ordinary input value at any depth. Each is replaced with its
      // serialized form on the way, so what crosses is representable -- by
      // the walk INSIDE `getImmutableCell`, not by a call here. That it
      // happens there and not alongside the `op` substitution above is what
      // keeps it clear of `findAllWriteRedirectCells`, which walks the same
      // bindings for a different purpose and must see them as bound.
      const inputsCell = this.#runtime.getImmutableCell(
        resultCell.space,
        inputs,
        undefined,
      );
      if (keylessOpRef !== undefined) {
        // The keyless op's in-session resolution hint (see
        // `#substituteOpPatternRefs`): the builtin reads the embedded graph
        // from this immutable doc and resolves the pristine minted artifact
        // through this registration instead (the embedded round-trip's defer
        // corruption never engages in-session, and nothing keyless is
        // durable).
        this.#runtime.patternManager.registerKeylessOpResolution(
          opInputsDocKey(inputsCell),
          keylessOpRef,
        );
      }
      return { inputs, outputs, inputsCell };
    };
    if (isStandInArgument(argumentCellLink)) return bind();
    return this.#nodeIOBindings.bindingFor({
      ...this.#bindingSubjectMembers(node, pattern),
      resultLink: resultCell.getAsNormalizedFullLink(),
      argumentLink: argumentCellLink,
      variant: bindingVariant(moduleType, moduleRefName),
    }, bind);
  }

  /**
   * How a binding's subject names `node` and `pattern`
   * (`NodeBindingSubjectMember`): the pattern by its content identity when
   * it has one, and the node by its position among the pattern's nodes,
   * since every pattern object of one identity — the one embedded in a
   * parent's graph, the one loaded by identity for the instance's own start
   * — holds the same nodes at the same positions; both by object identity
   * otherwise.
   */
  #bindingSubjectMembers(
    node: Node,
    pattern: Pattern,
  ): { node: NodeBindingSubjectMember; pattern: NodeBindingSubjectMember } {
    const identity = this.#patternSubjectMember(pattern);
    const position = typeof identity === "string"
      ? pattern.nodes.indexOf(node)
      : -1;
    return position === -1
      ? { node, pattern }
      : { node: position, pattern: identity };
  }

  /**
   * How a binding's subject names `pattern`: by its content identity when
   * it has one, and by the object otherwise.
   */
  #patternSubjectMember(pattern: Pattern): NodeBindingSubjectMember {
    const ref = this.#runtime.patternManager.getArtifactEntryRef(pattern);
    return ref === undefined ? pattern : patternIdentityKey(ref);
  }

  #collectStaticRedirectWriteTargets(
    tx: IExtendedStorageTransaction,
    outputCells: readonly NormalizedFullLink[],
  ): NormalizedFullLink[] {
    return this.#collectStaticRedirectWriteTargetsWithCompleteness(
      tx,
      outputCells,
    ).targets;
  }

  #collectStaticRedirectWriteTargetsWithCompleteness(
    tx: IExtendedStorageTransaction,
    outputCells: readonly NormalizedFullLink[],
  ): { targets: NormalizedFullLink[]; complete: boolean } {
    if (usesLocalReads(tx)) return { targets: [], complete: false };
    // Write redirects are the static writable-output form: resolving them here
    // lets pull-mode indexing treat the resolved target like a normal declared
    // write. Dynamic writable-input writes use materializer envelopes instead.
    // `outputCells` holds only the write redirects `findAllWriteRedirectCells()`
    // finds in a node's outputs.
    if (outputCells.length === 0) return { targets: [], complete: true };

    // Redirect-target resolution is op-wiring machinery (machineryRead):
    // its reads must not consume `*`-path membership templates.
    return tx.runWithAmbientReadMeta(machineryRead, () => {
      const targets: NormalizedFullLink[] = [];
      let complete = true;
      for (const output of outputCells) {
        try {
          const { overwrite: _overwrite, ...target } = resolveLink(
            this.#runtime,
            tx,
            output,
            "writeRedirect",
          );
          targets.push(target);
        } catch (error) {
          complete = false;
          // Some setup paths have not fully materialized metadata redirects
          // yet. Leave those to runtime dependency collection after the action
          // has run, but keep debug context for unexpected resolution failures.
          logger.debug("static-redirect-write-target", () => [
            "Unable to resolve static redirect write target",
            { output, error },
          ]);
        }
      }
      return { targets: dedupeNormalizedLinks(targets), complete };
    });
  }

  #collectStaticReadTargetsWithCompleteness(
    tx: IExtendedStorageTransaction,
    inputCells: readonly NormalizedFullLink[],
  ): { targets: NormalizedFullLink[]; complete: boolean } {
    if (usesLocalReads(tx)) return { targets: [], complete: false };
    // Declared inputs can point through their argument-slot redirect and then
    // through an ordinary link to the effective source cell. Resolve the full
    // static chain so the completeness certificate covers the same target the
    // action transaction will record at runtime.
    //
    // A dependency-discovery read (specs#100's §18.6.2 class), as
    // `#populateDeclaredSchedulerReads()` is: it carries that site's
    // `schedulerDependencyRead`, which decides what it consumes, beside
    // `machineryRead` (`STATIC_READ_TARGET_READ`, whose module holds the
    // marker naming that pull request). Both
    // read the action's declared inputs through their links; that one makes
    // the reactivity log cover them for the scheduler's subscriptions, and
    // this one names the cells they reach in the scheduler's certificate of
    // the action's reads. Either record decides only whether and when the
    // action runs, and nothing the transaction resolving it writes is taken
    // from it. The action's own run reads the same links as ordinary reads,
    // so their labels and the read ceiling are weighed there, where the value
    // is consumed. The class is narrower than §8.10.1, which excludes such
    // reads from a transaction used only for dependency discovery: inside
    // this committing one the read leaves the flow join and read ceilings
    // only, and stays a consumed input and a conflict dependency.
    return tx.runWithAmbientReadMeta(STATIC_READ_TARGET_READ, () => {
      const targets: NormalizedFullLink[] = [];
      let complete = true;
      for (const input of inputCells) {
        try {
          const { overwrite: _overwrite, ...target } = resolveLink(
            this.#runtime,
            tx,
            input,
            "value",
          );
          targets.push(target);
        } catch (error) {
          complete = false;
          logger.debug("static-read-target", () => [
            "Unable to resolve static read target",
            { input, error },
          ]);
        }
      }
      return { targets: dedupeNormalizedLinks(targets), complete };
    });
  }

  #populateDeclaredSchedulerReads(
    reads: readonly NormalizedFullLink[],
    depTx: IExtendedStorageTransaction,
  ): void {
    depTx.runWithAmbientReadMeta(schedulerDependencyRead, () => {
      this.#populateDeclaredSchedulerReadsInner(reads, depTx);
    });
  }

  #populateDeclaredSchedulerReadsInner(
    reads: readonly NormalizedFullLink[],
    depTx: IExtendedStorageTransaction,
  ): void {
    // For event preflight, writable-input links are narrower than traversing
    // captured argument objects and avoid treating broad closures as demand.
    for (const read of reads) {
      let target = read;
      if (read.overwrite === "redirect") {
        try {
          const { overwrite: _overwrite, ...resolved } = resolveLink(
            this.#runtime,
            depTx,
            read,
            "writeRedirect",
          );
          target = resolved;
        } catch (error) {
          logger.debug("scheduler-read-redirect", () => [
            "Unable to resolve scheduler read redirect",
            { read, error },
          ]);
        }
      }
      this.#runtime.getCellFromLink(target, target.schema, depTx)?.get();
    }
  }

  #populateHandlerEventSchedulerReads(
    argumentSchema: JSONSchema | undefined,
    resultCell: Cell<any>,
    event: unknown,
    depTx: IExtendedStorageTransaction,
  ): void {
    if (
      !isObjectOrArray(argumentSchema) ||
      !isObjectOrArray(argumentSchema.properties) ||
      argumentSchema.properties.$event === undefined
    ) {
      return;
    }
    const eventSchema = argumentSchema.properties.$event;

    const eventDependencySchema = cfcSchemaWithInheritedDefs(
      { type: "object", properties: { $event: eventSchema as JSONSchema } },
      resolveExternalRootRefForStructure(argumentSchema).$defs,
    );
    const inputsCell = this.#runtime.getImmutableCell(
      resultCell.space,
      { $event: event },
      undefined,
      depTx,
    );
    inputsCell.asSchema(eventDependencySchema).get({
      traverseCells: true,
    });
  }

  #collectWritableCellArgumentLinks(
    argumentSchema: JSONSchema | undefined,
    value: unknown,
    resultCell: Cell<any>,
    writeInputPaths?: readonly (readonly string[])[],
  ): NormalizedFullLink[] {
    const links: NormalizedFullLink[] = [];
    const seen = new WeakMap<object, Set<string>>();

    const shouldCollectPath = (path: readonly string[]): boolean =>
      !writeInputPaths || writeInputPaths.length === 0 ||
      writeInputPaths.some((writePath) => pathsOverlap(path, writePath));

    const visit = (
      schema: unknown,
      currentValue: unknown,
      path: readonly string[],
    ): void => {
      if (!isObjectOrArray(schema)) return;
      const pathKey = JSON.stringify(path);
      const seenPaths = seen.get(schema);
      if (seenPaths?.has(pathKey)) return;
      if (seenPaths) {
        seenPaths.add(pathKey);
      } else {
        seen.set(schema, new Set([pathKey]));
      }

      // Ahead of the `asCell` branch below, deliberately. That branch collects
      // and returns, so a guard placed after it never sees a value standing at
      // an `asCell` or `writeonly` node -- and a link nested in an instance
      // there would be missed while the walk reported success.
      //
      // A `FabricSpecialObject` at a container position is INDEXED rather than
      // rebuilt, so nothing is decomposed. For a `FabricPrimitive` that settles
      // it: zero enumerable own properties, every keyed read yields
      // `undefined`, and a leaf holds no link to collect anyway.
      //
      // A `FabricInstance` is refused. A write-redirect link nested in its
      // codec contents is unreachable by property name, so passing one through
      // _misses_ that link -- and over-collection is this walker's safe
      // direction, which makes a miss the unsafe one.
      //
      // Nothing reaches this in production today, de facto rather than by
      // construction: a `FabricError` is ungated and exposed to pattern
      // authors, so what keeps this safe is that no action argument yet
      // carries one.
      //
      // TODO(danfuzz): descend by codec-mediated traversal into instance
      // state, at which point this becomes a walk rather than a refusal.
      if (currentValue instanceof FabricInstance) {
        refuseFabricInstance(
          currentValue,
          "when collecting writable cell links from an argument",
        );
      }

      const asCell = schema.asCell;
      if (
        Array.isArray(asCell) &&
        asCell.some((entry) => {
          const kind = ContextualFlowControl.getAsCellKind(entry);
          return kind === "cell" || kind === "writeonly";
        })
      ) {
        if (shouldCollectPath(path)) {
          const redirectLinks = findAllWriteRedirectCells(
            currentValue,
            resultCell,
            { followRedirectChains: !cellUsesLocalReads(resultCell) },
          );
          for (const link of redirectLinks) links.push(link);
        }
        return;
      }

      // Keyword descent via the shared walk (a keyword missed here means asCell
      // markers escaping write tracking). The value-position keywords align
      // value and path — a named property or undeclared-key
      // (`additionalProperties`) at its key, a tuple slot at its index, `items`
      // elements past the slots at theirs — falling back to the conservative
      // same-value/same-path visit when value and schema misalign. Combinator
      // branches and `not` genuinely describe the same position: same value,
      // same path. `not` is included deliberately: a nested `not` (not-of-not)
      // re-selects values that DO match the inner subschema, so skipping it
      // could let an asCell marker escape tracking; over-collection is this
      // walker's safe direction (mirrors joinSchema's `not` union).
      //
      forEachSubschema(schema as JSONSchema, (child, keyword, key, index) => {
        switch (keyword) {
          case "properties":
            if (isObjectOrArray(currentValue)) {
              visit(child, currentValue[key!], [...path, key!]);
            }
            return;
          case "prefixItems":
            visit(
              child,
              Array.isArray(currentValue) ? currentValue[index!] : currentValue,
              [...path, String(index!)],
            );
            return;
          case "items":
            if (Array.isArray(currentValue)) {
              // `items` covers the elements past the tuple slots (2020-12).
              const start = Array.isArray(schema.prefixItems)
                ? schema.prefixItems.length
                : 0;
              for (let i = start; i < currentValue.length; i++) {
                visit(child, currentValue[i], [...path, String(i)]);
              }
            } else {
              visit(child, currentValue, path);
            }
            return;
          case "additionalProperties":
            if (isObjectNotArray(currentValue)) {
              // Covers only the keys `properties` does not declare.
              const declaredKeys = isObjectOrArray(schema.properties)
                ? new Set(Object.keys(schema.properties))
                : undefined;
              for (const [k, v] of Object.entries(currentValue)) {
                if (declaredKeys?.has(k)) continue;
                visit(child, v, [...path, k]);
              }
            } else {
              visit(child, currentValue, path);
            }
            return;
          default:
            visit(child, currentValue, path);
            return;
        }
      });
    };

    visit(argumentSchema, value, []);
    return dedupeNormalizedLinks(links);
  }

  #moduleHasOpaqueResult(module: Module): boolean {
    const resultSchema = module.resultSchema;
    return isObjectOrArray(resultSchema) &&
      Array.isArray(resultSchema.asCell) &&
      resultSchema.asCell.includes("opaque");
  }

  #collectArgumentSchedulerReadLinks(
    argumentSchema: JSONSchema | undefined,
    value: unknown,
    resultCell: Cell<any>,
  ): { links: NormalizedFullLink[]; forwarded: NormalizedFullLink[] } {
    const links: NormalizedFullLink[] = [];
    const forwarded: NormalizedFullLink[] = [];
    const seen = new WeakMap<object, Set<unknown>>();
    // The argument schema at rest can be a `cid:` reference, whose
    // definitions live on the document it names.
    const argumentRoot = isObjectNotArray(argumentSchema)
      ? resolveExternalRootRefForStructure(argumentSchema)
      : undefined;
    const rootDefinitions = argumentRoot?.$defs;

    // Whether `schema` declares its position opaque, itself, through a
    // reference, or in every arm of a union a present value can take. A shape
    // this does not recognize reads as not opaque, which only reads more, and
    // that includes a reference leading back to one it is following.
    const declaredOpaque = (
      schema: unknown,
      following: ReadonlySet<string> = new Set(),
    ): boolean => {
      if (!isObjectNotArray(schema)) return false;
      const ref = typeof schema.$ref === "string" ? schema.$ref : undefined;
      if (ref !== undefined && following.has(ref)) return false;
      const followed = ref === undefined
        ? following
        : new Set([...following, ref]);
      const inherited = cfcSchemaWithInheritedDefs(
        schema as JSONSchema,
        rootDefinitions,
      );
      const resolved = isObjectNotArray(inherited)
        ? ContextualFlowControl.resolveSchemaRefs(inherited as JSONSchemaObj) ??
          inherited
        : inherited;
      if (!isObjectNotArray(resolved)) return false;
      // The outermost `asCell` entry is the position's own handle, and the
      // entries after it describe what that handle holds. `Stream<void>` is
      // `["stream", "opaque"]`: a stream, sent to through its link, whose
      // payload is what is opaque.
      const isOpaque = (candidate: JSONSchema) =>
        ContextualFlowControl.getAsCellKind(
          ContextualFlowControl.getAsCellValues(candidate)[0],
        ) === "opaque";
      if (isOpaque(schema as JSONSchema) || isOpaque(resolved)) return true;
      const arms = resolved.anyOf ?? resolved.oneOf;
      if (!Array.isArray(arms)) return false;
      const present = arms.filter((arm) =>
        !isObjectNotArray(arm) ||
        (arm.type !== "undefined" && arm.type !== "null")
      );
      return present.length > 0 &&
        present.every((arm) => declaredOpaque(arm, followed));
    };

    const visit = (schema: unknown, currentValue: unknown): void => {
      // Sigil-only: the value is post-unwrap, where the only `$alias`
      // records left belong to embedded Pattern values (their `defer`
      // bookkeeping resolves them at that pattern's own instantiation) —
      // parsing one here would read it at the wrong nesting level.
      if (isWriteRedirectLink(currentValue)) {
        const link = parseLink(currentValue, resultCell);
        // An opaque input is forwarded and never read, so its writers owe the
        // reader nothing.
        if (declaredOpaque(schema)) {
          forwarded.push(link);
          return;
        }
        links.push({
          ...link,
          schema: combineOptionalSchema(
            schema === undefined ? undefined : cfcSchemaWithInheritedDefs(
              schema as JSONSchema,
              rootDefinitions,
            ),
            link.schema,
          ),
        });
        return;
      }
      if (isCellLink(currentValue)) {
        return;
      }
      if (!isObjectOrArray(schema)) return;
      const seenValues = seen.get(schema) ?? new Set<unknown>();
      if (seenValues.has(currentValue)) return;
      seenValues.add(currentValue);
      seen.set(schema, seenValues);

      // Indexed, not rebuilt. Right for a `FabricPrimitive`: zero enumerable
      // own properties, and a leaf holds no link to collect.
      //
      // A `FabricInstance` is refused, for the same reason as the sibling walk
      // in `collectWritableCellArgumentLinks()`: a link in its codec contents
      // is unreachable by property name, so passing one through misses it, and
      // a miss is the unsafe direction here.
      //
      // Nothing reaches this in production today, de facto rather than by
      // construction.
      //
      // TODO(danfuzz): descend by codec-mediated traversal into instance
      // state, at which point this becomes a walk rather than a refusal.
      if (currentValue instanceof FabricInstance) {
        refuseFabricInstance(
          currentValue,
          "when collecting scheduler read links from an argument",
        );
      }
      if (isObjectOrArray(schema.properties) && isObjectOrArray(currentValue)) {
        for (const [key, propertySchema] of Object.entries(schema.properties)) {
          visit(propertySchema, currentValue[key]);
        }
      }

      if (Array.isArray(currentValue)) {
        // A tuple slot covers its exact index; `items` covers the indices
        // past the slots (2020-12). Under a `prefixItems`-only schema the
        // slots are the only elements visited.
        const prefixItems = Array.isArray(schema.prefixItems)
          ? schema.prefixItems
          : undefined;
        for (let index = 0; index < currentValue.length; index++) {
          const slotSchema =
            prefixItems !== undefined && index < prefixItems.length
              ? prefixItems[index]
              : schema.items;
          if (slotSchema !== undefined) {
            visit(slotSchema, currentValue[index]);
          }
        }
      }
      if (
        schema.additionalProperties !== undefined &&
        isObjectOrArray(currentValue)
      ) {
        const declaredKeys = isObjectOrArray(schema.properties)
          ? new Set(Object.keys(schema.properties))
          : undefined;
        for (const [key, propertyValue] of Object.entries(currentValue)) {
          if (declaredKeys?.has(key)) continue;
          visit(schema.additionalProperties, propertyValue);
        }
      }
      for (const key of ["anyOf", "oneOf", "allOf"] as const) {
        const branches = schema[key];
        if (Array.isArray(branches)) {
          for (const branch of branches) visit(branch, currentValue);
        }
      }
    };

    visit(argumentRoot ?? argumentSchema, value);
    return { links: dedupeNormalizedLinks(links), forwarded };
  }

  #resolveJavaScriptFunction(
    module: Module,
  ): ResolvedJavaScriptModule {
    // Resolution order (docs/specs/content-addressed-action-identity.md):
    // 1. content-addressed `$implRef` — resolve the registered builder
    //    artifact by `{ identity, symbol }` from the in-memory indexes (only
    //    trust-gated artifacts are indexed, so whatever resolves is
    //    builder-made — host pseudo-modules included) and run its
    //    implementation;
    // 2. the module's LIVE implementation, when it carries trust-gated
    //    identity facts — module-eval provenance (process-global,
    //    content-derived), or an entry ref THIS runtime's engine resolves to
    //    the same function (host pseudo-modules are registry-scoped: a host
    //    trust grant in another runtime of the same process proves nothing
    //    here). This is the in-memory instantiation path: a trusted module
    //    that never round-tripped through JSON has no `$implRef` property,
    //    but its function IS the artifact;
    // 3. the stringified-source fallback (SES-sandboxed, CFC-unverified) —
    //    test-built / never-verified modules. A forged fn carries neither
    //    provenance nor an entry ref, so it always lands here.
    const liveEntryRef = typeof module.implementation === "function"
      ? getArtifactEntryRef(module.implementation)
      : undefined;
    const liveTrusted = typeof module.implementation === "function" &&
        (getVerifiedProvenance(module.implementation) !== undefined ||
          (liveEntryRef !== undefined &&
            this.#runtime.harness.getVerifiedImplementation?.(
                liveEntryRef.identity,
                liveEntryRef.symbol,
              ) === module.implementation))
      ? module.implementation as (...args: any[]) => any
      : undefined;
    const fn: (...args: any[]) => any = this.#resolveByImplRef(module) ??
      liveTrusted ??
      this.#getFallbackJavaScriptImplementation(module);

    const namedFn = fn as { src?: string; name?: string };
    const name = namedFn.src || fn.name;

    return { fn, name };
  }

  /**
   * The module's content-addressed `$implRef` — the defining module's content
   * identity plus the registered artifact's export/`__cfReg` symbol — when it
   * is structurally whole. A ref missing either half addresses nothing, so it
   * reads the same as no ref at all, and every caller treats it that way.
   */
  #contentAddressedImplRef(
    module: Module,
  ): { identity: string; symbol: string } | undefined {
    const ref = (module as { $implRef?: { identity: string; symbol: string } })
      .$implRef;
    return ref && typeof ref.identity === "string" &&
        typeof ref.symbol === "string"
      ? ref
      : undefined;
  }

  /**
   * Resolve a module's implementation through its content-addressed
   * `$implRef`. Returns undefined when the module carries no usable ref or the
   * ref names an implementation this runtime never registered; the caller then
   * falls through to the module's live implementation, and failing that to the
   * stringified source.
   */
  #resolveByImplRef(
    module: Module,
  ): ((...args: any[]) => any) | undefined {
    const ref = this.#contentAddressedImplRef(module);
    if (!ref) {
      return undefined;
    }
    const artifact = this.#runtime.patternManager.artifactFromIdentitySync(
      ref.identity,
      ref.symbol,
    );
    if (artifact) {
      const implementation =
        (artifact as { implementation?: unknown }).implementation ?? artifact;
      if (typeof implementation === "function") {
        return implementation as (...args: any[]) => any;
      }
    }
    // Second-chance resolution through the engine's content-addressed
    // implementation index, which is strong for the whole session. The
    // artifact index consulted above is also session-lifetime and never
    // evicted — the pattern manager's bounded FIFO covers only the
    // module-namespace reuse cache — so this arm exists for the cases where
    // the two indexes genuinely diverge: a module verified-evaluated by the
    // engine without passing through the pattern manager's registration
    // (a standalone-Engine compile), and a post-flip graph that carries no
    // legacy ref and no body.
    return this.#runtime.harness.getVerifiedImplementation?.(
      ref.identity,
      ref.symbol,
    ) as ((...args: any[]) => any) | undefined;
  }

  /**
   * Attach a stable, content-addressed implementation identity
   * (`cf:module/<identity>:<symbol>`) to an action, derived from its module
   * implementation's verified provenance — NOT from the source location. This
   * keeps action identity / fingerprints independent of `.src` and its (broken)
   * source-map resolution: the discriminator is the hoisted `__cfReg`/export
   * `symbol`, not `:line:col`. No-op for implementations with no verified
   * provenance (host / dynamic / test builders); the scheduler then resolves
   * `getVerifiedProvenance` live or falls to a generated id.
   * See docs/specs/content-addressed-action-identity.md.
   */
  #applyImplementationHash(
    action: Action | EventHandler,
    implementation: unknown,
  ): void {
    const provenance = typeof implementation === "function"
      ? getVerifiedProvenance(implementation)
      : undefined;
    if (provenance?.identity) {
      (action as { implementationHash?: string }).implementationHash =
        provenance.symbol
          ? `cf:module/${provenance.identity}:${provenance.symbol}`
          : `cf:module/${provenance.identity}`;
    }
  }

  /**
   * The stream a handler node registers on, parsed from its `$event` input,
   * or `undefined` for an action node. A node is a handler exactly when its
   * module carries the handler wrapper, and its stream is whatever `$event`
   * names: nothing is read at that target, which holds no value for a stream.
   *
   * A node that is one thing and shaped like the other is refused. A handler
   * with no `$event` has nothing to register on. An action binding a `$event`
   * is the shape a handler lowered where a lift belongs takes, and running it
   * as an action would run a handler body as a computation.
   */
  #handlerStreamLink(
    module: Module,
    inputs: FabricExecValue,
    base: NormalizedFullLink,
    name: string | undefined,
  ): NormalizedFullLink | undefined {
    const event = isObjectOrArray(inputs) && "$event" in inputs
      ? inputs.$event
      : undefined;
    const label = name ? `node \`${name}\`` : "node";
    if (module.wrapper === "handler") {
      if (event === undefined) {
        throw new Error(`Handler ${label} has no \`$event\` input`);
      }
      // `$event` is builder-generated and always a sigil redirect link; a
      // residual `$alias` here could only be an embedded pattern's binding,
      // which must not be followed at this level.
      if (!isWriteRedirectLink(event)) {
        throw new Error(
          debugStr`Handler ${label}'s \`$event\` input is not a link (got: $quote,long${event})`,
        );
      }
      return parseLink(event, base);
    }
    if (event !== undefined) {
      throw new Error(
        `Lift ${label} binds a \`$event\` input, which only a handler takes`,
      );
    }
    return undefined;
  }

  #createPatternFrame(
    cause: unknown,
    pattern: Pattern,
    resultCell: Cell<any>,
    tx: IExtendedStorageTransaction,
    inHandler: boolean,
    implementationIdentity?: ImplementationIdentity,
    eventKey?: string,
  ): Frame {
    // `materialize()` reads through the binding's transaction, which the
    // frame releases once it commits (`transaction-hold.ts`), so that the
    // closure keeps none of its own.
    const binding: UnsafeBinding = {
      pattern,
      materialize: (path: readonly PropertyKey[]) =>
        resultCell.getAsQueryResult(path, binding.tx),
      space: resultCell.space,
      tx,
    };
    return pushFrameFromCause(cause, {
      unsafe_binding: binding,
      inHandler,
      frameKind: inHandler ? "handler" : "lift",
      // Freeze the handler's ambient clock to the dispatching event's instant
      // (see Frame.eventTime / sandboxDateNow). A handler invoked directly rather
      // than through event dispatch (a test, an internal call) has no dispatched
      // time, so capture the clock once here; it stays frozen for that run.
      ...(inHandler ? { eventTime: tx.dispatchedEventTime ?? Date.now() } : {}),
      ...(eventKey !== undefined ? { eventKey } : {}),
      runtime: this.#runtime,
      space: resultCell.space,
      tx,
      ...(implementationIdentity ? { implementationIdentity } : {}),
    });
  }

  #readJavaScriptArgument(
    module: Module,
    inputsCell: Cell<any>,
    tx: IExtendedStorageTransaction,
    options: { bindTxToSchema?: boolean } = {},
  ): { argument: any; isValidArgument: boolean } {
    const argument = module.argumentSchema !== undefined
      ? options.bindTxToSchema
        ? inputsCell.asSchema(module.argumentSchema).withTx(tx).get()
        : inputsCell.asSchema(module.argumentSchema).get()
      : inputsCell.getAsQueryResult([], tx);

    return {
      argument,
      isValidArgument: module.argumentSchema === false ||
        argument !== undefined,
    };
  }

  /**
   * What an action's argument was validated against and what it was
   * validated from, for the invalid-input diagnostics. The raw binding is
   * the inputs as bound — links unresolved — so building this reads no
   * document the argument schema does not, and registers nothing in the
   * action's transaction beyond what validating the argument already did.
   */
  #getJavaScriptInputState(
    module: Module,
    inputsCell: Cell<any>,
  ): { schema: Module["argumentSchema"]; raw: unknown } {
    return {
      schema: module.argumentSchema,
      raw: inputsCell.getRaw(),
    };
  }

  #updateInvalidInputFlag(
    name: string | undefined,
    isValidArgument: boolean,
    module: Module,
    inputsCell: Cell<any>,
  ): void {
    if (!name) return;

    if (!isValidArgument) {
      logger.flag(
        "action invalid input",
        `action:${name}`,
        true,
        this.#getJavaScriptInputState(module, inputsCell),
      );
      return;
    }

    logger.flag(
      "action invalid input",
      `action:${name}`,
      false,
    );
  }

  /**
   * Opt `tx` into multi-space writes for a cross-space child, accumulating the
   * commit order so every child space committed in this transaction is ordered
   * before `parentSpace`. Without accumulation, a second cross-space child would
   * replace the order with `[child2, parent]`, dropping `child1` to after the
   * parent (orderedCommitSpaces appends unlisted written spaces), which would
   * make the parent's link to `child1` durable before `child1`'s target.
   */
  enableCrossSpaceChildCommit(
    tx: IExtendedStorageTransaction,
    childSpace: MemorySpace,
    parentSpace: MemorySpace,
  ): void {
    // Public so the pattern builder (builder/pattern.ts
    // `optIntoInSpaceMultiSpaceCommit`) can opt a transaction into a
    // multi-space commit the moment a handler's `.inSpace(...)` target
    // resolves — before the cross-space write executes (e.g. appending to the
    // home `profiles` list, whose elements live in their own spaces).
    let childSpaces = this.#crossSpaceChildSpaces.get(tx);
    if (childSpaces === undefined) {
      childSpaces = [];
      this.#crossSpaceChildSpaces.set(tx, childSpaces);
    }
    if (childSpace !== parentSpace && !childSpaces.includes(childSpace)) {
      childSpaces.push(childSpace);
    }
    // All accumulated child spaces first, parent last.
    tx.enableMultiSpaceWrites?.([...childSpaces, parentSpace]);
  }

  /**
   * Helper for the handler paths, which returns the result cell of a handling:
   * its receipt, at `receiptLink` (`handlingReceiptLink()`).
   */
  #handlingReceiptCell(
    receiptLink: NormalizedFullLink,
    tx: IExtendedStorageTransaction,
  ): Cell<unknown> {
    return this.#runtime.getCellFromLink(receiptLink, undefined, tx);
  }

  async #handleJavaScriptHandlerResult(
    tx: IExtendedStorageTransaction,
    resultSchema: JSONSchema | undefined,
    result: any,
    resultHasReactives: boolean,
    frame: Frame,
    patternResultCell: Cell<any>,
    addCancel: AddCancel,
    receiptLink: NormalizedFullLink,
  ): Promise<any> {
    const receiptCell = this.#handlingReceiptCell(receiptLink, tx);
    const receiptsEnabled =
      this.#runtime.experimental.commitPreconditions === true &&
      // Events-down (runtime-mapping.md, row N26): receipt create-only
      // exactly-once is SUBSUMED by the stream's `eventWatermark`
      // (events.md §4), and the two mechanisms must not be active for the same
      // event — client handler runs divert to the overlay anyway, and a
      // serving run's create-only mark would ride the WAVE commit as a
      // precondition the watermark already covers.
      this.#runtime.experimental.serverExecution !== true;
    // The serving-side receipt/result write (events.md §4 "Result carriage"):
    // the watermark subsumes the receipt's EXACTLY-ONCE role, not its
    // RESULT-CARRIAGE role. Under the flag the SERVING side writes the
    // handling's receipt — every served handler completion writes its result
    // cell, even when the declared value is undefined — in the handler run's
    // own transaction, so the write seals into the run's wave with the entry's
    // `consequenced` mark (events.md §4 mark/effects atomicity) and enters the
    // space through the same carriage every served event-handler write rides.
    // Only a run whose body actually ran writes (a skipped served dispatch is
    // withdrawn whole — see `dispatchedHandlerNotRun`); the client's write
    // stays disabled (`receiptsEnabled` above), so the serving run is the ONE
    // writer.
    const servedReceiptWrite =
      this.#runtime.experimental.serverExecution === true &&
      waveRunContextOf(tx)?.kind === "event-handler" &&
      tx.dispatchedHandlerNotRun === undefined;
    // Expose the handling's receipt address on the transaction, where the
    // sender's commit callback can read it. Stashed before the branches so BOTH
    // outcomes carry it: a committed handling hands back its own receipt, and a
    // create-only collision loser hands back the same address — which is the
    // winner's original outcome.
    //
    // Only while receipts are actually being written. With commitPreconditions
    // off nothing below creates or create-only marks this cell, so publishing
    // its address would hand the caller a witness that does not exist and
    // invite a readback against an unwritten cell. Absent beats fabricated —
    // the same fail-closed stance cfc/grants.ts takes when its gate is off.
    //
    // Under EXPERIMENTAL_SERVER_EXECUTION the receipt IS being written — by the
    // SERVING side (see the write above). The address derives from the event
    // and its stream, so the client's diverted ECHO of the event mints the
    // same address the serving run writes; publishing it on the echo's
    // transaction is what hands an unchanged caller (the CLI verb dispatch) a
    // readable handle on the served outcome. The durable-ack coupling (cell.ts)
    // settles that caller's callback only after the handling CONSEQUENCED — the
    // serving wave, receipt included, committed before the address is ever
    // dereferenced.
    if (
      receiptsEnabled || this.#runtime.experimental.serverExecution === true
    ) {
      tx.handlingReceiptLink = receiptCell.getAsNormalizedFullLink();
    }
    // Write-once on the serving side is CAS, not a wire precondition: no
    // markCreateOnly (a create-only mark must not ride a wave commit whose
    // event the watermark already covers), and a receipt that ALREADY holds a
    // value is a LOUD NO-OP. A lost CAS means a writer already landed this
    // handling's receipt — a re-served replay converging on the same id, or a
    // pre-created cell — and first-writer-wins is the OFF arm's
    // receipt-collision semantics: never a second write, never a launch over
    // what is there, never an error that fails the wave (the entry's
    // consequenced mark and the handler's other consequences still commit; the
    // read below rides the wave's basis for this doc, so a genuinely concurrent
    // landing rebases the run and the re-run takes this same no-op arm).
    if (
      servedReceiptWrite &&
      receiptCell.getRaw({ meta: ignoreReadForScheduling }) !== undefined
    ) {
      this.#servedReceiptCasLosses += 1;
      logger.warn("served-receipt", () => [
        "served receipt write skipped (write-once CAS loss): the " +
        "handling's result cell already holds a value — a prior " +
        "serve/replay or a pre-created cell landed it first, and " +
        "the standing value wins",
        {
          receipt: receiptCell.getAsNormalizedFullLink().id,
          eventId: waveRunContextOf(tx)?.eventId,
        },
      ]);
      return result;
    }
    if (!resultHasReactives && frame.reactives.size === 0) {
      if (receiptsEnabled) {
        // Receipt-only handling (spec scheduler-v2 §7.6): nothing was
        // launched, but the result cell is still created — its create is the
        // exactly-once witness for this event id. Under plainResultReceipts
        // the witness also carries the handler's (already-normalized) return,
        // so a caller — or a same-id retry colliding on the receipt — reads
        // the verb's result back by receipt address (verb contract Part 2).
        // `{}` remains the value-less shape either way.
        //
        // The value goes through the receipt cell's STANDARD write flow
        // (`set` → diffAndUpdate), the same conversion any cell write gets:
        // plain JSON persists as-is and a live Cell handle converts to a
        // link. That matters because incidental cell returns are a sanctioned
        // idiom — `set()` returns its cell for chaining, so an
        // expression-body `action(() => cell.set(...))` returns the mutated
        // cell — and a raw write here fails the whole handling on such a
        // value with an uncloneable-live-object storage error instead of
        // recording what was returned.
        const receiptValue =
          this.#runtime.experimental.plainResultReceipts === true &&
            result !== undefined
            ? result
            : {};
        const receipt = receiptCell.withTx(tx);
        receipt.set(receiptValue);
        // The receipt says what it holds, the way any other cell does. The
        // shape is only knowable here: the cell is minted at the top of the
        // dispatch, before the handler runs. Both writes ride this one
        // transaction, which the create-only mark below gates, so the schema
        // and the value it describes commit together or not at all.
        const shape = receiptShapeSchema(receiptValue);
        if (shape !== undefined) writeResultSchemaMeta(receipt, shape);
        tx.markCreateOnly?.(receiptCell.getAsNormalizedFullLink());
      } else if (servedReceiptWrite) {
        // The serving-side receipt write: the value-less/plain shape is EXACTLY
        // the client-written one — `{}` as the existence witness, the handler's
        // plain return under `plainResultReceipts` — and the cell identity is
        // the same address, so the verb contract's readback (`cf piece call`'s
        // `.result`) reads a serving-written receipt the same way it reads a
        // client-written one.
        const receiptValue =
          this.#runtime.experimental.plainResultReceipts === true &&
            result !== undefined
            ? result
            : {};
        const receipt = receiptCell.withTx(tx);
        receipt.set(receiptValue);
        const shape = receiptShapeSchema(receiptValue);
        if (shape !== undefined) writeResultSchemaMeta(receipt, shape);
      }
      return result;
    }

    const receiptKey = this.#getDocKey(receiptCell);
    if (
      receiptsEnabled &&
      this.#locallyCommittedHandlerResultStarts.has(receiptKey) &&
      this.#cancels.has(receiptKey) &&
      receiptCell.getRaw({ meta: ignoreReadForScheduling }) !== undefined
    ) {
      // Local sequential-redelivery fast path. The winner's result wrapper is
      // already durably committed and still live in this runner, so do not run
      // the newly-built result pattern into that shared cell: doing so can
      // stage a changed inSpace child before the duplicate loses its receipt.
      // The server-side create-only precondition remains authoritative and
      // still rejects every parent write in this duplicate transaction. This
      // local observation is only containment, not a system-wide receipt proof.
      tx.markCreateOnly?.(receiptCell.getAsNormalizedFullLink());
      return result;
    }

    // The verb's DECLARED result type (`module.resultSchema`, lowered from
    // `action<E, R>` / `handler<E, T, R>`) becomes this synthesized pattern's
    // result schema, which `#setupInternal()` records as the receipt cell's
    // durable `schema` meta. A launched result is a link, so its settled value
    // describes nothing; the declaration is the only description there is. An
    // undeclared verb passes `undefined` and keeps the unconstrained schema a
    // frame-synthesized pattern has always carried.
    const resultPattern = patternFromFrame(
      () => result,
      undefined,
      resultSchema,
    );
    this.#handlerResultPatterns.add(resultPattern);
    // A tracked child retains a verified source revision during its setup,
    // which verifies the child's source closure synchronously, in the space
    // the child is placed in.
    const trackedChildIdentities = new Map<MemorySpace, string[]>();
    for (const { module, child } of subPatternNodes(resultPattern)) {
      const ref = this.#runtime.patternManager.getArtifactEntryRef(child);
      if (
        ref === undefined ||
        this.#childSystemOrigin(tx, patternResultCell, child) === undefined
      ) {
        continue;
      }
      const space = module.targetSpace ?? patternResultCell.space;
      trackedChildIdentities.set(space, [
        ...(trackedChildIdentities.get(space) ?? []),
        ref.identity,
      ]);
    }
    for (const [space, identities] of trackedChildIdentities) {
      await this.#runtime.patternManager.prepareSourceClosureVerification(
        space,
        identities,
      );
    }
    // navigateTo result patterns must start after the handler's transaction
    // commits so the navigation target is durable. Every other handler result
    // pattern runs into the canonical result/receipt cell in the handler's
    // space. Individual inSpace child nodes route themselves to their target
    // space in instantiatePatternNode, which also establishes child-before-
    // parent commit order and replicates the child's pattern artifacts.
    const deferForNavigate = this.#handlerResultPatternHasNavigateTo(
      resultPattern,
    );
    // On a flag-ON CLIENT (protocol.md §5), a navigate-bearing result's
    // deferred start is a SPECULATIVE handler consequence — it must divert to
    // the overlay with its event's id, never commit the receipt authored (the
    // serving side owns the durable create; see startAfterSuccessfulCommit's
    // stamp comment). Wave-stamped (serving) and unstamped (OFF-arm) handler
    // runs pass nothing.
    const speculativeConsequence = deferForNavigate &&
        waveRunContextOf(tx) === undefined
      ? (() => {
        const info = navigateEventContextFromRunInfo(
          speculationRunContextOf(tx),
        );
        return info !== undefined ? { eventId: info.eventId } : undefined;
      })()
      : undefined;

    // A child the result places takes the producing piece's creator, the
    // receipt recording none; every start path below, deferred or not, reads
    // this.
    {
      const producer = patternResultCell.getAsNormalizedFullLink();
      this.#receiptProducers.set(receiptKey, {
        id: producer.id,
        space: producer.space,
      });
    }

    if (deferForNavigate && result === undefined) {
      // navigateTo results are commit-gated (startAfterSuccessfulCommit);
      // the receipt precondition rides the deferred start's own create.
      const cancelDeferredStart = this.#runPatternAfterSuccessfulCommit(
        tx,
        receiptCell,
        resultPattern,
        undefined,
        true,
        speculativeConsequence,
        patternResultCell.getAsNormalizedFullLink().id,
      );
      addCancel(cancelDeferredStart);
      this.#runtime.scheduler.lineage.recordPieceStop(
        tx,
        cancelDeferredStart,
      );
      return result;
    }

    let installedCancel: Cancel | undefined;
    let cancelDeferredStart: Cancel | undefined;
    const resultCell = deferForNavigate
      ? (() => {
        const setup = this.#setupDeferredHandlerResultPattern(
          tx,
          resultPattern,
          receiptLink,
          true,
          speculativeConsequence,
          patternResultCell.getAsNormalizedFullLink().id,
        );
        cancelDeferredStart = setup.cancelDeferredStart;
        return setup.resultCell;
      })()
      : (() => {
        const producer = patternResultCell.getAsNormalizedFullLink();
        const run = this.#runWithStartOwnership(
          tx,
          resultPattern,
          undefined,
          receiptCell,
          {
            // A result-as-pattern child's demand roots include the producing
            // piece's chain (see RunnerRunOptions).
            parentPieceRootId: producer.id,
          },
        );
        installedCancel = run.installedCancel;
        cancelDeferredStart = run.cancelDeferredStart;
        return run.resultCell;
      })();

    if (!deferForNavigate && receiptsEnabled) {
      // Gated like every other receipt write above: under serverExecution the
      // receipt create-only mechanism is subsumed by the stream's
      // eventWatermark and MUST NOT ride a serving run's wave commit — an
      // ungated mark here would leave the create-only precondition active
      // alongside the watermark, so a duplicate derived run would abort on
      // receipt-exists instead of coalescing to the watermark.
      tx.markCreateOnly?.(receiptCell.getAsNormalizedFullLink());
    }

    if (deferForNavigate) {
      if (cancelDeferredStart !== undefined) {
        // The start itself is commit-gated, but the parent piece owns it from
        // scheduling onward: cancellation before commit tombstones the start;
        // cancellation after installation stops only this attempt's child.
        addCancel(cancelDeferredStart);
        this.#runtime.scheduler.lineage.recordPieceStop(
          tx,
          cancelDeferredStart,
        );
      }
    } else if (
      installedCancel !== undefined || cancelDeferredStart !== undefined
    ) {
      // Both lifetime cancellation and failure compensation belong only to the
      // attempt that owns this local start (immediate or commit-gated). A
      // receipt-losing duplicate reuses the deterministic wrapper and must not
      // stop the winner.
      let cancelled = false;
      const cancelOwnedStart = cancelDeferredStart ?? (() => {
        if (cancelled) return;
        cancelled = true;
        const key = this.#getDocKey(resultCell);
        if (this.#cancels.get(key) !== installedCancel) return;
        this.stop(resultCell);
      });
      // A serving runtime keeps no graph nothing demands (serving-loop.md §1),
      // so the parent holds nothing past this transaction's commit and the
      // work it sets off. That work includes every derivation that reads what
      // the new pieces derive, a board's index of its topics among them, and
      // it runs before the scheduler is idle. A piece released at the commit
      // itself would have written none of those values, and a read that
      // reaches them through a link does not start it to write them.
      if (waveRunContextOf(tx) === undefined || cancelDeferredStart) {
        addCancel(cancelOwnedStart);
      } else {
        tx.addCommitCallback((_committedTx, commitResult) => {
          if (commitResult.error) return;
          this.#runtime.idle().then(() =>
            this.#releaseServedHandlerResult(
              resultCell,
              installedCancel,
              resultPattern,
            )
          ).catch((error) => {
            logger.warn("served-release-failed", () => [
              "releasing the pieces a handler's result started failed:",
              error,
            ]);
          });
        });
      }
      // Spec scheduler-v2 §7.6 rule 2: the launch is speculative; if this
      // handler's transaction ultimately fails, stop the piece (data writes
      // roll back with the transaction; registrations do not).
      this.#runtime.scheduler.lineage.recordPieceStop(
        tx,
        cancelOwnedStart,
      );
      if (receiptsEnabled) {
        tx.addCommitCallback((_committedTx, commitResult) => {
          if (!commitResult.error && this.#cancels.has(receiptKey)) {
            this.#locallyCommittedHandlerResultStarts.add(receiptKey);
          }
        });
      }
    }

    return result;
  }

  /**
   * Resolves any `PatternFactory.inSpace(...)` targets that the just-finished
   * handler or action referenced and that its space had not resolved yet, then
   * throws {@link RetryImmediately} so the scheduler re-runs the handler or
   * action. On the re-run each name resolves synchronously (see the pattern
   * builder's resolveInSpaceTargetSpace), and the run records the allocation
   * in the same commit as the writes that refer to it. A name the runtime
   * leaves unresolved throws {@link InSpaceTargetUnresolved} instead (see
   * `Runtime.resolveInSpaceName()`).
   *
   * Each space created for a name is owned by the owner
   * {@link Runtime.actingPrincipalFor} gives the run's transaction, the one the
   * re-run's synchronous resolution asks for too.
   *
   * @throws If a serving runtime's run has no acting user to own a space.
   */
  async #resolvePendingSpaceNamesAndRetry(
    frame: Frame,
    tx?: IExtendedStorageTransaction,
    receiptCell?: Cell<unknown>,
  ): Promise<never> {
    const pending = [...(frame.pendingSpaceNames ?? [])];
    const space = frame.space;
    if (space === undefined) {
      throw new Error("An inSpace target was named outside any space");
    }
    const owner = this.#runtime.actingPrincipalFor(tx);
    if (owner === undefined) {
      throw new Error(
        "A served run resolves an inSpace() target only on behalf of an " +
          "acting user, and this run has none",
      );
    }
    try {
      await Promise.all(
        pending.map(([name, request]) =>
          this.#runtime.resolveInSpaceName(space, name, { owner, ...request })
        ),
      );
    } catch (error) {
      // A withdrawn run still names the handling's receipt, which the serving
      // runtime's run of the same event writes: the address derives from the
      // event, and a caller reads the served outcome through it.
      if (
        error instanceof InSpaceTargetUnresolved && tx !== undefined &&
        receiptCell !== undefined
      ) {
        tx.handlingReceiptLink = receiptCell.getAsNormalizedFullLink();
      }
      throw error;
    }
    throw new RetryImmediately(
      `Resolving in-space target spaces: ${
        pending.map(([name]) => name).join(", ")
      }`,
    );
  }

  /**
   * Waits for the memory server's answer for each space a `spaceDeleted()`
   * call in the just-finished handler run asked about before the server had
   * answered for it, then throws {@link RetryImmediately} so the scheduler
   * runs the handler again, and the call returns the answer. The wait comes
   * first: raised before the answers arrive, the retry would run the handler
   * again against spaces still unanswered.
   *
   * @throws The failure of a space's open that ended with no answer, which
   *   fails the event rather than running it again.
   */
  async #awaitPendingSpaceAnswersAndRetry(frame: Frame): Promise<never> {
    const pending = [...(frame.pendingSpaceAnswers ?? [])];
    const storage = this.#runtime.storageManager;
    await Promise.all(
      pending.map((space) => storage.awaitSpaceAnswer?.(space)),
    );
    throw new RetryImmediately(
      `Awaiting the memory server's answer for spaces: ${pending.join(", ")}`,
    );
  }

  /**
   * Brings up the Home root of the user the handler run on `tx` acts for, when
   * its write beneath that Home's empty slot was refused with `error`, then
   * throws {@link RetryImmediately} so the scheduler runs the handler again,
   * and its write lands under the root. A serving runtime waits for the root
   * the Home's own space links rather than creating one. As with an
   * `inSpace()` name, an unserved event sent with `retries: false` is not run
   * again, so its write drops once the root exists. A creation that fails is
   * reported as `error` itself, with the failure as its cause and the
   * handler's `frame` attached, as a handler's other failures carry theirs.
   * `undefined` when this runtime brings up no root for `error` (see
   * `bringUpHomeRootForRefusedWrite()`).
   */
  #bringUpHomeRootAndRetry(
    error: unknown,
    frame: Frame,
    tx: IExtendedStorageTransaction,
  ): Promise<never> | undefined {
    const creation = bringUpHomeRootForRefusedWrite(this.#runtime, error, tx);
    if (creation === undefined) return undefined;
    const reportFailedCreation = (failure: unknown): never => {
      (error as Error & { frame?: Frame }).cause = failure;
      (error as Error & { frame?: Frame }).frame = frame;
      throw error;
    };
    return creation.then(() => {
      throw new RetryImmediately("Bringing up the user's Home root");
    }, reportFailedCreation);
  }

  #handlerResultPatternHasNavigateTo(
    pattern: Pattern,
  ): boolean {
    return pattern.nodes.some(({ module }) =>
      module.type === "ref" && module.implementation === "navigateTo"
    );
  }

  #setupDeferredHandlerResultPattern(
    tx: IExtendedStorageTransaction,
    resultPattern: Pattern,
    receiptLink: NormalizedFullLink,
    markCreateOnlyResult = false,
    speculativeConsequence?: { eventId: string },
    parentPieceRootId?: string,
  ): DeferredStartResult<any> {
    const resultCell = this.#handlingReceiptCell(receiptLink, tx);
    // Recorded before the setup instantiates the result's children: a child
    // asks the chain for the piece its handler belongs to
    // (`#ancestorSystemOrigin`), and the deferred start comes too late for it.
    this.#demandRootChainFor(
      resultCell.getAsNormalizedFullLink().id,
      parentPieceRootId,
    );
    const resultSetup = this.#setupInternal(
      tx,
      resultPattern,
      undefined,
      resultCell,
    );
    // The receipt mark must ride the transaction that creates the result
    // cell's head — `#setupInternal()` just wrote it into the handler tx.
    // Marking the deferred start tx instead would see the already-committed
    // head and reject the FIRST delivery as receipt-exists, while
    // redeliveries (whose own handler tx re-creates the cell) would go
    // unguarded.
    if (markCreateOnlyResult) {
      tx.markCreateOnly?.(resultCell.getAsNormalizedFullLink());
    }
    const cancelDeferredStart = resultSetup.needsStart
      ? this.#startAfterSuccessfulCommit(
        tx,
        resultCell,
        resultSetup.pattern,
        parentPieceRootId === undefined ? {} : { parentPieceRootId },
        speculativeConsequence,
      )
      : undefined;
    return { resultCell, cancelDeferredStart };
  }

  /**
   * Whether a run of `action` through `tx`, one disposed of as a run whose
   * input did not resolve or a served run whose argument resolved, keeps the
   * result it already holds: whether `tx` read as
   * absent a document still in transit to this replica, one of `links` when
   * given (`#transitAbsences()`), and one of `writes`, the documents the node
   * writes, already holds a value. When it does, `action` runs again once the
   * loads of those documents have settled, whatever they find, since a
   * document that arrives absent changes no value the run's reads could see.
   * A document whose load failed, or settled without delivering it, as one
   * in a space that refuses this replica does, is no longer in transit
   * (`#settledTransitLoads`), so the run after that clears the result, or
   * commits what it derives, instead of asking for the load again. A run
   * that keeps its result marks `tx` (`keptResultInTransit`), which tells
   * the currency index that the output is not known to be current. For
   * a run whose argument `resolved`, whose body therefore ran, only a
   * space-scoped document counts, and a run that wrote anything keeps
   * nothing: what it wrote would commit beside a result that was not
   * written, so it commits whole, result included.
   */
  #keepsResultInTransit(
    action: Action,
    tx: IExtendedStorageTransaction,
    writes: readonly NormalizedFullLink[],
    links?: readonly NormalizedFullLink[],
    resolved = false,
  ): boolean {
    const identity = tx.tx.scopeKeyIdentity;
    const keyIdentity = identity ?? this.#runtime.scopeKeyIdentity;
    const settled = this.#settledTransitLoads.get(action);
    const absences = this.#transitAbsences(tx, links).filter((absence) =>
      !settled?.has(entityKey(absence, keyIdentity)) &&
      (!resolved || normalizeCellScope(absence.scope) === "space")
    );
    if (
      absences.length === 0 || (resolved && tx.hasWrites()) ||
      !this.#holdsResult(tx, writes)
    ) return false;
    // Each load is asked for here, under the run's own scope identity, so
    // that an absence no read has asked the store about yet settles too.
    const settle = (absence: UnexaminedAbsence) => {
      let keys = this.#settledTransitLoads.get(action);
      if (keys === undefined) {
        keys = new Set();
        this.#settledTransitLoads.set(action, keys);
      }
      keys.add(entityKey(absence, keyIdentity));
    };
    const loads = absences.map((absence) =>
      documentLoad(
        this.#runtime,
        this.#runtime.getCellFromLink({
          space: absence.space,
          id: absence.id,
          path: [],
          scope: absence.scope,
        }),
        identity,
      ).then(
        () => {
          if (this.#stillInTransit(absence, identity)) settle(absence);
        },
        () => settle(absence),
      )
    );
    // Not a task the scheduler waits on to be idle: the run has finished, and
    // what follows is a new run, as a change arriving on the change channel
    // would start. Document readiness's re-arm is not one either
    // (`createDocumentReadiness()`), though it registers its load with
    // `trackUntilSettled()`, which `synced()` and `Cell.pull()` wait on.
    void Promise.all(loads).then(() =>
      this.#runtime.scheduler.invalidateAction(action)
    );
    tx.tx.keptResultInTransit = true;
    return true;
  }

  /**
   * Whether `absence`, a document {@link #transitAbsences} found, is still in
   * transit by the same test, now that its load has settled: still with no
   * record in this replica, the space's replica since then if it was
   * replaced, and not reported absent by the store. A document in a space
   * that refuses this replica stays in transit by that test however often
   * its load settles; a delivered one does not.
   */
  #stillInTransit(
    absence: UnexaminedAbsence,
    identity: ScopeKeyIdentity | undefined,
  ): boolean {
    const provider = this.#runtime.storageManager.open(absence.space);
    const unexamined = provider.stillUnexamined?.([absence]) ?? [absence];
    return unexamined.length > 0 &&
      provider.storeReportedAbsent?.(
          { id: absence.id, scope: absence.scope },
          identity,
        ) !== true;
  }

  /**
   * The documents `tx` read as absent that are still in transit to this
   * replica, those among `links` when given: ones the replica has never
   * examined, so that a load of each is in flight or was never asked for
   * (`IStorageProvider.unexaminedAbsences()`), and that the store has not
   * reported holding nothing at either (`storeReportedAbsent()`). Such an
   * absence says nothing about the document yet, where one the replica or
   * the store has reported is what the document holds (`speculation.md` §2,
   * "transit, not knowledge").
   */
  #transitAbsences(
    tx: IExtendedStorageTransaction,
    links?: readonly NormalizedFullLink[],
  ): UnexaminedAbsence[] {
    const spaces = new Set<MemorySpace>();
    if (links === undefined) {
      for (const read of getDirectTransactionReadActivities(tx.tx) ?? []) {
        spaces.add(read.space);
      }
    } else {
      for (const link of links) spaces.add(link.space);
    }
    const wanted = links === undefined ? undefined : new Set(
      links.map((link) => `${link.space}\0${link.id}\0${link.scope}`),
    );
    const identity = tx.tx.scopeKeyIdentity;
    const found: UnexaminedAbsence[] = [];
    for (const space of spaces) {
      const provider = this.#runtime.storageManager.open(space);
      for (const absence of provider.unexaminedAbsences?.(tx.tx) ?? []) {
        const key = `${absence.space}\0${absence.id}\0${absence.scope}`;
        if (wanted !== undefined && !wanted.has(key)) continue;
        if (
          provider.storeReportedAbsent?.(
            { id: absence.id, scope: absence.scope },
            identity,
          ) === true
        ) continue;
        found.push(absence);
      }
    }
    return found;
  }

  /**
   * Whether any of `writes`, the documents a node writes, holds a value, read
   * through `tx` as a presence probe.
   */
  #holdsResult(
    tx: IExtendedStorageTransaction,
    writes: readonly NormalizedFullLink[],
  ): boolean {
    return writes.some((link) =>
      tx.readOrThrow(toMemorySpaceAddress(link), {
        meta: PRESENCE_PROBE_READ,
      }) !== undefined
    );
  }

  /**
   * On a serving runtime, writes the `result` back-link to `resultCell`, the
   * result of the piece `pattern` sets up, onto each instance this run writes
   * of one of `pattern`'s derived internal cells scoped narrower than
   * `resultCell`, where the instance holds none, in the transaction `tx` that
   * writes its value. Every instance of a derived internal cell carries that
   * back-link (`docs/specs/space-model/4-cells.md`). A setup writes it onto
   * the instances it runs under, and a served run for a demander writes the
   * demander's instance, which no setup there has run under, so the
   * instance's first value carries it. `writes` is what the node writes.
   */
  #writeServedBackLinks(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<any>,
    writes: readonly NormalizedFullLink[],
  ): void {
    if (!this.#runtime.servingPosture) return;
    const descriptors = pattern.derivedInternalCells;
    if (!descriptors?.length || writes.length === 0) return;
    const ownerScope = resultCell.getAsNormalizedFullLink().scope;
    const written = new Set(writes.map(({ space, id }) => `${space}/${id}`));
    for (const descriptor of descriptors) {
      const derived = getDerivedInternalCell(resultCell, descriptor, tx);
      const { space, id, scope } = derived.getAsNormalizedFullLink();
      if (
        scopeRank(scope) <= scopeRank(ownerScope) ||
        !written.has(`${space}/${id}`) ||
        derived.getMetaRaw("result", { meta: PRESENCE_PROBE_READ }) !==
          undefined
      ) continue;
      setResultCell(derived, resultCell.asSchema(pattern.resultSchema));
    }
  }

  #writeJavaScriptActionResult(
    tx: IExtendedStorageTransaction,
    resultSchema: JSONSchema | undefined,
    result: any,
    resultHasReactives: boolean,
    frame: Frame,
    resultCell: Cell<any>,
    outputs: FabricExecValue,
    addCancel: AddCancel,
    _resultFor: {
      inputs: FabricExecValue;
      outputs: FabricExecValue;
      fn: string;
    },
    previousResultCellRef: JavaScriptActionResultCells,
    narrowestReadScope?: CellScope,
  ): any {
    if (!resultHasReactives && frame.reactives.size === 0) {
      // A reclassified result is the computation's own value: what it keeps
      // of its inputs is stored as a copy, under the label the
      // reclassification gives it. Stored as references into the inputs, its
      // items would still be read under the inputs' labels.
      if (declaresReclassification(resultSchema)) {
        result = snapshotQueryResult(result, { keepInstances: true });
      }
      recordOutputSchemaPolicyInputs(
        tx,
        this.#runtime,
        resultCell,
        outputs,
        resultSchema,
      );
      sendValueToBinding(
        tx,
        resultCell,
        getMetaLink(resultCell, "argument")!,
        outputs,
        result,
        {
          narrowestReadScope,
        },
      );
      return result;
    }

    const parentPieceRootId = resultCell.getAsNormalizedFullLink().id;
    if (usesLocalReads(tx)) {
      requireLocalReadCondition(
        tx.tx,
        toMemorySpaceAddress(resultCell.getAsNormalizedFullLink()),
        () => false,
      );
    }
    const resultPattern = patternFromFrame(() => result);
    const effectiveOutputScope = narrowestScope([
      schemaCellScope(resultSchema),
      schemaCellScope(resultPattern.resultSchema),
      narrowestReadScope,
    ]);
    // See if the resultCell was already in this effective output INSTANCE (the
    // discovered scope name resolved against the run's acting identity — the
    // runtime's own session in the OFF arm; a served run's DEMAND-SUPPLIED
    // identity when the wave run context carries one).
    const effectiveOutputScopeKey = resolveScopeKey(
      effectiveOutputScope,
      waveRunContextOf(tx)?.scopeKeyIdentity ?? this.#runtime.scopeKeyIdentity,
    );
    const previousScopedResultCell = previousResultCellRef.byScope.get(
      effectiveOutputScopeKey,
    );
    if (previousScopedResultCell === undefined) {
      const baseResultCell = this.#runtime.getCell(
        resultCell.space,
        _resultFor,
        undefined,
        tx,
      );
      const newResultCell = effectiveOutputScope === "space"
        ? baseResultCell
        : createCell(
          this.#runtime,
          {
            ...baseResultCell.getAsNormalizedFullLink(),
            scope: effectiveOutputScope,
          },
          tx,
        );
      previousResultCellRef.byScope.set(
        effectiveOutputScopeKey,
        newResultCell,
      );
      resultCell = newResultCell;
      if (this.#usesScopedPrograms(resultCell)) {
        addCancel(this.retainChild(resultCell));
      }
    } else {
      resultCell = previousScopedResultCell;
    }

    // The change key is a content hash of the pattern's encodable form, taken
    // through the artifact walk so an artifact reached by any route --
    // including a sub-graph under a node's `inputs` -- is serialized before it
    // is hashed. A hash is canonical, so a difference in member order is not a
    // difference in the key.
    //
    // `hashOf` throws on anything the data model refuses. That is a second
    // line of defense rather than the first: `normalizeSandboxResult` runs on
    // every route here and already rejects a bare function at any depth, with
    // a better message than a hash could give.
    //
    // `resultPattern` is the builder's own (`patternFromFrame()`), and a
    // pattern the builder made flattens to a `FabricValue`; see
    // `flattenBuilderArtifacts()`.
    const resultPatternKey = hashStringOf(
      flattenBuilderArtifacts(resultPattern),
    );
    // Keyed doc-then-INSTANCE, the instance being the SAME per-run resolved key
    // that selected the byScope cell above: a doc-level or
    // service-identity-resolved key would make the second demanded instance's
    // run read the first's memo as "unchanged" and skip its child
    // materialization.
    const resultDocLink = resultCell.getAsNormalizedFullLink();
    const cacheDocKey =
      `${resultDocLink.space}/${resultDocLink.id}` as `${MemorySpace}/${URI}`;
    const previousResultPatternKey = this.#resultPatternCache.get(cacheDocKey)
      ?.get(effectiveOutputScopeKey);
    const patternUnchanged = previousResultPatternKey === resultPatternKey &&
      this.isRunning(resultCell);

    if (!patternUnchanged) {
      this.#memoizeResultPattern(
        cacheDocKey,
        effectiveOutputScopeKey,
        resultPatternKey,
      );

      const childSetupTx = new TransactionWrapper(tx, {
        nonReactive: true,
      });
      this.run(
        childSetupTx,
        resultPattern,
        undefined,
        resultCell,
        { parentPieceRootId },
      );
      addCancel(() => this.releaseChild(resultCell, undefined));

      tx.addCommitCallback((_committedTx, result) => {
        if (!result.error) return;
        // Releasing the child is only half of the rollback: this memo of what
        // the result cell holds decides whether the next run materializes the
        // child again. A rejected commit rolls the child's links back and the
        // notification for that rollback clears the memo, but an abort settles
        // without reaching storage, so clear it here. Left set, the memo makes
        // the next run treat the pattern as unchanged and skip a child that
        // now exists nowhere. Cleared ahead of the release, so a
        // materialization that releasing re-enters keeps the memo it writes.
        // A rollback carries a release's authority, not a stop's: it lets go
        // of the registration this materialization installed and is not
        // authoritative over a lifetime or a start it does not own.
        this.#rollBackResultPatternMemo(
          cacheDocKey,
          effectiveOutputScopeKey,
          resultPatternKey,
        );
        this.releaseChild(resultCell, undefined);
      });
    }

    const effectiveResultSchema = resultSchema ?? resultPattern.resultSchema ??
      resultCell.schema;
    recordOutputSchemaPolicyInputs(
      tx,
      this.#runtime,
      resultCell,
      outputs,
      effectiveResultSchema,
    );
    sendValueToBinding(
      tx,
      resultCell,
      getMetaLink(resultCell, "argument")!,
      outputs,
      resultCell.getAsLink(),
      { narrowestReadScope: effectiveOutputScope },
    );
    return result;
  }

  #instantiateJavaScriptHandlerNode(
    {
      module,
      resultCell,
      addCancel,
      pattern,
      fn,
      name,
      inputs,
      reads,
      writes,
      streamLink,
      schedulerRehydration,
    }: JavaScriptNodeContext & { streamLink: NormalizedFullLink },
  ): void {
    // What names this node, as opposed to what it reads through: the bound
    // inputs with every link reduced to the cell it names. Hoisted out of the
    // handler because the bindings are fixed for the node, so the reduction
    // runs once rather than per event.
    const causalInputs = causalFormOfBinding(inputs) as Record<string, any>;

    // Without the start's transaction: the handler runs on transactions of
    // its own, and a closure that kept the start's would keep what it read
    // and wrote for as long as the piece runs.
    const handlerResultCell = resultCell.withTx();
    // Each run gets a frame context of its own, so its frame, which stays
    // pushed until an async result settles, is invisible to anything that runs
    // while it awaits.
    const handler = (tx: IExtendedStorageTransaction, event: any) =>
      runInFrameContext(() => runHandler(tx, event));
    const runHandler = (tx: IExtendedStorageTransaction, event: any) => {
      const resultCell = handlerResultCell.withTx(tx);

      // The dispatch-side closed-world gate. A present payload that cannot
      // satisfy a closed event schema fails the handling exactly the way a
      // thrown handler error fails: the body never runs, the transaction aborts
      // (no receipt is created, the event id is not spent), scheduler onError
      // fires, and the commit callback settles with the errored transaction.
      const closedWorldRejection = closedWorldEventRejection(
        module.argumentSchema,
        event,
        tx.dispatchedRuntimeInjectedEventKeys,
      );
      if (closedWorldRejection !== undefined) {
        throw new Error(closedWorldRejection);
      }

      const eventInputs = {
        ...(inputs as Record<string, any>),
        $event: event,
      };
      // Spec scheduler-v2 §7.6 / decision 13: the handler's result cell — and
      // every id minted in this frame — derives from the durable event id, so
      // retries of the same event reuse the same ids and duplicate handlings
      // collide on the receipt. The fallback covers non-dispatch invocations
      // (tests calling the handler directly). The frame's event key derives
      // from this same id, so it is as stable across retries as the cause is.
      const eventId = tx.dispatchedEventId ?? crypto.randomUUID();
      const cause = { ...causalInputs, $event: eventId };
      const receiptLink = handlingReceiptLink(eventId, streamLink);
      const policyFacingIdentity = resolvePolicyFacingImplementationIdentity(
        module,
        { implementation: fn },
      );
      const frame = this.#createPatternFrame(
        cause,
        pattern,
        resultCell,
        tx,
        true,
        policyFacingIdentity,
        deriveEventKey(
          eventId,
          this.#runtime.actingPrincipalFor(tx),
          streamLink,
        ),
      );
      frame.trustedGesture = isTrustedGesture(event);
      if (policyFacingIdentity) {
        setCfcImplementationIdentity(tx, policyFacingIdentity);
      }
      // The principal invoked this handler, so the values the run initializes
      // — the protected defaults of a piece it creates among them — are theirs
      // to be represented by. No other run's initializations are.
      tx.markCfcAttributedInitialization(runtimeWritePolicyAuthorization);

      let popFrameAfterReturn = true;
      try {
        const inputsCell = this.#runtime.getImmutableCell(
          resultCell.space,
          eventInputs,
          undefined,
          tx,
        );
        logger.timeStart("stream", "readInputs");
        const { argument, isValidArgument } = (() => {
          try {
            return this.#readJavaScriptArgument(module, inputsCell, tx);
          } finally {
            logger.timeEnd("stream", "readInputs");
          }
        })();

        this.#updateInvalidInputFlag(
          name,
          isValidArgument,
          module,
          inputsCell,
        );

        if (!isValidArgument) {
          logger.error(
            "stream",
            () => [
              "action argument is undefined (potential schema mismatch) -- not running",
              this.#getJavaScriptInputState(module, inputsCell),
            ],
          );
          // Record the skip on the transaction: the scheduler's event
          // finalize withdraws the transaction instead of sealing it and
          // re-runs the handler (events.md §5). On a replica still loading
          // what the argument reaches, `undefined` is a cold read rather
          // than a mismatch, and a sealed skip would consume the event —
          // for a served dispatch as a 1-op mark-only consequence, for a
          // client dispatch as a commit callback reporting a handling
          // that never happened.
          tx.dispatchedHandlerNotRun = {
            reason: "action argument is undefined (potential schema mismatch)",
          };
        }

        let result: any = undefined;
        if (isValidArgument) {
          logger.timeStart("stream", "invokeJavaScriptImplementation");
          try {
            result = this.#invokeJavaScriptImplementation(
              module,
              fn,
              argument,
            );
            if (result instanceof Promise) {
              result = result.finally(() =>
                logger.timeEnd("stream", "invokeJavaScriptImplementation")
              );
            } else {
              logger.timeEnd("stream", "invokeJavaScriptImplementation");
            }
          } catch (error) {
            logger.timeEnd("stream", "invokeJavaScriptImplementation");
            throw error;
          }
        }
        const postRun = (result: any): Promise<unknown> => {
          logger.timeStart("stream", "postRun");
          try {
            if (frame.pendingSpaceNames && frame.pendingSpaceNames.size > 0) {
              return this.#resolvePendingSpaceNamesAndRetry(
                frame,
                tx,
                this.#handlingReceiptCell(receiptLink, tx),
              );
            }
            if ((frame.pendingSpaceAnswers?.size ?? 0) > 0) {
              return this.#awaitPendingSpaceAnswersAndRetry(frame);
            }
            const handleResult = () => {
              const normalized = normalizeSandboxResult(result, name);
              return this.#handleJavaScriptHandlerResult(
                tx,
                module.resultSchema,
                normalized.value,
                normalized.hasReactive,
                frame,
                resultCell,
                addCancel,
                receiptLink,
              );
            };
            // Access-list changes commit on their own, ahead of the handler's
            // writes: the memory server admits an access-list change only as
            // a commit's single operation.
            if ((frame.pendingSpaceAccessChanges?.size ?? 0) > 0) {
              const settling = settleSpaceAccessChanges(frame);
              if (settling !== undefined) return settling.then(handleResult);
            }
            return handleResult();
          } finally {
            logger.timeEnd("stream", "postRun");
          }
        };

        const postRunResult = result instanceof Promise
          ? result.then(
            postRun,
            (error) => {
              // An async body may reject on the `undefined` a `spaceDeleted()`
              // call returned, as a synchronous one may throw on it below.
              if (
                !(error instanceof RetryImmediately) &&
                (frame.pendingSpaceAnswers?.size ?? 0) > 0
              ) {
                return this.#awaitPendingSpaceAnswersAndRetry(frame);
              }
              return this.#bringUpHomeRootAndRetry(error, frame, tx) ??
                Promise.reject(error);
            },
          )
          : postRun(result);
        popFrameAfterReturn = false;
        return postRunResult.finally(() => popFrame(frame));
      } catch (error) {
        // The handler body may throw while materializing a not-yet-resolved
        // inSpace("name") child (e.g. set into a cell). If so, resolve the
        // pending names and retry instead of surfacing the error.
        if (
          !(error instanceof RetryImmediately) &&
          frame.pendingSpaceNames && frame.pendingSpaceNames.size > 0
        ) {
          popFrameAfterReturn = false;
          return this.#resolvePendingSpaceNamesAndRetry(
            frame,
            tx,
            this.#handlingReceiptCell(receiptLink, tx),
          ).finally(() => popFrame(frame));
        }
        // The body may also throw on the `undefined` a `spaceDeleted()` call
        // returned for a space the memory server had not answered for yet.
        if (
          !(error instanceof RetryImmediately) &&
          (frame.pendingSpaceAnswers?.size ?? 0) > 0
        ) {
          popFrameAfterReturn = false;
          return this.#awaitPendingSpaceAnswersAndRetry(frame)
            .finally(() => popFrame(frame));
        }
        // A write beneath the user's Home before Home has a root is refused;
        // the root is brought up, and the handler runs again.
        const retrying = this.#bringUpHomeRootAndRetry(error, frame, tx);
        if (retrying !== undefined) {
          popFrameAfterReturn = false;
          return retrying.finally(() => popFrame(frame));
        }
        (error as Error & { frame?: Frame }).frame = frame;
        throw error;
      } finally {
        if (popFrameAfterReturn) popFrame(frame);
      }
    };

    if (name) {
      setRunnableName(handler, `handler:${name}`, { setSrc: true });
    }
    if (schedulerRehydration.implementationSelection !== undefined) {
      const instanceKey = programActionInstanceKey(
        schedulerActionInstanceKey({
          process: resultCell.getAsNormalizedFullLink(),
          reads,
          writes,
        }),
        schedulerRehydration.implementationSelection,
      );
      this.#applyImplementationHash(handler, fn);
      (handler as { schedulerInstanceKey?: string }).schedulerInstanceKey =
        instanceKey;
      setRunnableName(
        handler,
        `handler:${name ?? "anonymous"}:${instanceKey}`,
        {
          setSrc: true,
        },
      );
    }

    // Ensure the handler's input docs are locally available before the body
    // runs: sync the inputs, with the event in its slot, under the module's
    // argument schema. The server's query walk follows links from there the
    // way the handler's reads will, `asCell` handles included, so a
    // synchronous in-handler read of a handle (e.g. SqliteDb.exec reading
    // the handle doc) finds the doc local. The scheduler awaits this before
    // dispatching the event. Steady-state this is ~free: covered selectors
    // resolve without a server round trip.
    const presyncInputs =
      !cellUsesLocalReads(resultCell) && module.argumentSchema !== undefined
        ? async (
          event: any,
          identity: ScopeKeyIdentity | undefined,
          tx: IExtendedStorageTransaction,
        ): Promise<void> => {
          const eventInputs = {
            ...(inputs as Record<string, any>),
            $event: event,
          };
          const inputsCell = this.#runtime.getImmutableCell(
            handlerResultCell.space,
            eventInputs,
            module.argumentSchema,
            tx,
          );
          if (identity === undefined) {
            await inputsCell.sync();
          } else {
            // A served event's presync loads the ACTOR's instances of the
            // handler's scoped inputs (the runner's explicit-instance read; see
            // EventHandler.presyncInputs).
            await this.#runtime.storageManager.syncCell(inputsCell, {
              scopeKeyIdentity: identity,
            });
          }
          // Materialize the inputs once through the presync transaction: the
          // link resolutions the body's first reads would otherwise pay are
          // accounted to the presync, the scheduler's read budget keeps them
          // apart from the body's own reads, and a read that dead-ends on a
          // link into another space kicks that document's load here rather
          // than in the body.
          inputsCell.asSchema(module.argumentSchema).withTx(tx).get();
        }
        : undefined;

    // Tag the handler with its owning pattern instance so the delivery shaper
    // can group a pattern's input across its several streams into one shaping
    // window (per-pattern coalescing, W3). The result cell is stable per
    // instance, so all of one instance's handlers share this id.
    const instanceLink = resultCell.getAsNormalizedFullLink();
    const demandRootIds = this.#demandRootChainFor(instanceLink.id);
    const wrappedHandler = Object.assign(handler, {
      implementationSelection: schedulerRehydration.implementationSelection,
      viewNodeId: schedulerRehydration.viewNodeId,
      viewLocalOnly: schedulerRehydration.viewLocalOnly,
      viewPiece: resultCell.getAsNormalizedFullLink(),
      reads,
      writes,
      module,
      pattern,
      schedulerObservationIdentity: {
        // Per scope INSTANCE, matching schedulerObservationIdentity above
        // (key-vocabulary.md §5's serving-identity sites).
        pieceId: `${
          resolveScopeKey(instanceLink.scope, this.#runtime.scopeKeyIdentity)
        }:${instanceLink.id}`,
        ownerSpace: instanceLink.space,
        // Raw root id for the per-(action × instance) run supply.
        pieceRootId: instanceLink.id,
        // The pieces that instantiated this one, as its nodes carry them:
        // a served event's actor demands each while the event is queued
        // (`Scheduler.transientEventDemandersFor`), so a nested handler's
        // inputs that an enclosing piece derives run for the actor too. The
        // chain itself, as a node's identity holds it.
        demandRootIds,
      },
      ...(presyncInputs !== undefined && { presyncInputs }),
    });

    const { links: schedulerReads, forwarded } = this
      .#collectArgumentSchedulerReadLinks(
        module.argumentSchema,
        inputs,
        resultCell,
      );
    const declaredSchedulerReads = schedulerReads.length > 0
      ? schedulerReads
      : reads.filter((read) =>
        !forwarded.some((link) => areNormalizedLinksSame(link, read))
      );
    // Through `handlerResultCell`, as in the handler: these closures live as
    // long as the node, and the destructured parameters sit in a scope of
    // their own that any closure naming `resultCell` would keep. `reads` is
    // never empty here, since it holds the `$event` redirect itself.
    const populateDependencies = (
      depTx: IExtendedStorageTransaction,
      event: any,
    ) => {
      this.#populateDeclaredSchedulerReads(declaredSchedulerReads, depTx);
      this.#populateHandlerEventSchedulerReads(
        module.argumentSchema,
        handlerResultCell,
        event,
        depTx,
      );
    };

    addCancel(
      this.#runtime.scheduler.addEventHandler(
        wrappedHandler,
        streamLink,
        populateDependencies,
      ),
    );
  }

  #instantiateJavaScriptActionNode(
    {
      tx,
      module,
      resultCell,
      addCancel,
      pattern,
      fn,
      name,
      inputs,
      outputs,
      reads,
      writes,
      inputsCell,
      schedulerRehydration,
    }: JavaScriptNodeContext,
  ): void {
    const previousResultCellRef: JavaScriptActionResultCells = {
      byScope: new Map(),
    };
    let previouslyInvalidArgument = false;
    const fnSource = fn.toString();
    // See the handler's counterpart above: what names the node, reduced once
    // here rather than on every action invocation.
    const resultFor = {
      inputs: causalFormOfBinding(inputs),
      outputs: causalFormOfBinding(outputs),
      fn: fnSource,
    };

    // Without the start's transaction, as for a handler. The inputs cell too:
    // the action reads it on its own transaction.
    const actionResultCell = resultCell.withTx();
    const actionInputsCell = inputsCell.withTx();
    const action: Action & {
      ignoredSchedulingWrites?: NormalizedFullLink[];
    } = (tx: IExtendedStorageTransaction) =>
      // A frame context of its own, as for a handler.
      runInFrameContext(() => runAction(tx));
    const runAction = (tx: IExtendedStorageTransaction) => {
      const resultCell = actionResultCell.withTx(tx);
      const runInputsCell = actionInputsCell.withTx(tx);
      action.ignoredSchedulingWrites = [];
      if (schedulerRehydration.implementationSelection?.matches(tx) === false) {
        return;
      }
      const policyFacingIdentity = resolvePolicyFacingImplementationIdentity(
        module,
        { implementation: fn },
      );
      const frame = this.#createPatternFrame(
        resultFor,
        pattern,
        resultCell,
        tx,
        false,
        policyFacingIdentity,
      );
      if (policyFacingIdentity) {
        setCfcImplementationIdentity(tx, policyFacingIdentity);
      }

      const handleErrorOutput = (error: unknown) => {
        // RetryImmediately is an internal control-flow signal: re-throw it
        // untouched so the scheduler re-runs the action instead of writing an
        // error result into the binding.
        if (error instanceof RetryImmediately) throw error;
        // Unavailable local inputs poison the attempt even when the body
        // replaces the signal. The scheduler discards its writes and parks it.
        if (localReadFailure(tx) !== undefined) throw error;
        if (
          error !== null &&
          (typeof error === "object" || typeof error === "function")
        ) {
          (error as Error & { frame?: Frame }).frame = frame;
        }
        try {
          sendValueToBinding(
            tx,
            resultCell,
            getMetaLink(resultCell, "argument")!,
            outputs,
            undefined,
          );
        } catch (bindingError) {
          // Resolving the output binding can itself find unavailable data.
          // That attempt takes the same parked disposition as a missing input.
          if (localReadFailure(tx) !== undefined) throw error;
          logger.error(
            "runner",
            "Failed to write undefined to binding on error",
            bindingError,
          );
        }
        throw error;
      };

      let popFrameAfterReturn = true;
      // Assigned inside the try before the body is invoked, and reachable from
      // the catch: a refusal that escaped the body, synchronously or as a
      // rejection, is disposed of through the same result path as one the
      // body swallowed.
      let postRun: ((result: any) => any) | undefined;
      try {
        logger.timeStart("action", "readInputs");
        tx.resetNarrowestReadScope();
        // A lift reads its argument, and reads through it while it runs. Both
        // go lazily: the body materializes the paths it touches and nothing
        // else. Turned off again before the result is written, so diffing and
        // the scheduler's own reads keep eager semantics.
        if (this.#runtime.experimental.lazyMaterialization) {
          tx.markLazyMaterialize(true);
        }
        const { argument, isValidArgument } = (() => {
          try {
            return this.#readJavaScriptArgument(
              module,
              runInputsCell,
              tx,
              { bindTxToSchema: true },
            );
          } finally {
            logger.timeEnd("action", "readInputs");
          }
        })();

        this.#updateInvalidInputFlag(
          name,
          isValidArgument,
          module,
          runInputsCell,
        );

        if (!isValidArgument || previouslyInvalidArgument) {
          logger.info(
            "action",
            () => [
              isValidArgument
                ? "action argument is valid now -- running"
                : "action argument is undefined (potential schema mismatch) -- not running",
              this.#getJavaScriptInputState(module, runInputsCell),
            ],
          );
          previouslyInvalidArgument = !isValidArgument;
        }

        postRun = (result: any) => {
          logger.timeStart("action", "postRun");
          try {
            tx.markLazyMaterialize(false);
            // A refusal is recorded on the transaction as well as thrown, so a
            // body that caught it — its own `try`/`catch`, a discarded
            // rejection — does not get to hand back a result built on data the
            // schema does not describe. Either way the run is disposed of as an
            // argument that did not resolve, not an error: an undefined result
            // through the ordinary path. The one exception is an input still
            // in transit, a document this replica has not loaded yet, where
            // a node that already holds a result keeps it, so that a result
            // read from data that has not arrived never replaces one read
            // from data that had. The reads the run took are registered,
            // including the one that failed, so it runs again when the data
            // changes and may then find it valid.
            const refusal = tx.takeSchemaRefusal();
            let keepsResult = false;
            if (refusal !== undefined) {
              logger.info(
                "action",
                () => [
                  "action argument stopped matching its schema -- not running",
                  String(refusal),
                ],
              );
              result = undefined;
              keepsResult = isUnresolvedInputError(refusal) &&
                this.#keepsResultInTransit(action, tx, writes, [refusal.link]);
            } else if (!isValidArgument || this.#runtime.servingPosture) {
              // A served run whose argument resolved keeps its result the
              // same way when a document it read is still in transit: what
              // it derived from that absence is not a value to store over one
              // derived from the document. Only a space-scoped document
              // counts there: a user or session instance the run read as
              // absent is one the serving loop has not produced, and that
              // absence is the instance's state (`speculation.md` §2).
              keepsResult = this.#keepsResultInTransit(
                action,
                tx,
                writes,
                undefined,
                isValidArgument,
              );
            }
            if (frame.pendingSpaceNames && frame.pendingSpaceNames.size > 0) {
              return this.#resolvePendingSpaceNamesAndRetry(frame, tx);
            }
            if (keepsResult) return undefined;
            const normalized = normalizeSandboxResult(result, name);
            const written = this.#writeJavaScriptActionResult(
              tx,
              module.resultSchema,
              normalized.value,
              normalized.hasReactive,
              frame,
              resultCell,
              outputs,
              addCancel,
              resultFor,
              previousResultCellRef,
              tx.getNarrowestReadScope(),
            );
            this.#writeServedBackLinks(tx, pattern, resultCell, writes);
            return written;
          } finally {
            logger.timeEnd("action", "postRun");
          }
        };

        let result: any = undefined;
        if (isValidArgument) {
          logger.timeStart("action", "invokeJavaScriptImplementation");
          try {
            result = this.#invokeJavaScriptImplementation(
              module,
              fn,
              argument,
            );
            if (result instanceof Promise) {
              result = result.finally(() =>
                logger.timeEnd("action", "invokeJavaScriptImplementation")
              );
            } else {
              logger.timeEnd("action", "invokeJavaScriptImplementation");
            }
          } catch (error) {
            logger.timeEnd("action", "invokeJavaScriptImplementation");
            throw error;
          }
        }

        const postRunResult = result instanceof Promise
          // An async body reaches mismatching data after an `await`, so its
          // refusal arrives as a rejection the synchronous catch below never
          // sees. Route it to the same disposition a synchronous one gets —
          // an undefined result through the ordinary path — before the generic
          // error handler turns it into a reported action failure.
          ? result
            .then(postRun)
            .catch((error: unknown) =>
              isSchemaMismatchError(error)
                ? postRun!(undefined)
                : handleErrorOutput(error)
            )
          : postRun(result);
        if (postRunResult instanceof Promise) {
          popFrameAfterReturn = false;
          return postRunResult.finally(() => popFrame(frame));
        }
        return postRunResult;
      } catch (error) {
        // The action body may throw while materializing a not-yet-resolved
        // inSpace("name") child. If so, resolve the pending names and retry
        // instead of surfacing the error.
        if (
          !(error instanceof RetryImmediately) &&
          frame.pendingSpaceNames && frame.pendingSpaceNames.size > 0
        ) {
          popFrameAfterReturn = false;
          return this.#resolvePendingSpaceNamesAndRetry(frame, tx)
            .finally(() => popFrame(frame));
        }
        // A refusal that escaped the body takes the same disposition as one it
        // swallowed: the run could not proceed on the data available, which is
        // a non-event rather than a fault.
        if (isSchemaMismatchError(error)) return postRun?.(undefined);
        handleErrorOutput(error);
      } finally {
        if (popFrameAfterReturn) popFrame(frame);
      }
    };

    // Identity stamping is UNCONDITIONAL — the single identity channel (the
    // scheduler reads only these stamps; there is no fallback derivation).
    // The debug NAME below may come from sidecar-backed `fn.src`, authored
    // `fn.name`, or a fallback function name, but identity must not depend on
    // any of them: gating the stamps on `name` silently re-opened the per-symbol
    // multi-instance collision (N instances of one lift sharing one id, so one
    // actionStats entry and one durable observation) whenever no name existed.
    //
    // Use the RESOLVED implementation `fn` (`resolveByImplRef(module) ?? …`),
    // not `module.implementation`: an `$implRef`-resolved module (reloaded from
    // a serialized graph) carries the ref, not the live function, so reading
    // provenance off `module.implementation` would drop the content-addressed
    // scheduler identity on reload.
    this.#applyImplementationHash(action, fn);
    const selectedActions = schedulerRehydration.implementationSelection
      ?.actions;
    if (selectedActions !== undefined) {
      selectedActions.add(action);
      addCancel(() => selectedActions.delete(action));
    }
    const instanceKey = programActionInstanceKey(
      schedulerActionInstanceKey({
        process: resultCell.getAsNormalizedFullLink(),
        reads,
        writes,
      }),
      schedulerRehydration.implementationSelection,
    );
    (action as { schedulerInstanceKey?: string }).schedulerInstanceKey =
      instanceKey;
    if (name) {
      setRunnableName(
        action,
        schedulerJavaScriptActionName(name, instanceKey),
        { setSrc: true },
      );
    }

    // Writable arguments alone do not make an output-producing action a
    // materializer: pure UI computations frequently read Writable cells. The
    // transformer marks callbacks that actually write through captured cells;
    // the opaque-result fallback covers older generated side-write modules
    // that do not carry that metadata.
    const materializerWriteEnvelopes = module.materializerWriteEnvelopes ??
      (module.materializerWriteInputPaths !== undefined
        ? this.#collectWritableCellArgumentLinks(
          module.argumentSchema,
          inputs,
          resultCell,
          module.materializerWriteInputPaths,
        )
        : this.#moduleHasOpaqueResult(module)
        ? this.#collectWritableCellArgumentLinks(
          module.argumentSchema,
          inputs,
          resultCell,
        )
        : []);
    const hasMaterializerWriteEnvelopes = materializerWriteEnvelopes.length > 0;
    const redirectWriteTargets = (!hasMaterializerWriteEnvelopes ||
        module.completeSchedulerScopeSummary === true)
      ? this.#collectStaticRedirectWriteTargetsWithCompleteness(tx, writes)
      : { targets: [], complete: true };
    const redirectReadTargets = module.completeSchedulerScopeSummary === true
      ? this.#collectStaticReadTargetsWithCompleteness(tx, reads)
      : { targets: [], complete: true };
    const staticRedirectWriteTargets = hasMaterializerWriteEnvelopes
      ? []
      : redirectWriteTargets.targets;
    const schedulingWrites = dedupeNormalizedLinks([
      ...writes,
      ...staticRedirectWriteTargets,
    ]);
    // The closures below name `actionResultCell`, not the `resultCell`
    // parameter: this function's parameters are destructured, so they live in
    // a scope of their own that every closure made here keeps, and a closure
    // that named `resultCell` would keep the start's transaction with it.
    const structuralMetaLinks = module.completeSchedulerScopeSummary === true
      ? META_LINK_FIELDS
        .map((field) => getMetaLink(actionResultCell, field))
        .filter((link): link is NormalizedFullLink => link !== undefined)
      : [];
    const internalMetaLink = module.completeSchedulerScopeSummary === true
      ? getMetaCell(resultCell, "internal", tx)
        .getAsNormalizedFullLink()
      : undefined;
    const derivedInternalLinks = module.completeSchedulerScopeSummary === true
      ? (pattern.derivedInternalCells ?? []).map((descriptor) =>
        getDerivedInternalCellLink(actionResultCell, descriptor)
      )
      : [];
    const wrappedAction = Object.assign(action, {
      viewNodeId: schedulerRehydration.viewNodeId,
      viewLocalOnly: schedulerRehydration.viewLocalOnly,
      viewPiece: resultCell.getAsNormalizedFullLink(),
      reads,
      writes: schedulingWrites,
      ...(hasMaterializerWriteEnvelopes ? { materializerWriteEnvelopes } : {}),
      ...(module.completeSchedulerScopeSummary === true &&
          schedulerRehydration.implementationSelection === undefined &&
          redirectWriteTargets.complete && redirectReadTargets.complete
        ? {
          completeSchedulerScopeSummary: {
            complete: true as const,
            piece: resultCell.getAsNormalizedFullLink(),
            // The callback's declared reads are only part of the action's
            // structurally fixed read surface. Reads follow static redirects;
            // the runner also materializes the immutable argument container
            // and reads direct output cells while diffing/writing their values.
            // Include those framework reads in the trusted certificate so a
            // complete space-only lift is not mistaken for a contradiction.
            reads: dedupeNormalizedLinks([
              ...reads,
              ...redirectReadTargets.targets,
              inputsCell.getAsNormalizedFullLink(),
              resultCell.getAsNormalizedFullLink(),
              ...structuralMetaLinks,
              ...(internalMetaLink ? [internalMetaLink] : []),
              ...derivedInternalLinks,
              ...schedulingWrites,
            ]),
            writes: dedupeNormalizedLinks([
              ...schedulingWrites,
              ...redirectWriteTargets.targets,
            ]),
            materializerWriteEnvelopes,
            directOutputs: writes,
          },
        }
        : {}),
      module,
      pattern,
    });

    addCancel(
      this.#runtime.scheduler.subscribe(wrappedAction, {
        ...schedulerRehydration,
      }),
    );
  }

  /**
   * The cells a node's inputs write through, resolved under the
   * machinery-read boundary. A method rather than a closure at the call
   * site: that closure would share its scope with the node's action, and
   * the result cell it captured, bound to the start's transaction, would be
   * kept for as long as the piece runs.
   */
  #writeRedirectCellsUnderMachineryRead(
    tx: IExtendedStorageTransaction,
    inputs: unknown,
    resultCell: Cell<any>,
    options?: {
      skipTopLevelKeys?: ReadonlySet<string>;
      followRedirectChains?: boolean;
    },
  ): NormalizedFullLink[] {
    return tx.runWithAmbientReadMeta(
      machineryRead,
      () => findAllWriteRedirectCells(inputs, resultCell, options),
    );
  }

  #instantiateJavaScriptNode(
    tx: IExtendedStorageTransaction,
    plan: NodePlan & { kind: "javascript" },
    resultCell: Cell<any>,
    addCancel: AddCancel,
    pattern: Pattern,
    schedulerRehydration: SchedulerRehydrationSubscriptionOptions,
  ) {
    const { module, inputs, outputs, writes } = plan;
    // Pre-sync reads the inputs document under the module's schema. Only
    // instantiation needs the scheduler's static read links, so resolve them
    // here, under the same machinery-read boundary as the bound plan.
    const reads = this.#writeRedirectCellsUnderMachineryRead(
      tx,
      inputs,
      resultCell,
      { followRedirectChains: !cellUsesLocalReads(resultCell) },
    );
    const { fn, name } = this.#resolveJavaScriptFunction(module);
    const context: JavaScriptNodeContext = {
      tx,
      module,
      resultCell,
      addCancel,
      pattern,
      fn,
      name,
      schedulerRehydration,
      inputs,
      outputs,
      reads,
      writes,
      inputsCell: plan.inputsCell,
    };

    const streamLink = this.#handlerStreamLink(
      module,
      inputs,
      resultCell.getAsNormalizedFullLink(),
      name,
    );
    if (streamLink) {
      this.#instantiateJavaScriptHandlerNode({ ...context, streamLink });
      return;
    }

    this.#instantiateJavaScriptActionNode(context);
  }

  #getFallbackJavaScriptImplementation(
    module: Module,
  ): (...args: any[]) => any {
    const implRef = this.#contentAddressedImplRef(module);
    if (implRef) {
      // The module carries a content-addressed `$implRef` — it was expected to
      // resolve through the verified registry — yet resolution fell through to
      // here. The action will run
      // SES-recompiled and CFC-unverified (`writeAuthorizedBy` sees
      // `unsupported`), so leave a breadcrumb for enforcement-mode debugging.
      logger.debug("verified-fallback-downgrade", () => [
        "Verified function resolution missed; running SES-recompiled," +
        " CFC-unverified fallback",
        { $implRef: implRef },
      ]);
    } else {
      // No `$implRef` at all: the module carries neither provenance nor a
      // verified entry ref, so the bare-SES re-evaluation below is the only
      // resolution left. Module-scope references do not exist under that
      // evaluator, so when a module that needs them lands here, helpers fail
      // at call time with no upstream signal — this counter is the tell.
      // Counts increment even while the logger is disabled, so a live
      // worker's logger ledger always exposes how often unverified source is
      // executing.
      logger.error("unverified-source-fallback", () => [
        "Module reached resolution with no $implRef; running SES-recompiled," +
        " CFC-unverified fallback from stringified source",
        {
          preview: typeof module.implementation === "function"
            ? Function.prototype.toString.call(module.implementation).slice(
              0,
              80,
            )
            : String(module.implementation).slice(0, 80),
        },
      ]);
    }
    if (typeof module.implementation === "function") {
      return this.#runtime.harness.getInvocation(
        Function.prototype.toString.call(module.implementation),
      ) as (...args: any[]) => any;
    }
    if (typeof module.implementation === "string") {
      return this.#runtime.harness.getInvocation(module.implementation) as (
        ...args: any[]
      ) => any;
    }
    throw new Error(
      "JavaScript module is missing an executable implementation",
    );
  }

  #invokeJavaScriptImplementation(
    module: Module,
    fn: (...args: any[]) => any,
    argument: unknown,
  ): unknown {
    const invoke = () => {
      if (module.wrapper === "handler") {
        const event = isObjectOrArray(argument) && "$event" in argument
          ? argument.$event
          : undefined;
        const context = isObjectOrArray(argument) && "$ctx" in argument
          ? argument.$ctx
          : undefined;
        return fn(event, context);
      }

      return fn(argument);
    };

    // Builder artifacts cannot be minted inside a running action: they would
    // have no content-addressed identity, no provenance, and — closure-bearing
    // — no serializable body, so nothing could ever rehydrate them. The
    // transformer hoists every authored builder call to module scope; the
    // window makes a mint that slipped through fail loudly at creation time
    // (see builder/frame-context.ts) instead of producing an unrehydratable
    // value. The window is kept on the action's frame context, so an async
    // action's continuations stay covered past its awaits.
    return runInActionExecution(invoke);
  }

  /**
   * For the list builtins (`map`/`filter`/`flatMap`), annotates the `op` input
   * with its content-addressed `{ identity, symbol }` entry ref (when known) so
   * the builtin can resolve the live canonical pattern by identity instead of
   * deserializing the embedded graph. Mutates `inputBindings` in place: `op`
   * becomes `{ $patternRef }`.
   *
   * Only the `op` key is rewritten — it is the sole pattern-valued input the
   * builtins rehydrate (`resolveOpPattern`). Rewriting other inputs (e.g. a
   * pattern captured in `params`) would leave an unresolved `$patternRef` object
   * that nothing reads back.
   *
   * The sentinel carries NO embedded fallback graph: the artifact index is
   * session-lifetime, and the op's module evaluated in this session by
   * construction (the sentinel is stamped from its live artifact right here),
   * so the builtin's sync resolution cannot miss short of a bug — and a bug
   * should be loud, not silently served a stale graph.
   *
   * The `op` substitution below writes through `inputBindings`, so it needs
   * that record to be a fresh copy rather than the node's own `inputs`.
   * `unwrapOneLevelAndBindToDoc` shares structure — it returns the original for
   * any container under which nothing rebound — so the copy is not guaranteed
   * in general. It is guaranteed HERE: this path runs only for the list
   * builtins, whose `list` input is an alias, so the root always rebinds and is
   * always copied.
   *
   * Either way the ref resolves. A copied pattern value carries its derivation
   * link (`noteDerivedCopy`), and a shared one simply IS the original, so
   * `getArtifactEntryRef` finds the ref (assigned post-eval by
   * `registerEvaluatedModules`) in both cases.
   *
   * An op with NO known ref but a LIVE trusted original is a KEYLESS pattern —
   * hand-built through the in-process builder DSL, or evaluated through the
   * bare non-registering `Engine.compileAndEvaluateModules` — whose serialized
   * copy carries a derivation link to its pristine in-memory pattern. It is
   * minted its content-hash session identity right here (the same pointer
   * `#entryRefForPattern` mints for a keyless ROOT pattern) — but that identity
   * is session-synthetic and must never land in the durable inputs doc. So the
   * op is LEFT IN PLACE — the boundary walk inside `getImmutableCell`
   * serializes its full graph, readable by any session — and the minted ref is
   * returned for the caller to register as a SESSION-side resolution hint keyed
   * by the inputs doc (`registerKeylessOpResolution`): the builtin then
   * resolves the pristine artifact in-session, so the embedded round-trip's
   * defer corruption never engages for the instantiating session. The trust
   * gate stays intact: minting BRANDS, so only a value whose original is
   * already a trusted builder pattern is minted.
   *
   * An op with no ref AND no live original — a plain deserialized graph, i.e. a
   * STORED no-entry-ref pattern value (the live keyless writer path pinned by
   * stored-pattern-rehydration.test.ts) — is left embedded with no hint: there
   * is no pristine artifact in existence to point at. Such an op takes the
   * builtin's legacy graph path.
   */
  #substituteOpPatternRefs(
    moduleRefName: string | undefined,
    inputBindings: FabricExecValue,
  ): { identity: string; symbol: string } | undefined {
    if (
      (moduleRefName !== "map" && moduleRefName !== "filter" &&
        moduleRefName !== "flatMap") ||
      !isObjectOrArray(inputBindings)
    ) {
      return undefined;
    }
    const op = inputBindings.op;
    if (!isObjectOrArray(op)) return undefined;
    const ref = this.#runtime.patternManager.getArtifactEntryRef(op);
    if (ref && !PatternManager.isKeylessPatternIdentity(ref.identity)) {
      (inputBindings as Record<string, unknown>).op = {
        $patternRef: { identity: ref.identity, symbol: ref.symbol },
      };
      return undefined;
    }
    const original = resolveOriginal(op);
    if (isTrustedBuilderArtifact(original) && isPattern(original)) {
      // Keyless: session mint only — never substituted into the (durable)
      // bindings; the caller registers the in-session hint.
      return this.#runtime.patternManager.ensureKeylessPatternIdentity(
        original as unknown as Pattern,
      );
    }
    return undefined;
  }

  /**
   * A raw builtin node's bound inputs and output binding: what
   * `#instantiateRawNode` hands the builtin, derived from the node alone
   * so the resume pre-sync can derive the same for a list coordinator it
   * has not instantiated yet (`#syncResumeListChildren`).
   */
  #buildRawNodeInputs(
    tx: IExtendedStorageTransaction,
    module: Module,
    node: Node,
    resultCell: Cell<any>,
    pattern: Pattern,
    moduleRefName: string | undefined,
    argumentCellLink: NormalizedFullLink = getMetaLink(
      resultCell,
      "argument",
    )!,
  ): RawNodeInputs {
    const {
      inputs: mappedInputBindings,
      outputs: mappedOutputBindings,
      inputsCell,
    } = this.#nodeIOBinding(
      node,
      resultCell,
      pattern,
      "raw",
      moduleRefName,
      argumentCellLink,
    );

    // outputCells tracks the static write surface for dependency ordering and
    // event preflight.
    const outputCells = findAllWriteRedirectCells(
      mappedOutputBindings,
      resultCell,
    );

    // The output spot this node writes through is reserved for this node, so
    // its fully-resolved coordinates are a stable, position-derived,
    // program-independent identity. Builtins that mint a result container
    // (map/flatmap/filter) key it on this instead of the serialized op / inputs
    // cell (both of which drag in the session-varying `program`).
    const resolvedOutputSpot = firstResolvedOutputRedirect(
      this.#runtime,
      tx,
      mappedOutputBindings,
      resultCell,
    );

    // The output spot's *declared* scope is not inherently on the resolved link
    // (`.asScope("user")` lands on `module.defaultScope`, and a `PerUser<>`
    // annotation on `module.resultSchema.scope`), so fold both in here and hand
    // the builtin a fully-normalized output link carrying that scope + schema.
    // Scope-aware builtins (sqliteDatabase) mint their result container at this
    // scope; the rest ignore the extra argument.
    const outputBinding = resolvedOutputSpot
      ? {
        ...resolvedOutputSpot,
        scope: schemaCellScope(module.resultSchema) ??
          module.defaultScope ?? resolvedOutputSpot.scope,
      }
      : undefined;
    return {
      inputs: mappedInputBindings,
      outputs: mappedOutputBindings,
      writes: outputCells,
      argumentCellLink,
      inputsCell: inputsCell.withTx(tx),
      resolvedOutputSpot,
      outputBinding,
    };
  }

  #instantiateRawNode(
    tx: IExtendedStorageTransaction,
    plan: NodePlan & { kind: "raw" },
    resultCell: Cell<any>,
    addCancel: AddCancel,
    pattern: Pattern,
    schedulerRehydration: SchedulerRehydrationSubscriptionOptions,
  ) {
    const {
      module,
      moduleRefName,
      argumentCellLink,
      outputs: mappedOutputBindings,
      writes: outputCells,
      inputsCell,
      resolvedOutputSpot,
      outputBinding,
    } = plan;
    // Opaque forwarded references (e.g. ifElse's unselected branch) are
    // never value-read by the builtin. Exclude them from its declared reads
    // so the scheduler does not pull their writers. Resume pre-sync uses
    // inputsCell directly and does not need this scheduler read list.
    const opaqueInputKeys = opaqueArgumentKeys(module.argumentSchema);
    const inputCells = this.#writeRedirectCellsUnderMachineryRead(
      tx,
      plan.inputs,
      resultCell,
      opaqueInputKeys.size > 0
        ? { skipTopLevelKeys: opaqueInputKeys }
        : undefined,
    );
    // The result cell without the start's transaction, for the closures
    // below: they share this scope with the node's action, which lives as
    // long as the piece, and a closure naming `resultCell` would keep the
    // start's transaction with it for that long.
    const nodeResultCell = resultCell.withTx();
    if (typeof module.implementation !== "function") {
      throw new Error(
        `Raw module is not a function, got: ${module.implementation}`,
      );
    }

    const builtinIdentity = resolveBuiltinImplementationIdentity(module);
    if (builtinIdentity) {
      setCfcImplementationIdentity(tx, builtinIdentity);
    }

    // The node's identity: the cause the builtin's stores derive from, and the
    // cause of the frame each of its runs carries (below).
    const nodeCause: RawNodeCause = {
      inputs: inputsCell,
      parents: resultCell.entityId,
      ...(resolvedOutputSpot
        ? {
          outputSpot: {
            space: resolvedOutputSpot.space,
            id: resolvedOutputSpot.id,
            path: [...resolvedOutputSpot.path],
          },
        }
        : {}),
    };

    const builtinFrame = builtinIdentity
      ? pushFrameFromCause(undefined, {
        runtime: this.#runtime,
        tx,
        space: resultCell.space,
        implementationIdentity: builtinIdentity,
      })
      : undefined;
    let builtinResult: RawBuiltinReturnType;
    try {
      builtinResult = module.implementation(
        inputsCell,
        (tx: IExtendedStorageTransaction, result: any) => {
          const resultCell = nodeResultCell.withTx(tx);
          const outputBindingSchema = schemaForRawBuiltinRootOutputBinding(
            tx,
            this.#runtime,
            resultCell,
            mappedOutputBindings,
          );
          recordRawBuiltinBindingSchemaPolicyInputs(
            tx,
            this.#runtime,
            resultCell,
            mappedOutputBindings,
          );
          recordRawBuiltinResultSchemaPolicyInput(
            tx,
            result,
          );
          sendValueToBinding(
            tx,
            resultCell,
            argumentCellLink!,
            mappedOutputBindings,
            resultForRawBuiltinOutputBinding(
              result,
              outputBindingSchema,
              builtinIdentity,
            ),
            { preserveLinkOutput: true },
          );
        },
        addCancel,
        nodeCause,
        // The parent cell under the pattern's result schema, whatever schema
        // the caller started the piece with: builtins copy it into the
        // `result` back-links of the cells they mint, and every runtime
        // running the piece writes those links.
        resultCell.asSchema(pattern.resultSchema),
        this.#runtime,
        outputBinding,
        // The resumed-from-synced-state flag is passed out-of-band (a behavioral
        // param, like `outputBinding`) instead of folded into the identity
        // `cause` above. It is transient (present only on resume), so hashing it
        // into the result-cell id would diverge a fresh runtime from a resumed
        // one for the same logical node — the root of the cross-runtime write
        // storm. Container-minting builtins (map/filter/flatMap) read it to
        // defer their per-element sub-pattern runs until sync completes too.
        defersInitialRunUntilSynced(schedulerRehydration),
        resolvedOutputSpot,
      );
    } finally {
      if (builtinFrame) popFrame(builtinFrame);
    }

    // Handle both legacy (just Action) and new (RawBuiltinResult) return formats
    const builtinAction = isRawBuiltinResult(builtinResult)
      ? builtinResult.action
      : builtinResult;
    // Capture point 2 of navigate-context.ts (builtins.md §4):
    // tag the builtin's action with the event context its instantiation
    // was a consequence of — the deferred start's carried context, or
    // the instantiating handler tx's own stamp when the result pattern
    // runs under it directly. The builtin's later scheduler runs (which
    // stamp as ordinary derivations) read the tag off the action. OFF
    // arm: both sources are undefined; one WeakMap miss.
    const navigateContext = navigateEventContextOf(tx) ??
      navigateEventContextFromRunInfo(
        waveRunContextOf(tx) ?? speculationRunContextOf(tx),
      );
    if (navigateContext !== undefined) {
      setNavigateEventContext(builtinAction, navigateContext);
    }
    const builtinIsEffect = isRawBuiltinResult(builtinResult)
      ? builtinResult.isEffect
      : undefined;
    const builtinDebounce = isRawBuiltinResult(builtinResult)
      ? builtinResult.debounce
      : undefined;
    const builtinNoDebounce = isRawBuiltinResult(builtinResult)
      ? builtinResult.noDebounce
      : undefined;
    const builtinThrottle = isRawBuiltinResult(builtinResult)
      ? builtinResult.throttle
      : undefined;
    const builtinDependencies = isRawBuiltinResult(builtinResult)
      ? builtinResult.dependencies
      : undefined;
    const useDeclaredReadsAsDependencies = isRawBuiltinResult(builtinResult)
      ? builtinResult.useDeclaredReadsAsDependencies
      : false;
    const deferUntilDemand = isRawBuiltinResult(builtinResult)
      ? builtinResult.deferUntilDemand
      : undefined;
    const builtinOnActionRegistered = isRawBuiltinResult(builtinResult)
      ? builtinResult.onActionRegistered
      : undefined;
    const builtinStoreWrites = isRawBuiltinResult(builtinResult)
      ? builtinResult.storeWrites ?? []
      : [];

    // Name the raw action for debugging - use implementation name or fallback to "raw"
    const impl = module.implementation as ((...args: unknown[]) => Action) & {
      src?: string;
      name?: string;
    };
    const rawTargetName = sanitizeDebugLabel(
      moduleRefName,
    ) ??
      sanitizeDebugLabel(
        (module as { debugName?: string }).debugName,
      ) ??
      sanitizeDebugLabel(impl.src) ??
      sanitizeDebugLabel(impl.name) ??
      "anonymous";
    const rawInstanceKey = programActionInstanceKey(
      schedulerActionInstanceKey({
        reads: inputCells,
        writes: outputCells,
      }),
      schedulerRehydration.implementationSelection,
    );
    const rawName = schedulerRawActionName(rawTargetName, rawInstanceKey);

    // Each run carries a frame of its own whose cause is the node's identity,
    // in a frame context of its own, as a lift's run does. The ids the run
    // mints come from that frame: an object it writes as an array element
    // becomes a document whose id derives from the node's cause and from what
    // the write writes (`frameAnchorIds()`), so every runtime running this
    // node mints the same documents for the same write. Drawn from the
    // runtime's own frame instead, they
    // differ from runtime to runtime, and a client's speculative echo of the
    // run then waits for documents the served run never writes
    // (speculation.md §2, "A speculative run mints the ids the served run
    // mints").
    const action: Action = (tx: IExtendedStorageTransaction) =>
      runInFrameContext(() => runBuiltin(tx));
    const runBuiltin = (tx: IExtendedStorageTransaction) => {
      if (schedulerRehydration.implementationSelection?.matches(tx) === false) {
        return;
      }
      const frame = pushFrameFromCause(nodeCause, {
        builtinRun: true,
        runtime: this.#runtime,
        tx,
        space: nodeResultCell.space,
        ...(builtinIdentity ? { implementationIdentity: builtinIdentity } : {}),
      });
      logger.timeStart("raw", "run", rawTargetName);
      let popFrameAfterReturn = true;
      try {
        const result = builtinAction(tx);
        if (result instanceof Promise) {
          // The frame stays pushed until the run settles, in this run's own
          // frame context, where nothing else running meanwhile sees it.
          popFrameAfterReturn = false;
          return result.finally(() => {
            popFrame(frame);
            logger.timeEnd("raw", "run", rawTargetName);
          });
        }
        logger.timeEnd("raw", "run", rawTargetName);
        return result;
      } catch (error) {
        logger.timeEnd("raw", "run", rawTargetName);
        throw error;
      } finally {
        if (popFrameAfterReturn) popFrame(frame);
      }
    };
    setRunnableName(action, rawName, { setSrc: true });
    const selectedActions = schedulerRehydration.implementationSelection
      ?.actions;
    if (selectedActions !== undefined) {
      selectedActions.add(action);
      addCancel(() => selectedActions.delete(action));
    }
    this.#applyImplementationHash(action, impl);
    (action as { schedulerInstanceKey?: string }).schedulerInstanceKey =
      rawInstanceKey;

    // Annotate raw actions with their pattern/module/write metadata so
    // scheduler registration can derive static surfaces and ordering hints.
    const staticRedirectWriteTargets = module.materializerWriteEnvelopes
      ? []
      : this.#collectStaticRedirectWriteTargets(tx, outputCells);
    const schedulingWrites = dedupeNormalizedLinks([
      ...outputCells,
      ...staticRedirectWriteTargets,
    ]);
    // isEffect can come from module options or from the builtin result
    const isEffect = module.isEffect ?? builtinIsEffect;
    Object.assign(action, builtinAction, {
      reads: inputCells,
      // An effect takes no write surface, so its stores are not declared.
      writes: isEffect ? schedulingWrites : dedupeNormalizedLinks([
        ...schedulingWrites,
        ...atEveryScope(builtinStoreWrites),
      ]),
      ...(module.materializerWriteEnvelopes
        ? { materializerWriteEnvelopes: module.materializerWriteEnvelopes }
        : {}),
      module,
      pattern,
    });

    const debounce = module.debounce ?? builtinDebounce;
    const noDebounce = module.noDebounce ?? builtinNoDebounce;
    const throttle = module.throttle ?? builtinThrottle;

    const schedulerDependencies = builtinDependencies ??
      (useDeclaredReadsAsDependencies
        ? {
          reads: inputCells.map(toMemorySpaceAddress),
          shallowReads: [],
          writes: [],
        }
        : undefined);
    const schedulerOptions = {
      isEffect,
      deferUntilDemand,
      debounce,
      noDebounce,
      throttle,
      ...schedulerRehydration,
    };

    addCancel(
      schedulerDependencies
        ? this.#runtime.scheduler.subscribe(
          action,
          schedulerDependencies,
          schedulerOptions,
        )
        : this.#runtime.scheduler.subscribe(action, schedulerOptions),
    );
    // The scheduler is keyed by the wrapper's identity, so hand the builtin
    // the wrapper — its own `action` cannot address the subscription.
    builtinOnActionRegistered?.(action);
  }

  #instantiatePassthroughNode(
    tx: IExtendedStorageTransaction,
    plan: NodePlan & { kind: "passthrough" },
    resultCell: Cell<any>,
    addCancel: AddCancel,
    pattern: Pattern,
    schedulerRehydration: SchedulerRehydrationSubscriptionOptions,
  ) {
    const argumentCellLink = getMetaLink(resultCell, "argument")!;
    const initialize = (instanceTx: IExtendedStorageTransaction) => {
      sendValueToBinding(
        instanceTx,
        resultCell.withTx(instanceTx),
        argumentCellLink,
        plan.outputs,
        plan.inputs,
        { derivedInternalCells: pattern.derivedInternalCells },
      );
    };
    initialize(tx);
    const initializers = schedulerRehydration.implementationSelection
      ?.instanceInitializers;
    if (initializers !== undefined) {
      initializers.add(initialize);
      addCancel(() => initializers.delete(initialize));
    }
  }

  /**
   * Binds a pattern node's child, inputs, and outputs on `resultCell`, and
   * derives the result cell the child runs under, the way its instantiation
   * mints it: from the fully resolved output spot the node writes through.
   */
  #bindPatternNode(
    tx: IExtendedStorageTransaction,
    module: Module,
    node: Node,
    resultCell: Cell<any>,
    pattern: Pattern,
    argumentLink?: NormalizedFullLink,
  ): PatternNodeBinding {
    // May be undefined: the owned-cell walk plans before setup writes the
    // meta on a fresh first run, and a child result cell is not synced yet
    // on a cold-cache resume. Binding needs the link only when an alias
    // actually names the argument document, and throws otherwise.
    // Substituting a different document instead would derive the wrong
    // `resultFor` identity and pre-sync the wrong owned-cell subtree;
    // a stand-in a caller supplies deliberately is what the
    // fresh run's pre-sync binds against.
    const argumentCellLink = argumentLink ??
      getMetaLink(resultCell, "argument");
    const implementation = module.implementation;
    if (!isPattern(implementation)) throw new Error(`Invalid pattern`);
    const bind = (): PatternNodeBindingCore => {
      this.#nodeBindingRecorder?.(
        resultCell.getAsNormalizedFullLink().id,
        node,
      );
      // The child's nodes are bound as the child's own start sees them: this
      // bind crosses one `defer` boundary of every alias inside the
      // implementation before the child instantiates it.
      const child = unwrapOneLevelAndBindToDoc(
        implementation,
        argumentCellLink,
        resultCell,
        { derivedInternalCells: pattern.derivedInternalCells },
      );
      // A node's inputs nearly always alias the argument document, so without
      // the link they stay unbound: a walk that runs before setup writes the
      // link wants the child's identity, which the outputs alone anchor, and
      // instantiation never runs without it.
      const inputs = argumentCellLink === undefined
        ? node.inputs
        : unwrapOneLevelAndBindToDoc(
          node.inputs,
          argumentCellLink,
          resultCell,
          {
            targetSchema: child.argumentSchema,
            derivedInternalCells: pattern.derivedInternalCells,
            // The links serialized into the sub-piece's argument doc must
            // keep the containing pattern's declared slot scopes; the
            // authored schema is the only place those declarations still
            // exist (the meta link carries a sanitized schema). See
            // foldDeclaredScopeIntoLinkSchema.
            sourceSchemas: { argument: pattern.argumentSchema },
          },
        );
      // VALUE BIND (kind: the descriptor's). Binding WITH the manifest
      // resolves a partialCause output to the descriptor's derived internal
      // cell, so `getDerivedInternalCellLink` mints its id under the
      // descriptor's kind: `computed:fid1:<hash>` for a descriptor classified
      // `kind: "computed"`, and the same `of:fid1:<hash>` the identity bind
      // below mints for a kindless one (the classifier declines the node, or
      // `experimental.computedCellIds` is off). This is the binding the child
      // link is SENT to (`sendValueToBinding` in `#instantiatePatternNode`),
      // so this is where the child's value actually lives — at a DIFFERENT
      // entity from the identity bind's only when the descriptor carries a
      // kind. See the identity bind for the pairing.
      const outputs = unwrapOneLevelAndBindToDoc(
        node.outputs,
        argumentCellLink,
        resultCell,
        {
          derivedInternalCells: pattern.derivedInternalCells,
          argumentCapSchema: pattern.argumentSchema,
        },
      );
      // Bind the output bindings first (as `#buildRawNodeInputs` does), so
      // the `argument`/`internal`/`result` pseudo-cell aliases resolve to
      // their DISTINCT concrete cells. Resolving the raw bindings would let
      // pseudo cells at the same path (e.g. `internal.x` vs `result.x`)
      // collapse onto the base result cell and collide on one shared child
      // cell. `bindPatterns: false` — output bindings never carry
      // sub-patterns to instantiate, so skip that work; we only need the
      // pseudo-cell aliases resolved to their concrete links.
      //
      // IDENTITY BIND (kind: always `of:`). This omits
      // `derivedInternalCells` where the value bind above passes it, and the
      // manifest descriptor is what carries the entity kind. Same cause, same
      // hash preimage — but no descriptor means no kind, so this mint always
      // lands on the unkinded `of:fid1:<hash>`
      // (docs/specs/computed-cell-identity.md: the preimage is kind-free, the
      // URI scheme IS the kind). Whether that is a SECOND entity depends on
      // the descriptor the value bind saw:
      //   - descriptor with `kind: "computed"` — the value bind minted
      //     `computed:fid1:<hash>`, so the two binds address two distinct
      //     entities that differ only by scheme, and the child link lives on
      //     the `computed:` one;
      //   - kindless descriptor (the classifier declined the node, or
      //     `experimental.computedCellIds` is off) — both binds land on this
      //     same `of:` entity, and the child link is written here.
      // The split is fine because both use the link purely as the
      // `resultFor` CAUSE — a stable coordinate, never read for a value. But
      // anything that wants to READ the child link must use the id the VALUE
      // bind minted: where the descriptor was computed, reading the `of:` one
      // returns undefined for a healthy piece.
      const identityOutputs = unwrapOneLevelAndBindToDoc(
        node.outputs,
        argumentCellLink,
        resultCell,
      );
      return {
        child,
        inputs,
        outputs,
        identityOutputs,
        // The manifest-blind bind above renders a partialCause alias as its
        // derived cell's kind-free id, which is cause-only — resolving it
        // would read an entity the kinded data never lives at (and kick a
        // doc pull nothing can satisfy), so the scan is told to take those
        // coordinates as they stand.
        causeOnlyIds: causeOnlySpotIds(
          resultCell,
          pattern.derivedInternalCells,
        ),
        instanceName: instanceNameOfNodeOutputs(node.outputs),
      };
    };
    // The child bound here is the pattern object the child's own nodes are
    // held under, so a plan that finds this binding hands its instantiation
    // the child the first plan bound, and the child's nodes find theirs. A
    // binding against a stand-in argument, or against none because the
    // instance's argument is not readable yet, is not held: a later plan of
    // the node binds against the argument the instance has by then, under
    // another key, so nothing would find the held one again.
    const binding = argumentCellLink === undefined ||
        isStandInArgument(argumentCellLink)
      ? bind()
      : this.#patternNodeBindings.bindingFor({
        ...this.#bindingSubjectMembers(node, pattern),
        // A node whose module is a registry reference keeps its identity
        // when the registry puts another pattern under the name. The
        // pattern it holds is named by content identity when it has one,
        // like the pattern holding the node.
        implementation: this.#patternSubjectMember(implementation),
        resultLink: resultCell.getAsNormalizedFullLink(),
        argumentLink: argumentCellLink,
        variant: bindingVariant("pattern", undefined),
      }, bind);
    const { child, inputs, outputs, instanceName } = binding;
    const io = {
      child,
      inputs,
      outputs,
      writes: findAllWriteRedirectCells(outputs, resultCell),
    };

    // If output bindings is a link to a non-redirect cell,
    // use that instead of creating a new cell.
    if (isSigilLink(outputs) && !isWriteRedirectLink(outputs)) {
      return {
        ...io,
        childResultCell: this.#runtime.getCellFromLink(
          parseLink(outputs, resultCell),
          child.resultSchema,
          tx,
        ),
        sendToBindings: false,
      };
    }
    // Identify the result cell by the (fully resolved) output spot
    // reserved for this node — a stable, position-derived, program-independent
    // identity — rather than hashing the pattern object (which drags in the
    // session-varying `program` and forces `materializeRuntimeProgram`). We
    // still mint a NEW cell and point the binding at it (`sendToBindings`);
    // we only borrow the resolved output link's coordinates as the cause. A
    // pattern node always writes through a write redirect, so the absence of
    // one leaves `childResultCell` undefined, which the instantiation refuses.
    const outputRedirect = firstResolvedOutputRedirect(
      this.#runtime,
      tx,
      binding.identityOutputs,
      resultCell,
      binding.causeOnlyIds,
    );
    if (outputRedirect === undefined) {
      return { ...io, childResultCell: undefined, sendToBindings: true };
    }
    // A named instance the parent's `instanceChildren` records a child for,
    // or whose child a start's pre-sync carried over, runs that child,
    // wherever its own spot would mint one.
    const carriedOver = instanceName === undefined
      ? undefined
      : this.#carriedOverInstanceChild(tx, resultCell, instanceName);
    return {
      ...io,
      childResultCell: carriedOver !== undefined
        ? this.#runtime.getCellFromLink(carriedOver, child.resultSchema, tx)
        : this.#mintChildResultCell(
          tx,
          module,
          child,
          outputRedirect,
          resultCell,
        ),
      sendToBindings: true,
      ...(instanceName !== undefined && { instanceName }),
    };
  }

  /**
   * The result cell a sub-pattern node with module `module` and child `child`
   * runs under, minted from `spot`, the resolved output spot it writes
   * through.
   */
  #mintChildResultCell(
    tx: IExtendedStorageTransaction | undefined,
    module: Module,
    child: Pattern,
    spot: NormalizedFullLink,
    resultCell: Cell<any>,
  ): Cell<any> {
    const resultScope = patternDefaultScope(child) ?? module.defaultScope;
    const targetSpace = module.targetSpace ?? resultCell.space;
    let childResultCell = this.#runtime.getCell(
      targetSpace,
      // A space's root sits where its genesis reservation says, which the
      // reservation fixed before this output existed.
      module.targetSpaceRoot ? inSpaceRootCause(targetSpace) : {
        resultFor: {
          space: spot.space,
          id: spot.id,
          path: [...spot.path],
        },
      },
      child.resultSchema,
      tx,
    );
    if (resultScope !== undefined && resultScope !== "space") {
      // The result cell's scope isn't "space", so we may have just created
      // this cell. If so, create the corresponding argument/internal cells.
      childResultCell = createCell(
        this.#runtime,
        { ...childResultCell.getAsNormalizedFullLink(), scope: resultScope },
        tx,
      );
    }
    return childResultCell;
  }

  /**
   * The child the named instance `instanceName` of the parent `resultCell`
   * carried over from a positional spot: the one setup recorded in the
   * parent's `instanceChildren`, or else the one a start's pre-sync found.
   */
  #carriedOverInstanceChild(
    tx: IExtendedStorageTransaction | undefined,
    resultCell: Cell<any>,
    instanceName: string,
  ): NormalizedFullLink | undefined {
    const parent = tx === undefined ? resultCell : resultCell.withTx(tx);
    return readInstanceChildren(parent).get(instanceName) ??
      this.#preparedCarryOvers.get(this.#getDocKey(resultCell))?.get(
        instanceName,
      );
  }

  /**
   * The result cell of the child the sub-pattern node with module `module`
   * runs on the parent `resultCell` under the partial cause `partialCause`.
   */
  #childAtPartialCause(
    tx: IExtendedStorageTransaction | undefined,
    resultCell: Cell<any>,
    module: Module,
    partialCause: JSONValue,
  ): Cell<any> {
    const spot = getDerivedInternalCellLink(resultCell, { partialCause });
    return this.#mintChildResultCell(
      tx,
      module,
      module.implementation as Pattern,
      { ...spot, path: [] },
      resultCell,
    );
  }

  /**
   * Records in the parent `resultCell`'s `instanceChildren` the children
   * `pattern`'s named instances carry over, in `tx`, and reports each
   * instance that finds none: whatever a version of the pattern without the
   * name set up for it stays where it is, unreached.
   */
  #recordInstanceCarryOver(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<any>,
  ): void {
    const { carried, uncarried } = this.#planInstanceCarryOver(
      resultCell,
      pattern,
      tx,
    );
    this.#preparedCarryOvers.delete(this.#getDocKey(resultCell));
    // A name the parent ran an instance under, which `pattern` no longer
    // gives, leaves that instance's child behind: an instance renamed from it
    // starts fresh.
    const named = new Set(
      (pattern.derivedInternalCells ?? []).map((descriptor) =>
        instanceNameOfPartialCause(descriptor.partialCause)
      ),
    );
    for (const entry of storedManifestOf(resultCell.withTx(tx))) {
      const name = instanceNameOfPartialCause(entry.partialCause);
      if (name === undefined || named.has(name)) continue;
      logger.warn("instance-carry-over", () => [
        debugStr`instance $quote${name} of ` +
        `${resultCell.getAsNormalizedFullLink().id} is no longer named, so ` +
        "its child is left where it is, and an instance renamed from it " +
        "starts fresh",
      ]);
    }
    for (
      const { name, legacyPartialCause, atSpot, recordDisagrees } of uncarried
    ) {
      if (recordDisagrees) {
        logger.warn("instance-carry-over", () => [
          debugStr`instance $quote${name} of ` +
          `${resultCell.getAsNormalizedFullLink().id} starts fresh: the ` +
          "parent's setup record numbers it differently from this runtime's " +
          "build of the pattern the parent last set up, so the child at the " +
          "number that build gives it may be another's",
        ]);
        continue;
      }
      logger.warn("instance-carry-over", () => [
        debugStr`instance $quote${name} of ` +
        `${resultCell.getAsNormalizedFullLink().id} starts fresh: it found ` +
        "no child to carry over from where a version without instance names " +
        "set one up" +
        (atSpot === undefined
          ? ""
          : debugStr`; the child ${atSpot.id} at its positional cause $quote${legacyPartialCause} ` +
            (atSpot.kept ? "is another instance's" : "is left where it is")),
      ]);
    }
    if (carried.size === 0) return;
    const parent = resultCell.withTx(tx);
    writeInstanceChildren(
      parent,
      new Map([...readInstanceChildren(parent), ...carried]),
    );
  }

  /**
   * The children `pattern`'s named instances carry over on the parent
   * `resultCell`, by instance name, and the names of the instances that find
   * none.
   *
   * An instance carries a child over the first time the parent sets up a
   * pattern that names it, provided the parent has been set up before: the
   * child a version of the pattern without the name set up under the
   * instance's positional cause. That cause is the one the pattern the parent
   * last set up gives the same name; this is exact wherever that pattern is
   * loaded in this runtime and names the instance. The pattern last set up is
   * the one the parent's setup record describes, or, with no record of the
   * current version, the one `patternSetupIdentity` names. Where the record
   * says that pattern's build numbered its cells otherwise than this
   * runtime's build of it does, a number this runtime's builds give may name
   * another child: an instance whose cell, or whose spot by order, is at
   * such a number goes to the match by pattern identity, and none takes the
   * child at its own positional spot. An instance that pattern, loaded, does
   * not name is matched to its positional children by order within each
   * pattern identity. Without that pattern, or where order places the
   * instance at no set-up child, an instance carries over the one child,
   * among the positional spots the parent's manifest records, that runs the
   * instance's own child pattern identity and that no positional node of
   * `pattern` sets up at its own spot; failing that, the child at its own
   * positional cause, unless the parent shows the children have moved spots.
   * A child is carried over by one instance at most.
   */
  #planInstanceCarryOver(
    resultCell: Cell<any>,
    pattern: Pattern,
    tx?: IExtendedStorageTransaction,
  ): {
    carried: Map<string, NormalizedFullLink>;
    uncarried: UncarriedInstance[];
  } {
    const carried = new Map<string, NormalizedFullLink>();
    const uncarried: UncarriedInstance[] = [];
    const parent = tx === undefined ? resultCell : resultCell.withTx(tx);
    const found = pendingInstances(parent, pattern);
    if (found === undefined) return { carried, uncarried };
    const { pending, manifest, recordedChildren } = found;

    const claimed = new Set<string>(
      [...recordedChildren.values()].map(documentKey),
    );
    const previous = this.#previouslySetUpPattern(parent, pattern);
    const previousRef = this.#lastSetUpRef(parent);
    // Where the record disagrees, a number this runtime's builds give may not
    // be where the parent's children sit. The exact match and order matching
    // pass over an instance or a spot at a number the record cannot vouch
    // for, which goes on to the match by pattern identity, which reads no
    // number; the rest are placed as ever. The step at an instance's own spot
    // is skipped for every instance, below.
    const disagreement = previous === undefined || previousRef === undefined
      ? undefined
      : this.#recordDisagreement(parent, previous, previousRef);
    const nodes = subPatternNodes(pattern);
    const unmatched: {
      name: string;
      module: Module;
      descriptor: DerivedInternalCellDescriptor;
    }[] = [];
    const unnamedBefore: typeof unmatched = [];
    for (const descriptor of pending) {
      const name = instanceNameOfPartialCause(descriptor.partialCause)!;
      const node = nodes.find((candidate) =>
        deepEqual(candidate.partialCause, descriptor.partialCause)
      );
      if (node === undefined) {
        uncarried.push({ name });
        continue;
      }
      // An instance the previous pattern does not name is new, or was
      // positional there: it is matched by order to that pattern's
      // positional children.
      if (
        previous !== undefined &&
        !previous.derivedInternalCells?.some((candidate) =>
          deepEqual(candidate.partialCause, descriptor.partialCause)
        )
      ) {
        unnamedBefore.push({ name, module: node.module, descriptor });
        continue;
      }
      if (previous === undefined) {
        unmatched.push({ name, module: node.module, descriptor });
        continue;
      }
      if (disagreement?.names.has(name)) {
        unmatched.push({ name, module: node.module, descriptor });
        continue;
      }
      const child = this.#previousInstanceChild(
        tx,
        parent,
        previous,
        descriptor,
      );
      if (child === undefined || claimed.has(documentKey(child))) {
        uncarried.push({ name });
        continue;
      }
      claimed.add(documentKey(child));
      carried.set(name, child);
    }
    // A child that a positional node of `pattern` sets up at its own spot,
    // under that node's own pattern identity, stays that node's child.
    for (const node of nodes) {
      if (!isPositionalPartialCause(node.partialCause)) continue;
      const child = this.#childAtPartialCause(
        tx,
        parent,
        node.module,
        node.partialCause,
      );
      const held = getPatternIdentityRef(child);
      const own = this.#runtime.patternManager.getArtifactEntryRef(
        node.module.implementation as Pattern,
      );
      if (
        held !== undefined && own !== undefined && samePatternRef(held, own)
      ) {
        claimed.add(documentKey(child.getAsNormalizedFullLink()));
      }
    }
    // An instance the previous pattern does not name takes the child that
    // matches it by order: the i-th of `pattern`'s instances of a pattern
    // identity, positional nodes and these instances together in the order
    // the builder numbered them, takes the child at the i-th positional spot
    // the previous pattern sets up under that identity. One that order places
    // at no set-up child, as when its own source changed in this update and
    // its pattern identity with it, goes on to the steps that follow.
    if (previous !== undefined && unnamedBefore.length > 0) {
      const spotsBefore = this.#positionalSpotsByIdentity(previous);
      const numbered: {
        key: string;
        number: number;
        entry?: (typeof unnamedBefore)[number];
      }[] = [];
      for (const node of nodes) {
        if (!isPositionalPartialCause(node.partialCause)) continue;
        const key = this.#patternIdentityKey(node.module);
        if (key === undefined) continue;
        numbered.push({ key, number: positionalNumber(node.partialCause) });
      }
      for (const entry of unnamedBefore) {
        const key = this.#patternIdentityKey(entry.module);
        if (key === undefined) {
          unmatched.push(entry);
          continue;
        }
        numbered.push({
          key,
          number: positionalNumber(entry.descriptor.legacyPartialCause),
          entry,
        });
      }
      numbered.sort((a, b) => a.number - b.number);
      const counts = new Map<string, number>();
      for (const { key, entry } of numbered) {
        const index = counts.get(key) ?? 0;
        counts.set(key, index + 1);
        if (entry === undefined) continue;
        const spot = spotsBefore.get(key)?.[index];
        if (
          spot === undefined ||
          disagreement?.numbers.has(positionalNumber(spot.partialCause))
        ) {
          unmatched.push(entry);
          continue;
        }
        const child = this.#childAtPartialCause(
          tx,
          parent,
          spot.module,
          spot.partialCause,
        );
        if (getPatternIdentityRef(child) === undefined) {
          unmatched.push(entry);
          continue;
        }
        const link = child.getAsNormalizedFullLink();
        if (claimed.has(documentKey(link))) {
          uncarried.push({
            name: entry.name,
            legacyPartialCause: spot.partialCause,
            atSpot: { id: link.id, kept: true },
          });
          continue;
        }
        claimed.add(documentKey(link));
        carried.set(entry.name, link);
      }
    }
    // Where the previous pattern does not place it, an instance carries over
    // the one child, among the positional spots the parent's manifest
    // records, whose pattern identity is the instance's own child pattern
    // identity. A child two instances would each take goes to neither.
    const picks = unmatched.map((entry) => ({
      entry,
      child: this.#soleRecordedChild(
        tx,
        parent,
        manifest,
        entry.module,
        claimed,
      ),
    }));
    for (const pick of picks) {
      const { child } = pick;
      if (
        child === undefined ||
        picks.some((other) =>
          other !== pick && other.child !== undefined &&
          documentKey(other.child) === documentKey(child)
        )
      ) {
        continue;
      }
      claimed.add(documentKey(child));
      carried.set(pick.entry.name, child);
      unmatched.splice(unmatched.indexOf(pick.entry), 1);
    }
    // What is left takes the child at its own positional spot, which is where
    // the child runs with no instance names, unless the parent shows the
    // children have moved spots. That spot is a number of this runtime's
    // build of `pattern`, which the record does not describe, so where the
    // record disagrees at all, nothing left takes its own spot, and it starts
    // fresh.
    for (const { name, module, descriptor } of unmatched) {
      if (disagreement !== undefined) {
        uncarried.push({ name, recordDisagrees: true });
        continue;
      }
      const left = this.#childAtPartialCause(
        tx,
        parent,
        module,
        descriptor.legacyPartialCause!,
      );
      const link = left.getAsNormalizedFullLink();
      if (
        getPatternIdentityRef(left) !== undefined &&
        !claimed.has(documentKey(link)) &&
        !this.#positionalChildMoved(
          tx,
          parent,
          pattern,
          manifest,
          module,
          descriptor,
          left,
        )
      ) {
        claimed.add(documentKey(link));
        carried.set(name, link);
        continue;
      }
      uncarried.push({
        name,
        legacyPartialCause: descriptor.legacyPartialCause,
        ...(getPatternIdentityRef(left) !== undefined && {
          atSpot: { id: link.id, kept: claimed.has(documentKey(link)) },
        }),
      });
    }
    return { carried, uncarried };
  }

  /**
   * The pattern the parent `resultCell` last set up, when it is `pattern`
   * itself or loaded in this runtime, and `undefined` otherwise.
   */
  #previouslySetUpPattern(
    resultCell: Cell<any>,
    pattern: Pattern,
  ): Pattern | undefined {
    const setupRef = this.#lastSetUpRef(resultCell);
    if (setupRef === undefined) return undefined;
    const ownRef = this.#runtime.patternManager.getArtifactEntryRef(pattern);
    if (ownRef !== undefined && samePatternRef(ownRef, setupRef)) {
      return pattern;
    }
    const loaded = this.#runtime.patternManager.artifactFromIdentitySync(
      setupRef.identity,
      setupRef.symbol,
    );
    return isPattern(loaded) ? loaded : undefined;
  }

  /**
   * The identity of the pattern the parent `resultCell` last set up: the one
   * its setup record describes, or, with no record of the current version,
   * the one its `patternSetupIdentity` names. A start repair re-stamps the
   * record and leaves the marker alone, and the children sit at the numbers
   * of the build the record describes.
   */
  #lastSetUpRef(
    resultCell: Cell<any>,
  ): { identity: string; symbol: string } | undefined {
    return readStoredSetupBuild(
      resultCell.getMetaRaw("patternSetupBuild", {
        meta: ignoreReadForScheduling,
      }),
    )?.pattern ?? getPatternSetupIdentityRef(resultCell);
  }

  /**
   * Where the parent `resultCell`'s setup record of `previous`, the pattern
   * it last set up as `ref`, numbers that pattern's cells otherwise than this
   * runtime's build of it does (`compareStoredSetupBuild()`), the numbers in
   * this runtime's build that the record cannot vouch for, and the names of
   * `previous`'s named instances at those numbers: a cell holding state that
   * the record shows at another number, and every cell of a description
   * whose cells the record cannot be matched with. `undefined` where the
   * parent holds no record of `ref`, or one that agrees.
   */
  #recordDisagreement(
    resultCell: Cell<any>,
    previous: Pattern,
    ref: { identity: string; symbol: string },
  ): { numbers: Set<number>; names: Set<string> } | undefined {
    const stamped = readStoredSetupBuild(
      resultCell.getMetaRaw("patternSetupBuild", {
        meta: ignoreReadForScheduling,
      }),
    );
    if (stamped === undefined || !samePatternRef(stamped.pattern, ref)) {
      return undefined;
    }
    const { record, cells } = this.#describedBuild(previous, ref);
    const comparison = compareStoredSetupBuild(stamped, record, cells);
    if (comparison.kind !== "held") return undefined;
    const unmatched = new Set(
      comparison.ambiguous.map(({ description }) => description),
    );
    const numbers = new Set([
      ...comparison.moved.map((cell) => cell.to),
      ...cells.filter((cell) => unmatched.has(cell.description)).map((
        cell,
      ) => cell.number),
    ]);
    const names = new Set<string>();
    for (const descriptor of previous.derivedInternalCells ?? []) {
      const name = instanceNameOfPartialCause(descriptor.partialCause);
      if (
        name !== undefined && descriptor.legacyPartialCause !== undefined &&
        numbers.has(positionalNumber(descriptor.legacyPartialCause))
      ) {
        names.add(name);
      }
    }
    return { numbers, names };
  }

  /**
   * The set-up child the instance `descriptor` names sits at under `previous`,
   * the pattern the parent `resultCell` last set up: the child under the
   * positional cause `previous` gives the same instance name.
   */
  #previousInstanceChild(
    tx: IExtendedStorageTransaction | undefined,
    resultCell: Cell<any>,
    previous: Pattern,
    descriptor: DerivedInternalCellDescriptor,
  ): NormalizedFullLink | undefined {
    const earlier = previous.derivedInternalCells?.find((candidate) =>
      deepEqual(candidate.partialCause, descriptor.partialCause)
    );
    if (earlier?.legacyPartialCause === undefined) return undefined;
    const node = subPatternNodes(previous).find((candidate) =>
      deepEqual(candidate.partialCause, descriptor.partialCause)
    );
    if (node === undefined) return undefined;
    const child = this.#childAtPartialCause(
      tx,
      resultCell,
      node.module,
      earlier.legacyPartialCause,
    );
    return getPatternIdentityRef(child) === undefined
      ? undefined
      : child.getAsNormalizedFullLink();
  }

  /**
   * The positional spots of `pattern`'s sub-pattern nodes, in the order the
   * builder numbered them, by the key `#patternIdentityKey()` gives each
   * node's child pattern.
   */
  #positionalSpotsByIdentity(
    pattern: Pattern,
  ): Map<string, { module: Module; partialCause: JSONValue }[]> {
    const spots = new Map<
      string,
      { module: Module; partialCause: JSONValue }[]
    >();
    const nodes = subPatternNodes(pattern)
      .filter(({ partialCause }) => isPositionalPartialCause(partialCause))
      .sort((a, b) =>
        positionalNumber(a.partialCause) - positionalNumber(b.partialCause)
      );
    for (const { module, partialCause } of nodes) {
      const key = this.#patternIdentityKey(module);
      if (key === undefined) continue;
      const list = spots.get(key) ?? [];
      list.push({ module, partialCause });
      spots.set(key, list);
    }
    return spots;
  }

  /**
   * A key naming the pattern identity of the child of `module`, or
   * `undefined` where its pattern has none in this runtime.
   */
  #patternIdentityKey(module: Module): string | undefined {
    const ref = this.#runtime.patternManager.getArtifactEntryRef(
      module.implementation as Pattern,
    );
    return ref === undefined ? undefined : `${ref.identity}\0${ref.symbol}`;
  }

  /**
   * The one unclaimed child, among the positional spots the parent
   * `resultCell`'s manifest records, that runs the pattern identity of the
   * child of `module`; `undefined` when no spot or more than one does.
   */
  #soleRecordedChild(
    tx: IExtendedStorageTransaction | undefined,
    resultCell: Cell<any>,
    manifest: readonly InternalCellDescriptor[],
    module: Module,
    claimed: ReadonlySet<string>,
  ): NormalizedFullLink | undefined {
    const wanted = this.#runtime.patternManager.getArtifactEntryRef(
      module.implementation as Pattern,
    );
    if (wanted === undefined) return undefined;
    let found: NormalizedFullLink | undefined;
    for (const entry of manifest) {
      if (!isPositionalPartialCause(entry.partialCause)) continue;
      const child = this.#childAtPartialCause(
        tx,
        resultCell,
        module,
        entry.partialCause,
      );
      const ref = getPatternIdentityRef(child);
      if (ref === undefined || !samePatternRef(ref, wanted)) continue;
      const link = child.getAsNormalizedFullLink();
      if (claimed.has(documentKey(link))) continue;
      if (found !== undefined) return undefined;
      found = link;
    }
    return found;
  }

  /**
   * Whether the parent `resultCell` shows that `child`, at the positional
   * cause `descriptor` gives a named instance of module `module` without its
   * name, is not that instance's child: `child` runs a pattern identity other
   * than the instance's own, and either another sub-pattern node of `pattern`
   * sets up the identity `child` runs, or a child of the instance's own
   * identity runs at another positional spot the parent's manifest records.
   */
  #positionalChildMoved(
    tx: IExtendedStorageTransaction | undefined,
    resultCell: Cell<any>,
    pattern: Pattern,
    manifest: readonly InternalCellDescriptor[],
    module: Module,
    descriptor: DerivedInternalCellDescriptor,
    child: Cell<any>,
  ): boolean {
    const held = getPatternIdentityRef(child);
    const wanted = this.#runtime.patternManager.getArtifactEntryRef(
      module.implementation as Pattern,
    );
    if (held === undefined || wanted === undefined) return false;
    if (getInstanceNameStamp(child) !== undefined) return true;
    if (samePatternRef(held, wanted)) return false;
    for (const node of subPatternNodes(pattern)) {
      if (deepEqual(node.partialCause, descriptor.partialCause)) continue;
      const other = this.#runtime.patternManager.getArtifactEntryRef(
        node.module.implementation as Pattern,
      );
      if (other !== undefined && samePatternRef(other, held)) return true;
    }
    for (const entry of manifest) {
      if (!isPositionalPartialCause(entry.partialCause)) continue;
      if (deepEqual(entry.partialCause, descriptor.legacyPartialCause)) {
        continue;
      }
      const ref = getPatternIdentityRef(
        this.#childAtPartialCause(tx, resultCell, module, entry.partialCause),
      );
      if (ref !== undefined && samePatternRef(ref, wanted)) return true;
    }
    return false;
  }

  /**
   * Makes what `#planInstanceCarryOver()` reads on `resultCell` local before
   * setup reads it synchronously, and keeps the plan for the pre-sync's node
   * binding: the pattern the parent last set up, loaded by its identity, the
   * children at the positional causes that pattern gives the instances it
   * names, and the children at every positional spot the parent's manifest
   * records, which order matching and the steps after it read.
   */
  async #prepareInstanceCarryOver(
    resultCell: Cell<any>,
    pattern: Pattern,
  ): Promise<void> {
    // Nothing pending means nothing to load or sync: the work below is for
    // the one setup that carries a parent's children over.
    if (pendingInstances(resultCell, pattern) === undefined) {
      this.#preparedCarryOvers.delete(this.#getDocKey(resultCell));
      return;
    }
    const setupRef = this.#lastSetUpRef(resultCell);
    if (
      setupRef !== undefined &&
      this.#previouslySetUpPattern(resultCell, pattern) === undefined
    ) {
      // A pattern that no longer loads leaves the identity fallback below.
      await this.#runtime.patternManager.loadPatternByIdentity(
        setupRef.identity,
        setupRef.symbol,
        resultCell.space,
      ).catch((error) => {
        logger.warn("instance-carry-over", () => [
          `could not load ${setupRef.identity}#${setupRef.symbol}, the ` +
          "pattern last set up, to carry named instances' children over",
          error,
        ]);
      });
    }
    const previous = this.#previouslySetUpPattern(resultCell, pattern);
    const manifest = storedManifestOf(resultCell);
    // Each candidate child, once per document. A module changes which
    // document a cause names only through its target space, a space-root
    // reservation and its scope, so most modules name the same one, and what
    // carry-over reads of it is its own metadata, whatever schema it is
    // synced under.
    const children = new Map<string, Cell<any>>();
    const addChild = (child: Cell<any>) =>
      children.set(documentKey(child.getAsNormalizedFullLink()), child);
    for (const { module } of subPatternNodes(pattern)) {
      for (const entry of manifest) {
        if (!isPositionalPartialCause(entry.partialCause)) continue;
        addChild(
          this.#childAtPartialCause(
            undefined,
            resultCell,
            module,
            entry.partialCause,
          ),
        );
      }
    }
    if (previous !== undefined) {
      for (const descriptor of previous.derivedInternalCells ?? []) {
        if (descriptor.legacyPartialCause === undefined) continue;
        const node = subPatternNodes(previous).find((candidate) =>
          deepEqual(candidate.partialCause, descriptor.partialCause)
        );
        if (node === undefined) continue;
        addChild(
          this.#childAtPartialCause(
            undefined,
            resultCell,
            node.module,
            descriptor.legacyPartialCause,
          ),
        );
      }
    }
    await Promise.all([...children.values()].map((child) => child.sync()));
    const { carried } = this.#planInstanceCarryOver(resultCell, pattern);
    const key = this.#getDocKey(resultCell);
    if (carried.size > 0) {
      this.#preparedCarryOvers.set(key, carried);
    } else {
      this.#preparedCarryOvers.delete(key);
    }
  }

  /**
   * Throws, naming the pattern identities it knows, when a positional or
   * named sub-pattern node of `pattern` would set its child up over a child
   * the parent `resultCell` keeps elsewhere (`#refuseDisplacedChild()`), for
   * each such node whose child this parent owns: not a child that is its
   * space's root, nor one managed in a space of its own. A named instance's
   * child is the one the parent's `instanceChildren` records for it, where it
   * records one.
   *
   * Only a parent its updater has pointed at `pattern` is judged: its stored
   * `patternIdentity` already names `pattern`, while its setup marker names
   * another pattern or none. A parent that runs whichever pattern a
   * computation returns is set up with a pattern its pointer does not yet
   * name, and an unrelated pattern there is no sign that children moved. So a
   * parent set up as part of an update of an enclosing pattern is not judged
   * either, and a root an updater points at an unrelated pattern is judged as
   * though it ran a newer version of its own. Only spots the parent's stored
   * manifest records are read, since no child can be set up at any other.
   */
  #refuseDisplacedChildren(
    tx: IExtendedStorageTransaction,
    pattern: Pattern,
    resultCell: Cell<any>,
  ): void {
    const parent = resultCell.withTx(tx);
    const incoming = this.#runtime.patternManager.getArtifactEntryRef(pattern);
    const pointer = getPatternIdentityRef(parent);
    const marker = getPatternSetupIdentityRef(parent);
    if (
      incoming === undefined || pointer === undefined ||
      !samePatternRef(pointer, incoming) ||
      (marker !== undefined && samePatternRef(marker, incoming))
    ) {
      return;
    }
    const manifest = storedManifestOf(parent);
    const recorded = recordedPositionalSpots(manifest);
    const recordedInstances = recordedInstanceNames(manifest);
    const recordedChildren = readInstanceChildren(parent);
    for (const { module, partialCause } of subPatternNodes(pattern)) {
      // Only a spot the stored manifest records, or a child the parent's
      // `instanceChildren` records for a named instance, can hold a child
      // already, and only a positional or named one can hold another's: a
      // spot a result key, a node input or `.for()` names does not shift with
      // its siblings, and no instance stamps the child there.
      const instanceName = instanceNameOfPartialCause(partialCause);
      const judged = isPositionalPartialCause(partialCause)
        ? recorded.has(positionalNumber(partialCause))
        : instanceName !== undefined &&
          (recordedInstances.has(instanceName) ||
            recordedChildren.has(instanceName));
      if (!judged) continue;
      // A space's root sits where its space's genesis reserved it, whatever
      // the node's cause, so no shift between this parent's spots moves it.
      if (module.targetSpaceRoot) continue;
      const link = instanceName === undefined
        ? undefined
        : recordedChildren.get(instanceName);
      const child = link !== undefined
        ? this.#runtime.getCellFromLink(link, undefined, tx)
        : this.#childAtPartialCause(tx, resultCell, module, partialCause);
      if (resumesIndependently(child, resultCell)) continue;
      this.#refuseDisplacedChild(
        tx,
        resultCell,
        pattern,
        module.implementation as Pattern,
        child,
        partialCause,
        recorded,
      );
    }
  }

  /**
   * Throws rather than let the child of `childPattern`, at the positional or
   * named spot `partialCause` names, set up over `storedChild` when that cell
   * holds a different child the parent `resultCell` keeps elsewhere: a child
   * stamped with another instance's name, a child the parent's
   * `instanceChildren` records for another named instance, or, where
   * `partialCause` is positional, a sign that the parent's positional children
   * have moved spots, which is `storedChild` running another pattern identity
   * while either a child of `childPattern`'s identity runs at another
   * positional spot, or another positional spot of `pattern` sets up the
   * identity `storedChild` runs. A child is looked for only at the positional
   * spots in `recorded`, the ones the parent's stored manifest records, and no
   * spot whose node sets up a space's root is counted. A child whose identity
   * differs with no such sign is the same child under a newer version of its
   * own source.
   */
  #refuseDisplacedChild(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<any>,
    pattern: Pattern,
    childPattern: Pattern,
    storedChild: Cell<any>,
    partialCause: JSONValue,
    recorded: ReadonlySet<number>,
  ): void {
    this.#displacedChildReadRecorder?.(
      storedChild.getAsNormalizedFullLink().id,
    );
    const instanceName = instanceNameOfPartialCause(partialCause);
    const positional = isPositionalPartialCause(partialCause);
    const stored = getPatternSetupIdentityRef(storedChild) ??
      getPatternIdentityRef(storedChild);
    const incoming = this.#runtime.patternManager.getArtifactEntryRef(
      childPattern,
    );
    const describe = (ref: { identity: string; symbol: string }) =>
      `${ref.identity}#${ref.symbol}`;
    const holder = instanceName !== undefined
      ? `instance "${instanceName}"`
      : "a positional spot";
    const settingUp = incoming !== undefined
      ? describe(incoming)
      : "a pattern with no identity";
    const over = stored !== undefined
      ? `the child of ${describe(stored)}`
      : "a child with no stored pattern identity";
    // The stamp and the parent's `instanceChildren` record alone decide these
    // refusals, so they hold for a child whose pattern identity was never
    // stored, and whatever the two identities; the identities only name the
    // two sides in the message.
    const stamped = getInstanceNameStamp(storedChild);
    if (stamped !== undefined && stamped !== instanceName) {
      throw new Error(
        `refusing to set up ${settingUp} for ${holder} over ${over} that ` +
          `instance "${stamped}" set up`,
      );
    }
    const storedKey = documentKey(storedChild.getAsNormalizedFullLink());
    for (const [name, link] of readInstanceChildren(resultCell.withTx(tx))) {
      if (name === instanceName || documentKey(link) !== storedKey) continue;
      throw new Error(
        `refusing to set up ${settingUp} for ${holder} over ${over} that ` +
          `instance "${name}" carries`,
      );
    }
    if (stored === undefined || incoming === undefined) return;
    if (!positional || samePatternRef(stored, incoming)) return;
    for (const { module, partialCause } of subPatternNodes(pattern)) {
      // A space's root child sits at its space's genesis address rather than
      // at a spot of this parent, so it shows nothing about how the parent's
      // spots have moved.
      if (!isPositionalPartialCause(partialCause) || module.targetSpaceRoot) {
        continue;
      }
      const other = this.#childAtPartialCause(
        tx,
        resultCell,
        module,
        partialCause,
      );
      if (documentKey(other.getAsNormalizedFullLink()) === storedKey) continue;
      // A child is set up only at a spot the stored manifest records, so the
      // child at any other spot is not read.
      let otherRef: { identity: string; symbol: string } | undefined;
      if (recorded.has(positionalNumber(partialCause))) {
        this.#displacedChildReadRecorder?.(other.getAsNormalizedFullLink().id);
        otherRef = getPatternSetupIdentityRef(other) ??
          getPatternIdentityRef(other);
      }
      const wanted = this.#runtime.patternManager.getArtifactEntryRef(
        module.implementation as Pattern,
      );
      if (otherRef !== undefined && samePatternRef(otherRef, incoming)) {
        throw new Error(
          `refusing to set up ${describe(incoming)} for a positional spot ` +
            `over the child of ${describe(stored)}: a child of ` +
            `${describe(incoming)} runs at another positional spot of its ` +
            "parent, so the children have moved spots",
        );
      }
      if (wanted !== undefined && samePatternRef(wanted, stored)) {
        throw new Error(
          `refusing to set up ${describe(incoming)} for a positional spot ` +
            `over the child of ${describe(stored)}: another positional spot ` +
            `of its parent sets up ${describe(stored)}, so the children have ` +
            "moved spots",
        );
      }
    }
  }

  #instantiatePatternNode(
    tx: IExtendedStorageTransaction,
    plan: NodePlan & { kind: "pattern" },
    resultCell: Cell<any>,
    addCancel: AddCancel,
    pattern: Pattern,
    schedulerRehydration: SchedulerRehydrationSubscriptionOptions = {},
  ) {
    const parentResultCell = resultCell;
    const argumentCellLink = getMetaLink(resultCell, "argument")!;
    const { child: patternImpl, inputs, outputs, sendToBindings } = plan;
    if (plan.childResultCell === undefined) {
      throw new Error(
        "instantiatePatternNode: result cell requires a write-redirect " +
          "output binding to anchor a reload-stable identity",
      );
    }
    const childResultCell = plan.childResultCell;

    const sourceKey = getTxDebugActionId(tx) ?? "none";
    triggerFlowLogger.debug(`instantiate-pattern-node/${sourceKey}`, () => [
      `[PATTERN-NODE] source=${sourceKey}`,
      `result=${childResultCell.getAsNormalizedFullLink().id}`,
      `pattern=${describePatternOrModule(patternImpl)}`,
      `sendToBindings=${sendToBindings}`,
    ]);

    // A serving runtime derives only the space it serves (protocol.md §2b).
    // It instantiates a new child placed in another space in the transaction
    // that provisions it, so that the child's streams, nested ones included,
    // are there to send to once that commits, and stops it there; the loop of
    // the child's space runs it.
    const servedSpace = this.#runtime.storageManager.servingHomeSpace;
    const derivedElsewhere = servedSpace !== undefined &&
      childResultCell.space !== servedSpace;

    const initialize = (instanceTx: IExtendedStorageTransaction) => {
      const storedChild = childResultCell.withTx(instanceTx);
      const crossSpace = childResultCell.space !== parentResultCell.space;
      // An independently managed child owns its code and inputs, including
      // after an owner detaches it. History keeps that fact after the origin
      // is cleared; ordinary untracked nested children still bind inputs.
      const resumeExisting = resumesIndependently(
        storedChild,
        parentResultCell,
      );
      // A child placed elsewhere whose setup is stored already belongs to its
      // own space's loop, so a serving runtime neither sets it up again nor
      // resumes it.
      const leftAlone = derivedElsewhere &&
        (resumeExisting || getPatternIdentityRef(storedChild) !== undefined);
      if (crossSpace && !resumeExisting && !leftAlone) {
        // Cross-space child pattern: run it inline in a multi-space transaction
        // (child space committed first) rather than re-instantiating it in a
        // deferred second transaction, which would lose its verified-function
        // identity. The journal allows the cross-space write once opted in.
        this.enableCrossSpaceChildCommit(
          instanceTx,
          childResultCell.space,
          parentResultCell.space,
        );
        // A fresh runtime navigating to the child piece loads its
        // pattern artifacts from `resultCell.space` (the child's own space),
        // where neither the meta nor the compiled closure exist yet. Replicate
        // them there (fire-and-forget) so the child is independently loadable.
        // On a SERVING runtime the replication's writebacks into the child's
        // space are FOREIGN to the home wave, so they ride the instantiating
        // run's delegated carriage (protocol.md §2b) — the served mirror of
        // the client committing the program under the user's own session;
        // without it the wave's accept gate refuses the crossing and the
        // child space's program never materializes.
        this.#runtime.patternManager.replicatePatternToSpace(
          patternImpl,
          childResultCell.space,
          parentResultCell.space,
          delegatedCarriageOf(waveRunContextOf(instanceTx)),
        );
        if (plan.module.targetSpaceRoot) {
          this.#linkSpaceRootIfAbsent(instanceTx, childResultCell);
        }
      }
      if (
        !resumeExisting && !leftAlone && plan.instanceName !== undefined &&
        getInstanceNameStamp(storedChild) !== plan.instanceName
      ) {
        storedChild.setMetaRaw(
          "instanceName",
          plan.instanceName,
          rawMetaWriteAuthorization,
        );
      }
      // A nested node of the parent's own graph claims none: the parent's
      // program re-instantiates it on each release of the parent, so an
      // origin of its own would be followed twice. A child in a space of its
      // own, or one a handler made, outlives the program that made it, and is
      // what a release has to reach.
      const outlivesParent = crossSpace ||
        this.#handlerResultPatterns.has(pattern);
      const sourceOrigin = outlivesParent && !resumeExisting && !leftAlone
        ? this.#childSystemOrigin(instanceTx, parentResultCell, patternImpl)
        : undefined;
      const options = {
        awaitSyncBeforeInitialRun: defersInitialRunUntilSynced(
          schedulerRehydration,
        ),
        parentPieceRootId: parentResultCell.getAsNormalizedFullLink().id,
        ...(crossSpace ? { parentPieceSpace: parentResultCell.space } : {}),
      };
      if (leftAlone && this.isRunning(childResultCell)) {
        this.#stopResult(childResultCell);
      }
      // Ahead of every way the child is started or resumed below, and where
      // it is found running: from here on it is beneath this parent, and its
      // nodes run for the demanders of the parent's roots. This is ahead of
      // `instanceTx`'s commit, as a start's own recording of the chain is,
      // and a chain only grows, so an instantiation that does not land
      // leaves the child beneath this parent for the rest of the runtime's
      // life. Its nodes then run for demanders of a root they need not have
      // run for, and its currency record names this parent as enclosing it.
      this.#demandRootChainFor(
        childResultCell.getAsNormalizedFullLink().id,
        options.parentPieceRootId,
      );
      // Reached for a child in the space this runtime serves whose parent
      // lives in another, or on a serving runtime that serves no space.
      const resumesScoped = !leftAlone && resumeExisting &&
        this.#usesScopedPrograms(childResultCell);
      if (resumesScoped) {
        this.#startScopedPrograms(storedChild, { ...options, tx: instanceTx });
      }
      const childRun: RunResult<unknown> = leftAlone || resumesScoped
        ? { resultCell: childResultCell }
        : !resumeExisting
        ? this.#runWithStartOwnership(
          instanceTx,
          patternImpl,
          inputs,
          storedChild,
          {
            ...options,
            ...(sourceOrigin === undefined ? {} : { sourceOrigin }),
          },
          !derivedElsewhere,
        )
        : this.#resumeChildAfterCommit(instanceTx, childResultCell, options);
      if (childRun.cancelDeferredStart !== undefined) {
        // Each actor initializer may own a separate pending start. Register
        // its exact token so parent teardown cannot stop a replacement run.
        const cancel = childRun.cancelDeferredStart;
        addCancel(() => {
          if (
            !this.#independentlyStartedResults.has(
              this.#getDocKey(childResultCell),
            )
          ) cancel();
        });
      }

      if (sendToBindings) {
        sendValueToBinding(
          instanceTx,
          parentResultCell.withTx(instanceTx),
          argumentCellLink,
          outputs,
          childResultCell.getAsLink(),
          { derivedInternalCells: pattern.derivedInternalCells },
        );
      }
      return childRun;
    };
    const childRun = initialize(tx);
    // Static bindings and child setup belong to each selected actor. The
    // enclosing program group owns one graph and one child retention.
    const initializers = schedulerRehydration.implementationSelection
      ?.instanceInitializers;
    if (initializers !== undefined) {
      initializers.add(initialize);
      addCancel(() => initializers.delete(initialize));
    }

    if (derivedElsewhere) return;
    addCancel(
      this.#usesScopedPrograms(childResultCell)
        ? this.retainChild(childResultCell)
        : () => {
          if (childRun.cancelDeferredStart === undefined) {
            this.releaseChild(childResultCell, childRun.installedCancel);
          }
        },
    );
  }

  /**
   * Links `root` as the root of its space in `tx`, unless a root is linked
   * there already. Reading the slot puts it in `tx`'s read set, so a rival
   * linking a root first makes this commit conflict rather than replace it.
   */
  #linkSpaceRootIfAbsent(
    tx: IExtendedStorageTransaction,
    root: Cell<unknown>,
  ): void {
    const slot = this.#runtime.getSpaceCell(root.space).withTx(tx).key(
      "defaultPattern",
    );
    if (slot.getRaw() !== undefined) return;
    slot.set(root.withTx(tx));
  }

  /** Resumes a child from its retained source after its parent's commit. */
  #resumeChildAfterCommit<T>(
    tx: IExtendedStorageTransaction,
    resultCell: Cell<T>,
    options: StartAttempt["options"],
  ): RunResult<T> {
    const ownership = this.#createDeferredStartOwnership(resultCell);
    tx.addCommitCallback((_committedTx, result) => {
      if (result.error) {
        ownership.cancel();
        return;
      }
      if (ownership.isCancelled()) return;
      const reportFailed = (error: unknown): never => {
        ownership.cancel();
        this.#reportPieceStartCommitFailure(
          `piece-start/${resultCell.sourceURI}`,
          error,
        );
        throw error;
      };
      const work = this.#startFromServedState(
        resultCell.withTx(),
        ownership,
        options,
      )
        .then((started) => {
          if (!started) ownership.cancel();
        })
        .catch(reportFailed);
      this.#runtime.scheduler.trackBackgroundTask(work);
    });
    return { resultCell, cancelDeferredStart: ownership.cancel };
  }
}

function getTxDebugActionId(
  tx?: IExtendedStorageTransaction,
): string | undefined {
  return tx ? (tx.tx as { debugActionId?: string }).debugActionId : undefined;
}

/**
 * The top-level slots `argument`, an argument a caller supplies to a setup,
 * names: none unless it is a plain record, which is the one shape whose slots
 * fold over a stored argument's (`foldStoredArgumentSlots()`).
 */
function namedArgumentSlots(argument: unknown): ReadonlySet<string> {
  return isFabricPlainObject(argument as FabricValue) && !isCellLink(argument)
    ? new Set(Object.keys(argument as object))
    : new Set();
}

/**
 * Read the content-addressed `{ identity, symbol }` pattern reference — the ONLY
 * pattern pointer — from a result cell's `patternIdentity` meta. Returns
 * undefined for a cell that carries no such pointer (a keyless hand-built
 * pattern run in-session, or a legacy result cell predating the migration; the
 * latter is unrecoverable by the sanctioned data-wipe decision).
 */
export function getPatternIdentityRef(
  resultCell: Cell<unknown>,
): { identity: string; symbol: string } | undefined {
  const raw = resultCell.getMetaRaw("patternIdentity", {
    meta: ignoreReadForScheduling,
  });
  return asPatternIdentityRef(raw);
}

/**
 * Read the identity whose complete setup state was installed on a result cell.
 * This is a setup-completion marker; pattern loading uses `patternIdentity`.
 */
export function getPatternSetupIdentityRef(
  resultCell: Cell<unknown>,
): { identity: string; symbol: string } | undefined {
  const raw = resultCell.getMetaRaw("patternSetupIdentity", {
    meta: ignoreReadForScheduling,
  });
  return asPatternIdentityRef(raw);
}

/**
 * Read the active web or fabric source origin stored in `patternSource`.
 * Undefined means the piece is detached.
 */
export function getPatternSource(
  resultCell: Cell<unknown>,
): string | undefined {
  const raw = resultCell.getMetaRaw("patternSource", {
    meta: ignoreReadForScheduling,
  });
  return typeof raw === "string" ? raw : undefined;
}

/**
 * Stamp a piece's `patternSource` provenance. Meta writes are transactional, so
 * a transaction is required (mirrors the `patternIdentity` write).
 */
export function setPatternSource(
  resultCell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  url: string,
): void {
  resultCell.withTx(tx).setMetaRaw(
    "patternSource",
    url,
    rawMetaWriteAuthorization,
  );
}

/**
 * Stamp `origin` on a piece that `tx` creates from it, with the record that
 * the piece follows that origin: the piece runs what the origin offered,
 * which is what a later follow that finds the same source concludes. That
 * follow then writes nothing (`samePieceReconciliation()`), so the piece's
 * result document gets no new revision on its account. `pattern` is the
 * pattern the piece was created running, or `undefined` where the caller
 * cannot name one, which stamps the origin alone.
 */
export function stampCreatedFromOrigin(
  resultCell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  origin: string,
  pattern: { identity: string; symbol: string } | undefined,
): void {
  setPatternSource(resultCell, tx, origin);
  if (pattern === undefined) return;
  setPieceReconciliation(resultCell, tx, {
    outcome: "followed",
    at: Date.now(),
    origin,
    offered: { identity: pattern.identity, symbol: pattern.symbol },
  });
}

/**
 * The entries of one list of {@link PieceSourceDelegations}, or `undefined`
 * where it is malformed: anything but an array of entries each naming a
 * module once, with at least one predecessor, none of them the module.
 */
function pieceSourceDelegationEntries(
  value: unknown,
): ModuleDelegationMap | undefined {
  if (!Array.isArray(value)) return undefined;
  const entries = new Map<string, ReadonlySet<string>>();
  for (const entry of value as unknown[]) {
    if (
      !isObjectOrArray(entry) || Array.isArray(entry) ||
      typeof entry.identity !== "string" || entry.identity.length === 0 ||
      entries.has(entry.identity) ||
      !Array.isArray(entry.predecessors) || entry.predecessors.length === 0 ||
      !entry.predecessors.every((predecessor: unknown) =>
        typeof predecessor === "string" && predecessor.length > 0 &&
        predecessor !== entry.identity
      )
    ) {
      return undefined;
    }
    entries.set(entry.identity, new Set(entry.predecessors as string[]));
  }
  return entries;
}

/**
 * The piece's `pieceSourceDelegations` member, raw, when it names
 * `patternIdentity`.
 */
function pieceSourceDelegationsFor(
  resultCell: Cell<unknown>,
  patternIdentity: string,
): Record<string, unknown> | undefined {
  const raw = resultCell.getMetaRaw("pieceSourceDelegations", {
    meta: ignoreReadForScheduling,
  });
  return isObjectOrArray(raw) && !Array.isArray(raw) &&
      raw.identity === patternIdentity
    ? raw as Record<string, unknown>
    : undefined;
}

/**
 * The delegations the piece's `pieceSourceDelegations` member records for
 * `patternIdentity`, which a start registers: empty when the member is
 * absent, names another pattern, or its `delegations` are malformed. A
 * malformed member grants nothing and refuses nothing. It reads nothing but
 * the `delegations`.
 */
export function getPieceSourceDelegations(
  resultCell: Cell<unknown>,
  patternIdentity: string,
): ModuleDelegationMap {
  return pieceSourceDelegationEntries(
    pieceSourceDelegationsFor(resultCell, patternIdentity)?.delegations,
  ) ?? new Map();
}

/**
 * What the piece's `pieceSourceDelegations` member records for
 * `patternIdentity`, for a transition that records the member: empty when
 * the member is absent, names another pattern, or its `delegations` or
 * `edges` are malformed, and without succession rules where those are; in
 * every case read at the piece's history length, with the history's
 * transitions (`pieceSourceTransitions()`).
 */
export function getPieceSourceRecord(
  resultCell: Cell<unknown>,
  patternIdentity: string,
): PieceSourceRecord {
  let position = 0;
  let transitions: SuccessionTransition[] = [];
  try {
    const history = getPieceSourceRevisions(resultCell);
    // One past the history's length, so that a piece with no history yet
    // still records at a position above 0.
    position = history.length + 1;
    transitions = pieceSourceTransitions(history);
  } catch {
    // An invalid history admits no stamp; the transition reports it.
  }
  const raw = pieceSourceDelegationsFor(resultCell, patternIdentity);
  const delegations = pieceSourceDelegationEntries(raw?.delegations);
  const edges = pieceSourceStampedEdges(raw?.edges, position);
  if (delegations === undefined || edges === undefined) {
    return emptyPieceSourceRecord(position, transitions);
  }
  const rules = raw?.successionRules;
  const moves = raw?.successionMoves;
  return {
    delegations,
    edges,
    position,
    ...(transitions.length === 0 ? {} : { transitions }),
    ...(Number.isSafeInteger(rules) && (rules as number) > 0
      ? { successionRules: rules as number }
      : {}),
    ...(Number.isSafeInteger(moves) && (moves as number) >= 0
      ? { successionMoves: moves as number }
      : {}),
  };
}

/**
 * The stamped edges of {@link PieceSourceDelegations}, or `undefined` where
 * they are malformed: anything but an array of entries each naming a module
 * once, with at least one predecessor, each named once, none the module, and
 * each with an `at` and a `terminal` list holding at least one stamp between
 * them, every stamp a whole number below `position` (no edge can have been
 * recorded at one past the history's length or later) and each list
 * strictly ascending.
 */
function pieceSourceStampedEdges(
  value: unknown,
  position: number,
): StampedEdges | undefined {
  if (!Array.isArray(value)) return undefined;
  const edges = new Map<string, Map<string, EdgeStamps>>();
  for (const entry of value as unknown[]) {
    if (
      !isObjectOrArray(entry) || Array.isArray(entry) ||
      typeof entry.identity !== "string" || entry.identity.length === 0 ||
      edges.has(entry.identity) ||
      !Array.isArray(entry.predecessors) || entry.predecessors.length === 0
    ) {
      return undefined;
    }
    const predecessors = new Map<string, EdgeStamps>();
    for (const predecessor of entry.predecessors as unknown[]) {
      if (
        !isObjectOrArray(predecessor) || Array.isArray(predecessor) ||
        typeof predecessor.identity !== "string" ||
        predecessor.identity.length === 0 ||
        predecessor.identity === entry.identity ||
        predecessors.has(predecessor.identity) ||
        !validStamps(predecessor.at, position) ||
        !validStamps(predecessor.terminal, position) ||
        (predecessor.at as unknown[]).length +
              (predecessor.terminal as unknown[]).length === 0
      ) {
        return undefined;
      }
      predecessors.set(predecessor.identity, {
        at: [...predecessor.at as number[]],
        terminal: [...predecessor.terminal as number[]],
      });
    }
    edges.set(entry.identity, predecessors);
  }
  return edges;
}

/**
 * Whether `value` is a list of stamps: whole numbers from 0 to below
 * `position`, strictly ascending.
 */
function validStamps(value: unknown, position: number): boolean {
  return Array.isArray(value) &&
    (value as unknown[]).every((stamp, index, stamps) =>
      Number.isInteger(stamp) && (stamp as number) >= 0 &&
      (stamp as number) < position &&
      (index === 0 || (stamp as number) > (stamps[index - 1] as number))
    );
}

/** `edges` as {@link PieceSourceDelegations.edges}, canonically ordered. */
function pieceSourceStampedEdgeList(
  edges: StampedEdges,
): PieceSourceDelegations["edges"] {
  return [...edges].sort(([a], [b]) => utf8Compare(a, b))
    .map(([identity, predecessors]) => ({
      identity,
      predecessors: [...predecessors].sort(([a], [b]) => utf8Compare(a, b))
        .map(([predecessor, { at, terminal }]) => ({
          identity: predecessor,
          at: [...at].sort((a, b) => a - b),
          terminal: [...terminal].sort((a, b) => a - b),
        })),
    }));
}

/** `entries` as a list of {@link PieceSourceDelegations}, canonically ordered. */
function pieceSourceDelegationList(
  entries: ModuleDelegationMap,
): { identity: string; predecessors: string[] }[] {
  return [...entries].sort(([a], [b]) => utf8Compare(a, b))
    .map(([identity, predecessors]) => ({
      identity,
      predecessors: [...predecessors].sort(utf8Compare),
    }));
}

/** Read the validated, append-only source revisions carried by a piece. */
export function getPieceSourceRevisions(
  resultCell: Cell<unknown>,
): PieceSourceRevision[] {
  const raw = resultCell.getMetaRaw("pieceSourceHistory", {
    meta: ignoreReadForScheduling,
  });
  if (raw === undefined) return [];
  if (!Array.isArray(raw)) {
    throw new Error("piece source history is invalid");
  }
  const revisions: PieceSourceRevision[] = [];
  const revisionIds = new Set<string>();
  for (const value of raw) {
    if (!isObjectOrArray(value)) {
      throw new Error("piece source history is invalid");
    }
    const pattern = asPatternIdentityRef(value.pattern);
    let sourceLink: NormalizedFullLink | undefined;
    if (isSigilLink(value.source)) {
      try {
        sourceLink = parseLink(
          value.source,
          resultCell.getAsNormalizedFullLink(),
        );
      } catch {
        // The validation below reports one stable history error.
      }
    }
    if (
      typeof value.revisionId !== "string" ||
      value.revisionId.length === 0 ||
      revisionIds.has(value.revisionId) ||
      typeof value.timestamp !== "number" ||
      !Number.isFinite(value.timestamp) ||
      value.timestamp < 0 ||
      pattern === undefined ||
      sourceLink === undefined ||
      sourceLink.space !== resultCell.space ||
      sourceLink.id !== toURI(createRef({}, `pattern:${pattern.identity}`)) ||
      (sourceLink.scope ?? "space") !== "space" ||
      sourceLink.path.length !== 0 ||
      !isPieceSourceRevisionOperation(value.operation) ||
      value.origin !== undefined && typeof value.origin !== "string" ||
      value.recordedOrigin !== undefined &&
        (typeof value.recordedOrigin !== "string" ||
          typeof value.origin !== "string") ||
      value.selectedRevisionId !== undefined &&
        (typeof value.selectedRevisionId !== "string" ||
          value.selectedRevisionId.length === 0) ||
      value.releasedAt !== undefined &&
        (typeof value.releasedAt !== "number" ||
          !Number.isFinite(value.releasedAt) || value.releasedAt < 0)
    ) {
      throw new Error("piece source history is invalid");
    }
    const revision: PieceSourceRevision = {
      revisionId: value.revisionId,
      timestamp: value.timestamp,
      pattern,
      source: value.source as SigilLink,
      operation: value.operation,
    };
    if (typeof value.origin === "string") revision.origin = value.origin;
    if (typeof value.recordedOrigin === "string") {
      revision.recordedOrigin = value.recordedOrigin;
    }
    if (typeof value.selectedRevisionId === "string") {
      revision.selectedRevisionId = value.selectedRevisionId;
    }
    if (typeof value.releasedAt === "number") {
      revision.releasedAt = value.releasedAt;
    }
    revisionIds.add(revision.revisionId);
    revisions.push(revision);
  }
  return revisions;
}

/**
 * Whether the piece's recorded source history moved it from `from` to `to`:
 * its latest revision names `to`, and either an earlier revision names `from`
 * or a recorded transition displaced `from`. A transition whose predecessor's
 * source is not retained records no baseline revision for it; it names that
 * predecessor in the `displacedPattern` meta, stamped with the transition's
 * own timestamp, which its revisions carry too. A later transition leaves that
 * record in place, so a record whose timestamp matches a revision still in the
 * history shows `from` was displaced before the latest revision was recorded.
 * A history this runtime cannot read returns `false`.
 *
 * A runtime that cannot load `to` asks this to tell a source it is behind
 * from one that is dead: when the piece moved from `from` to `to`, some
 * runtime loaded `to`, so it is ahead of this one rather than unloadable
 * everywhere. The history cannot tell the two apart for a source that every
 * runtime has since lost, which it reads as ahead too.
 */
export function pieceSourceMovedPast(
  resultCell: Cell<unknown>,
  from: { identity: string; symbol: string },
  to: { identity: string; symbol: string },
): boolean {
  let history: PieceSourceRevision[];
  try {
    history = getPieceSourceRevisions(resultCell);
  } catch {
    return false;
  }
  const latest = history.at(-1);
  if (
    latest === undefined ||
    patternIdentityKey(latest.pattern) !== patternIdentityKey(to)
  ) {
    return false;
  }
  const fromKey = patternIdentityKey(from);
  if (
    history.slice(0, -1).some((revision) =>
      patternIdentityKey(revision.pattern) === fromKey
    )
  ) {
    return true;
  }
  const displaced = resultCell.getMetaRaw("displacedPattern", {
    meta: ignoreReadForScheduling,
  });
  const displacedRef = asPatternIdentityRef(displaced);
  return displacedRef !== undefined &&
    patternIdentityKey(displacedRef) === fromKey &&
    isObjectOrArray(displaced) &&
    history.some((revision) => revision.timestamp === displaced.displacedAt);
}

/**
 * Record what following the active origin just did. Meta writes are
 * transactional, so a transaction is required.
 */
export function setPieceReconciliation(
  resultCell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  reconciliation: PieceReconciliation,
): void {
  resultCell.withTx(tx).setMetaRaw(
    "pieceReconciliation",
    reconciliation as unknown as FabricValue,
    rawMetaWriteAuthorization,
  );
}

/**
 * `recorded`, keeping the confirmation `stored` carries where that confirms
 * the source the piece runs (`running`) at a later release time than
 * `recorded` does, or where `recorded` confirms nothing. Another runtime can
 * confirm the running source at a later release while an attempt is under
 * way, and an attempt that failed, or found nothing to adopt, has learned
 * nothing that moves that time back. An accepted transition clears the record
 * it supersedes, so nothing is carried past one.
 */
export function keepLaterConfirmation(
  stored: PieceReconciliation | undefined,
  recorded: PieceReconciliation,
  running: string | undefined,
): PieceReconciliation {
  const kept = stored?.confirmed;
  if (kept === undefined || kept.identity !== running) return recorded;
  const own = recorded.confirmed;
  return own === undefined ||
      (own.identity === kept.identity && own.releasedAt < kept.releasedAt)
    ? { ...recorded, confirmed: kept }
    : recorded;
}

/** Whether two recorded outcomes say the same thing, ignoring when. */
export function samePieceReconciliation(
  left: PieceReconciliation | undefined,
  right: PieceReconciliation | undefined,
): boolean {
  if (left === undefined || right === undefined) return left === right;
  return left.outcome === right.outcome && left.origin === right.origin &&
    left.reason === right.reason && left.detail === right.detail &&
    left.confirmed?.identity === right.confirmed?.identity &&
    left.confirmed?.releasedAt === right.confirmed?.releasedAt &&
    (left.offered === undefined || right.offered === undefined
      ? left.offered === right.offered
      : patternIdentityKey(left.offered) === patternIdentityKey(right.offered));
}

/**
 * The source state guarded by a lifecycle transition. `sessionPattern` is a
 * KEYLESS piece's session-side pointer (the never-durable contract: the
 * durable meta legitimately holds nothing for one):
 * callers that resolved it through the runner pass it so a builder-run
 * piece still has a source state to transition FROM.
 */
export function getPieceSourceSnapshot(
  resultCell: Cell<unknown>,
  sessionPattern?: { identity: string; symbol: string },
): PieceSourceSnapshot | undefined {
  const pattern = getPatternIdentityRef(resultCell) ?? sessionPattern;
  if (pattern === undefined) return undefined;
  const revisions = getPieceSourceRevisions(resultCell);
  return {
    pattern,
    origin: getPatternSource(resultCell) ?? null,
    revisionId: revisions.at(-1)?.revisionId ?? null,
  };
}

function isPieceSourceRevisionOperation(
  value: unknown,
): value is PieceSourceRevisionOperation {
  return value === "baseline" || value === "create" || value === "edit" ||
    value === "origin-update" || value === "detach" ||
    value === "revert" || value === "follow" || value === "repoint";
}

function sourceRetentionLink(
  runtime: Runtime,
  resultCell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  pattern: { identity: string; symbol: string },
): SigilLink {
  return runtime.getCell(
    resultCell.space,
    `pattern:${pattern.identity}`,
    undefined,
    tx,
  ).getAsLink();
}

function initializePieceSourceHistory(
  runtime: Runtime,
  resultCell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  pattern: { identity: string; symbol: string },
  origin?: string,
): void {
  const candidate = resultCell.withTx(tx);
  const existingPattern = getPatternIdentityRef(candidate);
  const existingHistory = candidate.getMetaRaw("pieceSourceHistory", {
    meta: ignoreReadForScheduling,
  });
  if (existingPattern !== undefined) {
    if (
      patternIdentityKey(existingPattern) !== patternIdentityKey(pattern)
    ) {
      throw new Error("piece already exists with a different pattern");
    }
    if (existingHistory !== undefined) getPieceSourceRevisions(candidate);
    return;
  }
  if (existingHistory !== undefined) {
    getPieceSourceRevisions(candidate);
    throw new Error("piece source history exists without a pattern identity");
  }
  if (origin !== undefined) {
    stampCreatedFromOrigin(resultCell, tx, origin, pattern);
  }
  // The creation revision links the retained source, so it waits for a space
  // that holds it: a cross-space child's closure replicates after its run.
  // The origin is a claim about where the code comes from and stands either
  // way; a piece carrying one and no revision is followed from a baseline the
  // first adoption records.
  if (
    readVerifiedSourceClosure(
      runtime,
      resultCell.space,
      pattern.identity,
      tx,
    ) === undefined
  ) {
    return;
  }
  candidate.setMetaRaw("pieceSourceHistory", [{
    revisionId: crypto.randomUUID(),
    timestamp: Date.now(),
    pattern,
    source: sourceRetentionLink(runtime, resultCell, tx, pattern),
    ...(origin === undefined ? {} : { origin }),
    operation: "create",
  }], rawMetaWriteAuthorization);
}

/** Whether two snapshots name the same source state of a piece. */
export function samePieceSourceSnapshot(
  left: PieceSourceSnapshot,
  right: PieceSourceSnapshot,
): boolean {
  return patternIdentityKey(left.pattern) ===
      patternIdentityKey(right.pattern) &&
    left.origin === right.origin &&
    left.revisionId === right.revisionId;
}

/**
 * The origin as a piece stores it, which a source transition writes: a rooted
 * path becomes the absolute URL it names on the host serving the piece's
 * space, keeping the string as entered as `recordedOrigin`; anything else is
 * stored as it is.
 */
export function normalizePieceSourceOrigin(
  runtime: Runtime,
  resultCell: Cell<unknown>,
  origin: string | null,
): { origin: string | null; recordedOrigin?: string } {
  if (origin === null || !origin.startsWith("/")) return { origin };
  return {
    origin: new URL(origin, runtime.hostForSpace(resultCell.space)).href,
    recordedOrigin: origin,
  };
}

/**
 * What a source transition throws when the piece is no longer on the state
 * the transition was prepared against — checked before the write and again
 * inside the transaction that commits it — and what a setup throws when the
 * piece is no longer on the pattern its `expectedPatternIdentity` names. Both
 * are the same fact to a caller: something else moved the piece's source
 * after this write read it. It is the message of {@link PieceSourceMovedError},
 * the error both throw, which is what a caller tells the refusal by.
 */
export const PIECE_SOURCE_MOVED =
  "piece source changed while the source transition was being prepared";

/**
 * The error a source transition or a setup throws for
 * {@link PIECE_SOURCE_MOVED}, whose message it carries. A caller tells it
 * from every other failure with {@link isPieceSourceMoved}, by what threw it,
 * never by its text: a compiler diagnostic or a schema message can quote the
 * text too.
 */
export class PieceSourceMovedError extends Error {
  /** Constructs the refusal; its message is {@link PIECE_SOURCE_MOVED}. */
  constructor() {
    super(PIECE_SOURCE_MOVED);
    this.name = "PieceSourceMovedError";
  }
}

/**
 * Whether `error`, or an error its `cause` chain holds, is a
 * {@link PieceSourceMovedError}: the transaction it came from was refused
 * because something else moved the piece's source after it read it.
 */
export function isPieceSourceMoved(error: unknown): boolean {
  const seen = new Set<unknown>();
  for (
    let current: unknown = error;
    current instanceof Error && !seen.has(current);
    current = current.cause
  ) {
    if (current instanceof PieceSourceMovedError) return true;
    seen.add(current);
  }
  return false;
}

/**
 * What a source transition throws when the piece's source log already holds
 * the revision id the transition would append, which a caller that chose the
 * id (`PatternUpdateOptions.revisionId`) reads as its own earlier write, or
 * another's, holding that id. That caller learns whether the id is held from
 * the log itself, not from this text, which a diagnostic can quote.
 */
export const PIECE_SOURCE_REVISION_EXISTS =
  "piece source revision ID already exists";

/**
 * The reason a transition marked `requireLaterRelease` is refused: by the time
 * it commits, the source the piece runs is known to have been released at or
 * after the candidate, so the candidate is no longer the later release its
 * review took it for.
 *
 * Exported so that the caller that set the requirement can tell this refusal
 * from any other and review the candidate again.
 */
export const PIECE_RELEASE_OVERTAKEN =
  "the piece's source was confirmed at a later release while the update was " +
  "being prepared";

/**
 * The error a transition marked `requireLaterRelease` throws for
 * {@link PIECE_RELEASE_OVERTAKEN}, whose message it carries. The caller that
 * set the requirement tells it from every other failure with
 * {@link isPieceReleaseOvertaken}, by what threw it, never by its text.
 */
export class PieceReleaseOvertakenError extends Error {
  /** Constructs the refusal; its message is {@link PIECE_RELEASE_OVERTAKEN}. */
  constructor() {
    super(PIECE_RELEASE_OVERTAKEN);
    this.name = "PieceReleaseOvertakenError";
  }
}

/**
 * Whether `error`, or an error its `cause` chain holds, is a
 * {@link PieceReleaseOvertakenError}.
 */
export function isPieceReleaseOvertaken(error: unknown): boolean {
  const seen = new Set<unknown>();
  for (
    let current: unknown = error;
    current instanceof Error && !seen.has(current);
    current = current.cause
  ) {
    if (current instanceof PieceReleaseOvertakenError) return true;
    seen.add(current);
  }
  return false;
}

/**
 * The latest release time known for the source `resultCell` runs, `running`:
 * the latest one recorded by the revisions naming it since the piece last
 * moved to it from another source, or a later one the piece's reconciliation
 * record confirms for it. `undefined` when none says.
 */
export function knownPieceReleasedAt(
  resultCell: Cell<unknown>,
  running: { identity: string; symbol: string },
): number | undefined {
  const history = getPieceSourceRevisions(resultCell);
  let latest: number | undefined;
  for (let index = history.length - 1; index >= 0; index--) {
    const revision = history[index];
    if (patternIdentityKey(revision.pattern) !== patternIdentityKey(running)) {
      break;
    }
    if (revision.releasedAt !== undefined) {
      latest = Math.max(latest ?? revision.releasedAt, revision.releasedAt);
    }
  }
  const confirmed = getPieceReconciliation(resultCell)?.confirmed;
  if (confirmed?.identity === running.identity) {
    latest = Math.max(latest ?? confirmed.releasedAt, confirmed.releasedAt);
  }
  return latest;
}

/**
 * The session-side pattern the prepare/apply moved-guards below check a KEYLESS
 * piece's source state against. A keyless expected pattern is session-side by
 * construction — the durable pointer legitimately holds nothing and a
 * concurrent keyless re-setup moves neither durable meta nor source revisions —
 * so the only supersession signal such a piece has is the runner's LIVE session
 * pointer, and the guards must read exactly that: it is what differs from the
 * expected pattern once a NEWER keyless setup has landed. The durable read wins
 * when present, so a REAL pointer appearing over a keyless piece reads as
 * moved; an EVICTED session pointer reads as moved too — a spurious loud abort,
 * failing safe. A real expected pattern gets no fallback: a cleared or changed
 * durable pointer must read as moved.
 */
function keylessTransitionSessionPattern(
  runtime: Runtime,
  resultCell: Cell<unknown>,
  expectedPattern: { identity: string; symbol: string },
): { identity: string; symbol: string } | undefined {
  return PatternManager.isKeylessPatternIdentity(expectedPattern.identity)
    ? runtime.runner.sessionPatternPointerFor(resultCell)
    : undefined;
}

/**
 * Verify that a source transition can restore the current source. Recovery
 * paths may omit an unavailable legacy baseline and retain the displaced
 * executable identity outside the restorable history instead.
 *
 * This also prepares the synchronous verification
 * {@link applyPieceSourceTransition} makes of the current source closure and
 * of the candidate's. `candidateIdentity` names the candidate when the caller
 * knows it; without it the candidate is unknown here, so the parser that
 * verification may need is loaded.
 */
export async function preparePieceSourceTransitionBaseline(
  runtime: Runtime,
  resultCell: Cell<unknown>,
  expected: PieceSourceSnapshot,
  options: { allowUnavailable?: boolean; candidateIdentity?: string } = {},
): Promise<PieceSourceTransitionBaseline> {
  if (options.candidateIdentity === undefined) {
    await prepareSourceClosureVerification();
  } else {
    await runtime.patternManager.prepareSourceClosureVerification(
      resultCell.space,
      [expected.pattern.identity, options.candidateIdentity],
    );
  }
  const current = getPieceSourceSnapshot(
    resultCell,
    keylessTransitionSessionPattern(runtime, resultCell, expected.pattern),
  );
  if (
    current === undefined ||
    !samePieceSourceSnapshot(current, expected)
  ) {
    throw new PieceSourceMovedError();
  }
  const baseline = {
    kind: "retain" as const,
    revisionId: crypto.randomUUID(),
  };
  // Load and verify the current closure before opening the write transaction.
  // The write transaction verifies it again and keeps those reads in its OCC
  // set; the preparation above covers that second verification.
  const program = await runtime.patternManager
    .getPatternSourceProgramByIdentity(
      expected.pattern.identity,
      resultCell.space,
    );
  if (program !== undefined) return baseline;
  if (options.allowUnavailable) return { kind: "unavailable" };
  throw new Error("the piece's current source is not available");
}

/**
 * Append a source revision and change active origin in the pattern setup
 * transaction. A legacy or externally changed current state first receives a
 * baseline revision so no source or origin is skipped.
 *
 * It also writes the piece's `pieceSourceDelegations` member
 * ({@link PieceSourceDelegations}) for the next pattern. Given
 * `options.sourceUpdate`, the transition is that source update's, and the
 * member records the delegations it grants the next pattern
 * (`PatternManager.stageSourceUpdate()`), composed at preparation with
 * what the member recorded for the current one. Any other transition carries
 * what the member recorded for the current pattern over to the next, keyed
 * by module, so a module the next pattern keeps keeps its grant and a new
 * module gets none. A preparation composed over a member that has moved
 * since is refused as {@link PIECE_SOURCE_MOVED}.
 */
export function applyPieceSourceTransition(
  runtime: Runtime,
  resultCell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  nextPattern: { identity: string; symbol: string },
  transition: PieceSourceTransition,
  options: { sourceUpdate?: PreparedSourceUpdate } = {},
): void {
  const candidate = resultCell.withTx(tx);
  // Same live-session-pointer read as the prepare step above: the guard's
  // whole job is catching what moved BETWEEN prepare and this commit.
  const current = getPieceSourceSnapshot(
    candidate,
    keylessTransitionSessionPattern(
      runtime,
      resultCell,
      transition.expected.pattern,
    ),
  );
  if (
    current === undefined ||
    !samePieceSourceSnapshot(current, transition.expected)
  ) {
    throw new PieceSourceMovedError();
  }
  // Read before anything below writes: the reconciliation record this
  // transition clears may be the only place the latest time is kept.
  const knownReleasedAt = knownPieceReleasedAt(candidate, current.pattern);
  if (
    transition.requireLaterRelease &&
    (transition.releasedAt === undefined || knownReleasedAt === undefined ||
      knownReleasedAt >= transition.releasedAt)
  ) {
    throw new PieceReleaseOvertakenError();
  }
  const history = getPieceSourceRevisions(candidate);
  if (
    history.some((revision) => revision.revisionId === transition.revisionId)
  ) {
    throw new Error(
      `${PIECE_SOURCE_REVISION_EXISTS}: \`${transition.revisionId}\``,
    );
  }

  const verifyRetainedPattern = (
    pattern: { identity: string; symbol: string },
  ): void => {
    if (
      readVerifiedSourceClosure(
        runtime,
        resultCell.space,
        pattern.identity,
        tx,
      ) === undefined
    ) {
      throw new Error(
        `source for pattern ${pattern.identity} is not available`,
      );
    }
  };
  if (transition.baseline.kind === "retain") {
    verifyRetainedPattern(current.pattern);
  }
  if (
    transition.baseline.kind !== "retain" ||
    patternIdentityKey(current.pattern) !== patternIdentityKey(nextPattern)
  ) {
    verifyRetainedPattern(nextPattern);
  }
  if (
    transition.baseline.kind === "unavailable" &&
    // A keyless displaced identity must never land durably: the
    // displaced executable was a session-built value no session can reload,
    // and the history's absent baseline is the honest record of that.
    !PatternManager.isKeylessPatternIdentity(current.pattern.identity)
  ) {
    candidate.setMetaRaw("displacedPattern", {
      identity: current.pattern.identity,
      symbol: current.pattern.symbol,
      displacedAt: transition.timestamp,
    }, rawMetaWriteAuthorization);
  }

  // A transition that leaves the source in place keeps the latest release
  // time known for it, so a confirmation the cleared reconciliation record
  // held still orders the piece's later updates.
  const keepsSource =
    patternIdentityKey(current.pattern) === patternIdentityKey(nextPattern);
  const releasedAt = !keepsSource || knownReleasedAt === undefined
    ? transition.releasedAt
    : Math.max(transition.releasedAt ?? knownReleasedAt, knownReleasedAt);
  const recordedCurrent = history.at(-1);
  const currentOrigin = normalizePieceSourceOrigin(
    runtime,
    resultCell,
    current.origin,
  );
  const nextOrigin = normalizePieceSourceOrigin(
    runtime,
    resultCell,
    transition.origin,
  );
  const needsBaseline = recordedCurrent === undefined ||
    patternIdentityKey(recordedCurrent.pattern) !==
      patternIdentityKey(current.pattern) ||
    (recordedCurrent.origin ?? null) !== currentOrigin.origin;
  // SPEC-PENDING https://github.com/commonfabric/specs/pull/101 The member
  // carries the delegations, so that a runtime starting the piece holds them
  // before the staging on the cache records, which follows this
  // transaction's commit, lands.
  const recorded = getPieceSourceRecord(candidate, current.pattern.identity);
  // Every transition writes the member for the next pattern. A source update
  // composed its record at preparation. Any other carries the edges as they
  // are and closes the next pattern's modules over them, on this trusted
  // path: a module the next pattern keeps or brings back gets what the
  // piece's history granted it, and a new module gets nothing.
  let next: {
    delegations: ModuleDelegationMap;
    edges: StampedEdges;
    rederived?: boolean;
  };
  if (options.sourceUpdate !== undefined) {
    // A backstop: every transition appends a revision, so the snapshot check
    // above refuses one that came between preparing and here. This refuses a
    // member written without a transition.
    if (
      !runtime.patternManager.sourceUpdateComposedWith(
        options.sourceUpdate,
        recorded,
      )
    ) {
      throw new PieceSourceMovedError();
    }
    next = runtime.patternManager.stageSourceUpdate(
      options.sourceUpdate,
      resultCell.space,
      transition.expected.pattern.identity,
      nextPattern.identity,
      tx,
      recorded,
    );
  } else {
    const closure = readVerifiedSourceClosure(
      runtime,
      resultCell.space,
      nextPattern.identity,
      tx,
    );
    next = {
      delegations: closeDelegationsFor(recorded.edges, closure?.keys() ?? []),
      edges: recorded.edges,
    };
  }
  // A source update re-derived the piece's earlier ones under this runtime's
  // rules and table of moves, unless the member said they already had been,
  // and derived its own under them, so it records this runtime's rules and
  // moves, unless a closure it needed was not at hand. Any other transition
  // derives nothing, and carries what the member records.
  const succession = next.rederived === true
    ? {
      successionRules: MODULE_SUCCESSION_RULES,
      successionMoves: MODULE_SUCCESSION_MOVES,
    }
    : {
      ...(recorded.successionRules === undefined
        ? {}
        : { successionRules: recorded.successionRules }),
      ...(recorded.successionMoves === undefined
        ? {}
        : { successionMoves: recorded.successionMoves }),
    };
  candidate.setMetaRaw(
    "pieceSourceDelegations",
    next.delegations.size === 0 && next.edges.size === 0 &&
      Object.keys(succession).length === 0
      ? undefined
      : {
        identity: nextPattern.identity,
        delegations: pieceSourceDelegationList(next.delegations),
        edges: pieceSourceStampedEdgeList(next.edges),
        ...succession,
      },
    rawMetaWriteAuthorization,
  );
  if (needsBaseline && transition.baseline.kind === "retain") {
    history.push({
      revisionId: transition.baseline.revisionId,
      timestamp: transition.timestamp,
      pattern: current.pattern,
      source: sourceRetentionLink(runtime, resultCell, tx, current.pattern),
      ...(currentOrigin.origin === null ? {} : {
        origin: currentOrigin.origin,
        ...(currentOrigin.recordedOrigin === undefined
          ? {}
          : { recordedOrigin: currentOrigin.recordedOrigin }),
      }),
      operation: "baseline",
    });
  }

  history.push({
    revisionId: transition.revisionId,
    timestamp: transition.timestamp,
    pattern: nextPattern,
    source: sourceRetentionLink(runtime, resultCell, tx, nextPattern),
    ...(nextOrigin.origin === null ? {} : {
      origin: nextOrigin.origin,
      ...(nextOrigin.recordedOrigin === undefined
        ? {}
        : { recordedOrigin: nextOrigin.recordedOrigin }),
    }),
    operation: transition.operation,
    ...(transition.selectedRevisionId === undefined
      ? {}
      : { selectedRevisionId: transition.selectedRevisionId }),
    ...(releasedAt === undefined ? {} : { releasedAt }),
  });
  candidate.setMetaRaw(
    "patternSource",
    nextOrigin.origin ?? undefined,
    rawMetaWriteAuthorization,
  );
  candidate.setMetaRaw(
    "pieceSourceHistory",
    history as unknown as FabricValue,
    rawMetaWriteAuthorization,
  );
  // An accepted transition supersedes whatever the last reconciliation
  // concluded: the piece has moved, and the recorded outcome describes a state
  // it has left.
  candidate.setMetaRaw(
    "pieceReconciliation",
    undefined,
    rawMetaWriteAuthorization,
  );
}

/** Read an explicitly supplied repository locator for a piece's source. */
export function getPatternRepository(
  resultCell: Cell<unknown>,
): string | undefined {
  const raw = resultCell.getMetaRaw("patternRepository", {
    meta: ignoreReadForScheduling,
  });
  return typeof raw === "string" ? raw : undefined;
}

/** Stamp an explicitly supplied repository locator with pattern setup. */
export function setPatternRepository(
  resultCell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  repository: string,
): void {
  resultCell.withTx(tx).setMetaRaw(
    "patternRepository",
    repository,
    rawMetaWriteAuthorization,
  );
}

/**
 * A stable string key for a `{ identity, symbol }` pattern ref, for "same
 * pattern between runs" comparisons (name preservation, reuse-running-setup).
 */
export function patternIdentityKey(
  ref: { identity: string; symbol: string },
): string {
  return `${ref.identity}\0${ref.symbol}`;
}
