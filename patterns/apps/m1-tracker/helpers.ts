/**
 * Pure domain helpers (theme pills, labels, parsers, Topics rollups, decisions)
 * for the Artifacts M1 Project Tracker (Compiled Row v2).
 */

import type {
  AstraVerdict,
  DecisionRow,
  DecisionStatus,
  MilestoneTrack,
  PriorityLevel,
  RunScorecardRow,
  StepStatus,
  TopicRollupRow,
  TopicsBoardActivityRow,
  TopicSnapshotRow,
  TrackedTopicRow,
  TrackId,
} from "./types.ts";

export type SemanticTone = "green" | "yellow" | "orange" | "red" | "neutral";

const PILL_BASE =
  "display: inline-flex; align-items: center; gap: 4px; padding: 3px 10px; border-radius: 9999px; font-family: system-ui, -apple-system, sans-serif; font-size: 0.85rem; font-weight: 600; line-height: 1.25; white-space: nowrap;";

export const PILL_NEUTRAL =
  "display: inline-flex; align-items: center; gap: 4px; padding: 3px 10px; border-radius: 9999px; font-family: system-ui, -apple-system, sans-serif; font-size: 0.85rem; font-weight: 600; line-height: 1.25; white-space: nowrap;background-color: #f1f5f9; color: #475569; border: 1px solid #cbd5e1;";
export const PILL_GREEN =
  "display: inline-flex; align-items: center; gap: 4px; padding: 3px 10px; border-radius: 9999px; font-family: system-ui, -apple-system, sans-serif; font-size: 0.85rem; font-weight: 600; line-height: 1.25; white-space: nowrap;background-color: rgba(33, 193, 123, 0.16); color: #166534; border: 1px solid #21c17b;";

export function semanticPillStyle(tone: SemanticTone): string {
  if (tone === "green") {
    return PILL_BASE +
      "background-color: rgba(33, 193, 123, 0.16); color: #166534; border: 1px solid #21c17b;";
  }
  if (tone === "yellow") {
    return PILL_BASE +
      "background-color: rgba(229, 161, 38, 0.20); color: #854d0e; border: 1px solid #e5a126;";
  }
  if (tone === "orange") {
    return PILL_BASE +
      "background-color: rgba(252, 133, 109, 0.20); color: #9a3412; border: 1px solid #f97316;";
  }
  if (tone === "red") {
    return PILL_BASE +
      "background-color: rgba(255, 96, 87, 0.16); color: #991b1b; border: 1px solid #ff6057;";
  }
  return PILL_BASE +
    "background-color: #f1f5f9; color: #475569; border: 1px solid #cbd5e1;";
}

export function trackLabel(track: string): string {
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
  return /^https?:\/\/\S+$/i.test(value.trim());
}

export function inferTrackFromBranch(
  headRefName: string,
  fallback: TrackId,
): TrackId {
  const lower = headRefName.toLowerCase();
  if (lower.includes("m1-s1-") || lower.includes("row-s1")) return "s1";
  if (lower.includes("m1-s2-") || lower.includes("row-s2")) return "s2";
  if (
    lower.includes("m1-s3-") || lower.includes("row-s3") ||
    lower.includes("row-github-store")
  ) return "s3";
  if (
    lower.startsWith("m0-") || lower.includes("/m0-") ||
    lower.includes("row-m0")
  ) return "m0";
  return fallback;
}

// ---------------------------------------------------------------------------
// Watershed Topics Board Rollup & Decision Ordering
// ---------------------------------------------------------------------------

export function normalizeEpochMs(raw: number): number {
  if (raw <= 0) return 0;
  return raw < 100_000_000_000 ? raw * 1000 : raw;
}

export function buildTopicRollups(
  tracked: readonly TrackedTopicRow[],
  activityRows: readonly TopicsBoardActivityRow[],
  snapshotRows: readonly TopicSnapshotRow[],
): TopicRollupRow[] {
  return tracked.map((entry) => {
    const act = activityRows.find((r) => r.number === entry.number);
    const snap = snapshotRows.find((r) => r.number === entry.number);
    return {
      number: entry.number,
      label: entry.label,
      role: entry.role,
      liveConnected: act !== undefined,
      snapshotAvailable: snap !== undefined,
      liveTitle: (act?.title || snap?.title) || `top/${entry.number}`,
      liveAuthor: act?.author || snap?.author || "",
      commentCount: act?.count ?? snap?.commentCount ?? 0,
      lastActivityMs: normalizeEpochMs(
        act?.activity ?? snap?.lastActivityMs ?? 0,
      ),
      bodySnippet: snap?.bodySnippet ?? "",
    };
  });
}

export function decisionStatusRank(status: DecisionStatus): number {
  if (status === "open") return 0;
  if (status === "deferred") return 1;
  return 2;
}

export function sortDecisions(rows: readonly DecisionRow[]): DecisionRow[] {
  return rows.toSorted((a, b) => {
    const ra = decisionStatusRank(a.status);
    const rb = decisionStatusRank(b.status);
    if (ra !== rb) return ra - rb;
    return normalizeEpochMs(b.updatedAt) - normalizeEpochMs(a.updatedAt);
  });
}

// ---------------------------------------------------------------------------
// Formatting & Parsing
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Scorecard Grouping (Latest Per Track + Expandable History)
// ---------------------------------------------------------------------------

function isoDateKey(value: string): string {
  const trimmed = value.trim();
  if (/^\d{4}-\d{2}-\d{2}$/.test(trimmed)) return trimmed;
  if (/^\d{4}-\d{2}-\d{2}T/.test(trimmed)) return trimmed.slice(0, 10);
  return "";
}

function isScorecardStrictlyNewer(
  other: RunScorecardRow,
  candidate: RunScorecardRow,
): boolean {
  // Strict total order on (isoDateKey, updatedAt, id): valid ISO dates always
  // sort ahead of free-form dates (""), preventing cycles when formats mix.
  const otherDate = isoDateKey(other.date);
  const candidateDate = isoDateKey(candidate.date);
  if (otherDate !== candidateDate) {
    return otherDate > candidateDate;
  }
  if (other.updatedAt !== candidate.updatedAt) {
    return other.updatedAt > candidate.updatedAt;
  }
  return other.id > candidate.id;
}

export function isLatestScorecardForTrack(
  rows: readonly RunScorecardRow[],
  candidate: RunScorecardRow,
): boolean {
  return !rows.some(
    (other) =>
      other.track === candidate.track &&
      isScorecardStrictlyNewer(other, candidate),
  );
}

export function isEarlierScorecardForTrack(
  rows: readonly RunScorecardRow[],
  candidate: RunScorecardRow,
  expandedTrack: string,
): boolean {
  return (
    expandedTrack !== "" &&
    candidate.track === expandedTrack &&
    !isLatestScorecardForTrack(rows, candidate)
  );
}

export function countEarlierScorecards(
  rows: readonly RunScorecardRow[],
  track: string,
): number {
  const total = rows.filter((row) => row.track === track).length;
  return total > 1 ? total - 1 : 0;
}
