import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { hashStringOf } from "@commonfabric/data-model";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { Identity } from "@commonfabric/identity";
import type { URI } from "@commonfabric/memory/interface";
import { labelTableOf } from "@commonfabric/memory/v2/cfc-label-table";
import { describe, it } from "@commonfabric/test-support/test";
import type { JSONSchema } from "../src/builder/types.ts";
import { canonicalizeCfcMetadata } from "../src/cfc/canonical.ts";
import {
  CFC_LABEL_INLINE_LIMIT,
  cfcEnvelopeLabelDocumentHashes,
  cfcLabelDocumentContent,
  cfcLabelDocumentHash,
  CfcLabelDocumentHashMismatchError,
  CfcLabelDocumentMalformedError,
  cfcLabelTakesReference,
  isCfcLabelReference,
  referencedCfcLabelDocumentHashes,
  registerCfcLabelDocument,
  storedLabelMapEntries,
  storedLabelTable,
} from "../src/cfc/label-documents.ts";
import { cfcLabelViewForDereference } from "../src/cfc/label-view-state.ts";
import type { IFCLabel } from "../src/cfc/label-view-core.ts";
import {
  cfcMetadataPresent,
  interpretStoredEnvelope,
  readStoredCfcMetadata,
  resolveStoredCfcMetadata,
  storedCfcMetadataAppliesToPath,
  storedCfcMetadataEntries,
  StoredCfcMetadataError,
  UnreadableCfcMetadataError,
  UnresolvableCfcLabelDocumentError,
} from "../src/cfc/metadata.ts";
import { loadStoredCfcEnvelope } from "../src/cfc/prepare.ts";
import type {
  CfcLabelReference,
  CfcMetadata,
  LabelMapEntry,
  StoredCfcMetadata,
} from "../src/cfc/types.ts";
import { parseLink } from "../src/link-utils.ts";
import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";
import { TransactionWrapper } from "../src/storage/extended-storage-transaction.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import {
  SEED_ENVELOPE_SCHEMA_HASH,
  seedStoredEnvelope,
  writeSeedEnvelopeDoc,
} from "./cfc-seed-envelope.ts";

const signer = await Identity.fromPassphrase("runner-cfc-content-addressed");
const space = signer.did();

const bytesOf = (value: unknown): number =>
  new TextEncoder().encode(JSON.stringify(value)).length;

//
// A fixture shaped like a measured store
//
// Eight entries per map, six distinct labels of three or four clauses drawn
// from seven distinct clauses, the clauses and labels sized like the ones
// measured on chat-row entities. The byte assertions below are stated
// against it, so the numbers they hold are the numbers a store of that
// shape would see.
//

const did = (n: number): string =>
  `did:key:z6Mkp${"abcdefghijklmnopqrstuvwxyz".repeat(2).slice(n, n + 42)}`;

const userClause = { type: CFC_ATOM_TYPE.User, subject: did(1) };
const spaceClause = { type: CFC_ATOM_TYPE.Space, id: did(3) };
const caveatClause = {
  type: CFC_ATOM_TYPE.Caveat,
  kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
  source: { type: CFC_ATOM_TYPE.User, subject: did(5) },
};
const orClause = {
  anyOf: [
    { type: CFC_ATOM_TYPE.User, subject: did(2) },
    { type: CFC_ATOM_TYPE.User, subject: did(4) },
  ],
};
const publicClause = "https://commonfabric.org/cfc/atom/Public/room-general";
const policyClause = {
  type: CFC_ATOM_TYPE.Policy,
  name: "standard-caveat-policy",
  hash: `fid1:${"k".repeat(43)}`,
  subject: did(7),
};
const personalClause = { type: CFC_ATOM_TYPE.PersonalSpace, owner: did(9) };

const FIXTURE_LABELS: IFCLabel[] = [
  { confidentiality: [userClause, spaceClause, caveatClause, publicClause] },
  { confidentiality: [userClause, spaceClause, orClause, publicClause] },
  { confidentiality: [userClause, caveatClause, policyClause] },
  { confidentiality: [userClause, personalClause, orClause, publicClause] },
  {
    confidentiality: [spaceClause, caveatClause, policyClause, personalClause],
  },
  { confidentiality: [userClause, spaceClause, policyClause, personalClause] },
].map((label) => ({ ...label, integrity: undefined }));

const FIXTURE_ENTRIES: LabelMapEntry[] = ([
  { path: ["messages", "*", "text"], origin: "declared", label: 0 },
  { path: ["messages", "*", "author"], origin: "declared", label: 1 },
  { path: ["messages", "*", "ts"], origin: "declared", label: 2 },
  { path: ["messages", "*", "attachments", "*"], origin: "declared", label: 3 },
  { path: ["title"], origin: "derived", label: 0 },
  { path: ["members", "*"], origin: "declared", label: 4 },
  {
    path: ["messages", "*"],
    origin: "structure",
    observes: "enumerate",
    label: 5,
  },
  { path: ["messages"], origin: "structure", observes: "enumerate", label: 1 },
] satisfies (Omit<LabelMapEntry, "label"> & { label: number })[]).map(
  (entry) => ({ ...entry, label: FIXTURE_LABELS[entry.label] }),
);

const FIXTURE_METADATA: CfcMetadata = {
  version: 1,
  schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
  labelMap: { version: 1, entries: FIXTURE_ENTRIES },
};

/** The version-2 spelling of `metadata`, with every staged document. */
const storedForm = (
  metadata: CfcMetadata,
): { stored: StoredCfcMetadata; documents: Map<string, IFCLabel> } => {
  const documents = new Map<string, IFCLabel>();
  const stored: StoredCfcMetadata = {
    version: 2,
    schemaHash: metadata.schemaHash,
    labelMap: {
      version: 1,
      entries: storedLabelMapEntries(metadata.labelMap.entries, (content) => {
        const hash = cfcLabelDocumentHash(content);
        documents.set(hash, content);
        return `cid:${hash}`;
      }),
    },
  };
  return { stored, documents };
};

//
// Runtime helpers
//

// A declared schema whose one labeled field carries three atoms long
// enough that the label exceeds the inline limit, so the persist path
// stores it by reference; `note` carries one short atom, which stays
// inline beside it.
const LONG_ATOMS = [
  "https://commonfabric.org/cfc/atom/Public/room-general-chat-alpha",
  "https://commonfabric.org/cfc/atom/Public/room-general-chat-beta",
  "https://commonfabric.org/cfc/atom/Public/room-general-chat-gamma",
];
const DECLARED_SCHEMA = {
  type: "object",
  properties: {
    secret: { type: "string", ifc: { confidentiality: LONG_ATOMS } },
    note: { type: "string", ifc: { confidentiality: ["short"] } },
  },
  required: ["secret", "note"],
} as const satisfies JSONSchema;

type Replica = {
  getDocument(
    id: string,
  ): { cfc?: StoredCfcMetadata; value?: unknown } | undefined;
};

const replicaOf = (runtime: Runtime): Replica =>
  runtime.storageManager.open(space).replica as unknown as Replica;

/**
 * One declared-schema write to `name` in a transaction whose envelope
 * version the caller chooses, version 3 with `labelTable` and otherwise
 * version 1 or 2; resolves with the staged `cid:` ids, whether the envelope
 * was written, and the stored envelope after the commit.
 */
const declaredWrite = async (
  runtime: Runtime,
  name: string,
  value: { secret: string; note: string },
  contentAddressed: boolean,
  labelTable = false,
): Promise<{
  id: string;
  cidWrites: string[];
  envelopeWritten: boolean;
  stored: StoredCfcMetadata | undefined;
}> => {
  const tx = runtime.edit();
  tx.setCfcContentAddressedLabels(contentAddressed);
  tx.setCfcLabelTableEnvelopes(labelTable);
  const cell = runtime.getCell(space, name, DECLARED_SCHEMA, tx);
  cell.set(value);
  tx.prepareCfc();
  const id = cell.getAsNormalizedFullLink().id;
  const details = [...tx.getWriteDetails?.(space) ?? []];
  const cidWrites = details
    .map((detail) => detail.address.id)
    .filter((docId) => docId.startsWith("cid:"));
  const envelopeWritten = details.some((detail) =>
    detail.address.id === id && detail.address.path[0] === "cfc"
  );
  expect((await tx.commit().settled).ok).toBeDefined();
  return {
    id,
    cidWrites,
    envelopeWritten,
    stored: replicaOf(runtime).getDocument(id)?.cfc,
  };
};

const withRuntime = async (
  body: (runtime: Runtime) => Promise<void>,
): Promise<void> => {
  const storageManager = StorageManager.emulate({ as: signer });
  const runtime = new Runtime({
    apiUrl: new URL(import.meta.url),
    storageManager,
    cfcContentAddressedLabels: true,
  });
  try {
    await body(runtime);
  } finally {
    // Disposing the runtime closes the storage manager it was built on.
    await runtime.dispose();
  }
};

/**
 * Writes a version-2 envelope for a fresh document into `tx` without
 * committing, referencing the label document `hash` names: what a reader
 * of this transaction sees is the envelope, and the document only if the
 * transaction or the replica holds it.
 */
const writeReferencingEnvelope = (
  runtime: Runtime,
  tx: IExtendedStorageTransaction,
  name: string,
  hash: string,
): string => {
  const id = parseLink(runtime.getCell(space, name).getAsLink()).id!;
  writeSeedEnvelopeDoc(tx, space);
  seedStoredEnvelope(tx, { space, scope: "space", id, path: [] }, {
    value: { secret: "sealed" },
    cfc: {
      version: 2,
      schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
      labelMap: {
        version: 1,
        entries: [{ path: ["secret"], label: { $ref: `cid:${hash}` } }],
      },
    },
  });
  return id;
};

describe("CFC content-addressed labels", () => {
  describe("bytes per labeled entity", () => {
    it("stores the fixture's envelope in under a quarter of its inline bytes", () => {
      const { stored, documents } = storedForm(FIXTURE_METADATA);
      const inlineBytes = bytesOf(FIXTURE_METADATA);
      const referencedBytes = bytesOf(stored);
      expect(referencedBytes).toBeLessThan(inlineBytes / 4);
      // Every fixture label is well above the inline limit, so every entry
      // holds a reference, and the six distinct labels are six documents.
      expect(
        storedCfcMetadataEntries(stored).every((entry) =>
          isCfcLabelReference(entry.label)
        ),
      ).toBe(true);
      expect(documents.size).toBe(6);
      // The documents, written once per space, together hold fewer bytes
      // than one inline envelope: the sharing is what the reference buys.
      const documentBytes = [...documents.values()].reduce(
        (sum, label) => sum + bytesOf(label),
        0,
      );
      expect(documentBytes).toBeLessThan(inlineBytes);
    });

    it("keeps a label under the inline limit inline beside referenced ones", () => {
      const short: IFCLabel = { confidentiality: ["short"] };
      const { stored } = storedForm({
        ...FIXTURE_METADATA,
        labelMap: {
          version: 1,
          entries: [
            { path: ["a"], label: short },
            { path: ["b"], label: FIXTURE_LABELS[0] },
          ],
        },
      });
      const entries = storedCfcMetadataEntries(stored);
      expect(entries[0].label).toEqual(short);
      expect(isCfcLabelReference(entries[1].label)).toBe(true);
      expect(cfcLabelTakesReference(short)).toBe(false);
      expect(cfcLabelTakesReference(FIXTURE_LABELS[0])).toBe(true);
      // The rule is the canonical JSON length against the limit, exactly.
      const atLimit: IFCLabel = {
        confidentiality: [
          "x".repeat(
            CFC_LABEL_INLINE_LIMIT - '{"confidentiality":[""]}'.length,
          ),
        ],
      };
      expect(bytesOf(atLimit)).toBe(CFC_LABEL_INLINE_LIMIT);
      expect(cfcLabelTakesReference(atLimit)).toBe(false);
      expect(cfcLabelTakesReference({
        confidentiality: [`${atLimit.confidentiality![0]}y`],
      })).toBe(true);
    });

    it("measures the limit in UTF-8 bytes, not string length", () => {
      // Thirty four-byte characters: 84 code units of JSON, 144 bytes.
      const wide: IFCLabel = { confidentiality: ["😀".repeat(30)] };
      expect(JSON.stringify(wide).length).toBeLessThan(CFC_LABEL_INLINE_LIMIT);
      expect(bytesOf(wide)).toBeGreaterThan(CFC_LABEL_INLINE_LIMIT);
      expect(cfcLabelTakesReference(wide)).toBe(true);
    });
  });

  describe("label documents", () => {
    it("hashes the canonical content, without undefined members", () => {
      const content = cfcLabelDocumentContent(FIXTURE_LABELS[0]);
      expect("integrity" in content).toBe(false);
      expect(cfcLabelDocumentHash(content)).toBe(
        cfcLabelDocumentHash({
          confidentiality: FIXTURE_LABELS[0].confidentiality,
        }),
      );
      // Alternative order inside an OR-clause canonicalizes to one document.
      const swapped: IFCLabel = {
        confidentiality: [{ anyOf: [...orClause.anyOf].reverse() }],
      };
      expect(cfcLabelDocumentHash(cfcLabelDocumentContent(swapped))).toBe(
        cfcLabelDocumentHash(
          cfcLabelDocumentContent({ confidentiality: [orClause] }),
        ),
      );
    });

    it("keeps integrity atoms in the canonical content", () => {
      const content = cfcLabelDocumentContent({
        confidentiality: ["c"],
        integrity: ["cf-compiled-by:cf-compiler"],
      });
      expect(content).toEqual({
        confidentiality: ["c"],
        integrity: ["cf-compiled-by:cf-compiler"],
      });
    });

    it("refuses a staged id outside the cid: namespace", () => {
      expect(() =>
        storedLabelMapEntries(FIXTURE_ENTRIES, () => "of:not-content-addressed")
      ).toThrow("outside the cid: namespace");
    });

    it("scans an envelope of any shape for the documents it references", () => {
      const { stored } = storedForm(FIXTURE_METADATA);
      expect(cfcEnvelopeLabelDocumentHashes(stored).length).toBe(6);
      // Only version 2 defines the reference; other shapes name nothing.
      expect(cfcEnvelopeLabelDocumentHashes({ ...stored, version: 1 }))
        .toEqual([]);
      expect(cfcEnvelopeLabelDocumentHashes(undefined)).toEqual([]);
      expect(cfcEnvelopeLabelDocumentHashes({ version: 2, labelMap: {} }))
        .toEqual([]);
      expect(cfcEnvelopeLabelDocumentHashes({
        version: 2,
        labelMap: { entries: ["bogus", { label: { $ref: "cid:fid1:x" } }] },
      })).toEqual(["fid1:x"]);
    });

    it("refuses to register content under a hash it does not produce", () => {
      const content = cfcLabelDocumentContent(FIXTURE_LABELS[0]);
      expect(() =>
        registerCfcLabelDocument(cfcLabelDocumentHash(content), {
          confidentiality: ["other"],
        })
      ).toThrow(CfcLabelDocumentHashMismatchError);
    });

    it("refuses to register content that is not label-shaped", () => {
      const malformed = { confidentiality: "secret" };
      expect(() =>
        registerCfcLabelDocument(
          cfcLabelDocumentHash(malformed as unknown as IFCLabel),
          malformed as unknown as IFCLabel,
        )
      ).toThrow(CfcLabelDocumentMalformedError);
      expect(() =>
        registerCfcLabelDocument(
          cfcLabelDocumentHash({ extra: [] } as unknown as IFCLabel),
          { extra: [] } as unknown as IFCLabel,
        )
      ).toThrow(CfcLabelDocumentMalformedError);
    });

    it("registers labels deep-frozen, so a shared entry cannot change", () => {
      const content = cfcLabelDocumentContent({
        confidentiality: [{ type: CFC_ATOM_TYPE.User, subject: did(11) }],
      });
      const registered = registerCfcLabelDocument(
        cfcLabelDocumentHash(content),
        content,
      );
      expect(Object.isFrozen(registered)).toBe(true);
      expect(Object.isFrozen(registered.confidentiality)).toBe(true);
      expect(Object.isFrozen(registered.confidentiality![0])).toBe(true);
    });

    it("lists the distinct documents a stored map references, in order", () => {
      const { stored, documents } = storedForm(FIXTURE_METADATA);
      const hashes = referencedCfcLabelDocumentHashes(
        storedCfcMetadataEntries(stored),
      );
      expect(hashes.length).toBe(6);
      expect(new Set(hashes)).toEqual(new Set(documents.keys()));
    });

    it("compares a version-1 and a version-2 envelope by their labels", () => {
      const resolvedFromDocuments: CfcMetadata = {
        version: 2,
        schemaHash: FIXTURE_METADATA.schemaHash,
        labelMap: {
          version: 1,
          entries: FIXTURE_ENTRIES.map((entry) => ({
            ...entry,
            label: cfcLabelDocumentContent(entry.label),
          })),
        },
      };
      expect(canonicalizeCfcMetadata(resolvedFromDocuments)).toEqual(
        canonicalizeCfcMetadata(FIXTURE_METADATA),
      );
    });
  });

  describe("persist path", () => {
    it("writes a version-2 envelope that resolves to the inline labels", async () => {
      await withRuntime(async (runtime) => {
        const { id, cidWrites, stored } = await declaredWrite(
          runtime,
          "round-trip",
          { secret: "classified", note: "n" },
          true,
        );
        expect(stored?.version).toBe(2);
        const entries = storedCfcMetadataEntries(stored!);
        const referenced = entries.filter((entry) =>
          isCfcLabelReference(entry.label)
        );
        expect(referenced.length).toBeGreaterThan(0);
        for (const entry of referenced) {
          expect(cidWrites).toContain((entry.label as { $ref: string }).$ref);
        }
        // The short declared label stays inline in the same map.
        const note = entries.find((entry) =>
          entry.path.join("/") === "note" && entry.origin === "declared"
        );
        expect(note).toBeDefined();
        expect(isCfcLabelReference(note!.label)).toBe(false);

        const tx = runtime.edit();
        const resolved = readStoredCfcMetadata(tx, { space, id });
        expect(resolved?.version).toBe(2);
        for (const entry of resolved!.labelMap.entries) {
          expect(isCfcLabelReference(entry.label)).toBe(false);
        }
        const secret = resolved!.labelMap.entries.find((entry) =>
          entry.path.join("/") === "secret" && entry.origin === "declared"
        );
        expect(secret?.label.confidentiality).toEqual(LONG_ATOMS);
        tx.abort();
      });
    });

    it("stores fewer envelope bytes than the version-1 spelling of the same labels", async () => {
      await withRuntime(async (runtime) => {
        const inline = await declaredWrite(
          runtime,
          "bytes-inline",
          { secret: "classified", note: "n" },
          false,
        );
        const referenced = await declaredWrite(
          runtime,
          "bytes-referenced",
          { secret: "classified", note: "n" },
          true,
        );
        expect(inline.stored?.version).toBe(1);
        expect(referenced.stored?.version).toBe(2);
        expect(bytesOf(referenced.stored)).toBeLessThan(
          bytesOf(inline.stored),
        );
      });
    });

    it("holds still on a re-derivation of unchanged labels", async () => {
      await withRuntime(async (runtime) => {
        await declaredWrite(runtime, "idempotent", {
          secret: "classified",
          note: "n",
        }, true);
        await runtime.storageManager.synced();
        const again = await declaredWrite(runtime, "idempotent", {
          secret: "updated",
          note: "n",
        }, true);
        expect(again.envelopeWritten).toBe(false);
        expect(again.cidWrites).toEqual([]);
      });
    });

    it("rewrites a version-1 envelope in version 2 on its next persist, once", async () => {
      await withRuntime(async (runtime) => {
        const first = await declaredWrite(runtime, "migrate", {
          secret: "classified",
          note: "n",
        }, false);
        expect(first.stored?.version).toBe(1);
        await runtime.storageManager.synced();
        const second = await declaredWrite(runtime, "migrate", {
          secret: "classified",
          note: "n",
        }, true);
        expect(second.envelopeWritten).toBe(true);
        expect(second.stored?.version).toBe(2);
        await runtime.storageManager.synced();
        const third = await declaredWrite(runtime, "migrate", {
          secret: "classified",
          note: "n",
        }, true);
        expect(third.envelopeWritten).toBe(false);
        // The migration runs one way: a writer with the flag off leaves a
        // stored version 2 alone rather than rewriting it back.
        await runtime.storageManager.synced();
        const fourth = await declaredWrite(runtime, "migrate", {
          secret: "classified",
          note: "n",
        }, false);
        expect(fourth.envelopeWritten).toBe(false);
        expect(fourth.stored?.version).toBe(2);
      });
    });

    it("elides label documents the space's server already holds", async () => {
      await withRuntime(async (runtime) => {
        const first = await declaredWrite(runtime, "elide-a", {
          secret: "classified",
          note: "n",
        }, true);
        expect(
          first.cidWrites.some((id) =>
            id !== `cid:${first.stored!.schemaHash}`
          ),
        )
          .toBe(true);
        await runtime.storageManager.synced();
        const second = await declaredWrite(runtime, "elide-b", {
          secret: "classified",
          note: "n",
        }, true);
        expect(second.stored?.version).toBe(2);
        expect(second.cidWrites).toEqual([]);
      });
    });

    it("writes a version-2 envelope when the runtime leaves the flag unset", async () => {
      const storageManager = StorageManager.emulate({ as: signer });
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager,
      });
      try {
        const { stored } = await declaredWrite(runtime, "flag-default", {
          secret: "classified",
          note: "n",
        }, runtime.cfcContentAddressedLabels);
        expect(runtime.cfcContentAddressedLabels).toBe(true);
        expect(stored?.version).toBe(2);
        expect(
          storedCfcMetadataEntries(stored!).some((entry) =>
            isCfcLabelReference(entry.label)
          ),
        ).toBe(true);
      } finally {
        await runtime.dispose();
      }
    });

    it("keeps the version-1 inline form with the flag off", async () => {
      const storageManager = StorageManager.emulate({ as: signer });
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager,
        cfcContentAddressedLabels: false,
      });
      try {
        const { stored } = await declaredWrite(runtime, "flag-off", {
          secret: "classified",
          note: "n",
        }, runtime.cfcContentAddressedLabels);
        expect(runtime.cfcContentAddressedLabels).toBe(false);
        expect(stored?.version).toBe(1);
        expect(
          storedCfcMetadataEntries(stored!).some((entry) =>
            isCfcLabelReference(entry.label)
          ),
        ).toBe(false);
      } finally {
        await runtime.dispose();
      }
    });

    it("delegates the flag through the transaction wrapper", async () => {
      const storageManager = StorageManager.emulate({ as: signer });
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager,
      });
      try {
        const tx = runtime.edit();
        const wrapper = new TransactionWrapper(
          tx as unknown as ConstructorParameters<typeof TransactionWrapper>[0],
          {},
        );
        expect(tx.getCfcState().contentAddressedLabels).toBe(true);
        wrapper.setCfcContentAddressedLabels(false);
        expect(tx.getCfcState().contentAddressedLabels).toBe(false);
        tx.abort();
      } finally {
        await runtime.dispose();
      }
    });
  });

  describe("fail closed", () => {
    const absentHash = cfcLabelDocumentHash({
      confidentiality: ["never-written-anywhere"],
    });

    it("throws from the metadata reader for a label document nothing backs", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const id = writeReferencingEnvelope(runtime, tx, "absent", absentHash);
        expect(() => readStoredCfcMetadata(tx, { space, id })).toThrow(
          UnresolvableCfcLabelDocumentError,
        );
        let thrown: unknown;
        try {
          readStoredCfcMetadata(tx, { space, id });
        } catch (error) {
          thrown = error;
        }
        expect(thrown instanceof StoredCfcMetadataError).toBe(true);
        tx.abort();
        return Promise.resolve();
      });
    });

    it("reports that stored policy applies to a path whose label it cannot resolve", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const id = writeReferencingEnvelope(
          runtime,
          tx,
          "absent-applies",
          absentHash,
        );
        expect(storedCfcMetadataAppliesToPath(tx, {
          space,
          id: id as URI,
          scope: "space",
          path: ["secret"],
        })).toBe(true);
        tx.abort();
        return Promise.resolve();
      });
    });

    it("answers the applies-to-path probe from the paths alone", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const id = writeReferencingEnvelope(
          runtime,
          tx,
          "absent-paths",
          absentHash,
        );
        // The label document is nowhere, yet a path no entry covers is
        // answered without it: the probe reads paths, not labels.
        expect(storedCfcMetadataAppliesToPath(tx, {
          space,
          id: id as URI,
          scope: "space",
          path: ["elsewhere"],
        })).toBe(false);
        tx.abort();
        return Promise.resolve();
      });
    });

    it("memoizes resolved entries, not the envelope around them", async () => {
      await withRuntime((runtime) => {
        const content: IFCLabel = { confidentiality: ["memo-label"] };
        const hash = cfcLabelDocumentHash(content);
        registerCfcLabelDocument(hash, content);
        const tx = runtime.edit();
        const labelMap = {
          version: 1 as const,
          entries: [{ path: ["secret"], label: { $ref: `cid:${hash}` } }],
        };
        const first: StoredCfcMetadata = {
          version: 2,
          schemaHash: "fid1:first",
          labelMap,
        };
        // A rewrite that shares the `labelMap` subtree by reference must
        // still answer with its own schema hash.
        const second: StoredCfcMetadata = {
          version: 2,
          schemaHash: "fid1:second",
          labelMap,
        };
        // Both envelopes are read through the same transaction, the
        // reserved position serving one and then the other.
        const stored: StoredCfcMetadata[] = [first, second];
        const reader = {
          readOrThrow: (address: { id: string }) =>
            // The registered label backs the `cid:` read; the reserved
            // position serves the envelopes in turn.
            address.id.startsWith("cid:") ? {} : stored.shift(),
        } as unknown as IExtendedStorageTransaction;
        expect(readStoredCfcMetadata(reader, { space, id: "of:memo" }))
          .toMatchObject({ schemaHash: "fid1:first" });
        const resolved = readStoredCfcMetadata(reader, {
          space,
          id: "of:memo",
        })!;
        expect(resolved.schemaHash).toBe("fid1:second");
        expect(resolved.labelMap.entries[0].label).toEqual(content);
        tx.abort();
        return Promise.resolve();
      });
    });

    it("fails the dereference label view loudly instead of serving unlabeled", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const id = writeReferencingEnvelope(
          runtime,
          tx,
          "absent-view",
          absentHash,
        );
        expect(() =>
          cfcLabelViewForDereference(
            tx,
            { space, scope: "space", id, path: [] },
            { space, scope: "space", id, path: [] },
          )
        ).toThrow(UnresolvableCfcLabelDocumentError);
        tx.abort();
        return Promise.resolve();
      });
    });

    it("classifies the envelope as unreadable on the commit path and rejects the write", async () => {
      await withRuntime(async (runtime) => {
        const tx = runtime.edit();
        const id = writeReferencingEnvelope(
          runtime,
          tx,
          "absent-write",
          absentHash,
        );
        const envelope = loadStoredCfcEnvelope(tx, { space, id });
        expect(envelope.status).toBe("unreadable");
        const cell = runtime.getCell(space, "absent-write", {
          type: "object",
          properties: {
            secret: { type: "string", ifc: { confidentiality: ["vaulted"] } },
          },
          required: ["secret"],
        }, tx);
        cell.set({ secret: "updated" });
        tx.prepareCfc();
        const result = await tx.commit().settled;
        expect(result.error?.message).toContain("cannot be resolved");
      });
    });

    it("refuses a label document whose content does not hash to its id", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const forgedHash = cfcLabelDocumentHash({ confidentiality: ["real"] });
        tx.writeOrThrow({
          space,
          scope: "space",
          id: `cid:${forgedHash}` as URI,
          path: [],
        }, { value: { confidentiality: ["forged"] } });
        const id = writeReferencingEnvelope(runtime, tx, "forged", forgedHash);
        expect(() => readStoredCfcMetadata(tx, { space, id })).toThrow(
          "hashes to",
        );
        tx.abort();
        return Promise.resolve();
      });
    });

    it("refuses a label document whose content is not label-shaped", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const malformed = { confidentiality: "secret" };
        const hash = cfcLabelDocumentHash(malformed as unknown as IFCLabel);
        tx.writeOrThrow({
          space,
          scope: "space",
          id: `cid:${hash}` as URI,
          path: [],
        }, { value: malformed });
        const id = writeReferencingEnvelope(runtime, tx, "malformed", hash);
        expect(() => readStoredCfcMetadata(tx, { space, id })).toThrow(
          "does not hold a label",
        );
        tx.abort();
        return Promise.resolve();
      });
    });

    it("refuses a label document whose content is a class instance", async () => {
      // An instance keeps its state in private fields, so it has no member a
      // check of members alone could refuse, and its canonical label content
      // is the empty label. The id is that content's hash, so only the
      // shape check stands between it and an empty label.

      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const instance = new FabricBytes(new Uint8Array([1, 2, 3]));
        const hash = cfcLabelDocumentHash(instance as unknown as IFCLabel);
        tx.writeOrThrow({
          space,
          scope: "space",
          id: `cid:${hash}` as URI,
          path: [],
        }, { value: instance });
        const id = writeReferencingEnvelope(runtime, tx, "instance", hash);
        expect(() => readStoredCfcMetadata(tx, { space, id })).toThrow(
          "does not hold a label",
        );
        tx.abort();
        return Promise.resolve();
      });
    });

    it("fails closed when the label document cannot be read at all", () => {
      // A transaction whose read of the document throws — a refusal, a
      // closed transaction — surfaces as the fail-closed error, not as the
      // read's own class, which consumers would swallow.
      const stored: StoredCfcMetadata = {
        version: 2,
        schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
        labelMap: {
          version: 1,
          entries: [{ path: ["secret"], label: { $ref: `cid:${absentHash}` } }],
        },
      };
      const tx = {
        readOrThrow: (address: { id: string }) => {
          if (address.id.startsWith("cid:")) {
            throw new Error("refused by the store");
          }
          return stored;
        },
      } as unknown as IExtendedStorageTransaction;
      expect(() => readStoredCfcMetadata(tx, { space, id: "of:unreadable" }))
        .toThrow("could not be read: refused by the store");
    });

    it("reports that policy applies for a record that is not an envelope", () => {
      // `["cfc"]` is the one metadata position: a record standing there
      // that is not an envelope this build interprets fails closed, so the
      // probe reports that policy applies rather than reading the document
      // as unlabeled.
      const tx = {
        readOrThrow: () => ({
          cfc: {
            version: 3,
            schemaHash: "future-format",
            labelMap: { version: 1, entries: [] },
          },
        }),
      } as unknown as Parameters<typeof storedCfcMetadataAppliesToPath>[0];
      expect(storedCfcMetadataAppliesToPath(tx, {
        space,
        id: "of:nested" as URI,
        scope: "space",
        path: ["anything"],
      })).toBe(true);
    });

    it("refuses a version-1 envelope holding a reference", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const content: IFCLabel = { confidentiality: ["v1-referenced"] };
        const hash = cfcLabelDocumentHash(content);
        registerCfcLabelDocument(hash, content);
        const id = parseLink(runtime.getCell(space, "v1-ref").getAsLink()).id!;
        writeSeedEnvelopeDoc(tx, space);
        seedStoredEnvelope(tx, { space, scope: "space", id, path: [] }, {
          value: { secret: "sealed" },
          cfc: {
            version: 1,
            schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
            labelMap: {
              version: 1,
              entries: [{ path: ["secret"], label: { $ref: `cid:${hash}` } }],
            },
          },
        });
        expect(() => readStoredCfcMetadata(tx, { space, id })).toThrow(
          UnreadableCfcMetadataError,
        );
        expect(storedCfcMetadataAppliesToPath(tx, {
          space,
          id: id as URI,
          scope: "space",
          path: ["secret"],
        })).toBe(true);
        tx.abort();
        return Promise.resolve();
      });
    });

    it("refuses a version-2 entry that is not entry-shaped", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const id = parseLink(runtime.getCell(space, "v2-shape").getAsLink())
          .id!;
        writeSeedEnvelopeDoc(tx, space);
        seedStoredEnvelope(tx, { space, scope: "space", id, path: [] }, {
          value: { secret: "sealed" },
          cfc: {
            version: 2,
            schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
            labelMap: {
              version: 1,
              entries: [{ path: ["secret"], label: "not-a-label" }],
            },
          },
        });
        expect(() => readStoredCfcMetadata(tx, { space, id })).toThrow(
          UnreadableCfcMetadataError,
        );
        expect(() =>
          cfcLabelViewForDereference(
            tx,
            { space, scope: "space", id, path: [] },
            { space, scope: "space", id, path: [] },
          )
        ).toThrow(UnreadableCfcMetadataError);
        tx.abort();
        return Promise.resolve();
      });
    });

    it("refuses a reference outside the cid: namespace", async () => {
      await withRuntime((runtime) => {
        const tx = runtime.edit();
        const id = parseLink(runtime.getCell(space, "foreign").getAsLink()).id!;
        writeSeedEnvelopeDoc(tx, space);
        seedStoredEnvelope(tx, { space, scope: "space", id, path: [] }, {
          value: { secret: "sealed" },
          cfc: {
            version: 2,
            schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
            labelMap: {
              version: 1,
              entries: [{ path: ["secret"], label: { $ref: "of:not-a-cid" } }],
            },
          },
        });
        expect(() => readStoredCfcMetadata(tx, { space, id })).toThrow(
          "outside the cid: namespace",
        );
        tx.abort();
        return Promise.resolve();
      });
    });

    it("resolves through the realm registry a document the replica does not hold", async () => {
      await withRuntime((runtime) => {
        const content: IFCLabel = {
          confidentiality: ["registered-but-never-synced"],
        };
        const hash = cfcLabelDocumentHash(content);
        registerCfcLabelDocument(hash, content);
        const tx = runtime.edit();
        const id = writeReferencingEnvelope(runtime, tx, "registry", hash);
        const resolved = readStoredCfcMetadata(tx, { space, id });
        expect(resolved?.labelMap.entries[0].label).toEqual(content);
        tx.abort();
        return Promise.resolve();
      });
    });
  });

  describe("version-3 envelope", () => {
    // A version-3 envelope holds the entries of a version-2 one as a table:
    // each label once, each path prefix once, and a row of indexes per
    // entry. A reader gets the same entries from either.

    /** The version-3 spelling of `stored`: its entries as a table. */
    const tableForm = (stored: StoredCfcMetadata): StoredCfcMetadata => ({
      version: 3,
      schemaHash: stored.schemaHash,
      labelMap: labelTableOf<
        Pick<LabelMapEntry, "origin" | "observes">,
        IFCLabel | CfcLabelReference
      >(storedCfcMetadataEntries(stored), hashStringOf),
      ...(stored.stampPlacement === undefined
        ? {}
        : { stampPlacement: stored.stampPlacement }),
    });

    /** Reads a label document out of `documents`, counting the reads. */
    const readerOf = (documents: Map<string, IFCLabel>) => {
      const reads: string[] = [];
      const read = (id: URI): unknown => {
        reads.push(id);
        const label = documents.get(id.slice("cid:".length));
        return label === undefined ? undefined : { value: label };
      };
      return { read, reads };
    };

    /** A version-3 envelope around `labelMap`, whatever it holds. */
    const tableEnvelope = (labelMap: unknown): unknown => ({
      version: 3,
      schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
      labelMap,
    });

    it("resolves to the label map its version-2 spelling resolves to", () => {
      const { stored, documents } = storedForm(FIXTURE_METADATA);
      const table = tableForm(stored);
      expect(table.version).toBe(3);
      const fromList = resolveStoredCfcMetadata(
        stored,
        readerOf(documents).read,
      );
      const fromTable = resolveStoredCfcMetadata(
        table,
        readerOf(documents).read,
      );
      expect(fromTable.version).toBe(3);
      expect(fromTable.schemaHash).toBe(fromList.schemaHash);
      expect(fromTable.labelMap).toEqual(fromList.labelMap);
      expect(canonicalizeCfcMetadata(fromTable)).toEqual(
        canonicalizeCfcMetadata(FIXTURE_METADATA),
      );
    });

    it("stores the fixture's envelope in fewer bytes than its version-2 spelling", () => {
      const { stored } = storedForm(FIXTURE_METADATA);
      expect(bytesOf(tableForm(stored))).toBeLessThan(bytesOf(stored));
    });

    it("reads a referenced label once for the rows that share it", () => {
      // The fixture's eight entries hold six distinct labels, so the list
      // form names two of them twice.
      const { stored, documents } = storedForm(FIXTURE_METADATA);
      const { read, reads } = readerOf(documents);
      const resolved = resolveStoredCfcMetadata(tableForm(stored), read);
      expect(reads.length).toBe(6);
      expect(new Set(reads).size).toBe(6);
      const entries = resolved.labelMap.entries;
      expect(entries[4].label).toBe(entries[0].label);
      expect(entries[7].label).toBe(entries[1].label);
    });

    it("holds one frozen path array for the rows at a path", () => {
      const label: IFCLabel = { confidentiality: ["short"] };
      const table = tableForm({
        version: 2,
        schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
        labelMap: {
          version: 1,
          entries: [
            { path: ["a", "b"], origin: "declared", label },
            { path: ["a", "b"], origin: "derived", observes: "value", label },
            { path: ["a"], origin: "structure", observes: "enumerate", label },
          ],
        },
      });
      const { entries } = resolveStoredCfcMetadata(table, () => undefined)
        .labelMap;
      expect(entries.map((entry) => entry.path)).toEqual([
        ["a", "b"],
        ["a", "b"],
        ["a"],
      ]);
      expect(entries[1].path).toBe(entries[0].path);
      expect(Object.isFrozen(entries[0].path)).toBe(true);
    });

    it("keeps a label-metadata template row out of the payload entries", () => {
      const label: IFCLabel = { confidentiality: ["short"] };
      const template: LabelMapEntry = {
        path: ["cfc", "labels", "value", "secret", "confidentiality"],
        origin: "label-metadata",
        observes: "labelMetadata",
        label,
      };
      const payload: LabelMapEntry = {
        path: ["secret"],
        origin: "declared",
        label,
      };
      const resolved = resolveStoredCfcMetadata(
        tableForm({
          version: 2,
          schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
          labelMap: { version: 1, entries: [template, payload] },
        }),
        () => undefined,
      );
      expect(resolved.labelMap.entries).toEqual([payload]);
      expect(resolved.labelMap.documentEntries).toEqual([template]);
    });

    it("throws for a label slot naming a document nothing holds", () => {
      const missing = cfcLabelDocumentHash(cfcLabelDocumentContent({
        confidentiality: ["a label of a version-3 table nothing registered"],
      }));
      const stored = interpretStoredEnvelope(
        "of:table-missing-label",
        tableEnvelope({
          version: 2,
          labels: [{ $ref: `cid:${missing}` }],
          paths: [],
          entries: [[-1, 0, 0]],
        }),
      );
      expect(stored?.version).toBe(3);
      expect(() => resolveStoredCfcMetadata(stored!, () => undefined)).toThrow(
        UnresolvableCfcLabelDocumentError,
      );
    });

    it("lists the documents its label slots reference, each once", () => {
      const { stored, documents } = storedForm(FIXTURE_METADATA);
      const hashes = cfcEnvelopeLabelDocumentHashes(tableForm(stored));
      expect(hashes.length).toBe(6);
      expect(new Set(hashes)).toEqual(new Set(documents.keys()));
      expect(hashes).toEqual(cfcEnvelopeLabelDocumentHashes(stored));
      // A value that is no table references nothing a reader could name.
      expect(cfcEnvelopeLabelDocumentHashes(tableEnvelope({ version: 2 })))
        .toEqual([]);
      expect(cfcEnvelopeLabelDocumentHashes(tableEnvelope([]))).toEqual([]);
    });

    describe("of a table that does not resolve", () => {
      // Each is an envelope a reader cannot produce every label from, so
      // each is refused rather than read as the labels that do resolve.

      const label = { confidentiality: ["vaulted"] };
      const unresolvable: Record<string, unknown> = {
        "a list where the table belongs": {
          version: 1,
          entries: [{ path: [], label }],
        },
        "no rows": { version: 2, labels: [label], paths: [] },
        "a table of a version this build does not know": {
          version: 3,
          labels: [label],
          paths: [],
          entries: [[-1, 0, 0]],
        },
        "a row naming a label the table does not hold": {
          version: 2,
          labels: [label],
          paths: [],
          entries: [[-1, 0, 1]],
        },
        "a row naming a path the table does not hold": {
          version: 2,
          labels: [label],
          paths: [],
          entries: [[0, 0, 0]],
        },
        "a path naming a later path as its parent": {
          version: 2,
          labels: [label],
          paths: [[1, "a"], [-1, "b"]],
          entries: [[0, 0, 0]],
        },
        "a kind no origin and class spell": {
          version: 2,
          labels: [label],
          paths: [],
          entries: [[-1, 6, 0]],
        },
        "an array where a label belongs": {
          version: 2,
          labels: [[]],
          paths: [],
          entries: [[-1, 0, 0]],
        },
        "a template row keyed at a payload path": {
          version: 2,
          labels: [label],
          paths: [[-1, "secret"]],
          entries: [[0, 61, 0]],
        },
      };

      for (const [name, labelMap] of Object.entries(unresolvable)) {
        it(`throws from the envelope reader for ${name}`, () => {
          const cfc = tableEnvelope(labelMap);
          expect(() => interpretStoredEnvelope("of:table-defect", cfc))
            .toThrow(UnreadableCfcMetadataError);
          expect(cfcMetadataPresent(cfc)).toBe(true);
        });
      }
    });

    describe("storedLabelTable()", () => {
      /** Stages nothing, recording the content it is handed. */
      const stagerOf = () => {
        const staged: IFCLabel[] = [];
        const stage = (content: IFCLabel): string => {
          staged.push(content);
          return `cid:${cfcLabelDocumentHash(content)}`;
        };
        return { stage, staged };
      };

      it("returns a table of the entries `storedLabelMapEntries()` returns", () => {
        const { stored } = storedForm(FIXTURE_METADATA);
        const table = storedLabelTable(FIXTURE_ENTRIES, stagerOf().stage);

        expect(
          storedCfcMetadataEntries({
            version: 3,
            schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
            labelMap: table,
          }),
        ).toEqual(storedCfcMetadataEntries(stored));
        expect(table).toEqual(
          tableForm(stored).labelMap as typeof table,
        );
      });

      it("stages a label above the inline limit once for the entries that hold the same object", () => {
        const { stage, staged } = stagerOf();
        const table = storedLabelTable(FIXTURE_ENTRIES, stage);

        // Eight entries hold six labels, two of them twice.
        expect(staged).toHaveLength(FIXTURE_LABELS.length);
        expect(table.labels).toHaveLength(FIXTURE_LABELS.length);
        expect(table.entries).toHaveLength(FIXTURE_ENTRIES.length);
      });

      it("holds labels of the same content in one slot, and stages one of them", () => {
        const short = (): IFCLabel => ({ confidentiality: ["short"] });
        const long = (): IFCLabel => ({ confidentiality: [...LONG_ATOMS] });
        const { stage, staged } = stagerOf();
        const table = storedLabelTable([
          { path: ["a"], label: short() },
          { path: ["b"], label: long() },
          { path: ["c"], label: short() },
          { path: ["d"], label: long() },
          { path: ["e"], label: { confidentiality: ["other"] } },
        ], stage);

        expect(staged).toEqual([{ confidentiality: LONG_ATOMS }]);

        expect(table.labels).toEqual([
          { confidentiality: ["short"] },
          {
            $ref: `cid:${
              cfcLabelDocumentHash({ confidentiality: LONG_ATOMS })
            }`,
          },
          { confidentiality: ["other"] },
        ]);
        expect(table.entries.map((row) => row[2])).toEqual([0, 1, 0, 1, 2]);
      });
    });

    describe("written by the persist path", () => {
      const VALUE = { secret: "classified", note: "n" };
      const LONG_LABEL_DOCUMENT = `cid:${
        cfcLabelDocumentHash({ confidentiality: LONG_ATOMS })
      }`;

      it("stores version 3, which holds the entries a version-2 write stores", async () => {
        await withRuntime(async (runtime) => {
          const list = await declaredWrite(runtime, "list-form", VALUE, true);
          const table = await declaredWrite(
            runtime,
            "table-form",
            VALUE,
            true,
            true,
          );

          expect(list.stored?.version).toBe(2);
          expect(table.stored?.version).toBe(3);
          expect(table.envelopeWritten).toBe(true);
          expect(storedCfcMetadataEntries(table.stored!)).toEqual(
            storedCfcMetadataEntries(list.stored!),
          );
          // The label above the inline limit is a reference in both, to the
          // document the first write staged.
          const references = storedCfcMetadataEntries(table.stored!)
            .map((entry) => entry.label)
            .filter(isCfcLabelReference);
          expect(references.length).toBeGreaterThan(0);
          for (const reference of references) {
            expect(list.cidWrites).toContain(reference.$ref);
          }

          await runtime.storageManager.synced();
          const tx = runtime.edit();
          const resolved = readStoredCfcMetadata(tx, { space, id: table.id });
          expect(resolved?.version).toBe(3);
          expect(resolved?.labelMap).toEqual(
            readStoredCfcMetadata(tx, { space, id: list.id })?.labelMap,
          );
          tx.abort();
        });
      });

      it("stages the label document a version-3 envelope references", async () => {
        await withRuntime(async (runtime) => {
          const table = await declaredWrite(
            runtime,
            "table-stages",
            VALUE,
            true,
            true,
          );

          expect(table.cidWrites).toContain(LONG_LABEL_DOCUMENT);
        });
      });

      it("stores version 1 where content-addressed labels are off", async () => {
        await withRuntime(async (runtime) => {
          const written = await declaredWrite(
            runtime,
            "table-off",
            VALUE,
            false,
            true,
          );

          expect(written.stored?.version).toBe(1);
          expect(written.cidWrites).not.toContain(LONG_LABEL_DOCUMENT);
        });
      });

      it("rewrites a stored version-2 envelope in version 3 on the next persist of the same labels", async () => {
        await withRuntime(async (runtime) => {
          const first = await declaredWrite(runtime, "migrates", VALUE, true);
          expect(first.stored?.version).toBe(2);
          await runtime.storageManager.synced();

          const second = await declaredWrite(
            runtime,
            "migrates",
            { ...VALUE, secret: "updated" },
            true,
            true,
          );

          expect(second.envelopeWritten).toBe(true);
          expect(second.stored?.version).toBe(3);
          expect(storedCfcMetadataEntries(second.stored!)).toEqual(
            storedCfcMetadataEntries(first.stored!),
          );
        });
      });

      it("writes no envelope over a stored version 3 that holds the same labels", async () => {
        await withRuntime(async (runtime) => {
          const first = await declaredWrite(
            runtime,
            "table-kept",
            VALUE,
            true,
            true,
          );
          await runtime.storageManager.synced();

          const second = await declaredWrite(
            runtime,
            "table-kept",
            { ...VALUE, secret: "updated" },
            true,
            true,
          );

          expect(second.envelopeWritten).toBe(false);
          expect(second.cidWrites).toEqual([]);
          expect(second.stored).toEqual(first.stored);
        });
      });

      it("stores version 3 in a transaction of a runtime whose `cfcLabelTableEnvelopes` flag is on", async () => {
        const runtime = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: StorageManager.emulate({ as: signer }),
          cfcContentAddressedLabels: true,
          experimental: { cfcLabelTableEnvelopes: true },
        });
        try {
          const tx = runtime.edit();
          const cell = runtime.getCell(space, "flag-on", DECLARED_SCHEMA, tx);
          cell.set(VALUE);
          tx.prepareCfc();
          expect((await tx.commit().settled).ok).toBeDefined();

          expect(
            replicaOf(runtime).getDocument(cell.getAsNormalizedFullLink().id)
              ?.cfc?.version,
          ).toBe(3);
        } finally {
          await runtime.dispose();
        }
      });

      it("stores version 2 in a transaction of a runtime that leaves the flag unset", async () => {
        await withRuntime(async (runtime) => {
          const tx = runtime.edit();
          const cell = runtime.getCell(
            space,
            "flag-unset",
            DECLARED_SCHEMA,
            tx,
          );
          cell.set(VALUE);
          tx.prepareCfc();
          expect((await tx.commit().settled).ok).toBeDefined();

          expect(
            replicaOf(runtime).getDocument(cell.getAsNormalizedFullLink().id)
              ?.cfc?.version,
          ).toBe(2);
        });
      });
    });

    describe("in a store", () => {
      /**
       * Writes `name` under the declared schema, then stores the envelope
       * that write left in its version-3 spelling, as a version-3 writer
       * would have left it.
       */
      const storeAsTable = async (
        runtime: Runtime,
        name: string,
      ): Promise<{ id: URI; written: StoredCfcMetadata }> => {
        const first = await declaredWrite(runtime, name, {
          secret: "classified",
          note: "n",
        }, true);
        await runtime.storageManager.synced();
        const id = first.id as URI;
        const seed = runtime.edit();
        seedStoredEnvelope(
          seed,
          { space, scope: "space", id, path: ["cfc"] },
          tableForm(first.stored!) as never,
        );
        expect((await seed.commit().settled).ok).toBeDefined();
        await runtime.storageManager.synced();
        expect(replicaOf(runtime).getDocument(id)?.cfc?.version).toBe(3);
        return { id, written: first.stored! };
      };

      it("reads the entries the version-2 envelope it replaced held", async () => {
        await withRuntime(async (runtime) => {
          const { id, written } = await storeAsTable(runtime, "table-read");
          const tx = runtime.edit();
          const resolved = readStoredCfcMetadata(tx, { space, id });
          expect(resolved?.version).toBe(3);
          expect(resolved?.labelMap).toEqual(
            resolveStoredCfcMetadata(
              written,
              (document) => replicaOf(runtime).getDocument(document),
            ).labelMap,
          );
          const secret = resolved!.labelMap.entries.find((entry) =>
            entry.path.join("/") === "secret" && entry.origin === "declared"
          );
          expect(secret?.label.confidentiality).toEqual(LONG_ATOMS);
          expect(loadStoredCfcEnvelope(tx, { space, id }).status).toBe(
            "loaded",
          );
          expect(
            storedCfcMetadataAppliesToPath(tx, {
              space,
              scope: "space",
              id,
              path: ["secret"],
            }),
          ).toBe(true);
          tx.abort();
        });
      });

      it("keeps the stored envelope when a write derives the same labels", async () => {
        await withRuntime(async (runtime) => {
          await storeAsTable(runtime, "table-idempotent");
          for (const contentAddressed of [true, false]) {
            const again = await declaredWrite(runtime, "table-idempotent", {
              secret: `updated-${contentAddressed}`,
              note: "n",
            }, contentAddressed);
            expect(again.envelopeWritten).toBe(false);
            expect(again.cidWrites).toEqual([]);
            expect(again.stored?.version).toBe(3);
            await runtime.storageManager.synced();
          }
        });
      });

      it("writes a version-2 envelope when a write changes the labels", async () => {
        await withRuntime(async (runtime) => {
          const { id } = await storeAsTable(runtime, "table-rewrite");
          const tx = runtime.edit();
          tx.setCfcContentAddressedLabels(true);
          const cell = runtime.getCell(space, "table-rewrite", {
            ...DECLARED_SCHEMA,
            properties: {
              ...DECLARED_SCHEMA.properties,
              extra: { type: "string", ifc: { confidentiality: ["extra"] } },
            },
          }, tx);
          cell.set({ secret: "classified", note: "n", extra: "e" });
          tx.prepareCfc();
          expect((await tx.commit().settled).ok).toBeDefined();
          const stored = replicaOf(runtime).getDocument(id)?.cfc;
          expect(stored?.version).toBe(2);
          const entries = storedCfcMetadataEntries(stored!);
          expect(entries.some((entry) => isCfcLabelReference(entry.label)))
            .toBe(true);

          const read = runtime.edit();
          const resolved = readStoredCfcMetadata(read, { space, id });
          const labelAt = (path: string) =>
            resolved!.labelMap.entries.find((entry) =>
              entry.path.join("/") === path && entry.origin === "declared"
            )?.label.confidentiality;
          expect(labelAt("secret")).toEqual(LONG_ATOMS);
          expect(labelAt("extra")).toEqual(["extra"]);
          read.abort();
        });
      });
    });
  });
});
