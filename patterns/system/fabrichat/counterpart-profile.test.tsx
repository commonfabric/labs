/**
 * A FabriChat direct room's entry names its counterpart by profile as well as
 * by principal. Bob starts a direct chat with Alice naming her profile, which
 * he reaches through records that link it, and his manager lists the room,
 * and holds it in `direct`, with that profile itself, which stays named once
 * those records change. Alice's manager accepts
 * the room on her behalf, as a host's share intake does, with nothing naming
 * Bob's profile, and lists the room with the profile of Bob's that the room's
 * roster lists. Dave's profile names no one, so the room he starts with Alice
 * has no profile of his own on its roster, and her manager lists it with his
 * principal and no profile; when `direct` holds that same room with a
 * profile, the list takes that one, and when `direct` holds another room for
 * him, it takes none. A chat started with a principal alone names no
 * profile, and is listed all the same. Alice and Bob each write their own
 * profile here, so its label names them, as a Fabric profile's does.
 */
import {
  action,
  type AddIntegrity,
  assert,
  type Cell,
  currentPrincipal,
  type DID,
  handler,
  multiUserTest,
  pattern,
  type Stream,
  TESTS,
  Writable,
} from "commonfabric";
import type { SharedSpaceCatalogStorage } from "../shared-space/shared-space-catalog.ts";
import { FabriChatManagerCore, type ManagerStreamEvent } from "./manager.tsx";
import { profileGesture, testRoomProfile } from "./room-test-fixture.ts";
import {
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatManagerProfile,
  type ChatProfile,
  type ChatRequestOutcome,
  type ChatRoomLink,
} from "./schemas.tsx";

type ManagerArg = Parameters<typeof FabriChatManagerCore>[0];

/** The gesture a start takes, as a client's start control makes it. */
const startGesture = { surface: CHAT_START_SURFACE, action: CHAT_START_ACTION };

/** A principal with no profile in this test. */
const CAROL = "did:key:z6MkiT3dKXX5dqUcbnpf1Ejp8hFVuMM9MN9eftydT9T4uurE";

/** A labeled profile whose label names no principal. */
type UnattestedProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

/** A DID a participant has written, or `""` before it has. */
type MaybeDID = DID | "";

/** A record linking a person's profile, once they have written it. */
type ProfileHolder = { profile?: Cell<ChatManagerProfile> };

/** What every session receives from the setup. */
interface Setup {
  /** Alice's principal, as her own run of a handler finds it. */
  aliceDid: Writable<MaybeDID>;

  /** Bob's principal, as his own run of a handler finds it. */
  bobDid: Writable<MaybeDID>;

  /** Alice's own profile, once she has written it. */
  aliceProfile: Writable<ProfileHolder>;

  /** Bob's own profile, once he has written it. */
  bobProfile: Writable<ProfileHolder>;

  /** Dave's principal, as his own run of a handler finds it. */
  daveDid: Writable<MaybeDID>;

  /** The direct room Bob created, once he has. */
  held: Writable<{ room?: Cell<ChatRoomLink> }>;

  /** The direct room Dave created, once he has. */
  heldFromDave: Writable<{ room?: Cell<ChatRoomLink> }>;
}

export const setup = pattern(() => ({
  aliceDid: Writable.of<MaybeDID>(""),
  bobDid: Writable.of<MaybeDID>(""),
  aliceProfile: Writable.of<ProfileHolder>({}),
  bobProfile: Writable.of<ProfileHolder>({}),
  daveDid: Writable.of<MaybeDID>(""),
  held: Writable.of<{ room?: Cell<ChatRoomLink> }>({}),
  heldFromDave: Writable.of<{ room?: Cell<ChatRoomLink> }>({}),
}));

/** What `introduce` is bound to. */
interface IntroduceState {
  /** Where the actor's principal goes. */
  me: Writable<MaybeDID>;
}

/** Records the actor's principal in `me`. */
const introduce = handler<unknown, IntroduceState>((_event, { me }) => {
  me.set(currentPrincipal() ?? "");
});

/** An empty shared-space catalog, as a manager lists its rooms from. */
const emptyCatalog = () =>
  Writable.of<SharedSpaceCatalogStorage>({ entries: {}, offers: {} });

/** A person's own profile, as the profile an event names. */
function profileOf(profile: unknown): Cell<ChatManagerProfile>;
function profileOf(profile: unknown): unknown {
  return profile;
}

/**
 * Whether `entry` names the profile `holder` links, by the profile's own
 * link, not by a link that reaches it through `holder`.
 */
const namesProfile = (
  entry: ChatIndexEntry | undefined,
  holder: Cell<ProfileHolder>,
): boolean => {
  const profile = holder.key("profile").resolveAsCell();
  return entry?.counterpartProfile !== undefined &&
    Writable.equalLinks(entry.counterpartProfile, profile);
};

/** The entry a request's outcome holds, if it holds one. */
const entryOf = (
  outcome: ChatRequestOutcome | undefined,
): ChatIndexEntry | undefined =>
  outcome !== undefined && "entry" in outcome ? outcome.entry : undefined;

/** What `acceptAsHost` is bound to. */
interface AcceptAsHostState {
  /** The manager's `accept`. */
  accept: Stream<ManagerStreamEvent>;

  /** The room to accept. */
  held: Writable<{ room?: Cell<ChatRoomLink> }>;

  /** The request's id. */
  requestId: string;
}

/**
 * Has a manager accept the held room on the user's behalf, as a host's share
 * intake does: the room alone, naming no counterpart.
 */
const acceptAsHost = handler<unknown, AcceptAsHostState>((
  _event,
  { accept, held, requestId },
) => {
  accept.send({
    requestId,
    room: held.key("room").resolveAsCell(),
    keepArchived: true,
  });
});

// Writes her profile, and has her manager accept the rooms Bob and Dave
// created.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const own = testRoomProfile({});
  const action_hand_profile = action(() =>
    setup.aliceProfile.key("profile").set(profileOf(own.profile))
  );
  const direct = Writable.of<Record<string, ChatIndexEntry>>({});
  // `direct`'s entry for Dave, given Bob's profile as a stand-in, for the same
  // room, and then moved to Bob's room.
  const action_profile_in_direct = action(() =>
    direct.key(setup.daveDid.get()).key("counterpartProfile").set(
      setup.bobProfile.key("profile").resolveAsCell(),
    )
  );
  const action_other_room_in_direct = action(() =>
    direct.key(setup.daveDid.get()).key("room").set(
      setup.held.key("room").resolveAsCell(),
    )
  );
  const manager = FabriChatManagerCore({
    myProfile: own.profile,
    sessionProfile: own.profile,
    sharedSpaceCatalog: emptyCatalog(),
    direct,
    requests: Writable.of<Record<string, ChatRequestOutcome>>({}),
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);

  return {
    [TESTS]: [
      { action: own.initialize, event: {}, trustedUi: profileGesture },
      { action: introduce({ me: setup.aliceDid }), event: {} },
      { action: action_hand_profile },
      { label: "alice-ready" },
      { await: "bob-done" },
      {
        action: acceptAsHost({
          accept: manager.accept,
          held: setup.held,
          requestId: "accepted",
        }),
        event: {},
      },
      // The acceptance names no profile, and the room's roster lists Bob's.
      {
        assertion: assert(() =>
          setup.bobDid.get() !== "" && manager.rooms.length === 1 &&
          manager.rooms[0]?.counterpart === setup.bobDid.get() &&
          namesProfile(manager.rooms[0], setup.bobProfile)
        ),
      },
      { label: "alice-accepted" },
      { await: "dave-done" },
      {
        action: acceptAsHost({
          accept: manager.accept,
          held: setup.heldFromDave,
          requestId: "accepted-from-dave",
        }),
        event: {},
      },
      // The room's roster lists no profile that is Dave's own.
      {
        assertion: assert(() => {
          const daves = manager.rooms.find((entry) =>
            entry.counterpart === setup.daveDid.get()
          );
          return setup.daveDid.get() !== "" && manager.rooms.length === 2 &&
            daves !== undefined && daves.kind === "direct" &&
            daves.counterpartProfile === undefined;
        }),
      },
      // Its membership records no profile, so the list takes the one `direct`
      // holds with the same room.
      { action: action_profile_in_direct },
      {
        assertion: assert(() =>
          namesProfile(
            manager.rooms.find((entry) =>
              entry.counterpart === setup.daveDid.get()
            ),
            setup.bobProfile,
          )
        ),
      },
      // And none that `direct` holds with another room.
      { action: action_other_room_in_direct },
      {
        assertion: assert(() => {
          const daves = manager.rooms.find((entry) =>
            entry.counterpart === setup.daveDid.get()
          );
          return manager.rooms.length === 2 && daves !== undefined &&
            daves.counterpartProfile === undefined;
        }),
      },
    ],
  };
});

// Writes his profile, starts a direct chat with Alice by hers, and hands the
// room over; then starts one with Carol by her principal alone.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const own = testRoomProfile({});
  const action_hand_profile = action(() =>
    setup.bobProfile.key("profile").set(profileOf(own.profile))
  );
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const direct = Writable.of<Record<string, ChatIndexEntry>>({});
  const manager = FabriChatManagerCore({
    myProfile: own.profile,
    sessionProfile: own.profile,
    sharedSpaceCatalog: emptyCatalog(),
    direct,
    requests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const action_hand_over = action(() =>
    setup.held.key("room").set(
      requests.key("d-alice").key("entry").key("room").resolveAsCell(),
    )
  );
  // A record of Bob's own that links Alice's profile through the setup's.
  const via = Writable.of<ProfileHolder>({});
  const action_link_via = action(() =>
    via.set({ profile: profileOf(setup.aliceProfile.key("profile")) })
  );
  const action_empty_via = action(() => via.set({}));

  return {
    [TESTS]: [
      { action: own.initialize, event: {}, trustedUi: profileGesture },
      { action: introduce({ me: setup.bobDid }), event: {} },
      { action: action_hand_profile },
      { await: "alice-ready" },
      // Her profile, as a record linking it, through another, names it.
      { action: action_link_via },
      {
        action: manager.openDirect,
        event: {
          requestId: "d-alice",
          counterpart: setup.aliceDid,
          profile: profileOf(via.key("profile")),
        },
        trustedUi: startGesture,
      },
      // The entry links her profile itself, so it names her profile still
      // once that record links nothing.
      { action: action_empty_via },
      {
        assertion: assert(() =>
          setup.aliceDid.get() !== "" && manager.rooms.length === 1 &&
          manager.rooms[0]?.counterpart === setup.aliceDid.get() &&
          namesProfile(manager.rooms[0], setup.aliceProfile)
        ),
      },
      {
        assertion: assert(() =>
          namesProfile(
            direct.get()[setup.aliceDid.get()],
            setup.aliceProfile,
          ) &&
          namesProfile(entryOf(requests.get()["d-alice"]), setup.aliceProfile)
        ),
      },
      { action: action_hand_over },
      // A chat started by principal alone is listed with no profile.
      {
        action: manager.openDirect,
        event: { requestId: "d-carol", counterpart: CAROL },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() => {
          const carol = manager.rooms.find((entry) =>
            entry.counterpart === CAROL
          );
          return manager.rooms.length === 2 && carol !== undefined &&
            carol.kind === "direct" &&
            carol.counterpartProfile === undefined &&
            direct.get()[CAROL]?.counterpartProfile === undefined;
        }),
      },
      { label: "bob-done" },
    ],
  };
});

// Starts a direct chat with Alice under a profile that names no one, and
// hands the room over.
export const dave = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<UnattestedProfile>({ name: "Dave" });
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const manager = FabriChatManagerCore({
    myProfile: profile,
    sessionProfile: profile,
    sharedSpaceCatalog: emptyCatalog(),
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const action_hand_over = action(() =>
    setup.heldFromDave.key("room").set(
      requests.key("d-alice").key("entry").key("room").resolveAsCell(),
    )
  );

  return {
    [TESTS]: [
      { action: introduce({ me: setup.daveDid }), event: {} },
      { await: "alice-accepted" },
      {
        action: manager.openDirect,
        event: { requestId: "d-alice", counterpart: setup.aliceDid },
        trustedUi: startGesture,
      },
      { action: action_hand_over },
      {
        assertion: assert(() =>
          manager.rooms.length === 1 &&
          manager.rooms[0]?.counterpart === setup.aliceDid.get()
        ),
      },
      { label: "dave-done" },
    ],
  };
});

export default multiUserTest({
  setup,
  participants: { alice, bob, dave },
});
