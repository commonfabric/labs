import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import { EMPTY_INTEG_ID, PUBLIC_CONF_ID } from "../../src/cfc/mod.ts";
import {
  capRefEquals,
  isOpaqueEntityId,
  makeEntityCapRef,
  mintEntityId,
  normalizeEntityId,
} from "../../src/runtime/entity-id.ts";
import type {
  HandlerManifest,
  PlanBundle,
  StoredTuple,
  TypedSsaFunction,
  ViewManifest,
} from "../../src/types.ts";
import {
  ByteReader,
  ByteWriter,
  decodeSsaFunction,
  encodeBinaryTuple,
  encodeSsaFunction,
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

    it("round-trips binary wire encoding and enforces verifier rules across all extended opcodes", async () => {
      const engine = await WasmCoreEngine.create();
      const validHandler: TypedSsaFunction = {
        name: "all_extended_opcodes",
        role: "handler",
        paramTypes: ["utf8"],
        returnType: "tuple",
        registerCount: 25,
        maxFuel: 256,
        declaredReadRelations: [1],
        declaredWriteRelations: [2],
        instructions: [
          { op: "arg_is_null", dst: 0, argIndex: 0 },
          { op: "not_bool", dst: 1, src: 0 },
          {
            op: "assert_true",
            condReg: 1,
            errorCode: "ARG_REQUIRED",
            message: "expected non-null utf8 argument",
          },
          { op: "load_arg", dst: 2, argIndex: 0, expectedType: "utf8" },
          { op: "str_trim", dst: 3, src: 2 },
          { op: "str_to_lower", dst: 4, src: 3 },
          { op: "str_split_count", dst: 5, src: 4, sep: ":" },
          { op: "i64_to_utf8", dst: 6, src: 5 },
          { op: "utf8_to_i64", dst: 7, src: 6 },
          { op: "str_split_at", dst: 8, src: 4, sep: ":", indexReg: 7 },
          {
            op: "regex_extract_all",
            dst: 9,
            src: 4,
            pattern: "@[a-z0-9_]+",
          },
          {
            op: "regex_match",
            dst: 10,
            src: 4,
            pattern: "^(?:\\p{Extended_Pictographic}|[a-z0-9:_@])+$",
          },
          { op: "tuple_exists", dst: 11, relationId: 1, keyReg: 4 },
          {
            op: "mint_cap",
            dst: 12,
            targetSpaceReg: 4,
            domainTag: "entity",
            right: "write",
          },
          { op: "cap_handle_id", dst: 13, src: 12 },
          { op: "cap_target_space", dst: 14, src: 12 },
          { op: "rem_i64", dst: 16, lhs: 7, rhs: 5 },
          { op: "i64_to_f64", dst: 17, src: 16 },
          { op: "lt_f64", dst: 18, lhs: 17, rhs: 17 },
          { op: "le_f64", dst: 18, lhs: 17, rhs: 17 },
          { op: "f64_to_i64", dst: 16, src: 17 },
          { op: "str_grapheme_count", dst: 19, src: 4 },
          { op: "str_grapheme_at", dst: 20, src: 4, indexReg: 16 },
          {
            op: "str_codepoint_slice",
            dst: 20,
            src: 4,
            startReg: 16,
            endReg: 19,
          },
          { op: "str_index_of", dst: 19, src: 4, needleReg: 20 },
          {
            op: "str_replace_all",
            dst: 21,
            src: 4,
            fromReg: 6,
            toReg: 20,
          },
          {
            op: "relation_keys",
            dst: 22,
            relationId: 1,
            prefixReg: 4,
            limit: 100,
          },
          { op: "tuple_author_did", dst: 23, relationId: 1, keyReg: 4 },
          { op: "caller_has_clearance", dst: 24, confId: 2 },
          {
            op: "make_tuple",
            dst: 15,
            relationId: 2,
            keyReg: 13,
            slotValues: [
              { slotId: 0, reg: 13 },
              { slotId: 1, reg: 14 },
              { slotId: 2, reg: 9 },
              { slotId: 3, reg: 10 },
              { slotId: 4, reg: 11 },
              { slotId: 5, reg: 8 },
              { slotId: 6, reg: 21 },
              { slotId: 7, reg: 22 },
              { slotId: 8, reg: 23 },
              { slotId: 9, reg: 24 },
            ],
          },
          { op: "tuple_slot_is_null", dst: 0, tupleReg: 15, slotId: 0 },
          { op: "ret", src: 15 },
        ],
      };

      const writer = new ByteWriter();
      encodeSsaFunction(writer, validHandler);
      const decoded = decodeSsaFunction(new ByteReader(writer.toUint8Array()));
      expect(decoded).toEqual(validHandler);
      expect(engine.verifyFunction(validHandler)).toEqual({ ok: true });
      expect(verifySsaFunctionReference(validHandler)).toEqual({ ok: true });

      // Retired wire opcode 48 (`is_single_emoji`) is rejected by wire decoder.
      const retiredWire = new ByteWriter();
      retiredWire.writeStr("retired_op");
      retiredWire.writeU8(0); // kernel
      retiredWire.writeU32(0); // paramTypes
      retiredWire.writeU8(1); // returnType bool
      retiredWire.writeU32(2); // registerCount
      retiredWire.writeU32(10); // maxFuel
      retiredWire.writeU32(0); // declaredReadRelations
      retiredWire.writeU32(0); // declaredWriteRelations
      retiredWire.writeU32(2); // instruction count
      retiredWire.writeU8(48); // retired opcode
      retiredWire.writeU32(1);
      retiredWire.writeU32(0);
      retiredWire.writeU8(36); // ret
      retiredWire.writeU32(1);
      expect(() =>
        decodeSsaFunction(new ByteReader(retiredWire.toUint8Array()))
      ).toThrow(/Unknown SSA instruction opcode 48/);

      // Pure `make_tuple` and `tuple_author_did` are permitted inside `kernel` functions.
      const pureMakeTupleKernel = makeBaseFunction({
        role: "kernel",
        returnType: "tuple",
        declaredReadRelations: [1],
        instructions: [
          { op: "const_utf8", dst: 0, value: "proj-1" },
          { op: "tuple_author_did", dst: 1, relationId: 1, keyReg: 0 },
          {
            op: "make_tuple",
            dst: 2,
            relationId: 10,
            keyReg: 0,
            slotValues: [{ slotId: 0, reg: 1 }],
          },
          { op: "ret", src: 2 },
        ],
      });
      expect(engine.verifyFunction(pureMakeTupleKernel)).toEqual({ ok: true });
      expect(verifySsaFunctionReference(pureMakeTupleKernel)).toEqual({
        ok: true,
      });

      const invalidCases: readonly {
        readonly expectedCode: string;
        readonly fn: TypedSsaFunction;
      }[] = [
        {
          expectedCode: "UndeclaredRelationRead",
          fn: makeBaseFunction({
            returnType: "bool",
            declaredReadRelations: [1],
            instructions: [
              { op: "const_utf8", dst: 0, value: "k" },
              { op: "tuple_exists", dst: 1, relationId: 99, keyReg: 0 },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "UndeclaredRelationRead",
          fn: makeBaseFunction({
            returnType: "utf8",
            declaredReadRelations: [1],
            instructions: [
              { op: "const_utf8", dst: 0, value: "k" },
              { op: "tuple_author_did", dst: 1, relationId: 99, keyReg: 0 },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "KernelMutationForbidden",
          fn: makeBaseFunction({
            role: "kernel",
            returnType: "utf8",
            declaredReadRelations: [1],
            instructions: [
              { op: "const_utf8", dst: 0, value: "p:" },
              {
                op: "relation_keys",
                dst: 1,
                relationId: 1,
                prefixReg: 0,
                limit: 10,
              },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "UndeclaredRelationRead",
          fn: makeBaseFunction({
            role: "handler",
            returnType: "utf8",
            declaredReadRelations: [1],
            instructions: [
              { op: "const_utf8", dst: 0, value: "p:" },
              {
                op: "relation_keys",
                dst: 1,
                relationId: 99,
                prefixReg: 0,
                limit: 10,
              },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "InvalidScanLimit",
          fn: makeBaseFunction({
            role: "handler",
            returnType: "utf8",
            declaredReadRelations: [1],
            instructions: [
              { op: "const_utf8", dst: 0, value: "p:" },
              {
                op: "relation_keys",
                dst: 1,
                relationId: 1,
                prefixReg: 0,
                limit: 10_001,
              },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "ArgIndexOutOfBounds",
          fn: makeBaseFunction({
            paramTypes: [],
            returnType: "bool",
            instructions: [
              { op: "arg_is_null", dst: 0, argIndex: 0 },
              { op: "ret", src: 0 },
            ],
          }),
        },
        {
          expectedCode: "InvalidRegex",
          fn: makeBaseFunction({
            returnType: "utf8",
            instructions: [
              { op: "const_utf8", dst: 0, value: "abc" },
              { op: "regex_extract_all", dst: 1, src: 0, pattern: "(unclosed" },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "InvalidRegex",
          fn: makeBaseFunction({
            returnType: "bool",
            instructions: [
              { op: "const_utf8", dst: 0, value: "abc" },
              {
                op: "regex_match",
                dst: 1,
                src: 0,
                pattern: "\\p{Unknown_Property}",
              },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "InvalidSeparator",
          fn: makeBaseFunction({
            returnType: "i64",
            instructions: [
              { op: "const_utf8", dst: 0, value: "abc" },
              { op: "str_split_count", dst: 1, src: 0, sep: "" },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "InvalidSeparator",
          fn: makeBaseFunction({
            returnType: "utf8",
            instructions: [
              { op: "const_utf8", dst: 0, value: "abc" },
              { op: "const_i64", dst: 1, value: 0n },
              { op: "str_split_at", dst: 2, src: 0, sep: "", indexReg: 1 },
              { op: "ret", src: 2 },
            ],
          }),
        },
        {
          expectedCode: "KernelMutationForbidden",
          fn: makeBaseFunction({
            role: "kernel",
            returnType: "cap_write",
            instructions: [
              { op: "const_utf8", dst: 0, value: "did:cf:space" },
              {
                op: "mint_cap",
                dst: 1,
                targetSpaceReg: 0,
                domainTag: "doc",
                right: "write",
              },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "CapabilityForgery",
          fn: makeBaseFunction({
            returnType: "utf8",
            instructions: [
              { op: "const_utf8", dst: 0, value: "not-a-cap" },
              { op: "cap_handle_id", dst: 1, src: 0 },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "CapabilityForgery",
          fn: makeBaseFunction({
            returnType: "utf8",
            instructions: [
              { op: "const_i64", dst: 0, value: 7n },
              { op: "cap_target_space", dst: 1, src: 0 },
              { op: "ret", src: 1 },
            ],
          }),
        },
        {
          expectedCode: "TypeMismatch",
          fn: makeBaseFunction({
            returnType: "tuple",
            instructions: [
              { op: "const_utf8", dst: 0, value: "k1" },
              {
                op: "make_tuple",
                dst: 1,
                relationId: 1,
                keyReg: 0,
                slotValues: [],
              },
              {
                op: "make_tuple",
                dst: 2,
                relationId: 1,
                keyReg: 0,
                slotValues: [{ slotId: 0, reg: 1 }],
              },
              { op: "ret", src: 2 },
            ],
          }),
        },
      ];

      for (const tc of invalidCases) {
        const resWasm = engine.verifyFunction(tc.fn);
        const resRef = verifySsaFunctionReference(tc.fn);
        expect(resWasm.ok).toBe(false);
        expect(resRef.ok).toBe(false);
        if (!resWasm.ok && !resRef.ok) {
          expect(resWasm.code).toBe(tc.expectedCode);
          expect(resRef.code).toBe(tc.expectedCode);
        }
      }
    });

    it("rejects functions exceeding PlanVerifier instruction or register complexity bounds", async () => {
      const engine = await WasmCoreEngine.create();

      const tooManyRegs = makeBaseFunction({
        registerCount: 4097,
      });
      const regWasm = engine.verifyFunction(tooManyRegs);
      const regRef = verifySsaFunctionReference(tooManyRegs);
      expect(regWasm).toEqual({
        ok: false,
        code: "FunctionComplexityExceeded",
        message:
          "function exceeds verifier instruction or register complexity bounds",
      });
      expect(regRef).toEqual(regWasm);

      const nopInsts: TypedSsaFunction["instructions"][number][] = [];
      for (let i = 0; i < 8192; i++) {
        nopInsts.push({ op: "const_i64", dst: 0, value: 1n });
      }
      nopInsts.push({ op: "ret", src: 0 });
      const tooManyInsts = makeBaseFunction({
        registerCount: 2,
        instructions: nopInsts,
      });
      const instWasm = engine.verifyFunction(tooManyInsts);
      const instRef = verifySsaFunctionReference(tooManyInsts);
      expect(instWasm.ok).toBe(false);
      expect(instRef).toEqual(instWasm);
      if (!instWasm.ok) {
        expect(instWasm.code).toBe("FunctionComplexityExceeded");
      }

      const productInsts: TypedSsaFunction["instructions"][number][] = [];
      for (let i = 0; i < 2000; i++) {
        productInsts.push({ op: "const_i64", dst: 0, value: 1n });
      }
      productInsts.push({ op: "ret", src: 0 });
      const tooLargeProduct = makeBaseFunction({
        registerCount: 1001,
        instructions: productInsts,
      });
      const prodWasm = engine.verifyFunction(tooLargeProduct);
      const prodRef = verifySsaFunctionReference(tooLargeProduct);
      expect(prodWasm.ok).toBe(false);
      expect(prodRef).toEqual(prodWasm);
      if (!prodWasm.ok) {
        expect(prodWasm.code).toBe("FunctionComplexityExceeded");
      }
    });

    it("supports declarative handler and view manifests on PlanBundle", () => {
      const handler: HandlerManifest = {
        name: "sendMessage",
        ssaFunctionName: "send_message_ssa",
        params: [
          {
            name: "callerDid",
            kind: "utf8",
            optional: false,
            systemBinding: "callerDid",
          },
          { name: "roomId", kind: "utf8", optional: false },
          { name: "replyTo", kind: "utf8", optional: true },
        ],
        trustedSurface: { surfaceId: "chat-composer", actionId: "send" },
        requiredIntegFloor: ["authored-by"],
        requiredClearanceConfId: 1,
        authoredByTupleChecks: [{ relationId: 3, keyParam: "replyTo" }],
        ownerKeyParam: "callerDid",
      };
      const view: ViewManifest = {
        name: "roomMessages",
        rootOperatorId: "op-top-messages",
        baseRelationId: 3,
        outputColumns: [
          {
            slotId: 0,
            fieldUid: 100,
            name: "id",
            kind: "utf8",
            nullable: false,
          },
        ],
        keyLookupSlot: 0,
        params: [{ name: "roomId", kind: "utf8", optional: false }],
      };
      const bundle: PlanBundle = {
        planHash: "blake3:test",
        patternName: "ChatPattern",
        pieceCodeEpoch: 1,
        executionProfileCid: "blake3:profile",
        relations: [
          {
            relationId: 3,
            descriptorId: 1,
            name: "messages",
            tableKind: "statement",
            primaryKeyFieldUids: [100],
            columns: view.outputColumns,
            skipPolicy: "forbidden",
            sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
            announcedAcrossSpaces: false,
            writeAuthorizedPrincipals: ["*"],
            ownerPrincipalSlot: 1,
            recipientPrincipalSlot: 2,
            stampAuthoredByCaller: true,
            stampRepresentsCaller: false,
            statementKeyLayout: {
              subjectSlot: 0,
              targetSlot: 1,
              issuerSlot: 2,
              idSlot: 3,
              payloadSlot: 4,
            },
          },
        ],
        operators: [],
        functions: [],
        surfaces: [],
        rules: [],
        legacyNodes: [],
        diagnostics: [],
        handlers: [handler],
        views: [view],
        confClasses: [{ id: 1, atoms: ["room-members"] }],
        wishBindings: [{ alias: "profile", query: "#profile" }],
      };
      expect(bundle.handlers?.[0]?.name).toBe("sendMessage");
      expect(bundle.views?.[0]?.name).toBe("roomMessages");
      expect(bundle.relations[0]?.stampAuthoredByCaller).toBe(true);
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
