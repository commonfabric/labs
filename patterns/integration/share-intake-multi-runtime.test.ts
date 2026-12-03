/**
 * The multi-runtime harness driving the host's share intake: the owner's host
 * follows the private inbox of a Home stand-in, and a second identity creates
 * a space of its own, declaring its kind, grants the owner, and offers it
 * through the inbox the owner's profile points at. The intake vets each offer
 * as the owner and registers it in the stand-in's shared-space catalog,
 * through Home's own catalog handlers, while the owner's worker runs. It
 * refuses an offer of a space declaring another kind or none, or whose root is
 * not where the space's genesis reserves it, and a forged row a third identity
 * appends directly. It registers an offer of a room the real FabriChat manager
 * created, whose space declares its kind and is rooted at the room, and of a
 * direct room that manager offers through the owner's inbox itself, which the
 * intake has the owner's manager accept, and which a start of the owner's with
 * its sender then finds, and of a group that manager offers to the owner named
 * by their profile. It registers a `loom` offer of a space created the way a
 * loom daemon's sidecar creates a Loom's, declaring `loom` or no kind, with no
 * acceptance, and refuses one of a space declaring another kind or whose root
 * is no Loom.
 *
 * No toolshed or browser required (Deno workers + in-process storage server).
 */

import { expect } from "@std/expect";
import { join } from "@std/path";
import {
  MultiRuntimeHarness,
  type MultiRuntimeSession,
  type PieceAddress,
} from "./multi-runtime-harness.ts";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

const PROGRAM_PATH = join(
  import.meta.dirname!,
  "fixtures",
  "share-intake",
  "main.tsx",
);
const ROOT_PATH = join(import.meta.dirname!, "..");

// The reviewed action a FabriChat start is admitted from, as
// `../system/fabrichat/schemas.tsx` names it.
const START_ACTION = { surface: "ChatStartSurface", action: "ChatStart" };

/** A catalog entry, as the owner reads it. */
type Entry = {
  space: string;
  host: string;
  kind: string;
  state: string;
  revision: string;
  title?: string;
  from?: string;
  since?: number;
};

/** The owner's catalog, as the owner reads it. */
type Catalog = {
  entries: Record<string, Entry>;
  offers: Record<string, { space: string; kind: string; host: string }>;
};

describe("share intake across runtimes", () => {
  let harness: MultiRuntimeHarness;
  let owner: MultiRuntimeSession;
  let sender: MultiRuntimeSession;
  let stranger: MultiRuntimeSession;
  let inbox: PieceAddress;
  let first: string;

  /** The owner's catalog, or `undefined` while it cannot be read. */
  const catalog = async (): Promise<Catalog | undefined> =>
    (await owner.read(["sharedSpaceCatalog"])) as Catalog | undefined;

  /** The two joins can arrive in either order. Both profiles must be present once. */
  const expectRoomMembers = async (
    room: PieceAddress,
    field: "participants" | "roster",
    invited: PieceAddress,
  ) => {
    await harness.settleUntil(async () =>
      (await sender.read([field, "length"], { piece: room })) === 2
    );
    const entries = await Promise.all([0, 1].map(async (index) => {
      const { id, space } = await sender.link([field, index], { piece: room });
      const name = await sender.read([field, index, "name"], { piece: room });
      return { id, space, name };
    }));
    const creator = await sender.link(["senderProfile"]);
    expect(await sender.read([field, "length"], { piece: room })).toBe(2);
    expect(entries).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ id: invited.id, space: invited.space }),
        { id: creator.id, space: creator.space, name: "Sender" },
      ]),
    );
  };

  /** The receipt key of an offer from `from`, keyed `id`. */
  const receiptKey = (from: MultiRuntimeSession, id: string): string =>
    JSON.stringify([from.identity.did(), id]);

  /** The space the sender created and offered under `id`, once it has. */
  const offeredSpace = async (id: string): Promise<string | undefined> =>
    ((await sender.read(["offered"])) as { id: string; space: string }[] ?? [])
      .find((each) => each.id === id)?.space;

  /** What the owner's host last decided about rows from `from`, keyed `id`. */
  const decisions = async (
    from: MultiRuntimeSession,
    id: string,
  ): Promise<string[]> =>
    ((await owner.client().call("shareIntakeDecisions", {
      from: from.identity.did(),
      id,
    })) as { decisions: string[] }).decisions;

  /** Whether the owner's inbox holds an offer from `from`, keyed `id`. */
  const delivered = async (
    from: MultiRuntimeSession,
    id: string,
  ): Promise<boolean> =>
    ((await owner.read(["offers"], { piece: inbox })) as {
      id: string;
      from: string;
    }[] ?? []).some((each) =>
      each.id === id && each.from === from.identity.did()
    );

  /** How many offers the owner's host has refused. */
  const refusalsLogged = async (): Promise<number> => {
    const counts = (await owner.loggerCounts())["piece.share-intake"];
    return typeof counts === "object" ? counts["offer-refused"]?.total ?? 0 : 0;
  };

  /**
   * Has the sender create a space and offer it under `id`, and waits for the
   * owner's catalog to hold the offer's receipt. Returns the space.
   */
  const createAndOffer = async (id: string): Promise<string> => {
    await sender.send("createAndOffer", {
      id,
      title: `Room ${id}`,
      recipient: owner.identity.did(),
    });
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, id)] !== undefined
    );
    const space = await offeredSpace(id);
    if (space === undefined) throw new Error(`No space offered as ${id}`);
    return space;
  };

  /**
   * Has the sender create a space as `request` says and offer it under `id`,
   * and returns what the owner's host decided about the offer once an offer
   * after it is registered, and how many refusals it logged meanwhile.
   */
  const createAndRefuse = async (
    id: string,
    request: { root?: boolean; spaceKind?: string | null; kind?: string },
  ): Promise<{ decisions: string[]; logged: number; received: boolean }> => {
    const before = await refusalsLogged();
    await sender.send("createAndOffer", {
      id,
      title: `Room ${id}`,
      recipient: owner.identity.did(),
      ...request,
    });
    await harness.settleUntil(async () => await delivered(sender, id));

    // The intake decides an inbox's offers in order, so this offer was
    // decided by the time an offer after it is registered.
    await createAndOffer(`after ${id}`);

    return {
      decisions: await decisions(sender, id),
      logged: await refusalsLogged() - before,
      received: (await catalog())?.offers[receiptKey(sender, id)] !==
        undefined,
    };
  };

  beforeAll(async () => {
    harness = await MultiRuntimeHarness.create({
      programPath: PROGRAM_PATH,
      rootPath: ROOT_PATH,
      sessions: [
        "share-intake-owner",
        "share-intake-sender",
        "share-intake-stranger",
      ],
      aclMode: "enforce",
    });
    [owner, sender, stranger] = harness.sessions;

    await owner.send("createProfile");
    await harness.settle();
    await owner.client().call("ensurePrivateInbox", { path: [] });
    await harness.settleUntil(async () =>
      (await owner.read(["profiles", 0, "inbox", "piece"])) !== undefined
    );
    inbox = await owner.link(["privateInbox", "piece"]);
    expect(await owner.client().call("startShareIntake", { path: [] }))
      .toEqual({ started: true });

    first = await createAndOffer("first");
  });

  afterAll(async () => {
    await harness?.dispose();
  });

  it("registers a space a second identity owns and offers, with the offer's sender, kind, host and title", async () => {
    const entry = (await catalog())?.entries[first];

    expect(entry?.state).toBe("saved");
    expect(entry?.kind).toBe("fabrichat-room");
    expect(entry?.from).toBe(sender.identity.did());
    expect(entry?.title).toBe("Room first");
    expect(entry?.host).toBe(new URL(entry?.host ?? "").origin);
    expect(typeof entry?.since).toBe("number");
    expect((await catalog())?.offers[receiptKey(sender, "first")]).toEqual({
      from: sender.identity.did(),
      id: "first",
      space: first,
      host: entry?.host,
      kind: "fabrichat-room",
    });
  });

  it("registers an offer of a room the FabriChat manager created", async () => {
    await sender.send("createChatGroup", {
      requestId: "chat",
      title: "Real room",
      members: [owner.identity.did()],
    }, START_ACTION);
    await harness.settle();
    expect(await sender.read(["chatRequests", "chat", "status"])).toBe("done");
    const room = await sender.link(["chatRequests", "chat", "entry", "room"]);
    // The manager joins the sender to the room it creates, from an event that
    // follows the creation, and the room holds no one else yet.
    await harness.settleUntil(async () => {
      const joined = await sender.read(["participants", "length"], {
        piece: room,
      });
      return typeof joined === "number" && joined > 0;
    });
    expect(await sender.read(["participants", "length"], { piece: room }))
      .toBe(1);
    expect(await sender.read(["participants", 0, "name"], { piece: room }))
      .toBe("Sender");
    await sender.send("offerAgain", {
      id: "real room",
      space: room.space,
      title: "Real room",
    });
    await harness.settleUntil(async () => await delivered(sender, "real room"));

    // The intake decides an inbox's offers in order, so this offer was
    // decided by the time an offer after it is registered.
    await createAndOffer("after the real room");

    expect((await catalog())?.offers[receiptKey(sender, "real room")]?.space)
      .toBe(room.space);
    expect((await catalog())?.entries[room.space]?.state).toBe("saved");
  });

  it("registers a direct room the FabriChat manager offers, which the owner's manager accepts, the owner joined to it once, and which the owner's start with its sender finds", async () => {
    const profile = await owner.link(["profiles", 0]);
    await sender.send("openChatDirect", {
      requestId: "direct",
      counterpart: owner.identity.did(),
      // The owner's profile, as the link a participant's chip carries.
      profile: {
        "/": {
          "link@1": {
            id: profile.id,
            path: profile.path,
            space: profile.space,
          },
        },
      },
    }, START_ACTION);
    await harness.settle();
    expect(await sender.read(["chatRequests", "direct", "status"])).toBe(
      "done",
    );
    const room = await sender.link(["chatRequests", "direct", "entry", "room"]);

    // The owner was offered the room, so the manager queued no notice for
    // them.
    const notices = (await sender.read(["chatNotices"])) as { id: string }[];
    expect(notices.map(({ id }) => id)).not.toContain(
      JSON.stringify([owner.identity.did(), "direct"]),
    );

    // The intake registers the room in the owner's catalog, and has the
    // owner's manager accept it, which records it in `direct` under its
    // creator.
    await harness.settleUntil(async () =>
      (await catalog())?.entries[room.space]?.state === "saved"
    );
    await harness.settleUntil(async () =>
      (await owner.read([
        "chatManager",
        "direct",
        sender.identity.did(),
        "kind",
      ])) === "direct"
    );
    expect(
      (await owner.link([
        "chatManager",
        "direct",
        sender.identity.did(),
        "room",
      ])).space,
    ).toBe(room.space);

    // The sender's manager joined the owner to the room beside its creator
    // when it offered it, and the acceptance joined the owner's profile
    // again, which the roster holds once. The join is an event the serving
    // runtime sends into the room's space, which `settle()` does not wait
    // for, so this waits on the roster itself.
    await expectRoomMembers(room, "participants", profile);

    // The owner's start with the room's creator finds it in `direct` rather
    // than creating another.
    const listed = Object.keys((await catalog())?.entries ?? {}).length;
    await owner.send("openOwnerChat", {
      requestId: "owner direct",
      counterpart: sender.identity.did(),
    }, START_ACTION);
    await harness.settle();
    expect(await owner.read(["ownerChatRequests", "owner direct", "status"]))
      .toBe("done");
    expect(
      (await owner.link(["ownerChatRequests", "owner direct", "entry", "room"]))
        .space,
    ).toBe(room.space);
    expect(Object.keys((await catalog())?.entries ?? {}).length).toBe(listed);
  });

  it("registers a group the FabriChat manager offers to a member named by profile, and joins them to its roster", async () => {
    const profile = await owner.link(["profiles", 0]);
    await sender.send("createChatGroup", {
      requestId: "profiled group",
      title: "Profiled group",
      members: [],
      // The owner's profile, as the link the manager's people hold.
      profiles: [{
        "/": {
          "link@1": {
            id: profile.id,
            path: profile.path,
            space: profile.space,
          },
        },
      }],
    }, START_ACTION);
    await harness.settle();
    expect(await sender.read(["chatRequests", "profiled group", "status"]))
      .toBe("done");
    const room = await sender.link([
      "chatRequests",
      "profiled group",
      "entry",
      "room",
    ]);

    // The owner, named by the principal their profile attests, was offered
    // the group, so the manager queued no notice for them.
    const notices = (await sender.read(["chatNotices"])) as { id: string }[];
    expect(notices.map(({ id }) => id)).not.toContain(
      JSON.stringify([owner.identity.did(), "profiled group"]),
    );

    // The intake registers the group in the owner's catalog, under its title.
    await harness.settleUntil(async () =>
      (await catalog())?.entries[room.space]?.state === "saved"
    );
    expect((await catalog())?.entries[room.space]?.title).toBe(
      "Profiled group",
    );

    // The group's roster holds its creator and the owner, read through the
    // field a manager's link declares.
    await expectRoomMembers(room, "roster", profile);
  });

  it("registers an offer arriving while the owner's worker runs, without a restart", async () => {
    const later = await createAndOffer("later");

    expect((await catalog())?.entries[later]?.from).toBe(
      sender.identity.did(),
    );
    expect(later).not.toBe(first);
  });

  it("refuses a forged row naming a sender with no entry in the space's access list, and logs it", async () => {
    const before = await refusalsLogged();
    const host = (await catalog())?.entries[first]?.host;
    // Read first, so the append below extends the offers as stored.
    await stranger.read(["offers"], { piece: inbox });
    const forged = await stranger.push(["offers"], {
      kind: "fabrichat-room",
      id: "forged",
      space: first,
      host,
      ownerOrigin: host,
      title: "Forged",
      from: stranger.identity.did(),
      sharedAt: Date.now(),
      receivedAt: Date.now(),
    }, { piece: inbox });
    expect(forged.ok).toBe(true);

    // The intake decides an inbox's offers in order, so the forged row was
    // decided by the time an offer after it is registered.
    await createAndOffer("after the forged row");

    expect((await catalog())?.offers[receiptKey(stranger, "forged")])
      .toBeUndefined();
    expect(await decisions(stranger, "forged")).toEqual(["sender-not-member"]);
    expect(await refusalsLogged()).toBe(before + 1);
  });

  it("refuses an offer of a room that is not its space's root, and logs it", async () => {
    expect(await createAndRefuse("unrooted", { root: false })).toEqual({
      decisions: ["space-root-missing"],
      logged: 1,
      received: false,
    });
  });

  it("refuses an offer of a room whose space declares another kind, and logs it", async () => {
    expect(await createAndRefuse("album", { spaceKind: "photo-album" }))
      .toEqual({
        decisions: ["space-kind-mismatch"],
        logged: 1,
        received: false,
      });
  });

  it("refuses an offer of a room whose space declares no kind, and logs it", async () => {
    expect(await createAndRefuse("unkinded", { spaceKind: null })).toEqual({
      decisions: ["space-kind-undeclared"],
      logged: 1,
      received: false,
    });
  });

  it("refuses an offer of a space whose root a member has linked away from the reserved address, and logs it", async () => {
    const space = await createAndOffer("to repoint");
    await sender.client().call("repointSpaceRoot", { space });
    const before = await refusalsLogged();
    await sender.send("offerAgain", {
      id: "repointed",
      space,
      title: "Repointed",
    });
    await harness.settleUntil(async () => await delivered(sender, "repointed"));

    // The intake decides an inbox's offers in order, so the repointed offer
    // was decided by the time an offer after it is registered.
    await createAndOffer("after the repointed root");

    expect((await catalog())?.offers[receiptKey(sender, "repointed")])
      .toBeUndefined();
    expect(await decisions(sender, "repointed")).toEqual([
      "space-root-misplaced",
    ]);
    expect(await refusalsLogged()).toBe(before + 1);
  });

  /**
   * Has the sender create a space the way a loom daemon's sidecar creates a
   * social Loom's, declaring `spaceKind` (`loom` when absent, none for
   * `null`), and offer it under `id` as a `loom`, and waits for the offer to
   * reach the owner's inbox. Returns the space and the address of its root.
   */
  const createLoomAndOffer = async (
    id: string,
    spaceKind?: string | null,
  ): Promise<{ space: string; root: PieceAddress }> => {
    const created = (await sender.client().call("createLoomSpace", {
      recipient: owner.identity.did(),
      spaceKind,
      title: `Loom ${id}`,
    })) as { space: string; root: PieceAddress };
    await sender.send("offerAgain", {
      id,
      space: created.space,
      title: `Loom ${id}`,
      kind: "loom",
    });
    await harness.settleUntil(async () => await delivered(sender, id));
    return created;
  };

  it("registers a `loom` offer of a space a loom daemon's sidecar creates, with `kind` `loom`, its sender, `since` and the receipt, and has no manager accept it", async () => {
    const { space, root } = await createLoomAndOffer("loom");
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, "loom")] !== undefined
    );

    const entry = (await catalog())?.entries[space];
    expect(entry?.state).toBe("saved");
    expect(entry?.kind).toBe("loom");
    expect(entry?.from).toBe(sender.identity.did());
    expect(entry?.title).toBe("Loom loom");
    expect(typeof entry?.since).toBe("number");
    expect((await catalog())?.offers[receiptKey(sender, "loom")]).toEqual({
      from: sender.identity.did(),
      id: "loom",
      space,
      host: entry?.host,
      kind: "loom",
    });
    // No manager accepted the Loom, which would have joined the owner's
    // profile to its participants.
    await harness.settle();
    expect(await sender.read(["participants", "length"], { piece: root }))
      .toBe(0);
  });

  it("registers a `loom` offer of a Loom space that declares no kind", async () => {
    const { space } = await createLoomAndOffer("legacy loom", null);
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, "legacy loom")] !==
        undefined
    );

    expect((await catalog())?.entries[space]).toMatchObject({
      kind: "loom",
      state: "saved",
      from: sender.identity.did(),
    });
  });

  it("refuses a `loom` offer of a space declaring `fabrichat-room`, and logs it", async () => {
    expect(await createAndRefuse("room as loom", { kind: "loom" })).toEqual({
      decisions: ["space-kind-mismatch"],
      logged: 1,
      received: false,
    });
  });

  it("refuses a `loom` offer of a Loom space whose root a member re-pointed to a document that is no Loom, and logs it", async () => {
    const { space } = await createLoomAndOffer("loom to repoint");
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, "loom to repoint")] !==
        undefined
    );
    await sender.client().call("repointSpaceRoot", { space });
    const before = await refusalsLogged();
    await sender.send("offerAgain", {
      id: "repointed loom",
      space,
      title: "Repointed loom",
      kind: "loom",
    });
    await harness.settleUntil(async () =>
      await delivered(sender, "repointed loom")
    );

    // The intake decides an inbox's offers in order, so the repointed offer
    // was decided by the time an offer after it is registered.
    await createAndOffer("after the repointed loom");

    expect((await catalog())?.offers[receiptKey(sender, "repointed loom")])
      .toBeUndefined();
    expect(await decisions(sender, "repointed loom")).toEqual([
      "space-root-mismatch",
    ]);
    expect(await refusalsLogged()).toBe(before + 1);
  });

  it("adds a receipt and nothing else when a Loom is offered again, and keeps an archived Loom entry archived", async () => {
    const { space } = await createLoomAndOffer("loom to resend");
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, "loom to resend")] !==
        undefined
    );
    const registered = (await catalog())?.entries[space];

    await sender.send("offerAgain", {
      id: "loom resent",
      space,
      title: "Loom resent",
      kind: "loom",
    });
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, "loom resent")] !==
        undefined
    );
    expect((await catalog())?.entries[space]).toEqual(registered);

    await owner.send("changeSharedSpaceMembership", {
      space,
      id: "archive loom",
      expectedRevision: registered?.revision,
      state: "archived",
    });
    await harness.settleUntil(async () =>
      (await catalog())?.entries[space]?.state === "archived"
    );
    const archived = (await catalog())?.entries[space]?.revision;
    await sender.send("offerAgain", {
      id: "loom resent again",
      space,
      title: "Loom resent again",
      kind: "loom",
    });
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, "loom resent again")] !==
        undefined
    );

    const entry = (await catalog())?.entries[space];
    expect(entry?.state).toBe("archived");
    expect(entry?.revision).toBe(archived);
    expect(entry?.title).toBe("Loom loom to resend");
  });

  it("keeps an archived entry archived when the same space is offered again, recording the new offer's receipt", async () => {
    const space = await createAndOffer("to archive");
    const revision = (await catalog())?.entries[space]?.revision;
    await owner.send("changeSharedSpaceMembership", {
      space,
      id: "archive",
      expectedRevision: revision,
      state: "archived",
    });
    await harness.settleUntil(async () =>
      (await catalog())?.entries[space]?.state === "archived"
    );
    const archived = (await catalog())?.entries[space]?.revision;

    await sender.send("offerAgain", {
      id: "offered again",
      space,
      title: "Offered again",
    });
    await harness.settleUntil(async () =>
      (await catalog())?.offers[receiptKey(sender, "offered again")] !==
        undefined
    );

    const entry = (await catalog())?.entries[space];
    expect(entry?.state).toBe("archived");
    expect(entry?.revision).toBe(archived);
    expect(entry?.title).toBe("Room to archive");
  });
});
