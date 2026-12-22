// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Stateless For-Gideon Decision Queue sub-pattern for M1Tracker. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { decisionStatusPillStyle, trackShortLabel } from "./helpers.ts";
import type { DecisionRow } from "./types.ts";
import { decisionMetaText, matchesDecision } from "./view-helpers.ts";

export interface DecisionsViewInput {
  decisions: DecisionRow[];
  canEdit: boolean;
  trackFilter: string;
  needle: string;
  editingDecisionId: string;
  onToggleEditor: Verb<{ id: string; status: string; note: string }>;
}

export const DecisionsView = pattern((s: PatternState<DecisionsViewInput>) => {
  return {
    [UI]: (
      <cf-card>
        <cf-vstack gap="3" style="padding:14px;">
          <cf-heading level={2} noMargin>
            For-Gideon Decision Queue ({s.decisions.length})
          </cf-heading>
          {s.decisions
            .filter((d) => matchesDecision(d, s.trackFilter, s.needle))
            .map((d) => (
              <div style="padding:12px;border:1px solid #e5e7eb;border-radius:6px;">
                <cf-hstack
                  justify="between"
                  align="center"
                  gap="2"
                  style="flex-wrap:wrap;"
                >
                  <cf-text variant="body-large" style="font-weight:600;flex:1;">
                    [{trackShortLabel(d.track)}] {d.title}
                  </cf-text>
                  <span style={decisionStatusPillStyle(d.status)}>
                    {d.status}
                  </span>
                  <cf-button
                    size="sm"
                    variant="outline"
                    disabled={!s.canEdit}
                    aria-label={`Edit decision ${d.id}`}
                    onClick={() =>
                      s.onToggleEditor({
                        id: s.editingDecisionId === d.id ? "" : d.id,
                        status: `${d.status}`,
                        note: d.decisionNote,
                      })}
                  >
                    {s.editingDecisionId === d.id ? "Close" : "Decide / Note"}
                  </cf-button>
                </cf-hstack>
                <cf-text variant="body-compact" tone="muted">
                  {decisionMetaText(
                    d.context,
                    d.recommendation,
                    d.relatedRef,
                    d.decisionNote,
                  )}
                </cf-text>
              </div>
            ))}
        </cf-vstack>
      </cf-card>
    ),
  };
});
