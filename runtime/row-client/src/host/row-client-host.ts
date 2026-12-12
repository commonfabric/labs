/** Coordinates a row session's transport, browser core, and renderer. */

import {
  type Bytes,
  type ClientMessage,
  decodeServerMessage,
  encodeMessage,
  type Positions,
  type RefusalMessage,
  type ServerMessage,
  type SubscribeMessage,
  type ViewWindow,
  type WindowMessage,
} from "../protocol/mod.ts";
import { readCoreReply } from "../protocol/binary.ts";
import {
  type DomContainer,
  type DomHost,
  Renderer,
  type RendererOptions,
  type RenderEvent,
  type RenderIssue,
} from "../render/mod.ts";
import type {
  CoreBridge,
  CoreEntry,
  CoreReply,
  EntryCounter,
} from "../worker/mod.ts";
import type { HostCoreCodec, RenderBatch } from "./core-codec.ts";
import { PendingEvents } from "./pending-events.ts";
import {
  browserClock,
  browserFrameScheduler,
  type Clock,
  type FrameScheduler,
} from "./scheduler.ts";
import type { RowTransport } from "./transport.ts";

/** The application-independent identity and parameters of a mounted view. */
export type ViewSubscription = Omit<
  SubscribeMessage,
  "kind" | "requestId" | "heldPlanHashes" | "positions"
>;

/** Dependencies and callbacks for one browser row session. */
export interface RowClientHostOptions {
  readonly document: DomHost;
  readonly root: DomContainer;
  readonly sessionId: string;
  readonly transport: RowTransport;
  readonly core: CoreBridge;
  readonly codec: HostCoreCodec;
  readonly entryCounter: EntryCounter;
  readonly clock?: Clock;
  readonly scheduler?: FrameScheduler;
  readonly renderer?: Omit<RendererOptions, "onEvent">;
  readonly onRenderIssues?: (issues: readonly RenderIssue[]) => void;
  readonly onLoadingChange?: (subId: number, loading: boolean) => void;
  readonly onSubscriptionRefused?: (subId: number) => void;
  readonly onError?: (error: unknown) => void;
  readonly releaseCore?: () => void;
}

type Request = SubscribeMessage | WindowMessage;

interface Subscription {
  readonly view: ViewSubscription;
  window: ViewWindow;
  positions?: Positions;
  request?: Request;
  cancelRetry?: () => void;
  retryAt?: number;
  loading: boolean;
  includeChanges: boolean;
}

interface Job {
  readonly run: () => void | Promise<void>;
  readonly connectionScoped: boolean;
}

function copyWindow(window: ViewWindow): ViewWindow {
  return { cursor: window.cursor.slice(), count: window.count };
}

/**
 * Owns the DOM and pending transmissions for one authenticated row session.
 * The session opener supplies the transport, byte codec, and core. Use
 * `releaseCore` to terminate an owned worker after the session unsubscribe.
 */
export class RowClientHost {
  readonly #options: RowClientHostOptions;
  readonly #renderer: Renderer;
  readonly #clock: Clock;
  readonly #scheduler: FrameScheduler;
  readonly #pending = new PendingEvents();
  readonly #subscriptions = new Map<number, Subscription>();
  readonly #usedSubIds = new Set<number>();
  #removeTransportListener = () => {};
  #queue: Job[] = [];
  #running = false;
  #closing: Promise<void> | undefined;
  #connected = false;
  #restoringConnection = false;
  #lastSeq = 0n;
  #recoveryRequests: Map<number, number> | undefined;
  #nextRequest = 0;
  #heldPlanHashes: readonly string[] = [];
  #dirty = false;
  #cancelFrame: (() => void) | undefined;
  #tickQueued = false;
  #cancelEventRetry: (() => void) | undefined;

  /** Constructs an instance and attaches the session's transport and renderer. */
  constructor(options: RowClientHostOptions) {
    this.#options = options;
    this.#clock = options.clock ?? browserClock;
    this.#scheduler = options.scheduler ?? browserFrameScheduler;
    this.#renderer = new Renderer(options.document, options.root, {
      ...options.renderer,
      onEvent: (event) => this.submit(event),
    });
    this.#removeTransportListener = options.transport.listen({
      connected: (connected) => this.#connectionChanged(connected),
      receive: (bytes) => this.#receive(bytes),
      fail: (error) => this.#fail(error),
    });
    if (this.#closing) this.#removeTransportListener();
  }

  /** Opens a subscription. A subscription number identifies one view lifetime. */
  subscribe(view: ViewSubscription): void {
    if (this.#closing) return;
    if (this.#usedSubIds.has(view.subId)) {
      throw new Error("Subscription number already used");
    }
    this.#usedSubIds.add(view.subId);
    const sub: Subscription = {
      view: { ...view, parameters: view.parameters.slice() },
      window: copyWindow(view.window),
      loading: false,
      includeChanges: view.includeChanges,
    };
    this.#subscriptions.set(view.subId, sub);
    this.#enqueue(() => {
      if (!this.#restoringConnection && !sub.request) {
        this.#request(sub, "subscribe");
      }
    });
  }

  /** Sets a subscription's desired window. */
  window(subId: number, window: ViewWindow): void {
    const sub = this.#subscriptions.get(subId);
    if (!sub || this.#closing) return;
    const desired = sub.window = copyWindow(window);
    this.#enqueue(() => {
      if (
        !this.#restoringConnection && sub.window === desired &&
        sub.request?.kind !== "subscribe" && sub.request?.window !== desired
      ) {
        this.#request(sub, "window");
      }
    });
  }

  /** Enters the core once for a gesture and applies its result on return. */
  submit(event: RenderEvent): void {
    if (this.#closing) return;
    this.#enqueue(() => {
      const { core, codec } = this.#options;
      const bytes = codec.encodeGesture(event);
      const now = this.#clock.now();
      return this.#enter("submit", () => core.submit(bytes, now), (payload) => {
        const result = codec.decodeSubmit(payload);
        if (result.event) this.#pending.add(result.event);
        this.#apply(result);
        this.#flushEvents();
      });
    });
  }

  /** Unmounts a view by releasing its subscription in the core and server. */
  unmount(subId: number): void {
    if (this.#closing) return;
    const sub = this.#subscriptions.get(subId);
    if (!sub) return;
    this.#subscriptions.delete(subId);
    this.#cancelRequest(sub);
    this.#enqueue(() => {
      const { core, codec } = this.#options;
      this.#send({ kind: "unsubscribe", subId });
      return this.#enter(
        "unsubscribe",
        () => core.unsubscribe({ kind: "subscription", subId }),
        (payload) => this.#apply(codec.decodeChanges(payload)),
      );
    });
  }

  /** Releases the session, rendered DOM, listeners, and scheduled work. */
  close(): Promise<void> {
    if (this.#closing) return this.#closing;
    const closing = Promise.withResolvers<void>();
    this.#closing = closing.promise;
    this.#removeTransportListener();
    this.#cancelFrame?.();
    this.#cancelEventRetry?.();
    for (const sub of this.#subscriptions.values()) this.#cancelRequest(sub);
    this.#subscriptions.clear();
    this.#usedSubIds.clear();
    this.#pending.clear();
    this.#heldPlanHashes = [];
    this.#recoveryRequests = undefined;
    this.#queue = [];
    this.#options.transport.close();
    this.#enqueue(() =>
      this.#releaseSession().then(closing.resolve, closing.reject)
    );
    return this.#closing;
  }

  async #releaseSession(): Promise<void> {
    const { core, sessionId, releaseCore, entryCounter } = this.#options;
    try {
      this.#renderer.dispose();
    } finally {
      try {
        entryCounter.count("unsubscribe");
        readCoreReply(await core.unsubscribe({ kind: "session", sessionId }));
      } finally {
        releaseCore?.();
      }
    }
  }

  #connectionChanged(connected: boolean): void {
    if (this.#closing || connected === this.#connected) return;
    this.#connected = connected;
    this.#restoringConnection = connected;
    this.#lastSeq = 0n;
    this.#recoveryRequests = undefined;
    this.#discardQueuedDeliveries();
    for (const sub of this.#subscriptions.values()) {
      this.#cancelRequest(sub, true);
    }
    if (!connected) return;
    this.#enqueue(() => {
      for (const sub of this.#subscriptions.values()) {
        this.#request(sub, "subscribe");
      }
      this.#pending.resend();
      this.#restoringConnection = false;
      this.#flushEvents();
      this.#requestPaint();
    }, true);
  }

  #receive(bytes: Bytes): void {
    if (this.#closing || !this.#connected) return;
    let message: ServerMessage;
    try {
      message = decodeServerMessage(bytes);
    } catch (error) {
      this.#fail(error);
      return;
    }
    if (message.seq <= this.#lastSeq) return;
    if (this.#recoveryRequests) {
      if (
        (message.kind !== "first" && message.kind !== "refusal") ||
        this.#recoveryRequests.get(message.requestId) !== message.subId
      ) return;
      this.#recoveryRequests = undefined;
    } else if (message.seq !== this.#lastSeq + 1n) {
      this.#recover();
      return;
    }
    this.#lastSeq = message.seq;
    this.#enqueue(() => {
      const { core, codec } = this.#options;
      return this.#enter("deliver", () => core.deliver(bytes), (payload) => {
        this.#heldPlanHashes = [...codec.decodeHeldPlanHashes(payload)];
        this.#applyDelivery(message);
        this.#dirty = true;
        this.#requestPaint();
      });
    }, true);
  }

  #recover(): void {
    this.#discardQueuedDeliveries();
    for (const sub of this.#subscriptions.values()) {
      sub.cancelRetry?.();
      sub.cancelRetry = undefined;
    }
    const requests = this.#recoveryRequests = new Map<number, number>();
    this.#enqueue(() => {
      if (this.#subscriptions.size === 0) {
        throw new Error("Cannot recover row sequence without a subscription");
      }
      for (const sub of this.#subscriptions.values()) {
        this.#request(sub, "subscribe", requests);
      }
      this.#pending.resend();
    }, true);
  }

  #discardQueuedDeliveries(): void {
    this.#queue = this.#queue.filter((job) => !job.connectionScoped);
    this.#cancelEventRetry?.();
    this.#cancelEventRetry = undefined;
  }

  #applyDelivery(message: ServerMessage): void {
    switch (message.kind) {
      case "first": {
        const sub = this.#subscriptions.get(message.subId);
        if (sub) {
          sub.positions = message.positions;
          sub.includeChanges = false;
          if (sub.request?.requestId === message.requestId) {
            this.#completeRequest(sub);
          }
        }
        break;
      }
      case "frame": {
        for (const delta of message.deltas) {
          const sub = this.#subscriptions.get(delta.subId);
          if (!sub) continue;
          sub.positions = delta.positions;
          if (
            delta.requestId !== undefined &&
            delta.requestId === sub.request?.requestId
          ) {
            this.#completeRequest(sub);
          }
        }
        const spaces = this.#pending.settle(
          message.outcomes,
          this.#clock.now(),
        );
        if (
          this.#connected && !this.#recoveryRequests &&
          !this.#restoringConnection
        ) {
          for (const sub of this.#subscriptions.values()) {
            if (spaces.has(sub.view.space)) this.#request(sub, "subscribe");
          }
        }
        break;
      }
      case "refusal":
        this.#refusal(message);
        break;
      case "stream":
        break;
    }
    this.#flushEvents();
  }

  #request(
    sub: Subscription,
    kind: Request["kind"],
    recoveryRequests = this.#recoveryRequests,
  ): void {
    if (!this.#subscriptions.has(sub.view.subId)) return;
    const retryAt = (this.#restoringConnection || recoveryRequests) &&
        kind === "subscribe"
      ? sub.retryAt
      : undefined;
    this.#cancelRequest(sub);
    if (!this.#connected || (kind === "window" && this.#recoveryRequests)) {
      this.#setLoading(sub, true);
      return;
    }

    const requestId = ++this.#nextRequest;
    const { window, positions } = sub;
    const request: Request = kind === "subscribe"
      ? {
        ...sub.view,
        kind,
        requestId,
        window,
        positions,
        includeChanges: sub.includeChanges,
        heldPlanHashes: this.#heldPlanHashes,
      }
      : { kind, requestId, subId: sub.view.subId, window };
    sub.request = request;
    if (kind === "subscribe") recoveryRequests?.set(requestId, sub.view.subId);
    this.#setLoading(sub, true);
    if (sub.request !== request) return;
    if (retryAt !== undefined && retryAt > this.#clock.now()) {
      this.#scheduleRequestRetry(sub, request, retryAt);
    } else {
      this.#send(request);
    }
  }

  #refusal(message: RefusalMessage): void {
    const sub = this.#subscriptions.get(message.subId);
    const request = sub?.request;
    if (!sub || !request || request.requestId !== message.requestId) return;
    if (message.reason === "refused") {
      this.#cancelRequest(sub);
      this.#setLoading(sub, false);
      this.#options.onSubscriptionRefused?.(message.subId);
      return;
    }
    const retryAt = this.#clock.now() + message.retryAfterMs;
    this.#scheduleRequestRetry(sub, request, retryAt);
  }

  #scheduleRequestRetry(
    sub: Subscription,
    request: Request,
    retryAt: number,
  ): void {
    sub.retryAt = retryAt;
    sub.cancelRetry?.();
    const retry = () => {
      sub.cancelRetry = undefined;
      if (
        sub.request !== request || !this.#connected ||
        (this.#recoveryRequests &&
          !this.#recoveryRequests.has(request.requestId))
      ) {
        return;
      }
      const remaining = retryAt - this.#clock.now();
      if (remaining > 0) {
        sub.cancelRetry = this.#scheduler.delay(retry, remaining);
      } else {
        sub.retryAt = undefined;
        this.#send(request);
      }
    };
    sub.cancelRetry = this.#scheduler.delay(
      retry,
      Math.max(0, retryAt - this.#clock.now()),
    );
  }

  #completeRequest(sub: Subscription): void {
    const window = sub.request?.window;
    this.#cancelRequest(sub);
    if (window === sub.window) this.#setLoading(sub, false);
    else this.#request(sub, "window");
  }

  #cancelRequest(sub: Subscription, preserveRetry = false): void {
    sub.cancelRetry?.();
    sub.cancelRetry = undefined;
    sub.request = undefined;
    if (!preserveRetry) sub.retryAt = undefined;
  }

  #setLoading(sub: Subscription, loading: boolean): void {
    if (sub.loading === loading) return;
    sub.loading = loading;
    this.#options.onLoadingChange?.(sub.view.subId, loading);
  }

  #send(message: ClientMessage): void {
    if (!this.#connected || this.#closing) return;
    this.#options.transport.send(encodeMessage(message));
  }

  #flushEvents(): void {
    this.#cancelEventRetry?.();
    this.#cancelEventRetry = undefined;
    if (
      !this.#connected || this.#closing || this.#recoveryRequests ||
      this.#restoringConnection
    ) return;
    const now = this.#clock.now();
    const retryAt = this.#pending.flush(now, (bytes) => {
      return this.#options.transport.send(bytes);
    });
    if (retryAt !== undefined) {
      this.#cancelEventRetry = this.#scheduler.delay(() => {
        this.#enqueue(() => this.#flushEvents());
      }, retryAt - now);
    }
  }

  #requestPaint(): void {
    if (
      this.#closing || this.#recoveryRequests || !this.#dirty ||
      this.#cancelFrame || this.#tickQueued
    ) return;
    this.#cancelFrame = this.#scheduler.requestFrame(() => {
      this.#cancelFrame = undefined;
      this.#tickQueued = true;
      this.#enqueue(() => {
        this.#tickQueued = false;
        if (this.#recoveryRequests) return;
        this.#dirty = false;
        const { core, codec } = this.#options;
        const now = this.#clock.now();
        return this.#enter("tick", () => core.tick(now), (payload) => {
          this.#apply(codec.decodeChanges(payload));
        });
      });
    });
  }

  #apply(batch: RenderBatch): void {
    for (const template of batch.templates ?? []) {
      this.#renderer.registerTemplate(
        template.key,
        template.definition,
        template.constants,
      );
    }
    const issues = this.#renderer.apply(batch.changes);
    if (issues.length) this.#options.onRenderIssues?.(issues);
  }

  #enter(
    entry: CoreEntry,
    call: () => CoreReply,
    accept: (payload: Bytes) => void,
  ): void | Promise<void> {
    this.#options.entryCounter.count(entry);
    const result = call();
    const receive = (bytes: Bytes) => {
      if (!this.#closing) accept(readCoreReply(bytes));
    };
    if (result instanceof Promise) return result.then(receive);
    receive(result);
  }

  #enqueue(run: Job["run"], connectionScoped = false): void {
    this.#queue.push({ run, connectionScoped });
    if (!this.#running) this.#drain();
  }

  #drain(): void {
    this.#running = true;
    let job: Job | undefined;
    while ((job = this.#queue.shift()) !== undefined) {
      try {
        const result = job.run();
        if (result instanceof Promise) {
          result.catch((error) => this.#fail(error)).then(() => this.#drain());
          return;
        }
      } catch (error) {
        this.#fail(error);
      }
    }
    this.#running = false;
  }

  #fail(error: unknown): void {
    if (this.#closing) return;
    this.close().catch(() => {});
    this.#options.onError?.(error);
  }
}
