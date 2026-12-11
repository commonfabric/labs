/**
 * `FabriChatRoom`: one conversation, an implementation of `ChatRoomOutput`
 * (`docs/specs/fabrichat/FabriChatRoom.md`). What the room stores, and the
 * handlers that write it, are in `room-records.tsx`; one message's rendering
 * is in `message-row.tsx`.
 *
 * Who may read and write is the business of the room's space: its access list
 * decides. A room a manager creates is its space's root, and keeps the space's
 * participants itself: the profiles of those who joined, each added through
 * `addParticipant`, the roster's one writer (`../loom/participants.tsx`). A
 * room in some other social space, which isn't its space's root, keeps none:
 * its participants are that space's, as its container, the root, offers them
 * (`FabriChatRoom` finds the container with `wish("#default")`), and someone
 * joining the room joins the space, through the root's own `addParticipant`.
 * Its members are its space's: each principal the space's access list names,
 * with the participants whose profiles are theirs (`memberSet()`, in
 * `../social-space/member-set.ts`), read the way every social space reads
 * them. The room shows its members, not its participants.
 *
 * `FabriChatRoomCore` takes the viewer's profile as an input, so a test can
 * supply a stand-in. The default export, `FabriChatRoom`, resolves the real
 * one with `#profile`.
 */
import {
  action,
  type Cell,
  computed,
  type Default,
  equals,
  eventKey,
  type FabricEpochNsec,
  grantSpaceAccess,
  handler,
  NAME,
  pattern,
  type PerSession,
  type PerUser,
  principalOf,
  profileOwnerOf,
  SELF,
  spaceAccess,
  type SpaceAccessLevel,
  spaceMembers,
  spaceOf,
  Stream,
  UI,
  VIEWS,
  type VNode,
  wish,
  Writable,
} from "commonfabric";
import type {
  FileRequestOutcome,
  FileStoreOutput,
} from "../fabrifile/schemas.tsx";
import {
  ensureFileStore,
  type FileStoreRecord,
  type FileStoreRecordCell,
} from "../fabrifile/store.tsx";
import { FileStoreView } from "../fabrifile/view.tsx";
import {
  addParticipant,
  type ParticipantProfile,
  type ParticipantRosterCell,
  rosterProfiles,
} from "../loom/participants.tsx";
import { joinAsViewer } from "../social-space/join-as-viewer.ts";
import { memberSet, type SpaceMember } from "../social-space/member-set.ts";
import { participantsLink } from "../social-space/participants.ts";
import { shortDid } from "../social-space/short-did.ts";
import {
  sameNameMarks,
  type ShownIn,
  threadExcerpt,
  type ViewPlace,
  viewPlaces,
} from "./logic.ts";
import {
  canActIn,
  commitAttach,
  commitComposerSend,
  commitDelete,
  commitDeleteReaction,
  commitEdit,
  commitObliterate,
  commitSend,
  commitSendReaction,
  commitSetThreadTitle,
  commitSetTitle,
  commitThreadSend,
  commitWindow,
  type ComposerAttachment,
  type ComposerCell,
  type ComposerDraft,
  type ComposerState,
  dismissRemoval,
  dropAttachment,
  FABRICHAT_POLICY,
  isOwnerOf,
  type JoinedEvent,
  type JoiningManager,
  type MessageCell,
  messageEntries,
  type MessageEntry,
  type MessageRights,
  type MessagesCell,
  type MessagesValue,
  NO_MESSAGE_RIGHTS,
  type OpenEditor,
  ownersMayObliterateIn,
  prepareAttach,
  removalRequestId,
  type RepliedMessage,
  rightsOf,
  type RoomStreamEvent,
  type RoomWindowEvent,
  type SetThreadTitleEvent,
  type SetTitleEvent,
  type StoredAbout,
  tellManagerJoined,
  type ThreadInfoCell,
  TITLE_KEY,
  type TitlesCell,
  viewKeyOf,
  type WindowsCell,
  type WindowsValue,
} from "./room-records.tsx";
import {
  bodyText,
  FabriChatMessageRow,
  type RowViewer,
} from "./message-row.tsx";
import {
  type AboutRecord,
  type AddMemberDelivery,
  addMemberOfferId,
  type AddMemberOutcome,
  type AddMemberRefusalCode,
  CHAT_ADD_MEMBER_ACTION,
  CHAT_ADD_MEMBER_SURFACE,
  CHAT_REPLY_SHAPE,
  CHAT_RETITLE_ACTION,
  CHAT_RETITLE_SURFACE,
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatContainer,
  type ChatDisplay,
  type ChatProfile,
  type ChatReplyShape,
  type ChatRequestOutcome,
  type ChatRoomAbout,
  type ChatRoomKind,
  type ChatRoomLink,
  type ChatRoomPolicy,
  epochNsec,
  isPrincipalDID,
  type ProfileCell,
  type SetThreadTitleOutcome,
  type SetTitleOutcome,
} from "./schemas.tsx";

/** What joining a room asks: the profile to add to its participants. */
export interface JoinRoomEvent {
  /** The profile, as the live cell in its own space. */
  profile: ProfileCell;
}

/**
 * What a participant's chip sends its viewer's manager's `openDirect`: the
 * click on its chat control, whose target names the person to chat with.
 */
export interface StartDirectEvent {
  /** The chat control, naming the other person by their profile. */
  readonly target?: {
    /** The other person's profile, bound as the control's `name`. */
    // `Cell<…>` is written out rather than reached through an alias: the
    // event's schema marks a reference position only where the wrapper is
    // written in the event type.
    readonly name?: Cell<ChatProfile>;
  };
}

/** What a member's chip needs. */
export interface MemberChipInput {
  /** The member, as the room's `members` lists them. */
  member: SpaceMember;

  /** The viewer's profile, which holds no value while it is unknown. */
  myProfile: ProfileCell | undefined;

  /**
   * The viewer's manager's `openDirect`. The control sends its click there
   * itself, so that the manager receives the viewer's reviewed `ChatStart`.
   */
  startDirect?: Stream<StartDirectEvent>;
}

/** What a member's chip provides. */
export interface MemberChipOutput {
  /** The member's badge, and the control that starts a chat with them. */
  [UI]: VNode;
}

/**
 * One member of the room's space, shown by the first of their profiles, or by
 * their principal, shortened (`shortDid()`), while they have none, with a
 * control that starts a direct chat with them. The control shows for a member
 * other than the viewer, who has a profile, to a viewer whose profile is
 * known to be their own (`profileOwnerOf()`). Whether the viewer has a
 * manager is not read here. The chip's display is a computed cell in the
 * room's space, and the viewer's manager lives in their Home's space: a computed that reads labeled data from another space is held
 * to what the room's space admits, which a manager carrying its person's
 * `PersonalSpace` label does not fit, so a display that read the manager
 * would be refused. So the control shows while the viewer's `#chatManager`
 * wish has yet to find a manager, and to a viewer whose Home has none, and a
 * click then reaches no one. It names the member to the manager by their
 * profile, bound as the control's `name`, which crosses into the click's
 * event as the profile's own cell; the manager reads whom it names as the
 * principal whose own profile it is (`profileOwnerOf()`), and offers the room
 * through the share inbox the profile points at.
 */
export const MemberChip = pattern<MemberChipInput, MemberChipOutput>(
  ({ member, myProfile, startDirect }) => {
    // `cf-profile-badge` resolves the cell bound to its `$profile` once, when
    // it is bound, and follows no link that appears there later; and a member
    // is listed before the owner of a profile of theirs is known. So the
    // badge that shows a profile is mapped from a list that holds the profile
    // only once it is known, and is bound to it from the start; the one that
    // shows the principal is mapped from a list that holds it only while there
    // is no profile.
    // TODO(profile-badge): Bind `member.profiles[0]` directly once the badge
    // resolves its profile again when the link at its bound cell changes.
    const faces = computed((): ParticipantProfile[] =>
      member.profiles.slice(0, 1)
    );
    const faceless = computed((): string[] =>
      member.profiles.length === 0 ? [shortDid(member.principal)] : []
    );
    // Who may start a chat differs by viewer, so the control is hidden by a
    // prop rather than built as a different tree (see `FabriChatMessageRow`),
    // and the prop is derived once for each user. The binding's name is its
    // cause, the identity of the document that stores it, so renaming it
    // moves its data.
    const chatDisplayForUser = computed((): PerUser<ChatDisplay> => {
      const viewer = viewerProfileOf(myProfile);
      const principal = viewer === undefined
        ? undefined
        : profileOwnerOf(viewer);
      return principal !== undefined && principal !== member.principal
        ? "inline-flex"
        : "none";
    });

    return {
      [UI]: (
        <span
          style={{ display: "inline-flex", gap: "0.25rem" }}
          title={member.principal}
        >
          {faces.map((face) => (
            <span style={{ display: "inline-flex", gap: "0.25rem" }}>
              <cf-profile-badge variant="chip" $profile={face} />
              <span
                data-ui-pattern={CHAT_START_SURFACE}
                data-ui-event-integrity={CHAT_START_SURFACE}
                hidden
                style={{ display: chatDisplayForUser }}
              >
                <cf-button
                  data-ui-action={CHAT_START_ACTION}
                  $name={face}
                  size="sm"
                  variant="ghost"
                  onClick={startDirect}
                >
                  Chat
                </cf-button>
              </span>
            </span>
          ))}
          {faceless.map((shown) => (
            <cf-profile-badge variant="chip" fallbackName={shown} />
          ))}
        </span>
      ),
    };
  },
);

/**
 * What adding a member asks of a room: the person to admit, by their chat
 * address, by their profile, or by both.
 */
export interface AddMemberEvent {
  /**
   * Chosen by the sender, and unique among its adds. The outcome is recorded
   * under it, and sending the same event again with it changes nothing. A
   * rendered control's click carries none, and is given one of its own.
   */
  readonly requestId?: string;

  /**
   * The new member's own profile (`profileOwnerOf()` names them), through
   * whose share inbox the viewer's manager offers them the room.
   */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  readonly profile?: Cell<ChatProfile>;

  /** The control, holding the new member's chat address. */
  readonly target?: { readonly value?: string };
}

/**
 * What a room asks of its viewer's manager when the viewer adds someone: the
 * event of the manager's `offerRoom`.
 */
export interface OfferRoomRequest {
  /**
   * Keys the request among the manager's, as `addMemberOfferId()` composes it
   * from the room's space and the add's own `requestId`.
   */
  requestId: string;

  /** The room. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  room: Cell<ChatRoomLink>;

  /** The new member's DID. */
  member: string;

  /** The new member's profile, when the add named one. */
  // `Cell<…>` is written out rather than reached through an alias, as for
  // `room`.
  profile?: Cell<ChatProfile>;
}

/**
 * The part of the viewer's manager a room reaches: what it tells a member it
 * admits through, and what it tells of the viewer writing in it.
 */
export interface RoomManager extends JoiningManager {
  /** Offers the room to a member, and records how it told them. */
  offerRoom: Stream<OfferRoomRequest>;

  /** The outcome of each of the manager's requests, by its `requestId`. */
  requests: Record<string, ChatRequestOutcome>;

  /**
   * The people the viewer's rooms list, other than the viewer: by principal,
   * the profiles attesting it. A manager with `askedPeople` lists them only
   * for a session that has asked for them; one from before lists them
   * without being asked, and reading them reads every listed room's roster.
   */
  people: PerSession<Record<string, ProfileCell[]>>;

  /**
   * `people`, for a session that has asked for them, and no one before; what
   * the room's picker reads.
   */
  askedPeople?: PerSession<Record<string, ProfileCell[]>>;

  /** Asks for `askedPeople`, for the session, as a picker of them opens. */
  askForPeople?: Stream<unknown>;
}

/** Each of the viewer's adds' outcomes, by its `requestId`. */
export type AddRequestsCell = Writable<
  Record<string, AddMemberOutcome> | Default<Record<PropertyKey, never>>
>;

/**
 * `outcomes`, where each add that is done with no `delivery` of its own takes
 * the one the viewer's manager decided for it, which `requests` records under
 * `addMemberOfferId()`: its `delivery`, or, where the manager refused to tell
 * the member, `access-only`, with the manager's reason as
 * `deliveryRefusal`. An add whose verdict hasn't landed, or that the
 * manager has discarded, keeps none.
 *
 * Every outcome is a copy of the viewer's record, never the record itself,
 * which would be stored as a link into the viewer's records. CFC derives a
 * link's label from its source's stored label metadata, and those records,
 * which no write labels, carry none, so a link into them is refused wherever
 * the manager's data labels what reads them.
 */
export const withDeliveries = (
  outcomes: Readonly<Record<string, AddMemberOutcome>>,
  space: string | undefined,
  requests: Readonly<Record<string, ChatRequestOutcome>> | undefined,
): Record<string, AddMemberOutcome> =>
  Object.fromEntries(
    Object.entries(outcomes).map(([id, outcome]) => {
      if (
        outcome?.status !== "done" || outcome.delivery !== undefined ||
        space === undefined
      ) {
        return [id, outcome === undefined ? outcome : { ...outcome }];
      }
      const verdict = requests?.[addMemberOfferId(space, id)];
      if (verdict?.status === "refused") {
        return [id, {
          ...outcome,
          delivery: "access-only",
          deliveryRefusal: verdict.reason,
        }];
      }
      const delivery = verdict?.status === "done"
        ? verdict.delivery
        : undefined;
      return [id, {
        ...outcome,
        ...(delivery === undefined ? {} : { delivery }),
      }];
    }),
  );

/** What the reader's latest add came to, which the control shows. */
interface LatestAdd {
  /** The add's `requestId`. */
  requestId: string;

  /** Whom it admitted, when it did. */
  member?: string;

  /** How they were told of the room, where the add itself decided it. */
  delivery?: AddMemberDelivery;

  /** Why it was refused, when it was. */
  refusal?: string;
}

/**
 * What an add asks of the viewer's manager once it has admitted someone: the
 * event of `offerAddedMember`.
 */
interface AddedMemberEvent {
  /** The add's `requestId`. */
  requestId: string;

  /** The DID of the person the add admitted. */
  member: string;

  /** The person's profile, when the add named one. */
  // `Cell<…>` is written out rather than reached through an alias: the
  // event's schema marks a reference position only where the wrapper is
  // written in the event type.
  profile?: Cell<ChatProfile>;
}

/** What adding a member is bound to. */
interface AddMemberState {
  /** One of the room's records, which names the room's space. */
  room: MessagesCell;

  /** Whether the room is one a manager created in a space of its own. */
  ownSpace: boolean;

  /** The room's kind, which a direct room's space keeps to its two members. */
  kind: ChatRoomKind;

  /** The viewer's adds' outcomes; absent where they aren't remembered. */
  requests?: AddRequestsCell;

  /** What the reader's latest add came to, which the control shows. */
  latest: Writable<LatestAdd | undefined>;

  /**
   * Has the viewer's manager tell the person admitted of the room, as
   * `offerAddedMember` does, in an event of its own. The add's own
   * transaction reads nothing of the manager, which can carry a label the
   * room's space doesn't admit.
   */
  offer: Stream<AddedMemberEvent>;

  /**
   * A rendered picker's person, by their profile, which an event's own
   * outranks.
   */
  picked?: Cell<ChatProfile>;
}

/** The part of the viewer's manager `offerAddedMember` reaches. */
interface OfferingManager {
  /** Offers the room to a member, and records how it told them. */
  offerRoom: Stream<OfferRoomRequest>;
}

/** What `offerAddedMember` is bound to. */
interface OfferAddedMemberState {
  /** One of the room's records, which names the room's space. */
  room: MessagesCell;

  /** The viewer's adds' outcomes; absent where they aren't remembered. */
  requests?: AddRequestsCell;

  /** What the reader's latest add came to, which the control shows. */
  latest: Writable<LatestAdd | undefined>;

  /**
   * The room itself, as the viewer's manager links it; absent for a core used
   * on its own, which can't name itself to a manager.
   */
  self?: Cell<ChatRoomLink>;

  /**
   * The viewer's manager; absent while the viewer has none, or theirs hasn't
   * resolved.
   */
  manager?: OfferingManager;
}

/**
 * Has the viewer's manager offer the room to the person an add admitted, and
 * decide how they were told, which it records and the room's `addRequests`
 * then reads. With no manager to ask, because the viewer has none or theirs
 * hasn't resolved, or a room that can't name itself, it records that the
 * person was told nothing.
 *
 * The manager is read here, as a value, rather than by what the room stores,
 * and an offer writes nothing in the room's space. A declared stream reads as
 * present whether or not the data holds one, so the manager's own value is
 * what says whether there is a manager to ask, and its `offerRoom` is taken as
 * given, as `RoomManager` declares it.
 */
const offerAddedMember = handler<AddedMemberEvent, OfferAddedMemberState>(
  (event, state) => {
    const { requestId, member, profile } = event;
    const { self } = state;
    const space = spaceOf(state.room);
    // The room decides first, so a room that can't name itself reads nothing
    // of the manager.
    if (self !== undefined && space !== undefined) {
      const { manager } = state;
      if (manager !== undefined) {
        manager.offerRoom.send({
          requestId: addMemberOfferId(space, requestId),
          room: self,
          member,
          ...(profile === undefined ? {} : { profile }),
        });
        return;
      }
    }
    state.requests?.key(requestId).set({
      status: "done",
      delivery: "access-only",
    });
    if (state.latest.get()?.requestId === requestId) {
      state.latest.set({ requestId, member, delivery: "access-only" });
    }
  },
);

/**
 * Admits a person to the room's space, with OWNER, so that they too may add
 * others, from a trusted gesture on `ChatAddMemberSurface`, and has the
 * viewer's manager tell them of the room. Only an OWNER of the space may admit
 * someone, only to a group room, and the reader is shown what came of it.
 *
 * The person is named by chat address, or by a profile whose label names them,
 * or by both, which then have to agree. Once they are admitted and the add is
 * recorded, `offer` has the viewer's manager offer them the room through the
 * profile's share inbox, or, given only their address, through the profiles
 * its people list for them, and decide how they were told.
 */
const commitAddMember = handler<AddMemberEvent, AddMemberState>(
  (
    event,
    {
      room,
      ownSpace,
      kind,
      requests,
      latest,
      offer,
      picked,
    },
  ) => {
    const requestId = event?.requestId ?? eventKey();
    if (requests?.key(requestId).get() !== undefined) return;
    const refuse = (reason: string, code?: AddMemberRefusalCode): void => {
      requests?.key(requestId).set({
        status: "refused",
        reason,
        ...(code === undefined ? {} : { code }),
      });
      latest.set({ requestId, refusal: reason });
    };
    // A space's own chat shares its space, whose members are its own
    // business, whatever a rendering shows.
    if (!ownSpace) {
      refuse("Members of this chat are added by its space.");
      return;
    }
    // A direct room is a conversation between two people, whatever reaches
    // its stream.
    if (kind === "direct") {
      refuse("A direct chat keeps its two members.", "direct-room");
      return;
    }
    // A profile names the person whose own profile it is (`profileOwnerOf()`),
    // so one that is no one's names no one.
    const profile = event?.profile ?? picked;
    const attested = profile === undefined
      ? undefined
      : profileOwnerOf(profile);
    if (profile !== undefined && !isPrincipalDID(attested)) {
      refuse("That profile doesn't say whose it is.");
      return;
    }
    const typed = event?.target?.value?.trim() ?? "";
    const member = typed === "" ? attested ?? "" : typed;
    if (!isPrincipalDID(member)) {
      refuse("That isn't a chat address.");
      return;
    }
    if (attested !== undefined && attested !== member) {
      refuse("That profile isn't theirs.");
      return;
    }
    try {
      grantSpaceAccess(room, member, "OWNER");
    } catch (error) {
      // A refusal the call can see throws before anything is staged, so the
      // reader is told, and nothing else changes.
      refuse(
        `They couldn't be added: ${
          error instanceof Error ? error.message : String(error)
        }`,
      );
      return;
    }
    requests?.key(requestId).set({ status: "done" });
    latest.set({ requestId, member });
    offer.send({
      requestId,
      member,
      ...(profile === undefined ? {} : { profile }),
    });
  },
);

/** What the control adding a member to a room needs. */
export interface AddMemberInput {
  /** One of the room's records, which names the room's space. */
  room: MessagesCell;

  /** The viewer's profile, which holds no value while it is unknown. */
  myProfile: ProfileCell | undefined;

  /**
   * Whether the room is one a manager created in a space of its own. A
   * space's own chat shares its space, whose members are its own business.
   */
  ownSpace: boolean;

  /** The room's kind; a direct room's space keeps to its two members. */
  kind: ChatRoomKind;

  /** The viewer's adds' outcomes; absent where they aren't remembered. */
  requests?: AddRequestsCell;

  /**
   * The room itself, as the viewer's manager links it; absent for a core used
   * on its own, which can't name itself to a manager.
   */
  self?: Cell<ChatRoomLink>;

  /**
   * The viewer's manager; absent while the viewer has none, or theirs hasn't
   * resolved.
   */
  manager?: RoomManager;

  /**
   * The room's space's members, whom the picker leaves out; absent while the
   * viewer can't read its access list.
   */
  members?: PerUser<SpaceMember[]>;
}

/** What the control adding a member to a room provides. */
export interface AddMemberOutput {
  /**
   * The control, shown only to an OWNER of a group room in a space of its own
   * whose profile has resolved, as the room's other controls are.
   */
  [UI]: VNode;

  /** Admits the person the event names, from a trusted gesture. */
  add: Stream<AddMemberEvent>;

  /**
   * The outcome of each of the viewer's adds, with how the person was told of
   * the room once that is decided.
   */
  outcomes: Record<string, AddMemberOutcome>;

  /**
   * Whether the viewer can add someone: an OWNER of a group room in a space of
   * its own.
   */
  canAdd: PerSession<boolean>;
}

/** A person the room's picker offers to add. */
interface AddCandidate {
  /** The first profile attesting them, which the add names them by. */
  profile: ProfileCell;

  /**
   * What tells them apart from another person offered under the same name
   * (`sameNameMarks()`); empty where no one else shows their name.
   */
  mark: string;
}

/** What `openPeoplePicker` is bound to. */
interface OpenPeoplePickerState {
  /** Whether the reader has the picker open. */
  picking: Writable<boolean>;

  /**
   * Has the reader's manager list its people for the session, as
   * `askManagerForPeople` does, in an event of its own. This event's
   * transaction reads nothing of the manager, which can carry a label the
   * room's space doesn't admit.
   */
  ask: Stream<unknown>;
}

/**
 * Opens the reader's picker of people, and has their manager list its people
 * for the session.
 */
const openPeoplePicker = handler<unknown, OpenPeoplePickerState>(
  (_, { picking, ask }) => {
    picking.set(true);
    ask.send({});
  },
);

/** The part of the viewer's manager `askManagerForPeople` reaches. */
interface AskedManager {
  /** Asks for the manager's people, for the session. */
  askForPeople?: Stream<unknown>;
}

/**
 * Asks the viewer's manager for its people, for the session. The manager is
 * read here, as a value: a declared stream reads as present whether or not
 * the manager holds one, so only the manager's own value says whether it has
 * an `askForPeople`. A viewer with no manager, or one from before it could be
 * asked, asks no one.
 */
const askManagerForPeople = handler<unknown, { manager?: AskedManager }>(
  (_, { manager }) => {
    manager?.askForPeople?.send({});
  },
);

/** What the picker of people to add to a room needs. */
interface PeoplePickerInput {
  /** One of the room's records, which names the room's space. */
  room: MessagesCell;

  /** Whether the room is one a manager created in a space of its own. */
  ownSpace: boolean;

  /** The room's kind. */
  kind: ChatRoomKind;

  /** The viewer's adds' outcomes; absent where they aren't remembered. */
  requests?: AddRequestsCell;

  /** What the reader's latest add came to, which the control shows. */
  latest: Writable<LatestAdd | undefined>;

  /** Has the viewer's manager tell the person admitted of the room. */
  offer: Stream<AddedMemberEvent>;

  /**
   * The viewer's manager, whose people the picker offers; absent while the
   * viewer has none, or theirs hasn't resolved.
   */
  manager?: RoomManager;

  /**
   * The room's space's members, whom the picker leaves out; absent while the
   * viewer can't read its access list.
   */
  members?: PerUser<SpaceMember[]>;

  /** Closes the picker. */
  close: Stream<unknown>;
}

/**
 * The people the viewer's manager lists who aren't in the room yet, each
 * with a control that adds them. The manager lists its people for each
 * session that asks for them, so everything the picker derives is the
 * session's own, and a room instantiates it only while its reader has it
 * open.
 */
const PeoplePicker = pattern<PeoplePickerInput, { [UI]: VNode }>(
  (
    { room, ownSpace, kind, requests, latest, offer, manager, members, close },
  ) => {
    const bindings = { room, ownSpace, kind, requests, latest, offer };
    // Each person the manager lists who isn't a member of the room's space, by
    // the first profile attesting them, with what tells them apart from
    // another of them under the same name, per session, as the manager's
    // `askedPeople` are, and no one while the space's members aren't known.
    // `askedPeople` lists no one until the session asks for them
    // (`askForPeople`), so the room reads no other room until then. A manager
    // with no `askedPeople`, one from before it had them, is read through its
    // `people` instead, which it lists without being asked. The binding's
    // name is the value's cause, the identity of the document that stores it,
    // so renaming it moves its data.
    const candidatesForSession = computed((): PerSession<AddCandidate[]> => {
      if (members === undefined) return [];
      const people = manager?.askedPeople ?? manager?.people ?? {};
      const listed = Object.entries(people).flatMap(
        ([principal, profiles]) => {
          const profile = profiles[0];
          return members.some((member) => member.principal === principal) ||
              profile === undefined
            ? []
            : [{ principal, profile }];
        },
      );
      const marks = sameNameMarks(listed.map(({ principal, profile }) => ({
        principal,
        name: profile.key("name").get(),
      })));
      return listed.map(({ principal, profile }) => ({
        profile,
        mark: marks[principal] ?? "",
      }));
    });
    const candidatesDisplay = computed((): ChatDisplay =>
      candidatesForSession.length === 0 ? "none" : "block"
    );
    // The control asking for the people shows while the picker offers no one,
    // to a reader whose manager can be asked: one with `askedPeople`, which
    // `askForPeople` comes with. A session the reader's earlier one opened
    // the picker for hasn't asked yet, and asks here. A declared stream reads
    // as present whether or not the manager holds one, so it is the people
    // that say so.
    const askDisplay = computed((): ChatDisplay =>
      manager?.askedPeople !== undefined && candidatesForSession.length === 0
        ? "block"
        : "none"
    );
    // A reader with no manager, or with one that can't be asked and lists
    // no one, has no one to offer and no control to ask with, so the picker
    // says so.
    const noPeopleDisplay = computed((): ChatDisplay =>
      manager?.askedPeople === undefined && candidatesForSession.length === 0
        ? "block"
        : "none"
    );

    return {
      [UI]: (
        <cf-vstack gap="1">
          <div
            id="fabrichat-add-member-ask-again"
            hidden
            style={{ display: askDisplay }}
          >
            <cf-button
              size="sm"
              variant="ghost"
              onClick={manager?.askForPeople}
            >
              List people from your chats
            </cf-button>
          </div>
          <div
            id="fabrichat-add-member-people"
            hidden
            style={{ display: candidatesDisplay }}
          >
            <cf-vstack gap="1">
              <cf-text variant="caption">
                Or add people from your chats:
              </cf-text>
              {candidatesForSession.map((candidate) => (
                <cf-hstack
                  gap="2"
                  align="center"
                  data-ui-pattern={CHAT_ADD_MEMBER_SURFACE}
                  data-ui-event-integrity={CHAT_ADD_MEMBER_SURFACE}
                >
                  <cf-profile-badge
                    variant="chip"
                    $profile={candidate.profile}
                  />
                  <cf-text variant="caption">{candidate.mark}</cf-text>
                  <cf-button
                    data-ui-action={CHAT_ADD_MEMBER_ACTION}
                    size="sm"
                    variant="ghost"
                    onClick={commitAddMember({
                      ...bindings,
                      picked: candidate.profile,
                    })}
                  >
                    Add
                  </cf-button>
                </cf-hstack>
              ))}
            </cf-vstack>
          </div>
          <div
            id="fabrichat-add-member-no-people"
            hidden
            style={{ display: noPeopleDisplay }}
          >
            <cf-text variant="caption">
              There is no one from your chats to add.
            </cf-text>
          </div>
          <div id="fabrichat-add-member-close-people">
            <cf-button size="sm" variant="ghost" onClick={close}>
              Done adding from your chats
            </cf-button>
          </div>
        </cf-vstack>
      ),
    };
  },
);

/**
 * Offers an OWNER of a group room's space a way to admit someone else to it,
 * by their chat address, or by picking them from the people the viewer's
 * manager lists who aren't in the room yet, in a picker the reader opens.
 */
export const AddMember = pattern<AddMemberInput, AddMemberOutput>(
  (
    {
      room,
      myProfile,
      ownSpace,
      kind,
      requests,
      self,
      manager,
      members,
    },
  ) => {
    // What the reader's latest add came to follows them across their
    // sessions, as everything the control shows a reader does: a page load is
    // a new session, and what is derived for each user is derived once for
    // all of a returning reader's loads. Each such binding's name is its
    // cause, the identity of the document that stores it, so renaming one
    // moves its data.
    const latestForUser = new Writable.perUser<LatestAdd | undefined>(
      undefined,
    );
    const offer = offerAddedMember({
      room,
      requests,
      latest: latestForUser,
      self,
      manager,
    });
    const bindings = {
      room,
      ownSpace,
      kind,
      requests,
      latest: latestForUser,
      offer,
    };
    const add = commitAddMember(bindings);
    // What the room says of whether its reader can add someone is each
    // session's own, as the room's `canSend` is. Its binding's name is its
    // cause. It defaults to `false`, which a reader reads until this session
    // has derived it.
    const canAddForSession = computed(
      (): PerSession<boolean | Default<false>> =>
        ownSpace && kind !== "direct" && spaceAccess(room) === "OWNER",
    );
    // Who may add differs by viewer, so the control is hidden by a prop
    // rather than built as a different tree (see `FabriChatMessageRow`).
    const addDisplayForUser = computed((): PerUser<ChatDisplay> =>
      ownSpace && kind !== "direct" && spaceAccess(room) === "OWNER" &&
        myProfile?.get() !== undefined
        ? "flex"
        : "none"
    );
    const outcomes = computed((): Record<string, AddMemberOutcome> =>
      withDeliveries(requests?.get() ?? {}, spaceOf(room), manager?.requests)
    );
    // What the reader's latest add came to: how the person was told of the
    // room, once that is decided, and what to do where they weren't.
    const shownForUser = computed((): PerUser<string> => {
      const add = latestForUser.get();
      if (add === undefined) return "";
      if (add.refusal !== undefined) return add.refusal;
      const recorded = outcomes[add.requestId];
      const done = recorded?.status === "done" ? recorded : undefined;
      const delivery = done?.delivery ?? add.delivery;
      return delivery === undefined
        ? `Added ${add.member}.`
        : delivery === "offered"
        ? `Added ${add.member}, and offered them this chat.`
        : delivery === "noticed"
        ? `Added ${add.member}. Your chats remind you to send them this chat's link.`
        : done?.deliveryRefusal !== undefined
        ? `Added ${add.member}, who couldn't be told of this chat: ${done.deliveryRefusal} Send them its link.`
        : `Added ${add.member}. Send them this chat's link.`;
    });
    const outcomeDisplayForUser = computed((): PerUser<ChatDisplay> =>
      shownForUser === "" ? "none" : "block"
    );
    // Whether the reader has the picker of people open. The picker reads the
    // people the reader's manager lists for the session, so it is a pattern
    // of its own, mapped from a list of the user's own that holds an entry
    // only while the picker is open: a reader who hasn't opened it holds no
    // picker, and nothing reads their manager's people for them.
    const pickingForUser = new Writable.perUser(false);
    const openPicker = openPeoplePicker({
      picking: pickingForUser,
      ask: askManagerForPeople({ manager }),
    });
    const closePicker = action(() => pickingForUser.set(false));
    const pickersForUser = computed((): PerUser<boolean[]> =>
      pickingForUser.get() ? [true] : []
    );
    const pickers = pickersForUser.map(() =>
      PeoplePicker({ ...bindings, manager, members, close: closePicker })
    );
    const pickerViewsForUser = computed((): PerUser<VNode[]> =>
      pickers.map((picker) => picker[UI])
    );
    // The control that opens the picker shows while it is closed.
    const askDisplayForUser = computed((): PerUser<ChatDisplay> =>
      pickingForUser.get() ? "none" : "block"
    );

    return {
      [UI]: (
        <cf-vstack
          id="fabrichat-add-member"
          gap="1"
          hidden
          style={{ display: addDisplayForUser }}
        >
          <div
            data-ui-pattern={CHAT_ADD_MEMBER_SURFACE}
            data-ui-event-integrity={CHAT_ADD_MEMBER_SURFACE}
          >
            <cf-submit-input
              data-ui-action={CHAT_ADD_MEMBER_ACTION}
              inputId="fabrichat-add-member-address"
              placeholder="Their chat address (did:key:…)"
              buttonText="Add"
              onClick={add}
            />
          </div>
          <div
            id="fabrichat-add-member-ask-people"
            hidden
            style={{ display: askDisplayForUser }}
          >
            <cf-button size="sm" variant="ghost" onClick={openPicker}>
              Add people from your chats
            </cf-button>
          </div>
          <div id="fabrichat-add-member-picker">{pickerViewsForUser}</div>
          <div
            id="fabrichat-add-member-outcome"
            hidden
            style={{ display: outcomeDisplayForUser }}
          >
            <cf-text variant="caption">{shownForUser}</cf-text>
          </div>
        </cf-vstack>
      ),
      add,
      outcomes,
      canAdd: canAddForSession,
    };
  },
);

/**
 * What the room derives from its messages, in one walk of the list. Each
 * derivation over the whole list — the entries, their places, the main
 * conversation, and the message facts the view offers — re-runs when the
 * list changes, so they are one computation rather than several that each
 * read the entries again: the list's records are read once, into `entries`,
 * and everything else is derived from those plain values in the same run. A
 * view that needs one of these reads that one, and a row reads its own
 * message's place by key.
 */
export interface MessageFacts {
  /**
   * Every stored message the room can read (see `messageEntries()`), in the
   * order recorded.
   */
  entries: MessageEntry[];

  /**
   * Every message's place in the views, by the message's key. Each row reads
   * its own message's, so no row scans the list, and a change to one message
   * re-runs only the rows whose places changed.
   */
  places: Record<string, ViewPlace>;

  /**
   * The main conversation's messages, in the order recorded: those that reply
   * to nothing, or whose reply is shown there. The main list maps these, so a
   * message outside the main conversation has no row there.
   */
  main: MessageCell[];

  /** What the view offers of the room's messages, besides its windows. */
  list: ChatMessageListFacts;
}

/**
 * The title of the thread `root` roots, as `titles` holds one by the root's
 * key, or else the start of the root's text, `record`'s, as
 * `threadExcerpt()` cuts it. A root with no text, only attachments, reads as
 * `Attachments`; a deleted or obliterated root reads as the marker it shows.
 */
export const threadTitleOf = (
  key: string,
  record: RepliedMessage | undefined,
  titles: Readonly<Record<string, string>>,
): string => {
  const set = titles[key];
  if (set !== undefined) return set;
  const text = bodyText(record);
  return text.trim() === "" ? "Attachments" : threadExcerpt(text);
};

/** How a composer's bar shows the message its next send replies to. */
interface ReplyBar {
  /** Whether the bar shows: only while the composer quotes a message. */
  display: ChatDisplay;

  /**
   * The quoted message's text, or `Attachments` for one with no text, only
   * attachments; empty while the composer quotes none.
   */
  text: string;
}

/** The bar of a composer whose next send replies to `record`, if any. */
const replyBarOf = (record: RepliedMessage | undefined): ReplyBar => {
  const text = bodyText(record);
  return {
    display: record === undefined ? "none" : "flex",
    text: record !== undefined && text.trim() === "" ? "Attachments" : text,
  };
};

/**
 * The title each thread's record holds, by its root's key, from `threadInfo`;
 * none where the room is given no list of them.
 */
export const threadTitles = (
  threadInfo: ThreadInfoCell | undefined,
): Record<string, string> =>
  Object.fromEntries(
    (threadInfo?.get() ?? []).flatMap((record) => {
      const key = record?.root === undefined
        ? undefined
        : viewKeyOf(record.root);
      return key === undefined || typeof record.title !== "string"
        ? []
        : [[key, record.title]];
    }),
  );

/**
 * `MessageFacts` for `messages`, with each thread titled as `titles` says.
 * The views keep the order the room recorded the messages in: a time is the
 * handler clock's reading, and nothing sorts by it. A thread's root is always
 * in the main conversation, so the main conversation's entries, in order,
 * name every root.
 */
export const messageFacts = (
  messages: Cell<MessagesValue>,
  titles: Readonly<Record<string, string>> = {},
): MessageFacts => {
  const { entries, records, legacyReplies } = messageEntries(messages);
  const places = viewPlaces(entries);
  const mainEntries = entries.filter((entry) => entry.inMain);
  const main = mainEntries.map((entry) => entry.cell);
  // Each thread's messages besides its root, in the order recorded.
  const members = new Map<string, MessageCell[]>();
  for (const entry of entries) {
    const root = places[entry.key]?.thread;
    if (root === undefined) continue;
    const list = members.get(root);
    if (list === undefined) members.set(root, [entry.cell]);
    else list.push(entry.cell);
  }
  const window = FABRICHAT_POLICY.maxWindowCount;
  const first = entries[0];
  const last = entries[entries.length - 1];
  return {
    entries,
    places,
    main,
    list: {
      count: entries.length,
      ...(first === undefined ? {} : { oldestAt: epochNsec(first.sentAt) }),
      ...(last === undefined ? {} : { newestAt: epochNsec(last.sentAt) }),
      latest: {
        messages: main.slice(-window),
        hasOlder: main.length > window,
      },
      threads: mainEntries.flatMap((entry) => {
        const place = places[entry.key];
        const replies = members.get(entry.key) ?? [];
        return place?.latestReplyAt === undefined ? [] : [{
          root: entry.cell,
          title: threadTitleOf(entry.key, records.get(entry.key), titles),
          replyCount: place.replies,
          latestReplyAt: epochNsec(place.latestReplyAt),
          messages: [entry.cell, ...replies.slice(-window)],
          hasOlder: replies.length > window,
        }];
      }),
      legacyReplies,
    },
  };
};

/**
 * A thread, as the main conversation shows it beside its root: how many
 * replies it holds, and when the newest was sent. A deleted or obliterated
 * reply stays in its thread, so it is counted, and its `sentAt` can be the
 * newest.
 */
export interface ChatThreadSummary {
  /** The thread's root, a message the main conversation shows. */
  root: MessageCell;

  /**
   * The thread's title, as a member last set it, or else the start of its
   * root's text (see `threadTitleOf()`).
   */
  title: string;

  /** How many messages the thread holds besides its root; never 0. */
  replyCount: number;

  /** The newest `sentAt` among those messages. */
  latestReplyAt: FabricEpochNsec;

  /**
   * The thread's root, then up to `maxWindowCount` of its newest other
   * messages, oldest first.
   */
  messages: MessageCell[];

  /** Whether the thread holds older messages than those `messages` holds. */
  hasOlder: boolean;
}

/** What a room derives from its messages: facts, the newest, its threads. */
export interface ChatMessageListFacts {
  /**
   * How many messages the room holds, obliterated tombstones included, and
   * those it can't read left out (see `messageEntries()`).
   */
  count: number;

  /** The oldest message's `sentAt`; absent while there are none. */
  oldestAt?: FabricEpochNsec;

  /** The newest message's `sentAt`; absent while there are none. */
  newestAt?: FabricEpochNsec;

  /** The newest messages of the main conversation, kept current. */
  latest: {
    /** Up to `maxWindowCount` of them, oldest first. */
    messages: MessageCell[];

    /** Whether the main conversation has older messages than these. */
    hasOlder: boolean;
  };

  /**
   * Every thread in the room that holds a reply, oldest root first. A message
   * of the main conversation that roots none has no entry.
   */
  threads: ChatThreadSummary[];

  /**
   * How many of the room's messages were stored before a message named the
   * thread it joins and the message it quotes apart, so the room can't say
   * what they replied to: shown in the conversation, where they were shown
   * there, as messages in no thread, and not shown where they were shown only
   * in a thread. A room shows how many there are; 0 in a room with none.
   */
  legacyReplies: number;
}

/**
 * A room's messages: what it derives from them, and this session's windows
 * onto them.
 */
export interface ChatMessageList extends ChatMessageListFacts {
  /**
   * This session's open windows onto the messages, by the `windowId` its
   * client chose (`ChatMessageWindow.md`); absent until the first opens.
   */
  windows: PerSession<WindowsCell>;

  /** Opens a window, or moves one already open. */
  openWindow: Stream<RoomWindowEvent>;

  /** Closes a window. */
  closeWindow: Stream<RoomWindowEvent>;
}

/** Who is reading a room. */
export interface ChatRoomViewer {
  /**
   * The reader's profile, as a link to the profile itself, which is the form
   * a message's `authorProfile` takes; absent until it resolves.
   */
  profile?: ProfileCell;

  /**
   * The principal whose own profile the reader's profile is
   * (`profileOwnerOf()`); absent when it is no one's, or its label can't be
   * read.
   */
  principal?: string;

  /**
   * The reader's access to the room's space, as its access list grants it;
   * absent while that isn't known.
   */
  role?: SpaceAccessLevel;
}

/**
 * The reader's profile, as a link to the profile itself, which `myProfile`
 * may reach only through another link; `undefined` while it holds no value.
 */
const viewerProfileOf = (
  myProfile: ProfileCell | undefined,
): ProfileCell | undefined =>
  myProfile?.get() === undefined ? undefined : myProfile.resolveAsCell();

/** What a room's reader may do to one of its messages. */
export interface ChatMessageRights extends MessageRights {
  /**
   * The message's own cell, the link every field of the room naming it holds.
   */
  message: MessageCell;
}

/** A room's data face, for hosts that draw it natively. */
export interface ChatRoomView {
  /** What the room says about itself. */
  about: ChatRoomAbout;

  /**
   * The shape of `replyTo` the room reads and stores, which a client sends a
   * reply in. A room offering none takes a reply that names one `message`.
   */
  replyShape: ChatReplyShape;

  /**
   * The room's space's participants, in the order they were added: for a room
   * that is its space's root, those who joined it, and for any other, its
   * space's participants as the space's root offers them. Absent until someone
   * joins, and in a room nobody can join. It is a link to the roster the
   * space's root stores (`participantsLink()`), so a reader reads what is
   * stored, whether or not any runtime has derived anything of the room since.
   * Any participant may add any profile, so an entry is a claim, not proof of
   * access.
   */
  participants?: ProfileCell[];

  /**
   * The members of the room's space (`memberSet()`): one for each principal
   * its access list names, sorted by DID, with the level the list grants
   * them, and those of the profiles `participants` lists that are their own,
   * in that order. The list's `"*"` entry adds no member, and a profile that
   * is no one's, or whose owner the list doesn't name, counts toward no one.
   * So does a profile the reader can't read, so it is derived for each
   * reader. Absent while the reader can't read the list.
   */
  members?: PerUser<SpaceMember[]>;

  /**
   * Adds a profile to the room's space's participants, once: to the room's own
   * roster, for a room that is its space's root, and otherwise through the
   * root's `addParticipant`, for a root that offers one. Any participant may
   * add any profile, so an entry is a claim: it does not say that the
   * profile's principal holds access to the room's space.
   */
  addParticipant: Stream<JoinRoomEvent>;

  /**
   * Lists the sender among the room's space's participants: adds the sender's
   * own profile through `addParticipant`. Nothing is listed while that profile is
   * unresolved, so a host that admits its user to the room sends it when they
   * join, on each open, and again while `members` shows them with no profile
   * of theirs.
   */
  joinAsViewer: Stream<void>;

  /** The room's messages. */
  messages: ChatMessageList;

  /**
   * Whether this reader can send, edit, delete, and react. Absent until this
   * session has derived it.
   */
  canSend: PerSession<boolean>;

  /** Who is reading the room: their profile, its principal, and their access. */
  viewer: PerSession<ChatRoomViewer>;

  /**
   * What this reader may do to each of the room's messages, oldest first: one
   * entry per message, all `false` while `canSend` doesn't hold. Absent until
   * this session has derived it.
   */
  messageRights: PerSession<ChatMessageRights[]>;

  /** Sends a message. */
  sendMessage: Stream<RoomStreamEvent>;

  /** Records a new version of one of the sender's messages. */
  editMessage: Stream<RoomStreamEvent>;

  /** Records one of the sender's messages as deleted. */
  deleteMessage: Stream<RoomStreamEvent>;

  /** Reduces a message to a tombstone. */
  obliterateMessage: Stream<RoomStreamEvent>;

  /** Adds the sender's reaction to a message. */
  sendReaction: Stream<RoomStreamEvent>;

  /** Removes the sender's reaction to a message. */
  deleteReaction: Stream<RoomStreamEvent>;

  /**
   * Admits someone to the room's space, with OWNER, from a trusted gesture on
   * the rendering's `ChatAddMemberSurface`, or from a client's own control
   * through the sanctioned issuing path, and has the viewer's manager tell
   * them of the room. Only an OWNER of a group room in a space of its own may
   * admit someone.
   */
  addMember: Stream<AddMemberEvent>;

  /**
   * Whether this reader can add someone: an OWNER of a group room in a space
   * of its own.
   */
  canAdd: PerSession<boolean>;

  /**
   * The outcome of each of this reader's adds, by its `requestId`, with how
   * the member was told of the room once that is decided.
   */
  addRequests: Record<string, AddMemberOutcome>;

  /**
   * Sets the room's title, which every member shares, from a trusted gesture
   * on the rendering's `ChatRetitleSurface`, or from a client's own control
   * through the sanctioned issuing path. Any member who can write in the room
   * may, in a group room or a direct one.
   */
  setTitle: Stream<SetTitleEvent>;

  /** The outcome of each of this reader's retitles, by its `requestId`. */
  titleRequests: Record<string, SetTitleOutcome>;

  /**
   * Sets the title of the thread its event's `root` roots, which every member
   * shares, from a trusted gesture on the rendering's `ChatRetitleSurface`,
   * or from a client's own control through the sanctioned issuing path. Any
   * member who can write in the room may.
   */
  setThreadTitle: Stream<SetThreadTitleEvent>;

  /**
   * The outcome of each of this reader's thread retitles, by its `requestId`.
   */
  threadTitleRequests: Record<string, SetThreadTitleOutcome>;

  /**
   * The store of the files of the room's space: for a room that is its
   * space's root, the one it names itself; for any other, the one its space's
   * root names. Absent while that names none.
   */
  fileStore?: Cell<FileStoreOutput>;

  /**
   * Names a new store as the space's, unless the space names one already. A
   * room that is its space's root keeps the store itself; any other asks its
   * space's root to, and does nothing in a space whose root keeps none.
   */
  ensureFileStore: Stream<void>;

  /**
   * Where the room keeps its space's file store, for a room that is its
   * space's root, as a root offering its space's store does; absent for any
   * other room, which keeps none.
   */
  fileStoreRecord?: Cell<FileStoreRecord>;
}

/** What a room offers everyone its space admits: `ChatRoomOutput`. */
export interface ChatRoomOutput extends ChatRoomView {
  /** The room's name, for lists of pieces. */
  [NAME]: string;

  /** The room's own rendering, with its reviewed surfaces. */
  [UI]: VNode;

  /** The room's data face, as one group. */
  [VIEWS]: { room: ChatRoomView };
}

/**
 * Names a new store as the room's space's: through `own`, for a room that is
 * its space's root, and otherwise through `root`, which keeps it where the
 * space's root does, when that root keeps a record of its store, as a
 * container offering its space's store does. `rootKeeps` says whether it
 * does: `root` is bound whether or not the root keeps a record, and reads as
 * one either way.
 */
const ensureSpaceFileStore = handler<
  void,
  {
    ownSpace: boolean;
    rootKeeps: boolean;
    own: Stream<void>;
    root: Stream<void>;
  }
>((_, { ownSpace, rootKeeps, own, root }) => {
  if (ownSpace) own.send();
  else if (rootKeeps) root.send();
});

/**
 * Adds the event's profile to the room's space's participants: through `own`,
 * the room's own roster's writer, for a room that is its space's root, and
 * otherwise through `root`, the root's `addParticipant`, which a root that
 * keeps no roster doesn't offer, and then the profile is added to nothing.
 */
const joinSpace = handler<
  JoinRoomEvent,
  {
    ownSpace: boolean;
    own: Stream<JoinRoomEvent>;
    root: Stream<JoinRoomEvent> | undefined;
  }
>(({ profile }, { ownSpace, own, root }) => {
  if (ownSpace) own.send({ profile });
  else root?.send({ profile });
});

/** What a room stores, and who is looking at it. */
export interface FabriChatRoomCoreInput {
  /**
   * The space's root, which may explicitly declare this conversation, and
   * whose participants a room that isn't that root lists and joins.
   */
  container?: Cell<ChatContainer>;

  /**
   * The viewer's profile, as their user finds it, which holds no value while
   * it is unknown. The room's rendering and its handlers read this one, which
   * every session of the user shares.
   */
  myProfile: ProfileCell | undefined;

  /**
   * The viewer's profile as their session finds it for itself, which what
   * the room says about its reader (`canSend`, `viewer`, `messageRights`) is
   * derived from where `hasSessionProfile` holds.
   */
  sessionProfile?: ProfileCell | undefined;

  /**
   * Whether `sessionProfile` is given, which the cell can't say: one that
   * isn't given reads as one that holds no value. Absent, it isn't, and
   * `myProfile` stands in for it.
   */
  hasSessionProfile?: boolean;

  /**
   * What the room says about itself, as its creator wrote it; absent for a
   * space's own chat, which reads as a group room with no title.
   */
  about?: Cell<AboutRecord>;

  /** The room's messages. */
  messages: MessagesCell;

  /**
   * The room's title as a member last set it; absent for a room whose title
   * no member sets.
   */
  titles?: TitlesCell;

  /**
   * What the room keeps about each of its threads; absent for a room that
   * keeps nothing about them, whose threads are titled by their roots' text.
   */
  threadInfo?: ThreadInfoCell;

  /**
   * Those who joined the room, for a room that is its space's root; absent for
   * a room nobody can join. A room that isn't its space's root neither reads
   * nor writes its own.
   */
  roster?: ParticipantRosterCell;

  /**
   * Where the room keeps its space's store, for a room that is its space's
   * root; absent where it keeps none.
   */
  fileStore?: FileStoreRecordCell;

  /** The viewer's adds' outcomes; absent where they aren't remembered. */
  addRequests?: AddRequestsCell;

  /** The viewer's manager's `openDirect`. */
  startDirect?: Stream<StartDirectEvent>;

  /**
   * The room itself, as the viewer's manager links it; absent, the room can't
   * name itself to a manager, and an add tells the person added nothing.
   */
  self?: Cell<ChatRoomLink>;

  /**
   * The viewer's manager, which tells someone they add of the room; absent
   * while the viewer has none, or theirs hasn't resolved.
   */
  manager?: RoomManager;

  /**
   * Whether the room's policy lets an OWNER of its space obliterate its
   * messages, which picks the policy `about.policy` links; absent, as for
   * every room the room's own pattern runs, yes for a group room and no for a
   * direct room.
   */
  ownersMayObliterate?: boolean;
}

/**
 * What the room's core offers: `ChatRoomOutput`, the streams its own
 * composers send to, which take the reply they compose from the reader's
 * composer state, and what its rendering derives of its reader.
 */
export interface FabriChatRoomCoreOutput extends ChatRoomOutput {
  /** The main composer's send, replying to the reply being composed. */
  composerSend: Stream<RoomStreamEvent>;

  /** The thread composer's send, replying in the open thread. */
  threadComposerSend: Stream<RoomStreamEvent>;

  /**
   * What the room knows of its reader that its message rows decide their
   * controls by, derived once for each user.
   */
  rowViewer: PerUser<RowViewer>;

  /**
   * Whether the room's rendering offers its reader the form that creates a
   * profile: shown while the user's profile holds no value.
   */
  profileSetupDisplay: PerUser<ChatDisplay>;
}

/** A file taken out of a composer whose removal the store refused. */
interface UnremovedFile {
  /** The request that added the file. */
  requestId: string;

  /** What the composer says of it: its name, and why it wasn't removed. */
  text: string;
}

/** What one file a composer is attaching renders. */
interface AttachingFileInput {
  /** The file, as the request adding it to the space's store. */
  file: ComposerAttachment;

  /**
   * The space's file store, which records the request's outcome, and which
   * the file's remove control removes the entry from.
   */
  store: Cell<FileStoreOutput> | undefined;

  /** The reader's composer state, which the file's remove control changes. */
  composer: ComposerCell;
}

/**
 * One file the composer is attaching: its name, whether the store has added
 * it yet, under which name, or why it refused it, and a control that takes it
 * out of the next send and removes its entry from the store.
 */
const FabriChatAttachingFile = pattern<AttachingFileInput, { [UI]: VNode }>(
  ({ file, store, composer }) => {
    // The store's outcome for this file's request, read by its id alone.
    const outcome = computed(() =>
      store?.key("requests").key(file.requestId).get() as
        | FileRequestOutcome
        | undefined
    );
    const status = computed(() =>
      outcome === undefined
        ? `${file.name}: attaching…`
        : outcome.status === "refused"
        ? `${file.name}: ${outcome.reason}`
        : outcome.name === file.name
        ? file.name
        : `${file.name}, as ${outcome.name}`
    );
    return {
      [UI]: (
        <cf-hstack gap="1" align="center">
          <cf-text variant="caption">{status}</cf-text>
          <cf-button
            size="sm"
            variant="ghost"
            onClick={dropAttachment({
              composer,
              store,
              requestId: file.requestId,
            })}
          >
            Remove
          </cf-button>
        </cf-hstack>
      ),
    };
  },
);

/** One thread composer's draft, which is its reader's own, and its view. */
interface ThreadComposerOutput {
  [UI]: VNode;
  draft: PerUser<Writable<ComposerDraft>>;
}

/** Owns one thread's draft under its root's mapped occurrence identity. */
const FabriChatThreadComposer = pattern<{
  root: Cell<RepliedMessage>;
  disabled: boolean | Default<true>;
  myProfile: ProfileCell | undefined;
  messages: MessagesCell;
  composer: PerUser<ComposerCell>;
  shownIn: ShownIn;
  threadInfo: ThreadInfoCell;
  joined?: Stream<JoinedEvent>;
}, PerUser<ThreadComposerOutput>>(
  (
    {
      root,
      disabled,
      myProfile,
      messages,
      composer,
      shownIn,
      threadInfo,
      joined,
    },
  ) => {
    const draftForUser = new Writable.perUser<ComposerDraft>({
      value: "",
      revision: "",
    });
    const send = commitThreadSend({
      myProfile,
      messages,
      composer,
      shownIn,
      threadInfo,
      joined,
      draft: draftForUser,
    });
    return {
      draft: draftForUser,
      [UI]: (
        <cf-submit-input
          data-ui-action={CHAT_SEND_ACTION}
          data-thread-key={computed(() => viewKeyOf(root) ?? "")}
          inputId="fabrichat-thread-message"
          $draft={draftForUser}
          placeholder="Reply in thread"
          buttonText="Reply"
          disabled={disabled}
          onClick={send}
        />
      ),
    };
  },
);

/**
 * A conversation with a composer that sends as the viewer: the whole of
 * `ChatRoomOutput`, given the viewer's profile.
 */
export const FabriChatRoomCore = pattern<
  FabriChatRoomCoreInput,
  FabriChatRoomCoreOutput
>((input) => {
  const {
    myProfile,
    sessionProfile,
    hasSessionProfile,
    container,
    about,
    messages,
    titles,
    threadInfo,
    roster,
    fileStore,
    addRequests,
    startDirect,
    self,
    manager,
    ownersMayObliterate: ownersMayObliterateGiven,
  } = input;
  // What a reader has open in the room, and everything the rendering derives
  // of its reader, is stored for each user. A page load is a new session, so
  // a value stored for each session is derived again by every load. Stored
  // for each user, it is derived once for that user, and a later load of
  // theirs derives none of it again. So a reply being composed, an open
  // thread, and a draft follow a person across their sessions. Each such
  // binding's name is its cause, the identity of the document that stores it,
  // so renaming one moves its data.
  const composerForUser = new Writable.perUser<ComposerState>({});
  // The main composer's draft, in a cell no derivation reads, so typing
  // changes nothing the room derives.
  const draftForUser = new Writable.perUser<ComposerDraft>({
    value: "",
    revision: "",
  });
  // The reader's open editor, which only the rows' edit controls read, as an
  // event arrives.
  const openEditorForUser = new Writable.perUser<OpenEditor | undefined>(
    undefined,
  );
  const kind = computed((): ChatRoomKind => about?.get()?.kind ?? "group");
  // A room the manager created has `about`, and is its space's root; a
  // space's own chat, sharing its space, has none.
  const ownSpace = computed(() => about?.get() !== undefined);
  // The room's policy, a document of its own that `about` links, and which
  // the message acts read: one for each answer to whether OWNERs may
  // obliterate, since the rest of a room's policy is the same.
  const policyWithOwners = new Writable.perSpace<ChatRoomPolicy>({
    ...FABRICHAT_POLICY,
    ownersMayObliterate: true,
  });
  const policyWithoutOwners = new Writable.perSpace<ChatRoomPolicy>({
    ...FABRICHAT_POLICY,
    ownersMayObliterate: false,
  });
  const ownersMayObliterate = ownersMayObliterateIn(
    kind,
    ownersMayObliterateGiven,
  );
  const policy = computed((): Cell<ChatRoomPolicy> =>
    ownersMayObliterate ? policyWithOwners : policyWithoutOwners
  );
  // Whether the room is one a manager can take the viewer into. It reads
  // nothing of the manager, whose label the room's space may not admit:
  // `tellManagerJoined` reads whether the viewer has one, in its own event.
  const canJoin = computed(() =>
    (ownSpace || (container?.key("chatRoom").get() !== undefined &&
      equals(container?.key("chatRoom").get(), self))) &&
    self !== undefined
  );
  const tellJoined = tellManagerJoined({
    canJoin,
    container: ownSpace ? undefined : container,
    manager,
    self,
  });
  const alsoToMainForUser = new Writable.perUser(false);
  // A room's stored result can hold a writer claim at `messages/windows`
  // naming `commitWindow`, which a release keeps; see `commitWindow`. Its
  // place in the result fixes the cell's identity, the one such a room's
  // stored result links.
  const windows = new Writable.perSession<WindowsValue>();

  // Everything the room derives from its messages, in one walk (see
  // `MessageFacts`).
  const facts = computed(() =>
    messageFacts(messages, threadTitles(threadInfo))
  );
  const places = facts.places;
  // A room that is its space's root lists its own roster; any other lists
  // the space's participants as its root offers them, and a space whose root
  // isn't there yet lists none.
  const listed = computed((): ProfileCell[] =>
    ownSpace
      ? (roster === undefined ? [] : rosterProfiles(roster))
      : [...(container?.key("participants").get() ?? [])]
  );
  // A link to the roster the space's root stores, never a copy: the manager
  // reads the participants of every room it lists, and a copy would be current
  // only as of the last runtime that derived the room.
  const participants = ownSpace
    ? participantsLink(roster)
    : container?.key("participants");
  // Only a member may read the space's access list, and a profile lives in
  // its owner's own space, which may refuse a reader. Both are the reader's
  // principal's, so the members are derived per user: one instance for every
  // reader is one their runtimes hold differently. The binding's name is its
  // value's cause, the identity of the document that stores it, so renaming
  // it moves its data.
  const membersForUser = computed((): PerUser<SpaceMember[]> | undefined =>
    memberSet(listed, spaceMembers(messages))
  );
  // The room shows its members, each by a chip of their own. The members are
  // the user's own, so the chips, and the view they make, are too; while the
  // reader can't read the access list, they show none.
  const chipMembersForUser = computed((): PerUser<SpaceMember[]> =>
    membersForUser ?? []
  );
  const chipsForUser = chipMembersForUser.map((member) =>
    MemberChip({ member, myProfile, startDirect })
  );
  const chipViewsForUser = computed((): PerUser<VNode[]> =>
    chipsForUser.map((chip) => chip[UI])
  );
  const join = joinSpace({
    ownSpace,
    own: addParticipant({ roster }),
    root: container?.key("addParticipant"),
  });
  const joinViewer = joinAsViewer({ join, profile: myProfile });
  // What the room says about its reader, `canSend`, `viewer` and
  // `messageRights`, is each session's own, derived from the profile the
  // session finds for itself. A session's profile can resolve later than
  // another session's of the same person, or not at all, so an answer shared
  // by the person's sessions would let one whose profile hasn't resolved tell
  // another, whose profile has, that it can't send. The room's rendering
  // reads none of them: it reads what is derived for each user, below. Each
  // binding's name is its cause, the identity of the document that stores
  // it, so renaming one moves its data. `canSend` has no default: `false` is
  // the answer for a reader who can't send, so until this session has derived
  // it, a reader reads it absent.
  const canSendForSession = computed(
    (): PerSession<boolean> =>
      canActIn(
        messages,
        hasSessionProfile === true ? sessionProfile : myProfile,
      ),
  );
  const addMember = AddMember({
    room: messages,
    myProfile,
    ownSpace,
    kind,
    requests: addRequests,
    self,
    manager,
    members: membersForUser,
  });
  // It defaults to `false`, which a reader reads until this session has
  // derived it.
  const isOwnerForSession = computed(
    (): PerSession<boolean | Default<false>> => isOwnerOf(messages),
  );
  const viewerForSession = computed((): PerSession<ChatRoomViewer> => {
    const profile = viewerProfileOf(
      hasSessionProfile === true ? sessionProfile : myProfile,
    );
    const principal = profile === undefined
      ? undefined
      : profileOwnerOf(profile);
    const role = spaceAccess(messages);
    return {
      ...(profile === undefined ? {} : { profile }),
      ...(principal === undefined ? {} : { principal }),
      ...(role === undefined ? {} : { role }),
    };
  });
  // Display rights use the selected profile's owner. Handlers check
  // the authenticated actor, whose identity is available only in a handler.
  // It has no default: an empty list is the answer for a room with no
  // messages, so until this session has derived it, a reader reads it absent.
  const messageRightsForSession = computed(
    (): PerSession<ChatMessageRights[]> => {
      const profile = viewerProfileOf(
        hasSessionProfile === true ? sessionProfile : myProfile,
      );
      const reader = profile === undefined
        ? undefined
        : profileOwnerOf(profile);
      return facts.entries.map((entry) => ({
        message: entry.cell,
        ...(canSendForSession && reader !== undefined
          ? rightsOf(
            principalOf(entry.cell, "authored-by") === reader,
            entry.live,
            entry.authorKey !== undefined,
            kind,
            isOwnerForSession,
            ownersMayObliterate,
          )
          : NO_MESSAGE_RIGHTS),
      }));
    },
  );
  // What the rendering knows of its reader, from the user's profile and the
  // access the room's space grants them: the small record every message row
  // decides its reader's controls by. It reads nothing of the messages, so a
  // send changes nothing in it.
  const viewerForUser = computed((): PerUser<RowViewer> => {
    const profile = viewerProfileOf(myProfile);
    const principal = profile === undefined
      ? undefined
      : profileOwnerOf(profile);
    const role = spaceAccess(messages);
    return {
      ...(principal === undefined ? {} : { principal }),
      canSend: profile !== undefined && (role === "WRITE" || role === "OWNER"),
      isOwner: role === "OWNER",
    };
  });
  // The composers' `disabled`. It defaults to `true`, which is what a
  // composer renders until this has computed: without a default the prop is
  // absent then, so a composer would show enabled, disable itself until the
  // viewer's profile and access resolve, and enable again, dropping what was
  // typed or clicked meanwhile.
  const cannotSendForUser = computed(
    (): PerUser<boolean | Default<true>> => viewerForUser.canSend !== true,
  );
  // Hidden by a prop rather than a branch, and `hidden` until the prop has a
  // value, as `FabriChatMessageRow` says.
  const profileSetupDisplayForUser = computed((): PerUser<ChatDisplay> =>
    myProfile?.get() === undefined ? "block" : "none"
  );
  // The title a member last set outranks the one the room was created with.
  const title = computed((): string | undefined =>
    titles?.elementById(TITLE_KEY).get()?.title ?? about?.get()?.title
  );
  const aboutView = {
    kind,
    title,
    createdAt: computed(() => about?.get()?.createdAt),
    policy,
    // The stored record itself, as a link, so a reader can read its label.
    record: about,
  };
  const name = computed(() =>
    title ?? (kind === "direct" ? "Direct chat" : "Chat")
  );
  // The sender's retitles' outcomes, which follow them, and only them, across
  // sessions, and why their latest was refused, which the rendered control
  // shows.
  const titleRequests = new Writable.perUser<
    Record<string, SetTitleOutcome>
  >({});
  const titleRefusalForUser = new Writable.perUser<string>("");
  const setTitle = commitSetTitle({
    titles,
    ownSpace,
    messages,
    outcomes: titleRequests,
    refusal: titleRefusalForUser,
    joined: tellJoined,
  });
  // Who may retitle, and what came of a retitle, differ by viewer, so both
  // are hidden by a prop rather than built as a different tree (see
  // `FabriChatMessageRow`).
  const retitleDisplayForUser = computed((): PerUser<ChatDisplay> =>
    ownSpace && titles !== undefined && viewerForUser.canSend === true
      ? "flex"
      : "none"
  );
  const titleRefusalDisplayForUser = computed((): PerUser<ChatDisplay> =>
    titleRefusalForUser.get() === "" ? "none" : "block"
  );
  // The key of the reader's open thread's root, a message of the room; `""`
  // while no thread is open. The root's key is read from the root itself, and
  // the places say whether it is in the room.
  const openThreadKeyForUser = computed((): PerUser<string> => {
    const root = composerForUser.get()?.thread;
    const key = root?.get() === undefined ? undefined : viewKeyOf(root);
    return key !== undefined && places[key] !== undefined ? key : "";
  });
  const threadComposerRootsForUser = computed(
    (): PerUser<Cell<RepliedMessage>[]> => {
      const root = composerForUser.get()?.thread;
      return openThreadKeyForUser === "" || root === undefined
        ? []
        : [root.resolveAsCell()];
    },
  );
  // The reader's open thread: its root, and every message in the thread the
  // root starts, in the order the room recorded them. The thread's list maps
  // it, so a reader holds a thread row for each message of the thread they
  // have open, and none while they have no thread open. The list is the
  // user's own, as the open thread is, and the rows mapped from it are stored
  // per user with it, so no viewer's rows replace another's.
  const threadMessagesForUser = computed((): PerUser<MessageCell[]> =>
    openThreadKeyForUser === ""
      ? []
      : facts.entries.filter((entry) =>
        entry.key === openThreadKeyForUser ||
        places[entry.key]?.thread === openThreadKeyForUser
      ).map((entry) => entry.cell)
  );
  // What each composer is replying to, as its bar shows it: a message with
  // no text, only attachments, reads as "Attachments", so its bar still says
  // what the reply quotes and still offers its cancel. Each bar shows while
  // its composer quotes a message.
  const replyBarForUser = computed((): PerUser<ReplyBar> =>
    replyBarOf(composerForUser.get()?.replyTo?.get())
  );
  const threadReplyBarForUser = computed((): PerUser<ReplyBar> =>
    replyBarOf(composerForUser.get()?.threadQuotes?.get())
  );
  // The open thread's title, as the thread's summary gives it, including
  // for a root that holds no reply yet.
  const openThreadTitleForUser = computed((): PerUser<string> =>
    openThreadKeyForUser === "" ? "" : threadTitleOf(
      openThreadKeyForUser,
      composerForUser.get()?.thread?.get(),
      threadTitles(threadInfo),
    )
  );
  // Messages stored before a message named its thread and its quote apart;
  // the room says how many, rather than showing them as if nothing was lost.
  const legacyReplies = computed(() => facts.list.legacyReplies);
  const legacyText = computed(() =>
    `${legacyReplies} ${
      legacyReplies === 1 ? "message here was" : "messages here were"
    } sent with an earlier FabriChat. Each is shown without what it replied to, and one sent only to a thread isn't shown.`
  );
  const legacyDisplay = computed((): ChatDisplay =>
    legacyReplies > 0 ? "block" : "none"
  );
  // What differs by viewer is hidden by a prop, never built as a different
  // tree (see `FabriChatMessageRow`).
  const threadDisplayForUser = computed((): PerUser<ChatDisplay> =>
    openThreadKeyForUser === "" ? "none" : "flex"
  );
  const isEmpty = computed(() => facts.main.length === 0);
  const threadShownInForUser = computed((): PerUser<ShownIn> =>
    alsoToMainForUser.get() ? "both" : "thread"
  );

  // A room that is its space's root names its space's store itself; any other
  // uses the one its space's root names.
  const rootFileStore = container?.key("fileStoreRecord");
  const rootKeepsFileStore = computed(() => rootFileStore?.get() !== undefined);
  const spaceFileStore = computed((): Cell<FileStoreOutput> | undefined =>
    ownSpace ? fileStore?.get().store : rootFileStore?.get()?.store
  );
  const ensureFileStoreHere = ensureSpaceFileStore({
    ownSpace,
    rootKeeps: rootKeepsFileStore,
    own: ensureFileStore({ fileStore }),
    root: ensureFileStore({ fileStore: rootFileStore }),
  });

  // Each handler is bound to the cells it uses and no others.
  const sendMessage = commitSend({
    myProfile,
    messages,
    threadInfo,
    joined: tellJoined,
  });
  const composeSend = commitComposerSend({
    myProfile,
    messages,
    composer: composerForUser,
    draft: draftForUser,
    store: spaceFileStore,
    joined: tellJoined,
  });
  const openAttach = prepareAttach({ ensureFileStore: ensureFileStoreHere });
  // Whether the space names a store, read from the record itself:
  // `spaceFileStore` compares unequal to `undefined` even where the record
  // names no store.
  const hasSpaceFileStore = computed(() =>
    (ownSpace ? fileStore?.get().store : rootFileStore?.get()?.store) !==
      undefined
  );
  const attachFiles = commitAttach({
    composer: composerForUser,
    store: spaceFileStore,
    hasStore: hasSpaceFileStore,
  });
  // The files the reader's composer is attaching, a list of the user's own,
  // so that each reader's rows are their own.
  const attachingFilesForUser = computed((): PerUser<ComposerAttachment[]> =>
    composerForUser.get()?.attaching ?? []
  );
  // The files taken out of the reader's composer whose removal the store
  // refused for a reason other than finding no entry, each with that reason,
  // each removal's outcome read by its id alone.
  const unremovedFilesForUser = computed((): PerUser<UnremovedFile[]> =>
    (composerForUser.get()?.takenOut ?? []).flatMap((file) => {
      if (file.removing !== true) return [];
      const outcome = spaceFileStore?.key("requests").key(
        removalRequestId(file.requestId),
      ).get() as FileRequestOutcome | undefined;
      return outcome?.status === "refused" && outcome.code !== "not-found"
        ? [{
          requestId: file.requestId,
          text: `${file.name} stays in this chat's files: ${outcome.reason}`,
        }]
        : [];
    })
  );
  // A room that is its space's root, and names a store, shows the store's
  // files from its own rendering, as a root offering file storage does.
  const showsFiles = computed(() => ownSpace && hasSpaceFileStore);
  // Whether the reader has the space's files open. The store's view is
  // mapped from a list of the user's own that holds the store only while
  // they are, so a reader who hasn't opened them holds no view, and nothing
  // reads the store's entries for them.
  const filesOpenForUser = new Writable.perUser(false);
  const filesStoresForUser = computed((): PerUser<Cell<FileStoreOutput>[]> =>
    filesOpenForUser.get() && showsFiles && spaceFileStore !== undefined
      ? [spaceFileStore]
      : []
  );
  const filesViewsForUser = filesStoresForUser.map((store) =>
    FileStoreView({ store })
  );
  const filesViewUIsForUser = computed((): PerUser<VNode[]> =>
    filesViewsForUser.map((filesView) => filesView[UI])
  );
  const filesLabelForUser = computed((): PerUser<string> =>
    filesOpenForUser.get() ? "Hide files" : "Files"
  );
  const filesToggleDisplay = computed((): ChatDisplay =>
    showsFiles ? "block" : "none"
  );
  const toggleFiles = action(() =>
    filesOpenForUser.set(!filesOpenForUser.get())
  );
  const threadComposersForUser = threadComposerRootsForUser.map((root) =>
    FabriChatThreadComposer({
      root,
      disabled: cannotSendForUser,
      myProfile,
      messages,
      composer: composerForUser,
      shownIn: threadShownInForUser,
      threadInfo,
      joined: tellJoined,
    })
  );
  const selectedThreadDraft = computed(
    (): Writable<ComposerDraft> | undefined => threadComposersForUser[0]?.draft,
  );
  // The aggregate view belongs to the user, as the child composers do.
  const threadComposerViewsForUser = computed((): PerUser<VNode[]> =>
    threadComposersForUser.map((threadComposer) => threadComposer[UI])
  );
  const sendThreadReply = commitThreadSend({
    myProfile,
    messages,
    composer: composerForUser,
    draft: selectedThreadDraft,
    shownIn: threadShownInForUser,
    threadInfo,
    joined: tellJoined,
  });
  // The sender's thread retitles' outcomes, and why their latest was refused,
  // as for the room's own title. A rendered retitle names the reader's open
  // thread.
  const threadTitleRequests = new Writable.perUser<
    Record<string, SetThreadTitleOutcome>
  >({});
  const threadTitleRefusalForUser = new Writable.perUser<string>("");
  const setThreadTitle = commitSetThreadTitle({
    threadInfo,
    messages,
    composer: composerForUser,
    outcomes: threadTitleRequests,
    refusal: threadTitleRefusalForUser,
  });
  const threadRetitleDisplayForUser = computed((): PerUser<ChatDisplay> =>
    threadInfo !== undefined && viewerForUser.canSend === true ? "flex" : "none"
  );
  const threadTitleRefusalDisplayForUser = computed(
    (): PerUser<ChatDisplay> =>
      threadTitleRefusalForUser.get() === "" ? "none" : "block",
  );
  const streams = {
    sendMessage,
    editMessage: commitEdit({
      myProfile,
      room: messages,
      openEditor: openEditorForUser,
    }),
    deleteMessage: commitDelete({ myProfile, room: messages }),
    obliterateMessage: commitObliterate({
      myProfile,
      room: messages,
      kind,
      ownersMayObliterate,
    }),
    sendReaction: commitSendReaction({
      myProfile,
      room: messages,
      joined: tellJoined,
    }),
    deleteReaction: commitDeleteReaction({ myProfile, room: messages }),
  };
  const view = {
    about: aboutView,
    replyShape: CHAT_REPLY_SHAPE,
    participants,
    members: membersForUser,
    addParticipant: join,
    joinAsViewer: joinViewer,
    messages: {
      count: facts.list.count,
      oldestAt: facts.list.oldestAt,
      newestAt: facts.list.newestAt,
      latest: facts.list.latest,
      threads: facts.list.threads,
      legacyReplies: facts.list.legacyReplies,
      windows,
      openWindow: commitWindow({ op: "open", messages, windows }),
      closeWindow: commitWindow({ op: "close", messages, windows }),
    },
    canSend: canSendForSession,
    viewer: viewerForSession,
    messageRights: messageRightsForSession,
    ...streams,
    addMember: addMember.add,
    canAdd: addMember.canAdd,
    addRequests: addMember.outcomes,
    setTitle,
    titleRequests,
    setThreadTitle,
    threadTitleRequests,
    fileStore: spaceFileStore,
    ensureFileStore: ensureFileStoreHere,
    fileStoreRecord: ownSpace ? fileStore : undefined,
  };
  const closeThread = action(() => {
    composerForUser.key("thread").set(undefined);
    composerForUser.key("threadQuotes").set(undefined);
  });
  const cancelReply = action(() =>
    composerForUser.key("replyTo").set(undefined)
  );
  const cancelThreadReply = action(() =>
    composerForUser.key("threadQuotes").set(undefined)
  );

  return {
    [NAME]: name,
    [UI]: (
      <cf-vstack gap="3" style={{ padding: "1rem", maxWidth: "720px" }}>
        <cf-hstack justify="between" align="center" gap="4">
          <cf-heading level={3}>{name}</cf-heading>
          <cf-profile-badge $profile={myProfile} size="sm" />
        </cf-hstack>
        <cf-text
          id="fabrichat-legacy-replies"
          variant="caption"
          hidden
          style={{ display: legacyDisplay }}
        >
          {legacyText}
        </cf-text>
        <cf-vstack
          id="fabrichat-retitle"
          gap="1"
          hidden
          style={{ display: retitleDisplayForUser }}
        >
          <div
            data-ui-pattern={CHAT_RETITLE_SURFACE}
            data-ui-event-integrity={CHAT_RETITLE_SURFACE}
          >
            <cf-submit-input
              data-ui-action={CHAT_RETITLE_ACTION}
              inputId="fabrichat-title"
              placeholder="New title"
              buttonText="Rename"
              onClick={setTitle}
            />
          </div>
          <cf-text
            id="fabrichat-retitle-refusal"
            variant="caption"
            hidden
            style={{ display: titleRefusalDisplayForUser }}
          >
            {titleRefusalForUser}
          </cf-text>
        </cf-vstack>

        {
          /* A plain flex row, not `cf-hstack`, whose host clips overflow
            and would cut off the badges' verified glow. */
        }
        <div
          id="fabrichat-members"
          style={{
            display: "flex",
            gap: "0.5rem",
            alignItems: "center",
            flexWrap: "wrap",
          }}
        >
          {chipViewsForUser}
        </div>
        {addMember[UI]}

        <cf-vstack
          id="fabrichat-messages"
          gap="3"
          style={{ minHeight: "160px" }}
        >
          {facts.main.map((message) => (
            <FabriChatMessageRow
              message={message}
              inThread={false}
              myProfile={myProfile}
              kind={kind}
              composer={composerForUser}
              places={places}
              cannotWrite={cannotSendForUser}
              viewer={viewerForUser}
              openEditor={openEditorForUser}
              ownersMayObliterate={ownersMayObliterate}
              messages={messages}
              canJoin={canJoin}
              container={ownSpace ? undefined : container}
              manager={manager}
              self={self}
            />
          ))}
          {isEmpty
            ? <cf-empty-state message="No messages yet. Say hello!" />
            : null}
        </cf-vstack>

        <cf-hstack
          gap="2"
          align="center"
          hidden
          style={{ display: replyBarForUser.display }}
        >
          <cf-text variant="caption">
            Replying to: {replyBarForUser.text}
          </cf-text>
          <cf-button size="sm" variant="ghost" onClick={cancelReply}>
            Cancel
          </cf-button>
        </cf-hstack>
        <div
          data-ui-pattern={CHAT_SEND_SURFACE}
          data-ui-event-integrity={CHAT_SEND_SURFACE}
        >
          <cf-submit-input
            data-ui-action={CHAT_SEND_ACTION}
            inputId="fabrichat-message"
            $draft={draftForUser}
            placeholder="Message"
            buttonText="Send"
            disabled={cannotSendForUser}
            onClick={composeSend}
          />
        </div>
        <cf-vstack id="fabrichat-attachments" gap="1">
          {attachingFilesForUser.map((file) => (
            <FabriChatAttachingFile
              file={file}
              store={spaceFileStore}
              composer={composerForUser}
            />
          ))}
          {unremovedFilesForUser.map((file) => (
            <cf-hstack gap="1" align="center">
              <cf-text variant="caption">{file.text}</cf-text>
              <cf-button
                size="sm"
                variant="ghost"
                onClick={dismissRemoval({
                  composer: composerForUser,
                  requestId: file.requestId,
                })}
              >
                Dismiss
              </cf-button>
            </cf-hstack>
          ))}
          <cf-hstack gap="2" align="center">
            <cf-file-input
              multiple
              showPreview={false}
              buttonText="📎 Attach"
              variant="ghost"
              size="sm"
              disabled={cannotSendForUser}
              oncf-click={openAttach}
              oncf-change={attachFiles}
            />
            <div
              id="fabrichat-files-toggle"
              hidden
              style={{ display: filesToggleDisplay }}
            >
              <cf-button size="sm" variant="ghost" onClick={toggleFiles}>
                {filesLabelForUser}
              </cf-button>
            </div>
          </cf-hstack>
        </cf-vstack>
        <cf-vstack id="fabrichat-files" gap="2">
          {filesViewUIsForUser}
        </cf-vstack>

        <cf-vstack
          id="fabrichat-thread"
          gap="2"
          hidden
          style={{
            display: threadDisplayForUser,
            borderTop: "1px solid var(--cf-theme-color-border)",
            paddingTop: "0.75rem",
          }}
        >
          <cf-hstack justify="between" align="center">
            <cf-heading level={4}>{openThreadTitleForUser}</cf-heading>
            <cf-button size="sm" variant="ghost" onClick={closeThread}>
              Close
            </cf-button>
          </cf-hstack>
          <cf-vstack
            id="fabrichat-thread-retitle"
            gap="1"
            hidden
            style={{ display: threadRetitleDisplayForUser }}
          >
            <div
              data-ui-pattern={CHAT_RETITLE_SURFACE}
              data-ui-event-integrity={CHAT_RETITLE_SURFACE}
            >
              <cf-submit-input
                data-ui-action={CHAT_RETITLE_ACTION}
                inputId="fabrichat-thread-title"
                placeholder="Thread title"
                buttonText="Rename"
                onClick={setThreadTitle}
              />
            </div>
            <cf-text
              id="fabrichat-thread-retitle-refusal"
              variant="caption"
              hidden
              style={{ display: threadTitleRefusalDisplayForUser }}
            >
              {threadTitleRefusalForUser}
            </cf-text>
          </cf-vstack>
          {threadMessagesForUser.map((message) => (
            <FabriChatMessageRow
              message={message}
              inThread
              myProfile={myProfile}
              kind={kind}
              composer={composerForUser}
              places={places}
              cannotWrite={cannotSendForUser}
              viewer={viewerForUser}
              openEditor={openEditorForUser}
              ownersMayObliterate={ownersMayObliterate}
              messages={messages}
              canJoin={canJoin}
              container={ownSpace ? undefined : container}
              manager={manager}
              self={self}
            />
          ))}
          <cf-hstack
            gap="2"
            align="center"
            hidden
            style={{ display: threadReplyBarForUser.display }}
          >
            <cf-text variant="caption">
              Replying to: {threadReplyBarForUser.text}
            </cf-text>
            <cf-button size="sm" variant="ghost" onClick={cancelThreadReply}>
              Cancel
            </cf-button>
          </cf-hstack>
          <cf-checkbox $checked={alsoToMainForUser}>
            Also send to the conversation
          </cf-checkbox>
          <div
            data-ui-pattern={CHAT_SEND_SURFACE}
            data-ui-event-integrity={CHAT_SEND_SURFACE}
          >
            {threadComposerViewsForUser}
          </div>
        </cf-vstack>
      </cf-vstack>
    ),
    [VIEWS]: { room: view },
    ...view,
    composerSend: composeSend,
    threadComposerSend: sendThreadReply,
    rowViewer: viewerForUser,
    profileSetupDisplay: profileSetupDisplayForUser,
  };
});

/**
 * What a room stores. Each record but `about` has a default, so a space's own
 * chat starts with none of them.
 */
export interface FabriChatRoomInput {
  /**
   * What the room says about itself, written once by the manager that creates
   * it. A space's own chat has none, and reads as a group room with no title.
   */
  about?: StoredAbout;

  /** The room's messages. */
  messages?: MessagesCell;

  /**
   * The room's title as a member last set it. It changes only through
   * `setTitle`.
   */
  titles?: TitlesCell;

  /**
   * What the room keeps about each of its threads. It changes only through
   * `setThreadTitle`, and a send that titles the thread it starts.
   */
  threadInfo?: ThreadInfoCell;

  /**
   * Those who joined the room, for a room that is its space's root; a room
   * that isn't neither reads nor writes it. It changes only through
   * `addParticipant`, the one writer its write contract admits.
   */
  participants?: ParticipantRosterCell;

  /**
   * Where a room that is its space's root keeps its space's file store; a
   * room naming none, and every other room, holds `{}`.
   */
  fileStore?: FileStoreRecordCell;
}

/**
 * A FabriChat room whose viewer is the person looking at it: the
 * `ChatRoomOutput` its space's members share. A viewer whose user has no
 * profile can read the conversation, and is offered the form that creates
 * one.
 */
const FabriChatRoom = pattern<FabriChatRoomInput, ChatRoomOutput>(
  ({
    about,
    messages,
    titles,
    threadInfo,
    participants,
    fileStore,
    // The room itself, the link another member's manager lists it by.
    [SELF]: self,
  }) => {
    // The room's rendering and its handlers read the user's profile, which
    // every session of the user shares, so a returning reader's load derives
    // nothing a load of theirs already derived. What the room says about its
    // reader is derived from the profile each session finds for itself: a
    // session whose wish finds none, or fails, writes that into its own
    // instance, never over the one a session that found the profile reads.
    const profileWish = wish<ChatProfile>({ query: "#profile" });
    const sessionProfileWish = wish<PerSession<ChatProfile>>({
      query: "#profile",
    });
    const containerWish = wish<Cell<ChatContainer>>({ query: "#default" });
    // The viewer's adds' outcomes, which follow them, and only them, across
    // sessions.
    const addRequests = new Writable.perUser<
      Record<string, AddMemberOutcome>
    >({});
    // The viewer's manager, which starts a direct chat with a participant,
    // makes this room one of the viewer's chats once they join it, and tells
    // someone the viewer adds of it.
    const managerWish = wish<
      RoomManager & { openDirect: Stream<StartDirectEvent> }
    >({ query: "#chatManager" });
    const room = FabriChatRoomCore(
      {
        myProfile: profileWish.result,
        sessionProfile: sessionProfileWish.result,
        hasSessionProfile: true,
        container: containerWish.result,
        about,
        messages,
        titles,
        threadInfo,
        roster: participants,
        fileStore,
        addRequests,
        startDirect: managerWish.result?.openDirect,
        self,
        manager: managerWish.result,
      },
    );
    return {
      [NAME]: room[NAME],
      [VIEWS]: room[VIEWS],
      about: room.about,
      replyShape: room.replyShape,
      participants: room.participants,
      members: room.members,
      addParticipant: room.addParticipant,
      joinAsViewer: room.joinAsViewer,
      messages: room.messages,
      canSend: room.canSend,
      viewer: room.viewer,
      messageRights: room.messageRights,
      sendMessage: room.sendMessage,
      editMessage: room.editMessage,
      deleteMessage: room.deleteMessage,
      obliterateMessage: room.obliterateMessage,
      sendReaction: room.sendReaction,
      deleteReaction: room.deleteReaction,
      addMember: room.addMember,
      canAdd: room.canAdd,
      addRequests: room.addRequests,
      setTitle: room.setTitle,
      titleRequests: room.titleRequests,
      setThreadTitle: room.setThreadTitle,
      threadTitleRequests: room.threadTitleRequests,
      fileStore: room.fileStore,
      ensureFileStore: room.ensureFileStore,
      fileStoreRecord: room.fileStoreRecord,
      [UI]: (
        <cf-screen>
          {room[UI]}
          <div
            id="fabrichat-profile-setup"
            hidden
            style={{
              display: room.profileSetupDisplay,
              padding: "0 1rem 1rem",
              maxWidth: "720px",
            }}
          >
            {profileWish[UI]}
          </div>
        </cf-screen>
      ),
    };
  },
);

export default FabriChatRoom;
