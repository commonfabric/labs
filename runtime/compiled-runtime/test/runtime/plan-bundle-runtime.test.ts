import { expect } from "@std/expect";
import { join } from "@std/path";
import { describe, it } from "@std/testing/bdd";

import {
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import { compilePatternSource } from "../../src/compiler/mod.ts";
import { DemandIvmEngine, InMemoryTupleStore } from "../../src/ivm/mod.ts";
import {
  computeTimeZoneOffsetMinutes,
  PlanBundleRuntime,
} from "../../src/runtime/mod.ts";
import {
  type CapabilityRef,
  type ColumnDescriptor,
  createWorkCounters,
  type PlanBundle,
  type RelationSchema,
  type TypedSsaFunction,
} from "../../src/types.ts";
import {
  DuplicateGestureConsumptionError,
  TrustedSurfaceIntegrityError,
  TrustedSurfacePolicyError,
} from "../../src/ui/mod.ts";
import {
  encodeBinaryTuple,
  isCapabilityRef,
  WasmCoreEngine,
} from "../../src/vm/mod.ts";

const ALICE_DID = "did:key:z6MkAliceRuntimeTest";
const BOB_DID = "did:key:z6MkBobRuntimeTest";
const CHARLIE_DID = "did:key:z6MkCharlieRuntimeTest";
const VERIFIER_DID = "did:key:z6MkVerifierRuntimeTest";
const TEST_PLAN_HASH =
  "blake3:1111111111111111111111111111111111111111111111111111111111111111";
const PROFILE_PLAN_HASH =
  "blake3:2222222222222222222222222222222222222222222222222222222222222222";
const EXEC_PROFILE_CID =
  "blake3:0000000000000000000000000000000000000000000000000000000000000001";

function col(
  slotId: number,
  name: string,
  kind: ColumnDescriptor["kind"],
  nullable = false,
  declaredConfId?: number,
): ColumnDescriptor {
  return {
    slotId,
    fieldUid: slotId + 1,
    name,
    kind,
    nullable,
    ...(declaredConfId !== undefined ? { declaredConfId } : {}),
  };
}

function makeBaseBundle(overrides: Partial<PlanBundle> = {}): PlanBundle {
  return {
    planHash: TEST_PLAN_HASH,
    patternName: "GenericBoard",
    pieceCodeEpoch: 1,
    executionProfileCid: EXEC_PROFILE_CID,
    relations: [],
    operators: [],
    functions: [],
    surfaces: [],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
    handlers: [],
    views: [],
    ...overrides,
  };
}

function buildProfileBundle(): PlanBundle {
  const profileSchema: RelationSchema = {
    relationId: 1,
    descriptorId: 1,
    name: "profiles",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      col(0, "principalDid", "utf8"),
      col(1, "name", "utf8"),
      col(2, "avatar", "utf8", true),
      col(3, "bio", "utf8", true),
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
    ownerPrincipalSlot: 0,
    stampAuthoredByCaller: true,
    stampRepresentsCaller: true,
  };

  // Upsert profile preserving existing avatar/bio when optional args are null.
  const editProfileFn: TypedSsaFunction = {
    name: "fn_edit_profile",
    role: "handler",
    paramTypes: ["utf8", "utf8", "utf8", "utf8"],
    returnType: "utf8",
    registerCount: 14,
    maxFuel: 200,
    declaredReadRelations: [1],
    declaredWriteRelations: [1],
    instructions: [
      { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
      { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
      { op: "const_utf8", dst: 2, value: "" },
      { op: "const_utf8", dst: 3, value: "" },
      { op: "tuple_exists", dst: 4, relationId: 1, keyReg: 0 },
      { op: "pc_push", condReg: 4 },
      { op: "branch_if_not", condReg: 4, targetPc: 10 },
      { op: "read_tuple", dst: 5, relationId: 1, keyReg: 0 },
      {
        op: "tuple_get",
        dst: 2,
        tupleReg: 5,
        slotId: 2,
        expectedType: "utf8",
      },
      {
        op: "tuple_get",
        dst: 3,
        tupleReg: 5,
        slotId: 3,
        expectedType: "utf8",
      },
      { op: "pc_pop" },
      { op: "arg_is_null", dst: 6, argIndex: 2 },
      { op: "not_bool", dst: 7, src: 6 },
      { op: "pc_push", condReg: 7 },
      { op: "branch_if_not", condReg: 7, targetPc: 16 },
      { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
      { op: "pc_pop" },
      { op: "arg_is_null", dst: 8, argIndex: 3 },
      { op: "not_bool", dst: 9, src: 8 },
      { op: "pc_push", condReg: 9 },
      { op: "branch_if_not", condReg: 9, targetPc: 22 },
      { op: "load_arg", dst: 3, argIndex: 3, expectedType: "utf8" },
      { op: "pc_pop" },
      {
        op: "write_tuple",
        relationId: 1,
        keyReg: 0,
        slotValues: [
          { slotId: 0, reg: 0 },
          { slotId: 1, reg: 1 },
          { slotId: 2, reg: 2 },
          { slotId: 3, reg: 3 },
        ],
        targetMaxConfId: PUBLIC_CONF_ID,
      },
      { op: "ret", src: 0 },
    ],
  };

  return {
    planHash: PROFILE_PLAN_HASH,
    patternName: "GenericProfileSpace",
    pieceCodeEpoch: 1,
    executionProfileCid: EXEC_PROFILE_CID,
    relations: [profileSchema],
    operators: [
      { kind: "scan", operatorId: "scan_profiles", relationId: 1 },
    ],
    functions: [editProfileFn],
    surfaces: [
      {
        surfaceId: "ProfileEditSurface",
        trusted: true,
        sourceOperatorId: "scan_profiles",
        htmlTemplate: '<div data-cf-slot="name"></div>',
        slotBindings: [{ holeName: "name", slotId: 1, sinkClass: "display" }],
        userInputSlots: ["name", "avatar", "bio"],
        firstScreenCompanionEdges: [],
      },
    ],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
    handlers: [
      {
        name: "editProfile",
        ssaFunctionName: "fn_edit_profile",
        ownerKeyParam: "principalDid",
        trustedSurface: {
          surfaceId: "ProfileEditSurface",
          actionId: "EditProfileAction",
        },
        params: [
          { name: "principalDid", kind: "utf8", optional: true },
          { name: "name", kind: "utf8", optional: false },
          { name: "avatar", kind: "utf8", optional: true },
          { name: "bio", kind: "utf8", optional: true },
        ],
      },
    ],
    views: [
      {
        name: "profiles",
        rootOperatorId: "scan_profiles",
        baseRelationId: 1,
        outputColumns: profileSchema.columns,
        keyLookupSlot: 0,
      },
    ],
  };
}

describe("PlanBundleRuntime", () => {
  describe("static members", () => {
    describe("create()", () => {
      it("throws when `bundle.diagnostics` contains an `error` diagnostic", async () => {
        const badBundle = makeBaseBundle({
          diagnostics: [
            {
              code: "REACTIVE_WRITE_FORBIDDEN",
              severity: "error",
              file: "bad-pattern.tsx",
              line: 12,
              message: "computed callback performs reactive write",
            },
          ],
        });

        await expect(
          PlanBundleRuntime.create({ bundle: badBundle }),
        ).rejects.toThrow("REACTIVE_WRITE_FORBIDDEN");
      });

      it("throws when `bundle.legacyNodes` is non-empty under `strictWasmIsolation: true` and succeeds when `false`", async () => {
        const legacyBundle = makeBaseBundle({
          legacyNodes: [
            {
              nodeId: "legacy_cb_1",
              sourceLocation: "legacy.tsx:44",
              reason: "dynamic-eval",
              inputRelations: [],
              outputRelations: [],
            },
          ],
        });

        await expect(
          PlanBundleRuntime.create({ bundle: legacyBundle }),
        ).rejects.toThrow("strictWasmIsolation");

        const relaxed = await PlanBundleRuntime.create({
          bundle: legacyBundle,
          strictWasmIsolation: false,
        });
        try {
          expect(relaxed.planHash).toBe(TEST_PLAN_HASH);
        } finally {
          relaxed.close();
        }
      });

      it("throws when any `TypedSsaFunction` fails Rust WASM `PlanVerifier` checks", async () => {
        const invalidFn: TypedSsaFunction = {
          name: "fn_bad_register",
          role: "handler",
          paramTypes: ["i64"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "i64" },
            // Type mismatch: `ret` returns `i64` register for `utf8` returnType.
            { op: "ret", src: 0 },
          ],
        };

        const badBundle = makeBaseBundle({
          functions: [invalidFn],
        });

        await expect(
          PlanBundleRuntime.create({ bundle: badBundle }),
        ).rejects.toThrow("WASM PlanVerifier rejected TypedSsaFunction");
      });
    });
  });

  describe("instance members", () => {
    describe("dispatchHandler()", () => {
      it("executes `mint_cap`, `tuple_exists`, `read_tuple`, `write_tuple`, `delete_tuple`, and unforgeable system bindings in WASM", async () => {
        const itemSchema: RelationSchema = {
          relationId: 10,
          descriptorId: 1,
          name: "items",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "id", "utf8"),
            col(1, "cap", "cap"),
            col(2, "authorDid", "utf8"),
            col(3, "title", "utf8"),
            col(4, "score", "i64"),
            col(5, "updatedIso", "utf8"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
          stampAuthoredByCaller: true,
        };

        const createItemFn: TypedSsaFunction = {
          name: "fn_create_item",
          role: "handler",
          paramTypes: ["utf8", "utf8", "utf8", "i64", "utf8"],
          returnType: "cap_read",
          registerCount: 8,
          maxFuel: 200,
          declaredReadRelations: [],
          declaredWriteRelations: [10],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" }, // callerDid
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" }, // spaceDid
            { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" }, // title
            { op: "load_arg", dst: 3, argIndex: 3, expectedType: "i64" }, // score
            { op: "load_arg", dst: 4, argIndex: 4, expectedType: "utf8" }, // nowIso
            {
              op: "mint_cap",
              dst: 5,
              targetSpaceReg: 1,
              domainTag: "item",
              right: "read",
            },
            { op: "cap_handle_id", dst: 6, src: 5 },
            {
              op: "write_tuple",
              relationId: 10,
              keyReg: 6,
              slotValues: [
                { slotId: 0, reg: 6 },
                { slotId: 1, reg: 5 },
                { slotId: 2, reg: 0 },
                { slotId: 3, reg: 2 },
                { slotId: 4, reg: 3 },
                { slotId: 5, reg: 4 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 5 },
          ],
        };

        const bumpScoreFn: TypedSsaFunction = {
          name: "fn_bump_score",
          role: "handler",
          paramTypes: ["utf8", "i64", "utf8"],
          returnType: "i64",
          registerCount: 12,
          maxFuel: 250,
          declaredReadRelations: [10],
          declaredWriteRelations: [10],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "i64" },
            { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
            { op: "tuple_exists", dst: 3, relationId: 10, keyReg: 0 },
            {
              op: "assert_true",
              condReg: 3,
              errorCode: "ITEM_NOT_FOUND",
              message: "target item does not exist",
            },
            { op: "read_tuple", dst: 4, relationId: 10, keyReg: 0 },
            {
              op: "tuple_get",
              dst: 5,
              tupleReg: 4,
              slotId: 1,
              expectedType: "cap_read",
            },
            {
              op: "tuple_get",
              dst: 6,
              tupleReg: 4,
              slotId: 2,
              expectedType: "utf8",
            },
            {
              op: "tuple_get",
              dst: 7,
              tupleReg: 4,
              slotId: 3,
              expectedType: "utf8",
            },
            {
              op: "tuple_get",
              dst: 8,
              tupleReg: 4,
              slotId: 4,
              expectedType: "i64",
            },
            { op: "add_i64", dst: 9, lhs: 8, rhs: 1 },
            { op: "const_i64", dst: 10, value: 0n },
            { op: "le_i64", dst: 11, lhs: 10, rhs: 9 },
            {
              op: "assert_true",
              condReg: 11,
              errorCode: "NEGATIVE_SCORE",
              message: "score cannot go below zero",
            },
            {
              op: "write_tuple",
              relationId: 10,
              keyReg: 0,
              slotValues: [
                { slotId: 0, reg: 0 },
                { slotId: 1, reg: 5 },
                { slotId: 2, reg: 6 },
                { slotId: 3, reg: 7 },
                { slotId: 4, reg: 9 },
                { slotId: 5, reg: 2 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 9 },
          ],
        };

        const deleteItemFn: TypedSsaFunction = {
          name: "fn_delete_item",
          role: "handler",
          paramTypes: ["utf8"],
          returnType: "bool",
          registerCount: 3,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [10],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            {
              op: "delete_tuple",
              relationId: 10,
              keyReg: 0,
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "const_bool", dst: 1, value: true },
            { op: "ret", src: 1 },
          ],
        };

        const bundle = makeBaseBundle({
          relations: [itemSchema],
          functions: [createItemFn, bumpScoreFn, deleteItemFn],
          handlers: [
            {
              name: "createItem",
              ssaFunctionName: "fn_create_item",
              params: [
                {
                  name: "callerDid",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "callerDid",
                },
                {
                  name: "spaceDid",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "spaceDid",
                },
                { name: "title", kind: "utf8", optional: false },
                { name: "score", kind: "i64", optional: false },
                {
                  name: "nowIso",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "nowIso",
                },
              ],
            },
            {
              name: "bumpScore",
              ssaFunctionName: "fn_bump_score",
              authoredByTupleChecks: [{ relationId: 10, keyParam: "itemId" }],
              params: [
                { name: "itemId", kind: "utf8", optional: false },
                { name: "delta", kind: "i64", optional: false },
                {
                  name: "nowIso",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "nowIso",
                },
              ],
            },
            {
              name: "deleteItem",
              ssaFunctionName: "fn_delete_item",
              authoredByTupleChecks: [{ relationId: 10, keyParam: "itemId" }],
              params: [{ name: "itemId", kind: "utf8", optional: false }],
            },
          ],
        });

        const runtime = await PlanBundleRuntime.create({
          bundle,
          spaceDid: "did:key:space:items-test",
          nowMs: 1_700_000_000_000,
        });
        try {
          // Attempt to spoof system bindings `callerDid` and `spaceDid` in `args`.
          const createRes = runtime.dispatchHandler("createItem", {
            callerDid: ALICE_DID,
            eventId: "ev-create-1",
            args: {
              callerDid: BOB_DID,
              spaceDid: "did:key:space:spoofed",
              title: "First Item",
              score: 10n,
            },
          });

          expect(createRes.ok).toBe(true);
          expect(createRes.fuelUsed).toBeGreaterThan(0);
          expect(createRes.wasmExecUs).toBeGreaterThan(0);
          expect(createRes.committedSeq).toBe(1);
          expect(isCapabilityRef(createRes.returnValue)).toBe(true);
          if (!isCapabilityRef(createRes.returnValue)) {
            throw new Error("Expected CapabilityRef return value");
          }

          const itemId = createRes.returnValue.handleId;
          expect(itemId.startsWith("of:fid1:")).toBe(true);
          expect(createRes.returnValue.targetSpaceDid).toBe(
            "did:key:space:items-test",
          );

          const stored = runtime.getProjectedTuple("items", itemId, {
            viewerDid: ALICE_DID,
          });
          expect(stored?.record.authorDid).toBe(ALICE_DID);
          expect(stored?.record.title).toBe("First Item");
          expect(stored?.record.score).toBe(10n);
          expect(runtime.authoredPrincipalOf("items", itemId)).toBe(ALICE_DID);

          // On-demand `tupleResolver` point lookup inside WASM `read_tuple`.
          const counters = createWorkCounters();
          const bumpRes = runtime.dispatchHandler("bumpScore", {
            callerDid: ALICE_DID,
            args: { itemId, delta: 5n },
            nowMs: 1_700_000_005_000,
            counters,
          });
          expect(bumpRes.returnValue).toBe(15n);
          expect(bumpRes.committedSeq).toBe(2);

          // `assert_true` failure inside WASM rolls back with 0 WAL writes.
          const headBeforeFault = runtime.tupleStore.headSeq();
          expect(() =>
            runtime.dispatchHandler("bumpScore", {
              callerDid: ALICE_DID,
              args: { itemId, delta: -100n },
            })
          ).toThrow("NEGATIVE_SCORE");
          expect(runtime.tupleStore.headSeq()).toBe(headBeforeFault);
          expect(
            runtime.getProjectedTuple("items", itemId)?.record.score,
          ).toBe(15n);

          // Non-author deletion under `authoredByTupleChecks` fails closed.
          expect(() =>
            runtime.dispatchHandler("deleteItem", {
              callerDid: BOB_DID,
              args: { itemId },
            })
          ).toThrow("CFC_AUTHORSHIP_VIOLATION");
          expect(runtime.getProjectedTuple("items", itemId)).toBeDefined();

          // Author deletion retracts the row cleanly.
          const delRes = runtime.dispatchHandler("deleteItem", {
            callerDid: ALICE_DID,
            args: { itemId },
          });
          expect(delRes.returnValue).toBe(true);
          expect(runtime.getProjectedTuple("items", itemId)).toBeUndefined();
        } finally {
          runtime.close();
        }
      });

      it("enforces `<TrustedSurface>` attestation and rejects bypass, mismatch, chrome tampering, and nonce replay", async () => {
        const runtime = await PlanBundleRuntime.create({
          bundle: buildProfileBundle(),
          nowMs: 1_700_000_000_000,
        });
        try {
          const okRes = runtime.dispatchHandler("editProfile", {
            callerDid: ALICE_DID,
            args: {
              name: "Alice Chen",
              avatar: "🦊",
              bio: "Systems Engineer",
            },
            gestureOverride: { gestureNonce: "nonce-unique-1" },
          });
          expect(okRes.ok).toBe(true);

          // 1. Bypass fails closed with TrustedSurfacePolicyError.
          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Tampered" },
              gestureOverride: { bypassTrustedSurface: true },
            })
          ).toThrow(TrustedSurfacePolicyError);

          // 2. Mismatched surfaceId / actionId / planHash fails with TrustedSurfacePolicyError.
          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Tampered" },
              gestureOverride: { surfaceId: "WrongSurface" },
            })
          ).toThrow(TrustedSurfacePolicyError);

          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Tampered" },
              gestureOverride: { actionId: "WrongAction" },
            })
          ).toThrow(TrustedSurfacePolicyError);

          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Tampered" },
              gestureOverride: {
                planHash:
                  "blake3:9999999999999999999999999999999999999999999999999999999999999999",
              },
            })
          ).toThrow(TrustedSurfacePolicyError);

          // 3. Low dwellMs, containsIframe, and opacity !== 1 fail with TrustedSurfaceIntegrityError.
          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Tampered" },
              gestureOverride: { visualState: { dwellMs: 50 } },
            })
          ).toThrow(TrustedSurfaceIntegrityError);

          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Tampered" },
              gestureOverride: { containsIframe: true },
            })
          ).toThrow(TrustedSurfaceIntegrityError);

          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Tampered" },
              gestureOverride: { visualState: { opacity: 0.5 } },
            })
          ).toThrow(TrustedSurfaceIntegrityError);

          // 4. Replaying a consumed single-use gestureNonce fails with DuplicateGestureConsumptionError.
          expect(() =>
            runtime.dispatchHandler("editProfile", {
              callerDid: ALICE_DID,
              args: { name: "Replay Attempt" },
              gestureOverride: { gestureNonce: "nonce-unique-1" },
            })
          ).toThrow(DuplicateGestureConsumptionError);

          // Original profile state remains untouched after all rejected attempts.
          expect(
            runtime.getProjectedTuple("profiles", ALICE_DID)?.record.name,
          ).toBe("Alice Chen");
        } finally {
          runtime.close();
        }
      });

      it("enforces `bundle.confClasses`, `requiredClearanceConfId`, `requiredIntegFloor`, `caller_has_clearance`, clearance-filtered `relation_keys`, `tuple_author_did`, and `foreignSource` read-only protection", async () => {
        const profileRuntime = await PlanBundleRuntime.create({
          bundle: buildProfileBundle(),
          spaceDid: "did:key:space:profiles-wish",
        });

        const recordsSchema: RelationSchema = {
          relationId: 1,
          descriptorId: 1,
          name: "records",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [col(0, "id", "utf8"), col(1, "body", "utf8")],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: 1,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
          stampAuthoredByCaller: true,
        };

        const badgesSchema: RelationSchema = {
          relationId: 2,
          descriptorId: 1,
          name: "badges",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [col(0, "principalDid", "utf8"), col(1, "badge", "utf8")],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
        };

        const wishedProfilesSchema: RelationSchema = {
          relationId: 3,
          descriptorId: 1,
          name: "wishedProfiles",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "principalDid", "utf8"),
            col(1, "name", "utf8"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: [],
          foreignSource: {
            spaceAlias: "profile",
            viewName: "profiles",
          },
        };

        const adminWriteFn: TypedSsaFunction = {
          name: "fn_admin_write",
          role: "handler",
          paramTypes: ["utf8", "utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [1],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 0,
              slotValues: [
                { slotId: 0, reg: 0 },
                { slotId: 1, reg: 1 },
              ],
              targetMaxConfId: 1,
            },
            { op: "ret", src: 1 },
          ],
        };

        const mintBadgeFn: TypedSsaFunction = {
          name: "fn_mint_badge",
          role: "handler",
          paramTypes: ["utf8", "utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [2],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
            {
              op: "write_tuple",
              relationId: 2,
              keyReg: 0,
              slotValues: [
                { slotId: 0, reg: 0 },
                { slotId: 1, reg: 1 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 1 },
          ],
        };

        const checkClearanceAndScanFn: TypedSsaFunction = {
          name: "fn_check_clearance_and_scan",
          role: "handler",
          paramTypes: ["utf8"],
          returnType: "utf8",
          registerCount: 6,
          maxFuel: 200,
          declaredReadRelations: [1],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "caller_has_clearance", dst: 1, confId: 1 },
            { op: "const_utf8", dst: 2, value: "cleared:" },
            { op: "const_utf8", dst: 3, value: "public:" },
            {
              op: "select",
              dst: 4,
              condReg: 1,
              whenTrueReg: 2,
              whenFalseReg: 3,
            },
            {
              op: "relation_keys",
              dst: 5,
              relationId: 1,
              prefixReg: 0,
              limit: 10,
            },
            { op: "str_concat", dst: 5, lhs: 4, rhs: 5 },
            { op: "ret", src: 5 },
          ],
        };

        const inspectAuthorsAndWishFn: TypedSsaFunction = {
          name: "fn_inspect_authors_and_wish",
          role: "handler",
          paramTypes: ["utf8", "utf8"],
          returnType: "utf8",
          registerCount: 9,
          maxFuel: 250,
          declaredReadRelations: [1, 3],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" }, // recordKey
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" }, // profileKey
            { op: "tuple_author_did", dst: 2, relationId: 1, keyReg: 0 },
            { op: "tuple_exists", dst: 3, relationId: 3, keyReg: 1 },
            {
              op: "assert_true",
              condReg: 3,
              errorCode: "PROFILE_MISSING",
              message: "caller lacks wished profile",
            },
            { op: "tuple_author_did", dst: 4, relationId: 3, keyReg: 1 },
            { op: "const_utf8", dst: 5, value: "|" },
            { op: "const_utf8", dst: 6, value: "" },
            {
              op: "relation_keys",
              dst: 7,
              relationId: 3,
              prefixReg: 6,
              limit: 10,
            },
            { op: "str_concat", dst: 8, lhs: 2, rhs: 5 },
            { op: "str_concat", dst: 8, lhs: 8, rhs: 4 },
            { op: "str_concat", dst: 8, lhs: 8, rhs: 5 },
            { op: "str_concat", dst: 8, lhs: 8, rhs: 7 },
            { op: "ret", src: 8 },
          ],
        };

        const illegalForeignWriteFn: TypedSsaFunction = {
          name: "fn_illegal_foreign_write",
          role: "handler",
          paramTypes: ["utf8", "utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [3],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
            {
              op: "write_tuple",
              relationId: 3,
              keyReg: 0,
              slotValues: [
                { slotId: 0, reg: 0 },
                { slotId: 1, reg: 1 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 0 },
          ],
        };

        const bundle = makeBaseBundle({
          patternName: "DeclarativePrimitivesSpace",
          confClasses: [
            { id: 1, atoms: ["team-eng"] },
            { id: 2, atoms: ["ops-admin"] },
          ],
          wishBindings: [{ alias: "profile", query: "#profile" }],
          relations: [recordsSchema, badgesSchema, wishedProfilesSchema],
          functions: [
            adminWriteFn,
            mintBadgeFn,
            checkClearanceAndScanFn,
            inspectAuthorsAndWishFn,
            illegalForeignWriteFn,
          ],
          handlers: [
            {
              name: "adminWrite",
              ssaFunctionName: "fn_admin_write",
              requiredClearanceConfId: 2,
              params: [
                { name: "id", kind: "utf8", optional: false },
                { name: "body", kind: "utf8", optional: false },
              ],
            },
            {
              name: "mintVerifiedBadge",
              ssaFunctionName: "fn_mint_badge",
              requiredIntegFloor: ["cfc-loom-verified-external-identity"],
              params: [
                { name: "principalDid", kind: "utf8", optional: false },
                { name: "badge", kind: "utf8", optional: false },
              ],
            },
            {
              name: "scanByPrefix",
              ssaFunctionName: "fn_check_clearance_and_scan",
              params: [{ name: "prefix", kind: "utf8", optional: false }],
            },
            {
              name: "inspectAuthorsAndWish",
              ssaFunctionName: "fn_inspect_authors_and_wish",
              params: [
                { name: "recordKey", kind: "utf8", optional: false },
                {
                  name: "callerDid",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "callerDid",
                },
              ],
            },
            {
              name: "illegalForeignWrite",
              ssaFunctionName: "fn_illegal_foreign_write",
              params: [
                { name: "principalDid", kind: "utf8", optional: false },
                { name: "name", kind: "utf8", optional: false },
              ],
            },
          ],
        });

        const runtime = await PlanBundleRuntime.create({
          bundle,
          companionSpaces: { profile: profileRuntime },
        });

        try {
          // `ownerKeyParam` on profile space: Bob cannot overwrite Alice's profile.
          expect(() =>
            profileRuntime.dispatchHandler("editProfile", {
              callerDid: BOB_DID,
              args: { principalDid: ALICE_DID, name: "Spoofed Alice" },
            })
          ).toThrow("CFC_OWNER_PROTECTED_WRITE");

          // Alice registers her verified profile; Bob has none.
          profileRuntime.dispatchHandler("editProfile", {
            callerDid: ALICE_DID,
            args: { name: "Alice Chen", avatar: "🦊" },
          });

          // `requiredClearanceConfId: 2` (`ops-admin`): Bob without clearance is denied.
          expect(() =>
            runtime.dispatchHandler("adminWrite", {
              callerDid: BOB_DID,
              args: { id: "rec-admin", body: "Unauthorized" },
            })
          ).toThrow("CFC_CLEARANCE_DENIED");

          // Alice with `["ops-admin", "team-eng"]` succeeds.
          const adminRes = runtime.dispatchHandler("adminWrite", {
            callerDid: ALICE_DID,
            callerClearanceAtoms: ["ops-admin", "team-eng"],
            args: { id: "rec-admin", body: "Approved Policy" },
          });
          expect(adminRes.returnValue).toBe("Approved Policy");

          // `requiredIntegFloor`: requires attested external-identity integrity atom.
          expect(() =>
            runtime.dispatchHandler("mintVerifiedBadge", {
              callerDid: ALICE_DID,
              args: { principalDid: ALICE_DID, badge: "gh:alice" },
            })
          ).toThrow("CFC_INTEGRITY_FLOOR_UNMET");

          expect(
            runtime.dispatchHandler("mintVerifiedBadge", {
              callerDid: VERIFIER_DID,
              callerIntegAtoms: ["cfc-loom-verified-external-identity"],
              args: { principalDid: ALICE_DID, badge: "gh:alice" },
            }).returnValue,
          ).toBe("gh:alice");

          // Seed public and `team-eng` (`confId: 1`) records with prefix `"rec-"`.
          // Notice `records` has `sharedPartitionMaxExistenceConfId: 1`, so only
          // explicitly public rows (`declaredConfId: 0`) vs `confId: 1` rows differ:
          // let's also commit a row without `issuerDid` in `encodedBytes` to verify
          // `#hydrateTupleIssuerDid` derives `authored-by` from `integTable`!
          runtime.seedTuples([
            {
              relation: "records",
              primaryKey: "rec-secret-b",
              values: ["rec-secret-b", "Team Secret B"],
              actorDid: BOB_DID,
              confId: 1,
            },
            {
              relation: "records",
              primaryKey: "other-key",
              values: ["other-key", "Unmatched Prefix"],
              actorDid: ALICE_DID,
              confId: 1,
            },
          ]);

          // Insert a raw tuple lacking `issuerDid` in its `CFT1` header while carrying
          // `derivedIntegId` for `CHARLIE_DID` in `cfcEngine.integTable`.
          const charlieIntegId = runtime.cfcEngine.integTable.internRecord({
            valueBound: [{ kind: "authored-by", subject: CHARLIE_DID }],
          });
          const publicHeader = {
            declaredConfId: PUBLIC_CONF_ID,
            declaredIntegId: charlieIntegId,
            derivedConfId: PUBLIC_CONF_ID,
            derivedIntegId: charlieIntegId,
            shapeConfId: PUBLIC_CONF_ID,
            linkCarriedConfId: PUBLIC_CONF_ID,
          };
          const rawNoIssuer = {
            relationId: 1,
            descriptorId: 1,
            primaryKey: "rec-public-a",
            createdSeq: 10,
            opIdx: 0,
            updatedSeq: 10,
            header: publicHeader,
            slots: [
              {
                slotId: 0,
                confId: PUBLIC_CONF_ID,
                integId: charlieIntegId,
                lastSlotWriteSeq: 10,
              },
              {
                slotId: 1,
                confId: PUBLIC_CONF_ID,
                integId: charlieIntegId,
                lastSlotWriteSeq: 10,
              },
            ],
            values: ["rec-public-a", "Public Announcement"],
          };
          runtime.tupleStore.commitWave({
            eventId: "ev-raw-no-issuer",
            actorDid: CHARLIE_DID,
            timeSec: 1_700_000_000,
            partition: { kind: "space" },
            deltas: [
              {
                relationId: 1,
                tuple: {
                  ...rawNoIssuer,
                  encodedBytes: encodeBinaryTuple(
                    rawNoIssuer,
                    recordsSchema.columns,
                  ),
                },
                weight: 1,
              },
            ],
            stagedOutboxIntents: [],
          });

          // Uncleared caller Charlie sees `caller_has_clearance(1) === false` and
          // `relation_keys` ONLY enumerates `"rec-public-a"` (confidential rows withheld!).
          const unclearedCounters = createWorkCounters();
          const unclearedScan = runtime.dispatchHandler("scanByPrefix", {
            callerDid: CHARLIE_DID,
            args: { prefix: "rec-" },
            counters: unclearedCounters,
          });
          expect(unclearedScan.returnValue).toBe("public:rec-public-a");
          expect(unclearedCounters.indexSeeks).toBeGreaterThanOrEqual(1);

          // Cleared caller Alice (`["team-eng"]`) sees `caller_has_clearance(1) === true`
          // and `relation_keys` enumerates all UTF-8 sorted `"rec-*"` keys!
          const clearedScan = runtime.dispatchHandler("scanByPrefix", {
            callerDid: ALICE_DID,
            callerClearanceAtoms: ["team-eng"],
            args: { prefix: "rec-" },
          });
          expect(clearedScan.returnValue).toBe(
            "cleared:rec-admin\nrec-public-a\nrec-secret-b",
          );

          // `tuple_author_did` resolves hydrated `CHARLIE_DID` on `"rec-public-a"` AND
          // `ALICE_DID` on `foreignSource` `wishedProfiles`, plus `relation_keys` on `foreignSource`.
          const authorRes = runtime.dispatchHandler("inspectAuthorsAndWish", {
            callerDid: ALICE_DID,
            args: { recordKey: "rec-public-a" },
          });
          expect(authorRes.returnValue).toBe(
            `${CHARLIE_DID}|${ALICE_DID}|${ALICE_DID}`,
          );

          // Bob lacks a `wishedProfiles` entry in the companion profile space.
          expect(() =>
            runtime.dispatchHandler("inspectAuthorsAndWish", {
              callerDid: BOB_DID,
              args: { recordKey: "rec-public-a" },
            })
          ).toThrow("PROFILE_MISSING");

          // Writing to a `foreignSource` relation fails closed with `CFC_FOREIGN_WRITE_FORBIDDEN`.
          const seqBeforeForeignWrite = runtime.tupleStore.headSeq();
          expect(() =>
            runtime.dispatchHandler("illegalForeignWrite", {
              callerDid: ALICE_DID,
              args: { principalDid: ALICE_DID, name: "Overwrite Foreign" },
            })
          ).toThrow("CFC_FOREIGN_WRITE_FORBIDDEN");
          expect(runtime.tupleStore.headSeq()).toBe(seqBeforeForeignWrite);
        } finally {
          runtime.close();
          profileRuntime.close();
        }
      });
    });

    describe("queryView()", () => {
      it("executes WASM `filter`, `map_project` (`MakeTuple`), `top_k`, `left_join` over `foreignSource` wished relations, and `left_aspect_join` views", async () => {
        const profileRuntime = await PlanBundleRuntime.create({
          bundle: buildProfileBundle(),
          spaceDid: "did:key:space:profiles-view-test",
        });

        const topicsSchema: RelationSchema = {
          relationId: 1,
          descriptorId: 1,
          name: "topics",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "id", "utf8"),
            col(1, "cap", "cap"),
            col(2, "authorDid", "utf8"),
            col(3, "title", "utf8"),
            col(4, "status", "utf8"),
            col(5, "votes", "i64"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
          stampAuthoredByCaller: true,
        };

        const crossrefsSchema: RelationSchema = {
          relationId: 2,
          descriptorId: 1,
          name: "crossrefs",
          tableKind: "statement",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "subject", "cap"),
            col(1, "target", "cap"),
            col(2, "issuerDid", "utf8"),
            col(3, "refId", "utf8"),
            col(4, "note", "utf8"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
          statementKeyLayout: {
            subjectSlot: 0,
            targetSlot: 1,
            issuerSlot: 2,
            idSlot: 3,
            payloadSlot: 4,
          },
        };

        const wishedProfilesSchema: RelationSchema = {
          relationId: 3,
          descriptorId: 1,
          name: "wishedProfiles",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "principalDid", "utf8"),
            col(1, "name", "utf8"),
            col(2, "avatar", "utf8", true),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: [],
          foreignSource: {
            spaceAlias: "profile",
            viewName: "profiles",
          },
        };

        const projectedColumns: readonly ColumnDescriptor[] = [
          col(0, "id", "utf8"),
          col(1, "authorDid", "utf8"),
          col(2, "headline", "utf8"),
          col(3, "boostedVotes", "i64"),
        ];

        const joinedTopColumns: readonly ColumnDescriptor[] = [
          col(0, "id", "utf8"),
          col(1, "authorDid", "utf8"),
          col(2, "headline", "utf8"),
          col(3, "boostedVotes", "i64"),
          col(4, "profilePrincipalDid", "utf8", true),
          col(5, "authorName", "utf8"),
          col(6, "authorAvatar", "utf8", true),
        ];

        const filterOpenFn: TypedSsaFunction = {
          name: "fn_filter_open",
          role: "kernel",
          paramTypes: ["tuple"],
          returnType: "bool",
          registerCount: 4,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
            {
              op: "tuple_get",
              dst: 1,
              tupleReg: 0,
              slotId: 4,
              expectedType: "utf8",
            },
            { op: "const_utf8", dst: 2, value: "open" },
            { op: "eq", dst: 3, lhs: 1, rhs: 2 },
            { op: "ret", src: 3 },
          ],
        };

        const projectMakeTupleFn: TypedSsaFunction = {
          name: "fn_project_topic_summary",
          role: "kernel",
          paramTypes: ["tuple"],
          returnType: "tuple",
          registerCount: 9,
          maxFuel: 150,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
            {
              op: "tuple_get",
              dst: 1,
              tupleReg: 0,
              slotId: 0,
              expectedType: "utf8",
            },
            {
              op: "tuple_get",
              dst: 2,
              tupleReg: 0,
              slotId: 2,
              expectedType: "utf8",
            },
            {
              op: "tuple_get",
              dst: 3,
              tupleReg: 0,
              slotId: 3,
              expectedType: "utf8",
            },
            {
              op: "tuple_get",
              dst: 4,
              tupleReg: 0,
              slotId: 5,
              expectedType: "i64",
            },
            { op: "const_utf8", dst: 5, value: "[OPEN] " },
            { op: "str_concat", dst: 6, lhs: 5, rhs: 3 },
            { op: "const_i64", dst: 7, value: 100n },
            { op: "add_i64", dst: 8, lhs: 4, rhs: 7 },
            {
              op: "make_tuple",
              dst: 0,
              relationId: 1,
              keyReg: 1,
              slotValues: [
                { slotId: 0, reg: 1 },
                { slotId: 1, reg: 2 },
                { slotId: 2, reg: 6 },
                { slotId: 3, reg: 8 },
              ],
            },
            { op: "ret", src: 0 },
          ],
        };

        const addCrossrefFn: TypedSsaFunction = {
          name: "fn_add_crossref",
          role: "handler",
          paramTypes: ["cap_read", "cap_read", "utf8", "utf8", "utf8"],
          returnType: "utf8",
          registerCount: 8,
          maxFuel: 150,
          declaredReadRelations: [],
          declaredWriteRelations: [2],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "cap_read" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "cap_read" },
            { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
            { op: "load_arg", dst: 3, argIndex: 3, expectedType: "utf8" },
            { op: "load_arg", dst: 4, argIndex: 4, expectedType: "utf8" },
            {
              op: "write_tuple",
              relationId: 2,
              keyReg: 3,
              slotValues: [
                { slotId: 0, reg: 0 },
                { slotId: 1, reg: 1 },
                { slotId: 2, reg: 2 },
                { slotId: 3, reg: 3 },
                { slotId: 4, reg: 4 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 3 },
          ],
        };

        const topicsBundle = makeBaseBundle({
          patternName: "TopicsWasmIvmSpace",
          wishBindings: [{ alias: "profile", query: "#profile" }],
          relations: [topicsSchema, crossrefsSchema, wishedProfilesSchema],
          operators: [
            { kind: "scan", operatorId: "op_scan", relationId: 1 },
            { kind: "scan", operatorId: "op_scan_profiles", relationId: 3 },
            {
              kind: "filter",
              operatorId: "op_filter",
              inputId: "op_scan",
              predicateFn: "fn_filter_open",
            },
            {
              kind: "map_project",
              operatorId: "op_project",
              inputId: "op_filter",
              projectFn: "fn_project_topic_summary",
            },
            {
              kind: "left_join",
              operatorId: "op_join_author",
              leftInputId: "op_project",
              rightInputId: "op_scan_profiles",
              leftKeySlot: 1,
              rightKeySlot: 0,
              rightColumnDefaults: [null, "Anonymous", null],
            },
            {
              kind: "top_k",
              operatorId: "op_topk",
              inputId: "op_join_author",
              orderBySlot: 3,
              direction: "desc",
              limit: 2,
            },
            {
              kind: "left_aspect_join",
              operatorId: "op_backlinks",
              leftInputId: "op_scan",
              statementRelationId: 2,
              leftCapSlot: 1,
              cardinality: "many",
              acceptScope: "anySpaceMember",
              rowMode: "cleared",
            },
          ],
          functions: [filterOpenFn, projectMakeTupleFn, addCrossrefFn],
          handlers: [
            {
              name: "addCrossref",
              ssaFunctionName: "fn_add_crossref",
              params: [
                { name: "subject", kind: "cap_read", optional: false },
                { name: "target", kind: "cap_read", optional: false },
                {
                  name: "callerDid",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "callerDid",
                },
                { name: "refId", kind: "utf8", optional: false },
                { name: "note", kind: "utf8", optional: false },
              ],
            },
          ],
          views: [
            {
              name: "topOpenTopics",
              rootOperatorId: "op_topk",
              baseRelationId: 1,
              outputColumns: joinedTopColumns,
              keyLookupSlot: 0,
            },
            {
              name: "openTopicByKey",
              rootOperatorId: "op_project",
              baseRelationId: 1,
              outputColumns: projectedColumns,
              keyLookupSlot: 0,
            },
            {
              name: "topicsWithBacklinks",
              rootOperatorId: "op_backlinks",
              baseRelationId: 1,
              outputColumns: [
                ...topicsSchema.columns,
                col(6, "backlinkNotes", "utf8"),
              ],
            },
          ],
        });

        const topicsRuntime = await PlanBundleRuntime.create({
          bundle: topicsBundle,
          spaceDid: "did:key:space:topics-ivm",
          companionSpaces: { profile: profileRuntime },
        });

        try {
          // Seed Alice's profile with an unverified (Bob-authored) `avatar` slot
          // and Alice-authored `name` + `bio`, then update `name` via WASM handler.
          profileRuntime.seedTuples([
            {
              relation: "profiles",
              primaryKey: ALICE_DID,
              values: [ALICE_DID, "Alice V1", "🦹", "Compiler Engineer"],
              actorDid: ALICE_DID,
              slotAuthorDids: { 2: BOB_DID },
            },
          ]);

          // Updating `name` only (`avatar` omitted -> unchanged) preserves Bob's
          // `integId` on `avatar`, so `verifyOwnerSlotIntegrity` filters `avatar` to `null`.
          profileRuntime.dispatchHandler("editProfile", {
            callerDid: ALICE_DID,
            args: { name: "Alice Chen" },
          });
          expect(
            profileRuntime.authoredPrincipalOf("profiles", ALICE_DID, 1),
          ).toBe(ALICE_DID);
          expect(
            profileRuntime.authoredPrincipalOf("profiles", ALICE_DID, 2),
          ).toBe(BOB_DID);

          const verifiedProfiles = profileRuntime.queryView("profiles", {
            viewerDid: BOB_DID,
            verifyOwnerSlotIntegrity: true,
          });
          expect(verifiedProfiles.status).toBe("ok");
          expect(verifiedProfiles.records[0]).toEqual({
            principalDid: ALICE_DID,
            name: "Alice Chen",
            avatar: null,
            bio: "Compiler Engineer",
          });

          const cap1: CapabilityRef = {
            kind: "cap",
            right: "read",
            handleId: "topic-1",
            targetSpaceDid: topicsRuntime.spaceDid,
            linkConfId: PUBLIC_CONF_ID,
            linkIntegId: EMPTY_INTEG_ID,
          };
          const cap2 = { ...cap1, handleId: "topic-2" };
          const cap3 = { ...cap1, handleId: "topic-3" };
          const cap4 = { ...cap1, handleId: "topic-4" };
          const cap5 = { ...cap1, handleId: "topic-5" };

          topicsRuntime.seedTuples([
            {
              relation: "topics",
              primaryKey: "topic-1",
              values: ["topic-1", cap1, CHARLIE_DID, "WASM SsaVm", "open", 20n],
              actorDid: CHARLIE_DID,
            },
            {
              relation: "topics",
              primaryKey: "topic-2",
              values: [
                "topic-2",
                cap2,
                ALICE_DID,
                "Closed Item",
                "closed",
                99n,
              ],
              actorDid: ALICE_DID,
            },
            {
              relation: "topics",
              primaryKey: "topic-3",
              values: ["topic-3", cap3, ALICE_DID, "Demand IVM", "open", 50n],
              actorDid: ALICE_DID,
            },
            {
              relation: "topics",
              primaryKey: "topic-4",
              values: ["topic-4", cap4, ALICE_DID, "Tie Break", "open", 20n],
              actorDid: ALICE_DID,
            },
            {
              relation: "topics",
              primaryKey: "topic-5",
              values: ["topic-5", cap5, ALICE_DID, "Archived", "closed", 5n],
              actorDid: ALICE_DID,
            },
          ]);

          topicsRuntime.acquireViewLease("topOpenTopics");
          const topRes = topicsRuntime.queryView("topOpenTopics", {
            viewerDid: BOB_DID,
          });
          expect(topRes.status).toBe("ok");
          expect(topRes.demandState).toBe("Maintained");
          expect(topRes.records.length).toBe(2);
          // `topic-3` joins Alice's wished profile (`authorName: "Alice Chen"`, spoofed `authorAvatar: null`);
          // `topic-1` (authored by unprofiled Charlie) falls back to `left_join` default `"Anonymous"`.
          expect(topRes.records[0]).toMatchObject({
            id: "topic-3",
            headline: "[OPEN] Demand IVM",
            boostedVotes: 150n,
            authorName: "Alice Chen",
            authorAvatar: null,
          });
          expect(topRes.records[1]).toMatchObject({
            id: "topic-1",
            headline: "[OPEN] WASM SsaVm",
            boostedVotes: 120n,
            authorName: "Anonymous",
            authorAvatar: null,
          });

          // Subsequent pull with unchanged local and remote frontiers hits the `Maintained` cache.
          const cachedTopRes = topicsRuntime.queryView("topOpenTopics", {
            viewerDid: BOB_DID,
          });
          expect(cachedTopRes.frontierHit).toBe(true);

          // Keyed post-filter lookup works on non-linear `left_join -> top_k` views too.
          const keyedJoinLookup = topicsRuntime.queryView("topOpenTopics", {
            viewerDid: BOB_DID,
            lookupKey: "topic-1",
          });
          expect(keyedJoinLookup.records.map((r) => r.id)).toEqual(["topic-1"]);

          // `O(1)` Magic-Sets point lookup on `openTopicByKey`.
          const pointCounters = createWorkCounters();
          const pointRes = topicsRuntime.queryView("openTopicByKey", {
            viewerDid: BOB_DID,
            lookupKey: "topic-4",
            counters: pointCounters,
          });
          expect(pointRes.records).toEqual([
            {
              id: "topic-4",
              authorDid: ALICE_DID,
              headline: "[OPEN] Tie Break",
              boostedVotes: 120n,
            },
          ]);
          expect(pointCounters.indexSeeks).toBe(1);
          expect(pointCounters.rowsVisited).toBe(1);

          // Commit a stand-off crossref statement (`topic-3` -> `topic-1`) via `.wasm`
          // and evaluate `left_aspect_join` over `statementKeyLayout` (payloadSlot = 4).
          topicsRuntime.dispatchHandler("addCrossref", {
            callerDid: BOB_DID,
            args: {
              subject: cap3,
              target: cap1,
              refId: "xref-3-to-1",
              note: "Depends on WASM SsaVm kernel",
            },
          });

          const backlinkRes = topicsRuntime.queryView("topicsWithBacklinks", {
            viewerDid: ALICE_DID,
          });
          expect(backlinkRes.status).toBe("ok");
          const topic1Row = backlinkRes.rows.find(
            (r) => r.primaryKey === "topic-1",
          );
          const topic3Row = backlinkRes.rows.find(
            (r) => r.primaryKey === "topic-3",
          );
          expect(topic1Row?.aspectMatches?.map((m) => m.value)).toEqual([
            "Depends on WASM SsaVm kernel",
          ]);
          expect(topic1Row?.aspectMatches?.[0]?.issuerDid).toBe(BOB_DID);
          expect(topic3Row?.aspectMatches).toEqual([]);
        } finally {
          topicsRuntime.close();
          profileRuntime.close();
        }
      });

      it("evaluates parameterized views with `tzOffsetMin` IANA timezone bindings, `viewerDid`, and multi-measure `aggregate` operators", async () => {
        const winterEpochMs = Date.UTC(2026, 0, 15, 2, 30, 0);
        expect(computeTimeZoneOffsetMinutes(winterEpochMs, "UTC")).toBe(0);
        expect(
          computeTimeZoneOffsetMinutes(winterEpochMs, "Asia/Tokyo"),
        ).toBe(540);
        expect(
          computeTimeZoneOffsetMinutes(winterEpochMs, "America/Los_Angeles"),
        ).toBe(-480);
        expect(
          computeTimeZoneOffsetMinutes(winterEpochMs, "Invalid/Zone"),
        ).toBe(0);

        const eventsSchema: RelationSchema = {
          relationId: 1,
          descriptorId: 1,
          name: "events",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "eventId", "utf8"),
            col(1, "ownerDid", "utf8"),
            col(2, "epochMinUtc", "i64"),
            col(3, "points", "i64"),
            col(4, "venue", "utf8"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
        };

        // Filter events matching `viewerDid` and `points >= minPoints`.
        const filterViewerMinPointsFn: TypedSsaFunction = {
          name: "fn_filter_viewer_min_points",
          role: "kernel",
          paramTypes: ["tuple", "utf8", "i64", "i64"],
          returnType: "bool",
          registerCount: 8,
          maxFuel: 150,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" }, // viewerDid
            { op: "load_arg", dst: 2, argIndex: 3, expectedType: "i64" }, // minPoints
            {
              op: "tuple_get",
              dst: 3,
              tupleReg: 0,
              slotId: 1,
              expectedType: "utf8",
            },
            {
              op: "tuple_get",
              dst: 4,
              tupleReg: 0,
              slotId: 3,
              expectedType: "i64",
            },
            { op: "eq", dst: 5, lhs: 3, rhs: 1 },
            { op: "le_i64", dst: 6, lhs: 2, rhs: 4 },
            { op: "and_bool", dst: 7, lhs: 5, rhs: 6 },
            { op: "ret", src: 7 },
          ],
        };

        // Project `(eventId, localDayIndex, points, venue)` using `tzOffsetMin`.
        const projectLocalDayFn: TypedSsaFunction = {
          name: "fn_project_local_day",
          role: "kernel",
          paramTypes: ["tuple", "utf8", "i64", "i64"],
          returnType: "tuple",
          registerCount: 9,
          maxFuel: 150,
          declaredReadRelations: [],
          declaredWriteRelations: [],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
            { op: "load_arg", dst: 1, argIndex: 2, expectedType: "i64" }, // tzOffsetMin
            {
              op: "tuple_get",
              dst: 2,
              tupleReg: 0,
              slotId: 0,
              expectedType: "utf8",
            },
            {
              op: "tuple_get",
              dst: 3,
              tupleReg: 0,
              slotId: 2,
              expectedType: "i64",
            },
            {
              op: "tuple_get",
              dst: 4,
              tupleReg: 0,
              slotId: 3,
              expectedType: "i64",
            },
            {
              op: "tuple_get",
              dst: 5,
              tupleReg: 0,
              slotId: 4,
              expectedType: "utf8",
            },
            { op: "add_i64", dst: 6, lhs: 3, rhs: 1 },
            { op: "const_i64", dst: 7, value: 1440n },
            { op: "div_i64", dst: 8, lhs: 6, rhs: 7 },
            {
              op: "make_tuple",
              dst: 0,
              relationId: 1,
              keyReg: 2,
              slotValues: [
                { slotId: 0, reg: 2 },
                { slotId: 1, reg: 8 },
                { slotId: 2, reg: 4 },
                { slotId: 3, reg: 5 },
              ],
            },
            { op: "ret", src: 0 },
          ],
        };

        const viewParams = [
          {
            name: "viewerDid",
            kind: "utf8" as const,
            optional: false,
            systemBinding: "viewerDid" as const,
          },
          {
            name: "tzOffsetMin",
            kind: "i64" as const,
            optional: false,
            systemBinding: "tzOffsetMin" as const,
          },
          {
            name: "minPoints",
            kind: "i64" as const,
            optional: false,
          },
        ];

        const bundle = makeBaseBundle({
          patternName: "TimezoneAggregateSpace",
          relations: [eventsSchema],
          operators: [
            { kind: "scan", operatorId: "op_scan", relationId: 1 },
            {
              kind: "filter",
              operatorId: "op_filter",
              inputId: "op_scan",
              predicateFn: "fn_filter_viewer_min_points",
            },
            {
              kind: "map_project",
              operatorId: "op_day",
              inputId: "op_filter",
              projectFn: "fn_project_local_day",
            },
            {
              kind: "aggregate",
              operatorId: "op_agg",
              inputId: "op_day",
              groupBySlots: [1],
              aggKind: "count",
              measures: [
                { name: "visitCount", kind: "count" },
                { name: "totalPoints", kind: "sum_i64", valueSlot: 2 },
                { name: "minPoints", kind: "min_i64", valueSlot: 2 },
                { name: "maxPoints", kind: "max_i64", valueSlot: 2 },
                {
                  name: "venues",
                  kind: "string_agg",
                  valueSlot: 3,
                  separator: " | ",
                  distinct: true,
                },
              ],
              rowMode: "cleared",
            },
          ],
          functions: [filterViewerMinPointsFn, projectLocalDayFn],
          views: [
            {
              name: "dailyStats",
              rootOperatorId: "op_agg",
              baseRelationId: 1,
              params: viewParams,
              outputColumns: [
                col(0, "localDay", "i64"),
                col(1, "visitCount", "i64"),
                col(2, "totalPoints", "i64"),
                col(3, "minPoints", "i64"),
                col(4, "maxPoints", "i64"),
                col(5, "venues", "utf8"),
              ],
            },
          ],
        });

        const runtime = await PlanBundleRuntime.create({
          bundle,
          nowMs: winterEpochMs,
        });
        try {
          // Day 10 at 02:00 UTC (`14_520` min) and Day 10 at 20:00 UTC (`15_600` min).
          runtime.seedTuples([
            {
              relation: "events",
              primaryKey: "e1",
              values: ["e1", ALICE_DID, 14_520n, 30n, "Ramen House"],
              actorDid: ALICE_DID,
            },
            {
              relation: "events",
              primaryKey: "e2",
              values: ["e2", ALICE_DID, 15_600n, 50n, "Taco Stand"],
              actorDid: ALICE_DID,
            },
            {
              relation: "events",
              primaryKey: "e3",
              values: ["e3", ALICE_DID, 15_610n, 5n, "Low Score Cafe"],
              actorDid: ALICE_DID,
            },
            {
              relation: "events",
              primaryKey: "e4",
              values: ["e4", BOB_DID, 15_600n, 90n, "Bob Bistro"],
              actorDid: BOB_DID,
            },
          ]);

          // In UTC (`tzOffsetMin = 0`), both `e1` and `e2` fall on `localDay = 10` (`e3` < 10 filtered out; `e4` is Bob's).
          const utcStats = runtime.queryView("dailyStats", {
            viewerDid: ALICE_DID,
            timeZone: "UTC",
            params: { minPoints: 10 },
          });
          expect(utcStats.status).toBe("ok");
          expect(utcStats.records).toEqual([
            {
              localDay: 10n,
              visitCount: 2n,
              totalPoints: 80n,
              minPoints: 30n,
              maxPoints: 50n,
              venues: "Ramen House | Taco Stand",
            },
          ]);

          // In `"America/Los_Angeles"` (`tzOffsetMin = -480`), `e1` (`02:00 UTC` -> prev day `18:00 PST`)
          // shifts to `localDay = 9`, splitting into two day groups!
          const laStats = runtime.queryView("dailyStats", {
            viewerDid: ALICE_DID,
            timeZone: "America/Los_Angeles",
            params: { minPoints: 10 },
          });
          expect(laStats.status).toBe("ok");
          const sortedLa = [...laStats.records].sort(
            (a, b) => Number(a.localDay) - Number(b.localDay),
          );
          expect(sortedLa).toEqual([
            {
              localDay: 9n,
              visitCount: 1n,
              totalPoints: 30n,
              minPoints: 30n,
              maxPoints: 30n,
              venues: "Ramen House",
            },
            {
              localDay: 10n,
              visitCount: 1n,
              totalPoints: 50n,
              minPoints: 50n,
              maxPoints: 50n,
              venues: "Taco Stand",
            },
          ]);
        } finally {
          runtime.close();
        }
      });

      it("isolates `recipientPrincipalSlot` per-user `.uhot` partitions, enforces `confClasses` clearances, and hydrates integrity claims across cold SQLite restarts", async () => {
        const tempDir = await Deno.makeTempDir({
          prefix: "plan-bundle-runtime-test-",
        });
        const dbPath = join(tempDir, "space.sqlite");

        const inboxSchema: RelationSchema = {
          relationId: 1,
          descriptorId: 1,
          name: "inbox",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "offerId", "utf8"),
            col(1, "fromDid", "utf8"),
            col(2, "toDid", "utf8"),
            col(3, "title", "utf8"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
          recipientPrincipalSlot: 2,
          stampAuthoredByCaller: true,
        };

        const docsSchema: RelationSchema = {
          relationId: 2,
          descriptorId: 1,
          name: "docs",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "docId", "utf8"),
            col(1, "body", "utf8"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: 1,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
          stampAuthoredByCaller: true,
          stampRepresentsCaller: true,
        };

        const sendOfferFn: TypedSsaFunction = {
          name: "fn_send_offer",
          role: "handler",
          paramTypes: ["utf8", "utf8", "utf8", "utf8"],
          returnType: "utf8",
          registerCount: 4,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [1],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
            { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
            { op: "load_arg", dst: 3, argIndex: 3, expectedType: "utf8" },
            {
              op: "write_tuple",
              relationId: 1,
              keyReg: 0,
              slotValues: [
                { slotId: 0, reg: 0 },
                { slotId: 1, reg: 1 },
                { slotId: 2, reg: 2 },
                { slotId: 3, reg: 3 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 0 },
          ],
        };

        const bundle = makeBaseBundle({
          patternName: "IsolatedPartitionsSpace",
          confClasses: [{ id: 1, atoms: ["team-eng"] }],
          relations: [inboxSchema, docsSchema],
          operators: [
            { kind: "scan", operatorId: "scan_inbox", relationId: 1 },
            { kind: "scan", operatorId: "scan_docs", relationId: 2 },
          ],
          functions: [sendOfferFn],
          handlers: [
            {
              name: "sendOffer",
              ssaFunctionName: "fn_send_offer",
              params: [
                { name: "offerId", kind: "utf8", optional: false },
                {
                  name: "callerDid",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "callerDid",
                },
                { name: "toDid", kind: "utf8", optional: false },
                { name: "title", kind: "utf8", optional: false },
              ],
            },
          ],
          views: [
            {
              name: "myInbox",
              rootOperatorId: "scan_inbox",
              baseRelationId: 1,
              outputColumns: inboxSchema.columns,
            },
            {
              name: "teamDocs",
              rootOperatorId: "scan_docs",
              baseRelationId: 2,
              outputColumns: docsSchema.columns,
            },
          ],
        });

        const runtime1 = await PlanBundleRuntime.create({
          bundle,
          spaceDid: "did:key:space:persist-test",
          dbPath,
        });
        try {
          runtime1.dispatchHandler("sendOffer", {
            callerDid: ALICE_DID,
            args: {
              offerId: "offer-1",
              toDid: BOB_DID,
              title: "Join Workspace Room",
            },
          });
          expect(runtime1.tupleStore.headSeq()).toBe(0);
          expect(runtime1.tupleStore.userHeadSeq(BOB_DID)).toBe(1);

          expect(
            runtime1.queryView("myInbox", { viewerDid: BOB_DID }).records,
          ).toEqual([
            {
              offerId: "offer-1",
              fromDid: ALICE_DID,
              toDid: BOB_DID,
              title: "Join Workspace Room",
            },
          ]);
          expect(
            runtime1.queryView("myInbox", { viewerDid: ALICE_DID }).records,
          ).toEqual([]);
          expect(
            runtime1.queryView("myInbox", {
              viewerDid: ALICE_DID,
              includeUserPartitionDid: BOB_DID,
            }).status,
          ).toBe("refused");
          expect(() =>
            runtime1.scanProjectedRelation("inbox", {
              viewerDid: ALICE_DID,
              includeUserPartitionDid: BOB_DID,
            })
          ).toThrow("CFC_USER_PARTITION_ISOLATION");

          runtime1.seedTuples([
            {
              relation: "docs",
              primaryKey: "doc-public",
              values: ["doc-public", "Public Roadmap"],
              actorDid: ALICE_DID,
              confId: PUBLIC_CONF_ID,
            },
            {
              relation: "docs",
              primaryKey: "doc-secret",
              values: ["doc-secret", "Confidential Architecture"],
              actorDid: ALICE_DID,
              confId: 1,
            },
          ]);

          expect(
            runtime1.queryView("teamDocs", {
              viewerDid: CHARLIE_DID,
              rowMode: "fail",
            }).status,
          ).toBe("refused");

          const clearedView = runtime1.queryView("teamDocs", {
            viewerDid: ALICE_DID,
            viewerClearanceAtoms: ["team-eng"],
          });
          expect(clearedView.status).toBe("ok");
          expect(clearedView.records.map((r) => r.docId)).toEqual([
            "doc-public",
            "doc-secret",
          ]);
        } finally {
          runtime1.close();
        }

        // Reopen the same on-disk SQLite DB relying purely on declarative `bundle.confClasses`.
        const runtime2 = await PlanBundleRuntime.create({
          bundle,
          spaceDid: "did:key:space:persist-test",
          dbPath,
        });
        try {
          expect(runtime2.tupleStore.headSeq()).toBeGreaterThan(0);
          expect(runtime2.authoredPrincipalOf("docs", "doc-secret")).toBe(
            ALICE_DID,
          );
          expect(runtime2.representedPrincipalOf("docs", "doc-secret")).toBe(
            ALICE_DID,
          );
          expect(
            runtime2.queryView("myInbox", { viewerDid: BOB_DID }).records
              .length,
          ).toBe(1);
        } finally {
          runtime2.close();
          await Deno.remove(tempDir, { recursive: true });
        }
      });

      it("verifies and quarantines per-tuple WASM kernel `FuelExhausted` faults in `DemandIvmEngine`", async () => {
        const wasmEngine = await WasmCoreEngine.create();
        const store = new InMemoryTupleStore("did:key:space:wasm-ivm-direct");
        const cfc = new SplitCfcEngine();
        const ivm = new DemandIvmEngine(store, cfc, { wasmEngine });

        store.registerSchema({
          relationId: 1,
          descriptorId: 1,
          name: "numbers",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [col(0, "id", "utf8"), col(1, "n", "i64")],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
        });

        // WASM verifier rejects malformed kernel at `registerView` time.
        expect(() =>
          ivm.registerView({
            viewId: "bad_wasm_view",
            planHash: TEST_PLAN_HASH,
            rootOperatorId: "op_f",
            operators: [
              { kind: "scan", operatorId: "op_s", relationId: 1 },
              {
                kind: "filter",
                operatorId: "op_f",
                inputId: "op_s",
                predicateFn: "bad_fn",
              },
            ],
            functions: [
              {
                name: "bad_fn",
                role: "kernel",
                paramTypes: ["tuple"],
                returnType: "bool",
                registerCount: 2,
                maxFuel: 10,
                declaredReadRelations: [],
                declaredWriteRelations: [],
                instructions: [
                  { op: "const_i64", dst: 0, value: 1n },
                  { op: "ret", src: 0 },
                ],
              },
            ],
          })
        ).toThrow("Invalid TypedSsaFunction");

        // Tight 2-instruction fuel budget causes `FuelExhausted` quarantine in WASM.
        ivm.registerView({
          viewId: "fuel_quarantine_view",
          planHash: TEST_PLAN_HASH,
          rootOperatorId: "op_f",
          operators: [
            { kind: "scan", operatorId: "op_s", relationId: 1 },
            {
              kind: "filter",
              operatorId: "op_f",
              inputId: "op_s",
              predicateFn: "low_fuel_fn",
            },
          ],
          functions: [
            {
              name: "low_fuel_fn",
              role: "kernel",
              paramTypes: ["tuple"],
              returnType: "bool",
              registerCount: 4,
              maxFuel: 2,
              declaredReadRelations: [],
              declaredWriteRelations: [],
              instructions: [
                { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
                {
                  op: "tuple_get",
                  dst: 1,
                  tupleReg: 0,
                  slotId: 1,
                  expectedType: "i64",
                },
                { op: "const_i64", dst: 2, value: 0n },
                { op: "lt_i64", dst: 3, lhs: 2, rhs: 1 },
                { op: "ret", src: 3 },
              ],
            },
          ],
        });

        const runtimeForSeed = await PlanBundleRuntime.create({
          bundle: makeBaseBundle({
            relations: [
              {
                relationId: 1,
                descriptorId: 1,
                name: "numbers",
                tableKind: "relation",
                primaryKeyFieldUids: [1],
                columns: [col(0, "id", "utf8"), col(1, "n", "i64")],
                skipPolicy: "audited",
                sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
                announcedAcrossSpaces: false,
                writeAuthorizedPrincipals: ["*"],
              },
            ],
          }),
          wasmEngine,
          cfcEngine: cfc,
        });
        let sampleTuple;
        try {
          runtimeForSeed.seedTuples([
            { relation: "numbers", primaryKey: "k1", values: ["k1", 42n] },
          ]);
          sampleTuple = runtimeForSeed.tupleStore.getTuple(1, "k1")!;
        } finally {
          runtimeForSeed.close();
        }

        ivm.commitWave({
          eventId: "ev-q-1",
          actorDid: ALICE_DID,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: [{ relationId: 1, tuple: sampleTuple, weight: 1 }],
          stagedOutboxIntents: [],
        });

        const pull = ivm.pull("fuel_quarantine_view", {
          actorContext: {
            viewerPrincipal: ALICE_DID,
            trustsFlowPrecisionVerifier: true,
            viewerEpoch: 1,
            policyEpoch: 1,
            grantEpoch: 1,
            nowSec: 1000,
          },
        });
        expect(pull.status).toBe("ok");
        expect(pull.rows).toEqual([]);
        expect(pull.quarantinedRows).toEqual([
          {
            operatorId: "op_f",
            primaryKey: "k1",
            confId: PUBLIC_CONF_ID,
            faultCode: "FuelExhausted",
            message: expect.any(String),
          },
        ]);
      });

      it("invalidates views whose WASM filter kernel reads an indirect relation (`RoomMembers`) when the scanned relation (`Rooms`) has zero delta rows", async () => {
        const source = `
          import {
            defineHandler,
            defineRelation,
            defineView,
            scan,
          } from "../src/stdlib/pattern-dsl.ts";

          const Rooms = defineRelation("rooms", {
            relationId: 1,
            primaryKey: "roomId",
            skipPolicy: "audited",
            writeAuthorizedPrincipals: ["*"],
            columns: {
              roomId: "utf8",
              title: "utf8",
              isJoinable: "bool",
            },
          });

          const RoomMembers = defineRelation("roomMembers", {
            relationId: 2,
            primaryKey: "memberKey",
            skipPolicy: "audited",
            writeAuthorizedPrincipals: ["*"],
            columns: {
              memberKey: "utf8",
              roomId: "utf8",
              memberDid: "utf8",
            },
          });

          export const createRoom = defineHandler(
            "createRoom",
            {
              params: [
                { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
                { name: "roomId", kind: "utf8" },
                { name: "title", kind: "utf8" },
                { name: "isJoinable", kind: "bool" },
              ],
              returnType: "utf8",
            },
            ({ callerDid, roomId, title, isJoinable }) => {
              Rooms.set(roomId, { roomId, title, isJoinable });
              const key = roomId + ":" + callerDid;
              RoomMembers.set(key, {
                memberKey: key,
                roomId,
                memberDid: callerDid,
              });
              return roomId;
            },
          );

          export const addMember = defineHandler(
            "addMember",
            {
              params: [
                { name: "roomId", kind: "utf8" },
                { name: "memberDid", kind: "utf8" },
              ],
              returnType: "utf8",
            },
            ({ roomId, memberDid }) => {
              const key = roomId + ":" + memberDid;
              RoomMembers.set(key, {
                memberKey: key,
                roomId,
                memberDid,
              });
              return key;
            },
          );

          export const visibleRooms = defineView(
            "visibleRooms",
            {
              params: [
                { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
              ],
            },
            (env) =>
              scan(Rooms)
                .filter((r) =>
                  r.isJoinable || RoomMembers.has(r.roomId + ":" + env.viewerDid)
                )
                .topK("roomId", "asc", 20),
          );
        `;

        const bundle = compilePatternSource({
          file: "patterns/indirect-read-room.ts",
          sourceText: source,
        });
        const runtime = await PlanBundleRuntime.create({ bundle });
        try {
          runtime.acquireViewLease("visibleRooms");
          runtime.dispatchHandler("createRoom", {
            callerDid: ALICE_DID,
            args: {
              roomId: "room-secret",
              title: "Invite-Only Ops",
              isJoinable: false,
            },
          });

          const bobBefore = runtime.queryView("visibleRooms", {
            viewerDid: BOB_DID,
          });
          expect(bobBefore.status).toBe("ok");
          expect(bobBefore.records).toEqual([]);

          // Mutate ONLY `RoomMembers` (`Rooms` receives zero deltas at seq = 2).
          runtime.dispatchHandler("addMember", {
            callerDid: ALICE_DID,
            args: { roomId: "room-secret", memberDid: BOB_DID },
          });

          const bobAfter = runtime.queryView("visibleRooms", {
            viewerDid: BOB_DID,
          });
          expect(bobAfter.status).toBe("ok");
          expect(bobAfter.records.map((r) => r.roomId)).toEqual([
            "room-secret",
          ]);
        } finally {
          runtime.close();
        }
      });

      it("persists monotonic event nonces and dynamically joined `ConfClassId` catalogs across SQLite restarts", async () => {
        const source = `
          import {
            capHandleId,
            defineConfClass,
            defineHandler,
            defineRelation,
            defineView,
            mintCap,
            scan,
          } from "../src/stdlib/pattern-dsl.ts";

          export const CONF_ALPHA = defineConfClass(1, ["team:alpha"]);
          export const CONF_BETA = defineConfClass(2, ["team:beta"]);

          const Items = defineRelation("items", {
            relationId: 1,
            primaryKey: "itemId",
            skipPolicy: "audited",
            writeAuthorizedPrincipals: ["*"],
            columns: {
              itemId: "utf8",
              title: "utf8",
            },
          });

          const AlphaGate = defineRelation("alphaGate", {
            relationId: 2,
            primaryKey: "k",
            skipPolicy: "audited",
            sharedPartitionMaxExistenceConfId: 0,
            writeAuthorizedPrincipals: ["*"],
            columns: {
              k: "utf8",
              secretA: { kind: "utf8", declaredConfId: CONF_ALPHA },
            },
          });

          const BetaGate = defineRelation("betaGate", {
            relationId: 3,
            primaryKey: "k",
            skipPolicy: "audited",
            sharedPartitionMaxExistenceConfId: 0,
            writeAuthorizedPrincipals: ["*"],
            columns: {
              k: "utf8",
              secretB: { kind: "utf8", declaredConfId: CONF_BETA },
            },
          });

          const Combined = defineRelation("combined", {
            relationId: 4,
            primaryKey: "docId",
            skipPolicy: "audited",
            recipientColumn: "recipient",
            writeAuthorizedPrincipals: ["*"],
            columns: {
              docId: "utf8",
              recipient: "utf8",
              mergedSecret: "utf8",
            },
          });

          export const createMintedItem = defineHandler(
            "createMintedItem",
            {
              params: [
                { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
                { name: "title", kind: "utf8" },
              ],
              returnType: "utf8",
            },
            ({ spaceDid, title }) => {
              const id = capHandleId(mintCap(spaceDid, "topic-entity", "read"));
              Items.set(id, { itemId: id, title });
              return id;
            },
          );

          export const writeJoinedSecret = defineHandler(
            "writeJoinedSecret",
            {
              params: [
                { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
                { name: "docId", kind: "utf8" },
              ],
              returnType: "utf8",
            },
            ({ callerDid, docId }) => {
              const a = AlphaGate.get("g1").secretA;
              const b = BetaGate.get("g1").secretB;
              const joined = a + "+" + b;
              Combined.set(docId, {
                docId,
                recipient: callerDid,
                mergedSecret: joined,
              });
              return docId;
            },
          );

          export const allItems = defineView("allItems", scan(Items));
          export const allCombined = defineView("allCombined", scan(Combined));
        `;

        const bundle = compilePatternSource({
          file: "patterns/restart-persistence.ts",
          sourceText: source,
        });
        const tempDir = await Deno.makeTempDir({
          prefix: "cf-restart-persist-",
        });
        const dbPath = join(tempDir, "space.sqlite");

        try {
          let id1 = "";
          const rt1 = await PlanBundleRuntime.create({
            bundle,
            spaceDid: "did:key:space:restart-test",
            dbPath,
          });
          try {
            const r1 = rt1.dispatchHandler("createMintedItem", {
              callerDid: ALICE_DID,
              args: { title: "First Item Before Restart" },
            });
            id1 = String(r1.returnValue);
            expect(id1).toMatch(/^of:fid1:/);

            rt1.seedTuples([
              {
                relation: "alphaGate",
                primaryKey: "g1",
                values: ["g1", "alpha-payload"],
                actorDid: ALICE_DID,
              },
              {
                relation: "betaGate",
                primaryKey: "g1",
                values: ["g1", "beta-payload"],
                actorDid: ALICE_DID,
              },
            ]);
            rt1.dispatchHandler("writeJoinedSecret", {
              callerDid: ALICE_DID,
              callerClearanceAtoms: ["team:alpha", "team:beta"],
              args: { docId: "doc-ab" },
            });

            const preCleared = rt1.queryView("allCombined", {
              viewerDid: ALICE_DID,
              viewerClearanceAtoms: ["team:alpha", "team:beta"],
            });
            expect(preCleared.status).toBe("ok");
            expect(preCleared.records).toEqual([
              {
                docId: "doc-ab",
                recipient: ALICE_DID,
                mergedSecret: "alpha-payload+beta-payload",
              },
            ]);
          } finally {
            rt1.close();
          }

          // Reopen a fresh PlanBundleRuntime on the same SQLite database file.
          const rt2 = await PlanBundleRuntime.create({
            bundle,
            spaceDid: "did:key:space:restart-test",
            dbPath,
          });
          try {
            const r2 = rt2.dispatchHandler("createMintedItem", {
              callerDid: ALICE_DID,
              args: { title: "Second Item After Restart" },
            });
            const id2 = String(r2.returnValue);
            expect(id2).toMatch(/^of:fid1:/);
            expect(id2).not.toBe(id1);

            const itemsView = rt2.queryView("allItems", {
              viewerDid: ALICE_DID,
            });
            expect(itemsView.status).toBe("ok");
            expect(itemsView.records.length).toBe(2);
            expect(
              itemsView.records.map((r) => r.title).sort(),
            ).toEqual([
              "First Item Before Restart",
              "Second Item After Restart",
            ]);

            // Dynamically joined `CONF_ALPHA ∧ CONF_BETA` class ID (`3`) remains
            // readable by a reader cleared for both and refused for partial clearance.
            const postBoth = rt2.queryView("allCombined", {
              viewerDid: ALICE_DID,
              viewerClearanceAtoms: ["team:alpha", "team:beta"],
            });
            expect(postBoth.status).toBe("ok");
            expect(postBoth.records).toEqual([
              {
                docId: "doc-ab",
                recipient: ALICE_DID,
                mergedSecret: "alpha-payload+beta-payload",
              },
            ]);

            const postAlphaOnly = rt2.queryView("allCombined", {
              viewerDid: ALICE_DID,
              viewerClearanceAtoms: ["team:alpha"],
            });
            expect(postAlphaOnly.status).toBe("refused");
          } finally {
            rt2.close();
          }
        } finally {
          await Deno.remove(tempDir, { recursive: true });
        }
      });

      it("enforces Two-World Implicit-Flow Noninterference across direct reads, early returns, single-arm local mutations, and confidential assertions", async () => {
        const source = `
          import {
            assert,
            defineConfClass,
            defineHandler,
            defineRelation,
          } from "../src/stdlib/pattern-dsl.ts";

          export const SECRET_CONF = defineConfClass(1, ["clearance:secret"]);

          const Secrets = defineRelation("secrets", {
            relationId: 1,
            primaryKey: "id",
            skipPolicy: "audited",
            sharedPartitionMaxExistenceConfId: SECRET_CONF,
            writeAuthorizedPrincipals: ["*"],
            columns: {
              id: "utf8",
              body: { kind: "utf8", declaredConfId: SECRET_CONF },
            },
          });

          export const directRead = defineHandler(
            "directRead",
            {
              params: [{ name: "id", kind: "utf8" }],
              returnType: "utf8",
            },
            ({ id }) => {
              const row = Secrets.get(id);
              return row.body;
            },
          );

          export const earlyReturnGuess = defineHandler(
            "earlyReturnGuess",
            {
              params: [
                { name: "id", kind: "utf8" },
                { name: "guess", kind: "utf8" },
              ],
              returnType: "utf8",
            },
            ({ id, guess }) => {
              const row = Secrets.get(id);
              if (row.body === guess) {
                return "yes";
              }
              return "no";
            },
          );

          export const singleArmGuess = defineHandler(
            "singleArmGuess",
            {
              params: [
                { name: "id", kind: "utf8" },
                { name: "guess", kind: "utf8" },
              ],
              returnType: "utf8",
            },
            ({ id, guess }) => {
              const row = Secrets.get(id);
              let out = "no";
              if (row.body === guess) {
                out = "yes";
              }
              return out;
            },
          );

          export const assertGuess = defineHandler(
            "assertGuess",
            {
              params: [
                { name: "id", kind: "utf8" },
                { name: "guess", kind: "utf8" },
              ],
              returnType: "utf8",
            },
            ({ id, guess }) => {
              const row = Secrets.get(id);
              assert(row.body === guess, "GUESS_WRONG", "Guess mismatch");
              return "done";
            },
          );
        `;

        const bundle = compilePatternSource({
          file: "patterns/two-world-noninterference.ts",
          sourceText: source,
        });
        const runtime = await PlanBundleRuntime.create({ bundle });
        try {
          runtime.seedTuples([
            {
              relation: "secrets",
              primaryKey: "s1",
              values: ["s1", "correct-horse"],
              actorDid: ALICE_DID,
              confId: 1,
            },
          ]);

          // Cleared caller receives exact distinct outcomes.
          expect(
            runtime.dispatchHandler("directRead", {
              callerDid: ALICE_DID,
              callerClearanceAtoms: ["clearance:secret"],
              args: { id: "s1" },
            }).returnValue,
          ).toBe("correct-horse");
          expect(
            runtime.dispatchHandler("earlyReturnGuess", {
              callerDid: ALICE_DID,
              callerClearanceAtoms: ["clearance:secret"],
              args: { id: "s1", guess: "wrong" },
            }).returnValue,
          ).toBe("no");
          expect(
            runtime.dispatchHandler("earlyReturnGuess", {
              callerDid: ALICE_DID,
              callerClearanceAtoms: ["clearance:secret"],
              args: { id: "s1", guess: "correct-horse" },
            }).returnValue,
          ).toBe("yes");
          expect(
            runtime.dispatchHandler("singleArmGuess", {
              callerDid: ALICE_DID,
              callerClearanceAtoms: ["clearance:secret"],
              args: { id: "s1", guess: "wrong" },
            }).returnValue,
          ).toBe("no");
          expect(
            runtime.dispatchHandler("singleArmGuess", {
              callerDid: ALICE_DID,
              callerClearanceAtoms: ["clearance:secret"],
              args: { id: "s1", guess: "correct-horse" },
            }).returnValue,
          ).toBe("yes");
          expect(
            runtime.dispatchHandler("assertGuess", {
              callerDid: ALICE_DID,
              callerClearanceAtoms: ["clearance:secret"],
              args: { id: "s1", guess: "correct-horse" },
            }).returnValue,
          ).toBe("done");

          // Uncleared caller observes identical refusal and zero counter mutation
          // across wrong vs right guesses for every handler.
          const observeUncleared = (
            handlerName: string,
            args: Record<string, string>,
          ) => {
            const counters = createWorkCounters();
            let errorMessage = "";
            try {
              runtime.dispatchHandler(handlerName, {
                callerDid: BOB_DID,
                args,
                counters,
              });
            } catch (err) {
              errorMessage = err instanceof Error ? err.message : String(err);
            }
            return { errorMessage, counters };
          };

          const directObs = observeUncleared("directRead", { id: "s1" });
          expect(directObs.errorMessage).toContain(
            "CFC_CONFIDENTIAL_TURN_REFUSED",
          );

          for (
            const handlerName of [
              "earlyReturnGuess",
              "singleArmGuess",
              "assertGuess",
            ]
          ) {
            const wrongObs = observeUncleared(handlerName, {
              id: "s1",
              guess: "wrong-guess",
            });
            const rightObs = observeUncleared(handlerName, {
              id: "s1",
              guess: "correct-horse",
            });
            expect(wrongObs.errorMessage).toContain(
              "CFC_CONFIDENTIAL_TURN_REFUSED",
            );
            expect(rightObs).toEqual(wrongObs);
          }
        } finally {
          runtime.close();
        }
      });
    });
  });
});
