import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import type {
  CapabilityRef,
  ColumnDescriptor,
  StoredTuple,
} from "../../src/types.ts";
import {
  CANONICAL_NAN_BITS,
  decodeBinaryTuple,
  EMPTY_INTEG,
  encodeBinaryTuple,
  ProjectionLayoutCache,
  readBinaryTupleSlot,
  WasmCoreEngine,
} from "../../src/vm/mod.ts";

function buildAllKindColumns(): readonly ColumnDescriptor[] {
  return [
    {
      slotId: 0,
      fieldUid: 100,
      name: "emptyCol",
      kind: "null",
      nullable: true,
    },
    { slotId: 1, fieldUid: 101, name: "active", kind: "bool", nullable: false },
    { slotId: 2, fieldUid: 102, name: "count", kind: "i64", nullable: false },
    { slotId: 3, fieldUid: 103, name: "score", kind: "f64", nullable: false },
    {
      slotId: 4,
      fieldUid: 104,
      name: "amount",
      kind: "decimal128",
      nullable: false,
    },
    {
      slotId: 5,
      fieldUid: 105,
      name: "asciiTitle",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 6,
      fieldUid: 106,
      name: "emojiNote",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 7,
      fieldUid: 107,
      name: "rawBlob",
      kind: "bytes",
      nullable: false,
    },
    {
      slotId: 8,
      fieldUid: 108,
      name: "ownerCap",
      kind: "cap",
      nullable: false,
    },
    {
      slotId: 9,
      fieldUid: 109,
      name: "docText",
      kind: "crdtText",
      nullable: false,
    },
  ];
}

function buildAllKindTuple(): Omit<StoredTuple, "encodedBytes"> {
  const cap: CapabilityRef = {
    kind: "cap",
    right: "write",
    handleId: "item-99",
    targetSpaceDid: "did:cf:space-alpha",
    grantId: "grant-7",
    linkConfId: 2,
    linkIntegId: 3,
  };
  return {
    relationId: 12,
    descriptorId: 5,
    primaryKey: "row-all-kinds",
    createdSeq: 100,
    opIdx: 2,
    updatedSeq: 0x0001_0000_0042,
    header: {
      declaredConfId: 1,
      declaredIntegId: 4,
      derivedConfId: 2,
      derivedIntegId: 3,
      shapeConfId: 0,
      linkCarriedConfId: 2,
    },
    slots: [
      { slotId: 0, confId: 0, integId: 0, lastSlotWriteSeq: 100 },
      { slotId: 1, confId: 0, integId: 1, lastSlotWriteSeq: 100 },
      { slotId: 2, confId: 1, integId: 2, lastSlotWriteSeq: 101 },
      {
        slotId: 3,
        confId: 1,
        integId: 2,
        lastSlotWriteSeq: 0x0003_0000_0005,
        expiryEpochSec: 1_800_000_000,
      },
      { slotId: 4, confId: 1, integId: 2, lastSlotWriteSeq: 102 },
      { slotId: 5, confId: 0, integId: 1, lastSlotWriteSeq: 103 },
      { slotId: 6, confId: 2, integId: 1, lastSlotWriteSeq: 104 },
      { slotId: 7, confId: 1, integId: 2, lastSlotWriteSeq: 105 },
      { slotId: 8, confId: 2, integId: 3, lastSlotWriteSeq: 106 },
      { slotId: 9, confId: 0, integId: 1, lastSlotWriteSeq: 107 },
    ],
    values: [
      null,
      true,
      -9_007_199_254_740_995n,
      Number.NaN,
      { kind: "decimal128", mantissa: -123456789012345678901234n, scale: 4 },
      "plain-ascii-key",
      "hello 🚀🔥",
      new Uint8Array([0xde, 0xad, 0xbe, 0xef]),
      cap,
      "collaborative-crdt-text",
    ],
    issuerDid: "did:cf:bob",
    writerPlanHash: "blake3:0123456789abcdef",
  };
}

describe("tuple-codec", () => {
  describe("encodeBinaryTuple() and decodeBinaryTuple()", () => {
    it("round-trips every ColumnKind, u48 write sequence, expiry, and canonical NaN bits", () => {
      const cols = buildAllKindColumns();
      const input = buildAllKindTuple();
      const encoded = encodeBinaryTuple(input, cols);

      expect(new TextDecoder().decode(encoded.slice(0, 4))).toBe("CFT1");

      const decoded = decodeBinaryTuple(encoded);
      expect(decoded.relationId).toBe(12);
      expect(decoded.descriptorId).toBe(5);
      expect(decoded.primaryKey).toBe("row-all-kinds");
      expect(decoded.createdSeq).toBe(100);
      expect(decoded.updatedSeq).toBe(0x0001_0000_0042);
      expect(decoded.issuerDid).toBe("did:cf:bob");
      expect(decoded.writerPlanHash).toBe("blake3:0123456789abcdef");
      expect(decoded.slots).toEqual(input.slots);
      expect(decoded.values[0]).toBeNull();
      expect(decoded.values[1]).toBe(true);
      expect(decoded.values[2]).toBe(-9_007_199_254_740_995n);
      expect(Number.isNaN(decoded.values[3])).toBe(true);
      expect(decoded.values[4]).toEqual({
        kind: "decimal128",
        mantissa: -123456789012345678901234n,
        scale: 4,
      });
      expect(decoded.values[5]).toBe("plain-ascii-key");
      expect(decoded.values[6]).toBe("hello 🚀🔥");
      expect(decoded.values[7]).toEqual(
        new Uint8Array([0xde, 0xad, 0xbe, 0xef]),
      );
      expect(decoded.values[8]).toEqual(input.values[8]);
      expect(decoded.values[9]).toBe("collaborative-crdt-text");

      // Verify raw IEEE-754 NaN payload bits inside the arena are canonicalized.
      const dirView = new DataView(
        encoded.buffer,
        encoded.byteOffset + 64 + 3 * 16,
        16,
      );
      const arenaOff = dirView.getUint32(12, true) & 0x00ff_ffff;
      const f64View = new DataView(
        encoded.buffer,
        encoded.byteOffset + arenaOff + 2 + 8,
        8,
      );
      expect(f64View.getBigUint64(0, true)).toBe(CANONICAL_NAN_BITS);
    });
  });

  describe("readBinaryTupleSlot()", () => {
    it("reads individual slots in O(1) parity between TypeScript and WASM", async () => {
      const cols = buildAllKindColumns();
      const input = buildAllKindTuple();
      const encoded = encodeBinaryTuple(input, cols);
      const engine = await WasmCoreEngine.create();

      const tsAscii = readBinaryTupleSlot(encoded, 5);
      const wasmAscii = engine.readTupleSlot(encoded, 5);
      expect(tsAscii.isAscii).toBe(true);
      expect(wasmAscii.isAscii).toBe(true);
      expect(wasmAscii).toEqual(tsAscii);

      const tsEmoji = readBinaryTupleSlot(encoded, 6);
      const wasmEmoji = engine.readTupleSlot(encoded, 6);
      expect(tsEmoji.isAscii).toBe(false);
      expect(wasmEmoji.isAscii).toBe(false);
      expect(wasmEmoji).toEqual(tsEmoji);

      const tsCap = readBinaryTupleSlot(encoded, 8);
      const wasmCap = engine.readTupleSlot(encoded, 8);
      expect(wasmCap).toEqual(tsCap);
    });

    it("reads the last slot directly even when earlier variable-length payloads are corrupt", () => {
      // Corrupting bytes inside slot 0's variable-length UTF-8 payload proves
      // reading slot 1 performs O(1) directory arithmetic without scanning slot 0.
      const cols: readonly ColumnDescriptor[] = [
        { slotId: 0, fieldUid: 1, name: "long", kind: "utf8", nullable: false },
        { slotId: 1, fieldUid: 2, name: "tail", kind: "i64", nullable: false },
      ];
      const encoded = encodeBinaryTuple(
        {
          relationId: 1,
          descriptorId: 1,
          primaryKey: "pk",
          createdSeq: 1,
          opIdx: 0,
          updatedSeq: 1,
          header: {
            declaredConfId: 0,
            declaredIntegId: 0,
            derivedConfId: 0,
            derivedIntegId: 0,
            shapeConfId: 0,
            linkCarriedConfId: 0,
          },
          slots: [
            { slotId: 0, confId: 0, integId: 0, lastSlotWriteSeq: 1 },
            { slotId: 1, confId: 2, integId: 4, lastSlotWriteSeq: 9 },
          ],
          values: ["a".repeat(512), 777n],
        },
        cols,
      );

      // Overwrite slot 0's UTF-8 arena payload with invalid UTF-8 bytes (0xFF).
      const slot0DirOff = 64;
      const view = new DataView(
        encoded.buffer,
        encoded.byteOffset,
        encoded.length,
      );
      const slot0Arena = view.getUint32(slot0DirOff + 12, true) & 0x00ff_ffff;
      encoded[slot0Arena + 4] = 0xff;
      encoded[slot0Arena + 5] = 0xff;

      const tail = readBinaryTupleSlot(encoded, 1);
      expect(tail.value).toBe(777n);
      expect(tail.meta.confId).toBe(2);
      expect(tail.meta.integId).toBe(4);
    });
  });

  describe("ProjectionLayoutCache", () => {
    it("projects reordered, renamed, dropped, and added columns via FieldUid with EMPTY_INTEG defaults", () => {
      const writerCols: readonly ColumnDescriptor[] = [
        {
          slotId: 0,
          fieldUid: 10,
          name: "oldTitle",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 1,
          fieldUid: 20,
          name: "droppedCol",
          kind: "i64",
          nullable: false,
        },
        {
          slotId: 2,
          fieldUid: 30,
          name: "priority",
          kind: "i64",
          nullable: false,
        },
      ];
      const encoded = encodeBinaryTuple(
        {
          relationId: 3,
          descriptorId: 101,
          primaryKey: "task-1",
          createdSeq: 5,
          opIdx: 0,
          updatedSeq: 5,
          header: {
            declaredConfId: 0,
            declaredIntegId: 0,
            derivedConfId: 1,
            derivedIntegId: 2,
            shapeConfId: 0,
            linkCarriedConfId: 0,
          },
          slots: [
            { slotId: 0, confId: 1, integId: 7, lastSlotWriteSeq: 5 },
            { slotId: 1, confId: 0, integId: 7, lastSlotWriteSeq: 5 },
            { slotId: 2, confId: 0, integId: 9, lastSlotWriteSeq: 5 },
          ],
          values: ["Ship runtime", 999n, 1n],
        },
        writerCols,
      );

      const readerProjection = {
        projectionId: 202,
        columns: [
          {
            slotId: 0,
            fieldUid: 30,
            name: "priority",
            kind: "i64",
            nullable: false,
          },
          {
            slotId: 1,
            fieldUid: 40,
            name: "addedStatus",
            kind: "utf8",
            nullable: false,
            declaredConfId: 3,
            defaultValue: "open",
          },
          {
            slotId: 2,
            fieldUid: 10,
            name: "renamedTitle",
            kind: "utf8",
            nullable: false,
          },
        ] satisfies readonly ColumnDescriptor[],
      };

      const cache = new ProjectionLayoutCache();
      const mapFirst = cache.getOrBuildSlotMap(
        { descriptorId: 101, columns: writerCols },
        readerProjection,
      );
      const mapSecond = cache.getOrBuildSlotMap(
        { descriptorId: 101, columns: writerCols },
        readerProjection,
      );
      expect(mapSecond).toBe(mapFirst);
      expect(Array.from(mapFirst)).toEqual([2, -1, 0]);

      const projected = cache.projectTuple(
        encoded,
        { descriptorId: 101, columns: writerCols },
        readerProjection,
      );
      expect(projected.primaryKey).toBe("task-1");
      expect(projected.values).toEqual([1n, "open", "Ship runtime"]);
      expect(projected.slots[0].integId).toBe(9);
      expect(projected.slots[1]).toEqual({
        slotId: 1,
        confId: 3,
        integId: EMPTY_INTEG,
        lastSlotWriteSeq: 0,
      });
      expect(projected.slots[2].confId).toBe(1);
      expect(projected.slots[2].integId).toBe(7);
    });
  });
});
