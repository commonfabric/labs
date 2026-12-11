/**
 * Telling the person a FabriChat room's add admits, through the adder's
 * manager. Bob, who holds OWNER on the test's space, starts a direct chat with
 * Alice from her message in a lobby, so his manager's people list her. In a
 * group room, an add his manager refuses, made before its catalog lists the
 * room, reads `access-only`. Once it lists the room, and Bob has taken Alice
 * out of the space's access list, the room's picker offers her, and an add of
 * Alice by her chat address alone is offered to her through the inbox her
 * profile points at, joins her to the room's roster, which makes her a member
 * with that profile whom the picker leaves out, and reads `offered`; an add of
 * Carol by a profile pointing at no inbox joins her to the roster too, and
 * reads `offered`, with nothing sent and no notice for her.
 * An add naming a profile that attests no one, or someone other than the
 * address it names, is refused. To a viewer with no manager, or one whose
 * manager hasn't resolved, an add reads `access-only` at once. The manager
 * refuses to offer anything but a group room, and an add whose id is too long
 * to key an offer by, which then reads `access-only` with the manager's
 * reason; an access list it doesn't hold yet doesn't read as one refusing its
 * user, and one giving its user WRITE refuses them. A group named by both of
 * Alice's profiles, which point at two inboxes, is offered once to each, and
 * lists her once; offered again to her by her chat address alone, it goes
 * once to the inbox of the one profile its roster and her direct room's both
 * list. One named by two of her profiles pointing at one inbox is offered
 * there once; and one naming profiles of Alice and Carol that point at the same
 * inbox is offered there once, and lists each of them, whether or not it also
 * names Bob's own. Each person writes their own profiles here, so their labels
 * name them, as a Fabric profile's do.
 */
import {
  action,
  assert,
  type Cell,
  currentPrincipal,
  equals,
  handler,
  isWellFormedDID,
  multiUserTest,
  pattern,
  type RepresentsCurrentUser,
  revokeSpaceAccess,
  SELF,
  spaceOf,
  type Stream,
  TESTS,
  type TrustedActionWrite,
  UI,
  Writable,
} from "commonfabric";
import type { ParticipantRoster } from "../loom/participants.tsx";
import type { SpaceMember } from "../social-space/member-set.ts";
import {
  clickButton,
  countElements,
  findNodeById,
  propValue,
  readValue,
  textContent,
} from "../../tools/test-support/vnode-helpers.ts";
import PrivateInbox, {
  type OfferEvent,
} from "../private-inbox/private-inbox.tsx";
import type { ShareInboxPiece } from "../profile-home/profile-home.tsx";
import {
  registerSharedSpaceIn,
  type SharedSpaceCatalogStorage,
} from "../shared-space/shared-space-catalog.ts";
import { FabriChatManagerCore } from "./manager.tsx";
import { type MessagesValue } from "./room-records.tsx";
import {
  type ChatRoomOutput,
  FabriChatRoomCore,
  type RoomManager,
} from "./room.tsx";
import {
  addMemberOfferId,
  type AddMemberOutcome,
  CHAT_ADD_MEMBER_ACTION,
  CHAT_ADD_MEMBER_SURFACE,
  CHAT_ROOM_OFFER_KIND,
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatManagerProfile,
  type ChatRequestOutcome,
  type ChatRoomLink,
} from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];
type ManagerArg = Parameters<typeof FabriChatManagerCore>[0];

/** The reviewed surface and action a person writes their own profile from. */
const PROFILE_SURFACE = "FabriChatTestProfileSurface";
const PROFILE_ACTION = "FabriChatTestWriteProfile";

/** The gesture writing a profile takes. */
const profileGesture = { surface: PROFILE_SURFACE, action: PROFILE_ACTION };

const sendGesture = { surface: CHAT_SEND_SURFACE, action: CHAT_SEND_ACTION };
const startGesture = { surface: CHAT_START_SURFACE, action: CHAT_START_ACTION };
const addGesture = {
  surface: CHAT_ADD_MEMBER_SURFACE,
  action: CHAT_ADD_MEMBER_ACTION,
};

/** The gesture an OWNER's revocation takes. */
const revokeGesture = {
  surface: "FabriChatTestMembersSurface",
  action: "FabriChatTestRevoke",
};

const typed = (text: string) => ({ type: "click", target: { value: text } });

/** The member of `members` whose principal is `did`, if there is one. */
const memberOf = (
  members: readonly SpaceMember[] | undefined,
  did: string,
): SpaceMember | undefined =>
  members?.find((member) => member.principal === did);

/** What `revokeMember` is bound to. */
interface RevokeState {
  /** A record in the space whose access list loses the entry. */
  room: Writable<MessagesValue>;

  /** The principal whose entry is removed. */
  principal: Writable<string>;
}

/** Removes `principal`'s entry from the space's access list. */
const revokeMember = handler<unknown, RevokeState>((
  _event,
  { room, principal },
) => {
  const did = principal.get();
  if (!isWellFormedDID(did)) {
    throw new Error("The principal to revoke is not recorded yet.");
  }
  revokeSpaceAccess(room, did);
});

/**
 * A space no runtime here holds anything of, whose access list is therefore
 * not known to anyone asking.
 */
const UNSEEN_SPACE = "did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH";

/** A link to a room in `UNSEEN_SPACE`, as an event carries one. */
const UNSEEN_ROOM = {
  "/": {
    "link@1": { id: "of:fid1:unseen-room", path: [], space: UNSEEN_SPACE },
  },
};

/** An add's id longer than an offer's may be, once a room's space keys it. */
const LONG_ID = "x".repeat(320);

/**
 * A person's own profile, labeled with the principal who wrote it, which only
 * `writeOwnProfile` writes, from its reviewed surface.
 */
type OwnProfile = RepresentsCurrentUser<
  TrustedActionWrite<
    ChatManagerProfile,
    typeof writeOwnProfile,
    typeof PROFILE_ACTION,
    typeof PROFILE_SURFACE
  >
>;

/** What `writeOwnProfile` is bound to. */
interface ProfileWriteState {
  /** The profile to write. */
  profile: Writable<OwnProfile>;

  /** The name to write into it. */
  name: string;

  /** The inbox the profile points at, if any. */
  inbox?: Cell<ShareInboxPiece>;
}

/**
 * Writes the acting person's own profile, under `name`, pointing at the inbox
 * itself rather than at whatever link reached it, so that two profiles
 * pointing at one inbox hold the same pointer.
 */
const writeOwnProfile = handler<unknown, ProfileWriteState>((
  _event,
  { profile, name, inbox },
) => {
  profile.set(
    (inbox === undefined
      ? { name }
      : { name, inbox: { piece: inbox.resolveAsCell() } }) as OwnProfile,
  );
});

/** What `countAndForward` is bound to. */
interface CountingState {
  /** The id of every offer received, in order, repeats included. */
  received: Writable<string[]>;

  /** The inbox each offer is forwarded to. */
  inbox: { receive: Stream<OfferEvent> };
}

/** Records the offer's id, then hands the offer to the inbox it wraps. */
const countAndForward = handler<OfferEvent, CountingState>((
  event,
  { received, inbox },
) => {
  received.push(event?.id ?? "");
  inbox.receive.send(event);
});

/**
 * A share inbox that counts every offer sent to it, repeats included, before
 * the inbox it wraps keeps one per sender and `id`.
 */
const CountingInbox = pattern<
  { inbox: { receive: Stream<OfferEvent> } },
  { received: string[]; receive: Stream<OfferEvent> }
>(({ inbox }) => {
  const received = Writable.of<string[]>([]);
  return { received, receive: countAndForward({ received, inbox }) };
});

/** An inbox's result, as the link a profile holds. */
function inboxLinkOf(inbox: unknown): Cell<ShareInboxPiece>;
function inboxLinkOf(inbox: unknown): unknown {
  return inbox;
}

/** A person's own profile, as the profile an event names. */
function profileOf(profile: unknown): Cell<ChatManagerProfile>;
function profileOf(profile: unknown): unknown {
  return profile;
}

/** What a room telling its adds through a manager needs. */
interface ManagedRoomInput extends Records {
  /** The viewer's profile. */
  myProfile: Writable<OwnProfile>;

  /** Those who joined the room. */
  roster: Writable<ParticipantRoster>;

  /** The viewer's adds' outcomes. */
  addRequests: Writable<Record<string, AddMemberOutcome>>;

  /** The viewer's manager, when they have one. */
  manager?: RoomManager;
}

/** What a room telling its adds through a manager offers. */
interface ManagedRoomOutput {
  [UI]: ChatRoomOutput[typeof UI];
  about: ChatRoomOutput["about"];
  addParticipant: ChatRoomOutput["addParticipant"];
  addMember: ChatRoomOutput["addMember"];
  addRequests: ChatRoomOutput["addRequests"];
  members: ChatRoomOutput["members"];
  participants: ChatRoomOutput["participants"];
}

/**
 * A group room that names itself to its viewer's manager by its own result,
 * as `FabriChatRoom` does, which lists the room's roster as its does.
 */
const ManagedRoom = pattern<ManagedRoomInput, ManagedRoomOutput>(
  (input) => {
    const room = FabriChatRoomCore({
      myProfile: input.myProfile,
      about: { kind: "group" as const, title: "Team" },
      messages: input.messages,
      roster: input.roster,
      addRequests: input.addRequests,
      self: input[SELF],
      manager: input.manager,
    } as RoomArg);
    return {
      [UI]: room[UI],
      about: room.about,
      addParticipant: room.addParticipant,
      addMember: room.addMember,
      addRequests: room.addRequests,
      members: room.members,
      participants: room.participants,
    };
  },
);

/**
 * How the room's picker of people to add is displayed, and how many it shows;
 * `closed` while the reader hasn't opened it, when the room holds none.
 */
const pickerOf = (root: unknown): string => {
  const picker = findNodeById(root, "fabrichat-add-member-people");
  if (picker === undefined) return "closed";
  const style = propValue(picker, "style") as { display?: unknown };
  return `${readValue(style?.display)}:${
    countElements(picker, "cf-profile-badge")
  }`;
};

/** Whether the room's control that opens the picker of people shows. */
const askOf = (root: unknown): string =>
  String(
    readValue(
      (propValue(
        findNodeById(root, "fabrichat-add-member-ask-people"),
        "style",
      ) as { display?: unknown })?.display,
    ),
  );

/** Whether the room's open picker says it has no one to offer. */
const noPeopleOf = (root: unknown): string =>
  String(
    readValue(
      (propValue(
        findNodeById(root, "fabrichat-add-member-no-people"),
        "style",
      ) as { display?: unknown })?.display,
    ),
  );

/** What the room shows the session about its latest add. */
const shownOf = (root: unknown): string =>
  textContent(findNodeById(root, "fabrichat-add-member-outcome")).trim();

/** A room's records, which every participant's room over them shares. */
interface Records {
  messages: Writable<MessagesValue>;
}

/** A room's records, every one empty. */
const emptyRecords = (): Records => ({
  messages: Writable.of<MessagesValue>([] as MessagesValue),
});

/** What every session receives from the setup. */
interface Setup {
  /** The records of the lobby Alice writes in, which hands Bob her profile. */
  lobby: Records;

  /** The records of the group room Bob adds people to. */
  room: Records;

  /** Those who joined the group room. */
  roster: Writable<ParticipantRoster>;

  /** The inbox Alice's first profile, and Carol's second, point at. */
  shared: { received: string[]; receive: Stream<OfferEvent> };

  /** The inbox Alice's second profile points at. */
  second: { received: string[]; receive: Stream<OfferEvent> };

  /** Alice's principal, as her own run of a handler finds it. */
  aliceDid: Writable<string>;

  /** Carol's principal, as her own run of a handler finds it. */
  carolDid: Writable<string>;

  /** A second profile of Alice's, pointing at `second`. */
  aliceSecond: Writable<OwnProfile>;

  /** A third profile of Alice's, pointing at `shared`, as her first does. */
  aliceThird: Writable<OwnProfile>;

  /** A profile of Carol's pointing at no inbox. */
  carolPlain: Writable<OwnProfile>;

  /** A profile of Carol's pointing at `shared`, as Alice's first does. */
  carolShared: Writable<OwnProfile>;

  /** The DID of the test's space, which holds the group room. */
  roomSpace: Writable<string>;
}

export const setup = pattern(() => ({
  lobby: emptyRecords(),
  room: emptyRecords(),
  roster: Writable.of<ParticipantRoster>({}),
  shared: CountingInbox({ inbox: PrivateInbox({ offers: [] }) }),
  second: CountingInbox({ inbox: PrivateInbox({ offers: [] }) }),
  aliceDid: Writable.of<string>(""),
  carolDid: Writable.of<string>(""),
  aliceSecond: Writable.of<OwnProfile>(),
  aliceThird: Writable.of<OwnProfile>(),
  carolPlain: Writable.of<OwnProfile>(),
  carolShared: Writable.of<OwnProfile>(),
  roomSpace: Writable.of<string>(""),
}));

// Adds Alice and Carol to a group room, and names them for new groups.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<OwnProfile>();
  const writeProfile = writeOwnProfile({ profile, name: "Bob" });
  const catalog = Writable.of<SharedSpaceCatalogStorage>({
    entries: {},
    offers: {},
  });
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const notices = Writable.of<ChatManagerNotice[]>([]);
  const manager = FabriChatManagerCore({
    myProfile: profile,
    sessionProfile: profile,
    sharedSpaceCatalog: catalog,
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: notices,
  } as ManagerArg);
  const room = ManagedRoom({
    myProfile: profile,
    messages: setup.room.messages,
    roster: setup.roster,
    addRequests: Writable.of<Record<string, AddMemberOutcome>>({}),
    manager: {
      offerRoom: manager.offerRoom,
      requests: manager.requests,
      people: manager.people,
      askedPeople: manager.askedPeople,
      askForPeople: manager.askForPeople,
    } as RoomManager,
  });
  // The same room, to a viewer whose manager is from before `askedPeople`,
  // and lists its `people` without being asked.
  const legacy = ManagedRoom({
    myProfile: profile,
    messages: setup.room.messages,
    roster: setup.roster,
    addRequests: Writable.of<Record<string, AddMemberOutcome>>({}),
    manager: {
      offerRoom: manager.offerRoom,
      requests: manager.requests,
      people: manager.people,
    } as RoomManager,
  });
  // The same room, to a viewer known to have no manager.
  const unmanaged = ManagedRoom({
    myProfile: profile,
    messages: setup.room.messages,
    roster: setup.roster,
    addRequests: Writable.of<Record<string, AddMemberOutcome>>({}),
  });
  // Alice's profile, reached as a room reaches it: through her message.
  const aliceProfile = profileOf(
    setup.lobby.messages.key(0).key("authorProfile"),
  );
  const aliceSecond = profileOf(setup.aliceSecond);
  const aliceThird = profileOf(setup.aliceThird);
  const carolPlain = profileOf(setup.carolPlain);
  const carolShared = profileOf(setup.carolShared);
  // A profile no one's label names: no principal wrote it as their own.
  const unattested = Writable.of<ChatManagerProfile>({ name: "Nobody" });
  const action_note_space = action(() =>
    setup.roomSpace.set(spaceOf(setup.room.messages) ?? "")
  );
  const action_list_room = action(() => {
    registerSharedSpaceIn(catalog, {
      space: setup.roomSpace.get(),
      host: "http://localhost:8000",
      kind: CHAT_ROOM_OFFER_KIND,
    });
  });
  const action_list_unseen = action(() => {
    registerSharedSpaceIn(catalog, {
      space: UNSEEN_SPACE,
      host: "http://localhost:8000",
      kind: CHAT_ROOM_OFFER_KIND,
    });
  });
  const held = Writable.of<{ room?: Cell<ChatRoomLink> }>({});
  const action_hold = action(() =>
    held.key("room").set(
      requests.key("g-two").key("entry").key("room").resolveAsCell(),
    )
  );
  const heldShared = Writable.of<{ room?: Cell<ChatRoomLink> }>({});
  const action_hold_shared = action(() =>
    heldShared.key("room").set(
      requests.key("g-shared").key("entry").key("room").resolveAsCell(),
    )
  );

  return {
    [TESTS]: [
      { action: writeProfile, event: {}, trustedUi: profileGesture },
      { action: action_note_space },
      { await: "alice-ready" },
      { await: "carol-ready" },
      // A direct chat with Alice, started from her message, lists her among
      // the people Bob's rooms hold.
      {
        action: manager.openDirect,
        event: {
          requestId: "d-alice",
          type: "click",
          target: { name: aliceProfile },
        },
        trustedUi: startGesture,
      },
      // Bob's manager doesn't list the group room yet, so it refuses to tell
      // Alice of it, and the add, done, reads as access alone.
      {
        action: room.addMember,
        event: { requestId: "add-unlisted", target: { value: setup.aliceDid } },
        trustedUi: addGesture,
      },
      {
        assertion: assert(() => {
          const outcome = room.addRequests["add-unlisted"];
          const verdict = requests
            .get()[addMemberOfferId(setup.roomSpace.get(), "add-unlisted")];
          return outcome?.status === "done" &&
            outcome.delivery === "access-only" &&
            outcome.deliveryRefusal ===
              "The room isn't among this user's chats." &&
            verdict?.status === "refused" &&
            shownOf(room[UI]) ===
              `Added ${setup.aliceDid.get()}, who couldn't be told of this chat: The room isn't among this user's chats. Send them its link.`;
        }),
      },
      // Every participant of the test is a member of its space, and the add
      // has just granted Alice OWNER again, so Bob takes her out of the
      // space's access list for the picker to have someone to offer.
      {
        action: revokeMember({
          room: setup.room.messages,
          principal: setup.aliceDid,
        }),
        event: {},
        trustedUi: revokeGesture,
      },
      { action: action_list_room },
      // The room holds no picker until its reader opens one, as its control
      // does, which also asks the manager for the people for the session. The
      // picker then offers Alice, whom Bob's people list and the room's space
      // doesn't.
      {
        assertion: assert(() =>
          pickerOf(room[UI]) === "closed" && askOf(room[UI]) === "block"
        ),
      },
      {
        action: action(() =>
          clickButton(room[UI], "Add people from your chats")
        ),
      },
      {
        assertion: assert(() =>
          pickerOf(room[UI]) === "block:1" && askOf(room[UI]) === "none"
        ),
      },
      // A manager from before `askedPeople` is read through its `people`,
      // which it lists without being asked, once the reader opens the picker.
      // A viewer with no manager opens a picker that offers no one.
      {
        assertion: assert(() =>
          pickerOf(legacy[UI]) === "closed" && askOf(legacy[UI]) === "block" &&
          pickerOf(unmanaged[UI]) === "closed"
        ),
      },
      {
        action: action(() =>
          clickButton(legacy[UI], "Add people from your chats")
        ),
      },
      {
        action: action(() =>
          clickButton(unmanaged[UI], "Add people from your chats")
        ),
      },
      {
        assertion: assert(() =>
          pickerOf(legacy[UI]) === "block:1" && askOf(legacy[UI]) === "none" &&
          pickerOf(unmanaged[UI]) === "none:0"
        ),
      },
      // A reader with no manager is told there is no one to offer; one whose
      // manager lists someone is not.
      {
        assertion: assert(() =>
          noPeopleOf(unmanaged[UI]) === "block" &&
          noPeopleOf(legacy[UI]) === "none" && noPeopleOf(room[UI]) === "none"
        ),
      },
      // Closing the picker takes it out of the room again.
      {
        action: action(() =>
          clickButton(unmanaged[UI], "Done adding from your chats")
        ),
      },
      {
        assertion: assert(() =>
          pickerOf(unmanaged[UI]) === "closed" &&
          askOf(unmanaged[UI]) === "block"
        ),
      },
      // An offer names a group room, and nothing else in its space.
      {
        action: manager.offerRoom,
        event: {
          requestId: "o-not-room",
          room: setup.room.messages,
          member: setup.aliceDid,
        },
      },
      {
        assertion: assert(() => {
          const refused = requests.get()["o-not-room"];
          return refused?.status === "refused" &&
            refused.reason === "The request names no group room.";
        }),
      },
      // An add whose id is too long to key an offer by tells no one, and
      // says why.
      {
        action: room.addMember,
        event: {
          requestId: LONG_ID,
          target: { value: setup.aliceDid },
        },
        trustedUi: addGesture,
      },
      {
        assertion: assert(() => {
          const outcome = room.addRequests[LONG_ID];
          return outcome?.status === "done" &&
            outcome.delivery === "access-only" &&
            outcome.deliveryRefusal ===
              "The request's id is too long to key an offer by.";
        }),
      },
      // Named by her chat address alone, Alice is offered the room through the
      // profile the roster of Bob's direct room with her lists, and joins the
      // room's roster, so she is a member again, with that profile, and the
      // picker leaves her out.
      {
        action: room.addMember,
        event: { requestId: "add-alice", target: { value: setup.aliceDid } },
        trustedUi: addGesture,
      },
      {
        assertion: assert(() => {
          const outcome = room.addRequests["add-alice"];
          return outcome?.status === "done" &&
            outcome.delivery === "offered" &&
            (memberOf(room.members, setup.aliceDid.get())?.profiles.length ??
                0) > 0 &&
            pickerOf(room[UI]) === "none:0" &&
            shownOf(room[UI]) ===
              `Added ${setup.aliceDid.get()}, and offered them this chat.` &&
            !notices.get().some((notice) =>
              notice.recipient === setup.aliceDid.get()
            );
        }),
      },
      // Carol, named by a profile pointing at no inbox, joins the roster by
      // it as anyone named by a profile does, since where a profile points
      // decides nothing the adder records, and gets no notice.
      {
        action: room.addMember,
        event: { requestId: "add-carol", profile: carolPlain },
        trustedUi: addGesture,
      },
      {
        assertion: assert(() => {
          const outcome = room.addRequests["add-carol"];
          return outcome?.status === "done" &&
            outcome.delivery === "offered" &&
            memberOf(room.members, setup.carolDid.get()) !== undefined &&
            !notices.get().some((notice) =>
              notice.recipient === setup.carolDid.get()
            );
        }),
      },
      // A profile has to name the person the add does, and has to name
      // someone.
      {
        action: room.addMember,
        event: {
          requestId: "add-mismatch",
          profile: carolPlain,
          target: { value: setup.aliceDid },
        },
        trustedUi: addGesture,
      },
      {
        action: room.addMember,
        event: { requestId: "add-nobody", profile: unattested },
        trustedUi: addGesture,
      },
      {
        assertion: assert(() => {
          const mismatch = room.addRequests["add-mismatch"];
          const nobody = room.addRequests["add-nobody"];
          return mismatch?.status === "refused" &&
            mismatch.reason === "That profile isn't theirs." &&
            nobody?.status === "refused" &&
            nobody.reason === "That profile doesn't say whose it is.";
        }),
      },
      // Taken out of the space's access list and added again by her chat
      // address alone, Carol, with whom Bob has no direct room, is offered
      // the room through the profile the room's own roster lists for her.
      {
        action: revokeMember({
          room: setup.room.messages,
          principal: setup.carolDid,
        }),
        event: {},
        trustedUi: revokeGesture,
      },
      {
        action: room.addMember,
        event: { requestId: "readd-carol", target: { value: setup.carolDid } },
        trustedUi: addGesture,
      },
      {
        assertion: assert(() => {
          const outcome = room.addRequests["readd-carol"];
          return outcome?.status === "done" &&
            outcome.delivery === "offered" &&
            !notices.get().some((notice) =>
              notice.recipient === setup.carolDid.get()
            );
        }),
      },
      // A viewer with no manager admits the person, and the add reads as
      // access alone.
      {
        action: unmanaged.addMember,
        event: { requestId: "add-alone", target: { value: setup.carolDid } },
        trustedUi: addGesture,
      },
      {
        assertion: assert(() => {
          const outcome = unmanaged.addRequests["add-alone"];
          return outcome?.status === "done" &&
            outcome.delivery === "access-only" &&
            outcome.deliveryRefusal === undefined &&
            shownOf(unmanaged[UI]) ===
              `Added ${setup.carolDid.get()}. Send them this chat's link.`;
        }),
      },
      // A group named by both of Alice's profiles is offered to each of her
      // inboxes, and lists her once.
      {
        action: manager.createGroup,
        event: {
          requestId: "g-two",
          title: "Two inboxes",
          members: [],
          profiles: [aliceProfile, aliceSecond],
        },
        trustedUi: startGesture,
      },
      { action: action_hold },
      {
        assertion: assert(() => {
          const roster = held.key("room").get()?.get()?.participants ?? [];
          return requests.get()["g-two"]?.status === "done" &&
            roster.length === 2 &&
            roster.some((known) => equals(known, aliceProfile)) &&
            roster.some((known) => equals(known, profile));
        }),
      },
      // Two profiles of hers pointing at one inbox offer it there once.
      {
        action: manager.createGroup,
        event: {
          requestId: "g-one",
          title: "One inbox",
          members: [],
          profiles: [aliceProfile, aliceThird],
        },
        trustedUi: startGesture,
      },
      // Profiles of Alice and Carol pointing at one inbox offer it there once,
      // and list each of them.
      {
        action: manager.createGroup,
        event: {
          requestId: "g-shared",
          title: "Shared inbox",
          members: [],
          profiles: [aliceProfile, carolShared],
        },
        trustedUi: startGesture,
      },
      // Naming Bob's own profile too, which is left out, offers it the same
      // way.
      {
        action: manager.createGroup,
        event: {
          requestId: "g-shared-own",
          title: "Shared inbox and own",
          members: [],
          profiles: [profile, aliceProfile, carolShared],
        },
        trustedUi: startGesture,
      },
      { action: action_hold_shared },
      {
        assertion: assert(() => {
          const roster = heldShared.key("room").get()?.get()?.participants ??
            [];
          return requests.get()["g-shared"]?.status === "done" &&
            requests.get()["g-shared-own"]?.status === "done" &&
            manager.rooms.length === 5 &&
            roster.length === 3 &&
            roster.some((known) => equals(known, aliceProfile)) &&
            roster.some((known) => equals(known, carolShared)) &&
            roster.some((known) => equals(known, profile));
        }),
      },
      // Each inbox was sent each offer meant for it once, and nothing else.
      {
        assertion: assert(() => {
          const shared = [...setup.shared.received].sort();
          const expected = [
            "d-alice",
            "g-one",
            "g-shared",
            "g-shared-own",
            "g-two",
            addMemberOfferId(setup.roomSpace.get(), "add-alice"),
          ].sort();
          return shared.length === 6 &&
            shared.every((id, index) => id === expected[index]) &&
            setup.second.received.length === 1 &&
            setup.second.received[0] === "g-two";
        }),
      },
      // Carol is on the rosters of other groups of Bob's, but not on this
      // one's, and Bob has no direct room with her, so an offer of it naming
      // her by principal alone reads no roster that lists her, and queues her
      // a notice.
      {
        action: manager.offerRoom,
        event: {
          requestId: "o-group-only",
          room: held.key("room"),
          member: setup.carolDid,
        },
      },
      {
        assertion: assert(() => {
          const outcome = requests.get()["o-group-only"];
          return outcome?.status === "done" &&
            outcome.delivery === "noticed" &&
            notices.get().some((notice) =>
              notice.recipient === setup.carolDid.get() &&
              notice.id ===
                JSON.stringify([setup.carolDid.get(), "o-group-only"])
            );
        }),
      },
      // Alice, named by her chat address alone, is offered the same room
      // through the one profile of hers that both its roster and that of
      // Bob's direct room with her list: once, at the inbox it points at, and
      // not at the inbox of the other profile the room was created naming.
      // The roster still lists her once.
      {
        action: manager.offerRoom,
        event: {
          requestId: "o-alice-rosters",
          room: held.key("room"),
          member: setup.aliceDid,
        },
      },
      {
        assertion: assert(() => {
          const outcome = requests.get()["o-alice-rosters"];
          const roster = held.key("room").get()?.get()?.participants ?? [];
          return outcome?.status === "done" &&
            outcome.delivery === "offered" &&
            setup.shared.received.filter((id) => id === "o-alice-rosters")
                .length === 1 &&
            !setup.second.received.includes("o-alice-rosters") &&
            roster.length === 2;
        }),
      },
      // An access list not known yet doesn't read as one refusing this user:
      // the offer goes on to the checks after it.
      { action: action_list_unseen },
      {
        action: manager.offerRoom,
        event: {
          requestId: "o-unseen",
          room: UNSEEN_ROOM,
          member: setup.aliceDid,
        },
      },
      {
        assertion: assert(() => {
          const refused = requests.get()["o-unseen"];
          return refused?.status === "refused" &&
            refused.reason === "The request names no group room.";
        }),
      },
      { label: "bob-done" },
    ],
  };
});

// Writes her two profiles, and sends a message in the lobby, which hands Bob
// the first.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<OwnProfile>();
  const writeProfile = writeOwnProfile({
    profile,
    name: "Alice",
    inbox: inboxLinkOf(setup.shared),
  });
  const writeSecond = writeOwnProfile({
    profile: setup.aliceSecond,
    name: "Alice, again",
    inbox: inboxLinkOf(setup.second),
  });
  const writeThird = writeOwnProfile({
    profile: setup.aliceThird,
    name: "Alice, once more",
    inbox: inboxLinkOf(setup.shared),
  });
  const action_note_principal = action(() =>
    setup.aliceDid.set(currentPrincipal() ?? "")
  );
  const lobby = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const },
    messages: setup.lobby.messages,
  } as RoomArg);

  return {
    [TESTS]: [
      { action: writeProfile, event: {}, trustedUi: profileGesture },
      { action: writeSecond, event: {}, trustedUi: profileGesture },
      { action: writeThird, event: {}, trustedUi: profileGesture },
      { action: action_note_principal },
      {
        action: lobby.composerSend,
        event: typed("Hello from Alice"),
        trustedUi: sendGesture,
      },
      { label: "alice-ready" },
      { await: "bob-done" },
    ],
  };
});

// Writes her two profiles, the second pointing at the inbox Alice's first
// points at, and has her manager offer Alice a room in the test's space.
export const carol = pattern<{ setup: Setup }>(({ setup }) => {
  const writePlain = writeOwnProfile({
    profile: setup.carolPlain,
    name: "Carol",
  });
  const writeShared = writeOwnProfile({
    profile: setup.carolShared,
    name: "Carol, sharing",
    inbox: inboxLinkOf(setup.shared),
  });
  const action_note_principal = action(() =>
    setup.carolDid.set(currentPrincipal() ?? "")
  );
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const catalog = Writable.of<SharedSpaceCatalogStorage>({
    entries: {},
    offers: {},
  });
  const manager = FabriChatManagerCore({
    myProfile: setup.carolPlain,
    sessionProfile: setup.carolPlain,
    sharedSpaceCatalog: catalog,
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const action_list_room = action(() => {
    registerSharedSpaceIn(catalog, {
      space: spaceOf(setup.room.messages) ?? "",
      host: "http://localhost:8000",
      kind: CHAT_ROOM_OFFER_KIND,
    });
  });

  return {
    [TESTS]: [
      { action: writePlain, event: {}, trustedUi: profileGesture },
      { action: writeShared, event: {}, trustedUi: profileGesture },
      { action: action_note_principal },
      // Carol holds WRITE on the test's space, which her manager lists, so it
      // refuses to offer Alice anything there, where Bob, its OWNER, gets
      // past that check.
      { await: "alice-ready" },
      { action: action_list_room },
      {
        action: manager.offerRoom,
        event: {
          requestId: "o-writer",
          room: setup.room.messages,
          member: setup.aliceDid,
        },
      },
      {
        assertion: assert(() => {
          const refused = requests.get()["o-writer"];
          return refused?.status === "refused" &&
            refused.reason === "This user can't add people to the room.";
        }),
      },
      { label: "carol-ready" },
      { await: "bob-done" },
    ],
  };
});

export default multiUserTest({
  setup,
  participants: { alice, bob: { pattern: bob, access: "OWNER" }, carol },
});
