/**
 * Session navigation, filter, and required-field UI handlers for the 3 verbs
 * whose public CLI APIs accept optional fields (`setStepStatus`,
 * `addWatchedPr`, `addDecision`). All other verbs share their handlers directly
 * with `mutations.ts`.
 */

import { type AdmitsSender, handler } from "@commonfabric/pattern-language";
import { parsePrUrlOrKey, parseStepStatus, parseTrackId } from "./helpers.ts";
import { stepActivityBody } from "./mutations.ts";
import type {
  ActiveViewId,
  M1TrackerState,
  StepStatus,
  TrackId,
} from "./types.ts";

export type CfInputEvent = { detail: { value: string } };
export type SelectChangeEvent = { value: string };

export const selectViewHandler = handler<
  AdmitsSender<{ view: ActiveViewId }>,
  Pick<M1TrackerState, "activeView">
>(({ view }, state) => {
  if (
    view === "matrix" || view === "prs" || view === "topics" ||
    view === "decisions"
  ) {
    state.activeView = view;
  }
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
>(({ stepId: rawStepId, status, note }, state, { issuer, time }) => {
  const stepId = rawStepId.trim();
  const parsedStatus = parseStepStatus(status);
  if (stepId === "" || parsedStatus === undefined) return;
  const existing = state.steps.find((s) => s.id === stepId);
  if (existing === undefined) return;
  existing.status = parsedStatus;
  existing.note = note.trim();
  existing.updatedAt = time;
  state.activity.push({
    body: stepActivityBody(stepId, parsedStatus),
    actor: issuer,
    at: time,
  });
});

export const uiAddWatchedPrHandler = handler<
  { pr: string; track: TrackId; reason: string },
  Pick<M1TrackerState, "watchedPrs" | "activity">
>(({ pr, track: rawTrack, reason: rawReason }, state, { issuer, time }) => {
  const parsed = parsePrUrlOrKey(pr);
  const parsedTrack = parseTrackId(rawTrack);
  if (parsed === undefined || parsedTrack === undefined) return;
  const reason = rawReason.trim();
  const existing = state.watchedPrs.find((w) => w.key === parsed.key);
  if (existing !== undefined) {
    existing.track = parsedTrack;
    if (reason !== "") existing.reason = reason;
  } else {
    state.watchedPrs.push({
      key: parsed.key,
      repo: parsed.repo,
      number: parsed.number,
      track: parsedTrack,
      reason,
      addedAt: time,
    });
  }
  state.activity.push({
    body: `Added watched PR ${parsed.key}`,
    actor: issuer,
    at: time,
  });
});
