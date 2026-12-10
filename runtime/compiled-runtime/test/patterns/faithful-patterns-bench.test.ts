import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import { describe, it } from "@std/testing/bdd";

import {
  compilePatternSource,
  normalizeEntityId,
  SpaceHost,
} from "@commonfabric/compiled-runtime";

import {
  buildSyntheticTopicsBoardSnapshot,
  runFaithfulPatternsBenchmark,
} from "../../benchmarks/mod.ts";
import {
  ALICE_DEMO_DID,
  BOB_DEMO_DID,
  importTopicsSnapshotIntoSpace,
  parseTopicsBoardSnapshot,
} from "../../demo/seed.ts";

const PACKAGE_ROOT = fromFileUrl(new URL("../..", import.meta.url));

describe("faithful-patterns-bench", () => {
  describe("Topics board snapshot import into pure-TSX SpaceHost", () => {
    it("imports non-http(s) links, filters retracted comments and links, and continues sequence numbering in .wasm", async () => {
      // Verifies importTopicsSnapshotIntoSpace() populates patterns/topics.tsx
      // relations directly in SpaceHost without host wrapper classes.

      const synthetic = parseTopicsBoardSnapshot({
        spaceDid: "did:key:space:synthetic-topics",
        boardPieceId: "of:fid1:synthetic",
        capturedAt: "2026-12-09T09:00:00Z",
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
              principalDid: ALICE_DEMO_DID,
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
                  principalDid: BOB_DEMO_DID,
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

      const host = await SpaceHost.create();
      try {
        host.setPrincipalClearance(ALICE_DEMO_DID, [
          "team-eng",
          "owner-private",
        ]);
        const [profilesSrc, topicsSrc] = await Promise.all([
          Deno.readTextFile(join(PACKAGE_ROOT, "patterns/profile-home.tsx")),
          Deno.readTextFile(join(PACKAGE_ROOT, "patterns/topics.tsx")),
        ]);
        await host.mountSpace({
          spaceId: "profiles",
          bundle: compilePatternSource({
            file: "patterns/profile-home.tsx",
            sourceText: profilesSrc,
          }),
        });
        await host.mountSpace({
          spaceId: "topics",
          bundle: compilePatternSource({
            file: "patterns/topics.tsx",
            sourceText: topicsSrc,
          }),
          wishMap: { "#profile": "profiles" },
        });

        host.dispatchHandler("profiles", "createProfile", {
          callerDid: ALICE_DEMO_DID,
          args: { name: "Alice Chen", avatar: "🧭", bio: "" },
        });

        const summary = importTopicsSnapshotIntoSpace(
          host,
          host.getSpace("topics"),
          synthetic,
        );
        expect(summary.importedTopics).toBe(2);
        expect(summary.maxNumericId).toBe(10);

        const activeLinks = host.queryView("topics", "topicLinksView", {
          viewerDid: ALICE_DEMO_DID,
          params: { topicId: "top/10" },
        });
        expect(activeLinks.records).toHaveLength(1);
        expect(activeLinks.records[0].url).toBe("cf://space/piece-ref");

        const activeComments = host.queryView("topics", "topicCommentsView", {
          viewerDid: ALICE_DEMO_DID,
          params: { topicId: "top/10" },
        });
        expect(activeComments.records).toHaveLength(1);

        // Active top/2 body produces backlink on top/10; retracted comment on
        // top/10 does NOT produce backlink on top/2.
        const backlinks10 = host.queryView("topics", "topicInboundRefsView", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "fail",
          params: { topicId: "top/10" },
        });
        expect(backlinks10.status).toBe("ok");
        expect(backlinks10.records.map((r) => r.sourceTopicId)).toEqual([
          "top/2",
        ]);

        const backlinks2 = host.queryView("topics", "topicInboundRefsView", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "fail",
          params: { topicId: "top/2" },
        });
        expect(backlinks2.records).toEqual([]);

        // Next .wasm submitTopic allocates top/11 after maxNumericId = 10.
        host.dispatchHandler("topics", "submitTopic", {
          callerDid: ALICE_DEMO_DID,
          args: {
            title: "Next topic after top/10",
            body: "Verifies sequence continuation.",
            isTeamOnly: false,
          },
        });
        const top11 = host.queryView("topics", "selectedTopicView", {
          viewerDid: ALICE_DEMO_DID,
          params: { topicId: "top/11" },
        });
        expect(top11.records).toHaveLength(1);
        expect(top11.records[0].title).toBe("Next topic after top/10");
      } finally {
        host.close();
      }
    });

    it("imports a 120-topic board snapshot with opaque of:fid1:... identity, K=50 active window, and hub backlinks", async () => {
      // Verifies multi-hundred-topic hydration and DemandIvmEngine K=50 bounds.

      const snapshot = buildSyntheticTopicsBoardSnapshot(120);
      const host = await SpaceHost.create();
      try {
        host.setPrincipalClearance(ALICE_DEMO_DID, [
          "team-eng",
          "owner-private",
        ]);
        const [profilesSrc, topicsSrc] = await Promise.all([
          Deno.readTextFile(join(PACKAGE_ROOT, "patterns/profile-home.tsx")),
          Deno.readTextFile(join(PACKAGE_ROOT, "patterns/topics.tsx")),
        ]);
        await host.mountSpace({
          spaceId: "profiles",
          bundle: compilePatternSource({
            file: "patterns/profile-home.tsx",
            sourceText: profilesSrc,
          }),
        });
        await host.mountSpace({
          spaceId: "topics",
          bundle: compilePatternSource({
            file: "patterns/topics.tsx",
            sourceText: topicsSrc,
          }),
          wishMap: { "#profile": "profiles" },
        });
        host.dispatchHandler("profiles", "createProfile", {
          callerDid: ALICE_DEMO_DID,
          args: { name: "Alice Chen", avatar: "🧭", bio: "" },
        });

        const summary = importTopicsSnapshotIntoSpace(
          host,
          host.getSpace("topics"),
          snapshot,
        );
        expect(summary.importedTopics).toBe(120);
        expect(summary.maxNumericId).toBe(120);

        const snap45 = snapshot.topics.find((t) => t.numericId === 45)!;
        const heavy = host.queryView("topics", "selectedTopicView", {
          viewerDid: ALICE_DEMO_DID,
          params: { topicId: "top/45" },
        });
        expect(heavy.records).toHaveLength(1);
        expect(heavy.records[0].entityId).toBe(
          normalizeEntityId(snap45.address!),
        );

        const active50 = host.queryView("topics", "activeTopicsWindow", {
          viewerDid: ALICE_DEMO_DID,
        });
        expect(active50.records).toHaveLength(50);
      } finally {
        host.close();
      }
    });
  });

  describe("runFaithfulPatternsBenchmark()", () => {
    it("verifies all 6 pure-TSX bundles, Topics snapshot invariance, LunchPoll 10k zero-WAL rollover, and FabriChat 10k O(K) scaling", async () => {
      // Runs the end-to-end pure-TSX benchmark suite over on-disk SQLite WAL.

      const synthetic = buildSyntheticTopicsBoardSnapshot(100);
      const report = await runFaithfulPatternsBenchmark({
        snapshot: synthetic,
        sampleIterations: 3,
        archivedSeedCount: 500,
      });

      expect(report.compiler.modules).toHaveLength(6);
      for (const mod of report.compiler.modules) {
        expect(mod.allFunctionsVerified).toBe(true);
        expect(mod.legacyNodeCount).toBe(0);
        expect(mod.loweredFunctions).toBeGreaterThan(0);
      }

      expect(report.topics.dataset.source).toBe("provided");
      expect(report.topics.dataset.topicCount).toBe(100);
      expect(report.topics.activeBoardOpenK50.windowSize).toBe(50);
      expect(report.topics.activeBoardOpenK50.firstColdRowsVisited)
        .toBeGreaterThan(0);
      expect(report.topics.activeBoardOpenK50.readAfterWriteRowsVisited)
        .toBeGreaterThan(0);
      expect(report.topics.activeBoardOpenK50.secondViewerFirstReadMs)
        .toBeGreaterThan(0);
      expect(report.topics.activeBoardOpenK50.repeatedCachedRowsVisited)
        .toBeLessThan(report.topics.activeBoardOpenK50.firstColdRowsVisited);
      expect(report.topics.heaviestTopicOpen.topicId).toBe("top/45");
      expect(report.topics.heaviestTopicOpen.commentCount).toBe(59);
      expect(report.topics.heaviestTopicOpen.linkCount).toBe(11);
      expect(report.topics.heaviestTopicOpen.detailOpenUs.sampleCount).toBe(3);
      expect(report.topics.hubBacklinks.charlieTeamEngFailStatus).toBe(
        "refused",
      );
      expect(report.topics.hubBacklinks.charlieSkipAuditEmitted).toBe(true);
      expect(report.topics.liveMutations.firstAllocatedDisplayId).toBe(
        "top/101",
      );
      expect(report.topics.liveMutations.firstAllocatedEntityId).toMatch(
        /^of:fid1:/,
      );
      expect(report.topics.historyInvariance.topActiveIdUnchanged).toBe(true);
      expect(report.topics.historyInvariance.firstColdBoardAfterRowsVisited)
        .toBeGreaterThan(0);
      expect(report.topics.historyInvariance.detailOpenAfterUs.sampleCount)
        .toBe(3);

      expect(report.lunchPoll.burst10x10.waveCount).toBe(100);
      expect(report.lunchPoll.burst10x10.convergedWinnerId).toBe("opt-1");
      expect(report.lunchPoll.burst10x10.allThreeViewersConverged).toBe(true);
      expect(report.lunchPoll.timezoneRolloverInvariance.votesAtLargeScale)
        .toBe(10_000);
      expect(report.lunchPoll.timezoneRolloverInvariance.walWritesAt100).toBe(
        0,
      );
      expect(report.lunchPoll.timezoneRolloverInvariance.walWritesAt10k).toBe(
        0,
      );
      expect(report.lunchPoll.cfcIntegrity.unprofiledJoinRejected).toBe(true);
      expect(report.lunchPoll.cfcIntegrity.nonHostAdminRejected).toBe(true);
      expect(report.lunchPoll.cfcIntegrity.voteForgeryRejected).toBe(true);

      expect(report.fabriChatAndProfile.profileHome.foreignSpoofRejected).toBe(
        true,
      );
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
        report.fabriChatAndProfile.fabriChat.unreviewedGestureRejected,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.nonOwnerAddMemberRejected,
      ).toBe(true);
      expect(report.fabriChatAndProfile.fabriChat.invalidEmojiRejected).toBe(
        true,
      );
      expect(
        report.fabriChatAndProfile.fabriChat.directCrossObliterateRejected,
      ).toBe(true);
      expect(
        report.fabriChatAndProfile.fabriChat.extractedTopicMentionVerified,
      ).toBe(true);
      expect(report.fabriChatAndProfile.fabriChat.visibleCountAt100).toBe(50);
      expect(report.fabriChatAndProfile.fabriChat.visibleCountAt10k).toBe(50);
      expect(
        report.fabriChatAndProfile.fabriChat.firstReadAt100RowsVisited,
      ).toBeGreaterThan(0);
      expect(
        report.fabriChatAndProfile.fabriChat.readAfterSendAt100RowsVisited,
      ).toBeGreaterThan(0);
      expect(
        report.fabriChatAndProfile.fabriChat.firstReadAt10kRowsVisited,
      ).toBeGreaterThan(0);
      expect(
        report.fabriChatAndProfile.fabriChat.readAfterSendAt10kRowsVisited,
      ).toBeGreaterThan(0);
      expect(
        report.fabriChatAndProfile.fabriChat.secondViewerFirstReadAt10kMs,
      ).toBeGreaterThan(0);
      expect(
        report.fabriChatAndProfile.fabriChat.cachedReadAt10kRowsVisited,
      ).toBeLessThan(
        report.fabriChatAndProfile.fabriChat.firstReadAt10kRowsVisited,
      );

      expect(report.memoryAndDisk.wasmBinaryBytes).toBeLessThan(131_072);
      expect(report.memoryAndDisk.wasmColdToWarmGrowthBytes)
        .toBeLessThanOrEqual(
          1_048_576,
        );
      expect(report.memoryAndDisk.wasmSteadyStateGrowthBytes).toBe(0);
      expect(report.memoryAndDisk.wasmLinearMemoryGrowthBytes).toBe(
        report.memoryAndDisk.wasmColdToWarmGrowthBytes +
          report.memoryAndDisk.wasmSteadyStateGrowthBytes,
      );
      expect(report.memoryAndDisk.totalSqliteDiskBytes).toBeGreaterThan(0);
    });
  });
});
