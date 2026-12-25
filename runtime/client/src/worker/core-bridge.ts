/** The host-facing browser-core entry points and external instrumentation. */

import type { Bytes } from "../protocol/mod.ts";

/** The scope released by one core unsubscribe entry. Session IDs are hex keys. */
export type UnsubscribeTarget =
  | { readonly kind: "subscription"; readonly subId: number }
  | { readonly kind: "session"; readonly sessionId: string };

/** A reply available inline or after crossing the worker boundary. */
export type CoreReply = Bytes | Promise<Bytes>;

/** Four batched browser entries, each with one owned reply buffer. */
export interface CoreBridge {
  /** Delivers the complete server message in one entry. */
  deliver(buffer: Bytes): CoreReply;

  /** Runs both entries in order in a single worker exchange. */
  deliverAndTick?(
    buffer: Bytes,
    nowMs: number,
    behind?: number,
  ): Promise<[Bytes, Bytes]>;

  /** The bridge implements read-only preparation of reviewed gestures. */
  canPrepare?(): boolean;

  /**
   * Submits or previews a timed gesture, or maps a stateless edit. A worker
   * bridge calls `dispatched` synchronously after posting the request.
   */
  submit(
    buffer: Bytes,
    nowMs: number,
    mode?: "mapping" | "prepare",
    dispatched?: () => void,
  ): CoreReply;

  /**
   * Flushes released changes with the host's current time in milliseconds.
   * `behind` says how many pages old the oldest gesture is that still waits.
   */
  tick(nowMs: number, behind?: number): CoreReply;

  /** Releases one subscription or session. */
  unsubscribe(target: UnsubscribeTarget): CoreReply;
}

/** A core entry observed at the host call site. */
export type CoreEntry = Exclude<
  keyof CoreBridge,
  "deliverAndTick" | "canPrepare"
>;

/** Caller-owned instrumentation for counting browser core entries. */
export interface EntryCounter {
  /** Counts an attempted entry before control passes to the bridge. */
  count(entry: CoreEntry): void;
}
