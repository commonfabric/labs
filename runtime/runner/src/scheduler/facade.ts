import {
  type CellScope,
  identityOfScopeKey,
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
  scopeOfScopeKey,
} from "@commonfabric/memory/v2";
import { type ArmedTurn, armTurn } from "@commonfabric/async/turn";
import { BoundedKeyMap } from "@commonfabric/collections/cache";
import { ensureNotRenderThread } from "@commonfabric/platform/env";
import { getLogger } from "@commonfabric/logger";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectOrArray } from "@commonfabric/js-values/types";

import { getTopFrame } from "../builder/pattern.ts";
import type { Cancel } from "../cancel.ts";
import { waveRunContextOf, waveSettlementOf } from "../executor/wave.ts";
import type { ConsoleEvent } from "../harness/console.ts";
import {
  type NormalizedFullLink,
  toMemorySpaceAddress,
} from "../link-utils.ts";
import { sortAndCompactPaths } from "../reactive-dependencies.ts";
import type {
  ConsoleHandler,
  ErrorHandler,
  ErrorWithContext,
  Runtime,
} from "../runtime.ts";
import { startReadStats } from "../read-stats.ts";
import { getCommitLocalSeq } from "../storage/commit-identity.ts";
import type {
  ChangeGroup,
  IExtendedStorageTransaction,
  IMemorySpaceAddress,
  IStorageSubscription,
  MemorySpace,
  StorageNotification,
} from "../storage/interface.ts";
import {
  hasSessionReportStorageCapability,
  ReplicaLoadFailureError,
} from "../storage/interface.ts";
import {
  endLocalReadValidationStretch,
  recordLocalReadWake,
  requireLocalReadCondition,
  restrictToLocalReads,
  usesLocalReads,
} from "../storage/local-read-policy.ts";
import {
  allowMutableTransactionRead,
  ignoreReadForScheduling,
  isRendererInputTx,
  markReadAsAttemptedWrite,
} from "../storage/reactivity-log.ts";
import type {
  ActionStats,
  NonIdempotentReport,
  NonSettlingDeferredAction,
  SchedulerDiagnosisResult,
  SchedulerGraphSnapshot,
} from "../telemetry.ts";
import type { ViewExecutionNode } from "../view-replication.ts";
import type { ViewProofPass } from "../view-replication-client.ts";
import {
  CONVERGENCE_IDLE_HOLD_MAX_BACKOFF_PASSES,
  INITIAL_RUN_SYNC_HOLD_TIMEOUT_MS,
  MAX_ACTION_STATS,
  MAX_SETTLE_STATS_HISTORY,
} from "./constants.ts";
import {
  applyPullExecuteContinuation,
  type ExecuteContinuationState,
} from "./continuation.ts";
import { CooperativeYield } from "./cooperative-yield.ts";
import {
  collectDirectWritersForLog,
  type DependencyGraphState,
  isLive,
  notifyNodeLivenessChange,
  registerDependentsForWriterSurface,
  setNodeProvisionalDemand,
  updateDependentEdgesForLog,
} from "./dependency-graph.ts";
import type { DependencyUpdateState } from "./dependency-updates.ts";
import {
  type DiagnosisRecord,
  runSchedulerDiagnosis,
  runSchedulerIdempotencyCheck,
  type SchedulerDiagnosisControlState,
  startSchedulerDiagnosis,
} from "./diagnosis.ts";
import {
  getPieceMetadataFromFrame,
  getSchedulerActionId,
  getSchedulerActionTelemetryInfo,
  handleSchedulerError,
  recordTriggerTrace as recordTriggerTraceState,
  type SchedulerActionIdentityState,
} from "./diagnostics.ts";
import {
  collectInvalidUpstreamForLog as collectInvalidUpstreamForLogState,
  collectPendingLoadParkKeys as collectPendingLoadParkKeysState,
  type EventPreflightDependencyState,
  snapshotEventPreflightTraceContext,
} from "./event-preflight-dependencies.ts";
import {
  addSchedulerEventHandler,
  dropQueuedEvent,
  endPatternChangeWaits,
  endPieceStartWaits,
  eventHandlerImplementations,
  EventHandlerRegistry,
  isHeadEventParked as isHeadEventParkedState,
  processPullQueuedEventDuringExecute,
  queueSchedulerEvent,
  type SchedulerEventExecutionState,
  type SchedulerEventQueueState,
  selectEventImplementation,
  wakePieceStartWaits,
} from "./events.ts";
import {
  buildPullInitialSeeds,
  createSettlingTracker,
  markExecuteStart,
  markNonSettlingEpisode,
  pushBoundedHistory,
  recordExecuteEnd,
  type SchedulerSettleLoopState,
  type SchedulerSettleResult,
  type SettlingTracker,
  summarizeNonSettlingWindow,
} from "./execution.ts";
import {
  dirtyFanOutKey,
  fanOutInstances,
  instanceKeyFor,
  keyAtRatchet,
} from "./fan-out.ts";
import { SchedulerGates } from "./gates.ts";
import {
  buildSchedulerGraphSnapshot,
  type SchedulerGraphSnapshotState,
} from "./graph-snapshot.ts";
import {
  markInvalid as markInvalidRecord,
  type MarkInvalidOptions,
  processStorageNotification,
  type StorageNotificationState,
} from "./invalidation.ts";
import { entityKey, entityNameKey } from "./keys.ts";
import { SpeculationLineage } from "./lineage.ts";
import { SchedulerMaterializers } from "./materializers.ts";
import { NodeRegistry, type SchedulerNode } from "./node-record.ts";
import {
  type ClockDocument,
  clockDocumentKey,
  type PieceCurrencySnapshot,
  snapshotPieceCurrency,
} from "./piece-currency.ts";
import {
  resolveRegistrationSurface,
  resubscribePullSchedulerAction,
  type SchedulerResubscribeOptions,
  type SchedulerSubscribeActionState,
  type SchedulerSubscriptionState,
  type SchedulerUnsubscribeActionState,
  subscribePullSchedulerAction,
  unsubscribeSchedulerAction,
} from "./registration.ts";
import { sameReactivityLog } from "./reactivity.ts";
import {
  runSchedulerAction,
  type SchedulerActionRunState,
  type UnproducedRead,
} from "./run.ts";
import {
  captureEchoRun,
  computeEchoSteps,
  type EchoBreakerEvent,
  type EchoBreakerStats,
  type EchoRun,
  RemoteEchoBreaker,
} from "./echo-breaker.ts";
import {
  readsOverlapWrites,
  SchedulerWriteIndex,
} from "./scheduling-writes.ts";
import {
  collectPullIterationSeeds as collectPullIterationSeedsState,
  runPullSchedulerSettleLoop,
} from "./settle.ts";
import {
  type ActionTimingState,
  getActionStats as getActionStatsFromState,
} from "./timing.ts";
import {
  SchedulerTriggerIndex,
  SchedulerTriggerSubscriptions,
  type TriggerSubscriptionState,
} from "./trigger-index.ts";
import type {
  Action,
  ActionRunTraceEntry,
  EventHandler,
  EventPreflightTraceContext,
  LoadingReadWithdrawal,
  QueuedEvent,
  ReactivityLog,
  SchedulerObservationIdentity,
  SchedulerSizes,
  ServedEventDispatch,
  ServedEventFailureOutcome,
  SettleStats,
  SettleStatsHistoryEntry,
  SpaceScopeAndURI,
  TelemetryAnnotations,
  TriggerTraceEntry,
} from "./types.ts";
import {
  CELL_GROUP_PREFIX,
  type DeliverFn,
  holdShapedCell,
  holdShapedEvent,
  shaperInstanceGroupKey,
  shouldShapeDelivery,
  WakeShaper,
} from "./wake-shaping.ts";
import {
  assessPullWork,
  type DirtyPullRunnableState,
  type DirtyPullRunnableStateWithDebounce,
  hasIdleBlockingDeferredPullWork as hasIdleBlockingDeferredPullWorkState,
  hasRunnablePullWork as hasRunnablePullWorkState,
  type PendingPullRunnableState,
  type PullSchedulingState,
} from "./work-oracle.ts";
ensureNotRenderThread();

const logger = getLogger("scheduler", {
  enabled: true,
  level: "warn",
});

type FilterStatsState = { filtered: number; executed: number };

/** What the scheduler's quiescence barrier waits on before checking again. */
type QuiescenceBlocker =
  /** Work whose settling is observed through `settled`. */
  | { readonly kind: "settle"; readonly settled: () => Promise<unknown> }
  /** Work that only the execute loop's drain of `#idlePromises` releases. */
  | { readonly kind: "drain" }
  /** Runnable pull work, which needs an execution pass queued to drain it. */
  | { readonly kind: "pull" };

type SchedulerRegistrationInput = ReactivityLog;
type SchedulerRegisterOptions = {
  /** Request initial currency from the server plan for this bound source. */
  adoptViewIdentity?: string;

  /** Skips provisional parent demand; requires declared outputs and a computation. */
  deferUntilDemand?: boolean;

  isEffect?: boolean;
  debounce?: number;
  noDebounce?: boolean;
  throttle?: number;
  changeGroup?: ChangeGroup;
  // Hold the action's initial run until its space finishes syncing (bounded by
  // timeoutMs), so a resumed re-derivation reads confirmed-loaded inputs
  // instead of racing the data. See runner.ts.
  awaitSyncBeforeInitialRun?: { space: MemorySpace; timeoutMs?: number };
  // Tag the action with its owning pattern instance without rehydrating from
  // storage. Pattern readers then always carry a pieceId, used to group shaped
  // cell-flip wakes by instance and to distinguish pattern readers from
  // internal machinery (plan B).
  observationIdentity?: SchedulerObservationIdentity & {
    space?: MemorySpace;
  };
};

function isReactivityLog(value: unknown): value is ReactivityLog {
  const candidate = value as Partial<ReactivityLog> | null;
  return isObjectOrArray(candidate) &&
    Array.isArray(candidate.reads) &&
    Array.isArray(candidate.shallowReads) &&
    Array.isArray(candidate.writes);
}

/** Whether `error` reports a load its principal is not authorized to read. */
function isAuthorizationLoadFailure(error: unknown): boolean {
  return error instanceof ReplicaLoadFailureError &&
    error.failure.failureClass === "authorization";
}

/** The key of one document in `Scheduler`'s produced-watchers: its space and
 * id, which hold no NUL. */
const producedWatchKey = (space: string, id: string): string =>
  `${space}\0${id}`;

/**
 * Like `isAuthorizationLoadFailure()`, except that the failure also carries
 * durable evidence of the refusal (`permanentEvidence`), as one naming the
 * access list's revision does, rather than being one a remounted session may
 * not repeat.
 */
function isLastingAuthorizationLoadFailure(error: unknown): boolean {
  return isAuthorizationLoadFailure(error) &&
    (error as ReplicaLoadFailureError).failure.permanentEvidence === true;
}

function normalizeRegistrationArgs(
  dependenciesOrOptions?: SchedulerRegistrationInput | SchedulerRegisterOptions,
  options: SchedulerRegisterOptions = {},
): {
  dependencies?: SchedulerRegistrationInput;
  options: SchedulerRegisterOptions;
} {
  if (
    dependenciesOrOptions === undefined ||
    !isReactivityLog(dependenciesOrOptions)
  ) {
    return {
      options: dependenciesOrOptions ?? options,
    };
  }

  return {
    dependencies: dependenciesOrOptions,
    options,
  };
}

// Re-export types that tests expect from scheduler
export type { ErrorWithContext };
export type {
  Action,
  ActionRunTraceAddress,
  ActionRunTraceEntry,
  AnnotatedAction,
  AnnotatedEventHandler,
  EventHandler,
  ReactivityLog,
  SettleIterationStats,
  SettleStats,
  SettleStatsHistoryEntry,
  SpaceScopeAndURI,
  SpaceScopeURIAndType,
  TelemetryAnnotations,
  TriggerTraceActionRecord,
  TriggerTraceEntry,
  TriggerTraceValueKind,
  TriggerTraceValueSummary,
} from "./types.ts";
export { txToReactivityLog } from "./reactivity.ts";

export {
  allowMutableTransactionRead,
  ignoreReadForScheduling,
  markReadAsAttemptedWrite,
};

export class Scheduler {
  readonly #eventQueue: QueuedEvent[] = [];
  #eventHandlers = new EventHandlerRegistry();
  readonly #lineage = new SpeculationLineage({
    dropQueuedEvent: (event, reason, quiet) =>
      this.#dropEvent(event, reason, { quiet }),
    queueExecution: () => this.queueExecution(),
    onError: (error) => logger.error("lineage", () => [error]),
  });

  readonly #pending = new Set<Action>();
  #dependencies = new WeakMap<Action, ReactivityLog>();
  #viewConsumers = new Map<MemorySpace, Set<string>>();

  /** Each space's active view nodes by node id, as of a registry membership. */
  #viewNodeIndex:
    | {
      membership: number;
      bySpace: Map<MemorySpace, Map<string, SchedulerNode>>;
    }
    | undefined;

  #viewOutcomes = new WeakMap<
    Action,
    Map<string, {
      log?: ReactivityLog;
      settled: boolean;
      confirmed: boolean;
      registration: object;
      error?: ViewExecutionNode["error"];
    }>
  >();
  #viewRunning = new WeakSet<Action>();
  #viewHandlerLogs = new WeakMap<EventHandler, Map<string, ReactivityLog>>();
  readonly #cancels = new WeakMap<Action, Cancel>();

  /**
   * The trigger index, handed a thunk rather than a captured value: keys must
   * always resolve against the runtime's _current_ authenticated session (one
   * source of truth), and a field initializer runs before constructor parameter
   * properties assign.
   */
  #triggerIndex = new SchedulerTriggerIndex(
    () => this.runtime.scopeKeyIdentity,
  );

  #actionChangeGroups = new WeakMap<Action, ChangeGroup>();
  readonly #retries = new WeakMap<Action, number>();
  #offBudgetRetries = new WeakMap<Action, number>();

  // Effect/computation tracking for pull-based scheduling
  readonly #nodes = new NodeRegistry();
  #dependents = new WeakMap<Action, Set<Action>>();
  #reverseDependencies = new WeakMap<Action, Set<Action>>();
  #passCounter = 0;
  #activePassId: number | undefined;
  #provisionalDemandThisPass = new Set<SchedulerNode>();

  /**
   * Debugger breakpoints: action ids that should trigger `debugger` before
   * execution.
   */
  #breakpoints = new Set<string>();

  /**
   * Compute-time stats for auto-debounce and diagnostics, keyed by action id
   * (source location) to persist stats across action recreation.
   */
  readonly #actionStats = new BoundedKeyMap<string, ActionStats>(
    MAX_ACTION_STATS,
  );

  #collectReadStats = false;
  #readAttemptAccountingEnabled = false;

  #actionTimingState: ActionTimingState = {
    actionStats: this.#actionStats,
    getActionId: (action) => this.#getActionId(action),
  };
  #actionIdentityState: SchedulerActionIdentityState = {
    anonymousActionIds: new WeakMap<Action | EventHandler, string>(),
    anonymousActionCounter: 0,
  };
  #eventPreflightTraceContext?: EventPreflightTraceContext;

  #rerunAfterCurrentExecute = false;

  /** The non-settling heuristic, which detects when the system is churning. */
  #settlingTracker: SettlingTracker = createSettlingTracker();

  #autoTriggerDiagnosis = false;

  /**
   * Whether idempotency diagnosis, which captures read/write values per action
   * run, is enabled.
   */
  #diagnosisEnabled = false;

  #diagnosisTimeout: ReturnType<typeof setTimeout> | null = null;
  #diagnosisStartTime = 0;
  #diagnosisBusyTime = 0;
  #diagnosisResolve:
    | ((result: SchedulerDiagnosisResult) => void)
    | null = null;
  #diagnosisHistory = new Map<string, DiagnosisRecord[]>();
  #diagnosisNonIdempotent: NonIdempotentReport[] = [];

  /**
   * Whether inline idempotency check mode is on: when it is, every computation
   * re-run in `run()` is followed by a second synchronous run for comparison.
   */
  #idempotencyCheckMode = false;

  #idempotencyViolations: NonIdempotentReport[] = [];

  /** Causal edges between actions, tracked for cycle detection. */
  #causalEdges: {
    writer: string;
    cell: string;
    triggered: string;
    timestamp: number;
  }[] = [];

  #changeGroupToActionId = new Map<ChangeGroup, string>();
  #diagnosisControlState!: SchedulerDiagnosisControlState;

  // Debounce infrastructure for throttling slow actions
  #queuedPass: ArmedTurn | null = null;
  #eventQueueState!: SchedulerEventQueueState;
  #eventExecutionState!: SchedulerEventExecutionState;
  readonly #gates = new SchedulerGates({
    nodes: this.#nodes,
    actionStats: this.#actionStats,
    getActionId: (action) => this.#getActionId(action),
    isDisposed: () => this.#disposed,
    queueExecution: () => this.queueExecution(),
  });
  #writeIndex!: SchedulerWriteIndex;

  /**
   * The documents a clock writes, as `noteClockDocument()` was told of
   * them.
   */
  readonly #clockDocuments = new Map<string, ClockDocument>();

  /**
   * The read each served run is withdrawn for and waiting on, by the
   * action and then by the instance key of the run (`unproducedReads()`).
   */
  readonly #unproducedReads = new Map<Action, Map<ScopeKey, UnproducedRead>>();
  #unproducedReadsGeneration = 0;

  readonly #materializers = new SchedulerMaterializers(
    this.#nodes.effects,
    () => this.runtime.scopeKeyIdentity,
  );
  #eventPreflightDependencyState!: EventPreflightDependencyState;

  /** Filter stats, for diagnostics. */
  #filterStats: FilterStatsState = { filtered: 0, executed: 0 };

  /**
   * Whether to collect settle stats for performance analysis (opt-in via
   * `enableSettleStats()`).
   */
  #collectSettleStats = false;

  #lastSettleStats: SettleStats | null = null;
  #settleStatsHistory: SettleStatsHistoryEntry[] = [];
  #collectActionRunTrace = false;
  #actionRunTrace: ActionRunTraceEntry[] = [];
  #collectTriggerTrace = false;
  #triggerTrace: TriggerTraceEntry[] = [];
  #eventPreflightTelemetryEnabled = false;
  #eventPassDemandRefresh?: (demand: Set<Action>) => void;
  #storageNotificationState!: StorageNotificationState;

  /**
   * The action currently executing, tracked for parent-child ordering: when a
   * child action is created during the parent's execution, the parent must run
   * first.
   */
  #executingAction: Action | null = null;

  /** Called with each action {@link unsubscribe} is given. */
  #unsubscribeObservers = new Set<(action: Action) => void>();

  /**
   * Bounds the remote-echo write loop
   * (docs/plans/scheduler-remote-echo-breaker.md). Fed a committed reactive
   * run's echo steps on success, it backs an action off through the gate once
   * its re-runs sustain against a remote writer, and reports each trip and
   * clear to the memory server holding the document's space.
   */
  readonly #echoBreaker = new RemoteEchoBreaker({
    onEvent: (event) => this.#reportEchoBreakerEvent(event),
  });

  #currentActionId?: string;
  #dependencyGraphState!: DependencyGraphState;
  #dependencyUpdateState!: DependencyUpdateState;
  #triggerSubscriptionState!: TriggerSubscriptionState;
  #pendingPullRunnableState!: PendingPullRunnableState;
  #dirtyPullRunnableState!: DirtyPullRunnableState;
  #dirtyPullRunnableStateWithDebounce!: DirtyPullRunnableStateWithDebounce;
  #pullSchedulingState!: PullSchedulingState;
  #subscriptionState!: SchedulerSubscriptionState;
  #subscribeActionState!: SchedulerSubscribeActionState;
  #unsubscribeState!: SchedulerUnsubscribeActionState;

  /** The storage subscriber registered in the constructor, kept so `dispose`
   * can hand it back. */
  readonly #storageSubscription: IStorageSubscription;

  #idlePromises: (() => void)[] = [];
  #backgroundTasks = new Set<Promise<unknown>>();

  /** Loading event-queue heads waiting for a piece that could not be started
   * yet (`queueSchedulerEvent()`). */
  #pieceStartWaits = new Set<QueuedEvent>();

  /** Set once `endPieceStartWaits()` has run; no new wait begins after it. */
  #pieceStartWaitsEnded = false;

  /** The heads held for their piece's pattern change. */
  readonly #patternChangeWaits = new Set<QueuedEvent>();

  /** Set once `endPatternChangeWaits()` has run; no head is held after it. */
  #patternChangeWaitsEnded = false;

  /**
   * The single wake-shaping choke point: holds renderer-originated input events
   * out of the event queue and shapable cell-flip wakes out of the
   * reactive-notification path, coarsening the cadence a pattern can observe.
   * Fed via `queueEvent()`'s shaping interception and
   * `holdShapedCellNotification()` from the `invalidation.ts` routing of
   * renderer `$value` writes and server pushes. See
   * `docs/specs/sandboxing/TIMING_SIDE_CHANNELS.md`.
   */
  #wakeShaper = new WakeShaper();

  /**
   * Head event parked on in-flight document loads, keyed by event id. The
   * park ends once every load it waits on has settled: with no failure among
   * them — or none but `authorization`-class failures, for a client event or
   * (lasting ones) for one its own run's loading reads parked — execution is
   * re-queued, and
   * otherwise `#failHeadEventLoadPark()` drops a client event and defers a
   * served one.
   */
  #headEventLoadPark: {
    eventId: string;
    keys: readonly string[];
    generations: ReadonlyMap<string, number>;

    /** Present when the event's own run was withdrawn into this park. */
    withdrawal?: LoadingReadWithdrawal;
  } | null = null;

  /**
   * Keys whose loads already settled while this event was head. Preflight
   * itself kicks fire-and-forget pulls (`populateDependencies()` cold reads),
   * so an address can be freshly in flight on every pass; without this memo the
   * park re-arms per pass and the event never dispatches. Once a key settled
   * for this event its replica is warm — a refresh is an ordinary concurrent
   * update, not a provisional snapshot.
   */
  #headEventLoadParkHistory: {
    eventId: string;
    generations: Map<string, number>;
  } | null = null;

  /**
   * Generations already pending before the current event preflight. Used to
   * distinguish a genuine concurrent refresh from a load kicked by preflight
   * itself (the latter must not re-arm the same event forever).
   */
  #preflightPendingLoadGenerations = new Map<string, number>();

  readonly #errorHandlers = new Set<ErrorHandler>();
  #consoleHandler: ConsoleHandler;
  #running: Promise<unknown> | undefined = undefined;
  #scheduled = false;
  #disposed = false;

  /**
   * Whether the latest pass ended on a head parked on its loads, deferring its
   * settle to the pass the park's end queues (`#endHeadEventLoadPark`). While
   * it holds, the continuation queues no pass for the deferred derivations.
   */
  #settleDeferredForLoadPark = false;

  /**
   * How many event handlers the event phases have started. A phase that
   * moves past its head without starting one dropped or deferred it.
   */
  #eventHandlerRuns = 0;

  #actionRunState!: SchedulerActionRunState;
  #graphSnapshotState!: SchedulerGraphSnapshotState;
  #settleLoopState!: SchedulerSettleLoopState;
  #executeContinuationState!: ExecuteContinuationState;

  /**
   * The serving posture's cooperative macrotask yield (`cooperative-yield.ts`):
   * constructed _only_ for a serving runtime, so the OFF arm and flag-ON
   * clients keep their settle loops' exact microtask shape.
   */
  readonly #cooperativeYield: CooperativeYield | undefined;

  //
  // Public API
  //

  constructor(
    readonly runtime: Runtime,
    consoleHandler?: ConsoleHandler,
    errorHandlers?: ErrorHandler[],
  ) {
    if (runtime.servingPosture) this.#cooperativeYield = new CooperativeYield();
    this.#initializeSchedulerState();

    this.#consoleHandler = consoleHandler ||
      function (data) {
        // Default console handler returns arguments unaffected.
        return data.args;
      };

    if (errorHandlers) {
      errorHandlers.forEach((handler) => this.#errorHandlers.add(handler));
    }

    // Subscribe to storage notifications. The subscriber is retained because
    // `subscribe` returns nothing — the argument is the only handle disposal
    // will ever have to hand back, and one built inline is unreachable.
    this.#storageSubscription = this.#createStorageSubscription();
    this.runtime.storageManager.subscribe(this.#storageSubscription);

    // Set up harness event listeners
    this.runtime.harness.addEventListener("console", (e: Event) => {
      // Called synchronously when `console` methods are
      // called within the runtime.
      const { method, args } = e as ConsoleEvent;
      const metadata = getPieceMetadataFromFrame();
      const result = this.#consoleHandler({ metadata, method, args });
      const output = Array.isArray(result) ? { method, args: result } : result;
      const target = output.target ?? console;
      target[output.method].apply(target, output.args);
    });
  }

  /**
   * The scheduler's tables, states, and collaborators, its wake timer and
   * flags, and the steps of a pass, which the scheduler suites drive
   * directly.
   */
  get accessForTestingOnly(): {
    readonly actionStats: BoundedKeyMap<string, ActionStats>;
    readonly dependencyUpdateState: DependencyUpdateState;
    readonly echoBreaker: RemoteEchoBreaker;
    readonly eventExecutionState: SchedulerEventExecutionState;
    readonly eventQueue: QueuedEvent[];
    readonly eventQueueState: SchedulerEventQueueState;
    readonly gates: SchedulerGates;
    readonly nodes: NodeRegistry;
    readonly pending: Set<Action>;
    queuedPass: ArmedTurn | null;
    scheduled: boolean;
    readonly settlingTracker: SettlingTracker;
    clearBackoffForCleanNodes(): void;
    execute(): Promise<void>;
    getActionId(action: Action | EventHandler): string;
    isDemandedPullComputation(action: Action): boolean;
    markAndScheduleInvalidAction(
      action: Action,
      cause?: IMemorySpaceAddress,
    ): void;
    maybeAutoDebounce(action: Action): void;
    recordBudgetBackoffTelemetry(settleResult: SchedulerSettleResult): void;
    recordExecuteEndTelemetry(): void;
    updateDependents(action: Action, log: ReactivityLog): void;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      actionStats: this.#actionStats,
      get dependencyUpdateState() {
        return outerThis.#dependencyUpdateState;
      },
      echoBreaker: this.#echoBreaker,
      get eventExecutionState() {
        return outerThis.#eventExecutionState;
      },
      eventQueue: this.#eventQueue,
      get eventQueueState() {
        return outerThis.#eventQueueState;
      },
      gates: this.#gates,
      nodes: this.#nodes,
      pending: this.#pending,
      get queuedPass() {
        return outerThis.#queuedPass;
      },
      set queuedPass(value) {
        outerThis.#queuedPass = value;
      },
      get scheduled() {
        return outerThis.#scheduled;
      },
      set scheduled(value) {
        outerThis.#scheduled = value;
      },
      get settlingTracker() {
        return outerThis.#settlingTracker;
      },
      clearBackoffForCleanNodes: () => this.#clearBackoffForCleanNodes(),
      execute: () => this.#execute(),
      getActionId: (action) => this.#getActionId(action),
      isDemandedPullComputation: (action) =>
        this.#isDemandedPullComputation(action),
      markAndScheduleInvalidAction: (action, cause) =>
        this.#markAndScheduleInvalidAction(action, cause),
      maybeAutoDebounce: (action) => this.#maybeAutoDebounce(action),
      recordBudgetBackoffTelemetry: (settleResult) =>
        this.#recordBudgetBackoffTelemetry(settleResult),
      recordExecuteEndTelemetry: () => this.#recordExecuteEndTelemetry(),
      updateDependents: (action, log) => this.#updateDependents(action, log),
    };
  }

  /** The speculation lineage this scheduler records queued events into. */
  get lineage(): SpeculationLineage {
    return this.#lineage;
  }

  /** Id of the action executing right now, if one is. */
  get currentActionId(): string | undefined {
    return this.#currentActionId;
  }

  /**
   * The action executing right now, if one is. Code running inside an action
   * that learns of a change from somewhere the action's reads cannot see hands
   * this to {@link invalidateAction} to run the action again.
   */
  get executingAction(): Action | null {
    return this.#executingAction;
  }

  /**
   * Per-runtime enter, leave, and re-arm tallies of demand roots. The space
   * server reads the enter and leave delta per pass and folds it into its
   * space-lived `stats.demand` accumulators; these reset with the runtime on
   * a reactivation, so they are a per-tenure source, not the total.
   */
  get demandRootCounters(): {
    enters: number;
    leaves: number;
    notCurrentRearms: number;
  } {
    return this.#demandRootCounters;
  }

  /**
   * Size of the standing demanded-writer root set; empty off the serving
   * posture.
   */
  get demandedWriterCount(): number {
    return this.#nodes.demandedWriters.size;
  }

  /** Size of the demanded entity refcount map. */
  get demandedEntityCount(): number {
    return this.#demandedEntityRefs.size;
  }

  /** The serving posture's cooperative yielder, if this scheduler has one. */
  get servingYield(): CooperativeYield | undefined {
    return this.#cooperativeYield;
  }

  get runningPromise(): Promise<unknown> | undefined {
    return this.#running;
  }

  set runningPromise(promise: Promise<unknown> | undefined) {
    if (this.#running !== undefined) {
      throw new Error(
        "Cannot set running while another promise is in progress",
      );
    }
    if (promise !== undefined) {
      this.#running = promise.finally(() => {
        this.#running = undefined;
      });
    }
  }

  /**
   * Temporarily set the executing action so that any child actions created
   * during `fn` are registered as children of `action`. Restores the previous
   * executing action afterwards (stack-like nesting).
   */
  withExecutingAction<T>(action: Action, fn: () => T): T {
    const prev = this.#executingAction;
    this.#executingAction = action;
    try {
      return fn();
    } finally {
      this.#executingAction = prev;
    }
  }

  /**
   * Subscribes an action to run when its dependencies change.
   *
   * Computations run when demanded. A live parent provisionally demands a new
   * child unless `deferUntilDemand` is set with a declared write surface.
   * A matching settled view basis establishes initial currency and wake
   * dependencies without running the computation.
   * Effects and idempotency diagnostics retain their execution policy. After
   * running, the scheduler re-subscribes using the recorded reactivity log.
   *
   * @param action The action to subscribe
   * @param dependencies Optional callback or immediate ReactivityLog for
   *   backwards compatibility
   * @param options Configuration options for the subscription
   * @returns A cancel function to unsubscribe
   */
  register(
    action: Action,
    dependenciesOrOptions?:
      | SchedulerRegistrationInput
      | SchedulerRegisterOptions,
    maybeOptions: SchedulerRegisterOptions = {},
  ): Cancel {
    const { dependencies, options } = normalizeRegistrationArgs(
      dependenciesOrOptions,
      maybeOptions,
    );
    if (options.deferUntilDemand) {
      if (options.isEffect || this.#nodes.isKnownEffect(action)) {
        throw new Error("`deferUntilDemand` requires a computation");
      }
      if (resolveRegistrationSurface(action, dependencies).length === 0) {
        throw new Error("`deferUntilDemand` requires a declared write surface");
      }
    }
    // Tag the action with its owning pattern instance so pattern readers
    // always carry a pieceId (used to group shaped cell-flip wakes by
    // instance and to distinguish pattern readers from internal machinery —
    // plan B).
    if (options.observationIdentity) {
      this.#setActionObservationIdentity(action, options.observationIdentity);
    }
    const initialDependencies = options.adoptViewIdentity === undefined ||
        options.isEffect === true || this.#nodes.get(action) !== undefined
      ? undefined
      : this.#initialViewDependencies(action, options.adoptViewIdentity);
    const subscribeOptions = {
      initialViewState: initialDependencies === undefined ? undefined : {
        dependencies: initialDependencies,
        identity: options.adoptViewIdentity!,
      },
      deferUntilDemand: options.deferUntilDemand,
      isEffect: options.isEffect,
      debounce: options.debounce,
      noDebounce: options.noDebounce,
      throttle: options.throttle,
      changeGroup: options.changeGroup,
    };
    this.#updateMaterializerRegistration(action);
    const cancel = subscribePullSchedulerAction(
      this.#subscribeActionState,
      action,
      dependencies,
      subscribeOptions,
    );
    if (options.awaitSyncBeforeInitialRun) {
      this.#holdInitialRunUntilSynced(
        action,
        options.awaitSyncBeforeInitialRun,
      );
    }
    return cancel;
  }

  /**
   * Holds a resumed action's initial run until its space finishes syncing. The
   * hold is a bounded time gate (worst case the timeout releases it); the sync
   * completing releases it early. The awaiting task joins `#backgroundTasks` so
   * `idle()` waits for the release decision.
   */
  #holdInitialRunUntilSynced(
    action: Action,
    options: { space: MemorySpace; timeoutMs?: number },
  ): void {
    const timeoutMs = Math.max(
      0,
      options.timeoutMs ?? INITIAL_RUN_SYNC_HOLD_TIMEOUT_MS,
    );
    this.#gates.holdInitialRun(action, performance.now() + timeoutMs);
    const task = (async () => {
      const provider = this.runtime.storageManager.open(options.space);
      const synced = provider?.synced?.bind(provider);
      if (!synced) return;
      let timeoutId: ReturnType<typeof setTimeout> | undefined;
      const timeout = new Promise<void>((resolve) => {
        timeoutId = setTimeout(resolve, timeoutMs);
      });
      const syncedPromise = synced();
      // If the timeout wins the race the sync promise is left pending; swallow
      // a later rejection so it doesn't surface as unhandled.
      syncedPromise.catch(() => {});
      try {
        await Promise.race([syncedPromise, timeout]);
      } finally {
        if (timeoutId !== undefined) clearTimeout(timeoutId);
      }
    })().catch((error) => {
      logger.warn("scheduler-initial-sync-hold", () => [
        "Failed to await sync before initial run; releasing the hold",
        this.#getActionId(action),
        error,
      ]);
    }).finally(() => {
      // Release even on error/timeout: the gate exists to sequence the common
      // case, not to block the action forever behind a stuck sync.
      if (this.#nodes.get(action)) {
        this.#gates.releaseInitialRunHold(action);
      }
    });
    this.trackBackgroundTask(task);
  }

  /**
   * @deprecated Use register(). Kept while runner internals and tests still
   * exercise the v1 scheduler surface.
   */
  subscribe(
    action: Action,
    dependenciesOrOptions?:
      | SchedulerRegistrationInput
      | SchedulerRegisterOptions,
    maybeOptions: SchedulerRegisterOptions = {},
  ): Cancel {
    return this.register(action, dependenciesOrOptions, maybeOptions);
  }

  /**
   * Re-subscribes an action after it has already run, using the reactivity log
   * from the completed run. This sets up triggers for future changes without
   * scheduling the action to run immediately.
   *
   * Use this method when:
   * - An action has just completed running and you have its reactivity log
   * - You want to register triggers for future changes
   *
   * @param action The action to re-subscribe
   * @param log The reactivity log from the action's previous run
   * @param options Optional configuration (e.g., isEffect to mark as side-effectful)
   */
  resubscribe(
    action: Action,
    log: ReactivityLog,
    options: SchedulerResubscribeOptions = {},
  ): void {
    this.#resubscribe(action, log, options);
  }

  /** Like {@link resubscribe}, except that it returns the action's node. */
  #resubscribe(
    action: Action,
    log: ReactivityLog,
    options: SchedulerResubscribeOptions = {},
  ): SchedulerNode {
    const record = this.#nodes.get(action);
    const wasLiveBeforeRootRegistration = record !== undefined &&
      isLive(this.#dependencyGraphState, record);
    this.#updateMaterializerRegistration(action);
    return resubscribePullSchedulerAction(
      this.#subscribeActionState,
      action,
      log,
      options,
      { wasLiveBeforeRootRegistration },
    );
  }

  #setActionObservationIdentity(
    action: Action,
    identity: SchedulerObservationIdentity & { space?: MemorySpace },
  ): void {
    (action as Partial<TelemetryAnnotations>).schedulerObservationIdentity = {
      ownerSpace: identity.ownerSpace ?? identity.space,
      pieceId: identity.pieceId,
      ...(identity.branch !== undefined ? { branch: identity.branch } : {}),
      ...(identity.processGeneration !== undefined
        ? { processGeneration: identity.processGeneration }
        : {}),
      ...(identity.pieceRootId !== undefined
        ? { pieceRootId: identity.pieceRootId }
        : {}),
      // Phase 7: the ancestor chain the run supply resolves a nested
      // piece's demanded instances through (scheduler/types.ts).
      ...(identity.demandRootIds !== undefined
        ? { demandRootIds: identity.demandRootIds }
        : {}),
    };
    // The registry files a node under its demand roots when it joins the
    // active set, so an identity set on a node that is already active has to
    // be told to it. This is the only place an identity is set.
    this.#nodes.noteObservationIdentity(action);
  }

  unsubscribe(
    action: Action,
    options: { preserveChangeGroup?: boolean } = {},
  ): void {
    unsubscribeSchedulerAction(this.#unsubscribeState, action, options);
    this.#materializers.clearAction(action);
    if (this.#unproducedReads.delete(action)) {
      this.#unproducedReadsGeneration += 1;
    }
    // The node record outlives the registration, so its echo gate would
    // otherwise defer a later registration of the same action.
    this.#echoBreaker.forget(this.#getActionId(action), performance.now());
    this.#gates.clearEchoBackoff(action);
    for (const observer of [...this.#unsubscribeObservers]) observer(action);
  }

  /** Whether a registered action's last run read the document `entity` names. */
  readsEntity(entity: SpaceScopeAndURI): boolean {
    return this.#triggerIndex.triggers.has(entity) ||
      this.#triggerIndex.nonRecursiveTriggers.has(entity);
  }

  /**
   * Calls `observer` with each action this scheduler unsubscribes, so that
   * something holding an action for a later purpose can let it go. Returns a
   * cancel that stops the calls.
   */
  observeUnsubscribe(observer: (action: Action) => void): Cancel {
    this.#unsubscribeObservers.add(observer);
    return () => this.#unsubscribeObservers.delete(observer);
  }

  async run(action: Action): Promise<any> {
    return await runSchedulerAction(this.#actionRunState, action);
  }

  /**
   * Count `work` as outstanding scheduler work until it settles: `idle()` waits
   * for it and then re-checks every quiescence condition from scratch, so work
   * that schedules actions, and the commits it issues, are covered as well.
   *
   * This is for work the runtime has already undertaken and whose result the
   * reactive graph is waiting on — a system pattern being fetched so the
   * surface a builtin has already emitted into the view can be filled in, a
   * piece being started so a queued event can be delivered. While such work is
   * in flight the graph is quiet because it is waiting, not because it is
   * finished, and a caller that reads quiet as finished reads it wrongly.
   *
   * It is not for work whose result the graph does not depend on. An LLM call
   * or an outbound fetch a pattern kicked off leaves the view interactive while
   * it runs, and holding `idle()` open for it would put every caller behind the
   * network; `Runtime.trackAsyncWork` and `Runtime.settled()` are that barrier.
   *
   * A rejection ends the work as surely as a result does, so it releases the
   * barrier rather than propagating. Observing it is what makes it this
   * method's to report: attaching a handler is the only way to learn that the
   * work settled, and it is also what stops the runtime from reporting the
   * rejection as unhandled, so the warning below is the account of a failure
   * that would otherwise vanish. The entry is dropped once the work settles, so
   * nothing accumulates.
   */
  trackBackgroundTask(work: Promise<unknown>): void {
    const task = work.then(() => {}, (error) => {
      logger.warn("scheduler-background-task", () => [
        "A tracked background task failed",
        error,
      ]);
    });
    this.#backgroundTasks.add(task);
    task.finally(() => {
      this.#backgroundTasks.delete(task);
    });
  }

  idle(): Promise<void> {
    return this.#waitForQuiescence(false);
  }

  /**
   * Returns a promise for client-facing quiescence: reactive quiescence _and_
   * durability of in-flight commits. Commits are issued fire-and-forget (event
   * handlers, direct cell writes over IPC, reactive recomputation write-backs),
   * so plain `idle()` reports quiescence while a commit is still traveling to
   * the server; a client that reads idle as a safe point to navigate or reload
   * would then drop that write when the page and its worker are torn down. The
   * pending set is sourced from the storage manager — the single chokepoint
   * every commit flows through — so no write path can be forgotten. A landed
   * commit also dirties readers of the committed write, which can re-trigger
   * scheduler work that produces further commits, so durability and reactive
   * quiescence are one joint fixpoint; this reuses the same recursive
   * convergence `idle()` uses (no separate retry loop, no round cap) and, like
   * `idle()`, never resolves for a system that genuinely never settles.
   */
  idleWithPendingCommits(): Promise<void> {
    return this.#waitForQuiescence(true);
  }

  /**
   * Returns whether `idleWithPendingCommits()` has nothing to wait on right
   * now, which is exactly when a call to it would resolve without waiting. A
   * caller that awaits that barrier and then awaits something else checks this
   * afterwards: work queued during the second wait is work the barrier had
   * already stopped watching.
   */
  isIdleWithPendingCommits(): boolean {
    return this.#quiescenceBlocker(true) === undefined;
  }

  /**
   * Waits out the throttle and debounce windows holding back runs of work an
   * effect observes. Resolves `true` once an idle episode has ended after the
   * last of those windows closed or none of those runs is held any longer,
   * and at once when a window closed since the caller found the scheduler
   * idle, so that work is runnable now. Resolves `false` when no such run is
   * held, or when no wake is armed to end one or the scheduler is disposed
   * before that, so a caller that repeats it while it resolves `true` cannot
   * spin. `idle()` does not wait for a re-run of an already-ran computation
   * that a window holds back.
   */
  async waitOutWindows(): Promise<boolean> {
    if (this.#disposed) return false;
    const { runnableNow, windowHeld } = assessPullWork(
      this.#pullSchedulingState,
    );
    if (runnableNow) return true;
    if (windowHeld === undefined) return false;
    let until = -Infinity;
    for (const closesAt of windowHeld.values()) {
      until = Math.max(until, closesAt);
    }
    const stillHeld = (now: number) => {
      for (const action of windowHeld.keys()) {
        if (this.#gates.windowClosesAt(action, now) !== undefined) return true;
      }
      return false;
    };
    while (!this.#disposed && this.#gates.hasWakeTimer()) {
      const now = performance.now();
      if (now >= until || !stillHeld(now)) return true;
      // Released when an idle episode ends. A node that becomes eligible
      // during the pass that ends it is runnable by then, so the caller's
      // next settle runs it.
      await new Promise<void>((resolve) => this.#idlePromises.push(resolve));
    }
    return false;
  }

  /**
   * Whether the scheduler is quiescent RIGHT NOW (server-execution v2
   * stage F): nothing running, nothing scheduled, no queued events, no
   * held wakes, no background tasks, no runnable pull work. The serving
   * loop's settle cycle probes this between idle() and synced() passes
   * — idle() alone can resolve while a sync frame is mid-flight, and
   * the frame's notification re-dirties the graph.
   */
  isIdle(): boolean {
    return !this.runningPromise &&
      this.#backgroundTasks.size === 0 &&
      !this.#wakeShaper.hasPending() &&
      this.#eventQueue.length === 0 &&
      !this.#scheduled &&
      !this.#hasRunnablePullWork();
  }

  /**
   * Whether a time-gate wake timer is armed (server-execution v2
   * stage F; runtime-mapping N9): the SpaceServer's parking policy
   * treats a pending gate wake as "not idle" rather than losing
   * trailing debounce flushes on park.
   */
  hasArmedGateWake(): boolean {
    return this.#gates.hasWakeTimer();
  }

  #waitForQuiescence(awaitPendingCommits: boolean): Promise<void> {
    return new Promise<void>((resolve, reject) => {
      const blocker = this.#quiescenceBlocker(awaitPendingCommits);
      if (blocker === undefined) {
        this.#resetConvergenceHoldPasses();
        resolve();
        return;
      }
      // Re-evaluate every condition from scratch once the thing we are waiting
      // on settles.
      const recheck = () =>
        this.#waitForQuiescence(awaitPendingCommits).then(resolve, reject);
      // A parked waiter (idlePromises) is released when the scheduler drains,
      // and draining settles only the conditions the execute loop owns. Two
      // things can still be outstanding at that moment: a commit in flight,
      // which is why the commit-aware variant re-checks rather than resolving,
      // and a background task registered after this waiter parked, which is
      // what a builtin starting one from inside a pass produces. A re-check is
      // deferred to a microtask so it does not re-enter waitForQuiescence
      // synchronously while resolveIdlePromises is iterating idlePromises.
      //
      // Plain idle re-checks only when there is tracked work to re-check for.
      // Re-checking unconditionally costs a fresh promise chain per drain, and
      // a graph that never converges drains without end — which turns that cost
      // into unbounded growth rather than a slow path (measured: the
      // non-converging cycle in scheduler-convergence.test.ts exhausts the heap).
      const park = awaitPendingCommits ? () => queueMicrotask(recheck) : () => {
        if (this.#backgroundTasks.size === 0) resolve();
        else queueMicrotask(recheck);
      };
      switch (blocker.kind) {
        case "settle":
          blocker.settled().then(recheck, reject);
          break;
        case "pull":
          this.queueExecution();
          this.#idlePromises.push(park);
          break;
        case "drain":
          this.#idlePromises.push(park);
          break;
      }
    });
  }

  /**
   * Helper for `#waitForQuiescence()` and `isIdleWithPendingCommits()`, which
   * returns what the barrier has to wait on before it can resolve, or
   * `undefined` when it has nothing to wait on. `awaitPendingCommits` adds
   * in-flight commits and pattern work to what it waits on. A disposed
   * scheduler has nothing to wait on once its running pass, background tasks,
   * held wakes and those commits are done, even with work still queued, since
   * it never runs anything again. Pending computations with no effect to pull
   * them do not count either, since in pull mode they do not run.
   */
  #quiescenceBlocker(
    awaitPendingCommits: boolean,
  ): QuiescenceBlocker | undefined {
    const running = this.runningPromise;
    if (running) {
      // Something is currently running - wait for it then check again
      return { kind: "settle", settled: () => running };
    }
    if (this.#backgroundTasks.size > 0) {
      // Async scheduler work, such as event-triggered auto-start, is still in
      // flight. Wait for it to settle and then re-check the scheduler state.
      return {
        kind: "settle",
        settled: () => Promise.allSettled([...this.#backgroundTasks]),
      };
    }
    if (this.#wakeShaper.hasPending()) {
      // Input events (W3) or cell-flip notifications (plan B) are being held
      // for wake shaping. Wait for them to release (which re-queues the
      // events and delivers the notifications) and then re-check. Draining
      // before the pending-commit branch means idleWithPendingCommits()
      // releases the held wakes first, then awaits the commits they produce.
      return { kind: "settle", settled: () => this.#wakeShaper.whenDrained() };
    }
    if (
      awaitPendingCommits && this.runtime.storageManager.hasPendingCommits()
    ) {
      // In-flight commits. Wait for them to settle (server confirmation or
      // terminal failure) and then re-check: a landed commit can dirty
      // readers and re-trigger scheduler work.
      return {
        kind: "settle",
        settled: () => this.runtime.storageManager.pendingCommitsSettled(),
      };
    }
    if (
      awaitPendingCommits &&
      this.runtime.patternManager.hasPendingPatternWork()
    ) {
      // In-flight PATTERN work: a by-identity load (whose cold-load
      // arm recompiles and re-persists a space's program docs) or a
      // compile-cache write-back — the program-materialization
      // commit itself (verification-coverage.md OW45, seat S-B).
      // This barrier is the client's "safe to navigate or reload"
      // checkpoint, and a program commit issued from a post-arrival
      // load chain is exactly a write a reload would otherwise kill:
      // the home-profile create's program commit died with the
      // reload, nothing re-issued it, and the created space served
      // nothing forever. Same recheck-from-scratch structure as
      // pending commits — a load that registers its write-back
      // mid-await is seen by the next pass, and the write-back's own
      // storage commits land in the pending-commit branch above.
      // Commit-aware callers only: plain idle() stays reactive-only
      // (the serving loop's settle probes must not chase client
      // persistence).
      return {
        kind: "settle",
        settled: () => this.runtime.patternManager.pendingPatternWorkSettled(),
      };
    }
    // Everything below waits on `#idlePromises`, which only the execute loop
    // drains, and `#execute()` returns immediately once disposed. Each check
    // above has a wake source of its own, so it still settles on a disposed
    // scheduler. This is what keeps `Runtime.dispose()` from hanging on
    // `scheduler.idle()` after a caller disposed the scheduler by hand.
    if (this.#disposed) return undefined;
    if (
      this.#gates.hasWakeTimer() &&
      ((this.#eventQueue.length > 0 &&
        isHeadEventParkedState({ eventQueue: this.#eventQueue })) ||
        this.#hasIdleBlockingDeferredPullWork())
    ) {
      // A queued event or idle-blocking pull node is parked behind a time
      // gate. Wait for the wake timer to re-schedule the queue and re-check.
      return { kind: "drain" };
    }
    if (
      this.#hasPendingLineageHeadEvent() || this.#hasLoadParkedHeadEvent() ||
      this.#eventQueue[0]?.retryReadinessPending === true ||
      this.#eventQueue[0]?.presyncPending === true ||
      this.#eventQueue[0]?.multiSpaceCommitPending === true
    ) {
      // A cross-space lineage head has no timer — its origin commit callback
      // is the wake source; a load-parked head wakes on load completion or
      // drops on an explicit load failure; a head requeued by a stale-basis
      // retry wakes once the retry's readiness resolves; a head held for its
      // input presync wakes once the presync settles, or once a drop takes
      // it off the queue; a head held for an earlier multi-space commit wakes
      // once that commit has handed its writes over. Either way idle must
      // stay open until the callback re-queues execution.
      return { kind: "drain" };
    }
    // Execution is scheduled - wait for it to complete
    if (this.#scheduled) return { kind: "drain" };
    if (this.#hasRunnablePullWork()) return { kind: "pull" };
    // Nothing is scheduled to run - we're idle.
    return undefined;
  }

  /**
   * Marks a subscribed action invalid and schedules an execution pass, exactly
   * as a change to one of its journaled reads would. For an asynchronous
   * completion whose terminal step writes nothing the action journals — the
   * only remaining signal that the action must run again is the completion
   * itself (e.g. a list coordinator's owed element setup after every awaited
   * result document confirmed absent). Set `retry` when resuming an unfinished
   * computation after a wait: its wait supplies the delay, so debounce and
   * throttle must not strand a one-shot pull. On a fanned-out node, `instances`
   * names the demanders whose instances must run again: only those are
   * dirtied, and the others stay current. Without it, every instance is
   * dirtied. No-op for an unsubscribed action.
   */
  invalidateAction(
    action: Action,
    options?: Pick<MarkInvalidOptions, "retry"> & {
      readonly instances?: readonly ScopeKeyIdentity[];
    },
  ): void {
    const { instances, ...markOptions } = options ?? {};
    const fanOut = instances === undefined
      ? undefined
      : this.#nodes.get(action)?.fanOut;
    if (instances === undefined || fanOut === undefined) {
      this.#markAndScheduleInvalidAction(action, undefined, markOptions);
      return;
    }
    for (const identity of instances) {
      const key = keyAtRatchet(fanOut, identity);
      if (key !== undefined) dirtyFanOutKey(fanOut, key);
    }
    this.#markAndScheduleInvalidAction(action, undefined, {
      ...markOptions,
      fanOutInstances: "keep",
    });
  }

  /**
   * The ARRIVAL RE-ARM (server-execution v2 fan-out stage B, design §A/
   * §B3): a demander who arrives after a node has narrowed finds no
   * instance of their own — a clean node never re-runs for a demander
   * that did not exist when it last ran — so the SpaceServer calls this
   * when its demand registry gains a (principal, session) pair for a
   * root. Every NARROWED node whose demand roots intersect `rootIds` is
   * marked invalid and queued, with its per-instance record KEPT: only
   * the arriving principal's instances are not clean, so only those run
   * (B7 — the siblings stay current). A node that ran with demanders and
   * did not narrow needs nothing (its one output is shared). A node that
   * ran with NO demander reachable — the wave-level fallback, before the
   * first demand reached its roots — has no fan-out record and no known
   * scope, so it re-arms too: its next run is the probe that learns
   * whether it narrows for the arriving principal. A node that never ran
   * has no fan-out record either and is left alone: whether it runs is the
   * pull scheduler's demand decision, and its first run is that probe
   * whenever it comes.
   *
   * Given `arriving`, the pairs that arrived, each with whether it counts
   * for the per-session instances of a node (scopes.md §2), a narrowed node
   * is re-armed only where one of them has an instance on it that is not
   * current: a pair that does not count has none at a principal the node
   * runs per session for, and a second session of a principal the node runs
   * once for finds that principal's instance current. Returns the number of
   * nodes re-armed.
   */
  invalidateActionsForDemandRoots(
    rootIds: readonly string[],
    arriving?: ReadonlyArray<
      { readonly identity: ScopeKeyIdentity; readonly session: boolean }
    >,
  ): number {
    let rearmed = 0;
    // Read from the registry's index by demand root rather than by walking
    // every node: the space server calls this once for each demand key it
    // maps to a piece, and a session on a large space brings thousands.
    for (const record of this.#nodes.nodesUnderDemandRoots(rootIds)) {
      const fanOut = record.fanOut;
      if (
        arriving !== undefined && fanOut?.narrowed === true &&
        !arriving.some(({ identity, session }) => {
          const key = instanceKeyFor(fanOut, identity, session);
          return key !== undefined && !fanOut.clean.has(key);
        })
      ) continue;
      if (this.#rearmForNewDemanders(record)) rearmed += 1;
    }
    if (rearmed > 0) this.queueExecution();
    return rearmed;
  }

  /**
   * Takes up `gained`, demand roots that the actions of the active nodes
   * beneath `rootId` gained after those nodes joined. Files each node under
   * the roots its action names now, so that a demand arriving at one of them
   * later re-arms it (`invalidateActionsForDemandRoots()`). Where one of
   * `gained` has a demander already, re-arms each node as that arrival does,
   * since the node has not run for that demander. A runtime that resolves no
   * demanders re-arms none. The runner calls this when a piece that may
   * already run is started beneath another piece. Returns the number of
   * nodes re-armed.
   */
  noteDemandRootsExtended(rootId: string, gained: readonly string[]): number {
    const demanded =
      (this.runtime.serverRunDemandersFor(gained) ?? []).length > 0;
    let rearmed = 0;
    for (const record of this.#nodes.nodesUnderDemandRoots([rootId])) {
      this.#nodes.noteDemandRootsExtended(record.action);
      if (demanded && this.#rearmForNewDemanders(record)) rearmed += 1;
    }
    if (rearmed > 0) this.queueExecution();
    return rearmed;
  }

  /**
   * Helper for `invalidateActionsForDemandRoots()` and
   * `noteDemandRootsExtended()`, which re-arms `record` where a demander it
   * has not run for can change what it runs, and returns whether it did. That
   * is a node that ran with no demander to run for, or that narrowed. A node
   * that never ran, or one that fanned out and read nothing scoped, is left
   * as it is.
   */
  #rearmForNewDemanders(record: SchedulerNode): boolean {
    if (record.fanOut === undefined) {
      if (record.status === "never-ran") return false;
    } else if (!record.fanOut.narrowed) return false;
    this.#markActionInvalid(record.action, undefined, {
      fanOutInstances: "keep",
    });
    this.#pending.add(record.action);
    return true;
  }

  /**
   * Whether the event queue holds an event that a handler of the piece whose
   * result document is `id` in `space` is to handle, or one still waiting for
   * its handler to load, which may be any piece's. A handler that carries no
   * observation identity counts as the piece's, since nothing says it isn't.
   */
  hasQueuedEventFor(space: MemorySpace, id: string): boolean {
    for (const queued of this.#eventQueue) {
      if (queued.handlerLoadPending === true) return true;
      const identity = (queued.handler as Partial<TelemetryAnnotations>)
        .schedulerObservationIdentity;
      if (identity === undefined) return true;
      if ((identity.ownerSpace ?? queued.eventLink.space) !== space) continue;
      if (
        identity.pieceId === id || identity.pieceRootId === id ||
        identity.demandRootIds?.includes(id) === true
      ) {
        return true;
      }
    }
    return false;
  }

  /**
   * The event actor as a TRANSIENT demander (server-execution v2 fan-out
   * stage B, RULED 2026-08-16 — design §B5/§I.5): the `firedAt` pairs of
   * the SERVED events currently queued whose handler's demand roots
   * intersect `rootIds`. The SpaceServer's demander resolver folds them
   * in, so a dispatch's preflight recompute of a dirty scoped input
   * materializes the ACTOR's own instance even when the actor watches
   * nothing (the actor holds append authority on the stream — never
   * another principal's instance). Empty off the serving posture (no
   * queued event carries `served`).
   */
  transientEventDemandersFor(
    rootIds: readonly string[],
  ): ScopeKeyIdentity[] {
    if (this.#eventQueue.length === 0) return [];
    const roots = new Set(rootIds);
    const demanders: ScopeKeyIdentity[] = [];
    for (const queued of this.#eventQueue) {
      const firedAt = queued.served?.firedAt;
      if (firedAt?.user === undefined) continue;
      const identity = (queued.handler as Partial<TelemetryAnnotations>)
        .schedulerObservationIdentity;
      const demandRootIds = identity?.demandRootIds ??
        (identity?.pieceRootId !== undefined
          ? [identity.pieceRootId]
          : undefined);
      if (demandRootIds === undefined) continue;
      if (!demandRootIds.some((id) => roots.has(id))) continue;
      demanders.push({
        principal: firedAt.user,
        ...(firedAt.session !== undefined && firedAt.session !== "server"
          ? { sessionId: firedAt.session as never }
          : {}),
      });
    }
    return demanders;
  }

  /**
   * The transient-demander PREFLIGHT (server-execution v2 fan-out stage
   * B, design §B5's motivating case; independent review F2): before a
   * SERVED event's handler runs, re-arm every fanned-out node in the
   * handler's dependency closure whose instance FOR THE ACTOR is NOT
   * CURRENT — never run at the node's ratchet for that principal. B7 made
   * cleanliness per instance, so a node the watchers made node-level
   * clean can still be missing the actor's instance entirely; the
   * node-level preflight (`#collectInvalidUpstreamForLog`) asks only
   * whether the NODE is invalid, so the actor's own per-user derivation
   * was never materialized and her handler read an empty instance —
   * refused as a schema mismatch and, until the mark/effects-atomicity
   * fix (events.ts's finalize withdrawal, RULED 2026-08-27), sealed
   * consequenced with no error: silent event loss. A skipped served
   * dispatch now withdraws and re-drains, so a miss here costs a
   * deferral cycle rather than the event — this preflight remains what
   * makes the FIRST delivery succeed. This is the arrival re-arm applied to the
   * event's transient demander (already folded into the demanders by
   * `transientEventDemandersFor`, pinned by (j)): mark the node invalid
   * KEEPING the sibling instances clean, so its next run derives the
   * instance set — now including the actor's transient demand — and runs
   * only the actor's uncomputed instance (B7). Returns the re-armed
   * nodes; the caller holds the event until they run (its handler then
   * reads a current instance). Empty when the actor's instances are all
   * current (or the actor cannot key an instance — a sessionless actor
   * at session depth, which resolveScopeKey fails closed on downstream).
   *
   * Direct writers of the handler's reads only — the shape the ruling
   * names (a handler reading a per-user derivation). A per-user node
   * TRANSITIVELY upstream of the handler's closure (read through an
   * intervening derivation) is not reached here; that broader cone is
   * the node-level path's inverted walk, which this does not duplicate
   * (the transitive not-current-for-actor case stays a documented gap,
   * scopes.md §2 — narrow in practice, the watchers' walk covers the
   * rendering shape). No-op off the serving posture: only a served
   * event carries an actor, and only a served node has a `fanOut`
   * record.
   */
  rearmNotCurrentFanOutForActor(
    deps: ReactivityLog,
    actor: ScopeKeyIdentity,
  ): Action[] {
    const directWriters = collectDirectWritersForLog({
      scopeKeyIdentity: () => this.runtime.scopeKeyIdentity,
      writersByEntity: this.#writeIndex.writersByEntity,
      effects: this.#nodes.effects,
      getSchedulingWrites: (action) =>
        this.#writeIndex.getSchedulingWrites(action),
    }, deps);
    const rearmed: Action[] = [];
    for (const writer of directWriters) {
      const record = this.#nodes.get(writer);
      if (record?.fanOut === undefined) continue;
      const actorKey = keyAtRatchet(record.fanOut, actor);
      if (actorKey === undefined) continue;
      // Current for the actor: her instance ran at the ratchet and no
      // cause dirtied it — nothing to materialize.
      if (record.fanOut.clean.has(actorKey)) continue;
      this.#markActionInvalid(writer, undefined, { fanOutInstances: "keep" });
      this.#pending.add(writer);
      rearmed.push(writer);
    }
    if (rearmed.length > 0) this.queueExecution();
    return rearmed;
  }

  // The (d′) standing `demandedWriters` root kind and the
  // per-(instance, demander) currency check (stage-C design §2.2 / §2.4;
  // serving-loop.md §1). The SpaceServer's demand pass calls these on
  // registry DELTAS; nothing here is reached off the serving posture (the
  // registration hook installs lazily on the first `enterDemandedEntity`,
  // so a plain client runtime's `demandedWriters` set stays empty — T9′).

  /** Refcount per demanded ENTITY (scope-NAME keyed, `entityNameKey` —
   * the writer index's vocabulary: two instances of one doc, `user:alice`
   * and `user:bob`, name ONE entity whose one node writes both). The
   * count is the number of registry instance keys naming the entity. */
  readonly #demandedEntityRefs = new Map<SpaceScopeAndURI, number>();

  readonly #demandRootCounters = { enters: 0, leaves: 0, notCurrentRearms: 0 };

  #demandedWriterHookInstalled = false;

  /** The callbacks `watchProducedDocument()` holds, by `producedWatchKey()`. */
  readonly #producedWatchers = new Map<string, Set<() => void>>();

  #installDemandedWriterHook(): void {
    if (this.#demandedWriterHookInstalled) return;
    this.#demandedWriterHookInstalled = true;
    // The REGISTRATION / UNREGISTRATION bracket (§2.4): a writer whose
    // surface gains a demanded entity enters the root set; one that loses
    // its last demanded entity leaves it. Bracketed like every other root
    // flip (serving-loop.md §8: capture wasLive → flip → notify).
    this.#writeIndex.onWriterEntitiesChanged = (action, added, removed) => {
      // A writer that stops writing a document has stopped owing it, which
      // is news to whoever waits on it being produced.
      if (removed.size > 0) this.#wakeProducedWatchers(removed);
      let touchesDemand = false;
      for (const entity of added) {
        if ((this.#demandedEntityRefs.get(entity) ?? 0) > 0) {
          touchesDemand = true;
          break;
        }
      }
      if (!touchesDemand) {
        for (const entity of removed) {
          if ((this.#demandedEntityRefs.get(entity) ?? 0) > 0) {
            touchesDemand = true;
            break;
          }
        }
      }
      if (!touchesDemand) return;
      this.#reconcileDemandedWriter(action);
    };
  }

  /** Recompute whether `action` is a demanded writer from its CURRENT
   * write entities and the demanded entity refs; bracket the flip. */
  #reconcileDemandedWriter(action: Action): void {
    const entities = this.#writeIndex.actionWriteEntities.get(action);
    let shouldBeRoot = false;
    if (entities !== undefined) {
      for (const entity of entities) {
        if ((this.#demandedEntityRefs.get(entity) ?? 0) > 0) {
          shouldBeRoot = true;
          break;
        }
      }
    }
    const isRoot = this.#nodes.isDemandedWriter(action);
    if (shouldBeRoot === isRoot) return;
    const record = this.#nodes.get(action);
    const wasLive = record !== undefined &&
      isLive(this.#dependencyGraphState, record);
    if (shouldBeRoot) {
      this.#nodes.demandedWriters.add(action);
      this.#demandRootCounters.enters += 1;
    } else {
      this.#nodes.demandedWriters.delete(action);
      this.#demandRootCounters.leaves += 1;
    }
    notifyNodeLivenessChange(this.#dependencyGraphState, action, wasLive);
    if (
      shouldBeRoot && this.#isLiveAction(action) &&
      this.#isInvalidAction(action)
    ) {
      // A dirty / never-ran node that just became live is a runnable seed
      // (work-oracle: dirty ∧ live); make sure the loop wakes for it.
      this.#pending.add(action);
      this.queueExecution();
    }
  }

  /** ENTER: a demanded instance key `(space, id, scope)` entered the
   * SpaceServer's registry (design §2.2 step 2). Refcounted per entity;
   * the 0→1 transition marks every current writer of the entity a demand
   * root (bracketed). Returns the writers (for the currency check). The
   * entity is counted before any writer is marked, so a throw leaves it
   * counted, and `leaveDemandedEntity()` takes the count back. */
  enterDemandedEntity(
    address: { space: MemorySpace; id: string; scope: CellScope },
  ): Action[] {
    this.#installDemandedWriterHook();
    const entity = entityNameKey(address as never);
    const before = this.#demandedEntityRefs.get(entity) ?? 0;
    this.#demandedEntityRefs.set(entity, before + 1);
    const writers = [...(this.#writeIndex.writersByEntity.get(entity) ?? [])];
    if (before === 0) {
      for (const writer of writers) this.#reconcileDemandedWriter(writer);
    }
    return writers;
  }

  /** Whether a client session tracks the instance key `(space, id, scope)`. */
  isDemandedEntity(
    address: { space: MemorySpace; id: string; scope: CellScope },
  ): boolean {
    return this.#demandedEntityRefs.has(entityNameKey(address as never));
  }

  /**
   * Whether a node registered here declares a write to some instance of
   * `address`'s document, at any scope: the piece the node belongs to is
   * running, and the node derives the instance `(space, id, scope)`. The
   * lookup spans every scope for the reason `#owingWriters()` gives: the
   * write index keys a derivation by its declared scope, and a derivation
   * declared at space scope writes the instance its reads narrow to.
   */
  hasWriterOf(
    address: { space: MemorySpace; id: string; scope: CellScope },
  ): boolean {
    return (["space", "user", "session"] as const).some((scope) =>
      (this.#writeIndex.writersByEntity.get(
        entityNameKey({ ...address, scope } as never),
      )?.size ?? 0) > 0
    );
  }

  /**
   * Starts recording the pieces whose nodes change, for a serving loop that
   * keeps a currency index (serving-loop.md §3b).
   */
  trackChangedPieces(): void {
    this.#nodes.trackChangedPieces();
  }

  /**
   * Records that the program of the piece whose result document has the raw
   * id `piece` was installed, so that `takeChangedPieces()` returns it. The
   * runner calls this each time it instantiates a piece's nodes, since a
   * piece whose program registers no computation changes no node.
   */
  notePieceInstalled(piece: string): void {
    this.#nodes.notePieceInstalled(piece);
  }

  /**
   * The pieces a node of which joined, left, or had its status written since
   * this was last called, and those whose program was installed since then,
   * each named by the raw id of its result document. Every piece a run
   * touched is among them. Empty unless `trackChangedPieces()` was called.
   */
  takeChangedPieces(): string[] {
    return this.#nodes.takeChangedPieces();
  }

  /**
   * Whether any active node names `rootId`, the raw id of a result document,
   * as a demand root: the piece rooted there, or one beneath it, is
   * registered here.
   */
  hasNodesUnderDemandRoot(rootId: string): boolean {
    return this.#nodes.hasNodesUnderDemandRoot(rootId);
  }

  /**
   * Records that a clock writes the document at `address` on each whole
   * multiple of `intervalMs` since the epoch, and that `read` returns the
   * tick the document holds: something other than a commit decides when its
   * value is out of date, so the currency index holds a slice that read it
   * current only until the tick after that one.
   */
  noteClockDocument(
    address: Pick<IMemorySpaceAddress, "space" | "id">,
    intervalMs: number,
    read: () => number | undefined,
  ): void {
    this.#clockDocuments.set(clockDocumentKey(address), { intervalMs, read });
  }

  /**
   * What the currency index records of the piece whose result document is
   * `pieceRootId`, in `space`, as this scheduler holds it now, or `undefined`
   * when no active node names it as its piece.
   */
  pieceCurrencySnapshot(
    space: MemorySpace,
    pieceRootId: string,
    paths: "full" | "store" = "full",
  ): PieceCurrencySnapshot | undefined {
    return snapshotPieceCurrency(
      {
        nodes: this.#nodes,
        liveness: this.#dependencyGraphState,
        dependencies: this.#dependencies,
        writeIndex: this.#writeIndex,
        clockDocuments: this.#clockDocuments,
        sourceSeqOf: ({ space: source, id, scopeKey }) => {
          // The replica files a user's or a session's instance under the
          // identity its key names.
          const identity = scopeKey === "space"
            ? undefined
            : identityOfScopeKey(scopeKey);
          if (scopeKey !== "space" && identity === undefined) return undefined;
          return this.runtime.storageManager.open(source).replica
            .confirmedDocumentSeq(
              id,
              scopeOfScopeKey(scopeKey) as CellScope,
              identity,
            );
        },
      },
      space,
      pieceRootId,
      paths,
    );
  }

  /** Whether a client session tracks an instance a node of the piece `id` writes. */
  pieceHasDemandedWriter(space: MemorySpace, id: string): boolean {
    for (const action of this.#nodes.demandedWriters) {
      const { viewPiece } = action as Partial<TelemetryAnnotations>;
      if (viewPiece?.space === space && viewPiece.id === id) return true;
    }
    return false;
  }

  /** LEAVE: the last session tracking the instance key left (R-D's
   * coarse boundary — never early). The 1→0 transition releases the
   * writers' root status (bracketed; `withdrawDemandFrom` re-derives from
   * the remaining roots). */
  leaveDemandedEntity(
    address: { space: MemorySpace; id: string; scope: CellScope },
  ): void {
    const entity = entityNameKey(address as never);
    const before = this.#demandedEntityRefs.get(entity) ?? 0;
    if (before <= 1) {
      this.#demandedEntityRefs.delete(entity);
      for (const writer of this.#writeIndex.writersByEntity.get(entity) ?? []) {
        this.#reconcileDemandedWriter(writer);
      }
    } else {
      this.#demandedEntityRefs.set(entity, before - 1);
    }
  }

  /** The CURRENCY CHECK for one (instance key, demanding pair) row
   * (design §2.2 step 3): for each writer of the entity, is the writer's
   * instance FOR THIS PAIR current — ran at the ratchet and no cause
   * dirtied it since (B7's clean bit)? Not current ⇒ re-arm with the
   * sibling instances kept — the `rearmNotCurrentFanOutForActor` shape
   * applied to a demanding pair. A writer with NO fan-out record is
   * current iff clean (it never ran under the serving posture with a
   * principal-bearing demander, or ran unnarrowed); a dirty/never-ran one
   * is already a runnable seed once live (enter made it live). The
   * demander demands what each writer writes, which counts it for the
   * writer's per-session instances (scopes.md §2). Returns the number of
   * writers re-armed. */
  rearmNotCurrentForDemander(
    address: { space: MemorySpace; id: string; scope: CellScope },
    demander: ScopeKeyIdentity,
  ): number {
    const entity = entityNameKey(address as never);
    const writers = this.#writeIndex.writersByEntity.get(entity);
    if (writers === undefined || writers.size === 0) return 0;
    let rearmed = 0;
    for (const writer of writers) {
      const fanOut = this.#nodes.get(writer)?.fanOut;
      if (fanOut === undefined) continue;
      const pairKey = keyAtRatchet(fanOut, demander);
      if (pairKey === undefined) continue;
      if (fanOut.clean.has(pairKey)) continue;
      this.#markActionInvalid(writer, undefined, { fanOutInstances: "keep" });
      this.#pending.add(writer);
      rearmed += 1;
    }
    if (rearmed > 0) {
      this.#demandRootCounters.notCurrentRearms += rearmed;
      this.queueExecution();
    }
    return rearmed;
  }

  /** The bound yield hook handed to the settle loop (stage C tuning T3):
   * a promise to await when the slice is spent, else undefined. Defined
   * only when `#cooperativeYield` exists. */
  readonly #cooperativeYieldBetweenRuns = ():
    | Promise<void>
    | undefined => this.#cooperativeYield?.maybeYield();

  /**
   * Schedules an execution pass. While one is pending or running, the running
   * pass is marked to run again instead, so at most one is ever scheduled.
   */
  queueExecution(): void {
    if (this.#disposed) return;
    if (this.#scheduled) {
      if (this.#queuedPass === null) {
        this.#rerunAfterCurrentExecute = true;
      }
      return;
    }
    this.#queuedPass = armTurn(() => {
      this.#queuedPass = null;
      this.#execute();
    });
    this.#scheduled = true;
  }

  queueEvent(
    eventLink: NormalizedFullLink,
    event: any,
    // Whether a transient commit failure converges via the backoff window (and
    // the inSpace-name resolution path re-runs an unserved handler). `false`
    // opts out: the event drops on the first failure without retrying. A served
    // RetryImmediately still re-runs in its current wave; commit retry remains
    // disabled. Defaults to `true` so every real user event through `cell.send`
    // gets backpressure.
    retries: boolean = true,
    // Internal-only commit callback. This runs after the final commit result,
    // including a dropped failure, so it must not perform external side
    // effects. Use the post-commit outbox for success-only effect release.
    onCommit?: (tx: IExtendedStorageTransaction) => void,
    doNotLoadPieceIfNotRunning: boolean = false,
    opts: {
      eventId?: string;
      originTx?: IExtendedStorageTransaction;
      time?: number;

      /**
       * Payload keys the RUNTIME itself injected into `event`'s value —
       * provenance for the closed-world gate, forwarded from the send's
       * internal options (never derivable from payload data). See
       * `StreamSendOptions` (cell.ts).
       */
      runtimeInjectedEventKeys?: readonly string[];

      /** Server-execution v2 Phase 3: the serving drain's per-event
       * carriage — acting identity, the durable stream entry, and the
       * failure hook (QueuedEvent.served). Passed only by the
       * SpaceServer's drain; absent everywhere client-side. */
      served?: ServedEventDispatch;

      /** The client-echo cascade thread (QueuedEvent.parentEventId):
       * the emitting run's event id, passed by cell.ts's plain
       * queueEvent for a send from within a speculation-stamped
       * handler run. Kept OFF `served` — see QueuedEvent. */
      parentEventId?: string;
    } = {},
  ): void {
    // Bind the event's wall-clock time at its causal origin. A pre-supplied time
    // (a shaper release re-queueing a held event, a piece-load re-queue) is kept
    // as-is so the instant is captured once at the original send. A send from
    // INSIDE a handler carries that handler's frozen instant forward, so a whole
    // cascade from one gesture shares one time — the handler frame always has an
    // instant (createPatternFrame sets it), so this branch never falls through
    // to the clock. Only a root/renderer send, outside any handler frame, reads
    // the wall clock here to birth a fresh instant. This raw value is never
    // exposed to a pattern un-coarsened: the dispatching handler reads it only
    // through sandboxDateNow, which floors it to one second.
    const frame = getTopFrame();
    const time = opts.time ??
      (frame?.inHandler === true ? frame.eventTime : undefined) ??
      Date.now();
    // Coarsen the delivery cadence of user-input events (W3). The piece-loading
    // re-queue (doNotLoadPieceIfNotRunning) is an internal retry, not fresh
    // input, so it is never reshaped.
    if (!doNotLoadPieceIfNotRunning && shouldShapeDelivery(event)) {
      holdShapedEvent(
        this.#wakeShaper,
        this.#shapedEventDeliver,
        this.#pieceIdForEventLink(eventLink),
        eventLink,
        this.runtime.scopeKeyIdentity,
        event,
        retries,
        onCommit,
        {
          eventId: opts.eventId,
          originTx: opts.originTx,
          time,
          runtimeInjectedEventKeys: opts.runtimeInjectedEventKeys,
          served: opts.served,
          parentEventId: opts.parentEventId,
        },
      );
      return;
    }
    queueSchedulerEvent(this.#eventQueueState, {
      eventLink,
      event,
      retries,
      onCommit,
      doNotLoadPieceIfNotRunning,
      eventId: opts.eventId,
      originTx: opts.originTx,
      time,
      runtimeInjectedEventKeys: opts.runtimeInjectedEventKeys,
      served: opts.served,
      parentEventId: opts.parentEventId,
    });
  }

  /**
   * Delivery for a released shaped event, which re-enters the ordinary queue
   * path; the shaper reads `eventQueueState` at release time, so it stays
   * correct across state re-init.
   */
  #shapedEventDeliver: DeliverFn = (
    eventLink,
    event,
    retries,
    onCommit,
    opts,
  ) =>
    queueSchedulerEvent(this.#eventQueueState, {
      eventLink,
      event,
      retries,
      onCommit,
      doNotLoadPieceIfNotRunning: false,
      eventId: opts.eventId,
      originTx: opts.originTx,
      time: opts.time,
      runtimeInjectedEventKeys: opts.runtimeInjectedEventKeys,
      served: opts.served,
      parentEventId: opts.parentEventId,
    });

  /**
   * Returns the id of the owning pattern instance for an input stream, used to
   * group a pattern's input across its several streams into one
   * delivery-shaping window (per-pattern coalescing). The wake shaper's
   * `hold()` runs before the handler is resolved, so we find it here from the
   * registered handlers; `undefined` when none is registered yet (the shaper
   * then falls back to per-stream grouping). The key includes the owning space
   * so two instances of one pattern in different spaces (same content-addressed
   * `pieceId`) do not share a bucket (see `shaperInstanceGroupKey()`).
   */
  #pieceIdForEventLink(
    eventLink: NormalizedFullLink,
  ): string | undefined {
    const handler = this.#eventHandlers.get(eventLink);
    if (handler === undefined) return undefined;
    return shaperInstanceGroupKey(
      (handler as {
        schedulerObservationIdentity?: SchedulerObservationIdentity;
      }).schedulerObservationIdentity,
    );
  }

  /**
   * Plan B seam: hold a shapable cell-flip notification so a watching lift/sink
   * observes it coalesced and jittered rather than at the instant the cell
   * changed. `groupKey` must identify the observing pattern instance (so all of
   * one pattern's shaped cell flips share a release window — the property that
   * defeats the over-sampling attack); `itemKey` identifies the changed cell
   * within the group (the coalescing unit); `deliver` performs the already
   * committed notification (never holds a transaction). Only real-world-timing
   * notifications may be routed here — never ordinary internal computation, or
   * all reactivity would stall.
   *
   * The shaper is owned and its lifecycle wired (idle-drain, dispose). Its two
   * high-value sources ARE routed here, at the invalidation.ts per-change
   * loop via shapableWakeGroupKey: renderer `$value` keystroke writes (a commit
   * whose transaction carries the renderer-input mark set by markRendererInputTx
   * in storage/reactivity-log.ts, stamped from runtime-client's blind CellSet)
   * and server pushes (notification.type "pull"/"integrate"). Each is coalesced
   * PER CELL (last-wins) so distinct cells are never dropped, and interactive
   * input and passive pushes use separate per-pattern buckets so background
   * chatter cannot drain the interactive burst. Only real-world-timing
   * notifications are routed — never ordinary internal computation.
   *
   * Deferred / open sources:
   * TODO(timing/plan-B/now): channel 4. `#now` ticks (builtins/wish.ts, a
   *   wall-clock-boundary interval timer) are deliberately NOT routed here — the
   *   value is already >=1s and grid-aligned and W1 denies the fine clock needed
   *   to read its phase, so the ~1s latency it would add to every clock read is
   *   not worth it. To wire it, recognize the `#now` cell link-keys at the
   *   notification point (its URI is a content hash, so intent is otherwise lost).
   */
  holdShapedCellNotification(
    groupKey: string,
    itemKey: string,
    chargeKey: object,
    deliver: () => void,
  ): void {
    holdShapedCell(this.#wakeShaper, groupKey, itemKey, chargeKey, deliver);
  }

  /**
   * Returns whether any shapable cell-flip wake is currently held out of the
   * scheduler. Exposed for tests that need to observe that a change was routed
   * through the wake shaper's cell path before `idle()` drains it.
   */
  hasPendingShapedCellNotifications(): boolean {
    return this.#wakeShaper.hasPending(CELL_GROUP_PREFIX);
  }

  addEventHandler(
    handler: EventHandler,
    ref: NormalizedFullLink,
    populateDependencies?: (
      tx: IExtendedStorageTransaction,
      event: any,
    ) => void,
  ): Cancel {
    const cancel = addSchedulerEventHandler({
      eventHandlers: this.#eventHandlers,
    }, {
      handler,
      ref,
      populateDependencies,
    });
    wakePieceStartWaits(this.#eventQueueState, ref);
    return cancel;
  }

  /**
   * Ends the wait of every queued event whose piece could not be started
   * yet, settling each with an error. A runtime being disposed calls this
   * before it waits for the scheduler to go idle: such a wait is held open
   * by another participant's commit, which a closing runtime has no reason
   * to wait for.
   */
  endPieceStartWaits(): void {
    this.#pieceStartWaitsEnded = true;
    endPieceStartWaits(this.#eventQueueState);
  }

  /**
   * Ends the wait of every queued event held for its piece's pattern change,
   * each then dispatching as it would have without the wait. A runtime being
   * disposed calls this before it waits for the scheduler to go idle: such a
   * wait can be held by a pattern load that only the disposal's later
   * cancellation of the piece would release.
   */
  endPatternChangeWaits(): void {
    this.#patternChangeWaitsEnded = true;
    endPatternChangeWaits({ patternChangeWaits: this.#patternChangeWaits });
  }

  onConsole(fn: ConsoleHandler): void {
    this.#consoleHandler = fn;
  }

  onError(fn: ErrorHandler): void {
    this.#errorHandlers.add(fn);
  }

  /** Reports an action's asynchronous failure through the ordinary error handlers. */
  reportError(error: Error, action: Action): void {
    this.#handleError(error, action);
  }

  setEventPreflightTelemetryEnabled(enabled: boolean): void {
    this.#eventPreflightTelemetryEnabled = enabled;
  }

  //
  // Debounce infrastructure for throttling slow actions
  //

  /**
   * Sets a debounce delay for an action.
   * When the action is triggered, it will wait for the specified delay before running.
   * If triggered again during the delay, the timer resets.
   */
  setDebounce(action: Action, ms: number): void {
    this.#gates.setDebounce(action, ms);
    // Configuring a debounce on an already-invalid computation starts its
    // trailing window now — the same re-arm an invalidation would do
    // (arming is otherwise the invalidation path's job; queries stay pure).
    const record = this.#nodes.get(action);
    if (
      ms > 0 && record?.kind === "computation" && this.#isInvalidAction(action)
    ) {
      this.#gates.onInvalidated(
        record,
        performance.now(),
        this.#createDebouncedComputationContext(),
      );
    }
  }

  /**
   * Gets the current debounce delay for an action, if set.
   */
  getDebounce(action: Action): number | undefined {
    return this.#gates.getDebounce(action);
  }

  /**
   * Clears the debounce setting for an action.
   */
  clearDebounce(action: Action): void {
    this.#gates.clearDebounce(action);
  }

  /**
   * Enables or disables auto-debounce detection for an action.
   * When set to true, this action opts OUT of auto-debounce.
   * By default, slow actions (> 50ms avg after 3 runs) will automatically get debounced.
   */
  setNoDebounce(action: Action, optOut: boolean): void {
    this.#gates.setNoDebounce(action, optOut);
  }

  //
  // Throttle infrastructure - "value may be outdated by T ms"
  //

  /**
   * Sets a throttle period for an action.
   * The action won't run if it ran within the last `ms` milliseconds.
   * Unlike debounce, throttled actions stay dirty and will be pulled
   * by effects when the throttle period expires. Event handlers whose head
   * dependencies are throttled are parked until the earliest eligible wake time.
   */
  setThrottle(action: Action, ms: number): void {
    this.#gates.setThrottle(action, ms);
  }

  /**
   * Gets the current throttle period for an action, if set.
   */
  getThrottle(action: Action): number | undefined {
    return this.#gates.getThrottle(action);
  }

  /**
   * Clears the throttle setting for an action.
   */
  clearThrottle(action: Action): void {
    this.#gates.clearThrottle(action);
  }

  /**
   * Set action IDs that should trigger a debugger breakpoint before execution.
   */
  setBreakpoints(actionIds: readonly string[]): void {
    this.#breakpoints.clear();
    for (const id of actionIds) {
      this.#breakpoints.add(id);
    }
  }

  /**
   * Get currently set breakpoint action IDs.
   */
  getBreakpoints(): string[] {
    return Array.from(this.#breakpoints);
  }

  /**
   * Check if an action ID has a breakpoint set.
   */
  hasBreakpoint(actionId: string): boolean {
    return this.#breakpoints.has(actionId);
  }

  /**
   * Returns diagnostic statistics about the scheduler state.
   * Useful for debugging and monitoring pull-based scheduling behavior.
   */
  getStats(): { effects: number; computations: number; pending: number } {
    return {
      effects: this.#nodes.effects.size,
      computations: this.#nodes.computations.size,
      pending: this.#pending.size,
    };
  }

  /**
   * Whether an action registered here, other than the one `tx` runs, declares
   * a write to some instance of `address`'s document and has not yet produced
   * the instance `tx` reads (`#owingWriters()`). A writer whose run finished
   * and left the instance absent has produced it, and its value is
   * `undefined`; one whose run was withdrawn has not.
   */
  owesScopedInstance(
    address: Pick<IMemorySpaceAddress, "space" | "id" | "scope">,
    tx: IExtendedStorageTransaction,
  ): boolean {
    return this.#owingWriters(address, tx).owing.length > 0;
  }

  /**
   * Calls `wake`, once, when a writer of `address`'s document finishes a run
   * that was not withdrawn, or stops writing the document; returns a cancel.
   * A writer's run that leaves its instance absent commits no write to it, so
   * one waiting on the instance learns of that run here rather than from a
   * commit. A served event whose handler did not run waits this way
   * (events.md §5).
   */
  watchProducedDocument(
    address: { space: string; id: string },
    wake: () => void,
  ): () => void {
    this.#installDemandedWriterHook();
    const key = producedWatchKey(address.space, address.id);
    let watchers = this.#producedWatchers.get(key);
    if (watchers === undefined) {
      watchers = new Set();
      this.#producedWatchers.set(key, watchers);
    }
    watchers.add(wake);
    return () => {
      const current = this.#producedWatchers.get(key);
      current?.delete(wake);
      if (current?.size === 0) this.#producedWatchers.delete(key);
    };
  }

  /** Wakes, once, the watchers of every document among `entities`
   * (`watchProducedDocument()`). */
  #wakeProducedWatchers(entities: Iterable<SpaceScopeAndURI>): void {
    if (this.#producedWatchers.size === 0) return;
    for (const entity of entities) {
      // An entity key is `<space>/<scope>/<id>` (`entityNameKey()`).
      const [space, , ...id] = entity.split("/");
      const key = producedWatchKey(space, id.join("/"));
      const watchers = this.#producedWatchers.get(key);
      if (watchers === undefined) continue;
      this.#producedWatchers.delete(key);
      for (const wake of watchers) wake();
    }
  }

  /**
   * Notes what the run of `action` at the instance `run` found of the
   * scoped instances it read (`SchedulerActionRunState.noteUnproducedRead`).
   */
  #noteUnproducedRead(
    action: Action,
    run: ScopeKey,
    read: UnproducedRead | undefined,
  ): void {
    let reads = this.#unproducedReads.get(action);
    if (read === undefined) {
      if (reads?.delete(run) !== true) return;
      if (reads.size === 0) this.#unproducedReads.delete(action);
    } else {
      if (reads === undefined) {
        reads = new Map();
        this.#unproducedReads.set(action, reads);
      }
      const known = reads.get(run);
      if (
        known !== undefined && known.id === read.id &&
        known.scopeKey === read.scopeKey && known.space === read.space
      ) return;
      reads.set(run, read);
    }
    this.#unproducedReadsGeneration += 1;
  }

  /**
   * The reads for which a served run is withdrawn and waiting: each of a
   * scoped instance that a writer registered here owes and has not
   * produced for the run's identity. A serving loop demands those
   * instances, so that the writer runs for them.
   */
  unproducedReads(): UnproducedRead[] {
    return [...this.#unproducedReads.values()].flatMap((reads) => [
      ...reads.values(),
    ]);
  }

  /** A count that moves whenever what `unproducedReads()` returns does. */
  get unproducedReadsGeneration(): number {
    return this.#unproducedReadsGeneration;
  }

  /** Notes that `action` finished a run that was not withdrawn, waking the
   * watchers of the documents it writes. */
  #noteProduced(action: Action): void {
    const entities = this.#writeIndex.actionWriteEntities.get(action);
    if (entities !== undefined) this.#wakeProducedWatchers(entities);
  }

  /**
   * The key of `address`'s instance, as the run `tx` carries reads it, when
   * some writer that owes it (`owesScopedInstance()`) will run for it
   * (`#willRunForInstance()`); undefined when none will. A writer nothing
   * demands stays dormant, and one that has run stays clean until an input
   * changes, so neither is coming to produce the instance, and a served event
   * waiting on it would wait for nothing.
   */
  comingOwedScopedInstance(
    address: Pick<IMemorySpaceAddress, "space" | "id" | "scope">,
    tx: IExtendedStorageTransaction,
  ): ScopeKey | undefined {
    const { owing, instance } = this.#owingWriters(address, tx);
    return instance !== undefined &&
        owing.some((writer) => this.#willRunForInstance(writer, instance))
      ? instance
      : undefined;
  }

  /**
   * The writers registered here, other than the one `tx` runs, that declare a
   * write to some instance of `address`'s document, at any scope, and have not
   * produced the instance `tx` reads (`#hasProducedInstance()`), with that
   * instance's key: `address`'s scope resolved against the run identity of
   * `tx`.
   *
   * The lookup spans every scope because the write index keys a derivation by
   * its declared scope, while a JavaScript derivation writes its output at the
   * scope its reads narrowed to: a user instance of an output declared at
   * space scope has a writer indexed only at space scope.
   */
  #owingWriters(
    address: Pick<IMemorySpaceAddress, "space" | "id" | "scope">,
    tx: IExtendedStorageTransaction,
  ): { owing: Action[]; instance: ScopeKey | undefined } {
    const reader = tx.tx.sourceAction;
    const identity = waveRunContextOf(tx)?.scopeKeyIdentity ??
      this.runtime.scopeKeyIdentity;
    let instance: ScopeKey | undefined;
    try {
      instance = resolveScopeKey(address.scope, identity);
    } catch {
      // An identity that cannot name the instance (a sessionless one read
      // at session scope) names none any writer has produced.
    }
    const owing: Action[] = [];
    for (const scope of ["space", "user", "session"] as const) {
      const writers = this.#writeIndex.writersByEntity.get(
        entityNameKey({ ...address, scope }),
      );
      for (const writer of writers ?? []) {
        if (
          writer !== reader && !owing.includes(writer) &&
          !this.#hasProducedInstance(writer, instance)
        ) {
          owing.push(writer);
        }
      }
    }
    return { owing, instance };
  }

  /**
   * Whether `action` will run for the instance keyed `instance`. It must be
   * live, a materializer, or pending, which is what has the scheduler queue
   * it. On a node that is not fanned out it must also be invalid or never
   * have run. On a fanned-out node, whose dirtiness is per instance, the
   * instance must instead not be current (`fanOut.clean`), and be one its
   * current demanders produce (`fanOutInstances()`, as `runSchedulerAction()`
   * asks): the run supply runs no other, so a principal nothing demands this
   * node for gets no run of it.
   */
  #willRunForInstance(action: Action, instance: ScopeKey): boolean {
    const queued = this.#isLiveAction(action) ||
      this.#materializers.isMaterializer(action) ||
      this.#pending.has(action);
    if (!queued) return false;
    const fanOut = this.#nodes.get(action)?.fanOut;
    if (fanOut === undefined) return this.#isInvalidAction(action);
    if (fanOut.clean.has(instance)) return false;
    const observation = (action as Partial<TelemetryAnnotations>)
      .schedulerObservationIdentity;
    const roots = observation?.demandRootIds ??
      (observation?.pieceRootId !== undefined
        ? [observation.pieceRootId]
        : undefined);
    if (roots === undefined) return false;
    const demanders = this.runtime.serverRunDemandersFor(roots) ?? [];
    const writtenIds = new Set(
      (this.#writeIndex.getSchedulingWrites(action) ?? []).map((write) =>
        write.id
      ),
    );
    return fanOutInstances(
      fanOut,
      demanders,
      this.runtime.serverRunSessionDemandTestFor(roots, writtenIds),
    ).some((candidate) => candidate.key === instance);
  }

  /**
   * Whether `action` has produced the instance keyed `instance`: it is a
   * JavaScript derivation, and a run of it finished without being withdrawn,
   * for that instance on a fanned-out node and at all on any other. A
   * JavaScript derivation writes its whole result in its run, so a run that
   * left the instance absent produced that absence. A builtin can write its
   * output after its run returns, as a list coordinator does once its element
   * setups complete, so a finished run of one shows nothing about whether it
   * has produced the instance. And a fanned-out node's run for another
   * instance, such as its space-keyed probe before it learned to narrow,
   * produced that instance and not this one.
   */
  #hasProducedInstance(
    action: Action,
    instance: ScopeKey | undefined,
  ): boolean {
    if (
      (action as Partial<TelemetryAnnotations>).module?.type !== "javascript"
    ) {
      return false;
    }
    const node = this.#nodes.get(action);
    if (node?.fanOut === undefined) return node?.produced === true;
    return instance !== undefined &&
      node.fanOut.instances.get(instance)?.produced === true;
  }

  /**
   * Returns whether an action is registered as an effect.
   */
  isEffect(action: Action): boolean {
    return this.#nodes.effects.has(action);
  }

  /**
   * Returns whether an action is registered as a computation.
   */
  isComputation(action: Action): boolean {
    return this.#nodes.computations.has(action);
  }

  /**
   * Returns whether an action is marked as dirty.
   */
  isDirty(action: Action): boolean {
    return this.#isInvalidAction(action);
  }

  /**
   * Returns the set of actions that depend on this action's output.
   */
  getDependents(action: Action): Set<Action> {
    return this.#dependents.get(action) ?? new Set();
  }

  /** Applies negotiated eligibility, replica coverage, and local producer currency. */
  prepareViewAction(
    tx: IExtendedStorageTransaction,
    action: Action | EventHandler,
  ): void {
    const metadata = action as Partial<TelemetryAnnotations>;
    const piece = metadata.viewPiece;
    const id = metadata.viewNodeId;
    if (piece === undefined || id === undefined) return;
    if (
      metadata.viewLocalOnly !== true &&
      (!this.runtime.viewScopedReplicationRequested ||
        !this.runtime.viewReplication.active(piece.space))
    ) return;
    const views = this.runtime.viewReplication;
    const generation = views.version(piece.space);
    const producers = this.#viewNodes(piece.space);
    if (!usesLocalReads(tx)) {
      restrictToLocalReads(tx.tx, () => {
        const producerCurrent = views.createProducerCheck(
          piece.space,
          (candidate) =>
            this.#viewActionCurrent(producers.get(candidate)?.action),
          (dependency) => recordLocalReadWake(tx, dependency),
        );
        return (address) => {
          if (
            views.version(piece.space) !== generation ||
            !views.eligible(piece.space, id) || !views.permits(address)
          ) return false;
          for (const producer of views.producers(address)) {
            if (producer === id) continue;
            if (!producerCurrent(producer)) return false;
          }
          const writers = this.#writeIndex.writersByEntity.get(
            entityNameKey(address),
          );
          for (const writer of writers ?? []) {
            if (writer === action) continue;
            const writerId =
              (writer as Partial<TelemetryAnnotations>).viewNodeId;
            if (writerId === undefined) continue;
            const node = this.#nodes.get(writer);
            if (
              !this.#viewActionCurrent(node?.action) &&
              readsOverlapWrites(
                [address],
                [],
                this.getMightWrite(writer) ?? [],
              ) &&
              !producerCurrent(writerId)
            ) return false;
          }
          return true;
        };
      });
    }
    requireLocalReadCondition(
      tx.tx,
      toMemorySpaceAddress(piece),
      () =>
        views.version(piece.space) === generation &&
        views.eligible(piece.space, id) && views.pieceCurrent(piece),
    );
  }

  /**
   * The space's active view nodes by node id, indexed again only after a node
   * joins or leaves the active set.
   */
  #viewNodes(space: MemorySpace): ReadonlyMap<string, SchedulerNode> {
    if (this.#viewNodeIndex?.membership !== this.#nodes.membership) {
      const bySpace = new Map<MemorySpace, Map<string, SchedulerNode>>();
      for (const node of this.#nodes.nodes()) {
        const annotated = node.action as Partial<TelemetryAnnotations>;
        const nodeSpace = annotated.viewPiece?.space;
        if (nodeSpace === undefined || annotated.viewNodeId === undefined) {
          continue;
        }
        let nodes = bySpace.get(nodeSpace);
        if (nodes === undefined) bySpace.set(nodeSpace, nodes = new Map());
        nodes.set(annotated.viewNodeId, node);
      }
      this.#viewNodeIndex = { membership: this.#nodes.membership, bySpace };
    }
    return this.#viewNodeIndex.bySpace.get(space) ?? new Map();
  }

  /** A local producer is current only after a successful completed attempt. */
  #viewActionCurrent(action: Action | undefined): boolean {
    if (action === undefined || this.#viewRunning.has(action)) return false;
    const node = this.#nodes.get(action);
    const outcome = this.#viewOutcomes.get(action)?.get("*");
    return node?.status === "clean" && outcome?.settled === true &&
      outcome.registration === node.registrationToken;
  }

  /** Collects server currency only for negotiated view computations. */
  #initialViewDependencies(
    action: Action,
    identity: string,
    pass?: ViewProofPass,
  ): ReactivityLog | undefined {
    const { viewPiece, viewNodeId, viewLocalOnly } = action as Partial<
      TelemetryAnnotations
    >;
    if (
      !this.runtime.viewScopedReplicationRequested || viewLocalOnly !== true ||
      viewPiece === undefined || viewNodeId === undefined
    ) return undefined;
    return this.runtime.viewReplication.initialViewDependencies(
      viewPiece,
      viewNodeId,
      identity,
      pass,
    );
  }

  /** Rechecks adopted evidence and parked work when plans or coverage change. */
  wakeViewReplication(
    space: MemorySpace,
    { parked = true }: { parked?: boolean } = {},
  ): void {
    // Nothing the loop does changes the replica or the plans, so every
    // adopted node's proof shares what an earlier node's proved.
    const pass = this.runtime.viewReplication.createProofPass();
    for (const node of this.#nodes.nodes()) {
      const metadata = node.action as Partial<TelemetryAnnotations>;
      if (metadata.viewPiece?.space !== space) continue;
      if (node.adoptedViewIdentity !== undefined) {
        const log = this.#initialViewDependencies(
          node.action,
          node.adoptedViewIdentity,
          pass,
        );
        // A proof that observed what the node's last one did leaves the
        // dependencies and write surface that proof installed as they stand.
        if (
          log !== undefined && node.adoptedViewDependencies !== undefined &&
          sameReactivityLog(node.adoptedViewDependencies, log)
        ) continue;
        if (log !== undefined) {
          const writes = sortAndCompactPaths([
            ...resolveRegistrationSurface(node.action, log),
            ...log.writes,
          ]);
          this.#writeIndex.setSurface(node.action, writes);
          for (const dependent of [...this.getDependents(node.action)]) {
            const dependencies = this.#dependencies.get(dependent);
            if (dependencies !== undefined) {
              updateDependentEdgesForLog(
                this.#dependencyGraphState,
                dependent,
                dependencies,
              );
            }
          }
          registerDependentsForWriterSurface(
            this.#dependencyGraphState,
            node.action,
            writes,
          );
          this.resubscribe(node.action, log);
          if (node.adoptedViewIdentity !== undefined) {
            node.adoptedViewDependencies = log;
          }
          continue;
        }
      } else if (!parked || node.status !== "unavailable") continue;
      this.#markActionInvalid(node.action);
      this.#pending.add(node.action);
    }
    this.queueExecution();
  }

  /** Wakes blocked consumers even when a successful producer kept the same value. */
  noteViewActionCurrent(action: Action): void {
    if (
      !this.runtime.viewScopedReplicationRequested ||
      this.#nodes.get(action)?.status !== "clean"
    ) return;
    let woke = false;
    for (const dependent of this.getDependents(action)) {
      if (this.#nodes.get(dependent)?.status !== "unavailable") continue;
      this.#markActionInvalid(dependent);
      this.#pending.add(dependent);
      woke = true;
    }
    if (woke) this.queueExecution();
  }

  /** Revokes authority evidence while the next invocation is unresolved. */
  beginViewAction(action: Action): void {
    // The action stops being a current producer here, which a validation
    // made before may have counted on.
    endLocalReadValidationStretch();
    const node = this.#nodes.get(action);
    if (node !== undefined) {
      node.adoptedViewIdentity = undefined;
      node.adoptedViewDependencies = undefined;
    }
    const metadata = action as Partial<TelemetryAnnotations>;
    if (
      metadata.viewNodeId !== undefined &&
      (this.runtime.servingPosture ||
        this.runtime.viewScopedReplicationRequested ||
        (metadata.viewPiece !== undefined &&
          this.#viewConsumers.has(metadata.viewPiece.space)))
    ) this.#viewRunning.add(action);
  }

  /** Records authored outcomes after their transaction and wave become durable. */
  recordViewActionOutcome(
    action: Action,
    tx: IExtendedStorageTransaction,
    log: ReactivityLog,
    succeeded: boolean,
    commit: ReturnType<IExtendedStorageTransaction["commit"]>["settled"],
    failure?: unknown,
  ): void {
    if (!this.#viewRunning.delete(action)) return;
    const node = this.#nodes.get(action);
    if (
      node === undefined ||
      (action as Partial<TelemetryAnnotations>).viewNodeId === undefined
    ) return;
    const identity = waveRunContextOf(tx)?.scopeKeyIdentity ??
      this.runtime.scopeKeyIdentity;
    const key = node.fanOut === undefined
      ? "*"
      : keyAtRatchet(node.fanOut, identity);
    if (key === undefined) return;
    let outcomes = this.#viewOutcomes.get(action);
    if (outcomes === undefined) {
      this.#viewOutcomes.set(action, outcomes = new Map());
    }
    const metadata = action as Partial<TelemetryAnnotations>;
    const error = succeeded
      ? undefined
      : failure instanceof Error
      ? failure as ErrorWithContext
      : new Error(String(failure)) as ErrorWithContext;
    const outcome = {
      log,
      settled: false,
      confirmed: false,
      registration: node.registrationToken,
      ...(error !== undefined && metadata.viewPiece !== undefined
        ? {
          error: {
            nodeId: metadata.viewNodeId!,
            pieceId: metadata.viewPiece.id,
            message: error.message,
            ...(error.stack === undefined ? {} : { stack: error.stack }),
            ...(error.patternId === undefined
              ? {}
              : { patternId: error.patternId }),
            ...(error.spellId === undefined ? {} : { spellId: error.spellId }),
          },
        }
        : {}),
    };
    outcomes.set(key, outcome);
    void commit.then(async (result) => {
      if (result.error !== undefined) return;
      const settlement = waveSettlementOf(tx);
      if (settlement !== undefined && (await settlement).error !== undefined) {
        return;
      }
      if (
        outcomes.get(key) === outcome &&
        node.registrationToken === outcome.registration
      ) {
        outcome.confirmed = true;
        outcome.settled = succeeded;
      }
    }).catch(() => {});
  }

  /** Retains observations only for sessions with live renderer demand. */
  setViewConsumers(
    space: MemorySpace,
    identities: readonly ScopeKeyIdentity[],
  ): void {
    const keys = new Set(
      identities.map((identity) =>
        `${identity.principal ?? ""}\0${identity.sessionId ?? ""}`
      ),
    );
    if (keys.size === 0) this.#viewConsumers.delete(space);
    else this.#viewConsumers.set(space, keys);
    for (const [, registered] of this.#eventHandlers) {
      for (const handler of eventHandlerImplementations(registered)) {
        if (
          (handler as Partial<TelemetryAnnotations>).viewPiece?.space !== space
        ) continue;
        const logs = this.#viewHandlerLogs.get(handler);
        for (const key of logs?.keys() ?? []) {
          if (!keys.has(key)) logs!.delete(key);
        }
      }
    }
  }

  /** Records handler reads until publication prunes inactive viewing identities. */
  recordViewHandlerLog(
    handler: EventHandler,
    identity: ScopeKeyIdentity,
    log: ReactivityLog,
  ): void {
    const space = (handler as Partial<TelemetryAnnotations>).viewPiece?.space;
    const key = `${identity.principal ?? ""}\0${identity.sessionId ?? ""}`;
    if (space === undefined) return;
    let logs = this.#viewHandlerLogs.get(handler);
    if (logs === undefined) {
      this.#viewHandlerLogs.set(handler, logs = new Map());
    }
    logs.set(key, log);
  }

  /**
   * Observed reads for a viewing session; per-instance logs never cross identities.
   * Logs and write surfaces are replaced when observations change. Callers retain
   * those identities to detect changes and must not mutate the returned records.
   */
  viewExecutionNodes(
    space: MemorySpace,
    identity: ScopeKeyIdentity,
  ): ViewExecutionNode[] {
    const result: ViewExecutionNode[] = [];
    for (const node of this.#nodes.nodes()) {
      const annotated = node.action as Partial<TelemetryAnnotations>;
      if (
        annotated.viewPiece?.space !== space ||
        annotated.viewNodeId === undefined
      ) continue;
      const instanceKey = node.fanOut === undefined
        ? undefined
        : keyAtRatchet(node.fanOut, identity);
      const outcome = this.#viewOutcomes.get(node.action)?.get(
        instanceKey ?? "*",
      );
      const log = node.fanOut === undefined
        ? outcome?.log ?? this.#dependencies.get(node.action)
        : instanceKey === undefined
        ? undefined
        : node.fanOut.instances.get(instanceKey)?.log;
      if (log === undefined) continue;
      const outcomeCurrent = !this.#viewRunning.has(node.action) &&
        outcome?.registration === node.registrationToken &&
        node.status === "clean" &&
        (node.fanOut === undefined ||
          (instanceKey !== undefined && node.fanOut.clean.has(instanceKey)));
      result.push({
        id: annotated.viewNodeId,
        piece: annotated.viewPiece,
        kind: annotated.module?.type === "javascript"
          ? "computation"
          : "boundary",
        current: outcomeCurrent && outcome?.settled === true,
        ...(outcomeCurrent && outcome?.confirmed && outcome.error !== undefined
          ? { error: outcome.error }
          : {}),
        log,
        writes: this.getMightWrite(node.action) ?? log.writes,
      });
    }
    let selectionTx: IExtendedStorageTransaction | undefined;
    try {
      for (const [stream, registered] of this.#eventHandlers) {
        if (stream.space !== space) continue;
        if (selectionTx === undefined) {
          selectionTx = this.runtime.readTx();
          selectionTx.tx.scopeKeyIdentity = identity;
        }
        const handler = selectEventImplementation(registered, selectionTx);
        if (handler === undefined) continue;
        const annotated = handler as Partial<TelemetryAnnotations>;
        if (
          annotated.viewPiece?.space !== space ||
          annotated.viewNodeId === undefined
        ) continue;
        const log = this.#viewHandlerLogs.get(handler)?.get(
          `${identity.principal ?? ""}\0${identity.sessionId ?? ""}`,
        );
        if (log === undefined) continue;
        result.push({
          id: annotated.viewNodeId,
          piece: annotated.viewPiece,
          kind: "handler",
          stream,
          log,
          writes: log.writes,
        });
      }
    } finally {
      selectionTx?.clearReadOnly?.();
      selectionTx?.abort("view handler selection complete");
    }
    return result;
  }

  /**
   * Returns a snapshot of the current dependency graph for visualization.
   * Uses getActionId for the identifier (includes code location).
   */
  getGraphSnapshot(): SchedulerGraphSnapshot {
    return buildSchedulerGraphSnapshot(this.#graphSnapshotState);
  }

  /** The sizes of the scheduler's live tables, read without walking them. */
  getSizes(): SchedulerSizes {
    return {
      nodes: this.#nodes.activeCount,
      invalidNodes: this.#nodes.invalidCount,
      eventQueue: this.#eventQueue.length,
      pendingActions: this.#pending.size,
      backgroundTasks: this.#backgroundTasks.size,
      actionStats: this.#actionStats.size,
    };
  }

  //
  // Push-triggered filtering
  //

  /**
   * Returns the action's static write surface.
   */
  getMightWrite(action: Action): IMemorySpaceAddress[] | undefined {
    return this.#writeIndex.getSchedulingWrites(action);
  }

  //
  // Compute time tracking for cycle-aware scheduling
  //

  /**
   * Returns the execution statistics for an action, if available.
   * Useful for diagnostics and determining cycle convergence strategy.
   * Accepts either an Action or an action ID string.
   */
  getActionStats(action: Action | string): ActionStats | undefined {
    return getActionStatsFromState(this.#actionTimingState, action);
  }

  /**
   * Returns filter statistics for the current/last execution cycle.
   */
  getFilterStats(): { filtered: number; executed: number } {
    return { ...this.#filterStats };
  }

  /**
   * Resets filter statistics.
   */
  resetFilterStats(): void {
    this.#filterStats.filtered = 0;
    this.#filterStats.executed = 0;
  }

  /** Enables or disables per-action read accounting for subsequent runs. */
  setReadStatsEnabled(
    enabled: boolean,
    options: { attempts?: boolean } = {},
  ): void {
    this.#collectReadStats = enabled;
    this.#readAttemptAccountingEnabled = enabled && options.attempts === true;
  }

  /** Starts opt-in accounting for a transaction outside a reactive body. */
  beginReadAttempt(
    tx: IExtendedStorageTransaction,
    kind:
      | "event"
      | "presync"
      | "preflight"
      | "initialization"
      | "editWithRetry",
    actionId?: string,
  ): void {
    if (!this.#readAttemptAccountingEnabled) return;
    startReadStats(tx, (reads) => {
      this.runtime.telemetry.submit({
        type: "scheduler.read-attempt",
        kind,
        actionId,
        reads,
      });
    });
  }

  /**
   * Enables collection of per-iteration settle stats during `#execute()`.
   * Call this once before running patterns to opt in to the overhead.
   */
  enableSettleStats(): void {
    this.setSettleStatsEnabled(true);
  }

  /**
   * Enables or disables collection of per-iteration settle stats during `#execute()`.
   * Disabling also clears the last collected stats to avoid outdated reads.
   */
  setSettleStatsEnabled(enabled: boolean): void {
    this.#collectSettleStats = enabled;
    if (!enabled) {
      this.#lastSettleStats = null;
      this.#settleStatsHistory = [];
    }
  }

  /**
   * Returns settle stats from the last `#execute()` call, or null if not enabled/collected.
   */
  getSettleStats(): SettleStats | null {
    return this.#lastSettleStats;
  }

  /**
   * Returns recent settle stats history from `#execute()` calls, oldest first.
   */
  getSettleStatsHistory(): SettleStatsHistoryEntry[] {
    return [...this.#settleStatsHistory];
  }

  /**
   * Enables or disables collection of exact action-run history.
   * Disabling clears the current ring buffer to avoid outdated reads.
   */
  setActionRunTraceEnabled(enabled: boolean): void {
    this.#collectActionRunTrace = enabled;
    if (!enabled) {
      this.#actionRunTrace.length = 0;
    }
  }

  /**
   * Returns recent exact action-run history, oldest first.
   */
  getActionRunTrace(): ActionRunTraceEntry[] {
    return [...this.#actionRunTrace];
  }

  /**
   * Enables or disables collection of structured trigger-trace entries.
   * Disabling clears the current ring buffer to avoid outdated reads.
   */
  setTriggerTraceEnabled(enabled: boolean): void {
    this.#collectTriggerTrace = enabled;
    if (!enabled) {
      this.#triggerTrace = [];
    }
  }

  /**
   * Returns recent structured trigger-trace entries, oldest first.
   */
  getTriggerTrace(): TriggerTraceEntry[] {
    return [...this.#triggerTrace];
  }

  //
  // Non-settling detection API
  //

  /**
   * Returns whether the scheduler has detected a non-settling condition.
   * This means `#execute()` is consuming a high fraction of wall-clock time,
   * indicating the system is churning.
   */
  isNonSettling(): boolean {
    return this.#settlingTracker.nonSettlingDetected;
  }

  /**
   * Enables or disables automatic triggering of diagnosis when non-settling
   * is detected. Off by default.
   */
  setAutoTriggerDiagnosis(enabled: boolean): void {
    this.#autoTriggerDiagnosis = enabled;
  }

  /**
   * Runs a diagnosis for the specified duration and returns the result.
   * This is the main entry point for external callers (IPC, console).
   */
  runDiagnosis(durationMs = 5000): Promise<SchedulerDiagnosisResult> {
    return runSchedulerDiagnosis(this.#diagnosisControlState, durationMs);
  }

  //
  // Inline idempotency check mode
  //

  enableIdempotencyCheck(): void {
    this.#idempotencyCheckMode = true;
    this.#idempotencyViolations.length = 0;
    this.queueExecution();
  }

  disableIdempotencyCheck(): void {
    this.#idempotencyCheckMode = false;
  }

  getIdempotencyViolations(): NonIdempotentReport[] {
    return [...this.#idempotencyViolations];
  }

  /**
   * Checks all computations for idempotency by enabling inline mode
   * and force-running each computation through run(). Each run()
   * automatically gets a second synchronous run for comparison.
   */
  async runIdempotencyCheck(): Promise<SchedulerDiagnosisResult> {
    return await runSchedulerIdempotencyCheck(this.#diagnosisControlState);
  }

  /**
   * Clean up all pending timers and resources.
   * Should be called when the scheduler is being torn down.
   */
  dispose(): void {
    // A storage manager outliving this scheduler keeps every subscriber it was
    // given, and each holds its scheduler reachable. The subscription does not
    // retire itself: its `next` returns `{ done: false }` unconditionally, and
    // `{ done: true }` is the only self-cancelling answer the contract has.
    // `unsubscribe` is optional on the capability, so a manager without one is
    // left as it was rather than crashing a disposal.
    this.runtime.storageManager.unsubscribe?.(this.#storageSubscription);
    this.endPieceStartWaits();
    this.endPatternChangeWaits();
    this.#headEventLoadPark = null;
    this.#headEventLoadParkHistory = null;
    this.#disposed = true;
    for (const record of this.#nodes.nodes()) {
      record.cancelLocalReadWake?.();
      record.cancelLocalReadWake = undefined;
    }
    this.#gates.cancelWake();
    this.#queuedPass?.cancel();
    this.#queuedPass = null;
    this.#triggerIndex.clear();
    this.#wakeShaper.dispose();
    // Release waiters already parked when dispose arrived. The disposed check
    // in `#quiescenceBlocker()` covers idle() calls made AFTER this point; it
    // cannot reach these, and nothing else will — `#execute()` is the only
    // other drain and it is now a no-op. Same contract the wake shaper's own
    // dispose keeps for its drain waiters, one line up. Drained in place
    // rather than by reassigning the field: createExecuteContinuationState()
    // hands this exact array out, so a swap would leave any live continuation
    // state draining the detached one.
    //
    // Routed back through waitForQuiescence rather than resolved here, because
    // dispose does NOT cancel a run already under way — `#execute()` tests
    // `#disposed` only on entry. Every parking branch is reached with
    // `runningPromise` unset, so a waiter parked while execution was merely
    // SCHEDULED is still parked once the run begins; resolving it directly
    // would report quiescence with an action, and its commit, still going. The
    // re-check waits on that promise and only then reaches the disposed check,
    // which is exactly the guarantee the check documents. It cannot re-park:
    // the disposed check comes before every blocker that pushes to this list.
    const parked = this.#idlePromises.splice(0);
    if (parked.length > 0) {
      this.#waitForQuiescence(false).then(() => {
        for (const resolve of parked) resolve();
      });
    }
    // Clean up diagnosis state
    if (this.#diagnosisTimeout) {
      clearTimeout(this.#diagnosisTimeout);
      this.#diagnosisTimeout = null;
    }
    this.#diagnosisEnabled = false;
  }

  //
  // Execution orchestration
  //

  #handleError(error: Error, action: any, eventId?: string) {
    handleSchedulerError(
      {
        errorHandlers: this.#errorHandlers,
        parseStack: (stack) => this.runtime.harness.parseStack(stack),
      },
      error,
      action,
      eventId,
    );
  }

  /** Runs one scheduler pass. */
  async #execute(): Promise<void> {
    if (this.#disposed) return;
    logger.timeStart("scheduler", "execute");
    // Each execute pass starts in a fresh macrotask (armTurn): restart
    // the serving posture's yield slice so idle time between passes never
    // reads as spent work (stage C tuning T3).
    this.#cooperativeYield?.noteMacrotaskBoundary();

    // In case a directly invoked `run` is still running, wait for it to finish.
    if (this.runningPromise) await this.runningPromise;

    this.#beginExecuteCycle();
    const deferredBefore = this.#settleDeferredForLoadPark;
    const { eventBlockingDeps, dispatched } = await this
      .#processExecuteEventPhases();
    // Under the serving posture a head waiting on loads, parked on its
    // closure's by the preflight or held for its handler's input presync,
    // behind events this pass dispatched, ends the pass without its settle:
    // the pass the wait's end queues dispatches it and settles behind it,
    // so the derivations the events before it invalidated run once behind
    // all of them rather than once per parked event. That is the trade: the
    // scheduler is not idle while the head is parked, and a serving cycle
    // whose flush deadline comes first commits the handlers' writes a wave
    // ahead of the derivations over them (events.md §2). A head that parks
    // again before this pass dispatched anything keeps a settle the previous
    // pass deferred waiting with it; one that parks with no batch ahead of it
    // lets the settle run. Every pass while the park holds defers, whatever
    // asked for it, so a write from elsewhere waits for the park's end too,
    // which a park reaches when its loads settle or fail: what invalidates
    // between passes is mostly the park's own loads and the batch's commits,
    // whose derivations the deferral exists to run once.
    this.#settleDeferredForLoadPark = this.runtime.servingPosture === true &&
      (dispatched > 0 || deferredBefore) && eventBlockingDeps.size === 0 &&
      this.#hasLoadWaitingHeadEvent();
    if (this.#settleDeferredForLoadPark) {
      this.#recordExecuteEndTelemetry();
      this.#applyExecuteContinuation();
      logger.timeEnd("scheduler", "execute");
      return;
    }
    const initialSeeds = this.#buildInitialExecuteSeeds(eventBlockingDeps);

    const settleResult = await this.#runSettleLoop(initialSeeds);
    this.#recordBudgetBackoffTelemetry(settleResult);
    this.#recordExecuteEndTelemetry();
    this.#applyExecuteContinuation();
    logger.timeEnd("scheduler", "execute");
  }

  #beginExecuteCycle(): void {
    this.#activePassId = ++this.#passCounter;
    this.#provisionalDemandThisPass.clear();
    for (const record of this.#nodes.nodes()) {
      record.passRuns = 0;
    }

    // Non-settling heuristic: record `#execute()` start
    markExecuteStart(this.#settlingTracker);
  }

  /**
   * The pass's event phases. A pass takes one event, the queue's head, and
   * then settles the derivations it demands. Under the serving posture it
   * takes every event that is ready behind it as well, running their
   * handlers back to back before the one settle: the derivations those
   * handlers invalidate run once over all of them rather than once per
   * event, which is the batching a wave of several events is for. A
   * handler's own inputs stay current either way, since the preflight ahead
   * of each dispatch recomputes an invalid input the handler reads, and an
   * event the preflight holds for such a dependency ends the phases, so the
   * settle runs it. The run stops at an event that is not ready, at the
   * events the pass began with, and at a phase that left its head in place.
   * Returns the dependencies those events wait on and how many handlers the
   * phases ran: a head they dropped or deferred instead is not counted.
   */
  async #processExecuteEventPhases(): Promise<{
    eventBlockingDeps: Set<Action>;
    dispatched: number;
  }> {
    const eventBlockingDeps = new Set<Action>();
    let remaining = this.#eventQueue.length;
    const runsBefore = this.#eventHandlerRuns;
    while (true) {
      const head = this.#eventQueue[0];
      const deps = await this.#processExecuteEventPhase();
      for (const dep of deps) eventBlockingDeps.add(dep);
      if (
        !this.runtime.servingPosture || deps.size > 0 || head === undefined ||
        this.#eventQueue[0] === head
      ) break;
      if (--remaining <= 0 || this.#eventQueue.length === 0) break;
    }
    return {
      eventBlockingDeps,
      dispatched: this.#eventHandlerRuns - runsBefore,
    };
  }

  async #processExecuteEventPhase(): Promise<Set<Action>> {
    // Track dirty dependencies that block events - these must be added to workSet
    const eventBlockingDeps = new Set<Action>();
    this.#eventPassDemandRefresh = undefined;

    logger.timeStart("scheduler", "execute", "event");
    try {
      await processPullQueuedEventDuringExecute(
        this.#eventExecutionState,
        eventBlockingDeps,
      );
      return eventBlockingDeps;
    } finally {
      logger.timeEnd("scheduler", "execute", "event");
    }
  }

  #buildInitialExecuteSeeds(
    eventBlockingDeps: Iterable<Action>,
  ): Set<Action> {
    // Capture the head event's transient demand roots for this settle pass.
    return buildPullInitialSeeds({
      eventBlockingDeps,
    });
  }

  async #runSettleLoop(
    initialSeeds: ReadonlySet<Action>,
  ): Promise<SchedulerSettleResult> {
    const settleResult = await runPullSchedulerSettleLoop(
      this.#settleLoopState,
      initialSeeds,
    );

    if (settleResult.settleStats) {
      this.#lastSettleStats = settleResult.settleStats;
      pushBoundedHistory(
        this.#settleStatsHistory,
        { recordedAt: performance.now(), stats: settleResult.settleStats },
        MAX_SETTLE_STATS_HISTORY,
      );
    }

    this.runtime.telemetry.submit({
      type: "scheduler.settle",
      durationMs: settleResult.settleDurationMs,
      iterations: settleResult.iterationsRun,
      settledEarly: settleResult.settledEarly,
      seedCount: initialSeeds.size,
      workSetSize: settleResult.workSetSize,
    });

    this.#clearProvisionalDemandAtPassEnd();
    this.#clearBackoffForCleanNodes();
    this.#activePassId = undefined;

    return settleResult;
  }

  #applyExecuteContinuation(): void {
    applyPullExecuteContinuation(this.#executeContinuationState);
  }

  #recordBudgetBackoffTelemetry(
    settleResult: SchedulerSettleResult,
  ): void {
    if (!settleResult.backoffApplied) return;

    const deferredActions = this.#describeDeferredActions(
      settleResult.backoffActions,
    );
    this.runtime.telemetry.submit({
      type: "scheduler.non-settling",
      ...summarizeNonSettlingWindow(this.#settlingTracker),
      deferredActions,
      deferredActionCount: settleResult.backoffActions.length,
    });

    // The marker carries every episode; the warning is a latched
    // summary so a permanently non-converging graph does not flood the log.
    if (markNonSettlingEpisode(this.#settlingTracker)) {
      this.#warnNonSettlingActions(
        settleResult.backoffActions,
        deferredActions,
      );
    }
  }

  /**
   * Describes the first few deferred actions: readable label, plus the piece
   * the action serves when its scheduler observation identity says — the
   * attribution a builtin's `raw:` label cannot provide. The identity's
   * pieceId is `<scope>:<id>` of the piece's result cell; the marker carries
   * the id alone, the form consumers compare against.
   */
  #describeDeferredActions(
    actions: readonly Action[],
  ): NonSettlingDeferredAction[] {
    const maxListedActions = 10;
    return actions.slice(0, maxListedActions).map((action) => {
      const actionId = this.#getActionId(action);
      const info = getSchedulerActionTelemetryInfo(action);
      const readableName = info?.moduleName ?? info?.patternName;
      const label = readableName && readableName !== actionId
        ? `${readableName} (${actionId})`
        : actionId;
      const identity = (action as Partial<TelemetryAnnotations>)
        .schedulerObservationIdentity;
      // `pieceRootId` is the raw result-cell id; `pieceId` prefixes it with a
      // scope KEY, and `user:`/`session:` keys carry their own colons, so
      // slicing at the first one misattributes a scoped piece.
      const rootId = identity?.pieceRootId;
      if (identity === undefined || rootId === undefined) return { label };
      return {
        label,
        pieceId: rootId,
        ...(identity.ownerSpace !== undefined
          ? { space: identity.ownerSpace }
          : {}),
      };
    });
  }

  #warnNonSettlingActions(
    actions: readonly Action[],
    deferredActions: readonly NonSettlingDeferredAction[],
  ): void {
    const labels = deferredActions.map((entry) => entry.label);
    const omittedCount = actions.length - labels.length;
    const actionList = labels.length > 0
      ? labels.join(", ") +
        (omittedCount > 0 ? `, and ${omittedCount} more` : "")
      : "unknown";

    logger.warn("scheduler-non-settling", () => [
      "Reactive graph did not settle within a scheduler pass; " +
      "retrying with backoff. Check for a reactive cycle or non-idempotent " +
      `computation. Actions: ${actionList}. ` +
      "Run commonfabric.detectNonIdempotent() for details.",
    ]);
  }

  #recordExecuteEndTelemetry(): void {
    // Non-settling heuristic: accumulate busy time at end of `#execute()`
    const executeEnd = recordExecuteEnd(this.#settlingTracker);
    if (this.#diagnosisEnabled) {
      this.#diagnosisBusyTime += executeEnd.diagnosisBusyTimeMs;
    }
    if (executeEnd.nonSettlingTelemetry) {
      this.runtime.telemetry.submit({
        type: "scheduler.non-settling",
        ...executeEnd.nonSettlingTelemetry,
      });
      // Auto-trigger diagnosis if enabled
      if (this.#autoTriggerDiagnosis && !this.#diagnosisEnabled) {
        this.#startDiagnosis();
      }
    }
  }

  //
  // Idempotency diagnosis API (Phase 2 + 3)
  //

  /**
   * Starts diagnosis mode: captures read/write values and causal edges.
   * Automatically stops after durationMs.
   */
  #startDiagnosis(durationMs = 5000): void {
    startSchedulerDiagnosis(this.#diagnosisControlState, durationMs);
  }

  /**
   * Updates the reverse dependency graph (dependents map).
   * For each action that writes to paths this action reads, add this action as a dependent.
   */
  #updateDependents(action: Action, log: ReactivityLog): void {
    const actionId = this.#getActionId(action);
    updateDependentEdgesForLog(this.#dependencyGraphState, action, log);

    // Emit telemetry for dependency updates
    this.runtime.telemetry.submit({
      type: "scheduler.dependencies.update",
      actionId,
      reads: [...log.reads, ...log.shallowReads].map((r) =>
        `${r.space}/${r.id}/${r.path.join("/")}`
      ),
      writes: log.writes.map((w) => `${w.space}/${w.id}/${w.path.join("/")}`),
    });
  }

  //
  // State wiring
  //

  /**
   * Wires the state bundles. Kept explicit here so the field declarations do
   * not read like one large object graph.
   */
  #initializeSchedulerState(): void {
    this.#diagnosisControlState = this.#createDiagnosisControlState();
    this.#writeIndex = this.#createWriteIndex();
    this.#eventPreflightDependencyState = this
      .#createEventPreflightDependencyState();
    this.#dependencyGraphState = this.#createDependencyGraphState();
    this.#dependencyUpdateState = this.#createDependencyUpdateState();
    this.#triggerSubscriptionState = this.#createTriggerSubscriptionState();
    this.#storageNotificationState = this.#createStorageNotificationState();
    this.#pendingPullRunnableState = this.#createPendingPullRunnableState();
    this.#dirtyPullRunnableState = this.#createDirtyPullRunnableState();
    this.#dirtyPullRunnableStateWithDebounce = this
      .#createDirtyPullRunnableStateWithDebounce();
    this.#pullSchedulingState = this.#createPullSchedulingState();
    this.#subscriptionState = this.#createSubscriptionState();
    this.#subscribeActionState = this.#createSubscribeActionState();
    this.#unsubscribeState = this.#createUnsubscribeState();
    this.#settleLoopState = this.#createSettleLoopState();
    this.#executeContinuationState = this.#createExecuteContinuationState();
    this.#eventQueueState = this.#createEventQueueState();
    this.#eventExecutionState = this.#createEventExecutionState();
    this.#actionRunState = this.#createActionRunState();
    this.#graphSnapshotState = this.#createGraphSnapshotState();
  }

  #createDiagnosisControlState(): SchedulerDiagnosisControlState {
    return {
      telemetry: this.runtime.telemetry,
      getDiagnosisEnabled: () => this.#diagnosisEnabled,
      setDiagnosisEnabled: (enabled) => {
        this.#diagnosisEnabled = enabled;
      },
      getDiagnosisTimeout: () => this.#diagnosisTimeout,
      setDiagnosisTimeout: (timeout) => {
        this.#diagnosisTimeout = timeout;
      },
      getDiagnosisStartTime: () => this.#diagnosisStartTime,
      setDiagnosisStartTime: (time) => {
        this.#diagnosisStartTime = time;
      },
      getDiagnosisBusyTime: () => this.#diagnosisBusyTime,
      setDiagnosisBusyTime: (time) => {
        this.#diagnosisBusyTime = time;
      },
      getDiagnosisResolve: () => this.#diagnosisResolve,
      setDiagnosisResolve: (resolve) => {
        this.#diagnosisResolve = resolve;
      },
      diagnosisHistory: this.#diagnosisHistory,
      diagnosisNonIdempotent: this.#diagnosisNonIdempotent,
      causalEdges: this.#causalEdges,
      idempotencyViolations: this.#idempotencyViolations,
      computations: this.#nodes.computations,
      setIdempotencyCheckMode: (enabled) => {
        this.#idempotencyCheckMode = enabled;
      },
      runAction: (action) => this.run(action),
    };
  }

  #createWriteIndex(): SchedulerWriteIndex {
    return new SchedulerWriteIndex(() => this.runtime.scopeKeyIdentity);
  }

  #createEventPreflightDependencyState(): EventPreflightDependencyState {
    return {
      scopeKeyIdentity: () => this.runtime.scopeKeyIdentity,
      getTrace: () => this.#eventPreflightTraceContext,
      nodes: this.#nodes,
      pending: this.#pending,
      reverseDependencies: this.#reverseDependencies,
      dependents: this.#dependents,
      dependencies: this.#dependencies,
      writersByEntity: this.#writeIndex.writersByEntity,
      effects: this.#nodes.effects,
      materializerIndex: this.#materializers,
      triggerIndex: this.#triggerIndex,
      getSchedulingWrites: (target) =>
        this.#writeIndex.getSchedulingWrites(target),
      getActionId: (target) => this.#getActionId(target),
    };
  }

  #createDependencyGraphState(): DependencyGraphState {
    return {
      scopeKeyIdentity: () => this.runtime.scopeKeyIdentity,
      triggerIndex: this.#triggerIndex,
      writersByEntity: this.#writeIndex.writersByEntity,
      dependencies: this.#dependencies,
      dependents: this.#dependents,
      reverseDependencies: this.#reverseDependencies,
      nodes: this.#nodes,
      materializerIndex: this.#materializers,
      getSchedulingWrites: (action) =>
        this.#writeIndex.getSchedulingWrites(action),
    };
  }

  #createDependencyUpdateState(): DependencyUpdateState {
    return {
      writeIndex: this.#writeIndex,
      dependencies: this.#dependencies,
    };
  }

  #createTriggerSubscriptionState(): TriggerSubscriptionState {
    return new SchedulerTriggerSubscriptions({
      triggerIndex: this.#triggerIndex,
      cancels: this.#cancels,
      getActionId: (action) => this.#getActionId(action),
      onTriggerUnsubscribe: (actionId, entityCount) => {
        logger.debug("schedule-unsubscribe", () => [
          `Action: ${actionId}`,
          `Entities: ${entityCount}`,
        ]);
      },
    });
  }

  #createStorageNotificationState(): StorageNotificationState {
    return {
      triggerIndex: this.#triggerIndex,
      nodes: this.#nodes,
      getDiagnosisEnabled: () => this.#diagnosisEnabled,
      getCollectTriggerTrace: () => this.#collectTriggerTrace,
      changeGroupToActionId: this.#changeGroupToActionId,
      recordCausalEdge: (edge) => {
        this.#causalEdges.push(edge);
      },
      actionChangeGroups: this.#actionChangeGroups,
      effects: this.#nodes.effects,
      pending: this.#pending,
      getActionId: (target) => this.#getActionId(target),
      recordCellUpdate: (change) =>
        this.runtime.telemetry.submit({
          type: "cell.update",
          change,
        }),
      writersOf: (entity) => this.#writeIndex.writersByEntity.get(entity),
      recordTriggerTrace: (entry) =>
        recordTriggerTraceState({ triggerTrace: this.#triggerTrace }, entry),
      markInvalid: (target, cause) =>
        this.#markAndScheduleInvalidAction(target, cause),
      isInvalid: (target) => this.#isInvalidAction(target),
      materializerIndex: this.#materializers,
      queueExecution: () => this.queueExecution(),
      isRendererInputSource: (source) =>
        source !== undefined && isRendererInputTx(source),
      holdShapedNotification: (groupKey, itemKey, chargeKey, deliver) =>
        this.holdShapedCellNotification(groupKey, itemKey, chargeKey, deliver),
    };
  }

  #createStorageSubscription(): IStorageSubscription {
    return {
      next: (notification: StorageNotification) => {
        this.#processStorageNotification(notification);
        return { done: false };
      },
    };
  }

  #processStorageNotification(notification: StorageNotification): void {
    processStorageNotification(
      this.#storageNotificationState,
      notification,
    );
  }

  #createPendingPullRunnableState(): PendingPullRunnableState {
    return {
      effects: this.#nodes.effects,
      isDemandedPullComputation: (action) =>
        this.#isDemandedPullComputation(action),
      shouldRunFirstPullComputationInDemandContext: (action) =>
        this.#shouldRunFirstPullComputationInDemandContext(action),
    };
  }

  #createDirtyPullRunnableState(): DirtyPullRunnableState {
    return {
      effects: this.#nodes.effects,
      isDemandedPullComputation: (action) =>
        this.#isDemandedPullComputation(action),
      isThrottled: (action) => this.#gates.isThrottled(action),
    };
  }

  #createDirtyPullRunnableStateWithDebounce(): DirtyPullRunnableStateWithDebounce {
    return {
      ...this.#dirtyPullRunnableState,
      isDebouncedComputationWaiting: (action) =>
        this.#isDebouncedComputationWaiting(action),
    };
  }

  #createPullSchedulingState(): PullSchedulingState {
    return {
      nodes: this.#nodes,
      pending: this.#pending,
      effects: this.#nodes.effects,
      materializerIndex: this.#materializers,
      pendingPullRunnableState: this.#pendingPullRunnableState,
      dirtyPullRunnableState: this.#dirtyPullRunnableState,
      dirtyPullRunnableStateWithDebounce: this
        .#dirtyPullRunnableStateWithDebounce,
      isLiveAction: (action) => this.#isLiveAction(action),
      hasActiveDebounceTimer: (action) =>
        this.#gates.hasActiveDebounceTimer(action),
      getNextEligibleRunTime: (action, now) =>
        this.#getNextEligibleRunTime(action, now),
      windowClosesAt: (action, now) => this.#gates.windowClosesAt(action, now),
      // Engaged only while an initial rehydration is being applied (synchronous
      // post-phase-7). MUST NOT read backgroundTasks: that set holds work such
      // as an event-driven piece start (events.ts) or a sidecar pattern launch,
      // so gating on it would pause all pull scheduling on every one of them.
      // Per-node convergence episode state prevents one exhausted subgraph
      // from releasing idle for unrelated work.
      isConvergenceHoldActive: (action) =>
        this.#isConvergenceHoldActive(action),
      isConvergenceBackoffDeferred: (action) =>
        this.#isConvergenceBackoffDeferred(action),
    };
  }

  #isConvergenceHoldActive(action: Action): boolean {
    return (this.#nodes.get(action)?.gate.convergenceHoldPasses ?? 0) <
      CONVERGENCE_IDLE_HOLD_MAX_BACKOFF_PASSES;
  }

  #resetConvergenceHoldPasses(): void {
    for (const record of this.#nodes.getBackedOffNodes()) {
      record.gate.convergenceHoldPasses = 0;
    }
  }

  /**
   * Returns whether `action` is convergence-backoff-deferred, which is so iff
   * its `gate.backoffUntil` is in the future. For an already-ran computation
   * `backoffUntil` is set exclusively by the settle-cap backoff
   * (`planBudgetBackoff()`); the resume initial-run hold that also rides
   * `backoffUntil` only applies to never-ran nodes. Throttle and debounce use
   * their own gate fields, so this cleanly excludes them.
   */
  #isConvergenceBackoffDeferred(action: Action): boolean {
    const backoffUntil = this.#nodes.get(action)?.gate.backoffUntil;
    return backoffUntil !== undefined && backoffUntil > performance.now();
  }

  #createSubscriptionState(): SchedulerSubscriptionState {
    return {
      actionChangeGroups: this.#actionChangeGroups,
      changeGroupToActionId: this.#changeGroupToActionId,
      nodes: this.#nodes,
      dependencyGraphState: this.#dependencyGraphState,
      getIdempotencyCheckMode: () => this.#idempotencyCheckMode,
      queueExecution: () => this.queueExecution(),
      getActionId: (target) => this.#getActionId(target),
      getExecutingAction: () => this.#executingAction,
    };
  }

  #createSubscribeActionState(): SchedulerSubscribeActionState {
    return {
      subscriptionState: this.#subscriptionState,
      dependencyUpdateState: this.#dependencyUpdateState,
      triggerSubscriptionState: this.#triggerSubscriptionState,
      markProvisionalDemand: (record) => this.#markProvisionalDemand(record),
      pending: this.#pending,
      effects: this.#nodes.effects,
      writeIndex: this.#writeIndex,
      adoptGateConfig: (action) => this.#gates.adopt(action),
      setDebounce: (action, ms) => this.setDebounce(action, ms),
      setNoDebounce: (action, optOut) => this.setNoDebounce(action, optOut),
      setThrottle: (action, ms) => this.setThrottle(action, ms),
      getSchedulingWrites: (action) =>
        this.#writeIndex.getSchedulingWrites(action),
      isThrottled: (action) => this.#gates.isThrottled(action),
      isDebouncedComputationWaiting: (action) =>
        this.#isDebouncedComputationWaiting(action),
      markInvalid: (action) => this.#markAndScheduleInvalidAction(action),
      updateDependents: (action, log) => this.#updateDependents(action, log),
      registerWriterDependents: (action, writes) =>
        registerDependentsForWriterSurface(
          this.#dependencyGraphState,
          action,
          writes,
        ),
      queueExecution: () => this.queueExecution(),
      getActionId: (action) => this.#getActionId(action),
      unsubscribe: (action) => this.unsubscribe(action),
      submitSubscribeTelemetry: (event) => {
        this.runtime.telemetry.submit(event);
      },
    };
  }

  #createUnsubscribeState(): SchedulerUnsubscribeActionState {
    return {
      cancels: this.#cancels,
      dependencies: this.#dependencies,
      actionChangeGroups: this.#actionChangeGroups,
      changeGroupToActionId: this.#changeGroupToActionId,
      pending: this.#pending,
      reverseDependencies: this.#reverseDependencies,
      dependents: this.#dependents,
      dependencyGraphState: this.#dependencyGraphState,
      nodes: this.#nodes,
      writeIndex: this.#writeIndex,
      getActionId: (target) => this.#getActionId(target),
      clearInvalid: (target) => this.#clearInvalidAction(target),
      cancelDebounceTimer: (target) => this.#gates.cancelDebounceTimer(target),
      clearComputationDebounceState: (target, targetOptions) =>
        this.#gates.clearComputationDebounceState(target, targetOptions),
      recomputeWakeAfterClear: () => this.#gates.recomputeWakeAfterClear(),
    };
  }

  #createSettleLoopState(): SchedulerSettleLoopState {
    return {
      scopeKeyIdentity: () => this.runtime.scopeKeyIdentity,
      getCollectSettleStats: () => this.#collectSettleStats,
      effects: this.#nodes.effects,
      computations: this.#nodes.computations,
      pending: this.#pending,
      dependencies: this.#dependencies,
      nodes: this.#nodes,
      dependents: this.#dependents,
      filterStats: this.#filterStats,
      materializerIndex: this.#materializers,
      writersByEntity: this.#writeIndex.writersByEntity,
      getSchedulingWrites: (action) =>
        this.#writeIndex.getSchedulingWrites(action),
      getSchedulingWritesMap: () => this.#writeIndex.getSchedulingWritesMap(),
      collectPullIterationSeeds: (seeds) =>
        this.#collectPullIterationSeeds(seeds),
      refreshPassScopedDemand: (demand) => {
        this.#eventPassDemandRefresh?.(demand);
      },
      getActionId: (action) => this.#getActionId(action),
      isThrottled: (action) => this.#gates.isThrottled(action),
      getNextEligibleRunTime: (action) => this.#getNextEligibleRunTime(action),
      isDebouncedComputationWaiting: (action) =>
        this.#isDebouncedComputationWaiting(action),
      clearComputationDebounceState: (action) =>
        this.#gates.clearComputationDebounceState(action),
      isLiveAction: (action) => this.#isLiveAction(action),
      runAction: (action) => this.run(action),
      // Stage C tuning T3: only a serving runtime yields between runs.
      ...(this.#cooperativeYield !== undefined
        ? { yieldBetweenRuns: this.#cooperativeYieldBetweenRuns }
        : {}),
    };
  }

  #createExecuteContinuationState(): ExecuteContinuationState {
    return {
      pullScheduling: this.#pullSchedulingState,
      eventQueue: this.#eventQueue,
      idlePromises: this.#idlePromises,
      consumeRerunAfterCurrentExecute: () => {
        const shouldRerun = this.#rerunAfterCurrentExecute;
        this.#rerunAfterCurrentExecute = false;
        return shouldRerun;
      },
      hasPendingLineageHeadEvent: () => this.#hasPendingLineageHeadEvent(),
      hasLoadWaitingHeadEvent: () => this.#hasLoadWaitingHeadEvent(),
      settleDeferredForLoadPark: () => this.#settleDeferredForLoadPark,
      scheduleWake: (at) => this.#gates.scheduleWake(at),
      hasWakeTimer: () => this.#gates.hasWakeTimer(),
      setScheduled: (scheduled) => {
        this.#scheduled = scheduled;
      },
      resetSettlingTracker: () => {
        this.#settlingTracker = createSettlingTracker();
      },
      resetConvergenceHoldPasses: () => {
        this.#resetConvergenceHoldPasses();
      },
      setQueuedPass: (turn) => {
        this.#queuedPass = turn;
      },
      execute: () => this.#execute(),
    };
  }

  #createEventQueueState(): SchedulerEventQueueState {
    return {
      runtime: this.runtime,
      eventHandlers: this.#eventHandlers,
      eventQueue: this.#eventQueue,
      backgroundTasks: this.#backgroundTasks,
      queueExecution: () => this.queueExecution(),
      recordLineageEvent: (originTx, queuedEvent) => {
        this.#lineage.recordEvent(originTx, queuedEvent);
      },
      releaseLineageEvent: (originTx, queuedEvent) => {
        this.#lineage.release(originTx, queuedEvent);
      },
      pieceStartWaits: this.#pieceStartWaits,
      pieceStartWaitsEnded: () => this.#pieceStartWaitsEnded,
      handleError: (error, target) => this.#handleError(error, target),
    };
  }

  #createEventExecutionState(): SchedulerEventExecutionState {
    const getEventPreflightTelemetryEnabled = () =>
      this.#eventPreflightTelemetryEnabled;
    return {
      runtime: this.runtime,
      eventHandlers: this.#eventHandlers,
      eventQueue: this.#eventQueue,
      trackBackgroundTask: (work) => this.trackBackgroundTask(work),
      patternChangeWaits: this.#patternChangeWaits,
      patternChangeWaitsEnded: () => this.#patternChangeWaitsEnded,
      backpressure: this.runtime.commitBackpressure,
      collectPendingLoadParkKeys: (event, deps) =>
        this.#collectPendingLoadParkKeys(event, deps),
      unawaitedLoadKeys: (event, keys) => this.#unawaitedLoadKeys(event, keys),
      capturePendingLoadGenerations: () =>
        this.#capturePendingLoadGenerations(),
      parkHeadEventForLoads: (event, keys, withdrawal) =>
        this.#parkHeadEventForLoads(event, keys, withdrawal),
      isHeadEventLoadParked: (event) => this.#isHeadEventLoadParked(event),
      nodes: this.#nodes,
      pending: this.#pending,
      get eventPreflightTelemetryEnabled() {
        return getEventPreflightTelemetryEnabled();
      },
      setRunningPromise: (promise) => {
        // An event handler's run hands its promise here once, as it starts,
        // so counting the hand-offs counts the handlers the phases ran.
        this.#eventHandlerRuns++;
        this.runningPromise = promise;
      },
      getActionId: (target) => this.#getActionId(target),
      getActionTelemetryInfo: (target) =>
        getSchedulerActionTelemetryInfo(target),
      handleError: (error, target, eventId) =>
        this.#handleError(error, target, eventId),
      queueExecution: () => this.queueExecution(),
      setEventPreflightTraceContext: (trace) => {
        this.#eventPreflightTraceContext = trace;
      },
      collectInvalidUpstreamForLog: (deps, invalidDeps) =>
        this.#collectInvalidUpstreamForLog(
          deps,
          invalidDeps,
        ),
      // The transient-demander preflight (fan-out stage B, review F2):
      // only a serving runtime has fan-out records and served actors, so
      // the OFF arm and a flag-ON client leave this undefined (inert).
      ...(this.runtime.servingPosture
        ? {
          rearmNotCurrentFanOutForActor: (
            deps: ReactivityLog,
            actor: ScopeKeyIdentity,
          ) => this.rearmNotCurrentFanOutForActor(deps, actor),
        }
        : {}),
      setEventPassDemandRefresh: (refresh) => {
        this.#eventPassDemandRefresh = refresh;
      },
      isDebouncedComputationWaiting: (target) =>
        this.#isDebouncedComputationWaiting(target),
      getNextDebounceRunTime: (target) => this.#getNextDebounceRunTime(target),
      getNextEligibleRunTime: (target) => this.#getNextEligibleRunTime(target),
      scheduleWake: (notBefore) => this.#gates.scheduleWake(notBefore),
      lineageStatus: (originTx) => this.#lineage.originStatus(originTx),
      releaseLineageEvent: (originTx, queuedEvent) => {
        this.#lineage.release(originTx, queuedEvent);
      },
      dropEvent: (queuedEvent, reason, options) => {
        this.#dropEvent(queuedEvent, reason, options);
      },
      recordLineageEvent: (originTx, queuedEvent) => {
        this.#lineage.recordEvent(originTx, queuedEvent);
      },
      noteLineageRerun: (originTx) => {
        this.#lineage.noteRerun(originTx);
      },
      lineageRunsAgain: (originTx) => this.#lineage.runsAgain(originTx),
      getOriginLocalSeq: (originTx, targetSpace) =>
        getCommitLocalSeq(originTx.tx, targetSpace),
      snapshotEventPreflightTraceContext: (trace) =>
        snapshotEventPreflightTraceContext(
          this.#eventPreflightDependencyState,
          trace,
        ),
    };
  }

  /** Helper for an unavailable run, which retains reads and its prior writes. */
  #parkLocalRead(action: Action, attempted: ReactivityLog): void {
    const previous = this.#dependencies.get(action);
    const log = {
      reads: [...(previous?.reads ?? []), ...attempted.reads],
      shallowReads: [
        ...(previous?.shallowReads ?? []),
        ...attempted.shallowReads,
      ],
      writes: previous?.writes ?? [],
    };
    const record = this.#resubscribe(action, log);
    const cancels: (() => void)[] = [];
    for (const space of new Set(log.reads.map((read) => read.space))) {
      const replica = this.runtime.storageManager.open(space).replica;
      const cancel = replica.subscribeLocalCoverage?.((addresses) => {
        if (
          !log.reads.some((read) =>
            read.space === space &&
            addresses.some((address) =>
              address.id === read.id &&
              (address.scope ?? "space") === (read.scope ?? "space")
            )
          )
        ) return;
        this.#markActionInvalid(action);
        this.queueExecution();
      });
      if (cancel !== undefined) cancels.push(cancel);
    }
    record.cancelLocalReadWake = () => cancels.forEach((cancel) => cancel());
  }

  #createActionRunState(): SchedulerActionRunState {
    return {
      runtime: this.runtime,
      actionChangeGroups: this.#actionChangeGroups,
      actionTimingState: this.#actionTimingState,
      getReadStatsEnabled: () => this.#collectReadStats,
      getReadAttemptAccountingEnabled: () => this.#readAttemptAccountingEnabled,
      retries: this.#retries,
      offBudgetRetries: this.#offBudgetRetries,
      pending: this.#pending,
      actionRunTrace: this.#actionRunTrace,
      nodes: this.#nodes,
      diagnosisHistory: this.#diagnosisHistory,
      diagnosisNonIdempotent: this.#diagnosisNonIdempotent,
      idempotencyViolations: this.#idempotencyViolations,
      getRunningPromise: () => this.runningPromise,
      setRunningPromise: (promise) => {
        this.runningPromise = promise;
      },
      getCollectActionRunTrace: () => this.#collectActionRunTrace,
      getDiagnosisEnabled: () => this.#diagnosisEnabled,
      getIdempotencyCheckMode: () => this.#idempotencyCheckMode,
      getActionId: (target) => this.#getActionId(target),
      getActionTelemetryInfo: (target) =>
        getSchedulerActionTelemetryInfo(target),
      getSchedulingWrites: (target) =>
        this.#writeIndex.getSchedulingWrites(target),
      getMaterializerWriteEnvelopes: (target) =>
        this.#materializers.getMaterializerWriteEnvelopes(target),
      getDebounce: (target) => this.#gates.getDebounce(target),
      getNoDebounce: (target) => this.#gates.getNoDebounce(target),
      getThrottle: (target) => this.#gates.getThrottle(target),
      maybeAutoDebounce: (target) => this.#maybeAutoDebounce(target),
      markActionHasRun: (target) => this.#gates.markActionHasRun(target),
      markNodeHasRun: (target) => this.#markNodeHasRun(target),
      noteProduced: (target) => this.#noteProduced(target),
      noteUnproducedRead: (target, run, read) =>
        this.#noteUnproducedRead(target, run, read),
      handleError: (error, target) => this.#handleError(error, target),
      resubscribe: (target, log) => this.resubscribe(target, log),
      markInvalid: (target, options) =>
        this.#markActionInvalid(target, undefined, options),
      isLiveAction: (target) => this.#isLiveAction(target),
      isDisposed: () => this.#disposed,
      parkLocalRead: (target, log) => this.#parkLocalRead(target, log),
      queueExecution: () => this.queueExecution(),
      setExecutingAction: (target, targetActionId) => {
        this.#executingAction = target;
        this.#currentActionId = targetActionId;
      },
      clearExecutingAction: () => {
        this.#executingAction = null;
        this.#currentActionId = undefined;
      },
      captureRemoteEcho: (tx, log, invalidCauses) =>
        captureEchoRun(
          tx,
          log,
          invalidCauses,
          tx.tx.scopeKeyIdentity ?? this.runtime.scopeKeyIdentity,
          tx.tx,
        ),
      observeRemoteEcho: (action, actionId, run) =>
        this.#observeRemoteEcho(action, actionId, run),
    };
  }

  /**
   * Classify a successful reactive commit's run, captured at kickoff, against
   * the pairs the remote-echo breaker holds as the commit lands, feed its echo
   * steps to the breaker, and apply its verdict to the action's gate: a
   * positive deadline defers the action's re-runs (a tripped loop), `0` lifts
   * the deferral (a convergence that ended the loop), and `undefined` leaves
   * the gate untouched.
   */
  #observeRemoteEcho(action: Action, actionId: string, run: EchoRun): void {
    const steps = computeEchoSteps(run, {
      tracked: this.#echoBreaker.tracks(actionId),
    });
    if (steps.length === 0) return;
    const deadline = this.#echoBreaker.observe(
      actionId,
      steps,
      performance.now(),
    );
    if (deadline === undefined) return;
    if (deadline > 0) this.#gates.setEchoBackoff(action, deadline);
    else this.#gates.clearEchoBackoff(action);
  }

  /**
   * Reports a breaker trip or clear to the memory server serving the
   * document's space, on that space's session (memory-v2 `04-protocol.md`
   * §4.14), where it lands beside the session's commit rates. Best-effort and
   * fire-and-forget: a disposed scheduler, a runtime tearing its writes down,
   * and a provider or server without the capability all report nothing.
   */
  #reportEchoBreakerEvent(event: EchoBreakerEvent): void {
    if (this.#disposed || this.runtime.writeTeardownSignal.aborted) return;
    try {
      const provider = this.runtime.storageManager.open(event.document.space);
      if (!hasSessionReportStorageCapability(provider)) return;
      const named = {
        kind: "echo-breaker" as const,
        document: { id: event.document.id, scopeKey: event.document.scopeKey },
        action: event.actionId,
      };
      provider.sendReport(
        event.event === "trip" ? { ...named, event: "trip" } : {
          ...named,
          event: "clear",
          reason: event.reason,
          renewals: event.renewals,
          trippedMs: event.trippedMs,
        },
      );
    } catch (error) {
      logger.debug("echo-breaker-report-failed", () => [
        "could not report a remote-echo breaker event",
        error,
      ]);
    }
  }

  /**
   * The remote-echo breaker's visible counts
   * (docs/plans/scheduler-remote-echo-breaker.md §3): pairs whose backoff is in
   * force now, the cumulative trip count, and echo cycles counted.
   */
  getEchoBreakerStats(): EchoBreakerStats {
    return this.#echoBreaker.stats(performance.now());
  }

  #createGraphSnapshotState(): SchedulerGraphSnapshotState {
    return {
      scopeKeyIdentity: () => this.runtime.scopeKeyIdentity,
      effects: this.#nodes.effects,
      computations: this.#nodes.computations,
      pending: this.#pending,
      dependencies: this.#dependencies,
      dependents: this.#dependents,
      nodes: this.#nodes,
      actionStats: this.#actionStats,
      getDebounce: (action) => this.#gates.getDebounce(action),
      getThrottle: (action) => this.#gates.getThrottle(action),
      hasActiveDebounceTimer: (action) =>
        this.#gates.hasActiveDebounceTimer(action),
      getActionId: (action) => this.#getActionId(action),
      getSchedulingWrites: (action) =>
        this.#writeIndex.getSchedulingWrites(action),
      getNextDebounceRunTime: (action) => this.#getNextDebounceRunTime(action),
      getNextEligibleRunTime: (action) => this.#getNextEligibleRunTime(action),
      isDemandedPullComputation: (action) =>
        this.#isDemandedPullComputation(action),
      isLiveEffect: (action) => this.#isLiveEffect(action),
      isPullDemandRootEffect: (action) => this.#isPullDemandRootEffect(action),
      getPatternIdentity: (action) => {
        const annotated = action as Partial<TelemetryAnnotations>;
        return annotated.pattern
          ? this.runtime.patternManager.getArtifactEntryRef(annotated.pattern)
          : undefined;
      },
    };
  }

  //
  // Private forwarding helpers
  //

  /**
   * Gets a stable identifier for an action based on its source location.
   * Prefers .src (set as backup) over .name, falls back to a generated ID.
   * This ID is used for stats tracking to persist across action recreation.
   */
  #getActionId(action: Action | EventHandler): string {
    return getSchedulerActionId(this.#actionIdentityState, action);
  }

  #isDemandedPullComputation(action: Action): boolean {
    const record = this.#nodes.get(action);
    return record?.kind === "computation" &&
      isLive(this.#dependencyGraphState, record);
  }

  #shouldRunFirstPullComputationInDemandContext(
    action: Action,
  ): boolean {
    const record = this.#nodes.get(action);
    return record?.kind === "computation" &&
      record.status === "never-ran" &&
      record.provisionalDemand;
  }

  #isLiveEffect(action: Action): boolean {
    return this.#nodes.get(action)?.kind === "effect";
  }

  #isLiveAction(action: Action): boolean {
    const record = this.#nodes.get(action);
    return record !== undefined && isLive(this.#dependencyGraphState, record);
  }

  #isPullDemandRootEffect(action: Action): boolean {
    const record = this.#nodes.get(action);
    return record?.kind === "effect" &&
      (this.#writeIndex.getSchedulingWrites(action)?.length ?? 0) === 0;
  }

  #isInvalidAction(action: Action): boolean {
    const record = this.#nodes.get(action);
    return record?.status === "invalid" || record?.status === "never-ran";
  }

  #getNextEligibleRunTime(
    action: Action,
    now = performance.now(),
  ): number | undefined {
    return this.#gates.getNextEligibleRunTime(action, now);
  }

  #markActionInvalid(
    action: Action,
    cause?: IMemorySpaceAddress,
    options?: MarkInvalidOptions,
  ): void {
    const record = this.#nodes.get(action);
    if (!record) return;
    markInvalidRecord(this.#nodes, action, cause, options);
    // A scheduler-owed retry (`options.retry`: a refused run re-queued after
    // its catch-up, or an empty rejection without an accepted result or live
    // demander) is not an input change — it runs past the node's
    // freshness gates, and any armed readiness is released (§8.3).
    if (options?.retry) {
      this.#gates.releaseForRetry(action);
      return;
    }
    // Trailing computation debounce re-arms when no retry is owed
    // (§8.1: debounceReadyAt resets while gated). Arming here — in the one
    // invalid-setter — covers every path (channel, registration), so gate
    // QUERIES stay side-effect-free.
    if (record.kind === "computation") {
      this.#gates.onInvalidated(
        record,
        performance.now(),
        this.#createDebouncedComputationContext(),
      );
    }
  }

  #clearInvalidAction(action: Action): void {
    const record = this.#nodes.get(action);
    if (!record) return;
    if (record.status === "invalid") {
      this.#nodes.setStatus(action, "clean");
    }
    record.invalidCauses.clear();
  }

  #markAndScheduleInvalidAction(
    action: Action,
    cause?: IMemorySpaceAddress,
    options?: Pick<MarkInvalidOptions, "retry" | "fanOutInstances">,
  ): void {
    this.#markActionInvalid(action, cause, options);

    if (
      this.#nodes.effects.has(action) &&
      this.#gates.getDebounce(action)
    ) {
      this.#scheduleWithDebounce(action);
      return;
    }
    if (
      this.#isLiveAction(action) ||
      this.#materializers.isMaterializer(action) ||
      this.#pending.has(action)
    ) {
      this.queueExecution();
    }
  }

  #collectInvalidUpstreamForLog(
    log: ReactivityLog,
    workSet: Set<Action>,
  ): boolean {
    return collectInvalidUpstreamForLogState(
      this.#eventPreflightDependencyState,
      log,
      workSet,
    );
  }

  #collectPendingLoadParkKeys(
    event: QueuedEvent,
    log: ReactivityLog,
  ): string[] {
    const pendingLoadAddresses =
      this.runtime.storageManager.pendingLoadAddresses?.() ?? [];
    const keys = collectPendingLoadParkKeysState(
      this.#eventPreflightDependencyState,
      pendingLoadAddresses,
      log,
    );
    return this.#unawaitedLoadKeys(event, keys);
  }

  /**
   * The members of `keys`, keys of documents whose loads are in flight, that
   * `event` has not already waited for. A key whose load the event parked on
   * and saw settle is left out, unless the load in flight now was already in
   * flight when the current preflight began, which makes it a refresh rather
   * than a load the event's own reads kicked again. A load that settles
   * leaving the replica no basis for its document, as one failing with an
   * authorization-class failure does where no refusal of its space is
   * recorded, is kicked again by every read, so without this the event would
   * park on it every time it ran.
   */
  #unawaitedLoadKeys(
    event: QueuedEvent,
    keys: readonly string[],
  ): string[] {
    const history = this.#headEventLoadParkHistory;
    if (!history || history.eventId !== event.id) return [...keys];
    return keys.filter((key) => {
      const currentGeneration = this.#pendingLoadGeneration(key);
      const settledGeneration = history.generations.get(key);
      if (settledGeneration === undefined) return true;
      if (settledGeneration === currentGeneration) return false;
      return this.#preflightPendingLoadGenerations.get(key) ===
        currentGeneration;
    });
  }

  /** The generation of `key`'s pending load, or 0 when none is pending. */
  #pendingLoadGeneration(key: string): number {
    return this.runtime.storageManager.pendingLoadGeneration?.(key) ?? 0;
  }

  #capturePendingLoadGenerations(): void {
    this.#preflightPendingLoadGenerations.clear();
    for (
      const address of this.runtime.storageManager.pendingLoadAddresses?.() ??
        []
    ) {
      const key = entityKey(address, this.runtime.scopeKeyIdentity);
      this.#preflightPendingLoadGenerations.set(
        key,
        this.#pendingLoadGeneration(key),
      );
    }
  }

  /**
   * Parks `event`, the head, on the loads of `keys`. The event is not parked
   * already: a parked event neither passes its preflight nor runs, and those
   * are the only places that park one.
   */
  #parkHeadEventForLoads(
    event: QueuedEvent,
    keys: readonly string[],
    withdrawal?: LoadingReadWithdrawal,
  ): void {
    const generations = new Map(
      keys.map((key) => [key, this.#pendingLoadGeneration(key)]),
    );
    logger.debug("event-load-park", () => [
      `event ${event.id} parks on ${keys.length} loading document(s)`,
      keys,
    ]);
    // Each key is waited for on its own, so that every failed load is seen,
    // in the order the failures arrive, once all of them have settled.
    const manager = this.runtime.storageManager;
    const loadsSettled = manager.loadsSettled?.bind(manager);
    const failures: unknown[] = [];
    const settled = loadsSettled === undefined
      ? Promise.resolve()
      : Promise.all(keys.map((key) =>
        loadsSettled([key]).catch((error: unknown) => {
          failures.push(error);
        })
      ));
    this.#headEventLoadPark = {
      eventId: event.id,
      keys,
      generations,
      ...(withdrawal !== undefined ? { withdrawal } : {}),
    };
    void settled.then(() => {
      if (failures.length === 0) this.#releaseHeadEventLoadPark(event.id);
      else this.#failHeadEventLoadPark(event, failures);
    });
  }

  #releaseHeadEventLoadPark(eventId: string): void {
    if (this.#headEventLoadPark?.eventId !== eventId) return;
    if (this.#headEventLoadParkHistory?.eventId !== eventId) {
      this.#headEventLoadParkHistory = { eventId, generations: new Map() };
    }
    for (const [key, generation] of this.#headEventLoadPark.generations) {
      this.#headEventLoadParkHistory.generations.set(key, generation);
    }
    this.#endHeadEventLoadPark();
  }

  /**
   * Ends the head event's load park, however it ends, and queues the pass
   * that runs what waited on it: the events behind the head, and a settle a
   * pass deferred to the park (`#settleDeferredForLoadPark`), for which no
   * other pass is queued. A release, a failed load and a drop through
   * `#dropEvent()` each end the park through here. A drop the event phases
   * make on their own leaves the park naming an event no longer at the head:
   * no pass defers to it, its release finds it and ends it here, and the next
   * head's park replaces it first.
   */
  #endHeadEventLoadPark(): void {
    this.#headEventLoadPark = null;
    this.queueExecution();
  }

  /**
   * Settles the head event whose required replica load failed, the park's
   * other ending beside `#releaseHeadEventLoadPark()`.
   *
   * events.md §5's T3 drop predicate is "no runnable handler", never
   * "the run raced" — and a load failure is the second: the document the
   * closure reads exists durably, only the read path failed. The shape
   * first seen live (verification-coverage.md's OW45 residue member) is a
   * serving session an access-list change revoked — `unauthorized` on a
   * cross-space read of a document the server itself wrote a moment
   * earlier. Sealing §5's dropped-event notice for that
   * discharges at-least-once on a healthy trusted user action and
   * advances the watermark past it, so nothing ever re-runs it: the click
   * is silently lost.
   *
   * A SERVED event therefore DEFERS — no consequence written, the
   * durable entry left pending and UNCONSEQUENCED, a later drain
   * re-delivering it. What makes the deferral converge is the session
   * remount: an admitted commit touching the space's ACL document re-arms
   * the session (storage/v2.ts `consumeOwedSessionRemount`, triggered by
   * executor/host.ts). The host hears only the commits its own memory
   * server admits, so a session that an owner in another process revoked,
   * as an ownership move there revokes a bound one, is re-armed by nothing.
   * Such a load, like one whose ACL never changes or whose re-open is
   * denied, defers indefinitely, which is OW54's territory. The
   * deferral carries the drain's arrival-order BARRIER with it (events.md
   * §2, mirroring the sidecar-sync-failure arm): every later-arrived
   * durable served entry behind it IN THE SAME SPACE defers too, or a
   * later arrival's consequence lands ahead of an earlier one. Two
   * exclusions, both deliberate: cross-space queue neighbors (§2's order
   * is per-space) and LT1 in-process copies (`served` with no
   * `streamEntry`), which have no durable entry to re-drain and are a
   * running event's same-wave cascade children rather than later
   * arrivals.
   *
   * Client-side (no `served`) there is no durable entry to re-drain, so
   * a failed load drops the event — the same split events.ts makes for a
   * piece-load failure — with one exception: when every failed load
   * failed with an `authorization`-class failure, the park releases as
   * completed loads do. The event's principal cannot read those
   * documents, waiting does not change that, and the closure reads them
   * as absent whether or not a load of them happened to be in flight
   * when the event reached the head. So the handler runs, once, against
   * what this replica holds, exactly as it would have with no load in
   * flight; the settled generations the release records keep the next
   * preflight from parking on those loads again. A failure of any other
   * class among them still drops the event, since that document may yet
   * hold what the closure reads.
   *
   * A park its own run's loading reads put the event in
   * (`LoadingReadWithdrawal`) releases when every failure is of the
   * `authorization` class, and for a served event only when each also carries
   * durable evidence of the refusal, so that a run reading into a space its
   * principal cannot read proceeds on the absence and holds no later event
   * behind it, as it would with no load in flight. A served event whose
   * failure is no such evidence, as a revoked session's about to remount is
   * not, defers as at the preflight. Such a park's drop of a client event
   * also reports the error the withdrawn run threw, which no later run will,
   * and abandons the work that run staged.
   *
   * `errors` holds every failed load's error, in the order they failed. A
   * served deferral reports the first; a client drop reports the first of
   * another class than `authorization`, the one that decided it.
   */
  #failHeadEventLoadPark(
    event: QueuedEvent,
    errors: readonly unknown[],
  ): void {
    if (this.#headEventLoadPark?.eventId !== event.id) return;
    const withdrawn = this.#headEventLoadPark.withdrawal;
    if (
      event.served === undefined
        ? errors.every(isAuthorizationLoadFailure)
        : withdrawn !== undefined &&
          errors.every(isLastingAuthorizationLoadFailure)
    ) {
      this.#releaseHeadEventLoadPark(event.id);
      return;
    }
    // Chosen by position, since a rejection may carry no error at all.
    const error = event.served === undefined
      ? errors[errors.findIndex((each) => !isAuthorizationLoadFailure(each))]
      : errors[0];
    const keys = this.#headEventLoadPark.keys.join(", ");
    this.#endHeadEventLoadPark();
    this.#headEventLoadParkHistory = null;
    const detail = describeFailure(error);
    const when = withdrawn === undefined
      ? "before dispatch"
      : "before the handler ran again";
    if (event.served === undefined) {
      this.#dropEvent(
        event,
        `Event dropped: required replica load failed ${when} ` +
          `(${keys}: ${detail})`,
      );
      withdrawn?.abandonStagedWork();
      if (withdrawn?.error !== undefined) {
        this.#handleError(withdrawn.error, event.action, event.id);
      }
      return;
    }
    const failure = error instanceof ReplicaLoadFailureError ? error.failure : {
      failureClass: "unknown" as const,
      recoveryEpoch: "untyped",
      permanentEvidence: false,
    };
    // The head's debug record names the failing doc keys and error;
    // `events.loadParkDeferrals` counts every head and barrier deferral, while
    // the durable checkpoint and terminal attention surface persistent failure.
    this.#dropEvent(
      event,
      `Event deferred: required replica load failed ${when} ` +
        `(${keys}: ${detail}); the entry stays pending and a later drain ` +
        `re-delivers it`,
      {
        servedKind: "deferred",
        quiet: true,
        servedOutcome: {
          kind: "deferred",
          cause: "load-park",
          role: "failed-head",
          failure,
        },
      },
    );
    for (const later of [...this.#eventQueue]) {
      if (later.eventLink.space !== event.eventLink.space) continue;
      if (later.served?.streamEntry === undefined) continue;
      this.#dropEvent(
        later,
        `Event deferred: held behind ${event.id}, whose required replica ` +
          `load failed ${when} (${keys}); later-arrived events wait ` +
          `behind it`,
        {
          servedKind: "deferred",
          quiet: true,
          servedOutcome: {
            kind: "deferred",
            cause: "arrival-barrier",
            blockedBy: event.id,
          },
        },
      );
    }
  }

  #dropEvent(
    event: QueuedEvent,
    reason: string,
    options: {
      quiet?: boolean;

      /** Defaults to the terminal `dropped` arm. `deferred` leaves the
       * durable entry UNCONSEQUENCED for a later drain (events.md §5);
       * only meaningful for a served event. */
      servedKind?: "dropped" | "deferred";

      servedOutcome?: ServedEventFailureOutcome;
    } = {},
  ): void {
    if (this.#headEventLoadPark?.eventId === event.id) {
      // The park's release finds no park once the drop has ended it.
      this.#endHeadEventLoadPark();
    }
    if (event.presyncPending === true) {
      // The presync may never settle, so the pass that runs what waited on
      // the head is queued here.
      this.queueExecution();
    }
    if (this.#headEventLoadParkHistory?.eventId === event.id) {
      this.#headEventLoadParkHistory = null;
    }
    dropQueuedEvent(
      {
        runtime: this.runtime,
        eventQueue: this.#eventQueue,
        releaseLineageEvent: (originTx, queuedEvent) => {
          this.#lineage.release(originTx, queuedEvent);
        },
      },
      event,
      reason,
      options.servedKind ?? "dropped",
      options,
    );
  }

  /**
   * Remove every QUEUED event matching `predicate` — queued, held at the
   * head for a load, or mid-presync at the head, never one whose
   * dispatch has shifted it off the queue — through the pre-dispatch
   * drop chokepoint (`dropQueuedEvent`: lineage released, the final-
   * outcome guard honored, and a head held for its presync off the queue,
   * so the events behind it proceed whether or not the presync ever
   * settles). Returns how many were
   * removed. Server-execution v2 stage C build W3, (α1): the serving
   * loop calls this at its flush-deadline decision to purge the LT1
   * in-process leftovers (`served !== undefined && served.streamEntry
   * === undefined`) whose wave is closing — the durable entry is the
   * truth and the next drain re-runs it WITH a `streamEntry`
   * (events.md §4). Quiet: the purge is routine and counted
   * (`events.lt1LeftoversPurged`), not a dropped-event warning. The OFF
   * arm never calls it.
   */
  purgeQueuedEvents(
    predicate: (event: QueuedEvent) => boolean,
    reason: string,
  ): number {
    const matches = this.#eventQueue.filter(predicate);
    for (const event of matches) {
      this.#dropEvent(event, reason, { quiet: true });
    }
    return matches.length;
  }

  #isHeadEventLoadParked(event: QueuedEvent): boolean {
    return this.#headEventLoadPark?.eventId === event.id;
  }

  #hasLoadParkedHeadEvent(): boolean {
    const head = this.#eventQueue[0];
    return head !== undefined && this.#headEventLoadPark?.eventId === head.id;
  }

  /**
   * Whether the head waits out of the pass for loads: its closure's, in a load
   * park, or its handler's inputs, in a presync.
   */
  #hasLoadWaitingHeadEvent(): boolean {
    return this.#hasLoadParkedHeadEvent() ||
      this.#eventQueue[0]?.presyncPending === true;
  }

  #canAutomaticallyDebounce(action: Action): boolean {
    return this.#gates.canAutomaticallyDebounce(action, {
      effects: this.#nodes.effects,
    });
  }

  #collectPullIterationSeeds(workSet: Set<Action>): void {
    collectPullIterationSeedsState(this.#pullSchedulingState, workSet);
  }

  #hasRunnablePullWork(): boolean {
    return hasRunnablePullWorkState(this.#pullSchedulingState);
  }

  #hasIdleBlockingDeferredPullWork(): boolean {
    return hasIdleBlockingDeferredPullWorkState(this.#pullSchedulingState);
  }

  #clearBackoffForCleanNodes(): void {
    let clearedDeadline = false;
    // Clearing a node drops it from the set being walked; a `Set` iterator
    // tolerates deletion of the current entry.
    for (const record of this.#nodes.getBackedOffNodes()) {
      if (record.status === "clean") {
        clearedDeadline = this.#clearNodeBackoff(record) || clearedDeadline;
      }
    }
    if (clearedDeadline) this.#gates.recomputeWakeAfterClear();
  }

  #clearNodeBackoff(record: SchedulerNode): boolean {
    return this.#gates.clearBackoff(record);
  }

  #hasPendingLineageHeadEvent(): boolean {
    const head = this.#eventQueue[0];
    if (head?.originTx === undefined) return false;
    if (this.#lineage.originStatus(head.originTx) !== "pending") return false;
    return getCommitLocalSeq(head.originTx.tx, head.eventLink.space) ===
      undefined;
  }

  #updateMaterializerRegistration(action: Action): void {
    const record = this.#nodes.get(action);
    const wasLive = record ? isLive(this.#dependencyGraphState, record) : false;
    this.#materializers.register(
      action,
      (action as Partial<TelemetryAnnotations>).materializerWriteEnvelopes,
    );
    this.runtime.telemetry.submit({
      type: "scheduler.materializer.register",
      actionId: this.#getActionId(action),
      writes: (this.#materializers.getMaterializerWriteEnvelopes(action) ?? [])
        .map((w) => `${w.space}/${w.id}/${w.path.join("/")}`),
    });
    notifyNodeLivenessChange(this.#dependencyGraphState, action, wasLive);
  }

  #markProvisionalDemand(record: SchedulerNode): void {
    setNodeProvisionalDemand(
      this.#dependencyGraphState,
      record,
      true,
      this.#activePassId,
    );
    if (this.#activePassId !== undefined) {
      this.#provisionalDemandThisPass.add(record);
    }
  }

  #markNodeHasRun(action: Action): void {
    const record = this.#nodes.get(action);
    if (!record) return;

    if (
      record.provisionalDemand &&
      (record.provisionalDemandPass === undefined ||
        this.#passCounter > record.provisionalDemandPass)
    ) {
      setNodeProvisionalDemand(this.#dependencyGraphState, record, false);
    }
  }

  #clearProvisionalDemandAtPassEnd(): void {
    const passId = this.#activePassId;
    if (passId === undefined) return;

    for (const record of this.#provisionalDemandThisPass) {
      if (
        record.provisionalDemand &&
        record.provisionalDemandPass === passId &&
        record.status !== "never-ran"
      ) {
        setNodeProvisionalDemand(this.#dependencyGraphState, record, false);
      }
    }
    this.#provisionalDemandThisPass.clear();
  }

  #getNextDebounceRunTime(action: Action): number | undefined {
    // Same context as the waiting/schedule paths — the planner must agree
    // with them on the first-run debounce gate (shouldDebounceFirstRun), or a
    // scheduled debounce has no wake time.
    return this.#gates.getNextDebounceRunTime(
      action,
      this.#createDebouncedComputationContext(),
    );
  }

  #isDebouncedComputationWaiting(action: Action): boolean {
    return this.#gates.isDebouncedComputationWaiting(
      action,
      this.#createDebouncedComputationContext(),
    );
  }

  /**
   * Schedules an action with debounce support.
   * If the action has a debounce delay, it will wait before being added to pending.
   * Otherwise, it's added immediately.
   */
  #scheduleWithDebounce(action: Action): void {
    this.#gates.scheduleWithDebounce(action, {
      pending: this.#pending,
      queueExecution: () => this.queueExecution(),
      logDebounce: (message) =>
        logger.debug("schedule-debounce", () => [message]),
    });
  }

  /**
   * Checks if an action should be auto-debounced based on its performance stats.
   * Called after recording action time to potentially enable debouncing for slow actions.
   * Auto-debounce is enabled by default; use noDebounce to opt out.
   */
  #maybeAutoDebounce(action: Action): void {
    const update = this.#gates.maybeAutoDebounce(action, {
      canAutomaticallyDebounce: (candidate) =>
        this.#canAutomaticallyDebounce(candidate),
    });
    if (update) {
      logger.debug("schedule-debounce", () => [
        `[AUTO-DEBOUNCE] Action ${update.actionId} ` +
        `auto-debounced (avg ${
          update.averageTime.toFixed(1)
        }ms >= ${update.thresholdMs}ms)`,
      ]);
    }
  }

  #createDebouncedComputationContext() {
    return {
      computations: this.#nodes.computations,
      effects: this.#nodes.effects,
      isInvalid: (target: Action) => this.#isInvalidAction(target),
      pending: this.#pending,
      queueExecution: () => this.queueExecution(),
      logDebounce: (message: string) =>
        logger.debug("schedule-debounce", () => [message]),
      shouldDebounceFirstRun: (target: Action) => {
        const record = this.#nodes.get(target);
        return record?.provisionalDemand === true &&
          record.status === "never-ran";
      },
    };
  }
}
