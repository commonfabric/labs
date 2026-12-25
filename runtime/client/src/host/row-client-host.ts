/** Coordinates a row session's transport, browser core, and renderer. */

import { deepEqual } from "@commonfabric/js-values/deep-equal";

import {
  type Binding,
  ReviewLabels,
  saveOutcomeQuery,
  snapshotDigest,
  templateEvidence,
} from "../trusted/interaction.ts";
import type { SubmitGuest } from "../guest/compiled.ts";
import { PresenceBridge } from "../presence/bridge.ts";
import type { Bound } from "../protocol/outcome.ts";
import { encodeSpaceMessage, type SpaceReply } from "../protocol/space.ts";
import {
  encodeSignedGestureEvidence,
  gesturePayload,
  type Review,
  type SignedGesture,
} from "../trusted/review.ts";
import {
  CollaborativeEditor,
  type EditorHost,
  type UnsavedText,
} from "../bindings/collaborative.ts";
import { sortUpdates, updatesByEditor } from "./editor-updates.ts";
import {
  type Bytes,
  decodeMessage,
  type EditorAddress,
  type EditorDeliveries,
  type EditorDelivery,
  editorOccurrence,
  encodeMessage,
  encodeOutcomeQuery,
  encodeTextEdit,
  type EventMessage,
  type EventOutcome,
  type FrameMessage,
  type KnownClientMessage,
  type KnownServerMessage,
  type LockMode,
  maxPath,
  type OutcomeQuery,
  outcomeQuery,
  type Positions,
  type RefusalMessage,
  type SaveCondition,
  type SavePatternResult,
  type SaveResult,
  type Settled,
  type SourceBundle,
  type SourceReply,
  type SourceResult,
  type SubscribeMessage,
  type SubscriptionDelta,
  type TextEdit,
  textHandler,
  type ViewMessage,
  type ViewWindow,
  type WindowMessage,
} from "../protocol/mod.ts";
import {
  baselineMode,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
  readCoreReply,
} from "../protocol/binary.ts";
import {
  changedReview,
  type DomContainer,
  type DomElement,
  type DomHost,
  type PaintedTemplate,
  Renderer,
  type RendererOptions,
  type RenderEvent,
  type RenderIssue,
} from "../render/mod.ts";
import { insideAddress } from "../render/links.ts";
import { activation, type ReviewTarget } from "../render/renderer.ts";
import type {
  CoreBridge,
  CoreEntry,
  CoreReply,
  EntryCounter,
} from "../worker/mod.ts";
import type { HostCoreCodec, PaintedPlace, RenderBatch } from "./core-codec.ts";
import { type Gesture, GestureLine } from "./gesture-line.ts";
import {
  EVENT_WINDOW,
  PendingEvents,
  type RecoveryProblem,
  recoveryRejection,
  uncertainMiss,
} from "./pending-events.ts";
import {
  browserClock,
  browserFrameScheduler,
  type Clock,
  type FrameScheduler,
} from "./scheduler.ts";
import { decodeRowDelivery, type RowTransport } from "./transport.ts";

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
  /** Allocates across all hosts sharing an engine session. */
  readonly nextRequestId?: () => number;
  readonly core: CoreBridge;
  readonly codec: HostCoreCodec;
  readonly entryCounter: EntryCounter;
  readonly clock?: Clock;
  readonly scheduler?: FrameScheduler;
  readonly renderer?: Omit<
    RendererOptions,
    "onEvent" | "onReview" | "onReviewPress" | "onGuest"
  >;
  readonly confirmReview?: (review: Review) => Promise<SignedGesture>;
  /** Reports the number of changes applied at the end of a frame. */
  readonly onTick?: (changes: number) => void;

  readonly onRenderIssues?: (issues: readonly RenderIssue[]) => void;
  readonly onLoadingChange?: (subId: number, loading: boolean) => void;
  /**
   * The server refused a request of a subscription. After a refused
   * `subscribe` it sends nothing more for it. `bound` is the limit that the
   * read reached, where the server names one.
   */
  readonly onSubscriptionRefused?: (
    subId: number,
    request: "subscribe" | "window",
    bound?: Bound,
  ) => void;

  /** Reports whether a signed relay can still query installation receipts. */
  readonly recoverSaves?: () => boolean;

  /** Recovers events accepted by a transport that journals its own sends. */
  readonly recoverEvents?: (
    recovered: (outcome: EventOutcome, problem?: RecoveryProblem) => void,
  ) => Promise<void>;

  /** Wakes the host when journal recovery settles without a view frame. */
  readonly hasPendingReplay?: (wake: () => void) => boolean;

  /** Names the event of a gesture, with the time when the person made it. */
  readonly onInvocation?: (clientEventId: string, madeAtMs: number) => void;

  /** Reports the caller-visible receipt after the frame has been applied. */
  readonly onOutcome?: (reply: EventOutcome) => void;

  /** Retains an editor invocation for the shell's reload protocol. */
  readonly onTextEdit?: (event: EventMessage) => void;

  /**
   * Receives a notice with text that a person typed into an editor and that
   * was not saved, if the editor is no longer on the page to show it.
   */
  readonly onUnsavedText?: (notice: HTMLElement) => void;

  /** Holds typed text that this host could not send before it closed. */
  readonly unsavedTexts?: UnsavedTexts;

  /** Takes an event out of the journal, because `unsavedTexts` has its text. */
  readonly dropEvent?: (clientEventId: string) => void;

  readonly onError?: (error: unknown) => void;
  /** Maximum bytes retained by queued deliveries. Defaults to two full frames. */
  readonly maxQueuedDeliveryBytes?: number;

  /** Idle core unsubscribe timeout in milliseconds. Defaults to 5,000. */
  readonly shutdownTimeoutMs?: number;

  /** Terminates an owned worker and aborts any outstanding worker calls. */
  readonly releaseCore?: () => void;
}

/** Source and compile options for one save. A single open space is implicit. */
export interface PatternSave extends SourceBundle {
  readonly space?: string;
  readonly lockMode?: LockMode;
  readonly expectedPlanHash?: string;
  readonly condition?: SaveCondition;
}

/** Terminal save outcome after any server-directed retries. */
export type PatternSaveResult =
  | Exclude<SaveResult, { kind: "busy" }>
  | {
    readonly kind: "recovered";
    readonly outcome: Extract<Settled["state"], { kind: "found" }>["outcome"];
  };

/** An authenticated installation survives a disconnect until its receipt is known. */
type PendingSource =
  & {
    readonly bytes: Bytes;
    readonly reject: (error: Error) => void;
    cancelRetry?: () => void;
  }
  & (
    | {
      readonly kind: "source";
      readonly planHash: string;
      readonly resolve: (result: SourceResult) => void;
    }
    | {
      readonly kind: "save";
      readonly install?: {
        space: string;
        clientEventId: string;
        created: bigint;
        sentGeneration?: bigint;
      };
      readonly resolve: (result: PatternSaveResult) => void;
    }
  );

/** A direct press on a reviewed control. */
interface Press {
  /** The control, with the values that it showed at the press. */
  readonly target: ReviewTarget;

  /** Whether an answer can still confirm those values. */
  readonly waits: () => boolean;

  /**
   * Signs the evidence from the latest delivery, or returns nothing if that
   * does not hold those values.
   */
  readonly sign: () => Bytes | undefined;
}

/** A direct press that entered the core. */
interface EnteredPress {
  readonly event: RenderEvent;
  readonly target: ReviewTarget;

  /** Position of the last gesture that made this press. */
  last: number;

  /** Identifier of the event that the core made for it. */
  id?: string;

  /** Whether the person learns from its answer what became of it. */
  told?: boolean;
}

/** Whether a view at `held` contains what an event committed at `needed`. */
function includes(held: Positions, needed: Positions): boolean {
  return held.space >= needed.space &&
    (held.user ?? needed.user ?? 0n) >= (needed.user ?? 0n);
}

type Request = SubscribeMessage | WindowMessage;
type SubscriptionReply = Extract<
  KnownServerMessage,
  { kind: "first" | "refusal" }
>;

interface Subscription {
  policyEpoch?: number;
  readonly view: ViewSubscription;
  window: ViewWindow;
  confirmedWindow?: ViewWindow;
  positions?: Positions;

  /**
   * The plans that the core held at the last baseline of this view. Of the
   * view's own pattern, only the version that it shows is one of them.
   */
  heldPlanHashes?: readonly string[];

  /** The answered request that a server names when it ends the open view. */
  opened?: number;
  render?: { seq: bigint; labels: ReviewLabels };
  request?: Request;
  cancelRetry?: () => void;
  retryAt?: number;
  loading: boolean;
  includeChanges: boolean;
  /**
   * The tab's values that the next session needs for this view. They are empty
   * if the view reads such values and none of them can be sent.
   */
  sessionValues?: Bytes;
}

function compareBytes(a: object, b: object) {
  if (!(a instanceof Uint8Array && b instanceof Uint8Array)) return undefined;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

/** A code editor and the template that contains it. */
interface BoundEditor {
  readonly editor: CollaborativeEditor;

  /** Absent for an editor that only sends what an earlier page has kept. */
  readonly painted?: PaintedTemplate;
  readonly hole: number;

  /** Names the text of this editor in `unsavedTexts`. */
  readonly key: string;

  /** Tells apart the editors of an instance that the page shows twice. */
  readonly mount: number;

  /** What the template belongs to, once the core has answered. */
  place?: PaintedPlace;

  /** The history of the space that the editor's text belongs to. */
  generation?: bigint;

  /** When the edit was created whose answer has not arrived. */
  sentAtMs?: number;

  /** When an earlier page created the text that this editor sends. */
  readonly typedAtMs?: number;

  /** Whether `unsavedTexts` has text of this editor. */
  kept?: boolean;

  /** Whether the editor has left the page. */
  retired?: boolean;
}

/** Names an editor to the server. */
function editorAddress(
  { hole, mount }: BoundEditor,
  { subId, view, ...where }: PaintedPlace,
): EditorAddress {
  return { subId, view, hole, at: { ...where, mount } };
}

/** Text that a person typed into one editor, for a later page to send. */
export interface KeptText {
  readonly typed: UnsavedText;

  /** Where the editor was. The subscription ended with its page. */
  readonly place: Omit<PaintedPlace, "subId">;
  readonly hole: number;

  /** The history of the space that has the text. A restore begins another. */
  readonly generation: bigint;

  /** When the oldest edit was created. */
  readonly typedAtMs: number;
}

/**
 * How long after its creation a kept text is still sent. A server recognizes
 * a repeated event for one day, and could store an older one twice.
 */
const sendableMs = 86_400_000;

/**
 * Keeps typed text from one page of a tab to the next. The pages of one tab
 * share it. It gives a text only to pages of the person who typed it.
 */
export interface UnsavedTexts {
  /**
   * Stores a text, or removes it once the server has it. Returns whether there
   * was room for it.
   */
  keep(key: string, text?: KeptText): boolean;

  /** Lets another host of this document take the text. */
  release(key: string): void;

  /** Gives this host the texts of a space that no other host is sending. */
  take(space: string): (readonly [key: string, text: KeptText])[];
}

interface PreparedReview {
  readonly sub: Subscription;
  readonly positions: Positions;
  readonly turn: number;
  readonly time: number;
  readonly bytes: Bytes;
  readonly event: EventMessage;
}

interface Job {
  readonly run: () => void | Promise<void>;
  readonly connectionScoped: boolean;
  readonly deliveryBytes: number;
  readonly recoveryFrame?: RecoveryFrame;
}

/** A journal receipt has already retired the invocation that could replay it. */
interface RecoveryFrame {
  message: FrameMessage;
  readonly journaled: boolean;
}

/** The part of a server frame still waiting for replacement baselines. */
interface DeferredFrame extends RecoveryFrame {
  readonly mountReuse: boolean;
  readonly deliveryBytes: number;
  readonly outcomeSpaces: ReadonlyMap<string, string>;
}

const maxQueuedDeliveries = 256;
const previewTimeoutMs = 5000;

function copyWindow(window: ViewWindow): ViewWindow {
  return { cursor: window.cursor.slice(), count: window.count };
}

/**
 * Owns the DOM and pending transmissions for one authenticated row session.
 * The session opener supplies the transport, byte codec, and core. Use
 * `releaseCore` to terminate an owned worker when the session closes.
 */
export class RowClientHost {
  readonly #options: RowClientHostOptions;
  readonly #renderer: Renderer;
  readonly #renderSequences = new WeakMap<Bytes, bigint>();
  readonly #guestCalls = new Map<
    string,
    (reply: Awaited<ReturnType<SubmitGuest>>) => void
  >();
  readonly #clock: Clock;
  readonly #scheduler: FrameScheduler;
  readonly #pending = new PendingEvents();
  readonly #queries = new Map<number, {
    query: OutcomeQuery;
    origin: EventMessage | number;
    cancel?: () => void;
  }>();
  #presence?: PresenceBridge;
  readonly #editors = new Set<BoundEditor>();

  /** Editors on the page whose address the core has not given yet. */
  #unplaced: { bound: BoundEditor; painted: PaintedTemplate }[] = [];

  #editorMounts = 0;
  readonly #sourceRequests = new Map<number, PendingSource>();
  readonly #subscriptions = new Map<number, Subscription>();
  readonly #usedSubIds = new Set<number>();
  readonly #recoveringSubs = new Map<number, string>();
  readonly #recoveryReplies = new Set<number>();
  readonly #deferredFrames = new Set<DeferredFrame>();
  readonly #reloadingSpaces = new Map<string, Set<number>>();
  readonly #maxQueuedDeliveryBytes: number;
  readonly #shutdownTimeoutMs: number;
  #removeTransportListener = () => {};
  #queue: Job[] = [];
  #turn = 0;
  #prepareWhenIdle?: () => void;
  #cancelPreview?: () => void;
  #applied = 0n;
  #queuedDeliveryBytes = 0;
  #deferredDeliveryBytes = 0;
  #deliveringOutcomes: readonly EventOutcome[] = [];
  #drainingDeferredFrame = false;
  #running = false;
  #inFlight: Promise<void> | undefined;
  #closing: Promise<void> | undefined;
  #connected = false;
  #restoringConnection = false;
  #lastSeq = 0n;
  #sessionId?: string;
  readonly #activations = new Map<
    string,
    { subId: number; mounted: () => boolean }
  >();

  /** Gestures from the first press on that waits for an answer. */
  readonly #line = new GestureLine();

  /** The last direct press that entered the core. */
  #pressed?: EnteredPress;

  /** How many gestures the person made. */
  #gestures = 0;
  #recoveryEpoch = 0;
  #awaitingRecoveryAnchor = false;
  readonly #reviews = new Map<
    number,
    (reply?: Extract<SpaceReply, { kind: "nonce" }>) => void
  >();
  #nextRequest = 0;
  #heldPlanHashes: readonly string[] = [];
  #dirty = false;
  /** How many new baselines of a shown view the page has painted. */
  #baselines = 0;
  #editorPaints = 0;
  #textSaved?: PromiseWithResolvers<void>;

  /** Whether the page goes now and the next one sends the typed text. */
  #handsOver = false;
  #settlement?: PromiseWithResolvers<void>;
  #cancelSettlement?: () => void;
  #cancelTurn: (() => void) | undefined;
  #cancelFrame: (() => void) | undefined;
  #tickQueued = false;
  #cancelDeadline: (() => void) | undefined;
  #cancelEventRetry: (() => void) | undefined;

  /** Constructs an instance and attaches the session's transport and renderer. */
  constructor(options: RowClientHostOptions) {
    this.#options = options;
    this.#maxQueuedDeliveryBytes = options.maxQueuedDeliveryBytes ??
      MAX_FRAME_BYTES * 2;
    this.#shutdownTimeoutMs = options.shutdownTimeoutMs ?? 5000;
    if (
      !Number.isSafeInteger(this.#maxQueuedDeliveryBytes) ||
      this.#maxQueuedDeliveryBytes <= 0 ||
      !Number.isFinite(this.#shutdownTimeoutMs) || this.#shutdownTimeoutMs < 0
    ) {
      throw new RangeError("Invalid row client delivery or shutdown limits");
    }
    this.#clock = options.clock ?? browserClock;
    this.#scheduler = options.scheduler ?? browserFrameScheduler;
    this.#renderer = new Renderer(options.document, options.root, {
      bindEditor: (...args) => this.#bindEditor(...args),
      ...options.renderer,
      onReviewPress: (target) => this.#reviewPress(target),
      onReview: (target) => this.#review(target),
      onEvent: (event) => this.submit(event),
      onGuest: (event, signal) =>
        new Promise((resolve) => {
          const close = () => resolve({ kind: "fault" });
          if (signal.aborted || this.#closing) return close();
          let id: string | undefined;
          const finish = (reply: Awaited<ReturnType<SubmitGuest>>) => {
            if (id) this.#guestCalls.delete(id);
            signal.removeEventListener("abort", abort);
            resolve(reply);
          };
          const abort = () => finish({ kind: "fault" });
          signal.addEventListener("abort", abort, { once: true });
          this.#submit(event, undefined, (result) => {
            if (signal.aborted) return;
            if (result?.event) {
              id = result.event.clientEventId;
              this.#guestCalls.set(id, finish);
              return;
            }
            const refusal = result?.changes.find((c) => c.kind === "Refused");
            if (result && !refusal) return finish({ kind: "committed" });
            finish({
              kind: "refused",
              class: refusal?.reason.class ?? "policy",
              reason: "Guest call refused",
            });
          }, signal);
        }),
    });
    this.#removeTransportListener = options.transport.listen({
      connected: (connected, reason) =>
        this.#connectionChanged(connected, reason),
      receive: (bytes) => this.#receive(bytes),
      fail: (error) => this.#fail(error),
    });
    if (this.#closing) this.#removeTransportListener();
  }

  /** Exposes the target space of events retained by the host. */
  get accessForTestingOnly(): {
    readonly pendingEventSpace: (clientEventId: string) => string | undefined;
  } {
    return { pendingEventSpace: (id) => this.#pending.spaceFor(id) };
  }

  /**
   * Waits for mounted baselines, terminal receipts and their worker and DOM
   * updates through a quiet animation frame. A refused baseline or closed
   * session rejects the wait.
   */
  whenSettled(): Promise<void> {
    if (this.#closing) return Promise.reject(new Error("Row session closed"));
    const wait = this.#settlement ??= Promise.withResolvers<void>();
    this.#checkSettlement();
    return wait.promise;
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
    this.#reloadingSpaces.get(view.space)?.add(view.subId);
    if (this.#recoveringSubs.size) {
      this.#recoveringSubs.set(view.subId, view.space);
    }
    this.#enqueue(() => {
      if (!this.#restoringConnection && !sub.request) {
        this.#request(sub, "subscribe");
      }
    });
  }

  /**
   * Requests source by plan hash. Supply the space when there is no unique
   * subscribed space. A disconnect or sequence gap rejects the request. A
   * request that finds the space busy waits and repeats.
   */
  async fetchSource(planHash: string, space?: string): Promise<SourceResult> {
    const requestId = this.#requestId();
    const bytes = encodeMessage({
      kind: "source",
      requestId,
      space: this.#sourceSpace(space),
      planHash,
    });
    const { promise, resolve, reject } = Promise.withResolvers<SourceResult>();
    this.#sourceRequests.set(requestId, {
      kind: "source",
      planHash,
      bytes,
      resolve,
      reject,
    });
    this.#sendSource(requestId, bytes);
    return await promise;
  }

  /**
   * Sends a snapshot of the bundle. Initializes a missing lock or updates
   * the supplied lock by default. Returns diagnostics at compiler locations.
   * On reconnect, a signed save first queries its installation receipt.
   */
  async savePattern(bundle: PatternSave): Promise<PatternSaveResult> {
    const requestId = this.#requestId();
    const space = this.#sourceSpace(bundle.space);
    const baseline = Array.from(this.#subscriptions.values()).find(
      (sub) => sub.view.space === space && sub.positions,
    )?.positions;
    const install =
      this.#options.transport.welcome?.interaction || this.#options.recoverSaves
        ? {
          space,
          clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
          created: BigInt(this.#clock.now()),
          sentGeneration: baseline && (baseline.generation ?? 0n),
        }
        : undefined;
    const bytes = encodeMessage({
      kind: "save",
      clientEventId: install?.clientEventId,
      createdAtMs: install?.created,
      requestId,
      space,
      bundle,
      lockMode: bundle.lockMode ??
        (bundle.lock === undefined ? "init" : "update"),
      expectedPlanHash: bundle.expectedPlanHash,
      condition: bundle.condition,
    });
    const { promise, resolve, reject } = Promise.withResolvers<
      PatternSaveResult
    >();
    this.#sourceRequests.set(requestId, {
      kind: "save",
      install,
      bytes,
      resolve,
      reject,
    });
    this.#sendSource(requestId, bytes);
    return await promise;
  }

  /** Sets a subscription's desired window. */
  window(subId: number, window: ViewWindow): void {
    const sub = this.#subscriptions.get(subId);
    if (!sub || this.#closing) return;
    const desired = sub.window = copyWindow(window);
    this.#enqueue(() => {
      if (
        !this.#restoringConnection && sub.window === desired &&
        sub.request?.window !== desired
      ) {
        this.#syncWindow(sub);
      }
    });
  }

  // The socket can reconnect while the worker is resetting the session,
  // before a subscription request exists for the new connection.
  #reviewReady(sub: Subscription | undefined) {
    return this.#connected && !this.#restoringConnection &&
      !this.#recoveringSubs.size && this.#subscriptions.size === 1 &&
      !!sub?.confirmedWindow && sub.request?.kind !== "subscribe";
  }

  /**
   * Compares what a control showed with the latest delivery, each time that
   * the result is called. It gives the bindings if the delivery holds those
   * values, and otherwise says whether a later one still can.
   */
  #disclosure(sub: Subscription, target: ReviewTarget) {
    const digests = new Map<string, string>();
    return () => {
      if (
        !sub.render || !this.#reviewReady(sub) ||
        this.#subscriptions.get(sub.view.subId) !== sub
      ) return "changed";
      const bindings: Binding[] = [];
      let settled = false;
      for (const [name, column] of target.columns) {
        const [binding] = sub.render.labels.bindings({
          ...target,
          template: target.windowId,
          columns: new Map([[name, column]]),
        }, "confirmed") ?? [];
        if (!binding) {
          settled ||= target.settled(name);
          continue;
        }
        // A delivery can change the labels or provenance behind unchanged
        // text.
        const digest = snapshotDigest([binding]).toHex();
        if ((digests.get(name) ?? digest) !== digest) return "changed";
        digests.set(name, digest);
        bindings.push(binding);
      }
      if (bindings.length === target.columns.size) {
        return { seq: sub.render.seq, bindings };
      }
      return settled ? "superseded" : "unconfirmed";
    };
  }

  #reviewPress(target: ReviewTarget) {
    if (!this.#connected) return () => false;
    if (!this.#options.transport.welcome?.interaction) return;
    const sub = this.#subscriptions.values().next().value;
    if (!sub) return () => false;
    const disclosure = this.#disclosure(sub, target);
    const unchanged = () => disclosure() !== "changed";
    return unchanged() ? unchanged : () => false;
  }

  /** Pins the delivery at activation, or at focus for a server-issued challenge. */
  #review(target: ReviewTarget) {
    const confirm = this.#options.confirmReview;
    const transport = this.#options.transport;
    const direct = !!transport.welcome?.interaction &&
      this.#options.document === globalThis.document;
    if (direct && target.onFocus) return;
    const sub = this.#subscriptions.values().next().value;
    // A component may submit directly without a pointer or Space press.
    if (direct && !this.#reviewReady(sub)) {
      this.#refuseChanged();
      return;
    }
    if (
      (!confirm && !direct) || !this.#connected ||
      this.#subscriptions.size !== 1 ||
      !sub?.view.instance || !sub.positions
    ) return;
    const { space, instance } = sub.view;
    const { positions } = sub;
    const owningRow = target.owningRow ?? instance;
    const bindings = sub.render?.labels.bindings({
      ...target,
      template: target.windowId,
    });
    const render = sub.render && bindings
      ? { seq: sub.render.seq, bindings }
      : undefined;
    const reply = Promise.withResolvers<string | undefined>();
    if (transport.welcome?.interaction) {
      if (!render && !direct) return;
      // The session signs this single-use identifier with the invocation.
      // The server checks the delivery and validity independently.
      reply.resolve(crypto.getRandomValues(new Uint8Array(32)).toHex());
    } else {
      const requestId = this.#requestId();
      const bytes = encodeSpaceMessage({
        kind: "review",
        requestId,
        space,
        instance,
        verbId: target.handler,
        action: {
          owningRow,
          templateHash: target.templateHash,
          actionNode: target.node,
          positions,
        },
      });
      this.#reviews.set(
        requestId,
        (challenge) => reply.resolve(challenge?.nonce),
      );
      if (!transport.send(bytes)) {
        this.#reviews.delete(requestId);
        return;
      }
    }
    const epoch = this.#recoveryEpoch;
    const disclosure = this.#disclosure(sub, target);
    if (direct) disclosure();
    return (event: RenderEvent) => {
      const mounted = activation(event);
      const baselines = this.#baselines;
      // Native form submission can be requested by script. Only a
      // forwarded submitter activation can replace shell confirmation.
      const activate = direct && (mounted !== undefined ||
        ["click", "cf-submit", "cf-send"].includes(event.eventType) ||
        (event.eventType === "submit" && !target.form));
      const time = this.#clock.now();
      if (
        activate && (
          !mounted?.() || globalThis.top !== globalThis.window ||
          !globalThis.navigator.userActivation.isActive
        )
      ) return;
      // A person who left the view needs no message about its button.
      const left = () =>
        this.#closing || !this.#subscriptions.has(sub.view.subId);
      void reply.promise.then(async (challenge) => {
        const replaced = () =>
          epoch !== this.#recoveryEpoch ||
          this.#subscriptions.get(sub.view.subId) !== sub;
        if (left()) return;
        if (replaced()) return this.#refuseChanged();
        if (!challenge) return;
        const values = Object.fromEntries(
          Object.entries(event.payload ?? {}).map(([k, v]) => [k, String(v)]),
        );
        const describe = (positions: Positions, owningRow: string): Review => ({
          plan_hash: target.planHash,
          template_hash: target.templateHash,
          action_node: String(target.node),
          instance,
          owning_row: owningRow,
          positions: {
            space: Number(positions.space),
            ...(positions.user === undefined
              ? {}
              : { user: Number(positions.user) }),
          },
          disclosed_bindings: target.disclosed,
          inputs: Object.keys(values),
          decision: {
            title: target.action,
            values,
            proposal: { pattern: target.pattern, instance, row: owningRow },
          },
          nonce: challenge,
        });
        if (activate) {
          if (!mounted?.()) return;
          // The session signs the complete invocation, including this render
          // slice. A direct gesture has no detached confirmation signature.
          const sign = () => {
            const shown = disclosure();
            const { positions } = sub;
            if (typeof shown === "string" || !positions) return;
            const review = describe(positions, target.owningRow ?? instance);
            return templateEvidence(
              shown,
              sub.view,
              positions,
              gesturePayload(review, values, time),
            );
          };
          const waits = () =>
            this.#pending.pending && disclosure() === "unconfirmed";
          this.#submit(
            event,
            { target, waits, sign },
            undefined,
            undefined,
            undefined,
            baselines,
          );
          return;
        }
        if (!confirm || (direct && !render)) return;
        // The server would refuse a text that it does not have.
        if (disclosure() === "superseded") return this.#refusePress(target);
        const confirmation = confirm(describe(positions, owningRow));
        // A draft refresh can still be delivering when the review opens.
        // Resolve against its published cut while keeping the original
        // challenge, disclosed bindings and positions in the proof.
        let prepared: PreparedReview | undefined;
        const prepare = () => {
          if (
            sub.positions && this.#subscriptions.get(sub.view.subId) === sub
          ) {
            this.#prepareReview(
              event,
              sub,
              sub.positions,
              (preview) => prepared = preview,
            );
          }
        };
        if (this.#options.core.canPrepare?.()) {
          this.#prepareWhenIdle = prepare;
          this.#prepareIfIdle();
        }
        let proof: SignedGesture;
        try {
          proof = await confirmation;
        } finally {
          if (this.#prepareWhenIdle === prepare) {
            this.#prepareWhenIdle = undefined;
          }
        }
        if (left()) return;
        if (replaced()) return this.#refuseChanged();
        const evidence = render
          ? templateEvidence(render, sub.view, positions, proof.payload)
          : encodeSignedGestureEvidence(proof);
        this.#submit(
          event,
          evidence,
          undefined,
          undefined,
          prepared,
          baselines,
        );
      }).catch(() => {
        if (left()) return;
        this.#options.renderer?.onRefused?.({
          kind: "Refused",
          event: undefined,
          reason: { class: "evidence" },
        });
      });
    };
  }

  /** Refuses a press, and shows the values that the next one can name. */
  #refusePress(target: ReviewTarget): void {
    this.#settleEdits();
    target.showCurrent();
    this.#refuseChanged();
  }

  /** Tells the person that the page changed after they made a gesture. */
  #refuseChanged(): void {
    this.#options.renderer?.onRefused?.({
      kind: "Refused",
      event: undefined,
      reason: changedReview,
    });
  }

  /** Only start a preview when all earlier gestures and paints have settled. */
  #prepareIfIdle() {
    if (
      !this.#prepareWhenIdle || this.#running || this.#queue.length ||
      this.#pending.pending || this.#dirty || this.#tickQueued
    ) return;
    const prepare = this.#prepareWhenIdle;
    this.#prepareWhenIdle = undefined;
    prepare();
  }

  /**
   * Resolve the invocation while the trusted dialog is open. A later core
   * turn can consume its ordinal even without advancing server positions.
   */
  #prepareReview(
    event: RenderEvent,
    sub: Subscription,
    positions: Positions,
    ready: (preview: PreparedReview) => void,
  ) {
    const { core, codec } = this.#options;
    this.#enqueue(() => {
      const turn = this.#turn;
      const time = this.#clock.now();
      let bytes: Bytes;
      try {
        bytes = codec.encodeGesture(event);
      } catch (error) {
        if (error instanceof RangeError) return;
        throw error;
      }
      return this.#enter(
        "submit",
        () => this.#preview(core.submit(bytes, time, "prepare")),
        (payload) => {
          const result = codec.decodeSubmit(payload);
          if (result.event && result.subId === sub.view.subId) {
            ready({ sub, positions, turn, time, bytes, event: result.event });
          }
        },
        "preview",
      );
    });
  }

  /** Bounds the serialized turn when a worker stops answering previews. */
  #preview(reply: CoreReply): CoreReply {
    if (!(reply instanceof Promise)) return reply;
    const deadline = Promise.withResolvers<Bytes>();
    const cancel = this.#scheduler.delay(
      () => deadline.reject(new Error("Browser core preview timed out")),
      previewTimeoutMs,
    );
    this.#cancelPreview = cancel;
    return Promise.race([reply, deadline.promise]).finally(() => {
      cancel();
      this.#cancelPreview = undefined;
    });
  }

  /** Enters the core once for a gesture and applies its result on return. */
  submit(event: RenderEvent, evidence?: Bytes): void {
    this.#submit(event, evidence);
  }

  /**
   * `proof` is the evidence of a reviewed gesture, or the press that signs it.
   * `baselines` is the page's count when the person made the gesture.
   */
  #submit(
    event: RenderEvent,
    proof?: Bytes | Press,
    submitted?: (result?: ReturnType<HostCoreCodec["decodeSubmit"]>) => void,
    signal?: AbortSignal,
    prepared?: PreparedReview,
    baselines = this.#baselines,
  ): void {
    if (this.#closing) return;
    const mounted = activation(event);
    const epoch = this.#recoveryEpoch;
    const edits = this.#renderer.pendingEdits;
    const press = proof instanceof Uint8Array ? undefined : proof;
    const order = ++this.#gestures;
    const earlier = this.#pressed;
    const answered = earlier?.id !== undefined && !this.#awaits(earlier);
    const madeAt = this.#clock.now();
    // A person can press twice before the answer to their first press, which
    // can change what both presses disclose, or remove the control.
    const repeated = () => {
      const first = this.#pressed;
      return first && press && !(first === earlier && answered) &&
          first.last === order - 1 &&
          first.event.instance === event.instance &&
          first.event.bindingIndex === event.bindingIndex &&
          deepEqual(first.event.payload, event.payload) &&
          deepEqual(first.target.disclosed, press.target.disclosed)
        ? first
        : undefined;
    };
    edits.start(event);
    // A press that waits in the line also shows nothing of what it does.
    const signs = this.#renderer.pendingSigns;
    signs.start(
      event,
      (callback, delayMs) => this.#scheduler.delay(callback, delayMs),
    );
    const submit = () => {
      const { core, codec } = this.#options;
      if (this.#closing || signal?.aborted) return edits.finish(event);
      let evidence = proof instanceof Uint8Array ? proof : undefined;
      let entered: EnteredPress | undefined;
      if (press) {
        evidence = press.sign();
        const first = repeated();
        const again = first?.id !== undefined && !this.#awaits(first);
        if (!evidence || (again && !mounted?.())) {
          edits.finish(event);
          if (again && first?.told) {
            first.last = order;
            return;
          }
          // A person who left the view needs no message about its button.
          if (!this.#subscriptions.size) return;
          return this.#refusePress(press.target);
        }
        entered = { event, target: press.target, last: order };
        this.#pressed = entered;
      }
      let bytes: Bytes;
      try {
        bytes = codec.encodeGesture(event, this.#baselines - baselines);
      } catch (error) {
        if (!(error instanceof RangeError)) throw error;
        submitted?.();
        this.#apply({
          changes: [{
            kind: "Refused",
            event: undefined,
            reason: { class: "invalid" },
          }],
        });
        edits.finish(event);
        return;
      }
      const now = this.#clock.now();
      const register = (subId: number, invocation: EventMessage) => {
        const sub = this.#subscriptions.get(subId);
        if (!sub) return;
        if (mounted && epoch === this.#recoveryEpoch && mounted()) {
          this.#activations.set(invocation.clientEventId, { subId, mounted });
        }
        if (entered) entered.id = invocation.clientEventId;
        this.#options.onInvocation?.(invocation.clientEventId, madeAt);
        this.#pending.add(
          subId,
          evidence ? { ...invocation, evidence } : invocation,
          undefined,
          sub.positions?.generation ?? 0n,
        );
        signs.sent(event, invocation.clientEventId);
        if (epoch === this.#recoveryEpoch && this.#connected) {
          this.#renderer.pendingDisplays.start(
            event,
            invocation.clientEventId,
          );
        }
      };
      // The same published cut, clock second and gesture yield the same
      // invocation. The host supplies the exact creation time on commit.
      const preview = prepared && evidence && this.#connected &&
          this.#turn === prepared.turn + 1 && epoch === this.#recoveryEpoch &&
          this.#subscriptions.get(prepared.sub.view.subId) === prepared.sub &&
          prepared.sub.positions === prepared.positions &&
          Math.floor(now / 1000) === Math.floor(prepared.time / 1000) &&
          compareBytes(bytes, prepared.bytes)
        ? {
          subId: prepared.sub.view.subId,
          event: { ...prepared.event, createdAtMs: now },
        }
        : undefined;
      let dispatched = false;
      // During a recovery the reply still contains what is not painted.
      const unpainted = this.#dirty;
      const displays = this.#renderer.pendingDisplays;
      const reply = this.#enter(
        "submit",
        () => core.submit(bytes, now, undefined, () => dispatched = true),
        (payload) => {
          const result = codec.decodeSubmit(payload);
          if (preview && dispatched) {
            if (
              !result.event || result.subId !== preview.subId ||
              !deepEqual(result.event, preview.event, compareBytes)
            ) {
              throw new Error("Reviewed invocation changed during commit");
            }
          } else if (result.event && this.#subscriptions.has(result.subId)) {
            register(result.subId, result.event);
          } else {
            displays.discard(event);
            if (result.event) {
              edits.finish(event);
              return submitted?.();
            }
          }
          submitted?.(result);
          if (result.event) {
            edits.sent(event, result.event.clientEventId);
            if (result.changes.length) {
              signs.finish(result.event.clientEventId);
            }
          }
          this.#apply(result, unpainted && edits.open ? undefined : event);
          edits.finish(event);
          if (!preview || !dispatched) this.#flushEvents();
        },
      );
      if (preview && dispatched) {
        // A confirmed review already identifies the exact invocation.
        register(preview.subId, preview.event);
        this.#flushEvents();
      } else if (
        dispatched && reply && this.#connected &&
        epoch === this.#recoveryEpoch && (!mounted || mounted())
      ) {
        // Show only the captured display until the worker creates an event.
        displays.start(event);
      }
      return reply;
    };
    const gesture: Gesture = {
      waits: press && (() =>
        epoch === this.#recoveryEpoch &&
        (this.#awaits(repeated()) || press.waits())),
      run: () => {
        if (this.#line.keep(gesture)) return;
        // The reply to a gesture also contains what the core has yet to
        // paint. Paint that first, so that it cannot pass for the gesture's
        // result. A press then also names a new row as the server does.
        const painted = edits.open || press ? this.#tick() : undefined;
        const entered = painted ? painted.then(submit) : submit();
        // The sign of a gesture that made no event ends here.
        if (entered) return entered.finally(() => signs.finish(event));
        signs.finish(event);
      },
    };
    this.#enqueue(gesture.run);
  }

  /** Whether the event of an earlier press still needs its answer. */
  #awaits(press?: EnteredPress): boolean {
    return press?.id !== undefined &&
      this.#pending.spaceFor(press.id) !== undefined;
  }

  /** Unmounts a view by releasing its subscription in the core and server. */
  unmount(subId: number): void {
    if (this.#closing) return;
    const sub = this.#subscriptions.get(subId);
    if (!sub) return;
    this.#subscriptions.delete(subId);
    for (const bound of this.#editors) {
      if (bound.place?.subId !== subId) continue;
      // The person may not open this view again, so its text is only shown.
      bound.editor.close("withheld");
      this.#retireEditor(bound);
    }
    this.#presence?.remove(subId);
    this.#cancelRequest(sub);
    for (const [id, a] of this.#activations) {
      if (a.subId === subId) this.#activations.delete(id);
    }
    this.#pending.retire(subId);
    this.#clearInactiveDisplays();
    this.#cancelEventRetry?.();
    this.#cancelEventRetry = undefined;
    this.#enqueue(() => {
      const { core, codec } = this.#options;
      this.#send({ kind: "unsubscribe", subId });
      this.#finishBaseline(sub);
      return this.#enter(
        "unsubscribe",
        () => core.unsubscribe({ kind: "subscription", subId }),
        (payload) => {
          this.#apply(codec.decodeChanges(payload));
          this.#dirty = true;
          return this.#resumeAfterBaseline(this.#recoveryEpoch);
        },
      );
    });
  }

  /** Releases the session, rendered DOM, listeners, and scheduled work. */
  close(): Promise<void> {
    if (this.#closing) return this.#closing;
    this.#handOverTexts();
    for (const { key } of this.#editors) {
      this.#options.unsavedTexts?.release(key);
    }
    this.#textSaved?.resolve();
    this.#textSaved = undefined;
    this.#journalUnsent();
    // Cleanup can dispose the renderer once a synchronous callback returns.
    this.#closing = Promise.resolve().then(() => this.#releaseSession());
    this.#cancelPreview?.();
    this.#cancelSettlement?.();
    this.#settlement?.reject(new Error("Row session closed"));
    this.#settlement = undefined;
    this.#cancelSources("Row session closed");
    this.#queue = [];
    this.#queuedDeliveryBytes = 0;
    return this.#closing;
  }

  /**
   * Applies an outcome that reached the journal on a connection this host no
   * longer reads. The journal has removed the event, so nothing asks for the
   * outcome again.
   */
  settle(outcome: EventOutcome): void {
    this.#recovered(outcome, undefined, true);
  }

  /**
   * Gives a journal the events that wait here for a connection or a baseline.
   * It outlives this host and sends them on the next connection.
   */
  #journalUnsent(): void {
    if (!this.#options.recoverEvents) return;
    for (const bytes of this.#pending.neverSent) {
      this.#options.transport.send(bytes);
    }
  }

  async #releaseSession(): Promise<void> {
    const { releaseCore, onError } = this.#options;
    try {
      this.#removeTransportListener();
      this.#cancelTurn?.();
      this.#cancelFrame?.();
      this.#cancelDeadline?.();
      this.#cancelEventRetry?.();
      for (const sub of this.#subscriptions.values()) this.#cancelRequest(sub);
      this.#subscriptions.clear();
      this.#usedSubIds.clear();
      this.#pending.clear();
      this.#heldPlanHashes = [];
      this.#deliveringOutcomes = [];
      this.#recoveringSubs.clear();
      this.#recoveryReplies.clear();
      this.#deferredFrames.clear();
      this.#deferredDeliveryBytes = 0;
      this.#reloadingSpaces.clear();
      this.#options.transport.close();
      this.#renderer.dispose();
      for (const { editor } of this.#editors) editor.drop();
      this.#editors.clear();

      if (this.#inFlight) {
        // An owned worker can terminate now. A caller-owned core needs its
        // current entry to settle before it can release the session.
        if (!releaseCore) {
          const unsubscribe = () => this.#unsubscribeSession();
          this.#inFlight.then(unsubscribe, unsubscribe).catch((error) => {
            onError?.(error);
          });
        }
        return;
      }
      await this.#unsubscribeSession();
    } finally {
      releaseCore?.();
    }
  }

  /** Helper for session cleanup, which bounds the wait for an async reply. */
  async #unsubscribeSession(): Promise<void> {
    const { core, sessionId, entryCounter } = this.#options;
    entryCounter.count("unsubscribe");
    const reply = core.unsubscribe({
      kind: "session",
      sessionId: this.#sessionId ?? sessionId,
    });
    if (!(reply instanceof Promise)) {
      readCoreReply(reply);
      return;
    }
    const timeout = Promise.withResolvers<void>();
    const cancel = this.#scheduler.delay(
      () => timeout.resolve(),
      this.#shutdownTimeoutMs,
    );
    try {
      await Promise.race([reply.then(readCoreReply), timeout.promise]);
    } finally {
      cancel();
    }
  }

  /** Shows the template's text until `#placeEditors` knows its address. */
  #bindEditor(element: DomElement, painted: PaintedTemplate, hole: number) {
    if (
      typeof HTMLElement === "undefined" || !(element instanceof HTMLElement)
    ) return;
    const bound = this.#addEditor(element, {
      painted,
      hole,
      key: crypto.randomUUID(),
    });
    this.#unplaced.push({ bound, painted });
    return () => this.#retireEditor(bound);
  }

  /** Registers an editor, which needs its place before it can open a stream. */
  #addEditor(
    element: HTMLElement,
    fields: Omit<BoundEditor, "editor" | "mount">,
  ): BoundEditor {
    const host: EditorHost = {
      core: this.#options.core,
      trackPaint: (paint) => this.#track(paint),
      send: (message) => {
        const relayed = this.#inView(bound) && this.#presence?.editor(message);
        // The server also ends the text stream of an editor that leaves.
        return relayed && message.action !== "leave" || this.#send(message);
      },
      submit: (edit, id) => this.#submitEdit(edit, bound, id),
      settled: (saved) => this.#textSettled(bound, saved),
      handsOver: () => this.#handsOver,
      unsaved: (notice) => this.#options.onUnsavedText?.(notice),
    };
    const bound: BoundEditor = {
      ...fields,
      editor: new CollaborativeEditor(element, host),
      mount: ++this.#editorMounts,
    };
    this.#editors.add(bound);
    return bound;
  }

  /** Ends an editor that left the page, once the server has its text. */
  #retireEditor(bound: BoundEditor): void {
    if (bound.retired) return;
    bound.retired = true;
    const { editor, place } = bound;
    const stop = () => this.#editors.delete(bound);
    if (!this.#closing && place && this.#subscriptions.has(place.subId)) {
      return editor.dispose(stop);
    }
    stop();
    editor.dispose();
  }

  /**
   * Keeps what the server has not confirmed for a later page of the tab.
   * Returns whether nothing is missing there.
   */
  #keep(bound: BoundEditor): boolean {
    const { unsavedTexts } = this.#options;
    const { editor, place, hole, key, generation } = bound;
    const typed = place && editor.unsaved();
    if (!typed) return true;
    if (!unsavedTexts || generation === undefined) return false;
    const { subId: _, ...where } = place;
    const now = this.#clock.now();
    const typedAtMs = bound.typedAtMs ??
      (typed.sent && bound.sentAtMs || now);
    const kept = unsavedTexts.keep(key, {
      typed,
      place: where,
      hole,
      generation,
      typedAtMs,
    });
    bound.kept ||= kept;
    return kept;
  }

  /**
   * Keeps typed text for a later page of the tab, and still sends it. Returns
   * whether the tab has all of it. With `leaving`, that page comes now, and
   * until the next call no editor asks the person to stay for a text that the
   * tab has.
   */
  keepTexts(leaving = false): boolean {
    let all = true;
    for (const bound of this.#editors) all = this.#keep(bound) && all;
    this.#handsOver = leaving && all;
    return all;
  }

  /**
   * Leaves typed text to a later page of the tab. It then has one sender: not
   * this host any more, and not the journal, whose events name editors of this
   * page. Reports a text that the tab has no room for.
   */
  #handOverTexts(): void {
    for (const bound of this.#editors) {
      if (!this.#keep(bound)) {
        // The report has all of the text. The next page must not send the
        // part that the tab kept earlier.
        if (bound.kept) this.#options.unsavedTexts?.keep(bound.key);
        bound.editor.close("unavailable");
        this.#retireEditor(bound);
        continue;
      }
      const id = bound.editor.unsaved()?.sent?.id;
      if (!id) continue;
      this.#pending.drop(id);
      this.#options.dropEvent?.(id);
    }
  }

  /**
   * Runs when nothing typed into an editor waits any more: the server has
   * confirmed it, or without `saved` the editor has reported it.
   */
  #textSettled(bound: BoundEditor, saved: boolean): void {
    // A closing host drops its editors. What it has kept has to stay.
    if (this.#closing) return;
    if (bound.kept) this.#options.unsavedTexts?.keep(bound.key);
    bound.kept = false;
    // What the person types next belongs to the history that is shown now.
    const sub = bound.place && this.#subscriptions.get(bound.place.subId);
    bound.generation = sub?.positions?.generation ?? bound.generation;
    if (saved && this.#textWaits()) return;
    if (saved) this.#textSaved?.resolve();
    else this.#textSaved?.reject(new Error("Typed text was not saved"));
    this.#textSaved = undefined;
  }

  #textWaits(): boolean {
    for (const { editor } of this.#editors) if (editor.waits) return true;
    return false;
  }

  /**
   * Resolves once the server has confirmed what a person typed into editors.
   * Rejects as soon as an editor reports text that was not saved. Returns
   * nothing when no text waits.
   */
  textSaved(): Promise<void> | undefined {
    if (this.#closing || !this.#textWaits()) return;
    this.#textSaved ??= Promise.withResolvers<void>();
    return this.#textSaved.promise;
  }

  /**
   * Ends the editors of a page that nobody sees any more. Resolves once each
   * text is confirmed or reported, and returns nothing when no text waits. The
   * host stays open for what was typed until `close`.
   */
  leave(): Promise<void> | undefined {
    this.keepTexts();
    for (const bound of this.#editors) this.#retireEditor(bound);
    return this.#textWaits() ? this.#textEnds() : undefined;
  }

  async #textEnds(): Promise<void> {
    for (let saved; (saved = this.textSaved());) await saved.catch(() => {});
  }

  /**
   * Follows a baseline: it can begin another history of the space, and it
   * shows that the space takes what earlier pages of this tab have kept.
   */
  #resumeTexts({ view, positions }: Subscription): void {
    for (const bound of this.#editors) {
      // Text that still waits belongs to the history in which it was typed.
      if (bound.place?.subId === view.subId && !bound.editor.waits) {
        bound.generation = positions?.generation;
      }
    }
    const { unsavedTexts, transport, document } = this.#options;
    if (
      !unsavedTexts || !positions || view.branch !== undefined ||
      typeof HTMLElement === "undefined" ||
      !transport.welcome?.offers?.includes(editorOccurrence)
    ) return;
    const { generation } = positions;
    for (const [key, kept] of unsavedTexts.take(view.space)) {
      const element = document.createElement("div");
      if (!(element instanceof HTMLElement)) return;
      const place = { ...kept.place, subId: view.subId };
      const bound = this.#addEditor(element, {
        hole: kept.hole,
        key,
        place,
        generation,
        typedAtMs: kept.typedAtMs,
        kept: true,
        retired: true,
      });
      const end = () => this.#editors.delete(bound);
      if (
        kept.generation !== generation ||
        this.#clock.now() - kept.typedAtMs > sendableMs
      ) bound.editor.lose(kept.typed, end);
      else bound.editor.finish(kept.typed, editorAddress(bound, place), end);
    }
  }

  /**
   * Whether an editor belongs to the view that its page subscribes to. The
   * core lists the caret rooms of this view alone.
   */
  #inView({ place }: BoundEditor): boolean {
    const view = place && this.#subscriptions.get(place.subId)?.view;
    return !!view && view.view === place.view &&
      view.instance === place.instance;
  }

  /** Keeps the view unsettled until an editor's work is done. */
  #track(work: Promise<void>) {
    this.#editorPaints++;
    work.then(() => {
      this.#editorPaints--;
      this.#checkSettlement();
    }, (error) => this.#fail(error));
  }

  /**
   * Asks the core where the editors of the last batch belong. The core
   * answers before it reads another delivery, which could retire them.
   * The page can show the changes that came with its first message before the
   * core has that message. These editors wait for the batch after it.
   */
  #placeEditors(): void {
    const editors = this.#unplaced;
    if (!editors.length || !this.#applied) return;
    this.#unplaced = [];
    const { core, codec } = this.#options;
    const request = codec.encodeLocate(editors.map((e) => e.painted.instance));
    const receive = (reply: Bytes) => {
      const places = codec.decodeLocate(readCoreReply(reply));
      for (const [i, { bound, painted: { key } }] of editors.entries()) {
        const place = places[i];
        if (
          !place?.instance || place.planHash !== key.planHash ||
          place.template !== key.templateId
        ) {
          bound.editor.close("changed");
          continue;
        }
        bound.place = place;
        // A new connection subscribes first, and then opens every stream.
        if (this.#connected && !this.#restoringConnection) {
          this.#connectEditor(bound, place);
        }
      }
    };
    const reply = core.submit(request, 0, "mapping");
    if (reply instanceof Promise) this.#track(reply.then(receive));
    else receive(reply);
  }

  #connectEditor(bound: BoundEditor, place: PaintedPlace): void {
    const { editor, painted } = bound;
    const { view, positions } = this.#subscriptions.get(place.subId) ?? {};
    if (!view) return editor.close("changed");
    bound.generation = positions?.generation ?? bound.generation;
    if (view.branch !== undefined || place.path.length > maxPath) {
      return editor.close("unsupported");
    }
    const address = editorAddress(bound, place);
    const { offers } = this.#options.transport.welcome ?? {};
    if (offers?.includes(editorOccurrence)) return editor.connect(address);
    // This server finds an editor by its view and hole in the page's own plan.
    if (painted?.top) editor.connect({ ...address, at: undefined });
    else editor.close("unsupported");
  }

  #receiveEditors(
    message: EditorDelivery | EditorDeliveries,
    bytes: number,
  ): void {
    const { now, later } = sortUpdates(message);
    // A pending IME composition must never postpone a revocation.
    for (const [editor, update] of updatesByEditor(this.#editors, now)) {
      if (update.kind === "editorClosed") editor.close(update.reason);
      else if (update.kind === "presence") editor.presence(update);
    }
    if (!later.size || !this.#checkDeliveryCapacity(bytes)) return;
    this.#enqueue(
      async () => {
        for (const [editor, update] of updatesByEditor(this.#editors, later)) {
          if (update.kind === "editorClosed") editor.close(update.reason);
          else if (update.kind !== "presence") await editor.receive(update);
        }
      },
      true,
      bytes,
    );
  }

  /** Opens the streams again, but not those the core has yet to place. */
  #connectEditors(): void {
    for (const bound of this.#editors) {
      if (bound.place) this.#connectEditor(bound, bound.place);
    }
  }

  #submitEdit(edit: TextEdit, bound: BoundEditor, id: string): void {
    const { subId, space, instance, planHash } = bound.place!;
    const createdAtMs = bound.sentAtMs = bound.typedAtMs ?? this.#clock.now();
    const event: EventMessage = {
      kind: "event",
      clientEventId: id,
      instance,
      space,
      planHash,
      handler: textHandler,
      createdAtMs,
      arguments: encodeTextEdit(edit),
      dependencies: [],
      sessionValues: new Uint8Array(),
    };
    this.#pending.add(
      subId,
      event,
      undefined,
      this.#subscriptions.get(subId)?.positions?.generation ?? 0n,
    );
    this.#options.onTextEdit?.(event);
    this.#options.onInvocation?.(event.clientEventId, event.createdAtMs);
    this.#flushEvents();
  }

  #connectionChanged(connected: boolean, reason?: "positionReset"): void {
    if (this.#closing || connected === this.#connected) return;
    this.#connected = connected;
    const { transport, core } = this.#options;
    this.#presence?.disconnect();
    this.#presence = undefined;
    const welcome = transport.welcome;
    if (connected && welcome?.limits.presence) {
      this.#presence = new PresenceBridge(
        welcome,
        (bytes) => transport.send(bytes),
        (bytes) => {
          this.#enqueue(() =>
            this.#enter("deliver", () => core.deliver(bytes), () => {
              this.#dirty = true;
              this.#requestPaint();
            })
          );
        },
        (sub, peers) => {
          for (const bound of this.#editors) {
            if (bound.place?.subId === sub && this.#inView(bound)) {
              bound.editor.carets(peers);
            }
          }
        },
      );
    }
    this.#restoringConnection = connected;
    this.#lastSeq = 0n;
    this.#activations.clear();
    this.#renderer.pendingDisplays.clear();
    this.#recoveryEpoch++;
    const interruptedDrain = !connected && this.#drainingDeferredFrame;
    const recovering = this.#recoveringSubs.size > 0 || interruptedDrain;
    this.#recoveringSubs.clear();
    this.#recoveryReplies.clear();
    this.#discardQueuedDeliveries(interruptedDrain);
    for (const sub of this.#subscriptions.values()) {
      if (recovering) {
        this.#recoveringSubs.set(sub.view.subId, sub.view.space);
      }
      this.#cancelRequest(sub, true);
    }
    this.#awaitingRecoveryAnchor = this.#recoveringSubs.size > 0;
    if (!connected) {
      for (const { editor } of this.#editors) editor.disconnect();
      this.#cancelSources("Row session disconnected", true);
      this.#pending.disconnect([
        this.#deliveringOutcomes,
        ...Array.from(this.#deferredFrames, ({ message }) => message.outcomes),
      ]);
      // A press that waits gets no answer on this connection.
      this.#enqueue(() => {});
      return;
    }
    // The initial subscription belongs to the journal's boot sequence.
    if (this.#recoveryEpoch > 1) {
      // A sequence gap or a position reset keeps the socket session. Only
      // a new socket retires the session ID before any catch-up can arrive.
      if (reason !== "positionReset") {
        this.#enqueue(() => {
          // An in-flight First can establish the session after disconnect.
          if (!this.#subscriptions.size && !this.#sessionId) return;
          const control = new FrameWriter();
          control.messageKind(0x47);
          return this.#enter(
            "deliver",
            () => core.deliver(control.finish()),
            (payload) => {
              for (const sub of this.#subscriptions.values()) {
                // The last session may have ended before it corrected a view.
                sub.sessionValues &&= new Uint8Array();
              }
              if (!payload.length) return;
              const read = new FrameReader(payload, "payload");
              read.list(() => {
                const sub = this.#subscriptions.get(read.u32());
                const values = read.blob().slice();
                if (sub) sub.sessionValues = values;
              });
              read.end();
            },
          );
        });
      }
      this.#recoverJournal();
    }
    this.#enqueue(() => {
      for (const sub of this.#subscriptions.values()) {
        this.#request(sub, "subscribe");
      }
      this.#connectEditors();
      this.#recoverPending();
      this.#restoringConnection = false;
      return this.#resumeAfterBaseline(this.#recoveryEpoch);
    }, true);
  }

  #recoverPending() {
    this.#queries.clear();
    for (const [id, pending] of this.#sourceRequests) {
      if (pending.kind !== "save" || !pending.install) continue;
      const { space, clientEventId } = pending.install;
      const query = saveOutcomeQuery(this.#requestId(), space, clientEventId);
      this.#lookup(query, id);
    }
    const epoch = this.#recoveryEpoch;
    const { recoverEvents } = this.#options;
    const { events, failures } = this.#pending.uncertain(!!recoverEvents);
    for (const [id, problem] of failures) {
      this.#recovered(recoveryRejection(id, problem), problem);
    }
    for (const event of events) {
      void this.#queryOutcome(event, epoch).catch((error) => {
        if (epoch === this.#recoveryEpoch) this.#fail(error);
      });
    }
    this.#pending.resend();
  }

  /** Fences journal retries immediately, even while a worker call delays resubscription. */
  #recoverJournal() {
    const epoch = this.#recoveryEpoch;
    void this.#options.recoverEvents?.((outcome, problem) => {
      this.#recovered(outcome, problem, true);
    }).catch((error) => {
      if (epoch === this.#recoveryEpoch) this.#fail(error);
    });
  }

  /** Delivers a recovered receipt through the same reconciliation as a live frame. */
  #recovered(
    outcome: EventOutcome,
    problem?: RecoveryProblem,
    journaled = false,
  ) {
    const id = outcome.clientEventId;
    if (this.#closing || !this.#pending.spaceFor(id)) return;
    const error = problem && new Error(problem + " for event " + id);
    if (error) {
      this.#settlement?.reject(error);
      this.#settlement = undefined;
    }
    const frame: FrameMessage = {
      kind: "frame",
      seq: this.#lastSeq || 1n,
      plans: new Uint8Array(),
      identifiers: new Uint8Array(),
      labels: new Uint8Array(),
      deltas: [],
      outcomes: [outcome],
    };
    const bytes = encodeMessage(frame);
    this.#receiveView(frame, bytes, bytes.byteLength, journaled);
    // The core may be awaiting a baseline. Release the host queue before
    // reporting a failure to a handler that can throw.
    if (error && this.#pending.spaceFor(id)) {
      this.#pending.settle(frame.outcomes, this.#clock.now());
      this.#clearInactiveDisplays();
      this.#flushEvents();
    }
    if (error && !journaled) this.#options.onError?.(error);
  }

  async #queryOutcome(event: EventMessage, epoch: number) {
    const requestId = this.#requestId();
    const query = await outcomeQuery(requestId, event);
    if (this.#closing || epoch !== this.#recoveryEpoch) return;
    this.#lookup(query, event);
  }

  /** CALL-18 retries a lookup independently of the invocation it protects. */
  #lookup(query: OutcomeQuery, origin: EventMessage | number) {
    this.#queries.set(query.requestId, { query, origin });
    const bytes = encodeOutcomeQuery(query);
    if (typeof origin === "number") {
      this.#sendSource(origin, bytes);
    } else if (!this.#options.transport.send(bytes)) {
      this.#queries.delete(query.requestId);
    }
  }

  #receive(bytes: Bytes): void {
    if (this.#closing || !this.#connected) return;
    if (bytes[5] === 38) {
      this.#presence?.receive(bytes);
      return;
    }
    let message:
      | KnownServerMessage
      | Settled
      | Extract<SpaceReply, { kind: "nonce" }>;
    try {
      // Keep a live baseline intact for the review projection. Its request
      // number identifies the held window and cannot settle a new request.
      const decoded = baselineMode.get(bytes) === "live"
        ? decodeMessage(bytes)
        : decodeRowDelivery(bytes);
      if (decoded.kind === "unknown") return;
      if (!("seq" in decoded)) throw new TypeError("Expected a server message");
      message = decoded;
      if (bytes[5] === 43 && decoded.kind === "frame") {
        bytes = encodeMessage(decoded);
      }
    } catch (error) {
      this.#fail(error);
      return;
    }
    if (message.seq <= this.#lastSeq) return;
    const deliveryBytes = bytes.buffer.byteLength;
    if (
      !this.#awaitingRecoveryAnchor && message.seq !== this.#lastSeq + 1n
    ) {
      this.#recover(message, deliveryBytes);
      return;
    }
    this.#lastSeq = message.seq;
    if (
      message.kind === "settled" ||
      (message.kind === "refusal" && message.subId === 0)
    ) {
      const attempt = this.#queries.get(message.requestId);
      if (attempt) {
        const { origin, query } = attempt;
        const delay = message.kind === "settled"
          ? message.state.kind === "admitted" ? 100 : undefined
          : message.reason === "busy"
          ? message.retryAfterMs
          : undefined;
        if (delay !== undefined) {
          attempt.cancel = this.#retryAt(this.#clock.now() + delay, () => {
            this.#queries.delete(query.requestId);
            if (
              typeof origin === "number"
                ? this.#sourceRequests.has(origin)
                : this.#pending.spaceFor(origin.clientEventId)
            ) {
              this.#lookup(
                { ...query, requestId: this.#requestId() },
                origin,
              );
            }
          });
          return;
        }
        this.#queries.delete(message.requestId);
        if (typeof origin === "number") {
          this.#recoverSave(origin, message);
          return;
        }
        const id = origin.clientEventId;
        if (!this.#pending.spaceFor(id)) return;
        if (message.kind === "refusal") {
          const problem =
            message.reason === "refused" && message.code === "not-found"
              ? "not-found"
              : "unknowable";
          this.#recovered(recoveryRejection(id, problem), problem);
          return;
        }
        const { state } = message;
        if (state.kind === "not-recorded") {
          const reason = this.#pending.miss(origin, state);
          if (reason === "not-applied") {
            this.#pending.hold(id, false);
            this.#flushEvents();
          } else {
            this.#recovered(recoveryRejection(id, reason), reason);
          }
        } else if (state.kind === "found") {
          if (state.outcome.clientEventId !== query.clientEventId) {
            this.#fail(new Error("Mismatched receipt"));
            return;
          }
          this.#recovered({ ...state.outcome, clientEventId: id });
        }
        return;
      } else if (message.kind === "settled") return;
    }
    if (
      message.kind === "nonce" ||
      (message.kind === "refusal" && message.subId === 0 &&
        this.#reviews.has(message.requestId))
    ) {
      this.#reviews.get(message.requestId)?.(
        message.kind === "nonce" ? message : undefined,
      );
      this.#reviews.delete(message.requestId);
      if (message.kind === "refusal") {
        this.#options.renderer?.onRefused?.({
          kind: "Refused",
          event: undefined,
          reason: { class: "evidence" },
        });
      }
      return;
    }
    if (
      message.kind === "refusal" && message.subId === 0 &&
      message.reason === "busy" && this.#sourceRequests.has(message.requestId)
    ) {
      this.#delaySource(message.requestId, message.retryAfterMs);
      return;
    }
    if (message.kind === "saved" || message.kind === "bundle") {
      this.#sourceReply(message);
      return;
    }
    if (
      message.kind === "snapshot" || message.kind === "edit" ||
      message.kind === "presence" || message.kind === "editorClosed" ||
      message.kind === "editors"
    ) {
      this.#receiveEditors(message, deliveryBytes);
      return;
    }
    // A signing lookup can advance the socket while the core is painting.
    // Pin the wire sequence before queueing or partitioning this projection.
    const transport = this.#options.transport;
    if (transport.welcome?.interaction && transport.deliverySequence) {
      const seq = transport.deliverySequence(message.seq);
      if (message.kind === "first") {
        this.#renderSequences.set(message.rows, seq);
      }
      if (message.kind === "frame") {
        for (const change of message.deltas) {
          this.#renderSequences.set(change.delta, seq);
        }
      }
    }
    this.#receiveView(message, bytes, deliveryBytes);
  }

  /** Orders view deliveries behind any baseline required for recovery. */
  #receiveView(
    message: ViewMessage,
    bytes: Bytes,
    deliveryBytes: number,
    journaled = false,
  ): void {
    const live = message.kind === "first" && baselineMode.get(bytes) === "live";
    const response =
      !live && (message.kind === "first" || message.kind === "refusal")
        ? message
        : undefined;
    if (response) {
      if (
        !this.#matchesRequest(response) ||
        this.#recoveryReplies.has(response.subId)
      ) return;
      if (
        this.#recoveringSubs.has(response.subId) &&
        (response.kind === "first" || response.reason === "refused")
      ) {
        this.#recoveryReplies.add(response.subId);
        // Later frames may carry deltas for a view whose baseline is queued.
        if (
          response.kind === "first" ||
          this.#recoveringSubs.size === this.#recoveryReplies.size
        ) this.#awaitingRecoveryAnchor = false;
      }
    }
    if (!response && this.#awaitingRecoveryAnchor && message.kind !== "frame") {
      return;
    }
    if (!this.#checkDeliveryCapacity(deliveryBytes)) return;
    if (message.kind === "frame") {
      for (const end of message.refusals ?? []) {
        const sub = this.#subscriptions.get(end.subId);
        if (!sub || sub.request && sub.request.requestId !== end.requestId) {
          continue;
        }
        this.#journalUnsent();
        this.unmount(end.subId);
        this.#options.onSubscriptionRefused?.(end.subId, "subscribe");
      }
      for (const delta of message.deltas) {
        if (this.#catchUp(delta) && this.#recoveringSubs.has(delta.subId)) {
          this.#recoveryReplies.add(delta.subId);
          this.#awaitingRecoveryAnchor = false;
        }
      }
    }
    if (message.kind === "frame" && this.#awaitingRecoveryAnchor) {
      this.#deferFrame({ ...message, deltas: [] }, deliveryBytes, journaled);
      return;
    }
    const epoch = this.#recoveryEpoch;
    // Partitioning can make a multi-subscription frame look eligible.
    // Only the complete frame on the negotiated connection can opt in.
    const mountReuse = message.kind === "frame" && bytes[5] === 5 &&
      message.deltas.length === 1 &&
      this.#options.transport.welcome?.offers?.includes("mount-reuse") === true;
    const isolated = message.kind === "frame" &&
      this.#options.core.deliverAndTick !== undefined &&
      !this.#running && !this.#queue.length && !this.#recoveringSubs.size &&
      !this.#cancelFrame && !this.#tickQueued && !this.#dirty &&
      !message.deltas.some((delta) => delta.requestId !== undefined);
    this.#enqueue(
      () => {
        if (response && !this.#matchesRequest(response)) return;
        if (
          live && (!this.#subscriptions.has(message.subId) ||
            this.#recoveringSubs.has(message.subId))
        ) return;
        if (
          message.kind === "stream" && this.#recoveringSubs.has(message.subId)
        ) {
          return;
        }
        let delivery = message;
        if (message.kind === "frame") {
          const { ready, deferred } = this.#partitionFrame(message);
          delivery = ready;
          if (deferred) {
            this.#deferFrame(deferred, deliveryBytes, journaled, mountReuse);
          }
        }
        return this.#deliver(
          delivery,
          epoch,
          () => {
            if (
              response ||
              delivery.kind === "frame" &&
                delivery.deltas.some((delta) => delta.requestId !== undefined)
            ) return this.#resumeAfterBaseline(epoch);
            this.#flushEvents();
            this.#requestPaint();
          },
          delivery === message ? bytes : undefined,
          isolated && !this.#queue.length && !this.#dirty ? "paint" : "live",
          mountReuse,
        );
      },
      true,
      deliveryBytes,
      // A receipt already retired by the journal must survive another disconnect.
      message.kind === "frame" && (journaled || this.#recoveringSubs.size)
        ? { message, journaled }
        : undefined,
      isolated,
    );
  }

  /** Helper for receiving deliveries, which correlates a subscription reply. */
  #matchesRequest(reply: SubscriptionReply): boolean {
    const sub = this.#subscriptions.get(reply.subId);
    const request = sub?.request;
    return request?.requestId === reply.requestId &&
        (reply.kind !== "first" || request.kind === "subscribe") ||
      this.#endsView(sub, reply);
  }

  /** Whether `reply` ends an open view that the client may subscribe to again. */
  #endsView(sub: Subscription | undefined, reply: SubscriptionReply): boolean {
    return reply.kind === "refusal" && reply.reason === "busy" &&
      sub?.opened === reply.requestId;
  }

  /** Matches a subscribe reply that continues a held image (SERVER-18). */
  #catchUp(delta: SubscriptionDelta): boolean {
    const request = this.#subscriptions.get(delta.subId)?.request;
    return request?.kind === "subscribe" && request.positions !== undefined &&
      request.requestId === delta.requestId;
  }

  /** Partitions a frame by space so a write and its outcome stay together. */
  #partitionFrame(
    message: FrameMessage,
    outcomeSpaces?: ReadonlyMap<string, string>,
  ): {
    ready: FrameMessage;
    deferred?: FrameMessage;
  } {
    const recoveringSpaces = new Set(this.#recoveringSubs.values());
    const deltas: SubscriptionDelta[] = [];
    const deferredDeltas: SubscriptionDelta[] = [];
    for (const delta of message.deltas) {
      const sub = this.#subscriptions.get(delta.subId);
      // A replacement baseline covers deltas for its view up to that point.
      if (!sub) continue;
      if (this.#catchUp(delta)) {
        deltas.push(delta);
        continue;
      }
      if (this.#recoveringSubs.has(delta.subId)) continue;
      if (
        delta.requestId !== undefined &&
        (sub.request?.kind !== "window" ||
          delta.requestId !== sub.request.requestId)
      ) continue;
      const target = recoveringSpaces.has(sub.view.space)
        ? deferredDeltas
        : deltas;
      target.push(delta);
    }
    const outcomes: EventOutcome[] = [];
    const deferredOutcomes: EventOutcome[] = [];
    for (const outcome of message.outcomes) {
      const space = outcomeSpaces?.get(outcome.clientEventId) ??
        this.#pending.spaceFor(outcome.clientEventId);
      const target = space !== undefined && recoveringSpaces.has(space)
        ? deferredOutcomes
        : outcomes;
      target.push(outcome);
    }
    const ready = deltas.length === message.deltas.length &&
        outcomes.length === message.outcomes.length
      ? message
      : { ...message, deltas, outcomes };
    const deferred = deferredDeltas.length || deferredOutcomes.length
      ? { ...message, deltas: deferredDeltas, outcomes: deferredOutcomes }
      : undefined;
    return { ready, deferred };
  }

  /** Retains a frame fragment and the space of each known reply. */
  #deferFrame(
    message: FrameMessage,
    deliveryBytes: number,
    journaled = false,
    mountReuse = false,
  ): void {
    const outcomeSpaces = new Map<string, string>();
    const outcomes = message.outcomes.filter(({ clientEventId }) => {
      const space = this.#pending.spaceFor(clientEventId);
      if (space === undefined) return false;
      outcomeSpaces.set(clientEventId, space);
      return true;
    });
    if (!message.deltas.length && !outcomes.length) return;
    this.#deferredFrames.add({
      mountReuse,
      message: { ...message, outcomes },
      journaled,
      deliveryBytes,
      outcomeSpaces,
    });
    this.#deferredDeliveryBytes += deliveryBytes;
  }

  /** Delivers a frame or baseline and applies its host state on success. */
  #deliver(
    delivery: ViewMessage,
    epoch: number,
    done?: () => void | Promise<void>,
    input = encodeMessage(delivery),
    action: "live" | "paint" | "replay" = "live",
    mountReuse = false,
  ): void | Promise<void> {
    const { core, codec } = this.#options;
    if (delivery.kind === "frame") this.#deliveringOutcomes = delivery.outcomes;
    const ordinal = this.#applied + 1n;
    const mode =
      mountReuse && delivery.kind === "frame" && delivery.deltas.length === 1 &&
        epoch === this.#recoveryEpoch &&
        this.#subscriptions.get(delivery.deltas[0]!.subId)?.policyEpoch ===
          epoch
        ? "mountReuse"
        : action === "replay"
        ? "replay"
        : delivery.kind === "refusal" &&
            this.#subscriptions.get(delivery.subId)?.request?.kind === "window"
        ? "windowRefusal"
        : delivery.kind === "first" && this.#recoveringSubs.has(delivery.subId)
        ? "replacement"
        : "live";
    // Receipts can survive a replacement baseline. Their discarded deltas
    // may refer to child windows that no longer exist in this core.
    if (
      delivery.kind === "frame" && !delivery.deltas.length &&
      delivery.identifiers.length
    ) {
      input = encodeMessage({ ...delivery, identifiers: new Uint8Array() });
    }
    const fragment = codec.encodeDelivery(input, ordinal, mode);
    if (ordinal === 1n && delivery.kind === "first" && delivery.changes) {
      this.#apply(codec.decodeChanges(delivery.changes));
    }
    const accept = (payload: Bytes) => {
      this.#heldPlanHashes = [
        ...codec.decodeDelivery(
          payload,
          ordinal,
          (id) => this.#cancel(id),
        ),
      ];
      this.#applied = ordinal;
      this.#applyDelivery(delivery, epoch, baselineMode.get(input) === "live");
    };
    if (action === "paint" && core.deliverAndTick) {
      const now = this.#clock.now();
      this.#options.entryCounter.count("deliver");
      this.#options.entryCounter.count("tick");
      return core.deliverAndTick(fragment, now).then(([reply, tick]) => {
        if (this.#closing) return;
        accept(readCoreReply(reply));
        this.#applyTick(readCoreReply(tick));
        return done?.();
      });
    }
    return this.#enter("deliver", () => core.deliver(fragment), (payload) => {
      accept(payload);
      this.#dirty = true;
      return done?.();
    });
  }

  /** Releases a space's deferred frames before scheduling paint or replay. */
  #resumeAfterBaseline(epoch: number): void | Promise<void> {
    if (this.#closing || epoch !== this.#recoveryEpoch) return;
    for (const frame of this.#deferredFrames) {
      const { ready, deferred } = this.#partitionFrame(
        frame.message,
        frame.outcomeSpaces,
      );
      if (deferred) frame.message = deferred;
      else this.#removeDeferredFrame(frame);
      if (!ready.deltas.length && !ready.outcomes.length) continue;
      this.#drainingDeferredFrame = true;
      const delivery = this.#deliver(
        ready,
        epoch,
        undefined,
        undefined,
        "replay",
        frame.mountReuse,
      );
      if (delivery instanceof Promise) {
        return delivery.then(() => {
          this.#drainingDeferredFrame = false;
          return this.#resumeAfterBaseline(epoch);
        });
      }
      this.#drainingDeferredFrame = false;
      if (this.#closing || epoch !== this.#recoveryEpoch) return;
    }
    this.#flushEvents();
    this.#requestPaint();
  }

  /** Releases the backlog budget for a deferred frame. */
  #removeDeferredFrame(frame: DeferredFrame): void {
    this.#deferredFrames.delete(frame);
    this.#deferredDeliveryBytes -= frame.deliveryBytes;
  }

  /** Discards older deltas covered by a live baseline during sibling recovery. */
  #discardDeferredDeltas(subId: number): void {
    for (const frame of this.#deferredFrames) {
      const { message } = frame;
      const deltas = message.deltas.filter((delta) => delta.subId !== subId);
      if (deltas.length === message.deltas.length) continue;
      // Any surviving fragment still retains the original delivery buffer.
      if (deltas.length || message.outcomes.length) {
        frame.message = { ...message, deltas };
      } else {
        this.#removeDeferredFrame(frame);
      }
    }
  }

  /** Closes the session if queued and deferred frames exceed the backlog limit. */
  #checkDeliveryCapacity(deliveryBytes: number): boolean {
    if (
      this.#queue.length + this.#deferredFrames.size < maxQueuedDeliveries &&
      this.#queuedDeliveryBytes + this.#deferredDeliveryBytes + deliveryBytes <=
        this.#maxQueuedDeliveryBytes
    ) return true;
    this.#fail(new Error("Row client delivery backlog exceeded"));
    return false;
  }

  #recover(
    gap: KnownServerMessage | Settled | Extract<SpaceReply, { kind: "nonce" }>,
    deliveryBytes: number,
  ): void {
    this.#cancelSources("Row session sequence gap", true);
    if (this.#subscriptions.size === 0) {
      this.#fail(
        new Error("Cannot recover row sequence without a subscription"),
      );
      return;
    }
    this.#activations.clear();
    this.#renderer.pendingDisplays.clear();
    this.#recoveryEpoch++;
    this.#lastSeq = gap.seq;
    this.#awaitingRecoveryAnchor = true;
    this.#restoringConnection = true;
    this.#recoveringSubs.clear();
    this.#recoveryReplies.clear();
    this.#discardQueuedDeliveries();
    if (gap.kind === "frame" && gap.outcomes.length) {
      if (!this.#checkDeliveryCapacity(deliveryBytes)) return;
      this.#deferFrame({ ...gap, deltas: [] }, deliveryBytes);
    }
    for (const sub of this.#subscriptions.values()) {
      this.#recoveringSubs.set(sub.view.subId, sub.view.space);
      this.#cancelRequest(sub, true);
    }
    this.#enqueue(() => {
      for (const sub of this.#subscriptions.values()) {
        this.#request(sub, "subscribe");
      }
      this.#connectEditors();
      this.#recoverPending();
      this.#restoringConnection = false;
      this.#flushEvents();
    }, true);
    this.#recoverJournal();
  }

  /** Discards deliveries from the old epoch and carries replies into recovery. */
  #discardQueuedDeliveries(interruptedDrain = false): void {
    // Replay replaces live commits with their writes. Journal receipts
    // survive until the host applies them after the replacement baseline.
    const outcomesOnly = (
      { message, journaled }: RecoveryFrame,
    ): FrameMessage => ({
      ...message,
      deltas: [],
      outcomes: interruptedDrain && !journaled
        ? message.outcomes.filter(({ kind }) => kind !== "committed")
        : message.outcomes,
    });
    for (const frame of this.#deferredFrames) {
      const message = outcomesOnly(frame);
      if (message.outcomes.length) frame.message = message;
      else this.#removeDeferredFrame(frame);
    }
    this.#queue = this.#queue.filter((job) => {
      if (job.recoveryFrame) {
        this.#deferFrame(
          outcomesOnly(job.recoveryFrame),
          job.deliveryBytes,
          job.recoveryFrame.journaled,
        );
      }
      return !job.connectionScoped;
    });
    this.#queuedDeliveryBytes = 0;
    this.#cancelEventRetry?.();
    this.#cancelEventRetry = undefined;
  }

  #applyDelivery(message: ViewMessage, epoch: number, live: boolean): void {
    const transport = this.#options.transport;
    const render = (projection: Bytes, previous?: ReviewLabels) => {
      if (
        !transport.welcome?.interaction ||
        (message.kind !== "frame" && message.kind !== "first")
      ) return;
      const labels = previous ?? new ReviewLabels();
      try {
        labels.apply(projection, message.kind === "frame");
      } catch (error) {
        // Prediction payloads without a confirmed row projection cannot authorize a review.
        if (error instanceof TypeError || error instanceof RangeError) return;
        throw error;
      }
      return {
        seq: this.#renderSequences.get(projection) ?? message.seq,
        labels,
      };
    };
    switch (message.kind) {
      case "first": {
        if (live && epoch === this.#recoveryEpoch) {
          this.#discardDeferredDeltas(message.subId);
        }
        if (message.identifiers.length) {
          this.#sessionId = new FrameReader(message.identifiers, "payload")
            .identifier();
        }
        const sub = this.#subscriptions.get(message.subId);
        if (sub) {
          sub.policyEpoch = epoch;
          sub.render = render(message.rows);
          this.#renderer.validateReviewPresses();
          sub.positions = message.positions;
          sub.heldPlanHashes = this.#heldPlanHashes;
          sub.includeChanges = false;
          if (
            !live && epoch === this.#recoveryEpoch &&
            sub.request?.requestId === message.requestId
          ) {
            this.#completeRequest(sub);
            this.#finishBaseline(sub);
            this.#resumeTexts(sub);
          }
        }
        break;
      }
      case "frame": {
        for (const delta of message.deltas) {
          const sub = this.#subscriptions.get(delta.subId);
          if (!sub) continue;
          // A catch-up may carry no policy. Only a successfully decoded
          // single-policy table can establish its own compact window base.
          if (message.identifiers.length >= 8 && message.deltas.length === 1) {
            const table = new FrameReader(message.identifiers, "payload");
            if (table.u32() === 1 && table.u32() === delta.subId) {
              sub.policyEpoch = epoch;
            }
          }
          sub.render = render(delta.delta, sub.render?.labels);
          this.#renderer.validateReviewPresses();
          sub.positions = delta.positions;
          if (
            delta.requestId !== undefined &&
            epoch === this.#recoveryEpoch &&
            (sub.request?.kind === "window" || this.#catchUp(delta)) &&
            delta.requestId === sub.request?.requestId
          ) {
            const baseline = sub.request.kind === "subscribe";
            this.#completeRequest(sub);
            if (baseline) {
              this.#finishBaseline(sub);
              this.#resumeTexts(sub);
            }
          }
        }
        this.#deliveringOutcomes = [];
        for (const outcome of message.outcomes) {
          if (outcome.kind !== "committed") continue;
          const { clientEventId: id, positions } = outcome;
          const sub = this.#subscriptions.get(
            this.#pending.subscriptionOf(id) ?? 0,
          );
          if (!sub || sub.view.space !== this.#pending.spaceFor(id)) continue;
          this.#renderer.pendingEdits.committed(
            id,
            () =>
              epoch !== this.#recoveryEpoch || !sub.positions ||
              includes(sub.positions, positions),
          );
        }
        const reloads = this.#pending.settle(
          message.outcomes,
          this.#clock.now(),
        );
        this.#clearInactiveDisplays();
        this.#reloadPlans(reloads);
        for (const reply of message.outcomes) {
          if (this.#pressed?.id === reply.clientEventId) {
            // A committed press did what the person asked for. A refusal has a
            // message of its own.
            this.#pressed.told = reply.kind === "committed" ||
              reply.kind === "refused" || reply.kind === "rejected";
          }
          const origin = this.#activations.get(reply.clientEventId);
          this.#activations.delete(reply.clientEventId);
          if (
            origin && reply.kind === "committed" && reply.opened &&
            insideAddress(reply.opened) && reply.result.kind === "value" &&
            reply.result.value.kind === "ref" && origin.mounted() &&
            this.#subscriptions.has(origin.subId)
          ) {
            this.#options.renderer?.onOpenAddress?.(reply.opened, false);
          }
          const finish = this.#guestCalls.get(reply.clientEventId);
          if (finish && reply.kind !== "busy") {
            finish(
              reply.kind === "committed"
                ? { kind: "committed" }
                : reply.kind === "refused" || reply.kind === "rejected"
                ? {
                  kind: "refused",
                  class: reply.reason.class,
                  reason: "Guest call refused",
                }
                : { kind: "fault" },
            );
          }
          for (const { editor } of this.#editors) editor.settle(reply);
          this.#options.onOutcome?.(reply);
        }
        break;
      }
      case "refusal":
        if (epoch === this.#recoveryEpoch) this.#refusal(message);
        break;
      case "stream":
        break;
    }
  }

  /** Helper for applying deliveries, which fences events while plans reload. */
  #reloadPlans(reloads: Map<string, Set<number>>): void {
    const affected = new Set<Subscription>();
    for (const [space, owners] of reloads) {
      let waiting = this.#reloadingSpaces.get(space);
      for (const [subId, sub] of this.#subscriptions) {
        if (sub.view.space !== space && !owners.has(subId)) continue;
        if (!waiting) this.#reloadingSpaces.set(space, waiting = new Set());
        waiting.add(subId);
        affected.add(sub);
      }
    }
    if (this.#restoringConnection || !this.#connected) return;
    for (const sub of affected) this.#request(sub, "subscribe");
  }

  /** Helper for completing recovery, which releases a view from the fences. */
  #finishBaseline(sub: Subscription): void {
    this.#options.renderer?.guests?.resume();
    sub.sessionValues = undefined;
    const subId = sub.view.subId;
    for (const [space, waiting] of this.#reloadingSpaces) {
      if (waiting.delete(subId) && waiting.size === 0) {
        this.#reloadingSpaces.delete(space);
      }
    }
    if (this.#recoveringSubs.delete(subId) && !this.#recoveringSubs.size) {
      this.#awaitingRecoveryAnchor = false;
      for (const active of this.#subscriptions.values()) {
        this.#syncWindow(active);
      }
    }
  }

  /** Resolves routing only. The server decides access to the plan. */
  #sourceSpace(space?: string): string {
    if (!this.#connected || this.#closing) {
      throw new Error("Row session disconnected");
    }
    if (space !== undefined) return space;
    const spaces = new Set(
      Array.from(this.#subscriptions.values(), (sub) => sub.view.space),
    );
    if (spaces.size !== 1) throw new Error("Specify the source space");
    return spaces.values().next().value!;
  }

  /** A recovered receipt has the plan hash but no compiler output or lock. */
  #recoverSave(id: number, reply: Settled | RefusalMessage) {
    const pending = this.#sourceRequests.get(id);
    if (pending?.kind !== "save" || !pending.install) return;
    const { created, sentGeneration, clientEventId } = pending.install;
    const state = reply.kind === "settled" ? reply.state : undefined;
    if (
      state?.kind === "not-recorded" &&
      !uncertainMiss(created, sentGeneration, state)
    ) {
      this.#sendSource(id, pending.bytes);
      return;
    }
    this.#sourceRequests.delete(id);
    if (
      state?.kind === "found" && state.outcome.clientEventId === clientEventId
    ) {
      pending.resolve({ kind: "recovered", outcome: state.outcome });
    } else {
      pending.reject(new Error("Save outcome unknown"));
    }
  }

  /** Registers failures against the caller even on a synchronous send. */
  #sendSource(id: number, bytes: Bytes): void {
    const pending = this.#sourceRequests.get(id);
    if (!pending) return;
    try {
      const created = pending.kind === "save"
        ? pending.install?.created
        : undefined;
      if (!this.#options.transport.send(bytes, created)) {
        throw new Error("Source request was not sent");
      }
    } catch (error) {
      this.#sourceRequests.delete(id);
      pending.reject(
        error instanceof Error
          ? error
          : new Error("Source request failed", { cause: error }),
      );
    }
  }

  /** Repeats a source request once the delay that the server named ends. */
  #delaySource(id: number, retryAfterMs: number): void {
    const pending = this.#sourceRequests.get(id);
    if (!pending) return;
    pending.cancelRetry?.();
    pending.cancelRetry = this.#retryAt(
      this.#clock.now() + retryAfterMs,
      () => {
        pending.cancelRetry = undefined;
        this.#sendSource(id, pending.bytes);
      },
    );
  }

  /** Consumes a session sequence number without consuming a core ordinal. */
  #sourceReply(message: SourceReply | SavePatternResult): void {
    const { requestId } = message;
    const pending = this.#sourceRequests.get(requestId);
    if (!pending) return;
    if (pending.kind === "save" && message.kind === "saved") {
      const result = message.result;
      if (result.kind === "busy") {
        this.#delaySource(requestId, result.retryAfterMs);
        return;
      }
      pending.cancelRetry?.();
      this.#sourceRequests.delete(requestId);
      pending.resolve(result);
    } else if (pending.kind === "source" && message.kind === "bundle") {
      pending.cancelRetry?.();
      this.#sourceRequests.delete(requestId);
      if (pending.planHash === message.result.planHash) {
        pending.resolve(message.result);
      } else pending.reject(new Error("Unexpected source plan hash"));
    }
  }

  /** Keeps only recoverable installations while replacing the connection. */
  #cancelSources(reason: string, reconnecting = false): void {
    for (const attempt of this.#queries.values()) attempt.cancel?.();
    this.#queries.clear();
    for (const resolve of this.#reviews.values()) resolve();
    this.#reviews.clear();
    for (const [id, pending] of this.#sourceRequests) {
      pending.cancelRetry?.();
      pending.cancelRetry = undefined;
      if (
        reconnecting && pending.kind === "save" && pending.install &&
        this.#options.recoverSaves?.() !== false
      ) continue;
      this.#sourceRequests.delete(id);
      pending.reject(new Error(reason));
    }
  }

  #requestId() {
    return this.#options.nextRequestId?.() ?? ++this.#nextRequest;
  }

  #request(sub: Subscription, kind: Request["kind"], notBefore?: number): void {
    const subId = sub.view.subId;
    if (this.#closing || !this.#subscriptions.has(subId)) return;
    const retryAt = notBefore ?? (kind === "subscribe" &&
        (this.#restoringConnection || this.#recoveringSubs.has(subId))
      ? sub.retryAt
      : undefined);
    this.#cancelRequest(sub);
    if (kind === "subscribe") sub.opened = undefined;
    if (!this.#connected) {
      this.#setLoading(sub, true);
      return;
    }

    const requestId = this.#requestId();
    const { window, positions } = sub;
    const request: Request = kind === "subscribe"
      ? {
        ...sub.view,
        kind,
        requestId,
        window,
        // The views on the page can show values that the new session lacks.
        // Changes alone would leave them there.
        positions: sub.sessionValues ? undefined : positions,
        includeChanges: sub.includeChanges,
        heldPlanHashes: sub.heldPlanHashes ?? this.#heldPlanHashes,
        sessionValues: sub.sessionValues,
      }
      : { kind, requestId, subId, window };
    sub.request = request;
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
    if (sub && message.reason === "busy" && this.#endsView(sub, message)) {
      // The space can have moved. An open window change ended with the view.
      const retryAt = this.#clock.now() + message.retryAfterMs;
      this.#request(sub, "subscribe", retryAt);
      return;
    }
    const request = sub?.request;
    if (!sub || !request || request.requestId !== message.requestId) return;
    if (message.reason === "refused") {
      this.#cancelRequest(sub);
      if (request.kind === "subscribe") {
        sub.confirmedWindow = undefined;
        this.#journalUnsent();
        this.#pending.retire(message.subId);
        this.#clearInactiveDisplays();
        this.#finishBaseline(sub);
      }
      this.#setLoading(sub, false);
      this.#options.onSubscriptionRefused?.(
        message.subId,
        request.kind,
        message.code === "budget" ? message.bound : undefined,
      );
      if (request.kind === "window" && request.window !== sub.window) {
        this.#syncWindow(sub);
      }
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
    sub.cancelRetry = this.#retryAt(retryAt, () => {
      sub.cancelRetry = undefined;
      if (sub.request !== request || !this.#connected || this.#closing) return;
      sub.retryAt = undefined;
      this.#send(request);
    });
  }

  /** Honors a server deadline even when the scheduler clamps long delays. */
  #retryAt(deadline: number, send: () => void): () => void {
    const retry = () => {
      const remaining = deadline - this.#clock.now();
      if (remaining > 0) cancel = this.#scheduler.delay(retry, remaining);
      else send();
    };
    let cancel = this.#scheduler.delay(
      retry,
      Math.max(0, deadline - this.#clock.now()),
    );
    return () => cancel();
  }

  #completeRequest(sub: Subscription): void {
    sub.confirmedWindow = sub.request?.window;
    if (sub.request?.kind === "subscribe") sub.opened = sub.request.requestId;
    this.#cancelRequest(sub);
    this.#syncWindow(sub);
  }

  /** Helper for completing requests, which sends a deferred window change. */
  #syncWindow(sub: Subscription): void {
    if (sub.request || !sub.confirmedWindow) return;
    if (sub.confirmedWindow === sub.window && !sub.request) {
      this.#setLoading(sub, false);
    } else if (
      !this.#recoveringSubs.size
    ) {
      this.#request(sub, "window");
    }
  }

  #cancelRequest(sub: Subscription, preserveRetry = false): void {
    this.#recoveryReplies.delete(sub.view.subId);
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

  #send(message: KnownClientMessage): boolean {
    if (!this.#connected || this.#closing) return false;
    return this.#options.transport.send(encodeMessage(message));
  }

  #flushEvents(): void {
    this.#cancelEventRetry?.();
    this.#cancelEventRetry = undefined;
    if (
      !this.#connected || this.#closing || this.#recoveringSubs.size ||
      this.#restoringConnection
    ) return;
    const now = this.#clock.now();
    // A journal holds the backlog itself and paces it on the wire.
    const limit = this.#options.recoverEvents ? Infinity : EVENT_WINDOW;
    const retryAt = this.#pending.flush(
      now,
      this.#reloadingSpaces,
      (bytes) => this.#options.transport.send(bytes),
      { limit },
    );
    if (retryAt !== undefined) {
      this.#cancelEventRetry = this.#scheduler.delay(() => {
        this.#enqueue(() => this.#flushEvents());
      }, retryAt - now);
    }
  }

  #requestPaint(reserve = false): void {
    if (
      this.#closing || this.#recoveringSubs.size ||
      (!reserve && !this.#dirty) ||
      this.#cancelFrame || this.#tickQueued
    ) return;
    this.#cancelFrame = this.#scheduler.requestFrame(() => {
      this.#cancelFrame = undefined;
      if (!this.#dirty) return;
      this.#tickQueued = true;
      this.#enqueue(() => {
        this.#tickQueued = false;
        return this.#tick();
      });
    });
  }

  /** Paints what the core received since its last tick. */
  #tick(): void | Promise<void> {
    if (!this.#dirty || this.#recoveringSubs.size) return;
    this.#dirty = false;
    // A review prepared before this tick can name another event.
    this.#turn++;
    const { core } = this.#options;
    const now = this.#clock.now();
    return this.#enter("tick", () => core.tick(now), (payload) => {
      this.#applyTick(payload);
    });
  }

  /** Reserves the current frame so later deliveries share the next tick. */
  #applyTick(payload: Bytes): void {
    if (this.#options.core.deliverAndTick) this.#requestPaint(true);
    const batch = this.#options.codec.decodeChanges(payload);
    this.#cancelDeadline?.();
    this.#cancelDeadline = undefined;
    if (batch.deadlineMs !== undefined) {
      this.#cancelDeadline = this.#scheduler.delay(() => {
        this.#cancelDeadline = undefined;
        this.#dirty = true;
        this.#requestPaint();
      }, Math.max(0, batch.deadlineMs - this.#clock.now()));
    }
    this.#apply(batch);
    this.#options.onTick?.(batch.changes.length);
  }

  #apply(batch: RenderBatch, gesture?: RenderEvent): void {
    if (batch.publications) this.#presence?.update(batch.publications);
    for (const template of batch.templates ?? []) {
      this.#renderer.registerTemplate(
        template.key,
        template.definition,
        template.constants,
      );
    }
    for (const change of batch.changes) {
      if (change.kind === "Baseline") this.#baselines++;
      if (change.kind === "Refused" && typeof change.event === "string") {
        this.#cancel(change.event);
      }
    }
    const issues = this.#renderer.apply(batch.changes, gesture);
    if (issues.length) this.#options.onRenderIssues?.(issues);
    this.#placeEditors();
  }

  #clearInactiveDisplays(): void {
    const waits = (id: string) => this.#pending.hasTransmission(id);
    this.#renderer.pendingDisplays.clear((id) => !waits(id));
    this.#renderer.pendingSigns.clear(waits);
  }

  #cancel(id: string): void {
    this.#activations.delete(id);
    this.#pending.cancel(id);
    this.#renderer.pendingEdits.failed(id);
    this.#clearInactiveDisplays();
    if (!this.#deliveringOutcomes.some((reply) => reply.clientEventId === id)) {
      this.#guestCalls.get(id)?.({ kind: "fault" });
    }
  }

  #enter(
    entry: CoreEntry,
    call: () => CoreReply,
    accept: (payload: Bytes) => void | Promise<void>,
    mode?: "preview",
  ): void | Promise<void> {
    this.#options.entryCounter.count(entry);
    const result = call();
    const receive = (bytes: Bytes) => {
      if (this.#closing) return;
      let payload: Bytes;
      try {
        payload = readCoreReply(bytes);
      } catch (error) {
        // A preview is optional. Only the confirmed submission can fail
        // the session when the core cannot encode the invocation.
        if (mode === "preview") return;
        throw error;
      }
      return accept(payload);
    };
    if (result instanceof Promise) return result.then(receive);
    return receive(result);
  }

  #enqueue(
    run: Job["run"],
    connectionScoped = false,
    deliveryBytes = 0,
    recoveryFrame?: RecoveryFrame,
    isolated = false,
  ): void {
    if (this.#closing) return;
    this.#cancelSettlement?.();
    this.#cancelSettlement = undefined;
    this.#queuedDeliveryBytes += deliveryBytes;
    this.#queue.push({ run, connectionScoped, deliveryBytes, recoveryFrame });
    if (this.#running) return;
    // Give queued socket messages one turn to join an idle delivery. A
    // second job starts the ordinary batch immediately.
    if (isolated) {
      this.#cancelTurn = this.#scheduler.delay(() => {
        this.#cancelTurn = undefined;
        this.#drain();
      }, 0);
      return;
    }
    this.#cancelTurn?.();
    this.#cancelTurn = undefined;
    this.#drain();
  }

  #drain(): void {
    this.#running = true;
    let job: Job | undefined;
    while ((job = this.#queue.shift()) !== undefined) {
      this.#queuedDeliveryBytes -= job.deliveryBytes;
      try {
        this.#turn++;
        const result = job.run();
        if (result instanceof Promise) {
          this.#inFlight = result;
          result.catch((error) => this.#fail(error)).then(() => {
            this.#inFlight = undefined;
            this.#settleEdits();
            this.#takeWaiting();
            this.#drain();
          });
          return;
        }
      } catch (error) {
        this.#fail(error);
      }
      this.#settleEdits();
      this.#takeWaiting();
    }
    this.#running = false;
    this.#prepareIfIdle();
    this.#checkSettlement();
  }

  /** Takes the gestures that waited, before those that came after them. */
  #takeWaiting(): void {
    const ready = this.#line.release().map(({ run }) => ({
      run,
      connectionScoped: false,
      deliveryBytes: 0,
    }));
    if (ready.length) this.#queue = [...ready, ...this.#queue];
  }

  /**
   * Ends the wait of a text field for each gesture that has its answer, or
   * that was canceled, once the core has nothing left to paint.
   */
  #settleEdits(): void {
    const edits = this.#renderer.pendingEdits;
    if (this.#dirty || !edits.open) return;
    try {
      edits.settle((id) => this.#pending.hasTransmission(id));
    } catch (error) {
      // The next job still has to run.
      this.#fail(error);
    }
  }

  /** Checks the same work queues on both sides of a quiet animation frame. */
  #checkSettlement(flushed = false) {
    const wait = this.#settlement;
    if (
      !wait || this.#cancelSettlement || this.#running || this.#queue.length ||
      this.#dirty || this.#tickQueued || this.#editorPaints ||
      this.#pending.pending || this.#deferredFrames.size ||
      this.#recoveringSubs.size ||
      this.#options.hasPendingReplay?.(() => this.#checkSettlement())
    ) return;
    for (const sub of this.#subscriptions.values()) {
      if (!this.#connected || sub.loading) return;
      if (!sub.confirmedWindow) {
        this.#settlement = undefined;
        wait.reject(new Error("Row subscription refused"));
        return;
      }
    }
    if (flushed) {
      this.#settlement = undefined;
      wait.resolve();
      return;
    }
    // A new job invalidates this frame even when the job finishes inline.
    const cancel = this.#scheduler.requestFrame(() => {
      queueMicrotask(() => {
        if (this.#cancelSettlement !== cancel) return;
        this.#cancelSettlement = undefined;
        this.#checkSettlement(true);
      });
    });
    this.#cancelSettlement = cancel;
  }

  #fail(error: unknown): void {
    if (this.#closing) return;
    this.close().catch(() => {});
    this.#options.onError?.(error);
  }
}
