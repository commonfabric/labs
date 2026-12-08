/**
 * The table form of a stored label map, which a version-3 CFC envelope holds
 * where versions 1 and 2 hold a list of entries
 * (`docs/specs/cfc-stored-envelope.md`, "The table form"). The entries of
 * one document repeat a few labels and share most of their path prefixes, so
 * the table form holds each label once, each path as a node of a prefix
 * tree, and each entry as a row of three members that names one of each:
 *
 *     {
 *       version: 2,
 *       labels: [<label>, ...],
 *       paths: [[<parent>, <segment>], ...],
 *       entries: [[<path>, <kind>, <label>], ...],
 *     }
 *
 * A node of `paths` is the path of its parent with one more segment. The
 * parent is the index of an earlier node, or `-1` for the root path. A row's
 * `<path>` is the index of a node, or `-1` for the root path, and its
 * `<label>` is an index into `labels`. Its `<kind>` holds what an entry of
 * the list form holds beside its path and label: the number
 * `origin * 8 + observes` over {@link LABEL_TABLE_ORIGINS} and
 * {@link LABEL_TABLE_CLASSES}, or, for an entry whose other members those
 * two lists do not spell, a record of those members as the list form holds
 * them.
 *
 * {@link labelTableEntries} reads a table back as the entries of the list
 * form, in row order, so a reader of entries reads either form.
 * {@link labelTableOf} writes the table of a list of entries, and reading
 * that table gives the list back. Nothing here looks inside a label: which
 * values `labels` may hold is decided with the other envelope checks, in
 * `cfc-stored-envelope.ts`.
 */

import { isObjectNotArray, isPlainObject } from "@commonfabric/js-values/types";

/** The `version` of a label map in the table form. */
export const LABEL_TABLE_MAP_VERSION = 2;

/**
 * The origins a row's kind number spells, by the number that spells each.
 * `undefined` is an entry holding no `origin`. The positions are part of the
 * stored format: an origin is added at the end, and none is moved or removed.
 */
export const LABEL_TABLE_ORIGINS: readonly (string | undefined)[] = [
  undefined,
  "declared",
  "link",
  "derived",
  "structure",
  "minted",
  "external-ingest",
  "label-metadata",
];

/**
 * The observation classes a row's kind number spells, by the number that
 * spells each. `undefined` is an entry holding no `observes`. The positions
 * are part of the stored format, as those of {@link LABEL_TABLE_ORIGINS}
 * are, and the list holds at most {@link CLASSES_PER_ORIGIN} classes.
 */
export const LABEL_TABLE_CLASSES: readonly (string | undefined)[] = [
  undefined,
  "value",
  "shape",
  "enumerate",
  "followRef",
  "labelMetadata",
];

/** How many kind numbers each origin takes: one for each class it may hold. */
const CLASSES_PER_ORIGIN = 8;

/** The index that stands for the root path, in a node and in a row. */
const ROOT_PATH = -1;

/**
 * What an entry of the list form holds beside its path and its label, with
 * stored values of type `Leaf`. A reader that knows more of an entry than
 * this passes its own type wherever this one is a default.
 */
export type LabelTableEntryMembers<Leaf = unknown> = {
  readonly origin?: Leaf;
  readonly observes?: Leaf;
};

/** A node of a table's `paths`: its parent, and the segment it adds. */
export type StoredLabelTablePathNode = readonly [
  parent: number,
  segment: string,
];

/**
 * A row of a table's `entries`: a path, a kind and a label. The kind is a
 * number, or a record of the `Members` the entry holds.
 */
export type StoredLabelTableRow<Members = LabelTableEntryMembers> = readonly [
  path: number,
  kind: number | Members,
  label: number,
];

/**
 * A label map in the table form, whose entries hold `Members` beside their
 * path and label, and whose labels are of type `Label`.
 */
export type StoredCfcLabelTable<
  Members = LabelTableEntryMembers,
  Label = unknown,
> = {
  readonly version: typeof LABEL_TABLE_MAP_VERSION;
  readonly labels: readonly Label[];
  readonly paths: readonly StoredLabelTablePathNode[];
  readonly entries: readonly StoredLabelTableRow<Members>[];
};

/**
 * An entry a table's row stands for, as the list form holds one: a path and
 * a label, and the `Members` the row's kind holds.
 */
export type LabelTableEntry<
  Members = LabelTableEntryMembers,
  Label = unknown,
> = {
  readonly path: readonly string[];
  readonly label: Label;
} & Members;

/**
 * The rule a label map breaks as a table.
 *
 * - `label-map`: it is not a record of the table form's map version holding
 *   `labels`, `paths` and `entries`, each an array.
 * - `table-path`: a node of `paths` is not a pair of a parent and a string
 *   segment, or its parent is neither the root nor an earlier node.
 * - `table-entry`: a row of `entries` is not three members, or names a path
 *   or a label the table does not hold, or holds a kind that is neither a
 *   number {@link LABEL_TABLE_ORIGINS} and {@link LABEL_TABLE_CLASSES} spell
 *   nor a record, or a kind record holding a `path` or a `label`.
 */
export type LabelTableDefect = "label-map" | "table-path" | "table-entry";

/** Whether `value` is an index into a list of `length` members. */
const isIndexInto = (value: unknown, length: number): boolean =>
  typeof value === "number" && Number.isInteger(value) && value >= 0 &&
  value < length;

/**
 * Whether `value` names a path among the first `length` nodes: the root
 * index, or the index of one of those nodes.
 */
const isPathAmong = (value: unknown, length: number): boolean =>
  value === ROOT_PATH || isIndexInto(value, length);

/** The members a kind number spells: the names of an origin and a class. */
type SpelledKind = {
  readonly origin?: string;
  readonly observes?: string;
};

/**
 * The members each kind number spells, at the number's own index, and
 * `undefined` at a number between the last class of one origin and the
 * first of the next. Built once: every table spells its kinds from these.
 */
const SPELLED_KINDS: readonly (SpelledKind | undefined)[] = LABEL_TABLE_ORIGINS
  .flatMap((origin) =>
    Array.from(
      { length: CLASSES_PER_ORIGIN },
      (_, classIndex): SpelledKind | undefined => {
        if (classIndex >= LABEL_TABLE_CLASSES.length) return undefined;
        const observes = LABEL_TABLE_CLASSES[classIndex];
        return Object.freeze({
          ...(origin !== undefined ? { origin } : {}),
          ...(observes !== undefined ? { observes } : {}),
        });
      },
    )
  );

/**
 * The members a kind number spells, or `undefined` for a number that
 * {@link LABEL_TABLE_ORIGINS} and {@link LABEL_TABLE_CLASSES} do not spell.
 */
const kindOfNumber = (kind: number): SpelledKind | undefined =>
  Number.isInteger(kind) && kind >= 0 ? SPELLED_KINDS[kind] : undefined;

/**
 * Whether `kind` is a kind a row may hold. A kind record is a plain object:
 * a class instance a stored value decodes to shows no members of its own,
 * and would read as an entry holding neither an origin nor a class.
 */
const isRowKind = (kind: unknown): boolean =>
  typeof kind === "number"
    ? kindOfNumber(kind) !== undefined
    : isPlainObject(kind) && !Object.hasOwn(kind, "path") &&
      !Object.hasOwn(kind, "label");

/**
 * The first rule `labelMap` breaks as a table, or `undefined` for a table
 * whose every row names a path and a label the table holds. The rules are
 * checked in the order {@link LabelTableDefect} lists them. What the slots
 * of `labels` hold is not checked.
 */
export const labelTableDefect = (
  labelMap: unknown,
): LabelTableDefect | undefined => {
  if (
    !isObjectNotArray(labelMap) ||
    labelMap.version !== LABEL_TABLE_MAP_VERSION ||
    !Array.isArray(labelMap.labels) || !Array.isArray(labelMap.paths) ||
    !Array.isArray(labelMap.entries)
  ) {
    return "label-map";
  }
  const { labels, paths, entries } = labelMap;
  for (let index = 0; index < paths.length; index++) {
    const node: unknown = paths[index];
    if (
      !Array.isArray(node) || node.length !== 2 ||
      !isPathAmong(node[0], index) || typeof node[1] !== "string"
    ) {
      return "table-path";
    }
  }
  for (const row of entries as readonly unknown[]) {
    if (
      !Array.isArray(row) || row.length !== 3 ||
      !isPathAmong(row[0], paths.length) || !isRowKind(row[1]) ||
      !isIndexInto(row[2], labels.length)
    ) {
      return "table-entry";
    }
  }
  return undefined;
};

/**
 * Whether `labelMap` is a table {@link labelTableDefect} finds no defect in.
 * The narrowing says nothing of what the slots of `labels` hold.
 */
export const isResolvableLabelTable = (
  labelMap: unknown,
): labelMap is StoredCfcLabelTable => labelTableDefect(labelMap) === undefined;

/**
 * The members the kind of `row` holds: those its number spells, or its
 * record. Takes a row of a table {@link labelTableDefect} finds no defect
 * in. The result is shared between rows and is not to be changed.
 */
export const labelTableRowMembers = <Members>(
  row: StoredLabelTableRow<Members>,
): Members => {
  const kind = row[1];
  // A kind number spells an origin and a class by name, and `Members` is
  // the caller's type for an entry holding those names.
  return typeof kind === "number" ? kindOfNumber(kind) as Members : kind;
};

/**
 * Helper for {@link labelTableEntries}, which returns the entry a row with
 * a kind number stands for. Each of the four combinations of members is
 * written as its own literal, so an entry holds the members it has and no
 * room for others, and holds no member the list form would not.
 */
const spelledEntry = <Label>(
  path: readonly string[],
  label: Label,
  { origin, observes }: SpelledKind,
): { path: readonly string[]; label: Label } & SpelledKind => {
  if (origin === undefined) {
    return observes === undefined ? { path, label } : { path, label, observes };
  }
  return observes === undefined
    ? { path, label, origin }
    : { path, label, origin, observes };
};

/**
 * The entries the rows of `table` stand for, in row order, each holding the
 * label `labels` holds at the row's label index. Passing the table's own
 * `labels` gives the entries as the list form would store them; a reader
 * that resolves each stored label once passes the resolved labels instead,
 * in the table's order.
 *
 * Rows that name the same node share one frozen path array, and rows that
 * name the same label share that label. A path array is built for a node a
 * row names and for no other. Takes a table {@link labelTableDefect} finds
 * no defect in.
 */
export const labelTableEntries = <Members, Label>(
  table: StoredCfcLabelTable<Members>,
  labels: readonly Label[],
): LabelTableEntry<Members, Label>[] => {
  const nodes = table.paths;
  const root: readonly string[] = Object.freeze([]);
  const paths = new Map<number, readonly string[]>();
  const segments: string[] = [];
  const pathOf = (node: number): readonly string[] => {
    if (node === ROOT_PATH) return root;
    const known = paths.get(node);
    if (known !== undefined) return known;
    // The segments from the node up to the root, then turned around. The
    // copy is of the length of the path, where an array grown a segment at
    // a time keeps room for more.
    segments.length = 0;
    for (let at = node; at !== ROOT_PATH; at = nodes[at][0]) {
      segments.push(nodes[at][1]);
    }
    const path = Object.freeze(segments.slice().reverse());
    paths.set(node, path);
    return path;
  };
  return table.entries.map((row) => {
    const [node, kind, label] = row;
    const path = pathOf(node);
    if (typeof kind !== "number") {
      return { path, label: labels[label], ...kind };
    }
    // A kind number spells an origin and a class by name, and `Members` is
    // the caller's type for an entry holding those names.
    return spelledEntry(
      path,
      labels[label],
      kindOfNumber(kind) ?? {},
    ) as LabelTableEntry<Members, Label>;
  });
};

/**
 * The kind of a row standing for `entry`: the number that spells its
 * `origin` and `observes`, or a record of its members other than its path
 * and label where it holds a member, or a value of one, that no number
 * spells. A member holding `undefined` is a member the entry does not hold.
 */
const kindOfEntry = <Members>(
  entry: LabelTableEntry<Members>,
): number | Members => {
  const members: Record<string, unknown> = {};
  let spelled = true;
  for (const [member, value] of Object.entries(entry)) {
    if (member === "path" || member === "label" || value === undefined) {
      continue;
    }
    members[member] = value;
    if (member !== "origin" && member !== "observes") spelled = false;
  }
  const originIndex = LABEL_TABLE_ORIGINS.findIndex((origin) =>
    origin === members.origin
  );
  const classIndex = LABEL_TABLE_CLASSES.findIndex((observes) =>
    observes === members.observes
  );
  // The record holds the members of `entry` other than its path and label,
  // which is what `Members` is the type of.
  return spelled && originIndex >= 0 && classIndex >= 0
    ? originIndex * CLASSES_PER_ORIGIN + classIndex
    : members as Members;
};

/**
 * The table of `entries`: its rows in the order of the entries, each label
 * held once, in the order the entries first hold it, and each path prefix
 * held once, in the order the entries first reach it. A pure function of the
 * entries, so one list of entries has one table.
 *
 * Two labels are one where `labelKey` returns the same string for both, and
 * labels that are the same object are one without asking it. A key that two
 * different labels share would store one of them for both, so `labelKey`
 * has to tell any two apart, as a content hash does.
 */
export const labelTableOf = <Members, Label>(
  entries: readonly LabelTableEntry<Members, Label>[],
  labelKey: (label: Label) => string,
): StoredCfcLabelTable<Members, Label> => {
  const labels: Label[] = [];
  const labelsByIdentity = new Map<Label, number>();
  const labelsByKey = new Map<string, number>();
  const labelIndexOf = (label: Label): number => {
    const known = labelsByIdentity.get(label);
    if (known !== undefined) return known;
    const key = labelKey(label);
    let index = labelsByKey.get(key);
    if (index === undefined) {
      index = labels.length;
      labels.push(label);
      labelsByKey.set(key, index);
    }
    labelsByIdentity.set(label, index);
    return index;
  };

  const paths: StoredLabelTablePathNode[] = [];
  // A node is found by its parent's index and its segment. The index is
  // digits alone, or `-1`, so the first colon ends it whatever the segment
  // holds.
  const nodes = new Map<string, number>();
  const nodesByPath = new Map<readonly string[], number>();
  const pathIndexOf = (path: readonly string[]): number => {
    const known = nodesByPath.get(path);
    if (known !== undefined) return known;
    let node = ROOT_PATH;
    for (const segment of path) {
      const key = `${node}:${segment}`;
      let child = nodes.get(key);
      if (child === undefined) {
        child = paths.length;
        paths.push([node, segment]);
        nodes.set(key, child);
      }
      node = child;
    }
    nodesByPath.set(path, node);
    return node;
  };

  const rows: StoredLabelTableRow<Members>[] = entries.map((entry) => [
    pathIndexOf(entry.path),
    kindOfEntry(entry),
    labelIndexOf(entry.label),
  ]);
  return { version: LABEL_TABLE_MAP_VERSION, labels, paths, entries: rows };
};
