/**
 * Pure PR readiness, Astra verdict classification, freshness checks, and
 * single-source-of-truth live/snapshot deduplication for M1Tracker.
 */

import {
  inferTrackFromBranch,
  isSafeHttpUrl,
  truncateText,
} from "./helpers.ts";
import type {
  AstraVerdict,
  CheckRollup,
  GithubStorePr,
  GithubStoreReview,
  PrAstraSummary,
  PrBucket,
  PrState,
  PullRequestReadiness,
  SnapshotPrRow,
  TrackId,
} from "./types.ts";

export const DEFAULT_ASTRA_LOGIN = "mathpirate";

export function classifyPrBucketFromScalars(
  state: PrState,
  isDraft: boolean,
  rollup: CheckRollup,
  astraVerdict: AstraVerdict,
  astraStale: boolean,
  cubicThreadsUnknown: boolean,
  cubicUnresolvedThreads: number,
  mergeable: string,
): PrBucket {
  if (state === "merged" || state === "closed") return "merged";
  if (
    !isDraft &&
    rollup === "success" &&
    astraVerdict === "supports" &&
    !astraStale &&
    !cubicThreadsUnknown &&
    cubicUnresolvedThreads === 0 &&
    mergeable !== "CONFLICTING"
  ) {
    return "ready";
  }
  return "in-review";
}

function matchesHoldOrNegation(text: string): boolean {
  return /\b(?:(?:do\s+not|don't|cannot|can't|will\s+not|won't|would\s+not|wouldn't|never)\s+(?:support|recommend|approve|merge)|(?:not|isn't|aren't|no\s+longer)\s+(?:ready\s+to\s+merge|approved\s+for\s+merge|lgtm|good\s+to\s+merge|merge-ready))\b/i
    .test(text) ||
    /\b(?:would\s+(?:still\s+)?hold|hold\s+(?:for|merging)|blocking\s+finding|needs\s+fixes?\s+before\s+merge|p[12]\s+finding)\b/i
      .test(text);
}

function matchesSupports(text: string): boolean {
  return /\b(?:i\s+support(?:ed)?\s+(?:merging|landing|the\s+merged\s+revision|the\s+change|this\s+change)|i\s+recommend\s+merging|i'd\s+merge|i\s+would\s+merge|ready\s+to\s+merge|lgtm|approved\s+for\s+merge|looks\s+good\s+to\s+merge)\b/i
    .test(text);
}

function isAstraCandidate(rev: GithubStoreReview): boolean {
  if (rev.isBot) return false;
  const body = rev.bodyExcerpt.trim();
  if (rev.login.toLowerCase() === DEFAULT_ASTRA_LOGIN) {
    return body !== "" || rev.state === "APPROVED" ||
      rev.state === "CHANGES_REQUESTED";
  }
  return body !== "" &&
    /\breview\s+by\s+astra\b|^\s*\*?\*?\s*astra\s*[:—-]/.test(
      body.toLowerCase(),
    );
}

export function sameCommit(aSha: string, bSha: string): boolean {
  return aSha === "" || bSha === "" || aSha.slice(0, 7) === bSha.slice(0, 7);
}

function maxStr(a: string, b: string): string {
  return a > b ? a : b;
}

export function isAstraVerdictStale(
  verdict: AstraVerdict,
  updatedAt: string,
  commitId: string,
  headSha: string,
  headCommittedAt: string,
): boolean {
  if (verdict !== "supports") return false;
  if (!sameCommit(commitId, headSha)) return true;
  return updatedAt !== "" && headCommittedAt !== "" &&
    updatedAt < headCommittedAt;
}

function extractOpening(body: string): string {
  const nl = body.indexOf("\n");
  return (nl >= 0 ? body.slice(0, nl) : body).trim();
}

function classifyReviewVerdict(
  state: string,
  bodyExcerpt: string,
): AstraVerdict {
  if (state === "CHANGES_REQUESTED") return "holds";
  const body = bodyExcerpt.replace(/[‘’]/g, "'").trim();
  const opening = extractOpening(body);
  if (matchesHoldOrNegation(opening)) return "holds";
  if (matchesSupports(opening)) return "supports";
  if (matchesHoldOrNegation(body)) return "holds";
  if (matchesSupports(body)) return "supports";
  return state === "APPROVED" ? "supports" : "reviewed";
}

function latestAstraReview(
  reviews: readonly GithubStoreReview[],
): GithubStoreReview | undefined {
  const bestIdx = reviews.reduce(
    (best, r, idx) =>
      isAstraCandidate(r) &&
        (best < 0 || r.submittedAt > (reviews.at(best)?.submittedAt ?? ""))
        ? idx
        : best,
    -1,
  );
  return bestIdx >= 0 ? reviews.at(bestIdx) : undefined;
}

function finalizeAstra(
  rawVerdict: AstraVerdict,
  summary: string,
  updatedAt: string,
  url: string,
  commitId: string,
  headSha: string,
  headCommittedAt: string,
): PrAstraSummary {
  const stale = isAstraVerdictStale(
    rawVerdict,
    updatedAt,
    commitId,
    headSha,
    headCommittedAt,
  );
  return {
    verdict: stale ? "reviewed" : rawVerdict,
    summary,
    updatedAt,
    url,
    commitId,
    stale,
  };
}

function reviewSummaryText(
  verdict: AstraVerdict,
  bodyExcerpt: string,
  login: string,
): string {
  const body = bodyExcerpt.replace(/[‘’]/g, "'").trim();
  const text = truncateText(extractOpening(body) || body, 180);
  if (text !== "") return text;
  if (verdict === "holds") return `Changes requested by ${login}`;
  if (verdict === "supports") return `Approved by ${login}`;
  return "";
}

export function normalizeCheckRollup(raw: string): CheckRollup {
  const lower = raw.toLowerCase();
  if (lower === "success") return "success";
  if (lower === "failure" || lower === "error") return "failure";
  if (lower === "pending" || lower === "expected") return "pending";
  return "none";
}

export function normalizePrState(
  rawState: string,
  draft: boolean,
  merged: boolean,
): PrState {
  if (merged) return "merged";
  if (rawState.toLowerCase() === "closed") return "closed";
  if (draft) return "draft";
  return "open";
}

export function storePrKey(row: GithubStorePr): string {
  return `${row.repo || "commonfabric/cfs"}#${row.number}`;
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
    headSha: row.headSha,
    headCommittedAt: row.headCommittedAt,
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
      signedOff: !row.cubicThreadsUnknown && row.cubicSignedOff,
      unresolvedThreads: row.cubicUnresolvedThreads,
      threadsUnknown: row.cubicThreadsUnknown,
      lastReviewAt: row.cubicLastReviewAt,
    },
    astra: finalizeAstra(
      row.astraVerdict,
      row.astraSummary,
      row.astraUpdatedAt,
      row.astraUrl,
      row.astraCommitId,
      row.headSha,
      row.headCommittedAt,
    ),
    source: "snapshot",
  };
}

function decisionFromVerdict(verdict: AstraVerdict): string {
  if (verdict === "holds") return "CHANGES_REQUESTED";
  if (verdict === "supports") return "APPROVED";
  return "";
}

function preferSnapAstra(
  snapVerdict: AstraVerdict,
  snapUpdatedAt: string,
  top: GithubStoreReview | undefined,
): boolean {
  if (snapVerdict === "none") return false;
  if (top === undefined) return true;
  return snapUpdatedAt !== "" && snapUpdatedAt > top.submittedAt;
}

function mergeTrack(headRef: string, snapTrack: TrackId): TrackId {
  const liveTrack = inferTrackFromBranch(headRef, "overlap");
  return liveTrack === "overlap" ? snapTrack : liveTrack;
}

function astraFromTop(
  top: GithubStoreReview | undefined,
  prUrl: string,
  headSha: string,
  headCommittedAt: string,
): PrAstraSummary {
  if (top === undefined) {
    return {
      verdict: "none",
      summary: "",
      updatedAt: "",
      url: "",
      commitId: "",
      stale: false,
    };
  }
  const raw = classifyReviewVerdict(top.state, top.bodyExcerpt);
  return finalizeAstra(
    raw,
    reviewSummaryText(raw, top.bodyExcerpt, top.login),
    top.submittedAt,
    prUrl,
    top.commitId,
    headSha,
    headCommittedAt,
  );
}

function buildLivePr(
  row: GithubStorePr,
  url: string,
  headSha: string,
  headCommittedAt: string,
  updatedAt: string,
  track: TrackId,
  mergeable: string,
  astra: PrAstraSummary,
): PullRequestReadiness {
  const repo = row.repo || "commonfabric/cfs";
  return {
    key: `${repo}#${row.number}`,
    repo,
    number: row.number,
    title: row.title,
    url,
    author: row.author || "viewer",
    headRefName: row.headRef,
    baseRefName: row.baseRef || "main",
    headSha,
    headCommittedAt,
    state: normalizePrState(row.state, row.draft, row.merged),
    isDraft: row.draft,
    createdAt: row.updatedAt,
    updatedAt,
    mergedAt: row.mergedAt,
    track,
    mergeable,
    reviewDecision: decisionFromVerdict(astra.verdict),
    checks: {
      rollup: normalizeCheckRollup(row.checkRollup),
      total: row.checkTotal,
      failed: row.failedChecks,
      pendingCount: row.pendingCheckCount,
    },
    cubic: {
      signedOff: !row.cubicThreadsUnknown && row.cubicSignedOff,
      unresolvedThreads: row.cubicUnresolvedThreads,
      threadsUnknown: row.cubicThreadsUnknown,
      lastReviewAt: row.cubicLastReviewAt,
    },
    astra,
    source: "store",
  };
}

function adaptLiveRow(
  row: GithubStorePr,
  snapshotRows: readonly SnapshotPrRow[],
): PullRequestReadiness {
  const url = isSafeHttpUrl(row.htmlUrl) ? row.htmlUrl.trim() : "";
  const top = latestAstraReview(row.reviews);
  const snap = snapshotRows.find((s) =>
    s.key === storePrKey(row) && sameCommit(row.headSha, s.headSha)
  );
  const headSha = snap !== undefined
    ? (row.headSha || snap.headSha)
    : row.headSha;
  const headCommittedAt = snap !== undefined
    ? maxStr(row.headCommittedAt, snap.headCommittedAt)
    : row.headCommittedAt;
  const astra = snap !== undefined &&
      preferSnapAstra(snap.astraVerdict, snap.astraUpdatedAt, top)
    ? finalizeAstra(
      snap.astraVerdict,
      snap.astraSummary,
      snap.astraUpdatedAt,
      snap.astraUrl,
      snap.astraCommitId,
      headSha,
      headCommittedAt,
    )
    : astraFromTop(top, url, headSha, headCommittedAt);
  return buildLivePr(
    row,
    url,
    headSha,
    headCommittedAt,
    snap !== undefined ? maxStr(row.updatedAt, snap.updatedAt) : row.updatedAt,
    snap !== undefined
      ? mergeTrack(row.headRef, snap.track)
      : inferTrackFromBranch(row.headRef, "overlap"),
    snap !== undefined && snap.mergeable !== "" ? snap.mergeable : "UNKNOWN",
    astra,
  );
}

export function mergePullRequests(
  storePrs: readonly GithubStorePr[],
  snapshotRows: readonly SnapshotPrRow[],
): PullRequestReadiness[] {
  const mergedLive = storePrs.map((row) => adaptLiveRow(row, snapshotRows));
  const snapOnly = snapshotRows
    .filter((snap) => !storePrs.some((r) => storePrKey(r) === snap.key))
    .map((row) => snapshotRowToReadiness(row));
  return mergedLive.concat(snapOnly).toSorted((a, b) =>
    a.updatedAt > b.updatedAt ? -1 : a.updatedAt < b.updatedAt ? 1 : 0
  );
}

export function countUniquePrs(
  storePrs: readonly GithubStorePr[],
  snapshotRows: readonly SnapshotPrRow[],
): number {
  return storePrs.length +
    snapshotRows.filter((snap) =>
      !storePrs.some((r) => storePrKey(r) === snap.key)
    ).length;
}

function isFreshSupport(
  verdict: AstraVerdict,
  updatedAt: string,
  commitId: string,
  headSha: string,
  headCommittedAt: string,
): boolean {
  return verdict === "supports" &&
    !isAstraVerdictStale(
      verdict,
      updatedAt,
      commitId,
      headSha,
      headCommittedAt,
    );
}

function isSnapReady(row: SnapshotPrRow): boolean {
  return row.state === "open" &&
    !row.isDraft &&
    row.checkRollup === "success" &&
    !row.cubicThreadsUnknown &&
    row.cubicUnresolvedThreads === 0 &&
    row.mergeable !== "CONFLICTING" &&
    isFreshSupport(
      row.astraVerdict,
      row.astraUpdatedAt,
      row.astraCommitId,
      row.headSha,
      row.headCommittedAt,
    );
}

function isLiveReady(
  row: GithubStorePr,
  snapshotRows: readonly SnapshotPrRow[],
): boolean {
  if (
    row.merged ||
    row.draft ||
    row.state.toLowerCase() !== "open" ||
    row.checkRollup.toLowerCase() !== "success" ||
    row.cubicThreadsUnknown ||
    row.cubicUnresolvedThreads !== 0
  ) {
    return false;
  }
  const top = latestAstraReview(row.reviews);
  const snap = snapshotRows.find((s) =>
    s.key === storePrKey(row) && sameCommit(row.headSha, s.headSha)
  );
  if (snap !== undefined && snap.mergeable === "CONFLICTING") {
    return false;
  }
  const headSha = snap !== undefined
    ? (row.headSha || snap.headSha)
    : row.headSha;
  const headCommittedAt = snap !== undefined
    ? maxStr(row.headCommittedAt, snap.headCommittedAt)
    : row.headCommittedAt;
  const useSnap = snap !== undefined &&
    preferSnapAstra(snap.astraVerdict, snap.astraUpdatedAt, top);
  const verdict: AstraVerdict = useSnap && snap !== undefined
    ? snap.astraVerdict
    : top !== undefined
    ? classifyReviewVerdict(top.state, top.bodyExcerpt)
    : "none";
  const updatedAt = useSnap && snap !== undefined
    ? snap.astraUpdatedAt
    : top !== undefined
    ? top.submittedAt
    : "";
  const commitId = useSnap && snap !== undefined
    ? snap.astraCommitId
    : top !== undefined
    ? top.commitId
    : "";
  return isFreshSupport(verdict, updatedAt, commitId, headSha, headCommittedAt);
}

export function countReadyPrs(
  storePrs: readonly GithubStorePr[],
  snapshotRows: readonly SnapshotPrRow[],
): number {
  const readyLive = storePrs.filter((row) => isLiveReady(row, snapshotRows))
    .length;
  const readySnapOnly =
    snapshotRows.filter((snap) =>
      isSnapReady(snap) && !storePrs.some((r) => storePrKey(r) === snap.key)
    ).length;
  return readyLive + readySnapOnly;
}
