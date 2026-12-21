// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Milestone Readiness Matrix tab sub-pattern for M1Tracker. */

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
  nextStatusInCycle,
  parseStepStatus,
  semanticPillStyle,
  stepStatusLabel,
  stepStatusPillStyle,
  trackLabel,
  trackShortLabel,
} from "./helpers.ts";
import type { MilestoneStepRow, RunScorecardRow, StepStatus } from "./types.ts";
import type { CfInputEvent, SelectChangeEvent } from "./ui-handlers.ts";
import { matchesStep } from "./view-helpers.ts";

export interface MatrixViewInput {
  steps: MilestoneStepRow[];
  runScorecards: RunScorecardRow[];
  canEdit: boolean;
  trackFilter: string;
  needle: string;
  onSaveStep: Verb<{ stepId: string; status: StepStatus; note: string }>;
  editingStepId: PerSession<Default<string, "">>;
  draftStepStatus: PerSession<Default<StepStatus, "open-pr">>;
  draftStepNote: PerSession<Default<string, "">>;
}

const openStepEditor = handler<
  { stepId: string; status: StepStatus; note: string },
  Pick<MatrixViewInput, "editingStepId" | "draftStepStatus" | "draftStepNote">
>(({ stepId, status, note }, s) => {
  if (s.editingStepId === stepId) {
    s.editingStepId = "";
    return;
  }
  s.draftStepStatus = status;
  s.draftStepNote = note;
  s.editingStepId = stepId;
});

const onStepStatus = handler<
  SelectChangeEvent,
  Pick<MatrixViewInput, "draftStepStatus">
>(({ value }, s) => {
  const parsed = parseStepStatus(value);
  if (parsed !== undefined) s.draftStepStatus = parsed;
});

const onStepNote = handler<
  CfInputEvent,
  Pick<MatrixViewInput, "draftStepNote">
>(({ detail }, s) => {
  s.draftStepNote = detail.value;
});

export const MatrixView = pattern((s: PatternState<MatrixViewInput>) => {
  const steps = s.steps;
  const scorecards = s.runScorecards;
  const toggleEditor = openStepEditor(s);
  const stepStatusChange = onStepStatus(s);
  const stepNoteInput = onStepNote(s);

  return {
    [UI]: (
      <cf-vstack gap="4">
        {scorecards.length > 0 && (
          <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;">
            {scorecards.map((sc) => (
              <cf-card>
                <cf-vstack gap="2" style="padding:12px;">
                  <cf-hstack justify="between" align="center" gap="2">
                    <cf-heading level={3} noMargin>
                      {trackLabel(sc.track)}
                    </cf-heading>
                    <span
                      style={semanticPillStyle(
                        sc.failed === 0 && sc.passed > 0 ? "green" : "yellow",
                      )}
                    >
                      {sc.passed} pass / {sc.failed} fail
                    </span>
                  </cf-hstack>
                  <cf-text variant="body-compact" style="font-weight:600;">
                    {sc.runLabel} ({sc.date})
                  </cf-text>
                  <cf-text variant="caption" tone="muted">
                    {sc.summary}
                  </cf-text>
                </cf-vstack>
              </cf-card>
            ))}
          </div>
        )}

        <cf-card>
          <cf-vstack gap="3" style="padding:14px;">
            <cf-hstack
              justify="between"
              align="center"
              gap="2"
              style="flex-wrap:wrap;border-bottom:1px solid var(--cf-theme-color-border);padding-bottom:8px;"
            >
              <cf-heading level={2} noMargin>
                Milestone Steps ({steps.filter((step) =>
                  matchesStep(step, s.trackFilter, s.needle)
                ).length})
              </cf-heading>
              <cf-text variant="caption" tone="muted">
                Filter by track above to isolate S1, S2, S3, or M0
              </cf-text>
            </cf-hstack>
            {steps.length === 0
              ? (
                <cf-text tone="muted">
                  Click "Load M1 Catalog" above to seed all 39 milestone steps.
                </cf-text>
              )
              : steps.filter((step) =>
                  matchesStep(step, s.trackFilter, s.needle)
                ).length === 0
              ? (
                <cf-text tone="muted">
                  No steps match the current filter.
                </cf-text>
              )
              : (
                <cf-vstack gap="2">
                  {steps
                    .filter((step) =>
                      matchesStep(step, s.trackFilter, s.needle)
                    )
                    .map((step) => {
                      const isEditing = s.editingStepId === step.id;
                      const nextStatus = nextStatusInCycle(step.status);
                      return (
                        <div style="padding:10px 12px;border:1px solid #e5e7eb;border-radius:6px;">
                          <cf-vstack gap="2">
                            <cf-hstack
                              justify="between"
                              align="center"
                              gap="2"
                              style="flex-wrap:wrap;"
                            >
                              <cf-hstack
                                gap="2"
                                align="center"
                                style="min-width:0;flex:1;"
                              >
                                <cf-badge
                                  size="sm"
                                  color="neutral"
                                  variant="outline"
                                >
                                  {trackShortLabel(step.track)} ·{" "}
                                  {step.stepNumber}
                                </cf-badge>
                                <cf-text
                                  variant="body-large"
                                  style="font-weight:600;"
                                >
                                  {step.title}
                                </cf-text>
                              </cf-hstack>
                              <cf-hstack gap="2" align="center">
                                <span style={stepStatusPillStyle(step.status)}>
                                  {stepStatusLabel(step.status)}
                                </span>
                                {s.canEdit &&
                                  step.status !== "passing-live" && (
                                  <cf-button
                                    size="sm"
                                    variant="ghost"
                                    aria-label={`Advance ${step.id}`}
                                    onClick={() =>
                                      s.onSaveStep({
                                        stepId: step.id,
                                        status: nextStatus,
                                        note: step.note,
                                      })}
                                  >
                                    → {stepStatusLabel(nextStatus)}
                                  </cf-button>
                                )}
                                {s.canEdit && (
                                  <cf-button
                                    size="sm"
                                    variant="outline"
                                    aria-label={`Edit ${step.id}`}
                                    onClick={() =>
                                      toggleEditor({
                                        stepId: step.id,
                                        status: step.status,
                                        note: step.note,
                                      })}
                                  >
                                    {isEditing ? "Close" : "Edit"}
                                  </cf-button>
                                )}
                              </cf-hstack>
                            </cf-hstack>
                            <cf-text variant="body-compact" tone="muted">
                              {step.description}
                            </cf-text>
                            {(step.note !== "" ||
                              step.linkedPrs.length > 0) && (
                              <cf-hstack
                                gap="2"
                                align="center"
                                style="flex-wrap:wrap;"
                              >
                                {step.linkedPrs.length > 0 && (
                                  <cf-badge
                                    size="sm"
                                    color="primary"
                                    variant="outline"
                                  >
                                    {step.linkedPrs.join(" · ")}
                                  </cf-badge>
                                )}
                                {step.note !== "" && (
                                  <cf-text variant="caption" tone="muted">
                                    {step.note}
                                  </cf-text>
                                )}
                              </cf-hstack>
                            )}
                            {s.canEdit && isEditing && (
                              <cf-hstack
                                gap="2"
                                align="center"
                                style="flex-wrap:wrap;padding-top:8px;border-top:1px dashed #e5e7eb;"
                              >
                                <select
                                  aria-label={`Status for ${step.id}`}
                                  value={s.draftStepStatus}
                                  onChange={stepStatusChange}
                                  style="padding:6px 10px;border-radius:6px;border:1px solid #cbd5e1;"
                                >
                                  <option value="passing-live">
                                    Passing live
                                  </option>
                                  <option value="merged">
                                    Merged (needs live run)
                                  </option>
                                  <option value="open-pr">Open PR</option>
                                  <option value="local-branch">
                                    Local branch
                                  </option>
                                  <option value="blocked">Blocked</option>
                                  <option value="not-started">
                                    Not started
                                  </option>
                                </select>
                                <cf-input
                                  aria-label={`Note for ${step.id}`}
                                  placeholder="Status note..."
                                  value={s.draftStepNote}
                                  oncf-input={stepNoteInput}
                                  style="flex:1;min-width:180px;"
                                />
                                <cf-button
                                  size="sm"
                                  variant="solid"
                                  color="primary"
                                  aria-label={`Save ${step.id}`}
                                  onClick={() =>
                                    s.onSaveStep({
                                      stepId: step.id,
                                      status: s.draftStepStatus,
                                      note: s.draftStepNote,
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
              )}
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    ),
  };
});
