import { expect } from "@std/expect";
import type { FabricValue } from "@commonfabric/api";
import { hashStringOf, taggedHashStringOf } from "@commonfabric/data-model";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { describe, it } from "@commonfabric/test-support/test";
import {
  anchorsEnvelopeWith,
  AnchorsLabelError,
  confidentialityOver,
  integrityOver,
} from "../v2/cfc-anchors-label.ts";
import { type LabelTableEntry, labelTableOf } from "../v2/cfc-label-table.ts";
import {
  isReadableStoredCfcEnvelope,
  storedCfcEnvelopeDefect,
  storedCfcEnvelopeEntries,
} from "../v2/cfc-stored-envelope.ts";

const entry = {
  path: ["text"],
  observes: "value",
  label: { confidentiality: ["secret"] },
};

/** A label map whose `version` and `entries` are getters of its class. */
class GetterLabelMap {
  get version(): number {
    return 1;
  }

  get entries(): unknown[] {
    return [entry];
  }
}

/** An envelope whose required members are getters of its class. */
class GetterEnvelope {
  get version(): number {
    return 1;
  }

  get schemaHash(): string {
    return "hash";
  }

  get labelMap(): GetterLabelMap {
    return new GetterLabelMap();
  }
}

// The cast is what lets the getter classes in: a `FabricValue` holds a class
// instance only if it is a branded `FabricInstance`, and none defines these
// members.
const withAnchor = (envelope: unknown): unknown =>
  anchorsEnvelopeWith(
    envelope as FabricValue,
    ["secret"],
    [],
    ["anchor-1"],
    "of:anchors",
    () => undefined,
  );

/** A version-1 envelope holding `entries`. */
const anchorsEnvelope = (entries: unknown[], version = 1): FabricValue =>
  ({
    version,
    schemaHash: "hash",
    labelMap: { version: 1, entries },
  }) as FabricValue;

/** The envelope after an edit moves `end`, with the field holding `alice`. */
const movingEnd = (
  envelope: FabricValue,
  labelDocument: (hash: string) => FabricValue | undefined = () => undefined,
) =>
  anchorsEnvelopeWith(
    envelope,
    ["alice"],
    [],
    ["end"],
    "of:anchors",
    labelDocument,
  );

/** A `PolicyCertified` atom, the hereditary family, for `policy`. */
const certified = (policy: string) => ({
  type: CFC_ATOM_TYPE.PolicyCertified,
  policy,
});

/** The label-map entries of `envelope`. */
const entriesOf = (envelope: unknown) =>
  (envelope as { labelMap: { entries: unknown[] } }).labelMap.entries;

/** An entry a version-3 table of these tests holds. */
type TableEntry = LabelTableEntry<
  { readonly origin?: string; readonly observes?: string },
  FabricValue
>;

/** A version-3 envelope whose table stands for `entries`. */
const tableEnvelope = (entries: TableEntry[]): FabricValue =>
  ({
    version: 3,
    schemaHash: "hash",
    labelMap: labelTableOf(entries, hashStringOf),
  }) as FabricValue;

/** The entries a readable envelope of any version holds. */
const readEntriesOf = (envelope: unknown) => {
  if (!isReadableStoredCfcEnvelope(envelope)) {
    throw new Error("the envelope is not readable");
  }
  return storedCfcEnvelopeEntries(envelope);
};

describe("cfc-anchors-label", () => {
  describe("confidentialityOver()", () => {
    it("returns no clause of a label-metadata template, for a field named `cfc`", () => {
      // A template's path is keyed against the stored document, so it shares
      // its first segment with a payload field named `cfc` without labeling
      // that field.

      const stored = {
        version: 1,
        schemaHash: "hash",
        labelMap: {
          version: 1,
          entries: [
            { path: ["cfc"], label: { confidentiality: ["field"] } },
            {
              path: ["cfc", "labels", "value", "cfc", "confidentiality"],
              origin: "label-metadata",
              observes: "labelMetadata",
              label: { confidentiality: ["template"] },
            },
          ],
        },
      };

      expect(
        confidentialityOver(stored, [], ["cfc"], "of:field", () => undefined),
      ).toEqual(["field"]);
    });

    it("returns no clause of a label-metadata template, for a field that is the whole value", () => {
      // The root field's path is a prefix of every path, so every entry
      // bears on it, and a template has to be left out by its origin.

      const stored = {
        version: 1,
        schemaHash: "hash",
        labelMap: {
          version: 1,
          entries: [
            { path: ["body"], label: { confidentiality: ["field"] } },
            {
              path: ["cfc", "labels", "value", "confidentiality"],
              origin: "label-metadata",
              observes: "labelMetadata",
              label: { confidentiality: ["template"] },
            },
          ],
        },
      };

      expect(
        confidentialityOver(stored, [], [], "of:field", () => undefined),
      ).toEqual(["field"]);
    });

    it("returns the clauses of every class of entry of the value's own instance, a label of the pointer among them", () => {
      const own = anchorsEnvelope([
        { path: ["text"], label: { confidentiality: ["covering"] } },
        {
          path: ["text"],
          observes: "shape",
          label: { confidentiality: ["shape"] },
        },
        {
          path: ["text"],
          origin: "link",
          label: { confidentiality: ["pointer"] },
        },
        {
          path: ["text"],
          observes: "followRef",
          label: { confidentiality: ["followRef"] },
        },
      ]);

      expect(
        confidentialityOver(own, [], ["text"], "of:field", () => undefined),
      ).toEqual(["covering", "shape", "pointer", "followRef"]);
    });

    it("returns the clauses of a version-3 envelope's rows, of its own instance and of a broader one, as of the same entries in a list", () => {
      const carols = { confidentiality: ["carol"] };
      const hash = taggedHashStringOf(carols);
      const own: TableEntry[] = [
        { path: [], label: { confidentiality: ["root"] } },
        { path: ["text"], label: { $ref: `cid:${hash}` }, observes: "value" },
        {
          path: ["text"],
          origin: "link",
          label: { confidentiality: ["pointer"] },
        },
        { path: ["other"], label: { confidentiality: ["elsewhere"] } },
        {
          path: ["cfc", "labels", "value", "text"],
          origin: "label-metadata",
          observes: "labelMetadata",
          label: { confidentiality: ["template"] },
        },
      ];
      const broader: TableEntry[] = [
        { path: ["text"], label: { confidentiality: ["broader"] } },
      ];
      const labelDocument = (wanted: string) =>
        wanted === hash ? carols : undefined;

      const fromTable = confidentialityOver(
        tableEnvelope(own),
        [tableEnvelope(broader)],
        ["text"],
        "of:field",
        labelDocument,
      );

      expect(fromTable).toEqual(["root", "carol", "pointer", "broader"]);
      expect(fromTable).toEqual(
        confidentialityOver(
          anchorsEnvelope(own, 2),
          [anchorsEnvelope(broader, 2)],
          ["text"],
          "of:field",
          labelDocument,
        ),
      );
    });

    it("throws `AnchorsLabelError` for a version-3 envelope whose table does not resolve", () => {
      const unresolved = {
        version: 3,
        schemaHash: "hash",
        labelMap: {
          version: 2,
          labels: [{ confidentiality: ["secret"] }],
          paths: [[-1, "text"]],
          entries: [[0, 1, 1]],
        },
      } as FabricValue;

      expect(() =>
        confidentialityOver(
          unresolved,
          [],
          ["text"],
          "of:field",
          () => undefined,
        )
      ).toThrow(AnchorsLabelError);
      expect(() =>
        confidentialityOver(
          unresolved,
          [],
          ["text"],
          "of:field",
          () => undefined,
        )
      ).toThrow("a row in the label table");
    });

    it("returns the clauses of the entries of a broader instance that a value read consumes, and none of a label of the pointer its slot holds", () => {
      // The broader slot's pointer label copies the labels of the instance
      // its writer narrowed into, which is some user's and not this one's.

      const own = anchorsEnvelope([
        { path: ["text"], label: { confidentiality: ["own"] } },
      ]);
      const user = anchorsEnvelope([
        { path: ["text"], label: { confidentiality: ["covering"] } },
        {
          path: [],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["whole-value"] },
        },
        {
          path: ["text"],
          origin: "link",
          label: { confidentiality: ["pointer"] },
        },
        {
          path: ["text"],
          origin: "derived",
          observes: "followRef",
          label: { confidentiality: ["followRef"] },
        },
        { path: ["title"], label: { confidentiality: ["beside"] } },
      ]);
      const space = anchorsEnvelope([
        {
          path: ["text"],
          origin: "declared",
          observes: "enumerate",
          label: { confidentiality: ["enumerate"] },
        },
      ]);

      expect(
        confidentialityOver(
          own,
          [user, undefined, space],
          ["text"],
          "of:field",
          () => undefined,
        ),
      ).toEqual(["own", "covering", "whole-value", "enumerate"]);
    });

    it("returns the clauses of a broader instance for a value whose own instance stores no envelope", () => {
      const space = anchorsEnvelope([
        { path: ["text"], label: { confidentiality: ["declared"] } },
      ]);

      expect(
        confidentialityOver(
          undefined,
          [space],
          ["text"],
          "of:field",
          () => undefined,
        ),
      ).toEqual(["declared"]);
    });

    it("throws `AnchorsLabelError` for a broader instance's envelope it cannot read", () => {
      const own = anchorsEnvelope([]);
      const unreadable = { ...(anchorsEnvelope([]) as object), version: 3 };

      expect(() =>
        confidentialityOver(
          own,
          [unreadable as FabricValue],
          ["text"],
          "of:field",
          () => undefined,
        )
      ).toThrow(AnchorsLabelError);
    });
  });

  describe("integrityOver()", () => {
    it("returns the atoms of the deepest entry of each component at or above the path, and none of an entry inside it", () => {
      const stored = anchorsEnvelope([
        { path: [], origin: "declared", label: { integrity: ["root"] } },
        {
          path: ["text"],
          origin: "declared",
          label: { integrity: ["field"] },
        },
        {
          path: ["*"],
          origin: "derived",
          label: { integrity: [certified("p")] },
        },
        {
          path: ["text", "0"],
          origin: "declared",
          label: { integrity: ["inside"] },
        },
        { path: ["title"], label: { integrity: ["beside"] } },
      ]);

      expect(integrityOver(stored, ["text"], "of:field", () => undefined))
        .toEqual(["field", certified("p")]);
    });

    it("returns the atoms of a version-3 envelope's rows as of the same entries in a list", () => {
      const entries: TableEntry[] = [
        { path: [], origin: "declared", label: { integrity: ["root"] } },
        {
          path: ["text"],
          origin: "derived",
          observes: "value",
          label: { integrity: ["derived"] },
        },
        { path: ["text"], origin: "link", label: { integrity: ["pointer"] } },
        {
          path: ["text", "inside"],
          origin: "declared",
          label: { integrity: ["inside"] },
        },
      ];

      const fromTable = integrityOver(
        tableEnvelope(entries),
        ["text"],
        "of:field",
        () => undefined,
      );

      expect(fromTable).toEqual(["root", "derived"]);
      expect(fromTable).toEqual(
        integrityOver(
          anchorsEnvelope(entries, 2),
          ["text"],
          "of:field",
          () => undefined,
        ),
      );
    });

    it("returns the atoms of the entries a value read consumes, and none of a link entry with no class, a `followRef` entry or an unknown class", () => {
      // Each entry is of its own component, so none replaces another.

      const stored = anchorsEnvelope([
        { path: ["text"], origin: "a", label: { integrity: ["covering"] } },
        {
          path: ["text"],
          origin: "b",
          observes: "value",
          label: { integrity: ["value"] },
        },
        {
          path: ["text"],
          origin: "c",
          observes: "shape",
          label: { integrity: ["shape"] },
        },
        {
          path: ["text"],
          origin: "d",
          observes: "enumerate",
          label: { integrity: ["enumerate"] },
        },
        { path: ["text"], origin: "link", label: { integrity: ["pointer"] } },
        {
          path: ["text"],
          origin: "e",
          observes: "followRef",
          label: { integrity: ["followRef"] },
        },
        {
          path: ["text"],
          origin: "f",
          observes: "unknown",
          label: { integrity: ["unknown"] },
        },
      ]);

      expect(integrityOver(stored, ["text"], "of:field", () => undefined))
        .toEqual(["covering", "value", "shape", "enumerate"]);
    });
  });

  describe("anchorsEnvelopeWith()", () => {
    it("returns a readable envelope for one whose required members are class getters", () => {
      const stored = new GetterEnvelope();
      expect(storedCfcEnvelopeDefect(stored)).toBeUndefined();

      const result = withAnchor(stored);
      expect(storedCfcEnvelopeDefect(result)).toBeUndefined();
      expect(result).toMatchObject({ version: 1, schemaHash: "hash" });
    });

    it("returns a readable envelope for a label map whose members are class getters", () => {
      const stored = {
        version: 1,
        schemaHash: "hash",
        labelMap: new GetterLabelMap(),
      };
      expect(storedCfcEnvelopeDefect(stored)).toBeUndefined();

      const result = withAnchor(stored);
      expect(storedCfcEnvelopeDefect(result)).toBeUndefined();
      expect(result).toMatchObject({ labelMap: { version: 1 } });
    });

    it("returns one derived value entry at a moved anchor, joining the writer's confidentiality and the field's, and holding no integrity", () => {
      // The offset the engine wrote is not the one the entry's writer chose,
      // so the writer's integrity no longer speaks for it.

      const result = movingEnd(anchorsEnvelope([{
        path: ["end"],
        origin: "derived",
        observes: "value",
        label: { confidentiality: ["carol"], integrity: ["bob-wrote"] },
      }]));

      expect(entriesOf(result)).toEqual([{
        path: ["end"],
        origin: "derived",
        observes: "value",
        label: { confidentiality: ["carol", "alice"] },
      }]);
    });

    it("returns one entry at a moved anchor that held two derived value entries", () => {
      const result = movingEnd(anchorsEnvelope([
        {
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["carol"] },
        },
        {
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["dave", "alice"] },
        },
      ]));

      expect(entriesOf(result)).toEqual([{
        path: ["end"],
        origin: "derived",
        observes: "value",
        label: { confidentiality: ["carol", "dave", "alice"] },
      }]);
    });

    it("returns `undefined` for a moved anchor whose entry already holds the field's confidentiality and no integrity", () => {
      expect(movingEnd(anchorsEnvelope([{
        path: ["end"],
        origin: "derived",
        observes: "value",
        label: { confidentiality: ["alice"] },
      }]))).toBeUndefined();
    });

    it("returns a derived entry of no class at a moved anchor without its integrity, beside a new value entry", () => {
      // A read of the offset consumes an entry of no class as well, so its
      // integrity goes; its confidentiality stays, since reads of the other
      // classes consume it too.

      const result = movingEnd(anchorsEnvelope([{
        path: ["end"],
        origin: "derived",
        label: { confidentiality: ["carol"], integrity: ["bob-wrote"] },
      }]));

      expect(entriesOf(result)).toEqual([
        {
          path: ["end"],
          origin: "derived",
          label: { confidentiality: ["carol"] },
        },
        {
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["alice"] },
        },
      ]);
    });

    it("returns every entry of another component, class or anchor as it was stored", () => {
      const kept = [
        {
          path: ["end"],
          origin: "declared",
          label: { integrity: ["policy"] },
        },
        {
          path: ["end"],
          origin: "derived",
          observes: "shape",
          label: { confidentiality: ["carol"], integrity: ["bob-wrote"] },
        },
        {
          path: ["start"],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["carol"], integrity: ["bob-wrote"] },
        },
      ];

      const result = movingEnd(anchorsEnvelope(kept));

      expect(entriesOf(result)).toEqual([
        ...kept,
        {
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["alice"] },
        },
      ]);
    });

    it("returns the writer's label held by reference joined into the entry it writes", () => {
      const carols = { confidentiality: ["carol"], integrity: ["bob-wrote"] };
      const hash = taggedHashStringOf(carols);

      const result = movingEnd(
        anchorsEnvelope([{
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { $ref: `cid:${hash}` },
        }], 2),
        (wanted) => wanted === hash ? carols : undefined,
      );

      expect(entriesOf(result)).toEqual([{
        path: ["end"],
        origin: "derived",
        observes: "value",
        label: { confidentiality: ["carol", "alice"] },
      }]);
    });

    it("throws `AnchorsLabelError` for a writer's label at a moved anchor that no stored document backs", () => {
      expect(() =>
        movingEnd(anchorsEnvelope([{
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { $ref: "cid:missing" },
        }], 2))
      ).toThrow(AnchorsLabelError);
    });

    it("returns a moved anchor's entry holding the hereditary atoms its writer and the field both hold", () => {
      const result = anchorsEnvelopeWith(
        anchorsEnvelope([{
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { integrity: [certified("p"), certified("q"), "writer"] },
        }]),
        [],
        [certified("p"), "writer"],
        ["end"],
        "of:anchors",
        () => undefined,
      );

      expect(entriesOf(result)).toEqual([{
        path: ["end"],
        origin: "derived",
        observes: "value",
        label: { integrity: [certified("p")] },
      }]);
    });

    it("returns `undefined` for an envelope it cannot read where the field holds no confidentiality", () => {
      expect(anchorsEnvelopeWith(
        { version: 1, labelMap: { version: 1, entries: [] } },
        [],
        [],
        ["end"],
        "of:anchors",
        () => undefined,
      )).toBeUndefined();
    });

    it("returns `undefined` for a writer's label no stored document backs where the field holds no confidentiality", () => {
      expect(anchorsEnvelopeWith(
        anchorsEnvelope([{
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { $ref: "cid:missing" },
        }], 2),
        [],
        [],
        ["end"],
        "of:anchors",
        () => undefined,
      )).toBeUndefined();
    });

    it("throws what reading a writer's label throws, other than `AnchorsLabelError`, where the field holds no confidentiality", () => {
      const failure = new TypeError("label store closed");

      expect(() =>
        anchorsEnvelopeWith(
          anchorsEnvelope([{
            path: ["end"],
            origin: "derived",
            observes: "value",
            label: { $ref: "cid:anything" },
          }], 2),
          [],
          [],
          ["end"],
          "of:anchors",
          () => {
            throw failure;
          },
        )
      ).toThrow(failure);
    });

    it("returns a version-3 envelope for a stored one, whose rows stand for the entries a version-2 envelope would list", () => {
      const carols = { confidentiality: ["carol"], integrity: ["bob-wrote"] };
      const hash = taggedHashStringOf(carols);
      const held: TableEntry[] = [
        { path: ["end"], origin: "declared", label: { integrity: ["policy"] } },
        {
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { $ref: `cid:${hash}` },
        },
        {
          path: ["start"],
          origin: "derived",
          observes: "value",
          label: { $ref: `cid:${hash}` },
        },
      ];
      const labelDocument = (wanted: string) =>
        wanted === hash ? carols : undefined;

      const result = movingEnd(tableEnvelope(held), labelDocument);

      expect(result).toMatchObject({ version: 3, schemaHash: "hash" });
      expect(readEntriesOf(result)).toEqual([
        held[0],
        {
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["carol", "alice"] },
        },
        held[2],
      ]);
      expect(readEntriesOf(result)).toEqual(
        entriesOf(movingEnd(anchorsEnvelope(held, 2), labelDocument)),
      );
    });

    it("returns a version-3 envelope holding each label once for a stored one", () => {
      const result = anchorsEnvelopeWith(
        tableEnvelope([{
          path: ["kept"],
          origin: "declared",
          label: { integrity: ["policy"] },
        }]),
        ["alice"],
        [],
        ["start", "end"],
        "of:anchors",
        () => undefined,
      );

      expect((result as { labelMap: unknown }).labelMap).toEqual({
        version: 2,
        labels: [{ integrity: ["policy"] }, { confidentiality: ["alice"] }],
        paths: [[-1, "kept"], [-1, "start"], [-1, "end"]],
        entries: [[0, 8, 0], [1, 25, 1], [2, 25, 1]],
      });
    });

    it("returns `undefined` for a version-3 envelope whose moved anchor already holds the field's confidentiality", () => {
      expect(
        movingEnd(tableEnvelope([{
          path: ["end"],
          origin: "derived",
          observes: "value",
          label: { confidentiality: ["alice"] },
        }])),
      ).toBeUndefined();
    });

    it("returns an envelope keeping members it does not define", () => {
      const result = withAnchor({
        version: 1,
        schemaHash: "hash",
        legacy: true,
        labelMap: { version: 1, entries: [entry], views: [] },
      });
      expect(result).toMatchObject({
        legacy: true,
        labelMap: { views: [] },
      });
    });
  });
});
