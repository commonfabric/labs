/**
 * What a FabriChat room stores, the policy its handlers apply, and those
 * handlers (`docs/specs/fabrichat/FabriChatRoom.md`). The records and their
 * writers are one module because each record's write policy names the
 * handlers that may write it.
 *
 * A message is an object pushed onto the room's messages: a document of its
 * own, labeled `authored-by` whoever last wrote it, and admitted only from the
 * reviewed surface of the act that wrote it. Its reactions are a list of
 * their own, which the message links, so reacting never rewrites the message.
 * A reaction is an object pushed onto that list, labeled `authored-by` its
 * reactor, and admitted only from the reaction surface, which also admits its
 * removal. A message or a reaction is identified by its cell, and nothing is
 * addressed by a key.
 *
 * A message names the thread it joins by the thread's root, and the message
 * it quotes, each by its own cell, so a thread is flat by what the room
 * stores: a send that names a root naming a thread of its own, or a quote
 * outside the thread it joins, is refused.
 *
 * Every stream that changes the room's record has a handler of its own, as
 * `FabriChatRoom.md` names them. `commitSetTitle` writes the title a member
 * last set, a record of its own beside the one the room's creator wrote, and
 * `commitSetThreadTitle` the title of one of its threads, a record of its own
 * for each thread, beside the thread's messages. `commitWindow` writes the
 * sending session's windows onto the messages, which are no part of the
 * room's record.
 *
 * A handler destructures its state and uses the cells inline, and a helper it
 * shares takes each cell as an argument of its own, never the state or an
 * object holding cells: that is what lets the pattern transformer shrink each
 * handler's state to what its body uses, so the runtime reads and binds no
 * more than that.
 */
import {
  AuthoredByCurrentUser,
  type Cell,
  currentPrincipal,
  type Default,
  entityRefToString,
  equals,
  eventKey,
  type FabricEpochNsec,
  getEntityId,
  handler,
  principalOf,
  spaceAccess,
  spaceOf,
  type Stream,
  type TrustedActionWrite,
  Writable,
  type WriteAuthorizedBy,
  type WritePolicyAnyOf,
} from "commonfabric";
import type {
  FileEntry,
  FileRequestOutcome,
  FileStoreOutput,
} from "../fabrifile/schemas.tsx";
import { profileKeyOf } from "../private-inbox/private-inbox.tsx";
import { isSharedSpaceCatalog } from "../shared-space/shared-space-catalog.ts";
import {
  attachRequests,
  isInMain,
  isSingleEmoji,
  type ShownIn,
  type ViewItem,
  type WindowAnchor,
  windowCount,
  windowSlice,
} from "./logic.ts";
import type { commitStart } from "./manager.tsx";
import {
  type AboutRecord,
  CHAT_DELETE_ACTION,
  CHAT_DELETE_SURFACE,
  CHAT_EDIT_ACTION,
  CHAT_EDIT_SURFACE,
  CHAT_OBLITERATE_ACTION,
  CHAT_OBLITERATE_SURFACE,
  CHAT_REACT_ACTION,
  CHAT_REACT_SURFACE,
  CHAT_RETITLE_ACTION,
  CHAT_RETITLE_SURFACE,
  CHAT_ROOM_OFFER_KIND,
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  CHAT_UNREACT_ACTION,
  type ChatContainer,
  type ChatDeletedBody,
  type ChatReaction,
  type ChatRoomActivity,
  type ChatRoomKind,
  type ChatRoomLink,
  type ChatRoomPolicy,
  DEFAULT_MAX_ATTACHMENTS,
  durationNsec,
  epochNsecFromMsec,
  nsecOf,
  type ProfileCell,
  type SetThreadTitleOutcome,
  type SetThreadTitleRefusalCode,
  type SetTitleOutcome,
  type SetTitleRefusalCode,
  type ThreadInfoRecord,
  type TitleRecord,
} from "./schemas.tsx";

//
// Policy
//

/** Nanoseconds in one second. */
const NSEC_PER_SEC = 1_000_000_000n;

/**
 * The policy every room starts from, a group room's. `about.policy` states
 * it, and the handlers read `deletionIsObliteration` and `maxAttachments`
 * from it, so the two cannot disagree; `maxWindowCount` bounds
 * `messages.latest` and each window, and `maxOpenWindows` how many windows a
 * session has open. The other settings are stated for the policy's shape,
 * which a user's Home carries, and read by nothing. A room's
 * `ownersMayObliterate` is `ownersMayObliterateIn()`'s.
 */
export const FABRICHAT_POLICY: Required<ChatRoomPolicy> = {
  ownersMayObliterate: true,
  keepsHistory: false,
  deletionIsObliteration: false,
  proposedTimeMaxAgeNsec: durationNsec(600n * NSEC_PER_SEC),
  proposedTimeMaxLeadNsec: durationNsec(10n * NSEC_PER_SEC),
  recentActivityWindowNsec: durationNsec(600n * NSEC_PER_SEC),
  maxWindowCount: 100,
  maxOpenWindows: 50,
  maxAttachments: DEFAULT_MAX_ATTACHMENTS,
};

/**
 * The `ownersMayObliterate` a room of `kind` states in its policy, which
 * decides which policy document `about.policy` links: `given`, where the room
 * is configured, and otherwise yes for a group room and no for a direct room.
 * The handlers are bound to the same value, so what the room enforces is what
 * that document states.
 */
export const ownersMayObliterateIn = (
  kind: ChatRoomKind,
  given?: boolean,
): boolean => given ?? kind !== "direct";

//
// Stored records
//

/**
 * A stored reaction: an object pushed onto its message's reaction list by
 * `commitSendReaction`, from the reviewed reaction surface with its own
 * action, and labeled `authored-by` its reactor. `commitDeleteReaction`
 * removes it from the list, from the same surface, and a removal is a write
 * to the element removed, so the policy names both. The policy is the
 * element's, so it sits at the element's position in the list: a claim only
 * beneath a link position does not govern replacing the link or pointing it
 * elsewhere, so a policy moved down to a field would leave the list open to
 * a forged element.
 */
export type SentReaction = AuthoredByCurrentUser<
  WritePolicyAnyOf<ChatReaction, [
    TrustedActionWrite<
      unknown,
      typeof commitSendReaction,
      typeof CHAT_REACT_ACTION,
      typeof CHAT_REACT_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitDeleteReaction,
      typeof CHAT_UNREACT_ACTION,
      typeof CHAT_REACT_SURFACE
    >,
  ]>
>;

/** One message's reactions, in the order they were added. */
export type ReactionsValue = SentReaction[] | Default<[]>;

/**
 * The cell holding one message's reactions: a list of its own, which the
 * message links, made by the send that made the message.
 */
export type ReactionsCell = Writable<ReactionsValue>;

/**
 * What a reply reads of the message it replies to: the message without its
 * reactions, and of the message's own reply only where that is shown.
 */
export interface RepliedMessage {
  /** The profile the sender sent under; absent once obliterated. */
  authorProfile?: ProfileCell;

  /** The current text, or the marker of a deleted message. */
  body: string | ChatDeletedBody;

  /** The room's handler clock when it recorded the message. */
  sentAt: FabricEpochNsec;

  /**
   * Where the message is shown, and the thread it joins, as a link that
   * names the root and carries none of its schema; absent for a message that
   * joins no thread and quotes nothing.
   */
  replyTo?: { shownIn: ShownIn; thread?: Cell<unknown> };
}

/**
 * A stored reply: the thread a message joins, the message it quotes, and
 * where it is shown, as `ChatReply` states. Each link names the message's own
 * cell, read as `RepliedMessage`. The link carries no more of the message's
 * schema than that, so a message's schema nests no message: a reply typed as
 * the message it replies to would nest without end, the generator would cut
 * the nesting at a depth that varies with the type a writer addresses the
 * message by, and a write cut shallower than the stored schema would drop the
 * policies stored below the cut and be refused.
 */
export interface StoredReply {
  /** The root of the thread the message joins; absent for none. */
  thread?: Cell<RepliedMessage>;

  /** The message this one answers; absent for a plain post. */
  quotes?: Cell<RepliedMessage>;

  /** Where the message is shown. */
  shownIn: ShownIn;
}

/**
 * What the room stores for a message: a `ChatMessage` whose reactions are a
 * link to a list of their own, absent once the message is deleted.
 */
export interface MessageRecord {
  /** The profile the sender sent under; absent once obliterated. */
  authorProfile?: ProfileCell;

  /**
   * The current text, empty only where the message has attachments, or the
   * marker of a deleted message.
   */
  body: string | ChatDeletedBody;

  /**
   * The files sent with the message, as entries of its space's file store;
   * absent for none, and once the message is deleted.
   */
  attachments?: Cell<FileEntry>[];

  /** The handler clock when the room recorded the message. */
  sentAt: FabricEpochNsec;

  /** The handler clock at the latest edit or deletion; absent until then. */
  editedAt?: FabricEpochNsec;

  /** What this message replies to, and where it is shown. */
  replyTo?: StoredReply;

  /** The message's reactions; absent once the message is deleted. */
  reactions?: ReactionsCell;
}

/**
 * A stored message: written only by the message handlers, each from its act's
 * reviewed surface, and labeled with whoever wrote its current version. The
 * four send handlers write from the send surface, and differ only in where a
 * send's reply comes from. As with `SentReaction`, the policy is the
 * element's and sits at its position in the list, which is what refuses a
 * message replaced in place, a position pointed at another document, or an
 * element pushed under someone else's profile.
 */
export type SentMessage = AuthoredByCurrentUser<
  WritePolicyAnyOf<MessageRecord, [
    TrustedActionWrite<
      unknown,
      typeof commitSend,
      typeof CHAT_SEND_ACTION,
      typeof CHAT_SEND_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitComposerSend,
      typeof CHAT_SEND_ACTION,
      typeof CHAT_SEND_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitThreadSend,
      typeof CHAT_SEND_ACTION,
      typeof CHAT_SEND_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitReply,
      typeof CHAT_SEND_ACTION,
      typeof CHAT_SEND_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitEdit,
      typeof CHAT_EDIT_ACTION,
      typeof CHAT_EDIT_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitDelete,
      typeof CHAT_DELETE_ACTION,
      typeof CHAT_DELETE_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitObliterate,
      typeof CHAT_OBLITERATE_ACTION,
      typeof CHAT_OBLITERATE_SURFACE
    >,
  ]>
>;

/** The room's messages, in the order they were recorded. */
export type MessagesValue = SentMessage[] | Default<[]>;

/** The cell holding the room's messages. */
export type MessagesCell = Writable<MessagesValue>;

/** A link to one stored message. */
export type MessageCell = Cell<MessageRecord>;

/**
 * A run of consecutive messages from one view of the room's messages, as a
 * session's `openWindow` last set it (`ChatMessageWindow.md`).
 */
export interface ChatMessageWindow {
  /** The `openWindow` request that set the window as it is now. */
  requestId: string;

  /** For a thread's window, the thread's root; absent for the main one. */
  root?: MessageCell;

  /** The messages in the window, oldest first. */
  messages: MessageCell[];

  /** Whether the view has messages older than the window's first. */
  hasOlder: boolean;

  /** Whether the view has messages newer than the window's last. */
  hasNewer: boolean;
}

/** A session's open windows, by the `windowId` its client chose. */
export type ChatMessageWindows = Record<string, ChatMessageWindow>;

/** A session's windows onto the messages, written only by `commitWindow`. */
export type WindowsValue = WriteAuthorizedBy<
  ChatMessageWindows,
  typeof commitWindow
>;

/**
 * The cell holding a session's windows, absent until the first opens: only
 * `commitWindow` writes it, so it has no default for anything else to write.
 */
export type WindowsCell = Writable<WindowsValue>;

/**
 * What a room created by a manager says about itself: written once, by the
 * manager's `commitStart` as it creates the room, from a reviewed `ChatStart`
 * on `ChatStartSurface`, and labeled `authored-by` the room's creator, which
 * `principalOf(about, "authored-by")` reads. It has no default, which
 * something other than its writer would write.
 */
export type StoredAbout = AuthoredByCurrentUser<
  TrustedActionWrite<
    AboutRecord,
    typeof commitStart,
    typeof CHAT_START_ACTION,
    typeof CHAT_START_SURFACE
  >
>;

/**
 * A room's title as a member last set it: written only by `commitSetTitle`,
 * from a reviewed `ChatRetitle` on `ChatRetitleSurface`, and labeled
 * `authored-by` that member. The creator's `about` record keeps the title the
 * room was created with, and its own label.
 */
export type StoredTitle = AuthoredByCurrentUser<
  TrustedActionWrite<
    TitleRecord,
    typeof commitSetTitle,
    typeof CHAT_RETITLE_ACTION,
    typeof CHAT_RETITLE_SURFACE
  >
>;

/**
 * The room's title as a member last set it, kept as one keyed record,
 * `TITLE_KEY`, absent until a member sets one. The list around it defaults to
 * empty, so nothing but `commitSetTitle` ever writes the record.
 */
export type TitlesCell = Writable<StoredTitle[] | Default<[]>>;

/** The key of the one record of the title a member set. */
export const TITLE_KEY = "title";

/**
 * What a room keeps about one of its threads: written only by the handlers
 * that set a thread's title, a send that starts the thread from the send
 * surface and a retitle from `ChatRetitleSurface`, and labeled `authored-by`
 * whoever last set it. A stored policy keeps every writer it names, whether
 * or not a later schema lists it, and gains one only where a release admits
 * it.
 */
export type StoredThreadInfo = AuthoredByCurrentUser<
  WritePolicyAnyOf<ThreadInfoRecord, [
    TrustedActionWrite<
      unknown,
      typeof commitSend,
      typeof CHAT_SEND_ACTION,
      typeof CHAT_SEND_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitThreadSend,
      typeof CHAT_SEND_ACTION,
      typeof CHAT_SEND_SURFACE
    >,
    TrustedActionWrite<
      unknown,
      typeof commitSetThreadTitle,
      typeof CHAT_RETITLE_ACTION,
      typeof CHAT_RETITLE_SURFACE
    >,
  ]>
>;

/**
 * What the room keeps about each of its threads, one keyed record per
 * thread, under `threadInfoKeyOf()` its root, absent until a member sets the
 * thread's title. The list defaults to empty, so nothing but the handlers its
 * records name ever writes it.
 */
export type ThreadInfoCell = Writable<StoredThreadInfo[] | Default<[]>>;

/**
 * The key of the record of the thread `root` roots, or `undefined` while
 * `root` names no message: the root's entity.
 */
export const threadInfoKeyOf = (root: Cell<unknown>): string | undefined =>
  viewKeyOf(root);

/**
 * The outcome of each of a sender's retitles, by its `requestId`: one
 * instance per user, which no one else reads.
 */
export type TitleRequestsCell = Writable<
  Record<string, SetTitleOutcome> | Default<Record<PropertyKey, never>>
>;

/**
 * The outcome of each of a sender's thread retitles, by its `requestId`: one
 * cell for each sender, so that no one else's retitles are read or written.
 */
export type ThreadTitleRequestsCell = Writable<
  Record<string, SetThreadTitleOutcome> | Default<Record<PropertyKey, never>>
>;

//
// Helpers
//

/** The entity a cell names, as a string, or `undefined` if it names none. */
export const entityKeyOf = (cell: unknown): string | undefined => {
  const ref = getEntityId(cell);
  return ref === undefined ? undefined : entityRefToString(ref);
};

/** The handler clock's reading. */
const now = (): FabricEpochNsec => epochNsecFromMsec(Date.now());

/**
 * A stored message as the views see it, keyed by its entity: the facts the
 * room's derivations read of it, taken from the record once, so that none of
 * them reads the record again. A derivation over the entries reads plain
 * values, and follows a link only where it hands one on.
 */
export interface MessageEntry extends ViewItem {
  /**
   * The stored message's own cell: the document that holds it, never its slot
   * in the room's messages, so two entries name one message exactly when
   * their links are equal.
   */
  cell: MessageCell;

  /** Whether the message is shown in the main conversation. */
  inMain: boolean;

  /** Whether the message is live: neither deleted nor obliterated. */
  live: boolean;

  /**
   * The key of the profile the sender sent under, as Home's `profileKeyOf()`
   * names the link the message stores, which `sendInto()` writes resolved:
   * the space of the profile's document and the entity it is, since an
   * entity's id is minted from its cause and two spaces can hold documents of
   * one id. Absent once obliterated. Two messages have the same author when
   * their keys agree, and a reader is the author when their resolved
   * profile's key is this one.
   */
  authorKey?: string;
}

/** The entries of a room's messages, and every author among them. */
export interface MessageEntries {
  /**
   * Every stored message the room can read (see `readableMessage()`), in
   * the order recorded.
   */
  entries: MessageEntry[];

  /**
   * Every author, each once, in the order each first appears, by the link
   * each message stores; an obliterated message names none.
   */
  authors: ProfileCell[];

  /** Each entry's record, by its key. */
  records: ReadonlyMap<string, MessageRecord>;

  /**
   * How many stored messages have a reply naming neither a thread nor a
   * message they quote: what a room stored before a message named its thread
   * and its quote apart, which no send stores now. Each is shown as a message
   * in no thread where it was shown in the conversation, and not at all where
   * it was shown only in a thread, whose root it no longer names.
   */
  legacyReplies: number;
}

/**
 * The key the stored message `message` links has in the views: the entity of
 * the document that holds it, or `undefined` while it links none. It resolves
 * the link, and reads nothing of the message.
 */
export const viewKeyOf = (message: Cell<unknown>): string | undefined =>
  entityKeyOf(message.resolveAsCell());

/** A link to the stored message at `index` of `messages`. */
const cellAt = (
  messages: Cell<MessagesValue>,
  index: number,
): MessageCell => {
  const cell: MessageCell = messages.key(index);
  return cell;
};

/**
 * The indexes of the elements of `list`. Only the list's length is read
 * through the list: an element read through it is read under the list's
 * schema, where one the schema doesn't accept refuses the whole computation
 * reading it.
 */
const indexesOf = (
  list: Cell<MessagesValue> | Cell<ReactionsValue>,
): number[] =>
  Array.from({ length: (list.get() ?? []).length }, (_, index) => index);

/**
 * The value of `cell`, or `undefined` where it lacks a field its schema
 * requires or holds one of `fields` of a type the schema doesn't accept. A
 * field like that, read as part of the whole list holding the value or of the
 * whole value, refuses the whole computation reading it. So the value is read
 * as the value of `cell`, the cell for its element of the list, rather than
 * off the list's value, and each of `fields` as the value of the cell for
 * that field, where it reads as `undefined` instead.
 */
const readableRecord = <T extends object>(
  cell: Cell<T>,
  fields: readonly (keyof T & string)[],
): T | undefined => {
  const record = cell.get();
  if (record === undefined) return undefined;
  return fields.every((field) => cell.key(field).get() !== undefined)
    ? record
    : undefined;
};

/**
 * The stored message `message`, or `undefined` where it lacks a field its
 * schema requires or holds a `sentAt` or a `body` of a type the schema doesn't
 * accept (see `readableRecord()`).
 */
const readableMessage = (message: MessageCell): MessageRecord | undefined =>
  readableRecord(message, ["sentAt", "body"]);

/** A reaction the room can read, and its place in its message's reactions. */
export interface ReadableReaction {
  /** The reaction, as the element of its message's reactions. */
  cell: Cell<ChatReaction>;

  /** Its value. */
  record: ChatReaction;
}

/**
 * Every reaction of `list` the room can read, in the order added: each with
 * every field `ChatReaction` requires, an `emoji` and a `sentAt` of the types
 * it gives them (see `readableRecord()`), and a `reactorProfile` that is a
 * link. A reaction it can't read is one no handler stores, and is left out, so
 * the other reactions don't depend on it.
 */
export const readableReactions = (
  list: Cell<ReactionsValue>,
): ReadableReaction[] =>
  indexesOf(list).flatMap((index): ReadableReaction[] => {
    const cell: Cell<ChatReaction> = list.key(index);
    const record = readableRecord(cell, ["emoji", "sentAt"]);
    if (record === undefined) return [];
    // Read as its own cell's value, a `reactorProfile` is a cell either way:
    // over what it links where it is a link, and over itself where it isn't,
    // one that refuses any read of it through the reaction. The field is
    // addressed in the reaction's own document, where a cell over itself has
    // the field's own link.
    const reactor = cell.resolveAsCell().key("reactorProfile");
    return reactor.equalLinks(reactor.get()) ? [] : [{ cell, record }];
  });

/**
 * Every stored message of `messages` the room can read (see
 * `readableMessage()`), as an entry, with the authors among them, in one walk
 * of the list. A message it can't read is one no handler stores, and has no
 * entry, so the other messages' entries don't depend on it. It writes nothing,
 * which its parameter declares by being a `Cell` where `MessagesCell` is a
 * `Writable`: a computation that hands a cell to a helper of another module is
 * scheduled as a writer of that cell when the helper's parameter is a
 * `Writable`.
 */
export const messageEntries = (
  messages: Cell<MessagesValue>,
): MessageEntries => {
  const authorKeys = new Set<string>();
  const authors: ProfileCell[] = [];
  const records = new Map<string, MessageRecord>();
  let legacyReplies = 0;
  const entries = indexesOf(messages).flatMap(
    (index): MessageEntry[] => {
      // The message is read at its place in the list, under the list's own
      // element schema; the cell its link resolves to only names its
      // document. That cell keeps the schema of the program that sent the
      // message (see `messageInRoom()`).
      const element = cellAt(messages, index);
      const record = readableMessage(element);
      if (record === undefined) return [];
      const cell = element.resolveAsCell();
      const key = entityKeyOf(cell);
      if (key === undefined) return [];
      records.set(key, record);
      const reply = record.replyTo;
      const thread = reply?.thread === undefined
        ? undefined
        : viewKeyOf(reply.thread);
      const quotes = reply?.quotes === undefined
        ? undefined
        : viewKeyOf(reply.quotes);
      const legacy = reply !== undefined && thread === undefined &&
        quotes === undefined;
      if (legacy) legacyReplies++;
      const item: ViewItem = {
        key,
        sentAt: nsecOf(record.sentAt),
        ...(reply === undefined || (legacy && reply.shownIn !== "thread")
          ? {}
          : {
            replyTo: {
              ...(thread === undefined ? {} : { thread }),
              ...(quotes === undefined ? {} : { quotes }),
              shownIn: reply.shownIn,
            },
          }),
      };
      const author = record.authorProfile;
      const authorKey = author === undefined ? undefined : profileKeyOf(author);
      if (author !== undefined && authorKey !== undefined) {
        if (!authorKeys.has(authorKey)) {
          authorKeys.add(authorKey);
          authors.push(author);
        }
      }
      return [{
        ...item,
        cell,
        inMain: isInMain(item),
        live: !isDeleted(record),
        ...(authorKey === undefined ? {} : { authorKey }),
      }];
    },
  );
  return { entries, authors, records, legacyReplies };
};

/** What `messageRightsOf()` reads of a message: its author and its body. */
export type RightsFacts = Pick<MessageRecord, "authorProfile" | "body">;

/** Whether a message is deleted, by its sender or by obliteration. */
export const isDeleted = (
  record: Pick<RepliedMessage, "body"> | undefined,
): boolean => record === undefined || typeof record.body !== "string";

/**
 * Whether the principal this code runs for holds OWNER in the room's space,
 * which `cell` lives in: the event's actor in a handler, the viewer in a
 * computation (see `spaceAccess()`).
 */
export const isOwnerOf = (cell: Cell<unknown>): boolean =>
  spaceAccess(cell) === "OWNER";

/** Whether the authenticated actor wrote the record's current contents. */
const isActorAuthor = (record: Cell<unknown>): boolean => {
  const actor = currentPrincipal();
  return actor !== undefined && principalOf(record, "authored-by") === actor;
};

/** What one person may do to one message. */
export interface MessageRights {
  /** Whether they may record a new version of it. */
  canEdit: boolean;

  /** Whether they may delete it. */
  canDelete: boolean;

  /** Whether they may obliterate it. */
  canObliterate: boolean;
}

/** The rights of someone who may do nothing to a message. */
export const NO_MESSAGE_RIGHTS: MessageRights = {
  canEdit: false,
  canDelete: false,
  canObliterate: false,
};

/**
 * What a person may do to the message `record`, given `isAuthor`, in a
 * room of `kind`, given whether they hold OWNER in the room's space and
 * whether the room lets its OWNERs obliterate. Only the message's author may
 * edit or delete it, and in a direct room they may obliterate it too. An OWNER
 * may obliterate any message while `ownersMayObliterate` holds, and otherwise
 * gains nothing over anyone else: never an edit or a deletion of someone
 * else's message. A deleted message takes nothing further but obliteration,
 * and an obliterated one, which names no author, takes nothing. Handlers
 * establish `isAuthor` from the authenticated actor; displayed rights use
 * the selected profile's verified owner and may differ from what a handler
 * permits.
 */
export const messageRightsOf = (
  record: RightsFacts | undefined,
  isAuthor: boolean,
  kind: ChatRoomKind,
  isOwner: boolean,
  ownersMayObliterate: boolean,
): MessageRights =>
  rightsOf(
    isAuthor,
    !isDeleted(record),
    record?.authorProfile !== undefined,
    kind,
    isOwner,
    ownersMayObliterate,
  );

/**
 * `messageRightsOf()`, from the facts it decides by: whether the person is the
 * message's author, whether the message is live, and whether it still names
 * an author. The room derives every message's rights from its entries this
 * way, and reads two plain values of each entry rather than its record.
 */
export const rightsOf = (
  isAuthor: boolean,
  live: boolean,
  hasAuthor: boolean,
  kind: ChatRoomKind,
  isOwner: boolean,
  ownersMayObliterate: boolean,
): MessageRights => ({
  canEdit: live && isAuthor,
  canDelete: live && isAuthor,
  canObliterate: hasAuthor &&
    ((isOwner && ownersMayObliterate) || (kind === "direct" && isAuthor)),
});

/**
 * Whether the viewer can send, edit, delete, and react in the room whose
 * messages are `messages`: their profile resolves, and the room's space grants
 * them WRITE or OWNER. A level not known yet (`undefined`) is not a grant.
 * `messages` only names the room's space, and is a `Cell` for the reason
 * `messageEntries()` gives.
 */
export const canActIn = (
  messages: Cell<unknown>,
  myProfile: ProfileCell | undefined,
): boolean => {
  const level = spaceAccess(messages);
  return myProfile?.get() !== undefined &&
    (level === "WRITE" || level === "OWNER");
};

//
// Writers
//

/**
 * An event on one of the room's streams. Each stream's event carries the
 * fields its act needs. A rendered control sends the text it holds as
 * `target.value`.
 */
export interface RoomStreamEvent {
  /** The text to send, or to record as a message's new version. */
  body?: string;

  /** The thread a sent message joins, and what it quotes. */
  replyTo?: StoredReply;

  /**
   * The title a sent message gives the thread it joins, which the thread
   * takes when it has none yet.
   */
  threadTitle?: string;

  /** The files a sent message attaches, as entries of its space's store. */
  attachments?: Cell<FileEntry>[];

  /** The message acted on. */
  message?: MessageCell;

  /** The reaction removed, one of the message's. */
  reaction?: Cell<ChatReaction>;

  /** A single emoji. */
  emoji?: string;

  /** A rendered control's text. */
  readonly target?: {
    readonly value?: string;
    readonly dataset?: {
      readonly draftRevision?: string;
      readonly threadKey?: string;
    };
  };
}

/** A file a composer is attaching: the request adding it to the store. */
export interface ComposerAttachment {
  /** The request's id, under which the store records its outcome. */
  requestId: string;

  /** The name the file had, which the request asked for. */
  name: string;
}

/**
 * A file taken out of a composer before a send, whose entry the composer is
 * removing from the store again: the request adding it, and whether the
 * composer has sent the store's `remove` for the entry yet, under
 * `removalRequestId()` of that request.
 */
export interface TakenOutAttachment extends ComposerAttachment {
  /** Whether the composer has sent the store's `remove` for the entry. */
  removing?: boolean;
}

/** A composer's exact text and the edit that produced it. */
export interface ComposerDraft {
  /** The text. */
  value: string;

  /** The edit that produced it, as the composer's field names it. */
  revision: string;
}

/**
 * Where a rendered composer keeps its reply, its open thread, and its
 * attachments. Its draft is a cell of its own, which no derivation reads, so
 * typing changes nothing the room derives.
 */
export interface ComposerState {
  /** The message the next send replies to in the main conversation. */
  replyTo?: MessageCell;

  /**
   * The files the next send attaches, in the order they were picked, each as
   * the request adding it to the space's store.
   */
  attaching?: ComposerAttachment[];

  /**
   * The files taken out of the composer whose removal from the store has not
   * settled: each whose `add` has yet to answer, whose `remove` has yet to
   * answer, or whose `remove` the store refused, which the composer shows
   * until the person dismisses it.
   */
  takenOut?: TakenOutAttachment[];

  /**
   * The thread shown beside the conversation, by its root, read as a message
   * a reply names is.
   */
  thread?: Cell<RepliedMessage>;

  /** The message of the open thread the next send there answers. */
  threadQuotes?: MessageCell;
}

/** The cell holding a reader's composer state. */
export type ComposerCell = Writable<
  ComposerState | Default<Record<PropertyKey, never>>
>;

/**
 * The editor a reader has open: the message it edits, and the cell of that
 * message's row that says whether the row's editor shows.
 */
export interface OpenEditor {
  /** The message being edited. */
  message: MessageCell;

  /** Whether the message's row shows its editor. */
  open: Writable<boolean>;
}

/** The cell holding a reader's open editor; it holds none while none is open. */
export type OpenEditorCell = Writable<OpenEditor | undefined>;

/** What a room asks of its viewer's manager's `joinRoom`: the room itself. */
export interface JoinRoomRequest {
  /** The root explicitly declaring a room held inside a container. */
  container?: Cell<ChatContainer>;

  /** The room the viewer has joined. */
  room: Cell<ChatRoomLink>;

  /**
   * Whether the viewer joined the room by sending a message or a reaction, as
   * `JoinedEvent` says.
   */
  messageAct?: boolean;

  /**
   * Where the conversation stands after the viewer's message, as
   * `JoinedEvent` says; absent for any other join.
   */
  activity?: ChatRoomActivity;
}

/** What a room's write tells `tellManagerJoined` of how the viewer joined. */
export interface JoinedEvent {
  /**
   * Whether the write was a message or a reaction. One comes with every such
   * write and none changes the room's title, so the manager leaves the title
   * its catalog lists the room under as it is; any other join brings that
   * title up to the room's.
   */
  messageAct?: boolean;

  /**
   * Where the conversation stands once the viewer's message is recorded: how
   * many messages the room holds, and the message's own `sentAt`. Only a
   * message sends it, so the viewer's manager can note the room's activity
   * without reading the room.
   */
  activity?: ChatRoomActivity;
}

/**
 * Whether `catalog` keeps the room in `space` as one of its user's chats; a
 * catalog that doesn't read as one keeps none.
 */
export const listsRoomIn = (
  catalog: unknown,
  space: string | undefined,
): boolean => {
  if (!isSharedSpaceCatalog(catalog) || space === undefined) return false;
  const entry = catalog.entries[space];
  return entry?.kind === CHAT_ROOM_OFFER_KIND && entry.state === "saved";
};

/** What every message and reaction act is bound to. */
export interface ActState {
  /** The viewer's profile, which holds no value until it resolves. */
  myProfile: ProfileCell | undefined;
}

/** What every send is bound to. */
export interface SendState extends ActState {
  /** The room's messages, which a send pushes its message onto. */
  messages: MessagesCell;

  /**
   * Tells the viewer's manager the viewer has joined the room, as
   * `tellManagerJoined` does, in an event of its own; absent where nothing is
   * told. The act's own transaction reads nothing of the manager, which can
   * carry a label the room's space doesn't admit.
   */
  joined?: Stream<JoinedEvent>;
}

/** What a rendered composer's send is bound to. */
export interface ComposerSendState extends SendState {
  /**
   * The reader's composer state, whose reply and attachments the send takes
   * and ends.
   */
  composer: ComposerCell;

  /** The composer's own draft; absent for a send that has none to clear. */
  draft?: Writable<ComposerDraft | undefined>;

  /**
   * The space's file store, whose outcomes say which entry each attachment's
   * request added; absent while the space keeps none.
   */
  store?: Cell<FileStoreOutput>;
}

/**
 * What a send that may title the thread it joins is bound to, beside what
 * every send is.
 */
export interface TitlingState {
  /**
   * What the room keeps about its threads, where a send that joins a thread
   * with no title yet records the title it carries.
   */
  threadInfo: ThreadInfoCell;
}

/** What `commitSend` is bound to. */
export interface EventSendState extends SendState, TitlingState {}

/** What a rendered thread composer's send is bound to. */
export interface ThreadSendState extends ComposerSendState, TitlingState {
  /** Where the reply is shown. */
  shownIn: ShownIn;
}

/** What a rendered message's reply control is bound to. */
export interface ReplyState extends SendState {
  /** The message replied to. */
  message: MessageCell;

  /** Where the reply is shown. */
  shownIn: ShownIn;
}

/** What an act on one of the room's messages is bound to. */
export interface MessageActState extends ActState {
  /**
   * One of the room's records, which names the room's space: an act takes a
   * message of that space and no other, and reads nothing of the record.
   */
  room: Cell<unknown>;

  /** A rendered control's message, the one acted on. */
  message?: MessageCell;
}

/** What `commitEdit` is bound to. */
export interface EditState extends MessageActState {
  /**
   * Whether a rendered row shows its editor, which an edit of the row's
   * `message` closes.
   */
  editing?: Writable<boolean>;

  /**
   * The reader's open editor, which an edit of the message it names closes;
   * absent where the reader has none to close.
   */
  openEditor?: OpenEditorCell;
}

/** What `openEditorOf` is bound to. */
export interface OpenEditorState {
  /** The row's message. */
  message: MessageCell;

  /** Whether the row shows its editor. */
  editing: Writable<boolean>;

  /**
   * The reader's open editor, which opening this one replaces; absent, the
   * row's editor opens beside any other.
   */
  openEditor?: OpenEditorCell;
}

/** What `commitObliterate` is bound to. */
export interface ObliterateState extends MessageActState {
  /** The room's kind. */
  kind: ChatRoomKind;

  /**
   * Whether the room lets an OWNER of its space obliterate any message;
   * absent, it doesn't.
   */
  ownersMayObliterate?: boolean;
}

/** What `commitDeleteReaction` is bound to, and `commitSendReaction` too. */
export interface ReactionState extends MessageActState {
  /** A rendered control's emoji. */
  emoji?: string;
}

/** What `commitDeleteReaction` is bound to. */
export interface DeleteReactionState extends MessageActState {
  /** A reaction of the viewer's, the one removed. */
  reaction?: Cell<ChatReaction>;

  /**
   * A rendered tally's emoji. Where neither the event nor the binding names
   * a reaction, the one removed is the actor's own with this emoji.
   */
  emoji?: string;
}

/** What `commitSendReaction` is bound to. */
export interface AddReactionState extends ReactionState {
  /** A rendered reaction picker's open state, closed by a reaction. */
  pickerOpen?: Writable<boolean>;

  /** Whether this binding closes `pickerOpen`, which only a picker binds. */
  closesPicker?: boolean;

  /** Tells the viewer's manager the viewer has joined, as `SendState` says. */
  joined?: Stream<JoinedEvent>;
}

/** The part of the viewer's manager `tellManagerJoined` reaches. */
export interface JoiningManager {
  /** Makes a room the viewer has joined one of their chats. */
  joinRoom?: Stream<JoinRoomRequest>;
}

/** What `tellManagerJoined` is bound to. */
export interface ManagerJoinState {
  /**
   * Whether the room is one a manager can take the viewer into: it names
   * itself, and is standalone or its container's declared conversation.
   * Absent, it isn't. It says nothing of the manager, so that what the room
   * stores reads nothing of a manager that can carry a label the room's space
   * doesn't admit.
   */
  canJoin?: boolean;

  /** The container's declaration, for a room held inside another space. */
  container?: Cell<ChatContainer>;

  /**
   * The viewer's manager; absent while the viewer has none, or theirs hasn't
   * resolved.
   */
  manager?: JoiningManager;

  /** The room itself, as the viewer's manager links it. */
  self?: Cell<ChatRoomLink>;
}

/**
 * Tells the viewer's manager the viewer has joined the room. The manager's
 * own event checks its private catalog, so catalog reads stay in the
 * manager's event. For an already listed room it changes no membership, and
 * brings the title its catalog lists the room under, and where the
 * conversation stands, up to the room's, except for a join marked
 * `messageAct`, which leaves the title as it is, and notes where a message
 * leaves the conversation. A room's acts send it an event once they have
 * recorded what the viewer wrote, saying whether that was a message or a
 * reaction, and for a message where it leaves the conversation, which it
 * passes on.
 *
 * The manager is read here, as a value, rather than by what the room stores:
 * a stream bound to a manager that isn't there still reads as present, so
 * only the manager's own value says whether it has a `joinRoom`, and this
 * event writes nothing in the room's space.
 */
export const tellManagerJoined = handler<JoinedEvent, ManagerJoinState>(
  (event, { canJoin, container, manager, self }) => {
    // The room decides first, so a room the viewer can't join reads nothing
    // of the manager.
    if (canJoin !== true || self === undefined) return;
    const joinRoom = manager?.joinRoom;
    if (joinRoom === undefined) return;
    joinRoom.send({
      room: self,
      ...(container !== undefined && { container }),
      ...(event?.messageAct === true ? { messageAct: true } : {}),
      ...(event?.activity !== undefined && { activity: event.activity }),
    });
  },
);

/**
 * The profile `myProfile` resolves to, once it holds a value; `undefined`
 * until it does.
 */
const resolvedProfile = (
  myProfile: ProfileCell | undefined,
): ProfileCell | undefined => {
  const profile = myProfile?.resolveAsCell();
  return profile?.get() === undefined ? undefined : profile;
};

/** The exact text an event sends: its `body`, or a rendered control's. */
const textOf = (event: RoomStreamEvent): string => {
  const text = event?.body ?? event?.target?.value;
  return typeof text === "string" ? text : "";
};

/** Whether `event` carries its text as a string, empty or not. */
const hasTextIn = (event: RoomStreamEvent): boolean =>
  typeof (event?.body ?? event?.target?.value) === "string";

/**
 * The emoji an event sends: its own, the one its control is bound to, or the
 * text typed into a rendered control.
 */
const emojiOf = (event: RoomStreamEvent, bound: string | undefined): unknown =>
  event?.emoji ?? bound ?? event?.target?.value?.trim();

/**
 * Whether `target` is one of the room's messages as far as an act on it, or
 * a reply to it, goes: a message of the space `room`, any of the room's
 * records, lives in. An act on a message elsewhere would apply this room's
 * rules, its kind and its policy, to a message another room's rules govern,
 * and a reply to one would have the room's views read a document of
 * another space.
 */
const isInRoomOf = (room: Cell<unknown>, target: Cell<unknown>): boolean =>
  spaceOf(target) === spaceOf(room);

/** Why an act from a sender whose profile hasn't resolved is refused. */
const NO_PROFILE = "Your profile hasn't loaded yet.";

/** Why an act on, or a reply to, a message the room doesn't hold is refused. */
const NOT_IN_ROOM = "That message isn't in this chat.";

/** Why an act on a deleted message, other than its obliteration, is refused. */
const DELETED = "That message was deleted.";

/** Why a file is refused in a space that keeps no file store yet. */
const NOWHERE_FOR_FILES = "This chat has nowhere to keep files yet.";

/** Why a reply whose links don't fit where it is shown is refused. */
const REPLY_SHAPE =
  "A reply in a thread names the thread's root, and one in the conversation names the message it quotes.";

/** Why a reply naming a message already in a thread as its root is refused. */
const NOT_A_ROOT = "That message is in a thread, so it can't start one.";

/** Why a reply in a thread quoting a message outside it is refused. */
const QUOTE_OUTSIDE_THREAD =
  "A reply in a thread can quote only a message of that thread.";

/** Why a quote in the conversation cannot name a thread-only message. */
const QUOTE_OUTSIDE_MAIN =
  "A reply in the conversation can quote only a message shown there.";

/** Why a thread's title with no text in it is refused. */
const NO_THREAD_TITLE_TEXT = "A thread's title needs some text.";

/** Whether `link` names a message: it is set, and its target holds one. */
const namesMessage = (link: Cell<unknown> | undefined): boolean =>
  link !== undefined && link.get() !== undefined;

/**
 * `reply` as the room stores it, each link resolved to the message's own
 * cell, once the room has checked it: that its links fit where it is shown,
 * that each names one of the room's messages, that its `thread` is in no
 * thread itself, and that a `quotes` beside a `thread` is that thread's root
 * or one of its messages.
 *
 * @throws If any of those doesn't hold.
 */
const checkedReply = (
  messages: MessagesCell,
  reply: StoredReply,
): StoredReply => {
  const root = namesMessage(reply.thread)
    ? reply.thread?.resolveAsCell()
    : undefined;
  const quoted = namesMessage(reply.quotes)
    ? reply.quotes?.resolveAsCell()
    : undefined;
  if (
    root === undefined
      ? quoted === undefined || reply.shownIn !== "main"
      : reply.shownIn === "main"
  ) {
    throw new Error(REPLY_SHAPE);
  }
  for (const target of [root, quoted]) {
    if (target !== undefined && !isInRoomOf(messages, target)) {
      throw new Error(NOT_IN_ROOM);
    }
  }
  if (root !== undefined && namesMessage(root.get()?.replyTo?.thread)) {
    throw new Error(NOT_A_ROOT);
  }
  if (root !== undefined && quoted !== undefined && !equals(quoted, root)) {
    const joined = quoted.get()?.replyTo?.thread;
    if (!namesMessage(joined) || !equals(joined, root)) {
      throw new Error(QUOTE_OUTSIDE_THREAD);
    }
  }
  return {
    ...(root === undefined ? {} : { thread: root }),
    ...(quoted === undefined ? {} : { quotes: quoted }),
    shownIn: reply.shownIn,
  };
};

/**
 * Checks a quote made by the room's own controls at send time. The quoted
 * message must still be live and, for a main reply, shown in the conversation.
 * A thread's root is checked only when it is itself being quoted.
 *
 * @throws If the quoted message is deleted or outside the main conversation.
 */
const checkComposedQuote = (
  message: MessageCell,
  shownIn: StoredReply["shownIn"],
): void => {
  const record = message.get();
  if (isDeleted(record)) throw new Error(DELETED);
  if (shownIn === "main" && record?.replyTo?.shownIn === "thread") {
    throw new Error(QUOTE_OUTSIDE_MAIN);
  }
};

/**
 * The files `links` names, as the attachments of a message sent into the
 * room: each an entry of the space `room`, any of the room's records, lives
 * in, whose bytes are in that space's blob store too, and not removed, and no
 * more of them than the room's policy allows. Each entry is read alone, so a
 * send reads no more of the store than the files it attaches.
 *
 * @throws If there are more than the policy allows, or one names no entry, an
 *   entry outside the room's space, one whose blob is in another space, or a
 *   removed one.
 */
const attachmentsIn = (
  room: Cell<unknown>,
  links: readonly (Cell<FileEntry> | undefined)[] | undefined,
): Cell<FileEntry>[] => {
  if (links === undefined) return [];
  const max = FABRICHAT_POLICY.maxAttachments;
  if (links.length > max) {
    throw new Error(`A message can have at most ${max} attachments.`);
  }
  return links.map((link) => {
    const entry = link?.resolveAsCell();
    if (entry === undefined || !isInRoomOf(room, entry)) {
      throw new Error("That file isn't in this chat's space.");
    }
    const value = entry.get();
    if (value === undefined) throw new Error("That file can't be found.");
    if (value.blob?.space !== spaceOf(room)) {
      throw new Error("That file's bytes aren't in this chat's space.");
    }
    if (value.removedAt !== undefined) {
      throw new Error("That file was removed.");
    }
    return entry;
  });
};

/** A message as the target of an act, and what it holds. */
interface MessageTarget {
  /** The message's own document, which the act writes. */
  target: MessageCell;

  /** Its value, read through the link the act was given. */
  current: MessageRecord | undefined;
}

/**
 * The message `link` names, as the target of an act: one of the room's
 * messages, by `isInRoomOf()`. Its value is read through `link`, under the
 * act's own schema for it: the document `link` resolves to keeps the schema
 * its stored link carries, which is that of the program that sent the
 * message, and a message a later program rewrote, such as its tombstone, may
 * not fit it.
 *
 * @throws If `link` names no message, or one outside the room's space.
 */
const messageInRoom = (
  room: Cell<unknown>,
  link: MessageCell | undefined,
): MessageTarget => {
  if (link === undefined) throw new Error(NOT_IN_ROOM);
  const target = link.resolveAsCell();
  if (!isInRoomOf(room, target)) throw new Error(NOT_IN_ROOM);
  return { target, current: link.get() };
};

/**
 * Why `messageRightsOf()` refuses an obliteration, for a person to read: the
 * room's `kind` and whether its OWNERs may obliterate decide who may.
 */
const obliterationRefusal = (
  kind: ChatRoomKind,
  ownersMayObliterate: boolean,
): string =>
  kind === "direct"
    ? ownersMayObliterate
      ? "Only an owner of this chat can remove someone else's message."
      : "Only its author can remove a message in this chat."
    : ownersMayObliterate
    ? "Only an owner of this chat can remove a message."
    : "Messages in this chat can't be removed.";

/**
 * Leaves a tombstone of the message at `target`, which holds `current`: its
 * time and what it replies to stay, its body becomes the deleted marker, its
 * attachments and reactions go, and so does its author unless `keepsAuthor`.
 * The whole message is written, where an edit writes its text alone, since
 * only a write of the whole drops a key: a key written `undefined` is present,
 * and an author's link so written reads as a handle to nothing rather than as
 * no author.
 */
const leaveTombstone = (
  { target, current }: MessageTarget & { current: MessageRecord },
  keepsAuthor: boolean,
): void => {
  target.set({
    ...(keepsAuthor && current.authorProfile !== undefined
      ? { authorProfile: current.authorProfile }
      : {}),
    body: { deleted: true },
    sentAt: current.sentAt,
    editedAt: now(),
    ...(current.replyTo === undefined ? {} : { replyTo: current.replyTo }),
  } as SentMessage);
};

/**
 * Pushes a send onto `messages`: the text `event` carries, attaching
 * `attached`, from `myProfile`, joining the thread and quoting the message
 * `reply` names, where it names any, with a reaction list of its own; then
 * `joined` is told. A send that joins a thread with no title yet, carrying a
 * `threadTitle`, gives the thread that title in `threadInfo`.
 *
 * Every handler here takes the event a rendered control of the room sends.
 * A handler checks what the element's write policy does not — whose message
 * it is, and that a message acted on or replied to is one of the room's —
 * and refuses anything else by throwing, with a reason a person can read,
 * before it writes: the run fails and writes nothing, and a send that awaits
 * its handling is rejected with the reason. An act that would change nothing,
 * such as a reaction added twice, writes nothing and succeeds.
 *
 * @throws If the profile hasn't resolved, the send has neither text nor
 *   attachments, its text isn't a string, `attachmentsIn()` refuses its
 *   attachments, `checkedReply()` refuses `reply`, or the send carries a
 *   `threadTitle` it can't record: it joins no thread, it comes from a
 *   control that titles none, the title has no text, or the thread has a
 *   title already.
 */
const sendInto = (
  event: RoomStreamEvent,
  attached: readonly (Cell<FileEntry> | undefined)[] | undefined,
  myProfile: ProfileCell | undefined,
  messages: MessagesCell,
  reply: StoredReply | undefined,
  joined: Stream<JoinedEvent> | undefined,
  threadInfo?: ThreadInfoCell,
): void => {
  const profile = resolvedProfile(myProfile);
  if (profile === undefined) throw new Error(NO_PROFILE);
  const body = textOf(event);
  const attachments = attachmentsIn(messages, attached);
  if (body.trim() === "" && attachments.length === 0) {
    throw new Error("This send has no text in `body`, and no attachments.");
  }
  if (!hasTextIn(event)) throw new Error("This send's `body` isn't text.");
  const stored = reply === undefined
    ? undefined
    : checkedReply(messages, reply);
  const titled = event?.threadTitle === undefined
    ? undefined
    : threadTitleRecord(stored?.thread, threadInfo, event.threadTitle);
  if (titled !== undefined && titled.record.get() !== undefined) {
    throw new Error("This thread has a title already; rename it instead.");
  }
  // A message may link only a list that exists, so the list is made before
  // the message links it.
  const reactions = new Writable<ReactionsValue>([] as ReactionsValue);
  const sentAt = now();
  messages.push({
    authorProfile: profile,
    body,
    ...(attachments.length === 0 ? {} : { attachments }),
    sentAt,
    ...(stored === undefined ? {} : { replyTo: stored }),
    reactions,
  } as SentMessage);
  if (titled !== undefined) {
    titled.record.set(titled.value);
    threadInfo?.addUnique(titled.record);
  }
  joined?.send({
    messageAct: true,
    activity: { count: (messages.get() ?? []).length, newestAt: sentAt },
  });
};

/**
 * The record of the thread `root` roots in `threadInfo`, and what setting its
 * title to `title` stores there.
 *
 * @throws If `root` names no message, `threadInfo` is absent, as for a send
 *   whose control doesn't title threads, or `title` is not a string with
 *   some text in it.
 */
const threadTitleRecord = (
  root: Cell<unknown> | undefined,
  threadInfo: ThreadInfoCell | undefined,
  title: unknown,
): { record: Writable<StoredThreadInfo>; value: StoredThreadInfo } => {
  const key = root === undefined ? undefined : threadInfoKeyOf(root);
  if (root === undefined || key === undefined) {
    throw new Error("Only a send in a thread can give the thread a title.");
  }
  if (threadInfo === undefined) {
    throw new Error("This send can't give a thread a title.");
  }
  const text = typeof title === "string" ? title.trim() : "";
  if (text === "") throw new Error(NO_THREAD_TITLE_TEXT);
  return {
    record: threadInfo.elementById(key),
    value: { root: root.resolveAsCell(), title: text } as StoredThreadInfo,
  };
};

/**
 * Sends a message, from `ChatSendSurface`: the event's text, joining the
 * thread and quoting the message the event's `replyTo` names, and titling a
 * thread it starts with the event's `threadTitle`, where it carries those.
 */
export const commitSend = handler<RoomStreamEvent, EventSendState>(
  (event, { myProfile, messages, threadInfo, joined }) => {
    sendInto(
      event,
      event?.attachments,
      myProfile,
      messages,
      event?.replyTo,
      joined,
      threadInfo,
    );
  },
);

/**
 * The entries the composer's attachments added to `store`, in their order,
 * leaving out any the store refused, which the composer shows as refused. A
 * request's outcome is read by its id alone, so the send reads no more of
 * the store's outcomes than its own.
 *
 * @throws If a request has no outcome yet, so that its file is still being
 *   added, or the composer attaches files to a space with no store.
 */
const composedAttachments = (
  attaching: readonly ComposerAttachment[],
  store: Cell<FileStoreOutput> | undefined,
): Cell<FileEntry>[] => {
  if (attaching.length === 0) return [];
  const requests = store?.resolveAsCell().key("requests");
  if (requests === undefined) throw new Error(NOWHERE_FOR_FILES);
  return attaching.flatMap(({ requestId }) => {
    const outcome = requests.key(requestId).get() as
      | FileRequestOutcome
      | undefined;
    if (outcome === undefined) {
      throw new Error("A file is still being attached.");
    }
    return outcome.status === "done" ? [outcome.entry] : [];
  });
};

/**
 * The request id under which a composer removes the entry that its request
 * `requestId` added. It is the same on every run, so the store acts on one
 * `remove` for an entry however often it is sent, and never on a second one
 * after refusing the first.
 */
export const removalRequestId = (requestId: string): string =>
  `${requestId}-remove`;

/**
 * Whether `outcome`, of a composer's `remove`, leaves the entry out of the
 * store: done, or refused because the store holds no such entry.
 */
const isRemoved = (outcome: FileRequestOutcome): boolean =>
  outcome.status === "done" || outcome.code === "not-found";

/**
 * Helper for the composer's handlers, which moves each file in `takenOut` on
 * as far as the store's outcomes allow, and keeps what is left as the
 * composer's files taken out. A file whose `add` is done has its entry
 * removed with the store's `remove`; one whose `add` was refused added
 * nothing, and one whose removal is done, or found no entry, is removed, and
 * neither is kept. One whose `add` or `remove` has yet to answer is kept, and
 * so is one whose `remove` was refused otherwise, which the composer shows
 * and never sends again, and with no store, which answers nothing, every file
 * is kept. Each request's outcome is read by its id alone.
 */
const settleTakenOut = (
  composer: ComposerCell,
  store: Cell<FileStoreOutput> | undefined,
  takenOut: readonly TakenOutAttachment[],
): void => {
  const target = store?.resolveAsCell();
  const outcomeOf = (requestId: string) =>
    target?.key("requests").key(requestId).get() as
      | FileRequestOutcome
      | undefined;
  const kept = takenOut.flatMap((file): TakenOutAttachment[] => {
    const removalId = removalRequestId(file.requestId);
    if (file.removing === true) {
      const removal = outcomeOf(removalId);
      return removal !== undefined && isRemoved(removal) ? [] : [file];
    }
    const added = outcomeOf(file.requestId);
    if (target === undefined || added === undefined) return [file];
    if (added.status !== "done") return [];
    target.key("remove").send({ requestId: removalId, entry: added.entry });
    return [{ ...file, removing: true }];
  });
  composer.key("takenOut").set(kept.length === 0 ? undefined : kept);
};

/**
 * Sends a rendered composer's text, from `ChatSendSurface`, replying in the
 * main conversation to the message the composer holds, if any, and attaching
 * the files the store added for it. Ends that reply and those attachments, and
 * clears the draft only if it still identifies the submitted edit. Moves the
 * composer's files taken out on, as `settleTakenOut()` does.
 */
export const commitComposerSend = handler<RoomStreamEvent, ComposerSendState>(
  (event, { myProfile, messages, composer, draft, store, joined }) => {
    // A cleared link still reads back as a cell, holding nothing.
    const link = composer.get()?.replyTo;
    const reply = link?.get() === undefined ? undefined : link;
    if (reply !== undefined) checkComposedQuote(reply, "main");
    const attaching = composer.get()?.attaching ?? [];
    const takenOut = composer.get()?.takenOut ?? [];
    sendInto(
      event,
      composedAttachments(attaching, store),
      myProfile,
      messages,
      reply === undefined ? undefined : { quotes: reply, shownIn: "main" },
      joined,
    );
    if (draft !== undefined) clearSubmittedDraft(event, draft);
    if (reply !== undefined) composer.key("replyTo").set(undefined);
    if (attaching.length > 0) composer.key("attaching").set(undefined);
    if (takenOut.length > 0) settleTakenOut(composer, store, takenOut);
  },
);

/** Clears only the submitted edit, within the accepted send's transaction. */
const clearSubmittedDraft = (
  event: RoomStreamEvent,
  cell: Writable<ComposerDraft | undefined>,
): void => {
  const target = cell.resolveAsCell();
  const draft = target.get();
  const revision = event.target?.dataset?.draftRevision;
  if (
    revision !== undefined && draft?.revision === revision &&
    draft.value === textOf(event)
  ) {
    target.set({ value: "", revision });
  }
};

/** One file `cf-file-input` reports it has stored in the blob store. */
export interface UploadedFile {
  /** The blob's id. */
  id: string;

  /** The name the file had. */
  name: string;

  /** The media type the blob was stored with. */
  mediaType: string;

  /** The size of the file, in bytes. */
  size: number;
}

/** The `cf-change` event `cf-file-input` fires after storing files. */
export interface UploadEvent {
  detail?: { files?: UploadedFile[] };
}

/** What a composer's attach control is bound to, as it opens its picker. */
export interface PrepareAttachState {
  /** Creates the space's file store, unless it has one. */
  ensureFileStore: Stream<void>;
}

/** What a composer's attach control is bound to, once files are stored. */
export interface AttachState {
  /** The reader's composer state, whose attachments the control adds to. */
  composer: ComposerCell;

  /** The space's file store, which holds nothing while the space keeps none. */
  store?: Cell<FileStoreOutput>;

  /**
   * Whether the space keeps a store: a link to none still reads as a cell,
   * and reading the store itself to find out would read all of it.
   */
  hasStore: boolean;
}

/** What a composer's control removing an attachment is bound to. */
export interface DropAttachmentState {
  /** The reader's composer state, whose attachment the control removes. */
  composer: ComposerCell;

  /**
   * The space's file store, from which the control removes the entry the
   * request added; absent while the space keeps none.
   */
  store?: Cell<FileStoreOutput>;

  /** The request adding the attachment removed. */
  requestId: string;
}

/** What a composer's control dismissing a refused removal is bound to. */
export interface DismissRemovalState {
  /** The reader's composer state, whose file taken out the control drops. */
  composer: ComposerCell;

  /** The request that added the file whose removal was refused. */
  requestId: string;
}

/**
 * Makes sure the space has a file store before the person picks a file, by
 * sending the room's `ensureFileStore`, which changes nothing where the space
 * has one; `cf-file-input` fires it as it opens the file picker.
 */
export const prepareAttach = handler<unknown, PrepareAttachState>(
  (_event, { ensureFileStore }) => {
    ensureFileStore.send();
  },
);

/**
 * Adds each file `cf-file-input` reports it stored to the space's store,
 * under the name it had or a free one, and to the composer's attachments as
 * the request adding it. The store's outcome for each request says which
 * entry it added, or why it refused, and the composer's send reads that. Each
 * request is named by the event's key and the file's place in it, so every
 * run of one event names the same requests, and the store adds each file once:
 * a file attached again is a new request, whatever became of the last. A run
 * of an event the composer has handled already adds none of its requests to
 * the attachments again: not one they hold, nor one taken out, nor one the
 * store has answered, whose file was sent, taken out or refused since. Moves
 * the composer's files taken out on, as `settleTakenOut()` does.
 *
 * @throws If the space has no store, or the files this run adds would make
 *   more attachments than the room's policy allows.
 */
export const commitAttach = handler<UploadEvent, AttachState>(
  (event, { composer, store, hasStore }) => {
    const files = event?.detail?.files ?? [];
    if (files.length === 0) return;
    const target = hasStore === true ? store?.resolveAsCell() : undefined;
    const space = target === undefined ? undefined : spaceOf(target);
    if (target === undefined || space === undefined) {
      throw new Error(NOWHERE_FOR_FILES);
    }
    const attaching = composer.get()?.attaching ?? [];
    const takenOut = composer.get()?.takenOut ?? [];
    const requests = target.key("requests");
    const held = new Set(
      [...attaching, ...takenOut].map((file) => file.requestId),
    );
    const adding = attachRequests(
      eventKey(),
      files,
      (requestId) =>
        held.has(requestId) || requests.key(requestId).get() !== undefined,
      attaching.length,
      FABRICHAT_POLICY.maxAttachments,
    );
    const added = adding.map(({ requestId, file }) => {
      target.key("add").send({
        requestId,
        name: file.name,
        mediaType: file.mediaType,
        blob: { space, id: file.id },
        size: file.size,
        onConflict: "rename",
      });
      return { requestId, name: file.name };
    });
    composer.key("attaching").set([...attaching, ...added]);
    if (takenOut.length > 0) settleTakenOut(composer, store, takenOut);
  },
);

/**
 * Takes one file out of the composer's attachments, and removes the entry its
 * request added from the store: at once where the request is done, and
 * otherwise once a later run of one of the composer's handlers finds it done,
 * as `settleTakenOut()` does. A request the store refused added nothing to
 * remove.
 */
export const dropAttachment = handler<unknown, DropAttachmentState>(
  (_event, { composer, store, requestId }) => {
    const attaching = composer.get()?.attaching ?? [];
    const dropped = attaching.find((file) => file.requestId === requestId);
    if (dropped === undefined) return;
    const kept = attaching.filter((file) => file.requestId !== requestId);
    const takenOut = composer.get()?.takenOut ?? [];
    composer.key("attaching").set(kept.length === 0 ? undefined : kept);
    settleTakenOut(composer, store, [...takenOut, {
      requestId: dropped.requestId,
      name: dropped.name,
    }]);
  },
);

/**
 * Drops a file taken out of the composer whose removal the store refused, so
 * that the composer stops showing the refusal. The composer never sends that
 * removal again, and the entry stays in the store.
 */
export const dismissRemoval = handler<unknown, DismissRemovalState>(
  (_event, { composer, requestId }) => {
    const takenOut = composer.get()?.takenOut ?? [];
    const kept = takenOut.filter((file) => file.requestId !== requestId);
    composer.key("takenOut").set(kept.length === 0 ? undefined : kept);
  },
);

/**
 * Sends a rendered thread composer's text, from `ChatSendSurface`, into the
 * open thread, quoting the message of the thread the composer holds, if any,
 * and titling the thread with the event's `threadTitle` where it carries one
 * and the thread has none. Ends that quote, and clears the draft only if it
 * still identifies the submitted edit.
 */
export const commitThreadSend = handler<RoomStreamEvent, ThreadSendState>(
  (
    event,
    {
      myProfile,
      messages,
      composer,
      draft,
      shownIn,
      threadInfo,
      joined,
    },
  ) => {
    // A cleared link still reads back as a cell, holding nothing.
    const root = composer.get()?.thread;
    const thread = root?.get() === undefined ? undefined : root;
    const threadKey = thread === undefined
      ? undefined
      : threadInfoKeyOf(thread);
    const submittedThreadKey = event.target?.dataset?.threadKey;
    if (submittedThreadKey !== undefined && submittedThreadKey !== threadKey) {
      throw new Error(
        "The open thread changed. Reopen the thread before sending this draft.",
      );
    }
    const link = composer.get()?.threadQuotes;
    const quotes = link?.get() === undefined ? undefined : link;
    if (quotes !== undefined) checkComposedQuote(quotes, shownIn);
    sendInto(
      event,
      undefined,
      myProfile,
      messages,
      thread === undefined ? undefined : {
        thread,
        ...(quotes === undefined ? {} : { quotes }),
        shownIn,
      },
      joined,
      threadInfo,
    );
    if (draft !== undefined) clearSubmittedDraft(event, draft);
    if (quotes !== undefined) composer.key("threadQuotes").set(undefined);
  },
);

/**
 * Sends a rendered message's reply, from `ChatSendSurface`, quoting the
 * message: in the conversation where the control is bound to show it only
 * there, and otherwise in the thread the message is in, or the one it roots.
 */
export const commitReply = handler<RoomStreamEvent, ReplyState>(
  (event, { myProfile, messages, message, shownIn, joined }) => {
    checkComposedQuote(message, shownIn);
    const own = message.get()?.replyTo?.thread;
    const thread = own?.get() === undefined ? message : own;
    sendInto(
      event,
      undefined,
      myProfile,
      messages,
      shownIn === "main"
        ? { quotes: message, shownIn }
        : { thread, quotes: message, shownIn },
      joined,
    );
  },
);

/**
 * Records a new version of the sender's message, from `ChatEditSurface`: the
 * event's text, in place of the current one, empty only where the message has
 * attachments, which an edit leaves as they are. An edit closes the editor
 * it is bound to where that one edits the same message, and likewise the
 * reader's open editor.
 */
export const commitEdit = handler<RoomStreamEvent, EditState>(
  (event, { myProfile, room, message, editing, openEditor }) => {
    const profile = resolvedProfile(myProfile);
    if (profile === undefined) throw new Error(NO_PROFILE);
    const { target, current } = messageInRoom(
      room,
      event?.message ?? message,
    );
    if (current === undefined || isDeleted(current)) {
      throw new Error(DELETED);
    }
    if (!isActorAuthor(target)) {
      throw new Error("Only its author can edit a message.");
    }
    const body = textOf(event);
    if (
      !hasTextIn(event) ||
      (body.trim() === "" && (current.attachments?.length ?? 0) === 0)
    ) {
      throw new Error("This edit has no text in `body`.");
    }
    target.key("body").set(body);
    target.key("editedAt").set(now());
    if (message !== undefined && equals(message, target)) {
      editing?.set(false);
    }
    const open = openEditor?.get();
    if (open !== undefined && equals(open.message, target)) {
      open.open.set(false);
      openEditor?.set(undefined);
    }
  },
);

/**
 * Opens a row's editor for its reader, and closes the one the reader had
 * open in another row, so a reader has one editor open at a time. A message
 * shown in the main list and in the thread panel has a row in each.
 */
export const openEditorOf = handler<unknown, OpenEditorState>(
  (_, { message, editing, openEditor }) => {
    const open = openEditor?.get();
    if (open !== undefined && !equals(open.open, editing)) {
      open.open.set(false);
    }
    editing.set(true);
    openEditor?.set({ message, open: editing });
  },
);

/**
 * Deletes the sender's message, from `ChatDeleteSurface`: what is left is a
 * tombstone under its author, with no body and no reactions; or, where the
 * room's policy makes deletion obliteration, under no author.
 */
export const commitDelete = handler<RoomStreamEvent, MessageActState>(
  (event, { myProfile, room, message }) => {
    const profile = resolvedProfile(myProfile);
    if (profile === undefined) throw new Error(NO_PROFILE);
    const { target, current } = messageInRoom(
      room,
      event?.message ?? message,
    );
    // Deleted already: there is nothing to delete.
    if (current === undefined || isDeleted(current)) return;
    if (!isActorAuthor(target)) {
      throw new Error("Only its author can delete a message.");
    }
    leaveTombstone(
      { target, current },
      !FABRICHAT_POLICY.deletionIsObliteration,
    );
  },
);

/**
 * Obliterates a message, from `ChatObliterateSurface`, where
 * `messageRightsOf()` lets the sender: what is left is a tombstone under no
 * author, labeled with whoever obliterated it.
 */
export const commitObliterate = handler<RoomStreamEvent, ObliterateState>(
  (event, { room, message, kind, ownersMayObliterate }) => {
    const { target, current } = messageInRoom(
      room,
      event?.message ?? message,
    );
    // Obliterated already, its author gone: there is nothing to remove.
    if (
      current === undefined ||
      (isDeleted(current) && current.authorProfile === undefined)
    ) return;
    const rights = messageRightsOf(
      current,
      isActorAuthor(target),
      kind,
      isOwnerOf(target),
      ownersMayObliterate === true,
    );
    if (!rights.canObliterate) {
      throw new Error(
        obliterationRefusal(kind, ownersMayObliterate === true),
      );
    }
    leaveTombstone({ target, current }, false);
  },
);

/**
 * The reaction list of the message at `target`, which holds `current`, as the
 * cell the message links, or `undefined` where the message links none. It is
 * addressed as a cell rather than read off the message's value: a client
 * addresses a message through the room's public type, where the reactions
 * read as values.
 */
const reactionsOf = (
  { target, current }: MessageTarget,
): ReactionsCell | undefined =>
  current?.reactions === undefined
    ? undefined
    : target.key("reactions").resolveAsCell() as never;

/**
 * Adds the sender's reaction to a message, from `ChatReactSurface`: the
 * event's emoji, the one its control is bound to, or the text typed in. A
 * reaction the sender already has on the message with that emoji is not added
 * again, and the act is done.
 */
export const commitSendReaction = handler<RoomStreamEvent, AddReactionState>(
  (
    event,
    {
      myProfile,
      room,
      message,
      emoji: bound,
      pickerOpen,
      closesPicker,
      joined,
    },
  ) => {
    const profile = resolvedProfile(myProfile);
    if (profile === undefined) throw new Error(NO_PROFILE);
    const emoji = emojiOf(event, bound);
    if (!isSingleEmoji(emoji)) throw new Error("A reaction is a single emoji.");
    const named = messageInRoom(room, event?.message ?? message);
    const list = reactionsOf(named);
    // A send gives every message its reaction list, and a deletion takes it
    // away, so a message without one is a deleted one.
    if (isDeleted(named.current) || list === undefined) {
      throw new Error(DELETED);
    }
    if (closesPicker === true) pickerOpen?.set(false);
    const reactions = (list.get() ?? []) as ChatReaction[];
    const present = reactions.some((reaction) =>
      reaction?.emoji === emoji && equals(reaction.reactorProfile, profile)
    );
    if (!present) {
      list.push(
        { reactorProfile: profile, emoji, sentAt: now() } as SentReaction,
      );
    }
    joined?.send({ messageAct: true });
  },
);

/**
 * The actor's own reaction with `emoji` among those `list` holds, as each
 * reaction's label names its author; `undefined` where they have none, or
 * `emoji` names none. Each reaction is addressed as its element of the list
 * and only its `emoji` is read. `readableReactions()` does not serve here:
 * it tells a reaction whose `reactorProfile` is a link by reading the field
 * as a cell, and a handler reaches `list` through the link its message
 * stores, whose schema says of no field that it reads as a cell, so there
 * every reaction would read as one without a link.
 */
const ownReactionWith = (
  list: ReactionsCell,
  emoji: string | undefined,
): Cell<ChatReaction> | undefined => {
  if (emoji === undefined) return undefined;
  for (const index of indexesOf(list)) {
    const cell: Cell<ChatReaction> = list.key(index);
    if (cell.key("emoji").get() === emoji && isActorAuthor(cell)) return cell;
  }
  return undefined;
};

/**
 * Removes the sender's reaction, from `ChatReactSurface`: the reaction the
 * event or the binding names, by its cell, or else the sender's own with the
 * emoji the binding names, from the reactions of the message the event or
 * the binding names. One no longer on the message removes nothing.
 */
export const commitDeleteReaction = handler<
  RoomStreamEvent,
  DeleteReactionState
>(
  (event, { myProfile, room, message, reaction, emoji }) => {
    const profile = resolvedProfile(myProfile);
    if (profile === undefined) throw new Error(NO_PROFILE);
    const named = messageInRoom(room, event?.message ?? message);
    const list = reactionsOf(named);
    // A send gives every message its reaction list, and a deletion takes it
    // away, so a message without one is a deleted one.
    if (isDeleted(named.current) || list === undefined) {
      throw new Error(DELETED);
    }
    const given = event?.reaction ?? reaction;
    const removed = (given ?? ownReactionWith(list, emoji))?.resolveAsCell();
    if (removed === undefined) {
      // The sender's reaction with the emoji is no longer there.
      if (given === undefined && emoji !== undefined) return;
      throw new Error("This names no reaction.");
    }
    const record = removed.get();
    // One no longer there, which reads as none, removes nothing.
    if (record === undefined) return;
    if (!isActorAuthor(removed)) {
      throw new Error("Only the person who reacted can remove a reaction.");
    }
    list.removeByValue(removed);
  },
);

/**
 * An event on the room's `setTitle`. A rendered control sends the text it
 * holds as `target.value`, and no request id, which the room then mints.
 */
export interface SetTitleEvent {
  /**
   * Chosen by the sender, and unique among its retitles. The outcome is
   * recorded under it, and sending the same event again with it changes
   * nothing.
   */
  requestId?: string;

  /** The new title. */
  title?: string;

  /** A rendered control's text. */
  readonly target?: { readonly value?: string };
}

/** What `commitSetTitle` is bound to. */
export interface SetTitleState {
  /**
   * The room's title as a member last set it; absent for a room whose title
   * no member sets.
   */
  titles?: TitlesCell;

  /**
   * Whether the room is one a manager created in a space of its own. A
   * space's own chat is shown by its space's name.
   */
  ownSpace: boolean;

  /** The room's messages, which name the room's space. */
  messages: MessagesCell;

  /** The sender's retitles' outcomes. */
  outcomes: TitleRequestsCell;

  /**
   * Why the reader's latest retitle was refused, which the rendered control
   * shows; empty once one takes effect.
   */
  refusal: Writable<string>;

  /**
   * Tells the viewer's manager the viewer has joined the room, as
   * `tellManagerJoined` does, in an event of its own, which brings the title
   * the manager's catalog lists the room under up to the new one; absent where
   * nothing is told. The retitle's own transaction reads nothing of the
   * manager.
   */
  joined?: Stream<JoinedEvent>;
}

/**
 * Sets the room's title, which every member shares, from a trusted gesture on
 * `ChatRetitleSurface`. Any member who can write in the room may, in a group
 * room or a direct one. The outcome is recorded under the event's
 * `requestId` in the sender's own outcomes, and a refusal leaves the title as
 * it is. A retitle that takes effect then tells the sender's manager, as a
 * write in the room does, so the catalog lists the room under the new title.
 */
export const commitSetTitle = handler<SetTitleEvent, SetTitleState>(
  (event, { titles, ownSpace, messages, outcomes, refusal, joined }) => {
    const requestId = event?.requestId ?? eventKey();
    if (outcomes.key(requestId).get() !== undefined) return;
    const refuse = (code: SetTitleRefusalCode, reason: string): void => {
      outcomes.key(requestId).set({ status: "refused", reason, code });
      refusal.set(reason);
    };
    if (!ownSpace || titles === undefined) {
      refuse("fixed-title", "This chat is named by its space.");
      return;
    }
    // A level not known yet is left to the space's own access list, which
    // refuses the write where it doesn't admit it.
    const level = spaceAccess(messages);
    if (
      currentPrincipal() === undefined || level === "none" || level === "READ"
    ) {
      refuse("not-member", "You can't write in this chat.");
      return;
    }
    const proposed = event?.title ?? event?.target?.value;
    const title = typeof proposed === "string" ? proposed.trim() : "";
    if (title === "") {
      refuse("invalid-title", "A chat's title needs some text.");
      return;
    }
    const record = titles.elementById(TITLE_KEY);
    record.set({ title } as StoredTitle);
    titles.addUnique(record);
    outcomes.key(requestId).set({ status: "done" });
    refusal.set("");
    joined?.send({});
  },
);

/**
 * An event on the room's `setThreadTitle`. A rendered control sends the text
 * it holds as `target.value`, and no request id, which the room then mints,
 * and no root, which the control's own binding names.
 */
export interface SetThreadTitleEvent {
  /**
   * Chosen by the sender, and unique among its thread retitles. The outcome
   * is recorded under it, and sending the same event again with it changes
   * nothing.
   */
  requestId?: string;

  /** The root of the thread retitled. */
  root?: MessageCell;

  /** The new title. */
  title?: string;

  /** A rendered control's text. */
  readonly target?: { readonly value?: string };
}

/** What `commitSetThreadTitle` is bound to. */
export interface SetThreadTitleState {
  /** What the room keeps about its threads. */
  threadInfo: ThreadInfoCell;

  /** The room's messages, which name the room's space. */
  messages: MessagesCell;

  /**
   * The reader's composer state, whose open thread a rendered control
   * retitles. An event's `root` stands in its place.
   */
  composer?: ComposerCell;

  /** The sender's thread retitles' outcomes. */
  outcomes: ThreadTitleRequestsCell;

  /**
   * Why the reader's latest thread retitle was refused, which the rendered
   * control shows; empty once one takes effect.
   */
  refusal: Writable<string>;
}

/**
 * Sets the title of one of the room's threads, which every member shares,
 * from a trusted gesture on `ChatRetitleSurface`. Any member who can write in
 * the room may, as `commitSetTitle` admits a retitle of the room. The thread
 * is named by its root, a message of the room in no thread itself, which
 * needn't hold a reply yet. The outcome is recorded under the event's
 * `requestId` in the sender's own outcomes, and a refusal leaves the title as
 * it is.
 */
export const commitSetThreadTitle = handler<
  SetThreadTitleEvent,
  SetThreadTitleState
>((event, { threadInfo, messages, composer, outcomes, refusal }) => {
  const requestId = event?.requestId ?? eventKey();
  if (outcomes.key(requestId).get() !== undefined) return;
  const refuse = (code: SetThreadTitleRefusalCode, reason: string): void => {
    outcomes.key(requestId).set({ status: "refused", reason, code });
    refusal.set(reason);
  };
  // A level not known yet is left to the space's own access list, which
  // refuses the write where it doesn't admit it.
  const level = spaceAccess(messages);
  if (
    currentPrincipal() === undefined || level === "none" || level === "READ"
  ) {
    refuse("not-member", "You can't write in this chat.");
    return;
  }
  const named = event?.root ?? composer?.get()?.thread;
  const target = namesMessage(named) ? named?.resolveAsCell() : undefined;
  if (
    target === undefined || !isInRoomOf(messages, target) ||
    namesMessage(target.get()?.replyTo?.thread)
  ) {
    refuse("not-a-root", "That message can't start a thread here.");
    return;
  }
  const proposed = event?.title ?? event?.target?.value;
  const title = typeof proposed === "string" ? proposed.trim() : "";
  if (title === "") {
    refuse("invalid-title", NO_THREAD_TITLE_TEXT);
    return;
  }
  const { record, value } = threadTitleRecord(target, threadInfo, title);
  record.set(value);
  threadInfo.addUnique(record);
  outcomes.key(requestId).set({ status: "done" });
  refusal.set("");
});

/** A request that opens, moves, or closes one of a session's windows. */
export interface RoomWindowEvent {
  /** Chosen by the client; shown in the window once an open is fulfilled. */
  requestId: string;

  /** The window to set or close, chosen by the client. */
  windowId: string;

  /** The root of the thread to show; absent for the main conversation. */
  root?: MessageCell;

  /** Which end of its view the window holds; required to open one. */
  from?: WindowAnchor;

  /** The most messages to show, capped by the room's `maxWindowCount`. */
  count?: number;
}

/** What `commitWindow` is bound to. */
export interface WindowActState {
  /** Whether the binding opens (or moves) a window, or closes one. */
  op: "open" | "close";

  /** The room's messages, which the binding reads and never writes. */
  messages: Cell<MessagesValue>;

  /** The session's windows. */
  windows: WindowsCell;
}

/**
 * The view of `messages` a window shows, oldest first: the main
 * conversation's, or, where `root` names one, the thread it roots, the root's
 * own cell first. `undefined` where `root` names no message of the room's main
 * conversation, in the room's space, or one that is in a thread itself, which
 * roots none.
 */
const windowView = (
  messages: Cell<MessagesValue>,
  root: MessageCell | undefined,
): MessageCell[] | undefined => {
  const { entries } = messageEntries(messages);
  if (root === undefined) {
    return entries.filter((entry) => entry.inMain).map((entry) => entry.cell);
  }
  const key = isInRoomOf(messages, root) ? viewKeyOf(root) : undefined;
  const rootEntry = entries.find((entry) => entry.key === key);
  if (
    key === undefined || rootEntry === undefined || !rootEntry.inMain ||
    rootEntry.replyTo?.thread !== undefined
  ) {
    return undefined;
  }
  return [
    rootEntry.cell,
    ...entries.filter((entry) => entry.replyTo?.thread === key).map((entry) =>
      entry.cell
    ),
  ];
};

/** `from` as a `WindowAnchor`, or `undefined` for anything else. */
const windowAnchorOf = (from: unknown): WindowAnchor | undefined => {
  if (typeof from !== "object" || from === null) return undefined;
  const anchor = from as Record<string, unknown>;
  if (anchor.before === "end") return { before: "end" };
  if (anchor.after === "start") return { after: "start" };
  return undefined;
};

/**
 * Opens, moves, or closes one of the sending session's windows onto the
 * messages: sets it to the run of its view `from` and `count` name, or
 * removes it. It changes nothing but that session's windows, so it keeps no
 * request memory: repeating a request sets or removes the same window again. A
 * request it can't fulfill (no window to close, no end to hold, a root that
 * roots no thread, a session at `maxOpenWindows` opening another) changes
 * nothing.
 *
 * A room's stored result can hold, at `messages/windows`, a writer claim
 * naming this handler, and a release keeps every stored claim: a room set up
 * with that claim can take no program whose result leaves the position
 * without the session's windows, which only this handler writes.
 */
export const commitWindow = handler<RoomWindowEvent, WindowActState>(
  (event, { op, messages, windows }) => {
    const windowId = event?.windowId;
    if (typeof windowId !== "string" || windowId === "") return;
    const current = (windows.get() ?? {}) as ChatMessageWindows;
    if (op === "close") {
      if (!Object.hasOwn(current, windowId)) return;
      windows.set(
        Object.fromEntries(
          Object.entries(current).filter(([id]) => id !== windowId),
        ) as WindowsValue,
      );
      return;
    }
    const requestId = event?.requestId;
    if (typeof requestId !== "string") return;
    if (
      !Object.hasOwn(current, windowId) &&
      Object.keys(current).length >= FABRICHAT_POLICY.maxOpenWindows
    ) {
      return;
    }
    const anchor = windowAnchorOf(event?.from);
    if (anchor === undefined) return;
    const root = event?.root?.resolveAsCell();
    const view = windowView(messages, root);
    if (view === undefined) return;
    const slice = windowSlice(
      view.length,
      anchor,
      windowCount(event?.count, FABRICHAT_POLICY.maxWindowCount),
    );
    windows.key(windowId).set({
      requestId,
      ...(root === undefined ? {} : { root: view[0] }),
      messages: view.slice(slice.start, slice.end),
      hasOlder: slice.hasOlder,
      hasNewer: slice.hasNewer,
    });
  },
);
