/**
 * Typed client workspace for the pure untrusted `FabriChatManager`
 * (`patterns/fabrichat-manager.tsx`) and `FabriChatRoom`
 * (`patterns/fabrichat-room.tsx`) pattern modules, compiling both `.tsx`
 * sources via `compilePatternSource()` and executing all 8 `<TrustedSurface>`
 * gesture mutations, `SpaceAccess` checks, kernel `authored-by` checks, `.uhot`
 * per-user `UserCatalog` partitions, and incremental views exclusively through
 * `PlanBundleRuntime`.
 */

import { blake3 } from "@noble/hashes/blake3.js";

import type { SplitCfcEngine } from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import {
  PlanBundleRuntime,
  type SeedTupleEntry,
  type TrustedGestureOverride,
} from "../runtime/mod.ts";
import type { SqliteTupleStore } from "../store/mod.ts";
import type {
  CapabilityRef,
  ConfClassId,
  PlanBundle,
  ScalarValue,
  TupleStore,
  WorkCounters,
} from "../types.ts";
import {
  encodeBase64UrlNoPad,
  makeEntityCapRef,
  normalizeEntityId,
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

/** Pure untrusted `.tsx` pattern source for `FabriChatManager`. */
export const FABRICHAT_MANAGER_PATTERN_SOURCE: string = Deno.readTextFileSync(
  new URL("../../patterns/fabrichat-manager.tsx", import.meta.url),
);

/** Pure untrusted `.tsx` pattern source for `FabriChatRoom`. */
export const FABRICHAT_ROOM_PATTERN_SOURCE: string = Deno.readTextFileSync(
  new URL("../../patterns/fabrichat-room.tsx", import.meta.url),
);

const PUBLIC_CONF: ConfClassId = 0;
const TEAM_ENG_CONF: ConfClassId = 1;
const OWNER_PRIVATE_CONF: ConfClassId = 2;
const TEAM_ENG_ATOM = "team-eng";
const OWNER_PRIVATE_ATOM = "owner-private";

const REACTION_FIELD_SEP = "||CF||";
const UTF8_ENCODER = new TextEncoder();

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
  readonly visualState?: TrustedGestureOverride["visualState"];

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

interface IndexedRoomRecord {
  readonly id: string;
  readonly spaceDid: string;
  readonly cellCap: CapabilityRef;
  readonly slug: string;
  readonly title: string;
  readonly kind: "group" | "direct";
  readonly joinable: boolean;
  readonly requiresTeamEng: boolean;
  readonly ownersMayObliterate: boolean;
  readonly ownerDid: string;
  readonly createdAt: string;
}

interface StoredReactionMeta {
  readonly reactionId: string;
  readonly roomId: string;
  readonly roomSpaceDid: string;
  readonly messageId: string;
  readonly emoji: string;
  readonly issuerDid: string;
  readonly authorProfile?: string;
  readonly sentAt: bigint;
}

interface FabriChatWorkspaceInit {
  readonly runtime: PlanBundleRuntime;
  readonly managerBundle: PlanBundle;
  readonly profiles: CompiledProfileWorkspace | undefined;
}

function isSqliteTupleStore(store: TupleStore): store is SqliteTupleStore {
  return "dbPath" in store && "readSnapshotAtSeq" in store;
}

function isCapValue(value: ScalarValue | undefined): value is CapabilityRef {
  return typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    "kind" in value &&
    value.kind === "cap";
}

function deriveDeterministicEntityId(
  spaceDid: string,
  causeTag: string,
  opIdx: number,
): string {
  const digest = blake3(
    UTF8_ENCODER.encode(`${spaceDid}\0${causeTag}\0${opIdx}`),
  );
  return `of:fid1:${encodeBase64UrlNoPad(digest)}`;
}

function roomSpaceDidFor(roomId: string): string {
  return `did:key:space:fabrichat-room:${normalizeEntityId(roomId)}`;
}

function messageCapRef(roomSpaceDid: string, messageId: string): CapabilityRef {
  return makeEntityCapRef({
    spaceDid: roomSpaceDid,
    entityId: messageId,
    right: "read",
    linkConfId: PUBLIC_CONF,
  });
}

function toRoomKind(val: string): "group" | "direct" {
  return val === "direct" ? "direct" : "group";
}

function toAccessLevel(val: string): RoomAccessLevel {
  if (val === "OWNER" || val === "WRITE" || val === "READ") return val;
  return "NONE";
}

function toCatalogState(val: string): "saved" | "archived" {
  return val === "archived" ? "archived" : "saved";
}

function toShownIn(val: string): ShownIn {
  if (val === "thread" || val === "both") return val;
  return "main";
}

function parseTopicMentionsField(raw: string): readonly string[] {
  if (raw.length === 0) return [];
  const out = new Set<string>();
  const re = /top\/[0-9]+/g;
  for (const m of raw.matchAll(re)) {
    if (m[0].length > 0) {
      out.add(m[0]);
    }
  }
  return [...out];
}

function parseStringArray(raw: string): readonly string[] {
  if (raw.length === 0 || raw === "[]") return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const out: string[] = [];
    for (const item of parsed) {
      if (typeof item === "string") out.push(item);
    }
    return out;
  } catch {
    return [];
  }
}

function parseReactionPayload(
  raw: string,
  fallbackReactionId: string,
): ChatReaction | undefined {
  if (raw.includes(REACTION_FIELD_SEP)) {
    const parts = raw.split(REACTION_FIELD_SEP);
    if (parts.length < 5) return undefined;
    const sentAt = /^-?[0-9]+$/.test(parts[4]) ? BigInt(parts[4]) : 0n;
    return {
      id: parts[0].length > 0 ? parts[0] : fallbackReactionId,
      emoji: parts[1],
      reactorDid: parts[2],
      ...(parts[3].length > 0 ? { authorProfile: parts[3] } : {}),
      sentAt,
    };
  }
  return undefined;
}

/**
 * Typed client workspace wrapping `PlanBundleRuntime` over compiled
 * `patterns/fabrichat-manager.tsx` and `patterns/fabrichat-room.tsx`.
 */
export class CompiledFabriChatWorkspace {
  readonly #runtime: PlanBundleRuntime;
  readonly #managerBundle: PlanBundle;
  readonly #profiles: CompiledProfileWorkspace | undefined;
  readonly #roomsById = new Map<string, IndexedRoomRecord>();
  readonly #roomIdBySlug = new Map<string, string>();
  readonly #roomMembersByRoomId = new Map<
    string,
    Map<string, "OWNER" | "WRITE" | "READ">
  >();
  readonly #revokedMembersByRoomId = new Map<string, Set<string>>();
  readonly #catalogStates = new Map<string, "saved" | "archived">();
  readonly #threadTitles = new Map<string, string>();
  readonly #reactionsById = new Map<string, StoredReactionMeta>();
  readonly #reactionIdsByMessageId = new Map<string, Set<string>>();
  readonly #messagesByRoomId = new Map<string, ChatMessageRecord[]>();
  readonly #messageLocById = new Map<
    string,
    { readonly roomId: string; readonly index: number }
  >();
  readonly #authoredByMessageId = new Map<string, string>();
  readonly #roomAuthorCounts = new Map<string, Map<string, number>>();
  readonly #threadStatsByRoomId = new Map<
    string,
    Map<string, { readonly count: number; readonly latestAt: bigint }>
  >();
  #roomMintSeq = 1;
  #msgMintSeq = 1;
  #reactionMintSeq = 1;
  #nsecClock = 1_765_100_000_000_000_000n;
  #clockSec = 1_765_100_000;

  /** Constructs a workspace around a pre-verified `PlanBundleRuntime`. */
  constructor(init: FabriChatWorkspaceInit) {
    this.#runtime = init.runtime;
    this.#managerBundle = init.managerBundle;
    this.#profiles = init.profiles;

    if (this.#runtime.tupleStore.headSeq() > 0) {
      this.#hydrateFromRuntime();
    } else {
      this.#seedInitialRooms();
    }
  }

  //
  // Instance members
  //

  /** Underlying `PlanBundleRuntime` executing compiled `.wasm` handlers/views. */
  get runtime(): PlanBundleRuntime {
    return this.#runtime;
  }

  /** Compiled `PlanBundle` for `patterns/fabrichat-manager.tsx`. */
  get managerPlanBundle(): PlanBundle {
    return this.#managerBundle;
  }

  /** Compiled `PlanBundle` for `patterns/fabrichat-room.tsx`. */
  get roomPlanBundle(): PlanBundle {
    return this.#runtime.bundle;
  }

  /** Backing `SqliteTupleStore` managed by `PlanBundleRuntime`. */
  get tupleStore(): SqliteTupleStore {
    const store = this.#runtime.tupleStore;
    if (!isSqliteTupleStore(store)) {
      throw new Error("Expected SqliteTupleStore backing PlanBundleRuntime");
    }
    return store;
  }

  /** Backing `SplitCfcEngine` managed by `PlanBundleRuntime`. */
  get cfcEngine(): SplitCfcEngine {
    return this.#runtime.cfcEngine;
  }

  /** Closes the underlying SQLite store cleanly. */
  close(): void {
    this.#runtime.close();
  }

  /** Verifies all compiled SSA functions in both `PlanBundle`s. */
  verifyCompiledFunctions(): boolean {
    return this.#runtime.verifyBundleFunctions(this.#managerBundle) &&
      this.#runtime.verifyBundleFunctions();
  }

  /** Reads the kernel-attested `authored-by` principal DID of `messageId`. */
  authoredPrincipalOfMessage(messageId: string): string | undefined {
    const normalized = normalizeEntityId(messageId);
    return this.#runtime.authoredPrincipalOf("messages", normalized);
  }

  /** Reads the kernel-attested `authored-by` principal DID of `reactionEntityId`. */
  authoredPrincipalOfReaction(reactionEntityId: string): string | undefined {
    const normalized = normalizeEntityId(reactionEntityId);
    return this.#runtime.authoredPrincipalOf("reactions", normalized);
  }

  /** Reads the immutable `StoredAbout` record written once at room creation. */
  getRoomAbout(roomRef: string): StoredRoomAbout | undefined {
    const roomId = this.#resolveRoomId(roomRef);
    const projected = this.#runtime.getProjectedTuple("roomAbout", roomId, {
      viewerDid: ALICE_DID,
    });
    if (projected === undefined) return undefined;
    return {
      roomId: typeof projected.record.roomId === "string"
        ? projected.record.roomId
        : roomId,
      spaceDid: typeof projected.record.spaceDid === "string"
        ? projected.record.spaceDid
        : roomSpaceDidFor(roomId),
      kind: toRoomKind(
        typeof projected.record.kind === "string"
          ? projected.record.kind
          : "group",
      ),
      joinable: projected.record.joinable === true,
      ownersMayObliterate: projected.record.ownersMayObliterate === true,
      authoredPrincipal: this.#runtime.authoredPrincipalOf("roomAbout", roomId),
    };
  }

  /** Sets or revokes a principal's explicit per-room `SpaceAccess` role. */
  setRoomAccess(
    roomRef: string,
    principalDid: string,
    level: RoomAccessLevel,
  ): RoomAccessLevel {
    const room = this.#requireRoom(roomRef);
    this.#runtime.dispatchHandler("configureRoomAccess", {
      callerDid: room.ownerDid,
      args: {
        roomId: room.id,
        targetDid: principalDid,
        accessLevel: level,
      },
      nowMs: this.#clockSec++ * 1000,
    });

    let members = this.#roomMembersByRoomId.get(room.id);
    if (members === undefined) {
      members = new Map();
      this.#roomMembersByRoomId.set(room.id, members);
    }
    if (level === "NONE") {
      members.delete(principalDid);
      let revoked = this.#revokedMembersByRoomId.get(room.id);
      if (revoked === undefined) {
        revoked = new Set();
        this.#revokedMembersByRoomId.set(room.id, revoked);
      }
      revoked.add(principalDid);
    } else {
      members.set(principalDid, level);
      this.#revokedMembersByRoomId.get(room.id)?.delete(principalDid);
    }
    return level;
  }

  /** Returns `principalDid`'s effective `SpaceAccess` role on `roomRef`. */
  getRoomAccess(roomRef: string, principalDid: string): RoomAccessLevel {
    const room = this.#requireRoom(roomRef);
    return this.#effectiveRoomAccess(room, principalDid);
  }

  /**
   * Reads `targetCatalogOwnerDid ?? viewerPrincipal`'s `Confidential`
   * per-user `.uhot` room catalog, refusing cross-user reads via
   * `PlanBundleRuntime` user-partition isolation.
   */
  readUserCatalog(
    viewerPrincipal: string,
    options?: { readonly targetCatalogOwnerDid?: string },
  ): readonly UserRoomCatalogRecord[] {
    const targetOwnerDid = options?.targetCatalogOwnerDid ?? viewerPrincipal;
    const viewCheck = this.#runtime.queryView("userCatalogView", {
      viewerDid: viewerPrincipal,
      viewerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      includeUserPartitionDid: targetOwnerDid,
      nowMs: this.#clockSec * 1000,
    });
    if (viewCheck.status === "refused") {
      throw new Error(
        `CFC_BOUNDARY_REFUSED: FabriChatManager catalog for ${targetOwnerDid} is Confidential and cannot flow to ${viewerPrincipal} (${
          viewCheck.reason ?? "USER_PARTITION_ISOLATION_VIOLATION"
        })`,
      );
    }

    const rows = this.#runtime.scanProjectedRelation("userCatalog", {
      viewerDid: viewerPrincipal,
      viewerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      includeUserPartitionDid: targetOwnerDid,
      nowMs: this.#clockSec * 1000,
    });
    const out: UserRoomCatalogRecord[] = [];
    for (const row of rows) {
      const ownerDid = typeof row.record.principalDid === "string"
        ? row.record.principalDid
        : "";
      if (ownerDid !== targetOwnerDid) continue;
      const roomId = typeof row.record.roomId === "string"
        ? row.record.roomId
        : "";
      const cap = row.record.roomCap;
      const roomCap = isCapValue(cap) ? cap : makeEntityCapRef({
        spaceDid: roomSpaceDidFor(roomId),
        entityId: roomId,
      });
      const lastTitle = typeof row.record.lastTitle === "string"
        ? row.record.lastTitle
        : "";
      out.push({
        ownerDid: targetOwnerDid,
        roomId,
        roomCap,
        state: toCatalogState(
          typeof row.record.state === "string" ? row.record.state : "saved",
        ),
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
    for (const room of this.#roomsById.values()) {
      const access = this.#effectiveRoomAccess(room, viewerPrincipal);
      if (access === "NONE") continue;
      const catalogState =
        this.#catalogStates.get(`${viewerPrincipal}:${room.id}`) ?? "saved";
      if (stateFilter !== undefined && catalogState !== stateFilter) continue;
      out.push(this.#buildRoomSummary(room, catalogState));
    }
    return out;
  }

  /** Dispatches `.wasm` `setCatalogState` into `viewerPrincipal`'s `.uhot` partition. */
  setRoomArchiveState(input: {
    readonly viewerPrincipal: string;
    readonly roomId: string;
    readonly state: "saved" | "archived";
  }): void {
    const room = this.#requireRoom(input.roomId);
    this.#runtime.dispatchHandler("setCatalogState", {
      callerDid: input.viewerPrincipal,
      callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      args: {
        roomId: room.id,
        roomCap: room.cellCap,
        state: input.state,
        lastTitle: room.title,
      },
      nowMs: this.#clockSec++ * 1000,
    });
    this.#catalogStates.set(
      `${input.viewerPrincipal}:${room.id}`,
      input.state,
    );
  }

  /**
   * Dispatches `.wasm` `createRoom` (`CHAT_START_SURFACE` / `CHAT_START_ACTION`),
   * registers invited members, and delivers `ShareInbox` room offers.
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
    return this.#createGroupRoomInternal(input, true);
  }

  /**
   * Opens or reuses a deduplicated 1:1 `"direct"` room via `.wasm`
   * `openDirectRoom` (`CHAT_START_SURFACE` / `CHAT_START_ACTION`).
   */
  openDirect(input: {
    readonly viewerPrincipal: string;
    readonly counterpartPrincipal: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatRoomSummary {
    if (input.viewerPrincipal === input.counterpartPrincipal) {
      throw new Error("Cannot start a 1:1 DM with yourself");
    }
    const pair = [input.viewerPrincipal, input.counterpartPrincipal].sort();

    if (input.gesture === undefined) {
      const existingDm = this.#findExistingDirectRoom(pair[0], pair[1]);
      if (existingDm !== undefined) {
        return this.listRooms(input.viewerPrincipal).find((r) =>
          r.id === existingDm.id
        )!;
      }
    }

    const existingDm = this.#findExistingDirectRoom(pair[0], pair[1]);
    const nameA = this.#profiles?.profileFace(input.viewerPrincipal)?.name ??
      input.viewerPrincipal;
    const nameB =
      this.#profiles?.profileFace(input.counterpartPrincipal)?.name ??
        input.counterpartPrincipal;
    const id = deriveDeterministicEntityId(
      this.#runtime.spaceDid,
      "room:direct",
      this.#roomMintSeq++,
    );
    const spaceDid = roomSpaceDidFor(id);
    const seedCap = makeEntityCapRef({
      spaceDid,
      entityId: id,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });
    const slug = `dm-${pair[0].slice(-6)}-${pair[1].slice(-6)}`;
    const title = `DM: ${nameA} ↔ ${nameB}`;
    const createdAt = new Date(this.#clockSec++ * 1000).toISOString();

    this.#runtime.dispatchHandler("openDirectRoom", {
      callerDid: input.viewerPrincipal,
      callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      args: {
        counterpartDid: input.counterpartPrincipal,
        title,
        slug,
        createdAt,
        seedCap,
      },
      gestureOverride: this.#normalizeManagerGesture(input.gesture),
      nowMs: this.#clockSec * 1000,
    });

    if (existingDm !== undefined) {
      return this.listRooms(input.viewerPrincipal).find((r) =>
        r.id === existingDm.id
      )!;
    }

    const indexed: IndexedRoomRecord = {
      id,
      spaceDid,
      cellCap: seedCap,
      slug,
      title,
      kind: "direct",
      joinable: false,
      requiresTeamEng: false,
      ownersMayObliterate: false,
      ownerDid: input.viewerPrincipal,
      createdAt,
    };
    this.#roomsById.set(id, indexed);
    this.#roomIdBySlug.set(slug, id);
    this.#roomMembersByRoomId.set(
      id,
      new Map([
        [pair[0], "OWNER"],
        [pair[1], "OWNER"],
      ]),
    );
    this.#catalogStates.set(`${input.viewerPrincipal}:${id}`, "saved");
    this.#writeCatalogForPrincipal(
      input.counterpartPrincipal,
      indexed,
      "saved",
    );

    if (this.#profiles !== undefined) {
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
    if (this.#profiles === undefined) {
      throw new Error("ProfileWorkspace is required to accept room offers");
    }
    const offer = this.#profiles.acceptOffer(
      input.viewerPrincipal,
      input.offerId,
    );
    const room = this.#requireRoom(offer.roomId ?? offer.resourceId);
    const currentAccess = this.#roomMembersByRoomId
      .get(room.id)
      ?.get(input.viewerPrincipal);
    const targetAccess: RoomAccessLevel = currentAccess !== undefined
      ? currentAccess
      : room.kind === "direct"
      ? "OWNER"
      : "WRITE";
    this.setRoomAccess(room.id, input.viewerPrincipal, targetAccess);
    this.#writeCatalogForPrincipal(input.viewerPrincipal, room, "saved");
    return this.listRooms(input.viewerPrincipal).find((r) => r.id === room.id)!;
  }

  /**
   * Dispatches `.wasm` `addMember` (`CHAT_ADD_MEMBER_SURFACE` /
   * `CHAT_ADD_MEMBER_ACTION`), refusing `"direct"` rooms and non-owners.
   */
  addMember(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly targetPrincipal: string;
    readonly accessLevel?: "OWNER" | "WRITE" | "READ";
    readonly gesture?: TrustedChatGestureOverride;
  }): { readonly ok: true; readonly verifyLatencyUs: number } {
    const room = this.#requireRoom(input.roomId);
    const level = input.accessLevel ?? "WRITE";

    const t0 = performance.now();
    try {
      this.#runtime.dispatchHandler("addMember", {
        callerDid: input.actorPrincipal,
        args: {
          roomId: room.id,
          targetDid: input.targetPrincipal,
          accessLevel: level,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (msg.includes("CFC_SPACE_ACCESS_DENIED")) {
        if (room.kind === "direct") {
          throw new Error("Direct chats have a fixed pair of participants.");
        }
        throw new Error(`Only an owner of ${room.id} can add members`);
      }
      throw err;
    }
    const verifyLatencyUs = (performance.now() - t0) * 1000;

    let members = this.#roomMembersByRoomId.get(room.id);
    if (members === undefined) {
      members = new Map();
      this.#roomMembersByRoomId.set(room.id, members);
    }
    members.set(input.targetPrincipal, level);
    this.#revokedMembersByRoomId.get(room.id)?.delete(input.targetPrincipal);
    this.#writeCatalogForPrincipal(input.targetPrincipal, room, "saved");

    if (this.#profiles !== undefined) {
      this.#profiles.deliverOffer({
        actorPrincipalDid: input.actorPrincipal,
        fromPrincipalDid: input.actorPrincipal,
        toPrincipalDid: input.targetPrincipal,
        kind: "fabrichat-room-offer",
        title: `Invited to ${room.title}`,
        resourceId: room.id,
        roomId: room.id,
      });
    }
    return { ok: true, verifyLatencyUs };
  }

  /** Dispatches `.wasm` `joinJoinableRoom` for a cleared viewer. */
  joinRoomByLink(input: {
    readonly viewerPrincipal: string;
    readonly roomId: string;
  }): ChatRoomSummary {
    const room = this.#requireRoom(input.roomId);
    this.#runtime.dispatchHandler("joinJoinableRoom", {
      callerDid: input.viewerPrincipal,
      callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      args: {
        roomId: room.id,
        callerHasTeamEng: this.#hasTeamEng(input.viewerPrincipal),
      },
      nowMs: this.#clockSec++ * 1000,
    });

    let members = this.#roomMembersByRoomId.get(room.id);
    if (members === undefined) {
      members = new Map();
      this.#roomMembersByRoomId.set(room.id, members);
    }
    if (!members.has(input.viewerPrincipal)) {
      members.set(input.viewerPrincipal, "WRITE");
    }
    this.#revokedMembersByRoomId.get(room.id)?.delete(input.viewerPrincipal);
    this.#catalogStates.set(`${input.viewerPrincipal}:${room.id}`, "saved");
    return this.listRooms(input.viewerPrincipal).find((r) => r.id === room.id)!;
  }

  /**
   * Dispatches `.wasm` `sendMessage` (`CHAT_SEND_SURFACE` / `CHAT_SEND_ACTION`)
   * enforcing `SpaceAccess`, `<TrustedSurface>`, `represents-principal`,
   * flat-thread `checkedReply`, cross-space confinement, and `@top/N` NFA
   * extraction inside `.wasm`.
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
    const room = this.#requireRoom(input.roomId);
    this.#ensureJoinableMembership(room, input.senderPrincipal);
    const authorProfile = this.#resolveVerifiedProfileHandle(
      input.senderPrincipal,
      input.selectedProfileId,
    );
    const authorProfileCap = makeEntityCapRef({
      spaceDid: this.#profiles?.tupleStore.spaceDid ?? "did:key:space:profile",
      entityId: authorProfile,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });

    const quotesCap = input.replyToMessageCap ??
      (input.replyToMessageId !== undefined
        ? this.#capForMessageId(room, input.replyToMessageId)
        : null);
    const threadRootCap = input.threadRootCap ??
      (input.threadRootId !== undefined
        ? this.#capForMessageId(room, input.threadRootId)
        : null);

    const id = deriveDeterministicEntityId(
      room.spaceDid,
      "message",
      this.#msgMintSeq++,
    );
    const seedCap = makeEntityCapRef({
      spaceDid: room.spaceDid,
      entityId: id,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });
    const sentAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;
    const attachments = input.attachments !== undefined
      ? [...input.attachments]
      : [];

    try {
      this.#runtime.dispatchHandler("sendMessage", {
        callerDid: input.senderPrincipal,
        args: {
          roomId: room.id,
          body: input.body,
          authorProfileId: authorProfile,
          authorProfileCap,
          attachmentsJson: JSON.stringify(attachments),
          hasAttachment: attachments.length > 0,
          sentAtNsec,
          alsoToMain: input.alsoToMain ?? false,
          quotesCap,
          threadRootCap,
          threadTitle: input.threadTitle ?? null,
          seedCap,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
        counters,
      });
    } catch (err) {
      throw this.#translateWriteAccessError(
        err,
        input.senderPrincipal,
        room.id,
      );
    }

    const cleanBody = input.body.trim();
    const shownIn: ShownIn = threadRootCap !== null
      ? (input.alsoToMain ? "both" : "thread")
      : "main";
    const replyTo: ChatReplyTo | undefined =
      quotesCap !== null || threadRootCap !== null
        ? {
          ...(threadRootCap !== null
            ? {
              thread: threadRootCap.handleId,
              threadCap: threadRootCap,
            }
            : {}),
          ...(quotesCap !== null
            ? {
              quotes: quotesCap.handleId,
              quotesCap,
            }
            : {}),
          shownIn,
        }
        : undefined;

    if (input.threadTitle !== undefined && threadRootCap !== null) {
      this.#threadTitles.set(
        `${room.id}:${threadRootCap.handleId}`,
        input.threadTitle.trim(),
      );
    }

    const projected = this.#runtime.getProjectedTuple("messages", id, {
      viewerDid: input.senderPrincipal,
    });
    const rawMentions = typeof projected?.record.topicMentions === "string"
      ? projected.record.topicMentions
      : "";
    const record: ChatMessageRecord = {
      id,
      entityId: id,
      roomId: room.id,
      roomSpaceDid: room.spaceDid,
      cellCap: seedCap,
      authorProfile,
      body: cleanBody,
      attachments,
      sentAtNsec,
      ...(replyTo !== undefined ? { replyTo } : {}),
      topicMentions: parseTopicMentionsField(rawMentions),
    };
    this.#authoredByMessageId.set(id, input.senderPrincipal);
    this.#indexMessageRecord(record);
    return record;
  }

  /**
   * Dispatches `.wasm` `editMessage` (`CHAT_EDIT_SURFACE` / `CHAT_EDIT_ACTION`)
   * enforcing kernel `authored-by` ownership and rejecting tombstones.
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
    const room = this.#requireRoom(input.roomId);
    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }
    if (
      input.targetCap !== undefined &&
      input.targetCap.targetSpaceDid !== room.spaceDid
    ) {
      this.#requireRoomWriteAccessBeforeCrossSpaceError(
        room.id,
        input.actorPrincipal,
      );
      throw new Error("That message isn't in this chat.");
    }
    const targetId = normalizeEntityId(
      input.targetCap?.handleId ?? input.messageId ?? "",
    );
    const existing = this.#findMessageInRoom(room.id, targetId);
    const editedAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;

    try {
      this.#runtime.dispatchHandler("editMessage", {
        callerDid: input.actorPrincipal,
        args: {
          roomId: room.id,
          messageId: targetId,
          newBody: input.newBody,
          editedAtNsec,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (msg.includes("CFC_SPACE_ACCESS_DENIED")) {
        throw this.#translateWriteAccessError(
          err,
          input.actorPrincipal,
          room.id,
        );
      }
      if (msg.includes("CFC_AUTHORSHIP_VIOLATION")) {
        if (existing === undefined) {
          throw new Error("That message isn't in this chat.");
        }
        if (existing.body === undefined) {
          throw new Error("That message was deleted.");
        }
        throw new Error("Only its author can edit a message.");
      }
      throw err;
    }

    const base = existing!;
    const cleanBody = input.newBody.trim();
    const projected = this.#runtime.getProjectedTuple("messages", base.id, {
      viewerDid: input.actorPrincipal,
    });
    const rawMentions = typeof projected?.record.topicMentions === "string"
      ? projected.record.topicMentions
      : "";
    const updated: ChatMessageRecord = {
      ...base,
      body: cleanBody,
      editedAtNsec,
      topicMentions: parseTopicMentionsField(rawMentions),
    };
    this.#indexMessageRecord(updated);
    return updated;
  }

  /**
   * Dispatches `.wasm` `deleteMessage` (`CHAT_DELETE_SURFACE` /
   * `CHAT_DELETE_ACTION`), leaving a soft-delete tombstone (`body: undefined`)
   * while preserving `authorProfile` and `authored-by`.
   */
  deleteMessage(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatMessageRecord {
    const room = this.#requireRoom(input.roomId);
    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }
    if (
      input.targetCap !== undefined &&
      input.targetCap.targetSpaceDid !== room.spaceDid
    ) {
      this.#requireRoomWriteAccessBeforeCrossSpaceError(
        room.id,
        input.actorPrincipal,
      );
      throw new Error("That message isn't in this chat.");
    }
    const targetId = normalizeEntityId(
      input.targetCap?.handleId ?? input.messageId ?? "",
    );
    const existing = this.#findMessageInRoom(room.id, targetId);
    const editedAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;

    try {
      this.#runtime.dispatchHandler("deleteMessage", {
        callerDid: input.actorPrincipal,
        args: {
          roomId: room.id,
          messageId: targetId,
          editedAtNsec,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (msg.includes("CFC_SPACE_ACCESS_DENIED")) {
        throw this.#translateWriteAccessError(
          err,
          input.actorPrincipal,
          room.id,
        );
      }
      if (msg.includes("CFC_AUTHORSHIP_VIOLATION")) {
        if (existing === undefined) {
          throw new Error("That message isn't in this chat.");
        }
        if (existing.body === undefined) {
          throw new Error("That message was deleted.");
        }
        throw new Error("Only its author can delete a message.");
      }
      throw err;
    }

    const base = existing!;
    this.#retractAllReactionsOnMessage(base.id);
    const updated: ChatMessageRecord = {
      ...base,
      body: undefined,
      attachments: [],
      editedAtNsec,
    };
    this.#indexMessageRecord(updated);
    return updated;
  }

  /**
   * Dispatches `.wasm` `obliterateMessage` (`CHAT_OBLITERATE_SURFACE` /
   * `CHAT_OBLITERATE_ACTION`), clearing both `body` and `authorProfile` and
   * re-stamping kernel `authored-by` to the obliterating actor.
   */
  obliterateMessage(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatMessageRecord {
    const room = this.#requireRoom(input.roomId);
    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }
    if (
      input.targetCap !== undefined &&
      input.targetCap.targetSpaceDid !== room.spaceDid
    ) {
      this.#requireRoomWriteAccessBeforeCrossSpaceError(
        room.id,
        input.actorPrincipal,
      );
      throw new Error("That message isn't in this chat.");
    }
    const targetId = normalizeEntityId(
      input.targetCap?.handleId ?? input.messageId ?? "",
    );
    const existing = this.#findMessageInRoom(room.id, targetId);
    if (
      room.kind === "direct" &&
      input.gesture === undefined &&
      existing !== undefined &&
      existing.authorProfile !== undefined &&
      this.authoredPrincipalOfMessage(existing.id) !== input.actorPrincipal
    ) {
      throw new Error("Only its author can remove a message in this chat.");
    }
    const editedAtNsec = this.#nsecClock;
    this.#nsecClock += 1_000_000n;

    try {
      this.#runtime.dispatchHandler("obliterateMessage", {
        callerDid: input.actorPrincipal,
        args: {
          roomId: room.id,
          messageId: targetId,
          editedAtNsec,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
    } catch (err) {
      throw this.#translateWriteAccessError(err, input.actorPrincipal, room.id);
    }

    const base = existing!;
    this.#retractAllReactionsOnMessage(base.id);
    const updated: ChatMessageRecord = {
      ...base,
      authorProfile: undefined,
      body: undefined,
      attachments: [],
      editedAtNsec,
    };
    this.#authoredByMessageId.set(base.id, input.actorPrincipal);
    this.#indexMessageRecord(updated);
    return updated;
  }

  /**
   * Dispatches `.wasm` `reactMessage` (`CHAT_REACT_SURFACE` /
   * `CHAT_REACT_ACTION`) validating `isSingleEmoji` and live message state.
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
    const room = this.#requireRoom(input.roomId);
    this.#ensureJoinableMembership(room, input.actorPrincipal);
    const authorProfile = this.#resolveVerifiedProfileHandle(
      input.actorPrincipal,
      input.selectedProfileId,
    );
    const targetCap = input.targetCap ??
      this.#capForMessageId(room, input.messageId ?? "");

    const reactionId = deriveDeterministicEntityId(
      room.spaceDid,
      `reaction:${targetCap.handleId}:${input.actorPrincipal}:${input.emoji}`,
      this.#reactionMintSeq++,
    );
    const reactionCap = makeEntityCapRef({
      spaceDid: room.spaceDid,
      entityId: reactionId,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });
    const sentAt = this.#nsecClock;
    this.#nsecClock += 1_000_000n;

    try {
      this.#runtime.dispatchHandler("reactMessage", {
        callerDid: input.actorPrincipal,
        args: {
          roomId: room.id,
          targetCap,
          emoji: input.emoji,
          authorProfileId: authorProfile,
          sentAtNsec: sentAt,
          seedCap: reactionCap,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
    } catch (err) {
      throw this.#translateWriteAccessError(err, input.actorPrincipal, room.id);
    }

    const meta: StoredReactionMeta = {
      reactionId,
      roomId: room.id,
      roomSpaceDid: room.spaceDid,
      messageId: targetCap.handleId,
      emoji: input.emoji,
      issuerDid: input.actorPrincipal,
      authorProfile,
      sentAt,
    };
    this.#reactionsById.set(reactionId, meta);
    let set = this.#reactionIdsByMessageId.get(targetCap.handleId);
    if (set === undefined) {
      set = new Set();
      this.#reactionIdsByMessageId.set(targetCap.handleId, set);
    }
    set.add(reactionId);

    return {
      id: reactionId,
      cellCap: reactionCap,
      targetCap,
      emoji: input.emoji,
      reactorDid: input.actorPrincipal,
      authorProfile,
      sentAt,
    };
  }

  /**
   * Dispatches `.wasm` `unreactMessage` (`CHAT_REACT_SURFACE` /
   * `CHAT_UNREACT_ACTION`) enforcing kernel `authored-by` ownership.
   */
  deleteReaction(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly reactionId: string;
    readonly reactionCap?: CapabilityRef;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): boolean {
    const room = this.#requireRoom(input.roomId);
    if (input.selectedProfileId !== undefined) {
      this.#resolveVerifiedProfileHandle(
        input.actorPrincipal,
        input.selectedProfileId,
      );
    }
    const normalizedId = normalizeEntityId(input.reactionId);
    const meta = this.#reactionsById.get(normalizedId);

    try {
      const out = this.#runtime.dispatchHandler("unreactMessage", {
        callerDid: input.actorPrincipal,
        args: {
          roomId: room.id,
          reactionId: normalizedId,
          reactionCap: input.reactionCap ?? null,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
      if (out.returnValue === true && meta !== undefined) {
        this.#reactionsById.delete(normalizedId);
        this.#reactionIdsByMessageId.get(meta.messageId)?.delete(normalizedId);
      }
      return out.returnValue === true;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (msg.includes("CFC_SPACE_ACCESS_DENIED")) {
        throw this.#translateWriteAccessError(
          err,
          input.actorPrincipal,
          room.id,
        );
      }
      if (msg.includes("CFC_AUTHORSHIP_VIOLATION")) {
        if (meta === undefined || meta.roomSpaceDid !== room.spaceDid) {
          throw new Error("That reaction isn't in this chat.");
        }
        throw new Error("Only the person who reacted can remove a reaction.");
      }
      throw err;
    }
  }

  /** Toggles a single-emoji reaction via `sendReaction()` or `deleteReaction()`. */
  toggleReaction(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly messageId?: string;
    readonly targetCap?: CapabilityRef;
    readonly emoji: string;
    readonly selectedProfileId?: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): { readonly active: boolean; readonly reactionId?: string } {
    const room = this.#requireRoom(input.roomId);
    const targetCap = input.targetCap ??
      this.#capForMessageId(room, input.messageId ?? "");
    const ids = this.#reactionIdsByMessageId.get(targetCap.handleId);
    let existingMineId: string | undefined;
    if (ids !== undefined) {
      for (const id of ids) {
        const meta = this.#reactionsById.get(id);
        if (
          meta !== undefined &&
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
        roomId: room.id,
        reactionId: existingMineId,
        selectedProfileId: input.selectedProfileId,
        gesture: input.gesture,
      });
      return { active: false, reactionId: existingMineId };
    }

    const created = this.sendReaction({
      actorPrincipal: input.actorPrincipal,
      roomId: room.id,
      messageId: targetCap.handleId,
      targetCap,
      emoji: input.emoji,
      selectedProfileId: input.selectedProfileId,
      gesture: input.gesture,
    });
    return { active: true, reactionId: created.id };
  }

  /** Dispatches `.wasm` `retitleRoom` (`CHAT_RETITLE_SURFACE` / `CHAT_RETITLE_ACTION`). */
  setRoomTitle(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly title: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): ChatRoomSummary {
    const room = this.#requireRoom(input.roomId);
    this.#ensureJoinableMembership(room, input.actorPrincipal);
    const currentState =
      this.#catalogStates.get(`${input.actorPrincipal}:${room.id}`) ?? "saved";

    try {
      this.#runtime.dispatchHandler("retitleRoom", {
        callerDid: input.actorPrincipal,
        callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
        args: {
          roomId: room.id,
          title: input.title,
          catalogState: currentState,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
    } catch (err) {
      throw this.#translateWriteAccessError(err, input.actorPrincipal, room.id);
    }

    const clean = input.title.trim();
    this.#roomsById.set(room.id, {
      ...room,
      title: clean,
    });
    this.#catalogStates.set(
      `${input.actorPrincipal}:${room.id}`,
      currentState,
    );
    return this.listRooms(input.actorPrincipal).find((r) => r.id === room.id)!;
  }

  /** Dispatches `.wasm` `retitleThread` (`CHAT_RETITLE_SURFACE` / `CHAT_RETITLE_ACTION`). */
  setThreadTitle(input: {
    readonly actorPrincipal: string;
    readonly roomId: string;
    readonly threadRootId?: string;
    readonly threadRootCap?: CapabilityRef;
    readonly title: string;
    readonly gesture?: TrustedChatGestureOverride;
  }): string {
    const room = this.#requireRoom(input.roomId);
    this.#ensureJoinableMembership(room, input.actorPrincipal);
    const rootCap = input.threadRootCap ??
      this.#capForMessageId(room, input.threadRootId ?? "");

    try {
      this.#runtime.dispatchHandler("retitleThread", {
        callerDid: input.actorPrincipal,
        args: {
          roomId: room.id,
          threadRootCap: rootCap,
          title: input.title,
        },
        gestureOverride: input.gesture,
        nowMs: this.#clockSec++ * 1000,
      });
    } catch (err) {
      throw this.#translateWriteAccessError(err, input.actorPrincipal, room.id);
    }

    const clean = input.title.trim();
    this.#threadTitles.set(`${room.id}:${rootCap.handleId}`, clean);
    return clean;
  }

  /**
   * Verifies that attempting to write without an endorsed `<TrustedSurface>`
   * `planHash` and gesture attestation fails closed inside `PlanBundleRuntime`.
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

  /** Seeds `count` chronological room messages via `PlanBundleRuntime.seedTuples()`. */
  seedBulkMessages(
    roomRef: string,
    count: number,
    counters?: WorkCounters,
  ): number {
    const room = this.#requireRoom(roomRef);
    if (count <= 0) return 0;
    const memberDids = [
      ...(this.#roomMembersByRoomId.get(room.id)?.keys() ?? []),
    ];
    const authors = memberDids.length > 0
      ? memberDids
      : [ALICE_DID, BOB_DID, CHARLIE_DID];
    const profSpaceDid = this.#profiles?.tupleStore.spaceDid ??
      "did:key:space:profile";

    const entries: SeedTupleEntry[] = [];
    const stagedRecords: ChatMessageRecord[] = [];
    const stagedAuthors: string[] = [];

    for (let i = 0; i < count; i++) {
      const seqNum = this.#msgMintSeq++;
      const id = deriveDeterministicEntityId(
        room.spaceDid,
        "message:bulk",
        seqNum,
      );
      const authorDid = authors[i % authors.length];
      const sentAtNsec = this.#nsecClock;
      this.#nsecClock += 1_000_000n;
      const body = `Historical message #${seqNum}: relational window check`;
      const msgCap = messageCapRef(room.spaceDid, id);
      const profCap = makeEntityCapRef({
        spaceDid: profSpaceDid,
        entityId: authorDid,
        right: "read",
        linkConfId: PUBLIC_CONF,
      });

      entries.push({
        relation: "messages",
        primaryKey: id,
        values: {
          msgId: id,
          roomId: room.id,
          roomCap: room.cellCap,
          msgCap,
          authorDid,
          authorProfileId: authorDid,
          authorProfileCap: profCap,
          body,
          sentAtNsec,
          editedAtNsec: null,
          quotesCap: null,
          threadRootCap: null,
          shownIn: "main",
          topicMentions: "",
          attachmentsJson: "[]",
        },
        actorDid: authorDid,
      });
      stagedRecords.push({
        id,
        entityId: id,
        roomId: room.id,
        roomSpaceDid: room.spaceDid,
        cellCap: msgCap,
        authorProfile: authorDid,
        body,
        attachments: [],
        sentAtNsec,
        topicMentions: [],
      });
      stagedAuthors.push(authorDid);
    }

    this.#runtime.seedTuples(entries, counters);
    for (let i = 0; i < stagedRecords.length; i++) {
      this.#authoredByMessageId.set(stagedRecords[i].id, stagedAuthors[i]);
      this.#indexMessageRecord(stagedRecords[i]);
    }
    return count;
  }

  /**
   * Materializes the bounded `O(K)` room view for `viewerPrincipal`, resolving
   * stand-off `Reactions` through `PlanBundleRuntime` `messageReactions`.
   */
  getRoomView(
    roomRef: string,
    viewerPrincipal: string,
    options?: ChatRoomViewOptions,
  ): ChatRoomView {
    const room = this.#requireRoom(roomRef);
    const accessLevel = this.#effectiveRoomAccess(room, viewerPrincipal);
    if (accessLevel === "NONE") {
      return {
        status: "refused",
        reason: room.requiresTeamEng && !this.#hasTeamEng(viewerPrincipal)
          ? `Room ${room.id} requires TeamEng clearance`
          : `Principal ${viewerPrincipal} is not authorized to read ${room.id}`,
      };
    }

    const canSend = accessLevel === "OWNER" || accessLevel === "WRITE";
    const isViewerOwner = accessLevel === "OWNER";
    const ownersMayOblit = room.ownersMayObliterate;

    const roomMembers = this.#roomMembersByRoomId.get(room.id);
    const memberDids = roomMembers !== undefined ? [...roomMembers.keys()] : [];
    const roomMsgs = this.#messagesByRoomId.get(room.id) ?? [];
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
    const authorCounts = this.#roomAuthorCounts.get(room.id);
    if (authorCounts !== undefined) {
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
      const pAccess = this.#effectiveRoomAccess(room, p.principal);
      return {
        principalDid: p.principal,
        name: face?.name ?? p.principal,
        ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
        sameNameMark: marks[p.principal] ?? "",
        isOwner: pAccess === "OWNER",
        accessLevel: pAccess,
      };
    });

    const roomThreadStats = this.#threadStatsByRoomId.get(room.id);

    const allMessages: ChatMessageView[] = windowMsgs.map((record) => {
      const authoredPrincipal = this.#authoredByMessageId.get(record.id) ??
        this.authoredPrincipalOfMessage(record.id);
      const authorProfileId = record.authorProfile;
      const authorFace = authorProfileId !== undefined
        ? resolveFace(authorProfileId)
        : undefined;
      const authorOwnerDid = authorProfileId !== undefined
        ? resolveOwnerDidOfProfile(authorProfileId)
        : undefined;
      const authorName = authorProfileId !== undefined
        ? (authorFace?.name ?? authorOwnerDid ?? authorProfileId)
        : "Removed user";
      const displayBody = bodyText(record);
      const quotedRaw = record.replyTo?.quotes !== undefined
        ? this.#findMessageInRoom(room.id, record.replyTo.quotes)
        : undefined;
      const quotedProfileId = quotedRaw?.authorProfile;
      const quotedAuthorName = quotedProfileId !== undefined
        ? (resolveFace(quotedProfileId)?.name ??
          resolveOwnerDidOfProfile(quotedProfileId))
        : "Removed user";

      let reactions: readonly ChatReactionTally[] = [];
      const activeReactionSet = this.#reactionIdsByMessageId.get(record.id);
      if (
        record.body !== undefined &&
        activeReactionSet !== undefined &&
        activeReactionSet.size > 0
      ) {
        const reactRes = this.#runtime.queryView("messageReactions", {
          queryId: `fabrichat:reactions:${record.id}`,
          viewerDid: viewerPrincipal,
          lookupKey: record.id,
          rowMode: "cleared",
          nowMs: this.#clockSec * 1000,
        });
        const rawReacts: ChatReaction[] = [];
        if (reactRes.status === "ok") {
          for (const row of reactRes.rows) {
            for (const match of row.aspectMatches ?? []) {
              if (typeof match.value !== "string") continue;
              const parsed = parseReactionPayload(
                match.value,
                "reaction-unknown",
              );
              if (parsed !== undefined) {
                rawReacts.push(parsed);
              }
            }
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
        `${room.id}:${record.id}`,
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
        kind: room.kind,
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
        authorSameNameMark: authorOwnerDid !== undefined
          ? (marks[authorOwnerDid] ?? "")
          : "",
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
      if (root !== undefined) {
        if (threads[root] === undefined) threads[root] = [];
        threads[root].push(msg);
      }
      if (msg.threadTitle !== undefined) {
        threadTitles[msg.record.id] = msg.threadTitle;
      }
    }

    const catalogState =
      this.#catalogStates.get(`${viewerPrincipal}:${room.id}`) ?? "saved";

    return {
      status: "ok",
      room: this.#buildRoomSummary(room, catalogState),
      accessLevel,
      canSend,
      participants,
      mainMessages,
      allMessages,
      threads,
      threadTitles,
    };
  }

  #normalizeManagerGesture(
    override: TrustedChatGestureOverride | undefined,
  ): TrustedChatGestureOverride | undefined {
    if (
      override?.planHash !== undefined &&
      override.planHash === this.#managerBundle.planHash
    ) {
      return { ...override, planHash: this.#runtime.planHash };
    }
    return override;
  }

  #translateWriteAccessError(
    err: unknown,
    principalDid: string,
    roomId: string,
  ): unknown {
    const msg = err instanceof Error ? err.message : String(err);
    if (msg.includes("CFC_SPACE_ACCESS_DENIED")) {
      return new Error(
        `Principal ${principalDid} lacks WRITE access on room ${roomId}`,
      );
    }
    return err;
  }

  #effectiveRoomAccess(
    room: IndexedRoomRecord,
    principalDid: string,
  ): RoomAccessLevel {
    if (this.#revokedMembersByRoomId.get(room.id)?.has(principalDid) === true) {
      return "NONE";
    }
    const explicit = this.#roomMembersByRoomId.get(room.id)?.get(principalDid);
    if (explicit !== undefined) {
      return explicit;
    }
    if (
      room.joinable &&
      room.kind !== "direct" &&
      (!room.requiresTeamEng || this.#hasTeamEng(principalDid))
    ) {
      return "WRITE";
    }
    return "NONE";
  }

  #ensureJoinableMembership(
    room: IndexedRoomRecord,
    principalDid: string,
  ): void {
    if (this.#revokedMembersByRoomId.get(room.id)?.has(principalDid) === true) {
      return;
    }
    const explicit = this.#roomMembersByRoomId.get(room.id)?.get(principalDid);
    if (explicit !== undefined) {
      return;
    }
    if (
      room.joinable &&
      room.kind !== "direct" &&
      (!room.requiresTeamEng || this.#hasTeamEng(principalDid))
    ) {
      this.joinRoomByLink({
        viewerPrincipal: principalDid,
        roomId: room.id,
      });
    }
  }

  #requireRoomWriteAccessBeforeCrossSpaceError(
    roomId: string,
    principalDid: string,
  ): void {
    const room = this.#roomsById.get(roomId);
    const level = room !== undefined
      ? this.#effectiveRoomAccess(room, principalDid)
      : "NONE";
    if (level !== "OWNER" && level !== "WRITE") {
      throw new Error(
        `Principal ${principalDid} lacks WRITE access on room ${roomId}`,
      );
    }
  }

  #writeCatalogForPrincipal(
    principalDid: string,
    room: IndexedRoomRecord,
    state: "saved" | "archived",
  ): void {
    this.#runtime.dispatchHandler("setCatalogState", {
      callerDid: principalDid,
      callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      args: {
        roomId: room.id,
        roomCap: room.cellCap,
        state,
        lastTitle: room.title,
      },
      nowMs: this.#clockSec++ * 1000,
    });
    this.#catalogStates.set(`${principalDid}:${room.id}`, state);
  }

  #findExistingDirectRoom(
    principalA: string,
    principalB: string,
  ): IndexedRoomRecord | undefined {
    for (const room of this.#roomsById.values()) {
      if (room.kind !== "direct") continue;
      const members = this.#roomMembersByRoomId.get(room.id);
      if (
        members !== undefined &&
        members.size === 2 &&
        members.has(principalA) &&
        members.has(principalB)
      ) {
        return room;
      }
    }
    return undefined;
  }

  #resolveRoomId(roomRef: string): string {
    const clean = normalizeEntityId(roomRef);
    if (this.#roomsById.has(clean)) return clean;
    const bySlug = this.#roomIdBySlug.get(clean);
    if (bySlug !== undefined) return bySlug;
    return clean;
  }

  #requireRoom(roomRef: string): IndexedRoomRecord {
    const roomId = this.#resolveRoomId(roomRef);
    const room = this.#roomsById.get(roomId);
    if (room === undefined) {
      throw new Error(`Room ${roomRef} not found`);
    }
    return room;
  }

  #capForMessageId(
    room: IndexedRoomRecord,
    rawMessageId: string,
  ): CapabilityRef {
    const cleanId = normalizeEntityId(rawMessageId);
    const loc = this.#messageLocById.get(cleanId);
    const targetSpaceDid = loc !== undefined
      ? roomSpaceDidFor(loc.roomId)
      : room.spaceDid;
    return messageCapRef(targetSpaceDid, cleanId);
  }

  #findMessageInRoom(
    roomId: string,
    rawMessageId: string,
  ): ChatMessageRecord | undefined {
    const cleanId = normalizeEntityId(rawMessageId);
    const loc = this.#messageLocById.get(cleanId);
    if (loc === undefined || loc.roomId !== roomId) return undefined;
    return this.#messagesByRoomId.get(roomId)?.[loc.index];
  }

  #buildRoomSummary(
    room: IndexedRoomRecord,
    catalogState: "saved" | "archived",
  ): ChatRoomSummary {
    const members = this.#roomMembersByRoomId.get(room.id);
    const memberDids = members !== undefined ? [...members.keys()] : [];
    return {
      id: room.id,
      entityId: room.id,
      spaceDid: room.spaceDid,
      cellCap: room.cellCap,
      slug: room.slug,
      title: room.title,
      kind: room.kind,
      joinable: room.joinable,
      requiresTeamEng: room.requiresTeamEng,
      ownersMayObliterate: room.ownersMayObliterate,
      ownerDid: room.ownerDid,
      memberDids,
      catalogState,
      messageCount: this.#messagesByRoomId.get(room.id)?.length ?? 0,
      createdAt: room.createdAt,
    };
  }

  #hasTeamEng(principalDid: string): boolean {
    if (this.#profiles !== undefined) {
      return this.#profiles.hasTeamEngClearance(principalDid);
    }
    return principalDid === ALICE_DID || principalDid === BOB_DID;
  }

  #resolveVerifiedProfileHandle(
    actorPrincipal: string,
    selectedProfileId?: string,
  ): string {
    if (this.#profiles === undefined) {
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

  #retractAllReactionsOnMessage(messageId: string): void {
    const ids = this.#reactionIdsByMessageId.get(messageId);
    if (ids === undefined || ids.size === 0) return;
    for (const reactionId of [...ids]) {
      const meta = this.#reactionsById.get(reactionId);
      const issuerDid = this.authoredPrincipalOfReaction(reactionId) ??
        meta?.issuerDid;
      if (issuerDid !== undefined) {
        try {
          this.#runtime.dispatchHandler("purgeReactionOnTombstone", {
            callerDid: issuerDid,
            args: { reactionId },
            nowMs: this.#clockSec++ * 1000,
          });
        } catch {
          // Ignore already-retracted statements.
        }
      }
      this.#reactionsById.delete(reactionId);
      ids.delete(reactionId);
    }
  }

  #adjustRoomAuthorCount(
    roomId: string,
    authorProfile: string | undefined,
    delta: number,
  ): void {
    if (authorProfile === undefined) return;
    let map = this.#roomAuthorCounts.get(roomId);
    if (map === undefined) {
      map = new Map();
      this.#roomAuthorCounts.set(roomId, map);
    }
    const next = (map.get(authorProfile) ?? 0) + delta;
    if (next <= 0) map.delete(authorProfile);
    else map.set(authorProfile, next);
  }

  #indexMessageRecord(record: ChatMessageRecord): void {
    const existingLoc = this.#messageLocById.get(record.id);
    if (existingLoc !== undefined) {
      const roomArr = this.#messagesByRoomId.get(existingLoc.roomId);
      if (roomArr !== undefined) {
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
    if (roomArr === undefined) {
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
    if (threadRoot !== undefined) {
      let roomThreads = this.#threadStatsByRoomId.get(record.roomId);
      if (roomThreads === undefined) {
        roomThreads = new Map();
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

  #hydrateFromRuntime(): void {
    this.#roomsById.clear();
    this.#roomIdBySlug.clear();
    this.#roomMembersByRoomId.clear();
    this.#revokedMembersByRoomId.clear();
    this.#messagesByRoomId.clear();
    this.#messageLocById.clear();
    this.#authoredByMessageId.clear();
    this.#roomAuthorCounts.clear();
    this.#threadStatsByRoomId.clear();
    this.#threadTitles.clear();
    this.#reactionsById.clear();
    this.#reactionIdsByMessageId.clear();

    const readOpts = {
      viewerDid: ALICE_DID,
      viewerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
    };

    for (const rt of this.#runtime.scanProjectedRelation("rooms", readOpts)) {
      const id = rt.primaryKey;
      const spaceDid = typeof rt.record.roomSpaceDid === "string"
        ? rt.record.roomSpaceDid
        : roomSpaceDidFor(id);
      const cap = rt.record.roomCap;
      const cellCap = isCapValue(cap)
        ? cap
        : makeEntityCapRef({ spaceDid, entityId: id });
      const slug = typeof rt.record.slug === "string" ? rt.record.slug : id;
      const kind = toRoomKind(
        typeof rt.record.kind === "string" ? rt.record.kind : "group",
      );
      const indexed: IndexedRoomRecord = {
        id,
        spaceDid,
        cellCap,
        slug,
        title: typeof rt.record.title === "string" ? rt.record.title : slug,
        kind,
        joinable: rt.record.joinable === true,
        requiresTeamEng: rt.record.requiresTeamEng === true,
        ownersMayObliterate: rt.record.ownersMayObliterate === true,
        ownerDid: typeof rt.record.ownerDid === "string"
          ? rt.record.ownerDid
          : ALICE_DID,
        createdAt: typeof rt.record.createdAt === "string"
          ? rt.record.createdAt
          : "",
      };
      this.#roomsById.set(id, indexed);
      this.#roomIdBySlug.set(slug, id);
      this.#roomMintSeq += 1;
    }

    for (
      const rm of this.#runtime.scanProjectedRelation("roomMembers", readOpts)
    ) {
      const roomId = typeof rm.record.roomId === "string"
        ? rm.record.roomId
        : "";
      const principalDid = typeof rm.record.principalDid === "string"
        ? rm.record.principalDid
        : "";
      const level = toAccessLevel(
        typeof rm.record.accessLevel === "string"
          ? rm.record.accessLevel
          : "NONE",
      );
      if (
        roomId.length === 0 || principalDid.length === 0 || level === "NONE"
      ) {
        continue;
      }
      let map = this.#roomMembersByRoomId.get(roomId);
      if (map === undefined) {
        map = new Map();
        this.#roomMembersByRoomId.set(roomId, map);
      }
      map.set(principalDid, level);
    }

    for (
      const ti of this.#runtime.scanProjectedRelation("threadInfo", readOpts)
    ) {
      const key = ti.primaryKey;
      const title = typeof ti.record.title === "string" ? ti.record.title : "";
      if (title.length > 0) {
        this.#threadTitles.set(key, title);
      }
    }

    const byRoom = new Map<string, ChatMessageRecord[]>();
    for (
      const mt of this.#runtime.scanProjectedRelation("messages", readOpts)
    ) {
      const id = mt.primaryKey;
      const roomId = typeof mt.record.roomId === "string"
        ? mt.record.roomId
        : "";
      const roomSpaceDid = roomSpaceDidFor(roomId);
      const rawMsgCap = mt.record.msgCap;
      const cellCap = isCapValue(rawMsgCap)
        ? rawMsgCap
        : messageCapRef(roomSpaceDid, id);
      const authorProfile = typeof mt.record.authorProfileId === "string"
        ? mt.record.authorProfileId
        : undefined;
      const body = typeof mt.record.body === "string"
        ? mt.record.body
        : undefined;
      const sentAtNsec = typeof mt.record.sentAtNsec === "bigint"
        ? mt.record.sentAtNsec
        : 0n;
      if (sentAtNsec >= this.#nsecClock) {
        this.#nsecClock = sentAtNsec + 1_000_000n;
      }
      const editedAtNsec = typeof mt.record.editedAtNsec === "bigint"
        ? mt.record.editedAtNsec
        : undefined;
      const quotesCap = isCapValue(mt.record.quotesCap)
        ? mt.record.quotesCap
        : undefined;
      const threadCap = isCapValue(mt.record.threadRootCap)
        ? mt.record.threadRootCap
        : undefined;
      const shownIn = toShownIn(
        typeof mt.record.shownIn === "string" ? mt.record.shownIn : "main",
      );
      const replyTo: ChatReplyTo | undefined =
        quotesCap !== undefined || threadCap !== undefined
          ? {
            ...(threadCap !== undefined
              ? { thread: threadCap.handleId, threadCap }
              : {}),
            ...(quotesCap !== undefined
              ? { quotes: quotesCap.handleId, quotesCap }
              : {}),
            shownIn,
          }
          : undefined;

      const rec: ChatMessageRecord = {
        id,
        entityId: id,
        roomId,
        roomSpaceDid,
        cellCap,
        authorProfile,
        body,
        attachments: typeof mt.record.attachmentsJson === "string"
          ? parseStringArray(mt.record.attachmentsJson)
          : [],
        sentAtNsec,
        ...(editedAtNsec !== undefined ? { editedAtNsec } : {}),
        ...(replyTo !== undefined ? { replyTo } : {}),
        topicMentions: typeof mt.record.topicMentions === "string"
          ? parseTopicMentionsField(mt.record.topicMentions)
          : [],
      };
      const authored = this.#runtime.authoredPrincipalOf("messages", id);
      if (authored !== undefined) {
        this.#authoredByMessageId.set(id, authored);
      }
      let list = byRoom.get(roomId);
      if (list === undefined) {
        list = [];
        byRoom.set(roomId, list);
      }
      list.push(rec);
      this.#msgMintSeq += 1;
    }

    for (const list of byRoom.values()) {
      list.sort((a, b) =>
        a.sentAtNsec < b.sentAtNsec ? -1 : a.sentAtNsec > b.sentAtNsec ? 1 : 0
      );
      for (const rec of list) {
        this.#indexMessageRecord(rec);
      }
    }

    for (
      const rx of this.#runtime.scanProjectedRelation("reactions", readOpts)
    ) {
      const reactionId = rx.primaryKey;
      const targetCap = rx.record.targetCap;
      if (!isCapValue(targetCap)) continue;
      const roomSpaceDid = typeof rx.record.roomSpaceDid === "string"
        ? rx.record.roomSpaceDid
        : targetCap.targetSpaceDid;
      const loc = this.#messageLocById.get(targetCap.handleId);
      const roomId = loc?.roomId ?? "";
      const emoji = typeof rx.record.emoji === "string" ? rx.record.emoji : "";
      const issuerDid = typeof rx.record.issuerDid === "string"
        ? rx.record.issuerDid
        : "";
      const authorProfile = typeof rx.record.authorProfileId === "string" &&
          rx.record.authorProfileId.length > 0
        ? rx.record.authorProfileId
        : undefined;
      const sentAt = typeof rx.record.sentAtNsec === "bigint"
        ? rx.record.sentAtNsec
        : 0n;
      this.#reactionsById.set(reactionId, {
        reactionId,
        roomId,
        roomSpaceDid,
        messageId: targetCap.handleId,
        emoji,
        issuerDid,
        ...(authorProfile !== undefined ? { authorProfile } : {}),
        sentAt,
      });
      let set = this.#reactionIdsByMessageId.get(targetCap.handleId);
      if (set === undefined) {
        set = new Set();
        this.#reactionIdsByMessageId.set(targetCap.handleId, set);
      }
      set.add(reactionId);
      this.#reactionMintSeq += 1;
    }
  }

  #createGroupRoomInternal(
    input: {
      readonly creatorPrincipal: string;
      readonly title: string;
      readonly memberPrincipals?: readonly string[];
      readonly joinable?: boolean;
      readonly requiresTeamEng?: boolean;
      readonly ownersMayObliterate?: boolean;
      readonly slug?: string;
      readonly gesture?: TrustedChatGestureOverride;
    },
    deliverInboxOffers: boolean,
  ): ChatRoomSummary {
    const clean = input.title.trim();
    const id = deriveDeterministicEntityId(
      this.#runtime.spaceDid,
      "room:group",
      this.#roomMintSeq++,
    );
    const spaceDid = roomSpaceDidFor(id);
    const seedCap = makeEntityCapRef({
      spaceDid,
      entityId: id,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });
    const slug = input.slug ??
      clean.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
    const joinable = input.joinable ?? false;
    const requiresTeamEng = input.requiresTeamEng ?? false;
    const ownersMayOblit = ownersMayObliterateIn(
      "group",
      input.ownersMayObliterate,
    );
    const createdAt = new Date(this.#clockSec++ * 1000).toISOString();

    this.#runtime.dispatchHandler("createRoom", {
      callerDid: input.creatorPrincipal,
      callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      args: {
        title: input.title,
        slug,
        joinable,
        requiresTeamEng,
        ownersMayObliterate: ownersMayOblit,
        createdAt,
        seedCap,
      },
      gestureOverride: this.#normalizeManagerGesture(input.gesture),
      nowMs: this.#clockSec * 1000,
    });

    const indexed: IndexedRoomRecord = {
      id,
      spaceDid,
      cellCap: seedCap,
      slug,
      title: clean,
      kind: "group",
      joinable,
      requiresTeamEng,
      ownersMayObliterate: ownersMayOblit,
      ownerDid: input.creatorPrincipal,
      createdAt,
    };
    this.#roomsById.set(id, indexed);
    this.#roomIdBySlug.set(slug, id);
    const membersMap = new Map<string, "OWNER" | "WRITE" | "READ">([
      [input.creatorPrincipal, "OWNER"],
    ]);
    this.#roomMembersByRoomId.set(id, membersMap);
    this.#catalogStates.set(`${input.creatorPrincipal}:${id}`, "saved");

    const members = Array.from(
      new Set([input.creatorPrincipal, ...(input.memberPrincipals ?? [])]),
    );
    for (const m of members) {
      if (m === input.creatorPrincipal) continue;
      this.setRoomAccess(id, m, "WRITE");
      this.#writeCatalogForPrincipal(m, indexed, "saved");
      if (deliverInboxOffers && this.#profiles !== undefined) {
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
    return this.listRooms(input.creatorPrincipal).find((r) => r.id === id)!;
  }

  #seedInitialRooms(): void {
    const general = this.#createGroupRoomInternal(
      {
        creatorPrincipal: ALICE_DID,
        title: "Common Fabric General",
        slug: "fabrichat-general",
        memberPrincipals: [BOB_DID, CHARLIE_DID],
        joinable: true,
        requiresTeamEng: false,
      },
      false,
    );

    const cfcWg = this.#createGroupRoomInternal(
      {
        creatorPrincipal: ALICE_DID,
        title: "Compiler & CFC Working Group",
        slug: "compiler-cfc-wg",
        memberPrincipals: [BOB_DID],
        joinable: false,
        requiresTeamEng: true,
      },
      false,
    );

    const dmId = deriveDeterministicEntityId(
      this.#runtime.spaceDid,
      "room:seed:dm-alice-bob",
      this.#roomMintSeq++,
    );
    const dmSpaceDid = roomSpaceDidFor(dmId);
    const dmCap = makeEntityCapRef({
      spaceDid: dmSpaceDid,
      entityId: dmId,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });
    const dmTitle = "DM: Alice Chen ↔ Bob Rivera";
    const dmSlug = "dm-alice-bob";
    const dmCreatedAt = new Date(this.#clockSec++ * 1000).toISOString();
    this.#runtime.dispatchHandler("openDirectRoom", {
      callerDid: ALICE_DID,
      callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      args: {
        counterpartDid: BOB_DID,
        title: dmTitle,
        slug: dmSlug,
        createdAt: dmCreatedAt,
        seedCap: dmCap,
      },
      nowMs: this.#clockSec * 1000,
    });
    const dmIndexed: IndexedRoomRecord = {
      id: dmId,
      spaceDid: dmSpaceDid,
      cellCap: dmCap,
      slug: dmSlug,
      title: dmTitle,
      kind: "direct",
      joinable: false,
      requiresTeamEng: false,
      ownersMayObliterate: false,
      ownerDid: ALICE_DID,
      createdAt: dmCreatedAt,
    };
    this.#roomsById.set(dmId, dmIndexed);
    this.#roomIdBySlug.set(dmSlug, dmId);
    this.#roomMembersByRoomId.set(
      dmId,
      new Map([
        [ALICE_DID, "OWNER"],
        [BOB_DID, "OWNER"],
      ]),
    );
    this.#catalogStates.set(`${ALICE_DID}:${dmId}`, "saved");
    this.#writeCatalogForPrincipal(BOB_DID, dmIndexed, "saved");

    const m1 = this.sendMessage({
      senderPrincipal: ALICE_DID,
      roomId: general.id,
      body: "Welcome to #fabrichat-general! Track the compiler RFC in @top/1.",
    });
    this.sendMessage({
      senderPrincipal: BOB_DID,
      roomId: general.id,
      body: "Where should we eat today? Lunch Poll has 4 spots live!",
      replyToMessageId: m1.id,
      threadRootId: m1.id,
      threadTitle: "Lunch & Runtime Kickoff",
      alsoToMain: true,
    });
    this.toggleReaction({
      actorPrincipal: CHARLIE_DID,
      roomId: general.id,
      messageId: m1.id,
      emoji: "🎉",
    });

    this.sendMessage({
      senderPrincipal: ALICE_DID,
      roomId: cfcWg.id,
      body: "TeamEng sync: check @top/4 and §8.17 SkipAuditRecord coverage.",
    });
    this.sendMessage({
      senderPrincipal: BOB_DID,
      roomId: dmId,
      body: "Hey Alice, ready to review the Lunch Poll keyed vote burst?",
    });
  }

  //
  // Static members
  //

  /** Compiles `fabrichat-manager.tsx` & `fabrichat-room.tsx` into a workspace. */
  static async create(options?: {
    readonly profiles?: CompiledProfileWorkspace;
    readonly spaceDid?: string;
    readonly dbPath?: string;
  }): Promise<CompiledFabriChatWorkspace> {
    const managerBundle = compilePatternSource({
      file: "patterns/fabrichat-manager.tsx",
      sourceText: FABRICHAT_MANAGER_PATTERN_SOURCE,
      patternName: "FabriChatManager",
    });
    const roomBundle = compilePatternSource({
      file: "patterns/fabrichat-room.tsx",
      sourceText: FABRICHAT_ROOM_PATTERN_SOURCE,
      patternName: "FabriChatRoom",
    });
    const runtime = await PlanBundleRuntime.create({
      bundle: roomBundle,
      spaceDid: options?.spaceDid ?? "did:key:space:fabrichat",
      dbPath: options?.dbPath ?? ":memory:",
      confidentialityAtomsById: {
        [TEAM_ENG_CONF]: [TEAM_ENG_ATOM],
        [OWNER_PRIVATE_CONF]: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      },
    });
    return new CompiledFabriChatWorkspace({
      runtime,
      managerBundle,
      profiles: options?.profiles,
    });
  }
}
