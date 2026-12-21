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
    .map((a) =>
      `- **top/${a.number}** — ${
        escapeMarkdownText(a.title)
      } · ${a.count} comments`
    )
    .join("\n");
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
