// The SpaceServer (server-execution v2 stage F, serving-loop.md §1, §3):
// one committing runtime per ACTIVE space. It owns the lease, the serving
// Runtime (flag ON, builtins registered, the pattern-update posture
// flipped server-side — §3e), the accepted-commit subscription (the
// host's in-process feed — plane (d)), and the wave loop: wake on
// accepted commit, run the affected graph to fixpoint through the
// stage-D wave machinery, commit ONE derived transaction per wave
// carrying the watermark (protocol.md §4).
//
// What activation LOADS (RULED 2026-08-02): there is NO piece-start
// policy. The space is one lazy reactive graph; activation loads graph
// structure sufficient to resolve the DEMANDED values (client
// subscriptions — the server's watch registry) and queued events — via
// `ensurePieceRunning`, the sanctioned prior art (the no-handler
// auto-load path), per demanded root, never "instantiate the pieces" as
// a step of its own. Undemanded derivations stay dirty-unmaterialized
// indefinitely.
//
// Phase-1 bounds, stated (the stage cut, plan Phase 1):
// - no events on the wire until Phase 3 (the event seam exists in the
//   wave machinery; this loop has no producers to drain), so
//   `events.*` counters stay 0 and the activation criterion
//   "undelivered events" has no instances yet;
// - demand at OFF-arm cardinality: per-run demanded identities plug in
//   at `#stampRun` (M1's seam); in Phase 1 the loop serves the graph
//   under its wave identity.
//
// Stage G lands the effect channel (serving-loop.md §4–§5): sealed
// post-commit effects defer to the per-space outbox and fire after the
// wave commit; effectful builtins' writebacks — marked with their
// effect key — commit as their OWN derived-class COMPLETION commits
// (never through the wave: §4's "never passes through §3d's sealing"),
// annotated from the outbox carriage captured at the original run's
// seal; the durable outbound-append rows deliver and retire through
// the outbox; `memo.*`/`outbox.*` counters are live.
import { debugStr } from "@commonfabric/data-model";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  type CellScope,
  type ConfirmedRead,
  type DeliveryAttention,
  type DeliveryDeferral,
  eventAttentionEntryKey,
  eventAttentionIndexKey,
  identityOfScopeKey,
  type Operation,
  resolveScopeKey,
  type ScopeKey,
  scopeKeyApplicableTo,
  type ScopeKeyIdentity,
  scopeOfScopeKey,
  SERVER_EXECUTION_ATTENTION_DOC_ID,
  SERVER_EXECUTION_EFFECTS_DOC_ID,
  SERVER_EXECUTION_WATERMARK_DOC_ID,
  type SessionViewHandle,
  STREAM_ENTRIES_DOC_PREFIX,
  type StreamEventEntry,
  type StreamEventsDocValue,
  toDirtyKey,
} from "@commonfabric/memory/v2";
import * as Engine from "@commonfabric/memory/v2/engine";
import {
  readGenesisRoot,
  readSpaceKind,
} from "@commonfabric/memory/v2/genesis-root";
import type { OutboxAppendRow } from "@commonfabric/memory/v2/execution-outbox";
import type {
  AdmittedCommitNotice,
  DemandedInstanceRow,
} from "@commonfabric/memory/v2/server";
import {
  CarriedDemand,
  type CarriedPair,
  carriedRowsOf,
} from "./carried-demand.ts";

import type { HostMemoryServer } from "./host-memory-server.ts";
import type { RoutedPlane, RouteOptions } from "./routed-plane.ts";
import {
  type OwnerSpaceHosts,
  readOwnerSpaceHosts,
  refusingOwnerHostedSpaces,
  type SpaceHostOrigins,
} from "./owner-space-hosts.ts";
import {
  refusingSeededSpaces,
  seededSpaceWriteRefusal,
} from "./seeded-space-hosts.ts";
import { routedWaveCommitSink } from "./routed-wave-sink.ts";
import type {
  ParkedRuntimeHandle,
  ParkedServingRuntime,
} from "./parked-runtime.ts";
import { viewLifetimeKey, ViewPlanPublisher } from "./view-plan-publisher.ts";

/** The deferral backstop cadence: with NO input arriving at all, a
 * deferred event retries once per tick and hardens into the DROP
 * after the full budget — bounded unrunnable-event cleanup (the park
 * criterion needs the drop) without racing the creation window. */
const EVENT_DEFERRAL_REARM_MS = 250;

/**
 * How long a served event waits for the program closure of its piece's
 * pattern to arrive in its space before the absence becomes a
 * `program-unavailable` delivery failure (events.md §5;
 * SpaceServerPolicy.programClosureGraceMs). This is an exception to the
 * repository's no-timeout rule, and the reason is that nothing else can end
 * the wait: the closure is written by whichever runtime created the piece,
 * usually the serving runtime of another space, and this loop cannot observe
 * that replication, only its commit landing here. The bound ends in the
 * delivery-failure budget, not a drop; it cancels nothing in flight; and it
 * is held in memory only, so a restart or a lease handoff starts it afresh.
 */
const PROGRAM_CLOSURE_GRACE_MS = 10_000;

/**
 * The recovery epoch a `program-unavailable` delivery failure waits on: the
 * arrival of the closure entry document `docId` in the space (events.md §5).
 */
const programClosureEpoch = (docId: string): string =>
  `program-closure:${docId}`;

/** One served event's grace for its program closure to arrive
 * (`SpaceServer.#programClosureGraces`). */
type ProgramClosureGrace = {
  /** The event's stream entry. */
  readonly sidecarId: string;
  readonly seq: number;

  /** When the wait began, on the delivery-failure clock. */
  readonly since: number;

  /** The timer that ends the grace, while it runs. */
  timer: ReturnType<typeof setTimeout> | undefined;

  /** Whether the grace has ended. */
  expired: boolean;
};

/** The default bound on each pattern-source fetch of the tenure's
 * space-root ensure (SpaceServerPolicy.rootEnsureDeadlineMs). What it
 * bounds is a host that stops answering: without it one silent fetch
 * holds the tenure's first cycle open while the tenure keeps its lease.
 * The compile is not bounded: it is local work that ends, and the
 * lifecycle verbs queued behind the ensure need what it makes (a served
 * creation registers into the root's `addPiece` stream, and under served
 * posture no client creates the root instead). A cold compile on a
 * loaded machine can outlast any fixed bound, and a bound on it failed
 * creations that would have succeeded moments later. */
const DEFAULT_ROOT_ENSURE_DEADLINE_MS = 30_000;

import {
  markRuntimeInjectedEventKeys,
  sanitizeRuntimeInjectedEventKeys,
} from "../cell.ts";
import { addressKey, type NormalizedFullLink } from "../link-types.ts";
import {
  ExecutionLeaseCycle,
  executionLeaseHolder,
} from "@commonfabric/memory/v2/execution-lease";
import {
  selectForeignBasisRows,
  selectStaleBasisInstances,
} from "@commonfabric/memory/v2/scheduler-basis";
import { getLogger } from "@commonfabric/logger";
import { minOf } from "@commonfabric/collections/math";
import type { Runtime, ServerRunInfo } from "../runtime.ts";
import type {
  CommitError,
  ForeignScopedReadGrant,
  IExtendedStorageTransaction,
  ISpaceReplica,
  IStorageTransaction,
  ITransactionSealSink,
  MemorySpace,
  NativeStorageCommit,
  Result,
  SealedCommitVerdict,
  SealedNativeCommit,
  StoreReadThrough,
  TransactionSealDestination,
  Unit,
  URI,
} from "../storage/interface.ts";
import { internalVerifierRead } from "../storage/reactivity-log.ts";
import {
  getTransactionReadActivities,
  getTransactionWriteAttempts,
} from "../storage/transaction-inspection.ts";
import {
  ensurePieceRunningVerdict,
  type EnsurePieceVerdict,
  type OwningRootAddress,
} from "../ensure-piece-running.ts";
import { ensureSpaceRootPattern } from "../ensure-space-root.ts";
import { sourceDocKey } from "../compilation-cache/cell-cache.ts";
import { asPatternIdentityRef } from "../meta-seam.ts";
import { entityKindOfIdString } from "../entity-kind.ts";
import { getMetaLink } from "../link-utils.ts";
import {
  actsAsSession,
  stampWaveRunContext,
  WaveAccumulator,
  type WaveCommitOutcome,
  type WaveCommitSink,
  waveRunContextOf,
  type WaveWriteAnnotation,
} from "./wave.ts";
import { servingLocalStore } from "./serving-context.ts";
import { type RunEvent, runEventKey } from "./run-beacon.ts";
import { DemandMirror } from "./demand-mirror.ts";
import { engineReadThrough } from "./engine-read-through.ts";
import { EngineWaveCommitSink } from "./engine-wave-sink.ts";
import { fetchWithin } from "./fetch-within.ts";
import { watermarkDocLink } from "./watermark.ts";
import { readWatermarkSeq } from "./watermark-engine.ts";
import {
  bumpDerivedCommits,
  type ServingLoopStats,
  SETTLE_SERIES_MAX,
  updateDeliveryCheckpointStats,
} from "./stats.ts";
import { type SealedEffectBatch, SpaceOutbox } from "./outbox.ts";
import {
  type CurrencyIndexMode,
  type CurrencySnapshot,
  StoreCurrency,
} from "./store-currency.ts";
import {
  writeProcessedClaim,
  writeWithheldOutcome,
} from "./processed-claim.ts";
import { abandonRunnerAcceptanceEffects } from "./runner-acceptance.ts";
import { effectCompletionKeyOf } from "./effect-completion.ts";
import { markRendererTrustedEvent } from "../cfc/ui-contract.ts";
import { EVENT_DEFERRAL_DROP_THRESHOLD } from "../scheduler/constants.ts";
import { LT1_LATE_SEAL_REFUSED } from "../scheduler/types.ts";
import {
  derivedWritesCarryLabels,
  type PostCommitSideEffect,
} from "../cfc/types.ts";
import {
  attentionForExpiredDeliveryFailure,
  MAX_EVENT_DELIVERY_FAILURE_BUDGET,
  observeDeliveryFailure,
  observeDeliveryRecovery,
  sameDeliveryAttention,
  sameDeliveryDeferral,
  spentDeliveryFailureMs,
} from "./delivery-failure.ts";
import { setCfcTrustSnapshot } from "../storage/extended-storage-transaction.ts";
import { PieceStateMovedError } from "../stored-setup-build.ts";

const logger = getLogger("space-server", { enabled: true, level: "warn" });

/**
 * Timing-only logger for the wave's phases. The §7 counters say how many
 * waves ran and how many hit the deadline; these say how long they took and
 * where inside one the time went. Recorded whether or not a logger is
 * enabled, and reported by `/api/health/stats` as `timingStats.executor` —
 * so a serving toolshed answers "how long is a wave" over HTTP, with
 * nothing switched on.
 */
const timing = getLogger("executor", { enabled: false });

/** Consecutive not-yet-loadable deferrals of ONE demanded root after
 * which the root counts as STUCK (`stats.structureLoadStuck`, once per
 * crossing) and the loop WARNS (`structure-load-stuck`, again at each
 * doubling of the streak). An observability knob, not a contract: the
 * routine creation race resolves in one or two cycles, so any streak
 * this long names a root whose piece cannot start — the OW46 class
 * (a demanded piece whose program docs never materialized parks in the
 * retry arm forever, invisible in the aggregate `structureLoadDeferred`
 * and logged only at debug level). */
export const STRUCTURE_LOAD_STUCK_AFTER = 8;

/** What one demanded root's structure-load attempt resolved: the verdict its
 * caller acts on, and every chain terminus the attempt read a pattern pointer
 * at — the demanded instance's, plus the space fallback's where that ran. A
 * `no-pattern-meta` verdict is the joint answer of those documents, so a
 * caller putting the question again puts it to all of them. */
type StructureLoadAttempt = {
  verdict: EnsurePieceVerdict;
  termini: readonly OwningRootAddress[];
};

/** Consecutive cycles a feed record's store refresh may fail before the
 * loop gives the space up to a `loop-failed` park (see
 * `SpaceServer.#refreshHeldDocuments`). Bounded so a permanently failing
 * engine read parks rather than spins, and above one so a single failed
 * read costs a retry rather than a tenure. */
export const STORE_REFRESH_ATTEMPTS = 3;

/** Consecutive pre-queue drain deferrals (the arrival-order barrier's
 * view-lag, sidecar-sync-failure, and queue-time-throw arms) after
 * which the blocking key counts as STUCK (`stats.events.preQueueDeferralStuck`, once per
 * crossing) — the pre-queue mirror of `STRUCTURE_LOAD_STUCK_AFTER`.
 * Neither arm reaches the queued class's `#eventDeferrals`, so the §5
 * DROP hardening never applies before queueing; this counter is the
 * detectability floor, and the order-preserving hardening (a persistent
 * streak becomes a notice IN ARRIVAL POSITION) is the OW45 row's owed
 * follow-up. */
export const EVENT_PREQUEUE_STUCK_AFTER = 8;

/** The sanctioned internal stamp kind's durable action id (serving-loop.md
 * §3d, RULED 2026-08-05: stage F names the kinds when it installs the
 * seal destination). */
const WATERMARK_ACTION_ID = "server-execution/watermark";

/** The acked-effect retirement's durable action id (Phase 4,
 * protocol.md §5: "the next wave retires acked entries" — a
 * bookkeeping-stamped wave write among protocol.md §1's
 * service-identity writes; serving-loop.md §3d names it with the
 * watermark advance). */
const EFFECTS_RETIREMENT_ACTION_ID = "server-execution/effects-retirement";

export type SpaceServerPolicy = {
  /** serving-loop.md §3's consequence-flush deadline T_flush (order
   * 50–100 ms; a policy knob tuned in Phase 6 — the toolshed bootstrap
   * reads SERVER_EXECUTION_FLUSH_DEADLINE_MS). */
  flushDeadlineMs?: number;

  /**
   * Injected wall clock for deterministic flush-deadline verification. A
   * settle reads its deadline off this clock, and whether the deadline has
   * passed. The timer that cuts a settle mid-await counts real time
   * regardless.
   */
  flushDeadlineNow?: () => number;

  /**
   * The longest deadline a settle may grow to. A cycle whose settle the
   * deadline cut hands the next cycle a deadline twice as long, up to this,
   * and a cycle whose settle reached quiescence, or a loop that found no
   * work, hands it `flushDeadlineMs` again. Unset, or no longer than
   * `flushDeadlineMs`, every settle takes `flushDeadlineMs`. The toolshed
   * bootstrap reads SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS.
   */
  flushDeadlineMaxMs?: number;

  /** DIAGNOSTIC (tests): the deadline each settle takes, as it begins. */
  onFlushDeadline?: (deadlineMs: number) => void;

  /** DIAGNOSTIC (tests): whether the deadline cut each settle, as it ends. */
  onSettleEnded?: (exhausted: boolean) => void;

  /** Phase 6 (serving-loop.md §5's per-space budgets; README §3.8):
   * cap on dispatched-but-unsettled NETWORK effects per space —
   * "outstanding LLM calls". Undefined = unbounded. */
  maxOutstandingEffects?: number;

  /** Phase 6: per-space network-effect egress pacing (dispatches per
   * second, token bucket). Undefined = unpaced. */
  egressRatePerSecond?: number;

  /** OW45 arm-B stage 1 (review F2): the bound on each pattern-source
   * fetch of the tenure's awaited space-root ensure. The ensure's
   * resolve path can point at a remote host, and only a park ends a
   * tenure — so an unbounded fetch would let one silent host hold the
   * first cycle open forever while the tenure keeps the lease (no
   * failover, events queueing, no loop-failed park). A fetch past it
   * fails the ensure into its counted-failure arm and the tenure
   * proceeds serving. The rest of the ensure — the compile and the
   * creation — is awaited to its end, so the cycle's lifecycle verbs
   * run against the root it made (DEFAULT_ROOT_ENSURE_DEADLINE_MS). */
  rootEnsureDeadlineMs?: number;

  /** serving-loop.md §1's IDLE_PARK_MS. */
  idleParkMs?: number;

  /**
   * How long the host keeps the runtime of a space that parked idle, for
   * the space's next tenure to serve with (read by the ExecutorHost;
   * serving-loop.md §1, "Parking"). `0` disposes every runtime at its
   * park.
   */
  parkedRuntimeRetentionMs?: number;

  /**
   * How many parked runtimes the host keeps at once, across its spaces
   * (read by the ExecutorHost); keeping one more disposes the
   * longest-kept. `0` disposes every runtime at its park.
   */
  maxParkedRuntimes?: number;

  /** OW54's owner-ratified cumulative confirmed failed-state budget. */
  deliveryFailureBudgetMs?: number;

  /** Injected wall clock for deterministic delivery-budget verification. */
  deliveryFailureNow?: () => number;

  /** How long a served event waits for its pattern's program closure to
   * arrive in the space before the absence is a delivery failure
   * (PROGRAM_CLOSURE_GRACE_MS; events.md §5). */
  programClosureGraceMs?: number;

  /** Deadline on the park's runtime dispose (park LIVENESS): a serving
   * runtime killed mid-wave can hang `runtime.dispose()` forever, and a
   * park gated on it never resolves `whenParked` — wedging every
   * chained recovery. On overrun the dispose is abandoned (loudly,
   * counted) and the park completes anyway. */
  parkDisposeTimeoutMs?: number;

  /** The host's failure-park re-activation backoff (read by the
   * ExecutorHost, not the SpaceServer): after N consecutive parks of one
   * space other than idle parks and parks on a rival's lease, its next
   * re-activation is delayed `min(base·2^(N−1), max)` — a permanently
   * failing space rebuilds at a bounded rate. An idle park or a
   * successfully committed wave clears the streak. */
  failureParkBackoffBaseMs?: number;

  failureParkBackoffMaxMs?: number;

  /**
   * Serve the serving runtime's HOME-space reads straight from the
   * engine: a document the replica does not hold is read synchronously
   * on first access, a `sync()` resolves from the engine without a
   * session watch, and the feed's admitted commits refresh the
   * documents the replica holds (`IStorageManager.installStoreReadThrough`
   * and `integrateStoreWrites`). Off, every load rides the loopback
   * session and the memory server's schema walk delivers the closure.
   * Foreign-space reads stay on the session either way. The toolshed
   * bootstrap reads SERVER_EXECUTION_STORE_READ_THROUGH.
   */
  storeReadThrough?: boolean;

  /**
   * Leave a wave's commit in flight to the sink while the next cycle drains
   * and settles, and finish it there, ahead of that cycle's own commit
   * decision. The wave machinery already lets a cycle's seals open a wave
   * over the predecessor's commit (`noteOwnWaveCommit`); this makes that
   * the cycle's shape rather than its exception, so a commit that crosses
   * a thread boundary costs the loop only what the next drain and settle
   * do not cover. A cycle that ran a lifecycle verb commits inline, since
   * the verb's receipt reads the outcome. The toolshed bootstrap reads
   * SERVER_EXECUTION_OVERLAP_COMMIT.
   */
  overlapWaveCommit?: boolean;

  /**
   * Keep the currency index of the space's store (serving-loop.md §3b): at
   * each quiescent point, record what the pieces that ran read, write and
   * vouch for, and judge each root awaiting its first structure load against
   * it. `record` loads every root regardless and counts the roots the store
   * could have served, and the pieces a judgment was wrong about
   * (`currency.falseClean`). `skip` leaves a root the store can serve
   * unloaded and its piece unstarted, until an input marks the piece, a
   * slice that read a clock expires (`currency.expiryWakes`), or a session's
   * demand reaches an instance it does not vouch for (§1), and starts
   * nothing else on the index's account: a root that is stale only through
   * what is upstream of it is loaded as a refused one is. `start-upstream`
   * does what `skip` does and starts the pieces upstream of such a root, and
   * of a running piece that is stale the same way, holding the watermark
   * meanwhile (§1, "A root stale upstream"). Unset, nothing is recorded or
   * judged. The toolshed bootstrap reads
   * SERVER_EXECUTION_CURRENCY_INDEX.
   */
  currencyIndex?: CurrencyIndexMode;

  /**
   * The epoch the currency index records under and trusts: a piece recorded
   * under another epoch is started. Unset, it is `DEFAULT_CURRENCY_EPOCH`,
   * under which the records of every build are trusted, including one that
   * computed a stored output as this build would not. Naming a new epoch is
   * how an operator stops trusting every record stored so far. The toolshed
   * bootstrap reads SERVER_EXECUTION_CURRENCY_EPOCH.
   */
  currencyEpoch?: string;
};

/**
 * What finishing a wave needs of the cycle that closed it: the settle's
 * verdict and the advance it computed, read after the commit's outcome.
 */
type WaveFinishContext = {
  exhausted: boolean;
  batchHead: number;
  drainedEvents: number;
  advanceTo: number;
  advanceSealed: boolean;
  settleAdvanceFrom: number | undefined;
  settleAdvanceGeneration: number | undefined;

  /** The currency records taken as the wave closed, if any were. */
  currency: CurrencySnapshot | undefined;
};

/**
 * One drained copy of an event, from its queuing to the wave outcome that
 * speaks for it: `queued` until its seal is accepted, `marked` once its
 * consequence mark rides a wave, `wave` being that wave where it is known.
 */
type DrainGuard = {
  phase: "queued" | "marked";
  wave: WaveAccumulator | undefined;
};

/** A wave commit a cycle started and left for a later step to finish. */
type CommitInFlight = {
  closing: WaveAccumulator;
  outcome: Promise<WaveCommitOutcome>;
  finish: WaveFinishContext;
};

/**
 * What a SpaceServer hands `SpaceServerOptions.createWaveCommitSink`: the
 * tenure's identity for its commits and the engines it reads.
 */
export type WaveCommitSinkDeps = {
  space: MemorySpace;
  engine: Engine.Engine;
  /** The resolved engine of a foreign space a wave crossed into. */
  foreignEngineFor: (space: MemorySpace) => Engine.Engine;
  /** The tenure's holder, the session its derived commits are keyed under. */
  sessionId: string;
  localSeqRef: { value: number };
};

/** What a SpaceServer hands its runtime factory (see
 * SpaceServerOptions.createRuntime). */
export type RuntimeFactoryContext = {
  /** The tenure's store read-through, present under
   * `SpaceServerPolicy.storeReadThrough`, for a factory to install on its
   * storage manager before any home-space read it performs itself. */
  storeReadThrough?: StoreReadThrough;

  /** The co-hosted memory server's read authority probe, which the serving
   * manager resolves a foreign scoped read's grant with (protocol.md §2's
   * grant-scoped read), for a factory to hand its storage manager. A
   * SpaceServer always supplies one and installs it on the returned
   * runtime's manager either way; a factory run with none builds a manager
   * that refuses every foreign scoped read until one is installed. */
  foreignScopedReadGrant?: ForeignScopedReadGrant;

  /**
   * The deployment's route to each space's owner
   * (`serving-loop.md` §2), present while the host has one, for
   * a factory to hand its storage manager: a session the manager opens as a
   * space's own key, the genesis of a space the serving runtime creates,
   * then dials that space's owner instead of this process's server.
   */
  route?: RouteOptions;
};

/**
 * A space's events whose handler's run held the thread of a serving worker
 * the pool ended (serving-loop.md §2, "The watchdog"), each with the reason
 * its consequence states, keyed by its stream entry (`runEventKey()`).
 */
export type FailedEvents = Map<
  string,
  { readonly event: RunEvent; readonly reason: string }
>;

export type SpaceServerOptions = {
  space: MemorySpace;
  server: HostMemoryServer;
  engine: Engine.Engine;

  /**
   * The events of the space whose handlers are not run (events.md §5): the
   * drain writes each one's reason as its consequence instead, and removes it
   * from here once that consequence has committed. The host shares the map
   * across the space's tenures.
   */
  failedEvents?: FailedEvents;

  /** The service identity (DID) the DR1 holder is minted from — also the
   * loopback session's principal, which is what the read-row admission
   * matches (protocol.md §2). */
  serviceIdentity: string;

  /** Build the serving runtime over the LOOPBACK storage plane
   * (serving-loop.md §1 plane (a)). The factory owns auth and options;
   * the SpaceServer asserts the posture (flag ON). A factory that reads
   * the home space before returning installs `context.storeReadThrough`
   * on its storage manager first, when the context carries one; the
   * SpaceServer installs it on the returned runtime either way. */
  createRuntime: (context: RuntimeFactoryContext) => Promise<{
    runtime: Runtime;
    dispose: () => Promise<void>;
  }>;

  /** The process-lifetime localSeq counter for this space's wave sink
   * (engine-wave-sink.ts's replay keying — the host owns it). */
  localSeqRef: { value: number };

  /** The host's shared counters (serving-loop.md §7). */
  stats: ServingLoopStats;

  /** OW45 arm-B stage 1, RULED 2026-08-24 (the owner, verbatim in the
   * stage-1 report): production spaces always get a default pattern —
   * "in production there is no reason for a space to not have a
   * default pattern" — but tests may switch the tenure's space-root
   * ensure OFF ("for tests this is annoying overhead … a setting in
   * the in-memory version"). Default ON; `false` disables the
   * activation arming entirely (no ensure, no skip, no re-arm, no
   * counter movement). Per-space discrimination is explicitly
   * DEFERRED by the same ruling — this is a whole-instance switch,
   * never a policy about which spaces deserve roots. */
  ensureSpaceRoots?: boolean;

  policy?: SpaceServerPolicy;
  onParked?: (reason: string) => void;

  /**
   * Offered the tenure's runtime when the tenure parks idle, in place of
   * disposing it (serving-loop.md §1, "Parking"). Returns the fenced
   * instance holding it when the caller keeps it, and `undefined` to have
   * the tenure dispose it as usual. A park for any other reason disposes
   * its runtime without asking: a failed loop or a host
   * closing leaves nothing a successor should build on.
   */
  retainParkedRuntime?: (
    handle: ParkedRuntimeHandle,
  ) => ParkedServingRuntime | undefined;

  /** Internal deterministic-verification seam around the engine-direct wave
   * sink. Production omits it; tests can causally reject one identified wave
   * without replacing storage or parsing logs. */
  decorateWaveCommitSink?: (
    sink: WaveCommitSink,
    space: MemorySpace,
  ) => WaveCommitSink;
  /**
   * Builds the tenure's wave commit sink in place of the engine-direct one,
   * for a host whose store writer is elsewhere: the sink it returns carries
   * each commit to that writer. Omitted, the tenure commits through
   * `EngineWaveCommitSink` against its own engine.
   */
  createWaveCommitSink?: (deps: WaveCommitSinkDeps) => WaveCommitSink;

  /**
   * The host's routed plane (`serving-loop.md` §5): present, the
   * tenure's outbox delivers each append to the target's owner through a
   * scope of it, held for the tenure. Absent, the appends are delivered to
   * this process's server.
   */
  route?: RoutedPlane;

  /**
   * The origins at which the deployment reads a space its owner's site
   * table records at their own toolshed (serving-loop.md §2, "A space hosted
   * by the owner's own toolshed"). Present, each tenure reads the site table
   * in its space's owner's home before anything else runs, reads each space
   * it records at an allowed origin there, and writes into none. Absent, no
   * site table is read.
   */
  spaceHostOrigins?: SpaceHostOrigins;

  /** Fired on each successfully committed wave — the host's
   * failure-streak reset signal (real served progress, as opposed to an
   * activation that merely got as far as building a runtime). */
  onWaveCommitted?: () => void;

  /** DIAGNOSTIC (tests): called as each wave cycle ends — committed or
   * not, and thrown or not. Most of the loop's counters — coverage
   * accounting, the demand pass's structure loads, the watermark clamp
   * — move inside a cycle and are visible only as numbers afterwards.
   * See `docs/development/waiting-in-tests.md`. */
  onWaveCycle?: () => void;

  /**
   * Called each time the loop suspends on its input wait, the one place a
   * tenure's work comes to rest. `ExecutorHost.whenQuiescent()` counts these.
   */
  onLoopRest?: () => void;

  /** DIAGNOSTIC (tests): called as each drain pass ends, with the
   * number of events it queued — `stats.events.processed` moves here.
   * A pass ends before the settle that follows it, so this is earlier
   * than the cycle edge above by as much as a flush deadline. */
  onEventDrainPass?: (queued: number) => void;

  /** DIAGNOSTIC (tests): called beside each deferral counter as a
   * served dispatch defers. A dispatch defers from the scheduler, which
   * runs free while a drain pass waits on a sidecar's sync, so this
   * fires inside a pass rather than at its end. */
  onEventDeferred?: () => void;

  /** DIAGNOSTIC (tests): called beside each `drainInFlightSkips`
   * increment, naming the event whose re-drain the in-flight guard
   * turned away. The check happens inside a drain pass, and so does
   * this. */
  onDrainInFlightSkip?: (eventId: string) => void;

  /** DIAGNOSTIC (tests): forwarded to this tenure's outbox — see
   * `SpaceOutbox`. */
  onEffectRetired?: () => void;

  /** DIAGNOSTIC (tests): the outcome of each space-root ensure attempt,
   * reported as the counters beside it move. The counters can only be
   * polled; a test that has to act once an attempt has landed waits on
   * this instead. */
  onRootEnsure?: (
    outcome:
      | "created"
      | "resolved"
      | "awaiting-creator"
      | "skipped-no-owner"
      | "failed",
  ) => void;
};

/** The flush deadline a policy that names none takes (serving-loop.md §3). */
export const DEFAULT_FLUSH_DEADLINE_MS = 100;

/**
 * The currency epoch a policy that names none takes
 * (`SpaceServerPolicy.currencyEpoch`). It is one fixed value, the same for
 * every build and every process, so a serving loop trusts the records of
 * each loop that ran under it, whichever build that was. A record names its
 * epoch by value: a change to this one leaves every record stored under it
 * of another epoch, for every deployment at once.
 */
export const DEFAULT_CURRENCY_EPOCH = "default";

const DEFAULT_IDLE_PARK_MS = 30_000;
const DEFAULT_PARK_DISPOSE_TIMEOUT_MS = 5_000;

/**
 * Awaits `pending`, a runtime dispose, under the park's dispose deadline
 * (`SpaceServerPolicy.parkDisposeTimeoutMs`). Rejects as `pending` does
 * when it fails in time. On overrun the dispose is abandoned: counted in
 * `stats.parkDisposeTimeouts`, logged as an error with `overrun`'s
 * message, and left running with its eventual outcome logged, while the
 * returned promise resolves.
 */
export async function awaitDisposeTimeboxed(
  pending: Promise<void>,
  options: {
    policy: SpaceServerPolicy | undefined;
    stats: ServingLoopStats;
    space: string | undefined;
    overrun: (timeoutMs: number) => string;
  },
): Promise<void> {
  const timeoutMs = options.policy?.parkDisposeTimeoutMs ??
    DEFAULT_PARK_DISPOSE_TIMEOUT_MS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const winner = await Promise.race([
    pending.then(
      () => "disposed" as const,
      () => "failed" as const,
    ),
    new Promise<"timeout">((resolve) => {
      timer = setTimeout(() => resolve("timeout"), timeoutMs);
    }),
  ]);
  if (timer !== undefined) clearTimeout(timer);
  // Re-awaited so that the caller sees the dispose's own error.
  if (winner === "failed") return pending;
  if (winner === "disposed") return;
  options.stats.parkDisposeTimeouts += 1;
  logger.error("park-dispose-timeout", options.overrun(timeoutMs));
  // The abandoned dispose keeps running; observe its eventual fate so a
  // late completion is visible and a late rejection never becomes an
  // unhandled rejection.
  pending.then(
    () => {
      logger.warn("park-dispose-late", () => [
        `space ${options.space}: abandoned park dispose completed late`,
      ]);
    },
    (error) => {
      logger.warn("park-dispose-late-failed", () => [
        `space ${options.space}: abandoned park dispose failed late`,
        error,
      ]);
    },
  );
}

/**
 * Phase 5's foreign re-mark decision (serving-loop.md §3b's cross-space
 * bullet; §6 step 2): the (action, instance) set whose recorded FOREIGN
 * inputs moved — each basis row whose `entity_space` is not the home
 * space is judged against THAT space's own co-hosted engine's head,
 * exactly like the home scan judges home rows. Returns only instances
 * NOT already in `alreadyStale` (the home scan's findings), in row
 * order. Extracted from the activation scan so the decision is
 * unit-pinned (the F5 fix — the catch in `activate` converts any
 * breakage here into a `basis-foreign-remark-failed` warn, an
 * invisible-by-design degradation, so the helper itself must hold the
 * test surface).
 */
export async function selectForeignStaleInstances(
  engine: Engine.Engine,
  scope: { branch: string; space: string },
  engineForSpace: (space: MemorySpace) => Promise<Engine.Engine>,
  alreadyStale: ReadonlyArray<{ action: string; actionScopeKey: string }>,
  /** Whether another server holds `space` (a space at a host the launch
   * names): its head is not in this process's store, and opening an engine
   * there would make one, so an instance that read it counts as stale. */
  heldElsewhere: (space: MemorySpace) => boolean = () => false,
): Promise<Array<{ action: string; actionScopeKey: string }>> {
  const foreignRows = selectForeignBasisRows(engine, scope);
  const staleKeys = new Set(
    alreadyStale.map((entry) => `${entry.action}\0${entry.actionScopeKey}`),
  );
  const added: Array<{ action: string; actionScopeKey: string }> = [];
  for (const row of foreignRows) {
    const key = `${row.action}\0${row.actionScopeKey}`;
    if (staleKeys.has(key)) continue;
    if (heldElsewhere(row.entitySpace as MemorySpace)) {
      staleKeys.add(key);
      added.push({ action: row.action, actionScopeKey: row.actionScopeKey });
      continue;
    }
    const foreignEngine = await engineForSpace(row.entitySpace as MemorySpace);
    const head = Engine.selectDocHead(foreignEngine, {
      id: row.entity,
      scopeKey: row.entityScopeKey,
    });
    if (head > row.seq) {
      staleKeys.add(key);
      added.push({
        action: row.action,
        actionScopeKey: row.actionScopeKey,
      });
    }
  }
  return added;
}

/** The dedupe key of a demanding (principal, session) pair in the
 * registry (stage B): both components, so two sessions of one user are
 * two demanders (a node beneath the root may narrow to session for that
 * user). */
const demanderPairKey = (identity: ScopeKeyIdentity): string =>
  `${identity.principal ?? ""}\0${
    identity.sessionId === undefined ? "" : String(identity.sessionId)
  }`;

/**
 * The demanding identities of `pieceRootIds`, each (principal, session) pair
 * once: the pairs `demandersByKey` records for every registry key that one of
 * `keyIndexes` files under one of the roots, then `transient`. A key an index
 * still files under a root after its pairs were retired contributes none.
 *
 * `recordedByRoot` holds, by pair key, the recorded pairs of each root it has
 * an entry for, and gains an entry for each root it lacks one for. Its
 * entries hold only while the registry is unchanged, so the caller empties it
 * at every change to `keyIndexes` or `demandersByKey`.
 */
export function demandersOfRoots(
  pieceRootIds: readonly string[],
  keyIndexes: ReadonlyArray<ReadonlyMap<string, ReadonlySet<string>>>,
  demandersByKey: ReadonlyMap<string, ReadonlyMap<string, ScopeKeyIdentity>>,
  transient: Iterable<ScopeKeyIdentity>,
  recordedByRoot = new Map<string, ReadonlyMap<string, ScopeKeyIdentity>>(),
): ScopeKeyIdentity[] {
  const demanders = new Map<string, ScopeKeyIdentity>();
  for (const rootId of pieceRootIds) {
    let recorded = recordedByRoot.get(rootId);
    if (recorded === undefined) {
      recorded = recordedDemandersOfRoot(rootId, keyIndexes, demandersByKey);
      recordedByRoot.set(rootId, recorded);
    }
    for (const [pairKey, identity] of recorded) {
      if (!demanders.has(pairKey)) demanders.set(pairKey, identity);
    }
  }
  for (const identity of transient) {
    const pairKey = demanderPairKey(identity);
    if (!demanders.has(pairKey)) demanders.set(pairKey, identity);
  }
  return [...demanders.values()];
}

/**
 * Helper for `demandersOfRoots()`, which returns the pairs `demandersByKey`
 * records for the keys `keyIndexes` file under `rootId`, by pair key, each
 * pair once and in the order the indexes, their keys, and each key's pairs
 * are listed.
 */
function recordedDemandersOfRoot(
  rootId: string,
  keyIndexes: ReadonlyArray<ReadonlyMap<string, ReadonlySet<string>>>,
  demandersByKey: ReadonlyMap<string, ReadonlyMap<string, ScopeKeyIdentity>>,
): Map<string, ScopeKeyIdentity> {
  const recorded = new Map<string, ScopeKeyIdentity>();
  for (const index of keyIndexes) {
    for (const key of index.get(rootId) ?? []) {
      for (const [pairKey, identity] of demandersByKey.get(key) ?? []) {
        if (!recorded.has(pairKey)) recorded.set(pairKey, identity);
      }
    }
  }
  return recorded;
}

/**
 * Whether `id` is of a class that leads to no piece, so that a demand for
 * it owes no structure load (RULED 2026-08-07): the watermark document is
 * the settledness subscription, the effects document is a session-scoped
 * value document every client of a serving space subscribes to
 * (protocol.md §5), and a `cid:` document is a content-addressed bundle.
 * None carries a pattern pointer or a back-link to a document that does.
 * The remaining `of:` ids cannot be told apart by class, and the terminal
 * state of the structure load covers the ones that are no piece's.
 */
const neverAPieceRootId = (id: string): boolean =>
  id === SERVER_EXECUTION_WATERMARK_DOC_ID ||
  id === SERVER_EXECUTION_EFFECTS_DOC_ID ||
  id.startsWith("cid:");

/**
 * Whether the demand key `key` names `identity`'s own session instance of a
 * document that can lead to a piece. A document of a class that leads to no
 * piece (`neverAPieceRootId()`) is not one: every client of a serving space
 * watches its own session's instance of the effects document.
 */
const isOwnSessionKey = (key: string, identity: ScopeKeyIdentity): boolean => {
  if (!key.startsWith("session:") || identity.sessionId === undefined) {
    return false;
  }
  const sep = key.indexOf("\0");
  if (neverAPieceRootId(key.slice(sep + 1))) return false;
  return key.slice(0, sep) === resolveScopeKey("session", identity);
};

/**
 * Whether `id` names a `computed:` document, the result of a derivation. It
 * carries no pattern pointer and does carry a `result` back-link to the
 * piece that derives it (`docs/specs/space-model/4-cells.md`), which a
 * structure load follows as it follows an argument's. A session is sent
 * many of them for each piece it watches, so one is a structure-load root
 * only when a demand names it as a root, or when it holds no value and no
 * node here writes it (serving-loop.md §1, "A computed document a demand
 * names").
 */
const isComputedId = (id: string): boolean =>
  entityKindOfIdString(id) === "computed";

/**
 * A pattern-lifecycle verb the serving loop runs on the space's runtime on
 * a requester's behalf — an `upload`, `instantiate`, or `setsrc` request
 * (docs/features/server-pattern-lifecycle.md). The loop runs `run` as a
 * step of a wave cycle, ahead of that cycle's event drain, so a transaction
 * the verb seals joins the cycle's wave, and one it stamps `directCommit`
 * commits to the store on its own. The request settles once that wave has
 * committed and `confirm` has passed.
 */
export type LifecycleVerb<T> = {
  /** The verb's name, for logs. */
  name: string;

  /** Runs the verb on the serving runtime and returns its receipt. */
  run: (runtime: Runtime) => Promise<T>;

  /**
   * Reads the durable state the verb was to leave and throws when it is
   * not there. Called after the carrying wave's commit step, so it is
   * the request's durability witness: a seal's acceptance is not
   * durability, since the wave commit can withdraw a contribution
   * (serving-loop.md §3d), and a withdrawn contribution leaves no trace
   * for this read to find.
   */
  confirm?: (runtime: Runtime, receipt: T) => Promise<void>;

  /**
   * The document ids of the piece roots the verb staged, which the loop
   * takes as warm demand for the rest of the tenure — the identity-less
   * root key the explicit warm request uses (serving-loop.md §1) — so the
   * cycle's demand pass loads and derives them. The verb's own commit is
   * the loop's, never its input, and a graph instantiated ahead of any
   * demand is not live; naming the root here is what gets a staged piece
   * derived. The receipt does not wait for that derivation: it follows
   * the wave commit, when the piece is durable and the loop owes its
   * first run.
   */
  demandRoots?: (receipt: T) => ReadonlyArray<string>;
};

/**
 * The message a queued verb rejects with when its space parks before the
 * verb ran; the host runs such a verb again on the successor tenure.
 */
export const LIFECYCLE_VERB_SPACE_PARKED =
  "the space parked before the lifecycle verb ran";

/**
 * The park reason of a tenure ended because its space is deleted
 * (serving-loop.md, "A deleted space"). The host starts no tenure for the
 * space again.
 */
export const SPACE_DELETED_PARK = "space-deleted";

/** The reason carried by a seal a tenure refuses once it has parked. */
export const SEAL_AFTER_PARK_REFUSED = "seal-after-park-refused";

type QueuedLifecycleVerb = {
  verb: LifecycleVerb<unknown>;
  resolve: (receipt: unknown) => void;
  reject: (error: unknown) => void;
};

type RanLifecycleVerb = QueuedLifecycleVerb & {
  outcome: { failed: false; ok: unknown } | { failed: true; error: unknown };

  /**
   * The verb's own contributions, each by the wave it sealed into and its
   * index there — what the wave's commit outcome is read by to settle the
   * verb. Empty when the verb sealed nothing.
   */
  contributions: ReadonlyArray<{ wave: WaveAccumulator; index: number }>;

  /** The roots the verb named as demand, loaded once its wave committed. */
  demandRoots: ReadonlyArray<string>;

  /**
   * Every space-scoped document the verb's transactions wrote, the roots
   * included — what the warm re-announcement carries.
   */
  stagedWrites: ReadonlyArray<{ id: string; scopeKey: "space" }>;

  /**
   * The store seqs of the verb's direct commits, durable before the verb
   * returned; the latest of them and the cycle's wave commit is the seq the
   * warm re-announcement names.
   */
  directCommitSeqs: ReadonlyArray<number>;
};

/**
 * Why a lifecycle verb's writes are not durable after its cycle's serving
 * step, read off `served`, the wave that step committed and its outcome:
 * no wave or a different one was served, the wave aborted, or one of the
 * verb's own `contributions` was dropped, partly dropped, or requeued at
 * the commit. `undefined` when every contribution committed, or when the
 * verb sealed nothing. Throws where the outcome has no disposition for a
 * contribution, which the commit owes for each one it was handed.
 */
export function lifecycleVerbNotDurable<W>(
  contributions: ReadonlyArray<{ wave: W; index: number }>,
  served:
    | {
      wave: W;
      outcome: Pick<WaveCommitOutcome, "aborted" | "dispositions">;
    }
    | undefined,
): string | undefined {
  for (const { wave, index } of contributions) {
    if (served === undefined || served.wave !== wave) {
      return "the wave carrying its writes was not committed";
    }
    if (served.outcome.aborted !== undefined) {
      return `the wave carrying its writes aborted (${served.outcome.aborted})`;
    }
    const disposition = served.outcome.dispositions[index];
    if (disposition === undefined) {
      throw new Error(
        `the wave commit gave no disposition for contribution ${index}`,
      );
    }
    if (disposition.kind !== "committed") {
      return `a contribution of its was ${disposition.kind} at the wave commit`;
    }
  }
  return undefined;
}

/**
 * What a running lifecycle verb's transactions sealed so far: the
 * space-scoped documents they write, each accepted seal's contribution by
 * wave and index, and the store seqs of its direct commits.
 */
type RunningLifecycleVerb = {
  writes: Map<string, { id: string; scopeKey: "space" }>;
  contributions: { wave: WaveAccumulator; index: number }[];
  directCommitSeqs: number[];
};

/**
 * Compares the seqs of two stream entries in the order the drain delivers
 * them: by seq, seq-less legacy entries last.
 */
function deliveryOrder(a: number | undefined, b: number | undefined): number {
  return (a ?? Number.MAX_SAFE_INTEGER) - (b ?? Number.MAX_SAFE_INTEGER);
}

/** Where a durable stream entry sits, by the identity no compaction moves. */
type StreamEntryAddress = {
  /** The stream's sidecar document. */
  readonly sidecarId: string;

  /** The entry's event. */
  readonly eventId: string;

  /** The entry's arrival position, `0` for a seq-less entry. */
  readonly seq: number;
};

/**
 * The key an origin follow is remembered by: the result document's address,
 * scope included, since a scoped instance of a piece is a document of its
 * own, with its own pattern pointer and origin where it carries them.
 */
function originFollowKey(root: OwningRootAddress): string {
  return addressKey({ ...root, path: [] });
}

/**
 * One space's serving loop. The SpaceServer IS the seal destination — a
 * stable dispatcher over rotating wave accumulators, so an action tx
 * that commits between waves opens the next wave rather than erroring
 * (natural double-buffering: commits arriving mid-wave belong to the
 * NEXT wave, serving-loop.md §3).
 */
export class SpaceServer implements TransactionSealDestination {
  readonly #options: SpaceServerOptions;
  readonly #holder: string;
  #lease: ExecutionLeaseCycle | undefined;
  /**
   * The deadline the next settle takes where the one before it was cut,
   * under `flushDeadlineMaxMs`; unset where the last settle reached
   * quiescence or the loop found no work.
   */
  #grownFlushDeadlineMs: number | undefined;
  #runtime: Runtime | undefined;
  #viewPlanPublisher = new ViewPlanPublisher();
  #disposeRuntime: (() => Promise<void>) | undefined;

  /** The fenced runtime this tenure handed over when it parked idle. */
  #retainedAs: ParkedServingRuntime | undefined;

  /**
   * Whether this tenure refused a write because it had parked. A runtime
   * that tried to write after its park is never offered on.
   */
  #refusedWriteAfterPark = false;

  #sink: WaveCommitSink | undefined;

  /** The drain's IN-FLIGHT copies (stage C tuning, T3's companion guard
   * — see `events.drainInFlightSkips`): eventId → phase. A re-drain must
   * not queue a SECOND copy of an entry whose first copy is still queued,
   * shaper-held, running, OR whose consequence mark is sealed into a wave
   * the store has not yet committed. Phases: `queued` — the copy sits in
   * the scheduler (queued/held/running) and nothing of it has reached a
   * wave; `marked` — a consequence (the handler tx's mark, or the
   * drain's error/drop notice) is sealed into, or being staged for, an
   * OPEN wave. Release points, each a store-visible or provably-markless
   * end of the copy: the WAVE OUTCOME (`committedEventIds` ∪
   * `requeuedEventIds` after `commitWave` — every abort arm reports its
   * event-handler contributions as requeued), a DEFERRED dispatch (no
   * mark, `#armDeferredRescan` retries), the queued copy's final callback
   * while still `queued` (an aborted run — no mark), a notice that
   * failed to stage/seal, and park (the queue dies
   * with the runtime). Releasing at the copy's SEAL was not enough (self-
   * review finding 1): the mark rides an uncommitted wave while the entry
   * is still pending in the store, and a re-drain that hit a real await
   * in that window queued the second copy. Every id here was queued WITH
   * its `streamEntry` (the mark path), which is #5969's stated safety
   * condition for skipping a re-drain on the strength of another copy;
   * the LT1 in-process cascade copy (no streamEntry) is a different
   * producer and is deliberately NOT tracked here. A `marked` copy whose
   * seal was accepted records the wave it sealed into, and only that
   * wave's outcome releases it: another wave can name the same event
   * through a sibling contribution, and with a commit left in flight
   * that wave can finish after the copy was queued, so a release on the
   * id alone would let the next drain queue the copy a second time. A
   * notice staged for a wave not yet known, or a `queued` copy that has
   * not sealed, records no wave; a `queued` copy is released by no
   * outcome at all. */
  readonly #drainInFlight = new Map<string, DrainGuard>();

  #currentWave: WaveAccumulator | undefined;
  #sealChain: Promise<unknown> = Promise.resolve();
  #feed: AdmittedCommitNotice[] = [];
  #feedArrived: PromiseWithResolvers<void> | undefined;

  /** Resolved by the loop's next suspension on its input wait, or the park. */
  #nextRest = Promise.withResolvers<void>();

  /** The feed record whose store refresh is failing and how many cycles in
   * a row it has: the drain holds that record and everything behind it for
   * the next cycle, and gives up at `STORE_REFRESH_ATTEMPTS`. */
  #storeRefreshFailure: { seq: number; attempts: number } | undefined;

  /**
   * Whether a shadow flip fired while no input waiter was installed; consumed
   * by the next `#waitForInput()` so the wake is never dropped between cycles.
   */
  #pendingShadowFlipWake = false;

  #inputHead = 0;

  /** Highest NON-self-echo seq drained — the watermark's advance
   * target. The loop's own derived commits return on the feed above W
   * and must not count as coverage-owed input, or every wave commit
   * would trigger a watermark-only successor chasing its own seq — a
   * self-inflicted commit storm (the v1 failure class §7's
   * amplification budget exists to catch). S1 (RULED 2026-08-19,
   * protocol.md §4) covers the same tail WITHOUT the storm: the
   * drain-settle quiescence advance below fires at most once per
   * quiescence transition — armed only by CONTENT-carrying derived
   * commits, never by its own bookkeeping-only commit. */
  #coverageHead = 0;

  #watermark = 0;

  /** S1 (RULED 2026-08-19): this loop's own committed derived seqs still
   * ABOVE the watermark — the drain-settle quiescence advance's
   * contiguity domain. The advance walks upward from its coverage base
   * strictly over seqs in this set (engine seqs are dense — MAX(seq)+1
   * inside the insert transaction — so an in-flight authored notice, a
   * late-authored record, or any foreign commit above the base is a
   * hole the walk stops at: fail-closed, never covering a seq the loop
   * has not accounted). Pruned as W advances; BOUNDED (combined review
   * 2026-08-19, F7) so a space whose W is persistently CLAMPED (a
   * wedged shadow floor — already surfaced as `watermarkClamped`
   * churn) cannot grow it without limit: past the cap the OLDEST entry
   * is evicted, which can only open a hole at the walk's base — the
   * advance then stops below the evicted seq (fail-closed, the pre-S1
   * posture for that tail), never claims an unaccounted one. On a
   * healthy space the prune-at-advance keeps the set near-empty and
   * the bound is never reached. */
  readonly #ownDerivedSeqs = new Set<number>();

  static readonly #MAX_OWN_DERIVED_SEQS = 4096;

  /** S1's once-per-quiescence-transition latch: armed when a wave with
   * CONTENT contributions or an effect completion lands — commits
   * whose seq can enter a client read basis; consumed when the
   * quiescence advance seals. A bookkeeping-only commit (the advance
   * itself, the input-driven advance-only wave) never arms it — the
   * #coverageHead comment's commit-storm class stays structurally
   * unreachable. */
  #settleAdvanceOwed = false;

  /** Distinguishes content arriving after a quiescence advance chose its tail. */
  #ownContentGeneration = 0;

  #active = false;
  /** The tenure's one activation; see `activate()`. */
  #activation: Promise<boolean> | undefined;
  #parkRequested = false;
  /** Set by a park for the space's deletion; see `endedForDeletion`. */
  #endedForDeletion = false;
  readonly #parked = Promise.withResolvers<void>();
  #idleSince: number | undefined;
  #demandedRoots = new Set<string>();

  /**
   * The demand roots that only reads make roots: `computed:` documents a
   * session was sent that hold no value and that no node here writes
   * (`#rowRootReason()`). Their structure load starts each piece as a read's
   * start, and releases it once it has settled.
   */
  #readRootKeys = new Set<string>();

  /** Demanded roots whose `ensurePieceRunning` has not yet SUCCEEDED —
   * it returned false (typically the creation race: the demand cycle
   * ran before the piece's `patternIdentity` meta applied to the
   * serving replica) or threw. Re-attempted once per demand cycle
   * until the load lands OR the root TERMINALIZES (below): cycles are
   * input-driven, and the missing meta arrives as an input (the
   * instantiation commit), which fires the cycle that retries —
   * bounded, no timers. Without this set a root attempted once before
   * its meta existed stayed in `#demandedRoots` forever and the piece
   * never started server-side (waves committed watermark-only while
   * `waitForSettled` claimed the derivation current). */
  readonly #pendingStructureLoads = new Set<string>();

  /** The TERMINAL not-loadable roots (stage P2-F, the OW19 demand-cycle
   * design — RULED direction 2026-08-07): a demanded root whose doc is
   * confirmed SYNCED from the durable store and still carries no
   * pattern meta stops retrying — no per-cycle churn — keyed by demand
   * key, valued with the load's observed doc ids. A commit touching an
   * observed doc RE-ARMS the root (back to `#pendingStructureLoads`),
   * which is what distinguishes not-yet (a creation race whose
   * instantiation commit arrives later) from never (a plain value doc
   * demanded as if it owned a piece). The ruled id-class exclusion
   * (computed:/cid:/watermark) already keeps the structurally-futile
   * classes out of piece demand entirely; this covers the remaining
   * `of:` ids, which id classes cannot split. */
  readonly #terminalStructureLoads = new Map<string, ReadonlySet<string>>();

  /**
   * Result doc ids of the pieces whose last start's commit failed after the
   * start resolved. The demand pass declines to start one again, since a
   * start for another of its demanded documents would fail the same way,
   * and parks its keys as terminal ones watching the piece. A commit to the
   * piece's result doc clears it here and re-arms the keys.
   */
  readonly #failedStartRoots = new Set<string>();

  /**
   * The result documents, by `originFollowKey()`, of the pieces whose origin
   * this tenure has followed. A piece's origin is followed once per tenure,
   * before the tenure's first start of it (§3e); a start asked for before
   * that is declined, and the follow queued below.
   */
  readonly #followedOrigins = new Set<string>();

  /**
   * The pieces whose origin this tenure is following, by `originFollowKey()`,
   * each with the follow's completion: the roots of the starts this tenure
   * declined for the follow. A follow runs beside the loop's cycles, and its
   * completion wakes the loop for the start it declined.
   */
  readonly #originFollowsInFlight = new Map<string, Promise<void>>();

  /**
   * The result documents, by `originFollowKey()`, of the pieces whose follow
   * completed since the cycle began. They count as followed from the next
   * cycle on, so every start a cycle asks about gets the same answer: a
   * served event a wave deferred for the follow is not overtaken by a later
   * one on its stream whose start the same wave admits.
   */
  readonly #originFollowsSettled = new Set<string>();

  /**
   * The result documents, by `originFollowKey()`, of the pieces that adopted
   * new source when this tenure followed their origin. A root the store
   * could serve that rests on one is loaded, so the piece starts on the
   * source it adopted.
   */
  readonly #movedOrigins = new Set<string>();

  /**
   * Every wave a seal has opened and no commit has finished: what a
   * `sealsCommitted` barrier waits on. A wave leaves when its post-commit
   * step has run, whatever its outcome, when it is discarded empty, or at
   * park.
   */
  readonly #uncommittedWaves = new Set<WaveAccumulator>();

  /** Databases whose writes a wave deferred, handed to each wave in turn. */
  readonly #waitingDatabases = new Set<string>();

  /**
   * The `sealsCommitted` barriers not yet resolved, each with the waves it
   * still waits on (`Runtime.sealsCommitted`).
   */
  readonly #sealBarriers: Array<{
    waves: Set<WaveAccumulator>;
    resolve: () => void;
  }> = [];

  /** Consecutive deferral streak per demanded root (keyed by demand
   * key), feeding `stats.structureLoadStuck` and the
   * `structure-load-stuck` WARN once a streak crosses
   * `STRUCTURE_LOAD_STUCK_AFTER` (verification-coverage.md OW46): the
   * per-attempt aggregate `structureLoadDeferred` cannot distinguish a
   * forever-parked root — the home-profile shape, a piece whose
   * program docs never materialized — from routine one-cycle creation
   * races, and the per-attempt log line is debug-level. Cleared when
   * the root starts or terminalizes (a later re-stuck stretch counts
   * again); left untouched by the THROW arm, whose failures are
   * already loud (`structureLoadFailures` + warn per attempt). */
  readonly #structureLoadDeferralStreaks = new Map<string, number>();

  /** The single-flighted demand-structure load pass (stage P2-F): the
   * wave cycle races it against the flush deadline; a pass outliving
   * its wave keeps running and later cycles join it. */
  #structureLoadPass: Promise<void> | undefined;

  /** Cancellation boundary for structure work owned by this tenure. */
  readonly #structureLoadAbort = new AbortController();

  /** Documents changed by admissions over a whole demand pass — from the
   * pull that opens it through its last root's traversal, not one root's
   * attempt — each mapped to the lowest seq that changed it over that span.
   * The pull is what registers each root's watch, and a registered
   * watch is what lets a traversal read from the replica rather than fetch,
   * so a root's reading is taken over that whole span and an admission
   * anywhere in it is one the reading may not carry. Narrowing this back to
   * a per-root lifetime would let a commit landing after the pull terminalize
   * a root on a verdict that predates it. */
  #structureLoadChangedDocs: Map<string, number> | undefined;

  /**
   * Re-armed roots whose retry follows frame application, each mapped to
   * the lowest seq of an input that may have re-armed it. The settle loop
   * starts the retry at the first frame barrier it completes, and until
   * then W stays below that seq. From there the retry is a structure load
   * like any other, which every settle awaits before it reads the scheduler
   * as idle.
   */
  readonly #rearmedAwaitingSettle = new Map<string, number>();

  /**
   * The re-armed roots whose retry the settle has started and the pass has
   * not resolved, each with the seq `#rearmedAwaitingSettle` held for it. A
   * retry the pass declines for a follow of the piece's origin moves to
   * `#rearmSeqsAwaitingFollow`.
   */
  readonly #rearmSeqsUnderRetry = new Map<string, number>();

  /**
   * The re-armed roots whose retry the pass declined for a follow of the
   * piece's origin, each with the seq `#rearmSeqsUnderRetry` held for it. W
   * stays below that seq, since the piece has not started and the input that
   * re-armed it is not derived through, until the cycle the follow's
   * completion wakes retries the root. The settle does not retry it before
   * then: every retry in the meantime would be declined the same way.
   */
  readonly #rearmSeqsAwaitingFollow = new Map<string, number>();

  /** A structure retry that must wake a cycle after an asynchronous load. */
  #pendingStructureRetryWake = false;

  /** The scheduler's `unproducedReadsGeneration` the loop last acted on. */
  #unproducedReadsSeen = 0;

  /**
   * How many times in a row the loop came to rest with something stale
   * upstream and nothing under way, since the reads that keep it stale last
   * changed (`#releaseStalledUpstream()`).
   */
  #upstreamStalledRests = 0;

  /**
   * Whether the last cycle ended where no currency record could be taken
   * while a root or a running piece was stale upstream: a piece started
   * upstream of it is then not waited on for its record.
   */
  #upstreamRecordBlocked = false;

  /** The tenure's currency records and judgments, where the policy keeps
   * the index (`SpaceServerPolicy.currencyIndex`). */
  #currency: StoreCurrency | undefined;

  /**
   * What this loop carries into the spaces its runs read (serving-loop.md
   * §3b), made when a run first reads one.
   */
  #carriedDemand: CarriedDemand | undefined;

  /**
   * The pairs that demand in this space, each with the session it is
   * carried for, as the last demand pass that changed a row left them.
   */
  #carriedDemandPairs: CarriedPair[] | undefined;

  /** Wake latch: a stored currency record left a piece owed another
   * snapshot, which the next cycle's settle takes, or the currency index
   * changed from outside this loop while a root was left unloaded, which the
   * next cycle's demand pass judges again. Consumed by the next
   * `#waitForInput()`. */
  #pendingCurrencyWake = false;

  /**
   * The timer that wakes the loop at the time a slice's record expires,
   * where a root is left unloaded, and the time it is set for. Both are
   * `undefined` while none is set.
   */
  #currencyExpiryTimer: ReturnType<typeof setTimeout> | undefined;
  #currencyExpiryAt: number | undefined;

  /** Level-converted demand wake (stage B): a session's watch set
   * changed (or a session opened); consumed by the next #waitForInput. */
  #pendingDemandWake = false;

  /**
   * A monotonic demand-note generation, bumped on every `noteDemandChanged()`
   * (watch or push-growth). A pass snapshots it at its row read; if a note
   * lands _after_ that snapshot but while the pass is still in flight (a
   * straddling pass — the note's change is invisible to the rows this pass
   * already read), the pass's `.finally` re-latches `#pendingDemandWake` so the
   * _next_ wait runs a _fresh_ pass instead of sleeping out the idle window.
   * Bounded: only a note arriving mid-pass costs one extra pass; steady state
   * (no notes) never re-latches.
   */
  #demandNoteGeneration = 0;

  #passDemandNoteGen = 0;

  /** The `read` views the last demand pass's rows include. */
  #demandedReadViews: ReadonlySet<string> = new Set();

  /** Whether the last publish left a `read` view without its answer. */
  #readViewUnanswered = false;

  /** WARM DEMAND (the explicit warm request's demand half —
   * serving-loop.md §1's third activation trigger, RULED 2026-08-21):
   * the staged doc instances of warm-marked feed notices, captured at
   * `enqueueCommit` BEFORE the activation scan's feed filter (a warm
   * notice's seq is ≤ the scan head on a warm activation, so the feed
   * record itself is dropped — the capture must not be). The demand
   * pass unions these as identity-less ROOT keys — the anonymous-
   * session shape: a key with no demander pair — so a warmed,
   * SESSIONLESS tenure structure-loads the staged piece and derives it.
   * Tenure-scoped by construction: the map dies with this SpaceServer
   * at park (a fresh activation builds a fresh instance). The requests
   * behind it outlive a tenure that ends without serving them; see
   * `#warmNotices`. */
  readonly #warmDemandKeys = new Map<
    string,
    { id: string; scopeKey: string }
  >();

  /** The warm-marked notices this tenure has received, in arrival order,
   * less each one whose every key an earlier one names. The host hands
   * them to a successor when this tenure ends without serving them. */
  readonly #warmNotices: AdmittedCommitNotice[] = [];

  /** The keys `#warmNotices` names. */
  readonly #warmNoticeKeys = new Set<string>();

  /**
   * Count of push-growth demand wakes, bumped once per
   * `noteDemandChanged("push-growth")`, snapshotted into each settle record at
   * admission and differenced at coverage.
   *
   * It is part of the server-settle instrumentation (design §6 W4's metric;
   * §2.8 (c)). Per authored input: admission (the feed notice's arrival,
   * `enqueueCommit()`) → _coverage_ (the wave commit whose `derivedThrough` ≥
   * seq = the value-only settle) → and, when a push-growth demand wake fires
   * after coverage (the one-push-late structural-growth path, §2.3), the _next_
   * derived commit = the structural-growth landing. Attribution of a growth
   * wake to an input is by adjacency (the most recently covered input), stated
   * as such.
   */
  #growthWakeCounter = 0;

  /**
   * The last-folded demand-root enter counter value, so the space-lived
   * accumulators fold the _full_ delta since the last fold (capturing
   * between-pass hook transitions), not a pass-start snapshot. Reset to 0 when
   * the runtime is replaced (its counters zero on a fresh runtime).
   */
  #lastFoldedDemandEnters = 0;

  /** Like `#lastFoldedDemandEnters`, for the leave counter. */
  #lastFoldedDemandLeaves = 0;

  #cycleCounter = 0;
  #wavesCommitted = 0;
  readonly #pendingSettles = new Map<number, {
    seq: number;
    admittedAt: number;
    cyclesAtAdmit: number;
    wavesAtAdmit: number;
    growthAtAdmit: number;
    eventAppend: boolean;
  }>();

  /**
   * The most recently covered input. The internal growth bookkeeping
   * (`growthWakeAt`, `wavesAtCoverage`) lives on this _wrapper_, not on the
   * series entry, so it never leaks into the stats JSON; `entry` is the (clean)
   * series row that `#recordGrowthLanding()` promotes in place.
   * `awaitingLanding` says a growth wake has fired since the last landing.
   */
  #lastCovered:
    | {
      entry: ServingLoopStats["settle"]["series"][number];
      growthWakeAt?: number;
      wavesAtCoverage: number;
      awaitingLanding?: true;
    }
    | undefined;

  /** Wave-bound seals CHAINED but not yet applied (the F4 fix, as a
   * LEVEL): seal() returns after arming the seal chain, so a seal
   * landing in a cycle's last microtasks — after the closing wave
   * detached — is invisible to #hasWork()'s contribution count until
   * the chain runs, and the edge-triggered wake fired into no waiter;
   * the loop then armed and slept out the idle window over real work.
   * Counting chained-not-yet-applied seals makes #hasWork() see them:
   * a pre-detach seal drains before its own cycle's commit barrier
   * (`await #sealChain`), so it adds no spurious cycle, while a
   * post-detach seal keeps the loop running one more cycle — the
   * deterministic wake the removed host fan-out had provided
   * incidentally. */
  #pendingWaveSeals = 0;

  /** The activation scan's head: records at or below it are covered
   * by the basis re-mark and never drained (activation filters the
   * queued feed the same way). Late-arrival accounting keys off it. */
  #activationScanHead = 0;

  /** Exact-once guard for LATE records (seq ≤ inputHead at drain —
   * the two-producer notice race documented in #drainFeed): recently
   * drained seqs, insertion-ordered, pruned at a bound that far
   * exceeds any realistic in-process reorder window. */
  readonly #drainedLateWindow = new Set<number>();

  // (d′): `#demandSinks` (the per-key demand WALK effects,
  // `demand-walk:<space>/<root>`) is DELETED — demand is the tracked-ids
  // closure and its writers are standing demand roots (design §2.7).

  /** The DEMANDERS per demand key (server-execution v2 Phase 2, M1's
   * demand carriage — scopes.md §5: the demand supplies the run
   * identity; fan-out stage B: identity on SPACE-scoped demand rows too
   * — scopes.md §2's mechanism sentence, RULED 2026-08-16: a
   * principal's demand at a broad address is demand for THAT principal's
   * instance of every node that narrows beneath it). Keyed by demand key
   * (one per root INSTANCE the structure load addresses — the demand
   * walk that also keyed on this is DELETED), valued with EVERY
   * (principal, session) pair whose watch
   * names that key — a space root demanded by two users holds both
   * pairs; a user-scoped root demanded by two sessions of one user holds
   * both sessions (a node beneath it may narrow to session for that
   * user). The run SUPPLY reads this: the scheduler resolves an
   * action's demand roots through `#demandersFor` and derives the
   * instance set from the demanders and its own known-scope ratchet
   * (scheduler/fan-out.ts). Anonymous sessions (no principal) register
   * the key — structure and walk — but own no instance and are not
   * demanders. */
  readonly #demandersByKey = new Map<string, Map<string, ScopeKeyIdentity>>();

  /**
   * Piece root id → the pairs `#demandersByKey` records for the keys
   * `#keysByRootId` and `#keysByResolvedRoot` file under that root, for the
   * roots `#demandersFor()` has been asked about since the registry last
   * changed. `#demandRegistryChanged()` empties it at every change to one of
   * those three maps.
   */
  readonly #recordedDemandersByRoot = new Map<
    string,
    ReadonlyMap<string, ScopeKeyIdentity>
  >();

  /**
   * Demanding pair → how many demand keys of the client demand set name that
   * pair's own session instance of a document that can lead to a piece
   * (`isOwnSessionKey()`), as `#sessionDemandByKey` holds them. A pair
   * counted here is one whose session's demand reaches a document at that
   * session's scope, which is what counts it for the per-session instances
   * of a node (scopes.md §2, RULED 2026-11-30); a pair absent here runs a
   * node at space and user depth only.
   */
  readonly #sessionDemandCounts = new Map<string, number>();

  /**
   * Session-scoped demand key → the pairs `#sessionDemandCounts` counts it
   * for: those whose own session instance it names. Kept from the demand
   * mirror alone, so a pass that throws partway leaves it in agreement with
   * the mirror.
   */
  readonly #sessionDemandByKey = new Map<string, Set<string>>();

  /** Demand key → the piece root doc id its structure load RESOLVED to
   * (stage P2-F): a demanded root may be an argument/derived doc whose
   * owning piece `ensurePieceRunning` discovers by following the result
   * chain; the run supply must find the demand's identity from that
   * PIECE's actions too, not only when the demand names the piece root
   * itself. Entries retire with their demand key. */
  readonly #pieceRootByDemandKey = new Map<string, string>();

  /** Demand key → the address of the piece root its structure load
   * RESOLVED to, beside `#pieceRootByDemandKey`: the load starts the piece
   * at that space and scope, and the arrival seed addresses the same root. */
  readonly #pieceRootAddressByDemandKey = new Map<string, OwningRootAddress>();

  /** Piece root doc id → `${scope}\0${demanderPairKey}` for the demanding
   * pairs whose owed defaults of that piece's owned cells the passes have
   * seeded this tenure (the arrival seed, `#loadDemandedStructure`).
   * Entries retire with the last demand key naming the root. */
  readonly #seededDemanders = new Map<string, Set<string>>();

  /** Owned cell, as `${scope}\0${doc id}`, → the piece root doc ids whose
   * arrival seed passed the cell over because the demander it ran for did
   * not reach it. A demander whose own instance of the cell later enters its
   * demand has that root's seed run again for it. Entries retire with the
   * root's `#seededDemanders` entry. */
  readonly #passedOverOwnedCells = new Map<string, Set<string>>();

  /** Piece root doc id → the owned cells its arrival seed passed over: the
   * reverse of `#passedOverOwnedCells`, which retiring a root reads. */
  readonly #passedOverByRoot = new Map<string, Set<string>>();

  /** The client demand set as the last demand pass read it, which is what
   * lets a pass reconcile only the keys whose rows changed since. */
  readonly #demandMirror = new DemandMirror();

  /** Whether the next demand pass reconciles every key it knows of rather
   * than only the changed ones: set for the first pass of a tenure, and left
   * set by a pass whose reconcile threw partway, so the registry and the
   * mirror are brought back into agreement. */
  #demandFullReconcile = true;

  /** How many of `#warmDemandKeys` the demand passes have reconciled. Warm
   * keys are only ever added, so a larger map holds keys no pass has seen. */
  #warmDemandKeysReconciled = 0;

  /** The demand keys that are structure-load ROOTS — a watch root of some
   * client session, or a warm key — each with the address its load reads. */
  readonly #demandRootAddresses = new Map<
    string,
    { id: string; scope: CellScope }
  >();

  /** The keys of `#demandRootAddresses` not yet in `#demandedRoots`: the
   * roots owed their first structure load. */
  readonly #rootsAwaitingFirstLoad = new Set<string>();

  /** The (key, demanding pair) entries of `#demandersByKey`, counted as they
   * enter and leave. */
  #demandedPairCount = 0;

  /** The stage-G effect channel (serving-loop.md §4–§5). */
  #outbox: SpaceOutbox | undefined;

  /** A drain left undelivered rows behind (transport-class failure):
   * the next wave cycle re-drains even without fresh appends. */
  #outboxDrainOwed = false;

  /** Phase 3 (events-down): an event-append admission (or a wave's
   * requeue) owes the next wave a stream-sidecar scan — the drain
   * input (serving-loop.md §3's event-append classification; §6
   * step 4's reprocess scan is the same move at activation). */
  #eventScanOwed = false;

  /** OW45 arm-B server-ensure stage 1 (design PR #6209 §1, seat A2):
   * activation owes the tenure ONE space-root ensure — existence +
   * freshness, no start — run as the first serialized step of the wave
   * loop's first cycle (the #eventScanOwed / #outboxDrainOwed shape).
   * Single-flight per tenure, STRUCTURALLY: a SpaceServer is a
   * single-tenure object (#parkRequested never resets; the host builds
   * a REPLACEMENT SpaceServer per re-activation — host.ts
   * #activateInner / #reactivateAfterPark), so this flag's lifetime is
   * the tenure's and no re-arm bookkeeping exists to get wrong. It is
   * consumed before the ensure runs and never re-armed mid-tenure — a
   * failure or a fail-closed no-owner skip is counted and retried by
   * the NEXT tenure's activation, so a deterministic failure cannot
   * spin the loop. Idempotent across tenures and against clients: the
   * creation transaction's OCC re-read plus the cause-derived root
   * address converge every race on one root. */
  #rootEnsureOwed = false;

  /** The fail-closed skip's SAME-TENURE retry arm (stage-1 measurement
   * r01's boot-order finding): the host activates on SESSION-OPEN,
   * which precedes the client bootstrap's genesis ACL commit (the
   * space's commit #1 — INV-13), so a fresh space's first ensure finds
   * no owner and skips. Waiting for the next tenure would leave every
   * fresh space's ensure inert at the live topology. Set by the
   * no-owner skip; an admitted commit touching the ACL doc
   * (`of:<space>`) consumes it and re-arms the owed ensure — the
   * identity posture is unchanged (owner-resolved, fail-closed, never
   * the service DID), only the retry cadence moves from next-tenure to
   * owner-became-resolvable. Bounded: one re-arm per ACL-doc-touching
   * admission, and the ensure re-sets it only from another no-owner
   * skip. */
  #rootEnsureAwaitingOwner = false;

  /**
   * Lifecycle verbs awaiting the next wave cycle, in arrival order
   * ({@link runLifecycleVerb}). Drained by the cycle that runs them;
   * emptied, each rejected, by a park.
   */
  readonly #lifecycleVerbs: QueuedLifecycleVerb[] = [];

  /**
   * What the currently running verb's transactions seal, recorded by
   * `seal()` while `#runQueuedLifecycleVerbs` awaits the verb: the
   * space-scoped documents they write, and each accepted seal's
   * contribution, by wave and index. Seals are chained one at a time, so
   * the count right after a seal resolves names that seal's contribution.
   *
   * Only the verb's own transactions are recorded
   * ({@link #lifecycleVerbHolding}): those stamped `bookkeeping`, the kind
   * its writes carry, and sealed from within its run. The served pieces of
   * the space keep deriving and handling events into the same wave while it
   * runs, and other work of the loop can seal into it too. A derivation the
   * wave commit drops runs again and a handler run it requeues replays
   * (`WaveRunKind`), so neither fails the verb, even when the verb's run
   * started it.
   */
  #runningLifecycleVerb: RunningLifecycleVerb | undefined;

  /**
   * The verb whose run the code sealing now belongs to, bound around the
   * verb's run and inherited by everything it awaits. Work that started
   * outside the run, such as an effect a previous wave left settling,
   * carries none, though it may seal while a verb runs.
   */
  readonly #lifecycleVerbContext = servingLocalStore<RunningLifecycleVerb>();

  /**
   * Transactions stamped `directCommit` (runtime.ts `ServerRunInfo`),
   * recorded at the stamp: the store seq at that moment, which the commit
   * holds every document it writes to, and the run's action id for the
   * log.
   */
  readonly #directCommits = new WeakMap<
    IExtendedStorageTransaction,
    { basisSeq: number; actionId: string }
  >();

  /**
   * The seq of the last wave this tenure committed with content, the seq
   * a verb's warm re-announcement names (`#settleLifecycleVerbs`) unless
   * one of the verb's own direct commits is later.
   */
  #lastCommittedWaveSeq: number | undefined;

  /**
   * The wave the current cycle's serving step closed and its commit
   * outcome, which settles the lifecycle verbs that sealed into it;
   * `undefined` until the step reaches its commit.
   */
  #servedWave:
    | { wave: WaveAccumulator; outcome: WaveCommitOutcome }
    | undefined;

  /**
   * The wave whose commit a cycle started under
   * `SpaceServerPolicy.overlapWaveCommit` and no cycle has finished yet.
   * The cycle that started it finishes it before it ends when nothing but
   * the loop's own echoes arrived meanwhile; otherwise the next cycle
   * finishes it inside its settle, after the settle's first completed step,
   * or after the deadline cuts the settle, and in either case before the
   * cycle computes its own advance, so a wave's post-commit bookkeeping
   * always precedes its successor's commit decision.
   */
  #commitInFlight: CommitInFlight | undefined;

  /** F6 (log hygiene): the no-owner WARN fires once per tenure — a
   * permanently-ownerless space whose ACL doc keeps getting written
   * would otherwise warn 1:1 with the re-arm; the counter carries the
   * per-event record either way. */
  #rootEnsureNoOwnerWarned = false;

  /** Phase 4 (protocol.md §5): an effects-doc-touching authored commit
   * (an ack) — or activation (a crash between ack and retirement must
   * still retire) — owes the next wave the acked-entry retirement scan.
   * Cleared only when the scan finds nothing retirable, so a dropped
   * retirement write (the bookkeeping conflict class's drop-whole arm,
   * serving-loop.md §3d) self-heals on the following cycle. */
  #effectsRetirementOwed = false;

  /** Consequence-notice seals in flight (the error/drop/skip arms):
   * awaited before the wave closes so their marks ride THIS wave. */
  readonly #eventNoticeWork = new Set<Promise<unknown>>();

  /** Consecutive DEFERRALS per eventId (cold-view piece loads). The
   * deferral arm exists for the creation race (OW19's conflation
   * caution: a not-yet-created piece and a never-startable one are
   * indistinguishable by id), so a bounded number of waves must pass
   * before a deferral hardens into events.md §5's DROP — the race
   * resolves within a few input-driven cycles, while a permanently
   * unstartable piece would otherwise re-drain forever (no notice, no
   * park). Cleared on activation (a fresh runtime re-tries from
   * scratch) and on any non-deferred outcome. A deferral reached while an
   * earlier arrival in the space is still pending is not counted: the
   * creation the race waits on may be that arrival's own consequence. */
  readonly #eventDeferrals = new Map<string, number>();

  /** Lease-local mirrors of durable OW54 processing checkpoints. A mirror is
   * installed only from stored state or after a wave confirms its write. */
  readonly #deliveryCheckpoints = new Map<string, DeliveryDeferral>();

  readonly #pendingDeliveryCheckpointWrites = new Map<string, {
    sidecarId: string;
    index: number;
    seq: number;
    checkpoint: DeliveryDeferral;
    wave?: WaveAccumulator;
  }>();
  readonly #pendingAttentionNotices = new Map<string, {
    sidecarId: string;
    seq: number;
    attention: DeliveryAttention;
    wave?: WaveAccumulator;
  }>();
  readonly #deliveryFailureWakeTimers = new Map<
    string,
    ReturnType<typeof setTimeout>
  >();
  readonly #deliveryInputWakes = new Set<string>();
  readonly #deliveryCleanAttempts = new Set<string>();
  readonly #deliveryRecoveryAttempts = new Set<string>();
  readonly #deliveryCheckpointWriteBlocked = new Set<string>();
  readonly #attentionSealWriteBlocked = new Set<string>();

  /** Input frontier at which a processing-state write failed. Only a newer
   * admitted input may serve as the generic storage/input wake. */
  readonly #deliveryWriteBlockedAt = new Map<string, number>();

  /** Failed boundary associated with a checkpoint write that did not commit.
   * This is wake correlation only, never an age/checkpoint authority: a retry
   * re-observes the failure and starts from durable state. */
  readonly #uncommittedDeliveryFailureEpochs = new Map<string, string>();

  readonly #deliveryLoadRecoveries = new Map<string, string>();

  /**
   * The served events waiting, within their grace, for their pattern's
   * program closure to arrive in the space (events.md §5), by event id. Memory
   * only, so a new tenure starts each grace afresh; an event whose absence
   * already became a delivery failure has its checkpoint instead and no entry
   * here.
   */
  readonly #programClosureGraces = new Map<string, ProgramClosureGrace>();

  /** The closure entry documents events wait on (`#programClosureGraces`
   * and the `program-unavailable` checkpoints), by document id, each with the
   * events waiting on it: a commit writing one into the space wakes the drain
   * and is the recovery its delivery failures wait on. An event leaves when
   * the document arrives or the event is covered by a terminal notice. */
  readonly #programClosureWaits = new Map<string, Set<string>>();

  /** The scoped instances events whose served handler did not run wait on
   * (events.md §5): each one the handler's run read while the serving loop had
   * not produced it, and a writer that owes it will still run. Keyed by
   * `toDirtyKey()` (document id and instance scope key), each with the
   * events waiting on it; a commit writing that instance wakes them, and a
   * write to another instance of the document does not. */
  readonly #notRunWaits = new Map<string, Set<string>>();

  /** The cancels of the scheduler watches (`watchProducedDocument()`) each
   * entry of `#notRunWaits` holds, by the same key. */
  readonly #notRunWatchCancels = new Map<string, () => void>();

  /** The events in `#notRunWaits` that no commit has woken yet. The drain
   * dispatches none of them, and stops its pass at one, as at any other
   * barrier, so that no later arrival in the space overtakes it. */
  readonly #notRunWaiting = new Set<string>();

  /** The deferral backstop timer (see EVENT_DEFERRAL_REARM_MS): armed
   * when a drain pass left deferred/transient work behind, so the scan
   * re-arms after a REAL wait even when no input ever arrives. Input
   * arriving first promotes the owed scan immediately (#drainFeed). */
  #deferredRescanTimer: ReturnType<typeof setTimeout> | undefined;

  /** Consecutive pre-queue barrier deferrals per blocking key (the
   * view-lagged entry's eventId; the failing sidecar's doc id; a
   * queue-time thrower's `queue\0`-prefixed eventId — its own namespace,
   * because the view check clears the bare eventId before the queue
   * attempt). Cleared when the key passes ITS arm's check; see
   * EVENT_PREQUEUE_STUCK_AFTER. */
  #preQueueDeferralStreaks = new Map<string, number>();

  /** Per event requeued at a wave commit for a stale recorded read: the doc
   * instances the serving replica must have taken, each at the seq of the
   * newest commit that staled a read of it, and the identity their scopes
   * resolve against — serving-loop.md §3d's catch-up gate, which the drain
   * holds the event's re-drain behind. Set from the wave outcome, and
   * cleared when the gate passes or the event's consequence commits. */
  readonly #requeueCatchUp = new Map<string, {
    scopeKeyIdentity?: ScopeKeyIdentity;
    docs: Array<{ id: string; scope?: CellScope; seq: number }>;
  }>();

  /**
   * Earliest entry whose unavailable replica view stopped the last event scan.
   * It limits watermark coverage until a fresh scan can dispatch that entry.
   */
  #eventVisibilityFloor: number | undefined;

  /**
   * The batch head whose input a completed settle barrier has applied to
   * the serving replica — its frames, or under the store read-through
   * posture the records the drain re-read into the replica, which makes
   * the drain the barrier — carried across cycles until W covers it. The
   * settle's PREFIX COVERAGE (serving-loop.md §3) rests on it: input that
   * keeps arriving keeps the scheduler busy at every exit probe, so a
   * settle can reach the flush deadline without observing quiescence even
   * though the batch it drained was long done. Any later moment at which
   * the scheduler is idle proves this head covered, since whatever the
   * scheduler ran after the barrier it ran to completion too; that moment
   * may fall in a later cycle. A re-armed root whose retry has not started
   * holds the proof below the input that re-armed it and no lower, so input
   * that keeps re-arming a root does not keep the head from being proven.
   * A wave commit that aborts clears the head, because the abort withdrew
   * consequences the proof would otherwise count, and so does the end of
   * the tenure.
   */
  #barrierHead: number | undefined;

  /** Set when a LOAD-PARK deferral — or a handler-not-run withdrawal
   * (review-6459 F1, the same §2 obligation) — fires while a drain pass
   * is running (verification-coverage.md's OW45 residue member). The
   * scheduler's own arrival-order barrier holds every later-arrived
   * durable entry that is already QUEUED behind the deferred one, but
   * an entry this pass has not reached yet is out of its reach — and
   * the pass awaits TWICE per entry (a new sidecar's `sync()`, then the
   * stream doc's), so a deferral genuinely can land in either gap. The
   * drain reads this immediately before queueing each entry — past both
   * awaits — and stops the pass, the same barrier `break` the
   * sidecar-sync-failure arm makes. Cleared at the top of every pass. */
  #loadParkDeferredInPass = false;

  /** Post-commit effects of sealed transactions, deferred per wave
   * (serving-loop.md §3: effects hand to the outbox POST-commit, never
   * at seal). Admitted to the outbox after the wave's commit step;
   * discarded when the wave is abandoned (the park path — the runtime
   * dies with it, the crash-equivalent covered by memo re-miss). */
  readonly #pendingEffectsByWave = new Map<
    WaveAccumulator,
    SealedEffectBatch[]
  >();

  /** Which wave each sealed tx closed into — set at seal, consumed by
   * deferSealedEffects (which runs after the seal resolved, when the
   * wave may already have rotated). */
  readonly #waveByTx = new WeakMap<object, WaveAccumulator>();

  /** The APPENDING wave of each LT1 same-space in-process copy's run
   * (stage C build W3, (α); events.md §4's RULED one-entry-one-
   * completed-run sentence): tx of the copy's handler run → the wave
   * its EMITTER sealed into (`#waveByTx` of `ServedEventDispatch.lt1
   * .emitterTx`, resolved at the dispatch stamp — the emitter's commit
   * reaches `seal()` synchronously, before its copy can dispatch, so
   * the wave is known by then; `null` records an emitter whose seal was
   * NOT found — refused fail-closed). The copy must seal into exactly
   * that wave: its entry lands with the emitter's contribution and the
   * batch marks it there (`survivedEventIds`); a copy sealing into any
   * LATER wave (it was still running when the flush deadline closed
   * its wave — the purge reaches only the QUEUED leftovers) would commit
   * its consequences UNMARKED beside the drain's marked copy of the
   * same entry, the lunch gate's vote-toggle double. `seal()` refuses
   * it before it enters a wave (`events.lt1LateSealsRefused`). */
  readonly #lt1AppendingWave = new WeakMap<object, WaveAccumulator | null>();

  constructor(options: SpaceServerOptions) {
    this.#options = options;
    this.#holder = executionLeaseHolder(options.serviceIdentity);
  }

  /**
   * The own derived commits the quiescence advance may step over, and the
   * step that records one, which a test drives past the set's bound; and the
   * ids of the documents whose keys the demand pass has structure-loaded as
   * roots this tenure, while a session still demands them; and the view
   * planner; and the demand registry with its two indexes, from which a test
   * computes the run supply's demanders afresh.
   */
  get accessForTestingOnly(): {
    readonly ownDerivedSeqs: Set<number>;
    recordOwnDerivedCommit(seq: number, hasContent: boolean): void;
    readonly demandedRootIds: ReadonlySet<string>;
    readonly viewPlanPublisher: ViewPlanPublisher;
    readonly demandersByKey: Map<string, Map<string, ScopeKeyIdentity>>;
    readonly keysByRootId: Map<string, Set<string>>;
    readonly keysByResolvedRoot: Map<string, Set<string>>;
  } {
    return {
      viewPlanPublisher: this.#viewPlanPublisher,
      ownDerivedSeqs: this.#ownDerivedSeqs,
      recordOwnDerivedCommit: (seq, hasContent) =>
        this.#recordOwnDerivedCommit(seq, hasContent),
      demandedRootIds: new Set(
        [...this.#demandedRoots].map((key) => key.slice(key.indexOf("\0") + 1)),
      ),
      demandersByKey: this.#demandersByKey,
      keysByRootId: this.#keysByRootId,
      keysByResolvedRoot: this.#keysByResolvedRoot,
    };
  }

  get space(): MemorySpace {
    return this.#options.space;
  }

  get holder(): string {
    return this.#holder;
  }

  get active(): boolean {
    return this.#active;
  }

  get watermark(): number {
    return this.#watermark;
  }

  /** Whether this tenure ended because its space is deleted, which no
   * successor serves (serving-loop.md, "A deleted space"). */
  get endedForDeletion(): boolean {
    return this.#endedForDeletion;
  }

  /** Resolves when this SpaceServer has fully parked: its runtime
   * disposed, and its lease released or the release's failure logged. The
   * host chains its re-evaluation of the space's ACTIVE criteria on it. */
  get whenParked(): Promise<void> {
    return this.#parked.promise;
  }

  /** The warm-marked notices this tenure has received, in arrival order,
   * less each one whose every key an earlier one names. */
  get warmNotices(): readonly AdmittedCommitNotice[] {
    return this.#warmNotices;
  }

  /** DIAGNOSTIC (tests): the documents this tenure holds as warm demand. */
  get warmDemandIds(): ReadonlySet<string> {
    return new Set([...this.#warmDemandKeys.values()].map(({ id }) => id));
  }

  /** Store head minus W — the per-space input to §7's watermarkLag. */
  get watermarkLag(): number {
    return Math.max(
      0,
      Engine.serverSeq(this.#options.engine) - this.#watermark,
    );
  }

  /**
   * Activate (serving-loop.md §3 "on activate"): acquire the lease (else
   * park), build the serving runtime, read W, re-mark the dirty frontier
   * from the basis index, and subscribe from the head the index scan ran
   * against — the host feeds records from its admission observer, and
   * records at or below the scan head are covered by the re-mark.
   *
   * A SpaceServer serves one tenure: every call resolves as the first one
   * did, so a server that has parked is not activated again. A space's next
   * tenure is a new SpaceServer.
   */
  activate(): Promise<boolean> {
    this.#activation ??= this.#activate();
    return this.#activation;
  }

  async #activate(): Promise<boolean> {
    const { space } = this.#options;
    const lease = new ExecutionLeaseCycle({
      leases: this.#options.server.executionLeases,
      space,
      holder: this.#holder,
    });
    if (!await lease.acquire()) {
      this.#options.onParked?.("lease-unavailable");
      return false;
    }
    this.#lease = lease;
    this.#options.stats.lease.held += 1;

    let activated = false;
    try {
      await this.#initializeRuntime();
      activated = true;
      return true;
    } finally {
      if (!activated) await this.#parkResources("activation-failed");
    }
  }

  /**
   * Helper for `activate()`, which builds the tenure's runtime and starts its
   * loop. Initialization includes asynchronous factory and recovery work, which
   * the lease protects before a serving loop can become active.
   */
  async #initializeRuntime(): Promise<void> {
    const { engine, space } = this.#options;
    // The tenure's store read-through, handed to the factory so a factory
    // that reads the home space before returning installs it first, and
    // installed again below for one that does not: the tenure's first
    // read is a miss, and a miss served from the engine is the whole
    // point.
    const storeReadThrough = this.#options.policy?.storeReadThrough === true
      ? this.#leaseHolderReadThrough(
        engineReadThrough(engine, {
          onRead: () => {
            this.#options.stats.storeReads += 1;
          },
        }),
      )
      : undefined;
    // The read authority probe (protocol.md §2's grant-scoped read): a
    // foreign scoped read the serving runtime makes on a demander's behalf
    // is admitted on that demander's own READ grant in the target space's
    // access list, which the co-hosted memory server resolves.
    const foreignScopedReadGrant: ForeignScopedReadGrant = (
      foreignSpace,
      principal,
    ) => {
      // This process's server keeps no access list of a space at a host the
      // launch names, or only a stale copy of one, so it grants no scoped
      // read there.
      const host = this.#seeds.get(foreignSpace);
      return host !== undefined
        ? Promise.resolve({
          granted: false as const,
          reason: `space ${foreignSpace} is read at ${host}, whose access ` +
            "list this process does not hold",
        })
        : this.#options.server.foreignReadAuthorityFor(foreignSpace, principal);
    };
    const { runtime, dispose } = await this.#options.createRuntime({
      foreignScopedReadGrant,
      ...(storeReadThrough === undefined ? {} : { storeReadThrough }),
    });
    this.#runtime = runtime;
    this.#disposeRuntime = dispose;
    if (runtime.experimental.serverExecution !== true) {
      throw new Error(
        "SpaceServer runtime must run with serverExecution enabled " +
          "(serving-loop.md §3: flag ON, server posture)",
      );
    }
    if (runtime.servingPosture !== true) {
      throw new Error(
        "SpaceServer runtime must be constructed with servingPosture " +
          "(serving-loop.md §3): without it the Phase-2 speculation " +
          "overlay is the runtime's default seal destination and its " +
          "factory-time structure loads would divert instead of " +
          "committing through the loopback plane",
      );
    }
    if (storeReadThrough !== undefined) {
      runtime.storageManager.installStoreReadThrough?.(space, storeReadThrough);
    }
    runtime.storageManager.installForeignScopedReadGrant?.(
      foreignScopedReadGrant,
    );
    // Before anything runs, so no session opens in an owner-hosted space
    // through the route, which would place it on the deployment.
    this.#ownerHosts = await this.#readOwnerSpaceHosts(runtime);
    if (this.#ownerHosts !== undefined) {
      runtime.storageManager.installOwnerSpaceHosts?.(this.#ownerHosts);
    }
    const seeds = await this.#seededSpaces(runtime);
    // MINOR-2: fold from where this runtime's demand-root counters stand —
    // 0 on a fresh runtime, and wherever the last tenure folded them to on
    // one retained across an idle park.
    const demandRootCounters = runtime.scheduler.demandRootCounters;
    this.#lastFoldedDemandEnters = demandRootCounters.enters;
    this.#lastFoldedDemandLeaves = demandRootCounters.leaves;
    const attachSqliteDbs = this.#options.server.attachWaveCommitSqliteDbs
      ?.bind(this.#options.server);
    const sinkDeps: WaveCommitSinkDeps = {
      space,
      engine,
      foreignEngineFor: (s) => this.#foreignEngineFor(s),
      sessionId: this.#holder,
      localSeqRef: this.#options.localSeqRef,
    };
    const sink = this.#options.createWaveCommitSink?.(sinkDeps) ??
      new EngineWaveCommitSink({
        engineFor: (s) => s === space ? engine : this.#foreignEngineFor(s),
        sessionId: this.#holder,
        localSeqRef: this.#options.localSeqRef,
        // The stage-G sqlite discharge: folded sqlite ops in wave batches
        // attach their cell-db file(s) through the memory server's own
        // machinery (same validations as the transact path), keyed by the
        // accumulator's per-run scope keys. A server that cannot attach them
        // from here leaves the sink to refuse such a batch.
        ...(attachSqliteDbs === undefined ? {} : {
          sqliteAttachmentsFor: (
            s: MemorySpace,
            operations: readonly Operation[],
            scopeKeyByOpIndex: ReadonlyMap<number, string>,
          ) =>
            attachSqliteDbs(
              s === space ? engine : this.#foreignEngineFor(s),
              s,
              operations,
              scopeKeyByOpIndex,
            ),
        }),
        // A served run's access-list change is admitted and committed by the
        // memory server itself, through the check its sessions' commits pass.
        commitServedAclChange: (change, envelope) =>
          this.#options.server.commitServedAclChange({
            ...change,
            ...envelope,
          }),
      });
    // With a route, the tenure's crossings into other spaces go through
    // that scope, from the sink and the outbox alike; the outbox disposes
    // it when the tenure ends, and a batch still in flight at a park then
    // fails foreign, since a disposed scope refuses every call, and the
    // event replays on the next tenure.
    const plainScope = this.#options.route?.scope();
    const ownerScope =
      plainScope === undefined || this.#ownerHosts === undefined
        ? plainScope
        : refusingOwnerHostedSpaces(plainScope, this.#ownerHosts);
    const routeScope = ownerScope === undefined || seeds.size === 0
      ? ownerScope
      : refusingSeededSpaces(ownerScope, seeds);
    const routed = routeScope === undefined
      ? sink
      : routedWaveCommitSink(sink, routeScope, space, this.#options.stats);
    this.#sink = this.#options.decorateWaveCommitSink?.(routed, space) ??
      routed;
    // The effect channel (stage G, serving-loop.md §4–§5). Phase 6
    // threads the per-space egress budgets (§5's outstanding-effect cap
    // + egress rate) from the policy.
    const outbox = new SpaceOutbox({
      stats: this.#options.stats,
      space: this.#options.space,
      server: this.#options.server,
      engine,
      sessionId: this.#holder,
      localSeqRef: this.#options.localSeqRef,
      ...(routeScope === undefined ? {} : { route: routeScope }),
      ...(this.#options.onEffectRetired !== undefined
        ? { onEffectRetired: this.#options.onEffectRetired }
        : {}),
      budget: {
        maxOutstandingEffects: this.#options.policy?.maxOutstandingEffects,
        egressRatePerSecond: this.#options.policy?.egressRatePerSecond,
      },
    });
    this.#outbox = outbox;
    runtime.asyncWorkObserver = (work) => outbox.observeAsyncWork(work);
    runtime.effectMemoObserver = (event) => {
      if (event.kind === "superseded") {
        this.#options.stats.outbox.superseded += 1;
        return;
      }
      this.#options.stats.memo.hits += 1;
    };
    // Stage P2-F (the F1 fold-in, RULED 2026-08-13): a piece-start
    // setup/instantiation commit that fails on this serving runtime —
    // refused at the seal, withdrawn by the wave, rejected — is a
    // demanded-structure load that failed ASYNCHRONOUSLY (the start
    // path is fire-and-forget by design). Count it where the demand
    // cycle's synchronous failures already count, so the swallowed-
    // refusal class is a health-stats fact, never a log grep.
    runtime.pieceStartCommitFailureObserver = (
      { actionId, error, refused },
    ) => {
      if (refused) {
        // A refusal of a piece whose state moved, on a retry of its start's
        // commit; the runner has logged what moved.
        this.#options.stats.structureLoadRefused += 1;
      } else {
        this.#options.stats.structureLoadFailures += 1;
        logger.warn("piece-start-commit-failed", () => [
          `piece-start commit ${actionId} failed on the serving runtime; ` +
          "counted structureLoadFailures (stage P2-F, F1)",
          error,
        ]);
      }
      if (this.#runtime === runtime) {
        this.#parkKeysOfFailedStart(runtime, actionId);
      }
    };
    // The serving runtime is the opener of every piece it serves: a start it
    // makes on its own, for a served event, has the piece's origin followed
    // first, as the demand pass's starts do (§3e).
    runtime.pieceOriginFollowed = this.#originFollowed;
    runtime.sealsCommitted = this.#sealsCommitted;
    // The shadow-flip WAKE (Phase 2's settle input barrier): a clamped
    // wave's floor lifts when the replica's parked promotion flips the
    // shadowed foreign value visible — a dirtiness with NO admitted
    // commit behind it (the commit was drained waves ago; only its
    // VISIBILITY changed), so nothing on the feed ends the loop's input
    // wait and a then-quiet space would sit out the idle window with W
    // still clamped. The replica's flip path resolves the wait
    // directly; the woken cycle derives over the foreign value and W
    // catches up. The wake also LATCHES (review thread r3739416418):
    // edge-triggered alone it was dropped whenever the flip fired while
    // no waiter was installed (mid-cycle), and the next #waitForInput
    // then slept the full idle window anyway; the latch converts the
    // edge to a level the next wait consumes.
    runtime.storageManager.open(space).replica.shadowFlipObserver = () => {
      this.#pendingShadowFlipWake = true;
      this.#feedArrived?.resolve();
    };
    runtime.storageManager.loadRecoveryObserver = (recovery) =>
      this.#observeLoadRecovery(recovery);

    // Phase 4 (builtins.md §4, LT3): the served navigateTo's
    // connectivity check — the intent write requires the acting session
    // CONNECTED to this (computing) space.
    runtime.connectedSessionProbe = (principal, sessionId) =>
      this.#options.server.hasLiveSessionFor(space, principal, sessionId);
    // §7's servedIntentSealFailures (independent review NOTE-b): the
    // builtin logs the failure either way; the serving loop owns the
    // counter.
    runtime.notifyServedIntentSealFailure = () => {
      this.#options.stats.servedIntentSealFailures += 1;
    };
    // Phase 4 (protocol.md §5): arm the acked-effect retirement scan —
    // a crash between an ack and its retirement re-owes the scan here.
    this.#effectsRetirementOwed = true;
    // OW45 arm-B stage 1: the tenure owes the space one root ensure
    // (design #6209 §1 — "space open", server-side, IS activation; all
    // three triggers ensure, sessionless ones included: idempotence
    // makes the repeat cost one fast-path read, and a warm-provisioned
    // space gets its root before its first human open). Gated on the
    // RULED test switch (options.ensureSpaceRoots, default ON): with
    // it off nothing arms, so the skip/re-arm machinery and every
    // rootEnsure counter stay untouched for the tenure.
    this.#rootEnsureOwed = this.#options.ensureSpaceRoots !== false;

    // W = read watermark doc (0 if absent).
    this.#watermark = readWatermarkSeq(engine);

    // Recovery/warm start are the same move (serving-loop.md §6 step 2):
    // the activation scan computes the stale (action, instance) set
    // from the basis index and SURFACES it (counted, logged). The scan
    // does not seed scheduler dirtiness. A fresh runtime holds no
    // materialized graph to mark, and its recovery CORRECTNESS rides
    // recompute-on-demand (a demanded pull recomputes regardless). A
    // runtime kept from an idle park holds one, and is taken only while
    // the store head is the one its tenure parked at (serving-loop.md §1,
    // "Parking"), so what its graph holds clean is still current.
    const scanHead = Engine.serverSeq(engine);
    const { stale, foreignReadInstances } = selectStaleBasisInstances(
      engine,
      { branch: "", space },
    );
    // Phase 5's foreign re-mark (serving-loop.md §3b's cross-space
    // bullet; §6 step 2): recorded FOREIGN inputs are judged against
    // their own space's co-hosted engine — same surfacing posture as
    // the home scan (counted and logged; recovery correctness rides
    // recompute-on-demand over the fresh runtime either way, so a
    // failed foreign-head resolution degrades to conservative
    // surfacing, never a wedge).
    if (foreignReadInstances.length > 0) {
      try {
        const foreignStale = await selectForeignStaleInstances(
          engine,
          { branch: "", space },
          (foreignSpace) => this.#options.server.engineForSpace(foreignSpace),
          stale,
          (foreignSpace) => this.#seeds.has(foreignSpace),
        );
        for (const entry of foreignStale) stale.push(entry);
      } catch (error) {
        logger.warn("basis-foreign-remark-failed", () => [
          `${foreignReadInstances.length} basis instance(s) carry ` +
          "cross-space reads and the foreign re-mark failed; " +
          "recompute-on-demand covers them (serving-loop.md §6 step 2)",
          error,
        ]);
      }
    }
    logger.info?.(
      "activate",
      `space ${space} activated: W=${this.#watermark} scanHead=${scanHead} ` +
        `staleInstances=${stale.length}`,
    );
    // §6 step 4 (Phase 3): undelivered events — stream head past the
    // per-stream eventWatermark — reprocess. The scan is the same
    // discovery the per-wave drain runs; activation only ARMS it.
    const pendingEventDocs = Engine.selectPendingStreamEventDocs(engine);
    for (const doc of pendingEventDocs) {
      for (const entry of doc.entries) {
        if (entry.deliveryDeferral === undefined) continue;
        this.#setActiveDeliveryCheckpoint(
          entry.eventId,
          entry.deliveryDeferral,
        );
        this.#rewatchProgramClosure(entry.eventId, entry.deliveryDeferral);
      }
    }
    if (pendingEventDocs.length > 0) {
      this.#eventScanOwed = true;
      // Scan-covered appends never reach #drainFeed (the subscribe-from-
      // scan-head filter drops their notices), so §7's `appended` counts
      // them here.
      this.#options.stats.events.appended += pendingEventDocs.reduce(
        (total, doc) => total + doc.entries.length,
        0,
      );
      logger.info?.(
        "activate-events",
        `space ${space}: ${pendingEventDocs.length} stream(s) hold ` +
          "undelivered events; reprocess armed (serving-loop.md §6 step 4)",
      );
    }
    // Subscribe from the scan head: drop queued records the scan covers.
    this.#feed = this.#feed.filter((record) => record.seq > scanHead);
    this.#activationScanHead = Math.max(scanHead, this.#watermark);
    this.#inputHead = Math.max(this.#inputHead, scanHead, this.#watermark);
    this.#coverageHead = Math.max(this.#coverageHead, scanHead);

    // serving-loop.md §6 step 5: RE-SEND pending durable outbound-append
    // rows — a crash between a wave commit (which wrote the rows) and
    // their delivery re-sends here; duplicates dedupe at the target's
    // eventId horizon. Co-hosted delivery is an engine commit, not a
    // network await.
    try {
      const drained = await outbox.deliverPendingAppends();
      this.#outboxDrainOwed = drained.remaining > 0;
    } catch (error) {
      // Arm the owed re-drain (the stage-G review's M-B): rows a failed
      // activation re-send leaves behind must ride the NEXT wave's
      // drain, not wait for the next appends-carrying wave or the
      // space's next tenure.
      this.#outboxDrainOwed = true;
      logger.warn("activation-resend-failed", () => [
        "outbox re-send on activation failed; rows kept for the next " +
        "drain (serving-loop.md §6 step 5)",
        error,
      ]);
    }

    // The seal destination + the §3d run stamper (stage F names the
    // sanctioned internal stamp kinds when installing the destination:
    // "bookkeeping", used by the watermark write below) + the
    // per-(action × instance) run-supply resolver (stage P2-F): the
    // scheduler consults it at the reactive-action choke point and runs
    // a demanded action once per instance, stamped from the demand
    // registry through the seam above.
    runtime.installSealDestination(this, {
      runStamper: (tx, info) => this.#stampRun(tx, info),
      runDemanderResolver: (pieceRootIds) => this.#demandersFor(pieceRootIds),
      runSessionDemandResolver: (pieceRootIds, writtenIds) =>
        this.#sessionDemandTestFor(pieceRootIds, writtenIds),
      dispatchedEffectCarriage: (effectKey) =>
        this.#outbox?.hasDispatchedCarriage(effectKey) ?? false,
    });

    const currencyIndex = this.#options.policy?.currencyIndex;
    if (currencyIndex !== undefined) {
      runtime.scheduler.trackChangedPieces();
      this.#currency = new StoreCurrency({
        space,
        server: this.#options.server,
        mode: currencyIndex,
        epoch: this.#options.policy?.currencyEpoch ?? DEFAULT_CURRENCY_EPOCH,
        serviceIdentity: this.#options.serviceIdentity,
        stats: this.#options.stats,
        onOwed: () => {
          this.#pendingCurrencyWake = true;
          this.#feedArrived?.resolve();
        },
        onMarked: (rearm) => {
          for (const { key, seq } of rearm) this.#noteRearmed(key, seq);
          this.#pendingStructureRetryWake = true;
          this.#feedArrived?.resolve();
        },
        runs: (piece) => runtime.scheduler.hasNodesUnderDemandRoot(piece),
      });
    }

    this.#active = true;
    this.#options.stats.activeSpaces += 1;
    // The wakes for the checkpoints §6 step 4 replayed above: a wake is the
    // active tenure's to hold.
    for (const [eventId, checkpoint] of this.#deliveryCheckpoints) {
      this.#scheduleDeliveryFailureWake(eventId, checkpoint);
    }
    void this.#loop(runtime);
  }

  /** Resolved co-hosted engines for FOREIGN spaces this loop's waves
   * provision into (protocol.md §2b — Phase 5). Populated by
   * #resolveForeignEngines ahead of each commit step; the sink's
   * engineFor lookup is synchronous, so a miss here is a sequencing
   * bug, not a recoverable state. Cleared on park, so that it holds no
   * engine the memory server closes once the tenure has ended. */
  readonly #foreignEngines = new Map<MemorySpace, Engine.Engine>();

  /** The spaces the tenure's owner's own toolshed hosts. */
  #ownerHosts: OwnerSpaceHosts | undefined;

  /** The spaces at a host the launch names, each with that host, once the
   * tenure's runtime is built (`#seededSpaces`). */
  #seeds: ReadonlyMap<MemorySpace, string> = new Map();

  #foreignEngineFor(space: MemorySpace): Engine.Engine {
    const engine = this.#foreignEngines.get(space);
    if (engine === undefined) {
      // The commit-step backstop (serving-loop.md §3d): reachable only
      // if a foreign batch bypassed #resolveForeignEngines — the
      // accumulation gate admits sanctioned crossings and the cycle
      // resolves their engines before commitWave, so this names a bug.
      throw new Error(
        `no resolved co-hosted engine for foreign space ${space}: the ` +
          "wave commit step runs after #resolveForeignEngines " +
          "(protocol.md §2b; serving-loop.md §3d's commit-step backstop)",
      );
    }
    return engine;
  }

  /**
   * The spaces the tenure's space's owner's own toolshed hosts, read in the
   * owner's home site table through `runtime`, or `undefined` where the
   * deployment allows no such origin, or the space has no owner but itself,
   * whose own site table its members may write. A table that cannot be read
   * fails the tenure, since without it the space's reads would go through the
   * route and place an owner-hosted space on the deployment.
   */
  async #readOwnerSpaceHosts(
    runtime: Runtime,
  ): Promise<OwnerSpaceHosts | undefined> {
    const { spaceHostOrigins, server, engine, space } = this.#options;
    if (spaceHostOrigins === undefined) return undefined;
    const owner = server.resolveSpaceOwner(engine, space);
    if (owner === undefined || owner === space) return undefined;
    return await readOwnerSpaceHosts(
      runtime,
      owner as MemorySpace,
      spaceHostOrigins,
    );
  }

  /**
   * The spaces at a host the launch names (`spaceHostSeeds()`), once the
   * tenure may read them. Fails the tenure of such a space itself, which
   * this process does not serve from a copy of its own, and a tenure without
   * a route, through which alone such a space's writes are refused. A host
   * that refuses this runtime's key, or cannot be reached, fails no tenure:
   * each load of a document there fails with that reason
   * (`documentLoad()`), which a wish reports as its error. A runtime kept
   * from an earlier tenure asks a host that failed it again.
   */
  async #seededSpaces(
    runtime: Runtime,
  ): Promise<ReadonlyMap<MemorySpace, string>> {
    const seeds = runtime.storageManager.spaceHostSeeds?.() ??
      new Map<MemorySpace, string>();
    this.#seeds = seeds;
    const servedHost = seeds.get(this.#options.space);
    if (servedHost !== undefined) {
      throw new Error(
        `space ${this.#options.space} is held at ${servedHost}, as the ` +
          "launch names; this process does not serve it from a copy of its own",
      );
    }
    if (seeds.size > 0 && this.#options.route === undefined) {
      throw new Error(
        "a serving runtime that reads spaces at a host the launch names " +
          "needs a route, which refuses their writes (serving-loop.md §2, " +
          '"A space at a host the launch names")',
      );
    }
    for (const space of seeds.keys()) {
      if (
        runtime.storageManager.spaceAccessError?.(space) !== undefined ||
        runtime.storageManager.spaceSessionError?.(space) !== undefined
      ) {
        try {
          await runtime.storageManager.retrySpaceAccess?.(space);
        } catch (error) {
          logger.warn("seeded-space-access-retry-failed", () => [
            `space ${space} at its host: asking again failed; each load ` +
            "from it reports that reason:",
            error,
          ]);
        }
      }
    }
    return seeds;
  }

  /** Resolve the co-hosted engines for a closing wave's foreign spaces
   * (Phase 5): same host, same process — store sequencing, not a
   * network await (protocol.md §2b). Failure is isolated PER SPACE
   * (the F1b fix): a space whose engine cannot resolve fails exactly
   * the contributions targeting it (wave.failForeignSpace — requeue
   * for events, drop for derivations; counted) and the wave commits
   * the rest. Before this isolation the un-caught await threw out of
   * the cycle — loop-failed → park + backoff for the HOME space, the
   * exact "space outage from one misdirected materialization" class
   * the RULED 2026-08-14 (c) accumulation refusal was built to
   * prevent, re-opened at the commit step. */
  async #resolveForeignEngines(wave: WaveAccumulator): Promise<void> {
    for (const space of wave.foreignSpaces) {
      if (this.#foreignEngines.has(space)) continue;
      try {
        this.#foreignEngines.set(
          space,
          await this.#options.server.engineForSpace(space),
        );
      } catch (error) {
        this.#options.stats.foreignEngineFailures += 1;
        logger.warn("foreign-engine-resolution-failed", () => [
          `co-hosted engine for foreign space ${space} failed to ` +
          "resolve; failing its contributions action-scoped and " +
          "committing the rest of the wave (protocol.md §2b; " +
          "serving-loop.md §3d's failure isolation)",
          error,
        ]);
        wave.failForeignSpace(
          space,
          describeFailure(error),
        );
      }
    }
  }

  /**
   * THE SESSION REMOUNT's trigger, delivered by the host (storage/v2.ts
   * `consumeOwedSessionRemount` holds the mechanism and the argument): an
   * admitted commit touched `space`'s ACL doc, so a session this tenure's
   * runtime holds on that space — revoked when an EARLIER ACL landed — may
   * now re-open under a different verdict.
   *
   * `space` is usually NOT this server's own. The session that starves is
   * typically a CROSS-SPACE replica: a served dispatch whose argument set
   * links into another space, where an access-list change revoked the
   * serving plane's session, such as one bound to an owner the list no
   * longer names. That is why this is a host fan-out rather than this
   * server's own `enqueueCommit`: the ACL commit and the starved session
   * are in different spaces.
   *
   * Sibling, not a duplicate, of `#rootEnsureAwaitingOwner`'s re-arm
   * below — the same boot order, the same trigger, one layer down (that
   * one re-arms an owed ensure for THIS space; this one re-arms an owed
   * session.open for ANY space this runtime reads).
   */
  noteSpaceAclChanged(space: MemorySpace): void {
    this.#runtime?.storageManager.noteSpaceAclChanged?.(space);
    // For this tenure's own space, the notice is also how it hears of a
    // deletion: it holds no session there for a revocation to reach
    // (serving-loop.md, "A deleted space"). A deleted space ends the
    // tenure for good.
    if (
      space === this.#options.space && this.#active &&
      Engine.findSpaceDeletion(this.#options.engine, space) !== undefined
    ) {
      void this.park(SPACE_DELETED_PARK);
    }
  }

  /** The host's in-process feed (plane (d)): every admitted commit for
   * this space, own derived commits included (skipped by class + holder
   * below — serving-loop.md §3's self-echo rule). */
  enqueueCommit(record: AdmittedCommitNotice): void {
    if (this.#structureLoadChangedDocs !== undefined) {
      for (const write of record.writes) {
        const seen = this.#structureLoadChangedDocs.get(write.id);
        if (seen === undefined || record.seq < seen) {
          this.#structureLoadChangedDocs.set(write.id, record.seq);
        }
      }
    }
    // The no-owner skip's re-arm (see #rootEnsureAwaitingOwner): the
    // genesis ACL just landed — the owner is now resolvable, so the
    // tenure re-owes its ensure. Checked on the raw doc id: the ACL
    // document IS `of:<space>` (the memory server's aclDocId).
    if (
      this.#rootEnsureAwaitingOwner &&
      record.writes.some((write) => write.id === `of:${this.#options.space}`)
    ) {
      this.#rootEnsureAwaitingOwner = false;
      this.#rootEnsureOwed = true;
    }
    if (record.warm === true) {
      // The warm request's demand half (see #warmDemandKeys): captured
      // for every warm notice — pre-activation pendings, the
      // registration drain, and mid-tenure arrivals alike — and a
      // fresh capture notes a demand change so an idle-waiting loop
      // runs a fresh demand pass over it (the same latch a session's
      // watch change sets).
      let captured = false;
      let named = false;
      for (const write of record.writes) {
        // The canonical key encoding (the registry's own), so warm keys
        // can never drift from client demand keys.
        const key = toDirtyKey(write.id, write.scopeKey);
        if (!this.#warmDemandKeys.has(key)) {
          this.#warmDemandKeys.set(key, write);
          captured = true;
        }
        // A lifecycle verb registers its staged keys as warm demand
        // before its own warm notice names them, so what decides whether
        // a notice is kept is the keys the kept notices name.
        if (!this.#warmNoticeKeys.has(key)) {
          this.#warmNoticeKeys.add(key);
          named = true;
        }
      }
      if (named) this.#warmNotices.push(record);
      if (captured) this.noteDemandChanged("warm");
    }
    this.#feed.push(record);
    if (
      record.class === "authored" && this.#active &&
      !this.#pendingSettles.has(record.seq)
    ) {
      this.#pendingSettles.set(record.seq, {
        seq: record.seq,
        admittedAt: performance.now(),
        cyclesAtAdmit: this.#cycleCounter,
        wavesAtAdmit: this.#wavesCommitted,
        growthAtAdmit: this.#growthWakeCounter,
        eventAppend: (record.eventAppends?.length ?? 0) > 0,
      });
      // A new input closes the previous input's growth-attribution window.
      this.#lastCovered = undefined;
      if (this.#pendingSettles.size > 4096) {
        const oldest = this.#pendingSettles.keys().next().value;
        if (oldest !== undefined) this.#pendingSettles.delete(oldest);
        this.#options.stats.settle.dropped += 1;
      }
    }
    this.#feedArrived?.resolve();
  }

  /** (d′): record coverage for every pending authored input
   * ≤ `coveredThrough` (W advanced past it in the wave that just
   * committed). */
  #recordSettleCoverage(coveredThrough: number): void {
    const now = performance.now();
    const series = this.#options.stats.settle.series;
    for (const [seq, rec] of this.#pendingSettles) {
      if (seq > coveredThrough) continue;
      this.#pendingSettles.delete(seq);
      const entry = {
        space: this.#options.space,
        seq,
        admittedAt: rec.admittedAt,
        coveredAt: now,
        ms: now - rec.admittedAt,
        waves: this.#wavesCommitted - rec.wavesAtAdmit,
        cycles: this.#cycleCounter - rec.cyclesAtAdmit,
        growthWakes: this.#growthWakeCounter - rec.growthAtAdmit,
        class: "value-only" as const,
        eventAppend: rec.eventAppend,
      };
      series.push(entry);
      this.#lastCovered = {
        entry,
        wavesAtCoverage: this.#wavesCommitted,
      };
    }
    if (series.length > SETTLE_SERIES_MAX) {
      this.#options.stats.settle.dropped += series.length - SETTLE_SERIES_MAX;
      series.splice(0, series.length - SETTLE_SERIES_MAX);
    }
  }

  /** (d′): a push-growth wake fired — attribute it to the most
   * recently covered input (adjacency); its structural-growth landing is
   * the next derived commit. */
  #noteGrowthWakeForSettle(): void {
    const last = this.#lastCovered;
    if (last === undefined) return;
    if (last.growthWakeAt === undefined) last.growthWakeAt = performance.now();
    last.awaitingLanding = true;
  }

  /** (d′): a derived commit landed after a growth wake — the
   * structural-growth path's landing for the attributed input. */
  #recordGrowthLanding(): void {
    const last = this.#lastCovered;
    if (last?.awaitingLanding !== true) return;
    delete last.awaitingLanding;
    const now = performance.now();
    const entry = last.entry;
    entry.class = "structural-growth";
    entry.growthLandedAt = now;
    entry.msGrowth = now - entry.admittedAt;
    entry.growthWaves = entry.waves +
      (this.#wavesCommitted - last.wavesAtCoverage);
    if (last.growthWakeAt !== undefined) {
      entry.graceMs = now - last.growthWakeAt;
    }
  }

  /** Reconsiders demanded roots after a session's demand changes. Each
   * notification latches a cycle and wakes a loop waiting on input; the
   * notifications that arrive before that cycle's demand pass share it. Each
   * also advances the demand generation, so a pass that already captured its
   * rows re-arms on completion. */
  noteDemandChanged(
    reason: "watch" | "push-growth" | "warm" = "watch",
  ): void {
    // MINOR-1: a fresh demand note — bump the generation so a pass that
    // already snapshotted its rows re-latches on completion.
    this.#demandNoteGeneration += 1;
    // (d′) — flag 1/2 instrumentation: count the wake sources
    // (the push-growth notify is the NEW site) and remember that a growth
    // wake fired, so the settle series can class the inputs it covers.
    // A WARM capture (the explicit warm request's staged instances
    // entering #warmDemandKeys) counts apart from client watch changes,
    // so `watchWakes` keeps meaning exactly the session-watch notifies.
    if (reason === "push-growth") {
      this.#options.stats.demand.pushGrowthWakes += 1;
      this.#growthWakeCounter += 1;
      this.#noteGrowthWakeForSettle();
    } else if (reason === "warm") {
      this.#options.stats.demand.warmWakes += 1;
    } else {
      this.#options.stats.demand.watchWakes += 1;
    }
    this.#pendingDemandWake = true;
    this.#feedArrived?.resolve();
  }

  /**
   * Has the view planner let go of what it holds for the views of a session
   * that has detached or been removed. Nothing else tells the planner: a
   * detach changes no demand and commits nothing, so no cycle follows it,
   * and the planner would hold the session's walks until its next plan.
   */
  noteSessionDetached(sessionId: string): void {
    this.#viewPlanPublisher.releaseSession(sessionId);
  }

  /**
   * Has the view planner keep what it holds for the views of a session that
   * has opened or come back, where a plan under way was to let go of it.
   */
  noteSessionAttached(sessionId: string): void {
    this.#viewPlanPublisher.retainSession(sessionId);
  }

  /**
   * Has the next cycle judge again each root left unloaded because the
   * store could serve it, and each piece that runs and is stale upstream
   * (serving-loop.md §3b): the space's currency index changed from outside
   * this loop. A loop with neither, and with no judgment under way that
   * may leave a root unloaded, does nothing.
   */
  noteCurrencyChanged(): void {
    if (this.#currency?.noteIndexChanged() !== true) return;
    this.#options.stats.currency.indexWakes += 1;
    this.#pendingCurrencyWake = true;
    this.#feedArrived?.resolve();
  }

  /**
   * Helper for `#loadDemandedStructure()`, which sets the timer that wakes
   * the loop when the record of a slice expires, for as long as a root is
   * left unloaded, or a piece that runs is stale upstream
   * (serving-loop.md §3b). A slice that read a clock goes stale at the
   * clock's next tick with no commit to report it, so the loop asks for a
   * judgment then. The judgment that follows sets the timer again, for the
   * next such time.
   */
  #armCurrencyExpiry(): void {
    const at = this.#currency?.nextExpiry;
    if (at === this.#currencyExpiryAt) return;
    clearTimeout(this.#currencyExpiryTimer);
    this.#currencyExpiryAt = at;
    this.#currencyExpiryTimer = at === undefined
      ? undefined
      : setTimeout(() => {
        this.#currencyExpiryTimer = undefined;
        this.#currencyExpiryAt = undefined;
        if (this.#currency?.noteIndexChanged() !== true) return;
        this.#options.stats.currency.expiryWakes += 1;
        this.#pendingCurrencyWake = true;
        this.#feedArrived?.resolve();
      }, Math.max(0, at - Date.now()));
  }

  /**
   * Queue a lifecycle verb for the next wave cycle. Resolves with the
   * verb's receipt once the wave that carried its writes has committed
   * and its `confirm` step has passed; rejects with the verb's own
   * error, with `confirm`'s, or with {@link LIFECYCLE_VERB_SPACE_PARKED}
   * when the space parks before the verb ran — the one rejection the
   * host answers by queuing the verb on the successor tenure.
   */
  runLifecycleVerb<T>(verb: LifecycleVerb<T>): Promise<T> {
    if (!this.#active) {
      return Promise.reject(new Error(LIFECYCLE_VERB_SPACE_PARKED));
    }
    return new Promise<T>((resolve, reject) => {
      this.#lifecycleVerbs.push({
        verb: verb as LifecycleVerb<unknown>,
        resolve: resolve as (receipt: unknown) => void,
        reject,
      });
      // A verb is input: wake the loop out of its idle wait.
      this.#feedArrived?.resolve();
    });
  }

  //
  // TransactionSealDestination
  //

  seal(tx: IExtendedStorageTransaction): Promise<Result<Unit, CommitError>> {
    // A transaction opened during this tenure and closed after it parked
    // commits nothing: the lease is released and no loop remains to
    // commit a wave. When the runtime outlived the park, the refusal is
    // what keeps a successor tenure from being handed a runtime that
    // tried to write in between.
    if (this.#parkRequested) {
      this.#noteRefusedWriteAfterPark();
      return Promise.resolve({
        error: {
          name: "StorageTransactionAborted",
          message: `space ${this.#options.space}: the transaction closed ` +
            "after its serving tenure parked; nothing commits once the " +
            "lease is released (serving-loop.md §2)",
          reason: new Error(SEAL_AFTER_PARK_REFUSED),
        },
      });
    }
    // A transaction stamped `directCommit` commits to the store on its own
    // (docs/features/server-pattern-lifecycle.md): serialized on the same
    // chain as wave seals, since it applies to the replica overlay through
    // sealNative once the store has taken it.
    const direct = this.#directCommits.get(tx);
    if (direct !== undefined) {
      const committed = this.#sealChain.then(() =>
        this.#commitDirect(tx, direct)
      );
      this.#sealChain = committed.then(() => undefined, () => undefined);
      return committed;
    }
    // Effect-COMPLETION routing (stage G, serving-loop.md §4): a marked
    // writeback of a served effect commits as its OWN derived-class
    // commit — it never enters a wave (§4's "never passes through §3d's
    // sealing"; the run is long over when the response arrives, so no
    // stamp exists to seal under). Serialized on the same chain as wave
    // seals: both mutate the replica overlay through sealNative.
    const completionKey = effectCompletionKeyOf(tx);
    if (completionKey !== undefined) {
      const committed = this.#sealChain.then(() =>
        this.#commitEffectCompletion(tx, completionKey)
      );
      this.#sealChain = committed.then(() => undefined, () => undefined);
      return committed;
    }
    // The LT1 late-seal REFUSAL (stage C build W3, (α1b); events.md §4:
    // "an entry whose in-process run does not complete within its
    // appending wave is dispatched by the drain alone"): an in-process
    // copy sealing into any wave but the one its emitter sealed into —
    // the deadline closed its wave while the copy was still running, or
    // the copy dispatched after the close — is refused BEFORE it enters
    // a wave (nothing of it reaches the replica overlay, so the drain's
    // copy running next reads clean state). Its consequences are
    // discarded; the durable entry, which landed with the emitter, is
    // the one the drain re-runs WITH a streamEntry — the one completed
    // run. Checked before #openWave(): a refused copy must not open an
    // empty wave of its own. The refusal also does NOT wake the loop
    // (`#feedArrived` is left alone): nothing of the copy needs a cycle,
    // and the drain's copy of the same entry — queued by the drain that
    // already found the entry unmarked — wakes it on its own seal. A
    // future caller that relied on "every seal wakes the loop" would
    // not get that from a refused seal.
    const appending = this.#lt1AppendingWave.get(tx);
    if (
      appending !== undefined &&
      (appending === null || appending !== this.#currentWave)
    ) {
      this.#options.stats.events.lt1LateSealsRefused += 1;
      const context = waveRunContextOf(tx);
      logger.debug?.(
        "lt1-late-seal-refused",
        `space ${this.#options.space}: LT1 in-process copy of ` +
          `${context?.eventId ?? "?"} sealed outside its appending wave; ` +
          "refused — the drain delivers the durable entry (events.md §4)",
      );
      return Promise.resolve({
        error: {
          name: "StorageTransactionAborted",
          message: "LT1 in-process copy refused at the seal destination: it " +
            "completed outside the wave that carries its durable entry; " +
            "the drain delivers that entry exactly once (events.md §4, " +
            "one durable entry = one completed run)",
          reason: new Error(LT1_LATE_SEAL_REFUSED),
        },
      });
    }
    const wave = this.#openWave();
    this.#waveByTx.set(tx, wave);
    const runningVerb = this.#lifecycleVerbHolding(tx);
    this.#recordLifecycleVerbWrites(tx);
    const sealed = this.#sealChain.then(async () => {
      const before = wave.contributionCount;
      const result = await wave.seal(tx);
      // An accepted seal that added no contribution — a transaction with
      // nothing to write — settles nothing at the wave commit, so a verb
      // is not held to it.
      if (
        result.error === undefined && runningVerb !== undefined &&
        wave.contributionCount > before
      ) {
        runningVerb.contributions.push({
          wave,
          index: wave.contributionCount - 1,
        });
      }
      return result;
    }).then(
      (result) => {
        if (result.error !== undefined) {
          // An EVENT-STAMPED tx that failed its seal requeues its
          // event (owner review P1-2): the served navigateTo's intent
          // tx is a separate event-handler-stamped tx, and an isolated
          // seal failure must not leave the event consequenced-clean
          // with the intent lost. Noted INSIDE the seal chain, so the
          // flush's pre-commit `await #sealChain` barrier guarantees
          // the mark precedes commitWave. Non-event contexts note
          // nothing (noteSealFailure filters, and it also leaves out a
          // durable entry's ACL-document refusal, whose consequence is the
          // error the scheduler seals for it).
          wave.noteSealFailure(waveRunContextOf(tx), result.error);
        } else {
          // The drain's in-flight guard: an ACCEPTED event-handler seal
          // for a drained copy means its consequence mark now rides an
          // open wave — the copy stays in flight until the wave outcome
          // says the store committed or requeued it (never released at
          // seal; see #drainInFlight). The mark rides the transaction
          // stamped with the entry (`streamEntry`); a sibling transaction
          // of the same event, an intent a handler issues, carries none
          // and says nothing about the copy.
          const context = waveRunContextOf(tx);
          if (
            context?.kind === "event-handler" &&
            context.eventId !== undefined &&
            context.streamEntry !== undefined &&
            this.#drainInFlight.has(context.eventId)
          ) {
            this.#drainInFlight.set(context.eventId, {
              phase: "marked",
              wave,
            });
          }
        }
        return result;
      },
    );
    this.#sealChain = sealed.then(() => undefined, () => undefined);
    // The F4 window: a seal chained during the cycle's last microtasks
    // (after wave-detach) is not yet APPLIED when #hasWork() evaluates
    // — count it as pending work until the chain settles, so the loop
    // runs one more cycle instead of sleeping out the idle window over
    // a real contribution (correctness was never at stake — the
    // wait's timeout commits the pending wave — but the wake should
    // be deterministic, not eventually-timed). A pre-detach seal
    // drains before its own cycle's `await #sealChain`, adding no
    // extra cycle.
    this.#pendingWaveSeals += 1;
    const sealApplied = () => {
      this.#pendingWaveSeals -= 1;
    };
    sealed.then(sealApplied, sealApplied);
    // The scheduler runs autonomously off storage notifications: a seal
    // can arrive while the loop waits for input, and the wave it opened
    // must be committed — wake the loop.
    this.#feedArrived?.resolve();
    return sealed;
  }

  /**
   * Stage a cross-space event append onto the CURRENT wave for the run
   * owning `tx` (Phase 3; events.md §2's cross-space arm — the append
   * travels via the outbox as an authored commit, and the acting
   * identity travels WITH it). Dispatched from the send site
   * (cell.ts's serving branch) through the runtime's installed
   * destination.
   */
  stageOutboundAppend(
    tx: IExtendedStorageTransaction,
    row: OutboxAppendRow,
  ): void {
    if (this.#parkRequested) {
      // The same refusal `seal()` gives a transaction outliving the tenure.
      this.#noteRefusedWriteAfterPark();
      throw new Error(
        `space ${this.#options.space}: a cross-space event append was ` +
          "staged after its serving tenure parked; nothing commits once " +
          "the lease is released (serving-loop.md §2)",
      );
    }
    const wave = this.#openWave();
    this.#waveByTx.set(tx, wave);
    wave.enqueueOutboundAppend(tx, row);
    this.#feedArrived?.resolve();
  }

  /**
   * TransactionSealDestination (stage G): take ownership of a sealed
   * transaction's post-commit effects — the loop hands external effects
   * to the outbox POST-wave-commit (serving-loop.md §3), never at seal,
   * where "ok" only means accepted into a wave. Effects of an abandoned
   * wave are discarded with it (park — the runtime dies, the
   * crash-equivalent path memo re-miss covers).
   */
  deferSealedEffects(
    tx: IExtendedStorageTransaction,
    effects: readonly PostCommitSideEffect[],
  ): boolean {
    const wave = this.#waveByTx.get(tx);
    if (wave === undefined) return false;
    if (!this.#active || this.#outbox === undefined || wave.closed) {
      abandonRunnerAcceptanceEffects(effects, "Serving wave is closed");
      // The park-race straggler (the stage-G review's m-3): a tx that
      // sealed into a wave this server has since abandoned — or whose
      // commit resolves while the space is parking/parked — hands its
      // effects over AFTER the park cleared #pendingEffectsByWave and
      // closed the outbox. OWN AND DROP
      // them (return true, store nothing): the abandoned wave's
      // effects are the intended crash-equivalent path §4/§6 already
      // cover (the effect re-misses from its memo key on demand), an
      // inline flush here would fire network work for a contribution
      // that never committed, and the pre-fix re-created map entry —
      // keyed by a wave no cycle will ever consume — leaked the wave
      // and its transactions for the server's lifetime.
      return true;
    }
    let pending = this.#pendingEffectsByWave.get(wave);
    if (pending === undefined) {
      pending = [];
      this.#pendingEffectsByWave.set(wave, pending);
    }
    pending.push({ tx, effects, context: waveRunContextOf(tx) });
    // Wake the loop: an effect-only batch (all-no-op tx — no
    // contribution) is otherwise invisible to it, and a handoff that
    // lands while the loop sits in #waitForInput would sleep out the
    // full idle window before the wave closes (round-2 thread 1).
    this.#feedArrived?.resolve();
    return true;
  }

  /** DIAGNOSTIC (tests): how many waves currently hold deferred effect
   * batches — the m-3 leak pin (a park-race straggler must not
   * re-create an entry nothing consumes). */
  get deferredEffectWaveCount(): number {
    return this.#pendingEffectsByWave.size;
  }

  /**
   * DIAGNOSTIC (tests): whether the loop is SUSPENDED on its input wait —
   * it ended a cycle with `#hasWork()` false and is now parked on
   * `#waitForInput`, having installed a waiter that nothing has resolved.
   *
   * This is the loop's settled state rather than a pause inside a cycle.
   * A loop whose cycles keep finding work of their own never reaches it:
   * `#hasWork()` holds at the end of each one, so the next begins without
   * the wait being entered at all. That is what makes it a test's
   * quiescence signal — the settling itself, observed, rather than an
   * interval during which nothing was seen to happen.
   */
  get suspendedOnInput(): boolean {
    return this.#feedArrived !== undefined;
  }

  /**
   * Whether this tenure, at this instant, has nothing to do that it knows of.
   * Its loop is suspended on its input wait with no input, seal, drain, demand
   * pass, retry or commit outstanding and no wake of its own armed; its
   * runtime's scheduler has nothing to run and no commit in flight; and no
   * effect or asynchronous built-in is working on its behalf.
   *
   * An event stays pending through this when what it waits for lies outside
   * the loop: the program closure another runtime has yet to write, or
   * recovery evidence for a delivery in its failed state (events.md §5). A
   * time gate's trailing wake is not waited for, as a client's `idle()` does
   * not wait for one.
   */
  get quiescent(): boolean {
    const runtime = this.#runtime;
    return runtime !== undefined && this.#atRest() &&
      runtime.scheduler.isIdleWithPendingCommits() &&
      !runtime.hasAsyncWorkPending &&
      (this.#outbox?.inflightCount ?? 0) === 0 &&
      this.#currency?.storing !== true && !this.#pendingCurrencyWake;
  }

  /**
   * Resolves once the loop has come to rest, and everything that could still
   * disturb that rest has finished: the effects and built-ins working for it,
   * and every frame the memory server has sent toward its runtime. Or once the
   * tenure has ended. Says nothing of the loop after that;
   * `ExecutorHost.whenQuiescent()` reads {@link quiescent} and the loops' rests
   * to learn whether it stayed there.
   */
  async whenQuiescent(): Promise<void> {
    while (this.#active && !this.#atRest()) await this.#nextRest.promise;
    const runtime = this.#runtime;
    if (!this.#active || runtime === undefined) return;
    await this.#currency?.stored;
    await this.#carriedDemand?.settled;
    await this.#outbox?.settle();
    await runtime.settled();
    await this.#options.server.idle();
    await runtime.storageManager.inputSynced?.();
    await runtime.storageManager.framesApplied?.();
  }

  /**
   * Whether the loop is suspended on its input wait and nothing it owes will
   * wake it: what `quiescent` asks of the loop itself, each part of which ends
   * in a further suspension.
   */
  #atRest(): boolean {
    return this.suspendedOnInput && this.#feed.length === 0 &&
      this.#nothingOwed() && !this.#pendingShadowFlipWake &&
      !this.#outboxDrainOwed && this.#deferredRescanTimer === undefined &&
      this.#originFollowsInFlight.size === 0;
  }

  /** DIAGNOSTIC (tests): the demanding identities recorded for a root
   * doc across its demand keys — M1's demand carriage (Phase 2), space
   * roots included (stage B). Two principals demanding one root yield
   * two entries; two sessions of one principal yield two. */
  demandedIdentitiesOf(id: string): ScopeKeyIdentity[] {
    const identities: ScopeKeyIdentity[] = [];
    for (const [key, demanders] of this.#demandersByKey) {
      if (!key.endsWith(`\0${id}`)) continue;
      for (const identity of demanders.values()) identities.push(identity);
    }
    return identities;
  }

  /**
   * The wave open at the call, if a seal has opened one: what the cycle
   * asks after awaiting a commit, having closed the wave it committed.
   */
  #waveOpenNow(): WaveAccumulator | undefined {
    return this.#currentWave;
  }

  #openWave(): WaveAccumulator {
    if (this.#currentWave === undefined) {
      const { engine, space } = this.#options;
      const runtime = this.#runtime!;
      const wave = new WaveAccumulator({
        space,
        basisSeq: Engine.serverSeq(engine),
        // The wave-level identity fallback: the serving session's own.
        // Per-run demanded identities arrive via #stampRun's run
        // contexts (M1), which take precedence per contribution.
        scopeKeyIdentity: runtime.scopeKeyIdentity,
        replicaFor: (s) => runtime.storageManager.open(s).replica,
        lease: this.#lease,
        waitingDatabases: this.#waitingDatabases,
        // §3d refusals are COUNTED (§7): a non-zero count names an
        // undeclared commit path — the class that wedged the resumed
        // list builtins' recovery seeds until they stamped bookkeeping.
        onUnstampedSeal: () => {
          this.#options.stats.unstampedSealRefusals += 1;
        },
        // Fan-out stage B's counters (stats.ts): the early-emit guard's
        // fail-closed refusals, and design §B5's accept-and-count
        // undemanded narrowing runs.
        onEarlyEmitRefusal: () => {
          this.#options.stats.earlyEmitRefusals += 1;
        },
        onSessionCeilingRefusal: () => {
          this.#options.stats.sessionCeilingRefusals += 1;
        },
        onUndemandedNarrowing: () => {
          this.#options.stats.undemandedNarrowingRuns += 1;
        },
        // The Phase-5 serving posture (serving-loop.md §3d; protocol.md
        // §2b): foreign-space writes are ADMITTED at accumulation IFF
        // the sealing run carries the §2b delegated carriage (acting
        // identity + capabilityRef — the sanctioned `.inSpace`/
        // provisioning shape, which #stampRun supplies for served runs
        // acting as a principal) AND the acting identity holds a
        // structural write grant for the TARGET space (the probe
        // below — the F1 fix: carriage alone is minted for every
        // acting run and authorizes nothing). A carriage-less OR
        // ungranted foreign write — the lunch-wall class: a run
        // resolving against the SERVICE identity's ambient state, or
        // one reaching for a space its actor holds no authority
        // over — refuses action-scoped, loud, and counted into §7's
        // foreignWriteRefusals.
        foreignWrites: "accept",
        // The co-hosted memory server's structural grant supply
        // (protocol.md §2b): the target's own ACL granting the actor
        // WRITE — fail-closed otherwise, for a malformed DID or a space
        // no store holds as much as for an ungranted actor. The refusal
        // reason is logged here; the wave's refusal message stays
        // generic.
        foreignWriteGrant: async (foreignSpace, acting) => {
          // A space at a host the launch names takes no served write
          // (serving-loop.md §2, "A space at a host the launch names"), and
          // a copy of it on this process's store grants nothing. Refused
          // here, the write is the run's own deterministic refusal; refused
          // only at the route, the wave's commit would fail as a foreign
          // one and its event would replay into the same refusal.
          const seededRefusal = seededSpaceWriteRefusal(
            this.#seeds,
            foreignSpace,
          );
          if (seededRefusal !== undefined) {
            logger.warn("foreign-write-ungranted", () => [
              `foreign write to ${foreignSpace} by acting identity ` +
              `${acting.user} refused: ${seededRefusal}`,
            ]);
            return false;
          }
          const verdict = await this.#options.server
            .foreignWriteAuthorityFor(foreignSpace, acting.user);
          if (!verdict.granted) {
            logger.warn("foreign-write-ungranted", () => [
              `foreign write to ${foreignSpace} by acting identity ` +
              `${acting.user} holds no structural grant: ` +
              `${verdict.reason} (protocol.md §2b)`,
            ]);
          }
          return verdict.granted;
        },
        onForeignWriteRefusal: () => {
          this.#options.stats.foreignWriteRefusals += 1;
        },
        // The memory server decides a served run's access-list change when
        // the run seals, as its commit would against the store then.
        spaceAccessAuthority: (change) =>
          this.#options.server.checkServedAclChange(change),
        undeliveredStreamEventIds: (sidecarId) =>
          this.#undeliveredStreamEventIds(sidecarId),
      });
      this.#currentWave = wave;
      this.#uncommittedWaves.add(wave);
    }
    return this.#currentWave;
  }

  /** serving-loop.md §3d's stamping duty: the scheduler hands every run
   * here. Per-run demanded identities (M1) PASS THROUGH this seam
   * (Phase 2): a run whose ServerRunInfo carries a demand-supplied
   * identity resolves its scoped reads, result cells, seal, basis rows,
   * and outbox carriage against THAT instance; a run without one keeps
   * the wave-level identity (the cardinality-1 fallback). The SUPPLY
   * side landed with stage P2-F: the scheduler consults
   * `#runInstancesFor` (installed beside this stamper) and runs a
   * demanded action once per instance, filling these fields per run.
   *
   * ATTRIBUTION (protocol.md §1; fan-out stage B, RULED 2026-08-16 —
   * design §F): a run's RESOLUTION identity and its ATTRIBUTION are two
   * things. The demand-supplied pair resolves the run's scoped
   * addresses (a full pair, so a narrower read it discovers still names
   * a real demanded instance). What the run ACTS AS is derived from the
   * scope it DISCOVERS by running — space → no actor; user → the user
   * (`firedAt.session = "server"` on its events); session → the pair —
   * settled at the seal from the transaction's read-scope ratchet
   * (wave.ts `settleScopeAttribution`) and, for a mid-run emission, at
   * the send site from the ratchet so far under the early-emit guard.
   * So a DERIVATION with a demanded identity is stamped
   * `attributionFromScope` and NO eager acting: a user-scoped instance
   * value belongs to all of the user's sessions and carries the user
   * only; a space node demanded by anyone carries none. HANDLER runs are
   * unchanged (the event's server-stamped `firedAt` is their explicit
   * actor — LD1; the in-process LT6 shape inherits the origin's pair).
   * Never DERIVED for `bookkeeping`: the loop's own writes are
   * service-identity writes that carry addressing and NO acting
   * principal (protocol.md §1's "The SpaceServer's own writes") — with
   * ONE explicit exception: a bookkeeping run carrying `info.delegated`
   * (OW31 seat S-A — the compile-cache / program materialization
   * writeback into a piece's own space) is stamped with the TRIGGERING
   * run's carriage verbatim, so the crossing rides §2b's delegated
   * admission instead of being refused carriage-less. */
  #stampRun(tx: IExtendedStorageTransaction, info: ServerRunInfo): void {
    if (info.directCommit === true) {
      // The basis every document the transaction writes is held to, taken
      // here, ahead of the run's first read, the way a wave takes its
      // basis when it opens; a document it reads is held to the seq the
      // read saw as well.
      if (info.kind !== "bookkeeping") {
        throw new Error(
          `run ${info.actionId} asked for a direct commit as a ` +
            `${info.kind} run; only a bookkeeping run commits outside the ` +
            "wave (serving-loop.md §3d)",
        );
      }
      this.#directCommits.set(tx, {
        basisSeq: Engine.serverSeq(this.#options.engine),
        actionId: info.actionId,
      });
      // An unchanged direct commit still owes the same snapshot check as
      // one carrying writes. The commit boundary adds document-root guards
      // and validates their durable origins before returning its verdict.
      tx.tx.validateReactiveReads = true;
    }
    const principal = info.scopeKeyIdentity?.principal;
    const attributionFromScope = info.kind === "derivation" &&
      info.acting === undefined && principal !== undefined;
    const sessionId = info.scopeKeyIdentity?.sessionId;
    const sessionReadCeiling =
      info.kind !== "bookkeeping" && sessionId !== undefined
        ? this.#options.server.sessionReadCeiling(
          this.#options.space,
          sessionId,
        )
        : undefined;
    // The S-A carriage (OW31; protocol.md §2b): a bookkeeping run
    // sanctioned to cross — the compile-cache / program materialization
    // writeback into the piece's own space — carries the TRIGGERING
    // run's delegated carriage verbatim. Everything below that reads
    // `info.acting`/mints a capabilityRef is bypassed for it: the
    // carriage is the trigger's, never derived here.
    if (info.kind === "bookkeeping" && info.delegated !== undefined) {
      // The carriage's trust snapshot (OW34-family; serving-loop.md §3c):
      // the delegated writeback's CFC labels resolve against the
      // delegated acting principal, matching the memory-plane carriage.
      setCfcTrustSnapshot(
        tx,
        this.#runtime!.trustSnapshotForPrincipal(info.delegated.acting.user),
      );
      stampWaveRunContext(tx, {
        actionId: info.actionId,
        kind: info.kind,
        acting: info.delegated.acting,
        capabilityRef: info.delegated.capabilityRef,
      });
      return;
    }
    const acting = info.kind !== "bookkeeping" && !attributionFromScope &&
        principal !== undefined
      ? {
        user: principal,
        ...(info.scopeKeyIdentity?.sessionId !== undefined
          ? { session: String(info.scopeKeyIdentity.sessionId) }
          : {}),
      }
      : undefined;
    // A run's cell reads are bounded by the session's ceiling when it acts
    // as that session: a handler carrying a session actor, a derivation run
    // as the session's own instance. A shared instance resolved against
    // the session is not bounded by it, since its result carries its
    // inputs' labels to each reader; a runtime whose writes would not carry
    // them reads every run under the ceiling instead.
    const readCeiling = sessionReadCeiling !== undefined &&
        (actsAsSession({
          kind: info.kind,
          acting: info.acting ?? acting,
          actionScopeKey: info.actionScopeKey,
        }) ||
          !derivedWritesCarryLabels({
            flowLabels: this.#runtime!.cfcFlowLabels,
            enforcement: this.#runtime!.cfcEnforcementMode,
          }))
      ? sessionReadCeiling
      : undefined;
    // The run's trust snapshot (OW34-family; serving-loop.md §3c): the
    // acting principal the run carries — a handler's server-stamped
    // `firedAt` actor (LT6-inherited pairs included), else a demanded
    // derivation's demand-supplied principal (eager at stamp: labels mint
    // at prepare, BEFORE the seal settles the memory-plane attribution
    // from the discovered scope, and derivations cannot mint
    // current-principal labels, so the divergence is consequence-free).
    // An actor-less run keeps the ambient service snapshot edit()
    // attached (protocol.md §1's "The SpaceServer's own writes"; RULED
    // 2026-08-21) — set at most once here, before the run's first read,
    // so prepare and the commit-time recheck see one value and the
    // `trust-snapshot-changed` invalidation stays a dead tripwire.
    const trustPrincipal = (info.acting ?? acting)?.user ??
      (info.kind === "derivation" ? principal : undefined);
    if (trustPrincipal !== undefined) {
      setCfcTrustSnapshot(
        tx,
        this.#runtime!.trustSnapshotForPrincipal(trustPrincipal),
      );
    }
    stampWaveRunContext(tx, {
      actionId: info.actionId,
      kind: info.kind,
      ...(info.eventId !== undefined ? { eventId: info.eventId } : {}),
      // C8d's fold key (review 2026-08-11 M2): a same-wave cascade
      // child carries its emitter's eventId; the wave's requeue
      // closure folds the child into the requeued parent's rollback.
      ...(info.parentEventId !== undefined
        ? { parentEventId: info.parentEventId }
        : {}),
      ...(info.scopeKeyIdentity !== undefined
        ? { scopeKeyIdentity: info.scopeKeyIdentity }
        : {}),
      // The read ceiling of the session the run's scoped addresses resolve
      // to, read from the memory server's session record — the seam a
      // declared ceiling (the client's signed `session.open` descriptor)
      // and a server-assigned one both reach the run through — and the
      // ceiling its cell reads are bounded by, which is that one when the
      // run acts as the session (serving-loop.md §3c). Both are stamped with
      // the identity, before the run's first read, so the sqlite builtin's
      // request hash and its flush read one value. Never for bookkeeping:
      // the loop's own writes act as no session.
      ...(sessionReadCeiling !== undefined ? { sessionReadCeiling } : {}),
      ...(readCeiling !== undefined ? { readCeiling } : {}),
      ...(info.actionScopeKey !== undefined
        ? { actionScopeKey: info.actionScopeKey }
        : {}),
      // Precedence: an EXPLICIT acting carriage (Phase 3's dispatch
      // reads it off the event's server-stamped `firedAt`) is the
      // event's own durable actor and wins; a HANDLER inheriting a
      // demanded pair (the in-process LT6 shape) carries it; a
      // DERIVATION's acting is settled from its discovered scope.
      ...(info.acting !== undefined
        ? { acting: info.acting }
        : acting !== undefined
        ? { acting }
        : {}),
      ...(attributionFromScope ? { attributionFromScope: true } : {}),
      // Phase 5 (protocol.md §2b's sanctioned crossing): a served run
      // acting AS a principal carries the delegated GRANT alongside its
      // actor, so its provisioning writes (a handler's `.inSpace`
      // creation, a demanded wish's home-space bootstrap) are
      // admissible at the wave's accept gate and at the target's
      // delegated admission. Structural presence, following the FP1
      // outbox precedent (`stream-append:<sidecarId>`): grant
      // RESOLUTION against per-doc grants is the OW13 owed hardening —
      // no per-doc grant store exists yet. Never for bookkeeping (the
      // loop's own writes carry no acting principal, protocol.md §1),
      // and never without an actor (a carriage-less foreign write
      // refuses at accumulation, by design).
      // A derivation attributed from its scope mints its
      // `demanded-run:<user>` carriage at the seal alongside its acting
      // (settleScopeAttribution) — none while unnarrowed.
      ...(info.kind !== "bookkeeping" &&
          (info.acting !== undefined || acting !== undefined)
        ? {
          capabilityRef: info.kind === "event-handler"
            ? `event-consequence:${info.eventId ?? "unidentified"}`
            : `demanded-run:${(info.acting ?? acting)!.user}`,
        }
        : {}),
      ...(info.streamEntry !== undefined
        ? { streamEntry: info.streamEntry }
        : {}),
      // The LT1 in-process copy marker (stage C build W3, (α3)): the
      // wave's requeue closure refuses the copy as an orphan when no
      // surviving contribution appends its entry.
      ...(info.lt1 !== undefined ? { lt1: true as const } : {}),
    });
    if (info.lt1 !== undefined) {
      // The LT1 in-process copy's appending wave (stage C build W3,
      // (α)): resolved HERE, at dispatch, from the emitter's sealed tx —
      // see #lt1AppendingWave. Unknown (the emitter never sealed, or
      // sealed nothing) records `null`: the copy's own seal is then
      // refused, and the durable entry — if it ever lands — is the
      // drain's to deliver.
      this.#lt1AppendingWave.set(
        tx,
        this.#waveByTx.get(info.lt1.emitterTx) ?? null,
      );
    }
    if (info.streamEntry !== undefined) {
      // Phase 3 (events.md §4): the entry's `consequenced` mark rides
      // the handler's OWN transaction — sealed with its consequences,
      // rolled back with them (a thrown handler aborts the tx; a
      // requeued contribution withdraws whole), so the mark can never
      // outlive or precede the consequences it stands for. Written
      // BEFORE the handler runs; order within one tx is immaterial.
      // The per-stream `eventWatermark` is NOT written here: the
      // engine recomputes it from the contiguous consequenced frontier
      // inside the wave commit's own transaction (applyCommitTransaction
      // — a requeued entry holds it back, matching the model).
      try {
        // The mark, and the cleared deferral beside it, are the event's
        // processed claim, which takes nothing of what the handler reads.
        writeProcessedClaim(this.#runtime!, tx, this.space, info.streamEntry, {
          clearDeferral: info.eventId !== undefined &&
            (this.#deliveryCheckpoints.has(info.eventId) ||
              this.#pendingDeliveryCheckpointWrites.has(info.eventId)),
        });
      } catch (error) {
        // The mark IS the exactly-once record (events.md §4: no window
        // where an event is both consumed and replayable). Letting the
        // handler's consequences commit UNMARKED would re-run them on
        // the next drain — double consequences. Abort the tx instead:
        // the dispatch's error arm seals the error consequence (the
        // notice tx re-attempts the mark), and if that fails too the
        // entry simply stays pending — re-drained, never doubled.
        logger.warn("event-mark-failed", () => [
          `consequenced mark for ${info.eventId} failed at stamp time; ` +
          "aborting the handler tx (unmarked consequences would " +
          "re-run — events.md §4)",
          error,
        ]);
        tx.abort(
          error instanceof Error ? error : new Error(String(error)),
        );
      }
    }
  }

  /** The per-(action × instance) run supply's resolver (stage P2-F,
   * reshaped by fan-out stage B), installed beside the stamper: the
   * DEMANDERS of an action's DEMAND ROOTS — its piece root plus the
   * ancestor piece roots that instantiated it (Phase 7;
   * `SchedulerObservationIdentity.demandRootIds`: a nested pattern node
   * or result-as-pattern child is demanded through the OUTER piece a
   * client watches, and pre-Phase-7 its scoped derivations fell to the
   * service identity's instances) — from the demand registry: entries
   * whose demand key names one of the roots directly plus entries whose
   * structure load RESOLVED to one (`#pieceRootByDemandKey`), every
   * (principal, session) pair deduped. Space-scoped demand rows carry
   * their demanders too (stage B): the scheduler derives the instance
   * set from these pairs and the node's own known-scope ratchet — a
   * space node runs once (as a demander, never as the service), a
   * narrowed one per demanding principal or session. Only when NO
   * principal demands the roots does the run keep the wave-level
   * fallback (design §B5). Additionally, the current event's actor is a
   * TRANSIENT demander of the piece its event targets (RULED
   * 2026-08-16, design §B5): preflight recomputes a dirty scoped input
   * for the actor's OWN instance even if the actor watches nothing. */
  #demandersFor(pieceRootIds: readonly string[]): ScopeKeyIdentity[] {
    // The event actor as a TRANSIENT demander (RULED 2026-08-16, design
    // §B5 / §I.5): while a served event is queued for dispatch, its
    // `firedAt` pair counts as a demander of the event's TARGET piece,
    // so the dispatch's preflight recompute of a dirty scoped input
    // materializes the ACTOR's own instance even if the actor watches
    // nothing (the actor is entitled to it — the append was admitted
    // under their authority; never another principal's — no
    // reverse-FP2). The scheduler owns the queue and reports the pairs.
    return demandersOfRoots(
      pieceRootIds,
      [this.#keysByRootId, this.#keysByResolvedRoot],
      this.#demandersByKey,
      this.#runtime?.scheduler.transientEventDemandersFor(pieceRootIds) ?? [],
      this.#recordedDemandersByRoot,
    );
  }

  /**
   * The run supply's test of which demanders of `pieceRootIds` count for the
   * per-session instances of a node that writes the documents `writtenIds`
   * (scopes.md §2, RULED 2026-11-30): a pair whose session demands a
   * document at that session's own scope (`#sessionDemandCounts`), a pair
   * that demands an instance of a document the node writes, which is
   * demand for the pair's own instance of the node's value, and the actor of
   * a served event queued for one of the roots, whose handler may read the
   * actor's own per-session instance (`#demandersFor` says why the actor
   * demands at all).
   */
  #sessionDemandTestFor(
    pieceRootIds: readonly string[],
    writtenIds: ReadonlySet<string>,
  ): (identity: ScopeKeyIdentity) => boolean {
    const actors = this.#runtime?.scheduler.transientEventDemandersFor(
      pieceRootIds,
    ) ?? [];
    const actorKeys = new Set(actors.map(demanderPairKey));
    return (identity) => {
      const pairKey = demanderPairKey(identity);
      if (this.#sessionDemandCounts.has(pairKey) || actorKeys.has(pairKey)) {
        return true;
      }
      for (const id of writtenIds) {
        for (const key of this.#keysByRootId.get(id) ?? []) {
          if (this.#demandersByKey.get(key)?.has(pairKey)) return true;
        }
      }
      return false;
    };
  }

  /**
   * Whether the session of the pair `pairKey` demands a document at its own
   * scope.
   */
  #reachesSession(pairKey: string): boolean {
    return this.#sessionDemandCounts.has(pairKey);
  }

  /**
   * Helper for `#loadDemandedStructure()`, which brings `#sessionDemandCounts`
   * up to the demand mirror's rows for the keys in `changed`, and returns the
   * pairs, with their identities, whose session's demand reaches its own
   * scope now and did not before.
   */
  #reconcileSessionDemand(
    changed: ReadonlySet<string>,
  ): Map<string, ScopeKeyIdentity> {
    const arrived = new Map<string, ScopeKeyIdentity>();
    for (const key of changed) {
      if (!key.startsWith("session:")) continue;
      const now = new Map<string, ScopeKeyIdentity>();
      for (const row of this.#demandMirror.rowsFor(key)?.values() ?? []) {
        const principal = row.identity?.principal;
        const sessionId = row.identity?.sessionId;
        if (principal === undefined || sessionId === undefined) continue;
        const identity = { principal, sessionId: sessionId as never };
        if (isOwnSessionKey(key, identity)) {
          now.set(demanderPairKey(identity), identity);
        }
      }
      const held = this.#sessionDemandByKey.get(key) ?? new Set<string>();
      for (const pairKey of held) {
        if (now.has(pairKey)) continue;
        const count = this.#sessionDemandCounts.get(pairKey)! - 1;
        if (count > 0) {
          this.#sessionDemandCounts.set(pairKey, count);
        } else {
          this.#sessionDemandCounts.delete(pairKey);
        }
      }
      for (const [pairKey, identity] of now) {
        if (held.has(pairKey)) continue;
        const count = (this.#sessionDemandCounts.get(pairKey) ?? 0) + 1;
        this.#sessionDemandCounts.set(pairKey, count);
        if (count === 1) arrived.set(pairKey, identity);
      }
      if (now.size > 0) {
        this.#sessionDemandByKey.set(key, new Set(now.keys()));
      } else {
        this.#sessionDemandByKey.delete(key);
      }
    }
    for (const pairKey of arrived.keys()) {
      if (!this.#sessionDemandCounts.has(pairKey)) arrived.delete(pairKey);
    }
    return arrived;
  }

  /** Records an own derived commit for the bounded quiescence advance. */
  #recordOwnDerivedCommit(seq: number, hasContent: boolean): void {
    this.#ownDerivedSeqs.add(seq);
    if (this.#ownDerivedSeqs.size > SpaceServer.#MAX_OWN_DERIVED_SEQS) {
      // Evicting the oldest entry opens a hole; the advance stops below it.
      const oldest = this.#ownDerivedSeqs.values().next();
      if (!oldest.done) this.#ownDerivedSeqs.delete(oldest.value);
    }
    if (hasContent) {
      this.#ownContentGeneration += 1;
      this.#settleAdvanceOwed = true;
    }
  }

  /**
   * The effect-COMPLETION commit (stage G, serving-loop.md §4's miss
   * rule): a served effect's writeback — result + `requestHash`, the
   * claim/pending markers, error-shaped results — commits as ONE
   * derived-class commit of its own. It never passes §3d's sealing (no
   * wave, no basis rows, no run stamp — the run is long over when the
   * response arrives); its identity annotations are sourced from the
   * OUTBOX CARRIAGE captured at the original run's seal (necessarily
   * stamped, so completion commits inherit stamped provenance
   * transitively — the 2026-08-05 clarification), falling back to the
   * wave-level identity where no entry is live (Phase 1's cardinality-1
   * posture, where the two are the same identity). The commit carries
   * `derivedThrough = W` (protocol.md §4: every derived commit carries
   * it; a completion advances nothing) and empty `consequenceOf`.
   * Result-cell dirtiness is injected IN-PROCESS by the sealNative
   * overlay promotion + the executor-commit report below; the
   * subscription's copy is an ordinary self-echo the loop skips.
   *
   * FP6's label carriage rides STRUCTURALLY: the writeback transaction
   * re-reads the request inputs (the hash guard), so the CFC ladder
   * derives the completion write's labels from the request basis
   * through the same per-transaction machinery as the OFF arm.
   *
   * A completion transaction that itself enqueues a post-commit effect
   * would flush INLINE at this seal (deferSealedEffects keys off the
   * wave a tx sealed into, and completions seal into none): no such
   * producer exists — the builtins' completions only write — and one
   * appearing should route through the outbox deliberately, not by
   * accident of this note going stale.
   */
  async #commitEffectCompletion(
    tx: IExtendedStorageTransaction,
    effectKey: string,
  ): Promise<Result<Unit, CommitError>> {
    const runtime = this.#runtime;
    const sink = this.#sink;
    const refuse = (message: string): Result<Unit, CommitError> => ({
      error: {
        name: "StorageTransactionAborted",
        message,
        reason: new Error("effect-completion-refused"),
      },
    });
    if (!this.#active || runtime === undefined || sink === undefined) {
      return refuse(
        "effect completion arrived while the space is parked; the " +
          "effect re-misses from its memo key on re-activation " +
          "(serving-loop.md §4, §6)",
      );
    }
    const inner = tx.tx;
    if (inner.sealInto === undefined) {
      return refuse("storage transaction does not support sealing");
    }
    const carriage = this.#outbox?.carriageFor(effectKey);
    const identity = carriage?.scopeKeyIdentity ?? runtime.scopeKeyIdentity;
    const sealedSpaces: Array<{
      space: MemorySpace;
      sealed: SealedNativeCommit;
      resolveVerdict: (verdict: SealedCommitVerdict) => void;
    }> = [];
    const collector: ITransactionSealSink = {
      sealSpaceCommit: (
        space: MemorySpace,
        native: NativeStorageCommit,
        source: IStorageTransaction,
      ): Promise<Result<Unit, CommitError>> => {
        const replica = runtime.storageManager.open(space).replica;
        if (replica.sealNative === undefined) {
          return Promise.resolve({
            error: {
              name: "StorageTransactionAborted",
              message: `space replica for ${space} does not support sealing`,
              reason: new Error("seal-unsupported"),
            },
          });
        }
        const { promise, resolve } = Promise.withResolvers<
          SealedCommitVerdict
        >();
        // The completion's local pending layer and engine rows use the same
        // carriage identity. Guard reads happen before this seal, so a builtin
        // must also attach its captured identity to the writeback transaction
        // before reading. The shared fetch builtins and SQLite do that at their
        // completion sites;
        // verification-coverage.md OW28-instance-family records the remaining
        // callers whose guard reads still use the serving identity.
        const sealed = replica.sealNative(
          native,
          source,
          promise,
          carriage?.scopeKeyIdentity !== undefined
            ? { identity: carriage.scopeKeyIdentity }
            : undefined,
        );
        sealedSpaces.push({ space, sealed, resolveVerdict: resolve });
        return Promise.resolve({ ok: {} });
      },
    };
    const result = await inner.sealInto(collector);
    const withdrawAll = (message: string) => {
      for (const space of sealedSpaces) {
        space.resolveVerdict({ withdrawn: { message } });
      }
    };
    if (result.error) {
      withdrawAll(`effect completion seal failed: ${result.error.message}`);
      return result;
    }
    if (sealedSpaces.length === 0) {
      // Nothing to commit (all-no-op writeback) — done.
      return { ok: {} };
    }
    if (
      sealedSpaces.length > 1 ||
      sealedSpaces[0].space !== this.#options.space
    ) {
      withdrawAll(
        "effect completion may write only the serving space " +
          "(serving-loop.md §4; cross-space consequences leave only " +
          "as outbox appends — protocol.md §2b)",
      );
      return refuse(
        "effect completion wrote a foreign space; refused " +
          "(serving-loop.md §4)",
      );
    }
    const sealed = sealedSpaces[0];
    const operations = [...sealed.sealed.commit.operations];
    const annotations: WaveWriteAnnotation[] = [];
    for (const [opIndex, operation] of operations.entries()) {
      if (operation.op === "sqlite") {
        withdrawAll("effect completion carries folded sqlite ops; refused");
        return refuse(
          "effect completion transactions must not fold sqlite ops " +
            "(sqlite writes ride scheduler runs' wave batches)",
        );
      }
      const scoped = operation.scope !== undefined &&
        operation.scope !== "space";
      if (scoped || carriage?.acting !== undefined) {
        annotations.push({
          op: opIndex,
          ...(scoped
            ? { scopeKey: resolveScopeKey(operation.scope, identity) }
            : {}),
          ...(carriage?.acting !== undefined
            ? {
              actingUser: carriage.acting.user,
              ...(carriage.acting.session !== undefined
                ? { actingSession: carriage.acting.session }
                : {}),
            }
            : {}),
        });
      }
    }
    const outcome = await sink.commitWave({
      space: this.#options.space,
      home: true,
      // The completion's CAS basis is NOW: it writes only its own
      // result/claim docs, and a concurrent intrusion on them surfaces
      // as a conflict the writeback's retry loop re-decides against
      // fresh state (the hash guard re-reads inputs each attempt).
      basisSeq: Engine.serverSeq(this.#options.engine),
      rebasedHeads: [],
      operations,
      preconditions: [...sealed.sealed.commit.preconditions ?? []],
      annotations,
      consequenceOf: [],
      basisInstances: [],
      holder: this.#holder,
      derivedThrough: this.#watermark,
    });
    if (outcome.error) {
      withdrawAll(
        `effect completion commit rejected: ${outcome.error.message}`,
      );
      return refuse(
        `effect completion commit rejected: ${outcome.error.message}`,
      );
    }
    this.#recordOwnDerivedCommit(outcome.ok.seq, operations.length > 0);
    sealed.resolveVerdict({ committed: { seq: outcome.ok.seq } });
    // The B-1 read-consistency gate (serving-loop.md §4): hold the
    // effect's in-flight entry until THIS completion commit's writes
    // are READABLE by the serving runtime. The verdict above resolves
    // inline, but under parked accepts (CT-1927) the replica applies
    // the promotion only when a frame's catch-up marker covers it — a
    // window where a fresh transaction's reads can miss the
    // completion. Retiring the key inside that window let a stale
    // re-run's re-admit re-claim and egress a second time (the
    // captured double-fire); deferring retirement makes the re-admit
    // dedupe instead. Sequenced after `settled` — the park-or-confirm
    // decision runs inside the sealed commit's settlement.
    const replica = runtime.storageManager.open(this.#options.space).replica;
    if (replica.whenApplied !== undefined) {
      const localSeq = sealed.sealed.localSeq;
      this.#outbox?.deferRetirement(
        effectKey,
        // A locally-rejected settle (a route replacement racing the
        // verdict) still consults whenApplied on this replica —
        // benign: a replaced replica re-pulls durable state.
        sealed.sealed.settled
          .catch(() => undefined)
          .then(() => replica.whenApplied!(localSeq)),
      );
    }
    bumpDerivedCommits(this.#options.stats, String(this.#options.space));
    // In-process dirtiness + push (the §4 injection): report like a
    // wave commit — subscribers get the derived rows, the feed carries
    // the record, and the loop skips its own echo by class + holder.
    const records = Engine.selectCommitsSince(this.#options.engine, {
      fromSeq: outcome.ok.seq - 1,
      limit: 1,
    });
    const record = records.find((entry) => entry.seq === outcome.ok.seq);
    // A sink that reports its commits itself has reported this one.
    if (record !== undefined && sink.reportsCommits !== true) {
      this.#options.server.noteExecutorCommit({
        space: this.#options.space,
        seq: record.seq,
        class: "derived",
        holder: this.#holder,
        sessionId: record.sessionId,
        writes: record.writes as AdmittedCommitNotice["writes"],
      });
    }
    return { ok: {} };
  }

  /**
   * Commit a transaction stamped `directCommit` to the store on its own
   * (docs/features/server-pattern-lifecycle.md): the serving loop's own
   * derived-class commit under the space's lease, made outside the wave,
   * so the transaction's `commit().verdict` reports the store's outcome and
   * nothing the wave later decides can withdraw it.
   *
   * The store validates the transaction's own read set as it does a client
   * commit's — every read against this replica's records, a document that
   * moved at a read path since refusing the whole transaction — and holds
   * every document the transaction writes to the store seq the transaction
   * was stamped at. A commit the store took but this replica has not yet
   * applied is therefore a conflict, not a blind overwrite. A transaction
   * that read state sealed into the open wave is refused: the wave can
   * still withdraw that state, and a commit made durable over it could not
   * be withdrawn with it. A caller stages such state in an earlier cycle.
   * The replica takes the writes only once the store has accepted them, so
   * no run reads them as pending state that a refusal could roll back.
   */
  async #commitDirect(
    tx: IExtendedStorageTransaction,
    direct: { basisSeq: number; actionId: string },
  ): Promise<Result<Unit, CommitError>> {
    const runtime = this.#runtime;
    const sink = this.#sink;
    const refuse = (message: string): Result<Unit, CommitError> => ({
      error: {
        name: "StorageTransactionAborted",
        message,
        reason: new Error("direct-commit-refused"),
      },
    });
    if (!this.#active || runtime === undefined || sink === undefined) {
      return refuse(
        `direct commit of ${direct.actionId} arrived while the space is ` +
          "parked",
      );
    }
    const inner = tx.tx;
    if (inner.sealInto === undefined) {
      return refuse("storage transaction does not support sealing");
    }
    const replica = runtime.storageManager.open(this.#options.space).replica;
    if (
      replica.sealNative === undefined || replica.storeCommitOf === undefined
    ) {
      return refuse(
        `space replica for ${this.#options.space} does not support sealing`,
      );
    }
    const verb = this.#lifecycleVerbHolding(tx);
    this.#recordLifecycleVerbWrites(tx);
    // A transaction that names a principal's instance — a served source
    // change to a requester's piece held at a user or session scope —
    // addresses its scoped documents as that instance; any other addresses
    // them as the serving runtime's own.
    const instance = inner.scopeKeyIdentity;
    const identity = instance ?? runtime.scopeKeyIdentity;
    // Ordinary patches and elisions are sound only over a committed base.
    // Guard every commit dependency or attempted document, including a net-zero
    // write and untouched siblings carried by a whole-document replacement.
    // These verifier reads consume no flow labels. They remain in the
    // scheduling log so an empty seal validates the original snapshot too.
    const emptyNative: NativeStorageCommit = { operations: [] };
    const initialReads =
      replica.storeCommitOf(emptyNative, inner, instance).reads;
    const dependencies = new Set(
      [...initialReads.confirmed, ...initialReads.pending].map((read) =>
        toDirtyKey(read.id, resolveScopeKey(read.scope, identity))
      ),
    );
    const guarded = new Set<string>();
    const targets = [
      ...Array.from(getTransactionReadActivities(inner)).filter((read) =>
        read.space === this.#options.space && dependencies.has(
          toDirtyKey(read.id, resolveScopeKey(read.scope, identity)),
        )
      ),
      ...getTransactionWriteAttempts(inner) ?? [],
      ...(inner.getReactivityLog().attemptedWrites ?? []),
    ];
    for (const target of targets) {
      const scope: CellScope = target.scope ?? "space";
      const root = { ...target, scope, path: [] };
      const key = addressKey(root);
      if (guarded.has(key)) continue;
      guarded.add(key);
      const guard = inner.read(root, {
        trackReadWithoutLoad: true,
        meta: internalVerifierRead,
      });
      if (guard.error !== undefined) {
        return refuse(
          `direct commit could not guard ${key}: ${guard.error.message}`,
        );
      }
    }
    // An empty seal clears its activity without calling the collector.
    // Preserve its read set so even that verdict is checked by the store.
    const emptyStore = replica.storeCommitOf(emptyNative, inner, instance);
    // Every space the transaction wrote is collected before anything
    // commits, so a refusal leaves nothing behind. The store's shape of the
    // serving space's commit is taken during the handoff, while the
    // transaction's read log is still the transaction's to give.
    const handed: Array<{
      space: MemorySpace;
      native: NativeStorageCommit;
      source: IStorageTransaction;
      store:
        | ReturnType<NonNullable<ISpaceReplica["storeCommitOf"]>>
        | undefined;
    }> = [];
    const collector: ITransactionSealSink = {
      sealSpaceCommit: (
        space: MemorySpace,
        native: NativeStorageCommit,
        source: IStorageTransaction,
      ): Promise<Result<Unit, CommitError>> => {
        handed.push({
          space,
          native,
          source,
          store: space === this.#options.space
            ? replica.storeCommitOf!(native, source, instance)
            : undefined,
        });
        return Promise.resolve({ ok: {} });
      },
    };
    const result = await inner.sealInto(collector);
    if (result.error !== undefined) return result;
    if (handed.length === 0) {
      if (
        emptyStore.reads.confirmed.length === 0 &&
        emptyStore.reads.pending.length === 0
      ) return result;
      handed.push({
        space: this.#options.space,
        native: emptyNative,
        source: inner,
        store: emptyStore,
      });
    }
    if (handed.length > 1 || handed[0].store === undefined) {
      return refuse(
        `direct commit of ${direct.actionId} wrote ${
          handed.map((entry) => entry.space).join(", ")
        }; a direct commit may write only the serving space`,
      );
    }
    const { space, native, source, store } = handed[0];
    const { operations, preconditions, reads } = store;
    const annotations: WaveWriteAnnotation[] = [];
    const written: Array<{ id: string; scopeKey: ScopeKey }> = [];
    for (const [opIndex, operation] of operations.entries()) {
      if (operation.op === "sqlite") {
        return refuse(
          `direct commit of ${direct.actionId} folds sqlite ops; those ride ` +
            "scheduler runs' wave batches",
        );
      }
      const scopeKey = resolveScopeKey(operation.scope, identity);
      written.push({ id: operation.id, scopeKey });
      const scoped = operation.scope !== undefined &&
        operation.scope !== "space";
      annotations.push({
        op: opIndex,
        ...(scoped ? { scopeKey } : {}),
        action: direct.actionId,
      });
    }
    if (reads.pending.length > 0) {
      return refuse(
        `direct commit of ${direct.actionId} read state the wave has not ` +
          `committed (${
            reads.pending.map((read) =>
              `${read.id} at ${
                Array.isArray(read.localSeq)
                  ? read.localSeq.join("/")
                  : read.localSeq
              }`
            ).join(", ")
          }); stage that state in an earlier cycle`,
      );
    }
    const confirmedReads: ConfirmedRead[] = [...reads.confirmed];
    const outcome = await sink.commitWave({
      space,
      home: true,
      basisSeq: direct.basisSeq,
      rebasedHeads: [],
      operations,
      preconditions: [...preconditions],
      confirmedReads,
      dependencyScopeIdentity: identity,
      annotations,
      consequenceOf: [],
      basisInstances: [],
      holder: this.#holder,
      derivedThrough: this.#watermark,
    });
    if (outcome.error) {
      return refuse(`direct commit rejected: ${outcome.error.message}`);
    }
    const committedSeq = outcome.ok.seq;
    // Applied here only now, with the store's verdict already in hand,
    // under the read set the store validated.
    const sealed = replica.sealNative(
      native,
      source,
      Promise.resolve({ committed: { seq: committedSeq } }),
      { reads, ...(instance === undefined ? {} : { identity: instance }) },
    );
    const settled = await sealed.settled;
    if (settled.error !== undefined) {
      // The store holds the commit; the replica re-pulls what it rolled
      // back, through the dirtiness fan-out below. Runs reading the
      // rolled-back state meanwhile keep the ordinary conflict on the docs
      // this commit moved.
      logger.warn("direct-commit-local-rollback", () => [
        `space ${space}: direct commit of ${direct.actionId} landed at ` +
        `seq ${committedSeq} but its local apply was rejected`,
        settled.error,
      ]);
    } else {
      // A wave open now takes a contribution sealed from here on, whose
      // reads of these docs saw this commit, as having observed it
      // (wave.ts).
      this.#currentWave?.noteOwnCommit(committedSeq, written);
    }
    verb?.directCommitSeqs.push(committedSeq);
    bumpDerivedCommits(this.#options.stats, String(this.#options.space));
    // The commit entered the store on the engine plane: report it so push
    // fires and the feed carries it, as the wave commit step does for its
    // own.
    const records = Engine.selectCommitsSince(this.#options.engine, {
      fromSeq: committedSeq - 1,
      limit: 1,
    });
    const record = records.find((entry) => entry.seq === committedSeq);
    // A sink that reports its commits itself has reported this one.
    if (record !== undefined && sink.reportsCommits !== true) {
      this.#options.server.noteExecutorCommit({
        space: this.#options.space,
        seq: record.seq,
        class: "derived",
        holder: this.#holder,
        sessionId: record.sessionId,
        writes: record.writes as AdmittedCommitNotice["writes"],
      });
    }
    return result;
  }

  /**
   * Holds store read-through to protocol.md §3's lease-holder delivery rule.
   * Another principal's instance requires a current tenure, so a runtime that
   * outlived its tenure reads none. Space-scoped documents and the service's
   * own instances need no lease.
   */
  #leaseHolderReadThrough(read: StoreReadThrough): StoreReadThrough {
    const own: ScopeKeyIdentity = {
      principal: this.#options.serviceIdentity,
    };
    return (address) => {
      if (
        !scopeKeyApplicableTo(address.scopeKey, own) &&
        this.#lease?.held !== true
      ) return undefined;
      return read(address);
    };
  }

  //
  // the loop (serving-loop.md §3)
  //

  async #loop(runtime: Runtime): Promise<void> {
    try {
      while (this.#active && !this.#parkRequested) {
        // `wavesBudgetExhausted` says a cycle reached the flush deadline
        // and nothing more: every overrunning wave reports that same
        // deadline however far past it the wave ran, so the counter alone
        // cannot separate a loop barely over its budget from one an order
        // of magnitude over. This span carries the distribution the
        // counter censors, and pairs with it rather than replacing it —
        // the count says how often, the p95 says by how much.
        //
        // Recorded on the way out rather than from a `finally`, so a cycle
        // that THREW contributes nothing: that path parks the space, which
        // the counters and the loop-failed log already carry, and its
        // duration is the time to a failure rather than the time to serve
        // a wave. Averaging the two would be worse than missing one.
        const cycleStart = performance.now();
        try {
          await this.#waveCycle(runtime);
          timing.time(cycleStart, "executor", "wave", "cycle");
        } finally {
          // Reported on both paths: the edge says a cycle ENDED, which
          // is what a waiter needs, while the span above deliberately
          // skips a cycle that threw.
          this.#options.onWaveCycle?.();
        }
        if (!this.#active || this.#parkRequested) break;
        if (!this.#hasWork() && !this.#readViewAnswerDue()) {
          // The next input starts a burst, whose first consequence the base
          // deadline bounds, however long the settles before the quiet grew.
          this.#grownFlushDeadlineMs = undefined;
          const idleParkMs = this.#options.policy?.idleParkMs ??
            DEFAULT_IDLE_PARK_MS;
          this.#idleSince ??= Date.now();
          if (
            Date.now() - this.#idleSince >= idleParkMs &&
            !this.#options.server.hasLiveSessionsForSpace(
              this.#options.space,
              // The loop's own loopback session is not client demand.
              { excludePrincipal: this.#options.serviceIdentity },
            ) &&
            this.#runtime?.scheduler.hasArmedGateWake() !== true &&
            // Phase 3: undelivered events keep the space ACTIVE
            // (serving-loop.md §1's criterion) — the direct-engine
            // check is bounded by the sidecar head prefix.
            Engine.selectPendingStreamEventDocs(this.#options.engine)
                .length === 0
          ) {
            // Park per the activation policy (serving-loop.md §1): no
            // live client session, no undelivered events, idle past
            // IDLE_PARK_MS, and no armed gate wake (runtime-mapping N9:
            // a pending gate wake is "not idle").
            void this.park("idle");
            break;
          }
          await this.#waitForInput(idleParkMs);
        } else {
          this.#idleSince = undefined;
        }
      }
    } catch (error) {
      logger.error("loop-failed", "serving loop failed", error);
      // Zombie guard: an ACTIVE space whose loop died would hold its
      // lease forever while serving nothing — no successor can acquire,
      // and no cycle ever runs. Park instead: the lease releases, and
      // the host re-activates a space that still has demand with a
      // fresh runtime (serving-loop.md §1) — the same recovery arm as
      // every other abort (§6 step 2's recompute-on-demand).
      await this.park("loop-failed");
    }
  }

  #hasWork(): boolean {
    return this.#feed.length > 0 || this.#hasWorkBesidesFeed();
  }

  /**
   * `#hasWork()` with the feed read for input alone: the loop's own echoes
   * advance the input head when drained and mark nothing, so a feed holding
   * nothing else is no reason to leave a commit in flight.
   */
  #hasWorkBesidesOwnEchoes(): boolean {
    return this.#feed.some((record) => !this.#isOwnEcho(record)) ||
      this.#hasWorkBesidesFeed();
  }

  /**
   * Whether `record` is this loop's own derived commit coming back through
   * the feed, which the drain skips (serving-loop.md §3).
   */
  #isOwnEcho(record: { class: string; holder?: string }): boolean {
    return record.class === "derived" && record.holder === this.#holder;
  }

  #hasWorkBesidesFeed(): boolean {
    return this.#lifecycleVerbs.length > 0 ||
      (this.#currentWave?.contributionCount ?? 0) > 0 ||
      // Chained-not-yet-applied wave seals (the F4 fix): real work the
      // contribution count cannot see yet.
      this.#pendingWaveSeals > 0 ||
      this.#eventScanOwed ||
      this.#effectsRetirementOwed ||
      // The owed root ensure is work: set at activation (where cycle 1
      // always runs first) AND by the no-owner skip's ACL-arrival
      // re-arm mid-tenure — this line is what keeps an idle wait from
      // parking past the re-armed ensure.
      this.#rootEnsureOwed ||
      // Deferred effect batches of the OPEN wave are work (round-2
      // thread 1): an effect-only tx (an all-no-op claim re-issue —
      // the §6 step 3 recovery shape) seals no contribution, so
      // without this the loop would sleep on a quiet space while the
      // batch starves, and an idle park would drop it.
      this.#currentWavePendingEffectCount() > 0;
  }

  #currentWavePendingEffectCount(): number {
    const wave = this.#currentWave;
    if (wave === undefined) return 0;
    return this.#pendingEffectsByWave.get(wave)?.length ?? 0;
  }

  /**
   * Helper for the cycle boundaries, which drops the open wave when
   * nothing rides it, so that the next seal opens a fresh one at the
   * current serverSeq and lease tenure. A wave's basis is the serverSeq
   * it was opened at, and every seal opens one if none is open — a read
   * probe against the serving runtime, a no-op derivation, an all-no-op
   * claim re-issue — including a seal that lands while the loop's own
   * wave commit is still in flight, whose basis then predates that
   * commit. Carried into the next cycle, such a wave loses every write
   * it comes to hold on a document the intervening commits wrote, at the
   * per-doc CAS of its own commit: a derivation's write as superseded,
   * which nothing re-runs since no input changed, and the loop's own
   * watermark advance whole, since a patch of the same path cannot
   * rebase over the previous advance. Run at the start of a cycle and
   * again ahead of the cycle's bookkeeping write.
   *
   * Empty means nothing would be lost: no contribution, no seal chained
   * but not yet applied (a chained seal has captured the wave and must
   * not be orphaned), no deferred effect batch, and no append staged by
   * a transaction that has not sealed yet (its appends ride its
   * contribution at the seal).
   */
  #discardEmptyWave(): void {
    const wave = this.#currentWave;
    if (wave === undefined) return;
    if (
      wave.contributionCount > 0 || this.#pendingWaveSeals > 0 ||
      wave.hasUnsealedAppends ||
      (this.#pendingEffectsByWave.get(wave)?.length ?? 0) > 0
    ) {
      return;
    }
    this.#currentWave = undefined;
    this.#retireWave(wave);
  }

  /** Wakes the events waiting on the instance `waitKey` names (events.md §5):
   * a commit wrote it, or a writer of its document finished a run or stopped
   * writing it. The entries are dispatched again, and judged afresh. */
  #wakeNotRunWait(waitKey: string): void {
    const woken = this.#notRunWaits.get(waitKey);
    if (woken === undefined) return;
    this.#notRunWaits.delete(waitKey);
    this.#notRunWatchCancels.get(waitKey)?.();
    this.#notRunWatchCancels.delete(waitKey);
    for (const eventId of woken) this.#notRunWaiting.delete(eventId);
    this.#eventScanOwed = true;
    this.#feedArrived?.resolve();
  }

  /** Re-arm the event scan for DEFERRED (transient) drain outcomes —
   * never synchronously (verdict blocker, 2026-08-12): an immediate
   * `#eventScanOwed = true` makes `#hasWork()` spin the next wave at
   * once, consuming the whole deferral budget back-to-back before the
   * creation input can arrive. Instead the scan re-arms on the FIRST
   * of: new input (#drainFeed promotes it), or the real-time backstop
   * tick here (so a permanently unrunnable event still hardens into
   * the events.md §5 DROP and clears the park criterion). */
  #armDeferredRescan(): void {
    // Only a serving tenure arms a backstop. A drain pass runs on through
    // the awaits a park makes — the seal chain, the runtime's disposal —
    // and its deferrals land after the park has cleared this timer, which
    // the park clears once. The entries such a pass leaves pending are
    // scanned by the next activation.
    if (!this.#active) return;
    if (this.#deferredRescanTimer !== undefined) return;
    this.#options.stats.events.deferredRescansArmed += 1;
    this.#deferredRescanTimer = setTimeout(() => {
      this.#deferredRescanTimer = undefined;
      this.#options.stats.events.deferredRescansFired += 1;
      this.#eventScanOwed = true;
      this.#feedArrived?.resolve();
    }, EVENT_DEFERRAL_REARM_MS);
  }

  /**
   * Takes `recovery` as the positive recovery evidence of every
   * `dispatch-load` delivery failure waiting on its failed epoch (events.md
   * §5), which wakes one retry of each: a load that settled a new generation
   * of the document that failed, or a program closure that arrived.
   */
  #observeLoadRecovery(
    recovery: { failedEpoch: string; recoveryEpoch: string },
  ): void {
    const relevantEventIds = [...this.#deliveryCheckpoints]
      .filter(([, checkpoint]) =>
        checkpoint.phase === "dispatch-load" &&
        checkpoint.state === "failed" &&
        checkpoint.recoveryEpoch === recovery.failedEpoch
      )
      .map(([eventId]) => eventId);
    for (
      const [eventId, failedEpoch] of this.#uncommittedDeliveryFailureEpochs
    ) {
      if (failedEpoch === recovery.failedEpoch) {
        relevantEventIds.push(eventId);
      }
    }
    if (relevantEventIds.length === 0) return;
    this.#deliveryLoadRecoveries.set(
      recovery.failedEpoch,
      recovery.recoveryEpoch,
    );
    for (const eventId of relevantEventIds) {
      this.#deliveryCheckpointWriteBlocked.delete(eventId);
      this.#attentionSealWriteBlocked.delete(eventId);
      this.#deliveryWriteBlockedAt.delete(eventId);
    }
    this.#eventScanOwed = true;
    this.#feedArrived?.resolve();
  }

  /**
   * Defers a served event whose piece names a pattern this runtime could not
   * load, when the space's store does not hold the pattern's program closure
   * (events.md §5). The closure is written by whichever runtime created the
   * piece, so the event waits for it: within the grace
   * (PROGRAM_CLOSURE_GRACE_MS) the deferral is settlement, spending no
   * budget, writing no checkpoint and arming no backstop, and past it the
   * absence is a `program-unavailable` delivery failure under the
   * failed-state budget. Either way the commit that writes the closure's entry
   * into the space wakes the event (`#programClosureWaits`), and either way
   * the event holds the later arrivals behind it (§2). Returns `false`, and
   * leaves the deferral to the deferral budget, when the store holds the
   * closure's entry: what failed then is not its absence.
   */
  #deferForProgramClosure(
    runtime: Runtime,
    entry: StreamEventEntry,
    streamEntry: { sidecarId: string; index: number; seq: number },
    patternIdentity: string,
  ): boolean {
    const closureDocId = runtime.getCell(
      this.#options.space,
      sourceDocKey(patternIdentity),
    ).getAsNormalizedFullLink().id;
    if (
      Engine.selectDocHead(this.#options.engine, {
        id: closureDocId,
        scopeKey: "space",
      }) !== 0
    ) {
      return false;
    }
    const eventId = entry.eventId;
    this.#waitForProgramClosure(closureDocId, eventId);
    this.#options.onEventDeferred?.();
    // The barrier's mid-pass half, as the other deferral arms carry it.
    this.#loadParkDeferredInPass = true;
    const checkpoint =
      this.#pendingDeliveryCheckpointWrites.get(eventId)?.checkpoint ??
        this.#deliveryCheckpoints.get(eventId) ??
        entry.deliveryDeferral;
    if (checkpoint === undefined) {
      let grace = this.#programClosureGraces.get(eventId);
      if (grace === undefined) {
        grace = {
          sidecarId: streamEntry.sidecarId,
          seq: streamEntry.seq,
          since: this.#deliveryFailureNow(),
          timer: undefined,
          expired: false,
        };
        this.#programClosureGraces.set(eventId, grace);
        this.#armProgramClosureGraceEnd(eventId, grace);
      }
      if (
        !grace.expired &&
        this.#deliveryFailureNow() - grace.since < this.#programClosureGraceMs()
      ) {
        this.#options.stats.events.programWaitDeferrals += 1;
        this.#drainInFlight.delete(eventId);
        return true;
      }
    }
    this.#endProgramClosureGrace(eventId);
    this.#recordDeliveryFailure(runtime, entry, streamEntry, {
      failureClass: "program-unavailable",
      recoveryEpoch: programClosureEpoch(closureDocId),
      permanentEvidence: false,
    });
    return true;
  }

  /**
   * Has a replayed `program-unavailable` checkpoint wait on its closure
   * again, or wake its retry at once when the closure arrived while no tenure
   * watched for it (events.md §5).
   */
  #rewatchProgramClosure(eventId: string, checkpoint: DeliveryDeferral): void {
    const epoch = checkpoint.recoveryEpoch;
    const prefix = programClosureEpoch("");
    if (
      checkpoint.failureClass !== "program-unavailable" ||
      checkpoint.state !== "failed" || epoch === undefined ||
      !epoch.startsWith(prefix)
    ) {
      return;
    }
    const closureDocId = epoch.slice(prefix.length);
    const head = Engine.selectDocHead(this.#options.engine, {
      id: closureDocId,
      scopeKey: "space",
    });
    if (head === 0) {
      this.#waitForProgramClosure(closureDocId, eventId);
    } else {
      this.#observeLoadRecovery({
        failedEpoch: epoch,
        recoveryEpoch: `${epoch}@${head}`,
      });
    }
  }

  /** Has `eventId` wait on the arrival of `closureDocId` in the space
   * (`#programClosureWaits`). */
  #waitForProgramClosure(closureDocId: string, eventId: string): void {
    let waiting = this.#programClosureWaits.get(closureDocId);
    if (waiting === undefined) {
      waiting = new Set();
      this.#programClosureWaits.set(closureDocId, waiting);
    }
    waiting.add(eventId);
  }

  /** Takes `eventId` out of every program-closure wait, as when a terminal
   * notice covers it. */
  #forgetProgramClosureWait(eventId: string): void {
    for (const [closureDocId, waiting] of this.#programClosureWaits) {
      waiting.delete(eventId);
      if (waiting.size === 0) this.#programClosureWaits.delete(closureDocId);
    }
  }

  #programClosureGraceMs(): number {
    return this.#options.policy?.programClosureGraceMs ??
      PROGRAM_CLOSURE_GRACE_MS;
  }

  /** Arms the timer that ends `grace` (PROGRAM_CLOSURE_GRACE_MS's
   * exception), whose firing re-drains the event to take it past the grace,
   * or forgets the grace of an event that has its consequence by then. A
   * wake belongs to the active tenure, as the delivery-failure wakes do. */
  #armProgramClosureGraceEnd(
    eventId: string,
    grace: ProgramClosureGrace,
  ): void {
    if (!this.#active) return;
    grace.timer = setTimeout(() => {
      grace.timer = undefined;
      grace.expired = true;
      const stored = this.#storedStreamEntry(
        grace.sidecarId,
        eventId,
        grace.seq,
      );
      if (stored === undefined || stored.consequenced === true) {
        this.#programClosureGraces.delete(eventId);
        return;
      }
      this.#eventScanOwed = true;
      this.#feedArrived?.resolve();
    }, this.#programClosureGraceMs());
  }

  #endProgramClosureGrace(eventId: string): void {
    const grace = this.#programClosureGraces.get(eventId);
    if (grace?.timer !== undefined) clearTimeout(grace.timer);
    this.#programClosureGraces.delete(eventId);
  }

  #deliveryFailureNow(): number {
    return this.#options.policy?.deliveryFailureNow?.() ?? Date.now();
  }

  #deliveryFailureBudgetMs(): number {
    return this.#options.policy?.deliveryFailureBudgetMs ??
      MAX_EVENT_DELIVERY_FAILURE_BUDGET;
  }

  #deliveryStatKey(eventId: string): string {
    return `${this.#options.space}\0${eventId}`;
  }

  #setActiveDeliveryCheckpoint(
    eventId: string,
    checkpoint: DeliveryDeferral | undefined,
  ): void {
    if (checkpoint === undefined) this.#deliveryCheckpoints.delete(eventId);
    else this.#deliveryCheckpoints.set(eventId, checkpoint);
    updateDeliveryCheckpointStats(
      this.#options.stats,
      this.#deliveryStatKey(eventId),
      checkpoint === undefined ? undefined : {
        state: checkpoint.state,
        readSpentMs: () =>
          spentDeliveryFailureMs(
            checkpoint,
            this.#deliveryFailureNow(),
            this.#deliveryFailureBudgetMs(),
          ),
      },
    );
  }

  #cancelDeliveryFailureWake(eventId: string): void {
    const timer = this.#deliveryFailureWakeTimers.get(eventId);
    if (timer !== undefined) clearTimeout(timer);
    this.#deliveryFailureWakeTimers.delete(eventId);
  }

  #scheduleDeliveryFailureWake(
    eventId: string,
    checkpoint: DeliveryDeferral,
  ): void {
    // A wake belongs to the active tenure. #parkResources clears every one
    // of these timers in the same synchronous run that clears #active, and
    // the next activation arms afresh from the checkpoints it replays. A
    // drain pass or a delivery callback that resumes during the park's
    // awaits reaches this site with its own checks behind it.
    if (!this.#active) return;
    this.#cancelDeliveryFailureWake(eventId);
    if (checkpoint.state !== "failed") return;
    const remaining = Math.max(
      0,
      this.#deliveryFailureBudgetMs() - spentDeliveryFailureMs(
        checkpoint,
        this.#deliveryFailureNow(),
        this.#deliveryFailureBudgetMs(),
      ),
    );
    // This is the ratified timeout-policy exception: one wake at the
    // cumulative failed-state boundary. It neither cancels storage work nor
    // creates a retry cadence.
    this.#options.stats.events.deliveryFailureWakesArmed += 1;
    const timer = setTimeout(() => {
      this.#deliveryFailureWakeTimers.delete(eventId);
      this.#options.stats.events.deliveryFailureWakesFired += 1;
      this.#eventScanOwed = true;
      this.#feedArrived?.resolve();
    }, remaining);
    this.#deliveryFailureWakeTimers.set(eventId, timer);
  }

  #storedStreamEntry(
    sidecarId: string,
    eventId: string,
    seq: number,
  ): StreamEventEntry | undefined {
    const value = Engine.read(this.#options.engine, {
      id: sidecarId as never,
    })?.value as StreamEventsDocValue | undefined;
    return value?.entries?.find((candidate) =>
      candidate?.eventId === eventId && (candidate.seq ?? 0) === seq
    );
  }

  /**
   * The event ids of the entries of the stream whose sidecar is `sidecarId`
   * that the store holds undelivered, in the order the drain delivers them:
   * by seq, seq-less entries last (events.md §2).
   */
  #undeliveredStreamEventIds(sidecarId: string): string[] {
    const value = Engine.read(this.#options.engine, {
      id: sidecarId as never,
    })?.value;
    return Engine.undeliveredStreamEntries(value).entries
      .toSorted((a, b) => deliveryOrder(a.seq, b.seq))
      .map((entry) => entry.eventId);
  }

  /**
   * Whether the store holds any of the first `count` of `addresses`' entries
   * without its consequence.
   */
  #anyStreamEntryPending(
    addresses: readonly StreamEntryAddress[],
    count: number,
  ): boolean {
    for (let i = 0; i < count; i++) {
      const { sidecarId, eventId, seq } = addresses[i];
      const stored = this.#storedStreamEntry(sidecarId, eventId, seq);
      if (stored !== undefined && stored.consequenced !== true) return true;
    }
    return false;
  }

  #stageDeliveryCheckpoint(
    runtime: Runtime,
    entry: StreamEventEntry,
    streamEntry: { sidecarId: string; index: number; seq: number },
    checkpoint: DeliveryDeferral,
    holdGuard = true,
  ): void {
    this.#pendingDeliveryCheckpointWrites.set(entry.eventId, {
      ...streamEntry,
      checkpoint,
    });
    if (holdGuard) {
      this.#drainInFlight.set(entry.eventId, {
        phase: "marked",
        wave: undefined,
      });
    }
    try {
      const tx = runtime.edit();
      runtime.stampServerRun(tx, {
        actionId: `server-execution/event-delivery-checkpoint:${entry.eventId}`,
        kind: "bookkeeping",
      });
      runtime.getCellFromLink<DeliveryDeferral | undefined>({
        space: this.#options.space,
        id: streamEntry.sidecarId as never,
        scope: "space",
        path: [
          "entries",
          String(streamEntry.index),
          "deliveryDeferral",
        ],
      }).withTx(tx).set(checkpoint);
      const commit = tx.commit().settled;
      const pending = this.#pendingDeliveryCheckpointWrites.get(entry.eventId);
      if (pending?.checkpoint === checkpoint) {
        pending.wave = this.#waveByTx.get(tx);
      }
      const sealed = commit.then((result) => {
        if (result.error === undefined) return;
        this.#recordDeliveryCheckpointWriteFailure(
          entry,
          result.error,
          false,
          checkpoint,
        );
      }, (error) => {
        this.#recordDeliveryCheckpointWriteFailure(entry, error, false);
      });
      this.#eventNoticeWork.add(sealed);
      sealed.finally(() => this.#eventNoticeWork.delete(sealed));
    } catch (error) {
      this.#recordDeliveryCheckpointWriteFailure(entry, error, true);
    }
  }

  #recordDeliveryCheckpointWriteFailure(
    entry: StreamEventEntry,
    error: unknown,
    staging: boolean,
    expected?: DeliveryDeferral,
  ): void {
    const pending = this.#pendingDeliveryCheckpointWrites.get(entry.eventId);
    if (expected !== undefined && pending?.checkpoint !== expected) return;
    this.#pendingDeliveryCheckpointWrites.delete(entry.eventId);
    this.#blockDeliveryCheckpointWrite(entry.eventId);
    this.#drainInFlight.delete(entry.eventId);
    logger.warn("event-delivery-checkpoint-write-failed", () => [
      `delivery checkpoint for ${entry.eventId} ${
        staging ? "could not be staged" : "failed to seal"
      }; the durable entry and arrival barrier remain pending`,
      error,
    ]);
  }

  #blockDeliveryCheckpointWrite(eventId: string): void {
    this.#deliveryCheckpointWriteBlocked.add(eventId);
    this.#deliveryWriteBlockedAt.set(eventId, this.#inputHead);
    this.#options.stats.events.deliveryCheckpointWriteFailures += 1;
  }

  #recordDeliveryFailure(
    runtime: Runtime,
    entry: StreamEventEntry,
    streamEntry: { sidecarId: string; index: number; seq: number },
    failure: {
      failureClass: DeliveryDeferral["failureClass"];
      recoveryEpoch: string;
      permanentEvidence: boolean;
    },
    phase: DeliveryDeferral["phase"] = "dispatch-load",
  ): void {
    if (phase === "dispatch-load") {
      this.#uncommittedDeliveryFailureEpochs.set(
        entry.eventId,
        failure.recoveryEpoch,
      );
    }
    if (phase === "dispatch-load") {
      this.#options.stats.events.loadParkFailures += 1;
      // The failed generation is the baseline. A retry requires a signal
      // explicitly naming this boundary as the one it supersedes.
      this.#deliveryLoadRecoveries.delete(failure.recoveryEpoch);
    }
    const current = this.#pendingDeliveryCheckpointWrites.get(entry.eventId)
      ?.checkpoint ??
      this.#deliveryCheckpoints.get(entry.eventId) ??
      entry.deliveryDeferral;
    const decision = observeDeliveryFailure(current, {
      now: this.#deliveryFailureNow(),
      phase,
      failureClass: failure.failureClass,
      recoveryEpoch: failure.recoveryEpoch,
      permanentEvidence: failure.permanentEvidence,
      budgetMs: this.#deliveryFailureBudgetMs(),
    });
    if (decision.kind === "needs-attention") {
      // Persist the failed boundary before attempting its terminal cover. If
      // the later notice wave rejects, this checkpoint remains authoritative
      // across tenure handoff and can deterministically re-derive the cover.
      this.#stageDeliveryCheckpoint(
        runtime,
        entry,
        streamEntry,
        decision.checkpoint,
      );
      return;
    }
    if (current === undefined) {
      logger.warn("event-delivery-deferred", () => [
        `event ${entry.eventId} delivery deferred in ${phase}: ` +
        failure.failureClass,
      ]);
    } else if (current.failureClass !== decision.checkpoint.failureClass) {
      logger.warn("event-delivery-class-changed", () => [
        `event ${entry.eventId} delivery failure changed from ` +
        `${current.failureClass} to ${decision.checkpoint.failureClass}`,
      ]);
    }
    this.#stageDeliveryCheckpoint(
      runtime,
      entry,
      streamEntry,
      decision.checkpoint,
    );
  }

  #reconcileDeliveryWritesAfterWave(closing: WaveAccumulator): void {
    for (const [eventId, pending] of this.#pendingDeliveryCheckpointWrites) {
      if (pending.wave !== closing) continue;
      const stored = this.#storedStreamEntry(
        pending.sidecarId,
        eventId,
        pending.seq,
      );
      this.#pendingDeliveryCheckpointWrites.delete(eventId);
      if (stored?.consequenced === true) {
        this.#uncommittedDeliveryFailureEpochs.delete(eventId);
        this.#setActiveDeliveryCheckpoint(eventId, undefined);
        this.#cancelDeliveryFailureWake(eventId);
        continue;
      }
      if (sameDeliveryDeferral(stored?.deliveryDeferral, pending.checkpoint)) {
        this.#uncommittedDeliveryFailureEpochs.delete(eventId);
        this.#deliveryCheckpointWriteBlocked.delete(eventId);
        this.#deliveryWriteBlockedAt.delete(eventId);
        this.#setActiveDeliveryCheckpoint(eventId, pending.checkpoint);
        this.#scheduleDeliveryFailureWake(eventId, pending.checkpoint);
        const checkpoint = pending.checkpoint;
        if (
          checkpoint.state === "recovering" ||
          (checkpoint.state === "failed" && checkpoint.failureCount === 1 &&
            (checkpoint.failureClass === "timeout" ||
              checkpoint.failureClass === "unknown" ||
              checkpoint.phase === "commit-preparation"))
        ) {
          this.#eventScanOwed = true;
        }
        if (
          attentionForExpiredDeliveryFailure(
            checkpoint,
            this.#deliveryFailureNow(),
            this.#deliveryFailureBudgetMs(),
          ) !== undefined
        ) {
          this.#eventScanOwed = true;
        }
      } else {
        this.#blockDeliveryCheckpointWrite(eventId);
        logger.warn("event-delivery-checkpoint-write-failed", () => [
          `delivery checkpoint for ${eventId} did not survive the wave; ` +
          "the durable entry and arrival barrier remain pending",
          { stored: stored?.deliveryDeferral, expected: pending.checkpoint },
        ]);
      }
      this.#drainInFlight.delete(eventId);
    }
    for (const [eventId, pending] of this.#pendingAttentionNotices) {
      if (pending.wave !== closing) continue;
      const stored = this.#storedStreamEntry(
        pending.sidecarId,
        eventId,
        pending.seq,
      );
      this.#pendingAttentionNotices.delete(eventId);
      if (
        stored?.status === "needs-attention" &&
        sameDeliveryAttention(stored.attention, pending.attention)
      ) {
        this.#attentionSealWriteBlocked.delete(eventId);
        this.#deliveryWriteBlockedAt.delete(eventId);
        this.#uncommittedDeliveryFailureEpochs.delete(eventId);
        this.#setActiveDeliveryCheckpoint(eventId, undefined);
        this.#cancelDeliveryFailureWake(eventId);
        this.#forgetProgramClosureWait(eventId);
        const stats = this.#options.stats.events.needsAttention;
        stats.total += 1;
        stats.byPhase[pending.attention.phase] += 1;
        logger.warn("event-needs-attention", () => [
          `event ${eventId} needs attention after ` +
          `${pending.attention.accumulatedFailureMs}ms of confirmed ` +
          `${pending.attention.failureClass} failure`,
        ]);
      } else {
        this.#blockAttentionNoticeWrite(eventId);
        logger.warn("event-needs-attention-seal-failed", () => [
          `attention notice for ${eventId} did not survive the wave; the ` +
          "entry and arrival barrier remain pending",
        ]);
      }
      this.#drainInFlight.delete(eventId);
    }
  }

  async #waitForInput(maxMs: number): Promise<void> {
    if (this.#pendingDemandWake) {
      // Consume the demand latch (stage B): a watch set changed since
      // the last demand pass began; run a cycle now so the pass sees the
      // arrival (or departure) instead of sleeping out the idle window.
      this.#pendingDemandWake = false;
      return;
    }
    if (this.#pendingStructureRetryWake) {
      // A structure retry is owed a cycle: one a load left behind when it
      // completed after its cycle's deadline, which the next settle
      // attempts again once it has applied the retry's input, or one that
      // started as its settle ended at the deadline, which the next settle
      // joins.
      this.#pendingStructureRetryWake = false;
      return;
    }
    if (this.#pendingCurrencyWake) {
      this.#pendingCurrencyWake = false;
      return;
    }
    if (this.#pendingShadowFlipWake) {
      // A flip fired while no waiter was installed (r3739416418):
      // consume the latch and run a cycle now — the floor has lifted
      // and the catch-up wave must not wait out the idle window.
      this.#pendingShadowFlipWake = false;
      return;
    }
    // A rest with something stale upstream and nothing under way would
    // hold the watermark until an input that may never come.
    if (this.#releaseStalledUpstream()) return;
    this.#feedArrived = Promise.withResolvers<void>();
    this.#options.onLoopRest?.();
    this.#nextRest.resolve();
    this.#nextRest = Promise.withResolvers<void>();
    const timer = setTimeout(() => this.#feedArrived?.resolve(), maxMs);
    try {
      await this.#feedArrived.promise;
    } finally {
      clearTimeout(timer);
      this.#feedArrived = undefined;
    }
  }

  /** Drain the pending feed records into this cycle's input batch:
   * self-echoes (own derived commits, by class + holder) advance the
   * input head without any marking — their consequences are themselves
   * (serving-loop.md §3). Authored records count toward §7's
   * authoredSeen. Dirtiness itself travels the scheduler's existing
   * path: the loopback session's subscriptions deliver the commits'
   * doc changes, and storage notifications mark the graph dirty — or,
   * under the store read-through posture, each record's writes are
   * re-read into the replica here (`#refreshHeldDocuments()`) and the
   * same notifications follow. */
  #drainFeed(runtime: Runtime): { batchHead: number } {
    for (let index = 0; index < this.#feed.length; index++) {
      const record = this.#feed[index]!;
      if (!this.#refreshHeldDocuments(record, runtime)) {
        // The record's writes have not reached the replica: hold it and
        // everything behind it for the next cycle, and stop the head this
        // cycle covers short of it. Clamped against the record's own seq,
        // not only the coverage head as it stands: a LATE record (below)
        // follows records above it in the feed, and their coverage must
        // not carry W over the one that failed.
        this.#feed = this.#feed.slice(index);
        return {
          batchHead: Math.min(this.#coverageHead, record.seq - 1),
        };
      }
      // LATE records (stage P2-F, the sx2 unskip's flake diagnosis):
      // the feed has two in-process producers — the admission hook's
      // notify (async, after the transact's engine apply) and the
      // loop's own post-commit noteExecutorCommit (sync after the
      // sink's engine apply) — so a wave echo at seq S+1 can enqueue
      // BEFORE an in-flight authored commit's notice at seq S. The
      // old `seq <= inputHead ⇒ skip` guard silently dropped such a
      // record from ACCOUNTING (authoredSeen undercounted; a terminal
      // root's re-arm missed), though never from SERVING — the
      // authored commit's dirtiness rides the session frames, which
      // the settle's input barrier orders by seq regardless of notice
      // order, so W stayed honest. Late records therefore still COUNT
      // and RE-ARM (deduped exactly — each seq is delivered once per
      // producer; the bounded set below absorbs any replay overlap),
      // while the head/coverage math stays in-order only.
      const late = record.seq <= this.#inputHead;
      if (late) {
        if (record.seq <= this.#activationScanHead) continue;
        if (this.#drainedLateWindow.has(record.seq)) continue;
      }
      this.#drainedLateWindow.add(record.seq);
      for (const oldest of this.#drainedLateWindow) {
        if (this.#drainedLateWindow.size <= 1024) break;
        this.#drainedLateWindow.delete(oldest);
      }
      if (!late) this.#inputHead = record.seq;
      // Skipped BEFORE the re-arm check below, deliberately: a
      // SELF-holder derived commit touching a terminal root's observed
      // docs does not re-arm it. Reachable only for a piece created
      // server-side WITHOUT a local start — no such path exists
      // (`runner.run` always starts locally), and FOREIGN derived
      // commits (holder ≠ self) do re-arm. If a start-less server-side
      // creation path ever appears, move this skip below the re-arm.
      if (this.#isOwnEcho(record)) continue;
      // An admitted write can land on a document this runtime never loaded,
      // which its own storage does not report. Indexed collections mirror
      // such documents too, so they hear of every foreign write here.
      runtime.indexedCollections.noteWrites(
        this.#options.space,
        record.writes.map((write) => write.id),
      );
      if (
        this.#deliveryCheckpoints.size > 0 ||
        this.#deliveryCheckpointWriteBlocked.size > 0 ||
        this.#attentionSealWriteBlocked.size > 0
      ) {
        for (const [eventId, blockedAt] of this.#deliveryWriteBlockedAt) {
          if (record.seq <= blockedAt) continue;
          this.#deliveryCheckpointWriteBlocked.delete(eventId);
          this.#attentionSealWriteBlocked.delete(eventId);
          this.#deliveryWriteBlockedAt.delete(eventId);
        }
        for (const [eventId, checkpoint] of this.#deliveryCheckpoints) {
          if (
            checkpoint.failureClass === "timeout" ||
            checkpoint.failureClass === "unknown" ||
            checkpoint.phase === "commit-preparation"
          ) {
            this.#deliveryInputWakes.add(eventId);
          }
        }
        this.#eventScanOwed = true;
      }
      if (!late) this.#coverageHead = record.seq;
      if (record.class === "authored") {
        this.#options.stats.authoredSeen += 1;
        // Phase 4 (protocol.md §5; serving-loop.md §7): an authored
        // commit touching the effects doc is an effect-channel ACK —
        // counted so the amplification metric can exclude acks
        // (testing.md §4's `authoredSeen − effectAcks`), and the
        // next-wave retirement scan is armed.
        if (
          record.writes.some((write) =>
            write.id === SERVER_EXECUTION_EFFECTS_DOC_ID
          )
        ) {
          this.#options.stats.effectAcks += 1;
          this.#effectsRetirementOwed = true;
        }
      }
      // serving-loop.md §3: "if c.class == event-append: enqueue for
      // handler processing". The notice carries ids only; the drain
      // reads the STAMPED entries from the store (the scan below), so
      // the flag is the whole classification state.
      if (record.eventAppends !== undefined && record.eventAppends.length > 0) {
        this.#eventScanOwed = true;
        this.#options.stats.events.appended += record.eventAppends.length;
        this.#options.stats.events.explicitRetries +=
          record.eventAppends.filter(
            (append) => append.retryOf !== undefined,
          ).length;
      }
      // A commit writing a closure entry that events wait on (events.md §5)
      // re-drains them, and is the recovery the delivery failures of those
      // past their grace wait on.
      if (this.#programClosureWaits.size > 0) {
        for (const write of record.writes) {
          if (
            write.scopeKey !== "space" ||
            !this.#programClosureWaits.delete(write.id)
          ) {
            continue;
          }
          this.#eventScanOwed = true;
          this.#observeLoadRecovery({
            failedEpoch: programClosureEpoch(write.id),
            recoveryEpoch: `${programClosureEpoch(write.id)}@${record.seq}`,
          });
        }
      }
      // A commit writing a document an event whose handler did not run waits
      // on re-drains it (events.md §5).
      if (this.#notRunWaits.size > 0) {
        for (const write of record.writes) {
          this.#wakeNotRunWait(toDirtyKey(write.id, write.scopeKey));
        }
      }
      // Deferred events re-try on NEW INPUT (the creation-race arm:
      // the piece's pattern-run commit is exactly such a record) —
      // this is the input signal the deferral budget counts, not a
      // synchronous self-scan.
      if (
        this.#eventDeferrals.size > 0 ||
        this.#deferredRescanTimer !== undefined
      ) {
        this.#eventScanOwed = true;
      }
      // The commit-triggered RE-ARM (stage P2-F, the OW19 design's
      // second half): a commit touching one of a terminal root's
      // observed docs re-arms that root for a retry after frame application.
      // This is what makes the terminal state
      // safe for the creation race: a not-yet-created piece's
      // instantiation commit writes the demanded doc, re-arms it here,
      // and the retry then finds the meta (not-yet vs never).
      if (this.#failedStartRoots.size > 0) {
        for (const write of record.writes) {
          this.#failedStartRoots.delete(write.id);
        }
      }
      if (this.#terminalStructureLoads.size > 0 && record.writes.length > 0) {
        for (const [key, observed] of this.#terminalStructureLoads) {
          if (!record.writes.some((write) => observed.has(write.id))) continue;
          this.#terminalStructureLoads.delete(key);
          // The settle loop applies the re-arming commit's frames before
          // retrying, so a covered watch's stale value cannot terminalize
          // the root again.
          this.#noteRearmed(key, record.seq);
          this.#options.stats.structureLoadRearmed += 1;
          logger.info?.(
            "structure-load-rearmed",
            `terminal demanded root re-armed by commit seq ${record.seq}; ` +
              "retry follows this cycle's settle",
          );
        }
      }
    }
    this.#feed = [];
    return { batchHead: this.#coverageHead };
  }

  /**
   * Helper for `#drainFeed()`, which under the store read-through
   * posture re-reads the documents one admitted commit wrote, for those
   * the serving replica holds, so its scheduler sees the change a session
   * watch would otherwise have delivered. Of the loop's own derived
   * commits only the stream sidecars are re-read. Admission rewrites a
   * sidecar a derived commit touches: it stamps each appended entry's
   * `seq` and `firedAt` and recomputes the stream's `eventWatermark`, so
   * the sidecar the store holds is not the one the replica sealed, and
   * the drain queues an entry only once the replica's view holds it at
   * its stamped seq. Admission also rewrites the effects doc, stamping
   * each intent's `issuedIn` and dropping an appended intent whose nonce
   * the store already holds; the loop reads neither from the replica,
   * since retirement scans the store and an intent is a tail append the
   * store resolves, so that doc is not re-read. Any other document an
   * own commit writes holds what the replica sealed, merged at most with
   * a foreign commit whose own record the feed carries, so re-reading it
   * here would only cost the engine a read.
   * Returns whether the record's writes reached the replica. A read or
   * integration that throws leaves the record to the next cycle, which
   * retries it: the drain must not consume a record whose writes never
   * reached the replica, since the watermark would then cover an input
   * nothing derived over. After `STORE_REFRESH_ATTEMPTS` consecutive
   * failures on one record the error propagates instead, the loop's own
   * catch parks the space `loop-failed`, and the re-activation's fresh
   * runtime reads the engine's head.
   */
  #refreshHeldDocuments(
    record: AdmittedCommitNotice,
    runtime: Runtime,
  ): boolean {
    if (this.#options.policy?.storeReadThrough !== true) return true;
    const writes = record.class === "derived" && record.holder === this.#holder
      ? record.writes.filter((write) =>
        write.id.startsWith(STREAM_ENTRIES_DOC_PREFIX)
      )
      : record.writes;
    try {
      this.#options.stats.storeRefreshes +=
        runtime.storageManager.integrateStoreWrites?.(
          this.#options.space,
          writes,
        ) ?? 0;
    } catch (error) {
      const attempts = this.#storeRefreshFailure?.seq === record.seq
        ? this.#storeRefreshFailure.attempts + 1
        : 1;
      this.#storeRefreshFailure = { seq: record.seq, attempts };
      if (attempts >= STORE_REFRESH_ATTEMPTS) throw error;
      logger.warn("store-refresh-failed", () => [
        `space ${this.#options.space}: refreshing held documents for ` +
        `commit ${record.seq} failed (attempt ${attempts} of ` +
        `${STORE_REFRESH_ATTEMPTS}); the record waits for the next cycle`,
        error,
      ]);
      return false;
    }
    this.#storeRefreshFailure = undefined;
    return true;
  }

  /**
   * Drain undelivered stream events into the scheduler (Phase 3,
   * events-down; serving-loop.md §3's event-append classification, §6
   * step 4's reprocess). The STORE is the drain input — the admission
   * notices only armed the scan — so client-fired, delegated-delivered,
   * and crash-recovered entries all enter through one path
   * (events.md §2's "one path, two producers"). Entries queue per
   * stream in seq order via `facade.queueEvent` (the wake-shaping
   * entry point events.md §2 mandates); the settle loop that follows
   * runs them to quiescence inside this wave.
   *
   * Per-entry arms:
   * - runnable → queued; the dispatch stamps the run with the entry's
   *   acting identity (LD1) and its durable location, and the stamper
   *   writes the `consequenced` mark into the handler's own tx
   *   (events.md §4's same-transaction atomicity);
   * - duplicate of an already-consequenced eventId (an
   *   at-or-below-horizon re-admission — events.md §4's dedupe-horizon
   *   allowance) → SKIPPED, counted `skippedIdempotent`, its entry
   *   marked consequenced so the stream's frontier passes it
   *   (non-wedging — the model's C2-dedupe pin);
   * - handler THREW → the error is the consequence (events.md §5): a
   *   notice tx marks the entry consequenced + `error`;
   * - unrunnable (no handler after piece start — events.md §5's drop
   *   predicate) → the dropped-event notice `{status, reason}` +
   *   consequenced.
   *
   * Returns the number of events queued (the re-arm belt keys on it), or
   * undefined when the serving tenure ends during any of the pass's own
   * waits: a sidecar load, the visibility barrier's publication and
   * response, or the stream document's load.
   */
  async #drainStreamEvents(runtime: Runtime): Promise<number | undefined> {
    if (!this.#eventScanOwed) return 0;
    this.#eventScanOwed = false;
    this.#eventVisibilityFloor = undefined;
    const { engine, space } = this.#options;
    const readThrough = this.#options.policy?.storeReadThrough === true;
    const pendingDocs = Engine.selectPendingStreamEventDocs(engine);
    if (pendingDocs.length === 0) {
      // A scan was owed and this is it: the pass ended, having queued
      // nothing. Reported here as anywhere else, so that a waiter on
      // the pass boundary sees every pass rather than only the ones
      // with work in them.
      this.#options.onEventDrainPass?.(0);
      return 0;
    }
    let queued = 0;
    // The load-park barrier's mid-pass half (see #loadParkDeferredInPass).
    // Cleared here so each pass judges its own deferrals.
    this.#loadParkDeferredInPass = false;
    // Pending entries process ACROSS sidecars in append commit-seq
    // order — events.md §2: per stream, commit-seq order; across streams
    // in one space, arrival order. A deferral (a lagging sidecar view or
    // a failed sidecar sync) is a BARRIER, not a skip: every entry at or
    // behind the deferred entry's arrival position waits with it, so a
    // later arrival's consequence can never land ahead of an earlier
    // one. Seq-less legacy entries sort last; the sidecar-id tie-break
    // keeps one wave's co-committed entries in a stable order.
    const ordered = pendingDocs
      .flatMap((doc) => doc.entries.map((entry) => ({ doc, entry })))
      .sort((a, b) =>
        deliveryOrder(a.entry.seq, b.entry.seq) ||
        a.doc.id.localeCompare(b.doc.id)
      );
    // Sidecars materialize into the SERVING replica on first touch, once
    // per pass: a cold view would materialize ghost entries (the
    // engine's admission guard refuses the resulting wave — the failure
    // mode the sync exists to prevent). The stream's own doc is synced
    // too so the no-handler auto-load's meta chain reads a warm view.
    // The stored log is captured beside the sync — mark indices address
    // positions in it.
    const sidecars = new Map<
      string,
      { stored: StreamEventsDocValue["entries"] } | "sync-failed"
    >();
    let visibilityFlushed = false;
    // The entries this pass has queued or found in flight, in arrival order:
    // what a later entry's deferral is held behind while any is still pending.
    // Only ever appended to, so the prefix ahead of an entry is fixed by its
    // length when the entry is queued.
    const ahead: StreamEntryAddress[] = [];
    for (const { doc, entry } of ordered) {
      let sidecar = sidecars.get(doc.id);
      if (sidecar === undefined) {
        try {
          await runtime.getCellFromLink({
            space,
            id: doc.id as never,
            scope: "space",
            path: [],
          }).sync();
          if (!this.#active || this.#runtime !== runtime) return undefined;
          sidecar = {
            stored: ((Engine.read(engine, { id: doc.id })?.value ??
              {}) as StreamEventsDocValue).entries ?? [],
          };
          this.#preQueueDeferralStreaks.delete(doc.id);
        } catch (error) {
          if (!this.#active || this.#runtime !== runtime) return undefined;
          logger.warn("event-sidecar-sync-failed", () => [
            `sidecar sync for ${doc.id} failed; its events — and every ` +
            "later-arrived event behind them — defer to the next wave",
            error,
          ]);
          sidecar = "sync-failed";
        }
        sidecars.set(doc.id, sidecar);
      }
      if (sidecar === "sync-failed") {
        // Deferral is a BARRIER, not a skip: everything at or behind
        // this entry's arrival position waits with it, or a later
        // arrival's consequence lands ahead of an earlier one.
        this.#eventVisibilityFloor = entry.seq ?? 1;
        this.#notePreQueueDeferral(
          doc.id,
          () => `sidecar ${doc.id} (sync failing)`,
        );
        this.#armDeferredRescan();
        break;
      }
      let stored = sidecar.stored ?? [];
      {
        let index = stored.findIndex((candidate) =>
          candidate?.eventId === entry.eventId &&
          candidate?.seq === entry.seq
        );
        if (index < 0 || stored[index].consequenced === true) {
          this.#notRunWaiting.delete(entry.eventId);
          continue;
        }
        // An entry whose handler did not run, waiting on a document no commit
        // has written since (events.md §5), is a barrier: it is not
        // dispatched, and everything behind it in the space waits with it.
        if (this.#notRunWaiting.has(entry.eventId)) break;
        // The mark every arm below writes (the handler tx's, the
        // skip/error/drop notices') is INDEX-ADDRESSED against the
        // REPLICA view: verify the view holds this entry at this index
        // before any of them (a lagging view defers — never a ghost
        // write). Checked ahead of the SKIP arm too (fan-out stage B):
        // the skip notice used to seal on the STORED index alone, and
        // when its wave's basis was fresh — no rebase re-CAS against
        // the head — a view still missing the entry materialized a
        // ghost `{consequenced: true}` at that index and left the real
        // entry unconsequenced (re-drained, re-skipped, ghost twice).
        {
          const readViewEntry = () =>
            runtime.getCellFromLink<
              { eventId?: string; seq?: number } | undefined
            >({
              space,
              id: doc.id as never,
              scope: "space",
              path: ["entries", String(index)],
            }).get();
          const matches = (value: ReturnType<typeof readViewEntry>) =>
            value?.eventId === entry.eventId && value?.seq === entry.seq;
          let viewEntry = readViewEntry();
          const provider = runtime.storageManager.open(space);
          if (
            !matches(viewEntry) &&
            (readThrough ||
              (!visibilityFlushed && provider.pullToServerHead !== undefined))
          ) {
            visibilityFlushed = true;
            this.#options.stats.events.visibilityBarriers += 1;
            try {
              if (readThrough) {
                // Under the store read-through the replica learns of a
                // commit when the feed's refresh re-reads what it wrote
                // (`#refreshHeldDocuments`), and the serving connection
                // carries no frames for this space, so an ordered response
                // would bring nothing. The store already holds the entry:
                // read the entries document from it. A view still hidden by
                // a pending local write defers below, as it does after a
                // response.
                runtime.storageManager.integrateStoreWrites?.(space, [{
                  id: doc.id,
                  scopeKey: "space",
                }]);
              } else {
                // Admission precedes loopback delivery. Publish this space's
                // queued frames, then use their ordered response boundary to
                // await application. Pending wave writes need not promote
                // here.
                await this.#options.server.flushSessions([space]);
                if (!this.#active || this.#runtime !== runtime) {
                  return undefined;
                }
                await provider.pullToServerHead!();
              }
            } catch (error) {
              // A failed read or response leaves the view as it was, and
              // the entry defers below to the rescan that tries again.
              if (!this.#active || this.#runtime !== runtime) {
                return undefined;
              }
              logger.warn("event-visibility-sync-failed", () => [
                `Could not synchronize event ${entry.eventId}'s replica view`,
                error,
              ]);
            }
            if (!this.#active || this.#runtime !== runtime) return undefined;
            // Compaction or another consequence can change the stored index
            // during the response. Re-find the same immutable entry identity.
            stored = ((Engine.read(engine, { id: doc.id })?.value ??
              {}) as StreamEventsDocValue).entries ?? [];
            sidecar.stored = stored;
            index = stored.findIndex((candidate) =>
              candidate?.eventId === entry.eventId &&
              candidate?.seq === entry.seq
            );
            if (index < 0 || stored[index].consequenced === true) continue;
            viewEntry = readViewEntry();
            if (matches(viewEntry)) {
              this.#options.stats.events.visibilityRecoveries += 1;
            }
          }
          if (!matches(viewEntry)) {
            this.#options.stats.events.visibilityDeferrals += 1;
            logger.warn("event-view-lag", () => [
              `drain deferring ${entry.eventId}: replica view holds ` +
              debugStr`$quote,long${viewEntry} at index ${index}; ` +
              "later-arrived events wait behind it",
            ]);
            // The same barrier as above: the deferred entry's
            // still-catching-up view must not let later arrivals run
            // ahead of it.
            this.#eventVisibilityFloor = entry.seq ?? 1;
            this.#notePreQueueDeferral(
              entry.eventId,
              () => `event ${entry.eventId} (replica view lagging)`,
            );
            this.#armDeferredRescan();
            break;
          }
          this.#preQueueDeferralStreaks.delete(entry.eventId);
        }
        // The catch-up gate (serving-loop.md §3d): an event requeued for a
        // stale read waits for the replica to take the commit that staled
        // it, since a replay against the replica as it stands would read
        // the same state and conflict the same way. The wait is a BARRIER
        // like the view check's: everything behind this entry waits with it.
        const catchUp = this.#requeueCatchUp.get(entry.eventId);
        if (catchUp !== undefined) {
          const provider = runtime.storageManager.open(space);
          const taken = (target: { id: string; scope?: CellScope }): number =>
            provider.replica.confirmedDocumentSeq(
              target.id as URI,
              target.scope,
              catchUp.scopeKeyIdentity,
            );
          const lagging = (): { id: string; seq: number } | undefined =>
            catchUp.docs.find((target) => taken(target) < target.seq);
          if (lagging() !== undefined) {
            // The staling commit is admitted, so its frame is published or
            // queued: publish the space's queued frames and take them, as
            // the view check above does. Under the store read-through the
            // serving connection carries no frames for this space, and the
            // replica learns of a commit by re-reading what it wrote, so the
            // docs the replica holds are read from the store instead, as the
            // view check does for its entry. A doc the replica has taken
            // nothing of arrives by no frame and no re-read — the handler
            // wrote it without reading it, so its read stood at seq 0 — and
            // is loaded instead, as the replay's own read would load it. A
            // gate carrying no identity resolves its scopes against the
            // runtime's, as the wave resolved the reads it gates on.
            try {
              if (readThrough) {
                runtime.storageManager.integrateStoreWrites?.(
                  space,
                  catchUp.docs.map((target) => ({
                    id: target.id,
                    scopeKey: resolveScopeKey(
                      target.scope,
                      catchUp.scopeKeyIdentity ?? runtime.scopeKeyIdentity,
                    ),
                  })),
                );
              } else {
                await this.#options.server.flushSessions([space]);
                if (!this.#active || this.#runtime !== runtime) {
                  return undefined;
                }
                await provider.pullToServerHead?.();
              }
            } catch (error) {
              if (this.#active && this.#runtime === runtime) {
                logger.warn("event-catch-up-sync-failed", () => [
                  `Could not bring event ${entry.eventId}'s replica up to ` +
                  "the commit that staled its read",
                  error,
                ]);
              }
            }
            if (!this.#active || this.#runtime !== runtime) return undefined;
            for (const target of catchUp.docs) {
              if (taken(target) !== 0) continue;
              // A load that fails leaves the doc untaken, and the entry
              // defers below with the gate still armed, as it does behind
              // a sidecar whose sync failed.
              try {
                await runtime.storageManager.syncCell(
                  runtime.getCellFromLink({
                    space,
                    id: target.id as never,
                    scope: (target.scope ?? "space") as never,
                    path: [],
                  }),
                  catchUp.scopeKeyIdentity === undefined
                    ? undefined
                    : { scopeKeyIdentity: catchUp.scopeKeyIdentity },
                );
              } catch (error) {
                if (this.#active && this.#runtime === runtime) {
                  logger.warn("event-catch-up-load-failed", () => [
                    `Could not load ${target.id} for event ` +
                    `${entry.eventId}'s replica to catch up on; the event ` +
                    "waits",
                    error,
                  ]);
                }
              }
              if (!this.#active || this.#runtime !== runtime) return undefined;
            }
          }
          const behind = lagging();
          if (behind !== undefined) {
            this.#eventVisibilityFloor = entry.seq ?? 1;
            this.#notePreQueueDeferral(
              `catch-up\0${entry.eventId}`,
              () =>
                `event ${entry.eventId} (replica behind seq ${behind.seq} ` +
                `on ${behind.id})`,
            );
            this.#armDeferredRescan();
            break;
          }
          this.#requeueCatchUp.delete(entry.eventId);
          this.#preQueueDeferralStreaks.delete(`catch-up\0${entry.eventId}`);
        }
        const streamEntry = {
          sidecarId: doc.id,
          index,
          seq: entry.seq ?? 0,
        };
        const streamEntryAddress: StreamEntryAddress = {
          sidecarId: doc.id,
          eventId: entry.eventId,
          seq: entry.seq ?? 0,
        };
        // Only a NUMERIC-seq consequenced twin skips this entry
        // (round-2 thread T12): a seq-less consequenced entry (the
        // stage-G interim shape, legacy stores only — admission stamps
        // every new append's seq) holds no frontier position and its
        // dedupe RETIRES once consequenced (events.md §4), so a valid
        // re-admission after it is a NEW event whose handler must run
        // — skipping on the seq-less twin silently dropped it.
        const duplicateOfConsequenced = stored.some((candidate) =>
          candidate?.eventId === entry.eventId &&
          candidate.consequenced === true &&
          typeof candidate.seq === "number" &&
          candidate.seq !== entry.seq
        );
        if (duplicateOfConsequenced) {
          // events.md §4/§5: processing skips it; the entry is passed
          // by the frontier rather than wedging the stream.
          this.#options.stats.events.skippedIdempotent += 1;
          this.#sealEventConsequenceNotice(runtime, entry, streamEntry);
          continue;
        }
        const failedEvents = this.#options.failedEvents;
        const failed = failedEvents === undefined || failedEvents.size === 0
          ? undefined
          : failedEvents.get(runEventKey(streamEntryAddress));
        if (failed !== undefined) {
          // events.md §5: the handler's run held the thread of a worker the
          // pool ended, so the error is the event's consequence and the
          // handler does not run for it again. The error completes the event
          // at its arrival position (§2), so while an entry this pass queued
          // or found in flight ahead of it is still pending, it waits with
          // the later arrivals for the pass that entry's committed
          // consequence, or its deferral's rescan, starts. As a terminal
          // notice it holds the later arrivals until its wave commits, whose
          // outcome removes it from `failedEvents` and re-arms the scan for
          // them; a seal or a wave that fails releases the guard, and the
          // next pass seals it again.
          if (this.#anyStreamEntryPending(ahead, ahead.length)) break;
          if (!this.#drainInFlight.has(entry.eventId)) {
            this.#drainInFlight.set(entry.eventId, {
              phase: "marked",
              wave: undefined,
            });
            this.#options.stats.events.failedWithWorker += 1;
            this.#sealEventConsequenceNotice(
              runtime,
              entry,
              streamEntry,
              { kind: "error", message: failed.reason },
            );
          }
          break;
        }
        const pendingCheckpoint = this.#pendingDeliveryCheckpointWrites.get(
          entry.eventId,
        );
        if (pendingCheckpoint !== undefined) {
          // A failure/recovery transition becomes retry authority only after
          // its bookkeeping wave confirms it. This also prevents repeated
          // recovery staging while that wave is still open.
          this.#loadParkDeferredInPass = true;
          break;
        }
        const durableCheckpoint = this.#deliveryCheckpoints.get(
          entry.eventId,
        ) ?? entry.deliveryDeferral;
        // Whether this entry is a head retried after a commit-preparation
        // failure, which is the last entry its pass queues (below), and
        // whether an input wake is what retried it.
        let retriedAfterCommitPreparation = false;
        let retryWokenByInput = false;
        if (
          this.#deliveryCheckpointWriteBlocked.has(entry.eventId) ||
          this.#attentionSealWriteBlocked.has(entry.eventId)
        ) {
          // A failed processing-state write has no lease-local substitute.
          // Wait for a real storage/input wake before deriving it again,
          // including when the FIRST checkpoint never became durable.
          this.#loadParkDeferredInPass = true;
          break;
        }
        if (durableCheckpoint !== undefined) {
          let checkpoint = durableCheckpoint;
          if (
            this.#pendingAttentionNotices.has(entry.eventId) ||
            this.#drainInFlight.get(entry.eventId)?.phase === "marked"
          ) {
            this.#loadParkDeferredInPass = true;
            break;
          }
          let mayRetry = checkpoint.state === "recovering" &&
            !this.#deliveryRecoveryAttempts.has(entry.eventId);
          const recoveryEpoch = checkpoint.recoveryEpoch === undefined
            ? undefined
            : this.#deliveryLoadRecoveries.get(checkpoint.recoveryEpoch);
          if (
            checkpoint.state === "failed" &&
            checkpoint.phase === "dispatch-load" &&
            recoveryEpoch !== undefined
          ) {
            checkpoint = observeDeliveryRecovery(
              checkpoint,
              recoveryEpoch,
              this.#deliveryFailureNow(),
            );
            this.#deliveryLoadRecoveries.delete(
              durableCheckpoint.recoveryEpoch!,
            );
            this.#deliveryRecoveryAttempts.delete(entry.eventId);
            this.#deliveryCleanAttempts.delete(entry.eventId);
            this.#stageDeliveryCheckpoint(
              runtime,
              entry,
              streamEntry,
              checkpoint,
              false,
            );
            logger.warn("event-delivery-recovery-observed", () => [
              `event ${entry.eventId} observed recovery epoch ` +
              `${recoveryEpoch}; one delivery retry is awake`,
            ]);
            this.#loadParkDeferredInPass = true;
            break;
          }
          const attention = attentionForExpiredDeliveryFailure(
            checkpoint,
            this.#deliveryFailureNow(),
            this.#deliveryFailureBudgetMs(),
          );
          if (attention !== undefined) {
            // The notice completes the event at its arrival position (§2),
            // as the error of a failed worker's event does above.
            if (this.#anyStreamEntryPending(ahead, ahead.length)) break;
            if (this.#drainInFlight.has(entry.eventId)) {
              this.#options.stats.events.drainInFlightSkips += 1;
              this.#options.onDrainInFlightSkip?.(entry.eventId);
              this.#loadParkDeferredInPass = true;
              break;
            }
            this.#loadParkDeferredInPass = true;
            this.#drainInFlight.set(entry.eventId, {
              phase: "marked",
              wave: undefined,
            });
            this.#sealEventConsequenceNotice(
              runtime,
              entry,
              streamEntry,
              {
                kind: "needs-attention",
                message: attention.failureClass === "program-unavailable"
                  ? "This event could not be delivered: its program has " +
                    "not reached this space. Retry it once it has."
                  : "This event could not be delivered. Retry it after " +
                    "restoring access.",
                attention,
              },
            );
            break;
          }
          const cleanRetry = checkpoint.state === "failed" &&
            checkpoint.failureCount === 1 &&
            (checkpoint.failureClass === "timeout" ||
              checkpoint.failureClass === "unknown" ||
              checkpoint.phase === "commit-preparation") &&
            !this.#deliveryCleanAttempts.has(entry.eventId);
          const inputRetry = this.#deliveryInputWakes.delete(entry.eventId);
          mayRetry ||= cleanRetry || inputRetry;
          if (!mayRetry) {
            this.#scheduleDeliveryFailureWake(entry.eventId, checkpoint);
            this.#loadParkDeferredInPass = true;
            break;
          }
          if (checkpoint.state === "recovering") {
            this.#deliveryRecoveryAttempts.add(entry.eventId);
          } else if (cleanRetry) {
            this.#deliveryCleanAttempts.add(entry.eventId);
          }
          retriedAfterCommitPreparation =
            checkpoint.phase === "commit-preparation";
          retryWokenByInput = inputRetry;
        }
        // The in-flight guard (stage C tuning; #5969's (β), drain-own
        // copies only): an entry whose earlier drain copy is still
        // queued/held/running in the scheduler is not queued AGAIN — the
        // honest flush deadline (T3) ends cycles before a just-drained
        // event has run, and the post-commit re-arm re-drains the
        // still-pending entry every cut cycle. The copy completes (its
        // commit callback removes the id) or fails/defers (onFailure
        // removes it too), and a still-pending entry then re-drains as
        // before — the requeue and deferral retries are untouched.
        if (this.#drainInFlight.has(entry.eventId)) {
          this.#options.stats.events.drainInFlightSkips += 1;
          this.#options.onDrainInFlightSkip?.(entry.eventId);
          if (retriedAfterCommitPreparation) {
            // An earlier retry of this head is still in flight, so it holds
            // the events behind it as a retry queued here would (below), and
            // the input wake this pass took is owed to the attempt after it.
            if (retryWokenByInput) this.#deliveryInputWakes.add(entry.eventId);
            this.#loadParkDeferredInPass = true;
            break;
          }
          ahead.push(streamEntryAddress);
          continue;
        }
        const link: NormalizedFullLink = {
          space,
          id: entry.stream.id as NormalizedFullLink["id"],
          path: [...entry.stream.path],
          scope: (entry.stream.scope ?? "space") as NormalizedFullLink["scope"],
        };
        try {
          await runtime.getCellFromLink({
            space,
            id: entry.stream.id as never,
            scope: (entry.stream.scope ?? "space") as never,
            path: [],
          }).sync();
        } catch {
          // A cold stream doc defers like a cold piece load below.
        }
        if (!this.#active || this.#runtime !== runtime) return undefined;
        // The load-park barrier's OTHER half, and it sits HERE — past
        // every await in the iteration, immediately before the queue —
        // on purpose. The scheduler-side barrier
        // (failHeadEventLoadPark) can only hold entries already IN the
        // event queue; an entry this pass has not queued YET is out of
        // its reach, and the gap is real because this loop awaits both
        // a new sidecar's `sync()` above and the stream doc's `sync()`
        // just now. A rejection landing in EITHER window sweeps only
        // what was queued at that instant, so a check placed before
        // one of them would let the entry queue anyway and commit
        // ahead of the deferred one (independent review P1). Stopping
        // the pass is the same `break` the sidecar-sync-failure arm
        // makes; the rescan re-drains from arrival position.
        if (this.#loadParkDeferredInPass) {
          this.#armDeferredRescan();
          break;
        }
        try {
          // The renderer-trust RE-MARK (fan-out stage B, OW34 — the
          // sister of the injected-keys re-mint below): an entry the
          // firing runtime attested renderer-trusted (`rendererTrusted:
          // true`, set only from the process-local mark; admission
          // refuses any other value) re-marks its payload in THIS
          // runtime, so the served handler run's UI-contract-gated
          // writes record the trusted-event policy input the CFC ladder
          // requires — under the same in-process trust the client-side
          // gate ran under (the entry was committed under the firing
          // client's own admission). Without it a per-user served
          // handler's write to an owner-protected cell is refused at
          // prepare ("missing trusted-event policy input").
          if (entry.rendererTrusted === true) {
            markRendererTrustedEvent(entry.payload);
          }
          this.#drainInFlight.set(entry.eventId, {
            phase: "queued",
            wave: undefined,
          });
          const eventId = entry.eventId;
          const tenure = runtime;
          const aheadCount = ahead.length;
          runtime.scheduler.queueEvent(
            link,
            entry.payload,
            // No scheduler-side backoff: a transiently-failed seal leaves
            // the entry unconsequenced and durable, and the post-wave
            // re-arm rescans it — the wave IS the retry cadence.
            false,
            // The queued copy's FINAL callback (every terminal path of the
            // dispatch — commit result, drop, deferral, error): releases the
            // guard ONLY while the copy is still `queued`, i.e. nothing of
            // it reached a wave (an aborted run). A `marked` copy is
            // released by the wave outcome. A callback arriving after a
            // park finds nothing: the park cleared the guard, and a parked
            // server never serves again.
            () => {
              if (this.#drainInFlight.get(eventId)?.phase === "queued") {
                this.#drainInFlight.delete(eventId);
              }
            },
            false,
            {
              eventId: entry.eventId,
              // Sanitize BEFORE re-minting (verdict blocker,
              // 2026-08-12): a persisted malformed value (pre-guard or
              // corrupted rows) would throw in the mint's spread on
              // every scan — perpetual drain churn. Malformed degrades
              // to absent; the closed-world gate judges the payload
              // strictly, as with an unminted spoof.
              ...((() => {
                const carried = sanitizeRuntimeInjectedEventKeys(
                  entry.runtimeInjectedEventKeys,
                );
                if (
                  carried === undefined &&
                  entry.runtimeInjectedEventKeys !== undefined
                ) {
                  logger.warn("event-malformed-injected-keys", () => [
                    `entry ${entry.eventId} carries malformed ` +
                    "runtimeInjectedEventKeys; treated as absent",
                  ]);
                }
                return carried === undefined ? {} : {
                  // Re-mint the carried provenance in THIS runtime (the
                  // mint is a process-local trust mark): the entry's keys
                  // were committed under the firing client's own
                  // admission, the same in-process trust the client-side
                  // gate ran under.
                  runtimeInjectedEventKeys: markRuntimeInjectedEventKeys(
                    carried,
                  ),
                };
              })()),
              served: {
                ...(entry.firedAt !== undefined
                  ? {
                    firedAt: {
                      user: entry.firedAt.user,
                      session: entry.firedAt.session,
                    },
                  }
                  : {}),
                streamEntry,
                onFailure: (outcome) => {
                  if (this.#runtime !== tenure) return;
                  if (
                    outcome.kind === "deferred" &&
                    "cause" in outcome &&
                    (outcome.cause === "load-park" ||
                      outcome.cause === "arrival-barrier" ||
                      outcome.cause === "delivery-failure")
                  ) {
                    // The failed head owns the durable checkpoint. A
                    // same-space follower is only arrival-barrier work and
                    // must never inherit the head's failure age or class.
                    this.#options.stats.events.loadParkDeferrals += 1;
                    this.#options.onEventDeferred?.();
                    this.#loadParkDeferredInPass = true;
                    if (
                      outcome.cause === "load-park" ||
                      outcome.cause === "delivery-failure"
                    ) {
                      this.#recordDeliveryFailure(
                        runtime,
                        entry,
                        streamEntry,
                        outcome.failure,
                        outcome.cause === "delivery-failure"
                          ? outcome.phase
                          : "dispatch-load",
                      );
                    } else {
                      this.#drainInFlight.delete(eventId);
                    }
                    return;
                  }
                  if (outcome.kind === "deferred") {
                    if (
                      "cause" in outcome && outcome.cause === "handler-not-run"
                    ) {
                      // Mark/effects atomicity (events.md §4, RULED
                      // 2026-08-27): the dispatched handler's body did
                      // not run and its tx — carrying the pre-stamped
                      // mark — was withdrawn. Loud counter; the entry
                      // takes the same plain-deferral pending path
                      // below (threshold backstop included).
                      this.#options.stats.events.handlerNotRunDeferrals += 1;
                      this.#options.onEventDeferred?.();
                    }
                    // events.md §5: an entry is judged against the state
                    // its earlier arrivals leave, and one of those may be
                    // what creates its piece. While any is still pending,
                    // this deferral is the run racing it and spends none of
                    // the budget; the earliest pending entry always does.
                    const arrivalHeld = this.#anyStreamEntryPending(
                      ahead,
                      aheadCount,
                    );
                    if (arrivalHeld) {
                      this.#options.stats.events.arrivalHeldDeferrals += 1;
                    } else if (
                      "cause" in outcome &&
                      outcome.cause === "pattern-unloadable" &&
                      this.#deferForProgramClosure(
                        runtime,
                        entry,
                        streamEntry,
                        outcome.patternIdentity,
                      )
                    ) {
                      return;
                    }
                    // A start declined for the loop's own follow of the
                    // piece's origin (§3e) is the loop waiting on itself:
                    // it spends no budget, and the follow's completion
                    // owes the re-scan, so no backstop is armed for it.
                    const originPending = "cause" in outcome &&
                      outcome.cause === "origin-pending";
                    if (originPending) {
                      this.#options.stats.events.originPendingDeferrals += 1;
                      this.#options.onEventDeferred?.();
                    }
                    // A handler that did not run because it read a scoped
                    // instance a writer here will still produce waits on
                    // that document (events.md §5): settlement, which spends
                    // no budget and arms no backstop, since a commit writing
                    // the document is what re-drains it. A document in
                    // another space is one this loop sees no commit for, so
                    // that withdrawal spends the budget as any other does.
                    const waitsOn = "cause" in outcome &&
                        outcome.cause === "handler-not-run" &&
                        outcome.waitsOn?.space === this.#options.space
                      ? outcome.waitsOn
                      : undefined;
                    if (waitsOn !== undefined) {
                      // Out of the deferral count altogether: an entry held
                      // there re-drains on every commit, and this one waits
                      // for one commit only. Should it withdraw again with
                      // nothing owed, it spends the budget from the start.
                      this.#options.stats.events.handlerNotRunWaits += 1;
                      this.#eventDeferrals.delete(entry.eventId);
                      const waitKey = toDirtyKey(waitsOn.id, waitsOn.scopeKey);
                      let waiting = this.#notRunWaits.get(waitKey);
                      if (waiting === undefined) {
                        waiting = new Set();
                        this.#notRunWaits.set(waitKey, waiting);
                        // A writer that runs and leaves the instance absent
                        // commits no write to it, so its run wakes the wait
                        // too, as does a writer that stops writing the
                        // document.
                        this.#notRunWatchCancels.set(
                          waitKey,
                          runtime.scheduler.watchProducedDocument(
                            waitsOn,
                            () => this.#wakeNotRunWait(waitKey),
                          ),
                        );
                      }
                      waiting.add(entry.eventId);
                      this.#notRunWaiting.add(entry.eventId);
                      this.#drainInFlight.delete(eventId);
                      this.#loadParkDeferredInPass = true;
                      return;
                    }
                    const deferrals =
                      (this.#eventDeferrals.get(entry.eventId) ?? 0) +
                      (arrivalHeld || originPending ? 0 : 1);
                    this.#eventDeferrals.set(entry.eventId, deferrals);
                    if (deferrals < EVENT_DEFERRAL_DROP_THRESHOLD) {
                      if (
                        "cause" in outcome &&
                        outcome.cause === "handler-not-run"
                      ) {
                        // The withdrawal's arrival-order barrier,
                        // MID-PASS half (events.md §2; review-6459 F1
                        // completed): the scheduler-side sweep can only
                        // hold entries already IN the event queue. A
                        // withdrawal landing while a drain pass awaits
                        // a later sidecar's sync would let that pass
                        // queue the next arrival behind the barrier's
                        // back — the same gap the load-park causes
                        // close through this flag (see the
                        // #drainStreamEvents check past every await).
                        this.#loadParkDeferredInPass = true;
                      }
                      // No consequence: the entry stays pending; the
                      // re-drain waits for input or the backstop tick
                      // (the cold-view creation race — OW19's
                      // conflation caution), NEVER a synchronous spin.
                      // A held entry arms no backstop: what it waits on
                      // is the earlier entry, whose committed consequence
                      // re-arms the scan at its wave outcome while this
                      // one is still pending, and whose own deferral arms
                      // the backstop it shares. The copy left no mark:
                      // release the guard so the rescan can queue it
                      // again.
                      this.#drainInFlight.delete(eventId);
                      if (!arrivalHeld && !originPending) {
                        this.#armDeferredRescan();
                      }
                      return;
                    }
                    // The race window is long past — events.md §5's
                    // terminal drop. The notice un-renders the echo and
                    // un-wedges the stream (and the park criterion).
                    // Its mark is being STAGED for a wave: the copy is
                    // `marked` until the wave outcome (or the notice's
                    // own failure) releases it. A §5 DROP notice is the
                    // user-facing record of a permanently lost action,
                    // so its message names the CAUSE of the final
                    // deferral honestly (review-6459 F2): for
                    // handler-not-run the handler was runnable and
                    // DISPATCHED — the deferrals were withdrawn
                    // dispatches, not load attempts — while the classic
                    // cold-view shape keeps §5's no-runnable-handler
                    // drop predicate wording.
                    this.#eventDeferrals.delete(entry.eventId);
                    this.#drainInFlight.set(eventId, {
                      phase: "marked",
                      wave: undefined,
                    });
                    this.#sealEventConsequenceNotice(
                      runtime,
                      entry,
                      streamEntry,
                      {
                        kind: "dropped",
                        message: ("cause" in outcome &&
                            outcome.cause === "handler-not-run"
                          ? "handler did not run after " +
                            `${deferrals} withdrawn dispatches: `
                          : "no runnable handler after " +
                            `${deferrals} deferred load attempts: `) +
                          outcome.message,
                      },
                    );
                    return;
                  }
                  // The error/drop notice is a mark on its way to a wave.
                  this.#eventDeferrals.delete(entry.eventId);
                  this.#drainInFlight.set(eventId, {
                    phase: "marked",
                    wave: undefined,
                  });
                  this.#sealEventConsequenceNotice(
                    runtime,
                    entry,
                    streamEntry,
                    outcome.kind === "error" && outcome.withheld === true
                      ? { kind: "withheld" }
                      : { kind: outcome.kind, message: outcome.message },
                  );
                },
              },
            },
          );
          queued += 1;
          ahead.push(streamEntryAddress);
          this.#preQueueDeferralStreaks.delete(`queue\0${entry.eventId}`);
          // A retried head runs alone in its pass. Queued beside it, a later
          // arrival is swept behind a head that fails again
          // (`deferLaterSameSpaceServedEvents`) and waits for the backstop
          // rescan; left in the drain, it is queued by the pass the head's
          // outcome arms (events.md §2's arrival order).
          if (retriedAfterCommitPreparation) break;
        } catch (drainError) {
          // Nothing was queued: release the guard (a throw between the
          // add and the queue must not strand the entry until park).
          this.#drainInFlight.delete(entry.eventId);
          logger.warn("drain-debug", () => ["per-entry threw", drainError]);
          // A queue-time throw is a deferral like the arms above, and
          // the same BARRIER applies: letting later arrivals queue in
          // this pass while an earlier arrival re-drains later is the
          // ordering inversion this drain exists to prevent. The streak
          // key carries its own namespace: the view check CLEARS the
          // bare eventId key when it passes — before the queue attempt —
          // so a shared key would oscillate 0→1 forever and the stuck
          // crossing could never fire for exactly this arm. Each arm's
          // streak clears when the key passes ITS OWN check: the queue
          // arm's clears on a successful queue.
          this.#notePreQueueDeferral(
            `queue\0${entry.eventId}`,
            () => `event ${entry.eventId} (queue-time throw)`,
          );
          this.#armDeferredRescan();
          break;
        }
      }
    }
    this.#options.stats.events.processed += queued;
    this.#options.onEventDrainPass?.(queued);
    if (queued > this.#options.stats.events.coalescedPerWaveMax) {
      this.#options.stats.events.coalescedPerWaveMax = queued;
    }
    return queued;
  }

  /**
   * Seal one event's consequence OUTSIDE a handler tx (the skip, error,
   * and drop arms — the handler tx either never ran or aborted): an
   * event-handler-class tx carrying the entry's `consequenced` mark
   * (written by the stamper) plus the arm's notice fields
   * (events.md §5: the error — or the `{status: "dropped", reason}`
   * notice — IS the consequence, and the frontier advances past it).
   * The seal rides the CURRENT wave; the wave close awaits it.
   */
  #sealEventConsequenceNotice(
    runtime: Runtime,
    entry: StreamEventEntry,
    streamEntry: { sidecarId: string; index: number; seq: number },
    outcome?:
      | { kind: "error" | "dropped"; message: string }
      | { kind: "withheld" }
      | {
        kind: "needs-attention";
        message: string;
        attention: DeliveryAttention;
      },
  ): void {
    try {
      const tx = runtime.edit();
      runtime.stampServerRun(tx, {
        actionId: `server-execution/event-consequence:${entry.eventId}`,
        kind: "event-handler",
        eventId: entry.eventId,
        streamEntry,
      });
      if (outcome !== undefined) {
        const base = {
          space: this.#options.space,
          id: streamEntry.sidecarId as never,
          scope: "space" as const,
        };
        if (outcome.kind === "withheld") {
          // The run's join was foreign to this space: the entry records the
          // outcome withheld, as a committed run's does, and nothing of how
          // it ended.
          writeWithheldOutcome(runtime, tx, this.#options.space, streamEntry);
        } else if (outcome.kind === "error") {
          runtime.getCellFromLink<string>({
            ...base,
            path: ["entries", String(streamEntry.index), "error"],
          }).withTx(tx).set(outcome.message);
        } else {
          // The recorded observability gap (verification-coverage.md's
          // OW45 residue record), closed with the load-park fix: a
          // terminally discharged served event used to leave NO trace
          // in serving stats — `appended == processed` reads clean
          // while the user's action is permanently gone. Counted at the
          // DECISION, so a notice whose commit is refused and re-drains
          // counts again; read it with the WARNs, never alone.
          if (outcome.kind === "dropped") {
            this.#options.stats.events.dropped += 1;
          }
          runtime.getCellFromLink<string>({
            ...base,
            path: ["entries", String(streamEntry.index), "status"],
          }).withTx(tx).set(outcome.kind);
          runtime.getCellFromLink<string>({
            ...base,
            path: ["entries", String(streamEntry.index), "reason"],
          }).withTx(tx).set(outcome.message);
          if (outcome.kind === "needs-attention") {
            runtime.getCellFromLink<DeliveryAttention>({
              ...base,
              path: ["entries", String(streamEntry.index), "attention"],
            }).withTx(tx).set(outcome.attention);
            runtime.getCellFromLink<DeliveryDeferral | undefined>({
              ...base,
              path: [
                "entries",
                String(streamEntry.index),
                "deliveryDeferral",
              ],
            }).withTx(tx).set(undefined);
            runtime.getCellFromLink({
              space: this.#options.space,
              id: SERVER_EXECUTION_ATTENTION_DOC_ID as never,
              scope: "space",
              path: [
                "entries",
                eventAttentionIndexKey(streamEntry.sidecarId),
                eventAttentionEntryKey(entry.eventId, streamEntry.seq),
              ],
            }).withTx(tx).set({
              eventId: entry.eventId,
              seq: streamEntry.seq,
              sidecarId: streamEntry.sidecarId,
              phase: outcome.attention.phase,
              failureClass: outcome.attention.failureClass,
              code: outcome.attention.code,
              firstFailureAt: outcome.attention.firstFailureAt,
            });
            this.#pendingAttentionNotices.set(entry.eventId, {
              sidecarId: streamEntry.sidecarId,
              seq: streamEntry.seq,
              attention: outcome.attention,
            });
          }
        }
      }
      const commit = tx.commit().settled;
      if (outcome?.kind === "needs-attention") {
        const pending = this.#pendingAttentionNotices.get(entry.eventId);
        if (pending?.attention === outcome.attention) {
          pending.wave = this.#waveByTx.get(tx);
        }
      }
      const sealed = commit.then((result) => {
        if (result.error !== undefined) throw result.error;
      }).catch((error) => {
        this.#recordEventNoticeFailure(entry, outcome, error, false);
      });
      this.#eventNoticeWork.add(sealed as Promise<unknown>);
      (sealed as Promise<unknown>).finally(() => {
        this.#eventNoticeWork.delete(sealed as Promise<unknown>);
      });
    } catch (error) {
      this.#recordEventNoticeFailure(entry, outcome, error, true);
    }
  }

  #recordEventNoticeFailure(
    entry: StreamEventEntry,
    outcome:
      | { kind: "error" | "dropped"; message: string }
      | { kind: "withheld" }
      | {
        kind: "needs-attention";
        message: string;
        attention: DeliveryAttention;
      }
      | undefined,
    error: unknown,
    staging: boolean,
  ): void {
    if (outcome?.kind === "needs-attention") {
      this.#pendingAttentionNotices.delete(entry.eventId);
      this.#blockAttentionNoticeWrite(entry.eventId);
    }
    // The mark never reached a wave: the drain's guard releases so the
    // re-drain can queue the entry again.
    this.#drainInFlight.delete(entry.eventId);
    logger.warn(
      staging ? "event-notice-failed" : "event-notice-seal-failed",
      () => [
        `consequence notice for ${entry.eventId} ${
          staging ? "could not be staged" : "failed to seal"
        }; the entry stays pending and the next wave re-drains it`,
        error,
      ],
    );
  }

  #blockAttentionNoticeWrite(eventId: string): void {
    this.#attentionSealWriteBlocked.add(eventId);
    this.#deliveryWriteBlockedAt.set(eventId, this.#inputHead);
    this.#options.stats.events.needsAttentionSealFailures += 1;
  }

  /**
   * Retire acked effect entries (server-execution v2 Phase 4;
   * protocol.md §5's "the next wave retires acked entries"). Per
   * retirable SESSION instance of the well-known effects doc — the
   * ENGINE is the scan authority (`selectRetirableEffectsInstances`
   * reads true per-instance values; the serving replica's local view
   * collapses instances by scope name, the OW17 residual, and is never
   * consulted) — one BOOKKEEPING-stamped transaction writes the pruned
   * value at that instance: the SpaceServer's OWN write under its
   * service identity, carrying ADDRESSING (the seal-time scope-key
   * annotation from the stamped identity) and NO acting principal
   * (protocol.md §1's service-identity writes; T2.Q4). Conflict class:
   * a whole-doc bookkeeping SET drops whole on any concurrent write
   * (serving-loop.md §3d) — the owed flag stays armed until a scan
   * finds nothing retirable, so a dropped retirement self-heals next
   * cycle. Un-acked intents persist by construction: the prune removes
   * only acked entries (a reload re-reads and may re-enact them — LT8).
   */
  #retireAckedEffects(runtime: Runtime): void {
    if (!this.#effectsRetirementOwed) return;
    let retirable: ReturnType<
      typeof Engine.selectRetirableEffectsInstances
    >;
    try {
      retirable = Engine.selectRetirableEffectsInstances(
        this.#options.engine,
      );
    } catch (error) {
      logger.warn("effects-scan-failed", () => [
        "acked-effect retirement scan failed; retrying next cycle",
        error,
      ]);
      return;
    }
    if (retirable.length === 0) {
      this.#effectsRetirementOwed = false;
      return;
    }
    for (const instance of retirable) {
      try {
        const tx = runtime.edit();
        stampWaveRunContext(tx, {
          actionId: EFFECTS_RETIREMENT_ACTION_ID,
          kind: "bookkeeping",
          // ADDRESSING only: the seal resolves the write's scope key
          // from this identity, which the scan's session keys always
          // carry whole; bookkeeping carries no acting principal
          // (protocol.md §1).
          scopeKeyIdentity: identityOfScopeKey(instance.scopeKey),
        });
        tx.writeValueOrThrow(
          {
            space: this.#options.space,
            id: SERVER_EXECUTION_EFFECTS_DOC_ID,
            scope: "session",
            path: [],
          } as never,
          {
            entries: instance.remainingEntries,
            // An acked entry is retired with its mark, and every other
            // mark is stale, so retirement leaves no mark.
            acks: {},
          } as never,
        );
        tx.commit().settled.then(({ error }) => {
          if (error) {
            logger.warn("effects-retirement-seal-failed", () => [
              `retirement for ${instance.scopeKey} failed to seal; ` +
              "the armed scan retries next cycle",
              error,
            ]);
          }
        }).catch((error) => {
          logger.warn("effects-retirement-seal-failed", () => [
            `retirement for ${instance.scopeKey} rejected; the armed ` +
            "scan retries next cycle",
            error,
          ]);
        });
      } catch (error) {
        logger.warn("effects-retirement-failed", () => [
          `retirement for ${instance.scopeKey} could not be staged`,
          error,
        ]);
      }
    }
    // Stay armed: the next cycle's scan verifies the retirements landed
    // (and clears), or re-writes what a conflict dropped.
  }

  /** Load graph structure for the demanded values (serving-loop.md §1):
   * the server-side watch registry names what clients demand; each
   * demanded root's owning piece is ensured running (the sanctioned
   * auto-load prior art) so the scheduler can pull the demanded value
   * and its upstream. An ensure that does not land is COUNTED and
   * RETRIED: a false return (structure not loadable yet — the creation
   * race, where demand precedes the instantiation commit's arrival on
   * the serving replica) counts toward §7's structureLoadDeferred, a
   * throw toward structureLoadFailures, and either leaves the root in
   * `#pendingStructureLoads` for the next input-driven cycle — the
   * missing meta arrives as a commit, and that commit fires the cycle
   * that retries. */

  /** Fold the demand-root enter/leave delta SINCE THE LAST FOLD into the
   * space-lived `stats.demand` accumulators (MINOR-2). Called at the end
   * of every demand pass AND before park disposes the runtime, so a
   * transition the registration/unregistration hook fired between passes
   * (or after the last pass) is never dropped. `#lastFoldedDemand*` reset
   * to 0 when the runtime is replaced (activate), matching the fresh
   * runtime's zeroed counters. */
  #foldDemandRootDelta(): void {
    const runtime = this.#runtime;
    if (runtime === undefined) return;
    const d = this.#options.stats.demand;
    const { enters, leaves } = runtime.scheduler.demandRootCounters;
    d.demandRootEnters += enters - this.#lastFoldedDemandEnters;
    d.demandRootLeaves += leaves - this.#lastFoldedDemandLeaves;
    this.#lastFoldedDemandEnters = enters;
    this.#lastFoldedDemandLeaves = leaves;
  }

  async #loadDemandedStructure(): Promise<void> {
    const runtime = this.#runtime;
    if (runtime === undefined) return;
    const stats = this.#options.stats;
    const passStart = performance.now();
    // Obligation (iii): the demand-root enter/leave counters live on the
    // CURRENT runtime's scheduler and reset to 0 on a fresh runtime (a
    // reactivation after park). We fold the delta SINCE THE LAST FOLD
    // (`#lastFoldedDemand*`, reset to 0 when the runtime is replaced —
    // `#foldDemandRootDelta` below, called here AND at park) into the
    // space-lived `stats.demand` accumulators, so the totals survive park
    // AND capture transitions the REGISTRATION/UNREGISTRATION hook fires
    // BETWEEN passes (a piece loaded by event dispatch registers its
    // writers before this pass runs; unregistration on stop). A pass-START
    // snapshot swallowed those — the next pass's snapshot already included
    // them, so they were lost from the space-lived total (W1 review
    // MINOR-2).
    // The DEMAND PASS over the tracked-ids CLOSURE (stage-C design
    // §2.1/§2.2; serving-loop.md §1 as RULED 2026-08-18): the memory
    // server exposes every INSTANCE a client session tracks (the roots
    // and every doc the selectors' schemas reach), one row per (instance
    // key, session), grouped by session. The registry (`#demandersByKey`)
    // is keyed by the instance key — `toDirtyKey(id, scopeKey)` =
    // `${scopeKey}\0${id}` — over EVERY demanded row; the structure load
    // takes the watch roots and the rows the server marks as one of a
    // piece's values (flag 4); there is NO demand walk (nothing reads
    // here). The pass reconciles DELTAS: `#demandMirror` holds the rows the
    // last pass read and reports the keys whose rows changed, and only
    // those keys are reconciled — entered keys mark their writers demand
    // roots (the scheduler's standing `demandedWriters` kind, bracketed —
    // §2.4); entered (key, pair) rows get the currency check (a writer not
    // current for the pair re-arms, B7's clean bit — §2.2); departed keys
    // release the roots (R-D's coarse boundary). A session whose demand is
    // unchanged costs one identity comparison, so a pass over unchanged
    // demand does no per-row work; a session whose demand changed costs a
    // comparison of its rows. The pass does NO per-row engine read (W0
    // obligation (i): a per-row read here lands on the wave-latency
    // critical path — `#loadDemandedStructure` is awaited before
    // `runtime.idle()`). The one exception is the currency judgment below,
    // where the policy keeps the index: the memory server reads the index
    // per demand row, and only in a pass with a root awaiting its first
    // load whose judgment a change of demand or of the marks left owed.
    // MINOR-1: snapshot the demand-note generation at the row read — a
    // note landing after this point is invisible to `demand` and must
    // re-latch a fresh pass (below, in the loadPass `.finally`).
    this.#passDemandNoteGen = this.#demandNoteGeneration;
    // Listed ahead of the rows: the server publishes a view and the demand it
    // holds together, so the rows include every view this list holds.
    const views = await this.#options.server.viewInterestsForSpace(
      this.#options.space,
    );
    const demand = await this.#options.server.demandForSpace(
      this.#options.space,
      // The serving session's own watches are its graph's reads, not
      // client demand.
      { excludePrincipal: this.#options.serviceIdentity },
    );
    // A park while the request was out cleared the registry this pass
    // reconciles into and disposed the runtime whose writers it marks.
    if (!this.#active || this.#runtime !== runtime) return;
    this.#demandedReadViews = new Set(
      views.filter(({ view }) => view.mode === "read").map(({ handle }) =>
        viewLifetimeKey(handle)
      ),
    );
    const changed = this.#demandMirror.update(demand);
    // WARM DEMAND KEYS (the explicit warm request's demand half — see
    // #warmDemandKeys): the staged instances enter the key set
    // identity-less (the anonymous-session shape — a key with no
    // demander pair) and as structure-load ROOTS, so a warmed,
    // sessionless tenure loads the staged piece and its writers become
    // demand roots. Client rows subsume: a key a session already
    // tracks contributes no demander here, and a warm key never departs
    // for this tenure. The map only grows, so a size past the count
    // reconciled means keys no pass has seen.
    if (this.#warmDemandKeys.size !== this.#warmDemandKeysReconciled) {
      for (const key of this.#warmDemandKeys.keys()) changed.add(key);
      this.#warmDemandKeysReconciled = this.#warmDemandKeys.size;
    }
    // A full reconcile cannot tell which pairs entered a key: the arrival
    // seed then treats every pair on a changed key as entering it.
    const fullReconcile = this.#demandFullReconcile;
    if (fullReconcile) {
      for (const key of this.#demandMirror.keys()) changed.add(key);
      for (const key of this.#demandersByKey.keys()) changed.add(key);
      for (const key of this.#warmDemandKeys.keys()) changed.add(key);
    }
    // Cleared only once every changed key is reconciled: a throw partway
    // leaves the registry behind the mirror, and the next pass reconciles
    // every key to bring the two back into agreement.
    this.#demandFullReconcile = true;
    // Which pairs count at session depth (scopes.md §2, RULED 2026-11-30),
    // taken from the mirror before any key is reconciled, so the arrival
    // re-arm below asks it as this pass leaves it.
    const reachArrivals = this.#reconcileSessionDemand(changed);
    // DEPARTED keys (no live client session tracks the instance any
    // more — coarse, RULED R-D): retire the registry entry, the load
    // state, and RELEASE the writers' root status (1→0, bracketed).
    for (const key of changed) {
      if (this.#isDemandKey(key)) continue;
      this.#demandRootAddresses.delete(key);
      this.#rootsAwaitingFirstLoad.delete(key);
      if (this.#demandersByKey.has(key)) this.#retireDemandKey(runtime, key);
    }
    // ENTERED keys and pairs. A NEW key ENTERS the demanded entity (0→1
    // marks its current writers demand roots); a NEW pair on any key
    // gets the per-key currency check (design §2.2 step 3: her instance
    // never ran at the writer's ratchet, or was dirtied since ⇒ re-arm
    // with the siblings kept). Departed pairs retire (the run supply
    // prunes their instances on the node's next run). The root-level
    // arrival re-arm (`invalidateActionsForDemandRoots`) is KEPT for
    // root keys — a superset of the per-key check for root arrivals.
    // The arrival re-arm gives a pair an instance at session depth only
    // where its session demands a document at its own scope; the currency
    // check concerns writers of what the pair demands, which counts it for
    // them.
    const arrivals = new Set<string>();
    /** Key → the pairs this pass entered on it, which the arrival seed reads. */
    const enteredPairs = new Map<string, Set<string>>();
    /** Root key → the pairs on it that reached their own scope this pass. */
    const reachedOn = new Map<string, Set<string>>();
    /** The identity of each pair the arrival re-arm may name. */
    const identityByPair = new Map(reachArrivals);
    let notCurrentRearms = 0;
    for (const key of changed) {
      const rows = this.#demandMirror.rowsFor(key);
      const warm = this.#warmDemandKeys.get(key);
      if (rows === undefined && warm === undefined) continue;
      // The first row is the structure address, and the key is a ROOT (the
      // structure load's input) when it is warm or any session's row makes
      // it one (`#rowRootReason()`). A root only reads make is a read root.
      let first: { id: string; scope: CellScope } | undefined;
      let root = warm !== undefined;
      let demanded = warm !== undefined;
      const pairs = new Map<string, ScopeKeyIdentity>();
      for (const row of rows?.values() ?? []) {
        first ??= row;
        const reason = this.#rowRootReason(runtime, row);
        if (reason !== undefined) root = true;
        if (reason === "demand") demanded = true;
        // Anonymous sessions (no principal) contribute the key but own no
        // instance — not a demander (`fanOutInstances` drops principal-less
        // pairs; parity with `watchedRootsForSpace`'s identity-less rows).
        if (row.identity?.principal === undefined) continue;
        const identity: ScopeKeyIdentity = {
          principal: row.identity.principal,
          ...(row.identity.sessionId === undefined
            ? {}
            : { sessionId: row.identity.sessionId as never }),
        };
        pairs.set(demanderPairKey(identity), identity);
      }
      first ??= {
        id: warm!.id,
        scope: scopeOfScopeKey(warm!.scopeKey) as CellScope,
      };
      if (root) {
        this.#demandRootAddresses.set(key, {
          id: first.id,
          scope: first.scope,
        });
        if (!this.#demandedRoots.has(key)) {
          this.#rootsAwaitingFirstLoad.add(key);
        }
      } else {
        this.#demandRootAddresses.delete(key);
        this.#rootsAwaitingFirstLoad.delete(key);
      }
      if (root && !demanded) {
        this.#readRootKeys.add(key);
      } else {
        this.#readRootKeys.delete(key);
      }
      const address = {
        space: this.#options.space,
        id: first.id,
        scope: first.scope,
      };
      // A key and a pair are recorded only once the scheduler has taken
      // them, so a throw leaves them unrecorded and the full reconcile it
      // forces takes them again.
      let known = this.#demandersByKey.get(key);
      if (known === undefined) {
        try {
          runtime.scheduler.enterDemandedEntity(address);
        } catch (error) {
          // The enter counted the entity before it threw.
          runtime.scheduler.leaveDemandedEntity(address);
          throw error;
        }
        known = new Map();
        this.#demandersByKey.set(key, known);
        this.#indexDemandKey(key, first.id);
      }
      for (const pairKey of [...known.keys()]) {
        if (pairs.has(pairKey)) continue;
        known.delete(pairKey);
        this.#demandRegistryChanged();
        this.#demandedPairCount -= 1;
      }
      for (const [pairKey, identity] of pairs) {
        if (known.has(pairKey)) continue;
        notCurrentRearms += runtime.scheduler.rearmNotCurrentForDemander(
          address,
          identity,
        );
        known.set(pairKey, identity);
        this.#demandRegistryChanged();
        this.#demandedPairCount += 1;
        identityByPair.set(pairKey, identity);
        if (this.#demandedRoots.has(key)) arrivals.add(key);
        let entered = enteredPairs.get(key);
        if (entered === undefined) {
          entered = new Set();
          enteredPairs.set(key, entered);
        }
        entered.add(pairKey);
      }
    }
    // A pair whose session's demand reached its own scope this pass counts
    // at session depth on the roots it held from earlier passes too: each
    // takes the arrival re-arm, as though the pair had just entered it.
    for (const pairKey of reachArrivals.keys()) {
      for (const key of this.#demandedRoots) {
        if (
          this.#demandersByKey.get(key)?.has(pairKey) !== true ||
          enteredPairs.get(key)?.has(pairKey)
        ) continue;
        arrivals.add(key);
        let reached = reachedOn.get(key);
        if (reached === undefined) {
          reached = new Set();
          reachedOn.set(key, reached);
        }
        reached.add(pairKey);
      }
    }
    this.#demandFullReconcile = false;
    stats.demand.demandKeysReconciled += changed.size;
    // A pair that arrived or left changes whom a read in another space is
    // carried for.
    if (changed.size > 0) {
      this.#carriedDemandPairs = undefined;
      this.#syncCarriedDemand();
    }
    // The roots whose structure load is owed, with the address each one's
    // load reads: every root on its first demand, and every root still
    // pending from an earlier attempt.
    const rootKeys = new Map<string, { id: string; scope: CellScope }>();
    for (const key of this.#rootsAwaitingFirstLoad) {
      rootKeys.set(key, this.#demandRootAddresses.get(key)!);
    }
    for (const key of this.#pendingStructureLoads) {
      const root = this.#demandRootAddresses.get(key);
      if (root !== undefined) rootKeys.set(key, root);
    }
    // ONE changed-doc collection for the whole pass, opened BEFORE the
    // judgment and the pull below rather than per root inside it. A root the
    // judgment found a load starts no piece from is parked on what the store
    // held when it was judged. The pull is what registers each root's watch,
    // and a registered watch is what lets the traversal read from the
    // replica instead of fetching, so between the two a root's reading is
    // only as current as frame delivery has made it. The terminal arm's
    // invalidation check has to test the span either reading was taken over,
    // and that span starts here.
    const changedDocs = new Map<string, number>();
    this.#structureLoadChangedDocs = changedDocs;
    // The roots parked below as plain, whose documents the pull below still
    // brings into the replica, as their loads would have.
    const parked = new Map<string, { id: string; scope: CellScope }>();
    // The roots the store can serve as they stand (serving-loop.md §1):
    // where the loop skips they are neither loaded nor started, and stay
    // awaiting a first load, so each later pass judges them again. A root,
    // or a piece that runs, that is stale only through what is upstream of
    // it is judged with them, for the pieces to start upstream, which a
    // `skip` loop starts none of.
    if (
      this.#currency !== undefined &&
      (rootKeys.size > 0 || this.#currency.staleUpstream)
    ) {
      const judged = await this.#currency.judge(
        runtime,
        rootKeys,
        (key, root) =>
          this.#rootsAwaitingFirstLoad.has(key) &&
          !this.#warmDemandKeys.has(key) && !neverAPieceRootId(root.id),
        changed.size > 0,
      );
      if (!this.#active || this.#runtime !== runtime) return;
      // A root an input marked is the re-arm's retry to load, which keeps
      // the watermark below that input until the load resolved.
      for (const { key, seq } of judged.rearm) {
        this.#noteRearmed(key, seq);
        rootKeys.delete(key);
      }
      // A reader none of whose pieces upstream can make progress is given
      // up on: its roots are loaded below, as a refused root is.
      const released = this.#releaseStuckUpstream(runtime, this.#currency);
      if (this.#currency.skips) {
        for (
          const key of [
            ...judged.servable,
            ...judged.held.filter((key) => !released.has(key)),
          ]
        ) {
          // A root that rests on a piece whose origin moved is loaded, and
          // one whose origin this tenure has yet to follow is left unloaded
          // meanwhile: what the store holds of it is what a client reads
          // until the follow ends either way.
          if (this.#originMoved(judged.origins.get(key))) {
            this.#currency.load(key);
            continue;
          }
          rootKeys.delete(key);
          // A re-arm the judgment did not bear out leaves no retry owed.
          this.#pendingStructureLoads.delete(key);
          this.#rearmSeqsUnderRetry.delete(key);
          this.#rearmSeqsAwaitingFollow.delete(key);
        }
        for (const key of judged.plain) {
          const root = this.#parkPlainRoot(key, rootKeys, changedDocs);
          if (root !== undefined) parked.set(key, root);
        }
      }
      this.#armCurrencyExpiry();
      // The instances that keep something stale upstream are demanded
      // here, for the pairs the stale reads were made for, so that the
      // pieces that write them start. The next pass reads the rows that
      // stand for them.
      if (this.#currency.takeUpstreamChanged()) {
        this.#upstreamStalledRests = 0;
        this.#syncCarriedDemand();
        await this.#carriedDemand?.settled;
        if (!this.#active || this.#runtime !== runtime) return;
        this.#pendingDemandWake = true;
      }
    }
    // The pieces the loads below start for read roots, by key, released
    // together once they have settled (`#releaseReadStarts()`).
    const readStarts = new Map<string, OwningRootAddress[]>();
    try {
      await this.#loadStructureRootDocs(runtime, rootKeys, parked);
      // The STRUCTURE LOAD, per watch ROOT and per row marked as a piece's
      // (flag 4), unchanged in mechanism (stage P2-F, the OW19 terminal
      // state, the commit-triggered re-arm); only the demand-walk install is
      // gone.
      for (const [key, root] of rootKeys) {
        const firstDemand = !this.#demandedRoots.has(key);
        // A known root re-enters this loop ONLY while its structure load
        // is still owed (the retry arm).
        if (!firstDemand && !this.#pendingStructureLoads.has(key)) continue;
        if (firstDemand) {
          this.#demandedRoots.add(key);
          this.#rootsAwaitingFirstLoad.delete(key);
        }
        // A root parked TERMINAL stays parked until a commit touching one
        // of its observed docs re-arms it (the #drainFeed re-arm) — no
        // per-cycle ensure churn (stage P2-F, the OW19 design).
        if (this.#terminalStructureLoads.has(key)) {
          continue;
        } // Id-class exclusion (RULED 2026-08-07): an id of a class that
        // leads to no piece (`neverAPieceRootId()`) registers NO piece
        // demand — no `ensurePieceRunning` attempt, no retry, no
        // `structureLoadDeferred` increment (the counter stays meaningful
        // for genuinely not-yet-loadable pieces). Every other id is loaded,
        // a `computed:` one through its back-link. The ids that turn out to
        // be no piece's — which id classes cannot split from pieces not yet
        // created — are covered by the TERMINAL state below (stage P2-F):
        // confirmed-synced-no-meta parks the root, and the commit-triggered
        // re-arm keeps the creation race sound.
        else if (neverAPieceRootId(root.id)) {
          this.#pendingStructureLoads.delete(key);
          this.#structureLoadDeferralStreaks.delete(key);
          continue;
        } else {
          try {
            // propagateErrors: the catch below is the loop's FAILURE arm
            // (§7 structureLoadFailures); with the helper's default
            // collapse-to-false it was unreachable and every real
            // load/start error masqueraded as a creation-race deferral,
            // silently retried each input-driven cycle (r3739139521).
            // A demand naming an argument or derived doc resolves to the
            // OWNING piece root; the per-(action × instance) run supply
            // finds the demand's identity from that piece's actions through
            // this mapping (stage P2-F). Recorded before the piece starts,
            // so a run the start releases finds it. The piece may already
            // be running, started by another key's load earlier in this
            // pass, with its nodes run before this key's demanders were
            // reachable: those nodes re-arm for them exactly as they do for
            // a demander who arrives after the mapping (the arrival re-arm
            // below).
            const onOwningRoot = (owning: OwningRootAddress) => {
              const rootId = owning.id;
              this.#indexKeyUnderEnclosing(runtime, key, rootId);
              if (rootId === root.id) return;
              if (this.#pieceRootByDemandKey.get(key) === rootId) return;
              this.#pieceRootByDemandKey.set(key, rootId);
              this.#pieceRootAddressByDemandKey.set(key, owning);
              this.#indexResolvedRoot(key, rootId);
              runtime.scheduler.invalidateActionsForDemandRoots([rootId]);
            };
            // A read root starts what it starts as a read's start, released
            // once it has settled, enclosing pieces the walk starts
            // included (`#releaseReadStarts()`).
            const forRead = this.#readRootKeys.has(key);
            const readSources: OwningRootAddress[] = [];
            // The pieces the walk finds enclosing the owning piece are this
            // key's, and every other key's on that piece (`onSourceRoot`).
            const onSourceRoot = (
              source: OwningRootAddress,
              owner: OwningRootAddress,
            ) => {
              if (forRead) readSources.push(source);
              this.#noteEnclosingRoot(runtime, owner.id, source.id);
            };
            const rearmedAt = minOf([
              this.#rearmSeqsUnderRetry.get(key) ?? Infinity,
              this.#rearmSeqsAwaitingFollow.get(key) ?? Infinity,
            ]);
            this.#rearmSeqsUnderRetry.delete(key);
            this.#rearmSeqsAwaitingFollow.delete(key);
            // A `computed:` root narrower than the space is loaded from
            // the document its demander's instance links back to.
            const loadRoot =
              await this.#ownerOfComputedInstance(runtime, key, root) ?? root;
            if (!this.#active || this.#runtime !== runtime) return;
            const attempt = await this.#attemptStructureLoad(
              runtime,
              loadRoot,
              onOwningRoot,
              onSourceRoot,
              forRead,
            );
            const verdict = attempt.verdict;
            if (!this.#active || this.#runtime !== runtime) return;
            const releaseIfRead = (started: { root?: OwningRootAddress }) => {
              if (!forRead) return;
              readStarts.set(key, [
                ...(started.root === undefined ? [] : [started.root]),
                ...readSources,
              ]);
            };
            if (verdict.started) {
              this.#pendingStructureLoads.delete(key);
              this.#structureLoadDeferralStreaks.delete(key);
              releaseIfRead(verdict);
            } else if (verdict.reason === "no-pattern-meta") {
              // Each traversal syncs the complete addresses it reads. Put the
              // question again before terminalizing, so metadata arriving
              // during the first traversal can start the piece — to the engine
              // where it can answer, and to the chain where it cannot.
              const confirmed = (await this.#confirmNoPatternMeta(
                runtime,
                loadRoot,
                attempt,
                onOwningRoot,
                onSourceRoot,
                forRead,
              )).verdict;
              if (!this.#active || this.#runtime !== runtime) return;
              if (confirmed.started) {
                this.#pendingStructureLoads.delete(key);
                this.#structureLoadDeferralStreaks.delete(key);
                releaseIfRead(confirmed);
              } else if (confirmed.reason === "no-pattern-meta") {
                const invalidatedAt = this.#lowestMissedInput(
                  runtime,
                  changedDocs,
                  [...verdict.observedDocIds, ...confirmed.observedDocIds],
                );
                if (invalidatedAt !== Infinity) {
                  this.#pendingStructureLoads.delete(key);
                  this.#noteRearmed(key, invalidatedAt);
                  this.#pendingStructureRetryWake = true;
                  stats.structureLoadDeferred += 1;
                  this.#noteStructureLoadDeferral(
                    key,
                    root.id,
                    "confirmation-invalidated",
                    stats,
                  );
                  continue;
                }
                this.#pendingStructureLoads.delete(key);
                this.#structureLoadDeferralStreaks.delete(key);
                this.#terminalStructureLoads.set(
                  key,
                  new Set(confirmed.observedDocIds),
                );
                stats.structureLoadTerminal += 1;
                logger.info?.("structure-load-terminal", () => [
                  `demanded root ${root.id} confirmed synced with no ` +
                  "pattern meta; parked terminal until a commit touches " +
                  "it (stage P2-F, OW19)",
                ]);
              } else {
                this.#pendingStructureLoads.add(key);
                stats.structureLoadDeferred += 1;
                this.#noteStructureLoadDeferral(
                  key,
                  root.id,
                  confirmed.reason,
                  stats,
                );
              }
            } else if (verdict.reason === "start-declined") {
              // The piece's last start's commit failed, and a start for this
              // key would fail the same way: park the key as the failed
              // start parked the piece's other keys, watching the piece,
              // unless a commit to it landed while this pass ran.
              this.#pendingStructureLoads.delete(key);
              this.#structureLoadDeferralStreaks.delete(key);
              const watched = verdict.observedDocIds;
              const invalidatedAt = this.#lowestMissedInput(
                runtime,
                changedDocs,
                watched,
              );
              if (invalidatedAt !== Infinity) {
                this.#noteRearmed(key, invalidatedAt);
                this.#pendingStructureRetryWake = true;
                continue;
              }
              this.#terminalStructureLoads.set(key, new Set(watched));
              logger.info?.("structure-load-start-declined", () => [
                `demanded root ${root.id} resolves to a piece ` +
                (verdict.heldBy === undefined
                  ? ""
                  : `enclosed by ${verdict.heldBy.id}, a piece `) +
                "whose last start's commit failed; parked until a commit " +
                "touches it",
              ]);
            } else if (verdict.reason === "origin-pending") {
              // The piece's origin is being followed (§3e); the follow's
              // completion wakes the cycle that retries this key. Counted
              // as deferred, like the arm below, but outside the stuck
              // streak: the loop is waiting on its own follow, and a cold
              // space's every demanded root waits so while a release
              // compiles. A key a commit re-armed goes back to holding W
              // below that commit: the retry has not run until the piece
              // starts.
              this.#pendingStructureLoads.add(key);
              stats.structureLoadDeferred += 1;
              if (rearmedAt !== Infinity) {
                this.#rearmSeqsAwaitingFollow.set(key, rearmedAt);
              }
            } else {
              // Not loadable YET for a non-terminal reason (a chain
              // cycle mid-write, an unloadable pattern awaiting its
              // source docs). Counted per attempt (§7
              // structureLoadDeferred) and left pending: the next
              // input-driven cycle retries.
              this.#pendingStructureLoads.add(key);
              stats.structureLoadDeferred += 1;
              this.#noteStructureLoadDeferral(
                key,
                root.id,
                verdict.heldBy === undefined
                  ? verdict.reason
                  : `${verdict.reason ?? "unclassified"} held back by ` +
                    `${verdict.heldBy.id}`,
                stats,
              );
              logger.debug?.("structure-load-deferred", () => [
                `demanded root ${root.id} not loadable yet ` +
                `(${verdict.reason ?? "unclassified"}` +
                (verdict.heldBy === undefined
                  ? ""
                  : ` held back by ${verdict.heldBy.id}`) +
                "); retrying next demand cycle",
              ]);
            }
          } catch (error) {
            if (!this.#active || this.#runtime !== runtime) return;
            if (error instanceof PieceStateMovedError) {
              // The piece's record says another build numbered its cells
              // holding state differently, which no retry of this build
              // changes. Park the root as a terminal one, until a commit to
              // the demanded doc, the piece's own root or the refused
              // piece's, such as a migration's, re-arms it. The runner has
              // logged what moved.
              this.#pendingStructureLoads.delete(key);
              this.#structureLoadDeferralStreaks.delete(key);
              stats.structureLoadRefused += 1;
              // The refused piece can be a child the demanded piece sets up,
              // whose own record a migration would change.
              const owningRoot = this.#pieceRootByDemandKey.get(key);
              const watched = [root.id, owningRoot, error.piece].filter((
                id,
              ): id is string => id !== undefined);
              // A commit to one of them that a wave drained while this pass
              // ran found no parked root to re-arm, so it re-arms the root
              // here instead of the park.
              const invalidatedAt = this.#lowestMissedInput(
                runtime,
                changedDocs,
                watched,
              );
              if (invalidatedAt !== Infinity) {
                this.#noteRearmed(key, invalidatedAt);
                this.#pendingStructureRetryWake = true;
                logger.info?.("structure-load-refused", () => [
                  `demanded root ${root.id} was refused, its state having ` +
                  "moved; re-armed by a commit during the refusing pass",
                ]);
                continue;
              }
              this.#terminalStructureLoads.set(key, new Set(watched));
              logger.info?.("structure-load-refused", () => [
                `demanded root ${root.id} was refused, its state having ` +
                "moved; parked until a commit touches it",
              ]);
              continue;
            }
            this.#pendingStructureLoads.add(key);
            stats.structureLoadFailures += 1;
            logger.warn("structure-load-failed", () => [
              `demanded root ${root.id} did not load`,
              error,
            ]);
          }
        }
      }
    } finally {
      if (this.#structureLoadChangedDocs === changedDocs) {
        this.#structureLoadChangedDocs = undefined;
      }
      if (readStarts.size > 0) this.#releaseReadStarts(runtime, readStarts);
    }
    // The ARRIVAL SEED (scopes.md §2; scoped-cell-instances.md, "A
    // pattern-owned cell narrower than its result starts from its declared
    // default for each actor instance"): a loaded root's piece owes each
    // demanding pair the defaults of its owned cells scoped narrower than
    // their owner, and a start seeds them only for the identity it runs
    // under. A viewer whose runtime runs none of the pattern never starts
    // the piece, so the serving runtime seeds the viewer's instances here;
    // without it the viewer's first write into such a cell creates the
    // instance holding that one field. It seeds only the instances the
    // pair's demand reaches: a view that can write a cell renders it, and
    // rendering it watches the instance, absent or not, so the instance is
    // in the pair's demand before any write. A piece reached only for its
    // values, such as one a list card links to, owes that viewer nothing.
    // A root is seeded once per (root, pair) in a tenure, and again for a
    // pair whose demand reaches a cell an earlier seed passed over.
    // Awaited ahead of the arrival re-arm, so a node re-run for the
    // arriving demander reads the seeded instance instead of running once
    // more when the seed lands.
    const reopened = new Map<string, Set<string>>();
    for (const key of changed) {
      const sep = key.indexOf("\0");
      const scopeKey = key.slice(0, sep);
      const roots = this.#passedOverOwnedCells.get(
        `${scopeOfScopeKey(scopeKey)}\0${key.slice(sep + 1)}`,
      );
      if (roots === undefined) continue;
      const pairs = this.#demandersByKey.get(key);
      if (pairs === undefined) continue;
      // The pairs that reach this instance of the cell newly, and whose own
      // instance of it this is: a pair already on the key was seeded with
      // it reached, and a key a user's sessions share changes as each one
      // comes and goes.
      const entering: string[] = [];
      for (const [pairKey, identity] of pairs) {
        if (!fullReconcile && !enteredPairs.get(key)?.has(pairKey)) continue;
        if (scopeKeyApplicableTo(scopeKey, identity)) entering.push(pairKey);
      }
      if (entering.length === 0) continue;
      for (const rootId of roots) {
        let open = reopened.get(rootId);
        if (open === undefined) {
          open = new Set();
          reopened.set(rootId, open);
        }
        for (const pairKey of entering) open.add(pairKey);
      }
    }
    const seedKeys = new Set([...rootKeys.keys(), ...changed]);
    for (const rootId of reopened.keys()) {
      for (const key of this.#keysByRootId.get(rootId) ?? []) {
        seedKeys.add(key);
      }
      for (const key of this.#keysByResolvedRoot.get(rootId) ?? []) {
        seedKeys.add(key);
      }
    }
    // A root several keys name is seeded once a pass for each pair.
    const seededThisPass = new Set<string>();
    for (const key of seedKeys) {
      if (
        !this.#demandedRoots.has(key) ||
        this.#pendingStructureLoads.has(key) ||
        this.#terminalStructureLoads.has(key)
      ) continue;
      const demanders = this.#demandersByKey.get(key);
      if (demanders === undefined || demanders.size === 0) continue;
      // The root the structure load started the piece at, space and scope
      // included: the owning root it resolved to, else the demanded root
      // itself. A root in another space is that space's server's to seed.
      const resolved = this.#pieceRootAddressByDemandKey.get(key);
      const rootId = resolved?.id ?? key.slice(key.indexOf("\0") + 1);
      if (resolved !== undefined && resolved.space !== this.#options.space) {
        continue;
      }
      const rootScope: CellScope = resolved === undefined
        ? this.#demandRootAddresses.get(key)?.scope ?? "space"
        : (resolved.scope ?? "space") as CellScope;
      // A `computed:` root whose load resolved to no piece owes no seed.
      if (neverAPieceRootId(rootId) || isComputedId(rootId)) continue;
      let seeded = this.#seededDemanders.get(rootId);
      if (seeded === undefined) {
        seeded = new Set();
        this.#seededDemanders.set(rootId, seeded);
      }
      for (const [pairKey, identity] of demanders) {
        const seedKey = `${rootScope}\0${pairKey}`;
        const reopening = reopened.get(rootId)?.has(pairKey) === true;
        if (seeded.has(seedKey) && !reopening) continue;
        const passKey = `${rootId}\0${seedKey}`;
        if (seededThisPass.has(passKey)) continue;
        seededThisPass.add(passKey);
        // A seeding run again forgets the pair's earlier one first, so if
        // it is incomplete it is asked again, as a first seeding is.
        if (reopening) seeded.delete(seedKey);
        const root = runtime.getCellFromLink({
          space: this.#options.space,
          id: rootId as never,
          path: [],
          scope: rootScope,
        });
        const passedOver = new Set<string>();
        const reached = (link: NormalizedFullLink): boolean => {
          const demanded = this.#demandersByKey.get(
            toDirtyKey(link.id, resolveScopeKey(link.scope, identity)),
          )?.has(pairKey) === true;
          if (!demanded) passedOver.add(`${link.scope}\0${link.id}`);
          return demanded;
        };
        // Whether the wave lost this seeding for good, which it can report
        // before the seeding returns: one call seeds several instances, each
        // sealing into a wave that may settle first.
        let lost = false;
        try {
          const complete = await runtime.runner.seedOwedDefaultsFor(
            root,
            identity,
            {
              reached,
              // A seed the wave lost for good, after it came back as done
              // here: the pair is unseeded again, and asked again when the
              // key next changes, as an incomplete seeding is.
              onLost: () => {
                lost = true;
                if (this.#active && this.#runtime === runtime) {
                  seeded.delete(seedKey);
                }
              },
            },
          );
          if (!this.#active || this.#runtime !== runtime) return;
          this.#notePassedOver(rootId, passedOver);
          // An incomplete seeding — the piece stopped, or a declaration
          // the manifest no longer vouches for — is asked again when the
          // key next changes, as is one the wave has already lost.
          if (!complete || lost) continue;
          seeded.add(seedKey);
          stats.demand.ownedDefaultSeeds += 1;
        } catch (error) {
          if (!this.#active || this.#runtime !== runtime) return;
          // What the seeding passed over before it failed is still owed:
          // the pair reaching one of those cells must bring the seed back,
          // and the piece's own key need not change for that.
          this.#notePassedOver(rootId, passedOver);
          logger.warn("demand-seed-failed", () => [
            `seeding the defaults the piece at ${rootId} owes a demander failed`,
            error,
          ]);
        }
      }
    }
    if (arrivals.size > 0) {
      // The ARRIVAL RE-ARM (design §A; RULED 2026-08-16): the narrowed
      // nodes beneath each arrived key's roots re-run for the arriving
      // demander only (their per-instance record is kept — B7). The
      // resolved piece root of an argument-doc demand joins the root
      // set, so a piece demanded through its argument doc re-arms too.
      // Each root names the pairs that arrived on its keys, so a node is
      // re-armed only where one of them has an instance on it that is not
      // current: a pair whose session demands nothing at its own scope has
      // none on a node that runs per session (scopes.md §2).
      const arrivingByRoot = new Map<string, Set<string>>();
      const noteArriving = (rootId: string, pairKeys: ReadonlySet<string>) => {
        let arriving = arrivingByRoot.get(rootId);
        if (arriving === undefined) {
          arriving = new Set();
          arrivingByRoot.set(rootId, arriving);
        }
        for (const pairKey of pairKeys) arriving.add(pairKey);
      };
      for (const key of arrivals) {
        const pairKeys = new Set([
          ...enteredPairs.get(key) ?? [],
          ...reachedOn.get(key) ?? [],
        ]);
        noteArriving(key.slice(key.indexOf("\0") + 1), pairKeys);
        const resolved = this.#pieceRootByDemandKey.get(key);
        if (resolved !== undefined) noteArriving(resolved, pairKeys);
        for (
          const enclosing of this.#enclosingRootsByDemandKey.get(key) ?? []
        ) {
          noteArriving(enclosing, pairKeys);
        }
      }
      let rearmed = 0;
      for (const [rootId, pairKeys] of arrivingByRoot) {
        const arriving = [];
        for (const pairKey of pairKeys) {
          const identity = identityByPair.get(pairKey);
          if (identity === undefined) continue;
          arriving.push({
            identity,
            session: this.#reachesSession(pairKey),
          });
        }
        rearmed += runtime.scheduler.invalidateActionsForDemandRoots(
          [rootId],
          arriving,
        );
      }
      stats.demandArrivals += 1;
      logger.debug?.("demand-arrival", () => [
        `demanders arrived for ${arrivals.size} root(s); re-armed ` +
        `${rearmed} narrowed node(s) for them (fan-out stage B)`,
      ]);
    }
    // The (d′) `demand` counter block (serving-loop.md §7). Current
    // snapshots (`demandedRows` / `demandedInstances` / `demandedPairs` /
    // `demandedWriters`) plus their maxima and the ACCUMULATED tallies.
    // No per-row engine read: `demandedRows` is the mirror's row count,
    // `demandedInstances` the registry size and `demandedPairs` the pair
    // count, all O(1) reads of counts the reconcile keeps (W0 obligation
    // (i)). No `walkRuns` — the
    // walk is deleted; T9′ pins its absence. A demanded piece doc with no
    // server-registered writer is structure-loaded when the server marks
    // its row as a piece's (flag 4), so it is not counted apart here.
    const d = stats.demand;
    d.demandedRows = this.#demandMirror.rowCount;
    d.demandedInstances = this.#demandersByKey.size;
    d.demandedInstancesMax = Math.max(
      d.demandedInstancesMax,
      d.demandedInstances,
    );
    d.demandedPairs = this.#demandedPairCount;
    d.demandedWriters = runtime.scheduler.demandedWriterCount;
    d.demandedWritersMax = Math.max(d.demandedWritersMax, d.demandedWriters);
    // Obligation (iii) + MINOR-2: fold the enter/leave delta SINCE THE
    // LAST FOLD into the space-lived accumulators (not a pass-start
    // snapshot, which would lose hook-driven transitions between passes;
    // not an absolute assign from the runtime, which zeroes on
    // reactivation).
    this.#foldDemandRootDelta();
    d.notCurrentRearms += notCurrentRearms;
    d.demandPasses += 1;
    d.demandPassMs += performance.now() - passStart;
    timing.time(passStart, "executor", "wave", "demand-pass");
  }

  /**
   * The document that the `computed:` root `root`, demanded under `key` at
   * an instance narrower than the space, links back to: the next document
   * on the way to the piece that derives it. A structure load reads a root
   * under the serving identity, whose own instance of such a document is
   * not the one demanded, and the space may hold no instance of it at all.
   * So the instance is read as a pair that demands it, which resolves to
   * the demanded one. `undefined` for any other root, for a key no pair
   * demands, and for an instance that is absent, cannot be read, or links
   * back to a document of another space.
   */
  async #ownerOfComputedInstance(
    runtime: Runtime,
    key: string,
    root: { id: string; scope?: string },
  ): Promise<{ id: string; scope?: string } | undefined> {
    const scope = (root.scope ?? "space") as CellScope;
    if (scope === "space" || !isComputedId(root.id)) return undefined;
    const demander = this.#demandersByKey.get(key)?.values().next().value;
    if (demander === undefined) return undefined;
    const tx = runtime.readTx();
    tx.tx.scopeKeyIdentity = demander;
    try {
      const instance = runtime.getCellFromLink(
        {
          space: this.#options.space,
          id: root.id as URI,
          scope,
          path: [],
        },
        undefined,
        tx,
      );
      await instance.sync();
      const owner = getMetaLink(instance, "result");
      if (owner === undefined || owner.space !== this.#options.space) {
        return undefined;
      }
      return { id: owner.id, scope: owner.scope };
    } catch {
      // The structure load of the root itself reports what cannot be read.
      return undefined;
    }
  }

  /**
   * Bring every root document this pass's structure loads will read into the
   * serving replica, in one pull.
   *
   * The pass's structure loads are sequential — each root's traversal may
   * START a piece, and a start's writes belong to the wave that asked for it
   * — and each begins by syncing the root document it was handed, and, where
   * a scoped demand reads meta-less, the space instance it falls back to.
   * Awaiting them one at a time puts each of those syncs in a
   * `session.watch.add` of its own, so a pass over a board's roots costs a
   * round trip per root inside the wave's settle. Issued together, the
   * replica's refresh queue coalesces them into one add, and the traversals
   * that follow find their documents already held.
   *
   * What this changes is when the pass waits, not how it decides: the
   * addresses are the ones a load syncs, through the same session and under
   * the same identity, and a root whose sync fails is left to its own
   * traversal to report. One address is taken more often than a load takes
   * it. A load syncs a scoped root's space instance only when the scoped read
   * finds no pattern pointer and starts nothing, which the pull cannot know
   * in advance, so it takes that instance for every scoped root, and a scoped
   * root whose own instance resolves gains one watch its load would not have
   * added. That shape is uncommon — piece structure lives on the space
   * instance, so a scoped instance normally reads meta-less and falls back —
   * and not taking the fallback would leave it a sequential round trip for
   * every scoped root that does fall back.
   *
   * The skips restate the pass's own — a terminal park and an id class that
   * never owns a piece — and only the coalescing rests on their agreeing. A
   * root this pulls that the pass then skips is one a client demands either
   * way, and a root this misses is one its traversal fetches as it always
   * did.
   *
   * The roots of `parked`, which this pass parked as plain without a load,
   * are pulled too: the sync is the one step of the load that is not about
   * finding a piece, and it is what puts a demanded document in the
   * replica, where a later read of it that does not sync finds it. A parked
   * root has no traversal to sync it again, so one whose sync rejects, and
   * that no commit re-armed meanwhile, is taken out of its park and added to
   * `rootKeys`, owed a load: this pass loads it, and its traversal's sync
   * and failure arm then treat it as any other root's.
   */
  async #loadStructureRootDocs(
    runtime: Runtime,
    rootKeys: Map<string, { id: string; scope: CellScope }>,
    parked: ReadonlyMap<string, { id: string; scope: CellScope }>,
  ): Promise<void> {
    const pending: Promise<unknown>[] = [];
    for (const [key, root] of [...rootKeys, ...parked]) {
      if (!parked.has(key) && this.#terminalStructureLoads.has(key)) continue;
      if (neverAPieceRootId(root.id)) continue;
      const scope = root.scope ?? "space";
      // A scoped demand that reads meta-less falls back to the SPACE
      // instance, so both are addresses a load may sync and both belong in
      // the pull. They are one address when the demand is space-scoped.
      const scopes: CellScope[] = scope === "space" ? ["space"] : [
        scope,
        "space",
      ];
      for (const instance of scopes) {
        const cell = runtime.getCellFromLink({
          space: this.#options.space,
          id: root.id as URI,
          scope: instance,
          path: [],
        });
        // A sync that rejects is not this pass's to report: the root's own
        // traversal issues the same sync a moment later and its failure arm
        // counts and logs what went wrong. A parked root is loaded for that.
        pending.push(
          cell.sync().catch(() => {
            if (!parked.has(key) || !this.#terminalStructureLoads.has(key)) {
              return;
            }
            this.#terminalStructureLoads.delete(key);
            this.#pendingStructureLoads.add(key);
            rootKeys.set(key, root);
          }),
        );
      }
    }
    if (pending.length === 0) return;
    this.#options.stats.demand.structureRootsPreloaded += pending.length;
    await Promise.all(pending);
  }

  /** (d′) — flag 6's index (root id → the registry keys whose
   * id segment is that root, and resolved-root → keys), so `#demandersFor`
   * is a lookup instead of a full key scan per action run (with the
   * closure as keys the scan would be O(closure) twice per pass). */
  readonly #keysByRootId = new Map<string, Set<string>>();

  readonly #keysByResolvedRoot = new Map<string, Set<string>>();

  /** The roots of the pieces the structure load's walk found enclosing each
   * owning piece this tenure (`EnsurePieceOptions.onSourceRoot`). A walk runs
   * only while the owning piece is not running, so an owning piece started
   * some other way, by an event or by an enclosing piece demanded itself,
   * has none recorded. It only grows within a tenure, and is not checked
   * against a graph a pattern update rebuilds. */
  readonly #enclosingRootsByOwningRoot = new Map<string, Set<string>>();

  /** The roots of `#enclosingRootsByOwningRoot` each demanded key is indexed
   * under, for the key's owning piece, each also indexed in
   * `#keysByResolvedRoot`: the runs of an enclosing piece, and of every piece
   * nested in it, are supplied the key's demanders, as a demand of that piece
   * itself would supply them, and a failed start commit of it parks the key. */
  readonly #enclosingRootsByDemandKey = new Map<string, Set<string>>();

  #indexDemandKey(key: string, id: string): void {
    let keys = this.#keysByRootId.get(id);
    if (keys === undefined) {
      keys = new Set();
      this.#keysByRootId.set(id, keys);
    }
    keys.add(key);
    this.#demandRegistryChanged();
  }

  #indexResolvedRoot(key: string, rootId: string): void {
    let keys = this.#keysByResolvedRoot.get(rootId);
    if (keys === undefined) {
      keys = new Set();
      this.#keysByResolvedRoot.set(rootId, keys);
    }
    keys.add(key);
    this.#demandRegistryChanged();
  }

  /**
   * Forgets the demanders `#recordedDemandersByRoot` holds, for a change to
   * `#demandersByKey`, `#keysByRootId` or `#keysByResolvedRoot`.
   */
  #demandRegistryChanged(): void {
    // The demand pass calls this once for each pair it enters or retires, and
    // a clear allocates a new table even for an empty map.
    if (this.#recordedDemandersByRoot.size > 0) {
      this.#recordedDemandersByRoot.clear();
    }
  }

  /**
   * Records `enclosingId`, the root of a piece the walk found enclosing the
   * piece at `ownerId`, under that piece and under every piece already
   * recorded as enclosed by it, and indexes under it every key resolving to
   * one of those pieces.
   */
  #noteEnclosingRoot(
    runtime: Runtime,
    ownerId: string,
    enclosingId: string,
  ): void {
    const enclosed = [ownerId];
    for (const [owningRootId, enclosing] of this.#enclosingRootsByOwningRoot) {
      if (enclosing.has(ownerId)) enclosed.push(owningRootId);
    }
    let indexed = false;
    for (const owningRootId of enclosed) {
      let enclosing = this.#enclosingRootsByOwningRoot.get(owningRootId);
      if (enclosing === undefined) {
        enclosing = new Set();
        this.#enclosingRootsByOwningRoot.set(owningRootId, enclosing);
      }
      enclosing.add(enclosingId);
      const keys = new Set([
        ...(this.#keysByRootId.get(owningRootId) ?? []),
        ...(this.#keysByResolvedRoot.get(owningRootId) ?? []),
      ]);
      for (const key of keys) {
        if (this.#pieceRootOfKey(key) !== owningRootId) continue;
        indexed = this.#indexEnclosingRoot(key, enclosingId) || indexed;
      }
    }
    if (indexed) {
      runtime.scheduler.invalidateActionsForDemandRoots([enclosingId]);
    }
  }

  /** The owning piece root `key` resolves to: the one its structure load
   * recorded, or the key's own id. */
  #pieceRootOfKey(key: string): string {
    return this.#pieceRootByDemandKey.get(key) ??
      key.slice(key.indexOf("\0") + 1);
  }

  /**
   * Indexes `key` under every enclosing root recorded for `owningRootId`, the
   * piece the key resolves to.
   */
  #indexKeyUnderEnclosing(
    runtime: Runtime,
    key: string,
    owningRootId: string,
  ): void {
    // TODO(danfuzz): Index the key under the pieces enclosing an owning piece
    // that started without a walk, once those are known without one; until
    // then such a key is parked by no enclosing piece's failed start commit.
    // `space-server-enclosing-start.test.ts` pins it.
    const indexed = [
      ...this.#enclosingRootsByOwningRoot.get(owningRootId) ?? [],
    ]
      .filter((id) => this.#indexEnclosingRoot(key, id));
    if (indexed.length > 0) {
      runtime.scheduler.invalidateActionsForDemandRoots(indexed);
    }
  }

  /**
   * Indexes `key` under `rootId`, the root of a piece enclosing the key's
   * owning piece, in `#keysByResolvedRoot`. Returns whether it was not
   * indexed there already.
   */
  #indexEnclosingRoot(key: string, rootId: string): boolean {
    let roots = this.#enclosingRootsByDemandKey.get(key);
    if (roots === undefined) {
      roots = new Set();
      this.#enclosingRootsByDemandKey.set(key, roots);
    }
    if (roots.has(rootId)) return false;
    roots.add(rootId);
    this.#indexResolvedRoot(key, rootId);
    return true;
  }

  #unindexDemandKey(key: string): void {
    const id = key.slice(key.indexOf("\0") + 1);
    const keys = this.#keysByRootId.get(id);
    if (keys !== undefined) {
      keys.delete(key);
      if (keys.size === 0) {
        this.#keysByRootId.delete(id);
        this.#retireSeedingIfUnnamed(id);
      }
    }
    const resolvedRoots = [
      this.#pieceRootByDemandKey.get(key),
      ...(this.#enclosingRootsByDemandKey.get(key) ?? []),
    ];
    this.#enclosingRootsByDemandKey.delete(key);
    for (const resolved of resolvedRoots) {
      if (resolved === undefined) continue;
      const rkeys = this.#keysByResolvedRoot.get(resolved);
      if (rkeys !== undefined) {
        rkeys.delete(key);
        if (rkeys.size === 0) {
          this.#keysByResolvedRoot.delete(resolved);
          this.#retireSeedingIfUnnamed(resolved);
        }
      }
    }
  }

  /**
   * Retires what the arrival seed holds for the piece at `rootId`, the pairs
   * it seeded and the cells it passed over, once no demand key names the
   * piece, either directly or through a key that resolves to it. While one
   * key still names it, a demander whose view reaches a passed-over cell is
   * still owed that cell's seed.
   */
  #retireSeedingIfUnnamed(rootId: string): void {
    if (
      this.#keysByRootId.has(rootId) || this.#keysByResolvedRoot.has(rootId)
    ) return;
    this.#seededDemanders.delete(rootId);
    this.#forgetPassedOver(rootId);
  }

  /**
   * Records `cells`, each `${scope}\0${doc id}`, the owned cells the arrival
   * seed of the piece at `rootId` passed over for a demander not reaching
   * them, so a demander whose instance of one enters its demand later has
   * the seed run again for it.
   */
  #notePassedOver(rootId: string, cells: ReadonlySet<string>): void {
    if (cells.size === 0) return;
    let held = this.#passedOverByRoot.get(rootId);
    if (held === undefined) {
      held = new Set();
      this.#passedOverByRoot.set(rootId, held);
    }
    for (const cell of cells) {
      held.add(cell);
      let roots = this.#passedOverOwnedCells.get(cell);
      if (roots === undefined) {
        roots = new Set();
        this.#passedOverOwnedCells.set(cell, roots);
      }
      roots.add(rootId);
    }
  }

  /** Drops what `#notePassedOver` recorded for the piece at `rootId`. */
  #forgetPassedOver(rootId: string): void {
    const cells = this.#passedOverByRoot.get(rootId);
    if (cells === undefined) return;
    this.#passedOverByRoot.delete(rootId);
    for (const cell of cells) {
      const roots = this.#passedOverOwnedCells.get(cell);
      if (roots === undefined) continue;
      roots.delete(rootId);
      if (roots.size === 0) this.#passedOverOwnedCells.delete(cell);
    }
  }

  /**
   * Helper for `#loadDemandedStructure()`, which says whether a session's
   * `row` makes its key a root, and why. It is a `"demand"` root when the
   * row's session watches the instance as a root, or was sent one of a
   * piece's values, as a piece reached only through a data link is (design
   * §2.8 flag 4), which starts for the session that demands its values as
   * one it watches does.
   *
   * A `computed:` document a session was sent is a root on that ground only
   * while it holds no value and no node here writes it: a stopped piece left
   * it unwritten, and only a run of the piece can answer the read. Such a
   * root is a `"read"` root: the piece runs until it has written what the
   * read reached, and is released then (`#releaseReadStarts()`). One that
   * holds a value is the store's to serve, and one a node here writes is
   * written once entering the key makes the node demanded, so neither is a
   * root (serving-loop.md §1, "A computed document a demand names").
   */
  #rowRootReason(
    runtime: Runtime,
    row: Readonly<DemandedInstanceRow>,
  ): "demand" | "read" | undefined {
    if (row.root) return "demand";
    if (row.piece !== true) return undefined;
    if (!isComputedId(row.id)) return "demand";
    if (
      row.valueless !== true ||
      runtime.scheduler.hasWriterOf({
        space: this.#options.space,
        id: row.id,
        scope: row.scope,
      })
    ) return undefined;
    return "read";
  }

  /**
   * Helper for `#loadDemandedStructure()`, which releases the pieces the
   * structure loads of a pass started for read roots, `batch`, by key, once
   * each has settled (`Runtime.settledFor()`): its derivations have run, and
   * so has the async work its builtins began, a fetch's answer and what it
   * derives included, which the runtime's idle does not wait for. The store
   * then holds what the read reached. Each is released only where every start
   * of it answered a read (`Runner.releaseReadStart()`), so a piece another
   * root, an event or an enclosing pattern has asked for since keeps running.
   * Nothing is released for a key that a demand other than a read has made a
   * root since. The pieces of one batch are released together, once all of
   * them have settled, so the document release each asks for is one pass, not
   * one for each piece. A park ends the wait, with the tenure's runtime.
   */
  #releaseReadStarts(
    runtime: Runtime,
    batch: ReadonlyMap<string, readonly OwningRootAddress[]>,
  ): void {
    const signal = this.#structureLoadAbort.signal;
    const cells = new Map(
      [...batch].map(([key, roots]) => [
        key,
        roots.map((root) => runtime.getCellFromLink({ ...root, path: [] })),
      ]),
    );
    Promise.all(
      [...cells.values()].flat().map((cell) =>
        runtime.settledFor(cell, signal)
      ),
    ).then(() => {
      if (signal.aborted || !this.#active || this.#runtime !== runtime) return;
      for (const [key, pieces] of cells) {
        if (
          this.#demandRootAddresses.has(key) && !this.#readRootKeys.has(key)
        ) continue;
        for (const piece of pieces) runtime.runner.releaseReadStart(piece);
      }
    }).catch((error) => {
      logger.warn("read-release-failed", () => [
        "releasing the pieces a demand pass started for reads failed:",
        error,
      ]);
    });
  }

  /** Whether some client session demands `key`, or it is warm demand. */
  #isDemandKey(key: string): boolean {
    return this.#demandMirror.rowsFor(key) !== undefined ||
      this.#warmDemandKeys.has(key);
  }

  /**
   * Helper for `#loadDemandedStructure()`, which retires a DEPARTED key: its
   * registry entry and demanding pairs, its structure-load state, and the
   * standing root status of its writers (1→0, bracketed).
   */
  #retireDemandKey(runtime: Runtime, key: string): void {
    this.#demandedPairCount -= this.#demandersByKey.get(key)?.size ?? 0;
    this.#demandersByKey.delete(key);
    this.#demandedRoots.delete(key);
    this.#readRootKeys.delete(key);
    this.#unindexDemandKey(key);
    this.#demandRegistryChanged();
    this.#pieceRootByDemandKey.delete(key);
    this.#pieceRootAddressByDemandKey.delete(key);
    this.#pendingStructureLoads.delete(key);
    this.#terminalStructureLoads.delete(key);
    this.#rearmedAwaitingSettle.delete(key);
    this.#rearmSeqsUnderRetry.delete(key);
    this.#rearmSeqsAwaitingFollow.delete(key);
    this.#currency?.forget(key);
    // The stuck-streak entry retires with the rest of the per-key load
    // state: a departed root's streak would otherwise linger for the space's
    // whole life, and a later re-demand of the same key would resume an
    // obsolete streak instead of starting a fresh episode.
    this.#structureLoadDeferralStreaks.delete(key);
    const sep = key.indexOf("\0");
    runtime.scheduler.leaveDemandedEntity({
      space: this.#options.space,
      id: key.slice(sep + 1),
      scope: scopeOfScopeKey(key.slice(0, sep)) as CellScope,
    });
  }

  /** Track one root's consecutive-deferral streak and surface the
   * STUCK crossing (OW46): count `stats.structureLoadStuck` once at
   * `STRUCTURE_LOAD_STUCK_AFTER`, and WARN there and at each doubling
   * of the streak (8, 16, 32, …) so a forever-parked root keeps
   * showing up without per-cycle log spam. The streak is cleared by
   * the resolution arms (started / terminal / never-a-piece) and by
   * demand departure, never here. */
  #noteStructureLoadDeferral(
    key: string,
    rootId: string,
    reason: string | undefined,
    stats: { structureLoadStuck: number },
  ): void {
    const streak = (this.#structureLoadDeferralStreaks.get(key) ?? 0) + 1;
    this.#structureLoadDeferralStreaks.set(key, streak);
    if (streak < STRUCTURE_LOAD_STUCK_AFTER) return;
    if (streak === STRUCTURE_LOAD_STUCK_AFTER) {
      stats.structureLoadStuck += 1;
    }
    // Log at the crossing and at each doubling (power-of-two streaks).
    if ((streak & (streak - 1)) === 0) {
      logger.warn("structure-load-stuck", () => [
        `demanded root ${rootId} in ${this.#options.space} has deferred ` +
        `its structure load ${streak} consecutive cycles ` +
        `(${reason ?? "unclassified"}): the piece cannot start and the ` +
        "space serves nothing for it — a forever-park unless the " +
        "missing docs arrive (verification-coverage.md OW46; the " +
        "home-profile program-write-loss shape)",
      ]);
    }
  }

  /** Track one blocking key's consecutive PRE-QUEUE drain deferrals
   * (the arrival-order barrier's arms) and surface the STUCK crossing:
   * count `stats.events.preQueueDeferralStuck` once at
   * `EVENT_PREQUEUE_STUCK_AFTER`, and WARN there and at each doubling of
   * the streak — the same discipline as `#noteStructureLoadDeferral`.
   * The streak clears when the key passes its arm's check. */
  #notePreQueueDeferral(key: string, describe: () => string): void {
    const streak = (this.#preQueueDeferralStreaks.get(key) ?? 0) + 1;
    this.#preQueueDeferralStreaks.set(key, streak);
    if (streak < EVENT_PREQUEUE_STUCK_AFTER) return;
    if (streak === EVENT_PREQUEUE_STUCK_AFTER) {
      this.#options.stats.events.preQueueDeferralStuck += 1;
    }
    if ((streak & (streak - 1)) === 0) {
      logger.warn("event-prequeue-stuck", () => [
        `${describe()} has deferred the drain's arrival-order barrier ` +
        `${streak} consecutive passes in ${this.#options.space}: every ` +
        "later-arrived event waits behind it (verification-coverage.md " +
        "OW45 arm B; the order-preserving hardening — a notice in " +
        "arrival position — is the row's owed follow-up)",
      ]);
    }
  }

  /** One structure-load attempt for a demanded root (stage P2-F): the
   * demanded INSTANCE is tried first (a scoped result doc may carry
   * its own per-instance pattern pointer), and a scoped no-meta miss
   * falls back to the SPACE instance — piece structure is shared (one
   * graph; instances are data slots, scopes.md §2), so a scoped demand
   * on a shared-structure piece must load through the broad slot
   * rather than churn forever on its meta-less instance doc. The owning
   * piece's origin is followed before its first start in this tenure
   * (§3e): the serving runtime is the opener of every piece it serves. A
   * start the follow is still owed is declined (`origin-pending`), left
   * pending for the cycle after the follow runs.
   *
   * The pieces that enclose the owning piece start first, found as a
   * client's open finds them (`startWithInputSources()`): the instance whose
   * graph sets it up as a nested node, that instance's own enclosing
   * instance, and so on (`EnsurePieceOptions.enclosingSourcesOnly`). A demand
   * can reach a nested instance's documents without reaching any of its
   * enclosing instance's that would start it, and a nested instance running
   * alone runs its handlers against inputs nothing in the runtime derives.
   * A nested node of an enclosing piece's graph then runs as that graph's
   * child, where an open starts it in its own right; an instance a builtin
   * builds starts in its own right after the piece that built it. An enclosing
   * piece that does not start holds the owning piece back with it, its verdict
   * standing for the owning piece's, and an error starting it or reading the
   * links that name it is the owning piece's error
   * (`EnsurePieceOptions.sourcesRequired`), so the pass retries, parks and
   * reports it as it does the owning piece's own. The roots the walk finds are
   * reported through `onSourceRoot`. With `forRead`, each piece the walk
   * starts is started as a read's start (`EnsurePieceOptions.forRead`). */
  async #attemptStructureLoad(
    runtime: Runtime,
    root: { id: string; scope?: string },
    onOwningRoot: (root: OwningRootAddress) => void,
    onSourceRoot: (root: OwningRootAddress, owner: OwningRootAddress) => void,
    forRead = false,
  ): Promise<StructureLoadAttempt> {
    const scope = root.scope ?? "space";
    const termini: OwningRootAddress[] = [];
    const admitStart = (owning: OwningRootAddress) =>
      !this.#failedStartRoots.has(owning.id);
    // TODO(danfuzz): Start a demanded row as the child of the `map` that
    // builds it, once the walk can name that `map`, and index its keys under
    // the pieces enclosing the `map`'s callback; until then a row starts in its
    // own right after the piece that built it, outlives that piece, and its
    // keys are indexed under the callback's piece alone.
    // `space-server-enclosing-start.test.ts` pins it.
    const enclosingFirst = {
      startInputSources: true,
      enclosingSourcesOnly: true,
      sourcesRequired: true,
      onSourceRoot,
      ...(forRead && { forRead: true }),
    };
    const verdict = await ensurePieceRunningVerdict(runtime, {
      space: this.#options.space,
      id: root.id as never,
      scope: scope as never,
      path: [],
    }, {
      propagateErrors: true,
      signal: this.#structureLoadAbort.signal,
      onOwningRoot,
      admitStart,
      originFollowed: this.#originFollowed,
      ...enclosingFirst,
    });
    if (verdict.root !== undefined) termini.push(verdict.root);
    if (
      verdict.started || scope === "space" ||
      verdict.reason !== "no-pattern-meta"
    ) {
      return { verdict, termini };
    }
    const spaceVerdict = await ensurePieceRunningVerdict(runtime, {
      space: this.#options.space,
      id: root.id as never,
      scope: "space",
      path: [],
    }, {
      propagateErrors: true,
      signal: this.#structureLoadAbort.signal,
      onOwningRoot,
      admitStart,
      originFollowed: this.#originFollowed,
      ...enclosingFirst,
    });
    if (spaceVerdict.root !== undefined) termini.push(spaceVerdict.root);
    // Merge observed docs: the re-arm must watch both instances' reads.
    for (const id of verdict.observedDocIds) {
      if (!spaceVerdict.observedDocIds.includes(id)) {
        spaceVerdict.observedDocIds.push(id);
      }
    }
    for (const doc of verdict.observedDocs) spaceVerdict.observedDocs.push(doc);
    return { verdict: spaceVerdict, termini };
  }

  /**
   * Re-read the owning chain and scoped fallback before a terminal decision,
   * unless the engine answers for them first.
   *
   * The traversal syncs each address before reading its metadata, which is
   * what makes the re-ask worth avoiding. This tenure runs beside the engine
   * its replica syncs from, so a pattern pointer the engine holds at none of
   * `attempt`'s termini is one no traversal can read at them either: the
   * attempt's own verdict stands, and the terminal park that follows is
   * re-armed by a commit touching an observed doc exactly as it would have
   * been. A pointer the engine does hold means the replica read behind it,
   * and the re-ask is what picks it up.
   */
  #confirmNoPatternMeta(
    runtime: Runtime,
    root: { id: string; scope?: string },
    attempt: StructureLoadAttempt,
    onOwningRoot: (root: OwningRootAddress) => void,
    onSourceRoot: (root: OwningRootAddress, owner: OwningRootAddress) => void,
    forRead: boolean,
  ): Promise<StructureLoadAttempt> {
    if (this.#enginePatternIdentityAbsent(runtime, attempt.termini)) {
      this.#options.stats.structureLoadConfirmationsSkipped += 1;
      return Promise.resolve(attempt);
    }
    return this.#attemptStructureLoad(
      runtime,
      root,
      onOwningRoot,
      onSourceRoot,
      forRead,
    );
  }

  /**
   * Whether the engine holds no pattern pointer at any of `termini`.
   *
   * The engine is read at the instance the serving replica itself resolves
   * `scope` to — the manager's own session identity, which is what an
   * unstamped structure-load read keys by — because a document read under
   * another instance answers a different question. Anything this tenure
   * cannot address that way reads as `false`: a terminus in a foreign space
   * or a database already closed. So does a pointer the engine holds. The
   * caller's other arm is the conservative one, and everything it cannot
   * settle belongs there.
   */
  #enginePatternIdentityAbsent(
    runtime: Runtime,
    termini: readonly OwningRootAddress[],
  ): boolean {
    const { engine, space } = this.#options;
    if (termini.length === 0 || !engine.database.open) return false;
    const identity = runtime.storageManager.scopeKeyIdentity();
    for (const terminus of termini) {
      if (terminus.space !== space) return false;
      const document = Engine.read(engine, {
        id: terminus.id as never,
        scopeKey: resolveScopeKey(terminus.scope, identity),
      });
      if (
        document !== null &&
        asPatternIdentityRef(document.patternIdentity) !== undefined
      ) {
        return false;
      }
    }
    return true;
  }

  /**
   * The LT1 leftover PURGE (stage C build W3, (α1); events.md §4's RULED
   * sentence: "the serving loop purges unrun in-process leftovers at the
   * flush deadline"): synchronously at the deadline decision — before the
   * scheduler's next turn — every scheduler-QUEUED event that is an LT1
   * same-space in-process copy (`served !== undefined &&
   * served.streamEntry === undefined`; a plain in-process event on the
   * serving runtime carries no `served` and is never purged; the drain's
   * copies carry a `streamEntry`) and has not started running is removed.
   * No notice lands on its durable entry (the copy carries no failure
   * hook and no commit callback — it could never mark), the entry stays
   * pending in the store, and the next drain delivers it ONCE with a
   * `streamEntry`. A copy already RUNNING at the deadline is out of the
   * queue's reach; `seal()`'s late-seal refusal (α1b) catches it when it
   * completes outside this wave. Counted `events.lt1LeftoversPurged`.
   */
  #purgeLt1Leftovers(runtime: Runtime): void {
    const purged = runtime.scheduler.purgeQueuedEvents(
      (event) =>
        event.served !== undefined && event.served.streamEntry === undefined,
      "LT1 in-process leftover purged at the flush deadline: its durable " +
        "entry is the truth and the next drain delivers it with a " +
        "streamEntry (events.md §4)",
    );
    if (purged > 0) {
      this.#options.stats.events.lt1LeftoversPurged += purged;
      logger.debug?.("lt1-leftovers-purged", () => [
        `space ${this.#options.space}: purged ${purged} LT1 in-process ` +
        "leftover(s) at the flush deadline; the drain delivers them",
      ]);
    }
  }

  /**
   * Helper for `#serveWave()`, which clamps `head` below every input the
   * serving scheduler cannot have run yet however quiet it is: foreign
   * novelty the replica still shadows behind one of this loop's own parked
   * commits, an event entry the drain could not queue, an input that
   * re-armed a terminal root whose retry has not run, and every input above
   * the watermark while a root is held, or a running piece is stale, through
   * what is upstream of it. `recordable` is the head without that last
   * clamp: the inputs the pieces that ran are derived through. Returns the
   * floor and
   * the head after the shadow clamp alone as well, which `watermarkClamped`
   * reads.
   */
  #visibleInputHead(
    runtime: Runtime,
    head: number,
  ): {
    shadowFloor: number | undefined;
    shadowVisible: number;
    visible: number;
    recordable: number;
  } {
    const shadowFloor = runtime.storageManager
      .open(this.#options.space).replica.unappliedForeignSeqFloor?.();
    const shadowVisible = shadowFloor === undefined
      ? head
      : Math.min(head, shadowFloor - 1);
    // A settled scheduler has not processed an entry the drain could not
    // queue. Its later frame application alone cannot establish coverage.
    const eventVisible = this.#eventVisibilityFloor === undefined
      ? shadowVisible
      : Math.min(shadowVisible, this.#eventVisibilityFloor - 1);
    // A root the shadow floor defers keeps its re-arming input uncovered
    // even when that input sits below the floor.
    const recordable = Math.min(
      eventVisible,
      minOf(
        [
          ...this.#rearmedAwaitingSettle.values(),
          ...this.#rearmSeqsAwaitingFollow.values(),
        ].map((seq) => seq - 1),
      ),
    );
    // A root held, or a running piece that is stale, through what is
    // upstream of it is not derived through any input above the watermark
    // until the pieces upstream have run and it was judged again. The
    // pieces that did run are derived through `recordable` all the same,
    // which is what their records are taken as of.
    const visible = this.#currency?.staleUpstream === true
      ? Math.min(recordable, this.#watermark)
      : recordable;
    return { shadowFloor, shadowVisible, visible, recordable };
  }

  /**
   * Helper for `#serveWave()`, which reports whether a terminal root that a
   * commit re-armed has a retry to start at the settle's next completed
   * frame barrier: a settle does not end quiescent while one does. Frame
   * application makes the re-arming metadata readable, so a root re-armed
   * while the replica shadows foreign novelty waits for a later cycle, and
   * `#visibleInputHead()` keeps W below the input that re-armed it
   * meanwhile.
   */
  #rearmPending(runtime: Runtime): boolean {
    return this.#rearmedAwaitingSettle.size > 0 &&
      runtime.storageManager.open(this.#options.space).replica
          .unappliedForeignSeqFloor?.() === undefined;
  }

  /**
   * Helper for `#loadDemandedStructure()`, which parks the space-scoped root
   * `key` that a judgment found to be a document a structure load starts no
   * piece from, as that load would park it: terminal, watching the document
   * alone, so that any commit to the document, by a client or by another
   * serving loop, re-arms the load. The load reads the same document through
   * the replica, finds no back-link to follow and no pattern pointer, and
   * parks it watching that document alone. A commit to the document
   * admitted since the pass opened `changedDocs` may postdate what the
   * judgment read, and leaves the root in `rootKeys` to be loaded.
   *
   * @returns The root parked, whose document the pass still pulls into the
   * replica (`#loadStructureRootDocs()`), or `undefined` where it was left
   * to be loaded.
   */
  #parkPlainRoot(
    key: string,
    rootKeys: Map<string, { id: string; scope: CellScope }>,
    changedDocs: ReadonlyMap<string, number>,
  ): { id: string; scope: CellScope } | undefined {
    const root = rootKeys.get(key);
    if (root === undefined || changedDocs.has(root.id)) return undefined;
    rootKeys.delete(key);
    this.#demandedRoots.add(key);
    this.#rootsAwaitingFirstLoad.delete(key);
    this.#pendingStructureLoads.delete(key);
    this.#structureLoadDeferralStreaks.delete(key);
    this.#terminalStructureLoads.set(key, new Set([root.id]));
    return root;
  }

  /**
   * Helper for `#loadDemandedStructure()`, which returns the lowest seq of an
   * input a verdict reached over `observedDocIds` during the current pass may
   * have missed: a change to one of them admitted during the pass, by
   * `changedDocs`, or foreign novelty the replica still shadows, which lies at
   * or above its floor. `Infinity` where there is none.
   */
  #lowestMissedInput(
    runtime: Runtime,
    changedDocs: ReadonlyMap<string, number>,
    observedDocIds: readonly string[],
  ): number {
    return Math.min(
      minOf(observedDocIds.map((id) => changedDocs.get(id) ?? Infinity)),
      runtime.storageManager.open(this.#options.space).replica
        .unappliedForeignSeqFloor?.() ?? Infinity,
    );
  }

  /**
   * Helper for the piece-start commit failure observer, which parks every
   * demand key of the piece `actionId` names once its start's commit has
   * failed. The start resolved before the commit settled, so the pass took
   * the keys as started; each parks as a terminal one watching its own
   * document and the piece's result doc, and the piece joins
   * `#failedStartRoots` so a later key does not start it again. A commit to
   * the piece that a wave drained while a pass ran finds no parked key to
   * re-arm, so such a key is re-armed here instead of parked.
   */
  #parkKeysOfFailedStart(runtime: Runtime, actionId: string): void {
    const rootId = actionId.slice(actionId.indexOf("/") + 1);
    const keys = new Set<string>([
      ...(this.#keysByRootId.get(rootId) ?? []),
      ...(this.#keysByResolvedRoot.get(rootId) ?? []),
    ]);
    let parked = false;
    for (const key of keys) {
      this.#pendingStructureLoads.delete(key);
      this.#structureLoadDeferralStreaks.delete(key);
      const watched = [key.slice(key.indexOf("\0") + 1), rootId];
      const changedDocs = this.#structureLoadChangedDocs;
      const invalidatedAt = changedDocs === undefined
        ? Infinity
        : this.#lowestMissedInput(runtime, changedDocs, watched);
      if (invalidatedAt !== Infinity) {
        this.#noteRearmed(key, invalidatedAt);
        this.#pendingStructureRetryWake = true;
        continue;
      }
      this.#terminalStructureLoads.set(key, new Set(watched));
      parked = true;
    }
    if (parked) {
      this.#failedStartRoots.add(rootId);
      logger.info?.("structure-load-start-failed", () => [
        `piece ${rootId}'s start commit failed; its ${keys.size} demanded ` +
        "document(s) parked until a commit touches the piece",
      ]);
    }
  }

  /**
   * Helper for `#serveWave()`, which takes the currency records of the pieces
   * that ran, as the scheduler holds them at this instant
   * (serving-loop.md §3b). `blocked` says the cycle cannot vouch for what it
   * derived, and `asOf` is the input head the settle covered, which is above
   * the visible head while the watermark is held for what is stale upstream,
   * and which the records are taken at where the watermark is not above it.
   * Returns
   * `undefined` where the index is not kept, the cycle is blocked, a run or
   * a seal is still under way, an effect is outstanding, or no piece is due
   * a record.
   */
  #takeCurrencySnapshot(
    runtime: Runtime,
    blocked: boolean,
    asOf: number,
  ): CurrencySnapshot | undefined {
    const currency = this.#currency;
    if (currency !== undefined && blocked && currency.staleUpstream) {
      this.#noteUpstreamRecordBlocked(currency);
    }
    // The runs of this cycle are over, so what they were withdrawn for is
    // known, whether or not a record can be taken.
    if (
      currency !== undefined &&
      runtime.scheduler.unproducedReadsGeneration !== this.#unproducedReadsSeen
    ) {
      this.#unproducedReadsSeen = runtime.scheduler.unproducedReadsGeneration;
      this.#syncCarriedDemand();
    }
    if (currency === undefined || blocked) return undefined;
    // An effect whose result has not landed is one a start re-fires
    // (serving-loop.md §6 step 3), so nothing is vouched for while one is
    // outstanding.
    const settled = runtime.scheduler.isIdle() &&
      this.#pendingWaveSeals === 0 &&
      !runtime.hasAsyncWorkPending && !this.#effectsRetirementOwed &&
      (this.#outbox?.inflightCount ?? 0) === 0;
    // A piece started upstream of something stale is waited on until its
    // record is stored. A cycle that ends where none can be taken does not
    // say when one will be, so the wait ends at the next judgment.
    if (!settled && currency.staleUpstream) {
      this.#noteUpstreamRecordBlocked(currency);
    } else {
      this.#upstreamRecordBlocked = false;
    }
    if (!settled) return undefined;
    // The watermark covers this loop's own commits as well as the inputs
    // below them, and forgets the own ones it covers. A cycle that no input
    // woke, as a viewer's arrival does, settles at the input head of the
    // cycle before it, which may sit below such a commit.
    const snapshot = currency.snapshot(
      runtime,
      Math.max(asOf, this.#watermark),
      this.#ownDerivedSeqs,
    );
    // Taking the snapshot is what finds a run's reads in another space,
    // and what finds them gone, whether or not it leaves a record to store.
    if (
      currency.takeForeignReadsChanged() ||
      this.#carriedDemand?.retryOwed === true
    ) this.#syncCarriedDemand();
    return snapshot;
  }

  /**
   * Helper for `#takeCurrencySnapshot()`, which notes that the cycle ended
   * where no record could be taken while something is stale upstream, and
   * has the next cycle judge again: a piece that ran upstream of it is not
   * waited on for a record nobody can say the time of.
   */
  #noteUpstreamRecordBlocked(currency: StoreCurrency): void {
    if (this.#upstreamRecordBlocked) return;
    this.#upstreamRecordBlocked = true;
    if (!currency.noteIndexChanged()) return;
    this.#pendingCurrencyWake = true;
    this.#feedArrived?.resolve();
  }

  /**
   * Sends each space a run here read the demand that read carries
   * (serving-loop.md §3b), where it changed: the instance read, for each
   * pair demanding in this space that the run was made for
   * (`carriedRowsOf()`). This space is sent, the same way, the instances
   * that keep a root or a running piece of it stale upstream, and those a
   * run here is withdrawn for until their writer produces them
   * (serving-loop.md §1, "A root stale upstream"). A loop whose index mode
   * carries no demand (`StoreCurrency.carriesDemand`) sends none.
   */
  #syncCarriedDemand(): void {
    const currency = this.#currency;
    if (currency === undefined || !currency.carriesDemand) return;
    const reads = [
      ...[...currency.foreignReads.values()].flat(),
      ...currency.upstreamReads,
      // A run withdrawn for an instance of this space that its writer has
      // not produced for the run's viewer demands that instance for them.
      ...(this.#runtime?.scheduler.unproducedReads() ?? []).filter((read) =>
        read.space === this.#options.space
      ),
    ];
    if (reads.length === 0 && this.#carriedDemand?.carries !== true) return;
    this.#carriedDemand ??= new CarriedDemand({
      space: this.#options.space,
      server: this.#options.server,
      serviceIdentity: this.#options.serviceIdentity,
      stats: this.#options.stats,
    });
    this.#carriedDemand.send(
      carriedRowsOf(reads, reads.length === 0 ? [] : this.#demandingPairs()),
    );
  }

  /**
   * Helper for `#loadDemandedStructure()`, which gives up on what is
   * upstream of each held root and each stale running piece for which no
   * piece the judgment of `currency` named can make progress.
   *
   * @returns The demand keys that were held for a reader given up on.
   */
  #releaseStuckUpstream(
    runtime: Runtime,
    currency: StoreCurrency,
  ): Set<string> {
    const released = new Set<string>();
    for (const [reader, producers] of currency.upstreamProducers) {
      if (
        [...producers].some((piece) =>
          this.#producerProgresses(runtime, currency, piece)
        )
      ) continue;
      for (const key of currency.abandonUpstream(reader)) released.add(key);
      logger.info?.("currency-upstream-abandoned", () => [
        `space ${this.#options.space}: gave up on what is upstream of ` +
        `${reader}: ${[...producers].join(", ")}`,
      ]);
    }
    return released;
  }

  /**
   * Helper for `#waitForInput()`, which keeps a root held, or a running
   * piece stale, upstream from outlasting the work that could clear it
   * (serving-loop.md §1, "A root stale upstream"). The hold ends at a
   * judgment, and a judgment follows a change in demand, a stored record or
   * a mark. Where the loop is about to rest with none of those under way,
   * the first such rest has the next cycle judge again, and the second in a
   * row, with the reads that keep it stale unchanged, gives up on all of it:
   * the held roots are loaded as refused ones are, and the watermark moves.
   *
   * @returns Whether a cycle is to run now in place of the rest.
   */
  #releaseStalledUpstream(): boolean {
    const currency = this.#currency;
    const runtime = this.#runtime;
    if (
      currency === undefined || runtime === undefined ||
      !currency.staleUpstream
    ) {
      this.#upstreamStalledRests = 0;
      return false;
    }
    if (
      currency.storing || this.#feed.length > 0 || !this.#nothingOwed() ||
      !runtime.scheduler.isIdleWithPendingCommits() ||
      runtime.hasAsyncWorkPending
    ) {
      // Something is under way, and what it brings may clear the hold.
      this.#upstreamStalledRests = 0;
      return false;
    }
    this.#upstreamStalledRests += 1;
    if (this.#upstreamStalledRests === 1) {
      currency.oweJudgment();
      return true;
    }
    this.#upstreamStalledRests = 0;
    const released = currency.abandonAllUpstream();
    // The rows demanded for what was given up on are withdrawn here: the
    // next demand pass sends them only where it has a root to judge.
    currency.takeUpstreamChanged();
    this.#syncCarriedDemand();
    logger.info?.("currency-upstream-stalled", () => [
      `space ${this.#options.space}: came to rest with something stale ` +
      "upstream and nothing under way; gave up on it, releasing " +
      `${released.length} held root(s)`,
    ]);
    return true;
  }

  /**
   * Whether `piece`, which a judgment named as one to start upstream of
   * something stale, can still change what that judgment found: it was
   * named just now, its root stands as demand and awaits its first load,
   * or it runs here and a record of what it derived is yet to be stored.
   * One whose load ended without a start, and one that ran and was
   * recorded with the reader stale still, cannot.
   */
  #producerProgresses(
    runtime: Runtime,
    currency: StoreCurrency,
    piece: string,
  ): boolean {
    const { named, unrecorded } = currency.producerProgress(piece);
    if (named) return true;
    if (runtime.scheduler.hasNodesUnderDemandRoot(piece)) {
      return unrecorded && !this.#upstreamRecordBlocked;
    }
    const key = `space\0${piece}`;
    return this.#isDemandKey(key) && this.#rootsAwaitingFirstLoad.has(key);
  }

  /**
   * Helper for `#syncCarriedDemand()`, which returns the pairs demanding
   * in this space with the session each is carried for: the pair's own
   * session here, or the origin of a pair another space carried here. A
   * demand carried here with no pair is returned with its origin alone.
   */
  #demandingPairs(): CarriedPair[] {
    if (this.#carriedDemandPairs !== undefined) return this.#carriedDemandPairs;
    const pairs = new Map<string, CarriedPair>();
    for (const key of this.#demandMirror.keys()) {
      for (const row of this.#demandMirror.rowsFor(key)?.values() ?? []) {
        const { principal, sessionId } = row.identity ?? {};
        if (principal === undefined || sessionId === undefined) {
          // A row another space carried here for an actor who may not read
          // this space names no pair, and is carried on for its origin: a
          // read made for everyone was made for it too.
          if (row.origin === undefined) continue;
          const originKey = `\0${row.origin.space}\0${row.origin.sessionId}`;
          if (!pairs.has(originKey)) {
            pairs.set(originKey, { origin: row.origin });
          }
          continue;
        }
        const identity = { principal, sessionId } as ScopeKeyIdentity;
        const pairKey = demanderPairKey(identity);
        if (pairs.has(pairKey)) continue;
        pairs.set(pairKey, {
          ...identity,
          origin: row.origin ?? { space: this.#options.space, sessionId },
        });
      }
    }
    this.#carriedDemandPairs = [...pairs.values()];
    return this.#carriedDemandPairs;
  }

  /**
   * Re-arms the root `key`, parked terminal or left unloaded because the
   * store could serve it, for a retry after frame application, keeping the
   * lowest seq of an input that may have re-armed it.
   */
  #noteRearmed(key: string, seq: number): void {
    const known = this.#rearmedAwaitingSettle.get(key);
    if (known === undefined || seq < known) {
      this.#rearmedAwaitingSettle.set(key, seq);
    }
  }

  /**
   * Helper for `#serveWave()`, which reads the clock the flush deadline is
   * measured on.
   */
  #flushDeadlineNow(): number {
    return this.#options.policy?.flushDeadlineNow?.() ?? Date.now();
  }

  /** The base deadline and, where one is set, the cap the deadline grows to. */
  #flushDeadlineBounds(): { base: number; max: number | undefined } {
    const base = this.#options.policy?.flushDeadlineMs ??
      DEFAULT_FLUSH_DEADLINE_MS;
    const max = this.#options.policy?.flushDeadlineMaxMs;
    return { base, max: max === undefined || max <= base ? undefined : max };
  }

  /**
   * The deadline this settle takes: the base, or the length the cut settles
   * before it grew it to, under the cap. A burst's first consequence is
   * visible within the base; the cascade behind it is cut less often as it
   * goes, so fewer partial waves fan out to the sessions, and an event that
   * arrives while a longer settle runs is drained into the same wave.
   */
  #settleDeadlineMs(): number {
    const { base, max } = this.#flushDeadlineBounds();
    const grown = this.#grownFlushDeadlineMs;
    if (max === undefined || grown === undefined) return base;
    return Math.min(grown, max);
  }

  /**
   * Doubles the next settle's deadline, under the cap, after a settle the
   * deadline cut, and returns it to the base after one that reached
   * quiescence.
   */
  #noteSettleEnded(exhausted: boolean): void {
    this.#options.policy?.onSettleEnded?.(exhausted);
    if (!exhausted) {
      this.#grownFlushDeadlineMs = undefined;
      return;
    }
    const { base, max } = this.#flushDeadlineBounds();
    if (max === undefined) return;
    this.#grownFlushDeadlineMs = Math.min(
      max,
      (this.#grownFlushDeadlineMs ?? base) * 2,
    );
  }

  /**
   * The tenure's space-root ensure (OW45 arm-B server-ensure stage 1;
   * design PR #6209 §1/§4): make sure the space's default pattern
   * EXISTS and is FRESH — the client-era duties 1 and 2, no start (the
   * serving loop starts pieces on demand; the runnability-repair pair
   * stays client-side until stage 2 moves it — the recorded stage-2
   * gate).
   *
   * The exception is a space whose genesis reservation names no source:
   * its creator places the root, so until a root is linked the ensure
   * creates nothing and reports `awaiting-creator`, and the space serves
   * with no root.
   *
   * Identity, per the design's §4(b): the space's ACL OWNER, resolved
   * through the memory server's ruled service-identity ACL read
   * (`resolveSpaceOwner`) — self-owned = the space's own home. The
   * creation transaction stamps `bookkeeping` (the §3d sanctioned
   * internal kind) AND attaches the owner-resolved trust snapshot, so
   * durable labels a schema mints resolve against the OWNER — never
   * the ambient service snapshot (the OW59 Q3 caveat's named
   * follow-up). A space with NO resolvable owner is SKIPPED
   * fail-closed: counted, warned, retried next tenure — never the
   * service DID as fallback (OW53's shape;
   * `homeSpacePrincipalFor`'s posture).
   *
   * Failures are counted and cleared for the tenure (the next
   * activation retries): the ensure must never park or spin the loop —
   * a space whose root cannot materialize still serves what it has.
   * A client that starts roots creates one itself when it finds none.
   * A client that replicates views creates none from a system source:
   * it waits for this ensure to link the root, and so waits through a
   * failed one until a later activation succeeds.
   */
  async #ensureSpaceRoot(runtime: Runtime): Promise<void> {
    const { engine, space, server } = this.#options;
    const stats = this.#options.stats.rootEnsure;
    try {
      // Inside the try like everything else the ensure does: the loop
      // must never park over the ensure — a thrown ACL read is a
      // counted failure, not a tenure-ending one.
      const owner = server.resolveSpaceOwner(engine, space);
      if (owner === undefined) {
        stats.skippedNoOwner += 1;
        this.#options.onRootEnsure?.("skipped-no-owner");
        this.#rootEnsureAwaitingOwner = true;
        // Once per tenure (F6): the first skip is the expected
        // fresh-space boot order (activation precedes the genesis ACL;
        // the ACL's admission re-arms this ensure) — informative once,
        // spam at 1:1 with re-arms on a permanently-ownerless space.
        if (!this.#rootEnsureNoOwnerWarned) {
          this.#rootEnsureNoOwnerWarned = true;
          logger.warn("space-root-ensure-no-owner", () => [
            `space ${space}: no concrete ACL owner resolves; the root ` +
            "ensure is SKIPPED fail-closed (never the service DID — " +
            "OW53's shape) and re-arms when a commit touches the ACL " +
            "doc. Expected once on a fresh space's first activation " +
            "(the genesis ACL lands moments later); repeated re-skips " +
            "are counted in rootEnsure.skippedNoOwner without further " +
            "warns.",
          ]);
        }
        return;
      }
      const deadlineMs = this.#options.policy?.rootEnsureDeadlineMs ??
        DEFAULT_ROOT_ENSURE_DEADLINE_MS;
      const result = await ensureSpaceRootPattern(runtime, space, {
        // The ACL-derived home predicate: self-owned, and declaring no
        // kind. The client's `space === runtime.userIdentityDID` is WRONG
        // here, since a serving runtime's userIdentityDID is the SERVICE
        // DID; and a self-owned space declaring a kind is not a home but a
        // space that owns itself, a profile among them
        // (docs/specs/profile-delegation.md).
        isHomeSpace: owner === space && readSpaceKind(engine) === undefined,
        genesisRoot: readGenesisRoot(engine),
        stampCreationTx: (tx) => {
          runtime.stampServerRun(tx, {
            actionId: `space-root-ensure/${space}`,
            kind: "bookkeeping",
          });
          // AFTER the stamp (which leaves an actor-less bookkeeping
          // run's snapshot alone), the owner-resolved per-run snapshot
          // — before the transaction's first read.
          setCfcTrustSnapshot(tx, runtime.trustSnapshotForPrincipal(owner));
        },
        // The F2 bound, on what can go silent: each pattern-source fetch.
        // A fetch past it fails the ensure into the counted-failure arm
        // below and the tenure proceeds serving; the compile and the
        // creation run to their end, so the verbs queued behind this
        // ensure find the root it made.
        fetch: fetchWithin(runtime.fetch, deadlineMs),
      });
      stats.runs += 1;
      if (result.outcome === "created") stats.created += 1;
      this.#options.onRootEnsure?.(
        result.outcome === "created" || result.outcome === "awaiting-creator"
          ? result.outcome
          : "resolved",
      );
      logger.info?.("space-root-ensure", () => [
        `space ${space}: root ensure ${result.outcome} ` +
        `(owner ${owner}${owner === space ? ", self-owned home" : ""})`,
      ]);
    } catch (error) {
      stats.failures += 1;
      this.#options.onRootEnsure?.("failed");
      logger.warn("space-root-ensure-failed", () => [
        `space ${space}: root ensure failed; the tenure serves without ` +
        "it, a served creation in this space reports its registration " +
        "failed until the root exists, and the next activation retries",
        error,
      ]);
    }
  }

  async #waveCycle(runtime: Runtime): Promise<void> {
    this.#cycleCounter += 1;
    this.#discardEmptyWave();
    for (const key of this.#originFollowsSettled) {
      this.#followedOrigins.add(key);
    }
    this.#originFollowsSettled.clear();
    // The tenure's owed space-root ensure (OW45 arm-B stage 1) runs
    // single-flight BEFORE the tenure's ordinary steps: the event drain
    // may dispatch into the root's addPiece stream, and the demand
    // passes below load what the ensure materializes. Fully awaited
    // like the drain — once per tenure, so a slow first compile costs
    // the first wave only; its seal joins THIS cycle's wave and commits
    // with it. (`commit().settled` resolves at seal acceptance — the wave
    // commit happens at this cycle's end — so awaiting it here cannot
    // deadlock against the wave.)
    if (this.#rootEnsureOwed) {
      this.#rootEnsureOwed = false;
      const ensureStart = performance.now();
      await this.#ensureSpaceRoot(runtime);
      timing.time(ensureStart, "executor", "wave", "root-ensure");
    }
    // The queued lifecycle verbs run next, fully awaited like the ensure,
    // and for the same reason: their seals join this cycle's wave, whose
    // commit at the cycle's end is what settles them (`#serveWave`'s
    // outcome is what `#settleLifecycleVerbs` reads through `confirm`).
    // A verb that ran is settled either way: with its receipt or its
    // error after the wave commits, or with the cycle's own error if the
    // wave never gets that far. A verb reads the replica as the previous
    // wave's commit leaves it, so a commit an overlapped cycle left in
    // flight is finished before the first verb runs: a write of it the
    // sink refused rolls back before any verb can read it.
    if (this.#lifecycleVerbs.length > 0 && this.#commitInFlight !== undefined) {
      await this.#finishCommitInFlight(runtime, this.#commitInFlight);
      if (!this.#active || this.#runtime !== runtime) return;
    }
    const verbs = await this.#runQueuedLifecycleVerbs(runtime);
    this.#servedWave = undefined;
    // A verb's receipt reads this cycle's commit outcome, so a cycle that
    // ran one commits inline; any other cycle may leave its commit in
    // flight for the next cycle to finish.
    const overlapCommit = this.#options.policy?.overlapWaveCommit === true &&
      verbs.length === 0;
    try {
      await this.#serveWave(runtime, overlapCommit);
    } catch (error) {
      // A cycle that throws parks the space without committing its wave,
      // so nothing the verbs sealed is durable; their `confirm` reads
      // would see the replica the wave never withdrew from.
      for (const entry of verbs) entry.reject(error);
      throw error;
    }
    // A commit left in flight with nothing arrived to overlap it is
    // finished before the cycle ends, so the cycle's edge means what it
    // means with the commit inline: the wave's post-commit work is done.
    // What the finish arms, a re-drain or a quiescence advance, is the
    // next cycle's work. The loop's own echoes are not input to overlap
    // with: a feed holding nothing else is drained by the next cycle as
    // it is after an inline commit, whose finish put its echo there too.
    if (
      this.#commitInFlight !== undefined && !this.#hasWorkBesidesOwnEchoes()
    ) {
      await this.#finishCommitInFlight(runtime, this.#commitInFlight);
    }
    await this.#settleLifecycleVerbs(runtime, verbs);
  }

  /**
   * `EnsurePieceOptions.originFollowed` for every start this tenure makes:
   * `true` once the piece's origin has been followed this tenure; otherwise
   * the follow is started and the start declined. The declined start is
   * asked for again by the cycle the follow's completion wakes, whether a
   * demand key the pass left pending or a served event the drain deferred.
   */
  readonly #originFollowed = (root: OwningRootAddress): boolean => {
    const key = originFollowKey(root);
    if (this.#followedOrigins.has(key)) return true;
    // A follow that completed during this cycle counts from the next one, so
    // every start the cycle asks about gets the same answer; a second key
    // resolving to the same root owes no second follow.
    if (this.#originFollowsSettled.has(key)) return false;
    const runtime = this.#runtime;
    if (runtime !== undefined && !this.#originFollowsInFlight.has(key)) {
      this.#startOriginFollow(runtime, root);
    }
    return false;
  };

  /**
   * Helper for the demand pass, which has the origin of each of `pieces`
   * followed where this tenure has not (§3e): the pieces a root the store
   * can serve rests on that record a source origin. A piece left unstarted
   * is one no start follows the origin of.
   *
   * @returns Whether one of them adopted new source when its origin was
   * followed.
   */
  #originMoved(pieces: readonly string[] | undefined): boolean {
    let moved = false;
    for (const piece of pieces ?? []) {
      const root: OwningRootAddress = {
        space: this.#options.space,
        id: piece as URI,
        scope: "space",
      };
      if (this.#movedOrigins.has(originFollowKey(root))) moved = true;
      else this.#originFollowed(root);
    }
    return moved;
  }

  /**
   * Follow the origin of a piece this tenure is about to start for the first
   * time, or to leave unstarted (§3e), beside the loop's cycles rather than
   * inside one: the
   * reconciler's compile seals the candidate's closure into the wave open
   * when it finishes, and its adopting direct commit waits for that wave to
   * commit (`Runtime.sealsCommitted`), so a cycle awaiting the follow would
   * wait on its own commit. A piece whose origin cannot be reached, or whose
   * follow throws, starts on its stored source, as a client's open runs it;
   * either way the piece counts as followed for the tenure once the follow
   * completes.
   */
  #startOriginFollow(runtime: Runtime, root: OwningRootAddress): void {
    const start = performance.now();
    const key = originFollowKey(root);
    const cell = runtime.getCellFromLink({ ...root, path: [] });
    // The reconciler reads the piece's pattern pointer and origin off the
    // loaded document; a piece the start walk reached through its chain may
    // not be loaded on this runtime yet.
    const follow = cell.sync().then(() => {
      return runtime.sourceReconciler.reconcile(cell);
    }).then(
      (outcome) => {
        if (outcome === "updated") this.#movedOrigins.add(key);
        logger.debug("origin-followed", () => [
          `space ${this.#options.space}: followed the origin of ${root.id} ` +
          `before its first start (${outcome})`,
        ]);
      },
      (error) => {
        logger.warn("origin-follow-failed", () => [
          `space ${this.#options.space}: following the origin of ${root.id} ` +
          "before its first start threw; the piece starts on its stored " +
          "source",
          error,
        ]);
      },
    ).finally(() => {
      if (!this.#active || this.#runtime !== runtime) return;
      this.#originFollowsInFlight.delete(key);
      this.#originFollowsSettled.add(key);
      this.#options.stats.originFollows += 1;
      timing.time(start, "executor", "wave", "origin-follow");
      // The starts declined for this follow are a structure retry and an
      // event scan the next cycle owes.
      this.#pendingStructureRetryWake = true;
      this.#eventScanOwed = true;
      this.#feedArrived?.resolve();
    });
    this.#originFollowsInFlight.set(key, follow);
  }

  /**
   * `Runtime.sealsCommitted` for the serving runtime: resolves once every
   * wave open at the call has finished committing, so the state sealed so
   * far is the store's or withdrawn, and a direct commit may read it.
   */
  readonly #sealsCommitted = (): Promise<void> => {
    if (this.#uncommittedWaves.size === 0) return Promise.resolve();
    const barrier = Promise.withResolvers<void>();
    this.#sealBarriers.push({
      waves: new Set(this.#uncommittedWaves),
      resolve: barrier.resolve,
    });
    return barrier.promise;
  };

  /**
   * Take `wave` out of the uncommitted set, resolving each barrier that
   * waited on nothing else: its commit's post-commit step has run, or it
   * was discarded empty.
   */
  #retireWave(wave: WaveAccumulator): void {
    this.#uncommittedWaves.delete(wave);
    for (let index = this.#sealBarriers.length - 1; index >= 0; index--) {
      const barrier = this.#sealBarriers[index];
      barrier.waves.delete(wave);
      if (barrier.waves.size === 0) {
        this.#sealBarriers.splice(index, 1);
        barrier.resolve();
      }
    }
  }

  /**
   * Run the lifecycle verbs queued when this cycle began, one at a time
   * and each awaited before the next, so a verb's seals join this cycle's
   * wave (a seal resolves at acceptance, ahead of the wave commit, so
   * awaiting it here cannot deadlock against the wave) and its direct
   * commits land ahead of it. The batch is the
   * queue as it stood at the start: a verb arriving while one runs waits
   * for the next cycle, so a steady arrival of requests cannot keep the
   * cycle from reaching its serving step. A verb that throws is settled
   * as rejected once the cycle ends; the verbs behind it still run. A
   * park mid-batch rejects the verbs not yet run the way a park rejects
   * the queue.
   */
  async #runQueuedLifecycleVerbs(
    runtime: Runtime,
  ): Promise<RanLifecycleVerb[]> {
    const ran: RanLifecycleVerb[] = [];
    const stats = this.#options.stats.lifecycleVerbs;
    const batch = this.#lifecycleVerbs.splice(0);
    for (const [index, queued] of batch.entries()) {
      if (!this.#active) {
        for (const unrun of batch.slice(index)) {
          unrun.reject(new Error(LIFECYCLE_VERB_SPACE_PARKED));
        }
        break;
      }
      const start = performance.now();
      const staged = new Map<string, { id: string; scopeKey: "space" }>();
      const running: RunningLifecycleVerb = {
        writes: staged,
        contributions: [],
        directCommitSeqs: [],
      };
      this.#runningLifecycleVerb = running;
      try {
        const ok = await this.#lifecycleVerbContext.run(
          running,
          () => queued.verb.run(runtime),
        );
        const demandRoots = queued.verb.demandRoots?.(ok) ?? [];
        for (const id of demandRoots) {
          staged.set(toDirtyKey(id, "space"), { id, scopeKey: "space" });
        }
        const stagedWrites = demandRoots.length > 0 ? [...staged.values()] : [];
        this.#warmLifecycleVerbRoots(stagedWrites);
        ran.push({
          ...queued,
          outcome: { failed: false, ok },
          contributions: running.contributions,
          demandRoots,
          stagedWrites,
          directCommitSeqs: running.directCommitSeqs,
        });
      } catch (error) {
        stats.failures += 1;
        logger.warn("lifecycle-verb-failed", () => [
          `space ${this.#options.space}: lifecycle verb ` +
          `${queued.verb.name} failed`,
          error,
        ]);
        ran.push({
          ...queued,
          outcome: { failed: true, error },
          contributions: [],
          demandRoots: [],
          stagedWrites: [],
          directCommitSeqs: [],
        });
      } finally {
        this.#runningLifecycleVerb = undefined;
      }
      stats.runs += 1;
      timing.time(start, "executor", "wave", "lifecycle-verb");
    }
    return ran;
  }

  /**
   * Register the documents a verb staged as warm demand (see
   * {@link LifecycleVerb.demandRoots}): the roots and every document the
   * verb's transactions wrote, since a piece's computed values live in
   * documents of their own and a writer becomes live only when the
   * document it writes is demanded.
   */
  #warmLifecycleVerbRoots(
    writes: ReadonlyArray<{ id: string; scopeKey: "space" }>,
  ): void {
    let captured = false;
    for (const write of writes) {
      const key = toDirtyKey(write.id, write.scopeKey);
      if (this.#warmDemandKeys.has(key)) continue;
      this.#warmDemandKeys.set(key, write);
      captured = true;
    }
    if (captured) this.noteDemandChanged("warm");
  }

  /**
   * The running verb a transaction sealed now is held to: the verb running,
   * when the transaction is stamped `bookkeeping` and is sealed from within
   * that verb's run, and `undefined` otherwise (see
   * {@link #runningLifecycleVerb}).
   */
  #lifecycleVerbHolding(
    tx: IExtendedStorageTransaction,
  ): RunningLifecycleVerb | undefined {
    const running = this.#runningLifecycleVerb;
    return running !== undefined &&
        this.#lifecycleVerbContext.getStore() === running &&
        waveRunContextOf(tx)?.kind === "bookkeeping"
      ? running
      : undefined;
  }

  /**
   * Record a running verb's space-scoped writes off the journal of a
   * transaction it is held to, at its seal; no-op for any other.
   */
  #recordLifecycleVerbWrites(tx: IExtendedStorageTransaction): void {
    const staged = this.#lifecycleVerbHolding(tx)?.writes;
    if (staged === undefined) return;
    for (const detail of tx.tx.getWriteDetails?.(this.#options.space) ?? []) {
      const { id, scope } = detail.address;
      if (scope !== undefined && scope !== "space") continue;
      staged.set(toDirtyKey(id, "space"), { id, scopeKey: "space" });
    }
  }

  /**
   * Settle the verbs a cycle ran, after the cycle's wave commit step: a
   * verb whose run threw rejects with that error; one whose contributions
   * the wave commit did not carry whole rejects, as does one whose
   * `confirm` throws; every other resolves with its receipt. The wave's
   * commit outcome is the positive witness — the verb's contributions
   * committed — and `confirm` the read behind it, against the serving
   * runtime's replica, which the outcome has already applied to. A verb's
   * direct commits were durable before its run returned, so they need no
   * witness here beyond `confirm`.
   *
   * A verb's staged documents go back to the loop as a warm-marked notice
   * — the explicit warm request's carrier (serving-loop.md §1), which
   * provisioning uses for the setup it stages in another space. The pass
   * of the verb's own cycle could not load them, since it syncs from a
   * store the wave committed to only at the cycle's end; the notice is
   * input to the next cycle, whose pass loads the piece from the committed
   * store and derives it.
   */
  async #settleLifecycleVerbs(
    runtime: Runtime,
    ran: RanLifecycleVerb[],
  ): Promise<void> {
    for (const entry of ran) {
      if (entry.outcome.failed) {
        entry.reject(entry.outcome.error);
        continue;
      }
      try {
        const notDurable = lifecycleVerbNotDurable(
          entry.contributions,
          this.#servedWave,
        );
        if (notDurable !== undefined) throw new Error(notDurable);
        await entry.verb.confirm?.(runtime, entry.outcome.ok);
        const seq = entry.directCommitSeqs.reduce<number | undefined>(
          (latest, direct) =>
            latest === undefined || direct > latest ? direct : latest,
          this.#lastCommittedWaveSeq,
        );
        if (this.#active && entry.demandRoots.length > 0 && seq !== undefined) {
          this.#options.server.noteExecutorCommit({
            space: this.#options.space,
            seq,
            class: "authored",
            sessionId: this.#holder,
            writes: [...entry.stagedWrites],
            warm: true,
          });
        }
      } catch (error) {
        this.#options.stats.lifecycleVerbs.failures += 1;
        logger.warn("lifecycle-verb-unconfirmed", () => [
          `space ${this.#options.space}: lifecycle verb ` +
          `${entry.verb.name} ran but its effect is not durable`,
          error,
        ]);
        entry.reject(error);
        continue;
      }
      entry.resolve(entry.outcome.ok);
    }
  }

  /**
   * One wave (serving-loop.md §3): drain the input batch, let the
   * scheduler run the affected graph to quiescence — or to the
   * consequence-flush deadline (the second exhaustion trigger, RULED
   * 2026-08-04) — then commit ONE derived transaction carrying the wave's
   * writes, the watermark doc write, and `derivedThrough`. With
   * `overlapCommit`, the commit is left in flight and the step ends at the
   * publish; `#waveCycle` finishes it at once when nothing arrived to
   * overlap it with, and the next cycle's settle otherwise
   * (`#finishCommitInFlight`). Either way a commit the previous cycle left
   * in flight is finished here, inside the settle.
   */
  async #serveWave(runtime: Runtime, overlapCommit: boolean): Promise<void> {
    const { batchHead } = this.#drainFeed(runtime);
    // A root the store serves is re-armed here, ahead of the settle, when a
    // commit marked its piece: the re-arm holds the watermark below that
    // commit until the piece has started and derived (serving-loop.md §1).
    // A piece that runs here and reads the output of one that does not is
    // found stale here too, which the demand pass acts on.
    if (this.#currency?.followsMarks === true) {
      const rearms = await this.#currency.advance(
        Engine.serverSeq(this.#options.engine),
      );
      if (!this.#active || this.#runtime !== runtime) return;
      for (const { key, seq } of rearms) this.#noteRearmed(key, seq);
    }
    // Under the store read-through posture the drain is the barrier: it
    // integrated every record it consumed into the replica before returning,
    // so every input at or below the batch head has been applied here, with
    // no frame to wait for. Otherwise a record the drain holds back stops
    // this batch short of it. An exhausted cycle's proof is clamped to this
    // batch head in any case; lowering the carried head too keeps it naming
    // only frames that have been applied.
    const readThrough = this.#options.policy?.storeReadThrough === true;
    if (readThrough) {
      this.#barrierHead = batchHead;
    } else if (this.#barrierHead !== undefined) {
      this.#barrierHead = Math.min(this.#barrierHead, batchHead);
    }
    // The event drain stays a fully-awaited, single-flight step AHEAD
    // of the deadline race (Phase 3's shape): at most one drain runs
    // at a time, so a deadline-cut wave can never leave a detached
    // drain racing the next wave's drain into double-queuing an entry.
    // It no longer waits for the demanded-structure load (P2-F moved
    // that under the deadline race below): dispatch auto-loads a
    // handler's piece itself (ensurePieceRunning), and a genuinely
    // cold view defers on the input/backstop cadence — the
    // creation-race arm the deferral budget was sized for. Being ahead of
    // the race and fully awaited is also why the drain is timed: it is
    // wave duration that no deadline bounds and no counter reports.
    const drainStart = performance.now();
    let drainedEvents = await this.#drainStreamEvents(runtime);
    timing.time(drainStart, "executor", "wave", "drain");
    if (drainedEvents === undefined) return;
    this.#retireAckedEffects(runtime);

    // Settle to quiescence under the flush deadline: idle() is the wave
    // boundary; synced() lets the loopback session's frames land so the
    // scheduler saw every input ≤ batchHead before we call the wave
    // quiescent (snapshot discipline: records arriving after the drain
    // belong to the NEXT wave).
    const deadlineMs = this.#settleDeadlineMs();
    this.#options.policy?.onFlushDeadline?.(deadlineMs);
    const deadline = this.#flushDeadlineNow() + deadlineMs;
    let deadlineTimer: ReturnType<typeof setTimeout> | undefined;
    const deadlinePromise = new Promise<"deadline">((resolve) => {
      deadlineTimer = setTimeout(
        () => resolve("deadline"),
        Math.max(0, deadline - this.#flushDeadlineNow()),
      );
    });
    // The demanded-structure load pass runs UNDER the wave's flush
    // deadline (stage P2-F, the OW19 design's throughput half): before
    // this it ran ahead of the settle race with no bound, so one slow
    // ensure (an unresponsive pattern load, a wedged doc pull)
    // throttled input consumption for every user of the space.
    // Single-flighted: a pass that outlives its wave's deadline keeps
    // running — the next cycle joins it instead of starting a rival
    // pass over the same roots — and its completion wakes the loop so
    // freshly loaded structure settles in a fresh cycle rather than
    // waiting out the idle window.
    const joinLoadPass = () => {
      if (this.#structureLoadPass !== undefined) return this.#structureLoadPass;
      const pass = this.#loadDemandedStructure()
        .catch((error) => {
          logger.warn("structure-load-pass-failed", () => [
            "demand-structure load pass failed",
            error,
          ]);
        })
        .finally(() => {
          if (this.#structureLoadPass !== pass) return;
          this.#structureLoadPass = undefined;
          if (!this.#active || this.#runtime !== runtime) return;
          // MINOR-1: a demand note that landed AFTER this pass snapshotted
          // its rows (a straddling pass) did not reach the rows it read;
          // re-latch so the next wait runs a FRESH pass rather than
          // sleeping out the idle window.
          if (this.#demandNoteGeneration !== this.#passDemandNoteGen) {
            this.#pendingDemandWake = true;
          }
          if (
            this.#rearmedAwaitingSettle.size > 0 &&
            runtime.storageManager.open(this.#options.space).replica
                .unappliedForeignSeqFloor?.() === undefined
          ) {
            this.#pendingStructureRetryWake = true;
          }
          this.#feedArrived?.resolve();
        });
      this.#structureLoadPass = pass;
      return pass;
    };
    let loadPass = joinLoadPass();
    let exhausted = false;
    // The head this settle proves covered (see `#barrierHead`), clamped as
    // the advance below clamps: what an exhausted cycle advances W to.
    let provenHead: number | undefined;
    // The segment the deadline actually cuts. Read against
    // `executor/wave/cycle`: a settle at the deadline inside a much longer
    // cycle means the wave's cost is the seal and the commit, not the
    // derivations, and the two are fixed in different places.
    const settleStart = performance.now();
    // A probe segment is a phase of this settle only while the settle is
    // still open: the probe keeps running after the deadline cuts the race,
    // and a segment that resolves then measures what the loop waited out,
    // not what the settle cost.
    const probeRow = (start: number, phase: string) => {
      if (exhausted) return;
      timing.time(start, "executor", "wave", phase);
    };
    try {
      while (true) {
        // RACE the deadline (serving-loop.md §3's second exhaustion
        // trigger): "a wave still running at T_flush commits what is
        // sealed so far" — including a wave whose settle is stuck behind
        // work that will not quiesce (a hung load, an unquiescing
        // cascade). The deadline must be able to fire MID-await.
        const step = await Promise.race([
          (async () => {
            await loadPass;
            const runtimeIdleStart = performance.now();
            await runtime.idle();
            probeRow(runtimeIdleStart, "settle-runtime-idle");
            // The probe and the floors that clamp the proof are read in one
            // synchronous stretch, as the exit probe below and the floors the
            // advance reads are, so no shadow promotion falls between them.
            // A re-armed root whose retry has not started clamps the proof
            // below the input that re-armed it, as it clamps every advance;
            // it does not withhold the proof for the inputs below that one.
            const barrierHead = this.#barrierHead;
            if (barrierHead !== undefined && runtime.scheduler.isIdle()) {
              provenHead = Math.max(
                provenHead ?? 0,
                this.#visibleInputHead(runtime, barrierHead).visible,
              );
            }
            // Couple the settle to FRAME DELIVERY (W-soundness): the
            // feed learns of a commit synchronously at admission, but
            // the serving runtime's DIRTINESS arrives on the loopback
            // session's sync frames, which the server flushes on a
            // timer. Draining the co-hosted server's refresh queue here
            // guarantees every frame for commits ≤ batchHead has been
            // SENT before this pass can declare quiescence — without
            // it, a wave could advance W past an authored commit whose
            // demanded derivation never ran (the frame was still in
            // the flush queue). Under the store read-through posture the
            // home space's dirtiness arrived with the drain, which
            // re-read each record's writes into the replica, and the
            // session carries no frame for the space; the server's idle
            // is then every other client's work, and the settle does not
            // wait on it.
            if (!readThrough) {
              const serverIdleStart = performance.now();
              await this.#options.server.idle();
              probeRow(serverIdleStart, "settle-server-idle");
            }
            // The INPUT barrier, not the durability barrier: sealed
            // commits settle at the wave commit BELOW, so the full
            // synced() would deadlock here (see
            // StorageManager.inputSynced). It also waits for the
            // loopback transport to hand over every frame the drain
            // above sent, which it does one frame per event-loop turn.
            // Kept under the read-through too: a foreign space's provider
            // still reads over its session, and this is where its
            // in-flight pulls and handed-over frames are waited for.
            const barrierStart = performance.now();
            await runtime.storageManager.inputSynced?.();
            probeRow(barrierStart, "settle-input-barrier");
            // One macrotask yield: a handed-over frame's application
            // schedules work; the yield lets it register dirtiness so
            // the isIdle() probe below sees it. (An application parked
            // behind one of our own sealed commits is excluded from
            // the W advance below via unappliedForeignSeqFloor — the
            // settle input barrier, Phase 2 revisit (a).)
            await new Promise((resolve) => setTimeout(resolve, 0));
            return "settled" as const;
          })(),
          deadlinePromise,
        ]);
        if (step === "deadline") {
          exhausted = true;
          this.#purgeLt1Leftovers(runtime);
          break;
        }
        if (!this.#active || this.#runtime !== runtime) break;
        // The predecessor's commit is finished here, where its outcome is
        // the next thing this cycle needs: the wave this settle sealed into
        // read the replica with the predecessor's writes applied, and a
        // write of them the sink refused rolls back now, re-running what
        // read it, so the settle is probed again rather than ended.
        if (this.#commitInFlight !== undefined) {
          await this.#finishCommitInFlight(runtime, this.#commitInFlight);
          if (!this.#active || this.#runtime !== runtime) break;
          // An event the finish requeued re-runs in this wave, beside the
          // runs its rollback re-armed, as it would after an inline commit
          // whose successor drains it first; the drain stays single-flight,
          // since the settle step above has completed.
          if (this.#eventScanOwed) {
            const redrained = await this.#drainStreamEvents(runtime);
            if (redrained === undefined) break;
            drainedEvents += redrained;
          }
          continue;
        }
        // The barrier above has applied every frame at or below the batch
        // head, whatever the probes below find.
        this.#barrierHead = batchHead;
        if (this.#rearmPending(runtime)) {
          // Read before the retry starts, so the decision is about the
          // barrier and not about how long the pass took to get under way.
          const pastDeadline = this.#flushDeadlineNow() >= deadline;
          // Frame application makes the re-arming metadata readable, and
          // that is all the retry waits for, so it starts here on either
          // side of the deadline. On a host where every barrier completes
          // behind the deadline, this is the only place it starts.
          for (const [key, seq] of this.#rearmedAwaitingSettle) {
            this.#pendingStructureLoads.add(key);
            this.#rearmSeqsUnderRetry.set(key, seq);
          }
          this.#rearmedAwaitingSettle.clear();
          loadPass = joinLoadPass();
          if (pastDeadline) {
            // The pass outlives this settle and the next cycle joins it.
            // The latch has that cycle run even with no input behind it.
            this.#pendingStructureRetryWake = true;
            exhausted = true;
            this.#purgeLt1Leftovers(runtime);
            break;
          }
          // The structure load and its derivations still belong to this
          // settle.
          this.#pendingStructureRetryWake = false;
          continue;
        }
        if (runtime.scheduler.isIdle()) break;
        if (this.#flushDeadlineNow() >= deadline) {
          exhausted = true;
          this.#purgeLt1Leftovers(runtime);
          break;
        }
      }
    } finally {
      if (deadlineTimer !== undefined) clearTimeout(deadlineTimer);
    }
    // After the timer is cleared and outside the `finally`, for the reason
    // the cycle span is: a settle that threw is a failed wave, not a slow
    // one, and folding its duration in would blunt the measurement.
    timing.time(settleStart, "executor", "wave", "settle");
    this.#noteSettleEnded(exhausted);
    if (!this.#active || this.#runtime !== runtime) return;
    // A settle the deadline cut leaves the predecessor's commit to finish
    // here: the advance below reads the watermark and the derived tail that
    // commit moves, and the wave this cycle closes rebases on the commit it
    // was noted.
    if (this.#commitInFlight !== undefined) {
      await this.#finishCommitInFlight(runtime, this.#commitInFlight);
      if (!this.#active || this.#runtime !== runtime) return;
    }
    // Read once: a settle step the deadline cut keeps running detached, and
    // a proof it reaches after this point belongs to no wave.
    const proven = exhausted ? provenHead : undefined;

    const wave = this.#currentWave;
    const haveContributions = (wave?.contributionCount ?? 0) > 0;
    // Effect-only work (round-2 thread 1): deferred batches whose
    // transactions sealed NOTHING (all-no-op claim re-issues — the §6
    // step 3 recovery shape: activation re-runs a fetch whose claim is
    // already durable, the claim writes elide, only the effect
    // remains). They ride no contribution, so a quiet space would
    // never close the wave holding them — the batch starves, and the
    // eventual idle park drops it. Closing the wave for them commits
    // nothing (a zero-contribution commitWave is vacuous) and hands
    // the batches to the outbox below.
    const havePendingEffects = wave !== undefined &&
      (this.#pendingEffectsByWave.get(wave)?.length ?? 0) > 0;
    // W jumps to the top of the input batch at TRUE quiescence
    // (serving-loop.md §3): everything at or below batchHead has its
    // consequences committed and its demanded derivations current —
    // that is what the settle above established. An exhausted flush
    // moves W only as far as its prefix coverage proved, and not at all
    // without one. The advance is input-driven (the batch head only
    // moves when commits arrive), so a quiet space commits nothing.
    //
    // The settle input barrier (Phase 2 revisit (a)): the settle above
    // proves frames were SENT and pulls settled — not that every
    // frame's novelty is VISIBLE. A foreign frame integrating under one
    // of the loop's own parked commits (CT-1927) stays shadowed until
    // the marker promotes it, and its dirtiness registers only then
    // (the replica's shadow-flip notification). Excluding those seqs
    // from the advance — the plan's sanctioned alternative to awaiting
    // them, which would deadlock — keeps W honest: it never claims a
    // seq whose demanded derivations could not have run. The clamp
    // lifts by itself: promotion fires the notification AND the
    // shadow-flip wake (`shadowFlipObserver`, installed at activation —
    // without it a then-quiet space would wait out the idle window),
    // the woken wave derives over the foreign value, and W catches up.
    const {
      shadowFloor,
      shadowVisible: shadowVisibleHead,
      visible,
      recordable,
    } = this.#visibleInputHead(runtime, batchHead);
    const inputAdvanceTo = !exhausted
      ? Math.max(this.#watermark, visible)
      : proven === undefined
      ? this.#watermark
      : Math.max(this.#watermark, Math.min(proven, visible));
    if (
      !exhausted && shadowVisibleHead < batchHead &&
      batchHead > this.#watermark
    ) {
      // Counted whenever the floor held W below an OTHERWISE-ADVANCING
      // batch head (serving-loop.md §7's "actually clamped below the
      // input batch head"): the partial clamp (advanceTo strictly
      // between W and batchHead) AND the full suppression — the
      // shadowed seq is the lowest input above W, or the shadowed
      // REMOVE's sentinel floor 1 holds W entirely — where advanceTo
      // == W and the pre-fix `advanceTo > W` guard missed the count. A
      // floor with batchHead ≤ W is still NOT a clamp: no advance was
      // owed. An exhausted flush is likewise excluded: its advance is
      // bounded by its prefix coverage before any floor, and §7's
      // wavesBudgetExhausted carries that case.
      this.#options.stats.watermarkClamped += 1;
      logger.info?.("watermark-clamped", () => [
        `space ${this.#options.space}: W advance clamped to ` +
        `${inputAdvanceTo} (batchHead ${batchHead}, shadow floor ` +
        `${shadowFloor}) — foreign novelty parked behind an own ` +
        "sealed commit (settle input barrier)",
      ]);
    }

    // S1 — THE DRAIN-SETTLE QUIESCENCE ADVANCE (RULED 2026-08-19;
    // protocol.md §4's amendment; the swatch-stall fix seat,
    // stage-c/swatch-stall-rootcause.md §4): at drain-settle — a TRUE
    // settle with no contributions, no pending events, the drain
    // empty — W additionally advances over the space's own committed
    // DERIVED TAIL: own waves and effect completions above the input
    // coverage point.
    // Without it, W froze below any client retirement floor that
    // includes a pushed derived commit's seq (a re-derivation that
    // read a served value — the stall's diverged tombstone) until the
    // next authored commit anywhere in the space; the sweep's "each
    // new input lifts the previous generation" now holds WITHOUT
    // requiring the next input. The advance asserts nothing new about
    // coverage — the tail derivations are already committed and
    // delivered; it closes the quiescence gap.
    //
    // Bounded by construction, three ways: (a) the LATCH — armed only
    // by content-carrying derived commits, consumed on seal — makes it
    // once per quiescence transition, never per wave, and its own
    // bookkeeping-only commit never re-arms it (the #coverageHead
    // commit-storm class); (b) the CONTIGUITY WALK covers only seqs in
    // #ownDerivedSeqs — an in-flight authored notice, a late-authored
    // record, or any foreign commit above the base is a hole the walk
    // stops at (fail-closed: W never claims a seq whose consequences
    // this loop has not accounted; such a seq's coverage arrives on
    // the ordinary input-driven path); (c) OFF is structurally
    // unreached — the OFF arm constructs no SpaceServer, so no serving
    // loop runs this cycle at all. A failed seal keeps the latch armed;
    // the idle-wait timeout wakes a retry cycle (bounded by
    // idleParkMs), matching the existing advance-seal-failure posture.
    let advanceTo = inputAdvanceTo;
    let settleAdvanceFrom: number | undefined;
    let settleAdvanceGeneration: number | undefined;
    if (
      !exhausted && this.#settleAdvanceOwed &&
      this.#currency?.staleUpstream !== true &&
      !haveContributions && !havePendingEffects &&
      this.#feed.length === 0 && this.#pendingWaveSeals === 0 &&
      !this.#eventScanOwed && this.#eventVisibilityFloor === undefined &&
      !this.#effectsRetirementOwed
    ) {
      const base = Math.max(this.#watermark, inputAdvanceTo);
      let tail = base;
      while (this.#ownDerivedSeqs.has(tail + 1)) tail += 1;
      if (tail > base) {
        advanceTo = Math.max(inputAdvanceTo, tail);
        settleAdvanceFrom = base;
        settleAdvanceGeneration = this.#ownContentGeneration;
      }
    }
    const shouldAdvance = advanceTo > this.#watermark;

    // The wave the bookkeeping write below seals into must be one opened
    // at this cycle's serverSeq, not one a seal opened earlier and left
    // empty (see #discardEmptyWave): the watermark doc's head has moved
    // with every own wave commit since, and a write sealed under an older
    // basis is dropped whole as a semantic conflict with the loop's own
    // previous write of the same path.
    this.#discardEmptyWave();

    if (!haveContributions && !shouldAdvance && !havePendingEffects) {
      // Nothing sealed and no watermark movement: no commit (the
      // zero-delta case — light cycles cost nothing). An EXHAUSTED
      // empty cycle is still counted: a wedged never-quiescing settle
      // is exactly what §7's wavesBudgetExhausted exists to surface.
      if (exhausted) {
        this.#options.stats.wavesBudgetExhausted += 1;
        logger.debug?.("wave-budget-exhausted", () => [
          `space ${this.#options.space} exhausted the flush deadline on ` +
          `a zero-delta cycle: batchHead ${batchHead}, ` +
          `total ${this.#options.stats.wavesBudgetExhausted}`,
        ]);
      }
      // Nothing this cycle derived needs a commit, so what the store holds
      // is what the pieces that ran would write, and their records go now.
      const settled = this.#takeCurrencySnapshot(
        runtime,
        exhausted,
        recordable,
      );
      if (settled !== undefined) this.#currency?.store(settled);
      // The owed re-drain rides quiet cycles too (round-2 thread 9): a
      // transport-failed delivery must retry on the NEXT loop cycle,
      // not wait for a new input wave or a re-activation.
      await this.#publishViewPlan(runtime, !exhausted);
      await this.#drainOutboxAppends(false);
      return;
    }

    // The loop's own bookkeeping write (the sanctioned internal stamp
    // kind): the watermark doc advances INSIDE the same wave commit —
    // never its own commit (protocol.md §4). An exhausted wave carries
    // only the movement its prefix coverage proved (`derivedThrough`
    // otherwise stays at the current W; serving-loop.md §3). Written as a
    // key-path SET (a patch against an existing doc) so the bookkeeping
    // conflict class's REBASE arm is live: a disjoint concurrent patch to
    // the watermark doc commutes,
    // while a whole-doc authored intrusion (forgery) still conflicts
    // semantically and drops the DOC write whole. Stated truthfully:
    // that drop is decided inside commitWave, AFTER `advanceSealed`
    // below already fed `derivedThrough` and armed the in-memory
    // advance — which keys off the WAVE commit succeeding
    // (`outcome.seq`), not off the doc write surviving — so the commit
    // metadata and this loop's `#watermark` still advance while the doc
    // lags, and on a quiet space no re-advance follows (the advance is
    // input-driven; the next one comes with the next input batch).
    // Watermark forgery is the open problem protocol.md §1's threat
    // model records. The failure
    // is conservative for clients — waitForSettled reads the DOC, so a
    // dropped doc write leaves them unsettled (never settled early),
    // until the next input-driven advance re-lands it.
    let advanceSealed = false;
    if (shouldAdvance) {
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: WATERMARK_ACTION_ID,
        kind: "bookkeeping",
      });
      // BLIND key-path write (RULED 2026-08-07): the cell route's
      // read-before-write synced the watermark doc over the loopback
      // SESSION plane under the service principal — DENIED on
      // owner-only-ACL spaces (a harmless but noisy AuthorizationError
      // per run). The loop's own bookkeeping write needs no
      // session-plane read: it stays a key-path write inside the wave
      // transaction (protocol.md §4's same-transaction invariant and
      // §3d's bookkeeping REBASE arm both keyed off the path shape,
      // unchanged), consistent with watermark.ts's engine-direct READ
      // posture — clients keep reading the doc through their ordinary
      // subscription.
      tx.writeValueOrThrow(
        {
          ...watermarkDocLink(this.#options.space),
          path: ["seq"],
        },
        advanceTo,
      );
      const committed = await tx.commit().settled;
      if (committed.error) {
        // The advance did not enter the wave: W must not move either —
        // the doc and the metadata advance together or not at all
        // (protocol.md §4's same-transaction invariant).
        logger.warn("watermark-seal-failed", () => [
          "watermark bookkeeping write failed to seal; W held",
          committed.error,
        ]);
      } else {
        advanceSealed = true;
      }
    }

    // The consequence-notice seals (error/drop/skip arms) must land in
    // THIS wave: their marks are the events' consequences
    // (events.md §5), and the first flush carries them
    // (serving-loop.md §3's sealing order).
    if (this.#eventNoticeWork.size > 0) {
      await Promise.allSettled([...this.#eventNoticeWork]);
      this.#eventNoticeWork.clear();
    }

    const closing = this.#currentWave;
    // Taken in the turn the wave closes in: a run after this seals into the
    // next wave, so the records describe what this one commits.
    const currency = this.#takeCurrencySnapshot(
      runtime,
      exhausted || havePendingEffects,
      recordable,
    );
    if (closing === undefined) {
      if (currency !== undefined) this.#currency?.store(currency);
      return;
    }
    this.#currentWave = undefined;
    await this.#sealChain;

    // Phase 5 (protocol.md §2b): resolve the co-hosted engines for the
    // wave's foreign provisioning targets BEFORE the commit step — the
    // sink's engineFor is synchronous. Same host, same process.
    await this.#resolveForeignEngines(closing);

    const derivedThrough = advanceSealed ? advanceTo : this.#watermark;
    const finish: WaveFinishContext = {
      exhausted,
      batchHead,
      drainedEvents,
      advanceTo,
      advanceSealed,
      settleAdvanceFrom,
      settleAdvanceGeneration,
      currency,
    };
    const commitStart = performance.now();
    const pending = closing.commitWave(this.#sink!, { derivedThrough });
    if (overlapCommit) {
      // The commit crosses to the sink while the next cycle drains and
      // settles, and `#finishCommitInFlight` picks its outcome up there.
      // `executor/wave/commit` keeps naming the whole round trip; the part
      // of it the next cycle's own work did not cover is
      // `executor/wave/commit-wait`. The publish runs now, over the state
      // the settle above left, as it does after an inline commit; a commit
      // the sink refuses is published over again by the next cycle.
      const timeCommit = () =>
        timing.time(commitStart, "executor", "wave", "commit");
      pending.then(timeCommit, timeCommit);
      this.#commitInFlight = { closing, outcome: pending, finish };
      await this.#publishViewPlan(runtime, !exhausted);
      return;
    }
    const outcome = await pending;
    timing.time(commitStart, "executor", "wave", "commit");
    this.#servedWave = { wave: closing, outcome };
    try {
      await this.#finishWave(runtime, closing, outcome, finish, true);
    } finally {
      this.#retireWave(closing);
    }
  }

  /**
   * Finishes `pending`, the wave whose commit is in flight: waits for its
   * outcome and runs the wave's post-commit step. A commit that failed
   * outright surfaces here as the cycle's own failure, as an inline one does
   * at its await. The wait is timed as `executor/wave/commit-wait`, the part
   * of the commit's round trip the cycle's drain and settle did not cover.
   */
  async #finishCommitInFlight(
    runtime: Runtime,
    pending: CommitInFlight,
  ): Promise<void> {
    const waitStart = performance.now();
    // The handle stays registered through the wait: a park that runs
    // meanwhile takes the commit over (`#parkResources`), and this finish
    // then stands down to it rather than running the wave's bookkeeping
    // against a runtime the park is disposing.
    let outcome: WaveCommitOutcome;
    try {
      outcome = await pending.outcome;
    } catch (error) {
      if (this.#commitInFlight !== pending) return;
      this.#commitInFlight = undefined;
      throw error;
    }
    timing.time(waitStart, "executor", "wave", "commit-wait");
    this.#commitInFlight = undefined;
    if (!this.#active || this.#runtime !== runtime) return;
    try {
      await this.#finishWave(
        runtime,
        pending.closing,
        outcome,
        pending.finish,
        false,
      );
    } finally {
      this.#retireWave(pending.closing);
    }
  }

  /**
   * Reports each foreign provisioning batch a wave durably committed as a
   * warm-marked authored admission, whatever the wave's outcome: §2b never
   * rolls a landed foreign commit back, and the host activates a parked,
   * sessionless target on the notice so the staged setup derives
   * (serving-loop.md §1's third activation trigger). A sink that reports
   * its commits itself has reported them, and so has the owner of a batch
   * that went through the route: it reported the commit to its own server,
   * and a notice here would activate the space on this host as well.
   */
  #reportForeignCommits(outcome: WaveCommitOutcome): void {
    for (const foreign of outcome.foreignCommits) {
      this.#options.stats.warmRequests += 1;
      if (
        this.#sink?.reportsCommits === true ||
        this.#options.route !== undefined
      ) {
        continue;
      }
      this.#options.server.noteExecutorCommit({
        space: foreign.space,
        seq: foreign.seq,
        class: "authored",
        sessionId: this.#holder,
        writes: foreign.writes,
        warm: true,
      });
    }
  }

  /**
   * Reports the wave's home commit at `seq` to the memory server: it
   * entered the store on the co-hosted engine plane, not through any
   * session, and the notice is what makes push fire (M4, derived commits
   * reach subscribers) and the feed carry it (the loop skips its own echo
   * by class and holder). A sink that reports its commits itself has
   * reported it.
   */
  #reportHomeCommit(seq: number): void {
    if (this.#sink?.reportsCommits === true) return;
    const records = Engine.selectCommitsSince(this.#options.engine, {
      fromSeq: seq - 1,
      limit: 1,
    });
    const record = records.find((entry) => entry.seq === seq);
    if (record === undefined) return;
    this.#options.server.noteExecutorCommit({
      space: this.#options.space,
      seq: record.seq,
      class: "derived",
      holder: this.#holder,
      sessionId: record.sessionId,
      writes: record.writes as AdmittedCommitNotice["writes"],
    });
  }

  /**
   * The wave's post-commit step: the open wave is told of the landed
   * commit, foreign commits are reported as warm requests, the seals
   * settle, the events the wave carried are released, the effects it sealed
   * reach the outbox, the watermark and the counters move, the view plan is
   * published when `publish` asks for it, and the outbox drains. A lease
   * lost at the commit parks the space here.
   */
  async #finishWave(
    runtime: Runtime,
    closing: WaveAccumulator,
    outcome: WaveCommitOutcome,
    finish: WaveFinishContext,
    publish: boolean,
  ): Promise<void> {
    const {
      exhausted,
      batchHead,
      drainedEvents,
      advanceTo,
      advanceSealed,
      settleAdvanceFrom,
      settleAdvanceGeneration,
    } = finish;
    if (outcome.aborted !== undefined) this.#barrierHead = undefined;
    if (finish.currency !== undefined) {
      // A record says the store holds what its piece computed, which is so
      // only once every contribution of the wave has landed.
      const committedWhole = outcome.aborted === undefined &&
        outcome.dispositions.every(({ kind }) => kind === "committed");
      if (committedWhole) {
        this.#currency?.store(finish.currency, outcome.seq);
      } else {
        // Nothing else brings the cycle that takes these records again.
        this.#currency?.owe(finish.currency);
        this.#pendingCurrencyWake = true;
        this.#feedArrived?.resolve();
      }
    }
    if (outcome.seq !== undefined) {
      this.#lastCommittedWaveSeq = outcome.seq;
      // A wave a seal opened while this commit was in flight took a basis
      // the commit has passed: the commit is noted to it, so the next
      // cycle's writes to the documents it wrote as the replica holds them
      // rebase rather than drop.
      this.#waveOpenNow()?.noteOwnWaveCommit(
        outcome.seq,
        closing.committedHomeKeys,
      );
    }
    // The EXPLICIT WARM REQUEST (serving-loop.md §1's third activation
    // trigger; RULED 2026-08-21): every foreign provisioning batch this
    // wave durably committed is reported to the co-hosted memory server
    // as a warm-marked authored admission — the serving-side
    // provisioning path telling the host it STAGED SETUP into another
    // space. The host activates a parked, SESSIONLESS target on it (the
    // carries-events arm's sibling), and the target's tenure takes the
    // staged instances as warm demand, so the setup derives — closing
    // the setup-after-park ordering race (the home-profile reload
    // residual: an authored admission alone activates nothing by
    // design, T11.Q7, and nothing else ever re-demanded the setup).
    // Reported on EVERY outcome shape: a wave that aborted AFTER some
    // foreign batches landed still staged that setup durably (§2b never
    // rolls a landed foreign commit back).
    this.#reportForeignCommits(outcome);
    const settledStart = performance.now();
    await closing.settled();
    timing.time(settledStart, "executor", "wave", "settled");
    // The stream entries whose `needs-attention` notice this wave carried,
    // taken before the reconciliation forgets them.
    const noticedEntries = new Set<string>();
    for (const [eventId, pending] of this.#pendingAttentionNotices) {
      if (pending.wave !== closing) continue;
      noticedEntries.add(
        runEventKey({
          sidecarId: pending.sidecarId,
          seq: pending.seq,
          eventId,
        }),
      );
    }
    this.#reconcileDeliveryWritesAfterWave(closing);
    // A normal handler consequence clears `deliveryDeferral` in the same
    // accepted contribution that marks the entry. Retire the lease-local
    // mirror only after the wave reports that event committed; a requeued
    // event must keep its checkpoint and failed-state age.
    for (const eventId of outcome.committedEventIds) {
      if (!this.#deliveryCheckpoints.has(eventId)) continue;
      this.#setActiveDeliveryCheckpoint(eventId, undefined);
      this.#cancelDeliveryFailureWake(eventId);
      this.#uncommittedDeliveryFailureEpochs.delete(eventId);
      this.#deliveryCleanAttempts.delete(eventId);
      this.#deliveryRecoveryAttempts.delete(eventId);
    }
    // The drain's in-flight guard: the store has now spoken for every
    // event this wave carried — committed (its mark landed) or requeued
    // (its contributions withdrawn: lease-lost, rejected, foreign-failed,
    // raced — every abort arm reports its event-handler contributions as
    // requeued). Either way a later drain may queue the entry again if it
    // is still pending. Released is the copy that sealed into THIS wave,
    // or a notice staged for a wave not yet known; a copy sealed into a
    // later wave, or one still queued, is another wave's to release
    // (see #drainInFlight).
    const releasedBy = (eventId: string) => {
      const guard = this.#drainInFlight.get(eventId);
      return guard !== undefined && guard.phase === "marked" &&
        (guard.wave === undefined || guard.wave === closing);
    };
    for (const eventId of outcome.committedEventIds) {
      if (releasedBy(eventId)) this.#drainInFlight.delete(eventId);
      this.#requeueCatchUp.delete(eventId);
    }
    // A failed event's record goes once its own entry has its consequence.
    // The outcome names events by id alone, which another stream's pending
    // entry may carry too (events.md §4), so the store says which entry it
    // was.
    const failedEvents = this.#options.failedEvents;
    if (failedEvents !== undefined && failedEvents.size > 0) {
      const committed = new Set(outcome.committedEventIds);
      for (const [key, { event }] of failedEvents) {
        if (!committed.has(event.eventId)) continue;
        const stored = this.#storedStreamEntry(
          event.sidecarId,
          event.eventId,
          event.seq,
        );
        if (stored === undefined || stored.consequenced === true) {
          failedEvents.delete(key);
        }
      }
    }
    for (const eventId of outcome.requeuedEventIds) {
      if (releasedBy(eventId)) this.#drainInFlight.delete(eventId);
    }
    // The catch-up gate (serving-loop.md §3d): every doc each requeue of
    // the event names, at the seq that staled a read of it. The re-drain
    // waits until the replica has taken each listed seq, so a doc named
    // twice holds it to the newer one.
    for (const { eventId, scopeKeyIdentity, docs } of outcome.requeueCatchUp) {
      const gate = this.#requeueCatchUp.get(eventId) ?? {
        ...(scopeKeyIdentity === undefined ? {} : { scopeKeyIdentity }),
        docs: [],
      };
      for (const doc of docs) gate.docs.push(doc);
      this.#requeueCatchUp.set(eventId, gate);
    }
    // A row-label refusal is raised by the store transaction itself, after
    // the handler transaction has sealed into this wave. The accumulator
    // carries the exact failed operation's owner back here because resolving
    // every sealed transaction as a generic withdrawal loses that producer
    // type. Only this positively evidenced no-commit outcome enters the
    // commit-finalization policy as permanent.
    for (const failure of outcome.provenNoCommitDeliveryFailures) {
      const entry = this.#storedStreamEntry(
        failure.streamEntry.sidecarId,
        failure.eventId,
        failure.streamEntry.seq,
      );
      if (entry === undefined || entry.consequenced === true) continue;
      this.#recordDeliveryFailure(
        runtime,
        entry,
        failure.streamEntry,
        failure,
        "commit-finalization",
      );
    }
    // An event whose run the wave refused on its own, the rejection naming
    // no operation, enters the same policy with nothing showing the refusal
    // is permanent: one clean retry, a retry on each input, and a
    // `needs-attention` notice once its failed-state budget is spent
    // (events.md §5), rather than a replay in every wave. A refused
    // `needs-attention` notice is not such a run: its write failure holds
    // the event already, until a later input.
    for (const { eventId, streamEntry } of outcome.isolatedRejections) {
      if (
        noticedEntries.has(
          runEventKey({
            sidecarId: streamEntry.sidecarId,
            seq: streamEntry.seq,
            eventId,
          }),
        )
      ) {
        continue;
      }
      const entry = this.#storedStreamEntry(
        streamEntry.sidecarId,
        eventId,
        streamEntry.seq,
      );
      if (entry === undefined || entry.consequenced === true) continue;
      this.#recordDeliveryFailure(
        runtime,
        entry,
        streamEntry,
        {
          failureClass: "unknown",
          recoveryEpoch: "wave-commit-rejected",
          permanentEvidence: false,
        },
        "commit-finalization",
      );
    }
    // The effect handoff (stage G, serving-loop.md §3): external effects
    // go to the outbox POST-commit. Taken off the map here either way;
    // the lease-lost branch below parks, so its batches are simply
    // dropped — the runtime dies with the wave (crash-equivalent, memo
    // re-miss covers the effect on re-activation).
    const pendingEffects = this.#pendingEffectsByWave.get(closing);
    this.#pendingEffectsByWave.delete(closing);

    const stats = this.#options.stats;
    stats.waves += 1;
    if (exhausted) {
      stats.wavesBudgetExhausted += 1;
      logger.debug?.("wave-budget-exhausted", () => [
        `space ${this.#options.space} exhausted the flush deadline: ` +
        `batchHead ${batchHead}, wave seq ${outcome.seq}, ` +
        `total ${stats.wavesBudgetExhausted}`,
      ]);
    }
    stats.supersededWrites += outcome.supersededWrites;
    stats.events.orphanDeliveriesRefused += outcome.orphanDeliveriesRefused;
    stats.events.staleReadRequeues += outcome.staleReadRequeues;
    stats.events.streamOrderRequeues += outcome.streamOrderRequeues;
    // Phase 3: a REQUEUED event's consequence contribution was rolled
    // back whole — its entry stays unconsequenced and durable, so the
    // next wave's scan re-finds and re-runs it (serving-loop.md §3d's
    // requeue arm; C8b). The same re-arm covers any drained event whose
    // seal failed transiently: its entry, too, is still pending.
    if (
      (outcome.requeuedEventIds?.length ?? 0) > 0 ||
      ((drainedEvents > 0 || outcome.seq !== undefined) &&
        Engine.selectPendingStreamEventDocs(this.#options.engine).length > 0)
    ) {
      // Re-arm sources: a REQUEUED event (its entry stayed pending); a
      // drained event whose seal failed transiently; a wave that
      // COMMITTED same-space emitted entries (LT1's budget-exhausted
      // fallback — the entry is durable input, the next wave processes
      // it); and an entry held behind an earlier arrival this wave
      // consequenced, which armed no backstop of its own (events.md §5).
      this.#eventScanOwed = true;
    }
    // Stage G, post-commit: hand the wave's sealed effects to the
    // outbox BEFORE anything below can throw (a failed commit-record
    // fetch must not leak effects with the runtime still alive) — but
    // ONLY when the wave did not ABORT (round-2 thread 3:
    // `outcome.aborted === undefined`, which is a committed wave OR a
    // vacuous zero-contribution one — the effect-only batches of
    // thread 1 ride the latter; their claim writes were no-ops against
    // already-durable state, so nothing was withdrawn). A REJECTED or
    // FOREIGN-FAILED wave discards its batches instead: its sealed
    // claim writes (pending/requestHash) were WITHDRAWN, so firing
    // would egress network work for claims that never became durable,
    // and the completion would write result cells whose pending state
    // rolled back — the input-driven retry (the re-run re-seals and
    // re-enqueues into a later wave) is the sanctioned path. The
    // lease-lost arm parks below and discards with the dying runtime
    // (crash-equivalent, memo re-miss covers). Within a COMMITTED
    // wave, per-contribution withdrawals keep the ruled at-least-once
    // posture: the withdrawn action re-runs and re-enqueues (deduped
    // in flight), and completion writes are hash-guarded against
    // current inputs (serving-loop.md §4).
    if (
      outcome.aborted === undefined &&
      pendingEffects !== undefined && pendingEffects.length > 0
    ) {
      this.#outbox?.admitSealedEffects(pendingEffects);
    } else if (pendingEffects !== undefined) {
      for (const batch of pendingEffects) {
        abandonRunnerAcceptanceEffects(batch.effects, outcome.aborted);
      }
    }
    if (outcome.aborted === "lease-lost") {
      // PARK, never continue (W-soundness): the abort WITHDREW the
      // wave's sealed derivations, nothing re-arms their producers in
      // place (no revert consumer; the inputs did not change), and
      // #coverageHead has already claimed the input batch — a continued
      // loop would mint a watermark-only advance next cycle over demanded
      // derivations that never re-ran, making waitForSettled lie until the
      // next input change. Re-activation's fresh-runtime recompute-on-demand
      // is the ONLY post-abort recovery arm (serving-loop.md §6 step 2:
      // a demanded pull recomputes regardless).
      logger.warn("wave-aborted", () => [
        "wave aborted: lease lost mid-wave; parking " +
        "(serving-loop.md §2)",
      ]);
      await this.park("lease-lost-abort");
      return;
    }
    if (outcome.aborted === "space-deleted") {
      // The engine refused the home commit for the space's deletion, the
      // backstop for a deletion committed through another process, whose
      // commit the host never announces (serving-loop.md, "A deleted
      // space"). The tenure ends for good, as on the host's notice.
      logger.warn("wave-aborted", () => [
        "wave aborted: the space is deleted; ending the tenure",
      ]);
      await this.park(SPACE_DELETED_PARK);
      return;
    }
    if (outcome.seq !== undefined) {
      bumpDerivedCommits(stats, String(this.#options.space));
      this.#wavesCommitted += 1;
      this.#options.onWaveCommitted?.();
      // (d′): a derived commit after a growth wake is the
      // structural-growth landing for the attributed input (checked
      // BEFORE this wave's own coverage rewrites #lastCovered).
      this.#recordGrowthLanding();
      // Advance-only commits join the contiguous tail but never arm the latch.
      this.#recordOwnDerivedCommit(
        outcome.seq,
        closing.contentContributionCount > 0,
      );
      if (advanceSealed) {
        const advancedFrom = this.#watermark;
        this.#watermark = advanceTo;
        if (exhausted) stats.exhaustedAdvances += 1;
        if (this.#barrierHead !== undefined && this.#barrierHead <= advanceTo) {
          this.#barrierHead = undefined;
        }
        this.#recordSettleCoverage(advanceTo);
        for (const seq of this.#ownDerivedSeqs) {
          if (seq <= advanceTo) this.#ownDerivedSeqs.delete(seq);
        }
        if (
          settleAdvanceFrom !== undefined &&
          closing.contentContributionCount === 0
        ) {
          // Content folded into this wave keeps the latch armed and is not
          // counted as an advance-only commit. A standalone completion after
          // the target was chosen also keeps the latch armed, but this wave
          // still counts: its own commit carried only the watermark advance.
          if (settleAdvanceGeneration === this.#ownContentGeneration) {
            this.#settleAdvanceOwed = false;
          }
          stats.settleAdvances.count += 1;
          stats.settleAdvances.lastDelta = advanceTo - settleAdvanceFrom;
          stats.settleAdvances.series.push({
            space: String(this.#options.space),
            from: settleAdvanceFrom,
            to: advanceTo,
            at: performance.now(),
          });
          if (stats.settleAdvances.series.length > SETTLE_SERIES_MAX) {
            stats.settleAdvances.dropped += stats.settleAdvances.series.length -
              SETTLE_SERIES_MAX;
            stats.settleAdvances.series.splice(
              0,
              stats.settleAdvances.series.length - SETTLE_SERIES_MAX,
            );
          }
          logger.debug?.("settle-advance", () => [
            `space ${this.#options.space}: drain-settle quiescence ` +
            `advance W ${advancedFrom} → ${advanceTo} (S1, RULED ` +
            "2026-08-19) — tail derivations covered without an " +
            "authored input",
          ]);
        }
      }
      this.#reportHomeCommit(outcome.seq);
    }

    if (publish && outcome.aborted === undefined) {
      // The documents this wave committed reach the sessions before the
      // planner takes the thread: at quiescence the planner walks every
      // viewing session's UI, which on a co-hosted server is time the
      // memory server cannot spend sending the frames those documents owe.
      // A settle the deadline cut plans nothing a session already holds a
      // selection for, so its frames keep the refresh's own turn.
      // The flush only orders work the memory server's own refresh turn would
      // do anyway, and the wave is already durable, so a failed flush is
      // logged and the plan and the outbox drain still run.
      if (!exhausted && this.#active && this.#runtime === runtime) {
        try {
          await this.#options.server.flushSessions([this.#options.space]);
        } catch (error) {
          logger.warn("view-plan-session-flush-failed", () => [
            `space ${this.#options.space}: the session flush before the view ` +
            "plan failed; the plan publishes over the refresh's own turn",
            error,
          ]);
        }
        if (!this.#active || this.#runtime !== runtime) return;
      }
      await this.#publishViewPlan(runtime, !exhausted);
    }

    // Drain the durable append rows (FP1): after a wave that landed
    // appends, and after any earlier drain left rows behind (a
    // transport-failed delivery on a long-lived active space must not
    // wait for the next appends-carrying wave or a re-activation —
    // quiet cycles re-drain too, see the early return above).
    // Co-hosted delivery is an engine commit, not a network await.
    await this.#drainOutboxAppends(
      closing.hasOutboundAppends && outcome.seq !== undefined,
    );
  }

  /** The FP1 drain step, shared by the post-commit path and the
   * quiet-cycle owed retry (round-2 thread 9): deliver pending durable
   * append rows when this wave landed new ones or an earlier drain
   * left rows behind; remember `remaining > 0` so the next cycle
   * retries without fresh input. */
  async #drainOutboxAppends(hasNewAppends: boolean): Promise<void> {
    if (!hasNewAppends && !this.#outboxDrainOwed) return;
    const outboxStart = performance.now();
    try {
      const drained = await this.#outbox?.deliverPendingAppends();
      this.#outboxDrainOwed = (drained?.remaining ?? 0) > 0;
    } catch (error) {
      this.#outboxDrainOwed = true;
      logger.warn("append-drain-failed", () => [
        "outbox drain failed; rows kept for re-send",
        error,
      ]);
    } finally {
      timing.time(outboxStart, "executor", "wave", "outbox");
    }
  }

  /** Publishes the space's view plan, timed as the cycle's `publish` phase.
   * `quiescent` says whether the settlement it follows reached quiescence
   * rather than the flush deadline, which decides whether the publisher
   * walks an invalidated UI again or plans over its last walk. */
  async #publishViewPlan(runtime: Runtime, quiescent: boolean): Promise<void> {
    const publishStart = performance.now();
    this.#readViewUnanswered = await this.#viewPlanPublisher.publish(
      runtime,
      this.#options.server,
      this.#options.space,
      {
        quiescent,
        settled: (handle) => quiescent && this.#readViewSettled(handle),
      },
    );
    timing.time(publishStart, "executor", "wave", "publish");
  }

  /**
   * Whether the `read` view `handle` names has its answer: the last demand pass
   * included it, and the loop owes nothing since. A view that pass did not list
   * registered after it, and waits for the pass of the cycle
   * `#readViewAnswerDue` runs.
   */
  #readViewSettled(handle: SessionViewHandle): boolean {
    return this.#nothingOwed() &&
      this.#demandedReadViews.has(viewLifetimeKey(handle));
  }

  /**
   * Whether a cycle run now can answer a `read` view the last publish could
   * not. Whatever is still owed wakes the loop when it arrives; once nothing
   * is, what stood in the way was a settlement the flush deadline cut or a
   * demand pass that did not list the view, and no input follows either of
   * those to wake the loop.
   */
  #readViewAnswerDue(): boolean {
    return this.#readViewUnanswered && this.#nothingOwed();
  }

  /**
   * Whether the settlement that just ended leaves this loop owing nothing it
   * knows of: its demand pass saw every demand note, including the one a view
   * registering sends, and no commit, load or input is outstanding.
   */
  #nothingOwed(): boolean {
    return this.#demandNoteGeneration === this.#passDemandNoteGen &&
      !this.#pendingDemandWake && !this.#pendingStructureRetryWake &&
      !this.#pendingCurrencyWake &&
      this.#structureLoadPass === undefined &&
      this.#commitInFlight === undefined && !this.#hasWorkBesidesOwnEchoes();
  }

  /** Dispose the serving runtime under a DEADLINE (park liveness — the
   * lunch-wall mechanism): a serving runtime killed mid-wave can hang
   * `runtime.dispose()` forever (its loopback loads died with the
   * crashed wave), and a park gated on that dispose never resolves
   * `#parked` — every recovery the host chains behind `whenParked`
   * (`#reactivateAfterPark`) then
   * waits for eternity and the space is never served again, while
   * events keep appending durably. By the time dispose runs, the park's
   * semantic obligations are already met: the loop is stopped, the wave
   * abandoned, the seal chain drained — crash-equivalent teardown is
   * the sanctioned model for abandoned waves. So an overrunning dispose
   * is ABANDONED: logged loudly with the park bracket diagnostics,
   * counted (§7 `parkDisposeTimeouts`), its eventual completion or
   * failure logged when it lands; the park completes regardless (lease
   * released, `#parked` resolved, recovery unblocked). */
  async #disposeRuntimeTimeboxed(
    reason: string,
    inFlight: CommitInFlight | undefined,
  ): Promise<void> {
    this.#viewPlanPublisher.dispose();
    const dispose = this.#disposeRuntime;
    if (dispose === undefined && inFlight === undefined) return;
    // A commit the park took over settles ahead of the dispose, under the
    // same deadline: park never waits on a sink without bound, and a stalled
    // commit is abandoned with the dispose, its late outcome logged.
    const settleInFlight = async () => {
      if (inFlight === undefined) return;
      let outcome: WaveCommitOutcome;
      try {
        outcome = await inFlight.outcome;
      } catch {
        return;
      }
      this.#reportForeignCommits(outcome);
      if (outcome.seq !== undefined) this.#reportHomeCommit(outcome.seq);
      await inFlight.closing.settled();
    };
    const pending = (async () => {
      await settleInFlight();
      await dispose?.();
    })();
    // A dispose that fails in time rejects here, for the caller's
    // park-dispose-failed arm to log.
    await awaitDisposeTimeboxed(pending, {
      policy: this.#options.policy,
      stats: this.#options.stats,
      space: this.#options.space,
      overrun: (timeoutMs) =>
        `space ${this.#options.space}: runtime dispose overran ` +
        `${timeoutMs}ms during park (${reason})` +
        (inFlight === undefined
          ? ""
          : ", a wave commit in flight ahead of it") +
        "; abandoning the factory handle and completing the park — loop " +
        "stopped, wave abandoned, seal chain drained; lease releases and " +
        "whenParked resolves now (park liveness)",
    });
  }

  /** Park (serving-loop.md §1): release the lease, and either hand the
   * runtime to `retainParkedRuntime` — an idle park, when the caller keeps
   * it — or dispose it, as every other park does. Once the park
   * completes, the host re-activates a space that still meets the ACTIVE
   * criteria, unless a rival's lease caused the park or the park is
   * `SPACE_DELETED_PARK`, which ends the space's tenures for good. */
  async park(reason: string): Promise<void> {
    // A park already in flight — the loop's idle park runs unawaited — is
    // what a second caller waits for: the host's close must not return while
    // a tenure is still disposing. Before any park, a not-yet-active server
    // has nothing to wait for.
    if (!this.#active) {
      return this.#parkRequested ? this.#parked.promise : undefined;
    }
    await this.#parkResources(reason);
  }

  async #parkResources(reason: string): Promise<void> {
    const wasActive = this.#active;
    if (reason === SPACE_DELETED_PARK) this.#endedForDeletion = true;
    // Only an idle park offers the runtime on (serving-loop.md §1,
    // "Parking"): the loop settled, nothing was queued, and no session
    // demanded anything, so the runtime holds a served state a successor
    // can take up as it stands. A runtime whose sessions read spaces at the
    // owner's own toolshed is not offered: the next tenure reads the site
    // table again, and its sessions would stay where this one's table put
    // them (serving-loop.md §2, "A space hosted by the owner's own toolshed").
    const offerRuntime = reason === "idle" && wasActive &&
      this.#runtime !== undefined &&
      this.#options.retainParkedRuntime !== undefined &&
      (this.#ownerHosts === undefined || this.#ownerHosts.size === 0);
    this.#active = false;
    this.#parkRequested = true;
    this.#nextRest.resolve();
    this.#structureLoadAbort.abort();
    if (wasActive) {
      this.#options.stats.activeSpaces = Math.max(
        0,
        this.#options.stats.activeSpaces - 1,
      );
    }
    if (this.#deferredRescanTimer !== undefined) {
      clearTimeout(this.#deferredRescanTimer);
      this.#deferredRescanTimer = undefined;
    }
    this.#feedArrived?.resolve();
    for (const queued of this.#lifecycleVerbs.splice(0)) {
      queued.reject(new Error(LIFECYCLE_VERB_SPACE_PARKED));
    }
    // The drain's in-flight copies die with the scheduler queue below.
    this.#drainInFlight.clear();
    this.#requeueCatchUp.clear();
    this.#eventVisibilityFloor = undefined;
    this.#barrierHead = undefined;
    for (const timer of this.#deliveryFailureWakeTimers.values()) {
      clearTimeout(timer);
    }
    this.#deliveryFailureWakeTimers.clear();
    for (const eventId of [...this.#programClosureGraces.keys()]) {
      this.#endProgramClosureGrace(eventId);
    }
    this.#programClosureWaits.clear();
    // A waiting entry is dispatched afresh by the next tenure, which judges
    // it against the state it finds: the commit that would have woken it can
    // land while no tenure is watching.
    for (const cancel of this.#notRunWatchCancels.values()) cancel();
    this.#notRunWatchCancels.clear();
    this.#notRunWaits.clear();
    this.#notRunWaiting.clear();
    for (const eventId of [...this.#deliveryCheckpoints.keys()]) {
      this.#setActiveDeliveryCheckpoint(eventId, undefined);
    }
    this.#pendingDeliveryCheckpointWrites.clear();
    this.#pendingAttentionNotices.clear();
    this.#deliveryInputWakes.clear();
    this.#deliveryCleanAttempts.clear();
    this.#deliveryRecoveryAttempts.clear();
    this.#deliveryCheckpointWriteBlocked.clear();
    this.#attentionSealWriteBlocked.clear();
    this.#deliveryWriteBlockedAt.clear();
    this.#uncommittedDeliveryFailureEpochs.clear();
    if (offerRuntime) this.#leaveDemandedEntities(this.#runtime!);
    this.#demandedRoots.clear();
    this.#readRootKeys.clear();
    this.#demandersByKey.clear();
    this.#demandedPairCount = 0;
    this.#pieceRootByDemandKey.clear();
    this.#pieceRootAddressByDemandKey.clear();
    this.#seededDemanders.clear();
    this.#sessionDemandCounts.clear();
    this.#sessionDemandByKey.clear();
    this.#passedOverOwnedCells.clear();
    this.#passedOverByRoot.clear();
    this.#keysByRootId.clear();
    this.#keysByResolvedRoot.clear();
    this.#demandRegistryChanged();
    this.#enclosingRootsByDemandKey.clear();
    this.#enclosingRootsByOwningRoot.clear();
    this.#demandRootAddresses.clear();
    this.#rootsAwaitingFirstLoad.clear();
    // No run of this tenure reads another space any longer.
    this.#carriedDemand?.withdraw();
    this.#carriedDemandPairs = undefined;
    // The registry is empty, so the next tenure's first pass reconciles
    // every key it reads.
    this.#demandMirror.clear();
    this.#demandFullReconcile = true;
    this.#pendingDemandWake = false;
    // MINOR-2: fold any demand-root delta since the last pass BEFORE the
    // runtime (and its counters) are disposed below, so a transition after
    // the final pass of this tenure is not lost.
    this.#foldDemandRootDelta();
    // MINOR-7: the settle-attribution state is the tenure's, and goes with
    // it: nothing the park leaves running records a settle.
    this.#pendingSettles.clear();
    this.#lastCovered = undefined;
    this.#pendingStructureLoads.clear();
    this.#structureLoadPass = undefined;
    this.#structureLoadChangedDocs = undefined;
    this.#terminalStructureLoads.clear();
    this.#failedStartRoots.clear();
    this.#followedOrigins.clear();
    this.#originFollowsInFlight.clear();
    this.#originFollowsSettled.clear();
    this.#movedOrigins.clear();
    this.#rearmedAwaitingSettle.clear();
    this.#rearmSeqsUnderRetry.clear();
    this.#rearmSeqsAwaitingFollow.clear();
    this.#pendingStructureRetryWake = false;
    this.#currency = undefined;
    this.#unproducedReadsSeen = 0;
    this.#upstreamStalledRests = 0;
    this.#upstreamRecordBlocked = false;
    this.#pendingCurrencyWake = false;
    clearTimeout(this.#currencyExpiryTimer);
    this.#currencyExpiryTimer = undefined;
    this.#currencyExpiryAt = undefined;
    // Phase 5: foreign engine resolutions die with the tenure, since the
    // memory server may close their engines once it has ended.
    this.#foreignEngines.clear();
    // A commit in flight lands or fails on its own, and the park takes it
    // over from the cycle that started it: the store holds whatever it
    // committed whatever the tenure does next, so its commits are reported
    // as a finished wave's are, and its seals settle before the runtime
    // they sit in is disposed, under the dispose deadline
    // (`#disposeRuntimeTimeboxed`). Its other bookkeeping goes with the
    // tenure, as a wave's does when the loop dies mid-commit, and the next
    // tenure recomputes on demand.
    const inFlight = this.#commitInFlight;
    this.#commitInFlight = undefined;
    const wave = this.#currentWave;
    this.#currentWave = undefined;
    await this.#sealChain;
    await this.#carriedDemand?.settled;
    wave?.abandon(`parked: ${reason}`);
    // Nothing sealed into this tenure's waves commits now: a barrier
    // waiting on one has nothing left to wait for.
    this.#uncommittedWaves.clear();
    for (const barrier of this.#sealBarriers.splice(0)) barrier.resolve();
    // An effect this tenure admitted and has not retired is tied to the
    // outbox closed below. A held dispatch is dropped there, and only a
    // fresh runtime's memo re-miss fires it again; a dispatched one
    // completes after the close, and a successor would commit that
    // completion without the identity carriage this outbox holds for it.
    const effectsSettled = (this.#outbox?.inflightCount ?? 0) === 0 &&
      [...this.#pendingEffectsByWave.values()].every((batches) =>
        batches.length === 0
      );
    // Stage G: an abandoned wave's deferred effects are DISCARDED with
    // it — the runtime below is disposed, so this is the
    // crash-equivalent path §4/§6 already cover (the effect re-misses
    // from memo keys on re-activation). In-flight effect work is not
    // awaited (park never awaits the network); its writebacks fail
    // against the disposed runtime and are caught by the builtins.
    for (const batches of this.#pendingEffectsByWave.values()) {
      for (const batch of batches) {
        abandonRunnerAcceptanceEffects(batch.effects, reason);
      }
    }
    this.#pendingEffectsByWave.clear();
    // Phase 6: wake budget-held dispatches into the closed check so
    // they DROP (the crash-equivalent path) instead of firing network
    // work for the runtime the park disposes.
    this.#outbox?.close();
    this.#outbox = undefined;
    let detached = false;
    try {
      if (this.#runtime !== undefined) {
        this.#runtime.asyncWorkObserver = undefined;
        this.#runtime.effectMemoObserver = undefined;
        this.#runtime.connectedSessionProbe = undefined;
        this.#runtime.notifyServedIntentSealFailure = undefined;
        this.#runtime.pieceStartCommitFailureObserver = undefined;
        this.#runtime.pieceOriginFollowed = undefined;
        this.#runtime.sealsCommitted = undefined;
        this.#runtime.storageManager.loadRecoveryObserver = undefined;
        // The shadow-flip wake dies with the tenure (a late flip on a
        // disposing replica must not poke a parked loop's stale wait).
        this.#runtime.storageManager.open(this.#options.space).replica
          .shadowFlipObserver = undefined;
      }
      this.#runtime?.clearSealDestination();
      detached = true;
    } catch (error) {
      logger.warn("park-runtime-cleanup-failed", () => [
        "runtime observer cleanup during park failed",
        error,
      ]);
    }
    // A runtime whose observers did not all detach still reports into this
    // tenure, one whose open wave was just abandoned holds runs its
    // scheduler counts as done whose writes never committed, and one with
    // effects unsettled holds work only a fresh runtime recovers; each is
    // disposed rather than offered on.
    if (
      !(offerRuntime && detached && wave === undefined && effectsSettled &&
        inFlight === undefined && this.#offerRuntime())
    ) {
      this.#refuseWritesWhileDisposing();
      try {
        await this.#disposeRuntimeTimeboxed(reason, inFlight);
      } catch (error) {
        logger.warn("park-dispose-failed", () => [
          "runtime dispose during park failed",
          error,
        ]);
      }
    }
    this.#runtime = undefined;
    this.#disposeRuntime = undefined;
    try {
      await this.#lease?.release();
    } catch (error) {
      // A release fails only where the port to the server's thread closed, on
      // which that thread releases the lease itself; what the park owes the
      // host is its completion below, which a throw here must not skip.
      logger.warn("park-release-failed", () => [
        `space ${this.#options.space}: releasing the lease during park ` +
        `(${reason}) failed`,
        error,
      ]);
    }
    this.#lease = undefined;
    logger.info?.("parked", () => [
      `space ${this.#options.space} parked (${reason})`,
    ]);
    this.#options.onParked?.(reason);
    this.#parked.resolve();
  }

  /**
   * Helper for `#parkResources()`, which offers the detached runtime to
   * `retainParkedRuntime` and returns whether it was kept. The store head
   * it records is read after the tenure's last seal settled, so it covers
   * everything the tenure committed. A runtime that tried to write after
   * the park is not offered.
   */
  #offerRuntime(): boolean {
    if (this.#refusedWriteAfterPark) return false;
    const runtime = this.#runtime!;
    const dispose = this.#disposeRuntime!;
    this.#viewPlanPublisher.dispose();
    try {
      this.#retainedAs = this.#options.retainParkedRuntime!({
        runtime,
        dispose,
        space: this.#options.space,
        head: Engine.serverSeq(this.#options.engine),
      });
    } catch (error) {
      logger.warn("park-retain-failed", () => [
        `space ${this.#options.space}: retaining the parked runtime failed; ` +
        "disposing it instead",
        error,
      ]);
      return false;
    }
    return this.#retainedAs !== undefined;
  }

  /**
   * Helper for `#parkResources()`, which has the runtime it is about to
   * dispose close its transactions into this tenure's own destination, whose
   * `seal()` refuses each one now that the tenure has parked. The dispose runs
   * the runtime's scheduler to idle, and a transaction opened with no
   * destination installed would commit straight to the store, outside any wave
   * and under no lease (serving-loop.md §2's stop-committing MUST). A runtime
   * that still has a destination installed already refuses: this tenure's,
   * where the park could not detach it, or the fence of a kept instance whose
   * keeping then failed.
   */
  #refuseWritesWhileDisposing(): void {
    const runtime = this.#runtime;
    if (runtime === undefined || runtime.sealDestinationInstalled) return;
    try {
      runtime.installSealDestination(this);
    } catch (error) {
      logger.warn("park-refusal-install-failed", () => [
        `space ${this.#options.space}: installing the refusing seal ` +
        "destination for the park's dispose failed; the runtime is disposed " +
        "without it",
        error,
      ]);
    }
  }

  /**
   * Helper for `#parkResources()`, which releases every demanded entity
   * this tenure entered on `runtime`'s scheduler before the runtime is
   * offered on. The successor tenure's demand pass enters what its own
   * sessions demand, so an entity left entered here would stay a demand
   * root that nothing ever leaves. Addressed as the demand pass addresses
   * a departed key.
   */
  #leaveDemandedEntities(runtime: Runtime): void {
    for (const key of this.#demandersByKey.keys()) {
      const sep = key.indexOf("\0");
      runtime.scheduler.leaveDemandedEntity({
        space: this.#options.space,
        id: key.slice(sep + 1),
        scope: scopeOfScopeKey(key.slice(0, sep)) as CellScope,
      });
    }
  }

  /**
   * Helper for `seal()` and `stageOutboundAppend()`, which records a write
   * refused because this tenure had parked: on this tenure while its
   * runtime has not been offered yet, and on the fenced instance holding
   * it once it has.
   */
  #noteRefusedWriteAfterPark(): void {
    this.#refusedWriteAfterPark = true;
    this.#retainedAs?.noteRefusedWrite();
  }
}
