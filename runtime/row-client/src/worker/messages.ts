/** Transferred browser-core requests and replies for the dedicated worker. */

import type { Bytes } from "../protocol/mod.ts";
import type { UnsubscribeTarget } from "./core-bridge.ts";

type Call =
  | { readonly entry: "deliver"; readonly bytes: Bytes }
  | { readonly entry: "submit"; readonly bytes: Bytes; readonly nowMs: number }
  | { readonly entry: "tick"; readonly nowMs: number }
  | { readonly entry: "unsubscribe"; readonly target: UnsubscribeTarget };

/** A call to one of the worker's browser entry points. */
export type WorkerCall = Call & { readonly id: number };

/** Loads a browser core or enters it once. */
export type WorkerRequest =
  | { readonly source: string | WebAssembly.Module | Bytes }
  | WorkerCall;

/** A transferred reply or a fatal worker failure. */
export type WorkerReply =
  | { readonly ready: true }
  | { readonly id: number; readonly bytes: Bytes }
  | { readonly failed: true };
