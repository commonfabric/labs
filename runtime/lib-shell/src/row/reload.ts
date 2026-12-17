/** Recovery of one tab's authenticated row session across build changes. */

import { newestBuild, reloadForUpdate } from "@commonfabric/row-client";
import type {
  Bytes,
  EndSession,
  EventMessage,
  EventOutcome,
  FirstMessage,
  FrameMessage,
  Positions,
} from "@commonfabric/row-client/protocol";

import {
  type EventStorage,
  PendingEvents,
  PendingEventsStore,
  StorageUnavailable,
  type UnconfirmedAction,
} from "../../../row-client/src/host/pending-events.ts";
import {
  discontinuity,
  sessionSocket,
} from "../../../row-client/src/host/transport.ts";

export { sessionSocket };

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

  /** Sends one canonical wire image over the authenticated connection. */
  send(bytes: Bytes): boolean;

  /** Pages that reload in place can defer fetching optional modules. */
  buildScope?: "startup" | "complete";

  /** Installs only the resources in the supplied verified build. */
  replace(build: VerifiedBuild): void;

  /** Shows every unsaved action before offering an explicit reload. */
  warn(actions: readonly UnconfirmedAction[], proceed: () => void): void;
}

/** Keeps event identity stable across resubscription, redelivery and upgrades. */
export class RowSession {
  readonly #deployment: Deployment;
  readonly #principal: string;
  readonly #peer: RecoveryPeer;
  readonly #store: PendingEventsStore;
  readonly #live = new PendingEvents();
  readonly #generations = new Map<string, bigint>();
  readonly #rows = new Map<
    string,
    Map<number, { baseline: Bytes; positions: Positions }>
  >();
  #readable = false;
  #paused = false;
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
    this.#store = new PendingEventsStore(
      deployment.identity,
      principal,
      tab,
      storage,
    );
  }

  /** Actions still waiting for terminal receipts, in submission order. */
  get pending() {
    return this.#store.actions;
  }

  /** Restores a new build or reconnects an interrupted session. */
  async boot() {
    this.#connecting = true;
    try {
      try {
        await this.#store.load();
        this.#readable = true;
      } catch (error) {
        if (!(error instanceof StorageUnavailable)) throw error;
        // Private browsing can prevent even a read. Retain new actions in memory.
      }
      await this.#peer.connect(this.#principal);
      await this.#peer.subscribeFresh();
      if (this.#peer.queryOutcome && this.#readable) {
        for (const { clientEventId } of this.#store.actions) {
          await this.#store.recover(clientEventId, this.#peer.queryOutcome);
        }
      }
    } finally {
      this.#connecting = false;
    }
    this.#resend();
  }

  /** Sends every unsettled event again after its connection was replaced. */
  reconnected() {
    this.#resend();
  }

  /** Stops retry scheduling when the tab releases its connection. */
  close() {
    this.#paused = true;
    clearTimeout(this.#retry);
  }

  /** Registers a replayable core event before its first transmission. */
  submit(event: EventMessage, label: string) {
    if (this.#paused) throw new Error("Session paused");
    this.#store.track(event, label, this.#generations.get(event.space));
    this.#live.add(0, event);
    this.flush();
  }

  /** Releases ready retries when a socket drains or a busy deadline arrives. */
  flush() {
    clearTimeout(this.#retry);
    if (this.#paused || this.#connecting) return;
    const send = (bytes: Bytes) => this.#peer.send(bytes);
    const now = Date.now();
    const restored = this.#readable ? this.#store.replay(send, now) : undefined;
    const live = this.#live.flush(now, new Map(), send);
    const deadline = Math.min(restored ?? Infinity, live ?? Infinity);
    if (Number.isFinite(deadline)) {
      this.#retry = setTimeout(() => this.flush(), Math.max(0, deadline - now));
    }
  }

  /** Removes a settled invocation from memory and durable storage. */
  settle(outcome: EventOutcome) {
    this.#live.settle([outcome], Date.now());
    const saved = this.#store.settle(outcome);
    this.flush();
    return saved;
  }

  /** Returns the baseline held for one subscription in this generation. */
  baseline(space: string, subId: number) {
    return this.#rows.get(space)?.get(subId)?.baseline.slice();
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
      this.#resend();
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

  /** Freezes submissions until replacement or a failed verification. */
  async end(message: EndSession) {
    if (
      this.#paused ||
      (message.kind === "closing"
        ? message.reason !== "features"
        : message.reason !== "update-required")
    ) return false;
    this.#paused = true;
    clearTimeout(this.#retry);
    try {
      const build = await verifiedBuild(
        this.#deployment,
        this.#peer.buildScope,
      );
      return await reloadForUpdate(
        message,
        this.#store,
        () => this.#peer.replace(build),
        (actions, proceed) => this.#peer.warn(actions, proceed),
      );
    } catch (error) {
      this.#paused = false;
      throw error;
    }
  }

  #resend() {
    this.#store.reconnect();
    this.#live.resend();
    this.flush();
  }
}
