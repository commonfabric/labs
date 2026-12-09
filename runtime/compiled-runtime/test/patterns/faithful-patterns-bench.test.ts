import { expect } from "@std/expect";
import { describe, it } from "@std/testing/bdd";

import {
  ALICE_DID,
  BOB_DID,
  capRefEquals,
  CompiledFabriChatWorkspace,
  CompiledProfileWorkspace,
  CompiledTopicsWorkspace,
  normalizeEntityId,
  parseTopicsBoardSnapshot,
  type TopicsBoardSnapshot,
} from "../../src/patterns/mod.ts";
import {
  buildSyntheticTopicsBoardSnapshot,
  runFaithfulPatternsBenchmark,
} from "../../src/slices/mod.ts";

describe("faithful-patterns-bench", () => {
  describe("Topics board snapshot import", () => {
    it("gracefully imports non-http(s) links and retracted rows without throwing", async () => {
      const synthetic: TopicsBoardSnapshot = parseTopicsBoardSnapshot({
        version: 1,
        capturedAt: "2026-12-09T09:00:00Z",
        spaceDid: "did:key:space:synthetic-topics",
        boardPieceId: "of:fid1:synthetic",
        topicCount: 2,
        maxNumericId: 10,
        topics: [
          {
            id: "top/10",
            numericId: 10,
            title: "Synthetic hub topic",
            body: "Base design document.",
            createdBy: {
              kind: "person",
              name: "Alice Chen",
              principalDid: ALICE_DID,
            },
            createdAt: "2026-12-08T10:00:00Z",
            lastActivityAt: "2026-12-08T12:00:00Z",
            links: [
              {
                id: "link-legacy-scheme",
                kind: "other",
                url: "cf://space/piece-ref",
                label: "Internal fabric link",
                addedBy: { kind: "legacy", name: "importer" },
                addedAt: "2026-12-08T10:05:00Z",
              },
              {
                id: "link-retracted",
                kind: "pr",
                url: "https://github.com/commonfabric/labs/pull/1",
                label: "Old PR",
                addedBy: { kind: "person", name: "Bob Rivera" },
                addedAt: "2026-12-08T10:06:00Z",
                removedAt: "2026-12-08T11:00:00Z",
              },
            ],
            comments: [
              {
                id: "cmt-active",
                body: "Active comment.",
                author: {
                  kind: "person",
                  name: "Bob Rivera",
                  principalDid: BOB_DID,
                },
                createdAt: "2026-12-08T11:30:00Z",
              },
              {
                id: "cmt-retracted",
                body: "Retracted draft referencing top/2.",
                author: { kind: "agent", name: "codex" },
                createdAt: "2026-12-08T11:00:00Z",
                removedAt: "2026-12-08T11:15:00Z",
              },
            ],
            mentions: [],
          },
          {
            id: "top/2",
            numericId: 2,
            title: "Follow-up referencing top/10",
            body: "Builds directly on (top/10).",
            createdBy: { kind: "agent", name: "claude" },
            createdAt: "2026-12-08T09:00:00Z",
            lastActivityAt: "2026-12-08T09:30:00Z",
            links: [],
            comments: [],
            mentions: [],
          },
        ],
      });

      const profiles = await CompiledProfileWorkspace.create();
      const workspace = await CompiledTopicsWorkspace.create({
        profiles,
        seedDefault: false,
      });
      try {
        expect(workspace.totalTopicCount).toBe(0);
        const stats = workspace.importSnapshot(synthetic, {
          replaceExisting: true,
        });
        expect(stats.importedTopics).toBe(2);
        expect(stats.maxNumericId).toBe(10);

        const top10 = workspace.getTopic("top/10", ALICE_DID);
        expect(top10).toBeDefined();
        expect(top10?.links.length).toBe(2);
        expect(top10?.links.filter((l) => !l.removedAt).length).toBe(1);
        expect(top10?.links[0]?.url).toBe("cf://space/piece-ref");
        expect(top10?.comments.length).toBe(2);
        expect(top10?.comments.filter((c) => !c.removedAt).length).toBe(1);

        // Prose mention from active top/2 body produces backlink on top/10,
        // while retracted comment on top/10 does NOT produce backlink on top/2.
        const backlinks10 = workspace.getReferencedBy(
          "top/10",
          ALICE_DID,
          "fail",
        );
        expect(backlinks10.status).toBe("ok");
        if (backlinks10.status === "ok") {
          expect(backlinks10.items.map((item) => item.sourceTopicId)).toEqual([
            "top/2",
          ]);
        }
        const backlinks2 = workspace.getReferencedBy(
          "top/2",
          ALICE_DID,
          "fail",
        );
        expect(backlinks2.status).toBe("ok");
        if (backlinks2.status === "ok") {
          expect(backlinks2.items).toEqual([]);
        }

        const next = workspace.submitTopic({
          actorDid: ALICE_DID,
          title: "Next topic after top/10",
          body: "Verifies sequence continuation.",
        });
        expect(next.id).toBe("top/11");
      } finally {
        workspace.close();
        profiles.close();
      }
    });

    it("imports a multi-hundred-topic board snapshot with opaque of:fid1:... identity, backlinks, and sequence continuation", async () => {
      const snapshot = buildSyntheticTopicsBoardSnapshot(120);
      expect(snapshot.topicCount).toBe(120);
      expect(snapshot.maxNumericId).toBe(120);
      expect(snapshot.topics.length).toBe(120);

      const profiles = await CompiledProfileWorkspace.create();
      const workspace = await CompiledTopicsWorkspace.create({
        profiles,
        seedDefault: true,
      });
      try {
        expect(workspace.totalTopicCount).toBe(7);
        const stats = workspace.importSnapshot(snapshot, {
          replaceExisting: true,
        });
        expect(stats.importedTopics).toBe(120);
        expect(stats.maxNumericId).toBe(120);
        expect(stats.importedComments).toBeGreaterThan(150);
        expect(stats.importedLinks).toBeGreaterThan(120);
        expect(stats.explicitCrossrefs).toBeGreaterThan(10);
        expect(stats.proseCrossrefs).toBeGreaterThan(10);
        expect(stats.totalCrossrefs).toBeGreaterThan(25);
        expect(workspace.totalTopicCount).toBe(120);

        const heaviest = workspace.getTopic("top/45", ALICE_DID);
        expect(heaviest).toBeDefined();
        expect(heaviest?.entityId).toMatch(/^of:fid1:/);
        expect(heaviest?.shortName).toBe("45");
        const snap45 = snapshot.topics.find((t) => t.numericId === 45);
        if (snap45?.address) {
          expect(heaviest?.entityId).toBe(normalizeEntityId(snap45.address));
        }
        expect(
          workspace.getTopic(heaviest!.entityId, ALICE_DID)?.id,
        ).toBe("top/45");
        expect(heaviest?.comments.filter((c) => !c.removedAt).length).toBe(59);
        expect(heaviest?.links.filter((l) => !l.removedAt).length).toBe(11);
        expect(heaviest?.body.length).toBeGreaterThan(3000);

        const hubRefs = workspace.getReferencedBy(
          "top/42",
          ALICE_DID,
          "fail",
        );
        expect(hubRefs.status).toBe("ok");
        if (hubRefs.status === "ok") {
          expect(hubRefs.items.length).toBeGreaterThanOrEqual(20);
        }

        const active50 = workspace.listActiveTopics(ALICE_DID, 50);
        expect(active50.length).toBe(50);

        const created = workspace.submitTopic({
          actorDid: ALICE_DID,
          title: "Post-snapshot continuation check",
          body: "Links back to @top/42.",
        });
        expect(created.id).toBe("top/121");
        expect(created.shortName).toBe("121");
        expect(created.entityId).toMatch(/^of:fid1:/);
        expect(
          workspace.getNamedTopicCapability("121")?.handleId,
        ).toBe(created.entityId);
        expect(workspace.listActiveTopics(ALICE_DID, 50)[0]?.id).toBe(
          "top/121",
        );

        const hubRefsAfter = workspace.getReferencedBy(
          "top/42",
          ALICE_DID,
          "fail",
        );
        expect(hubRefsAfter.status).toBe("ok");
        if (hubRefs.status === "ok" && hubRefsAfter.status === "ok") {
          expect(hubRefsAfter.items.length).toBe(hubRefs.items.length + 1);
        }
      } finally {
        workspace.close();
        profiles.close();
      }
    });
  });

  describe("FabriChat O(K) windowLimit view", () => {
    it("materializes only the requested visible window while preserving total count and quote CapabilityRef links", async () => {
      const profiles = await CompiledProfileWorkspace.create();
      const chat = await CompiledFabriChatWorkspace.create({ profiles });
      try {
        const general = chat.listRooms(ALICE_DID).find((r) =>
          r.slug === "fabrichat-general"
        )!;
        expect(general.id).toMatch(/^of:fid1:/);
        const initialView = chat.getRoomView(general.id, ALICE_DID);
        expect(initialView.status).toBe("ok");
        const firstSeeded = initialView.status === "ok"
          ? initialView.allMessages[0]!.record
          : undefined!;
        expect(firstSeeded.id).toMatch(/^of:fid1:/);
        expect(firstSeeded.id).not.toMatch(/^msg\//);

        const seeded = chat.seedBulkMessages(general.id, 1000);
        expect(seeded).toBe(1000);

        const tailReply = chat.sendMessage({
          senderPrincipal: BOB_DID,
          roomId: general.id,
          body: "Quoting initial message from deep room history!",
          replyToMessageCap: firstSeeded.cellCap,
        });
        expect(tailReply.id).toMatch(/^of:fid1:/);
        expect(tailReply.id).not.toMatch(/^msg\//);
        expect(
          capRefEquals(tailReply.replyTo?.quotesCap, firstSeeded.cellCap),
        ).toBe(true);

        const windowed = chat.getRoomView(general.id, ALICE_DID, {
          windowLimit: 50,
        });
        expect(windowed.status).toBe("ok");
        if (windowed.status === "ok") {
          expect(windowed.room.messageCount).toBe(1003);
          expect(windowed.allMessages.length).toBe(50);
          const last = windowed.allMessages[windowed.allMessages.length - 1];
          expect(last?.record.id).toBe(tailReply.id);
          expect(last?.quotedMessage?.id).toBe(firstSeeded.id);
          expect(last?.quotedMessage?.authorName).toBe("Alice Chen");
        }
      } finally {
        chat.close();
        profiles.close();
      }
    });
  });

  describe("runFaithfulPatternsBenchmark", () => {
    it("verifies compiler, Topics snapshot, LunchPoll, FabriChat, CFC parity, and O(K) history invariance", async () => {
      const synthetic = buildSyntheticTopicsBoardSnapshot(100);
      const report = await runFaithfulPatternsBenchmark({
        snapshot: synthetic,
        sampleIterations: 5,
        archivedSeedCount: 1_000,
      });

      expect(report.compiler.modules.length).toBe(6);
      for (const mod of report.compiler.modules) {
        expect(mod.allFunctionsVerified).toBe(true);
        expect(mod.loweredFunctions).toBeGreaterThan(0);
      }

      expect(report.topics.dataset.topicCount).toBe(100);
      expect(report.topics.dataset.maxNumericId).toBe(100);
      expect(report.topics.dataset.sqliteWalDiskBytesAfterImport)
        .toBeGreaterThan(50_000);
      expect(report.topics.fullBoardSurvey.returnedTopicCount).toBe(100);
      expect(report.topics.activeBoardOpenK50.windowSize).toBe(50);
      expect(report.topics.heaviestTopicOpen.topicId).toBe("top/45");
      expect(report.topics.heaviestTopicOpen.commentCount).toBe(59);
      expect(report.topics.hubBacklinks.hubTopicId).toBe("top/42");
      expect(report.topics.hubBacklinks.publicInboundBacklinkCount)
        .toBeGreaterThanOrEqual(15);
      expect(report.topics.hubBacklinks.charlieTeamEngFailStatus).toBe(
        "refused",
      );
      expect(report.topics.hubBacklinks.charlieSkipAuditEmitted).toBe(true);
      expect(report.topics.liveMutations.submitTopic.firstAllocatedId).toBe(
        "top/101",
      );
      expect(
        report.topics.liveMutations.submitTopic.firstAllocatedEntityId,
      ).toMatch(/^of:fid1:/);
      expect(
        report.topics.liveMutations.unnumberedTopicAndCapMention.entityId,
      ).toMatch(/^of:fid1:/);
      expect(
        report.topics.liveMutations.unnumberedTopicAndCapMention
          .capMentionVerified,
      ).toBe(true);
      expect(report.topics.historyInvariance.topActiveIdUnchanged).toBe(true);
      expect(report.topics.historyInvariance.expandedTopicCount)
        .toBeGreaterThan(1_100);
      expect(report.topics.historyInvariance.boardOpenAfterMs.medianMs)
        .toBeLessThan(25);
      expect(report.topics.historyInvariance.getTopicAfterUs.medianUs)
        .toBeLessThan(5000);

      expect(report.lunchPoll.keyedSingleVote.recastRowsVisited)
        .toBeLessThanOrEqual(1);
      expect(report.lunchPoll.keyedSingleVote.clearRowsVisited)
        .toBeLessThanOrEqual(1);
      expect(report.lunchPoll.burst10x10.waveCount).toBe(100);
      expect(report.lunchPoll.timezoneRolloverInvariance.walWritesAt100).toBe(
        0,
      );
      expect(report.lunchPoll.timezoneRolloverInvariance.walWritesAt10k).toBe(
        0,
      );
      expect(report.lunchPoll.timezoneRolloverInvariance.votesAtLargeScale)
        .toBe(10_000);
      expect(report.lunchPoll.cfcIntegrity.nonHostAdminRejected).toBe(true);
      expect(report.lunchPoll.cfcIntegrity.voteForgeryRejected).toBe(true);

      expect(report.fabriChatAndProfile.profileHome.foreignSpoofRejected).toBe(
        true,
      );
      expect(
        report.fabriChatAndProfile.profileHome.tamperedPictureFallbackVerified,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.profileHome.selfAssertedIdentityRejected,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.profileHome.ownerPrivateBoundaryRefused,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.profileHome.shareInboxCrossUserIsolated,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.firstMessageEntityId,
      ).toMatch(/^of:fid1:/);
      expect(
        report.fabriChatAndProfile.fabriChat.unreviewedGestureRejected,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.authoredByMultiProfileEditVerified,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.sharedProfileHijackRejected,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.directCrossObliterateRejected,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.userCatalogBoundaryRefused,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.extractedTopicMentionVerified,
      ).toBe(true);
      expect(report.fabriChatAndProfile.fabriChat.visibleCountAt100).toBe(50);
      expect(report.fabriChatAndProfile.fabriChat.visibleCountAt10k).toBe(50);
      expect(report.fabriChatAndProfile.fabriChat.totalCountAt10k).toBe(10_000);
      expect(report.fabriChatAndProfile.fabriChat.roomOpenAt10kMs.medianMs)
        .toBeLessThan(25);

      expect(report.memoryAndDisk.wasmBinaryBytes).toBeGreaterThan(0);
      expect(report.memoryAndDisk.wasmLinearMemoryBytes).toBeGreaterThan(0);
    });
  });
});
