#!/usr/bin/env -S deno run --allow-run=gh --allow-env --allow-read
/**
 * Watershed (Compiled Row Runtime v2) GitHub PR + Topics sync collector for the
 * Artifacts M1 Project Tracker (`patterns/apps/m1-tracker/main.tsx`).
 *
 * Uses your local `gh` CLI authentication (zero GitHub tokens ever touch Fabric
 * rows or the browser) and this checkout's `bin/cf` client:
 *   1. Reads `watchedPrs` from `<instance>/watchedPrs` via `bin/cf read`.
 *   2. Fetches open & recently merged M1/M0 PRs (`mathpirate` by default) plus
 *      watched cross-author/overlapping PRs via batched `gh api graphql`.
 *   3. Classifies CI check rollups, Cubic sign-off (handling HTML comment
 *      headers + follow-up clean summaries), and Astra review verdicts (opening
 *      verdict precedence, curly apostrophes, CI-is-green preservation).
 *   4. Publishes the snapshot to `<instance>/publishGitHubSnapshot` via
 *      `bin/cf call` with lexical-index nested record encoding.
 *   5. Optionally (`--sync-topics`) reads tracked Topics from Watershed's live
 *      Topics board and publishes them to `<instance>/publishTopicsSnapshot`.
 *
 * Usage:
 *   # Dry run (prints JSON payload, writes nothing)
 *   deno run --allow-run=gh --allow-env tasks/m1-tracker/sync-m1.ts --dry-run
 *
 *   # Sync into a Watershed M1Tracker instance
 *   deno run --allow-run --allow-env --allow-read tasks/m1-tracker/sync-m1.ts \
 *     --instance cf://watershed.saga-castor.ts.net/<space-did>/cfrow1:<hex> \
 *     --sync-topics
 */

import { fromFileUrl } from "@std/path/from-file-url";
import { boardFor, cf, row as rowAddressSchema } from "../topics/board.ts";
import { Session } from "../topics/session.ts";
import { discussion, Window } from "../topics/views.ts";

export type TrackId = "m0" | "s1" | "s2" | "s3" | "overlap";
export type PrState = "open" | "draft" | "merged" | "closed";
export type CheckRollup = "success" | "failure" | "pending" | "none";
export type AstraVerdict = "supports" | "holds" | "reviewed" | "none";

export interface WatchedPrItem {
  key: string;
  repo: string;
  number: number;
  track: TrackId;
}

export interface SnapshotPrPayload {
  astraSummary: string;
  astraUpdatedAt: string;
  astraUrl: string;
  astraVerdict: AstraVerdict;
  author: string;
  baseRefName: string;
  checkRollup: CheckRollup;
  checkTotal: number;
  createdAt: string;
  cubicLastReviewAt: string;
  cubicSignedOff: boolean;
  cubicUnresolvedThreads: number;
  failedChecks: string[];
  headRefName: string;
  isDraft: boolean;
  key: string;
  mergeable: string;
  mergedAt: string;
  number: number;
  pendingCheckCount: number;
  repo: string;
  reviewDecision: string;
  state: PrState;
  title: string;
  track: TrackId;
  updatedAt: string;
  url: string;
}

export interface TopicSnapshotPayload {
  author: string;
  bodySnippet: string;
  commentCount: number;
  lastActivityMs: number;
  number: number;
  title: string;
}

const DEFAULT_REPOS: readonly [string, string][] = [
  ["commonfabric", "cfs"],
  ["commonfabric", "labs"],
];

const DEFAULT_LOGIN = "mathpirate";
const LAUNCHER = fromFileUrl(new URL("../../bin/cf", import.meta.url));
const M1_M0_BRANCH_RE =
  /^(fable|opus|neon|carbon|hydrogen)\/(m1-s[123]-|m1-tracker|m0-|row-)/i;

// Session-note filters tightened so Astra reviews mentioning "CI is green"
// are never dropped.
const SESSION_NOTE_MARK = "<!-- session-note -->";
const REPLY_RE = /on Gideon's behalf|^\W*session note\b/i;
const REVIEW_HEADING_RE =
  /^\s*(#{2,4}\s|\*\*\s*(re-)?review\b|review by astra\b|final review\b)/i;
const OWN_NOTE_RE = new RegExp(
  [
    /^\s*`?[0-9a-f]{7,12}`?\b/.source,
    /\b(confirmed|valid|agreed|right)\b.{0,80}\b(fixed|answered|addressed)\b/
      .source,
    /\blane\s+\d+'s failure\b/.source,
    /\bhead\s+is\s+now\b/.source,
    /^\s*(brought|moved|rebased|merged|pushed|fixed|addressed|replied|updated|added)\b/
      .source,
  ].join("|"),
  "i",
);

const SUPPORTS_RE = new RegExp(
  [
    /\bi\s+support(ed)?\s+(merging|landing|the\s+merged\s+revision|the\s+change|this\s+change)\b/
      .source,
    /\band\s+support\s+the\s+change\b/.source,
    /\bsupport\s+(merging|landing)\b/.source,
    /\bi\s+recommend\s+merging\b/.source,
    /\bi'd\s+merge\b/.source,
    /\bi\s+would\s+merge\b/.source,
    /\bready\s+to\s+merge\b/.source,
    /\bapprove(d)?\s+merging\b/.source,
    /\blooks\s+good\s+to\s+merge\b/.source,
  ].join("|"),
  "i",
);

const HOLDS_RE = new RegExp(
  [
    /\bi\s+would\s+(still\s+)?hold\b/.source,
    /\bwould\s+(still\s+)?hold\b/.source,
    /^\s*hold\s+(?:[0-9a-f]{7,40}\b|for\b|merging\b|until\b)/i.source,
    /\bhold\s+merging\b/.source,
    /\brequest(ing)?\s+changes\b/.source,
    /\bdo\s+not\s+merge\b/.source,
  ].join("|"),
  "i",
);

const CUBIC_LOGINS = new Set(["cubic-dev-ai", "cubic-dev-ai[bot]"]);
const CUBIC_SIGNED_OFF_RE =
  /^(?:no\s+issues\s+found|all\s+reported\s+issues\s+were\s+addressed)\b/i;

const normalizeText = (raw: string): string =>
  raw
    .replace(/[\u2018\u2019]/g, "'")
    .replace(/[\u201C\u201D]/g, '"');

const stripMarkdownInline = (line: string): string =>
  line
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/[*_`]/g, "")
    .replace(/^#+\s*/, "")
    .trim();

export function inferTrackFromBranch(
  headRefName: string,
  fallback: TrackId = "overlap",
): TrackId {
  const lower = headRefName.toLowerCase();
  if (/m1-s1-|row-s1/.test(lower)) return "s1";
  if (/m1-s2-|row-s2/.test(lower)) return "s2";
  if (/m1-s3-|row-s3|row-github-store/.test(lower)) return "s3";
  if (/(^|\/)m0-|row-m0/.test(lower)) return "m0";
  return fallback;
}

const extractOpeningVerdictText = (body: string): string => {
  const withoutComments = body.replace(/<!--[\s\S]*?-->/g, "");
  const lines = withoutComments
    .split(/\r?\n/)
    .map((l) => stripMarkdownInline(normalizeText(l)))
    .filter((l) => l.length > 0);
  if (lines.length === 0) return "";
  const first = lines[0];
  if (
    lines.length > 1 &&
    first.length < 48 &&
    !SUPPORTS_RE.test(first) &&
    !HOLDS_RE.test(first)
  ) {
    return `${first} ${lines[1]}`;
  }
  return first;
};

export interface RawGraphQlComment {
  author?: { login?: string | null } | null;
  createdAt?: string | null;
  url?: string | null;
  body?: string | null;
}

export interface RawGraphQlReview extends RawGraphQlComment {
  state?: string | null;
}

export interface RawGraphQlReviewThread {
  isResolved?: boolean | null;
  comments?: { nodes?: (RawGraphQlComment | null)[] | null } | null;
}

export interface RawGraphQlCheckContext {
  __typename?: string;
  name?: string | null;
  context?: string | null;
  status?: string | null;
  conclusion?: string | null;
  state?: string | null;
}

export interface RawGraphQlPr {
  number: number;
  title: string;
  url: string;
  state: string;
  isDraft: boolean;
  createdAt: string;
  updatedAt: string;
  mergedAt?: string | null;
  headRefName: string;
  baseRefName: string;
  mergeable?: string | null;
  reviewDecision?: string | null;
  author?: { login?: string | null } | null;
  comments?: { nodes?: (RawGraphQlComment | null)[] | null } | null;
  reviews?: { nodes?: (RawGraphQlReview | null)[] | null } | null;
  reviewThreads?: { nodes?: (RawGraphQlReviewThread | null)[] | null } | null;
  commits?: {
    nodes?: ({
      commit?: {
        oid?: string | null;
        statusCheckRollup?: {
          state?: string | null;
          contexts?: {
            nodes?: (RawGraphQlCheckContext | null)[] | null;
          } | null;
        } | null;
      } | null;
    } | null)[] | null;
  } | null;
}

export const isSessionSelfNote = (body: string): boolean => {
  if (body.includes(SESSION_NOTE_MARK)) return true;
  const normalized = normalizeText(body);
  const opening = extractOpeningVerdictText(normalized);
  if (
    REVIEW_HEADING_RE.test(normalized) ||
    REVIEW_HEADING_RE.test(opening) ||
    SUPPORTS_RE.test(opening) ||
    HOLDS_RE.test(opening)
  ) {
    return false;
  }
  const head = normalized.slice(0, 200);
  if (REPLY_RE.test(head)) return true;
  if (OWN_NOTE_RE.test(head)) return true;
  if (/^\s*ci\s+(is|was|went|failed)\b/i.test(opening)) return true;
  return false;
};

export const classifyAstraFromNodes = (
  pr: RawGraphQlPr,
  login: string,
): {
  verdict: AstraVerdict;
  summary: string;
  updatedAt: string;
  url: string;
} => {
  const candidates: {
    createdAt: string;
    url: string;
    body: string;
    state?: string;
  }[] = [];

  for (const c of pr.comments?.nodes ?? []) {
    if (!c || c.author?.login !== login) continue;
    const body = (c.body ?? "").trim();
    if (!body || isSessionSelfNote(body)) continue;
    candidates.push({
      createdAt: c.createdAt ?? "",
      url: c.url ?? pr.url,
      body,
    });
  }
  for (const r of pr.reviews?.nodes ?? []) {
    if (!r || r.author?.login !== login) continue;
    const body = (r.body ?? "").trim();
    if (!body || isSessionSelfNote(body)) continue;
    candidates.push({
      createdAt: r.createdAt ?? "",
      url: r.url ?? pr.url,
      body,
      state: r.state ?? undefined,
    });
  }

  if (candidates.length === 0) {
    return { verdict: "none", summary: "", updatedAt: "", url: "" };
  }

  candidates.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  const latest = candidates[0];
  const normalizedBody = normalizeText(latest.body);
  const opening = extractOpeningVerdictText(normalizedBody);

  let verdict: AstraVerdict = "reviewed";
  if (latest.state === "CHANGES_REQUESTED" || HOLDS_RE.test(opening)) {
    verdict = "holds";
  } else if (latest.state === "APPROVED" || SUPPORTS_RE.test(opening)) {
    verdict = "supports";
  } else if (SUPPORTS_RE.test(normalizedBody)) {
    verdict = "supports";
  } else if (HOLDS_RE.test(normalizedBody)) {
    verdict = "holds";
  }

  const firstMeaningfulLine = latest.body
    .replace(/<!--[\s\S]*?-->/g, "")
    .split(/\r?\n/)
    .map((line) => stripMarkdownInline(line))
    .find((line) => line.length > 0) ?? "";
  const summary = firstMeaningfulLine.length > 180
    ? `${firstMeaningfulLine.slice(0, 179)}…`
    : firstMeaningfulLine;

  return {
    verdict,
    summary,
    updatedAt: latest.createdAt || "",
    url: latest.url || "",
  };
};

export const classifyCubicFromNodes = (
  pr: RawGraphQlPr,
): { signedOff: boolean; unresolvedThreads: number; lastReviewAt: string } => {
  let unresolvedThreads = 0;
  for (const thread of pr.reviewThreads?.nodes ?? []) {
    if (!thread || thread.isResolved) continue;
    const firstAuthor = thread.comments?.nodes?.[0]?.author?.login ?? "";
    if (CUBIC_LOGINS.has(firstAuthor)) {
      unresolvedThreads++;
    }
  }
  const cubicReviews = (pr.reviews?.nodes ?? [])
    .filter((r): r is RawGraphQlReview =>
      Boolean(r && r.author?.login && CUBIC_LOGINS.has(r.author.login))
    )
    .sort((a, b) => (b.createdAt ?? "").localeCompare(a.createdAt ?? ""));
  const latestReview = cubicReviews[0];
  const summaryFirstLine = latestReview
    ? (latestReview.body ?? "")
      .replace(/<!--[\s\S]*?-->/g, "")
      .split(/\r?\n/)
      .map((line) => stripMarkdownInline(line))
      .find((line) => line.length > 0) ?? ""
    : "";
  const signedOff = Boolean(
    latestReview &&
      unresolvedThreads === 0 &&
      CUBIC_SIGNED_OFF_RE.test(summaryFirstLine),
  );
  return {
    signedOff,
    unresolvedThreads,
    lastReviewAt: latestReview?.createdAt ?? "",
  };
};

export const classifyChecksFromNodes = (
  pr: RawGraphQlPr,
): {
  rollup: CheckRollup;
  total: number;
  failed: string[];
  pendingCount: number;
} => {
  const rollupNode = pr.commits?.nodes?.[0]?.commit?.statusCheckRollup;
  const contexts = (rollupNode?.contexts?.nodes ?? []).filter(
    (c): c is RawGraphQlCheckContext => Boolean(c),
  );

  const failed: string[] = [];
  let pendingCount = 0;
  for (const ctx of contexts) {
    if (ctx.__typename === "CheckRun" || ctx.name) {
      const name = ctx.name ?? "check";
      const status = (ctx.status ?? "").toUpperCase();
      const conclusion = (ctx.conclusion ?? "").toUpperCase();
      if (status !== "COMPLETED") {
        pendingCount++;
      } else if (
        [
          "FAILURE",
          "TIMED_OUT",
          "ACTION_REQUIRED",
          "STARTUP_FAILURE",
          "ERROR",
          "CANCELLED",
        ].includes(conclusion)
      ) {
        failed.push(name);
      }
    } else if (ctx.__typename === "StatusContext" || ctx.context) {
      const name = ctx.context ?? "status";
      const state = (ctx.state ?? "").toUpperCase();
      if (state === "PENDING" || state === "EXPECTED") {
        pendingCount++;
      } else if (state === "FAILURE" || state === "ERROR") {
        failed.push(name);
      }
    }
  }

  const rawState = (rollupNode?.state ?? "").toUpperCase();
  let rollup: CheckRollup = "none";
  if (failed.length > 0 || rawState === "FAILURE" || rawState === "ERROR") {
    rollup = "failure";
  } else if (
    pendingCount > 0 || rawState === "PENDING" || rawState === "EXPECTED"
  ) {
    rollup = "pending";
  } else if (rawState === "SUCCESS" || contexts.length > 0) {
    rollup = "success";
  }

  return { rollup, total: contexts.length, failed, pendingCount };
};

export const normalizePrNode = (
  repo: string,
  pr: RawGraphQlPr,
  login: string,
  trackOverride?: TrackId,
): SnapshotPrPayload => {
  const rawState = (pr.state ?? "OPEN").toUpperCase();
  const state: PrState = rawState === "MERGED"
    ? "merged"
    : rawState === "CLOSED"
    ? "closed"
    : pr.isDraft
    ? "draft"
    : "open";
  const checks = classifyChecksFromNodes(pr);
  const cubic = classifyCubicFromNodes(pr);
  const astra = classifyAstraFromNodes(pr, login);

  return {
    astraSummary: astra.summary,
    astraUpdatedAt: astra.updatedAt,
    astraUrl: astra.url,
    astraVerdict: astra.verdict,
    author: pr.author?.login ?? "unknown",
    baseRefName: pr.baseRefName,
    checkRollup: checks.rollup,
    checkTotal: checks.total,
    createdAt: pr.createdAt,
    cubicLastReviewAt: cubic.lastReviewAt,
    cubicSignedOff: cubic.signedOff,
    cubicUnresolvedThreads: cubic.unresolvedThreads,
    failedChecks: checks.failed,
    headRefName: pr.headRefName,
    isDraft: Boolean(pr.isDraft),
    key: `${repo}#${pr.number}`,
    mergeable: pr.mergeable ?? "UNKNOWN",
    mergedAt: pr.mergedAt ?? "",
    number: pr.number,
    pendingCheckCount: checks.pendingCount,
    repo,
    reviewDecision: pr.reviewDecision ?? "",
    state,
    title: pr.title,
    track: trackOverride ?? inferTrackFromBranch(pr.headRefName, "overlap"),
    updatedAt: pr.updatedAt,
    url: pr.url,
  };
};

/**
 * Encodes a nested record object using zero-based string indices sorted
 * lexically by key name, matching `commonfabric_core_client::values::input`.
 */
export function encodeLexicalRecord(
  record: Record<string, unknown>,
): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  const keys = Object.keys(record).sort();
  for (let i = 0; i < keys.length; i++) {
    const val = record[keys[i]];
    if (Array.isArray(val)) {
      out[String(i)] = val.map((item) =>
        item !== null && typeof item === "object" && !Array.isArray(item)
          ? encodeLexicalRecord(item as Record<string, unknown>)
          : item
      );
    } else if (val !== null && typeof val === "object") {
      out[String(i)] = encodeLexicalRecord(val as Record<string, unknown>);
    } else {
      out[String(i)] = val;
    }
  }
  return out;
}

export function encodePublishGitHubSnapshotArgs(
  generatedAt: string,
  source: string,
  pullRequests: SnapshotPrPayload[],
): {
  generatedAt: string;
  source: string;
  pullRequests: Record<string, unknown>[];
} {
  return {
    generatedAt,
    source,
    pullRequests: pullRequests.map((pr) =>
      encodeLexicalRecord(pr as unknown as Record<string, unknown>)
    ),
  };
}

export function encodePublishTopicsSnapshotArgs(
  revision: number,
  topics: TopicSnapshotPayload[],
): { revision: number; topics: Record<string, unknown>[] } {
  return {
    revision,
    topics: topics.map((t) =>
      encodeLexicalRecord(t as unknown as Record<string, unknown>)
    ),
  };
}

const PR_DETAIL_FIELDS = `
  number
  title
  url
  state
  isDraft
  createdAt
  updatedAt
  mergedAt
  headRefName
  baseRefName
  mergeable
  reviewDecision
  author { login }
  comments(last: 30) {
    nodes { author { login } createdAt url body }
  }
  reviews(last: 20) {
    nodes { author { login } createdAt url body state }
  }
  reviewThreads(last: 100) {
    nodes {
      isResolved
      comments(first: 1) {
        nodes { author { login } }
      }
    }
  }
  commits(last: 1) {
    nodes {
      commit {
        oid
        statusCheckRollup {
          state
          contexts(first: 100) {
            nodes {
              __typename
              ... on CheckRun { name status conclusion }
              ... on StatusContext { context state }
            }
          }
        }
      }
    }
  }
`;

async function runCmd(
  cmd: string,
  args: string[],
  env?: Record<string, string>,
): Promise<string> {
  const proc = new Deno.Command(cmd, {
    args,
    env,
    stdin: "null",
    stdout: "piped",
    stderr: "piped",
  });
  const out = await proc.output();
  if (!out.success) {
    const errText = new TextDecoder().decode(out.stderr).trim() ||
      new TextDecoder().decode(out.stdout).trim();
    throw new Error(`${cmd} ${args.join(" ")} failed: ${errText}`);
  }
  return new TextDecoder().decode(out.stdout);
}

async function fetchRepoPullRequests(
  owner: string,
  name: string,
  numbers: number[],
): Promise<RawGraphQlPr[]> {
  if (numbers.length === 0) return [];
  const aliases = numbers
    .map((n, i) => `pr${i}: pullRequest(number: ${n}) { ${PR_DETAIL_FIELDS} }`)
    .join("\n");
  const query =
    `query { repository(owner: "${owner}", name: "${name}") { ${aliases} } }`;
  const raw = await runCmd("gh", ["api", "graphql", "-f", `query=${query}`]);
  const parsed = JSON.parse(raw) as {
    data?: { repository?: Record<string, RawGraphQlPr | null> };
  };
  const repoObj = parsed.data?.repository ?? {};
  return Object.values(repoObj).filter((p): p is RawGraphQlPr => Boolean(p));
}

async function listM1PullNumbers(
  owner: string,
  name: string,
  login: string,
  includeMergedDays: number,
): Promise<number[]> {
  const repo = `${owner}/${name}`;
  const openRaw = await runCmd("gh", [
    "pr",
    "list",
    "--repo",
    repo,
    "--author",
    login,
    "--state",
    "open",
    "--limit",
    "60",
    "--json",
    "number,headRefName",
  ]);
  const openList = JSON.parse(openRaw) as {
    number: number;
    headRefName: string;
  }[];

  const mergedRaw = await runCmd("gh", [
    "pr",
    "list",
    "--repo",
    repo,
    "--author",
    login,
    "--state",
    "merged",
    "--limit",
    "40",
    "--json",
    "number,headRefName,mergedAt",
  ]);
  const mergedList = JSON.parse(mergedRaw) as {
    number: number;
    headRefName: string;
    mergedAt?: string;
  }[];

  const cutoffMs = Date.now() - includeMergedDays * 86_400_000;
  const nums = new Set<number>();
  for (const pr of openList) {
    if (M1_M0_BRANCH_RE.test(pr.headRefName)) nums.add(pr.number);
  }
  for (const pr of mergedList) {
    if (!M1_M0_BRANCH_RE.test(pr.headRefName)) continue;
    const mergedMs = pr.mergedAt ? Date.parse(pr.mergedAt) : 0;
    if (!mergedMs || mergedMs >= cutoffMs) nums.add(pr.number);
  }
  return [...nums];
}

const TRACK_ENUM_BY_ORDINAL: readonly TrackId[] = [
  "m0",
  "overlap",
  "s1",
  "s2",
  "s3",
];

function decodeTrackValue(raw: unknown): TrackId {
  if (typeof raw === "number" && Number.isInteger(raw)) {
    return TRACK_ENUM_BY_ORDINAL[raw] ?? "overlap";
  }
  const s = String(raw ?? "");
  if (s === "m0" || s === "s1" || s === "s2" || s === "s3" || s === "overlap") {
    return s;
  }
  return "overlap";
}

function cfEnvForInstance(
  instance: string,
  keyFile?: string,
): Record<string, string> {
  const env: Record<string, string> = {};
  if (keyFile) env.CF_KEY_FILE = keyFile;
  if (!Deno.env.get("CF_SERVER")) {
    const host = new URL(instance).host;
    env.CF_SERVER = (/^(localhost|127\.0\.0\.1|\[::1\])(:|$)/.test(host)
      ? "ws://"
      : "wss://") + host;
  }
  return env;
}

/**
 * Extracts the single projected field value from a `bin/cf read` Window reply
 * (used for scalar exports like `revision` and singleton derived-array exports
 * like `watchedPrs` and `topicRollups`).
 */
export function extractWindowSingletonValue(reply: unknown): unknown {
  const rows = new Window().apply(reply);
  if (rows.length === 0) return undefined;
  const values = Object.values(rows[0]);
  return values.length === 1 ? values[0] : rows[0];
}

/**
 * Decodes a `bin/cf read` Window reply into plain record objects, supporting
 * both singleton derived-array exports (`fields: { "<id>": [record, ...] }`)
 * and multi-row view exports.
 */
export function extractWindowRecordArray(
  reply: unknown,
): Record<string, unknown>[] {
  const rows = new Window().apply(reply);
  if (rows.length === 0) return [];
  if (rows.length === 1) {
    const values = Object.values(rows[0]);
    if (values.length === 1 && Array.isArray(values[0])) {
      return values[0].filter(
        (item): item is Record<string, unknown> =>
          item !== null && typeof item === "object" && !Array.isArray(item),
      );
    }
  }
  return rows;
}

async function readInstanceRows(
  instance: string,
  view: string,
  env: Record<string, string>,
): Promise<Record<string, unknown>[]> {
  const raw = await runCmd(LAUNCHER, ["read", `${instance}/${view}`], env);
  return extractWindowRecordArray(JSON.parse(raw));
}

async function syncTopicsFromWatershed(
  instance: string,
  env: Record<string, string>,
  keyFile?: string,
  dryRun = false,
): Promise<void> {
  const trackedNumbers = new Set<number>();
  try {
    const rollupRows = await readInstanceRows(instance, "topicRollups", env);
    for (const r of rollupRows) {
      const num = Number(r["number"] ?? r["7"] ?? 0);
      if (Number.isSafeInteger(num) && num > 0) trackedNumbers.add(num);
    }
  } catch (err) {
    console.error(
      `Warning: could not read topicRollups from instance (using default tracked topics): ${err}`,
    );
  }
  if (trackedNumbers.size === 0) {
    for (const n of [4271, 4554, 4480, 4616]) trackedNumbers.add(n);
  }

  const board = await boardFor(keyFile);
  const revision = Number(
    extractWindowSingletonValue(
      await cf(board, "read", `${board.address}/revision`),
    ) ?? 0,
  );

  const payloads: TopicSnapshotPayload[] = [];
  const session = new Session(board);
  try {
    for (const num of [...trackedNumbers].sort((a, b) => a - b)) {
      try {
        const t = await discussion(session, String(num));
        const cleanBody = t.body.replace(/\s+/g, " ").trim();
        payloads.push({
          author: t.createdBy,
          bodySnippet: cleanBody.length > 220
            ? `${cleanBody.slice(0, 219)}…`
            : cleanBody,
          commentCount: t.comments.length,
          lastActivityMs: t.lastActivityAt,
          number: num,
          title: t.title,
        });
      } catch (err) {
        console.error(
          `Warning: could not fetch Watershed Topic top/${num}: ${err}`,
        );
      }
    }
  } finally {
    await session[Symbol.asyncDispose]();
  }

  const encoded = encodePublishTopicsSnapshotArgs(revision, payloads);
  if (dryRun) {
    console.log(JSON.stringify({ publishTopicsSnapshot: encoded }, null, 2));
    return;
  }
  await runCmd(
    LAUNCHER,
    ["call", `${instance}/publishTopicsSnapshot`, JSON.stringify(encoded)],
    env,
  );
  console.error(
    `Published ${payloads.length} Watershed Topics at rev ${revision}.`,
  );
}

if (import.meta.main) {
  const args = Deno.args;
  const getArg = (flag: string): string | undefined => {
    const idx = args.indexOf(flag);
    return idx >= 0 && idx + 1 < args.length ? args[idx + 1] : undefined;
  };
  const dryRun = args.includes("--dry-run");
  const syncTopics = args.includes("--sync-topics");
  const login = getArg("--login") ?? DEFAULT_LOGIN;
  const mergedDays = Number(getArg("--merged-days") ?? "7");
  const instance = (getArg("--instance") ?? Deno.env.get("M1_TRACKER_INSTANCE"))
    ?.replace(/\/$/, "");
  const keyFile = getArg("--key") ?? Deno.env.get("CF_KEY_FILE");

  if (instance && !rowAddressSchema.safeParse(instance).success) {
    throw new Error(
      "--instance must be a full cf:// instance address (cf://<host>/<space-did>/cfrow1:<hex>).",
    );
  }

  const env = instance ? cfEnvForInstance(instance, keyFile) : {};
  const watchedByRepo = new Map<string, Map<number, TrackId>>();
  const addWatch = (repo: string, num: number, track: TrackId) => {
    let m = watchedByRepo.get(repo);
    if (!m) {
      m = new Map();
      watchedByRepo.set(repo, m);
    }
    m.set(num, track);
  };

  let loadedWatches = false;
  if (instance && !dryRun) {
    try {
      const rows = await readInstanceRows(instance, "watchedPrs", env);
      for (const w of rows) {
        const repo = String(w["repo"] ?? w["4"] ?? "");
        const num = Number(w["number"] ?? w["2"] ?? 0);
        const track = decodeTrackValue(w["track"] ?? w["5"]);
        if (repo && Number.isSafeInteger(num) && num > 0) {
          addWatch(repo, num, track);
        }
      }
      loadedWatches = true;
    } catch (err) {
      console.error(
        `Warning: could not read watchedPrs from instance (falling back to cfs#12852): ${err}`,
      );
    }
  }
  if (!loadedWatches) {
    addWatch("commonfabric/cfs", 12852, "overlap");
  }

  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--watch" && args[i + 1]) {
      const m = args[i + 1].match(/^([^#]+)#(\d+)$/);
      if (m) addWatch(m[1], Number(m[2]), "overlap");
    }
  }

  const allRepos = new Set<string>(
    DEFAULT_REPOS.map(([o, n]) => `${o}/${n}`),
  );
  for (const repo of watchedByRepo.keys()) allRepos.add(repo);

  const allPrs: SnapshotPrPayload[] = [];
  for (const repo of allRepos) {
    const [owner, name] = repo.split("/");
    if (!owner || !name) continue;
    const isDefaultRepo = DEFAULT_REPOS.some(
      ([o, n]) => o === owner && n === name,
    );
    const authoredNums = isDefaultRepo
      ? await listM1PullNumbers(owner, name, login, mergedDays)
      : [];
    const authoredSet = new Set(authoredNums);
    const extraMap = watchedByRepo.get(repo) ?? new Map<number, TrackId>();
    const combinedNums = [...new Set([...authoredNums, ...extraMap.keys()])];
    for (let i = 0; i < combinedNums.length; i += 25) {
      const chunk = combinedNums.slice(i, i + 25);
      const nodes = await fetchRepoPullRequests(owner, name, chunk);
      for (const node of nodes) {
        const trackOverride = authoredSet.has(node.number)
          ? undefined
          : extraMap.get(node.number);
        allPrs.push(normalizePrNode(repo, node, login, trackOverride));
      }
    }
  }

  const generatedAt = new Date().toISOString();
  const source = `tasks/m1-tracker/sync-m1.ts (${login})`;
  const encoded = encodePublishGitHubSnapshotArgs(generatedAt, source, allPrs);

  if (dryRun || !instance) {
    console.log(JSON.stringify(encoded, null, 2));
    if (!instance && !dryRun) {
      console.error(
        "Tip: pass --instance cf://<host>/<space-did>/cfrow1:<hex> to publish via bin/cf call.",
      );
    }
  } else {
    await runCmd(
      LAUNCHER,
      ["call", `${instance}/publishGitHubSnapshot`, JSON.stringify(encoded)],
      env,
    );
    console.error(`Published ${allPrs.length} GitHub PRs to ${instance}.`);
  }

  if (syncTopics && instance) {
    await syncTopicsFromWatershed(instance, env, keyFile, dryRun);
  }
}
