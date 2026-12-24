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
  TopicQuestionRow,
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
  return text.replace(/[\\`*_\[\]\(\)\r\n]/g, " ");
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

function joinTwo(a: string, b: string): string {
  if (a === "") return b;
  if (b === "") return a;
  return `${a} · ${b}`;
}

export function prMetaText(
  failedChecks: readonly string[],
  astraSummary: string,
  note: string,
): string {
  const f = failedChecks.length > 0 ? `Failed: ${failedChecks.join(", ")}` : "";
  const a = astraSummary !== "" ? `Astra: ${astraSummary}` : "";
  const n = note !== "" ? `Note: ${note}` : "";
  const fa = joinTwo(f, a);
  return joinTwo(fa, n);
}

export function decisionMetaText(
  context: string,
  recommendation: string,
  relatedRef: string,
  decisionNote: string,
): string {
  const r = recommendation !== "" ? `Recommendation: ${recommendation}` : "";
  const rf = relatedRef !== "" ? `Refs: ${relatedRef}` : "";
  const dn = decisionNote !== "" ? `Decision: ${decisionNote}` : "";
  const cr = joinTwo(context, r);
  const rd = joinTwo(rf, dn);
  return joinTwo(cr, rd);
}

export function formatLiveStoreMarkdown(
  rows: readonly GithubStorePr[],
): string {
  if (rows.length === 0) return "No PRs currently in `cf-github-store`.";
  return rows.map((r) => {
    const key = `${r.repo || "commonfabric/cfs"}#${r.number}`;
    const ref = isSafeHttpUrl(r.htmlUrl)
      ? `[**${key}**](${r.htmlUrl})`
      : `**${key}**`;
    const state = r.merged
      ? "merged"
      : r.draft
      ? "draft"
      : r.state.toLowerCase();
    const cubic = r.cubicThreadsUnknown
      ? "unknown"
      : r.cubicUnresolvedThreads === 0 && r.cubicSignedOff
      ? "signed off"
      : `${r.cubicUnresolvedThreads} unresolved`;
    return `- ${ref} — ${
      escapeMarkdownText(r.title)
    } · \`${state}\` · CI: \`${r.checkRollup.toLowerCase()}\` · Cubic: ${cubic}`;
  }).join("\n");
}

export function readTopicsLive(
  board: M1TrackerState["topicsBoard"],
): boolean {
  return board !== undefined && !isUnavailable(board.revision);
}

export function readTopicsRevision(
  board: M1TrackerState["topicsBoard"],
): number {
  if (board === undefined) return 0;
  const rev = board.revision;
  return isUnavailable(rev) ? 0 : rev;
}

export function readGithubStoreLive(
  store: M1TrackerState["githubStore"],
): boolean {
  if (store === undefined) return false;
  const avail = store.available;
  return !isUnavailable(avail) && avail === true &&
    !isUnavailable(store.pullRequestItems);
}

export function readEvalRunStoreLive(
  store: M1TrackerState["evalRunStore"],
): boolean {
  if (store === undefined) return false;
  return !isUnavailable(store.runCount) &&
    !isUnavailable(store.latestSummaryMarkdown);
}

export function readEvalRunCount(
  store: M1TrackerState["evalRunStore"],
): number {
  if (store === undefined) return 0;
  const count = store.runCount;
  return isUnavailable(count) ? 0 : count;
}

export function readEvalRunSummaryMarkdown(
  store: M1TrackerState["evalRunStore"],
): string {
  if (store === undefined) return "";
  const md = store.latestSummaryMarkdown;
  return isUnavailable(md) ? "" : md;
}
