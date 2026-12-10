/**
 * Validation Slice C: Cold-Open `Home` and `FabriChatRoom` delivery comparing
 * Mode A, Mode B, and Mode C over a `50 ms` RTT link with real file-backed
 * `SqliteTupleStore`s, `N = 100` vs. `N = 10,000` work-counter invariance,
 * first-time `Home` creation, and end-to-end `<TrustedSurface>` disclosure.
 */

import { join } from "@std/path";

import { cfcAtom } from "@commonfabric/api/cfc";

import {
  type ActorContext,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../src/cfc/mod.ts";
import { SimulatedRttTransport, SpaceActor } from "../src/federation/mod.ts";
import { DemandIvmEngine, type ViewDefinition } from "../src/ivm/mod.ts";
import { SpaceSecurityPlane, SqliteTupleStore } from "../src/store/mod.ts";
import {
  type CapabilityRef,
  type ColdLoadMode,
  type ConfClassId,
  createWorkCounters,
  type PlanBundle,
  type RelationSchema,
  type ScalarValue,
  type StoredTuple,
  type TupleStore,
  type TypedSsaFunction,
  type WorkCounters,
} from "../src/types.ts";
import {
  adoptModeCClientState,
  CfcTrustedRenderProfile,
  MAX_FIRST_SCREEN_WIRE_BYTES,
  MAX_MODE_B_SHIM_BYTES,
  MAX_MODE_C_COMPOSER_SHIM_BYTES,
  RebaseableOptimisticClient,
  ServerFirstScreenAssembler,
  SlotBindingHandle,
  stampModeBClientBootstrap,
  TrustedSurfaceHostChrome,
  TrustedSurfaceVerifier,
  VirtualKeysetWindow,
} from "../src/ui/mod.ts";
import {
  encodeBinaryTuple,
  getCompiledRuntimeWasmPath,
  WasmCoreEngine,
} from "../src/vm/mod.ts";

const ALICE = "did:key:z6MkSliceCAlice";
const BOB = "did:key:z6MkSliceCBob";
const HOME_SPACE_DID = "did:key:z6MkSliceCHome";
const PROFILE_SPACE_DID = "did:key:z6MkSliceCProfiles";
const CATALOG_SPACE_DID = "did:key:z6MkSliceCCatalog";
const HOME_PLAN_HASH =
  "blake3:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ROOM_PLAN_HASH =
  "blake3:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

const VISIBLE_ROOM_LIMIT = 50;
const COMPANION_PROFILE_COUNT = 5;
const HOME_CARD_COUNT = 8;

/** Surface evaluated in Slice C cold-open trials. */
export type ColdOpenSurfaceName = "Home" | "FabriChatRoom";

/** Configuration options for {@link runColdOpenSlice}. */
export interface ColdOpenSliceOptions {
  /** Number of interleaved trials per `(surface, scale, mode)` (`>= 5`, `7` default). */
  readonly pairs?: number;

  /** Optional temporary directory root; creates and cleans its own if omitted. */
  readonly tempRoot?: string;
}

/** Aggregated cold-open measurements for one `(surface, mode, N)` tuple. */
export interface ColdOpenModeSummary {
  /** Evaluated UI surface (`"Home"` or `"FabriChatRoom"`). */
  readonly surface: ColdOpenSurfaceName;

  /** Cold-load delivery mode (`"mode-a"`, `"mode-b"`, or `"mode-c"`). */
  readonly mode: ColdLoadMode;

  /** Total historical messages seeded in `FabriChatRoomSpace` (`100` or `10_000`). */
  readonly messageCountN: 100 | 10_000;

  /** Number of interleaved trials measured. */
  readonly trials: number;

  /** Median end-to-end time to interactive composer in milliseconds. */
  readonly medianMs: number;

  /** 95th-percentile end-to-end time to interactive composer in milliseconds. */
  readonly p95Ms: number;

  /** Median server `COLD` wake + query assembly time in milliseconds. */
  readonly serverWakeAndAssembleMedianMs: number;

  /** 95th-percentile server `COLD` wake + query assembly time in milliseconds. */
  readonly serverWakeAndAssembleP95Ms: number;

  /** Median client paint/adoption-to-interactive time in milliseconds. */
  readonly clientPaintToInteractiveMedianMs: number;

  /** 95th-percentile client paint/adoption-to-interactive time in milliseconds. */
  readonly clientPaintToInteractiveP95Ms: number;

  /** First-screen wire payload size in bytes (`<= 65_536`). */
  readonly wireBytes: number;

  /** Inline pre-WASM or pre-hydration shim size in bytes, when applicable. */
  readonly shimBytes?: number;

  /** Client-to-server application round trips traversed (`=== 1`). */
  readonly clientRoundTripCount: number;

  /** Client DOM slot mutations executed during adoption/bootstrap. */
  readonly domSlotMutations: number;

  /** Primary rows delivered on first screen. */
  readonly visibleRowCount: number;

  /** Companion rows delivered in parallel in the same `1` RTT. */
  readonly companionRowCount: number;

  /** Deterministic tuple visits recorded across primary and companion spaces. */
  readonly rowsVisited: number;

  /** Median Mode A cold client `.wasm` instantiation time in milliseconds. */
  readonly wasmInstantiationMedianMs?: number;

  /** Mode C `headChunk` flush offset in milliseconds (`25` ms uplink). */
  readonly headFlushAtMs?: number;

  /** Count of §18.4 `remote_load` slots blocked server-side in Mode B/C. */
  readonly blockedSlotCount?: number;
}

/** Scale-invariance check comparing `rowsVisited` at `N = 100` vs. `N = 10,000`. */
export interface ScaleInvarianceCheck {
  /** Evaluated UI surface. */
  readonly surface: ColdOpenSurfaceName;

  /** Cold-load delivery mode. */
  readonly mode: ColdLoadMode;

  /** Deterministic rows visited when room holds `100` messages. */
  readonly rowsVisitedAt100: number;

  /** Deterministic rows visited when room holds `10,000` messages. */
  readonly rowsVisitedAt10000: number;

  /** Whether `rowsVisitedAt10000 === rowsVisitedAt100`. */
  readonly invariant: boolean;
}

/** Metrics for the first-time `Home` 3-space creation journey. */
export interface FirstTimeHomeCreationReport {
  /** Number of trials executed on fresh on-disk stores. */
  readonly trials: number;

  /** Median end-to-end creation + bootstrap + onboarding time in milliseconds. */
  readonly medianMs: number;

  /** 95th-percentile end-to-end time in milliseconds. */
  readonly p95Ms: number;

  /** Number of distinct on-disk `SqliteTupleStore` WAL commits (`=== 3`). */
  readonly walCommitsCount: number;

  /** Total durable WAL batch records written per creation (`>= 3`). */
  readonly walRecordsWritten: number;

  /** Initial bootstrap wire payload size in bytes (`<= 65_536`). */
  readonly wireBytes: number;

  /** Client-to-server round trips traversed (`=== 1`). */
  readonly clientRoundTripCount: number;

  /** Whether an immediate client onboarding action queued cleanly. */
  readonly onboardingIntentQueued: boolean;

  /** The 3 space DIDs created (`Home`, `Profile`, `RoomCatalog`). */
  readonly spaceDidsCreated: readonly string[];
}

/** Metrics for the end-to-end `<TrustedSurface>` disclosure approval flow. */
export interface TrustedDisclosureApprovalReport {
  /** Number of approval trials executed. */
  readonly trials: number;

  /** Historical message count present in the backing `SqliteTupleStore`. */
  readonly historicalMessageCount: number;

  /** Median end-to-end approval latency over `50 ms` RTT in milliseconds. */
  readonly medianMs: number;

  /** 95th-percentile end-to-end approval latency in milliseconds. */
  readonly p95Ms: number;

  /** Median server `verifyGestureAtHead()` latency in microseconds (`< 50`). */
  readonly verifyGestureMedianUs: number;

  /** 95th-percentile server `verifyGestureAtHead()` latency in microseconds. */
  readonly verifyGestureP95Us: number;

  /** Client-to-server round trips traversed (`=== 1`). */
  readonly clientRoundTripCount: number;

  /** Durable grant/share WAL records written on commit (`>= 1`). */
  readonly walRecordsWritten: number;

  /** Whether tampered client-claimed arguments were ignored in favor of store values. */
  readonly tamperedArgsIgnored: boolean;

  /** Whether §8.2.5 `VerifyReceiptFresh` passed on foreign space receipts. */
  readonly receiptFreshVerified: boolean;

  /** Whether the cross-space share grant and disclosure record committed durably. */
  readonly grantCommitted: boolean;
}

/** Full Validation Slice C report returned by {@link runColdOpenSlice}. */
export interface ColdOpenSliceReport {
  /** Number of interleaved trials executed per configuration. */
  readonly pairs: number;

  /** Simulated client-server full round-trip time in milliseconds (`50`). */
  readonly rttMs: number;

  /** Byte length of the compiled `compiled_runtime_core.wasm` client artifact. */
  readonly wasmModuleByteLength: number;

  /** Mode A vs. B vs. C comparison across `Home` and `FabriChatRoom` at `N = 100` and `10,000`. */
  readonly modeComparisons: readonly ColdOpenModeSummary[];

  /** Explicit `rowsVisitedAt100 === rowsVisitedAt10000` invariance checks. */
  readonly scaleInvarianceChecks: readonly ScaleInvarianceCheck[];

  /** First-time `Home` + `Profile` + `RoomCatalog` creation metrics. */
  readonly firstTimeHomeCreation: FirstTimeHomeCreationReport;

  /** End-to-end `<TrustedSurface>` cross-space disclosure approval metrics. */
  readonly trustedDisclosureApproval: TrustedDisclosureApprovalReport;
}

interface SocialGraphFixtures {
  readonly homeStore: SqliteTupleStore;
  readonly profileStore: SqliteTupleStore;
  readonly catalogStore: SqliteTupleStore;
  readonly roomStore: SqliteTupleStore;
  readonly homeCfc: SplitCfcEngine;
  readonly profileCfc: SplitCfcEngine;
  readonly catalogCfc: SplitCfcEngine;
  readonly roomCfc: SplitCfcEngine;
  readonly homeBundle: PlanBundle;
  readonly roomBundle: PlanBundle;
  readonly profileBundle: PlanBundle;
  readonly catalogBundle: PlanBundle;
  readonly homeViewDef: ViewDefinition;
  readonly profileViewDef: ViewDefinition;
  readonly catalogViewDef: ViewDefinition;
  readonly roomViewDef: ViewDefinition;
  readonly roomSchema: RelationSchema;
  readonly closeAll: () => void;
}

interface TrialMeasurement {
  readonly totalMs: number;
  readonly serverWakeAndAssembleMs: number;
  readonly clientPaintToInteractiveMs: number;
  readonly wireBytes: number;
  readonly shimBytes?: number;
  readonly clientRoundTripCount: number;
  readonly domSlotMutations: number;
  readonly visibleRowCount: number;
  readonly companionRowCount: number;
  readonly rowsVisited: number;
  readonly wasmInstantiationMs?: number;
  readonly headFlushAtMs?: number;
  readonly blockedSlotCount?: number;
}

const CLIENT_KERNEL_FN: TypedSsaFunction = {
  name: "slot_decode_guard",
  role: "kernel",
  paramTypes: ["i64"],
  returnType: "i64",
  registerCount: 2,
  maxFuel: 32,
  declaredReadRelations: [],
  declaredWriteRelations: [],
  instructions: [
    { op: "load_arg", dst: 0, argIndex: 0, expectedType: "i64" },
    { op: "const_i64", dst: 1, value: 1n },
    { op: "add_i64", dst: 0, lhs: 0, rhs: 1 },
    { op: "ret", src: 0 },
  ],
};

function computeMedian(values: readonly number[]): number {
  const sorted = values.slice().sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) {
    return sorted[mid];
  }
  return (sorted[mid - 1] + sorted[mid]) / 2;
}

function computeP95(values: readonly number[]): number {
  const sorted = values.slice().sort((a, b) => a - b);
  const idx = Math.min(
    sorted.length - 1,
    Math.max(0, Math.ceil(0.95 * sorted.length) - 1),
  );
  return sorted[idx];
}

function actorContext(principal: string, nowSec = 2_000): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function makeTuple(
  relationId: number,
  primaryKey: string,
  values: readonly ScalarValue[],
  seq: number,
  confId: ConfClassId = PUBLIC_CONF_ID,
): StoredTuple {
  const slots = values.map((_v, slotId) => ({
    slotId,
    confId,
    integId: EMPTY_INTEG_ID,
    lastSlotWriteSeq: seq,
  }));
  const base: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header: createRowLabelHeader({
      declaredConfId: confId,
      derivedConfId: confId,
      shapeConfId: confId,
    }),
    slots,
    values,
  };
  return {
    ...base,
    encodedBytes: encodeBinaryTuple(base),
  };
}

function makeSocialGraphSchemas(secretConfId: ConfClassId): {
  readonly homeSchema: RelationSchema;
  readonly profileSchema: RelationSchema;
  readonly catalogSchema: RelationSchema;
  readonly roomSchema: RelationSchema;
} {
  const homeSchema: RelationSchema = {
    relationId: 1,
    descriptorId: 1,
    name: "home_cards",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "title", kind: "utf8", nullable: false },
      { slotId: 2, fieldUid: 3, name: "roomCap", kind: "cap", nullable: false },
      { slotId: 3, fieldUid: 4, name: "avatar", kind: "utf8", nullable: false },
      { slotId: 4, fieldUid: 5, name: "rank", kind: "i64", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };

  const profileSchema: RelationSchema = {
    relationId: 2,
    descriptorId: 1,
    name: "author_profiles",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      {
        slotId: 1,
        fieldUid: 2,
        name: "displayName",
        kind: "utf8",
        nullable: false,
      },
      { slotId: 2, fieldUid: 3, name: "badge", kind: "utf8", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };

  const catalogSchema: RelationSchema = {
    relationId: 3,
    descriptorId: 1,
    name: "room_catalog",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      {
        slotId: 1,
        fieldUid: 2,
        name: "roomName",
        kind: "utf8",
        nullable: false,
      },
      { slotId: 2, fieldUid: 3, name: "roomCap", kind: "cap", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };

  const roomSchema: RelationSchema = {
    relationId: 4,
    descriptorId: 1,
    name: "chat_messages",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "body", kind: "utf8", nullable: false },
      {
        slotId: 2,
        fieldUid: 3,
        name: "authorCap",
        kind: "cap",
        nullable: true,
      },
      { slotId: 3, fieldUid: 4, name: "avatar", kind: "utf8", nullable: false },
      {
        slotId: 4,
        fieldUid: 5,
        name: "seqOrder",
        kind: "i64",
        nullable: false,
      },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: secretConfId,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE, BOB],
  };

  return { homeSchema, profileSchema, catalogSchema, roomSchema };
}

function seedSocialGraphFixtures(
  baseDir: string,
  messageCountN: 100 | 10_000,
): SocialGraphFixtures {
  const roomSpaceDid = `did:key:z6MkSliceCRoom_${messageCountN}`;
  const homeStore = new SqliteTupleStore({
    spaceDid: HOME_SPACE_DID,
    dbPath: join(baseDir, "home.sqlite"),
  });
  const profileStore = new SqliteTupleStore({
    spaceDid: PROFILE_SPACE_DID,
    dbPath: join(baseDir, "profiles.sqlite"),
  });
  const catalogStore = new SqliteTupleStore({
    spaceDid: CATALOG_SPACE_DID,
    dbPath: join(baseDir, "catalog.sqlite"),
  });
  const roomStore = new SqliteTupleStore({
    spaceDid: roomSpaceDid,
    dbPath: join(baseDir, "room.sqlite"),
  });

  const homeCfc = new SplitCfcEngine();
  const profileCfc = new SplitCfcEngine();
  const catalogCfc = new SplitCfcEngine();
  const roomCfc = new SplitCfcEngine();

  const secretConfId = roomCfc.confInterner.intern([cfcAtom.user(ALICE)]);
  const { homeSchema, profileSchema, catalogSchema, roomSchema } =
    makeSocialGraphSchemas(secretConfId);

  homeStore.registerSchema(homeSchema);
  profileStore.registerSchema(profileSchema);
  catalogStore.registerSchema(catalogSchema);
  roomStore.registerSchema(roomSchema);

  const homeDeltas = [];
  const catalogDeltas = [];
  for (let i = 1; i <= HOME_CARD_COUNT; i++) {
    const pk = `room_${String(i).padStart(2, "0")}`;
    const roomCap: CapabilityRef = {
      kind: "cap",
      right: "read",
      handleId: pk,
      targetSpaceDid: roomSpaceDid,
      linkConfId: PUBLIC_CONF_ID,
      linkIntegId: EMPTY_INTEG_ID,
    };
    homeDeltas.push({
      relationId: 1,
      weight: 1 as const,
      tuple: makeTuple(
        1,
        `card_${String(i).padStart(2, "0")}`,
        [
          `card_${String(i).padStart(2, "0")}`,
          `Space Room ${i}`,
          roomCap,
          "https://cdn.commonfabric.test/room-icon.png",
          BigInt(i),
        ],
        1,
      ),
    });
    catalogDeltas.push({
      relationId: 3,
      weight: 1 as const,
      tuple: makeTuple(
        3,
        pk,
        [pk, `FabriChat #${i}`, roomCap],
        1,
      ),
    });
  }
  homeStore.commitWave({
    eventId: "seed-home",
    actorDid: ALICE,
    timeSec: 2_000,
    partition: { kind: "space" },
    deltas: homeDeltas,
    stagedOutboxIntents: [],
  });
  catalogStore.commitWave({
    eventId: "seed-catalog",
    actorDid: ALICE,
    timeSec: 2_000,
    partition: { kind: "space" },
    deltas: catalogDeltas,
    stagedOutboxIntents: [],
  });

  const profileDeltas = [];
  for (let b = 1; b <= COMPANION_PROFILE_COUNT; b++) {
    profileDeltas.push({
      relationId: 2,
      weight: 1 as const,
      tuple: makeTuple(
        2,
        `author_${b}`,
        [`author_${b}`, `Author ${b}`, "verified"],
        1,
      ),
    });
  }
  profileStore.commitWave({
    eventId: "seed-profiles",
    actorDid: ALICE,
    timeSec: 2_000,
    partition: { kind: "space" },
    deltas: profileDeltas,
    stagedOutboxIntents: [],
  });

  // Seed N historical room messages in chunked waves so N = 10,000 commits fast.
  const chunkSize = 1_000;
  for (let start = 1; start <= messageCountN; start += chunkSize) {
    const end = Math.min(messageCountN, start + chunkSize - 1);
    const msgDeltas = [];
    for (let i = start; i <= end; i++) {
      const pk = `m_${String(i).padStart(5, "0")}`;
      const authorCap: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: `author_${((i - 1) % COMPANION_PROFILE_COUNT) + 1}`,
        targetSpaceDid: PROFILE_SPACE_DID,
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };
      // Include one untrusted remote avatar in the visible top-K window so Mode B/C enforce §18.4.
      const avatarUrl = i === messageCountN - 2
        ? '<img src="https://evil.test/tracker.png">'
        : "https://cdn.commonfabric.test/avatar.png";
      msgDeltas.push({
        relationId: 4,
        weight: 1 as const,
        tuple: makeTuple(
          4,
          pk,
          [pk, `Message #${i}`, authorCap, avatarUrl, BigInt(i)],
          Math.ceil(i / chunkSize),
        ),
      });
    }
    roomStore.commitWave({
      eventId: `seed-room-${start}-${end}`,
      actorDid: ALICE,
      timeSec: 2_000,
      partition: { kind: "space" },
      deltas: msgDeltas,
      stagedOutboxIntents: [],
    });
  }

  const homeViewDef: ViewDefinition = {
    viewId: "op_home",
    planHash: HOME_PLAN_HASH,
    rootOperatorId: "op_home",
    skipPolicies: { 1: "audited" },
    operators: [
      { kind: "scan", operatorId: "scan_home", relationId: 1 },
      {
        kind: "top_k",
        operatorId: "op_home",
        inputId: "scan_home",
        orderBySlot: 4,
        direction: "desc",
        limit: HOME_CARD_COUNT,
      },
    ],
  };

  const profileViewDef: ViewDefinition = {
    viewId: "op_profiles",
    planHash: HOME_PLAN_HASH,
    rootOperatorId: "op_profiles",
    skipPolicies: { 2: "audited" },
    operators: [{ kind: "scan", operatorId: "op_profiles", relationId: 2 }],
  };

  const catalogViewDef: ViewDefinition = {
    viewId: "op_catalog",
    planHash: HOME_PLAN_HASH,
    rootOperatorId: "op_catalog",
    skipPolicies: { 3: "audited" },
    operators: [{ kind: "scan", operatorId: "op_catalog", relationId: 3 }],
  };

  const roomViewDef: ViewDefinition = {
    viewId: "op_messages",
    planHash: ROOM_PLAN_HASH,
    rootOperatorId: "op_messages",
    skipPolicies: { 4: "audited" },
    operators: [
      { kind: "scan", operatorId: "scan_messages", relationId: 4 },
      {
        kind: "top_k",
        operatorId: "op_messages",
        inputId: "scan_messages",
        orderBySlot: 4,
        direction: "desc",
        limit: VISIBLE_ROOM_LIMIT,
      },
    ],
  };

  const homeBundle: PlanBundle = {
    planHash: HOME_PLAN_HASH,
    patternName: "Home",
    pieceCodeEpoch: 1,
    executionProfileCid: HOME_PLAN_HASH,
    relations: [homeSchema],
    operators: homeViewDef.operators,
    functions: [CLIENT_KERNEL_FN],
    surfaces: [{
      surfaceId: "Home",
      trusted: false,
      sourceOperatorId: "op_home",
      htmlTemplate: "<cf-screen></cf-screen>",
      slotBindings: [
        { holeName: "title", slotId: 1, sinkClass: "display" },
        { holeName: "avatar", slotId: 3, sinkClass: "remote_load" },
      ],
      userInputSlots: ["quickJump"],
      firstScreenCompanionEdges: [
        {
          edgeName: "profiles",
          targetSpaceDid: PROFILE_SPACE_DID,
          subPlanOperatorId: "op_profiles",
        },
        {
          edgeName: "roomCatalog",
          targetSpaceDid: CATALOG_SPACE_DID,
          subPlanOperatorId: "op_catalog",
        },
      ],
    }],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
  };

  const profileBundle: PlanBundle = {
    planHash: HOME_PLAN_HASH,
    patternName: "ProfileDirectory",
    pieceCodeEpoch: 1,
    executionProfileCid: HOME_PLAN_HASH,
    relations: [profileSchema],
    operators: profileViewDef.operators,
    functions: [],
    surfaces: [],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
  };

  const catalogBundle: PlanBundle = {
    planHash: HOME_PLAN_HASH,
    patternName: "RoomCatalog",
    pieceCodeEpoch: 1,
    executionProfileCid: HOME_PLAN_HASH,
    relations: [catalogSchema],
    operators: catalogViewDef.operators,
    functions: [],
    surfaces: [],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
  };

  const roomBundle: PlanBundle = {
    planHash: ROOM_PLAN_HASH,
    patternName: "FabriChatRoom",
    pieceCodeEpoch: 1,
    executionProfileCid: ROOM_PLAN_HASH,
    relations: [roomSchema],
    operators: roomViewDef.operators,
    functions: [CLIENT_KERNEL_FN],
    surfaces: [{
      surfaceId: "FabriChatRoom",
      trusted: false,
      sourceOperatorId: "op_messages",
      htmlTemplate: "<cf-screen></cf-screen>",
      slotBindings: [
        { holeName: "body", slotId: 1, sinkClass: "display" },
        { holeName: "avatar", slotId: 3, sinkClass: "remote_load" },
      ],
      userInputSlots: ["composerDraft"],
      firstScreenCompanionEdges: [{
        edgeName: "authorProfiles",
        targetSpaceDid: PROFILE_SPACE_DID,
        subPlanOperatorId: "op_profiles",
      }],
    }],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
  };

  // Persist disposable Tier-1 mat checkpoints so COLD wakes replay zero-scan.
  const homeIvm = new DemandIvmEngine(homeStore, homeCfc);
  homeIvm.registerView(homeViewDef);
  homeIvm.acquireLease("op_home");
  homeIvm.saveCheckpoint("op_home");
  homeIvm.releaseLease("op_home");

  const profileIvm = new DemandIvmEngine(profileStore, profileCfc);
  profileIvm.registerView(profileViewDef);
  profileIvm.acquireLease("op_profiles");
  profileIvm.saveCheckpoint("op_profiles");
  profileIvm.releaseLease("op_profiles");

  const catalogIvm = new DemandIvmEngine(catalogStore, catalogCfc);
  catalogIvm.registerView(catalogViewDef);
  catalogIvm.acquireLease("op_catalog");
  catalogIvm.saveCheckpoint("op_catalog");
  catalogIvm.releaseLease("op_catalog");

  const roomIvm = new DemandIvmEngine(roomStore, roomCfc);
  roomIvm.registerView(roomViewDef);
  roomIvm.acquireLease("op_messages");
  roomIvm.saveCheckpoint("op_messages");
  roomIvm.releaseLease("op_messages");

  // Materialize profile checkpoint under ROOM_PLAN_HASH as well for FabriChatRoom companion pulls.
  const profileRoomView: ViewDefinition = {
    ...profileViewDef,
    planHash: ROOM_PLAN_HASH,
  };
  profileIvm.registerView({
    ...profileRoomView,
    viewId: "op_profiles_room",
  });
  profileStore.saveMatCheckpoint(
    "op_profiles",
    ROOM_PLAN_HASH,
    profileStore.headSeq(),
    profileStore.loadMatCheckpoint("op_profiles", HOME_PLAN_HASH)!.payload,
  );

  return {
    homeStore,
    profileStore,
    catalogStore,
    roomStore,
    homeCfc,
    profileCfc,
    catalogCfc,
    roomCfc,
    homeBundle,
    roomBundle,
    profileBundle,
    catalogBundle,
    homeViewDef,
    profileViewDef,
    catalogViewDef,
    roomViewDef,
    roomSchema,
    closeAll: () => {
      homeStore.close();
      profileStore.close();
      catalogStore.close();
      roomStore.close();
    },
  };
}

/**
 * Wraps a parked `SqliteTupleStore` for a fresh `DemandIvmEngine` so Regime 5
 * checkpoint restoration runs even when `ServerFirstScreenAssembler` calls
 * `wakeFromCold()` on the underlying store immediately prior to `ivm.pull()`.
 */
function createColdWakeRestoreStoreView(store: SqliteTupleStore): TupleStore {
  let pendingIvmColdRestore = store.isParkedCold();
  return {
    get spaceDid() {
      return store.spaceDid;
    },
    headSeq: () => store.headSeq(),
    userHeadSeq: (ownerDid) => store.userHeadSeq(ownerDid),
    currentLtHashHex: () => store.currentLtHashHex(),
    currentMmrRootHex: () => store.currentMmrRootHex(),
    registerSchema: (schema) => store.registerSchema(schema),
    commitWave: (wave, counters) => store.commitWave(wave, counters),
    commitGroup: (waves, counters) => store.commitGroup(waves, counters),
    getTuple: (relationId, primaryKey, options) =>
      store.getTuple(relationId, primaryKey, options),
    scanRelation: (relationId, options) =>
      store.scanRelation(relationId, options),
    probeByTargetCap: (relationId, targetHandleId, counters) =>
      store.probeByTargetCap(relationId, targetHandleId, counters),
    readAspectDeltasSince: (relationId, sinceSeq, counters) =>
      store.readAspectDeltasSince(relationId, sinceSeq, counters),
    pendingOutboxIntents: () => store.pendingOutboxIntents(),
    egressOutcomes: () => store.egressOutcomes(),
    saveMatCheckpoint: (key, planHash, atSeq, payload) =>
      store.saveMatCheckpoint(key, planHash, atSeq, payload),
    loadMatCheckpoint: (key, expectedPlanHash) =>
      store.loadMatCheckpoint(key, expectedPlanHash),
    parkCold: () => {
      pendingIvmColdRestore = false;
      store.parkCold();
    },
    wakeFromCold: () => {
      pendingIvmColdRestore = false;
      store.wakeFromCold();
    },
    isParkedCold: () => pendingIvmColdRestore || store.isParkedCold(),
    close: () => store.close(),
  };
}

function parkAllAndCreateColdAssembler(
  fixtures: SocialGraphFixtures,
  surface: ColdOpenSurfaceName,
): ServerFirstScreenAssembler {
  fixtures.homeStore.parkCold();
  fixtures.profileStore.parkCold();
  fixtures.catalogStore.parkCold();
  fixtures.roomStore.parkCold();

  // Construct fresh engines with zero warm mat state in RAM.
  const freshHomeCfc = new SplitCfcEngine();
  const freshProfileCfc = new SplitCfcEngine();
  const freshCatalogCfc = new SplitCfcEngine();
  const freshRoomCfc = new SplitCfcEngine();

  const homeIvm = new DemandIvmEngine(
    createColdWakeRestoreStoreView(fixtures.homeStore),
    freshHomeCfc,
  );
  homeIvm.registerView(fixtures.homeViewDef);

  const profileIvm = new DemandIvmEngine(
    createColdWakeRestoreStoreView(fixtures.profileStore),
    freshProfileCfc,
  );
  profileIvm.registerView(
    surface === "Home"
      ? fixtures.profileViewDef
      : { ...fixtures.profileViewDef, planHash: ROOM_PLAN_HASH },
  );

  const catalogIvm = new DemandIvmEngine(
    createColdWakeRestoreStoreView(fixtures.catalogStore),
    freshCatalogCfc,
  );
  catalogIvm.registerView(fixtures.catalogViewDef);

  const roomIvm = new DemandIvmEngine(
    createColdWakeRestoreStoreView(fixtures.roomStore),
    freshRoomCfc,
  );
  roomIvm.registerView(fixtures.roomViewDef);

  const primaryCfc = surface === "Home" ? freshHomeCfc : freshRoomCfc;
  const renderProfile = new CfcTrustedRenderProfile(primaryCfc, {
    allowedRemoteOrigins: ["https://cdn.commonfabric.test"],
  });

  if (surface === "Home") {
    return new ServerFirstScreenAssembler({
      primarySpace: {
        spaceDid: HOME_SPACE_DID,
        store: fixtures.homeStore,
        ivm: homeIvm,
        cfcEngine: freshHomeCfc,
        bundle: fixtures.homeBundle,
      },
      companionSpaces: {
        [PROFILE_SPACE_DID]: {
          spaceDid: PROFILE_SPACE_DID,
          store: fixtures.profileStore,
          ivm: profileIvm,
          cfcEngine: freshProfileCfc,
          bundle: fixtures.profileBundle,
        },
        [CATALOG_SPACE_DID]: {
          spaceDid: CATALOG_SPACE_DID,
          store: fixtures.catalogStore,
          ivm: catalogIvm,
          cfcEngine: freshCatalogCfc,
          bundle: fixtures.catalogBundle,
        },
      },
      renderProfile,
    });
  }

  return new ServerFirstScreenAssembler({
    primarySpace: {
      spaceDid: fixtures.roomStore.spaceDid,
      store: fixtures.roomStore,
      ivm: roomIvm,
      cfcEngine: freshRoomCfc,
      bundle: fixtures.roomBundle,
    },
    companionSpaces: {
      [PROFILE_SPACE_DID]: {
        spaceDid: PROFILE_SPACE_DID,
        store: fixtures.profileStore,
        ivm: profileIvm,
        cfcEngine: freshProfileCfc,
        bundle: fixtures.profileBundle,
      },
    },
    renderProfile,
  });
}

async function runSingleColdTrial(
  fixtures: SocialGraphFixtures,
  surface: ColdOpenSurfaceName,
  mode: ColdLoadMode,
  trialIndex: number,
): Promise<TrialMeasurement> {
  const assembler = parkAllAndCreateColdAssembler(fixtures, surface);
  if (
    !fixtures.homeStore.isParkedCold() ||
    !fixtures.profileStore.isParkedCold() ||
    !fixtures.catalogStore.isParkedCold() ||
    !fixtures.roomStore.isParkedCold()
  ) {
    throw new Error("Expected all stores parked COLD prior to cold-open trial");
  }

  const transport = new SimulatedRttTransport({
    oneWayLatencyMs: 25,
    target: "client",
  });
  const counters: WorkCounters = createWorkCounters();
  const sessionId = `sess-${surface}-${mode}-${trialIndex}`;
  const req = {
    sessionId,
    surfaceId: surface,
    actorContext: actorContext(ALICE),
    viewerLocale: "en-US",
    viewerTimezone: "America/Los_Angeles",
    oneWayRttMs: 25,
    counters,
  };

  if (mode === "mode-a") {
    const rpc = await transport.callRpc(() => assembler.assembleModeA(req));
    const frame = rpc.value;

    // Client starts with 0 cached .wasm instances and 0 cached tuples.
    const clientStart = performance.now();
    const wasmStart = performance.now();
    const wasm = await WasmCoreEngine.create();
    const wasmInstantiationMs = performance.now() - wasmStart;
    wasm.executeFunction({
      func: CLIENT_KERNEL_FN,
      eventId: `boot-${trialIndex}`,
      args: [{
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        value: BigInt(frame.primaryRows.length),
      }],
    });

    const viewport = new VirtualKeysetWindow<typeof frame.primaryRows[number]>({
      viewportSize: VISIBLE_ROOM_LIMIT,
      overscan: 5,
      getKey: (row) => row.primaryKey,
    });
    viewport.setItems(frame.primaryRows);

    const handles = new Map<string, SlotBindingHandle<string>>();
    for (const row of viewport.currentSnapshot().mountedRows) {
      handles.set(
        row.primaryKey,
        new SlotBindingHandle<string>(
          `${row.primaryKey}:slot_1`,
          String(row.values[1] ?? ""),
        ),
      );
    }
    const optimistic = new RebaseableOptimisticClient(
      frame.renderSeqVector[fixtures.roomStore.spaceDid] ?? 1,
      frame.primaryRows.map((r) => ({ key: r.primaryKey, row: r })),
    );
    const composerSlot = new SlotBindingHandle<string>("composer", "");
    composerSlot.applyLocalGesture("Ready", counters);
    const clientPaintToInteractiveMs = performance.now() - clientStart;

    let companionRowCount = 0;
    for (const rows of Object.values(frame.companionRows)) {
      companionRowCount += rows.length;
    }

    if (
      frame.wireByteLength > MAX_FIRST_SCREEN_WIRE_BYTES ||
      optimistic.confirmedRows().length !== frame.primaryRows.length
    ) {
      throw new Error("Mode A invariants violated");
    }

    return {
      totalMs: rpc.simulatedNetworkMs + rpc.computeMs +
        clientPaintToInteractiveMs,
      serverWakeAndAssembleMs: frame.assemblyLatencyMs,
      clientPaintToInteractiveMs,
      wireBytes: frame.wireByteLength,
      clientRoundTripCount: counters.clientRoundTripCount,
      domSlotMutations: counters.domSlotMutations,
      visibleRowCount: frame.primaryRows.length,
      companionRowCount,
      rowsVisited: counters.rowsVisited,
      wasmInstantiationMs,
    };
  }

  if (mode === "mode-b") {
    const rpc = await transport.callRpc(() => assembler.assembleModeB(req));
    const frame = rpc.value;

    const clientStart = performance.now();
    const stamped = stampModeBClientBootstrap(frame);
    stamped.composerQueue.enqueueIntent("Pre-WASM composer draft");
    const clientPaintToInteractiveMs = performance.now() - clientStart;

    let companionRowCount = 0;
    for (const rows of Object.values(frame.companionRows)) {
      companionRowCount += rows.length;
    }

    if (
      frame.shimByteLength >= MAX_MODE_B_SHIM_BYTES ||
      frame.wireByteLength > MAX_FIRST_SCREEN_WIRE_BYTES
    ) {
      throw new Error("Mode B wire or shim budget exceeded");
    }

    return {
      totalMs: rpc.simulatedNetworkMs + rpc.computeMs +
        clientPaintToInteractiveMs,
      serverWakeAndAssembleMs: frame.assemblyLatencyMs,
      clientPaintToInteractiveMs,
      wireBytes: frame.wireByteLength,
      shimBytes: frame.shimByteLength,
      clientRoundTripCount: counters.clientRoundTripCount,
      domSlotMutations: counters.domSlotMutations,
      visibleRowCount: frame.boundRows.length,
      companionRowCount,
      rowsVisited: counters.rowsVisited,
    };
  }

  // Mode C: 25 ms uplink -> immediate headChunk flush while DBs remain COLD ->
  // server wake + DSD body + adoption chunk -> 25 ms downlink -> 0-mutation adopt.
  const stream = assembler.streamModeC(req);
  const uplinkRes = await transport.sendOneWay(async () => {
    const first = await stream.next();
    if (first.done || first.value.kind !== "head") {
      throw new Error("Expected Mode C headChunk before DB wake");
    }
    if (
      !fixtures.homeStore.isParkedCold() ||
      !fixtures.roomStore.isParkedCold()
    ) {
      throw new Error("DB woke before Mode C headChunk flushed");
    }
    return first.value;
  });
  const headChunk = uplinkRes.value;

  const downlinkRes = await transport.sendOneWay(async () => {
    const second = await stream.next();
    const third = await stream.next();
    if (
      second.done ||
      second.value.kind !== "dsd-body" ||
      third.done ||
      third.value.kind !== "adoption"
    ) {
      throw new Error("Expected Mode C dsd-body and adoption chunks");
    }
    return {
      dsdBodyChunk: second.value,
      adoptionChunk: third.value,
    };
  });

  const { dsdBodyChunk, adoptionChunk } = downlinkRes.value;
  const clientStart = performance.now();
  const replayed: string[] = [];
  const adopted = adoptModeCClientState(
    { headChunk, dsdBodyChunk, adoptionChunk },
    {
      preHydrationComposerIntents: [{ text: "Pre-hydration message" }],
      onReplayComposerIntent: (intent) => {
        replayed.push(intent.text);
      },
      counters,
    },
  );
  const clientPaintToInteractiveMs = performance.now() - clientStart;

  if (
    adoptionChunk.composerShimByteLength >= MAX_MODE_C_COMPOSER_SHIM_BYTES ||
    adopted.domSlotMutations !== 0 ||
    adopted.roundTripsAdded !== 0 ||
    replayed.length !== 1
  ) {
    throw new Error("Mode C zero-mutation adoption invariants violated");
  }

  const totalWireBytes = headChunk.byteLength + dsdBodyChunk.byteLength +
    adoptionChunk.wireByteLength;
  if (totalWireBytes > MAX_FIRST_SCREEN_WIRE_BYTES) {
    throw new Error(
      `Mode C wire payload ${totalWireBytes} exceeded ${MAX_FIRST_SCREEN_WIRE_BYTES}`,
    );
  }

  let companionRowCount = 0;
  for (const rows of Object.values(adoptionChunk.companionRows)) {
    companionRowCount += rows.length;
  }

  return {
    totalMs: uplinkRes.simulatedNetworkMs +
      downlinkRes.simulatedNetworkMs +
      adoptionChunk.assemblyLatencyMs +
      clientPaintToInteractiveMs,
    serverWakeAndAssembleMs: adoptionChunk.assemblyLatencyMs,
    clientPaintToInteractiveMs,
    wireBytes: totalWireBytes,
    shimBytes: adoptionChunk.composerShimByteLength,
    clientRoundTripCount: counters.clientRoundTripCount,
    domSlotMutations: counters.domSlotMutations,
    visibleRowCount: adoptionChunk.initialRows.length,
    companionRowCount,
    rowsVisited: counters.rowsVisited,
    headFlushAtMs: headChunk.flushedAtMs,
    blockedSlotCount: dsdBodyChunk.blockedSlotCount,
  };
}

function summarizeTrials(
  surface: ColdOpenSurfaceName,
  mode: ColdLoadMode,
  messageCountN: 100 | 10_000,
  samples: readonly TrialMeasurement[],
): ColdOpenModeSummary {
  const totals = samples.map((s) => s.totalMs);
  const serverTimes = samples.map((s) => s.serverWakeAndAssembleMs);
  const clientTimes = samples.map((s) => s.clientPaintToInteractiveMs);
  const wasmTimes = samples
    .map((s) => s.wasmInstantiationMs)
    .filter((v): v is number => v !== undefined);

  const first = samples[0];
  return {
    surface,
    mode,
    messageCountN,
    trials: samples.length,
    medianMs: computeMedian(totals),
    p95Ms: computeP95(totals),
    serverWakeAndAssembleMedianMs: computeMedian(serverTimes),
    serverWakeAndAssembleP95Ms: computeP95(serverTimes),
    clientPaintToInteractiveMedianMs: computeMedian(clientTimes),
    clientPaintToInteractiveP95Ms: computeP95(clientTimes),
    wireBytes: first.wireBytes,
    ...(first.shimBytes !== undefined ? { shimBytes: first.shimBytes } : {}),
    clientRoundTripCount: first.clientRoundTripCount,
    domSlotMutations: first.domSlotMutations,
    visibleRowCount: first.visibleRowCount,
    companionRowCount: first.companionRowCount,
    rowsVisited: first.rowsVisited,
    ...(wasmTimes.length > 0
      ? { wasmInstantiationMedianMs: computeMedian(wasmTimes) }
      : {}),
    ...(first.headFlushAtMs !== undefined
      ? { headFlushAtMs: first.headFlushAtMs }
      : {}),
    ...(first.blockedSlotCount !== undefined
      ? { blockedSlotCount: first.blockedSlotCount }
      : {}),
  };
}

async function runFirstTimeHomeCreationTrials(
  baseDir: string,
  pairs: number,
): Promise<FirstTimeHomeCreationReport> {
  const durations: number[] = [];
  let wireBytes = 0;
  let walRecordsWritten = 0;
  let clientRoundTripCount = 0;
  let onboardingIntentQueued = false;
  let createdDids: readonly string[] = [];

  for (let t = 0; t < pairs; t++) {
    const trialDir = join(baseDir, `first-home-${t}`);
    const counters = createWorkCounters();
    const transport = new SimulatedRttTransport({
      oneWayLatencyMs: 25,
      target: "client",
    });

    const homeDid = `did:key:z6MkNewHome_${t}`;
    const profileDid = `did:key:z6MkNewProfile_${t}`;
    const catalogDid = `did:key:z6MkNewCatalog_${t}`;

    const rpc = await transport.callRpc(() => {
      const homeStore = new SqliteTupleStore({
        spaceDid: homeDid,
        dbPath: join(trialDir, "home.sqlite"),
      });
      const profileStore = new SqliteTupleStore({
        spaceDid: profileDid,
        dbPath: join(trialDir, "profile.sqlite"),
      });
      const catalogStore = new SqliteTupleStore({
        spaceDid: catalogDid,
        dbPath: join(trialDir, "catalog.sqlite"),
      });

      try {
        const homeCfc = new SplitCfcEngine();
        const profileCfc = new SplitCfcEngine();
        const catalogCfc = new SplitCfcEngine();

        const homeSec = new SpaceSecurityPlane();
        const profileSec = new SpaceSecurityPlane();
        const catalogSec = new SpaceSecurityPlane();
        homeSec.grantAcl(ALICE, "owner");
        profileSec.grantAcl(ALICE, "owner");
        catalogSec.grantAcl(ALICE, "owner");

        const { homeSchema, profileSchema, catalogSchema } =
          makeSocialGraphSchemas(PUBLIC_CONF_ID);
        homeStore.registerSchema(homeSchema);
        profileStore.registerSchema(profileSchema);
        catalogStore.registerSchema(catalogSchema);

        const defaultRoomCap: CapabilityRef = {
          kind: "cap",
          right: "write",
          handleId: "room_welcome",
          targetSpaceDid: catalogDid,
          linkConfId: PUBLIC_CONF_ID,
          linkIntegId: EMPTY_INTEG_ID,
        };

        homeStore.commitWave(
          {
            eventId: `init-home-${t}`,
            actorDid: ALICE,
            timeSec: 3_000,
            partition: { kind: "space" },
            deltas: [{
              relationId: 1,
              weight: 1,
              tuple: makeTuple(
                1,
                "card_welcome",
                [
                  "card_welcome",
                  "Welcome Home",
                  defaultRoomCap,
                  "https://cdn.commonfabric.test/home.png",
                  1n,
                ],
                1,
              ),
            }],
            stagedOutboxIntents: [],
          },
          counters,
        );

        profileStore.commitWave(
          {
            eventId: `init-profile-${t}`,
            actorDid: ALICE,
            timeSec: 3_000,
            partition: { kind: "space" },
            deltas: [{
              relationId: 2,
              weight: 1,
              tuple: makeTuple(
                2,
                "owner",
                ["owner", "Alice", "founder"],
                1,
              ),
            }],
            stagedOutboxIntents: [],
          },
          counters,
        );

        catalogStore.commitWave(
          {
            eventId: `init-catalog-${t}`,
            actorDid: ALICE,
            timeSec: 3_000,
            partition: { kind: "space" },
            deltas: [{
              relationId: 3,
              weight: 1,
              tuple: makeTuple(
                3,
                "room_welcome",
                ["room_welcome", "Lounge", defaultRoomCap],
                1,
              ),
            }],
            stagedOutboxIntents: [],
          },
          counters,
        );

        const homeViewDef: ViewDefinition = {
          viewId: "op_home",
          planHash: HOME_PLAN_HASH,
          rootOperatorId: "op_home",
          skipPolicies: { 1: "audited" },
          operators: [{ kind: "scan", operatorId: "op_home", relationId: 1 }],
        };
        const profileViewDef: ViewDefinition = {
          viewId: "op_profiles",
          planHash: HOME_PLAN_HASH,
          rootOperatorId: "op_profiles",
          skipPolicies: { 2: "audited" },
          operators: [{
            kind: "scan",
            operatorId: "op_profiles",
            relationId: 2,
          }],
        };
        const catalogViewDef: ViewDefinition = {
          viewId: "op_catalog",
          planHash: HOME_PLAN_HASH,
          rootOperatorId: "op_catalog",
          skipPolicies: { 3: "audited" },
          operators: [{
            kind: "scan",
            operatorId: "op_catalog",
            relationId: 3,
          }],
        };

        const homeIvm = new DemandIvmEngine(homeStore, homeCfc);
        const profileIvm = new DemandIvmEngine(profileStore, profileCfc);
        const catalogIvm = new DemandIvmEngine(catalogStore, catalogCfc);
        homeIvm.registerView(homeViewDef);
        profileIvm.registerView(profileViewDef);
        catalogIvm.registerView(catalogViewDef);

        const bundle: PlanBundle = {
          planHash: HOME_PLAN_HASH,
          patternName: "HomeOnboarding",
          pieceCodeEpoch: 1,
          executionProfileCid: HOME_PLAN_HASH,
          relations: [homeSchema],
          operators: homeViewDef.operators,
          functions: [],
          surfaces: [{
            surfaceId: "Home",
            trusted: false,
            sourceOperatorId: "op_home",
            htmlTemplate: "<cf-screen></cf-screen>",
            slotBindings: [
              { holeName: "title", slotId: 1, sinkClass: "display" },
            ],
            userInputSlots: ["displayName"],
            firstScreenCompanionEdges: [
              {
                edgeName: "profiles",
                targetSpaceDid: profileDid,
                subPlanOperatorId: "op_profiles",
              },
              {
                edgeName: "roomCatalog",
                targetSpaceDid: catalogDid,
                subPlanOperatorId: "op_catalog",
              },
            ],
          }],
          rules: [],
          legacyNodes: [],
          diagnostics: [],
        };

        const assembler = new ServerFirstScreenAssembler({
          primarySpace: {
            spaceDid: homeDid,
            store: homeStore,
            ivm: homeIvm,
            cfcEngine: homeCfc,
            bundle,
          },
          companionSpaces: {
            [profileDid]: {
              spaceDid: profileDid,
              store: profileStore,
              ivm: profileIvm,
              cfcEngine: profileCfc,
              bundle,
            },
            [catalogDid]: {
              spaceDid: catalogDid,
              store: catalogStore,
              ivm: catalogIvm,
              cfcEngine: catalogCfc,
              bundle,
            },
          },
          renderProfile: new CfcTrustedRenderProfile(homeCfc, {
            allowedRemoteOrigins: ["https://cdn.commonfabric.test"],
          }),
        });

        return assembler.assembleModeB({
          sessionId: `sess-onboard-${t}`,
          surfaceId: "Home",
          actorContext: actorContext(ALICE, 3_000),
          counters,
        });
      } finally {
        homeStore.close();
        profileStore.close();
        catalogStore.close();
      }
    });

    const onboardStart = performance.now();
    const stamped = stampModeBClientBootstrap(rpc.value);
    const queued = stamped.composerQueue.enqueueIntent("Create first room");
    const onboardMs = performance.now() - onboardStart;

    durations.push(rpc.simulatedNetworkMs + rpc.computeMs + onboardMs);
    wireBytes = rpc.value.wireByteLength;
    walRecordsWritten = counters.walRecordsWritten;
    clientRoundTripCount = counters.clientRoundTripCount;
    onboardingIntentQueued = queued.text === "Create first room" &&
      stamped.composerQueue.pendingIntents().length === 1;
    createdDids = [homeDid, profileDid, catalogDid];
  }

  return {
    trials: pairs,
    medianMs: computeMedian(durations),
    p95Ms: computeP95(durations),
    walCommitsCount: 3,
    walRecordsWritten,
    wireBytes,
    clientRoundTripCount,
    onboardingIntentQueued,
    spaceDidsCreated: createdDids,
  };
}

async function runTrustedDisclosureTrials(
  fixtures: SocialGraphFixtures,
  pairs: number,
): Promise<TrustedDisclosureApprovalReport> {
  // Ensure the 10,000-message store is warm/active and seed a disclosure target row + grant table.
  fixtures.roomStore.wakeFromCold();
  fixtures.profileStore.wakeFromCold();

  const disclosureSchema: RelationSchema = {
    relationId: 5,
    descriptorId: 1,
    name: "disclosure_grants",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      {
        slotId: 0,
        fieldUid: 1,
        name: "grantKey",
        kind: "utf8",
        nullable: false,
      },
      { slotId: 1, fieldUid: 2, name: "roomId", kind: "utf8", nullable: false },
      {
        slotId: 2,
        fieldUid: 3,
        name: "recipient",
        kind: "utf8",
        nullable: false,
      },
      { slotId: 3, fieldUid: 4, name: "scope", kind: "utf8", nullable: false },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
  };
  fixtures.roomStore.registerSchema(disclosureSchema);

  const seedRes = fixtures.roomStore.commitWave({
    eventId: "seed-disclosure-target",
    actorDid: ALICE,
    timeSec: 4_000,
    partition: { kind: "space" },
    deltas: [{
      relationId: 5,
      weight: 1,
      tuple: makeTuple(
        5,
        "share_req_1",
        ["share_req_1", fixtures.roomStore.spaceDid, BOB, "read:messages"],
        1,
      ),
    }],
    stagedOutboxIntents: [],
  });

  const roomSec = new SpaceSecurityPlane();
  roomSec.grantAcl(ALICE, "owner");
  roomSec.addGrant({
    grantId: "grant-disclose-1",
    granteeDid: ALICE,
    resource: "space:disclosure",
    expiresAtSec: 10_000,
  });

  const profileActor = new SpaceActor({
    spaceDid: PROFILE_SPACE_DID,
    store: fixtures.profileStore,
    cfcEngine: fixtures.profileCfc,
  });
  profileActor.securityPlane.addGrant({
    grantId: "grant-profile-receipt",
    granteeDid: ALICE,
    resource: "author_profiles",
    expiresAtSec: 10_000,
  });
  const profileHeadSeq = fixtures.profileStore.headSeq();

  const chrome = new TrustedSurfaceHostChrome();
  const verifier = new TrustedSurfaceVerifier();
  const transport = new SimulatedRttTransport({
    oneWayLatencyMs: 25,
    target: "client",
  });

  const totalDurations: number[] = [];
  const verifyUsSamples: number[] = [];
  let lastWalRecords = 0;
  let lastRoundTrips = 0;
  let tamperedArgsIgnored = false;
  let receiptFreshVerified = false;
  let grantCommitted = false;

  for (let t = 0; t < pairs; t++) {
    const counters = createWorkCounters();
    const clientStart = performance.now();
    const attestation = chrome.renderAndAttest({
      planHash: ROOM_PLAN_HASH,
      surfaceId: "ApproveCrossSpaceDisclosure",
      sourceState: "confirmed",
      guardScope: "space",
      containsIframe: false,
      visualState: {
        chromeMode: "modal-dialog",
        isTopLayerDialog: true,
        isTrusted: true,
        dwellMs: 420,
        opacity: 1,
        hasAncestorTransformOrFilter: false,
        boundingRectStationary: true,
      },
      renderSeq: seedRes.committedSeq,
      renderTimeSec: 4_000,
      gestureTimeSec: 4_001,
      actorDid: ALICE,
      policyEpoch: 1,
      grantEpoch: 1,
      gestureNonce: `nonce-disclose-${t}`,
      disclosedSlots: [
        {
          target: {
            relationId: 5,
            primaryKey: "share_req_1",
            slotId: 1,
            slotRole: "disclosed",
          },
          value: fixtures.roomStore.spaceDid,
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
        },
        {
          target: {
            relationId: 5,
            primaryKey: "share_req_1",
            slotId: 2,
            slotRole: "bound-arg",
          },
          value: BOB,
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
        },
        {
          target: {
            relationId: 5,
            primaryKey: "share_req_1",
            slotId: 3,
            slotRole: "disclosed",
          },
          value: "read:messages",
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
        },
      ],
      boundArgumentSpecs: [
        {
          argName: "roomId",
          relationId: 5,
          primaryKey: "share_req_1",
          slotId: 1,
        },
        {
          argName: "recipient",
          relationId: 5,
          primaryKey: "share_req_1",
          slotId: 2,
        },
      ],
      clientClaimedBoundArgs: {
        roomId: "did:key:z6MkTampered",
        recipient: "did:key:z6MkAttacker",
      },
    });
    const hostAttestMs = performance.now() - clientStart;

    const foreignVerdict = profileActor.verifyReceiptFresh(
      {
        relationId: 2,
        primaryKey: "author_1",
        expectedHeadSeq: profileHeadSeq,
        grantId: "grant-profile-receipt",
      },
      4_002,
      counters,
    );
    receiptFreshVerified = foreignVerdict.fresh;

    const rpc = await transport.callRpc(() => {
      const verifyResult = verifier.verifyGestureAtHead({
        attestation,
        store: fixtures.roomStore,
        commitTimeSec: 4_002,
        livePolicyEpoch: 1,
        liveGrantEpoch: 1,
        endorsedPlanHashes: new Set([ROOM_PLAN_HASH]),
        securityPlane: roomSec,
        requiredRole: "owner",
        requiredGrantIds: ["grant-disclose-1"],
        foreignReceipts: [{
          spaceDid: PROFILE_SPACE_DID,
          remoteSeq: profileHeadSeq,
          verifiedAtSec: 4_001,
          invalidated: !foreignVerdict.fresh,
        }],
        counters,
      });

      const shareGrantId = `grant-share-${t}`;
      roomSec.addGrant({
        grantId: shareGrantId,
        granteeDid: String(verifyResult.verifiedBoundArgs.recipient),
        resource: String(verifyResult.verifiedBoundArgs.roomId),
        expiresAtSec: 20_000,
      });

      const commitRes = fixtures.roomStore.commitWave(
        {
          eventId: `commit-share-${t}`,
          actorDid: ALICE,
          timeSec: 4_002,
          partition: { kind: "space" },
          deltas: [{
            relationId: 5,
            weight: 1,
            tuple: makeTuple(
              5,
              `share_commit_${t}`,
              [
                `share_commit_${t}`,
                String(verifyResult.verifiedBoundArgs.roomId),
                String(verifyResult.verifiedBoundArgs.recipient),
                shareGrantId,
              ],
              seedRes.committedSeq + t + 1,
            ),
          }],
          stagedOutboxIntents: [],
        },
        counters,
      );

      return { verifyResult, commitRes, shareGrantId };
    }, counters);

    totalDurations.push(
      hostAttestMs + rpc.simulatedNetworkMs + rpc.computeMs,
    );
    verifyUsSamples.push(rpc.value.verifyResult.verificationLatencyUs);
    lastWalRecords = counters.walRecordsWritten;
    lastRoundTrips = counters.clientRoundTripCount;
    tamperedArgsIgnored =
      rpc.value.verifyResult.verifiedBoundArgs.recipient === BOB &&
      rpc.value.verifyResult.verifiedBoundArgs.roomId ===
        fixtures.roomStore.spaceDid;
    grantCommitted =
      roomSec.isGrantAuthorizedNow(rpc.value.shareGrantId, 4_002) &&
      rpc.value.commitRes.committedSeq > seedRes.committedSeq;
  }

  return {
    trials: pairs,
    historicalMessageCount: 10_000,
    medianMs: computeMedian(totalDurations),
    p95Ms: computeP95(totalDurations),
    verifyGestureMedianUs: computeMedian(verifyUsSamples),
    verifyGestureP95Us: computeP95(verifyUsSamples),
    clientRoundTripCount: lastRoundTrips,
    walRecordsWritten: lastWalRecords,
    tamperedArgsIgnored,
    receiptFreshVerified,
    grantCommitted,
  };
}

/**
 * Executes Validation Slice C (`Cold-Open Home/FabriChatRoom` Mode A vs. B
 * vs. C, First-Time `Home` Creation, and `<TrustedSurface>` Disclosure) over
 * real file-backed `SqliteTupleStore`s and a `50 ms` RTT transport.
 */
export async function runColdOpenSlice(
  options: ColdOpenSliceOptions = {},
): Promise<ColdOpenSliceReport> {
  const pairs = options.pairs ?? 7;
  if (!Number.isInteger(pairs) || pairs < 5) {
    throw new RangeError(`pairs must be an integer >= 5, got ${pairs}`);
  }

  const ownsTempDir = options.tempRoot === undefined;
  const rootDir = options.tempRoot ??
    Deno.makeTempDirSync({ prefix: "cf-slice-c-" });

  try {
    const wasmStat = await Deno.stat(getCompiledRuntimeWasmPath());
    const wasmModuleByteLength = wasmStat.size;

    const scales: readonly (100 | 10_000)[] = [100, 10_000];
    const surfaces: readonly ColdOpenSurfaceName[] = [
      "Home",
      "FabriChatRoom",
    ];
    const modes: readonly ColdLoadMode[] = ["mode-a", "mode-b", "mode-c"];

    const modeComparisons: ColdOpenModeSummary[] = [];
    const visitedByKey = new Map<string, number>();

    let fixtures10k: SocialGraphFixtures | undefined;

    for (const scaleN of scales) {
      const fixtures = seedSocialGraphFixtures(
        join(rootDir, `graph-n-${scaleN}`),
        scaleN,
      );
      if (scaleN === 10_000) {
        fixtures10k = fixtures;
      }

      try {
        for (const surface of surfaces) {
          const buckets: Record<ColdLoadMode, TrialMeasurement[]> = {
            "mode-a": [],
            "mode-b": [],
            "mode-c": [],
          };

          for (let t = 0; t < pairs; t++) {
            // Rotate mode order across trials to avoid ordering bias.
            const offset = t % modes.length;
            for (let m = 0; m < modes.length; m++) {
              const mode = modes[(offset + m) % modes.length];
              const sample = await runSingleColdTrial(
                fixtures,
                surface,
                mode,
                t,
              );
              buckets[mode].push(sample);
            }
          }

          for (const mode of modes) {
            const summary = summarizeTrials(
              surface,
              mode,
              scaleN,
              buckets[mode],
            );
            modeComparisons.push(summary);
            visitedByKey.set(
              `${surface}|${mode}|${scaleN}`,
              summary.rowsVisited,
            );
          }
        }
      } finally {
        if (scaleN !== 10_000) {
          fixtures.closeAll();
        }
      }
    }

    const scaleInvarianceChecks: ScaleInvarianceCheck[] = [];
    for (const surface of surfaces) {
      for (const mode of modes) {
        const at100 = visitedByKey.get(`${surface}|${mode}|100`) ?? -1;
        const at10000 = visitedByKey.get(`${surface}|${mode}|10000`) ?? -1;
        scaleInvarianceChecks.push({
          surface,
          mode,
          rowsVisitedAt100: at100,
          rowsVisitedAt10000: at10000,
          invariant: at100 >= 0 && at100 === at10000,
        });
      }
    }

    const firstTimeHomeCreation = await runFirstTimeHomeCreationTrials(
      rootDir,
      pairs,
    );

    if (fixtures10k === undefined) {
      throw new Error(
        "Expected N = 10,000 fixture to remain open for Slice C5",
      );
    }
    let trustedDisclosureApproval: TrustedDisclosureApprovalReport;
    try {
      trustedDisclosureApproval = await runTrustedDisclosureTrials(
        fixtures10k,
        pairs,
      );
    } finally {
      fixtures10k.closeAll();
    }

    return {
      pairs,
      rttMs: 50,
      wasmModuleByteLength,
      modeComparisons,
      scaleInvarianceChecks,
      firstTimeHomeCreation,
      trustedDisclosureApproval,
    };
  } finally {
    if (ownsTempDir) {
      Deno.removeSync(rootDir, { recursive: true });
    }
  }
}
