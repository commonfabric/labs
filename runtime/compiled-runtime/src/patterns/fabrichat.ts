/**
 * Faithful `FabriChatManager` & `FabriChatRoom` pattern sources plus a compiled
 * relational workspace featuring opaque `of:fid1:...` entity IDs,
 * `CapabilityRef` message/thread/quote/reaction references, all 8 reviewed
 * `<TrustedSurface>` actions, kernel `authored-by` integrity ownership,
 * per-room `SpaceAccess` (`OWNER` / `WRITE` / `READ` / `NONE`), flat-thread
 * `checkedReply` confinement, single-emoji validation, and `Confidential`
 * per-user manager catalogs.
 */

import { cfcAtom } from "@commonfabric/api/cfc";

import {
  type ActorContext,
  type BoundaryProfile,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import { StatementUniverseManager } from "../ivm/mod.ts";
import { SpaceSecurityPlane, SqliteTupleStore } from "../store/mod.ts";
import type {
  CapabilityRef,
  CommitWaveInput,
  ConfClassId,
  IntegRecordId,
  PlanBundle,
  RelationId,
  RelationSchema,
  RowLabelHeader,
  ScalarValue,
  StoredTuple,
  TypedSsaFunction,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import { createWorkCounters } from "../types.ts";
import {
  type TrustedChromeVisualState,
  TrustedSurfaceHostChrome,
  TrustedSurfacePolicyError,
  TrustedSurfaceVerifier,
} from "../ui/mod.ts";
import {
  encodeBinaryTuple,
  isCapabilityRef,
  WasmCoreEngine,
} from "../vm/mod.ts";
import {
  authoredByAtom,
  capRefEquals,
  hydratePersistedIntegTable,
  makeEntityCapRef,
  mintEntityId,
  normalizeEntityId,
  readPrincipalClaimFromInteg,
  recordTupleIntegPrincipal,
} from "./entity-id.ts";
import {
  ALICE_DID,
  BOB_DID,
  CHARLIE_DID,
  type CompiledProfileWorkspace,
  type ProfileFaceView,
} from "./profile-home.ts";

/** Reviewed surface/action constants matching `patterns/system/fabrichat/schemas.tsx`. */
export const CHAT_SEND_SURFACE = "ChatSendSurface";
export const CHAT_SEND_ACTION = "ChatSend";
export const CHAT_EDIT_SURFACE = "ChatEditSurface";
export const CHAT_EDIT_ACTION = "ChatEdit";
export const CHAT_DELETE_SURFACE = "ChatDeleteSurface";
export const CHAT_DELETE_ACTION = "ChatDelete";
export const CHAT_OBLITERATE_SURFACE = "ChatObliterateSurface";
export const CHAT_OBLITERATE_ACTION = "ChatObliterate";
export const CHAT_REACT_SURFACE = "ChatReactSurface";
export const CHAT_REACT_ACTION = "ChatReact";
export const CHAT_UNREACT_ACTION = "ChatUnreact";
export const CHAT_START_SURFACE = "ChatStartSurface";
export const CHAT_START_ACTION = "ChatStart";
export const CHAT_ADD_MEMBER_SURFACE = "ChatAddMemberSurface";
export const CHAT_ADD_MEMBER_ACTION = "ChatAddMember";
export const CHAT_RETITLE_SURFACE = "ChatRetitleSurface";
export const CHAT_RETITLE_ACTION = "ChatRetitle";

/** Quick reactions offered in FabriChat message rows. */
export const FABRICHAT_QUICK_REACTIONS = [
  "👍",
  "❤️",
  "😂",
  "😮",
  "😢",
  "🎉",
] as const;

/** Number of trailing DID characters shown when two participants share a name. */
export const SAME_NAME_MARK_LENGTH = 6;

/** Most code points shown in an automatically excerpted thread title. */
export const THREAD_EXCERPT_LENGTH = 50;

/** Where a reply appears inside a room (`"main" | "thread" | "both"`). */
export type ShownIn = "main" | "thread" | "both";

/** Per-room access role matching `SpaceAccess` (`NONE` / `READ` / `WRITE` / `OWNER`). */
export type RoomAccessLevel = "OWNER" | "WRITE" | "READ" | "NONE";

/** Optional `<TrustedSurface>` gesture overrides for negative security tests. */
export interface TrustedChatGestureOverride {
  /** Override `surfaceId` presented in the attestation. */
  readonly surfaceId?: string;

  /** Override `actionId` presented by the caller. */
  readonly actionId?: string;

  /** Override `planHash` presented in the attestation. */
  readonly planHash?: string;

  /** Override `sourceState` (`"confirmed"` by default). */
  readonly sourceState?: "confirmed" | "optimistic";

  /** Override `guardScope` (`"space"` by default). */
  readonly guardScope?: "space" | "user" | "session";

  /** Override `containsIframe` (`false` by default). */
  readonly containsIframe?: boolean;

  /** Override visual chrome state (`dwellMs`, `opacity`, etc.). */
  readonly visualState?: Partial<TrustedChromeVisualState>;

  /** Override gesture nonce for replay testing. */
  readonly gestureNonce?: string;

  /** When `true`, skips `<TrustedSurface>` attestation and fails closed. */
  readonly bypassTrustedSurface?: boolean;
}

/** Per-message action permissions matching `room-records.tsx` `MessageRights`. */
export interface MessageRights {
  /** Whether the viewer may edit this message (`live && isAuthor`). */
  readonly canEdit: boolean;

  /** Whether the viewer may soft-delete this message (`live && isAuthor`). */
  readonly canDelete: boolean;

  /**
   * Whether the viewer may obliterate this message
   * (`hasAuthor && ((isOwner && ownersMayObliterate) || (kind === "direct" && isAuthor))`).
   */
  readonly canObliterate: boolean;
}

/** Zero-rights constant assigned to read-only viewers and obliterated rows. */
export const NO_MESSAGE_RIGHTS: MessageRights = {
  canEdit: false,
  canDelete: false,
  canObliterate: false,
};

/**
 * Returns whether room owners may obliterate others' messages in a room of
 * `kind` (`false` in `"direct"` rooms, `true` in `"group"` rooms unless
 * explicitly overridden).
 */
export function ownersMayObliterateIn(
  kind: "group" | "direct",
  given?: boolean,
): boolean {
  return given ?? kind !== "direct";
}

/** Computes `MessageRights` matching `patterns/system/fabrichat/room-records.tsx`. */
export function rightsOf(input: {
  readonly isAuthor: boolean;
  readonly live: boolean;
  readonly hasAuthor: boolean;
  readonly kind: "group" | "direct";
  readonly isOwner: boolean;
  readonly ownersMayObliterate: boolean;
  readonly canSend?: boolean;
}): MessageRights {
  if (input.canSend === false) {
    return NO_MESSAGE_RIGHTS;
  }
  return {
    canEdit: input.live && input.isAuthor,
    canDelete: input.live && input.isAuthor,
    canObliterate: input.hasAuthor &&
      ((input.isOwner && input.ownersMayObliterate) ||
        (input.kind === "direct" && input.isAuthor)),
  };
}

const SINGLE_RGI_EMOJI_RE = new RegExp("^\\p{RGI_Emoji}$", "v");

/**
 * Returns `true` when `text` is a single `RGI_Emoji` sequence matching
 * `patterns/system/fabrichat/logic.ts`.
 */
export function isSingleEmoji(text: unknown): text is string {
  return typeof text === "string" && SINGLE_RGI_EMOJI_RE.test(text);
}

/** Person entry passed to `sameNameMarks()`. */
export interface NamedPerson {
  /** Canonical principal DID. */
  readonly principal: string;

  /** Trimmed or untrimmed display name. */
  readonly name: string | undefined;
}

/** Message shape expected by `viewPlaces()`. */
export interface ViewItem {
  /** Opaque message identity (`of:fid1:...`). */
  readonly key: string;

  /** Nanosecond send timestamp. */
  readonly sentAt: bigint;

  /** Optional thread/quote linkage. */
  readonly replyTo?: {
    readonly thread?: string;
    readonly quotes?: string;
    readonly shownIn: ShownIn;
  };
}

/** Computed main/thread placement metrics for a message. */
export interface ViewPlace {
  /** Whether the message renders in the main room stream. */
  readonly inMain: boolean;

  /** Number of replies rooted at this message. */
  readonly replies: number;

  /** Timestamp of the latest reply in this message's thread. */
  readonly latestReplyAt?: bigint;

  /** Root message entity ID when this message belongs to a thread. */
  readonly thread?: string;
}

/** Raw stand-off reaction statement payload. */
export interface ChatReaction {
  /** Opaque `of:fid1:...` entity ID of the reaction statement. */
  readonly id: string;

  /** Single `RGI_Emoji` reaction character/sequence. */
  readonly emoji: string;

  /** Principal DID of the reactor (matched against kernel `authored-by`). */
  readonly reactorDid: string;

  /** Optional profile ID chosen by the reactor at send time. */
  readonly authorProfile?: string;

  /** Nanosecond send timestamp. */
  readonly sentAt: bigint;
}

/** Stand-off reaction record returned by `sendReaction()`. */
export interface SentReactionRecord {
  /** Opaque `of:fid1:...` entity ID of this reaction. */
  readonly id: string;

  /** Capability handle for this reaction inside the room space. */
  readonly cellCap: CapabilityRef;

  /** Capability handle of the target message inside the room space. */
  readonly targetCap: CapabilityRef;

  /** Validated single emoji. */
  readonly emoji: string;

  /** Kernel-authenticated reactor principal DID. */
  readonly reactorDid: string;

  /** Optional profile ID attached for display face resolution. */
  readonly authorProfile?: string;

  /** Nanosecond send timestamp. */
  readonly sentAt: bigint;
}

/** Tally row returned by `reactionTalliesOf()`. */
export interface ChatReactionTally {
  /** Single `RGI_Emoji` sequence. */
  readonly emoji: string;

  /** Distinct reactor count for this emoji. */
  readonly count: number;

  /** Distinct reactors in first-seen chronological order. */
  readonly reactors: readonly {
    readonly principalDid: string;
    readonly name: string;
    readonly sameNameMark: string;
    readonly reactionId: string;
  }[];

  /** Whether `viewerPrincipal` is among the active reactors. */
  readonly mine: boolean;
}

/** Immutable `StoredAbout` room creation metadata stamped `authored-by`. */
export interface StoredRoomAbout {
  /** Room opaque `of:fid1:...` entity ID. */
  readonly roomId: string;

  /** Dedicated room space DID (`did:key:space:fabrichat-room:<roomId>`). */
  readonly spaceDid: string;

  /** Room topology (`"group"` or `"direct"`). */
  readonly kind: "group" | "direct";

  /** Whether non-members with clearance can join by link. */
  readonly joinable: boolean;

  /** Whether owners may obliterate others' messages in this room. */
  readonly ownersMayObliterate: boolean;

  /** Kernel `authored-by` principal stamped at room creation. */
  readonly authoredPrincipal: string | undefined;
}

/** Confidential per-user catalog entry stored in `FabriChatManager`. */
export interface UserRoomCatalogRecord {
  /** Owner principal DID of this private catalog row. */
  readonly ownerDid: string;

  /** Referenced room `of:fid1:...` entity ID. */
  readonly roomId: string;

  /** Room `CapabilityRef` targeting the room's dedicated space DID. */
  readonly roomCap: CapabilityRef;

  /** Per-user catalog state (`"saved"` or `"archived"`). */
  readonly state: "saved" | "archived";

  /** Optional latest retitle outcome observed in the user's catalog. */
  readonly lastTitle?: string;
}

/** Room summary tracked in `FabriChatManager`. */
export interface ChatRoomSummary {
  /** Opaque `of:fid1:...` room entity ID. */
  readonly id: string;

  /** Alias for `id` (`of:fid1:...`) matching `Topics` entity conventions. */
  readonly entityId: string;

  /** Dedicated per-room space DID (`did:key:space:fabrichat-room:<id>`). */
  readonly spaceDid: string;

  /** Capability reference targeting this room space. */
  readonly cellCap: CapabilityRef;

  /** Human-readable room slug. */
  readonly slug: string;

  /** Room display title (`StoredTitle`). */
  readonly title: string;

  /** Room kind (`"group"` or `"direct"`). */
  readonly kind: "group" | "direct";

  /** Whether cleared principals may join by link. */
  readonly joinable: boolean;

  /** Whether `TeamEng` concept clearance is required. */
  readonly requiresTeamEng: boolean;

  /** Whether owners may obliterate others' messages (`false` in `"direct"`). */
  readonly ownersMayObliterate: boolean;

  /** Primary creator/owner DID. */
  readonly ownerDid: string;

  /** Active member DIDs. */
  readonly memberDids: readonly string[];

  /** Per-viewer catalog state (`"saved"` or `"archived"`). */
  readonly catalogState: "saved" | "archived";

  /** Total stored message count in the room. */
  readonly messageCount: number;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;
}

/** Participant rendered inside a room roster with live face and disambiguator. */
export interface ChatParticipantView {
  /** Participant principal DID. */
  readonly principalDid: string;

  /** Resolved profile name. */
  readonly name: string;

  /** Verified profile avatar when present. */
  readonly avatar?: string;

  /** Trailing DID disambiguator when two participants share a name. */
  readonly sameNameMark: string;

  /** Whether this participant holds `"OWNER"` access on the room. */
  readonly isOwner: boolean;

  /** Effective per-room `SpaceAccess` role. */
  readonly accessLevel: RoomAccessLevel;
}

/** Reply linkage carrying both `CapabilityRef`s and entity ID strings. */
export interface ChatReplyTo {
  /** Root message `of:fid1:...` entity ID when in a thread. */
  readonly thread?: string;

  /** Root message `CapabilityRef` inside the room space. */
  readonly threadCap?: CapabilityRef;

  /** Quoted message `of:fid1:...` entity ID when quoting. */
  readonly quotes?: string;

  /** Quoted message `CapabilityRef` inside the room space. */
  readonly quotesCap?: CapabilityRef;

  /** Placement in main conversation vs thread pane. */
  readonly shownIn: ShownIn;
}

/** Stored chat message shape evaluated by `bodyText()`. */
export interface ChatMessageRecord {
  /** Opaque `of:fid1:...` message entity ID. */
  readonly id: string;

  /** Alias for `id` (`of:fid1:...`). */
  readonly entityId: string;

  /** Owning room `of:fid1:...` entity ID. */
  readonly roomId: string;

  /** Owning room space DID (`did:key:space:fabrichat-room:<roomId>`). */
  readonly roomSpaceDid: string;

  /** Unforgeable `CapabilityRef` for this message inside `roomSpaceDid`. */
  readonly cellCap: CapabilityRef;

  /** Selected `ProfileHome` cell ID (`undefined` once obliterated). */
  readonly authorProfile: string | undefined;

  /** Live message text (`undefined` once soft-deleted or obliterated). */
  readonly body: string | undefined;

  /** Attachment URIs (`[]` once soft-deleted or obliterated). */
  readonly attachments: readonly string[];

  /** Nanosecond creation timestamp (preserved across tombstones). */
  readonly sentAtNsec: bigint;

  /** Nanosecond edit or tombstone timestamp. */
  readonly editedAtNsec?: bigint;

  /** Validated flat-thread and quote `CapabilityRef` links. */
  readonly replyTo?: ChatReplyTo;

  /** Extracted `@top/N` mentions from WASM NFA kernel. */
  readonly topicMentions: readonly string[];
}

/** Materialized message view returned by `getRoomView()`. */
export interface ChatMessageView {
  /** Underlying `ChatMessageRecord`. */
  readonly record: ChatMessageRecord;

  /** Kernel `authored-by` principal DID read from `SplitCfcEngine.integTable`. */
  readonly authoredPrincipal: string | undefined;

  /** Display text (`body` or deleted/removed tombstone placeholder). */
  readonly displayBody: string;

  /** Resolved author display name (`"Removed user"` once obliterated). */
  readonly authorName: string;

  /** Resolved verified author avatar. */
  readonly authorAvatar?: string;

  /** Disambiguation suffix when two room participants share a name. */
  readonly authorSameNameMark: string;

  /** Action permissions for the viewing principal on this message. */
  readonly messageRights: MessageRights;

  /** Resolved quote preview when `record.replyTo.quotesCap` is set. */
  readonly quotedMessage?: {
    readonly id: string;
    readonly authorName: string;
    readonly displayBody: string;
  };

  /** Main vs thread placement summary. */
  readonly place: ViewPlace;

  /** Explicit `StoredThreadInfo` title or `threadExcerpt` fallback. */
  readonly threadTitle?: string;

  /** Aggregated single-emoji reaction tallies (`[]` on tombstoned messages). */
  readonly reactions: readonly ChatReactionTally[];
}

/** Options controlling visible window size when reading a room view. */
export interface ChatRoomViewOptions {
  /** Optional trailing window size (`K = 50` or `K = 100`). */
  readonly windowLimit?: number;
}

/** Complete materialized room state (or ACL/CFC refusal). */
export type ChatRoomView =
  | {
    readonly status: "ok";
    readonly room: ChatRoomSummary;
    readonly accessLevel: RoomAccessLevel;
    readonly canSend: boolean;
    readonly participants: readonly ChatParticipantView[];
    readonly mainMessages: readonly ChatMessageView[];
    readonly allMessages: readonly ChatMessageView[];
    readonly threads: Readonly<Record<string, readonly ChatMessageView[]>>;
    readonly threadTitles: Readonly<Record<string, string>>;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
  };

/** Computes trailing principal tags when two participants share a trimmed name. */
export function sameNameMarks(
  people: readonly NamedPerson[],
): Record<string, string> {
  const keyOf = (person: NamedPerson): string =>
    (person.name ?? "").trim().toLowerCase();
  const counts = new Map<string, number>();
  for (const person of people) {
    const key = keyOf(person);
    if (key !== "") counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  return Object.fromEntries(
    people.map((person): [string, string] => [
      person.principal,
      (counts.get(keyOf(person)) ?? 0) > 1
        ? `…${person.principal.slice(-SAME_NAME_MARK_LENGTH)}`
        : "",
    ]),
  );
}

/** Evaluates display text matching `patterns/system/fabrichat/message-row.tsx`. */
export function bodyText(
  record: {
    readonly body?: string;
    readonly authorProfile?: string;
  } | undefined,
): string {
  if (record === undefined) return "";
  if (typeof record.body === "string") return record.body;
  return record.authorProfile === undefined
    ? "This message was removed."
    : "This message was deleted.";
}

/** Computes main vs thread placement for every item in a room. */
export function viewPlaces(
  items: readonly ViewItem[],
): Record<string, ViewPlace> {
  const replies = new Map<string, { count: number; latestAt: bigint }>();
  for (const item of items) {
    const root = item.replyTo?.thread;
    if (root === undefined) continue;
    const known = replies.get(root);
    replies.set(root, {
      count: (known?.count ?? 0) + 1,
      latestAt: known === undefined || item.sentAt > known.latestAt
        ? item.sentAt
        : known.latestAt,
    });
  }
  return Object.fromEntries(
    items.map((item): [string, ViewPlace] => {
      const thread = item.replyTo?.thread;
      const own = replies.get(item.key);
      const inMain = item.replyTo === undefined ||
        item.replyTo.shownIn !== "thread";
      return [
        item.key,
        {
          inMain,
          replies: own?.count ?? 0,
          ...(own === undefined ? {} : { latestReplyAt: own.latestAt }),
          ...(thread === undefined ? {} : { thread }),
        },
      ];
    }),
  );
}

/** Computes automatic fallback thread title matching `fabrichat/logic.ts`. */
export function threadExcerpt(text: string): string {
  const plain = Array.from(text.replace(/\s+/gu, " ").trim());
  if (plain.length <= THREAD_EXCERPT_LENGTH) return plain.join("");
  const room = plain.slice(0, THREAD_EXCERPT_LENGTH - 1);
  const atBreak = plain[THREAD_EXCERPT_LENGTH - 1] === " ";
  const space = room.lastIndexOf(" ");
  const kept = atBreak || space <= 0 ? room : room.slice(0, space);
  return `${kept.join("").trimEnd()}…`;
}

/** Tallies emoji reactions deterministically in first-seen chronological order. */
export function reactionTalliesOf(
  reactions: readonly ChatReaction[],
  viewerPrincipal: string | undefined,
  resolveName: (
    did: string,
    authorProfile?: string,
  ) => { readonly name: string; readonly mark: string },
): readonly ChatReactionTally[] {
  const ordered = [...reactions].sort((a, b) =>
    a.sentAt < b.sentAt ? -1 : a.sentAt > b.sentAt ? 1 : 0
  );
  const emojis: string[] = [];
  for (const r of ordered) {
    if (!emojis.includes(r.emoji)) emojis.push(r.emoji);
  }
  return emojis.map((emoji) => {
    const matching = ordered.filter((r) => r.emoji === emoji);
    const seen = new Set<string>();
    const reactors: {
      readonly principalDid: string;
      readonly name: string;
      readonly sameNameMark: string;
      readonly reactionId: string;
    }[] = [];
    for (const r of matching) {
      if (seen.has(r.reactorDid)) continue;
      seen.add(r.reactorDid);
      const info = resolveName(r.reactorDid, r.authorProfile);
      reactors.push({
        principalDid: r.reactorDid,
        name: info.name,
        sameNameMark: info.mark,
        reactionId: r.id,
      });
    }
    return {
      emoji,
      count: reactors.length,
      reactors,
      mine: viewerPrincipal !== undefined && seen.has(viewerPrincipal),
    };
  });
}

/** Verbatim Common Fabric TSX source for `patterns/system/fabrichat/manager.tsx`. */
export const FABRICHAT_MANAGER_PATTERN_SOURCE = `
import {
  computed,
  Default,
  handler,
  NAME,
  pattern,
  PerSession,
  PerUser,
  UI,
  wish,
  Writable,
} from "commonfabric";

export const CHAT_START_SURFACE = "ChatStartSurface";
export const CHAT_START_ACTION = "ChatStart";

export interface RoomCatalogEntry {
  id: string;
  title: string;
  kind: string;
  state: string;
}

export interface ManagerInput {
  rooms: Writable<RoomCatalogEntry[] | Default<RoomCatalogEntry[], []>>;
  savedStates: PerUser<Record<string, string> | Default<Record<string, string>, {}>>;
  draftRoomTitle: PerSession<string | Default<string, "">>;
}

export interface ManagerOutput {
  rooms: RoomCatalogEntry[];
  activeRooms: RoomCatalogEntry[];
}

const startGroupRoom = handler<
  { id: string; title: string },
  { rooms: Writable<RoomCatalogEntry[]> }
>((event, state) => {
  const clean = event.title.trim();
  if (clean.length > 0) {
    state.rooms.push({
      id: event.id,
      title: clean,
      kind: "group",
      state: "saved",
    });
  }
});

export default pattern<ManagerInput, ManagerOutput>(({
  rooms,
  savedStates,
  draftRoomTitle,
}) => {
  const profileWish = wish({ query: "#profile" });
  const activeRooms = computed(() =>
    rooms.get().filter((r) => r.state === "saved").slice(0, 50)
  );

  return {
    [NAME]: "FabriChat",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={CHAT_START_SURFACE}
          data-ui-event-integrity={CHAT_START_SURFACE}
        >
          <cf-profile-badge $profile={profileWish.result} />
          <cf-input $value={draftRoomTitle} />
          <cf-button
            data-ui-action={CHAT_START_ACTION}
            onClick={startGroupRoom({ id: "of:fid1:seed", title: draftRoomTitle })}
          >
            New Group Chat
          </cf-button>
          <div>
            {activeRooms.map((room) => (
              <cf-card>
                <span>{room.title}</span>
              </cf-card>
            ))}
          </div>
        </cf-screen>
      </cf-theme>
    ),
    rooms,
    activeRooms,
  };
});
`;

/** Verbatim Common Fabric TSX source for `patterns/system/fabrichat/room.tsx`. */
export const FABRICHAT_ROOM_PATTERN_SOURCE = `
import {
  computed,
  Default,
  handler,
  NAME,
  pattern,
  PerSession,
  UI,
  wish,
  Writable,
} from "commonfabric";

export const CHAT_SEND_SURFACE = "ChatSendSurface";
export const CHAT_SEND_ACTION = "ChatSend";
export const CHAT_EDIT_SURFACE = "ChatEditSurface";
export const CHAT_EDIT_ACTION = "ChatEdit";
export const CHAT_DELETE_SURFACE = "ChatDeleteSurface";
export const CHAT_DELETE_ACTION = "ChatDelete";
export const CHAT_OBLITERATE_SURFACE = "ChatObliterateSurface";
export const CHAT_OBLITERATE_ACTION = "ChatObliterate";
export const CHAT_REACT_SURFACE = "ChatReactSurface";
export const CHAT_REACT_ACTION = "ChatReact";
export const CHAT_UNREACT_ACTION = "ChatUnreact";
export const CHAT_ADD_MEMBER_SURFACE = "ChatAddMemberSurface";
export const CHAT_ADD_MEMBER_ACTION = "ChatAddMember";
export const CHAT_RETITLE_SURFACE = "ChatRetitleSurface";
export const CHAT_RETITLE_ACTION = "ChatRetitle";

export interface ChatMessage {
  id: string;
  body: string;
  authorProfile: string;
  sentAtNsec: number;
}

export interface ChatReactionRow {
  id: string;
  messageId: string;
  emoji: string;
  issuerDid: string;
}

export interface RoomInput {
  title: Writable<string | Default<string, "Room">>;
  messages: Writable<ChatMessage[] | Default<ChatMessage[], []>>;
  participants: Writable<string[] | Default<string[], []>>;
  reactions: Statement<ChatReactionRow[] | Default<ChatReactionRow[], []>>;
  draftBody: PerSession<string | Default<string, "">>;
}

export interface RoomOutput {
  title: string;
  messages: ChatMessage[];
  reactions: ChatReactionRow[];
}

const sendMessage = handler<
  { id: string; body: string; authorProfile: string },
  { messages: Writable<ChatMessage[]> }
>((event, state) => {
  const clean = event.body.trim();
  const ts = Date.now();
  if (clean.length > 0) {
    state.messages.push({
      id: event.id,
      body: clean,
      authorProfile: event.authorProfile,
      sentAtNsec: ts,
    });
  }
});

const editMessage = handler<
  { id: string; body: string },
  { messages: Writable<Record<string, ChatMessage>> }
>((event, state) => {
  const clean = event.body.trim();
  const existing = state.messages.elementById(event.id).get();
  if (existing && clean.length > 0) {
    state.messages.elementById(event.id).set({
      id: event.id,
      body: clean,
      authorProfile: existing.authorProfile,
      sentAtNsec: existing.sentAtNsec,
    });
  }
});

export default pattern<RoomInput, RoomOutput>(({
  title,
  messages,
  participants,
  reactions,
  draftBody,
}) => {
  const profileWish = wish({ query: "#profile" });
  const visibleMessages = computed(() =>
    messages.get().slice(0, 100)
  );
  const tallies = computed(() => reactionTalliesOf(reactions.get()));

  return {
    [NAME]: computed(() => title.get()),
    [UI]: (
      <cf-theme>
        <cf-screen>
          <header
            data-ui-pattern={CHAT_RETITLE_SURFACE}
            data-ui-event-integrity={CHAT_RETITLE_SURFACE}
          >
            <h1>{title}</h1>
            <cf-button data-ui-action={CHAT_RETITLE_ACTION}>Rename</cf-button>
          </header>
          <div
            data-ui-pattern={CHAT_ADD_MEMBER_SURFACE}
            data-ui-event-integrity={CHAT_ADD_MEMBER_SURFACE}
          >
            <cf-button data-ui-action={CHAT_ADD_MEMBER_ACTION}>Add member</cf-button>
          </div>
          <section>
            {visibleMessages.map((msg) => (
              <cf-card>
                <span>{msg.body}</span>
                <cf-button
                  data-ui-pattern={CHAT_EDIT_SURFACE}
                  data-ui-action={CHAT_EDIT_ACTION}
                >
                  Edit
                </cf-button>
                <cf-button
                  data-ui-pattern={CHAT_DELETE_SURFACE}
                  data-ui-action={CHAT_DELETE_ACTION}
                >
                  Delete
                </cf-button>
                <cf-button
                  data-ui-pattern={CHAT_OBLITERATE_SURFACE}
                  data-ui-action={CHAT_OBLITERATE_ACTION}
                >
                  Remove
                </cf-button>
                <cf-button
                  data-ui-pattern={CHAT_REACT_SURFACE}
                  data-ui-action={CHAT_REACT_ACTION}
                >
                  👍
                </cf-button>
                <cf-button
                  data-ui-pattern={CHAT_REACT_SURFACE}
                  data-ui-action={CHAT_UNREACT_ACTION}
                >
                  Unreact
                </cf-button>
              </cf-card>
            ))}
          </section>
          <footer
            data-ui-pattern={CHAT_SEND_SURFACE}
            data-ui-event-integrity={CHAT_SEND_SURFACE}
          >
            <cf-profile-badge $profile={profileWish.result} />
            <cf-message-input $value={draftBody} />
            <cf-button
              data-ui-action={CHAT_SEND_ACTION}
              onClick={sendMessage({ id: "of:fid1:draft", body: draftBody, authorProfile: "me" })}
            >
              Send
            </cf-button>
          </footer>
        </cf-screen>
      </cf-theme>
    ),
    title,
    messages,
    reactions,
  };
});
`;

const ROOM_REL_ID = 30;
const MSG_REL_ID = 31;
const REACTION_REL_ID = 32;
const ROOM_ABOUT_REL_ID = 33;
const THREAD_INFO_REL_ID = 34;
const USER_CATALOG_REL_ID = 35;
const FABRICHAT_UNIVERSE_ID = "universe:fabrichat";
const TEAM_ENG_CONCEPT = "https://commonfabric.org/team/TeamEng";

const ROOM_SCHEMA: RelationSchema = {
  relationId: ROOM_REL_ID,
  descriptorId: 1,
  name: "rooms",
  tableKind: "relation",
  primaryKeyFieldUids: [300],
  columns: [
    { slotId: 0, fieldUid: 300, name: "id", kind: "utf8", nullable: false },
    { slotId: 1, fieldUid: 301, name: "slug", kind: "utf8", nullable: false },
    { slotId: 2, fieldUid: 302, name: "title", kind: "utf8", nullable: false },
    { slotId: 3, fieldUid: 303, name: "kind", kind: "utf8", nullable: false },
    {
      slotId: 4,
      fieldUid: 304,
      name: "joinable",
      kind: "bool",
      nullable: false,
    },
    {
      slotId: 5,
      fieldUid: 305,
      name: "requiresTeamEng",
      kind: "bool",
      nullable: false,
    },
    {
      slotId: 6,
      fieldUid: 306,
      name: "ownerDid",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 7,
      fieldUid: 307,
      name: "membersJson",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 8,
      fieldUid: 308,
      name: "createdAt",
      kind: "utf8",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const ROOM_ABOUT_SCHEMA: RelationSchema = {
  relationId: ROOM_ABOUT_REL_ID,
  descriptorId: 1,
  name: "room_about",
  tableKind: "relation",
  primaryKeyFieldUids: [330],
  columns: [
    { slotId: 0, fieldUid: 330, name: "roomId", kind: "utf8", nullable: false },
    {
      slotId: 1,
      fieldUid: 331,
      name: "spaceDid",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 2, fieldUid: 332, name: "kind", kind: "utf8", nullable: false },
    {
      slotId: 3,
      fieldUid: 333,
      name: "joinable",
      kind: "bool",
      nullable: false,
    },
    {
      slotId: 4,
      fieldUid: 334,
      name: "ownersMayObliterate",
      kind: "bool",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const THREAD_INFO_SCHEMA: RelationSchema = {
  relationId: THREAD_INFO_REL_ID,
  descriptorId: 1,
  name: "thread_info",
  tableKind: "relation",
  primaryKeyFieldUids: [340],
  columns: [
    {
      slotId: 0,
      fieldUid: 340,
      name: "threadKey",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 1, fieldUid: 341, name: "roomId", kind: "utf8", nullable: false },
    {
      slotId: 2,
      fieldUid: 342,
      name: "rootCap",
      kind: "cap",
      nullable: false,
    },
    { slotId: 3, fieldUid: 343, name: "title", kind: "utf8", nullable: false },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const USER_CATALOG_SCHEMA: RelationSchema = {
  relationId: USER_CATALOG_REL_ID,
  descriptorId: 1,
  name: "user_catalog",
  tableKind: "relation",
  primaryKeyFieldUids: [350],
  columns: [
    {
      slotId: 0,
      fieldUid: 350,
      name: "catalogKey",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 1,
      fieldUid: 351,
      name: "ownerDid",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 2, fieldUid: 352, name: "roomId", kind: "utf8", nullable: false },
    {
      slotId: 3,
      fieldUid: 353,
      name: "roomCap",
      kind: "cap",
      nullable: false,
    },
    { slotId: 4, fieldUid: 354, name: "state", kind: "utf8", nullable: false },
    {
      slotId: 5,
      fieldUid: 355,
      name: "lastTitle",
      kind: "utf8",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const MSG_SCHEMA: RelationSchema = {
  relationId: MSG_REL_ID,
  descriptorId: 1,
  name: "messages",
  tableKind: "relation",
  primaryKeyFieldUids: [310],
  columns: [
    { slotId: 0, fieldUid: 310, name: "id", kind: "utf8", nullable: false },
    { slotId: 1, fieldUid: 311, name: "roomId", kind: "utf8", nullable: false },
    {
      slotId: 2,
      fieldUid: 312,
      name: "authorProfile",
      kind: "utf8",
      nullable: true,
    },
    { slotId: 3, fieldUid: 313, name: "body", kind: "utf8", nullable: true },
    {
      slotId: 4,
      fieldUid: 314,
      name: "sentAtNsec",
      kind: "i64",
      nullable: false,
    },
    {
      slotId: 5,
      fieldUid: 315,
      name: "editedAtNsec",
      kind: "i64",
      nullable: true,
    },
    {
      slotId: 6,
      fieldUid: 316,
      name: "replyToJson",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 7,
      fieldUid: 317,
      name: "topicMentionsJson",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 8,
      fieldUid: 318,
      name: "attachmentsJson",
      kind: "utf8",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const MSG_EXTRACT_MENTION_FN: TypedSsaFunction = {
  name: "fabrichat_extract_mention",
  role: "kernel",
  paramTypes: ["utf8"],
  returnType: "utf8",
  registerCount: 2,
  maxFuel: 10_000,
  declaredReadRelations: [],
  declaredWriteRelations: [],
  instructions: [
    { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
    {
      op: "regex_extract",
      dst: 1,
      src: 0,
      pattern: "@top/[0-9]+",
    },
    { op: "ret", src: 1 },
  ],
};

function roomSpaceDidFor(roomId: string): string {
  return `did:key:space:fabrichat-room:${normalizeEntityId(roomId)}`;
}

function messageCapRef(roomSpaceDid: string, messageId: string): CapabilityRef {
  return makeEntityCapRef({
    spaceDid: roomSpaceDid,
    entityId: messageId,
    right: "read",
  });
}

function slotStr(tuple: StoredTuple, idx: number): string {
  const v = tuple.values[idx];
  return typeof v === "string" ? v : "";
}

function slotOptStr(tuple: StoredTuple, idx: number): string | undefined {
  const v = tuple.values[idx];
  return typeof v === "string" ? v : undefined;
}

function slotCap(tuple: StoredTuple, idx: number): CapabilityRef | undefined {
  const v = tuple.values[idx];
  return isCapabilityRef(v) ? v : undefined;
}

function slotBigInt(tuple: StoredTuple, idx: number): bigint {
  const v = tuple.values[idx];
  if (typeof v === "bigint") return v;
  return typeof v === "number" ? BigInt(v) : 0n;
}

function slotOptBigInt(tuple: StoredTuple, idx: number): bigint | undefined {
  const v = tuple.values[idx];
  if (typeof v === "bigint" && v > 0n) return v;
  if (typeof v === "number" && v > 0) return BigInt(v);
  return undefined;
}

function slotBool(tuple: StoredTuple, idx: number): boolean {
  return tuple.values[idx] === true;
}

function toRoomKind(val: string): "group" | "direct" {
  return val === "direct" ? "direct" : "group";
}

function toCatalogState(val: string): "saved" | "archived" {
  return val === "archived" ? "archived" : "saved";
}

function parseStringArray(raw: string): string[] {
  if (!raw) return [];
  const parsed: unknown = JSON.parse(raw);
  if (!Array.isArray(parsed)) return [];
  const out: string[] = [];
  for (const item of parsed) {
    if (typeof item === "string") out.push(item);
  }
  return out;
}

function serializeReplyTo(replyTo: ChatReplyTo | undefined): string {
  if (replyTo === undefined) return "{}";
  return JSON.stringify({
    ...(replyTo.thread !== undefined ? { thread: replyTo.thread } : {}),
    ...(replyTo.threadCap !== undefined
      ? {
        threadSpaceDid: replyTo.threadCap.targetSpaceDid,
        threadHandleId: replyTo.threadCap.handleId,
      }
      : {}),
    ...(replyTo.quotes !== undefined ? { quotes: replyTo.quotes } : {}),
    ...(replyTo.quotesCap !== undefined
      ? {
        quotesSpaceDid: replyTo.quotesCap.targetSpaceDid,
        quotesHandleId: replyTo.quotesCap.handleId,
      }
      : {}),
    shownIn: replyTo.shownIn,
  });
}

function parseReplyTo(
  raw: string,
  defaultRoomSpaceDid: string,
): ChatReplyTo | undefined {
  if (!raw || raw === "{}") return undefined;
  const parsed: unknown = JSON.parse(raw);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return undefined;
  }
  const fields = new Map<string, unknown>(Object.entries(parsed));
  const shownRaw = fields.get("shownIn");
  const shownIn: ShownIn = shownRaw === "thread" || shownRaw === "both"
    ? shownRaw
    : "main";
  const threadRaw = fields.get("thread");
  const quotesRaw = fields.get("quotes");
  const threadSpaceRaw = fields.get("threadSpaceDid");
  const threadHandleRaw = fields.get("threadHandleId");
  const quotesSpaceRaw = fields.get("quotesSpaceDid");
  const quotesHandleRaw = fields.get("quotesHandleId");

  const thread = typeof threadHandleRaw === "string"
    ? threadHandleRaw
    : typeof threadRaw === "string"
    ? threadRaw
    : undefined;
  const quotes = typeof quotesHandleRaw === "string"
    ? quotesHandleRaw
    : typeof quotesRaw === "string"
    ? quotesRaw
    : undefined;

  const threadCap = thread !== undefined
    ? makeEntityCapRef({
      spaceDid: typeof threadSpaceRaw === "string"
        ? threadSpaceRaw
        : defaultRoomSpaceDid,
      entityId: thread,
    })
    : undefined;
  const quotesCap = quotes !== undefined
    ? makeEntityCapRef({
      spaceDid: typeof quotesSpaceRaw === "string"
        ? quotesSpaceRaw
        : defaultRoomSpaceDid,
      entityId: quotes,
    })
    : undefined;

  return {
    ...(thread !== undefined ? { thread } : {}),
    ...(threadCap !== undefined ? { threadCap } : {}),
    ...(quotes !== undefined ? { quotes } : {}),
    ...(quotesCap !== undefined ? { quotesCap } : {}),
    shownIn,
  };
}

function parseReaction(
  raw: string,
  fallbackStatementId: string,
): ChatReaction | undefined {
  const parsed: unknown = JSON.parse(raw);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return undefined;
  }
  const fields = new Map<string, unknown>(Object.entries(parsed));
  const emoji = fields.get("emoji");
  const reactorDid = fields.get("reactorDid");
  if (typeof emoji !== "string" || typeof reactorDid !== "string") {
    return undefined;
  }
  const idRaw = fields.get("id");
  const authorProfileRaw = fields.get("authorProfile");
  const sentAtRaw = fields.get("sentAt");
  const sentAt = typeof sentAtRaw === "bigint"
    ? sentAtRaw
    : typeof sentAtRaw === "number"
    ? BigInt(sentAtRaw)
    : typeof sentAtRaw === "string"
    ? BigInt(sentAtRaw)
    : 0n;
  return {
    id: typeof idRaw === "string" && idRaw.length > 0
      ? idRaw
      : fallbackStatementId,
    emoji,
    reactorDid,
    ...(typeof authorProfileRaw === "string" && authorProfileRaw.length > 0
      ? { authorProfile: authorProfileRaw }
      : {}),
    sentAt,
  };
}

function makeChatActorContext(principal: string, nowSec: number): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function decodeMessageTuple(tuple: StoredTuple): ChatMessageRecord {
  const id = slotStr(tuple, 0);
  const roomId = slotStr(tuple, 1);
  const roomSpaceDid = roomSpaceDidFor(roomId);
  const replyJson = slotStr(tuple, 6);
  const mentionsJson = slotStr(tuple, 7);
  const attachmentsJson = slotStr(tuple, 8);
  const authorVal = slotOptStr(tuple, 2);
  const bodyVal = slotOptStr(tuple, 3);
  const edited = slotOptBigInt(tuple, 5);
  const replyTo = parseReplyTo(replyJson, roomSpaceDid);
  return {
    id,
    entityId: id,
    roomId,
    roomSpaceDid,
    cellCap: messageCapRef(roomSpaceDid, id),
    authorProfile: authorVal !== undefined && authorVal !== "__OBLITERATED__"
      ? authorVal
      : undefined,
    body: bodyVal !== undefined && bodyVal !== "__DELETED__"
      ? bodyVal
      : undefined,
    attachments: attachmentsJson ? parseStringArray(attachmentsJson) : [],
    sentAtNsec: slotBigInt(tuple, 4),
    ...(edited !== undefined ? { editedAtNsec: edited } : {}),
    ...(replyTo !== undefined ? { replyTo } : {}),
    topicMentions: mentionsJson ? parseStringArray(mentionsJson) : [],
  };
}

function buildChatTuple(input: {
  readonly relationId: RelationId;
  readonly primaryKey: string;
  readonly values: readonly ScalarValue[];
  readonly seq: number;
  readonly confId: ConfClassId;
  readonly integId: IntegRecordId;
  readonly header: RowLabelHeader;
  readonly writerPlanHash: string;
  readonly issuerDid?: string;
}): StoredTuple {
  const tuple: StoredTuple = {
    relationId: input.relationId,
    descriptorId: 1,
    primaryKey: input.primaryKey,
    createdSeq: input.seq,
    opIdx: 0,
    updatedSeq: input.seq,
    header: input.header,
    slots: input.values.map((_v, slotId) => ({
      slotId,
      confId: input.confId,
      integId: input.integId,
      lastSlotWriteSeq: input.seq,
    })),
    values: input.values,
    encodedBytes: new Uint8Array(0),
    writerPlanHash: input.writerPlanHash,
    ...(input.issuerDid !== undefined ? { issuerDid: input.issuerDid } : {}),
  };
  return {
    ...tuple,
    encodedBytes: encodeBinaryTuple(tuple),
  };
}

interface StoredReactionMeta {
  readonly statementId: string;
  readonly roomId: string;
  readonly roomSpaceDid: string;
  readonly messageId: string;
  readonly emoji: string;
  readonly issuerDid: string;
  readonly subjectHandleId: string;
  readonly targetHandleId: string;
  readonly integId: IntegRecordId;
}

/**
 * Live compiled runtime workspace for `FabriChatManager` & `FabriChatRoom`
 * backed by `SqliteTupleStore`, `WasmCoreEngine`, `SpaceSecurityPlane`,
 * `StatementUniverseManager`, `<TrustedSurface>` attestation verification,
 * opaque `of:fid1:...` entity IDs, and kernel `authored-by` integrity atoms.
 */
export class CompiledFabriChatWorkspace {
  readonly #store: SqliteTupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #wasmEngine: WasmCoreEngine;
  readonly #securityPlane: SpaceSecurityPlane;
  readonly #universe: StatementUniverseManager;
  readonly #hostChrome = new TrustedSurfaceHostChrome();
  readonly #surfaceVerifier = new TrustedSurfaceVerifier();
  readonly #profiles: CompiledProfileWorkspace | undefined;
  readonly #managerBundle: PlanBundle;
  readonly #roomBundle: PlanBundle;
  readonly #reactionSchema: RelationSchema;
  readonly #teamEngConfId: ConfClassId;
  readonly #catalogStates = new Map<string, "saved" | "archived">();
  readonly #threadTitles = new Map<string, string>();
  readonly #roomIdBySlug = new Map<string, string>();
  readonly #explicitRoomAccess = new Map<string, RoomAccessLevel>();
  readonly #reactionsById = new Map<string, StoredReactionMeta>();
  readonly #reactionIdsByMessageId = new Map<string, Set<string>>();
  readonly #messagesByRoomId = new Map<string, ChatMessageRecord[]>();
  readonly #messageLocById = new Map<
    string,
    { readonly roomId: string; readonly index: number }
  >();
  readonly #roomAuthorCounts = new Map<string, Map<string, number>>();
  readonly #threadStatsByRoomId = new Map<
    string,
    Map<string, { readonly count: number; readonly latestAt: bigint }>
  >();
  #eventSeq = 1;
  #roomMintSeq = 1;
  #msgMintSeq = 1;
  #reactionMintSeq = 1;
  #nsecClock = 1_765_100_000_000_000_000n;
  #clockSec = 1_765_100_000;

  private constructor(
    store: SqliteTupleStore,
    cfcEngine: SplitCfcEngine,
    wasmEngine: WasmCoreEngine,
    profiles: CompiledProfileWorkspace | undefined,
    managerBundle: PlanBundle,
    roomBundle: PlanBundle,
  ) {
    this.#store = store;
    this.#cfcEngine = cfcEngine;
    this.#wasmEngine = wasmEngine;
    this.#profiles = profiles;
    this.#managerBundle = managerBundle;
    this.#roomBundle = roomBundle;
    this.#securityPlane = new SpaceSecurityPlane();
    this.#teamEngConfId = this.#cfcEngine.confInterner.intern([
      cfcAtom.concept(TEAM_ENG_CONCEPT),
    ]);

    this.#reactionSchema = {
      relationId: REACTION_REL_ID,
      descriptorId: 1,
      name: "reactions",
      tableKind: "statement",
      primaryKeyFieldUids: [320],
      columns: [
        {
          slotId: 0,
          fieldUid: 320,
          name: "statementId",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 1,
          fieldUid: 321,
          name: "subject",
          kind: "cap",
          nullable: false,
        },
        {
          slotId: 2,
          fieldUid: 322,
          name: "target",
          kind: "cap",
          nullable: false,
        },
        {
          slotId: 3,
          fieldUid: 323,
          name: "payload",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 4,
          fieldUid: 324,
          name: "issuerDid",
          kind: "utf8",
          nullable: false,
        },
      ],
      skipPolicy: "audited",
      sharedPartitionMaxExistenceConfId: this.#teamEngConfId,
      announcedAcrossSpaces: false,
      writeAuthorizedPrincipals: ["*"],
    };

    this.#universe = new StatementUniverseManager(this.#store, this.#cfcEngine);
    this.#store.registerSchema(ROOM_SCHEMA);
    this.#store.registerSchema(ROOM_ABOUT_SCHEMA);
    this.#store.registerSchema(THREAD_INFO_SCHEMA);
    this.#store.registerSchema(USER_CATALOG_SCHEMA);
    this.#store.registerSchema(MSG_SCHEMA);
    this.#universe.registerUniverse({
      universeId: FABRICHAT_UNIVERSE_ID,
      spaceDid: this.#store.spaceDid,
      relationIds: [ROOM_REL_ID, MSG_REL_ID, REACTION_REL_ID],
    });
    this.#universe.registerAspect({
      relationId: REACTION_REL_ID,
      aspectName: "reactions",
      universeId: FABRICHAT_UNIVERSE_ID,
      schema: this.#reactionSchema,
    });

    if (this.#store.headSeq() > 0) {
      this.#hydrateFromStore();
    } else {
      this.#seedInitialRooms();
    }
  }

  /** Creates a `CompiledFabriChatWorkspace`, optionally wired to `profiles`. */
  static async create(options?: {
    readonly profiles?: CompiledProfileWorkspace;
    readonly spaceDid?: string;
    readonly dbPath?: string;
  }): Promise<CompiledFabriChatWorkspace> {
    const wasmEngine = await WasmCoreEngine.create();
    const cfcEngine = new SplitCfcEngine();
    const store = new SqliteTupleStore({
      spaceDid: options?.spaceDid ?? "did:key:space:fabrichat",
      dbPath: options?.dbPath ?? ":memory:",
    });
    const managerBundle = compilePatternSource({
      file: "patterns/system/fabrichat/manager.tsx",
      sourceText: FABRICHAT_MANAGER_PATTERN_SOURCE,
      patternName: "FabriChatManager",
    });
    const roomBundle = compilePatternSource({
      file: "patterns/system/fabrichat/room.tsx",
      sourceText: FABRICHAT_ROOM_PATTERN_SOURCE,
      patternName: "FabriChatRoom",
    });
    return new CompiledFabriChatWorkspace(
      store,
      cfcEngine,
      wasmEngine,
      options?.profiles,
      managerBundle,
      roomBundle,
    );
  }

  //
  // Instance members
  //

  /** Compiled `PlanBundle` for `FABRICHAT_MANAGER_PATTERN_SOURCE`. */
  get managerPlanBundle(): PlanBundle {
    return this.#managerBundle;
  }

  /** Compiled `PlanBundle` for `FABRICHAT_ROOM_PATTERN_SOURCE`. */
  get roomPlanBundle(): PlanBundle {
    return this.#roomBundle;
  }

  /** Backing `SqliteTupleStore`. */
  get tupleStore(): SqliteTupleStore {
    return this.#store;
  }

  /** Backing `SplitCfcEngine` storing `authored-by` and `Confidential` labels. */
  get cfcEngine(): SplitCfcEngine {
    return this.#cfcEngine;
  }

  /** Releases SQLite resources cleanly. */
  close(): void {
    this.#store.close();
  }

  /** Verifies emitted SSA kernels and `MSG_EXTRACT_MENTION_FN` via `.wasm`. */
  verifyCompiledFunctions(): boolean {
    const fns = [
      MSG_EXTRACT_MENTION_FN,
      ...this.#managerBundle.functions,
      ...this.#roomBundle.functions,
    ];
    for (const fn of fns) {
      if (!this.#wasmEngine.verifyFunction(fn).ok) return false;
    }
    return true;
  }

  /**
   * Reads the kernel `authored-by` integrity atom directly from the stored
   * `SentMessage` tuple in `SplitCfcEngine.integTable`.
   */
  authoredPrincipalOfMessage(messageId: string): string | undefined {
    const tuple = this.#store.getTuple(
      MSG_REL_ID,
      normalizeEntityId(messageId),
    );
    if (!tuple) return undefined;
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      tuple.header.derivedIntegId,
      "authored-by",
    );
  }

  /**
   * Reads the kernel `authored-by` integrity atom directly from a stored
   * `SentReaction` statement in `SplitCfcEngine.integTable`.
   */
  authoredPrincipalOfReaction(reactionEntityId: string): string | undefined {
    const normalized = normalizeEntityId(reactionEntityId);
    const meta = this.#reactionsById.get(normalized);
    if (meta !== undefined) {
      const pk =
        `${meta.subjectHandleId}\0${meta.targetHandleId}\0${meta.issuerDid}\0${meta.statementId}`;
      const tuple = this.#store.getTuple(REACTION_REL_ID, pk);
      const integId = tuple?.header.derivedIntegId ?? meta.integId;
      return readPrincipalClaimFromInteg(
        this.#cfcEngine.integTable,
        integId,
        "authored-by",
      );
    }
    for (const tuple of this.#store.scanRelation(REACTION_REL_ID)) {
      if (
        slotStr(tuple, 3) === normalized || slotStr(tuple, 0) === normalized
      ) {
        return readPrincipalClaimFromInteg(
          this.#cfcEngine.integTable,
          tuple.header.derivedIntegId,
          "authored-by",
        );
      }
    }
    return undefined;
  }

  /** Reads the immutable `StoredAbout` record written once at room creation. */
  getRoomAbout(roomRef: string): StoredRoomAbout | undefined {
    const roomId = this.#resolveRoomId(roomRef);
    const tuple = this.#store.getTuple(ROOM_ABOUT_REL_ID, roomId);
    if (!tuple) return undefined;
    const authoredPrincipal = readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      tuple.header.derivedIntegId,
      "authored-by",
    );
    return {
      roomId: slotStr(tuple, 0),
      spaceDid: slotStr(tuple, 1),
      kind: toRoomKind(slotStr(tuple, 2)),
      joinable: slotBool(tuple, 3),
      ownersMayObliterate: slotBool(tuple, 4),
      authoredPrincipal,
    };
  }

  /**
   * Sets a principal's explicit per-room `SpaceAccess` role
   * (`"OWNER" | "WRITE" | "READ" | "NONE"`) on `SpaceSecurityPlane`.
   */
  setRoomAccess(
    roomRef: string,
    principalDid: string,
    level: RoomAccessLevel,
  ): RoomAccessLevel {
    const rt = this.#requireRoomTuple(roomRef);
    const roomId = slotStr(rt, 0);
    const key = `${roomId}:${principalDid}`;
    this.#explicitRoomAccess.set(key, level);

    this.#securityPlane.revokeAcl(principalDid, `room-owner:${roomId}`);
    this.#securityPlane.revokeAcl(principalDid, `room-write:${roomId}`);
    this.#securityPlane.revokeAcl(principalDid, `room-read:${roomId}`);
    this.#securityPlane.revokeAcl(principalDid, `room-member:${roomId}`);

    if (level === "OWNER") {
      this.#securityPlane.grantAcl(principalDid, `room-owner:${roomId}`);
      this.#securityPlane.grantAcl(principalDid, `room-write:${roomId}`);
      this.#securityPlane.grantAcl(principalDid, `room-read:${roomId}`);
      this.#securityPlane.grantAcl(principalDid, `room-member:${roomId}`);
    } else if (level === "WRITE") {
      this.#securityPlane.grantAcl(principalDid, `room-write:${roomId}`);
      this.#securityPlane.grantAcl(principalDid, `room-read:${roomId}`);
      this.#securityPlane.grantAcl(principalDid, `room-member:${roomId}`);
    } else if (level === "READ") {
      this.#securityPlane.grantAcl(principalDid, `room-read:${roomId}`);
      this.#securityPlane.grantAcl(principalDid, `room-member:${roomId}`);
    }

    const existingMembers = parseStringArray(slotStr(rt, 7));
    if (level === "NONE") {
      const filtered = existingMembers.filter((m) => m !== principalDid);
      if (filtered.length !== existingMembers.length) {
        this.#writeRoomTuple({
          id: roomId,
          slug: slotStr(rt, 1),
          title: slotStr(rt, 2),
          kind: toRoomKind(slotStr(rt, 3)),
          joinable: slotBool(rt, 4),
          requiresTeamEng: slotBool(rt, 5),
          ownerDid: slotStr(rt, 6),
          memberDids: filtered,
          createdAt: slotStr(rt, 8),
          actorDid: slotStr(rt, 6),
        });
      }
    } else if (!existingMembers.includes(principalDid)) {
      this.#writeRoomTuple({
        id: roomId,
        slug: slotStr(rt, 1),
        title: slotStr(rt, 2),
        kind: toRoomKind(slotStr(rt, 3)),
        joinable: slotBool(rt, 4),
        requiresTeamEng: slotBool(rt, 5),
        ownerDid: slotStr(rt, 6),
        memberDids: [...existingMembers, principalDid],
        createdAt: slotStr(rt, 8),
        actorDid: slotStr(rt, 6),
      });
    }
    return level;
  }

  /** Returns `principalDid`'s effective `SpaceAccess` role on `roomRef`. */
  getRoomAccess(roomRef: string, principalDid: string): RoomAccessLevel {
    const rt = this.#requireRoomTuple(roomRef);
    return this.#resolveRoomAccessFromTuple(rt, principalDid);
  }

  /**
   * Reads `targetCatalogOwnerDid ?? viewerPrincipal`'s `Confidential`
   * `FabriChatManager` room catalog, refusing cross-user reads via
   * `SplitCfcEngine.canFlowToBoundary` / `checkBoundary`.
   */
  readUserCatalog(
    viewerPrincipal: string,
    options?: { readonly targetCatalogOwnerDid?: string },
  ): readonly UserRoomCatalogRecord[] {
    const targetOwnerDid = options?.targetCatalogOwnerDid ?? viewerPrincipal;
    const ownerConfId = this.#cfcEngine.confInterner.intern([
      cfcAtom.user(targetOwnerDid),
    ]);
    const boundary = this.#cfcEngine.createDisplayBoundaryProfile(
      viewerPrincipal,
    );
    const actorContext = makeChatActorContext(viewerPrincipal, this.#clockSec);
    const partitionCheck = this.#cfcEngine.checkBoundary({
      exchangedConfId: ownerConfId,
      derivedIntegId: EMPTY_INTEG_ID,
      boundary,
      actorContext,
    });
    if (!partitionCheck.permitted) {
      throw new Error(
        `CFC_BOUNDARY_REFUSED: FabriChatManager catalog for ${targetOwnerDid} is Confidential and cannot flow to ${viewerPrincipal}`,
      );
    }

    const rows = this.#store.scanRelation(USER_CATALOG_REL_ID, {
      includeUserPartitionDid: targetOwnerDid,
    });
    const out: UserRoomCatalogRecord[] = [];
    for (const row of rows) {
      if (slotStr(row, 1) !== targetOwnerDid) continue;
      const check = this.#cfcEngine.checkBoundary({
        exchangedConfId: row.header.derivedConfId,
        derivedIntegId: row.header.derivedIntegId,
        boundary,
        actorContext,
      });
      if (!check.permitted) {
        throw new Error(
          `CFC_BOUNDARY_REFUSED: catalog row ${row.primaryKey} cannot flow to ${viewerPrincipal}`,
        );
      }
      const roomId = slotStr(row, 2);
      const roomCap = slotCap(row, 3) ??
        makeEntityCapRef({
          spaceDid: roomSpaceDidFor(roomId),
          entityId: roomId,
        });
      const lastTitle = slotStr(row, 5);
      out.push({
        ownerDid: targetOwnerDid,
        roomId,
        roomCap,
        state: toCatalogState(slotStr(row, 4)),
        ...(lastTitle.length > 0 ? { lastTitle } : {}),
      });
    }
    return out;
  }

  /** Lists rooms visible to `viewerPrincipal` from `FabriChatManager`. */
  listRooms(
    viewerPrincipal: string,
    stateFilter?: "saved" | "archived",
  ): readonly ChatRoomSummary[] {
    const out: ChatRoomSummary[] = [];
    for (const rt of this.#store.scanRelation(ROOM_REL_ID)) {
      const access = this.#resolveRoomAccessFromTuple(rt, viewerPrincipal);
      if (access === "NONE") continue;
      const id = slotStr(rt, 0);
      const catalogState =
        this.#catalogStates.get(`${viewerPrincipal}:${id}`) ??
          "saved";
      if (stateFilter && catalogState !== stateFilter) continue;
      out.push(this.#buildRoomSummary(rt, catalogState));
    }
    return out;
  }

  /** Updates per-user `Confidential` saved/archived catalog status for a room. */
  setRoomArchiveState(input: {
    readonly viewerPrincipal: string;
    readonly roomId: string;
    readonly state: "saved" | "archived";
  }): void {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    this.#writeUserCatalogTuple({
      ownerDid: input.viewerPrincipal,
      roomId,
      state: input.state,
      lastTitle: slotStr(rt, 2),
      actorDid: input.viewerPrincipal,
    });
  }

  /**
   * Creates a standalone group room (`CHAT_START_SURFACE` / `CHAT_START_ACTION`),
   * writes immutable `StoredAbout` stamped `authored-by(creatorPrincipal)`, and
   * delivers invites via `ShareInbox`.
   */
  startGroupRoom(input: {
    readonly creatorPrincipal: string;
    readonly title: string;
    readonly memberPrincipals?: readonly string[];
    readonly joinable?: boolean;
    readonly requiresTeamEng?: boolean;
    readonly ownersMayObliterate?: boolean;
    readonly slug?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatRoomSummary {
    const clean = input.title.trim();
    if (clean.length === 0) {
      throw new Error("Group room title cannot be empty");
    }
    this.#verifyReviewedChatGesture({
      actorDid: input.creatorPrincipal,
      planHash: this.#managerBundle.planHash,
      expectedSurfaceId: CHAT_START_SURFACE,
      expectedActionId: CHAT_START_ACTION,
      override: input.gesture,
    });

    const members = Array.from(
      new Set([input.creatorPrincipal, ...(input.memberPrincipals ?? [])]),
    );
    const id = mintEntityId(
      this.#wasmEngine,
      this.#store.spaceDid,
      "room:group",
      this.#roomMintSeq++,
    );
    const slug = input.slug ??
      clean.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
    const joinable = input.joinable ?? false;
    const ownersMayOblit = ownersMayObliterateIn(
      "group",
      input.ownersMayObliterate,
    );
    const createdAt = new Date(this.#clockSec++ * 1000).toISOString();

    this.#writeRoomAboutOnce({
      roomId: id,
      kind: "group",
      joinable,
      ownersMayObliterate: ownersMayOblit,
      actorDid: input.creatorPrincipal,
    });
    this.#writeRoomTuple({
      id,
      slug,
      title: clean,
      kind: "group",
      joinable,
      requiresTeamEng: input.requiresTeamEng ?? false,
      ownerDid: input.creatorPrincipal,
      memberDids: members,
      createdAt,
      actorDid: input.creatorPrincipal,
    });
    this.setRoomAccess(id, input.creatorPrincipal, "OWNER");
    this.#writeUserCatalogTuple({
      ownerDid: input.creatorPrincipal,
      roomId: id,
      state: "saved",
      lastTitle: clean,
      actorDid: input.creatorPrincipal,
    });

    for (const m of members) {
      if (m !== input.creatorPrincipal) {
        this.setRoomAccess(id, m, "WRITE");
        this.#writeUserCatalogTuple({
          ownerDid: m,
          roomId: id,
          state: "saved",
          lastTitle: clean,
          actorDid: input.creatorPrincipal,
        });
        if (this.#profiles) {
          this.#profiles.deliverOffer({
            actorPrincipalDid: input.creatorPrincipal,
            fromPrincipalDid: input.creatorPrincipal,
            toPrincipalDid: m,
            kind: "fabrichat-room-offer",
            title: `Invite to ${clean}`,
            resourceId: id,
            roomId: id,
          });
        }
      }
    }
    return this.listRooms(input.creatorPrincipal).find((r) => r.id === id)!;
  }

  /**
   * Opens or reuses a deduplicated 1:1 `"direct"` room between two principals
   * (`CHAT_START_SURFACE` / `CHAT_START_ACTION`), granting `"OWNER"` to both
   * participants while fixing `ownersMayObliterateIn("direct") === false`.
   */
  openDirect(input: {
    readonly viewerPrincipal: string;
    readonly counterpartPrincipal: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatRoomSummary {
    if (input.viewerPrincipal === input.counterpartPrincipal) {
      throw new Error("Cannot start a 1:1 DM with yourself");
    }
    this.#verifyReviewedChatGesture({
      actorDid: input.viewerPrincipal,
      planHash: this.#managerBundle.planHash,
      expectedSurfaceId: CHAT_START_SURFACE,
      expectedActionId: CHAT_START_ACTION,
      override: input.gesture,
    });

    const pair = [input.viewerPrincipal, input.counterpartPrincipal].sort();
    for (const rt of this.#store.scanRelation(ROOM_REL_ID)) {
      if (slotStr(rt, 3) !== "direct") continue;
      const members = parseStringArray(slotStr(rt, 7)).slice().sort();
      if (
        members.length === 2 &&
        members[0] === pair[0] &&
        members[1] === pair[1]
      ) {
        const roomId = slotStr(rt, 0);
        return this.listRooms(input.viewerPrincipal).find((r) =>
          r.id === roomId
        )!;
      }
    }

    const nameA = this.#profiles?.profileFace(input.viewerPrincipal)?.name ??
      input.viewerPrincipal;
    const nameB =
      this.#profiles?.profileFace(input.counterpartPrincipal)?.name ??
        input.counterpartPrincipal;
    const id = mintEntityId(
      this.#wasmEngine,
      this.#store.spaceDid,
      "room:direct",
      this.#roomMintSeq++,
    );
    const title = `DM: ${nameA} ↔ ${nameB}`;
    const createdAt = new Date(this.#clockSec++ * 1000).toISOString();

    this.#writeRoomAboutOnce({
      roomId: id,
      kind: "direct",
      joinable: false,
      ownersMayObliterate: ownersMayObliterateIn("direct"),
      actorDid: input.viewerPrincipal,
    });
    this.#writeRoomTuple({
      id,
      slug: `dm-${pair[0].slice(-6)}-${pair[1].slice(-6)}`,
      title,
      kind: "direct",
      joinable: false,
      requiresTeamEng: false,
      ownerDid: input.viewerPrincipal,
      memberDids: pair,
      createdAt,
      actorDid: input.viewerPrincipal,
    });
    for (const m of pair) {
      this.setRoomAccess(id, m, "OWNER");
      this.#writeUserCatalogTuple({
        ownerDid: m,
        roomId: id,
        state: "saved",
        lastTitle: title,
        actorDid: input.viewerPrincipal,
      });
    }
    if (this.#profiles) {
      this.#profiles.deliverOffer({
        actorPrincipalDid: input.viewerPrincipal,
        fromPrincipalDid: input.viewerPrincipal,
        toPrincipalDid: input.counterpartPrincipal,
        kind: "fabrichat-room-offer",
        title,
        resourceId: id,
        roomId: id,
      });
    }
    return this.listRooms(input.viewerPrincipal).find((r) => r.id === id)!;
  }

  /** Accepts an inbox room offer in `ProfileHome` and joins `FabriChatRoom`. */
  acceptRoomOffer(input: {
    readonly viewerPrincipal: string;
    readonly offerId: string;
  }): ChatRoomSummary {
    if (!this.#profiles) {
      throw new Error("ProfileWorkspace is required to accept room offers");
    }
    const offer = this.#profiles.acceptOffer(
      input.viewerPrincipal,
      input.offerId,
    );
    const roomId = this.#resolveRoomId(offer.roomId ?? offer.resourceId);
    const rt = this.#requireRoomTuple(roomId);
    const kind = toRoomKind(slotStr(rt, 3));
    const currentAccess = this.#explicitRoomAccess.get(
      `${roomId}:${input.viewerPrincipal}`,
    );
    const targetAccess: RoomAccessLevel = currentAccess &&
        currentAccess !== "NONE"
      ? currentAccess
      : kind === "direct"
      ? "OWNER"
      : "WRITE";
    this.setRoomAccess(roomId, input.viewerPrincipal, targetAccess);
    this.#writeUserCatalogTuple({
      ownerDid: input.viewerPrincipal,
      roomId,
      state: "saved",
      lastTitle: slotStr(rt, 2),
      actorDid: input.viewerPrincipal,
    });
    return this.listRooms(input.viewerPrincipal).find((r) => r.id === roomId)!;
  }

  /**
   * Reviewed `<TrustedSurface>` owner verb (`CHAT_ADD_MEMBER_SURFACE` /
   * `CHAT_ADD_MEMBER_ACTION`) refusing `"direct"` rooms and non-owners, and
   * delivering a `ShareInbox` invitation on group rooms.
   */
  addMember(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly targetPrincipal: string;
    readonly accessLevel?: "OWNER" | "WRITE" | "READ";
    readonly gesture?: TrustedChatGestureOverride;
  }): { readonly ok: true; readonly verifyLatencyUs: number } {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const kind = toRoomKind(slotStr(rt, 3));
    if (kind === "direct") {
      throw new Error("Direct chats have a fixed pair of participants.");
    }
    const actorAccess = this.#resolveRoomAccessFromTuple(
      rt,
      input.actorPrincipal,
    );
    if (actorAccess !== "OWNER") {
      throw new Error(
        `Only an owner of ${roomId} can add members`,
      );
    }

    const verifyLatencyUs = this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_ADD_MEMBER_SURFACE,
      expectedActionId: CHAT_ADD_MEMBER_ACTION,
      requiredRole: `room-owner:${roomId}`,
      userInputValues: { targetPrincipal: input.targetPrincipal },
      override: input.gesture,
    });

    this.setRoomAccess(
      roomId,
      input.targetPrincipal,
      input.accessLevel ?? "WRITE",
    );
    this.#writeUserCatalogTuple({
      ownerDid: input.targetPrincipal,
      roomId,
      state: "saved",
      lastTitle: slotStr(rt, 2),
      actorDid: input.actorPrincipal,
    });

    if (this.#profiles) {
      this.#profiles.deliverOffer({
        actorPrincipalDid: input.actorPrincipal,
        fromPrincipalDid: input.actorPrincipal,
        toPrincipalDid: input.targetPrincipal,
        kind: "fabrichat-room-offer",
        title: `Invited to ${slotStr(rt, 2)}`,
        resourceId: roomId,
        roomId,
      });
    }
    return { ok: true, verifyLatencyUs };
  }

  /** Allows a viewer to join a `joinable` group room directly. */
  joinRoomByLink(input: {
    readonly viewerPrincipal: string;
    readonly roomId: string;
  }): ChatRoomSummary {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    if (!slotBool(rt, 4) || slotStr(rt, 3) === "direct") {
      throw new Error(`Room ${roomId} is invite-only`);
    }
    if (slotBool(rt, 5) && !this.#hasTeamEng(input.viewerPrincipal)) {
      throw new Error(`Room ${roomId} requires TeamEng clearance`);
    }
    this.setRoomAccess(roomId, input.viewerPrincipal, "WRITE");
    this.#writeUserCatalogTuple({
      ownerDid: input.viewerPrincipal,
      roomId,
      state: "saved",
      lastTitle: slotStr(rt, 2),
      actorDid: input.viewerPrincipal,
    });
    return this.listRooms(input.viewerPrincipal).find((r) => r.id === roomId)!;
  }

  /**
   * Sends a message (`CHAT_SEND_SURFACE` / `CHAT_SEND_ACTION`) with an opaque
   * `of:fid1:...` entity ID, kernel `authored-by(senderPrincipal)` integrity
   * atom, verified `represents-principal` profile handle, and `checkedReply`
   * flat-thread / cross-space confinement.
   */
  sendMessage(
    input: {
      readonly senderPrincipal: string;
      readonly roomId: string;
      readonly body: string;
      readonly selectedProfileId?: string;
      readonly attachments?: readonly string[];
      readonly replyToMessageId?: string;
      readonly replyToMessageCap?: CapabilityRef;
      readonly threadRootId?: string;
      readonly threadRootCap?: CapabilityRef;
      readonly threadTitle?: string;
      readonly alsoToMain?: boolean;
      readonly gesture?: TrustedChatGestureOverride;
    },
    counters?: WorkCounters,
  ): ChatMessageRecord {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    this.#assertRoomWriteAccess(rt, input.senderPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.senderPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_SEND_SURFACE,
      expectedActionId: CHAT_SEND_ACTION,
      override: input.gesture,
    });

    const authorProfile = this.#resolveVerifiedProfileHandle(
      input.senderPrincipal,
      input.selectedProfileId,
    );

    const clean = input.body.trim();
    if (clean.length === 0 && (input.attachments?.length ?? 0) === 0) {
      throw new Error("A message needs some text or an attachment.");
    }

    const replyTo = this.#checkedReply({
      roomId,
      roomSpaceDid,
      replyToMessageId: input.replyToMessageId,
      replyToMessageCap: input.replyToMessageCap,
      threadRootId: input.threadRootId,
      threadRootCap: input.threadRootCap,
      alsoToMain: input.alsoToMain,
    });

    if (input.threadTitle !== undefined) {
      if (replyTo?.thread === undefined || replyTo.threadCap === undefined) {
        throw new Error("Only a send in a thread can give the thread a title.");
      }
      const cleanThreadTitle = input.threadTitle.trim();
      if (cleanThreadTitle.length === 0) {
        throw new Error("A thread's title needs some text.");
      }
      const threadKey = `${roomId}:${replyTo.thread}`;
      if (this.#threadTitles.has(threadKey)) {
        throw new Error(
          "This thread has a title already; rename it instead.",
        );
      }
    }

    const vmOut = this.#wasmEngine.executeFunction({
      func: MSG_EXTRACT_MENTION_FN,
      eventId: `ev-chat-send-${this.#eventSeq}`,
      commitSeq: this.#store.headSeq() + 1,
      args: [{ confId: PUBLIC_CONF_ID, integId: EMPTY_INTEG_ID, value: clean }],
    });
    if (!vmOut.ok) {
      throw new Error(vmOut.fault?.message ?? "WASM mention extract failed");
    }

    const id = mintEntityId(
      this.#wasmEngine,
      roomSpaceDid,
      "message",
      this.#msgMintSeq++,
    );
    const sentAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;
    this.#clockSec += 1;

    const topicMentions: string[] = [];
    const firstMention = vmOut.returnValue?.value;
    if (typeof firstMention === "string" && firstMention.length > 0) {
      topicMentions.push(firstMention.slice(1));
    }

    if (input.threadTitle !== undefined && replyTo?.threadCap !== undefined) {
      this.#writeThreadInfoTuple({
        roomId,
        rootCap: replyTo.threadCap,
        title: input.threadTitle.trim(),
        actorDid: input.senderPrincipal,
      });
    }

    const record: ChatMessageRecord = {
      id,
      entityId: id,
      roomId,
      roomSpaceDid,
      cellCap: messageCapRef(roomSpaceDid, id),
      authorProfile,
      body: clean,
      attachments: input.attachments ? [...input.attachments] : [],
      sentAtNsec,
      ...(replyTo !== undefined ? { replyTo } : {}),
      topicMentions,
    };
    this.#writeMessageTuple(record, input.senderPrincipal, counters);
    return record;
  }

  /**
   * Author-only edit verb (`CHAT_EDIT_SURFACE` / `CHAT_EDIT_ACTION`), checking
   * the stored tuple's kernel `authored-by` integrity atom rather than
   * `record.authorProfile` and refusing deleted/removed messages.
   */
  editMessage(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly selectedProfileId?: string;
    readonly newBody: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatMessageRecord {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_EDIT_SURFACE,
      expectedActionId: CHAT_EDIT_ACTION,
      override: input.gesture,
    });

    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }

    const existing = this.#requireMessageInRoom(
      roomId,
      roomSpaceDid,
      input.messageId,
      input.targetCap,
    );
    if (existing.body === undefined) {
      throw new Error("That message was deleted.");
    }
    const kernelAuthor = this.authoredPrincipalOfMessage(existing.id);
    if (kernelAuthor !== input.actorPrincipal) {
      throw new Error("Only its author can edit a message.");
    }

    const clean = input.newBody.trim();
    if (clean.length === 0) {
      throw new Error("A message needs some text.");
    }
    const editedAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;
    const updated: ChatMessageRecord = {
      ...existing,
      body: clean,
      editedAtNsec,
    };
    this.#writeMessageTuple(updated, input.actorPrincipal);
    return updated;
  }

  /**
   * Author-only soft-delete verb (`CHAT_DELETE_SURFACE` / `CHAT_DELETE_ACTION`,
   * `leaveTombstone(keepsAuthor: true)`): clears `body`, `attachments`, and
   * `reactions`, sets `editedAtNsec`, and preserves `authorProfile`,
   * `sentAtNsec`, `replyTo`, and `authored-by`.
   */
  deleteMessage(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatMessageRecord {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_DELETE_SURFACE,
      expectedActionId: CHAT_DELETE_ACTION,
      override: input.gesture,
    });

    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }

    const existing = this.#requireMessageInRoom(
      roomId,
      roomSpaceDid,
      input.messageId,
      input.targetCap,
    );
    if (existing.body === undefined) {
      throw new Error("That message was deleted.");
    }
    const kernelAuthor = this.authoredPrincipalOfMessage(existing.id);
    if (kernelAuthor !== input.actorPrincipal) {
      throw new Error("Only its author can delete a message.");
    }

    this.#retractAllReactionsOnMessage(existing.id);
    const editedAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;
    const updated: ChatMessageRecord = {
      ...existing,
      body: undefined,
      attachments: [],
      editedAtNsec,
    };
    this.#writeMessageTuple(updated, input.actorPrincipal);
    return updated;
  }

  /**
   * Obliteration verb (`CHAT_OBLITERATE_SURFACE` / `CHAT_OBLITERATE_ACTION`,
   * `leaveTombstone(keepsAuthor: false)`):
   * - In `"direct"` rooms (`ownersMayObliterate === false`): only the message's
   *   kernel `authored-by` principal may obliterate it.
   * - In `"group"` rooms (`ownersMayObliterate === true`): only a room
   *   `"OWNER"` may obliterate an authored message (live or soft-deleted).
   * Clears `authorProfile`, `body`, `attachments`, and `reactions`, sets
   * `editedAtNsec`, preserves `sentAtNsec` and `replyTo`, and re-stamps the
   * tuple's kernel `authored-by` integrity atom to the obliterating actor.
   */
  obliterateMessage(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatMessageRecord {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    const kind = toRoomKind(slotStr(rt, 3));
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_OBLITERATE_SURFACE,
      expectedActionId: CHAT_OBLITERATE_ACTION,
      override: input.gesture,
    });

    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }

    const existing = this.#requireMessageInRoom(
      roomId,
      roomSpaceDid,
      input.messageId,
      input.targetCap,
    );
    if (existing.authorProfile === undefined) {
      throw new Error("That message was already removed.");
    }

    const access = this.#resolveRoomAccessFromTuple(rt, input.actorPrincipal);
    const isOwner = access === "OWNER";
    const about = this.getRoomAbout(roomId);
    const ownersMayOblit = about?.ownersMayObliterate ??
      ownersMayObliterateIn(kind);
    const kernelAuthor = this.authoredPrincipalOfMessage(existing.id);
    const isAuthor = kernelAuthor === input.actorPrincipal;

    const allowed = (isOwner && ownersMayOblit) ||
      (kind === "direct" && isAuthor);
    if (!allowed) {
      throw new Error(
        kind === "direct"
          ? "Only its author can remove a message in this chat."
          : "Only an owner of this chat can remove a message.",
      );
    }

    this.#retractAllReactionsOnMessage(existing.id);
    const editedAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;
    const updated: ChatMessageRecord = {
      ...existing,
      authorProfile: undefined,
      body: undefined,
      attachments: [],
      editedAtNsec,
    };
    this.#writeMessageTuple(updated, input.actorPrincipal);
    return updated;
  }

  /**
   * Adds a stand-off reaction (`CHAT_REACT_SURFACE` / `CHAT_REACT_ACTION`) with
   * its own opaque `of:fid1:...` entity ID, single-emoji validation, live
   * message check, cross-space target confinement, and kernel `authored-by`.
   */
  sendReaction(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly emoji: string;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): SentReactionRecord {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_REACT_SURFACE,
      expectedActionId: CHAT_REACT_ACTION,
      override: input.gesture,
    });

    if (!isSingleEmoji(input.emoji)) {
      throw new Error("A reaction is a single emoji.");
    }

    const authorProfile = this.#resolveVerifiedProfileHandle(
      input.actorPrincipal,
      input.selectedProfileId,
    );

    const targetMsg = this.#requireMessageInRoom(
      roomId,
      roomSpaceDid,
      input.messageId,
      input.targetCap,
    );
    if (targetMsg.body === undefined) {
      throw new Error("That message was deleted.");
    }

    const statementId = mintEntityId(
      this.#wasmEngine,
      roomSpaceDid,
      `reaction:${targetMsg.id}:${input.actorPrincipal}:${input.emoji}`,
      this.#reactionMintSeq++,
    );
    const reactionCap = makeEntityCapRef({
      spaceDid: roomSpaceDid,
      entityId: statementId,
      right: "read",
    });
    const targetCap = targetMsg.cellCap;
    const sentAt = this.#nsecClock;
    this.#nsecClock += 1_000_000n;
    const authoredIntegId = this.#internAuthoredBy(input.actorPrincipal);
    const actorContext = makeChatActorContext(
      input.actorPrincipal,
      this.#clockSec++,
    );

    const payload: ChatReaction = {
      id: statementId,
      emoji: input.emoji,
      reactorDid: input.actorPrincipal,
      authorProfile,
      sentAt,
    };
    this.#universe.commitStatement({
      universeId: FABRICHAT_UNIVERSE_ID,
      relationId: REACTION_REL_ID,
      subject: reactionCap,
      target: targetCap,
      issuerDid: input.actorPrincipal,
      statementId,
      payload: JSON.stringify(
        payload,
        (_k, v) => (typeof v === "bigint" ? v.toString() : v),
      ),
      payloadConfId: PUBLIC_CONF_ID,
      payloadIntegId: authoredIntegId,
      actorContext,
      writerPlanHash: this.#roomBundle.planHash,
    });

    const meta: StoredReactionMeta = {
      statementId,
      roomId,
      roomSpaceDid,
      messageId: targetMsg.id,
      emoji: input.emoji,
      issuerDid: input.actorPrincipal,
      subjectHandleId: reactionCap.handleId,
      targetHandleId: targetCap.handleId,
      integId: authoredIntegId,
    };
    this.#reactionsById.set(statementId, meta);
    let set = this.#reactionIdsByMessageId.get(targetMsg.id);
    if (!set) {
      set = new Set<string>();
      this.#reactionIdsByMessageId.set(targetMsg.id, set);
    }
    set.add(statementId);

    return {
      id: statementId,
      cellCap: reactionCap,
      targetCap,
      emoji: input.emoji,
      reactorDid: input.actorPrincipal,
      authorProfile,
      sentAt,
    };
  }

  /**
   * Removes a stand-off reaction (`CHAT_REACT_SURFACE` / `CHAT_UNREACT_ACTION`),
   * checking the stored reaction's kernel `authored-by` integrity atom rather
   * than `authorProfile`.
   */
  deleteReaction(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly reactionId: string;
    readonly reactionCap?: CapabilityRef;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): boolean {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_REACT_SURFACE,
      expectedActionId: CHAT_UNREACT_ACTION,
      override: input.gesture,
    });

    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }

    if (
      input.reactionCap !== undefined &&
      input.reactionCap.targetSpaceDid !== roomSpaceDid
    ) {
      throw new Error("That reaction isn't in this chat.");
    }

    const normalizedId = normalizeEntityId(input.reactionId);
    const meta = this.#reactionsById.get(normalizedId);
    if (!meta || meta.roomSpaceDid !== roomSpaceDid) {
      throw new Error("That reaction isn't in this chat.");
    }
    const kernelAuthor = this.authoredPrincipalOfReaction(normalizedId);
    if (kernelAuthor !== input.actorPrincipal) {
      throw new Error("Only the person who reacted can remove a reaction.");
    }

    const actorContext = makeChatActorContext(
      input.actorPrincipal,
      this.#clockSec++,
    );
    const retractRes = this.#universe.retractStatement({
      universeId: FABRICHAT_UNIVERSE_ID,
      relationId: REACTION_REL_ID,
      subjectHandleId: meta.subjectHandleId,
      targetHandleId: meta.targetHandleId,
      issuerDid: meta.issuerDid,
      statementId: meta.statementId,
      actorContext,
    });
    const didRetract = retractRes.permitted && retractRes.retracted;
    if (didRetract) {
      this.#reactionsById.delete(normalizedId);
      this.#reactionIdsByMessageId.get(meta.messageId)?.delete(normalizedId);
    }
    return didRetract;
  }

  /**
   * Toggles a single-emoji reaction on `messageId` via `sendReaction()` or
   * `deleteReaction()`.
   */
  toggleReaction(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly emoji: string;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): { readonly active: boolean; readonly reactionId?: string } {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    if (!isSingleEmoji(input.emoji)) {
      throw new Error("A reaction is a single emoji.");
    }

    const targetMsg = this.#requireMessageInRoom(
      roomId,
      roomSpaceDid,
      input.messageId,
      input.targetCap,
    );
    if (targetMsg.body === undefined) {
      throw new Error("That message was deleted.");
    }

    const ids = this.#reactionIdsByMessageId.get(targetMsg.id);
    let existingMineId: string | undefined;
    if (ids) {
      for (const id of ids) {
        const meta = this.#reactionsById.get(id);
        if (
          meta &&
          meta.emoji === input.emoji &&
          this.authoredPrincipalOfReaction(id) === input.actorPrincipal
        ) {
          existingMineId = id;
          break;
        }
      }
    }

    if (existingMineId !== undefined) {
      this.deleteReaction({
        actorPrincipal: input.actorPrincipal,
        roomId,
        reactionId: existingMineId,
        selectedProfileId: input.selectedProfileId,
        gesture: input.gesture,
      });
      return { active: false, reactionId: existingMineId };
    }

    const created = this.sendReaction({
      actorPrincipal: input.actorPrincipal,
      roomId,
      messageId: targetMsg.id,
      targetCap: input.targetCap,
      emoji: input.emoji,
      selectedProfileId: input.selectedProfileId,
      gesture: input.gesture,
    });
    return { active: true, reactionId: created.id };
  }

  /**
   * Retitles a room (`CHAT_RETITLE_SURFACE` / `CHAT_RETITLE_ACTION`), stamping
   * `authored-by(actorPrincipal)` and updating `Confidential` catalog state.
   */
  setRoomTitle(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly title: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatRoomSummary {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_RETITLE_SURFACE,
      expectedActionId: CHAT_RETITLE_ACTION,
      override: input.gesture,
    });

    const clean = input.title.trim();
    if (clean.length === 0) {
      throw new Error("Room title cannot be empty");
    }
    this.#writeRoomTuple({
      id: roomId,
      slug: slotStr(rt, 1),
      title: clean,
      kind: toRoomKind(slotStr(rt, 3)),
      joinable: slotBool(rt, 4),
      requiresTeamEng: slotBool(rt, 5),
      ownerDid: slotStr(rt, 6),
      memberDids: parseStringArray(slotStr(rt, 7)),
      createdAt: slotStr(rt, 8),
      actorDid: input.actorPrincipal,
    });
    this.#writeUserCatalogTuple({
      ownerDid: input.actorPrincipal,
      roomId,
      state: this.#catalogStates.get(`${input.actorPrincipal}:${roomId}`) ??
        "saved",
      lastTitle: clean,
      actorDid: input.actorPrincipal,
    });
    return this.listRooms(input.actorPrincipal).find((r) => r.id === roomId)!;
  }

  /**
   * Explicitly titles or renames a thread inside `roomId`
   * (`CHAT_RETITLE_SURFACE` / `CHAT_RETITLE_ACTION`), verifying cross-space
   * confinement and flat-thread root validity.
   */
  setThreadTitle(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly threadRootId?: string;
    readonly threadRootCap?: CapabilityRef;
    readonly title: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): string {
    const rt = this.#requireRoomTuple(input.roomId);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    this.#assertRoomWriteAccess(rt, input.actorPrincipal);

    this.#verifyReviewedChatGesture({
      actorDid: input.actorPrincipal,
      planHash: this.#roomBundle.planHash,
      expectedSurfaceId: CHAT_RETITLE_SURFACE,
      expectedActionId: CHAT_RETITLE_ACTION,
      override: input.gesture,
    });

    const root = this.#requireMessageInRoom(
      roomId,
      roomSpaceDid,
      input.threadRootId,
      input.threadRootCap,
    );
    if (root.replyTo?.thread !== undefined) {
      throw new Error("That message is in a thread, so it can't start one.");
    }
    const clean = input.title.trim();
    if (clean.length === 0) {
      throw new Error("A thread's title needs some text.");
    }
    this.#writeThreadInfoTuple({
      roomId,
      rootCap: root.cellCap,
      title: clean,
      actorDid: input.actorPrincipal,
    });
    return clean;
  }

  /**
   * Demonstrates that attempting to write a message or reaction tuple directly
   * without an endorsed `<TrustedSurface>` `planHash` and gesture attestation
   * fails closed.
   */
  attemptDirectUnreviewedTupleWrite(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly body: string;
    readonly unendorsedPlanHash?: string;
  }): {
    readonly permitted: false;
    readonly errorCode: string;
    readonly reason: string;
  } {
    try {
      this.sendMessage({
        senderPrincipal: input.actorPrincipal,
        roomId: input.roomId,
        body: input.body,
        gesture: input.unendorsedPlanHash !== undefined
          ? { planHash: input.unendorsedPlanHash }
          : { bypassTrustedSurface: true },
      });
    } catch (err) {
      return {
        permitted: false,
        errorCode: err instanceof Error ? err.name : "UnreviewedWriteError",
        reason: err instanceof Error ? err.message : String(err),
      };
    }
    throw new Error("Expected unreviewed tuple write to be rejected");
  }

  /**
   * Seeds `count` chronological room messages with opaque `of:fid1:...` IDs in
   * batched `commitGroup()` waves for `N = 100` vs `N = 10,000` benchmarks.
   */
  seedBulkMessages(
    roomRef: string,
    count: number,
    counters?: WorkCounters,
  ): number {
    const rt = this.#requireRoomTuple(roomRef);
    const roomId = slotStr(rt, 0);
    const roomSpaceDid = roomSpaceDidFor(roomId);
    if (count <= 0) return 0;
    const rawMembers = parseStringArray(slotStr(rt, 7));
    const authors = rawMembers.length > 0
      ? rawMembers
      : [ALICE_DID, BOB_DID, CHARLIE_DID];

    const integByAuthor = new Map<string, IntegRecordId>();
    for (const authorDid of authors) {
      integByAuthor.set(authorDid, this.#internAuthoredBy(authorDid));
    }

    const pendingDeltas: ZSetDelta[] = [];
    const stagedRecords: ChatMessageRecord[] = [];
    let syntheticSeq = this.#store.headSeq() + 1;

    for (let i = 0; i < count; i++) {
      const seqNum = this.#msgMintSeq++;
      const id = mintEntityId(
        this.#wasmEngine,
        roomSpaceDid,
        "message:bulk",
        seqNum,
      );
      const authorDid = authors[i % authors.length];
      const integId = integByAuthor.get(authorDid) ?? EMPTY_INTEG_ID;
      const sentAtNsec = this.#nsecClock;
      this.#nsecClock += 1_000_000n;
      const body = `Historical message #${seqNum}: relational window check`;
      const record: ChatMessageRecord = {
        id,
        entityId: id,
        roomId,
        roomSpaceDid,
        cellCap: messageCapRef(roomSpaceDid, id),
        authorProfile: authorDid,
        body,
        attachments: [],
        sentAtNsec,
        topicMentions: [],
      };
      const header = createRowLabelHeader({
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: integId,
        derivedConfId: PUBLIC_CONF_ID,
        derivedIntegId: integId,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      });
      const fullTuple = buildChatTuple({
        relationId: MSG_REL_ID,
        primaryKey: id,
        values: [
          id,
          roomId,
          authorDid,
          body,
          sentAtNsec,
          0n,
          "{}",
          "[]",
          "[]",
        ],
        seq: syntheticSeq++,
        confId: PUBLIC_CONF_ID,
        integId,
        header,
        writerPlanHash: this.#roomBundle.planHash,
        issuerDid: authorDid,
      });
      pendingDeltas.push({
        relationId: MSG_REL_ID,
        tuple: fullTuple,
        weight: 1,
      });
      stagedRecords.push(record);
    }

    const chunkSize = 512;
    const waves: CommitWaveInput[] = [];
    for (let offset = 0; offset < pendingDeltas.length; offset += chunkSize) {
      waves.push({
        eventId: `ev-chat-bulk-${this.#eventSeq++}`,
        actorDid: authors[0],
        timeSec: this.#clockSec++,
        partition: { kind: "space" },
        deltas: pendingDeltas.slice(offset, offset + chunkSize),
        stagedOutboxIntents: [],
      });
    }
    this.#store.commitGroup(waves, counters ?? createWorkCounters());
    for (const record of stagedRecords) {
      this.#indexMessageRecord(record);
    }
    return count;
  }

  /** Materializes the room view for `viewerPrincipal` with ACL & CFC checks. */
  getRoomView(
    roomRef: string,
    viewerPrincipal: string,
    options?: ChatRoomViewOptions,
  ): ChatRoomView {
    const rt = this.#requireRoomTuple(roomRef);
    const roomId = slotStr(rt, 0);
    const kind = toRoomKind(slotStr(rt, 3));
    const accessLevel = this.#resolveRoomAccessFromTuple(rt, viewerPrincipal);
    if (accessLevel === "NONE") {
      const requiresTeamEng = slotBool(rt, 5);
      return {
        status: "refused",
        reason: requiresTeamEng && !this.#hasTeamEng(viewerPrincipal)
          ? `Room ${roomId} requires TeamEng clearance`
          : `Principal ${viewerPrincipal} is not authorized to read ${roomId}`,
      };
    }

    const canSend = accessLevel === "OWNER" || accessLevel === "WRITE";
    const isViewerOwner = accessLevel === "OWNER";
    const about = this.getRoomAbout(roomId);
    const ownersMayOblit = about?.ownersMayObliterate ??
      ownersMayObliterateIn(kind);

    const memberDids = parseStringArray(slotStr(rt, 7));
    const roomMsgs = this.#messagesByRoomId.get(roomId) ?? [];
    const windowMsgs = options?.windowLimit !== undefined
      ? (() => {
        const limit = Math.max(0, Math.floor(options.windowLimit));
        return limit >= roomMsgs.length
          ? roomMsgs
          : roomMsgs.slice(roomMsgs.length - limit);
      })()
      : roomMsgs;

    const faceCache = new Map<string, ProfileFaceView | undefined>();
    const resolveFace = (
      profileIdOrDid: string,
    ): ProfileFaceView | undefined => {
      if (faceCache.has(profileIdOrDid)) return faceCache.get(profileIdOrDid);
      const face = this.#profiles?.profileFace(profileIdOrDid);
      faceCache.set(profileIdOrDid, face);
      return face;
    };

    const resolveOwnerDidOfProfile = (profileIdOrDid: string): string => {
      const owner = this.#profiles?.profileOwnerOf(profileIdOrDid);
      return owner ?? profileIdOrDid;
    };

    const participantSet = new Set<string>(memberDids);
    const authorCounts = this.#roomAuthorCounts.get(roomId);
    if (authorCounts) {
      for (const [profileRef, count] of authorCounts) {
        if (count > 0) {
          participantSet.add(resolveOwnerDidOfProfile(profileRef));
        }
      }
    }
    const peopleList: NamedPerson[] = [...participantSet].map((principal) => ({
      principal,
      name: resolveFace(principal)?.name ?? principal,
    }));
    const marks = sameNameMarks(peopleList);

    const participants: ChatParticipantView[] = peopleList.map((p) => {
      const face = resolveFace(p.principal);
      const pAccess = this.#resolveRoomAccessFromTuple(rt, p.principal);
      return {
        principalDid: p.principal,
        name: face?.name ?? p.principal,
        ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
        sameNameMark: marks[p.principal] ?? "",
        isOwner: pAccess === "OWNER",
        accessLevel: pAccess,
      };
    });

    const roomThreadStats = this.#threadStatsByRoomId.get(roomId);
    const actorContext = makeChatActorContext(viewerPrincipal, this.#clockSec);
    const boundary = this.#displayBoundaryFor(viewerPrincipal);

    const allMessages: ChatMessageView[] = windowMsgs.map((record) => {
      const authoredPrincipal = this.authoredPrincipalOfMessage(record.id);
      const authorProfileId = record.authorProfile;
      const authorFace = authorProfileId
        ? resolveFace(authorProfileId)
        : undefined;
      const authorOwnerDid = authorProfileId
        ? resolveOwnerDidOfProfile(authorProfileId)
        : undefined;
      const authorName = authorProfileId
        ? (authorFace?.name ?? authorOwnerDid ?? authorProfileId)
        : "Removed user";
      const displayBody = bodyText(record);
      const quotedRaw = record.replyTo?.quotes
        ? this.#findMessageInRoom(roomId, record.replyTo.quotes)
        : undefined;
      const quotedProfileId = quotedRaw?.authorProfile;
      const quotedAuthorName = quotedProfileId
        ? (resolveFace(quotedProfileId)?.name ??
          resolveOwnerDidOfProfile(quotedProfileId))
        : "Removed user";

      let reactions: readonly ChatReactionTally[] = [];
      if (record.body !== undefined) {
        const reactQuery = this.#universe.queryStatements({
          queryId: `fabrichat:reactions:${record.id}`,
          universeId: FABRICHAT_UNIVERSE_ID,
          relationId: REACTION_REL_ID,
          targetHandleId: record.cellCap.handleId,
          rowMode: "cleared",
          accept: { scope: "anySpaceMember" },
          actorContext,
          boundary,
        });
        const rawReacts: ChatReaction[] = [];
        if (reactQuery.status === "ok") {
          for (const item of reactQuery.items) {
            if (typeof item.value !== "string") continue;
            const parsed = parseReaction(item.value, "reaction-unknown");
            if (parsed) rawReacts.push(parsed);
          }
        }
        reactions = reactionTalliesOf(
          rawReacts,
          viewerPrincipal,
          (did, profileRef) => ({
            name: resolveFace(profileRef ?? did)?.name ?? did,
            mark: marks[did] ?? "",
          }),
        );
      }

      const explicitThreadTitle = this.#threadTitles.get(
        `${roomId}:${record.id}`,
      );
      const thread = record.replyTo?.thread;
      const ownThreadStats = roomThreadStats?.get(record.id);
      const inMain = record.replyTo === undefined ||
        record.replyTo.shownIn !== "thread";
      const place: ViewPlace = {
        inMain,
        replies: ownThreadStats?.count ?? 0,
        ...(ownThreadStats !== undefined
          ? { latestReplyAt: ownThreadStats.latestAt }
          : {}),
        ...(thread !== undefined ? { thread } : {}),
      };
      const computedThreadTitle = explicitThreadTitle ??
        (place.replies > 0 ? threadExcerpt(displayBody) : undefined);

      const messageRights = rightsOf({
        isAuthor: authoredPrincipal === viewerPrincipal,
        live: record.body !== undefined,
        hasAuthor: record.authorProfile !== undefined,
        kind,
        isOwner: isViewerOwner,
        ownersMayObliterate: ownersMayOblit,
        canSend,
      });

      return {
        record,
        authoredPrincipal,
        displayBody,
        authorName,
        ...(authorFace?.avatar !== undefined
          ? { authorAvatar: authorFace.avatar }
          : {}),
        authorSameNameMark: authorOwnerDid ? (marks[authorOwnerDid] ?? "") : "",
        messageRights,
        ...(quotedRaw !== undefined
          ? {
            quotedMessage: {
              id: quotedRaw.id,
              authorName: quotedAuthorName,
              displayBody: bodyText(quotedRaw),
            },
          }
          : {}),
        place,
        ...(computedThreadTitle !== undefined
          ? { threadTitle: computedThreadTitle }
          : {}),
        reactions,
      };
    });

    const mainMessages = allMessages.filter((m) => m.place.inMain);
    const threads: Record<string, ChatMessageView[]> = {};
    const threadTitles: Record<string, string> = {};
    for (const msg of allMessages) {
      const root = msg.place.thread;
      if (root) {
        if (!threads[root]) threads[root] = [];
        threads[root].push(msg);
      }
      if (msg.threadTitle) {
        threadTitles[msg.record.id] = msg.threadTitle;
      }
    }

    const catalogState =
      this.#catalogStates.get(`${viewerPrincipal}:${roomId}`) ??
        "saved";
    const room = this.#buildRoomSummary(rt, catalogState);

    return {
      status: "ok",
      room,
      accessLevel,
      canSend,
      participants,
      mainMessages,
      allMessages,
      threads,
      threadTitles,
    };
  }

  #buildRoomSummary(
    rt: StoredTuple,
    catalogState: "saved" | "archived",
  ): ChatRoomSummary {
    const id = slotStr(rt, 0);
    const spaceDid = roomSpaceDidFor(id);
    const kind = toRoomKind(slotStr(rt, 3));
    const about = this.getRoomAbout(id);
    return {
      id,
      entityId: id,
      spaceDid,
      cellCap: makeEntityCapRef({ spaceDid, entityId: id }),
      slug: slotStr(rt, 1),
      title: slotStr(rt, 2),
      kind,
      joinable: slotBool(rt, 4),
      requiresTeamEng: slotBool(rt, 5),
      ownersMayObliterate: about?.ownersMayObliterate ??
        ownersMayObliterateIn(kind),
      ownerDid: slotStr(rt, 6),
      memberDids: parseStringArray(slotStr(rt, 7)),
      catalogState,
      messageCount: this.#messagesByRoomId.get(id)?.length ?? 0,
      createdAt: slotStr(rt, 8),
    };
  }

  #internAuthoredBy(principalDid: string): IntegRecordId {
    return this.#cfcEngine.integTable.internRecord({
      valueBound: [authoredByAtom(principalDid)],
    });
  }

  #resolveVerifiedProfileHandle(
    actorPrincipal: string,
    selectedProfileId?: string,
  ): string {
    if (!this.#profiles) {
      return selectedProfileId ?? actorPrincipal;
    }
    if (selectedProfileId !== undefined) {
      const ownerDid = this.#profiles.profileOwnerOf(selectedProfileId);
      if (ownerDid === undefined) {
        throw new Error(
          "Profile lacks a verified represents-principal integrity claim.",
        );
      }
      return selectedProfileId;
    }
    const ownProfile = this.#profiles.wishProfile(actorPrincipal);
    if (ownProfile !== undefined) {
      const ownerDid = this.#profiles.profileOwnerOf(ownProfile.profileId);
      if (ownerDid === undefined) {
        throw new Error(
          "Profile lacks a verified represents-principal integrity claim.",
        );
      }
      return ownProfile.profileId;
    }
    return actorPrincipal;
  }

  #verifyReviewedChatGesture(input: {
    readonly actorDid: string;
    readonly planHash: string;
    readonly expectedSurfaceId: string;
    readonly expectedActionId: string;
    readonly requiredRole?: string;
    readonly userInputValues?: Readonly<Record<string, string>>;
    readonly override?: TrustedChatGestureOverride;
  }): number {
    const ov = input.override;
    if (ov?.bypassTrustedSurface) {
      throw new TrustedSurfacePolicyError(
        `Unreviewed write refused: ${input.expectedSurfaceId}/${input.expectedActionId} requires a <TrustedSurface> attestation`,
      );
    }
    const actualSurfaceId = ov?.surfaceId ?? input.expectedSurfaceId;
    const actualActionId = ov?.actionId ?? input.expectedActionId;
    if (
      actualSurfaceId !== input.expectedSurfaceId ||
      actualActionId !== input.expectedActionId
    ) {
      throw new TrustedSurfacePolicyError(
        `TrustedSurface mismatch: expected ${input.expectedSurfaceId}/${input.expectedActionId}, received ${actualSurfaceId}/${actualActionId}`,
      );
    }

    const nowSec = this.#clockSec++;
    const attestation = this.#hostChrome.renderAndAttest({
      planHash: ov?.planHash ?? input.planHash,
      surfaceId: actualSurfaceId,
      sourceState: ov?.sourceState ?? "confirmed",
      guardScope: ov?.guardScope ?? "space",
      containsIframe: ov?.containsIframe ?? false,
      visualState: {
        chromeMode: ov?.visualState?.chromeMode ?? "inline-action",
        isTrusted: ov?.visualState?.isTrusted ?? true,
        dwellMs: ov?.visualState?.dwellMs ?? 450,
        opacity: ov?.visualState?.opacity ?? 1,
        hasAncestorTransformOrFilter:
          ov?.visualState?.hasAncestorTransformOrFilter ?? false,
        boundingRectStationary: ov?.visualState?.boundingRectStationary ?? true,
      },
      renderSeq: this.#store.headSeq(),
      gestureTimeSec: nowSec,
      actorDid: input.actorDid,
      policyEpoch: 1,
      grantEpoch: 1,
      gestureNonce: ov?.gestureNonce ?? `nonce-chat-${this.#eventSeq++}`,
      disclosedSlots: [],
      ...(input.userInputValues !== undefined
        ? { userInputValues: input.userInputValues }
        : {}),
    });

    const verifyRes = this.#surfaceVerifier.verifyGestureAtHead({
      attestation,
      store: this.#store,
      endorsedPlanHashes: new Set([input.planHash]),
      livePolicyEpoch: 1,
      liveGrantEpoch: 1,
      securityPlane: this.#securityPlane,
      ...(input.requiredRole !== undefined
        ? { requiredRole: input.requiredRole }
        : {}),
      commitTimeSec: nowSec + 1,
    });
    return verifyRes.verificationLatencyUs;
  }

  #checkedReply(input: {
    readonly roomId: string;
    readonly roomSpaceDid: string;
    readonly replyToMessageId?: string;
    readonly replyToMessageCap?: CapabilityRef;
    readonly threadRootId?: string;
    readonly threadRootCap?: CapabilityRef;
    readonly alsoToMain?: boolean;
  }): ChatReplyTo | undefined {
    const hasThread = input.threadRootId !== undefined ||
      input.threadRootCap !== undefined;
    const hasQuote = input.replyToMessageId !== undefined ||
      input.replyToMessageCap !== undefined;

    if (!hasThread && !hasQuote) {
      return undefined;
    }

    if (hasThread) {
      const rootMsg = this.#requireMessageInRoom(
        input.roomId,
        input.roomSpaceDid,
        input.threadRootId,
        input.threadRootCap,
      );
      if (rootMsg.replyTo?.thread !== undefined) {
        throw new Error(
          "That message is in a thread, so it can't start one.",
        );
      }

      let quoteMsg: ChatMessageRecord | undefined;
      if (hasQuote) {
        quoteMsg = this.#requireMessageInRoom(
          input.roomId,
          input.roomSpaceDid,
          input.replyToMessageId,
          input.replyToMessageCap,
        );
        const isRoot = capRefEquals(quoteMsg.cellCap, rootMsg.cellCap);
        const isSameThread = capRefEquals(
          quoteMsg.replyTo?.threadCap,
          rootMsg.cellCap,
        );
        if (!isRoot && !isSameThread) {
          throw new Error(
            "A reply in a thread can quote only a message of that thread.",
          );
        }
      }

      const shownIn: ShownIn = input.alsoToMain ? "both" : "thread";
      return {
        thread: rootMsg.id,
        threadCap: rootMsg.cellCap,
        ...(quoteMsg !== undefined
          ? { quotes: quoteMsg.id, quotesCap: quoteMsg.cellCap }
          : {}),
        shownIn,
      };
    }

    const quoteMsg = this.#requireMessageInRoom(
      input.roomId,
      input.roomSpaceDid,
      input.replyToMessageId,
      input.replyToMessageCap,
    );
    if (quoteMsg.replyTo?.shownIn === "thread") {
      throw new Error(
        "A reply in the conversation can quote only a message shown there.",
      );
    }
    return {
      quotes: quoteMsg.id,
      quotesCap: quoteMsg.cellCap,
      shownIn: "main",
    };
  }

  #retractAllReactionsOnMessage(messageId: string): void {
    const ids = this.#reactionIdsByMessageId.get(messageId);
    if (!ids || ids.size === 0) return;
    for (const statementId of [...ids]) {
      const meta = this.#reactionsById.get(statementId);
      if (!meta) continue;
      this.#universe.retractStatement({
        universeId: FABRICHAT_UNIVERSE_ID,
        relationId: REACTION_REL_ID,
        subjectHandleId: meta.subjectHandleId,
        targetHandleId: meta.targetHandleId,
        issuerDid: meta.issuerDid,
        statementId: meta.statementId,
        actorContext: makeChatActorContext(meta.issuerDid, this.#clockSec++),
      });
      this.#reactionsById.delete(statementId);
    }
    ids.clear();
  }

  #displayBoundaryFor(principalDid: string): BoundaryProfile {
    const atoms = [
      cfcAtom.user(principalDid),
      cfcAtom.personalSpace(principalDid),
      ...(this.#hasTeamEng(principalDid)
        ? [cfcAtom.concept(TEAM_ENG_CONCEPT)]
        : []),
    ];
    const ceilingConfId = this.#cfcEngine.confInterner.intern(atoms);
    return {
      boundaryProfileId: `fabrichat:display:${principalDid}:${ceilingConfId}`,
      sinkClass: "display",
      sinkName: "render",
      fieldRole: "content",
      ceilingConfId,
    };
  }

  #hasTeamEng(principalDid: string): boolean {
    if (this.#profiles) return this.#profiles.hasTeamEngClearance(principalDid);
    return principalDid === ALICE_DID || principalDid === BOB_DID;
  }

  #resolveRoomAccessFromTuple(
    rt: StoredTuple,
    principalDid: string,
  ): RoomAccessLevel {
    const roomId = slotStr(rt, 0);
    const requiresTeamEng = slotBool(rt, 5);
    const explicit = this.#explicitRoomAccess.get(`${roomId}:${principalDid}`);
    if (explicit !== undefined) {
      return explicit;
    }

    const kind = toRoomKind(slotStr(rt, 3));
    const ownerDid = slotStr(rt, 6);
    const memberDids = parseStringArray(slotStr(rt, 7));
    const joinable = slotBool(rt, 4);

    if (
      this.#securityPlane.isAuthorizedNow(
        principalDid,
        `room-owner:${roomId}`,
      ) ||
      principalDid === ownerDid ||
      (kind === "direct" && memberDids.includes(principalDid))
    ) {
      return "OWNER";
    }
    if (
      this.#securityPlane.isAuthorizedNow(
        principalDid,
        `room-write:${roomId}`,
      ) ||
      memberDids.includes(principalDid)
    ) {
      return "WRITE";
    }
    if (
      this.#securityPlane.isAuthorizedNow(principalDid, `room-read:${roomId}`)
    ) {
      return "READ";
    }
    if (joinable && (!requiresTeamEng || this.#hasTeamEng(principalDid))) {
      return "WRITE";
    }
    return "NONE";
  }

  #assertRoomWriteAccess(rt: StoredTuple, actorDid: string): void {
    const access = this.#resolveRoomAccessFromTuple(rt, actorDid);
    if (access !== "OWNER" && access !== "WRITE") {
      throw new Error(
        `Principal ${actorDid} lacks WRITE access to room ${
          slotStr(rt, 0)
        } (access=${access})`,
      );
    }
  }

  #resolveRoomId(roomRef: string): string {
    const normalized = normalizeEntityId(roomRef);
    const bySlug = this.#roomIdBySlug.get(normalized);
    if (bySlug !== undefined) return bySlug;
    return normalized;
  }

  #requireRoomTuple(roomRef: string): StoredTuple {
    const resolvedId = this.#resolveRoomId(roomRef);
    const rt = this.#store.getTuple(ROOM_REL_ID, resolvedId);
    if (!rt) throw new Error(`FabriChat room ${roomRef} not found`);
    return rt;
  }

  #findMessageInRoom(
    roomId: string,
    messageId: string,
  ): ChatMessageRecord | undefined {
    const normalized = normalizeEntityId(messageId);
    const loc = this.#messageLocById.get(normalized);
    if (!loc || loc.roomId !== roomId) return undefined;
    return this.#messagesByRoomId.get(roomId)?.[loc.index];
  }

  #requireMessageInRoom(
    roomId: string,
    roomSpaceDid: string,
    messageId?: string,
    targetCap?: CapabilityRef,
  ): ChatMessageRecord {
    if (
      targetCap !== undefined &&
      targetCap.targetSpaceDid !== roomSpaceDid
    ) {
      throw new Error("That message isn't in this chat.");
    }
    const rawId = targetCap?.handleId ?? messageId;
    if (rawId === undefined || rawId.trim().length === 0) {
      throw new Error("That message isn't in this chat.");
    }
    const normalizedId = normalizeEntityId(rawId);
    const loc = this.#messageLocById.get(normalizedId);
    if (loc && loc.roomId !== roomId) {
      throw new Error("That message isn't in this chat.");
    }
    const indexed = this.#findMessageInRoom(roomId, normalizedId);
    if (indexed) return indexed;
    const tuple = this.#store.getTuple(MSG_REL_ID, normalizedId);
    if (!tuple || slotStr(tuple, 1) !== roomId) {
      throw new Error("That message isn't in this chat.");
    }
    return decodeMessageTuple(tuple);
  }

  #writeRoomAboutOnce(input: {
    readonly roomId: string;
    readonly kind: "group" | "direct";
    readonly joinable: boolean;
    readonly ownersMayObliterate: boolean;
    readonly actorDid: string;
  }): void {
    if (this.#store.getTuple(ROOM_ABOUT_REL_ID, input.roomId)) {
      throw new Error(`StoredAbout for ${input.roomId} is already written`);
    }
    const spaceDid = roomSpaceDidFor(input.roomId);
    const integId = this.#internAuthoredBy(input.actorDid);
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const tuple = buildChatTuple({
      relationId: ROOM_ABOUT_REL_ID,
      primaryKey: input.roomId,
      values: [
        input.roomId,
        spaceDid,
        input.kind,
        input.joinable,
        input.ownersMayObliterate,
      ],
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#managerBundle.planHash,
      issuerDid: input.actorDid,
    });
    this.#store.commitWave({
      eventId: `ev-chat-about-${this.#eventSeq++}`,
      actorDid: input.actorDid,
      timeSec: this.#clockSec++,
      partition: { kind: "space" },
      deltas: [{ relationId: ROOM_ABOUT_REL_ID, tuple, weight: 1 }],
      stagedOutboxIntents: [],
    });
  }

  #writeThreadInfoTuple(input: {
    readonly roomId: string;
    readonly rootCap: CapabilityRef;
    readonly title: string;
    readonly actorDid: string;
  }): void {
    const threadKey = `${input.roomId}:${input.rootCap.handleId}`;
    const integId = this.#internAuthoredBy(input.actorDid);
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const tuple = buildChatTuple({
      relationId: THREAD_INFO_REL_ID,
      primaryKey: threadKey,
      values: [threadKey, input.roomId, input.rootCap, input.title],
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#roomBundle.planHash,
      issuerDid: input.actorDid,
    });
    const existing = this.#store.getTuple(THREAD_INFO_REL_ID, threadKey);
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: THREAD_INFO_REL_ID, tuple: existing, weight: -1 },
        { relationId: THREAD_INFO_REL_ID, tuple: tuple, weight: 1 },
      ]
      : [{ relationId: THREAD_INFO_REL_ID, tuple, weight: 1 }];
    this.#store.commitWave({
      eventId: `ev-chat-thread-info-${this.#eventSeq++}`,
      actorDid: input.actorDid,
      timeSec: this.#clockSec++,
      partition: { kind: "space" },
      deltas,
      stagedOutboxIntents: [],
    });
    this.#threadTitles.set(threadKey, input.title);
  }

  #writeUserCatalogTuple(input: {
    readonly ownerDid: string;
    readonly roomId: string;
    readonly state: "saved" | "archived";
    readonly lastTitle: string;
    readonly actorDid: string;
  }): void {
    const catalogKey = `${input.ownerDid}:${input.roomId}`;
    const userConfId = this.#cfcEngine.confInterner.intern([
      cfcAtom.user(input.ownerDid),
    ]);
    const integId = this.#internAuthoredBy(input.actorDid);
    const roomCap = makeEntityCapRef({
      spaceDid: roomSpaceDidFor(input.roomId),
      entityId: input.roomId,
      linkConfId: userConfId,
      linkIntegId: integId,
    });
    const header = createRowLabelHeader({
      declaredConfId: userConfId,
      declaredIntegId: integId,
      derivedConfId: userConfId,
      derivedIntegId: integId,
      shapeConfId: userConfId,
      linkCarriedConfId: userConfId,
    });
    const fullTuple = buildChatTuple({
      relationId: USER_CATALOG_REL_ID,
      primaryKey: catalogKey,
      values: [
        catalogKey,
        input.ownerDid,
        input.roomId,
        roomCap,
        input.state,
        input.lastTitle,
      ],
      seq: this.#store.userHeadSeq(input.ownerDid) + 1,
      confId: userConfId,
      integId,
      header,
      writerPlanHash: this.#managerBundle.planHash,
      issuerDid: input.actorDid,
    });
    const existing = this.#store.getTuple(USER_CATALOG_REL_ID, catalogKey, {
      userPartitionDid: input.ownerDid,
    });
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: USER_CATALOG_REL_ID, tuple: existing, weight: -1 },
        { relationId: USER_CATALOG_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: USER_CATALOG_REL_ID, tuple: fullTuple, weight: 1 }];
    this.#store.commitWave({
      eventId: `ev-chat-catalog-${this.#eventSeq++}`,
      actorDid: input.actorDid,
      timeSec: this.#clockSec++,
      partition: { kind: "user", ownerDid: input.ownerDid },
      deltas,
      stagedOutboxIntents: [],
    });
    this.#catalogStates.set(catalogKey, input.state);
  }

  #writeRoomTuple(input: {
    readonly id: string;
    readonly slug: string;
    readonly title: string;
    readonly kind: "group" | "direct";
    readonly joinable: boolean;
    readonly requiresTeamEng: boolean;
    readonly ownerDid: string;
    readonly memberDids: readonly string[];
    readonly createdAt: string;
    readonly actorDid: string;
  }): void {
    const confId = input.requiresTeamEng ? this.#teamEngConfId : PUBLIC_CONF_ID;
    const integId = this.#internAuthoredBy(input.actorDid);
    const values = [
      input.id,
      input.slug,
      input.title,
      input.kind,
      input.joinable,
      input.requiresTeamEng,
      input.ownerDid,
      JSON.stringify(input.memberDids),
      input.createdAt,
    ];
    const header = createRowLabelHeader({
      declaredConfId: confId,
      declaredIntegId: integId,
      derivedConfId: confId,
      derivedIntegId: integId,
      shapeConfId: confId,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildChatTuple({
      relationId: ROOM_REL_ID,
      primaryKey: input.id,
      values,
      seq: this.#store.headSeq() + 1,
      confId,
      integId,
      header,
      writerPlanHash: this.#managerBundle.planHash,
      issuerDid: input.actorDid,
    });
    const existing = this.#store.getTuple(ROOM_REL_ID, input.id);
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: ROOM_REL_ID, tuple: existing, weight: -1 },
        { relationId: ROOM_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: ROOM_REL_ID, tuple: fullTuple, weight: 1 }];

    this.#store.commitWave({
      eventId: `ev-chat-room-${this.#eventSeq++}`,
      actorDid: input.actorDid,
      timeSec: this.#clockSec++,
      partition: { kind: "space" },
      deltas,
      stagedOutboxIntents: [],
    });
    this.#roomIdBySlug.set(input.slug, input.id);
  }

  #writeMessageTuple(
    record: ChatMessageRecord,
    actorDid: string,
    counters?: WorkCounters,
  ): void {
    const integId = this.#internAuthoredBy(actorDid);
    const values = [
      record.id,
      record.roomId,
      record.authorProfile ?? "__OBLITERATED__",
      record.body ?? "__DELETED__",
      record.sentAtNsec,
      record.editedAtNsec ?? 0n,
      serializeReplyTo(record.replyTo),
      JSON.stringify(record.topicMentions),
      JSON.stringify(record.attachments),
    ];
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildChatTuple({
      relationId: MSG_REL_ID,
      primaryKey: record.id,
      values,
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#roomBundle.planHash,
      issuerDid: actorDid,
    });
    const existing = this.#store.getTuple(MSG_REL_ID, record.id);
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: MSG_REL_ID, tuple: existing, weight: -1 },
        { relationId: MSG_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: MSG_REL_ID, tuple: fullTuple, weight: 1 }];

    this.#store.commitWave(
      {
        eventId: `ev-chat-msg-${this.#eventSeq++}`,
        actorDid,
        timeSec: this.#clockSec++,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      counters ?? createWorkCounters(),
    );
    this.#indexMessageRecord(record);
  }

  #adjustRoomAuthorCount(
    roomId: string,
    authorProfile: string | undefined,
    delta: number,
  ): void {
    if (!authorProfile) return;
    let map = this.#roomAuthorCounts.get(roomId);
    if (!map) {
      map = new Map<string, number>();
      this.#roomAuthorCounts.set(roomId, map);
    }
    const next = (map.get(authorProfile) ?? 0) + delta;
    if (next <= 0) map.delete(authorProfile);
    else map.set(authorProfile, next);
  }

  #indexMessageRecord(record: ChatMessageRecord): void {
    const existingLoc = this.#messageLocById.get(record.id);
    if (existingLoc) {
      const roomArr = this.#messagesByRoomId.get(existingLoc.roomId);
      if (roomArr) {
        const prev = roomArr[existingLoc.index];
        roomArr[existingLoc.index] = record;
        if (prev?.authorProfile !== record.authorProfile) {
          this.#adjustRoomAuthorCount(record.roomId, prev?.authorProfile, -1);
          this.#adjustRoomAuthorCount(record.roomId, record.authorProfile, 1);
        }
        return;
      }
    }

    let roomArr = this.#messagesByRoomId.get(record.roomId);
    if (!roomArr) {
      roomArr = [];
      this.#messagesByRoomId.set(record.roomId, roomArr);
    }
    roomArr.push(record);
    this.#messageLocById.set(record.id, {
      roomId: record.roomId,
      index: roomArr.length - 1,
    });
    this.#adjustRoomAuthorCount(record.roomId, record.authorProfile, 1);

    const threadRoot = record.replyTo?.thread;
    if (threadRoot) {
      let roomThreads = this.#threadStatsByRoomId.get(record.roomId);
      if (!roomThreads) {
        roomThreads = new Map<
          string,
          { readonly count: number; readonly latestAt: bigint }
        >();
        this.#threadStatsByRoomId.set(record.roomId, roomThreads);
      }
      const known = roomThreads.get(threadRoot);
      roomThreads.set(threadRoot, {
        count: (known?.count ?? 0) + 1,
        latestAt: known === undefined || record.sentAtNsec > known.latestAt
          ? record.sentAtNsec
          : known.latestAt,
      });
    }
  }

  #hydrateFromStore(): void {
    this.#messagesByRoomId.clear();
    this.#messageLocById.clear();
    this.#roomAuthorCounts.clear();
    this.#threadStatsByRoomId.clear();
    this.#roomIdBySlug.clear();
    this.#threadTitles.clear();

    for (const rt of this.#store.scanRelation(ROOM_REL_ID)) {
      const id = slotStr(rt, 0);
      const slug = slotStr(rt, 1);
      const kind = toRoomKind(slotStr(rt, 3));
      const ownerDid = slotStr(rt, 6);
      const members = parseStringArray(slotStr(rt, 7));
      this.#roomIdBySlug.set(slug, id);
      if (kind === "direct") {
        for (const m of members) {
          this.setRoomAccess(id, m, "OWNER");
        }
      } else {
        this.setRoomAccess(id, ownerDid, "OWNER");
        for (const m of members) {
          if (m !== ownerDid) {
            this.setRoomAccess(id, m, "WRITE");
          }
        }
      }
    }

    for (const ti of this.#store.scanRelation(THREAD_INFO_REL_ID)) {
      this.#threadTitles.set(slotStr(ti, 0), slotStr(ti, 3));
    }

    const byRoom = new Map<string, ChatMessageRecord[]>();
    let maxIntegId = 0;
    const principalByIntegId = new Map<IntegRecordId, string>();
    for (const rt of this.#store.scanRelation(ROOM_REL_ID)) {
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(rt, slotStr(rt, 6), principalByIntegId),
      );
    }
    for (const tuple of this.#store.scanRelation(MSG_REL_ID)) {
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(tuple, tuple.issuerDid, principalByIntegId),
      );
      const rec = decodeMessageTuple(tuple);
      let list = byRoom.get(rec.roomId);
      if (!list) {
        list = [];
        byRoom.set(rec.roomId, list);
      }
      list.push(rec);
    }
    for (const list of byRoom.values()) {
      list.sort((a, b) =>
        a.sentAtNsec < b.sentAtNsec ? -1 : a.sentAtNsec > b.sentAtNsec ? 1 : 0
      );
      for (const rec of list) {
        this.#indexMessageRecord(rec);
      }
    }
    hydratePersistedIntegTable(
      this.#cfcEngine.integTable,
      maxIntegId,
      principalByIntegId,
    );
  }

  #seedInitialRooms(): void {
    const generalId = mintEntityId(
      this.#wasmEngine,
      this.#store.spaceDid,
      "room:seed:general",
      this.#roomMintSeq++,
    );
    this.#writeRoomAboutOnce({
      roomId: generalId,
      kind: "group",
      joinable: true,
      ownersMayObliterate: ownersMayObliterateIn("group"),
      actorDid: ALICE_DID,
    });
    this.#writeRoomTuple({
      id: generalId,
      slug: "fabrichat-general",
      title: "Common Fabric General",
      kind: "group",
      joinable: true,
      requiresTeamEng: false,
      ownerDid: ALICE_DID,
      memberDids: [ALICE_DID, BOB_DID, CHARLIE_DID],
      createdAt: new Date(this.#clockSec++ * 1000).toISOString(),
      actorDid: ALICE_DID,
    });
    this.setRoomAccess(generalId, ALICE_DID, "OWNER");
    for (const m of [ALICE_DID, BOB_DID, CHARLIE_DID]) {
      if (m !== ALICE_DID) {
        this.setRoomAccess(generalId, m, "WRITE");
      }
      this.#writeUserCatalogTuple({
        ownerDid: m,
        roomId: generalId,
        state: "saved",
        lastTitle: "Common Fabric General",
        actorDid: ALICE_DID,
      });
    }

    const cfcId = mintEntityId(
      this.#wasmEngine,
      this.#store.spaceDid,
      "room:seed:cfc-wg",
      this.#roomMintSeq++,
    );
    this.#writeRoomAboutOnce({
      roomId: cfcId,
      kind: "group",
      joinable: false,
      ownersMayObliterate: ownersMayObliterateIn("group"),
      actorDid: ALICE_DID,
    });
    this.#writeRoomTuple({
      id: cfcId,
      slug: "compiler-cfc-wg",
      title: "Compiler & CFC Working Group",
      kind: "group",
      joinable: false,
      requiresTeamEng: true,
      ownerDid: ALICE_DID,
      memberDids: [ALICE_DID, BOB_DID],
      createdAt: new Date(this.#clockSec++ * 1000).toISOString(),
      actorDid: ALICE_DID,
    });
    this.setRoomAccess(cfcId, ALICE_DID, "OWNER");
    this.setRoomAccess(cfcId, BOB_DID, "WRITE");
    for (const m of [ALICE_DID, BOB_DID]) {
      this.#writeUserCatalogTuple({
        ownerDid: m,
        roomId: cfcId,
        state: "saved",
        lastTitle: "Compiler & CFC Working Group",
        actorDid: ALICE_DID,
      });
    }

    const dmId = mintEntityId(
      this.#wasmEngine,
      this.#store.spaceDid,
      "room:seed:dm-alice-bob",
      this.#roomMintSeq++,
    );
    this.#writeRoomAboutOnce({
      roomId: dmId,
      kind: "direct",
      joinable: false,
      ownersMayObliterate: ownersMayObliterateIn("direct"),
      actorDid: ALICE_DID,
    });
    this.#writeRoomTuple({
      id: dmId,
      slug: "dm-alice-bob",
      title: "DM: Alice Chen ↔ Bob Rivera",
      kind: "direct",
      joinable: false,
      requiresTeamEng: false,
      ownerDid: ALICE_DID,
      memberDids: [ALICE_DID, BOB_DID],
      createdAt: new Date(this.#clockSec++ * 1000).toISOString(),
      actorDid: ALICE_DID,
    });
    for (const m of [ALICE_DID, BOB_DID]) {
      this.setRoomAccess(dmId, m, "OWNER");
      this.#writeUserCatalogTuple({
        ownerDid: m,
        roomId: dmId,
        state: "saved",
        lastTitle: "DM: Alice Chen ↔ Bob Rivera",
        actorDid: ALICE_DID,
      });
    }

    const m1 = this.sendMessage({
      senderPrincipal: ALICE_DID,
      roomId: generalId,
      body: "Welcome to #fabrichat-general! Track the compiler RFC in @top/1.",
    });
    this.sendMessage({
      senderPrincipal: BOB_DID,
      roomId: generalId,
      body: "Where should we eat today? Lunch Poll has 4 spots live!",
      replyToMessageId: m1.id,
      threadRootId: m1.id,
      threadTitle: "Lunch & Runtime Kickoff",
      alsoToMain: true,
    });
    this.toggleReaction({
      actorPrincipal: CHARLIE_DID,
      roomId: generalId,
      messageId: m1.id,
      emoji: "🎉",
    });

    this.sendMessage({
      senderPrincipal: ALICE_DID,
      roomId: cfcId,
      body: "TeamEng sync: check @top/4 and §8.17 SkipAuditRecord coverage.",
    });
    this.sendMessage({
      senderPrincipal: BOB_DID,
      roomId: dmId,
      body: "Hey Alice, ready to review the Lunch Poll keyed vote burst?",
    });
  }
}
