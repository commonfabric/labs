/**
 * A reclassifying piece's creator pin, and what a release may read: the
 * conditions under which a reclassification releases its creator's data.
 *
 * With pattern reclassification on, a piece's own pattern decides what of its
 * recorded creator's data the space's readers see. Whoever can write the
 * piece's space can change the pattern the piece runs, the argument it reads
 * and that argument's value, and any document of the space a release reads,
 * and can fire its handlers, and so choose what is released in the creator's
 * name. The pin records the pattern pointer and the argument as the
 * creator's setup left them, and a reclassification is honored only while
 * the piece still matches it, only for a document the piece is, only in a run
 * acting for no one or for the creator, and only from reads of documents the
 * creator alone writes or the pin names. A change anyone else makes is
 * admitted, and leaves the piece releasing nothing until its creator acts
 * again. Only a session of the creator writes the pin at the store
 * (`cfc-creator-record.ts` in the memory package), and only a setup the
 * creator acts in writes it at commit preparation (`pieceCreatorPinReasons`).
 *
 * CFC debt (`share-space-declassify/PROPOSAL.md`, "CFC debt"): principled CFC
 * would carry "the creator chose this link" as a store-checked endorsement on
 * the link (§3.7.2's `LinkedBy`), and the creator's integrity on whatever
 * selects a release (§3.8.4), instead of a snapshot compared here and an
 * access list read on the creator's runtime.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/111 A condition
// of the reclassification it binds, which refuses more than #111 states.

import { type FabricValue, hashOf, valueEqual } from "@commonfabric/data-model";
import { aclDocId } from "@commonfabric/memory/acl";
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
const PINNED_META_FIELDS = ["patternIdentity", "argument"] as const;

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

/** The key a pin records a document under. */
const pinKey = (document: PinDocument): string =>
  JSON.stringify([document.space, document.id, document.scope]);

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
    const key = pinKey(document);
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
 * transaction holds it now: its pattern pointer and argument link, and the documents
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
  const manifest = readField(tx, result, ["internal"]);
  const named = Array.isArray(manifest) &&
    manifest.some((entry) => {
      const document = isObjectOrArray(entry)
        ? linkedDocument(result, (entry as { link?: unknown }).link)
        : undefined;
      return document !== undefined &&
        cfcDocumentKey(document) === cfcDocumentKey(target);
    });
  return named ? undefined : "it is not a document its piece's manifest names";
};

/** A document a transaction read, as commit preparation sees the read. */
export type PinRead = PinDocument & { path: readonly string[] };

/**
 * Whether the transaction that holds `tx` can know only `creator` writes
 * `space`: the creator's own space, whose access list, where it has one,
 * names no other principal who may write it. A space named for anyone else is
 * not, whatever its list says, since its key is not the creator's alone.
 */
// CFC debt: trusts the access list as the creator's runtime reads it, and
// that the store enforces it. A store-attested last writer would make this a
// fact rather than an assumption.
const writtenOnlyBy = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
  creator: string,
): boolean => {
  if (space !== creator) return false;
  const acl = readField(tx, {
    space,
    id: aclDocId(space),
    scope: normalizeCellScope(undefined),
  }, ["value"]);
  if (acl === undefined || acl === null) return true;
  if (!isObjectOrArray(acl) || Array.isArray(acl)) return false;
  return Object.entries(acl).every(([principal, capability]) =>
    capability === "READ" || principal === creator
  );
};

/**
 * Why the reads `reads` of the transaction writing `target`, a document of
 * the piece whose result document is `result`, may not feed a release of
 * `creator`'s data, or `undefined` when they may: every payload read is of a
 * document only the creator writes, of a document the piece's pin names (its
 * argument and the documents of its space that argument reaches), or of
 * `target` itself. Anything else in the piece's space is a document another
 * writer can set, so what it holds would choose what is released in the
 * creator's name: an intermediate output, a clock, a document an event names.
 * Call only once {@link creatorPinMismatch} has found the piece matches its
 * pin.
 */
export const creatorReleaseReadRefusal = (
  tx: IExtendedStorageTransaction,
  result: PinDocument,
  target: PinDocument,
  creator: string,
  reads: Iterable<PinRead>,
): string | undefined => {
  const pin = storedCreatorPin(tx, result) as {
    argumentValues?: readonly (readonly [string, string])[];
  };
  const pinned = new Set(
    (pin.argumentValues ?? []).map(([key]) => key),
  );
  const creatorOnly = new Map<MemorySpace, boolean>();
  for (const read of reads) {
    // A read of one of the document's own members observes no payload.
    if (read.path[0] !== "value") continue;
    if (cfcDocumentKey(read) === cfcDocumentKey(target)) continue;
    if (pinned.has(pinKey(read))) continue;
    let only = creatorOnly.get(read.space);
    if (only === undefined) {
      only = writtenOnlyBy(tx, read.space, creator);
      creatorOnly.set(read.space, only);
    }
    if (!only) {
      return `it read ${read.id}, which neither ${creator} alone writes nor its piece's pin names`;
    }
  }
  return undefined;
};
