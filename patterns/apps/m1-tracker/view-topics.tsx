// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Stateless Topics & Cross-Team Pulse sub-pattern for M1Tracker. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { semanticPillStyle, type SemanticTone } from "./helpers.ts";
import type {
  RemoveTopicEvent,
  ToggleTopicQuestionEvent,
} from "./mutations.ts";
import {
  type TopicQuestionRow,
  type TopicSnapshotRow,
  type TrackedTopicRow,
  WATERSHED_TOPICS_BOARD_ADDRESS,
} from "./types.ts";
import { matchesTopicQuestion } from "./view-helpers.ts";

export interface TopicsViewInput {
  topicsLive: boolean;
  boardRevision: number;
  snapshotRevision: number;
  liveTopicsMarkdown: string;
  trackedTopics: TrackedTopicRow[];
  topicsSnapshot: TopicSnapshotRow[];
  topicQuestions: TopicQuestionRow[];
  canEdit: boolean;
  needle: string;
  removeTopic: Verb<RemoveTopicEvent>;
  toggleTopicQuestion: Verb<ToggleTopicQuestionEvent>;
}

function topicBadgeTone(
  liveConnected: boolean,
  snapshotAvailable: boolean,
): SemanticTone {
  if (liveConnected) return "green";
  if (snapshotAvailable) return "yellow";
  return "neutral";
}

function topicBadgeText(
  liveConnected: boolean,
  snapshotAvailable: boolean,
  commentCount: number,
): string {
  if (liveConnected) return `live · ${commentCount} comments`;
  if (snapshotAvailable) return `snapshot · ${commentCount} comments`;
  return "pending sync";
}

export const TopicsView = pattern((s: PatternState<TopicsViewInput>) => {
  const hasLiveRows = s.liveTopicsMarkdown !== "";
  const stale = s.topicsLive && s.boardRevision > s.snapshotRevision;

  return {
    [UI]: (
      <cf-vstack gap="4">
        <cf-card>
          <cf-hstack
            justify="between"
            align="center"
            gap="3"
            style="padding:12px;flex-wrap:wrap;"
          >
            <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
              <span
                style={semanticPillStyle(s.topicsLive ? "green" : "orange")}
              >
                {s.topicsLive
                  ? `Live Watershed Topics board · rev ${s.boardRevision}`
                  : "Watershed Topics board not bound yet"}
              </span>
              <span style={semanticPillStyle("neutral")}>
                Synced snapshot · rev {s.snapshotRevision}
              </span>
              {!s.topicsLive && (
                <cf-text variant="caption" tone="muted">
                  Bind with {WATERSHED_TOPICS_BOARD_ADDRESS}
                </cf-text>
              )}
            </cf-hstack>
            <cf-text variant="body-compact" tone="muted">
              {s.trackedTopics.length} tracked · {s.topicQuestions.length}{" "}
              questions
            </cf-text>
          </cf-hstack>
        </cf-card>

        {hasLiveRows && (
          <cf-card>
            <cf-vstack gap="2" style="padding:14px;">
              <cf-heading level={2} noMargin>
                Live Watershed Topics Rollups (rev {s.boardRevision})
              </cf-heading>
              <cf-markdown content={s.liveTopicsMarkdown} />
            </cf-vstack>
          </cf-card>
        )}

        {stale && (
          <cf-card>
            <cf-text
              variant="body-compact"
              style="padding:10px 14px;color:#b45309;"
            >
              Watershed Topics board is at rev {s.boardRevision}{" "}
              (synced snapshot at rev{" "}
              {s.snapshotRevision}) — run sync-m1 to refresh thread details.
            </cf-text>
          </cf-card>
        )}

        <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:12px;">
          {s.trackedTopics
            .filter((entry) =>
              s.needle === "" ||
              `top/${entry.number} ${entry.label} ${entry.role}`
                .toLowerCase()
                .includes(s.needle)
            )
            .map((entry) => {
              const snap = s.topicsSnapshot.find((r) =>
                r.number === entry.number
              );
              const liveConnected = s.liveTopicsMarkdown.includes(
                `**top/${entry.number}**`,
              );
              const snapAvailable = snap !== undefined;
              const commentCount = snap !== undefined ? snap.commentCount : 0;
              const titleText = snap !== undefined ? snap.title : "";
              const snippetText = snap !== undefined ? snap.bodySnippet : "";
              return (
                <cf-card>
                  <cf-vstack gap="2" style="padding:14px;">
                    <cf-hstack
                      justify="between"
                      align="center"
                      gap="2"
                      style="flex-wrap:wrap;"
                    >
                      <cf-badge
                        size="sm"
                        color="primary"
                        variant="outline"
                        style="white-space:nowrap;"
                      >
                        top/{entry.number}
                      </cf-badge>
                      <cf-hstack gap="2" align="center">
                        <span
                          style={semanticPillStyle(
                            topicBadgeTone(liveConnected, snapAvailable),
                          )}
                        >
                          {topicBadgeText(
                            liveConnected,
                            snapAvailable,
                            commentCount,
                          )}
                        </span>
                        <cf-button
                          size="sm"
                          variant="ghost"
                          disabled={!s.canEdit}
                          aria-label={`Remove top/${entry.number}`}
                          onClick={() =>
                            s.removeTopic({ number: entry.number })}
                        >
                          Remove
                        </cf-button>
                      </cf-hstack>
                    </cf-hstack>
                    <cf-heading level={3} noMargin>
                      {entry.label}
                    </cf-heading>
                    <cf-text variant="body-large" style="font-weight:600;">
                      {titleText}
                    </cf-text>
                    <cf-text variant="body-compact" tone="muted">
                      {entry.role}
                    </cf-text>
                    <cf-text variant="body-compact">
                      {snippetText}
                    </cf-text>
                  </cf-vstack>
                </cf-card>
              );
            })}
        </div>

        <cf-card>
          <cf-vstack gap="3" style="padding:14px;">
            <cf-heading level={3} noMargin>
              Pinned Cross-Team Questions ({s.topicQuestions.length})
            </cf-heading>
            {s.topicQuestions.length === 0
              ? <cf-text tone="muted">No pinned questions yet.</cf-text>
              : (
                <cf-vstack gap="2">
                  {s.topicQuestions
                    .filter((q) => matchesTopicQuestion(q, s.needle))
                    .map((q) => (
                      <div style="padding:8px 10px;border-radius:6px;background-color:#f8fafc;border:1px solid #e5e7eb;">
                        <cf-hstack justify="between" align="center" gap="2">
                          <cf-vstack gap="1" style="flex:1;">
                            <cf-hstack gap="2" align="center">
                              <cf-badge
                                size="sm"
                                color="primary"
                                variant="outline"
                              >
                                top/{q.topicNumber}
                              </cf-badge>
                              <cf-text
                                variant="body-compact"
                                style="font-weight:600;"
                              >
                                {q.question}
                              </cf-text>
                            </cf-hstack>
                            <cf-text variant="caption" tone="muted">
                              {q.note}
                            </cf-text>
                          </cf-vstack>
                          <cf-hstack gap="2" align="center">
                            <span
                              style={semanticPillStyle(
                                q.status === "open" ? "red" : "green",
                              )}
                            >
                              {q.status}
                            </span>
                            <cf-button
                              size="sm"
                              variant="ghost"
                              disabled={!s.canEdit}
                              aria-label={`Toggle question ${q.id}`}
                              onClick={() =>
                                s.toggleTopicQuestion({ id: q.id })}
                            >
                              {q.status === "open" ? "Resolve" : "Reopen"}
                            </cf-button>
                          </cf-hstack>
                        </cf-hstack>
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
