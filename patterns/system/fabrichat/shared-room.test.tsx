/**
 * One room instance read by two people, whose reader's profile is a per-user
 * cell as the `#profile` wish's is. Each person's rendering shows their own
 * controls, open editor and removable reaction, and the rendered control that
 * removes a reaction removes the clicking person's own and no one else's.
 */
import {
  action,
  assert,
  computed,
  multiUserTest,
  pattern,
  type Stream,
  TESTS,
  UI,
  Writable,
} from "commonfabric";
import {
  buttonInRow,
  clickInRow,
  findNodeByProp,
  hasText,
  innermostNode,
  propValue,
  readValue,
} from "../../tools/test-support/vnode-helpers.ts";
import { type MessageRecord, type MessagesCell } from "./room-records.tsx";
import {
  profileGesture,
  testRoomProfile,
  testRoomStorage,
} from "./room-test-fixture.ts";
import { FabriChatRoomCore, type FabriChatRoomCoreOutput } from "./room.tsx";
import { CHAT_EDIT_SURFACE, type ProfileCell } from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];
type Core = FabriChatRoomCoreOutput;

interface ProfileFixture {
  profile: ProfileCell;
  initialize: Stream<void>;
}

interface Setup {
  records: { messages: MessagesCell };
  mine: Writable<{ profile?: ProfileCell }>;
  aliceP: ProfileFixture;
  bobP: ProfileFixture;
  shared: Core;
}

const sendGesture = { surface: "ChatSendSurface", action: "ChatSend" };
const reactGesture = { surface: "ChatReactSurface", action: "ChatReact" };
const unreactGesture = { surface: "ChatReactSurface", action: "ChatUnreact" };
const typed = (text: string) => ({ type: "click", target: { value: text } });

/** A message of the room's records, as an event names it. */
function messageOf(cell: unknown): Writable<MessageRecord>;
function messageOf(cell: unknown): unknown {
  return cell;
}

/** The stream a rendered control sends its click to. */
function streamOf(value: unknown): Stream<{ type?: string }>;
function streamOf(value: unknown): unknown {
  return value;
}

const displayOf = (node: unknown): unknown =>
  readValue(
    (propValue(node, "style") as { display?: unknown } | undefined)?.display,
  );
const controlDisplay = (root: unknown, text: string, label: string): unknown =>
  displayOf(buttonInRow(root, text, label));
const removalDisplay = (root: unknown, text: string): unknown =>
  displayOf(
    findNodeByProp(
      innermostNode(root, (node) =>
        hasText(node, text) &&
        findNodeByProp(node, "aria-label", "Remove my reaction") !==
          undefined),
      "aria-label",
      "Remove my reaction",
    ),
  );
const editorDisplay = (root: unknown, text: string): unknown =>
  displayOf(
    findNodeByProp(
      innermostNode(root, (node) =>
        hasText(node, text) &&
        findNodeByProp(node, "data-ui-pattern", CHAT_EDIT_SURFACE) !==
          undefined),
      "data-ui-pattern",
      CHAT_EDIT_SURFACE,
    ),
  );

/** How many reactions the room's second message holds; none before it is sent. */
const reactionCount = (messages: MessagesCell): number =>
  messages.key(1).get()?.reactions?.get().length ?? 0;

export const setup = pattern<Record<string, never>, Setup>(() => {
  const records = testRoomStorage({});
  const mine = new Writable.perUser<{ profile?: ProfileCell }>({});
  return {
    records,
    mine,
    aliceP: testRoomProfile({}),
    bobP: testRoomProfile({}),
    shared: FabriChatRoomCore(
      {
        myProfile: mine.key("profile"),
        about: { kind: "group" as const },
        messages: records.messages,
      } as RoomArg,
    ),
  };
});

export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const messages = setup.records.messages;
  const shared = setup.shared;
  const unreact = computed(() =>
    streamOf(propValue(
      findNodeByProp(
        innermostNode(shared[UI], (node) =>
          hasText(node, "B1") &&
          findNodeByProp(node, "aria-label", "Remove my reaction") !==
            undefined),
        "aria-label",
        "Remove my reaction",
      ),
      "onClick",
    ))
  );
  return {
    [TESTS]: [
      { action: setup.aliceP.initialize, trustedUi: profileGesture },
      {
        action: action(() =>
          setup.mine.key("profile").set(setup.aliceP.profile)
        ),
      },
      {
        action: shared.composerSend,
        event: typed("A1"),
        trustedUi: sendGesture,
      },
      { label: "alice-sent" },
      { await: "bob-sent" },
      {
        assertion: assert(() =>
          controlDisplay(shared[UI], "A1", "Edit") === "inline-flex"
        ),
      },
      {
        assertion: assert(() =>
          controlDisplay(shared[UI], "B1", "Edit") === "none"
        ),
      },
      {
        assertion: assert(() =>
          controlDisplay(shared[UI], "A1", "Delete") === "inline-flex" &&
          controlDisplay(shared[UI], "B1", "Delete") === "none"
        ),
      },
      {
        action: shared.sendReaction,
        event: { message: messageOf(messages.key(1)), emoji: "👍" },
        trustedUi: reactGesture,
      },
      {
        assertion: assert(() =>
          removalDisplay(shared[UI], "B1") === "inline-flex"
        ),
      },
      { action: action(() => clickInRow(shared[UI], "A1", "Edit")) },
      { assertion: assert(() => editorDisplay(shared[UI], "A1") === "block") },
      { label: "alice-reacted" },
      { await: "bob-reacted" },
      {
        assertion: assert(() =>
          reactionCount(messages) === 2 &&
          removalDisplay(shared[UI], "B1") === "inline-flex" &&
          editorDisplay(shared[UI], "A1") === "block"
        ),
      },
      // Alice's unreact by emoji, as the rendered control is bound.
      { action: unreact, event: {}, trustedUi: unreactGesture },
      {
        assertion: assert(() => reactionCount(messages) === 1),
      },
      {
        assertion: assert(() => removalDisplay(shared[UI], "B1") === "none"),
      },
      // A second unreact by emoji removes nothing of Bob's.
      { action: unreact, event: {}, trustedUi: unreactGesture },
      {
        assertion: assert(() => reactionCount(messages) === 1),
      },
      { label: "alice-unreacted" },
      { await: "bob-checked" },
    ],
  };
});

export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const messages = setup.records.messages;
  const shared = setup.shared;
  return {
    [TESTS]: [
      { action: setup.bobP.initialize, trustedUi: profileGesture },
      {
        action: action(() => setup.mine.key("profile").set(setup.bobP.profile)),
      },
      { await: "alice-sent" },
      {
        action: shared.composerSend,
        event: typed("B1"),
        trustedUi: sendGesture,
      },
      { label: "bob-sent" },
      {
        assertion: assert(() =>
          controlDisplay(shared[UI], "B1", "Edit") === "inline-flex"
        ),
      },
      {
        assertion: assert(() =>
          controlDisplay(shared[UI], "A1", "Edit") === "none"
        ),
      },
      { await: "alice-reacted" },
      // Alice's reaction and open editor are not Bob's.
      {
        assertion: assert(() =>
          reactionCount(messages) === 1 &&
          removalDisplay(shared[UI], "B1") === "none"
        ),
      },
      { assertion: assert(() => editorDisplay(shared[UI], "A1") === "none") },
      {
        action: shared.sendReaction,
        event: { message: messageOf(messages.key(1)), emoji: "👍" },
        trustedUi: reactGesture,
      },
      {
        assertion: assert(() =>
          removalDisplay(shared[UI], "B1") === "inline-flex"
        ),
      },
      { label: "bob-reacted" },
      { await: "alice-unreacted" },
      {
        assertion: assert(() =>
          reactionCount(messages) === 1 &&
          removalDisplay(shared[UI], "B1") === "inline-flex"
        ),
      },
      { label: "bob-checked" },
    ],
  };
});

export default multiUserTest({ setup, participants: { alice, bob } });
