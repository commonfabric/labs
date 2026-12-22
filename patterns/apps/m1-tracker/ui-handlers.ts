/**
 * Lean scalar session navigation, filter, and editor draft handlers bound
 * directly on the root `M1Tracker` pattern.
 */

import { type AdmitsSender, handler } from "@commonfabric/pattern-language";
import type { ActiveViewId, M1TrackerState } from "./types.ts";

export type CfInputEvent = { detail: { value: string } };
export type SelectChangeEvent = { value: string };

export const selectViewHandler = handler<
  AdmitsSender<{ view: ActiveViewId }>,
  Pick<
    M1TrackerState,
    "activeView" | "draftId" | "draftStatus" | "draftNote"
  >
>(({ view }, state) => {
  if (
    view === "matrix" || view === "prs" || view === "topics" ||
    view === "decisions"
  ) {
    if (state.activeView !== view) {
      state.activeView = view;
      state.draftId = "";
      state.draftStatus = "";
      state.draftNote = "";
    }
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

export const toggleEditorHandler = handler<
  { id: string; status: string; note: string },
  Pick<
    M1TrackerState,
    "activeView" | "draftId" | "draftStatus" | "draftNote" | "prAnnotations"
  >
>(({ id, status, note }, s) => {
  s.draftId = id;
  if (id === "") {
    s.draftStatus = "";
    s.draftNote = "";
    return;
  }
  if (s.activeView === "prs" && status === "" && note === "") {
    let foundStatus = "normal";
    let foundNote = "";
    for (const a of s.prAnnotations) {
      if (a.key === id) {
        foundStatus = `${a.priority}`;
        foundNote = a.note;
      }
    }
    s.draftStatus = foundStatus;
    s.draftNote = foundNote;
    return;
  }
  s.draftStatus = status;
  s.draftNote = note;
});

export const setDraftIdHandler = handler<
  CfInputEvent,
  Pick<M1TrackerState, "draftId">
>(({ detail }, s) => {
  s.draftId = detail.value;
});

export const setDraftStatusHandler = handler<
  CfInputEvent,
  Pick<M1TrackerState, "draftStatus">
>(({ detail }, s) => {
  s.draftStatus = detail.value;
});

export const setDraftNoteHandler = handler<
  CfInputEvent,
  Pick<M1TrackerState, "draftNote">
>(({ detail }, s) => {
  s.draftNote = detail.value;
});
