/**
 * One FabriChat room instance viewed by two people, each in a runtime of
 * their own: what a reader has open in the room is that reader's. A reply one
 * person starts shows its bar to them alone, and so does a reaction picker
 * one person opens on a row, though both read the same row.
 */
import {
  action,
  type AddIntegrity,
  assert,
  multiUserTest,
  pattern,
  TESTS,
  UI,
  Writable,
} from "commonfabric";
import {
  clickInRow,
  findNode,
  hasText,
  innermostNode,
  propValue,
  readValue,
} from "../../tools/test-support/vnode-helpers.ts";
import { type MessagesValue } from "./room-records.tsx";
import { type ChatRoomOutput, FabriChatRoomCore } from "./room.tsx";
import {
  CHAT_REACT_SURFACE,
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  type ChatProfile,
} from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];

// A labeled stand-in for a viewer's `#profile`.
type TestProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

const sendGesture = {
  surface: CHAT_SEND_SURFACE,
  action: CHAT_SEND_ACTION,
};

const typed = (text: string) => ({ type: "click", target: { value: text } });

/** The room's stored records, shared by everyone in the space. */
interface Records {
  messages: Writable<MessagesValue>;
}

/** What every session receives from the setup. */
interface Setup {
  shared: ChatRoomOutput;
  records: Records;
}

/** What `node` has as its display, as its `style` names it. */
const displayOf = (node: unknown): unknown =>
  readValue(
    (propValue(node, "style") as { display?: unknown } | undefined)?.display,
  );

/** The display of the bar under `root` that says what a reply quotes. */
const replyBarDisplay = (root: unknown): unknown =>
  displayOf(
    findNode(
      root,
      (node) =>
        propValue(node, "hidden") === true && hasText(node, "Replying to:"),
    ),
  );

/**
 * The display of the reaction picker in the row under `root` for the message
 * whose text is `text`: the row's hidden reaction surface.
 */
const pickerDisplay = (root: unknown, text: string): unknown =>
  displayOf(
    findNode(
      innermostNode(root, (node) =>
        hasText(node, text) &&
        findNode(node, isHiddenReactSurface) !== undefined),
      isHiddenReactSurface,
    ),
  );

/** Whether `node` is a row's reaction picker, which starts out hidden. */
const isHiddenReactSurface = (node: unknown): boolean =>
  propValue(node, "hidden") === true &&
  propValue(node, "data-ui-pattern") === CHAT_REACT_SURFACE;

// One room instance over the records, which both people view. It has no
// viewer's profile, and what a reader has open needs none; each person sends
// through a core of their own over the same records.
export const setup = pattern(() => {
  const records = {
    messages: Writable.of<MessagesValue>([] as MessagesValue),
  };
  return {
    shared: FabriChatRoomCore(
      {
        myProfile: undefined,
        about: { kind: "group" as const },
        ...records,
      } as RoomArg,
    ),
    records,
  };
});

export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<TestProfile>({ name: "Alice" });
  const room = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const },
    messages: setup.records.messages,
  } as RoomArg);

  return {
    [TESTS]: [
      {
        action: room.composerSend,
        event: typed("Hello"),
        trustedUi: sendGesture,
      },
      {
        assertion: assert(() =>
          replyBarDisplay(setup.shared[UI]) === "none" &&
          pickerDisplay(setup.shared[UI], "Hello") === "none"
        ),
      },
      // Alice starts a reply to the message.
      { action: action(() => clickInRow(setup.shared[UI], "Hello", "Reply")) },
      {
        assertion: assert(() =>
          replyBarDisplay(setup.shared[UI]) === "flex" &&
          hasText(setup.shared[UI], "Replying to: Hello")
        ),
      },
      { label: "alice-replying" },
      { await: "bob-picking" },
      // The picker Bob opened on the row is closed for Alice, and the reply
      // she started still shows its bar to her.
      {
        assertion: assert(() =>
          pickerDisplay(setup.shared[UI], "Hello") === "none" &&
          replyBarDisplay(setup.shared[UI]) === "flex"
        ),
      },
    ],
  };
});

export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  return {
    [TESTS]: [
      { await: "alice-replying" },
      // The reply Alice started shows Bob no bar.
      {
        assertion: assert(() =>
          hasText(setup.shared[UI], "Hello") &&
          replyBarDisplay(setup.shared[UI]) === "none"
        ),
      },
      // Bob opens the reaction picker on the row.
      { action: action(() => clickInRow(setup.shared[UI], "Hello", "☺+")) },
      {
        assertion: assert(() =>
          pickerDisplay(setup.shared[UI], "Hello") === "flex" &&
          replyBarDisplay(setup.shared[UI]) === "none"
        ),
      },
      { label: "bob-picking" },
    ],
  };
});

export default multiUserTest({ setup, participants: { alice, bob } });
