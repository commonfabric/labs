/**
 * One message of a FabriChat room, rendered: `FabriChatMessageRow`, with its
 * reviewed surfaces for reacting, editing, deleting, and obliterating, and the
 * reaction tallies, body text and attachments it shows.
 */
import {
  action,
  type Cell,
  computed,
  type Default,
  pattern,
  type PerUser,
  principalOf,
  type ReadonlyCell,
  Stream,
  UI,
  type VNode,
  Writable,
} from "commonfabric";
import type { FileEntry } from "../fabrifile/schemas.tsx";
import type { ViewPlace } from "./logic.ts";
import {
  commitDelete,
  commitDeleteReaction,
  commitEdit,
  commitObliterate,
  commitReply,
  commitSendReaction,
  type ComposerCell,
  isDeleted,
  type JoiningManager,
  type MessageCell,
  type MessageRights,
  messageRightsOf,
  type MessagesCell,
  NO_MESSAGE_RIGHTS,
  type OpenEditorCell,
  openEditorOf,
  type ReactionsValue,
  readableReactions,
  type RepliedMessage,
  type RoomStreamEvent,
  tellManagerJoined,
  viewKeyOf,
} from "./room-records.tsx";
import {
  CHAT_DELETE_ACTION,
  CHAT_DELETE_SURFACE,
  CHAT_EDIT_ACTION,
  CHAT_EDIT_SURFACE,
  CHAT_OBLITERATE_ACTION,
  CHAT_OBLITERATE_SURFACE,
  CHAT_REACT_ACTION,
  CHAT_REACT_SURFACE,
  CHAT_UNREACT_ACTION,
  type ChatContainer,
  type ChatDisplay,
  type ChatReaction,
  type ChatReactionTally,
  type ChatRoomKind,
  type ChatRoomLink,
  type ProfileCell,
  reactionTalliesOf,
} from "./schemas.tsx";

/** The emoji a message's reaction picker puts within easy reach. */
export const FABRICHAT_QUICK_REACTIONS = [
  "👍",
  "❤️",
  "😂",
  "😮",
  "😢",
  "🎉",
] as const;

/** How one emoji stands on one message, and the card listing its reactors. */
export interface ReactionTally extends ChatReactionTally {
  /**
   * An id for the card that lists them, unique on the page, so the count can
   * name the card as its description.
   */
  cardId: string;

  /**
   * The reaction offered for removal with this emoji; absent where `mine` is
   * false. `deleteReaction` checks its author against the authenticated actor
   * before removing it.
   */
  own?: Cell<ChatReaction>;
}

/**
 * How one emoji stands on one message for every reader, and the card listing
 * its reactors.
 */
export interface SharedReactionTally {
  /** The emoji. */
  emoji: string;

  /** How many people reacted with it. */
  count: number;

  /** Their profiles, in the order they reacted. */
  reactors: ProfileCell[];

  /**
   * An id for the card that lists them, unique on the page, so the count can
   * name the card as its description.
   */
  cardId: string;
}

/**
 * The reactions `list` holds that the room can read (see
 * `readableReactions()`), tallied as `reactionTalliesOf()` does for no reader,
 * each tally with a card id made from `cardIdPrefix`. It reads nothing of the
 * reader, so one derivation of it serves every reader.
 */
export const sharedReactionTallies = (
  list: Cell<ReactionsValue> | undefined,
  cardIdPrefix: string,
): SharedReactionTally[] => {
  const reactions = list === undefined ? [] : readableReactions(list);
  return reactionTalliesOf(reactions.map(({ record }) => record), undefined)
    .map(({ emoji, count, reactors }, index) => ({
      emoji,
      count,
      reactors,
      cardId: `${cardIdPrefix}-${index}`,
    }));
};

/**
 * The reactions `list` holds that the room can read (see
 * `readableReactions()`), tallied as `reactionTalliesOf()` does, each tally
 * with a card id made from `cardIdPrefix`. `mine` and `own` compare each
 * reaction's authenticated author with `owner`, the principal whose own
 * profile the reader's is, and name no reaction of a reader with none;
 * counts and reactor lists retain their profile-based identity.
 */
export const reactionTallies = (
  list: Cell<ReactionsValue> | undefined,
  owner: string | undefined,
  cardIdPrefix: string,
): ReactionTally[] => {
  const reactions = list === undefined ? [] : readableReactions(list);
  return reactionTalliesOf(reactions.map(({ record }) => record), undefined)
    .map((tally, index) => {
      const own = owner === undefined
        ? undefined
        : reactions.find(({ cell, record }) =>
          record.emoji === tally.emoji &&
          principalOf(cell, "authored-by") === owner
        );
      return {
        ...tally,
        mine: own !== undefined,
        cardId: `${cardIdPrefix}-${index}`,
        ...(own === undefined ? {} : { own: own.cell }),
      };
    });
};

/** How a message's body reads, for a quote or a deleted message. */
export const bodyText = (record: RepliedMessage | undefined): string =>
  record === undefined
    ? ""
    : typeof record.body === "string"
    ? record.body
    : record.authorProfile === undefined
    ? "This message was removed."
    : "This message was deleted.";

/** How a reaction's emoji is drawn. */
const EMOJI_STYLE = { fontSize: "18px", lineHeight: "1" };

/** What one attachment of a message renders. */
interface AttachmentInput {
  /** The file, an entry of the message's space's store. */
  entry: Cell<FileEntry>;
}

/**
 * One file a message attaches: a preview where it is an image, and a link that
 * downloads it, each read through the entry under the viewer's own access; a
 * note that the entry was removed from its store, once it is; or a note that
 * the file can't be shown, to a viewer who can't read the entry. Which of
 * them shows differs by viewer, so each is in the tree and shown or hidden
 * through a prop, as the row's own controls are.
 */
const FabriChatAttachment = pattern<AttachmentInput, { [UI]: VNode }>(
  ({ entry }) => {
    const name = computed(() => entry.get()?.name ?? "");
    const mediaType = computed(() => entry.get()?.mediaType ?? "");
    const blob = computed(() => entry.get()?.blob);
    const shown = computed((): "file" | "removed" | "unreadable" => {
      const value = entry.get();
      return value === undefined
        ? "unreadable"
        : value.removedAt !== undefined
        ? "removed"
        : "file";
    });
    const fileDisplay = computed((): ChatDisplay =>
      shown === "file" ? "flex" : "none"
    );
    const imageDisplay = computed((): ChatDisplay =>
      shown === "file" && (entry.get()?.mediaType ?? "").startsWith("image/")
        ? "block"
        : "none"
    );
    const removedDisplay = computed((): ChatDisplay =>
      shown === "removed" ? "block" : "none"
    );
    const unreadableDisplay = computed((): ChatDisplay =>
      shown === "unreadable" ? "block" : "none"
    );
    return {
      [UI]: (
        <div>
          <div
            hidden
            style={{
              display: fileDisplay,
              flexDirection: "column",
              gap: "0.25rem",
            }}
          >
            <div hidden style={{ display: imageDisplay }}>
              <cf-image
                blob={blob}
                mediaType={mediaType}
                alt={name}
                style="max-width: 16rem; max-height: 16rem;"
              />
            </div>
            <cf-blob-link blob={blob} name={name}>{name}</cf-blob-link>
          </div>
          <div hidden style={{ display: removedDisplay }}>
            <cf-text variant="caption" style={{ fontStyle: "italic" }}>
              This file was removed.
            </cf-text>
          </div>
          <div hidden style={{ display: unreadableDisplay }}>
            <cf-text variant="caption" style={{ fontStyle: "italic" }}>
              This file can't be shown.
            </cf-text>
          </div>
        </div>
      ),
    };
  },
);

/** How one tally shows its reader whether they are among its reactors. */
interface TallyMine {
  /** The tally's button, outlined for a reader who reacted with its emoji. */
  variant: "outline" | "ghost";

  /** Whether the control removing the reader's reaction shows. */
  unreact: ChatDisplay;
}

/** How a tally shows a reader who hasn't reacted with its emoji. */
const NOT_REACTED = { variant: "ghost", unreact: "none" } as const;

/**
 * What the room knows of its reader that a row decides its controls by, as
 * the room derives it once for each user.
 */
export interface RowViewer {
  /**
   * The principal whose own profile the reader's profile is
   * (`profileOwnerOf()`); absent while the reader has no profile, or it is no
   * one's.
   */
  principal?: string;

  /** Whether the reader can send, edit, delete, and react in the room. */
  canSend: boolean;

  /** Whether the reader holds OWNER in the room's space. */
  isOwner: boolean;
}

/**
 * What a row shows of its message alone, the same for every reader: one
 * derivation of the message and its place in the room's views.
 */
export interface RowShown {
  /** Whether the message is deleted, by its sender or by obliteration. */
  deleted: boolean;

  /** The message's text, or what stands in for it once it is deleted. */
  text: string;

  /** Whether the message shows as edited. */
  edited: boolean;

  /** The text of the message this one quotes; empty where it quotes none. */
  quote: string;

  /** Whether the message is in a thread another message roots. */
  inAThread: boolean;

  /** Whether the row marks its message as in a thread. */
  inThreadMarker: ChatDisplay;

  /** How the thread the message roots is labeled, by its replies. */
  threadLabel: string;

  /** Whether the row links to the thread the message roots. */
  threadLink: ChatDisplay;

  /** The message's reactions, tallied by emoji, for every reader. */
  tallies: SharedReactionTally[];

  /** The files the message attaches. */
  attachments: Cell<FileEntry>[];
}

/**
 * What a row shows its reader that differs by reader: whether each control
 * that acts on the message shows, what the reader has open in the row, and
 * the emoji of the reader's own reactions.
 */
export interface RowMine {
  /** Whether the edit control shows. */
  edit: ChatDisplay;

  /** Whether the delete control shows. */
  delete: ChatDisplay;

  /** Whether the obliterate control shows. */
  obliterate: ChatDisplay;

  /** Whether the open editor shows. */
  editor: ChatDisplay;

  /** Whether the reaction picker shows. */
  picker: ChatDisplay;

  /** The label of the control that opens and closes the reaction picker. */
  pickerLabel: string;

  /**
   * The message's reactions, tallied by emoji, each with whether the reader
   * is among its reactors and the reader's own reaction with it.
   */
  tallies: ReactionTally[];
}

/** What a row shows a reader the room has derived nothing for yet. */
const NO_ROW_MINE = {
  edit: "none",
  delete: "none",
  obliterate: "none",
  editor: "none",
  picker: "none",
  pickerLabel: "☺+",
  tallies: [] as ReactionTally[],
} as const;

/** What a message row needs. */
export interface FabriChatMessageRowInput {
  /** The message. */
  message: MessageCell;

  /** The viewer's profile, which holds no value while it is unknown. */
  myProfile: ProfileCell | undefined;

  /**
   * Whether the row belongs to the open thread's list rather than the main
   * conversation's. The main conversation's list holds a row for each message
   * shown there, and the thread's list for each message of the reader's open
   * thread; a row's list decides which of the row's controls it offers.
   */
  inThread: boolean;

  /** The room's kind. */
  kind: ChatRoomKind;

  /** The reader's composer state, which the row's reply controls write. */
  composer: PerUser<ComposerCell>;

  /**
   * Every message's place in the room's views, by the message's key, as the
   * room derives them from its messages. The row reads its own message's.
   */
  places: ReadonlyCell<Record<string, ViewPlace>>;

  /** Whether the viewer can't send, edit, delete, or react in the room. */
  cannotWrite: boolean;

  /**
   * What the room knows of the reader, as it derives it for each user. A row
   * given none offers its reader no control that acts on the message.
   */
  viewer?: PerUser<RowViewer>;

  /**
   * The reader's open editor, which opening this row's replaces; absent, the
   * row's editor opens beside any other.
   */
  openEditor?: PerUser<OpenEditorCell>;

  /**
   * Whether the room lets an OWNER of its space obliterate any message;
   * absent, it doesn't.
   */
  ownersMayObliterate?: boolean;

  /** The room's messages, which a reply is pushed onto. */
  messages: MessagesCell;

  /** Whether the room is one the viewer's manager can take them into. */
  canJoin?: boolean;

  /** The container's declaration for a room held inside another space. */
  container?: Cell<ChatContainer>;

  /**
   * The viewer's manager, which a write tells it joined the room; absent
   * while the viewer has none, or theirs hasn't resolved.
   */
  manager?: JoiningManager;

  /** The room itself, as the viewer's manager links it. */
  self?: Cell<ChatRoomLink>;
}

/** What a message row provides: its rendering, and its controls' streams. */
export interface FabriChatMessageRowOutput {
  /** The message's rendering. */
  [UI]: VNode;

  /**
   * The message's reactions, tallied by emoji, as the row derives them for
   * its reader.
   */
  tallies: PerUser<ReactionTally[]>;

  /** Adds the viewer's reaction: `emoji`, or the text typed in. */
  sendReaction: Stream<RoomStreamEvent>;

  /** Removes the viewer's reaction: the one `reaction` names. */
  deleteReaction: Stream<RoomStreamEvent>;

  /** Records a new version of the message, from the text typed in. */
  editMessage: Stream<RoomStreamEvent>;

  /** Deletes the message. */
  deleteMessage: Stream<RoomStreamEvent>;

  /** Obliterates the message. */
  obliterateMessage: Stream<RoomStreamEvent>;

  /** Sends a reply to the message, shown only in its thread. */
  replyInThread: Stream<RoomStreamEvent>;

  /** Sends a reply to the message, shown in its thread and the conversation. */
  replyInBoth: Stream<RoomStreamEvent>;

  /** Sends a reply to the message, shown in the conversation, quoting it. */
  replyInMain: Stream<RoomStreamEvent>;
}

/**
 * What `reader` may do to the message at `message`, which holds `record`, in
 * a room of `kind`: the rights `messageRightsOf()` gives the principal
 * `reader.principal`, and none to a reader who can't send or whose profile
 * is no one's. The message's author is the principal its label names.
 */
const rowRightsOf = (
  message: Cell<unknown>,
  record: RepliedMessage | undefined,
  reader: RowViewer | undefined,
  kind: ChatRoomKind,
  ownersMayObliterate: boolean,
): MessageRights =>
  reader?.canSend !== true || reader.principal === undefined
    ? NO_MESSAGE_RIGHTS
    : messageRightsOf(
      record,
      principalOf(message, "authored-by") === reader.principal,
      kind,
      reader.isOwner === true,
      ownersMayObliterate,
    );

/**
 * One message: its sender, its body, what it replies to, and its reactions,
 * with controls that appear on hover to react, reply, edit, and delete.
 *
 * The row derives what it shows in two computations. `shown` reads the
 * message and its place in the room's views and nothing of the reader, so
 * it is derived once for everyone. `mineForUser` reads what the room knows
 * of the reader and what the reader has open in the row, and is derived once
 * for each user. A runtime that serves the room to several readers runs
 * `shown` once and `mineForUser` once for each of them.
 */
export const FabriChatMessageRow = pattern<
  FabriChatMessageRowInput,
  FabriChatMessageRowOutput
>((input) => {
  const {
    message,
    myProfile,
    inThread,
    kind,
    composer,
    places,
    cannotWrite,
    viewer,
    openEditor,
    ownersMayObliterate,
    messages,
    canJoin,
    container,
    manager,
    self,
  } = input;
  const joined = tellManagerJoined({ canJoin, container, manager, self });
  // What the reader has open in the row follows them across their sessions,
  // so a later session derives nothing of the row that an earlier one hasn't.
  // Each binding's name is its cause, the identity of the document that
  // stores it, so renaming one moves its data.
  const pickerOpenForUser = new Writable.perUser(false);
  const editingForUser = new Writable.perUser(false);
  const togglePicker = action(() =>
    pickerOpenForUser.set(!pickerOpenForUser.get())
  );
  // What the row shows of the message for every reader. The room derives
  // every message's place at once, from its messages alone, and the row
  // reads its own by key, so it runs again only when its message or that
  // place changes.
  const shown = computed((): RowShown => {
    const record = message.get();
    const key = viewKeyOf(message);
    const replies =
      (key === undefined ? undefined : places.key(key).get())?.replies ?? 0;
    const quoted = record?.replyTo?.quotes;
    // Whether the message is in a thread: shown in the conversation only
    // when it was sent to both, where it is marked as in its thread, and
    // opens that thread rather than starting one of its own.
    const inAThread = record?.replyTo?.thread?.get() !== undefined;
    return {
      deleted: isDeleted(record),
      text: bodyText(record),
      edited: record?.editedAt !== undefined &&
        typeof record.body === "string",
      // The message this one answers, in whichever list shows it.
      quote: quoted === undefined ? "" : bodyText(quoted.get()),
      inAThread,
      inThreadMarker: !inThread && inAThread ? "inline-flex" : "none",
      threadLabel: replies === 1 ? "1 reply" : `${replies} replies`,
      threadLink: !inThread && replies > 0 ? "inline-flex" : "none",
      tallies: sharedReactionTallies(
        record?.reactions,
        `fabrichat-reactors-${key ?? "unsaved"}`,
      ),
      attachments: record?.attachments ?? [],
    };
  });
  // What differs by reader is shown or hidden through a prop, never by
  // building a different tree: a branch chosen per reader is stored once for
  // everyone, and runtimes that chose differently overwrite each other
  // without end. Each element shown or hidden this way also carries a static
  // `hidden`, which keeps it out of view until its display has a value and
  // is outranked by that value once it has one. Which rows the main
  // conversation holds, which every reader is shown, is decided from the
  // room's messages alone, by the room.
  //
  // Everything the row derives for its reader is this one value, stored for
  // each user. It reads the room's small record of the reader and the row's
  // own cells, and nothing another row's reader state changes.
  const mineForUser = computed((): PerUser<
    RowMine | Default<typeof NO_ROW_MINE>
  > => {
    const record = message.get();
    const rights = rowRightsOf(
      message.resolveAsCell(),
      record,
      viewer,
      kind,
      ownersMayObliterate === true,
    );
    const picking = pickerOpenForUser.get() === true;
    return {
      edit: rights.canEdit ? "inline-flex" : "none",
      delete: rights.canDelete ? "inline-flex" : "none",
      obliterate: rights.canObliterate ? "inline-flex" : "none",
      // An open editor closes once the message no longer takes an edit from
      // the reader, as when an OWNER deletes it.
      editor: rights.canEdit && editingForUser.get() === true
        ? "block"
        : "none",
      picker: picking ? "flex" : "none",
      pickerLabel: picking ? "✕" : "☺+",
      tallies: reactionTallies(
        record?.reactions,
        viewer?.principal,
        `fabrichat-reactors-${viewKeyOf(message) ?? "unsaved"}`,
      ),
    };
  });
  const startReply = action(() => composer.key("replyTo").set(message));
  const startThreadReply = action(() =>
    composer.key("threadQuotes").set(message)
  );
  const openThread = action(() => {
    composer.key("thread").set(message);
    composer.key("threadQuotes").set(undefined);
  });
  const openOwnThread = action(() => {
    const root = message.get()?.replyTo?.thread;
    if (root?.get() === undefined) return;
    composer.key("thread").set(root.resolveAsCell());
    composer.key("threadQuotes").set(undefined);
  });
  const startEdit = openEditorOf({
    message,
    editing: editingForUser,
    openEditor,
  });
  const stopEdit = action(() => editingForUser.set(false));

  // Each handler is bound to the cells it uses and no others; `messages`
  // takes the replies, and names the room's space to the acts on a message.
  const sendReaction = commitSendReaction({
    myProfile,
    room: messages,
    message,
    pickerOpen: pickerOpenForUser,
    closesPicker: true,
    joined,
  });
  const deleteReaction = commitDeleteReaction({
    myProfile,
    room: messages,
    message,
  });
  const editMessage = commitEdit({
    myProfile,
    room: messages,
    message,
    editing: editingForUser,
    openEditor,
  });
  const deleteMessage = commitDelete({
    myProfile,
    room: messages,
    message,
  });
  const obliterateMessage = commitObliterate({
    myProfile,
    room: messages,
    message,
    kind,
    ownersMayObliterate,
  });
  const replyInThread = commitReply({
    myProfile,
    messages,
    message,
    shownIn: "thread",
    joined,
  });
  const replyInBoth = commitReply({
    myProfile,
    messages,
    message,
    shownIn: "both",
    joined,
  });
  const replyInMain = commitReply({
    myProfile,
    messages,
    message,
    shownIn: "main",
    joined,
  });

  return {
    [UI]: (
      // A row is built only for a message its list shows: the main
      // conversation's rows are the room's shared choice, and a thread row is
      // the reader's, for a message of their open thread.
      <div>
        <cf-hover-reveal revealed={pickerOpenForUser}>
          <div
            style={{ display: "flex", gap: "0.5rem", alignItems: "flex-start" }}
          >
            <cf-profile-badge
              variant="circle"
              size="sm"
              $profile={message.key("authorProfile")}
            />
            <cf-vstack gap="1" style={{ flex: "1", minWidth: "0" }}>
              {shown.quote
                ? (
                  <cf-text
                    variant="caption"
                    style={{
                      borderLeft: "3px solid var(--cf-theme-color-border)",
                      paddingLeft: "0.5rem",
                      whiteSpace: "pre-wrap",
                    }}
                  >
                    {shown.quote}
                  </cf-text>
                )
                : null}
              {shown.deleted
                ? (
                  <cf-text variant="body" style={{ fontStyle: "italic" }}>
                    {shown.text}
                  </cf-text>
                )
                : (
                  <cf-cfc-authorship
                    $value={message.key("body")}
                    $author={message.key("authorProfile")}
                  >
                    <cf-text
                      variant="body"
                      block
                      style={{
                        whiteSpace: "pre-wrap",
                        overflowWrap: "anywhere",
                      }}
                    >
                      {shown.text}
                    </cf-text>
                  </cf-cfc-authorship>
                )}
              {shown.attachments.map((entry) => (
                <FabriChatAttachment entry={entry} />
              ))}
              {shown.edited
                ? <cf-text variant="caption">(edited)</cf-text>
                : null}
              <div
                data-ui-pattern={CHAT_EDIT_SURFACE}
                data-ui-event-integrity={CHAT_EDIT_SURFACE}
                hidden
                style={{ display: mineForUser.editor }}
              >
                <cf-hstack gap="1" align="center">
                  <cf-submit-input
                    data-ui-action={CHAT_EDIT_ACTION}
                    placeholder="Edit message"
                    buttonText="Save"
                    disabled={cannotWrite}
                    onClick={editMessage}
                  />
                  <cf-button size="sm" variant="ghost" onClick={stopEdit}>
                    Cancel
                  </cf-button>
                </cf-hstack>
              </div>
              <div
                data-ui-pattern={CHAT_REACT_SURFACE}
                data-ui-event-integrity={CHAT_REACT_SURFACE}
                style={{ display: "flex", gap: "0.25rem", flexWrap: "wrap" }}
              >
                {shown.tallies.map((tally) => {
                  // Whether the reader is among the emoji's reactors, which
                  // is all of a tally that differs by reader.
                  const reactedForUser = computed((): PerUser<
                    TallyMine | Default<typeof NOT_REACTED>
                  > =>
                    mineForUser.tallies.some((mine) =>
                        mine.mine && mine.emoji === tally.emoji
                      )
                      ? { variant: "outline", unreact: "inline-flex" }
                      : NOT_REACTED
                  );
                  return (
                    <cf-hover-card>
                      <cf-button
                        data-ui-action={CHAT_REACT_ACTION}
                        aria-describedby={tally.cardId}
                        size="sm"
                        color="primary"
                        variant={reactedForUser.variant}
                        disabled={cannotWrite}
                        onClick={commitSendReaction({
                          myProfile,
                          room: messages,
                          message,
                          emoji: tally.emoji,
                          joined,
                        })}
                      >
                        <span>
                          <span style={EMOJI_STYLE}>{tally.emoji}</span>{" "}
                          {tally.count}
                        </span>
                      </cf-button>
                      <cf-button
                        data-ui-action={CHAT_UNREACT_ACTION}
                        size="sm"
                        variant="ghost"
                        aria-label="Remove my reaction"
                        title="Remove my reaction"
                        disabled={cannotWrite}
                        hidden
                        style={{ display: reactedForUser.unreact }}
                        onClick={commitDeleteReaction({
                          myProfile,
                          room: messages,
                          message,
                          emoji: tally.emoji,
                        })}
                      >
                        ✕
                      </cf-button>
                      <cf-vstack id={tally.cardId} slot="card" gap="1">
                        {tally.reactors.map((reactor) => (
                          <cf-profile-badge
                            size="sm"
                            noNavigate
                            $profile={reactor}
                          />
                        ))}
                      </cf-vstack>
                    </cf-hover-card>
                  );
                })}
              </div>
              <cf-button
                size="sm"
                variant="link"
                hidden
                style={{ display: shown.threadLink }}
                onClick={openThread}
              >
                {shown.threadLabel}
              </cf-button>
              <cf-button
                size="sm"
                variant="link"
                hidden
                style={{ display: shown.inThreadMarker }}
                onClick={openOwnThread}
              >
                In a thread
              </cf-button>
            </cf-vstack>
          </div>
          <cf-hstack slot="actions" gap="1" align="center">
            <div
              data-ui-pattern={CHAT_REACT_SURFACE}
              data-ui-event-integrity={CHAT_REACT_SURFACE}
              hidden
              style={{
                display: mineForUser.picker,
                gap: "0.25rem",
                alignItems: "center",
              }}
            >
              {FABRICHAT_QUICK_REACTIONS.map((emoji) => (
                <cf-button
                  data-ui-action={CHAT_REACT_ACTION}
                  size="sm"
                  variant="ghost"
                  disabled={cannotWrite}
                  onClick={commitSendReaction({
                    myProfile,
                    room: messages,
                    message,
                    emoji,
                    pickerOpen: pickerOpenForUser,
                    closesPicker: true,
                    joined,
                  })}
                >
                  <span style={EMOJI_STYLE}>{emoji}</span>
                </cf-button>
              ))}
              <cf-submit-input
                data-ui-action={CHAT_REACT_ACTION}
                placeholder="Any emoji"
                buttonText="React"
                disabled={cannotWrite}
                onClick={sendReaction}
              />
            </div>
            {shown.deleted ? null : (
              <cf-button
                size="sm"
                variant="ghost"
                aria-label="Add reaction"
                title="Add reaction"
                disabled={cannotWrite}
                onClick={togglePicker}
              >
                <span style={EMOJI_STYLE}>{mineForUser.pickerLabel}</span>
              </cf-button>
            )}
            {shown.deleted || inThread
              ? null
              : (
                <cf-button size="sm" variant="ghost" onClick={startReply}>
                  Reply
                </cf-button>
              )}
            {shown.deleted || !inThread
              ? null
              : (
                <cf-button size="sm" variant="ghost" onClick={startThreadReply}>
                  Reply
                </cf-button>
              )}
            {shown.deleted || inThread || shown.inAThread
              ? null
              : (
                <cf-button size="sm" variant="ghost" onClick={openThread}>
                  Thread
                </cf-button>
              )}
            <cf-button
              size="sm"
              variant="ghost"
              hidden
              style={{ display: mineForUser.edit }}
              onClick={startEdit}
            >
              Edit
            </cf-button>
            <div
              data-ui-pattern={CHAT_DELETE_SURFACE}
              data-ui-event-integrity={CHAT_DELETE_SURFACE}
              style={{ display: "flex" }}
            >
              <cf-button
                data-ui-action={CHAT_DELETE_ACTION}
                size="sm"
                variant="ghost"
                hidden
                style={{ display: mineForUser.delete }}
                onClick={deleteMessage}
              >
                Delete
              </cf-button>
            </div>
            <div
              data-ui-pattern={CHAT_OBLITERATE_SURFACE}
              data-ui-event-integrity={CHAT_OBLITERATE_SURFACE}
              style={{ display: "flex" }}
            >
              <cf-button
                data-ui-action={CHAT_OBLITERATE_ACTION}
                size="sm"
                variant="ghost"
                hidden
                style={{ display: mineForUser.obliterate }}
                onClick={obliterateMessage}
              >
                Remove entirely
              </cf-button>
            </div>
          </cf-hstack>
        </cf-hover-reveal>
      </div>
    ),
    tallies: mineForUser.tallies,
    sendReaction,
    deleteReaction,
    editMessage,
    deleteMessage,
    obliterateMessage,
    replyInThread,
    replyInBoth,
    replyInMain,
  };
});
