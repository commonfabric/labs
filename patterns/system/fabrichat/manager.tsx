/**
 * `FabriChatManager`: a user's index of the rooms they belong to, an
 * implementation of `ChatManagerOutput` (`docs/specs/fabrichat/`). It lives in
 * the user's home space, where `#chatManager` finds it, so everything it holds
 * is private to its user.
 *
 * The rooms it lists are its own records: `roomMembership`, which its
 * handlers write when they create, accept, join or forget a room, read
 * against the user's shared-space catalog, which archives, restores and marks
 * deleted the standalone rooms it lists. Listing the rooms reads nothing in
 * any room's space; every fact a row holds was recorded by a handler that
 * read the room. A room the catalog lists without a membership is listed once
 * its membership is recorded: by a visit to it, which sends `joinRoom`, or by
 * the host's adoption of the catalog's rooms (`adoptCatalogRoomsOf()` in
 * `@commonfabric/piece`). Forgetting a container conversation archives only
 * that conversation; accepting or joining it restores it. Archiving its
 * container in the catalog leaves it out of the rooms listed until the
 * container is restored.
 *
 * It creates each room with `inSpace()` as the root of a space of its own,
 * which declares itself a `fabrichat-room`. The space grants the room's
 * creator and each other member named at creation OWNER, and no one else,
 * except that a group made joinable by its link grants everyone WRITE as well.
 * After that, who is in the space is the space's business: any OWNER may add
 * someone from the room's own rendering, and the manager never changes it.
 *
 * The room keeps its space's participants itself, and the manager adds its
 * user to them when it creates a room. Accepting or joining a room lists it
 * and writes nothing in its space: whoever offers someone a room lists them on
 * its roster, and a host lists a user missing from it when they open the
 * room. A room's roster, as the manager reads it, is what the room's
 * `participants` links to: the roster the room stores, or, for a room that
 * isn't its space's root, the one that root stores.
 *
 * A new room is offered to each other member whose profile the request names,
 * through each share inbox their profiles point at, once per inbox, in the
 * envelope a share inbox takes, and each of those members is added to the
 * room's participants, wherever their profiles point. A member whose profiles
 * point at no inbox is added all the same, sent nothing, and gets no notice. A
 * notice is queued for each other member the request names only by principal.
 * A member someone adds to a room later, from the room, is offered it the same
 * way, through `offerRoom`. A direct room's counterpart who got a notice
 * instead is offered the room the same way once a later start with them names
 * a profile of theirs, until they join it. The notice stays, and is no longer
 * listed once the offer puts them on the room's roster.
 *
 * The people the user's rooms list, each by the principal their profile
 * attests, are what the manager's rendering offers to name a new group's
 * members by, so that each is offered the group, once a session asks for
 * them. A member added to a room by principal alone is offered it through the
 * profiles the rosters of the direct room shared with them, and of the room
 * itself, list.
 */
import {
  type Cell,
  computed,
  currentPrincipal,
  debugStr,
  type Default,
  type DID,
  equals,
  eventKey,
  getPatternEnvironment,
  handler,
  type InSpaceGrants,
  isWellFormedDID,
  NAME,
  pattern,
  type PerSession,
  type PerUser,
  principalOf,
  profileOwnerOf,
  spaceAccess,
  spaceDeleted,
  spaceOf,
  spaceOfLink,
  Stream,
  UI,
  VIEWS,
  type VNode,
  wish,
  Writable,
} from "commonfabric";
import {
  OFFER_ID_MAX_LENGTH,
  OFFER_TITLE_MAX_LENGTH,
  type OfferEvent,
  type PrivateInboxOutput,
} from "../private-inbox/private-inbox.tsx";
import type { ShareInboxPiece } from "../profile-home/profile-home.tsx";
import {
  changeSharedSpaceMembershipIn,
  isSharedSpaceCatalog,
  isSharedSpaceNoticeMark,
  markSharedSpaceNoticeIn,
  readSharedSpaceCatalog,
  registerSharedSpaceIn,
  retitleSharedSpaceIn,
  type SharedSpaceCatalogStorage,
  type SharedSpaceEntry,
  type SharedSpaceNoticeMark,
} from "../shared-space/shared-space-catalog.ts";
import { shortDid } from "../social-space/short-did.ts";
import { sameNameMarks } from "./logic.ts";
import { listsRoomIn } from "./room-records.tsx";
import FabriChatRoom from "./room.tsx";
import {
  type AboutRecord,
  CHAT_ROOM_OFFER_KIND,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatContainer,
  type ChatDisplay,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatManagerProfile,
  type ChatProfile,
  type ChatRequestOutcome,
  type ChatRoomActivity,
  type ChatRoomKind,
  type ChatRoomLink,
  type ChatStartOutcome,
  epochNsecFromMsec,
  isPrincipalDID,
  type ManagerProfileCell,
  nsecOf,
  type ProfileCell,
} from "./schemas.tsx";

/**
 * A user's shared-space catalog, which lists the rooms they belong to among
 * the other social spaces they keep.
 */
export type CatalogCell = Writable<
  | SharedSpaceCatalogStorage
  | Default<
    { entries: Record<PropertyKey, never>; offers: Record<PropertyKey, never> }
  >
>;

/** The direct room shared with each counterpart, by principal. */
export type DirectCell = Writable<
  Record<string, ChatIndexEntry> | Default<Record<PropertyKey, never>>
>;

/** A room's membership, independent of its container's catalog entry. */
export interface RoomMembership extends ChatIndexEntry {
  /**
   * The root declaring a conversation joined through a container, as a handle
   * that declares nothing of the root, as `ChatIndexEntry.room` is.
   */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  container?: Cell<unknown>;

  /** Whether the user keeps the conversation in their chats. */
  state: "saved" | "archived";

  /** The event that last changed membership. */
  revision: string;

  /** A standalone catalog revision, which keeps the catalog authoritative. */
  catalogRevision?: string;
}

/** Explicit membership choices, compared by resolved room identity. */
export type RoomMembershipCell = Writable<RoomMembership[] | Default<[]>>;

/** The validated catalog fields the rooms are listed against. */
type RoomCatalogEntry = Pick<
  SharedSpaceEntry,
  "space" | "kind" | "state" | "revision" | "since" | "title"
>;

/**
 * Applies standalone catalog choices to room records, including a removed
 * catalog entry. Container membership keeps its own state and revision. A
 * membership's catalog entry is the one for the space its room's link names
 * (`spaceOfLink()`), so applying them reads no room.
 */
const effectiveMemberships = (
  memberships: readonly RoomMembership[],
  entries: Record<string, RoomCatalogEntry>,
): RoomMembership[] =>
  memberships.map((membership): RoomMembership => {
    const entry = entries[spaceOfLink(membership.room) ?? ""];
    const standalone = entry?.kind === CHAT_ROOM_OFFER_KIND;
    if (
      !standalone && membership.catalogRevision === undefined
    ) return membership;
    const catalogRevision = standalone
      ? entry.revision
      : membership.catalogRevision;
    return {
      ...membership,
      state: standalone && entry.state === "saved" ? "saved" : "archived",
      revision: standalone ? entry.revision : membership.revision,
      ...(catalogRevision !== undefined && { catalogRevision }),
    };
  });

/**
 * Whether the catalog archives the container of `membership`, as
 * `effectiveMemberships()` returns it, where the container's membership is
 * what governs the room: one declared by a container and governed by no
 * standalone catalog entry. Such a room is left out of the rooms listed while
 * its container is archived, and listed again once the container is
 * restored, its membership unchanged. A container the catalog has no entry
 * for leaves the room listed. The container's entry is the one for the space
 * its link names (`spaceOfLink()`), so this reads no container.
 */
const containerArchived = (
  entries: Record<string, RoomCatalogEntry>,
  membership: RoomMembership,
): boolean =>
  membership.container !== undefined &&
  membership.catalogRevision === undefined &&
  entries[spaceOfLink(membership.container) ?? ""]?.state === "archived";

/** Each request's outcome, by its `requestId`. */
export type RequestsCell = Writable<
  Record<string, ChatRequestOutcome> | Default<Record<PropertyKey, never>>
>;

/** Notices waiting for a client to deliver them. */
export type NoticesCell = Writable<ChatManagerNotice[] | Default<[]>>;

/**
 * How long the manager keeps a decided request's outcome once it has dated
 * it, in nanoseconds: fifteen days.
 */
export const OUTCOME_RETENTION_NSEC = 15n * 24n * 60n * 60n * 1_000_000_000n;

/**
 * The most decided outcomes the manager keeps, other than those marking a
 * catalog entry's adoption (`marksAdoption()`): past it, the earliest dated
 * are discarded.
 */
export const OUTCOME_COUNT_CAP = 200;

/**
 * Whether `id` is the request id the host's adoption of an entry `entries`
 * holds, at the entry's current revision, sends its `joinRoom` under:
 * `JSON.stringify(["adoptCatalogRoom", space, revision])`, as
 * `adoptionRequestId()` in `runtime/piece/src/ops/adopt-catalog-rooms.ts`
 * makes one. Its outcome marks the entry tried, so it is not counted against
 * `OUTCOME_COUNT_CAP`: an account with many entries that declare no room
 * would otherwise discard its own markers, and every other outcome, at each
 * bring-up. Only an entry the catalog holds at that revision is marked, so
 * the outcomes left uncounted are at most one per entry.
 */
export const marksAdoption = (
  id: string,
  entries: Readonly<Record<string, { revision?: string }>>,
): boolean => {
  if (!id.startsWith('["adoptCatalogRoom",')) return false;
  let parsed: unknown;
  try {
    parsed = JSON.parse(id);
  } catch {
    return false;
  }
  if (!Array.isArray(parsed) || parsed.length !== 3) return false;
  const [, space, revision] = parsed;
  return typeof space === "string" && typeof revision === "string" &&
    Object.hasOwn(entries, space) && entries[space].revision === revision;
};

/** The most starts a session's `startOutcomes` holds, its latest. */
export const START_OUTCOMES_KEPT = 16;

/**
 * Every act the manager performs, each bound to one of its streams: a start by
 * `commitStart`, and every other act by `commitManager`.
 */
export type ManagerAct =
  | "openDirect"
  | "createGroup"
  | "offerRoom"
  | "accept"
  | "joinRoom"
  | "forget"
  | "delivered";

/** Whether `act` starts a chat. */
const isStart = (act: ManagerAct): boolean =>
  act === "openDirect" || act === "createGroup";

/**
 * An event on one of the manager's streams. Each stream's event carries the
 * fields its act needs. A rendered control sends no request id, which the
 * manager then mints, and either the text it holds, as `target.value`, or, for
 * a control that starts a direct room with one person, that person's profile,
 * bound as the control's `name`, as `target.name`. A chip a room rendered
 * before its control named a profile names the person's principal instead, as
 * `target.dataset.counterpart`.
 */
export interface ManagerStreamEvent {
  /**
   * Chosen by the sender; the outcome is recorded under it, except for a start
   * that would create a room without its reviewed `ChatStart`, which is
   * refused whole and records none.
   */
  requestId?: string;

  /** The DID of a direct room's other member. */
  counterpart?: string;

  /** The DID of a member added to a room, whom `offerRoom` offers it to. */
  member?: string;

  /**
   * A direct room's other member's profile, through whose share inbox a new
   * room, or a found one that was offered them nothing, is offered to them, or
   * the profile of a member added to a room, through whose share inbox
   * `offerRoom` offers it.
   */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  profile?: Cell<ChatManagerProfile>;

  /** The DIDs of a new group room's other members. */
  members?: string[];

  /**
   * The profiles of more of a new group room's other members, each naming the
   * member whose own profile it is (`profileOwnerOf()`), through whose share
   * inbox the room is offered to them. A profile that is no one's names no
   * one, and the request is refused.
   */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  profiles?: Cell<ChatManagerProfile>[];

  /** A new group room's title. */
  title?: string;

  /**
   * Whether a new group room admits anyone who has its link; absent for a room
   * admitting its members alone.
   */
  joinableByLink?: boolean;

  /** A room to offer, accept, join, or forget. */
  room?: Cell<ChatRoomLink>;

  /** The container whose explicit `chatRoom` declaration names the room. */
  container?: Cell<ChatContainer>;

  /**
   * Whether a `joinRoom` only brings a room this user's chats list up to
   * date, and leaves any other room, unlisted or forgotten, as it is, as the
   * join a write in the room sends does. Such a join that names a request
   * records it done for a room the chats list, and refused for any other.
   */
  ifListed?: boolean;

  /**
   * Whether a `joinRoom` comes from a message or a reaction the user sent in
   * the room, which leaves the title the catalog lists an already listed room
   * under as it is. Such a join is marked `ifListed` as well, whether the
   * event says so or not.
   */
  messageAct?: boolean;

  /**
   * Where the conversation stands after a message the user sent in the room,
   * which a `joinRoom` marked `messageAct` carries for a message, and not for
   * a reaction.
   */
  activity?: ChatRoomActivity;

  /**
   * The notice that the room changed which a `joinRoom` is sent for, as the
   * user's host read it from their share inbox. Such a join brings the title
   * the catalog lists the room under up to the room's own, and marks the
   * notice acted on in the catalog, for a room the user's chats list as saved,
   * and does nothing for any other room.
   */
  notice?: SharedSpaceNoticeMark;

  /**
   * Whether accepting a room leaves its entry archived, when it is; absent,
   * accepting the room restores it.
   */
  keepArchived?: boolean;

  /** The id of a notice delivered. */
  id?: string;

  /**
   * The revision of a room's entry, as the list the request was made from
   * showed it, for a room to forget.
   */
  revision?: string;

  /** A rendered control's text, or the profile it starts a direct room with. */
  readonly target?: {
    readonly value?: string;

    /** The profile of the person a participant's chip starts a chat with. */
    // `Cell<…>` is written out rather than reached through an alias: the
    // event's schema marks a reference position only where the wrapper is
    // written in the event type.
    readonly name?: Cell<ChatManagerProfile>;

    /** The principal an older room's chip names the person by. */
    readonly dataset?: { readonly counterpart?: string };
  };
}

/** A group room being composed in the manager's own rendering. */
export interface GroupDraft {
  /** The room's title. */
  title: string;

  /** The other members' DIDs, one per line or separated by spaces. */
  members: string;

  /**
   * The profiles of more of the other members, picked from the people the
   * user's rooms list; absent for none.
   */
  picked?: Cell<ChatManagerProfile>[];

  /** Whether the room admits anyone who has its link. */
  joinableByLink: boolean;
}

/** An empty group draft. */
const EMPTY_DRAFT = {
  title: "",
  members: "",
  picked: [],
  joinableByLink: false,
} satisfies GroupDraft;

/** The manager's records, and a rendered control's bindings. */
export interface ManagerActState {
  /** The act this binding performs. */
  act: ManagerAct;

  /**
   * The profile of the session acting, which holds no value until it
   * resolves: a start needs one, and the user joins a room they create as
   * it. An act reads no more of it than a room does: the profile's
   * inbox pointer can carry its inbox's label, which a start's writes into a
   * new room's space would then be held to.
   */
  myProfile: ProfileCell | undefined;

  /** The user's shared-space catalog, which supplies room discovery. */
  catalog: CatalogCell;

  /** Explicit room membership, independent of container membership. */
  roomMembership: RoomMembershipCell;

  /** The direct room shared with each counterpart. */
  direct: DirectCell;

  /** Each request's outcome. */
  requests: RequestsCell;

  /** Notices waiting for a client to deliver them. */
  outgoingNotices: NoticesCell;

  /** Offers a newly created room to the members a request named profiles of. */
  offerRooms: Stream<OfferRoomEvent>;

  /**
   * Adds a profile to a room's participants: this user's to a room they
   * create, and a member's to a room offered to them by that profile.
   */
  joinRooms: Stream<JoinRoomsEvent>;

  /** Lists a newly created room in the user's catalog. */
  listRooms: Stream<ListRoomsEvent>;

  /**
   * Offers a room a member was added to through the profiles found for
   * them, and records how they were told; absent for every act but
   * `offerRoom`.
   */
  offerMember?: Stream<OfferMemberEvent>;

  /** The session's group draft, which a rendered create reads. */
  draft: Writable<GroupDraft>;

  /**
   * Why the session's latest start was refused, which the rendering shows;
   * empty when it wasn't refused.
   */
  startRefusal: Writable<string>;

  /** Lists a start's outcome in the session's `startOutcomes`. */
  listStartOutcome: Stream<ListStartOutcomeEvent>;

  /** Discards the outcomes the manager no longer keeps. */
  pruneOutcomes: Stream<PruneOutcomesEvent>;

  /** Whether this binding creates a group from `draft`. */
  fromDraft?: boolean;

  /** A rendered control's room, as the entry it was rendered from holds it. */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  room?: Cell<unknown>;

  /** The container whose explicit `chatRoom` declaration names the room. */
  container?: Cell<ChatContainer>;

  /** A rendered control's notice id. */
  id?: string;

  /** A rendered control's room's revision, as its row shows it. */
  revision?: string;
}

/** The DIDs in `text`, separated by spaces, commas, or lines. */
const principalsIn = (text: string): string[] =>
  text.split(/[\s,]+/).filter((part) => part !== "");

/**
 * A member a request names by profile, with the principal whose own profile
 * it is (`profileOwnerOf()`); absent when it is no one's.
 */
interface NamedMember {
  /** The member's profile. */
  profile: Cell<ChatManagerProfile>;

  /** The principal the profile attests. */
  recipient?: string;
}

/** `members`, without duplicates, `self`, or anything but a DID. */
const otherMembers = (
  members: readonly unknown[],
  self: string,
): DID[] =>
  members.reduce<DID[]>(
    (found, member) =>
      isPrincipalDID(member) && member !== self && !found.includes(member)
        ? [...found, member]
        : found,
    [],
  );

/** Removes the outcome `requests` holds under `id`. */
const discardOutcome = (requests: RequestsCell, id: string): void => {
  const slot: Writable<ChatRequestOutcome | undefined> = requests.key(id);
  slot.set(undefined);
};

/** What `pruneOutcomes` asks: which outcome was just recorded. */
export interface PruneOutcomesEvent {
  /** The `requestId` of the outcome just recorded, which is kept. */
  kept?: string;
}

/** What `pruneOutcomes` is bound to. */
interface PruneOutcomesState {
  /** Each request's outcome. */
  requests: RequestsCell;

  /** The user's shared-space catalog, whose entries adoption marks tried. */
  catalog: CatalogCell;
}

/**
 * Discards the decided outcomes the manager no longer keeps, as each record
 * of an outcome asks: each dated more than `OUTCOME_RETENTION_NSEC` ago, and,
 * past the latest `OUTCOME_COUNT_CAP` with the one just recorded among them,
 * the earliest dated; an outcome marking a catalog entry's adoption is
 * neither counted nor discarded by count. An outcome it finds undated is dated now, and so kept
 * for a full retention period from then. The outcome just recorded is kept,
 * and a `pending` one is neither dated nor discarded. It runs as an event of
 * its own because it reads every outcome: a label one of them carries then
 * reaches no write but its own to `requests`, never a start's write into a
 * new room's space.
 */
const pruneOutcomes = handler<PruneOutcomesEvent, PruneOutcomesState>(
  (event, { requests, catalog }) => {
    const entries = readSharedSpaceCatalog(catalog).entries;
    const now = epochNsecFromMsec(Date.now());
    const oldest = nsecOf(now) - OUTCOME_RETENTION_NSEC;
    const kept: { id: string; at: bigint }[] = [];
    const undated: string[] = [];
    for (const [id, earlier] of Object.entries(requests.get() ?? {})) {
      if (
        id === event?.kept || earlier === undefined ||
        earlier.status === "pending"
      ) continue;
      if (earlier.at !== undefined && nsecOf(earlier.at) < oldest) {
        discardOutcome(requests, id);
        continue;
      }
      if (earlier.at === undefined) undated.push(id);
      if (!marksAdoption(id, entries)) {
        kept.push({ id, at: nsecOf(earlier.at ?? now) });
      }
    }
    const places = OUTCOME_COUNT_CAP -
      (event?.kept === undefined || marksAdoption(event.kept, entries) ? 0 : 1);
    // Latest first, and among outcomes dated alike, by id, so that which of
    // them the cap discards doesn't depend on the order `requests` holds
    // them.
    kept.sort((a, b) =>
      a.at === b.at ? (a.id < b.id ? -1 : 1) : a.at > b.at ? -1 : 1
    );
    const discarded = new Set(
      kept.slice(places).map(({ id }) => id),
    );
    for (const id of discarded) discardOutcome(requests, id);
    for (const id of undated) {
      if (!discarded.has(id)) requests.key(id).key("at").set(now);
    }
  },
);

/**
 * Records `outcome` in `requests` under `requestId`, dated now, and has
 * `prune` discard the outcomes the manager no longer keeps. It reads nothing.
 * Returns the outcome as recorded.
 */
const keepOutcome = (
  requests: RequestsCell,
  prune: Stream<PruneOutcomesEvent>,
  requestId: string,
  outcome: ChatRequestOutcome,
): ChatRequestOutcome => {
  const recorded = { ...outcome, at: epochNsecFromMsec(Date.now()) };
  requests.key(requestId).set(recorded);
  prune.send({ kept: requestId });
  return recorded;
};

/**
 * A copy of `outcome` holding none of its objects, so that writing it
 * elsewhere stores the outcome itself rather than a link to where it was
 * read.
 */
const copyOutcome = (outcome: ChatRequestOutcome): ChatRequestOutcome => {
  if (outcome.status !== "done" || outcome.entry === undefined) {
    return { ...outcome };
  }
  const { activity } = outcome.entry;
  return {
    ...outcome,
    entry: {
      ...outcome.entry,
      ...(activity === undefined ? {} : { activity: { ...activity } }),
    },
  };
};

/** What `listStartOutcome` asks: a start's outcome. */
export interface ListStartOutcomeEvent {
  /** The `requestId` the start was sent under. */
  requestId?: string;

  /** The start's outcome. */
  outcome?: ChatRequestOutcome;
}

/** What `listStartOutcome` is bound to. */
interface ListStartOutcomeState {
  /** The outcomes of the session's latest starts, latest first. */
  startOutcomes: Writable<ChatStartOutcome[]>;
}

/**
 * Puts a start's outcome first in the session's `startOutcomes`, which holds
 * the latest `START_OUTCOMES_KEPT`. It runs as an event of its own, as the
 * session that sent the start, because it reads the list: a label an earlier
 * outcome carries then reaches no write but its own to the list, never a
 * later start's write into a new room's space.
 */
const listStartOutcome = handler<
  ListStartOutcomeEvent,
  ListStartOutcomeState
>((event, { startOutcomes }) => {
  const requestId = event?.requestId;
  const outcome = event?.outcome;
  if (typeof requestId !== "string" || outcome === undefined) return;
  const earlier = (startOutcomes.get() ?? []).filter((start) =>
    start.requestId !== requestId
  );
  startOutcomes.set(
    [{ requestId, outcome: copyOutcome(outcome) }, ...earlier].slice(
      0,
      START_OUTCOMES_KEPT,
    ),
  );
});

/**
 * Shows a start's outcome to the session that sent it: lists it in the
 * session's `startOutcomes`, through `listStartOutcome`, and replaces what
 * the session's rendering says about its latest start: `shown` or the reason
 * for a refusal, and nothing for a start that is done.
 */
const showStartOutcome = (
  state: ManagerActState,
  requestId: string,
  outcome: ChatRequestOutcome,
  shown?: string,
): void => {
  state.listStartOutcome.send({ requestId, outcome });
  state.startRefusal.set(
    outcome.status === "refused" ? shown ?? outcome.reason : "",
  );
};

/**
 * Records a request's outcome, as `keepOutcome()` does. A start's outcome is
 * also shown to the session that sent it, as `showStartOutcome()` does.
 */
const recordOutcome = (
  state: ManagerActState,
  requestId: string,
  outcome: ChatRequestOutcome,
  shown?: string,
): void => {
  const recorded = keepOutcome(
    state.requests,
    state.pruneOutcomes,
    requestId,
    outcome,
  );
  if (isStart(state.act)) showStartOutcome(state, requestId, recorded, shown);
};

/** The origin of the host serving this pattern, and so the rooms it creates. */
const hostOrigin = (): string => new URL(getPatternEnvironment().apiUrl).origin;

/**
 * Brings the title registered with the listed room in `space` up to `title`,
 * the room's own, cut to the length an offer's may run to. The catalog is
 * written only where the two differ, and the entry's membership and revision
 * stay as they are. A room with no title leaves the entry's as it is, and so
 * does an entry of any kind but a room's: a container's entry names the
 * container, whatever chat it declares.
 */
const refreshListedTitle = (
  catalog: CatalogCell,
  space: DID,
  title: string | undefined,
): void => {
  if (title === undefined) return;
  const entry = readSharedSpaceCatalog(catalog).entries[space];
  if (entry?.kind !== CHAT_ROOM_OFFER_KIND) return;
  retitleSharedSpaceIn(catalog, {
    space,
    title: title.slice(0, OFFER_TITLE_MAX_LENGTH),
  });
};

/**
 * Where the conversation in `room` stands, as the room offers it; `undefined`
 * where the room offers none. It reads the room's root and the document
 * holding its summary, and no message.
 */
const activityOf = (room: Cell<ChatRoomLink>): ChatRoomActivity | undefined => {
  const messages = room.key("messages").get();
  if (typeof messages?.count !== "number") return undefined;
  return {
    count: messages.count,
    ...(messages.newestAt === undefined ? {} : { newestAt: messages.newestAt }),
  };
};

/** Whether `a` and `b` say the same of where a conversation stands. */
const sameActivity = (
  a: ChatRoomActivity | undefined,
  b: ChatRoomActivity | undefined,
): boolean =>
  a === undefined || b === undefined ? a === b : a.count === b.count && (
    a.newestAt === undefined || b.newestAt === undefined
      ? a.newestAt === b.newestAt
      : nsecOf(a.newestAt) === nsecOf(b.newestAt)
  );

/**
 * Notes, in the membership of `room` among `memberships`, the room's `title`
 * and `activity` where each is given and differs from what the membership
 * holds, and writes nothing where neither does. The membership's revision
 * and state stay as they are.
 */
const noteHeard = (
  roomMembership: RoomMembershipCell,
  memberships: readonly RoomMembership[],
  room: Cell<ChatRoomLink>,
  { title, activity }: {
    title?: string | undefined;
    activity?: ChatRoomActivity | undefined;
  },
): void => {
  const membership = memberships.find((known) => sameRoom(known.room, room));
  if (membership === undefined) return;
  const retitled = title !== undefined && title !== membership.title;
  const active = activity !== undefined &&
    !sameActivity(activity, membership.activity);
  if (!retitled && !active) return;
  roomMembership.set(
    memberships.map((known) =>
      sameRoom(known.room, room)
        ? {
          ...known,
          ...(retitled && { title }),
          ...(active && { activity }),
        }
        : known
    ),
  );
};

/**
 * Lists the room in `space` in the user's catalog: registers the space, or
 * restores its entry when the entry is archived, unless `restore` is false.
 * An entry in any other state keeps its membership. The room's title, cut to
 * the length an offer's may run to, is registered with it, or replaces the
 * one an existing entry holds, as `refreshListedTitle` says.
 */
const listRoom = (
  catalog: CatalogCell,
  space: DID,
  { title, since, restore = true }: {
    title?: string | undefined;
    since?: number | undefined;
    restore?: boolean;
  } = {},
): void => {
  const entry = readSharedSpaceCatalog(catalog).entries[space];
  if (entry === undefined) {
    // The host registered is this pattern's own, which serves each room this
    // manager creates. A room it accepts is registered under it as well,
    // since a pattern can't read which host serves a space, and a room
    // another host serves is then registered under the wrong one.
    // TODO(room-host): Register an accepted room under the host that serves its
    // space, once a pattern can read it.
    registerSharedSpaceIn(catalog, {
      space,
      host: hostOrigin(),
      kind: CHAT_ROOM_OFFER_KIND,
      ...(title === undefined
        ? {}
        : { title: title.slice(0, OFFER_TITLE_MAX_LENGTH) }),
      ...(since === undefined ? {} : { since }),
    });
    return;
  }
  refreshListedTitle(catalog, space, title);
  if (entry.state === "archived" && restore) {
    // The restore names the revision this run just read, since no list was
    // shown to observe one: the request, to start a chat or to accept a room,
    // is the person's choice to have the room listed whatever its archive
    // state. The read is in this transaction's reads, so a membership change
    // committed meanwhile conflicts the commit, and on the re-run the restore
    // wins over it, an archive from another device included, by choice: the
    // person has just asked to open or accept the room.
    changeSharedSpaceMembershipIn(catalog, {
      space,
      id: eventKey(),
      expectedRevision: entry.revision,
      state: "saved",
    });
  }
};

/**
 * A share inbox a profile's pointer reaches, as the cell of its result, whose
 * `receive` takes an offer. The pointer is typed as a link naming the piece
 * alone, and a link's target is reached as a cell.
 */
function inboxOf(
  pointer: Cell<ShareInboxPiece>,
): Cell<Pick<PrivateInboxOutput, "receive">>;
function inboxOf(pointer: Cell<ShareInboxPiece>): unknown {
  return pointer;
}

/**
 * The notice telling `recipient` of `room`, which the request `requestId`
 * created, keyed so that each request has at most one per recipient.
 */
const noticeFor = (
  recipient: string,
  requestId: string,
  room: Cell<ChatRoomLink>,
): ChatManagerNotice => ({
  id: JSON.stringify([recipient, requestId]),
  room,
  recipient,
});

/**
 * `notices` without each notice of `room` whose recipient is one of
 * `recipients`: a notice that has nothing left to tell, since its recipient
 * is in the room. `undefined` when none of them is there.
 */
const withoutNoticesOf = (
  notices: readonly ChatManagerNotice[],
  room: object,
  recipients: ReadonlySet<string>,
): ChatManagerNotice[] | undefined => {
  const kept = notices.filter((notice) =>
    !(recipients.has(notice.recipient) && sameRoom(notice.room, room))
  );
  return kept.length === notices.length ? undefined : kept;
};

/**
 * Drops from `state`'s notices each notice of a room `entries`, the catalog's,
 * says is deleted, which has nothing left to tell anyone. The derivation that
 * finds the notices told reads no catalog, so a notice it is handed it asks
 * the memory server about, which opens the room's space; dropping the notice
 * is what spares every client that open. It reads no room, and writes the
 * notices only when one of them is dropped.
 */
const dropDeletedNotices = (
  state: ManagerActState,
  entries: Record<string, RoomCatalogEntry>,
): void => {
  const notices = (state.outgoingNotices.get() ?? []) as ChatManagerNotice[];
  const kept = notices.filter((notice) => !roomDeleted(entries, notice.room));
  if (kept.length !== notices.length) state.outgoingNotices.set(kept);
};

/**
 * Drops from `state`'s notices each notice of `room` whose recipient the
 * room's roster lists, by a profile attesting them: they have joined the
 * room, by an offer of this user's, an offer or a visit of their own, or
 * another member's adding them. The roster is read only when a notice of the
 * room is there, so a join of a room with no notice reads nothing more of it,
 * and the notices are written only when one of them is dropped.
 */
const dropJoinedNotices = (
  state: ManagerActState,
  room: Cell<ChatRoomLink>,
): void => {
  const notices = (state.outgoingNotices.get() ?? []) as ChatManagerNotice[];
  if (!notices.some((notice) => sameRoom(notice.room, room))) return;
  const joined = new Set(
    (room.key("participants").get() ?? []).flatMap((profile) => {
      const principal = profileOwnerOf(profile);
      return isPrincipalDID(principal) ? [principal] : [];
    }),
  );
  const kept = withoutNoticesOf(notices, room, joined);
  if (kept !== undefined) state.outgoingNotices.set(kept);
};

/** A member a room is offered to. */
export interface OfferedMember {
  /** The member's DID. */
  recipient: string;

  /**
   * The member's profiles, through whose share inboxes the room is offered,
   * each inbox once.
   */
  profiles: Cell<ChatManagerProfile>[];
}

/** What offering a new room asks: the room, and whom to offer it to. */
export interface OfferRoomEvent {
  /** The room offered. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  room: Cell<ChatRoomLink>;

  /** The id of the request that created the room, which keys the offer. */
  id: string;

  /** A group room's title, or empty for a direct room. */
  title: string;

  /** The members to offer it to. */
  members: OfferedMember[];

  /**
   * Whether each member has a notice of the room waiting already, which a
   * member offered nothing keeps in place of a new one, and which makes this
   * a re-offer: a member the room's roster lists has joined the room, and is
   * offered nothing.
   */
  noticeWaiting?: boolean;
}

/** An offer of a room, which its `id` keys. */
type RoomOffer = OfferEvent & { id: string };

/** What delivering an offer asks: the offer, and whom to send it to. */
export interface DeliverOffersEvent {
  /** The offer to send. */
  offer: RoomOffer;

  /** The profiles through whose share inboxes the offer is sent. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  profiles: Cell<ChatManagerProfile>[];
}

/** What `offerRooms` is bound to. */
interface OfferRoomsState {
  /** Notices waiting for a client to deliver them. */
  outgoingNotices: NoticesCell;

  /** Adds a profile to a room's participants. */
  joinRooms: Stream<JoinRoomsEvent>;

  /** Sends an offer to the share inboxes profiles point at. */
  deliverOffers: Stream<DeliverOffersEvent>;
}

/** The share inbox `profile` points at; absent when it points at none. */
const inboxPointerOf = (
  profile: Cell<ChatManagerProfile> | undefined,
): Cell<ShareInboxPiece> | undefined =>
  // The pointer is read through its parent: a link-typed field read on its
  // own is a cell whether or not anything is stored there.
  profile?.key("inbox").get()?.piece;

/**
 * Whether `read`, what a read of a `receive` through an inbox pointer found, is
 * a stream. A stream reads as its handle there, and stored data reads as itself.
 */
const isStreamHandle = (read: unknown): boolean =>
  typeof (read as { send?: unknown } | undefined)?.send === "function";

/**
 * Whether the share inbox `pointer` points at takes offers, as this run finds
 * it: its space isn't deleted, and its `receive` is a stream. A pointer can
 * name a piece with no such stream, or an inbox in a space this run can't read.
 * A send to a path holding no stream writes the event there, and in another
 * space that write throws, which takes the handler's other sends with it. A
 * runtime still holding an inbox it read before its space stopped admitting
 * this user finds the stream, and the offer it sends is lost.
 */
const takesOffers = (pointer: Cell<ShareInboxPiece>): boolean => {
  const inbox = pointer.resolveAsCell();
  return spaceDeleted(inbox) !== true &&
    isStreamHandle(inboxOf(inbox).key("receive").get());
};

/** A share inbox, and the first of a member's profiles pointing at it. */
interface ProfileInboxEntry {
  /** The inbox, as the profile points at it. */
  pointer: Cell<ShareInboxPiece>;

  /** The profile. */
  profile: Cell<ChatManagerProfile>;
}

/**
 * The share inboxes `profiles` point at, each once, in the order of the first
 * profile pointing at each, with that profile. A profile pointing at no inbox
 * is left out, and so is one whose pointer finds no stream to send to (see
 * `takesOffers()`).
 */
const distinctInboxes = (
  profiles: readonly Cell<ChatManagerProfile>[],
): ProfileInboxEntry[] =>
  profiles.reduce<ProfileInboxEntry[]>((found, profile) => {
    const pointer = inboxPointerOf(profile);
    return pointer === undefined ||
        found.some((known) => equals(known.pointer, pointer)) ||
        !takesOffers(pointer)
      ? found
      : [...found, { pointer, profile }];
  }, []);

/**
 * The offer of the room in `space` that a share inbox takes, keyed by `id`,
 * from `from`, naming the host serving the room, this pattern's own.
 */
const offerEnvelope = (
  id: string,
  space: DID,
  title: string,
  from: string,
): RoomOffer => {
  const origin = hostOrigin();
  return {
    kind: CHAT_ROOM_OFFER_KIND,
    id,
    space,
    host: origin,
    ownerOrigin: origin,
    title: title.slice(0, OFFER_TITLE_MAX_LENGTH),
    from,
    sharedAt: Date.now(),
  };
};

/**
 * Offers a room to each of the event's `members`, naming the principal sending
 * it as its sender, in two steps. This one reads none of the profiles' inbox
 * pointers. It adds each member named by a profile to the room's participants,
 * once, by the first profile the event names for them, queues a notice for a
 * member named by no profile, unless `noticeWaiting` says one waits already,
 * and hands the offer and every profile to `deliverOffers`, which reads where
 * they point. A profile's inbox pointer can carry a label, such as its owner's
 * `PersonalSpace`, that neither the room's space nor this user's records
 * admit, and a transaction's writes are held to the labels of everything it
 * reads, so nothing written here or in this user's records depends on where a
 * profile points. A re-offer, one whose `noticeWaiting` is set, offers nothing
 * to a member the room's roster already lists, and drops their notice of the
 * room, which has nothing left to tell them. A member it adds to the
 * participants keeps theirs, since the add is an event of its own that can
 * fail; `joinRoom` drops it once the roster lists them.
 *
 * It runs as an event of its own, queued by the act that creates or offers
 * the room, so that it reads the room's space once the room's creation has
 * committed. While the space is not known, nothing is sent.
 */
const offerRooms = handler<OfferRoomEvent, OfferRoomsState>(
  (event, state) => {
    const space = spaceOf(event?.room);
    const from = currentPrincipal();
    if (!isWellFormedDID(space) || from === undefined) return;
    const roster = event.noticeWaiting === true
      ? event.room.key("participants").get() ?? []
      : [];
    const profiles: Cell<ChatManagerProfile>[] = [];
    // The members a re-offer finds on the room's roster, whose notices of the
    // room have nothing left to tell them.
    const joined = new Set<string>();
    for (const { recipient, profiles: named } of event.members ?? []) {
      if (roster.some((profile) => profileOwnerOf(profile) === recipient)) {
        joined.add(recipient);
        continue;
      }
      if ((named ?? []).length === 0) {
        if (event.noticeWaiting !== true) {
          state.outgoingNotices.push(
            noticeFor(recipient, event.id, event.room),
          );
        }
        continue;
      }
      state.joinRooms.send({ room: event.room, profile: named[0] });
      for (const profile of named) profiles.push(profile);
    }
    // Only a re-offer reads the roster, and it queues no notice, so the
    // notices are read only when one is found there.
    const kept = joined.size === 0 ? undefined : withoutNoticesOf(
      (state.outgoingNotices.get() ?? []) as ChatManagerNotice[],
      event.room,
      joined,
    );
    if (kept !== undefined) state.outgoingNotices.set(kept);
    if (profiles.length === 0) return;
    state.deliverOffers.send({
      offer: offerEnvelope(event.id, space, event.title ?? "", from),
      profiles,
    });
  },
);

/**
 * Sends the event's `offer` to each distinct share inbox the event's
 * `profiles` point at that takes offers (see `distinctInboxes()`), once
 * however many of the profiles point at it, and writes nothing else. A
 * profile's inbox pointer can carry a label, such as its owner's
 * `PersonalSpace`, that this user's records don't admit, and a transaction's
 * writes are held to the labels of everything it reads. A profile pointing at
 * no inbox that takes offers is sent nothing, and nothing records that.
 */
const deliverOffers = handler<
  DeliverOffersEvent,
  Record<PropertyKey, never>
>(
  (event) => {
    const offer = event?.offer;
    if (offer === undefined) return;
    for (const { pointer } of distinctInboxes(event.profiles ?? [])) {
      inboxOf(pointer.resolveAsCell()).key("receive").send(offer);
    }
  },
);

/**
 * What offering a room to a member someone added to it asks: the request,
 * the room, the member, and where to find their profiles.
 */
export interface OfferMemberEvent {
  /** Keys the request's outcome, and the offer. */
  requestId: string;

  /** The room. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  room: Cell<ChatRoomLink>;

  /** The room's title, which the offer carries. */
  title: string;

  /** The member's DID. */
  member: string;

  /** The member's profiles, when the add named one. */
  // `Cell<…>` is written out rather than reached through an alias, as for
  // `room`.
  profiles: Cell<ChatManagerProfile>[];

  /**
   * The rooms whose rosters the member's profiles are read from, when the
   * add named none.
   */
  // `Cell<…>` is written out rather than reached through an alias, as for
  // `room`.
  rosters: Cell<ChatRoomLink>[];
}

/** What `offerMember` is bound to. */
interface OfferMemberState {
  /** Each request's outcome. */
  requests: RequestsCell;

  /** Discards the outcomes the manager no longer keeps. */
  pruneOutcomes: Stream<PruneOutcomesEvent>;

  /** Notices waiting for a client to deliver them. */
  outgoingNotices: NoticesCell;

  /** Offers a room to the members it names. */
  offerRooms: Stream<OfferRoomEvent>;
}

/**
 * The profiles attesting `member` that the rosters of `rooms` list, in the
 * order the rooms, and then each roster, list them. A room's roster is read
 * as it was last stored. A profile two of the rosters list is listed twice,
 * which `offerRooms` and `deliverOffers` treat as once.
 */
const memberProfilesIn = (
  rooms: readonly Cell<ChatRoomLink>[],
  member: string,
): Cell<ChatManagerProfile>[] =>
  rooms.flatMap((room) => room.key("participants").get() ?? []).filter((
    profile,
  ) => profileOwnerOf(profile) === member);

/**
 * Offers the room an add admitted a member to, for `offerRoom`, which has
 * found that this user may: through the profiles the event names, or, where
 * it names none, those the rosters of its `rosters` rooms list for the member.
 * A member with no profile found gets a notice instead, and the request's
 * outcome says which. The offer is sent by `offerRooms`, an event of its own,
 * which reads where the profiles point apart from the outcome recorded here.
 * It runs as an event of its own so that the rosters are read through links
 * its event types as rooms, and a request with an outcome already recorded
 * changes nothing.
 */
const offerMember = handler<OfferMemberEvent, OfferMemberState>(
  (event, state) => {
    const requestId = event?.requestId;
    if (typeof requestId !== "string") return;
    const earlier = state.requests.key(requestId).get();
    if (earlier !== undefined && earlier.status !== "pending") return;
    const profiles = (event.profiles ?? []).length > 0
      ? event.profiles
      : memberProfilesIn(event.rosters ?? [], event.member);
    if (profiles.length === 0) {
      state.outgoingNotices.push(
        noticeFor(event.member, requestId, event.room),
      );
      keepOutcome(state.requests, state.pruneOutcomes, requestId, {
        status: "done",
        delivery: "noticed",
      });
      return;
    }
    state.offerRooms.send({
      room: event.room,
      id: requestId,
      title: event.title ?? "",
      members: [{ recipient: event.member, profiles }],
    });
    keepOutcome(state.requests, state.pruneOutcomes, requestId, {
      status: "done",
      delivery: "offered",
    });
  },
);

/** What `askForPeople` is bound to. */
interface AskForPeopleState {
  /** Whether the session has asked for the people its rooms hold. */
  asked: Writable<boolean>;
}

/**
 * Records that the session has asked for the people its rooms hold, as a
 * picker of them is opened, so that `askedPeople` reads the listed rooms'
 * rosters from then on. It writes nothing else, so it takes no reviewed
 * gesture.
 */
const askForPeople = handler<unknown, AskForPeopleState>((_event, state) => {
  if (state.asked.get() !== true) state.asked.set(true);
});

/** What joining a room asks: the room, and the profile to join it as. */
export interface JoinRoomsEvent {
  /** The room to join. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  room: Cell<ChatRoomLink>;

  /** This user's profile. */
  profile: Cell<ChatProfile>;
}

/** The room's stream that adds a profile to its participants. */
function joinStreamOf(
  room: Cell<ChatRoomLink>,
): Cell<{ addParticipant: Stream<{ profile: Cell<ChatProfile> }> }>;
function joinStreamOf(room: Cell<ChatRoomLink>): unknown {
  return room;
}

/**
 * Adds the event's profile to the room's participants, through the room's own
 * `addParticipant`, the one writer its roster admits, so that whoever creates
 * a room, and each member it is offered to by a profile, is listed in it
 * without a step of their own. It runs as an event of its own, queued by the
 * act that creates or offers the room, so that the room's streams exist when
 * it sends. A profile that hasn't resolved is added to nothing.
 */
const joinRooms = handler<JoinRoomsEvent, Record<PropertyKey, never>>(
  (event) => {
    // TODO(roster-stopgap): A stop-gap. A member offered the room by no
    // profile, such as one named by principal alone, is never sent here, so
    // isn't on the room's roster until a host lists them as they open the
    // room. Add each member once their manager lists the room without a step
    // of their own.
    const profile = event?.profile?.resolveAsCell();
    if (profile === undefined || profile.get() === undefined) return;
    joinStreamOf(event.room).key("addParticipant").send({ profile });
  },
);

/** What listing a new room asks: the room, and what to register with it. */
export interface ListRoomsEvent {
  /** The room to list. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  room: Cell<ChatRoomLink>;

  /** The kind of room it is. */
  kind: ChatRoomKind;

  /** A direct room's counterpart; absent for a group room. */
  counterpart?: string;

  /** A direct room's counterpart's profile, when one is known. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  counterpartProfile?: Cell<unknown>;

  /** A group room's title; absent for a direct room. */
  title?: string;

  /** When the room was created, in milliseconds since the epoch. */
  since: number;
}

/**
 * Lists a room this user created in their catalog, as `listRoom()` does, and
 * records their membership of it, at the catalog entry's revision, so that
 * the manager holds the room's link once nothing can read the room: a
 * deleted room is listed under `deletedRooms` by that record. It runs as an
 * event of its own, queued by the one that creates the room, so that the
 * catalog is read apart from that creation: a transaction's writes are held
 * to the labels of everything it reads, and the catalog can carry a label,
 * such as its owner's `PersonalSpace`, that the room's space doesn't admit.
 * While the room's space is not known, nothing is listed.
 */
const listRooms = handler<
  ListRoomsEvent,
  { catalog: CatalogCell; roomMembership: RoomMembershipCell }
>((event, { catalog, roomMembership }) => {
  const space = spaceOf(event?.room);
  if (!isWellFormedDID(space)) return;
  listRoom(catalog, space, { title: event.title, since: event.since });
  // A membership holds the room as resolved, as every other membership's
  // handler resolves it, so that comparing two compares their links alone.
  const room = event.room.resolveAsCell();
  const memberships = roomMembership.get() ?? [];
  if (memberships.some((known) => sameRoom(known.room, room))) return;
  const revision = readSharedSpaceCatalog(catalog).entries[space]?.revision ??
    eventKey();
  roomMembership.set([
    ...memberships,
    {
      room,
      kind: event.kind,
      ...(event.counterpart === undefined
        ? {}
        : { counterpart: event.counterpart }),
      ...(event.counterpartProfile === undefined
        ? {}
        : { counterpartProfile: event.counterpartProfile }),
      ...(event.title === undefined ? {} : { title: event.title }),
      since: epochNsecFromMsec(event.since),
      state: "saved",
      revision,
      catalogRevision: revision,
    },
  ]);
});

/**
 * A room's result, as the link an index entry holds. The room is created
 * where the link can't be typed as a cell, and stored as a link to it.
 */
function roomLinkOf(room: unknown): Cell<ChatRoomLink>;
function roomLinkOf(room: unknown): unknown {
  return room;
}

/**
 * `handle`, a room as a manager record holds it, as the link an event naming
 * a room carries. The event's own schema decides what its handler reads of
 * the room, so this re-types the handle and reads nothing.
 */
function linkedRoom(handle: Cell<unknown>): Cell<ChatRoomLink>;
function linkedRoom(handle: unknown): unknown {
  return handle;
}

/**
 * Whether `a` and `b` link the same room, by the links themselves: neither is
 * resolved, so no room is read. A membership holds the room's link as its
 * handler resolved it, and so does every record and event it is compared with.
 */
const sameRoom = (a: object | undefined, b: object | undefined): boolean =>
  Writable.equalLinks(a, b);

/**
 * The record a room's creator wrote, which the room's `about` links, as a
 * cell: what `principalOf()` reads the creator from, and what reads without
 * the room running. It holds nothing for a space's own chat.
 */
function aboutRecordOf(room: Cell<ChatRoomLink>): Cell<AboutRecord>;
function aboutRecordOf(room: Cell<ChatRoomLink>): unknown {
  return room.key("about").key("record");
}

/**
 * The kind of room `room` is, as its own records say: `direct` or `group`, and
 * absent for anything they don't say is a room.
 */
const roomKindOf = (
  room: Cell<ChatRoomLink>,
): "direct" | "group" | undefined => {
  const kind = aboutRecordOf(room).key("kind").get() ??
    room.key("about").key("kind").get();
  return kind === "direct" || kind === "group" ? kind : undefined;
};

/** How a room `createRoom()` makes differs by its kind. */
interface RoomOptions {
  /** A group room's title. */
  title?: string;

  /** A direct room's other member. */
  counterpart?: string;

  /** A direct room's other member's profile, when one is known. */
  counterpartProfile?: Cell<unknown>;

  /**
   * Whether the room's space admits anyone with its link, with WRITE: its
   * address is then all that keeps it private.
   */
  joinableByLink?: boolean;

  /** The other members to offer the room to. */
  offerTo?: readonly OfferedMember[];
}

/**
 * Creates a room in a space of its own, as the space's root, and records its
 * entry, all in one transaction: the space's grants and its declared kind are
 * part of creating it, so nothing has to commit apart. Registering the room's
 * space in the user's catalog, adding this user to the room's participants,
 * and telling each other member of the room, by an offer to each member in
 * `offerTo` and a notice for a client to deliver to every other, are queued to
 * follow, so that the transaction writing the room reads neither the user's
 * catalog nor the manager's own records: either can carry their owner's label,
 * which the room's space doesn't admit, and a transaction's writes are held to
 * the labels of everything it reads.
 *
 * The space's name is pending on the first run, which the runtime discards and
 * runs again with the name resolved. Nothing is sent until the name resolves,
 * since a discarded run's sends may still be delivered.
 */
const createRoom = (
  state: ManagerActState,
  requestId: string,
  kind: ChatRoomKind,
  members: readonly DID[],
  {
    title,
    counterpart,
    counterpartProfile,
    joinableByLink = false,
    offerTo = [],
  }: RoomOptions = {},
): ChatIndexEntry => {
  const now = Date.now();
  const createdAt = epochNsecFromMsec(now);
  // The room's space grants this user and each other member OWNER, so any
  // member can add others, and, for a room joinable by its link, everyone
  // WRITE.
  const grants = Object.fromEntries([
    ...members.map((member) => [member, "OWNER"]),
    ...(joinableByLink ? [["*", "WRITE"]] : []),
  ]) as InSpaceGrants;
  const room = roomLinkOf(
    FabriChatRoom.inSpace(undefined, {
      grants,
      root: true,
      spaceKind: CHAT_ROOM_OFFER_KIND,
    })({
      about: {
        kind,
        createdAt,
        ...(title === undefined ? {} : { title }),
      },
    }),
  );
  // A member named by principal alone has no profile to offer the room
  // through, so `offerRooms` queues a notice for them.
  const offered = offerTo.map(({ recipient }) => recipient);
  const told: OfferedMember[] = [
    ...offerTo,
    ...members.filter((member) => !offered.includes(member)).map((
      recipient,
    ) => ({ recipient, profiles: [] })),
  ];
  const space = spaceOf(room);
  if (isWellFormedDID(space)) {
    state.listRooms.send({
      room,
      kind,
      ...(counterpart === undefined ? {} : { counterpart }),
      ...(counterpartProfile === undefined ? {} : { counterpartProfile }),
      ...(title === undefined ? {} : { title }),
      since: now,
    });
    if (state.myProfile !== undefined) {
      state.joinRooms.send({ room, profile: state.myProfile });
    }
    if (told.length > 0) {
      state.offerRooms.send({
        room,
        id: requestId,
        title: title ?? "",
        members: told,
      });
    }
  }
  return {
    room,
    kind,
    ...(counterpart === undefined ? {} : { counterpart }),
    ...(counterpartProfile === undefined ? {} : { counterpartProfile }),
    since: createdAt,
  };
};

/**
 * Helper for `openDirect`, which offers `room`, a direct room it found, to
 * `counterpart` through the share inbox `profile` points at, by `offerRooms`
 * as a new one is offered, when the room was offered them nothing: a notice
 * for them of the room is still waiting. `offerRooms` adds `profile` to the
 * room's roster, wherever the profile points, and `joinRoom` drops the notice
 * once the roster lists them. A counterpart the room's roster lists has joined
 * the room already, and `offerRooms` offers them nothing and drops the
 * notice, and nothing is offered to one named by no profile. Nothing is
 * offered either when `requestId`, which keys the offer, is longer than a
 * share inbox keeps an offer's `id`, since the inbox would cut it short and
 * could take it for another's. It reads none of the room, which `offerRooms`
 * reads, as the one room its event names.
 */
const reofferDirect = (
  state: ManagerActState,
  requestId: string,
  room: Cell<unknown>,
  counterpart: string,
  profile: Cell<ChatManagerProfile> | undefined,
): void => {
  const waiting = (state.outgoingNotices.get() ?? []).some((notice) =>
    notice.recipient === counterpart && sameRoom(notice.room, room)
  );
  if (!waiting || requestId.length > OFFER_ID_MAX_LENGTH) return;
  if (profile === undefined) return;
  if (!isWellFormedDID(spaceOf(room))) return;
  state.offerRooms.send({
    room: linkedRoom(room),
    id: requestId,
    title: "",
    members: [{ recipient: counterpart, profiles: [profile] }],
    noticeWaiting: true,
  });
};

/**
 * Performs one manager act: finding or creating a direct room, creating a
 * group room, offering a room to a member added to it, accepting a room,
 * forgetting one, or reporting a notice delivered. Each act's outcome is
 * recorded under its `requestId`, and a request already decided changes
 * nothing. A start that creates a room commits
 * only from `commitStart` under a reviewed `ChatStart`; without one, its run
 * is refused whole, and it records no outcome.
 */
const performManagerAct = (
  event: ManagerStreamEvent | undefined,
  state: ManagerActState,
): void => {
  const { act, catalog, direct, requests, outgoingNotices } = state;
  const requestId = event?.requestId ?? eventKey();
  const earlier = requests.key(requestId).get();
  if (earlier !== undefined && earlier.status !== "pending") {
    // A start sent again under its id is shown its outcome again, which the
    // session sending it may not hold, with the recorded reason for a
    // refusal.
    if (isStart(act)) {
      showStartOutcome(state, requestId, earlier);
    }
    return;
  }
  const typed = event?.target?.value?.trim();

  // A chat is started by someone who can take part in it, and taking part
  // needs a profile.
  if (
    isStart(act) &&
    state.myProfile?.get() === undefined
  ) {
    recordOutcome(state, requestId, {
      status: "refused",
      reason: "Starting a chat needs a profile.",
    });
    return;
  }
  if (act === "delivered") {
    const id = event?.id ?? state.id;
    // An event's type doesn't refuse an event that lacks a field it requires,
    // so each act refuses the request itself, where a rendered control's
    // binding doesn't supply the field.
    if (typeof id !== "string") {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The request names no notice.",
      });
      return;
    }
    outgoingNotices.set(
      ((outgoingNotices.get() ?? []) as ChatManagerNotice[]).filter((
        notice,
      ) => notice.id !== id),
    );
    return;
  }

  // A start needs to know who this user is, to leave them out of the
  // room's other members, and an offer, to offer the room to no one but
  // others.
  const self = currentPrincipal();
  if ((isStart(act) || act === "offerRoom") && self === undefined) {
    recordOutcome(state, requestId, {
      status: "refused",
      reason: "Starting or offering a chat needs a signed-in user.",
    });
    return;
  }

  if (act === "openDirect") {
    // A participant's chip names the person by their profile, whose own it
    // is by the rule every reader of a person's profiles applies
    // (`profileOwnerOf()`). A `name` that is no one's profile names no one,
    // so it is offered nothing either.
    const named = event?.target?.name;
    const namedPrincipal = named === undefined
      ? undefined
      : profileOwnerOf(named);
    // A chip a room rendered before its control named a profile names the
    // person by principal. Such a start finds or creates the room, but offers
    // it to no one, since it carries no profile.
    // TODO(counterpart-field): Stop reading `target.dataset.counterpart` once
    // no deployed room renders a chip that sends it, and record the contract
    // break that removing the field from the event's type is.
    const counterpart = event?.counterpart ?? namedPrincipal ??
      event?.target?.dataset?.counterpart ?? typed;
    if (!isPrincipalDID(counterpart)) {
      const reason = "The counterpart is not a principal.";
      // The session is shown the text it sent, which says what is wrong
      // with it. The recorded reason outlives the session, and is shown
      // again to a start sent again under its id, so it holds no text a
      // person typed.
      recordOutcome(
        state,
        requestId,
        { status: "refused", reason },
        counterpart === undefined || counterpart === ""
          ? undefined
          : debugStr`${reason} Received: $long${counterpart}`,
      );
      return;
    }
    if (counterpart === self) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The counterpart is this user.",
      });
      return;
    }
    // The room is offered through the profile's inbox, so the profile has to
    // be the counterpart's own.
    const profile = event?.profile ??
      (namedPrincipal === undefined ? undefined : named);
    if (
      profile !== undefined &&
      profileOwnerOf(profile) !== counterpart
    ) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The profile is not the counterpart's.",
      });
      return;
    }
    const known = liveDirect(direct.key(counterpart).get());
    if (known !== undefined) {
      // Restores an archived entry at the revision just read, as `listRoom`
      // says: starting the chat is the choice to have it listed.
      const knownSpace = spaceOf(known.room);
      if (isWellFormedDID(knownSpace)) listRoom(catalog, knownSpace);
      // `direct` holds the room as its creation returned it, and a
      // membership holds it resolved; resolving reads this one room.
      const resolved = known.room.resolveAsCell();
      const memberships = state.roomMembership.get() ?? [];
      if (
        memberships.some((entry) =>
          sameRoom(entry.room, resolved) && entry.state === "archived"
        )
      ) {
        state.roomMembership.set(
          memberships.map((entry) =>
            sameRoom(entry.room, resolved)
              ? {
                ...entry,
                state: "saved",
                revision:
                  readSharedSpaceCatalog(catalog).entries[knownSpace ?? ""]
                    ?.revision ?? eventKey(),
              }
              : entry
          ),
        );
      }
      reofferDirect(state, requestId, known.room, counterpart, profile);
      recordOutcome(state, requestId, { status: "done", entry: known });
      return;
    }
    const entry = createRoom(state, requestId, "direct", [counterpart], {
      counterpart,
      ...(profile === undefined ? {} : { counterpartProfile: profile }),
      offerTo: profile === undefined ? [] : [{
        recipient: counterpart,
        profiles: [profile],
      }],
    });
    direct.key(counterpart).set(entry);
    recordOutcome(state, requestId, { status: "done", entry });
    return;
  }

  if (act === "createGroup") {
    const draft = state.fromDraft === true ? state.draft.get() : undefined;
    const title = (event?.title ?? draft?.title ?? "").trim();
    if (title === "") {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "A group room needs a title.",
      });
      return;
    }
    if (draft === undefined && !Array.isArray(event?.members)) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "A group's members must be listed.",
      });
      return;
    }
    const listed = event?.members ?? principalsIn(draft?.members ?? "");
    const notPrincipals = listed.filter((member) => !isPrincipalDID(member));
    if (notPrincipals.length > 0) {
      const reason = "A group's members must be principals.";
      // As for a direct room, the session is shown what it sent that isn't
      // one, and the recorded reason holds no text a person typed.
      recordOutcome(
        state,
        requestId,
        { status: "refused", reason },
        debugStr`${reason} Received: $long${notPrincipals}`,
      );
      return;
    }
    // A member named by profile, the event's or else the draft's, is the
    // principal the profile attests, so a profile attesting none names no
    // one, and is refused rather than left out.
    const named = (event?.profiles ?? draft?.picked ?? []).map((
      profile,
    ): NamedMember => {
      const recipient = profileOwnerOf(profile);
      return { profile, ...(recipient !== undefined && { recipient }) };
    });
    if (named.some(({ recipient }) => !isPrincipalDID(recipient))) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "A member's profile attests no principal.",
      });
      return;
    }
    // This user is offered nothing, so their own profiles are left out.
    const others = named.filter(({ recipient }) => recipient !== self);
    // Each other member named by profile is offered the room through every
    // profile naming them, by `offerRooms`, which reads where the profiles
    // point apart from this transaction, and added to its participants once.
    const offerTo = others.reduce<OfferedMember[]>(
      (found, { recipient, profile }) => {
        if (!isPrincipalDID(recipient)) return found;
        const known = found.find((each) => each.recipient === recipient);
        return known === undefined
          ? [...found, { recipient, profiles: [profile] }]
          : found.map((each) =>
            each === known
              ? { recipient, profiles: [...each.profiles, profile] }
              : each
          );
      },
      [],
    );
    const members = otherMembers(
      [...listed, ...offerTo.map(({ recipient }) => recipient)],
      self ?? "",
    );
    const joinableByLink = event?.joinableByLink ??
      draft?.joinableByLink ?? false;
    const entry = createRoom(state, requestId, "group", members, {
      title,
      joinableByLink,
      offerTo,
    });
    if (state.fromDraft === true) state.draft.set(EMPTY_DRAFT);
    recordOutcome(state, requestId, { status: "done", entry });
    return;
  }

  const named = event?.room ??
    (state.room === undefined ? undefined : linkedRoom(state.room));
  const room = named?.resolveAsCell();
  if (room === undefined) {
    recordOutcome(state, requestId, {
      status: "refused",
      reason: "The request names no room.",
    });
    return;
  }

  const catalogEntries = readSharedSpaceCatalog(catalog).entries;
  dropDeletedNotices(state, catalogEntries);
  const memberships = effectiveMemberships(
    state.roomMembership.get() ?? [],
    catalogEntries,
  );
  const membership = memberships.find((known) => sameRoom(known.room, room));
  const candidateContainer = event?.container ?? state.container;
  const container = candidateContainer?.get() === undefined
    ? undefined
    : candidateContainer;
  const declared = container?.key("chatRoom").get();
  const hasDeclaration = declared !== undefined && equals(declared, room);

  // A notice that a room changed tells of a room the user keeps, and joins
  // them to no other.
  const notice = act === "joinRoom" ? event?.notice : undefined;
  if (notice !== undefined && membership?.state !== "saved") return;

  // A room this user's chats list already is one they have joined, so
  // joining it again changes nothing, and a join that names no request
  // records nothing either: a caller may send one each time the person
  // enters the room. A room the catalog lists with no membership, as one
  // listed before memberships were recorded is, gets its membership from the
  // first such join not marked `ifListed`, as a visit sends; one marked so
  // leaves it as it is. A join marked `ifListed`, as a write in the room
  // sends, or `messageAct`, only ever brings a listed room up to date, with
  // or without a request, and makes no other room one of this user's chats:
  // an unlisted room stays unlisted, and a forgotten one stays forgotten.
  const joinedSpace = spaceOf(room);
  const ifListed = act === "joinRoom" &&
    (event?.ifListed === true || event?.messageAct === true);
  const listed = membership?.state === "saved" ||
    (membership === undefined && ifListed &&
      listsRoomIn(catalog.get(), joinedSpace));
  if (ifListed && !listed) {
    if (event?.requestId !== undefined) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The room isn't among this user's chats.",
      });
    }
    return;
  }
  if (
    act === "joinRoom" && listed &&
    (ifListed || event?.requestId === undefined)
  ) {
    // Every message and reaction in the room sends one of these, and none of
    // them changes the room's title, so those leave the room unread: a
    // message's carries where the conversation stands, which the membership
    // notes. Any other join reads only `about`, whose links it doesn't
    // follow, and the room's message count and newest time, and writes the
    // catalog and the membership only where what they hold differs from the
    // room's, which a retitle or another member's message makes them. A room
    // listed only through a container has no catalog entry, and gets no
    // write there. A room this user holds a notice of has its roster read
    // too, so that a notice whose recipient has joined since is dropped.
    // A notice that the room changed is marked acted on as the title is
    // brought up, so the user's host acts on it once.
    dropJoinedNotices(state, room);
    const known = state.roomMembership.get() ?? [];
    if (isWellFormedDID(joinedSpace) && event?.messageAct !== true) {
      const title = room.key("about").get()?.title;
      refreshListedTitle(catalog, joinedSpace, title);
      if (isSharedSpaceNoticeMark(notice)) {
        markSharedSpaceNoticeIn(catalog, notice);
      }
      noteHeard(state.roomMembership, known, room, {
        title,
        activity: activityOf(room),
      });
    } else if (event?.messageAct === true) {
      noteHeard(state.roomMembership, known, room, {
        activity: event.activity,
      });
    }
    if (event?.requestId !== undefined) {
      recordOutcome(state, requestId, { status: "done" });
    }
    return;
  }

  if (act === "offerRoom") {
    // The manager tells someone only of a room of its user's own, which its
    // user may add people to: one its catalog lists, in a space its user
    // holds OWNER on.
    const space = spaceOf(room);
    if (!isWellFormedDID(space) || !listsRoomIn(catalog.get(), space)) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The room isn't among this user's chats.",
      });
      return;
    }
    // An access list the run doesn't hold yet, as a served run may not for a
    // room created moments before, says nothing of this user's level, so
    // only a level it states refuses.
    const access = spaceAccess(room);
    if (access !== undefined && access !== "OWNER") {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "This user can't add people to the room.",
      });
      return;
    }
    // People are added only to a group room, which its creator's record
    // says it is; a link to anything else in the room's space, such as one
    // of its messages, has no such record.
    if (aboutRecordOf(room).key("kind").get() !== "group") {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The request names no group room.",
      });
      return;
    }
    // The request's id is the offer's, which a share inbox cuts to a bounded
    // length, so a longer one could be taken for another's.
    if (requestId.length > OFFER_ID_MAX_LENGTH) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The request's id is too long to key an offer by.",
      });
      return;
    }
    // A member named by profile is the principal the profile attests, so a
    // profile attesting none names no one.
    const named = event?.profile;
    const attested = named === undefined ? undefined : profileOwnerOf(named);
    if (named !== undefined && !isPrincipalDID(attested)) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "A member's profile attests no principal.",
      });
      return;
    }
    const member = event?.member ?? attested;
    if (!isPrincipalDID(member)) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The member is not a principal.",
      });
      return;
    }
    if (attested !== undefined && attested !== member) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The profile is not the member's.",
      });
      return;
    }
    if (member === self) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The member is this user.",
      });
      return;
    }
    // A member named by principal alone is offered the room through the
    // profiles that the roster of the direct room this user shares with
    // them, and the room's own, list for them: one room besides the room
    // itself, read by an event of its own, which the links' types there let
    // read the rosters.
    const known = named === undefined
      ? liveDirect(direct.key(member).get())
      : undefined;
    state.offerMember?.send({
      requestId,
      room,
      title: room.key("about").get()?.title ?? "",
      member,
      profiles: named === undefined ? [] : [named],
      rosters: named !== undefined
        ? []
        : known === undefined
        ? [room]
        : [linkedRoom(known.room), room],
    });
    return;
  }

  if (act === "forget") {
    // Forgetting archives the room's entry, at the revision the list the
    // request came from showed, so a choice made since is not overridden.
    const revision = event?.revision ?? state.revision;
    if (typeof revision !== "string") {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The request names no revision of the room's entry.",
      });
      return;
    }
    if (membership !== undefined || container !== undefined) {
      const source = container === undefined
        ? undefined
        : readSharedSpaceCatalog(catalog).entries[spaceOf(container) ?? ""];
      const standalone = catalogEntries[spaceOf(room) ?? ""];
      const currentRevision = standalone?.kind === CHAT_ROOM_OFFER_KIND
        ? standalone.state === "saved" ? standalone.revision : undefined
        : membership?.state === "saved"
        ? membership.revision
        : undefined;
      if (currentRevision !== revision) {
        recordOutcome(state, requestId, {
          status: "refused",
          reason: "The room's entry changed since it was listed.",
        });
        return;
      }
      const kind = membership?.kind ?? roomKindOf(room);
      if (kind !== "direct" && kind !== "group") {
        recordOutcome(state, requestId, {
          status: "refused",
          reason: "The request names no room.",
        });
        return;
      }
      if (
        standalone?.kind === CHAT_ROOM_OFFER_KIND &&
        standalone.state === "saved"
      ) {
        const changed = changeSharedSpaceMembershipIn(catalog, {
          space: standalone.space,
          id: eventKey(),
          expectedRevision: standalone.revision,
          state: "archived",
        });
        if (changed.status === "conflict") {
          recordOutcome(state, requestId, {
            status: "refused",
            reason: "The room's entry changed since it was listed.",
          });
          return;
        }
      }
      const entryContainer = membership?.container ?? container;
      const catalogRevision = standalone?.kind === CHAT_ROOM_OFFER_KIND
        ? readSharedSpaceCatalog(catalog).entries[standalone.space]?.revision
        : membership?.catalogRevision;
      const counterpart = forgottenCounterpart(
        kind,
        membership,
        direct.get() ?? {},
        room,
      );
      const title = membership?.title ?? room.key("about").get()?.title;
      const entry: RoomMembership = {
        room,
        ...(entryContainer !== undefined && { container: entryContainer }),
        kind,
        ...(counterpart === undefined ? {} : { counterpart }),
        ...(membership?.counterpartProfile !== undefined && {
          counterpartProfile: membership.counterpartProfile,
        }),
        ...(title === undefined ? {} : { title }),
        since: membership?.since ?? epochNsecFromMsec(source?.since ?? 0),
        state: "archived",
        revision: eventKey(),
        ...(catalogRevision !== undefined && { catalogRevision }),
      };
      state.roomMembership.set([
        ...memberships.filter((known) => !sameRoom(known.room, room)),
        entry,
      ]);
      recordOutcome(state, requestId, { status: "done" });
      return;
    }
    // The catalog names a room by its space, which holds at most one room,
    // its root; a link to anything else in that space, such as one of the
    // room's messages, names no room to forget.
    const kind = roomKindOf(room);
    if (kind === undefined) {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The request names no room.",
      });
      return;
    }
    // An entry no longer saved, archived or removed by another client since
    // the list was read, has moved on from any revision a list showed.
    const space = spaceOf(room);
    const entry = isWellFormedDID(space)
      ? readSharedSpaceCatalog(catalog).entries[space]
      : undefined;
    const changed = isWellFormedDID(space) &&
        entry?.kind === CHAT_ROOM_OFFER_KIND && entry.state === "saved"
      ? changeSharedSpaceMembershipIn(catalog, {
        space,
        id: eventKey(),
        expectedRevision: revision,
        state: "archived",
      })
      : undefined;
    if (changed === undefined || changed.status === "conflict") {
      recordOutcome(state, requestId, {
        status: "refused",
        reason: "The room's entry changed since it was listed.",
      });
      return;
    }
    const counterpart = forgottenCounterpart(
      kind,
      membership,
      direct.get() ?? {},
      room,
    );
    state.roomMembership.set([
      ...memberships,
      {
        room,
        kind,
        ...(counterpart === undefined ? {} : { counterpart }),
        since: epochNsecFromMsec(entry?.since ?? 0),
        state: "archived",
        revision: eventKey(),
        catalogRevision: readSharedSpaceCatalog(catalog).entries[space ?? ""]
          ?.revision,
      },
    ]);
    recordOutcome(state, requestId, { status: "done" });
    return;
  }

  // `accept` and `joinRoom`. The kind comes from the record the room's
  // creator wrote, or the view of a container's declared conversation.
  const record = aboutRecordOf(room);
  const kind = roomKindOf(room);
  const space = spaceOf(room);
  if (
    currentPrincipal() === undefined || spaceAccess(room) === "none" ||
    (kind !== "direct" && kind !== "group") || !isWellFormedDID(space)
  ) {
    recordOutcome(state, requestId, {
      status: "refused",
      reason: "The room can't be read by this user.",
    });
    return;
  }
  if (container !== undefined && !hasDeclaration) {
    recordOutcome(state, requestId, {
      status: "refused",
      reason: "The container does not declare this room.",
    });
    return;
  }
  if (container === undefined && record.key("kind").get() === undefined) {
    recordOutcome(state, requestId, {
      status: "refused",
      reason: "The room needs its container's chat declaration.",
      code: "space-own-chat",
    });
    return;
  }
  // A direct room's counterpart is its creator, as its `about` is labeled,
  // whatever the event claims. A room this user created is found again with
  // `openDirect`, and its label names no one else; joining it lists it
  // again, leaving `direct`, which holds it under its counterpart, as it is.
  const creator = kind === "direct"
    ? principalOf(record, "authored-by")
    : undefined;
  const ownDirect = act === "joinRoom" && creator !== undefined &&
    creator === currentPrincipal();
  const refusal = kind !== "direct" || ownDirect
    ? undefined
    : creator === undefined
    ? "The room's creator can't be verified."
    : creator === currentPrincipal()
    ? "The room was created by this user."
    : event?.counterpart !== undefined && event.counterpart !== creator
    ? "The counterpart is not the room's creator."
    : undefined;
  if (refusal !== undefined) {
    recordOutcome(state, requestId, {
      status: "refused",
      reason: refusal,
    });
    return;
  }
  const counterpart = ownDirect ? undefined : creator;
  const counterpartProfile = counterpart === undefined
    ? undefined
    : rosterProfileOf(room, counterpart);
  const title = room.key("about").get()?.title;
  const activity = activityOf(room);
  // A room the catalog lists already is listed from when the catalog
  // admitted it, so recording its membership leaves its place in the list
  // as it was.
  const entry: ChatIndexEntry = {
    room,
    kind,
    ...(counterpart === undefined ? {} : { counterpart }),
    ...(counterpartProfile === undefined ? {} : { counterpartProfile }),
    ...(title === undefined ? {} : { title }),
    ...(activity === undefined ? {} : { activity }),
    since: epochNsecFromMsec(catalogEntries[space]?.since ?? Date.now()),
  };
  // Registers the room, or restores an archived entry at the revision just
  // read, as `listRoom` says: accepting the room, or joining it, is the
  // choice to have it listed. An acceptance made on the person's behalf,
  // which `keepArchived` marks, is no such choice, and leaves an archived
  // entry as it is; a join is always the person's own.
  const restore = act === "joinRoom" || event?.keepArchived !== true;
  const catalogManaged = record.key("kind").get() !== undefined ||
    container === undefined ||
    catalogEntries[space]?.kind === CHAT_ROOM_OFFER_KIND ||
    membership?.catalogRevision !== undefined;
  if (catalogManaged) listRoom(catalog, space, { title, restore });
  // A membership is recorded for a standalone room too, so that the manager
  // holds the room's link once nothing can read the room: a deleted room is
  // listed under `deletedRooms` by that record.
  if (container !== undefined || membership !== undefined || catalogManaged) {
    if (
      membership === undefined || (membership.state === "archived" && restore)
    ) {
      const entryContainer = container ?? membership?.container;
      const catalogRevision = catalogManaged
        ? readSharedSpaceCatalog(catalog).entries[space]?.revision
        : undefined;
      state.roomMembership.set([
        ...memberships.filter((known) => !sameRoom(known.room, room)),
        {
          ...entry,
          // A room this user created names no counterpart in its label, so
          // rejoining it keeps the one its membership recorded, and that
          // one's profile.
          ...(entry.counterpart === undefined &&
              membership?.counterpart !== undefined
            ? {
              counterpart: membership.counterpart,
              ...(membership.counterpartProfile !== undefined && {
                counterpartProfile: membership.counterpartProfile,
              }),
            }
            : {}),
          ...(entryContainer !== undefined && { container: entryContainer }),
          since: membership?.since ?? entry.since,
          ...(catalogRevision !== undefined && { catalogRevision }),
          revision: catalogRevision ?? eventKey(),
          state: "saved",
        },
      ]);
    } else {
      // The stored records, not the catalog's view of them, so that only the
      // title and the activity change.
      noteHeard(state.roomMembership, state.roomMembership.get() ?? [], room, {
        title,
        activity,
      });
    }
  }
  dropJoinedNotices(state, room);
  // A held direct room whose space is deleted does not keep a received one
  // out, as it does not for `openDirect`: the first replacement offered to
  // either side is the one both hold.
  if (
    kind === "direct" && counterpart !== undefined &&
    liveDirect(direct.key(counterpart).get()) === undefined
  ) {
    direct.key(counterpart).set(entry);
  }
  recordOutcome(state, requestId, { status: "done", entry });
};

/**
 * Starts a chat, finding or creating a direct room or creating a group room,
 * from a reviewed `ChatStart` on `ChatStartSurface`: a room's `about` record
 * names this handler and that action as its only writer, so a start that
 * creates a room commits only from that gesture. A start that finds a direct
 * room commits without one, and may offer the room to its counterpart, as
 * `offerRoom` offers a room without one: the start that created the room, and
 * granted them access, was the gesture.
 */
export const commitStart = handler<ManagerStreamEvent, ManagerActState>(
  (event, state) => performManagerAct(event, state),
);

/**
 * Performs one of the manager's other acts: offering a room to a member added
 * to it, accepting a room, joining one, forgetting one, or reporting a notice
 * delivered. None of them needs a gesture. Each changes only this user's own
 * manager, except that offering one tells the member of a room this user may
 * add people to, and adds them to its participants by a profile found for
 * them, which the add that admitted them was the gesture for.
 */
export const commitManager = handler<ManagerStreamEvent, ManagerActState>(
  (event, state) => performManagerAct(event, state),
);

/** What picking a group's member asks: the member's profile. */
export interface PickMemberEvent {
  /** The profile to pick, or to stop picking. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  profile?: Cell<ChatManagerProfile>;
}

/** What `pickMember` is bound to. */
interface PickMemberState {
  /** The session's group draft. */
  draft: Writable<GroupDraft>;

  /** A rendered control's profile, which an event's own outranks. */
  profile?: Cell<ChatManagerProfile>;
}

/**
 * Whether two profiles name the same person: they are the same cell, or they
 * are the same principal's own (`profileOwnerOf()`).
 */
const samePerson = (
  a: Cell<ChatManagerProfile>,
  b: Cell<ChatManagerProfile>,
): boolean => {
  if (equals(a, b)) return true;
  const principal = profileOwnerOf(a);
  return principal !== undefined &&
    principal === profileOwnerOf(b);
};

/**
 * Adds a profile to the members the session's group draft has picked, or,
 * when the draft has picked that person already, by this profile or another
 * of theirs, removes every profile of theirs it holds.
 */
const pickMember = handler<PickMemberEvent, PickMemberState>(
  (event, { draft, profile: bound }) => {
    const profile = event?.profile ?? bound;
    if (profile === undefined) return;
    const picked = draft.key("picked").get() ?? [];
    draft.key("picked").set(
      picked.some((known) => samePerson(known, profile))
        ? picked.filter((known) => !samePerson(known, profile))
        : [...picked, profile],
    );
  },
);

/** What a manager stores. Every field has a default. */
export interface FabriChatManagerInput {
  /**
   * The user's catalog for standalone membership and container discovery:
   * in a user's home space, Home's. A manager given none keeps one of its own.
   */
  sharedSpaceCatalog?: CatalogCell;

  /**
   * The direct room shared with each counterpart, for the rooms this manager
   * created or accepted, the ones its user's host accepted for them included.
   */
  direct?: DirectCell;

  /** Each request's outcome. */
  requests?: RequestsCell;

  /** Notices waiting for a client to deliver them. */
  outgoingNotices?: NoticesCell;
}

/** What a manager offers: `ChatManagerOutput`. */
export interface FabriChatManagerOutput {
  /** The manager's name, for lists of pieces. */
  [NAME]: string;

  /** The manager's rendering. */
  [UI]: VNode;

  /**
   * Every room this user belongs to and hasn't forgotten, newest first, other
   * than one the catalog marks deleted: a deletion is marked once a runtime of
   * this user hears of it, as opening the room does.
   */
  rooms: PerUser<ChatIndexEntry[]>;

  /**
   * The rooms `rooms` leaves out because their space is deleted, newest
   * first, among those this user holds a membership for, saved or archived.
   * A room from before the manager recorded memberships has none, and only
   * the catalog's `deleted` list shows it. A deleted room can't be read,
   * written or forgotten, so a client shows each as deleted and offers no
   * control for it.
   */
  deletedRooms: PerUser<ChatIndexEntry[]>;

  /**
   * The stored catalog used for standalone membership and container discovery.
   * `rooms` combines those discoveries with individual `roomMembership` choices;
   * a reader can inspect catalog membership here without computing the view.
   */
  sharedSpaceCatalog: SharedSpaceCatalogStorage;

  /** Explicit room membership, including forgotten conversations. */
  roomMembership: RoomMembership[];

  /** The direct room this user shares with each counterpart, by principal. */
  direct: Record<string, ChatIndexEntry>;

  /**
   * The outcome of each request, by the `requestId` its caller chose, for as
   * long as the manager keeps it: `OUTCOME_RETENTION_NSEC` from when it was
   * dated, among the latest `OUTCOME_COUNT_CAP`.
   */
  requests: Record<string, ChatRequestOutcome>;

  /**
   * The outcomes of the latest `START_OUTCOMES_KEPT` starts this session
   * sent, `openDirect` and `createGroup`, latest first: each as `requests`
   * records it, and again whenever the session sends one under an id already
   * decided.
   */
  startOutcomes: PerSession<ChatStartOutcome[]>;

  /**
   * Notices this user's requests have produced that no one has delivered,
   * other than those whose room's roster lists a profile attesting their
   * recipient.
   */
  outgoingNotices: PerUser<ChatManagerNotice[]>;

  /**
   * The people this user's rooms list, other than this user, for a session
   * that has asked for them (`askForPeople`), and no one before: by the
   * principal each one's profile attests, the profiles attesting it, each
   * once, in the order the rooms, newest first, list them. Until the session
   * asks, nothing reading it reads a room's roster.
   */
  people: PerSession<Record<string, ManagerProfileCell[]>>;

  /** The same as `people`, under the name a view reads it by. */
  askedPeople: PerSession<Record<string, ManagerProfileCell[]>>;

  /** Asks for `askedPeople`, for the session, as a picker of them opens. */
  askForPeople: Stream<unknown>;

  /** Finds or creates the direct room with a person. */
  openDirect: Stream<ManagerStreamEvent>;

  /** Creates a group room. */
  createGroup: Stream<ManagerStreamEvent>;

  /**
   * Offers someone added to a room the room, where this user may add people
   * to it, and records how they were told of it.
   */
  offerRoom: Stream<ManagerStreamEvent>;

  /** Records a room this user has been admitted to. */
  accept: Stream<ManagerStreamEvent>;

  /**
   * Makes a room this user has entered one of their chats: lists it, or
   * lists it again once forgotten. A room their chats list already keeps its
   * membership as it is; a join that no message or reaction sent brings its
   * catalog title up to date with the room's. A join marked `ifListed`, as a
   * write in the room sends, only brings a listed room up to date, and lists
   * no other.
   */
  joinRoom: Stream<ManagerStreamEvent>;

  /** Removes a room from this user's list. */
  forget: Stream<ManagerStreamEvent>;

  /** Reports a notice delivered. */
  delivered: Stream<ManagerStreamEvent>;

  /** The manager's data face, as one group. */
  [VIEWS]: { chats: FabriChatManagerView };
}

/** A manager's data face, for hosts that draw it natively. */
export type FabriChatManagerView = Omit<
  FabriChatManagerOutput,
  typeof NAME | typeof UI | typeof VIEWS
>;

/** A room in the manager's own rendering. */
interface ShownEntry {
  /** The room, as its entry holds it. */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  room: Cell<unknown>;

  /** The revision of the room's entry, which forgetting it names. */
  revision?: string;

  /** How the entry is labeled. */
  label: string;
}

/** A person the manager's rendering offers to name a new group's member by. */
interface ShownPerson {
  /** The profile a group is offered through, the first attesting them. */
  profile: ManagerProfileCell;

  /** What the control picking them says, which shows whether they are. */
  label: string;

  /**
   * What tells them apart from another person listed under the same name
   * (`sameNameMarks()`); empty where no one else shows their name.
   */
  mark: string;
}

/**
 * The other member of the direct `room`: the counterpart `direct`
 * holds the room under, for a room `direct` holds, or else the room's
 * creator, as its `about.record` is labeled, unless that is `self`. Absent
 * when neither names one, as when the label can't be read. It reads the room,
 * so only a handler, which reads the one room its event names, asks it.
 */
const counterpartOf = (
  direct: Record<string, ChatIndexEntry>,
  room: Cell<ChatRoomLink>,
  self: string | undefined,
): string | undefined => {
  const stored = Object.entries(direct).find(([, known]) =>
    equals(known.room, room)
  )?.[0];
  if (stored !== undefined) return stored;
  const creator = principalOf(aboutRecordOf(room), "authored-by");
  return creator === self ? undefined : creator;
};

/**
 * The first profile `room`'s roster lists that is `principal`'s own
 * (`profileOwnerOf()`); absent when the roster lists none. It reads the
 * room's roster and the label of each profile listed ahead of that one, so
 * only a handler, which reads the one room its event names, asks it.
 */
const rosterProfileOf = (
  room: Cell<ChatRoomLink>,
  principal: string,
): Cell<unknown> | undefined =>
  (room.key("participants").get() ?? []).find((profile) =>
    profileOwnerOf(profile) === principal
  );

/**
 * The counterpart `direct` holds `room` under, if it holds it as `room`
 * links it; it reads no room, so a room `direct` holds by another link to it
 * is not found.
 */
const storedCounterpartOf = (
  direct: Record<string, ChatIndexEntry>,
  room: object,
): string | undefined =>
  Object.entries(direct).find(([, known]) => sameRoom(known.room, room))?.[0];

/**
 * The counterpart a forgotten direct room's membership keeps: its own
 * record's, or else the one `direct` or the room's creator names now. A
 * room held only through the catalog has no record of its own, and `direct`
 * stops naming its counterpart once a replacement takes the room's place
 * there, so it is read while it still does.
 */
const forgottenCounterpart = (
  kind: ChatIndexEntry["kind"],
  membership: RoomMembership | undefined,
  direct: Record<string, ChatIndexEntry>,
  room: Cell<ChatRoomLink>,
): string | undefined =>
  kind === "direct"
    ? membership?.counterpart ?? counterpartOf(direct, room, currentPrincipal())
    : undefined;

/**
 * Whether the catalog says `room`'s space is deleted: its entry is in the
 * `deleted` state, which the runtime that hears of a deletion records
 * (`markSharedSpaceDeleted`). It reads no room, so a room deleted on the
 * server before any runtime of this user has heard of it reads as not
 * deleted until one has, as opening the room hears of it.
 */
const roomDeleted = (
  entries: Record<string, RoomCatalogEntry>,
  room: Cell<unknown> | Cell<ChatRoomLink>,
): boolean => entries[spaceOfLink(room) ?? ""]?.state === "deleted";

/**
 * The direct room `known` holds, unless the memory server says its space is
 * deleted: a deleted room is gone for both people, so it keeps no
 * conversation and no received room out, and the next `openDirect` or
 * acceptance replaces the entry. In a handler, a room whose space the memory
 * server has not answered for runs the handler again once it has. The
 * catalog's word is not read here: `openDirect` creates the replacement in
 * the transaction that asks, and a catalog entry's confidentiality label
 * would come into that transaction with the read.
 */
const liveDirect = (
  known: ChatIndexEntry | undefined,
): ChatIndexEntry | undefined =>
  known !== undefined && spaceDeleted(known.room) !== true ? known : undefined;

/**
 * `entries`, newest first. The handler clock counts whole seconds, so two rooms
 * created in one second share a `since`, and between them the one later in
 * `entries` comes first. The manager appends a membership when it records one,
 * so that is the room created later, unless a forget or a rejoin has since
 * moved the other's membership to the end; a restore leaves a membership where
 * it is. So the order is total.
 */
const newestFirst = <T extends ChatIndexEntry>(entries: readonly T[]): T[] =>
  entries.map((entry, index) => ({ entry, index })).sort((a, b) =>
    nsecOf(b.entry.since) < nsecOf(a.entry.since)
      ? -1
      : nsecOf(b.entry.since) > nsecOf(a.entry.since)
      ? 1
      : b.index - a.index
  ).map(({ entry }) => entry);

/**
 * The entries `memberships` lists, as `rooms` and `deletedRooms` list them:
 * each room once, a standalone room once per space, since its space holds no
 * other, and a membership recorded later than another for the same room in
 * its place. A direct room's counterpart is the one its membership recorded,
 * or else the one `direct` holds it under, its counterpart's profile is the
 * one its membership recorded, or else the one `direct` holds with the same
 * room, and its title is the one its
 * membership recorded, or else, for a standalone room, the title its catalog
 * entry holds. Nothing here reads a room.
 */
const listedEntries = (
  memberships: readonly RoomMembership[],
  catalog: Record<string, RoomCatalogEntry>,
  direct: Record<string, ChatIndexEntry>,
): ChatIndexEntry[] => {
  const keyOf = (membership: RoomMembership): string | undefined =>
    membership.container === undefined
      ? spaceOfLink(membership.room)
      : undefined;
  const latest = memberships.filter((membership, index) =>
    !memberships.some((other, later) =>
      later > index && (
        sameRoom(other.room, membership.room) ||
        (keyOf(membership) !== undefined &&
          keyOf(other) === keyOf(membership))
      )
    )
  );
  return newestFirst(latest.map((membership): ChatIndexEntry => {
    const counterpart = membership.kind === "direct"
      ? membership.counterpart ?? storedCounterpartOf(direct, membership.room)
      : undefined;
    const held = counterpart === undefined ? undefined : direct[counterpart];
    const counterpartProfile = membership.kind !== "direct"
      ? undefined
      : membership.counterpartProfile ??
        (held !== undefined && sameRoom(held.room, membership.room)
          ? held.counterpartProfile
          : undefined);
    const standalone = catalog[spaceOfLink(membership.room) ?? ""];
    const title = membership.title ?? (
      membership.container === undefined &&
        standalone?.kind === CHAT_ROOM_OFFER_KIND
        ? standalone.title
        : undefined
    );
    return {
      room: membership.room,
      kind: membership.kind,
      ...(counterpart === undefined ? {} : { counterpart }),
      ...(counterpartProfile === undefined ? {} : { counterpartProfile }),
      ...(title === undefined ? {} : { title }),
      ...(membership.activity === undefined
        ? {}
        : { activity: membership.activity }),
      since: membership.since,
      revision: membership.revision,
    };
  }));
};

/**
 * What reading one room's roster needs: the room, as the entry it is listed
 * by holds it. The argument is stored, so the room stays a handle there,
 * which declares nothing of the room, and the read re-types it where it reads.
 */
interface RoomRosterInput {
  /** The room, as its entry holds it. */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  room: Cell<unknown>;
}

/** One room's roster, once it is read. */
interface RoomRosterOutput {
  /** The profiles the room's roster lists; absent until the room is read. */
  roster?: ManagerProfileCell[];
}

/**
 * The roster of `room`, each room's read on its own, so that a room this
 * replica can't serve holds back its own roster alone, and the people the
 * other rooms list are drawn all the same.
 */
const RoomRoster = pattern<RoomRosterInput, RoomRosterOutput>(({ room }) => {
  // Re-typed here rather than in a list stored for it: a stored list of
  // links typed as the room is walked into every room by whoever syncs it.
  const linked = linkedRoom(room);
  return {
    roster: computed((): ManagerProfileCell[] | undefined => {
      const roster = linked.key("participants").get();
      return roster === undefined ? undefined : [...roster];
    }),
  };
});

/**
 * The people the rosters in `rosters` list, other than `self`: by the
 * principal each profile's own label attests, the profiles attesting it, each
 * once, in the order the rosters, and then each roster, list them. A profile
 * attesting no principal, or a DID no principal can have, names no one to
 * offer a room to, and a roster not yet read names no one yet.
 */
const peopleIn = (
  rosters: readonly (RoomRosterOutput | undefined)[],
  self: string | undefined,
): Record<string, ManagerProfileCell[]> =>
  rosters.reduce<Record<string, ManagerProfileCell[]>>(
    (found, entry) =>
      (entry?.roster ?? []).reduce((known, profile) => {
        const principal = profileOwnerOf(profile);
        if (!isPrincipalDID(principal) || principal === self) return known;
        const profiles = known[principal] ?? [];
        return profiles.some((each) => equals(each, profile))
          ? known
          : { ...known, [principal]: [...profiles, profile] };
      }, found),
    {},
  );

/**
 * What telling whether one notice has anything left to tell needs: the
 * notice's id and recipient, and its room, as the notice holds it. The
 * argument is stored, so the room stays a handle there, as `RoomRoster`'s
 * does, and the read re-types it where it reads.
 */
interface NoticeToldInput {
  /** The notice's id. */
  id: string;

  /** The room the recipient was admitted to, as the notice holds it. */
  // `Cell<…>` is written out rather than reached through an alias: a schema
  // marks a reference position only where the wrapper is written in the type.
  room: Cell<unknown>;

  /** The DID of the person admitted. */
  recipient: string;
}

/** Whether one notice has anything left to tell, once its room is read. */
interface NoticeToldOutput {
  /** The notice's id. */
  id: string;

  /**
   * Whether the notice has nothing left to tell: its room's roster lists a
   * profile attesting its recipient, since they are in the room, or the
   * memory server says its room's space is deleted. Absent until the room is
   * read.
   */
  told?: boolean;
}

/**
 * Whether the notice `id` has anything left to tell, each notice's room read
 * on its own, so that a room this replica can't serve, such as one that
 * refuses the reader, holds back its own notice's answer alone, and the other
 * notices are listed all the same.
 */
const NoticeTold = pattern<NoticeToldInput, NoticeToldOutput>(
  ({ id, room, recipient }) => {
    const linked = linkedRoom(room);
    return {
      id,
      told: computed((): boolean =>
        spaceDeleted(linked) === true ||
        (linked.key("participants").get() ?? []).some((member) =>
          profileOwnerOf(member) === recipient
        )
      ),
    };
  },
);

/** What a manager's core needs: what it stores, and whose it is. */
export interface FabriChatManagerCoreInput
  extends Required<FabriChatManagerInput> {
  /**
   * The user's profile, which holds no value until it resolves. The rooms and
   * people lists, which are the user's, are derived from it.
   */
  myProfile: ManagerProfileCell | undefined;

  /**
   * The profile this session finds, which holds no value until it resolves,
   * and none where it is absent. What the manager says about whether its
   * reader can start a chat, and the address it shows them, are derived from
   * it, and the manager's acts are taken as it.
   */
  sessionProfile?: ManagerProfileCell;
}

/**
 * What a manager's core offers: `ChatManagerOutput`, and the streams its own
 * group form sends to, which work on the session's group draft.
 */
export interface FabriChatManagerCoreOutput extends FabriChatManagerOutput {
  /** Picks a member for the draft's group, or stops picking them. */
  pickMember: Stream<PickMemberEvent>;

  /**
   * Creates the draft's group, from a reviewed `ChatStart`, and empties the
   * draft. An event's own title and members outrank the draft's.
   */
  createDraftedGroup: Stream<ManagerStreamEvent>;
}

/**
 * A person's rooms, those they belong to, and the way to start new ones,
 * given the person's profile.
 */
export const FabriChatManagerCore = pattern<
  FabriChatManagerCoreInput,
  FabriChatManagerCoreOutput
>(
  (
    {
      myProfile,
      sessionProfile,
      sharedSpaceCatalog,
      direct,
      requests,
      outgoingNotices,
    },
  ) => {
    const roomMembership = new Writable<RoomMembership[]>([]);
    const draft = new Writable.perSession<GroupDraft>(EMPTY_DRAFT);
    const startRefusal = new Writable.perSession<string>("");
    // Its binding's name is its cause, the identity of the document that
    // stores it, so renaming it moves its data.
    const startOutcomes = new Writable.perSession<ChatStartOutcome[]>([]);
    // The catalog's facts the rooms are listed against, which depend only on
    // the catalog, validated once for every list that reads them.
    const catalogEntries = computed((): Record<string, RoomCatalogEntry> => {
      const catalog = sharedSpaceCatalog.get();
      if (!isSharedSpaceCatalog(catalog)) return {};
      return Object.fromEntries(
        Object.entries(catalog.entries).map(([key, entry]) => [key, {
          space: entry.space,
          kind: entry.kind,
          state: entry.state,
          revision: entry.revision,
          ...(entry.since === undefined ? {} : { since: entry.since }),
          ...(entry.title === undefined ? {} : { title: entry.title }),
        }]),
      );
    });
    // Each saved room, newest first: the memberships the catalog leaves
    // saved, other than those whose space the catalog says is deleted, or
    // whose container it archives. It reads the manager's records and the
    // catalog alone, so listing the rooms reads nothing in any room's space,
    // nor in any container's. It is per user, as the people drawn from it
    // are, and its binding's name is its cause, the identity of the document
    // that stores it, so renaming it moves its data.
    const roomsForUser = computed((): PerUser<ChatIndexEntry[]> =>
      listedEntries(
        effectiveMemberships(roomMembership.get() ?? [], catalogEntries)
          .filter((membership) =>
            membership.state === "saved" &&
            !roomDeleted(catalogEntries, membership.room) &&
            !containerArchived(catalogEntries, membership)
          ),
        catalogEntries,
        direct.get() ?? {},
      )
    );
    // The rooms `rooms` leaves out because the catalog says their space is
    // deleted, newest first, among those this user holds a membership for,
    // saved or archived. The manager records one for every room it creates,
    // accepts or joins, so a deleted room's link outlives the room; what it
    // holds of a room nothing can read is that record, its kind,
    // counterpart, title and admission time. A room from before memberships
    // were recorded at creation and acceptance has none, and is the catalog's
    // deleted list's to show. Per user, as `roomsForUser` is, and named for
    // the same reason.
    const deletedRoomsForUser = computed((): PerUser<ChatIndexEntry[]> =>
      listedEntries(
        effectiveMemberships(roomMembership.get() ?? [], catalogEntries)
          .filter((membership) =>
            (membership.state === "saved" ||
              membership.state === "archived") &&
            roomDeleted(catalogEntries, membership.room)
          ),
        catalogEntries,
        direct.get() ?? {},
      )
    );
    // The listed rooms' links, in the order `roomsForUser` lists the rooms.
    // A map runs an element held as a link by that link, and an element held
    // inline by its place in the list, so each room's reader stays with its
    // room however the list moves: a room listed, forgotten, listed again,
    // or adopted from the catalog runs its own reader, or stops it, and
    // leaves every other room's as it was. Telling the links apart reads
    // nothing behind them, so no room is read until its reader runs.
    const roomLinksForUser = computed((): PerUser<Cell<unknown>[]> =>
      roomsForUser.map((entry) => entry.room)
    );
    // Whether this session has asked for the people its rooms hold, by
    // opening a picker of them: the group control's, or a room's add-member
    // panel's (`askForPeople`). Each binding's name is its cause.
    const peopleAskedForSession = new Writable.perSession<boolean>(false);
    // The listed rooms the people are drawn from: none until this session
    // asks for the people, so that a session showing the manager, or a room
    // showing its picker, reads no room's roster, and holds no room's space
    // open, until a picker is opened. The rooms list is what is gated, since
    // a derivation reads what it is derived from before it runs: a gate on
    // people drawn from every room would read every roster whether or not
    // the session had asked.
    const roomsAskedForSession = computed((): PerSession<Cell<unknown>[]> =>
      peopleAskedForSession.get() === true ? [...roomLinksForUser] : []
    );
    const rostersForSession = roomsAskedForSession.map((room) =>
      RoomRoster.asScope("user")({ room })
    );
    const peopleForSession = computed(
      (): PerSession<Record<string, ManagerProfileCell[]>> =>
        peopleIn(rostersForSession, profileOwnerOf(myProfile)),
    );
    const joining = joinRooms({});
    const pruning = pruneOutcomes({ requests, catalog: sharedSpaceCatalog });
    const delivering = deliverOffers({});
    const records = {
      myProfile: sessionProfile,
      catalog: sharedSpaceCatalog,
      roomMembership,
      direct,
      requests,
      outgoingNotices,
      offerRooms: offerRooms({
        outgoingNotices,
        joinRooms: joining,
        deliverOffers: delivering,
      }),
      joinRooms: joining,
      listRooms: listRooms({ catalog: sharedSpaceCatalog, roomMembership }),
      draft,
      startRefusal,
      listStartOutcome: listStartOutcome({ startOutcomes }),
      pruneOutcomes: pruning,
    };
    // Per user, as `roomsForUser` is: a room's label is the title its entry
    // holds, which a direct room has only once a member sets one. Until then
    // a direct room is labeled with its counterpart's principal, shortened by
    // `shortDid()`: the label reads nothing beyond the manager's records, so
    // listing the rooms opens no other space, and the name of the profile the
    // entry's `counterpartProfile` links is in that profile's space. Its
    // binding's name is its cause, as `roomsForUser`'s is.
    // TODO(direct-room-label): Label a direct room with its counterpart's
    // profile name, once one can be shown without reading another space while
    // the rooms are listed.
    const shownForUser = computed((): PerUser<ShownEntry[]> =>
      roomsForUser.map((entry) => ({
        room: entry.room,
        ...(entry.revision === undefined ? {} : { revision: entry.revision }),
        label: entry.title ??
          (entry.kind === "direct"
            ? `With ${
              entry.counterpart === undefined
                ? "someone"
                : shortDid(entry.counterpart)
            }`
            : "Group chat"),
      }))
    );
    // A refusal differs by session, so it is always rendered and hidden by a
    // prop: a tree built differently per session is stored once for every
    // session, and runtimes that built it differently overwrite each other
    // without end. It is `hidden` until its display has a value, as
    // `FabriChatMessageRow` says.
    const refusalDisplay = computed((): ChatDisplay =>
      startRefusal.get() === "" ? "none" : "block"
    );
    // Each person once, by the first profile attesting them, what tells them
    // apart from another person under the same name, and whether the
    // session's draft has picked them, by any profile of theirs, per session,
    // as the draft is.
    const shownPeople = computed((): PerSession<ShownPerson[]> => {
      const picked = draft.get()?.picked ?? [];
      const listed = Object.entries(peopleForSession).flatMap(
        ([principal, profiles]) => {
          const profile = profiles[0];
          return profile === undefined ? [] : [{ principal, profile }];
        },
      );
      const marks = sameNameMarks(listed.map(({ principal, profile }) => ({
        principal,
        name: profile.key("name").get(),
      })));
      return listed.map(({ principal, profile }): ShownPerson => ({
        profile,
        label: picked.some((known) => samePerson(known, profile))
          ? "Added"
          : "Add",
        mark: marks[principal] ?? "",
      }));
    });
    const peopleDisplay = computed((): ChatDisplay =>
      shownPeople.length === 0 ? "none" : "block"
    );
    const asking = askForPeople({ asked: peopleAskedForSession });
    // The control asking for the people shows until the session has asked,
    // hidden by a prop rather than a branch, as `refusalDisplay` is.
    const askDisplayForSession = computed((): PerSession<ChatDisplay> =>
      peopleAskedForSession.get() === true ? "none" : "block"
    );
    // A notice whose room's roster lists a profile attesting its recipient
    // has nothing left to tell them: they are in the room. A notice of a
    // deleted room has nothing to tell them either: no one can open the room,
    // and its roster can't be read. Each notice's room is read in a
    // `NoticeTold` of its own, so that a room the reader can't read holds
    // back that notice's answer alone, and `noticesForUser`, which also reads
    // the catalog, reads no room, so that a change to the catalog reads no
    // notice's room; a room act drops a notice of a room the catalog says is
    // deleted (`dropDeletedNotices()`), so its `NoticeTold` asks after the
    // deleted room's space only until then. Per user, as `roomsForUser` is:
    // the roster is read under the reader's access, and a profile attests no
    // one to a reader its space refuses. Each binding's name is its cause, as
    // `roomsForUser`'s is.
    const noticesHeldForUser = computed((): PerUser<ChatManagerNotice[]> => [
      ...((outgoingNotices.get() ?? []) as ChatManagerNotice[]),
    ]);
    const toldForUser = noticesHeldForUser.map((notice) =>
      NoticeTold.asScope("user")({
        id: notice.id,
        room: notice.room,
        recipient: notice.recipient,
      })
    );
    const noticesForUser = computed((): PerUser<ChatManagerNotice[]> => {
      const told = new Set(
        toldForUser.flatMap((each) => each?.told === true ? [each.id] : []),
      );
      return ((outgoingNotices.get() ?? []) as ChatManagerNotice[]).filter((
        notice,
      ) => !roomDeleted(catalogEntries, notice.room) && !told.has(notice.id));
    });
    // Whether this reader can start a chat, and their address, are each
    // session's own, as the profile they are derived from is. A session
    // whose profile hasn't resolved, or which finds none, would otherwise
    // tell another session of the same user, whose profile has, that it
    // can't start one. Each binding's name is its cause, the identity of the
    // document that stores it, so renaming one moves its data. The first two
    // default to what a reader with no profile reads until this session has
    // derived them.
    const cannotStartForSession = computed(
      (): PerSession<boolean | Default<true>> =>
        sessionProfile?.get() === undefined,
    );
    // The principal this session's profile attests, which someone starting a
    // chat with them needs; empty when the profile attests none.
    const myAddressForSession = computed(
      (): PerSession<string | Default<"">> =>
        profileOwnerOf(sessionProfile) ?? "",
    );
    const addressDisplayForSession = computed(
      (): PerSession<ChatDisplay> =>
        myAddressForSession === "" ? "none" : "block",
    );
    const createDraftedGroup = commitStart({
      act: "createGroup",
      ...records,
      fromDraft: true,
    });
    const streams = {
      openDirect: commitStart({ act: "openDirect", ...records }),
      createGroup: commitStart({ act: "createGroup", ...records }),
      offerRoom: commitManager({
        act: "offerRoom",
        ...records,
        offerMember: offerMember({
          requests,
          pruneOutcomes: pruning,
          outgoingNotices,
          offerRooms: records.offerRooms,
        }),
      }),
      accept: commitManager({ act: "accept", ...records }),
      joinRoom: commitManager({ act: "joinRoom", ...records }),
      forget: commitManager({ act: "forget", ...records }),
      delivered: commitManager({ act: "delivered", ...records }),
    };
    const view = {
      rooms: roomsForUser,
      deletedRooms: deletedRoomsForUser,
      sharedSpaceCatalog,
      roomMembership,
      direct,
      requests,
      startOutcomes,
      outgoingNotices: noticesForUser,
      people: peopleForSession,
      askedPeople: peopleForSession,
      askForPeople: asking,
      ...streams,
    };

    return {
      [NAME]: "Chats",
      [UI]: (
        <cf-vstack gap="3" style={{ padding: "1rem" }}>
          <cf-heading level={3}>Chats</cf-heading>
          <cf-vstack id="fabrichat-rooms" gap="1">
            {shownForUser.map((entry) => (
              <cf-hstack gap="2" align="center">
                <cf-cell-link $cell={entry.room} label={entry.label} />
                <cf-button
                  size="sm"
                  variant="ghost"
                  onClick={commitManager({
                    act: "forget",
                    ...records,
                    room: entry.room,
                    revision: entry.revision,
                  })}
                >
                  Forget
                </cf-button>
              </cf-hstack>
            ))}
          </cf-vstack>
          <div
            id="fabrichat-my-address"
            hidden
            style={{ display: addressDisplayForSession }}
          >
            <cf-hstack gap="2" align="center">
              <cf-text variant="caption">
                Your chat address: {myAddressForSession}
              </cf-text>
              <cf-copy-button text={myAddressForSession} size="sm" iconOnly />
            </cf-hstack>
          </div>
          <div
            data-ui-pattern={CHAT_START_SURFACE}
            data-ui-event-integrity={CHAT_START_SURFACE}
          >
            <cf-vstack gap="2">
              <cf-submit-input
                data-ui-action={CHAT_START_ACTION}
                inputId="fabrichat-start-direct"
                placeholder="Their chat address (did:key:…)"
                buttonText="Chat"
                disabled={cannotStartForSession}
                onClick={streams.openDirect}
              />
              <cf-input
                id="fabrichat-group-title"
                $value={draft.key("title")}
                placeholder="New group's title"
              />
              <cf-textarea
                $value={draft.key("members")}
                placeholder="Members' chat addresses, one per line"
              />
              <div
                id="fabrichat-group-ask-people"
                hidden
                style={{ display: askDisplayForSession }}
              >
                <cf-button size="sm" variant="ghost" onClick={asking}>
                  Add people from your chats
                </cf-button>
              </div>
              <div
                id="fabrichat-group-people"
                hidden
                style={{ display: peopleDisplay }}
              >
                <cf-vstack gap="1">
                  <cf-text variant="caption">
                    Or add people from your chats:
                  </cf-text>
                  {shownPeople.map((person) => (
                    <cf-hstack gap="2" align="center">
                      <cf-profile-badge
                        variant="chip"
                        $profile={person.profile}
                      />
                      <cf-text variant="caption">{person.mark}</cf-text>
                      <cf-button
                        size="sm"
                        variant="ghost"
                        onClick={pickMember({ draft, profile: person.profile })}
                      >
                        {person.label}
                      </cf-button>
                    </cf-hstack>
                  ))}
                </cf-vstack>
              </div>
              <cf-checkbox $checked={draft.key("joinableByLink")}>
                Anyone with its link can join
              </cf-checkbox>
              <cf-button
                data-ui-action={CHAT_START_ACTION}
                disabled={cannotStartForSession}
                onClick={createDraftedGroup}
              >
                Create group
              </cf-button>
              <div
                id="fabrichat-start-refusal"
                hidden
                style={{ display: refusalDisplay }}
              >
                <cf-alert status="error">{startRefusal}</cf-alert>
              </div>
            </cf-vstack>
          </div>
          {noticesForUser.map((notice) => (
            <cf-hstack gap="2" align="center">
              <cf-text variant="caption">
                {notice.recipient}{" "}
                may not know of this chat yet. Open it, and send them its
                address:
              </cf-text>
              <cf-cell-link $cell={notice.room} />
              <cf-button
                size="sm"
                variant="ghost"
                onClick={commitManager({
                  act: "delivered",
                  ...records,
                  id: notice.id,
                })}
              >
                Done
              </cf-button>
            </cf-hstack>
          ))}
        </cf-vstack>
      ),
      [VIEWS]: { chats: view },
      ...view,
      pickMember: pickMember({ draft }),
      createDraftedGroup,
    };
  },
);

/**
 * A person's chat manager, whose person is the one looking at it: what
 * `#chatManager` resolves to.
 */
const FabriChatManager = pattern<
  FabriChatManagerInput,
  FabriChatManagerOutput
>((input) => {
  // The rooms and people lists are the user's, and are derived from the
  // user's profile. What the manager says about whether its reader can act
  // is derived from the profile each session finds for itself: a session
  // whose wish finds none, or fails, writes that into its own instance, never
  // over the one a session that found the profile reads.
  const profileWish = wish<ChatManagerProfile>({ query: "#profile" });
  const sessionProfileWish = wish<PerSession<ChatManagerProfile>>({
    query: "#profile",
  });
  const core = FabriChatManagerCore(
    {
      myProfile: profileWish.result,
      sessionProfile: sessionProfileWish.result,
      sharedSpaceCatalog: input.sharedSpaceCatalog,
      direct: input.direct,
      requests: input.requests,
      outgoingNotices: input.outgoingNotices,
    },
  );
  return {
    [NAME]: core[NAME],
    [UI]: core[UI],
    [VIEWS]: core[VIEWS],
    rooms: core.rooms,
    deletedRooms: core.deletedRooms,
    sharedSpaceCatalog: core.sharedSpaceCatalog,
    roomMembership: core.roomMembership,
    direct: core.direct,
    requests: core.requests,
    startOutcomes: core.startOutcomes,
    outgoingNotices: core.outgoingNotices,
    people: core.people,
    askedPeople: core.askedPeople,
    askForPeople: core.askForPeople,
    openDirect: core.openDirect,
    createGroup: core.createGroup,
    offerRoom: core.offerRoom,
    accept: core.accept,
    joinRoom: core.joinRoom,
    forget: core.forget,
    delivered: core.delivered,
  };
});

export default FabriChatManager;
