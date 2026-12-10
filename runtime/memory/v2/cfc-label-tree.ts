/**
 * The tree form of a stored label map, which a version-3 CFC envelope holds
 * where versions 1 and 2 hold a list of entries
 * (`docs/specs/cfc-stored-envelope.md`, "The tree form"). The entries of one
 * document repeat a few labels and share most of their path prefixes, so the
 * tree form holds each label once, under a name, and each entry as a row in
 * a tree of records that follows the entries' paths:
 *
 *     {
 *       version: 2,
 *       labels: { <name>: <label>, ... },
 *       rows: <node>,
 *     }
 *
 * A node is a record, and `rows` is the node of the root path. A member
 * named `"." + segment` holds the node of the path one segment longer. Every
 * other member is a row: an entry at the node's path. A row named
 * `"k" + number` is an entry whose `origin` and `observes` the number denotes,
 * as `origin * 8 + observes` over {@link LABEL_TREE_ORIGINS} and
 * {@link LABEL_TREE_CLASSES}. A row whose name starts with `{` is an entry
 * no number denotes: the name is the JSON of the entry's members other than
 * its path and label, with its keys in order. A row holds the name of its
 * label in `labels`, or a list of two or more names where the map holds
 * that many entries of one path and kind.
 *
 * A label's name is the start of a key that tells the label from every
 * other, which for a stored envelope is the label's content hash
 * (`cfc-stored-envelope.ts`). {@link LABEL_NAME_LENGTHS} says how long a
 * name is.
 *
 * No member of the form names a position in a list. A write can add,
 * replace or remove one row or one node with everything beneath it, and add
 * or remove one label, by the name of that member alone, and two such
 * writes at different members do not change the same value.
 *
 * {@link labelTreeEntries} reads a tree back as the entries of the list
 * form, in the order a persist writes a list in, so a reader of entries
 * reads either form. {@link labelTreeOf} writes the tree of a list of
 * entries. Nothing here looks inside a label: which values `labels` may
 * hold, and what a label's key is, is decided with the other envelope
 * checks.
 */

import { isObjectNotArray, isPlainObject } from "@commonfabric/js-values/types";
import { encodePointer } from "./path.ts";

/** The `version` of a label map in the tree form. */
export const LABEL_TREE_MAP_VERSION = 2;

/**
 * The origins a row's number denotes, by the number that denotes each.
 * `undefined` is an entry holding no `origin`. The positions are part of the
 * stored format: an origin is added at the end, and none is moved or removed.
 */
export const LABEL_TREE_ORIGINS: readonly (string | undefined)[] = [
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
 * The observation classes a row's number denotes, by the number that denotes
 * each. `undefined` is an entry holding no `observes`. The positions are
 * part of the stored format, as those of {@link LABEL_TREE_ORIGINS} are, and
 * the list holds at most {@link CLASSES_PER_ORIGIN} classes.
 */
export const LABEL_TREE_CLASSES: readonly (string | undefined)[] = [
  undefined,
  "value",
  "shape",
  "enumerate",
  "followRef",
  "labelMetadata",
];

/** How many row numbers each origin takes: one for each class it may hold. */
const CLASSES_PER_ORIGIN = 8;

/**
 * The lengths a label's name is tried at, shortest first, before the whole
 * key is the name. A writer gives a label the shortest of these starts of
 * its key that no other label of the document holds.
 *
 * The first length is the one nearly every label gets. Eight characters of
 * a base64url hash carry 48 bits, so two labels of one document share them
 * only where their hashes agree in all 48, and when they do the second label
 * takes a longer name and nothing is read wrongly. Most of a tree's rows
 * hold nothing but a name, so the length sets most of its size.
 */
export const LABEL_NAME_LENGTHS: readonly number[] = [8, 16, 32];

/**
 * The origin whose entries a stored list holds after those of every other
 * origin: a persist writes the entries that label a document's value, and
 * then its label-metadata templates. Reading a tree gives them in that
 * order.
 */
const LAST_ORIGIN = "label-metadata";

/**
 * What an entry of the list form holds beside its path and its label, with
 * stored values of type `Leaf`. A reader that knows more of an entry than
 * this passes its own type wherever this one is a default.
 */
export type LabelTreeEntryMembers<Leaf = unknown> = {
  readonly origin?: Leaf;
  readonly observes?: Leaf;
};

/** What a row holds: the name of its label, or the names of its labels. */
export type StoredLabelTreeRow = string | readonly string[];

/** A node of a tree's `rows`: child nodes and rows, by member name. */
export type StoredLabelTreeNode = {
  readonly [member: string]: StoredLabelTreeNode | StoredLabelTreeRow;
};

/** A label map in the tree form, whose labels are of type `Label`. */
export type StoredCfcLabelTree<Label = unknown> = {
  readonly version: typeof LABEL_TREE_MAP_VERSION;
  readonly labels: { readonly [name: string]: Label };
  readonly rows: StoredLabelTreeNode;
};

/**
 * An entry a tree's row stands for, as the list form holds one: a path and
 * a label, and the `Members` the row's name holds.
 */
export type LabelTreeEntry<
  Members = LabelTreeEntryMembers,
  Label = unknown,
> = {
  readonly path: readonly string[];
  readonly label: Label;
} & Members;

/**
 * The rule a label map breaks as a tree.
 *
 * - `label-map`: it is not a record of the tree form's map version holding
 *   `labels` and `rows`, each a plain object, and no other member.
 * - `tree-node`: a member of a node is named as neither a child node nor a
 *   row, or a child node is not a plain object. A row's name is a number
 *   that denotes an origin of {@link LABEL_TREE_ORIGINS} and a class of
 *   {@link LABEL_TREE_CLASSES}, or the JSON of a record as
 *   {@link labelTreeRowMember} writes one.
 * - `tree-row`: a row holds neither the name of a label the map holds nor
 *   a list of two or more such names, one at every index.
 */
export type LabelTreeDefect = "label-map" | "tree-node" | "tree-row";

/** The first character of the member name of a child node. */
const CHILD = 46; // "."

/** The first character of the member name of a row no number denotes. */
const RECORD_ROW = 123; // "{"

/**
 * The character a JSON Pointer puts between two segments. A segment that
 * continues a shorter one with a character below this one sorts, as a
 * pointer, before what is beneath the shorter one.
 */
const POINTER_SEPARATOR = 47; // "/"

/** The members a row's number denotes: the names of an origin and a class. */
type NumberedKind = {
  readonly origin?: string;
  readonly observes?: string;
};

/**
 * What a row's member name says of its entries: the members each holds
 * beside its path and label, and the two a list of entries is ordered by,
 * each as the string it is ordered as.
 */
type RowKind = {
  readonly members: Readonly<Record<string, unknown>>;
  readonly numbered: boolean;
  readonly origin: string;
  readonly observes: string;
};

/** The member name of the row each number denotes, at the number's index. */
const NUMBERED_MEMBERS: readonly (string | undefined)[] = LABEL_TREE_ORIGINS
  .flatMap((_, originIndex) =>
    Array.from(
      { length: CLASSES_PER_ORIGIN },
      (_, classIndex) =>
        classIndex < LABEL_TREE_CLASSES.length
          ? `k${originIndex * CLASSES_PER_ORIGIN + classIndex}`
          : undefined,
    )
  );

/**
 * The kind of each row a number denotes, by the row's member name. Built
 * once, for every tree.
 */
const NUMBERED_ROWS = new Map<string, RowKind>(
  LABEL_TREE_ORIGINS.flatMap((origin, originIndex) =>
    LABEL_TREE_CLASSES.map((observes, classIndex): [string, RowKind] => {
      const members: NumberedKind = Object.freeze({
        ...(origin !== undefined ? { origin } : {}),
        ...(observes !== undefined ? { observes } : {}),
      });
      return [`k${originIndex * CLASSES_PER_ORIGIN + classIndex}`, {
        members,
        numbered: true,
        origin: origin ?? "",
        observes: observes ?? "",
      }];
    })
  ),
);

/** The number of each origin a row's number denotes, by the origin. */
const ORIGIN_NUMBERS = new Map<unknown, number>(
  LABEL_TREE_ORIGINS.map((origin, index) => [origin, index]),
);

/** The number of each class a row's number denotes, by the class. */
const CLASS_NUMBERS = new Map<unknown, number>(
  LABEL_TREE_CLASSES.map((observes, index) => [observes, index]),
);

/**
 * Whether `value` is one a row's name can hold for a member of an entry: a
 * string, a finite number other than negative zero, a boolean or `null`,
 * each of which JSON writes and reads back as the same value. JSON writes
 * negative zero as `0`.
 */
const isRowMemberValue = (value: unknown): boolean =>
  value === null || typeof value === "string" || typeof value === "boolean" ||
  (typeof value === "number" && Number.isFinite(value) &&
    !Object.is(value, -0));

/**
 * The member name of the row that holds entries with `members` beside their
 * path and label: the number that denotes them where one does, and otherwise
 * their JSON with the keys in order.
 *
 * @throws TypeError for a member whose value a row's name cannot hold.
 */
const rowMemberOf = (members: Readonly<Record<string, unknown>>): string => {
  const names = Object.keys(members);
  if (names.every((name) => name === "origin" || name === "observes")) {
    const originNumber = ORIGIN_NUMBERS.get(members.origin);
    const classNumber = CLASS_NUMBERS.get(members.observes);
    if (originNumber !== undefined && classNumber !== undefined) {
      return NUMBERED_MEMBERS[originNumber * CLASSES_PER_ORIGIN + classNumber]!;
    }
  }
  for (const name of names) {
    if (!isRowMemberValue(members[name])) {
      throw new TypeError(
        `a label entry's \`${name}\` holds a value the tree form of a label map cannot hold`,
      );
    }
  }
  return JSON.stringify(
    Object.fromEntries(names.sort().map((name) => [name, members[name]])),
  );
};

/**
 * Helper for {@link rowKindOf}, which returns the kind of a row whose member
 * name starts as the JSON of a record does, or `undefined` where the name
 * is not one {@link rowMemberOf} writes.
 */
const recordRowKind = (member: string): RowKind | undefined => {
  let members: unknown;
  try {
    members = JSON.parse(member);
  } catch {
    return undefined;
  }
  // A name is read only as the one a writer gives these members, so one
  // kind has one row in a node. A `path` or a `label` in the name would
  // replace the entry's own.
  if (
    !isPlainObject(members) || Object.hasOwn(members, "path") ||
    Object.hasOwn(members, "label") ||
    !Object.values(members).every(isRowMemberValue) ||
    rowMemberOf(members) !== member
  ) {
    return undefined;
  }
  return {
    members,
    numbered: false,
    origin: typeof members.origin === "string" ? members.origin : "",
    observes: typeof members.observes === "string" ? members.observes : "",
  };
};

/**
 * What the member name of a row says of its entries, or `undefined` for a
 * name that is not a row's.
 */
const rowKindOf = (member: string): RowKind | undefined =>
  NUMBERED_ROWS.get(member) ??
    (member.charCodeAt(0) === RECORD_ROW ? recordRowKind(member) : undefined);

/**
 * The first rule `labelMap` breaks as a tree, in the order a walk of its
 * nodes visits them, or `undefined` for a tree whose every row names labels
 * the tree holds. What `labels` holds under each name, and whether a name
 * is one its label may have, is not checked.
 */
export const labelTreeDefect = (
  labelMap: unknown,
): LabelTreeDefect | undefined => {
  if (
    !isObjectNotArray(labelMap) ||
    labelMap.version !== LABEL_TREE_MAP_VERSION ||
    !isPlainObject(labelMap.labels) || !isPlainObject(labelMap.rows)
  ) {
    return "label-map";
  }
  // A member the form does not define is one no reader of a tree reads, so
  // a map holding one is not held to be a tree.
  for (const member of Object.keys(labelMap)) {
    if (member !== "version" && member !== "labels" && member !== "rows") {
      return "label-map";
    }
  }
  const labels = labelMap.labels;
  const isName = (value: unknown): boolean =>
    typeof value === "string" && Object.hasOwn(labels, value);
  // Checked index by index: a list with nothing at an index holds no name
  // there, and `every()` would pass over the index.
  const isNameList = (value: readonly unknown[]): boolean => {
    if (value.length < 2) return false;
    for (let index = 0; index < value.length; index++) {
      if (!(index in value) || !isName(value[index])) return false;
    }
    return true;
  };
  // A stack of the nodes still to check, so a tree of any depth is checked
  // without a call for each level. A node reached a second time is a node
  // of no tree: stored JSON cannot hold one, and a value in memory that
  // holds a node beneath itself would be walked without end.
  const pending: Readonly<Record<string, unknown>>[] = [labelMap.rows];
  const visited = new Set<unknown>([labelMap.rows]);
  while (pending.length > 0) {
    const node = pending.pop()!;
    for (const member of Object.keys(node)) {
      const value = node[member];
      if (member.charCodeAt(0) === CHILD) {
        if (!isPlainObject(value) || visited.has(value)) return "tree-node";
        visited.add(value);
        pending.push(value);
        continue;
      }
      if (rowKindOf(member) === undefined) return "tree-node";
      if (Array.isArray(value) ? !isNameList(value) : !isName(value)) {
        return "tree-row";
      }
    }
  }
  return undefined;
};

/**
 * Whether `labelMap` is a tree {@link labelTreeDefect} finds no defect in.
 * The narrowing says nothing of what `labels` holds under each name.
 */
export const isResolvableLabelTree = (
  labelMap: unknown,
): labelMap is StoredCfcLabelTree => labelTreeDefect(labelMap) === undefined;

/**
 * Whether `name` is a name the label whose key is `key` may have: a start
 * of the key, at least as long as the shortest of
 * {@link LABEL_NAME_LENGTHS} or the whole of a shorter key. A label with no
 * key has no name.
 */
export const isLabelNameFor = (
  name: string,
  key: string | undefined,
): boolean =>
  key !== undefined &&
  name.length >= Math.min(LABEL_NAME_LENGTHS[0], key.length) &&
  key.startsWith(name);

/**
 * The first name in `labels`, in the record's order, that is not a name
 * its label may have ({@link isLabelNameFor}), or `undefined` where every
 * name is. `labelKey` returns the key of a label, or `undefined` for a label
 * that has none.
 */
export const misnamedLabelIn = <Label>(
  labels: { readonly [name: string]: Label },
  labelKey: (label: Label) => string | undefined,
): string | undefined => {
  for (const name of Object.keys(labels)) {
    if (!isLabelNameFor(name, labelKey(labels[name]))) return name;
  }
  return undefined;
};

/**
 * The rows of `tree` whose members `matches` returns `true` for, each as
 * the path of its node and the members its name holds beside a path and a
 * label. A path is built for a row that matches and for no other, so asking
 * for the rows of a rare kind costs a walk of the tree and little more.
 * Takes a tree {@link labelTreeDefect} finds no defect in.
 */
export const labelTreeRowsWhere = <Members>(
  tree: StoredCfcLabelTree,
  matches: (members: Members) => boolean,
): { readonly path: readonly string[]; readonly members: Members }[] => {
  const found: { path: readonly string[]; members: Members }[] = [];
  const segments: string[] = [];
  // A stack of the nodes being walked, each with the members still to
  // visit, so a tree of any depth is walked without a call for each level.
  const walked: {
    readonly node: StoredLabelTreeNode;
    readonly members: readonly string[];
    next: number;
  }[] = [{ node: tree.rows, members: Object.keys(tree.rows), next: 0 }];
  while (walked.length > 0) {
    const frame = walked[walked.length - 1];
    if (frame.next === frame.members.length) {
      // The root has no segment, and popping an empty list does nothing.
      walked.pop();
      segments.pop();
      continue;
    }
    const member = frame.members[frame.next++];
    if (member.charCodeAt(0) === CHILD) {
      segments.push(member.slice(1));
      const child = frame.node[member] as StoredLabelTreeNode;
      walked.push({ node: child, members: Object.keys(child), next: 0 });
      continue;
    }
    // A row's name holds the members of an entry other than its path and
    // label, which is what `Members` is the caller's type for.
    const members = rowKindOf(member)!.members as Members;
    if (matches(members)) found.push({ path: segments.slice(), members });
  }
  return found;
};

/**
 * Helper for {@link labelTreeEntries}, which returns the entry a row with a
 * number stands for. Each of the four combinations of members is written as
 * its own literal, so an entry holds the members it has and no room for
 * others, and holds no member the list form would not.
 */
const numberedEntry = <Label>(
  path: readonly string[],
  label: Label,
  { origin, observes }: NumberedKind,
): { path: readonly string[]; label: Label } & NumberedKind => {
  if (origin === undefined) {
    return observes === undefined ? { path, label } : { path, label, observes };
  }
  return observes === undefined
    ? { path, label, origin }
    : { path, label, origin, observes };
};

/** Orders two strings as a list of entries orders a member of each. */
const compareStrings = (left: string, right: string): number =>
  left < right ? -1 : left > right ? 1 : 0;

/**
 * Orders the member names of two rows of one node as a list of entries
 * orders the entries they stand for: by origin, then by class, each as a
 * string and an absent one as the empty string. Two rows no number denotes
 * can agree in both, and are then ordered by their names.
 */
const compareRowMembers = (left: string, right: string): number => {
  const leftKind = rowKindOf(left)!;
  const rightKind = rowKindOf(right)!;
  return compareStrings(leftKind.origin, rightKind.origin) ||
    compareStrings(leftKind.observes, rightKind.observes) ||
    compareStrings(left, right);
};

/**
 * The entries the rows of `tree` stand for, each holding the label `labels`
 * holds under the row's name. Passing the tree's own `labels` gives the
 * entries as the list form would store them; a reader that resolves each
 * stored label once passes the resolved labels instead, under the same
 * names.
 *
 * The entries come in the order a persist writes a list in. The entries of
 * every origin but `label-metadata` come first and those of that origin
 * after them, and each group is ordered by path as a JSON Pointer, then by
 * origin, then by class. The order does not depend on the order the tree
 * holds its members in.
 *
 * The rows of one node share one frozen path array, and rows that name the
 * same label share that label. Takes a tree {@link labelTreeDefect} finds
 * no defect in.
 */
export const labelTreeEntries = <Members, Label>(
  tree: StoredCfcLabelTree,
  labels: { readonly [name: string]: Label },
): LabelTreeEntry<Members, Label>[] => {
  type Entry = LabelTreeEntry<Members, Label>;
  const first: Entry[] = [];
  const last: Entry[] = [];
  // Whether the walk below visited the nodes in the order of their
  // pointers. It visits a node's children in the order of their member
  // names, which is the order of their pointers except in the two cases
  // marked below.
  let inPointerOrder = true;
  // The path of the node being entered.
  const segments: string[] = [];
  type Walked = {
    readonly node: StoredLabelTreeNode;
    readonly children: readonly string[];
    next: number;
  };
  // Adds the entries of the rows of `node`, and returns the node with its
  // children still to visit, in the order of their member names.
  const enter = (node: StoredLabelTreeNode): Walked => {
    const rows: string[] = [];
    const children: string[] = [];
    for (const member in node) {
      (member.charCodeAt(0) === CHILD ? children : rows).push(member);
    }
    if (rows.length > 0) {
      if (rows.length > 1) rows.sort(compareRowMembers);
      // One array for the entries of the node, made only for a node that
      // holds a row. The copy is of the length of the path, where the
      // array the walk grows a segment at a time keeps room for more.
      const path: readonly string[] = Object.freeze(segments.slice());
      for (const member of rows) {
        const kind = rowKindOf(member)!;
        const held = node[member] as StoredLabelTreeRow;
        const names = typeof held === "string" ? [held] : held;
        const entries = kind.origin === LAST_ORIGIN ? last : first;
        for (const name of names) {
          // A row's number denotes an origin and a class by name, and
          // `Members` is the caller's type for an entry holding those
          // names.
          entries.push(
            (kind.numbered
              ? numberedEntry(path, labels[name], kind.members)
              : { path, label: labels[name], ...kind.members }) as Entry,
          );
        }
      }
    }
    if (children.length > 1) children.sort();
    return { node, children, next: 0 };
  };
  // A stack of the nodes being walked, so a tree of any depth is read
  // without a call for each level.
  const walked: Walked[] = [enter(tree.rows)];
  while (walked.length > 0) {
    const frame = walked[walked.length - 1];
    if (frame.next === frame.children.length) {
      // The root has no segment, and popping an empty list does nothing.
      walked.pop();
      segments.pop();
      continue;
    }
    const index = frame.next++;
    const { children } = frame;
    const member = children[index];
    // A pointer escapes these two characters, which changes how a
    // segment holding one is ordered.
    if (member.includes("~") || member.includes("/")) inPointerOrder = false;
    // A segment that continues the one before it with a character below
    // the separator has a pointer that sorts before those beneath the
    // shorter segment, which this walk has already visited.
    if (index > 0) {
      const before = children[index - 1];
      if (
        member.startsWith(before) &&
        member.charCodeAt(before.length) < POINTER_SEPARATOR
      ) {
        inPointerOrder = false;
      }
    }
    segments.push(member.slice(1));
    walked.push(enter(frame.node[member] as StoredLabelTreeNode));
  }
  if (!inPointerOrder) {
    sortAsStoredList(first);
    sortAsStoredList(last);
  }
  return last.length === 0 ? first : first.concat(last);
};

/**
 * Helper for {@link labelTreeEntries}, which puts `entries` in the order a
 * persist writes the entries of one group in: by path as a JSON Pointer,
 * then by origin, then by class. Entries that agree in all three keep the
 * order they are in.
 */
const sortAsStoredList = <Members, Label>(
  entries: LabelTreeEntry<Members, Label>[],
): void => {
  const orderedAs = (member: unknown): string =>
    typeof member === "string" ? member : "";
  const keyed = entries.map((entry) => {
    const held: Readonly<Record<string, unknown>> = entry;
    return {
      entry,
      pointer: encodePointer(entry.path),
      origin: orderedAs(held.origin),
      observes: orderedAs(held.observes),
    };
  });
  keyed.sort((left, right) =>
    compareStrings(left.pointer, right.pointer) ||
    compareStrings(left.origin, right.origin) ||
    compareStrings(left.observes, right.observes)
  );
  for (let index = 0; index < keyed.length; index++) {
    entries[index] = keyed[index].entry;
  }
};

/**
 * The member name of the row an entry of the list form is held in: the
 * number that denotes its `origin` and `observes`, or the JSON of its members
 * other than its path and label where it holds a member, or a value of one,
 * that no number denotes. A member holding `undefined` is a member the entry
 * does not hold.
 *
 * @throws TypeError for a member whose value a row's name cannot hold: one
 *   that is not a string, a finite number, a boolean or `null`.
 */
export const labelTreeRowMember = <Members>(
  entry: LabelTreeEntry<Members>,
): string => {
  const held: Readonly<Record<string, unknown>> = entry;
  let numbered = true;
  for (const member in held) {
    if (
      member !== "path" && member !== "label" && member !== "origin" &&
      member !== "observes" && held[member] !== undefined
    ) {
      numbered = false;
      break;
    }
  }
  if (numbered) {
    const originNumber = ORIGIN_NUMBERS.get(held.origin);
    const classNumber = CLASS_NUMBERS.get(held.observes);
    if (originNumber !== undefined && classNumber !== undefined) {
      return NUMBERED_MEMBERS[originNumber * CLASSES_PER_ORIGIN + classNumber]!;
    }
  }
  const members: Record<string, unknown> = {};
  for (const [member, value] of Object.entries(held)) {
    if (member !== "path" && member !== "label" && value !== undefined) {
      members[member] = value;
    }
  }
  return rowMemberOf(members);
};

/**
 * The tree of `entries`: each label held once, in the order the entries
 * first hold it, and each row in the node of its entry's path, in the order
 * of the entries. A pure function of its arguments, so one list of entries
 * has one tree for one `held`.
 *
 * Two labels are one where `labelKey` returns the same string for both, and
 * labels that are the same object are one without asking it. A key that two
 * different labels share would store one of them for both, so `labelKey`
 * has to tell any two apart, as a content hash does.
 *
 * A label's name is a start of its key. `held` is the `labels` of the tree
 * the document already stores, where it stores one. A label `held` holds
 * keeps the name it has there. Any other label gets the shortest of
 * {@link LABEL_NAME_LENGTHS} at which the start of its key is not the name
 * of another label, in this tree or in `held`, and the whole key where none
 * is free. So a name `held` gives to one label is never given to another,
 * whether or not the tree still holds the first.
 *
 * @throws TypeError as {@link labelTreeRowMember} does, and for a label
 *   whose whole key is the name of another label. Keys of one length, as
 *   content hashes are, never give that: a whole key is then no start of
 *   another.
 */
export const labelTreeOf = <Members, Label>(
  entries: readonly LabelTreeEntry<Members, Label>[],
  labelKey: (label: Label) => string,
  held: { readonly [name: string]: Label } = {},
): StoredCfcLabelTree<Label> => {
  const labels = new Map<string, Label>();
  const keysByName = new Map<string, string>();
  const namesByKey = new Map<string, string>();
  const namesByIdentity = new Map<Label, string>();
  const heldKeys = new Map<string, string | undefined>();
  const heldKeyOf = (name: string): string | undefined => {
    if (!Object.hasOwn(held, name)) return undefined;
    let key = heldKeys.get(name);
    if (key === undefined) {
      key = labelKey(held[name]);
      heldKeys.set(name, key);
    }
    return key;
  };
  const nameFor = (key: string): string => {
    let free: string | undefined;
    for (const length of [...LABEL_NAME_LENGTHS, key.length]) {
      const start = key.slice(0, length);
      // A name this tree has given was given to another label: this one
      // has none yet.
      if (keysByName.has(start)) continue;
      const heldKey = heldKeyOf(start);
      if (heldKey === key) return start;
      if (heldKey === undefined) free ??= start;
    }
    if (free === undefined) {
      throw new TypeError(
        "a label's whole key is the name of another label of its label map",
      );
    }
    return free;
  };
  const nameOf = (label: Label): string => {
    const known = namesByIdentity.get(label);
    if (known !== undefined) return known;
    const key = labelKey(label);
    let name = namesByKey.get(key);
    if (name === undefined) {
      name = nameFor(key);
      keysByName.set(name, key);
      namesByKey.set(key, name);
      labels.set(name, label);
    }
    namesByIdentity.set(label, name);
    return name;
  };

  const rows: Record<string, unknown> = {};
  const nodesByPath = new Map<readonly string[], Record<string, unknown>>();
  const nodeOf = (path: readonly string[]): Record<string, unknown> => {
    const known = nodesByPath.get(path);
    if (known !== undefined) return known;
    let node = rows;
    for (const segment of path) {
      const member = `.${segment}`;
      let child = node[member] as Record<string, unknown> | undefined;
      if (child === undefined) node[member] = child = {};
      node = child;
    }
    nodesByPath.set(path, node);
    return node;
  };
  for (const entry of entries) {
    const node = nodeOf(entry.path);
    const member = labelTreeRowMember(entry);
    const name = nameOf(entry.label);
    const row = node[member] as string | string[] | undefined;
    node[member] = row === undefined
      ? name
      : typeof row === "string"
      ? [row, name]
      : [...row, name];
  }
  return {
    version: LABEL_TREE_MAP_VERSION,
    // A name is a member whatever string it is: built from pairs, the
    // record holds each as its own member.
    labels: Object.fromEntries(labels),
    rows: rows as StoredLabelTreeNode,
  };
};

/**
 * The member writes that take one tree to another, with every path given
 * beneath the member of the label map it is in.
 *
 * - `labels`: the labels to add, by name.
 * - `rows`: the rows to write, each at the path of its member beneath
 *   `rows`, with what the row holds afterwards, or with no `row` where the
 *   member is removed.
 * - `nodes`: the nodes to remove with everything beneath them, each at the
 *   path of its member beneath `rows`.
 * - `size`: roughly how many characters of JSON the patch operations that
 *   write `rows` and `nodes` take (`members`), and how many the rows of the
 *   tree take afterwards (`whole`), for a writer that writes `rows` whole
 *   where that is the smaller write. Both count a character of a name as
 *   one, whatever JSON writes it as.
 * - `unusedLabels`: how many labels the tree holds after these writes that
 *   none of its rows names, for a writer that bounds them.
 */
export type LabelTreeWrites<Label = unknown> = {
  readonly labels: { readonly [name: string]: Label };
  readonly rows: readonly {
    readonly path: readonly string[];
    readonly row?: StoredLabelTreeRow;
  }[];
  readonly nodes: readonly (readonly string[])[];
  readonly size: { readonly members: number; readonly whole: number };
  readonly unusedLabels: number;
};

/**
 * The characters of a patch operation that adds or replaces a member
 * beneath the rows of an envelope's label map, beside the member's path
 * beneath `rows` and its value: `{"op":"add","path":"/cfc/labelMap/rows`,
 * `","value":`, `}`, and the comma after it.
 */
const WRITE_OPERATION_SIZE = 50;

/** As {@link WRITE_OPERATION_SIZE}, of an operation that removes a member. */
const REMOVE_OPERATION_SIZE = 44;

/** Helper for {@link labelTreeWrites}: the characters of the JSON of `row`. */
const rowSize = (row: StoredLabelTreeRow): number => {
  if (typeof row === "string") return row.length + 2;
  // The brackets, and each name in its quotes with a comma before all but
  // the first. A row's list holds two names or more.
  let size = 1;
  for (const name of row) size += name.length + 3;
  return size;
};

/**
 * The path, beneath `rows`, of the node that holds the entries of `path`: a
 * member per segment, each named as a child member is.
 */
export const labelTreeNodePath = (path: readonly string[]): string[] =>
  path.map((segment) => `.${segment}`);

/**
 * The member writes that take the tree `from` to the rows of the tree `to`,
 * for a writer that changes a stored tree in place where {@link labelTreeOf}
 * alone would have it store the whole of `to`.
 *
 * Both trees are ones {@link labelTreeDefect} finds no defect in, and `to`
 * is built with the labels of `from` held, so a name both hold names one
 * label.
 *
 * A row is written by its own member wherever it is: one beneath a node
 * `from` lacks is not written as part of that node, so two writers that add
 * rows beneath one new node write different members. A node of `from` that
 * `to` lacks is removed whole, since no row is left beneath it.
 *
 * A label is added and never removed. A label of `from` that no row of `to`
 * names stays in the written tree, where a reader reads past it: removing it
 * could leave a row that another writer adds at the same time naming
 * nothing. So the tree these writes leave holds the rows of `to`, and the
 * labels of both trees. The labels of `from` that `to` does not hold are
 * the ones no row names afterwards, and `unusedLabels` counts them: only a
 * write of the whole label map removes them.
 */
export const labelTreeWrites = <Label>(
  from: StoredCfcLabelTree<Label>,
  to: StoredCfcLabelTree<Label>,
): LabelTreeWrites<Label> => {
  const rows: { path: readonly string[]; row?: StoredLabelTreeRow }[] = [];
  const nodes: (readonly string[])[] = [];
  // The braces of `rows`, and then of each node as the walk enters it.
  let whole = 2;
  let members = 0;
  // The path, beneath `rows`, of the node being compared, and the
  // characters of that path as a pointer.
  const path: string[] = [];
  let pathSize = 0;
  // A stack of the nodes being compared, each a node of `to` with the node
  // `from` holds at its path and the members still to compare, so trees of
  // any depth are compared without a call for each level.
  const walked: {
    readonly before: StoredLabelTreeNode | undefined;
    readonly after: StoredLabelTreeNode;
    readonly members: readonly string[];
    next: number;
  }[] = [{
    before: from.rows,
    after: to.rows,
    members: Object.keys(to.rows),
    next: 0,
  }];
  while (walked.length > 0) {
    const frame = walked[walked.length - 1];
    const { before, after } = frame;
    if (frame.next === frame.members.length) {
      // Every member of the node of `to` is compared: what is left is the
      // members of the node of `from` that `to` lacks.
      for (const member of before === undefined ? [] : Object.keys(before)) {
        if (Object.hasOwn(after, member)) continue;
        if (member.charCodeAt(0) === CHILD) {
          nodes.push([...path, member]);
        } else {
          rows.push({ path: [...path, member] });
        }
        members += REMOVE_OPERATION_SIZE + pathSize + member.length + 1;
      }
      // The root has no member name, and nothing is popped for it.
      walked.pop();
      const left = path.pop();
      if (left !== undefined) pathSize -= left.length + 1;
      continue;
    }
    const member = frame.members[frame.next++];
    // The name in its quotes, the colon, and the comma after the member.
    whole += member.length + 4;
    const held = before !== undefined && Object.hasOwn(before, member)
      ? before[member]
      : undefined;
    if (member.charCodeAt(0) === CHILD) {
      const child = after[member] as StoredLabelTreeNode;
      path.push(member);
      pathSize += member.length + 1;
      whole += 2;
      walked.push({
        before: held as StoredLabelTreeNode | undefined,
        after: child,
        members: Object.keys(child),
        next: 0,
      });
      continue;
    }
    const row = after[member] as StoredLabelTreeRow;
    const size = rowSize(row);
    whole += size;
    if (held !== undefined && isSameRow(held as StoredLabelTreeRow, row)) {
      continue;
    }
    rows.push({ path: [...path, member], row });
    members += WRITE_OPERATION_SIZE + pathSize + member.length + 1 + size;
  }
  let unusedLabels = 0;
  for (const name of Object.keys(from.labels)) {
    if (!Object.hasOwn(to.labels, name)) unusedLabels++;
  }
  return {
    // Built from pairs, so the record holds every name as a member of its
    // own, `__proto__` included.
    labels: Object.fromEntries(
      Object.entries(to.labels).filter(([name]) =>
        !Object.hasOwn(from.labels, name)
      ),
    ),
    rows,
    nodes,
    size: { members, whole },
    unusedLabels,
  };
};

/** Helper for {@link labelTreeWrites}, which compares what two rows hold. */
const isSameRow = (a: StoredLabelTreeRow, b: StoredLabelTreeRow): boolean => {
  if (typeof a === "string" || typeof b === "string") return a === b;
  return a.length === b.length && a.every((name, index) => name === b[index]);
};
