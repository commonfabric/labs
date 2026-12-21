/**
 * Pure domain helpers for the Artifacts M1 Project Tracker (Compiled Row v2).
 */

import type {
  AstraVerdict,
  CheckRollup,
  DecisionRow,
  DecisionStatus,
  DecisionValue,
  GithubStorePr,
  GithubStoreReview,
  MilestoneStep,
  MilestoneTrack,
  PrAstraSummary,
  PrBucket,
  PrState,
  PullRequestReadiness,
  SnapshotPrRow,
  StepStatus,
  TopicRollupRow,
  TopicsBoardActivityRow,
  TopicsBoardTopicRow,
  TopicSnapshotRow,
  TrackedTopicRow,
  TrackId,
} from "./types.ts";

export type SemanticTone = "green" | "yellow" | "orange" | "red" | "neutral";

const PILL_BASE =
  "display: inline-flex; align-items: center; gap: 4px; padding: 3px 10px; border-radius: 9999px; font-size: 0.85rem; font-weight: 600; line-height: 1.25; white-space: nowrap;";

export function semanticPillStyle(tone: SemanticTone): string {
  if (tone === "green") {
    return PILL_BASE +
      "background: #dcfce7; color: #166534; border: 1px solid #86efac;";
  }
  if (tone === "yellow") {
    return PILL_BASE +
      "background: #fef9c3; color: #854d0e; border: 1px solid #facc15;";
  }
  if (tone === "orange") {
    return PILL_BASE +
      "background: #ffedd5; color: #9a3412; border: 1px solid #fb923c;";
  }
  if (tone === "red") {
    return PILL_BASE +
      "background: #fee2e2; color: #991b1b; border: 1px solid #f87171;";
  }
  return PILL_BASE +
    "background: #f1f5f9; color: #475569; border: 1px solid #cbd5e1;";
}

export function trackLabel(track: TrackId): string {
  if (track === "m0") return "M0 Baseline";
  if (track === "s1") return "Story 1 · Japan Trip";
  if (track === "s2") return "Story 2 · Milo's School";
  if (track === "s3") return "Story 3 · Team Tracker";
  return "Cross-Team Overlap";
}

export function trackShortLabel(track: TrackId): string {
  if (track === "m0") return "M0";
  if (track === "s1") return "S1";
  if (track === "s2") return "S2";
  if (track === "s3") return "S3";
  return "Overlap";
}

export function stepStatusLabel(status: StepStatus): string {
  if (status === "passing-live") return "Passing live";
  if (status === "merged") return "Merged (needs live run)";
  if (status === "open-pr") return "Open PR";
  if (status === "local-branch") return "Local branch";
  if (status === "blocked") return "Blocked";
  return "Not started";
}

export function nextStatusInCycle(status: StepStatus): StepStatus {
  if (status === "not-started") return "local-branch";
  if (status === "local-branch") return "open-pr";
  if (status === "open-pr") return "merged";
  if (status === "merged") return "passing-live";
  if (status === "passing-live") return "passing-live";
  return "open-pr";
}

export function parseStepStatus(value: string): StepStatus | undefined {
  if (value === "passing-live") return "passing-live";
  if (value === "merged") return "merged";
  if (value === "open-pr") return "open-pr";
  if (value === "local-branch") return "local-branch";
  if (value === "blocked") return "blocked";
  if (value === "not-started") return "not-started";
  return undefined;
}

export function parseDecisionStatus(
  value: string,
): DecisionStatus | undefined {
  if (value === "open") return "open";
  if (value === "decided") return "decided";
  if (value === "deferred") return "deferred";
  return undefined;
}

export function parseTrackId(value: string): TrackId | undefined {
  if (value === "m0") return "m0";
  if (value === "s1") return "s1";
  if (value === "s2") return "s2";
  if (value === "s3") return "s3";
  if (value === "overlap") return "overlap";
  return undefined;
}

export function parseMilestoneTrack(
  value: string,
): MilestoneTrack | undefined {
  if (value === "m0") return "m0";
  if (value === "s1") return "s1";
  if (value === "s2") return "s2";
  if (value === "s3") return "s3";
  return undefined;
}

export function stepStatusPillStyle(status: StepStatus): string {
  if (status === "passing-live") return semanticPillStyle("green");
  if (status === "merged") return semanticPillStyle("yellow");
  if (status === "open-pr") return semanticPillStyle("orange");
  if (status === "blocked") return semanticPillStyle("red");
  return semanticPillStyle("neutral");
}

export function checkRollupPillStyle(rollup: CheckRollup): string {
  if (rollup === "success") return semanticPillStyle("green");
  if (rollup === "failure") return semanticPillStyle("red");
  if (rollup === "pending") return semanticPillStyle("orange");
  return semanticPillStyle("neutral");
}

export function astraVerdictPillStyle(verdict: AstraVerdict): string {
  if (verdict === "supports") return semanticPillStyle("green");
  if (verdict === "holds") return semanticPillStyle("red");
  if (verdict === "reviewed") return semanticPillStyle("yellow");
  return semanticPillStyle("neutral");
}

export function astraVerdictLabel(verdict: AstraVerdict): string {
  if (verdict === "supports") return "Astra: supports";
  if (verdict === "holds") return "Astra: holds";
  if (verdict === "reviewed") return "Astra: reviewed";
  return "Astra: pending";
}

export function decisionStatusPillStyle(status: DecisionStatus): string {
  if (status === "decided") return semanticPillStyle("green");
  if (status === "open") return semanticPillStyle("red");
  return semanticPillStyle("neutral");
}

export function trackProgressPillStyle(
  passing: number,
  total: number,
  blocked: number,
): string {
  if (blocked > 0) return semanticPillStyle("red");
  if (total > 0 && passing === total) return semanticPillStyle("green");
  if (passing > 0) return semanticPillStyle("yellow");
  return semanticPillStyle("orange");
}

export function isSafeHttpUrl(value: string): boolean {
  const trimmed = value.trim();
  return /^https?:\/\/\S+$/i.test(trimmed);
}

export function inferTrackFromBranch(
  headRefName: string,
  fallback: TrackId,
): TrackId {
  const lower = headRefName.toLowerCase();
  if (/m1-s1-/.test(lower) || /row-s1/.test(lower)) return "s1";
  if (/m1-s2-/.test(lower) || /row-s2/.test(lower)) return "s2";
  if (/m1-s3-/.test(lower) || /row-s3/.test(lower)) return "s3";
  if (/(^|\/)m0-/.test(lower) || /row-m0/.test(lower)) return "m0";
  return fallback;
}

export function classifyPrBucket(pr: PullRequestReadiness): PrBucket {
  if (pr.state === "merged" || pr.state === "closed") return "merged";
  const ciGreen = pr.checks.rollup === "success";
  const astraSupports = pr.astra.verdict === "supports";
  const cubicClear = pr.cubic.unresolvedThreads === 0;
  const mergeableOk = pr.mergeable !== "CONFLICTING";
  if (!pr.isDraft && ciGreen && astraSupports && cubicClear && mergeableOk) {
    return "ready";
  }
  return "in-review";
}

// ---------------------------------------------------------------------------
// Reactive Astra Verdict Classifier (Linear-Time RegExp, All 4 M1 Fixes)
// ---------------------------------------------------------------------------

function matchesSupports(text: string): boolean {
  return /\b(i\s+support\s+(merging|landing|the\s+merged\s+revision)|i\s+supported\s+merging|i\s+recommend\s+merging|ready\s+to\s+merge|lgtm|approved\s+for\s+merge|looks\s+good\s+to\s+merge)\b/i
    .test(text);
}

function matchesHolds(text: string): boolean {
  return /\b(i\s+would\s+hold|would\s+hold|hold\s+for|hold\s+`?for|do\s+not\s+merge|blocking\s+finding|needs\s+fixes?\s+before\s+merge|p1\s+finding|p2\s+finding)\b/i
    .test(text);
}

function matchesAstraMarker(text: string): boolean {
  return /\b(review\s+by\s+astra|astra\b)/i.test(text);
}

function classifySingleReview(
  rev: GithubStoreReview,
  prUrl: string,
): PrAstraSummary {
  const body = rev.bodyExcerpt.replace(/[\u2018\u2019]/g, "'").trim();
  const nl = body.indexOf("\n");
  const opening = (nl >= 0 ? body.slice(0, nl) : body).trim();
  const summary = truncateText(opening || body, 180);

  if (matchesSupports(opening)) {
    return {
      verdict: "supports",
      summary,
      updatedAt: rev.submittedAt,
      url: prUrl,
    };
  }
  if (matchesHolds(opening)) {
    return {
      verdict: "holds",
      summary,
      updatedAt: rev.submittedAt,
      url: prUrl,
    };
  }
  if (matchesSupports(body)) {
    return {
      verdict: "supports",
      summary,
      updatedAt: rev.submittedAt,
      url: prUrl,
    };
  }
  if (matchesHolds(body)) {
    return {
      verdict: "holds",
      summary,
      updatedAt: rev.submittedAt,
      url: prUrl,
    };
  }
  if (rev.state === "APPROVED") {
    return {
      verdict: "supports",
      summary: summary || `Approved by ${rev.login}`,
      updatedAt: rev.submittedAt,
      url: prUrl,
    };
  }
  if (rev.state === "CHANGES_REQUESTED") {
    return {
      verdict: "holds",
      summary: summary || `Changes requested by ${rev.login}`,
      updatedAt: rev.submittedAt,
      url: prUrl,
    };
  }
  if (matchesAstraMarker(body)) {
    return {
      verdict: "reviewed",
      summary,
      updatedAt: rev.submittedAt,
      url: prUrl,
    };
  }
  return { verdict: "none", summary: "", updatedAt: "", url: "" };
}

export function classifyAstraFromReviews(
  reviews: readonly GithubStoreReview[],
  prUrl: string,
): PrAstraSummary {
  const sorted = reviews
    .filter((r) => !r.isBot && r.bodyExcerpt !== "")
    .toSorted((a, b) => (a.submittedAt > b.submittedAt ? -1 : 1));
  const astraHit = sorted.find((r) => matchesAstraMarker(r.bodyExcerpt));
  const top = astraHit ?? sorted.at(0);
  if (top === undefined) {
    return { verdict: "none", summary: "", updatedAt: "", url: "" };
  }
  return classifySingleReview(top, prUrl);
}

function normalizeCheckRollup(raw: string): CheckRollup {
  const lower = raw.toLowerCase();
  if (lower === "success") return "success";
  if (lower === "failure" || lower === "error") return "failure";
  if (lower === "pending" || lower === "expected") return "pending";
  return "none";
}

function normalizePrState(
  rawState: string,
  draft: boolean,
  merged: boolean,
): PrState {
  if (merged) return "merged";
  if (rawState.toLowerCase() === "closed") return "closed";
  if (draft) return "draft";
  return "open";
}

export function adaptGithubStorePr(row: GithubStorePr): PullRequestReadiness {
  const repo = row.repo || "commonfabric/cfs";
  const key = `${repo}#${row.number}`;
  const url = isSafeHttpUrl(row.htmlUrl) ? row.htmlUrl.trim() : "";
  const state = normalizePrState(row.state, row.draft, row.merged);
  const astra = classifyAstraFromReviews(row.reviews, url);
  const reviewDecision = astra.verdict === "holds"
    ? "CHANGES_REQUESTED"
    : astra.verdict === "supports"
    ? "APPROVED"
    : "";

  return {
    key,
    repo,
    number: row.number,
    title: row.title,
    url,
    author: row.author || "viewer",
    headRefName: row.headRef,
    baseRefName: row.baseRef || "main",
    state,
    isDraft: row.draft,
    createdAt: row.updatedAt,
    updatedAt: row.updatedAt,
    mergedAt: row.mergedAt,
    track: inferTrackFromBranch(row.headRef, "overlap"),
    mergeable: "UNKNOWN",
    reviewDecision,
    checks: {
      rollup: normalizeCheckRollup(row.checkRollup),
      total: row.checkTotal,
      failed: row.failedChecks,
      pendingCount: row.pendingCheckCount,
    },
    cubic: {
      signedOff: row.cubicSignedOff,
      unresolvedThreads: row.cubicUnresolvedThreads,
      lastReviewAt: row.cubicLastReviewAt,
    },
    astra,
    source: "store",
  };
}

export function snapshotRowToReadiness(
  row: SnapshotPrRow,
): PullRequestReadiness {
  return {
    key: row.key,
    repo: row.repo,
    number: row.number,
    title: row.title,
    url: row.url,
    author: row.author,
    headRefName: row.headRefName,
    baseRefName: row.baseRefName,
    state: row.state,
    isDraft: row.isDraft,
    createdAt: row.createdAt,
    updatedAt: row.updatedAt,
    mergedAt: row.mergedAt,
    track: row.track,
    mergeable: row.mergeable,
    reviewDecision: row.reviewDecision,
    checks: {
      rollup: row.checkRollup,
      total: row.checkTotal,
      failed: row.failedChecks,
      pendingCount: row.pendingCheckCount,
    },
    cubic: {
      signedOff: row.cubicSignedOff,
      unresolvedThreads: row.cubicUnresolvedThreads,
      lastReviewAt: row.cubicLastReviewAt,
    },
    astra: {
      verdict: row.astraVerdict,
      summary: row.astraSummary,
      updatedAt: row.astraUpdatedAt,
      url: row.astraUrl,
    },
    source: "snapshot",
  };
}

export function countReadyPrs(
  storePrs: readonly GithubStorePr[],
  snapshotRows: readonly SnapshotPrRow[],
): number {
  const readySnap = snapshotRows.filter((r) =>
    r.state === "open" &&
    !r.isDraft &&
    r.checkRollup === "success" &&
    r.astraVerdict === "supports" &&
    r.cubicUnresolvedThreads === 0 &&
    r.mergeable !== "CONFLICTING"
  ).length;
  const readyStoreOnly = storePrs.filter((r) =>
    !r.merged &&
    !r.draft &&
    r.state.toLowerCase() === "open" &&
    r.checkRollup.toLowerCase() === "success" &&
    r.cubicUnresolvedThreads === 0 &&
    r.reviews.some((rev) =>
      !rev.isBot &&
      (rev.state === "APPROVED" || matchesSupports(rev.bodyExcerpt)) &&
      !matchesHolds(rev.bodyExcerpt)
    ) &&
    !snapshotRows.some((s) =>
      s.key === `${r.repo || "commonfabric/cfs"}#${r.number}`
    )
  ).length;
  return readySnap + readyStoreOnly;
}

export function mergePullRequests(
  storePrs: readonly GithubStorePr[],
  snapshotRows: readonly SnapshotPrRow[],
): PullRequestReadiness[] {
  const snapOnly = snapshotRows
    .filter((snap) =>
      !storePrs.some((r) =>
        `${r.repo || "commonfabric/cfs"}#${r.number}` === snap.key
      )
    )
    .map((row) => snapshotRowToReadiness(row));
  const live = storePrs.map((row) => adaptGithubStorePr(row));
  return live.concat(snapOnly).toSorted((a, b) =>
    a.updatedAt > b.updatedAt ? -1 : a.updatedAt < b.updatedAt ? 1 : 0
  );
}

// ---------------------------------------------------------------------------
// Watershed Topics Board Rollup & Decision Ordering
// ---------------------------------------------------------------------------

export function normalizeEpochMs(raw: number): number {
  if (raw <= 0) return 0;
  return raw < 100_000_000_000 ? raw * 1000 : raw;
}

export function buildSingleTopicRollup(
  entry: TrackedTopicRow,
  boardConnected: boolean,
  activityRows: readonly TopicsBoardActivityRow[],
  topicRows: readonly TopicsBoardTopicRow[],
  snapshotRows: readonly TopicSnapshotRow[],
): TopicRollupRow {
  const act = boardConnected
    ? activityRows.find((r) => r.number === entry.number)
    : undefined;
  const topic = boardConnected
    ? topicRows.find((r) => r.number === entry.number)
    : undefined;
  const snap = snapshotRows.find((r) => r.number === entry.number);
  const rawBody = topic !== undefined
    ? topic.body + topic.continuation.join("")
    : "";
  return {
    number: entry.number,
    label: entry.label,
    role: entry.role,
    liveConnected: act !== undefined || topic !== undefined ||
      snap !== undefined,
    liveTitle: act?.title || topic?.title || snap?.title ||
      `top/${entry.number}`,
    liveAuthor: act?.author || topic?.author || snap?.author || "",
    commentCount: act?.count ?? snap?.commentCount ?? 0,
    lastActivityMs: act !== undefined
      ? normalizeEpochMs(act.activity)
      : (snap !== undefined ? normalizeEpochMs(snap.lastActivityMs) : 0),
    bodySnippet: rawBody !== ""
      ? truncateText(rawBody, 220)
      : (snap?.bodySnippet ?? ""),
  };
}

export function buildTopicRollups(
  tracked: readonly TrackedTopicRow[],
  boardConnected: boolean,
  activityRows: readonly TopicsBoardActivityRow[],
  topicRows: readonly TopicsBoardTopicRow[],
  snapshotRows: readonly TopicSnapshotRow[],
): TopicRollupRow[] {
  return tracked.map((entry) =>
    buildSingleTopicRollup(
      entry,
      boardConnected,
      activityRows,
      topicRows,
      snapshotRows,
    )
  );
}

export function decisionStatusRank(status: DecisionStatus): number {
  if (status === "open") return 0;
  if (status === "deferred") return 1;
  return 2;
}

export function sortDecisions(rows: readonly DecisionRow[]): DecisionValue[] {
  return rows
    .map((d) => ({
      id: d.id,
      title: d.title,
      track: d.track,
      context: d.context,
      recommendation: d.recommendation,
      status: d.status,
      decisionNote: d.decisionNote,
      relatedRef: d.relatedRef,
      createdAt: d.createdAt,
      updatedAt: d.updatedAt,
    }))
    .toSorted((a, b) =>
      decisionStatusRank(a.status) !== decisionStatusRank(b.status)
        ? decisionStatusRank(a.status) - decisionStatusRank(b.status)
        : b.updatedAt - a.updatedAt
    );
}

export function trackSummaryCounts(
  steps: readonly MilestoneStep[],
  track: MilestoneTrack,
): {
  total: number;
  passing: number;
  merged: number;
  blocked: number;
} {
  const mine = steps.filter((s) => s.track === track);
  return {
    total: mine.length,
    passing: mine.filter((s) => s.status === "passing-live").length,
    merged: mine.filter((s) => s.status === "merged").length,
    blocked: mine.filter((s) => s.status === "blocked").length,
  };
}

// ---------------------------------------------------------------------------
// Formatting & Parsing
// ---------------------------------------------------------------------------

export function formatEpochDay(epochMs: number, utcDay: number): string {
  if (epochMs <= 0) return "—";
  const day = Math.floor(epochMs / 86_400_000);
  const diffDays = utcDay - day;
  if (diffDays === 0) return "today";
  if (diffDays === 1) return "yesterday";
  if (diffDays > 1 && diffDays < 14) return `${diffDays}d ago`;
  return new Date(epochMs).toISOString().slice(0, 10);
}

export function formatIsoDay(iso: string, utcDay: number): string {
  if (!iso) return "—";
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) return iso;
  return formatEpochDay(parsed, utcDay);
}

export function truncateText(text: string, maxLen: number): string {
  const clean = text.replace(/\s+/g, " ").trim();
  if (clean.length <= maxLen) return clean;
  return `${clean.slice(0, Math.max(0, maxLen - 1))}…`;
}

function isAllDigits(value: string): boolean {
  return value.length > 0 && /^\d+$/.test(value);
}

export function parsePrUrlOrKey(
  input: string,
): { repo: string; number: number; key: string } | undefined {
  const trimmed = input.trim();
  const lower = trimmed.toLowerCase();
  if (
    lower.startsWith("https://github.com/") ||
    lower.startsWith("http://github.com/")
  ) {
    const rest = trimmed.slice(trimmed.indexOf("github.com/") + 11);
    const parts = rest.split("/");
    const owner = parts.at(0) ?? "";
    const repoName = parts.at(1) ?? "";
    const kind = parts.at(2) ?? "";
    const rawSegment = (parts.at(3) ?? "").split("?").at(0) ?? "";
    const rawNum = rawSegment.split("#").at(0) ?? "";
    if (
      owner !== "" &&
      repoName !== "" &&
      kind.toLowerCase() === "pull" &&
      isAllDigits(rawNum)
    ) {
      const num = Number(rawNum);
      if (num > 0) {
        const repo = `${owner}/${repoName}`;
        return { repo, number: num, key: `${repo}#${num}` };
      }
    }
    return undefined;
  }
  const hashIdx = trimmed.indexOf("#");
  if (hashIdx > 0) {
    const left = trimmed.slice(0, hashIdx);
    const rawNum = trimmed.slice(hashIdx + 1);
    if (!isAllDigits(rawNum)) return undefined;
    const num = Number(rawNum);
    if (num <= 0) return undefined;
    const leftLower = left.toLowerCase();
    if (leftLower === "cfs" || leftLower === "labs") {
      const repo = `commonfabric/${leftLower}`;
      return { repo, number: num, key: `${repo}#${num}` };
    }
    if (left.includes("/")) {
      return { repo: left, number: num, key: `${left}#${num}` };
    }
  }
  return undefined;
}

export function parseTopicNumber(raw: string): number | undefined {
  const cleaned = raw.trim().replace(/^top\//i, "");
  if (!/^\d+$/.test(cleaned)) return undefined;
  const num = Number(cleaned);
  return Number.isSafeInteger(num) && num > 0 ? num : undefined;
}
