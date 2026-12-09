import { expect } from "@std/expect";
import { join } from "@std/path";
import { describe, it } from "@std/testing/bdd";

import {
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import { DemandIvmEngine, InMemoryTupleStore } from "../../src/ivm/mod.ts";
import { PlanBundleRuntime } from "../../src/runtime/mod.ts";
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
import { isCapabilityRef, WasmCoreEngine } from "../../src/vm/mod.ts";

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
      { op: "branch_if_not", condReg: 4, targetPc: 9 },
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
      { op: "arg_is_null", dst: 6, argIndex: 2 },
      { op: "not_bool", dst: 7, src: 6 },
      { op: "branch_if_not", condReg: 7, targetPc: 13 },
      { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
      { op: "arg_is_null", dst: 8, argIndex: 3 },
      { op: "not_bool", dst: 9, src: 8 },
      { op: "branch_if_not", condReg: 9, targetPc: 17 },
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

          // Non-author deletion on `stampAuthoredByCaller` fails closed.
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

      it("enforces `OwnerProtectedProfileWrite`, `adminMetaCheck` (`IsAdmin`), `requiredIntegFloor`, `spaceAccessCheck`, and `representsCallerCheck`", async () => {
        const profileRuntime = await PlanBundleRuntime.create({
          bundle: buildProfileBundle(),
          spaceDid: "did:key:space:profiles",
        });

        const metaSchema: RelationSchema = {
          relationId: 1,
          descriptorId: 1,
          name: "meta",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [col(0, "key", "utf8"), col(1, "val", "utf8")],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
        };
        const membersSchema: RelationSchema = {
          relationId: 2,
          descriptorId: 1,
          name: "members",
          tableKind: "relation",
          primaryKeyFieldUids: [1],
          columns: [
            col(0, "memberKey", "utf8"),
            col(1, "principalDid", "utf8"),
            col(2, "accessLevel", "utf8"),
          ],
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
          announcedAcrossSpaces: false,
          writeAuthorizedPrincipals: ["*"],
          stampRepresentsCaller: true,
        };
        const badgesSchema: RelationSchema = {
          relationId: 3,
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

        const writeKvFn = (name: string, relId: number): TypedSsaFunction => ({
          name,
          role: "handler",
          paramTypes: ["utf8", "utf8"],
          returnType: "utf8",
          registerCount: 2,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [relId],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
            {
              op: "write_tuple",
              relationId: relId,
              keyReg: 0,
              slotValues: [
                { slotId: 0, reg: 0 },
                { slotId: 1, reg: 1 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 1 },
          ],
        });

        const joinRoomFn: TypedSsaFunction = {
          name: "fn_join_room",
          role: "handler",
          paramTypes: ["utf8", "utf8"],
          returnType: "utf8",
          registerCount: 5,
          maxFuel: 100,
          declaredReadRelations: [],
          declaredWriteRelations: [2],
          instructions: [
            { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" }, // roomId
            { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" }, // callerDid
            { op: "const_utf8", dst: 2, value: ":" },
            { op: "str_concat", dst: 3, lhs: 0, rhs: 2 },
            { op: "str_concat", dst: 3, lhs: 3, rhs: 1 },
            { op: "const_utf8", dst: 4, value: "READ" },
            {
              op: "write_tuple",
              relationId: 2,
              keyReg: 3,
              slotValues: [
                { slotId: 0, reg: 3 },
                { slotId: 1, reg: 1 },
                { slotId: 2, reg: 4 },
              ],
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 3 },
          ],
        };

        const postInRoomFn: TypedSsaFunction = {
          name: "fn_post_in_room",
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
              targetMaxConfId: PUBLIC_CONF_ID,
            },
            { op: "ret", src: 1 },
          ],
        };

        const roomBundle = makeBaseBundle({
          patternName: "RoomAndAdminSpace",
          relations: [metaSchema, membersSchema, badgesSchema],
          functions: [
            writeKvFn("fn_retitle", 1),
            writeKvFn("fn_mint_badge", 3),
            joinRoomFn,
            postInRoomFn,
          ],
          handlers: [
            {
              name: "retitleAsAdmin",
              ssaFunctionName: "fn_retitle",
              adminMetaCheck: { relationId: 1, metaKey: "hostDid", slotId: 1 },
              requiredIntegFloor: ["IsAdmin"],
              params: [
                { name: "key", kind: "utf8", optional: false },
                { name: "title", kind: "utf8", optional: false },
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
              name: "joinWithProfile",
              ssaFunctionName: "fn_join_room",
              representsCallerCheck: { companionProfileSpace: "profile" },
              params: [
                { name: "roomId", kind: "utf8", optional: false },
                {
                  name: "callerDid",
                  kind: "utf8",
                  optional: false,
                  systemBinding: "callerDid",
                },
              ],
            },
            {
              name: "postMessage",
              ssaFunctionName: "fn_post_in_room",
              spaceAccessCheck: {
                memberRelationId: 2,
                roomIdParam: "roomId",
                accessSlotId: 2,
                minLevel: "WRITE",
              },
              params: [
                { name: "roomId", kind: "utf8", optional: false },
                { name: "body", kind: "utf8", optional: false },
              ],
            },
          ],
        });

        const roomRuntime = await PlanBundleRuntime.create({
          bundle: roomBundle,
          companionSpaces: { profile: profileRuntime },
        });

        try {
          // OwnerProtectedProfileWrite: Bob cannot edit Alice's profile.
          expect(() =>
            profileRuntime.dispatchHandler("editProfile", {
              callerDid: BOB_DID,
              args: { principalDid: ALICE_DID, name: "Spoofed Alice" },
            })
          ).toThrow("CFC_OWNER_PROTECTED_WRITE");

          // Alice creates her verified profile; Bob has none yet.
          profileRuntime.dispatchHandler("editProfile", {
            callerDid: ALICE_DID,
            args: { name: "Alice Chen", avatar: "🦊" },
          });
          expect(
            profileRuntime.representedPrincipalOf("profiles", ALICE_DID),
          ).toBe(ALICE_DID);

          // `representsCallerCheck`: Alice passes, Bob (no profile) fails.
          const joinRes = roomRuntime.dispatchHandler("joinWithProfile", {
            callerDid: ALICE_DID,
            args: { roomId: "room-1" },
          });
          expect(joinRes.returnValue).toBe(`room-1:${ALICE_DID}`);

          expect(() =>
            roomRuntime.dispatchHandler("joinWithProfile", {
              callerDid: BOB_DID,
              args: { roomId: "room-1" },
            })
          ).toThrow("CFC_REPRESENTATION_REQUIRED");

          // `spaceAccessCheck`: Alice currently has "READ", which is < "WRITE",
          // and Charlie has no membership at all.
          expect(() =>
            roomRuntime.dispatchHandler("postMessage", {
              callerDid: ALICE_DID,
              args: { roomId: "room-1", body: "Need WRITE access" },
            })
          ).toThrow("CFC_SPACE_ACCESS_DENIED");

          expect(() =>
            roomRuntime.dispatchHandler("postMessage", {
              callerDid: CHARLIE_DID,
              args: { roomId: "room-1", body: "Not a member" },
            })
          ).toThrow("CFC_SPACE_ACCESS_DENIED");

          // Upgrade Alice to OWNER and seed hostDid = ALICE_DID.
          roomRuntime.seedTuples([
            {
              relation: "members",
              primaryKey: `room-1\0${ALICE_DID}`,
              values: [`room-1\0${ALICE_DID}`, ALICE_DID, "OWNER"],
              actorDid: ALICE_DID,
            },
            {
              relation: "meta",
              primaryKey: "hostDid",
              values: ["hostDid", ALICE_DID],
              actorDid: ALICE_DID,
            },
          ]);

          expect(
            roomRuntime.dispatchHandler("postMessage", {
              callerDid: ALICE_DID,
              args: { roomId: "room-1", body: "Hello from OWNER" },
            }).returnValue,
          ).toBe("Hello from OWNER");

          // `adminMetaCheck`: Alice (host) succeeds; Bob fails even if spoofing callerIntegAtoms.
          expect(
            roomRuntime.dispatchHandler("retitleAsAdmin", {
              callerDid: ALICE_DID,
              args: { key: "title", title: "Official Board" },
            }).returnValue,
          ).toBe("Official Board");

          expect(() =>
            roomRuntime.dispatchHandler("retitleAsAdmin", {
              callerDid: BOB_DID,
              args: { key: "title", title: "Hijacked Board" },
              callerIntegAtoms: ["IsAdmin"],
            })
          ).toThrow("CFC_INTEGRITY_FLOOR_UNMET");

          // `requiredIntegFloor`: requires explicit Loom external-identity integrity atom.
          expect(() =>
            roomRuntime.dispatchHandler("mintVerifiedBadge", {
              callerDid: ALICE_DID,
              args: { principalDid: ALICE_DID, badge: "gh:alice" },
            })
          ).toThrow("CFC_INTEGRITY_FLOOR_UNMET");

          expect(
            roomRuntime.dispatchHandler("mintVerifiedBadge", {
              callerDid: VERIFIER_DID,
              args: { principalDid: ALICE_DID, badge: "gh:alice" },
              callerIntegAtoms: ["cfc-loom-verified-external-identity"],
            }).returnValue,
          ).toBe("gh:alice");
        } finally {
          roomRuntime.close();
          profileRuntime.close();
        }
      });
    });

    describe("queryView()", () => {
      it("executes WASM `filter`, `map_project` (`MakeTuple`), `top_k`, and `left_aspect_join` views with companion profile resolution and per-slot `profileFace` integrity filtering", async () => {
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

        const projectedColumns: readonly ColumnDescriptor[] = [
          col(0, "id", "utf8"),
          col(1, "authorDid", "utf8"),
          col(2, "headline", "utf8"),
          col(3, "boostedVotes", "i64"),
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
          relations: [topicsSchema, crossrefsSchema],
          operators: [
            { kind: "scan", operatorId: "op_scan", relationId: 1 },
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
              kind: "top_k",
              operatorId: "op_topk",
              inputId: "op_project",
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
              outputColumns: projectedColumns,
              companionProfileSlots: [
                { didOrCapSlot: 1, targetPrefix: "author" },
              ],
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
          // `integId` on `avatar`, so `verifyOwnerSlotIntegrity` filters `avatar` to `null`!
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
              values: ["topic-1", cap1, ALICE_DID, "WASM SsaVm", "open", 20n],
              actorDid: ALICE_DID,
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
          // `topic-2` (closed) filtered out in WASM; `topic-3` (150) > `topic-1` (120, earlier opIdx than topic-4);
          // `companionProfileSlots` resolved `authorName` ("Alice Chen") and filtered spoofed `authorAvatar` to `null`!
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
          });

          // Subsequent pull with unchanged frontier hits the `Maintained` cache.
          const cachedTopRes = topicsRuntime.queryView("topOpenTopics", {
            viewerDid: BOB_DID,
          });
          expect(cachedTopRes.frontierHit).toBe(true);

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
          // Outgoing subject `topic-3` is NOT falsely matched as a target in `refin`!
          expect(topic3Row?.aspectMatches).toEqual([]);
        } finally {
          topicsRuntime.close();
          profileRuntime.close();
        }
      });

      it("isolates `recipientPrincipalSlot` per-user `.uhot` partitions, enforces `confidentialityAtomsById` clearances, and hydrates integrity claims across cold SQLite restarts", async () => {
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
          confidentialityAtomsById: { 1: ["team-eng"] },
        });
        try {
          // Deliver offer from Alice to Bob -> routes exclusively to Bob's `.uhot` partition!
          runtime1.dispatchHandler("sendOffer", {
            callerDid: ALICE_DID,
            args: {
              offerId: "offer-1",
              toDid: BOB_DID,
              title: "Join FabriChat Room",
            },
          });
          expect(runtime1.tupleStore.headSeq()).toBe(0);
          expect(runtime1.tupleStore.userHeadSeq(BOB_DID)).toBe(1);

          // Bob sees the offer; Alice and anonymous viewers see 0 offers;
          // Alice attempting to pass `includeUserPartitionDid: BOB_DID` is refused!
          expect(
            runtime1.queryView("myInbox", { viewerDid: BOB_DID }).records,
          ).toEqual([
            {
              offerId: "offer-1",
              fromDid: ALICE_DID,
              toDid: BOB_DID,
              title: "Join FabriChat Room",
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

          // Seed a `team-eng` (`confId: 1`) doc and a public (`confId: 0`) doc.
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

          // Note: `docsSchema` has `sharedPartitionMaxExistenceConfId: 1`, so
          // default row `declaredConfId` is 1 unless cleared with `["team-eng"]`.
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

        // Reopen the same on-disk SQLite DB with a brand-new `SplitCfcEngine`!
        const runtime2 = await PlanBundleRuntime.create({
          bundle,
          spaceDid: "did:key:space:persist-test",
          dbPath,
          confidentialityAtomsById: { 1: ["team-eng"] },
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
    });
  });
});
