import { afterEach, beforeEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { join } from "@std/path";

import { Database } from "@db/sqlite";

import {
  type CapabilityRef,
  type CommitWaveInput,
  createWorkCounters,
  type RelationId,
  type RelationSchema,
  type StoredTuple,
} from "../../src/types.ts";
import { createRowLabelHeader } from "../../src/cfc/mod.ts";
import { encodeBinaryTuple } from "../../src/vm/mod.ts";
import { SqliteTupleStore } from "../../src/store/mod.ts";

const SPACE_DID = "did:key:z6MkSqliteTestSpace";
const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";

function makeSchema(
  relationId: RelationId,
  name: string,
  tableKind: "relation" | "statement" = "relation",
): RelationSchema {
  return {
    relationId,
    descriptorId: 1,
    name,
    tableKind,
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "body", kind: "utf8", nullable: false },
      { slotId: 2, fieldUid: 3, name: "ref", kind: "cap", nullable: true },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: 0,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };
}

function makeTuple(
  relationId: RelationId,
  primaryKey: string,
  seq: number,
  body: string,
  cap?: CapabilityRef,
): StoredTuple {
  const header = createRowLabelHeader();
  const slots = [
    { slotId: 0, confId: 0, integId: 0, lastSlotWriteSeq: seq },
    { slotId: 1, confId: 0, integId: 0, lastSlotWriteSeq: seq },
    { slotId: 2, confId: 0, integId: 0, lastSlotWriteSeq: seq },
  ];
  const values = [primaryKey, body, cap ?? null];
  const draft: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header,
    slots,
    values,
  };
  return {
    ...draft,
    encodedBytes: encodeBinaryTuple(draft),
  };
}

describe("SqliteTupleStore", () => {
  let tempDir: string;
  let dbPath: string;
  let store: SqliteTupleStore;

  beforeEach(() => {
    tempDir = Deno.makeTempDirSync({ prefix: "cf-sqlite-store-" });
    dbPath = join(tempDir, "space.sqlite");
    store = new SqliteTupleStore({ spaceDid: SPACE_DID, dbPath });
    store.registerSchema(makeSchema(1, "notes"));
    store.registerSchema(makeSchema(2, "comments", "statement"));
    store.registerSchema(makeSchema(99, "unrelated"));
  });

  afterEach(() => {
    store.close();
    Deno.removeSync(tempDir, { recursive: true });
  });

  describe("schema layout and single-wave durability", () => {
    it("declares WITHOUT ROWID on every relational table in SQLite", () => {
      store.close();
      const rawDb = new Database(dbPath, { readonly: true });
      try {
        const tables = rawDb
          .prepare(
            "SELECT name, sql FROM sqlite_master WHERE type = 'table' ORDER BY name",
          )
          .all<{ name: string; sql: string }>();
        const expectedTables = [
          "aspect_postings",
          "cur",
          "egress",
          "hist",
          "idx",
          "log",
          "mat",
          "meta",
          "outbox",
          "refin",
          "schemas",
          "user_cur",
          "user_seq_heads",
        ];
        expect(tables.map((t) => t.name)).toEqual(expectedTables);
        for (const table of tables) {
          expect(table.sql.toUpperCase()).toContain("WITHOUT ROWID");
        }
      } finally {
        rawDb.close();
      }
    });

    it("commits one wave with walRecordsWritten equal to 1 and persists across reopen", () => {
      const counters = createWorkCounters();
      const tuple = makeTuple(1, "pk-1", 1, "hello wal");
      const res = store.commitWave(
        {
          eventId: "ev-1",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [{ relationId: 1, tuple, weight: 1 }],
          stagedOutboxIntents: [],
        },
        counters,
      );

      expect(res.committedSeq).toBe(1);
      expect(store.headSeq()).toBe(1);
      expect(counters.walRecordsWritten).toBe(1);
      expect(counters.walBytesWritten).toBeGreaterThan(0);

      store.close();
      store = new SqliteTupleStore({ spaceDid: SPACE_DID, dbPath });
      expect(store.headSeq()).toBe(1);
      expect(store.currentLtHashHex()).toBe(res.ltHashHex);
      expect(store.currentMmrRootHex()).toBe(res.mmrRootHex);
      expect(store.getTuple(1, "pk-1")?.values[1]).toBe("hello wal");
    });

    it("commits a 100-wave durable burst in one amortized transaction", () => {
      const counters = createWorkCounters();
      const waves: CommitWaveInput[] = [];
      for (let i = 1; i <= 100; i++) {
        waves.push({
          eventId: `burst-${i}`,
          actorDid: ALICE,
          timeSec: 2000 + i,
          partition: { kind: "space" },
          deltas: [
            {
              relationId: 1,
              tuple: makeTuple(1, `row-${i}`, i, `body-${i}`),
              weight: 1,
            },
          ],
          stagedOutboxIntents: [],
        });
      }

      const results = store.commitGroup(waves, counters);
      expect(results).toHaveLength(100);
      expect(results[0].committedSeq).toBe(1);
      expect(results[99].committedSeq).toBe(100);
      expect(store.headSeq()).toBe(100);
      expect(counters.walRecordsWritten).toBe(100);
      expect(store.scanRelation(1)).toHaveLength(100);
    });
  });

  describe("isolated user partition sequences", () => {
    it("advances userHeadSeq without incrementing shared headSeq", () => {
      store.commitWave({
        eventId: "shared-1",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "s1", 1, "shared"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      expect(store.headSeq()).toBe(1);
      expect(store.userHeadSeq(ALICE)).toBe(0);

      const userRes1 = store.commitWave({
        eventId: "user-1",
        actorDid: ALICE,
        timeSec: 1001,
        partition: { kind: "user", ownerDid: ALICE },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "u1", 1, "alice-secret"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      const userRes2 = store.commitWave({
        eventId: "user-2",
        actorDid: BOB,
        timeSec: 1002,
        partition: { kind: "user", ownerDid: BOB },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "u2", 1, "bob-secret"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });

      expect(userRes1.committedSeq).toBe(1);
      expect(userRes2.committedSeq).toBe(1);
      expect(store.headSeq()).toBe(1);
      expect(store.userHeadSeq(ALICE)).toBe(1);
      expect(store.userHeadSeq(BOB)).toBe(1);

      expect(store.getTuple(1, "u1")).toBeUndefined();
      expect(store.getTuple(1, "u1", { userPartitionDid: ALICE })?.values[1])
        .toBe("alice-secret");
      expect(store.getTuple(1, "u1", { userPartitionDid: BOB }))
        .toBeUndefined();
      expect(
        store.scanRelation(1, { includeUserPartitionDid: ALICE }).map((t) =>
          t.primaryKey
        ),
      ).toEqual(["s1", "u1"]);
    });
  });

  describe("refin, idx, and aspect_postings index efficiency", () => {
    it("maintains refin incrementally and probes matching CapabilityRef targets in one seek", () => {
      const capA: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "target-A",
        targetSpaceDid: SPACE_DID,
        linkConfId: 0,
        linkIntegId: 0,
      };
      const capB: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "target-B",
        targetSpaceDid: SPACE_DID,
        linkConfId: 0,
        linkIntegId: 0,
      };

      const waves: CommitWaveInput[] = [];
      for (let i = 1; i <= 50; i++) {
        waves.push({
          eventId: `seed-${i}`,
          actorDid: ALICE,
          timeSec: 3000 + i,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, `k-${i}`, i, `b-${i}`, i <= 3 ? capA : capB),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }
      store.commitGroup(waves);

      const counters = createWorkCounters();
      const matchesA = store.probeByTargetCap(1, "target-A", counters);
      expect(matchesA.map((t) => t.primaryKey)).toEqual(["k-1", "k-2", "k-3"]);
      expect(counters.indexSeeks).toBe(1);
      expect(counters.rowsVisited).toBe(3);

      // Updating k-2 to capB removes its old target-A refin entry.
      store.commitWave({
        eventId: "relink-2",
        actorDid: ALICE,
        timeSec: 3100,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "k-2", 51, "b-2", capB),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      const updatedA = store.probeByTargetCap(1, "target-A");
      expect(updatedA.map((t) => t.primaryKey)).toEqual(["k-1", "k-3"]);
    });

    it("supports covering secondary index probes in one seek", () => {
      store.registerSecondaryIndex({
        indexName: "by_body",
        relationId: 1,
        slotId: 1,
      });
      store.commitGroup([
        {
          eventId: "idx-1",
          actorDid: ALICE,
          timeSec: 10,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "p1", 1, "alpha"),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
        {
          eventId: "idx-2",
          actorDid: ALICE,
          timeSec: 11,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "p2", 2, "beta"),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
      ]);

      const counters = createWorkCounters();
      const rows = store.probeSecondaryIndex(1, "by_body", "alpha", counters);
      expect(rows.map((r) => r.primaryKey)).toEqual(["p1"]);
      expect(counters.indexSeeks).toBe(1);
      expect(counters.rowsVisited).toBe(1);
    });

    it("reads only the 50 relevant aspect deltas across 1,000 unrelated commits", () => {
      const waves: CommitWaveInput[] = [];
      for (let i = 1; i <= 1050; i++) {
        if (i % 21 === 0) {
          const idx = i / 21;
          waves.push({
            eventId: `aspect-${idx}`,
            actorDid: ALICE,
            timeSec: 4000 + i,
            partition: { kind: "space" },
            deltas: [{
              relationId: 2,
              tuple: makeTuple(2, `c-${idx}`, i, `comment-${idx}`),
              weight: 1,
            }],
            stagedOutboxIntents: [],
          });
        } else {
          waves.push({
            eventId: `unrelated-${i}`,
            actorDid: ALICE,
            timeSec: 4000 + i,
            partition: { kind: "space" },
            deltas: [{
              relationId: 99,
              tuple: makeTuple(99, `u-${i}`, i, "noise"),
              weight: 1,
            }],
            stagedOutboxIntents: [],
          });
        }
      }
      store.commitGroup(waves);

      const counters = createWorkCounters();
      const deltas = store.readAspectDeltasSince(2, 0, counters);
      expect(deltas).toHaveLength(50);
      expect(counters.indexSeeks).toBe(1);
      expect(counters.rowsVisited).toBe(50);

      // Catch-up strictly after the 40th aspect commit visits only 10 deltas.
      const seq40 = deltas[39].tuple.updatedSeq;
      const tailCounters = createWorkCounters();
      const tailDeltas = store.readAspectDeltasSince(2, seq40, tailCounters);
      expect(tailDeltas).toHaveLength(10);
      expect(tailCounters.indexSeeks).toBe(1);
      expect(tailCounters.rowsVisited).toBe(10);
    });
  });

  describe("§8.10.7 outbox/egress, mat checkpoints, and COLD parking", () => {
    it("writes permanent create-only egress before retiring outbox at seq' > seq", () => {
      store.commitWave({
        eventId: "stage-1",
        actorDid: ALICE,
        timeSec: 100,
        partition: { kind: "space" },
        deltas: [],
        stagedOutboxIntents: [{
          outboxId: "ob-1",
          stagedAtSeq: 1,
          sinkName: "https",
          destination: "https://example.org/hook",
          valueDigest: "blake3:abcd",
          payloadText: '{"ok":true}',
          idempotencyKey: "idem-1",
          payloadConfId: 0,
          payloadIntegId: 0,
        }],
      });
      expect(store.pendingOutboxIntents()).toHaveLength(1);
      expect(store.egressOutcomes()).toHaveLength(0);

      store.commitWave({
        eventId: "egress-1",
        actorDid: ALICE,
        timeSec: 101,
        partition: { kind: "space" },
        deltas: [],
        stagedOutboxIntents: [],
        egressOutcome: {
          outboxId: "ob-1",
          stagedAtSeq: 1,
          recordedAtSeq: 2,
          status: "sent",
          destination: "https://example.org/hook",
          valueDigest: "blake3:abcd",
        },
      });
      expect(store.pendingOutboxIntents()).toHaveLength(0);
      expect(store.egressOutcomes()).toEqual([{
        outboxId: "ob-1",
        stagedAtSeq: 1,
        recordedAtSeq: 2,
        status: "sent",
        destination: "https://example.org/hook",
        valueDigest: "blake3:abcd",
      }]);
    });

    it("saves and loads disposable mat checkpoints without changing state roots", () => {
      store.commitWave({
        eventId: "base-1",
        actorDid: ALICE,
        timeSec: 100,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "k1", 1, "v1"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      const rootBefore = store.currentLtHashHex();
      const mmrBefore = store.currentMmrRootHex();

      const payload = new Uint8Array([10, 20, 30, 40]);
      store.saveMatCheckpoint("view-1", "blake3:plan-a", 1, payload);

      expect(store.loadMatCheckpoint("view-1", "blake3:plan-b"))
        .toBeUndefined();
      expect(store.loadMatCheckpoint("view-1", "blake3:plan-a")).toEqual({
        atSeq: 1,
        payload,
      });
      expect(store.currentLtHashHex()).toBe(rootBefore);
      expect(store.currentMmrRootHex()).toBe(mmrBefore);
    });

    it("closes SQLite on parkCold() and restores exact LtHash and MMR root on wakeFromCold()", () => {
      store.commitWave({
        eventId: "cold-1",
        actorDid: ALICE,
        timeSec: 100,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "k1", 1, "persisted"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      const seqBefore = store.headSeq();
      const ltBefore = store.currentLtHashHex();
      const mmrBefore = store.currentMmrRootHex();

      store.parkCold();
      expect(store.isParkedCold()).toBe(true);
      expect(store.accessForTestingOnly.hasOpenDatabase).toBe(false);
      expect(() => store.getTuple(1, "k1")).toThrow();

      store.wakeFromCold();
      expect(store.isParkedCold()).toBe(false);
      expect(store.accessForTestingOnly.hasOpenDatabase).toBe(true);
      expect(store.headSeq()).toBe(seqBefore);
      expect(store.currentLtHashHex()).toBe(ltBefore);
      expect(store.currentMmrRootHex()).toBe(mmrBefore);
      expect(store.registeredSchemas().map((s) => s.relationId)).toEqual([
        1,
        2,
        99,
      ]);
      expect(store.getTuple(1, "k1")?.values[1]).toBe("persisted");
    });
  });
});
