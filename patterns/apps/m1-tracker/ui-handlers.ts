/**
 * Session navigation, filter, and required-field UI verb handlers for the
 * Artifacts M1 Project Tracker.
 *
 * Sub-pattern `Verb` props use all-required record events so the IR verifier's
 * `EventBindingTarget::VerbRef` checks every field cleanly.
 */

import { type AdmitsSender, handler } from "@commonfabric/pattern-language";
import { parsePrUrlOrKey } from "./helpers.ts";
import type {
  ActiveViewId,
  DecisionStatus,
  M1TrackerState,
  PriorityLevel,
  StepStatus,
  TrackId,
} from "./types.ts";

export type CfInputEvent = { detail: { value: string } };
export type SelectChangeEvent = { value: string };

function mintId(prefix: string, time: number, rand: number): string {
  const suffix = Math.floor(rand * 1_000_000);
  return `${prefix}-${time}-${suffix}`;
}

export const selectViewHandler = handler<
  AdmitsSender<{ view: ActiveViewId }>,
  Pick<M1TrackerState, "activeView">
>(({ view }, state) => {
  state.activeView = view;
});

export const setTrackFilterHandler = handler<
  AdmitsSender<SelectChangeEvent>,
  Pick<M1TrackerState, "trackFilter">
>(({ value }, state) => {
  state.trackFilter = value || "all";
});

export const setSearchQueryHandler = handler<
  AdmitsSender<CfInputEvent>,
  Pick<M1TrackerState, "searchQuery">
>(({ detail }, state) => {
  state.searchQuery = detail.value;
});

export const quickUpdateStepHandler = handler<
  { stepId: string; status: StepStatus; note: string },
  Pick<M1TrackerState, "steps" | "activity">
>(({ stepId, status, note }, state, { issuer, time }) => {
  const existing = state.steps.find((s) => s.id === stepId);
  if (existing === undefined) return;
  existing.status = status;
  existing.note = note.trim();
  existing.updatedAt = time;
  state.activity.push({
    body: `Updated milestone step ${stepId} to ${status}`,
    actor: issuer,
    at: time,
  });
});

export const uiAnnotatePrHandler = handler<
  { key: string; priority: PriorityLevel; note: string },
  Pick<M1TrackerState, "prAnnotations" | "activity">
>(({ key: rawKey, priority, note }, state, { issuer, time }) => {
  const key = rawKey.trim();
  if (key === "") return;
  const existing = state.prAnnotations.find((a) => a.key === key);
  if (existing !== undefined) {
    existing.priority = priority;
    existing.note = note.trim();
    existing.updatedAt = time;
  } else {
    state.prAnnotations.push({
      key,
      priority,
      note: note.trim(),
      updatedAt: time,
    });
  }
  state.activity.push({
    body: `Annotated PR ${key}`,
    actor: issuer,
    at: time,
  });
});

export const uiAddWatchedPrHandler = handler<
  { pr: string; track: TrackId; reason: string },
  Pick<M1TrackerState, "watchedPrs" | "activity">
>(({ pr, track, reason }, state, { issuer, time }) => {
  const parsed = parsePrUrlOrKey(pr);
  if (parsed === undefined) return;
  const parsedKey = parsed.key;
  const parsedRepo = parsed.repo;
  const parsedNumber = parsed.number;
  const existing = state.watchedPrs.find((w) => w.key === parsedKey);
  if (existing !== undefined) {
    existing.track = track;
    if (reason.trim() !== "") existing.reason = reason.trim();
  } else {
    state.watchedPrs.push({
      key: parsedKey,
      repo: parsedRepo,
      number: parsedNumber,
      track,
      reason: reason.trim(),
      addedAt: time,
    });
  }
  state.activity.push({
    body: `Added watched PR ${parsedKey}`,
    actor: issuer,
    at: time,
  });
});

export const uiAddTopicHandler = handler<
  { number: number; label: string; role: string },
  Pick<M1TrackerState, "trackedTopics" | "activity">
>(({ number, label: rawLabel, role: rawRole }, state, { issuer, time }) => {
  if (!Number.isSafeInteger(number) || number < 1) return;
  const label = rawLabel.trim() || `top/${number}`;
  const role = rawRole.trim();
  const existing = state.trackedTopics.find((t) => t.number === number);
  if (existing !== undefined) {
    if (rawLabel.trim() !== "") existing.label = rawLabel.trim();
    if (role !== "") existing.role = role;
  } else {
    state.trackedTopics.push({ number, label, role, addedAt: time });
  }
  state.activity.push({
    body: `Tracked Watershed Topic top/${number}`,
    actor: issuer,
    at: time,
  });
});

export const uiAddTopicQuestionHandler = handler<
  { topicNumber: number; question: string; note: string },
  Pick<M1TrackerState, "topicQuestions" | "activity">
>(({ topicNumber, question: rawQ, note }, state, { issuer, time, random }) => {
  const question = rawQ.trim();
  if (
    !Number.isSafeInteger(topicNumber) || topicNumber < 1 || question === ""
  ) {
    return;
  }
  state.topicQuestions.push({
    id: mintId("tq", time, random()),
    topicNumber,
    question,
    status: "open",
    note: note.trim(),
    createdAt: time,
    updatedAt: time,
  });
  state.activity.push({
    body: `Added open question on top/${topicNumber}`,
    actor: issuer,
    at: time,
  });
});

export const uiAddDecisionHandler = handler<
  {
    title: string;
    track: TrackId;
    context: string;
    recommendation: string;
    relatedRef: string;
  },
  Pick<M1TrackerState, "decisions" | "activity">
>(
  (
    { title: rawTitle, track, context, recommendation, relatedRef },
    state,
    { issuer, time, random },
  ) => {
    const title = rawTitle.trim();
    if (title === "") return;
    state.decisions.push({
      id: mintId("dec", time, random()),
      title,
      track,
      context: context.trim(),
      recommendation: recommendation.trim(),
      status: "open",
      decisionNote: "",
      relatedRef: relatedRef.trim(),
      createdAt: time,
      updatedAt: time,
    });
    state.activity.push({
      body: `Added For-Gideon decision: ${title}`,
      actor: issuer,
      at: time,
    });
  },
);

export const uiUpdateDecisionHandler = handler<
  { decisionId: string; status: DecisionStatus; decisionNote: string },
  Pick<M1TrackerState, "decisions" | "activity">
>(({ decisionId, status, decisionNote }, state, { issuer, time }) => {
  const existing = state.decisions.find((d) => d.id === decisionId);
  if (existing === undefined) return;
  existing.status = status;
  existing.decisionNote = decisionNote.trim();
  existing.updatedAt = time;
  state.activity.push({
    body: `Marked decision "${existing.title}" as ${status}`,
    actor: issuer,
    at: time,
  });
});
