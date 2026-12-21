/**
 * Pure domain helpers (theme pills, labels, parsers, Topics rollups, decisions)
 * for the Artifacts M1 Project Tracker (Compiled Row v2).
 */

import type {
  AstraVerdict,
  CheckRollup,
  DecisionRow,
  DecisionStatus,
  DecisionValue,
  MilestoneTrack,
  PriorityLevel,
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
  "display: inline-flex; align-items: center; gap: 4px; padding: 3px 10px; border-radius: var(--cf-theme-border-radius-full); font-family: var(--cf-theme-font-family); font-size: 0.85rem; font-weight: 600; line-height: 1.25; white-space: nowrap;";

export function semanticPillStyle(tone: SemanticTone): string {
  if (tone === "green") {
    return PILL_BASE +
      "background-color: rgba(33, 193, 123, 0.16); color: var(--cf-theme-color-text); border: 1px solid var(--cf-theme-color-success);";
  }
  if (tone === "yellow") {
    return PILL_BASE +
      "background-color: rgba(229, 161, 38, 0.18); color: var(--cf-theme-color-text); border: 1px solid var(--cf-theme-color-warning);";
  }
  if (tone === "orange") {
    return PILL_BASE +
      "background-color: rgba(252, 133, 109, 0.18); color: var(--cf-theme-color-text); border: 1px solid var(--cf-theme-color-accent);";
  }
  if (tone === "red") {
    return PILL_BASE +
      "background-color: rgba(255, 96, 87, 0.16); color: var(--cf-theme-color-text); border: 1px solid var(--cf-theme-color-error);";
  }
  return PILL_BASE +
    "background-color: var(--cf-theme-color-surface-tertiary); color: var(--cf-theme-color-text-muted); border: 1px solid var(--cf-theme-color-border);";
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

export function parsePriorityLevel(value: string): PriorityLevel | undefined {
  if (value === "high") return "high";
  if (value === "normal") return "normal";
  if (value === "low") return "low";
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

export function astraVerdictLabel(
  verdict: AstraVerdict,
  stale: boolean,
): string {
  if (stale) return "Astra: stale review";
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
  if (
    /m1-s3-/.test(lower) || /row-s3/.test(lower) ||
    /row-github-store/.test(lower)
  ) return "s3";
  if (/(^|\/)m0-/.test(lower) || /row-m0/.test(lower)) return "m0";
  return fallback;
}

// ---------------------------------------------------------------------------
// Watershed Topics Board Rollup & Decision Ordering
// ---------------------------------------------------------------------------

export function normalizeEpochMs(raw: number): number {
  if (raw <= 0) return 0;
  return raw < 100_000_000_000 ? raw * 1000 : raw;
}

function firstNonEmpty(
  a: string,
  b: string,
  c: string,
  fallback: string,
): string {
  if (a !== "") return a;
  if (b !== "") return b;
  if (c !== "") return c;
  return fallback;
}

export function buildSingleTopicRollup(
  entry: TrackedTopicRow,
  activityRows: readonly TopicsBoardActivityRow[],
  topicRows: readonly TopicsBoardTopicRow[],
  snapshotRows: readonly TopicSnapshotRow[],
): TopicRollupRow {
  const act = activityRows.find((r) => r.number === entry.number);
  const topic = topicRows.find((r) => r.number === entry.number);
  const snap = snapshotRows.find((r) => r.number === entry.number);
  const actTitle = act !== undefined ? act.title : "";
  const actAuthor = act !== undefined ? act.author : "";
  const topTitle = topic !== undefined ? topic.title : "";
  const topAuthor = topic !== undefined ? topic.author : "";
  const topBody = topic !== undefined
    ? truncateText(topic.body + topic.continuation.join(""), 220)
    : "";
  const snapTitle = snap !== undefined ? snap.title : "";
  const snapAuthor = snap !== undefined ? snap.author : "";
  const snapSnippet = snap !== undefined ? snap.bodySnippet : "";
  return {
    number: entry.number,
    label: entry.label,
    role: entry.role,
    liveConnected: act !== undefined || topic !== undefined,
    snapshotAvailable: snap !== undefined,
    liveTitle: firstNonEmpty(
      actTitle,
      topTitle,
      snapTitle,
      `top/${entry.number}`,
    ),
    liveAuthor: firstNonEmpty(actAuthor, topAuthor, snapAuthor, ""),
    commentCount: act !== undefined
      ? act.count
      : (snap !== undefined ? snap.commentCount : 0),
    lastActivityMs: act !== undefined
      ? normalizeEpochMs(act.activity)
      : (snap !== undefined ? normalizeEpochMs(snap.lastActivityMs) : 0),
    bodySnippet: topBody !== "" ? topBody : snapSnippet,
  };
}

export function buildTopicRollups(
  tracked: readonly TrackedTopicRow[],
  activityRows: readonly TopicsBoardActivityRow[],
  topicRows: readonly TopicsBoardTopicRow[],
  snapshotRows: readonly TopicSnapshotRow[],
): TopicRollupRow[] {
  return tracked.map((entry) =>
    buildSingleTopicRollup(
      entry,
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
    .toSorted((a, b) => {
      const ra = decisionStatusRank(a.status);
      const rb = decisionStatusRank(b.status);
      return ra !== rb ? ra - rb : b.updatedAt - a.updatedAt;
    });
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
    const rest = trimmed.slice(lower.indexOf("github.com/") + 11);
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
      if (Number.isSafeInteger(num) && num > 0) {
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
    if (!Number.isSafeInteger(num) || num <= 0) return undefined;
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
