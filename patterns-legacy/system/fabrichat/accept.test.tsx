/**
 * Accepting a FabriChat direct room someone else created. The room's `about`
 * links the record its creator's manager wrote, labeled `authored-by` the
 * creator, and the accepting manager takes the counterpart from that label: it
 * refuses an event naming someone else, and with no counterpart named, records
 * the creator. Accepting the room lists it and leaves its participants as
 * they are, whether or not the user's profile has resolved. A room a host
 * registered and accepted on the user's behalf, as its share intake does, is
 * found by a start with its creator, again once it is forgotten, and an
 * acceptance that keeps an archived entry archived leaves it so. A later room
 * accepted with the same creator leaves the one `direct` holds in place.
 * Joining a room the user's chats list changes nothing, and records nothing
 * unless it names a request; joining a direct room the user created, which
 * they can't accept, lists it again once they forget it, even when the join
 * asks to keep it archived. Each names the other, to start a chat, by a
 * profile written here, whose label names its writer, as a Fabric profile's
 * does. The profile Alice names for Bob, which her start lists among the room's
 * participants, is another than the one he accepts the room as, so that an
 * acceptance that listed him would show there.
 */
import {
  action,
  type AddIntegrity,
  assert,
  type Cell,
  equals,
  handler,
  multiUserTest,
  pattern,
  principalOf,
  spaceOf,
  type Stream,
  TESTS,
  Writable,
} from "commonfabric";
import {
  readSharedSpaceCatalog,
  registerSharedSpace,
  type SharedSpaceCatalogStorage,
} from "../shared-space/shared-space-catalog.ts";
import { FabriChatManagerCore, type ManagerStreamEvent } from "./manager.tsx";
import {
  introduce,
  type MaybeDID,
  profileGesture,
  type ProfileHolder,
  profileOf,
  testRoomProfile,
} from "./room-test-fixture.ts";
import {
  CHAT_ROOM_OFFER_KIND,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatProfile,
  type ChatRequestOutcome,
  type ChatRoomLink,
  type ProfileCell,
} from "./schemas.tsx";

type ManagerArg = Parameters<typeof FabriChatManagerCore>[0];

// A stand-in for a person's `#profile`, labeled, as a Fabric profile is,
// because a room's participants link only a document that carries a label.
type TestProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

/** The gesture a start takes, as a client's start control makes it. */
const startGesture = { surface: CHAT_START_SURFACE, action: CHAT_START_ACTION };

const CAROL = "did:key:z6MkiT3dKXX5dqUcbnpf1Ejp8hFVuMM9MN9eftydT9T4uurE";

/** The room Alice created, as the test reads it: a link, and its participants. */
type HeldRoom = ChatRoomLink & { participants?: ProfileCell[] };

/** What every session receives from the setup. */
interface Setup {
  /** Alice's principal, as her own run of a handler finds it. */
  aliceDid: Writable<MaybeDID>;

  /** Bob's principal, as his own run of a handler finds it. */
  bobDid: Writable<MaybeDID>;

  /** Alice's own profile, once she has written it. */
  aliceProfile: Writable<ProfileHolder>;

  /** A profile of Bob's own, once he has written it. */
  bobProfile: Writable<ProfileHolder>;

  /** The direct room Alice created, once she has. */
  held: Writable<{ room?: Cell<HeldRoom> }>;

  /**
   * A second direct room Alice created with Bob, from another manager, once
   * she has.
   */
  heldAgain: Writable<{ room?: Cell<HeldRoom> }>;
}

export const setup = pattern(() => ({
  aliceDid: Writable.of<MaybeDID>(""),
  bobDid: Writable.of<MaybeDID>(""),
  aliceProfile: Writable.of<ProfileHolder>({}),
  bobProfile: Writable.of<ProfileHolder>({}),
  held: Writable.of<{ room?: Cell<HeldRoom> }>({}),
  heldAgain: Writable.of<{ room?: Cell<HeldRoom> }>({}),
}));

/** An empty shared-space catalog, as a manager lists its rooms from. */
const emptyCatalog = () =>
  Writable.of<SharedSpaceCatalogStorage>({ entries: {}, offers: {} });

/** Why the request `id` was refused, or its status if it wasn't. */
const reasonOf = (
  requests: Cell<Record<string, ChatRequestOutcome>>,
  id: string,
): string => {
  const outcome = requests.get()?.[id];
  return outcome?.status === "refused"
    ? outcome.reason
    : outcome?.status ?? "none";
};

/** What `acceptAsHost` is bound to. */
interface AcceptAsHostState {
  /** The manager's `accept`. */
  accept: Stream<ManagerStreamEvent>;

  /** The room to accept. */
  held: Writable<{ room?: Cell<HeldRoom> }>;

  /** The request's id. */
  requestId: string;

  /** Whether the acceptance leaves an archived entry archived. */
  keepArchived: boolean;
}

/**
 * Has a manager accept the held room on the user's behalf, as a host's share
 * intake does when it sets `keepArchived`.
 */
const acceptAsHost = handler<unknown, AcceptAsHostState>((
  _event,
  { accept, held, requestId, keepArchived },
) => {
  accept.send({
    requestId,
    room: held.key("room").resolveAsCell(),
    ...(keepArchived ? { keepArchived } : {}),
  });
});

/** What `joinHeld` is bound to. */
interface JoinHeldState {
  /** The manager's `joinRoom`. */
  joinRoom: Stream<ManagerStreamEvent>;

  /** The room to join. */
  held: Writable<{ room?: Cell<HeldRoom> }>;

  /** The request's id; empty, the join names none. */
  requestId: string;

  /** Whether the join asks to leave an archived entry archived. */
  keepArchived: boolean;
}

/** Joins the held room, as a room does once its viewer writes in it. */
const joinHeld = handler<unknown, JoinHeldState>((
  _event,
  { joinRoom, held, requestId, keepArchived },
) => {
  joinRoom.send({
    room: held.key("room").resolveAsCell(),
    ...(requestId === "" ? {} : { requestId }),
    ...(keepArchived ? { keepArchived } : {}),
  });
});

/** What `forgetListed` is bound to. */
interface ForgetListedState {
  /** The manager's `forget`. */
  forget: Stream<ManagerStreamEvent>;

  /** The room to forget. */
  held: Writable<{ room?: Cell<HeldRoom> }>;

  /** The manager's catalog, whose entry for the room names its revision. */
  catalog: Writable<SharedSpaceCatalogStorage>;

  /** The request's id. */
  requestId: string;
}

/** Forgets the held room, at the revision its catalog entry holds. */
const forgetListed = handler<unknown, ForgetListedState>((
  _event,
  { forget, held, catalog, requestId },
) => {
  const space = spaceOf(held.key("room")) ?? "";
  forget.send({
    requestId,
    room: held.key("room").resolveAsCell(),
    revision: readSharedSpaceCatalog(catalog).entries[space]?.revision,
  });
});

/** The state of `catalog`'s entry for the held room. */
const stateOf = (
  catalog: Cell<SharedSpaceCatalogStorage>,
  held: Cell<{ room?: Cell<HeldRoom> }>,
): string | undefined =>
  readSharedSpaceCatalog(catalog).entries[spaceOf(held.key("room")) ?? ""]
    ?.state;

/** Whether the held room's roster lists `one` and `other`, and no one else. */
const listsBoth = (
  held: Cell<{ room?: Cell<HeldRoom> }>,
  one: object,
  other: object,
): boolean => {
  const participants = held.key("room").get()?.get()?.participants ?? [];
  return participants.length === 2 &&
    participants.some((known) => equals(known, one)) &&
    participants.some((known) => equals(known, other));
};

// Creates a direct room with Bob, and hands it to him through the setup, and
// then a second one, from another manager. Joins her own room, which can't be
// accepted, and which a join lists again once she forgets it.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const catalog = emptyCatalog();
  const own = testRoomProfile({});
  const action_hand_profile = action(() =>
    setup.aliceProfile.key("profile").set(profileOf(own.profile))
  );
  const bobProfile = profileOf(setup.bobProfile.key("profile"));
  const manager = FabriChatManagerCore({
    sessionProfile: own.profile,
    sharedSpaceCatalog: catalog,
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const action_hand_over = action(() =>
    setup.held.key("room").set(
      requests.key("d-1").key("entry").key("room").resolveAsCell(),
    )
  );
  const againRequests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const againProfile = Writable.of<TestProfile>({ name: "Alice, again" });
  const again = FabriChatManagerCore({
    sessionProfile: againProfile,
    sharedSpaceCatalog: emptyCatalog(),
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests: againRequests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const action_hand_over_again = action(() =>
    setup.heldAgain.key("room").set(
      againRequests.key("d-2").key("entry").key("room").resolveAsCell(),
    )
  );
  const action_join_unnamed = joinHeld({
    joinRoom: manager.joinRoom,
    held: setup.held,
    requestId: "",
    keepArchived: false,
  });
  const action_join_named = joinHeld({
    joinRoom: manager.joinRoom,
    held: setup.held,
    requestId: "j-listed",
    keepArchived: false,
  });
  const action_join_keeping = joinHeld({
    joinRoom: manager.joinRoom,
    held: setup.held,
    requestId: "",
    keepArchived: true,
  });
  const action_accept_own = acceptAsHost({
    accept: manager.accept,
    held: setup.held,
    requestId: "a-own",
    keepArchived: false,
  });
  const action_forget_own = forgetListed({
    forget: manager.forget,
    held: setup.held,
    catalog,
    requestId: "forget-own",
  });
  const action_forget_own_again = forgetListed({
    forget: manager.forget,
    held: setup.held,
    catalog,
    requestId: "forget-own-again",
  });

  return {
    [TESTS]: [
      { action: own.initialize, event: {}, trustedUi: profileGesture },
      { action: introduce({ me: setup.aliceDid }), event: {} },
      { action: action_hand_profile },
      { await: "bob-introduced" },
      {
        action: manager.openDirect,
        event: {
          requestId: "d-1",
          counterpart: setup.bobDid,
          profile: bobProfile,
        },
        trustedUi: startGesture,
      },
      { action: action_hand_over },
      {
        assertion: assert(() => manager.rooms[0]?.counterpart !== undefined),
      },
      // Her start, which names a profile of Bob's, lists it on the room's
      // roster beside hers.
      {
        assertion: assert(() => listsBoth(setup.held, bobProfile, own.profile)),
      },
      {
        action: again.openDirect,
        event: {
          requestId: "d-2",
          counterpart: setup.bobDid,
          profile: bobProfile,
        },
        trustedUi: startGesture,
      },
      { action: action_hand_over_again },
      {
        assertion: assert(() =>
          again.rooms.length === 1 &&
          listsBoth(setup.heldAgain, bobProfile, againProfile)
        ),
      },
      // Joining a room her chats list already changes nothing, and, naming no
      // request, records nothing; naming one, it records the room's entry.
      { action: action_join_unnamed },
      {
        assertion: assert(() =>
          Object.keys(requests.get()).length === 1 &&
          stateOf(catalog, setup.held) === "saved"
        ),
      },
      { action: action_join_named },
      {
        assertion: assert(() => {
          const outcome = requests.get()["j-listed"];
          return outcome?.status === "done" &&
            spaceOf(outcome.entry?.room) === spaceOf(setup.held.key("room"));
        }),
      },
      // A room she created isn't hers to accept, but once she forgets it,
      // joining it lists it again, and leaves the room `direct` holds for Bob.
      { action: action_accept_own },
      {
        assertion: assert(() =>
          reasonOf(requests, "a-own") === "The room was created by this user."
        ),
      },
      { action: action_forget_own },
      {
        assertion: assert(() =>
          stateOf(catalog, setup.held) === "archived" &&
          manager.rooms.length === 0
        ),
      },
      { action: action_join_unnamed },
      {
        assertion: assert(() =>
          stateOf(catalog, setup.held) === "saved" &&
          manager.rooms.length === 1 &&
          manager.rooms[0]?.counterpart === setup.bobDid.get()
        ),
      },
      // A join is always the user's own, so it lists a forgotten room again
      // even when it asks to keep it archived.
      { action: action_forget_own_again },
      { assertion: assert(() => stateOf(catalog, setup.held) === "archived") },
      { action: action_join_keeping },
      { assertion: assert(() => stateOf(catalog, setup.held) === "saved") },
      { label: "alice-created" },
      { await: "bob-done" },
    ],
  };
});

// Accepts the room, with a counterpart that isn't its creator and with none,
// and starts chats with Alice that find rooms listed as hers.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  // The profile he accepts rooms as, which no start of Alice's names.
  const bobProfile = Writable.of<TestProfile>({ name: "Bob" });
  const own = testRoomProfile({});
  const action_hand_profile = action(() =>
    setup.bobProfile.key("profile").set(profileOf(own.profile))
  );
  const aliceProfile = profileOf(setup.aliceProfile.key("profile"));
  const catalog = emptyCatalog();
  const manager = FabriChatManagerCore({
    sessionProfile: bobProfile,
    sharedSpaceCatalog: catalog,
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const action_accept_naming_carol = action(() =>
    manager.accept.send({
      requestId: "a-1",
      room: setup.held.key("room").resolveAsCell(),
      counterpart: CAROL,
    })
  );
  // An acceptance with the room alone, naming no counterpart.
  const action_accept = acceptAsHost({
    accept: manager.accept,
    held: setup.held,
    requestId: "a-2",
    keepArchived: false,
  });

  // A manager whose user's profile hasn't resolved.
  const profilelessDirect = Writable.of<Record<string, ChatIndexEntry>>({});
  const profilelessRequests = Writable.of<Record<string, ChatRequestOutcome>>(
    {},
  );
  const unresolvedProfile = Writable.of<TestProfile>();
  const profileless = FabriChatManagerCore({
    sessionProfile: unresolvedProfile,
    sharedSpaceCatalog: emptyCatalog(),
    direct: profilelessDirect,
    requests: profilelessRequests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const action_accept_profileless = acceptAsHost({
    accept: profileless.accept,
    held: setup.held,
    requestId: "no-profile",
    keepArchived: true,
  });
  // How many participants the room lists, as of the latest note.
  const rosterBefore = Writable.of<number>(-1);
  const action_note_roster = action(() =>
    rosterBefore.set(
      (setup.held.key("room").get()?.get()?.participants ?? []).length,
    )
  );

  // A manager whose catalog lists the room as a host registers an offered
  // one, without `accept`, so `direct` holds nothing for it.
  const offeredCatalog = emptyCatalog();
  const offeredDirect = Writable.of<Record<string, ChatIndexEntry>>({});
  const offeredRequests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const offeredProfile = Writable.of<TestProfile>({ name: "Bob, offered" });
  const offered = FabriChatManagerCore({
    sessionProfile: offeredProfile,
    sharedSpaceCatalog: offeredCatalog,
    direct: offeredDirect,
    requests: offeredRequests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const register = registerSharedSpace({ catalog: offeredCatalog });
  const action_register_offered = action(() =>
    register.send({
      space: spaceOf(setup.held.key("room")) ?? "",
      host: "http://localhost",
      kind: CHAT_ROOM_OFFER_KIND,
      offer: { from: setup.aliceDid.get(), id: "d-1" },
    })
  );
  const action_accept_offered = acceptAsHost({
    accept: offered.accept,
    held: setup.held,
    requestId: "intake-1",
    keepArchived: true,
  });
  const action_forget_offered = forgetListed({
    forget: offered.forget,
    held: setup.held,
    catalog: offeredCatalog,
    requestId: "forget-1",
  });
  // Alice's second room, registered in the same catalog as her first, and
  // archived before the host accepts it.
  const action_register_offered_again = action(() =>
    register.send({
      space: spaceOf(setup.heldAgain.key("room")) ?? "",
      host: "http://localhost",
      kind: CHAT_ROOM_OFFER_KIND,
      offer: { from: setup.aliceDid.get(), id: "d-2" },
    })
  );
  const action_forget_offered_again = forgetListed({
    forget: offered.forget,
    held: setup.heldAgain,
    catalog: offeredCatalog,
    requestId: "forget-2",
  });
  const action_accept_offered_again = acceptAsHost({
    accept: offered.accept,
    held: setup.heldAgain,
    requestId: "intake-2",
    keepArchived: true,
  });
  const action_accept_offered_again_restoring = acceptAsHost({
    accept: offered.accept,
    held: setup.heldAgain,
    requestId: "intake-2-restoring",
    keepArchived: false,
  });
  // Alice's second room, registered as a host registers an offered one, in
  // the catalog of the manager that accepted her first, as admitted later.
  const registerAgain = registerSharedSpace({ catalog });
  const action_register_again = action(() =>
    registerAgain.send({
      space: spaceOf(setup.heldAgain.key("room")) ?? "",
      host: "http://localhost",
      kind: CHAT_ROOM_OFFER_KIND,
      offer: { from: setup.aliceDid.get(), id: "d-2" },
      since: Date.now() + 3_600_000,
    })
  );
  const action_accept_again = acceptAsHost({
    accept: manager.accept,
    held: setup.heldAgain,
    requestId: "intake-3",
    keepArchived: true,
  });

  return {
    [TESTS]: [
      { action: own.initialize, event: {}, trustedUi: profileGesture },
      { action: introduce({ me: setup.bobDid }), event: {} },
      { action: action_hand_profile },
      { label: "bob-introduced" },
      { await: "alice-created" },
      // The room's record names Alice as its creator.
      {
        assertion: assert(() =>
          setup.aliceDid.get() !== "" &&
          principalOf(
              setup.held.key("room").key("about").key("record"),
              "authored-by",
            ) === setup.aliceDid.get()
        ),
      },
      { action: action_accept_naming_carol },
      {
        assertion: assert(() =>
          reasonOf(requests, "a-1") ===
            "The counterpart is not the room's creator." &&
          manager.rooms.length === 0 &&
          Object.keys(readSharedSpaceCatalog(catalog).entries).length === 0
        ),
      },
      // With no counterpart named, the acceptance records the room's creator.
      { action: action_note_roster },
      { action: action_accept },
      {
        assertion: assert(() =>
          requests.get()["a-2"]?.status === "done" &&
          manager.rooms.length === 1 &&
          manager.rooms[0]?.counterpart === setup.aliceDid.get()
        ),
      },
      // Accepting it registers its space in Bob's catalog, as a saved
      // FabriChat room, from which the manager lists it.
      {
        assertion: assert(() => {
          const entries = Object.values(
            readSharedSpaceCatalog(catalog).entries,
          );
          return entries.length === 1 &&
            entries[0]?.kind === CHAT_ROOM_OFFER_KIND &&
            entries[0]?.state === "saved";
        }),
      },
      // Accepting the room leaves its participants as they are: Bob is listed
      // there by whoever offers him the room, or by his own visit to it.
      {
        assertion: assert(() => {
          const participants =
            setup.held.key("room").get()?.get()?.participants ?? [];
          return rosterBefore.get() > 0 &&
            participants.length === rosterBefore.get() &&
            !participants.some((known) => equals(known, bobProfile));
        }),
      },
      // A manager whose user's profile hasn't resolved accepts the room all
      // the same, recording it in `direct`, and adds no one to the room's
      // participants either.
      { action: action_note_roster },
      { action: action_accept_profileless },
      {
        assertion: assert(() =>
          profilelessRequests.get()["no-profile"]?.status === "done" &&
          spaceOf(profilelessDirect.get()[setup.aliceDid.get()]?.room) ===
            spaceOf(setup.held.key("room")) &&
          profileless.rooms.length === 1 &&
          rosterBefore.get() > 0 &&
          (setup.held.key("room").get()?.get()?.participants ?? []).length ===
            rosterBefore.get()
        ),
      },
      // A room the catalog lists with no membership isn't listed: the list
      // reads the manager's memberships alone.
      { action: action_register_offered },
      { assertion: assert(() => offered.rooms.length === 0) },
      // The host accepts the room on Bob's behalf, which lists it, naming its
      // labeled creator as its counterpart, and records it in `direct`, and a
      // start with Alice finds it there, creating none.
      { action: action_accept_offered },
      {
        assertion: assert(() =>
          offeredRequests.get()["intake-1"]?.status === "done" &&
          spaceOf(offeredDirect.get()[setup.aliceDid.get()]?.room) ===
            spaceOf(setup.held.key("room")) &&
          offered.rooms.length === 1 &&
          offered.rooms[0]?.kind === "direct" &&
          offered.rooms[0]?.counterpart === setup.aliceDid.get()
        ),
      },
      {
        action: offered.openDirect,
        event: {
          requestId: "found",
          counterpart: setup.aliceDid,
          profile: aliceProfile,
        },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() => {
          const outcome = offeredRequests.get()["found"];
          const space = spaceOf(setup.held.key("room"));
          return space !== undefined && outcome?.status === "done" &&
            spaceOf(outcome.entry?.room) === space &&
            offered.rooms.length === 1 &&
            Object.keys(readSharedSpaceCatalog(offeredCatalog).entries)
                .length === 1;
        }),
      },
      // Once it is forgotten, a start with Alice finds it again, and lists it
      // again.
      { action: action_forget_offered },
      {
        assertion: assert(() =>
          offeredRequests.get()["forget-1"]?.status === "done" &&
          offered.rooms.length === 0
        ),
      },
      {
        action: offered.openDirect,
        event: {
          requestId: "found-again",
          counterpart: setup.aliceDid,
          profile: aliceProfile,
        },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() => {
          const outcome = offeredRequests.get()["found-again"];
          const space = spaceOf(setup.held.key("room"));
          return space !== undefined && outcome?.status === "done" &&
            spaceOf(outcome.entry?.room) === space &&
            offered.rooms.length === 1 &&
            Object.keys(readSharedSpaceCatalog(offeredCatalog).entries)
                .length === 1;
        }),
      },
      // A room archived between its registration and the host's acceptance
      // stays archived; an acceptance of the person's own restores it.
      { action: action_register_offered_again },
      { action: action_forget_offered_again },
      {
        assertion: assert(() =>
          offeredRequests.get()["forget-2"]?.status === "done" &&
          stateOf(offeredCatalog, setup.heldAgain) === "archived"
        ),
      },
      { action: action_accept_offered_again },
      {
        assertion: assert(() =>
          offeredRequests.get()["intake-2"]?.status === "done" &&
          stateOf(offeredCatalog, setup.heldAgain) === "archived" &&
          offered.rooms.length === 1
        ),
      },
      { action: action_accept_offered_again_restoring },
      {
        assertion: assert(() =>
          offeredRequests.get()["intake-2-restoring"]?.status === "done" &&
          stateOf(offeredCatalog, setup.heldAgain) === "saved" &&
          offered.rooms.length === 2
        ),
      },
      // A second room of Alice's, registered and accepted on Bob's behalf,
      // leaves the one `direct` holds in place, and a start with her finds
      // that one.
      { action: action_register_again },
      { action: action_accept_again },
      {
        assertion: assert(() =>
          manager.rooms.length === 2 &&
          requests.get()["intake-3"]?.status === "done" &&
          spaceOf(manager.rooms[0]?.room) ===
            spaceOf(setup.heldAgain.key("room")) &&
          manager.rooms.every((entry) =>
            entry.counterpart === setup.aliceDid.get()
          )
        ),
      },
      {
        action: manager.openDirect,
        event: {
          requestId: "direct-wins",
          counterpart: setup.aliceDid,
          profile: aliceProfile,
        },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() => {
          const outcome = requests.get()["direct-wins"];
          const space = spaceOf(setup.held.key("room"));
          return space !== undefined && outcome?.status === "done" &&
            spaceOf(outcome.entry?.room) === space &&
            manager.rooms.length === 2 &&
            Object.keys(readSharedSpaceCatalog(catalog).entries).length === 2;
        }),
      },
      { label: "bob-done" },
    ],
  };
});

export default multiUserTest({ setup, participants: { alice, bob } });
