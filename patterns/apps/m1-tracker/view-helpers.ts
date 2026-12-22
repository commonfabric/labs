/**
 * View-layer filtering and cross-space reader helpers for the Artifacts M1
 * Project Tracker.
 */

import {
  isUnavailable,
  type Principal,
  principalOf,
} from "@commonfabric/pattern-language";
import { isSafeHttpUrl } from "./helpers.ts";
import type {
  ActiveViewId,
  DecisionValue,
  GithubStorePr,
  M1TrackerState,
  MilestoneStep,
  PrAnnotationRow,
  PriorityLevel,
  PullRequestReadiness,
  TopicQuestionRow,
  TopicRollupRow,
} from "./types.ts";

export function editorWrapStyle(open: boolean): string {
  return open ? "display:block;" : "display:none;";
}

export function tabVariant(
  active: ActiveViewId,
  target: ActiveViewId,
): "solid" | "outline" {
  return active === target ? "solid" : "outline";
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

export function matchesTopicQuestion(
  q: TopicQuestionRow,
  needle: string,
): boolean {
  if (needle === "") return true;
  return `top/${q.topicNumber} ${q.question} ${q.note}`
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

export function escapeMarkdownText(text: string): string {
  return text
    .replace(/[\\`*_\[\]\{\}\(\)#+.!\|>~\-]/g, "\\$&")
    .replace(/\r?\n/g, " ");
}

export function formatLiveTopicsMarkdown(
  activityRows: readonly { number: number; title: string; count: number }[],
): string {
  if (activityRows.length === 0) return "";
  return activityRows
    .slice(0, 12)
    .map((a) =>
      `- **top/${a.number}** — ${
        escapeMarkdownText(a.title)
      } · ${a.count} comments`
    )
    .join("\n");
}

export function stepMetaText(
  linkedPrs: readonly string[],
  note: string,
): string {
  const prs = linkedPrs.length > 0 ? `PRs: ${linkedPrs.join(" · ")}` : "";
  if (prs !== "" && note !== "") return `${prs} — ${note}`;
  return prs !== "" ? prs : note;
}

export function ciBadgeText(rollup: string, failedCount: number): string {
  return failedCount > 0
    ? `CI: ${rollup} (${failedCount} red)`
    : `CI: ${rollup}`;
}

export function prMetaText(
  failedChecks: readonly string[],
  astraSummary: string,
  note: string,
): string {
  const p1 = failedChecks.length > 0
    ? `Failed: ${failedChecks.join(", ")}`
    : "";
  const p2 = astraSummary !== "" ? `Astra: ${astraSummary}` : "";
  const p3 = note !== "" ? `Note: ${note}` : "";
  const a = p1 !== "" && p2 !== "" ? `${p1} · ${p2}` : p1 !== "" ? p1 : p2;
  return a !== "" && p3 !== "" ? `${a} · ${p3}` : a !== "" ? a : p3;
}

export function decisionMetaText(
  context: string,
  recommendation: string,
  relatedRef: string,
  decisionNote: string,
): string {
  const p2 = recommendation !== "" ? `Recommendation: ${recommendation}` : "";
  const p3 = relatedRef !== "" ? `Refs: ${relatedRef}` : "";
  const p4 = decisionNote !== "" ? `Decision: ${decisionNote}` : "";
  const a = context !== "" && p2 !== ""
    ? `${context} · ${p2}`
    : context !== ""
    ? context
    : p2;
  const b = a !== "" && p3 !== "" ? `${a} · ${p3}` : a !== "" ? a : p3;
  return b !== "" && p4 !== "" ? `${b} · ${p4}` : b !== "" ? b : p4;
}

export function formatLiveStoreMarkdown(
  rows: readonly GithubStorePr[],
): string {
  if (rows.length === 0) return "No PRs currently in `cf-github-store`.";
  return rows.map((r) => {
    const key = `${r.repo || "commonfabric/cfs"}#${r.number}`;
    const ref = isSafeHttpUrl(r.htmlUrl) ? `[${key}](${r.htmlUrl})` : key;
    const cubic = r.cubicThreadsUnknown
      ? "unknown"
      : r.cubicUnresolvedThreads > 0
      ? `${r.cubicUnresolvedThreads} unresolved`
      : r.cubicSignedOff
      ? "signed off"
      : "0 unresolved";
    return `- ${ref} — ${
      escapeMarkdownText(r.title)
    } · CI: \`${r.checkRollup}\` · Cubic: ${cubic}`;
  }).join("\n");
}
