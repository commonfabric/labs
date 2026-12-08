/**
 * How the store reads the label map of a document's `cfc` member: its
 * entries, a label held by reference, and the confidentiality a label holds.
 * The store reads the member a writer hands it without trusting its shape, so
 * every reader here takes `unknown` and says what it could not read rather
 * than guessing. Shared by the store's admission of a dropped declared path
 * (`envelope-admission.ts`) and its judgment of a release by intent
 * (`cfc-owner-release-by-intent.ts`).
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  isResolvableLabelTree,
  labelTreeEntries,
  type LabelTreeEntryMembers,
} from "./cfc-label-tree.ts";

/** One label-map entry, as far as the store reads it. */
export interface StoredLabelMapEntry {
  /** The entry's path, unchecked. */
  readonly path: unknown;

  /** The entry's component, unchecked. */
  readonly origin: unknown;

  /** The entry's observation class, unchecked. */
  readonly observes: unknown;

  /** The entry's label, inline or by reference, unchecked. */
  readonly label: unknown;
}

/**
 * The entries of the label map `cfc` holds, each a record, or none when `cfc`
 * holds no label map. A version-3 envelope holds its map as a tree
 * (`cfc-label-tree.ts`), whose rows are read as the entries they stand for;
 * a tree whose rows do not all name labels it holds is no label map, as a
 * version-1 or version-2 map with no list of entries is none. Whether a
 * name is one its label may have is not checked here: the readers of an
 * envelope and the store's commit hold a tree to that
 * (`cfc-stored-envelope.ts`).
 */
export const storedLabelMapEntries = (
  cfc: unknown,
): readonly StoredLabelMapEntry[] => {
  if (!isObjectNotArray(cfc)) return [];
  const labelMap = cfc.labelMap;
  if (cfc.version === 3) {
    if (!isResolvableLabelTree(labelMap)) return [];
    return labelTreeEntries<LabelTreeEntryMembers, unknown>(
      labelMap,
      labelMap.labels,
    ).map((entry) => ({
      path: entry.path,
      origin: entry.origin,
      observes: entry.observes,
      label: entry.label,
    }));
  }
  if (!isObjectNotArray(labelMap) || !Array.isArray(labelMap.entries)) {
    return [];
  }
  return labelMap.entries.filter(isObjectNotArray).map((entry) => ({
    path: entry.path,
    origin: entry.origin,
    observes: entry.observes,
    label: entry.label,
  }));
};

/**
 * `label` itself, or the content of the label document a single-member
 * `{ $ref: "cid:…" }` record names, or `undefined` when that document isn't
 * there, or when the reference names anything but a `cid:` document.
 * `resolveLabel` returns the content of the label document a `cid:`
 * reference names, or `undefined` when there is none.
 */
export const resolveStoredLabel = (
  label: unknown,
  resolveLabel: (ref: string) => unknown,
): unknown => {
  if (
    isObjectNotArray(label) && Object.keys(label).length === 1 &&
    typeof label.$ref === "string"
  ) {
    return label.$ref.startsWith("cid:") ? resolveLabel(label.$ref) : undefined;
  }
  return label;
};

/**
 * The confidentiality clauses a resolved label holds, none when it holds no
 * `confidentiality`, or `undefined` when the label is not a record or its
 * `confidentiality` is not a list, so what it holds is not known.
 */
export const storedConfidentiality = (
  label: unknown,
): readonly unknown[] | undefined => {
  if (!isObjectNotArray(label)) return undefined;
  const confidentiality = label.confidentiality;
  if (confidentiality === undefined) return [];
  return Array.isArray(confidentiality) ? confidentiality : undefined;
};
