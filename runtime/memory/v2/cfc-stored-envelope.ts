/**
 * Which stored CFC envelopes a reader may produce labels from: the shape a
 * value at a document's reserved `cfc` member has to have before any label
 * is read out of it. `docs/specs/cfc-stored-envelope.md` states the rule
 * this serves, that a document whose envelope cannot be read is never read
 * as an unlabeled one.
 *
 * Two readers hold to these checks, and so admit the same envelopes: the
 * runner's (`cfc/metadata.ts` in `@commonfabric/runner`), which reads the
 * labels a transaction consumes, and the engine's labeling of the anchors an
 * edit moves (`cfc-anchors-label.ts`), which takes on what a read of the
 * field consumes. Each keeps its own response to an envelope it cannot read:
 * the runner's errors, and the engine's refusal of the edit. Interpreting a
 * readable envelope, resolving the label documents it names, and caching
 * what was found stay with each reader.
 *
 * Every check but one is of shape alone. A label's `confidentiality` and
 * `integrity` members are checked to be arrays, and the clauses and atoms
 * they hold are not checked at all; an entry's `origin` and `observes` are
 * read only where a rule below names them. The one check of content is of
 * the name a version-3 envelope holds a label under, which has to be a
 * start of the label's content hash ({@link storedCfcLabelHash}).
 */

import type { FabricValue } from "@commonfabric/api";
import { hashStringOf, valueEqualByWalk } from "@commonfabric/data-model";
import { isObjectNotArray, isPlainObject } from "@commonfabric/js-values/types";
import {
  labelTreeDefect,
  labelTreeEntries,
  type LabelTreeEntryMembers,
  labelTreeRowsWhere,
  misnamedLabelIn,
  type StoredCfcLabelTree,
} from "./cfc-label-tree.ts";

/**
 * A stored envelope's `version`. Version 1 holds every label inline;
 * version 2 may hold a label as a reference to a content-addressed label
 * document (`docs/specs/content-addressed-cfc-labels.md`). Version 3 holds
 * its label map in the tree form (`cfc-label-tree.ts`), whose labels are
 * inline or by reference as version 2's are.
 */
export type StoredCfcEnvelopeVersion = 1 | 2 | 3;

const KNOWN_VERSIONS: readonly StoredCfcEnvelopeVersion[] = [1, 2, 3];

/** Whether `value` is an envelope `version` a reader interprets. */
export const isKnownCfcEnvelopeVersion = (
  value: unknown,
): value is StoredCfcEnvelopeVersion =>
  KNOWN_VERSIONS.some((version) => version === value);

/**
 * A label held by reference in an envelope of version 2 or 3: a
 * single-member record naming the label document whose value is the label.
 * An inline label never carries `$ref`, so the key alone tells the two
 * apart.
 */
export type StoredCfcLabelReference = { readonly $ref: string };

/**
 * Whether `value` is a label held by reference: `{ $ref: "<document>" }` and
 * nothing else. What the reference names is not checked here; resolving it
 * is the reader's.
 */
export const isCfcLabelReference = (
  value: unknown,
): value is StoredCfcLabelReference =>
  isObjectNotArray(value) && typeof value.$ref === "string" &&
  Object.keys(value).length === 1;

const CID_PREFIX = "cid:";

/**
 * The document hash a label reference names, or `undefined` for a reference
 * outside the `cid:` namespace. The hash is the part after the prefix, the
 * form `schemaHash` carries and `cid:<hash>` documents are addressed by.
 */
export const parseCfcLabelReference = (
  reference: StoredCfcLabelReference,
): string | undefined =>
  reference.$ref.startsWith(CID_PREFIX) &&
    reference.$ref.length > CID_PREFIX.length
    ? reference.$ref.slice(CID_PREFIX.length)
    : undefined;

/**
 * A label as an envelope holds it inline, with clauses and atoms of type
 * `Leaf`. A type rather than an interface, so that a label of stored values
 * is itself a stored value.
 */
export type StoredInlineCfcLabel<Leaf = unknown> = {
  readonly confidentiality?: readonly Leaf[];
  readonly integrity?: readonly Leaf[];
};

const LABEL_MEMBERS: readonly string[] = ["confidentiality", "integrity"];

/**
 * Helper for {@link isInlineCfcLabelShape} and
 * {@link isCfcLabelDocumentContent}, which returns whether `value` is a plain
 * object whose every member is `confidentiality` or `integrity` holding an
 * array, or `undefined` where `admitsUndefined` is `true`.
 */
const isLabelRecord = (value: unknown, admitsUndefined: boolean): boolean =>
  isPlainObject(value) &&
  Object.keys(value).every((key) =>
    LABEL_MEMBERS.includes(key) &&
    (Array.isArray(value[key]) ||
      (admitsUndefined && value[key] === undefined))
  );

/**
 * Whether `value` has the shape of an inline label: a plain object whose
 * every member is `confidentiality` or `integrity`, holding an array or
 * `undefined`. A label carrying a third member is of a format the reader
 * postdates, and reading the two members it knows would drop whatever the
 * third carries.
 *
 * A label, inline or in a label document, is the one position where a
 * record's prototype is checked. A class instance a stored value decodes
 * to, such as `FabricBytes` or `FabricEpochNsec`, keeps its state in private
 * fields and shows no own enumerable members, so a check of members alone
 * reads one as a label with no clauses. Every other record a rule here asks
 * for has to hold a member a rule names (`version`, `entries`, `path`,
 * `$ref`), and none of those classes defines a member of any of those
 * names, own or inherited.
 */
export const isInlineCfcLabelShape = (
  value: unknown,
): value is StoredInlineCfcLabel => isLabelRecord(value, true);

/**
 * Whether `value` has the shape of a label document's content, the value of
 * the `cid:` document a label reference names. Like
 * {@link isInlineCfcLabelShape}, except that a member is never `undefined`:
 * a document stores no member it does not hold. The document's hash alone
 * cannot tell a label from a record that merely verifies against it, so
 * this is the check that keeps a malformed document from resolving as a
 * label whose members a reader then reads as empty. The store refuses a
 * commit naming a document this returns `false` for, and each reader fails
 * closed on one.
 */
export const isCfcLabelDocumentContent = (
  value: unknown,
): value is StoredInlineCfcLabel => isLabelRecord(value, false);

/**
 * The origin of a label-metadata population template entry, which the
 * runner mints under the `["cfc", "labels"]` metadata subtree, of the
 * `labelMetadata` observation class (spec §4.6.4.2).
 */
export const LABEL_METADATA_TEMPLATE_ORIGIN = "label-metadata";

/** Whether a stored entry is a label-metadata population template. */
export const isLabelMetadataTemplateEntry = (
  entry: { readonly origin?: unknown },
): boolean => entry.origin === LABEL_METADATA_TEMPLATE_ORIGIN;

/**
 * Whether an entry of the template origin is keyed and classed as the
 * runner mints one: under the `["cfc", "labels"]` metadata subtree, and of
 * the `labelMetadata` observation class alone. Decoding takes every entry of
 * that origin out of the payload entries (spec §4.6.4), so one keyed at a
 * payload path, or of a payload read class, is a payload label written as a
 * template, and reading it would drop that label from every payload lookup.
 */
export const isWellFormedLabelMetadataTemplateEntry = (
  entry: { readonly path: readonly string[]; readonly observes?: unknown },
): boolean =>
  entry.path[0] === "cfc" && entry.path[1] === "labels" &&
  entry.observes === "labelMetadata";

/**
 * A label-map entry of a readable envelope, with stored values of type
 * `Leaf` and a label of type `Label`. Members beyond these are kept by a
 * reader and not checked: the spec's entry carries view-specific
 * refinements beside the label (spec §4.6.4).
 */
export type StoredCfcLabelEntry<
  Leaf = unknown,
  Label = StoredInlineCfcLabel<Leaf> | StoredCfcLabelReference,
> = {
  readonly path: readonly string[];
  readonly label: Label;
  readonly origin?: Leaf;
  readonly observes?: Leaf;
};

/**
 * A stored envelope a reader can produce labels from, with stored values of
 * type `Leaf`, discriminated by version: a version-1 envelope holds every
 * label inline, and a version-3 envelope holds its label map as a tree,
 * which {@link storedCfcEnvelopeEntries} reads as entries. A member beyond
 * these does not make an envelope unreadable: the version is how the format
 * announces that it carries something a reader cannot read, and the spec
 * leaves a migrating writer free to keep a legacy member beside the ones it
 * defines (spec §4.6.4).
 */
export type StoredCfcEnvelope<Leaf = unknown> =
  | {
    readonly version: 1;
    readonly schemaHash: string;
    readonly labelMap: {
      readonly version: 1;
      readonly entries: readonly StoredCfcLabelEntry<
        Leaf,
        StoredInlineCfcLabel<Leaf>
      >[];
    };
  }
  | {
    readonly version: 2;
    readonly schemaHash: string;
    readonly labelMap: {
      readonly version: 1;
      readonly entries: readonly StoredCfcLabelEntry<Leaf>[];
    };
  }
  | {
    readonly version: 3;
    readonly schemaHash: string;
    readonly labelMap: StoredCfcLabelTree<
      StoredInlineCfcLabel<Leaf> | StoredCfcLabelReference
    >;
  };

/**
 * The rule a stored envelope breaks, which a reader that reports it names.
 *
 * - `record`: the envelope is not a record.
 * - `version`: its `version` is not one a reader interprets.
 * - `schema`: it names no schema, as `schemaHash`, that its labels were
 *   derived against (spec §4.6.4).
 * - `label-map`: it holds no `labelMap` in the form its version holds one
 *   in: for versions 1 and 2 a map of version 1 with an array of entries,
 *   and for version 3 a tree (`cfc-label-tree.ts`).
 * - `tree-node`: a version-3 tree holds a node with a member that is
 *   neither a child node nor a row a reader reads.
 * - `tree-row`: a version-3 tree holds a row that does not name labels the
 *   tree holds.
 * - `entry-path`: an entry is not a record with a `path` of strings.
 * - `entry-label`: a label, of an entry or under a name of a version-3
 *   tree, is neither inline nor a reference, or is an inline label of a
 *   tree that nests deeper than {@link MAX_TREE_LABEL_DEPTH}.
 * - `label-name`: a version-3 tree holds a label under a name that is not a
 *   start of the label's content hash, so the name does not say which label
 *   a row means.
 * - `version-1-reference`: a version-1 envelope holds a label by reference,
 *   a spelling version 1 does not define, so reading it as a label would
 *   drop the policy it names.
 * - `template-keying`: an entry of the label-metadata template origin is
 *   not keyed and classed as a template
 *   ({@link isWellFormedLabelMetadataTemplateEntry}).
 */
export type StoredCfcEnvelopeDefect =
  | "record"
  | "version"
  | "schema"
  | "label-map"
  | "tree-node"
  | "tree-row"
  | "entry-path"
  | "entry-label"
  | "label-name"
  | "version-1-reference"
  | "template-keying";

/**
 * The first rule the stored envelope `value` breaks, or `undefined` for one
 * a reader can produce labels from. The rules are checked in the order
 * {@link StoredCfcEnvelopeDefect} lists them, and entries in the order the
 * envelope holds them, each entry against every entry rule before the next
 * entry is checked. A version-3 tree is checked as a whole first
 * ({@link storedCfcLabelTreeDefect}), and then the entries its rows stand
 * for against the template rule.
 *
 * Whether the reserved member holds an envelope at all is the caller's to
 * decide first: `undefined`, `null` and the scalars are nothing stored, and
 * `record` is returned for them as for an array.
 */
export const storedCfcEnvelopeDefect = (
  value: unknown,
): StoredCfcEnvelopeDefect | undefined => {
  if (!isObjectNotArray(value)) return "record";
  const version = value.version;
  if (!isKnownCfcEnvelopeVersion(version)) return "version";
  if (typeof value.schemaHash !== "string") return "schema";
  const labelMap = value.labelMap;
  if (version === 3) {
    const defect = storedCfcLabelTreeDefect(labelMap);
    if (defect !== undefined) return defect;
    // Few documents hold a template, and the rule reads an entry's path, so
    // a path is built for the rows that are templates and for no other.
    const misKeyed = labelTreeRowsWhere<LabelTreeEntryMembers>(
      labelMap as StoredCfcLabelTree,
      isLabelMetadataTemplateEntry,
    ).some(({ path, members }) =>
      !isWellFormedLabelMetadataTemplateEntry({
        path,
        observes: members.observes,
      })
    );
    return misKeyed ? "template-keying" : undefined;
  }
  if (
    !isObjectNotArray(labelMap) || labelMap.version !== 1 ||
    !Array.isArray(labelMap.entries)
  ) {
    return "label-map";
  }
  for (const entry of labelMap.entries) {
    const defect = storedCfcEntryDefect(version, entry);
    if (defect !== undefined) return defect;
  }
  return undefined;
};

/**
 * The content hash of a label as an envelope holds it, which is what a
 * version-3 tree names the label by: for an inline label the hash of the
 * label, and for a reference the hash its `cid:` document is addressed by,
 * each without the tag that names the hash algorithm. A label document's
 * content is the label, so a label has one hash whichever way an envelope
 * holds it. `undefined` for a reference that names no hash: one outside the
 * `cid:` namespace, or with nothing after the tag.
 */
export const storedCfcLabelHash = (
  label: StoredInlineCfcLabel | StoredCfcLabelReference,
): string | undefined => {
  if (!isCfcLabelReference(label)) return hashStringOf(label as FabricValue);
  const tagged = parseCfcLabelReference(label);
  if (tagged === undefined) return undefined;
  const hash = tagged.slice(tagged.lastIndexOf(":") + 1);
  return hash.length > 0 ? hash : undefined;
};

/**
 * How many levels of arrays and records a value within an inline label of a
 * version-3 tree stands beneath the label, at most. A reader takes the
 * content hash of every inline label of a tree, and the hash is taken by a
 * walk that calls itself once for each level, so the bound keeps how deep
 * that walk goes from depending on what a document stores. The labels the
 * runtime writes nest fewer than ten levels.
 */
export const MAX_TREE_LABEL_DEPTH = 64;

/**
 * Whether `label`, an inline label, nests deeper than
 * {@link MAX_TREE_LABEL_DEPTH}, so that a version-3 tree holding it inline
 * is one a reader refuses. A writer of a tree asks this of a label before
 * it takes the label's hash. It walks a level at a time, so it calls
 * nothing once for each level.
 */
export const treeLabelNestsTooDeep = (label: unknown): boolean => {
  let level: unknown[] = [label];
  for (let depth = 0; level.length > 0; depth++) {
    if (depth > MAX_TREE_LABEL_DEPTH) return true;
    const next: unknown[] = [];
    for (const held of level) {
      if (Array.isArray(held)) {
        for (const item of held) next.push(item);
      } else if (isPlainObject(held)) {
        for (const member of Object.keys(held)) next.push(held[member]);
      }
    }
    level = next;
  }
  return false;
};

/**
 * The first rule `labelMap` breaks as the label map of a version-3
 * envelope, or `undefined` for a tree whose every row names labels it
 * holds, and which holds under each name a label, inline or by reference,
 * that the name is a start of the content hash of. A label no row names is
 * held to the same rules. The entries the rows stand for are not checked
 * against the template rule here.
 *
 * The store holds a commit to this as well: a version-3 map that fails it
 * is one no reader can produce labels from.
 */
export const storedCfcLabelTreeDefect = (
  labelMap: unknown,
): StoredCfcEnvelopeDefect | undefined => {
  const defect = labelTreeDefect(labelMap);
  if (defect !== undefined) return defect;
  const { labels } = labelMap as StoredCfcLabelTree;
  for (const label of Object.values(labels)) {
    if (isCfcLabelReference(label)) continue;
    if (!isInlineCfcLabelShape(label) || treeLabelNestsTooDeep(label)) {
      return "entry-label";
    }
  }
  // Every value of `labels` was found above to be a label, inline or a
  // reference, which is what the hash is taken of.
  const misnamed = misnamedLabelIn(
    labels as {
      readonly [name: string]: StoredInlineCfcLabel | StoredCfcLabelReference;
    },
    storedCfcLabelHash,
  );
  return misnamed === undefined ? undefined : "label-name";
};

/**
 * The first name, in the order the label map of `proposed` holds them,
 * under which that map holds a label other than the one the label map of
 * `stored` holds under it, or `undefined` where every name the two maps
 * share holds one label in both. `stored` and `proposed` are the values of
 * a document's `cfc` member before and after a commit, and a name is
 * shared only where both are version-3 envelopes holding `labels`.
 *
 * A row holds a name and nothing else of its label, so a name that came to
 * hold another label would change every row that holds it, including a row
 * written by someone who read the name as the first label. The store
 * refuses a commit that does so. A label is the same label where its
 * content hash is, so one that moves between inline and a reference keeps
 * its name.
 */
export const reboundCfcLabelName = (
  stored: unknown,
  proposed: unknown,
): string | undefined => {
  const before = treeLabelsOf(stored);
  const after = treeLabelsOf(proposed);
  if (before === undefined || after === undefined) return undefined;
  for (const name of Object.keys(after)) {
    if (!Object.hasOwn(before, name)) continue;
    // Two values that hold the same members are one label, and the walk
    // that finds them so costs less than a hash of each.
    if (
      valueEqualByWalk(after[name] as FabricValue, before[name] as FabricValue)
    ) {
      continue;
    }
    const hashBefore = labelHashOf(before[name]);
    if (hashBefore === undefined || labelHashOf(after[name]) !== hashBefore) {
      return name;
    }
  }
  return undefined;
};

/**
 * Helper for {@link reboundCfcLabelName}, which returns the `labels` of the
 * label map a version-3 envelope holds, or `undefined` for any other value.
 */
const treeLabelsOf = (
  cfc: unknown,
): Readonly<Record<string, unknown>> | undefined => {
  if (!isObjectNotArray(cfc) || cfc.version !== 3) return undefined;
  const labelMap = cfc.labelMap;
  return isObjectNotArray(labelMap) && isPlainObject(labelMap.labels)
    ? labelMap.labels
    : undefined;
};

/**
 * Helper for {@link reboundCfcLabelName}, which returns the content hash of
 * `value` where it is a label an envelope holds, inline or by reference,
 * and `undefined` for any other value.
 */
const labelHashOf = (value: unknown): string | undefined =>
  isCfcLabelReference(value) || isInlineCfcLabelShape(value)
    ? storedCfcLabelHash(value)
    : undefined;

/**
 * Helper for {@link storedCfcEnvelopeDefect}, which returns the first entry
 * rule `entry`, held in an envelope of version `version`, breaks.
 */
const storedCfcEntryDefect = (
  version: StoredCfcEnvelopeVersion,
  entry: unknown,
): StoredCfcEnvelopeDefect | undefined => {
  if (
    !isObjectNotArray(entry) || !Array.isArray(entry.path) ||
    !entry.path.every((segment) => typeof segment === "string")
  ) {
    return "entry-path";
  }
  const { label } = entry;
  const reference = isCfcLabelReference(label);
  if (!reference && !isInlineCfcLabelShape(label)) return "entry-label";
  if (reference && version === 1) return "version-1-reference";
  if (
    isLabelMetadataTemplateEntry(entry) &&
    !isWellFormedLabelMetadataTemplateEntry({
      path: entry.path,
      observes: entry.observes,
    })
  ) {
    return "template-keying";
  }
  return undefined;
};

/**
 * Whether `value` is a stored envelope a reader can produce labels from:
 * one {@link storedCfcEnvelopeDefect} finds no defect in.
 */
export const isReadableStoredCfcEnvelope = (
  value: unknown,
): value is StoredCfcEnvelope => storedCfcEnvelopeDefect(value) === undefined;

/**
 * The label-map entries of a readable envelope, in the order it stores
 * them, whichever form its label map takes: the list a version-1 or
 * version-2 map holds, or the entries the rows of a version-3 tree stand
 * for, each holding its label as the tree stores it. The entries of a tree
 * are built on each call.
 */
export const storedCfcEnvelopeEntries = <Leaf>(
  envelope: StoredCfcEnvelope<Leaf>,
): readonly StoredCfcLabelEntry<Leaf>[] =>
  envelope.version === 3
    ? labelTreeEntries<
      LabelTreeEntryMembers<Leaf>,
      StoredInlineCfcLabel<Leaf> | StoredCfcLabelReference
    >(envelope.labelMap, envelope.labelMap.labels)
    : envelope.labelMap.entries;
