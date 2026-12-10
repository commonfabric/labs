/**
 * Content-addressed label documents: the `cid:` documents a CFC envelope
 * of version 2 or 3 names its labels by, the canonical content that decides a
 * label's document id, the inline limit below which a label stays inline,
 * and the realm-wide registry of verified label documents. The design is
 * `docs/specs/content-addressed-cfc-labels.md`. Nothing here reads
 * storage; resolution through a transaction is `metadata.ts`.
 */

import {
  deepFreeze,
  fabricAwareEqual,
  taggedHashStringOf,
} from "@commonfabric/data-model";
import { isObjectNotArray, isPlainObject } from "@commonfabric/js-values/types";
import {
  labelTreeOf,
  type StoredCfcLabelTree,
} from "@commonfabric/memory/v2/cfc-label-tree";
import {
  isCfcLabelDocumentContent as isStoredLabelDocumentContent,
  isCfcLabelReference,
  parseCfcLabelReference,
  storedCfcLabelHash,
} from "@commonfabric/memory/v2/cfc-stored-envelope";
import { SharedLabels } from "@commonfabric/memory/v2/shared-label-values";
import { canonicalizeCfcLabel } from "./canonical.ts";
import type { IFCLabel } from "./label-view-core.ts";
import { onSchemaRegistryClear } from "../schema-registry.ts";
import type {
  CfcLabelReference,
  LabelMapEntry,
  StoredLabelMapEntry,
} from "./types.ts";

/**
 * The length of a label's canonical JSON, in UTF-8 bytes, above which a
 * version-2 envelope stores it by reference. A reference is 63 bytes, so
 * below two references' worth the saving is under half the label and the
 * document costs more than it saves. Part of the versioned envelope
 * contract: the same label takes the same form wherever it is written, so
 * it hashes to one document rather than existing as two spellings.
 */
export const CFC_LABEL_INLINE_LIMIT = 128;

const utf8 = new TextEncoder();

/**
 * Whether a stored entry's label is a reference rather than an inline label,
 * and the document hash a reference names. Every reader of a stored envelope
 * holds to these, so they live with the other envelope checks in Memory's
 * `v2/cfc-stored-envelope`.
 */
export { isCfcLabelReference, parseCfcLabelReference };

/**
 * Whether `value` has the shape of a label document's content: a plain
 * object whose every member is one of the two label members holding an
 * array. The check is the one the store and every reader hold a label
 * document to, Memory's `v2/cfc-stored-envelope`; the narrowing is to this
 * build's label, more than the check establishes: it finds the two members
 * to be arrays and does not look at the clauses and atoms they hold.
 */
export const isCfcLabelDocumentContent = (value: unknown): value is IFCLabel =>
  isStoredLabelDocumentContent(value);

/**
 * The canonical content of a label document: the label with its clauses
 * normalized and every `undefined` member dropped, so a label written with
 * `integrity: undefined` and one written without the member are one
 * document. Only the two label members survive, each as a fresh array;
 * the clause and atom objects inside them are shared with the caller's
 * label, and registration deep-freezes them in place, which the CFC
 * immutability contract already promises of every label value.
 */
export const cfcLabelDocumentContent = (label: IFCLabel): IFCLabel => {
  const canonical = canonicalizeCfcLabel(label);
  const content: IFCLabel = {};
  if (canonical.confidentiality !== undefined) {
    content.confidentiality = [...canonical.confidentiality];
  }
  if (canonical.integrity !== undefined) {
    content.integrity = [...canonical.integrity];
  }
  return content;
};

/** The id hash of the label document holding `content`. */
export const cfcLabelDocumentHash = (content: IFCLabel): string =>
  taggedHashStringOf(content);

/**
 * Whether a label's canonical content is stored by reference in a
 * version-2 envelope: its JSON, encoded as UTF-8, is longer than
 * {@link CFC_LABEL_INLINE_LIMIT} bytes. A pure function of the content,
 * which is what makes the stored form canonical.
 */
export const cfcLabelTakesReference = (content: IFCLabel): boolean =>
  labelJsonTakesReference(JSON.stringify(content));

/**
 * Helper for {@link cfcLabelTakesReference}, which decides from `json`, the
 * JSON of a label's canonical content, for a caller that has it already.
 */
const labelJsonTakesReference = (json: string): boolean =>
  utf8.encode(json).length > CFC_LABEL_INLINE_LIMIT;

/** Thrown when a label document's content does not hash to its claimed id. */
export class CfcLabelDocumentHashMismatchError extends Error {
  constructor(readonly claimed: string, readonly actual: string) {
    super(
      `CFC label document content does not match its id: claimed \`${claimed}\`, hashed \`${actual}\``,
    );
    this.name = "CfcLabelDocumentHashMismatchError";
  }
}

/** Thrown when a value registered as a label document is not label-shaped. */
export class CfcLabelDocumentMalformedError extends Error {
  constructor(readonly hash: string) {
    super(
      `CFC label document \`${hash}\` does not hold a label: every member must be \`confidentiality\` or \`integrity\` holding an array`,
    );
    this.name = "CfcLabelDocumentMalformedError";
  }
}

// The realm-wide index from label document hash to verified label, with the
// schema registry's retention: an entry is content-verified at registration
// so it can only ever be the one value its key names, and the index clears
// when the last schema-registry lease releases, so a document resolves for
// as long as a session can read the envelope naming it.
const labelsByHash = new Map<string, IFCLabel>();

onSchemaRegistryClear(() => labelsByHash.clear());

/**
 * Registers `label` as the content of the label document `hash` names,
 * checking its shape and verifying the content against the claim first —
 * a malformed value throws {@link CfcLabelDocumentMalformedError}, a
 * mismatch {@link CfcLabelDocumentHashMismatchError}, and neither enters
 * the registry. Returns the registered label, deep-frozen: an entry is
 * shared realm-wide under a hash that names its content, so nothing may
 * change it after the verification. Freezing is in place, as interning a
 * schema is; the content a caller registers is a document's value, which
 * is immutable by contract. Registering a hash twice is idempotent by
 * construction: only one content can verify against it.
 */
export const registerCfcLabelDocument = (
  hash: string,
  label: IFCLabel,
): IFCLabel => {
  if (!isCfcLabelDocumentContent(label)) {
    throw new CfcLabelDocumentMalformedError(hash);
  }
  const actual = cfcLabelDocumentHash(label);
  if (actual !== hash) {
    throw new CfcLabelDocumentHashMismatchError(hash, actual);
  }
  const existing = labelsByHash.get(hash);
  if (existing !== undefined) return existing;
  const frozen = deepFreeze(label);
  labelsByHash.set(hash, frozen);
  return frozen;
};

/**
 * The registered label document for `hash`, or `undefined` when none has
 * been registered. A miss is recoverable — the document may arrive by sync
 * later — which is why a resolution failure is never memoized.
 */
export const lookupCfcLabelDocument = (hash: string): IFCLabel | undefined =>
  labelsByHash.get(hash);

// The one copy of each inline label that the realm's resolved envelopes hold
// between them. A label above the inline limit is shared through the
// registry above, by the document that holds it; a label below it is stored
// in every entry that carries it, and this table is what gives those entries
// one object. The table holds each copy weakly, so it needs no clearing.
const inlineLabels = new SharedLabels<IFCLabel>();

/**
 * The realm's shared copy of `label`, a label some stored entry holds
 * inline: the copy still held of a label with the same content, or `label`
 * itself, which becomes that copy. A label that is not deep-frozen is
 * returned as it is, since a shared copy must not change.
 */
export const sharedInlineCfcLabel = (label: IFCLabel): IFCLabel =>
  inlineLabels.share(label);

/**
 * Helper for the stored forms below, which returns what an envelope of
 * version 2 or 3 stores for a label of the canonical content `content`,
 * whose JSON is `json`: the content, inline when it fits under the limit
 * and otherwise as a reference to the document `stage` installs for it.
 * `stage` returns the staged document's id (`cid:<hash>`), and the content
 * is registered under that hash so the label resolves in this session
 * before the commit lands.
 */
const storedLabelContent = (
  content: IFCLabel,
  json: string,
  stage: (content: IFCLabel) => string,
): IFCLabel | CfcLabelReference => {
  if (!labelJsonTakesReference(json)) return content;
  const id = stage(content);
  const reference: CfcLabelReference = { $ref: id };
  const hash = parseCfcLabelReference(reference);
  if (hash === undefined) {
    throw new Error(
      `staged label document id \`${id}\` is outside the cid: namespace`,
    );
  }
  registerCfcLabelDocument(hash, content);
  return reference;
};

/**
 * The version-2 stored form of resolved entries: each label's canonical
 * content, held inline when it fits under the limit and otherwise replaced
 * by a reference to the document `stage` installs for it, as
 * {@link storedLabelContent} decides. Entries keep their `path`, `origin`,
 * and `observes` inline.
 */
export const storedLabelMapEntries = (
  entries: readonly LabelMapEntry[],
  stage: (content: IFCLabel) => string,
): StoredLabelMapEntry[] =>
  entries.map((entry) => {
    const content = cfcLabelDocumentContent(entry.label);
    return {
      ...entry,
      label: storedLabelContent(content, JSON.stringify(content), stage),
    };
  });

/** A label as a version-3 tree holds one: inline, or by reference. */
type StoredTreeLabel = IFCLabel | CfcLabelReference;

/**
 * The version-3 stored form of resolved entries: the tree of the entries
 * {@link storedLabelMapEntries} gives, which holds each stored label once,
 * under a name, and each entry as a row at its path
 * (`docs/specs/cfc-stored-envelope.md`, "The tree form"). It decodes to
 * those entries.
 *
 * A label is measured and staged once for the entries that hold one label
 * object, and once for the labels whose canonical content is equal. Each
 * stored label is named by a start of its content hash, which for a label
 * held by reference is the hash its document is staged under, and for one
 * held inline is hashed here, once.
 *
 * `held` is the `labels` of the tree the document already stores, where it
 * stores one. A label `held` holds keeps its name, and no name of `held` is
 * given to another label, so the tree never changes which label a stored
 * name stands for, which the store would refuse.
 */
export const storedLabelTree = (
  entries: readonly LabelMapEntry[],
  stage: (content: IFCLabel) => string,
  held: StoredCfcLabelTree<StoredTreeLabel>["labels"] = {},
): StoredCfcLabelTree<StoredTreeLabel> => {
  const storedByLabel = new Map<IFCLabel, StoredTreeLabel>();
  // The JSON of a content, which the inline limit is measured on anyway,
  // finds the contents it could equal, and the comparison settles it: two
  // contents that share their JSON without being equal keep a stored label
  // each.
  const storedByJson = new Map<
    string,
    { content: IFCLabel; stored: StoredTreeLabel }[]
  >();
  const storedLabelOf = (label: IFCLabel): StoredTreeLabel => {
    const known = storedByLabel.get(label);
    if (known !== undefined) return known;
    const content = cfcLabelDocumentContent(label);
    const json = JSON.stringify(content);
    let candidates = storedByJson.get(json);
    if (candidates === undefined) storedByJson.set(json, candidates = []);
    let match = candidates.find((candidate) =>
      fabricAwareEqual(candidate.content, content)
    );
    if (match === undefined) {
      match = { content, stored: storedLabelContent(content, json, stage) };
      candidates.push(match);
    }
    storedByLabel.set(label, match.stored);
    return match.stored;
  };
  return labelTreeOf(
    entries.map((entry) => ({ ...entry, label: storedLabelOf(entry.label) })),
    storedTreeLabelHash,
    held,
  );
};

/**
 * Helper for {@link storedLabelTree}, which returns the content hash a tree
 * names `label` by.
 *
 * @throws Error for a reference that names no hash, which no label the
 *   persist path stages is.
 */
const storedTreeLabelHash = (label: StoredTreeLabel): string => {
  const hash = storedCfcLabelHash(label);
  if (hash === undefined) {
    throw new Error("a label held by reference names no content hash");
  }
  return hash;
};

/**
 * The label document hashes a stored envelope's entries reference, in
 * entry order and deduplicated. A reference outside the `cid:` namespace
 * contributes nothing here; resolution refuses it. Only an entry's `label`
 * is read, and it may hold any value.
 */
export const referencedCfcLabelDocumentHashes = (
  entries: readonly { readonly label?: unknown }[],
): string[] => {
  const hashes: string[] = [];
  const seen = new Set<string>();
  for (const entry of entries) {
    if (!isCfcLabelReference(entry.label)) continue;
    const hash = parseCfcLabelReference(entry.label);
    if (hash === undefined || seen.has(hash)) continue;
    seen.add(hash);
    hashes.push(hash);
  }
  return hashes;
};

/**
 * The label document hashes the value at a document's reserved `cfc`
 * member references, for a value of any shape: those of the entries of a
 * version-2 envelope with an entries array, those of the labels a
 * version-3 envelope holds in the `labels` of its tree, and none for any
 * other value, since no other version defines the reference. Each is
 * {@link referencedCfcLabelDocumentHashes} over whatever is held there.
 * This is the one scan every delivery seam — traversal, direct loads,
 * arrival hydration — applies, so they agree on which documents an envelope
 * is owed.
 */
export const cfcEnvelopeLabelDocumentHashes = (cfc: unknown): string[] => {
  if (!isObjectNotArray(cfc)) return [];
  const labelMap = cfc.labelMap;
  if (!isObjectNotArray(labelMap)) return [];
  if (cfc.version === 3) {
    return isPlainObject(labelMap.labels)
      ? referencedCfcLabelDocumentHashes(
        Object.values(labelMap.labels).map((label) => ({ label })),
      )
      : [];
  }
  if (cfc.version !== 2 || !Array.isArray(labelMap.entries)) return [];
  return referencedCfcLabelDocumentHashes(
    labelMap.entries.filter(isObjectNotArray),
  );
};
