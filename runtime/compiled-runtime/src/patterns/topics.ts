/**
 * Typed client workspace for the pure untrusted `Topics` (`patterns/topics.tsx`)
 * and `Topic` (`patterns/topic-detail.tsx`) pattern modules, compiling both
 * `.tsx` sources via `compilePatternSource()` and executing all mutations and
 * views exclusively through `PlanBundleRuntime`.
 */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { blake3 } from "@noble/hashes/blake3.js";

import type { SplitCfcEngine } from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import type { SkipAuditRecord } from "../ivm/mod.ts";
import { PlanBundleRuntime, type SeedTupleEntry } from "../runtime/mod.ts";
import type { SqliteTupleStore } from "../store/mod.ts";
import type {
  CapabilityRef,
  ConfClassId,
  PlanBundle,
  RowMode,
  ScalarValue,
  TupleStore,
  WorkCounters,
} from "../types.ts";
import { createWorkCounters } from "../types.ts";
import {
  encodeBase64UrlNoPad,
  isOpaqueEntityId,
  makeEntityCapRef,
  normalizeEntityId,
} from "./entity-id.ts";
import {
  ALICE_DID,
  BOB_DID,
  CHARLIE_DID,
  type CompiledProfileWorkspace,
} from "./profile-home.ts";

/** Editorial light theme matching `patterns/apps/topics/topic.tsx`. */
export const TOPICS_THEME = {
  fontFamily: "'Iowan Old Style', 'Palatino', 'Georgia', serif",
  borderRadius: "0.5rem",
  density: "comfortable" as const,
  colorScheme: "light" as const,
  colors: {
    primary: "#31572c",
    primaryForeground: "#fdfcf8",
    background: "#fdfcf8",
    surface: "#f6f3ea",
    text: "#26241f",
    textMuted: "#7d7767",
    border: "#e4dfd1",
    accent: "#a4531f",
    accentForeground: "#fdfcf8",
  },
} as const;

/** Screen styling matching `TOPICS_SCREEN_STYLE` in `topic.tsx`. */
export const TOPICS_SCREEN_STYLE = {
  background: "var(--cf-theme-color-background)",
  color: "var(--cf-theme-color-text)",
} as const;

/** Current topic state schema version. */
export const TOPIC_STATE_VERSION = 1;

/** Relation ID for userland `NamesMap` (`shortName` `"42"` -> `CapabilityRef`). */
export const TOPIC_NAMES_REL_ID = 14;

/** Relation ID for the transactional userland naming counter (`names_counter`). */
export const TOPIC_COUNTER_REL_ID = 15;

/** Pure untrusted `.tsx` pattern source for the `Topics` board. */
export const TOPICS_PATTERN_SOURCE: string = Deno.readTextFileSync(
  new URL("../../patterns/topics.tsx", import.meta.url),
);

/** Pure untrusted `.tsx` pattern source for a `Topic` detail document. */
export const TOPIC_DETAIL_PATTERN_SOURCE: string = Deno.readTextFileSync(
  new URL("../../patterns/topic-detail.tsx", import.meta.url),
);

const PUBLIC_CONF: ConfClassId = 0;
const TEAM_ENG_CONF: ConfClassId = 1;
const PRIVATE_NOTE_CONF: ConfClassId = 2;
const TEAM_ENG_ATOM = "team-eng";
const OWNER_PRIVATE_ATOM = "owner-private";

const NAMES_COUNTER_KEY = "names_counter";
const CROSSREF_FIELD_SEP = "||CF||";
const UTF8_ENCODER = new TextEncoder();

/** Author snapshot attached atomically to topic content. */
export interface TopicAuthor {
  /** Author category (`"person"`, `"agent"`, or `"legacy"`). */
  readonly kind: "person" | "agent" | "legacy";

  /** Display name at the time of authoring (refreshed live for `"person"`). */
  readonly name: string;

  /** Signing principal DID. */
  readonly principalDid: string;

  /** Optional profile avatar glyph or URL. */
  readonly avatar?: string;
}

/** Open rendering-hint kind for links attached to a topic. */
export type TopicLinkKind = "web" | "pr" | "topic" | "session" | string;

/** Hyperlink attached to a topic (`removedAt` marks retracted links). */
export interface TopicLink {
  /** Link record primary key. */
  readonly id: string;

  /** Link rendering category (`"web"`, `"pr"`, etc.). */
  readonly kind: TopicLinkKind;

  /** Validated `http(s)://` or snapshot URL. */
  readonly url: string;

  /** Human-readable link label. */
  readonly label: string;

  /** Author attribution snapshot. */
  readonly addedBy: TopicAuthor;

  /** ISO-8601 attachment timestamp. */
  readonly addedAt: string;

  /** Optional ISO-8601 soft-retraction timestamp. */
  readonly removedAt?: string;
}

/** Comment entry on a topic (`removedAt` marks retracted comments). */
export interface TopicComment {
  /** Comment record primary key. */
  readonly id: string;

  /** Trimmed Markdown comment body. */
  readonly body: string;

  /** Comment author attribution snapshot. */
  readonly author: TopicAuthor;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;

  /** Optional ISO-8601 edit timestamp. */
  readonly editedAt?: string;

  /** Optional ISO-8601 soft-retraction timestamp. */
  readonly removedAt?: string;
}

/** Backlink row displayed in a topic's `"Referenced by"` panel. */
export interface TopicCrossrefRecord {
  /** Stand-off statement identifier. */
  readonly statementId: string;

  /** Source display topic ID (`"top/N"` or `of:fid1:...`). */
  readonly sourceTopicId: string;

  /** Canonical source `of:fid1:...` entity ID. */
  readonly sourceEntityId: string;

  /** Title of the referencing topic or private note. */
  readonly sourceTitle: string;

  /** Target display topic ID (`"top/N"` or `of:fid1:...`). */
  readonly targetTopicId: string;

  /** Canonical target `of:fid1:...` entity ID. */
  readonly targetEntityId: string;

  /** Statement issuer principal DID. */
  readonly issuerDid: string;

  /** Crossref origin (`"prose-mention"`, `"explicit-mention"`, `"private-note"`). */
  readonly kind: "prose-mention" | "explicit-mention" | "private-note";

  /** Statement confidentiality tier. */
  readonly confidentiality: "public" | "team-eng" | "private";

  /** Preview excerpt from the referencing body, comment, or note. */
  readonly excerpt: string;
}

/** Compact summary returned by `surveyIndex()`. */
export interface TopicSummary {
  /** Display identifier (`"top/N"` when numbered, or `entityId` when unnumbered). */
  readonly id: string;

  /** Canonical opaque `of:fid1:...` piece entity ID. */
  readonly entityId: string;

  /** Optional userland `NamesMap` decimal short name (`"42"`). */
  readonly shortName?: string;

  /** Unforgeable `CapabilityRef` targeting `entityId` on the Topics space. */
  readonly cellCap: CapabilityRef;

  /** Trimmed single-line topic title. */
  readonly title: string;

  /** ISO-8601 latest activity timestamp. */
  readonly lastActivityAt: string;

  /** Active non-retracted comment count. */
  readonly commentCount: number;

  /** Active non-retracted link count. */
  readonly linkCount: number;

  /** Confidentiality tier (`"public"` or `"team-eng"`). */
  readonly confidentiality: "public" | "team-eng";
}

/** Full materialized topic document. */
export interface TopicRecord {
  /** Display identifier (`"top/N"` when numbered, or `entityId` when unnumbered). */
  readonly id: string;

  /** Canonical opaque `of:fid1:...` piece entity ID (`topics` primaryKey). */
  readonly entityId: string;

  /** Optional userland `NamesMap` decimal short name (`"42"`). */
  readonly shortName?: string;

  /** Numeric short name (`42` when numbered, `0` when unnumbered). */
  readonly numericId: number;

  /** Unforgeable `CapabilityRef` targeting `entityId` on the Topics space. */
  readonly cellCap: CapabilityRef;

  /** Trimmed single-line topic title. */
  readonly title: string;

  /** Verbatim Markdown body. */
  readonly body: string;

  /** Topic creator attribution. */
  readonly author: TopicAuthor;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;

  /** ISO-8601 latest activity timestamp. */
  readonly lastActivityAt: string;

  /** Optional latest `setTitle` attribution. */
  readonly titleUpdatedBy?: TopicAuthor;

  /** Optional latest `setTitle` ISO-8601 timestamp. */
  readonly titleUpdatedAt?: string;

  /** Optional latest `setBody` attribution. */
  readonly bodyUpdatedBy?: TopicAuthor;

  /** Optional latest `setBody` ISO-8601 timestamp. */
  readonly bodyUpdatedAt?: string;

  /** Attached links (active + soft-retracted). */
  readonly links: readonly TopicLink[];

  /** Thread comments (active + edited + soft-retracted). */
  readonly comments: readonly TopicComment[];

  /** Active outbound mention identifiers (`"top/N"` or `of:fid1:...`). */
  readonly activeMentions: readonly string[];

  /** Confidentiality tier (`"public"` or `"team-eng"`). */
  readonly confidentiality: "public" | "team-eng";
}

/** Outcome of querying `"Referenced by"` backlinks under CFC §8.17. */
export type TopicReferencedByResult =
  | {
    readonly status: "ok";
    readonly items: readonly TopicCrossrefRecord[];
    readonly skipAuditRecord?: SkipAuditRecord;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
    readonly items: readonly [];
  };

/** Single topic entry inside a {@link TopicsBoardSnapshot}. */
export interface TopicsSnapshotItem {
  /** Board-scoped identifier (`"top/N"` or fallback ID). */
  readonly id: string;

  /** Numeric sequence value (`N` in `"top/N"`, or `0` when unnumbered). */
  readonly numericId: number;

  /** Optional piece address on the origin space (`"/of:fid1:..."`). */
  readonly address?: string;

  /** Trimmed single-line topic title. */
  readonly title: string;

  /** Verbatim living Markdown body. */
  readonly body: string;

  /** Attribution snapshot for topic creation. */
  readonly author: TopicAuthor;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;

  /** ISO-8601 latest activity timestamp across edits, comments, and links. */
  readonly lastActivityAt: string;

  /** Optional attribution for the latest `setTitle` mutation. */
  readonly titleUpdatedBy?: TopicAuthor;

  /** Optional ISO-8601 timestamp for the latest `setTitle` mutation. */
  readonly titleUpdatedAt?: string;

  /** Optional attribution for the latest `setBody` mutation. */
  readonly bodyUpdatedBy?: TopicAuthor;

  /** Optional ISO-8601 timestamp for the latest `setBody` mutation. */
  readonly bodyUpdatedAt?: string;

  /** Attached hyperlinks (including soft-retracted entries with `.removedAt`). */
  readonly links: readonly TopicLink[];

  /** Thread comments (including edited and soft-retracted entries). */
  readonly comments: readonly TopicComment[];

  /** Explicit `mention` target topic IDs (`"top/N"` or `"of:fid1:..."`). */
  readonly mentions: readonly string[];

  /** Topic confidentiality tier (`"public"` default). */
  readonly confidentiality?: "public" | "team-eng";
}

/** Point-in-time snapshot of a `Topics` board and its `Topic` documents. */
export interface TopicsBoardSnapshot {
  /** Space DID of the captured board. */
  readonly spaceDid: string;

  /** Root board piece address. */
  readonly boardPieceId: string;

  /** ISO-8601 capture timestamp. */
  readonly capturedAt: string;

  /** Number of topics stored in `.topics`. */
  readonly topicCount: number;

  /** Maximum allocated numeric `top/N` identifier on the board (`0` if empty). */
  readonly maxNumericId: number;

  /** Materialized topic items sorted in deterministic order. */
  readonly topics: readonly TopicsSnapshotItem[];
}

/** Empirical counts and wall-clock timings returned by `importSnapshot()`. */
export interface TopicsSnapshotImportStats {
  /** Number of topics imported. */
  readonly importedTopics: number;

  /** Highest numeric `top/N` counter after import. */
  readonly maxNumericId: number;

  /** Next `top/N` sequence number that `submitTopic` or `addTopic` allocates. */
  readonly nextSeqNumber: number;

  /** Total comments imported (active + retracted). */
  readonly importedComments: number;

  /** Active non-retracted comments imported. */
  readonly activeComments: number;

  /** Soft-retracted comments preserved with `.removedAt`. */
  readonly retractedComments: number;

  /** Total hyperlinks imported (active + retracted). */
  readonly importedLinks: number;

  /** Active non-retracted hyperlinks imported. */
  readonly activeLinks: number;

  /** Soft-retracted hyperlinks preserved with `.removedAt`. */
  readonly retractedLinks: number;

  /** Explicit `mention` crossref statements indexed. */
  readonly explicitCrossrefs: number;

  /** Distinct prose `top/N` crossref statements indexed. */
  readonly proseCrossrefs: number;

  /** Total stand-off crossref statements committed. */
  readonly totalCrossrefs: number;

  /** Total UTF-8 Markdown bytes across imported topic bodies and comments. */
  readonly totalMarkdownBytes: number;

  /** End-to-end wall-clock import duration in milliseconds. */
  readonly elapsedMs: number;

  /** Amortized import time per topic in microseconds. */
  readonly perTopicUs: number;

  /** Deterministic work counters recorded during import. */
  readonly counters: WorkCounters;
}

interface IndexedTopicSummary {
  readonly entityId: string;
  readonly shortName?: string;
  readonly numericId: number;
  readonly title: string;
  readonly body: string;
  readonly authorKind: TopicAuthor["kind"];
  readonly authorName: string;
  readonly authorDid: string;
  readonly createdAt: string;
  readonly lastActivityAt: string;
  readonly lastActivitySeq: bigint;
  readonly commentCount: number;
  readonly linkCount: number;
  readonly confidentiality: "public" | "team-eng";
  readonly archived: boolean;
  readonly titleUpdatedBy?: TopicAuthor;
  readonly titleUpdatedAt?: string;
  readonly bodyUpdatedBy?: TopicAuthor;
  readonly bodyUpdatedAt?: string;
}

interface TopicsWorkspaceInit {
  readonly runtime: PlanBundleRuntime;
  readonly detailBundle: PlanBundle;
  readonly profiles: CompiledProfileWorkspace | undefined;
  readonly seedDefault: boolean;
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

function computeActivitySeq(isoTimestamp: string, numericId: number): bigint {
  const parsed = Date.parse(isoTimestamp);
  const ms = Number.isFinite(parsed) && parsed > 0 ? Math.trunc(parsed) : 0;
  const safeNum = Number.isFinite(numericId) && numericId > 0
    ? Math.trunc(numericId) % 1_000_000
    : 0;
  return BigInt(ms) * 1_000_000n + BigInt(safeNum);
}

function toAuthorKind(val: string): TopicAuthor["kind"] {
  if (val === "person" || val === "agent" || val === "legacy") return val;
  return "legacy";
}

function toConfidentiality(val: string): "public" | "team-eng" {
  return val === "team-eng" ? "team-eng" : "public";
}

function parseTopicAuthor(raw: string): TopicAuthor | undefined {
  if (raw.length === 0) return undefined;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!isObjectNotArray(parsed)) {
      return undefined;
    }
    const kind = typeof parsed.kind === "string"
      ? toAuthorKind(parsed.kind)
      : "legacy";
    const name = typeof parsed.name === "string" ? parsed.name : "Unknown";
    const principalDid = typeof parsed.principalDid === "string"
      ? parsed.principalDid
      : "";
    const avatar = typeof parsed.avatar === "string"
      ? parsed.avatar
      : undefined;
    return {
      kind,
      name,
      principalDid,
      ...(avatar !== undefined ? { avatar } : {}),
    };
  } catch {
    return undefined;
  }
}

function encodeCrossrefPayload(rec: TopicCrossrefRecord): string {
  return [
    rec.statementId,
    rec.sourceTopicId,
    rec.sourceEntityId,
    rec.sourceTitle,
    rec.targetTopicId,
    rec.targetEntityId,
    rec.issuerDid,
    rec.kind,
    rec.confidentiality,
    rec.excerpt,
  ].join(CROSSREF_FIELD_SEP);
}

function parseCrossrefPayload(raw: string): TopicCrossrefRecord | undefined {
  if (raw.includes(CROSSREF_FIELD_SEP)) {
    const parts = raw.split(CROSSREF_FIELD_SEP);
    if (parts.length < 10) return undefined;
    const kindRaw = parts[7];
    const confRaw = parts[8];
    const kind: TopicCrossrefRecord["kind"] =
      kindRaw === "explicit-mention" || kindRaw === "private-note"
        ? kindRaw
        : "prose-mention";
    const confidentiality: TopicCrossrefRecord["confidentiality"] =
      confRaw === "private" || confRaw === "team-eng" ? confRaw : "public";
    return {
      statementId: parts[0],
      sourceTopicId: parts[1],
      sourceEntityId: parts[2],
      sourceTitle: parts[3],
      targetTopicId: parts[4],
      targetEntityId: parts[5],
      issuerDid: parts[6],
      kind,
      confidentiality,
      excerpt: parts.slice(9).join(CROSSREF_FIELD_SEP),
    };
  }
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!isObjectNotArray(parsed)) return undefined;
    if (
      typeof parsed.statementId !== "string" ||
      typeof parsed.sourceTopicId !== "string" ||
      typeof parsed.sourceTitle !== "string" ||
      typeof parsed.targetTopicId !== "string" ||
      typeof parsed.issuerDid !== "string" ||
      typeof parsed.excerpt !== "string"
    ) {
      return undefined;
    }
    const kind: TopicCrossrefRecord["kind"] =
      parsed.kind === "explicit-mention" || parsed.kind === "private-note"
        ? parsed.kind
        : "prose-mention";
    const confidentiality: TopicCrossrefRecord["confidentiality"] =
      parsed.confidentiality === "private" ||
        parsed.confidentiality === "team-eng"
        ? parsed.confidentiality
        : "public";
    return {
      statementId: parsed.statementId,
      sourceTopicId: parsed.sourceTopicId,
      sourceEntityId: typeof parsed.sourceEntityId === "string"
        ? parsed.sourceEntityId
        : parsed.sourceTopicId,
      sourceTitle: parsed.sourceTitle,
      targetTopicId: parsed.targetTopicId,
      targetEntityId: typeof parsed.targetEntityId === "string"
        ? parsed.targetEntityId
        : parsed.targetTopicId,
      issuerDid: parsed.issuerDid,
      kind,
      confidentiality,
      excerpt: parsed.excerpt,
    };
  } catch {
    return undefined;
  }
}

function extractTopMentions(text: string): readonly string[] {
  if (!text.includes("top/")) return [];
  const found = new Set<string>();
  const re = /(?:^|[^A-Za-z0-9_/])@?(top\/[0-9]+)/g;
  for (const match of text.matchAll(re)) {
    if (match[1] !== undefined) {
      found.add(match[1]);
    }
  }
  return [...found];
}

function normalizeSnapshotUrl(rawUrl: string): string {
  const clean = rawUrl.trim();
  if (clean.length === 0) {
    return "https://invalid.commonfabric.local/";
  }
  return clean;
}

function isoFromUnknown(raw: unknown, fallbackIso: string): string {
  if (typeof raw === "string" && raw.trim().length > 0) {
    return raw.trim();
  }
  if (typeof raw === "number" && Number.isFinite(raw) && raw > 0) {
    return new Date(raw).toISOString();
  }
  return fallbackIso;
}

function parseSnapshotAuthor(
  raw: unknown,
  fallbackDid = "did:key:z6MkTopicsLegacyAuthor",
): TopicAuthor {
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    const agentSuffix = " (agent)";
    const personSuffix = " (person)";
    if (trimmed.endsWith(agentSuffix)) {
      const name = trimmed.slice(0, -agentSuffix.length).trim() || "Agent";
      return {
        kind: "agent",
        name,
        principalDid: `${fallbackDid}:${encodeURIComponent(name)}`,
      };
    }
    if (trimmed.endsWith(personSuffix)) {
      const name = trimmed.slice(0, -personSuffix.length).trim() || "Person";
      return {
        kind: "person",
        name,
        principalDid: `${fallbackDid}:${encodeURIComponent(name)}`,
      };
    }
    const name = trimmed || "Unknown";
    return {
      kind: "legacy",
      name,
      principalDid: `${fallbackDid}:${encodeURIComponent(name)}`,
    };
  }
  if (!isObjectNotArray(raw)) {
    return { kind: "legacy", name: "Unknown", principalDid: fallbackDid };
  }
  const kind = typeof raw.kind === "string" ? toAuthorKind(raw.kind) : "legacy";
  const name = typeof raw.name === "string" && raw.name.trim().length > 0
    ? raw.name.trim()
    : "Unknown";
  const principalDid =
    typeof raw.principalDid === "string" && raw.principalDid.trim().length > 0
      ? raw.principalDid.trim()
      : `${fallbackDid}:${encodeURIComponent(name)}`;
  const avatar = typeof raw.avatar === "string" && raw.avatar.trim().length > 0
    ? raw.avatar.trim()
    : undefined;
  return {
    kind,
    name,
    principalDid,
    ...(avatar !== undefined ? { avatar } : {}),
  };
}

/**
 * Validates and normalizes an untyped JSON payload into a
 * {@link TopicsBoardSnapshot}. Accepts either a normalized snapshot object or
 * a raw `topics show --offline --json` array produced by `dump-topics.sh`.
 *
 * @throws Error when `raw` is neither a snapshot object nor a topic array.
 */
export function parseTopicsBoardSnapshot(raw: unknown): TopicsBoardSnapshot {
  let spaceDid = "did:key:space:topics";
  let boardPieceId = "of:fid1:topics-board";
  let capturedAt = "1970-01-01T00:00:00.000Z";
  let rawItems: readonly unknown[];

  if (Array.isArray(raw)) {
    rawItems = raw;
  } else if (isObjectNotArray(raw) && Array.isArray(raw.topics)) {
    rawItems = raw.topics;
    if (typeof raw.spaceDid === "string" && raw.spaceDid.trim().length > 0) {
      spaceDid = raw.spaceDid.trim();
    }
    if (
      typeof raw.boardPieceId === "string" &&
      raw.boardPieceId.trim().length > 0
    ) {
      boardPieceId = raw.boardPieceId.trim();
    }
    if (
      typeof raw.capturedAt === "string" &&
      raw.capturedAt.trim().length > 0
    ) {
      capturedAt = raw.capturedAt.trim();
    }
  } else {
    throw new Error(
      "Invalid TopicsBoardSnapshot: expected an object with a topics array or a raw topic array",
    );
  }

  const addrToTopicId = new Map<string, string>();
  for (let i = 0; i < rawItems.length; i++) {
    const item = rawItems[i];
    if (!isObjectNotArray(item)) continue;
    const numCandidate = typeof item.numericId === "number"
      ? item.numericId
      : typeof item.number === "string" && /^[0-9]+$/.test(item.number)
      ? Number(item.number)
      : typeof item.number === "number"
      ? item.number
      : 0;
    const rawAddr =
      typeof item.address === "string" && item.address.trim().length > 0
        ? normalizeEntityId(item.address)
        : undefined;
    const id = typeof item.id === "string" && item.id.trim().length > 0
      ? item.id.trim()
      : numCandidate > 0
      ? `top/${Math.floor(numCandidate)}`
      : (rawAddr ?? `of:fid1:unnumbered-${i + 1}`);
    if (rawAddr !== undefined) {
      addrToTopicId.set(rawAddr, id);
      addrToTopicId.set(`/${rawAddr}`, id);
    }
  }

  let maxNumericId = 0;
  const topics: TopicsSnapshotItem[] = [];

  for (let i = 0; i < rawItems.length; i++) {
    const item = rawItems[i];
    if (!isObjectNotArray(item)) {
      throw new Error(`Invalid topic entry at index ${i}: expected an object`);
    }
    let numericId = 0;
    if (
      typeof item.numericId === "number" &&
      Number.isFinite(item.numericId) &&
      item.numericId > 0
    ) {
      numericId = Math.floor(item.numericId);
    } else if (
      typeof item.number === "string" && /^[0-9]+$/.test(item.number)
    ) {
      numericId = Number(item.number);
    } else if (
      typeof item.number === "number" &&
      Number.isFinite(item.number) &&
      item.number > 0
    ) {
      numericId = Math.floor(item.number);
    } else if (typeof item.id === "string" && /^top\/[0-9]+$/.test(item.id)) {
      numericId = Number(item.id.slice(4));
    }
    if (numericId > maxNumericId) {
      maxNumericId = numericId;
    }

    const address =
      typeof item.address === "string" && item.address.trim().length > 0
        ? item.address.trim()
        : undefined;
    const id = typeof item.id === "string" && item.id.trim().length > 0
      ? item.id.trim()
      : numericId > 0
      ? `top/${numericId}`
      : (address !== undefined
        ? normalizeEntityId(address)
        : `of:fid1:unnumbered-${i + 1}`);
    const title = typeof item.title === "string" ? item.title : "";
    const body = typeof item.body === "string" ? item.body : "";
    const createdAt = isoFromUnknown(
      item.createdAt,
      "1970-01-01T00:00:00.000Z",
    );
    const lastActivityAt = isoFromUnknown(item.lastActivityAt, createdAt);
    const author = parseSnapshotAuthor(item.author ?? item.createdBy);
    const confidentiality = item.confidentiality === "team-eng"
      ? "team-eng"
      : "public";

    const titleUpdatedBy = item.titleUpdatedBy !== undefined
      ? parseSnapshotAuthor(item.titleUpdatedBy)
      : undefined;
    const titleUpdatedAt = item.titleUpdatedAt !== undefined
      ? isoFromUnknown(item.titleUpdatedAt, lastActivityAt)
      : undefined;
    const bodyUpdatedBy = item.bodyUpdatedBy !== undefined
      ? parseSnapshotAuthor(item.bodyUpdatedBy)
      : undefined;
    const bodyUpdatedAt = item.bodyUpdatedAt !== undefined
      ? isoFromUnknown(item.bodyUpdatedAt, lastActivityAt)
      : undefined;

    const rawLinks = Array.isArray(item.links) ? item.links : [];
    const links: TopicLink[] = [];
    for (let lIdx = 0; lIdx < rawLinks.length; lIdx++) {
      const l = rawLinks[lIdx];
      if (!isObjectNotArray(l)) continue;
      const url = normalizeSnapshotUrl(typeof l.url === "string" ? l.url : "");
      const label = typeof l.label === "string" && l.label.trim().length > 0
        ? l.label.trim()
        : url;
      const kind = typeof l.kind === "string" && l.kind.trim().length > 0
        ? l.kind.trim()
        : "web";
      const linkId = typeof l.id === "string" && l.id.trim().length > 0
        ? l.id.trim()
        : `link-${numericId || i + 1}-${lIdx + 1}`;
      const addedBy = l.addedBy !== undefined
        ? parseSnapshotAuthor(l.addedBy)
        : author;
      const addedAt = isoFromUnknown(l.addedAt, createdAt);
      const removedAt = l.removedAt !== undefined && l.removedAt !== ""
        ? isoFromUnknown(l.removedAt, lastActivityAt)
        : undefined;
      links.push({
        id: linkId,
        kind,
        url,
        label,
        addedBy,
        addedAt,
        ...(removedAt !== undefined ? { removedAt } : {}),
      });
    }

    const rawComments = Array.isArray(item.comments) ? item.comments : [];
    const comments: TopicComment[] = [];
    for (let cIdx = 0; cIdx < rawComments.length; cIdx++) {
      const c = rawComments[cIdx];
      if (!isObjectNotArray(c)) continue;
      const cId = typeof c.id === "string" && c.id.trim().length > 0
        ? c.id.trim()
        : `comment-${numericId || i + 1}-${cIdx + 1}`;
      const cBody = typeof c.body === "string" ? c.body : "";
      const cAuthor = c.author !== undefined
        ? parseSnapshotAuthor(c.author)
        : author;
      const cCreatedAt = isoFromUnknown(c.createdAt ?? c.sentAt, createdAt);
      const cEditedAt = c.editedAt !== undefined && c.editedAt !== ""
        ? isoFromUnknown(c.editedAt, cCreatedAt)
        : undefined;
      const cRemovedAt = c.removedAt !== undefined && c.removedAt !== ""
        ? isoFromUnknown(c.removedAt, cCreatedAt)
        : undefined;
      comments.push({
        id: cId,
        body: cBody,
        author: cAuthor,
        createdAt: cCreatedAt,
        ...(cEditedAt !== undefined ? { editedAt: cEditedAt } : {}),
        ...(cRemovedAt !== undefined ? { removedAt: cRemovedAt } : {}),
      });
    }

    const rawMentions = Array.isArray(item.mentions) ? item.mentions : [];
    const mentionsSet = new Set<string>();
    for (const m of rawMentions) {
      if (typeof m !== "string" || m.trim().length === 0) continue;
      const cleanM = m.trim();
      const mapped = addrToTopicId.get(cleanM) ??
        (cleanM.startsWith("top/") || isOpaqueEntityId(cleanM)
          ? normalizeEntityId(cleanM)
          : /^[0-9]+$/.test(cleanM)
          ? `top/${cleanM}`
          : undefined);
      if (mapped !== undefined && mapped !== id) {
        mentionsSet.add(mapped);
      }
    }

    topics.push({
      id,
      numericId,
      ...(address !== undefined ? { address } : {}),
      title,
      body,
      author,
      createdAt,
      lastActivityAt,
      ...(titleUpdatedBy !== undefined && titleUpdatedAt !== undefined
        ? { titleUpdatedBy, titleUpdatedAt }
        : {}),
      ...(bodyUpdatedBy !== undefined && bodyUpdatedAt !== undefined
        ? { bodyUpdatedBy, bodyUpdatedAt }
        : {}),
      links,
      comments,
      mentions: [...mentionsSet],
      confidentiality,
    });
  }

  return {
    spaceDid,
    boardPieceId,
    capturedAt,
    topicCount: topics.length,
    maxNumericId,
    topics,
  };
}

/**
 * Typed client workspace wrapping `PlanBundleRuntime` over compiled
 * `patterns/topics.tsx` and `patterns/topic-detail.tsx` `PlanBundle`s.
 */
export class CompiledTopicsWorkspace {
  readonly #runtime: PlanBundleRuntime;
  readonly #detailBundle: PlanBundle;
  readonly #profiles: CompiledProfileWorkspace | undefined;
  readonly #entityIdByShortName = new Map<string, string>();
  readonly #shortNameByEntityId = new Map<string, string>();
  readonly #summariesByEntityId = new Map<string, IndexedTopicSummary>();
  readonly #linksByEntityId = new Map<string, Map<string, TopicLink>>();
  readonly #linksArrayCache = new Map<string, readonly TopicLink[]>();
  readonly #commentsByEntityId = new Map<string, Map<string, TopicComment>>();
  readonly #commentsArrayCache = new Map<string, readonly TopicComment[]>();
  readonly #explicitMentions = new Map<string, Set<string>>();
  readonly #bodyMentionsByEntityId = new Map<string, readonly string[]>();
  readonly #commentMentionsById = new Map<string, readonly string[]>();
  readonly #activeMentionsCache = new Map<string, readonly string[]>();
  #sortedSummariesCache: readonly IndexedTopicSummary[] | undefined;
  #boardLeasesAcquired = false;
  #counterValue = 0;
  #topicMintSeq = 1;
  #linkSeq = 1;
  #commentSeq = 1;
  #clockMs = 1_765_100_000_000;

  /** Constructs a workspace around a pre-verified `PlanBundleRuntime`. */
  constructor(init: TopicsWorkspaceInit) {
    this.#runtime = init.runtime;
    this.#detailBundle = init.detailBundle;
    this.#profiles = init.profiles;

    if (this.#runtime.tupleStore.headSeq() > 0) {
      this.#hydrateFromRuntime();
    } else {
      this.#runtime.seedTuples([
        {
          relation: "counters",
          primaryKey: NAMES_COUNTER_KEY,
          values: {
            counterKey: NAMES_COUNTER_KEY,
            seqValue: 0n,
          },
          actorDid: ALICE_DID,
          nowMs: this.#clockMs,
        },
      ]);
      if (init.seedDefault) {
        this.#seedInitialTopics();
      }
    }
    this.#ensureBoardLeases();
  }

  //
  // Instance members
  //

  /** Underlying `PlanBundleRuntime` executing compiled `.wasm` handlers/views. */
  get runtime(): PlanBundleRuntime {
    return this.#runtime;
  }

  /** Compiled `PlanBundle` for `patterns/topics.tsx`. */
  get planBundle(): PlanBundle {
    return this.#runtime.bundle;
  }

  /** Compiled `PlanBundle` for `patterns/topics.tsx`. */
  get boardPlanBundle(): PlanBundle {
    return this.#runtime.bundle;
  }

  /** Compiled `PlanBundle` for `patterns/topic-detail.tsx`. */
  get detailPlanBundle(): PlanBundle {
    return this.#detailBundle;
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

  /** Total number of topics stored in the workspace. */
  get totalTopicCount(): number {
    return this.#summariesByEntityId.size;
  }

  /** Next decimal `shortName` allocated by the transactional `Counters` row. */
  get nextSeqNumber(): number {
    return this.#counterValue + 1;
  }

  /** Releases active view leases and closes the underlying SQLite store. */
  close(): void {
    this.#releaseBoardLeases();
    this.#runtime.close();
  }

  /** Verifies all compiled SSA functions in both `PlanBundle`s. */
  verifyCompiledFunctions(): boolean {
    return this.#runtime.verifyBundleFunctions() &&
      this.#runtime.verifyBundleFunctions(this.#detailBundle);
  }

  /**
   * Resolves `"of:fid1:..."`, `"/of:fid1:..."`, `"top/42"`, `"@top/42"`,
   * `"42"`, or `"#42"` to the canonical `of:fid1:...` piece `entityId`.
   */
  resolveTopicEntityId(ref: string): string | undefined {
    let clean = ref.trim();
    if (clean.length === 0) return undefined;
    if (clean.startsWith("@")) {
      clean = clean.slice(1).trim();
    }
    clean = normalizeEntityId(clean);
    if (this.#summariesByEntityId.has(clean)) {
      return clean;
    }
    if (clean.startsWith("top/")) {
      return this.#entityIdByShortName.get(clean.slice(4));
    }
    if (clean.startsWith("#")) {
      return this.#entityIdByShortName.get(clean.slice(1));
    }
    if (/^[0-9]+$/.test(clean)) {
      return this.#entityIdByShortName.get(clean);
    }
    const projected = this.#runtime.getProjectedTuple("topics", clean, {
      viewerDid: ALICE_DID,
      viewerClearanceAtoms: [TEAM_ENG_ATOM],
    });
    return projected !== undefined ? clean : undefined;
  }

  /** Resolves any topic reference to its unforgeable `CapabilityRef`. */
  resolveTopicCap(ref: string): CapabilityRef | undefined {
    const entityId = this.resolveTopicEntityId(ref);
    if (entityId === undefined) return undefined;
    const summary = this.#summariesByEntityId.get(entityId);
    const confId = summary?.confidentiality === "team-eng"
      ? TEAM_ENG_CONF
      : PUBLIC_CONF;
    return makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId,
      right: "read",
      linkConfId: confId,
    });
  }

  /** Reads the kernel-attested `authored-by` principal DID of `topicRef`. */
  authoredPrincipalOfTopic(topicRef: string): string | undefined {
    const entityId = this.resolveTopicEntityId(topicRef);
    if (entityId === undefined) return undefined;
    return this.#runtime.authoredPrincipalOf("topics", entityId, 0);
  }

  /** Reads the userland `NamesMap` `CapabilityRef` bound to `shortName`. */
  getNamedTopicCapability(shortName: string): CapabilityRef | undefined {
    const clean = shortName.startsWith("top/")
      ? shortName.slice(4)
      : shortName.startsWith("#")
      ? shortName.slice(1)
      : shortName.trim();
    const projected = this.#runtime.getProjectedTuple("names", clean, {
      viewerDid: ALICE_DID,
    });
    const cap = projected?.record.memberCap;
    return isCapValue(cap) ? cap : undefined;
  }

  /** Dispatches the compiled `.wasm` `cliAddTopic` handler. */
  addTopic(
    input: {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly agentName: string;
      readonly confidentiality?: "public" | "team-eng";
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const cleanAgent = input.agentName.trim();
    const face = this.#profiles?.profileFace(input.actorDid);
    const authorName = `${cleanAgent} (${face?.name ?? input.actorDid})`;
    const confidentiality = input.confidentiality ?? "public";
    const entityId = deriveDeterministicEntityId(
      this.#runtime.spaceDid,
      "topic",
      this.#topicMintSeq++,
    );
    const confId = confidentiality === "team-eng" ? TEAM_ENG_CONF : PUBLIC_CONF;
    const seedCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId,
      right: "read",
      linkConfId: confId,
    });
    const publicSeedCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });
    const nowIso = this.#tickIso();
    const expectedNum = this.#counterValue + 1;
    const lastActivitySeq = computeActivitySeq(nowIso, expectedNum);

    const out = this.#runtime.dispatchHandler("cliAddTopic", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        confidentiality === "team-eng",
      ),
      args: {
        title: input.title,
        body: input.body,
        agentName: input.agentName,
        authorName,
        confidentiality,
        nowIso,
        lastActivitySeq,
        seedCap,
        publicSeedCap,
      },
      nowMs: this.#clockMs,
      counters,
    });

    const shortName = typeof out.returnValue === "string"
      ? out.returnValue
      : String(expectedNum);
    const numericId = Number(shortName);
    this.#counterValue = numericId;
    this.#indexCreatedTopic({
      entityId,
      shortName,
      numericId,
      title: input.title.trim(),
      body: input.body,
      authorKind: "agent",
      authorName,
      authorDid: input.actorDid,
      nowIso,
      lastActivitySeq,
      confidentiality,
    });
    return this.getTopic(entityId, input.actorDid)!;
  }

  /** Dispatches the compiled `.wasm` `submitTopic` handler (`TopicsBoard`). */
  submitTopic(
    input: {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly confidentiality?: "public" | "team-eng";
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const face = this.#profiles?.profileFace(input.actorDid);
    if (this.#profiles !== undefined && face === undefined) {
      throw new Error(
        `submitTopic requires a resolved ProfileHome for ${input.actorDid}`,
      );
    }
    const authorName = face?.name ?? input.actorDid;
    const confidentiality = input.confidentiality ?? "public";
    const entityId = deriveDeterministicEntityId(
      this.#runtime.spaceDid,
      "topic",
      this.#topicMintSeq++,
    );
    const confId = confidentiality === "team-eng" ? TEAM_ENG_CONF : PUBLIC_CONF;
    const seedCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId,
      right: "read",
      linkConfId: confId,
    });
    const publicSeedCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });
    const nowIso = this.#tickIso();
    const expectedNum = this.#counterValue + 1;
    const lastActivitySeq = computeActivitySeq(nowIso, expectedNum);

    const out = this.#runtime.dispatchHandler("submitTopic", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        confidentiality === "team-eng",
      ),
      args: {
        title: input.title,
        body: input.body,
        authorName,
        confidentiality,
        nowIso,
        lastActivitySeq,
        seedCap,
        publicSeedCap,
      },
      nowMs: this.#clockMs,
      counters,
    });

    const shortName = typeof out.returnValue === "string"
      ? out.returnValue
      : String(expectedNum);
    const numericId = Number(shortName);
    this.#counterValue = numericId;
    this.#indexCreatedTopic({
      entityId,
      shortName,
      numericId,
      title: input.title.trim(),
      body: input.body,
      authorKind: "person",
      authorName,
      authorDid: input.actorDid,
      nowIso,
      lastActivitySeq,
      confidentiality,
    });
    return this.getTopic(entityId, input.actorDid)!;
  }

  /** Dispatches the compiled `.wasm` `createUnnumberedTopic` handler. */
  createUnnumberedTopic(
    input: {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly agentName?: string;
      readonly confidentiality?: "public" | "team-eng";
      readonly entityId?: string;
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const confidentiality = input.confidentiality ?? "public";
    const entityId = input.entityId !== undefined
      ? normalizeEntityId(input.entityId)
      : deriveDeterministicEntityId(
        this.#runtime.spaceDid,
        "topic",
        this.#topicMintSeq++,
      );
    const confId = confidentiality === "team-eng" ? TEAM_ENG_CONF : PUBLIC_CONF;
    const seedCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId,
      right: "read",
      linkConfId: confId,
    });
    const nowIso = this.#tickIso();
    const lastActivitySeq = computeActivitySeq(nowIso, 0);

    this.#runtime.dispatchHandler("createUnnumberedTopic", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        confidentiality === "team-eng",
      ),
      args: {
        title: input.title,
        body: input.body,
        authorKind: author.kind,
        authorName: author.name,
        confidentiality,
        nowIso,
        lastActivitySeq,
        seedCap,
      },
      nowMs: this.#clockMs,
      counters,
    });

    this.#indexCreatedTopic({
      entityId,
      numericId: 0,
      title: input.title.trim(),
      body: input.body,
      authorKind: author.kind,
      authorName: author.name,
      authorDid: author.principalDid,
      nowIso,
      lastActivitySeq,
      confidentiality,
    });
    return this.getTopic(entityId, input.actorDid)!;
  }

  /** Alias for {@link createUnnumberedTopic} used by legacy piece fixtures. */
  createUnnumberedTopicForTesting(
    input: {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly agentName?: string;
      readonly confidentiality?: "public" | "team-eng";
      readonly entityId?: string;
    },
    counters?: WorkCounters,
  ): TopicRecord {
    return this.createUnnumberedTopic(input, counters);
  }

  /** Dispatches the compiled `.wasm` `setTitle` handler. */
  setTitle(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly title: string;
    readonly agentName?: string;
  }): TopicRecord {
    const summary = this.#requireSummary(input.topicId);
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const nowIso = this.#tickIso();
    const lastActivitySeq = computeActivitySeq(nowIso, summary.numericId);

    this.#runtime.dispatchHandler("setTitle", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        summary.confidentiality === "team-eng",
      ),
      args: {
        topicEntityId: summary.entityId,
        title: input.title,
        authorJson: JSON.stringify(author),
        nowIso,
        lastActivitySeq,
      },
      nowMs: this.#clockMs,
    });

    this.#summariesByEntityId.set(summary.entityId, {
      ...summary,
      title: input.title.trim(),
      lastActivityAt: nowIso,
      lastActivitySeq,
      titleUpdatedBy: author,
      titleUpdatedAt: nowIso,
    });
    this.#sortedSummariesCache = undefined;
    return this.getTopic(summary.entityId, input.actorDid)!;
  }

  /** Dispatches the compiled `.wasm` `setBody` handler and updates mentions. */
  setBody(
    input: {
      readonly actorDid: string;
      readonly topicId: string;
      readonly body: string;
      readonly agentName?: string;
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const summary = this.#requireSummary(input.topicId);
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const nowIso = this.#tickIso();
    const lastActivitySeq = computeActivitySeq(nowIso, summary.numericId);

    this.#runtime.dispatchHandler("setBody", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        summary.confidentiality === "team-eng",
      ),
      args: {
        topicEntityId: summary.entityId,
        body: input.body,
        authorJson: JSON.stringify(author),
        nowIso,
        lastActivitySeq,
      },
      nowMs: this.#clockMs,
      counters,
    });

    this.#bodyMentionsByEntityId.set(
      summary.entityId,
      extractTopMentions(input.body),
    );
    this.#activeMentionsCache.delete(summary.entityId);
    this.#summariesByEntityId.set(summary.entityId, {
      ...summary,
      body: input.body,
      lastActivityAt: nowIso,
      lastActivitySeq,
      bodyUpdatedBy: author,
      bodyUpdatedAt: nowIso,
    });
    this.#sortedSummariesCache = undefined;
    return this.getTopic(summary.entityId, input.actorDid)!;
  }

  /** Dispatches the compiled `.wasm` `addLink` handler. */
  addLink(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly kind?: TopicLinkKind;
    readonly url: string;
    readonly label?: string;
    readonly agentName?: string;
  }): TopicLink {
    const summary = this.#requireSummary(input.topicId);
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const nowIso = this.#tickIso();
    const lastActivitySeq = computeActivitySeq(nowIso, summary.numericId);
    const linkId = `link-${this.#linkSeq++}`;
    const cleanUrl = input.url.trim();
    const cleanKind = (input.kind ?? "web").trim() || "web";
    const cleanLabel = (input.label ?? "").trim() || cleanUrl;

    this.#runtime.dispatchHandler("addLink", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        summary.confidentiality === "team-eng",
      ),
      args: {
        topicEntityId: summary.entityId,
        linkId,
        kind: cleanKind,
        url: input.url,
        label: cleanLabel,
        authorJson: JSON.stringify(author),
        nowIso,
        lastActivitySeq,
      },
      nowMs: this.#clockMs,
    });

    const link: TopicLink = {
      id: linkId,
      kind: cleanKind,
      url: cleanUrl,
      label: cleanLabel,
      addedBy: author,
      addedAt: nowIso,
    };
    const map = this.#linksByEntityId.get(summary.entityId) ?? new Map();
    map.set(link.id, link);
    this.#linksByEntityId.set(summary.entityId, map);
    this.#linksArrayCache.delete(summary.entityId);
    this.#summariesByEntityId.set(summary.entityId, {
      ...summary,
      lastActivityAt: nowIso,
      lastActivitySeq,
      linkCount: summary.linkCount + 1,
    });
    this.#sortedSummariesCache = undefined;
    return link;
  }

  /** Dispatches the compiled `.wasm` `removeLink` handler. */
  removeLink(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly linkId: string;
  }): TopicLink | undefined {
    const entityId = this.resolveTopicEntityId(input.topicId);
    if (entityId === undefined) return undefined;
    const summary = this.#summariesByEntityId.get(entityId);
    const existingLink = this.#linksByEntityId.get(entityId)?.get(input.linkId);
    if (summary === undefined || existingLink === undefined) return undefined;
    const removedAt = this.#tickIso();

    this.#runtime.dispatchHandler("removeLink", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        summary.confidentiality === "team-eng",
      ),
      args: {
        topicEntityId: entityId,
        linkId: input.linkId,
        nowIso: removedAt,
      },
      nowMs: this.#clockMs,
    });

    const updated: TopicLink = {
      ...existingLink,
      removedAt,
    };
    const map = this.#linksByEntityId.get(entityId)!;
    map.set(updated.id, updated);
    this.#linksArrayCache.delete(entityId);
    let activeLinks = 0;
    for (const l of map.values()) {
      if (l.removedAt === undefined) activeLinks += 1;
    }
    this.#summariesByEntityId.set(entityId, {
      ...summary,
      linkCount: activeLinks,
    });
    return updated;
  }

  /** Dispatches the compiled `.wasm` `addComment` handler. */
  addComment(
    input: {
      readonly actorDid: string;
      readonly topicId: string;
      readonly body: string;
      readonly agentName?: string;
    },
    counters?: WorkCounters,
  ): TopicComment {
    const summary = this.#requireSummary(input.topicId);
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const nowIso = this.#tickIso();
    const lastActivitySeq = computeActivitySeq(nowIso, summary.numericId);
    const commentId = `comment-${this.#commentSeq++}`;

    this.#runtime.dispatchHandler("addComment", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        summary.confidentiality === "team-eng",
      ),
      args: {
        topicEntityId: summary.entityId,
        commentId,
        body: input.body,
        authorJson: JSON.stringify(author),
        nowIso,
        lastActivitySeq,
      },
      nowMs: this.#clockMs,
      counters,
    });

    const cleanBody = input.body.trim();
    const comment: TopicComment = {
      id: commentId,
      body: cleanBody,
      author,
      createdAt: nowIso,
    };
    const map = this.#commentsByEntityId.get(summary.entityId) ?? new Map();
    map.set(comment.id, comment);
    this.#commentsByEntityId.set(summary.entityId, map);
    this.#commentsArrayCache.delete(summary.entityId);
    this.#commentMentionsById.set(comment.id, extractTopMentions(cleanBody));
    this.#activeMentionsCache.delete(summary.entityId);
    this.#summariesByEntityId.set(summary.entityId, {
      ...summary,
      lastActivityAt: nowIso,
      lastActivitySeq,
      commentCount: summary.commentCount + 1,
    });
    this.#sortedSummariesCache = undefined;
    return comment;
  }

  /** Dispatches the compiled `.wasm` `editComment` handler. */
  editComment(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly commentId: string;
    readonly body: string;
  }): TopicComment {
    const summary = this.#requireSummary(input.topicId);
    const existingComment = this.#commentsByEntityId.get(summary.entityId)?.get(
      input.commentId,
    );
    if (existingComment === undefined) {
      throw new Error(
        `Comment ${input.commentId} not found on ${input.topicId}`,
      );
    }
    const nowIso = this.#tickIso();

    this.#runtime.dispatchHandler("editComment", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        summary.confidentiality === "team-eng",
      ),
      args: {
        topicEntityId: summary.entityId,
        commentId: input.commentId,
        body: input.body,
        nowIso,
      },
      nowMs: this.#clockMs,
    });

    const cleanBody = input.body.trim();
    const updated: TopicComment = {
      ...existingComment,
      body: cleanBody,
      editedAt: nowIso,
    };
    const map = this.#commentsByEntityId.get(summary.entityId)!;
    map.set(updated.id, updated);
    this.#commentsArrayCache.delete(summary.entityId);
    this.#commentMentionsById.set(updated.id, extractTopMentions(cleanBody));
    this.#activeMentionsCache.delete(summary.entityId);
    return updated;
  }

  /** Dispatches the compiled `.wasm` `removeComment` handler. */
  removeComment(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly commentId: string;
  }): TopicComment | undefined {
    const entityId = this.resolveTopicEntityId(input.topicId);
    if (entityId === undefined) return undefined;
    const summary = this.#summariesByEntityId.get(entityId);
    const existingComment = this.#commentsByEntityId.get(entityId)?.get(
      input.commentId,
    );
    if (summary === undefined || existingComment === undefined) {
      return undefined;
    }
    const removedAt = this.#tickIso();

    this.#runtime.dispatchHandler("removeComment", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        summary.confidentiality === "team-eng",
      ),
      args: {
        topicEntityId: entityId,
        commentId: input.commentId,
        nowIso: removedAt,
      },
      nowMs: this.#clockMs,
    });

    const updated: TopicComment = {
      ...existingComment,
      removedAt,
    };
    const map = this.#commentsByEntityId.get(entityId)!;
    map.set(updated.id, updated);
    this.#commentsArrayCache.delete(entityId);
    this.#activeMentionsCache.delete(entityId);
    let activeComments = 0;
    for (const c of map.values()) {
      if (c.removedAt === undefined) activeComments += 1;
    }
    this.#summariesByEntityId.set(entityId, {
      ...summary,
      commentCount: activeComments,
    });
    return updated;
  }

  /** Dispatches the compiled `.wasm` `mentionTopic` stand-off statement handler. */
  mention(
    input: {
      readonly actorDid: string;
      readonly sourceTopicId?: string;
      readonly sourceCap?: CapabilityRef;
      readonly targetTopicId?: string;
      readonly targetCap?: CapabilityRef;
      readonly note?: string;
    },
    counters?: WorkCounters,
  ): void {
    const srcRef = input.sourceCap?.handleId ?? input.sourceTopicId;
    const tgtRef = input.targetCap?.handleId ?? input.targetTopicId;
    if (srcRef === undefined || tgtRef === undefined) {
      throw new Error("mention requires source and target topic references");
    }
    const srcSummary = this.#requireSummary(srcRef);
    const tgtSummary = this.#requireSummary(tgtRef);
    const confId = srcSummary.confidentiality === "team-eng"
      ? TEAM_ENG_CONF
      : PUBLIC_CONF;
    const sourceCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId: srcSummary.entityId,
      right: "read",
      linkConfId: confId,
    });
    const targetCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId: tgtSummary.entityId,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });

    this.#runtime.dispatchHandler("mentionTopic", {
      callerDid: input.actorDid,
      callerClearanceAtoms: this.#clearanceAtomsFor(
        input.actorDid,
        srcSummary.confidentiality === "team-eng",
      ),
      args: {
        sourceCap,
        targetCap,
        stmtKind: "explicit-mention",
        sourceTopicId: this.#displayIdOf(srcSummary.entityId),
        sourceTitle: srcSummary.title,
        targetTopicId: this.#displayIdOf(tgtSummary.entityId),
        confidentiality: srcSummary.confidentiality,
        excerpt: input.note ?? srcSummary.title,
      },
      nowMs: this.#clockMs,
      counters,
    });

    const set = this.#explicitMentions.get(srcSummary.entityId) ?? new Set();
    set.add(tgtSummary.entityId);
    this.#explicitMentions.set(srcSummary.entityId, set);
    this.#activeMentionsCache.delete(srcSummary.entityId);
  }

  /** Alias for {@link mention}. */
  mentionTopic(
    input: {
      readonly actorDid: string;
      readonly sourceTopicId?: string;
      readonly sourceCap?: CapabilityRef;
      readonly targetTopicId?: string;
      readonly targetCap?: CapabilityRef;
      readonly note?: string;
    },
    counters?: WorkCounters,
  ): void {
    this.mention(input, counters);
  }

  /** Dispatches the compiled `.wasm` `unmentionTopic` retraction handler. */
  unmention(
    input: {
      readonly actorDid: string;
      readonly sourceTopicId?: string;
      readonly sourceCap?: CapabilityRef;
      readonly targetTopicId?: string;
      readonly targetCap?: CapabilityRef;
    },
    counters?: WorkCounters,
  ): boolean {
    const srcRef = input.sourceCap?.handleId ?? input.sourceTopicId;
    const tgtRef = input.targetCap?.handleId ?? input.targetTopicId;
    if (srcRef === undefined || tgtRef === undefined) return false;
    const sourceEntityId = this.resolveTopicEntityId(srcRef);
    const targetEntityId = this.resolveTopicEntityId(tgtRef);
    if (sourceEntityId === undefined || targetEntityId === undefined) {
      return false;
    }
    const srcSummary = this.#summariesByEntityId.get(sourceEntityId);
    const confId = srcSummary?.confidentiality === "team-eng"
      ? TEAM_ENG_CONF
      : PUBLIC_CONF;
    const sourceCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId: sourceEntityId,
      right: "read",
      linkConfId: confId,
    });
    const targetCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId: targetEntityId,
      right: "read",
      linkConfId: PUBLIC_CONF,
    });

    try {
      const out = this.#runtime.dispatchHandler("unmentionTopic", {
        callerDid: input.actorDid,
        callerClearanceAtoms: this.#clearanceAtomsFor(
          input.actorDid,
          confId === TEAM_ENG_CONF,
        ),
        args: {
          sourceCap,
          targetCap,
        },
        nowMs: this.#clockMs,
        counters,
      });
      if (out.returnValue === true) {
        this.#explicitMentions.get(sourceEntityId)?.delete(targetEntityId);
        this.#activeMentionsCache.delete(sourceEntityId);
        return true;
      }
      return false;
    } catch {
      return false;
    }
  }

  /** Alias for {@link unmention}. */
  unmentionTopic(
    input: {
      readonly actorDid: string;
      readonly sourceTopicId?: string;
      readonly sourceCap?: CapabilityRef;
      readonly targetTopicId?: string;
      readonly targetCap?: CapabilityRef;
    },
    counters?: WorkCounters,
  ): boolean {
    return this.unmention(input, counters);
  }

  /**
   * Resolves one topic by `"top/N"`, `"N"`, `"#N"`, or `"of:fid1:..."` with
   * live profile faces and clearance enforcement.
   */
  getTopic(topicRef: string, viewerDid: string): TopicRecord | undefined {
    const entityId = this.resolveTopicEntityId(topicRef);
    if (entityId === undefined) return undefined;
    const summary = this.#summariesByEntityId.get(entityId);
    if (summary === undefined) return undefined;
    if (
      summary.confidentiality === "team-eng" &&
      !this.#hasTeamEngClearance(viewerDid)
    ) {
      return undefined;
    }

    const displayId = summary.shortName !== undefined
      ? `top/${summary.shortName}`
      : entityId;
    const confId = summary.confidentiality === "team-eng"
      ? TEAM_ENG_CONF
      : PUBLIC_CONF;
    const cellCap = makeEntityCapRef({
      spaceDid: this.#runtime.spaceDid,
      entityId,
      right: "read",
      linkConfId: confId,
    });

    const face = this.#profiles?.profileFace(summary.authorDid);
    const author: TopicAuthor = {
      kind: summary.authorKind,
      name: summary.authorKind === "person" && face !== undefined
        ? face.name
        : summary.authorName,
      principalDid: summary.authorDid,
      ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
    };

    return {
      id: displayId,
      entityId,
      ...(summary.shortName !== undefined
        ? { shortName: summary.shortName }
        : {}),
      numericId: summary.numericId,
      cellCap,
      title: summary.title,
      body: summary.body,
      author,
      createdAt: summary.createdAt,
      lastActivityAt: summary.lastActivityAt,
      ...(summary.titleUpdatedBy !== undefined
        ? {
          titleUpdatedBy: summary.titleUpdatedBy,
          titleUpdatedAt: summary.titleUpdatedAt,
        }
        : {}),
      ...(summary.bodyUpdatedBy !== undefined
        ? {
          bodyUpdatedBy: summary.bodyUpdatedBy,
          bodyUpdatedAt: summary.bodyUpdatedAt,
        }
        : {}),
      links: this.#getLinksArray(entityId),
      comments: this.#getCommentsArray(entityId),
      activeMentions: this.#getActiveMentionsArray(entityId),
      confidentiality: summary.confidentiality,
    };
  }

  /**
   * Queries `"Referenced by"` stand-off crossrefs through `PlanBundleRuntime`
   * `topicBacklinks` (CFC §8.17 `fail` vs `cleared` + `SkipAuditRecord`).
   */
  getReferencedBy(
    topicRef: string,
    viewerDid: string,
    rowMode: RowMode = "fail",
  ): TopicReferencedByResult {
    const targetEntityId = this.resolveTopicEntityId(topicRef);
    if (targetEntityId === undefined) {
      return { status: "ok", items: [] };
    }
    const includeUserPartitionDid =
      this.#runtime.tupleStore.userHeadSeq(viewerDid) > 0
        ? viewerDid
        : undefined;
    const res = this.#runtime.queryView("topicBacklinks", {
      queryId: `topics:referenced-by:${targetEntityId}:${rowMode}`,
      viewerDid,
      viewerClearanceAtoms: this.#clearanceAtomsFor(viewerDid),
      ...(includeUserPartitionDid !== undefined
        ? { includeUserPartitionDid }
        : {}),
      lookupKey: targetEntityId,
      rowMode,
      nowMs: this.#clockMs,
    });
    if (res.status === "refused") {
      return {
        status: "refused",
        reason: res.reason ?? "UNCLEARED_CONTRIBUTING_STRATUM",
        items: [],
      };
    }

    const items: TopicCrossrefRecord[] = [];
    for (const row of res.rows) {
      for (const match of row.aspectMatches ?? []) {
        if (typeof match.value !== "string") continue;
        const parsed = parseCrossrefPayload(match.value);
        if (parsed !== undefined) {
          items.push(parsed);
        }
      }
    }
    return {
      status: "ok",
      items,
      ...(res.skipAuditRecord !== undefined
        ? { skipAuditRecord: res.skipAuditRecord }
        : {}),
    };
  }

  /** Pulls the bounded `K = 50` board window directly via `PlanBundleRuntime`. */
  pullBoardWindow(viewerDid: string, counters?: WorkCounters): {
    readonly status: "ok" | "refused";
    readonly rowCount: number;
  } {
    this.#ensureBoardLeases(counters);
    const canReadTeamEng = this.#hasTeamEngClearance(viewerDid);
    const viewName = canReadTeamEng
      ? "activeTopicsWindow"
      : "publicTopicsWindow";
    const res = this.#runtime.queryView(viewName, {
      viewerDid,
      viewerClearanceAtoms: this.#clearanceAtomsFor(viewerDid),
      nowMs: this.#clockMs,
      counters,
    });
    return {
      status: res.status,
      rowCount: res.rows.length,
    };
  }

  /** Lists top `limit` (default `50`) topics ordered by `lastActivityAt` desc. */
  listActiveTopics(viewerDid: string, limit = 50): readonly TopicRecord[] {
    if (limit <= 0) return [];
    const canReadTeamEng = this.#hasTeamEngClearance(viewerDid);
    if (limit <= 50) {
      this.#ensureBoardLeases();
      const viewName = canReadTeamEng
        ? "activeTopicsWindow"
        : "publicTopicsWindow";
      const res = this.#runtime.queryView(viewName, {
        viewerDid,
        viewerClearanceAtoms: this.#clearanceAtomsFor(viewerDid),
        nowMs: this.#clockMs,
      });
      if (res.status === "ok") {
        const out: TopicRecord[] = [];
        for (const row of res.rows) {
          const rec = this.getTopic(row.primaryKey, viewerDid);
          if (rec !== undefined) {
            out.push(rec);
            if (out.length >= limit) break;
          }
        }
        return out;
      }
    }

    const sorted = this.#getSortedSummaries();
    const out: TopicRecord[] = [];
    for (const summary of sorted) {
      if (summary.archived) continue;
      if (summary.confidentiality !== "public" && !canReadTeamEng) {
        continue;
      }
      const rec = this.getTopic(summary.entityId, viewerDid);
      if (rec !== undefined) {
        out.push(rec);
        if (out.length >= limit) break;
      }
    }
    return out;
  }

  /** Returns compact index metadata capped at `limit` (default `217`). */
  surveyIndex(viewerDid: string, limit = 217): readonly TopicSummary[] {
    if (limit <= 0) return [];
    const canReadTeamEng = this.#hasTeamEngClearance(viewerDid);
    const sorted = this.#getSortedSummaries();
    const out: TopicSummary[] = [];
    for (const s of sorted) {
      if (s.archived) continue;
      if (s.confidentiality !== "public" && !canReadTeamEng) {
        continue;
      }
      const displayId = s.shortName !== undefined
        ? `top/${s.shortName}`
        : s.entityId;
      const confId = s.confidentiality === "team-eng"
        ? TEAM_ENG_CONF
        : PUBLIC_CONF;
      out.push({
        id: displayId,
        entityId: s.entityId,
        ...(s.shortName !== undefined ? { shortName: s.shortName } : {}),
        cellCap: makeEntityCapRef({
          spaceDid: this.#runtime.spaceDid,
          entityId: s.entityId,
          right: "read",
          linkConfId: confId,
        }),
        title: s.title,
        lastActivityAt: s.lastActivityAt,
        commentCount: s.commentCount,
        linkCount: s.linkCount,
        confidentiality: s.confidentiality,
      });
      if (out.length >= limit) break;
    }
    return out;
  }

  /**
   * Imports a {@link TopicsBoardSnapshot} via `PlanBundleRuntime.seedTuples()`,
   * preserving opaque `of:fid1:...` primary keys, userland `NamesMap` +
   * `names_counter`, and stand-off `CapabilityRef` crossrefs.
   */
  importSnapshot(
    snapshot: TopicsBoardSnapshot,
    options?: {
      readonly replaceExisting?: boolean;
      readonly counters?: WorkCounters;
    },
  ): TopicsSnapshotImportStats {
    const t0 = performance.now();
    const workCounters = options?.counters ?? createWorkCounters();
    const replaceExisting = options?.replaceExisting ?? false;

    this.#releaseBoardLeases();

    if (replaceExisting) {
      this.#purgeAllRows(workCounters);
    }

    let maxNumericId = replaceExisting ? 0 : this.#counterValue;
    if (snapshot.maxNumericId > maxNumericId) {
      maxNumericId = snapshot.maxNumericId;
    }

    const assignedEntities: {
      readonly item: TopicsSnapshotItem;
      readonly entityId: string;
      readonly shortName?: string;
    }[] = [];
    for (let idx = 0; idx < snapshot.topics.length; idx++) {
      const item = snapshot.topics[idx];
      if (item.numericId > maxNumericId) {
        maxNumericId = item.numericId;
      }
      const entityId = item.address !== undefined && item.address.length > 0
        ? normalizeEntityId(item.address)
        : isOpaqueEntityId(item.id)
        ? normalizeEntityId(item.id)
        : deriveDeterministicEntityId(
          this.#runtime.spaceDid,
          `snapshot:${item.id}`,
          idx + 1,
        );
      const shortName = item.numericId > 0 ? String(item.numericId) : undefined;
      if (shortName !== undefined) {
        this.#entityIdByShortName.set(shortName, entityId);
        this.#shortNameByEntityId.set(entityId, shortName);
      }
      assignedEntities.push({ item, entityId, shortName });
    }

    let maxActivityMs = this.#clockMs;
    let importedComments = 0;
    let activeComments = 0;
    let retractedComments = 0;
    let importedLinks = 0;
    let activeLinks = 0;
    let retractedLinks = 0;
    let explicitCrossrefs = 0;
    let proseCrossrefs = 0;
    let totalMarkdownBytes = 0;

    const entries: SeedTupleEntry[] = [];
    const seenTargets = new Set<string>();

    const ensureTargetAnchor = (targetEntityId: string): void => {
      if (seenTargets.has(targetEntityId)) return;
      seenTargets.add(targetEntityId);
      entries.push({
        relation: "topicTargets",
        primaryKey: targetEntityId,
        values: {
          entityId: targetEntityId,
          topicCap: makeEntityCapRef({
            spaceDid: this.#runtime.spaceDid,
            entityId: targetEntityId,
            right: "read",
            linkConfId: PUBLIC_CONF,
          }),
        },
        actorDid: ALICE_DID,
      });
    };

    for (const { item, entityId, shortName } of assignedEntities) {
      const activityMs = Date.parse(item.lastActivityAt);
      if (Number.isFinite(activityMs) && activityMs >= maxActivityMs) {
        maxActivityMs = activityMs + 1000;
      }
      totalMarkdownBytes += UTF8_ENCODER.encode(item.body).byteLength;

      const conf = item.confidentiality === "team-eng" ? "team-eng" : "public";
      const confId = conf === "team-eng" ? TEAM_ENG_CONF : PUBLIC_CONF;
      const topicCap = makeEntityCapRef({
        spaceDid: this.#runtime.spaceDid,
        entityId,
        right: "read",
        linkConfId: confId,
      });
      const lastActivitySeq = computeActivitySeq(
        item.lastActivityAt,
        item.numericId,
      );

      entries.push({
        relation: "topics",
        primaryKey: entityId,
        values: {
          entityId,
          numericId: BigInt(item.numericId),
          title: item.title,
          body: item.body,
          authorKind: item.author.kind,
          authorName: item.author.name,
          authorDid: item.author.principalDid,
          createdAt: item.createdAt,
          lastActivityAt: item.lastActivityAt,
          confidentiality: conf,
          shortName: shortName ?? null,
          topicCap,
          lastActivitySeq,
          archived: false,
          titleUpdatedByJson: item.titleUpdatedBy !== undefined
            ? JSON.stringify(item.titleUpdatedBy)
            : "",
          titleUpdatedAt: item.titleUpdatedAt ?? "",
          bodyUpdatedByJson: item.bodyUpdatedBy !== undefined
            ? JSON.stringify(item.bodyUpdatedBy)
            : "",
          bodyUpdatedAt: item.bodyUpdatedAt ?? "",
        },
        actorDid: item.author.principalDid,
        confId,
        shapeConfId: confId,
      });

      if (shortName !== undefined) {
        entries.push({
          relation: "names",
          primaryKey: shortName,
          values: {
            shortName,
            memberCap: makeEntityCapRef({
              spaceDid: this.#runtime.spaceDid,
              entityId,
              right: "read",
              linkConfId: PUBLIC_CONF,
            }),
          },
          actorDid: item.author.principalDid,
        });
      }

      let topicActiveLinks = 0;
      const linkMap = new Map<string, TopicLink>();
      for (const link of item.links) {
        importedLinks += 1;
        if (link.removedAt !== undefined) {
          retractedLinks += 1;
        } else {
          activeLinks += 1;
          topicActiveLinks += 1;
        }
        linkMap.set(link.id, link);
        this.#linkSeq += 1;
        entries.push({
          relation: "topicLinks",
          primaryKey: link.id,
          values: {
            id: link.id,
            topicEntityId: entityId,
            kind: link.kind,
            url: normalizeSnapshotUrl(link.url),
            label: link.label,
            authorJson: JSON.stringify(link.addedBy),
            addedAt: link.addedAt,
            removedAt: link.removedAt ?? null,
          },
          actorDid: link.addedBy.principalDid,
          confId,
          shapeConfId: confId,
        });
      }
      if (linkMap.size > 0) {
        this.#linksByEntityId.set(entityId, linkMap);
        this.#linksArrayCache.set(entityId, [...linkMap.values()]);
      }

      const bodyMentions = extractTopMentions(item.body);
      this.#bodyMentionsByEntityId.set(entityId, bodyMentions);
      const proseTargets = new Map<
        string,
        {
          readonly targetDisplayId: string;
          readonly issuerDid: string;
          readonly excerpt: string;
        }
      >();
      for (const ref of bodyMentions) {
        const targetEntityId = this.#resolveOrMintMentionEntityId(ref);
        if (
          targetEntityId !== entityId &&
          !proseTargets.has(targetEntityId)
        ) {
          proseTargets.set(targetEntityId, {
            targetDisplayId: this.#displayIdOf(targetEntityId, ref),
            issuerDid: item.author.principalDid,
            excerpt: item.body.slice(0, 120),
          });
        }
      }

      let topicActiveComments = 0;
      const commentMap = new Map<string, TopicComment>();
      for (const comment of item.comments) {
        importedComments += 1;
        totalMarkdownBytes += UTF8_ENCODER.encode(comment.body).byteLength;
        if (comment.removedAt !== undefined) {
          retractedComments += 1;
        } else {
          activeComments += 1;
          topicActiveComments += 1;
        }
        commentMap.set(comment.id, comment);
        this.#commentSeq += 1;

        const commentMentions = extractTopMentions(comment.body);
        this.#commentMentionsById.set(comment.id, commentMentions);
        if (comment.removedAt === undefined) {
          for (const ref of commentMentions) {
            const targetEntityId = this.#resolveOrMintMentionEntityId(ref);
            if (
              targetEntityId !== entityId &&
              !proseTargets.has(targetEntityId)
            ) {
              proseTargets.set(targetEntityId, {
                targetDisplayId: this.#displayIdOf(targetEntityId, ref),
                issuerDid: comment.author.principalDid,
                excerpt: comment.body.slice(0, 120),
              });
            }
          }
        }

        entries.push({
          relation: "topicComments",
          primaryKey: comment.id,
          values: {
            id: comment.id,
            topicEntityId: entityId,
            body: comment.body,
            authorJson: JSON.stringify(comment.author),
            createdAt: comment.createdAt,
            editedAt: comment.editedAt ?? null,
            removedAt: comment.removedAt ?? null,
          },
          actorDid: comment.author.principalDid,
          confId,
          shapeConfId: confId,
        });
      }
      if (commentMap.size > 0) {
        this.#commentsByEntityId.set(entityId, commentMap);
        this.#commentsArrayCache.set(entityId, [...commentMap.values()]);
      }

      this.#summariesByEntityId.set(entityId, {
        entityId,
        ...(shortName !== undefined ? { shortName } : {}),
        numericId: item.numericId,
        title: item.title,
        body: item.body,
        authorKind: item.author.kind,
        authorName: item.author.name,
        authorDid: item.author.principalDid,
        createdAt: item.createdAt,
        lastActivityAt: item.lastActivityAt,
        lastActivitySeq,
        commentCount: topicActiveComments,
        linkCount: topicActiveLinks,
        confidentiality: conf,
        archived: false,
        ...(item.titleUpdatedBy !== undefined
          ? {
            titleUpdatedBy: item.titleUpdatedBy,
            titleUpdatedAt: item.titleUpdatedAt,
          }
          : {}),
        ...(item.bodyUpdatedBy !== undefined
          ? {
            bodyUpdatedBy: item.bodyUpdatedBy,
            bodyUpdatedAt: item.bodyUpdatedAt,
          }
          : {}),
      });

      const sourceDisplayId = shortName !== undefined
        ? `top/${shortName}`
        : entityId;
      const explicitSet = new Set<string>();
      for (const rawTarget of item.mentions) {
        const targetEntityId = this.#resolveOrMintMentionEntityId(rawTarget);
        if (targetEntityId === entityId || explicitSet.has(targetEntityId)) {
          continue;
        }
        explicitSet.add(targetEntityId);
        explicitCrossrefs += 1;
        ensureTargetAnchor(targetEntityId);
        const targetDisplayId = this.#displayIdOf(targetEntityId, rawTarget);
        const statementId = `explicit:${entityId}->${targetEntityId}`;
        const record: TopicCrossrefRecord = {
          statementId,
          sourceTopicId: sourceDisplayId,
          sourceEntityId: entityId,
          sourceTitle: item.title,
          targetTopicId: targetDisplayId,
          targetEntityId,
          issuerDid: item.author.principalDid,
          kind: "explicit-mention",
          confidentiality: conf,
          excerpt: item.title,
        };
        entries.push({
          relation: "crossrefs",
          primaryKey: statementId,
          values: {
            stmtId: statementId,
            subjectCap: topicCap,
            targetCap: makeEntityCapRef({
              spaceDid: this.#runtime.spaceDid,
              entityId: targetEntityId,
              right: "read",
              linkConfId: PUBLIC_CONF,
            }),
            payload: encodeCrossrefPayload(record),
            issuerDid: item.author.principalDid,
          },
          actorDid: item.author.principalDid,
          confId,
          shapeConfId: confId,
        });
      }
      if (explicitSet.size > 0) {
        this.#explicitMentions.set(entityId, explicitSet);
      }

      for (const [targetEntityId, info] of proseTargets) {
        proseCrossrefs += 1;
        ensureTargetAnchor(targetEntityId);
        const statementId = `prose:${entityId}->${targetEntityId}`;
        const record: TopicCrossrefRecord = {
          statementId,
          sourceTopicId: sourceDisplayId,
          sourceEntityId: entityId,
          sourceTitle: item.title,
          targetTopicId: info.targetDisplayId,
          targetEntityId,
          issuerDid: info.issuerDid,
          kind: "prose-mention",
          confidentiality: conf,
          excerpt: info.excerpt,
        };
        entries.push({
          relation: "crossrefs",
          primaryKey: statementId,
          values: {
            stmtId: statementId,
            subjectCap: topicCap,
            targetCap: makeEntityCapRef({
              spaceDid: this.#runtime.spaceDid,
              entityId: targetEntityId,
              right: "read",
              linkConfId: PUBLIC_CONF,
            }),
            payload: encodeCrossrefPayload(record),
            issuerDid: info.issuerDid,
          },
          actorDid: info.issuerDid,
          confId,
          shapeConfId: confId,
        });
      }
    }

    this.#counterValue = maxNumericId;
    entries.push({
      relation: "counters",
      primaryKey: NAMES_COUNTER_KEY,
      values: {
        counterKey: NAMES_COUNTER_KEY,
        seqValue: BigInt(maxNumericId),
      },
      actorDid: ALICE_DID,
    });

    this.#clockMs = maxActivityMs;
    this.#sortedSummariesCache = undefined;
    this.#runtime.seedTuples(entries, workCounters);
    this.#ensureBoardLeases(workCounters);

    const elapsedMs = performance.now() - t0;
    const importedTopics = snapshot.topics.length;
    return {
      importedTopics,
      maxNumericId,
      nextSeqNumber: this.nextSeqNumber,
      importedComments,
      activeComments,
      retractedComments,
      importedLinks,
      activeLinks,
      retractedLinks,
      explicitCrossrefs,
      proseCrossrefs,
      totalCrossrefs: explicitCrossrefs + proseCrossrefs,
      totalMarkdownBytes,
      elapsedMs,
      perTopicUs: importedTopics > 0 ? (elapsedMs * 1000) / importedTopics : 0,
      counters: workCounters,
    };
  }

  /** Seeds `count` synthetic topics via `PlanBundleRuntime.seedTuples()`. */
  seedBulkTopics(
    count: number,
    counters?: WorkCounters,
    options?: { readonly archived?: boolean },
  ): number {
    if (count <= 0) return 0;
    const archived = options?.archived ?? false;
    let archiveClockMs = Date.UTC(2024, 0, 1, 0, 0, 0);
    let nextNum = this.#counterValue;
    const entries: SeedTupleEntry[] = [];

    for (let i = 0; i < count; i++) {
      nextNum += 1;
      const shortName = String(nextNum);
      const entityId = deriveDeterministicEntityId(
        this.#runtime.spaceDid,
        "topic:bulk",
        this.#topicMintSeq++,
      );
      this.#entityIdByShortName.set(shortName, entityId);
      this.#shortNameByEntityId.set(entityId, shortName);

      const ts = archived
        ? new Date(archiveClockMs).toISOString()
        : new Date(this.#clockMs).toISOString();
      if (archived) {
        archiveClockMs += 1000;
      } else {
        this.#clockMs += 1000;
      }

      const displayId = `top/${shortName}`;
      const title = `Scale Topic ${displayId}`;
      const body = `Synthetic scale benchmark body for ${displayId}`;
      const lastActivitySeq = computeActivitySeq(ts, nextNum);
      const topicCap = makeEntityCapRef({
        spaceDid: this.#runtime.spaceDid,
        entityId,
        right: "read",
        linkConfId: PUBLIC_CONF,
      });

      entries.push({
        relation: "topics",
        primaryKey: entityId,
        values: {
          entityId,
          numericId: BigInt(nextNum),
          title,
          body,
          authorKind: "agent",
          authorName: "bench-bot",
          authorDid: ALICE_DID,
          createdAt: ts,
          lastActivityAt: ts,
          confidentiality: "public",
          shortName,
          topicCap,
          lastActivitySeq,
          archived,
          titleUpdatedByJson: "",
          titleUpdatedAt: "",
          bodyUpdatedByJson: "",
          bodyUpdatedAt: "",
        },
        actorDid: ALICE_DID,
      });
      entries.push({
        relation: "names",
        primaryKey: shortName,
        values: {
          shortName,
          memberCap: topicCap,
        },
        actorDid: ALICE_DID,
      });

      this.#summariesByEntityId.set(entityId, {
        entityId,
        shortName,
        numericId: nextNum,
        title,
        body,
        authorKind: "agent",
        authorName: "bench-bot",
        authorDid: ALICE_DID,
        createdAt: ts,
        lastActivityAt: ts,
        lastActivitySeq,
        commentCount: 0,
        linkCount: 0,
        confidentiality: "public",
        archived,
      });
      this.#bodyMentionsByEntityId.set(entityId, []);
    }

    this.#counterValue = nextNum;
    entries.push({
      relation: "counters",
      primaryKey: NAMES_COUNTER_KEY,
      values: {
        counterKey: NAMES_COUNTER_KEY,
        seqValue: BigInt(nextNum),
      },
      actorDid: ALICE_DID,
    });

    this.#sortedSummariesCache = undefined;
    this.#runtime.seedTuples(entries, counters);
    return count;
  }

  /** Alias for `seedBulkTopics(count, counters, { archived: true })`. */
  seedArchivedHistory(count: number, counters?: WorkCounters): number {
    return this.seedBulkTopics(count, counters, { archived: true });
  }

  /** Alias for `seedBulkTopics(count, counters)`. */
  seedTopics(count: number, counters?: WorkCounters): number {
    return this.seedBulkTopics(count, counters);
  }

  #ensureBoardLeases(counters?: WorkCounters): void {
    if (this.#boardLeasesAcquired) return;
    this.#runtime.acquireViewLease("activeTopicsWindow", counters);
    this.#runtime.acquireViewLease("publicTopicsWindow", counters);
    this.#boardLeasesAcquired = true;
  }

  #releaseBoardLeases(): void {
    if (!this.#boardLeasesAcquired) return;
    this.#runtime.releaseViewLease("activeTopicsWindow");
    this.#runtime.releaseViewLease("publicTopicsWindow");
    this.#boardLeasesAcquired = false;
  }

  #hasTeamEngClearance(principalDid: string): boolean {
    if (this.#profiles !== undefined) {
      return this.#profiles.hasTeamEngClearance(principalDid);
    }
    return principalDid === ALICE_DID || principalDid === BOB_DID;
  }

  #clearanceAtomsFor(
    principalDid: string,
    forceTeamEng = false,
  ): readonly string[] {
    const atoms: string[] = [];
    if (forceTeamEng || this.#hasTeamEngClearance(principalDid)) {
      atoms.push(TEAM_ENG_ATOM);
    }
    if (principalDid === ALICE_DID) {
      atoms.push(OWNER_PRIVATE_ATOM);
    }
    return atoms;
  }

  #resolveAuthor(actorDid: string, agentName?: string): TopicAuthor {
    const face = this.#profiles?.profileFace(actorDid);
    if (agentName !== undefined && agentName.trim().length > 0) {
      return {
        kind: "agent",
        name: `${agentName.trim()} (${face?.name ?? actorDid})`,
        principalDid: actorDid,
        ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
      };
    }
    return {
      kind: face !== undefined ? "person" : "legacy",
      name: face?.name ?? actorDid,
      principalDid: actorDid,
      ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
    };
  }

  #tickIso(): string {
    const iso = new Date(this.#clockMs).toISOString();
    this.#clockMs += 1000;
    return iso;
  }

  #requireSummary(topicRef: string): IndexedTopicSummary {
    const entityId = this.resolveTopicEntityId(topicRef);
    if (entityId === undefined) {
      throw new Error(`Topic ${topicRef} not found`);
    }
    const summary = this.#summariesByEntityId.get(entityId);
    if (summary === undefined) {
      throw new Error(`Topic ${topicRef} not found`);
    }
    return summary;
  }

  #displayIdOf(entityId: string, fallbackRef?: string): string {
    const shortName = this.#shortNameByEntityId.get(entityId);
    if (shortName !== undefined) {
      return `top/${shortName}`;
    }
    if (fallbackRef !== undefined && fallbackRef.startsWith("top/")) {
      return fallbackRef;
    }
    return entityId;
  }

  #resolveOrMintMentionEntityId(ref: string): string {
    const resolved = this.resolveTopicEntityId(ref);
    if (resolved !== undefined) {
      return resolved;
    }
    const clean = ref.startsWith("@") ? ref.slice(1).trim() : ref.trim();
    if (isOpaqueEntityId(clean)) {
      return normalizeEntityId(clean);
    }
    return deriveDeterministicEntityId(
      this.#runtime.spaceDid,
      `dangling-mention:${clean}`,
      0,
    );
  }

  #indexCreatedTopic(input: {
    readonly entityId: string;
    readonly shortName?: string;
    readonly numericId: number;
    readonly title: string;
    readonly body: string;
    readonly authorKind: TopicAuthor["kind"];
    readonly authorName: string;
    readonly authorDid: string;
    readonly nowIso: string;
    readonly lastActivitySeq: bigint;
    readonly confidentiality: "public" | "team-eng";
  }): void {
    if (input.shortName !== undefined) {
      this.#entityIdByShortName.set(input.shortName, input.entityId);
      this.#shortNameByEntityId.set(input.entityId, input.shortName);
    }
    this.#bodyMentionsByEntityId.set(
      input.entityId,
      extractTopMentions(input.body),
    );
    this.#activeMentionsCache.delete(input.entityId);
    this.#summariesByEntityId.set(input.entityId, {
      entityId: input.entityId,
      ...(input.shortName !== undefined ? { shortName: input.shortName } : {}),
      numericId: input.numericId,
      title: input.title,
      body: input.body,
      authorKind: input.authorKind,
      authorName: input.authorName,
      authorDid: input.authorDid,
      createdAt: input.nowIso,
      lastActivityAt: input.nowIso,
      lastActivitySeq: input.lastActivitySeq,
      commentCount: 0,
      linkCount: 0,
      confidentiality: input.confidentiality,
      archived: false,
    });
    this.#sortedSummariesCache = undefined;
  }

  #getSortedSummaries(): readonly IndexedTopicSummary[] {
    if (this.#sortedSummariesCache === undefined) {
      this.#sortedSummariesCache = [...this.#summariesByEntityId.values()].sort(
        (a, b) =>
          b.lastActivityAt !== a.lastActivityAt
            ? b.lastActivityAt.localeCompare(a.lastActivityAt)
            : b.numericId !== a.numericId
            ? b.numericId - a.numericId
            : b.entityId.localeCompare(a.entityId),
      );
    }
    return this.#sortedSummariesCache;
  }

  #getLinksArray(entityId: string): readonly TopicLink[] {
    const cached = this.#linksArrayCache.get(entityId);
    if (cached !== undefined) return cached;
    const map = this.#linksByEntityId.get(entityId);
    if (map === undefined || map.size === 0) return [];
    const arr = [...map.values()];
    this.#linksArrayCache.set(entityId, arr);
    return arr;
  }

  #getCommentsArray(entityId: string): readonly TopicComment[] {
    const cached = this.#commentsArrayCache.get(entityId);
    if (cached !== undefined) return cached;
    const map = this.#commentsByEntityId.get(entityId);
    if (map === undefined || map.size === 0) return [];
    const arr = [...map.values()];
    this.#commentsArrayCache.set(entityId, arr);
    return arr;
  }

  #getActiveMentionsArray(entityId: string): readonly string[] {
    const cached = this.#activeMentionsCache.get(entityId);
    if (cached !== undefined) return cached;
    const set = new Set<string>();
    for (const targetEntityId of this.#explicitMentions.get(entityId) ?? []) {
      set.add(this.#displayIdOf(targetEntityId));
    }
    for (const ref of this.#bodyMentionsByEntityId.get(entityId) ?? []) {
      set.add(ref);
    }
    const commentsMap = this.#commentsByEntityId.get(entityId);
    if (commentsMap !== undefined) {
      for (const comment of commentsMap.values()) {
        if (comment.removedAt !== undefined) continue;
        for (const ref of this.#commentMentionsById.get(comment.id) ?? []) {
          set.add(ref);
        }
      }
    }
    const arr = [...set];
    this.#activeMentionsCache.set(entityId, arr);
    return arr;
  }

  #purgeAllRows(counters?: WorkCounters): void {
    const clearOpts = {
      viewerDid: ALICE_DID,
      viewerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      counters,
    };
    const relationNames = [
      "topics",
      "topicLinks",
      "topicComments",
      "names",
      "counters",
      "topicTargets",
    ];
    for (const rel of relationNames) {
      for (const row of this.#runtime.scanProjectedRelation(rel, clearOpts)) {
        const ownerDid =
          this.#runtime.authoredPrincipalOf(rel, row.primaryKey) ?? ALICE_DID;
        this.#runtime.dispatchHandler("purgeExistingRow", {
          callerDid: ownerDid,
          callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
          args: {
            relationTag: rel,
            primaryKey: row.primaryKey,
          },
          nowMs: this.#clockMs,
          counters,
        });
      }
    }
    const crossrefRows = this.#runtime.scanProjectedRelation("crossrefs", {
      ...clearOpts,
      ...(this.#runtime.tupleStore.userHeadSeq(ALICE_DID) > 0
        ? { includeUserPartitionDid: ALICE_DID }
        : {}),
    });
    for (const row of crossrefRows) {
      const ownerDid =
        this.#runtime.authoredPrincipalOf("crossrefs", row.primaryKey) ??
          ALICE_DID;
      this.#runtime.dispatchHandler("purgeExistingRow", {
        callerDid: ownerDid,
        callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
        args: {
          relationTag: "crossrefs",
          primaryKey: row.primaryKey,
        },
        nowMs: this.#clockMs,
        counters,
      });
    }

    this.#summariesByEntityId.clear();
    this.#entityIdByShortName.clear();
    this.#shortNameByEntityId.clear();
    this.#sortedSummariesCache = undefined;
    this.#linksByEntityId.clear();
    this.#linksArrayCache.clear();
    this.#commentsByEntityId.clear();
    this.#commentsArrayCache.clear();
    this.#explicitMentions.clear();
    this.#bodyMentionsByEntityId.clear();
    this.#commentMentionsById.clear();
    this.#activeMentionsCache.clear();
    this.#counterValue = 0;
  }

  #hydrateFromRuntime(): void {
    const readOpts = {
      viewerDid: ALICE_DID,
      viewerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
    };

    for (const nt of this.#runtime.scanProjectedRelation("names", readOpts)) {
      const shortName = typeof nt.record.shortName === "string"
        ? nt.record.shortName
        : "";
      const cap = nt.record.memberCap;
      if (shortName.length > 0 && isCapValue(cap)) {
        this.#entityIdByShortName.set(shortName, cap.handleId);
        this.#shortNameByEntityId.set(cap.handleId, shortName);
      }
    }

    for (
      const lt of this.#runtime.scanProjectedRelation("topicLinks", readOpts)
    ) {
      const id = typeof lt.record.id === "string"
        ? lt.record.id
        : lt.primaryKey;
      const entityId = typeof lt.record.topicEntityId === "string"
        ? lt.record.topicEntityId
        : "";
      const authorRaw = typeof lt.record.authorJson === "string"
        ? lt.record.authorJson
        : "";
      const addedBy = parseTopicAuthor(authorRaw) ?? {
        kind: "legacy",
        name: "Unknown",
        principalDid: "",
      };
      const removedAt = typeof lt.record.removedAt === "string" &&
          lt.record.removedAt.length > 0
        ? lt.record.removedAt
        : undefined;
      const link: TopicLink = {
        id,
        kind: typeof lt.record.kind === "string" ? lt.record.kind : "web",
        url: typeof lt.record.url === "string" ? lt.record.url : "",
        label: typeof lt.record.label === "string" ? lt.record.label : "",
        addedBy,
        addedAt: typeof lt.record.addedAt === "string" ? lt.record.addedAt : "",
        ...(removedAt !== undefined ? { removedAt } : {}),
      };
      const map = this.#linksByEntityId.get(entityId) ?? new Map();
      map.set(link.id, link);
      this.#linksByEntityId.set(entityId, map);
      this.#linkSeq += 1;
    }

    for (
      const ct of this.#runtime.scanProjectedRelation(
        "topicComments",
        readOpts,
      )
    ) {
      const id = typeof ct.record.id === "string"
        ? ct.record.id
        : ct.primaryKey;
      const entityId = typeof ct.record.topicEntityId === "string"
        ? ct.record.topicEntityId
        : "";
      const body = typeof ct.record.body === "string" ? ct.record.body : "";
      const authorRaw = typeof ct.record.authorJson === "string"
        ? ct.record.authorJson
        : "";
      const author = parseTopicAuthor(authorRaw) ?? {
        kind: "legacy",
        name: "Unknown",
        principalDid: "",
      };
      const editedAt = typeof ct.record.editedAt === "string" &&
          ct.record.editedAt.length > 0
        ? ct.record.editedAt
        : undefined;
      const removedAt = typeof ct.record.removedAt === "string" &&
          ct.record.removedAt.length > 0
        ? ct.record.removedAt
        : undefined;
      const comment: TopicComment = {
        id,
        body,
        author,
        createdAt: typeof ct.record.createdAt === "string"
          ? ct.record.createdAt
          : "",
        ...(editedAt !== undefined ? { editedAt } : {}),
        ...(removedAt !== undefined ? { removedAt } : {}),
      };
      const map = this.#commentsByEntityId.get(entityId) ?? new Map();
      map.set(comment.id, comment);
      this.#commentsByEntityId.set(entityId, map);
      this.#commentMentionsById.set(comment.id, extractTopMentions(body));
      this.#commentSeq += 1;
    }

    let maxNum = 0;
    for (const tt of this.#runtime.scanProjectedRelation("topics", readOpts)) {
      const entityId = tt.primaryKey;
      const numericId = typeof tt.record.numericId === "bigint"
        ? Number(tt.record.numericId)
        : typeof tt.record.numericId === "number"
        ? tt.record.numericId
        : 0;
      if (numericId > maxNum) maxNum = numericId;
      const shortName = (typeof tt.record.shortName === "string" &&
          tt.record.shortName.length > 0
        ? tt.record.shortName
        : undefined) ??
        this.#shortNameByEntityId.get(entityId) ??
        (numericId > 0 ? String(numericId) : undefined);
      if (shortName !== undefined) {
        this.#entityIdByShortName.set(shortName, entityId);
        this.#shortNameByEntityId.set(entityId, shortName);
      }

      const body = typeof tt.record.body === "string" ? tt.record.body : "";
      this.#bodyMentionsByEntityId.set(entityId, extractTopMentions(body));

      let activeComments = 0;
      for (const c of this.#commentsByEntityId.get(entityId)?.values() ?? []) {
        if (c.removedAt === undefined) activeComments += 1;
      }
      let activeLinks = 0;
      for (const l of this.#linksByEntityId.get(entityId)?.values() ?? []) {
        if (l.removedAt === undefined) activeLinks += 1;
      }

      const titleUpdatedBy = typeof tt.record.titleUpdatedByJson === "string"
        ? parseTopicAuthor(tt.record.titleUpdatedByJson)
        : undefined;
      const titleUpdatedAt = typeof tt.record.titleUpdatedAt === "string" &&
          tt.record.titleUpdatedAt.length > 0
        ? tt.record.titleUpdatedAt
        : undefined;
      const bodyUpdatedBy = typeof tt.record.bodyUpdatedByJson === "string"
        ? parseTopicAuthor(tt.record.bodyUpdatedByJson)
        : undefined;
      const bodyUpdatedAt = typeof tt.record.bodyUpdatedAt === "string" &&
          tt.record.bodyUpdatedAt.length > 0
        ? tt.record.bodyUpdatedAt
        : undefined;
      const lastActivityAt = typeof tt.record.lastActivityAt === "string"
        ? tt.record.lastActivityAt
        : "";
      const lastActivitySeq = typeof tt.record.lastActivitySeq === "bigint"
        ? tt.record.lastActivitySeq
        : computeActivitySeq(lastActivityAt, numericId);

      this.#summariesByEntityId.set(entityId, {
        entityId,
        ...(shortName !== undefined ? { shortName } : {}),
        numericId,
        title: typeof tt.record.title === "string" ? tt.record.title : "",
        body,
        authorKind: toAuthorKind(
          typeof tt.record.authorKind === "string" ? tt.record.authorKind : "",
        ),
        authorName: typeof tt.record.authorName === "string"
          ? tt.record.authorName
          : "",
        authorDid: typeof tt.record.authorDid === "string"
          ? tt.record.authorDid
          : "",
        createdAt: typeof tt.record.createdAt === "string"
          ? tt.record.createdAt
          : "",
        lastActivityAt,
        lastActivitySeq,
        commentCount: activeComments,
        linkCount: activeLinks,
        confidentiality: toConfidentiality(
          typeof tt.record.confidentiality === "string"
            ? tt.record.confidentiality
            : "public",
        ),
        archived: tt.record.archived === true,
        ...(titleUpdatedBy !== undefined && titleUpdatedAt !== undefined
          ? { titleUpdatedBy, titleUpdatedAt }
          : {}),
        ...(bodyUpdatedBy !== undefined && bodyUpdatedAt !== undefined
          ? { bodyUpdatedBy, bodyUpdatedAt }
          : {}),
      });
    }

    for (
      const xt of this.#runtime.scanProjectedRelation("crossrefs", readOpts)
    ) {
      const payload = typeof xt.record.payload === "string"
        ? xt.record.payload
        : "";
      const parsed = parseCrossrefPayload(payload);
      if (parsed !== undefined && parsed.kind === "explicit-mention") {
        const set = this.#explicitMentions.get(parsed.sourceEntityId) ??
          new Set();
        set.add(parsed.targetEntityId);
        this.#explicitMentions.set(parsed.sourceEntityId, set);
      }
    }

    const counterProj = this.#runtime.getProjectedTuple(
      "counters",
      NAMES_COUNTER_KEY,
      readOpts,
    );
    const seqVal = counterProj?.record.seqValue;
    this.#counterValue = typeof seqVal === "bigint"
      ? Number(seqVal)
      : typeof seqVal === "number"
      ? seqVal
      : maxNum;
    this.#sortedSummariesCache = undefined;
  }

  #seedInitialTopics(): void {
    const seeds: readonly {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly confidentiality: "public" | "team-eng";
    }[] = [
      {
        actorDid: ALICE_DID,
        title: "RFC: Compiled Relational Runtime for Common Fabric",
        body: [
          "Track compiler lowering, binary tuple storage, and incremental views.",
          "",
          "- See @top/7 for audited §8.17 backlinks.",
          "- Related UI surface rules in @top/5.",
        ].join("\n"),
        confidentiality: "public",
      },
      {
        actorDid: BOB_DID,
        title: "Lunch Poll: Three-Color Voting & Keyed Tuple Recast",
        body:
          "Green / yellow / red votes keyed per (profile, option) with timezone day rollover.",
        confidentiality: "public",
      },
      {
        actorDid: ALICE_DID,
        title: "FabriChat: Verified Group Rooms & Same-Name Disambiguation",
        body: "Covers #fabrichat-general, TeamEng group rooms, and 1:1 DMs.",
        confidentiality: "public",
      },
      {
        actorDid: ALICE_DID,
        title: "CFC §8.17 Confidentiality Lattice & Cleared Strata Audit",
        body:
          "TeamEng design memo referencing @top/7 and cross-space capabilities.",
        confidentiality: "team-eng",
      },
      {
        actorDid: CHARLIE_DID,
        title: "cf-* Lit Design Tokens & Editorial Light Theme",
        body:
          "Tokens shared across ProfileHome, Topics, Lunch Poll, and FabriChat.",
        confidentiality: "public",
      },
      {
        actorDid: BOB_DID,
        title: "ProfileHome: Owner-Protected Writes & ShareInbox",
        body:
          "Validates profileFace writer-principal integrity and per-user inbox isolation.",
        confidentiality: "public",
      },
      {
        actorDid: ALICE_DID,
        title: "Target: Cross-Space Backlinks & Audited Skip Demo",
        body:
          "Target topic referenced by @top/1 (public), @top/4 (TeamEng), and Alice's private note.",
        confidentiality: "public",
      },
    ];

    const createdSeeds: TopicRecord[] = [];
    for (const seed of seeds) {
      createdSeeds.push(
        this.submitTopic({
          actorDid: seed.actorDid,
          title: seed.title,
          body: seed.body,
          confidentiality: seed.confidentiality,
        }),
      );
    }

    // Resolve forward @top/N prose mentions on earlier seeded topics once all
    // 7 seeded topics exist in userland NamesMap.
    for (const rec of createdSeeds) {
      const mentions = this.#bodyMentionsByEntityId.get(rec.entityId) ?? [];
      for (const rawTarget of mentions) {
        const targetEntityId = this.resolveTopicEntityId(rawTarget);
        if (targetEntityId === undefined || targetEntityId === rec.entityId) {
          continue;
        }
        const confId = rec.confidentiality === "team-eng"
          ? TEAM_ENG_CONF
          : PUBLIC_CONF;
        this.#runtime.dispatchHandler("mentionTopic", {
          callerDid: rec.author.principalDid,
          callerClearanceAtoms: this.#clearanceAtomsFor(
            rec.author.principalDid,
            confId === TEAM_ENG_CONF,
          ),
          args: {
            sourceCap: makeEntityCapRef({
              spaceDid: this.#runtime.spaceDid,
              entityId: rec.entityId,
              right: "read",
              linkConfId: confId,
            }),
            targetCap: makeEntityCapRef({
              spaceDid: this.#runtime.spaceDid,
              entityId: targetEntityId,
              right: "read",
              linkConfId: PUBLIC_CONF,
            }),
            stmtKind: "prose-mention",
            sourceTopicId: rec.id,
            sourceTitle: rec.title,
            targetTopicId: this.#displayIdOf(targetEntityId, rawTarget),
            confidentiality: rec.confidentiality,
            excerpt: rec.body.slice(0, 120),
          },
          nowMs: this.#clockMs,
        });
      }
    }

    this.addLink({
      actorDid: ALICE_DID,
      topicId: "top/1",
      kind: "pr",
      url: "https://github.com/commonfabric/labs/pull/101",
      label: "PR #101: Compiled Runtime Architecture",
    });
    this.addComment({
      actorDid: BOB_DID,
      topicId: "top/1",
      body: "Confirmed keyed tuple writes stay O(1) at N=10,000 in @top/2!",
    });

    const top7EntityId = this.resolveTopicEntityId("top/7")!;
    const aliceDraftEntityId = deriveDeterministicEntityId(
      this.#runtime.spaceDid,
      "topic:alice-private-draft",
      0,
    );
    this.#runtime.dispatchHandler("mentionTopic", {
      callerDid: ALICE_DID,
      callerClearanceAtoms: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      args: {
        sourceCap: makeEntityCapRef({
          spaceDid: this.#runtime.spaceDid,
          entityId: aliceDraftEntityId,
          right: "read",
          linkConfId: PRIVATE_NOTE_CONF,
        }),
        targetCap: makeEntityCapRef({
          spaceDid: this.#runtime.spaceDid,
          entityId: top7EntityId,
          right: "read",
          linkConfId: PUBLIC_CONF,
        }),
        stmtKind: "private-note",
        sourceTopicId: aliceDraftEntityId,
        sourceTitle: "Alice's Private Security Audit Draft",
        targetTopicId: "top/7",
        confidentiality: "private",
        excerpt: "Private review checklist targeting @top/7 before release.",
      },
      nowMs: this.#clockMs,
    });
  }

  //
  // Static members
  //

  /** Compiles `topics.tsx` and `topic-detail.tsx` into a live workspace. */
  static async create(options?: {
    readonly profiles?: CompiledProfileWorkspace;
    readonly spaceDid?: string;
    readonly dbPath?: string;
    readonly seedDefault?: boolean;
  }): Promise<CompiledTopicsWorkspace> {
    const boardBundle = compilePatternSource({
      file: "patterns/topics.tsx",
      sourceText: TOPICS_PATTERN_SOURCE,
      patternName: "Topics",
    });
    const detailBundle = compilePatternSource({
      file: "patterns/topic-detail.tsx",
      sourceText: TOPIC_DETAIL_PATTERN_SOURCE,
      patternName: "Topic",
    });
    const runtime = await PlanBundleRuntime.create({
      bundle: boardBundle,
      spaceDid: options?.spaceDid ?? "did:key:space:topics",
      dbPath: options?.dbPath ?? ":memory:",
      confidentialityAtomsById: {
        [TEAM_ENG_CONF]: [TEAM_ENG_ATOM],
        [PRIVATE_NOTE_CONF]: [TEAM_ENG_ATOM, OWNER_PRIVATE_ATOM],
      },
    });
    return new CompiledTopicsWorkspace({
      runtime,
      detailBundle,
      profiles: options?.profiles,
      seedDefault: options?.seedDefault ?? true,
    });
  }
}
