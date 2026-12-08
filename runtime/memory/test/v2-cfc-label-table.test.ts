import { expect } from "@std/expect";
import { hashStringOf } from "@commonfabric/data-model";
import type { FabricValue } from "@commonfabric/api";
import { decodeMemoryBoundary } from "@commonfabric/memory/v2";
import {
  isResolvableLabelTable,
  LABEL_TABLE_CLASSES,
  LABEL_TABLE_MAP_VERSION,
  LABEL_TABLE_ORIGINS,
  labelTableDefect,
  labelTableEntries,
  type LabelTableEntry,
  labelTableOf,
  labelTableRowMembers,
  type StoredCfcLabelTable,
} from "@commonfabric/memory/v2/cfc-label-table";
import { describe, it } from "@commonfabric/test-support/test";

/** What an entry of these tests holds beside its path and its label. */
type Members = {
  readonly origin?: FabricValue;
  readonly observes?: FabricValue;
  readonly refinement?: FabricValue;
};

type Entry = LabelTableEntry<Members, FabricValue>;

type Table = StoredCfcLabelTable<Members, FabricValue>;

const secret = { confidentiality: ["secret"] };
const open = { integrity: ["checked"] };
const held = { $ref: "cid:held" };

/** The table of `entries`, with labels told apart by content hash. */
const tableOf = (entries: readonly Entry[]) =>
  labelTableOf(entries, hashStringOf);

/** The entries `table` stands for, each holding its label as stored. */
const entriesOf = (table: Table) => labelTableEntries(table, table.labels);

/** A table of the given members, for a defect check. */
const table = (
  labels: unknown[],
  paths: unknown[],
  entries: unknown[],
): unknown => ({ version: LABEL_TABLE_MAP_VERSION, labels, paths, entries });

describe("cfc-label-table", () => {
  describe("labelTableOf()", () => {
    it("returns a table of three empty arrays for no entries", () => {
      expect(tableOf([])).toEqual({
        version: 2,
        labels: [],
        paths: [],
        entries: [],
      });
    });

    it("returns each label once, in the order the entries first hold it", () => {
      const built = tableOf([
        { path: ["a"], label: secret },
        { path: ["b"], label: held },
        { path: ["c"], label: { confidentiality: ["secret"] } },
        { path: ["d"], label: { $ref: "cid:held" } },
        { path: ["e"], label: open },
      ]);

      expect(built.labels).toEqual([secret, held, open]);
      expect(built.entries.map((row) => row[2])).toEqual([0, 1, 0, 1, 2]);
    });

    it("returns each path prefix once, a child after its parent", () => {
      const built = tableOf([
        { path: ["a", "b", "c"], label: secret },
        { path: ["a", "b"], label: secret },
        { path: ["a", "d"], label: secret },
        { path: ["a", "b", "c"], label: open },
      ]);

      expect(built.paths).toEqual([[-1, "a"], [0, "b"], [1, "c"], [0, "d"]]);
      expect(built.entries.map((row) => row[0])).toEqual([2, 1, 3, 2]);
    });

    it("returns `-1` as the path of an entry at the root, and holds no node for it", () => {
      const built = tableOf([{ path: [], label: secret }]);

      expect(built.paths).toEqual([]);
      expect(built.entries).toEqual([[-1, 0, 0]]);
    });

    it("returns one node for a segment under one parent, whatever the segment holds", () => {
      const built = tableOf([
        { path: ["0", "1:x"], label: secret },
        { path: ["0:1", "x"], label: secret },
        { path: ["", ""], label: secret },
        { path: ["*", "0"], label: secret },
      ]);

      expect(built.paths).toEqual([
        [-1, "0"],
        [0, "1:x"],
        [-1, "0:1"],
        [2, "x"],
        [-1, ""],
        [4, ""],
        [-1, "*"],
        [6, "0"],
      ]);
    });

    it("returns the kind number `origin * 8 + observes` for an origin and a class the lists spell", () => {
      const kindOf = (members: Members) =>
        tableOf([{ path: [], label: secret, ...members }]).entries[0][1];

      expect(kindOf({})).toBe(0);
      expect(kindOf({ observes: "value" })).toBe(1);
      expect(kindOf({ origin: "declared" })).toBe(8);
      expect(kindOf({ origin: "declared", observes: "value" })).toBe(9);
      expect(kindOf({ origin: "link", observes: "followRef" })).toBe(20);
      expect(kindOf({ origin: "derived", observes: "shape" })).toBe(26);
      expect(kindOf({ origin: "structure", observes: "enumerate" })).toBe(35);
      expect(kindOf({ origin: "minted" })).toBe(40);
      expect(kindOf({ origin: "external-ingest", observes: "value" })).toBe(49);
      expect(
        kindOf({ origin: "label-metadata", observes: "labelMetadata" }),
      ).toBe(61);
    });

    it("returns a kind record for an origin or a class no number spells", () => {
      const built = tableOf([
        { path: [], label: secret, origin: "kept-output", observes: "value" },
        { path: [], label: secret, origin: "declared", observes: "count" },
        { path: [], label: secret, origin: 7 },
      ]);

      expect(built.entries.map((row) => row[1])).toEqual([
        { origin: "kept-output", observes: "value" },
        { origin: "declared", observes: "count" },
        { origin: 7 },
      ]);
    });

    it("returns a kind record holding every member beside the path and the label, for an entry holding more than an origin and a class", () => {
      const built = tableOf([{
        path: ["a"],
        label: secret,
        origin: "derived",
        observes: "value",
        refinement: { view: "summary" },
      }]);

      expect(built.entries[0][1]).toEqual({
        origin: "derived",
        observes: "value",
        refinement: { view: "summary" },
      });
    });

    it("returns the kind of an entry without the members that hold `undefined`", () => {
      const entry = {
        path: [],
        label: secret,
        origin: "derived",
        observes: undefined,
        refinement: undefined,
      } as unknown as Entry;

      expect(tableOf([entry]).entries[0][1]).toBe(24);
    });

    it("returns one slot for labels that are one object, without asking for a key", () => {
      const asked: unknown[] = [];
      const entries: Entry[] = [
        { path: ["a"], label: secret },
        { path: ["b"], label: secret },
        { path: ["c"], label: open },
      ];
      const built = labelTableOf(entries, (label) => {
        asked.push(label);
        return hashStringOf(label);
      });

      expect(built.labels).toEqual([secret, open]);
      expect(asked).toEqual([secret, open]);
    });
  });

  describe("labelTableEntries()", () => {
    it("returns the entries `labelTableOf()` was given, in their order", () => {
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
          { path: ["a", "b"], label: large, origin: "link" },
          { path: ["a", "b", "c", "d", "e"], label: secret, observes: "shape" },
          { path: ["a", "*", "c"], label: open, origin: "structure" },
          { path: ["a", "b"], label: large, origin: "kept-output" },
          {
            path: ["cfc", "labels", "value", "a"],
            label: secret,
            origin: "label-metadata",
            observes: "labelMetadata",
          },
          { path: ["z"], label: {}, origin: "minted", refinement: true },
        ],
      ];

      for (const entries of lists) {
        expect(entriesOf(tableOf(entries))).toEqual(entries);
      }
    });

    it("returns one frozen path array for the rows that name one node", () => {
      const decoded = entriesOf(tableOf([
        { path: ["a", "b"], label: secret, origin: "declared" },
        { path: ["a", "b"], label: open, origin: "derived" },
        { path: [], label: secret },
        { path: [], label: open },
      ]));

      expect(decoded[1].path).toBe(decoded[0].path);
      expect(decoded[3].path).toBe(decoded[2].path);
      expect(Object.isFrozen(decoded[0].path)).toBe(true);
      expect(Object.isFrozen(decoded[2].path)).toBe(true);
    });

    it("returns each entry holding the member of `labels` at its row's label index", () => {
      const built = tableOf([
        { path: ["a"], label: held },
        { path: ["b"], label: secret },
        { path: ["c"], label: held },
      ]);
      const resolved = [{ confidentiality: ["held"] }, secret];

      const decoded = labelTableEntries(built, resolved);

      expect(decoded.map((entry) => entry.label)).toEqual([
        resolved[0],
        secret,
        resolved[0],
      ]);
      expect(decoded[2].label).toBe(decoded[0].label);
    });

    it("returns the members a kind record holds, and none for kind `0`", () => {
      const decoded = entriesOf({
        version: 2,
        labels: [secret],
        paths: [[-1, "a"]],
        entries: [
          [0, { origin: "kept-output", refinement: 1 }, 0],
          [0, {}, 0],
          [0, 0, 0],
        ],
      });

      expect(decoded).toEqual([
        { path: ["a"], label: secret, origin: "kept-output", refinement: 1 },
        { path: ["a"], label: secret },
        { path: ["a"], label: secret },
      ]);
      expect(Object.keys(decoded[2])).toEqual(["path", "label"]);
    });

    it("returns each entry holding the members its kind number spells, and no other", () => {
      const decoded = entriesOf({
        version: 2,
        labels: [secret],
        paths: [],
        entries: [[-1, 0, 0], [-1, 1, 0], [-1, 8, 0], [-1, 25, 0]],
      });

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

    it("returns the path of a node from the root down, for a node under nodes no row names", () => {
      const decoded = entriesOf({
        version: 2,
        labels: [secret],
        paths: [[-1, "a"], [0, "b"], [1, "c"], [0, "d"]],
        entries: [[2, 0, 0], [3, 0, 0], [2, 8, 0]],
      });

      expect(decoded.map((entry) => entry.path)).toEqual([
        ["a", "b", "c"],
        ["a", "d"],
        ["a", "b", "c"],
      ]);
      expect(decoded[2].path).toBe(decoded[0].path);
    });
  });

  describe("labelTableRowMembers()", () => {
    it("returns the origin and the class a kind number spells", () => {
      expect(labelTableRowMembers<Members>([0, 25, 0])).toEqual({
        origin: "derived",
        observes: "value",
      });
      expect(labelTableRowMembers<Members>([0, 61, 0])).toEqual({
        origin: "label-metadata",
        observes: "labelMetadata",
      });
      expect(Object.keys(labelTableRowMembers<Members>([0, 0, 0]))).toEqual(
        [],
      );
    });

    it("returns the record of a row whose kind is one", () => {
      const kind = { origin: "kept-output", refinement: 1 };

      expect(labelTableRowMembers<Members>([0, kind, 0])).toBe(kind);
    });
  });

  describe("labelTableDefect()", () => {
    it("returns `undefined` for a table `labelTableOf()` writes", () => {
      expect(labelTableDefect(tableOf([]))).toBeUndefined();
      expect(
        labelTableDefect(tableOf([
          { path: [], label: secret, origin: "declared", observes: "value" },
          { path: ["a", "b"], label: held, origin: "kept-output" },
        ])),
      ).toBeUndefined();
    });

    it("returns `undefined` for a table holding a label or a path no row names, or a label slot of any value", () => {
      expect(
        labelTableDefect(
          table([secret, open, "label", 3], [[-1, "a"], [0, "b"]], [[
            0,
            9,
            0,
          ]]),
        ),
      ).toBeUndefined();
    });

    it("returns `label-map` for a value that is not a record of the table's version holding the three arrays", () => {
      const whole = { version: 2, labels: [], paths: [], entries: [] };

      for (
        const labelMap of [
          undefined,
          null,
          "table",
          [whole],
          { ...whole, version: 1 },
          { ...whole, version: "2" },
          { version: 2, paths: [], entries: [] },
          { ...whole, labels: {} },
          { ...whole, paths: undefined },
          { ...whole, entries: {} },
          { version: 1, entries: [{ path: ["a"], label: secret }] },
        ]
      ) expect(labelTableDefect(labelMap)).toBe("label-map");
    });

    it("returns `table-path` for a node that is not a pair of an earlier parent and a string segment", () => {
      for (
        const paths of [
          ["a"],
          [[-1]],
          [[-1, "a", "b"]],
          [[-1, 1]],
          [[0, "a"]],
          [[-1, "a"], [1, "b"]],
          [[-1, "a"], [2, "b"], [-1, "c"]],
          [[-2, "a"]],
          [[-1, "a"], [0.5, "b"]],
          [[-1, "a"], ["0", "b"]],
          [{ 0: -1, 1: "a", length: 2 }],
        ]
      ) expect(labelTableDefect(table([secret], paths, []))).toBe("table-path");
    });

    it("returns `table-entry` for a row that is not three members naming a path and a label the table holds", () => {
      for (
        const row of [
          "row",
          [0, 9],
          [0, 9, 0, 0],
          [1, 9, 0],
          [-2, 9, 0],
          [0.5, 9, 0],
          ["0", 9, 0],
          [0, 9, 1],
          [0, 9, -1],
          [0, 9, 0.5],
          [0, 9, "0"],
          { path: ["a"], label: secret },
        ]
      ) {
        expect(labelTableDefect(table([secret], [[-1, "a"]], [row]))).toBe(
          "table-entry",
        );
      }
    });

    it("returns `table-entry` for a kind that is neither a number the lists spell nor a plain record of other members", () => {
      const unspelledClass = LABEL_TABLE_CLASSES.length;
      const unspelledOrigin = LABEL_TABLE_ORIGINS.length * 8;
      const instance =
        (decodeMemoryBoundary('fvj1:{"x":{"/Bytes@1":"AQID"}}') as {
          x: unknown;
        }).x;

      for (
        const kind of [
          unspelledClass,
          7,
          unspelledOrigin,
          -1,
          0.5,
          "9",
          null,
          undefined,
          [],
          ["declared", "value"],
          { path: ["b"] },
          { origin: "declared", label: open },
          instance,
        ]
      ) {
        expect(
          labelTableDefect(table([secret], [[-1, "a"]], [[0, kind, 0]])),
        ).toBe("table-entry");
      }
    });

    it("returns the defect of a path before that of a row", () => {
      expect(
        labelTableDefect(table([secret], [[0, "a"]], [[5, 9, 5]])),
      ).toBe("table-path");
    });
  });

  describe("isResolvableLabelTable()", () => {
    it("returns `true` for a table with no defect, and `false` for one with a defect", () => {
      expect(
        isResolvableLabelTable(table([secret], [[-1, "a"]], [[0, 9, 0]])),
      ).toBe(true);
      expect(
        isResolvableLabelTable(table([secret], [[-1, "a"]], [[0, 9, 1]])),
      ).toBe(false);
    });
  });
});
