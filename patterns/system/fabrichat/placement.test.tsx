/**
 * A FabriChat room placed in a container: what the placement offers a viewer
 * who can read the room, and a viewer who can't, and what the adapter that
 * renders it shows and re-exports.
 */
import {
  action,
  type AddIntegrity,
  assert,
  type Cell,
  NAME,
  pattern,
  TESTS,
  UI,
  VIEWS,
  Writable,
} from "commonfabric";
import {
  findNodeById,
  propValue,
  readValue,
} from "../../tools/test-support/vnode-helpers.ts";
import type { ParticipantRoster } from "../loom/participants.tsx";
import FabriChatAdapter from "./adapter.tsx";
import FabriChatPlacement, {
  type PlacedRoom,
  type PlacedTallies,
} from "./placement.tsx";
import { FabriChatMessageRow } from "./message-row.tsx";
import {
  type ComposerState,
  type MessageRecord,
  type MessagesValue,
} from "./room-records.tsx";
import { FabriChatRoomCore } from "./room.tsx";
import {
  CHAT_REACT_ACTION,
  CHAT_REACT_SURFACE,
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  type ChatProfile,
} from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];
type RowArg = Parameters<typeof FabriChatMessageRow>[0];
type PlacementArg = Parameters<typeof FabriChatPlacement>[0];
type AdapterArg = Parameters<typeof FabriChatAdapter>[0];

// A labeled stand-in for a viewer's `#profile`.
type TestProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

const sendGesture = {
  surface: CHAT_SEND_SURFACE,
  action: CHAT_SEND_ACTION,
};
const reactGesture = { surface: CHAT_REACT_SURFACE, action: CHAT_REACT_ACTION };

const reactionCount = (messages: Cell<MessagesValue>): number =>
  ((messages.get() as MessageRecord[])[0]?.reactions?.get() ?? []).length;

// How the element `id` under `root` is displayed.
const displayOf = (root: unknown, id: string): unknown =>
  readValue(
    (propValue(findNodeById(root, id), "style") as { display?: unknown })
      ?.display,
  );

// Which of an adapter's two parts it shows: the room, or why there is none.
const shownPart = (root: unknown): string =>
  `room:${displayOf(root, "fabrichat-adapter-room")} ` +
  `unavailable:${displayOf(root, "fabrichat-adapter-unavailable")}`;

const talliesText = (all: readonly PlacedTallies[]): string =>
  all.map((each) =>
    each.tallies.map((tally) => `${tally.emoji}${tally.count}`).join(",")
  ).join(";");

export default pattern(() => {
  const messages = Writable.of<MessagesValue>([] as MessagesValue);
  const aliceProfile = Writable.of<TestProfile>({ name: "Alice" });
  const records = {
    about: { kind: "group" as const, title: "Team" },
    messages,
  };
  const room = FabriChatRoomCore(
    {
      myProfile: aliceProfile,
      roster: Writable.of<ParticipantRoster>({}),
      ...records,
    } as RoomArg,
  );
  const aliceOnFirst = FabriChatMessageRow({
    message: messages.key(0),
    myProfile: aliceProfile,
    inThread: false,
    kind: "group" as const,
    composer: Writable.of<ComposerState>({}),
    // Stand-ins for what the room derives; a row's streams read none of it.
    places: {},
    cannotWrite: false,
    ...records,
  } as RowArg);

  const placement = FabriChatPlacement({ room } as PlacementArg);
  const adapter = FabriChatAdapter({ placement } as AdapterArg);
  // A room the viewer can't read: its link reaches nothing.
  const unreadable = FabriChatPlacement(
    { room: Writable.of<PlacedRoom>({}) } as PlacementArg,
  );
  const unreadableAdapter = FabriChatAdapter(
    { placement: unreadable } as AdapterArg,
  );

  return {
    [TESTS]: [
      {
        assertion: assert(() =>
          placement[VIEWS].chat.state === "member" &&
          placement[VIEWS].chat.about?.title === "Team" &&
          placement[VIEWS].chat.canSend === true
        ),
      },
      {
        action: room.sendMessage,
        event: { type: "click", target: { value: "Hello" } },
        trustedUi: sendGesture,
      },
      {
        action: aliceOnFirst.sendReaction,
        event: { emoji: "🎉" },
        trustedUi: reactGesture,
      },
      {
        assertion: assert(() => placement[VIEWS].chat.messages?.count === 1),
      },
      // Writing in the room lists no one; once Alice joins, she is its one
      // participant, which the placement lists under the room's title.
      {
        assertion: assert(() =>
          placement[NAME] === "Team" &&
          placement[VIEWS].chat.participants.length === 0
        ),
      },
      {
        action: action(() =>
          room.addParticipant.send({ profile: aliceProfile })
        ),
      },
      {
        assertion: assert(() =>
          placement[NAME] === "Team" &&
          placement[VIEWS].chat.participants.length === 1
        ),
      },
      { assertion: assert(() => reactionCount(messages) === 1) },
      {
        assertion: assert(() =>
          placement[VIEWS].chat.reactionTallies.length === 1 &&
          talliesText(placement[VIEWS].chat.reactionTallies) === "🎉1" &&
          placement[VIEWS].chat.reactionTallies[0].tallies[0]?.count === 1
        ),
      },
      // The adapter shows the room's own rendering, and re-exports the
      // placement's data face.
      {
        assertion: assert(() =>
          adapter[VIEWS].chat.state === "member" &&
          adapter[NAME] === "Team" &&
          shownPart(adapter[UI]) === "room:block unavailable:none"
        ),
      },
      // A room the viewer can't read offers nothing of itself.
      {
        assertion: assert(() =>
          unreadable[VIEWS].chat.state === "unavailable" &&
          unreadable[VIEWS].chat.about === undefined &&
          unreadable[VIEWS].chat.canSend === false &&
          unreadable[VIEWS].chat.participants.length === 0 &&
          unreadable[NAME] === "Chat (unavailable)" &&
          unreadableAdapter[NAME] === "Chat (unavailable)" &&
          shownPart(unreadableAdapter[UI]) === "room:none unavailable:block"
        ),
      },
    ],
  };
});
