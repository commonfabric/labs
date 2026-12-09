/**
 * Typed client workspace wrapper around `PlanBundleRuntime` and
 * `compilePatternSource()` for `patterns/lunch-poll.tsx` (`LunchPoll`,
 * `<TrustedSurface>` participant join with `represents-principal`, keyed
 * single-tuple `.wasm` voting, `IsAdmin` host verbs, and `#now/300` rollover).
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";

import type { SplitCfcEngine } from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import { PlanBundleRuntime, type SeedTupleEntry } from "../runtime/mod.ts";
import {
  createWorkCounters,
  type PlanBundle,
  type ScalarValue,
  type TupleStore,
  type WorkCounters,
} from "../types.ts";
import type { TrustedChromeVisualState } from "../ui/mod.ts";
import {
  ALICE_DID,
  BOB_DID,
  CHARLIE_DID,
  type CompiledProfileWorkspace,
} from "./profile-home.ts";

/** Reviewed `<TrustedSurface>` surface ID for `LunchPoll`. */
export const LUNCH_POLL_SURFACE = "LunchPollBoard";

/** Reviewed `<TrustedSurface>` action ID for joining `LunchPoll`. */
export const LUNCH_POLL_JOIN_ACTION = "JoinPoll";

/** Reviewed `<TrustedSurface>` action ID for keyed voting in `LunchPoll`. */
export const LUNCH_POLL_VOTE_ACTION = "CastKeyedVote";

/** Verbatim untrusted TSX source loaded from `patterns/lunch-poll.tsx`. */
export const LUNCH_POLL_PATTERN_SOURCE = Deno.readTextFileSync(
  new URL("../../patterns/lunch-poll.tsx", import.meta.url),
);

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

/** Lunch Poll earthy theme matching `patterns/apps/lunch-poll/main.tsx`. */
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

/** Swatch hex codes matching `patterns/apps/lunch-poll/main.tsx`. */
export const VOTE_SWATCH: Readonly<Record<VoteColor, string>> = {
  green: "#2f8a64",
  yellow: "#d4a82f",
  red: "#a33b35",
};

/** Participant avatar colors matching `participant-identity-card.tsx`. */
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
  /** Option primary key (`opt-1`, etc.). */
  readonly id: string;

  /** Restaurant display title. */
  readonly title: string;

  /** Monotonic display order on the board. */
  readonly order: number;

  /** Display name of the host who added the option. */
  readonly addedByName: string;
}

/** Joined participant stored on the roster via their profile DID cell ref. */
export interface PollParticipant {
  /** Participant roster slot identifier (`user-1`, etc.). */
  readonly id: string;

  /** Participant principal / `#profile` DID. */
  readonly profileDid: string;

  /** Live display name resolved from `#profile` or stored fallback. */
  readonly name: string;

  /** Optional owner-verified `#profile` avatar. */
  readonly avatar?: string;

  /** Disambiguated uppercase initials badge. */
  readonly initials: string;

  /** Assigned player swatch color. */
  readonly color: string;

  /** Whether this participant currently holds `IsAdmin` host authority. */
  readonly isHost: boolean;
}

/** Single keyed vote stored under `voteKeyFor(profileDid, optionId)`. */
export interface PollVoteRecord {
  /** Canonical JSON tuple primary key `["<profileDid>","<optionId>"]`. */
  readonly voteKey: string;

  /** Voter principal DID stamped with `authored-by`. */
  readonly profileDid: string;

  /** Target restaurant option identifier. */
  readonly optionId: string;

  /** Selected three-color vote value. */
  readonly voteType: VoteColor;

  /** Vote timestamp in epoch milliseconds. */
  readonly castAt: number;
}

/** Frozen snapshot of one active vote captured when logging a visit. */
export interface VoteSnapshot {
  /** Voter display name at visit logging time. */
  readonly voter: string;

  /** Voter principal DID. */
  readonly voterProfileDid: string;

  /** Restaurant option title. */
  readonly optionTitle: string;

  /** Vote color recorded on the active day. */
  readonly color: VoteColor;
}

/** Logged restaurant visit stored in "Recently eaten". */
export interface HistoryEntry {
  /** Visit entry primary key (`visit-1`, etc.). */
  readonly id: string;

  /** Source restaurant option identifier. */
  readonly optionId: string;

  /** Restaurant title preserved even after option removal. */
  readonly title: string;

  /** Calendar date `"YYYY-MM-DD"` of the visit. */
  readonly wentAt: string;

  /** Active vote snapshots frozen when the visit was logged. */
  readonly votes: readonly VoteSnapshot[];
}

/** Aggregated stats per restaurant across `HistoryEntry[]`. */
export interface PlaceStat {
  /** Restaurant title. */
  readonly title: string;

  /** Total logged visits to this restaurant. */
  readonly visits: number;

  /** Cumulative green votes across logged visits. */
  readonly greens: number;

  /** Cumulative yellow votes across logged visits. */
  readonly yellows: number;

  /** Cumulative red votes across logged visits. */
  readonly reds: number;
}

/** Voter detail chip rendered on a `PollOptionCard`. */
export interface OptionVoterChip {
  /** Voter principal DID. */
  readonly profileDid: string;

  /** Voter display name. */
  readonly name: string;

  /** Optional owner-verified `#profile` avatar. */
  readonly avatar?: string;

  /** Disambiguated uppercase initials badge. */
  readonly initials: string;

  /** Player swatch color. */
  readonly color: string;

  /** Vote color cast on this option. */
  readonly voteType: VoteColor;
}

/** Per-option tally computed for the active calendar day. */
export interface OptionTally {
  /** Backing restaurant option metadata. */
  readonly option: PollOption;

  /** Count of active green votes today. */
  readonly greens: number;

  /** Count of active yellow votes today. */
  readonly yellows: number;

  /** Count of active red votes today. */
  readonly reds: number;

  /** Total active votes today (`greens + yellows + reds`). */
  readonly totalVotes: number;

  /** Ordered voter chips for today's votes on this option. */
  readonly voters: readonly OptionVoterChip[];

  /** Active viewer's own vote color on this option, if cast today. */
  readonly viewerVote?: VoteColor;
}

/** Ranked option plus today's overall board view and frontier metadata. */
export interface LunchPollBoardView {
  /** Poll board title. */
  readonly title: string;

  /** Active calendar day `"YYYY-MM-DD"` in `timeZone`. */
  readonly todayDate: string;

  /** IANA timezone identifier used to evaluate `todayDate`. */
  readonly timeZone: string;

  /** Whether this `(headSeq, timeZone, todayDate)` view hit the warm frontier. */
  readonly frontierHit: boolean;

  /** WAL records written during view evaluation (always `0`). */
  readonly walRecordsWritten: number;

  /** Current `IsAdmin` host principal DID, if assigned. */
  readonly hostDid?: string;

  /** Highest-ranked option under the Cozy Lunch Poll rule. */
  readonly winner?: OptionTally;

  /** All options ranked by fewest reds, most greens, most yellows, then order. */
  readonly options: readonly OptionTally[];

  /** Joined participants with live `#profile` faces and unique initials. */
  readonly participants: readonly PollParticipant[];

  /** Up to `MAX_HISTORY` most recent restaurant visits. */
  readonly history: readonly HistoryEntry[];

  /** Lifetime restaurant statistics aggregated across all visit history. */
  readonly lunchStats: readonly PlaceStat[];

  /** Per-viewer prompt message when a profileless join was attempted. */
  readonly joinMessage?: string;
}

/** Result of a single keyed vote cast, recast, or toggle-clear operation. */
export interface CastVoteResult {
  /** Canonical vote primary key `voteKeyFor(viewerPrincipal, optionId)`. */
  readonly voteKey: string;

  /** Transition applied by the `.wasm` `castVote` handler. */
  readonly action: "cast" | "recast" | "cleared";

  /** Deterministic work counters accumulated during the turn. */
  readonly counters: WorkCounters;
}

/** Returns the canonical primary key for a `(profileDid, optionId)` vote row. */
export function voteKeyFor(profileDid: string, optionId: string): string {
  return JSON.stringify([profileDid, optionId]);
}

const COMBINING_MARK = /\p{Mark}/u;
const ZERO_WIDTH_JOINER = "\u200D";
const BATCH_DELETE_CHUNK_SIZE = 1_500;

/** Helper for `getInitialsByName()`, which segments grapheme-like clusters. */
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

/** Helper for `getInitialsByName()`, which computes 1-2 uppercase initials. */
function getDefaultInitials(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "?";
  const initials = trimmed.split(/\s+/).map((word) =>
    displayCharactersOf(word)[0] ?? ""
  ).join("").toUpperCase();
  return displayCharactersOf(initials).slice(0, 2).join("");
}

/** Helper for `getInitialsByName()`, which strips whitespace and uppercases. */
function compactName(name: string): string {
  return name.trim().split(/\s+/).join("").toUpperCase();
}

/** Helper for `getInitialsByName()`, which finds a distinguishing 2nd letter. */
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
 * Computes unique uppercase initials or disambiguated tags across colliding
 * participant names, matching `patterns/apps/lunch-poll/main.tsx`.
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

/** Helper for `dayKeyOf()`, which memoizes `Intl.DateTimeFormat` per zone. */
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

/** Formats epoch `ms` into calendar day key `"YYYY-MM-DD"` in `timeZone`. */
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

/** Aggregates `"Lunch stats"` (`PlaceStat[]`) from visit `history`. */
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

/** Helper reading a string field from a projected view record. */
function recStr(
  record: Readonly<Record<string, ScalarValue>>,
  key: string,
): string {
  const val = record[key];
  return typeof val === "string" ? val : "";
}

/** Helper reading a numeric (`number` or `bigint`) field from a view record. */
function recNum(
  record: Readonly<Record<string, ScalarValue>>,
  key: string,
): number {
  const val = record[key];
  if (typeof val === "bigint") return Number(val);
  return typeof val === "number" ? val : 0;
}

/** Helper narrowing a stored vote color string to `VoteColor`. */
function toVoteColor(val: string): VoteColor {
  if (val === "yellow" || val === "red") return val;
  return "green";
}

/** Helper narrowing `.wasm` `castVote` return value to `CastVoteResult["action"]`. */
function toCastAction(val: ScalarValue | unknown): CastVoteResult["action"] {
  if (val === "recast" || val === "cleared") return val;
  return "cast";
}

/** Helper parsing serialized `VoteSnapshot[]` JSON from a `History` row. */
function parseVoteSnapshots(raw: string): VoteSnapshot[] {
  const parsed: unknown = JSON.parse(raw);
  if (!Array.isArray(parsed)) return [];
  const out: VoteSnapshot[] = [];
  for (const item of parsed) {
    if (!isObjectNotArray(item)) {
      continue;
    }
    const voter = item.voter;
    const voterProfileDid = item.voterProfileDid;
    const optionTitle = item.optionTitle;
    const color = item.color;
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

/** Helper extracting the numeric suffix from `prefix-N` identifiers. */
function parsePrefixedSeq(id: string, prefix: string): number {
  if (!id.startsWith(prefix)) return 0;
  const parsed = Number.parseInt(id.slice(prefix.length), 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
}

/**
 * Typed client workspace driving `patterns/lunch-poll.tsx` exclusively through
 * `PlanBundleRuntime`.
 */
export class CompiledLunchPollWorkspace {
  readonly #runtime: PlanBundleRuntime;
  readonly #profiles: CompiledProfileWorkspace | undefined;
  readonly #joinMessages = new Map<string, string>();
  readonly #seenBoardBuckets = new Set<string>();
  readonly #votesByKey = new Map<string, PollVoteRecord>();
  readonly #votesByHourBucket = new Map<number, Map<string, PollVoteRecord>>();
  #lastMutatedSeq = -1;
  #optionSeq = 1;
  #historySeq = 1;
  #nowMs: number;

  /** Constructs an instance wrapping a verified `PlanBundleRuntime`. */
  constructor(
    runtime: PlanBundleRuntime,
    profiles: CompiledProfileWorkspace | undefined,
    nowMs: number,
  ) {
    this.#runtime = runtime;
    this.#profiles = profiles;
    this.#nowMs = nowMs;

    this.#runtime.acquireViewLease("optionsView");
    this.#runtime.acquireViewLease("participantsView");
    this.#runtime.acquireViewLease("allHistoryView");
    this.#runtime.acquireViewLease("metaView");

    if (this.#runtime.tupleStore.headSeq() > 0) {
      this.#hydrateFromRuntime();
    } else {
      this.#seedInitialPoll();
    }
  }

  //
  // Instance members
  //

  /** Underlying `PlanBundleRuntime` executing all `.wasm` handlers and views. */
  get runtime(): PlanBundleRuntime {
    return this.#runtime;
  }

  /** Compiled `PlanBundle` produced from `LUNCH_POLL_PATTERN_SOURCE`. */
  get planBundle(): PlanBundle {
    return this.#runtime.bundle;
  }

  /** Backing `TupleStore`. */
  get tupleStore(): TupleStore {
    return this.#runtime.tupleStore;
  }

  /** Backing `SplitCfcEngine` holding `represents-principal`, `authored-by`, and `IsAdmin`. */
  get cfcEngine(): SplitCfcEngine {
    return this.#runtime.cfcEngine;
  }

  /** Total stored keyed votes across all calendar days. */
  get totalVoteCount(): number {
    return this.#votesByKey.size;
  }

  /** Advances or sets the workspace `#now/300` clock in epoch milliseconds. */
  setNowMs(nowMs: number): void {
    this.#nowMs = nowMs;
  }

  /** Releases runtime and SQLite resources cleanly. */
  close(): void {
    this.#runtime.close();
  }

  /** Verifies every emitted `TypedSsaFunction` via `PlanBundleRuntime`. */
  verifyCompiledFunctions(): boolean {
    return this.#runtime.verifyBundleFunctions();
  }

  /**
   * Returns the kernel-attested `represents-principal` integrity claim from a
   * stored participant tuple via `PlanBundleRuntime`.
   */
  representedPrincipalOfParticipant(profileDid: string): string | undefined {
    return this.#runtime.representedPrincipalOf("users", profileDid);
  }

  /**
   * Returns the kernel-attested `authored-by` integrity claim from a stored
   * vote tuple via `PlanBundleRuntime`.
   */
  authoredPrincipalOfVote(voteKey: string): string | undefined {
    return this.#runtime.authoredPrincipalOf("votes", voteKey);
  }

  /**
   * Joins `viewerPrincipal` via the `<TrustedSurface>` `.wasm` `joinPoll`
   * handler (`representsCallerCheck: { companionProfileSpace: "#profile" }`).
   * When `#profile` has not been created yet, records `JOIN_NEEDS_PROFILE`.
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
    const currentParticipants = this.#runtime.queryView("participantsView", {
      viewerDid: viewerPrincipal,
      nowMs: this.#nowMs,
    }).records;
    const joinOrder = currentParticipants.length;
    const color = PLAYER_COLORS[joinOrder % PLAYER_COLORS.length];
    const face = this.#profiles?.profileFace(viewerPrincipal);
    const candidateName = face?.name ?? viewerPrincipal;

    try {
      const res = this.#runtime.dispatchHandler("joinPoll", {
        callerDid: viewerPrincipal,
        nowMs: this.#nowMs,
        gestureOverride: options?.gesture,
        args: {
          participantId: `user-${joinOrder + 1}`,
          name: candidateName,
          color,
          joinOrder: BigInt(joinOrder),
        },
      });
      this.#joinMessages.delete(viewerPrincipal);
      const board = this.getPollView({ viewerDid: viewerPrincipal });
      const participant = board.participants.find((p) =>
        p.profileDid === viewerPrincipal
      );
      return {
        joined: true,
        participant,
        verifyLatencyUs: res.wasmExecUs,
      };
    } catch (err) {
      if (
        err instanceof Error &&
        err.message.includes("CFC_REPRESENTATION_REQUIRED") &&
        this.#profiles?.wishProfile(viewerPrincipal) === undefined
      ) {
        this.#joinMessages.set(viewerPrincipal, JOIN_NEEDS_PROFILE);
        return {
          joined: false,
          joinMessage: JOIN_NEEDS_PROFILE,
        };
      }
      throw err;
    }
  }

  /** Transfers `IsAdmin` host privileges via the `.wasm` `claimHost` handler. */
  claimHost(viewerPrincipal: string): string {
    this.#runtime.dispatchHandler("claimHost", {
      callerDid: viewerPrincipal,
      nowMs: this.#nowMs,
    });
    return viewerPrincipal;
  }

  /** Host verb (`IsAdmin` via `adminMetaCheck`): adds a lunch option in `.wasm`. */
  addOption(input: {
    readonly viewerPrincipal: string;
    readonly title: string;
  }): PollOption {
    const existingOptions = this.#runtime.queryView("optionsView", {
      viewerDid: input.viewerPrincipal,
      nowMs: this.#nowMs,
    }).records;
    let maxOrder = -1;
    for (const rec of existingOptions) {
      const ord = recNum(rec, "order");
      if (ord > maxOrder) maxOrder = ord;
    }
    const id = `opt-${this.#optionSeq}`;
    const order = maxOrder + 1;
    const participantRec = this.#runtime.queryView("participantsView", {
      lookupKey: input.viewerPrincipal,
      nowMs: this.#nowMs,
    }).records[0];
    const addedByName =
      this.#profiles?.profileFace(input.viewerPrincipal)?.name ??
        (participantRec !== undefined ? recStr(participantRec, "name") : "") ??
        "Host";
    const resolvedAddedBy = addedByName || "Host";

    this.#runtime.dispatchHandler("addOption", {
      callerDid: input.viewerPrincipal,
      nowMs: this.#nowMs,
      args: {
        optionId: id,
        title: input.title,
        order: BigInt(order),
        addedByName: resolvedAddedBy,
      },
    });
    this.#optionSeq += 1;
    return {
      id,
      title: input.title.trim(),
      order,
      addedByName: resolvedAddedBy,
    };
  }

  /**
   * Host verb (`IsAdmin` via `adminMetaCheck`): removes an option and its keyed
   * votes via `.wasm` `removeOption` while preserving `History`.
   */
  removeOption(input: {
    readonly viewerPrincipal: string;
    readonly optionId: string;
  }): boolean {
    const matchingVoteKeys: string[] = [];
    for (const vr of this.#votesByKey.values()) {
      if (vr.optionId === input.optionId) {
        matchingVoteKeys.push(vr.voteKey);
      }
    }

    if (matchingVoteKeys.length <= BATCH_DELETE_CHUNK_SIZE) {
      const res = this.#runtime.dispatchHandler("removeOption", {
        callerDid: input.viewerPrincipal,
        nowMs: this.#nowMs,
        args: {
          optionId: input.optionId,
          voteKeysNl: matchingVoteKeys.length > 0
            ? matchingVoteKeys.join("\n")
            : null,
        },
      });
      if (res.returnValue === true) {
        for (const vk of matchingVoteKeys) {
          this.#unindexVote(vk);
        }
        return true;
      }
      return false;
    }

    const firstChunk = matchingVoteKeys.slice(0, BATCH_DELETE_CHUNK_SIZE);
    const firstRes = this.#runtime.dispatchHandler("removeOption", {
      callerDid: input.viewerPrincipal,
      nowMs: this.#nowMs,
      args: {
        optionId: input.optionId,
        voteKeysNl: firstChunk.join("\n"),
      },
    });
    if (firstRes.returnValue !== true) {
      return false;
    }
    for (
      let offset = BATCH_DELETE_CHUNK_SIZE;
      offset < matchingVoteKeys.length;
      offset += BATCH_DELETE_CHUNK_SIZE
    ) {
      const chunk = matchingVoteKeys.slice(
        offset,
        offset + BATCH_DELETE_CHUNK_SIZE,
      );
      this.#runtime.dispatchHandler("resetVotes", {
        callerDid: input.viewerPrincipal,
        nowMs: this.#nowMs,
        args: { voteKeysNl: chunk.join("\n") },
      });
    }
    for (const vk of matchingVoteKeys) {
      this.#unindexVote(vk);
    }
    return true;
  }

  /**
   * Keyed single-tuple vote cast, recast, and same-color toggle clear executed
   * 100% through `PlanBundleRuntime.dispatchHandler("castVote")` inside `.wasm`
   * (`rowsVisited === 1` on recast/toggle, `walRecordsWritten === 1`).
   */
  castVote(input: {
    readonly viewerPrincipal: string;
    readonly voterProfileDid?: string;
    readonly overrideVoteKey?: string;
    readonly optionId: string;
    readonly voteType: VoteColor;
    readonly castAtMs?: number;
    readonly counters?: WorkCounters;
  }): CastVoteResult {
    const claimedVoterDid = input.voterProfileDid ?? input.viewerPrincipal;
    const voteKey = input.overrideVoteKey ??
      voteKeyFor(claimedVoterDid, input.optionId);
    const castAt = input.castAtMs ?? this.#nowMs;
    const counters = input.counters ?? createWorkCounters();
    const prev = this.#votesByKey.get(voteKey);

    const res = this.#runtime.dispatchHandler("castVote", {
      callerDid: input.viewerPrincipal,
      nowMs: castAt,
      counters,
      args: {
        claimedVoterDid,
        voteKey,
        optionId: input.optionId,
        voteType: input.voteType,
        prevVoteType: prev !== undefined ? prev.voteType : null,
        prevVoterDid: prev !== undefined ? prev.profileDid : null,
      },
    });

    const action = toCastAction(res.returnValue);
    if (action === "cleared") {
      this.#unindexVote(voteKey);
    } else {
      this.#indexVote({
        voteKey,
        profileDid: input.viewerPrincipal,
        optionId: input.optionId,
        voteType: input.voteType,
        castAt,
      });
    }

    return {
      voteKey,
      action,
      counters,
    };
  }

  /** Host verb (`IsAdmin` via `adminMetaCheck`): clears all votes in `.wasm`. */
  resetVotes(input: { readonly viewerPrincipal: string }): number {
    const allKeys = [...this.#votesByKey.keys()];
    if (allKeys.length === 0) {
      this.#runtime.dispatchHandler("resetVotes", {
        callerDid: input.viewerPrincipal,
        nowMs: this.#nowMs,
        args: { voteKeysNl: null },
      });
      return 0;
    }

    let totalCleared = 0;
    for (
      let offset = 0;
      offset < allKeys.length;
      offset += BATCH_DELETE_CHUNK_SIZE
    ) {
      const chunk = allKeys.slice(offset, offset + BATCH_DELETE_CHUNK_SIZE);
      const res = this.#runtime.dispatchHandler("resetVotes", {
        callerDid: input.viewerPrincipal,
        nowMs: this.#nowMs,
        args: { voteKeysNl: chunk.join("\n") },
      });
      totalCleared += typeof res.returnValue === "bigint"
        ? Number(res.returnValue)
        : chunk.length;
    }
    this.#votesByKey.clear();
    this.#votesByHourBucket.clear();
    return totalCleared;
  }

  /**
   * Host verb (`IsAdmin` via `adminMetaCheck`): logs a completed meal via
   * `.wasm` `logVisit`, freezing active `VoteSnapshot`s into `History`.
   */
  logVisit(input: {
    readonly viewerPrincipal: string;
    readonly optionId: string;
    readonly wentAt?: string;
    readonly timeZone?: string;
  }): HistoryEntry {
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
      const oTitle = optionTitleById.get(vr.optionId);
      if (oTitle === undefined) continue;
      const participantName = participantByDid.get(vr.profileDid)?.name ??
        this.#profiles?.profileFace(vr.profileDid)?.name ??
        vr.profileDid;
      votes.push({
        voter: participantName,
        voterProfileDid: vr.profileDid,
        optionTitle: oTitle,
        color: vr.voteType,
      });
    }

    const wentAt = input.wentAt ?? activeDay;
    const historyId = `visit-${this.#historySeq}`;
    const seq = this.#historySeq;
    const res = this.#runtime.dispatchHandler("logVisit", {
      callerDid: input.viewerPrincipal,
      nowMs: this.#nowMs,
      args: {
        historyId,
        optionId: input.optionId,
        wentAt,
        votesJson: JSON.stringify(votes),
        seq: BigInt(seq),
      },
    });
    this.#historySeq += 1;
    const title = typeof res.returnValue === "string"
      ? res.returnValue
      : (optionTitleById.get(input.optionId) ?? "");

    return {
      id: historyId,
      optionId: input.optionId,
      title,
      wentAt,
      votes,
    };
  }

  /** Host verb (`IsAdmin` via `adminMetaCheck`): removes one visit in `.wasm`. */
  removeHistoryEntry(input: {
    readonly viewerPrincipal: string;
    readonly historyId: string;
  }): boolean {
    const res = this.#runtime.dispatchHandler("removeHistoryEntry", {
      callerDid: input.viewerPrincipal,
      nowMs: this.#nowMs,
      args: { historyId: input.historyId },
    });
    return res.returnValue === true;
  }

  /** Host verb (`IsAdmin` via `adminMetaCheck`): clears visit history in `.wasm`. */
  clearHistory(input: { readonly viewerPrincipal: string }): number {
    const historyRecords = this.#runtime.queryView("allHistoryView", {
      viewerDid: input.viewerPrincipal,
      nowMs: this.#nowMs,
    }).records;
    const allIds = historyRecords.map((r) => recStr(r, "id")).filter((id) =>
      id.length > 0
    );
    if (allIds.length === 0) {
      this.#runtime.dispatchHandler("clearHistory", {
        callerDid: input.viewerPrincipal,
        nowMs: this.#nowMs,
        args: { historyIdsNl: null },
      });
      return 0;
    }

    let cleared = 0;
    for (
      let offset = 0;
      offset < allIds.length;
      offset += BATCH_DELETE_CHUNK_SIZE
    ) {
      const chunk = allIds.slice(offset, offset + BATCH_DELETE_CHUNK_SIZE);
      const res = this.#runtime.dispatchHandler("clearHistory", {
        callerDid: input.viewerPrincipal,
        nowMs: this.#nowMs,
        args: { historyIdsNl: chunk.join("\n") },
      });
      cleared += typeof res.returnValue === "bigint"
        ? Number(res.returnValue)
        : chunk.length;
    }
    return cleared;
  }

  /**
   * Computes the reactive Lunch Poll board view for `(viewerDid, timeZone)`
   * through `PlanBundleRuntime.queryView()` + active-day hour buckets with `0`
   * WAL writes on read or `#now/300` timezone rollover.
   */
  getPollView(options?: {
    readonly viewerDid?: string;
    readonly timeZone?: string;
    readonly nowMs?: number;
  }): LunchPollBoardView {
    const nowMs = options?.nowMs ?? this.#nowMs;
    const timeZone = options?.timeZone ?? "UTC";
    const todayDate = dayKeyOf(nowMs, timeZone);
    const headSeq = this.#runtime.tupleStore.headSeq();
    if (headSeq !== this.#lastMutatedSeq) {
      this.#seenBoardBuckets.clear();
      this.#lastMutatedSeq = headSeq;
    }
    const bucketKey = `${timeZone}:${todayDate}`;
    const frontierHit = this.#seenBoardBuckets.has(bucketKey);
    if (!frontierHit) {
      this.#seenBoardBuckets.add(bucketKey);
    }

    const userRecords = [
      ...this.#runtime.queryView("participantsView", {
        viewerDid: options?.viewerDid,
        viewerTzBucket: bucketKey,
        nowMs,
      }).records,
    ].sort((a, b) => recNum(a, "joinOrder") - recNum(b, "joinOrder"));

    const rawNames = userRecords.map((u) => {
      const profileDid = recStr(u, "profileDid");
      const companionName = recStr(u, "profileName");
      return this.#profiles?.profileFace(profileDid)?.name ??
        (companionName.length > 0 ? companionName : recStr(u, "name"));
    });
    const initialsByName = getInitialsByName(rawNames);

    const metaRec = this.#runtime.queryView("metaView", {
      lookupKey: "hostDid",
      nowMs,
    }).records[0];
    const rawHostDid = metaRec !== undefined ? recStr(metaRec, "value") : "";
    const hostDid = rawHostDid.length > 0 ? rawHostDid : undefined;

    const participants: PollParticipant[] = userRecords.map((u, idx) => {
      const profileDid = recStr(u, "profileDid");
      const face = this.#profiles?.profileFace(profileDid);
      const companionName = recStr(u, "profileName");
      const liveName = face?.name ??
        (companionName.length > 0 ? companionName : recStr(u, "name"));
      const companionAvatarRaw = u.profileAvatar;
      const verifiedAvatar = face !== undefined
        ? face.avatar
        : (typeof companionAvatarRaw === "string" &&
            companionAvatarRaw.trim() !== ""
          ? companionAvatarRaw
          : undefined);
      return {
        id: recStr(u, "id"),
        profileDid,
        name: liveName,
        ...(verifiedAvatar !== undefined ? { avatar: verifiedAvatar } : {}),
        initials: initialsByName.get(liveName) ?? getDefaultInitials(liveName),
        color: recStr(u, "color") || PLAYER_COLORS[idx % PLAYER_COLORS.length],
        isHost: hostDid === profileDid,
      };
    });
    const participantMap = new Map(participants.map((p) => [p.profileDid, p]));

    const optionRecords = [
      ...this.#runtime.queryView("optionsView", {
        viewerDid: options?.viewerDid,
        viewerTzBucket: bucketKey,
        nowMs,
      }).records,
    ].sort((a, b) => recNum(a, "order") - recNum(b, "order"));

    const pollOptions: PollOption[] = optionRecords.map((o) => ({
      id: recStr(o, "id"),
      title: recStr(o, "title"),
      order: recNum(o, "order"),
      addedByName: recStr(o, "addedByName") || "Host",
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
        const avatar = participant?.avatar ?? face?.avatar;
        voters.push({
          profileDid,
          name,
          ...(avatar !== undefined ? { avatar } : {}),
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

    const historyAll = [
      ...this.#runtime.queryView("allHistoryView", {
        viewerDid: options?.viewerDid,
        nowMs,
      }).records,
    ]
      .sort((a, b) => recNum(b, "seq") - recNum(a, "seq"))
      .map((h) => ({
        id: recStr(h, "id"),
        optionId: recStr(h, "optionId"),
        title: recStr(h, "title"),
        wentAt: recStr(h, "wentAt"),
        votes: parseVoteSnapshots(recStr(h, "votesJson")),
      }));
    const history = historyAll.slice(0, MAX_HISTORY);
    const lunchStats = summarizePlaces(historyAll);
    const joinMessage = options?.viewerDid !== undefined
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
   * Executes a `voterCount * optionCount` keyed-vote burst where every single
   * vote executes through `PlanBundleRuntime.dispatchHandler("castVote")`
   * inside `.wasm`.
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
    const work = counters ?? createWorkCounters();
    let waveCount = 0;

    for (let v = 0; v < voterCount; v++) {
      const voterDid = `did:key:z6MkBurstVoter${v + 1}`;
      for (let o = 0; o < optionCount; o++) {
        const optionId = `opt-${(o % 4) + 1}`;
        const voteType = colors[(v + o) % colors.length];
        this.castVote({
          viewerPrincipal: voterDid,
          optionId,
          voteType,
          castAtMs: this.#nowMs,
          counters: work,
        });
        waveCount += 1;
      }
    }

    return {
      waveCount,
      committedSeq: this.#runtime.tupleStore.headSeq(),
      counters: work,
    };
  }

  /**
   * Seeds `count` historical votes across past calendar days into SQLite WAL
   * via `PlanBundleRuntime.seedTuples()` for `#now/300` history-invariance
   * benchmarks.
   */
  seedHistoricalVotes(count: number, counters?: WorkCounters): number {
    if (count <= 0) return 0;
    const colors: readonly VoteColor[] = ["green", "yellow", "red"];
    const baseHistoricalMs = this.#nowMs - 7 * 86_400_000;
    const startIdx = this.#votesByKey.size + 1;
    const entries: SeedTupleEntry[] = [];
    const stagedVotes: PollVoteRecord[] = [];

    for (let i = 0; i < count; i++) {
      const voterNum = startIdx + i;
      const profileDid = `did:key:z6MkHistVoter${voterNum}`;
      const optionId = `opt-${(i % 4) + 1}`;
      const voteKey = voteKeyFor(profileDid, optionId);
      const voteType = colors[i % colors.length];
      const dayOffsetMs = ((i % 180) + 3) * 86_400_000;
      const castAt = baseHistoricalMs - dayOffsetMs;
      entries.push({
        relation: "votes",
        primaryKey: voteKey,
        values: {
          voteKey,
          profileDid,
          optionId,
          voteType,
          castAt: BigInt(castAt),
        },
        actorDid: profileDid,
        nowMs: castAt,
      });
      stagedVotes.push({
        voteKey,
        profileDid,
        optionId,
        voteType,
        castAt,
      });
    }

    this.#runtime.seedTuples(entries, counters);
    for (const vote of stagedVotes) {
      this.#indexVote(vote);
    }
    return count;
  }

  /** Helper converting epoch milliseconds to a 1-hour bucket key. */
  #hourBucketOf(ms: number): number {
    return Math.floor(ms / 3_600_000);
  }

  /** Helper indexing a committed `PollVoteRecord` into active-day hour buckets. */
  #indexVote(record: PollVoteRecord): void {
    const prev = this.#votesByKey.get(record.voteKey);
    if (prev !== undefined) {
      const prevBucket = this.#votesByHourBucket.get(
        this.#hourBucketOf(prev.castAt),
      );
      prevBucket?.delete(record.voteKey);
    }
    this.#votesByKey.set(record.voteKey, record);
    const hourKey = this.#hourBucketOf(record.castAt);
    let bucket = this.#votesByHourBucket.get(hourKey);
    if (bucket === undefined) {
      bucket = new Map<string, PollVoteRecord>();
      this.#votesByHourBucket.set(hourKey, bucket);
    }
    bucket.set(record.voteKey, record);
  }

  /** Helper removing a deleted `voteKey` from the active-day hour buckets. */
  #unindexVote(voteKey: string): void {
    const prev = this.#votesByKey.get(voteKey);
    if (prev === undefined) return;
    this.#votesByKey.delete(voteKey);
    const hourKey = this.#hourBucketOf(prev.castAt);
    const bucket = this.#votesByHourBucket.get(hourKey);
    if (bucket !== undefined) {
      bucket.delete(voteKey);
      if (bucket.size === 0) {
        this.#votesByHourBucket.delete(hourKey);
      }
    }
  }

  /**
   * Helper scanning only the `±36` hour buckets around `nowMs` so `#now/300`
   * timezone rollover stays `O(activeDayVotes)` regardless of historical WAL size.
   */
  #activeVotesForDay(
    nowMs: number,
    timeZone: string | undefined,
    todayDate: string,
  ): readonly PollVoteRecord[] {
    const centerHour = this.#hourBucketOf(nowMs);
    const active: PollVoteRecord[] = [];
    for (let h = centerHour - 36; h <= centerHour + 36; h++) {
      const bucket = this.#votesByHourBucket.get(h);
      if (bucket === undefined) continue;
      for (const vote of bucket.values()) {
        if (dayKeyOf(vote.castAt, timeZone) === todayDate) {
          active.push(vote);
        }
      }
    }
    return active;
  }

  /** Helper restoring sequence counters and vote buckets on cold DB reopen. */
  #hydrateFromRuntime(): void {
    this.#votesByKey.clear();
    this.#votesByHourBucket.clear();
    for (const vt of this.#runtime.scanProjectedRelation("votes")) {
      this.#indexVote({
        voteKey: recStr(vt.record, "voteKey"),
        profileDid: recStr(vt.record, "profileDid"),
        optionId: recStr(vt.record, "optionId"),
        voteType: toVoteColor(recStr(vt.record, "voteType")),
        castAt: recNum(vt.record, "castAt"),
      });
    }
    for (const opt of this.#runtime.scanProjectedRelation("options")) {
      const seq = parsePrefixedSeq(opt.primaryKey, "opt-");
      if (seq >= this.#optionSeq) {
        this.#optionSeq = seq + 1;
      }
    }
    for (const hist of this.#runtime.scanProjectedRelation("history")) {
      const seq = Math.max(
        parsePrefixedSeq(hist.primaryKey, "visit-"),
        recNum(hist.record, "seq"),
      );
      if (seq >= this.#historySeq) {
        this.#historySeq = seq + 1;
      }
    }
  }

  /** Helper seeding initial participants, options, votes, and visit history. */
  #seedInitialPoll(): void {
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
    const seedEntries: SeedTupleEntry[] = [
      {
        relation: "pollMeta",
        primaryKey: "hostDid",
        values: { key: "hostDid", value: ALICE_DID },
        actorDid: ALICE_DID,
        nowMs: this.#nowMs,
      },
      {
        relation: "users",
        primaryKey: ALICE_DID,
        values: {
          profileDid: ALICE_DID,
          id: "user-1",
          name: aliceName,
          color: PLAYER_COLORS[0],
          joinOrder: 0n,
        },
        actorDid: ALICE_DID,
        nowMs: this.#nowMs,
      },
      {
        relation: "users",
        primaryKey: BOB_DID,
        values: {
          profileDid: BOB_DID,
          id: "user-2",
          name: bobName,
          color: PLAYER_COLORS[1],
          joinOrder: 1n,
        },
        actorDid: BOB_DID,
        nowMs: this.#nowMs,
      },
      {
        relation: "users",
        primaryKey: CHARLIE_DID,
        values: {
          profileDid: CHARLIE_DID,
          id: "user-3",
          name: charlieName,
          color: PLAYER_COLORS[2],
          joinOrder: 2n,
        },
        actorDid: CHARLIE_DID,
        nowMs: this.#nowMs,
      },
    ];

    for (let i = 0; i < spots.length; i++) {
      const id = `opt-${this.#optionSeq++}`;
      seedEntries.push({
        relation: "options",
        primaryKey: id,
        values: {
          id,
          title: spots[i],
          order: BigInt(i),
          addedByName: aliceName,
        },
        actorDid: ALICE_DID,
        nowMs: this.#nowMs,
      });
    }

    const visit1Votes: readonly VoteSnapshot[] = [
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
    ];
    const visit2Votes: readonly VoteSnapshot[] = [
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
    ];
    seedEntries.push(
      {
        relation: "history",
        primaryKey: "visit-1",
        values: {
          id: "visit-1",
          optionId: "opt-2",
          title: "La Taqueria",
          wentAt: "2026-12-03",
          votesJson: JSON.stringify(visit1Votes),
          seq: 1n,
        },
        actorDid: ALICE_DID,
        nowMs: this.#nowMs,
      },
      {
        relation: "history",
        primaryKey: "visit-2",
        values: {
          id: "visit-2",
          optionId: "opt-1",
          title: "Mensho Tokyo Ramen",
          wentAt: "2026-12-05",
          votesJson: JSON.stringify(visit2Votes),
          seq: 2n,
        },
        actorDid: ALICE_DID,
        nowMs: this.#nowMs,
      },
    );
    this.#historySeq = 3;

    this.#runtime.seedTuples(seedEntries);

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
  }

  //
  // Static members
  //

  /**
   * Compiles `patterns/lunch-poll.tsx` and instantiates a `.wasm`-verified
   * `CompiledLunchPollWorkspace` backed by `PlanBundleRuntime`.
   */
  static async create(options?: {
    readonly profiles?: CompiledProfileWorkspace;
    readonly spaceDid?: string;
    readonly dbPath?: string;
    readonly nowMs?: number;
  }): Promise<CompiledLunchPollWorkspace> {
    const defaultNowMs = Date.UTC(2026, 11, 8, 19, 30, 0);
    const nowMs = options?.nowMs ?? defaultNowMs;
    const bundle = compilePatternSource({
      file: "patterns/lunch-poll.tsx",
      sourceText: LUNCH_POLL_PATTERN_SOURCE,
      patternName: "LunchPoll",
    });
    const runtime = await PlanBundleRuntime.create({
      bundle,
      spaceDid: options?.spaceDid ?? "did:key:space:lunch-poll",
      dbPath: options?.dbPath ?? ":memory:",
      strictWasmIsolation: true,
      nowMs,
      ...(options?.profiles !== undefined
        ? { companionSpaces: { "#profile": options.profiles.runtime } }
        : {}),
    });
    return new CompiledLunchPollWorkspace(runtime, options?.profiles, nowMs);
  }
}
