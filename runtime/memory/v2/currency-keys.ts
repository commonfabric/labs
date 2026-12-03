/**
 * The vocabulary of the currency index
 * (docs/specs/server-side-execution/serving-loop.md §3b), its scope keys and
 * the root fields it decides a write to by path, kept apart from the index
 * so that a serving runtime, which names slices and instances without
 * holding a store, can import it without the store's engine.
 */

import { identityOfScopeKey, resolveScopeKey, scopeOfScopeKey } from "../v2.ts";
import { encodePointer } from "./path.ts";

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
 * that names paths only where the row names a path in it, or where the row
 * read the document's root shallow and the write created the field. A row
 * that names no paths covers the whole document, and a write to any other
 * root field but `value` is ahead of every row (serving-loop.md §3b).
 */
export const CURRENCY_RECORD_ONLY_FIELDS = ["pieceReconciliation"] as const;

/** A root field `CURRENCY_RECORD_ONLY_FIELDS` names. */
export type CurrencyRecordOnlyField =
  typeof CURRENCY_RECORD_ONLY_FIELDS[number];

/**
 * The most components of a path the currency index holds: the name of a
 * root field. A longer path is cut to its first components and read deep,
 * which covers every write the longer path is sensitive to.
 */
export const CURRENCY_PATH_DEPTH = 1;

/** Adds one path at the depth the currency index holds, keyed by its pointer. */
export const addCurrencyPath = (
  paths: Map<string, string[]>,
  path: readonly string[],
): void => {
  const head = path.slice(0, CURRENCY_PATH_DEPTH);
  paths.set(encodePointer(head), head);
};

/**
 * `paths`, each read deep, cut to `CURRENCY_PATH_DEPTH` components, each
 * once.
 */
export const cutCurrencyPaths = (
  paths: readonly (readonly string[])[],
): string[][] => {
  const cut = new Map<string, string[]>();
  for (const path of paths) addCurrencyPath(cut, path);
  return [...cut.values()];
};

/**
 * The paths of one document instance that were read, deep and shallow
 * apart, cut as the currency index holds them. Every deep path, and every
 * shallow path but a read of the document's root, is cut deep by
 * `cutCurrencyPaths()`: a deep read of a path covers every write a shallow
 * read of it is sensitive to. A shallow read of the document's root stays
 * shallow, once: it saw the root's keys, so a write inside a root field the
 * document holds is not ahead of it, and one that adds or removes a root
 * field is.
 */
export const cutCurrencyReadPaths = (
  paths: {
    readonly deep: readonly (readonly string[])[];
    readonly shallow: readonly (readonly string[])[];
  },
): { deep: string[][]; shallow: string[][] } => ({
  deep: cutCurrencyPaths([
    ...paths.deep,
    ...paths.shallow.filter((path) => path.length > 0),
  ]),
  shallow: paths.shallow.some((path) => path.length === 0) ? [[]] : [],
});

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
