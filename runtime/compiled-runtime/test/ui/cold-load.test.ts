import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { cfcAtom } from "@commonfabric/api/cfc";

import {
  type ActorContext,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import {
  DemandIvmEngine,
  InMemoryTupleStore,
  type ViewDefinition,
} from "../../src/ivm/mod.ts";
import {
  type CapabilityRef,
  type ConfClassId,
  createWorkCounters,
  type PlanBundle,
  type RelationSchema,
  type ScalarValue,
  type StoredTuple,
} from "../../src/types.ts";
import {
  adoptModeCClientState,
  CfcTrustedRenderProfile,
  MAX_FIRST_SCREEN_WIRE_BYTES,
  MAX_MODE_B_SHIM_BYTES,
  MAX_MODE_C_COMPOSER_SHIM_BYTES,
  ServerFirstScreenAssembler,
  SessionCapabilityTable,
  stampModeBClientBootstrap,
  UnauthorizedCapabilityHandleError,
} from "../../src/ui/mod.ts";
import { encodeBinaryTuple } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";
const ROOM_SPACE = "did:key:z6MkFabriChatRoom";
const PROFILE_SPACE = "did:key:z6MkProfileDirectory";
const PLAN_HASH =
  "blake3:1111111111111111111111111111111111111111111111111111111111111111";

function actor(principal: string): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec: 1_000,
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
  const base: StoredTuple = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header: createRowLabelHeader({ derivedConfId: confId }),
    slots,
    values,
    encodedBytes: new Uint8Array(0),
  };
  return {
    ...base,
    encodedBytes: encodeBinaryTuple(base),
  };
}

function makeFabriChatFixture(options: {
  readonly includeBlockedRemoteUrl?: boolean;
  readonly parkCold?: boolean;
} = {}) {
  const roomCfc = new SplitCfcEngine();
  const profileCfc = new SplitCfcEngine();
  const roomStore = new InMemoryTupleStore(ROOM_SPACE);
  const profileStore = new InMemoryTupleStore(PROFILE_SPACE);

  const secretConfId = roomCfc.confInterner.intern([
    cfcAtom.user(ALICE),
  ]);

  const msgSchema: RelationSchema = {
    relationId: 1,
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
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: secretConfId,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };

  const badgeSchema: RelationSchema = {
    relationId: 2,
    descriptorId: 1,
    name: "author_badges",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "author", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "badge", kind: "utf8", nullable: false },
    ],
    skipPolicy: "audited",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };

  roomStore.registerSchema(msgSchema);
  profileStore.registerSchema(badgeSchema);

  const roomIvm = new DemandIvmEngine(roomStore, roomCfc);
  const profileIvm = new DemandIvmEngine(profileStore, profileCfc);

  const roomViewDef: ViewDefinition = {
    viewId: "op_messages",
    planHash: PLAN_HASH,
    rootOperatorId: "op_messages",
    operators: [{ kind: "scan", operatorId: "op_messages", relationId: 1 }],
  };
  const badgeViewDef: ViewDefinition = {
    viewId: "op_badges",
    planHash: PLAN_HASH,
    rootOperatorId: "op_badges",
    operators: [{ kind: "scan", operatorId: "op_badges", relationId: 2 }],
  };

  roomIvm.registerView(roomViewDef);
  profileIvm.registerView(badgeViewDef);

  for (let i = 1; i <= 50; i++) {
    const pk = `m_${String(i).padStart(3, "0")}`;
    const cap: CapabilityRef = {
      kind: "cap",
      right: "read",
      handleId: `author_${(i % 5) + 1}`,
      targetSpaceDid: PROFILE_SPACE,
      linkConfId: PUBLIC_CONF_ID,
      linkIntegId: EMPTY_INTEG_ID,
    };
    const avatarUrl = options.includeBlockedRemoteUrl && i === 1
      ? '<img src="https://evil.test/tracker.png">'
      : "https://cdn.commonfabric.test/avatar.png";
    roomIvm.commitWave({
      eventId: `msg-${i}`,
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 1,
        weight: 1,
        tuple: makeTuple(
          1,
          pk,
          [pk, `Message #${i}`, cap, avatarUrl],
          i,
        ),
      }],
      stagedOutboxIntents: [],
    });
  }

  // Add a personal .uhot draft message visible only to Alice.
  roomIvm.commitWave({
    eventId: "draft-alice",
    actorDid: ALICE,
    timeSec: 1_000,
    partition: { kind: "user", ownerDid: ALICE },
    deltas: [{
      relationId: 1,
      weight: 1,
      tuple: makeTuple(
        1,
        "draft_1",
        ["draft_1", "Alice personal .uhot draft", null, ""],
        1,
      ),
    }],
    stagedOutboxIntents: [],
  });

  // Save RoleOnlyPrincipal mat checkpoint before parking COLD.
  roomIvm.acquireLease("op_messages");
  roomIvm.saveCheckpoint("op_messages");
  roomIvm.releaseLease("op_messages");

  for (let b = 1; b <= 5; b++) {
    profileIvm.commitWave({
      eventId: `badge-${b}`,
      actorDid: ALICE,
      timeSec: 1_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: 2,
        weight: 1,
        tuple: makeTuple(2, `author_${b}`, [`Author ${b}`, "verified"], b),
      }],
      stagedOutboxIntents: [],
    });
  }

  const bundle: PlanBundle = {
    planHash: PLAN_HASH,
    patternName: "FabriChatRoom",
    pieceCodeEpoch: 1,
    executionProfileCid: PLAN_HASH,
    relations: [msgSchema],
    operators: roomViewDef.operators,
    functions: [],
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
        edgeName: "authorBadges",
        targetSpaceDid: PROFILE_SPACE,
        subPlanOperatorId: "op_badges",
      }],
    }],
    rules: [],
    legacyNodes: [],
    diagnostics: [],
  };

  if (options.parkCold !== false) {
    roomStore.parkCold();
    profileStore.parkCold();
  }

  const renderProfile = new CfcTrustedRenderProfile(roomCfc, {
    allowedRemoteOrigins: ["https://cdn.commonfabric.test"],
  });

  const assembler = new ServerFirstScreenAssembler({
    primarySpace: {
      spaceDid: ROOM_SPACE,
      store: roomStore,
      ivm: roomIvm,
      cfcEngine: roomCfc,
      bundle,
    },
    companionSpaces: {
      [PROFILE_SPACE]: {
        spaceDid: PROFILE_SPACE,
        store: profileStore,
        ivm: profileIvm,
        cfcEngine: profileCfc,
        bundle,
      },
    },
    renderProfile,
  });

  return {
    assembler,
    roomStore,
    profileStore,
    roomCfc,
  };
}

describe("cold-load", () => {
  describe("SessionCapabilityTable", () => {
    it("maps kernel capabilities to opaque session tokens and refuses unissued or cross-session handles before any handler runs", () => {
      const table = new SessionCapabilityTable();
      const capA: CapabilityRef = {
        kind: "cap",
        right: "write",
        handleId: "room_composer_1",
        targetSpaceDid: ROOM_SPACE,
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };
      const capB: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "room_history_2",
        targetSpaceDid: ROOM_SPACE,
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };

      const tokenA = table.issue("session-alice", capA);
      const tokenA2 = table.issue("session-alice", capA);
      const localToken = table.registerClientCreated("session-alice", capB);

      expect(tokenA).toBe("sh_1");
      expect(tokenA2).toBe("sh_1");
      expect(localToken).toBe("sh_2");

      let handlerInvoked = false;
      const caps = table.executeGuardedHandler(
        "session-alice",
        [tokenA, localToken],
        (resolved) => {
          handlerInvoked = true;
          return resolved;
        },
      );
      expect(handlerInvoked).toBe(true);
      expect(caps.length).toBe(2);
      expect(caps[0].handleId).toBe("room_composer_1");

      let stolenAttemptRan = false;
      expect(() =>
        table.executeGuardedHandler("session-bob", [tokenA], () => {
          stolenAttemptRan = true;
        })
      ).toThrow(UnauthorizedCapabilityHandleError);
      expect(stolenAttemptRan).toBe(false);

      let forgedAttemptRan = false;
      expect(() =>
        table.executeGuardedHandler("session-alice", ["sh_999"], () => {
          forgedAttemptRan = true;
        })
      ).toThrow(UnauthorizedCapabilityHandleError);
      expect(forgedAttemptRan).toBe(false);
    });
  });

  describe("ServerFirstScreenAssembler", () => {
    it("executes Mode A over COLD primary and companion FabriChatRoom spaces in 1 RTT under 64 KB with .uhot overlay", () => {
      const { assembler, roomStore, profileStore } = makeFabriChatFixture();
      expect(roomStore.isParkedCold()).toBe(true);
      expect(profileStore.isParkedCold()).toBe(true);

      const counters = createWorkCounters();
      const frame = assembler.assembleModeA({
        sessionId: "sess-alice-a",
        surfaceId: "FabriChatRoom",
        actorContext: actor(ALICE),
        counters,
      });

      expect(counters.clientRoundTripCount).toBe(1);
      expect(roomStore.isParkedCold()).toBe(false);
      expect(profileStore.isParkedCold()).toBe(false);
      expect(frame.primaryRows.length).toBe(51);
      expect(frame.companionRows.authorBadges.length).toBe(5);
      expect(frame.wireByteLength).toBeLessThanOrEqual(
        MAX_FIRST_SCREEN_WIRE_BYTES,
      );
      expect(Object.keys(frame.sessionHandles).length).toBe(5);
      expect(frame.renderSeqVector[ROOM_SPACE]).toBe(50);
      expect(frame.renderSeqVector[`user:${ALICE}`]).toBe(1);
      expect(frame.renderSeqVector[PROFILE_SPACE]).toBe(5);

      const bodyTexts = frame.primaryRows.map((r) => r.values[1]);
      expect(bodyTexts).toContain("Alice personal .uhot draft");
    });

    it("executes Mode B with server-side formatting, < 15 KB shim, and pre-WASM composer queue", () => {
      const { assembler } = makeFabriChatFixture();
      const counters = createWorkCounters();

      const frame = assembler.assembleModeB({
        sessionId: "sess-alice-b",
        surfaceId: "FabriChatRoom",
        actorContext: actor(ALICE),
        viewerLocale: "en-US",
        viewerTimezone: "America/Los_Angeles",
        counters,
      });

      expect(counters.clientRoundTripCount).toBe(1);
      expect(frame.shimByteLength).toBeLessThan(MAX_MODE_B_SHIM_BYTES);
      expect(frame.wireByteLength).toBeLessThanOrEqual(
        MAX_FIRST_SCREEN_WIRE_BYTES,
      );
      expect(frame.boundRows.length).toBe(51);
      expect(frame.companionRows.authorBadges.length).toBe(5);

      const stamped = stampModeBClientBootstrap(frame);
      expect(stamped.html).toContain('data-mode="mode-b"');
      const queued = stamped.composerQueue.enqueueIntent(
        "Typed before WASM loaded",
      );
      expect(queued.actionToken).toBe(frame.actionTokens.composerSubmit);
      expect(stamped.composerQueue.pendingIntents().length).toBe(1);
    });

    it("streams Mode C with pre-wake headChunk, server-side §18.4 remote_load blocking, and 0-mutation DSD adoption", async () => {
      const { assembler, roomStore, profileStore } = makeFabriChatFixture({
        includeBlockedRemoteUrl: true,
      });
      const counters = createWorkCounters();

      const stream = assembler.streamModeC({
        sessionId: "sess-alice-c",
        surfaceId: "FabriChatRoom",
        actorContext: actor(ALICE),
        oneWayRttMs: 12,
        counters,
      });

      const first = await stream.next();
      if (first.done) throw new Error("Expected head chunk");
      const headChunk = first.value;
      expect(headChunk.kind).toBe("head");
      // DB remains COLD while chunk 1 flushes immediately at t = oneWayRttMs.
      expect(roomStore.isParkedCold()).toBe(true);
      expect(profileStore.isParkedCold()).toBe(true);
      if (headChunk.kind === "head") {
        expect(headChunk.flushedAtMs).toBe(12);
        expect(headChunk.html).toContain('rel="modulepreload"');
      }

      const second = await stream.next();
      if (second.done) throw new Error("Expected dsd-body chunk");
      const dsdBodyChunk = second.value;
      expect(dsdBodyChunk.kind).toBe("dsd-body");
      if (dsdBodyChunk.kind === "dsd-body") {
        expect(dsdBodyChunk.blockedSlotCount).toBe(1);
        expect(dsdBodyChunk.redactedAuthorshipIds).toContain(
          "auth:FabriChatRoom:m_001",
        );
        expect(dsdBodyChunk.html).not.toContain("evil.test");
        expect(dsdBodyChunk.html).toContain(
          'id="auth:FabriChatRoom:m_001" data-row-key="m_001" data-cfc-redacted="true"',
        );
        expect(dsdBodyChunk.html).toContain('<template shadowrootmode="open">');
      }

      const third = await stream.next();
      if (third.done) throw new Error("Expected adoption chunk");
      const adoptionChunk = third.value;
      expect(adoptionChunk.kind).toBe("adoption");
      if (adoptionChunk.kind === "adoption") {
        expect(adoptionChunk.composerShimByteLength).toBeLessThan(
          MAX_MODE_C_COMPOSER_SHIM_BYTES,
        );
        expect(adoptionChunk.initialRows.length).toBe(51);
      }

      expect(counters.clientRoundTripCount).toBe(1);

      // Replaying pre-hydration composer intents must incur 0 extra fetches and 0 DOM mutations.
      const replayed: string[] = [];
      if (
        headChunk.kind === "head" &&
        dsdBodyChunk.kind === "dsd-body" &&
        adoptionChunk.kind === "adoption"
      ) {
        const adopted = adoptModeCClientState(
          { headChunk, dsdBodyChunk, adoptionChunk },
          {
            preHydrationComposerIntents: [
              { text: "First pre-hydration message" },
              { text: "Second pre-hydration message" },
            ],
            onReplayComposerIntent: (intent) => replayed.push(intent.text),
            counters,
          },
        );
        expect(adopted.domSlotMutations).toBe(0);
        expect(adopted.roundTripsAdded).toBe(0);
        expect(counters.domSlotMutations).toBe(0);
        expect(counters.clientRoundTripCount).toBe(1);
        expect(adopted.adoptedNodeCount).toBeGreaterThan(50);
        expect(replayed).toEqual([
          "First pre-hydration message",
          "Second pre-hydration message",
        ]);
      }

      // Bob cannot see Alice's personal .uhot draft when Mode C runs for Bob.
      const bobBundle = await assembler.assembleModeC({
        sessionId: "sess-bob-c",
        surfaceId: "FabriChatRoom",
        actorContext: actor(BOB),
      });
      expect(bobBundle.adoptionChunk.initialRows.length).toBe(50);
    });
  });
});
