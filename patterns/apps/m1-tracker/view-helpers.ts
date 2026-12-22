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

export function filteredSectionHeading(
  label: string,
  shown: number,
  total: number,
  emptyMsg: string,
  noMatchMsg: string,
): string {
  if (total === 0) return `${label} (0) — ${emptyMsg}`;
  if (shown === 0) return `${label} (0 of ${total}) — ${noMatchMsg}`;
  return shown !== total
    ? `${label} (${shown} of ${total})`
    : `${label} (${total})`;
}

export function editorWrapStyle(open: boolean): string {
  return open ? "display:block;" : "display:none;";
}

export function quickAddHeading(view: ActiveViewId): string {
  if (view === "prs") return "Watch PR:";
  if (view === "topics") return "Track Topic / Pin Question:";
  return "Add Decision:";
}

export function quickAddPlaceholderA(view: ActiveViewId): string {
  if (view === "prs") return "commonfabric/cfs#12852";
  if (view === "topics") return "Topic # (e.g. 4271)";
  return "Decision title";
}

export function quickAddPlaceholderB(view: ActiveViewId): string {
  if (view === "prs") return "Reason to watch...";
  if (view === "topics") return "Label or question...";
  return "Context...";
}

export function quickAddPlaceholderC(view: ActiveViewId): string {
  return view === "topics" ? "Role or note..." : "Recommendation...";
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
    const ref = isSafeHttpUrl(r.htmlUrl) ? `[${key}](${r.htmlUrl})` : key;
    const state = r.merged
      ? "merged"
      : r.state.toLowerCase() === "closed"
      ? "closed"
      : r.draft
      ? "draft"
      : "open";
    const sha = r.headSha !== "" ? r.headSha.slice(0, 7) : "unknown";
    const cubic = r.cubicThreadsUnknown
      ? "unknown"
      : r.cubicUnresolvedThreads > 0
      ? `${r.cubicUnresolvedThreads} unresolved`
      : r.cubicSignedOff
      ? "signed off"
      : "0 unresolved";
    return `- ${ref} (\`${sha}\`) — ${
      escapeMarkdownText(r.title)
    } · state: \`${state}\` · CI: \`${r.checkRollup.toLowerCase()}\` · Cubic: ${cubic}`;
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
  return board !== undefined && !isUnavailable(board.revision)
    ? board.revision
    : 0;
}

export function readGithubStoreLive(
  store: M1TrackerState["githubStore"],
): boolean {
  return store !== undefined &&
    !isUnavailable(store.available) &&
    store.available === true &&
    !isUnavailable(store.pullRequestItems);
}
