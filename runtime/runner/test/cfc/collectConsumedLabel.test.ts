import { expect } from "@std/expect";

import type { FabricValue } from "@commonfabric/api";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { toDocumentPath } from "@commonfabric/memory/v2";
import { describe, it } from "@commonfabric/test-support/test";

import { collectConsumedLabel } from "../../src/cfc/prepare.ts";
import { describeRefusalInputs } from "../../src/cfc/refusal-detail.ts";
import type {
  CfcAddress,
  CfcDereferenceTrace,
  CfcExternalContentObservation,
  CfcLabelMetadataObservation,
} from "../../src/cfc/types.ts";
import type {
  IExtendedStorageTransaction,
  IReadActivity,
} from "../../src/storage/interface.ts";
import { linkResolutionProbe } from "../../src/storage/reactivity-log.ts";

const address = {
  space: "did:key:source",
  id: "of:source" as const,
  scope: "space",
  path: ["field"],
} satisfies CfcAddress;

/** Supplies the collector's read surfaces without preprocessing their identity. */
function transaction(
  observations: readonly CfcLabelMetadataObservation[] = [],
  reads: readonly IReadActivity[] = [],
  entries: FabricValue = [],
  externalContentObservations: readonly CfcExternalContentObservation[] = [],
  dereferenceTraces: readonly CfcDereferenceTrace[] = [],
): IExtendedStorageTransaction {
  const state = {
    triggerReadGating: false,
    dereferenceTraces: [...dereferenceTraces],
    labelMetadataObservations: [...observations],
    externalContentObservations: [...externalContentObservations],
  } satisfies Partial<ReturnType<IExtendedStorageTransaction["getCfcState"]>>;
  const surfaces: Partial<IExtendedStorageTransaction> = {
    getCfcState: () =>
      state as ReturnType<IExtendedStorageTransaction["getCfcState"]>,
    getReadActivities: () => reads,
    readOrThrow: () => ({
      version: 1,
      schemaHash: "test-schema",
      labelMap: { version: 1, entries },
    }),
  };
  return surfaces as IExtendedStorageTransaction;
}

/** One metadata observation contributing the supplied clauses at an address. */
function observation(
  target: CfcAddress,
  confidentiality: CfcLabelMetadataObservation["confidentiality"],
): CfcLabelMetadataObservation {
  return { target, observes: "labelMetadata", confidentiality };
}

describe("collectConsumedLabel()", () => {
  it("attributes external module-policy evidence to its source read space", () => {
    const modulePolicy = {
      type: CFC_ATOM_TYPE.Policy,
      policyRefKind: "module" as const,
      moduleIdentity: "module:test",
      symbol: "canPublish",
      policyDigest: "sha256:test",
    };
    const observed = {
      source: { ...address, space: "did:key:observation" },
      flow: { confidentiality: [], integrity: [] },
      consumed: {
        confidentiality: [modulePolicy],
        integrity: [{ type: "verified" }],
      },
      locations: [],
      labeledSpaces: [address.space],
      sources: [{ atom: modulePolicy, read: address, labelPath: [] }],
    } satisfies CfcExternalContentObservation;

    const result = collectConsumedLabel(transaction([], [], [], [observed]));

    expect(result.confidentiality).toEqual([modulePolicy]);
    expect(result.integrity).toEqual([{ type: "verified" }]);
    expect([...result.modulePolicySpaces.values()]).toEqual([
      new Set([address.space]),
    ]);
    expect(result.sources).toEqual(observed.sources);
  });

  it("keeps distinct atoms at one source while collapsing structural duplicates", () => {
    const atoms = Array.from({ length: 40 }, (_, index) => ({
      type: "secret",
      index,
    }));
    const clones = atoms.map(({ type, index }) => ({ index, type }));
    const result = collectConsumedLabel(transaction([
      observation(address, [...atoms, ...clones]),
    ]));
    expect(result.sources.map((source) => source.atom)).toEqual(atoms);
    expect(result.sources.every((source) => source.read === address)).toBe(
      true,
    );
  });

  it("keeps structurally distinct clauses and their first source in encounter order", () => {
    const first = { a: 1, b: 2 };
    const second = { a: 2, b: 1 };
    const sources = collectConsumedLabel(transaction([
      observation(address, [first, second, { b: 2, a: 1 }, -0, 0, -0]),
      observation({ ...address }, [{ b: 1, a: 2 }]),
    ])).sources;

    expect(sources).toHaveLength(4);
    expect(sources[0].atom).toBe(first);
    expect(sources[1].atom).toBe(second);
    expect(sources[2].atom).toBe(-0);
    expect(sources[3].atom).toBe(0);
    expect(sources[0].read).toBe(address);
  });

  it("distinguishes every address field and preserves escaped path segments", () => {
    const paths = [
      [],
      [""],
      ["a/b"],
      ["a", "b"],
      ["~1"],
      ["/"],
      ["value", "field"],
    ];
    const addresses: CfcAddress[] = [
      address,
      { ...address, id: "of:other" },
      { ...address, space: "did:key:other" },
      { ...address, scope: "user" },
      { ...address, id: "of:source\0did:key:extra" },
      { ...address, space: "did:key:extra\0did:key:source" },
      ...paths.map((path) => ({ ...address, path })),
      { ...address, path: ["a\0/b"], id: "of:source\0extra" },
      { ...address, path: ["extra\0/a\0/b"] },
    ];
    const sources = collectConsumedLabel(transaction(
      [...addresses, ...addresses].map((target) =>
        observation(target, ["private"])
      ),
    )).sources;

    expect(sources.map((source) => source.read)).toEqual(addresses);
    const detail = describeRefusalInputs(["private"], sources);
    expect(detail.attribution).toBe("complete");
    expect(detail.inputs.map((input) => input.read)).toEqual(addresses);
  });

  it("preserves encounter order when clauses from different addresses interleave", () => {
    const other = { ...address, id: "of:other" };
    const sources = collectConsumedLabel(transaction([
      observation(address, ["first"]),
      observation(other, ["first"]),
      observation(address, ["second"]),
      observation(other, ["first"]),
      observation(address, ["second", "first"]),
    ])).sources;

    expect(sources).toEqual([
      { atom: "first", read: address, labelPath: address.path },
      { atom: "first", read: other, labelPath: other.path },
      { atom: "second", read: address, labelPath: address.path },
    ]);
  });

  it("keeps distinct label paths for one read and joins payload and metadata sources", () => {
    const read: IReadActivity = {
      ...address,
      id: "of:source",
      path: toDocumentPath(["value", "field"]),
      meta: {},
    };
    const result = collectConsumedLabel(transaction(
      [
        observation(address, ["private"]),
      ],
      [read, read],
      [
        {
          path: [],
          label: { confidentiality: ["private"], integrity: ["guard"] },
        },
        { path: ["field"], label: { confidentiality: ["private"] } },
        { path: ["value", "field"], label: { confidentiality: ["private"] } },
      ],
    ));

    expect(result.sources).toEqual([
      { atom: "private", read: address, labelPath: [] },
      { atom: "private", read: address, labelPath: ["field"] },
    ]);
    expect(result.confidentiality).toEqual(["private"]);
    expect(result.integrity).toEqual(["guard"]);
    expect(result.modulePolicySpaces.size).toBe(0);
  });

  it("consumes no payload label for a read of one of the document's own members", () => {
    // The member `slug` and the payload field `slug` are different places
    // (spec §4.6.5). The read of the payload field is the control.

    const entries = [{
      path: ["slug"],
      label: { confidentiality: ["private"] },
    }];
    const read = (path: string[]): IReadActivity => ({
      ...address,
      path: toDocumentPath(path),
      meta: {},
    });

    expect(
      collectConsumedLabel(transaction([], [read(["slug"])], entries))
        .confidentiality,
    ).toEqual([]);
    expect(
      collectConsumedLabel(transaction([], [read(["value", "slug"])], entries))
        .confidentiality,
    ).toEqual(["private"]);
  });

  it("consumes no label-metadata template for a payload read, even of a field named `cfc`", () => {
    // A label-metadata template is keyed under `cfc/labels/...` relative to
    // the stored document, and a payload field named `cfc` is keyed under
    // `cfc` relative to `value`, so their paths coincide. The payload entry
    // under the field is the control: a read of the field consumes it.

    const entries = [{
      path: [
        "cfc",
        "labels",
        "value",
        "body",
        "confidentiality",
        "clauses",
        "*",
        "alternatives",
        "*",
      ],
      label: { confidentiality: ["metadata-secret"] },
      origin: "label-metadata",
      observes: "labelMetadata",
    }, {
      path: ["cfc", "labels"],
      label: { confidentiality: ["payload-secret"] },
    }];
    const read = (path: string[]): IReadActivity => ({
      ...address,
      path: toDocumentPath(path),
      meta: {},
    });

    expect(
      collectConsumedLabel(transaction([], [read(["value", "cfc"])], entries))
        .confidentiality,
    ).toEqual(["payload-secret"]);
    expect(
      collectConsumedLabel(transaction([], [read(["value"])], entries))
        .confidentiality,
    ).toEqual(["payload-secret"]);
  });

  it("starts a fresh source set for each collection", () => {
    const tx = transaction([observation(address, ["private"])]);
    const first = collectConsumedLabel(tx);
    const second = collectConsumedLabel(tx);

    expect(first.sources).toHaveLength(1);
    expect(second.sources).toEqual(first.sources);
    expect(second.sources).not.toBe(first.sources);
    expect(collectConsumedLabel(transaction()).sources).toEqual([]);
  });

  it("keeps structure and recursive-read rules when selecting label paths", () => {
    const entries = [
      { path: ["field", "child"], label: { confidentiality: ["child"] } },
      { path: [], origin: "structure", label: { confidentiality: ["shape"] } },
      { path: [], label: { confidentiality: ["root"] } },
      { path: ["other"], label: { confidentiality: ["other"] } },
      {
        path: ["field"],
        origin: "structure",
        label: { confidentiality: ["own"] },
      },
      {
        path: ["*"],
        origin: "structure",
        label: { confidentiality: ["template"] },
      },
    ];
    const read: IReadActivity = {
      ...address,
      path: toDocumentPath(["value", "field"]),
      meta: {},
    };
    const collect = (nonRecursive: boolean) =>
      collectConsumedLabel(
        transaction([], [{ ...read, nonRecursive }], entries),
      );

    expect(collect(false).sources.map((source) => source.atom)).toEqual([
      "child",
      "root",
      "own",
      "template",
    ]);
    expect(collect(true).sources.map((source) => source.atom)).toEqual([
      "root",
      "own",
      "template",
    ]);
  });

  it("refreshes metadata between collections and separates document scopes and media types", () => {
    const reads: IReadActivity[] = [
      { ...address, path: toDocumentPath(["value", "field"]), meta: {} },
      { ...address, path: toDocumentPath(["value", "other"]), meta: {} },
      {
        ...address,
        scope: "user",
        path: toDocumentPath(["value", "field"]),
        meta: {},
      },
      {
        ...address,
        type: "text/plain",
        path: toDocumentPath(["value", "field"]),
        meta: {},
      },
      {
        ...address,
        id: "of:other",
        path: toDocumentPath(["value", "field"]),
        meta: {},
      },
      {
        ...address,
        space: "did:key:other",
        path: toDocumentPath(["value", "field"]),
        meta: {},
      },
    ];
    let generation = 1;
    const tx = transaction([], reads);
    tx.readOrThrow = (read) => ({
      version: 1,
      schemaHash: "test-schema",
      labelMap: {
        version: 1,
        entries: [{
          path: [],
          label: {
            confidentiality: [
              JSON.stringify([
                generation,
                read.space,
                read.id,
                read.scope,
                read.type,
              ]),
            ],
          },
        }],
      },
    });
    const expected = () =>
      reads.map((read) =>
        JSON.stringify([
          generation,
          read.space,
          read.id,
          read.scope,
          read.type ?? "application/json",
        ])
      );

    expect(collectConsumedLabel(tx).sources.map((source) => source.atom))
      .toEqual(expected());
    generation++;
    expect(collectConsumedLabel(tx).sources.map((source) => source.atom))
      .toEqual(expected());
  });

  it("rejects malformed metadata even when its entry is outside the consumed path", () => {
    const read: IReadActivity = {
      ...address,
      path: toDocumentPath(["value", "field"]),
      meta: {},
    };
    const tx = transaction([], [read], [
      { path: ["field"], label: { confidentiality: ["private"] } },
      { path: ["other"], label: { confidentiality: "invalid" } },
    ]);
    expect(() => collectConsumedLabel(tx)).toThrow();
  });

  describe("payloadReads()", () => {
    const read = (path: string[], meta: IReadActivity["meta"] = {}) =>
      ({
        ...address,
        path: toDocumentPath(path),
        meta,
      }) satisfies IReadActivity;
    const covering = (
      reads: readonly IReadActivity[],
      entries: FabricValue,
      traces: readonly CfcDereferenceTrace[] = [],
    ) =>
      collectConsumedLabel(transaction([], reads, entries, [], traces))
        .payloadReads().map(({ path, covering }) => ({ path, covering }));
    const labeled = (reads: readonly IReadActivity[], entries: FabricValue) =>
      collectConsumedLabel(transaction([], reads, entries)).payloadReads()
        .map((read) => read.labeled);

    it("reports the change that scheduled a run as a payload read, though the run did not read it again", () => {
      const tx = transaction([], [], [{
        path: ["note"],
        label: { confidentiality: ["note"] },
      }]);
      Object.assign(tx.getCfcState(), {
        triggerReadGating: true,
        triggerReads: [{ ...address, path: ["note"] }],
      });

      expect(
        collectConsumedLabel(tx).payloadReads()
          .map(({ path, covering }) => ({ path, covering })),
      ).toEqual([{ path: ["note"], covering: ["note"] }]);
    });

    it("reports a `length` that scheduled a run as a read of its array too", () => {
      const tx = transaction([], [], [{
        path: ["items"],
        label: { confidentiality: ["items"] },
      }]);
      Object.assign(tx.getCfcState(), {
        triggerReadGating: true,
        triggerReads: [{ ...address, path: ["items", "length"] }],
      });

      expect(
        collectConsumedLabel(tx).payloadReads()
          .map(({ path, covering }) => ({ path, covering })),
      ).toEqual([
        { path: ["items", "length"], covering: ["items"] },
        { path: ["items"], covering: ["items"] },
      ]);
    });

    it("reports a read of a document with no label entry, covered by nothing", () => {
      expect(covering([read(["value", "title"])], [])).toEqual([
        { path: ["title"], covering: [] },
      ]);
    });

    it("covers a read with the entry nearest above its path, and not those below", () => {
      const entries = [
        { path: [], label: { confidentiality: ["root"] } },
        { path: ["note"], label: { confidentiality: ["note"] } },
        { path: ["note", "body"], label: { confidentiality: ["body"] } },
        { path: ["title"], label: { confidentiality: ["title"] } },
      ];

      expect(covering([read(["value", "note"])], entries)).toEqual([
        { path: ["note"], covering: ["note"] },
      ]);
    });

    it("reports a read above a labeled field as covered by nothing, where the union holds the field's clause", () => {
      const entries = [{
        path: ["note"],
        label: { confidentiality: ["note"] },
      }];
      const result = collectConsumedLabel(
        transaction([], [read(["value"])], entries),
      );

      expect(result.confidentiality).toEqual(["note"]);
      expect(result.payloadReads()).toMatchObject([{ path: [], covering: [] }]);
    });

    it("covers a read with the label in force at its path, where an entry below replaces the one above", () => {
      const entries = [
        { path: [], label: { confidentiality: ["mine"] } },
        { path: ["released"], label: { confidentiality: ["anyone"] } },
      ];
      const reads = collectConsumedLabel(transaction([], [
        read(["value", "released"]),
        read(["value"]),
        { ...read(["value"]), nonRecursive: true },
      ], entries)).payloadReads();

      expect(reads.map(({ covering, parts }) => ({ covering, parts })))
        .toEqual([
          { covering: ["anyone"], parts: [["anyone"]] },
          { covering: ["mine"], parts: [["mine"], ["anyone"], ["anyone"]] },
          { covering: ["mine"], parts: [] },
        ]);
    });

    it("gives a container's contents the label in force below it, which an entry on its membership alone is not part of", () => {
      const entries = [
        { path: [], label: { confidentiality: [] } },
        {
          path: [],
          observes: "enumerate",
          label: { confidentiality: ["mine"] },
        },
      ];
      const [whole] = collectConsumedLabel(
        transaction([], [read(["value"])], entries),
      ).payloadReads();

      expect(whole).toMatchObject({ covering: ["mine"], parts: [[]] });
    });

    it("gives an item under a `*` entry that entry's label, and not a named sibling's", () => {
      const entries = [
        { path: ["items", "*"], label: { confidentiality: ["anyone"] } },
        { path: ["items", "0"], label: { confidentiality: ["mine"] } },
      ];
      const [list] = collectConsumedLabel(
        transaction([], [read(["value", "items"])], entries),
      ).payloadReads();

      expect(list!.parts).toContainEqual(["anyone"]);
    });

    it("reports whether any entry labels what a read could have taken in", () => {
      const entries = [{
        path: ["note"],
        label: { confidentiality: ["note"] },
      }];

      expect(labeled([
        read(["value"]),
        read(["value", "note", "body"]),
        read(["value", "title"]),
      ], entries)).toEqual([true, true, false]);
    });

    it("leaves out a link-resolution probe, a read of a document's own member, and a read of a content-addressed document", () => {
      expect(covering([
        read(["value", "note"], linkResolutionProbe),
        read(["cfc"]),
        { ...read(["value"]), id: "cid:schema" as IReadActivity["id"] },
      ], [])).toEqual([]);
    });

    it("leaves out a read of a slot a reference was followed out of, and not a read beside it", () => {
      const trace: CfcDereferenceTrace = {
        source: { ...address, path: ["note"] },
        target: { ...address, id: "of:target", path: [] },
        kind: "value",
      };

      expect(covering(
        [read(["value", "note"]), read(["value", "title"])],
        [],
        [trace],
      )).toEqual([{ path: ["title"], covering: [] }]);
    });
  });
});
