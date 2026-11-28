/**
 * A reclassifying piece's creator pin: what its reclassification releases
 * from, as a setup its creator acted in left it.
 *
 * With pattern reclassification on, a piece's own pattern decides what of its
 * recorded creator's data the space's readers see. Whoever can write the
 * piece's space can change the pattern the piece runs, the argument it reads
 * and that argument's value, the instances its sub-patterns run, and the
 * manifest of its internal documents, and so choose what is released in the
 * creator's name. The pin records those as the creator's setup left them, and
 * a reclassification is honored only while the piece still matches it, and
 * only for a document the piece is: its result document, or one its pinned
 * manifest names. A change anyone else makes is admitted, and leaves the piece
 * releasing nothing until its creator acts again. Only a session of the
 * creator writes the pin at the store (`cfc-creator-record.ts` in the memory
 * package), and only a setup the creator acts in writes it at commit
 * preparation (`pieceCreatorPinReasons`).
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/111 A condition
// of the reclassification it binds, which refuses more than #111 states.

import { type FabricValue, hashOf, valueEqual } from "@commonfabric/data-model";
import type { MemorySpace, URI } from "@commonfabric/memory/interface";
import { isObjectOrArray } from "@commonfabric/js-values/types";

import { isPrimitiveCellLink } from "../link-types.ts";
import { parseLink } from "../link-utils.ts";
import { normalizeCellScope } from "../scope.ts";
import { stableInternalVerifierRead } from "../storage/reactivity-log.ts";
import type { IExtendedStorageTransaction } from "../storage/interface.ts";
import { cfcDocumentKey } from "./types.ts";

/** A document a pin names, as commit preparation addresses one. */
type PinDocument = {
  space: MemorySpace;
  id: string;
  scope: ReturnType<typeof normalizeCellScope>;
};

/** The result document's meta fields a pin holds as they are stored. */
const PINNED_META_FIELDS = [
  "patternIdentity",
  "argument",
  "instanceChildren",
  "internal",
] as const;

/** One field of `document` as the transaction holds it, or `undefined`. */
const readField = (
  tx: IExtendedStorageTransaction,
  document: PinDocument,
  path: readonly string[],
): unknown =>
  tx.read({
    space: document.space,
    id: document.id as URI,
    scope: document.scope,
    type: "application/json",
    path: [...path],
  }, { meta: stableInternalVerifierRead }).ok?.value;

/**
 * The document the stored link `raw` on `base` names, or `undefined` where
 * it names none.
 */
const linkedDocument = (
  base: PinDocument,
  raw: unknown,
): PinDocument | undefined => {
  if (!isPrimitiveCellLink(raw)) return undefined;
  const link = parseLink(raw, {
    space: base.space,
    id: base.id as URI,
    scope: base.scope,
    path: [],
  });
  return link === undefined ? undefined : {
    space: link.space,
    id: link.id,
    scope: normalizeCellScope(link.scope),
  };
};

/**
 * The most documents of the piece's space a pin follows the argument into. A
 * piece whose argument reaches more has no pin, so it releases nothing.
 */
const MAX_PINNED_ARGUMENT_DOCUMENTS = 64;

/** Every link `value` holds, at any depth. */
const linksIn = (value: unknown, found: unknown[] = []): unknown[] => {
  if (isPrimitiveCellLink(value)) {
    found.push(value);
  } else if (isObjectOrArray(value)) {
    for (const member of Object.values(value)) linksIn(member, found);
  }
  return found;
};

/**
 * The documents of `result`'s space that the piece's argument reaches,
 * following every link a value holds into a document of that space, each
 * paired with a hash of its value, in the order of their addresses: whoever
 * can write the space can write each of them, so each is pinned. A hash, not
 * the value, so the pin copies none of what a document holds out from under
 * that document's label. A document elsewhere is pinned by the link to it
 * that a pinned value holds, and not by what it holds: a release's inputs are
 * links into its creator's own spaces, or constants. `undefined` where the
 * argument reaches more than {@link MAX_PINNED_ARGUMENT_DOCUMENTS}.
 */
const argumentValues = (
  tx: IExtendedStorageTransaction,
  result: PinDocument,
  argument: PinDocument | undefined,
): FabricValue | undefined => {
  const hashes = new Map<string, string>();
  const pending: PinDocument[] = argument === undefined ? [] : [argument];
  for (let next = 0; next < pending.length; next++) {
    const document = pending[next];
    const key = JSON.stringify([document.space, document.id, document.scope]);
    if (hashes.has(key)) continue;
    if (hashes.size === MAX_PINNED_ARGUMENT_DOCUMENTS) return undefined;
    const value = (readField(tx, document, ["value"]) ?? null) as FabricValue;
    hashes.set(key, hashOf(value).toString());
    for (const link of linksIn(value)) {
      const linked = linkedDocument(document, link);
      if (linked !== undefined && linked.space === result.space) {
        pending.push(linked);
      }
    }
  }
  return [...hashes].sort(([left], [right]) => left < right ? -1 : 1);
};

/**
 * The pin `result`, a piece's result document, would record as the
 * transaction holds it now: each of its pinned meta fields, and the documents
 * of its space that its argument reaches ({@link argumentValues}), or
 * `undefined` where that argument reaches too many to pin.
 */
export const currentCreatorPin = (
  tx: IExtendedStorageTransaction,
  result: PinDocument,
): FabricValue | undefined => {
  const pin: Record<string, FabricValue> = {};
  for (const field of PINNED_META_FIELDS) {
    const value = readField(tx, result, [field]);
    if (value !== undefined) pin[field] = value as FabricValue;
  }
  const reached = argumentValues(
    tx,
    result,
    linkedDocument(result, pin.argument),
  );
  if (reached === undefined) return undefined;
  pin.argumentValues = reached;
  return pin;
};

/** The pin `result` stores, or `undefined` where it stores none. */
export const storedCreatorPin = (
  tx: IExtendedStorageTransaction,
  result: PinDocument,
): unknown => readField(tx, result, ["creatorPin"]);

/**
 * Why a reclassification of a write to `target`, a document of the piece
 * whose result document is `result`, is not honored by the piece's pin, or
 * `undefined` when it is: the piece records a pin, still matches it, and
 * `target` is its result document or one the pinned manifest names.
 */
export const creatorPinMismatch = (
  tx: IExtendedStorageTransaction,
  result: PinDocument,
  target: PinDocument,
): string | undefined => {
  const pin = storedCreatorPin(tx, result);
  if (!isObjectOrArray(pin) || Array.isArray(pin)) {
    return "its piece records no creator pin";
  }
  const current = currentCreatorPin(tx, result);
  if (current === undefined || !valueEqual(pin as FabricValue, current)) {
    return "its piece no longer matches the pin its creator's setup recorded";
  }
  if (cfcDocumentKey(target) === cfcDocumentKey(result)) return undefined;
  const manifest = (pin as { internal?: unknown }).internal;
  const named = Array.isArray(manifest) &&
    manifest.some((entry) => {
      const document = isObjectOrArray(entry)
        ? linkedDocument(result, (entry as { link?: unknown }).link)
        : undefined;
      return document !== undefined &&
        cfcDocumentKey(document) === cfcDocumentKey(target);
    });
  return named
    ? undefined
    : "it is not a document its piece's pinned manifest names";
};
