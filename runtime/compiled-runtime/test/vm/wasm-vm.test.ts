import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import { EMPTY_INTEG_ID, PUBLIC_CONF_ID } from "../../src/cfc/mod.ts";
import {
  capRefEquals,
  isOpaqueEntityId,
  makeEntityCapRef,
  mintEntityId,
  normalizeEntityId,
} from "../../src/patterns/mod.ts";
import type { StoredTuple, TypedSsaFunction } from "../../src/types.ts";
import {
  encodeBinaryTuple,
  getCompiledRuntimeWasmPath,
  verifySsaFunctionReference,
  WasmCoreEngine,
} from "../../src/vm/mod.ts";

const TEXT_ENCODER = new TextEncoder();
const COLD_OPEN_MAX_WASM_BYTES = 128 * 1024;

function makeBaseFunction(
  overrides: Partial<TypedSsaFunction>,
): TypedSsaFunction {
  return {
    name: "test_fn",
    role: "kernel",
    paramTypes: [],
    returnType: "i64",
    registerCount: 4,
    maxFuel: 100,
    declaredReadRelations: [1],
    declaredWriteRelations: [2],
    instructions: [
      { op: "const_i64", dst: 0, value: 1n },
      { op: "ret", src: 0 },
    ],
    ...overrides,
  };
}

describe("wasm-vm", () => {
  describe("compiled_runtime_core.wasm artifact", () => {
    it("exists and stays within the 128 KB cold-open size budget", async () => {
      const stat = await Deno.stat(getCompiledRuntimeWasmPath());
      expect(stat.isFile).toBe(true);
      expect(stat.size).toBeGreaterThan(0);
      expect(stat.size).toBeLessThan(COLD_OPEN_MAX_WASM_BYTES);

      const engine = await WasmCoreEngine.create();
      expect(engine.accessForTestingOnly.moduleByteLength).toBe(stat.size);
      expect(engine.accessForTestingOnly.memoryByteLength).toBeGreaterThan(0);
    });
  });

  describe("PlanVerifier safety and boundary enforcement", () => {
    it("rejects capability forgery from i64 and register type redefinition", async () => {
      const engine = await WasmCoreEngine.create();
      const forgeNarrow = makeBaseFunction({
        instructions: [
          { op: "const_i64", dst: 0, value: 123n },
          { op: "cap_narrow", dst: 1, src: 0, targetRight: "compare" },
          { op: "ret", src: 0 },
        ],
      });
      const resWasm = engine.verifyFunction(forgeNarrow);
      const resRef = verifySsaFunctionReference(forgeNarrow);
      expect(resWasm.ok).toBe(false);
      expect(resRef.ok).toBe(false);
      if (!resWasm.ok && !resRef.ok) {
        expect(resWasm.code).toBe("CapabilityForgery");
        expect(resRef.code).toBe(resWasm.code);
      }

      const forgeLoadArg = makeBaseFunction({
        paramTypes: ["i64"],
        returnType: "cap_write",
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "cap_write" },
          { op: "ret", src: 0 },
        ],
      });
      const loadWasm = engine.verifyFunction(forgeLoadArg);
      const loadRef = verifySsaFunctionReference(forgeLoadArg);
      expect(loadWasm.ok).toBe(false);
      expect(loadRef.ok).toBe(false);
    });

    it("rejects capability widening from cap_compare to cap_read", async () => {
      const engine = await WasmCoreEngine.create();
      const widenFn = makeBaseFunction({
        paramTypes: ["cap_compare"],
        returnType: "cap_read",
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "cap_compare" },
          { op: "cap_narrow", dst: 1, src: 0, targetRight: "read" },
          { op: "ret", src: 1 },
        ],
      });
      const resWasm = engine.verifyFunction(widenFn);
      const resRef = verifySsaFunctionReference(widenFn);
      expect(resWasm.ok).toBe(false);
      expect(resRef.ok).toBe(false);
      if (!resWasm.ok && !resRef.ok) {
        expect(resWasm.code).toBe("CapabilityWidening");
        expect(resRef.code).toBe("CapabilityWidening");
      }
    });

    it("rejects undeclared relation reads and writes on handlers", async () => {
      const engine = await WasmCoreEngine.create();
      const badRead = makeBaseFunction({
        role: "handler",
        declaredReadRelations: [1],
        instructions: [
          { op: "const_utf8", dst: 0, value: "pk" },
          { op: "read_tuple", dst: 1, relationId: 99, keyReg: 0 },
          { op: "const_i64", dst: 2, value: 0n },
          { op: "ret", src: 2 },
        ],
      });
      const rWasm = engine.verifyFunction(badRead);
      const rRef = verifySsaFunctionReference(badRead);
      expect(rWasm.ok).toBe(false);
      expect(rRef.ok).toBe(false);
      if (!rWasm.ok && !rRef.ok) {
        expect(rWasm.code).toBe("UndeclaredRelationRead");
        expect(rRef.code).toBe("UndeclaredRelationRead");
      }

      const badWrite = makeBaseFunction({
        role: "handler",
        declaredWriteRelations: [2],
        instructions: [
          { op: "const_utf8", dst: 0, value: "pk" },
          { op: "const_i64", dst: 1, value: 5n },
          {
            op: "write_tuple",
            relationId: 77,
            keyReg: 0,
            slotValues: [{ slotId: 0, reg: 1 }],
            targetMaxConfId: 0,
          },
          { op: "ret", src: 1 },
        ],
      });
      const wWasm = engine.verifyFunction(badWrite);
      const wRef = verifySsaFunctionReference(badWrite);
      expect(wWasm.ok).toBe(false);
      expect(wRef.ok).toBe(false);
      if (!wWasm.ok && !wRef.ok) {
        expect(wWasm.code).toBe("UndeclaredRelationWrite");
        expect(wRef.code).toBe("UndeclaredRelationWrite");
      }
    });

    it("rejects write_tuple, delete_tuple, and stage_outbox inside kernel functions", async () => {
      const engine = await WasmCoreEngine.create();
      const kernelCases: readonly TypedSsaFunction[] = [
        makeBaseFunction({
          role: "kernel",
          instructions: [
            { op: "const_utf8", dst: 0, value: "pk" },
            { op: "const_i64", dst: 1, value: 1n },
            {
              op: "write_tuple",
              relationId: 2,
              keyReg: 0,
              slotValues: [{ slotId: 0, reg: 1 }],
              targetMaxConfId: 0,
            },
            { op: "ret", src: 1 },
          ],
        }),
        makeBaseFunction({
          role: "kernel",
          instructions: [
            { op: "const_utf8", dst: 0, value: "pk" },
            {
              op: "delete_tuple",
              relationId: 2,
              keyReg: 0,
              targetMaxConfId: 0,
            },
            { op: "const_i64", dst: 1, value: 1n },
            { op: "ret", src: 1 },
          ],
        }),
        makeBaseFunction({
          role: "kernel",
          instructions: [
            { op: "const_utf8", dst: 0, value: "https://example.com" },
            { op: "const_utf8", dst: 1, value: "{}" },
            { op: "const_utf8", dst: 2, value: "idemp-1" },
            {
              op: "stage_outbox",
              sinkName: "https",
              destinationReg: 0,
              payloadReg: 1,
              idempotencyKeyReg: 2,
              targetMaxConfId: 0,
            },
            { op: "const_i64", dst: 3, value: 1n },
            { op: "ret", src: 3 },
          ],
        }),
      ];

      for (const fn of kernelCases) {
        const resWasm = engine.verifyFunction(fn);
        const resRef = verifySsaFunctionReference(fn);
        expect(resWasm.ok).toBe(false);
        expect(resRef.ok).toBe(false);
        if (!resWasm.ok && !resRef.ok) {
          expect(resWasm.code).toBe("KernelMutationForbidden");
          expect(resRef.code).toBe("KernelMutationForbidden");
        }
      }
    });

    it("rejects out-of-bounds registers, fuel over 50000, and unbalanced pc_push/pc_pop", async () => {
      const engine = await WasmCoreEngine.create();

      const oobReg = makeBaseFunction({
        registerCount: 2,
        instructions: [
          { op: "const_i64", dst: 2, value: 1n },
          { op: "ret", src: 2 },
        ],
      });
      expect(engine.verifyFunction(oobReg).ok).toBe(false);
      expect(verifySsaFunctionReference(oobReg).ok).toBe(false);

      const overFuel = makeBaseFunction({ maxFuel: 50_001 });
      const fWasm = engine.verifyFunction(overFuel);
      const fRef = verifySsaFunctionReference(overFuel);
      expect(fWasm.ok).toBe(false);
      expect(fRef.ok).toBe(false);
      if (!fWasm.ok && !fRef.ok) {
        expect(fWasm.code).toBe("InvalidMaxFuel");
        expect(fRef.code).toBe("InvalidMaxFuel");
      }

      const unpopped = makeBaseFunction({
        instructions: [
          { op: "const_bool", dst: 0, value: true },
          { op: "pc_push", condReg: 0 },
          { op: "const_i64", dst: 1, value: 7n },
          { op: "ret", src: 1 },
        ],
      });
      const pWasm = engine.verifyFunction(unpopped);
      const pRef = verifySsaFunctionReference(unpopped);
      expect(pWasm.ok).toBe(false);
      expect(pRef.ok).toBe(false);
      if (!pWasm.ok && !pRef.ok) {
        expect(pWasm.code).toBe("UnbalancedPcStack");
        expect(pRef.code).toBe("UnbalancedPcStack");
      }

      const emptyPop = makeBaseFunction({
        instructions: [
          { op: "pc_pop" },
          { op: "const_i64", dst: 0, value: 1n },
          { op: "ret", src: 0 },
        ],
      });
      expect(engine.verifyFunction(emptyPop).ok).toBe(false);
      expect(verifySsaFunctionReference(emptyPop).ok).toBe(false);
    });
  });

  describe("WasmLtHashAccumulator and BLAKE3", () => {
    it("matches official BLAKE3 test vectors", async () => {
      const engine = await WasmCoreEngine.create();
      expect(engine.blake3Hex(new Uint8Array(0))).toBe(
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
      );
      expect(engine.blake3Hex(TEXT_ENCODER.encode("abc"))).toBe(
        "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
      );
    });

    it("cancels inserts and retracts homomorphically regardless of operation order", async () => {
      const engine = await WasmCoreEngine.create();
      const a = TEXT_ENCODER.encode("tuple:1:pk-a");
      const b = TEXT_ENCODER.encode("tuple:1:pk-b");
      const c = TEXT_ENCODER.encode("tuple:1:pk-c");

      using h1 = engine.ltHashCreate();
      h1.addElement(a);
      h1.addElement(b);
      h1.addElement(c);
      h1.removeElement(b);

      using h2 = engine.ltHashCreate();
      h2.addElement(c);
      h2.addElement(a);

      expect(h1.digestHex()).toBe(h2.digestHex());

      h1.removeElement(a);
      h1.removeElement(c);
      using empty = engine.ltHashCreate();
      expect(h1.digestHex()).toBe(empty.digestHex());
    });

    it("mints deterministic of:fid1:<43-char base64url> IDs and executes transactional counter tuples", async () => {
      const engine = await WasmCoreEngine.create();
      const id1 = mintEntityId(engine, "did:key:space:test", "msg", 1);
      const id1Repeat = mintEntityId(engine, "did:key:space:test", "msg", 1);
      const id2 = mintEntityId(engine, "did:key:space:test", "msg", 2);

      expect(id1).toBe(id1Repeat);
      expect(id1).not.toBe(id2);
      expect(id1).toMatch(/^of:fid1:[A-Za-z0-9_-]{43}$/);
      expect(isOpaqueEntityId(id1)).toBe(true);
      expect(normalizeEntityId(`/${id1}`)).toBe(id1);

      const capA = makeEntityCapRef({
        spaceDid: "did:key:space:test",
        entityId: `/${id1}`,
      });
      const capB = makeEntityCapRef({
        spaceDid: "did:key:space:test",
        entityId: id1,
      });
      const capOtherSpace = makeEntityCapRef({
        spaceDid: "did:key:space:other",
        entityId: id1,
      });
      expect(capRefEquals(capA, capB)).toBe(true);
      expect(capRefEquals(capA, capOtherSpace)).toBe(false);

      // Transactional userland counter increment in WASM SSA.
      const counterFn: TypedSsaFunction = {
        name: "next_names_counter",
        role: "handler",
        paramTypes: [],
        returnType: "i64",
        registerCount: 5,
        maxFuel: 64,
        declaredReadRelations: [15],
        declaredWriteRelations: [15],
        instructions: [
          { op: "const_utf8", dst: 0, value: "names_counter" },
          { op: "read_tuple", dst: 1, relationId: 15, keyReg: 0 },
          {
            op: "tuple_get",
            dst: 2,
            tupleReg: 1,
            slotId: 1,
            expectedType: "i64",
          },
          { op: "const_i64", dst: 3, value: 1n },
          { op: "add_i64", dst: 4, lhs: 2, rhs: 3 },
          {
            op: "write_tuple",
            relationId: 15,
            keyReg: 0,
            slotValues: [
              { slotId: 0, reg: 0 },
              { slotId: 1, reg: 4 },
            ],
            targetMaxConfId: PUBLIC_CONF_ID,
          },
          { op: "ret", src: 4 },
        ],
      };
      expect(engine.verifyFunction(counterFn)).toEqual({ ok: true });

      const seedTupleLogical: Omit<StoredTuple, "encodedBytes"> = {
        relationId: 15,
        descriptorId: 1,
        primaryKey: "names_counter",
        createdSeq: 1,
        opIdx: 0,
        updatedSeq: 1,
        header: {
          declaredConfId: PUBLIC_CONF_ID,
          declaredIntegId: EMPTY_INTEG_ID,
          derivedConfId: PUBLIC_CONF_ID,
          derivedIntegId: EMPTY_INTEG_ID,
          shapeConfId: PUBLIC_CONF_ID,
          linkCarriedConfId: PUBLIC_CONF_ID,
        },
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
        ],
        values: ["names_counter", 41n],
      };
      const out = engine.executeFunction({
        func: counterFn,
        eventId: "ev-counter-1",
        commitSeq: 2,
        args: [],
        baseTuples: [{
          ...seedTupleLogical,
          encodedBytes: encodeBinaryTuple(seedTupleLogical),
        }],
      });
      expect(out.ok).toBe(true);
      expect(out.returnValue?.value).toBe(42n);
      expect(out.writtenTuples.length).toBe(1);
      expect(out.writtenTuples[0]?.values[1]).toBe(42n);
    });
  });
});
