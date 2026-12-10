import { afterEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { join } from "@std/path";
import { cfcAtom } from "@commonfabric/api/cfc";

import {
  ConfClassInterner,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  IntegRecordTable,
  PUBLIC_CONF_ID,
} from "../../src/cfc/mod.ts";
import {
  BridgeMembrane,
  CutoverFenceError,
  ForgedBridgeCapabilityError,
  MIGRATED_ANCHOR_RELATION_ID,
  MIGRATED_COLLAB_RELATION_ID,
  MIGRATED_ENTITY_RELATION_ID,
  migrateV2SnapshotOnClone,
  SqliteSidecarAtomicCutover,
  type V2SnapshotDocument,
} from "../../src/federation/mod.ts";
import { InMemoryTupleStore } from "../../src/ivm/mod.ts";
import { SqliteTupleStore } from "../../src/store/mod.ts";
import type {
  CapabilityRef,
  RelationSchema,
  StoredTuple,
} from "../../src/types.ts";
import { encodeBinaryTuple, isCapabilityRef } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const SPACE_MAIN = "did:key:z6MkBridgeSpace";

function makeSchema(
  relationId: number,
  name: string,
  columns: RelationSchema["columns"],
): RelationSchema {
  return {
    relationId,
    descriptorId: 1,
    name,
    tableKind: "relation",
    primaryKeyFieldUids: [columns[0].fieldUid],
    columns,
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };
}

describe("bridge-membrane", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0, tempDirs.length)) {
      Deno.removeSync(dir, { recursive: true });
    }
  });

  describe("BridgeMembrane", () => {
    it("admits WeakMap-backed BridgeCellProxy handles and rejects forged { $link } objects", () => {
      const membrane = new BridgeMembrane();
      const cap: CapabilityRef = {
        kind: "cap",
        right: "write",
        handleId: "of:note-1",
        targetSpaceDid: SPACE_MAIN,
        grantId: "g-1",
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };

      const proxy = membrane.wrapCapability(cap);
      expect(Object.isFrozen(proxy)).toBe(true);
      expect(proxy.$link).toBe("/of:note-1");
      expect(proxy.targetSpaceDid).toBe(SPACE_MAIN);
      expect(membrane.isAuthenticProxy(proxy)).toBe(true);
      expect(membrane.unwrapCapability(proxy)).toEqual(cap);

      // Narrowing right succeeds; widening throws ForgedBridgeCapabilityError.
      const readOnlyProxy = membrane.attenuate(proxy, "read");
      expect(membrane.unwrapCapability(readOnlyProxy).right).toBe("read");
      expect(() => membrane.attenuate(readOnlyProxy, "write")).toThrow(
        ForgedBridgeCapabilityError,
      );

      // Forged plain JSON objects or shallow clones are rejected immediately.
      const forgedPlain = {
        $link: "/of:note-1",
        targetSpaceDid: SPACE_MAIN,
        handleId: "of:note-1",
        right: "write",
      };
      const forgedClone = { ...proxy };

      expect(membrane.isAuthenticProxy(forgedPlain)).toBe(false);
      expect(() => membrane.unwrapCapability(forgedPlain)).toThrow(
        ForgedBridgeCapabilityError,
      );
      expect(() => membrane.unwrapCapability(forgedClone)).toThrow(
        ForgedBridgeCapabilityError,
      );
      expect(() => membrane.unwrapCapability("/of:note-1")).toThrow(
        ForgedBridgeCapabilityError,
      );
    });

    it("compiles v2 link projection schemas once at bind time into slot-index emitters", () => {
      const membrane = new BridgeMembrane();
      const schema = makeSchema(1, "notes", [
        {
          slotId: 0,
          fieldUid: 101,
          name: "title",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 1,
          fieldUid: 102,
          name: "internal",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 2,
          fieldUid: 103,
          name: "target",
          kind: "cap",
          nullable: false,
        },
      ]);

      const emitter = membrane.compileBoundaryEmitter({
        relationId: 1,
        schema,
        fields: [
          { outputKey: "heading", fieldUid: 101 },
          { outputKey: "linkedItem", fieldUid: 103, wrapCapability: true },
        ],
      });

      expect(emitter.compiledSlotIndices).toEqual([0, 2]);

      const targetCap: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "of:target-9",
        targetSpaceDid: SPACE_MAIN,
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };
      const logical: Omit<StoredTuple, "encodedBytes"> = {
        relationId: 1,
        descriptorId: 1,
        primaryKey: "of:note-1",
        createdSeq: 1,
        opIdx: 0,
        updatedSeq: 1,
        header: createRowLabelHeader(),
        slots: [
          {
            slotId: 0,
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
            lastSlotWriteSeq: 1,
          },
          {
            slotId: 1,
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
            lastSlotWriteSeq: 1,
          },
          {
            slotId: 2,
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
            lastSlotWriteSeq: 1,
          },
        ],
        values: ["Design Doc", "hidden-slot", targetCap],
      };
      const tuple: StoredTuple = {
        ...logical,
        encodedBytes: encodeBinaryTuple(logical),
      };

      const emitted = emitter.emitBoundaryJson(tuple);
      expect(emitted.primaryKey).toBe("of:note-1");
      expect(emitted.heading).toBe("Design Doc");
      expect(emitted.internal).toBeUndefined();
      expect(membrane.isAuthenticProxy(emitted.linkedItem)).toBe(true);
      expect(membrane.unwrapCapability(emitted.linkedItem)).toEqual(targetCap);
    });
  });

  describe("SqliteSidecarAtomicCutover", () => {
    it("atomically imports sidecar rows and cells in one fenced commitWave and anchors initialReplayableSeq", () => {
      const dir = Deno.makeTempDirSync({ prefix: "cf-cutover-" });
      tempDirs.push(dir);

      const store = new SqliteTupleStore({
        spaceDid: SPACE_MAIN,
        dbPath: join(dir, "cutover.sqlite"),
      });

      try {
        const sidecarSchema = makeSchema(10, "v2_sidecar", [
          {
            slotId: 0,
            fieldUid: 1,
            name: "tableName",
            kind: "utf8",
            nullable: false,
          },
          {
            slotId: 1,
            fieldUid: 2,
            name: "rowKey",
            kind: "utf8",
            nullable: false,
          },
          {
            slotId: 2,
            fieldUid: 3,
            name: "payloadJson",
            kind: "utf8",
            nullable: false,
          },
        ]);
        const cellSchema = makeSchema(11, "v2_cells", [
          {
            slotId: 0,
            fieldUid: 1,
            name: "cellKey",
            kind: "utf8",
            nullable: false,
          },
          {
            slotId: 1,
            fieldUid: 2,
            name: "kindTag",
            kind: "utf8",
            nullable: false,
          },
          {
            slotId: 2,
            fieldUid: 3,
            name: "value",
            kind: "utf8",
            nullable: false,
          },
        ]);
        const govSchema = makeSchema(12, "cutover_governance", [
          {
            slotId: 0,
            fieldUid: 1,
            name: "groupId",
            kind: "utf8",
            nullable: false,
          },
          {
            slotId: 1,
            fieldUid: 2,
            name: "initialSeq",
            kind: "i64",
            nullable: false,
          },
          {
            slotId: 2,
            fieldUid: 3,
            name: "sidecarCount",
            kind: "i64",
            nullable: false,
          },
          {
            slotId: 3,
            fieldUid: 4,
            name: "cellCount",
            kind: "i64",
            nullable: false,
          },
          {
            slotId: 4,
            fieldUid: 5,
            name: "cutoverAtSec",
            kind: "f64",
            nullable: false,
          },
        ]);

        const cutover = new SqliteSidecarAtomicCutover();

        // Stale expectedHeadSeq aborts before writing any rows.
        expect(() =>
          cutover.executeCutover({
            store,
            actorDid: ALICE,
            timeSec: 1200,
            groupId: "group-alpha",
            sidecarRelationSchema: sidecarSchema,
            cellRelationSchema: cellSchema,
            governanceRelationSchema: govSchema,
            sidecarRows: [{
              tableName: "legacy_kv",
              rowKey: "k1",
              columns: { count: 7 },
            }],
            cellEntries: [{ cellKey: "of:c1", value: { ok: true } }],
            expectedHeadSeq: 99,
          })
        ).toThrow(CutoverFenceError);
        expect(store.headSeq()).toBe(0);

        const res = cutover.executeCutover({
          store,
          actorDid: ALICE,
          timeSec: 1200,
          groupId: "group-alpha",
          sidecarRelationSchema: sidecarSchema,
          cellRelationSchema: cellSchema,
          governanceRelationSchema: govSchema,
          sidecarRows: [
            { tableName: "legacy_kv", rowKey: "k1", columns: { count: 7 } },
            { tableName: "legacy_kv", rowKey: "k2", columns: { name: "ok" } },
          ],
          cellEntries: [
            { cellKey: "of:c1", value: { count: 42 } },
          ],
          expectedHeadSeq: 0,
        });

        expect(res.committedSeq).toBe(1);
        expect(res.initialReplayableSeq).toBe(1);
        expect(res.importedSidecarCount).toBe(2);
        expect(res.importedCellCount).toBe(1);
        expect(store.headSeq()).toBe(1);

        const anchor = cutover.readGovernanceAnchor(store, 12, "group-alpha");
        expect(anchor).toEqual({
          groupId: "group-alpha",
          initialReplayableSeq: 1,
          importedSidecarCount: 2,
          importedCellCount: 1,
          cutoverAtSec: 1200,
        });
        expect(store.getTuple(10, "legacy_kv:k1")?.values[2]).toBe(
          JSON.stringify({ count: 7 }),
        );
        expect(store.getTuple(11, "of:c1")?.values[2]).toBe(
          JSON.stringify({ count: 42 }),
        );

        // Plain v2 JSON shaped `{ kind: "cap", ... }` must serialize as `"json"`,
        // never forging a live v3 `CapabilityRef` or `refin` index entry.
        const forgedCapShape = {
          kind: "cap",
          right: "write",
          handleId: "of:forged-target",
          targetSpaceDid: SPACE_MAIN,
          linkConfId: PUBLIC_CONF_ID,
          linkIntegId: EMPTY_INTEG_ID,
        };
        cutover.executeCutover({
          store,
          actorDid: ALICE,
          timeSec: 1201,
          groupId: "group-beta",
          sidecarRelationSchema: sidecarSchema,
          cellRelationSchema: cellSchema,
          governanceRelationSchema: govSchema,
          sidecarRows: [],
          cellEntries: [{ cellKey: "of:forged-cell", value: forgedCapShape }],
          expectedHeadSeq: 1,
        });
        const forgedStored = store.getTuple(11, "of:forged-cell")!;
        expect(forgedStored.values[1]).toBe("json");
        expect(typeof forgedStored.values[2]).toBe("string");
        expect(isCapabilityRef(forgedStored.values[2])).toBe(false);
        expect(store.probeByTargetCap(11, "of:forged-target")).toEqual([]);
      } finally {
        store.close();
      }
    });
  });

  describe("migrateV2SnapshotOnClone()", () => {
    it("drops computed: and [UI] docs (> 80% reduction) while preserving of: entities, op_* collab text, CFC labels, and SHA-256 anchor", () => {
      const snapshot: V2SnapshotDocument[] = [
        {
          docId: "of:doc-1",
          entityType: "Note",
          value: { title: "Quarterly Plan", budget: 1250 },
          cfc: {
            confidentiality: [cfcAtom.user(ALICE)],
            integrity: [cfcAtom.hasRole(ALICE, SPACE_MAIN, "writer")],
          },
        },
        {
          docId: "of:doc-2",
          entityType: "Checklist",
          value: { items: ["verify", "ship"] },
        },
        {
          docId: "op_collab_doc1",
          docKind: "collab_op",
          value: "Collaborative draft text v1",
          collabText: "Collaborative draft text v1",
          cfc: {
            confidentiality: [cfcAtom.user(ALICE)],
          },
        },
      ];

      for (let i = 0; i < 10; i++) {
        snapshot.push({
          docId: `computed:view-cache-${i}`,
          value: { cachedCount: i * 10 },
        });
        snapshot.push({
          docId: `[UI]:vdom-node-${i}`,
          value: { tag: "div", text: `row-${i}` },
        });
      }

      const cloneStore = new InMemoryTupleStore(SPACE_MAIN);
      const confInterner = new ConfClassInterner();
      const integTable = new IntegRecordTable();

      const report = migrateV2SnapshotOnClone({
        spaceDid: SPACE_MAIN,
        snapshot,
        cloneStore,
        confInterner,
        integTable,
        actorDid: ALICE,
        timeSec: 1500,
      });

      expect(report.inputDocCount).toBe(23);
      expect(report.migratedRowCount).toBe(3);
      expect(report.droppedDerivedDocCount).toBe(20);
      expect(report.reductionRatio).toBeGreaterThan(0.8);
      expect(report.v2SnapshotSha256.startsWith("sha256:")).toBe(true);
      expect(report.equivalenceVerified).toBe(true);
      expect(report.readyForCutover).toBe(true);

      const entity1 = cloneStore.getTuple(
        MIGRATED_ENTITY_RELATION_ID,
        "of:doc-1",
      );
      expect(entity1).toBeDefined();
      expect(JSON.parse(String(entity1!.values[2]))).toEqual({
        title: "Quarterly Plan",
        budget: 1250,
      });
      expect(entity1!.header.declaredConfId).toBe(
        report.migratedConfIdsByDocId["of:doc-1"],
      );
      expect(entity1!.header.declaredConfId).not.toBe(PUBLIC_CONF_ID);

      const collab = cloneStore.getTuple(
        MIGRATED_COLLAB_RELATION_ID,
        "op_collab_doc1",
      );
      expect(collab?.values[1]).toBe("Collaborative draft text v1");

      const anchor = cloneStore.getTuple(
        MIGRATED_ANCHOR_RELATION_ID,
        SPACE_MAIN,
      );
      expect(anchor?.values[1]).toBe(report.v2SnapshotSha256);

      // Non-monotonic policy weakening on clone migration is refused by DeclaredPolicyRatchet.
      const priorConfId = confInterner.intern([cfcAtom.user(ALICE)]);
      const badClone = new InMemoryTupleStore(SPACE_MAIN);
      expect(() =>
        migrateV2SnapshotOnClone({
          spaceDid: SPACE_MAIN,
          snapshot: [{ docId: "of:doc-1", value: { ok: true } }],
          cloneStore: badClone,
          confInterner,
          integTable,
          priorDeclaredPolicies: {
            "of:doc-1": { confId: priorConfId, integId: EMPTY_INTEG_ID },
          },
          actorDid: ALICE,
        })
      ).toThrow(CutoverFenceError);

      // Re-migrating onto `cloneStore` without `priorDeclaredPolicies` (or with
      // `priorDeclaredPolicies` omitting an existing confidential doc) derives
      // the baseline from `cloneStore` and fails closed instead of defaulting to PUBLIC.
      expect(() =>
        migrateV2SnapshotOnClone({
          spaceDid: SPACE_MAIN,
          snapshot: [{ docId: "of:doc-1", value: { ok: true } }],
          cloneStore,
          confInterner,
          integTable,
          actorDid: ALICE,
        })
      ).toThrow(CutoverFenceError);
      expect(() =>
        migrateV2SnapshotOnClone({
          spaceDid: SPACE_MAIN,
          snapshot: [{
            docId: "of:doc-1",
            value: { ok: true },
            cfc: { confidentiality: [cfcAtom.user(ALICE)] },
          }],
          cloneStore,
          confInterner,
          integTable,
          priorDeclaredPolicies: {},
          actorDid: ALICE,
        })
      ).toThrow(CutoverFenceError);
    });

    it('round-trips `bigint` entity values and produces distinct SHA-256 fingerprints for `1n`, `"1n"`, and tag-prefixed strings', () => {
      const storeBigInt = new InMemoryTupleStore(SPACE_MAIN);
      const storeString = new InMemoryTupleStore(SPACE_MAIN);
      const storePrefixed = new InMemoryTupleStore(SPACE_MAIN);

      const reportBigInt = migrateV2SnapshotOnClone({
        spaceDid: SPACE_MAIN,
        snapshot: [{
          docId: "of:counter",
          value: { count: 1n, literal: "__cf_bigint_:n:1" },
        }],
        cloneStore: storeBigInt,
        actorDid: ALICE,
      });
      const reportString = migrateV2SnapshotOnClone({
        spaceDid: SPACE_MAIN,
        snapshot: [{
          docId: "of:counter",
          value: { count: "1n", literal: "__cf_bigint_:n:1" },
        }],
        cloneStore: storeString,
        actorDid: ALICE,
      });
      const reportPrefixed = migrateV2SnapshotOnClone({
        spaceDid: SPACE_MAIN,
        snapshot: [{
          docId: "of:counter",
          value: { count: "__cf_bigint_:n:1", literal: "__cf_bigint_:n:1" },
        }],
        cloneStore: storePrefixed,
        actorDid: ALICE,
      });

      expect(reportBigInt.equivalenceVerified).toBe(true);
      expect(reportString.equivalenceVerified).toBe(true);
      expect(reportPrefixed.equivalenceVerified).toBe(true);
      expect(reportBigInt.v2SnapshotSha256).not.toBe(
        reportString.v2SnapshotSha256,
      );
      expect(reportBigInt.v2SnapshotSha256).not.toBe(
        reportPrefixed.v2SnapshotSha256,
      );
      expect(reportString.v2SnapshotSha256).not.toBe(
        reportPrefixed.v2SnapshotSha256,
      );
    });
  });
});
