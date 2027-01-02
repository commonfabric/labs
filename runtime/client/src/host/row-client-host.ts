/** Coordinates a row session's transport, browser core, and renderer. */

import { deepEqual } from "@commonfabric/js-values/deep-equal";

import {
  type Binding,
  type Feature,
  ReviewLabels,
  saveOutcomeQuery,
  snapshotDigest,
  templateEvidence,
} from "../trusted/interaction.ts";
import type { SubmitGuest } from "../guest/compiled.ts";
import { PresenceBridge } from "../presence/bridge.ts";
import { reviewMounts } from "../protocol/rows.ts";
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
  viewRefusalMessage,
  type ViewWindow,
  type WindowMessage,
  withDelivery,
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
  type FileSession,
  type PaintedTemplate,
  Renderer,
  type RendererOptions,
  type RenderEvent,
  type RenderIssue,
} from "../render/mod.ts";
import { insideAddress } from "../render/links.ts";
import { activation, type ReviewTarget, textLost } from "../render/renderer.ts";
import type {
  CoreBridge,
  CoreEntry,
  CoreReply,
  EntryCounter,
} from "../worker/mod.ts";
import type {
  GestureWait,
  HostCoreCodec,
  PaintedPlace,
  RenderBatch,
  SubmitResult,
} from "./core-codec.ts";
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
import { Parts } from "./parts.ts";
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

  /** Shares the namespace for parts when several pages use the session. */
  readonly nextPartId?: () => number | undefined;

  readonly core: CoreBridge;
  readonly codec: HostCoreCodec;
  readonly entryCounter: EntryCounter;
  readonly clock?: Clock;
  readonly scheduler?: FrameScheduler;
  readonly renderer?: Omit<
    RendererOptions,
    | "onEvent"
    | "onReview"
    | "onReviewPress"
    | "onGuest"
    | "files"
    | "onSpaceAct"
    | "isPage"
  >;
  /** Supplies file access for the subscription that drew the element. */
  readonly files?: (view: ViewSubscription) => FileSession | undefined;

  /** Receives the proposal and the view that showed it. */
  readonly onSpaceAct?: (
    proposal: Readonly<Record<string, unknown>>,
    plan: string,
    view: ViewSubscription,
  ) => Promise<void>;

  readonly confirmReview?: (review: Review) => Promise<SignedGesture>;
  /** Reports the number of changes applied at the end of a frame. */
  readonly onTick?: (changes: number) => void;

  /**
   * The core rendered the first screen in another way than the server, and its
   * render has replaced the one that the page showed.
   */
  readonly onRedrawn?: () => void;

  readonly onRenderIssues?: (issues: readonly RenderIssue[]) => void;
  readonly onLoadingChange?: (subId: number, loading: boolean) => void;
  /**
   * The server refused a request of a subscription. `bound` is the limit that
   * the read reached, where the server names one. A `subscribe` refused with a
   * bound leaves the view empty and mounted, and the host subscribes again
   * when the server says so. After any other refused `subscribe` the server
   * sends nothing more for the subscription.
   */
  readonly onSubscriptionRefused?: (
    subId: number,
    request: "subscribe" | "window",
    bound?: Bound,
    code?: Extract<RefusalMessage, { reason: "refused" }>["code"],
  ) => void;

  /**
   * Whether the session understands `mount-reuse`, for a page whose relay
   * signs the session. Such a page has no welcome that lists the feature.
   */
  readonly mountReuse?: boolean;

  /** Reports whether a signed relay can still query installation receipts. */
  readonly recoverSaves?: () => boolean;

  /**
   * Recovers events accepted by a transport that journals its own sends. It asks
   * for no outcome before `subscribed` resolves, because the server gives what an
   * event left in the tab only to a page that shows the instance (CLIENT-144).
   * `newSession` is false while the session goes on, as after a gap.
   */
  readonly recoverEvents?: (
    recovered: (outcome: EventOutcome, problem?: RecoveryProblem) => void,
    newSession: boolean,
    subscribed: Promise<void>,
  ) => Promise<void>;

  /** The journal can send an event again after a lookup found no receipt. */
  readonly awaitingOutcome?: (id: string) => boolean;

  /** Wakes the host when journal recovery settles without a view frame. */
  readonly hasPendingReplay?: (wake: () => void) => boolean;

  /**
   * Follows one gesture through any waits and retries. The last call reports
   * the result, or no result if the view dropped the gesture.
   */
  readonly onGesture?: (event: RenderEvent) => {
    waiting: (held: boolean) => void;
    finish: (result?: SubmitResult) => void;
  };

  /** Names the event of a gesture, with the time when the person made it. */
  readonly onInvocation?: (
    clientEventId: string,
    madeAtMs: number,
    controlName?: string,
  ) => void;

  /**
   * Says that an event was saved whose answer got lost, and that the page could
   * not get what the event changed in the tab.
   */
  readonly onUnreturned?: () => void;

  /** Reports the caller-visible receipt after the frame has been applied. */
  readonly onOutcome?: (reply: EventOutcome) => void;

  /**
   * Replaces the retained message of an event by the one that states all its
   * values. The host sends it next.
   */
  readonly onRestated?: (event: EventMessage) => void;

  /** Retains an editor invocation for the shell's reload protocol. */
  readonly onTextEdit?: (event: EventMessage) => void;

  /**
   * Receives a notice with text that a person typed into an editor and that
   * was not saved, if the editor is no longer on the page to show it.
   */
  readonly onUnsavedText?: (notice: HTMLElement, subId: number) => void;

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

  /** The view on the screen. A page request leaves the choice to the server. */
  selected: { subId: number; view: number };

  window: ViewWindow;
  confirmedWindow?: ViewWindow;
  refusal?: string;
  positions?: Positions;

  /**
   * Plans this subscription can reuse on reconnect. A baseline that
   * identifies its own executable pins only that version of the pattern.
   */
  heldPlanHashes?: readonly string[];

  /**
   * The answered request that a server names when it ends the open view, or
   * when a view that it refused at a limit may be within the limit again.
   */
  opened?: number;
  render?: { seq: bigint; labels: ReviewLabels };
  /** The number of the last delivery of this view that the core has. */
  delivered?: bigint;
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
  /** An answer arrived after the page had asked for this view. */
  needsValues?: boolean;
  /** What the core states about the origin of `sessionValues`. */
  provenance?: Bytes;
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

  /** Wakes another sender after a host leaves the document. */
  onRelease?(resume: () => void): () => void;

  /** Gives this host the texts of a space that no other host is sending. */
  take(
    space: string,
    instance?: string,
  ): (readonly [key: string, text: KeptText])[];
}

/** The first screen that the page drew from the server's changes. */
interface ServerDrawing {
  readonly subId: number;

  /** The plan pinned by the first page until its places are removed. */
  readonly plan?: string;

  /** Whether the core rendered another screen, which has replaced this one. */
  replaced: boolean;

  /** Compares each press on this screen with the delivery that it shows. */
  readonly checks: (() => void)[];
}

/** Reads the subscription's plan and leaves the reader at the view number. */
function firstPlan(ids: FrameReader) {
  ids.identifier();
  ids.text();
  ids.identifier();
  ids.identifier();
  return ids.bytes(32).toHex();
}

/** The turn of a press that a trusted surface has yet to confirm. */
interface Turn {
  /** Resolves once the core has taken every earlier gesture. */
  readonly came: Promise<void>;

  /** Enters the confirmed gesture, if any, before every later one. */
  readonly end: (gesture?: Gesture) => void;
}

interface PreparedReview {
  readonly sub: Subscription;
  readonly positions: Positions;
  readonly turn: number;
  readonly time: number;
  readonly bytes: Bytes;
  readonly event: EventMessage;
  readonly independentOf?: readonly string[];
  readonly unanswered?: boolean;
}

/** A press that the core keeps until earlier ones have their answers. */
interface HeldPress {
  readonly wait: GestureWait;

  /** Makes the gesture again. */
  readonly run: Job["run"];

  /** Ends the press without an event. */
  readonly end: () => void;

  /** Whether `run` is queued. */
  taken?: boolean;
}

interface Job {
  readonly run: () => void | Promise<void>;
  readonly connectionScoped: boolean | "editors";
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
  readonly #parts: Parts;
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
  #page?: number;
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
  #queuedEditors = 0;
  #deferredDeliveryBytes = 0;
  #deliveringOutcomes: readonly EventOutcome[] = [];
  #drainingDeferredFrame = false;
  #running = false;
  #inFlight: Promise<void> | undefined;
  /** The core's reply about the values of an event, for which the queue does not wait. */
  #eventValuesReply: Promise<void> | undefined;
  #closing: Promise<void> | undefined;
  #connected = false;

  /** Which values of an event the core and the server exchange (CLIENT-53). */
  #eventValues = 0;

  /**
   * The events for which the server lacks a value, with its answer. They wait
   * for the message that the core makes with the value.
   */
  readonly #lacking = new Map<string, EventOutcome>();

  #restoringConnection = false;
  #lastSeq = 0n;
  #sessionId?: string;
  readonly #activations = new Map<
    string,
    { subId: number; mounted: () => boolean }
  >();

  /** How many items the renderer had inserted before each unanswered event. */
  readonly #insertionsBeforeEvent = new Map<
    string,
    { before: number; space: string; instance: string | undefined }
  >();

  /** Gestures from the first press on that waits for an answer. */
  readonly #line = new GestureLine();

  /** Presses that the core keeps until earlier ones have their answers. */
  #held: HeldPress[] = [];

  /** The last direct press that entered the core. */
  #pressed?: EnteredPress;

  /** How many gestures the person made. */
  #gestures = 0;

  /** The gestures that are not events yet, with their view. */
  readonly #unentered = new Map<RenderEvent, ViewSubscription>();

  /** How many gestures are in the queue or in the core. */
  #entering = 0;

  /** Ends the wait of `gesturesEntered()`. */
  #entered?: PromiseWithResolvers<void>;
  #recoveryEpoch = 0;

  /** A busy reply leaves the view waiting until its retry opens or ends. */
  readonly #opening = new Set<Subscription>();
  #subscribed = Promise.withResolvers<void>();

  /**
   * Committed events whose outcome the page had to ask for. One stays here until
   * the core says that its values are unknown, which can come after the next
   * connection, because a hidden page paints late.
   */
  readonly #askedFor = new Set<string>();
  readonly #answers = new WeakSet<EventOutcome>();
  #awaitingRecoveryAnchor = false;
  readonly #reviews = new Map<
    number,
    (reply?: Extract<SpaceReply, { kind: "nonce" }>) => void
  >();
  #nextRequest = 0;
  #heldPlanHashes: readonly string[] = [];
  #dirty = false;
  /** For each subscription, the last delivery that the page shows. */
  #shown: ReadonlyMap<number, bigint> = new Map();

  /** How many changes of a control’s row or values the page has painted. */
  #baselines = 0;
  readonly #queuedPaints = new Map<RenderEvent, number>();

  /** Number of paints since the oldest gesture still on its way to the core. */
  get #behind() {
    let oldest = this.#baselines;
    for (const count of this.#queuedPaints.values()) {
      oldest = Math.min(oldest, count);
    }
    return this.#baselines - oldest;
  }

  /** What the page drew from the server's changes, until the core's first frame. */
  #drawing?: ServerDrawing;
  #editorPaints = 0;
  #textSaved?: PromiseWithResolvers<void>;
  #caughtUp?: PromiseWithResolvers<boolean>;

  /** Whether the page goes now and the next one sends the typed text. */
  #handsOver = false;
  #stopRecovery?: () => void;
  #left = false;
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
    // Hosts allocate their own subscriptions from the bottom of the range.
    let next = 0xffff_ffff;
    this.#parts = new Parts({
      scheduler: this.#scheduler,
      open: options.renderer?.onOpenAddress,
      view: (id) => this.#subscriptions.get(id)?.view,
      subscribe: (view) => {
        // A rehearsal belongs to the space that opened it.
        const page = this.#page === undefined
          ? undefined
          : this.#subscriptions.get(this.#page)?.view;
        this.subscribe({
          ...view,
          branch: page?.space === view.space ? page.branch : undefined,
        });
      },
      unmount: (id) => this.unmount(id),
      next: () => {
        if (this.#subscriptions.size >= 256) return;
        if (options.nextPartId) return options.nextPartId();
        while (this.#usedSubIds.has(next)) next--;
        return next--;
      },
    });
    this.#renderer = new Renderer(options.document, options.root, {
      bindEditor: (...args) => this.#bindEditor(...args),
      ...options.renderer,
      parts: this.#parts,
      guestSpace: (id) => this.#subscriptions.get(id)?.view.space,
      isPage: (id) => id === this.#page,
      files: (id) => {
        const view = this.#subscriptions.get(id)?.view;
        return view && options.files?.(view);
      },
      onSpaceAct: options.onSpaceAct && (async (proposal, plan, id) => {
        const view = this.#subscriptions.get(id)?.view;
        if (view) await options.onSpaceAct?.(proposal, plan, view);
      }),
      onReviewPress: (target) => this.#reviewPress(target),
      onReview: (target) => this.#review(target),
      onEvent: (event, current) => this.submit(event, undefined, current),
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
            // A notice about lost text is not about this call.
            const refusal = result?.changes.filter((c) => c.kind === "Refused")
              .find((c) => c.reason !== textLost);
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
      busy: (request, retryAfterMs) => {
        if (request.kind === "save") {
          this.#delaySource(request.requestId, retryAfterMs);
          return;
        }
        const { clientEventId } = request;
        this.#recovered({ kind: "busy", clientEventId, retryAfterMs });
      },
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

  /**
   * Draws what only the time has changed, such as a value that has expired. The
   * timers of a page stand still while the browser keeps it for a person who
   * has left it. Returns false when the page cannot draw yet.
   */
  catchUp(): Promise<boolean> {
    if (this.#closing) return Promise.resolve(false);
    const drawn = this.#caughtUp ??= Promise.withResolvers<boolean>();
    this.#enqueue(async () => {
      let current = false;
      try {
        this.#dirty = true;
        await this.#tick();
        current = !this.#recoveringSubs.size;
      } finally {
        this.#caughtUp = undefined;
        drawn.resolve(current);
      }
    });
    return drawn.promise;
  }

  /** Opens a subscription. A subscription number identifies one view lifetime. */
  subscribe(view: ViewSubscription): void {
    if (this.#closing) return;
    if (this.#usedSubIds.has(view.subId)) {
      throw new Error("Subscription number already used");
    }
    this.#usedSubIds.add(view.subId);
    if (view.page === undefined) this.#page ??= view.subId;
    const sub: Subscription = {
      view: { ...view, parameters: view.parameters.slice() },
      selected: { subId: view.subId, view: view.view },
      window: copyWindow(view.window),
      loading: false,
      includeChanges: view.includeChanges,
    };
    this.#subscriptions.set(view.subId, sub);
    this.#reloadingSpaces.get(view.space)?.add(view.subId);
    if (this.#recoveringSubs.size) {
      this.#recoveringSubs.set(view.subId, view.space);
    }
    // A new part needs no state from the worker. Ask for it while the
    // worker checks the page's drawing. Its reply still queues behind the page.
    if (
      view.page && this.#page !== undefined &&
      this.#awaitsCore(this.#subscriptions.get(this.#page))
    ) {
      try {
        this.#request(sub, "subscribe");
      } catch (error) {
        this.#fail(error);
      }
      return;
    }
    this.#enqueue(() => {
      if (
        this.#subscriptions.has(view.subId) && !this.#restoringConnection &&
        !sub.request
      ) {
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
  #hasBaseline(sub: Subscription | undefined) {
    return this.#connected && !this.#restoringConnection &&
      !!sub?.confirmedWindow && sub.request?.kind !== "subscribe";
  }

  /** Signing waits for every view. A held press tracks its own view. */
  #reviewReady(sub: Subscription | undefined) {
    return !this.#recoveringSubs.size && this.#hasBaseline(sub);
  }

  /**
   * Whether the view shows the server's drawing on an open connection. Only the
   * core's first frame tells whether a delivery holds what the page shows.
   */
  #awaitsCore(sub: Subscription | undefined) {
    return this.#drawing !== undefined && this.#connected &&
      !this.#restoringConnection && !this.#recoveringSubs.size &&
      !!sub && sub.view.subId === this.#drawing.subId;
  }

  /**
   * Compares what a control showed with the latest delivery, each time that
   * the result is called. It gives the bindings if the delivery holds those
   * values, and otherwise says whether a later one still can.
   */
  #disclosure(sub: Subscription, target: ReviewTarget, held = false) {
    const digests = new Map<string, string>();
    const drawing = sub.view.subId === this.#drawing?.subId
      ? this.#drawing
      : undefined;
    const compare = () => {
      if (!sub.render) return "unconfirmed";
      const bindings: Binding[] = [];
      let settled = false;
      for (const [name, column] of target.columns) {
        const [binding] = sub.render.labels.bindings({
          ...target,
          template: target.windowId,
          columns: new Map([[name, column]]),
        }, "confirmed") ?? [];
        if (!binding) {
          if (held && digests.has(name)) return "changed";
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
    const check = () => {
      if (
        drawing?.replaced || this.#subscriptions.get(sub.view.subId) !== sub
      ) return "changed";
      if (this.#awaitsCore(sub)) {
        return compare() === "changed" ? "changed" : "unconfirmed";
      }
      const ready = held ? this.#hasBaseline(sub) : this.#reviewReady(sub);
      return sub.render && ready ? compare() : "changed";
    };
    drawing?.checks.push(check);
    return check;
  }

  #reviewPress(target: ReviewTarget) {
    if (this.#connected && !this.#options.transport.welcome?.interaction) {
      return;
    }
    const sub = this.#subscriptions.get(target.subId);
    if (!sub) return () => false;
    const disclosure = this.#disclosure(sub, target, true);
    if (disclosure() === "changed") return () => false;
    return () =>
      this.#hasBaseline(sub) || this.#awaitsCore(sub)
        ? disclosure() !== "changed"
        : undefined;
  }

  /** Pins the delivery at activation, or at focus for a server-issued challenge. */
  #review(target: ReviewTarget) {
    const confirm = this.#options.confirmReview;
    const transport = this.#options.transport;
    const direct = !!transport.welcome?.interaction &&
      this.#options.document === globalThis.document;
    if (direct && target.onFocus) return;
    const sub = this.#subscriptions.get(target.subId);
    const drawing = transport.welcome?.interaction && this.#awaitsCore(sub)
      ? this.#drawing
      : undefined;
    // A component may submit directly without a pointer or Space press.
    if (direct && !drawing && !this.#reviewReady(sub)) {
      this.#refuseChanged();
      return;
    }
    if (
      (!confirm && !direct) || !this.#connected ||
      !sub?.view.instance
    ) return;
    const { space, instance } = sub.view;
    const pin = () => {
      const { positions, render } = sub;
      const bindings = render?.labels.bindings({
        ...target,
        template: target.windowId,
      });
      return positions && {
        positions,
        selected: sub.selected,
        render: render && bindings ? { seq: render.seq, bindings } : undefined,
      };
    };
    let pinned = pin();
    if (!pinned && !drawing) return;
    const owningRow = target.owningRow ?? instance;
    const reply = Promise.withResolvers<string | undefined>();
    if (transport.welcome?.interaction) {
      if (!pinned?.render && !direct && !drawing) return;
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
          positions: pinned!.positions,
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
      if (event.subId !== target.subId) return;
      const mounted = activation(event);
      const baselines = this.#baselines;
      const seen = this.#shown;
      // Native form submission can be requested by script. Only a
      // forwarded submitter activation can replace shell confirmation.
      const activate = direct && (mounted !== undefined ||
        ["click", "cf-submit", "cf-send"].includes(event.eventType) ||
        (event.eventType === "submit" && !target.form));
      const time = this.#clock.now();
      const texts = this.#renderer.sentTexts;
      if (
        activate && (
          !mounted?.() || globalThis.top !== globalThis.window ||
          !globalThis.navigator.userActivation.isActive
        )
      ) return texts.failed(event);
      let submitted = false;
      // A person who left the view needs no message about its button.
      const left = () =>
        this.#closing || !this.#subscriptions.has(sub.view.subId);
      let turn: Turn | undefined;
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
              sub.selected,
              positions,
              gesturePayload(review, values, time),
              target.path,
              target.acts,
            );
          };
          const waits = () =>
            (this.#drawing !== undefined || this.#pending.pending) &&
            disclosure() === "unconfirmed";
          submitted = true;
          this.#submit(
            event,
            { target, waits, sign },
            undefined,
            undefined,
            undefined,
            baselines,
            seen,
          );
          return;
        }
        if (!confirm) return;
        if (drawing) {
          // The core takes what the person typed later after this press.
          turn = this.#takeTurn(replaced);
          await turn.came;
          if (left()) return;
          if (replaced()) return this.#refuseChanged();
          if (typeof disclosure() === "string") {
            return this.#refusePress(target);
          }
          pinned = pin();
        }
        if (!pinned || (direct && !pinned.render)) return;
        const { positions, render, selected } = pinned;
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
        let payload = proof.payload;
        let confirmed = pinned;
        if (replaced()) {
          const current = pin();
          const shown = disclosure();
          if (
            turn || typeof shown === "string" ||
            !this.#reviewReady(sub) || !render || !current?.render ||
            this.#subscriptions.get(sub.view.subId) !== sub ||
            !deepEqual(selected, current.selected) ||
            snapshotDigest(render.bindings).toHex() !==
              snapshotDigest(shown.bindings).toHex()
          ) return this.#refuseChanged();
          confirmed = current;
          prepared = undefined;
          payload = JSON.stringify({
            ...JSON.parse(payload),
            positions: describe(current.positions, owningRow).positions,
          });
        }
        const evidence = confirmed.render
          ? templateEvidence(
            confirmed.render,
            confirmed.selected,
            confirmed.positions,
            payload,
            target.path,
            target.acts,
          )
          : encodeSignedGestureEvidence(proof);
        submitted = true;
        this.#submit(
          event,
          evidence,
          undefined,
          undefined,
          prepared,
          this.#baselines,
          replaced() ? this.#shown : seen,
          undefined,
          turn,
        );
      }).catch(() => {
        if (left()) return;
        this.#options.renderer?.onRefused?.({
          kind: "Refused",
          event: undefined,
          reason: { class: "evidence" },
        });
      }).finally(() => {
        turn?.end();
        if (!submitted && !left()) texts.failed(event);
      });
    };
  }

  /** Keeps later gestures waiting until the turn ends or is `lost`. */
  #takeTurn(lost: () => boolean): Turn {
    const { promise: came, resolve } = Promise.withResolvers<void>();
    let open = true;
    let confirmed: Gesture | undefined;
    const place: Gesture = {
      waits: () => {
        if (this.#drawing) return true;
        resolve();
        return open && !lost();
      },
      run: () => this.#line.keep(place) ? undefined : confirmed?.run(),
    };
    this.#enqueue(place.run);
    return {
      came,
      end: (gesture) => {
        if (!open) return;
        open = false;
        confirmed = gesture;
        // The gesture enters in this job, the first after a prepared preview,
        // which another job would make invalid.
        this.#enqueue(this.#gestureJob(() => {
          if (this.#takeWaiting()) return this.#queue.shift()!.run();
        }));
      },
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
            const { event, independentOf, unanswered } = result;
            ready({
              sub,
              positions,
              turn,
              time,
              bytes,
              event,
              independentOf,
              unanswered,
            });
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

  /**
   * Enters the core once for a gesture and applies its result on return. The
   * events of the renderer's `onEvent` pass here, so a subclass can override
   * this method to see each of them. `current` is called at most once, when the
   * event's turn comes. If it returns false, the event is dropped.
   */
  submit(
    event: RenderEvent,
    evidence?: Bytes,
    current?: () => boolean,
  ): void {
    this.#submit(
      event,
      evidence,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      current,
    );
  }

  /**
   * `proof` is the evidence of a reviewed gesture, or the press that signs it.
   * `baselines` and `shown` tell what the page showed when the person made the
   * gesture. An event
   * for which `current` is false when its turn comes is dropped. A gesture
   * with a `turn` enters there, and any other one behind the earlier gestures.
   */
  #submit(
    event: RenderEvent,
    proof?: Bytes | Press,
    submitted?: (result?: ReturnType<HostCoreCodec["decodeSubmit"]>) => void,
    signal?: AbortSignal,
    prepared?: PreparedReview,
    baselines = this.#baselines,
    shown = this.#shown,
    current?: () => boolean,
    turn?: Turn,
  ): void {
    if (this.#closing) return;
    const mounted = activation(event);
    const epoch = this.#recoveryEpoch;
    const edits = this.#renderer.pendingEdits;
    const texts = this.#renderer.sentTexts;
    const giveBack = () => {
      // A view that has ended has no field for the text.
      if (this.#subscriptions.has(event.subId)) texts.failed(event);
    };
    const press = proof instanceof Uint8Array ? undefined : proof;
    const order = ++this.#gestures;
    const view = this.#subscriptions.get(event.subId)?.view;
    if (view) this.#unentered.set(event, view);
    const earlier = this.#pressed;
    const answered = earlier?.id !== undefined && !this.#awaits(earlier);
    const madeAt = this.#clock.now();
    // A person can press twice before the answer to their first press, which
    // can change what both presses disclose, or remove the control.
    const repeated = () => {
      const first = this.#pressed;
      return first && press && !(first === earlier && answered) &&
          first.last === order - 1 &&
          first.event.subId === event.subId &&
          first.event.instance === event.instance &&
          first.event.bindingIndex === event.bindingIndex &&
          deepEqual(first.event.payload, event.payload) &&
          deepEqual(first.target.disclosed, press.target.disclosed)
        ? first
        : undefined;
    };
    const drawing = this.#drawing;
    const place = drawing && this.#renderer.place(event.instance);
    edits.start(event);
    // A press that waits in the line also shows nothing of what it does.
    const signs = this.#renderer.pendingSigns;
    const displays = this.#renderer.pendingDisplays;
    signs.start(
      event,
      (callback, delayMs) => this.#scheduler.delay(callback, delayMs),
    );
    let observer = this.#options.onGesture?.(event);
    const finishGesture = (result?: SubmitResult) => {
      const last = observer;
      observer = undefined;
      last?.finish(result);
    };
    let wait: GestureWait | undefined;
    let ended = false;
    const end = () => {
      this.#queuedPaints.delete(event);
      ended = true;
      if (!this.#closing) this.#unentered.delete(event);
      finishGesture();
      edits.finish(event);
      signs.finish(event);
    };
    this.#queuedPaints.set(event, baselines);
    const submit = () => {
      this.#queuedPaints.delete(event);
      const { core, codec } = this.#options;
      const waited = wait;
      wait = undefined;
      if (
        this.#closing || ended || signal?.aborted ||
        // The core looks for the control of a press that has waited.
        !waited && current?.() === false
      ) return edits.finish(event);
      if (proof instanceof Uint8Array && epoch !== this.#recoveryEpoch) {
        giveBack();
        this.#refuseChanged();
        submitted?.();
        return edits.finish(event);
      }
      let evidence = proof instanceof Uint8Array ? proof : undefined;
      let entered: EnteredPress | undefined;
      if (press) {
        evidence = press.sign();
        const first = repeated();
        const again = first?.id !== undefined && !this.#awaits(first);
        if (!evidence || (again && !mounted?.())) {
          edits.finish(event);
          giveBack();
          if (again && first?.told) {
            first.last = order;
            return;
          }
          // A person who left the view needs no message about its button.
          if (!this.#subscriptions.has(event.subId)) return;
          return this.#refusePress(press.target);
        }
        entered = { event, target: press.target, last: order };
        this.#pressed = entered;
      }
      // The same number can be another row on the screen that the core drew
      // instead of the server's.
      const replaced = drawing?.replaced;
      const instance = replaced ? this.#renderer.find(place) : event.instance;
      if (instance === undefined) {
        edits.finish(event);
        giveBack();
        submitted?.();
        // A person who left the view needs no message about it.
        if (this.#subscriptions.has(event.subId)) this.#refuseChanged();
        return;
      }
      let bytes: Bytes;
      try {
        bytes = codec.encodeGesture(
          { ...event, instance },
          replaced ? 0 : this.#baselines - baselines,
          waited?.number,
        );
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
        giveBack();
        return;
      }
      const now = this.#clock.now();
      const register = (
        subId: number,
        invocation: EventMessage,
        independentOf?: readonly string[],
        unanswered?: boolean,
      ) => {
        const sub = this.#subscriptions.get(subId);
        if (!sub) return;
        if (mounted && epoch === this.#recoveryEpoch && mounted()) {
          this.#activations.set(invocation.clientEventId, { subId, mounted });
        }
        if (entered) entered.id = invocation.clientEventId;
        this.#options.onInvocation?.(
          invocation.clientEventId,
          madeAt,
          event.controlName,
        );
        const delivery = epoch === this.#recoveryEpoch
          ? shown.get(subId)
          : undefined;
        const numbered = withDelivery(invocation, delivery ?? 0n);
        this.#pending.add(
          subId,
          evidence ? { ...numbered, evidence } : numbered,
          undefined,
          sub.positions?.generation ?? 0n,
          independentOf,
          unanswered,
        );
        this.#unentered.delete(event);
        if (this.#options.transport.requiresStoredOwner) {
          const { space, instance } = sub.view;
          this.#insertionsBeforeEvent.set(invocation.clientEventId, {
            before: this.#renderer.insertions,
            space,
            instance,
          });
        }
        signs.sent(event, invocation.clientEventId);
        if (epoch === this.#recoveryEpoch && this.#connected) {
          if (displays.start(event, invocation.clientEventId)) {
            signs.finish(invocation.clientEventId);
          }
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
      // A press that was confirmed in a dialog keeps its first values.
      if (!(proof instanceof Uint8Array)) displays.renew(event);
      const reply = this.#enter(
        "submit",
        () => core.submit(bytes, now, undefined, () => dispatched = true),
        (payload) => {
          let result = codec.decodeSubmit(payload);
          this.#held = this.#held.filter((press) => press.wait !== waited);
          if (
            result.wait && (ended || this.#closing || signal?.aborted ||
              !this.#subscriptions.has(result.wait.subId))
          ) {
            displays.discard(event);
            end();
            return submitted?.();
          }
          // A press can wait again for others. If this host knows none of
          // them, no answer would end the wait.
          if (result.wait && (!waited || this.#open(result.wait))) {
            wait = result.wait;
            this.#held.push({ wait, run, end });
            observer?.waiting(true);
            // A signed press is signed again when it comes back.
            if (entered && this.#pressed === entered) this.#pressed = earlier;
            return this.#apply(result);
          }
          // A guest needs the outcome even when the page omits its notice.
          const left = result.event !== undefined &&
            !this.#subscriptions.has(result.subId);
          const outcome = result.wait || left ? undefined : result;
          if (waited && !result.event) {
            // The page has changed. A repeated press needs no message, since
            // the first one did what the person wanted, or told why not.
            const changes = result.changes.filter((change) =>
              change.kind !== "Refused" || change.event !== undefined ||
              change.reason.class !== "evidence"
            );
            if (
              !waited.repeats &&
              (result.wait || changes.length < result.changes.length)
            ) {
              this.#refuseChanged();
            }
            result = { ...result, changes };
          }
          if (preview && dispatched) {
            if (
              !result.event || result.subId !== preview.subId ||
              !deepEqual(result.event, preview.event, compareBytes)
            ) {
              throw new Error("Reviewed invocation changed during commit");
            }
          } else if (result.event && !left) {
            const { subId, event, independentOf, unanswered } = result;
            register(subId, event, independentOf, unanswered);
          } else {
            displays.discard(event);
          }
          finishGesture(outcome);
          submitted?.(outcome);
          if (result.event && !left) {
            edits.sent(event, result.event.clientEventId);
            texts.sent(event, result.event.clientEventId, result.subId);
            if (result.changes.length) {
              signs.finish(result.event.clientEventId);
            }
          } else if (
            // A refusal with an ID is the late result of an earlier event.
            result.changes.some((change) =>
              change.kind === "Refused" && change.event === undefined
            )
          ) {
            giveBack();
          }
          this.#apply(result, unpainted && edits.open ? undefined : event);
          this.#markShown();
          edits.finish(event);
          if (!preview || !dispatched) this.#flushEvents();
        },
      );
      if (preview && dispatched) {
        // A confirmed review already identifies the exact invocation.
        register(
          preview.subId,
          preview.event,
          prepared?.independentOf,
          prepared?.unanswered,
        );
        this.#flushEvents();
      } else if (
        dispatched && reply && this.#connected &&
        epoch === this.#recoveryEpoch && (!mounted || mounted())
      ) {
        // Show only the captured display until the worker creates an event.
        if (displays.start(event)) signs.finish(event);
      }
      return reply;
    };
    // A filter can first show a predicted row well after the press that
    // created it. The signed target needs its stored ID (CLIENT-39). Wait
    // only for events of this instance that preceded the item's appearance.
    const inserted = this.#insertionsBeforeEvent.size
      ? this.#renderer.insertedAt(event.instance)
      : undefined;
    const waitsForItem = () => {
      if (inserted === undefined) return false;
      const view = this.#subscriptions.get(event.subId)?.view;
      if (!view) return false;
      for (
        const { before, space, instance } of this.#insertionsBeforeEvent
          .values()
      ) {
        if (before >= inserted) break;
        if (space === view.space && instance === view.instance) return true;
      }
      return false;
    };
    const predictedItem = waitsForItem();
    const gesture: Gesture = {
      waits: () =>
        this.#drawing !== undefined || predictedItem && waitsForItem() ||
        press !== undefined && epoch === this.#recoveryEpoch &&
          (this.#awaits(repeated()) || press.waits()),
      run: () => {
        // The core's first frame can replace the page on which the person made
        // the gesture. The reply to the gesture would not say so.
        const first = this.#drawing ? this.#tick() : undefined;
        if (first) return first.then(() => gesture.run());
        return this.#line.keep(gesture) ? undefined : run();
      },
    };
    const run = () => {
      // The reply to a gesture also contains what the core has yet to paint.
      // Paint that first, so that it cannot pass for the gesture's result. A
      // press then also names a new row as the server does, and one that has
      // waited uses the values that the page shows now.
      const waited = wait;
      if (waited) observer?.waiting(false);
      const finish = (failed = false) => {
        this.#queuedPaints.delete(event);
        // The sign of a gesture that made no event ends here.
        if (!wait) {
          if (!failed) this.#unentered.delete(event);
          signs.finish(event);
          finishGesture();
        }
        this.#held = this.#held.filter((press) => press.wait !== waited);
      };
      let entered;
      try {
        const painted = edits.open || press || predictedItem || wait
          ? this.#tick()
          : undefined;
        entered = painted ? painted.then(submit) : submit();
      } catch (error) {
        finish(true);
        throw error;
      }
      if (!entered) return finish();
      return entered.then(() => finish(), (error) => {
        finish(true);
        throw error;
      });
    };
    if (turn) turn.end(gesture);
    else this.#enqueue(this.#gestureJob(gesture.run));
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
    if (this.#page === subId) {
      this.#heldPlanHashes = [];
      // A branch change opens a new page on this host. Existing parts
      // keep their own subscriptions and cannot take over the document.
      this.#page = undefined;
      this.#options.renderer?.onTitleChange?.(undefined);
    }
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
    for (const [id, outcome] of this.#lacking) {
      // No view is left that could state the value.
      if (this.#pending.subscriptionOf(id) === subId) this.#outcome(outcome);
    }
    this.#pending.retire(subId);
    this.#dropHeld(subId);
    this.#renderer.sentTexts.retire(subId);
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
          this.#parts.retired(subId);
          this.#dirty = true;
          return this.#resumeAfterBaseline(this.#recoveryEpoch);
        },
      );
    });
  }

  /**
   * Waits until the core has turned the gestures of the person into events, so
   * that `close()` can give them to a journal. A gesture that waits for the
   * answer to an earlier one is left out. Returns nothing if there is no
   * gesture to wait for, or if the core has not answered a delivery yet: its
   * download can take forever. The wait ends without the events if the host
   * closes, which it does when the core fails. `unentered` then has the
   * gestures.
   */
  gesturesEntered(): Promise<void> | undefined {
    if (this.#closing || !this.#applied || !this.#entering) return;
    this.#entered ??= Promise.withResolvers<void>();
    return this.#entered.promise;
  }

  /**
   * The gestures that the core has not turned into events, oldest first. It
   * keeps those that the host had when it closed.
   */
  get unentered(): { event: RenderEvent; view: ViewSubscription }[] {
    return Array.from(this.#unentered, ([event, view]) => ({ event, view }));
  }

  /** Counts a gesture as entering until `run` has ended. */
  #gestureJob(run: Job["run"]): Job["run"] {
    this.#entering++;
    const end = () => {
      this.#entering--;
    };
    return () => {
      let entered: void | Promise<void>;
      try {
        entered = run();
      } catch (error) {
        end();
        throw error;
      }
      if (entered) return entered.finally(end);
      end();
    };
  }

  /** Ends the wait for gestures once none is entering. */
  #checkEntered(): void {
    if (this.#entering) return;
    this.#entered?.resolve();
    this.#entered = undefined;
  }

  /** Releases the session, rendered DOM, listeners, and scheduled work. */
  close(): Promise<void> {
    if (this.#closing) return this.#closing;
    this.#stopRecovery?.();
    this.#handOverTexts();
    for (const { key } of this.#editors) {
      this.#options.unsavedTexts?.release(key);
    }
    this.#textSaved?.resolve();
    this.#textSaved = undefined;
    this.#caughtUp?.resolve(false);
    this.#caughtUp = undefined;
    this.#entered?.resolve();
    this.journalUnsent();
    // Cleanup can dispose the renderer once a synchronous callback returns.
    this.#closing = Promise.resolve().then(() => this.#releaseSession());
    this.#cancelPreview?.();
    this.#cancelSettlement?.();
    this.#settlement?.reject(new Error("Row session closed"));
    this.#settlement = undefined;
    this.#cancelSources("Row session closed");
    this.#queue = [];
    this.#queuedDeliveryBytes = 0;
    this.#queuedEditors = 0;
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
  journalUnsent(): void {
    if (!this.#options.recoverEvents) return;
    for (const bytes of this.#pending.neverSent) {
      this.#options.transport.send(bytes);
    }
  }

  async #releaseSession(): Promise<void> {
    const { releaseCore, onError } = this.#options;
    try {
      this.#subscribed.resolve();
      this.#removeTransportListener();
      this.#cancelTurn?.();
      this.#cancelFrame?.();
      this.#cancelDeadline?.();
      this.#cancelEventRetry?.();
      for (const sub of this.#subscriptions.values()) this.#cancelRequest(sub);
      this.#subscriptions.clear();
      this.#usedSubIds.clear();
      this.#pending.clear();
      for (const press of this.#held.splice(0)) press.end();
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

      const inFlight = this.#inFlight ?? this.#eventValuesReply;
      if (inFlight) {
        // An owned worker can terminate now. A caller-owned core needs its
        // current entry to settle before it can release the session.
        if (!releaseCore) {
          const unsubscribe = () => this.#unsubscribeSession();
          inFlight.then(unsubscribe, unsubscribe).catch((error) => {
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
      reported: (id) => this.#dropEdit(id),
      handsOver: () => this.#handsOver,
      unsaved: (notice) => {
        if (bound.place) {
          this.#options.onUnsavedText?.(notice, bound.place.subId);
        }
      },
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
  #handOverTexts(reloading = false): void {
    for (const bound of this.#editors) {
      if (!this.#keep(bound)) {
        // An edit that the tab cannot keep still needs the build journal.
        if (reloading) continue;
        // The report has all of the text. The next page must not send the
        // part that the tab kept earlier.
        if (bound.kept) this.#options.unsavedTexts?.keep(bound.key);
        bound.editor.close("unavailable");
        this.#retireEditor(bound);
        continue;
      }
      const id = bound.editor.unsaved()?.sent?.id;
      if (!id) continue;
      this.#dropEdit(id);
    }
  }

  #dropEdit(id: string): void {
    this.#pending.drop(id);
    this.#options.dropEvent?.(id);
  }

  /** Leaves only one sender for kept edits before a build stores its journal. */
  prepareReload(): void {
    this.#handOverTexts(true);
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
    this.#left = true;
    this.#stopRecovery?.();
    this.keepTexts(true);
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
    if (this.#left || this.#closing) return;
    this.#stopRecovery ??= unsavedTexts.onRelease?.(() => {
      if (!this.#connected || this.#left || this.#closing) return;
      for (const sub of this.#subscriptions.values()) {
        if (!sub.loading) this.#resumeTexts(sub);
      }
    });
    const { generation } = positions;
    for (const [key, kept] of unsavedTexts.take(view.space, view.instance)) {
      // A path starts in the instance of the subscription that opened it.
      if (kept.place.path.length && kept.place.instance !== view.instance) {
        unsavedTexts.release(key);
        continue;
      }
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
    const sub = place && this.#subscriptions.get(place.subId);
    return !!sub && sub.selected.view === place.view &&
      sub.view.instance === place.instance;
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
   * An editor on the server's drawing waits for the core's first frame, which
   * can replace it. No editor has typed text before it has an address.
   */
  #placeEditors(): void {
    if (this.#drawing || !this.#applied) return;
    const editors = this.#unplaced.filter(({ bound }) =>
      this.#editors.has(bound)
    );
    this.#unplaced = [];
    if (!editors.length) return;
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
    this.#options.entryCounter.count("submit");
    const reply = core.submit(request, 0, "mapping");
    if (reply instanceof Promise) this.#track(reply.then(receive));
    else receive(reply);
  }

  #connectEditor(bound: BoundEditor, place: PaintedPlace): void {
    const { editor, painted } = bound;
    const { view, positions } = this.#subscriptions.get(place.subId) ?? {};
    if (!view) return editor.close("changed");
    bound.generation = positions?.generation ?? bound.generation;
    // The client can name any path that fits on the wire. The server
    // decides which of those paths it can open.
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
    if (!later.size || !this.#checkDeliveryCapacity(bytes, true)) return;
    this.#enqueue(
      async () => {
        for (const [editor, update] of updatesByEditor(this.#editors, later)) {
          if (update.kind === "editorClosed") editor.close(update.reason);
          else if (update.kind !== "presence") await editor.receive(update);
        }
      },
      "editors",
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
    for (const sub of this.#subscriptions.values()) sub.delivered = undefined;
    this.#markShown();
    this.#activations.clear();
    this.#renderer.pendingDisplays.clear();
    this.#startRecovery();
    const interruptedDrain = !connected && this.#drainingDeferredFrame;
    const recovering = this.#recoveringSubs.size > 0 || interruptedDrain;
    this.#recoveringSubs.clear();
    this.#recoveryReplies.clear();
    this.#discardQueuedDeliveries(interruptedDrain);
    for (const sub of this.#subscriptions.values()) {
      if (recovering) {
        this.#recoveringSubs.set(sub.view.subId, sub.view.space);
      }
      // The delay that a server stated ends with its connection.
      this.#cancelRequest(sub, connected);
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
    if (reason !== "positionReset") this.#pending.nextSession();
    const offers = (name: Feature) => welcome?.offers?.includes(name) === true;
    const eventValues = !offers("called-values")
      ? 0
      : offers("unanswered-events")
      ? 3
      : 1;
    if (eventValues !== this.#eventValues) {
      this.#eventValues = eventValues;
      this.#enqueue(() => {
        const control = new FrameWriter();
        control.messageKind(0x48);
        control.u8(eventValues);
        // The core takes messages in order and this reply holds nothing, so the
        // queue goes on. A first drawing then shows before the core has loaded.
        const reply = this.#enter(
          "deliver",
          () => core.deliver(control.finishMessage()),
          () => {
            // For this server the core states again the events that name others.
            if (eventValues === 3) return;
            this.#dirty = true;
            this.#requestPaint();
          },
        );
        if (!reply) return;
        const settled = reply.catch((error) => this.#fail(error)).then(() => {
          if (this.#eventValuesReply === settled) {
            this.#eventValuesReply = undefined;
          }
        });
        this.#eventValuesReply = settled;
      });
    }
    const held = this.#pending.nameOthers(eventValues === 3);
    // The initial subscription belongs to the journal's boot sequence.
    if (this.#recoveryEpoch > 1) {
      // A sequence gap or a position reset keeps the socket session. Only
      // a new socket retires the session ID before any catch-up can arrive.
      if (reason !== "positionReset") {
        this.#enqueue(() => {
          // An in-flight First can establish the session after disconnect.
          if (!this.#subscriptions.size && !this.#sessionId) return;
          return this.#askForValues(undefined, (values) => {
            for (const [subId, sub] of this.#subscriptions) {
              // The last session may have ended before it corrected a view.
              const tab = values.get(subId);
              // A refusal at a limit left no view to ask on this connection.
              if (!tab && !sub.confirmedWindow && sub.sessionValues) continue;
              sub.sessionValues = tab?.values ??
                (sub.sessionValues && new Uint8Array());
              sub.provenance = tab?.provenance;
            }
          });
        });
      }
      this.#recoverJournal(reason !== "positionReset");
    }
    // The journal has started its recovery and sends nothing before its end.
    for (const clientEventId of held) {
      this.#lacking.set(clientEventId, {
        kind: "rejected",
        clientEventId,
        reason: { class: "dependency" },
      });
      this.#outcome({ kind: "busy", clientEventId, retryAfterMs: Infinity });
    }
    this.#enqueue(() => {
      this.#subscribeAgain();
      this.#recoverPending();
      this.#restoringConnection = false;
      return this.#resumeAfterBaseline(this.#recoveryEpoch);
    }, true);
  }

  /**
   * Helper for subscribing again, which asks the core for the values that the
   * tab gave to its own fields. Without a view, the session has ended.
   */
  #askForValues(
    subId: number | undefined,
    accept: (
      values: ReadonlyMap<number, { values: Bytes; provenance: Bytes }>,
    ) => void,
  ) {
    const body = new FrameWriter("payload");
    if (subId !== undefined) body.u32(subId);
    const control = new FrameWriter();
    control.u8(0x47);
    control.blob(body.finish());
    return this.#enter(
      "deliver",
      () => this.#options.core.deliver(control.finish()),
      (payload) => {
        const values = new Map<number, { values: Bytes; provenance: Bytes }>();
        if (payload.length) {
          const read = new FrameReader(payload, "payload");
          read.list(() =>
            values.set(read.u32(), {
              values: read.blob().slice(),
              provenance: read.blob().slice(),
            })
          );
          read.end();
        }
        accept(values);
      },
    );
  }

  /** Ends what the last recovery still waits for. */
  #startRecovery() {
    this.#recoveryEpoch++;
    this.#subscribed.resolve();
    this.#opening.clear();
    this.#subscribed = Promise.withResolvers();
  }

  #subscribeAgain() {
    for (const sub of this.#subscriptions.values()) this.#opening.add(sub);
    if (!this.#opening.size) this.#subscribed.resolve();
    for (const sub of this.#subscriptions.values()) {
      this.#request(sub, "subscribe");
    }
    this.#connectEditors();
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
  #recoverJournal(newSession: boolean) {
    const epoch = this.#recoveryEpoch;
    void this.#options.recoverEvents?.(
      (outcome, problem) => {
        this.#recovered(outcome, problem, true);
      },
      newSession,
      this.#subscribed.promise,
    ).catch((error) => {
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
    this.#answers.add(outcome);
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
    const [query] = await Promise.all([
      outcomeQuery(requestId, event),
      this.#subscribed.promise,
    ]);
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
        if (
          message.kind === "refusal"
            ? message.reason === "refused" && message.code === "unknown"
            : message.state.kind === "unknown"
        ) {
          this.#recovered({ kind: "unknown", clientEventId: id });
          return;
        }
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
    // The journal can settle while this frame waits for another view. Keep
    // the answer with the outcome through any partition of the frame.
    if (message.kind === "frame") {
      for (const outcome of message.outcomes) {
        const id = outcome.clientEventId;
        if (this.#options.awaitingOutcome?.(id) ?? this.#pending.isHeld(id)) {
          this.#answers.add(outcome);
        }
      }
    }
    const live = message.kind === "first" && baselineMode.get(bytes) === "live";
    const response =
      !live && (message.kind === "first" || message.kind === "refusal")
        ? message
        : undefined;
    if (response) {
      // A view can end while its new baseline is still queued.
      const ends = response.kind === "refusal" && response.reason === "busy";
      if (
        !this.#matchesRequest(response) ||
        !ends && this.#recoveryReplies.has(response.subId)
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
        if (sub?.opened === end.requestId) {
          // The pattern can have a new version, whose view the server gives to
          // a new subscription. It refuses that one if the person has lost
          // access, or if the instance is gone.
          this.#request(sub, "subscribe");
          continue;
        }
        if (!sub || sub.request && sub.request.requestId !== end.requestId) {
          continue;
        }
        this.journalUnsent();
        if (!this.#parts.refused(end.subId, end.code)) {
          this.unmount(end.subId);
          this.#options.onSubscriptionRefused?.(
            end.subId,
            "subscribe",
            undefined,
            end.code,
          );
        }
      }
      for (const delta of message.deltas) {
        if (this.#catchUp(delta) && this.#recoveringSubs.has(delta.subId)) {
          this.#recoveryReplies.add(delta.subId);
          this.#awaitingRecoveryAnchor = false;
        }
      }
    }
    if (message.kind === "frame" && this.#awaitingRecoveryAnchor) {
      this.#deferFrame(this.#receiptsOnly(message), deliveryBytes, journaled);
      return;
    }
    const epoch = this.#recoveryEpoch;
    // Partitioning can make a multi-subscription frame look eligible.
    // Only the complete frame on the negotiated connection can opt in.
    const mountReuse = message.kind === "frame" && bytes[5] === 5 &&
      message.deltas.length === 1 &&
      (this.#options.mountReuse === true ||
        this.#options.transport.welcome?.offers?.includes("mount-reuse") ===
          true);
    const isolated = message.kind === "frame" &&
      this.#options.core.deliverAndTick !== undefined &&
      !this.#running && !this.#queue.length && !this.#recoveringSubs.size &&
      !this.#cancelFrame && !this.#tickQueued && !this.#dirty &&
      !message.deltas.some((delta) => delta.requestId !== undefined);
    this.#enqueue(
      () => {
        if (response && !this.#matchesRequest(response)) return;
        // An embedded page owns its notice and teardown.
        if (response?.kind === "refusal" && response.reason === "refused") {
          const sub = this.#subscriptions.get(response.subId);
          if (sub?.view.page !== undefined) {
            if (sub.request?.kind === "window") {
              this.#refusal(response);
            } else if (response.code === "budget") {
              // Remove the drawing locally. The server keeps the subscription
              // number and tells this part when it can ask again.
              const { core, codec } = this.#options;
              const { subId, bound } = response;
              this.#refusal(response);
              return this.#enter(
                "unsubscribe",
                () => core.unsubscribe({ kind: "subscription", subId }),
                (payload) => {
                  this.#apply(codec.decodeChanges(payload));
                  this.#parts.destination(subId);
                  this.#parts.windowNotice(subId, viewRefusalMessage(bound));
                  this.#dirty = true;
                  return this.#resumeAfterBaseline(epoch);
                },
              );
            } else {
              this.#parts.refused(response.subId, response.code);
            }
            return;
          }
        }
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
        const opening = delivery.kind === "first" && !live &&
            this.#subscriptions.get(delivery.subId)?.opened === undefined &&
            !this.#recoveringSubs.size && !this.#deferredFrames.size
          ? delivery.subId
          : undefined;
        return this.#deliver(
          delivery,
          epoch,
          () => {
            if (
              response ||
              delivery.kind === "frame" &&
                delivery.deltas.some((delta) => delta.requestId !== undefined)
            ) return this.#resumeAfterBaseline(epoch, opening);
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
    const covered = new Set<number>();
    for (const delta of message.deltas) {
      const sub = this.#subscriptions.get(delta.subId);
      // A replacement baseline covers deltas for its view up to that point.
      if (!sub) continue;
      if (this.#catchUp(delta)) {
        deltas.push(delta);
        continue;
      }
      if (this.#recoveringSubs.has(delta.subId)) {
        covered.add(delta.subId);
        continue;
      }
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
      // The recovery frame can settle a press while its plain receipt
      // waits for the worker. Only the first reports the commit.
      if (
        outcome.kind === "committed" && this.#answers.has(outcome) &&
        this.#pending.spaceFor(outcome.clientEventId) === undefined
      ) continue;
      const sub = this.#pending.subscriptionOf(outcome.clientEventId);
      if (sub !== undefined && covered.has(sub)) this.#answers.add(outcome);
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
    const answer = delivery.kind === "frame" &&
        delivery.outcomes.some((outcome) => this.#answers.has(outcome))
      ? delivery.outcomes.map((outcome) => this.#answers.has(outcome))
      : undefined;
    const reuse = mountReuse && delivery.kind === "frame" &&
      delivery.deltas.length === 1 && epoch === this.#recoveryEpoch &&
      this.#subscriptions.get(delivery.deltas[0]!.subId)?.policyEpoch === epoch;
    const mode = reuse
      ? answer ? "answerWithMounts" : "mountReuse"
      : answer
      ? "answer"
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
    let drawn: RenderBatch | undefined;
    let passed = input;
    if (ordinal === 1n && delivery.kind === "first" && delivery.changes) {
      try {
        drawn = codec.decodeChanges(delivery.changes);
      } catch {
        // The server can know a command that this page does not. Without the
        // changes the core renders the whole screen itself.
        passed = encodeMessage({ ...delivery, changes: undefined });
        const kept = baselineMode.get(input);
        if (kept) baselineMode.set(passed, kept);
      }
    }
    const fragment = codec.encodeDelivery(passed, ordinal, mode, answer);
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
      return core.deliverAndTick(fragment, now, this.#behind).then(
        ([reply, tick]) => {
          if (this.#closing) return;
          accept(readCoreReply(reply));
          this.#applyTick(readCoreReply(tick));
          return done?.();
        },
      );
    }
    const deliver = () => {
      // Let the worker check the drawing while the host mounts it. The
      // reply still enters the host only after the drawing owns its gestures.
      const reply = core.deliver(fragment);
      if (!drawn || delivery.kind !== "first") return reply;
      try {
        // A press can precede the worker's reply for the page already on screen.
        if (epoch === this.#recoveryEpoch) {
          const seq = this.#renderSequences.get(delivery.rows) ?? delivery.seq;
          this.#shown = new Map(this.#shown).set(delivery.subId, seq);
        }
        this.#apply(drawn);
        this.#drawing = {
          subId: delivery.subId,
          plan: delivery.identifiers.length
            ? firstPlan(new FrameReader(delivery.identifiers, "payload"))
            : undefined,
          replaced: false,
          checks: [],
        };
      } catch (error) {
        // A failed mount ends the session, including any outstanding call.
        if (reply instanceof Promise) reply.catch(() => {});
        throw error;
      }
      return reply;
    };
    return this.#enter("deliver", deliver, (payload) => {
      accept(payload);
      this.#dirty = true;
      return done?.();
    }, delivery.kind === "first" ? { baseline: delivery.subId } : undefined);
  }

  /** Releases a space's deferred frames before scheduling paint or replay. */
  #resumeAfterBaseline(epoch: number, opening?: number): void | Promise<void> {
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
    // A worker tick takes another round trip. Start it as soon as the
    // opening replies have drained so the browser can observe the page's
    // parts on the next frame. A slow part never holds up its siblings.
    if (
      opening !== undefined && this.#options.core.deliverAndTick &&
      !this.#closing
    ) {
      // A tick queued by the frame can sit behind replies for the next
      // screen. Paint the visible parts now. The queued tick will see only
      // work received after this paint.
      const visible = this.#parts.openedOnScreen(opening);
      if (!visible && (this.#tickQueued || this.#queue.length)) {
        return this.#requestPaint();
      }
      for (const sub of this.#subscriptions.values()) {
        if (
          sub.view.page !== undefined && sub.opened === undefined &&
          (!visible || this.#parts.openedOnScreen(sub.view.subId))
        ) {
          return this.#requestPaint();
        }
      }
      return this.#tick();
    }
    this.#requestPaint();
  }

  /** Releases the backlog budget for a deferred frame. */
  #removeDeferredFrame(frame: DeferredFrame): void {
    this.#deferredFrames.delete(frame);
    this.#deferredDeliveryBytes -= frame.deliveryBytes;
  }

  /** The page keeps the receipt of a press even when a baseline replaces
   * its delta during recovery of a sibling view. */
  #coveredByBaseline(message: FrameMessage, subId: number) {
    for (const outcome of message.outcomes) {
      if (this.#pending.subscriptionOf(outcome.clientEventId) === subId) {
        this.#answers.add(outcome);
      }
    }
  }

  /** Discards older deltas covered by a live baseline during sibling recovery. */
  #discardDeferredDeltas(subId: number): void {
    for (const frame of this.#deferredFrames) {
      const { message } = frame;
      const deltas = message.deltas.filter((delta) => delta.subId !== subId);
      if (deltas.length === message.deltas.length) continue;
      this.#coveredByBaseline(message, subId);
      // Any surviving fragment still retains the original delivery buffer.
      if (deltas.length || message.outcomes.length) {
        frame.message = { ...message, deltas };
      } else {
        this.#removeDeferredFrame(frame);
      }
    }
  }

  /** Closes the session if queued and deferred frames exceed the backlog limit. */
  #checkDeliveryCapacity(deliveryBytes: number, editors = false): boolean {
    // A page can open more text streams than the limit on view deliveries.
    const count = this.#queue.length - this.#queuedEditors +
      this.#deferredFrames.size;
    if (
      (editors || count < maxQueuedDeliveries) &&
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
    this.#startRecovery();
    this.#lastSeq = gap.seq;
    this.#awaitingRecoveryAnchor = true;
    this.#restoringConnection = true;
    this.#recoveringSubs.clear();
    this.#recoveryReplies.clear();
    this.#discardQueuedDeliveries();
    if (gap.kind === "frame" && gap.outcomes.length) {
      if (!this.#checkDeliveryCapacity(deliveryBytes)) return;
      this.#deferFrame(this.#receiptsOnly(gap), deliveryBytes);
    }
    for (const sub of this.#subscriptions.values()) {
      this.#recoveringSubs.set(sub.view.subId, sub.view.space);
      this.#cancelRequest(sub, true);
    }
    this.#enqueue(() => {
      this.#subscribeAgain();
      this.#recoverPending();
      this.#restoringConnection = false;
      this.#flushEvents();
    }, true);
    this.#recoverJournal(false);
  }

  /** A replacement baseline can contain these presses. Without their deltas
   * the tab has only their receipts, just as after an outcome query. */
  #receiptsOnly(message: FrameMessage): FrameMessage {
    for (const outcome of message.outcomes) this.#answers.add(outcome);
    return { ...message, deltas: [] };
  }

  /** Discards deliveries from the old epoch and carries replies into recovery. */
  #discardQueuedDeliveries(interruptedDrain = false): void {
    // Replay replaces live commits with their writes. Journal receipts
    // survive until the host applies them after the replacement baseline.
    const outcomesOnly = (
      { message, journaled }: RecoveryFrame,
    ): FrameMessage =>
      this.#receiptsOnly({
        ...message,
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
    this.#queuedEditors = 0;
    this.#cancelEventRetry?.();
    this.#cancelEventRetry = undefined;
  }

  #applyDelivery(message: ViewMessage, epoch: number, live: boolean): void {
    const transport = this.#options.transport;
    const sequence = (projection: Bytes) =>
      this.#renderSequences.get(projection) ?? message.seq;
    let mounts: ReturnType<typeof reviewMounts> | undefined;
    const render = (
      subId: number,
      projection: Bytes,
      previous?: ReviewLabels,
    ) => {
      if (
        !transport.welcome?.interaction ||
        (message.kind !== "frame" && message.kind !== "first")
      ) return;
      const labels = previous ?? new ReviewLabels();
      try {
        labels.apply(projection, message.kind === "frame");
        mounts ??= reviewMounts(message);
        const parts = mounts.get(subId);
        if (parts) labels.mount(parts);
      } catch (error) {
        // Prediction payloads without a confirmed row projection cannot authorize a review.
        if (error instanceof TypeError || error instanceof RangeError) return;
        throw error;
      }
      return {
        seq: sequence(projection),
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
          sub.render = render(message.subId, message.rows);
          if (epoch === this.#recoveryEpoch) {
            sub.delivered = sequence(message.rows);
          }
          for (const check of this.#drawing?.checks ?? []) check();
          this.#renderer.validateReviewPresses();
          sub.positions = message.positions;
          // Only this subscription pins its executable through a reconnect.
          // Other views can disappear while a request is on the wire.
          if (message.identifiers.length) {
            const ids = new FrameReader(message.identifiers, "payload");
            sub.heldPlanHashes = [firstPlan(ids)];
            if (sub.view.page) {
              sub.selected = { subId: message.subId, view: ids.u32() };
            }
          } else sub.heldPlanHashes = this.#heldPlanHashes;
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
          sub.render = render(delta.subId, delta.delta, sub.render?.labels);
          if (epoch === this.#recoveryEpoch) {
            sub.delivered = sequence(delta.delta);
          }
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
        const restored = new Set<Subscription>();
        for (const outcome of message.outcomes) {
          if (outcome.kind === "undisclosed" || outcome.kind === "unknown") {
            this.#renderer.sentTexts.forget(outcome.clientEventId);
          }
          if (outcome.kind !== "committed") continue;
          const { clientEventId: id, positions } = outcome;
          if (outcome.notKept) this.#renderer.pendingEdits.notKept(id);
          this.#renderer.sentTexts.forget(id);
          if (this.#answers.has(outcome)) this.#askedFor.add(id);
          const sub = this.#subscriptions.get(
            this.#pending.subscriptionOf(id) ?? 0,
          );
          if (!sub || sub.view.space !== this.#pending.spaceFor(id)) continue;
          if (
            this.#answers.has(outcome) &&
            message.deltas.some((delta) => delta.subId === sub.view.subId)
          ) {
            restored.add(sub);
          }
          this.#renderer.pendingEdits.committed(
            id,
            () =>
              epoch !== this.#recoveryEpoch || !sub.positions ||
              includes(sub.positions, positions),
          );
        }
        const outcomes = message.outcomes.map((outcome) => {
          const read = this.#pending.read(outcome);
          if (read !== outcome) {
            this.#lacking.set(outcome.clientEventId, outcome);
          }
          return read;
        });
        const reloads = this.#pending.settle(outcomes, this.#clock.now());
        this.#clearInactiveDisplays();
        this.#reloadPlans(reloads);
        // A server-computed view opened before the answer arrived. Restate
        // the tab's final fields, including anything the person typed later.
        for (const sub of restored) {
          if (epoch === this.#recoveryEpoch) {
            sub.needsValues = true;
            this.#syncWindow(sub);
          }
        }
        for (const reply of outcomes) this.#outcome(reply);
        break;
      }
      case "refusal":
        if (epoch === this.#recoveryEpoch) this.#refusal(message);
        break;
      case "stream":
        break;
    }
  }

  /** Tells everything that waits for the answer to one event. */
  #outcome(reply: EventOutcome): void {
    if (reply.kind !== "busy") this.#lacking.delete(reply.clientEventId);
    if (this.#pressed?.id === reply.clientEventId) {
      // A committed press did what the person asked for. A refusal
      // or a server fault has a message of its own.
      this.#pressed.told = reply.kind === "committed" ||
        reply.kind === "refused" || reply.kind === "rejected" ||
        reply.kind === "fault" || reply.kind === "unknown";
    }
    const origin = this.#activations.get(reply.clientEventId);
    if (reply.kind !== "busy") this.#activations.delete(reply.clientEventId);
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
    if (this.#opening.delete(sub) && !this.#opening.size) {
      this.#subscribed.resolve();
    }
    this.#options.renderer?.guests?.resume();
    sub.sessionValues = undefined;
    sub.provenance = undefined;
    this.#renderer.validateReviewPresses();
    const subId = sub.view.subId;
    for (const [space, waiting] of this.#reloadingSpaces) {
      if (waiting.delete(subId) && waiting.size === 0) {
        this.#reloadingSpaces.delete(space);
      }
    }
    if (this.#recoveringSubs.delete(subId) && !this.#recoveringSubs.size) {
      this.#awaitingRecoveryAnchor = false;
      this.#renderer.validateReviewPresses();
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

  /** Names only the plan of the page that owns this place. */
  #partPlans(sub: Subscription): readonly string[] {
    const drawing = this.#drawing;
    if (
      !drawing?.plan || !this.#parts.belongsTo(sub.view.subId, drawing.subId)
    ) {
      return [];
    }
    const page = this.#subscriptions.get(drawing.subId);
    // The core processes the page before the part. Removing the drawing
    // cancels its places and their outstanding requests together.
    return page?.view.space === sub.view.space && this.#awaitsCore(page)
      ? [drawing.plan]
      : [];
  }

  #request(sub: Subscription, kind: Request["kind"], notBefore?: number): void {
    const subId = sub.view.subId;
    if (this.#closing || !this.#subscriptions.has(subId)) return;
    const retryAt = notBefore ?? (kind === "subscribe" &&
        (this.#restoringConnection || this.#recoveringSubs.has(subId))
      ? sub.retryAt
      : undefined);
    this.#cancelRequest(sub);
    if (kind === "subscribe") {
      sub.opened = undefined;
      sub.refusal = undefined;
    }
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
        heldPlanHashes: sub.heldPlanHashes ??
          (sub.view.page ? this.#partPlans(sub) : this.#heldPlanHashes),
        sessionValues: sub.sessionValues,
        // Values that the core did not return have none.
        provenance: sub.sessionValues?.length ? sub.provenance : undefined,
      }
      : { kind, requestId, subId, window };
    sub.request = request;
    this.#setLoading(sub, true);
    if (sub.request !== request) return;
    if (retryAt !== undefined && retryAt > this.#clock.now()) {
      this.#scheduleRequestRetry(sub, request, retryAt);
    } else {
      this.#sendRequest(sub, request);
    }
  }

  /**
   * Helper for sending requests. A view that subscribes again on the same
   * connection brings the values that the tab gave to its fields until now,
   * because the views of a new version start without them.
   */
  #sendRequest(sub: Subscription, request: Request): void {
    const { subId } = sub.view;
    if (
      request.kind !== "subscribe" ||
      // After a limit the view is gone. The last subscribe carries the
      // values it could send before the refusal.
      !sub.confirmedWindow ||
      !request.positions && !request.sessionValues ||
      this.#restoringConnection || this.#recoveringSubs.has(subId)
    ) {
      this.#send(request);
      return;
    }
    this.#enqueue(() => {
      if (sub.request !== request) return;
      return this.#askForValues(subId, (values) => {
        if (sub.request !== request) return;
        // The last request may have named values that a press has sent since.
        const tab = values.get(subId);
        const sessionValues = tab?.values ??
          (request.sessionValues && new Uint8Array());
        if (sessionValues) {
          sub.request = {
            ...request,
            positions: undefined,
            sessionValues,
            provenance: sessionValues.length ? tab?.provenance : undefined,
          };
        }
        this.#send(sub.request);
      });
    });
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
      const bound = message.code === "budget" ? message.bound : undefined;
      const text = viewRefusalMessage(bound, message.code);
      if (request.kind === "subscribe") {
        // The core has removed the view. If the server named a limit, it sends
        // `busy` for this request when the data may be within it again
        // (CLIENT-25), and the next `first` draws the view anew.
        sub.refusal = text;
        if (bound) sub.opened = request.requestId;
        this.#presence?.remove(message.subId);
        sub.positions = undefined;
        sub.heldPlanHashes = undefined;
        sub.needsValues = false;
        sub.confirmedWindow = undefined;
        this.journalUnsent();
        this.#pending.retire(message.subId);
        this.#dropHeld(message.subId);
        this.#renderer.sentTexts.retire(message.subId);
        this.#clearInactiveDisplays();
        this.#finishBaseline(sub);
        if (bound) {
          sub.sessionValues = request.sessionValues;
          sub.provenance = request.provenance;
        }
      }
      this.#setLoading(sub, false);
      if (request.kind === "subscribe" && sub.view.page !== undefined) return;
      if (
        request.kind !== "window" || !this.#parts.windowNotice(
          message.subId,
          message.code ? text : "Could not show the requested rows.",
        )
      ) {
        this.#options.onSubscriptionRefused?.(
          message.subId,
          request.kind,
          bound,
          message.code,
        );
      }
      if (
        request.kind === "window" &&
        (request.window !== sub.window || sub.needsValues)
      ) {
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
      this.#sendRequest(sub, request);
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
    this.#parts.windowNotice(sub.view.subId);
    sub.confirmedWindow = sub.request?.window;
    if (sub.request?.kind === "subscribe") sub.opened = sub.request.requestId;
    this.#cancelRequest(sub);
    this.#syncWindow(sub);
  }

  /** Completes a request before sending a deferred change of values or window. */
  #syncWindow(sub: Subscription): void {
    if (sub.request || !sub.confirmedWindow) return;
    if (sub.needsValues && !this.#recoveringSubs.size) {
      sub.needsValues = false;
      this.#request(sub, "subscribe");
      return;
    }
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
      (bytes, independentOf, unanswered) =>
        this.#options.transport.send(
          bytes,
          undefined,
          independentOf,
          unanswered,
        ),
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
    return this.#enter(
      "tick",
      () => core.tick(now, this.#behind),
      (payload) => {
        this.#applyTick(payload);
      },
    );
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
    const drawing = this.#drawing;
    this.#drawing = undefined;
    const [change] = batch.changes;
    // No view has the instance 0. The core names it to replace the page.
    if (drawing && change?.kind === "Unmount" && change.instance === 0) {
      drawing.replaced = true;
      this.#renderer.clear();
      this.#apply({ ...batch, changes: batch.changes.slice(1) });
      this.#options.onRedrawn?.();
    } else this.#apply(batch);
    this.#askedFor.clear();
    this.#markShown();
    this.#options.onTick?.(batch.changes.length);
  }

  /** Records that the page shows all that the core has. */
  #markShown(): void {
    const shown = new Map<number, bigint>();
    for (const [subId, { delivered }] of this.#subscriptions) {
      if (delivered !== undefined) shown.set(subId, delivered);
    }
    this.#shown = shown;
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
        const lacking = this.#lacking.get(change.event);
        if (lacking) this.#outcome(lacking);
        this.#cancel(change.event);
      }
      if (change.kind === "Restated") {
        this.#lacking.delete(change.event.clientEventId);
        if (this.#pending.restate(change.event)) {
          this.#options.onRestated?.(change.event);
          this.#flushEvents();
        }
      }
      if (change.kind === "Unreturned" && this.#askedFor.delete(change.event)) {
        this.#options.onUnreturned?.();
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
    for (const id of this.#insertionsBeforeEvent.keys()) {
      if (!waits(id)) this.#insertionsBeforeEvent.delete(id);
    }
  }

  #cancel(id: string): void {
    this.#activations.delete(id);
    this.#pending.cancel(id);
    this.#renderer.pendingEdits.failed(id);
    this.#renderer.sentTexts.failed(id);
    this.#clearInactiveDisplays();
    if (!this.#deliveringOutcomes.some((reply) => reply.clientEventId === id)) {
      this.#guestCalls.get(id)?.({ kind: "fault" });
    }
  }

  #enter(
    entry: CoreEntry,
    call: () => CoreReply,
    accept: (payload: Bytes) => void | Promise<void>,
    mode?: "preview" | { baseline: number },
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
        // A refused baseline did not advance the core's delivery number.
        if (
          mode && error instanceof Error && error.cause === "limit_exceeded" &&
          this.#parts.refused(mode.baseline, "budget", error.message)
        ) return;
        throw error;
      }
      return accept(payload);
    };
    if (result instanceof Promise) return result.then(receive);
    return receive(result);
  }

  #enqueue(
    run: Job["run"],
    connectionScoped: Job["connectionScoped"] = false,
    deliveryBytes = 0,
    recoveryFrame?: RecoveryFrame,
    isolated = false,
  ): void {
    if (this.#closing) return;
    this.#cancelSettlement?.();
    this.#cancelSettlement = undefined;
    if (connectionScoped === "editors") this.#queuedEditors++;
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
      if (job.connectionScoped === "editors") this.#queuedEditors--;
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
            this.#checkEntered();
            this.#drain();
          });
          return;
        }
      } catch (error) {
        this.#fail(error);
      }
      this.#settleEdits();
      this.#takeWaiting();
      this.#checkEntered();
    }
    this.#running = false;
    this.#prepareIfIdle();
    this.#checkSettlement();
  }

  /** Whether an earlier press still keeps back the one that waits. */
  #open(wait: GestureWait): boolean {
    return wait.earlier.some((id) =>
      this.#pending.spaceFor(id) !== undefined ||
      this.#held.some((press) => press.wait.id === id)
    );
  }

  /** Ends the presses of a view that is gone. */
  #dropHeld(subId: number): void {
    const gone = this.#held.filter(({ wait }) => wait.subId === subId);
    this.#held = this.#held.filter((press) => !gone.includes(press));
    for (const press of gone) press.end();
  }

  /**
   * Takes the gestures that waited, before those that came after them. Returns
   * whether there were any.
   */
  #takeWaiting(): boolean {
    const answered = this.#held.filter((press) =>
      !press.taken && !this.#open(press.wait)
    );
    for (const press of answered) press.taken = true;
    const ready = [...answered, ...this.#line.release()].map(({ run }) => ({
      run: this.#gestureJob(run),
      connectionScoped: false,
      deliveryBytes: 0,
    }));
    if (ready.length) this.#queue = [...ready, ...this.#queue];
    return ready.length > 0;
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
        wait.reject(new Error(sub.refusal ?? viewRefusalMessage()));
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
