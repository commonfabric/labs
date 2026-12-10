import { afterEach, beforeEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  type CapabilityRef,
  type CommitWaveInput,
  createWorkCounters,
  type RelationId,
  type RelationSchema,
  type StoredTuple,
} from "../../src/types.ts";
import { createRowLabelHeader } from "../../src/cfc/mod.ts";
import { encodeBinaryTuple, WasmCoreEngine } from "../../src/vm/mod.ts";
import {
  Blake3LtHash,
  CrdtTextSidecar,
  EnclavePageAuthenticationError,
  encodeLtHashElement,
  MmrSlottedTupleStore,
  SqliteTupleStore,
} from "../../src/store/mod.ts";

const SPACE_DID = "did:key:z6MkMmrTestSpace";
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
      { slotId: 1, fieldUid: 2, name: "counter", kind: "i64", nullable: false },
      { slotId: 2, fieldUid: 3, name: "body", kind: "utf8", nullable: false },
      { slotId: 3, fieldUid: 4, name: "ref", kind: "cap", nullable: true },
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
  counter: bigint,
  body: string,
  cap?: CapabilityRef,
): StoredTuple {
  const header = createRowLabelHeader();
  const slots = [
    { slotId: 0, confId: 0, integId: 0, lastSlotWriteSeq: seq },
    { slotId: 1, confId: 0, integId: 0, lastSlotWriteSeq: seq },
    { slotId: 2, confId: 0, integId: 0, lastSlotWriteSeq: seq },
    { slotId: 3, confId: 0, integId: 0, lastSlotWriteSeq: seq },
  ];
  const values = [primaryKey, counter, body, cap ?? null];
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

describe("MmrSlottedTupleStore", () => {
  let tempDir: string;
  let storeDir: string;
  let store: MmrSlottedTupleStore;

  beforeEach(() => {
    tempDir = Deno.makeTempDirSync({ prefix: "cf-mmr-store-" });
    storeDir = join(tempDir, "mmr-store");
    store = new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir });
    store.registerSchema(makeSchema(1, "notes"));
    store.registerSchema(makeSchema(2, "comments", "statement"));
    store.registerSchema(makeSchema(99, "unrelated"));
  });

  afterEach(() => {
    store.close();
    Deno.removeSync(tempDir, { recursive: true });
  });

  describe("TupleStore conformance and cross-store LtHash equivalence", () => {
    it("commits 1-event and 100-wave bursts with hash-chained WAL frames and userSeq isolation", () => {
      const counters = createWorkCounters();
      const res1 = store.commitWave(
        {
          eventId: "w-1",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "k1", 1, 7n, "short"),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
        counters,
      );
      expect(res1.committedSeq).toBe(1);
      expect(counters.walRecordsWritten).toBe(1);

      const userRes = store.commitWave({
        eventId: "u-1",
        actorDid: BOB,
        timeSec: 1001,
        partition: { kind: "user", ownerDid: BOB },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "priv", 1, 99n, "bob-only"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      expect(userRes.committedSeq).toBe(1);
      expect(store.headSeq()).toBe(1);
      expect(store.userHeadSeq(BOB)).toBe(1);
      expect(store.getTuple(1, "priv")).toBeUndefined();
      expect(store.getTuple(1, "priv", { userPartitionDid: BOB })?.values[2])
        .toBe("bob-only");

      const burst: CommitWaveInput[] = [];
      for (let i = 1; i <= 100; i++) {
        burst.push({
          eventId: `b-${i}`,
          actorDid: ALICE,
          timeSec: 2000 + i,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, `row-${i}`, i + 1, BigInt(i), `item-${i}`),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }
      const burstCounters = createWorkCounters();
      const burstRes = store.commitGroup(burst, burstCounters);
      expect(burstRes).toHaveLength(100);
      expect(burstCounters.walRecordsWritten).toBe(100);
      expect(store.headSeq()).toBe(101);
    });

    it("reads only the 50 relevant aspect deltas across 1,000 unrelated commits and maintains refin", () => {
      const capA: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "cap-target-1",
        targetSpaceDid: SPACE_DID,
        linkConfId: 0,
        linkIntegId: 0,
      };
      const waves: CommitWaveInput[] = [];
      for (let i = 1; i <= 1050; i++) {
        if (i % 21 === 0) {
          const idx = i / 21;
          waves.push({
            eventId: `asp-${idx}`,
            actorDid: ALICE,
            timeSec: 3000 + i,
            partition: { kind: "space" },
            deltas: [{
              relationId: 2,
              tuple: makeTuple(
                2,
                `c-${idx}`,
                i,
                BigInt(idx),
                `comment-${idx}`,
                idx <= 2 ? capA : undefined,
              ),
              weight: 1,
            }],
            stagedOutboxIntents: [],
          });
        } else {
          waves.push({
            eventId: `unrel-${i}`,
            actorDid: ALICE,
            timeSec: 3000 + i,
            partition: { kind: "space" },
            deltas: [{
              relationId: 99,
              tuple: makeTuple(99, `u-${i}`, i, 0n, "noise"),
              weight: 1,
            }],
            stagedOutboxIntents: [],
          });
        }
      }
      store.commitGroup(waves);

      const aspectCounters = createWorkCounters();
      const deltas = store.readAspectDeltasSince(2, 0, aspectCounters);
      expect(deltas).toHaveLength(50);
      expect(aspectCounters.indexSeeks).toBe(1);
      expect(aspectCounters.rowsVisited).toBe(50);

      const refinCounters = createWorkCounters();
      const capMatches = store.probeByTargetCap(
        2,
        "cap-target-1",
        refinCounters,
      );
      expect(capMatches.map((t) => t.primaryKey)).toEqual(["c-1", "c-2"]);
      expect(refinCounters.indexSeeks).toBe(1);
      expect(refinCounters.rowsVisited).toBe(2);
    });

    it("produces identical BLAKE3-LtHash and MMR roots to SqliteTupleStore and WasmLtHashAccumulator", async () => {
      const sqliteStore = new SqliteTupleStore({
        spaceDid: SPACE_DID,
        dbPath: join(tempDir, "sqlite-peer.sqlite"),
      });
      sqliteStore.registerSchema(makeSchema(1, "notes"));

      try {
        const tuple1 = makeTuple(1, "alpha", 1, 10n, "one");
        const tuple2 = makeTuple(1, "beta", 2, 20n, "two");
        const tuple1Updated = makeTuple(1, "alpha", 3, 11n, "one-updated");

        const waves: CommitWaveInput[] = [
          {
            eventId: "e1",
            actorDid: ALICE,
            timeSec: 100,
            partition: { kind: "space" },
            deltas: [{ relationId: 1, tuple: tuple1, weight: 1 }],
            stagedOutboxIntents: [],
          },
          {
            eventId: "e2",
            actorDid: ALICE,
            timeSec: 101,
            partition: { kind: "space" },
            deltas: [{ relationId: 1, tuple: tuple2, weight: 1 }],
            stagedOutboxIntents: [],
          },
          {
            eventId: "e3",
            actorDid: ALICE,
            timeSec: 102,
            partition: { kind: "space" },
            deltas: [
              { relationId: 1, tuple: tuple1Updated, weight: 1 },
              { relationId: 1, tuple: tuple2, weight: -1 },
            ],
            stagedOutboxIntents: [],
          },
        ];

        const mmrRes = store.commitGroup(waves);
        const sqlRes = sqliteStore.commitGroup(waves);

        expect(mmrRes[2].ltHashHex).toBe(sqlRes[2].ltHashHex);
        expect(mmrRes[2].mmrRootHex).toBe(sqlRes[2].mmrRootHex);

        // Verify exact equivalence against the Rust WASM LtHash accumulator.
        const engine = await WasmCoreEngine.create();
        using wasmAcc = engine.ltHashCreate();
        const tsAcc = new Blake3LtHash();
        const elem = encodeLtHashElement(
          "space",
          1,
          "alpha",
          tuple1Updated.encodedBytes,
        );
        wasmAcc.addElement(elem);
        tsAcc.addElement(elem);
        expect(wasmAcc.digestHex()).toBe(tsAcc.digestHex());
        expect(mmrRes[2].ltHashHex).toBe(wasmAcc.digestHex());
      } finally {
        sqliteStore.close();
      }
    });

    it("replays only WAL frames strictly after appliedSeq on wakeFromCold", () => {
      for (let i = 1; i <= 3; i++) {
        store.commitWave({
          eventId: `ckpt-${i}`,
          actorDid: ALICE,
          timeSec: 100 + i,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, `k-${i}`, i, BigInt(i), `v-${i}`),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }
      store.flushCheckpoint();
      expect(store.accessForTestingOnly.appliedCheckpointSeq).toBe(3);

      // Commit frames 4 and 5 after checkpoint without flushing another checkpoint.
      for (let i = 4; i <= 5; i++) {
        store.commitWave({
          eventId: `tail-${i}`,
          actorDid: ALICE,
          timeSec: 100 + i,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, `k-${i}`, i, BigInt(i), `v-${i}`),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }
      const expectedLt = store.currentLtHashHex();
      const expectedMmr = store.currentMmrRootHex();
      store.close();

      store = new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir });
      expect(store.headSeq()).toBe(5);
      expect(store.currentLtHashHex()).toBe(expectedLt);
      expect(store.currentMmrRootHex()).toBe(expectedMmr);
      expect(store.getTuple(1, "k-5")?.values[2]).toBe("v-5");
    });

    it("recovers from mid-header and mid-payload crash tails via truncateSync while rejecting corrupted complete frames", () => {
      store.commitWave({
        eventId: "c-1",
        actorDid: ALICE,
        timeSec: 100,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "k-1", 1, 10n, "one"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      store.commitWave({
        eventId: "c-2",
        actorDid: ALICE,
        timeSec: 101,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "k-2", 2, 20n, "two"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      const walPath = store.accessForTestingOnly.walPath;
      const validTwoFrameWal = Deno.readFileSync(walPath);
      const validTwoFrameSize = validTwoFrameWal.byteLength;
      const expectedLt2 = store.currentLtHashHex();
      const expectedMmr2 = store.currentMmrRootHex();

      // Commit a 3rd frame so we can slice authentic partial-header and partial-payload crash tails.
      store.commitWave({
        eventId: "c-3",
        actorDid: ALICE,
        timeSec: 102,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "k-3", 3, 30n, "three-uncommitted-tail"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      const fullThreeFrameWal = Deno.readFileSync(walPath);
      store.close();

      // 1. Mid-header crash tail (40 bytes of frame 3 appended after frame 2).
      Deno.writeFileSync(
        walPath,
        fullThreeFrameWal.subarray(0, validTwoFrameSize + 40),
      );
      store = new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir });
      expect(store.headSeq()).toBe(2);
      expect(store.getTuple(1, "k-3")).toBeUndefined();
      expect(store.currentLtHashHex()).toBe(expectedLt2);
      expect(store.currentMmrRootHex()).toBe(expectedMmr2);
      expect(Deno.statSync(walPath).size).toBe(validTwoFrameSize);
      store.close();

      // 2. Mid-payload crash tail (128-byte header + 12 bytes of frame 3 payload).
      Deno.writeFileSync(
        walPath,
        fullThreeFrameWal.subarray(0, validTwoFrameSize + 128 + 12),
      );
      store = new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir });
      expect(store.headSeq()).toBe(2);
      expect(store.getTuple(1, "k-3")).toBeUndefined();
      expect(Deno.statSync(walPath).size).toBe(validTwoFrameSize);

      // Appending a fresh wave after crash-tail truncation stays hash-chain aligned.
      store.commitWave({
        eventId: "c-3-fresh",
        actorDid: ALICE,
        timeSec: 105,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "k-3-fresh", 3, 33n, "recovered-append"),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      store.close();

      store = new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir });
      expect(store.headSeq()).toBe(3);
      expect(store.getTuple(1, "k-3-fresh")?.values[2]).toBe(
        "recovered-append",
      );
      const validFreshWal = Deno.readFileSync(walPath);
      store.close();

      // 3. Corrupted payload inside a complete frame still throws rather than truncating.
      const corruptedComplete = validFreshWal.slice();
      corruptedComplete[corruptedComplete.length - 4] ^= 0xff;
      Deno.writeFileSync(walPath, corruptedComplete);
      expect(
        () => new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir }),
      ).toThrow(/WAL payload hash mismatch/);
      expect(Deno.statSync(walPath).size).toBe(validFreshWal.byteLength);

      // 4. Mid-file corruption inside an earlier frame throws without truncating.
      const corruptedMidFile = validFreshWal.slice();
      corruptedMidFile[132] ^= 0xff;
      Deno.writeFileSync(walPath, corruptedMidFile);
      expect(
        () => new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir }),
      ).toThrow(/WAL/);
      expect(Deno.statSync(walPath).size).toBe(validFreshWal.byteLength);

      // Restore valid WAL for afterEach cleanup.
      Deno.writeFileSync(walPath, validFreshWal);
      store = new MmrSlottedTupleStore({ spaceDid: SPACE_DID, storeDir });
    });
  });

  describe("4-tier materialized storage", () => {
    it("updates a scalar column in SlottedPageArena without copying the 4 KB body", () => {
      const body4Kb = "x".repeat(4096);
      const initial = makeTuple(1, "big-doc", 1, 10n, body4Kb);
      expect(initial.encodedBytes.length).toBeGreaterThan(4096);

      store.commitWave({
        eventId: "t2-insert",
        actorDid: ALICE,
        timeSec: 500,
        partition: { kind: "space" },
        deltas: [{ relationId: 1, tuple: initial, weight: 1 }],
        stagedOutboxIntents: [],
      });
      const statsAfterInsert = store.accessForTestingOnly.arenaStats;
      expect(statsAfterInsert.pageCount).toBe(1);
      expect(statsAfterInsert.inPlaceUpdates).toBe(0);

      // Update only the scalar i64 counter while leaving the 4 KB body unchanged.
      const updated = makeTuple(1, "big-doc", 1, 99n, body4Kb);
      store.commitWave({
        eventId: "t2-scalar-update",
        actorDid: ALICE,
        timeSec: 501,
        partition: { kind: "space" },
        deltas: [{ relationId: 1, tuple: updated, weight: 1 }],
        stagedOutboxIntents: [],
      });

      const statsAfterUpdate = store.accessForTestingOnly.arenaStats;
      expect(statsAfterUpdate.inPlaceUpdates).toBe(1);
      expect(statsAfterUpdate.bytesSaved).toBeGreaterThanOrEqual(4000);
      expect(store.getTuple(1, "big-doc")?.values[1]).toBe(99n);
    });

    it("gates Tier-3 TimingNormalizedCas reads purely in RAM before touching disk VFS", () => {
      const payload20Kb = "z".repeat(20 * 1024);
      const largeTuple = makeTuple(1, "cas-doc", 1, 1n, payload20Kb);
      const secretHeader = createRowLabelHeader({ declaredConfId: 5 });
      const secretTuple: StoredTuple = {
        ...largeTuple,
        header: secretHeader,
        encodedBytes: encodeBinaryTuple({
          ...largeTuple,
          header: secretHeader,
        }),
      };
      expect(secretTuple.encodedBytes.length).toBeGreaterThan(16 * 1024);

      store.commitWave({
        eventId: "t3-insert",
        actorDid: ALICE,
        timeSec: 600,
        partition: { kind: "space" },
        deltas: [{ relationId: 1, tuple: secretTuple, weight: 1 }],
        stagedOutboxIntents: [],
      });

      const digest = [...store.cas.bindings.keys()][0];
      expect(digest).toBeDefined();

      // Re-staging identical blob syncs and discards duplicate cleanly.
      const dupDigest = store.cas.stageAndCommitBlob(
        secretTuple.encodedBytes,
        secretTuple.header.derivedConfId,
      );
      expect(dupDigest).toBe(digest);
      expect(store.cas.stats.duplicateDiscards).toBe(1);

      const diskReadsBefore = store.cas.stats.diskReads;
      // Low-confidentiality caller (0) cannot pass RAM check for confId 5.
      const denied = store.cas.readBlob(
        digest,
        0,
        (src, dst) => src <= dst,
      );
      expect(denied).toBeUndefined();
      expect(store.cas.stats.diskReads).toBe(diskReadsBefore);

      // Missing digest also exits purely in RAM without touching disk VFS.
      const missing = store.cas.readBlob(
        "blake3:ffffffffffffffff",
        5,
        (src, dst) => src <= dst,
      );
      expect(missing).toBeUndefined();
      expect(store.cas.stats.diskReads).toBe(diskReadsBefore);

      // Authorized caller (confId 5) reads from disk after passing RAM check.
      const allowed = store.cas.readBlob(
        digest,
        5,
        (src, dst) => src <= dst,
      );
      expect(allowed).toEqual(secretTuple.encodedBytes);
      expect(store.cas.stats.diskReads).toBe(diskReadsBefore + 1);
    });

    it("tracks Tier-4 CrdtTextSidecar anchors across concurrent edits and per-span integrity runs", () => {
      const sidecar: CrdtTextSidecar = store.getOrCreateCrdtSidecar(
        1,
        "doc-1",
        2,
        42,
      );
      expect(sidecar.columnConfId).toBe(42);

      // Alice writes trusted prefix "Hello World".
      sidecar.insertAt(0, "Hello World", ALICE, 10);
      const anchorWorld = sidecar.createRangeAnchor(6, 11);
      expect(sidecar.resolveRangeAnchor(anchorWorld)).toEqual({
        start: 6,
        end: 11,
      });

      // Bob inserts unscreened text in the middle; range anchor tracks "World".
      sidecar.insertAt(6, "Cruel ", BOB, 20);
      expect(sidecar.text).toBe("Hello Cruel World");
      expect(sidecar.resolveRangeAnchor(anchorWorld)).toEqual({
        start: 12,
        end: 17,
      });

      const runs = sidecar.integrityRuns();
      expect(runs).toEqual([
        { startOffset: 0, endOffset: 6, integId: 10, text: "Hello " },
        { startOffset: 6, endOffset: 12, integId: 20, text: "Cruel " },
        { startOffset: 12, endOffset: 17, integId: 10, text: "World" },
      ]);
      expect(sidecar.ops.length).toBe(2);
    });
  });

  describe("Enclave AEAD hash-chained page mode", () => {
    it("encrypts checkpoint pages on disk and throws EnclavePageAuthenticationError on tamper or rollback", () => {
      const enclaveKey = new Uint8Array(32).fill(0x5a);
      const enclaveDir = join(tempDir, "enclave-store");
      const enclaveStore = new MmrSlottedTupleStore({
        spaceDid: SPACE_DID,
        storeDir: enclaveDir,
        enclaveKey,
      });
      try {
        enclaveStore.registerSchema(makeSchema(1, "notes"));
        enclaveStore.commitWave({
          eventId: "enc-1",
          actorDid: ALICE,
          timeSec: 700,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "secret-k", 1, 1n, "classified-body"),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
        enclaveStore.flushCheckpoint();
        const gen1Bytes = Deno.readFileSync(
          enclaveStore.accessForTestingOnly.checkpointPath,
        );
        // Plaintext must not appear cleartext in enclave checkpoint bytes.
        const decodedText = new TextDecoder().decode(gen1Bytes);
        expect(decodedText.includes("classified-body")).toBe(false);

        // Commit generation 2 and park cold.
        enclaveStore.commitWave({
          eventId: "enc-2",
          actorDid: ALICE,
          timeSec: 701,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "secret-k", 2, 2n, "updated-body"),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
        enclaveStore.parkCold();

        // Rollback attack: replace checkpoint.bin with generation-1 bytes.
        const ckptPath = enclaveStore.accessForTestingOnly.checkpointPath;
        const gen2Bytes = Deno.readFileSync(ckptPath);
        Deno.writeFileSync(ckptPath, gen1Bytes);
        expect(() => enclaveStore.wakeFromCold()).toThrow(
          EnclavePageAuthenticationError,
        );

        // Tamper attack: restore generation 2 and flip 1 byte in ciphertext.
        const tampered = gen2Bytes.slice();
        tampered[tampered.length - 40] ^= 0xff;
        Deno.writeFileSync(ckptPath, tampered);
        expect(() => enclaveStore.wakeFromCold()).toThrow(
          EnclavePageAuthenticationError,
        );

        // Authentic generation 2 wakes cleanly.
        Deno.writeFileSync(ckptPath, gen2Bytes);
        enclaveStore.wakeFromCold();
        expect(enclaveStore.getTuple(1, "secret-k")?.values[2]).toBe(
          "updated-body",
        );
      } finally {
        enclaveStore.close();
      }
    });
  });
});
