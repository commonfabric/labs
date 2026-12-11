/**
 * The FabriChat records, and the parts of the contracts that don't depend on
 * how a room stores its messages: the reviewed surfaces, recorded times,
 * profiles, a room's records and requests, how a message's reactions tally,
 * and the manager's records, which `docs/specs/fabrichat/` states under the
 * same names; and the displays an element shown by a prop takes, as
 * `docs/common/patterns/conditional.md` describes. `room-records.tsx` defines
 * the records a room stores, and `room.tsx` the room's own output types over
 * them.
 *
 * Every recorded time is a `FabricEpochNsec`, the handler clock's reading when
 * the room made the record, which two records can share. Times are compared
 * through `nsecOf()`.
 */
import {
  type Cell,
  type DID,
  equals,
  FabricDurationNsec,
  FabricEpochNsec,
  isWellFormedDID,
  type Stream,
} from "commonfabric";
import type { FileEntry } from "../fabrifile/schemas.tsx";
import type { FileStoreRecord } from "../fabrifile/store.tsx";
import type { ProfileInbox } from "../profile-home/profile-home.tsx";

//
// Reviewed surfaces
//

/** The reviewed surface a message is sent from. */
export const CHAT_SEND_SURFACE = "ChatSendSurface";

/** The reviewed action sending a message is, on `CHAT_SEND_SURFACE`. */
export const CHAT_SEND_ACTION = "ChatSend";

/** The reviewed surface a message is edited from. */
export const CHAT_EDIT_SURFACE = "ChatEditSurface";

/** The reviewed action editing a message is, on `CHAT_EDIT_SURFACE`. */
export const CHAT_EDIT_ACTION = "ChatEdit";

/** The reviewed surface a message is deleted from. */
export const CHAT_DELETE_SURFACE = "ChatDeleteSurface";

/** The reviewed action deleting a message is, on `CHAT_DELETE_SURFACE`. */
export const CHAT_DELETE_ACTION = "ChatDelete";

/** The reviewed surface a message is obliterated from. */
export const CHAT_OBLITERATE_SURFACE = "ChatObliterateSurface";

/**
 * The reviewed action obliterating a message is, on
 * `CHAT_OBLITERATE_SURFACE`.
 */
export const CHAT_OBLITERATE_ACTION = "ChatObliterate";

/** The reviewed surface a reaction is added or removed from. */
export const CHAT_REACT_SURFACE = "ChatReactSurface";

/** The reviewed action adding a reaction is, on `CHAT_REACT_SURFACE`. */
export const CHAT_REACT_ACTION = "ChatReact";

/** The reviewed action removing a reaction is, on `CHAT_REACT_SURFACE`. */
export const CHAT_UNREACT_ACTION = "ChatUnreact";

/** The reviewed surface a conversation is started from. */
export const CHAT_START_SURFACE = "ChatStartSurface";

/** The reviewed action starting a conversation is, on `CHAT_START_SURFACE`. */
export const CHAT_START_ACTION = "ChatStart";

/** The reviewed surface a member is added to a room from. */
export const CHAT_ADD_MEMBER_SURFACE = "ChatAddMemberSurface";

/** The reviewed action adding a member is, on `CHAT_ADD_MEMBER_SURFACE`. */
export const CHAT_ADD_MEMBER_ACTION = "ChatAddMember";

/** The reviewed surface a room is retitled from. */
export const CHAT_RETITLE_SURFACE = "ChatRetitleSurface";

/** The reviewed action retitling a room is, on `CHAT_RETITLE_SURFACE`. */
export const CHAT_RETITLE_ACTION = "ChatRetitle";

//
// Principals
//

/** A `did:key` whose key is base58btc multibase, as every principal's is. */
const DID_KEY = /^did:key:z[1-9A-HJ-NP-Za-km-z]+$/;

/**
 * Whether `value` is a DID a principal can have: well formed, and, for a
 * `did:key`, a base58btc key, so that a key a period or other punctuation
 * follows is refused.
 */
export const isPrincipalDID = (value: unknown): value is DID =>
  isWellFormedDID(value) &&
  (!value.startsWith("did:key:") || DID_KEY.test(value));

//
// Times
//

/** Nanoseconds in one millisecond, the handler clock's unit. */
export const NSEC_PER_MSEC = 1_000_000n;

/** The nanoseconds a recorded time holds. */
export const nsecOf = (time: FabricEpochNsec): bigint => time.value;

/** A recorded time holding `nsec`. */
export const epochNsec = (nsec: bigint): FabricEpochNsec =>
  new FabricEpochNsec(nsec);

/** A span of `nsec` nanoseconds. */
export const durationNsec = (nsec: bigint): FabricDurationNsec =>
  new FabricDurationNsec(nsec);

/** A handler clock reading, in milliseconds, as a recorded time. */
export const epochNsecFromMsec = (msec: number): FabricEpochNsec =>
  epochNsec(BigInt(Math.floor(msec)) * NSEC_PER_MSEC);

/** Compares two recorded times, earliest first. */
export const compareTimes = (a: FabricEpochNsec, b: FabricEpochNsec): number =>
  nsecOf(a) < nsecOf(b) ? -1 : nsecOf(a) > nsecOf(b) ? 1 : 0;

//
// Profiles
//

/**
 * The part of a person's profile the room reads. It is a view of the person's
 * shared profile, reached through a link, and never a copy.
 */
export interface ChatProfile {
  /** The person's display name, if they have set one. */
  name?: string;

  /** The person's avatar: a URL or a glyph, if they have set one. */
  avatar?: string;
}

/** A live link to a person's profile. */
export type ProfileCell = Cell<ChatProfile>;

/**
 * The part of a person's profile a manager reads: what a room reads, and
 * where to offer the person a room. Only a manager reads the inbox pointer,
 * so the inbox's shape is part of no room's contract.
 */
export interface ChatManagerProfile extends ChatProfile {
  /**
   * Where the person's offers are delivered, as the profile types its pointer:
   * a link naming nothing of the inbox but its name. An inbox labels its
   * offers confidential to its owner, and a run reading the pointer as a link
   * to more of the inbox, or untyped, takes that label on, which then refuses
   * its sends.
   */
  inbox?: ProfileInbox;
}

/** A live link to a person's profile, as a manager reads it. */
export type ManagerProfileCell = Cell<ChatManagerProfile>;

//
// Room records
//

/** The body of a deleted or obliterated message. */
export interface ChatDeletedBody {
  /** Always `true`: the marker of a deleted message. */
  deleted: true;
}

/** Where a reply is shown. */
export type ChatReplyShownIn = "main" | "thread" | "both";

/**
 * The shape of `replyTo` a room reads and stores, named by the fields it
 * holds beside `shownIn`. `thread-quotes`: a reply names the thread it joins
 * as `thread` and the message it answers as `quotes` (see `ChatReply`). A room
 * that takes another shape names it here with another value.
 */
export type ChatReplyShape = "thread-quotes";

/** The shape of `replyTo` this room reads and stores. */
export const CHAT_REPLY_SHAPE: ChatReplyShape = "thread-quotes";

/**
 * Which thread a message joins, which message it quotes, and where it is
 * shown. A plain post in a thread names its `thread` alone, a reply in a
 * thread names both, and a reply in the main conversation names what it
 * `quotes` alone, and is shown in `"main"`.
 */
export interface ChatReply {
  /**
   * The root of the thread the message joins, a message of the same room that
   * is in no thread itself; absent for a message in no thread.
   */
  thread?: Cell<ChatMessage>;

  /**
   * The message this one answers, in the same room, and in `thread` where
   * that is set; absent for a plain post.
   */
  quotes?: Cell<ChatMessage>;

  /**
   * Where the message is shown: `"thread"` or `"both"` for a message in a
   * thread, and `"main"` for one in none.
   */
  shownIn: ChatReplyShownIn;
}

/** One person's reaction to one message, with one emoji. */
export interface ChatReaction {
  /** The profile the reactor reacted under. */
  reactorProfile: ProfileCell;

  /** A single emoji. */
  emoji: string;

  /** The room's handler clock when it recorded the reaction. */
  sentAt: FabricEpochNsec;
}

/** One message in a room, with its reactions. */
export interface ChatMessage {
  /** The profile the sender sent under; absent once obliterated. */
  authorProfile?: ProfileCell;

  /**
   * The current text, empty only where the message has attachments, or the
   * marker of a deleted message.
   */
  body: string | ChatDeletedBody;

  /**
   * The files sent with the message, as entries of its space's file store, in
   * the order they were sent; absent for none, and once the message is
   * deleted.
   */
  attachments?: Cell<FileEntry>[];

  /** The room's handler clock when it recorded the message. */
  sentAt: FabricEpochNsec;

  /**
   * The room's handler clock at the latest edit or deletion; absent until
   * the message is first edited or deleted.
   */
  editedAt?: FabricEpochNsec;

  /**
   * The thread this message joins, what it quotes, and where it is shown;
   * absent for a message that joins no thread and quotes nothing.
   */
  replyTo?: ChatReply;

  /**
   * Everyone's reactions to this message, in the order they were added;
   * absent once the message is deleted.
   */
  reactions?: ChatReaction[];
}

/**
 * How many attachments a message may have, in a room whose policy doesn't
 * say: what an absent `maxAttachments` means.
 */
export const DEFAULT_MAX_ATTACHMENTS = 10;

/**
 * A room's policy, stated correctly, with every key present but
 * `maxAttachments`, which an earlier room's policy doesn't hold.
 */
export interface ChatRoomPolicy {
  /** Whether an OWNER may obliterate messages. */
  ownersMayObliterate: boolean;

  /** Stated for the policy's shape, and read by nothing: a message keeps no history. */
  keepsHistory: boolean;

  /** Whether a sender's deletion of their own message obliterates it. */
  deletionIsObliteration: boolean;

  /** Stated for the policy's shape, and read by nothing: a sender proposes no time. */
  proposedTimeMaxAgeNsec: FabricDurationNsec;

  /** Stated for the policy's shape, and read by nothing: a sender proposes no time. */
  proposedTimeMaxLeadNsec: FabricDurationNsec;

  /** Stated for the policy's shape, and read by nothing: the room keeps no activity log. */
  recentActivityWindowNsec: FabricDurationNsec;

  /**
   * How many of the newest messages `messages.latest` holds, and the most a
   * window onto the messages holds.
   */
  maxWindowCount: number;

  /** How many windows onto the messages a session can have open at once. */
  maxOpenWindows: number;

  /**
   * The most attachments a message may have; absent for
   * `DEFAULT_MAX_ATTACHMENTS`.
   */
  maxAttachments?: number;
}

/** The kind of room: how it was created, not how many members it has. */
export type ChatRoomKind = "direct" | "group";

/**
 * What a room's creator wrote about it, as it was created. A manager-created
 * room stores it labeled `authored-by` its creator, which is what
 * `principalOf(record, "authored-by")` reads.
 */
export interface AboutRecord {
  /** How the room was created. */
  kind: ChatRoomKind;

  /** The title a group room was created with. */
  title?: string;

  /** When the room was created. */
  createdAt?: FabricEpochNsec;
}

/**
 * A room's title as a member last set it, through `setTitle`. The room stores
 * it labeled `authored-by` that member.
 */
export interface TitleRecord {
  /** The title. */
  title: string;
}

/**
 * What a room keeps about one of its threads, beside the thread's messages:
 * its title as a member last set it. The room stores it labeled
 * `authored-by` that member.
 */
export interface ThreadInfoRecord {
  /** The thread's root, by the root's own cell. */
  root: Cell<unknown>;

  /** The thread's title. */
  title: string;
}

/** What a room says about itself. */
export interface ChatRoomAbout {
  /** `"direct"` if created as a direct room; `"group"` otherwise. */
  kind: ChatRoomKind;

  /**
   * The room's title, which every member shares: the one a member last set,
   * or else the one the room was created with. A direct room has none until a
   * member sets one, and a space's own chat has none.
   */
  title?: string;

  /** When the room was created; absent for a space's own chat. */
  createdAt?: FabricEpochNsec;

  /** The room's policy, stated correctly, in a document of its own. */
  policy: Cell<ChatRoomPolicy>;

  /**
   * The record the room's creator wrote, whose label names them; absent for a
   * space's own chat, which no one created as a room.
   */
  record?: Cell<AboutRecord>;
}

//
// Reaction tallies
//

/** How one emoji stands on one message. */
export interface ChatReactionTally {
  /** The emoji. */
  emoji: string;

  /** How many people reacted with it. */
  count: number;

  /** Whether the viewer is one of them. */
  mine: boolean;

  /** Their profiles, in the order they reacted. */
  reactors: ProfileCell[];
}

/**
 * The emoji `reactions` hold, in the order each was first used, each with the
 * profiles that used it. A reaction is the viewer's when its profile is
 * `viewer`, compared with `equals()`.
 */
export const reactionTalliesOf = (
  reactions: readonly ChatReaction[],
  viewer: ProfileCell | undefined,
): ChatReactionTally[] => {
  const ordered = [...reactions]
    .filter((reaction) => reaction?.sentAt !== undefined)
    .sort((a, b) => compareTimes(a.sentAt, b.sentAt));
  const emoji = ordered.reduce<string[]>(
    (found, reaction) =>
      found.includes(reaction.emoji) ? found : [...found, reaction.emoji],
    [],
  );
  return emoji.map((each) => {
    // One reactor counts once, however many of their reactions with this
    // emoji the message holds.
    const reactors = ordered.filter((reaction) => reaction.emoji === each)
      .reduce<ProfileCell[]>(
        (found, reaction) =>
          found.some((known) => equals(known, reaction.reactorProfile))
            ? found
            : [...found, reaction.reactorProfile],
        [],
      );
    return {
      emoji: each,
      count: reactors.length,
      mine: viewer !== undefined &&
        reactors.some((reactor) => equals(reactor, viewer)),
      reactors,
    };
  });
};

//
// Manager records
//

/**
 * Where a conversation stands: how many messages the room holds, and when the
 * newest was sent.
 */
export interface ChatRoomActivity {
  /**
   * How many messages the room holds, obliterated tombstones included. The
   * room's own count leaves out any message its reader can't read; the count
   * a message's join carries is the length of the room's message list, which
   * counts every message.
   */
  count: number;

  /** The newest message's `sentAt`; absent while there are none. */
  newestAt?: FabricEpochNsec;
}

/**
 * A room as a manager reads it: only the part of `ChatRoomOutput` the manager
 * reads through a link to the room. The links the manager stores declare
 * nothing of the room (`ChatIndexEntry.room`); this is what an event naming a
 * room carries, and what the manager's derivations that read rooms re-type a
 * stored link to. The manager runs in its user's home, not in the room's
 * space, and a server running it reads only the documents the room's space
 * shares with every member, never the ones each member has of their own. A
 * served handler whose declared reads reach one of those never runs, and an
 * event's room link is part of its handler's declared reads.
 *
 * So the link carries what the room's space shares with every member and
 * costs little to read: what the room says about itself, how many messages it
 * holds and when the newest was sent, which the room derives from its
 * messages alone, and its roster, which the room stores. It leaves out the
 * rest of the room's data face. Its `participants` is the roster for a room
 * that is its space's root, and for any other room also reads the
 * participants that root lists, so the link carries the roster alone. A room's
 * `canSend` is decided per reader, from their own profile, and its
 * `messages.windows` are each session's own, so both reach documents of a
 * member's own, as the room's rendering does. Its `messages.latest` is
 * shared, but holds up to `maxWindowCount` messages and their reactions, which
 * every manager handler would then load for every room; a reader that wants
 * the messages reads them through the room. The rendering is not part of the
 * link either, and `cf-render` still draws the room through it, since a render
 * reads the rendering whatever the link declares.
 */
export interface ChatRoomLink {
  /** What the room says about itself. */
  about?: ChatRoomAbout;

  /** Where the conversation stands: what of `messages` every member shares. */
  messages?: ChatRoomActivity;

  /**
   * The room's space's participants, in the order they joined, as a manager
   * reads them: each a link, whose profile is read only through it.
   */
  participants?: ManagerProfileCell[];

  /**
   * Declared and never read: a room offers no `roster`. It is kept only for
   * the compatibility of the manager's stream schemas: the streams take events
   * whose rooms this types, so removing it changes the event shapes the
   * manager's contract, and Home's through it, accept.
   */
  // TODO(chat-room-link-roster): Remove once the manager's and Home's
  // contracts take a declared break at these event paths, which for Home, a
  // required pattern, needs a named override.
  roster?: ManagerProfileCell[];
}

/**
 * A container's explicit declaration of the conversation it holds, where it
 * keeps the store of its space's files, and its space's participants, which a
 * room in its space that isn't its root uses as its own. It offers the store's
 * record rather than a stream to create the store with: a stream declared here
 * reads as present whether or not the container has one, and an event sent to
 * one it lacks is dropped, so only a value can say whether the container
 * keeps a store.
 */
export interface ChatContainer {
  /** The declared conversation, wherever its room lives. */
  chatRoom?: Cell<ChatRoomLink>;

  /** Where the container keeps its space's file store. */
  fileStoreRecord?: FileStoreRecord;

  /** The space's participants, as the space's root offers them. */
  participants?: ProfileCell[];

  /**
   * Adds a profile to the space's participants, once; an event sent where the
   * container offers none is dropped.
   */
  addParticipant?: Stream<{ profile: ProfileCell }>;
}

/**
 * One room in a user's chat manager: a link to the room, and what the
 * manager's own handlers recorded of it when they read the room, so that a
 * list of entries reads nothing in any room's space.
 */
export interface ChatIndexEntry {
  /**
   * The room, as a handle that declares nothing of the room: a read of an
   * entry, or of anything holding one, keeps the link without loading the
   * room. Whoever reads the room reads it through a link that declares what
   * it reads, as a `ChatRoomLink` does.
   */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  room: Cell<unknown>;

  /** The room's kind, as its `about.kind` said when the entry was recorded. */
  kind: ChatRoomKind;

  /** A direct room's other member, by principal. */
  counterpart?: string;

  /**
   * A direct room's other member, by the profile of theirs the manager
   * verified as theirs when it created or accepted the room, as a handle that
   * declares nothing of the profile, as `room` is: a read of an entry keeps
   * the link without loading the profile. Absent when the manager knew no
   * such profile.
   */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  counterpartProfile?: Cell<unknown>;

  /** When first listed for this user. */
  since: FabricEpochNsec;

  /**
   * The room's title as the manager last read it, when the room has one:
   * absent for a room with no title, and otherwise exactly the room's own,
   * empty or not.
   */
  title?: string;

  /**
   * Where the room's conversation stood as the manager last heard: when this
   * user last visited or joined the room, or last sent a message in it.
   * Absent until the manager first hears. Another member's message changes it
   * only once this user next visits the room.
   */
  activity?: ChatRoomActivity;

  /**
   * The opaque revision supplied by `rooms` for its membership or discovery
   * source. A request to forget uses that view's revision; direct mappings
   * and act outcomes may omit it.
   */
  revision?: string;
}

/** The outcome of a manager request. */
export type ChatRequestOutcome =
  | {
    /** The request has not finished. */
    status: "pending";

    /** When the manager recorded the outcome, where it has dated it. */
    at?: FabricEpochNsec;
  }
  | {
    /** The request finished. */
    status: "done";

    /** The entry it produced; absent for `forget` and `offerRoom`. */
    entry?: ChatIndexEntry;

    /** How `offerRoom` told the member of the room; absent for the others. */
    delivery?: ChatOfferDelivery;

    /** When the manager recorded the outcome, where it has dated it. */
    at?: FabricEpochNsec;
  }
  | {
    /** The request was refused. */
    status: "refused";

    /** Why, for a person to read. */
    reason: string;

    /**
     * Which refusal it is, for a client to act on, where a client has one to
     * take; absent for the others.
     */
    code?: ChatRefusalCode;

    /** When the manager recorded the outcome, where it has dated it. */
    at?: FabricEpochNsec;
  };

/** The outcome of one of a session's starts, under the start's `requestId`. */
export interface ChatStartOutcome {
  /** The `requestId` the start was sent under. */
  requestId: string;

  /** The start's outcome, as `requests` records it. */
  outcome: ChatRequestOutcome;
}

/**
 * A refusal a client can act on, which stays the same whatever its `reason`
 * says. `space-own-chat`: `accept` or `joinRoom` named a container's chat
 * without supplying the matching root `chatRoom` declaration it needs.
 * `shared-inbox`: a refused `createGroup` whose profiles of two people pointed
 * at the same share inbox. No act records it; it stays a code a stored
 * outcome may carry.
 */
export type ChatRefusalCode = "space-own-chat" | "shared-inbox";

/**
 * How a manager told a member of a room it offered them: `offered`, sent to
 * at least one share inbox a profile of theirs points at, which says nothing
 * of whether it arrived; `noticed`, queued as a notice for a client to
 * deliver, since no profile of theirs it knows points at an inbox.
 */
export type ChatOfferDelivery = "offered" | "noticed";

/**
 * How an added member was told of the room: as their adder's manager told
 * them, or `access-only`, not told at all, because the adder had no manager to
 * tell them when they added them, or theirs refused to.
 */
export type AddMemberDelivery = ChatOfferDelivery | "access-only";

/** The outcome of an add to a room's space, by its `requestId`. */
export type AddMemberOutcome =
  | {
    /** The person was admitted, or held the access already. */
    status: "done";

    /**
     * How they were told of the room; absent until the adder's manager has
     * decided.
     */
    delivery?: AddMemberDelivery;

    /**
     * Why the adder's manager refused to tell them of the room, where it did,
     * which makes `delivery` `access-only`.
     */
    deliveryRefusal?: string;
  }
  | {
    /** The add was refused, and nothing was granted. */
    status: "refused";

    /** Why, for a person to read. */
    reason: string;

    /**
     * Which refusal it is, for a client to act on, where a client has one to
     * take; absent for the others.
     */
    code?: AddMemberRefusalCode;
  };

/**
 * A refusal of an add a client can act on, which stays the same whatever its
 * `reason` says. `direct-room`: the room is a direct room, whose space keeps
 * its two members.
 */
export type AddMemberRefusalCode = "direct-room";

/** The outcome of a retitle of a room, by its `requestId`. */
export type SetTitleOutcome =
  | {
    /** The request set the room's title. */
    status: "done";
  }
  | {
    /** The retitle was refused, and the title is as it was. */
    status: "refused";

    /** Why, for a person to read. */
    reason: string;

    /** Which refusal it is, for a client to act on. */
    code: SetTitleRefusalCode;
  };

/**
 * Why a room refused a retitle, which stays the same whatever its `reason`
 * says. `not-member`: the sender can't write in the room, or isn't signed in.
 * `invalid-title`: the title is not a string with some text in it.
 * `fixed-title`: the room's title is not one its members set, as for a
 * space's own chat, which is shown by its space's name.
 */
export type SetTitleRefusalCode =
  | "not-member"
  | "invalid-title"
  | "fixed-title";

/** The outcome of a retitle of one of a room's threads, by its `requestId`. */
export type SetThreadTitleOutcome =
  | {
    /** The request set the thread's title. */
    status: "done";
  }
  | {
    /** The retitle was refused, and the title is as it was. */
    status: "refused";

    /** Why, for a person to read. */
    reason: string;

    /** Which refusal it is, for a client to act on. */
    code: SetThreadTitleRefusalCode;
  };

/**
 * Why a room refused a thread's retitle, which stays the same whatever its
 * `reason` says. `not-member`: the sender can't write in the room, or isn't
 * signed in. `invalid-title`: the title is not a string with some text in
 * it. `not-a-root`: the message named is not one of the room's messages that
 * can root a thread.
 */
export type SetThreadTitleRefusalCode =
  | "not-member"
  | "invalid-title"
  | "not-a-root";

/**
 * The `requestId` under which an add to the room in `space` asks the adder's
 * manager to offer the room, given the add's own `requestId`, which the offer
 * carries as its `id`. It names the room as well as the add, so adds to two
 * rooms under one `requestId` neither share an outcome in the manager nor
 * replace each other's offer in a share inbox.
 */
export const addMemberOfferId = (space: string, requestId: string): string =>
  JSON.stringify(["addMember", space, requestId]);

/**
 * The `kind` of a room's own space, as the space declares it, and as an offer
 * of the room to a member's share inbox and a user's shared-space catalog name
 * it.
 */
export const CHAT_ROOM_OFFER_KIND = "fabrichat-room";

/** A notice a manager's request produced, for a client to deliver. */
export interface ChatManagerNotice {
  /** The notice's id, unique in the manager. */
  id: string;

  /**
   * The room the recipient was admitted to, as a handle that declares nothing
   * of the room, as `ChatIndexEntry.room` is.
   */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  room: Cell<unknown>;

  /** The DID of the person admitted. */
  recipient: string;
}

//
// Displays
//

/**
 * What a FabriChat element shown or hidden by a prop has as its `display`,
 * which a computed decides. Such an element also carries a static `hidden`,
 * which keeps it out of view until the computed has a value and which only a
 * concrete display outranks, so every shown state names one: a computed
 * returning `""`, `undefined` or `null` to show its element would leave it
 * hidden for good.
 */
export type ChatDisplay = "block" | "flex" | "inline-flex" | "none";
