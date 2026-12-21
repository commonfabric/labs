/**
 * View-layer filtering and cross-space reader helpers for the Artifacts M1
 * Project Tracker.
 */

import {
  isUnavailable,
  type Principal,
  principalOf,
} from "@commonfabric/pattern-language";
import { formatEpochDay, isSafeHttpUrl, normalizeEpochMs } from "./helpers.ts";
import type {
  ActiveViewId,
  DecisionValue,
  GithubStorePr,
  M1TrackerState,
  MilestoneStep,
  MilestoneTrack,
  PrAnnotationRow,
  PrBucket,
  PriorityLevel,
  PullRequestReadiness,
  RunScorecardRow,
  TopicRollupRow,
  TopicsBoardActivityRow,
} from "./types.ts";

export function tabVariant(
  active: ActiveViewId,
  target: ActiveViewId,
): "solid" | "outline" {
  return active === target ? "solid" : "outline";
}

export function tabColor(
  active: ActiveViewId,
  target: ActiveViewId,
): "primary" | "neutral" {
  return active === target ? "primary" : "neutral";
}

export function viewerDisplayName(
  profile: M1TrackerState["profile"],
  viewer: Principal,
): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === viewer
    ? record.displayName
    : "";
}

export function latestScorecardForTrack(
  scorecards: readonly RunScorecardRow[],
  track: MilestoneTrack,
): RunScorecardRow | undefined {
  return scorecards
    .filter((sc) => sc.track === track)
    .toSorted((a, b) => b.updatedAt - a.updatedAt)
    .at(0);
}

export function matchesStep(
  step: MilestoneStep,
  trackFilter: string,
  needle: string,
): boolean {
  if (trackFilter !== "all" && step.track !== trackFilter) return false;
  if (needle === "") return true;
  return `${step.id} ${step.title} ${step.description} ${step.note} ${
    step.linkedPrs.join(" ")
  }`.toLowerCase().includes(needle);
}

export function findAnnotation(
  annotations: readonly PrAnnotationRow[],
  key: string,
): { priority: PriorityLevel; note: string } {
  const row = annotations.find((a) => a.key === key);
  return { priority: row?.priority ?? "normal", note: row?.note ?? "" };
}

export function matchesPr(
  pr: PullRequestReadiness,
  trackFilter: string,
  needle: string,
  note: string,
): boolean {
  if (trackFilter !== "all" && pr.track !== trackFilter) return false;
  if (needle === "") return true;
  return `${pr.key} ${pr.title} ${pr.author} ${pr.headRefName} ${pr.astra.summary} ${note}`
    .toLowerCase()
    .includes(needle);
}

export function matchesTopic(topic: TopicRollupRow, needle: string): boolean {
  if (needle === "") return true;
  return `top/${topic.number} ${topic.label} ${topic.role} ${topic.liveTitle} ${topic.bodySnippet}`
    .toLowerCase()
    .includes(needle);
}

export function matchesDecision(
  d: DecisionValue,
  trackFilter: string,
  needle: string,
): boolean {
  if (trackFilter !== "all" && d.track !== trackFilter) return false;
  if (needle === "") return true;
  return `${d.title} ${d.context} ${d.recommendation} ${d.decisionNote} ${d.relatedRef}`
    .toLowerCase()
    .includes(needle);
}

export function formatLiveTopicsMarkdown(
  activity: readonly TopicsBoardActivityRow[],
  utcDay: number,
): string {
  if (activity.length === 0) return "No topics found on bound board.";
  return activity.slice(0, 12).map((t) =>
    `- **top/${t.number}** — **${t.title}** · ${t.count} comments · by ${
      t.author || "team"
    } · ${formatEpochDay(normalizeEpochMs(t.activity), utcDay)}`
  ).join("\n");
}

export function formatLiveStoreMarkdown(
  rows: readonly GithubStorePr[],
): string {
  if (rows.length === 0) return "No PRs currently in `cf-github-store`.";
  return rows.map((r) => {
    const key = `${r.repo || "commonfabric/cfs"}#${r.number}`;
    const ref = isSafeHttpUrl(r.htmlUrl) ? `[${key}](${r.htmlUrl})` : key;
    const cubic = r.cubicUnresolvedThreads > 0
      ? `${r.cubicUnresolvedThreads} unresolved`
      : r.cubicSignedOff
      ? "signed off"
      : "0 unresolved";
    return `- ${ref} — ${r.title} · CI: \`${r.checkRollup}\` · Cubic: ${cubic}`;
  }).join("\n");
}

export function bucketTitle(bucket: PrBucket): string {
  if (bucket === "ready") {
    return "Ready to Merge (CI green + Astra supports + Cubic clear)";
  }
  if (bucket === "in-review") return "In Review / Fixing";
  return "Recently Merged / Closed";
}
