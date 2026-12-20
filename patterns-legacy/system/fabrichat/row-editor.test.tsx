/**
 * A FabriChat room's message rows each hold their reader's editor, and a
 * reader has one open at a time: opening the editor of one message closes the
 * one open in another row, a second row of the same message included, and an
 * edit of a message closes its editor, whether the edit arrives on the row's
 * own stream or on the room's. An edit of another message on a row's stream
 * leaves the row's editor open.
 */
import { action, assert, pattern, TESTS, UI, Writable } from "commonfabric";
import {
  clickInRow,
  findNodeByProp,
  hasText,
  innermostNode,
  propValue,
  readValue,
} from "../../tools/test-support/vnode-helpers.ts";
import { FabriChatMessageRow } from "./message-row.tsx";
import {
  type ComposerState,
  type MessageRecord,
  type MessagesValue,
  type OpenEditor,
} from "./room-records.tsx";
import { FabriChatRoomCore } from "./room.tsx";
import { profileGesture, testRoomProfile } from "./room-test-fixture.ts";
import {
  CHAT_EDIT_ACTION,
  CHAT_EDIT_SURFACE,
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
} from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];
type RowArg = Parameters<typeof FabriChatMessageRow>[0];

const sendGesture = { surface: CHAT_SEND_SURFACE, action: CHAT_SEND_ACTION };
const editGesture = { surface: CHAT_EDIT_SURFACE, action: CHAT_EDIT_ACTION };

const typed = (text: string) => ({ type: "click", target: { value: text } });

/** A message of the room's records, as an event names it. */
function messageOf(cell: unknown): Writable<MessageRecord>;
function messageOf(cell: unknown): unknown {
  return cell;
}

/**
 * The display of the editor in the row under `root` for the message whose
 * text is `text`.
 */
const editorDisplay = (root: unknown, text: string): unknown =>
  readValue(
    (propValue(
      findNodeByProp(
        innermostNode(root, (node) =>
          hasText(node, text) &&
          findNodeByProp(node, "data-ui-pattern", CHAT_EDIT_SURFACE) !==
            undefined),
        "data-ui-pattern",
        CHAT_EDIT_SURFACE,
      ),
      "style",
    ) as { display?: unknown } | undefined)?.display,
  );

export default pattern(() => {
  const messages = Writable.of<MessagesValue>([] as MessagesValue);
  const ownProfile = testRoomProfile({});
  const room = FabriChatRoomCore({
    myProfile: ownProfile.profile,
    about: { kind: "group" as const },
    messages,
  } as RoomArg);
  // A row built outside the room's list, given what the room knows of its
  // reader, as the room gives its own rows.
  const onThird = FabriChatMessageRow({
    message: messages.key(2),
    myProfile: ownProfile.profile,
    inThread: false,
    kind: "group" as const,
    composer: Writable.of<ComposerState>({}),
    places: {},
    cannotWrite: false,
    viewer: room.rowViewer,
    messages,
  } as RowArg);

  // Two rows of one message that share their reader's open editor, as the
  // main list and the thread panel show a thread's root.
  const openEditor = Writable.of<OpenEditor | undefined>(undefined);
  const inList = FabriChatMessageRow({
    message: messages.key(0),
    myProfile: ownProfile.profile,
    inThread: false,
    kind: "group" as const,
    composer: Writable.of<ComposerState>({}),
    places: {},
    cannotWrite: false,
    viewer: room.rowViewer,
    openEditor,
    messages,
  } as RowArg);
  const inPanel = FabriChatMessageRow({
    message: messages.key(0),
    myProfile: ownProfile.profile,
    inThread: true,
    kind: "group" as const,
    composer: Writable.of<ComposerState>({}),
    places: {},
    cannotWrite: false,
    viewer: room.rowViewer,
    openEditor,
    messages,
  } as RowArg);

  return {
    [TESTS]: [
      { action: ownProfile.initialize, trustedUi: profileGesture },
      {
        action: room.composerSend,
        event: typed("First"),
        trustedUi: sendGesture,
      },
      {
        action: room.composerSend,
        event: typed("Second"),
        trustedUi: sendGesture,
      },
      {
        action: room.composerSend,
        event: typed("Third"),
        trustedUi: sendGesture,
      },
      {
        assertion: assert(() =>
          editorDisplay(room[UI], "First") === "none" &&
          editorDisplay(room[UI], "Second") === "none"
        ),
      },
      { action: action(() => clickInRow(room[UI], "First", "Edit")) },
      {
        assertion: assert(() =>
          editorDisplay(room[UI], "First") === "block" &&
          editorDisplay(room[UI], "Second") === "none"
        ),
      },
      // Opening the second message's editor closes the first's.
      { action: action(() => clickInRow(room[UI], "Second", "Edit")) },
      {
        assertion: assert(() =>
          editorDisplay(room[UI], "First") === "none" &&
          editorDisplay(room[UI], "Second") === "block"
        ),
      },
      // An edit of the message on the room's own stream closes its editor.
      {
        action: room.editMessage,
        event: {
          message: messageOf(messages.key(1)),
          target: { value: "Second, edited" },
        },
        trustedUi: editGesture,
      },
      {
        assertion: assert(() =>
          editorDisplay(room[UI], "Second, edited") === "none"
        ),
      },
      // A row's own edit closes the row's editor.
      { action: action(() => clickInRow(onThird[UI], "Third", "Edit")) },
      {
        assertion: assert(() =>
          editorDisplay(onThird[UI], "Third") === "block"
        ),
      },
      {
        action: onThird.editMessage,
        event: typed("Third, edited"),
        trustedUi: editGesture,
      },
      {
        assertion: assert(() =>
          editorDisplay(onThird[UI], "Third, edited") === "none"
        ),
      },
      // An edit of another message on a row's stream edits that message and
      // leaves the row's editor open; one naming the row's message closes it.
      { action: action(() => clickInRow(onThird[UI], "Third", "Edit")) },
      {
        action: onThird.editMessage,
        event: {
          message: messageOf(messages.key(1)),
          target: { value: "Second, edited again" },
        },
        trustedUi: editGesture,
      },
      {
        assertion: assert(() =>
          editorDisplay(room[UI], "Second, edited again") === "none" &&
          editorDisplay(onThird[UI], "Third, edited") === "block"
        ),
      },
      {
        action: onThird.editMessage,
        event: {
          message: messageOf(messages.key(2)),
          target: { value: "Third, edited twice" },
        },
        trustedUi: editGesture,
      },
      {
        assertion: assert(() =>
          editorDisplay(onThird[UI], "Third, edited twice") === "none"
        ),
      },
      // Cancel closes an open editor and changes nothing.
      { action: action(() => clickInRow(room[UI], "First", "Edit")) },
      { assertion: assert(() => editorDisplay(room[UI], "First") === "block") },
      { action: action(() => clickInRow(room[UI], "First", "Cancel")) },
      { assertion: assert(() => editorDisplay(room[UI], "First") === "none") },
      // Opening a message's editor in one of its two rows closes the one open
      // in the other.
      { action: action(() => clickInRow(inList[UI], "First", "Edit")) },
      {
        assertion: assert(() =>
          editorDisplay(inList[UI], "First") === "block" &&
          editorDisplay(inPanel[UI], "First") === "none"
        ),
      },
      { action: action(() => clickInRow(inPanel[UI], "First", "Edit")) },
      {
        assertion: assert(() =>
          editorDisplay(inList[UI], "First") === "none" &&
          editorDisplay(inPanel[UI], "First") === "block"
        ),
      },
    ],
  };
});
