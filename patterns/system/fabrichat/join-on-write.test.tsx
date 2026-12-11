/**
 * A write in a FabriChat room tells the writer's manager, in a join marked
 * `ifListed`, which brings a room the writer's chats list up to date and makes
 * no other room one of their chats. Each viewer's catalog is confidential, so
 * room writes reach the manager through a separate event. Alice opened the
 * room, so her chats list it: her message brings its activity up to date, and
 * her retitle the title it is listed under, with no request recorded, and a
 * join marked `messageAct` that names a request leaves that title as it is.
 * Bob reached the room by its link, so his chats don't list it: his message,
 * his reaction and his retitle each reach his manager and leave the room
 * unlisted, as does a join marked `messageAct` alone. Once he opens the room
 * and then forgets it, each of them leaves it forgotten.
 */
import {
  action,
  type AddIntegrity,
  assert,
  type Cell,
  computed,
  type Confidential,
  equals,
  handler,
  multiUserTest,
  pattern,
  SELF,
  spaceOf,
  type Stream,
  TESTS,
  Writable,
} from "commonfabric";
import type { ParticipantRoster } from "../loom/participants.tsx";
import {
  readSharedSpaceCatalog,
  type SharedSpaceCatalogStorage,
} from "../shared-space/shared-space-catalog.ts";
import { FabriChatManagerCore, type ManagerStreamEvent } from "./manager.tsx";
import { FabriChatMessageRow } from "./message-row.tsx";
import {
  type ComposerState,
  type JoinRoomRequest,
  type MessagesValue,
  type RoomStreamEvent,
  type SetTitleEvent,
} from "./room-records.tsx";
import {
  type ChatRoomOutput,
  FabriChatRoomCore,
  type RoomManager,
} from "./room.tsx";
import {
  CHAT_REACT_ACTION,
  CHAT_REACT_SURFACE,
  CHAT_RETITLE_ACTION,
  CHAT_RETITLE_SURFACE,
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatProfile,
  type ChatRequestOutcome,
  type ChatRoomLink,
  type TitleRecord,
} from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];
type RowArg = Parameters<typeof FabriChatMessageRow>[0];
type ManagerArg = Parameters<typeof FabriChatManagerCore>[0];

/** The viewer's catalog, whose confidentiality room writes must preserve. */
type PrivateCatalog = Confidential<
  SharedSpaceCatalogStorage,
  readonly ["fabrichat-private-catalog"]
>;

// A stand-in for a person's `#profile`, labeled, as a Fabric profile is,
// because a room's participants link only a document that carries a label.
type TestProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

const sendGesture = { surface: CHAT_SEND_SURFACE, action: CHAT_SEND_ACTION };
const reactGesture = { surface: CHAT_REACT_SURFACE, action: CHAT_REACT_ACTION };
const retitleGesture = {
  surface: CHAT_RETITLE_SURFACE,
  action: CHAT_RETITLE_ACTION,
};

const typed = (text: string) => ({ type: "click", target: { value: text } });

/** A room's records, which every viewer's room over them shares. */
interface Setup {
  messages: Writable<MessagesValue>;
  titles: Writable<TitleRecord[]>;

  /** Those who joined the room. */
  roster: Writable<ParticipantRoster>;
}

export const setup = pattern(() => ({
  messages: Writable.of<MessagesValue>([] as MessagesValue),
  titles: Writable.of<TitleRecord[]>([]),
  roster: Writable.of<ParticipantRoster>({}),
}));

/** What `visitRoom` is bound to. */
interface VisitState {
  /** The manager's `joinRoom`. */
  joinRoom: Stream<ManagerStreamEvent>;

  /** The room. */
  room: Cell<ChatRoomLink>;
}

/** Tells the manager the user joined the room, as a host does on opening it. */
const visitRoom = handler<unknown, VisitState>((_event, { joinRoom, room }) => {
  joinRoom.send({ room });
});

/**
 * Tells the manager of a message the user sent in the room, in a join marked
 * `messageAct` and not `ifListed`, as a client of its own might.
 */
const tellMessage = handler<unknown, VisitState>((
  _event,
  { joinRoom, room },
) => {
  joinRoom.send({ room, messageAct: true });
});

/**
 * Asks the manager, under the request `if-listed`, for a join marked
 * `ifListed`.
 */
const askIfListed = handler<unknown, VisitState>((
  _event,
  { joinRoom, room },
) => {
  joinRoom.send({ room, ifListed: true, requestId: "if-listed" });
});

/**
 * Asks the manager, under the request `message-act`, for a join marked
 * `messageAct`.
 */
const askMessageAct = handler<unknown, VisitState>((
  _event,
  { joinRoom, room },
) => {
  joinRoom.send({ room, messageAct: true, requestId: "message-act" });
});

/** What `forgetRoom` is bound to. */
interface ForgetState {
  /** The manager's catalog. */
  catalog: Writable<SharedSpaceCatalogStorage>;

  /** The room. */
  room: Cell<ChatRoomLink>;

  /** The manager's `forget`. */
  forget: Stream<ManagerStreamEvent>;
}

/** Forgets the room, at the revision its catalog entry holds. */
const forgetRoom = handler<unknown, ForgetState>((
  _event,
  { catalog, room, forget },
) => {
  forget.send({
    room,
    revision: readSharedSpaceCatalog(catalog).entries[spaceOf(room) ?? ""]
      ?.revision,
  });
});

/** A viewer's own result, as the link a manager names the room by. */
function roomLinkOf(room: unknown): Cell<ChatRoomLink>;
function roomLinkOf(room: unknown): unknown {
  return room;
}

/** What `countJoins` is bound to. */
interface CountJoinsState {
  /** How many joins the room has sent. */
  joins: Writable<number>;

  /** The manager's `joinRoom`, which each join is handed on to. */
  joinRoom: Stream<ManagerStreamEvent>;
}

/** Counts a join the room sends, and hands it on to the manager. */
const countJoins = handler<JoinRoomRequest, CountJoinsState>((
  event,
  { joins, joinRoom },
) => {
  joins.set(joins.get() + 1);
  joinRoom.send(event);
});

/** What a viewer of the room needs. */
interface ViewerInput {
  setup: Setup;

  /** The viewer's profile. */
  profile: Writable<TestProfile>;
}

/** What a viewer of the room does, and what their manager holds. */
interface ViewerOutput {
  /** The room's `about`, which the manager reads the room's title from. */
  about: ChatRoomOutput["about"];

  /** Sends a message as the viewer. */
  sendMessage: Stream<RoomStreamEvent>;

  /** Adds the viewer's reaction to the room's first message. */
  reactToFirst: Stream<RoomStreamEvent>;

  /** Retitles the room as the viewer. */
  setTitle: Stream<SetTitleEvent>;

  /** Tells the viewer's manager they joined the room, as opening it does. */
  visit: Stream<unknown>;

  /** Has the viewer's manager forget the room. */
  forget: Stream<unknown>;

  /** Tells the viewer's manager of a message, marking it `messageAct` alone. */
  tellMessage: Stream<unknown>;

  /** Asks the viewer's manager for a join marked `ifListed`, as a request. */
  askIfListed: Stream<unknown>;

  /** The status of the viewer's manager's outcome for that request. */
  ifListedStatus?: string;

  /** Asks the viewer's manager for a join marked `messageAct`, as a request. */
  askMessageAct: Stream<unknown>;

  /** The status of the viewer's manager's outcome for that request. */
  messageActStatus?: string;

  /** How many requests the viewer's manager has recorded. */
  requestCount: number;

  /** How many joins the room has sent the viewer's manager. */
  joinCount: number;

  /** The state of the room's entry in the viewer's catalog. */
  entryState?: string;

  /** The title the room's entry in the viewer's catalog holds. */
  entryTitle?: string;

  /** The room's entry in the viewer's `rooms`. */
  listed?: ChatIndexEntry;
}

/**
 * A viewer of the group room, with a manager of their own. The room names
 * itself to that manager by the viewer's own result, as `FabriChatRoom` does,
 * and the viewer reacts from the row of the room's first message.
 */
const Viewer = pattern<ViewerInput, ViewerOutput>((input) => {
  const { setup, profile } = input;
  const catalog = Writable.of<PrivateCatalog>({
    entries: {},
    offers: {},
  });
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const manager = FabriChatManagerCore({
    myProfile: profile,
    sessionProfile: profile,
    sharedSpaceCatalog: catalog,
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: Writable.of<ChatManagerNotice[]>([]),
  } as ManagerArg);
  const self = roomLinkOf(input[SELF]);
  const joins = Writable.of<number>(0);
  const counted = countJoins({ joins, joinRoom: manager.joinRoom });
  const room = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const, title: "Team" },
    messages: setup.messages,
    titles: setup.titles,
    roster: setup.roster,
    self,
    manager: {
      offerRoom: manager.offerRoom,
      requests: manager.requests,
      people: manager.people,
      joinRoom: counted,
    } as RoomManager,
  } as RoomArg);
  const first = FabriChatMessageRow({
    message: setup.messages.key(0),
    myProfile: profile,
    inThread: false,
    kind: "group" as const,
    composer: Writable.of<ComposerState>({}),
    // Stand-ins for what the room derives; a row's streams read none of it.
    places: {},
    cannotWrite: false,
    messages: setup.messages,
    canJoin: true,
    manager: { joinRoom: counted },
    self,
  } as RowArg);
  const entry = computed(() =>
    readSharedSpaceCatalog(catalog).entries[spaceOf(self) ?? ""]
  );

  return {
    about: room.about,
    sendMessage: room.sendMessage,
    reactToFirst: first.sendReaction,
    setTitle: room.setTitle,
    visit: visitRoom({ joinRoom: manager.joinRoom, room: self }),
    forget: forgetRoom({ catalog, room: self, forget: manager.forget }),
    tellMessage: tellMessage({ joinRoom: manager.joinRoom, room: self }),
    askIfListed: askIfListed({ joinRoom: manager.joinRoom, room: self }),
    ifListedStatus: computed(() => requests.get()?.["if-listed"]?.status),
    askMessageAct: askMessageAct({ joinRoom: manager.joinRoom, room: self }),
    messageActStatus: computed(() => requests.get()?.["message-act"]?.status),
    requestCount: computed(() => Object.keys(requests.get() ?? {}).length),
    joinCount: computed(() => joins.get()),
    entryState: computed(() => entry?.state),
    entryTitle: computed(() => entry?.title),
    listed: computed(() =>
      manager.rooms.find((known) => equals(known.room, self))
    ),
  };
});

// Opened the room, so her chats list it, and her writes bring it up to date.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const viewer = Viewer({
    setup,
    profile: Writable.of<TestProfile>({ name: "Alice" }),
  });

  return {
    [TESTS]: [
      { action: viewer.visit, event: {} },
      {
        assertion: assert(() =>
          viewer.entryState === "saved" &&
          viewer.listed !== undefined &&
          (viewer.listed.activity?.count ?? 0) === 0 &&
          viewer.requestCount === 1
        ),
      },
      {
        action: viewer.sendMessage,
        event: typed("Hello"),
        trustedUi: sendGesture,
      },
      {
        action: viewer.reactToFirst,
        event: { emoji: "🎉" },
        trustedUi: reactGesture,
      },
      // The message carried where the conversation stands to her manager,
      // which recorded no request for either write.
      {
        assertion: assert(() =>
          setup.messages.get().length === 1 &&
          (setup.messages.key(0).get()?.reactions?.get() ?? []).length === 1 &&
          viewer.joinCount === 2 &&
          viewer.listed?.activity?.count === 1 &&
          viewer.requestCount === 1 &&
          viewer.entryState === "saved"
        ),
      },
      // Her retitle brings the title her chats list the room under along.
      {
        action: viewer.setTitle,
        event: { requestId: "t-alice", title: "Weekend plans" },
        trustedUi: retitleGesture,
      },
      {
        assertion: assert(() =>
          viewer.about.title === "Weekend plans" &&
          viewer.joinCount === 3 &&
          viewer.entryTitle === "Weekend plans" &&
          viewer.listed?.title === "Weekend plans" &&
          viewer.requestCount === 1 &&
          viewer.entryState === "saved"
        ),
      },
      { label: "alice-wrote" },
      { await: "bob-done" },
      // A join marked `messageAct` that names a request only brings the
      // listed room up to date too: it is done, and leaves the title her
      // chats list the room under as it is, though Bob has retitled it since.
      { action: viewer.askMessageAct, event: {} },
      {
        assertion: assert(() =>
          viewer.messageActStatus === "done" &&
          viewer.about.title === "Bob's plans, take two" &&
          viewer.entryTitle === "Weekend plans" &&
          viewer.listed?.title === "Weekend plans" &&
          viewer.entryState === "saved"
        ),
      },
    ],
  };
});

// Reached the room by its link; his writes list it nowhere.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const viewer = Viewer({
    setup,
    profile: Writable.of<TestProfile>({ name: "Bob" }),
  });
  // How many requests his manager had recorded once he forgot the room.
  const forgottenRequests = Writable.of<number>(-1);
  const action_note_requests = action(() =>
    forgottenRequests.set(viewer.requestCount)
  );

  return {
    [TESTS]: [
      { await: "alice-wrote" },
      { assertion: assert(() => viewer.entryState === undefined) },
      // A join marked `messageAct` alone is one a write sends too.
      { action: viewer.tellMessage, event: {} },
      {
        assertion: assert(() =>
          viewer.entryState === undefined && viewer.requestCount === 0
        ),
      },
      // A message, a reaction and a retitle each reach his manager, which
      // leaves the room unlisted and records no request.
      {
        action: viewer.sendMessage,
        event: typed("Hi, I followed the link"),
        trustedUi: sendGesture,
      },
      {
        action: viewer.reactToFirst,
        event: { emoji: "👍" },
        trustedUi: reactGesture,
      },
      {
        action: viewer.setTitle,
        event: { requestId: "t-bob", title: "Bob's plans" },
        trustedUi: retitleGesture,
      },
      {
        assertion: assert(() =>
          setup.messages.get().length === 2 &&
          viewer.about.title === "Bob's plans" &&
          viewer.joinCount === 3 &&
          viewer.entryState === undefined &&
          viewer.listed === undefined &&
          viewer.requestCount === 0
        ),
      },
      // Once he opens the room and then forgets it, his writes leave it
      // forgotten, under the title it had when he forgot it.
      { action: viewer.visit, event: {} },
      {
        assertion: assert(() =>
          viewer.entryState === "saved" &&
          viewer.entryTitle === "Bob's plans"
        ),
      },
      { action: viewer.forget, event: {} },
      {
        assertion: assert(() =>
          viewer.entryState === "archived" && viewer.listed === undefined
        ),
      },
      { action: action_note_requests },
      {
        action: viewer.sendMessage,
        event: typed("Back again"),
        trustedUi: sendGesture,
      },
      {
        action: viewer.reactToFirst,
        event: { emoji: "👀" },
        trustedUi: reactGesture,
      },
      {
        action: viewer.setTitle,
        event: { requestId: "t-bob-2", title: "Bob's plans, take two" },
        trustedUi: retitleGesture,
      },
      {
        assertion: assert(() =>
          setup.messages.get().length === 3 &&
          viewer.about.title === "Bob's plans, take two" &&
          viewer.joinCount === 6 &&
          viewer.entryState === "archived" &&
          viewer.entryTitle === "Bob's plans" &&
          viewer.listed === undefined &&
          forgottenRequests.get() > 0 &&
          viewer.requestCount === forgottenRequests.get()
        ),
      },
      // Such a join asked for as a request is recorded refused.
      { action: viewer.askIfListed, event: {} },
      {
        assertion: assert(() =>
          viewer.ifListedStatus === "refused" &&
          viewer.entryState === "archived"
        ),
      },
      { label: "bob-done" },
    ],
  };
});

export default multiUserTest({ setup, participants: { alice, bob } });
