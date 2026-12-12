/**
 * The routing envelope for the compiled-row session protocol. String
 * identifiers and plan hashes are lowercase hex keys for raw bytes.
 */

import type { Bytes } from "./binary.ts";

/** Confirmed positions in the space and the viewer's optional user partition. */
export interface Positions {
  readonly space: bigint;
  readonly user?: bigint;
}

/** An opaque seek cursor and the number of rows requested. */
export interface ViewWindow {
  readonly cursor: Bytes;
  readonly count: number;
}

/** Requests a view and supplies the state available for a resumed delivery. */
export interface SubscribeMessage {
  readonly kind: "subscribe";
  readonly subId: number;
  readonly requestId: number;
  readonly space: string;
  readonly instance: string;
  readonly view: number;
  readonly parameters: Bytes;
  readonly window: ViewWindow;
  readonly heldPlanHashes: readonly string[];
  readonly positions?: Positions;
  readonly includeChanges: boolean;
}

/** Moves a subscription's window. */
export interface WindowMessage {
  readonly kind: "window";
  readonly subId: number;
  readonly requestId: number;
  readonly window: ViewWindow;
}

/** Releases one subscription on the server. */
export interface UnsubscribeMessage {
  readonly kind: "unsubscribe";
  readonly subId: number;
}

/** One core-produced event and its stable retry identity. */
export interface EventMessage {
  readonly kind: "event";
  readonly clientEventId: string;
  readonly space: string;
  readonly instance: string;
  readonly verb: number;
  /** Core-assigned creation time retained unchanged across retries. */
  readonly createdAtMs: number;
  readonly owningRow?: Bytes;
  readonly arguments: Bytes;
  readonly sessionValues: Bytes;
  readonly dependencies: readonly string[];
  readonly evidence?: Bytes;
}

/** One event's outcome, carried in the same frame as its confirmed effects. */
export type EventOutcome =
  & { readonly clientEventId: string }
  & (
    | { readonly kind: "committed"; readonly allocations: Bytes }
    | { readonly kind: "refused"; readonly reason: string }
    | { readonly kind: "fault" }
    | { readonly kind: "busy"; readonly retryAfterMs: number }
    | { readonly kind: "plan-changed" }
  );

/** A subscription delta, or a position advance with an empty delta. */
export interface SubscriptionDelta {
  readonly subId: number;
  /** Correlation for a window reply, when this delta answers one. */
  readonly requestId?: number;
  readonly positions: Positions;
  readonly delta: Bytes;
}

interface DeliveryDictionaries {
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
  readonly deltas: readonly SubscriptionDelta[];
  readonly outcomes: readonly EventOutcome[];
}

/** A uniform refusal or a request to retry the subscription operation. */
export type RefusalMessage =
  & {
    readonly kind: "refusal";
    readonly seq: bigint;
    readonly subId: number;
    readonly requestId: number;
  }
  & (
    | { readonly reason: "refused" }
    | { readonly reason: "busy"; readonly retryAfterMs: number }
  );

/** A display-only text update addressed to an opaque core hole reference. */
export interface StreamMessage {
  readonly kind: "stream";
  readonly seq: bigint;
  readonly subId: number;
  readonly hole: Bytes;
  readonly text: string;
}

/** Messages carried from the client to its authenticated server. */
export type ClientMessage =
  | SubscribeMessage
  | WindowMessage
  | UnsubscribeMessage
  | EventMessage;

/** Messages carried from the server to its authenticated client. */
export type ServerMessage =
  | FirstMessage
  | FrameMessage
  | RefusalMessage
  | StreamMessage;

/** The two directions of the compiled-row session protocol. */
export type RowMessage = ClientMessage | ServerMessage;
