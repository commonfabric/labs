import { expect } from "@std/expect";
import { describe, it } from "@std/testing/bdd";

import { compilePatternSource } from "../../src/compiler/mod.ts";
import {
  ALICE_DID,
  BOB_DID,
  capRefEquals,
  CHARLIE_DID,
  CHAT_ADD_MEMBER_SURFACE,
  CHAT_DELETE_SURFACE,
  CHAT_EDIT_SURFACE,
  CHAT_OBLITERATE_SURFACE,
  CHAT_REACT_SURFACE,
  CHAT_RETITLE_SURFACE,
  CHAT_SEND_SURFACE,
  CHAT_START_SURFACE,
  CompiledFabriChatWorkspace,
  CompiledLunchPollWorkspace,
  CompiledProfileWorkspace,
  CompiledTopicsWorkspace,
  dayKeyOf,
  FABRICHAT_MANAGER_PATTERN_SOURCE,
  FABRICHAT_QUICK_REACTIONS,
  FABRICHAT_ROOM_PATTERN_SOURCE,
  getInitialsByName,
  JOIN_NEEDS_PROFILE,
  LOOM_VERIFIER_DID,
  LUNCH_POLL_PATTERN_SOURCE,
  NO_MESSAGE_RIGHTS,
  ownersMayObliterateIn,
  POLL_THEME,
  PROFILE_HOME_PATTERN_SOURCE,
  TOPIC_COUNTER_REL_ID,
  TOPIC_DETAIL_PATTERN_SOURCE,
  TOPIC_NAMES_REL_ID,
  TOPICS_PATTERN_SOURCE,
  TOPICS_THEME,
  TRUSTED_PROFILE_HOME_SURFACE,
  VISITOR_DID,
  voteKeyFor,
} from "../../src/patterns/mod.ts";
import { WasmCoreEngine } from "../../src/vm/mod.ts";

describe("faithful-patterns", () => {
  describe("pattern compiler integration", () => {
    it("compiles all 6 authentic Common Fabric TSX sources with zero errors and WASM-verified kernels", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const specs = [
        {
          file: "patterns/system/profile-home/profile-home.tsx",
          sourceText: PROFILE_HOME_PATTERN_SOURCE,
          expectedSurfaces: [TRUSTED_PROFILE_HOME_SURFACE],
          expectedEdges: [],
        },
        {
          file: "patterns/apps/topics/main.tsx",
          sourceText: TOPICS_PATTERN_SOURCE,
          expectedSurfaces: ["TopicsBoard"],
          expectedEdges: ["#profile"],
        },
        {
          file: "patterns/apps/topics/topic.tsx",
          sourceText: TOPIC_DETAIL_PATTERN_SOURCE,
          expectedSurfaces: ["TopicDetail"],
          expectedEdges: ["#profile"],
        },
        {
          file: "patterns/apps/lunch-poll/main.tsx",
          sourceText: LUNCH_POLL_PATTERN_SOURCE,
          expectedSurfaces: ["LunchPollBoard"],
          expectedEdges: ["#profile", "#now/300"],
        },
        {
          file: "patterns/system/fabrichat/manager.tsx",
          sourceText: FABRICHAT_MANAGER_PATTERN_SOURCE,
          expectedSurfaces: [CHAT_START_SURFACE],
          expectedEdges: ["#profile"],
        },
        {
          file: "patterns/system/fabrichat/room.tsx",
          sourceText: FABRICHAT_ROOM_PATTERN_SOURCE,
          expectedSurfaces: [
            CHAT_SEND_SURFACE,
            CHAT_EDIT_SURFACE,
            CHAT_DELETE_SURFACE,
            CHAT_OBLITERATE_SURFACE,
            CHAT_REACT_SURFACE,
            CHAT_ADD_MEMBER_SURFACE,
            CHAT_RETITLE_SURFACE,
          ],
          expectedEdges: ["#profile"],
        },
      ] as const;

      for (const spec of specs) {
        const bundle = compilePatternSource({
          file: spec.file,
          sourceText: spec.sourceText,
        });
        expect(bundle.diagnostics.filter((d) => d.severity === "error"))
          .toEqual([]);
        expect(bundle.relations.length).toBeGreaterThanOrEqual(1);
        expect(bundle.operators.length).toBeGreaterThanOrEqual(1);
        expect(bundle.functions.length).toBeGreaterThanOrEqual(1);

        for (const fn of bundle.functions) {
          expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
        }
        for (const surfaceId of spec.expectedSurfaces) {
          const surface = bundle.surfaces.find((s) =>
            s.surfaceId === surfaceId
          );
          expect(surface).toBeDefined();
          expect(surface?.trusted).toBe(true);
        }
        for (const edge of spec.expectedEdges) {
          expect(
            bundle.surfaces.some((s) =>
              s.firstScreenCompanionEdges.some((c) => c.edgeName === edge)
            ),
          ).toBe(true);
        }
      }
    });
  });

  describe("CompiledProfileWorkspace", () => {
    it("enforces owner-protected writes, profileFace writer integrity, isolated ShareInbox, and zero enumerable fields", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      try {
        expect(Object.keys(profiles)).toEqual([]);
        expect(profiles.verifyCompiledFunctions()).toBe(true);

        const alice = profiles.wishProfile(ALICE_DID);
        const bob = profiles.wishProfile(BOB_DID);
        const charlie = profiles.wishProfile(CHARLIE_DID);
        const visitorBefore = profiles.wishProfile(VISITOR_DID);

        expect(alice?.name).toBe("Alice Chen");
        expect(alice?.hasTeamEngClearance).toBe(true);
        expect(bob?.name).toBe("Bob Rivera");
        expect(charlie?.hasTeamEngClearance).toBe(false);
        expect(visitorBefore).toBeUndefined();

        // Non-owner write is refused by OwnerProtectedProfileWrite.
        expect(() => profiles.setBio(BOB_DID, ALICE_DID, "Hijacked")).toThrow(
          /OwnerProtectedProfileWrite/,
        );

        // External link validates http(s)://.
        expect(() =>
          profiles.addExternalLink(
            ALICE_DID,
            ALICE_DID,
            "Bad",
            "javascript:alert(1)",
          )
        ).toThrow(/http\(s\):\/\//);

        const link = profiles.addExternalLink(
          ALICE_DID,
          ALICE_DID,
          "RFC",
          "https://commonfabric.org/rfc",
        );
        expect(
          profiles.wishProfile(ALICE_DID)?.externalLinks.some((l) =>
            l.id === link.id
          ),
        ).toBe(true);
        expect(
          profiles.removeExternalLink(ALICE_DID, ALICE_DID, link.id),
        ).toBe(true);

        // Unattributed or foreign face write is refused by default and hidden by profileFace().
        const refused = profiles.attemptForeignFaceWrite({
          actorDid: BOB_DID,
          ownerDid: ALICE_DID,
          avatar: "🦊",
        });
        expect(refused.permitted).toBe(false);
        expect(profiles.profileFace(ALICE_DID)?.avatar).toBe("🧑‍🔬");

        profiles.attemptForeignFaceWrite({
          actorDid: BOB_DID,
          ownerDid: ALICE_DID,
          avatar: "🦊",
          allowTamperedRecordForFaceTest: true,
        });
        const face = profiles.profileFace(ALICE_DID);
        expect(face?.writerVerified).toBe(false);
        expect(face?.avatar).toBeUndefined();

        // Owner restores picture cleanly + verifies gesture attestation.
        profiles.setAvatar(ALICE_DID, ALICE_DID, "🧪");
        expect(profiles.profileFace(ALICE_DID)?.writerVerified).toBe(true);
        expect(profiles.profileFace(ALICE_DID)?.avatar).toBe("🧪");
        const gesture = profiles.verifyOwnerEditGesture(ALICE_DID, ALICE_DID);
        expect(gesture.ok).toBe(true);

        // Per-user ShareInbox isolation.
        const offer = profiles.deliverOffer({
          fromPrincipalDid: ALICE_DID,
          toPrincipalDid: BOB_DID,
          kind: "piece-share",
          title: "Design Doc",
          resourceId: "doc-1",
        });
        expect(profiles.listInboxOffers(BOB_DID).length).toBe(1);
        expect(profiles.listInboxOffers(CHARLIE_DID).length).toBe(0);
        const accepted = profiles.acceptOffer(BOB_DID, offer.id);
        expect(accepted.status).toBe("accepted");
      } finally {
        profiles.close();
      }
    });

    it("enforces represents-principal, per-slot authored-by picture/avatar fallback, Loom RequiresIntegrity, and OwnerPrivate inbox anti-spoofing", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      try {
        expect(profiles.profileOwnerOf(ALICE_DID)).toBe(ALICE_DID);
        expect(profiles.writtenPrincipalOfSlot(ALICE_DID, "name")).toBe(
          ALICE_DID,
        );
        expect(profiles.writtenPrincipalOfSlot(ALICE_DID, "avatar")).toBe(
          ALICE_DID,
        );
        expect(profiles.writtenPrincipalOfSlot(ALICE_DID, "bio")).toBe(
          ALICE_DID,
        );

        // Owner sets picture bytes -> profileFace returns { picture }.
        const ownerPic = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);
        profiles.setPicture(ALICE_DID, ALICE_DID, ownerPic);
        expect(profiles.writtenPrincipalOfSlot(ALICE_DID, "picture")).toBe(
          ALICE_DID,
        );
        const faceWithPic = profiles.profileFace(ALICE_DID);
        expect(faceWithPic?.picture).toEqual(ownerPic);
        expect("picture" in (faceWithPic?.face ?? {})).toBe(true);

        // Foreign picture write is refused by default; when tampered for face test,
        // profileFace ignores the tampered picture and falls back to owner's avatar!
        const blockedPic = profiles.attemptForeignPictureWrite({
          actorDid: BOB_DID,
          ownerDid: ALICE_DID,
          picture: new Uint8Array([1, 2, 3]),
        });
        expect(blockedPic.permitted).toBe(false);

        profiles.attemptForeignPictureWrite({
          actorDid: BOB_DID,
          ownerDid: ALICE_DID,
          picture: new Uint8Array([9, 9, 9]),
          allowTamperedRecordForFaceTest: true,
        });
        expect(profiles.writtenPrincipalOfSlot(ALICE_DID, "picture")).toBe(
          BOB_DID,
        );
        const fallbackFace = profiles.profileFace(ALICE_DID);
        expect(fallbackFace?.picture).toBeUndefined();
        expect(fallbackFace?.avatar).toBe("🧑‍🔬");
        expect(fallbackFace?.face).toEqual({ avatar: "🧑‍🔬" });

        // Blank owner avatar + tampered picture yields {} from profileFace.
        profiles.setAvatar(ALICE_DID, ALICE_DID, "   ");
        const emptyFace = profiles.profileFace(ALICE_DID);
        expect(emptyFace?.face).toEqual({});
        expect(emptyFace?.writerVerified).toBe(false);

        // Self-asserted external identity without Loom's integrity atom is rejected.
        expect(() =>
          profiles.addVerifiedIdentity({
            actorDid: ALICE_DID,
            ownerDid: ALICE_DID,
            type: "github.login",
            value: "forged-alice",
            carryLoomIntegrity: false,
          })
        ).toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);

        expect(() =>
          profiles.addVerifiedIdentity({
            actorDid: BOB_DID,
            ownerDid: BOB_DID,
            type: "github.login",
            value: "forged-bob-with-flag",
            carryLoomIntegrity: true,
          })
        ).toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);

        const loomVerified = profiles.addVerifiedIdentity({
          actorDid: LOOM_VERIFIER_DID,
          ownerDid: BOB_DID,
          type: "github.login",
          value: "bob-rivera-dev",
          carryLoomIntegrity: true,
        });
        expect(loomVerified.issuerDid).toBe(LOOM_VERIFIER_DID);
        expect(
          profiles.wishProfile(BOB_DID)?.verifiedIdentities.some((v) =>
            v.value === "bob-rivera-dev"
          ),
        ).toBe(true);

        // PrivateInbox OwnerPrivate boundary check & anti-spoofing.
        expect(() =>
          profiles.listInboxOffers(BOB_DID, {
            targetInboxOwnerDid: ALICE_DID,
          })
        ).toThrow(/CFC_BOUNDARY_REFUSED/);

        expect(() =>
          profiles.deliverOffer({
            actorPrincipalDid: BOB_DID,
            fromPrincipalDid: ALICE_DID,
            toPrincipalDid: CHARLIE_DID,
            kind: "piece-share",
            title: "Spoofed sender",
            resourceId: "res-1",
          })
        ).toThrow(/anti-spoofing/);

        // PrivateInboxRefusalSurface / ReplaceRefusedPrivateInbox TrustedSurface.
        profiles.deliverOffer({
          actorPrincipalDid: ALICE_DID,
          fromPrincipalDid: ALICE_DID,
          toPrincipalDid: BOB_DID,
          kind: "piece-share",
          title: "Recoverable offer",
          resourceId: "res-2",
        });
        expect(profiles.listInboxOffers(BOB_DID).length).toBe(1);
        expect(() =>
          profiles.replaceRefusedPrivateInbox({
            actorDid: BOB_DID,
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow(/Unreviewed write refused/);
        expect(() =>
          profiles.replaceRefusedPrivateInbox({
            actorDid: BOB_DID,
            gesture: { surfaceId: "WrongSurface" },
          })
        ).toThrow(/TrustedSurface mismatch/);

        const replaced = profiles.replaceRefusedPrivateInbox({
          actorDid: BOB_DID,
        });
        expect(replaced.replaced).toBe(true);
        expect(profiles.listInboxOffers(BOB_DID)).toEqual([]);
      } finally {
        profiles.close();
      }
    });
  });

  describe("CompiledTopicsWorkspace", () => {
    it("executes top/N allocation, WASM @top/N mention extraction, verbatim Markdown, and CFC §8.17 cleared vs fail backlinks", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const topics = await CompiledTopicsWorkspace.create({ profiles });
      try {
        expect(Object.keys(topics)).toEqual([]);
        expect(topics.verifyCompiledFunctions()).toBe(true);
        expect(TOPICS_THEME.colors.primary).toBe("#31572c");

        // Pre-seeded 7 topics; top/4 is TeamEng confidential (hidden from Charlie).
        const aliceBoard = topics.listActiveTopics(ALICE_DID);
        const charlieBoard = topics.listActiveTopics(CHARLIE_DID);
        expect(aliceBoard.length).toBe(7);
        expect(charlieBoard.length).toBe(6);
        expect(topics.getTopic("top/4", ALICE_DID)?.confidentiality).toBe(
          "team-eng",
        );
        expect(topics.getTopic("top/4", CHARLIE_DID)).toBeUndefined();

        // CLI agent-signed addTopic -> top/8, browser submitTopic -> top/9.
        const top8 = topics.addTopic({
          actorDid: ALICE_DID,
          title: "Agent-filed topic",
          body: "  Line 1\n    indented code  ",
          agentName: "copilot-agent",
        });
        expect(top8.id).toBe("top/8");
        expect(top8.author.kind).toBe("agent");
        expect(top8.body).toBe("  Line 1\n    indented code  ");

        const top9 = topics.submitTopic({
          actorDid: BOB_DID,
          title: "Browser topic mentioning @top/7",
          body: "Follow-up on @top/7 and @top/1.",
        });
        expect(top9.id).toBe("top/9");
        expect(top9.activeMentions).toEqual(["top/7", "top/1"]);

        // Link, comment, edit, retract workflows.
        const link = topics.addLink({
          actorDid: BOB_DID,
          topicId: "top/8",
          kind: "pr",
          url: "https://github.com/commonfabric/labs/pull/202",
          label: "PR #202",
        });
        const retractedLink = topics.removeLink({
          actorDid: BOB_DID,
          topicId: "top/8",
          linkId: link.id,
        });
        expect(retractedLink?.removedAt).toBeDefined();

        const comment = topics.addComment({
          actorDid: CHARLIE_DID,
          topicId: "top/8",
          body: "Looks good! Check @top/2",
        });
        const edited = topics.editComment({
          actorDid: CHARLIE_DID,
          topicId: "top/8",
          commentId: comment.id,
          body: "Looks even better! Check @top/2",
        });
        expect(edited.editedAt).toBeDefined();
        const retractedComment = topics.removeComment({
          actorDid: CHARLIE_DID,
          topicId: "top/8",
          commentId: comment.id,
        });
        expect(retractedComment?.removedAt).toBeDefined();

        // Live profile edit updates topic author display name.
        profiles.setName(BOB_DID, BOB_DID, "Bobby Rivera");
        expect(topics.getTopic("top/9", ALICE_DID)?.author.name).toBe(
          "Bobby Rivera",
        );

        // CFC §8.17 backlinks on top/7 ("Referenced by").
        const charlieFail = topics.getReferencedBy(
          "top/7",
          CHARLIE_DID,
          "fail",
        );
        expect(charlieFail.status).toBe("refused");
        if (charlieFail.status === "refused") {
          expect(charlieFail.reason).toBe("UNCLEARED_CONTRIBUTING_STRATUM");
        }

        const charlieCleared = topics.getReferencedBy(
          "top/7",
          CHARLIE_DID,
          "cleared",
        );
        expect(charlieCleared.status).toBe("ok");
        if (charlieCleared.status === "ok") {
          expect(charlieCleared.skipAuditRecord?.skippedStrataCount)
            .toBeGreaterThanOrEqual(1);
          expect(
            charlieCleared.items.some((r) => r.sourceTopicId === "top/4"),
          ).toBe(false);
        }

        const aliceFail = topics.getReferencedBy("top/7", ALICE_DID, "fail");
        const bobFail = topics.getReferencedBy("top/7", BOB_DID, "fail");
        expect(aliceFail.status).toBe("ok");
        expect(bobFail.status).toBe("ok");
        if (aliceFail.status === "ok" && bobFail.status === "ok") {
          expect(
            aliceFail.items.some((r) => r.kind === "private-note"),
          ).toBe(true);
          expect(
            bobFail.items.some((r) => r.kind === "private-note"),
          ).toBe(false);
          expect(
            bobFail.items.some((r) => r.sourceTopicId === "top/4"),
          ).toBe(true);
        }

        const pullRes = topics.pullBoardWindow(ALICE_DID);
        expect(pullRes.status).toBe("ok");
        expect(topics.surveyIndex(ALICE_DID, 217).length).toBe(9);
      } finally {
        topics.close();
        profiles.close();
      }
    });

    it("stores opaque of:fid1:... primary keys, userland NamesMap + transactional counter tuples, and unnumbered legacy topics with CapabilityRef mentions", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const topics = await CompiledTopicsWorkspace.create({ profiles });
      try {
        // Every topic tuple in SQLite has an opaque of:fid1:... primary key (zero top/N keys).
        const storedTopics = topics.tupleStore.scanRelation(10);
        expect(storedTopics.length).toBe(7);
        for (const row of storedTopics) {
          expect(row.primaryKey).toMatch(/^of:fid1:[A-Za-z0-9_-]{43}$/);
          expect(row.primaryKey).not.toMatch(/^top\//);
        }

        // Userland NamesMap relation maps decimal shortName -> CapabilityRef(of:fid1:...).
        const cap1 = topics.getNamedTopicCapability("1");
        expect(cap1).toBeDefined();
        expect(cap1?.handleId).toMatch(/^of:fid1:/);
        expect(topics.resolveTopicEntityId("top/1")).toBe(cap1?.handleId);
        expect(topics.resolveTopicEntityId("#1")).toBe(cap1?.handleId);
        expect(topics.resolveTopicEntityId("1")).toBe(cap1?.handleId);
        expect(topics.resolveTopicEntityId(`/${cap1?.handleId}`)).toBe(
          cap1?.handleId,
        );

        const counterRow = topics.tupleStore.getTuple(
          TOPIC_COUNTER_REL_ID,
          "names_counter",
        );
        expect(counterRow?.values[1]).toBe(7n);

        // Kernel authored-by integrity claim & http(s):// link validation.
        expect(topics.authoredPrincipalOfTopic("top/1")).toBe(ALICE_DID);
        expect(() =>
          topics.addLink({
            actorDid: ALICE_DID,
            topicId: "top/1",
            url: "javascript:alert(1)",
          })
        ).toThrow(/http\(s\):\/\//);

        // Create unnumbered legacy topic (no top/N entry in TOPIC_NAMES_REL_ID).
        const legacy = topics.createUnnumberedTopic({
          actorDid: ALICE_DID,
          title: "Unnumbered legacy research piece",
          body: "Created before sequential numbering existed.",
        });
        expect(legacy.entityId).toMatch(/^of:fid1:[A-Za-z0-9_-]{43}$/);
        expect(legacy.shortName).toBeUndefined();
        expect(legacy.numericId).toBe(0);
        expect(legacy.id).toBe(legacy.entityId);
        expect(
          topics.tupleStore.getTuple(TOPIC_NAMES_REL_ID, legacy.entityId),
        ).toBeUndefined();
        expect(
          topics.tupleStore.getTuple(TOPIC_COUNTER_REL_ID, "names_counter")
            ?.values[1],
        ).toBe(7n);

        // Open, rename, edit body, comment, and reference via CapabilityRef!
        expect(topics.getTopic(legacy.entityId, ALICE_DID)?.title).toBe(
          "Unnumbered legacy research piece",
        );
        const renamed = topics.setTitle({
          actorDid: ALICE_DID,
          topicId: legacy.entityId,
          title: "Unnumbered legacy piece (renamed)",
        });
        expect(renamed.id).toBe(legacy.entityId);
        expect(renamed.title).toBe("Unnumbered legacy piece (renamed)");

        topics.setBody({
          actorDid: ALICE_DID,
          topicId: legacy.entityId,
          body: "Updated unnumbered body content.",
        });
        const cmt = topics.addComment({
          actorDid: BOB_DID,
          topicId: legacy.entityId,
          body: "Commenting directly on unnumbered of:fid1:... piece!",
        });
        expect(cmt.body).toContain("unnumbered");

        // Bidirectional CapabilityRef mentions between unnumbered piece and top/1.
        topics.mention({
          actorDid: ALICE_DID,
          sourceCap: legacy.cellCap,
          targetCap: cap1!,
          note: "Legacy piece points to top/1",
        });
        const refsOnTop1 = topics.getReferencedBy("top/1", ALICE_DID, "fail");
        expect(refsOnTop1.status).toBe("ok");
        if (refsOnTop1.status === "ok") {
          expect(
            refsOnTop1.items.some((r) =>
              r.sourceEntityId === legacy.entityId &&
              r.sourceTopicId === legacy.entityId
            ),
          ).toBe(true);
        }

        const cap2 = topics.getNamedTopicCapability("2")!;
        topics.mention({
          actorDid: BOB_DID,
          sourceCap: cap2,
          targetCap: legacy.cellCap,
          note: "top/2 points to unnumbered piece",
        });
        const refsOnLegacy = topics.getReferencedBy(
          legacy.entityId,
          ALICE_DID,
          "fail",
        );
        expect(refsOnLegacy.status).toBe("ok");
        if (refsOnLegacy.status === "ok") {
          expect(
            refsOnLegacy.items.some((r) =>
              r.sourceTopicId === "top/2" &&
              r.targetEntityId === legacy.entityId
            ),
          ).toBe(true);
        }

        // Subsequent numbered topic still allocates top/8 cleanly.
        const nextNumbered = topics.submitTopic({
          actorDid: ALICE_DID,
          title: "Next numbered topic",
          body: "Allocates 8 via transactional counter tuple.",
        });
        expect(nextNumbered.id).toBe("top/8");
        expect(nextNumbered.shortName).toBe("8");
      } finally {
        topics.close();
        profiles.close();
      }
    });
  });

  describe("CompiledLunchPollWorkspace", () => {
    it("enforces profileless JOIN_NEEDS_PROFILE, 1-row keyed voting, winner ordering, timezone rollover, and 10x10 burst", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const poll = await CompiledLunchPollWorkspace.create({
        profiles,
        nowMs: Date.UTC(2026, 11, 8, 7, 30, 0), // 23:30 Dec 7 LA, 07:30 Dec 8 UTC, 16:30 Dec 8 Tokyo
      });
      try {
        expect(Object.keys(poll)).toEqual([]);
        expect(poll.verifyCompiledFunctions()).toBe(true);
        expect(POLL_THEME.colors.primary).toBe("#2f6f4e");

        // Visitor without a profile gets JOIN_NEEDS_PROFILE.
        const rejected = poll.joinAs(VISITOR_DID);
        expect(rejected.joined).toBe(false);
        expect(rejected.joinMessage).toBe(JOIN_NEEDS_PROFILE);
        expect(
          poll.getPollView({ viewerDid: VISITOR_DID }).joinMessage,
        ).toBe(JOIN_NEEDS_PROFILE);

        // Creating a profile unblocks joining + triggers disambiguation if name collides.
        profiles.createProfile({
          principalDid: VISITOR_DID,
          name: "Alice Chen",
          avatar: "🦉",
        });
        const joined = poll.joinAs(VISITOR_DID);
        expect(joined.joined).toBe(true);
        const initials = getInitialsByName([
          "Alice Chen",
          "Bob Rivera",
          "Charlie Kim",
          "Alice Chen",
        ]);
        expect(initials.get("Alice Chen")).toBeDefined();

        // Keyed single-tuple vote: recast touches 1 existing row and appends 1 WAL record.
        const initialCast = poll.castVote({
          viewerPrincipal: VISITOR_DID,
          optionId: "opt-3",
          voteType: "green",
        });
        expect(initialCast.voteKey).toBe(voteKeyFor(VISITOR_DID, "opt-3"));
        expect(initialCast.action).toBe("cast");
        expect(initialCast.counters.walRecordsWritten).toBe(1);

        const recast = poll.castVote({
          viewerPrincipal: VISITOR_DID,
          optionId: "opt-3",
          voteType: "yellow",
        });
        expect(recast.action).toBe("recast");
        expect(recast.counters.rowsVisited).toBe(1);
        expect(recast.counters.walRecordsWritten).toBe(1);

        // Same-color toggle clears vote cleanly.
        const toggled = poll.castVote({
          viewerPrincipal: VISITOR_DID,
          optionId: "opt-3",
          voteType: "yellow",
        });
        expect(toggled.action).toBe("cleared");
        expect(toggled.counters.rowsVisited).toBe(1);

        // Winner rule: fewest reds, then most greens.
        // Seeded: opt-1 has 0 red, 2 green; opt-2 has 1 red, 1 green -> opt-1 wins.
        const boardUtc = poll.getPollView({
          viewerDid: ALICE_DID,
          timeZone: "UTC",
        });
        expect(boardUtc.winner?.option.title).toBe("Mensho Tokyo Ramen");
        expect(boardUtc.history.length).toBe(2);
        expect(boardUtc.lunchStats.length).toBe(2);

        // Timezone rollover with 0 WAL writes.
        const laFirst = poll.getPollView({
          viewerDid: ALICE_DID,
          timeZone: "America/Los_Angeles",
        });
        const laRepeat = poll.getPollView({
          viewerDid: ALICE_DID,
          timeZone: "America/Los_Angeles",
        });
        const tokyoCross = poll.getPollView({
          viewerDid: ALICE_DID,
          timeZone: "Asia/Tokyo",
        });
        expect(laFirst.todayDate).toBe(
          dayKeyOf(Date.UTC(2026, 11, 8, 7, 30, 0), "America/Los_Angeles"),
        );
        expect(laFirst.frontierHit).toBe(false);
        expect(laRepeat.frontierHit).toBe(true);
        expect(tokyoCross.todayDate).toBe(
          dayKeyOf(Date.UTC(2026, 11, 8, 7, 30, 0), "Asia/Tokyo"),
        );
        expect(tokyoCross.frontierHit).toBe(false);
        expect(tokyoCross.walRecordsWritten).toBe(0);

        // Log visit + remove option while Lunch stats survives from history.
        poll.logVisit({
          viewerPrincipal: ALICE_DID,
          optionId: "opt-4",
          timeZone: "UTC",
        });
        poll.removeOption({
          viewerPrincipal: ALICE_DID,
          optionId: "opt-4",
        });
        const afterRemove = poll.getPollView({ timeZone: "UTC" });
        expect(
          afterRemove.lunchStats.some((s) => s.title === "Tartine Manufactory"),
        ).toBe(true);

        // 10x10 = 100 concurrent keyed vote burst.
        const burst = poll.runKeyedVoteBurst(10, 10);
        expect(burst.waveCount).toBe(100);
        expect(burst.counters.walRecordsWritten).toBe(100);
      } finally {
        poll.close();
        profiles.close();
      }
    });

    it("enforces <TrustedSurface> & represents-principal on join, authored-by vote anti-forgery, and IsAdmin integrity floor on all host verbs", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const poll = await CompiledLunchPollWorkspace.create({ profiles });
      try {
        expect(poll.representedPrincipalOfParticipant(ALICE_DID)).toBe(
          ALICE_DID,
        );
        expect(poll.authoredPrincipalOfVote(voteKeyFor(ALICE_DID, "opt-1")))
          .toBe(ALICE_DID);

        // Join requires valid <TrustedSurface> and kernel represents-principal.
        expect(() =>
          poll.joinAs(CHARLIE_DID, { gesture: { bypassTrustedSurface: true } })
        ).toThrow(/Unreviewed write refused/);
        expect(() =>
          poll.joinAs(CHARLIE_DID, {
            gesture: { visualState: { dwellMs: 40 } },
          })
        ).toThrow();
        expect(() =>
          poll.joinAs(CHARLIE_DID, { gesture: { containsIframe: true } })
        ).toThrow();

        profiles.createForgedUnverifiedProfileForTesting({
          profileId: VISITOR_DID,
          claimedPrincipalDid: VISITOR_DID,
          actorDid: BOB_DID,
          name: "Forged Visitor",
          avatar: "🦹",
        });
        expect(() => poll.joinAs(VISITOR_DID)).toThrow(/represents-principal/);

        // Vote anti-forgery / anti-overwrite checks.
        poll.joinAs(CHARLIE_DID);
        expect(() =>
          poll.castVote({
            viewerPrincipal: CHARLIE_DID,
            voterProfileDid: ALICE_DID,
            optionId: "opt-1",
            voteType: "red",
          })
        ).toThrow(/CFC_AUTHORSHIP_VIOLATION/);
        expect(() =>
          poll.castVote({
            viewerPrincipal: CHARLIE_DID,
            overrideVoteKey: voteKeyFor(ALICE_DID, "opt-1"),
            optionId: "opt-1",
            voteType: "red",
          })
        ).toThrow(/CFC_AUTHORSHIP_VIOLATION/);

        // Non-host Charlie fails closed at the CFC IsAdmin integrity floor on all 6 admin verbs.
        const initialHistoryId = poll.getPollView().history[0]!.id;
        expect(() =>
          poll.addOption({
            viewerPrincipal: CHARLIE_DID,
            title: "Unauthorized Sushi",
          })
        ).toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);
        expect(() =>
          poll.removeOption({
            viewerPrincipal: CHARLIE_DID,
            optionId: "opt-1",
          })
        ).toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);
        expect(() => poll.resetVotes({ viewerPrincipal: CHARLIE_DID })).toThrow(
          /CFC_INTEGRITY_FLOOR_UNMET/,
        );
        expect(() =>
          poll.logVisit({
            viewerPrincipal: CHARLIE_DID,
            optionId: "opt-1",
          })
        ).toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);
        expect(() =>
          poll.removeHistoryEntry({
            viewerPrincipal: CHARLIE_DID,
            historyId: initialHistoryId,
          })
        ).toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);
        expect(() => poll.clearHistory({ viewerPrincipal: CHARLIE_DID }))
          .toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);

        // Transferring host to Bob moves IsAdmin authority: Bob succeeds, Alice now fails closed!
        poll.claimHost(BOB_DID);
        expect(() =>
          poll.addOption({
            viewerPrincipal: ALICE_DID,
            title: "Former Host Option",
          })
        ).toThrow(/CFC_INTEGRITY_FLOOR_UNMET/);

        const bobOpt = poll.addOption({
          viewerPrincipal: BOB_DID,
          title: "Bob's Ramen House",
        });
        const bobVisit = poll.logVisit({
          viewerPrincipal: BOB_DID,
          optionId: bobOpt.id,
        });
        expect(
          poll.removeHistoryEntry({
            viewerPrincipal: BOB_DID,
            historyId: bobVisit.id,
          }),
        ).toBe(true);
        expect(poll.clearHistory({ viewerPrincipal: BOB_DID }))
          .toBeGreaterThanOrEqual(1);
        expect(poll.resetVotes({ viewerPrincipal: BOB_DID }))
          .toBeGreaterThanOrEqual(1);
      } finally {
        poll.close();
        profiles.close();
      }
    });
  });

  describe("CompiledFabriChatWorkspace", () => {
    it("supports group rooms, DMs, ShareInbox invites via TrustedSurface, sameNameMarks, threads, and moderation", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const chat = await CompiledFabriChatWorkspace.create({ profiles });
      try {
        expect(Object.keys(chat)).toEqual([]);
        expect(chat.verifyCompiledFunctions()).toBe(true);
        expect(FABRICHAT_QUICK_REACTIONS).toEqual([
          "👍",
          "❤️",
          "😂",
          "😮",
          "😢",
          "🎉",
        ]);

        // Seeded rooms: #fabrichat-general, #compiler-cfc-wg (TeamEng only), DM Alice<->Bob.
        const aliceRooms = chat.listRooms(ALICE_DID);
        const charlieRooms = chat.listRooms(CHARLIE_DID);
        expect(aliceRooms.length).toBe(3);
        expect(charlieRooms.map((r) => r.slug)).toEqual(["fabrichat-general"]);

        const cfcRoom = aliceRooms.find((r) => r.slug === "compiler-cfc-wg")!;
        expect(chat.getRoomView(cfcRoom.id, CHARLIE_DID).status).toBe(
          "refused",
        );

        // Owner invites Charlie via <TrustedSurface> addMember (< 50 us check) + ShareInbox offer.
        const added = chat.addMember({
          actorPrincipal: ALICE_DID,
          roomId: cfcRoom.id,
          targetPrincipal: CHARLIE_DID,
        });
        expect(added.ok).toBe(true);
        expect(added.verifyLatencyUs).toBeLessThan(1000);
        const charlieOffers = profiles.listInboxOffers(CHARLIE_DID);
        expect(charlieOffers.length).toBe(1);
        chat.acceptRoomOffer({
          viewerPrincipal: CHARLIE_DID,
          offerId: charlieOffers[0].id,
        });
        expect(chat.getRoomView(cfcRoom.id, CHARLIE_DID).status).toBe("ok");

        // Visitor creates profile colliding with "Alice Chen" -> sameNameMarks disambiguates!
        profiles.createProfile({
          principalDid: VISITOR_DID,
          name: "Alice Chen",
          avatar: "🦊",
        });
        const general = aliceRooms.find((r) => r.slug === "fabrichat-general")!;
        chat.joinRoomByLink({
          viewerPrincipal: VISITOR_DID,
          roomId: general.id,
        });
        const visitorMsg = chat.sendMessage({
          senderPrincipal: VISITOR_DID,
          roomId: general.id,
          body: "Hello from the second Alice Chen!",
        });
        const generalView = chat.getRoomView(general.id, ALICE_DID);
        expect(generalView.status).toBe("ok");
        if (generalView.status === "ok") {
          const alicePart = generalView.participants.find((p) =>
            p.principalDid === ALICE_DID
          );
          const visitorPart = generalView.participants.find((p) =>
            p.principalDid === VISITOR_DID
          );
          expect(alicePart?.sameNameMark).toBe(`…${ALICE_DID.slice(-6)}`);
          expect(visitorPart?.sameNameMark).toBe(`…${VISITOR_DID.slice(-6)}`);
        }

        // Thread reply (thread-only vs alsoToMain), quote, reactions, edit, delete, obliterate.
        const rootMsg = generalView.status === "ok"
          ? generalView.mainMessages[0].record
          : visitorMsg;
        chat.sendMessage({
          senderPrincipal: CHARLIE_DID,
          roomId: general.id,
          body: "Thread-only note inside root",
          threadRootId: rootMsg.id,
          alsoToMain: false,
        });
        chat.toggleReaction({
          actorPrincipal: ALICE_DID,
          roomId: general.id,
          messageId: visitorMsg.id,
          emoji: "❤️",
        });
        const edited = chat.editMessage({
          actorPrincipal: VISITOR_DID,
          roomId: general.id,
          messageId: visitorMsg.id,
          newBody: "Updated hello!",
        });
        expect(edited.editedAtNsec).toBeDefined();

        // Author delete vs owner obliterate exact bodyText rules.
        const tempMsg = chat.sendMessage({
          senderPrincipal: BOB_DID,
          roomId: general.id,
          body: "Typo message",
        });
        chat.deleteMessage({
          actorPrincipal: BOB_DID,
          roomId: general.id,
          messageId: tempMsg.id,
        });
        chat.obliterateMessage({
          actorPrincipal: ALICE_DID,
          roomId: general.id,
          messageId: visitorMsg.id,
        });

        const afterMod = chat.getRoomView(general.id, ALICE_DID);
        expect(afterMod.status).toBe("ok");
        if (afterMod.status === "ok") {
          const deletedView = afterMod.allMessages.find((m) =>
            m.record.id === tempMsg.id
          );
          const oblitView = afterMod.allMessages.find((m) =>
            m.record.id === visitorMsg.id
          );
          expect(deletedView?.displayBody).toBe("This message was deleted.");
          expect(oblitView?.displayBody).toBe("This message was removed.");
        }

        // 1:1 DM deduplication + archive state.
        const dm1 = chat.openDirect({
          viewerPrincipal: ALICE_DID,
          counterpartPrincipal: BOB_DID,
        });
        const dm2 = chat.openDirect({
          viewerPrincipal: BOB_DID,
          counterpartPrincipal: ALICE_DID,
        });
        expect(dm1.id).toBe(dm2.id);
        chat.setRoomArchiveState({
          viewerPrincipal: ALICE_DID,
          roomId: dm1.id,
          state: "archived",
        });
        expect(
          chat.listRooms(ALICE_DID, "archived").some((r) => r.id === dm1.id),
        ).toBe(true);
      } finally {
        chat.close();
        profiles.close();
      }
    });

    it("enforces all 8 <TrustedSurface> actions and rejects direct unreviewed or spoofed gesture writes", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const chat = await CompiledFabriChatWorkspace.create({ profiles });
      try {
        const general = chat.listRooms(ALICE_DID).find((r) =>
          r.slug === "fabrichat-general"
        )!;
        const msg = chat.sendMessage({
          senderPrincipal: ALICE_DID,
          roomId: general.id,
          body: "Anchor message for TrustedSurface checks",
        });
        const rx = chat.sendReaction({
          actorPrincipal: BOB_DID,
          roomId: general.id,
          messageId: msg.id,
          emoji: "👍",
        });

        // Unendorsed planHash / unreviewed direct tuple write fails closed.
        const directUnreviewed = chat.attemptDirectUnreviewedTupleWrite({
          actorPrincipal: ALICE_DID,
          roomId: general.id,
          body: "Raw unreviewed write",
        });
        expect(directUnreviewed.permitted).toBe(false);
        const badPlanWrite = chat.attemptDirectUnreviewedTupleWrite({
          actorPrincipal: ALICE_DID,
          roomId: general.id,
          body: "Forged planHash write",
          unendorsedPlanHash: "blake3:00000000000000000000000000000000",
        });
        expect(badPlanWrite.permitted).toBe(false);

        // 1. CHAT_START_SURFACE / CHAT_START_ACTION (startGroupRoom & openDirect)
        expect(() =>
          chat.startGroupRoom({
            creatorPrincipal: ALICE_DID,
            title: "Bypass Group",
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow();
        expect(() =>
          chat.openDirect({
            viewerPrincipal: ALICE_DID,
            counterpartPrincipal: CHARLIE_DID,
            gesture: { surfaceId: CHAT_SEND_SURFACE },
          })
        ).toThrow();

        // 2. CHAT_SEND_SURFACE / CHAT_SEND_ACTION (bypass, short dwell, iframe)
        expect(() =>
          chat.sendMessage({
            senderPrincipal: ALICE_DID,
            roomId: general.id,
            body: "Short dwell",
            gesture: { visualState: { dwellMs: 100 } },
          })
        ).toThrow();
        expect(() =>
          chat.sendMessage({
            senderPrincipal: ALICE_DID,
            roomId: general.id,
            body: "Iframe spoof",
            gesture: { containsIframe: true },
          })
        ).toThrow();

        // 3. CHAT_EDIT_SURFACE / CHAT_EDIT_ACTION
        expect(() =>
          chat.editMessage({
            actorPrincipal: ALICE_DID,
            roomId: general.id,
            messageId: msg.id,
            newBody: "Unreviewed edit",
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow();

        // 4. CHAT_DELETE_SURFACE / CHAT_DELETE_ACTION
        expect(() =>
          chat.deleteMessage({
            actorPrincipal: ALICE_DID,
            roomId: general.id,
            messageId: msg.id,
            gesture: { actionId: "WrongDeleteAction" },
          })
        ).toThrow();

        // 5. CHAT_OBLITERATE_SURFACE / CHAT_OBLITERATE_ACTION
        expect(() =>
          chat.obliterateMessage({
            actorPrincipal: ALICE_DID,
            roomId: general.id,
            messageId: msg.id,
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow();

        // 6. CHAT_REACT_SURFACE / CHAT_REACT_ACTION
        expect(() =>
          chat.sendReaction({
            actorPrincipal: ALICE_DID,
            roomId: general.id,
            messageId: msg.id,
            emoji: "🎉",
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow();

        // 7. CHAT_REACT_SURFACE / CHAT_UNREACT_ACTION
        expect(() =>
          chat.deleteReaction({
            actorPrincipal: BOB_DID,
            roomId: general.id,
            reactionId: rx.id,
            gesture: { actionId: "ChatReact" },
          })
        ).toThrow();

        // 8. CHAT_RETITLE_SURFACE & CHAT_ADD_MEMBER_SURFACE
        expect(() =>
          chat.setRoomTitle({
            actorPrincipal: ALICE_DID,
            roomId: general.id,
            title: "Bypass Retitle",
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow();
        expect(() =>
          chat.setThreadTitle({
            actorPrincipal: ALICE_DID,
            roomId: general.id,
            threadRootId: msg.id,
            title: "Bypass Thread Title",
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow();
        expect(() =>
          chat.addMember({
            actorPrincipal: ALICE_DID,
            roomId: general.id,
            targetPrincipal: CHARLIE_DID,
            gesture: { bypassTrustedSurface: true },
          })
        ).toThrow();
      } finally {
        chat.close();
        profiles.close();
      }
    });

    it("checks kernel authored-by integrity across multi-profile switches, blocks shared-profile hijacks, and refuses forged profiles", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const chat = await CompiledFabriChatWorkspace.create({ profiles });
      try {
        const aliceAlt = profiles.createProfile({
          profileId: "profile:alice-secondary",
          principalDid: ALICE_DID,
          name: "Alice Work Alt",
          avatar: "🛰️",
        });
        const general = chat.listRooms(ALICE_DID).find((r) =>
          r.slug === "fabrichat-general"
        )!;

        // Alice sends message + reaction under primary profile, then acts under aliceAlt!
        const aliceMsg = chat.sendMessage({
          senderPrincipal: ALICE_DID,
          selectedProfileId: ALICE_DID,
          roomId: general.id,
          body: "Sent under primary profile",
        });
        expect(aliceMsg.id).toMatch(/^of:fid1:/);
        expect(chat.authoredPrincipalOfMessage(aliceMsg.id)).toBe(ALICE_DID);

        const aliceRx = chat.sendReaction({
          actorPrincipal: ALICE_DID,
          selectedProfileId: ALICE_DID,
          roomId: general.id,
          messageId: aliceMsg.id,
          emoji: "🎉",
        });
        expect(aliceRx.id).toMatch(/^of:fid1:/);
        expect(chat.authoredPrincipalOfReaction(aliceRx.id)).toBe(ALICE_DID);

        // Bob passing Alice's profile cell ID CANNOT hijack edit, delete, or unreact!
        expect(() =>
          chat.editMessage({
            actorPrincipal: BOB_DID,
            selectedProfileId: ALICE_DID,
            roomId: general.id,
            messageId: aliceMsg.id,
            newBody: "Hijacked by Bob",
          })
        ).toThrow();
        expect(() =>
          chat.deleteMessage({
            actorPrincipal: BOB_DID,
            selectedProfileId: ALICE_DID,
            roomId: general.id,
            messageId: aliceMsg.id,
          })
        ).toThrow();
        expect(() =>
          chat.deleteReaction({
            actorPrincipal: BOB_DID,
            selectedProfileId: ALICE_DID,
            roomId: general.id,
            reactionId: aliceRx.id,
          })
        ).toThrow();

        // Alice acting under aliceAlt CAN edit, remove reaction, and soft-delete!
        const edited = chat.editMessage({
          actorPrincipal: ALICE_DID,
          selectedProfileId: aliceAlt.profileId,
          roomId: general.id,
          messageId: aliceMsg.id,
          newBody: "Edited while wearing secondary profile",
        });
        expect(edited.body).toBe("Edited while wearing secondary profile");
        expect(
          chat.deleteReaction({
            actorPrincipal: ALICE_DID,
            selectedProfileId: aliceAlt.profileId,
            roomId: general.id,
            reactionId: aliceRx.id,
          }),
        ).toBe(true);
        const softDeleted = chat.deleteMessage({
          actorPrincipal: ALICE_DID,
          selectedProfileId: aliceAlt.profileId,
          roomId: general.id,
          messageId: aliceMsg.id,
        });
        expect(softDeleted.body).toBeUndefined();

        // In a direct room, Alice under aliceAlt can obliterate her own message, while Bob cannot!
        const dm = chat.openDirect({
          viewerPrincipal: ALICE_DID,
          counterpartPrincipal: BOB_DID,
        });
        const aliceDmMsg = chat.sendMessage({
          senderPrincipal: ALICE_DID,
          selectedProfileId: ALICE_DID,
          roomId: dm.id,
          body: "Alice DM under primary",
        });
        expect(() =>
          chat.obliterateMessage({
            actorPrincipal: BOB_DID,
            selectedProfileId: ALICE_DID,
            roomId: dm.id,
            messageId: aliceDmMsg.id,
          })
        ).toThrow();
        const oblitDm = chat.obliterateMessage({
          actorPrincipal: ALICE_DID,
          selectedProfileId: aliceAlt.profileId,
          roomId: dm.id,
          messageId: aliceDmMsg.id,
        });
        expect(oblitDm.authorProfile).toBeUndefined();
        expect(chat.authoredPrincipalOfMessage(aliceDmMsg.id)).toBe(ALICE_DID);

        // Forged profile lacking represents-principal is refused.
        const forged = profiles.createForgedUnverifiedProfileForTesting({
          profileId: "profile:forged-unverified",
          claimedPrincipalDid: ALICE_DID,
          actorDid: BOB_DID,
          name: "Forged",
          avatar: "💀",
        });
        expect(() =>
          chat.sendMessage({
            senderPrincipal: ALICE_DID,
            selectedProfileId: forged.profileId,
            roomId: general.id,
            body: "Using forged profile",
          })
        ).toThrow(/represents-principal/);
      } finally {
        chat.close();
        profiles.close();
      }
    });

    it("enforces direct vs group obliteration rules, SpaceAccess (OWNER/WRITE/READ/NONE), tombstone invariants, flat threads, cross-space confinement, single-emoji, and Confidential user catalogs", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const chat = await CompiledFabriChatWorkspace.create({ profiles });
      try {
        expect(ownersMayObliterateIn("direct")).toBe(false);
        expect(ownersMayObliterateIn("group")).toBe(true);

        // 1. Direct room: both hold OWNER, neither can obliterate the other's message, addMember refused.
        const dm = chat.openDirect({
          viewerPrincipal: ALICE_DID,
          counterpartPrincipal: CHARLIE_DID,
        });
        expect(chat.getRoomAccess(dm.id, ALICE_DID)).toBe("OWNER");
        expect(chat.getRoomAccess(dm.id, CHARLIE_DID)).toBe("OWNER");
        expect(() =>
          chat.addMember({
            actorPrincipal: ALICE_DID,
            roomId: dm.id,
            targetPrincipal: BOB_DID,
          })
        ).toThrow(/Direct chats/);

        const charlieDm = chat.sendMessage({
          senderPrincipal: CHARLIE_DID,
          roomId: dm.id,
          body: "Charlie's DM message",
        });
        const aliceDmView = chat.getRoomView(dm.id, ALICE_DID);
        expect(aliceDmView.status).toBe("ok");
        if (aliceDmView.status === "ok") {
          const charlieMsgView = aliceDmView.allMessages.find((m) =>
            m.record.id === charlieDm.id
          )!;
          expect(charlieMsgView.messageRights).toEqual(NO_MESSAGE_RIGHTS);
        }
        expect(() =>
          chat.obliterateMessage({
            actorPrincipal: ALICE_DID,
            roomId: dm.id,
            messageId: charlieDm.id,
          })
        ).toThrow("Only its author can remove a message in this chat.");

        // 2. Group room: OWNER can obliterate Bob's authored message (re-stamping authored-by to Alice),
        // but OWNER can NEVER edit or soft-delete Bob's message, and WRITE member cannot obliterate!
        const group = chat.startGroupRoom({
          creatorPrincipal: ALICE_DID,
          title: "Moderation & Access Room",
          memberPrincipals: [BOB_DID, CHARLIE_DID],
          joinable: false,
        });
        const bobGroupMsg = chat.sendMessage({
          senderPrincipal: BOB_DID,
          roomId: group.id,
          body: "Bob's group message",
        });
        chat.sendReaction({
          actorPrincipal: CHARLIE_DID,
          roomId: group.id,
          messageId: bobGroupMsg.id,
          emoji: "❤️",
        });

        expect(() =>
          chat.editMessage({
            actorPrincipal: ALICE_DID,
            roomId: group.id,
            messageId: bobGroupMsg.id,
            newBody: "Owner trying to edit Bob's text",
          })
        ).toThrow("Only its author can edit a message.");
        expect(() =>
          chat.deleteMessage({
            actorPrincipal: ALICE_DID,
            roomId: group.id,
            messageId: bobGroupMsg.id,
          })
        ).toThrow("Only its author can delete a message.");
        expect(() =>
          chat.obliterateMessage({
            actorPrincipal: CHARLIE_DID,
            roomId: group.id,
            messageId: bobGroupMsg.id,
          })
        ).toThrow("Only an owner of this chat can remove a message.");

        const oblitGroupMsg = chat.obliterateMessage({
          actorPrincipal: ALICE_DID,
          roomId: group.id,
          messageId: bobGroupMsg.id,
        });
        expect(oblitGroupMsg.authorProfile).toBeUndefined();
        expect(oblitGroupMsg.body).toBeUndefined();
        expect(chat.authoredPrincipalOfMessage(bobGroupMsg.id)).toBe(ALICE_DID);
        expect(() =>
          chat.obliterateMessage({
            actorPrincipal: ALICE_DID,
            roomId: group.id,
            messageId: bobGroupMsg.id,
          })
        ).toThrow("That message was already removed.");

        // 3. Soft-delete tombstone preserves authorProfile, sentAtNsec, replyTo, and authored-by,
        // clears reactions, and blocks subsequent edits or reactions with "That message was deleted."!
        const root = chat.sendMessage({
          senderPrincipal: ALICE_DID,
          roomId: group.id,
          body: "Thread root message",
        });
        const bobReply = chat.sendMessage({
          senderPrincipal: BOB_DID,
          roomId: group.id,
          body: "Bob reply with reaction",
          replyToMessageCap: root.cellCap,
        });
        chat.sendReaction({
          actorPrincipal: ALICE_DID,
          roomId: group.id,
          messageId: bobReply.id,
          emoji: "👍",
        });
        const deletedBob = chat.deleteMessage({
          actorPrincipal: BOB_DID,
          roomId: group.id,
          messageId: bobReply.id,
        });
        expect(deletedBob.authorProfile).toBe(BOB_DID);
        expect(deletedBob.body).toBeUndefined();
        expect(deletedBob.sentAtNsec).toBe(bobReply.sentAtNsec);
        expect(
          capRefEquals(deletedBob.replyTo?.quotesCap, root.cellCap),
        ).toBe(true);
        expect(chat.authoredPrincipalOfMessage(bobReply.id)).toBe(BOB_DID);

        const viewAfterDel = chat.getRoomView(group.id, ALICE_DID);
        if (viewAfterDel.status === "ok") {
          const delRow = viewAfterDel.allMessages.find((m) =>
            m.record.id === bobReply.id
          )!;
          expect(delRow.reactions).toEqual([]);
          // Group OWNER still has canObliterate === true on a soft-deleted message that keeps its author!
          expect(delRow.messageRights).toEqual({
            canEdit: false,
            canDelete: false,
            canObliterate: true,
          });
        }
        expect(() =>
          chat.editMessage({
            actorPrincipal: BOB_DID,
            roomId: group.id,
            messageId: bobReply.id,
            newBody: "Resurrect",
          })
        ).toThrow("That message was deleted.");
        expect(() =>
          chat.toggleReaction({
            actorPrincipal: ALICE_DID,
            roomId: group.id,
            messageId: bobReply.id,
            emoji: "🎉",
          })
        ).toThrow("That message was deleted.");

        // 4. READ-only member can read room (canSend === false, NO_MESSAGE_RIGHTS) and is refused on writes; NONE cannot read.
        chat.setRoomAccess(group.id, CHARLIE_DID, "READ");
        const readOnlyView = chat.getRoomView(group.id, CHARLIE_DID);
        expect(readOnlyView.status).toBe("ok");
        if (readOnlyView.status === "ok") {
          expect(readOnlyView.accessLevel).toBe("READ");
          expect(readOnlyView.canSend).toBe(false);
          for (const m of readOnlyView.allMessages) {
            expect(m.messageRights).toEqual(NO_MESSAGE_RIGHTS);
          }
        }
        expect(() =>
          chat.sendMessage({
            senderPrincipal: CHARLIE_DID,
            roomId: group.id,
            body: "Write from READ role",
          })
        ).toThrow(/lacks WRITE access/);
        expect(() =>
          chat.toggleReaction({
            actorPrincipal: CHARLIE_DID,
            roomId: group.id,
            messageId: root.id,
            emoji: "👍",
          })
        ).toThrow(/lacks WRITE access/);
        expect(() =>
          chat.setRoomTitle({
            actorPrincipal: CHARLIE_DID,
            roomId: group.id,
            title: "Readonly Rename",
          })
        ).toThrow(/lacks WRITE access/);
        expect(() =>
          chat.setThreadTitle({
            actorPrincipal: CHARLIE_DID,
            roomId: group.id,
            threadRootId: root.id,
            title: "Readonly Thread",
          })
        ).toThrow(/lacks WRITE access/);
        expect(() =>
          chat.addMember({
            actorPrincipal: CHARLIE_DID,
            roomId: group.id,
            targetPrincipal: VISITOR_DID,
          })
        ).toThrow(/Only an owner/);

        chat.setRoomAccess(group.id, CHARLIE_DID, "NONE");
        expect(chat.getRoomView(group.id, CHARLIE_DID).status).toBe("refused");

        // 5. Cross-space confinement (isInRoomOf), flat-thread checkedReply rules, single-emoji, & Confidential catalog.
        expect(() =>
          chat.editMessage({
            actorPrincipal: CHARLIE_DID,
            roomId: dm.id,
            targetCap: root.cellCap,
            newBody: "Cross-space edit",
          })
        ).toThrow("That message isn't in this chat.");
        expect(() =>
          chat.sendMessage({
            senderPrincipal: ALICE_DID,
            roomId: dm.id,
            body: "Cross-space quote",
            replyToMessageCap: root.cellCap,
          })
        ).toThrow("That message isn't in this chat.");

        const threadOnlyMsg = chat.sendMessage({
          senderPrincipal: BOB_DID,
          roomId: group.id,
          body: "Inside thread only",
          threadRootCap: root.cellCap,
          alsoToMain: false,
        });
        expect(() =>
          chat.sendMessage({
            senderPrincipal: ALICE_DID,
            roomId: group.id,
            body: "Nested sub-thread attempt",
            threadRootCap: threadOnlyMsg.cellCap,
          })
        ).toThrow("That message is in a thread, so it can't start one.");

        const unrelatedMainMsg = chat.sendMessage({
          senderPrincipal: ALICE_DID,
          roomId: group.id,
          body: "Unrelated main message",
        });
        expect(() =>
          chat.sendMessage({
            senderPrincipal: BOB_DID,
            roomId: group.id,
            body: "Thread reply quoting outside thread",
            threadRootCap: root.cellCap,
            replyToMessageCap: unrelatedMainMsg.cellCap,
          })
        ).toThrow(
          "A reply in a thread can quote only a message of that thread.",
        );

        expect(() =>
          chat.sendMessage({
            senderPrincipal: ALICE_DID,
            roomId: group.id,
            body: "Main reply quoting thread-only message",
            replyToMessageCap: threadOnlyMsg.cellCap,
          })
        ).toThrow(
          "A reply in the conversation can quote only a message shown there.",
        );

        expect(() =>
          chat.sendReaction({
            actorPrincipal: ALICE_DID,
            roomId: group.id,
            messageId: root.id,
            emoji: "👍🎉",
          })
        ).toThrow("A reaction is a single emoji.");
        expect(() =>
          chat.sendReaction({
            actorPrincipal: ALICE_DID,
            roomId: group.id,
            messageId: root.id,
            emoji: "plus1",
          })
        ).toThrow("A reaction is a single emoji.");

        // Confidential per-user catalog: Alice can read her own, Bob cannot read Alice's!
        expect(chat.readUserCatalog(ALICE_DID).length).toBeGreaterThanOrEqual(
          3,
        );
        expect(() =>
          chat.readUserCatalog(BOB_DID, { targetCatalogOwnerDid: ALICE_DID })
        ).toThrow(/CFC_BOUNDARY_REFUSED/);
      } finally {
        chat.close();
        profiles.close();
      }
    });
  });
});
