import type {
  BranchName,
  OpCursor,
  OperationWatchSpec,
  SessionDescriptor,
  SessionReadCeiling,
  SessionToken,
  ViewInterest,
  ViewPlan,
  ViewQuery,
  WatchSpec,
} from "../v2.ts";
import { DEFAULT_BRANCH } from "../v2.ts";
import type { ClientInfo } from "./client-info.ts";
import {
  type DocumentInterestQuery,
  type DocumentInterestsReport,
  inspectDocumentInterests,
} from "./document-interests.ts";
import type { TrackedGraphState } from "./query.ts";
import type { SessionCacheEntry } from "./server-sync.ts";
import { trackedIdsFromEntries } from "./server-sync.ts";

/**
 * Why a session owes a full watch evaluation:
 * - `resume`: the session was resumed over a new connection, which replaced
 *   the delivery state its next sync diffs against;
 * - `lost-frame`: a frame that never reached the client was rolled back,
 *   leaving delivery state only a full evaluation re-diffs;
 * - `failed-pass`: a refresh pass failed after it may have advanced the
 *   session's tracking state;
 * - `routed-restore`: a routed context's retained interests were cleared
 *   ahead of a fresh-context restore.
 */
export type FullResyncCause =
  | "resume"
  | "lost-frame"
  | "failed-pass"
  | "routed-restore";

export type SessionState = {
  id: string;
  space: string;
  sessionToken: SessionToken;
  /**
   * The `resumeKey` and `resumeAttempt` the latest open carried, and the
   * token it presented. A newer attempt under the same key may present that
   * token instead of `sessionToken`: its client may never have received the
   * response that carried `sessionToken` (`SessionDescriptor.resumeKey`).
   */
  resumeKey?: string;
  resumeAttempt?: number;
  presentedToken?: SessionToken;

  /** The read ceiling this session declared at its LAST open
   * (`SessionDescriptor.readCeiling`); fresh per open, never inherited. */
  readCeiling?: SessionReadCeiling;
  /** Immutable root intent authenticated by this session's latest open. */
  genesisRoot?: SessionDescriptor["genesisRoot"];

  /** Immutable kind intent authenticated by this session's latest open. */
  spaceKind?: SessionDescriptor["spaceKind"];

  /** Whether this session's latest open declared that its runtime names
   * instances (`SessionDescriptor.instanceNames`, INV-16); fresh per open,
   * never inherited. */
  instanceNames?: true;

  seenSeq: number;
  lastSyncedSeq: number;
  watches: WatchSpec[];
  /** Stable across a true resume, replaced when a forgotten session is opened. */
  viewEpoch: string;
  /** Renderer interests independent of ordinary subscriptions. */
  views: ViewInterest[];
  viewEpochs: Map<string, string>;
  /** Delivery-only roots selected by the co-hosted planner, keyed by view ID. */
  viewSelections: Map<
    string,
    {
      revision: number;
      generation: number;
      settled?: true;
      delivery: readonly ViewQuery[];
      eligibleActions?: readonly string[];
      pieces?: ViewPlan["pieces"];
      inputs?: ViewPlan["inputs"];
      producers?: ViewPlan["producers"];
      errors?: ViewPlan["errors"];
    }
  >;
  /** Demand provenance, excluding server-selected supporting documents. */
  viewDemandGraphs: Map<string, TrackedGraphState>;
  viewDemandEntities: Map<string, SessionCacheEntry>;

  /** Watch declarations by id, updated with the array at publication. */
  watchIndex: Map<string, WatchSpec>;

  /** Scoped dirty keys owned by operation watches. Rebuilt on replacement. */
  operationTrackedIds: Set<string>;

  /** Operation declarations in accepted list order, for incremental refresh. */
  operationWatches: OperationWatchSpec[];

  operationCursors: Map<string, OpCursor>;
  graphs: Map<string, TrackedGraphState>;
  entities: Map<string, SessionCacheEntry>;

  /** The crossings this session's frames have carried, by crossing key,
   * so a frame carries each once; a full replacement of the watch set
   * with no declared holdings starts the record over. */
  deliveredCrossings: Set<string>;
  trackedIds: Set<string>;
  caughtUpLocalSeq: number;
  pendingCaughtUpLocalSeq: number;

  /** Why the session's next sync runs a FULL watch evaluation instead of
   * an incremental refresh, or `false` when it owes none. Self-clearing.
   * The cause is carried into the slow-query record of that evaluation. */
  forceFullResync: FullResyncCause | false;

  /**
   * Set when a planner selection changed what the session's views may run
   * or adopt without changing what they are delivered: the next frame
   * carries the new plans, over the incremental refresh, and a session
   * nothing dirtied gets a frame of plans alone. Cleared as that frame is
   * built. A changed delivery takes `viewSupportGrown` or
   * `viewSupportReplaced` as well.
   */
  viewPlansPending: boolean;

  /**
   * Set when a planner selection added delivery roots to a view and took
   * none away, a view's first selection among them: the session's next pass
   * extends the view's support graph by the added roots, inside the
   * incremental refresh, instead of re-evaluating the whole watch set, and
   * a watch addition that arrives ahead of that pass extends it the same
   * way. Cleared as that pass commits, and by any watch request that
   * succeeds. A selection that removes a root takes `viewSupportReplaced`.
   */
  viewSupportGrown: boolean;

  /**
   * Set when a planner selection took a delivery root away from a view of
   * the same revision: the next pass refreshes the demand graphs by its
   * dirty batch, rebuilds the support graphs from the current selections
   * over them, and diffs the session's delivery against the result, as a
   * full evaluation does, so the departed documents are removed without
   * the demand being walked again. Cleared as that pass begins.
   */
  viewSupportReplaced: boolean;

  /**
   * The graphs the walk that resolved a view's first planner selection
   * built, by graph key (`watchGraphGroups()`), and the sequence the space
   * stood at when it did. While the space stands at that sequence they are
   * the support graphs of that selection's delivery, so whatever installs
   * the selection's support next takes them in place of walking the
   * delivery again. Cleared by the session's next pass or watch request,
   * whether or not it took them.
   */
  viewSupportResolved?: {
    serverSeq: number;
    graphs: Map<string, TrackedGraphState>;
  };

  /** Set once this session was admitted an explicit `entity_scope_key`
   * read (protocol.md §2's read row — the space's serving session, or the
   * service identity under a grant), and STICKY for the session's life:
   * it selects the session's WIRE VOCABULARY (fan-out stage A, protocol.md
   * §3) — every upsert, remove, and snapshot to it carries the instance
   * key from then on, so an instance delivered KEYED is always retracted
   * KEYED (an unkeyed remove names the session's OWN instance in its
   * replica: fan-out stage A's independent review, finding 1) — and the
   * instances it named are delivered to it for as long as it lives: the
   * admission is the session's, not the lease's. */
  leaseHolderReads?: boolean;

  /** Whether the session's latest open declared the serving binding
   * (`SessionDescriptor.actingAs: "space-owner"`): a serving runtime's
   * session, whose unnamed scoped read of a space it does not serve on
   * this server is refused (protocol.md §2's grant-scoped read). Fresh
   * per open, in every access-list mode. */
  servingBinding?: true;

  /** Whether the session is a serving loop's own, not a client's: its
   * latest open came over a connection from the process that holds this
   * server, declared the serving binding (a serving runtime of another
   * process), or declared that it is not demand
   * (`SessionDescriptor.demand`). A client signed with the same key as the
   * serving loop is still a client. Fresh per open, in every access-list
   * mode. */
  servingOwn?: true;

  /**
   * Whether the session is not client demand: its latest open declared so
   * (`SessionDescriptor.demand`), it is a session of a branch, which no
   * serving loop runs, or its client has closed it since that open
   * (`session.close`, `SessionRegistry.close()`). Such a session is not
   * client demand on any server, whoever signed it, where a serving loop's
   * own session of another kind is left out only by the server whose loop
   * it belongs to (`isServingSessionOf()`). Fresh per open, in every
   * access-list mode, so a closed session that resumes is demand again if
   * the resuming open says so.
   */
  notDemand?: true;

  /**
   * The branch the session is of (`SessionDescriptor.branch`), which its
   * commits, queries and watches read and write when they name none.
   * Absent for a session of the default branch.
   */
  branch?: BranchName;

  /** Client report supplied by the latest admitted open. */
  client?: ClientInfo;

  expiresAt: number | null;
  ownerConnectionId: string | null;
  /** Originating routed authority survives detach and is replaced only by admission. */
  routedAuthority?: () => boolean;
  principal?: string;

  /** The delegated READ binding (OW31; `SessionDescriptor.actingAs`):
   * the acting user — the space's ACL owner at open time, or the owner an
   * access list first names after an open that found none — this
   * session's READ-class capability decisions resolve as. Never
   * consulted for WRITE/OWNER requirements, the lease-holder read row,
   * or scoped-read identity (those key on `principal`, the envelope).
   * Re-resolved on every open; a resume without the marker drops it. */
  actingPrincipal?: string;

  /**
   * The root issuer of the proof chain this session's latest open presented
   * (04-protocol.md §4.5.1): the principal whose access-list grant every
   * capability decision for the session resolves from, READ, WRITE and OWNER
   * alike. `principal` stays the session's identity for everything else.
   * Fresh per open; a resume presenting no chain drops it.
   */
  capabilityPrincipal?: string;

  /**
   * The issuers of the proof chain this session's latest open presented,
   * root first. Fresh per open, like `capabilityPrincipal`.
   */
  chainIssuers?: readonly string[];

  /**
   * Whether the space's own key is a person's identity on this session's
   * space, which the person its spans record as `enduser.id` depends on.
   * The server decides it when the session opens, and again when a commit
   * changes the space's access list; `undefined` when neither the session's
   * principal nor its chain names the space's key.
   */
  ownKeyIsPerson?: boolean;

  /**
   * Set when the opening connection's client advertised `elidedVerdicts`:
   * its replica promotes a layer the verdict elides to the document its
   * transaction computed rather than folding it, so the engine may elide a
   * positional write for this session. Set per open
   * from the opening connection, and a resume by a client without the
   * capability is refused, since a replayed verdict may carry an elision only
   * such a replica handles.
   */
  elidedVerdicts?: boolean;
};

/**
 * A change to the sessions a {@link SessionRegistry} holds, as its observer
 * sees it. `opened` reports a session opened or resumed, with what the open
 * declared; `detached` reports its connection gone, or its client having
 * closed it; `removed` reports the session deleted, either explicitly or
 * after its detach expiry lapses.
 */
export type SessionLifecycleEvent =
  | {
    readonly kind: "opened";
    readonly space: string;
    readonly sessionId: string;
    readonly principal?: string;
    readonly readCeiling?: SessionReadCeiling;
    /** See `SessionState.servingOwn`. */
    readonly servingOwn?: true;
    /** See `SessionState.notDemand`. */
    readonly notDemand?: true;
  }
  | {
    readonly kind: "detached";
    readonly space: string;
    readonly sessionId: string;
    readonly expiresAt: number;

    /**
     * Set when the session's client closed it (`SessionRegistry.close()`),
     * which leaves it not client demand from now on
     * (`SessionState.notDemand`). Absent when its connection went without a
     * close, which leaves it as it was until it expires.
     */
    readonly closed?: true;
  }
  | {
    readonly kind: "removed";
    readonly space: string;
    readonly sessionId: string;
  };

type OpenSessionState = {
  /** The state the registry now holds for the session. */
  state: SessionState;
  sessionId: string;
  sessionToken: SessionToken;
  serverSeq: number;
  caughtUpLocalSeq?: number;
  resumed?: boolean;
  revokedConnectionId?: string;
};

const sessionKey = (space: string, sessionId: string): string =>
  `${space}\0${sessionId}`;

const authorizationError = (message: string): Error =>
  Object.assign(new Error(message), { name: "AuthorizationError" });

const revokedError = (message: string): Error =>
  Object.assign(new Error(message), { name: "SessionRevokedError" });

const nextSessionToken = (): SessionToken =>
  crypto.randomUUID() as SessionToken;

/** The `opened` event describing `session` as it stands. */
const openedEvent = (session: SessionState): SessionLifecycleEvent => ({
  kind: "opened",
  space: session.space,
  sessionId: session.id,
  ...(session.principal === undefined ? {} : { principal: session.principal }),
  ...(session.readCeiling === undefined
    ? {}
    : { readCeiling: session.readCeiling }),
  ...(session.servingOwn === true ? { servingOwn: true } : {}),
  ...(session.notDemand === true ? { notDemand: true } : {}),
});

/**
 * Whether the serving loop of `principal` leaves `session` out of client
 * demand: the session is one of that loop's own
 * (`SessionState.servingOwn`, signed by `principal`), or it is not
 * demand (`SessionState.notDemand`), whoever signed it. A session of
 * that principal from a client that made no such declaration, and any
 * session when `principal` is `undefined`, is not left out.
 */
export const isServingSessionOf = (
  session: {
    readonly principal?: string;
    readonly servingOwn?: true;
    readonly notDemand?: true;
  },
  principal: string | undefined,
): boolean =>
  principal !== undefined &&
  (session.notDemand === true ||
    (session.servingOwn === true && session.principal === principal));

export class SessionRegistry {
  readonly #ttlMs: number;
  #sessions = new Map<string, SessionState>();
  #observer: ((event: SessionLifecycleEvent) => void) | undefined;

  constructor(options: { ttlMs?: number } = {}) {
    this.#ttlMs = options.ttlMs ?? 30_000;
  }

  #prune(now = Date.now()): void {
    for (const [key, session] of this.#sessions) {
      if (session.expiresAt !== null && session.expiresAt <= now) {
        this.#sessions.delete(key);
        this.#observer?.({
          kind: "removed",
          space: session.space,
          sessionId: session.id,
        });
      }
    }
  }

  /**
   * Installs the one observer of this registry's changes, replacing any
   * installed before, so a registry two servers share reports to the one
   * that installed last; `undefined` removes it. It is called as each change
   * is made, with the registry already reflecting it, and a detached
   * session that lapses is reported when a read prunes it.
   */
  setObserver(
    observer: ((event: SessionLifecycleEvent) => void) | undefined,
  ): void {
    this.#observer = observer;
  }

  /**
   * The events that would bring an observer installed now up to date: an
   * `opened` for every session held, followed by a `detached` for each one
   * whose connection is gone. Given `space`, the events of that space's
   * sessions alone.
   */
  snapshot(space?: string): SessionLifecycleEvent[] {
    this.#prune();
    const events: SessionLifecycleEvent[] = [];
    for (const session of this.#sessions.values()) {
      if (space !== undefined && session.space !== space) continue;
      events.push(openedEvent(session));
      if (session.expiresAt !== null) {
        events.push({
          kind: "detached",
          space: session.space,
          sessionId: session.id,
          expiresAt: session.expiresAt,
        });
      }
    }
    return events;
  }

  open(
    space: string,
    session: SessionDescriptor,
    serverSeq: number,
    ownerConnectionId = "session-registry",
    principal?: string,
    actingPrincipal?: string,
    routed = false,
    elidedVerdicts = false,
    capabilityPrincipal?: string,
    inProcess = false,
    chainIssuers?: readonly string[],
  ): OpenSessionState {
    this.#prune();
    const sessionId = session.sessionId ?? crypto.randomUUID();
    const key = sessionKey(space, sessionId);
    const existing = this.#sessions.get(key);
    if (existing?.routedAuthority !== undefined && !routed) {
      throw authorizationError("A routed session requires a routed connection");
    }
    // A commit this session had accepted under the waived identity proof
    // may replay as an elided positional write, which only a replica that
    // promotes elided layers by their computed document handles; a client
    // that no longer advertises the capability opens a fresh session instead
    // of resuming this one.
    if (existing?.elidedVerdicts === true && !elidedVerdicts) {
      throw authorizationError(
        "A session opened with elidedVerdicts requires a client that advertises it",
      );
    }
    if (
      existing?.principal !== undefined &&
      principal !== existing.principal
    ) {
      throw authorizationError(
        `session ${sessionId} is already bound to ${existing.principal}`,
      );
    }
    // A session's replica holds one branch's documents, which a resume on
    // another branch would leave it holding as though they were that one's.
    if (
      existing !== undefined &&
      (existing.branch ?? DEFAULT_BRANCH) !== (session.branch ?? DEFAULT_BRANCH)
    ) {
      throw authorizationError(
        `session ${sessionId} is of another branch`,
      );
    }
    const onBranch = session.branch !== undefined &&
      session.branch !== DEFAULT_BRANCH;
    if (
      existing !== undefined &&
      session.sessionToken !== existing.sessionToken &&
      !(
        existing.resumeKey !== undefined &&
        existing.presentedToken !== undefined &&
        existing.resumeAttempt !== undefined &&
        session.resumeKey === existing.resumeKey &&
        session.sessionToken === existing.presentedToken &&
        // A superseded attempt, still in flight when a newer one restored
        // the session, must not take it back.
        session.resumeAttempt !== undefined &&
        session.resumeAttempt > existing.resumeAttempt
      )
    ) {
      throw revokedError(
        `session ${sessionId} resume token is no longer valid`,
      );
    }
    const seenSeq = Math.max(
      existing?.seenSeq ?? 0,
      session.seenSeq ?? 0,
    );
    const sessionToken = nextSessionToken();
    const revokedConnectionId = existing?.ownerConnectionId !== undefined &&
        existing.ownerConnectionId !== null &&
        existing.ownerConnectionId !== ownerConnectionId
      ? existing.ownerConnectionId
      : undefined;
    const state: SessionState = {
      id: sessionId,
      space,
      sessionToken,
      ...(session.resumeKey !== undefined
        ? { resumeKey: session.resumeKey }
        : {}),
      ...(session.resumeAttempt !== undefined
        ? { resumeAttempt: session.resumeAttempt }
        : {}),
      ...(session.sessionToken !== undefined
        ? { presentedToken: session.sessionToken }
        : {}),
      seenSeq,
      lastSyncedSeq: existing?.lastSyncedSeq ?? seenSeq,
      watches: existing?.watches ?? [],
      viewEpoch: existing?.viewEpoch ?? crypto.randomUUID(),
      views: existing?.views ?? [],
      viewEpochs: existing?.viewEpochs ?? new Map(),
      viewSelections: existing?.viewSelections ?? new Map(),
      viewDemandGraphs: existing?.viewDemandGraphs ?? new Map(),
      viewDemandEntities: existing?.viewDemandEntities ?? new Map(),
      watchIndex: existing?.watchIndex ?? new Map(),
      operationTrackedIds: existing?.operationTrackedIds ?? new Set(),
      operationWatches: existing?.operationWatches ?? [],
      operationCursors: existing?.operationCursors ?? new Map(),
      graphs: existing?.graphs ?? new Map(),
      entities: existing?.entities ?? new Map(),
      deliveredCrossings: existing?.deliveredCrossings ?? new Set(),
      trackedIds: existing?.trackedIds ??
        trackedIdsFromEntries(existing?.entities?.values() ?? []),
      caughtUpLocalSeq: existing?.caughtUpLocalSeq ?? 0,
      pendingCaughtUpLocalSeq: existing?.pendingCaughtUpLocalSeq ?? 0,
      forceFullResync: existing?.forceFullResync ?? false,
      viewPlansPending: existing?.viewPlansPending ?? false,
      viewSupportGrown: existing?.viewSupportGrown ?? false,
      viewSupportReplaced: existing?.viewSupportReplaced ?? false,
      ...(existing?.viewSupportResolved !== undefined
        ? { viewSupportResolved: existing.viewSupportResolved }
        : {}),
      ...(existing?.leaseHolderReads === true
        ? { leaseHolderReads: true }
        : {}),
      ...(session.client === undefined
        ? {}
        : { client: { ...session.client } }),
      expiresAt: null,
      ownerConnectionId,
      routedAuthority: existing?.routedAuthority,
      principal: existing?.principal ?? principal,
      // Fresh per open (never inherited), like the binding below: a
      // resuming client re-declares its ceiling, and an open declaring none
      // is a session that reads unbounded.
      ...(session.readCeiling !== undefined
        ? { readCeiling: session.readCeiling }
        : {}),
      ...(session.genesisRoot !== undefined
        ? { genesisRoot: session.genesisRoot }
        : {}),
      ...(session.spaceKind !== undefined
        ? { spaceKind: session.spaceKind }
        : {}),
      // Fresh per open (never inherited), like the ceiling: a resume that
      // declares no naming is a positional session.
      ...(session.instanceNames === true
        ? { instanceNames: true as const }
        : {}),
      // Fresh per open (never inherited): the binding reflects THIS
      // open's resolution against the current ACL; an open without the
      // marker carries none (fail-closed toward less authority).
      ...(actingPrincipal !== undefined ? { actingPrincipal } : {}),
      ...(session.actingAs === "space-owner"
        ? { servingBinding: true as const }
        : {}),
      ...(inProcess || session.actingAs === "space-owner" ||
          session.demand === false
        ? { servingOwn: true as const }
        : {}),
      // No serving loop runs a branch, so a session of one is demand on
      // nothing.
      ...(session.demand === false || onBranch
        ? { notDemand: true as const }
        : {}),
      ...(onBranch ? { branch: session.branch } : {}),
      // Fresh per open, like the binding: the chain THIS open presented.
      ...(capabilityPrincipal !== undefined ? { capabilityPrincipal } : {}),
      ...(chainIssuers !== undefined ? { chainIssuers } : {}),
      ...(elidedVerdicts ? { elidedVerdicts: true } : {}),
    };
    this.#sessions.set(key, state);
    this.#observer?.(openedEvent(state));
    return {
      state,
      sessionId,
      sessionToken,
      serverSeq,
      caughtUpLocalSeq: existing?.caughtUpLocalSeq ?? 0,
      ...(existing !== undefined ? { resumed: true } : {}),
      ...(revokedConnectionId ? { revokedConnectionId } : {}),
    };
  }

  get(space: string, sessionId: string): SessionState | null {
    this.#prune();
    return this.#sessions.get(sessionKey(space, sessionId)) ?? null;
  }

  /**
   * Like `get()`, except that it prunes nothing, so it may return a session
   * whose detach grace has run out but which no read has pruned yet.
   */
  peek(space: string, sessionId: string): SessionState | undefined {
    return this.#sessions.get(sessionKey(space, sessionId));
  }

  sessionsForSpace(space: string): SessionState[] {
    this.#prune();
    const sessions: SessionState[] = [];
    for (const session of this.#sessions.values()) {
      if (session.space === space) {
        sessions.push(session);
      }
    }
    return sessions;
  }

  /** Attributes a document to retained sessions without pruning or mutation. */
  documentInterests(query: DocumentInterestQuery): DocumentInterestsReport {
    return inspectDocumentInterests(this.#sessions.values(), query);
  }

  /** Every live session of one principal across ALL spaces — the
   * co-hosted serving identity's loopback sessions (its own space's and,
   * under FP2's cross-space reads, foreign spaces'). */
  sessionsForPrincipal(principal: string): SessionState[] {
    this.#prune();
    const sessions: SessionState[] = [];
    for (const session of this.#sessions.values()) {
      if (session.principal === principal) {
        sessions.push(session);
      }
    }
    return sessions;
  }

  /** Remove a session outright (e.g. its principal lost access). */
  remove(space: string, sessionId: string): void {
    if (this.#sessions.delete(sessionKey(space, sessionId))) {
      this.#observer?.({ kind: "removed", space, sessionId });
    }
  }

  updateSeenSeq(
    space: string,
    sessionId: string,
    seenSeq: number,
  ): SessionState | null {
    const session = this.get(space, sessionId);
    if (session === null) {
      return null;
    }
    session.seenSeq = Math.max(session.seenSeq, seenSeq);
    return session;
  }

  /** Clears a routed context's retained interests before a fresh-context restore. */
  clearRoutedInterests(space: string, sessionId: string): void {
    const session = this.#sessions.get(sessionKey(space, sessionId));
    if (session === undefined) return;
    session.watches = [];
    session.views = [];
    session.operationWatches = [];
    session.watchIndex = new Map();
    session.graphs = new Map();
    session.entities = new Map();
    session.deliveredCrossings = new Set();
    session.trackedIds = new Set();
    session.operationTrackedIds = new Set();
    session.operationCursors = new Map();
    session.viewEpochs = new Map();
    session.viewSelections = new Map();
    session.viewDemandGraphs = new Map();
    session.viewDemandEntities = new Map();
    session.forceFullResync = "routed-restore";
    session.viewPlansPending = false;
    session.viewSupportGrown = false;
    session.viewSupportReplaced = false;
    session.viewSupportResolved = undefined;
  }

  /**
   * Detaches the session `ownerConnectionId` holds, whose connection is
   * gone, and keeps it resumable until its detach grace runs out. It stays
   * what it was meanwhile, client demand included, since its client may
   * come back. Does nothing when another connection holds the session.
   */
  detach(space: string, sessionId: string, ownerConnectionId: string): void {
    this.#detach(space, sessionId, ownerConnectionId, false);
  }

  /**
   * Like `detach()`, except that the session's client closed it
   * (`session.close`), so it is not client demand from now on
   * (`SessionState.notDemand`): no serving loop derives for it, and it keeps
   * no space active. It stays resumable for the same grace, and keeps
   * everything else it holds meanwhile, its read ceiling among them.
   */
  close(space: string, sessionId: string, ownerConnectionId: string): void {
    this.#detach(space, sessionId, ownerConnectionId, true);
  }

  /** Helper for `detach()` and `close()`, which `closed` tells apart. */
  #detach(
    space: string,
    sessionId: string,
    ownerConnectionId: string,
    closed: boolean,
  ): void {
    const session = this.#sessions.get(sessionKey(space, sessionId));
    if (session?.ownerConnectionId !== ownerConnectionId) return;
    session.ownerConnectionId = null;
    session.expiresAt = Date.now() + this.#ttlMs;
    if (closed) session.notDemand = true;
    this.#observer?.({
      kind: "detached",
      space,
      sessionId,
      expiresAt: session.expiresAt,
      ...(closed ? { closed: true as const } : {}),
    });
  }
}
