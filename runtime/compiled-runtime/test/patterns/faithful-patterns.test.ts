import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import { afterEach, describe, it } from "@std/testing/bdd";

import {
  compilePatternSource,
  type PlanBundle,
  SpaceHost,
} from "@commonfabric/compiled-runtime";

const PACKAGE_ROOT = fromFileUrl(new URL("../..", import.meta.url));

const ALICE_DID = "did:key:z6MkAlicePurePatternTest";
const BOB_DID = "did:key:z6MkBobPurePatternTest";
const CHARLIE_DID = "did:key:z6MkCharliePurePatternTest";
const VISITOR_DID = "did:key:z6MkVisitorPurePatternTest";
const ALICE_CLONE_DID = "did:key:z6MkAliceCloneAbc123";

const bundleCache = new Map<string, PlanBundle>();

async function loadCompiledBundle(relFile: string): Promise<PlanBundle> {
  const cached = bundleCache.get(relFile);
  if (cached !== undefined) {
    return cached;
  }
  const sourceText = await Deno.readTextFile(join(PACKAGE_ROOT, relFile));
  const bundle = compilePatternSource({
    file: relFile,
    sourceText,
  });
  bundleCache.set(relFile, bundle);
  return bundle;
}

async function createPatternHost(): Promise<SpaceHost> {
  const host = await SpaceHost.create();
  host.setPrincipalClearance(ALICE_DID, ["team-eng", "owner-private"]);
  host.setPrincipalClearance(BOB_DID, ["team-eng", "owner-private"]);
  host.setPrincipalClearance(CHARLIE_DID, ["owner-private"]);
  host.setPrincipalClearance(ALICE_CLONE_DID, ["owner-private"]);
  host.setPrincipalClearance(VISITOR_DID, []);

  const [profilesBundle, lunchBundle, topicsBundle, chatBundle] = await Promise
    .all([
      loadCompiledBundle("patterns/profile-home.tsx"),
      loadCompiledBundle("patterns/lunch-poll.tsx"),
      loadCompiledBundle("patterns/topics.tsx"),
      loadCompiledBundle("patterns/fabrichat-room.tsx"),
    ]);

  await host.mountSpace({
    spaceId: "profiles",
    spaceDid: "did:key:space:test-profiles",
    bundle: profilesBundle,
  });
  await host.mountSpace({
    spaceId: "lunch-poll",
    spaceDid: "did:key:space:test-lunch",
    bundle: lunchBundle,
    wishMap: { "#profile": "profiles" },
  });
  await host.mountSpace({
    spaceId: "topics",
    spaceDid: "did:key:space:test-topics",
    bundle: topicsBundle,
    wishMap: { "#profile": "profiles" },
  });
  await host.mountSpace({
    spaceId: "fabrichat",
    spaceDid: "did:key:space:test-chat",
    bundle: chatBundle,
    wishMap: { "#profile": "profiles" },
  });

  return host;
}

function seedCoreProfiles(host: SpaceHost): void {
  host.dispatchHandler("profiles", "createProfile", {
    callerDid: ALICE_DID,
    args: {
      name: "Alice Chen",
      avatar: "🧭",
      bio: "Systems lead",
    },
  });
  host.dispatchHandler("profiles", "createProfile", {
    callerDid: BOB_DID,
    args: {
      name: "Bob Rivera",
      avatar: "🛠️",
      bio: "Compiler engineer",
    },
  });
  host.dispatchHandler("profiles", "createProfile", {
    callerDid: CHARLIE_DID,
    args: {
      name: "Charlie Kim",
      avatar: "🌿",
      bio: "External partner",
    },
  });
}

describe("faithful-patterns", () => {
  const hosts: SpaceHost[] = [];

  afterEach(() => {
    while (hosts.length > 0) {
      hosts.pop()?.close();
    }
  });

  describe("ProfileHome (patterns/profile-home.tsx)", () => {
    it("enforces owner-keyed profile edits, Loom verified-identity integrity floors, and isolated .uhot ShareInbox partitions", async () => {
      // Exercises ProfileHome purely via SpaceHost + .wasm handlers and views.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      // Owner can edit their own profile and add external http(s) links.
      host.dispatchHandler("profiles", "editProfile", {
        callerDid: ALICE_DID,
        args: {
          ownerDid: ALICE_DID,
          name: "Alice C. Chen",
          bio: "Runtime & CFC lead",
        },
      });
      host.dispatchHandler("profiles", "addExternalLink", {
        callerDid: ALICE_DID,
        args: {
          ownerDid: ALICE_DID,
          label: "Homepage",
          url: "https://commonfabric.org/alice",
        },
      });

      // Foreign principal cannot overwrite Alice's profile or links.
      expect(() =>
        host.dispatchHandler("profiles", "editProfile", {
          callerDid: BOB_DID,
          args: {
            ownerDid: ALICE_DID,
            name: "Spoofed Alice",
          },
        })
      ).toThrow();

      // Self-asserted verified identity fails without Loom integrity floor;
      // succeeds when caller holds loom-verified-external-identity.
      expect(() =>
        host.dispatchHandler("profiles", "addVerifiedIdentity", {
          callerDid: ALICE_DID,
          args: {
            ownerDid: ALICE_DID,
            claimType: "github",
            claimValue: "@alice-chen",
          },
        })
      ).toThrow("CFC_INTEGRITY_FLOOR_UNMET");

      host.dispatchHandler("profiles", "addVerifiedIdentity", {
        callerDid: ALICE_DID,
        callerIntegAtoms: ["loom-verified-external-identity"],
        args: {
          ownerDid: ALICE_DID,
          claimType: "github",
          claimValue: "@alice-chen",
        },
      });

      const verified = host.queryView("profiles", "viewerVerifiedIdentities", {
        viewerDid: ALICE_DID,
      });
      expect(verified.status).toBe("ok");
      expect(verified.records).toHaveLength(1);
      expect(verified.records[0].claimValue).toBe("@alice-chen");

      // ShareInbox routes offers into Bob's isolated .uhot partition.
      const ProfilesStore = host.getSpace("profiles").tupleStore;
      const headBefore = ProfilesStore.headSeq();
      host.dispatchHandler("profiles", "sendInboxOffer", {
        callerDid: ALICE_DID,
        args: {
          offerId: "offer-room-1",
          toPrincipalDid: BOB_DID,
          kind: "room-invite",
          title: "Join Architecture Room",
          resourceId: "room-arch",
        },
      });
      expect(ProfilesStore.headSeq()).toBe(headBefore);
      expect(ProfilesStore.userHeadSeq(BOB_DID)).toBe(1);

      expect(
        host.queryView("profiles", "inboxView", { viewerDid: ALICE_DID })
          .records,
      ).toEqual([]);

      const bobInbox = host.queryView("profiles", "inboxView", {
        viewerDid: BOB_DID,
      });
      expect(bobInbox.records).toHaveLength(1);
      expect(bobInbox.records[0].status).toBe("pending");

      // Unprofiled visitor sees empty inbox (.uhot isolated); uncleared export
      // boundary on Bob's partition refuses OwnerPrivate inbox rows.
      expect(
        host.queryView("profiles", "inboxView", {
          viewerDid: VISITOR_DID,
          rowMode: "fail",
        }).records,
      ).toEqual([]);
      host.setPrincipalClearance(BOB_DID, ["team-eng"]);
      expect(
        host.queryView("profiles", "inboxView", {
          viewerDid: BOB_DID,
          rowMode: "fail",
        }).status,
      ).toBe("refused");
      host.setPrincipalClearance(BOB_DID, ["team-eng", "owner-private"]);

      // Bob accepts, then clears his own private inbox via .wasm key iteration.
      host.dispatchHandler("profiles", "acceptInboxOffer", {
        callerDid: BOB_DID,
        args: { offerId: "offer-room-1" },
      });
      expect(
        host.queryView("profiles", "inboxView", { viewerDid: BOB_DID })
          .records[0].status,
      ).toBe("accepted");

      host.dispatchHandler("profiles", "replaceRefusedPrivateInbox", {
        callerDid: BOB_DID,
      });
      expect(
        host.queryView("profiles", "inboxView", { viewerDid: BOB_DID }).records,
      ).toEqual([]);
    });
  });

  describe("Cozy Lunch Poll (patterns/lunch-poll.tsx)", () => {
    it("computes fewest-reds then most-greens rankings, winner, civil-day rollover, lunch stats, and #profile wish joins without host JS helpers", async () => {
      // Every vote tally, tie-breaker, winner, and civil-day filter runs inside
      // DemandIvmEngine + .wasm kernels.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      const day1NoonUtc = Date.UTC(2026, 11, 9, 12, 0, 0);
      const day2NoonUtc = Date.UTC(2026, 11, 10, 12, 0, 0);

      // Unprofiled visitor is rejected by #profile wish representation check.
      expect(() =>
        host.dispatchHandler("lunch-poll", "joinPoll", {
          callerDid: VISITOR_DID,
          nowMs: day1NoonUtc,
        })
      ).toThrow("CFC_REPRESENTATION_REQUIRED");

      host.dispatchHandler("lunch-poll", "joinPoll", {
        callerDid: ALICE_DID,
        nowMs: day1NoonUtc,
      });
      host.dispatchHandler("lunch-poll", "claimHost", {
        callerDid: ALICE_DID,
        nowMs: day1NoonUtc,
      });
      host.dispatchHandler("lunch-poll", "joinPoll", {
        callerDid: BOB_DID,
        nowMs: day1NoonUtc,
      });
      host.dispatchHandler("lunch-poll", "joinPoll", {
        callerDid: CHARLIE_DID,
        nowMs: day1NoonUtc,
      });

      // Non-host cannot add options or log visits.
      expect(() =>
        host.dispatchHandler("lunch-poll", "addOption", {
          callerDid: BOB_DID,
          nowMs: day1NoonUtc,
          args: { title: "Unauthorized Place" },
        })
      ).toThrow();

      host.dispatchHandler("lunch-poll", "addOption", {
        callerDid: ALICE_DID,
        nowMs: day1NoonUtc,
        args: { optionId: "ramen", title: "Ramen" },
      });
      host.dispatchHandler("lunch-poll", "addOption", {
        callerDid: ALICE_DID,
        nowMs: day1NoonUtc,
        args: { optionId: "tacos", title: "Tacos" },
      });

      // Ramen gets 2 greens + 1 red veto; Tacos gets 1 green + 0 reds -> Tacos wins!
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: ALICE_DID,
        nowMs: day1NoonUtc,
        timeZone: "UTC",
        args: { optionId: "ramen", voteType: "green" },
      });
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: BOB_DID,
        nowMs: day1NoonUtc,
        timeZone: "UTC",
        args: { optionId: "ramen", voteType: "green" },
      });
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: CHARLIE_DID,
        nowMs: day1NoonUtc,
        timeZone: "UTC",
        args: { optionId: "ramen", voteType: "red" },
      });
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: CHARLIE_DID,
        nowMs: day1NoonUtc,
        timeZone: "UTC",
        args: { optionId: "tacos", voteType: "green" },
      });

      // Voter spoofing is rejected inside .wasm.
      expect(() =>
        host.dispatchHandler("lunch-poll", "castVote", {
          callerDid: BOB_DID,
          nowMs: day1NoonUtc,
          timeZone: "UTC",
          args: {
            optionId: "tacos",
            voteType: "red",
            claimedVoterDid: ALICE_DID,
          },
        })
      ).toThrow("CFC_VOTER_SPOOF_DENIED");

      const rankedDay1 = host.queryView("lunch-poll", "rankedOptionsView", {
        viewerDid: ALICE_DID,
        nowMs: day1NoonUtc,
        timeZone: "UTC",
      });
      expect(rankedDay1.status).toBe("ok");
      expect(rankedDay1.records.map((r) => r.id)).toEqual([
        "tacos",
        "ramen",
      ]);

      const winnerDay1 = host.queryView("lunch-poll", "pollWinnerView", {
        viewerDid: ALICE_DID,
        nowMs: day1NoonUtc,
        timeZone: "UTC",
      });
      expect(winnerDay1.records).toHaveLength(1);
      expect(winnerDay1.records[0].title).toBe("Tacos");

      // Same-day toggle clears Charlie's red veto on Ramen -> Ramen now wins!
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: CHARLIE_DID,
        nowMs: day1NoonUtc + 5_000,
        timeZone: "UTC",
        args: { optionId: "ramen", voteType: "red" },
      });

      const winnerAfterToggle = host.queryView("lunch-poll", "pollWinnerView", {
        viewerDid: ALICE_DID,
        nowMs: day1NoonUtc + 5_000,
        timeZone: "UTC",
      });
      expect(winnerAfterToggle.records[0].title).toBe("Ramen");

      // Log visit snapshots today's votes into lunchStatsView and recentHistoryView.
      host.dispatchHandler("lunch-poll", "logVisit", {
        callerDid: ALICE_DID,
        nowMs: day1NoonUtc + 10_000,
        timeZone: "UTC",
        args: { optionId: "ramen" },
      });
      const stats = host.queryView("lunch-poll", "lunchStatsView", {
        viewerDid: ALICE_DID,
      });
      expect(stats.records).toHaveLength(1);
      expect(stats.records[0].title).toBe("Ramen");

      // Next civil day rolls active vote counts to 0 with zero WAL writes.
      const headBeforeRollover = host.getSpace("lunch-poll").tupleStore
        .headSeq();
      const winnerDay2 = host.queryView("lunch-poll", "pollWinnerView", {
        viewerDid: ALICE_DID,
        nowMs: day2NoonUtc,
        timeZone: "UTC",
      });
      expect(winnerDay2.records).toEqual([]);
      expect(host.getSpace("lunch-poll").tupleStore.headSeq()).toBe(
        headBeforeRollover,
      );

      // Renaming Alice in #profile updates her live name in LunchPoll participantsView.
      host.dispatchHandler("profiles", "editProfile", {
        callerDid: ALICE_DID,
        args: { ownerDid: ALICE_DID, name: "Alice Renamed" },
      });
      const participants = host.queryView("lunch-poll", "participantsView", {
        viewerDid: ALICE_DID,
      });
      const alicePart = participants.records.find(
        (r) => r.profileDid === ALICE_DID,
      );
      expect(alicePart?.name).toBe("Alice Renamed");
      expect(alicePart?.initials).toBe("AR");
    });
  });

  describe("Topics Board (patterns/topics.tsx & topic-detail.tsx)", () => {
    it("allocates top/1..N shorthands over of:fid1:... entities, extracts @top/N prose mentions in .wasm, and enforces CFC §8.17 fail vs. cleared backlinks", async () => {
      // Verifies Topics mutations, comment authorship guards, and §8.17 audits.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      const top1Res = host.dispatchHandler("topics", "submitTopic", {
        callerDid: ALICE_DID,
        nowMs: 1_765_270_000_000,
        args: {
          title: "Relational PlanBundle Core",
          body: "Foundation topic for verified bytecode execution.",
          isTeamOnly: false,
        },
      });
      expect(String(top1Res.returnValue)).toMatch(/^of:fid1:/);

      const top2Res = host.dispatchHandler("topics", "submitTopic", {
        callerDid: CHARLIE_DID,
        nowMs: 1_765_270_010_000,
        args: {
          title: "Public UI Feedback",
          body: "Follows up on @top/1 from an external collaborator.",
          isTeamOnly: false,
        },
      });
      expect(String(top2Res.returnValue)).toMatch(/^of:fid1:/);

      // Charlie lacks team-eng clearance and cannot submit a team-only topic.
      expect(() =>
        host.dispatchHandler("topics", "submitTopic", {
          callerDid: CHARLIE_DID,
          nowMs: 1_765_270_015_000,
          args: {
            title: "Unauthorized Team Topic",
            body: "Should be refused.",
            isTeamOnly: true,
          },
        })
      ).toThrow();

      // Bob (team-eng) submits a confidential topic referencing @top/1.
      host.dispatchHandler("topics", "submitTopic", {
        callerDid: BOB_DID,
        nowMs: 1_765_270_020_000,
        args: {
          title: "Confidential Security Audit",
          body: "Internal threat model referencing @top/1.",
          isTeamOnly: true,
        },
      });

      // Comment ID overwrite and non-author edit are rejected inside .wasm.
      host.dispatchHandler("topics", "addComment", {
        callerDid: ALICE_DID,
        nowMs: 1_765_270_030_000,
        args: {
          topicId: "top/1",
          commentId: "cmt-fixed-1",
          body: "Initial progress note.",
        },
      });
      expect(() =>
        host.dispatchHandler("topics", "addComment", {
          callerDid: BOB_DID,
          nowMs: 1_765_270_031_000,
          args: {
            topicId: "top/1",
            commentId: "cmt-fixed-1",
            body: "Attempted ID overwrite.",
          },
        })
      ).toThrow();
      expect(() =>
        host.dispatchHandler("topics", "editComment", {
          callerDid: BOB_DID,
          nowMs: 1_765_270_032_000,
          args: {
            topicId: "top/1",
            commentId: "cmt-fixed-1",
            body: "Attempted hijack.",
          },
        })
      ).toThrow();

      // Alice sees both inbound backlinks on top/1 under strict fail mode.
      const aliceBacklinks = host.queryView("topics", "topicInboundRefsView", {
        viewerDid: ALICE_DID,
        rowMode: "fail",
        params: { topicId: "top/1" },
      });
      expect(aliceBacklinks.status).toBe("ok");
      expect(aliceBacklinks.records).toHaveLength(2);

      // Charlie is refused under strict fail mode, and sees only top/2 + a
      // SkipAuditRecord under cleared mode.
      const charlieFail = host.queryView("topics", "topicInboundRefsView", {
        viewerDid: CHARLIE_DID,
        rowMode: "fail",
        params: { topicId: "top/1" },
      });
      expect(charlieFail.status).toBe("refused");

      const charlieCleared = host.queryView("topics", "topicInboundRefsView", {
        viewerDid: CHARLIE_DID,
        rowMode: "cleared",
        params: { topicId: "top/1" },
      });
      expect(charlieCleared.status).toBe("ok");
      expect(charlieCleared.records).toHaveLength(1);
      expect(charlieCleared.records[0].sourceTopicId).toBe("top/2");
      expect(charlieCleared.skipAuditRecord?.skippedStrataCount)
        .toBeGreaterThanOrEqual(1);
    });
  });

  describe("FabriChat (patterns/fabrichat-room.tsx & fabrichat-manager.tsx)", () => {
    it("enforces room/DM access, single-emoji grapheme validation, reaction deduplication, thread excerpts, same-name DID marks, and obliterate policies", async () => {
      // Exercises FabriChat purely via SpaceHost + .wasm handlers and IVM views.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      // Register a second principal with the exact same display name "Alice Chen"
      // to verify same-name disambiguation (`…<last6>`).
      host.dispatchHandler("profiles", "createProfile", {
        callerDid: ALICE_CLONE_DID,
        args: {
          name: "Alice Chen",
          avatar: "🪪",
          bio: "Duplicate display name principal",
        },
      });

      const roomRes = host.dispatchHandler("fabrichat", "createRoom", {
        callerDid: ALICE_DID,
        args: {
          roomId: "room-main",
          title: "Main Engineering",
          joinable: true,
          requiresTeamOnly: false,
          ownersMayObliterate: true,
        },
      });
      const roomId = String(roomRes.returnValue);
      expect(roomId).toBe("room-main");

      // Duplicate roomId overwrite is rejected inside .wasm.
      expect(() =>
        host.dispatchHandler("fabrichat", "createRoom", {
          callerDid: BOB_DID,
          args: {
            roomId: "room-main",
            title: "Hijacked Main",
          },
        })
      ).toThrow();

      // Non-owner cannot call addMember or configureRoomAccess.
      host.dispatchHandler("fabrichat", "joinJoinableRoom", {
        callerDid: BOB_DID,
        args: { roomId },
      });
      expect(() =>
        host.dispatchHandler("fabrichat", "addMember", {
          callerDid: BOB_DID,
          args: { roomId, targetDid: CHARLIE_DID, accessLevel: "WRITE" },
        })
      ).toThrow();

      host.dispatchHandler("fabrichat", "addMember", {
        callerDid: ALICE_DID,
        args: { roomId, targetDid: ALICE_CLONE_DID, accessLevel: "WRITE" },
      });

      const participants = host.queryView(
        "fabrichat",
        "roomParticipantsView",
        {
          viewerDid: ALICE_DID,
          params: { roomId },
        },
      );
      expect(participants.status).toBe("ok");
      const sameNameRows = participants.records.filter(
        (r) => r.name === "Alice Chen",
      );
      expect(sameNameRows).toHaveLength(2);
      for (const row of sameNameRows) {
        expect(row.hasDuplicateName).toBe(true);
        expect(String(row.shortDidMark)).toMatch(/^…[A-Za-z0-9]{6}$/);
        expect(String(row.displayName)).toContain("Alice Chen …");
      }

      // Bypassing <TrustedSurface> on sendMessage is refused.
      expect(() =>
        host.dispatchHandler("fabrichat", "sendMessage", {
          callerDid: ALICE_DID,
          gestureOverride: { bypassTrustedSurface: true },
          args: {
            roomId,
            body: "Unattested message",
          },
        })
      ).toThrow();

      const msg1Res = host.dispatchHandler("fabrichat", "sendMessage", {
        callerDid: ALICE_DID,
        args: {
          roomId,
          body:
            "Checking compiled single-emoji validation, thread excerpts, and @top/42 prose mention extraction across spaces!",
        },
      });
      const msg1Id = String(msg1Res.returnValue);
      expect(msg1Id).toMatch(/^of:fid1:/);

      // Single-emoji validation accepts ZWJ family emoji and rejects multi-char text.
      host.dispatchHandler("fabrichat", "toggleReaction", {
        callerDid: BOB_DID,
        args: { roomId, messageId: msg1Id, emoji: "👨‍👩‍👧‍👦" },
      });
      expect(() =>
        host.dispatchHandler("fabrichat", "toggleReaction", {
          callerDid: BOB_DID,
          args: { roomId, messageId: msg1Id, emoji: "not-emoji" },
        })
      ).toThrow();

      // Thread reply populates replyCount and 50-codepoint fallback threadTitle.
      host.dispatchHandler("fabrichat", "sendMessage", {
        callerDid: BOB_DID,
        args: {
          roomId,
          body: "First reply inside flat thread!",
          threadRootId: msg1Id,
          alsoToMain: false,
        },
      });

      const mainFeed = host.queryView("fabrichat", "roomMainMessagesView", {
        viewerDid: ALICE_DID,
        params: { roomId },
      });
      expect(mainFeed.status).toBe("ok");
      expect(mainFeed.records).toHaveLength(1);
      const rootRow = mainFeed.records[0];
      expect(rootRow.replyCount).toBe(1n);
      expect(String(rootRow.reactionsSummary)).toContain("👨‍👩‍👧‍👦");
      expect(String(rootRow.topicMentions)).toContain("top/42");
      expect(String(rootRow.threadTitle).length).toBeGreaterThan(10);

      // Non-author Bob cannot edit or obliterate Alice's message; room owner Alice can obliterate Bob's message.
      expect(() =>
        host.dispatchHandler("fabrichat", "editMessage", {
          callerDid: BOB_DID,
          args: { roomId, messageId: msg1Id, newBody: "Tampered" },
        })
      ).toThrow();

      const bobMsgId = String(
        host.dispatchHandler("fabrichat", "sendMessage", {
          callerDid: BOB_DID,
          args: { roomId, body: "Temporary note from Bob" },
        }).returnValue,
      );
      expect(() =>
        host.dispatchHandler("fabrichat", "obliterateMessage", {
          callerDid: BOB_DID,
          args: { roomId, messageId: msg1Id },
        })
      ).toThrow();
      host.dispatchHandler("fabrichat", "obliterateMessage", {
        callerDid: ALICE_DID,
        args: { roomId, messageId: bobMsgId },
      });

      // Team-only joinable room refuses Charlie via .wasm callerHasClearance(TEAM_CONF).
      host.dispatchHandler("fabrichat", "createRoom", {
        callerDid: ALICE_DID,
        args: {
          roomId: "room-team-only",
          title: "Team Confidential",
          joinable: true,
          requiresTeamOnly: true,
        },
      });
      expect(() =>
        host.dispatchHandler("fabrichat", "joinJoinableRoom", {
          callerDid: CHARLIE_DID,
          args: { roomId: "room-team-only" },
        })
      ).toThrow();

      // In a 1:1 DM, peer cannot obliterate the other participant's message.
      const dmId = String(
        host.dispatchHandler("fabrichat", "openDirectRoom", {
          callerDid: ALICE_DID,
          args: { counterpartDid: BOB_DID },
        }).returnValue,
      );
      const dmMsgId = String(
        host.dispatchHandler("fabrichat", "sendMessage", {
          callerDid: BOB_DID,
          args: { roomId: dmId, body: "Private 1:1 DM note" },
        }).returnValue,
      );
      expect(() =>
        host.dispatchHandler("fabrichat", "obliterateMessage", {
          callerDid: ALICE_DID,
          args: { roomId: dmId, messageId: dmMsgId },
        })
      ).toThrow();
    });
  });
});
