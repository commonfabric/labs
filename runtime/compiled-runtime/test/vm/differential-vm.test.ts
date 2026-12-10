/**
 * Differential verification suite executing identical `TypedSsaFunction` programs
 * through both the safe-Rust WASM core engine and the TypeScript canonical
 * reference interpreter and asserting bit-exact equivalence.
 */

import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import type { CapabilityRef, StoredTuple } from "../../src/types.ts";
import {
  CANONICAL_NAN_BITS,
  EMPTY_INTEG,
  encodeBinaryTuple,
  executeSsaFunctionReference,
  type VmExecutionInput,
  type VmExecutionOutput,
  type VmLatticeConfig,
  WasmCoreEngine,
} from "../../src/vm/mod.ts";

const TEST_THREE_CLASS_LATTICE: VmLatticeConfig = {
  confJoins: [
    [1, 2, 2],
    [1, 3, 3],
    [2, 3, 3],
  ],
  confFlows: [
    [1, 2, true],
    [1, 3, true],
    [2, 3, true],
    [2, 1, false],
    [3, 1, false],
    [3, 2, false],
  ],
};

function assertOutputsBitExact(
  wasmOut: VmExecutionOutput,
  refOut: VmExecutionOutput,
): void {
  expect(wasmOut.ok).toBe(refOut.ok);
  expect(wasmOut.fuelUsed).toBe(refOut.fuelUsed);
  expect(wasmOut.deletedKeys).toEqual(refOut.deletedKeys);
  expect(wasmOut.stagedOutbox).toEqual(refOut.stagedOutbox);

  if (!wasmOut.ok || !refOut.ok) {
    expect(wasmOut.fault?.code).toBe(refOut.fault?.code);
    expect(wasmOut.returnValue).toBeUndefined();
    expect(refOut.returnValue).toBeUndefined();
    expect(wasmOut.writtenTuples).toEqual([]);
    expect(refOut.writtenTuples).toEqual([]);
    return;
  }

  expect(wasmOut.returnValue?.confId).toBe(refOut.returnValue?.confId);
  expect(wasmOut.returnValue?.integId).toBe(refOut.returnValue?.integId);
  const wVal = wasmOut.returnValue?.value;
  const rVal = refOut.returnValue?.value;
  if (typeof wVal === "number" && Number.isNaN(wVal)) {
    expect(typeof rVal === "number" && Number.isNaN(rVal)).toBe(true);
  } else {
    expect(wVal).toEqual(rVal);
  }

  expect(wasmOut.writtenTuples.length).toBe(refOut.writtenTuples.length);
  for (let i = 0; i < wasmOut.writtenTuples.length; i++) {
    expect(wasmOut.writtenTuples[i].encodedBytes).toEqual(
      refOut.writtenTuples[i].encodedBytes,
    );
  }
}

async function runDifferential(
  input: VmExecutionInput,
): Promise<
  { readonly wasmOut: VmExecutionOutput; readonly refOut: VmExecutionOutput }
> {
  const engine = await WasmCoreEngine.create();
  const wasmOut = engine.executeFunction(input);
  const refOut = executeSsaFunctionReference(input);
  assertOutputsBitExact(wasmOut, refOut);
  return { wasmOut, refOut };
}

describe("differential-vm", () => {
  describe("64-bit integer and canonical f64 arithmetic", () => {
    it("matches on 64-bit wraparound arithmetic, comparisons, and division-by-zero fault", async () => {
      const { wasmOut } = await runDifferential({
        eventId: "ev-i64",
        func: {
          name: "i64_math",
          role: "kernel",
          paramTypes: ["i64", "i64"],
          returnType: "i64",
          registerCount: 8,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "i64" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
            { op: "add_i64", dst: 2, lhs: 0, rhs: 1 },
            { op: "mul_i64", dst: 3, lhs: 2, rhs: 1 },
            { op: "sub_i64", dst: 4, lhs: 3, rhs: 0 },
            { op: "lt_i64", dst: 5, lhs: 4, rhs: 0 },
            { op: "const_i64", dst: 6, value: 10n },
            {
              op: "select",
              dst: 7,
              condReg: 5,
              whenTrueReg: 4,
              whenFalseReg: 6,
            },
            { op: "ret", src: 7 },
          ],
        },
        args: [
          { confId: 1, integId: 4, value: 9_223_372_036_854_775_800n },
          { confId: 2, integId: 4, value: 100n },
        ],
        lattice: TEST_THREE_CLASS_LATTICE,
      });
      expect(wasmOut.ok).toBe(true);
      expect(wasmOut.returnValue?.confId).toBe(2);
      expect(wasmOut.returnValue?.integId).toBe(4);

      const { wasmOut: divZero } = await runDifferential({
        eventId: "ev-div0",
        func: {
          name: "i64_div0",
          role: "kernel",
          paramTypes: [],
          returnType: "i64",
          registerCount: 3,
          maxFuel: 50,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "const_i64", dst: 0, value: 42n },
            { op: "const_i64", dst: 1, value: 0n },
            { op: "div_i64", dst: 2, lhs: 0, rhs: 1 },
            { op: "ret", src: 2 },
          ],
        },
        args: [],
      });
      expect(divZero.ok).toBe(false);
      expect(divZero.fault?.code).toBe("DivisionByZero");
    });

    it("canonicalizes 0.0 / 0.0 NaNs identically and stores canonical NaN bits in tuples", async () => {
      const { wasmOut } = await runDifferential({
        eventId: "ev-f64-nan",
        commitSeq: 7,
        func: {
          name: "f64_nan_writer",
          role: "handler",
          paramTypes: [],
          returnType: "f64",
          registerCount: 5,
          maxFuel: 50,
          declaredReadRelations: [],
          declaredWriteRelations: [1],
          instructions: [
            { op: "const_f64", dst: 0, value: 0.0 },
            { op: "div_f64", dst: 1, lhs: 0, rhs: 0 },
            { op: "const_utf8", dst: 2, value: "nan-row" },
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 2,
              slotValues: [{ slotId: 0, reg: 1 }],
              targetMaxConfId: 0,
            },
            { op: "ret", src: 1 },
          ],
        },
        args: [],
      });
      expect(wasmOut.ok).toBe(true);
      expect(Number.isNaN(wasmOut.returnValue?.value)).toBe(true);
      expect(wasmOut.writtenTuples.length).toBe(1);

      const bytes = wasmOut.writtenTuples[0].encodedBytes;
      const dirView = new DataView(bytes.buffer, bytes.byteOffset + 64, 16);
      const arenaOff = dirView.getUint32(12, true) & 0x00ff_ffff;
      const valView = new DataView(
        bytes.buffer,
        bytes.byteOffset + arenaOff,
        8,
      );
      expect(valView.getBigUint64(0, true)).toBe(CANONICAL_NAN_BITS);
    });
  });

  describe("UTF-16 string intrinsics and linear Thompson NFA regex_extract", () => {
    it("computes identical str_len_utf16 and str_slice_utf16 across ASCII and astral emoji", async () => {
      const { wasmOut } = await runDifferential({
        eventId: "ev-utf16",
        func: {
          name: "utf16_ops",
          role: "kernel",
          paramTypes: ["utf8"],
          returnType: "utf8",
          registerCount: 8,
          maxFuel: 50,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "str_len_utf16", dst: 1, src: 0 },
            { op: "const_i64", dst: 2, value: 3n },
            { op: "const_i64", dst: 3, value: 5n },
            { op: "str_slice_utf16", dst: 4, src: 0, start: 2, end: 3 },
            { op: "const_utf8", dst: 5, value: ":ok" },
            { op: "str_concat", dst: 6, lhs: 4, rhs: 5 },
            { op: "ret", src: 6 },
          ],
        },
        args: [{ confId: 1, integId: 2, value: "hi 🚀✨" }],
      });
      expect(wasmOut.ok).toBe(true);
      expect(wasmOut.returnValue?.value).toBe("🚀:ok");

      // Also verify mid-surrogate boundary replacement parity (`\uFFFD`).
      const { wasmOut: splitSurrogate } = await runDifferential({
        eventId: "ev-utf16-split",
        func: {
          name: "utf16_split",
          role: "kernel",
          paramTypes: [],
          returnType: "utf8",
          registerCount: 4,
          maxFuel: 20,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "const_utf8", dst: 0, value: "🚀" },
            { op: "const_i64", dst: 1, value: 0n },
            { op: "const_i64", dst: 2, value: 1n },
            { op: "str_slice_utf16", dst: 3, src: 0, start: 1, end: 2 },
            { op: "ret", src: 3 },
          ],
        },
        args: [],
      });
      expect(splitSurrogate.ok).toBe(true);
      expect(splitSurrogate.returnValue?.value).toBe("\uFFFD");
    });

    it("extracts @top/42 mentions and completes pathological (a|aa)+b in linear time", async () => {
      const { wasmOut: mention } = await runDifferential({
        eventId: "ev-regex-mention",
        func: {
          name: "extract_mention",
          role: "kernel",
          paramTypes: ["utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 20,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "regex_extract", dst: 1, src: 0, pattern: "@top/[0-9]+" },
            { op: "ret", src: 1 },
          ],
        },
        args: [{ confId: 1, integId: 3, value: "assigned to @top/42 today" }],
      });
      expect(mention.ok).toBe(true);
      expect(mention.returnValue?.value).toBe("@top/42");
      expect(mention.returnValue?.confId).toBe(1);

      const pathologicalInput = `${"a".repeat(2500)}c`;
      const { wasmOut: linear } = await runDifferential({
        eventId: "ev-regex-linear",
        func: {
          name: "linear_nfa",
          role: "kernel",
          paramTypes: ["utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 20,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "regex_extract", dst: 1, src: 0, pattern: "(a|aa)+b" },
            { op: "ret", src: 1 },
          ],
        },
        args: [{ confId: 0, integId: 0, value: pathologicalInput }],
      });
      expect(linear.ok).toBe(true);
      expect(linear.returnValue?.value).toBe("");
    });
  });

  describe("capabilities, CFC pc_push noninterference, and custom lattice", () => {
    it("taints cap_eq selection with linkConfId and narrows capability rights monotonically", async () => {
      const writeCap: CapabilityRef = {
        kind: "cap",
        right: "write",
        handleId: "doc-1",
        targetSpaceDid: "did:cf:s1",
        linkConfId: 3,
        linkIntegId: 5,
      };
      const compareCap: CapabilityRef = {
        kind: "cap",
        right: "compare",
        handleId: "doc-1",
        targetSpaceDid: "did:cf:s1",
        linkConfId: 1,
        linkIntegId: 5,
      };
      const { wasmOut } = await runDifferential({
        eventId: "ev-cap-eq",
        func: {
          name: "cap_narrow_and_eq",
          role: "kernel",
          paramTypes: ["cap_write", "cap_compare"],
          returnType: "i64",
          registerCount: 7,
          maxFuel: 30,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "cap_write" },
            {
              op: "load_arg",
              dst: 1,
              argIndex: 1,
              expectedType: "cap_compare",
            },
            { op: "cap_narrow", dst: 2, src: 0, targetRight: "compare" },
            { op: "cap_eq", dst: 3, lhs: 2, rhs: 1 },
            { op: "const_i64", dst: 4, value: 100n },
            { op: "const_i64", dst: 5, value: 200n },
            {
              op: "select",
              dst: 6,
              condReg: 3,
              whenTrueReg: 4,
              whenFalseReg: 5,
            },
            { op: "ret", src: 6 },
          ],
        },
        args: [
          { confId: 0, integId: 5, value: writeCap },
          { confId: 0, integId: 5, value: compareCap },
        ],
        lattice: TEST_THREE_CLASS_LATTICE,
      });
      expect(wasmOut.ok).toBe(true);
      expect(wasmOut.returnValue?.value).toBe(100n);
      expect(wasmOut.returnValue?.confId).toBe(3);
      expect(wasmOut.returnValue?.integId).toBe(0);
    });

    it("refuses low-conf write_tuple and stage_outbox inside secret pc_push with ConfidentialControlFlowLeak", async () => {
      const { wasmOut: writeLeak } = await runDifferential({
        eventId: "ev-leak-write",
        func: {
          name: "secret_write_leak",
          role: "handler",
          paramTypes: ["bool"],
          returnType: "i64",
          registerCount: 4,
          maxFuel: 50,
          declaredReadRelations: [],
          declaredWriteRelations: [1],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "bool" },
            { op: "const_utf8", dst: 1, value: "pk-public" },
            { op: "const_i64", dst: 2, value: 1n },
            { op: "pc_push", condReg: 0 },
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 1,
              slotValues: [{ slotId: 0, reg: 2 }],
              targetMaxConfId: 0,
            },
            { op: "pc_pop" },
            { op: "ret", src: 2 },
          ],
        },
        args: [{ confId: 2, integId: 1, value: true }],
      });
      expect(writeLeak.ok).toBe(false);
      expect(writeLeak.fault?.code).toBe("ConfidentialControlFlowLeak");

      const { wasmOut: outboxLeak } = await runDifferential({
        eventId: "ev-leak-outbox",
        func: {
          name: "secret_outbox_leak",
          role: "handler",
          paramTypes: ["bool"],
          returnType: "i64",
          registerCount: 5,
          maxFuel: 50,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "bool" },
            { op: "const_utf8", dst: 1, value: "https://sink.example/hook" },
            { op: "const_utf8", dst: 2, value: '{"ok":true}' },
            { op: "const_utf8", dst: 3, value: "idemp-1" },
            { op: "const_i64", dst: 4, value: 1n },
            { op: "pc_push", condReg: 0 },
            {
              op: "stage_outbox",
              sinkName: "https",
              destinationReg: 1,
              payloadReg: 2,
              idempotencyKeyReg: 3,
              targetMaxConfId: 1,
            },
            { op: "pc_pop" },
            { op: "ret", src: 4 },
          ],
        },
        args: [{ confId: 2, integId: 1, value: false }],
        lattice: {
          confFlows: [[2, 1, false]],
        },
      });
      expect(outboxLeak.ok).toBe(false);
      expect(outboxLeak.fault?.code).toBe("ConfidentialControlFlowLeak");
    });
  });

  describe("TxOverlay, transactional counter tuples, fuel exhaustion, and seeded_rand_u64", () => {
    it("reads its own overlay writes and counter increments in-turn and discards overlay cleanly on abort", async () => {
      const seedTupleBase: Omit<StoredTuple, "encodedBytes"> = {
        relationId: 1,
        descriptorId: 1,
        primaryKey: "acc-1",
        createdSeq: 1,
        opIdx: 0,
        updatedSeq: 1,
        header: {
          declaredConfId: 0,
          declaredIntegId: 1,
          derivedConfId: 0,
          derivedIntegId: 1,
          shapeConfId: 0,
          linkCarriedConfId: 0,
        },
        slots: [{ slotId: 0, confId: 0, integId: 1, lastSlotWriteSeq: 1 }],
        values: [10n],
      };
      const baseTuple: StoredTuple = {
        ...seedTupleBase,
        encodedBytes: encodeBinaryTuple(seedTupleBase),
      };
      const counterTupleBase: Omit<StoredTuple, "encodedBytes"> = {
        relationId: 2,
        descriptorId: 1,
        primaryKey: "orderSeq",
        createdSeq: 1,
        opIdx: 1,
        updatedSeq: 1,
        header: {
          declaredConfId: 0,
          declaredIntegId: 1,
          derivedConfId: 0,
          derivedIntegId: 1,
          shapeConfId: 0,
          linkCarriedConfId: 0,
        },
        slots: [{ slotId: 0, confId: 0, integId: 1, lastSlotWriteSeq: 1 }],
        values: [41n],
      };
      const counterTuple: StoredTuple = {
        ...counterTupleBase,
        encodedBytes: encodeBinaryTuple(counterTupleBase),
      };

      const { wasmOut: ryow } = await runDifferential({
        eventId: "ev-ryow",
        commitSeq: 10,
        baseTuples: [baseTuple, counterTuple],
        func: {
          name: "ryow_and_outbox",
          role: "handler",
          paramTypes: [],
          returnType: "i64",
          registerCount: 14,
          maxFuel: 100,
          declaredReadRelations: [1, 2],
          declaredWriteRelations: [1, 2],
          instructions: [
            { op: "const_utf8", dst: 0, value: "acc-1" },
            { op: "read_tuple", dst: 1, relationId: 1, keyReg: 0 },
            {
              op: "tuple_get",
              dst: 2,
              tupleReg: 1,
              slotId: 0,
              expectedType: "i64",
            },
            { op: "const_utf8", dst: 10, value: "orderSeq" },
            { op: "read_tuple", dst: 11, relationId: 2, keyReg: 10 },
            {
              op: "tuple_get",
              dst: 12,
              tupleReg: 11,
              slotId: 0,
              expectedType: "i64",
            },
            { op: "const_i64", dst: 13, value: 1n },
            { op: "add_i64", dst: 3, lhs: 12, rhs: 13 },
            {
              op: "write_tuple",
              relationId: 2,
              keyReg: 10,
              slotValues: [{ slotId: 0, reg: 3 }],
              targetMaxConfId: 0,
            },
            { op: "add_i64", dst: 4, lhs: 2, rhs: 3 },
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 0,
              slotValues: [{ slotId: 0, reg: 4 }],
              targetMaxConfId: 0,
            },
            { op: "read_tuple", dst: 5, relationId: 1, keyReg: 0 },
            {
              op: "tuple_get",
              dst: 6,
              tupleReg: 5,
              slotId: 0,
              expectedType: "i64",
            },
            { op: "const_utf8", dst: 7, value: "did:cf:target" },
            { op: "const_utf8", dst: 8, value: "committed-payload" },
            { op: "const_utf8", dst: 9, value: "key-10" },
            {
              op: "stage_outbox",
              sinkName: "cross-space",
              destinationReg: 7,
              payloadReg: 8,
              idempotencyKeyReg: 9,
              targetMaxConfId: 0,
            },
            { op: "ret", src: 6 },
          ],
        },
        args: [],
      });
      expect(ryow.ok).toBe(true);
      expect(ryow.returnValue?.value).toBe(52n);
      expect(ryow.writtenTuples.length).toBe(2);
      expect(ryow.writtenTuples[1].values[0]).toBe(42n);
      expect(ryow.stagedOutbox.length).toBe(1);

      // Verify abort after an overlay write discards both tuple and counter writes.
      const { wasmOut: aborted } = await runDifferential({
        eventId: "ev-abort",
        commitSeq: 11,
        baseTuples: [baseTuple, counterTuple],
        func: {
          name: "write_then_fault",
          role: "handler",
          paramTypes: ["bool"],
          returnType: "i64",
          registerCount: 7,
          maxFuel: 100,
          declaredReadRelations: [2],
          declaredWriteRelations: [1, 2],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "bool" },
            { op: "const_utf8", dst: 1, value: "acc-1" },
            { op: "const_utf8", dst: 3, value: "orderSeq" },
            { op: "read_tuple", dst: 4, relationId: 2, keyReg: 3 },
            {
              op: "tuple_get",
              dst: 5,
              tupleReg: 4,
              slotId: 0,
              expectedType: "i64",
            },
            { op: "const_i64", dst: 6, value: 1n },
            { op: "add_i64", dst: 2, lhs: 5, rhs: 6 },
            {
              op: "write_tuple",
              relationId: 2,
              keyReg: 3,
              slotValues: [{ slotId: 0, reg: 2 }],
              targetMaxConfId: 0,
            },
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 1,
              slotValues: [{ slotId: 0, reg: 2 }],
              targetMaxConfId: 0,
            },
            { op: "pc_push", condReg: 0 },
            {
              op: "delete_tuple",
              relationId: 1,
              keyReg: 1,
              targetMaxConfId: 0,
            },
            { op: "pc_pop" },
            { op: "ret", src: 2 },
          ],
        },
        args: [{ confId: 2, integId: EMPTY_INTEG, value: true }],
      });
      expect(aborted.ok).toBe(false);
      expect(aborted.fault?.code).toBe("ConfidentialControlFlowLeak");
      expect(aborted.writtenTuples).toEqual([]);
      expect(aborted.deletedKeys).toEqual([]);
    });

    it("quarantines fuel-exhausted loops identically and preserves seeded_rand_u64 retry idempotence", async () => {
      const { wasmOut: fuelFault } = await runDifferential({
        eventId: "ev-fuel",
        commitSeq: 12,
        func: {
          name: "loop_fuel",
          role: "handler",
          paramTypes: [],
          returnType: "i64",
          registerCount: 6,
          maxFuel: 12,
          declaredReadRelations: [],
          declaredWriteRelations: [1],
          instructions: [
            { op: "const_i64", dst: 0, value: 0n },
            { op: "const_i64", dst: 1, value: 1n },
            { op: "const_i64", dst: 2, value: 100n },
            { op: "const_utf8", dst: 4, value: "fuel-pk" },
            { op: "lt_i64", dst: 3, lhs: 0, rhs: 2 },
            { op: "pc_push", condReg: 3 },
            { op: "branch_if_not", condReg: 3, targetPc: 13 },
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 4,
              slotValues: [{ slotId: 0, reg: 0 }],
              targetMaxConfId: 0,
            },
            { op: "add_i64", dst: 0, lhs: 0, rhs: 1 },
            { op: "pc_pop" },
            { op: "const_bool", dst: 5, value: false },
            { op: "branch_if_not", condReg: 5, targetPc: 4 },
            { op: "pc_push", condReg: 5 },
            { op: "pc_pop" },
            { op: "ret", src: 0 },
          ],
        },
        args: [],
      });
      expect(fuelFault.ok).toBe(false);
      expect(fuelFault.fault?.code).toBe("FuelExhausted");
      expect(fuelFault.fuelUsed).toBe(12);
      expect(fuelFault.writtenTuples).toEqual([]);

      const randFn: VmExecutionInput["func"] = {
        name: "rand_retry",
        role: "kernel",
        paramTypes: [],
        returnType: "i64",
        registerCount: 3,
        maxFuel: 20,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "seeded_rand_u64", dst: 0, domainTag: "token-gen" },
          { op: "seeded_rand_u64", dst: 1, domainTag: "token-gen" },
          { op: "add_i64", dst: 2, lhs: 0, rhs: 1 },
          { op: "ret", src: 2 },
        ],
      };

      const { wasmOut: firstRun } = await runDifferential({
        eventId: "event-retry-42",
        func: randFn,
        args: [],
      });
      const { wasmOut: retryRun } = await runDifferential({
        eventId: "event-retry-42",
        func: randFn,
        args: [],
      });
      const { wasmOut: differentEvent } = await runDifferential({
        eventId: "event-retry-43",
        func: randFn,
        args: [],
      });

      expect(firstRun.ok).toBe(true);
      expect(retryRun.returnValue?.value).toBe(firstRun.returnValue?.value);
      expect(differentEvent.returnValue?.value).not.toBe(
        firstRun.returnValue?.value,
      );
    });
  });

  describe("extended string, conversion, split, regex_extract_all, and emoji opcodes", () => {
    it("matches on str_trim, str_to_lower, i64_to_utf8, utf8_to_i64, str_split_count, and str_split_at", async () => {
      const { wasmOut } = await runDifferential({
        eventId: "ev-str-conv",
        func: {
          name: "str_conv_kernel",
          role: "kernel",
          paramTypes: ["utf8", "i64"],
          returnType: "utf8",
          registerCount: 16,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
            { op: "str_trim", dst: 2, src: 0 },
            { op: "str_to_lower", dst: 3, src: 2 },
            { op: "str_split_count", dst: 4, src: 3, sep: "::" },
            { op: "const_i64", dst: 5, value: 1n },
            { op: "str_split_at", dst: 6, src: 3, sep: "::", indexReg: 5 },
            { op: "utf8_to_i64", dst: 7, src: 6 },
            { op: "add_i64", dst: 8, lhs: 7, rhs: 1 },
            { op: "add_i64", dst: 9, lhs: 8, rhs: 4 },
            { op: "i64_to_utf8", dst: 10, src: 9 },
            { op: "const_i64", dst: 11, value: 0n },
            { op: "str_split_at", dst: 12, src: 3, sep: "::", indexReg: 11 },
            { op: "const_utf8", dst: 13, value: "=" },
            { op: "str_concat", dst: 14, lhs: 12, rhs: 13 },
            { op: "str_concat", dst: 15, lhs: 14, rhs: 10 },
            { op: "ret", src: 15 },
          ],
        },
        args: [
          {
            confId: 2,
            integId: 5,
            value: "\uFEFF\u3000  CAFÉ_ÉCLAIR:: -100 ::END \t\n",
          },
          { confId: 1, integId: 5, value: 25n },
        ],
        lattice: TEST_THREE_CLASS_LATTICE,
      });
      expect(wasmOut.ok).toBe(true);
      expect(wasmOut.returnValue?.value).toBe("café_éclair=-72");
      expect(wasmOut.returnValue?.confId).toBe(2);
      // Concatenating with `const_utf8` (`EMPTY_INTEG = 0`) meets integrity to `0`.
      expect(wasmOut.returnValue?.integId).toBe(0);

      // Verify non-zero integrity propagates intact when all operands carry `integId = 5`.
      const { wasmOut: preservedInteg } = await runDifferential({
        eventId: "ev-str-integ",
        func: {
          name: "str_integ_preserve",
          role: "kernel",
          paramTypes: ["utf8", "i64"],
          returnType: "utf8",
          registerCount: 7,
          maxFuel: 40,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
            { op: "str_trim", dst: 2, src: 0 },
            { op: "str_to_lower", dst: 3, src: 2 },
            { op: "str_split_at", dst: 4, src: 3, sep: ":", indexReg: 1 },
            { op: "utf8_to_i64", dst: 5, src: 4 },
            { op: "i64_to_utf8", dst: 6, src: 5 },
            { op: "ret", src: 6 },
          ],
        },
        args: [
          { confId: 2, integId: 5, value: "  ITEM:420  " },
          { confId: 1, integId: 5, value: 1n },
        ],
        lattice: TEST_THREE_CLASS_LATTICE,
      });
      expect(preservedInteg.ok).toBe(true);
      expect(preservedInteg.returnValue?.value).toBe("420");
      expect(preservedInteg.returnValue?.confId).toBe(2);
      expect(preservedInteg.returnValue?.integId).toBe(5);

      // Verify boundary and invalid `utf8_to_i64` / `str_split_*` cases never fault.
      const parseAndSplitEdgeFn: VmExecutionInput["func"] = {
        name: "parse_and_split_edges",
        role: "kernel",
        paramTypes: ["utf8", "i64"],
        returnType: "utf8",
        registerCount: 8,
        maxFuel: 60,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
          { op: "utf8_to_i64", dst: 2, src: 0 },
          { op: "i64_to_utf8", dst: 3, src: 2 },
          { op: "str_split_count", dst: 4, src: 0, sep: "," },
          { op: "i64_to_utf8", dst: 5, src: 4 },
          { op: "str_split_at", dst: 6, src: 0, sep: ",", indexReg: 1 },
          { op: "str_concat", dst: 7, lhs: 3, rhs: 5 },
          { op: "str_concat", dst: 7, lhs: 7, rhs: 6 },
          { op: "ret", src: 7 },
        ],
      };

      const edgeInputs: readonly {
        readonly text: string;
        readonly idx: bigint;
        readonly expected: string;
      }[] = [
        { text: "", idx: 0n, expected: "00" },
        { text: "   ", idx: -1n, expected: "01" },
        {
          text: "-9223372036854775808",
          idx: 0n,
          expected: "-92233720368547758081-9223372036854775808",
        },
        {
          text: "9223372036854775807",
          idx: 5_000_000_000n,
          expected: "92233720368547758071",
        },
        {
          text: "9223372036854775808",
          idx: 0n,
          expected: "019223372036854775808",
        },
        {
          text: "-9223372036854775809",
          idx: 0n,
          expected: "01-9223372036854775809",
        },
        { text: "0x10", idx: 0n, expected: "010x10" },
        { text: "12abc,second", idx: 1n, expected: "02second" },
      ];
      for (const tc of edgeInputs) {
        const { wasmOut: edgeOut } = await runDifferential({
          eventId: "ev-edges",
          func: parseAndSplitEdgeFn,
          args: [
            { confId: 0, integId: 0, value: tc.text },
            { confId: 0, integId: 0, value: tc.idx },
          ],
        });
        expect(edgeOut.ok).toBe(true);
        expect(edgeOut.returnValue?.value).toBe(tc.expected);
      }
    });

    it("extracts deduplicated multi-matches with regex_extract_all and matches single emoji clusters via str_grapheme_count + regex_match", async () => {
      const { wasmOut: mentions } = await runDifferential({
        eventId: "ev-regex-all",
        func: {
          name: "extract_all_mentions",
          role: "kernel",
          paramTypes: ["utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 30,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            {
              op: "regex_extract_all",
              dst: 1,
              src: 0,
              pattern: "@top/[0-9]+",
            },
            { op: "ret", src: 1 },
          ],
        },
        args: [
          {
            confId: 3,
            integId: 7,
            value: "🚀 see @top/42, @top/7, @top/42, and @top/109!",
          },
        ],
      });
      expect(mentions.ok).toBe(true);
      expect(mentions.returnValue?.value).toBe("@top/42\n@top/7\n@top/109");
      expect(mentions.returnValue?.confId).toBe(3);
      expect(mentions.returnValue?.integId).toBe(7);

      // Zero-length-capable pattern advances cleanly without looping.
      const { wasmOut: zeroLen } = await runDifferential({
        eventId: "ev-regex-zero-len",
        func: {
          name: "zero_len_pattern",
          role: "kernel",
          paramTypes: ["utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 30,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "regex_extract_all", dst: 1, src: 0, pattern: "a*" },
            { op: "ret", src: 1 },
          ],
        },
        args: [{ confId: 0, integId: 0, value: "baaba" }],
      });
      expect(zeroLen.ok).toBe(true);
      expect(zeroLen.returnValue?.value).toBe("aa\na");

      // General single-pictographic check composed from `str_grapheme_count` + `regex_match`.
      const generalEmojiFn: VmExecutionInput["func"] = {
        name: "general_single_pictographic",
        role: "kernel",
        paramTypes: ["utf8"],
        returnType: "bool",
        registerCount: 6,
        maxFuel: 30,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "str_grapheme_count", dst: 1, src: 0 },
          { op: "const_i64", dst: 2, value: 1n },
          { op: "eq", dst: 3, lhs: 1, rhs: 2 },
          {
            op: "regex_match",
            dst: 4,
            src: 0,
            pattern: "^\\p{Extended_Pictographic}",
          },
          { op: "and_bool", dst: 5, lhs: 3, rhs: 4 },
          { op: "ret", src: 5 },
        ],
      };

      for (
        const valid of [
          "👍",
          "❤️",
          "😂",
          "🎉",
          "👍🏽",
          "👨‍👩‍👧",
          "🏳️‍🌈",
          "🏴󠁧󠁢󠁥󠁮󠁧󠁿",
        ]
      ) {
        const { wasmOut: res } = await runDifferential({
          eventId: "ev-emoji-ok",
          func: generalEmojiFn,
          args: [{ confId: 1, integId: 2, value: valid }],
        });
        expect(res.returnValue?.value).toBe(true);
        expect(res.returnValue?.confId).toBe(1);
        expect(res.returnValue?.integId).toBe(0);
      }

      for (
        const invalid of [
          "",
          "a",
          "1",
          "12",
          "👍❤️",
          "hello",
          " ",
          " 👍",
          "👍\u200D",
        ]
      ) {
        const { wasmOut: res } = await runDifferential({
          eventId: "ev-emoji-bad",
          func: generalEmojiFn,
          args: [{ confId: 0, integId: 0, value: invalid }],
        });
        expect(res.returnValue?.value).toBe(false);
      }
    });
  });

  describe("arg_is_null, assert_true, mint_cap, cap accessors, make_tuple, and tuple_slot_is_null", () => {
    it("branches on arg_is_null, faults with dynamic assert_true error codes, mints capabilities, and constructs pure tuples", async () => {
      const optionalArgAndAssertFn: VmExecutionInput["func"] = {
        name: "optional_arg_assert",
        role: "handler",
        paramTypes: ["utf8", "bool"],
        returnType: "utf8",
        registerCount: 6,
        maxFuel: 60,
        declaredReadRelations: [],
        declaredWriteRelations: [1],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 1, expectedType: "bool" },
          { op: "const_utf8", dst: 1, value: "row-before-assert" },
          {
            op: "write_tuple",
            relationId: 1,
            keyReg: 1,
            slotValues: [{ slotId: 0, reg: 1 }],
            targetMaxConfId: 3,
          },
          {
            op: "assert_true",
            condReg: 0,
            errorCode: "CUSTOM_DENIED",
            message: "caller precondition failed",
          },
          { op: "arg_is_null", dst: 2, argIndex: 0 },
          { op: "not_bool", dst: 3, src: 2 },
          { op: "const_utf8", dst: 4, value: "default-title" },
          { op: "pc_push", condReg: 3 },
          { op: "branch_if_not", condReg: 3, targetPc: 10 },
          { op: "load_arg", dst: 4, argIndex: 0, expectedType: "utf8" },
          { op: "pc_pop" },
          { op: "ret", src: 4 },
        ],
      };

      const { wasmOut: withNullArg } = await runDifferential({
        eventId: "ev-opt-null",
        func: optionalArgAndAssertFn,
        args: [
          { confId: 1, integId: 3, value: null },
          { confId: 0, integId: 3, value: true },
        ],
      });
      expect(withNullArg.ok).toBe(true);
      expect(withNullArg.returnValue?.value).toBe("default-title");
      expect(withNullArg.writtenTuples.length).toBe(1);

      const { wasmOut: withProvidedArg } = await runDifferential({
        eventId: "ev-opt-str",
        func: optionalArgAndAssertFn,
        args: [
          { confId: 2, integId: 4, value: "explicit-title" },
          { confId: 0, integId: 4, value: true },
        ],
      });
      expect(withProvidedArg.ok).toBe(true);
      expect(withProvidedArg.returnValue?.value).toBe("explicit-title");
      expect(withProvidedArg.returnValue?.confId).toBe(2);

      const { wasmOut: failedAssert, refOut: failedAssertRef } =
        await runDifferential({
          eventId: "ev-assert-fail",
          func: optionalArgAndAssertFn,
          args: [
            { confId: 0, integId: 0, value: null },
            { confId: 0, integId: 0, value: false },
          ],
        });
      expect(failedAssert.ok).toBe(false);
      expect(failedAssert.fault).toEqual({
        code: "CUSTOM_DENIED",
        message: "caller precondition failed",
      });
      expect(failedAssertRef.fault).toEqual(failedAssert.fault);
      expect(failedAssert.writtenTuples).toEqual([]);

      // Mint capabilities and construct pure tuple with unwritten gap slot.
      const mintAndMakeTupleFn: VmExecutionInput["func"] = {
        name: "mint_and_make_tuple",
        role: "handler",
        paramTypes: ["utf8"],
        returnType: "tuple",
        registerCount: 10,
        maxFuel: 80,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          {
            op: "mint_cap",
            dst: 1,
            targetSpaceReg: 0,
            domainTag: "msg",
            right: "write",
          },
          {
            op: "mint_cap",
            dst: 2,
            targetSpaceReg: 0,
            domainTag: "msg",
            right: "read",
          },
          { op: "cap_handle_id", dst: 3, src: 1 },
          { op: "cap_target_space", dst: 4, src: 1 },
          { op: "cap_handle_id", dst: 5, src: 2 },
          {
            op: "make_tuple",
            dst: 6,
            relationId: 9,
            keyReg: 3,
            slotValues: [
              { slotId: 0, reg: 3 },
              { slotId: 2, reg: 4 },
              { slotId: 3, reg: 5 },
            ],
          },
          { op: "tuple_slot_is_null", dst: 7, tupleReg: 6, slotId: 1 },
          { op: "tuple_slot_is_null", dst: 8, tupleReg: 6, slotId: 0 },
          {
            op: "assert_true",
            condReg: 7,
            errorCode: "GAP_NOT_NULL",
            message: "expected unwritten gap slot 1 to be null",
          },
          { op: "not_bool", dst: 9, src: 8 },
          {
            op: "assert_true",
            condReg: 9,
            errorCode: "SLOT0_NULL",
            message: "expected written slot 0 to be non-null",
          },
          { op: "ret", src: 6 },
        ],
      };

      const { wasmOut: minted } = await runDifferential({
        eventId: "ev-mint-42",
        commitSeq: 19,
        func: mintAndMakeTupleFn,
        args: [{ confId: 2, integId: 6, value: "did:cf:room-space" }],
      });
      expect(minted.ok).toBe(true);
      expect(minted.writtenTuples).toEqual([]);
      const tup = minted.returnValue?.value as StoredTuple;
      expect(tup.relationId).toBe(9);
      expect(tup.primaryKey).toMatch(/^of:fid1:[0-9a-f]{32}$/);
      expect(tup.values[0]).toBe(tup.primaryKey);
      expect(tup.values[1]).toBeNull();
      expect(tup.values[2]).toBe("did:cf:room-space");
      expect(tup.values[3]).toMatch(/^of:fid1:[0-9a-f]{32}$/);
      expect(tup.values[3]).not.toBe(tup.values[0]);
      expect(minted.returnValue?.confId).toBe(2);
    });
  });

  describe("on-demand tupleResolver multi-hop reads and tuple_exists", () => {
    it("resolves multi-hop read_tuple and tuple_exists on demand with zero table scan", async () => {
      const makeHopTuple = (
        relationId: number,
        primaryKey: string,
        nextKey: string,
        hopValue: bigint,
        shapeConfId = 1,
      ): StoredTuple => {
        const logical: Omit<StoredTuple, "encodedBytes"> = {
          relationId,
          descriptorId: 1,
          primaryKey,
          createdSeq: 1,
          opIdx: 0,
          updatedSeq: 1,
          header: {
            declaredConfId: shapeConfId,
            declaredIntegId: 4,
            derivedConfId: shapeConfId,
            derivedIntegId: 4,
            shapeConfId,
            linkCarriedConfId: 0,
          },
          slots: [
            { slotId: 0, confId: shapeConfId, integId: 4, lastSlotWriteSeq: 1 },
            { slotId: 1, confId: shapeConfId, integId: 4, lastSlotWriteSeq: 1 },
          ],
          values: [nextKey, hopValue],
        };
        return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
      };

      const backingStore = new Map<string, StoredTuple>();
      for (let i = 0; i < 5_000; i++) {
        const pk = `noise-${i}`;
        backingStore.set(`1:${pk}`, makeHopTuple(1, pk, "end", BigInt(i), 0));
      }
      backingStore.set("1:hop-a", makeHopTuple(1, "hop-a", "hop-b", 10n, 1));
      backingStore.set("2:hop-b", makeHopTuple(2, "hop-b", "hop-c", 20n, 2));
      backingStore.set("3:hop-c", makeHopTuple(3, "hop-c", "done", 12n, 1));

      const multiHopFn: VmExecutionInput["func"] = {
        name: "three_hop_lookup",
        role: "handler",
        paramTypes: ["utf8"],
        returnType: "i64",
        registerCount: 14,
        maxFuel: 120,
        declaredReadRelations: [1, 2, 3],
        declaredWriteRelations: [3],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "const_utf8", dst: 1, value: "absent-key" },
          { op: "tuple_exists", dst: 2, relationId: 1, keyReg: 1 },
          { op: "not_bool", dst: 3, src: 2 },
          {
            op: "assert_true",
            condReg: 3,
            errorCode: "UNEXPECTED_ROW",
            message: "expected absent-key to resolve false",
          },
          { op: "tuple_exists", dst: 4, relationId: 1, keyReg: 0 },
          {
            op: "assert_true",
            condReg: 4,
            errorCode: "MISSING_START",
            message: "expected hop-a to exist",
          },
          { op: "read_tuple", dst: 5, relationId: 1, keyReg: 0 },
          {
            op: "tuple_get",
            dst: 6,
            tupleReg: 5,
            slotId: 0,
            expectedType: "utf8",
          },
          {
            op: "tuple_get",
            dst: 7,
            tupleReg: 5,
            slotId: 1,
            expectedType: "i64",
          },
          { op: "read_tuple", dst: 8, relationId: 2, keyReg: 6 },
          {
            op: "tuple_get",
            dst: 9,
            tupleReg: 8,
            slotId: 0,
            expectedType: "utf8",
          },
          {
            op: "tuple_get",
            dst: 10,
            tupleReg: 8,
            slotId: 1,
            expectedType: "i64",
          },
          { op: "read_tuple", dst: 11, relationId: 3, keyReg: 9 },
          {
            op: "tuple_get",
            dst: 12,
            tupleReg: 11,
            slotId: 1,
            expectedType: "i64",
          },
          { op: "add_i64", dst: 13, lhs: 7, rhs: 10 },
          { op: "add_i64", dst: 13, lhs: 13, rhs: 12 },
          {
            op: "write_tuple",
            relationId: 3,
            keyReg: 9,
            slotValues: [
              { slotId: 0, reg: 9 },
              { slotId: 1, reg: 13 },
            ],
            targetMaxConfId: 3,
          },
          { op: "ret", src: 13 },
        ],
      };

      const engine = await WasmCoreEngine.create();
      const wasmLookups: string[] = [];
      const wasmOut = engine.executeFunction({
        eventId: "ev-multihop",
        commitSeq: 5,
        func: multiHopFn,
        args: [{ confId: 0, integId: 4, value: "hop-a" }],
        lattice: TEST_THREE_CLASS_LATTICE,
        tupleResolver: (relId, pk) => {
          wasmLookups.push(`${relId}:${pk}`);
          return backingStore.get(`${relId}:${pk}`);
        },
      });

      const refLookups: string[] = [];
      const refOut = executeSsaFunctionReference({
        eventId: "ev-multihop",
        commitSeq: 5,
        func: multiHopFn,
        args: [{ confId: 0, integId: 4, value: "hop-a" }],
        lattice: TEST_THREE_CLASS_LATTICE,
        tupleResolver: (relId, pk) => {
          refLookups.push(`${relId}:${pk}`);
          return backingStore.get(`${relId}:${pk}`);
        },
      });

      assertOutputsBitExact(wasmOut, refOut);
      expect(wasmOut.ok).toBe(true);
      expect(wasmOut.returnValue?.value).toBe(42n);
      expect(wasmOut.returnValue?.confId).toBe(2);
      expect(wasmOut.returnValue?.integId).toBe(4);
      expect(wasmLookups).toEqual([
        "1:absent-key",
        "1:hop-a",
        "2:hop-b",
        "3:hop-c",
      ]);
      expect(refLookups).toEqual(wasmLookups);

      // Missing `read_tuple` with `tupleResolver` faults with `TupleNotFound` after 1 lookup.
      let missCalls = 0;
      const { wasmOut: missFault } = await runDifferential({
        eventId: "ev-read-miss",
        func: {
          name: "read_missing_on_demand",
          role: "kernel",
          paramTypes: [],
          returnType: "tuple",
          registerCount: 2,
          maxFuel: 20,
          declaredReadRelations: [1],
          declaredWriteRelations: [],
          instructions: [
            { op: "const_utf8", dst: 0, value: "does-not-exist" },
            { op: "read_tuple", dst: 1, relationId: 1, keyReg: 0 },
            { op: "ret", src: 1 },
          ],
        },
        args: [],
        tupleResolver: () => {
          missCalls += 1;
          return undefined;
        },
      });
      expect(missFault.ok).toBe(false);
      expect(missFault.fault?.code).toBe("TupleNotFound");
      expect(missCalls).toBe(2); // 1 call in WASM + 1 call in ReferenceInterpreter.
    });
  });

  describe("generalized numeric, Unicode, relation_keys, clearance, author, and secret-branch opcodes", () => {
    it("matches on rem_i64, lt_f64, le_f64, i64_to_f64, and f64_to_i64 saturation and faults", async () => {
      const remFn: VmExecutionInput["func"] = {
        name: "rem_i64_kernel",
        role: "kernel",
        paramTypes: ["i64", "i64"],
        returnType: "i64",
        registerCount: 3,
        maxFuel: 20,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "i64" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
          { op: "rem_i64", dst: 2, lhs: 0, rhs: 1 },
          { op: "ret", src: 2 },
        ],
      };

      const remCases: readonly [bigint, bigint, bigint][] = [
        [17n, 5n, 2n],
        [-17n, 5n, -2n],
        [17n, -5n, 2n],
        [-17n, -5n, -2n],
        [-9_223_372_036_854_775_808n, -1n, 0n],
      ];
      for (const [lhs, rhs, expected] of remCases) {
        const { wasmOut } = await runDifferential({
          eventId: "ev-rem-i64",
          func: remFn,
          args: [
            { confId: 1, integId: 3, value: lhs },
            { confId: 2, integId: 3, value: rhs },
          ],
          lattice: TEST_THREE_CLASS_LATTICE,
        });
        expect(wasmOut.ok).toBe(true);
        expect(wasmOut.returnValue).toEqual({
          confId: 2,
          integId: 3,
          value: expected,
        });
      }

      const { wasmOut: remZero, refOut: remZeroRef } = await runDifferential({
        eventId: "ev-rem-zero",
        func: remFn,
        args: [
          { confId: 0, integId: 0, value: 99n },
          { confId: 0, integId: 0, value: 0n },
        ],
      });
      expect(remZero.ok).toBe(false);
      expect(remZero.fault).toEqual({
        code: "DivisionByZero",
        message: "rem_i64 by zero",
      });
      expect(remZeroRef.fault).toEqual(remZero.fault);

      const f64CmpAndCastFn: VmExecutionInput["func"] = {
        name: "f64_cmp_and_cast",
        role: "kernel",
        paramTypes: ["f64", "f64", "i64"],
        returnType: "utf8",
        registerCount: 12,
        maxFuel: 60,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "f64" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "f64" },
          { op: "load_arg", dst: 2, argIndex: 2, expectedType: "i64" },
          { op: "lt_f64", dst: 3, lhs: 0, rhs: 1 },
          { op: "le_f64", dst: 4, lhs: 0, rhs: 1 },
          { op: "i64_to_f64", dst: 5, src: 2 },
          { op: "f64_to_i64", dst: 6, src: 0 },
          { op: "f64_to_i64", dst: 7, src: 5 },
          { op: "const_utf8", dst: 8, value: "T" },
          { op: "const_utf8", dst: 9, value: "F" },
          {
            op: "select",
            dst: 10,
            condReg: 3,
            whenTrueReg: 8,
            whenFalseReg: 9,
          },
          {
            op: "select",
            dst: 11,
            condReg: 4,
            whenTrueReg: 8,
            whenFalseReg: 9,
          },
          { op: "str_concat", dst: 10, lhs: 10, rhs: 11 },
          { op: "i64_to_utf8", dst: 11, src: 6 },
          { op: "str_concat", dst: 10, lhs: 10, rhs: 11 },
          { op: "const_utf8", dst: 11, value: ":" },
          { op: "str_concat", dst: 10, lhs: 10, rhs: 11 },
          { op: "i64_to_utf8", dst: 11, src: 7 },
          { op: "str_concat", dst: 10, lhs: 10, rhs: 11 },
          { op: "ret", src: 10 },
        ],
      };

      const castCases: readonly {
        readonly a: number;
        readonly b: number;
        readonly n: bigint;
        readonly expected: string;
      }[] = [
        { a: -3.9, b: 2.5, n: -42n, expected: "TT-3:-42" },
        { a: -0.0, b: 0.0, n: 0n, expected: "FT0:0" },
        { a: Number.NaN, b: 1.0, n: 123456789n, expected: "FF0:123456789" },
        {
          a: Number.POSITIVE_INFINITY,
          b: Number.POSITIVE_INFINITY,
          n: 9_223_372_036_854_775_807n,
          expected: "FT9223372036854775807:9223372036854775807",
        },
        {
          a: Number.NEGATIVE_INFINITY,
          b: 0.0,
          n: -9_223_372_036_854_775_808n,
          expected: "TT-9223372036854775808:-9223372036854775808",
        },
        {
          a: 9_223_372_036_854_775_808,
          b: 0.0,
          n: 7n,
          expected: "FF9223372036854775807:7",
        },
      ];
      for (const tc of castCases) {
        const { wasmOut } = await runDifferential({
          eventId: "ev-f64-cast",
          func: f64CmpAndCastFn,
          args: [
            { confId: 0, integId: 0, value: tc.a },
            { confId: 0, integId: 0, value: tc.b },
            { confId: 0, integId: 0, value: tc.n },
          ],
        });
        expect(wasmOut.ok).toBe(true);
        expect(wasmOut.returnValue?.value).toBe(tc.expected);
      }
    });

    it("matches on str_grapheme_count, str_grapheme_at, str_codepoint_slice, str_index_of, str_replace_all, and regex_match", async () => {
      const graphemeFn: VmExecutionInput["func"] = {
        name: "grapheme_ops",
        role: "kernel",
        paramTypes: ["utf8", "i64"],
        returnType: "utf8",
        registerCount: 6,
        maxFuel: 40,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
          { op: "str_grapheme_count", dst: 2, src: 0 },
          { op: "i64_to_utf8", dst: 3, src: 2 },
          { op: "str_grapheme_at", dst: 4, src: 0, indexReg: 1 },
          { op: "str_concat", dst: 5, lhs: 3, rhs: 4 },
          { op: "ret", src: 5 },
        ],
      };

      const multiCluster = "A\r\n🇺🇸🇬🇧👨‍👩‍👧👍🏽1️⃣e\u0301";
      const expectedClusters = [
        "A",
        "\r\n",
        "🇺🇸",
        "🇬🇧",
        "👨‍👩‍👧",
        "👍🏽",
        "1️⃣",
        "e\u0301",
      ];
      for (let idx = -1; idx <= expectedClusters.length; idx++) {
        const { wasmOut } = await runDifferential({
          eventId: "ev-grapheme",
          func: graphemeFn,
          args: [
            { confId: 1, integId: 4, value: multiCluster },
            { confId: 2, integId: 4, value: BigInt(idx) },
          ],
          lattice: TEST_THREE_CLASS_LATTICE,
        });
        const expectedAt = idx >= 0 && idx < expectedClusters.length
          ? expectedClusters[idx]
          : "";
        expect(wasmOut.returnValue).toEqual({
          confId: 2,
          integId: 4,
          value: `8${expectedAt}`,
        });
      }

      const scalarStringFn: VmExecutionInput["func"] = {
        name: "scalar_string_ops",
        role: "kernel",
        paramTypes: ["utf8", "i64", "i64", "utf8", "utf8", "utf8"],
        returnType: "utf8",
        registerCount: 12,
        maxFuel: 60,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
          { op: "load_arg", dst: 2, argIndex: 2, expectedType: "i64" },
          { op: "load_arg", dst: 3, argIndex: 3, expectedType: "utf8" },
          { op: "load_arg", dst: 4, argIndex: 4, expectedType: "utf8" },
          { op: "load_arg", dst: 5, argIndex: 5, expectedType: "utf8" },
          {
            op: "str_codepoint_slice",
            dst: 6,
            src: 0,
            startReg: 1,
            endReg: 2,
          },
          { op: "str_index_of", dst: 7, src: 0, needleReg: 3 },
          { op: "i64_to_utf8", dst: 8, src: 7 },
          {
            op: "str_replace_all",
            dst: 9,
            src: 6,
            fromReg: 4,
            toReg: 5,
          },
          {
            op: "regex_match",
            dst: 10,
            src: 0,
            pattern: "^[A-Za-z ]+[\\p{Extended_Pictographic}✨]+ world$",
          },
          { op: "str_concat", dst: 11, lhs: 8, rhs: 9 },
          { op: "ret", src: 11 },
        ],
      };

      const { wasmOut: scalarOut } = await runDifferential({
        eventId: "ev-scalar-str",
        func: scalarStringFn,
        args: [
          { confId: 1, integId: 5, value: "hi 🚀✨ world" },
          { confId: 0, integId: 5, value: 3n },
          { confId: 0, integId: 5, value: 11n },
          { confId: 2, integId: 5, value: "world" },
          { confId: 0, integId: 5, value: "world" },
          { confId: 0, integId: 5, value: "$&$$" },
        ],
        lattice: TEST_THREE_CLASS_LATTICE,
      });
      expect(scalarOut.ok).toBe(true);
      expect(scalarOut.returnValue).toEqual({
        confId: 2,
        integId: 5,
        value: "6🚀✨ $&$$",
      });

      // Empty `from` in `str_replace_all` returns `src` unchanged; empty needle in `str_index_of` returns `0n`; missing returns `-1n`.
      const { wasmOut: emptyFromOut } = await runDifferential({
        eventId: "ev-scalar-empty",
        func: scalarStringFn,
        args: [
          { confId: 0, integId: 0, value: "aaaa" },
          { confId: 0, integId: 0, value: 4n },
          { confId: 0, integId: 0, value: 2n },
          { confId: 0, integId: 0, value: "zzz" },
          { confId: 0, integId: 0, value: "" },
          { confId: 0, integId: 0, value: "X" },
        ],
      });
      expect(emptyFromOut.returnValue?.value).toBe("-1");

      const { wasmOut: nonOverlapping } = await runDifferential({
        eventId: "ev-replace-nonoverlap",
        func: scalarStringFn,
        args: [
          { confId: 0, integId: 0, value: "aaaa" },
          { confId: 0, integId: 0, value: -5n },
          { confId: 0, integId: 0, value: 99n },
          { confId: 0, integId: 0, value: "" },
          { confId: 0, integId: 0, value: "aa" },
          { confId: 0, integId: 0, value: "b" },
        ],
      });
      expect(nonOverlapping.returnValue?.value).toBe("0bb");
    });

    it("merges TxOverlay writes and deletes in relation_keys, joins CFC labels, and meters per-key fuel", async () => {
      const scanHandlerFn: VmExecutionInput["func"] = {
        name: "scan_relation_keys",
        role: "handler",
        paramTypes: ["utf8"],
        returnType: "utf8",
        registerCount: 6,
        maxFuel: 20,
        declaredReadRelations: [4],
        declaredWriteRelations: [4],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "const_utf8", dst: 1, value: "msg:002" },
          {
            op: "delete_tuple",
            relationId: 4,
            keyReg: 1,
            targetMaxConfId: 3,
          },
          { op: "const_utf8", dst: 2, value: "msg:0015" },
          { op: "const_i64", dst: 3, value: 7n },
          {
            op: "write_tuple",
            relationId: 4,
            keyReg: 2,
            slotValues: [{ slotId: 0, reg: 3 }],
            targetMaxConfId: 3,
          },
          { op: "const_utf8", dst: 4, value: "other:999" },
          {
            op: "write_tuple",
            relationId: 4,
            keyReg: 4,
            slotValues: [{ slotId: 0, reg: 3 }],
            targetMaxConfId: 3,
          },
          {
            op: "relation_keys",
            dst: 5,
            relationId: 4,
            prefixReg: 0,
            limit: 3,
          },
          { op: "ret", src: 5 },
        ],
      };

      const wasmScans: string[] = [];
      const refScans: string[] = [];
      const engine = await WasmCoreEngine.create();
      const baseScanResponse = {
        keys: ["msg:003", "msg:001", "msg:002", "msg:001", "msg:004"],
        confId: 1,
        integId: 5,
      };
      const wasmOut = engine.executeFunction({
        eventId: "ev-rel-keys",
        func: scanHandlerFn,
        args: [{ confId: 2, integId: 5, value: "msg:" }],
        lattice: TEST_THREE_CLASS_LATTICE,
        relationKeysResolver: (relId, prefix, limit) => {
          wasmScans.push(`${relId}:${prefix}:${limit}`);
          return baseScanResponse;
        },
      });
      const refOut = executeSsaFunctionReference({
        eventId: "ev-rel-keys",
        func: scanHandlerFn,
        args: [{ confId: 2, integId: 5, value: "msg:" }],
        lattice: TEST_THREE_CLASS_LATTICE,
        relationKeysResolver: (relId, prefix, limit) => {
          refScans.push(`${relId}:${prefix}:${limit}`);
          return baseScanResponse;
        },
      });
      expect(wasmOut.ok).toBe(true);
      expect(refOut.ok).toBe(true);
      expect(wasmScans).toEqual(["4:msg::3"]);
      expect(refScans).toEqual(wasmScans);
      expect(wasmOut.returnValue).toEqual(refOut.returnValue);
      expect(wasmOut.deletedKeys).toEqual(refOut.deletedKeys);
      expect(wasmOut.writtenTuples.map((t) => t.encodedBytes)).toEqual(
        refOut.writtenTuples.map((t) => t.encodedBytes),
      );
      expect(wasmOut.returnValue?.value).toBe("msg:001\nmsg:0015\nmsg:003");
      expect(wasmOut.returnValue?.confId).toBe(2);
      // 10 instructions + 5 examined base keys + 3 examined overlay entries = 18 fuel.
      expect(wasmOut.fuelUsed).toBe(18);

      // Omitting `relationKeysResolver` defaults to `{ keys: [] }` and still meters examined overlay entries.
      const defaultEmpty = engine.executeFunction({
        eventId: "ev-rel-keys-default",
        func: scanHandlerFn,
        args: [{ confId: 0, integId: 0, value: "msg:" }],
        lattice: TEST_THREE_CLASS_LATTICE,
      });
      const defaultEmptyRef = executeSsaFunctionReference({
        eventId: "ev-rel-keys-default",
        func: scanHandlerFn,
        args: [{ confId: 0, integId: 0, value: "msg:" }],
        lattice: TEST_THREE_CLASS_LATTICE,
      });
      expect(defaultEmpty.ok).toBe(true);
      expect(defaultEmptyRef.ok).toBe(true);
      expect(defaultEmpty.returnValue).toEqual(defaultEmptyRef.returnValue);
      expect(defaultEmpty.returnValue?.value).toBe("msg:0015");
      expect(defaultEmpty.fuelUsed).toBe(13);

      // Exceeding `maxFuel` during per-entry fuel charge aborts and rolls back overlay mutations.
      const tightFuelFn: VmExecutionInput["func"] = {
        ...scanHandlerFn,
        maxFuel: 11,
      };
      const { wasmOut: fuelExhausted } = await runDifferential({
        eventId: "ev-rel-keys-fuel",
        func: tightFuelFn,
        args: [{ confId: 0, integId: 0, value: "msg:" }],
        lattice: TEST_THREE_CLASS_LATTICE,
        relationKeysResolver: () => ({
          keys: ["msg:a", "msg:b", "msg:c"],
        }),
      });
      expect(fuelExhausted.ok).toBe(false);
      expect(fuelExhausted.fault?.code).toBe("FuelExhausted");
      expect(fuelExhausted.fuelUsed).toBe(11);
      expect(fuelExhausted.writtenTuples).toEqual([]);
      expect(fuelExhausted.deletedKeys).toEqual([]);
    });

    it("resolves tuple_author_did across overlay, base, and tupleResolver and checks caller_has_clearance", async () => {
      const makeAuthoredTuple = (
        primaryKey: string,
        issuerDid: string | undefined,
        shapeConfId: number,
        derivedIntegId: number,
      ): StoredTuple => {
        const logical: Omit<StoredTuple, "encodedBytes"> = {
          relationId: 6,
          descriptorId: 1,
          primaryKey,
          createdSeq: 1,
          opIdx: 0,
          updatedSeq: 1,
          header: {
            declaredConfId: shapeConfId,
            declaredIntegId: derivedIntegId,
            derivedConfId: shapeConfId,
            derivedIntegId,
            shapeConfId,
            linkCarriedConfId: 0,
          },
          slots: [
            {
              slotId: 0,
              confId: shapeConfId,
              integId: derivedIntegId,
              lastSlotWriteSeq: 1,
            },
          ],
          values: ["payload"],
          ...(issuerDid !== undefined ? { issuerDid } : {}),
        };
        return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
      };

      const authorAndClearanceFn: VmExecutionInput["func"] = {
        name: "author_and_clearance",
        role: "handler",
        paramTypes: [],
        returnType: "utf8",
        registerCount: 16,
        maxFuel: 80,
        declaredReadRelations: [6],
        declaredWriteRelations: [6],
        instructions: [
          { op: "const_utf8", dst: 0, value: "base-alice" },
          { op: "tuple_author_did", dst: 1, relationId: 6, keyReg: 0 },
          { op: "const_utf8", dst: 2, value: "written-turn" },
          {
            op: "write_tuple",
            relationId: 6,
            keyReg: 2,
            slotValues: [{ slotId: 0, reg: 2 }],
            targetMaxConfId: 2,
          },
          { op: "tuple_author_did", dst: 3, relationId: 6, keyReg: 2 },
          {
            op: "delete_tuple",
            relationId: 6,
            keyReg: 0,
            targetMaxConfId: 2,
          },
          { op: "tuple_author_did", dst: 4, relationId: 6, keyReg: 0 },
          { op: "const_utf8", dst: 5, value: "ondemand-bob" },
          { op: "tuple_author_did", dst: 6, relationId: 6, keyReg: 5 },
          { op: "const_utf8", dst: 7, value: "missing-row" },
          { op: "tuple_author_did", dst: 8, relationId: 6, keyReg: 7 },
          { op: "caller_has_clearance", dst: 9, confId: 0 },
          { op: "caller_has_clearance", dst: 10, confId: 2 },
          { op: "caller_has_clearance", dst: 11, confId: 9 },
          { op: "const_utf8", dst: 12, value: "|" },
          { op: "str_concat", dst: 13, lhs: 1, rhs: 12 },
          { op: "str_concat", dst: 13, lhs: 13, rhs: 3 },
          { op: "str_concat", dst: 13, lhs: 13, rhs: 12 },
          { op: "str_concat", dst: 13, lhs: 13, rhs: 4 },
          { op: "str_concat", dst: 13, lhs: 13, rhs: 12 },
          { op: "str_concat", dst: 13, lhs: 13, rhs: 6 },
          { op: "str_concat", dst: 13, lhs: 13, rhs: 12 },
          { op: "str_concat", dst: 13, lhs: 13, rhs: 8 },
          { op: "and_bool", dst: 14, lhs: 9, rhs: 10 },
          { op: "not_bool", dst: 15, src: 11 },
          { op: "and_bool", dst: 14, lhs: 14, rhs: 15 },
          {
            op: "assert_true",
            condReg: 14,
            errorCode: "CLEARANCE_MISMATCH",
            message: "expected conf 0 and 2 cleared and 9 uncleared",
          },
          { op: "ret", src: 13 },
        ],
      };

      const { wasmOut } = await runDifferential({
        eventId: "ev-author-clearance",
        func: authorAndClearanceFn,
        args: [],
        callerDid: "did:cf:caller-carol",
        clearedConfIds: [2, 5],
        lattice: TEST_THREE_CLASS_LATTICE,
        baseTuples: [makeAuthoredTuple("base-alice", "did:cf:alice", 1, 4)],
        tupleResolver: (_relId, pk) =>
          pk === "ondemand-bob"
            ? makeAuthoredTuple("ondemand-bob", "did:cf:bob", 2, 4)
            : undefined,
      });
      expect(wasmOut.ok).toBe(true);
      expect(wasmOut.returnValue?.value).toBe(
        "did:cf:alice|did:cf:caller-carol||did:cf:bob|",
      );
      expect(wasmOut.returnValue?.confId).toBe(2);

      // Verify `caller_has_clearance` preserves `(PUBLIC_CONF, current_pc_integ)` under `pc_push`.
      const { wasmOut: clearanceLabel } = await runDifferential({
        eventId: "ev-clearance-label",
        func: {
          name: "clearance_pc_integ",
          role: "kernel",
          paramTypes: ["bool"],
          returnType: "bool",
          registerCount: 2,
          maxFuel: 20,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "bool" },
            { op: "pc_push", condReg: 0 },
            { op: "caller_has_clearance", dst: 1, confId: 5 },
            { op: "pc_pop" },
            { op: "ret", src: 1 },
          ],
        },
        args: [{ confId: 0, integId: 7, value: true }],
        clearedConfIds: [5],
      });
      expect(clearanceLabel.ok).toBe(true);
      expect(clearanceLabel.returnValue).toEqual({
        confId: 0,
        integId: 7,
        value: true,
      });
    });

    it("faults fail-closed with UnprotectedBranch statically or UnprotectedSecretBranch at runtime", async () => {
      // Uncovered forward `branch_if_not` (`depth === 0`) is rejected by `PlanVerifier`.
      const uncoveredFn: VmExecutionInput["func"] = {
        name: "uncovered_forward_branch",
        role: "handler",
        paramTypes: ["bool"],
        returnType: "i64",
        registerCount: 3,
        maxFuel: 30,
        declaredReadRelations: [],
        declaredWriteRelations: [1],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "bool" },
          { op: "const_i64", dst: 2, value: 10n },
          { op: "branch_if_not", condReg: 0, targetPc: 4 },
          { op: "const_i64", dst: 2, value: 20n },
          { op: "ret", src: 2 },
        ],
      };
      const { wasmOut: staticReject, refOut: staticRejectRef } =
        await runDifferential({
          eventId: "ev-static-unprotected-branch",
          func: uncoveredFn,
          args: [{ confId: 0, integId: 3, value: true }],
        });
      expect(staticReject.ok).toBe(false);
      expect(staticReject.fuelUsed).toBe(0);
      expect(staticReject.fault).toEqual({
        code: "UnprotectedBranch",
        message: "forward conditional branch_if_not requires active pc_push",
      });
      expect(staticRejectRef.fault).toEqual(staticReject.fault);

      // Inside an outer `pc_push(publicFlag)` (`depth === 1`), branching on an
      // unpushed confidential condition faults at runtime with `UnprotectedSecretBranch`.
      const underProtectedFn: VmExecutionInput["func"] = {
        name: "underprotected_secret_branch",
        role: "handler",
        paramTypes: ["bool", "bool"],
        returnType: "i64",
        registerCount: 4,
        maxFuel: 30,
        declaredReadRelations: [],
        declaredWriteRelations: [1],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "bool" },
          { op: "load_arg", dst: 3, argIndex: 1, expectedType: "bool" },
          { op: "const_utf8", dst: 1, value: "pre-branch-row" },
          { op: "const_i64", dst: 2, value: 10n },
          {
            op: "write_tuple",
            relationId: 1,
            keyReg: 1,
            slotValues: [{ slotId: 0, reg: 2 }],
            targetMaxConfId: 2,
          },
          { op: "pc_push", condReg: 3 },
          { op: "branch_if_not", condReg: 0, targetPc: 8 },
          { op: "const_i64", dst: 2, value: 20n },
          { op: "pc_pop" },
          { op: "ret", src: 2 },
        ],
      };

      const { wasmOut: secretFault, refOut: secretFaultRef } =
        await runDifferential({
          eventId: "ev-secret-branch-fault",
          func: underProtectedFn,
          args: [
            { confId: 1, integId: 3, value: true },
            { confId: 0, integId: 3, value: true },
          ],
        });
      expect(secretFault.ok).toBe(false);
      expect(secretFault.fault).toEqual({
        code: "UnprotectedSecretBranch",
        message: "branch_if_not on confidential condition requires pc_push",
      });
      expect(secretFaultRef.fault).toEqual(secretFault.fault);
      expect(secretFault.writtenTuples).toEqual([]);

      // Public condition (`confId: 0`) on the exact same function succeeds cleanly.
      const { wasmOut: publicOk } = await runDifferential({
        eventId: "ev-public-branch-ok",
        func: underProtectedFn,
        args: [
          { confId: 0, integId: 3, value: false },
          { confId: 0, integId: 3, value: true },
        ],
      });
      expect(publicOk.ok).toBe(true);
      expect(publicOk.returnValue?.value).toBe(10n);
      expect(publicOk.writtenTuples.length).toBe(1);
    });

    it("propagates monotonic exit_taint across early-return guards and assert_true oracles", async () => {
      // `if (secret === guess) return yesArg; return noArg;` taints BOTH taken
      // and untaken paths even when `yesArg` and `noArg` were loaded beforehand.
      const earlyReturnFn: VmExecutionInput["func"] = {
        name: "early_return_implicit_flow",
        role: "kernel",
        paramTypes: ["utf8", "utf8", "utf8", "utf8"],
        returnType: "utf8",
        registerCount: 5,
        maxFuel: 40,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
          { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
          { op: "load_arg", dst: 3, argIndex: 3, expectedType: "utf8" },
          { op: "eq", dst: 4, lhs: 0, rhs: 1 },
          { op: "pc_push", condReg: 4 },
          { op: "branch_if_not", condReg: 4, targetPc: 9 },
          { op: "pc_pop" },
          { op: "ret", src: 2 },
          { op: "pc_pop" },
          { op: "ret", src: 3 },
        ],
      };

      for (
        const [guess, expectedText] of [
          ["s3cr3t", "yes"],
          ["wrong", "no"],
        ] as const
      ) {
        const { wasmOut } = await runDifferential({
          eventId: `ev-early-ret-${guess}`,
          func: earlyReturnFn,
          args: [
            { confId: 2, integId: 4, value: "s3cr3t" },
            { confId: 0, integId: 6, value: guess },
            { confId: 0, integId: 6, value: "yes" },
            { confId: 0, integId: 6, value: "no" },
          ],
          lattice: {
            ...TEST_THREE_CLASS_LATTICE,
            integMeets: [[4, 6, 4]],
          },
        });
        expect(wasmOut.ok).toBe(true);
        expect(wasmOut.returnValue).toEqual({
          confId: 2,
          integId: 6,
          value: expectedText,
        });
      }

      // Public `write_tuple` after an untaken secret early-return guard faults
      // with `ConfidentialControlFlowLeak` (carrying `fault.confId = 2`) and rolls back.
      const earlyReturnWriteLeakFn: VmExecutionInput["func"] = {
        name: "early_return_write_leak",
        role: "handler",
        paramTypes: ["bool"],
        returnType: "utf8",
        registerCount: 3,
        maxFuel: 40,
        declaredReadRelations: [],
        declaredWriteRelations: [1],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "bool" },
          { op: "const_utf8", dst: 1, value: "early" },
          { op: "const_utf8", dst: 2, value: "public-pk" },
          { op: "pc_push", condReg: 0 },
          { op: "branch_if_not", condReg: 0, targetPc: 7 },
          { op: "pc_pop" },
          { op: "ret", src: 1 },
          { op: "pc_pop" },
          {
            op: "write_tuple",
            relationId: 1,
            keyReg: 2,
            slotValues: [{ slotId: 0, reg: 2 }],
            targetMaxConfId: 0,
          },
          { op: "ret", src: 2 },
        ],
      };
      const { wasmOut: untakenWriteLeak } = await runDifferential({
        eventId: "ev-early-ret-write-leak",
        func: earlyReturnWriteLeakFn,
        args: [{ confId: 2, integId: 4, value: false }],
      });
      expect(untakenWriteLeak.ok).toBe(false);
      expect(untakenWriteLeak.fault).toEqual({
        code: "ConfidentialControlFlowLeak",
        message: "write_tuple confidentiality cannot flow to targetMaxConfId",
        confId: 2,
      });
      expect(untakenWriteLeak.writtenTuples).toEqual([]);

      // `assert_true` attaches `fault.confId` on failure and taints turn on pass.
      const secretAssertFn: VmExecutionInput["func"] = {
        name: "secret_assert_oracle",
        role: "kernel",
        paramTypes: ["utf8", "utf8", "utf8"],
        returnType: "utf8",
        registerCount: 4,
        maxFuel: 30,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
          { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
          { op: "eq", dst: 3, lhs: 0, rhs: 1 },
          {
            op: "assert_true",
            condReg: 3,
            errorCode: "GUESS_WRONG",
            message: "secret guess mismatch",
          },
          { op: "ret", src: 2 },
        ],
      };

      const { wasmOut: assertFail, refOut: assertFailRef } =
        await runDifferential({
          eventId: "ev-secret-assert-fail",
          func: secretAssertFn,
          args: [
            { confId: 2, integId: 4, value: "pin-8842" },
            { confId: 0, integId: 6, value: "pin-0000" },
            { confId: 0, integId: 6, value: "ok" },
          ],
          lattice: {
            ...TEST_THREE_CLASS_LATTICE,
            integMeets: [[4, 6, 4]],
          },
        });
      expect(assertFail.ok).toBe(false);
      expect(assertFail.fault).toEqual({
        code: "GUESS_WRONG",
        message: "secret guess mismatch",
        confId: 2,
      });
      expect(assertFailRef.fault).toEqual(assertFail.fault);

      const { wasmOut: assertPass } = await runDifferential({
        eventId: "ev-secret-assert-pass",
        func: secretAssertFn,
        args: [
          { confId: 2, integId: 4, value: "pin-8842" },
          { confId: 0, integId: 6, value: "pin-8842" },
          { confId: 0, integId: 6, value: "ok" },
        ],
        lattice: {
          ...TEST_THREE_CLASS_LATTICE,
          integMeets: [[4, 6, 4]],
        },
      });
      expect(assertPass.ok).toBe(true);
      expect(assertPass.returnValue).toEqual({
        confId: 2,
        integId: 6,
        value: "ok",
      });
    });

    it("enforces the 256 KiB string cap, charges byte-proportional fuel, and deduplicates large regex_extract_all outputs", async () => {
      // 29 doublings (`s = s + s`) fault cleanly at doubling 19 (`524,288 > 262,144` bytes).
      const concatBombInsts:
        VmExecutionInput["func"]["instructions"][number][] = [{
          op: "const_utf8",
          dst: 0,
          value: "a",
        }];
      for (let i = 0; i < 29; i++) {
        concatBombInsts.push({ op: "str_concat", dst: 0, lhs: 0, rhs: 0 });
      }
      concatBombInsts.push({ op: "ret", src: 0 });
      const concatBombFn: VmExecutionInput["func"] = {
        name: "str_concat_29_doublings",
        role: "kernel",
        paramTypes: [],
        returnType: "utf8",
        registerCount: 1,
        maxFuel: 5_000,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: concatBombInsts,
      };
      const { wasmOut: bombOut, refOut: bombOutRef } = await runDifferential({
        eventId: "ev-concat-bomb",
        func: concatBombFn,
        args: [],
      });
      expect(bombOut.ok).toBe(false);
      expect(bombOut.fault).toEqual({
        code: "StringLengthExceeded",
        message: "string exceeds 262144-byte VM limit",
      });
      expect(bombOutRef.fault).toEqual(bombOut.fault);
      // 1 const_utf8 + 18 valid doublings + (1+2+4+...+256 = 511 extra fuel) + 1 faulting doubling = 531.
      expect(bombOut.fuelUsed).toBe(531);

      // `str_replace_all` expanding beyond 262,144 bytes faults before allocation.
      const replaceExpandFn: VmExecutionInput["func"] = {
        name: "str_replace_all_cap",
        role: "kernel",
        paramTypes: ["utf8", "utf8", "utf8"],
        returnType: "utf8",
        registerCount: 4,
        maxFuel: 1_000,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
          { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
          {
            op: "str_replace_all",
            dst: 3,
            src: 0,
            fromReg: 1,
            toReg: 2,
          },
          { op: "ret", src: 3 },
        ],
      };
      const { wasmOut: replaceOver } = await runDifferential({
        eventId: "ev-replace-over",
        func: replaceExpandFn,
        args: [
          { confId: 0, integId: 0, value: "a".repeat(1_024) },
          { confId: 0, integId: 0, value: "a" },
          { confId: 0, integId: 0, value: "b".repeat(300) },
        ],
      });
      expect(replaceOver.ok).toBe(false);
      expect(replaceOver.fault?.code).toBe("StringLengthExceeded");

      // `regex_extract_all` charges `in_bytes / 1024` fuel and deduplicates many matches in first-seen order.
      const tokens: string[] = [];
      for (let i = 0; i < 400; i++) {
        tokens.push(`@u${i % 50}`);
      }
      const paddedInput = `${tokens.join(" ")} ${".".repeat(4_096)}`;
      const regexFuelFn: VmExecutionInput["func"] = {
        name: "regex_extract_all_metered",
        role: "kernel",
        paramTypes: ["utf8"],
        returnType: "utf8",
        registerCount: 2,
        maxFuel: 100,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
          {
            op: "regex_extract_all",
            dst: 1,
            src: 0,
            pattern: "@u[0-9]+",
          },
          { op: "ret", src: 1 },
        ],
      };
      const { wasmOut: regexMetered } = await runDifferential({
        eventId: "ev-regex-metered",
        func: regexFuelFn,
        args: [{ confId: 0, integId: 0, value: paddedInput }],
      });
      expect(regexMetered.ok).toBe(true);
      const expectedUnique = Array.from(
        { length: 50 },
        (_, idx) => `@u${idx}`,
      ).join("\n");
      expect(regexMetered.returnValue?.value).toBe(expectedUnique);
      expect(regexMetered.fuelUsed).toBe(
        3 + Math.floor(paddedInput.length / 1024),
      );
    });
  });
});
