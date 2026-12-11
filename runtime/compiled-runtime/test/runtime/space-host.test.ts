import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import { describe, it } from "@std/testing/bdd";

import {
  ALICE_DEMO_DID,
  BOB_DEMO_DID,
  importTopicsSnapshotIntoSpace,
  parseTopicsBoardSnapshot,
  VISITOR_DEMO_DID,
} from "../../demo/seed.ts";
import { PUBLIC_CONF_ID } from "../../src/cfc/mod.ts";
import { compilePatternSource } from "../../src/compiler/mod.ts";
import {
  evaluateUiCondExpr,
  evaluateUiValueExpr,
  SpaceHost,
} from "../../src/runtime/mod.ts";
import {
  type ColumnDescriptor,
  createWorkCounters,
  type PlanBundle,
  type RelationSchema,
  type TypedSsaFunction,
  type UiNode,
} from "../../src/types.ts";

const ALICE_DID = "did:key:z6MkAliceSpaceHostTest";
const BOB_DID = "did:key:z6MkBobSpaceHostTest";
const CHARLIE_DID = "did:key:z6MkCharlieSpaceHostTest";
const DIRECTORY_PLAN_HASH =
  "blake3:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TASKS_PLAN_HASH =
  "blake3:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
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

function buildDirectoryBundle(): PlanBundle {
  const handlesSchema: RelationSchema = {
    relationId: 1,
    descriptorId: 1,
    name: "handles",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      col(0, "principalDid", "utf8"),
      col(1, "displayName", "utf8"),
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
    ownerPrincipalSlot: 0,
    stampAuthoredByCaller: true,
    stampRepresentsCaller: true,
  };

  const registerHandleFn: TypedSsaFunction = {
    name: "fn_register_handle",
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

  return {
    planHash: DIRECTORY_PLAN_HASH,
    patternName: "PrincipalDirectory",
    pieceCodeEpoch: 1,
    executionProfileCid: EXEC_PROFILE_CID,
    relations: [handlesSchema],
    operators: [{ kind: "scan", operatorId: "scan_handles", relationId: 1 }],
    functions: [registerHandleFn],
    surfaces: [
      {
        surfaceId: "DirectorySurface",
        trusted: false,
        sourceOperatorId: "scan_handles",
        htmlTemplate: "<div></div>",
        slotBindings: [],
        userInputSlots: [],
        firstScreenCompanionEdges: [],
      },
    ],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
    handlers: [
      {
        name: "registerHandle",
        ssaFunctionName: "fn_register_handle",
        ownerKeyParam: "principalDid",
        params: [
          {
            name: "principalDid",
            kind: "utf8",
            optional: false,
            systemBinding: "callerDid",
          },
          { name: "displayName", kind: "utf8", optional: false },
        ],
      },
    ],
    views: [
      {
        name: "allHandles",
        rootOperatorId: "scan_handles",
        baseRelationId: 1,
        outputColumns: handlesSchema.columns,
        keyLookupSlot: 0,
      },
    ],
  };
}

function buildTasksBundle(options?: {
  readonly uiTree?: UiNode;
  readonly declareClassifiedTaskTitle?: boolean;
}): PlanBundle {
  const tasksSchema: RelationSchema = {
    relationId: 1,
    descriptorId: 1,
    name: "tasks",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      col(0, "taskId", "utf8"),
      col(1, "ownerDid", "utf8"),
      col(2, "status", "utf8"),
      col(
        3,
        "title",
        "utf8",
        false,
        options?.declareClassifiedTaskTitle ? 1 : undefined,
      ),
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: 1,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
    stampAuthoredByCaller: true,
  };

  const noticesSchema: RelationSchema = {
    relationId: 2,
    descriptorId: 1,
    name: "notices",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      col(0, "noticeId", "utf8"),
      col(1, "recipientDid", "utf8"),
      col(2, "text", "utf8"),
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
    recipientPrincipalSlot: 1,
  };

  const wishedHandlesSchema: RelationSchema = {
    relationId: 3,
    descriptorId: 1,
    name: "wishedHandles",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      col(0, "principalDid", "utf8"),
      col(1, "displayName", "utf8"),
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [],
    foreignSource: {
      spaceAlias: "directory",
      viewName: "allHandles",
    },
  };

  const createClassifiedTaskFn: TypedSsaFunction = {
    name: "fn_create_classified_task",
    role: "handler",
    paramTypes: ["utf8", "utf8", "utf8", "utf8"],
    returnType: "utf8",
    registerCount: 5,
    maxFuel: 150,
    declaredReadRelations: [],
    declaredWriteRelations: [1],
    instructions: [
      { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
      { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
      { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
      { op: "load_arg", dst: 3, argIndex: 3, expectedType: "utf8" },
      { op: "caller_has_clearance", dst: 4, confId: 1 },
      {
        op: "assert_true",
        condReg: 4,
        errorCode: "CLEARANCE_ASSERT_FAILED",
        message: "handler requires clearance 1",
      },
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
        targetMaxConfId: 1,
      },
      { op: "ret", src: 0 },
    ],
  };

  const filterByStatusFn: TypedSsaFunction = {
    name: "fn_filter_by_status",
    role: "kernel",
    paramTypes: ["tuple", "utf8"],
    returnType: "bool",
    registerCount: 4,
    maxFuel: 100,
    declaredReadRelations: [],
    declaredWriteRelations: [],
    instructions: [
      { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
      { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
      {
        op: "tuple_get",
        dst: 2,
        tupleReg: 0,
        slotId: 2,
        expectedType: "utf8",
      },
      { op: "eq", dst: 3, lhs: 2, rhs: 1 },
      { op: "ret", src: 3 },
    ],
  };

  const defaultTree: UiNode = options?.uiTree ?? {
    kind: "element",
    tag: "section",
    attrs: {
      "data-active-tab": {
        kind: "uiState",
        key: "statusTab",
        fallback: "open",
      },
      "data-summary": {
        kind: "concat",
        parts: [
          { kind: "literal", value: "Total: " },
          { kind: "viewCount", viewName: "allTasks" },
        ],
      },
    },
    children: [
      {
        kind: "cond",
        cond: {
          kind: "cmp",
          op: "gt",
          lhs: { kind: "viewCount", viewName: "allTasks" },
          rhs: { kind: "literal", value: 0 },
        },
        thenChildren: [
          {
            kind: "repeat",
            viewName: "tasksByStatus",
            viewParams: {
              targetStatus: {
                kind: "uiState",
                key: "statusTab",
                fallback: "open",
              },
            },
            itemVar: "task",
            keyField: "taskId",
            emptyChildren: [
              {
                kind: "text",
                value: { kind: "literal", value: "No matching tasks" },
              },
            ],
            children: [
              {
                kind: "text",
                value: {
                  kind: "coalesce",
                  candidates: [
                    { kind: "field", itemVar: "task", field: "ownerName" },
                    { kind: "field", itemVar: "task", field: "ownerDid" },
                  ],
                },
              },
            ],
          },
        ],
        elseChildren: [
          {
            kind: "text",
            value: { kind: "literal", value: "Board is empty" },
          },
        ],
      },
    ],
  };

  return {
    planHash: TASKS_PLAN_HASH,
    patternName: "CoordinatedTasksBoard",
    pieceCodeEpoch: 1,
    executionProfileCid: EXEC_PROFILE_CID,
    confClasses: [{ id: 1, atoms: ["clearance:alpha"] }],
    wishBindings: [{ alias: "directory", query: "#directory" }],
    relations: [tasksSchema, noticesSchema, wishedHandlesSchema],
    operators: [
      { kind: "scan", operatorId: "scan_tasks", relationId: 1 },
      { kind: "scan", operatorId: "scan_notices", relationId: 2 },
      { kind: "scan", operatorId: "scan_handles", relationId: 3 },
      {
        kind: "filter",
        operatorId: "filter_tasks_status",
        inputId: "scan_tasks",
        predicateFn: "fn_filter_by_status",
      },
      {
        kind: "left_join",
        operatorId: "join_tasks_handles",
        leftInputId: "filter_tasks_status",
        rightInputId: "scan_handles",
        leftKeySlot: 1,
        rightKeySlot: 0,
        rightColumnDefaults: [null, null],
      },
    ],
    functions: [createClassifiedTaskFn, filterByStatusFn],
    surfaces: [
      {
        surfaceId: "LegacyFallbackSurface",
        trusted: false,
        sourceOperatorId: "scan_tasks",
        htmlTemplate: "<div></div>",
        slotBindings: [],
        userInputSlots: [],
        firstScreenCompanionEdges: [],
      },
      {
        surfaceId: "DeclarativeBoardSurface",
        trusted: false,
        sourceOperatorId: "join_tasks_handles",
        htmlTemplate: "<div></div>",
        slotBindings: [],
        userInputSlots: [],
        firstScreenCompanionEdges: [],
        initialUiState: {
          statusTab: "open",
          draftTitle: "",
        },
        uiTree: defaultTree,
      },
    ],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
    handlers: [
      {
        name: "createClassifiedTask",
        ssaFunctionName: "fn_create_classified_task",
        requiredClearanceConfId: 1,
        params: [
          { name: "taskId", kind: "utf8", optional: false },
          {
            name: "callerDid",
            kind: "utf8",
            optional: false,
            systemBinding: "callerDid",
          },
          { name: "status", kind: "utf8", optional: false },
          { name: "title", kind: "utf8", optional: false },
        ],
      },
    ],
    views: [
      {
        name: "allTasks",
        rootOperatorId: "scan_tasks",
        baseRelationId: 1,
        outputColumns: tasksSchema.columns,
      },
      {
        name: "myNotices",
        rootOperatorId: "scan_notices",
        baseRelationId: 2,
        outputColumns: noticesSchema.columns,
      },
      {
        name: "tasksByStatus",
        rootOperatorId: "join_tasks_handles",
        baseRelationId: 1,
        params: [{ name: "targetStatus", kind: "utf8", optional: false }],
        outputColumns: [
          col(0, "taskId", "utf8"),
          col(1, "ownerDid", "utf8"),
          col(2, "status", "utf8"),
          col(3, "title", "utf8"),
          col(4, "matchedDid", "utf8", true),
          col(5, "ownerName", "utf8", true),
        ],
      },
    ],
  };
}

describe("SpaceHost", () => {
  describe("static members", () => {
    describe("create()", () => {
      it("shares a single `WasmCoreEngine` instance across mounted spaces", async () => {
        const host = await SpaceHost.create({ nowMs: 1_700_000_000_000 });
        try {
          const dir = await host.mountSpace({
            spaceId: "dir",
            bundle: buildDirectoryBundle(),
          });
          const board = await host.mountSpace({
            spaceId: "board",
            bundle: buildTasksBundle(),
            wishMap: { directory: "dir" },
          });
          expect(dir.wasmEngine).toBe(host.wasmEngine);
          expect(board.wasmEngine).toBe(host.wasmEngine);
        } finally {
          host.close();
        }
      });
    });
  });

  describe("instance members", () => {
    describe("mountSpace() and listSpaces()", () => {
      it("resolves cross-space `wishBindings` dynamically regardless of mount order and lists space descriptors", async () => {
        const host = await SpaceHost.create();
        try {
          // Mount consumer space BEFORE its wished `"#directory"` companion exists!
          const boardRuntime = await host.mountSpace({
            spaceId: "board",
            title: "Engineering Board",
            bundle: buildTasksBundle(),
          });

          await expect(
            host.mountSpace({
              spaceId: "board",
              bundle: buildTasksBundle(),
            }),
          ).rejects.toThrow("already mounted");

          // Now mount `"directory"` -> `#rebindAllCompanions()` connects `board -> directory`.
          await host.mountSpace({
            spaceId: "directory",
            title: "Global Directory",
            bundle: buildDirectoryBundle(),
          });

          host.dispatchHandler("directory", "registerHandle", {
            callerDid: ALICE_DID,
            args: { displayName: "Alice Lin" },
          });

          boardRuntime.seedTuples([
            {
              relation: "tasks",
              primaryKey: "t-1",
              values: ["t-1", ALICE_DID, "open", "Ship generic SpaceHost"],
              actorDid: ALICE_DID,
              confId: PUBLIC_CONF_ID,
            },
          ]);

          const joined = host.queryView("board", "tasksByStatus", {
            viewerDid: BOB_DID,
            rowMode: "cleared",
            params: { targetStatus: "open" },
          });
          expect(joined.status).toBe("ok");
          expect(joined.records).toEqual([
            {
              taskId: "t-1",
              ownerDid: ALICE_DID,
              status: "open",
              title: "Ship generic SpaceHost",
              matchedDid: ALICE_DID,
              ownerName: "Alice Lin",
            },
          ]);

          const descriptors = host.listSpaces();
          expect(descriptors).toEqual([
            {
              spaceId: "board",
              spaceDid: "did:key:space:board",
              title: "Engineering Board",
              patternName: "CoordinatedTasksBoard",
              planHash: TASKS_PLAN_HASH,
              headSeq: 1,
              surfaceIds: ["LegacyFallbackSurface", "DeclarativeBoardSurface"],
              viewNames: ["allTasks", "myNotices", "tasksByStatus"],
              handlerNames: ["createClassifiedTask"],
              relationCount: 3,
              operatorCount: 5,
              functionCount: 2,
            },
            {
              spaceId: "directory",
              spaceDid: "did:key:space:directory",
              title: "Global Directory",
              patternName: "PrincipalDirectory",
              planHash: DIRECTORY_PLAN_HASH,
              headSeq: 1,
              surfaceIds: ["DirectorySurface"],
              viewNames: ["allHandles"],
              handlerNames: ["registerHandle"],
              relationCount: 1,
              operatorCount: 1,
              functionCount: 1,
            },
          ]);
        } finally {
          host.close();
        }
      });
    });

    describe("setPrincipalClearance(), dispatchHandler(), and queryView()", () => {
      it("automatically injects registered principal clearances into `dispatchHandler()` and `queryView()`", async () => {
        const host = await SpaceHost.create();
        try {
          await host.mountSpace({
            spaceId: "board",
            bundle: buildTasksBundle({ declareClassifiedTaskTitle: true }),
          });

          // Without registered clearance, Alice is rejected by `requiredClearanceConfId: 1`.
          expect(() =>
            host.dispatchHandler("board", "createClassifiedTask", {
              callerDid: ALICE_DID,
              args: {
                taskId: "t-classified",
                status: "open",
                title: "Confidential Launch Plan",
              },
            })
          ).toThrow("CFC_CLEARANCE_DENIED");

          // Register `clearance:alpha` for Alice on `SpaceHost`.
          host.setPrincipalClearance(ALICE_DID, ["clearance:alpha"]);
          expect(host.getPrincipalClearance(ALICE_DID)).toEqual([
            "clearance:alpha",
          ]);
          expect(host.getPrincipalClearance(CHARLIE_DID)).toEqual([]);

          const dispatchRes = host.dispatchHandler(
            "board",
            "createClassifiedTask",
            {
              callerDid: ALICE_DID,
              args: {
                taskId: "t-classified",
                status: "open",
                title: "Confidential Launch Plan",
              },
            },
          );
          expect(dispatchRes.ok).toBe(true);
          expect(dispatchRes.returnValue).toBe("t-classified");

          // Uncleared Charlie fails closed under `rowMode: "fail"` and sees 0 rows under `"cleared"`.
          expect(
            host.queryView("board", "allTasks", {
              viewerDid: CHARLIE_DID,
              rowMode: "fail",
            }).status,
          ).toBe("refused");
          expect(
            host.queryView("board", "allTasks", {
              viewerDid: CHARLIE_DID,
              rowMode: "cleared",
            }).records,
          ).toEqual([]);

          // Cleared Alice automatically receives `["clearance:alpha"]` without passing `viewerClearanceAtoms`.
          const aliceView = host.queryView("board", "allTasks", {
            viewerDid: ALICE_DID,
            rowMode: "fail",
          });
          expect(aliceView.status).toBe("ok");
          expect(aliceView.records.map((r) => r.taskId)).toEqual([
            "t-classified",
          ]);

          // Clearing a principal's clearance revokes access immediately.
          host.setPrincipalClearance(ALICE_DID, []);
          expect(
            host.queryView("board", "allTasks", {
              viewerDid: ALICE_DID,
              rowMode: "fail",
            }).status,
          ).toBe("refused");
        } finally {
          host.close();
        }
      });
    });

    describe("evaluateSurface()", () => {
      it("evaluates `UiNode` surfaces, `uiState`-driven `repeat.viewParams`, `viewCount`, `cond`, and CFC §8.17 `skipAuditRecords`", async () => {
        const host = await SpaceHost.create({ nowMs: 1_700_000_000_000 });
        try {
          await host.mountSpace({
            spaceId: "custom-dir",
            bundle: buildDirectoryBundle(),
          });
          const board = await host.mountSpace({
            spaceId: "board",
            title: "Tasks Workspace",
            bundle: buildTasksBundle(),
            wishMap: { "#directory": "custom-dir" },
          });

          host.setPrincipalClearance(ALICE_DID, ["clearance:alpha"]);
          host.dispatchHandler("custom-dir", "registerHandle", {
            callerDid: ALICE_DID,
            args: { displayName: "Alice Lin" },
          });

          board.seedTuples([
            {
              relation: "tasks",
              primaryKey: "t-open-pub",
              values: ["t-open-pub", ALICE_DID, "open", "Public Open Task"],
              actorDid: ALICE_DID,
              confId: PUBLIC_CONF_ID,
            },
            {
              relation: "tasks",
              primaryKey: "t-done-pub",
              values: ["t-done-pub", BOB_DID, "done", "Public Done Task"],
              actorDid: BOB_DID,
              confId: PUBLIC_CONF_ID,
            },
            {
              relation: "tasks",
              primaryKey: "t-open-sec",
              values: ["t-open-sec", ALICE_DID, "open", "Classified Open Task"],
              actorDid: ALICE_DID,
              confId: 1,
            },
            {
              relation: "notices",
              primaryKey: "n-alice-1",
              values: ["n-alice-1", ALICE_DID, "Welcome Alice"],
              actorDid: ALICE_DID,
            },
          ]);

          // Default `evaluateSurface` picks `"DeclarativeBoardSurface"` (first surface with `uiTree`),
          // uses `initialUiState.statusTab = "open"`, and merges Alice's registered clearance.
          const aliceOpenSnap = host.evaluateSurface("board", {
            viewerDid: ALICE_DID,
            rowMode: "cleared",
          });
          expect(aliceOpenSnap.surfaceId).toBe("DeclarativeBoardSurface");
          expect(aliceOpenSnap.uiTree).not.toBeNull();
          expect(aliceOpenSnap.initialUiState).toEqual({
            statusTab: "open",
            draftTitle: "",
          });
          expect(aliceOpenSnap.effectiveUiState).toEqual({
            statusTab: "open",
            draftTitle: "",
          });
          expect(aliceOpenSnap.headSeq).toBeGreaterThan(0);
          expect(aliceOpenSnap.userHeadSeq).toBe(1);
          expect(aliceOpenSnap.ltHashHex.length).toBe(64);
          expect(aliceOpenSnap.mmrRootHex.length).toBe(64);
          expect(aliceOpenSnap.views.allTasks?.records.length).toBe(3);
          expect(aliceOpenSnap.views.myNotices?.records.length).toBe(1);
          expect(aliceOpenSnap.views.tasksByStatus?.params).toEqual({
            targetStatus: "open",
          });
          expect(
            aliceOpenSnap.views.tasksByStatus?.records.map((r) => r.taskId),
          ).toEqual(["t-open-pub", "t-open-sec"]);
          expect(aliceOpenSnap.skipAuditRecords).toEqual([]);
          expect(aliceOpenSnap.counters.rowsVisited).toBeGreaterThan(0);

          // Overriding `uiState: { statusTab: "done" }` dynamically re-binds `repeat.viewParams`!
          const aliceDoneSnap = host.evaluateSurface("board", {
            viewerDid: ALICE_DID,
            rowMode: "cleared",
            uiState: { statusTab: "done" },
          });
          expect(aliceDoneSnap.effectiveUiState.statusTab).toBe("done");
          expect(aliceDoneSnap.views.tasksByStatus?.params).toEqual({
            targetStatus: "done",
          });
          expect(aliceDoneSnap.views.tasksByStatus?.records).toEqual([
            {
              taskId: "t-done-pub",
              ownerDid: BOB_DID,
              status: "done",
              title: "Public Done Task",
              matchedDid: null,
              ownerName: null,
            },
          ]);

          // Uncleared Charlie in `rowMode: "cleared"` sees only `"t-open-pub"` and accumulates
          // CFC §8.17.2 `skipAuditRecords` for the withheld classified stratum!
          const charlieClearedSnap = host.evaluateSurface("board", {
            viewerDid: CHARLIE_DID,
            rowMode: "cleared",
          });
          expect(
            charlieClearedSnap.views.tasksByStatus?.records.map((r) =>
              r.taskId
            ),
          ).toEqual(["t-open-pub"]);
          expect(
            charlieClearedSnap.skipAuditRecords.length,
          ).toBeGreaterThanOrEqual(1);

          // Evaluate `UiValueExpr` and `UiCondExpr` helpers directly against `aliceDoneSnap`.
          const ctx = {
            uiState: aliceDoneSnap.effectiveUiState,
            views: aliceDoneSnap.views,
            items: { task: aliceDoneSnap.views.tasksByStatus!.records[0] },
          };
          expect(
            evaluateUiValueExpr(
              {
                kind: "concat",
                parts: [
                  { kind: "literal", value: "Count=" },
                  { kind: "viewCount", viewName: "allTasks" },
                ],
              },
              ctx,
            ),
          ).toBe("Count=3");
          expect(
            evaluateUiValueExpr(
              {
                kind: "coalesce",
                candidates: [
                  { kind: "field", itemVar: "task", field: "ownerName" },
                  { kind: "field", itemVar: "task", field: "ownerDid" },
                ],
              },
              ctx,
            ),
          ).toBe(BOB_DID);
          expect(
            evaluateUiValueExpr(
              {
                kind: "ternary",
                cond: {
                  kind: "logic",
                  op: "and",
                  items: [
                    {
                      kind: "cmp",
                      op: "eq",
                      lhs: { kind: "uiState", key: "statusTab" },
                      rhs: { kind: "literal", value: "done" },
                    },
                    {
                      kind: "not",
                      inner: {
                        kind: "truthy",
                        value: {
                          kind: "field",
                          itemVar: "task",
                          field: "ownerName",
                        },
                      },
                    },
                  ],
                },
                whenTrue: { kind: "literal", value: "unregistered-done" },
                whenFalse: { kind: "literal", value: "other" },
              },
              ctx,
            ),
          ).toBe("unregistered-done");
          expect(
            evaluateUiCondExpr(
              {
                kind: "cmp",
                op: "gte",
                lhs: { kind: "viewCount", viewName: "allTasks" },
                rhs: { kind: "literal", value: 3 },
              },
              ctx,
            ),
          ).toBe(true);
        } finally {
          host.close();
        }
      });
    });

    describe("parkAllCold(), wakeAll(), and close()", () => {
      it("parks and wakes on-disk SQLite spaces without losing persisted state", async () => {
        const tempDir = await Deno.makeTempDir({
          prefix: "space-host-cold-test-",
        });
        const host = await SpaceHost.create();
        try {
          const dirRuntime = await host.mountSpace({
            spaceId: "directory",
            bundle: buildDirectoryBundle(),
            dbPath: join(tempDir, "directory.sqlite"),
          });

          host.dispatchHandler("directory", "registerHandle", {
            callerDid: ALICE_DID,
            args: { displayName: "Alice Durable" },
          });

          host.parkAllCold();
          expect(dirRuntime.tupleStore.isParkedCold()).toBe(true);

          host.wakeAll();
          expect(dirRuntime.tupleStore.isParkedCold()).toBe(false);

          const res = host.queryView("directory", "allHandles", {
            viewerDid: ALICE_DID,
          });
          expect(res.records).toEqual([
            {
              principalDid: ALICE_DID,
              displayName: "Alice Durable",
            },
          ]);

          host.close();
          expect(() => host.queryView("directory", "allHandles")).toThrow(
            "already been closed",
          );
        } finally {
          host.close();
          await Deno.remove(tempDir, { recursive: true });
        }
      });

      it("holds standing `Maintained` view leases for `O(1)` 1-row commits and `O(K + skipped)` multi-viewer `topK` reads over 5,000+ rows", async () => {
        const source = `
          import {
            defineConfClass,
            defineHandler,
            defineRelation,
            defineView,
            scan,
          } from "../src/stdlib/pattern-dsl.ts";

          export const TEAM_CONF = defineConfClass(1, ["team:eng"]);

          const Topics = defineRelation("topics", {
            relationId: 10,
            primaryKey: "entityId",
            skipPolicy: "audited",
            sharedPartitionMaxExistenceConfId: TEAM_CONF,
            writeAuthorizedPrincipals: ["*"],
            columns: {
              entityId: "utf8",
              title: "utf8",
              archived: "bool",
              lastActivitySeq: "i64",
            },
          });

          export const submitTopic = defineHandler(
            "submitTopic",
            {
              params: [
                { name: "entityId", kind: "utf8" },
                { name: "title", kind: "utf8" },
                { name: "lastActivitySeq", kind: "i64" },
              ],
              returnType: "utf8",
            },
            ({ entityId, title, lastActivitySeq }) => {
              Topics.set(entityId, {
                entityId,
                title,
                archived: false,
                lastActivitySeq,
              });
              return entityId;
            },
          );

          export const boardWindow = defineView(
            "boardWindow",
            scan(Topics)
              .filter((r) => !r.archived)
              .topK("lastActivitySeq", "desc", 50),
          );
        `;

        const bundle = compilePatternSource({
          file: "patterns/standing-lease-topics.ts",
          sourceText: source,
        });
        const host = await SpaceHost.create();
        try {
          const space = await host.mountSpace({
            spaceId: "topics",
            bundle,
          });
          host.setPrincipalClearance(ALICE_DID, ["team:eng"]);

          const seedEntries = [];
          for (let i = 1; i <= 5_000; i++) {
            const isTeam = i > 4_995;
            seedEntries.push({
              relation: "topics",
              primaryKey: `t-${i}`,
              values: [`t-${i}`, `Topic ${i}`, false, BigInt(i)],
              actorDid: ALICE_DID,
              confId: isTeam ? 1 : PUBLIC_CONF_ID,
            });
          }
          space.seedTuples(seedEntries);

          const initialAlice = host.queryView("topics", "boardWindow", {
            viewerDid: ALICE_DID,
            rowMode: "cleared",
          });
          expect(initialAlice.status).toBe("ok");
          expect(initialAlice.demandState).toBe("Maintained");
          expect(initialAlice.records.length).toBe(50);
          expect(initialAlice.records[0].entityId).toBe("t-5000");

          // Single `submitTopic` commit updates Tier-1 FilterState + TopKState incrementally.
          host.dispatchHandler("topics", "submitTopic", {
            callerDid: ALICE_DID,
            args: {
              entityId: "t-5001",
              title: "Topic 5001",
              lastActivitySeq: 5001n,
            },
          });

          const postWriteCounters = createWorkCounters();
          const aliceAfterWrite = host.queryView("topics", "boardWindow", {
            viewerDid: ALICE_DID,
            rowMode: "cleared",
            counters: postWriteCounters,
          });
          expect(aliceAfterWrite.status).toBe("ok");
          expect(aliceAfterWrite.demandState).toBe("Maintained");
          expect(aliceAfterWrite.records[0].entityId).toBe("t-5001");
          expect(postWriteCounters.rowsVisited).toBe(50);

          // Second viewer's first read walks maintained TopKState in O(K + skipped) (50 + 5 = 55),
          // never scanning all 5,001 SQLite rows!
          const bobCounters = createWorkCounters();
          const bobFirstRead = host.queryView("topics", "boardWindow", {
            viewerDid: BOB_DID,
            rowMode: "cleared",
            counters: bobCounters,
          });
          expect(bobFirstRead.status).toBe("ok");
          expect(bobFirstRead.demandState).toBe("Maintained");
          expect(bobFirstRead.records.length).toBe(50);
          expect(bobFirstRead.records[0].entityId).toBe("t-5001");
          expect(bobFirstRead.records[1].entityId).toBe("t-4995");
          expect(bobCounters.rowsVisited).toBe(55);
        } finally {
          host.close();
        }
      });

      it("evaluates real compiled `patterns/topics.tsx` + `patterns/profile-home.tsx` at N = 9,230 topics in O(K) (< 50 ms) across cold wake, multi-viewer, uncleared Visitor noninterference, post-write, and Topic Detail open", async () => {
        // Verifies all four O(K) surface evaluation optimizations end-to-end on
        // 9,230 topics persisted in on-disk SQLite with 10% `team-eng` rows,
        // links, comments, and `@top/N` cross-references.

        const packageRoot = fromFileUrl(new URL("../..", import.meta.url));
        const tempDir = await Deno.makeTempDir({
          prefix: "cf-space-host-9230-",
        });
        const host = await SpaceHost.create();
        try {
          host.setPrincipalClearance(ALICE_DEMO_DID, [
            "team-eng",
            "owner-private",
          ]);
          host.setPrincipalClearance(BOB_DEMO_DID, [
            "team-eng",
            "owner-private",
          ]);
          host.setPrincipalClearance(VISITOR_DEMO_DID, []);

          const [profilesSrc, topicsSrc] = await Promise.all([
            Deno.readTextFile(join(packageRoot, "patterns/profile-home.tsx")),
            Deno.readTextFile(join(packageRoot, "patterns/topics.tsx")),
          ]);

          await host.mountSpace({
            spaceId: "profiles",
            bundle: compilePatternSource({
              file: "patterns/profile-home.tsx",
              sourceText: profilesSrc,
            }),
            dbPath: join(tempDir, "profiles.sqlite"),
          });
          await host.mountSpace({
            spaceId: "topics",
            bundle: compilePatternSource({
              file: "patterns/topics.tsx",
              sourceText: topicsSrc,
            }),
            dbPath: join(tempDir, "topics.sqlite"),
            wishMap: { "#profile": "profiles" },
          });

          host.dispatchHandler("profiles", "createProfile", {
            callerDid: ALICE_DEMO_DID,
            args: { name: "Alice Chen", avatar: "🧭", bio: "Engineering Lead" },
          });
          host.dispatchHandler("profiles", "createProfile", {
            callerDid: BOB_DEMO_DID,
            args: { name: "Bob Rivera", avatar: "🛠️", bio: "Systems Engineer" },
          });

          const totalTopics = 9_230;
          const authors = [
            {
              kind: "person",
              name: "Alice Chen",
              principalDid: ALICE_DEMO_DID,
            },
            {
              kind: "person",
              name: "Bob Rivera",
              principalDid: BOB_DEMO_DID,
            },
          ] as const;

          const snapshotTopics = [];
          for (let n = 1; n <= totalTopics; n++) {
            const id = `top/${n}`;
            const author = authors[n % 2]!;
            const isTeam = n % 10 === 0 && n !== totalTopics;
            const baseSec = 1_765_000_000 + n * 60;
            const createdAt = new Date(baseSec * 1000).toISOString();
            const hasLink = n % 3 === 0 || n === totalTopics;
            const hasComment = n % 2 === 0 || n === totalTopics;
            const refsOther = n > 1 &&
              (n % 4 === 0 || n === totalTopics || n === totalTopics - 1);
            const refTarget = n === totalTopics - 1
              ? `top/${totalTopics}`
              : `top/${n - 1}`;

            snapshotTopics.push({
              id,
              numericId: n,
              address: `/of:fid1:topic9230_${String(n).padStart(8, "0")}`,
              title: `Topic ${id}`,
              body: refsOther
                ? `Specification for ${id} referencing @${refTarget}.`
                : `Specification for ${id}.`,
              author,
              createdAt,
              lastActivityAt: createdAt,
              links: hasLink
                ? [{
                  id: `lnk-${n}`,
                  kind: "pr",
                  url: `https://example.org/pr/${n}`,
                  label: `PR #${n}`,
                  addedBy: author,
                  addedAt: createdAt,
                }]
                : [],
              comments: hasComment
                ? [{
                  id: `cmt-${n}`,
                  body: `Review comment on ${id}.`,
                  author,
                  createdAt,
                }]
                : [],
              mentions: [],
              confidentiality: isTeam ? "team-eng" : "public",
            });
          }

          const snapshot = parseTopicsBoardSnapshot({
            spaceDid: "did:key:space:topics-9230",
            boardPieceId: "of:fid1:topics9230_root",
            capturedAt: "2026-12-10T00:00:00Z",
            topicCount: totalTopics,
            maxNumericId: totalTopics,
            topics: snapshotTopics,
          });
          const impSummary = importTopicsSnapshotIntoSpace(
            host,
            host.getSpace("topics"),
            snapshot,
          );
          expect(impSummary.importedTopics).toBe(9_230);
          expect(impSummary.importedLinks).toBeGreaterThan(3_000);
          expect(impSummary.importedComments).toBeGreaterThan(4_600);
          expect(impSummary.totalCrossrefs).toBeGreaterThan(2_300);

          // Warm board once so truncated checkpoints are written on `parkAllCold()`.
          host.evaluateSurface("topics", {
            viewerDid: ALICE_DEMO_DID,
            rowMode: "cleared",
          });
          host.parkAllCold();
          expect(host.getSpace("topics").tupleStore.isParkedCold()).toBe(true);

          // 1. Cold wake first `evaluateSurface("topics")` read (Alice).
          const tCold0 = performance.now();
          const coldAlice = host.evaluateSurface("topics", {
            viewerDid: ALICE_DEMO_DID,
            rowMode: "cleared",
          });
          const coldAliceMs = performance.now() - tCold0;

          expect(coldAlice.views.activeTopicsWindow.status).toBe("ok");
          expect(coldAlice.views.activeTopicsWindow.records).toHaveLength(50);
          expect(coldAlice.views.activeTopicsWindow.records[0].displayId).toBe(
            "top/9230",
          );
          // Inactive detail `cond` branch views and keyed `topicBacklinks` are omitted.
          expect(coldAlice.views.selectedTopicView).toBeUndefined();
          expect(coldAlice.views.topicLinksView).toBeUndefined();
          expect(coldAlice.views.topicCommentsView).toBeUndefined();
          expect(coldAlice.views.topicOutboundRefsView).toBeUndefined();
          expect(coldAlice.views.topicInboundRefsView).toBeUndefined();
          expect(coldAlice.views.topicBacklinks).toBeUndefined();
          expect(coldAlice.counters.rowsVisited).toBeLessThan(600);
          expect(coldAliceMs).toBeLessThan(50);

          // 2. Second viewer's first `evaluateSurface("topics")` read (Bob).
          const tBob0 = performance.now();
          const bobBoard = host.evaluateSurface("topics", {
            viewerDid: BOB_DEMO_DID,
            rowMode: "cleared",
          });
          const bobBoardMs = performance.now() - tBob0;

          expect(bobBoard.views.activeTopicsWindow.status).toBe("ok");
          expect(bobBoard.views.activeTopicsWindow.demandState).toBe(
            "Maintained",
          );
          expect(bobBoard.views.activeTopicsWindow.records).toHaveLength(50);
          expect(bobBoard.counters.rowsVisited).toBeLessThan(300);
          expect(bobBoardMs).toBeLessThan(50);

          // 3. Third viewer's uncleared `evaluateSurface("topics")` read (`Visitor`)
          // + Two-World Noninterference when a `team-eng` topic body changes.
          const tVisitor0 = performance.now();
          const visitorBefore = host.evaluateSurface("topics", {
            viewerDid: VISITOR_DEMO_DID,
            rowMode: "cleared",
          });
          const visitorBeforeMs = performance.now() - tVisitor0;

          expect(visitorBefore.views.activeTopicsWindow.status).toBe("ok");
          expect(visitorBefore.views.activeTopicsWindow.records).toHaveLength(
            50,
          );
          expect(
            visitorBefore.views.activeTopicsWindow.records.every(
              (r) => r.isTeamOnly === false,
            ),
          ).toBe(true);
          expect(visitorBefore.skipAuditRecords).toHaveLength(1);
          expect(
            visitorBefore.skipAuditRecords[0].skippedStrataCount,
          ).toBeGreaterThanOrEqual(4);
          expect(visitorBefore.counters.rowsVisited).toBeLessThan(300);
          expect(visitorBeforeMs).toBeLessThan(50);

          // Edit a top-window confidential `team-eng` topic (`top/9220`) and verify
          // `Visitor`'s public output rows exhibit two-world noninterference.
          host.dispatchHandler("topics", "setBody", {
            callerDid: BOB_DEMO_DID,
            nowMs: 1_765_553_210_000,
            args: {
              topicId: "top/9220",
              body: "Updated confidential engineering body for top/9220.",
            },
          });
          const tVisitorAfter0 = performance.now();
          const visitorAfter = host.evaluateSurface("topics", {
            viewerDid: VISITOR_DEMO_DID,
            rowMode: "cleared",
          });
          const visitorAfterMs = performance.now() - tVisitorAfter0;
          expect(visitorAfter.views.activeTopicsWindow.records).toEqual(
            visitorBefore.views.activeTopicsWindow.records,
          );
          expect(visitorAfter.counters.rowsVisited).toBeLessThan(300);
          expect(visitorAfterMs).toBeLessThan(50);

          // 4. Post-write `evaluateSurface("topics")` read right after `submitTopic`.
          host.dispatchHandler("topics", "submitTopic", {
            callerDid: ALICE_DEMO_DID,
            nowMs: 1_766_800_000_000,
            args: {
              title: "Live O(K) Verification Topic",
              body: "Follow-up referencing @top/9230.",
              isTeamOnly: false,
            },
          });

          const tPostWrite0 = performance.now();
          const postWriteAlice = host.evaluateSurface("topics", {
            viewerDid: ALICE_DEMO_DID,
            rowMode: "cleared",
          });
          const postWriteMs = performance.now() - tPostWrite0;

          expect(postWriteAlice.views.activeTopicsWindow.frontierHit).toBe(
            false,
          );
          expect(
            postWriteAlice.views.activeTopicsWindow.records[0].displayId,
          ).toBe("top/9231");
          expect(postWriteAlice.counters.rowsVisited).toBeLessThan(300);
          expect(postWriteMs).toBeLessThan(50);

          // 5. Opening `Topic Detail` (`selectedTopicId: "top/9230"`) for Alice & Bob.
          const tDetailAlice0 = performance.now();
          const detailAlice = host.evaluateSurface("topics", {
            viewerDid: ALICE_DEMO_DID,
            rowMode: "cleared",
            uiState: { viewMode: "detail", selectedTopicId: "top/9230" },
          });
          const detailAliceMs = performance.now() - tDetailAlice0;

          expect(detailAlice.views.selectedTopicView.records).toHaveLength(1);
          expect(detailAlice.views.selectedTopicView.records[0].displayId).toBe(
            "top/9230",
          );
          expect(detailAlice.views.topicLinksView.records).toHaveLength(1);
          expect(detailAlice.views.topicLinksView.records[0].url).toBe(
            "https://example.org/pr/9230",
          );
          expect(detailAlice.views.topicCommentsView.records).toHaveLength(1);
          expect(detailAlice.views.topicCommentsView.records[0].body).toBe(
            "Review comment on top/9230.",
          );
          expect(detailAlice.views.topicOutboundRefsView.records).toHaveLength(
            1,
          );
          expect(
            detailAlice.views.topicOutboundRefsView.records[0].targetTopicId,
          ).toBe("top/9229");
          expect(
            detailAlice.views.topicInboundRefsView.records.map(
              (r) => r.sourceTopicId,
            ),
          ).toEqual(["top/9229", "top/9231"]);
          expect(detailAlice.counters.rowsVisited).toBeLessThan(400);
          expect(detailAliceMs).toBeLessThan(50);

          const tDetailBob0 = performance.now();
          const detailBob = host.evaluateSurface("topics", {
            viewerDid: BOB_DEMO_DID,
            rowMode: "cleared",
            uiState: { viewMode: "detail", selectedTopicId: "top/9230" },
          });
          const detailBobMs = performance.now() - tDetailBob0;

          expect(detailBob.views.selectedTopicView.records).toHaveLength(1);
          expect(detailBob.views.topicLinksView.records).toHaveLength(1);
          expect(detailBob.views.topicCommentsView.records).toHaveLength(1);
          expect(detailBob.views.topicOutboundRefsView.records).toHaveLength(1);
          expect(
            detailBob.views.topicInboundRefsView.records.map(
              (r) => r.sourceTopicId,
            ),
          ).toEqual(["top/9229", "top/9231"]);
          expect(detailBob.counters.rowsVisited).toBeLessThan(400);
          expect(detailBobMs).toBeLessThan(50);
        } finally {
          host.close();
          await Deno.remove(tempDir, { recursive: true });
        }
      });
    });
  });
});
