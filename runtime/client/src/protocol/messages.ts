/**
 * The routing envelope for the compiled-row session protocol. String
 * identifiers and plan hashes are lowercase hex keys for raw bytes.
 */

import type { Bytes, Session } from "./binary.ts";
import type {
  EditorDeliveries,
  EditorDelivery,
  EditorRequest,
} from "./collaborative.ts";
import type { Bound, Outcome, Response } from "./outcome.ts";

/**
 * The generation of the space, and two numbers that say nothing: the server sends
 * the same one every time (CLIENT-15).
 */
export interface Positions {
  readonly space: bigint;
  readonly generation?: bigint;
  readonly user?: bigint;
}

/** An opaque seek cursor and the number of rows requested. */
export interface ViewWindow {
  readonly cursor: Bytes;
  readonly count: number;
}

/** Requests a view and supplies the state available for a resumed delivery. */
export interface SubscribeMessage extends Session {
  readonly branch?: bigint;
  readonly kind: "subscribe";
  readonly subId: number;
  readonly requestId: number;
  readonly space: string;
  readonly instance?: string;
  /** Asks the server to choose the presentation at view zero (CLIENT-41). */
  readonly page?: "public" | "private";

  readonly view: number;
  readonly parameters: Bytes;
  readonly window: ViewWindow;
  readonly heldPlanHashes: readonly string[];
  readonly positions?: Positions;
  readonly includeChanges: boolean;
  /** Ends demand after the first durable baseline. */
  readonly once?: boolean;
  /** Requests an exported row projection even on an engine session. */
  readonly rows?: boolean;
  /** Permanent field identifiers of the exported row. */
  readonly projection?: readonly number[];
  /**
   * The tab's values of the fields that the view reads, encoded as in an event.
   * A new session starts without them (CLIENT-7).
   */
  readonly sessionValues?: Bytes;
  /** What the core states about the origin of `sessionValues`. */
  readonly provenance?: Bytes;
}

/** Moves a subscription's window. */
export interface WindowMessage extends Session {
  readonly kind: "window";
  readonly subId: number;
  readonly requestId: number;
  readonly window: ViewWindow;
}

/** Releases one subscription on the server. */
export interface UnsubscribeMessage extends Session {
  readonly kind: "unsubscribe";
  readonly subId: number;
}

/** One core-produced event and its stable retry identity. */
export interface EventMessage extends Session {
  readonly branch?: bigint;
  readonly kind: "event";
  readonly clientEventId: string;
  readonly space: string;
  readonly instance: string;

  /** Executable that supplied the gesture binding. */
  readonly planHash?: string;

  readonly handler: number;
  /** Core-assigned creation time retained unchanged across retries. */
  readonly createdAtMs: number;
  readonly owningRow?: Bytes;
  readonly arguments: Bytes;
  readonly sessionValues: Bytes;
  readonly dependencies: readonly string[];
  readonly evidence?: Bytes;
  /**
   * What the core states about the control and the origin of the values. Only
   * the core and the server read it. It starts with the number of the delivery
   * that the page showed.
   */
  readonly statement?: Bytes;
}

/** One event's outcome, carried in the same frame as its confirmed effects. */
export type EventOutcome = { readonly clientEventId: string } & Response;

/** A subscription delta, which can be empty. */
export interface SubscriptionDelta {
  readonly subId: number;
  /** Correlation for a window reply, when this delta answers one. */
  readonly requestId?: number;
  readonly positions: Positions;
  readonly delta: Bytes;
}

interface DeliveryDictionaries extends Session {
  readonly plans: Bytes;
  readonly identifiers: Bytes;
  readonly labels: Bytes;
}

/** A first or resumed delivery for a subscription. */
export interface FirstMessage extends DeliveryDictionaries {
  readonly kind: "first";
  readonly seq: bigint;
  readonly subId: number;
  readonly requestId: number;
  readonly positions: Positions;
  readonly rows: Bytes;
  readonly supportRows: Bytes;
  readonly changes?: Bytes;
}

/** Confirmed updates released together for one session. */
export interface FrameMessage extends DeliveryDictionaries {
  readonly kind: "frame";
  readonly seq: bigint;
  /** Generation on batches without any surviving deltas. */
  readonly generation?: bigint;

  /** Subscriptions closed by this batch before any later delivery. */
  readonly refusals?: readonly {
    readonly subId: number;
    readonly requestId: number;
    readonly code: "not-found";
  }[];

  readonly deltas: readonly SubscriptionDelta[];
  readonly outcomes: readonly EventOutcome[];
}

/** A uniform refusal or a request to retry the subscription operation. */
export type RefusalMessage =
  & Session
  & {
    readonly kind: "refusal";
    readonly seq: bigint;
    readonly subId: number;
    readonly requestId: number;
  }
  & (
    | {
      readonly reason: "refused";
      /** Distinguishes a missing instance, a plan that cannot run, an unsupported request, a page without a view and a reason that this client does not know. */
      readonly code?:
        | "not-found"
        | "unavailable"
        | "not-supported"
        | "no-view"
        | "unknown";
    }
    | {
      readonly reason: "refused";
      readonly code: "budget";
      readonly bound: Bound;
    }
    | { readonly reason: "busy"; readonly retryAfterMs: number }
  );

/** A display-only text update addressed to an opaque core hole reference. */
export interface StreamMessage extends Session {
  readonly kind: "stream";
  readonly seq: bigint;
  readonly subId: number;
  readonly hole: Bytes;
  readonly text: string;
}

/** Exact module and lock bytes, indexed by relative path (PLAN-91). */
export interface SourceBundle {
  readonly entry: string;
  readonly modules: ReadonlyMap<string, Bytes>;
  readonly lock?: Bytes;
}

/** Compiler policy for the bundle's declaration identifiers. */
export type LockMode = "check" | "init" | "update";

/** Guard against the durable state at installation time. */
export type SaveCondition =
  | { readonly kind: "first" }
  | { readonly kind: "expectedRevision"; readonly revision: bigint }
  | { readonly kind: "expectedPlan"; readonly planHash: string };

/** A preview or rehearsal, including changes on a refused upgrade. */
export interface SaveReport {
  readonly planHash?: string;
  readonly refusal?: string;
  readonly changes: readonly string[];
}

/** A request to compile and install a bundle in one space. */
export interface SavePattern extends Session {
  /** Original installation time carried to the signer across retries. */
  readonly createdAtMs?: bigint;

  readonly branch?: bigint;
  readonly condition?: SaveCondition;

  /** A missing destination retires the declaration. Requires lock-edits. */
  readonly edits?: readonly {
    readonly section: string;
    readonly name: string;
    readonly renameTo?: string;
  }[];

  readonly check?: boolean;
  readonly clientEventId?: string;
  readonly kind: "save";
  readonly requestId: number;
  readonly space: string;
  readonly bundle: SourceBundle;
  readonly lockMode: LockMode;
  readonly expectedPlanHash?: string;
}

/** A request for the source of one plan in one space. */
export interface FetchSource extends Session {
  readonly kind: "source";
  readonly requestId: number;
  readonly space: string;
  readonly planHash: string;
}

/** Compiler diagnostic with a one-based line and UTF-16 column. */
export interface SourceDiagnostic {
  readonly file: string;
  readonly line: number;
  readonly column: number;
  readonly rule: string;
  readonly severity: "error" | "notice";
  readonly message: string;
}

/** The install outcome or the reason compilation did not reach admission. */
export type SaveResult =
  | {
    readonly kind: "accepted";
    readonly outcome: Outcome & { readonly requestId: number };
    readonly planHash: string;
    readonly subPlanHashes: readonly string[];
    readonly lock: Bytes;
    readonly diagnostics: readonly SourceDiagnostic[];
  }
  | {
    readonly kind: "rejected";
    readonly diagnostics: readonly SourceDiagnostic[];
  }
  | { readonly kind: "busy"; readonly retryAfterMs: number }
  | {
    readonly kind: "mismatch";
    readonly expectedPlanHash: string;
    readonly planHash: string;
    readonly compilerVersion: string;
  }
  | { readonly kind: "refused" }
  | { readonly kind: "fault" };

/** A sequenced response to a save. */
export interface SavePatternResult extends Session {
  readonly revision?: bigint;
  readonly bundleId?: string;
  readonly check?: boolean;
  readonly clientEventId?: string;
  readonly report?: SaveReport;
  readonly guests?: readonly string[];

  /** Notices from a successful preview. An install carries its own diagnostics. */
  readonly checkNotices?: readonly SourceDiagnostic[];

  readonly kind: "saved";
  readonly seq: bigint;
  readonly requestId: number;
  readonly result: SaveResult;
}

/** One installation in succession order, starting with the original plan. */
export interface Installation {
  /** Installed executable identity. */
  readonly planHash: string;

  /** Source identity independent of the signer. */
  readonly bundleHash: string;

  /** Whether this installation shares its predecessor's source. */
  readonly sameBundle: boolean;
}

/** Only a permitted read distinguishes a plan without source (LABEL-96). */
export type SourceResult =
  & { readonly planHash: string }
  & (
    | (SourceBundle & {
      readonly kind: "found";
      readonly bundleHash: string;
      readonly compilerVersion: string;
      readonly declaration?: {
        readonly module: string;
        readonly export: string;
      };
      readonly debug?: Bytes;

      /** Complete installation sequence on upgraded source replies. */
      readonly history?: readonly Installation[];
    })
    | { readonly kind: "no-source" }
    | { readonly kind: "refused"; readonly reason: "refused" }
  );

/** A sequenced response to a source request. */
export interface SourceReply extends Session {
  readonly revision?: bigint;
  readonly kind: "bundle";
  readonly seq: bigint;
  readonly requestId: number;
  readonly result: SourceResult;
}

/** Messages carried from the client to its authenticated server. */
export type KnownClientMessage =
  | (Session & {
    readonly kind: "designateRoot";
    readonly clientEventId: string;
    readonly space: string;
    readonly instance?: string;
  })
  | SubscribeMessage
  | WindowMessage
  | UnsubscribeMessage
  | EventMessage
  | SavePattern
  | FetchSource
  | EditorRequest;

/** Server messages that enter the browser core. */
export type ViewMessage =
  | FirstMessage
  | FrameMessage
  | RefusalMessage
  | StreamMessage;

/** Messages carried from the server to its authenticated client. */
export type KnownServerMessage =
  | ViewMessage
  | SavePatternResult
  | SourceReply
  | EditorDelivery
  | EditorDeliveries;

/** A length-checked envelope whose body the receiver skips. */
export interface UnknownMessage {
  /** Local decode result for an unrecognized wire kind. */
  readonly kind: "unknown";

  /** The original kind byte. */
  readonly tag: number;
}

/** Result of decoding a client frame, including a kind to skip. */
export type ClientMessage = KnownClientMessage | UnknownMessage;

/** Result of decoding a server frame, including a kind to skip. */
export type ServerMessage = KnownServerMessage | UnknownMessage;

/** Messages the session encoder can send in either direction. */
export type RowMessage = KnownClientMessage | KnownServerMessage;

/** Read-only lookup scoped to the acting principal and invocation target. */
export interface OutcomeQuery extends Session {
  readonly kind: "outcome";
  readonly requestId: number;
  readonly space: string;

  /** SHA-256 of the instance, little-endian handler and optional owner. */
  readonly target: string;

  readonly clientEventId: string;
}

/** A missing record is conclusive only within the window and across a complete journal. */
export type SettledState =
  | {
    readonly kind: "found";
    readonly outcome: Outcome & { readonly clientEventId: string };
  }
  | { readonly kind: "admitted" }
  /** An answer that this client does not know (CONN-28). */
  | { readonly kind: "unknown" }
  | {
    readonly kind: "not-recorded";
    readonly trimmedBeforeMs: bigint;
    readonly generation?: bigint;
    readonly journalGapGen?: bigint;
  };

/** Query reply in the session's shared delivery sequence. */
export interface Settled extends Session {
  readonly kind: "settled";
  readonly seq: bigint;
  readonly requestId: number;
  readonly state: SettledState;
}
