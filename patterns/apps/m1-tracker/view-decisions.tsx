// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** For-Gideon Decision Queue tab sub-pattern for M1Tracker. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  decisionStatusPillStyle,
  decisionStatusRank,
  parseDecisionStatus,
  parseTrackId,
  trackShortLabel,
} from "./helpers.ts";
import type { DecisionRow, DecisionStatus, TrackId } from "./types.ts";
import type { CfInputEvent, SelectChangeEvent } from "./ui-handlers.ts";
import { matchesDecision } from "./view-helpers.ts";

export interface DecisionsViewInput {
  decisions: DecisionRow[];
  canEdit: boolean;
  trackFilter: string;
  needle: string;
  addDecision: Verb<{
    title: string;
    track: TrackId;
    context: string;
    recommendation: string;
    relatedRef: string;
  }>;
  updateDecision: Verb<{
    decisionId: string;
    status: DecisionStatus;
    decisionNote: string;
  }>;
  editingDecisionId: PerSession<Default<string, "">>;
  draftDecisionStatus: PerSession<Default<DecisionStatus, "open">>;
  draftDecisionNote: PerSession<Default<string, "">>;
  decisionTitleDraft: PerSession<Default<string, "">>;
  decisionTrackDraft: PerSession<Default<TrackId, "overlap">>;
  decisionContextDraft: PerSession<Default<string, "">>;
  decisionRecDraft: PerSession<Default<string, "">>;
  decisionRefDraft: PerSession<Default<string, "">>;
}

const toggleDecisionEditor = handler<
  { decisionId: string; status: DecisionStatus; decisionNote: string },
  Pick<
    DecisionsViewInput,
    "editingDecisionId" | "draftDecisionStatus" | "draftDecisionNote"
  >
>(({ decisionId, status, decisionNote }, s) => {
  if (s.editingDecisionId === decisionId) {
    s.editingDecisionId = "";
    return;
  }
  s.draftDecisionStatus = status;
  s.draftDecisionNote = decisionNote;
  s.editingDecisionId = decisionId;
});

const onDecisionStatus = handler<
  SelectChangeEvent,
  Pick<DecisionsViewInput, "draftDecisionStatus">
>(({ value }, s) => {
  const ds = parseDecisionStatus(value);
  if (ds !== undefined) s.draftDecisionStatus = ds;
});

const onDecisionNote = handler<
  CfInputEvent,
  Pick<DecisionsViewInput, "draftDecisionNote">
>(({ detail }, s) => {
  s.draftDecisionNote = detail.value;
});

const onDecisionTitle = handler<
  CfInputEvent,
  Pick<DecisionsViewInput, "decisionTitleDraft">
>(({ detail }, s) => {
  s.decisionTitleDraft = detail.value;
});

const onDecisionTrack = handler<
  SelectChangeEvent,
  Pick<DecisionsViewInput, "decisionTrackDraft">
>(({ value }, s) => {
  const t = parseTrackId(value);
  if (t !== undefined) s.decisionTrackDraft = t;
});

const onDecisionContext = handler<
  CfInputEvent,
  Pick<DecisionsViewInput, "decisionContextDraft">
>(({ detail }, s) => {
  s.decisionContextDraft = detail.value;
});

const onDecisionRec = handler<
  CfInputEvent,
  Pick<DecisionsViewInput, "decisionRecDraft">
>(({ detail }, s) => {
  s.decisionRecDraft = detail.value;
});

const onDecisionRef = handler<
  CfInputEvent,
  Pick<DecisionsViewInput, "decisionRefDraft">
>(({ detail }, s) => {
  s.decisionRefDraft = detail.value;
});

export const DecisionsView = pattern((s: PatternState<DecisionsViewInput>) => {
  const openEditor = toggleDecisionEditor(s);
  const decisionStatusChange = onDecisionStatus(s);
  const decisionNoteInput = onDecisionNote(s);
  const decisionTitleInput = onDecisionTitle(s);
  const decisionTrackChange = onDecisionTrack(s);
  const decisionContextInput = onDecisionContext(s);
  const decisionRecInput = onDecisionRec(s);
  const decisionRefInput = onDecisionRef(s);

  return {
    [UI]: (
      <cf-vstack gap="4">
        <cf-card>
          <cf-vstack gap="3" style="padding:14px;">
            <cf-heading level={2} noMargin>
              For-Gideon Decision Queue ({s.decisions.length})
            </cf-heading>
            <cf-vstack gap="3">
              {s.decisions
                .filter((d) => matchesDecision(d, s.trackFilter, s.needle))
                .toSorted((a, b) =>
                  decisionStatusRank(a.status) !== decisionStatusRank(b.status)
                    ? decisionStatusRank(a.status) -
                      decisionStatusRank(b.status)
                    : b.updatedAt - a.updatedAt
                )
                .map((d) => {
                  const isEditing = s.editingDecisionId === d.id;
                  return (
                    <div style="padding:12px;border:1px solid #e5e7eb;border-radius:6px;">
                      <cf-vstack gap="2">
                        <cf-hstack
                          justify="between"
                          align="center"
                          gap="2"
                          style="flex-wrap:wrap;"
                        >
                          <cf-hstack gap="2" align="center" style="flex:1;">
                            <cf-badge
                              size="sm"
                              color="neutral"
                              variant="outline"
                            >
                              {trackShortLabel(d.track)}
                            </cf-badge>
                            <cf-text
                              variant="body-large"
                              style="font-weight:600;"
                            >
                              {d.title}
                            </cf-text>
                          </cf-hstack>
                          <cf-hstack gap="2" align="center">
                            <span style={decisionStatusPillStyle(d.status)}>
                              {d.status}
                            </span>
                            {s.canEdit && (
                              <cf-button
                                size="sm"
                                variant="outline"
                                aria-label={`Edit decision ${d.id}`}
                                onClick={() =>
                                  openEditor({
                                    decisionId: d.id,
                                    status: d.status,
                                    decisionNote: d.decisionNote,
                                  })}
                              >
                                {isEditing ? "Close" : "Decide / Note"}
                              </cf-button>
                            )}
                          </cf-hstack>
                        </cf-hstack>
                        {d.context !== "" && (
                          <cf-text variant="body-compact" tone="muted">
                            {d.context}
                          </cf-text>
                        )}
                        {d.recommendation !== "" && (
                          <cf-text variant="body-compact">
                            Recommendation: {d.recommendation}
                          </cf-text>
                        )}
                        {d.relatedRef !== "" && (
                          <cf-text variant="caption" tone="muted">
                            Refs: {d.relatedRef}
                          </cf-text>
                        )}
                        {d.decisionNote !== "" && (
                          <cf-text
                            variant="body-compact"
                            style="font-weight:600;"
                          >
                            Decision note: {d.decisionNote}
                          </cf-text>
                        )}
                        {s.canEdit && isEditing && (
                          <cf-hstack
                            gap="2"
                            align="center"
                            style="flex-wrap:wrap;padding-top:8px;border-top:1px dashed #e5e7eb;"
                          >
                            <select
                              aria-label={`Status for decision ${d.id}`}
                              value={s.draftDecisionStatus}
                              onChange={decisionStatusChange}
                              style="padding:6px 10px;border-radius:6px;border:1px solid #cbd5e1;"
                            >
                              <option value="open">Open</option>
                              <option value="decided">Decided</option>
                              <option value="deferred">Deferred</option>
                            </select>
                            <cf-input
                              aria-label={`Note for decision ${d.id}`}
                              placeholder="Decision rationale..."
                              value={s.draftDecisionNote}
                              oncf-input={decisionNoteInput}
                              style="flex:1;min-width:200px;"
                            />
                            <cf-button
                              size="sm"
                              variant="solid"
                              color="primary"
                              aria-label={`Save decision ${d.id}`}
                              onClick={() =>
                                s.updateDecision({
                                  decisionId: d.id,
                                  status: s.draftDecisionStatus,
                                  decisionNote: s.draftDecisionNote,
                                })}
                            >
                              Save
                            </cf-button>
                          </cf-hstack>
                        )}
                      </cf-vstack>
                    </div>
                  );
                })}
            </cf-vstack>
          </cf-vstack>
        </cf-card>

        {s.canEdit && (
          <cf-card>
            <cf-vstack gap="2" style="padding:14px;">
              <cf-heading level={3} noMargin>Add Decision Item</cf-heading>
              <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                <cf-input
                  aria-label="New decision title"
                  placeholder="Decision title..."
                  value={s.decisionTitleDraft}
                  oncf-input={decisionTitleInput}
                  style="flex:1;min-width:220px;"
                />
                <select
                  aria-label="New decision track"
                  value={s.decisionTrackDraft}
                  onChange={decisionTrackChange}
                  style="padding:6px 10px;border-radius:6px;border:1px solid #cbd5e1;"
                >
                  <option value="overlap">Overlap</option>
                  <option value="s1">Story 1</option>
                  <option value="s2">Story 2</option>
                  <option value="s3">Story 3</option>
                  <option value="m0">M0</option>
                </select>
              </cf-hstack>
              <cf-input
                aria-label="New decision context"
                placeholder="Background context..."
                value={s.decisionContextDraft}
                oncf-input={decisionContextInput}
              />
              <cf-input
                aria-label="New decision recommendation"
                placeholder="Recommended option..."
                value={s.decisionRecDraft}
                oncf-input={decisionRecInput}
              />
              <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                <cf-input
                  aria-label="New decision references"
                  placeholder="Related PRs / Topics"
                  value={s.decisionRefDraft}
                  oncf-input={decisionRefInput}
                  style="flex:1;min-width:200px;"
                />
                <cf-button
                  size="sm"
                  variant="solid"
                  color="primary"
                  aria-label="Add decision"
                  onClick={() =>
                    s.addDecision({
                      title: s.decisionTitleDraft,
                      track: s.decisionTrackDraft,
                      context: s.decisionContextDraft,
                      recommendation: s.decisionRecDraft,
                      relatedRef: s.decisionRefDraft,
                    })}
                >
                  Add Decision
                </cf-button>
              </cf-hstack>
            </cf-vstack>
          </cf-card>
        )}
      </cf-vstack>
    ),
  };
});
