/**
 * Faithful `LunchPoll` ("Where should we eat?") pattern module and compiled
 * relational workspace featuring 3-color voting, fewest-reds-then-most-greens
 * winner selection, keyed single-tuple casts in `WasmCoreEngine`,
 * `<TrustedSurface>` participant join attestation with `represents-principal`,
 * `authored-by` kernel vote anti-spoofing, `IsAdmin` CFC integrity floor checks
 * on host mutations, initials disambiguation, and `#now/300` timezone rollover.
 */

import {
  type ActorContext,
  createRowLabelHeader,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import { SqliteTupleStore } from "../store/mod.ts";
import type {
  CommitWaveInput,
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
import { encodeBinaryTuple, WasmCoreEngine } from "../vm/mod.ts";
import {
  authoredByAtom,
  hydratePersistedIntegTable,
  isAdminAtom,
  readPrincipalClaimFromInteg,
  recordTupleIntegPrincipal,
  representsPrincipalAtom,
} from "./entity-id.ts";
import {
  ALICE_DID,
  BOB_DID,
  CHARLIE_DID,
  type CompiledProfileWorkspace,
} from "./profile-home.ts";

/** Reviewed `<TrustedSurface>` surface & action IDs for `LunchPoll`. */
export const LUNCH_POLL_SURFACE = "LunchPollBoard";
export const LUNCH_POLL_JOIN_ACTION = "JoinPoll";
export const LUNCH_POLL_VOTE_ACTION = "CastKeyedVote";

/** Optional `<TrustedSurface>` gesture overrides for negative security tests. */
export interface TrustedPollGestureOverride {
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

  /** Override visual chrome properties (`dwellMs`, `opacity`, etc.). */
  readonly visualState?: Partial<TrustedChromeVisualState>;

  /** Override gesture nonce for replay testing. */
  readonly gestureNonce?: string;

  /** When `true`, skips `<TrustedSurface>` attestation and fails closed. */
  readonly bypassTrustedSurface?: boolean;
}

/** Lunch Poll earthy theme copied from `patterns/apps/lunch-poll/main.tsx`. */
export const POLL_THEME = {
  fontFamily:
    "'Avenir Next', 'Segoe UI', -apple-system, BlinkMacSystemFont, system-ui, sans-serif",
  borderRadius: "8px",
  density: "comfortable" as const,
  colorScheme: "light" as const,
  colors: {
    primary: "#2f6f4e",
    primaryForeground: "#ffffff",
    secondary: "#3b4a6b",
    secondaryForeground: "#ffffff",
    background: "#f1f5ef",
    surface: "#ffffff",
    surfaceHover: "#f6faf4",
    text: "#1d2a1f",
    textMuted: "#5d6f63",
    border: "#cbd9cf",
    borderMuted: "#e2ebe5",
    accent: "#c2573a",
    accentForeground: "#ffffff",
    success: "#2f8a64",
    successForeground: "#ffffff",
    error: "#a33b35",
    errorForeground: "#ffffff",
    warning: "#b27722",
    warningForeground: "#ffffff",
  },
} as const;

/** Three-color vote spectrum. */
export type VoteColor = "green" | "yellow" | "red";

/** Swatch hex codes copied from `patterns/apps/lunch-poll/main.tsx`. */
export const VOTE_SWATCH: Readonly<Record<VoteColor, string>> = {
  green: "#2f8a64",
  yellow: "#d4a82f",
  red: "#a33b35",
};

/** Participant avatar colors copied from `participant-identity-card.tsx`. */
export const PLAYER_COLORS: readonly string[] = [
  "#2f8a64",
  "#c2573a",
  "#3b4a6b",
  "#a33b35",
  "#b27722",
  "#7c3aed",
];

/** Exact message shown when a viewer without a `#profile` presses Join. */
export const JOIN_NEEDS_PROFILE =
  "Join needs a resolved profile — create or pick one first.";

/** Maximum recent visits retained in the "Recently eaten" panel. */
export const MAX_HISTORY = 8;

/** Option row in a Lunch Poll board. */
export interface PollOption {
  readonly id: string;
  readonly title: string;
  readonly order: number;
  readonly addedByName: string;
}

/** Joined participant stored on the roster via their profile DID cell ref. */
export interface PollParticipant {
  readonly id: string;
  readonly profileDid: string;
  readonly name: string;
  readonly avatar?: string;
  readonly initials: string;
  readonly color: string;
  readonly isHost: boolean;
}

/** Single keyed vote stored under `voteKeyFor(profileDid, optionId)`. */
export interface PollVoteRecord {
  readonly voteKey: string;
  readonly profileDid: string;
  readonly optionId: string;
  readonly voteType: VoteColor;
  readonly castAt: number;
}

/** Frozen snapshot of one active vote captured when logging a visit. */
export interface VoteSnapshot {
  readonly voter: string;
  readonly voterProfileDid: string;
  readonly optionTitle: string;
  readonly color: VoteColor;
}

/** Logged restaurant visit stored in "Recently eaten". */
export interface HistoryEntry {
  readonly id: string;
  readonly optionId: string;
  readonly title: string;
  readonly wentAt: string;
  readonly votes: readonly VoteSnapshot[];
}

/** Aggregated stats per restaurant across `HistoryEntry[]`. */
export interface PlaceStat {
  readonly title: string;
  readonly visits: number;
  readonly greens: number;
  readonly yellows: number;
  readonly reds: number;
}

/** Voter detail chip rendered on a `PollOptionCard`. */
export interface OptionVoterChip {
  readonly profileDid: string;
  readonly name: string;
  readonly avatar?: string;
  readonly initials: string;
  readonly color: string;
  readonly voteType: VoteColor;
}

/** Per-option tally computed for the active calendar day. */
export interface OptionTally {
  readonly option: PollOption;
  readonly greens: number;
  readonly yellows: number;
  readonly reds: number;
  readonly totalVotes: number;
  readonly voters: readonly OptionVoterChip[];
  readonly viewerVote?: VoteColor;
}

/** Ranked option plus today's overall board view & frontier metadata. */
export interface LunchPollBoardView {
  readonly title: string;
  readonly todayDate: string;
  readonly timeZone: string;
  readonly frontierHit: boolean;
  readonly walRecordsWritten: number;
  readonly hostDid?: string;
  readonly winner?: OptionTally;
  readonly options: readonly OptionTally[];
  readonly participants: readonly PollParticipant[];
  readonly history: readonly HistoryEntry[];
  readonly lunchStats: readonly PlaceStat[];
  readonly joinMessage?: string;
}

/** Result of a single keyed vote cast / recast / toggle operation. */
export interface CastVoteResult {
  readonly voteKey: string;
  readonly action: "cast" | "recast" | "cleared";
  readonly counters: WorkCounters;
}

/** Canonical primary key for keyed per-(profile, option) vote cells. */
export function voteKeyFor(profileDid: string, optionId: string): string {
  return JSON.stringify([profileDid, optionId]);
}

const COMBINING_MARK = /\p{Mark}/u;
const ZERO_WIDTH_JOINER = "\u200D";

function displayCharactersOf(value: string): string[] {
  const codePoints = Array.from(value);
  const characters: string[] = [];
  for (let index = 0; index < codePoints.length; index++) {
    let character = codePoints[index] ?? "";
    while (index + 1 < codePoints.length) {
      const continuation = codePoints[index + 1] ?? "";
      if (COMBINING_MARK.test(continuation)) {
        character += continuation;
        index += 1;
        continue;
      }
      if (
        continuation === ZERO_WIDTH_JOINER && index + 2 < codePoints.length
      ) {
        character += continuation + (codePoints[index + 2] ?? "");
        index += 2;
        continue;
      }
      break;
    }
    characters.push(character);
  }
  return characters;
}

function getDefaultInitials(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "?";
  const initials = trimmed.split(/\s+/).map((word) =>
    displayCharactersOf(word)[0] ?? ""
  ).join("").toUpperCase();
  return displayCharactersOf(initials).slice(0, 2).join("");
}

function compactName(name: string): string {
  return name.trim().split(/\s+/).join("").toUpperCase();
}

function getInitials(
  name: string,
  participantNames: readonly string[],
): string {
  const compact = compactName(name);
  const characters = displayCharactersOf(compact);
  if (characters.length === 0) return "?";
  const peers = participantNames
    .map(compactName)
    .filter((candidate) =>
      candidate !== compact &&
      displayCharactersOf(candidate)[0] === characters[0]
    );
  if (peers.length === 0) return getDefaultInitials(name);

  const distinguishingIndex = characters.findIndex((_, index) =>
    index > 0 &&
    peers.every((peer) =>
      !peer.startsWith(characters.slice(0, index + 1).join(""))
    )
  );
  const secondInitial = distinguishingIndex >= 1
    ? characters[distinguishingIndex]
    : characters[1];
  return `${characters[0]}${secondInitial ?? ""}`;
}

/**
 * Port of `getInitialsByName` from `patterns/apps/lunch-poll/main.tsx`
 * producing unique uppercase initials/tags across colliding participant names.
 */
export function getInitialsByName(
  participantNames: readonly string[],
): Map<string, string> {
  const provisionalByName = new Map<string, string>();
  const countByInitials = new Map<string, number>();
  for (const name of participantNames) {
    const initials = getInitials(name, participantNames);
    provisionalByName.set(name, initials);
    countByInitials.set(initials, (countByInitials.get(initials) ?? 0) + 1);
  }

  const expandedByName = new Map<string, string>();
  const countByExpanded = new Map<string, number>();
  for (const name of participantNames) {
    const initials = provisionalByName.get(name) ?? getDefaultInitials(name);
    const expanded = (countByInitials.get(initials) ?? 0) > 1
      ? compactName(name)
      : initials;
    expandedByName.set(name, expanded);
    countByExpanded.set(expanded, (countByExpanded.get(expanded) ?? 0) + 1);
  }

  const result = new Map<string, string>();
  const usedLabels = new Set<string>();
  for (const name of participantNames) {
    const expanded = expandedByName.get(name) ?? getDefaultInitials(name);
    if ((countByExpanded.get(expanded) ?? 0) <= 1) {
      result.set(name, expanded);
      usedLabels.add(expanded);
    }
  }

  const nextSuffixByExpanded = new Map<string, number>();
  for (const name of participantNames) {
    const expanded = expandedByName.get(name) ?? getDefaultInitials(name);
    if ((countByExpanded.get(expanded) ?? 0) <= 1) continue;
    let suffix = nextSuffixByExpanded.get(expanded) ?? 1;
    let label = `${expanded}${suffix}`;
    while (usedLabels.has(label)) {
      suffix += 1;
      label = `${expanded}${suffix}`;
    }
    nextSuffixByExpanded.set(expanded, suffix + 1);
    result.set(name, label);
    usedLabels.add(label);
  }
  return result;
}

const DAY_FORMATTERS = new Map<string, Intl.DateTimeFormat>();

function getDayFormatter(timeZone: string): Intl.DateTimeFormat {
  let fmt = DAY_FORMATTERS.get(timeZone);
  if (!fmt) {
    fmt = new Intl.DateTimeFormat("en-US", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
    });
    DAY_FORMATTERS.set(timeZone, fmt);
  }
  return fmt;
}

/** Calendar day key `"YYYY-MM-DD"` in `timeZone` (or local clock if omitted). */
export function dayKeyOf(ms: number, timeZone?: string): string {
  if (timeZone) {
    const parts = getDayFormatter(timeZone).formatToParts(new Date(ms));
    let year = "1970";
    let month = "01";
    let day = "01";
    for (const part of parts) {
      if (part.type === "year") year = part.value;
      else if (part.type === "month") month = part.value;
      else if (part.type === "day") day = part.value;
    }
    return `${year}-${month}-${day}`;
  }
  const d = new Date(ms);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${
    String(d.getDate()).padStart(2, "0")
  }`;
}

/** Aggregates `"Lunch stats"` (`PlaceStat[]`) directly from visit `history`. */
export function summarizePlaces(
  history: readonly HistoryEntry[],
): readonly PlaceStat[] {
  const byTitle = new Map<
    string,
    {
      title: string;
      visits: number;
      greens: number;
      yellows: number;
      reds: number;
    }
  >();
  for (const entry of history) {
    const bucket = byTitle.get(entry.title) ?? {
      title: entry.title,
      visits: 0,
      greens: 0,
      yellows: 0,
      reds: 0,
    };
    bucket.visits += 1;
    for (const v of entry.votes) {
      if (v.optionTitle !== entry.title) continue;
      if (v.color === "green") bucket.greens += 1;
      else if (v.color === "yellow") bucket.yellows += 1;
      else if (v.color === "red") bucket.reds += 1;
    }
    byTitle.set(entry.title, bucket);
  }
  return [...byTitle.values()].sort((a, b) =>
    b.visits !== a.visits
      ? b.visits - a.visits
      : b.greens - a.greens || a.title.localeCompare(b.title)
  );
}

/**
 * Ranks options according to the Cozy Lunch Poll rule: fewest `red`s first,
 * then most `green`s, then most `yellow`s, then stable option order.
 */
export function rankOptionTallies(
  tallies: readonly OptionTally[],
): readonly OptionTally[] {
  return [...tallies].sort((a, b) => {
    if (a.reds !== b.reds) return a.reds - b.reds;
    if (a.greens !== b.greens) return b.greens - a.greens;
    if (a.yellows !== b.yellows) return b.yellows - a.yellows;
    return a.option.order - b.option.order;
  });
}

/** Verbatim Common Fabric TSX source for `patterns/apps/lunch-poll/main.tsx`. */
export const LUNCH_POLL_PATTERN_SOURCE = `
import {
  computed,
  Default,
  equals,
  handler,
  NAME,
  pattern,
  PerSession,
  UI,
  wish,
  Writable,
} from "commonfabric";

export const LUNCH_POLL_SURFACE = "LunchPollBoard";
export const LUNCH_POLL_JOIN_ACTION = "JoinPoll";
export const LUNCH_POLL_VOTE_ACTION = "CastKeyedVote";
export const JOIN_NEEDS_PROFILE =
  "Join needs a resolved profile — create or pick one first.";

export interface PollOption {
  id: string;
  title: string;
  order: number;
}

export interface PollUser {
  id: string;
  profileDid: string;
  name: string;
  color: string;
}

export interface PollVote {
  voteKey: string;
  profileDid: string;
  optionId: string;
  voteType: string;
  castAt: number;
}

export interface HistoryEntry {
  id: string;
  title: string;
  wentAt: string;
}

export interface LunchPollInput {
  title: Writable<string | Default<string, "Where should we eat?">>;
  options: Writable<PollOption[] | Default<PollOption[], []>>;
  users: Writable<PollUser[] | Default<PollUser[], []>>;
  votes: Writable<Record<string, PollVote> | Default<Record<string, PollVote>, {}>>;
  hostDid: Writable<string | Default<string, "">>;
  history: Writable<HistoryEntry[] | Default<HistoryEntry[], []>>;
  newOptionTitle: PerSession<string | Default<string, "">>;
}

export interface LunchPollOutput {
  title: string;
  options: PollOption[];
  users: PollUser[];
  history: HistoryEntry[];
  lunchStats: { title: string; visits: number }[];
}

const castVote = handler<
  { voteKey: string; profileDid: string; optionId: string; voteType: string },
  { votes: Writable<Record<string, PollVote>> }
>((event, state) => {
  const existing = state.votes.elementById(event.voteKey).get();
  const ts = Date.now();
  if (existing && existing.voteType === event.voteType) {
    state.votes.elementById(event.voteKey).set(undefined);
    return;
  }
  state.votes.elementById(event.voteKey).set({
    voteKey: event.voteKey,
    profileDid: event.profileDid,
    optionId: event.optionId,
    voteType: event.voteType,
    castAt: ts,
  });
});

const addOption = handler<
  { id: string; title: string; order: number },
  { options: Writable<PollOption[]> }
>((event, state) => {
  const clean = event.title.trim();
  if (clean.length > 0) {
    state.options.push({
      id: event.id,
      title: clean,
      order: event.order,
    });
  }
});

export default pattern<LunchPollInput, LunchPollOutput>(({
  title,
  options,
  users,
  votes,
  hostDid,
  history,
  newOptionTitle,
}) => {
  const profileWish = wish({ query: "#profile" });
  const nowClock = wish({ query: "#now/300" });
  const lunchStats = computed(() => summarizePlaces(history.get()));
  const recentHistory = computed(() => history.get().slice(0, 8));

  return {
    [NAME]: computed(() => title.get()),
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={LUNCH_POLL_SURFACE}
          data-ui-action={LUNCH_POLL_VOTE_ACTION}
        >
          <h1>{title}</h1>
          <cf-profile-badge $profile={profileWish.result} />
          <cf-input $value={newOptionTitle} />
          <cf-button onClick={addOption({ id: "opt-new", title: newOptionTitle, order: 99 })}>
            Add option
          </cf-button>
          <section>
            {options.map((opt) => (
              <cf-card>
                <span>{opt.title}</span>
                <cf-button onClick={castVote({ voteKey: opt.id, profileDid: "me", optionId: opt.id, voteType: "green" })}>
                  Yes
                </cf-button>
              </cf-card>
            ))}
          </section>
          <section aria-label="Recently eaten">
            {recentHistory.map((item) => (
              <cf-card>
                <span>{item.title}</span>
              </cf-card>
            ))}
          </section>
          <section aria-label="Lunch stats">
            {lunchStats.map((stat) => (
              <cf-card>
                <span>{stat.title}</span>
              </cf-card>
            ))}
          </section>
        </cf-screen>
      </cf-theme>
    ),
    title,
    options,
    users,
    history,
    lunchStats,
  };
});
`;

const OPTION_REL_ID = 20;
const USER_REL_ID = 21;
const VOTE_REL_ID = 22;
const HISTORY_REL_ID = 23;
const META_REL_ID = 24;

const OPTION_SCHEMA: RelationSchema = {
  relationId: OPTION_REL_ID,
  descriptorId: 1,
  name: "options",
  tableKind: "relation",
  primaryKeyFieldUids: [200],
  columns: [
    { slotId: 0, fieldUid: 200, name: "id", kind: "utf8", nullable: false },
    { slotId: 1, fieldUid: 201, name: "title", kind: "utf8", nullable: false },
    { slotId: 2, fieldUid: 202, name: "order", kind: "i64", nullable: false },
    {
      slotId: 3,
      fieldUid: 203,
      name: "addedByName",
      kind: "utf8",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const USER_SCHEMA: RelationSchema = {
  relationId: USER_REL_ID,
  descriptorId: 1,
  name: "users",
  tableKind: "relation",
  primaryKeyFieldUids: [210],
  columns: [
    {
      slotId: 0,
      fieldUid: 210,
      name: "profileDid",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 1, fieldUid: 211, name: "id", kind: "utf8", nullable: false },
    { slotId: 2, fieldUid: 212, name: "name", kind: "utf8", nullable: false },
    { slotId: 3, fieldUid: 213, name: "color", kind: "utf8", nullable: false },
    {
      slotId: 4,
      fieldUid: 214,
      name: "joinOrder",
      kind: "i64",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const VOTE_SCHEMA: RelationSchema = {
  relationId: VOTE_REL_ID,
  descriptorId: 1,
  name: "votes",
  tableKind: "relation",
  primaryKeyFieldUids: [220],
  columns: [
    {
      slotId: 0,
      fieldUid: 220,
      name: "voteKey",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 1,
      fieldUid: 221,
      name: "profileDid",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 2,
      fieldUid: 222,
      name: "optionId",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 3,
      fieldUid: 223,
      name: "voteType",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 4, fieldUid: 224, name: "castAt", kind: "i64", nullable: false },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const HISTORY_SCHEMA: RelationSchema = {
  relationId: HISTORY_REL_ID,
  descriptorId: 1,
  name: "history",
  tableKind: "relation",
  primaryKeyFieldUids: [230],
  columns: [
    { slotId: 0, fieldUid: 230, name: "id", kind: "utf8", nullable: false },
    {
      slotId: 1,
      fieldUid: 231,
      name: "optionId",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 2, fieldUid: 232, name: "title", kind: "utf8", nullable: false },
    { slotId: 3, fieldUid: 233, name: "wentAt", kind: "utf8", nullable: false },
    {
      slotId: 4,
      fieldUid: 234,
      name: "votesJson",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 5, fieldUid: 235, name: "seq", kind: "i64", nullable: false },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const META_SCHEMA: RelationSchema = {
  relationId: META_REL_ID,
  descriptorId: 1,
  name: "pollMeta",
  tableKind: "relation",
  primaryKeyFieldUids: [240],
  columns: [
    { slotId: 0, fieldUid: 240, name: "key", kind: "utf8", nullable: false },
    { slotId: 1, fieldUid: 241, name: "value", kind: "utf8", nullable: false },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const KEYED_CAST_VOTE_SSA: TypedSsaFunction = {
  name: "lunch_poll_cast_keyed_vote",
  role: "handler",
  paramTypes: ["utf8", "utf8", "utf8", "utf8", "i64"],
  returnType: "utf8",
  registerCount: 5,
  maxFuel: 10_000,
  declaredReadRelations: [VOTE_REL_ID],
  declaredWriteRelations: [VOTE_REL_ID],
  instructions: [
    { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
    { op: "load_arg", dst: 1, argIndex: 1, expectedType: "utf8" },
    { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
    { op: "load_arg", dst: 3, argIndex: 3, expectedType: "utf8" },
    { op: "load_arg", dst: 4, argIndex: 4, expectedType: "i64" },
    {
      op: "write_tuple",
      relationId: VOTE_REL_ID,
      keyReg: 0,
      slotValues: [
        { slotId: 0, reg: 0 },
        { slotId: 1, reg: 1 },
        { slotId: 2, reg: 2 },
        { slotId: 3, reg: 3 },
        { slotId: 4, reg: 4 },
      ],
      targetMaxConfId: PUBLIC_CONF_ID,
    },
    { op: "ret", src: 0 },
  ],
};

function slotStr(tuple: StoredTuple, idx: number): string {
  const v = tuple.values[idx];
  return typeof v === "string" ? v : "";
}

function slotNum(tuple: StoredTuple, idx: number): number {
  const v = tuple.values[idx];
  if (typeof v === "bigint") return Number(v);
  return typeof v === "number" ? v : 0;
}

function toVoteColor(val: string): VoteColor {
  if (val === "yellow" || val === "red") return val;
  return "green";
}

function makePollActorContext(principal: string, nowSec: number): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function parseVoteSnapshots(raw: string): VoteSnapshot[] {
  const parsed: unknown = JSON.parse(raw);
  if (!Array.isArray(parsed)) return [];
  const out: VoteSnapshot[] = [];
  for (const item of parsed) {
    if (typeof item !== "object" || item === null || Array.isArray(item)) {
      continue;
    }
    const fields = new Map<string, unknown>(Object.entries(item));
    const voter = fields.get("voter");
    const voterProfileDid = fields.get("voterProfileDid");
    const optionTitle = fields.get("optionTitle");
    const color = fields.get("color");
    if (
      typeof voter === "string" &&
      typeof voterProfileDid === "string" &&
      typeof optionTitle === "string" &&
      typeof color === "string"
    ) {
      out.push({
        voter,
        voterProfileDid,
        optionTitle,
        color: toVoteColor(color),
      });
    }
  }
  return out;
}

function buildPollTuple(input: {
  readonly relationId: RelationId;
  readonly primaryKey: string;
  readonly values: readonly ScalarValue[];
  readonly seq: number;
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
      confId: PUBLIC_CONF_ID,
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

/**
 * Live compiled runtime workspace for `LunchPoll` ("Where should we eat?"),
 * wired to `CompiledProfileWorkspace`, `SplitCfcEngine`, `WasmCoreEngine`,
 * `<TrustedSurface>`, and `SqliteTupleStore`.
 */
export class CompiledLunchPollWorkspace {
  readonly #store: SqliteTupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #wasmEngine: WasmCoreEngine;
  readonly #hostChrome = new TrustedSurfaceHostChrome();
  readonly #surfaceVerifier = new TrustedSurfaceVerifier();
  readonly #profiles: CompiledProfileWorkspace | undefined;
  readonly #planBundle: PlanBundle;
  readonly #joinMessages = new Map<string, string>();
  readonly #seenBoardBuckets = new Set<string>();
  readonly #votesByKey = new Map<string, PollVoteRecord>();
  readonly #votesByHourBucket = new Map<number, Map<string, PollVoteRecord>>();
  #lastMutatedSeq = -1;
  #eventSeq = 1;
  #optionSeq = 1;
  #historySeq = 1;
  #nowMs: number;

  private constructor(
    store: SqliteTupleStore,
    cfcEngine: SplitCfcEngine,
    wasmEngine: WasmCoreEngine,
    profiles: CompiledProfileWorkspace | undefined,
    planBundle: PlanBundle,
    nowMs: number,
  ) {
    this.#store = store;
    this.#cfcEngine = cfcEngine;
    this.#wasmEngine = wasmEngine;
    this.#profiles = profiles;
    this.#planBundle = planBundle;
    this.#nowMs = nowMs;

    this.#store.registerSchema(OPTION_SCHEMA);
    this.#store.registerSchema(USER_SCHEMA);
    this.#store.registerSchema(VOTE_SCHEMA);
    this.#store.registerSchema(HISTORY_SCHEMA);
    this.#store.registerSchema(META_SCHEMA);
    if (this.#store.headSeq() > 0) {
      this.#hydrateVotesFromStore();
    } else {
      this.#seedInitialPoll();
    }
  }

  /** Creates a `CompiledLunchPollWorkspace`, optionally wired to `profiles`. */
  static async create(options?: {
    readonly profiles?: CompiledProfileWorkspace;
    readonly spaceDid?: string;
    readonly dbPath?: string;
    readonly nowMs?: number;
  }): Promise<CompiledLunchPollWorkspace> {
    const wasmEngine = await WasmCoreEngine.create();
    const cfcEngine = new SplitCfcEngine();
    const store = new SqliteTupleStore({
      spaceDid: options?.spaceDid ?? "did:key:space:lunch-poll",
      dbPath: options?.dbPath ?? ":memory:",
    });
    const planBundle = compilePatternSource({
      file: "patterns/apps/lunch-poll/main.tsx",
      sourceText: LUNCH_POLL_PATTERN_SOURCE,
      patternName: "LunchPoll",
    });
    const defaultNowMs = Date.UTC(2026, 11, 8, 19, 30, 0);
    return new CompiledLunchPollWorkspace(
      store,
      cfcEngine,
      wasmEngine,
      options?.profiles,
      planBundle,
      options?.nowMs ?? defaultNowMs,
    );
  }

  //
  // Instance members
  //

  /** Compiled `PlanBundle` produced from `LUNCH_POLL_PATTERN_SOURCE`. */
  get planBundle(): PlanBundle {
    return this.#planBundle;
  }

  /** Backing `SqliteTupleStore`. */
  get tupleStore(): SqliteTupleStore {
    return this.#store;
  }

  /** Backing `SplitCfcEngine` storing `represents-principal`, `authored-by`, and `IsAdmin`. */
  get cfcEngine(): SplitCfcEngine {
    return this.#cfcEngine;
  }

  /** Advances or sets the workspace `#now/300` clock in epoch ms. */
  setNowMs(nowMs: number): void {
    this.#nowMs = nowMs;
  }

  /** Releases SQLite resources cleanly. */
  close(): void {
    this.#store.close();
  }

  /** Verifies emitted SSA functions and `KEYED_CAST_VOTE_SSA` via `.wasm`. */
  verifyCompiledFunctions(): boolean {
    for (const fn of [KEYED_CAST_VOTE_SSA, ...this.#planBundle.functions]) {
      if (!this.#wasmEngine.verifyFunction(fn).ok) return false;
    }
    return true;
  }

  /**
   * Reads the kernel `represents-principal` integrity claim from a stored
   * participant tuple in `SplitCfcEngine.integTable`.
   */
  representedPrincipalOfParticipant(profileDid: string): string | undefined {
    const tuple = this.#store.getTuple(USER_REL_ID, profileDid);
    if (!tuple) return undefined;
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      tuple.header.derivedIntegId,
      "represents-principal",
    );
  }

  /**
   * Reads the kernel `authored-by` integrity claim from a stored vote tuple in
   * `SplitCfcEngine.integTable`.
   */
  authoredPrincipalOfVote(voteKey: string): string | undefined {
    const tuple = this.#store.getTuple(VOTE_REL_ID, voteKey);
    if (!tuple) return undefined;
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      tuple.header.derivedIntegId,
      "authored-by",
    );
  }

  /**
   * Joins `viewerPrincipal` as their resolved `#profile` cell after verifying a
   * `<TrustedSurface>` attestation and stamping `represents-principal`.
   * When no profile exists yet, sets per-user `joinMessage` to
   * `JOIN_NEEDS_PROFILE`.
   */
  joinAs(
    viewerPrincipal: string,
    options?: { readonly gesture?: TrustedPollGestureOverride },
  ): {
    readonly joined: boolean;
    readonly joinMessage?: string;
    readonly participant?: PollParticipant;
    readonly verifyLatencyUs?: number;
  } {
    const verifyLatencyUs = this.#verifyReviewedPollGesture({
      actorDid: viewerPrincipal,
      expectedSurfaceId: LUNCH_POLL_SURFACE,
      expectedActionId: LUNCH_POLL_JOIN_ACTION,
      override: options?.gesture,
    });

    const face = this.#profiles?.profileFace(viewerPrincipal);
    if (!face) {
      this.#joinMessages.set(viewerPrincipal, JOIN_NEEDS_PROFILE);
      return {
        joined: false,
        joinMessage: JOIN_NEEDS_PROFILE,
        verifyLatencyUs,
      };
    }
    if (
      this.#profiles &&
      this.#profiles.profileOwnerOf(viewerPrincipal) !== viewerPrincipal
    ) {
      throw new Error(
        "CFC_INTEGRITY_FLOOR_UNMET: participant profile lacks represents-principal",
      );
    }

    this.#joinMessages.delete(viewerPrincipal);
    const existing = this.#store.getTuple(USER_REL_ID, viewerPrincipal);
    if (existing) {
      const board = this.getPollView({ viewerDid: viewerPrincipal });
      const participant = board.participants.find((p) =>
        p.profileDid === viewerPrincipal
      );
      return { joined: true, participant, verifyLatencyUs };
    }

    const currentUsers = this.#store.scanRelation(USER_REL_ID);
    const joinOrder = currentUsers.length;
    const color = PLAYER_COLORS[joinOrder % PLAYER_COLORS.length];
    this.#writeUserTuple(
      viewerPrincipal,
      `user-${joinOrder + 1}`,
      face.name,
      color,
      joinOrder,
      viewerPrincipal,
    );
    if (!this.#getMeta("hostDid")) {
      this.#setMeta("hostDid", viewerPrincipal, viewerPrincipal);
    }
    const board = this.getPollView({ viewerDid: viewerPrincipal });
    const participant = board.participants.find((p) =>
      p.profileDid === viewerPrincipal
    );
    return { joined: true, participant, verifyLatencyUs };
  }

  /** Transfers `IsAdmin` host privileges to a joined participant (`claimHost`). */
  claimHost(viewerPrincipal: string): string {
    if (!this.#store.getTuple(USER_REL_ID, viewerPrincipal)) {
      throw new Error("Join the poll before claiming host");
    }
    this.#setMeta("hostDid", viewerPrincipal, viewerPrincipal);
    this.#internCallerInteg(viewerPrincipal);
    return viewerPrincipal;
  }

  /** Host verb (`RequiresIntegrity<..., ["IsAdmin"]>`): adds a lunch option. */
  addOption(input: {
    readonly viewerPrincipal: string;
    readonly title: string;
  }): PollOption {
    this.#assertJoined(input.viewerPrincipal);
    this.#assertIsAdminFloor(input.viewerPrincipal, OPTION_SCHEMA);
    const clean = input.title.trim();
    if (clean.length === 0) {
      throw new Error("Option title cannot be empty");
    }
    const existing = this.#store.scanRelation(OPTION_REL_ID);
    const maxOrder = existing.reduce(
      (max, t) => Math.max(max, slotNum(t, 2)),
      -1,
    );
    const id = `opt-${this.#optionSeq++}`;
    const order = maxOrder + 1;
    const userTuple = this.#store.getTuple(USER_REL_ID, input.viewerPrincipal);
    const addedByName =
      this.#profiles?.profileFace(input.viewerPrincipal)?.name ??
        (userTuple ? slotStr(userTuple, 2) : "") ??
        "Host";
    const resolvedAddedBy = addedByName || "Host";
    this.#writeOptionTuple(
      id,
      clean,
      order,
      resolvedAddedBy,
      input.viewerPrincipal,
    );
    return { id, title: clean, order, addedByName: resolvedAddedBy };
  }

  /**
   * Host verb (`RequiresIntegrity<..., ["IsAdmin"]>`): removes a lunch option
   * and its keyed votes while preserving `history`.
   */
  removeOption(input: {
    readonly viewerPrincipal: string;
    readonly optionId: string;
  }): boolean {
    this.#assertIsAdminFloor(input.viewerPrincipal, OPTION_SCHEMA);
    const optTuple = this.#store.getTuple(OPTION_REL_ID, input.optionId);
    if (!optTuple) return false;
    const deltas: ZSetDelta[] = [{
      relationId: OPTION_REL_ID,
      tuple: optTuple,
      weight: -1,
    }];
    const removedVoteKeys: string[] = [];
    for (const vt of this.#store.scanRelation(VOTE_REL_ID)) {
      if (slotStr(vt, 2) === input.optionId) {
        deltas.push({
          relationId: VOTE_REL_ID,
          tuple: vt,
          weight: -1,
        });
        removedVoteKeys.push(slotStr(vt, 0));
      }
    }
    this.#store.commitWave({
      eventId: `ev-poll-rmopt-${this.#eventSeq++}`,
      actorDid: input.viewerPrincipal,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas,
      stagedOutboxIntents: [],
    });
    for (const voteKey of removedVoteKeys) {
      this.#unindexVote(voteKey);
    }
    return true;
  }

  /**
   * Keyed single-tuple vote cast / recast / same-color toggle clear executed
   * through `WasmCoreEngine` and `SqliteTupleStore`, stamping kernel
   * `authored-by(viewerPrincipal)` and refusing cross-principal vote forgery or
   * overwrites (`rowsVisited === 1` on recast/toggle, `walRecordsWritten === 1`).
   */
  castVote(input: {
    readonly viewerPrincipal: string;
    readonly voterProfileDid?: string;
    readonly overrideVoteKey?: string;
    readonly optionId: string;
    readonly voteType: VoteColor;
    readonly castAtMs?: number;
  }): CastVoteResult {
    const claimedVoterDid = input.voterProfileDid ?? input.viewerPrincipal;
    const canonicalVoteKey = voteKeyFor(input.viewerPrincipal, input.optionId);
    const voteKey = input.overrideVoteKey ??
      voteKeyFor(claimedVoterDid, input.optionId);
    if (
      claimedVoterDid !== input.viewerPrincipal ||
      voteKey !== canonicalVoteKey
    ) {
      throw new Error(
        `CFC_AUTHORSHIP_VIOLATION: principal ${input.viewerPrincipal} cannot forge or mutate a vote keyed for ${claimedVoterDid}`,
      );
    }

    const counters = createWorkCounters();
    const existing = this.#store.getTuple(VOTE_REL_ID, voteKey, { counters });
    if (existing !== undefined) {
      const existingAuthor = readPrincipalClaimFromInteg(
        this.#cfcEngine.integTable,
        existing.header.derivedIntegId,
        "authored-by",
      );
      const existingVoterSlot = slotStr(existing, 1);
      if (
        (existingAuthor !== undefined &&
          existingAuthor !== input.viewerPrincipal) ||
        existingVoterSlot !== input.viewerPrincipal
      ) {
        throw new Error(
          `CFC_AUTHORSHIP_VIOLATION: principal ${input.viewerPrincipal} cannot overwrite vote ${voteKey} authored by ${
            existingAuthor ?? existingVoterSlot
          }`,
        );
      }
    }

    const castAt = input.castAtMs ?? this.#nowMs;
    const authoredIntegId = this.#internAuthoredBy(input.viewerPrincipal);

    const vmOut = this.#wasmEngine.executeFunction({
      func: KEYED_CAST_VOTE_SSA,
      eventId: `ev-poll-vote-${this.#eventSeq++}`,
      commitSeq: this.#store.headSeq() + 1,
      args: [
        { confId: PUBLIC_CONF_ID, integId: authoredIntegId, value: voteKey },
        {
          confId: PUBLIC_CONF_ID,
          integId: authoredIntegId,
          value: input.viewerPrincipal,
        },
        {
          confId: PUBLIC_CONF_ID,
          integId: authoredIntegId,
          value: input.optionId,
        },
        {
          confId: PUBLIC_CONF_ID,
          integId: authoredIntegId,
          value: input.voteType,
        },
        {
          confId: PUBLIC_CONF_ID,
          integId: authoredIntegId,
          value: BigInt(castAt),
        },
      ],
    });
    if (!vmOut.ok || vmOut.writtenTuples.length === 0) {
      throw new Error(vmOut.fault?.message ?? "WASM keyed vote cast failed");
    }

    const existingType = existing ? slotStr(existing, 3) : undefined;
    if (existing && existingType === input.voteType) {
      this.#store.commitWave(
        {
          eventId: `ev-poll-clear-${this.#eventSeq++}`,
          actorDid: input.viewerPrincipal,
          timeSec: Math.floor(castAt / 1000),
          partition: { kind: "space" },
          deltas: [{
            relationId: VOTE_REL_ID,
            tuple: existing,
            weight: -1,
          }],
          stagedOutboxIntents: [],
        },
        counters,
      );
      this.#unindexVote(voteKey);
      return { voteKey, action: "cleared", counters };
    }

    const wasmTuple = vmOut.writtenTuples[0];
    const stampedLogical: Omit<StoredTuple, "encodedBytes"> = {
      ...wasmTuple,
      header: {
        ...wasmTuple.header,
        declaredIntegId: authoredIntegId,
        derivedIntegId: authoredIntegId,
      },
      issuerDid: input.viewerPrincipal,
      writerPlanHash: this.#planBundle.planHash,
    };
    const fullTuple: StoredTuple = {
      ...stampedLogical,
      encodedBytes: encodeBinaryTuple(stampedLogical),
    };
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: VOTE_REL_ID, tuple: existing, weight: -1 },
        { relationId: VOTE_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: VOTE_REL_ID, tuple: fullTuple, weight: 1 }];

    this.#store.commitWave(
      {
        eventId: `ev-poll-cast-${this.#eventSeq++}`,
        actorDid: input.viewerPrincipal,
        timeSec: Math.floor(castAt / 1000),
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      counters,
    );
    this.#indexVote({
      voteKey,
      profileDid: input.viewerPrincipal,
      optionId: input.optionId,
      voteType: input.voteType,
      castAt,
    });
    return {
      voteKey,
      action: existing ? "recast" : "cast",
      counters,
    };
  }

  /** Host verb (`RequiresIntegrity<..., ["IsAdmin"]>`): clears all votes. */
  resetVotes(input: { readonly viewerPrincipal: string }): number {
    this.#assertIsAdminFloor(input.viewerPrincipal, VOTE_SCHEMA);
    const voteTuples = this.#store.scanRelation(VOTE_REL_ID);
    if (voteTuples.length === 0) return 0;
    this.#store.commitWave({
      eventId: `ev-poll-reset-${this.#eventSeq++}`,
      actorDid: input.viewerPrincipal,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas: voteTuples.map((tuple): ZSetDelta => ({
        relationId: VOTE_REL_ID,
        tuple,
        weight: -1,
      })),
      stagedOutboxIntents: [],
    });
    this.#votesByKey.clear();
    this.#votesByHourBucket.clear();
    return voteTuples.length;
  }

  /**
   * Host verb (`RequiresIntegrity<..., ["IsAdmin"]>`): logs a completed meal
   * (`"✓ we went here"`), freezing active `VoteSnapshot`s into `"Recently eaten"`.
   */
  logVisit(input: {
    readonly viewerPrincipal: string;
    readonly optionId: string;
    readonly wentAt?: string;
    readonly timeZone?: string;
  }): HistoryEntry {
    this.#assertIsAdminFloor(input.viewerPrincipal, HISTORY_SCHEMA);
    const optTuple = this.#store.getTuple(OPTION_REL_ID, input.optionId);
    if (!optTuple) {
      throw new Error(`Poll option ${input.optionId} not found`);
    }
    const optionTitle = slotStr(optTuple, 1);
    const board = this.getPollView({
      viewerDid: input.viewerPrincipal,
      timeZone: input.timeZone,
    });
    const optionTitleById = new Map(
      board.options.map((o) => [o.option.id, o.option.title]),
    );
    const participantByDid = new Map(
      board.participants.map((p) => [p.profileDid, p]),
    );

    const activeDay = dayKeyOf(this.#nowMs, input.timeZone);
    const votes: VoteSnapshot[] = [];
    for (
      const vr of this.#activeVotesForDay(
        this.#nowMs,
        input.timeZone,
        activeDay,
      )
    ) {
      const optId = vr.optionId;
      const profileDid = vr.profileDid;
      const oTitle = optionTitleById.get(optId);
      if (!oTitle) continue;
      const participantName = participantByDid.get(profileDid)?.name ??
        this.#profiles?.profileFace(profileDid)?.name ??
        profileDid;
      votes.push({
        voter: participantName,
        voterProfileDid: profileDid,
        optionTitle: oTitle,
        color: vr.voteType,
      });
    }

    const wentAt = input.wentAt ?? activeDay;
    const entry: HistoryEntry = {
      id: `visit-${this.#historySeq++}`,
      optionId: input.optionId,
      title: optionTitle,
      wentAt,
      votes,
    };
    this.#writeHistoryTuple(entry, this.#historySeq, input.viewerPrincipal);
    return entry;
  }

  /** Host verb (`RequiresIntegrity<..., ["IsAdmin"]>`): removes one visit entry. */
  removeHistoryEntry(input: {
    readonly viewerPrincipal: string;
    readonly historyId: string;
  }): boolean {
    this.#assertIsAdminFloor(input.viewerPrincipal, HISTORY_SCHEMA);
    const tuple = this.#store.getTuple(HISTORY_REL_ID, input.historyId);
    if (!tuple) return false;
    this.#store.commitWave({
      eventId: `ev-poll-rmhist-${this.#eventSeq++}`,
      actorDid: input.viewerPrincipal,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas: [{ relationId: HISTORY_REL_ID, tuple, weight: -1 }],
      stagedOutboxIntents: [],
    });
    return true;
  }

  /** Host verb (`RequiresIntegrity<..., ["IsAdmin"]>`): clears all visit history. */
  clearHistory(input: { readonly viewerPrincipal: string }): number {
    this.#assertIsAdminFloor(input.viewerPrincipal, HISTORY_SCHEMA);
    const rows = this.#store.scanRelation(HISTORY_REL_ID);
    if (rows.length === 0) return 0;
    this.#store.commitWave({
      eventId: `ev-poll-clhist-${this.#eventSeq++}`,
      actorDid: input.viewerPrincipal,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas: rows.map((tuple) => ({
        relationId: HISTORY_REL_ID,
        tuple,
        weight: -1 as const,
      })),
      stagedOutboxIntents: [],
    });
    return rows.length;
  }

  /**
   * Computes the full reactive Lunch Poll board state for `(viewerDid, timeZone)`
   * with `0` WAL writes on read / timezone day rollover.
   */
  getPollView(options?: {
    readonly viewerDid?: string;
    readonly timeZone?: string;
    readonly nowMs?: number;
  }): LunchPollBoardView {
    const nowMs = options?.nowMs ?? this.#nowMs;
    const timeZone = options?.timeZone ?? "UTC";
    const todayDate = dayKeyOf(nowMs, timeZone);
    const headSeq = this.#store.headSeq();
    if (headSeq !== this.#lastMutatedSeq) {
      this.#seenBoardBuckets.clear();
      this.#lastMutatedSeq = headSeq;
    }
    const bucketKey = `${timeZone}:${todayDate}`;
    const frontierHit = this.#seenBoardBuckets.has(bucketKey);
    if (!frontierHit) {
      this.#seenBoardBuckets.add(bucketKey);
    }

    const userRows = [...this.#store.scanRelation(USER_REL_ID)].sort((a, b) =>
      slotNum(a, 4) - slotNum(b, 4)
    );
    const rawNames = userRows.map((u) => {
      const profileDid = slotStr(u, 0);
      return this.#profiles?.profileFace(profileDid)?.name ?? slotStr(u, 2);
    });
    const initialsByName = getInitialsByName(rawNames);
    const hostDid = this.#getMeta("hostDid");

    const participants: PollParticipant[] = userRows.map((u, idx) => {
      const profileDid = slotStr(u, 0);
      const face = this.#profiles?.profileFace(profileDid);
      const liveName = face?.name ?? slotStr(u, 2);
      return {
        id: slotStr(u, 1),
        profileDid,
        name: liveName,
        ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
        initials: initialsByName.get(liveName) ?? getDefaultInitials(liveName),
        color: slotStr(u, 3) || PLAYER_COLORS[idx % PLAYER_COLORS.length],
        isHost: hostDid === profileDid,
      };
    });
    const participantMap = new Map(participants.map((p) => [p.profileDid, p]));

    const optionRows = [...this.#store.scanRelation(OPTION_REL_ID)].sort((
      a,
      b,
    ) => slotNum(a, 2) - slotNum(b, 2));
    const pollOptions: PollOption[] = optionRows.map((o) => ({
      id: slotStr(o, 0),
      title: slotStr(o, 1),
      order: slotNum(o, 2),
      addedByName: slotStr(o, 3) || "Host",
    }));

    const activeVotes = this.#activeVotesForDay(nowMs, timeZone, todayDate);

    const tallies: OptionTally[] = pollOptions.map((option) => {
      let greens = 0;
      let yellows = 0;
      let reds = 0;
      let viewerVote: VoteColor | undefined;
      const voters: OptionVoterChip[] = [];

      for (const vr of activeVotes) {
        if (vr.optionId !== option.id) continue;
        const profileDid = vr.profileDid;
        const voteType = vr.voteType;
        if (voteType === "green") greens += 1;
        else if (voteType === "yellow") yellows += 1;
        else if (voteType === "red") reds += 1;
        if (options?.viewerDid === profileDid) {
          viewerVote = voteType;
        }
        const participant = participantMap.get(profileDid);
        const face = this.#profiles?.profileFace(profileDid);
        const name = participant?.name ?? face?.name ?? profileDid;
        voters.push({
          profileDid,
          name,
          ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
          initials: participant?.initials ?? getDefaultInitials(name),
          color: participant?.color ?? PLAYER_COLORS[0],
          voteType,
        });
      }

      return {
        option,
        greens,
        yellows,
        reds,
        totalVotes: greens + yellows + reds,
        voters,
        ...(viewerVote !== undefined ? { viewerVote } : {}),
      };
    });

    const ranked = rankOptionTallies(tallies);
    const winner = ranked.find((t) => t.totalVotes > 0) ?? ranked[0];

    const historyAll = [...this.#store.scanRelation(HISTORY_REL_ID)]
      .sort((a, b) => slotNum(b, 5) - slotNum(a, 5))
      .map((h) => ({
        id: slotStr(h, 0),
        optionId: slotStr(h, 1),
        title: slotStr(h, 2),
        wentAt: slotStr(h, 3),
        votes: parseVoteSnapshots(slotStr(h, 4)),
      }));
    const history = historyAll.slice(0, MAX_HISTORY);
    const lunchStats = summarizePlaces(historyAll);
    const joinMessage = options?.viewerDid
      ? this.#joinMessages.get(options.viewerDid)
      : undefined;

    return {
      title: "Where should we eat?",
      todayDate,
      timeZone,
      frontierHit,
      walRecordsWritten: 0,
      ...(hostDid !== undefined ? { hostDid } : {}),
      ...(winner !== undefined ? { winner } : {}),
      options: ranked,
      participants,
      history,
      lunchStats,
      ...(joinMessage !== undefined ? { joinMessage } : {}),
    };
  }

  /**
   * Executes a concurrent keyed-vote burst (`voterCount * optionCount` keyed
   * writes) via `WasmCoreEngine` + `SqliteTupleStore.commitGroup()`.
   */
  runKeyedVoteBurst(
    voterCount = 10,
    optionCount = 10,
    counters?: WorkCounters,
  ): {
    readonly waveCount: number;
    readonly committedSeq: number;
    readonly counters: WorkCounters;
  } {
    const colors: readonly VoteColor[] = ["green", "yellow", "red"];
    const waves: CommitWaveInput[] = [];
    const stagedVotes: PollVoteRecord[] = [];
    for (let v = 0; v < voterCount; v++) {
      const voterDid = `did:key:z6MkBurstVoter${v + 1}`;
      const authoredIntegId = this.#internAuthoredBy(voterDid);
      for (let o = 0; o < optionCount; o++) {
        const optionId = `opt-${(o % 4) + 1}`;
        const voteKey = voteKeyFor(voterDid, optionId);
        const voteType = colors[(v + o) % colors.length];
        const vmOut = this.#wasmEngine.executeFunction({
          func: KEYED_CAST_VOTE_SSA,
          eventId: `ev-burst-${v}-${o}`,
          commitSeq: this.#store.headSeq() + 1,
          args: [
            {
              confId: PUBLIC_CONF_ID,
              integId: authoredIntegId,
              value: voteKey,
            },
            {
              confId: PUBLIC_CONF_ID,
              integId: authoredIntegId,
              value: voterDid,
            },
            {
              confId: PUBLIC_CONF_ID,
              integId: authoredIntegId,
              value: optionId,
            },
            {
              confId: PUBLIC_CONF_ID,
              integId: authoredIntegId,
              value: voteType,
            },
            {
              confId: PUBLIC_CONF_ID,
              integId: authoredIntegId,
              value: BigInt(this.#nowMs),
            },
          ],
        });
        const tuple = vmOut.writtenTuples[0];
        const existing = this.#store.getTuple(VOTE_REL_ID, voteKey);
        const stampedLogical: Omit<StoredTuple, "encodedBytes"> = {
          ...tuple,
          header: {
            ...tuple.header,
            declaredIntegId: authoredIntegId,
            derivedIntegId: authoredIntegId,
          },
          issuerDid: voterDid,
          writerPlanHash: this.#planBundle.planHash,
        };
        const fullTuple: StoredTuple = {
          ...stampedLogical,
          encodedBytes: encodeBinaryTuple(stampedLogical),
        };
        const deltas: ZSetDelta[] = existing
          ? [
            { relationId: VOTE_REL_ID, tuple: existing, weight: -1 },
            { relationId: VOTE_REL_ID, tuple: fullTuple, weight: 1 },
          ]
          : [{
            relationId: VOTE_REL_ID,
            tuple: fullTuple,
            weight: 1,
          }];
        waves.push({
          eventId: `ev-poll-burst-${this.#eventSeq++}`,
          actorDid: voterDid,
          timeSec: Math.floor(this.#nowMs / 1000),
          partition: { kind: "space" },
          deltas,
          stagedOutboxIntents: [],
        });
        stagedVotes.push({
          voteKey,
          profileDid: voterDid,
          optionId,
          voteType,
          castAt: this.#nowMs,
        });
      }
    }
    const work = counters ?? createWorkCounters();
    const results = this.#store.commitGroup(waves, work);
    for (const vote of stagedVotes) {
      this.#indexVote(vote);
    }
    return {
      waveCount: results.length,
      committedSeq: results[results.length - 1]?.committedSeq ??
        this.#store.headSeq(),
      counters: work,
    };
  }

  /**
   * Seeds `count` historical votes across past calendar days into SQLite WAL
   * via batched `commitGroup()` waves for `#now/300` history-invariance tests.
   */
  seedHistoricalVotes(count: number, counters?: WorkCounters): number {
    if (count <= 0) return 0;
    const colors: readonly VoteColor[] = ["green", "yellow", "red"];
    const baseHistoricalMs = this.#nowMs - 7 * 86_400_000;
    const startIdx = this.#votesByKey.size + 1;
    const pendingDeltas: ZSetDelta[] = [];
    const stagedVotes: PollVoteRecord[] = [];
    let syntheticSeq = this.#store.headSeq() + 1;

    for (let i = 0; i < count; i++) {
      const voterNum = startIdx + i;
      const profileDid = `did:key:z6MkHistVoter${voterNum}`;
      const integId = this.#internAuthoredBy(profileDid);
      const header = createRowLabelHeader({
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: integId,
        derivedConfId: PUBLIC_CONF_ID,
        derivedIntegId: integId,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      });
      const optionId = `opt-${(i % 4) + 1}`;
      const voteKey = voteKeyFor(profileDid, optionId);
      const voteType = colors[i % colors.length];
      const dayOffsetMs = ((i % 180) + 3) * 86_400_000;
      const castAt = baseHistoricalMs - dayOffsetMs;
      const fullTuple = buildPollTuple({
        relationId: VOTE_REL_ID,
        primaryKey: voteKey,
        values: [voteKey, profileDid, optionId, voteType, BigInt(castAt)],
        seq: syntheticSeq++,
        integId,
        header,
        writerPlanHash: this.#planBundle.planHash,
        issuerDid: profileDid,
      });
      pendingDeltas.push({
        relationId: VOTE_REL_ID,
        tuple: fullTuple,
        weight: 1,
      });
      stagedVotes.push({
        voteKey,
        profileDid,
        optionId,
        voteType,
        castAt,
      });
    }

    const chunkSize = 512;
    const waves: CommitWaveInput[] = [];
    for (let offset = 0; offset < pendingDeltas.length; offset += chunkSize) {
      waves.push({
        eventId: `ev-poll-hist-seed-${this.#eventSeq++}`,
        actorDid: ALICE_DID,
        timeSec: Math.floor(baseHistoricalMs / 1000),
        partition: { kind: "space" },
        deltas: pendingDeltas.slice(offset, offset + chunkSize),
        stagedOutboxIntents: [],
      });
    }
    this.#store.commitGroup(waves, counters ?? createWorkCounters());
    for (const vote of stagedVotes) {
      this.#indexVote(vote);
    }
    return count;
  }

  /** Total stored keyed votes across all calendar days. */
  get totalVoteCount(): number {
    return this.#votesByKey.size;
  }

  #internAuthoredBy(principalDid: string): IntegRecordId {
    return this.#cfcEngine.integTable.internRecord({
      valueBound: [authoredByAtom(principalDid)],
    });
  }

  #internRepresentsPrincipal(principalDid: string): IntegRecordId {
    return this.#cfcEngine.integTable.internRecord({
      valueBound: [
        representsPrincipalAtom(principalDid),
        authoredByAtom(principalDid),
      ],
    });
  }

  #internCallerInteg(principalDid: string): IntegRecordId {
    const currentHostDid = this.#getMeta("hostDid");
    if (currentHostDid !== undefined && currentHostDid === principalDid) {
      return this.#cfcEngine.integTable.internRecord({
        hereditary: [
          isAdminAtom(this.#store.spaceDid, currentHostDid),
          `cfc-is-admin:${this.#store.spaceDid}:${currentHostDid}`,
        ],
        valueBound: [authoredByAtom(principalDid)],
      });
    }
    return this.#cfcEngine.integTable.internRecord({
      valueBound: [authoredByAtom(principalDid)],
    });
  }

  #assertIsAdminFloor(
    viewerPrincipal: string,
    baseSchema: RelationSchema,
  ): void {
    const currentHostDid = this.#getMeta("hostDid");
    const targetHost = currentHostDid ?? "__no_host__";
    const requiredAtom = isAdminAtom(this.#store.spaceDid, targetHost);
    const requiredFloorTag =
      `cfc-is-admin:${this.#store.spaceDid}:${targetHost}`;
    const callerIntegId = this.#internCallerInteg(viewerPrincipal);
    if (
      !this.#cfcEngine.integTable.satisfiesRequiredFloor(callerIntegId, [
        requiredAtom,
        requiredFloorTag,
      ])
    ) {
      throw new Error(
        `CFC_INTEGRITY_FLOOR_UNMET: LunchPoll admin mutation requires IsAdmin integrity claim for host ${
          currentHostDid ?? "none"
        } (caller=${viewerPrincipal})`,
      );
    }
    const verdict = this.#cfcEngine.verifyCommitAttempt({
      actorContext: makePollActorContext(
        viewerPrincipal,
        Math.floor(this.#nowMs / 1000),
      ),
      pcConfId: PUBLIC_CONF_ID,
      pcIntegId: callerIntegId,
      writes: [{
        relation: baseSchema,
        slotId: 0,
        writtenConfId: PUBLIC_CONF_ID,
        writtenIntegId: callerIntegId,
        targetMaxConfId: PUBLIC_CONF_ID,
        requiredIntegFloor: [requiredFloorTag],
      }],
    });
    if (!verdict.permitted) {
      throw new Error(verdict.refusedReasons.join("; "));
    }
  }

  #verifyReviewedPollGesture(input: {
    readonly actorDid: string;
    readonly expectedSurfaceId: string;
    readonly expectedActionId: string;
    readonly override?: TrustedPollGestureOverride;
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

    const nowSec = Math.floor(this.#nowMs / 1000) + this.#eventSeq;
    const attestation = this.#hostChrome.renderAndAttest({
      planHash: ov?.planHash ?? this.#planBundle.planHash,
      surfaceId: actualSurfaceId,
      sourceState: ov?.sourceState ?? "confirmed",
      guardScope: ov?.guardScope ?? "space",
      containsIframe: ov?.containsIframe ?? false,
      visualState: {
        chromeMode: ov?.visualState?.chromeMode ?? "inline-action",
        isTrusted: ov?.visualState?.isTrusted ?? true,
        dwellMs: ov?.visualState?.dwellMs ?? 420,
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
      gestureNonce: ov?.gestureNonce ?? `nonce-poll-${this.#eventSeq++}`,
      disclosedSlots: [],
    });
    const res = this.#surfaceVerifier.verifyGestureAtHead({
      attestation,
      store: this.#store,
      endorsedPlanHashes: new Set([this.#planBundle.planHash]),
      livePolicyEpoch: 1,
      liveGrantEpoch: 1,
      commitTimeSec: nowSec + 1,
    });
    return res.verificationLatencyUs;
  }

  #hourBucketOf(ms: number): number {
    return Math.floor(ms / 3_600_000);
  }

  #indexVote(record: PollVoteRecord): void {
    const prev = this.#votesByKey.get(record.voteKey);
    if (prev) {
      const prevBucket = this.#votesByHourBucket.get(
        this.#hourBucketOf(prev.castAt),
      );
      prevBucket?.delete(record.voteKey);
    }
    this.#votesByKey.set(record.voteKey, record);
    const hourKey = this.#hourBucketOf(record.castAt);
    let bucket = this.#votesByHourBucket.get(hourKey);
    if (!bucket) {
      bucket = new Map<string, PollVoteRecord>();
      this.#votesByHourBucket.set(hourKey, bucket);
    }
    bucket.set(record.voteKey, record);
  }

  #unindexVote(voteKey: string): void {
    const prev = this.#votesByKey.get(voteKey);
    if (!prev) return;
    this.#votesByKey.delete(voteKey);
    const bucket = this.#votesByHourBucket.get(
      this.#hourBucketOf(prev.castAt),
    );
    if (bucket) {
      bucket.delete(voteKey);
      if (bucket.size === 0) {
        this.#votesByHourBucket.delete(this.#hourBucketOf(prev.castAt));
      }
    }
  }

  #activeVotesForDay(
    nowMs: number,
    timeZone: string | undefined,
    todayDate: string,
  ): readonly PollVoteRecord[] {
    const centerHour = this.#hourBucketOf(nowMs);
    const active: PollVoteRecord[] = [];
    for (let h = centerHour - 36; h <= centerHour + 36; h++) {
      const bucket = this.#votesByHourBucket.get(h);
      if (!bucket) continue;
      for (const vote of bucket.values()) {
        if (dayKeyOf(vote.castAt, timeZone) === todayDate) {
          active.push(vote);
        }
      }
    }
    return active;
  }

  #hydrateVotesFromStore(): void {
    this.#votesByKey.clear();
    this.#votesByHourBucket.clear();
    let maxIntegId = 0;
    const principalByIntegId = new Map<IntegRecordId, string>();
    for (const vt of this.#store.scanRelation(VOTE_REL_ID)) {
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(vt, slotStr(vt, 1), principalByIntegId),
      );
      this.#indexVote({
        voteKey: slotStr(vt, 0),
        profileDid: slotStr(vt, 1),
        optionId: slotStr(vt, 2),
        voteType: toVoteColor(slotStr(vt, 3)),
        castAt: slotNum(vt, 4),
      });
    }
    hydratePersistedIntegTable(
      this.#cfcEngine.integTable,
      maxIntegId,
      principalByIntegId,
    );
  }

  #assertJoined(principalDid: string): void {
    if (!this.#store.getTuple(USER_REL_ID, principalDid)) {
      throw new Error(`Principal ${principalDid} has not joined the poll`);
    }
  }

  #getMeta(key: string): string | undefined {
    const tuple = this.#store.getTuple(META_REL_ID, key);
    return tuple ? slotStr(tuple, 1) : undefined;
  }

  #setMeta(key: string, value: string, actorDid: string): void {
    const integId = this.#internAuthoredBy(actorDid);
    const fullTuple = buildPollTuple({
      relationId: META_REL_ID,
      primaryKey: key,
      values: [key, value],
      seq: this.#store.headSeq() + 1,
      integId,
      header: createRowLabelHeader({
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: integId,
        derivedConfId: PUBLIC_CONF_ID,
        derivedIntegId: integId,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      }),
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: actorDid,
    });
    const existing = this.#store.getTuple(META_REL_ID, key);
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: META_REL_ID, tuple: existing, weight: -1 },
        { relationId: META_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: META_REL_ID, tuple: fullTuple, weight: 1 }];
    this.#store.commitWave({
      eventId: `ev-poll-meta-${this.#eventSeq++}`,
      actorDid,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas,
      stagedOutboxIntents: [],
    });
  }

  #writeOptionTuple(
    id: string,
    title: string,
    order: number,
    addedByName: string,
    actorDid: string,
  ): void {
    const integId = this.#internCallerInteg(actorDid);
    const fullTuple = buildPollTuple({
      relationId: OPTION_REL_ID,
      primaryKey: id,
      values: [id, title, BigInt(order), addedByName],
      seq: this.#store.headSeq() + 1,
      integId,
      header: createRowLabelHeader({
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: integId,
        derivedConfId: PUBLIC_CONF_ID,
        derivedIntegId: integId,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      }),
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: actorDid,
    });
    this.#store.commitWave({
      eventId: `ev-poll-opt-${this.#eventSeq++}`,
      actorDid,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas: [{ relationId: OPTION_REL_ID, tuple: fullTuple, weight: 1 }],
      stagedOutboxIntents: [],
    });
  }

  #writeUserTuple(
    profileDid: string,
    id: string,
    name: string,
    color: string,
    joinOrder: number,
    actorDid: string,
  ): void {
    const integId = this.#internRepresentsPrincipal(profileDid);
    const fullTuple = buildPollTuple({
      relationId: USER_REL_ID,
      primaryKey: profileDid,
      values: [profileDid, id, name, color, BigInt(joinOrder)],
      seq: this.#store.headSeq() + 1,
      integId,
      header: createRowLabelHeader({
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: integId,
        derivedConfId: PUBLIC_CONF_ID,
        derivedIntegId: integId,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      }),
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: actorDid,
    });
    this.#store.commitWave({
      eventId: `ev-poll-user-${this.#eventSeq++}`,
      actorDid,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas: [{ relationId: USER_REL_ID, tuple: fullTuple, weight: 1 }],
      stagedOutboxIntents: [],
    });
  }

  #writeHistoryTuple(
    entry: HistoryEntry,
    seq: number,
    actorDid: string,
  ): void {
    const integId = this.#internCallerInteg(actorDid);
    const fullTuple = buildPollTuple({
      relationId: HISTORY_REL_ID,
      primaryKey: entry.id,
      values: [
        entry.id,
        entry.optionId,
        entry.title,
        entry.wentAt,
        JSON.stringify(entry.votes),
        BigInt(seq),
      ],
      seq: this.#store.headSeq() + 1,
      integId,
      header: createRowLabelHeader({
        declaredConfId: PUBLIC_CONF_ID,
        declaredIntegId: integId,
        derivedConfId: PUBLIC_CONF_ID,
        derivedIntegId: integId,
        shapeConfId: PUBLIC_CONF_ID,
        linkCarriedConfId: PUBLIC_CONF_ID,
      }),
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: actorDid,
    });
    this.#store.commitWave({
      eventId: `ev-poll-hist-${this.#eventSeq++}`,
      actorDid,
      timeSec: Math.floor(this.#nowMs / 1000),
      partition: { kind: "space" },
      deltas: [{ relationId: HISTORY_REL_ID, tuple: fullTuple, weight: 1 }],
      stagedOutboxIntents: [],
    });
  }

  #seedInitialPoll(): void {
    this.#setMeta("hostDid", ALICE_DID, ALICE_DID);
    const aliceName = this.#profiles?.profileFace(ALICE_DID)?.name ??
      "Alice Chen";
    const bobName = this.#profiles?.profileFace(BOB_DID)?.name ?? "Bob Rivera";
    const charlieName = this.#profiles?.profileFace(CHARLIE_DID)?.name ??
      "Charlie Kim";

    const spots = [
      "Mensho Tokyo Ramen",
      "La Taqueria",
      "Sushi Ran",
      "Tartine Manufactory",
    ];
    for (let i = 0; i < spots.length; i++) {
      const id = `opt-${this.#optionSeq++}`;
      this.#writeOptionTuple(id, spots[i], i, aliceName, ALICE_DID);
    }

    this.#writeUserTuple(
      ALICE_DID,
      "user-1",
      aliceName,
      PLAYER_COLORS[0],
      0,
      ALICE_DID,
    );
    this.#writeUserTuple(
      BOB_DID,
      "user-2",
      bobName,
      PLAYER_COLORS[1],
      1,
      BOB_DID,
    );
    this.#writeUserTuple(
      CHARLIE_DID,
      "user-3",
      charlieName,
      PLAYER_COLORS[2],
      2,
      CHARLIE_DID,
    );

    this.castVote({
      viewerPrincipal: ALICE_DID,
      optionId: "opt-1",
      voteType: "green",
      castAtMs: this.#nowMs,
    });
    this.castVote({
      viewerPrincipal: BOB_DID,
      optionId: "opt-1",
      voteType: "green",
      castAtMs: this.#nowMs,
    });
    this.castVote({
      viewerPrincipal: CHARLIE_DID,
      optionId: "opt-1",
      voteType: "yellow",
      castAtMs: this.#nowMs,
    });

    this.castVote({
      viewerPrincipal: ALICE_DID,
      optionId: "opt-2",
      voteType: "green",
      castAtMs: this.#nowMs,
    });
    this.castVote({
      viewerPrincipal: BOB_DID,
      optionId: "opt-2",
      voteType: "red",
      castAtMs: this.#nowMs,
    });

    this.castVote({
      viewerPrincipal: CHARLIE_DID,
      optionId: "opt-3",
      voteType: "green",
      castAtMs: this.#nowMs,
    });

    this.#historySeq += 1;
    this.#writeHistoryTuple(
      {
        id: "visit-1",
        optionId: "opt-2",
        title: "La Taqueria",
        wentAt: "2026-12-03",
        votes: [
          {
            voter: aliceName,
            voterProfileDid: ALICE_DID,
            optionTitle: "La Taqueria",
            color: "green",
          },
          {
            voter: bobName,
            voterProfileDid: BOB_DID,
            optionTitle: "La Taqueria",
            color: "green",
          },
        ],
      },
      1,
      ALICE_DID,
    );
    this.#historySeq += 1;
    this.#writeHistoryTuple(
      {
        id: "visit-2",
        optionId: "opt-1",
        title: "Mensho Tokyo Ramen",
        wentAt: "2026-12-05",
        votes: [
          {
            voter: aliceName,
            voterProfileDid: ALICE_DID,
            optionTitle: "Mensho Tokyo Ramen",
            color: "green",
          },
          {
            voter: bobName,
            voterProfileDid: BOB_DID,
            optionTitle: "Mensho Tokyo Ramen",
            color: "green",
          },
          {
            voter: charlieName,
            voterProfileDid: CHARLIE_DID,
            optionTitle: "Mensho Tokyo Ramen",
            color: "yellow",
          },
        ],
      },
      2,
      ALICE_DID,
    );
  }
}
