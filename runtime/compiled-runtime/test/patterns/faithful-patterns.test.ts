import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import { afterEach, describe, it } from "@std/testing/bdd";

import {
  compilePatternSource,
  type PlanBundle,
  PUBLIC_CONF_ID,
  type SeedTupleEntry,
  SpaceHost,
} from "@commonfabric/compiled-runtime";
import {
  ALICE_DEMO_DID,
  BOB_DEMO_DID,
  CHARLIE_DEMO_DID,
  importTopicsSnapshotIntoSpace,
  parseTopicsBoardSnapshot,
  seedDefaultDemoSpaces,
} from "../../demo/seed.ts";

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

    it("handles empty and clearable avatars/pictures, guards inbox offer authorship, and paginates multi-batch inbox clearing", async () => {
      // Exercises avatar/picture clearing, inbox authorship checks, and >250-row
      // paginated clearing in replaceRefusedPrivateInbox.

      const host = await createPatternHost();
      hosts.push(host);

      // Whitespace-only avatar on createProfile normalizes cleanly to "".
      host.dispatchHandler("profiles", "createProfile", {
        callerDid: ALICE_DID,
        args: {
          name: "Alice Minimal",
          avatar: "   ",
        },
      });
      const initialFace = host.queryView("profiles", "currentViewerProfile", {
        viewerDid: ALICE_DID,
      });
      expect(initialFace.records).toHaveLength(1);
      expect(initialFace.records[0].avatar).toBe("");

      // Set non-empty avatar and binary picture, then clear both via editProfile.
      const pngBytes = new Uint8Array([137, 80, 78, 71]);
      host.dispatchHandler("profiles", "editProfile", {
        callerDid: ALICE_DID,
        args: {
          ownerDid: ALICE_DID,
          avatar: "🎨",
          picture: pngBytes,
        },
      });
      const withAvatar = host.queryView("profiles", "currentViewerProfile", {
        viewerDid: ALICE_DID,
      });
      expect(withAvatar.records[0].avatar).toBe("🎨");
      expect(withAvatar.records[0].picture).toEqual(pngBytes);

      host.dispatchHandler("profiles", "editProfile", {
        callerDid: ALICE_DID,
        args: {
          ownerDid: ALICE_DID,
          clearAvatar: true,
          clearPicture: true,
        },
      });
      const afterClear = host.queryView("profiles", "currentViewerProfile", {
        viewerDid: ALICE_DID,
      });
      expect(afterClear.records[0].avatar).toBe("");
      expect(afterClear.records[0].picture).toBeNull();

      // Alice sends an offer to Bob; Bob cannot overwrite that offerId via
      // sendInboxOffer because Alice authored it.
      host.dispatchHandler("profiles", "sendInboxOffer", {
        callerDid: ALICE_DID,
        args: {
          offerId: "offer-guarded-1",
          toPrincipalDid: BOB_DID,
          kind: "topic",
          title: "Original Offer",
          resourceId: "top/1",
        },
      });
      expect(() =>
        host.dispatchHandler("profiles", "sendInboxOffer", {
          callerDid: BOB_DID,
          args: {
            offerId: "offer-guarded-1",
            toPrincipalDid: BOB_DID,
            kind: "topic",
            title: "Overwritten By Recipient",
            resourceId: "top/2",
          },
        })
      ).toThrow("CFC_AUTHORSHIP_VIOLATION");

      // Dismiss transitions status cleanly via shared updateInboxOfferStatus.
      host.dispatchHandler("profiles", "dismissInboxOffer", {
        callerDid: BOB_DID,
        args: { offerId: "offer-guarded-1" },
      });
      const dismissedInbox = host.queryView("profiles", "inboxView", {
        viewerDid: BOB_DID,
      });
      expect(dismissedInbox.records[0].status).toBe("dismissed");

      // Deliver 300 additional inbox offers (>1 batch of 250) into Bob's
      // partition and verify replaceRefusedPrivateInbox clears all 301 in one turn.
      for (let i = 0; i < 300; i++) {
        const oid = `bulk-offer-${String(i).padStart(4, "0")}`;
        host.dispatchHandler("profiles", "sendInboxOffer", {
          callerDid: ALICE_DID,
          args: {
            offerId: oid,
            toPrincipalDid: BOB_DID,
            kind: "room-invite",
            title: `Offer ${i}`,
            resourceId: `room-${i}`,
          },
        });
      }

      const removedAll = host.dispatchHandler(
        "profiles",
        "replaceRefusedPrivateInbox",
        { callerDid: BOB_DID },
      );
      expect(removedAll.returnValue).toBe(301n);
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

      // Interactive voting cards use optionsListView, preserving stable insertion order.
      const stableListDay1 = host.queryView("lunch-poll", "optionsListView", {
        viewerDid: ALICE_DID,
        nowMs: day1NoonUtc,
        timeZone: "UTC",
      });
      expect(stableListDay1.status).toBe("ok");
      expect(stableListDay1.records.map((r) => r.id)).toEqual([
        "ramen",
        "tacos",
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

      // Renaming Alice in #profile updates her live name in LunchPoll participantsView
      // and on option attribution without relying on static display-name strings.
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

      // Omitting optionId mints an opaque of:fid1:... entity ID inside .wasm,
      // refuses duplicate IDs, and keeps lunchStatsView separated by optionId
      // even when two options share the same display title.
      expect(() =>
        host.dispatchHandler("lunch-poll", "addOption", {
          callerDid: ALICE_DID,
          nowMs: day2NoonUtc,
          args: { optionId: "ramen", title: "Collision Attempt" },
        })
      ).toThrow("DUPLICATE_OPTION_ID");

      const mintedOptRes = host.dispatchHandler("lunch-poll", "addOption", {
        callerDid: ALICE_DID,
        nowMs: day2NoonUtc,
        args: { title: "Ramen" },
      });
      const mintedOptId = String(mintedOptRes.returnValue);
      expect(mintedOptId).toMatch(/^of:fid1:/);

      const listDay2 = host.queryView("lunch-poll", "optionsListView", {
        viewerDid: ALICE_DID,
        nowMs: day2NoonUtc,
        timeZone: "UTC",
      });
      expect(listDay2.records[0].addedByName).toBe("Alice Renamed");

      host.dispatchHandler("lunch-poll", "logVisit", {
        callerDid: ALICE_DID,
        nowMs: day2NoonUtc + 1_000,
        timeZone: "UTC",
        args: { optionId: mintedOptId },
      });
      const statsAfterSecondRamen = host.queryView(
        "lunch-poll",
        "lunchStatsView",
        { viewerDid: ALICE_DID },
      );
      expect(statsAfterSecondRamen.records).toHaveLength(2);
    });

    it("prevents colon collisions with length-prefixed vote keys, clamps order >= 1000 tie-breakers, and paginates >2,000 votes", async () => {
      // Verifies canonical length-prefixed vote keys, rankScore clamping, and
      // multi-pass batch pagination across logVisit, removeOption, and resetVotes.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      const noonMs = Date.UTC(2026, 11, 9, 12, 0, 0);
      const colonDidA = "did:user:a";
      const colonDidB = "did:user";
      for (const did of [colonDidA, colonDidB]) {
        host.dispatchHandler("profiles", "createProfile", {
          callerDid: did,
          args: { name: did, avatar: "🧪" },
        });
      }

      host.dispatchHandler("lunch-poll", "joinPoll", {
        callerDid: ALICE_DID,
        nowMs: noonMs,
      });
      host.dispatchHandler("lunch-poll", "claimHost", {
        callerDid: ALICE_DID,
        nowMs: noonMs,
      });

      host.dispatchHandler("lunch-poll", "addOption", {
        callerDid: ALICE_DID,
        nowMs: noonMs,
        args: { optionId: "b:opt", title: "Option B" },
      });
      host.dispatchHandler("lunch-poll", "addOption", {
        callerDid: ALICE_DID,
        nowMs: noonMs,
        args: { optionId: "a:b:opt", title: "Option AB" },
      });

      // Naive `callerDid + ":" + optionId` would collide on "did:user:a:b:opt",
      // whereas length-prefixed keys keep both votes distinct.
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: colonDidA,
        nowMs: noonMs,
        args: { optionId: "b:opt", voteType: "green" },
      });
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: colonDidB,
        nowMs: noonMs,
        args: { optionId: "a:b:opt", voteType: "yellow" },
      });

      const lunchRuntime = host.getSpace("lunch-poll");
      const optionsSchema = lunchRuntime.bundle.relations.find(
        (r) => r.name === "options",
      )!;
      const votesSchema = lunchRuntime.bundle.relations.find(
        (r) => r.name === "votes",
      )!;
      expect(lunchRuntime.tupleStore.scanRelation(votesSchema.relationId))
        .toHaveLength(2);

      // Seed high-order options (`order >= 1000`) and verify orderTie clamps at 0
      // without going negative or outweighing a yellow vote.
      lunchRuntime.seedTuples([
        {
          relation: optionsSchema.relationId,
          primaryKey: "opt-high-yellow",
          actorDid: ALICE_DID,
          confId: PUBLIC_CONF_ID,
          values: {
            id: "opt-high-yellow",
            title: "High Order Yellow",
            order: 1_500n,
            addedByDid: ALICE_DID,
            addedByName: "Alice Chen",
          },
        },
        {
          relation: optionsSchema.relationId,
          primaryKey: "opt-low-unvoted",
          actorDid: ALICE_DID,
          confId: PUBLIC_CONF_ID,
          values: {
            id: "opt-low-unvoted",
            title: "Low Order Unvoted",
            order: 1n,
            addedByDid: ALICE_DID,
            addedByName: "Alice Chen",
          },
        },
      ]);

      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: ALICE_DID,
        nowMs: noonMs,
        args: { optionId: "opt-high-yellow", voteType: "yellow" },
      });

      const ranked = host.queryView("lunch-poll", "rankedOptionsView", {
        viewerDid: ALICE_DID,
        nowMs: noonMs,
        timeZone: "UTC",
      });
      const highYellowRow = ranked.records.find(
        (r) => r.id === "opt-high-yellow",
      )!;
      const lowUnvotedRow = ranked.records.find(
        (r) => r.id === "opt-low-unvoted",
      )!;
      expect(Number(highYellowRow.rankScore)).toBeGreaterThan(
        Number(lowUnvotedRow.rankScore),
      );

      // Seed >2,000 votes with tail votes on "opt-high-yellow" after index 2,100
      // in UTF-8 key order so pass 5 (`2000..2500`) is exercised.
      const bulkVotes: SeedTupleEntry[] = [];
      for (let i = 0; i < 2_200; i++) {
        const padded = String(i).padStart(4, "0");
        const vDid = `did:key:zVoter_${padded}`;
        const targetOpt = i >= 2_195 ? "opt-high-yellow" : "b:opt";
        const vk = `${vDid.length}:${vDid}:${targetOpt}`;
        bulkVotes.push({
          relation: votesSchema.relationId,
          primaryKey: vk,
          actorDid: ALICE_DID,
          confId: PUBLIC_CONF_ID,
          values: {
            voteKey: vk,
            profileDid: vDid,
            optionId: targetOpt,
            voteType: "green",
            castAt: BigInt(noonMs),
          },
        });
      }
      lunchRuntime.seedTuples(bulkVotes);
      expect(
        lunchRuntime.tupleStore.scanRelation(votesSchema.relationId).length,
      ).toBe(2_203);

      const historyId = String(
        host.dispatchHandler("lunch-poll", "logVisit", {
          callerDid: ALICE_DID,
          nowMs: noonMs + 1_000,
          timeZone: "UTC",
          args: { optionId: "opt-high-yellow" },
        }).returnValue,
      );
      const historyVotesSchema = lunchRuntime.bundle.relations.find(
        (r) => r.name === "historyVotes",
      )!;
      const archivedForVisit = lunchRuntime.tupleStore
        .scanRelation(historyVotesSchema.relationId)
        .filter((t) => t.primaryKey.startsWith(`${historyId}:`));
      // 1 Alice yellow vote + 5 tail green votes (`2195..2199`) = 6 votes.
      expect(archivedForVisit).toHaveLength(6);

      // removeOption deletes all 6 votes on "opt-high-yellow" including tail keys.
      host.dispatchHandler("lunch-poll", "removeOption", {
        callerDid: ALICE_DID,
        nowMs: noonMs + 2_000,
        args: { optionId: "opt-high-yellow" },
      });
      expect(
        lunchRuntime.tupleStore.scanRelation(votesSchema.relationId).length,
      ).toBe(2_197);

      // resetVotes clears all remaining >2,000 votes across 500-key passes.
      const clearedCount = host.dispatchHandler("lunch-poll", "resetVotes", {
        callerDid: ALICE_DID,
        nowMs: noonMs + 3_000,
      });
      expect(clearedCount.returnValue).toBe(2_197n);
      expect(lunchRuntime.tupleStore.scanRelation(votesSchema.relationId))
        .toHaveLength(0);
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

    it("retracts stale backlinks when editing a topic body and ignores mid-word stop/N tokens", async () => {
      // Verifies setBody retracts prior prose mentions and boundary-guards @top/N.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      const top1EntityId = String(
        host.dispatchHandler("topics", "submitTopic", {
          callerDid: ALICE_DID,
          nowMs: 1_765_270_000_000,
          args: {
            title: "Target Topic",
            body: "Base specification.",
            isTeamOnly: false,
          },
        }).returnValue,
      );

      host.dispatchHandler("topics", "submitTopic", {
        callerDid: BOB_DID,
        nowMs: 1_765_270_005_000,
        args: {
          title: "Referencing Topic",
          body: "Links to @top/1 while mentioning stop/1 and subtop/1.",
          isTeamOnly: false,
        },
      });

      const beforeEdit = host.queryView("topics", "topicInboundRefsView", {
        viewerDid: ALICE_DID,
        params: { topicId: "top/1" },
      });
      expect(beforeEdit.records).toHaveLength(1);
      expect(beforeEdit.records[0].sourceTopicId).toBe("top/2");

      // Editing top/2 to remove @top/1 (leaving only stop/1 and subtop/1)
      // retracts the stale backlink from both topicInboundRefsView and topicBacklinks.
      host.dispatchHandler("topics", "setBody", {
        callerDid: BOB_DID,
        nowMs: 1_765_270_010_000,
        args: {
          topicId: "top/2",
          body: "No valid mention left: stop/1, subtop/1, https://x.dev/top/1.",
        },
      });

      const afterEdit = host.queryView("topics", "topicInboundRefsView", {
        viewerDid: ALICE_DID,
        params: { topicId: "top/1" },
      });
      expect(afterEdit.records).toEqual([]);

      const aspectAfterEdit = host.queryView("topics", "topicBacklinks", {
        viewerDid: ALICE_DID,
        lookupKey: top1EntityId,
      });
      expect(aspectAfterEdit.status).toBe("ok");
      const attachedAspects = aspectAfterEdit.rows[0]?.aspectMatches ?? [];
      expect(attachedAspects).toEqual([]);
    });

    it("isolates topic-detail comment crossrefs per commenter, filters activeTopicComments by topicId, and leaves public Counters untouched on team-eng comments", async () => {
      // Mounts patterns/topic-detail.tsx directly and verifies comment crossref
      // scoping, topicId filtering, and confidential TeamCounters isolation.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      const detailBundle = await loadCompiledBundle(
        "patterns/topic-detail.tsx",
      );
      await host.mountSpace({
        spaceId: "topic-detail",
        spaceDid: "did:key:space:test-topic-detail",
        bundle: detailBundle,
        wishMap: { "#profile": "profiles" },
      });

      const detailRuntime = host.getSpace("topic-detail");
      const snapshot = parseTopicsBoardSnapshot({
        spaceDid: detailRuntime.spaceDid,
        boardPieceId: "of:fid1:detail-seed",
        capturedAt: "2026-12-09T10:00:00Z",
        topicCount: 3,
        maxNumericId: 3,
        topics: [
          {
            id: "top/1",
            numericId: 1,
            title: "Public Target",
            body: "Target topic.",
            createdBy: {
              kind: "person",
              name: "Alice Chen",
              principalDid: ALICE_DID,
            },
            createdAt: "2026-12-09T09:00:00Z",
            lastActivityAt: "2026-12-09T09:00:00Z",
            links: [],
            comments: [],
            mentions: [],
          },
          {
            id: "top/2",
            numericId: 2,
            title: "Public Discussion",
            body: "Discussion topic.",
            createdBy: {
              kind: "person",
              name: "Bob Rivera",
              principalDid: BOB_DID,
            },
            createdAt: "2026-12-09T09:05:00Z",
            lastActivityAt: "2026-12-09T09:05:00Z",
            links: [],
            comments: [],
            mentions: [],
          },
          {
            id: "top/3",
            numericId: 3,
            title: "Team Confidential Topic",
            body: "Internal notes.",
            confidentiality: "team-eng",
            createdBy: {
              kind: "person",
              name: "Alice Chen",
              principalDid: ALICE_DID,
            },
            createdAt: "2026-12-09T09:10:00Z",
            lastActivityAt: "2026-12-09T09:10:00Z",
            links: [],
            comments: [],
            mentions: [],
          },
        ],
      });
      importTopicsSnapshotIntoSpace(host, detailRuntime, snapshot);

      // Alice and Bob both comment on top/2 mentioning @top/1 (plus stop/1, which is ignored).
      host.dispatchHandler("topic-detail", "detailAddComment", {
        callerDid: ALICE_DID,
        nowMs: 1_765_270_100_000,
        args: {
          topicId: "top/2",
          body: "Alice referencing @top/1 (and stop/1).",
        },
      });
      host.dispatchHandler("topic-detail", "detailAddComment", {
        callerDid: BOB_DID,
        nowMs: 1_765_270_101_000,
        args: {
          topicId: "top/2",
          body: "Bob also referencing @top/1.",
        },
      });

      const backlinksOn1 = host.queryView(
        "topic-detail",
        "topicInboundRefsView",
        {
          viewerDid: ALICE_DID,
          params: { topicId: "top/1" },
        },
      );
      expect(backlinksOn1.records).toHaveLength(2);

      // activeTopicComments filters strictly by topicId.
      const commentsOn2 = host.queryView(
        "topic-detail",
        "activeTopicComments",
        {
          viewerDid: ALICE_DID,
          params: { topicId: "top/2" },
        },
      );
      expect(commentsOn2.records).toHaveLength(2);
      const commentsOn1 = host.queryView(
        "topic-detail",
        "activeTopicComments",
        {
          viewerDid: ALICE_DID,
          params: { topicId: "top/1" },
        },
      );
      expect(commentsOn1.records).toEqual([]);

      // Commenting on team-eng confidential top/3 does not mutate public Counters.
      const countersSchema = detailRuntime.bundle.relations.find(
        (r) => r.name === "counters",
      )!;
      const beforeCounterTuple = detailRuntime.tupleStore.getTuple(
        countersSchema.relationId,
        "comment_seq",
      );
      host.dispatchHandler("topic-detail", "detailAddComment", {
        callerDid: ALICE_DID,
        nowMs: 1_765_270_200_000,
        args: {
          topicId: "top/3",
          body: "Confidential engineering comment on top/3.",
        },
      });
      const afterCounterTuple = detailRuntime.tupleStore.getTuple(
        countersSchema.relationId,
        "comment_seq",
      );
      expect(afterCounterTuple?.updatedSeq).toBe(
        beforeCounterTuple?.updatedSeq,
      );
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

    it("restricts fabrichat-manager room directories, guards setCatalogState access, orders newest rooms first, and isolates UserCatalog from shared RoomMembers", async () => {
      // Mounts patterns/fabrichat-manager.tsx and verifies room directory privacy,
      // setCatalogState access control, newest-first ordering, and UserCatalog isolation.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      const managerBundle = await loadCompiledBundle(
        "patterns/fabrichat-manager.tsx",
      );
      await host.mountSpace({
        spaceId: "fabrichat-manager",
        spaceDid: "did:key:space:test-chat-manager",
        bundle: managerBundle,
        wishMap: { "#profile": "profiles" },
      });

      // Alice creates an older joinable room, a newer joinable room, a private
      // non-joinable room, and a 1:1 DM with Bob.
      host.dispatchHandler("fabrichat-manager", "createRoom", {
        callerDid: ALICE_DID,
        nowMs: 1_765_270_000_000,
        args: {
          roomId: "room-older",
          title: "Older Public Room",
          joinable: true,
          requiresTeamOnly: false,
          ownersMayObliterate: true,
        },
      });
      host.dispatchHandler("fabrichat-manager", "createRoom", {
        callerDid: ALICE_DID,
        nowMs: 1_765_270_050_000,
        args: {
          roomId: "room-newer",
          title: "Newer Public Room",
          joinable: true,
          requiresTeamOnly: false,
          ownersMayObliterate: true,
        },
      });
      host.dispatchHandler("fabrichat-manager", "createRoom", {
        callerDid: ALICE_DID,
        nowMs: 1_765_270_100_000,
        args: {
          roomId: "room-private",
          title: "Private Invite-Only Room",
          joinable: false,
          requiresTeamOnly: false,
          ownersMayObliterate: true,
        },
      });
      const dmRoomId = String(
        host.dispatchHandler("fabrichat-manager", "openDirectRoom", {
          callerDid: ALICE_DID,
          nowMs: 1_765_270_150_000,
          args: { counterpartDid: BOB_DID },
        }).returnValue,
      );

      // Charlie sees only the two joinable rooms in both visibleRoomsView and
      // activeRoomsWindow, ordered newest-first, with no roomCap projected.
      const charlieVisible = host.queryView(
        "fabrichat-manager",
        "visibleRoomsView",
        { viewerDid: CHARLIE_DID },
      );
      expect(charlieVisible.records.map((r) => r.roomId)).toEqual([
        "room-newer",
        "room-older",
      ]);

      const charlieWindow = host.queryView(
        "fabrichat-manager",
        "activeRoomsWindow",
        { viewerDid: CHARLIE_DID },
      );
      expect(charlieWindow.records.map((r) => r.roomId)).toEqual([
        "room-newer",
        "room-older",
      ]);
      expect(Object.hasOwn(charlieWindow.records[0], "roomCap")).toBe(false);

      // Charlie cannot copy a private room or foreign DM capability into UserCatalog.
      expect(() =>
        host.dispatchHandler("fabrichat-manager", "setCatalogState", {
          callerDid: CHARLIE_DID,
          args: { roomId: "room-private", state: "archived" },
        })
      ).toThrow("ROOM_ACCESS_DENIED");
      expect(() =>
        host.dispatchHandler("fabrichat-manager", "setCatalogState", {
          callerDid: CHARLIE_DID,
          args: { roomId: dmRoomId, state: "archived" },
        })
      ).toThrow("ROOM_ACCESS_DENIED");

      // Bob joins "room-newer"; Alice archiving "room-newer" updates only Alice's
      // UserCatalog without mutating shared RoomMembers or hiding it from Bob.
      host.dispatchHandler("fabrichat-manager", "joinJoinableRoom", {
        callerDid: BOB_DID,
        args: { roomId: "room-newer" },
      });
      const managerRuntime = host.getSpace("fabrichat-manager");
      const membersSchema = managerRuntime.bundle.relations.find(
        (r) => r.name === "roomMembers",
      )!;
      const aliceMemberBefore = managerRuntime.tupleStore.getTuple(
        membersSchema.relationId,
        `room-newer:${ALICE_DID}`,
      );

      host.dispatchHandler("fabrichat-manager", "setCatalogState", {
        callerDid: ALICE_DID,
        args: { roomId: "room-newer", state: "archived" },
      });

      const aliceMemberAfter = managerRuntime.tupleStore.getTuple(
        membersSchema.relationId,
        `room-newer:${ALICE_DID}`,
      );
      expect(aliceMemberAfter?.updatedSeq).toBe(
        aliceMemberBefore?.updatedSeq,
      );

      const aliceArchived = host.queryView(
        "fabrichat-manager",
        "visibleRoomsView",
        {
          viewerDid: ALICE_DID,
          params: { catalogFilter: "archived" },
        },
      );
      expect(aliceArchived.records.map((r) => r.roomId)).toEqual([
        "room-newer",
      ]);
      const bobSaved = host.queryView(
        "fabrichat-manager",
        "visibleRoomsView",
        { viewerDid: BOB_DID },
      );
      expect(bobSaved.records.map((r) => r.roomId)).toContain("room-newer");
    });
  });

  describe("Demo Seed & Snapshot Import (demo/seed.ts)", () => {
    it("seeds link_seq and comment_seq during snapshot import and propagates seed handler errors loudly", async () => {
      // Verifies sequence counter seeding for imported links/comments and loud
      // error propagation in seedDefaultDemoSpaces.

      const host = await SpaceHost.create();
      hosts.push(host);
      host.setPrincipalClearance(ALICE_DEMO_DID, ["team-eng", "owner-private"]);
      host.setPrincipalClearance(BOB_DEMO_DID, ["team-eng", "owner-private"]);
      host.setPrincipalClearance(CHARLIE_DEMO_DID, ["owner-private"]);

      const [profilesBundle, topicsBundle] = await Promise.all([
        loadCompiledBundle("patterns/profile-home.tsx"),
        loadCompiledBundle("patterns/topics.tsx"),
      ]);
      await host.mountSpace({
        spaceId: "profiles",
        bundle: profilesBundle,
      });
      await host.mountSpace({
        spaceId: "topics",
        bundle: topicsBundle,
        wishMap: { "#profile": "profiles" },
      });

      host.dispatchHandler("profiles", "createProfile", {
        callerDid: ALICE_DEMO_DID,
        args: { name: "Alice Chen", avatar: "🧭" },
      });

      const snapshot = parseTopicsBoardSnapshot({
        spaceDid: "did:key:space:seed-counters-test",
        boardPieceId: "of:fid1:seed-counters",
        capturedAt: "2026-12-09T10:00:00Z",
        topicCount: 1,
        maxNumericId: 5,
        topics: [
          {
            id: "top/5",
            numericId: 5,
            title: "Imported Topic With Links and Comments",
            body: "Initial body.",
            createdBy: {
              kind: "person",
              name: "Alice Chen",
              principalDid: ALICE_DEMO_DID,
            },
            createdAt: "2026-12-09T09:00:00Z",
            lastActivityAt: "2026-12-09T09:30:00Z",
            links: [
              {
                id: "imp-link-1",
                kind: "doc",
                url: "https://commonfabric.org/doc-1",
                label: "Doc 1",
                addedBy: { kind: "person", name: "Alice Chen" },
                addedAt: "2026-12-09T09:10:00Z",
              },
              {
                id: "imp-link-2",
                kind: "doc",
                url: "https://commonfabric.org/doc-2",
                label: "Doc 2",
                addedBy: { kind: "person", name: "Alice Chen" },
                addedAt: "2026-12-09T09:11:00Z",
              },
            ],
            comments: [
              {
                id: "imp-cmt-1",
                body: "First imported comment.",
                author: {
                  kind: "person",
                  name: "Alice Chen",
                  principalDid: ALICE_DEMO_DID,
                },
                createdAt: "2026-12-09T09:20:00Z",
              },
            ],
            mentions: [],
          },
        ],
      });

      const topicsRuntime = host.getSpace("topics");
      const summary = importTopicsSnapshotIntoSpace(
        host,
        topicsRuntime,
        snapshot,
      );
      expect(summary.importedLinks).toBe(2);
      expect(summary.importedComments).toBe(1);

      // Next addLink allocates sequence 3 (`-3` suffix) after 2 imported links.
      const addedLinkId = String(
        host.dispatchHandler("topics", "addLink", {
          callerDid: ALICE_DEMO_DID,
          args: {
            topicId: "top/5",
            url: "https://commonfabric.org/doc-3",
            label: "Doc 3",
          },
        }).returnValue,
      );
      expect(addedLinkId.endsWith("-3")).toBe(true);

      // Misconfigured host lacking team-eng clearance on BOB_DEMO_DID fails loudly
      // during seedDefaultDemoSpaces rather than silently swallowing the error.
      const unconfiguredHost = await SpaceHost.create();
      hosts.push(unconfiguredHost);
      await unconfiguredHost.mountSpace({
        spaceId: "profiles",
        bundle: profilesBundle,
      });
      await unconfiguredHost.mountSpace({
        spaceId: "topics",
        bundle: topicsBundle,
        wishMap: { "#profile": "profiles" },
      });
      await expect(seedDefaultDemoSpaces(unconfiguredHost)).rejects.toThrow(
        /CFC_(CLEARANCE_DENIED|CONFIDENTIAL_TURN_REFUSED)/,
      );
    });

    it("produces the same per-comment and body topicBacklinks rows on snapshot import as live submitTopic + addComment", async () => {
      // Compares topicBacklinks and topicInboundRefsView between a live .wasm
      // space and an imported snapshot space with two commenters mentioning @top/1.

      const host = await SpaceHost.create();
      hosts.push(host);
      host.setPrincipalClearance(ALICE_DEMO_DID, ["team-eng", "owner-private"]);
      host.setPrincipalClearance(BOB_DEMO_DID, ["team-eng", "owner-private"]);
      host.setPrincipalClearance(CHARLIE_DEMO_DID, ["owner-private"]);

      const [profilesBundle, topicsBundle] = await Promise.all([
        loadCompiledBundle("patterns/profile-home.tsx"),
        loadCompiledBundle("patterns/topics.tsx"),
      ]);
      await host.mountSpace({
        spaceId: "profiles",
        bundle: profilesBundle,
      });
      await host.mountSpace({
        spaceId: "topics-live",
        spaceDid: "did:key:space:parity-live",
        bundle: topicsBundle,
        wishMap: { "#profile": "profiles" },
      });
      await host.mountSpace({
        spaceId: "topics-imported",
        spaceDid: "did:key:space:parity-imported",
        bundle: topicsBundle,
        wishMap: { "#profile": "profiles" },
      });

      for (
        const [did, name, avatar] of [
          [ALICE_DEMO_DID, "Alice Chen", "🧭"],
          [BOB_DEMO_DID, "Bob Rivera", "🛠️"],
          [CHARLIE_DEMO_DID, "Charlie Kim", "🌿"],
        ] as const
      ) {
        host.dispatchHandler("profiles", "createProfile", {
          callerDid: did,
          args: { name, avatar },
        });
      }

      // 1. Populate `topics-live` via .wasm submitTopic + addComment handlers.
      const liveTop1Id = String(
        host.dispatchHandler("topics-live", "submitTopic", {
          callerDid: ALICE_DEMO_DID,
          args: {
            title: "Hub Topic",
            body: "Target root topic.",
            isTeamOnly: false,
          },
        }).returnValue,
      );
      host.dispatchHandler("topics-live", "submitTopic", {
        callerDid: CHARLIE_DEMO_DID,
        args: {
          title: "Discussion Topic",
          body: "Charlie topic body referencing @top/1.",
          isTeamOnly: false,
        },
      });
      host.dispatchHandler("topics-live", "addComment", {
        callerDid: ALICE_DEMO_DID,
        args: {
          topicId: "top/2",
          commentId: "cmt-alice",
          body: "Alice comment referencing @top/1.",
        },
      });
      host.dispatchHandler("topics-live", "addComment", {
        callerDid: BOB_DEMO_DID,
        args: {
          topicId: "top/2",
          commentId: "cmt-bob",
          body: "Bob comment referencing @top/1.",
        },
      });

      // 2. Import the equivalent snapshot into `topics-imported`.
      const snapshot = parseTopicsBoardSnapshot({
        spaceDid: "did:key:space:parity-imported",
        boardPieceId: "of:fid1:parity-board",
        capturedAt: "2026-12-09T12:00:00Z",
        topicCount: 2,
        maxNumericId: 2,
        topics: [
          {
            id: "top/1",
            numericId: 1,
            title: "Hub Topic",
            body: "Target root topic.",
            createdBy: {
              kind: "person",
              name: "Alice Chen",
              principalDid: ALICE_DEMO_DID,
            },
            createdAt: "2026-12-09T10:00:00Z",
            lastActivityAt: "2026-12-09T10:00:00Z",
            links: [],
            comments: [],
            mentions: [],
          },
          {
            id: "top/2",
            numericId: 2,
            title: "Discussion Topic",
            body: "Charlie topic body referencing @top/1.",
            createdBy: {
              kind: "person",
              name: "Charlie Kim",
              principalDid: CHARLIE_DEMO_DID,
            },
            createdAt: "2026-12-09T10:05:00Z",
            lastActivityAt: "2026-12-09T10:15:00Z",
            links: [],
            comments: [
              {
                id: "cmt-alice",
                body: "Alice comment referencing @top/1.",
                author: {
                  kind: "person",
                  name: "Alice Chen",
                  principalDid: ALICE_DEMO_DID,
                },
                createdAt: "2026-12-09T10:10:00Z",
              },
              {
                id: "cmt-bob",
                body: "Bob comment referencing @top/1.",
                author: {
                  kind: "person",
                  name: "Bob Rivera",
                  principalDid: BOB_DEMO_DID,
                },
                createdAt: "2026-12-09T10:12:00Z",
              },
            ],
            mentions: [],
          },
        ],
      });
      importTopicsSnapshotIntoSpace(
        host,
        host.getSpace("topics-imported"),
        snapshot,
      );

      const importedTop1Id = String(
        host.queryView("topics-imported", "selectedTopicView", {
          viewerDid: ALICE_DEMO_DID,
          params: { topicId: "top/1" },
        }).records[0].entityId,
      );

      const projectBacklinkSummary = (
        spaceId: string,
        targetEntityId: string,
      ): {
        readonly aspectPairs: Array<{
          readonly issuerDid: string;
          readonly value: string;
        }>;
        readonly inboundCards: Array<{
          readonly issuerDid: string;
          readonly excerpt: string;
          readonly stmtKind: string;
          readonly sourceTopicId: string;
        }>;
      } => {
        const aspectRes = host.queryView(spaceId, "topicBacklinks", {
          viewerDid: ALICE_DEMO_DID,
          lookupKey: targetEntityId,
        });
        expect(aspectRes.status).toBe("ok");
        const matches = aspectRes.rows[0]?.aspectMatches ?? [];
        const aspectPairs = matches
          .map((m) => ({
            issuerDid: m.issuerDid,
            value: String(m.value),
          }))
          .sort((a, b) =>
            `${a.issuerDid}:${a.value}`.localeCompare(
              `${b.issuerDid}:${b.value}`,
            )
          );

        const inboundRes = host.queryView(spaceId, "topicInboundRefsView", {
          viewerDid: ALICE_DEMO_DID,
          params: { topicId: "top/1" },
        });
        expect(inboundRes.status).toBe("ok");
        const inboundCards = inboundRes.records
          .map((c) => ({
            issuerDid: String(c.issuerDid),
            excerpt: String(c.excerpt),
            stmtKind: String(c.stmtKind),
            sourceTopicId: String(c.sourceTopicId),
          }))
          .sort((a, b) =>
            `${a.issuerDid}:${a.excerpt}`.localeCompare(
              `${b.issuerDid}:${b.excerpt}`,
            )
          );

        return { aspectPairs, inboundCards };
      };

      const liveSummary = projectBacklinkSummary("topics-live", liveTop1Id);
      const importedSummary = projectBacklinkSummary(
        "topics-imported",
        importedTop1Id,
      );
      expect(liveSummary.aspectPairs).toHaveLength(3);
      expect(liveSummary.inboundCards).toHaveLength(3);
      expect(importedSummary).toEqual(liveSummary);
    });

    it("isolates confidential team-eng room and topic mutations from public sequence counters and owner-only labels", async () => {
      // Exercises sendMessage, editMessage, toggleReaction, joinJoinableRoom,
      // setCatalogState, and retitleRoom on a requiresTeamOnly room plus
      // addLink, addComment, setBody prose-mention retraction, and private-note
      // mentionTopic/unmentionTopic on an isTeamOnly topic.

      const host = await createPatternHost();
      hosts.push(host);
      seedCoreProfiles(host);

      // Confidential room lifecycle without leaking to public ChatCounters.
      host.dispatchHandler("fabrichat", "createRoom", {
        callerDid: ALICE_DID,
        args: {
          roomId: "room-team-cfc",
          title: "Team Security Room",
          joinable: true,
          requiresTeamOnly: true,
          ownersMayObliterate: true,
        },
      });
      host.dispatchHandler("fabrichat", "joinJoinableRoom", {
        callerDid: BOB_DID,
        args: { roomId: "room-team-cfc" },
      });

      const chatRuntime = host.getSpace("fabrichat");
      const chatCountersId = chatRuntime.bundle.relations.find(
        (r) => r.name === "chatCounters",
      )!.relationId;
      expect(
        chatRuntime.tupleStore.getTuple(chatCountersId, "msg_seq"),
      ).toBeUndefined();

      const teamMsgId = String(
        host.dispatchHandler("fabrichat", "sendMessage", {
          callerDid: ALICE_DID,
          args: {
            roomId: "room-team-cfc",
            body: "Initial confidential security update",
          },
        }).returnValue,
      );
      host.dispatchHandler("fabrichat", "editMessage", {
        callerDid: ALICE_DID,
        args: {
          roomId: "room-team-cfc",
          messageId: teamMsgId,
          newBody: "Updated confidential security update",
        },
      });
      host.dispatchHandler("fabrichat", "toggleReaction", {
        callerDid: BOB_DID,
        args: {
          roomId: "room-team-cfc",
          messageId: teamMsgId,
          emoji: "🔒",
        },
      });
      host.dispatchHandler("fabrichat", "setCatalogState", {
        callerDid: BOB_DID,
        args: {
          roomId: "room-team-cfc",
          state: "archived",
        },
      });
      host.dispatchHandler("fabrichat", "retitleRoom", {
        callerDid: ALICE_DID,
        args: {
          roomId: "room-team-cfc",
          title: "Team Security Room (Retitled)",
        },
      });

      // Public msg_seq and rx_seq counters remain untouched by team-eng activity.
      expect(
        chatRuntime.tupleStore.getTuple(chatCountersId, "msg_seq"),
      ).toBeUndefined();
      expect(
        chatRuntime.tupleStore.getTuple(chatCountersId, "rx_seq"),
      ).toBeUndefined();

      // Confidential topic lifecycle without leaking to public link/comment counters.
      const pubTopicId = String(
        host.dispatchHandler("topics", "submitTopic", {
          callerDid: ALICE_DID,
          args: {
            title: "Public Anchor Topic",
            body: "Public target for team backlink checks.",
            isTeamOnly: false,
          },
        }).returnValue,
      );
      const teamTopicId = String(
        host.dispatchHandler("topics", "submitTopic", {
          callerDid: ALICE_DID,
          args: {
            title: "Confidential Security Topic",
            body: "Initial body referencing @top/1.",
            isTeamOnly: true,
          },
        }).returnValue,
      );

      const topicsRuntime = host.getSpace("topics");
      const pubCountersId = topicsRuntime.bundle.relations.find(
        (r) => r.name === "counters",
      )!.relationId;
      expect(
        topicsRuntime.tupleStore.getTuple(pubCountersId, "link_seq"),
      ).toBeUndefined();
      expect(
        topicsRuntime.tupleStore.getTuple(pubCountersId, "comment_seq"),
      ).toBeUndefined();

      host.dispatchHandler("topics", "addLink", {
        callerDid: ALICE_DID,
        args: {
          topicId: teamTopicId,
          url: "https://commonfabric.org/internal-audit",
          label: "Internal Audit",
        },
      });
      host.dispatchHandler("topics", "addComment", {
        callerDid: BOB_DID,
        args: {
          topicId: teamTopicId,
          body: "Team comment referencing @top/1.",
        },
      });
      host.dispatchHandler("topics", "setBody", {
        callerDid: ALICE_DID,
        args: {
          topicId: teamTopicId,
          body:
            "Revised confidential body after retracting prior prose mention.",
        },
      });
      host.dispatchHandler("topics", "mentionTopic", {
        callerDid: ALICE_DID,
        args: {
          sourceTopicId: teamTopicId,
          targetTopicId: pubTopicId,
          stmtKind: "private-note",
          note: "Personal reminder on team topic",
        },
      });
      const retracted = host.dispatchHandler("topics", "unmentionTopic", {
        callerDid: ALICE_DID,
        args: {
          sourceTopicId: teamTopicId,
          targetTopicId: pubTopicId,
        },
      });
      expect(retracted.returnValue).toBe(true);

      expect(
        topicsRuntime.tupleStore.getTuple(pubCountersId, "link_seq"),
      ).toBeUndefined();
      expect(
        topicsRuntime.tupleStore.getTuple(pubCountersId, "comment_seq"),
      ).toBeUndefined();
    });
  });
});
