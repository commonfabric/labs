import { expect } from "@std/expect";

import { deepFreeze } from "@commonfabric/data-model";
import { describe, it } from "@commonfabric/test-support/test";

import {
  cfcLabelDocumentHash,
  registerCfcLabelDocument,
} from "../../src/cfc/label-documents.ts";
import {
  interpretStoredEnvelope,
  resolveStoredCfcMetadata,
} from "../../src/cfc/metadata.ts";
import type {
  CfcMetadata,
  StoredCfcMetadata,
  StoredLabelMapEntry,
} from "../../src/cfc/types.ts";

/** An atom saying `subject` wrote what it labels. */
const by = (subject: string) => ({ kind: "authored-by", subject });

/**
 * The deep-frozen stored envelope holding `entries`, as a read of a stored
 * document's `cfc` member returns one.
 */
const storedEnvelope = (
  entries: StoredLabelMapEntry[],
  version: 1 | 2 = 2,
): StoredCfcMetadata => {
  const stored = interpretStoredEnvelope(
    "of:doc",
    deepFreeze({
      version,
      schemaHash: "h",
      labelMap: { version: 1, entries },
    }),
  );
  if (stored === undefined) throw new Error("No envelope.");
  return stored;
};

/** Resolves `stored` with a reader that supplies no label document. */
const resolve = (stored: StoredCfcMetadata): CfcMetadata =>
  resolveStoredCfcMetadata(stored, () => undefined);

describe("resolveStoredCfcMetadata()", () => {
  it("returns one label object for an equal inline label in two documents", () => {
    const first = resolve(storedEnvelope([
      { path: ["a"], label: { integrity: [by("did:key:zShareAcross")] } },
    ]));
    const second = resolve(storedEnvelope([
      { path: ["b"], label: { integrity: [by("did:key:zShareAcross")] } },
      { path: ["c"], label: { integrity: [by("did:key:zShareOther")] } },
    ]));

    expect(second.labelMap.entries[0].label).toBe(
      first.labelMap.entries[0].label,
    );
    expect(second.labelMap.entries[1].label).not.toBe(
      first.labelMap.entries[0].label,
    );
  });

  it("returns one label object for the entries of a document that hold an equal inline label", () => {
    const { entries } = resolve(storedEnvelope([
      { path: ["a"], observes: "value", label: {} },
      { path: ["b"], observes: "value", label: {} },
    ])).labelMap;

    expect(entries[1].label).toBe(entries[0].label);
  });

  it("returns one frozen path array for the entries at one path of a document", () => {
    const { entries } = resolve(storedEnvelope([
      { path: ["a", "b"], observes: "value", label: {} },
      { path: ["a", "b"], observes: "shape", label: {} },
      { path: ["a"], observes: "value", label: {} },
    ])).labelMap;

    expect(entries[1].path).toBe(entries[0].path);
    expect(entries[2].path).not.toBe(entries[0].path);
    expect(Object.isFrozen(entries[0].path)).toBe(true);
  });

  it("returns the entries the envelope stores, in their order, with every member each holds", () => {
    const referenced = {
      integrity: [by("did:key:zShareReferencedA"), by("did:key:zShareLong")],
    };
    const id = `cid:${cfcLabelDocumentHash(referenced)}`;
    registerCfcLabelDocument(cfcLabelDocumentHash(referenced), referenced);
    const inline = { confidentiality: [["did:key:zShareInline"]] };

    const resolved = resolve(storedEnvelope([
      { path: ["a"], origin: "derived", observes: "value", label: inline },
      { path: ["a"], origin: "derived", observes: "shape", label: {} },
      { path: ["a", "b"], origin: "declared", label: { $ref: id } },
      { path: [], label: inline },
    ]));

    expect(resolved).toEqual({
      version: 2,
      schemaHash: "h",
      labelMap: {
        version: 1,
        entries: [
          { path: ["a"], origin: "derived", observes: "value", label: inline },
          { path: ["a"], origin: "derived", observes: "shape", label: {} },
          { path: ["a", "b"], origin: "declared", label: referenced },
          { path: [], label: inline },
        ],
      },
    });
    expect(resolved.labelMap.entries.map((entry) => Object.keys(entry)))
      .toEqual([
        ["path", "origin", "observes", "label"],
        ["path", "origin", "observes", "label"],
        ["path", "origin", "label"],
        ["path", "label"],
      ]);
  });

  it("returns the label and the path an envelope that is not frozen stores, each as stored", () => {
    const label = { integrity: [by("did:key:zShareThawed")] };
    const entries = [
      { path: ["a"], observes: "value" as const, label },
      { path: ["a"], observes: "shape" as const, label: { ...label } },
    ];
    const stored = interpretStoredEnvelope("of:doc", {
      version: 2,
      schemaHash: "h",
      labelMap: { version: 1, entries },
    });
    if (stored === undefined) throw new Error("No envelope.");

    const resolved = resolve(stored).labelMap.entries;

    expect(resolved[0].label).toBe(entries[0].label);
    expect(resolved[1].label).toBe(entries[1].label);
    expect(resolved[0].path).toBe(entries[0].path);
    expect(resolved[1].path).toBe(entries[1].path);
  });

  it("returns the frozen label and the frozen path an envelope that is not frozen stores, each as stored", () => {
    const held = resolve(storedEnvelope([
      { path: ["a"], label: { integrity: [by("did:key:zShareHalfThawed")] } },
    ])).labelMap.entries[0];
    const entries = [
      {
        path: Object.freeze(["a"]),
        observes: "value" as const,
        label: deepFreeze({ integrity: [by("did:key:zShareHalfThawed")] }),
      },
      {
        path: Object.freeze(["a"]),
        observes: "shape" as const,
        label: deepFreeze({ integrity: [by("did:key:zShareHalfThawed")] }),
      },
    ];
    const stored = interpretStoredEnvelope("of:doc", {
      version: 2,
      schemaHash: "h",
      labelMap: { version: 1, entries },
    });
    if (stored === undefined) throw new Error("No envelope.");

    const resolved = resolve(stored).labelMap.entries;

    expect(resolved[0].label).toBe(entries[0].label);
    expect(resolved[0].label).not.toBe(held.label);
    expect(resolved[1].label).toBe(entries[1].label);
    expect(resolved[0].path).toBe(entries[0].path);
    expect(resolved[1].path).toBe(entries[1].path);
  });

  it("returns a version-1 envelope's entries as it stores them", () => {
    const stored = storedEnvelope([
      { path: ["a"], label: { integrity: [by("did:key:zShareV1")] } },
      { path: ["a"], label: { integrity: [by("did:key:zShareV1")] } },
    ], 1);
    if (stored.version !== 1) throw new Error("Not a version-1 envelope.");

    expect(resolve(stored).labelMap.entries).toBe(stored.labelMap.entries);
  });
});
