import { expect } from "@std/expect";
import type { FabricValue } from "@commonfabric/api";
import { hashStringOf, taggedHashStringOf } from "@commonfabric/data-model";
import { decodeMemoryBoundary } from "@commonfabric/memory/v2";
import { labelTreeOf } from "@commonfabric/memory/v2/cfc-label-tree";
import {
  isCfcLabelDocumentContent,
  isCfcLabelReference,
  isInlineCfcLabelShape,
  isKnownCfcEnvelopeVersion,
  isLabelMetadataTemplateEntry,
  isReadableStoredCfcEnvelope,
  isWellFormedLabelMetadataTemplateEntry,
  LABEL_METADATA_TEMPLATE_ORIGIN,
  MAX_TREE_LABEL_DEPTH,
  parseCfcLabelReference,
  reboundCfcLabelName,
  storedCfcEnvelopeDefect,
  storedCfcEnvelopeEntries,
  storedCfcLabelHash,
  storedCfcLabelTreeDefect,
  treeLabelNestsTooDeep,
} from "@commonfabric/memory/v2/cfc-stored-envelope";
import { describe, it } from "@commonfabric/test-support/test";

const secret = { confidentiality: ["secret"] };

/**
 * The value a writer's text `{"x":<wire>}` decodes to at `x`, as the store
 * decodes a commit.
 */
const decoded = (wire: string): unknown =>
  (decodeMemoryBoundary(`fvj1:{"x":${wire}}`) as { x: unknown }).x;

const envelope = (entries: unknown[], version: unknown = 2) => ({
  version,
  schemaHash: "hash",
  labelMap: { version: 1, entries },
});

/** A reference to the label document that holds `label`. */
const referenceTo = (label: { readonly confidentiality: string[] }) => ({
  $ref: `cid:${taggedHashStringOf(label)}`,
});

const heldLabel = { confidentiality: ["held"] };
const held = referenceTo(heldLabel);

/** The whole content hash of each label of these tests. */
const SECRET_HASH = hashStringOf(secret);
const HELD_HASH = hashStringOf(heldLabel);
const EMPTY_HASH = hashStringOf({});

/**
 * The name a version-3 tree holds each label under where no other label of
 * the tree shares it: the first 8 characters of the label's content hash.
 */
const SECRET = SECRET_HASH.slice(0, 8);
const HELD = HELD_HASH.slice(0, 8);
const EMPTY = EMPTY_HASH.slice(0, 8);

/**
 * Two labels whose content hashes share their first 8 characters and differ
 * in the ninth, found by hashing labels of this shape until two agreed. A
 * tree names the first of them it is given by those 8 characters, and the
 * other by 16.
 */
const twin = { confidentiality: ["collision-9045197"] };
const otherTwin = { confidentiality: ["collision-31026853"] };
const TWINS = "eGl5O3rb";

/**
 * A label whose one clause stands inside `arrays` arrays, each holding the
 * next, so the clause is `arrays + 1` levels beneath the label.
 */
const labelNesting = (arrays: number): { confidentiality: FabricValue } => {
  let held: FabricValue = "clause";
  for (let level = 0; level < arrays; level++) held = [held];
  return { confidentiality: held };
};

/** A version-3 envelope whose label map is a tree of the given members. */
const treeEnvelope = (
  labels: Record<string, unknown>,
  rows: Record<string, unknown>,
) => ({
  version: 3,
  schemaHash: "hash",
  labelMap: { version: 2, labels, rows },
});

describe("cfc-stored-envelope", () => {
  describe("isKnownCfcEnvelopeVersion()", () => {
    it("returns `true` for versions 1, 2 and 3", () => {
      expect(isKnownCfcEnvelopeVersion(1)).toBe(true);
      expect(isKnownCfcEnvelopeVersion(2)).toBe(true);
      expect(isKnownCfcEnvelopeVersion(3)).toBe(true);
    });

    it("returns `false` for any other version", () => {
      expect(isKnownCfcEnvelopeVersion(4)).toBe(false);
      expect(isKnownCfcEnvelopeVersion(0)).toBe(false);
      expect(isKnownCfcEnvelopeVersion("1")).toBe(false);
      expect(isKnownCfcEnvelopeVersion(undefined)).toBe(false);
    });
  });

  describe("isCfcLabelReference()", () => {
    it("returns `true` for a record holding a string `$ref` alone", () => {
      expect(isCfcLabelReference({ $ref: "cid:abc" })).toBe(true);
    });

    it("returns `false` for a `$ref` beside another member, or not a string", () => {
      expect(isCfcLabelReference({ $ref: "cid:abc", extra: 1 })).toBe(false);
      expect(isCfcLabelReference({ $ref: 1 })).toBe(false);
      expect(isCfcLabelReference([{ $ref: "cid:abc" }])).toBe(false);
      expect(isCfcLabelReference(secret)).toBe(false);
    });
  });

  describe("parseCfcLabelReference()", () => {
    it("returns the hash after the `cid:` prefix", () => {
      expect(parseCfcLabelReference({ $ref: "cid:abc" })).toBe("abc");
    });

    it("returns `undefined` for a reference outside the `cid:` namespace, or naming no hash", () => {
      expect(parseCfcLabelReference({ $ref: "of:abc" })).toBeUndefined();
      expect(parseCfcLabelReference({ $ref: "cid:" })).toBeUndefined();
    });
  });

  describe("isInlineCfcLabelShape()", () => {
    it("returns `true` for `confidentiality` and `integrity` holding arrays or `undefined`", () => {
      expect(isInlineCfcLabelShape({})).toBe(true);
      expect(isInlineCfcLabelShape(secret)).toBe(true);
      expect(
        isInlineCfcLabelShape({ confidentiality: [], integrity: undefined }),
      ).toBe(true);
    });

    it("returns `false` for a third member, a member not an array, or no record", () => {
      expect(isInlineCfcLabelShape({ ...secret, sealed: true })).toBe(false);
      expect(isInlineCfcLabelShape({ confidentiality: "secret" })).toBe(false);
      expect(isInlineCfcLabelShape({ integrity: {} })).toBe(false);
      expect(isInlineCfcLabelShape([secret])).toBe(false);
      expect(isInlineCfcLabelShape("secret")).toBe(false);
    });

    it("returns `false` for a class instance a stored value decodes to", () => {
      // Each of these keeps its state in private fields and shows no own
      // enumerable members, so a check of members alone passes it.

      for (
        const wire of [
          '{"/Bytes@1":""}',
          '{"/Bytes@1":"AQID"}',
          '{"/EpochNsec@1":"AA"}',
          '{"/Future@2":{"a":"x"}}',
        ]
      ) {
        const label = decoded(wire);
        expect(Object.keys(label as object)).toEqual([]);
        expect(isInlineCfcLabelShape(label)).toBe(false);
      }
    });

    it("returns `true` for a label with no prototype", () => {
      const label = Object.assign(Object.create(null), secret);

      expect(isInlineCfcLabelShape(label)).toBe(true);
    });
  });

  describe("isCfcLabelDocumentContent()", () => {
    it("returns `true` for `confidentiality` and `integrity` holding arrays", () => {
      expect(isCfcLabelDocumentContent({})).toBe(true);
      expect(
        isCfcLabelDocumentContent({ confidentiality: ["s"], integrity: [] }),
      ).toBe(true);
    });

    it("returns `false` for an `undefined` member, which a document never stores", () => {
      expect(isCfcLabelDocumentContent({ ...secret, integrity: undefined }))
        .toBe(false);
    });

    it("returns `false` for a third member, a member not an array, or no plain object", () => {
      expect(isCfcLabelDocumentContent({ ...secret, sealed: true })).toBe(
        false,
      );
      expect(isCfcLabelDocumentContent({ confidentiality: "s" })).toBe(false);
      expect(isCfcLabelDocumentContent([secret])).toBe(false);
      expect(isCfcLabelDocumentContent(decoded('{"/Bytes@1":"AQID"}'))).toBe(
        false,
      );
    });
  });

  describe("isLabelMetadataTemplateEntry()", () => {
    it("returns `true` for an entry of the template origin only", () => {
      expect(
        isLabelMetadataTemplateEntry({
          origin: LABEL_METADATA_TEMPLATE_ORIGIN,
        }),
      ).toBe(true);
      expect(isLabelMetadataTemplateEntry({ origin: "derived" })).toBe(false);
      expect(isLabelMetadataTemplateEntry({})).toBe(false);
    });
  });

  describe("isWellFormedLabelMetadataTemplateEntry()", () => {
    it("returns `true` for an entry under `cfc/labels` of the `labelMetadata` class", () => {
      expect(
        isWellFormedLabelMetadataTemplateEntry({
          path: ["cfc", "labels", "value", "*"],
          observes: "labelMetadata",
        }),
      ).toBe(true);
    });

    it("returns `false` for an entry keyed elsewhere or of another class", () => {
      expect(
        isWellFormedLabelMetadataTemplateEntry({
          path: ["body"],
          observes: "labelMetadata",
        }),
      ).toBe(false);
      expect(
        isWellFormedLabelMetadataTemplateEntry({
          path: ["cfc", "other"],
          observes: "labelMetadata",
        }),
      ).toBe(false);
      expect(
        isWellFormedLabelMetadataTemplateEntry({
          path: ["cfc", "labels"],
          observes: "value",
        }),
      ).toBe(false);
      expect(
        isWellFormedLabelMetadataTemplateEntry({ path: ["cfc", "labels"] }),
      ).toBe(false);
    });
  });

  describe("storedCfcEnvelopeDefect()", () => {
    it("returns `undefined` for a readable envelope of either version", () => {
      expect(
        storedCfcEnvelopeDefect(
          envelope([{ path: ["body"], label: secret }], 1),
        ),
      ).toBeUndefined();
      expect(
        storedCfcEnvelopeDefect(envelope([
          { path: ["body"], label: secret },
          { path: ["title"], label: { $ref: "cid:abc" } },
        ])),
      ).toBeUndefined();
      expect(storedCfcEnvelopeDefect(envelope([]))).toBeUndefined();
    });

    it("returns `undefined` for an envelope or entry holding members it does not define", () => {
      expect(
        storedCfcEnvelopeDefect({
          ...envelope([{
            path: ["body"],
            label: secret,
            origin: "derived",
            observes: "value",
            refinement: true,
          }]),
          stampPlacement: "committed",
          legacy: {},
        }),
      ).toBeUndefined();
    });

    it("returns `undefined` for a template keyed and classed as one", () => {
      expect(
        storedCfcEnvelopeDefect(envelope([{
          path: ["cfc", "labels", "value", "body"],
          origin: LABEL_METADATA_TEMPLATE_ORIGIN,
          observes: "labelMetadata",
          label: secret,
        }])),
      ).toBeUndefined();
    });

    it("returns `record` for a value that is not a record", () => {
      expect(storedCfcEnvelopeDefect([envelope([])])).toBe("record");
      expect(storedCfcEnvelopeDefect(null)).toBe("record");
      expect(storedCfcEnvelopeDefect("envelope")).toBe("record");
    });

    it("returns `version` for an unknown or absent version", () => {
      expect(storedCfcEnvelopeDefect(envelope([], 4))).toBe("version");
      expect(
        storedCfcEnvelopeDefect({
          schemaHash: "hash",
          labelMap: { version: 1, entries: [] },
        }),
      ).toBe("version");
    });

    it("returns `schema` for an envelope naming no schema", () => {
      expect(
        storedCfcEnvelopeDefect({
          version: 1,
          labelMap: { version: 1, entries: [] },
        }),
      ).toBe("schema");
      expect(
        storedCfcEnvelopeDefect({ ...envelope([]), schemaHash: 1 }),
      ).toBe("schema");
    });

    it("returns `label-map` for a label map of another version, with no entries, or absent", () => {
      expect(
        storedCfcEnvelopeDefect({
          ...envelope([]),
          labelMap: { version: 2, entries: [] },
        }),
      ).toBe("label-map");
      expect(
        storedCfcEnvelopeDefect({ ...envelope([]), labelMap: { version: 1 } }),
      ).toBe("label-map");
      expect(
        storedCfcEnvelopeDefect({ version: 1, schemaHash: "hash" }),
      ).toBe("label-map");
    });

    it("returns `entry-path` for an entry that is no record, or has no path of strings", () => {
      expect(storedCfcEnvelopeDefect(envelope(["secret"]))).toBe("entry-path");
      expect(
        storedCfcEnvelopeDefect(envelope([{ path: "body", label: secret }])),
      ).toBe("entry-path");
      expect(
        storedCfcEnvelopeDefect(
          envelope([{ path: ["body", 1], label: secret }]),
        ),
      ).toBe("entry-path");
    });

    it("returns `entry-label` for a label neither inline nor a reference", () => {
      expect(
        storedCfcEnvelopeDefect(
          envelope([{ path: ["body"], label: "secret" }]),
        ),
      ).toBe("entry-label");
      expect(
        storedCfcEnvelopeDefect(envelope([{ path: ["body"] }])),
      ).toBe("entry-label");
      expect(
        storedCfcEnvelopeDefect(envelope([{
          path: ["body"],
          label: { ...secret, sealed: true },
        }])),
      ).toBe("entry-label");
      expect(
        storedCfcEnvelopeDefect(envelope([{
          path: ["body"],
          label: decoded('{"/Bytes@1":"AQID"}'),
        }])),
      ).toBe("entry-label");
    });

    it("returns `version-1-reference` for a reference in a version-1 envelope", () => {
      expect(
        storedCfcEnvelopeDefect(
          envelope([{ path: ["body"], label: { $ref: "cid:abc" } }], 1),
        ),
      ).toBe("version-1-reference");
    });

    it("returns `template-keying` for a template keyed or classed as a payload label", () => {
      expect(
        storedCfcEnvelopeDefect(envelope([{
          path: ["body"],
          origin: LABEL_METADATA_TEMPLATE_ORIGIN,
          observes: "labelMetadata",
          label: secret,
        }])),
      ).toBe("template-keying");
      expect(
        storedCfcEnvelopeDefect(envelope([{
          path: ["cfc", "labels", "value", "body"],
          origin: LABEL_METADATA_TEMPLATE_ORIGIN,
          observes: "value",
          label: secret,
        }])),
      ).toBe("template-keying");
    });

    it("returns the defect of the first defective entry, checking each entry's path before its label", () => {
      expect(
        storedCfcEnvelopeDefect(envelope([
          { path: ["body"], label: secret },
          { path: ["title"], label: "secret" },
          { path: "note", label: secret },
        ])),
      ).toBe("entry-label");
      expect(
        storedCfcEnvelopeDefect(envelope([{ path: "body", label: "secret" }])),
      ).toBe("entry-path");
    });

    it("returns the envelope's defect before any entry's", () => {
      expect(storedCfcEnvelopeDefect(envelope(["secret"], 4))).toBe(
        "version",
      );
    });

    describe("of a version-3 envelope", () => {
      it("returns `undefined` for a tree whose rows name its labels, inline or by reference", () => {
        expect(storedCfcEnvelopeDefect(treeEnvelope({}, {}))).toBeUndefined();
        expect(
          storedCfcEnvelopeDefect(treeEnvelope(
            { [SECRET]: secret, [HELD]: held, [EMPTY]: {} },
            {
              k9: SECRET,
              ".body": {
                ".title": { k25: HELD, '{"origin":"kept-output"}': EMPTY },
              },
            },
          )),
        ).toBeUndefined();
      });

      it("returns `undefined` for a label under a longer start of its content hash, or the whole of it", () => {
        for (const length of [9, 16, 32, SECRET_HASH.length]) {
          const name = SECRET_HASH.slice(0, length);

          expect(
            storedCfcEnvelopeDefect(
              treeEnvelope({ [name]: secret }, { k9: name }),
            ),
          ).toBeUndefined();
        }
      });

      it("returns `undefined` for two labels whose hashes share their first 8 characters, one under those and one under 16, and for either alone under the 8", () => {
        const LONGER = (storedCfcLabelHash(otherTwin) as string).slice(0, 16);

        expect(
          storedCfcEnvelopeDefect(treeEnvelope(
            { [TWINS]: twin, [LONGER]: otherTwin },
            { ".a": { k9: TWINS }, ".b": { k9: LONGER } },
          )),
        ).toBeUndefined();
        for (const label of [twin, otherTwin]) {
          expect(
            storedCfcEnvelopeDefect(
              treeEnvelope({ [TWINS]: label }, { k9: TWINS }),
            ),
          ).toBeUndefined();
        }
      });

      it("returns `undefined` for a template row keyed and classed as one", () => {
        expect(
          storedCfcEnvelopeDefect(treeEnvelope({ [SECRET]: secret }, {
            ".cfc": { ".labels": { ".value": { ".body": { k61: SECRET } } } },
          })),
        ).toBeUndefined();
      });

      it("returns `label-map` for a list of entries, a tree of another map version, a table of indexes, or no label map", () => {
        expect(
          storedCfcEnvelopeDefect({
            ...envelope([{ path: ["body"], label: secret }]),
            version: 3,
          }),
        ).toBe("label-map");
        expect(
          storedCfcEnvelopeDefect({
            ...treeEnvelope({}, {}),
            labelMap: { version: 1, labels: {}, rows: {} },
          }),
        ).toBe("label-map");
        expect(
          storedCfcEnvelopeDefect({
            ...treeEnvelope({}, {}),
            labelMap: {
              version: 2,
              labels: [secret],
              paths: [],
              entries: [[-1, 9, 0]],
            },
          }),
        ).toBe("label-map");
        expect(
          storedCfcEnvelopeDefect({ version: 3, schemaHash: "hash" }),
        ).toBe("label-map");
      });

      it("returns `label-map` for a tree in an envelope of version 1 or 2", () => {
        for (const version of [1, 2]) {
          expect(
            storedCfcEnvelopeDefect({
              ...treeEnvelope({ [SECRET]: secret }, { k9: SECRET }),
              version,
            }),
          ).toBe("label-map");
        }
      });

      it("returns `tree-node` for a member of a node that is neither a child node nor a row a number denotes", () => {
        for (
          const rows of [
            { body: { k9: SECRET } },
            { ".body": SECRET },
            { ".body": { k62: SECRET } },
            { ".body": { '{"origin":"declared"}': SECRET } },
          ]
        ) {
          expect(
            storedCfcEnvelopeDefect(treeEnvelope({ [SECRET]: secret }, rows)),
          ).toBe("tree-node");
        }
      });

      it("returns `tree-row` for a row naming a label the tree does not hold", () => {
        for (
          const row of [HELD, [SECRET, HELD], [SECRET], 0, { name: SECRET }]
        ) {
          expect(
            storedCfcEnvelopeDefect(
              treeEnvelope({ [SECRET]: secret }, { ".body": { k9: row } }),
            ),
          ).toBe("tree-row");
        }
      });

      it("returns `entry-label` for a label neither inline nor a reference, named by a row or not", () => {
        for (
          const label of [
            "secret",
            3,
            null,
            { ...secret, sealed: true },
            decoded('{"/Bytes@1":"AQID"}'),
          ]
        ) {
          expect(
            storedCfcEnvelopeDefect(treeEnvelope(
              { [SECRET]: secret, other: label },
              { ".body": { k9: SECRET } },
            )),
          ).toBe("entry-label");
          expect(
            storedCfcEnvelopeDefect(treeEnvelope(
              { [SECRET]: secret, other: label },
              { ".body": { k9: "other" } },
            )),
          ).toBe("entry-label");
        }
      });

      it("returns `entry-label` for an inline label holding a value more levels beneath it than `MAX_TREE_LABEL_DEPTH`, under the name of its hash", () => {
        const deepest = labelNesting(MAX_TREE_LABEL_DEPTH - 1);
        const tooDeep = labelNesting(MAX_TREE_LABEL_DEPTH);
        const named = (label: FabricValue) =>
          treeEnvelope({ [hashStringOf(label).slice(0, 8)]: label }, {});

        expect(storedCfcEnvelopeDefect(named(deepest))).toBeUndefined();
        expect(storedCfcEnvelopeDefect(named(tooDeep))).toBe("entry-label");
      });

      it("returns `entry-label` for an inline label nested deeper than a call for each level could hash", () => {
        expect(
          storedCfcEnvelopeDefect(
            treeEnvelope({ deepdeep: labelNesting(100_000) }, {}),
          ),
        ).toBe("entry-label");
      });

      it("returns `label-name` for a label under a name that is not a start of its content hash", () => {
        for (
          const labels of [
            { secret },
            { [HELD]: secret },
            { [SECRET]: held },
            { [SECRET]: secret, [`${HELD}x`]: held },
            { [SECRET_HASH.slice(1, 9)]: secret },
            { [`${SECRET_HASH}0`]: secret },
          ]
        ) {
          expect(storedCfcEnvelopeDefect(treeEnvelope(labels, {}))).toBe(
            "label-name",
          );
        }
      });

      it("returns `label-name` for a label under a start of its content hash shorter than 8 characters", () => {
        for (const length of [0, 1, 7]) {
          expect(
            storedCfcEnvelopeDefect(
              treeEnvelope({ [SECRET_HASH.slice(0, length)]: secret }, {}),
            ),
          ).toBe("label-name");
        }
      });

      it("returns `label-name` for a reference that names no hash, whatever name it is under", () => {
        for (
          const [name, $ref] of [
            ["", "cid:"],
            ["", "cid:fid1:"],
            ["did:key:", "did:key:z6Mk"],
            [HELD, `fid1:${HELD_HASH}`],
            [HELD, HELD_HASH],
          ]
        ) {
          expect(
            storedCfcEnvelopeDefect(treeEnvelope({ [name]: { $ref } }, {})),
          ).toBe("label-name");
        }
      });

      it("returns `template-keying` for a template row keyed or classed as a payload label", () => {
        for (
          const rows of [
            { ".body": { k61: SECRET } },
            { ".cfc": { ".labels": { ".value": { k57: SECRET } } } },
            { ".cfc": { ".labels": { k56: SECRET } } },
            { ".cfc": { k61: SECRET } },
            { k61: SECRET },
            {
              ".cfc": {
                ".labels": {
                  [`{"origin":"${LABEL_METADATA_TEMPLATE_ORIGIN}","refinement":1}`]:
                    SECRET,
                },
              },
            },
          ]
        ) {
          expect(
            storedCfcEnvelopeDefect(treeEnvelope({ [SECRET]: secret }, rows)),
          ).toBe("template-keying");
        }
      });

      it("returns the envelope's defect before the tree's, and the tree's before a label's", () => {
        expect(
          storedCfcEnvelopeDefect({
            ...treeEnvelope({ [SECRET]: secret }, { body: {} }),
            schemaHash: undefined,
          }),
        ).toBe("schema");
        expect(
          storedCfcEnvelopeDefect(
            treeEnvelope({ secret, other: 3 }, { body: {} }),
          ),
        ).toBe("tree-node");
        expect(
          storedCfcEnvelopeDefect(treeEnvelope({ secret, other: 3 }, {})),
        ).toBe("entry-label");
        expect(
          storedCfcEnvelopeDefect(
            treeEnvelope({ secret }, { ".body": { k61: "secret" } }),
          ),
        ).toBe("label-name");
      });
    });
  });

  describe("storedCfcLabelHash()", () => {
    it("returns the content hash of an inline label, without the tag of its algorithm", () => {
      expect(storedCfcLabelHash(secret)).toBe(hashStringOf(secret));
      expect(storedCfcLabelHash({})).toBe(hashStringOf({}));
      expect(storedCfcLabelHash(secret)).not.toContain(":");
    });

    it("returns the hash a reference's document is addressed by, without its tag", () => {
      expect(storedCfcLabelHash({ $ref: "cid:fid1:abcdefgh" })).toBe(
        "abcdefgh",
      );
      expect(storedCfcLabelHash({ $ref: "cid:abc" })).toBe("abc");
    });

    it("returns one hash for a label held inline and by reference to its document", () => {
      expect(storedCfcLabelHash(held)).toBe(storedCfcLabelHash(heldLabel));
    });

    it("returns one hash for an inline label whose members are held in another order", () => {
      const clause = { type: "User", subject: "did:key:z6Mk" };
      const turned = { subject: "did:key:z6Mk", type: "User" };

      expect(
        storedCfcLabelHash({ confidentiality: [clause], integrity: [] }),
      ).toBe(
        storedCfcLabelHash({ integrity: [], confidentiality: [turned] }),
      );
    });

    it("returns hashes that share their first 8 characters and no more for the two labels the shared-name tests use", () => {
      const first = storedCfcLabelHash(twin) as string;
      const second = storedCfcLabelHash(otherTwin) as string;

      expect(first.slice(0, 8)).toBe(TWINS);
      expect(second.slice(0, 8)).toBe(TWINS);
      expect(first[8]).not.toBe(second[8]);
    });

    it("returns `undefined` for a reference outside the `cid:` namespace, or with nothing after its tag", () => {
      for (const $ref of ["did:key:z6Mk", "", "cid:", "cid:fid1:", "abc"]) {
        expect(storedCfcLabelHash({ $ref })).toBeUndefined();
      }
    });
  });

  describe("storedCfcLabelTreeDefect()", () => {
    it("returns `undefined` for a tree whose rows name labels it holds under starts of their content hashes", () => {
      expect(
        storedCfcLabelTreeDefect(
          treeEnvelope(
            { [SECRET]: secret, [HELD]: held },
            { ".body": { k9: HELD } },
          ).labelMap,
        ),
      ).toBeUndefined();
    });

    it("returns `undefined` for a tree holding a template row keyed as a payload label", () => {
      expect(
        storedCfcLabelTreeDefect(
          treeEnvelope({ [SECRET]: secret }, { ".body": { k61: SECRET } })
            .labelMap,
        ),
      ).toBeUndefined();
    });

    it("returns the tree's defect, `entry-label` for a number held as a label, and `label-name` for a misnamed label", () => {
      expect(storedCfcLabelTreeDefect({ version: 1, entries: [] })).toBe(
        "label-map",
      );
      expect(
        storedCfcLabelTreeDefect(
          treeEnvelope({ [SECRET]: secret }, { body: {} }).labelMap,
        ),
      ).toBe("tree-node");
      expect(
        storedCfcLabelTreeDefect(
          treeEnvelope({ [SECRET]: secret }, { k9: HELD }).labelMap,
        ),
      ).toBe("tree-row");
      expect(
        storedCfcLabelTreeDefect(treeEnvelope({ zero: 0 }, {}).labelMap),
      ).toBe("entry-label");
      expect(
        storedCfcLabelTreeDefect(treeEnvelope({ [HELD]: secret }, {}).labelMap),
      ).toBe("label-name");
    });
  });

  describe("treeLabelNestsTooDeep()", () => {
    it("returns `false` for a label holding a value `MAX_TREE_LABEL_DEPTH` levels beneath it", () => {
      expect(treeLabelNestsTooDeep(labelNesting(MAX_TREE_LABEL_DEPTH - 1)))
        .toBe(false);
      expect(treeLabelNestsTooDeep(secret)).toBe(false);
      expect(treeLabelNestsTooDeep({})).toBe(false);
    });

    it("returns `true` for a label holding a value one level deeper than `MAX_TREE_LABEL_DEPTH`, in an array or in a record", () => {
      let records: FabricValue = "atom";
      for (let level = 0; level < MAX_TREE_LABEL_DEPTH; level++) {
        records = { of: records };
      }

      expect(treeLabelNestsTooDeep(labelNesting(MAX_TREE_LABEL_DEPTH)))
        .toBe(true);
      expect(treeLabelNestsTooDeep({ integrity: records })).toBe(true);
    });

    it("returns `true` for a label nested deeper than a call for each level could walk", () => {
      expect(treeLabelNestsTooDeep(labelNesting(100_000))).toBe(true);
    });
  });

  describe("reboundCfcLabelName()", () => {
    const other = { confidentiality: ["other"] };

    it("returns `undefined` where every name the two label maps share holds one label", () => {
      const stored = treeEnvelope({ [SECRET]: secret, [HELD]: held }, {});

      expect(reboundCfcLabelName(stored, stored)).toBeUndefined();
      expect(
        reboundCfcLabelName(
          stored,
          treeEnvelope({
            [HELD]: { $ref: held.$ref },
            [SECRET]: { confidentiality: ["secret"] },
          }, { k9: SECRET }),
        ),
      ).toBeUndefined();
    });

    it("returns `undefined` for a label map that adds names, or holds none of the stored ones", () => {
      const stored = treeEnvelope({ [SECRET]: secret }, {});

      expect(
        reboundCfcLabelName(
          stored,
          treeEnvelope({ [SECRET]: secret, [HELD]: held, other }, {}),
        ),
      ).toBeUndefined();
      expect(reboundCfcLabelName(stored, treeEnvelope({ other }, {})))
        .toBeUndefined();
      expect(reboundCfcLabelName(stored, treeEnvelope({}, {})))
        .toBeUndefined();
    });

    it("returns the first name, in the order of the proposed map, that holds another label than the stored one", () => {
      const stored = treeEnvelope(
        { [SECRET]: secret, [HELD]: held, other },
        {},
      );

      expect(
        reboundCfcLabelName(
          stored,
          treeEnvelope({ [SECRET]: secret, other: secret, [HELD]: other }, {}),
        ),
      ).toBe("other");
      expect(
        reboundCfcLabelName(
          stored,
          treeEnvelope({ [HELD]: referenceTo(secret) }, {}),
        ),
      ).toBe(HELD);
    });

    it("returns the name two labels' hashes both start with, where the proposed map holds the other label under it", () => {
      // Each map is one every reader reads, so only this comparison tells
      // that the rows naming `TWINS` would change their label.

      const stored = treeEnvelope({ [TWINS]: twin }, { k9: TWINS });
      const proposed = treeEnvelope({ [TWINS]: otherTwin }, { k9: TWINS });

      expect(storedCfcEnvelopeDefect(stored)).toBeUndefined();
      expect(storedCfcEnvelopeDefect(proposed)).toBeUndefined();
      expect(reboundCfcLabelName(stored, proposed)).toBe(TWINS);
      expect(reboundCfcLabelName(proposed, stored)).toBe(TWINS);
      expect(
        reboundCfcLabelName(
          stored,
          treeEnvelope({
            [TWINS]: referenceTo(otherTwin),
          }, {}),
        ),
      ).toBe(TWINS);
    });

    it("returns `undefined` for a label held inline in one map and by reference to its document in the other", () => {
      expect(
        reboundCfcLabelName(
          treeEnvelope({ [HELD]: held }, {}),
          treeEnvelope({ [HELD]: heldLabel }, {}),
        ),
      ).toBeUndefined();
      expect(
        reboundCfcLabelName(
          treeEnvelope({ [HELD]: heldLabel }, {}),
          treeEnvelope({ [HELD]: held }, {}),
        ),
      ).toBeUndefined();
    });

    it("returns `undefined` for a label whose members are held in another order", () => {
      const clause = { type: "User", subject: "did:key:z6Mk" };
      const turned = { subject: "did:key:z6Mk", type: "User" };

      expect(
        reboundCfcLabelName(
          treeEnvelope({ name: { confidentiality: [clause] } }, {}),
          treeEnvelope({ name: { confidentiality: [turned] } }, {}),
        ),
      ).toBeUndefined();
    });

    it("returns the name of a stored value that is no label, where the proposed map holds another value under it", () => {
      expect(
        reboundCfcLabelName(
          treeEnvelope({ name: 3 }, {}),
          treeEnvelope({ name: secret }, {}),
        ),
      ).toBe("name");
      expect(
        reboundCfcLabelName(
          treeEnvelope({ name: 3 }, {}),
          treeEnvelope({ name: 3 }, {}),
        ),
      ).toBeUndefined();
    });

    it("returns `undefined` where either value is not a version-3 envelope holding `labels`", () => {
      const tree = treeEnvelope({ [SECRET]: other }, {});

      for (
        const cfc of [
          undefined,
          null,
          "cfc",
          envelope([{ path: [], label: secret }]),
          { ...tree, version: 2 },
          { ...tree, labelMap: undefined },
          { ...tree, labelMap: { version: 2, labels: [other], rows: {} } },
        ]
      ) {
        expect(reboundCfcLabelName(cfc, treeEnvelope({ [SECRET]: secret }, {})))
          .toBeUndefined();
        expect(reboundCfcLabelName(treeEnvelope({ [SECRET]: secret }, {}), cfc))
          .toBeUndefined();
      }
    });
  });

  describe("isReadableStoredCfcEnvelope()", () => {
    it("returns `true` for an envelope with no defect", () => {
      expect(
        isReadableStoredCfcEnvelope(envelope([{ path: [], label: secret }])),
      ).toBe(true);
      expect(
        isReadableStoredCfcEnvelope(
          treeEnvelope({ [SECRET]: secret }, { k9: SECRET }),
        ),
      ).toBe(true);
    });

    it("returns `false` for an envelope with a defect", () => {
      expect(
        isReadableStoredCfcEnvelope(
          envelope([{ path: [], label: { $ref: "cid:abc" } }], 1),
        ),
      ).toBe(false);
      expect(isReadableStoredCfcEnvelope(undefined)).toBe(false);
    });
  });

  describe("storedCfcEnvelopeEntries()", () => {
    it("returns the list a version-1 or version-2 envelope holds", () => {
      const stored = envelope([
        { path: ["body"], label: secret, origin: "declared" },
        { path: ["title"], label: { $ref: "cid:abc" } },
      ]);

      if (!isReadableStoredCfcEnvelope(stored)) throw new Error("unreadable");

      expect(storedCfcEnvelopeEntries(stored)).toBe(stored.labelMap.entries);
    });

    it("returns the entries the rows of a version-3 tree stand for, as version 2 lists them", () => {
      const entries = [
        { path: [], label: secret, origin: "declared", observes: "value" },
        { path: ["body"], label: held, origin: "derived" },
        { path: ["body"], label: {}, origin: "kept-output", refinement: 1 },
        { path: ["body", "title"], label: secret, observes: "shape" },
        {
          path: ["cfc", "labels", "value", "body"],
          label: secret,
          origin: "label-metadata",
          observes: "labelMetadata",
        },
      ];
      const stored = treeEnvelope(
        { [SECRET]: secret, [HELD]: held, [EMPTY]: {} },
        {
          ".cfc": { ".labels": { ".value": { ".body": { k61: SECRET } } } },
          ".body": {
            ".title": { k2: SECRET },
            '{"origin":"kept-output","refinement":1}': EMPTY,
            k24: HELD,
          },
          k9: SECRET,
        },
      );

      if (!isReadableStoredCfcEnvelope(stored)) throw new Error("unreadable");
      const listed = envelope(entries);
      if (!isReadableStoredCfcEnvelope(listed)) throw new Error("unreadable");

      expect(storedCfcEnvelopeEntries(stored)).toEqual(
        storedCfcEnvelopeEntries(listed),
      );
    });

    it("returns each of two labels whose content hashes share their first 8 characters at the entries it was written for", () => {
      const entries: {
        path: string[];
        label: { confidentiality: string[] } | { $ref: string };
        origin: string;
      }[] = [
        { path: ["a"], label: twin, origin: "declared" },
        { path: ["b"], label: otherTwin, origin: "declared" },
        { path: ["c"], label: referenceTo(otherTwin), origin: "derived" },
        { path: ["d"], label: twin, origin: "derived" },
      ];
      const labelMap = labelTreeOf(
        entries,
        (label) => storedCfcLabelHash(label) as string,
      );
      const stored = { version: 3, schemaHash: "hash", labelMap };

      expect(Object.keys(labelMap.labels)).toEqual([
        TWINS,
        (storedCfcLabelHash(otherTwin) as string).slice(0, 16),
      ]);
      if (!isReadableStoredCfcEnvelope(stored)) throw new Error("unreadable");
      expect(storedCfcEnvelopeEntries(stored)).toEqual([
        entries[0],
        entries[1],
        { ...entries[2], label: otherTwin },
        entries[3],
      ]);
    });

    it("returns no entry for a version-3 tree with no rows", () => {
      const stored = treeEnvelope({ [SECRET]: secret }, { ".body": {} });

      if (!isReadableStoredCfcEnvelope(stored)) throw new Error("unreadable");

      expect(storedCfcEnvelopeEntries(stored)).toEqual([]);
    });
  });
});
