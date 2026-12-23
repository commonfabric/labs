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
  countEarlierScorecards,
  isEarlierScorecardForTrack,
  isLatestScorecardForTrack,
  semanticPillStyle,
  stepStatusLabel,
  stepStatusPillStyle,
  trackLabel,
  trackShortLabel,
} from "./helpers.ts";
import type { MilestoneStepRow, RunScorecardRow } from "./types.ts";
import { editorWrapStyle, matchesStep, stepMetaText } from "./view-helpers.ts";

export interface MatrixViewInput {
  evalRunStoreLive: boolean;
  liveEvalRunsMarkdown: string;
  steps: MilestoneStepRow[];
  runScorecards: RunScorecardRow[];
  canEdit: boolean;
  trackFilter: string;
  needle: string;
  editingStepId: string;
  expandedScorecardTrack: string;
  onToggleEditor: Verb<{ id: string; status: string; note: string }>;
  onToggleScorecardHistory: Verb<{ track: string }>;
}

export const MatrixView = pattern((s: PatternState<MatrixViewInput>) => {
  return {
    [UI]: (
      <cf-vstack gap="4">
        <div style={editorWrapStyle(s.evalRunStoreLive)}>
          <cf-card>
            <cf-vstack gap="2" style="padding:14px;">
              <cf-hstack justify="between" align="center" gap="2">
                <cf-heading level={2} noMargin>
                  Live EvalRunStore (Latest Per Suite)
                </cf-heading>
                <span style={semanticPillStyle("green")}>
                  Live EvalRunStore bound
                </span>
              </cf-hstack>
              <cf-markdown content={s.liveEvalRunsMarkdown} />
            </cf-vstack>
          </cf-card>
        </div>
        <div style={editorWrapStyle(s.runScorecards.length > 0)}>
          <cf-vstack gap="3">
            <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;">
              {s.runScorecards
                .filter((sc) => isLatestScorecardForTrack(s.runScorecards, sc))
                .map((sc) => (
                  <cf-card>
                    <cf-vstack gap="2" style="padding:12px;">
                      <cf-hstack justify="between" align="center" gap="2">
                        <cf-heading level={3} noMargin>
                          {trackLabel(sc.track)}
                        </cf-heading>
                        <span
                          style={semanticPillStyle(
                            sc.failed === 0 && sc.passed > 0
                              ? "green"
                              : "yellow",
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
                      <div
                        style={editorWrapStyle(
                          countEarlierScorecards(s.runScorecards, sc.track) > 0,
                        )}
                      >
                        <cf-button
                          size="sm"
                          variant="ghost"
                          aria-label={`Toggle ${sc.track} run history`}
                          onClick={() =>
                            s.onToggleScorecardHistory({
                              track: `${sc.track}`,
                            })}
                        >
                          {s.expandedScorecardTrack === sc.track
                            ? "Hide earlier runs"
                            : `Earlier runs (${
                              countEarlierScorecards(s.runScorecards, sc.track)
                            })`}
                        </cf-button>
                      </div>
                    </cf-vstack>
                  </cf-card>
                ))}
            </div>
            <div
              style={editorWrapStyle(
                s.expandedScorecardTrack !== "" &&
                  countEarlierScorecards(
                      s.runScorecards,
                      s.expandedScorecardTrack,
                    ) > 0,
              )}
            >
              <cf-card>
                <cf-vstack gap="2" style="padding:12px 14px;">
                  <cf-hstack justify="between" align="center" gap="2">
                    <cf-heading level={3} noMargin>
                      Earlier Runs — {trackLabel(s.expandedScorecardTrack)}
                    </cf-heading>
                    <cf-button
                      size="sm"
                      variant="ghost"
                      aria-label="Close run history"
                      onClick={() =>
                        s.onToggleScorecardHistory({
                          track: s.expandedScorecardTrack,
                        })}
                    >
                      Hide
                    </cf-button>
                  </cf-hstack>
                  {s.runScorecards
                    .filter((sc) =>
                      isEarlierScorecardForTrack(
                        s.runScorecards,
                        sc,
                        s.expandedScorecardTrack,
                      )
                    )
                    .map((sc) => (
                      <div style="padding:8px 10px;border:1px solid #e5e7eb;border-radius:6px;">
                        <cf-hstack
                          justify="between"
                          align="center"
                          gap="2"
                          style="flex-wrap:wrap;"
                        >
                          <cf-text
                            variant="body-compact"
                            style="font-weight:600;"
                          >
                            {sc.runLabel} ({sc.date})
                          </cf-text>
                          <span
                            style={semanticPillStyle(
                              sc.failed === 0 && sc.passed > 0
                                ? "green"
                                : "yellow",
                            )}
                          >
                            {sc.passed} pass / {sc.failed} fail
                          </span>
                        </cf-hstack>
                        <cf-text
                          variant="caption"
                          tone="muted"
                          style="display:block;"
                        >
                          {sc.summary}
                        </cf-text>
                      </div>
                    ))}
                </cf-vstack>
              </cf-card>
            </div>
          </cf-vstack>
        </div>
        <cf-card>
          <cf-vstack gap="2" style="padding:14px;">
            <cf-heading level={2} noMargin>
              Milestone Steps ({s.steps.length})
            </cf-heading>
            <cf-vstack gap="2">
              {s.steps
                .filter((step) => matchesStep(step, s.trackFilter, s.needle))
                .map((step) => (
                  <div style="padding:10px 12px;border:1px solid #e5e7eb;border-radius:6px;">
                    <cf-hstack
                      justify="between"
                      align="center"
                      gap="2"
                      style="flex-wrap:wrap;"
                    >
                      <cf-text
                        variant="body-large"
                        style="font-weight:600;flex:1;"
                      >
                        [{trackShortLabel(step.track)} · {step.stepNumber}]{" "}
                        {step.title}
                      </cf-text>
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
                            id: s.editingStepId === step.id ? "" : step.id,
                            status: `${step.status}`,
                            note: step.note,
                          })}
                      >
                        {s.editingStepId === step.id ? "Close" : "Edit"}
                      </cf-button>
                    </cf-hstack>
                    <cf-text
                      variant="body-compact"
                      tone="muted"
                      style="display:block;"
                    >
                      {step.description}
                    </cf-text>
                    <cf-text
                      variant="caption"
                      tone="muted"
                      style="display:block;"
                    >
                      {stepMetaText(step.linkedPrs, step.note)}
                    </cf-text>
                  </div>
                ))}
            </cf-vstack>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    ),
  };
});
