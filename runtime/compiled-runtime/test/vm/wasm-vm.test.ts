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
  encodeBinaryTuple,
  encodeSsaFunction,
  getCompiledRuntimeWasmPath,
  verifySsaFunctionReference,
  WasmCoreEngine,
} from "../../src/vm/mod.ts";
import { decodeSsaFunction } from "../../src/vm/wasm-vm.ts";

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
        registerCount: 16,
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
          { op: "is_single_emoji", dst: 10, src: 4 },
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

      // Pure `make_tuple` is permitted inside `kernel` functions.
      const pureMakeTupleKernel = makeBaseFunction({
        role: "kernel",
        returnType: "tuple",
        instructions: [
          { op: "const_utf8", dst: 0, value: "proj-1" },
          { op: "const_i64", dst: 1, value: 99n },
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
        adminMetaCheck: { relationId: 1, metaKey: "admin", slotId: 1 },
        spaceAccessCheck: {
          memberRelationId: 2,
          roomIdParam: "roomId",
          accessSlotId: 2,
          minLevel: "WRITE",
        },
        authoredByTupleChecks: [{ relationId: 3, keyParam: "replyTo" }],
        ownerKeyParam: "callerDid",
        representsCallerCheck: { companionProfileSpace: "profile" },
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
        companionProfileSlots: [{ didOrCapSlot: 1, targetPrefix: "author_" }],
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
