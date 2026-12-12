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

  /** Submits one gesture with the host's current time in milliseconds. */
  submit(buffer: Bytes, nowMs: number): CoreReply;

  /** Flushes released changes with the host's current time in milliseconds. */
  tick(nowMs: number): CoreReply;

  /** Releases one subscription or session. */
  unsubscribe(target: UnsubscribeTarget): CoreReply;
}

/** A core entry observed at the host call site. */
export type CoreEntry = keyof CoreBridge;

/** Caller-owned instrumentation for counting browser core entries. */
export interface EntryCounter {
  /** Counts an attempted entry before control passes to the bridge. */
  count(entry: CoreEntry): void;
}
