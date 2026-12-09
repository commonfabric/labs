/**
 * One copy of each label, and of each path within a document, among the
 * entries of stored CFC label maps.
 *
 * A label map holds one entry per path, origin and observation class. Its
 * entries repeat a few labels, and the entries at one path repeat that path,
 * but decoding gives every entry a label object and a path array of its own.
 * Whatever holds a decoded map for long, such as the engine's document cache
 * or a runtime's resolved envelopes, then holds one copy per entry, and so
 * does every table keyed by those objects.
 *
 * Sharing is a host arrangement. A list whose entries share their labels and
 * paths has the members, the order and the encoding of the list it was built
 * from, nothing here reads what a label holds, and only a deep-frozen value
 * is shared, so no holder of a shared copy can change it under another.
 */

import {
  deepFreeze,
  type FabricPlainObject,
  type FabricValue,
  isDeepFrozen,
  isFabricArray,
  isFabricPlainObject,
} from "@commonfabric/data-model";

import { encodeMemoryBoundary, type EntityDocument } from "../v2.ts";

/**
 * The labels still held anywhere, one copy of each, by what they encode to.
 *
 * The table refers to each copy weakly, so it keeps no label alive: a copy is
 * shared for as long as something outside the table holds it, and its entry
 * leaves once nothing does.
 */
export class SharedLabels<Label extends FabricValue & object> {
  #copies = new Map<string, WeakRef<Label>>();

  /** The copies the table handed out, each of which is its own shared copy. */
  #shared = new WeakSet<Label>();

  #collected = new FinalizationRegistry<{ text: string; copy: WeakRef<Label> }>(
    ({ text, copy }) => {
      // The text may name a later copy by now, shared after this one was
      // collected and before this callback ran.
      if (this.#copies.get(text) === copy) this.#copies.delete(text);
    },
  );

  /**
   * Entries in the table. A collected copy's entry leaves shortly after the
   * collection, so this can count a few that are already gone.
   */
  get size(): number {
    return this.#copies.size;
  }

  /**
   * Returns the shared copy of `label`: the copy still held of a label that
   * encodes to the same canonical text, if there is one, and otherwise
   * `label` itself, which becomes that copy. A label that is not deep-frozen
   * is returned as it is and never becomes a shared copy.
   */
  share(label: Label): Label {
    if (this.#shared.has(label) || !isDeepFrozen(label)) return label;
    const text = encodeMemoryBoundary(label);
    const held = this.#copies.get(text)?.deref();
    if (held !== undefined) return held;
    const copy = new WeakRef(label);
    this.#copies.set(text, copy);
    this.#collected.register(label, { text, copy });
    this.#shared.add(label);
    return label;
  }
}

/**
 * Returns a function that, over all its calls, returns one array for each
 * distinct path: the first frozen array it was given that holds the same
 * segments. An array that is not frozen is returned as it is and never
 * shared. One function serves one document, so the paths it keeps live as
 * long as that document's entries and no longer.
 */
export const sharedPaths = <Path extends readonly string[]>(): (
  path: Path,
) => Path => {
  const paths = new Map<string, Path>();
  return (path) => {
    if (!Object.isFrozen(path)) return path;
    // Injective over arrays of strings, which is what a path is.
    const key = JSON.stringify(path);
    const shared = paths.get(key);
    if (shared !== undefined) return shared;
    paths.set(key, path);
    return path;
  };
};

/**
 * Whether `value` is an array holding a string at every index, which is the
 * shape of a label-map entry's path. A hole fails, as an index holding
 * `undefined` does.
 */
const isPath = (value: FabricValue): value is readonly string[] => {
  if (!isFabricArray(value)) return false;
  for (let index = 0; index < value.length; index++) {
    if (typeof value[index] !== "string") return false;
  }
  return true;
};

/**
 * The stored documents whose label maps share their labels with one another,
 * as {@link SharedLabelMaps.share} arranges.
 */
export class SharedLabelMaps {
  #labels = new SharedLabels<FabricPlainObject>();

  /** The entry lists {@link SharedLabelMaps.share} has been through. */
  #lists = new WeakSet<object>();

  /**
   * How many distinct labels are shared. See {@link SharedLabels.size} for
   * what the count can include.
   */
  get labels(): number {
    return this.#labels.size;
  }

  /**
   * Returns `document` with the entries of its `cfc` label map sharing their
   * labels with every document this instance has seen, and their paths with
   * one another. The result holds what `document` holds, member for member
   * and in the same order, and is deep-frozen. `document` itself is returned
   * when it stores no label map, when any part of it is not deep-frozen, or
   * when its entries already share everything there is to share.
   *
   * Only a whole label and a whole path are replaced, and only where the
   * entry holds a record at `label` and an array of strings at `path`. A
   * label held by reference is such a record, so the entries naming one label
   * document share one reference. Anything else is kept as stored, for the
   * readers that judge a label map to refuse.
   */
  share(document: EntityDocument): EntityDocument {
    const cfc = document.cfc;
    if (!isFabricPlainObject(cfc)) return document;
    const labelMap = cfc.labelMap;
    if (!isFabricPlainObject(labelMap)) return document;
    const entries = labelMap.entries;
    // The whole document, not only its entries: the result holds every
    // other member of `document` as it is, and freezing the result would
    // freeze a member the caller can still change.
    if (
      !isFabricArray(entries) || this.#lists.has(entries) ||
      !isDeepFrozen(document)
    ) {
      return document;
    }
    const sharePath = sharedPaths<readonly string[]>();
    let changed = false;
    const shared = entries.map((entry) => {
      if (!isFabricPlainObject(entry)) return entry;
      const label = isFabricPlainObject(entry.label)
        ? this.#labels.share(entry.label)
        : entry.label;
      const path = isPath(entry.path) ? sharePath(entry.path) : entry.path;
      if (label === entry.label && path === entry.path) return entry;
      changed = true;
      // Only a member the entry holds is replaced, so the result gains none.
      return {
        ...entry,
        ...(label === entry.label ? {} : { label }),
        ...(path === entry.path ? {} : { path }),
      };
    });
    if (!changed) {
      this.#lists.add(entries);
      return document;
    }
    this.#lists.add(shared);
    return deepFreeze({
      ...document,
      cfc: { ...cfc, labelMap: { ...labelMap, entries: shared } },
    });
  }
}
