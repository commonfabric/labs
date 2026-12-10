import { expect } from "@std/expect";
import { hashStringOf } from "@commonfabric/data-model";
import type { FabricValue } from "@commonfabric/api";
import { decodeMemoryBoundary } from "@commonfabric/memory/v2";
import {
  isLabelNameFor,
  isResolvableLabelTree,
  LABEL_NAME_LENGTHS,
  LABEL_TREE_CLASSES,
  LABEL_TREE_ORIGINS,
  labelTreeDefect,
  labelTreeEntries,
  type LabelTreeEntry,
  labelTreeNodePath,
  labelTreeOf,
  labelTreeRowMember,
  labelTreeRowsWhere,
  labelTreeWrites,
  misnamedLabelIn,
  type StoredCfcLabelTree,
  type StoredLabelTreeNode,
} from "@commonfabric/memory/v2/cfc-label-tree";
import { describe, it } from "@commonfabric/test-support/test";

/** What an entry of these tests holds beside its path and its label. */
type Members = {
  readonly origin?: FabricValue;
  readonly observes?: FabricValue;
  readonly refinement?: FabricValue;
};

type Entry = LabelTreeEntry<Members, FabricValue>;

const secret = { confidentiality: ["secret"] };
const open = { integrity: ["checked"] };
const held = { $ref: "cid:held" };

/** The name a label gets where no other label of its tree shares it. */
const nameOf = (label: FabricValue): string =>
  hashStringOf(label).slice(0, LABEL_NAME_LENGTHS[0]);

const SECRET = nameOf(secret);
const OPEN = nameOf(open);
const HELD = nameOf(held);

/** The tree of `entries`, with labels told apart by content hash. */
const treeOf = (entries: readonly Entry[]) =>
  labelTreeOf(entries, hashStringOf);

/** The entries `tree` stands for, each holding its label as stored. */
const entriesOf = (tree: StoredCfcLabelTree<FabricValue>) =>
  labelTreeEntries<Members, FabricValue>(tree, tree.labels);

/** A tree of the given members, for a defect check. */
const tree = (labels: unknown, rows: unknown): unknown => ({
  version: 2,
  labels,
  rows,
});

/** A tree holding `secret` under its name, with the given rows. */
const treeWith = (
  rows: StoredLabelTreeNode,
): StoredCfcLabelTree<FabricValue> => ({
  version: 2,
  labels: { [SECRET]: secret },
  rows,
});

/**
 * A label of the collision tests, which is told from another by `key`
 * alone, so a test decides how much of their keys two labels share.
 */
type Keyed = { readonly key: string };

const keyOf = (label: Keyed): string => label.key;

// Four keys that agree in their first 8, 16 and 32 characters, in turn.
const SHARED_8 = "abcdefgh";
const SHARED_16 = `${SHARED_8}BBBBBBBB`;
const SHARED_32 = `${SHARED_16}0123456789abcdef`;
const first: Keyed = { key: `${SHARED_8}AAAAAAAA0123456789abcdef-first` };
const second: Keyed = { key: `${SHARED_16}zzzzzzzzzzzzzzzz-second` };
const third: Keyed = { key: `${SHARED_32}-third` };
const fourth: Keyed = { key: `${SHARED_32}-fourth` };

describe("cfc-label-tree", () => {
  describe("labelTreeOf()", () => {
    it("returns a tree of no labels and no rows for no entries", () => {
      expect(treeOf([])).toEqual({ version: 2, labels: {}, rows: {} });
    });

    it("returns each label once, under the first 8 characters of its key, in the order the entries first hold it", () => {
      const built = treeOf([
        { path: ["a"], label: secret },
        { path: ["b"], label: held },
        { path: ["c"], label: { confidentiality: ["secret"] } },
        { path: ["d"], label: { $ref: "cid:held" } },
        { path: ["e"], label: open },
      ]);

      expect(Object.entries(built.labels)).toEqual([
        [SECRET, secret],
        [HELD, held],
        [OPEN, open],
      ]);
      expect(built.rows).toEqual({
        ".a": { k0: SECRET },
        ".b": { k0: HELD },
        ".c": { k0: SECRET },
        ".d": { k0: HELD },
        ".e": { k0: OPEN },
      });
    });

    it("returns each path prefix as one node, and a row as a member of the node of its path", () => {
      const built = treeOf([
        { path: ["a", "b", "c"], label: secret },
        { path: ["a", "b"], label: secret },
        { path: ["a", "d"], label: secret },
        { path: ["a", "b", "c"], label: open, origin: "declared" },
      ]);

      expect(built.rows).toEqual({
        ".a": {
          ".b": { ".c": { k0: SECRET, k8: OPEN }, k0: SECRET },
          ".d": { k0: SECRET },
        },
      });
    });

    it("returns a row of an entry at the root as a member of `rows`", () => {
      expect(treeOf([{ path: [], label: secret }]).rows).toEqual({
        k0: SECRET,
      });
    });

    it("returns one node for a segment under one parent, whatever the segment holds", () => {
      const built = treeOf([
        { path: ["0", "k0"], label: secret },
        { path: ["", ""], label: secret },
        { path: ["__proto__", "constructor"], label: secret },
        { path: [".a", "{}"], label: secret },
      ]);

      expect(built.rows).toEqual({
        ".0": { ".k0": { k0: SECRET } },
        ".": { ".": { k0: SECRET } },
        ".__proto__": { ".constructor": { k0: SECRET } },
        "..a": { ".{}": { k0: SECRET } },
      });
      expect(Object.keys(built.rows)).toEqual([
        ".0",
        ".",
        ".__proto__",
        "..a",
      ]);
      expect(entriesOf(built).map(({ path }) => path)).toEqual([
        [".a", "{}"],
        ["", ""],
        ["0", "k0"],
        ["__proto__", "constructor"],
      ]);
    });

    it("returns the row name `k` and `origin * 8 + observes` for an origin and a class the lists hold", () => {
      const rowOf = (members: Members) =>
        Object.keys(treeOf([{ path: [], label: secret, ...members }]).rows)[0];

      expect(rowOf({})).toBe("k0");
      expect(rowOf({ observes: "value" })).toBe("k1");
      expect(rowOf({ origin: "declared" })).toBe("k8");
      expect(rowOf({ origin: "declared", observes: "value" })).toBe("k9");
      expect(rowOf({ origin: "link", observes: "followRef" })).toBe("k20");
      expect(rowOf({ origin: "derived", observes: "shape" })).toBe("k26");
      expect(rowOf({ origin: "structure", observes: "enumerate" })).toBe("k35");
      expect(rowOf({ origin: "minted" })).toBe("k40");
      expect(rowOf({ origin: "external-ingest", observes: "value" })).toBe(
        "k49",
      );
      expect(
        rowOf({ origin: "label-metadata", observes: "labelMetadata" }),
      ).toBe("k61");
    });

    it("returns as a row's name the JSON of the entry's other members, keys in order, for an entry no number denotes", () => {
      const built = treeOf([
        { path: [], label: secret, origin: "kept-output", observes: "value" },
        { path: [], label: secret, origin: "declared", observes: "count" },
        { path: [], label: secret, origin: 7 },
        {
          path: [],
          label: secret,
          refinement: true,
          origin: "derived",
          observes: "value",
        },
      ]);

      expect(Object.keys(built.rows)).toEqual([
        '{"observes":"value","origin":"kept-output"}',
        '{"observes":"count","origin":"declared"}',
        '{"origin":7}',
        '{"observes":"value","origin":"derived","refinement":true}',
      ]);
    });

    it("returns the row name of an entry without the members that hold `undefined`", () => {
      const entry = {
        path: [],
        label: secret,
        origin: "derived",
        observes: undefined,
        refinement: undefined,
      } as unknown as Entry;

      expect(treeOf([entry]).rows).toEqual({ k24: SECRET });
    });

    it("returns a row holding a list of names for entries of one path and kind, in the order of the entries", () => {
      const built = treeOf([
        { path: ["a"], label: secret, origin: "derived" },
        { path: ["a"], label: open, origin: "derived" },
        { path: ["a"], label: secret, origin: "derived" },
      ]);

      expect(built.rows).toEqual({ ".a": { k24: [SECRET, OPEN, SECRET] } });
    });

    it("returns one name for labels that are one object, without asking for a key", () => {
      const asked: unknown[] = [];
      const entries: Entry[] = [
        { path: ["a"], label: secret },
        { path: ["b"], label: secret },
        { path: ["c"], label: open },
      ];
      const built = labelTreeOf(entries, (label) => {
        asked.push(label);
        return hashStringOf(label);
      });

      expect(Object.keys(built.labels)).toEqual([SECRET, OPEN]);
      expect(asked).toEqual([secret, open]);
    });

    it("returns the whole key as the name of a label whose key is shorter than the first length", () => {
      const built = labelTreeOf(
        [{ path: [], label: { key: "abc" } }],
        keyOf,
      );

      expect(built).toEqual({
        version: 2,
        labels: { abc: { key: "abc" } },
        rows: { k0: "abc" },
      });
    });

    it("returns a longer start of the key as the name of a label whose shorter starts name other labels", () => {
      const built = labelTreeOf(
        [
          { path: ["a"], label: first },
          { path: ["b"], label: second },
          { path: ["c"], label: third },
          { path: ["d"], label: fourth },
        ],
        keyOf,
      );

      expect(Object.entries(built.labels)).toEqual([
        [SHARED_8, first],
        [SHARED_16, second],
        [SHARED_32, third],
        [fourth.key, fourth],
      ]);
      expect(built.rows).toEqual({
        ".a": { k0: SHARED_8 },
        ".b": { k0: SHARED_16 },
        ".c": { k0: SHARED_32 },
        ".d": { k0: fourth.key },
      });
    });

    it("returns the same name for two labels with one key", () => {
      const built = labelTreeOf(
        [
          { path: ["a"], label: first },
          { path: ["b"], label: { key: first.key } },
        ],
        keyOf,
      );

      expect(built.labels).toEqual({ [SHARED_8]: first });
      expect(built.rows).toEqual({
        ".a": { k0: SHARED_8 },
        ".b": { k0: SHARED_8 },
      });
    });

    describe("with the labels a stored tree holds", () => {
      it("returns a longer name for a label whose short name the stored tree gives to another label, and leaves that label out", () => {
        const built = labelTreeOf(
          [{ path: ["a"], label: second }],
          keyOf,
          { [SHARED_8]: first },
        );

        expect(built).toEqual({
          version: 2,
          labels: { [SHARED_16]: second },
          rows: { ".a": { k0: SHARED_16 } },
        });
      });

      it("returns the name the stored tree holds a label under, where a shorter one is free", () => {
        const built = labelTreeOf(
          [{ path: ["a"], label: { key: second.key } }],
          keyOf,
          { [SHARED_16]: second },
        );

        expect(built.labels).toEqual({ [SHARED_16]: { key: second.key } });
        expect(built.rows).toEqual({ ".a": { k0: SHARED_16 } });
      });

      it("returns the short name for a label the stored tree holds under it", () => {
        const built = labelTreeOf(
          [{ path: ["a"], label: { key: first.key } }],
          keyOf,
          { [SHARED_8]: first, other: { key: "other" } },
        );

        expect(Object.keys(built.labels)).toEqual([SHARED_8]);
      });

      it("returns a name of the stored tree for no label but the one it holds there, whatever the order of the entries", () => {
        const stored = { [SHARED_8]: second, [SHARED_16]: third };
        const built = labelTreeOf(
          [
            { path: ["a"], label: first },
            { path: ["b"], label: third },
            { path: ["c"], label: second },
          ],
          keyOf,
          stored,
        );

        expect(Object.entries(built.labels)).toEqual([
          [first.key.slice(0, 16), first],
          [SHARED_16, third],
          [SHARED_8, second],
        ]);
      });

      it("asks for the key of a stored label only where a new label's name could be its own", () => {
        const asked: Keyed[] = [];
        labelTreeOf(
          [{ path: ["a"], label: second }],
          (label: Keyed) => {
            asked.push(label);
            return label.key;
          },
          { [SHARED_8]: first, unrelated: { key: "unrelated" } },
        );

        expect(asked).toEqual([second, first]);
      });

      it("returns a name every object inherits a member of, where the stored tree holds no label under it", () => {
        const built = labelTreeOf(
          [{ path: ["a"], label: { key: "toString-and-more" } }],
          keyOf,
          {},
        );

        expect(Object.keys(built.labels)).toEqual(["toString"]);
      });
    });

    it("throws a `TypeError` for a label whose whole key is the name another label of the tree holds", () => {
      // Keys of one length never give this. These two differ in length, and
      // the shorter is the start the longer is named by.
      const long: Keyed = { key: `${SHARED_8}-long` };
      const short: Keyed = { key: SHARED_8 };

      expect(() =>
        labelTreeOf([{ path: ["a"], label: long }, {
          path: ["b"],
          label: short,
        }], keyOf)
      ).toThrow(TypeError);
    });

    it("throws a `TypeError` for a label whose whole key is a name the stored tree gives to another label", () => {
      const long: Keyed = { key: `${SHARED_8}-long` };
      const short: Keyed = { key: SHARED_8 };

      expect(() =>
        labelTreeOf([{ path: [], label: short }], keyOf, { [SHARED_8]: long })
      ).toThrow(TypeError);
    });

    it("throws a `TypeError` for an entry holding a member whose value a row's name cannot hold", () => {
      for (
        const refinement of [
          { view: "summary" },
          ["summary"],
          Number.NaN,
          Number.POSITIVE_INFINITY,
          -0,
        ]
      ) {
        expect(() => treeOf([{ path: [], label: secret, refinement }]))
          .toThrow(TypeError);
      }
    });
  });

  describe("labelTreeEntries()", () => {
    it("returns the entries `labelTreeOf()` was given, where they are in the order a persist writes them in", () => {
      const large = {
        confidentiality: [{
          type: "https://commonfabric.org/2026/cfc/atoms/User",
          subject: "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK",
        }],
        integrity: [{ type: "TransformedBy", name: "summary" }],
      };
      const lists: Entry[][] = [
        [],
        [{ path: [], label: secret }],
        [
          { path: [], label: secret, origin: "declared", observes: "value" },
          { path: ["a"], label: held, origin: "derived", observes: "value" },
          { path: ["a", "*", "c"], label: open, origin: "structure" },
          { path: ["a", "b"], label: large, origin: "kept-output" },
          { path: ["a", "b"], label: large, origin: "link" },
          { path: ["a", "b", "c", "d", "e"], label: secret, observes: "shape" },
          { path: ["z"], label: {}, origin: "minted", refinement: true },
          {
            path: ["cfc", "labels", "value", "a"],
            label: secret,
            origin: "label-metadata",
            observes: "labelMetadata",
          },
        ],
      ];

      for (const entries of lists) {
        expect(entriesOf(treeOf(entries))).toEqual(entries);
      }
    });

    it("returns the entries ordered by path as a JSON Pointer, then origin, then class, an absent one as the empty string", () => {
      const decoded = entriesOf(treeOf([
        { path: ["b"], label: secret, origin: "link" },
        { path: ["b"], label: secret, origin: "derived", observes: "value" },
        { path: ["b"], label: secret, origin: "derived", observes: "shape" },
        { path: ["b"], label: secret, observes: "value" },
        { path: ["b"], label: secret },
        { path: ["b"], label: secret, origin: "derived" },
        { path: ["a", "z"], label: secret },
        { path: ["a"], label: secret },
        { path: [], label: secret },
      ]));

      expect(decoded.map(({ path, origin, observes }) => [
        path.join("/"),
        origin,
        observes,
      ])).toEqual([
        ["", undefined, undefined],
        ["a", undefined, undefined],
        ["a/z", undefined, undefined],
        ["b", undefined, undefined],
        ["b", undefined, "value"],
        ["b", "derived", undefined],
        ["b", "derived", "shape"],
        ["b", "derived", "value"],
        ["b", "link", undefined],
      ]);
    });

    it("returns the same entries in the same order for trees that hold the same members in another order", () => {
      const inOrder = treeWith({
        k0: SECRET,
        ".a": { k0: SECRET, k24: SECRET, ".b": { k8: SECRET } },
        ".c": { k0: SECRET },
      });
      const shuffled = treeWith({
        ".c": { k0: SECRET },
        ".a": { ".b": { k8: SECRET }, k24: SECRET, k0: SECRET },
        k0: SECRET,
      });

      expect(entriesOf(shuffled)).toEqual(entriesOf(inOrder));
      expect(entriesOf(inOrder).map(({ path }) => path.join("/"))).toEqual([
        "",
        "a",
        "a",
        "a/b",
        "c",
      ]);
    });

    it("returns a path before those beneath a shorter segment it continues with a character below the separator", () => {
      const decoded = entriesOf(treeOf([
        { path: ["a"], label: secret },
        { path: ["a", "x"], label: secret },
        { path: ["a-b"], label: secret },
        { path: ["a.b", "y"], label: secret },
        { path: ["ab"], label: secret },
      ]));

      expect(decoded.map(({ path }) => path)).toEqual([
        ["a"],
        ["a-b"],
        ["a.b", "y"],
        ["a", "x"],
        ["ab"],
      ]);
    });

    it("returns a path with a segment a pointer escapes where its escaped pointer sorts", () => {
      const decoded = entriesOf(treeOf([
        { path: ["a/b"], label: secret },
        { path: ["a~b"], label: secret },
        { path: ["a~"], label: secret },
        { path: ["az"], label: secret },
        { path: ["a", "b"], label: secret },
      ]));

      // As pointers: `/a/b`, `/az`, `/a~0`, `/a~0b`, `/a~1b`.
      expect(decoded.map(({ path }) => path)).toEqual([
        ["a", "b"],
        ["az"],
        ["a~"],
        ["a~b"],
        ["a/b"],
      ]);
    });

    it("returns the entries of the `label-metadata` origin after those of every other origin", () => {
      const template = {
        path: ["cfc", "labels", "value"],
        label: secret,
        origin: "label-metadata",
        observes: "labelMetadata",
      };
      const decoded = entriesOf(treeOf([
        template,
        { path: ["cfc"], label: secret },
        { path: ["cfc", "labels", "value"], label: open, origin: "derived" },
        { path: ["value"], label: secret },
        { ...template, path: ["cfc", "labels"] },
      ]));

      expect(decoded).toEqual([
        { path: ["cfc"], label: secret },
        { path: ["cfc", "labels", "value"], label: open, origin: "derived" },
        { path: ["value"], label: secret },
        { ...template, path: ["cfc", "labels"] },
        template,
      ]);
    });

    it("returns one frozen path array for the rows of one node", () => {
      const decoded = entriesOf(treeOf([
        { path: [], label: secret },
        { path: [], label: open, origin: "declared" },
        { path: ["a", "b"], label: secret, origin: "declared" },
        { path: ["a", "b"], label: open, origin: "derived" },
      ]));

      expect(decoded[1].path).toBe(decoded[0].path);
      expect(decoded[3].path).toBe(decoded[2].path);
      expect(Object.isFrozen(decoded[0].path)).toBe(true);
      expect(Object.isFrozen(decoded[2].path)).toBe(true);
    });

    it("returns each entry holding the member of `labels` under its row's name", () => {
      const built = treeOf([
        { path: ["a"], label: held },
        { path: ["b"], label: secret },
        { path: ["c"], label: held },
      ]);
      const resolved = {
        [HELD]: { confidentiality: ["held"] },
        [SECRET]: secret,
      };

      const decoded = labelTreeEntries<Members, FabricValue>(built, resolved);

      expect(decoded.map((entry) => entry.label)).toEqual([
        resolved[HELD],
        secret,
        resolved[HELD],
      ]);
      expect(decoded[2].label).toBe(decoded[0].label);
    });

    it("returns an entry for each name of a row holding a list, in the list's order", () => {
      const decoded = entriesOf({
        version: 2,
        labels: { [SECRET]: secret, [OPEN]: open },
        rows: { ".a": { k24: [OPEN, SECRET, OPEN], k0: SECRET } },
      });

      expect(decoded).toEqual([
        { path: ["a"], label: secret },
        { path: ["a"], label: open, origin: "derived" },
        { path: ["a"], label: secret, origin: "derived" },
        { path: ["a"], label: open, origin: "derived" },
      ]);
    });

    it("returns the members a row's JSON name holds, ordered as the entries of its origin and class", () => {
      const decoded = entriesOf(treeWith({
        ".a": {
          '{"origin":"kept-output","refinement":1}': SECRET,
          '{"observes":"value","origin":"derived","refinement":"b"}': SECRET,
          '{"observes":"value","origin":"derived","refinement":"a"}': SECRET,
          '{"refinement":null}': SECRET,
          k25: SECRET,
        },
      }));

      expect(decoded).toEqual([
        { path: ["a"], label: secret, refinement: null },
        { path: ["a"], label: secret, origin: "derived", observes: "value" },
        {
          path: ["a"],
          label: secret,
          origin: "derived",
          observes: "value",
          refinement: "a",
        },
        {
          path: ["a"],
          label: secret,
          origin: "derived",
          observes: "value",
          refinement: "b",
        },
        { path: ["a"], label: secret, origin: "kept-output", refinement: 1 },
      ]);
    });

    it("returns each entry holding the members its row's number denotes, and no other", () => {
      const decoded = entriesOf(
        treeWith({ k0: SECRET, k1: SECRET, k8: SECRET, k25: SECRET }),
      );

      expect(decoded.map((entry) => Object.keys(entry))).toEqual([
        ["path", "label"],
        ["path", "label", "observes"],
        ["path", "label", "origin"],
        ["path", "label", "origin", "observes"],
      ]);
      expect(decoded[1].observes).toBe("value");
      expect(decoded[2].origin).toBe("declared");
      expect([decoded[3].origin, decoded[3].observes]).toEqual([
        "derived",
        "value",
      ]);
    });

    it("returns no entry for a node that holds no row", () => {
      expect(entriesOf(treeWith({ ".a": { ".b": {} }, ".c": {} }))).toEqual(
        [],
      );
    });

    it("returns the entry of a row nested deeper than a call for each level could read", () => {
      const depth = 100_000;
      let rows: StoredLabelTreeNode = { k9: SECRET };
      for (let level = 0; level < depth; level++) rows = { ".a": rows };

      const decoded = entriesOf(treeWith(rows));

      expect(decoded.length).toBe(1);
      expect(decoded[0].path.length).toBe(depth);
      expect(decoded[0].path.every((segment) => segment === "a")).toBe(true);
      expect(decoded[0].label).toBe(secret);
    });
  });

  describe("labelTreeRowMember()", () => {
    it("returns the row name of an entry, whatever its path and label", () => {
      expect(
        labelTreeRowMember<Members>({
          path: ["a", "b"],
          label: open,
          origin: "derived",
          observes: "value",
        }),
      ).toBe("k25");
      expect(
        labelTreeRowMember<Members>({
          path: [],
          label: secret,
          origin: "kept-output",
        }),
      ).toBe('{"origin":"kept-output"}');
    });
  });

  describe("labelTreeRowsWhere()", () => {
    it("returns the path and the members of each row the predicate matches", () => {
      const built = treeWith({
        k0: SECRET,
        ".cfc": {
          ".labels": {
            k61: SECRET,
            ".value": { k61: [SECRET, SECRET], k25: SECRET },
          },
        },
        ".value": { k56: SECRET, '{"origin":"label-metadata","x":1}': SECRET },
      });

      expect(
        labelTreeRowsWhere<Members>(
          built,
          (members) => members.origin === "label-metadata",
        ),
      ).toEqual([
        {
          path: ["cfc", "labels"],
          members: { origin: "label-metadata", observes: "labelMetadata" },
        },
        {
          path: ["cfc", "labels", "value"],
          members: { origin: "label-metadata", observes: "labelMetadata" },
        },
        { path: ["value"], members: { origin: "label-metadata" } },
        { path: ["value"], members: { origin: "label-metadata", x: 1 } },
      ]);
    });

    it("returns no row for a predicate that matches none", () => {
      expect(labelTreeRowsWhere(treeWith({ k0: SECRET }), () => false))
        .toEqual([]);
    });

    it("returns a row nested deeper than a call for each level could read", () => {
      const depth = 100_000;
      let rows: StoredLabelTreeNode = { k9: SECRET };
      for (let level = 0; level < depth; level++) rows = { ".a": rows };

      const found = labelTreeRowsWhere(treeWith(rows), () => true);

      expect(found.length).toBe(1);
      expect(found[0].path.length).toBe(depth);
      expect(found[0].members).toEqual({
        origin: "declared",
        observes: "value",
      });
    });
  });

  describe("labelTreeDefect()", () => {
    it("returns `undefined` for a tree `labelTreeOf()` writes", () => {
      expect(labelTreeDefect(treeOf([]))).toBeUndefined();
      expect(
        labelTreeDefect(treeOf([
          { path: [], label: secret, origin: "declared", observes: "value" },
          { path: ["a", "b"], label: held, origin: "kept-output" },
          { path: ["a", "b"], label: open, origin: "kept-output" },
        ])),
      ).toBeUndefined();
    });

    it("returns `undefined` for a tree holding a label no row names, a node holding no row, or a label of any value under any name", () => {
      expect(
        labelTreeDefect(tree(
          { [SECRET]: secret, unused: open, "": "label", n: 3 },
          { ".a": { ".b": {}, k9: SECRET, k0: ["", "n"] }, ".c": {} },
        )),
      ).toBeUndefined();
    });

    it("returns `label-map` for a value that is not a record of the tree's version holding `labels` and `rows` as plain objects", () => {
      const whole = { version: 2, labels: {}, rows: {} };
      const instance =
        (decodeMemoryBoundary('fvj1:{"x":{"/Bytes@1":"AQID"}}') as {
          x: unknown;
        }).x;

      for (
        const labelMap of [
          undefined,
          null,
          "tree",
          [whole],
          { ...whole, version: 1 },
          { ...whole, version: "2" },
          { version: 2, rows: {} },
          { version: 2, labels: {} },
          { ...whole, labels: [] },
          { ...whole, rows: [] },
          { ...whole, labels: instance },
          { ...whole, rows: instance },
          { version: 1, entries: [{ path: ["a"], label: secret }] },
          { version: 2, labels: [secret], paths: [], entries: [[-1, 0, 0]] },
        ]
      ) expect(labelTreeDefect(labelMap)).toBe("label-map");
    });

    it("returns `label-map` for a tree holding a member beside `version`, `labels` and `rows`", () => {
      const whole = { version: 2, labels: { [SECRET]: secret }, rows: {} };

      for (
        const extra of [
          { entries: [] },
          { entries: [{ path: 0, label: 0 }] },
          { documentEntries: [] },
          { note: undefined },
        ]
      ) expect(labelTreeDefect({ ...whole, ...extra })).toBe("label-map");
    });

    it("returns `tree-node` for a node held at two places, beneath itself or beside itself", () => {
      const cyclic: Record<string, unknown> = { k9: SECRET };
      cyclic[".a"] = cyclic;
      const shared = { k9: SECRET };

      expect(labelTreeDefect(tree({ [SECRET]: secret }, cyclic)))
        .toBe("tree-node");
      expect(
        labelTreeDefect(
          tree({ [SECRET]: secret }, { ".a": shared, ".b": shared }),
        ),
      ).toBe("tree-node");
    });

    it("returns `tree-node` for a child node that is not a plain object", () => {
      const instance =
        (decodeMemoryBoundary('fvj1:{"x":{"/Bytes@1":"AQID"}}') as {
          x: unknown;
        }).x;

      for (const child of [SECRET, null, 3, [], [SECRET, SECRET], instance]) {
        expect(labelTreeDefect(tree({ [SECRET]: secret }, { ".a": child })))
          .toBe("tree-node");
        expect(
          labelTreeDefect(
            tree({ [SECRET]: secret }, { ".a": { ".b": child } }),
          ),
        ).toBe("tree-node");
      }
    });

    it("returns `tree-node` for a member whose name is neither a child's nor a row's", () => {
      const unlistedClass = `k${LABEL_TREE_CLASSES.length}`;
      const unlistedOrigin = `k${LABEL_TREE_ORIGINS.length * 8}`;

      for (
        const member of [
          "a",
          "",
          "k",
          "k-1",
          "k01",
          "k0.5",
          "k7",
          unlistedClass,
          unlistedOrigin,
          "K0",
          "0",
          "path",
          "{",
          "{}x",
          '{"origin":"declared"}',
          '{"observes":"value","origin":"derived"}',
          '{"origin":"kept-output","observes":"value"}',
          '{ "origin": "kept-output" }',
          '{"origin":"kept-output","path":["b"]}',
          '{"label":{},"origin":"kept-output"}',
          '{"origin":{"name":"kept-output"}}',
          '{"origin":["kept-output"]}',
          "{}",
          '["origin"]',
        ]
      ) {
        expect(
          labelTreeDefect(tree({ [SECRET]: secret }, { [member]: SECRET })),
        )
          .toBe("tree-node");
      }
    });

    it("returns `tree-row` for a row that holds neither a name of the tree nor a list of two or more of them", () => {
      for (
        const row of [
          "missing",
          0,
          null,
          {},
          { name: SECRET },
          [],
          [SECRET],
          [SECRET, "missing"],
          [SECRET, 0],
          "toString",
          ["constructor", SECRET],
        ]
      ) {
        expect(
          labelTreeDefect(tree({ [SECRET]: secret }, { ".a": { k9: row } })),
        )
          .toBe("tree-row");
      }
    });

    it("returns `tree-row` for a row holding a list with no name at one of its indexes", () => {
      // `every()` passes over an index that holds nothing, so a check
      // written with it finds every name of this list to be a label's.
      const row = [SECRET, SECRET, SECRET];
      delete row[1];

      expect(labelTreeDefect(tree({ [SECRET]: secret }, { ".a": { k9: row } })))
        .toBe("tree-row");
    });

    it("returns `undefined` for a tree nested deeper than a call for each level could check", () => {
      let rows: Record<string, unknown> = { k0: SECRET };
      for (let depth = 0; depth < 20_000; depth++) rows = { ".a": rows };

      expect(labelTreeDefect(tree({ [SECRET]: secret }, rows))).toBeUndefined();
    });
  });

  describe("isResolvableLabelTree()", () => {
    it("returns `true` for a tree with no defect, and `false` for one with a defect", () => {
      expect(isResolvableLabelTree(tree({ [SECRET]: secret }, { k9: SECRET })))
        .toBe(true);
      expect(isResolvableLabelTree(tree({ [SECRET]: secret }, { k9: OPEN })))
        .toBe(false);
    });
  });

  describe("isLabelNameFor()", () => {
    const key = hashStringOf(secret);

    it("returns `true` for a start of the key of 8 characters or more", () => {
      for (const length of [8, 9, 16, 32, key.length]) {
        expect(isLabelNameFor(key.slice(0, length), key)).toBe(true);
      }
    });

    it("returns `false` for a start of the key shorter than 8 characters", () => {
      for (const length of [0, 1, 7]) {
        expect(isLabelNameFor(key.slice(0, length), key)).toBe(false);
      }
    });

    it("returns `false` for a name that is not a start of the key", () => {
      expect(isLabelNameFor(key.slice(1, 9), key)).toBe(false);
      expect(isLabelNameFor(`${key}x`, key)).toBe(false);
      expect(isLabelNameFor(hashStringOf(open).slice(0, 8), key)).toBe(false);
    });

    it("returns `true` for the whole of a key shorter than 8 characters, and `false` for a start of it", () => {
      expect(isLabelNameFor("abc", "abc")).toBe(true);
      expect(isLabelNameFor("ab", "abc")).toBe(false);
      expect(isLabelNameFor("", "")).toBe(true);
    });

    it("returns `false` for a label with no key", () => {
      expect(isLabelNameFor(key.slice(0, 8), undefined)).toBe(false);
      expect(isLabelNameFor("", undefined)).toBe(false);
    });
  });

  describe("misnamedLabelIn()", () => {
    it("returns `undefined` for the labels of a tree `labelTreeOf()` writes", () => {
      const built = labelTreeOf(
        [
          { path: ["a"], label: first },
          { path: ["b"], label: second },
          { path: ["c"], label: third },
          { path: ["d"], label: fourth },
        ],
        keyOf,
      );

      expect(misnamedLabelIn(built.labels, keyOf)).toBeUndefined();
    });

    it("returns the first name that is not a start of its label's key", () => {
      expect(
        misnamedLabelIn(
          {
            [SHARED_8]: first,
            [SHARED_16]: first,
            [SHARED_32]: second,
          },
          keyOf,
        ),
      ).toBe(SHARED_16);
    });

    it("returns the name of a label with no key", () => {
      expect(
        misnamedLabelIn(
          { [SHARED_8]: first, [SHARED_16]: second },
          (label) => label === second ? undefined : label.key,
        ),
      ).toBe(SHARED_16);
    });
  });

  describe("labelTreeNodePath()", () => {
    it("returns the members that lead to the node holding a path's rows", () => {
      const built = treeOf([{ path: ["a", "", "0"], label: secret }]);

      const path = labelTreeNodePath(["a", "", "0"]);

      expect(path).toEqual([".a", ".", ".0"]);
      expect(built.rows).toEqual({ ".a": { ".": { ".0": { k0: SECRET } } } });
    });

    it("returns no member for the root path", () => {
      expect(labelTreeNodePath([])).toEqual([]);
    });
  });

  describe("labelTreeWrites()", () => {
    /** The tree `writes` leave of `from`: its labels added, its rows written. */
    const written = (
      from: StoredCfcLabelTree<FabricValue>,
      writes: ReturnType<typeof labelTreeWrites<FabricValue>>,
    ): StoredCfcLabelTree<FabricValue> => {
      const rows = structuredClone(from.rows) as Record<string, unknown>;
      const parentOf = (path: readonly string[]): Record<string, unknown> => {
        let node = rows;
        for (const member of path.slice(0, -1)) {
          node = (node[member] ??= {}) as Record<string, unknown>;
        }
        return node;
      };
      for (const path of writes.nodes) delete parentOf(path)[path.at(-1)!];
      for (const { path, row } of writes.rows) {
        if (row === undefined) delete parentOf(path)[path.at(-1)!];
        else parentOf(path)[path.at(-1)!] = row;
      }
      return {
        version: 2,
        labels: { ...from.labels, ...writes.labels },
        rows: rows as StoredLabelTreeNode,
      };
    };

    /** What `writes` change, without the sizes they are estimated at. */
    const changesOf = (
      { labels, rows, nodes }: ReturnType<typeof labelTreeWrites<FabricValue>>,
    ) => ({ labels, rows, nodes });

    /** The tree of `entries` with the labels of `from` held. */
    const treeAfter = (
      from: StoredCfcLabelTree<FabricValue>,
      entries: readonly Entry[],
    ) => labelTreeOf(entries, hashStringOf, from.labels);

    const base: readonly Entry[] = [
      { path: ["a", "b"], origin: "declared", label: secret },
      { path: ["a", "c"], origin: "derived", label: secret },
      { path: ["d"], origin: "derived", label: open },
    ];

    it("returns no write for a tree of the same rows", () => {
      const from = treeOf(base);

      expect(changesOf(labelTreeWrites(from, treeAfter(from, base)))).toEqual({
        labels: {},
        rows: [],
        nodes: [],
      });
    });

    it("returns a row added beneath a stored node at the path of its member", () => {
      const from = treeOf(base);
      const to = treeAfter(from, [
        ...base,
        { path: ["a", "c"], origin: "declared", label: secret },
      ]);

      expect(changesOf(labelTreeWrites(from, to))).toEqual({
        labels: {},
        rows: [{ path: [".a", ".c", "k8"], row: SECRET }],
        nodes: [],
      });
    });

    it("returns each row beneath a node the starting tree lacks at its own path", () => {
      const from = treeOf(base);
      const to = treeAfter(from, [
        ...base,
        { path: ["e", "f"], origin: "derived", label: secret },
        { path: ["e", "g"], origin: "derived", label: open },
      ]);

      expect(labelTreeWrites(from, to).rows).toEqual([
        { path: [".e", ".f", "k24"], row: SECRET },
        { path: [".e", ".g", "k24"], row: OPEN },
      ]);
      expect(labelTreeWrites(from, to).nodes).toEqual([]);
    });

    it("returns a row whose label changed with the label it holds afterwards", () => {
      const from = treeOf(base);
      const to = treeAfter(from, [
        base[0],
        { path: ["a", "c"], origin: "derived", label: open },
        base[2],
      ]);

      expect(changesOf(labelTreeWrites(from, to))).toEqual({
        labels: {},
        rows: [{ path: [".a", ".c", "k24"], row: OPEN }],
        nodes: [],
      });
    });

    it("returns a label the starting tree lacks, by its name", () => {
      const from = treeOf(base);
      const to = treeAfter(from, [
        ...base,
        { path: ["d"], origin: "declared", label: held },
      ]);

      expect(changesOf(labelTreeWrites(from, to))).toEqual({
        labels: { [HELD]: held },
        rows: [{ path: [".d", "k8"], row: HELD }],
        nodes: [],
      });
    });

    it("returns a removed row with no `row`, where its node keeps another member", () => {
      const from = treeOf([
        ...base,
        { path: ["d"], origin: "declared", label: secret },
      ]);
      const to = treeAfter(from, base);

      expect(changesOf(labelTreeWrites(from, to))).toEqual({
        labels: {},
        rows: [{ path: [".d", "k8"] }],
        nodes: [],
      });
    });

    it("returns the highest node left with no row as a node to remove, and no row beneath it", () => {
      const from = treeOf([
        ...base,
        { path: ["e", "f", "g"], origin: "derived", label: secret },
        { path: ["e", "f", "h"], origin: "derived", label: secret },
      ]);
      const to = treeAfter(from, base);

      expect(changesOf(labelTreeWrites(from, to))).toEqual({
        labels: {},
        rows: [],
        nodes: [[".e"]],
      });
    });

    it("returns no removal of a label that no row names afterwards", () => {
      const from = treeOf(base);
      const to = treeAfter(from, base.slice(0, 2));

      const writes = labelTreeWrites(from, to);

      expect(changesOf(writes)).toEqual({
        labels: {},
        rows: [],
        nodes: [[".d"]],
      });
      expect(Object.keys(written(from, writes).labels)).toEqual([
        SECRET,
        OPEN,
      ]);
    });

    it("returns as `unusedLabels` how many labels of the starting tree no row names afterwards", () => {
      const from = treeOf(base);

      expect(labelTreeWrites(from, treeAfter(from, base)).unusedLabels).toBe(0);
      expect(
        labelTreeWrites(from, treeAfter(from, base.slice(0, 2))).unusedLabels,
      ).toBe(1);
      expect(labelTreeWrites(from, treeAfter(from, [])).unusedLabels).toBe(2);
    });

    it("counts in `unusedLabels` a label the starting tree held that no row of it named", () => {
      // The tree the first write leaves holds `open`, which no row names.
      const first = treeOf(base);
      const left = written(
        first,
        labelTreeWrites(first, treeAfter(first, base.slice(0, 2))),
      );
      const to = treeAfter(left, [
        ...base.slice(0, 2),
        { path: ["e"], origin: "derived", label: { integrity: ["other"] } },
      ]);

      const writes = labelTreeWrites(left, to);

      expect(Object.keys(writes.labels).length).toBe(1);
      expect(writes.unusedLabels).toBe(1);
    });

    it("returns a row of two names where it held one", () => {
      const from = treeOf(base);
      const to = treeAfter(from, [
        ...base,
        { path: ["d"], origin: "derived", label: secret },
      ]);

      expect(changesOf(labelTreeWrites(from, to))).toEqual({
        labels: {},
        rows: [{ path: [".d", "k24"], row: [OPEN, SECRET] }],
        nodes: [],
      });
    });

    it("returns an empty node of the starting tree as a node to remove", () => {
      const from = treeWith({ ".a": { ".b": {}, k24: SECRET } });
      const to = treeWith({ ".a": { k24: SECRET } });

      expect(labelTreeWrites(from, to).nodes).toEqual([[".a", ".b"]]);
    });

    it("returns as `size.whole` the characters of the JSON of the rows it was computed for, and one more for each node that holds a member", () => {
      const from = treeOf(base);
      const to = treeAfter(from, [
        { path: [], origin: "derived", label: secret },
        { path: [], origin: "derived", label: open },
        { path: ["a", "b"], origin: "declared", label: secret },
      ]);

      // The root, `a` and `a.b` each hold a member.
      expect(labelTreeWrites(from, to).size.whole).toBe(
        JSON.stringify(to.rows).length + 3,
      );
      expect(labelTreeWrites(from, treeOf([])).size.whole).toBe(2);
    });

    it("returns as `size.members` the characters of the patch operations that add its rows and remove its rows and nodes, each with a comma after it", () => {
      const from = treeOf(base);
      const to = treeAfter(from, [
        base[0],
        { path: ["a", "b"], origin: "derived", label: [secret, open][1] },
        { path: ["a", "b"], origin: "derived", label: secret },
        { path: ["e", "f"], origin: "derived", observes: "value", label: open },
      ]);
      const pointer = (path: readonly string[]) =>
        `/cfc/labelMap/rows/${path.join("/")}`;

      const writes = labelTreeWrites(from, to);
      const operations = [
        ...writes.nodes.map((path) => ({ op: "remove", path: pointer(path) })),
        ...writes.rows.map(({ path, row }) =>
          row === undefined
            ? { op: "remove", path: pointer(path) }
            : { op: "add", path: pointer(path), value: row }
        ),
      ];

      // The JSON of the list has two brackets, and no comma after its last
      // operation.
      expect(writes.rows.length + writes.nodes.length).toBe(4);
      expect(writes.size.members).toBe(JSON.stringify(operations).length - 1);
    });

    it("returns a `size.members` of 0 for a tree of the same rows", () => {
      const from = treeOf(base);

      expect(labelTreeWrites(from, treeAfter(from, base)).size.members).toBe(0);
    });

    it("returns the row that differs between trees nested deeper than a call for each level could compare", () => {
      const depth = 100_000;
      const nested = (row: StoredLabelTreeNode): StoredLabelTreeNode => {
        let rows = row;
        for (let level = 0; level < depth; level++) rows = { ".a": rows };
        return rows;
      };
      const from = treeWith(nested({ k9: SECRET }));
      const to = treeWith(nested({ k9: SECRET, k24: SECRET }));

      const writes = labelTreeWrites(from, to);

      expect(writes.rows.length).toBe(1);
      expect(writes.rows[0].path.length).toBe(depth + 1);
      expect(writes.rows[0].path.at(-1)).toBe("k24");
      expect(writes.rows[0].row).toBe(SECRET);
      expect(writes.nodes).toEqual([]);
    });

    it("leaves a tree that reads as the entries of the tree it was computed for", () => {
      const from = treeOf([
        ...base,
        { path: ["e", "f"], origin: "derived", label: secret },
        { path: [], origin: "structure", observes: "shape", label: open },
      ]);
      const after: readonly Entry[] = [
        { path: ["a", "b"], origin: "declared", label: held },
        { path: ["a", "c"], origin: "derived", label: secret },
        { path: ["a", "c", "x"], origin: "link", label: held },
        { path: ["z"], refinement: 3, label: secret },
      ];
      const to = treeAfter(from, after);

      const left = written(from, labelTreeWrites(from, to));

      expect(labelTreeDefect(left)).toBeUndefined();
      expect(left.rows).toEqual(to.rows);
      expect(entriesOf(left)).toEqual(entriesOf(to));
    });
  });
});
