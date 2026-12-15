/**
 * A FabriChat manager's list and catalog following a retitle of a room it
 * created. The room's entry in `rooms` holds the title as the manager last
 * read it, and the rendered list labels the room with it, for a group room and
 * for a direct room, which the list otherwise labels with whom it is with.
 * The entry and the catalog hold the new title once the manager next hears of
 * the room, as from a client's `joinRoom` when the person opens it, or from
 * a join the person asks for, with the entry's revision as it was. The direct
 * room is with Bob, whose own profile, written here, the start names.
 */
import {
  action,
  type AddIntegrity,
  assert,
  type Cell,
  equals,
  multiUserTest,
  pattern,
  spaceOf,
  type Stream,
  TESTS,
  UI,
  Writable,
} from "commonfabric";
import {
  readSharedSpaceCatalog,
  type SharedSpaceCatalogStorage,
  type SharedSpaceEntry,
} from "../shared-space/shared-space-catalog.ts";
import { shortDid } from "../social-space/short-did.ts";
import {
  findNode,
  propsOf,
  readValue,
} from "../../tools/test-support/vnode-helpers.ts";
import { FabriChatManagerCore } from "./manager.tsx";
import { type SetTitleEvent } from "./room-records.tsx";
import {
  introduce,
  type MaybeDID,
  namesProfile,
  profileGesture,
  type ProfileHolder,
  profileOf,
  testRoomProfile,
} from "./room-test-fixture.ts";
import {
  CHAT_RETITLE_ACTION,
  CHAT_RETITLE_SURFACE,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatProfile,
  type ChatRequestOutcome,
  type ChatRoomLink,
} from "./schemas.tsx";

type ManagerArg = Parameters<typeof FabriChatManagerCore>[0];

// A stand-in for this user's `#profile`, labeled, as a Fabric profile is,
// because a room's participants link only a document that carries a label.
type TestProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

const startGesture = { surface: CHAT_START_SURFACE, action: CHAT_START_ACTION };
const retitleGesture = {
  surface: CHAT_RETITLE_SURFACE,
  action: CHAT_RETITLE_ACTION,
};

/** What every session receives from the setup. */
interface Setup {
  /** Bob's principal, as his own run of a handler finds it. */
  bobDid: Writable<MaybeDID>;

  /** Bob's own profile, once he has written it. */
  bobProfile: Writable<ProfileHolder>;
}

export const setup = pattern(() => ({
  bobDid: Writable.of<MaybeDID>(""),
  bobProfile: Writable.of<ProfileHolder>({}),
}));

/** The rooms the manager created, held apart from its list. */
interface HeldRooms {
  group?: Cell<ChatRoomLink>;
  direct?: Cell<ChatRoomLink>;
}

/**
 * A held room's `setTitle`, which a step sends to through the link the room
 * is held by.
 */
function setTitleOf(stream: unknown): Stream<SetTitleEvent>;
function setTitleOf(stream: unknown): unknown {
  return stream;
}

// The cell the first `cf-cell-link` labeled `label` under `root` links: a
// listed room's, labeled as its entry is.
const cellLinked = (root: unknown, label: string): object | undefined =>
  propsOf(
    findNode(
      root,
      (node) =>
        readValue((node as { name?: unknown })?.name) === "cf-cell-link" &&
        readValue(propsOf(node)?.label) === label,
    ),
  )?.$cell as object | undefined;

/** The listed room `held` names, by its entry in `rooms`. */
const listed = (
  rooms: readonly ChatIndexEntry[],
  held: Cell<ChatRoomLink> | undefined,
): ChatIndexEntry | undefined =>
  held === undefined
    ? undefined
    : rooms.find((entry) => equals(entry.room, held));

/** The entry `catalog` holds for the space `room` lives in. */
const catalogEntryOf = (
  catalog: Writable<SharedSpaceCatalogStorage>,
  room: Cell<ChatRoomLink> | undefined,
): SharedSpaceEntry | undefined =>
  readSharedSpaceCatalog(catalog).entries[spaceOf(room) ?? ""];

// Creates a group room and a direct room with Bob, and retitles each.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<TestProfile>({ name: "Tester" });
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const catalog = Writable.of<SharedSpaceCatalogStorage>({
    entries: {},
    offers: {},
  });
  const manager = FabriChatManagerCore({
    sessionProfile: profile,
    sharedSpaceCatalog: catalog,
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const held = Writable.of<HeldRooms>({});
  const action_hold_rooms = action(() => {
    held.key("group").set(
      requests.key("g-1").key("entry").key("room").resolveAsCell(),
    );
    held.key("direct").set(
      requests.key("d-1").key("entry").key("room").resolveAsCell(),
    );
  });
  // Each entry's revision before the retitles, which they leave as is.
  const revisions = Writable.of<{
    group?: string | undefined;
    direct?: string | undefined;
  }>({});
  const action_note_revisions = action(() =>
    revisions.set({
      group: catalogEntryOf(catalog, held.key("group").get())?.revision,
      direct: catalogEntryOf(catalog, held.key("direct").get())?.revision,
    })
  );
  // What a client sends when the person opens each room.
  const action_open_rooms = action(() => {
    manager.joinRoom.send({ room: held.key("group").resolveAsCell() });
    manager.joinRoom.send({ room: held.key("direct").resolveAsCell() });
  });

  // A join the person asks for, which records its outcome.
  const action_join_group = action(() =>
    manager.joinRoom.send({
      requestId: "j-group",
      room: held.key("group").resolveAsCell(),
    })
  );

  return {
    [TESTS]: [
      { await: "bob-ready" },
      {
        action: manager.createGroup,
        event: { requestId: "g-1", title: "Team", members: [] },
        trustedUi: startGesture,
      },
      {
        action: manager.openDirect,
        event: {
          requestId: "d-1",
          counterpart: setup.bobDid,
          profile: profileOf(setup.bobProfile.key("profile")),
        },
        trustedUi: startGesture,
      },
      { action: action_hold_rooms },
      // Before any retitle, the list labels the group room with the title it
      // was created with, and the direct room with whom it is with.
      {
        assertion: assert(() =>
          manager.rooms.length === 2 &&
          listed(manager.rooms, held.key("group").get())?.title === "Team" &&
          listed(manager.rooms, held.key("direct").get())?.title ===
            undefined &&
          equals(cellLinked(manager[UI], "Team"), held.key("group")) &&
          equals(
            cellLinked(manager[UI], `With ${shortDid(setup.bobDid.get())}`),
            held.key("direct"),
          ) &&
          namesProfile(
            listed(manager.rooms, held.key("direct").get()),
            setup.bobProfile,
          ) &&
          catalogEntryOf(catalog, held.key("group").get())?.title === "Team" &&
          catalogEntryOf(catalog, held.key("direct").get())?.title === undefined
        ),
      },
      { action: action_note_revisions },
      // A member retitles each room, through the room itself.
      {
        action: setTitleOf(held.key("group").key("setTitle")),
        event: { requestId: "t-group", title: "Weekend plans" },
        trustedUi: retitleGesture,
      },
      {
        action: setTitleOf(held.key("direct").key("setTitle")),
        event: { requestId: "t-direct", title: "Bob and me" },
        trustedUi: retitleGesture,
      },
      // Opening each room brings the title its entry and its catalog entry
      // hold up to the room's, and the list labels each room with it, and
      // leaves the entry's revision and membership as they were.
      { action: action_open_rooms },
      {
        assertion: assert(() =>
          listed(manager.rooms, held.key("group").get())?.title ===
            "Weekend plans" &&
          listed(manager.rooms, held.key("direct").get())?.title ===
            "Bob and me" &&
          equals(cellLinked(manager[UI], "Weekend plans"), held.key("group")) &&
          equals(cellLinked(manager[UI], "Bob and me"), held.key("direct")) &&
          cellLinked(manager[UI], "Team") === undefined &&
          cellLinked(manager[UI], `With ${shortDid(setup.bobDid.get())}`) ===
            undefined
        ),
      },
      {
        assertion: assert(() => {
          const group = catalogEntryOf(catalog, held.key("group").get());
          const direct = catalogEntryOf(catalog, held.key("direct").get());
          return group?.title === "Weekend plans" &&
            direct?.title === "Bob and me" &&
            revisions.get().group !== undefined &&
            group?.revision === revisions.get().group &&
            direct?.revision === revisions.get().direct &&
            group?.state === "saved" && direct?.state === "saved";
        }),
      },
      // A join the person asks for brings the entry's title up to the room's
      // too, after another retitle.
      {
        action: setTitleOf(held.key("group").key("setTitle")),
        event: { requestId: "t-group-again", title: "Saturday plans" },
        trustedUi: retitleGesture,
      },
      { action: action_join_group },
      {
        assertion: assert(() =>
          requests.get()["j-group"]?.status === "done" &&
          listed(manager.rooms, held.key("group").get())?.title ===
            "Saturday plans" &&
          catalogEntryOf(catalog, held.key("group").get())?.title ===
            "Saturday plans"
        ),
      },
    ],
  };
});

// Writes his profile, and hands it over with his principal.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const own = testRoomProfile({});
  const action_hand_profile = action(() =>
    setup.bobProfile.key("profile").set(profileOf(own.profile))
  );

  return {
    [TESTS]: [
      { action: own.initialize, event: {}, trustedUi: profileGesture },
      { action: introduce({ me: setup.bobDid }), event: {} },
      { action: action_hand_profile },
      { label: "bob-ready" },
    ],
  };
});

export default multiUserTest({ setup, participants: { alice, bob } });
