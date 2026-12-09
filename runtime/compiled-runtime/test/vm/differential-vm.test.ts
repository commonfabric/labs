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
  WasmCoreEngine,
} from "../../src/vm/mod.ts";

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
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 4,
              slotValues: [{ slotId: 0, reg: 0 }],
              targetMaxConfId: 0,
            },
            { op: "add_i64", dst: 0, lhs: 0, rhs: 1 },
            { op: "lt_i64", dst: 3, lhs: 0, rhs: 2 },
            { op: "branch_if_not", condReg: 3, targetPc: 10 },
            { op: "const_bool", dst: 5, value: false },
            { op: "branch_if_not", condReg: 5, targetPc: 5 },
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
});
