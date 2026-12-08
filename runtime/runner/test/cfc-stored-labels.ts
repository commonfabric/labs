/**
 * Reading a stored label map in a test. A version-2 or version-3 envelope
 * holds a label longer than the inline limit as a reference to a `cid:`
 * label document (`docs/specs/content-addressed-cfc-labels.md`), so a test
 * that reads the stored `cfc` member and asserts on a label follows that
 * reference first. A version-3 envelope holds its entries as the rows of a
 * table (`docs/specs/cfc-stored-envelope.md`), which are read as the entries
 * they stand for. Nothing else about an entry changes, so the assertion
 * still reads the stored members, with no canonicalization a reader would
 * apply.
 */
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  isResolvableLabelTable,
  labelTableEntries,
} from "@commonfabric/memory/v2/cfc-label-table";
import { isCfcLabelReference } from "@commonfabric/memory/v2/cfc-stored-envelope";

/**
 * Reads the document `id` names as a replica holds it, or `undefined` when
 * there is none. A label document holds its label at `value`.
 */
export type StoredDocumentReader = (id: string) => unknown;

/**
 * The entries `cfc` stores, each with the members it is stored with: the
 * list of a version-1 or version-2 label map, or the entries the rows of a
 * version-3 table stand for. None when `cfc` holds no label map.
 */
const storedEntriesOf = (cfc: unknown): readonly unknown[] => {
  if (!isObjectNotArray(cfc)) return [];
  const labelMap = cfc.labelMap;
  if (cfc.version === 3) {
    return isResolvableLabelTable(labelMap)
      ? labelTableEntries(labelMap, labelMap.labels)
      : [];
  }
  return isObjectNotArray(labelMap) && Array.isArray(labelMap.entries)
    ? labelMap.entries
    : [];
};

/**
 * The entries of the label map `cfc` holds, each with its label as written
 * or, for a label held by reference, the value of the `cid:` label document
 * the reference names, as `read` returns it. None when `cfc` holds no label
 * map. `Entry` is the shape the caller asserts on; it is not checked.
 *
 * @throws Error naming the document when a reference names one `read` does
 * not return, so a missing label document fails the test where it is read
 * rather than reading as an entry with no clauses.
 */
export const storedLabelEntries = <Entry = { label: unknown }>(
  cfc: unknown,
  read: StoredDocumentReader,
): Entry[] => {
  return storedEntriesOf(cfc).map((entry) => {
    const label = (entry as { label?: unknown }).label;
    if (!isCfcLabelReference(label)) return entry as Entry;
    const document = read(label.$ref);
    if (!isObjectNotArray(document) || !("value" in document)) {
      throw new Error(`No label document ${label.$ref} to read`);
    }
    return { ...(entry as object), label: document.value } as Entry;
  });
};
