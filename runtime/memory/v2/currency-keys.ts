/**
 * The vocabulary of the currency index
 * (docs/specs/server-side-execution/serving-loop.md §3b), its scope keys and
 * the root fields it decides a write to by path, kept apart from the index
 * so that a serving runtime, which names slices and instances without
 * holding a store, can import it without the store's engine.
 */

import { identityOfScopeKey, resolveScopeKey, scopeOfScopeKey } from "../v2.ts";

/** The slice every recorded piece has, and the scope key of a shared instance. */
export const SPACE_SLICE = "space";

/**
 * The scope key of a read whose instance the recording loop could not name.
 * A change to any instance of the document is ahead of such a read.
 */
export const ANY_INSTANCE = "*";

/**
 * The root fields of a document that hold a record about its piece which no
 * start and no computation reads to decide what the piece computes or
 * writes. A write inside one of them is ahead of a row of the currency index
 * only where the row names a path in it, where a write to any other root
 * field but `value` is ahead of every row (serving-loop.md §3b).
 */
export const CURRENCY_RECORD_ONLY_FIELDS = ["pieceReconciliation"] as const;

/** A root field `CURRENCY_RECORD_ONLY_FIELDS` names. */
export type CurrencyRecordOnlyField =
  typeof CURRENCY_RECORD_ONLY_FIELDS[number];

/**
 * `key` and each broader scope key an instance at `key` is resolved under,
 * narrowest first: a session's key, its user's, and the space.
 */
export const sliceChain = (key: string): string[] => {
  if (key === SPACE_SLICE) return [SPACE_SLICE];
  if (scopeOfScopeKey(key) !== "session") return [key, SPACE_SLICE];
  const identity = identityOfScopeKey(key);
  return identity === undefined
    ? [key, SPACE_SLICE]
    : [key, resolveScopeKey("user", identity), SPACE_SLICE];
};
