/** Recovery of one tab's authenticated row session across build changes. */

import {
  DeploymentUnavailable,
  newestBuild,
  type SignedDescription,
  storeThenReload,
} from "@commonfabric/client";
import {
  type Bytes,
  decodeClientMessage,
  type EndSession,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  type FrameMessage,
  type Positions,
} from "@commonfabric/client/protocol";

import { RowDisconnected } from "../../../client/src/driver/connection.ts";
import { DirectoryBusy } from "../../../client/src/driver/mod.ts";
import {
  type EventStorage,
  PendingEventsStore,
  type RecoveryProblem,
  StorageUnavailable,
  type UnconfirmedAction,
} from "../../../client/src/host/pending-events.ts";
import { SessionSockets } from "../../../client/src/host/session-sockets.ts";
import {
  type DefaultRoots,
  directoryEndpoint,
  directorySocket,
  discontinuity,
  sessionSocket,
} from "../../../client/src/host/transport.ts";

import { unknownOutcomeMessage } from "./refusal.ts";

export { RowDisconnected, sessionSocket };

/** When to send an action again after an answer that names no delay. */
const RETRY_MS = 1000;

/** The browser core's name in a build's manifest. */
const CORE = "commonfabric_core_wasm.wasm";
/** Shown if a page has a plan that its build cannot read, and stays open. */
const UNREADABLE = "This page needs another version of Common Fabric, " +
  "which could not be loaded. Reload the page to try again.";

/** Where a tab keeps which builds it has loaded because a server asked. */
const UPDATES = "cf.row.updates";

/** The builds in the tab's record at `key`. */
function loadedBuilds(key: string) {
  return sessionStorage.getItem(key)?.split(" ") ?? [];
}

/** Adds a build to the tab's record at `key`. */
function recordBuild(key: string, build: string) {
  sessionStorage.setItem(key, [...loadedBuilds(key), build].join(" "));
}

/** The server asks for a newer build, and the tab has loaded the newest. */
export class AnotherVersionNeeded extends Error {
  /** Constructs an instance with the message for the person. */
  constructor(options?: ErrorOptions) {
    super("This page needs another version of Common Fabric.", options);
  }
}

/** Whether a session ended because the page needs a newer build (CONN-21). */
export function asksForUpdate(message: EndSession) {
  return message.kind === "closing"
    ? message.reason === "features"
    : message.reason === "update-required";
}

/**
 * Records that the tab loads `build` because a server asked for a newer one.
 * Throws `AnotherVersionNeeded` if the tab has done so before, or if it cannot
 * keep the record: a build that does not help must not load forever.
 */
export function claimUpdate({ manifest }: VerifiedBuild) {
  try {
    if (!loadedBuilds(UPDATES).includes(manifest.identifier)) {
      return recordBuild(UPDATES, manifest.identifier);
    }
  } catch (cause) {
    throw new AnotherVersionNeeded({ cause });
  }
  throw new AnotherVersionNeeded();
}

/** Verified assets, including the worker and core. */
export type VerifiedBuild = Awaited<ReturnType<typeof newestBuild>>;

/** Deployment identity and fetch implementation shared by embedding and updates. */
export interface Deployment {
  /** Base location of the signed description. */
  base: URL;

  /** Pinned deployment DID. */
  identity: string;

  /** Deployment clock estimate for linking before the first handshake. */
  now?: () => bigint;

  /** Transport for the description and immutable assets. */
  request?: typeof fetch;

  /** Live channels owned by a shell tab, shared across its authenticated sessions. */
  channels?: {
    /** Whether a session is open, or waits for its handshake. */
    readonly inUse: boolean;

    open(
      login?: boolean,
    ): Promise<
      {
        socket: WebSocket;
        homeRoot?: string;
        profileRoot?: string;
        defaultRoots?: DefaultRoots;
      }
    >;
    refresh(delay?: number): Promise<void>;

    /** Ends every session. Others open only after the next `refresh()`. */
    disconnect(): void;

    close(): void;
  };
}

/**
 * Pins one shell startup and refreshes the signed endpoint on reconnect.
 * `sockets` can hold a connection prepared before the description arrived. A
 * session takes it only once the description's signature is verified, and it
 * closes where the signature does not hold.
 */
export async function browserDeployment(
  base: URL,
  pin?: string,
  initial?: SignedDescription,
  sockets = new SessionSockets(),
): Promise<Deployment> {
  let endpoint: Awaited<ReturnType<typeof directoryEndpoint>>;
  try {
    endpoint = await directoryEndpoint(base, pin, initial);
  } catch (error) {
    sockets.close();
    throw error;
  }
  const { identity, date, received } = endpoint;
  let refreshing: Promise<void> | undefined;
  let closed = false;
  let cancelDelay: (() => void) | undefined;

  // All sessions wait for the same verified replacement, even when the
  // browser goes offline before the server can answer discovery.
  async function refresh(delay: number) {
    let backoff = 250;
    while (!closed) {
      if (delay) {
        await new Promise<void>((resolve) => {
          const timer = setTimeout(resolve, delay);
          cancelDelay = () => {
            clearTimeout(timer);
            resolve();
          };
        });
        cancelDelay = undefined;
        if (closed) return;
      }
      try {
        endpoint = await directoryEndpoint(base, identity);
        if (!closed) sockets = new SessionSockets();
        refreshing = undefined;
        return;
      } catch (error) {
        if (!(error instanceof DeploymentUnavailable)) throw error;
        delay = backoff;
        backoff = Math.min(10_000, backoff * 2);
      }
    }
  }

  return {
    base,
    identity,
    // HTTP Date has whole-second precision. Device grants must be valid
    // even if the page reloads during the second in which they were issued.
    now: !pin && Number.isFinite(date)
      ? () =>
        BigInt(date + 1000 * Math.floor((performance.now() - received) / 1000))
      : undefined,
    channels: {
      get inUse() {
        return sockets.inUse;
      },
      async open(login) {
        if (refreshing) await refreshing;
        if (closed) throw new Error("Deployment closed");
        const { socket, homeRoot, profileRoot, defaultRoots } = endpoint;
        return {
          socket: sockets.open(socket, login),
          homeRoot,
          profileRoot,
          defaultRoots,
        };
      },
      refresh(delay = 0) {
        if (!refreshing) {
          refreshing = refresh(delay);
          sockets.close();
        }
        return refreshing;
      },
      disconnect() {
        sockets.close();
      },
      close() {
        closed = true;
        cancelDelay?.();
        sockets.close();
      },
    },
  };
}

/** Opens the socket together with the lineages from its signed description. */
export function deviceChannel(server: Deployment) {
  return server.channels?.open() ??
    directorySocket(server.base.href, server.identity);
}

/** Verifies the complete build for mirrors or only the startup files for a tab. */
export function verifiedBuild(
  { base, identity, request }: Deployment,
  scope: "startup" | "complete" = "complete",
) {
  return newestBuild(new URL(base), identity, request, scope);
}

/** Operations owned by the shell's session and renderer. */
export interface RecoveryPeer {
  /** Completes authentication as the expected principal. */
  connect(principal: string): Promise<void>;

  /** Establishes fresh baselines without positions before replay. */
  subscribeFresh(space?: string): Promise<void>;

  /** Discards derived state and outstanding deliveries for the old history. */
  discard(space: string, reason: "generation" | "regression"): void;

  /** Checks journaled invocations before releasing retries. */
  queryOutcome?: Parameters<PendingEventsStore["recover"]>[1];

  /**
   * Sends one canonical wire image. A projected action rejects with
   * `RowDisconnected` when a replacement connection can recover its receipt.
   */
  send(bytes: Bytes): boolean | Promise<EventOutcome>;

  /** Reports actions that need a new gesture or have an unknown outcome. */
  report?(error: unknown): void;

  /** Pages that reload in place can defer fetching optional modules. */
  buildScope?: "startup" | "complete";

  /** Installs only the resources in the supplied verified build. */
  replace(build: VerifiedBuild): void;

  /** Shows every unsaved action before offering an explicit reload. */
  warn(actions: readonly UnconfirmedAction[], proceed: () => void): void;
}

/** Receives the result of an uncertain action once a new connection knows it. */
export type Recovered = (
  outcome: EventOutcome,
  problem?: RecoveryProblem,
) => void;

/** Keeps event identity stable across resubscription, redelivery and upgrades. */
export class RowSession {
  readonly #deployment: Deployment;
  readonly #principal: string;
  readonly #peer: RecoveryPeer;
  readonly #store: PendingEventsStore;
  /** Where the page keeps which builds it has loaded to read a plan. */
  readonly #tried: string;
  readonly #receipts = new Map<string, PromiseWithResolvers<EventOutcome>>();
  readonly #recovered = new Set<Recovered>();
  readonly #watchers = new Set<() => void>();
  readonly #views = new Set<(outcome: EventOutcome) => void>();
  readonly #discarded = new Set<string>();

  /** One promise for each view that has to subscribe on the new connection. */
  readonly #subscribing = new Set<Promise<void>>();
  #joining?: Promise<void>;
  #interrupted?: PromiseWithResolvers<void>;
  /** Receipts that also belong to views joining during the check. */
  #answers?: Parameters<Recovered>[];

  readonly #generations = new Map<string, bigint>();
  readonly #rows = new Map<
    string,
    Map<number, { baseline: Bytes; positions: Positions }>
  >();
  /** The socket of the last new session that a view moved to. */
  #opened?: WebSocket;
  #wake?: () => void;
  readonly #beforeReload = new Set<() => void>();
  #paused = false;
  #closed = false;
  #leaving = false;
  #replacing?: Promise<boolean>;
  #connecting = false;
  #retry?: ReturnType<typeof setTimeout>;

  /** Constructs an instance scoped to a stable tab ID and principal. */
  constructor(
    deployment: Deployment,
    principal: string,
    tab: string,
    peer: RecoveryPeer,
    storage?: EventStorage,
  ) {
    this.#deployment = deployment;
    this.#principal = principal;
    this.#peer = peer;
    this.#tried = "cf.row.core." + tab;
    this.#store = new PendingEventsStore(
      deployment.identity,
      principal,
      tab,
      storage,
      (clientEventId) => {
        const reason = { class: "dependency" } as const;
        this.#notify({ kind: "rejected", clientEventId, reason });
      },
    );
  }

  /** Whether the journal is asking for the outcome of this event. */
  awaitingOutcome(id: string): boolean {
    return this.#store.isHeld(id);
  }

  /** Actions still waiting for terminal receipts, in submission order. */
  get pending() {
    return this.#store.actions;
  }

  /**
   * The waiting actions that the server may not have read on the connection
   * that the view uses, and the later ones that depend on them.
   */
  get unread() {
    return this.#store.unread;
  }

  /** The waiting actions that are lost with this page. */
  get unsaved() {
    return this.#store.unsaved;
  }

  /**
   * The actions that wait for an answer in this session, grouped by space,
   * oldest first.
   */
  get waiting() {
    return this.#store.waiting;
  }

  /** Whether an action still has to be sent, for the first time or again. */
  get hasUnsent() {
    return this.#store.hasUnsent;
  }

  /** Calls `changed` whenever `waiting` can have changed, until it is stopped. */
  watch(changed: () => void) {
    this.#watchers.add(changed);
    return () => {
      this.#watchers.delete(changed);
    };
  }

  /**
   * Gives `view` the outcome of each action that the person discards, so that
   * it takes back what it showed for the action. Returns a function that ends
   * this.
   */
  attach(view: (outcome: EventOutcome) => void) {
    this.#views.add(view);
    return () => {
      this.#views.delete(view);
    };
  }

  /**
   * Gives up a waiting action, and with it each later one that depends on it.
   * Returns how many that were. The other actions go on. If the server has run
   * the action already, its effect stays, and the views show it as they show
   * any other change.
   */
  discard(clientEventId: string): number {
    const before = this.pending.length;
    const outcome = {
      kind: "rejected",
      clientEventId,
      reason: { class: "unavailable" },
    } as const;
    this.#discarded.add(clientEventId);
    this.settle(outcome).catch((error) => this.#report(error));
    const count = before - this.pending.length;
    for (const view of this.#views) view(outcome);
    return count;
  }

  /**
   * Gives up the waiting actions `ids`, also in storage, so that no later page
   * sends them. If the server has run an action already, its effect stays.
   */
  async forget(ids: ReadonlySet<string>) {
    await this.#store.forget(ids);
    this.#changed();
  }

  /** Records that the connection of the view is lost, and its sends with it. */
  disconnected() {
    this.#store.disconnected();
  }

  /** Whether the person discarded the action, so that no reason is shown. */
  discarded(clientEventId: string) {
    return this.#discarded.has(clientEventId);
  }

  /** Whether the session has stopped taking actions. */
  get paused() {
    return this.#paused;
  }

  /**
   * Whether the page is being replaced, after the unconfirmed actions were
   * stored or the person chose to go on without them.
   */
  get leaving() {
    return this.#leaving;
  }

  /** Registers the mounted view's settlement check while receipts are pending. */
  hasPendingReplay(wake: () => void) {
    if (!this.waiting.length) return false;
    this.#wake = wake;
    return true;
  }

  /** Restores a new build or reconnects an interrupted session. */
  async boot() {
    this.#store.stopRecovery();
    this.#connecting = true;
    try {
      try {
        await this.#store.load();
      } catch (error) {
        if (!(error instanceof StorageUnavailable)) throw error;
        // Private browsing can prevent even a read. Retain new actions in memory.
      }
      // The saved actions wait from now on, also while there is no connection.
      this.#changed();
      await this.#peer.connect(this.#principal);
      this.#store.nextSession();
      await this.#peer.subscribeFresh();
      await this.#resume();
    } finally {
      this.#connecting = false;
    }
    this.flush();
  }

  /**
   * Checks uncertain events against the replacement connection. Several views
   * can move to it at once. The last check covers all of them, so each result
   * goes to every view that has asked and is not released. It waits until each
   * view has `subscribed`, since the answer can be for any of them.
   * `opened` identifies a new session. A gap on the same socket leaves it out.
   */
  reconnected(
    recovered?: Recovered,
    opened?: WebSocket,
    subscribed?: Promise<void>,
  ) {
    if (recovered) this.#recovered.add(recovered);
    if (opened && opened !== this.#opened) {
      this.#opened = opened;
      this.#store.nextSession();
    }
    // With no receipt to look up, the connection can be ready while the
    // worker still loads. A view joining a check can still get its answers
    // after the last action has left the journal.
    if (!this.#joining && !this.pending.length) {
      this.#store.stopRecovery();
      return Promise.resolve();
    }
    if (subscribed) this.#subscribing.add(subscribed);
    return this.#joining ??= this.#resumeViews();
  }

  async #resumeViews() {
    // A retry from the last connection must not ask while the views open.
    this.#store.stopRecovery();
    this.#connecting = true;
    this.#interrupted = Promise.withResolvers<void>();
    if (this.#paused) this.#interrupted.resolve();
    const answers: Parameters<Recovered>[] = [];
    this.#answers = answers;
    try {
      do {
        await this.#waitForViews();
      } while (this.#subscribing.size);
      if (this.#paused) return;
      await this.#resume();
    } finally {
      try {
        // A view can join after the first receipt has left the journal.
        while (this.#subscribing.size) await this.#waitForViews();
        for (const answer of answers) {
          for (const recovered of this.#recovered) recovered(...answer);
        }
      } finally {
        this.#answers = undefined;
        this.#interrupted = undefined;
        this.#joining = undefined;
        this.#connecting = false;
      }
    }
    this.flush();
  }

  #waitForViews() {
    const views = Promise.all(this.#subscribing);
    this.#subscribing.clear();
    // A paused connection may never finish subscribing. A failed reload
    // needs to be able to flush the same session again.
    return this.#interrupted
      ? Promise.race([views, this.#interrupted.promise])
      : views;
  }

  #pause() {
    this.#paused = true;
    this.#store.stopRecovery();
    this.#interrupted?.resolve();
    clearTimeout(this.#retry);
  }

  /** Stops forwarding recovered results to a view that has closed. */
  releaseRecovered(recovered: Recovered) {
    this.#recovered.delete(recovered);
  }

  /**
   * Stops retry scheduling when the tab releases its connection. The server
   * still runs the events it was sent, so waiting events are sent first, as
   * many as fit beside the unsubscribe messages. The rest is lost.
   */
  close(subscriptions = 1) {
    try {
      this.#flush(subscriptions);
    } catch (error) {
      this.#report(error);
    }
    this.#closed = true;
    this.#pause();
    for (const receipt of this.#receipts.values()) {
      receipt.reject(new Error("Session closed"));
    }
  }

  /**
   * Registers a replayable core event before its first transmission.
   * `independentOf` names the earlier events that it can run before.
   * `unanswered` says that the core can still replace the message.
   */
  submit(
    event: EventMessage,
    label: string,
    independentOf?: readonly string[],
    unanswered?: boolean,
  ) {
    if (this.#paused) throw new Error("Session paused");
    const generation = this.#generations.get(event.space);
    this.#store.track(event, label, generation, independentOf, unanswered);
    this.flush();
    this.#changed();
  }

  /** Takes the message in which an action states all its values. */
  restate(event: EventMessage) {
    this.#store.restate(event).catch((error) => this.#report(error));
    this.flush();
  }

  /** Forgets an event that another sender takes over. */
  drop(clientEventId: string) {
    const dropped = this.#store.drop(clientEventId);
    this.#wakeIfSettled();
    this.#changed();
    return dropped.catch((error) => this.#report(error));
  }

  /** Lets mounted views hand over their edits before storing a new build's journal. */
  beforeReload(prepare: () => void) {
    this.#beforeReload.add(prepare);
    return () => this.#beforeReload.delete(prepare);
  }

  /** Waits for the final receipt even if it arrives through recovery. */
  async invoke(event: EventMessage, label: string) {
    const receipt = Promise.withResolvers<EventOutcome>();
    const id = event.clientEventId;
    if (this.#receipts.has(id)) throw new Error("Duplicate submission");
    this.#receipts.set(id, receipt);
    try {
      this.submit(event, label);
      return await receipt.promise;
    } finally {
      this.#receipts.delete(id);
    }
  }

  /** Releases ready retries when a socket drains or a busy deadline arrives. */
  flush() {
    this.#flush();
  }

  #flush(closing?: number) {
    clearTimeout(this.#retry);
    if (this.#paused || this.#connecting) return;
    const now = Date.now();
    const deadline = this.#store.flush(
      (bytes) => {
        const sent = this.#peer.send(bytes);
        if (typeof sent === "boolean") return sent;
        sent.then((outcome) => {
          // No view shows the answer to an action that is sent without one.
          if (!this.#receipts.has(outcome.clientEventId)) {
            this.#reportUnknown(outcome);
          }
          return this.settle(outcome);
        }, (error) => {
          if (error instanceof RowDisconnected) return;
          const event = decodeClientMessage(bytes);
          if (event.kind !== "event") throw error;
          const { clientEventId } = event;
          if (error instanceof DirectoryBusy) {
            const retryAfterMs = error.retryAfterMs ?? RETRY_MS;
            return this.settle({ kind: "busy", clientEventId, retryAfterMs });
          }
          this.#receipts.get(clientEventId)?.reject(error);
          this.#store.unsent(clientEventId);
          const saved = this.settle({
            kind: "rejected",
            clientEventId,
            reason: { class: "invalid" },
          });
          this.#report(error);
          return saved;
        }).catch((error) => this.#report(error));
        return true;
      },
      now,
      closing,
    );
    if (deadline !== undefined) {
      this.#retry = setTimeout(() => this.flush(), Math.max(0, deadline - now));
    }
  }

  /** Removes a settled invocation from memory and durable storage. */
  settle(outcome: EventOutcome) {
    const saved = this.#store.settle(outcome);
    this.#notify(outcome);
    this.flush();
    this.#changed();
    return saved;
  }

  /** Returns the baseline held for one subscription in this generation. */
  baseline(space: string, subId: number) {
    return this.#rows.get(space)?.get(subId)?.baseline.slice();
  }

  /** A replacement view can have its own clock, including a private branch. */
  releaseBaseline(space: string, subId: number) {
    this.#rows.get(space)?.delete(subId);
  }

  /** Returns false when the caller must drop this delivery and await a new baseline. */
  async receive(space: string, message: FirstMessage | FrameMessage) {
    const generation = message.kind === "first"
      ? message.positions.generation
      : message.deltas[0]?.positions.generation ?? message.generation;
    if (
      generation === undefined || (message.kind === "frame" &&
        message.deltas.some((delta) =>
          delta.positions.generation !== generation
        ))
    ) {
      throw new Error("Invalid store generation");
    }
    const previous = this.#generations.get(space);
    this.#generations.set(space, generation);
    const updates = message.kind === "first" ? [message] : message.deltas;
    const held = this.#rows.get(space);
    const changed = previous !== undefined && previous !== generation;
    if (
      changed ||
      updates.some(({ subId, positions }) =>
        discontinuity(held?.get(subId)?.positions, positions)
      )
    ) {
      this.#rows.delete(space);
      this.#peer.discard(space, changed ? "generation" : "regression");
      await this.#peer.subscribeFresh(space);
      await this.reconnected();
      return false;
    }
    if (message.kind === "first") {
      let rows = this.#rows.get(space);
      if (!rows) this.#rows.set(space, rows = new Map());
      rows.set(message.subId, {
        baseline: message.rows.slice(),
        positions: { ...message.positions },
      });
    } else {
      for (const { subId, positions } of updates) {
        const image = held?.get(subId);
        if (image) image.positions = { ...positions };
      }
      for (const refusal of message.refusals ?? []) held?.delete(refusal.subId);
      for (const outcome of message.outcomes) await this.settle(outcome);
    }
    return true;
  }

  /**
   * Handles the errors of a page that runs the browser core at `core`. A server
   * can send a plan that only a newer core can read. The page then loads the
   * newest build with the `update` of its connection (CONN-21). `report` gets
   * every other error, and a message if no build can help. A page that has closed
   * or lost its connection gets neither the build nor the message. A lost page is
   * drawn again on its next connection, and then asks again.
   */
  errors(
    core: string,
    connection: () =>
      | { socket: WebSocket; update: () => Promise<void> }
      | undefined,
    report: (error: unknown) => void,
  ) {
    const open = () => {
      const current = connection();
      if (current?.socket.readyState === WebSocket.OPEN) return current;
    };
    return async (error: unknown) => {
      if (!(error instanceof Error && error.cause === "invalid_plan")) {
        return report(error);
      }
      try {
        const build = await this.#newerBuild(core);
        const current = open();
        if (!current) return;
        if (!build) return report(new Error(UNREADABLE));
        // A plan that no build can read must not reload the page forever.
        recordBuild(this.#tried, build);
        await current.update();
      } catch (cause) {
        if (open()) report(new Error(UNREADABLE, { cause }));
      }
    };
  }

  /** The newest build, if it has another browser core and was not tried yet. */
  async #newerBuild(core: string) {
    const { manifest } = await verifiedBuild(
      this.#deployment,
      this.#peer.buildScope,
    );
    const { pathname } = new URL(core, this.#deployment.base);
    const same = manifest.files.some((f) =>
      f.name === CORE && f.path === pathname
    );
    if (!same && !loadedBuilds(this.#tried).includes(manifest.identifier)) {
      return manifest.identifier;
    }
  }

  /**
   * Loads the page again for an end that asks for an update of the page.
   * `accept` can refuse the build, as for `reload()`.
   */
  end(message: EndSession, accept?: (build: VerifiedBuild) => void) {
    if (!asksForUpdate(message)) return Promise.resolve(false);
    return this.reload(accept);
  }

  /**
   * Stores the unconfirmed actions and loads the newest build in place of the
   * page, which sends them again. Freezes submissions until replacement or a
   * failed verification. `accept` gets the verified build first, and the page
   * stays if it throws. If the actions cannot be stored, the person gets their
   * list and decides, and a later call tries to store them again. A call while
   * another one runs, or after the page began to leave, shares its result.
   * Returns false, and does nothing, if the session is closed.
   */
  reload(accept?: (build: VerifiedBuild) => void): Promise<boolean> {
    if (this.#replacing) return this.#replacing;
    if (this.#leaving) return Promise.resolve(true);
    if (this.#closed) return Promise.resolve(false);
    return this.#replacing = this.#replace(accept);
  }

  async #replace(accept?: (build: VerifiedBuild) => void) {
    this.#pause();
    try {
      const build = await verifiedBuild(
        this.#deployment,
        this.#peer.buildScope,
      );
      accept?.(build);
      for (const prepare of this.#beforeReload) prepare();
      await storeThenReload(
        this.#store,
        () => {
          this.#leaving = true;
          this.#peer.replace(build);
        },
        (actions, proceed) => this.#peer.warn(actions, proceed),
      );
      return true;
    } catch (error) {
      this.#paused = this.#closed;
      this.#leaving = false;
      throw error;
    } finally {
      this.#replacing = undefined;
    }
  }

  #changed() {
    for (const changed of this.#watchers) changed();
  }

  #wakeIfSettled() {
    if (this.#wake && !this.waiting.length) {
      const wake = this.#wake;
      this.#wake = undefined;
      wake();
    }
  }

  #notify(outcome: EventOutcome, problem?: string) {
    if (outcome.kind === "busy") return;
    this.#wakeIfSettled();
    const receipt = this.#receipts.get(outcome.clientEventId);
    if (problem) {
      const error = new Error(problem + " for event " + outcome.clientEventId);
      receipt?.reject(error);
      this.#report(error);
    } else receipt?.resolve(outcome);
  }

  #reportUnknown(outcome: EventOutcome) {
    if (outcome.kind === "unknown") {
      this.#report(new Error(unknownOutcomeMessage));
    }
  }

  #report(error: unknown) {
    if (this.#peer.report) this.#peer.report(error);
    else console.error(error);
  }

  #resume() {
    return this.#store.resume(
      this.#peer.queryOutcome,
      (outcome, problem) => {
        // A synchronous host can echo the receipt through `settle`. Give the
        // original waiter the recovery result before forwarding the rollback.
        try {
          this.#notify(outcome, problem);
          this.#changed();
          // Only the view that made the action says this itself.
          const { clientEventId } = outcome;
          if (
            !this.#recovered.size || this.#store.restored(clientEventId)
          ) this.#reportUnknown(outcome);
        } finally {
          if (this.#answers) {
            this.#answers.push([outcome, problem]);
          } else {
            for (const recovered of this.#recovered) {
              recovered(outcome, problem);
            }
          }
        }
      },
      () => this.flush(),
      (error) => this.#report(error),
      () => this.#subscribing.size ? this.#waitForViews() : undefined,
    );
  }
}
