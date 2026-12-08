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
 * Every check is of shape alone. A label's `confidentiality` and
 * `integrity` members are checked to be arrays, and the clauses and atoms
 * they hold are not checked at all; an entry's `origin` and `observes` are
 * read only where a rule below names them.
 */

import { isObjectNotArray, isPlainObject } from "@commonfabric/js-values/types";
import {
  labelTableDefect,
  labelTableEntries,
  type LabelTableEntryMembers,
  labelTableRowMembers,
  type StoredCfcLabelTable,
} from "./cfc-label-table.ts";

/**
 * A stored envelope's `version`. Version 1 holds every label inline;
 * version 2 may hold a label as a reference to a content-addressed label
 * document (`docs/specs/content-addressed-cfc-labels.md`). Version 3 holds
 * its label map in the table form (`cfc-label-table.ts`), whose labels are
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
 * label inline, and a version-3 envelope holds its label map as a table,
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
    readonly labelMap: StoredCfcLabelTable<
      LabelTableEntryMembers<Leaf>,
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
 *   and for version 3 a table (`cfc-label-table.ts`).
 * - `table-path`: a version-3 table holds a path node that is not a parent
 *   and a segment, or whose parent is not an earlier node.
 * - `table-entry`: a version-3 table holds a row that names a path or a
 *   label the table does not hold, or whose kind no reader reads.
 * - `entry-path`: an entry is not a record with a `path` of strings.
 * - `entry-label`: a label, of an entry or of a slot of a version-3 table,
 *   is neither inline nor a reference.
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
  | "table-path"
  | "table-entry"
  | "entry-path"
  | "entry-label"
  | "version-1-reference"
  | "template-keying";

/**
 * The first rule the stored envelope `value` breaks, or `undefined` for one
 * a reader can produce labels from. The rules are checked in the order
 * {@link StoredCfcEnvelopeDefect} lists them, and entries in the order the
 * envelope holds them, each entry against every entry rule before the next
 * entry is checked. A version-3 table is checked as a whole first
 * ({@link storedCfcLabelTableDefect}), and then the entries its rows stand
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
    const defect = storedCfcLabelTableDefect(labelMap);
    if (defect !== undefined) return defect;
    const table = labelMap as StoredCfcLabelTable;
    // Few documents hold a template, and the rule reads an entry's path, so
    // the rows are read as entries only where one of them is a template.
    const holdsTemplate = table.entries.some((row) =>
      isLabelMetadataTemplateEntry(labelTableRowMembers(row))
    );
    if (!holdsTemplate) return undefined;
    const misKeyed = labelTableEntries(table, table.labels).some((entry) =>
      isLabelMetadataTemplateEntry(entry) &&
      !isWellFormedLabelMetadataTemplateEntry(entry)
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
 * The first rule `labelMap` breaks as the label map of a version-3
 * envelope, or `undefined` for a table whose every row names a path and a
 * label it holds and whose every label slot holds a label, inline or by
 * reference. A slot no row names is held to the same rule. The entries the
 * rows stand for are not checked against the template rule here.
 *
 * The store holds a commit to this as well: a version-3 map it cannot
 * resolve within the document is one no reader can produce labels from.
 */
export const storedCfcLabelTableDefect = (
  labelMap: unknown,
): StoredCfcEnvelopeDefect | undefined => {
  const defect = labelTableDefect(labelMap);
  if (defect !== undefined) return defect;
  const { labels } = labelMap as StoredCfcLabelTable;
  return labels.every((label) =>
      isCfcLabelReference(label) || isInlineCfcLabelShape(label)
    )
    ? undefined
    : "entry-label";
};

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
 * version-2 map holds, or the entries the rows of a version-3 table stand
 * for, each holding its label as the table stores it. The entries of a
 * table are built on each call.
 */
export const storedCfcEnvelopeEntries = <Leaf>(
  envelope: StoredCfcEnvelope<Leaf>,
): readonly StoredCfcLabelEntry<Leaf>[] =>
  envelope.version === 3
    ? labelTableEntries(envelope.labelMap, envelope.labelMap.labels)
    : envelope.labelMap.entries;
