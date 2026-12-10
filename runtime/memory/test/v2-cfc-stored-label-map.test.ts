import { expect } from "@std/expect";
import {
  resolveStoredLabel,
  storedConfidentiality,
  storedLabelMapEntries,
} from "../v2/cfc-stored-label-map.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("cfc-stored-label-map", () => {
  describe("storedLabelMapEntries()", () => {
    it("returns each record entry's four members, and no entry that is not a record", () => {
      const cfc = {
        labelMap: {
          entries: [
            {
              path: ["a"],
              origin: "derived",
              observes: "value",
              label: { confidentiality: ["secret"] },
              extra: true,
            },
            "entry",
            ["entry"],
          ],
        },
      };
      expect(storedLabelMapEntries(cfc)).toEqual([{
        path: ["a"],
        origin: "derived",
        observes: "value",
        label: { confidentiality: ["secret"] },
      }]);
    });

    it("returns no entry for a member holding no label map", () => {
      for (
        const cfc of [
          undefined,
          [],
          {},
          { labelMap: [] },
          { labelMap: { entries: {} } },
        ]
      ) expect(storedLabelMapEntries(cfc)).toEqual([]);
    });

    it("returns the entries the rows of a version-3 tree stand for, each with its four members, in the order of a stored list", () => {
      const cfc = {
        version: 3,
        labelMap: {
          version: 2,
          labels: {
            secret: { confidentiality: ["secret"] },
            held: { $ref: "cid:held" },
          },
          rows: {
            ".a": {
              ".b": { k25: "held" },
              '{"extra":true,"origin":"kept-output"}': "secret",
              k0: "held",
            },
            k9: "secret",
          },
        },
      };

      expect(storedLabelMapEntries(cfc)).toEqual([
        {
          path: [],
          origin: "declared",
          observes: "value",
          label: { confidentiality: ["secret"] },
        },
        {
          path: ["a"],
          origin: undefined,
          observes: undefined,
          label: { $ref: "cid:held" },
        },
        {
          path: ["a"],
          origin: "kept-output",
          observes: undefined,
          label: { confidentiality: ["secret"] },
        },
        {
          path: ["a", "b"],
          origin: "derived",
          observes: "value",
          label: { $ref: "cid:held" },
        },
      ]);
    });

    it("returns one entry for each name of a row that holds a list of names", () => {
      const cfc = {
        version: 3,
        labelMap: {
          version: 2,
          labels: { one: { integrity: ["one"] }, two: { integrity: ["two"] } },
          rows: { ".a": { k9: ["two", "one"] } },
        },
      };

      expect(storedLabelMapEntries(cfc).map((entry) => entry.label)).toEqual([
        { integrity: ["two"] },
        { integrity: ["one"] },
      ]);
    });

    it("returns the entries of a version-3 tree whose labels are held under names that are not starts of their content hashes", () => {
      // This reader decides nothing by a label's name: a commit that writes
      // such a tree is refused, and the readers of an envelope refuse one.

      const cfc = {
        version: 3,
        labelMap: {
          version: 2,
          labels: { "": { confidentiality: ["secret"] } },
          rows: { k9: "" },
        },
      };

      expect(storedLabelMapEntries(cfc)).toEqual([{
        path: [],
        origin: "declared",
        observes: "value",
        label: { confidentiality: ["secret"] },
      }]);
    });

    it("returns no entry for a version-3 member whose tree holds a row that names no label of it, or a member no reader reads, or that is not a tree", () => {
      const labels = { secret: { confidentiality: ["secret"] } };

      for (
        const labelMap of [
          { version: 2, labels, rows: { k9: "missing" } },
          { version: 2, labels, rows: { a: { k9: "secret" } } },
          { version: 2, labels, rows: { k99: "secret" } },
          { version: 2, labels, rows: { k9: ["secret"] } },
          { version: 2, labels, rows: [] },
          { version: 2, labels: [labels.secret], rows: {} },
          {
            version: 2,
            labels: [labels.secret],
            paths: [],
            entries: [[-1, 9, 0]],
          },
          { version: 1, entries: [{ path: ["a"], label: labels.secret }] },
          undefined,
        ]
      ) expect(storedLabelMapEntries({ version: 3, labelMap })).toEqual([]);
    });

    it("returns no entry for a tree in a member of another version", () => {
      const labelMap = {
        version: 2,
        labels: { secret: { confidentiality: ["secret"] } },
        rows: { k9: "secret" },
      };

      expect(storedLabelMapEntries({ version: 2, labelMap })).toEqual([]);
    });
  });

  describe("resolveStoredLabel()", () => {
    const resolve = (ref: string) =>
      ref === "cid:held" ? { confidentiality: ["held"] } : undefined;

    it("returns the document a `cid:` reference names, or `undefined` where none is held", () => {
      expect(resolveStoredLabel({ $ref: "cid:held" }, resolve)).toEqual({
        confidentiality: ["held"],
      });
      expect(resolveStoredLabel({ $ref: "cid:missing" }, resolve))
        .toBeUndefined();
    });

    it("returns `undefined` for a reference to anything but a `cid:` document", () => {
      expect(resolveStoredLabel({ $ref: "of:held" }, resolve)).toBeUndefined();
    });

    it("returns a label that is not a single-member reference as it is", () => {
      const inline = { confidentiality: ["inline"] };
      const extended = { $ref: "cid:held", confidentiality: ["inline"] };
      expect(resolveStoredLabel(inline, resolve)).toBe(inline);
      expect(resolveStoredLabel(extended, resolve)).toBe(extended);
    });
  });

  describe("storedConfidentiality()", () => {
    it("returns the clauses a label's `confidentiality` lists", () => {
      expect(storedConfidentiality({ confidentiality: ["a", "b"] })).toEqual([
        "a",
        "b",
      ]);
    });

    it("returns no clause for a label holding no `confidentiality`", () => {
      expect(storedConfidentiality({ integrity: ["x"] })).toEqual([]);
    });

    it("returns `undefined` for a label that is not a record", () => {
      for (const label of [undefined, null, "secret", ["secret"]]) {
        expect(storedConfidentiality(label)).toBeUndefined();
      }
    });

    it("returns `undefined` for a label whose `confidentiality` is not a list", () => {
      expect(storedConfidentiality({ confidentiality: "secret" }))
        .toBeUndefined();
    });
  });
});
