// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Stateless Milestone Readiness Matrix sub-pattern for M1Tracker. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  semanticPillStyle,
  stepStatusLabel,
  stepStatusPillStyle,
  trackLabel,
  trackShortLabel,
} from "./helpers.ts";
import type { MilestoneStepRow, RunScorecardRow } from "./types.ts";
import { matchesStep, stepMetaText } from "./view-helpers.ts";

export interface MatrixViewInput {
  steps: MilestoneStepRow[];
  runScorecards: RunScorecardRow[];
  canEdit: boolean;
  trackFilter: string;
  needle: string;
  editingStepId: string;
  onToggleEditor: Verb<{ id: string; status: string; note: string }>;
}

export const MatrixView = pattern((s: PatternState<MatrixViewInput>) => {
  return {
    [UI]: (
      <cf-vstack gap="4">
        {s.runScorecards.length > 0 && (
          <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;">
            {s.runScorecards.map((sc) => (
              <cf-card>
                <cf-vstack gap="2" style="padding:12px;">
                  <cf-hstack justify="between" align="center" gap="2">
                    <cf-badge size="sm" color="neutral" variant="outline">
                      {trackShortLabel(sc.track)}
                    </cf-badge>
                    <span
                      style={semanticPillStyle(
                        sc.failed === 0 && sc.passed > 0 ? "green" : "yellow",
                      )}
                    >
                      {sc.passed} pass / {sc.failed} fail
                    </span>
                  </cf-hstack>
                  <cf-heading level={3} noMargin>
                    {trackLabel(sc.track)}
                  </cf-heading>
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
              style="flex-wrap:wrap;border-bottom:1px solid #e5e7eb;padding-bottom:8px;"
            >
              <cf-heading level={2} noMargin>
                Milestone Steps ({s.steps.length})
              </cf-heading>
              <cf-text variant="caption" tone="muted">
                Filter by track above to isolate S1, S2, S3, or M0
              </cf-text>
            </cf-hstack>
            {s.steps.length === 0
              ? (
                <cf-text tone="muted">
                  Click "Load M1 Catalog" above to seed all 39 milestone steps.
                </cf-text>
              )
              : (
                <cf-vstack gap="2">
                  {s.steps
                    .filter((step) =>
                      matchesStep(step, s.trackFilter, s.needle)
                    )
                    .map((step) => (
                      <div style="padding:10px 12px;border:1px solid #e5e7eb;border-radius:6px;">
                        <cf-vstack gap="1">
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
                              <cf-button
                                size="sm"
                                variant="outline"
                                disabled={!s.canEdit}
                                aria-label={`Edit ${step.id}`}
                                onClick={() =>
                                  s.onToggleEditor({
                                    id: s.editingStepId === step.id
                                      ? ""
                                      : step.id,
                                    status: `${step.status}`,
                                    note: step.note,
                                  })}
                              >
                                {s.editingStepId === step.id ? "Close" : "Edit"}
                              </cf-button>
                            </cf-hstack>
                          </cf-hstack>
                          <cf-text variant="body-compact" tone="muted">
                            {step.description}
                          </cf-text>
                          <cf-text variant="caption" tone="muted">
                            {stepMetaText(step.linkedPrs, step.note)}
                          </cf-text>
                        </cf-vstack>
                      </div>
                    ))}
                </cf-vstack>
              )}
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    ),
  };
});
