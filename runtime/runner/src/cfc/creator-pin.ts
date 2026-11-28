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

import { type FabricValue, valueEqual } from "@commonfabric/data-model";
import type { MemorySpace, URI } from "@commonfabric/memory/interface";
import { isObjectOrArray } from "@commonfabric/js-values/types";

import { isPrimitiveCellLink } from "../link-types.ts";
import { parseLink } from "../link-utils.ts";
import { normalizeCellScope } from "../scope.ts";
import { stableInternalVerifierRead } from "../storage/reactivity-log.ts";
import type { IExtendedStorageTransaction } from "../storage/interface.ts";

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
 * The most documents of the piece's space a pin follows the argument into. An
 * argument reaching more is pinned as {@link UNPINNABLE}, which no piece
 * matches, so its piece releases nothing.
 */
const MAX_PINNED_ARGUMENT_DOCUMENTS = 64;

/** The pin of an argument that reaches too many documents to pin. */
const UNPINNABLE = "unpinnable";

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
 * The values of the documents in `result`'s space that the piece's argument
 * reaches, the argument document first, following every link a value holds
 * into a document of that space. Whoever can write the space can write each
 * of them, so each is pinned by value. A document elsewhere is pinned by the
 * link to it that a pinned value holds, and not by what it holds: a release's
 * inputs are links into its creator's own spaces, or constants.
 */
const argumentValues = (
  tx: IExtendedStorageTransaction,
  result: PinDocument,
  argument: PinDocument | undefined,
): FabricValue => {
  if (argument === undefined) return [];
  const values: FabricValue[] = [];
  const seen = new Set<string>();
  const pending: PinDocument[] = [argument];
  while (pending.length > 0) {
    const document = pending.shift()!;
    const key = `${document.space}/${document.id}/${document.scope}`;
    if (seen.has(key)) continue;
    seen.add(key);
    if (seen.size > MAX_PINNED_ARGUMENT_DOCUMENTS) return UNPINNABLE;
    const value = readField(tx, document, ["value"]);
    values.push((value ?? null) as FabricValue);
    for (const link of linksIn(value)) {
      const next = linkedDocument(document, link);
      if (next !== undefined && next.space === result.space) {
        pending.push(next);
      }
    }
  }
  return values;
};

/**
 * The pin `result`, a piece's result document, would record as the
 * transaction holds it now: each of its pinned meta fields, and the values
 * of the documents of its space that its argument reaches
 * ({@link argumentValues}).
 */
export const currentCreatorPin = (
  tx: IExtendedStorageTransaction,
  result: PinDocument,
): FabricValue => {
  const pin: Record<string, FabricValue> = {};
  for (const field of PINNED_META_FIELDS) {
    const value = readField(tx, result, [field]);
    if (value !== undefined) pin[field] = value as FabricValue;
  }
  pin.argumentValues = argumentValues(
    tx,
    result,
    linkedDocument(result, pin.argument),
  );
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
  if (!valueEqual(pin as FabricValue, currentCreatorPin(tx, result))) {
    return "its piece no longer matches the pin its creator's setup recorded";
  }
  if (sameDocument(target, result)) return undefined;
  const manifest = (pin as { internal?: unknown }).internal;
  const named = Array.isArray(manifest) &&
    manifest.some((entry) => {
      const document = isObjectOrArray(entry)
        ? linkedDocument(result, (entry as { link?: unknown }).link)
        : undefined;
      return document !== undefined && sameDocument(document, target);
    });
  return named
    ? undefined
    : "it is not a document its piece's pinned manifest names";
};

/** Whether two addresses name one document. */
const sameDocument = (left: PinDocument, right: PinDocument): boolean =>
  left.space === right.space && left.id === right.id &&
  left.scope === right.scope;
