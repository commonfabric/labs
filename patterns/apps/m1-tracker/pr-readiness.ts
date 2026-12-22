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

function normalizeBody(raw: string): string {
  const noHtml = raw.includes("<!--")
    ? raw.replace(/<!--[\s\S]*?-->/g, "")
    : raw;
  return noHtml.replace(/[‘’]/g, "'").trim();
}

function matchesHoldOrNegation(text: string): boolean {
  const s1 = /(?:previous|earlier|prior)/i.test(text)
    ? text.replace(
      /(?:^|[.\n!?])\s*(?:(?:the|all|both|my)\s+)?(?:previously|previous|earlier|prior)\b[^.\n!?]*?\b(?:resolved|fixed|addressed|cleared)\b/gi,
      "",
    )
    : text;
  const s1b = /no\s+longer/i.test(s1)
    ? s1.replace(/\bno\s+longer\s+request(?:ing)?\s+changes\b/gi, "")
    : s1;
  const s2 = /(?:p[12]|blocking)/i.test(s1b)
    ? s1b.replace(
      /\b(?:no|zero|without|resolved)\s+(?:remaining\s+|open\s+|new\s+)?(?:p[12]|blocking)\s+findings?\b/gi,
      "",
    )
    : s1b;
  if (
    /(?:no\s+longer|withdraw)/i.test(s2) &&
    /\b(?:no\s+longer\s+(?:\S+\s+)?(?:support|recommend|approve|merge|ready\s+to\s+merge|approved\s+for\s+merge|lgtm|good\s+to\s+merge|merge-ready)|withdraw(?:ing)?\s+(?:my\s+)?support)\b/i
      .test(s2)
  ) {
    return true;
  }
  return /\b(?:do\s+not|don't|cannot|can't|will\s+not|won't|would\s+not|wouldn't|never)\s+(?:\S+\s+)?(?:\S+\s+)?(?:support|recommend|approve|merge)\b/i
    .test(s2) ||
    /\b(?:doesn't|does\s+not|didn't|did\s+not)\s+(?:\S+\s+)?(?:look\s+good\s+to\s+merge|support\s+(?:merging|landing))\b/i
      .test(s2) ||
    /\b(?:not|isn't|aren't)\s+(?:\S+\s+)?(?:\S+\s+)?(?:ready\s+to\s+merge|approved\s+for\s+merge|lgtm|good\s+to\s+merge|merge-ready)\b/i
      .test(s2) ||
    /\b(?:would\s+(?:still\s+)?hold|hold\s+(?:for|merging|until)|blocking\s+finding|needs\s+fixes?\s+before\s+merge|p[12]\s+finding|request(?:ing)?\s+changes)\b/i
      .test(s2) ||
    /(?:^|\n)[^a-z0-9\n]*hold\s+(?:[0-9a-f]+\b|for\b|merging\b|until\b)/i
      .test(s2);
}

function matchesSupports(opening: string): boolean {
  const cleaned = /(?:previous|earlier|prior)/i.test(opening)
    ? opening.replace(
      /(?:^|[.\n!?])[^.\n!?]*\b(?:previously|earlier|prior)\b[^.\n!?]*\b(?:support(?:ed)?|approv(?:ed|ing)|recommend(?:ed)?|lgtm)\b[^.\n!?]*/gi,
      "",
    )
    : opening;
  return /\b(?:i\s+support(?:ed)?\s+(?:merging|landing|the\s+merged\s+revision|the\s+change|this\s+change)|and\s+support\s+the\s+change|support(?:ed)?\s+(?:merging|landing))\b/i
    .test(cleaned) ||
    /\b(?:i\s+recommend\s+merging|i'd\s+merge|i\s+would\s+merge|ready\s+to\s+merge|approve(?:d)?\s+merging|approved\s+for\s+merge|lgtm|looks\s+good\s+to\s+merge)\b/i
      .test(cleaned);
}

function isAstraCandidate(rev: GithubStoreReview): boolean {
  if (rev.isBot || rev.login.toLowerCase() !== DEFAULT_ASTRA_LOGIN) {
    return false;
  }
  const st = rev.state.toUpperCase();
  if (rev.bodyExcerpt.toLowerCase().includes("<!-- session-note -->")) {
    return false;
  }
  if (st === "APPROVED" || st === "CHANGES_REQUESTED" || st === "DISMISSED") {
    return true;
  }
  return rev.bodyExcerpt.replace(/<!--[\s\S]*?-->/g, "").trim() !== "";
}

/**
 * Exact known head comparison:
 * - Missing/empty SHAs NEVER match.
 * - Equal-length hashes (including two full 40-char SHAs) require exact match.
 * - A 7+ char short SHA matches a longer full SHA only via prefix match.
 */
export function sameCommit(aSha: string, bSha: string): boolean {
  if (aSha === "" || bSha === "") return false;
  if (aSha === bSha) return true;
  return aSha.length !== bSha.length && aSha.length >= 7 && bSha.length >= 7 &&
    (aSha.startsWith(bSha) || bSha.startsWith(aSha));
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
  return verdict === "supports" && (
    headSha === "" ||
    (commitId !== ""
      ? !sameCommit(commitId, headSha)
      : (updatedAt === "" || headCommittedAt === "")) ||
    (updatedAt !== "" && headCommittedAt !== "" && updatedAt < headCommittedAt)
  );
}

function extractOpening(body: string): string {
  const nl1 = body.indexOf("\n");
  if (nl1 < 0) return body;
  const first = body.slice(0, nl1).trim();
  const rest = body.slice(nl1 + 1).trim();
  const nl2 = rest.indexOf("\n");
  const second = (nl2 >= 0 ? rest.slice(0, nl2) : rest).trim();
  if (first === "") return second;
  if (
    second !== "" &&
    !second.startsWith(">") &&
    first.length < 48 &&
    !first.endsWith(".")
  ) {
    return `${first}\n${second}`;
  }
  return first;
}

function classifyReviewVerdict(
  state: string,
  bodyExcerpt: string,
): AstraVerdict {
  const st = state.toUpperCase();
  if (st === "CHANGES_REQUESTED") return "holds";
  if (st === "DISMISSED") return "reviewed";
  const body = normalizeBody(bodyExcerpt);
  if (matchesHoldOrNegation(body)) return "holds";
  if (matchesSupports(extractOpening(body))) return "supports";
  return st === "APPROVED" ? "supports" : "reviewed";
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
  conflictNote: string,
): PrAstraSummary {
  const stale = conflictNote !== "" ||
    isAstraVerdictStale(
      rawVerdict,
      updatedAt,
      commitId,
      headSha,
      headCommittedAt,
    );
  return {
    verdict: stale && rawVerdict === "supports" ? "reviewed" : rawVerdict,
    summary: conflictNote !== ""
      ? (summary !== "" ? `${conflictNote} · ${summary}` : conflictNote)
      : summary,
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
  const nl = body.indexOf("\n");
  const line = (nl >= 0 ? body.slice(0, nl) : body).trim();
  const text = truncateText(line || body, 180);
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
  conflictNote: string,
): PullRequestReadiness {
  const astra = finalizeAstra(
    row.astraVerdict,
    row.astraSummary,
    row.astraUpdatedAt,
    row.astraUrl,
    row.astraCommitId,
    row.headSha,
    row.headCommittedAt,
    conflictNote,
  );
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
    astra,
    source: "snapshot",
  };
}

function preferSnapAstra(
  snapVerdict: AstraVerdict,
  snapUpdatedAt: string,
  top: GithubStoreReview | undefined,
): boolean {
  if (snapVerdict === "none") return false;
  if (top === undefined) return true;
  if (snapUpdatedAt !== "" && snapUpdatedAt > top.submittedAt) return true;
  return snapUpdatedAt === top.submittedAt && snapVerdict === "holds";
}

function mergeTrack(headRef: string, snapTrack: TrackId): TrackId {
  const liveTrack = inferTrackFromBranch(headRef, "overlap");
  return liveTrack === "overlap" ? snapTrack : liveTrack;
}

function snapNewer(row: GithubStorePr, snap: SnapshotPrRow): boolean {
  if (snap.headCommittedAt !== "" && row.headCommittedAt !== "") {
    if (snap.headCommittedAt !== row.headCommittedAt) {
      return snap.headCommittedAt > row.headCommittedAt;
    }
  }
  return snap.updatedAt > row.updatedAt;
}

function preferSnapRow(row: GithubStorePr, snap: SnapshotPrRow): boolean {
  return !sameCommit(row.headSha, snap.headSha)
    ? snapNewer(row, snap)
    : snap.updatedAt > row.updatedAt;
}

function adaptLiveRow(
  row: GithubStorePr,
  snapshotRows: readonly SnapshotPrRow[],
): PullRequestReadiness {
  const url = isSafeHttpUrl(row.htmlUrl) ? row.htmlUrl.trim() : "";
  const top = latestAstraReview(row.reviews);
  const snap = snapshotRows.find((s) => s.key === storePrKey(row));
  const hasConflict = snap !== undefined &&
    !sameCommit(row.headSha, snap.headSha);
  const headSha = !hasConflict && snap !== undefined
    ? (row.headSha || snap.headSha)
    : row.headSha;
  const headCommittedAt = !hasConflict && snap !== undefined
    ? maxStr(row.headCommittedAt, snap.headCommittedAt)
    : row.headCommittedAt;
  const sa = !hasConflict && snap !== undefined &&
      preferSnapAstra(snap.astraVerdict, snap.astraUpdatedAt, top)
    ? snap
    : undefined;
  const rawVerdict: AstraVerdict = sa?.astraVerdict ??
    (top !== undefined
      ? classifyReviewVerdict(top.state, top.bodyExcerpt)
      : "none");
  const astra = finalizeAstra(
    rawVerdict,
    sa?.astraSummary ??
      (top !== undefined
        ? reviewSummaryText(rawVerdict, top.bodyExcerpt, top.login)
        : ""),
    sa?.astraUpdatedAt ?? top?.submittedAt ?? "",
    sa?.astraUrl ?? (top !== undefined ? url : ""),
    sa?.astraCommitId ?? top?.commitId ?? "",
    headSha,
    headCommittedAt,
    hasConflict ? "Source head mismatch" : snap !== undefined &&
        (snap.updatedAt === row.updatedAt || snap.updatedAt === "") &&
        (snap.state !== "open" || snap.isDraft ||
          snap.checkRollup !== "success" ||
          snap.cubicThreadsUnknown || snap.cubicUnresolvedThreads !== 0)
      ? "Snapshot status disagrees"
      : "",
  );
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
    updatedAt: snap !== undefined
      ? maxStr(row.updatedAt, snap.updatedAt)
      : row.updatedAt,
    mergedAt: row.mergedAt,
    track: snap !== undefined
      ? mergeTrack(row.headRef, snap.track)
      : inferTrackFromBranch(row.headRef, "overlap"),
    mergeable: !hasConflict && snap !== undefined && snap.mergeable !== ""
      ? snap.mergeable
      : "UNKNOWN",
    reviewDecision: top !== undefined ? top.state.toUpperCase() : "",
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

export function mergePullRequests(
  storePrs: readonly GithubStorePr[],
  snapshotRows: readonly SnapshotPrRow[],
): PullRequestReadiness[] {
  const mergedLive = storePrs
    .filter((row) => {
      const snap = snapshotRows.find((s) => s.key === storePrKey(row));
      return snap === undefined || !preferSnapRow(row, snap);
    })
    .map((row) => adaptLiveRow(row, snapshotRows));
  const snapRows = snapshotRows
    .filter((snap) => {
      const live = storePrs.find((r) => storePrKey(r) === snap.key);
      return live === undefined || preferSnapRow(live, snap);
    })
    .map((row) => {
      const conflict = storePrs.some((r) =>
        storePrKey(r) === row.key && !sameCommit(r.headSha, row.headSha)
      );
      return snapshotRowToReadiness(
        row,
        conflict ? "Source head mismatch" : "",
      );
    });
  return mergedLive.concat(snapRows).toSorted((a, b) =>
    a.updatedAt > b.updatedAt ? -1 : a.updatedAt < b.updatedAt ? 1 : 0
  );
}

function isSnapReady(row: SnapshotPrRow): boolean {
  return row.state === "open" &&
    !row.isDraft &&
    row.checkRollup === "success" &&
    !row.cubicThreadsUnknown &&
    row.cubicUnresolvedThreads === 0 &&
    row.mergeable !== "CONFLICTING" &&
    row.astraVerdict === "supports" &&
    !isAstraVerdictStale(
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
  const snap = snapshotRows.find((s) => s.key === storePrKey(row));
  if (
    snap !== undefined && (
      !sameCommit(row.headSha, snap.headSha) ||
      snap.mergeable === "CONFLICTING" ||
      snap.updatedAt > row.updatedAt
    )
  ) {
    return false;
  }
  const snapBlocks = snap !== undefined &&
    (snap.updatedAt === row.updatedAt || snap.updatedAt === "") &&
    (snap.state !== "open" || snap.isDraft ||
      snap.checkRollup !== "success" ||
      snap.cubicThreadsUnknown || snap.cubicUnresolvedThreads !== 0);
  const top = latestAstraReview(row.reviews);
  const headSha = snap !== undefined
    ? (row.headSha || snap.headSha)
    : row.headSha;
  const headCommittedAt = snap !== undefined
    ? maxStr(row.headCommittedAt, snap.headCommittedAt)
    : row.headCommittedAt;
  if (snapBlocks) return false;
  const sa = snap !== undefined &&
      preferSnapAstra(snap.astraVerdict, snap.astraUpdatedAt, top)
    ? snap
    : undefined;
  const verdict: AstraVerdict = sa?.astraVerdict ??
    (top !== undefined
      ? classifyReviewVerdict(top.state, top.bodyExcerpt)
      : "none");
  if (verdict !== "supports") return false;
  return !isAstraVerdictStale(
    verdict,
    sa?.astraUpdatedAt ?? top?.submittedAt ?? "",
    sa?.astraCommitId ?? top?.commitId ?? "",
    headSha,
    headCommittedAt,
  );
}

export function countReadyPrs(
  storePrs: readonly GithubStorePr[],
  snapshotRows: readonly SnapshotPrRow[],
): number {
  return storePrs.filter((row) => isLiveReady(row, snapshotRows)).length +
    snapshotRows.filter((snap) =>
      isSnapReady(snap) &&
      !storePrs.some((r) =>
        storePrKey(r) === snap.key &&
        !(sameCommit(r.headSha, snap.headSha) && snap.updatedAt > r.updatedAt)
      )
    ).length;
}
