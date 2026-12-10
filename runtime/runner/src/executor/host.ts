// The ExecutorHost (server-execution v2 stage F, serving-loop.md §1):
// one per process, or one per serving worker where the loop runs in
// workers, owning the activation policy and one SpaceServer per ACTIVE
// space it is given to serve. Wiring, by plane:
//
// - plane (b): the memory server's admission observer notifies the host
//   on any AUTHORED admission (an admission-side hook, never a poll) and
//   on session open; the host activates the space when it meets the
//   ACTIVE criteria — ≥1 live client session, undelivered events (an
//   event-carrying admission), or an EXPLICIT WARM REQUEST
//   (serving-loop.md §1's third trigger, RULED 2026-08-21): a
//   warm-marked admission notice, set only by the serving-side
//   provisioning path when its wave staged setup into the space, which
//   activates a sessionless target where an ordinary authored write
//   deliberately does not (T11.Q7's write-alone parking);
// - plane (c): lease acquire and release on the memory server's lease map
//   (the SpaceServer's cycle);
// - plane (d): admitted-commit records route to the space's SpaceServer
//   feed (self-echo skipped there by class + holder).
//
// A park racing an incoming commit self-heals: the hook re-fires on the
// next admission. Host boot discovery (stream head past eventWatermark ⇒
// undelivered events ⇒ activate) has nothing to discover until Phase 3;
// spaces activate on their first session, event, warm request, or
// session-implying authored admission.

import {
  type AdmittedCommitNotice,
  isServingSessionOf,
} from "@commonfabric/memory/v2/server";
import { acquireServerExecutionEnabler } from "@commonfabric/memory/v2";
import {
  type Engine,
  findSpaceDeletion,
  selectPendingStreamEventDocs,
  serverSeq,
} from "@commonfabric/memory/v2/engine";
import { getLogger } from "@commonfabric/logger";
import type { Runtime } from "../runtime.ts";
import type { MemorySpace } from "../storage/interface.ts";
import { ActionCostTable } from "./action-costs.ts";
import type { HostMemoryServer } from "./host-memory-server.ts";
import {
  type ParkedRuntimeHandle,
  ParkedServingRuntime,
} from "./parked-runtime.ts";
import { RoutedPlane, type RouteOptions } from "./routed-plane.ts";
import type { SpaceHostOrigins } from "./owner-space-hosts.ts";
import type { SeededSpaceHosts } from "./seeded-space-hosts.ts";
import { type RunEvent, runEventKey } from "./run-beacon.ts";
import { runInServingContext } from "./serving-context.ts";
import {
  awaitDisposeTimeboxed,
  type FailedEvents,
  LIFECYCLE_VERB_SPACE_PARKED,
  type LifecycleVerb,
  type RuntimeFactoryContext,
  SPACE_DELETED_PARK,
  SpaceServer,
  type SpaceServerOptions,
  type SpaceServerPolicy,
} from "./space-server.ts";
import {
  emptyServingLoopStats,
  refreshDeliveryCheckpointStats,
  registerServingLoopStatsProvider,
  type ServingLoopCounters,
  type ServingLoopStats,
} from "./stats.ts";
import { mergeServingLoopStats } from "./stats-merge.ts";

export type { LifecycleVerb } from "./space-server.ts";
export type {
  LifecyclePhaseTiming,
  LifecycleVerbRun,
} from "./lifecycle-verb.ts";

/**
 * Thrown by {@link ExecutorHost.runLifecycleVerb} when this process cannot
 * serve the space the verb names: the host is closed, or another holder on
 * this memory server has the space's execution lease.
 */
export class SpaceNotServedError extends Error {
  constructor(space: MemorySpace) {
    super(
      `space ${space} is not served by this process (host closed, or ` +
        "another holder has its execution lease)",
    );
    this.name = "SpaceNotServedError";
  }
}

const logger = getLogger("executor-host", { enabled: true, level: "warn" });

// The failure-park re-activation backoff (the lunch-wall cascade flag):
// with park liveness in place, a PERMANENTLY failing loop turns from
// zombie into crash-loop — every park of a space with demand chains a
// re-activation, each rebuilds a full runtime, fails, and parks.
// Streak-based exponential delay, the same 25·2^n shape as the
// commit-backpressure precedent (scheduler/backpressure.ts), capped; an
// idle park or a successfully committed wave clears the streak.
const DEFAULT_FAILURE_PARK_BACKOFF_BASE_MS = 25;
const DEFAULT_FAILURE_PARK_BACKOFF_MAX_MS = 30_000;

// Parked-runtime retention (serving-loop.md §1, "Parking"): how long, and
// how many, idle-parked runtimes the host keeps for their spaces' next
// tenures. The spec's paragraph states the memory each costs and why these
// defaults.
const DEFAULT_PARKED_RUNTIME_RETENTION_MS = 10 * 60_000;

/**
 * How many idle-parked runtimes a host keeps unless its policy says
 * otherwise, and how many workers a pool keeps for their parked runtimes
 * alone.
 */
export const DEFAULT_MAX_PARKED_RUNTIMES = 8;

/**
 * How long the host waits before rebuilding a space after its `streak`th
 * consecutive failure: `failureParkBackoffBaseMs` doubled per failure, up to
 * `failureParkBackoffMaxMs`, both from `policy` or the defaults above. The
 * serving worker's launcher paces a worker's restarts by the same shape.
 */
export const failureParkBackoffDelayMs = (
  streak: number,
  policy: SpaceServerPolicy | undefined,
): number => {
  const base = policy?.failureParkBackoffBaseMs ??
    DEFAULT_FAILURE_PARK_BACKOFF_BASE_MS;
  const max = policy?.failureParkBackoffMaxMs ??
    DEFAULT_FAILURE_PARK_BACKOFF_MAX_MS;
  return Math.min(max, base * 2 ** Math.min(streak - 1, 30));
};

/**
 * Whether an admitted commit into a space nothing serves starts a tenure
 * there (serving-loop.md §1's ACTIVE criteria): an authored commit that
 * carries events, or the warm mark of a provisioning wave, or lands while a
 * client session is live on the space, which `hasLiveSessions` reports.
 * Every other commit leaves the space parked.
 */
export const admissionActivates = (
  notice: AdmittedCommitNotice,
  hasLiveSessions: () => boolean,
): boolean => {
  if (notice.class !== "authored") return false;
  if ((notice.eventAppends?.length ?? 0) > 0 || notice.warm === true) {
    return true;
  }
  return hasLiveSessions();
};

/**
 * Whether an admitted commit wrote its space's access-list document, the
 * one input to the verdict that revokes a session.
 */
export const writesSpaceAcl = (notice: AdmittedCommitNotice): boolean =>
  notice.writes.some((write) => write.id === `of:${notice.space}`);

/**
 * What a host holds: `busy` while it serves, starts, ends or re-evaluates a
 * tenure, or holds a notice for a tenure to come; `parked` while it holds
 * nothing but runtimes kept from idle parks; `vacant` while it holds nothing
 * at all.
 */
export type HostOccupancy = "busy" | "parked" | "vacant";

export type ExecutorHostOptions = {
  server: HostMemoryServer;

  /** The service identity (DID) DR1 holders are minted from — also the
   * loopback sessions' principal (the read-row admission matches it,
   * protocol.md §2). */
  serviceIdentity: string;

  /** Build a serving runtime for one space over the loopback plane. The
   * factory owns auth and runtime options; it MUST pass
   * `experimental: { serverExecution: true }`. `context` is what the
   * SpaceServer hands its factory (see SpaceServerOptions.createRuntime):
   * a factory that reads the home space before returning installs
   * `context.storeReadThrough` on its storage manager first. The host counts
   * the runtime's action runs toward its action costs from the moment the
   * factory returns it, so a run the factory itself waits on is not
   * counted. */
  createRuntime: (
    space: MemorySpace,
    context: RuntimeFactoryContext,
  ) => Promise<{
    runtime: Runtime;
    dispose: () => Promise<void>;
  }>;

  policy?: SpaceServerPolicy;

  /** The RULED test switch for the tenure's space-root ensure (OW45
   * arm-B stage 1, RULED 2026-08-24 — see SpaceServerOptions.
   * ensureSpaceRoots): default ON (production posture); `false`
   * disables it for every SpaceServer this host builds. A
   * whole-instance switch — per-space discrimination is deferred by
   * the same ruling. */
  ensureSpaceRoots?: boolean;

  /** Forwarded internal deterministic-verification seam. */
  decorateWaveCommitSink?: SpaceServerOptions["decorateWaveCommitSink"];

  /** Forwarded to every SpaceServer this host builds; see
   * `SpaceServerOptions.createWaveCommitSink`. */
  createWaveCommitSink?: SpaceServerOptions["createWaveCommitSink"];

  /**
   * The deployment's route to each space's owner
   * (`serving-loop.md` §2). Present, the host sends every
   * crossing into a space other than the one a tenure serves through that
   * space's owner, over a routed plane it keeps for its life; absent, every
   * crossing goes through this process's server.
   */
  route?: RouteOptions;

  /**
   * The origins at which a space's owner's site table may place their spaces
   * on their own toolshed, forwarded to every SpaceServer this host
   * builds (`SpaceServerOptions.spaceHostOrigins`). Given only with a route.
   */
  spaceHostOrigins?: SpaceHostOrigins;

  /**
   * The spaces at a host the launch names, each with that host, forwarded to
   * every SpaceServer this host builds (`SpaceServerOptions.spaceHostMap`).
   * Given only with a route.
   */
  spaceHostMap?: SeededSpaceHosts;

  /** DIAGNOSTIC (tests): forwarded to every SpaceServer this host
   * builds, with the space it serves — see `SpaceServerOptions`. */
  onWaveCycle?: (space: MemorySpace) => void;

  /** DIAGNOSTIC (tests): forwarded the same way — the end of a drain
   * pass, with the space it ran in and the number of events it
   * queued. */
  onEventDrainPass?: (space: MemorySpace, queued: number) => void;

  /** DIAGNOSTIC (tests): forwarded the same way — a served dispatch
   * that deferred, with the space it deferred in. */
  onEventDeferred?: (space: MemorySpace) => void;

  /** DIAGNOSTIC (tests): forwarded the same way — the event whose
   * re-drain the in-flight guard turned away, with the space that
   * turned it away. */
  onDrainInFlightSkip?: (space: MemorySpace, eventId: string) => void;

  /** DIAGNOSTIC (tests): each tenure's park, with the space and the
   * reason. The host's own `onParked` handling is unaffected. */
  onSpaceParked?: (space: MemorySpace, reason: string) => void;

  /** DIAGNOSTIC (tests): forwarded to every SpaceServer this host
   * builds — see `SpaceServerOptions`. */
  onEffectRetired?: () => void;

  /** DIAGNOSTIC (tests): called as each activation attempt ends, with
   * how it ended — `active` once the space's SpaceServer is serving,
   * `refused` when the tenure declined (no lease, nothing to serve),
   * `failed` when it threw. Activation is driven from the admission feed
   * and from session opens and finishes on neither of their edges. See
   * `docs/development/waiting-in-tests.md`. */
  onActivationSettled?: (
    space: MemorySpace,
    outcome: "active" | "refused" | "failed",
  ) => void;

  /**
   * Called with the host's {@link HostOccupancy} each time it has changed,
   * once the work that changed it has run to its next suspension, so that
   * what starts and ends within one stretch of work reports its outcome
   * alone. Whoever started the host decides by it whether to keep the host.
   */
  onOccupancyChanged?: (occupancy: HostOccupancy) => void;
};

export class ExecutorHost {
  readonly #options: ExecutorHostOptions;
  readonly #spaces = new Map<string, SpaceServer>();
  readonly #activating = new Map<string, Promise<void>>();

  /** Records for a space's next SpaceServer, drained into its feed at
   * registration: the admission that starts an activation, records
   * admitted while one is in flight (an admission racing activation must
   * never be dropped — its seq may pass the activation's scan head), warm
   * notices racing a park, and the warm requests of a tenure that ended
   * without serving them (see `#endTenure`). */
  readonly #pendingNotices = new Map<string, AdmittedCommitNotice[]>();

  /**
   * The events, by space, whose handlers the space's tenures do not run but
   * write the failure of as the consequence (`failEvent()`), shared by each of
   * the space's tenures in turn.
   */
  readonly #failedEvents = new Map<string, FailedEvents>();

  /** The ONE process-lifetime localSeq counter for every sink this host
   * builds (the replay keying — engine-wave-sink.ts): survives
   * park/re-activate, shared across ALL spaces. It must be
   * process-global, not per-space, because every sink commits under the
   * SAME process-stable session id (the DR1 holder) and a HOME space's
   * sink writes FOREIGN provisioning batches into OTHER spaces' engines
   * (protocol.md §2b): with per-space counters, a target space's own
   * sink later re-mints (session, localSeq) pairs the home sink's
   * foreign batches already consumed in that engine, and the engine's
   * replay detection kills the target's waves as "commit replay
   * mismatch" — dropping their derivations with nothing to re-arm them
   * (exposed by the warm request's activation of freshly provisioned
   * spaces; the executor-warm-request pin). One shared monotonic
   * counter makes every (session, localSeq) pair globally unique across
   * writers and engines; per-session localSeq gaps are already normal
   * in every store (the engine keys replay by equality, never
   * contiguity). */
  readonly #sinkLocalSeq = { value: 0 };

  /** Consecutive failure parks per space: every park except an idle one,
   * one on a rival's lease, and one for the space's deletion, and every
   * activation that fails without parking. This backoff streak is cleared
   * by an idle park or a successfully committed wave — real served
   * progress, not merely a runtime that got built (every crash-loop tenure
   * builds one) — and by the space's deletion, which leaves nothing to
   * back off from (serving-loop.md, "A deleted space"). */
  readonly #failureParkStreaks = new Map<string, number>();

  /** Wakers for in-flight backoff sleeps — close() flushes them so a
   * delayed re-activation never stalls shutdown. */
  readonly #backoffWakers = new Set<() => void>();

  /**
   * Runtimes kept from idle parks, by space, each with the timer that ends
   * its retention. Insertion order is park order, so the first entry is the
   * one kept longest.
   */
  readonly #parkedRuntimes = new Map<string, {
    parked: ParkedServingRuntime;
    expiry: ReturnType<typeof setTimeout>;
  }>();

  /** Disposals of parked runtimes still running; close() waits them out. */
  readonly #parkedDisposals = new Set<Promise<void>>();

  readonly #stats: ServingLoopStats = emptyServingLoopStats();

  /** What each action the serving runtimes ran has cost; see `actions`. */
  readonly #actionCosts = new ActionCostTable();

  /** The routed plane, while the host has a route. */
  readonly #route: RoutedPlane | undefined;

  /** Re-evaluations of a space chained behind a park and not yet decided. */
  readonly #reactivations = new Set<Promise<void>>();

  /**
   * Moves each time a loop suspends on its input wait, and each time a tenure
   * starts or ends, so that an unmoved count says no loop did anything between
   * two readings of it.
   */
  #quiescenceEpoch = 0;

  /** The occupancy last reported to `onOccupancyChanged`. */
  #reportedOccupancy: HostOccupancy = "vacant";

  /** Whether a report of the occupancy is queued. */
  #occupancyReportQueued = false;

  /** Whether the queued report is made even of an unchanged idle host. */
  #idleOccupancyReportOwed = false;

  #releaseServerExecution: () => void = () => {};
  #closed = false;

  constructor(options: ExecutorHostOptions) {
    this.#options = options;
    // Without a route, an event append into an owner-hosted space goes to this
    // process's server, past the refusal the route's scope carries.
    if (options.spaceHostOrigins !== undefined && options.route === undefined) {
      throw new Error(
        "an ExecutorHost given space host origins needs a route to each " +
          "space's owner (serving-loop.md §2, \"A space hosted by the " +
          "owner's own toolshed\")",
      );
    }
    // Without a route, a write into a space at a host the launch names goes
    // to this process's server, past the refusal the route's scope carries,
    // and makes a copy of the space there.
    if (options.spaceHostMap !== undefined && options.route === undefined) {
      throw new Error(
        "an ExecutorHost given space hosts needs a route to each space's " +
          'owner (serving-loop.md §2, "A space at a host the launch names")',
      );
    }
    this.#route = options.route === undefined
      ? undefined
      : new RoutedPlane(options.route);
    // The host is a PROCESS-level flag ENABLER: while it lives, the
    // ambient flag stays on (the memory server's per-class admission
    // reads it), whatever individual runtimes construct or dispose. The
    // claim is reference-counted with the Runtime enablers' own (the
    // count lives beside the flag), so neither owner's teardown can
    // un-claim `derived` while the other still serves.
    this.#releaseServerExecution = acquireServerExecutionEnabler();
    // The memory server calls these from whichever session's request it is
    // handling, so the two that start work enter the serving context: what
    // the host starts from here is the serving loop's work. A demand change
    // only wakes a loop already running in it. `close()` detaches the
    // observer in the same step that closes the host, so none of these runs
    // on a closed host.
    options.server.setServerExecutionObserver({
      // Each is a trigger the host may decline, which changes nothing it
      // holds, so each reports a host left idle whether or not that is news.
      commitAdmitted: (notice) =>
        runInServingContext(true, () => {
          this.#onCommitAdmitted(notice);
          this.#noteOccupancy({ evenIfUnchanged: true });
        }),
      sessionOpened: (space) =>
        runInServingContext(true, () => {
          this.#onSessionOpened(space);
          this.#noteOccupancy({ evenIfUnchanged: true });
        }),
      // Fan-out stage B: a watch-set change on an ACTIVE space wakes its
      // demand pass (the arrival re-arm's trigger); an inactive space
      // waits for the session-open / admission activation triggers.
      // The serving runtime's OWN loopback session (the service
      // principal's serving session) is dropped: its tracked-set growth
      // is the serving graph's own reads (a wave's derivations
      // re-traversed on push), not client demand — counting it in
      // `pushGrowthWakes` and waking the loop spins an extra cycle and
      // demand pass that finds no client delta (W1 review MINOR-4).
      demandChanged: (
        space,
        reason,
        principal,
        _sessionId,
        servingOwn,
        notDemand,
      ) => {
        if (
          isServingSessionOf(
            { principal, servingOwn, notDemand },
            this.#options.serviceIdentity,
          )
        ) {
          return;
        }
        const existing = this.#spaces.get(space);
        if (existing?.active) existing.noteDemandChanged(reason);
      },
      // A dormant space judges every root when it next activates, so only
      // an active loop is told.
      currencyChanged: (space) => {
        const existing = this.#spaces.get(space);
        if (existing?.active) existing.noteCurrencyChanged();
      },
      // A session whose connection has gone, or that was removed, has
      // nothing planned for it until it comes back, and one that has come
      // back keeps what a plan under way was to let go of.
      sessionChanged: (event) => {
        const existing = this.#spaces.get(event.space as MemorySpace);
        if (event.kind === "opened") {
          existing?.noteSessionAttached(event.sessionId);
        } else existing?.noteSessionDetached(event.sessionId);
      },
    });
    // Merged as the worker pool merges its workers' counters, so the action
    // costs the health route reads are bounded the same way here.
    registerServingLoopStatsProvider(() =>
      mergeServingLoopStats([this.stats()])
    );
  }

  /** The failure-park backoff streak of each space that has one, the
   * failed events of each space that keeps a map of them, and the server of
   * a space this host holds. */
  get accessForTestingOnly(): {
    readonly failureParkStreaks: ReadonlyMap<string, number>;
    readonly failedEvents: ReadonlyMap<string, FailedEvents>;
    spaceServer(space: string): SpaceServer | undefined;
  } {
    return {
      spaceServer: (space) => this.#spaces.get(space as MemorySpace),
      failureParkStreaks: this.#failureParkStreaks,
      failedEvents: this.#failedEvents,
    };
  }

  /** What this host holds now. A closed host is vacant. */
  get occupancy(): HostOccupancy {
    if (this.#closed) return "vacant";
    if (
      this.#spaces.size > 0 || this.#activating.size > 0 ||
      this.#reactivations.size > 0 || this.#pendingNotices.size > 0 ||
      this.#parkedDisposals.size > 0
    ) {
      return "busy";
    }
    return this.#parkedRuntimes.size > 0 ? "parked" : "vacant";
  }

  /** {@link stats} without the settle blocks and the action costs, in its
   * own deep copy: static counts merged with per-space state (activeSpaces
   * and watermarkLag read the current SpaceServers). */
  counters(): ServingLoopCounters {
    refreshDeliveryCheckpointStats(this.#stats);
    let watermarkLag = 0;
    let activeSpaces = 0;
    for (const server of this.#spaces.values()) {
      if (!server.active) continue;
      activeSpaces += 1;
      watermarkLag = Math.max(watermarkLag, server.watermarkLag);
    }
    const {
      settle: _settle,
      settleAdvances: _settleAdvances,
      actions: _actions,
      ...live
    } = this.#stats;
    const counters = structuredClone(live);
    counters.parkedRuntimes.held = this.#parkedRuntimes.size;
    return { ...counters, activeSpaces, watermarkLag };
  }

  /** The §7 counters, live, in their own deep copy. A settle-series row
   * stays live after it is pushed (`#recordGrowthLanding` promotes a
   * value-only row to structural-growth in place), so a shallow copy would
   * let a snapshot's rows change after it was taken. */
  stats(): ServingLoopStats {
    return {
      ...this.counters(),
      settle: structuredClone(this.#stats.settle),
      settleAdvances: structuredClone(this.#stats.settleAdvances),
      actions: this.#actionCosts.costs(),
    };
  }

  spaceServer(space: MemorySpace): SpaceServer | undefined {
    return this.#spaces.get(space);
  }

  /**
   * Resolves once nothing this host has been told of has anything left to do:
   * every activation and re-activation has been decided, every tenure is
   * {@link SpaceServer.quiescent} at one instant, and no loop did anything
   * since this call's last pass began. A cascade stays open across its links
   * this way, whichever spaces they cross: a follow-up event in the same space
   * keeps its loop from suspending, and a delivery into another space reaches
   * that space's feed, or starts its activation, before the delivering cycle
   * ends.
   *
   * Reactions to what the wait delivers belong to whoever reads them. The value
   * is the epoch the wait ended at, so a caller that has since let its own
   * runtime react waits again and compares: an equal value says the reactions
   * gave the loops nothing to do. Never resolves while a loop keeps working.
   *
   * Comes from the host, so only a caller on the loop's own thread has it.
   */
  async whenQuiescent(): Promise<number> {
    while (!this.#closed) {
      const epoch = this.#quiescenceEpoch;
      // A frame still on a connection can be the commit that wakes a loop.
      await this.#options.server.idle();
      await Promise.allSettled([
        ...this.#activating.values(),
        ...this.#reactivations,
      ]);
      await Promise.all(
        [...this.#spaces.values()].map(async (server) => {
          if (server.active) await server.whenQuiescent();
          else await server.whenParked;
        }),
      );
      if (
        epoch === this.#quiescenceEpoch && this.#activating.size === 0 &&
        this.#reactivations.size === 0 &&
        [...this.#spaces.values()].every((server) => server.quiescent)
      ) {
        return epoch;
      }
    }
    return this.#quiescenceEpoch;
  }

  /**
   * Run a pattern-lifecycle verb on `space`'s serving runtime and
   * resolve with its receipt once the verb's writes are durable
   * (docs/features/server-pattern-lifecycle.md). A verb request is an
   * activation trigger of its own: the requester holds no session on
   * the space, so the ACTIVE criteria the session and admission hooks
   * consult do not apply. A verb the space parked under before running
   * is queued once more on the successor tenure.
   *
   * Throws {@link SpaceNotServedError} when this process cannot serve the
   * space — the host is closed, or another holder has the space's lease.
   */
  runLifecycleVerb<T>(
    space: MemorySpace,
    verb: LifecycleVerb<T>,
  ): Promise<T> {
    return runInServingContext(
      true,
      () => this.#runLifecycleVerbInner(space, verb),
    );
  }

  /** Helper for `runLifecycleVerb()`, which does all its work. */
  async #runLifecycleVerbInner<T>(
    space: MemorySpace,
    verb: LifecycleVerb<T>,
  ): Promise<T> {
    for (let attempt = 0;; attempt += 1) {
      const standing = this.#spaces.get(space);
      if (
        standing !== undefined && !standing.active &&
        !this.#activating.has(space)
      ) {
        // A park in progress: its lease releases only once it completes,
        // and an activation before that would fail to acquire.
        await standing.whenParked;
      }
      await this.#activate(space);
      const server = this.#spaces.get(space);
      if (server === undefined || !server.active) {
        throw new SpaceNotServedError(space);
      }
      try {
        return await server.runLifecycleVerb(verb);
      } catch (error) {
        if (
          attempt === 0 && error instanceof Error &&
          error.message === LIFECYCLE_VERB_SPACE_PARKED
        ) {
          continue;
        }
        throw error;
      }
    }
  }

  /**
   * Has the tenures of `space` write `reason` as the consequence of `event`
   * in place of running its handler (events.md §5): the handler's run held
   * the thread of a serving worker the pool ended, and the pool hands the
   * event to the worker the space is placed on next, before anything else for
   * the space. A tenure already serving the space finds it at its next scan
   * of the space's events.
   */
  failEvent(space: MemorySpace, event: RunEvent, reason: string): void {
    if (this.#closed) return;
    this.#failedEventsOf(space).set(runEventKey(event), { event, reason });
  }

  /**
   * Tells every tenure this host runs that an admitted commit wrote
   * `space`'s access-list document. `#onCommitAdmitted()` calls it for the
   * commits this host hears of; whoever routes a space's commits to another
   * host calls it here for those.
   */
  noteSpaceAclChanged(space: MemorySpace): void {
    if (this.#closed) return;
    for (const server of this.#spaces.values()) {
      server.noteSpaceAclChanged(space);
    }
  }

  #onCommitAdmitted(notice: AdmittedCommitNotice): void {
    // THE SESSION REMOUNT's trigger (storage/v2.ts
    // `consumeOwedSessionRemount`): this commit touched the ACL document
    // (`of:<space>` — the memory server's aclDocId), which is the ONLY
    // input the authorization verdict that revokes a session has. Every
    // serving runtime is told, not just this space's: the session that
    // starves is typically a CROSS-SPACE replica — a served dispatch's
    // argument link into another space, whose session the change revoked,
    // such as one bound to an owner the list no longer names. (A home
    // space's genesis ACL revokes no serving session: the memory server
    // binds a pre-genesis one to the owner it names,
    // `Server.#bindToNewOwner`. A genesis whose owner the binding cannot
    // stand for, such as a profile's own DID, binds nothing and can still
    // revoke it.) Latch-only and
    // no-op unless a runtime actually holds a terminated session for the
    // space, so the fan-out costs one map walk per ACL-doc admission. Only
    // this server's admissions reach here; a list that changes on another
    // process's owner reaches a serving runtime's replica of that space
    // over its routed session, which watches the list itself.
    if (writesSpaceAcl(notice)) {
      this.noteSpaceAclChanged(notice.space as MemorySpace);
    }
    // Phase 5's server-internal foreign wake needs NO host machinery
    // (survival-tested: a fan-out built here was mutation-probed
    // redundant and removed): a foreign commit's frames arrive on the
    // home serving runtime's foreign loopback session, the scheduler
    // runs autonomously off storage notifications, and the re-run's
    // SEAL wakes the loop (SpaceServer.seal's feed wake). The
    // executor-cross-space E2E pins the end-to-end behavior.
    const existing = this.#spaces.get(notice.space);
    const activating = this.#activating.has(notice.space);
    if (existing !== undefined && (existing.active || activating)) {
      // Active, or registered by the activation still in flight: the
      // record must reach the feed either way — an admission racing a
      // mid-flight activation is the window a dropped record would open
      // (the activation's scan covers only commits before its head).
      existing.enqueueCommit(notice);
      return;
    }
    if (existing !== undefined) {
      // A PARKING server (registered, no longer active, no activation in
      // flight): its feed dies with it. Chain a fresh activation behind
      // the park so a space with live demand is never left unserved by
      // the race, and buffer a WARM notice for it: several warm notices
      // in one park window share ONE reactivation, and the buffer is what
      // carries them all into it.
      if (notice.warm === true) this.#buffer(notice);
      this.#reactivateAfterPark(notice.space as MemorySpace, existing);
      return;
    }
    if (activating) {
      // Activation started but its SpaceServer has not registered yet
      // (engine open in flight): buffer, drained at registration.
      this.#buffer(notice);
      return;
    }
    // The admission-side activation hook (serving-loop.md §1 plane (b)):
    // an AUTHORED admission into a space with no live SpaceServer. The
    // ACTIVE criteria then gate activation: ≥1 live session (an authored
    // transact implies its committing session) or undelivered events —
    // an event-append admission is BOTH the event's arrival and the
    // criterion, so it activates even with no live session (Phase 3: a
    // delegated cross-space delivery lands under the DELIVERING
    // server's service session, and the target may have no client).
    // System/direct writes alone activate nothing — a provisioning
    // write into a lease-less space stays parked until its first
    // session or event (trace finding T11.Q7). The one further
    // activation trigger is the EXPLICIT WARM REQUEST (serving-loop.md
    // §1's third trigger; RULED 2026-08-21): a warm-marked notice — set
    // only by the serving-side provisioning path when its wave staged
    // setup into this space — activates like the carries-events arm,
    // sessionless target included. T11.Q7 stays as designed: the
    // admission ALONE still activates nothing; the warm mark is the
    // provisioning run's own deliberate signal, never a property of
    // ordinary writes.
    if (
      !admissionActivates(
        notice,
        () =>
          this.#options.server.hasLiveSessionsForSpace(notice.space, {
            excludePrincipal: this.#options.serviceIdentity,
          }),
      )
    ) {
      return;
    }
    this.#buffer(notice);
    void this.#activate(notice.space as MemorySpace);
  }

  /** Buffers `notice` for its space's next SpaceServer. */
  #buffer(notice: AdmittedCommitNotice): void {
    const buffered = this.#pendingNotices.get(notice.space);
    if (buffered === undefined) {
      this.#pendingNotices.set(notice.space, [notice]);
    } else {
      buffered.push(notice);
    }
    this.#noteOccupancy();
  }

  /**
   * Queues a report of the occupancy to `onOccupancyChanged`, made once the
   * work under way reaches its next suspension: when the occupancy differs
   * from the one last reported, and, with `evenIfUnchanged`, whenever the
   * host is left with no tenure work at all.
   */
  #noteOccupancy(
    { evenIfUnchanged }: { evenIfUnchanged: boolean } = {
      evenIfUnchanged: false,
    },
  ): void {
    const report = this.#options.onOccupancyChanged;
    if (report === undefined) return;
    if (evenIfUnchanged) this.#idleOccupancyReportOwed = true;
    if (this.#occupancyReportQueued) return;
    this.#occupancyReportQueued = true;
    queueMicrotask(() => {
      this.#occupancyReportQueued = false;
      const owed = this.#idleOccupancyReportOwed;
      this.#idleOccupancyReportOwed = false;
      const occupancy = this.occupancy;
      if (this.#closed) return;
      if (
        occupancy === this.#reportedOccupancy &&
        !(owed && occupancy !== "busy")
      ) {
        return;
      }
      this.#reportedOccupancy = occupancy;
      try {
        report(occupancy);
      } catch (error) {
        logger.warn("occupancy-observer-failed", () => [
          "occupancy observer threw",
          error,
        ]);
      }
    });
  }

  #onSessionOpened(space: string): void {
    const existing = this.#spaces.get(space);
    if (existing?.active) {
      existing.noteDemandChanged();
      return;
    }
    if (existing !== undefined && !this.#activating.has(space)) {
      // A park in progress: re-activate once it completes (M5 — a
      // session opening against a mid-park space must not be stranded
      // until the next trigger).
      this.#reactivateAfterPark(space as MemorySpace, existing);
      return;
    }
    // Activation on session open (serving-loop.md §1), gated on the
    // ACTIVE criteria like the admission and reactivation paths: the
    // service's OWN sessions (loopback planes) are not client demand,
    // and activating on one would hold a runtime and the lease with no
    // client demanding anything. The exclusion goes by the session's
    // connection, not its principal alone: a local toolshed signs with
    // the key its operator's client also uses, and that client's session
    // is demand.
    if (
      !this.#options.server.hasLiveSessionsForSpace(space, {
        excludePrincipal: this.#options.serviceIdentity,
      })
    ) {
      return;
    }
    void this.#activate(space as MemorySpace);
  }

  /** Chain a fresh activation behind a park in progress (`parking`), or
   * behind an activation that failed without parking. Gated on the
   * ACTIVE criteria again at fire time — the park may have been the
   * last session leaving. BOTH §1 criteria are consulted (verdict
   * blocker, 2026-08-12): live sessions OR undelivered events. An
   * event-only admission racing the park (a delegated cross-space
   * delivery with no client anywhere) chains through here, and a
   * sessions-only gate declined it — the delivered event sat unserved
   * until an unrelated trigger. A WARM notice buffered in
   * `#pendingNotices` satisfies the gate the same way — the staged
   * setup is durable and undemanded, exactly the state the warm request
   * exists for. The buffer, drained at the successor's registration,
   * is what carries it: several warm notices in one park window share
   * ONE reactivation, and only a buffer merges them all (the #6191
   * review's P1). When the store cannot be read to look for undelivered
   * events, the gate activates anyway: the activation opens the store
   * itself, and if that fails too, the failure extends the backoff and
   * brings the host back here. A park during initialization completes
   * before its activation unwinds, so the gate waits for any activation
   * in flight rather than joining it. */
  #reactivateAfterPark(space: MemorySpace, parking?: SpaceServer): void {
    // A tenure that ended for its space's deletion leaves nothing to
    // re-evaluate (serving-loop.md, "A deleted space").
    if (parking?.endedForDeletion === true) return;
    const reactivation = (async () => {
      await parking?.whenParked;
      await this.#activating.get(space);
      if (this.#closed || this.#spaces.get(space)?.active) return;
      const warm = this.#pendingNotices.get(space)?.some((notice) =>
        notice.warm === true
      );
      if (
        !warm &&
        !this.#options.server.hasLiveSessionsForSpace(space, {
          excludePrincipal: this.#options.serviceIdentity,
        })
      ) {
        try {
          const engine = await this.#options.server.engineForSpace(space);
          if (selectPendingStreamEventDocs(engine).length === 0) return;
        } catch (error) {
          logger.warn("reactivate-events-check-failed", () => [
            `space ${space}: undelivered-events check failed after park; ` +
            "reactivating to check again",
            error,
          ]);
        }
      }
      void this.#activate(space);
    })().finally(() => {
      this.#reactivations.delete(reactivation);
      this.#noteOccupancy();
    });
    this.#reactivations.add(reactivation);
    this.#noteOccupancy();
  }

  /** Helper for `failEvent()` and the activation, which returns `space`'s
   * failed events, as every tenure of the space shares them. The end of a
   * tenure drops a map left empty (`#endTenure()`). */
  #failedEventsOf(space: MemorySpace): FailedEvents {
    let failed = this.#failedEvents.get(space);
    if (failed === undefined) {
      failed = new Map();
      this.#failedEvents.set(space, failed);
    }
    return failed;
  }

  #activate(space: MemorySpace): Promise<void> {
    // One activation in flight per space: session-open and
    // commit-admitted hooks race, and a second concurrent activation
    // would double-build runtimes against one lease.
    const inFlight = this.#activating.get(space);
    if (inFlight !== undefined) return inFlight;
    const activation = this.#activateInner(space).finally(() => {
      if (this.#activating.get(space) === activation) {
        this.#activating.delete(space);
      }
      this.#noteOccupancy();
    });
    this.#activating.set(space, activation);
    this.#quiescenceEpoch += 1;
    this.#noteOccupancy();
    return activation;
  }

  async #activateInner(space: MemorySpace): Promise<void> {
    if (this.#closed || this.#spaces.get(space)?.active) return;
    const streak = this.#failureParkStreaks.get(space) ?? 0;
    if (streak > 0) {
      // Failure-park backoff: the space's last tenure(s) ended in
      // failure parks. Delay this rebuild; admissions meanwhile buffer
      // into #pendingNotices behind this #activating entry (never
      // dropped, never additional activations).
      const delayMs = failureParkBackoffDelayMs(streak, this.#options.policy);
      this.#stats.reactivationBackoffs += 1;
      logger.warn("reactivation-backoff", () => [
        `space ${space}: ${streak} consecutive failure park(s); ` +
        `delaying re-activation ${delayMs}ms`,
      ]);
      await this.#backoffSleep(delayMs);
      if (this.#closed || this.#spaces.get(space)?.active) return;
    }
    let parked = false;
    try {
      const engine = await this.#options.server.engineForSpace(space);
      // The access list is read before the lease is acquired, on every
      // activation, so a deleted space gets no tenure whatever demand set
      // this one off (serving-loop.md, "A deleted space").
      if (findSpaceDeletion(engine, space) !== undefined) {
        this.#refuseDeletedSpace(space);
        return;
      }
      // The sink's session key IS the DR1 holder, whose process-instance
      // component makes a new process a NEW engine session — so the
      // process-global counter starting at 0 never collides with a prior
      // process's commits, and sharing ONE counter across every space's
      // sink keeps same-process writers from colliding with each OTHER
      // (see #sinkLocalSeq: a home sink's foreign provisioning batches
      // land in other spaces' engines under this same session).
      const localSeqRef = this.#sinkLocalSeq;
      const server = new SpaceServer({
        space,
        server: this.#options.server,
        engine,
        failedEvents: this.#failedEventsOf(space),
        serviceIdentity: this.#options.serviceIdentity,
        // A runtime kept from the space's last idle park serves this tenure
        // when the store has not moved since; otherwise the factory builds
        // one. Called once the tenure holds the lease. Either way its action
        // runs count toward the host's action costs.
        createRuntime: async (context) => {
          const handle = this.#takeParkedRuntime(space, engine) ??
            await this.#options.createRuntime(space, {
              ...context,
              ...(this.#options.route === undefined
                ? {}
                : { route: this.#options.route }),
            });
          this.#actionCosts.observe(space, handle.runtime.telemetry);
          return handle;
        },
        retainParkedRuntime: (handle) => this.#retainParkedRuntime(handle),
        localSeqRef,
        stats: this.#stats,
        policy: this.#options.policy,
        ...(this.#options.ensureSpaceRoots !== undefined
          ? { ensureSpaceRoots: this.#options.ensureSpaceRoots }
          : {}),
        ...(this.#options.decorateWaveCommitSink !== undefined
          ? {
            decorateWaveCommitSink: this.#options.decorateWaveCommitSink,
          }
          : {}),
        ...(this.#options.createWaveCommitSink !== undefined
          ? { createWaveCommitSink: this.#options.createWaveCommitSink }
          : {}),
        ...(this.#route === undefined ? {} : { route: this.#route }),
        ...(this.#options.spaceHostOrigins === undefined
          ? {}
          : { spaceHostOrigins: this.#options.spaceHostOrigins }),
        ...(this.#options.spaceHostMap === undefined
          ? {}
          : { spaceHostMap: this.#options.spaceHostMap }),
        onParked: (reason) => {
          parked = true;
          try {
            this.#options.onSpaceParked?.(space, reason);
          } catch (error) {
            // The rest of this handler unregisters the parked server, and
            // `whenParked` resolves after it.
            logger.warn("space-parked-observer-failed", () => [
              `space ${space}: park observer threw`,
              error,
            ]);
          }
          // A park for the space's deletion ends its tenures for good: the
          // space is not served again, so nothing is re-evaluated, and the
          // park clears the backoff streak, as there is nothing left to
          // back off from (serving-loop.md, "A deleted space").
          //
          // A park on a rival's lease leaves the space to the rival.
          // Any other park may leave a space that still meets the ACTIVE
          // criteria unserved, so the host re-evaluates them once the
          // park completes (serving-loop.md §1). An idle park clears the
          // backoff streak and every other park extends it, so a space
          // that keeps failing re-activates at a widening interval; a
          // committed wave (below) clears it on the serving path.
          if (reason === SPACE_DELETED_PARK) {
            this.#failureParkStreaks.delete(space);
            this.#pendingNotices.delete(space);
            this.#failedEvents.delete(space);
            this.#endTenure(space, server, true);
            return;
          }
          const rivalHoldsLease = reason === "lease-unavailable";
          if (reason === "idle") {
            this.#failureParkStreaks.delete(space);
          } else if (!rivalHoldsLease) {
            this.#failureParkStreaks.set(
              space,
              (this.#failureParkStreaks.get(space) ?? 0) + 1,
            );
          }
          this.#endTenure(space, server, reason === "idle");
          if (!rivalHoldsLease) this.#reactivateAfterPark(space, server);
          // No flag re-assert needed: the host's OWN enabler (claimed
          // at construction, shared refcount with Runtime enablers)
          // keeps the ambient flag on until close — a parked runtime's
          // dispose releases only its own claim.
        },
        ...(this.#options.onWaveCycle !== undefined
          ? { onWaveCycle: () => this.#options.onWaveCycle!(space) }
          : {}),
        ...(this.#options.onEventDrainPass !== undefined
          ? {
            onEventDrainPass: (queued: number) =>
              this.#options.onEventDrainPass!(space, queued),
          }
          : {}),
        ...(this.#options.onEventDeferred !== undefined
          ? {
            onEventDeferred: () => this.#options.onEventDeferred!(space),
          }
          : {}),
        ...(this.#options.onDrainInFlightSkip !== undefined
          ? {
            onDrainInFlightSkip: (eventId: string) =>
              this.#options.onDrainInFlightSkip!(space, eventId),
          }
          : {}),
        ...(this.#options.onEffectRetired !== undefined
          ? { onEffectRetired: this.#options.onEffectRetired }
          : {}),
        onLoopRest: () => {
          this.#quiescenceEpoch += 1;
        },
        onWaveCommitted: () => {
          // Real served progress clears the failure streak — the
          // signal a crash-looping tenure never produces (its first
          // wave commit is exactly what fails).
          this.#failureParkStreaks.delete(space);
        },
      });
      // Register BEFORE the async activation so admissions racing it
      // enqueue into the feed rather than being dropped; the SpaceServer
      // itself filters records its activation scan already covers.
      this.#spaces.set(space, server);
      const buffered = this.#pendingNotices.get(space) ?? [];
      this.#pendingNotices.delete(space);
      for (const notice of buffered) server.enqueueCommit(notice);
      // An activation that does not succeed has parked the server, so
      // `onParked` above has already ended its tenure.
      const activated = await server.activate();
      if (!activated) {
        this.#reportActivationSettled(space, "refused");
        return;
      }
      this.#reportActivationSettled(space, "active");
      if (this.#closed) {
        // close() ran while this activation was in flight (it awaits us,
        // but park() on a not-yet-active server is a no-op — so the
        // just-activated server must park itself, or it serves and
        // holds a lease after the host closed).
        await server.park("host-closed");
      }
    } catch (error) {
      if (!parked) {
        // A throw that no park preceded, such as the engine open's, never
        // reaches the park handler, so we end the tenure it built, if any,
        // count the failure, and re-evaluate the space here, as that
        // handler does for a failure park.
        const server = this.#spaces.get(space);
        if (server !== undefined) this.#endTenure(space, server, false);
        this.#failureParkStreaks.set(
          space,
          (this.#failureParkStreaks.get(space) ?? 0) + 1,
        );
        this.#reactivateAfterPark(space);
      }
      logger.error("activate-failed", `activation of ${space} failed`, error);
      this.#reportActivationSettled(space, "failed");
    }
  }

  /**
   * Helper for `#activateInner()`, which declines to activate `space`,
   * found deleted: whatever was buffered for its next tenure is dropped,
   * since none comes, as are its failure streak, the events failed for it,
   * and the runtime kept from its last idle park, and the attempt is reported
   * refused.
   */
  #refuseDeletedSpace(space: MemorySpace): void {
    this.#pendingNotices.delete(space);
    this.#failureParkStreaks.delete(space);
    this.#failedEvents.delete(space);
    this.#discardParkedRuntime(space);
    this.#reportActivationSettled(space, "refused");
  }

  /**
   * Helper for `#activateInner()`, which reports how an activation attempt
   * ended to the `onActivationSettled` observer. An observer that throws is
   * logged, and ends neither the activation nor its recovery.
   */
  #reportActivationSettled(
    space: MemorySpace,
    outcome: "active" | "refused" | "failed",
  ): void {
    try {
      this.#options.onActivationSettled?.(space, outcome);
    } catch (error) {
      logger.warn("activation-settled-observer-failed", () => [
        `space ${space}: activation observer threw`,
        error,
      ]);
    }
  }

  /** Unregisters `server`, whose tenure serving `space` has ended. Unless
   * the tenure served its warm requests (`servedWarm`: it parked idle,
   * with nothing left to do), they stay outstanding: they go back to
   * `#pendingNotices`, ahead of anything buffered since, where the host's
   * re-evaluation after a park counts them and a successor drains them. A
   * warm request is a ONE-SHOT signal from a provisioning wave that has
   * already committed, and nothing re-issues it, so a tenure that fails
   * before deriving the staged setup would otherwise leave it underived
   * with no client to demand it (serving-loop.md §1). Unregisters by
   * identity, so a successor already registered for `space` stays. */
  #endTenure(
    space: MemorySpace,
    server: SpaceServer,
    servedWarm: boolean,
  ): void {
    if (this.#spaces.get(space) === server) this.#spaces.delete(space);
    // Each tenure is handed the space's failed events, so the space keeps a
    // map only while a tenure holds it or one is left for a later tenure to
    // write.
    if (!this.#spaces.has(space) && this.#failedEvents.get(space)?.size === 0) {
      this.#failedEvents.delete(space);
    }
    this.#quiescenceEpoch += 1;
    this.#noteOccupancy();
    if (servedWarm || server.warmNotices.length === 0) return;
    this.#pendingNotices.set(space, [
      ...server.warmNotices,
      ...this.#pendingNotices.get(space) ?? [],
    ]);
  }

  /** A cancellable backoff sleep: close() flushes the wakers so a
   * delayed re-activation (which close() awaits through #activating)
   * never stalls shutdown by its full delay. */
  #backoffSleep(ms: number): Promise<void> {
    return new Promise<void>((resolve) => {
      const wake = () => {
        clearTimeout(timer);
        this.#backoffWakers.delete(wake);
        resolve();
      };
      const timer = setTimeout(wake, ms);
      this.#backoffWakers.add(wake);
    });
  }

  /**
   * Keeps the runtime of a tenure that parked idle for the space's next
   * tenure (serving-loop.md §1, "Parking"), fenced, for up to
   * `parkedRuntimeRetentionMs` and within `maxParkedRuntimes`. Returns the
   * fenced instance, or `undefined` — retention off, or the host closed —
   * to have the tenure dispose the runtime.
   */
  #retainParkedRuntime(
    handle: ParkedRuntimeHandle,
  ): ParkedServingRuntime | undefined {
    const retentionMs = this.#options.policy?.parkedRuntimeRetentionMs ??
      DEFAULT_PARKED_RUNTIME_RETENTION_MS;
    const maxRuntimes = this.#options.policy?.maxParkedRuntimes ??
      DEFAULT_MAX_PARKED_RUNTIMES;
    if (this.#closed || retentionMs <= 0 || maxRuntimes <= 0) return;
    const { space } = handle;
    // A tenure takes its space's parked runtime when it activates, so a
    // runtime still kept here is one that tenure turned down or never
    // reached; the newer park supersedes it.
    this.#discardParkedRuntime(space);
    const parked = new ParkedServingRuntime(handle);
    // Deferred: the taint arrives inside a storage notification or a
    // seal, and the dispose must not run inside either.
    parked.onTainted = () =>
      queueMicrotask(() => this.#discardParkedRuntime(space, parked));
    this.#parkedRuntimes.set(space, {
      parked,
      expiry: setTimeout(
        () => this.#discardParkedRuntime(space, parked),
        retentionMs,
      ),
    });
    this.#stats.parkedRuntimes.retained += 1;
    while (this.#parkedRuntimes.size > maxRuntimes) {
      const [oldest] = this.#parkedRuntimes.keys();
      this.#discardParkedRuntime(oldest);
    }
    return parked;
  }

  /**
   * The runtime kept from `space`'s last idle park, unfenced for the
   * tenure now activating, when the space's store head is still the one
   * that park recorded and nothing tainted it; `undefined` otherwise, in
   * which case a runtime that was kept is disposed.
   */
  #takeParkedRuntime(
    space: MemorySpace,
    engine: Engine,
  ): { runtime: Runtime; dispose: () => Promise<void> } | undefined {
    const entry = this.#parkedRuntimes.get(space);
    if (entry === undefined) return undefined;
    this.#parkedRuntimes.delete(space);
    clearTimeout(entry.expiry);
    this.#noteOccupancy();
    const taken = entry.parked.take(serverSeq(engine));
    if (taken === undefined) {
      this.#disposeParkedRuntime(entry.parked);
      return undefined;
    }
    this.#stats.parkedRuntimes.reused += 1;
    return taken;
  }

  /**
   * Stops keeping `space`'s parked runtime and disposes it — only when it
   * is `parked`, if that is given, so that a late expiry or taint cannot
   * end a newer park's runtime.
   */
  #discardParkedRuntime(space: string, parked?: ParkedServingRuntime): void {
    const entry = this.#parkedRuntimes.get(space);
    if (entry === undefined) return;
    if (parked !== undefined && entry.parked !== parked) return;
    this.#parkedRuntimes.delete(space);
    clearTimeout(entry.expiry);
    this.#disposeParkedRuntime(entry.parked);
  }

  /**
   * Helper for the retention methods above, which disposes a parked
   * runtime that will not be reused, counted, with `close()` able to wait
   * for it. The dispose runs under the park's dispose deadline
   * (`SpaceServerPolicy.parkDisposeTimeoutMs`), so that one that hangs
   * cannot hold `close()` open.
   */
  #disposeParkedRuntime(parked: ParkedServingRuntime): void {
    this.#stats.parkedRuntimes.discarded += 1;
    const space = parked.space;
    const disposal = awaitDisposeTimeboxed(parked.dispose(), {
      policy: this.#options.policy,
      stats: this.#stats,
      space,
      overrun: (timeoutMs) =>
        `space ${space}: disposing a parked runtime overran ` +
        `${timeoutMs}ms; abandoning it`,
    }).catch((error) => {
      logger.warn("parked-runtime-dispose-failed", () => [
        `space ${space}: disposing a parked runtime failed`,
        error,
      ]);
    }).finally(() => {
      this.#parkedDisposals.delete(disposal);
      this.#noteOccupancy();
    });
    this.#parkedDisposals.add(disposal);
  }

  /**
   * Park every space and detach from the memory server. Settles once every
   * park has finished; a park that failed is rethrown then, several as an
   * `AggregateError`.
   */
  close(): Promise<void> {
    return runInServingContext(true, () => this.#closeInner());
  }

  /** Helper for `close()`, which does all its work. */
  async #closeInner(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    this.#options.server.setServerExecutionObserver(undefined);
    registerServingLoopStatsProvider(undefined);
    // Wake sleeping backoffs first: their activations re-check #closed
    // and bail, so the #activating drain below is prompt.
    for (const wake of [...this.#backoffWakers]) wake();
    // Await in-flight activations FIRST: an activation past its #closed
    // check would otherwise register and start serving after close
    // returned (a leaked runtime holding a lease nobody can take), and
    // park() on a not-yet-active server is a no-op — so the park sweep
    // below cannot stop it. #activateInner's own post-activate check
    // parks the freshly-activated server once #closed is set; awaiting
    // here makes close() cover it. The loop re-checks because a chained
    // re-activation may have been in flight when the snapshot was taken.
    while (this.#activating.size > 0) {
      await Promise.allSettled(
        this.#activating.values(),
      );
    }
    // A server already parking on its own — an idle park, a failed loop
    // — has park() return at once, so its completion is awaited through
    // whenParked: close() must not return while a tenure's runtime is
    // still being disposed against a memory server the caller closes
    // next. The park's own dispose deadline bounds this wait; a dispose
    // it abandons is the crash-equivalent path the park logs and counts.
    // Every park is waited out even when one fails, for the same reason:
    // the others are still disposing against that memory server.
    const parks = await Promise.allSettled(
      [...this.#spaces.values()].map(async (server) => {
        await server.park("host-closed");
        await server.whenParked;
      }),
    );
    this.#spaces.clear();
    this.#pendingNotices.clear();
    // The parked runtimes go too, and like the parks above they are waited
    // out: each disposes against the memory server the caller closes next.
    for (const space of [...this.#parkedRuntimes.keys()]) {
      this.#discardParkedRuntime(space);
    }
    await Promise.allSettled([...this.#parkedDisposals]);
    // Every tenure has released its scope by now; what closes here is a
    // session a park left behind.
    await this.#route?.close();
    // The host's enabler releases; the ambient flag resets only when no
    // other enabler (an explicitly-enabled Runtime) is still live.
    this.#releaseServerExecution();
    const failures = parks.flatMap((park) =>
      park.status === "rejected" ? [park.reason] : []
    );
    if (failures.length === 1) throw failures[0];
    if (failures.length > 1) {
      throw new AggregateError(
        failures,
        `${failures.length} spaces failed to park while the host closed`,
      );
    }
  }
}
