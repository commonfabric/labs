/** The authoring imports for the compiled row language. */

import type { WriteAuthorizedBy } from "@commonfabric/api/cfc-authoring";

export type * from "@commonfabric/api/cfc-authoring";

/** Requires a reviewed event binding of the named handler. */
export type TrustedActionWrite<T, Handler> = WriteAuthorizedBy<T, Handler>;
export {
  cfcAtom,
  cfcPattern,
  exchangeRule,
  exchangeRules,
  THIS_POLICY,
  v,
} from "@commonfabric/api/cfc-authoring";

/**
 * Declares that a handler accepts events from principals with the `sender`
 * role. Use only as the outermost event type in `handler<AdmitsSender<T>, S>`.
 * The handler receives `T` with its fields and labels unchanged.
 */
export type AdmitsSender<T> = T;

/** Requires the acting principal to own the space when sending this event. */
export type RequiresOwner<T> = T;

export type { Profile } from "../guest/contract.ts";
export * from "./authoring.ts";
export type { JSX } from "./jsx-runtime.ts";
export {
  embed,
  type EmbeddingRequest,
  type EmbeddingResult,
  nearest,
  type NearestOptions,
  type NearestResult,
  type SearchSpan,
  searchText,
  type TextSearchOptions,
  type TextSearchResult,
  toVector,
  type Vector,
} from "./search.ts";
