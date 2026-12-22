#!/usr/bin/env -S deno run --allow-run=gh --allow-env --allow-read
/**
 * Watershed (Compiled Row Runtime v2) GitHub PR + Topics sync collector for the
 * Artifacts M1 Project Tracker (`patterns/apps/m1-tracker/main.tsx`).
 *
 * Uses your local `gh` CLI authentication (zero GitHub tokens ever touch Fabric
 * rows or the browser) and this checkout's `bin/cf` client:
 *   1. Reads `watchedPrs` from `<instance>/watchedPrs` via `bin/cf read`
 *      (aborting on read failure rather than wiping watches).
 *   2. Filters all watched PRs against an operator-controlled repo allowlist
 *      (`commonfabric/cfs`, `commonfabric/labs`, extendable only via
 *      `--allow-repo owner/name` or `M1_ALLOWED_REPOS`).
 *   3. Fetches open & recently merged M1/M0 PRs (`mathpirate` by default) plus
 *      approved watched PRs via batched `gh api graphql` with GraphQL variables.
 *   4. Classifies CI check rollups, Cubic sign-off & truncated-thread detection
 *      (`cubicThreadsUnknown`), and Astra review verdicts (negation-first,
 *      head-freshness staleness, curly apostrophes, opening precedence).
 *   5. Publishes the snapshot to `<instance>/publishGitHubSnapshot` via
 *      `bin/cf call` with lexical-index nested record encoding.
 *   6. Optionally (`--sync-topics`) reads tracked Topics from Watershed's live
 *      Topics board and publishes them to `<instance>/publishTopicsSnapshot`
 *      atomically (aborting without publishing if any topic read fails).
 *
 * Usage:
 *   # Dry run (prints JSON payload + effective watches, writes nothing)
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
  astraCommitId: string;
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
  cubicThreadsUnknown: boolean;
  cubicUnresolvedThreads: number;
  failedChecks: string[];
  headCommittedAt: string;
  headRefName: string;
  headSha: string;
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

export const DEFAULT_REPOS: readonly [string, string][] = [
  ["commonfabric", "cfs"],
  ["commonfabric", "labs"],
];

export const DEFAULT_ALLOWED_REPOS: readonly string[] = [
  "commonfabric/cfs",
  "commonfabric/labs",
];

const REPO_SLUG_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

export function isValidRepoSlug(repo: string): boolean {
  return REPO_SLUG_RE.test(repo.trim());
}

export function buildAllowedRepos(
  cliAllowRepos: readonly string[] = [],
  envAllowRepos?: string,
): Set<string> {
  const allowed = new Set<string>(
    DEFAULT_ALLOWED_REPOS.map((r) => r.toLowerCase()),
  );
  const envParts = (envAllowRepos ?? "")
    .split(/[,\s]+/)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
  for (const raw of [...cliAllowRepos, ...envParts]) {
    const slug = raw.trim();
    if (!isValidRepoSlug(slug)) {
      throw new Error(
        `Invalid repository slug in allowlist (expected owner/name): "${raw}"`,
      );
    }
    allowed.add(slug.toLowerCase());
  }
  return allowed;
}

export function filterWatchedPrsByAllowlist(
  watches: readonly WatchedPrItem[],
  allowedRepos: ReadonlySet<string>,
): { allowed: WatchedPrItem[]; skipped: WatchedPrItem[] } {
  const allowed: WatchedPrItem[] = [];
  const skipped: WatchedPrItem[] = [];
  for (const w of watches) {
    const repo = w.repo.trim().toLowerCase();
    if (
      isValidRepoSlug(repo) &&
      allowedRepos.has(repo) &&
      Number.isSafeInteger(w.number) &&
      w.number > 0
    ) {
      allowed.push({ ...w, repo, key: `${repo}#${w.number}` });
    } else {
      skipped.push(w);
    }
  }
  return { allowed, skipped };
}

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
    /\bapproved\s+for\s+merge\b/.source,
    /\blgtm\b/.source,
    /\blooks\s+good\s+to\s+merge\b/.source,
  ].join("|"),
  "i",
);

const NEGATED_SUPPORTS_RE = new RegExp(
  [
    /\b(do\s+not|don't|cannot|can't|will\s+not|won't|would\s+not|wouldn't|never|no\s+longer)\s+(?:\S+\s+){0,2}((support|recommend|approve)\s+(merging|landing|this\s+pr|this\s+change|the\s+change|it)|merge)\b/
      .source,
    /\bi\s+(do\s+not|don't|cannot|can't|will\s+not|won't|would\s+not|wouldn't|no\s+longer)\s+(?:\S+\s+){0,2}(support|recommend|approve)\b/
      .source,
    /\bwithdraw(?:ing)?\s+(?:my\s+)?support\b/.source,
    /\b(doesn't|does\s+not|didn't|did\s+not)\s+(?:\S+\s+)?(look\s+good\s+to\s+merge|support\s+(merging|landing))\b/
      .source,
    /\b(not|isn't|aren't|no\s+longer)\s+([a-z'-]+\s+){0,3}(ready\s+to\s+merge|approved\s+for\s+merge|lgtm|good\s+to\s+merge|merge-ready)\b/
      .source,
  ].join("|"),
  "i",
);

const HOLDS_RE = new RegExp(
  [
    /\bi\s+would\s+(still\s+)?hold\b/.source,
    /\bwould\s+(still\s+)?hold\b/.source,
    /^\s*hold\s+(?:[0-9a-f]{7,40}\b|for\b|merging\b|until\b)/i.source,
    /\bhold\s+(?:for|merging|until)\b/.source,
    /\bblocking\s+finding\b/.source,
    /\bneeds\s+fixes?\s+before\s+merge\b/.source,
    /\bp[12]\s+finding\b/.source,
    /\brequest(ing)?\s+changes\b/.source,
    /\bdo\s+not\s+merge\b/.source,
  ].join("|"),
  "i",
);

const RESOLVED_HISTORICAL_CLAUSE_RE =
  /(?:^|[.\n!?])\s*(?:(?:the|all|both|my)\s+)?(?:previously|previous|earlier|prior)\b[^.\n!?]*?\b(?:resolved|fixed|addressed|cleared)\b/gi;
const HISTORICAL_SUPPORT_CLAUSE_RE =
  /(?:^|[.\n!?])[^.\n!?]*\b(?:previously|earlier|prior)\b[^.\n!?]*\b(?:support(?:ed)?|approv(?:ed|ing)|recommend(?:ed)?|lgtm)\b[^.\n!?]*/gi;
const RETRACTED_CHANGES_RE = /\bno\s+longer\s+request(?:ing)?\s+changes\b/gi;
const NEGATED_FINDINGS_RE =
  /\b(?:no|zero|without|resolved)\s+(?:remaining\s+|open\s+|new\s+)?(?:p[12]\s+findings?|blocking\s+findings?)\b/gi;

const stripSafeClauses = (text: string): string =>
  text
    .replace(RESOLVED_HISTORICAL_CLAUSE_RE, "")
    .replace(RETRACTED_CHANGES_RE, "")
    .replace(NEGATED_FINDINGS_RE, "");

const matchesHoldOrNegation = (text: string): boolean => {
  const cleaned = stripSafeClauses(text);
  return HOLDS_RE.test(cleaned) || NEGATED_SUPPORTS_RE.test(cleaned);
};

const matchesOpeningSupports = (opening: string): boolean =>
  SUPPORTS_RE.test(opening.replace(HISTORICAL_SUPPORT_CLAUSE_RE, ""));

const hasActiveHoldOrNegation = (body: string): boolean =>
  body
    .replace(/<!--[\s\S]*?-->/g, "")
    .split(/\r?\n/)
    .some((rawLine) => {
      const line = stripMarkdownInline(rawLine);
      return line.length > 0 && matchesHoldOrNegation(line);
    });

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

export function sameCommitSha(aSha: string, bSha: string): boolean {
  const a = aSha.trim().toLowerCase();
  const b = bSha.trim().toLowerCase();
  if (a === "" || b === "") return false;
  if (a === b) return true;
  if (a.length !== b.length && a.length >= 7 && b.length >= 7) {
    return a.startsWith(b) || b.startsWith(a);
  }
  return false;
}

export function isAstraStaleForHead(
  verdict: AstraVerdict,
  updatedAt: string,
  commitId: string,
  headSha: string,
  headCommittedAt: string,
): boolean {
  if (verdict !== "supports") return false;
  if (headSha.trim() === "") return true;
  if (commitId.trim() !== "") {
    if (!sameCommitSha(commitId, headSha)) return true;
    return updatedAt !== "" && headCommittedAt !== "" &&
      updatedAt < headCommittedAt;
  }
  if (updatedAt === "" || headCommittedAt === "") return true;
  return updatedAt < headCommittedAt;
}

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
    !first.endsWith(".") &&
    !lines[1].startsWith(">") &&
    !SUPPORTS_RE.test(first) &&
    !matchesHoldOrNegation(first)
  ) {
    return `${first}\n${lines[1]}`;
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
  commit?: { oid?: string | null } | null;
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
  reviewThreads?: {
    totalCount?: number | null;
    pageInfo?: {
      hasNextPage?: boolean | null;
      hasPreviousPage?: boolean | null;
    } | null;
    nodes?: (RawGraphQlReviewThread | null)[] | null;
  } | null;
  commits?: {
    nodes?: ({
      commit?: {
        oid?: string | null;
        committedDate?: string | null;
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
  if (body.toLowerCase().includes(SESSION_NOTE_MARK)) return true;
  const stripped = body.replace(/<!--[\s\S]*?-->/g, "").trim();
  if (stripped === "") return true;
  const normalized = normalizeText(stripped);
  const opening = extractOpeningVerdictText(normalized);
  if (
    REVIEW_HEADING_RE.test(normalized) ||
    REVIEW_HEADING_RE.test(opening) ||
    SUPPORTS_RE.test(opening) ||
    matchesHoldOrNegation(opening)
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
  commitId: string;
} => {
  const candidates: {
    createdAt: string;
    url: string;
    body: string;
    state?: string;
    commitId: string;
  }[] = [];

  for (const c of pr.comments?.nodes ?? []) {
    if (!c || c.author?.login !== login) continue;
    const body = (c.body ?? "").trim();
    if (!body || isSessionSelfNote(body)) continue;
    candidates.push({
      createdAt: c.createdAt ?? "",
      url: c.url ?? pr.url,
      body,
      commitId: "",
    });
  }
  for (const r of pr.reviews?.nodes ?? []) {
    if (!r || r.author?.login !== login) continue;
    const body = (r.body ?? "").trim();
    const state = r.state ?? undefined;
    if (body === "") {
      if (
        state !== "APPROVED" &&
        state !== "CHANGES_REQUESTED" &&
        state !== "DISMISSED"
      ) continue;
    } else if (isSessionSelfNote(body)) {
      continue;
    }
    candidates.push({
      createdAt: r.createdAt ?? "",
      url: r.url ?? pr.url,
      body,
      state,
      commitId: r.commit?.oid ?? "",
    });
  }

  if (candidates.length === 0) {
    return {
      verdict: "none",
      summary: "",
      updatedAt: "",
      url: "",
      commitId: "",
    };
  }

  candidates.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  const latest = candidates[0];
  const normalizedBody = normalizeText(latest.body);
  const opening = extractOpeningVerdictText(normalizedBody);

  let verdict: AstraVerdict = "reviewed";
  if (latest.state === "DISMISSED") {
    verdict = "reviewed";
  } else if (
    latest.state === "CHANGES_REQUESTED" ||
    hasActiveHoldOrNegation(normalizedBody)
  ) {
    verdict = "holds";
  } else if (matchesOpeningSupports(opening)) {
    verdict = "supports";
  } else if (latest.state === "APPROVED") {
    verdict = "supports";
  }

  const firstMeaningfulLine = latest.body
    .replace(/<!--[\s\S]*?-->/g, "")
    .split(/\r?\n/)
    .map((line) => stripMarkdownInline(line))
    .find((line) => line.length > 0) ?? "";
  const fallbackSummary = verdict === "holds"
    ? `Changes requested by ${login}`
    : verdict === "supports"
    ? `Approved by ${login}`
    : "";
  const summaryBase = firstMeaningfulLine || fallbackSummary;
  const summary = summaryBase.length > 180
    ? `${summaryBase.slice(0, 179)}…`
    : summaryBase;

  return {
    verdict,
    summary,
    updatedAt: latest.createdAt || "",
    url: latest.url || "",
    commitId: latest.commitId,
  };
};

export const classifyCubicFromNodes = (
  pr: RawGraphQlPr,
): {
  signedOff: boolean;
  unresolvedThreads: number;
  threadsUnknown: boolean;
  lastReviewAt: string;
} => {
  const threadConn = pr.reviewThreads;
  const rawNodes = threadConn?.nodes;
  const hasNodesArray = Array.isArray(rawNodes);
  const nodes = hasNodesArray ? rawNodes : [];
  const truncatedByPage = Boolean(threadConn?.pageInfo?.hasNextPage) ||
    Boolean(threadConn?.pageInfo?.hasPreviousPage);
  const truncatedByCount = typeof threadConn?.totalCount === "number" &&
    threadConn.totalCount > nodes.length;
  const threadsUnknown = !hasNodesArray || truncatedByPage || truncatedByCount;

  let unresolvedThreads = 0;
  for (const thread of nodes) {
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
    !threadsUnknown &&
      latestReview &&
      unresolvedThreads === 0 &&
      CUBIC_SIGNED_OFF_RE.test(summaryFirstLine),
  );
  return {
    signedOff,
    unresolvedThreads,
    threadsUnknown,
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
  const headCommit = pr.commits?.nodes?.[0]?.commit;
  const headSha = headCommit?.oid ?? "";
  const headCommittedAt = headCommit?.committedDate ?? "";
  const checks = classifyChecksFromNodes(pr);
  const cubic = classifyCubicFromNodes(pr);
  const astra = classifyAstraFromNodes(pr, login);
  const astraStale = isAstraStaleForHead(
    astra.verdict,
    astra.updatedAt,
    astra.commitId,
    headSha,
    headCommittedAt,
  );
  const astraVerdict: AstraVerdict = astraStale ? "reviewed" : astra.verdict;

  return {
    astraCommitId: astra.commitId,
    astraSummary: astra.summary,
    astraUpdatedAt: astra.updatedAt,
    astraUrl: astra.url,
    astraVerdict,
    author: pr.author?.login ?? "unknown",
    baseRefName: pr.baseRefName,
    checkRollup: checks.rollup,
    checkTotal: checks.total,
    createdAt: pr.createdAt,
    cubicLastReviewAt: cubic.lastReviewAt,
    cubicSignedOff: cubic.signedOff,
    cubicThreadsUnknown: cubic.threadsUnknown,
    cubicUnresolvedThreads: cubic.unresolvedThreads,
    failedChecks: checks.failed,
    headCommittedAt,
    headRefName: pr.headRefName,
    headSha,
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
    nodes { author { login } createdAt url body state commit { oid } }
  }
  reviewThreads(last: 100) {
    totalCount
    pageInfo { hasNextPage hasPreviousPage }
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
        committedDate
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

export function buildRepoPullRequestsGraphQlQuery(
  numbers: readonly number[],
): string {
  for (const n of numbers) {
    if (!Number.isSafeInteger(n) || n <= 0) {
      throw new Error(`Invalid PR number: ${n}`);
    }
  }
  const aliases = numbers
    .map((n, i) => `pr${i}: pullRequest(number: ${n}) { ${PR_DETAIL_FIELDS} }`)
    .join("\n");
  return `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${aliases} } }`;
}

async function fetchRepoPullRequests(
  owner: string,
  name: string,
  numbers: number[],
): Promise<RawGraphQlPr[]> {
  if (numbers.length === 0) return [];
  if (!isValidRepoSlug(`${owner}/${name}`)) {
    throw new Error(`Invalid repository slug: ${owner}/${name}`);
  }
  const query = buildRepoPullRequestsGraphQlQuery(numbers);
  const raw = await runCmd("gh", [
    "api",
    "graphql",
    "-f",
    `owner=${owner}`,
    "-f",
    `name=${name}`,
    "-f",
    `query=${query}`,
  ]);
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

export interface GitHubSyncOptions {
  instance?: string;
  login: string;
  mergedDays: number;
  dryRun: boolean;
  cliWatches: readonly WatchedPrItem[];
  allowedRepos: ReadonlySet<string>;
  defaultRepos?: readonly [string, string][];
  nowIso?: string;
}

export interface GitHubSyncDeps {
  readWatchedPrs: (instance: string) => Promise<Record<string, unknown>[]>;
  listAuthoredPrNumbers: (
    owner: string,
    name: string,
    login: string,
    includeMergedDays: number,
  ) => Promise<number[]>;
  fetchRepoPullRequests: (
    owner: string,
    name: string,
    numbers: number[],
  ) => Promise<RawGraphQlPr[]>;
  publishSnapshot: (
    instance: string,
    args: ReturnType<typeof encodePublishGitHubSnapshotArgs>,
  ) => Promise<void>;
  warn?: (msg: string) => void;
}

export async function runGitHubSync(
  opts: GitHubSyncOptions,
  deps: GitHubSyncDeps,
): Promise<{
  effectiveWatches: WatchedPrItem[];
  skippedWatches: WatchedPrItem[];
  encoded: ReturnType<typeof encodePublishGitHubSnapshotArgs>;
  published: boolean;
}> {
  const warn = deps.warn ?? ((msg: string) => console.error(msg));
  const rawWatches: WatchedPrItem[] = [];

  if (opts.instance) {
    // Abort on read failure instead of silently falling back to a hardcoded watch.
    const rows = await deps.readWatchedPrs(opts.instance);
    for (const w of rows) {
      const repo = String(w["repo"] ?? w["4"] ?? "").trim();
      const num = Number(w["number"] ?? w["2"] ?? 0);
      const track = decodeTrackValue(w["track"] ?? w["5"]);
      if (repo !== "" && Number.isSafeInteger(num) && num > 0) {
        rawWatches.push({ key: `${repo}#${num}`, repo, number: num, track });
      }
    }
    if (rawWatches.length === 0) {
      rawWatches.push({
        key: "commonfabric/cfs#12852",
        repo: "commonfabric/cfs",
        number: 12852,
        track: "overlap",
      });
    }
  } else {
    rawWatches.push({
      key: "commonfabric/cfs#12852",
      repo: "commonfabric/cfs",
      number: 12852,
      track: "overlap",
    });
  }

  for (const cliWatch of opts.cliWatches) {
    rawWatches.push(cliWatch);
  }

  const { allowed: effectiveWatches, skipped: skippedWatches } =
    filterWatchedPrsByAllowlist(rawWatches, opts.allowedRepos);
  for (const skipped of skippedWatches) {
    warn(
      `Warning: skipping watched PR ${skipped.key} — repo "${skipped.repo}" is not in the operator-controlled allowlist (pass --allow-repo ${skipped.repo} or set M1_ALLOWED_REPOS to allow it).`,
    );
  }

  const watchedByRepo = new Map<string, Map<number, TrackId>>();
  for (const w of effectiveWatches) {
    const repoKey = w.repo.toLowerCase();
    let m = watchedByRepo.get(repoKey);
    if (!m) {
      m = new Map();
      watchedByRepo.set(repoKey, m);
    }
    m.set(w.number, w.track);
  }

  const defaultRepos = opts.defaultRepos ?? DEFAULT_REPOS;
  const allRepos = new Set<string>(
    defaultRepos
      .map(([o, n]) => `${o}/${n}`.toLowerCase())
      .filter((r) => opts.allowedRepos.has(r)),
  );
  for (const repo of watchedByRepo.keys()) {
    allRepos.add(repo);
  }

  const allPrs: SnapshotPrPayload[] = [];
  for (const repo of allRepos) {
    const [owner, name] = repo.split("/");
    if (!owner || !name) continue;
    const isDefaultRepo = defaultRepos.some(
      ([o, n]) =>
        o.toLowerCase() === owner.toLowerCase() &&
        n.toLowerCase() === name.toLowerCase(),
    );
    const authoredNums = isDefaultRepo
      ? await deps.listAuthoredPrNumbers(
        owner,
        name,
        opts.login,
        opts.mergedDays,
      )
      : [];
    const authoredSet = new Set(authoredNums);
    const extraMap = watchedByRepo.get(repo) ?? new Map<number, TrackId>();
    const combinedNums = [...new Set([...authoredNums, ...extraMap.keys()])];
    for (let i = 0; i < combinedNums.length; i += 25) {
      const chunk = combinedNums.slice(i, i + 25);
      const nodes = await deps.fetchRepoPullRequests(owner, name, chunk);
      for (const node of nodes) {
        const trackOverride = authoredSet.has(node.number)
          ? undefined
          : extraMap.get(node.number);
        allPrs.push(normalizePrNode(repo, node, opts.login, trackOverride));
      }
    }
  }

  const generatedAt = opts.nowIso ?? new Date().toISOString();
  const source = `tasks/m1-tracker/sync-m1.ts (${opts.login})`;
  const encoded = encodePublishGitHubSnapshotArgs(generatedAt, source, allPrs);

  let published = false;
  if (!opts.dryRun && opts.instance) {
    await deps.publishSnapshot(opts.instance, encoded);
    published = true;
  }

  return { effectiveWatches, skippedWatches, encoded, published };
}

export interface TopicsSyncDiscussion {
  title: string;
  body: string;
  createdBy: string;
  comments: readonly unknown[];
  lastActivityAt: number;
}

export interface TopicsSyncDeps {
  readTrackedTopicRows: (
    instance: string,
  ) => Promise<Record<string, unknown>[]>;
  readBoardRevision: () => Promise<number>;
  readDiscussion: (num: number) => Promise<TopicsSyncDiscussion>;
  publishTopicsSnapshot: (
    instance: string,
    args: ReturnType<typeof encodePublishTopicsSnapshotArgs>,
  ) => Promise<void>;
}

export async function runTopicsSync(
  instance: string,
  dryRun: boolean,
  deps: TopicsSyncDeps,
): Promise<{
  revision: number;
  encoded: ReturnType<typeof encodePublishTopicsSnapshotArgs>;
  published: boolean;
}> {
  // Abort if reading tracked topics fails — never overwrite with a hardcoded list.
  const rollupRows = await deps.readTrackedTopicRows(instance);
  const trackedNumbers = new Set<number>();
  for (const r of rollupRows) {
    const num = Number(r["number"] ?? r["7"] ?? 0);
    if (Number.isSafeInteger(num) && num > 0) trackedNumbers.add(num);
  }
  // Only fall back to default 4 tracked topics on a successful empty read.
  if (trackedNumbers.size === 0) {
    for (const n of [4271, 4554, 4480, 4616]) trackedNumbers.add(n);
  }

  const revision = await deps.readBoardRevision();
  const payloads: TopicSnapshotPayload[] = [];
  for (const num of [...trackedNumbers].sort((a, b) => a - b)) {
    // Fail fast on ANY discussion read error so we never publish a partial
    // snapshot that would wipe previously synced topics or advance revision.
    const t = await deps.readDiscussion(num);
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
  }

  const encoded = encodePublishTopicsSnapshotArgs(revision, payloads);
  let published = false;
  if (!dryRun) {
    await deps.publishTopicsSnapshot(instance, encoded);
    published = true;
  }
  return { revision, encoded, published };
}

async function syncTopicsFromWatershed(
  instance: string,
  env: Record<string, string>,
  keyFile?: string,
  dryRun = false,
): Promise<void> {
  const board = await boardFor(keyFile);
  const session = new Session(board);
  try {
    const result = await runTopicsSync(instance, dryRun, {
      readTrackedTopicRows: (inst) =>
        readInstanceRows(inst, "topicRollups", env),
      readBoardRevision: async () =>
        Number(
          extractWindowSingletonValue(
            await cf(board, "read", `${board.address}/revision`),
          ) ?? 0,
        ),
      readDiscussion: (num) => discussion(session, String(num)),
      publishTopicsSnapshot: async (inst, encoded) => {
        await runCmd(
          LAUNCHER,
          ["call", `${inst}/publishTopicsSnapshot`, JSON.stringify(encoded)],
          env,
        );
      },
    });
    if (dryRun) {
      console.log(
        JSON.stringify({ publishTopicsSnapshot: result.encoded }, null, 2),
      );
    } else {
      console.error(
        `Published ${result.encoded.topics.length} Watershed Topics at rev ${result.revision}.`,
      );
    }
  } finally {
    await session[Symbol.asyncDispose]();
  }
}

if (import.meta.main) {
  const args = Deno.args;
  const getArg = (flag: string): string | undefined => {
    const idx = args.indexOf(flag);
    return idx >= 0 && idx + 1 < args.length ? args[idx + 1] : undefined;
  };
  const getMultiArg = (flag: string): string[] => {
    const values: string[] = [];
    for (let i = 0; i < args.length; i++) {
      if (args[i] === flag && args[i + 1]) values.push(args[i + 1]);
    }
    return values;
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

  const allowedRepos = buildAllowedRepos(
    getMultiArg("--allow-repo"),
    Deno.env.get("M1_ALLOWED_REPOS"),
  );
  const cliWatches: WatchedPrItem[] = [];
  for (const rawWatch of getMultiArg("--watch")) {
    const m = rawWatch.match(/^([^#]+)#(\d+)$/);
    if (m) {
      const repo = m[1].trim();
      const num = Number(m[2]);
      if (Number.isSafeInteger(num) && num > 0) {
        cliWatches.push({
          key: `${repo}#${num}`,
          repo,
          number: num,
          track: "overlap",
        });
      }
    }
  }

  const env = instance ? cfEnvForInstance(instance, keyFile) : {};
  const result = await runGitHubSync(
    {
      instance,
      login,
      mergedDays,
      dryRun,
      cliWatches,
      allowedRepos,
    },
    {
      readWatchedPrs: (inst) => readInstanceRows(inst, "watchedPrs", env),
      listAuthoredPrNumbers: listM1PullNumbers,
      fetchRepoPullRequests,
      publishSnapshot: async (inst, encoded) => {
        await runCmd(
          LAUNCHER,
          ["call", `${inst}/publishGitHubSnapshot`, JSON.stringify(encoded)],
          env,
        );
      },
    },
  );

  if (dryRun || !instance) {
    console.log(
      JSON.stringify(
        {
          effectiveWatches: result.effectiveWatches,
          skippedWatches: result.skippedWatches,
          publishGitHubSnapshot: result.encoded,
        },
        null,
        2,
      ),
    );
    if (!instance && !dryRun) {
      console.error(
        "Tip: pass --instance cf://<host>/<space-did>/cfrow1:<hex> to publish via bin/cf call.",
      );
    }
  } else {
    console.error(
      `Published ${result.encoded.pullRequests.length} GitHub PRs to ${instance}.`,
    );
  }

  if (syncTopics && instance) {
    await syncTopicsFromWatershed(instance, env, keyFile, dryRun);
  }
}
